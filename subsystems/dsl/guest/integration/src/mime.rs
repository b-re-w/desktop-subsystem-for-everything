//! Which extensions the files of a MIME type have, from the distribution's shared MIME database.

use std::collections::HashMap;

use crate::tree::Tree;

/// The most `globs2` is read of; the whole database is some 100 KB.
const MAX_GLOBS: usize = 8 * 1024 * 1024;

/// The most extensions of one type.
const MAX_EXTENSIONS: usize = 32;

#[derive(Debug, Default)]
pub struct Extensions(HashMap<String, Vec<String>>);

impl Extensions {
    /// Reads the database in each of the folders `data`, the first of which counts most.
    pub fn read(tree: &dyn Tree, data: &[String]) -> Extensions {
        let mut all = Extensions::default();
        for folder in data {
            if let Some(text) = tree.text(&format!("{folder}/mime/globs2"), MAX_GLOBS) {
                all.add(&text);
            }
        }
        all
    }

    /// The lines are `<weight>:<type>:<pattern>[:<flags>]`, the heaviest first.
    fn add(&mut self, text: &str) {
        for line in text.lines().filter(|line| !line.starts_with('#')) {
            let mut parts = line.splitn(4, ':');
            let (Some(_), Some(mime), Some(pattern)) = (parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            // Only a pattern of the kind `*.ext` is an extension.
            let Some(extension) = pattern.strip_prefix("*.") else {
                continue;
            };
            let plain = !extension.is_empty()
                && extension.len() <= 32
                && extension
                    .chars()
                    .all(|c| c.is_alphanumeric() || "._-+".contains(c));
            if !plain {
                continue;
            }
            let extension = extension.to_lowercase();
            let known = self.0.entry(mime.to_ascii_lowercase()).or_default();
            if known.len() < MAX_EXTENSIONS && !known.contains(&extension) {
                known.push(extension);
            }
        }
    }

    pub fn of(&self, mime: &str) -> &[String] {
        self.0.get(mime).map_or(&[], Vec::as_slice)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lfr5_a_types_extensions_come_from_the_distributions_database() {
        let mut extensions = Extensions::default();
        extensions.add(
            "# comment\n80:image/jpeg:*.jpg\n50:image/jpeg:*.JPEG:cs\n50:image/jpeg:*.jpg\n\
             50:text/x-makefile:makefile\n50:text/x-readme:readme*\n50:x/y:*.[ch]\n\
             50:application/x-compressed-tar:*.tar.gz\nbroken\n",
        );
        assert_eq!(extensions.of("image/jpeg"), ["jpg", "jpeg"]);
        assert_eq!(extensions.of("application/x-compressed-tar"), ["tar.gz"]);
        assert!(extensions.of("text/x-makefile").is_empty());
        assert!(extensions.of("x/y").is_empty());
    }
}
