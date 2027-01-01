//! The account that the apps run in: a standard one, whose name the user of DSW chose. The host says the name with each
//! start, in the words that a loader gives the kernel, and Windows keeps those where any program reads them. So the name is
//! known before anybody can log on.
//!
//! The account has no password, since nobody gave one, and Windows lets such an account be used at the computer itself
//! alone. Windows' own administrator, whom a new system begins with, is turned off: nobody is then asked who logs on.

/// The word of the start that has the name behind it, as two digits for each byte of its text (UTF-16).
pub const WORD: &str = "DSWACCOUNT=";
/// The longest name of an account, in letters.
pub const LONGEST: usize = 20;

/// Whether an account can be called `name`, as Windows' documentation has it.
pub fn is_name(name: &str) -> bool {
    let len = name.encode_utf16().count();
    let is_in_use = |letter: char| letter.is_control() || "\"/\\[]:;|=,+*?<>@".contains(letter);
    (1..=LONGEST).contains(&len)
        && !name.contains(is_in_use)
        && !name.ends_with('.')
        && name.trim() == name
}

/// The word of a start that says `name`.
pub fn word(name: &str) -> String {
    let bytes = name.encode_utf16().flat_map(u16::to_le_bytes);
    let digits: String = bytes.map(|byte| format!("{byte:02X}")).collect();
    format!("{WORD}{digits}")
}

/// The name that the words of a start say. `None` when they say none that can be.
pub fn said(words: &str) -> Option<String> {
    let digits = words.split_ascii_whitespace().find_map(|one| {
        let head = one.get(..WORD.len())?;
        head.eq_ignore_ascii_case(WORD)
            .then(|| &one.as_bytes()[WORD.len()..])
    })?;
    let digit = |byte: u8| Some(char::from(byte).to_digit(16)? as u16);
    if digits.len() % 4 != 0 {
        return None;
    }
    let units = digits.chunks_exact(4).map(|four| {
        let byte = |at: usize| Some(digit(four[at])? << 4 | digit(four[at + 1])?);
        Some(byte(0)? | byte(2)? << 8)
    });
    let units: Option<Vec<u16>> = units.collect();
    String::from_utf16(&units?)
        .ok()
        .filter(|name| is_name(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn w_fr5_a_start_says_the_name_of_the_account_in_any_letters() {
        for name in ["me", "한 글", "a-b.c"] {
            assert!(is_name(name), "{name}");
            let words = format!("TESTSIGNING {} OTHER", word(name));
            assert_eq!(said(&words).as_deref(), Some(name));
            assert_eq!(said(&words.to_lowercase()).as_deref(), Some(name));
        }
        for wrong in ["", " a", "a.", "a/b", "a\nb", &"a".repeat(21)] {
            assert!(!is_name(wrong), "{wrong:?}");
            assert_eq!(said(&word(wrong)), None, "{wrong:?}");
        }
        for wrong in [
            "",
            "TESTSIGNING",
            "DSWACCOUNT=",
            "DSWACCOUNT=61",
            "DSWACCOUNT=61zz",
        ] {
            assert_eq!(said(wrong), None, "{wrong}");
        }
    }
}
