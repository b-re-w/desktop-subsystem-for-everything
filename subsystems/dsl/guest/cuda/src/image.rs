//! Modules, libraries and the linker: images of code go to the host whole, and what a program is
//! given to read (names, logs, the linker's image) is kept here.

use crate::{done, error, give, list, wire, LINES};
use std::collections::BTreeMap;
use std::ffi::{CStr, CString, OsStr};
use std::sync::{Mutex, MutexGuard};

/// `CUjit_option`, those that hold addresses or are answered.
mod jit {
    pub const WALL_TIME: u32 = 2;
    pub const INFO: u32 = 3;
    pub const INFO_SIZE: u32 = 4;
    pub const ERRORS: u32 = 5;
    pub const ERRORS_SIZE: u32 = 6;
    /// Names and addresses of the program's, and those of global symbols.
    pub const ADDRESSES: [u32; 4] = [17, 18, 25, 27];
}

/// What a program asks of the compiler, without the addresses.
#[derive(Default)]
struct Options {
    options: Vec<u32>,
    values: Vec<u64>,
    /// Where each answer goes in the program's own values.
    places: Vec<u64>,
    /// The program's room for the messages and for the errors.
    logs: [(u64, usize); 2],
}

impl Options {
    /// # Safety
    ///
    /// Both arrays have `count` elements.
    unsafe fn read(count: u32, options: u64, values: u64) -> Result<Self, i32> {
        // SAFETY: the caller's contract.
        let (which, given) = unsafe {
            (
                list::<u32>(options as *const u8, count as usize),
                list::<u64>(values as *const u8, count as usize),
            )
        };
        if which.len() != given.len() || (count > 0 && which.is_empty()) {
            return Err(error::INVALID_VALUE);
        }
        let find = |option: u32| {
            let at = which.iter().position(|&which| which == option)?;
            Some(given[at])
        };
        let mut this = Self::default();
        let logs = [(jit::INFO, jit::INFO_SIZE), (jit::ERRORS, jit::ERRORS_SIZE)];
        for (log, (at, size)) in this.logs.iter_mut().zip(logs) {
            if let (Some(at), Some(size)) = (find(at), find(size)) {
                *log = (at, size as u32 as usize);
            }
        }
        for (at, (&option, &value)) in which.iter().zip(given).enumerate() {
            if jit::ADDRESSES.contains(&option) {
                LINES.say_once(
                    "JIT addresses",
                    "options of the CUDA compiler that name symbols are not supported in this \
                     subsystem",
                );
                return Err(error::UNSUPPORTED);
            }
            if [jit::INFO, jit::ERRORS].contains(&option) {
                continue;
            }
            this.options.push(option);
            this.values.push(value);
            this.places.push(values + 8 * at as u64);
        }
        Ok(this)
    }

    /// Gives the program the answers among the values.
    ///
    /// # Safety
    ///
    /// The program's values are still there.
    unsafe fn answer(&self) {
        for ((&option, &value), &place) in self.options.iter().zip(&self.values).zip(&self.places) {
            if [jit::WALL_TIME, jit::INFO_SIZE, jit::ERRORS_SIZE].contains(&option) {
                // SAFETY: the caller's contract.
                unsafe { give(place as *mut u8, value) };
            }
        }
    }
}

/// How many bytes an image of code has, by what it is.
///
/// # Safety
///
/// `at` has a fat binary, an ELF file or a text that ends with 0.
unsafe fn size(at: *const u8) -> Result<usize, i32> {
    const FAT: u32 = 0xba55_ed50;
    const ELF: u32 = 0x464c_457f;
    // SAFETY: the caller's contract. An image has at least four bytes, and one that begins like a
    // file has its header.
    unsafe {
        let word = |offset: usize| at.add(offset).cast::<u64>().read_unaligned() as usize;
        let half = |offset: usize| at.add(offset).cast::<u16>().read_unaligned() as usize;
        match at.cast::<u32>().read_unaligned() {
            // Its magic, a version, the size of this header, and that of all behind it.
            FAT => half(6).checked_add(word(8)).ok_or(error::INVALID_IMAGE),
            // Of 64 bits: as far as the last of the tables, the sections and the segments.
            ELF if at.add(4).read() == 2 => {
                let (segments, sections) = (word(32), word(40));
                let (segment, segment_count) = (half(54), half(56));
                let (section, section_count) = (half(58), half(60));
                let mut end = 64
                    .max(segments + segment * segment_count)
                    .max(sections + section * section_count);
                for one in 0..section_count {
                    let one = sections + one * section;
                    let kind = at.add(one + 4).cast::<u32>().read_unaligned();
                    // SHT_NOBITS has a size and no bytes.
                    if kind != 8 {
                        end = end.max(word(one + 24) + word(one + 32));
                    }
                }
                for one in 0..segment_count {
                    let one = segments + one * segment;
                    end = end.max(word(one + 8) + word(one + 32));
                }
                Ok(end)
            }
            ELF => Err(error::INVALID_IMAGE),
            // The text of a program, with its end.
            _ => Ok(CStr::from_ptr(at.cast()).to_bytes_with_nul().len()),
        }
    }
}

