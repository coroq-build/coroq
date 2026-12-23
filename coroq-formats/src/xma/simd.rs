// Copyright (C) 2026 the Coroq contributors.
// SPDX-License-Identifier: GPL-3.0-or-later

use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Kernels {
    pcm: Pcm,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Pcm {
    Scalar,
    #[cfg(target_arch = "x86_64")]
    Sse2,
    #[cfg(target_arch = "x86_64")]
    Avx2,
}

impl Kernels {
    pub(super) fn configured() -> Kernels {
        static KERNELS: OnceLock<Kernels> = OnceLock::new();
        *KERNELS.get_or_init(|| Kernels::select(std::env::var("COROQ_XMA_SIMD").ok().as_deref()))
    }

    pub(super) fn select(setting: Option<&str>) -> Kernels {
        if setting.map(str::trim) == Some("0") {
            return Kernels { pcm: Pcm::Scalar };
        }
        #[cfg(target_arch = "x86_64")]
        let pcm = if std::arch::is_x86_feature_detected!("avx2") { Pcm::Avx2 } else { Pcm::Sse2 };
        #[cfg(not(target_arch = "x86_64"))]
        let pcm = Pcm::Scalar;
        Kernels { pcm }
    }

    #[cfg(all(test, target_arch = "x86_64"))]
    pub(super) fn sse2() -> Kernels {
        Kernels { pcm: Pcm::Sse2 }
    }

    pub(super) fn name(self) -> &'static str {
        match self.pcm {
            Pcm::Scalar => "scalar",
            #[cfg(target_arch = "x86_64")]
            Pcm::Sse2 => "sse2",
            #[cfg(target_arch = "x86_64")]
            Pcm::Avx2 => "avx2",
        }
    }

    pub(super) fn fused_signs(self) -> bool {
        self.pcm != Pcm::Scalar
    }

    fn avx2(self) -> bool {
        #[cfg(target_arch = "x86_64")]
        let avx2 = self.pcm == Pcm::Avx2;
        #[cfg(not(target_arch = "x86_64"))]
        let avx2 = false;
        avx2
    }

    pub(super) fn pcm(self, left: &[f32], right: Option<&[f32]>, out: &mut [i16]) {
        let channels = if right.is_some() { 2 } else { 1 };
        assert_eq!(out.len(), left.len() * channels);
        assert!(right.is_none_or(|r| r.len() == left.len()));
        let done = match self.pcm {
            Pcm::Scalar => 0,
            #[cfg(target_arch = "x86_64")]
            Pcm::Sse2 => x86::pcm_blocks(left, right, out, x86::pack_sse2),
            #[cfg(target_arch = "x86_64")]
            Pcm::Avx2 => unsafe { x86::pcm_avx2(left, right, out) },
        };
        for (i, frame) in out.chunks_exact_mut(channels).enumerate().skip(done) {
            frame[0] = super::decoder::to_pcm(left[i]);
            if let Some(right) = right {
                frame[1] = super::decoder::to_pcm(right[i]);
            }
        }
    }

    pub(super) fn late_stages(self, points: &mut [[f64; 2]], twiddles: &[[f64; 2]]) -> bool {
        if !self.avx2() {
            return false;
        }
        #[cfg(target_arch = "x86_64")]
        unsafe {
            x86::late_stages(points, twiddles)
        };
        true
    }

    pub(super) fn overlap(self, block: &mut [f32], window: &[f32]) -> bool {
        if !self.avx2() || !block.len().is_multiple_of(2) {
            return false;
        }
        #[cfg(target_arch = "x86_64")]
        unsafe {
            x86::overlap(block, window)
        };
        true
    }
}

#[cfg(target_arch = "x86_64")]
mod x86 {
    use std::arch::x86_64::*;

    #[inline(always)]
    pub(super) fn pcm_blocks(
        left: &[f32],
        right: Option<&[f32]>,
        out: &mut [i16],
        pack: impl Fn(&[f32; 8]) -> __m128i,
    ) -> usize {
        let (left, _) = left.as_chunks::<8>();
        if let Some(right) = right {
            for ((l, r), dst) in left.iter().zip(right.as_chunks::<8>().0).zip(out.as_chunks_mut::<16>().0) {
                let (l, r) = (pack(l), pack(r));
                unsafe {
                    _mm_storeu_si128(dst.as_mut_ptr().cast(), _mm_unpacklo_epi16(l, r));
                    _mm_storeu_si128(dst.as_mut_ptr().add(8).cast(), _mm_unpackhi_epi16(l, r));
                }
            }
        } else {
            for (src, dst) in left.iter().zip(out.as_chunks_mut::<8>().0) {
                unsafe { _mm_storeu_si128(dst.as_mut_ptr().cast(), pack(src)) };
            }
        }
        left.len() * 8
    }

