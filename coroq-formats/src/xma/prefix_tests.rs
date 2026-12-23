// Copyright (C) 2026 the Coroq contributors.
// SPDX-License-Identifier: GPL-3.0-or-later

use super::bitstream::FrameReader;
use super::coefficients::{read_runs_fused, read_runs_plain};
use super::tables::shared;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 32) as u32
    }
}

#[test]
fn run_codes_leave_room_for_their_sign_in_one_window() {
    for code in &shared().coefficient_runs {
        assert!(code.longest() < 32);
    }
}

#[test]
fn fused_signs_decode_exactly_like_separate_sign_reads() {
    let tables = shared();
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    for round in 0..4000usize {
        let bytes = 8 + (rng.next() as usize % 600);
        let data: Vec<u8> = (0..bytes).map(|_| rng.next() as u8).collect();
        let limit = data.len() * 8 - (rng.next() as usize % 64).min(data.len() * 8);
        let length = [128usize, 256, 512, 1024, 2048][round % 5];
        let first = rng.next() as usize % (length / 2);
        let escape_bits = 4 + rng.next() % 10;
        let skip = rng.next() as usize % 32;
        for table in 0..2 {
            let mut plain_out = vec![0.0f32; length];
            let mut fused_out = vec![0.0f32; length];
            let mut plain = FrameReader::new(&data, limit);
            let mut fused = FrameReader::new(&data, limit);
            plain.skip(skip);
            fused.skip(skip);
            let a = read_runs_plain(&mut plain, tables, table, escape_bits, first, &mut plain_out);
            let b = read_runs_fused(&mut fused, tables, table, escape_bits, first, &mut fused_out);
            assert_eq!(a, b, "round {round} table {table}");
            assert_eq!(plain.position(), fused.position(), "round {round} table {table}");
            assert!(
                plain_out
                    .iter()
                    .zip(&fused_out)
                    .all(|(x, y)| x.to_bits() == y.to_bits()),
                "round {round} table {table}"
            );
        }
    }
}
