use std::ops::Range;
use std::sync::OnceLock;

use super::{Dimension, Layout, PlaneDesc, Swizzle};

pub const WORDS: usize = 60;
pub const LEVELS: usize = 6;
const COORD_BITS: usize = 14;
const HEAD: usize = 24;
const ENTRY: usize = 6;
const GROUPS_ACROSS: u32 = 32768;
const GROUPS_MAX: u64 = GROUPS_ACROSS as u64 * 65535;
const SOURCE_MAX: usize = 1 << 31;
const PLACE: u64 = 512;

pub const SHADER: &str = r#"
cbuffer Params : register(b0) {
    uint4 words[15];
};
ByteAddressBuffer tiled : register(t0);
RWByteAddressBuffer out_bytes : register(u0);
uint word(uint i) {
    uint4 v = words[i >> 2];
    uint c = i & 3;
    return c == 0 ? v.x : (c == 1 ? v.y : (c == 2 ? v.z : v.w));
}
uint spread(uint axis, uint c) {
    uint o = 0;
    [unroll] for (uint b = 0; b < 14; ++b) {
        uint k = axis * 14 + b;
        uint f = (word(2 + (k >> 1)) >> ((k & 1) * 16)) & 0xFFFF;
        o ^= ((c >> b) & 1) != 0 ? f : 0;
    }
    return o;
}
[numthreads(8, 8, 1)]
void main(uint3 group : SV_GroupID, uint3 thread : SV_GroupThreadID) {
    uint g = group.y * word(23) + group.x;
    uint head = word(0);
    uint e_log2 = head & 15;
    uint bw = (head >> 4) & 15;
    uint bh = (head >> 8) & 15;
    uint bd = (head >> 12) & 15;
    uint blog2 = (head >> 16) & 31;
    uint count = head >> 24;
    uint entry = 6;
    uint start = 0;
    uint prev = 0;
    [unroll] for (uint k = 0; k < 6; ++k) {
        uint end = word(29 + 6 * k);
        bool hit = entry == 6 && k < count && g < end;
        start = hit ? prev : start;
        entry = hit ? k : entry;
        prev = end;
    }
    if (entry == 6) return;
    uint base = 24 + 6 * entry;
    uint src = word(base);
    uint e1 = word(base + 1);
    uint e2 = word(base + 2);
    uint e3 = word(base + 3);
    uint e4 = word(base + 4);
    uint dst = (e1 & 0xFFFF) << 9;
    uint row_pitch = (e1 >> 16) << 8;
    uint width = e2 & 0xFFFF;
    uint height = e2 >> 16;
    uint per_row = e3 & 0xFFFF;
    uint tail_x = (e3 >> 16) & 0xFF;
    uint tail_y = e3 >> 24;
    uint depth = e4 & 0xFFFF;
    uint z_base = e4 >> 16;
    uint pack = e_log2 < 2 ? 2 - e_log2 : 0;
    uint units = (width + (1u << pack) - 1) >> pack;
    uint across = (units + 7) >> 3;
    uint down = (height + 7) >> 3;
    uint local = g - start;
    uint gx = local % across;
    uint rest = local / across;
    uint gy = rest % down;
    uint gz = rest / down;
    uint u = gx * 8 + thread.x;
    uint y = gy * 8 + thread.y;
    if (u >= units || y >= height || gz >= depth) return;
    uint z = z_base + gz;
    uint ty = y + tail_y;
    uint row = src + ((z >> bd) - (z_base >> bd)) * word(1) + (((ty >> bh) * per_row) << blog2);
    uint flip = spread(1, ty) ^ spread(2, z);
    uint at = dst + (gz * height + y) * row_pitch + (u << (pack + e_log2));
    uint x = u << pack;
    if (e_log2 >= 2) {
        uint tx = x + tail_x;
        uint from = row + ((tx >> bw) << blog2) + (spread(0, tx) ^ flip);
        if (e_log2 == 4) out_bytes.Store4(at, tiled.Load4(from));
        else if (e_log2 == 3) out_bytes.Store2(at, tiled.Load2(from));
        else out_bytes.Store(at, tiled.Load(from));
        return;
    }
    uint bits = 8u << e_log2;
    uint value = 0;
    [unroll] for (uint n = 0; n < 4; ++n) {
        uint xn = x + n;
        if (n < (1u << pack) && xn < width) {
            uint tx = xn + tail_x;
            uint from = row + ((tx >> bw) << blog2) + (spread(0, tx) ^ flip);
            uint v = tiled.Load(from & ~3u) >> ((from & 3u) * 8);
            value |= (v & ((1u << bits) - 1)) << (n * bits);
        }
    }
    out_bytes.Store(at, value);
}
"#;

