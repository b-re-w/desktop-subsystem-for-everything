//! Installs and removes distributions.
//!
//! Everything of an install is made in a folder of its own ([`layout::installing`]) and goes to its
//! place in one step at the end, so a download that was cut off, an image that is not the
//! publisher's or a computer that lost its power never leaves half a distribution. What a cut
//! off download already has is kept for the next try. An image is read only once its SHA-256 is
//! the pinned one.

use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::choosing;
use crate::distros::{Installed, Pin};
use crate::image::{erofs, iso, squashfs, tar};
use crate::integration::menu;
use crate::lock::Lock;
use crate::running::Running;
use crate::{blank_disk, layout, terminal_profiles, wsl};

/// What an install asks of the host.
pub trait Host {
    /// Downloads the image of `pin` to a file, going on with what the file already has.
    fn fetch(&mut self, pin: &Pin, to: &Path) -> Result<(), String>;
    /// How many bytes this user may still write where `folder` is.
    fn room(&self, folder: &Path) -> io::Result<u64>;
    /// Tells the user what is being done.
    fn say(&mut self, what: &str);
}

/// This computer.
pub struct Computer;

impl Host for Computer {
    fn fetch(&mut self, pin: &Pin, to: &Path) -> Result<(), String> {
        crate::fetch::fetch(pin, to)
    }

    fn room(&self, folder: &Path) -> io::Result<u64> {
        let folders = [("state".to_owned(), folder.to_owned())];
        dsx_files::folder::Folders::new(&folders)?
            .space(0, b"")
            .map(|(_, free)| free)
            .map_err(|number| io::Error::other(format!("the host's error {number}")))
    }

    fn say(&mut self, what: &str) {
        eprintln!("dsl: {what}");
    }
}

pub fn read_installed(state: &Path) -> Installed {
    Installed::parse(&std::fs::read_to_string(layout::installed(state)).unwrap_or_default())
}

fn write_installed(state: &Path, installed: &Installed) -> Result<(), String> {
    let path = layout::installed(state);
    let fresh = path.with_extension("new");
    let write = || {
        let mut file = File::create(&fresh)?;
        file.write_all(installed.to_text().as_bytes())?;
        file.sync_all()?;
        std::fs::rename(&fresh, &path)
    };
    write().map_err(|why| format!("{}: {why}", path.display()))
}

/// Holds the user's distributions for a change: one at a time.
fn change(state: &Path) -> Result<Lock, String> {
    if !wsl::may_write(state) {
        return Err(format!("{} is a place of WSL's", state.display()));
    }
    layout::make_folder(state).map_err(|why| format!("{}: {why}", state.display()))?;
    let path = layout::changing(state);
    Lock::take(&path)
        .map_err(|why| format!("{}: {why}", path.display()))?
        .ok_or_else(|| "another `dsl` is installing or removing a distribution".to_owned())
}

/// Installs the distribution of `pin`, from `image` when the user has its image already.
pub fn install(
    state: &Path,
    pin: &Pin,
    image: Option<&Path>,
    host: &mut dyn Host,
) -> Result<(), String> {
    let _change = change(state)?;
    let mut installed = read_installed(state);
    installed.add_pinned(pin).map_err(|why| why.to_string())?;
    let work = layout::installing(state, &pin.id);
    let at = |path: &Path, why: io::Error| format!("{}: {why}", path.display());
    layout::make_folder(&work).map_err(|why| at(&work, why))?;

    let downloaded = work.join("image");
    let had = match image {
        Some(_) => pin.download,
        None => std::fs::metadata(&downloaded).map_or(0, |file| file.len()),
    };
    let needed = pin.disk + pin.download.saturating_sub(had);
    let room = host.room(&work).map_err(|why| at(&work, why))?;
    if room < needed {
        return Err(format!(
            "{} needs {} of free space where {} is, and there is {}",
            pin.id,
            size(needed),
            state.display(),
            size(room)
        ));
    }
    if image.is_none() {
        host.say(&format!("downloading {} ({})", pin.id, size(pin.download)));
        host.fetch(pin, &downloaded)?;
    }
    let image = image.unwrap_or(&downloaded);
    let sum = sum_of(image).map_err(|why| at(image, why))?;
    if sum != pin.sha256 {
        if image == downloaded {
            let _ = std::fs::remove_file(&downloaded);
        }
        return Err(format!(
            "{} is not the image its publisher made: its SHA-256 is {sum} and has to be {}",
            image.display(),
            pin.sha256
        ));
    }

    host.say(&format!("making the disk of {}", pin.id));
    let new = work.join("new");
    // What an install that was cut off here left.
    clear(&new)?;
    let made = make(pin, image, &new);
    if made.is_err() {
        let _ = std::fs::remove_dir_all(&new);
    }
    made.map_err(|why| format!("the disk of {} could not be made: {why}", pin.id))?;

    let place = layout::distribution(state, &pin.id);
    // It is not installed, so what is there was being removed, or was not installed to the end.
    clear(&place)?;
    let parent = place.parent().expect("a distribution is in a folder");
    layout::make_folder(parent).map_err(|why| at(parent, why))?;
    std::fs::rename(&new, &place).map_err(|why| at(&place, why))?;
    write_installed(state, &installed)?;
    let _ = std::fs::remove_dir_all(&work);
    // The distribution is there whether or not the terminal program lists it.
    if let Err(why) = terminal_profiles::follow(state, installed.ids()) {
        host.say(&why);
    }
    Ok(())
}

