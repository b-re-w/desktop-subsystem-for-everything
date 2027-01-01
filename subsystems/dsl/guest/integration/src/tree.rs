//! A distribution's files as the search for its apps reads them. Every path is the
//! distribution's own, and a link in it leads where it leads inside the distribution.

/// What a name in a folder is, after its links were followed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    File,
    Folder,
}

pub trait Tree {
    /// The contents of the regular file at `path`, if it has at most `most` bytes.
    fn read(&self, path: &str, most: usize) -> Option<Vec<u8>>;

    /// The names in the folder at `path`; none when there is no such folder.
    fn list(&self, path: &str) -> Vec<(String, Kind)>;

    /// Whether `path` is a program.
    fn runs(&self, path: &str) -> bool;

    /// The path of the file that `path` leads to, with no link on the way.
    fn behind(&self, path: &str) -> Option<String>;

    /// A text file, whatever bytes it has.
    fn text(&self, path: &str, most: usize) -> Option<String> {
        self.read(path, most)
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
    }
}

#[cfg(test)]
pub mod fake {
    use super::{Kind, Tree};
    use std::collections::BTreeMap;

    /// Files by path; a path that others begin with is a folder. One that says `-> <path>` leads there.
    #[derive(Default)]
    pub struct Files(pub BTreeMap<String, Vec<u8>>);

    impl Files {
        pub fn with(mut self, path: &str, contents: impl AsRef<[u8]>) -> Files {
            self.0.insert(path.into(), contents.as_ref().to_vec());
            self
        }
    }

    impl Tree for Files {
        fn read(&self, path: &str, most: usize) -> Option<Vec<u8>> {
            self.0.get(path).filter(|file| file.len() <= most).cloned()
        }

        fn list(&self, path: &str) -> Vec<(String, Kind)> {
            let folder = format!("{path}/");
            let mut names: Vec<(String, Kind)> = Vec::new();
            for rest in self.0.keys().filter_map(|file| file.strip_prefix(&folder)) {
                let (name, kind) = match rest.split_once('/') {
                    Some((name, _)) => (name, Kind::Folder),
                    None => (rest, Kind::File),
                };
                if names.last().is_none_or(|(last, _)| last != name) {
                    names.push((name.into(), kind));
                }
            }
            names
        }

        fn runs(&self, path: &str) -> bool {
            self.0.contains_key(path)
        }

        fn behind(&self, path: &str) -> Option<String> {
            let text = std::str::from_utf8(self.0.get(path)?).ok()?;
            match text.strip_prefix("-> ") {
                Some(next) => self.behind(next),
                None => Some(path.to_owned()),
            }
        }
    }
}
