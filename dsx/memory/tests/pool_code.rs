//! Whose view of a pool may hold code.
#![cfg(all(target_arch = "x86_64", any(windows, target_os = "linux")))]

use dsx_memory::{CodeFile, Pool, PAGE, VIEW};

/// `mov eax, 42; ret`
const CODE: [u8; 6] = [0xb8, 0x2a, 0x00, 0x00, 0x00, 0xc3];

#[test]
fn fr48_the_maker_of_a_pool_runs_code_in_it_and_its_other_pages_stay_data() {
    let pool = Pool::create(64 * PAGE).unwrap();
    pool.commit(0, 4 * PAGE).unwrap();
    pool.write(2 * PAGE, &CODE).unwrap();
    pool.allow_code(2 * PAGE, PAGE).unwrap();
    // SAFETY: the page holds a whole function that takes nothing and returns a number.
    let code: extern "C" fn() -> u32 = unsafe { std::mem::transmute(pool.address(2 * PAGE)) };
    assert_eq!(code(), 42);
    // The page is still written and read as any other, and so are its neighbours.
    pool.write(3 * PAGE, &[7]).unwrap();
    let mut read = [0u8; 6];
    pool.read(2 * PAGE, &mut read).unwrap();
    assert_eq!(read, CODE);
    assert!(pool.allow_code(63 * PAGE, 2 * PAGE).is_err());
}

#[test]
fn fr48_code_shown_from_a_file_runs_in_the_pool_and_a_write_is_the_process_s_own_copy() {
    let mut bytes = vec![0u8; 2 * VIEW as usize];
    bytes[VIEW as usize..VIEW as usize + CODE.len()].copy_from_slice(&CODE);
    let path = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("pool-code-file");
    std::fs::write(&path, &bytes).unwrap();
    let file = CodeFile::open(&path).unwrap();
    assert_eq!(file.bytes(), bytes.as_slice());

    let pool = Pool::create(4 * VIEW).unwrap();
    pool.show_code(VIEW, &file, VIEW, VIEW).unwrap();
    assert!(
        pool.show_code(2 * VIEW, &file, VIEW, PAGE).is_err(),
        "a file is shown in whole pieces"
    );
    // SAFETY: the page holds a whole function that takes nothing and returns a number.
    let code: extern "C" fn() -> u32 = unsafe { std::mem::transmute(pool.address(VIEW)) };
    assert_eq!(code(), 42);
    let before = pool.code_pages(VIEW, VIEW).unwrap();
    assert_eq!(
        before.own, 0,
        "nothing was written: every page is the file's"
    );
    assert!(before.cached >= PAGE, "the page that ran is in memory");

    // SAFETY: the byte is inside the piece shown above, which may be written as a copy.
    unsafe { *pool.address(VIEW + PAGE) = 9 };
    let after = pool.code_pages(VIEW, VIEW).unwrap();
    assert_eq!(after.own, PAGE, "the page written is this process's own");
    #[cfg(windows)]
    {
        pool.rest_code().unwrap();
        let rested = pool.code_pages(VIEW, VIEW).unwrap();
        assert_eq!(rested.cached, 0, "the file's pages are let go of");
        assert_eq!(
            rested.own, PAGE,
            "and the process's own is not to be written out"
        );
        assert_eq!(code(), 42, "each is back as it is used");
        assert!(pool.code_pages(VIEW, VIEW).unwrap().cached >= PAGE);
        // SAFETY: as above.
        assert_eq!(unsafe { *pool.address(VIEW + PAGE) }, 9);
    }
    drop(pool);
    drop(file);
    assert_eq!(
        std::fs::read(&path).unwrap(),
        bytes,
        "the file itself is not written"
    );
}

/// How many bytes this process holds of the memory from `at`, `len` bytes long.
fn held(at: *const u8, len: usize) -> usize {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::ProcessStatus::{
            K32QueryWorkingSetEx, PSAPI_WORKING_SET_EX_INFORMATION,
        };
        use windows_sys::Win32::System::Threading::GetCurrentProcess;
        let mut pages: Vec<_> = (0..len.div_ceil(PAGE as usize))
            .map(|page| PSAPI_WORKING_SET_EX_INFORMATION {
                VirtualAddress: at.wrapping_add(page * PAGE as usize).cast_mut().cast(),
                ..Default::default()
            })
            .collect();
        let size = std::mem::size_of_val(pages.as_slice()) as u32;
        // SAFETY: the call reads and writes these structures alone.
        let done =
            unsafe { K32QueryWorkingSetEx(GetCurrentProcess(), pages.as_mut_ptr().cast(), size) };
        assert_ne!(done, 0);
        // SAFETY: the call filled the attributes, whose lowest bit says that the page is held.
        let there = |page: &&PSAPI_WORKING_SET_EX_INFORMATION| unsafe {
            page.VirtualAttributes.Flags & 1 != 0
        };
        pages.iter().filter(there).count() * PAGE as usize
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::FileExt;
        let map = std::fs::File::open("/proc/self/pagemap").unwrap();
        let there = |page: &usize| {
            let mut word = [0; 8];
            let number = at as u64 / PAGE + *page as u64;
            map.read_exact_at(&mut word, number * 8).unwrap();
            u64::from_le_bytes(word) >> 63 != 0
        };
        (0..len.div_ceil(PAGE as usize)).filter(there).count() * PAGE as usize
    }
}

/// The whole file is read once as the kernel starts. What of it nobody reads again is not held for as long as it runs.
#[test]
fn x_nfr5_an_image_that_was_read_is_held_no_more_and_read_again() {
    let bytes: Vec<u8> = (0..4 * VIEW).map(|at| (at / 7 % 251) as u8).collect();
    let path = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join("pool-code-rests");
    std::fs::write(&path, &bytes).unwrap();
    let file = CodeFile::open(&path).unwrap();
    assert_eq!(file.bytes(), bytes.as_slice());
    let holds = || held(file.bytes().as_ptr(), bytes.len());
    assert_eq!(holds(), bytes.len());
    file.rest();
    assert_eq!(holds(), 0);
    assert_eq!(file.bytes(), bytes.as_slice());
}
