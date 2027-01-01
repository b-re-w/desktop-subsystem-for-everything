//! Disks on Windows.
//!
//! A device is taken once every volume on it is locked, which Windows does only when no program has a file
//! of it open. The locks go with the open volumes, wherever those are, so Windows has the disk back when the
//! program that has them ends, however that is.

use std::fs::{File, OpenOptions};
use std::io::{Error, ErrorKind, Result};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::Path;

use windows_sys::core::GUID;
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    CM_Get_Device_Interface_ListW, CM_Get_Device_Interface_List_SizeW, CM_Register_Notification,
    CM_Unregister_Notification, CM_GET_DEVICE_INTERFACE_LIST_PRESENT, CM_NOTIFY_ACTION,
    CM_NOTIFY_EVENT_DATA, CM_NOTIFY_FILTER, CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE, CR_BUFFER_SMALL,
    CR_SUCCESS, HCMNOTIFICATION,
};
use windows_sys::Win32::Foundation::{
    ERROR_INVALID_FUNCTION, ERROR_NOT_READY, ERROR_NOT_SUPPORTED, ERROR_NO_MORE_FILES,
    GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE, MAX_PATH,
};
use windows_sys::Win32::Storage::FileSystem::{
    FileStorageInfo, FindFirstVolumeW, FindNextVolumeW, FindVolumeClose,
    GetFileInformationByHandleEx, FILE_FLAG_NO_BUFFERING, FILE_SHARE_READ, FILE_SHARE_WRITE,
    FILE_STORAGE_INFO,
};
use windows_sys::Win32::System::Ioctl::{
    DISK_EXTENT, DISK_GEOMETRY_EX, DRIVE_LAYOUT_INFORMATION_EX, FSCTL_DISMOUNT_VOLUME,
    FSCTL_LOCK_VOLUME, GET_LENGTH_INFORMATION, GUID_DEVINTERFACE_DISK, GUID_DEVINTERFACE_PARTITION,
    IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, IOCTL_DISK_GET_DRIVE_LAYOUT_EX, IOCTL_DISK_GET_LENGTH_INFO,
    IOCTL_DISK_IS_WRITABLE, IOCTL_DISK_UPDATE_PROPERTIES, IOCTL_STORAGE_GET_DEVICE_NUMBER,
    PARTITION_INFORMATION_EX, PARTITION_STYLE_GPT, PARTITION_STYLE_MBR, STORAGE_DEVICE_NUMBER,
    VOLUME_DISK_EXTENTS,
};
use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ};
use windows_sys::Win32::System::SystemInformation::GetSystemWindowsDirectoryW;
use windows_sys::Win32::System::IO::DeviceIoControl;

use super::{Held, OfHost};
use crate::disk_table::{About, GptPart, Layout, MbrPart};

const SHARED: u32 = FILE_SHARE_READ | FILE_SHARE_WRITE;

/// `winioctl.h`: asks a volume which disks it is on.
const IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS: u32 = 0x0056_0000;

const OWN: &str = "it is the disk that Windows of this computer is on, which no guest is given";

fn text(why: Error) -> String {
    why.to_string()
}

