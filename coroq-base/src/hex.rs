// Copyright (C) 2026 the Coroq contributors.
// SPDX-License-Identifier: GPL-3.0-or-later

pub fn number<T: TryFrom<u64>>(digits: &str) -> Option<T> {
    if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    T::try_from(u64::from_str_radix(digits, 16).ok()?).ok()
}

#[cfg(test)]
mod tests {
    use super::number;

    #[test]
    fn digits_alone_make_a_number() {
        assert_eq!(number::<u8>("41"), Some(0x41));
        assert_eq!(number::<u8>("fE"), Some(0xFE));
        assert_eq!(number::<u8>("0000000000000000000041"), Some(0x41));
        assert_eq!(number::<u32>("7952987A"), Some(0x7952_987A));
        assert_eq!(number::<u64>("ffffffffffffffff"), Some(u64::MAX));
    }

    #[test]
    fn a_sign_a_space_or_too_much_is_refused() {
        for text in ["", "+41", "+1", "-1", "+", "0x41", " 41", "41 ", "4_1", "\u{ff14}1", "4g"] {
            assert_eq!(number::<u8>(text), None, "{text:?}");
        }
        assert_eq!(number::<u8>("100"), None);
        assert_eq!(number::<u64>("10000000000000000"), None);
    }
}
