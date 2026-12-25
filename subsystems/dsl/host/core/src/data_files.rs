//! Where all that a distribution and its user write is on the host.
//!
//! There is no virtual disk. What each file holds is a file of its own in the folder
//! [`CONTENTS_FOLDER`], and their names, owners, modes and attributes are in a small ext4 in
//! [`NAMES_FILE`]: the kernel's `hosted_data` file system, which the guest lays over that ext4. The
//! host has the room of a file back when it is deleted. Nobody but the user looks into the folder,
//! wherever it is ([`own_folder`]).
//!
//! DSL's first builds kept everything in one ext4 as large as a user might ever need,
//! [`OLD_DISK_FILE`] in a folder of its own. A distribution with that file still opens. The guest
//! copies what is in it to the new places at its next start, changes nothing in it, and says by the
//! file [`CARRIED_FILE`] once all of it is there and on the disk. Only a start after that deletes
//! the old one. An import leaves what container engines kept in the same place
//! ([`crate::image::stores`]), and it goes the same way.

use std::io;
use std::path::{Path, PathBuf};

use dsx_base::own_folder;

use crate::kernel::{CARRIED_FILE, CONTENTS_FOLDER, NAMES_FILE, OLD_DISK_FILE};
use crate::{blank_disk, layout};

/// How large the ext4 of the names is made: with the journal, room for some 60,000 files. It holds no
/// contents, and the kernel makes it twice as large when it is full.
const NAMES: u64 = 256 << 20;

/// Makes the places for a new distribution's data at `folder`, which is not there yet.
pub fn make(folder: &Path) -> io::Result<()> {
    own_folder::make(folder)?;
    std::fs::create_dir(folder.join(CONTENTS_FOLDER))?;
    blank_disk::make(&folder.join(NAMES_FILE), NAMES)
}

/// Readies the data of the distribution `id` for a start of the kernel, which does not run, and gives
/// the folder of the old disk that the guest still has to copy from, if there is one.
pub fn ready(state: &Path, id: &str) -> io::Result<Option<PathBuf>> {
    let (folder, old_folder) = (layout::data(state, id), layout::old_data(state, id));
    let [names, contents, carried] =
        [NAMES_FILE, CONTENTS_FOLDER, CARRIED_FILE].map(|name| folder.join(name));
    let old = old_folder.join(OLD_DISK_FILE);
    let is_there = names.is_file() && contents.is_dir();
    let (is_old, is_carried) = (old.try_exists()?, carried.try_exists()?);
    if !is_there && (is_carried || !is_old) {
        // Names without contents, or the other way around, are not made anew: what is left of the
        // user's files would be lost with it. The old disk lacks what was written since the copy.
        let lacks = if names.is_file() { &contents } else { &names };
        let why = format!(
            "{} is not there, and holds the user's files",
            lacks.display()
        );
        return Err(io::Error::new(io::ErrorKind::NotFound, why));
    }
    if !is_old {
        remove(&carried)?;
        return Ok(None);
    }
    if is_carried {
        // The mark goes last, so that a removal which is cut off is done again.
        remove(&old)?;
        let _ = std::fs::remove_dir(&old_folder);
        remove(&carried)?;
        return Ok(None);
    }
    if !is_there {
        // They were not made to the end. Until the mark is there, the old disk has all that is the
        // user's.
        match std::fs::remove_dir_all(&folder) {
            Err(why) if why.kind() != io::ErrorKind::NotFound => return Err(why),
            _ => make(&folder)?,
        }
    }
    Ok(Some(old_folder))
}

/// Whether the next start copies the files of a distribution of `state` from an old disk, which takes a
/// while.
pub fn is_to_be_carried(state: &Path, id: &str) -> bool {
    layout::old_data(state, id).join(OLD_DISK_FILE).exists()
        && !layout::data(state, id).join(CARRIED_FILE).exists()
}

/// The size of the volume that `folder` is on, and what this user may still write there.
pub fn space(folder: &Path) -> io::Result<(u64, u64)> {
    let folders = [("state".to_owned(), folder.to_owned())];
    dsx_files::folder::Folders::new(&folders)?
        .space(0, b"")
        .map_err(|number| io::Error::other(format!("the host's error {number}")))
}

fn remove(file: &Path) -> io::Result<()> {
    match std::fs::remove_file(file) {
        Err(why) if why.kind() != io::ErrorKind::NotFound => Err(why),
        _ => Ok(()),
    }
}