/// `\\.\PHYSICALDRIVE<number>`, however it is written.
pub(super) fn device(name: &str) -> Option<String> {
    let name = name.to_ascii_uppercase();
    let number = (name
        .strip_prefix(r"\\.\")
        .or_else(|| name.strip_prefix(r"\\?\")))?
    .strip_prefix("PHYSICALDRIVE")?;
    number.parse().ok().map(name_of)
}

fn name_of(number: u32) -> String {
    format!(r"\\.\PHYSICALDRIVE{number}")
}

fn number_of(name: &str) -> std::result::Result<u32, String> {
    let number = device(name).and_then(|name| name.rsplit('E').next()?.parse().ok());
    number.ok_or_else(|| format!("{name} is no disk of this computer"))
}

pub(super) fn open_image(path: &Path, written: bool) -> Result<File> {
    let open = |flags: u32| {
        // The others may read it, as a backup does.
        let share = FILE_SHARE_READ;
        let mut how = OpenOptions::new();
        how.read(true).write(written);
        how.share_mode(share).custom_flags(flags).open(path)
    };
    let file = open(0)?;
    if !file.metadata()?.is_file() {
        return Err(ErrorKind::InvalidInput.into());
    }
    let mut about = FILE_STORAGE_INFO::default();
    // SAFETY: an open file, and a structure of the size given that the call fills.
    let told = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            FileStorageInfo,
            (&raw mut about).cast(),
            size_of::<FILE_STORAGE_INFO>() as u32,
        )
    };
    // Past the host's cache only where the volume takes the sectors that the disk has. What the guest reads is
    // in memory once then.
    if told == 0 || u64::from(about.LogicalBytesPerSector) != crate::disk_image::SECTOR {
        return Ok(file);
    }
    drop(file);
    open(FILE_FLAG_NO_BUFFERING)
}

/// Asks an open device something that is answered in up to `room` bytes, which begin at a multiple of 8.
fn ask(device: &File, code: u32, room: usize) -> Result<Vec<u64>> {
    let mut answer = vec![0u64; room.div_ceil(8)];
    let mut told = 0;
    // SAFETY: an open device that waits for what it is asked, and room of the size given.
    let done = unsafe {
        DeviceIoControl(
            device.as_raw_handle(),
            code,
            std::ptr::null(),
            0,
            match room {
                0 => std::ptr::null_mut(),
                _ => answer.as_mut_ptr().cast(),
            },
            room as u32,
            &mut told,
            std::ptr::null_mut(),
        )
    };
    match done {
        0 => Err(Error::last_os_error()),
        _ => Ok(answer),
    }
}

fn tell(device: &File, code: u32) -> Result<()> {
    ask(device, code, 0).map(drop)
}

/// The answer as the structure that it is.
///
/// # Safety
///
/// `T` is plain numbers, and the host filled it.
unsafe fn as_told<T>(answer: &[u64]) -> &T {
    assert!(size_of_val(answer) >= size_of::<T>() && align_of::<T>() <= 8);
    // SAFETY: the room is that of the structure, and begins as it must; the caller's contract.
    unsafe { &*answer.as_ptr().cast() }
}

/// Opens a volume or a disk with `access`, which may be none to only ask what it is.
fn open(path: &str, access: u32) -> Result<File> {
    OpenOptions::new()
        .access_mode(access)
        .share_mode(SHARED)
        .open(path)
}

/// The disks that a volume is on.
fn disks_of(volume: &File) -> Result<Vec<u32>> {
    const MOST: usize = 128;
    let room = size_of::<VOLUME_DISK_EXTENTS>() + MOST * size_of::<DISK_EXTENT>();
    let answer = ask(volume, IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS, room)?;
    // SAFETY: what this question is answered with.
    let told: &VOLUME_DISK_EXTENTS = unsafe { as_told(&answer) };
    let count = (told.NumberOfDiskExtents as usize).min(MOST);
    // SAFETY: the host wrote so many of them there, and there is room for more.
    let all = unsafe { std::slice::from_raw_parts(told.Extents.as_ptr(), count) };
    Ok(all.iter().map(|one| one.DiskNumber).collect())
}

/// The disks that Windows is on: that of its folder, and that which the computer starts from.
fn own() -> Result<Vec<u32>> {
    let mut folder = [0u16; MAX_PATH as usize];
    // SAFETY: room of the length given.
    let length = unsafe { GetSystemWindowsDirectoryW(folder.as_mut_ptr(), folder.len() as u32) };
    let folder = String::from_utf16_lossy(&folder[..(length as usize).min(folder.len())]);
    let drive = folder.get(..2).filter(|drive| drive.ends_with(':'));
    let drive = drive.ok_or_else(|| Error::other("Windows does not say where it is"))?;
    let mut all = disks_of(&open(&format!(r"\\.\{drive}"), 0)?)?;
    let start = format!(r"\\?\GLOBALROOT{}", start_volume()?);
    all.extend(disks_of(&open(&start, 0)?)?);
    all.sort_unstable();
    all.dedup();
    Ok(all)
}

/// The volume that the computer starts from (`\Device\HarddiskVolume1`).
fn start_volume() -> Result<String> {
    let wide = |text: &str| -> Vec<u16> { text.encode_utf16().chain([0]).collect() };
    let (key, value) = (wide(r"SYSTEM\Setup"), wide("SystemPartition"));
    let mut found = [0u16; 256];
    let mut length = size_of_val(&found) as u32;
    // SAFETY: names that end in zero, and room of the length given.
    let answer = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            found.as_mut_ptr().cast(),
            &mut length,
        )
    };
    if answer != 0 {
        return Err(Error::from_raw_os_error(answer as i32));
    }
    let end = found.iter().position(|unit| *unit == 0);
    Ok(String::from_utf16_lossy(
        &found[..end.unwrap_or(found.len())],
    ))
}