/// Loads an image, as a module or as a library, and gives its handle.
///
/// # Safety
///
/// `image` is null or an image of code, and the options are the program's.
unsafe fn load(library: bool, image: *const u8, options: Result<Options, i32>) -> Result<u64, i32> {
    /// What the compiler puts around a fat binary: this, a version, the binary, and in version 2
    /// a list of more of them, which belong together.
    const WRAPPER: u32 = 0x4662_43b1;
    let mut options = options?;
    if image.is_null() {
        return Err(error::INVALID_VALUE);
    }
    let mut several = Vec::new();
    // SAFETY: the caller's contract.
    unsafe {
        let (mut image, mut which) = (image, u32::from(library));
        if image.cast::<u32>().read_unaligned() == WRAPPER {
            let version = image.add(4).cast::<u32>().read_unaligned();
            let first = image.add(8).cast::<*const u8>().read_unaligned();
            let list = image.add(16).cast::<*const *const u8>().read_unaligned();
            if version == 2 && !list.is_null() {
                let mut images = vec![first];
                images.extend(
                    (0..)
                        .map(|at| list.add(at).read())
                        .take_while(|at| !at.is_null()),
                );
                let mut head = vec![images.len() as u64];
                let mut all = Vec::new();
                for &one in &images {
                    let len = if one.is_null() { 0 } else { size(one)? };
                    head.push(len as u64);
                    all.extend_from_slice(list_of(one, len));
                    all.resize(all.len().next_multiple_of(8), 0);
                }
                several.extend(head.iter().flat_map(|word| word.to_le_bytes()));
                several.extend_from_slice(&all);
                which |= 2;
            } else {
                image = first;
                if image.is_null() {
                    return Err(error::INVALID_VALUE);
                }
            }
        }
        let (from, len) = if several.is_empty() {
            (image, size(image)?)
        } else {
            (several.as_ptr(), several.len())
        };
        let mut handle = 0u64;
        let [info, errors] = options.logs;
        let result = wire::load(
            which,
            (&raw mut handle).cast(),
            from,
            len,
            options.options.as_ptr().cast(),
            options.values.as_mut_ptr().cast(),
            options.options.len() as u32,
            info.0 as *mut u8,
            info.1,
            errors.0 as *mut u8,
            errors.1,
        );
        options.answer();
        if result == 0 {
            Ok(handle)
        } else {
            Err(result)
        }
    }
}

/// # Safety
///
/// As for [`list`].
unsafe fn list_of<'a>(at: *const u8, len: usize) -> &'a [u8] {
    // SAFETY: the caller's contract.
    unsafe { list::<u8>(at, len) }
}

/// Loads a module for a table of the runtime's.
///
/// # Safety
///
/// As for `cuModuleLoadData`.
pub unsafe fn load_module(module: *mut u8, image: *const u8) -> i32 {
    // SAFETY: the caller's contract.
    unsafe { into(module, load(false, image, Ok(Options::default()))) }
}

/// # Safety
///
/// `to` is null or has room for a handle.
unsafe fn into(to: *mut u8, handle: Result<u64, i32>) -> i32 {
    match handle {
        Ok(_) if to.is_null() => error::INVALID_VALUE,
        Ok(handle) => {
            // SAFETY: the caller's contract.
            unsafe { give(to, handle) };
            0
        }
        Err(error) => error,
    }
}

/// A file of the program's, with a 0 behind it, which a text needs.
///
/// # Safety
///
/// `path` is null or a text.
unsafe fn file(path: u64) -> Result<Vec<u8>, i32> {
    if path == 0 {
        return Err(error::INVALID_VALUE);
    }
    // SAFETY: the caller's contract.
    let path = unsafe { path_of(path) };
    let mut bytes = std::fs::read(path).map_err(|_| error::FILE_NOT_FOUND)?;
    // A file too short for its own header is no image, and must not be read as one.
    bytes.extend_from_slice(&[0; 64]);
    Ok(bytes)
}

