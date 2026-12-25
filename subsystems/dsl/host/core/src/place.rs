//! Where each distribution's folder is: in the user's state, or in the folder that the user chose for it
//! (`dsl install --location`, `dsl move`).
//!
//! A chosen place is written down in a file of its own ([`layout::place`]). While a distribution is made
//! there or goes there, the file also says which other folder has files of it, and which of the two
//! counts, so that whatever ends the command early leaves one whole distribution, and the next command
//! that changes anything clears the other folder. Of a folder of the user's only what DSL put into it is
//! ever deleted.

use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use dsx_base::own_folder;

use crate::install::Host;
use crate::{layout, moving, wsl};

/// Where a distribution is, and the other folder that has some of it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Place {
    at: PathBuf,
    other: Option<(Other, PathBuf)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Other {
    /// Has files that nothing needs: a copy that is not whole yet, or what is left of the one that was
    /// moved.
    Spare,
    /// The whole folder is about to have this name, or has it already.
    Next,
}

impl Other {
    fn word(self) -> &'static str {
        match self {
            Other::Spare => "spare",
            Other::Next => "next",
        }
    }
}

fn read(state: &Path, id: &str) -> io::Result<Option<Place>> {
    let text = match std::fs::read_to_string(layout::place(state, id)) {
        Err(why) if why.kind() == io::ErrorKind::NotFound => return Ok(None),
        text => text?,
    };
    let mut lines = text.lines();
    let at = lines.next().filter(|at| !at.is_empty());
    let at = at.ok_or_else(|| io::Error::other("it does not say where the distribution is"))?;
    let other = lines.next().and_then(|line| {
        let (word, folder) = line.split_once(' ')?;
        let word = [Other::Spare, Other::Next]
            .into_iter()
            .find(|other| other.word() == word)?;
        Some((word, folder.into()))
    });
    Ok(Some(Place {
        at: at.into(),
        other,
    }))
}

/// Writes down where a distribution is, in one piece.
fn write(state: &Path, id: &str, place: &Place) -> io::Result<()> {
    let path = layout::place(state, id);
    if place.other.is_none() && place.at == layout::own_place(state, id) {
        return remove_file(&path);
    }
    let text = |folder: &Path| {
        let text = folder.to_str().filter(|text| !text.contains(['\n', '\r']));
        text.map(str::to_owned)
            .ok_or_else(|| io::Error::other(format!("{} is no plain text", folder.display())))
    };
    let mut lines = format!("{}\n", text(&place.at)?);
    if let Some((word, folder)) = &place.other {
        lines += &format!("{} {}\n", word.word(), text(folder)?);
    }
    replace(&path, lines.as_bytes())
}

/// Replaces a file, whose folder may not be there yet. The new one is on the disk when this returns.
pub(crate) fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let folder = path.parent().expect("a file is in a folder");
    layout::make_folder(folder)?;
    let fresh = path.with_extension("new");
    let mut file = File::create(&fresh)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(&fresh, path)?;
    sync_folder(folder)
}

/// Returns when the names in a folder are on the disk. Windows keeps them in its journal.
pub(crate) fn sync_folder(folder: &Path) -> io::Result<()> {
    match cfg!(windows) {
        true => Ok(()),
        false => File::open(folder)?.sync_all(),
    }
}

fn remove_file(path: &Path) -> io::Result<()> {
    match std::fs::remove_file(path) {
        Err(why) if why.kind() != io::ErrorKind::NotFound => Err(why),
        _ => Ok(()),
    }
}

/// The folder of the distribution `id`.
pub fn of(state: &Path, id: &str) -> PathBuf {
    match read(state, id) {
        Ok(None) => layout::own_place(state, id),
        Ok(Some(place)) => match place.other {
            // It got its new name, and the command ended before it could write that down.
            Some((Other::Next, next)) if !place.at.exists() && next.exists() => next,
            _ => place.at,
        },
        Err(why) => {
            // Nothing is there, so whoever looks for a file of the distribution says so.
            let path = layout::place(state, id);
            eprintln!("dsl: {}: {why}", path.display());
            path.join("unknown")
        }
    }
}

fn at(path: &Path) -> impl Fn(io::Error) -> String + '_ {
    move |why| format!("{}: {why}", path.display())
}

/// The folder that the user names for a distribution, which must be a new or an empty one.
pub fn chosen(state: &Path, folder: &Path) -> Result<PathBuf, String> {
    let folder = std::path::absolute(folder).map_err(at(folder))?;
    let refused = |why: &str| Err(format!("{}: {why}", folder.display()));
    if folder.parent().is_none() {
        return refused("a distribution needs a folder of its own on a drive");
    }
    if !wsl::may_write(&folder) {
        return refused("it is a place of WSL's");
    }
    let state = std::path::absolute(state).map_err(at(state))?;
    if folder.starts_with(&state) || state.starts_with(&folder) {
        return refused("DSL keeps other things there");
    }
    match std::fs::read_dir(&folder) {
        Ok(mut entries) => {
            if entries.next().is_some() {
                return refused("it is not empty");
            }
        }
        Err(why) if why.kind() == io::ErrorKind::NotFound => {}
        Err(why) => return Err(at(&folder)(why)),
    }
    Ok(folder)
}