#[cfg(test)]
pub(super) fn own_disks() -> Result<Vec<String>> {
    Ok(own()?.into_iter().map(name_of).collect())
}

/// Every volume there is, by the path that opens it.
fn volumes() -> Result<Vec<String>> {
    let mut name = [0u16; MAX_PATH as usize];
    let mut all = Vec::new();
    // SAFETY: room of the length given.
    let search = unsafe { FindFirstVolumeW(name.as_mut_ptr(), name.len() as u32) };
    if search == INVALID_HANDLE_VALUE {
        return Err(Error::last_os_error());
    }
    let done = loop {
        let end = name.iter().position(|unit| *unit == 0);
        let one = String::from_utf16_lossy(&name[..end.unwrap_or(name.len())]);
        // With the last `\` it is the volume's first folder.
        all.push(one.trim_end_matches('\\').to_owned());
        // SAFETY: the search begun above, and room of the length given.
        if unsafe { FindNextVolumeW(search, name.as_mut_ptr(), name.len() as u32) } == 0 {
            let why = Error::last_os_error();
            break match why.raw_os_error() {
                Some(code) if code == ERROR_NO_MORE_FILES as i32 => Ok(all),
                _ => Err(why),
            };
        }
    };
    // SAFETY: the search begun above, which ends here.
    unsafe { FindVolumeClose(search) };
    done
}

/// Why no guest is given the disk `name`, whoever asks: it is that of the host itself. This takes no rights.
pub fn check(name: &str) -> std::result::Result<(), String> {
    let number = number_of(name)?;
    let own = own().map_err(|why| {
        format!("{name}: nobody can tell whether Windows of this computer is on it: {why}")
    })?;
    match own.contains(&number) {
        true => Err(format!("{name}: {OWN}")),
        false => Ok(()),
    }
}

/// The kinds of partitions that Windows makes one disk of with those of others: Storage Spaces, and the two
/// of its dynamic disks.
const JOINED: [GUID; 3] = [
    GUID::from_u128(0xe75caf8f_f680_4cee_afa3_b001e56efc2d),
    GUID::from_u128(0x5808c8aa_7e8f_42e0_85d2_e1e90434cfb3),
    GUID::from_u128(0xaf9b60a0_1431_4f62_bc68_3311714a69ad),
];
const JOINED_OLD: [u8; 2] = [0x42, 0xe7];

fn is_same(one: &GUID, other: &GUID) -> bool {
    (one.data1, one.data2, one.data3, one.data4)
        == (other.data1, other.data2, other.data3, other.data4)
}

/// How a disk is divided, and what `of` makes of that and of its partitions.
fn partitions<T>(
    disk: &File,
    of: impl FnOnce(&DRIVE_LAYOUT_INFORMATION_EX, &[PARTITION_INFORMATION_EX]) -> T,
) -> Result<T> {
    const MOST: usize = 256;
    let first = std::mem::offset_of!(DRIVE_LAYOUT_INFORMATION_EX, PartitionEntry);
    let room = first + MOST * size_of::<PARTITION_INFORMATION_EX>();
    let answer = ask(disk, IOCTL_DISK_GET_DRIVE_LAYOUT_EX, room)?;
    // SAFETY: what this question is answered with.
    let told: &DRIVE_LAYOUT_INFORMATION_EX = unsafe { as_told(&answer) };
    let count = (told.PartitionCount as usize).min(MOST);
    let all = answer.as_ptr().cast::<u8>().wrapping_add(first).cast();
    // SAFETY: the host wrote so many of them there, and there is room for more.
    let all = unsafe { std::slice::from_raw_parts(all, count) };
    Ok(of(told, all))
}