/// # Safety
///
/// `path` is a text.
pub unsafe fn path_of<'a>(path: u64) -> &'a std::path::Path {
    // SAFETY: the caller's contract.
    let bytes = unsafe { CStr::from_ptr(path as *const _) }.to_bytes();
    #[cfg(unix)]
    let path = std::os::unix::ffi::OsStrExt::from_bytes(bytes);
    #[cfg(not(unix))]
    let path = OsStr::new(std::str::from_utf8(bytes).unwrap_or(""));
    std::path::Path::new::<OsStr>(path)
}

/// What `text` is asked for.
mod text {
    pub const ERROR: u32 = 0;
    pub const ERROR_NAME: u32 = 1;
    pub const FUNCTION: u32 = 2;
    pub const KERNEL: u32 = 3;
}

/// Texts the program was given, which stay for good, as the driver's own do.
struct Texts {
    /// Which state of the functions those of functions are from.
    of: u64,
    found: BTreeMap<(u32, u64), &'static CStr>,
    all: std::collections::BTreeSet<&'static CStr>,
}

static TEXTS: Mutex<Texts> = Mutex::new(Texts {
    of: 0,
    found: BTreeMap::new(),
    all: std::collections::BTreeSet::new(),
});

fn texts() -> MutexGuard<'static, Texts> {
    let mut texts = TEXTS.lock().unwrap_or_else(|held| held.into_inner());
    let now = LINES.functions();
    if texts.of != now {
        texts.of = now;
        texts.found.retain(|&(which, _), _| which < text::FUNCTION);
    }
    texts
}

/// # Safety
///
/// `to` is null or has room for an address.
unsafe fn give_text(to: u64, which: u32, of: u64) -> i32 {
    if to == 0 {
        return error::INVALID_VALUE;
    }
    let known = texts().found.get(&(which, of)).copied();
    let text = match known {
        Some(text) => text,
        None => {
            let mut bytes = vec![0u8; 256];
            loop {
                let mut size = 0usize;
                // SAFETY: room for the bytes, and a word.
                done!(unsafe {
                    wire::text(
                        which,
                        of,
                        bytes.as_mut_ptr(),
                        bytes.len(),
                        (&raw mut size).cast(),
                    )
                });
                let whole = size <= bytes.len();
                bytes.resize(size, 0);
                if whole {
                    break;
                }
            }
            let text = CString::new(bytes).unwrap_or_default();
            let mut texts = texts();
            let text = match texts.all.get(text.as_c_str()) {
                Some(&text) => text,
                None => {
                    let text: &'static CStr = Box::leak(text.into_boxed_c_str());
                    texts.all.insert(text);
                    text
                }
            };
            texts.found.insert((which, of), text);
            text
        }
    };
    // SAFETY: the caller's contract.
    unsafe { give(to as *mut u8, text.as_ptr()) };
    0
}

/// What a linker of the program has here.
struct Linker {
    options: Options,
    /// What it made, which the program reads as long as the linker is there.
    image: Vec<u8>,
}

static LINKERS: Mutex<BTreeMap<u64, Linker>> = Mutex::new(BTreeMap::new());

fn linkers() -> MutexGuard<'static, BTreeMap<u64, Linker>> {
    LINKERS.lock().unwrap_or_else(|held| held.into_inner())
}

/// Brings the messages and the errors of a linker to where the program wants them.
///
/// # Safety
///
/// The program's room is still there, which it has to be as long as the linker is.
unsafe fn logs(state: u64) {
    let mut linkers = linkers();
    let Some(Linker { options, .. }) = linkers.get_mut(&state) else {
        return;
    };
    for (which, &(at, room)) in options.logs.iter().enumerate() {
        if at == 0 {
            continue;
        }
        let mut size = 0usize;
        // SAFETY: the caller's contract.
        let result = unsafe {
            wire::link_log(
                state,
                which as u32,
                at as *mut u8,
                room,
                (&raw mut size).cast(),
            )
        };
        let option = [jit::INFO_SIZE, jit::ERRORS_SIZE][which];
        let place = options.options.iter().position(|&this| this == option);
        if let (0, Some(place)) = (result, place) {
            options.values[place] = size.min(room) as u64;
        }
    }
    // SAFETY: as above.
    unsafe { options.answer() };
}