/// Makes `folder` ready to be a distribution's: it is there, empty, and the user's alone.
pub(crate) fn make_empty(folder: &Path) -> io::Result<()> {
    if let Some(parent) = folder.parent() {
        layout::make_folder(parent)?;
    }
    match std::fs::remove_dir(folder) {
        Err(why) if why.kind() != io::ErrorKind::NotFound => return Err(why),
        _ => {}
    }
    own_folder::make(folder)
}

/// Says that a distribution is being made at `folder`, which is not installed yet.
pub(crate) fn begin(state: &Path, id: &str, folder: &Path) -> io::Result<()> {
    let place = Place {
        at: layout::own_place(state, id),
        other: Some((Other::Spare, folder.to_owned())),
    };
    write(state, id, &place)
}

/// Says that the distribution is at `folder`, and only there.
pub(crate) fn settle(state: &Path, id: &str, folder: &Path) -> io::Result<()> {
    let place = Place {
        at: folder.to_owned(),
        other: None,
    };
    write(state, id, &place)
}

/// Clears what commands that ended early left behind, of every distribution.
pub(crate) fn tidy(state: &Path) -> Result<(), String> {
    let folder = layout::distributions(state);
    let entries = match std::fs::read_dir(&folder) {
        Err(why) if why.kind() == io::ErrorKind::NotFound => return Ok(()),
        entries => entries.map_err(at(&folder))?,
    };
    for entry in entries {
        let name = entry.map_err(at(&folder))?.file_name();
        let id = name
            .to_str()
            .and_then(|name| name.strip_suffix(layout::PLACE));
        if let Some(id) = id {
            tidy_one(state, id)?;
        }
    }
    Ok(())
}

fn tidy_one(state: &Path, id: &str) -> Result<(), String> {
    let path = layout::place(state, id);
    let Some(place) = read(state, id).map_err(at(&path))? else {
        return Ok(());
    };
    let whole = of(state, id);
    match &place.other {
        None => return Ok(()),
        Some((Other::Next, _)) => {}
        Some((Other::Spare, spare)) => clear(spare)?,
    }
    settle(state, id, &whole).map_err(at(&path))
}

/// Deletes what is a distribution's in `folder`, and the folder when nothing else is in it.
pub(crate) fn clear(folder: &Path) -> Result<(), String> {
    for name in layout::OF_A_DISTRIBUTION {
        let path = folder.join(name);
        let gone = match std::fs::symlink_metadata(&path) {
            Ok(about) if about.is_dir() => std::fs::remove_dir_all(&path),
            Ok(_) => std::fs::remove_file(&path),
            Err(why) => Err(why),
        };
        match gone {
            Err(why) if why.kind() != io::ErrorKind::NotFound => return Err(at(&path)(why)),
            _ => {}
        }
    }
    match std::fs::remove_dir(folder) {
        Err(why)
            if ![io::ErrorKind::NotFound, io::ErrorKind::DirectoryNotEmpty]
                .contains(&why.kind()) =>
        {
            Err(at(folder)(why))
        }
        _ => Ok(()),
    }
}

/// Forgets the place of a distribution that is no longer there.
pub(crate) fn forget(state: &Path, id: &str) -> Result<(), String> {
    let path = layout::place(state, id);
    remove_file(&path).map_err(at(&path))
}