/// Whether the disk is one of several that Windows has as one. It has no volume of its own then, by which it
/// would be seen to be in use.
fn is_joined(disk: &File) -> Result<bool> {
    // SAFETY: which of the two a partition has is what its style says.
    let joined = |one: &PARTITION_INFORMATION_EX| unsafe {
        match one.PartitionStyle {
            PARTITION_STYLE_GPT => {
                let kind = &one.Anonymous.Gpt.PartitionType;
                JOINED.iter().any(|joined| is_same(joined, kind))
            }
            PARTITION_STYLE_MBR => JOINED_OLD.contains(&one.Anonymous.Mbr.PartitionType),
            _ => false,
        }
    };
    partitions(disk, |_, all| all.iter().any(joined))
}

/// A GUID as a disk has it.
fn bytes_of(guid: &GUID) -> [u8; 16] {
    let mut bytes = [0; 16];
    bytes[..4].copy_from_slice(&guid.data1.to_le_bytes());
    bytes[4..6].copy_from_slice(&guid.data2.to_le_bytes());
    bytes[6..8].copy_from_slice(&guid.data3.to_le_bytes());
    bytes[8..].copy_from_slice(&guid.data4);
    bytes
}

/// What Windows says of how the disk is divided.
fn layout(told: &DRIVE_LAYOUT_INFORMATION_EX, all: &[PARTITION_INFORMATION_EX]) -> Layout {
    let (start, length) = (
        |one: &PARTITION_INFORMATION_EX| one.StartingOffset as u64,
        |one: &PARTITION_INFORMATION_EX| one.PartitionLength as u64,
    );
    let is_there = |one: &&PARTITION_INFORMATION_EX| one.PartitionLength > 0;
    if told.PartitionStyle == PARTITION_STYLE_GPT as u32 {
        // SAFETY: which of the two it has is what its style says.
        let disk = unsafe { told.Anonymous.Gpt };
        let from = disk.StartingUsableOffset as u64;
        let part = |one: &PARTITION_INFORMATION_EX| {
            // SAFETY: the same.
            let gpt = unsafe { one.Anonymous.Gpt };
            GptPart {
                number: one.PartitionNumber,
                start: start(one),
                length: length(one),
                kind: bytes_of(&gpt.PartitionType),
                id: bytes_of(&gpt.PartitionId),
                attributes: gpt.Attributes,
                name: gpt.Name,
            }
        };
        return Layout::Gpt {
            id: bytes_of(&disk.DiskId),
            usable: from..from.saturating_add(disk.UsableLength as u64),
            most: disk.MaxPartitionCount,
            parts: all.iter().filter(is_there).map(part).collect(),
        };
    }
    // A disk that is one file system from its first byte on is told as one partition that begins there.
    let is_whole = all.iter().filter(is_there).any(|one| start(one) == 0);
    if told.PartitionStyle != PARTITION_STYLE_MBR as u32 || is_whole || all.is_empty() {
        return Layout::None;
    }
    // Four places for each table that there is, in the order of the tables.
    let slot = |one: &PARTITION_INFORMATION_EX| {
        // SAFETY: the same.
        let mbr = unsafe { one.Anonymous.Mbr };
        let is_one = mbr.PartitionType != 0 && one.PartitionLength > 0;
        is_one.then(|| MbrPart {
            start: start(one),
            length: length(one),
            kind: mbr.PartitionType,
            is_active: mbr.BootIndicator,
        })
    };
    let table =
        |four: &[PARTITION_INFORMATION_EX]| std::array::from_fn(|at| four.get(at).and_then(slot));
    Layout::Mbr {
        // SAFETY: the same.
        signature: unsafe { told.Anonymous.Mbr }.Signature,
        tables: all.chunks(4).map(table).collect(),
    }
}

