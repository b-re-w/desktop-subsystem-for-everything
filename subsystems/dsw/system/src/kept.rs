//! Which image the user gave for the guest's system, and which edition of it. The image stays where the user
//! has it: DSW reads it there, and keeps only where that is.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

/// The image, and the edition as it calls itself.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Kept {
    pub image: PathBuf,
    pub edition: String,
    /// Which file it was, and how, when it was found to be the maker's ([`crate::identity`]).
    pub identity: String,
}

/// The edition that is taken when the user names none.
pub const EDITION: &str = "Professional";

const NAME: &str = "system-image";

/// Names another folder for all that DSW keeps, for whoever tries it without touching what it has.
const ELSEWHERE: &str = "DSW_FOLDER";

/// Where DSW keeps what is this user's.
pub fn folder() -> Result<PathBuf, String> {
    if let Some(folder) = std::env::var_os(ELSEWHERE).filter(|folder| !folder.is_empty()) {
        return Ok(folder.into());
    }
    #[cfg(windows)]
    {
        use dsx_base::user_folders::{own_folder, UserFolder};
        Ok(own_folder(UserFolder::LocalAppData)?.join("DSW"))
    }
    #[cfg(not(windows))]
    {
        let named = |name: &str| {
            let path = std::env::var_os(name).filter(|path| !path.is_empty());
            path.map(PathBuf::from)
        };
        let home = |below: &str| named("HOME").map(|home| home.join(below));
        let folder = if cfg!(target_os = "macos") {
            home("Library/Application Support/DSW")
        } else {
            let data = named("XDG_DATA_HOME").or_else(|| home(".local/share"));
            data.map(|data| data.join("dsw"))
        };
        folder.ok_or_else(|| "this user has no home folder".to_owned())
    }
}

impl Kept {
    /// What was kept in `folder`. `None` when nothing was.
    pub fn read(folder: &Path) -> Result<Option<Kept>, String> {
        let file = folder.join(NAME);
        let text = match fs::read_to_string(&file) {
            Ok(text) => text,
            Err(why) if why.kind() == ErrorKind::NotFound => return Ok(None),
            Err(why) => return Err(format!("reading {}: {why}", file.display())),
        };
        let lines: Vec<&str> = text.split_terminator('\n').collect();
        let [edition, image, identity] = lines[..] else {
            let file = file.display();
            return Err(format!("{file} is not whole: name the image again"));
        };
        Ok(Some(Kept {
            image: image.into(),
            edition: edition.to_owned(),
            identity: identity.to_owned(),
        }))
    }

    pub fn write(&self, folder: &Path) -> Result<(), String> {
        let image = self.image.to_str().filter(|image| !image.contains('\n'));
        let image = image.ok_or("the path of the image is no text")?;
        let file = folder.join(NAME);
        // Beside it first, so that no half of it is ever read.
        let fresh = folder.join(format!("{NAME}.new"));
        fs::create_dir_all(folder)
            .and_then(|()| {
                let text = format!("{}\n{image}\n{}\n", self.edition, self.identity);
                fs::write(&fresh, text)
            })
            .and_then(|()| fs::rename(&fresh, &file))
            .map_err(|why| format!("writing {}: {why}", file.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn w_fr4_the_image_that_was_named_is_known_afterwards() {
        let folder = std::env::temp_dir().join(format!("dsw-kept-{}", std::process::id()));
        assert_eq!(Kept::read(&folder), Ok(None));
        let mut kept = Kept {
            image: "D:\\내 파일\\a b.iso".into(),
            edition: EDITION.into(),
            identity: "1-2".into(),
        };
        kept.write(&folder).unwrap();
        assert_eq!(Kept::read(&folder), Ok(Some(kept.clone())));
        kept.edition = "Core".into();
        kept.write(&folder).unwrap();
        assert_eq!(Kept::read(&folder), Ok(Some(kept)));
        for part in ["Core", "Core\nD:\\a.iso\n"] {
            fs::write(folder.join(NAME), part).unwrap();
            assert!(Kept::read(&folder).is_err());
        }
        fs::remove_dir_all(folder).unwrap();
    }
}
