// Copyright (C) 2026 the Coroq contributors.
// SPDX-License-Identifier: GPL-3.0-or-later

use std::sync::atomic::{AtomicUsize, Ordering};

use super::address::LevelMap;
use super::{Dimension, Error, Layout, Mip};

trait Transfer {
    fn fixed<const N: usize>(&mut self, tiled: usize, linear: usize);
    fn span(&mut self, tiled: usize, linear: usize, len: usize);
}

struct ToRows<'a> {
    tiled: &'a [u8],
    linear: &'a mut [u8],
}

struct ToBand<'a> {
    tiled: &'a [u8],
    linear: &'a mut [u8],
    at: usize,
}

struct ToTiles<'a> {
    tiled: &'a mut [u8],
    linear: &'a [u8],
}

impl Transfer for ToRows<'_> {
    #[inline(always)]
    fn fixed<const N: usize>(&mut self, tiled: usize, linear: usize) {
        self.linear[linear..linear + N].copy_from_slice(&self.tiled[tiled..tiled + N]);
    }

    #[inline(always)]
    fn span(&mut self, tiled: usize, linear: usize, len: usize) {
        self.linear[linear..linear + len].copy_from_slice(&self.tiled[tiled..tiled + len]);
    }
}

impl Transfer for ToBand<'_> {
    #[inline(always)]
    fn fixed<const N: usize>(&mut self, tiled: usize, linear: usize) {
        let linear = linear - self.at;
        self.linear[linear..linear + N].copy_from_slice(&self.tiled[tiled..tiled + N]);
    }

    #[inline(always)]
    fn span(&mut self, tiled: usize, linear: usize, len: usize) {
        let linear = linear - self.at;
        self.linear[linear..linear + len].copy_from_slice(&self.tiled[tiled..tiled + len]);
    }
}

impl Transfer for ToTiles<'_> {
    #[inline(always)]
    fn fixed<const N: usize>(&mut self, tiled: usize, linear: usize) {
        self.tiled[tiled..tiled + N].copy_from_slice(&self.linear[linear..linear + N]);
    }

    #[inline(always)]
    fn span(&mut self, tiled: usize, linear: usize, len: usize) {
        self.tiled[tiled..tiled + len].copy_from_slice(&self.linear[linear..linear + len]);
    }
}

impl Layout {
    pub fn detile(
        &self,
        tiled: &[u8],
        mip: u32,
        slice: u32,
        linear: &mut [u8],
        row_pitch: usize,
        depth_pitch: usize,
    ) -> Result<(), Error> {
        let plain = Plain { len: linear.len(), row_pitch, depth_pitch };
        self.plan_walk(mip, slice, tiled.len(), plain, &mut Vec::new())?.detile(tiled, linear);
        Ok(())
    }

    pub fn tile(
        &self,
        tiled: &mut [u8],
        mip: u32,
        slice: u32,
        linear: &[u8],
        row_pitch: usize,
        depth_pitch: usize,
    ) -> Result<(), Error> {
        let plain = Plain { len: linear.len(), row_pitch, depth_pitch };
        self.plan_walk(mip, slice, tiled.len(), plain, &mut Vec::new())?.dispatch(&mut ToTiles { tiled, linear });
        Ok(())
    }

    fn first_copied_slice(&self, slice: u32) -> Result<u32, Error> {
        let first = match self.desc.dimension {
            Dimension::Tex3d => (slice == 0).then_some(0),
            _ => Some(slice),
        };
        first.filter(|&first| first < self.slices).ok_or(Error::Invalid)
    }

    pub fn check_detile(
        &self,
        mip: u32,
        slice: u32,
        tiled_len: usize,
        len: usize,
        row_pitch: usize,
        depth_pitch: usize,
    ) -> Result<(), Error> {
        self.check_copy(mip, slice, tiled_len, Plain { len, row_pitch, depth_pitch })?;
        Ok(())
    }

    pub fn detile_reusing(
        &self,
        tiled: &[u8],
        subresource: (u32, u32),
        linear: &mut [u8],
        pitches: (usize, usize),
        columns: &mut Vec<u64>,
    ) -> Result<(), Error> {
        let (mip, slice) = subresource;
        let (row_pitch, depth_pitch) = pitches;
        let plain = Plain { len: linear.len(), row_pitch, depth_pitch };
        self.plan_walk(mip, slice, tiled.len(), plain, columns)?.detile(tiled, linear);
        Ok(())
    }

    fn check_copy(&self, mip: u32, slice: u32, tiled_len: usize, plain: Plain) -> Result<(&Mip, u32), Error> {
        let level = self.level(mip)?;
        let first = self.first_copied_slice(slice)?;
        self.require_addresses()?;
        let element_bytes = self.desc.element_bytes as usize;
        let row_bytes = (level.width as usize).checked_mul(element_bytes);
        let fits = self.bytes_from(mip) <= tiled_len as u64 && row_bytes.is_some_and(|row| plain.holds(level, row));
        if !fits {
            return Err(Error::TooSmall);
        }
        Ok((level, first))
    }