/// What Windows calls every disk there is now, by which each can be opened.
fn places() -> Result<Vec<String>> {
    let there = CM_GET_DEVICE_INTERFACE_LIST_PRESENT;
    let failed = |code| Error::other(format!("Windows does not say which disks it has: {code}"));
    loop {
        let mut length = 0;
        // SAFETY: a number that the call writes.
        let asked = unsafe {
            CM_Get_Device_Interface_List_SizeW(
                &mut length,
                &GUID_DEVINTERFACE_DISK,
                std::ptr::null(),
                there,
            )
        };
        if asked != CR_SUCCESS {
            return Err(failed(asked));
        }
        let mut names = vec![0u16; length as usize];
        // SAFETY: room of the length given.
        let asked = unsafe {
            CM_Get_Device_Interface_ListW(
                &GUID_DEVINTERFACE_DISK,
                std::ptr::null(),
                names.as_mut_ptr(),
                length,
                there,
            )
        };
        match asked {
            CR_SUCCESS => {
                let all = names
                    .split(|unit| *unit == 0)
                    .filter(|name| !name.is_empty());
                return Ok(all.map(String::from_utf16_lossy).collect());
            }
            // One came in between.
            CR_BUFFER_SMALL => {}
            asked => return Err(failed(asked)),
        }
    }
}

/// Whether this computer tells its users how its disks are divided.
pub fn sees_disks() -> bool {
    true
}

/// Every disk there is, and how each is divided. This takes no rights: nothing is opened to be read.
pub fn all() -> Result<Vec<OfHost>> {
    let one = |place: &String| -> Result<(u32, OfHost)> {
        let disk = open(place, 0)?;
        let answer = ask(
            &disk,
            IOCTL_STORAGE_GET_DEVICE_NUMBER,
            size_of::<STORAGE_DEVICE_NUMBER>(),
        )?;
        // SAFETY: what this question is answered with.
        let number = unsafe { as_told::<STORAGE_DEVICE_NUMBER>(&answer) }.DeviceNumber;
        let answer = ask(&disk, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, 256)?;
        // SAFETY: what this question is answered with.
        let form = unsafe { as_told::<DISK_GEOMETRY_EX>(&answer) };
        let about = About {
            size: form.DiskSize as u64,
            sector: form.Geometry.BytesPerSector.into(),
            layout: partitions(&disk, layout)?,
        };
        let disk = OfHost {
            name: name_of(number),
            place: place.clone(),
            about,
        };
        Ok((number, disk))
    };
    // A reader without a card is none, and neither is a disk that went just now.
    let mut all: Vec<_> = places()?
        .iter()
        .filter_map(|place| one(place).ok())
        .collect();
    all.sort_by_key(|(number, _)| *number);
    all.dedup_by_key(|(number, _)| *number);
    Ok(all.into_iter().map(|(_, disk)| disk).collect())
}

/// Opens the disk `name` so that it can be read and not written, whoever has it then. Windows goes on using
/// it. It takes the rights of an administrator.
pub fn open_to_read(name: &str) -> std::result::Result<Held, String> {
    let said = |why: Error| format!("{name}: {why}");
    let disk = open(&name_of(number_of(name)?), GENERIC_READ).map_err(said)?;
    let (size, sector) = form_of(&disk).map_err(said)?;
    Ok(Held {
        disk,
        size,
        sector,
        written: false,
        shared: true,
        kept: Vec::new(),
    })
}

type Tell = Box<dyn Fn() + Send + Sync>;

/// Tells when a disk or a partition came or went, until it is dropped. Not to be dropped while it tells.
pub struct Watch {
    watches: Vec<HCMNOTIFICATION>,
    // The calls have its address, so it goes after they ended.
    _tell: Box<Tell>,
}

// SAFETY: the numbers are Windows' for the whole process, and what is told is for every thread.
unsafe impl Send for Watch {}
// SAFETY: the same.
unsafe impl Sync for Watch {}