/// Tells the user of a start that takes long: that of a distribution with an old disk, once.
pub fn tell_if_carried(state: &Path, id: &str) {
    if is_to_be_carried(state, id) {
        eprintln!(
            "dsl: the files of {id} go to a new place at this start, once: this takes a while"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "ubuntu-24.04";

    /// A state with the folder of a distribution, which has no files yet.
    fn state(name: &str) -> PathBuf {
        let state = std::env::temp_dir().join(format!("dsl-data-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&state);
        std::fs::create_dir_all(layout::distribution(&state, ID)).unwrap();
        state
    }

    /// The old disk of a distribution of DSL's first builds.
    fn old_disk(state: &Path) -> PathBuf {
        let folder = layout::old_data(state, ID);
        std::fs::create_dir(&folder).unwrap();
        let old = folder.join(OLD_DISK_FILE);
        std::fs::write(&old, "the user's files").unwrap();
        old
    }

    #[test]
    fn l_fr15_a_new_distribution_has_no_disk_as_large_as_it_may_get() {
        let state = state("new");
        let folder = layout::data(&state, ID);
        make(&folder).unwrap();
        assert!(folder.join(CONTENTS_FOLDER).is_dir());
        let names = std::fs::metadata(folder.join(NAMES_FILE)).unwrap().len();
        assert_eq!(names, NAMES);
        assert_eq!(ready(&state, ID).unwrap(), None);
        std::fs::remove_dir_all(&state).unwrap();
    }

    #[test]
    fn l_fr15_an_old_disk_is_kept_until_the_guest_has_carried_all_of_it() {
        let state = state("old");
        let old = old_disk(&state);
        // However often a start is cut off before the end.
        for _ in 0..3 {
            assert_eq!(ready(&state, ID).unwrap().as_deref(), old.parent());
            assert!(is_to_be_carried(&state, ID));
            assert_eq!(std::fs::read(&old).unwrap(), b"the user's files");
        }
        let folder = layout::data(&state, ID);
        std::fs::write(folder.join(CONTENTS_FOLDER).join("1"), "copied").unwrap();
        std::fs::write(folder.join(CARRIED_FILE), "").unwrap();
        assert!(!is_to_be_carried(&state, ID));
        for _ in 0..2 {
            assert_eq!(ready(&state, ID).unwrap(), None);
            assert!(!old.parent().unwrap().exists());
            assert!(!folder.join(CARRIED_FILE).exists());
            assert!(folder.join(CONTENTS_FOLDER).join("1").is_file());
        }
        std::fs::remove_dir_all(&state).unwrap();
    }

    #[test]
    fn l_fr15_what_is_left_of_the_new_places_stays_beside_the_old_disk() {
        let state = state("alone");
        let old = old_disk(&state);
        let folder = layout::data(&state, ID);
        let written = folder.join(CONTENTS_FOLDER).join("1");
        std::fs::create_dir_all(written.parent().unwrap()).unwrap();
        std::fs::write(&written, "since the copy").unwrap();
        std::fs::write(folder.join(CARRIED_FILE), "").unwrap();
        // Not at this start, and not at the one after it.
        for _ in 0..2 {
            let why = ready(&state, ID).unwrap_err();
            assert!(why.to_string().contains(NAMES_FILE), "{why}");
            assert!(old.exists() && written.exists());
        }
        // Places that were not made to the end have no mark, and are made again.
        std::fs::remove_file(folder.join(CARRIED_FILE)).unwrap();
        assert!(ready(&state, ID).unwrap().is_some());
        assert!(old.exists() && folder.join(NAMES_FILE).is_file());
        std::fs::remove_dir_all(&state).unwrap();
    }

    #[test]
    fn l_fr15_files_that_are_missing_are_told_and_not_made_anew() {
        let state = state("missing");
        let folder = layout::data(&state, ID);
        make(&folder).unwrap();
        std::fs::remove_file(folder.join(NAMES_FILE)).unwrap();
        let why = ready(&state, ID).unwrap_err();
        assert!(why.to_string().contains(NAMES_FILE), "{why}");
        assert!(!folder.join(NAMES_FILE).exists());
        std::fs::remove_dir_all(&state).unwrap();
    }

    /// The folder of a distribution that is there already keeps who may look into it. The new one in it
    /// is the user's alone.
    #[cfg(windows)]
    #[test]
    fn l_fr15_the_files_of_an_old_disk_go_where_no_other_user_looks() {
        use dsx_base::folder_access::{access_list, protect_folder_as};
        let state = state("closed");
        let user = dsx_base::user::current_user_sid().unwrap();
        let every_user = format!("D:P(A;OICI;FA;;;{user})(A;OICI;0x1301bf;;;AU)");
        let distribution = layout::distribution(&state, ID);
        protect_folder_as(&distribution, &every_user).unwrap();
        old_disk(&state);
        assert!(ready(&state, ID).unwrap().is_some());
        let is_open = |path: &Path| access_list(path).unwrap().contains(";;;AU)");
        assert!(is_open(&distribution));
        let folder = layout::data(&state, ID);
        for path in [
            folder.join(NAMES_FILE),
            folder.join(CONTENTS_FOLDER),
            folder,
        ] {
            assert!(!is_open(&path), "{}", path.display());
        }
        std::fs::remove_dir_all(&state).unwrap();
    }
}
