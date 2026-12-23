// Copyright (C) 2026 the Coroq contributors.
// SPDX-License-Identifier: GPL-3.0-or-later

use super::FrameDecoder;
use super::decoder::to_pcm;
use super::simd::Kernels;
use super::spectrum::{MAX_POINTS, Spectrum};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 32) as u32
    }

    fn signal(&mut self) -> f32 {
        self.next() as i32 as f32 / 2_147_483_648.0
    }
}

fn kernels() -> Vec<Kernels> {
    let mut all = vec![Kernels::select(None)];
    #[cfg(target_arch = "x86_64")]
    all.push(Kernels::sse2());
    all
}

fn same(x: f32, y: f32) -> bool {
    (x.is_nan() && y.is_nan()) || x.to_bits() == y.to_bits()
}

#[test]
fn zero_selects_the_scalar_loops() {
    assert_eq!(Kernels::select(Some(" 0 ")).name(), "scalar");
    #[cfg(target_arch = "x86_64")]
    assert_eq!(
        Kernels::select(None).name(),
        if std::arch::is_x86_feature_detected!("avx2") { "avx2" } else { "sse2" }
    );
}

#[test]
fn pcm_kernels_match_the_scalar_conversion_at_every_half_step_and_tail() {
    let mut rng = Rng(0xd7a2_b501_6c1f_93e5);
    let mut values = Vec::new();
    for v in [
        0.0,
        f32::from_bits(1),
        f32::MIN_POSITIVE,
        f32::MAX,
        f32::NAN,
        f32::from_bits(0x7f80_0001),
        f32::INFINITY,
        0.499_999_97,
        0.5,
        1.0,
        1.5,
        32767.4 / 32768.0,
        32767.6 / 32768.0,
        32768.4 / 32768.0,
        32768.5 / 32768.0,
        32768.6 / 32768.0,
    ] {
        values.extend([v, -v]);
    }
    for i in 0..32768 {
        let half = ((i as f32 + 0.5) / 32768.0).to_bits();
        for bits in half - 1..=half + 1 {
            let v = f32::from_bits(bits);
            values.extend([v, -v]);
        }
    }
    for _ in 0..100_000 {
        values.push(rng.next() as i32 as f32 / 1_073_741_824.0);
        values.push(f32::from_bits(rng.next()));
    }
    let reversed: Vec<f32> = values.iter().rev().copied().collect();
    for kernel in kernels() {
        for n in (0..=33).chain([values.len()]) {
            for channels in [1, 2] {
                let mut out = vec![12345i16; n * channels + 2];
                let right = (channels == 2).then_some(&reversed[..n]);
                kernel.pcm(&values[..n], right, &mut out[1..1 + n * channels]);
                assert_eq!((out[0], out[n * channels + 1]), (12345, 12345));
                for i in 0..n {
                    assert_eq!(out[1 + i * channels], to_pcm(values[i]), "{kernel:?} i={i}");
                    if let Some(right) = right {
                        assert_eq!(out[2 + i * channels], to_pcm(right[i]), "{kernel:?} i={i}");
                    }
                }
            }
        }
    }
}

#[test]
fn inverse_transform_kernels_match_the_scalar_loops_bit_for_bit() {
    let spectrum = Spectrum::build();
    let scalar = Kernels::select(Some("0"));
    let mut rng = Rng(0x5eed_1234_abcd_0001);
    for n in [128, 256, 512] {
        for round in 0..64 {
            let mut input: Vec<f32> = (0..n).map(|_| rng.signal() * 4096.0).collect();
            if round % 8 == 7 {
                for _ in 0..4 {
                    let at = rng.next() as usize % n;
                    input[at] = [f32::INFINITY, f32::NEG_INFINITY, f32::NAN, f32::MIN_POSITIVE][round / 8 % 4];
                }
            }
            let scale = 2.0 / n as f32 / 32768.0;
            let mut expected = vec![0f32; n];
            spectrum.inverse_transform(&input, &mut expected, scale, &mut [[0.0; 2]; MAX_POINTS], scalar);
            for kernel in kernels() {
                let mut actual = vec![0f32; n];
                spectrum.inverse_transform(&input, &mut actual, scale, &mut [[0.0; 2]; MAX_POINTS], kernel);
                for (i, (&x, &y)) in expected.iter().zip(&actual).enumerate() {
                    assert!(same(x, y), "{kernel:?} n={n} round={round} i={i}: {x} vs {y}");
                }
            }
        }
    }
}

#[test]
fn overlap_kernels_match_the_scalar_loop_bit_for_bit() {
    let spectrum = Spectrum::build();
    let scalar = Kernels::select(Some("0"));
    let mut rng = Rng(0x0ddb_a11c_0ffe_e000);
    for width in [128, 256, 512] {
        for _ in 0..32 {
            let block: Vec<f32> = (0..width).map(|_| rng.signal()).collect();
            let mut expected = block.clone();
            spectrum.overlap(&mut expected, scalar);
            for kernel in kernels() {
                let mut actual = block.clone();
                spectrum.overlap(&mut actual, kernel);
                for (i, (&x, &y)) in expected.iter().zip(&actual).enumerate() {
                    assert!(same(x, y), "{kernel:?} width={width} i={i}: {x} vs {y}");
                }
            }
        }
    }
}

#[test]
fn decoders_with_and_without_kernels_give_the_same_samples() {
    let mut rng = Rng(0x7a11_feed_0bad_cafe);
    for channels in [1, 2] {
        let mut scalar = FrameDecoder::new(channels, 48_000);
        scalar.kernels = Kernels::select(Some("0"));
        let mut fast = FrameDecoder::new(channels, 48_000);
        fast.kernels = Kernels::select(None);
        let (mut a, mut b) = (Vec::new(), Vec::new());
        for _ in 0..512 {
            let data: Vec<u8> = (0..rng.next() % 600).map(|_| rng.next() as u8).collect();
            let bits = data.len() * 8 - (rng.next() % 8) as usize * usize::from(!data.is_empty());
            let ra = scalar.decode_frame(&data, bits, &mut a);
            let rb = fast.decode_frame(&data, bits, &mut b);
            assert_eq!(ra, rb);
        }
        assert_eq!(scalar.export_carry(), fast.export_carry());
        scalar.flush(&mut a);
        fast.flush(&mut b);
        assert_eq!(a, b);
    }
}