/// # Safety
///
/// `name` is null or a text.
unsafe fn add(
    state: u64,
    kind: u32,
    image: &[u8],
    name: *const u8,
    options: Result<Options, i32>,
) -> i32 {
    let options = match options {
        Ok(options) => options,
        Err(error) => return error,
    };
    // SAFETY: the caller's contract.
    unsafe {
        let result = wire::link_add(
            state,
            kind,
            image.as_ptr(),
            image.len(),
            name,
            options.options.as_ptr().cast(),
            options.values.as_ptr().cast(),
            options.options.len() as u32,
        );
        logs(state);
        result
    }
}

/// The exported functions.
#[allow(
    non_snake_case,
    clippy::missing_safety_doc,
    clippy::too_many_arguments,
    unsafe_op_in_unsafe_fn
)]
pub mod exports {
    use super::*;

    pub unsafe fn cuGetErrorString(error: i32, pStr: u64) -> i32 {
        give_text(pStr, text::ERROR, error as u32 as u64)
    }

    pub unsafe fn cuGetErrorName(error: i32, pStr: u64) -> i32 {
        give_text(pStr, text::ERROR_NAME, error as u32 as u64)
    }

    pub unsafe fn cuFuncGetName(name: u64, hfunc: u64) -> i32 {
        give_text(name, text::FUNCTION, hfunc)
    }

    pub unsafe fn cuKernelGetName(name: u64, hfunc: u64) -> i32 {
        give_text(name, text::KERNEL, hfunc)
    }

    pub unsafe fn cuModuleLoad(module: u64, fname: u64) -> i32 {
        let handle = file(fname).and_then(|image| load(false, image.as_ptr(), Ok(<_>::default())));
        into(module as *mut u8, handle)
    }

    pub unsafe fn cuModuleLoadData(module: u64, image: u64) -> i32 {
        load_module(module as *mut u8, image as *const u8)
    }

    pub unsafe fn cuModuleLoadFatBinary(module: u64, fatCubin: u64) -> i32 {
        load_module(module as *mut u8, fatCubin as *const u8)
    }

    pub unsafe fn cuModuleLoadDataEx(
        module: u64,
        image: u64,
        numOptions: u32,
        options: u64,
        optionValues: u64,
    ) -> i32 {
        let options = Options::read(numOptions, options, optionValues);
        into(module as *mut u8, load(false, image as *const u8, options))
    }

    /// `CUlibraryOption`: whether the options of a library are ones that are carried over.
    unsafe fn library_options(count: u32, options: u64, values: u64) -> bool {
        /// A table of the program's own functions, which is an address.
        const HOST_TABLE: u32 = 0;
        /// The program keeps the image, so it need not be copied. It is anyway.
        const PRESERVED: u32 = 1;
        let options = list::<u32>(options as *const u8, count as usize);
        let values = list::<u64>(values as *const u8, options.len());
        options.iter().enumerate().all(|(at, &option)| {
            option == PRESERVED || (option == HOST_TABLE && values.get(at) == Some(&0))
        })
    }

    pub unsafe fn cuLibraryLoadData(
        library: u64,
        code: u64,
        jitOptions: u64,
        jitOptionsValues: u64,
        numJitOptions: u32,
        libraryOptions: u64,
        libraryOptionValues: u64,
        numLibraryOptions: u32,
    ) -> i32 {
        if !library_options(numLibraryOptions, libraryOptions, libraryOptionValues) {
            return LINES.unsupported("cuLibraryLoadData with a table of the program's functions");
        }
        let options = Options::read(numJitOptions, jitOptions, jitOptionsValues);
        into(library as *mut u8, load(true, code as *const u8, options))
    }

    pub unsafe fn cuLibraryLoadFromFile(
        library: u64,
        fileName: u64,
        jitOptions: u64,
        jitOptionsValues: u64,
        numJitOptions: u32,
        libraryOptions: u64,
        libraryOptionValues: u64,
        numLibraryOptions: u32,
    ) -> i32 {
        match file(fileName) {
            Ok(image) => cuLibraryLoadData(
                library,
                image.as_ptr() as u64,
                jitOptions,
                jitOptionsValues,
                numJitOptions,
                libraryOptions,
                libraryOptionValues,
                numLibraryOptions,
            ),
            Err(error) => error,
        }
    }