type Flips = [[u32; COORD_BITS]; 3];

fn flips(swizzle: Swizzle, thick: bool, element_bytes: u32) -> Option<&'static Flips> {
    const SIZES: usize = 5;
    static TABLES: [OnceLock<Option<Flips>>; 32 * 2 * SIZES] = [const { OnceLock::new() }; 32 * 2 * SIZES];
    let e = element_bytes.trailing_zeros() as usize;
    if swizzle.0 >= 32 || !element_bytes.is_power_of_two() || e >= SIZES {
        return None;
    }
    TABLES[(swizzle.0 as usize * 2 + usize::from(thick)) * SIZES + e]
        .get_or_init(|| probe(swizzle, thick, element_bytes))
        .as_ref()
}

fn probe(swizzle: Swizzle, thick: bool, element_bytes: u32) -> Option<Flips> {
    let edge = 1u32 << COORD_BITS;
    let layout = Layout::new(&PlaneDesc {
        dimension: if thick { Dimension::Tex3d } else { Dimension::Tex2d },
        width: edge,
        height: edge,
        depth: if thick { edge } else { 1 },
        mips: 1,
        element_bytes,
        block: 1,
        samples: 1,
        swizzle,
    })
    .ok()?;
    if layout.thick != thick || !layout.supports_addressing() {
        return None;
    }
    let mask = layout.alignment.checked_sub(1).filter(|&m| m <= 0xFFFF)?;
    let base = layout.locate_element(0, 0, 0, 0).ok()?;
    let mut table = [[0; COORD_BITS]; 3];
    for bit in 0..COORD_BITS {
        let c = 1u32 << bit;
        let z = if thick { layout.locate_element(0, 0, 0, c).ok()? } else { base };
        let moved = [layout.locate_element(0, c, 0, 0).ok()?, layout.locate_element(0, 0, c, 0).ok()?, z];
        for (axis, at) in moved.into_iter().enumerate() {
            table[axis][bit] = ((at ^ base) & mask) as u32;
        }
    }
    Some(table)
}

struct Shape {
    flips: &'static Flips,
    head: u32,
}

fn shape(layout: &Layout) -> Option<Shape> {
    let d = &layout.desc;
    let kind = match d.dimension {
        Dimension::Tex3d => layout.thick,
        Dimension::Tex1d | Dimension::Tex2d => !layout.thick,
    };
    if !kind || d.samples != 1 || d.swizzle == Swizzle::LINEAR || d.swizzle.xor() || !layout.supports_addressing() {
        return None;
    }
    let log2 = |v: u64, most: u32| v.is_power_of_two().then_some(v.trailing_zeros()).filter(|&n| n <= most);
    let e = log2(u64::from(d.element_bytes), 4)?;
    let [bw, bh, bd] = [0, 1, 2].map(|axis| log2(u64::from(layout.block[axis]), 15));
    let block = log2(layout.alignment, 16).filter(|&b| Some(b) == d.swizzle.block_size_log2())?;
    let flips = flips(d.swizzle, layout.thick, d.element_bytes)?;
    Some(Shape { flips, head: e | bw? << 4 | bh? << 8 | bd? << 12 | block << 16 })
}

