//! Whether an image is the one that the system's maker gives: by its SHA-256, which the maker's page for
//! the image has in a table, one for each language.

use std::io::{self, Read};

use sha2::{Digest, Sha256};

/// The maker's page for the image. Nothing else is ever asked for it.
pub const PAGE: &str = "https://www.microsoft.com/en-us/software-download/windows11";

/// Those that were on the page when this was written: with these no page is asked.
const KNOWN: &[&str] = &["BD4307DF32BC8AF33B39CCECB1174AEB345386630F89A2B86C7A4E36B55EA650"];

pub type Sum = [u8; 32];

/// The sum of everything in `file`. `told` hears how much was read so far.
pub fn of(file: &mut dyn Read, told: &mut dyn FnMut(u64)) -> io::Result<Sum> {
    let mut sum = Sha256::new();
    let mut room = vec![0; 1 << 20];
    let mut all = 0;
    loop {
        let count = match file.read(&mut room) {
            Err(why) if why.kind() == io::ErrorKind::Interrupted => continue,
            count => count?,
        };
        if count == 0 {
            return Ok(sum.finalize().into());
        }
        sum.update(&room[..count]);
        all += count as u64;
        told(all);
    }
}

fn read(text: &str) -> Option<Sum> {
    let mut sum = [0; 32];
    if text.len() != 64 {
        return None;
    }
    for (index, byte) in sum.iter_mut().enumerate() {
        *byte = u8::from_str_radix(text.get(index * 2..index * 2 + 2)?, 16).ok()?;
    }
    Some(sum)
}

/// Whether `sum` is one that is known without the page.
pub fn is_known(sum: &Sum) -> bool {
    KNOWN.iter().any(|known| read(known).as_ref() == Some(sum))
}

/// The sums in the text of the maker's page: every word of 64 digits of base 16.
pub fn on_page(page: &str) -> Vec<Sum> {
    page.split(|letter: char| !letter.is_ascii_alphanumeric())
        .filter_map(read)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn w_fr4_an_image_is_the_makers_when_its_sum_is_on_the_makers_page() {
        let mut told = 0;
        let sum = of(&mut &b"image"[..], &mut |all| told = all).unwrap();
        assert_eq!(told, 5);
        let text = sum.map(|byte| format!("{byte:02x}")).concat();
        let upper = text.to_uppercase();
        let page = format!("<td>English</td><td>{upper}</td><td>{text}0</td>");
        assert_eq!(on_page(&page), [sum]);
        assert!(on_page("<td>none</td>").is_empty() && !is_known(&sum));
        assert!(is_known(&read(KNOWN[0]).unwrap()));
        assert!(PAGE.starts_with("https://www.microsoft.com/"));
    }
}