    fn plan_walk<'a>(
        &'a self,
        mip: u32,
        slice: u32,
        tiled_len: usize,
        plain: Plain,
        columns: &'a mut Vec<u64>,
    ) -> Result<Walk<'a>, Error> {
        let (level, first) = self.check_copy(mip, slice, tiled_len, plain)?;
        let element_bytes = self.desc.element_bytes as usize;
        let map = LevelMap::new(self, level);
        let run = map.run(level.width, self.desc.element_bytes).max(1);
        let whole = level.width / run;
        let short = (level.width % run) as usize;
        columns.clear();
        columns.extend((0..whole).map(|k| map.column(k * run)));
        Ok(Walk {
            level,
            map,
            first,
            plain,
            columns,
            run_bytes: run as usize * element_bytes,
            rest: (map.column(whole * run), short * element_bytes),
        })
    }
}

#[derive(Clone, Copy)]
struct Plain {
    len: usize,
    row_pitch: usize,
    depth_pitch: usize,
}

impl Plain {
    fn holds(&self, level: &Mip, row_bytes: usize) -> bool {
        let last_slice = (level.depth as usize).checked_sub(1).and_then(|z| z.checked_mul(self.depth_pitch));
        let last_row = (level.height as usize).checked_sub(1).and_then(|y| y.checked_mul(self.row_pitch));
        let Some(span) = last_row.and_then(|start| start.checked_add(row_bytes)) else {
            return false;
        };
        static CHECK: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
            std::env::var_os("COROQ_VOLUME_PITCH").is_some_and(|v| v == "1")
        });
        row_bytes <= self.row_pitch
            && (level.depth <= 1 || self.depth_pitch >= span || !*CHECK)
            && last_slice.and_then(|start| start.checked_add(span)).is_some_and(|end| end <= self.len)
    }
}

struct Walk<'a> {
    level: &'a Mip,
    map: LevelMap,
    first: u32,
    plain: Plain,
    columns: &'a [u64],
    run_bytes: usize,
    rest: (u64, usize),
}

const BANDED_MIN_BYTES: usize = 16 << 20;

const DETILE_HELPERS: usize = 3;

static DETILE_HELPERS_BUSY: AtomicUsize = AtomicUsize::new(0);

struct Helpers<'a>(usize, &'a AtomicUsize);

impl<'a> Helpers<'a> {
    fn take(busy: &'a AtomicUsize, want: usize) -> Self {
        if want == 0 {
            return Helpers(0, busy);
        }
        let mut now = busy.load(Ordering::Relaxed);
        loop {
            let n = want.min(DETILE_HELPERS.saturating_sub(now));
            if n == 0 {
                return Helpers(0, busy);
            }
            match busy.compare_exchange_weak(now, now + n, Ordering::AcqRel, Ordering::Relaxed) {
                Ok(_) => return Helpers(n, busy),
                Err(seen) => now = seen,
            }
        }
    }
}

impl Drop for Helpers<'_> {
    fn drop(&mut self) {
        if self.0 > 0 {
            self.1.fetch_sub(self.0, Ordering::AcqRel);
        }
    }
}

