//! Which library stands for an API set: a name in an import that is no library's (`api-ms-...`,
//! `ext-ms-...`). The guest's system has the list in a library of its own, in a section named
//! `.apiset`, and its loader looks there as this does.

use crate::bytes::{part, place, wide};
use crate::pe::Image;
use crate::Result;

/// The only form of the list there is since version 10 of the system.
const VERSION: usize = 6;

/// The list, out of the library that has it.
pub struct ApiSets {
    /// The names without what follows their last hyphen, and the library of each. None for one that this
    /// system has nothing for.
    sets: Vec<(String, Option<String>)>,
    /// The list as it is in the library.
    pub list: Vec<u8>,
}

/// Whether `library` is such a name.
pub fn is_set(library: &str) -> bool {
    let first = library.get(..4).unwrap_or_default().to_ascii_lowercase();
    first == "api-" || first == "ext-"
}

/// A name as the list has it: small letters, without its ending and its last number.
fn known_as(library: &str) -> String {
    let name = library.to_ascii_lowercase();
    let name = name.strip_suffix(".dll").unwrap_or(&name);
    let (name, _) = name.rsplit_once('-').unwrap_or((name, ""));
    name.to_owned()
}

impl ApiSets {
    pub fn read(library: &[u8]) -> Result<ApiSets> {
        let image = Image::read(library)?;
        let bytes = image.laid_out();
        let list = (image.sections.iter())
            .find(|section| section.name == ".apiset")
            .and_then(|section| part(&bytes, section.at as usize, section.len as usize))
            .ok_or("it has no list of API sets")?;
        ApiSets::of(list).ok_or_else(|| "its list of API sets is cut off or of a new form".into())
    }

    fn of(list: &[u8]) -> Option<ApiSets> {
        if place(list, 0)? != VERSION {
            return None;
        }
        let text = |at: usize, len: usize| Some(wide(part(list, at, len)?));
        let (count, entries) = (place(list, 12)?, place(list, 16)?);
        let sets = (0..count).map(|index| {
            let entry = entries.checked_add(index.checked_mul(24)?)?;
            let read = |at: usize| place(list, entry.checked_add(at)?);
            let (name, known, values) = (read(4)?, read(12)?, read(16)?);
            // The first library is everybody's. Others are for one library that asks, and the kernel is
            // none of those.
            // A set that is not sealed gets its library while the system runs, and from whoever adds it then. The library
            // that is said here already, win32k's, would be taken for a wrong one if it were there before.
            const SEALED: usize = 1;
            let library = match read(20)? {
                _ if read(0)? & SEALED == 0 => None,
                0 => None,
                _ => Some(text(
                    place(list, values.checked_add(12)?)?,
                    place(list, values.checked_add(16)?)?,
                )?)
                .filter(|library| !library.is_empty()),
            };
            Some((text(name, known)?.to_ascii_lowercase(), library))
        });
        Some(ApiSets {
            sets: sets.collect::<Option<_>>()?,
            list: list.to_vec(),
        })
    }

    /// The library that stands for `set`. `None` when this system has none for it.
    pub fn library(&self, set: &str) -> Option<&str> {
        let name = known_as(set);
        let (_, library) = self.sets.iter().find(|(known, _)| *known == name)?;
        library.as_deref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn letters(text: &str) -> Vec<u8> {
        text.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    #[test]
    fn w_fr1_a_name_that_is_no_librarys_leads_to_the_library_that_stands_for_it() {
        assert!(is_set("api-ms-win-core-a-l1-1-0.dll") && is_set("EXT-MS-win-b-l1-1-0"));
        assert!(!is_set("HAL.dll") && !is_set("a"));
        let texts = ["api-one-l1-1-0", "ext-two-l1-1-0", "own.dll"].map(letters);
        let first = 28 + 2 * 24;
        let second = first + texts[0].len();
        let library = second + texts[1].len();
        let values = library + texts[2].len();
        // What the header and the two entries say, and the value of the first one.
        let known = letters("api-one-l1-1").len();
        let whole = texts[0].len();
        let mut words = vec![6, 0, 0, 2, 28, 0, 0];
        words.extend([1, first, whole, known, values, 1]);
        words.extend([1, second, whole, known, values, 0]);
        // An entry is six words, the first of flags.
        let bytes = |words: &[usize]| -> Vec<u8> {
            (words.iter())
                .flat_map(|word| (*word as u32).to_le_bytes())
                .collect()
        };
        let mut list = bytes(&words);
        list.extend(texts.concat());
        list.extend(bytes(&[0, 0, 0, library, texts[2].len()]));

        let sets = ApiSets::of(&list).unwrap();
        // Whatever the last number is.
        assert_eq!(sets.library("API-one-l1-1-3.dll"), Some("own.dll"));
        assert_eq!(sets.library("ext-two-l1-1-0.dll"), None);
        assert_eq!(sets.library("api-three-l1-1-0.dll"), None);
        // It waits for its library where it is not sealed.
        let mut open = list.clone();
        open[28] = 0;
        assert_eq!(ApiSets::of(&open).unwrap().library("api-one-l1-1-0"), None);
        for len in 0..list.len() {
            let _ = ApiSets::of(&list[..len]);
        }
        list[0] = 7;
        assert!(ApiSets::of(&list).is_none());
    }
}
