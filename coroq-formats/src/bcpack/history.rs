// Copyright (C) 2026 the Coroq contributors.
// SPDX-License-Identifier: GPL-3.0-or-later

const RING: usize = 256;

pub(super) fn references(record: &[u8], paired: bool) -> (u8, u8) {
    let (step, indices) =
        if paired { (weave(record[0], record[1]), weave(record[2], record[3])) } else { (record[0], record[1]) };
    let back = (step >> 1) ^ if step & 1 != 0 { 0xFF } else { 0 };
    (indices.wrapping_add(back), indices)
}

fn weave(even: u8, odd: u8) -> u8 {
    super::bits::weave16(even, odd) as u8
}

#[test]
fn packed_symbols_match_bitwise_decode() {
    use super::bits::{pixel_pair, weave16};
    let spread8 = |v: u8| {
        let x = u16::from(v);
        let x = (x | (x << 4)) & 0x0F0F;
        let x = (x | (x << 2)) & 0x3333;
        (x | (x << 1)) & 0x5555
    };
    for a in 0..=u8::MAX {
        for b in 0..=u8::MAX {
            let wide = (0..8).fold(0u16, |v, k| {
                v | (u16::from((a >> k) & 1) << (2 * k)) | (u16::from((b >> k) & 1) << (2 * k + 1))
            });
            let byte = (0..4).fold(0, |v, k| v | (((a >> k) & 1) << (2 * k)) | (((b >> k) & 1) << (2 * k + 1)));
            assert_eq!(weave16(a, b), wide);
            assert_eq!(weave16(a, b), spread8(a) | (spread8(b) << 1));
            assert_eq!(weave(a, b), byte);
        }
        let even_bits = |v: u8| (v & 1) | ((v >> 1) & 2) | ((v >> 2) & 4) | ((v >> 3) & 8);
        let unzigzag = |u: u8| i16::from(u >> 1) ^ -i16::from(u & 1);
        let (even, odd) = (unzigzag(even_bits(a)), unzigzag(even_bits(a >> 1)));
        assert_eq!(pixel_pair(a, false), [even, odd]);
        assert_eq!(pixel_pair(a, true), [odd, even]);
    }
}

pub(super) struct History<'a, T> {
    ring: Vec<T>,
    dictionary: &'a [T],
    null: T,
}

impl<'a, T: Copy> History<'a, T> {
    pub(super) fn new(null: T, dictionary: &'a [T]) -> History<'a, T> {
        History { ring: vec![null; RING], dictionary, null }
    }

    pub(super) fn sized(null: T, dictionary: &'a [T], blocks: usize) -> History<'a, T> {
        History { ring: vec![null; blocks.clamp(1, RING)], dictionary, null }
    }

    #[inline]
    pub(super) fn named(&self, block: usize, r: u8) -> &T {
        let r = usize::from(r);
        match r {
            0 => &self.null,
            _ if r <= block => &self.ring[(block - r) % RING],
            _ => &self.dictionary[r - block - 1],
        }
    }

    #[inline]
    pub(super) fn keep(&mut self, block: usize, rebuilt: T) {
        self.ring[block % RING] = rebuilt;
    }
}