/// Has `tell` called whenever a disk or a partition of this computer came or went, on a thread of Windows'.
pub fn watch(tell: impl Fn() + Send + Sync + 'static) -> Result<Watch> {
    unsafe extern "system" fn told(
        _: HCMNOTIFICATION,
        context: *const std::ffi::c_void,
        _: CM_NOTIFY_ACTION,
        _: *const CM_NOTIFY_EVENT_DATA,
        _: u32,
    ) -> u32 {
        // SAFETY: what was given with the call below, which is there until no call is made any more.
        unsafe { (*context.cast::<Tell>())() };
        0
    }
    let tell: Box<Tell> = Box::new(Box::new(tell));
    let context = (&raw const *tell).cast();
    let mut watch = Watch {
        watches: Vec::new(),
        _tell: tell,
    };
    for class in [GUID_DEVINTERFACE_DISK, GUID_DEVINTERFACE_PARTITION] {
        let mut filter = CM_NOTIFY_FILTER {
            cbSize: size_of::<CM_NOTIFY_FILTER>() as u32,
            FilterType: CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE,
            ..Default::default()
        };
        filter.u.DeviceInterface.ClassGuid = class;
        let mut one = Default::default();
        // SAFETY: a filter of the size that it says, and what is called with `context` as long as it is there.
        let done = unsafe { CM_Register_Notification(&filter, context, Some(told), &mut one) };
        if done != CR_SUCCESS {
            return Err(Error::other(format!(
                "Windows does not tell of new disks: {done}"
            )));
        }
        watch.watches.push(one);
    }
    Ok(watch)
}

impl Drop for Watch {
    fn drop(&mut self) {
        for one in &self.watches {
            // SAFETY: what was registered above, once. It returns after the last call ended.
            unsafe { CM_Unregister_Notification(*one) };
        }
    }
}

/// How many bytes an open disk has, which takes the right to read it, and its sectors.
fn form_of(disk: &File) -> Result<(u64, u64)> {
    let answer = ask(
        disk,
        IOCTL_DISK_GET_LENGTH_INFO,
        size_of::<GET_LENGTH_INFORMATION>(),
    )?;
    // SAFETY: what this question is answered with.
    let size = unsafe { as_told::<GET_LENGTH_INFORMATION>(&answer) }.Length as u64;
    let answer = ask(disk, IOCTL_DISK_GET_DRIVE_GEOMETRY_EX, 256)?;
    // SAFETY: what this question is answered with.
    let form = unsafe { as_told::<DISK_GEOMETRY_EX>(&answer) };
    Ok((size, form.Geometry.BytesPerSector.into()))
}

/// Opens the disk `name` for this program alone, or says why not. It takes the rights of an administrator.
pub fn open_device(name: &str) -> std::result::Result<Held, String> {
    check(name)?;
    let number = number_of(name)?;
    let said = |why: Error| format!("{name}: {why}");
    let disk = open(&name_of(number), GENERIC_READ | GENERIC_WRITE).map_err(said)?;
    if is_joined(&disk).map_err(said)? {
        return Err(format!(
            "{name}: Windows has made one disk of it and others"
        ));
    }
    let mut kept = Vec::new();
    for path in volumes().map_err(said)? {
        let is_there = |why: &Error| {
            // A drive for discs or cards that has none, or one that is no disk.
            let none = [ERROR_NOT_READY, ERROR_INVALID_FUNCTION, ERROR_NOT_SUPPORTED];
            !none
                .iter()
                .any(|code| why.raw_os_error() == Some(*code as i32))
        };
        let on = match open(&path, 0).and_then(|volume| disks_of(&volume)) {
            Ok(on) => on,
            Err(why) if !is_there(&why) => continue,
            Err(why) => return Err(format!("{path}: which disk it is on: {why}")),
        };
        if !on.contains(&number) {
            continue;
        }
        let volume = open(&path, GENERIC_READ | GENERIC_WRITE).map_err(said)?;
        tell(&volume, FSCTL_LOCK_VOLUME).map_err(|_| {
            format!(
                "{name}: a program of Windows uses a volume of it; close what is open there first"
            )
        })?;
        kept.push(volume);
    }
    // All of them are this program's now.
    for volume in &kept {
        tell(volume, FSCTL_DISMOUNT_VOLUME).map_err(said)?;
    }
    let (size, sector) = form_of(&disk).map_err(said)?;
    Ok(Held {
        size,
        sector,
        shared: false,
        written: tell(&disk, IOCTL_DISK_IS_WRITABLE).is_ok(),
        disk,
        kept,
    })
}

/// Has Windows look at the disk's partitions anew, which the guest may have changed. It mounts what it knows
/// of them once the locks are gone.
pub(super) fn let_go(disk: &File) {
    if let Err(why) = tell(disk, IOCTL_DISK_UPDATE_PROPERTIES) {
        eprintln!(
            "Windows does not look at a disk again that it has back: {}",
            text(why)
        );
    }
}
