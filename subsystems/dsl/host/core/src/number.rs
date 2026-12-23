//! A number for what has to keep one name from one build of DSL to the next.

/// A number for `text` that stays the same from one build to the next (FNV-1a).
pub fn number(text: &[u8]) -> u64 {
    text.iter().fold(0xcbf2_9ce4_8422_2325, |number, byte| {
        (number ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_is_the_same_in_every_build() {
        assert_eq!(number(b"a"), 0xaf63_dc4c_8601_ec8c);
    }
}