    pub unsafe fn cuLinkCreate_v2(
        numOptions: u32,
        options: u64,
        optionValues: u64,
        stateOut: u64,
    ) -> i32 {
        let options = match Options::read(numOptions, options, optionValues) {
            Ok(options) => options,
            Err(error) => return error,
        };
        let mut state = 0u64;
        done!(wire::link_create(
            (&raw mut state).cast(),
            options.options.as_ptr().cast(),
            options.values.as_ptr().cast(),
            options.options.len() as u32,
            options.logs[0].1,
            options.logs[1].1,
        ));
        let image = Vec::new();
        linkers().insert(state, Linker { options, image });
        give(stateOut as *mut u8, state);
        0
    }

    pub unsafe fn cuLinkCreate(
        numOptions: u32,
        options: u64,
        optionValues: u64,
        stateOut: u64,
    ) -> i32 {
        cuLinkCreate_v2(numOptions, options, optionValues, stateOut)
    }

    pub unsafe fn cuLinkAddData_v2(
        state: u64,
        type_: u32,
        data: u64,
        size: usize,
        name: u64,
        numOptions: u32,
        options: u64,
        optionValues: u64,
    ) -> i32 {
        let options = Options::read(numOptions, options, optionValues);
        let image = list_of(data as *const u8, size);
        add(state, type_, image, name as *const u8, options)
    }

    pub unsafe fn cuLinkAddData(
        state: u64,
        type_: u32,
        data: u64,
        size: usize,
        name: u64,
        numOptions: u32,
        options: u64,
        optionValues: u64,
    ) -> i32 {
        cuLinkAddData_v2(
            state,
            type_,
            data,
            size,
            name,
            numOptions,
            options,
            optionValues,
        )
    }

    pub unsafe fn cuLinkAddFile_v2(
        state: u64,
        type_: u32,
        path: u64,
        numOptions: u32,
        options: u64,
        optionValues: u64,
    ) -> i32 {
        /// `CU_JIT_INPUT_PTX`, a text, whose end counts.
        const TEXT: u32 = 1;
        let image = match file(path) {
            Ok(image) => image,
            Err(error) => return error,
        };
        let len = image.len() - if type_ == TEXT { 63 } else { 64 };
        let options = Options::read(numOptions, options, optionValues);
        add(state, type_, &image[..len], path as *const u8, options)
    }

    pub unsafe fn cuLinkAddFile(
        state: u64,
        type_: u32,
        path: u64,
        numOptions: u32,
        options: u64,
        optionValues: u64,
    ) -> i32 {
        cuLinkAddFile_v2(state, type_, path, numOptions, options, optionValues)
    }

    pub unsafe fn cuLinkComplete(state: u64, cubinOut: u64, sizeOut: u64) -> i32 {
        // The host does the work once, and says the size when there is no room yet.
        let (mut image, mut size) = (Vec::new(), 0usize);
        loop {
            let to = image.as_mut_ptr();
            let result = wire::link_complete(state, to, (&raw mut size).cast());
            if result != 0 {
                logs(state);
                return result;
            }
            if size == image.len() {
                break;
            }
            image.resize(size, 0u8);
        }
        logs(state);
        let mut linkers = linkers();
        let Some(linker) = linkers.get_mut(&state) else {
            return error::INVALID_HANDLE;
        };
        linker.image = image;
        give(cubinOut as *mut u8, linker.image.as_ptr());
        give(sizeOut as *mut u8, size);
        0
    }

    pub unsafe fn cuLinkDestroy(state: u64) -> i32 {
        done!(wire::cuLinkDestroy(state));
        linkers().remove(&state);
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lfr8_the_size_of_an_image_is_what_its_kind_says() {
        let mut fat = vec![0u8; 40];
        fat[..4].copy_from_slice(&0xba55_ed50u32.to_le_bytes());
        fat[6] = 16;
        fat[8] = 24;
        let text = b".version 8.0\n\0after";
        let mut elf = vec![0u8; 512];
        elf[..5].copy_from_slice(&[0x7f, b'E', b'L', b'F', 2]);
        // One section, whose header is at 64 and whose 100 bytes are at 200.
        elf[40] = 64;
        elf[58] = 64;
        elf[60] = 1;
        elf[64 + 4] = 1;
        elf[64 + 24] = 200;
        elf[64 + 32] = 100;
        // SAFETY: images of each kind.
        unsafe {
            assert_eq!(size(fat.as_ptr()), Ok(40));
            assert_eq!(size(text.as_ptr()), Ok(14));
            assert_eq!(size(elf.as_ptr()), Ok(300));
        }
    }
}