pub fn eligible(layout: &Layout) -> bool {
    shape(layout).is_some()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Level {
    pub mip: u32,
    pub source: Range<usize>,
    pub z: u32,
    pub depth: u32,
    pub row_pitch: u32,
    pub bytes: u64,
}

fn span(layout: &Layout, mip: u32, group: u32) -> Option<(u64, u64)> {
    let m = layout.mips.get(mip as usize)?;
    let start = u64::from(group) * layout.slice_size + m.offset;
    let extent = if m.tail.is_some() {
        layout.alignment
    } else {
        u64::from(m.pitch) * u64::from(m.rows) * u64::from(layout.desc.element_bytes) * u64::from(layout.block[2])
    };
    Some((start, start + extent))
}

fn planes(layout: &Layout, mip: u32, group: u32) -> (u32, u32) {
    let step = layout.block[2];
    let z = group * step;
    (z, layout.count_depth_slices(mip).saturating_sub(z).min(step))
}

pub fn level(
    layout: &Layout,
    (mip, slice): (u32, u32),
    offset: u64,
    whole: bool,
    (rows, row_bytes): (u32, u64),
    (depth, row_pitch, bytes): (u32, u32, u64),
) -> Option<Level> {
    let m = layout.mips.get(mip as usize)?;
    if rows != m.height || row_bytes != u64::from(m.width) * u64::from(layout.desc.element_bytes) {
        return None;
    }
    let (z, planes, first, last) = if layout.desc.dimension != Dimension::Tex3d {
        (0, 1, slice, slice)
    } else if whole {
        (0, m.depth, 0, m.depth.div_ceil(layout.block[2]).max(1) - 1)
    } else {
        let (z, planes) = planes(layout, mip, slice);
        (z, planes, slice, slice)
    };
    if planes == 0 || depth != planes || last >= layout.slices {
        return None;
    }
    let start = span(layout, mip, first)?.0.checked_sub(offset)?;
    let end = span(layout, mip, last)?.1.checked_sub(offset)?;
    let source = usize::try_from(start).ok()?..usize::try_from(end).ok()?;
    Some(Level { mip, source, z, depth, row_pitch, bytes })
}

#[derive(Clone, Debug)]
pub struct Plan {
    pub members: Vec<usize>,
    pub places: Vec<u64>,
    pub source: Range<usize>,
    pub output: u64,
    pub params: [u32; WORDS],
    pub groups: [u32; 2],
}

struct Entry {
    room: u64,
    groups: u64,
    words: [u32; 4],
}

fn entry(layout: &Layout, level: &Level, scratch: u64) -> Option<Entry> {
    let m = layout.mips.get(level.mip as usize)?;
    let short = |v: u32| (v <= 0xFFFF).then_some(v);
    let byte = |v: u32| (v <= 0xFF).then_some(v);
    let (width, height, depth, z) = (short(m.width)?, short(m.height)?, short(level.depth)?, short(level.z)?);
    if width == 0 || height == 0 || depth == 0 {
        return None;
    }
    let per_row = short(m.pitch / layout.block[0])?;
    let (tail_x, tail_y) = m.tail.map_or(Some((0, 0)), |t| Some((byte(t.x)?, byte(t.y)?)))?;
    let row_pitch = level.row_pitch;
    if !row_pitch.is_multiple_of(256) || row_pitch >> 8 > 0xFFFF {
        return None;
    }
    let element_bytes = u64::from(layout.desc.element_bytes);
    let row = (u64::from(width) * element_bytes).next_multiple_of(4);
    let planes = u64::from(depth) * u64::from(height);
    if row > u64::from(row_pitch) || level.source.is_empty() || level.source.len() > SOURCE_MAX {
        return None;
    }
    let written = (planes - 1) * u64::from(row_pitch) + row;
    let room = written.max(level.bytes).next_multiple_of(4);
    let pack = 2u32.saturating_sub(layout.desc.element_bytes.trailing_zeros());
    let units = u64::from(width).div_ceil(1 << pack);
    let groups = units.div_ceil(8) * u64::from(height).div_ceil(8) * u64::from(depth);
    if room > scratch || groups > GROUPS_MAX {
        return None;
    }
    let words = [width | height << 16, per_row | tail_x << 16 | tail_y << 24, depth | z << 16, row_pitch >> 8];
    Some(Entry { room, groups, words })
}

pub fn plan(layout: &Layout, levels: &[Level], scratch: u64) -> Vec<Plan> {
    let Some(shape) = shape(layout) else { return Vec::new() };
    let scratch = scratch.min(PLACE << 16);
    let mut order: Vec<(usize, Entry)> =
        levels.iter().enumerate().filter_map(|(i, level)| Some((i, entry(layout, level, scratch)?))).collect();
    order.sort_by_key(|(i, _)| levels[*i].source.start);
    let mut plans = Vec::new();
    let mut batch: Vec<(usize, Entry, u64)> = Vec::with_capacity(LEVELS);
    let mut lo = 0usize;
    let mut hi = 0usize;
    let mut spans = 0usize;
    let mut output = 0u64;
    let mut groups = 0u64;
    for (i, e) in order {
        let source = &levels[i].source;
        let place = output.next_multiple_of(PLACE);
        if !batch.is_empty() {
            let (lo2, hi2) = (lo.min(source.start), hi.max(source.end));
            let union = hi2 - lo2;
            let fits = batch.len() < LEVELS
                && place + e.room <= scratch
                && union <= SOURCE_MAX
                && union <= 2 * (spans + source.len())
                && groups + e.groups <= GROUPS_MAX;
            if fits {
                (lo, hi) = (lo2, hi2);
            } else {
                plans.push(finish(&shape, layout, levels, std::mem::take(&mut batch), lo..hi, output, groups));
                (spans, output, groups) = (0, 0, 0);
            }
        }
        if batch.is_empty() {
            (lo, hi) = (source.start, source.end);
        }
        let place = output.next_multiple_of(PLACE);
        spans += source.len();
        output = place + e.room;
        groups += e.groups;
        batch.push((i, e, place));
    }
    if !batch.is_empty() {
        plans.push(finish(&shape, layout, levels, batch, lo..hi, output, groups));
    }
    plans
}

fn finish(
    shape: &Shape,
    layout: &Layout,
    levels: &[Level],
    batch: Vec<(usize, Entry, u64)>,
    source: Range<usize>,
    output: u64,
    groups: u64,
) -> Plan {
    let mut params = [0u32; WORDS];
    params[0] = shape.head | (batch.len() as u32) << 24;
    params[1] = layout.slice_size.min(u64::from(u32::MAX)) as u32;
    for k in 0..3 * COORD_BITS {
        params[2 + k / 2] |= shape.flips[k / COORD_BITS][k % COORD_BITS] << (16 * (k % 2));
    }
    let across = (groups as u32).min(GROUPS_ACROSS);
    params[23] = across;
    let mut end = 0u32;
    let mut members = Vec::with_capacity(batch.len());
    let mut places = Vec::with_capacity(batch.len());
    for (slot, (i, e, place)) in batch.into_iter().enumerate() {
        end += e.groups as u32;
        let at = HEAD + ENTRY * slot;
        params[at] = (levels[i].source.start - source.start) as u32;
        params[at + 1] = (place / PLACE) as u32 | e.words[3] << 16;
        params[at + 2..at + 5].copy_from_slice(&e.words[..3]);
        params[at + 5] = end;
        members.push(i);
        places.push(place);
    }
    Plan { members, places, source, output, params, groups: [across, (groups as u32).div_ceil(across)] }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCRATCH: u64 = 16 << 20;

    fn word(p: &[u32; WORDS], i: u32) -> u32 {
        p[i as usize]
    }

    fn spread(p: &[u32; WORDS], axis: u32, c: u32) -> u32 {
        let mut o = 0;
        for b in 0..14u32 {
            let k = axis * 14 + b;
            let f = (word(p, 2 + (k >> 1)) >> ((k & 1) * 16)) & 0xFFFF;
            o ^= if (c >> b) & 1 != 0 { f } else { 0 };
        }
        o
    }

    fn load<const N: usize>(tiled: &[u8], at: u32) -> [u32; N] {
        assert_eq!(at % 4, 0, "unaligned load at {at:#x}");
        let at = at as usize;
        std::array::from_fn(|i| u32::from_le_bytes(tiled[at + 4 * i..at + 4 * i + 4].try_into().unwrap()))
    }

    fn store(out: &mut [u8], at: u32, words: &[u32]) {
        assert_eq!(at % 4, 0, "unaligned store at {at:#x}");
        let at = at as usize;
        assert!(at + 4 * words.len() <= out.len(), "store at {at:#x} past the plan's output {:#x}", out.len());
        for (i, w) in words.iter().enumerate() {
            out[at + 4 * i..at + 4 * i + 4].copy_from_slice(&w.to_le_bytes());
        }
    }

    fn invocation(p: &[u32; WORDS], group: [u32; 2], thread: [u32; 2], tiled: &[u8], out: &mut [u8]) {
        let g = group[1] * word(p, 23) + group[0];
        let head = word(p, 0);
        let e_log2 = head & 15;
        let bw = (head >> 4) & 15;
        let bh = (head >> 8) & 15;
        let bd = (head >> 12) & 15;
        let blog2 = (head >> 16) & 31;
        let count = head >> 24;
        let mut entry = 6;
        let mut start = 0;
        let mut prev = 0;
        for k in 0..6 {
            let end = word(p, 29 + 6 * k);
            let hit = entry == 6 && k < count && g < end;
            start = if hit { prev } else { start };
            entry = if hit { k } else { entry };
            prev = end;
        }
        if entry == 6 {
            return;
        }
        let base = 24 + 6 * entry;
        let src = word(p, base);
        let e1 = word(p, base + 1);
        let e2 = word(p, base + 2);
        let e3 = word(p, base + 3);
        let e4 = word(p, base + 4);
        let dst = (e1 & 0xFFFF) << 9;
        let row_pitch = (e1 >> 16) << 8;
        let width = e2 & 0xFFFF;
        let height = e2 >> 16;
        let per_row = e3 & 0xFFFF;
        let tail_x = (e3 >> 16) & 0xFF;
        let tail_y = e3 >> 24;
        let depth = e4 & 0xFFFF;
        let z_base = e4 >> 16;
        let pack = if e_log2 < 2 { 2 - e_log2 } else { 0 };
        let units = (width + (1 << pack) - 1) >> pack;
        let across = (units + 7) >> 3;
        let down = (height + 7) >> 3;
        let local = g - start;
        let gx = local % across;
        let rest = local / across;
        let gy = rest % down;
        let gz = rest / down;
        let u = gx * 8 + thread[0];
        let y = gy * 8 + thread[1];
        if u >= units || y >= height || gz >= depth {
            return;
        }
        let z = z_base + gz;
        let ty = y + tail_y;
        let row = src + ((z >> bd) - (z_base >> bd)) * word(p, 1) + (((ty >> bh) * per_row) << blog2);
        let flip = spread(p, 1, ty) ^ spread(p, 2, z);
        let at = dst + (gz * height + y) * row_pitch + (u << (pack + e_log2));
        let x = u << pack;
        if e_log2 >= 2 {
            let tx = x + tail_x;
            let from = row + ((tx >> bw) << blog2) + (spread(p, 0, tx) ^ flip);
            match e_log2 {
                4 => store(out, at, &load::<4>(tiled, from)),
                3 => store(out, at, &load::<2>(tiled, from)),
                _ => store(out, at, &load::<1>(tiled, from)),
            }
            return;
        }
        let bits = 8u32 << e_log2;
        let mut value = 0u32;
        for n in 0..4u32 {
            let xn = x + n;
            if n < (1 << pack) && xn < width {
                let tx = xn + tail_x;
                let from = row + ((tx >> bw) << blog2) + (spread(p, 0, tx) ^ flip);
                let v = load::<1>(tiled, from & !3)[0] >> ((from & 3) * 8);
                value |= (v & ((1u32 << bits) - 1)) << (n * bits);
            }
        }
        store(out, at, &[value]);
    }

    fn run(plan: &Plan, tiled: &[u8]) -> Vec<u8> {
        let mut out = vec![0xCD; plan.output as usize];
        for gy in 0..plan.groups[1] {
            for gx in 0..plan.groups[0] {
                for ty in 0..8 {
                    for tx in 0..8 {
                        invocation(&plan.params, [gx, gy], [tx, ty], tiled, &mut out);
                    }
                }
            }
        }
        out
    }

    fn bytes_of(len: usize, seed: u32) -> Vec<u8> {
        let mut state = seed | 1;
        (0..len)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                state as u8
            })
            .collect()
    }

    fn make(dimension: Dimension, swizzle: Swizzle, size: [u32; 3], element_bytes: u32, block: u32, mips: u32) -> Layout {
        Layout::new(&PlaneDesc {
            dimension,
            width: size[0],
            height: size[1],
            depth: size[2],
            mips,
            element_bytes,
            block,
            samples: 1,
            swizzle,
        })
        .expect("valid test layout")
    }

    fn full_chain(size: [u32; 3], volume: bool) -> u32 {
        let depth = if volume { size[2] } else { 1 };
        let longest = size[0].max(size[1]).max(depth);
        (u32::BITS - longest.leading_zeros()).clamp(1, 16)
    }

    fn copyable(layout: &Layout, mip: u32, depth: u32) -> ((u32, u64), (u32, u32, u64)) {
        let m = &layout.mips[mip as usize];
        let row_bytes = u64::from(m.width) * u64::from(layout.desc.element_bytes);
        let row_pitch = row_bytes.next_multiple_of(256);
        let n = row_pitch * (u64::from(m.height) * u64::from(depth) - 1) + row_bytes;
        ((m.height, row_bytes), (depth, row_pitch as u32, n))
    }

    fn pieces_of(layout: &Layout, offset: u64, end: u64, split: bool) -> Vec<(u32, u32, u32)> {
        let mut pieces = Vec::new();
        for mip in 0..layout.desc.mips {
            let m = &layout.mips[mip as usize];
            if layout.desc.dimension == Dimension::Tex3d && !split {
                pieces.push((mip, 0, m.depth));
                continue;
            }
            let groups = if layout.desc.dimension == Dimension::Tex3d {
                m.depth.div_ceil(layout.block[2])
            } else {
                layout.slices
            };
            for slice in 0..groups {
                let (a, b) = span(layout, mip, slice).unwrap();
                if a >= offset && b <= end {
                    let depth = if layout.desc.dimension == Dimension::Tex3d {
                        planes(layout, mip, slice).1
                    } else {
                        1
                    };
                    pieces.push((mip, slice, depth));
                }
            }
        }
        pieces
    }

    fn mismatch(layout: &Layout, tiled: &[u8], offset: u64, levels: &[Level], slices: &[u32], plan: &Plan) -> Option<String> {
        let out = run(plan, &tiled[offset as usize..][plan.source.clone()]);
        for (&i, &place) in plan.members.iter().zip(&plan.places) {
            let l = &levels[i];
            let m = &layout.mips[l.mip as usize];
            let row_bytes = m.width as usize * layout.desc.element_bytes as usize;
            let rows = m.height as usize;
            let (slice, planes) = if layout.desc.dimension == Dimension::Tex3d { (0, m.depth) } else { (slices[i], 1) };
            let mut expected = vec![0u8; row_bytes * rows * planes as usize];
            layout.detile(tiled, l.mip, slice, &mut expected, row_bytes, row_bytes * rows).expect("CPU detile");
            let pitch = l.row_pitch as usize;
            for pz in 0..l.depth as usize {
                for y in 0..rows {
                    let got = place as usize + (pz * rows + y) * pitch;
                    let want = ((l.z as usize + pz) * rows + y) * row_bytes;
                    if out[got..got + row_bytes] != expected[want..want + row_bytes] {
                        return Some(format!(
                            "{:?} mip {} slice {} plane {} row {y} (offset {offset:#x})",
                            layout.desc,
                            l.mip,
                            slices[i],
                            l.z as usize + pz
                        ));
                    }
                }
            }
        }
        None
    }

    fn check(layout: &Layout, offset: u64, split: bool, seed: u32) -> usize {
        let tiled = bytes_of(layout.size as usize, seed);
        let whole = offset == 0 && !split;
        let pieces = pieces_of(layout, offset, layout.size, split);
        assert!(!pieces.is_empty());
        let levels: Vec<Level> = pieces
            .iter()
            .map(|&(mip, slice, depth)| {
                let (rows, plain) = copyable(layout, mip, depth);
                level(layout, (mip, slice), offset, whole, rows, plain)
                    .unwrap_or_else(|| panic!("{:?} mip {mip} slice {slice}: no level", layout.desc))
            })
            .collect();
        let slices: Vec<u32> = pieces.iter().map(|p| p.1).collect();
        let plans = plan(layout, &levels, SCRATCH);
        let mut seen = vec![0u32; levels.len()];
        for plan in &plans {
            assert!(!plan.members.is_empty() && plan.members.len() <= LEVELS);
            if let Some(wrong) = mismatch(layout, &tiled, offset, &levels, &slices, plan) {
                panic!("{wrong}, split {split}");
            }
            for &i in &plan.members {
                seen[i] += 1;
            }
        }
        assert!(seen.iter().all(|&n| n == 1), "{:?}: levels planned {seen:?}", layout.desc);
        plans.len()
    }

    #[test]
    fn a_wrong_table_is_caught() {
        for (bytes, block) in [(4, 1), (1, 1), (16, 4)] {
            let layout = make(Dimension::Tex2d, Swizzle::SW_64KB_S, [300, 200, 1], bytes, block, 9);
            let tiled = bytes_of(layout.size as usize, 11);
            let levels: Vec<Level> = (0..layout.desc.mips)
                .map(|mip| {
                    let (rows, plain) = copyable(&layout, mip, 1);
                    level(&layout, (mip, 0), 0, true, rows, plain).unwrap()
                })
                .collect();
            let slices = vec![0; levels.len()];
            let plans = plan(&layout, &levels, SCRATCH);
            let agrees = |plans: &[Plan]| plans.iter().all(|p| mismatch(&layout, &tiled, 0, &levels, &slices, p).is_none());
            assert!(agrees(&plans));
            let low = 1u32 << layout.desc.element_bytes.trailing_zeros().max(2);
            let broken: [&dyn Fn(&mut [u32; WORDS]); 3] = [
                &|p| p[2] ^= low,
                &|p| p[9] ^= low,
                &|p| p[2..23].fill(0),
            ];
            for corrupt in broken {
                let mut wrong = plans.clone();
                for p in &mut wrong {
                    corrupt(&mut p.params);
                }
                assert!(!agrees(&wrong), "{:?}: a corrupted table still matched", layout.desc);
            }
        }
    }

    const THIN: [Swizzle; 6] = [
        Swizzle::SW_256B_S,
        Swizzle::SW_256B_D,
        Swizzle::SW_4KB_S,
        Swizzle::SW_4KB_D,
        Swizzle::SW_64KB_S,
        Swizzle::SW_64KB_D,
    ];

    const FORMATS: [(u32, u32); 7] = [(1, 1), (2, 1), (4, 1), (8, 1), (16, 1), (8, 4), (16, 4)];

    #[test]
    fn wide_detile_matches_the_layout_for_every_thin_mode_and_element_size() {
        for (n, swizzle) in THIN.into_iter().enumerate() {
            for (k, (bytes, block)) in FORMATS.into_iter().enumerate() {
                for size in [[300, 200, 1], [37, 133, 3]] {
                    let mips = full_chain(size, false);
                    let layout = make(Dimension::Tex2d, swizzle, size, bytes, block, mips);
                    assert!(eligible(&layout));
                    check(&layout, 0, false, (n * 31 + k) as u32 + size[0]);
                }
            }
        }
    }

    #[test]
    fn wide_detile_matches_the_layout_for_one_dimensional_textures() {
        for swizzle in THIN {
            for (bytes, block) in FORMATS.into_iter().filter(|&(_, block)| block == 1) {
                let size = [1000, 1, 2];
                let layout = make(Dimension::Tex1d, swizzle, size, bytes, block, full_chain(size, false));
                check(&layout, 0, false, bytes);
            }
        }
    }

    #[test]
    fn wide_detile_matches_the_layout_for_thick_volumes_whole_and_by_slab() {
        for swizzle in [Swizzle::SW_4KB_S, Swizzle::SW_64KB_S] {
            for (bytes, block) in FORMATS {
                let size = [40, 24, 70];
                let layout = make(Dimension::Tex3d, swizzle, size, bytes, block, full_chain(size, true));
                assert!(layout.thick && eligible(&layout));
                assert!(layout.slices > 1, "{:?}: one slab only", layout.desc);
                for split in [false, true] {
                    check(&layout, 0, split, bytes * 7 + block);
                }
            }
        }
    }

    #[test]
    fn wide_detile_matches_the_layout_for_a_read_that_starts_inside_the_texture() {
        for (bytes, block) in FORMATS {
            let layout = make(Dimension::Tex2d, Swizzle::SW_64KB_S, [300, 200, 2], bytes, block, 6);
            let offset = layout.mips[0].offset;
            assert!(offset > 0 && layout.mips[0].tail.is_none());
            check(&layout, offset, false, bytes + 3);
        }
        let layout = make(Dimension::Tex3d, Swizzle::SW_64KB_S, [40, 24, 70], 4, 1, 3);
        let offset = span(&layout, 0, 1).unwrap().0;
        check(&layout, offset, true, 9);
    }

    #[test]
    fn wide_detile_batches_at_most_six_levels_a_dispatch() {
        let layout = make(Dimension::Tex2d, Swizzle::SW_4KB_S, [1024, 512, 1], 4, 1, 11);
        assert!(layout.mips.iter().any(|m| m.tail.is_some()));
        assert_eq!(check(&layout, 0, false, 5), 2);
        let layout = make(Dimension::Tex2d, Swizzle::SW_64KB_D, [64, 64, 4], 16, 4, 5);
        assert_eq!(check(&layout, 0, false, 6), 4);
    }

    #[test]
    fn wide_detile_leaves_levels_too_large_for_one_scratch_arena_to_the_cpu() {
        let layout = make(Dimension::Tex2d, Swizzle::SW_64KB_S, [4096, 2048, 1], 4, 1, 2);
        let levels: Vec<Level> = (0..2)
            .map(|mip| {
                let (rows, plain) = copyable(&layout, mip, 1);
                level(&layout, (mip, 0), 0, true, rows, plain).unwrap()
            })
            .collect();
        let plans = plan(&layout, &levels, SCRATCH);
        assert_eq!(plans.len(), 1);
        assert_eq!(plans[0].members.as_slice(), [1]);
    }

    #[test]
    fn wide_detile_refuses_xor_linear_and_multisampled_layouts() {
        for swizzle in [Swizzle::LINEAR, Swizzle::SW_64KB_S_X, Swizzle::SW_64KB_R_X, Swizzle::SW_4KB_S_X] {
            let layout = make(Dimension::Tex2d, swizzle, [256, 256, 1], 4, 1, 1);
            assert!(!eligible(&layout));
            let (_, (depth, row_pitch, bytes)) = copyable(&layout, 0, 1);
            let level = Level { mip: 0, source: 0..layout.size as usize, z: 0, depth, row_pitch, bytes };
            assert!(plan(&layout, &[level], SCRATCH).is_empty());
        }
        let msaa = Layout::new(&PlaneDesc {
            dimension: Dimension::Tex2d,
            width: 256,
            height: 256,
            depth: 1,
            mips: 1,
            element_bytes: 4,
            block: 1,
            samples: 4,
            swizzle: Swizzle::SW_64KB_S,
        })
        .unwrap();
        assert!(!eligible(&msaa));
    }

    #[test]
    fn non_xor_flips_stay_inside_the_block_and_match_element_addresses() {
        for swizzle in THIN {
            for bytes in [1, 2, 4, 8, 16] {
                let layout = make(Dimension::Tex2d, swizzle, [16384, 16384, 1], bytes, 1, 1);
                let table = flips(swizzle, false, bytes).expect("flips");
                for bit in 0..COORD_BITS {
                    let c = 1 << bit;
                    let x = layout.locate_element(0, c, 0, 0).unwrap();
                    let y = layout.locate_element(0, 0, c, 0).unwrap();
                    assert_eq!(u64::from(table[0][bit]), x % layout.alignment);
                    assert_eq!(u64::from(table[1][bit]), y % layout.alignment);
                    assert_eq!(table[0][bit] == 0, c >= layout.block[0]);
                    assert_eq!(table[1][bit] == 0, c >= layout.block[1]);
                    assert_eq!(table[2][bit], 0);
                }
            }
        }
    }
}