impl Walk<'_> {
    fn dispatch<T: Transfer>(&self, transfer: &mut T) {
        self.dispatch_units(transfer, 0, self.units());
    }

    fn dispatch_units<T: Transfer>(&self, transfer: &mut T, from: usize, to: usize) {
        match self.run_bytes {
            4 => self.rows::<4, T>(transfer, from, to),
            8 => self.rows::<8, T>(transfer, from, to),
            16 => self.rows::<16, T>(transfer, from, to),
            32 => self.rows::<32, T>(transfer, from, to),
            _ => self.rows::<0, T>(transfer, from, to),
        }
    }

    fn units(&self) -> usize {
        self.level.depth as usize * self.level.height as usize
    }

    fn unit_at(&self, u: usize) -> usize {
        let height = self.level.height as usize;
        (u / height) * self.plain.depth_pitch + (u % height) * self.plain.row_pitch
    }

    fn detile(&self, tiled: &[u8], linear: &mut [u8]) {
        let units = self.units();
        let height = self.level.height as usize;
        let row_bytes = self.columns.len() * self.run_bytes + self.rest.1;
        let total = units * row_bytes;
        let ordered = self.level.depth <= 1
            || self.plain.depth_pitch >= (height.saturating_sub(1)) * self.plain.row_pitch + row_bytes;
        let wanted = if ordered && units >= 8 && total >= BANDED_MIN_BYTES {
            std::thread::available_parallelism().map_or(1, |n| n.get()).min(4).min(total / (2 << 20)).min(units)
        } else {
            1
        };
        let helpers = Helpers::take(&DETILE_HELPERS_BUSY, wanted.saturating_sub(1));
        let workers = 1 + helpers.0;
        if workers <= 1 {
            self.dispatch(&mut ToRows { tiled, linear });
            return;
        }
        let per_band = units.div_ceil(workers);
        let end = linear.len();
        std::thread::scope(|scope| {
            let mut rest = linear;
            let mut at = 0usize;
            let mut u0 = 0usize;
            while u0 < units {
                let u1 = (u0 + per_band).min(units);
                let band_end = if u1 < units { self.unit_at(u1) } else { end };
                let (band, tail) = std::mem::take(&mut rest).split_at_mut(band_end - at);
                rest = tail;
                let band_start = at;
                at = band_end;
                let mut run = move || self.dispatch_units(&mut ToBand { tiled, linear: band, at: band_start }, u0, u1);
                if u1 < units {
                    scope.spawn(run);
                } else {
                    run();
                }
                u0 = u1;
            }
        });
        drop(helpers);
    }

    fn rows<const N: usize, T: Transfer>(&self, transfer: &mut T, from: usize, to: usize) {
        let height = self.level.height as usize;
        if height == 0 {
            return;
        }
        let mut u = from;
        while u < to {
            let z = (u / height) as u32;
            let (start, inner) = self.map.slice(self.first + z);
            let plane = z as usize * self.plain.depth_pitch;
            let last = to.min((z as usize + 1) * height);
            for y in (u % height) as u32..(u % height + (last - u)) as u32 {
                let row = start + self.map.row(y, inner);
                let mut linear = plane + y as usize * self.plain.row_pitch;
                for &column in self.columns {
                    let tiled = (row + column) as usize;
                    if N == 0 {
                        transfer.span(tiled, linear, self.run_bytes);
                    } else {
                        transfer.fixed::<N>(tiled, linear);
                    }
                    linear += self.run_bytes;
                }
                if self.rest.1 > 0 {
                    transfer.span((row + self.rest.0) as usize, linear, self.rest.1);
                }
            }
            u = last;
        }
    }
}

#[cfg(test)]
mod band_tests {
    use super::*;
    use crate::texture::{Swizzle, Texture, TextureDesc};

    fn both(desc: TextureDesc, extra_pitch: usize) -> (Vec<u8>, Vec<u8>) {
        let texture = Texture::new(&desc).expect("a layout");
        let layout = &texture.planes[0].layout;
        let level = layout.mips[0];
        let row = level.width as usize * layout.desc.element_bytes as usize;
        let (row_pitch, depth_pitch) = (row + extra_pitch, (row + extra_pitch) * level.height as usize);
        let tiled: Vec<u8> = (0..layout.size as usize).map(|i| (i.wrapping_mul(131) ^ (i >> 7)) as u8).collect();
        let len = depth_pitch * level.depth as usize;
        let mut banded = vec![0xAA; len];
        layout.detile(&tiled, 0, 0, &mut banded, row_pitch, depth_pitch).expect("detile");
        let mut single = vec![0xAA; len];
        let plain = Plain { len, row_pitch, depth_pitch };
        layout
            .plan_walk(0, 0, tiled.len(), plain, &mut Vec::new())
            .expect("walk")
            .dispatch(&mut ToRows { tiled: &tiled, linear: &mut single });
        (banded, single)
    }

    #[test]
    fn a_large_level_detiles_the_same_in_bands() {
        for extra_pitch in [0, 64] {
            let desc = TextureDesc {
                dimension: Dimension::Tex2d,
                width: 2048,
                height: 2048,
                depth_or_array: 1,
                mips: 1,
                format: 28,
                samples: 1,
                swizzle: Swizzle::SW_64KB_S,
            };
            let (banded, single) = both(desc, extra_pitch);
            assert!(banded.len() >= BANDED_MIN_BYTES);
            assert!(banded == single, "extra pitch {extra_pitch}");
        }
    }

    #[test]
    fn a_volume_level_detiles_the_same_in_bands_across_its_slices() {
        let desc = TextureDesc {
            dimension: Dimension::Tex3d,
            width: 256,
            height: 256,
            depth_or_array: 64,
            mips: 1,
            format: 28,
            samples: 1,
            swizzle: Swizzle::SW_64KB_S,
        };
        let (banded, single) = both(desc, 64);
        assert!(banded == single);
    }

    #[test]
    fn helpers_never_pass_the_budget() {
        let busy = AtomicUsize::new(0);
        let a = Helpers::take(&busy, 3);
        assert_eq!(a.0, 3);
        let b = Helpers::take(&busy, 3);
        assert_eq!(b.0, 0);
        drop(a);
        let c = Helpers::take(&busy, 2);
        let d = Helpers::take(&busy, 3);
        assert_eq!((c.0, d.0), (2, 1));
        drop((b, c, d));
        assert_eq!(busy.load(Ordering::SeqCst), 0);
    }
}
