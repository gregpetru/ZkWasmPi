//! Address mapping only: this module does NOT authenticate a memory access.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BankLayout {
    pub words: usize,
    pub rows: usize,
    pub banks: usize,
}

impl BankLayout {
    pub fn new(k: u32, reserved: usize, rows: usize, words: usize) -> Result<Self, &'static str> {
        let domain = 1usize.checked_shl(k).ok_or("domain overflow")?;
        let available = domain.checked_sub(reserved).ok_or("invalid reservation")?;
        if rows == 0 || rows > available || words == 0 {
            return Err("invalid dimensions");
        }
        let banks = words.checked_add(rows - 1).ok_or("capacity overflow")? / rows;
        Ok(Self { words, rows, banks })
    }

    pub fn locate(self, word: usize) -> Result<(usize, usize), &'static str> {
        if word >= self.words { return Err("address out of bounds"); }
        Ok((word / self.rows, word % self.rows))
    }

    pub fn address(self, bank: usize, row: usize) -> Result<usize, &'static str> {
        if bank >= self.banks || row >= self.rows { return Err("invalid bank/row"); }
        let word = bank.checked_mul(self.rows).and_then(|n| n.checked_add(row))
            .ok_or("address overflow")?;
        if word >= self.words { return Err("padding is not memory"); }
        Ok(word)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn all_eight_pages_have_unique_reversible_addresses() {
        let layout = BankLayout::new(12, 384, 2048, 8 * 8192).unwrap();
        assert_eq!(layout.banks, 32);
        let mut seen = HashSet::new();
        for word in 0..layout.words {
            let (bank, row) = layout.locate(word).unwrap();
            assert!(seen.insert((bank, row)));
            assert_eq!(layout.address(bank, row), Ok(word));
        }
    }

    #[test]
    fn boundaries_and_padding_fail_closed() {
        let layout = BankLayout::new(12, 384, 2048, 4097).unwrap();
        assert_eq!(layout.locate(2047), Ok((0, 2047)));
        assert_eq!(layout.locate(2048), Ok((1, 0)));
        assert_eq!(layout.locate(4096), Ok((2, 0)));
        assert!(layout.locate(4097).is_err());
        assert!(layout.address(2, 1).is_err());
        assert!(layout.address(3, 0).is_err());
        assert!(layout.address(0, 2048).is_err());
    }

    #[test]
    fn invalid_dimensions_and_overflow_are_rejected() {
        for (k, reserved, rows, words) in [
            (12, 384, 0, 8192), (12, 384, 4096, 8192),
            (12, 4097, 1, 1), (12, 384, 2048, 0),
            (usize::BITS, 0, 1, 1), (12, 384, 2048, usize::MAX),
        ] {
            assert!(BankLayout::new(k, reserved, rows, words).is_err());
        }
    }
}