/// Removes a distribution and its disks. `running` holds the user's DSL still meanwhile: a kernel
/// that runs has the disks open.
pub fn remove(state: &Path, id: &str) -> Result<(), String> {
    let _change = change(state)?;
    let _still = Running::take(state)
        .map_err(|why| format!("{}: {why}", layout::running(state).display()))?
        .ok_or(
            "DSL is running, and a distribution is removed only while it is not: `dsl stop --all`",
        )?;
    let mut installed = read_installed(state);
    installed.remove(id).map_err(|why| why.to_string())?;
    // First it is no longer installed, so it never starts from a folder that is half removed.
    write_installed(state, &installed)?;
    choosing::forget(state, id)?;
    clear(&layout::distribution(state, id))?;
    menu::clear(state, installed.ids())?;
    terminal_profiles::follow(state, installed.ids())
}

fn clear(folder: &Path) -> Result<(), String> {
    match std::fs::remove_dir_all(folder) {
        Err(why) if why.kind() != io::ErrorKind::NotFound => {
            Err(format!("{}: {why}", folder.display()))
        }
        _ => Ok(()),
    }
}

/// Makes a distribution's folder, as [`layout`] has it, at `new`.
fn make(pin: &Pin, image: &Path, new: &Path) -> io::Result<()> {
    let system = new.join(layout::SYSTEM);
    let data = new.join(layout::DATA);
    std::fs::create_dir_all(&system)?;
    std::fs::create_dir_all(&data)?;
    let disk = File::create_new(system.join(crate::kernel::SYSTEM_FILE))?;
    let mut writer = erofs::Writer::new(BufWriter::with_capacity(1 << 20, &disk))?;
    let image = BufReader::with_capacity(1 << 20, File::open(image)?);
    match pin.kind.as_str() {
        "rootfs" => {
            let mut unpacked = lzma_rust2::XzReader::new(image, true);
            tar::read(&mut unpacked, &mut writer)?;
            // To the end: what is after the files is checked with them.
            io::copy(&mut unpacked, &mut io::sink())?;
        }
        "iso" => {
            let mut image = image;
            let (begin, _) = iso::find(&mut image, &["casper", "filesystem.squashfs"])?;
            squashfs::read(image, begin, &mut writer)?;
        }
        kind => {
            return Err(crate::image::wrong(format!(
                "an image cannot be of kind {kind}"
            )))
        }
    }
    writer.finish()?;
    disk.sync_all()?;
    blank_disk::make(&data.join(crate::kernel::DATA_FILE), blank_disk::LARGEST)
}