/// Takes the distribution `id` to `folder`, which [`chosen`] gave. Nothing has its files open. Until all
/// of it is there the old folder counts.
pub(crate) fn take(
    state: &Path,
    id: &str,
    folder: &Path,
    host: &mut dyn Host,
) -> Result<(), String> {
    let old = of(state, id);
    let path = layout::place(state, id);
    let say = |other, there: &Path| {
        let place = Place {
            at: there.to_owned(),
            other: Some(other),
        };
        write(state, id, &place).map_err(at(&path))
    };
    if !old.is_dir() {
        return Err(format!("{} is not there", old.display()));
    }
    // On the same volume nothing is copied: the folder gets another name.
    say((Other::Next, folder.to_owned()), &old)?;
    let named = layout::make_folder(folder.parent().expect("it is no root"))
        .and_then(|()| match std::fs::remove_dir(folder) {
            Err(why) if why.kind() != io::ErrorKind::NotFound => Err(why),
            _ => Ok(()),
        })
        .and_then(|()| std::fs::rename(&old, folder));
    match named {
        Ok(()) => {
            settle(state, id, folder).map_err(at(&path))?;
            // It brought along who may look into its old place.
            return own_folder::close(folder).map_err(at(folder));
        }
        Err(why) if why.kind() == io::ErrorKind::CrossesDevices => {}
        Err(why) => {
            settle(state, id, &old).map_err(at(&path))?;
            return Err(at(folder)(why));
        }
    }

    say((Other::Spare, folder.to_owned()), &old)?;
    let copied = make_empty(folder)
        .map_err(at(folder))
        .and_then(|()| moving::copy(&old, folder, host));
    if let Err(why) = copied {
        clear(folder)?;
        settle(state, id, &old).map_err(at(&path))?;
        return Err(why);
    }
    // From here on the new folder counts.
    say((Other::Spare, old.clone()), folder)?;
    clear(&old)?;
    settle(state, id, folder).map_err(at(&path))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "mine";

    fn scratch(name: &str) -> (PathBuf, PathBuf) {
        let folder = std::env::temp_dir().join(format!("dsl-place-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let state = folder.join("state");
        std::fs::create_dir_all(layout::distributions(&state)).unwrap();
        (state, folder.join("chosen"))
    }

    fn put(folder: &Path, text: &str) {
        std::fs::create_dir_all(folder.join(layout::SYSTEM)).unwrap();
        std::fs::write(folder.join(layout::SYSTEM).join("file"), text).unwrap();
    }

    fn holds(state: &Path) -> Option<String> {
        std::fs::read_to_string(of(state, ID).join(layout::SYSTEM).join("file")).ok()
    }

    struct Quiet;
    impl Host for Quiet {
        fn fetch(&mut self, _: &crate::distros::Pin, _: &Path) -> Result<(), String> {
            unreachable!("nothing is downloaded")
        }
        fn room(&self, _: &Path) -> io::Result<u64> {
            Ok(u64::MAX)
        }
        fn say(&mut self, _: &str) {}
    }

    #[test]
    fn l_fr15_a_moved_distribution_is_whole_at_its_new_place_and_gone_from_the_old_one() {
        let (state, chosen_folder) = scratch("move");
        let own = layout::own_place(&state, ID);
        put(&own, "whole");
        let to = chosen(&state, &chosen_folder).unwrap();
        take(&state, ID, &to, &mut Quiet).unwrap();
        assert_eq!(of(&state, ID), to);
        assert_eq!(holds(&state).as_deref(), Some("whole"));
        assert!(!own.exists());
        // And back, after which nothing of the place is written down.
        take(&state, ID, &own, &mut Quiet).unwrap();
        assert_eq!(holds(&state).as_deref(), Some("whole"));
        assert!(!to.exists() && !layout::place(&state, ID).exists());
        std::fs::remove_dir_all(state.parent().unwrap()).unwrap();
    }

    #[test]
    fn l_fr15_a_move_that_ends_early_leaves_one_whole_distribution() {
        let (state, to) = scratch("cut");
        let own = layout::own_place(&state, ID);
        let say = |at: &Path, other, folder: &Path| {
            let place = Place {
                at: at.to_owned(),
                other: Some((other, folder.to_owned())),
            };
            write(&state, ID, &place).unwrap();
        };
        let is_whole_after_the_next_command = |place: &Path, spare: &Path| {
            assert_eq!(holds(&state).as_deref(), Some("whole"));
            tidy(&state).unwrap();
            assert_eq!(of(&state, ID), place);
            assert_eq!(holds(&state).as_deref(), Some("whole"));
            assert!(!spare.exists());
        };
        // In the middle of the copy.
        put(&own, "whole");
        put(&to, "wh");
        say(&own, Other::Spare, &to);
        is_whole_after_the_next_command(&own, &to);
        // Before the folder got its new name, and after it did.
        say(&own, Other::Next, &to);
        is_whole_after_the_next_command(&own, &to);
        say(&own, Other::Next, &to);
        std::fs::rename(&own, &to).unwrap();
        is_whole_after_the_next_command(&to, &own);
        // While the old one is deleted.
        put(&own, "wh");
        say(&to, Other::Spare, &own);
        is_whole_after_the_next_command(&to, &own);
        std::fs::remove_dir_all(state.parent().unwrap()).unwrap();
    }

    #[test]
    fn l_fr15_only_an_empty_folder_is_taken_and_the_users_files_in_it_stay() {
        let (state, folder) = scratch("users");
        std::fs::create_dir(&folder).unwrap();
        assert_eq!(chosen(&state, &folder).unwrap(), folder);
        put(&folder, "a distribution's");
        std::fs::write(folder.join("letter"), "the user's").unwrap();
        assert!(chosen(&state, &folder).unwrap_err().contains("not empty"));
        clear(&folder).unwrap();
        assert!(folder.join("letter").exists() && !folder.join(layout::SYSTEM).exists());
        assert!(chosen(&state, &state.join("in")).is_err());
        assert!(chosen(&state, state.parent().unwrap()).is_err());
        assert!(chosen(&state, state.ancestors().last().unwrap()).is_err());
        std::fs::remove_dir_all(state.parent().unwrap()).unwrap();
    }
}
