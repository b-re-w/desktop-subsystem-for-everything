//! The large letter of each, as the system has them in a file of its own (`l_intl.nls`): names on a disk are in the order
//! of these, and two that differ only in the size of their letters are one.

/// The file.
pub const FILE: &str = "l_intl.nls";

/// The large letter for each unit of a text, 65,536 of them. `None` for a file that has no such table.
///
/// The file has a number, how long the table of the large letters is, and the table. A letter leads through it in three
/// steps, by its highest 8 bits, the next 4 and the last 4, to what is added to it.
pub fn large(file: &[u8]) -> Option<Vec<u16>> {
    const TABLE: usize = 2;
    let table: Vec<usize> = (file.chunks_exact(2).skip(TABLE))
        .map(|two| u16::from_le_bytes([two[0], two[1]]).into())
        .collect();
    let of = |unit: u16| {
        let [high, middle, low] = [unit >> 8, unit >> 4 & 15, unit & 15].map(usize::from);
        let next = *table.get(*table.get(high)? + middle)?;
        let added = *table.get(next + low)?;
        Some(unit.wrapping_add(added as u16))
    };
    (0..=u16::MAX).map(of).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn w_fr8_a_letter_leads_to_its_large_one() {
        // All letters lead to nothing but those from `a` on, of which 10 are added.
        let mut table = vec![256u16; 256];
        table[0] = 272;
        table.extend([288; 16]);
        table.extend([288; 16]);
        table[272 + 6] = 304;
        table.extend([0; 16]);
        table.extend([0u16.wrapping_sub(32); 16]);
        let file = [1, table.len() as u16 + 1].into_iter().chain(table);
        let file: Vec<u8> = file.flat_map(u16::to_le_bytes).collect();
        let large = large(&file).unwrap();
        assert_eq!(large.len(), 1 << 16);
        assert_eq!(
            (large[0x61], large[0x5A], large[0x1061]),
            (0x41, 0x5A, 0x1061)
        );
        assert_eq!(super::large(&file[..600]), None);
    }
}