/// The SHA-256 of a file, in lower-case hexadecimal.
pub(crate) fn sum_of(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut sum = Sha256::new();
    let mut bytes = vec![0; 1 << 20];
    loop {
        match file.read(&mut bytes)? {
            0 => break,
            length => sum.update(&bytes[..length]),
        }
    }
    Ok(sum
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

fn size(bytes: u64) -> String {
    match bytes {
        0..=999_999_999 => format!("{} MB", bytes.div_ceil(1_000_000)),
        _ => format!("{:.1} GB", bytes as f64 / 1e9),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// A computer whose downloads are these bytes.
    struct Fake {
        image: Vec<u8>,
        room: u64,
        fetched: usize,
    }

    impl Host for Fake {
        fn fetch(&mut self, _pin: &Pin, to: &Path) -> Result<(), String> {
            self.fetched += 1;
            std::fs::write(to, &self.image).map_err(|why| why.to_string())
        }

        fn room(&self, _folder: &Path) -> io::Result<u64> {
            Ok(self.room)
        }

        fn say(&mut self, _what: &str) {}
    }

    /// A tarball of no files, compressed as a publisher's is.
    fn image() -> Vec<u8> {
        let mut writer =
            lzma_rust2::XzWriter::new(Vec::new(), lzma_rust2::XzOptions::with_preset(1)).unwrap();
        writer.write_all(&[0; 1024]).unwrap();
        writer.finish().unwrap()
    }

    fn pin(image: &[u8]) -> Pin {
        Pin {
            id: "ubuntu-24.04".into(),
            processor: "x86_64".into(),
            kind: "rootfs".into(),
            sha256: Sha256::digest(image)
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect(),
            url: "https://dsl.invalid/image".into(),
            download: image.len() as u64,
            disk: 10_000,
        }
    }

    fn state(name: &str) -> PathBuf {
        let state = std::env::temp_dir().join(format!("dsl-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&state);
        state
    }

    #[test]
    fn l_fr2_an_install_makes_the_publishers_disk_and_a_blank_one() {
        let state = state("install");
        let image = image();
        let pin = pin(&image);
        let mut host = Fake {
            image,
            room: 1 << 40,
            fetched: 0,
        };
        install(&state, &pin, None, &mut host).unwrap();
        assert!(read_installed(&state).contains(&pin.id));
        let disk = std::fs::read(layout::system_disk(&state, &pin.id)).unwrap();
        assert_eq!(erofs::read::all(&disk).len(), 1);
        assert_eq!(
            std::fs::metadata(layout::data_disk(&state, &pin.id))
                .unwrap()
                .len(),
            blank_disk::LARGEST
        );
        assert!(!layout::installing(&state, &pin.id).exists());
        assert!(install(&state, &pin, None, &mut host).is_err());

        remove(&state, &pin.id).unwrap();
        assert!(read_installed(&state).ids().is_empty());
        assert!(!layout::distribution(&state, &pin.id).exists());
        std::fs::remove_dir_all(&state).unwrap();
    }

    #[test]
    fn l_fr2_a_broken_download_leaves_no_distribution() {
        let state = state("broken");
        let whole = image();
        let pin = pin(&whole);
        let mut broken = whole.clone();
        broken[20] ^= 1;
        let mut host = Fake {
            image: broken,
            room: 1 << 40,
            fetched: 0,
        };
        let why = install(&state, &pin, None, &mut host).unwrap_err();
        assert!(why.contains("SHA-256"), "{why}");
        assert!(read_installed(&state).ids().is_empty());
        assert!(!layout::distribution(&state, &pin.id).exists());
        assert!(!layout::installing(&state, &pin.id).join("image").exists());

        // The next try fetches it anew and installs.
        host.image = whole;
        install(&state, &pin, None, &mut host).unwrap();
        assert_eq!(host.fetched, 2);
        std::fs::remove_dir_all(&state).unwrap();
    }

    #[test]
    fn l_fr2_an_image_that_cannot_be_read_leaves_no_distribution() {
        let state = state("unreadable");
        let image = b"not a tarball".to_vec();
        let mut host = Fake {
            image: image.clone(),
            room: 1 << 40,
            fetched: 0,
        };
        assert!(install(&state, &pin(&image), None, &mut host).is_err());
        assert!(read_installed(&state).ids().is_empty());
        assert!(!layout::distribution(&state, "ubuntu-24.04").exists());
        std::fs::remove_dir_all(&state).unwrap();
    }

    #[test]
    fn l_fr2_nothing_is_downloaded_where_there_is_no_room() {
        let state = state("room");
        let image = image();
        let pin = pin(&image);
        let room = pin.disk + pin.download - 1;
        let mut host = Fake {
            image,
            room,
            fetched: 0,
        };
        let why = install(&state, &pin, None, &mut host).unwrap_err();
        assert!(why.contains("free space"), "{why}");
        assert_eq!(host.fetched, 0);
        std::fs::remove_dir_all(&state).unwrap();
    }

    #[test]
    fn a_distribution_is_not_removed_while_dsl_runs() {
        let state = state("running");
        let image = image();
        let pin = pin(&image);
        install(
            &state,
            &pin,
            None,
            &mut Fake {
                image,
                room: 1 << 40,
                fetched: 0,
            },
        )
        .unwrap();
        let running = Lock::take(&layout::running(&state)).unwrap();
        assert!(running.is_some());
        let why = remove(&state, &pin.id).unwrap_err();
        assert!(why.contains("dsl stop"), "{why}");
        assert!(layout::system_disk(&state, &pin.id).exists());
        drop(running);
        remove(&state, &pin.id).unwrap();
        std::fs::remove_dir_all(&state).unwrap();
    }
}
