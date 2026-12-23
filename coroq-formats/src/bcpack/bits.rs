// Copyright (C) 2026 the Coroq contributors.
// SPDX-License-Identifier: GPL-3.0-or-later

#[derive(Default)]
pub(super) struct BlockWriter {
    bits: u128,
    at: u32,
}

impl BlockWriter {
    #[inline]
    pub(super) fn put(&mut self, value: u64, len: u32) {
        if len > 0 && self.at < 128 {
            self.bits |= u128::from(value & (u64::MAX >> (64 - len))) << self.at;
        }
        self.at += len;
    }

    #[inline]
    pub(super) fn bytes(&self) -> [u8; 16] {
        self.bits.to_le_bytes()
    }
}

const SPREAD: [u16; 256] = {
    let mut table = [0; 256];
    let mut i = 1;
    while i < table.len() {
        table[i] = (table[i >> 1] << 2) | (i & 1) as u16;
        i += 1;
    }
    table
};

#[inline]
pub(super) fn weave16(even: u8, odd: u8) -> u16 {
    SPREAD[usize::from(even)] | (SPREAD[usize::from(odd)] << 1)
}

const PAIRS: [[i16; 2]; 256] = {
    let mut table = [[0; 2]; 256];
    let mut i = 0;
    while i < table.len() {
        let even = (i & 15) as i16;
        let odd = (i >> 4) as i16;
        let byte = SPREAD[i & 15] | (SPREAD[i >> 4] << 1);
        table[byte as usize] = [(even >> 1) ^ -(even & 1), (odd >> 1) ^ -(odd & 1)];
        i += 1;
    }
    table
};

#[inline]
pub(super) fn pixel_pair(symbol: u8, odd_first: bool) -> [i16; 2] {
    let [even, odd] = PAIRS[usize::from(symbol)];
    if odd_first { [odd, even] } else { [even, odd] }
}

#[inline]
pub(super) fn add_index(residual: i16, width: u32, reference: i16, reference_width: u32) -> i16 {
    fn top(value: i16, width: u32) -> u16 {
        if width == 0 || width > 16 { 0 } else { (value as u16) << (16 - width) }
    }
    if width == 0 {
        return 0;
    }
    (top(residual, width).wrapping_add(top(reference, reference_width)) as i16) >> (16 - width)
}

#[inline]
pub(super) fn add_aligned(residual: i16, shift: u32, base: u16) -> i16 {
    (((residual as u16) << shift).wrapping_add(base) as i16) >> shift
}

#[inline]
pub(super) fn aligned_reference(indices: [i16; 16], width: u32) -> [u16; 16] {
    if (1..=16).contains(&width) {
        let shift = 16 - width;
        indices.map(|index| (index as u16) << shift)
    } else {
        [0; 16]
    }
}