    #[inline(always)]
    pub(super) fn pack_sse2(src: &[f32; 8]) -> __m128i {
        unsafe {
            let round = |x| {
                let magnitude = _mm_andnot_ps(_mm_set1_ps(-0.0), x);
                let scaled = _mm_mul_ps(magnitude, _mm_set1_ps(32768.0));
                let v = _mm_min_ps(_mm_max_ps(scaled, _mm_setzero_ps()), _mm_set1_ps(32768.0));
                let whole = _mm_cvttps_epi32(v);
                let fraction = _mm_sub_ps(v, _mm_cvtepi32_ps(whole));
                let up = _mm_castps_si128(_mm_cmpge_ps(fraction, _mm_set1_ps(0.5)));
                let rounded = _mm_sub_epi32(whole, up);
                let sign = _mm_srai_epi32::<31>(_mm_castps_si128(x));
                _mm_sub_epi32(_mm_xor_si128(rounded, sign), sign)
            };
            _mm_packs_epi32(round(_mm_loadu_ps(src.as_ptr())), round(_mm_loadu_ps(src.as_ptr().add(4))))
        }
    }

    #[target_feature(enable = "avx2")]
    pub(super) unsafe fn pcm_avx2(left: &[f32], right: Option<&[f32]>, out: &mut [i16]) -> usize {
        pcm_blocks(left, right, out, |src| {
            let x = unsafe { _mm256_loadu_ps(src.as_ptr()) };
            let magnitude = _mm256_andnot_ps(_mm256_set1_ps(-0.0), x);
            let scaled = _mm256_mul_ps(magnitude, _mm256_set1_ps(32768.0));
            let v = _mm256_min_ps(_mm256_max_ps(scaled, _mm256_setzero_ps()), _mm256_set1_ps(32768.0));
            let whole = _mm256_cvttps_epi32(v);
            let fraction = _mm256_sub_ps(v, _mm256_cvtepi32_ps(whole));
            let up = _mm256_castps_si256(_mm256_cmp_ps::<_CMP_GE_OQ>(fraction, _mm256_set1_ps(0.5)));
            let rounded = _mm256_sub_epi32(whole, up);
            let sign = _mm256_srai_epi32::<31>(_mm256_castps_si256(x));
            let signed = _mm256_sub_epi32(_mm256_xor_si256(rounded, sign), sign);
            _mm_packs_epi32(_mm256_castsi256_si128(signed), _mm256_extracti128_si256::<1>(signed))
        })
    }

    #[target_feature(enable = "avx2")]
    pub(super) unsafe fn late_stages(points: &mut [[f64; 2]], twiddles: &[[f64; 2]]) {
        let count = points.len();
        let mut span = 4;
        while span <= count {
            let half = span / 2;
            let factors = &twiddles[half - 1..][..half];
            for group in points.chunks_exact_mut(span) {
                let (low, high) = group.split_at_mut(half);
                for k in (0..half).step_by(2) {
                    unsafe {
                        let a = _mm256_loadu_pd(low.as_ptr().add(k).cast());
                        let b = _mm256_loadu_pd(high.as_ptr().add(k).cast());
                        let w = _mm256_loadu_pd(factors.as_ptr().add(k).cast());
                        let real = _mm256_mul_pd(_mm256_movedup_pd(b), w);
                        let imaginary = _mm256_mul_pd(_mm256_permute_pd::<0b1111>(b), _mm256_permute_pd::<0b0101>(w));
                        let u = _mm256_addsub_pd(real, imaginary);
                        _mm256_storeu_pd(high.as_mut_ptr().add(k).cast(), _mm256_sub_pd(a, u));
                        _mm256_storeu_pd(low.as_mut_ptr().add(k).cast(), _mm256_add_pd(a, u));
                    }
                }
            }
            span *= 2;
        }
    }

    #[target_feature(enable = "avx2")]
    pub(super) unsafe fn overlap(block: &mut [f32], window: &[f32]) {
        let width = block.len();
        let half = width / 2;
        let (front, back) = block.split_at_mut(half);
        let (rise, fall) = window[..width].split_at(half);
        let reverse = _mm256_setr_epi32(7, 6, 5, 4, 3, 2, 1, 0);
        for (((early, late), up), down) in front
            .chunks_exact_mut(8)
            .zip(back[..half].rchunks_exact_mut(8))
            .zip(rise.chunks_exact(8))
            .zip(fall[..half].rchunks_exact(8))
        {
            unsafe {
                let first = _mm256_loadu_ps(early.as_ptr());
                let second = _mm256_permutevar8x32_ps(_mm256_loadu_ps(late.as_ptr()), reverse);
                let rise = _mm256_loadu_ps(up.as_ptr());
                let fall = _mm256_permutevar8x32_ps(_mm256_loadu_ps(down.as_ptr()), reverse);
                let early_value = _mm256_sub_ps(_mm256_mul_ps(first, fall), _mm256_mul_ps(second, rise));
                let late_value = _mm256_add_ps(_mm256_mul_ps(first, rise), _mm256_mul_ps(second, fall));
                _mm256_storeu_ps(early.as_mut_ptr(), early_value);
                _mm256_storeu_ps(late.as_mut_ptr(), _mm256_permutevar8x32_ps(late_value, reverse));
            }
        }
        for k in half / 8 * 8..half {
            let (rise, fall) = (window[k], window[width - 1 - k]);
            let (first, second) = (front[k], back[half - 1 - k]);
            front[k] = first * fall - second * rise;
            back[half - 1 - k] = first * rise + second * fall;
        }
    }
}
