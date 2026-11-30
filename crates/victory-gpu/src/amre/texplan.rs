//! Which subresources of a tiled title texture a set of written pages
//! reaches: the plan of a partial detile (`texture.rs`
//! `Staging::refresh_timed`, the write-watched way only).
//!
//! `texture.rs` says of itself "shortcut: a change detiles the whole
//! texture, not the pages written". A page cannot be detiled by itself (a
//! swizzled block scatters a page's bytes over the picture), but a
//! subresource can: every element of mip `m` of array slice `s` lies in
//! one stretch of the texture's memory,
//!
//! - a mip of its own: `s * slice_size + m.offset`, as long as its padded
//!   blocks (`rows / block height * pitch / block width` of them, each
//!   `alignment` bytes; linear: `pitch * rows` elements);
//! - a mip in the tail: the slice's one tail block, `alignment` bytes at
//!   `s * slice_size + m.offset`, which it shares with the other tail mips
//!   (so a write to it reaches them all);
//!
//! and `Layout::detile` of that subresource reads no byte outside it. That
//! is what `victory-formats`' own `offset` computes (the block's place
//! plus an offset inside the block, XOR modes included), and the tests
//! below hold it against `offset` element by element and against `detile`
//! byte by byte, with noise in every byte a partial detile is not to read.
//!
//! So a subresource none of whose pages was written since the last detile
//! has, in the staging buffer, exactly what a whole detile would put
//! there again, and is left alone. What is not covered falls back to the
//! whole texture, and is counted ([`Fallback`]): 3D and thick layouts
//! (a subresource is not one array slice there), multisampled ones, a
//! layout whose stretches do not fit the bytes read, and anything the
//! runtime remapped since the last detile (`texture.rs` checks
//! `watch::changes`: a page swapped under a subresource was not *written*).

use victory_formats::texture::{Dimension, Layout, Swizzle};

/// Why a texture is detiled whole although a plan was asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Fallback {
    /// A 3D texture or thick blocks.
    Volume,
    Multisampled,
    /// `Layout::addressable` says no.
    Unaddressable,
    /// A stretch ends past the bytes read, or a corner of a subresource
    /// lies outside its stretch.
    Bounds,
    /// One subresource only: nothing to leave out.
    Single,
}

/// The stretches of a texture's memory its staging buffer's parts are
/// detiled from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Plan {
    /// `[start, end)` in bytes from the texture's start, a part each.
    parts: Vec<(u64, u64)>,
}

impl Plan {
    /// The plan for a staging buffer of `parts` parts, part `i` being mip
    /// `first + i % (mips - first)` of array slice `i / (mips - first)`
    /// (`Staging::part`), detiled from the first `read` bytes of the
    /// texture's memory.
    pub(crate) fn new(layout: &Layout, read: u64, mips: u32, first: u32, parts: usize) -> Result<Plan, Fallback> {
        if layout.desc.dimension == Dimension::Tex3d || layout.thick {
            return Err(Fallback::Volume);
        }
        if layout.desc.samples != 1 {
            return Err(Fallback::Multisampled);
        }
        if !layout.addressable() {
            return Err(Fallback::Unaddressable);
        }
        if parts < 2 || mips <= first {
            return Err(Fallback::Single);
        }
        let per_slice = (mips - first) as usize;
        let element = u64::from(layout.desc.element_bytes);
        let linear = layout.desc.swizzle == Swizzle::LINEAR;
        let mut stretches = Vec::with_capacity(parts);
        for i in 0..parts {
            let (mip, slice) = (first + (i % per_slice) as u32, (i / per_slice) as u32);
            let m = layout.mips.get(mip as usize).ok_or(Fallback::Bounds)?;
            if slice >= layout.slices {
                return Err(Fallback::Bounds);
            }
            let start = u64::from(slice) * layout.slice_size + m.offset;
            let len = if m.tail.is_some() {
                layout.alignment
            } else if linear {
                u64::from(m.pitch) * u64::from(m.rows) * element
            } else {
                let [bw, bh, _] = layout.block;
                if bw == 0 || bh == 0 {
                    return Err(Fallback::Bounds);
                }
                u64::from(m.rows.div_ceil(bh)) * u64::from(m.pitch.div_ceil(bw)) * layout.alignment
            };
            let end = start + len;
            if len == 0 || end > read || end > layout.size {
                return Err(Fallback::Bounds);
            }
            // Its four corners where the layout itself puts them: a layout
            // this arithmetic does not know is not planned for.
            for (x, y) in [(0, 0), (m.width - 1, 0), (0, m.height - 1), (m.width - 1, m.height - 1)] {
                match layout.offset(mip, x, y, slice) {
                    Ok(at) if at >= start && at + element <= end => {}
                    _ => return Err(Fallback::Bounds),
                }
            }
            stretches.push((start, end));
        }
        Ok(Plan { parts: stretches })
    }

    /// Which parts a written page reaches. `pages`: page numbers
    /// (`address / page`) with the asking each was last written before
    /// (`watch::writes`); those after `since` count. `start`: the
    /// texture's address.
    pub(crate) fn written(&self, start: usize, page: usize, pages: &[(usize, u64)], since: u64) -> Vec<bool> {
        let mut written = vec![false; self.parts.len()];
        for &(number, asked) in pages {
            if asked <= since {
                continue;
            }
            // The page's bytes, from the texture's start (a page that begins before it: from 0).
            let from = (number * page).saturating_sub(start) as u64;
            let to = ((number + 1) * page).saturating_sub(start) as u64;
            for (part, &(a, b)) in written.iter_mut().zip(&self.parts) {
                if a < to && from < b {
                    *part = true;
                }
            }
        }
        written
    }

    /// The bytes of the written parts as stretches to read, joined where
    /// they touch or overlap, in order.
    pub(crate) fn spans(&self, written: &[bool]) -> Vec<(usize, usize)> {
        let mut spans: Vec<(u64, u64)> = self.parts.iter().zip(written).filter(|(_, w)| **w).map(|(&s, _)| s).collect();
        spans.sort_unstable();
        let mut joined: Vec<(usize, usize)> = Vec::with_capacity(spans.len());
        for (a, b) in spans {
            match joined.last_mut() {
                Some(last) if a as usize <= last.1 => last.1 = last.1.max(b as usize),
                _ => joined.push((a as usize, b as usize)),
            }
        }
        joined
    }

    /// The bytes of the texture's memory in the written parts' stretches
    /// and in the others' alone (a byte two parts share counts once, with
    /// the written ones).
    pub(crate) fn bytes(&self, written: &[bool]) -> (u64, u64) {
        let total = |spans: Vec<(usize, usize)>| spans.iter().map(|&(a, b)| (b - a) as u64).sum::<u64>();
        let all = total(self.spans(&vec![true; self.parts.len()]));
        let done = total(self.spans(written));
        (done, all - done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use victory_formats::texture::{Desc, PipeConfig};

    /// A small generator of its own: the same bytes in every run.
    struct Noise(u64);

    impl Noise {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }

        fn fill(&mut self, bytes: &mut [u8]) {
            for chunk in bytes.chunks_mut(8) {
                let v = self.next().to_le_bytes();
                chunk.copy_from_slice(&v[..chunk.len()]);
            }
        }
    }

    fn layout(width: u32, height: u32, slices: u32, mips: u32, element_bytes: u32, block: u32, swizzle: Swizzle) -> Layout {
        let mut layout = Layout::new(&Desc { dimension: Dimension::Tex2d, width, height, depth: slices, mips, element_bytes, block, samples: 1, swizzle }).unwrap();
        if swizzle.xor() {
            layout.configure_xor(PipeConfig::Pipes32Packers8);
        }
        layout
    }

    /// Layouts of every addressable kind: mips with a tail, arrays, block
    /// compression (8- and 16-byte elements of 4x4 texels), odd sizes.
    fn layouts() -> Vec<Layout> {
        let mut all = Vec::new();
        for swizzle in [
            Swizzle::LINEAR,
            Swizzle::SW_256B_S,
            Swizzle::SW_256B_D,
            Swizzle::SW_4KB_S,
            Swizzle::SW_4KB_D,
            Swizzle::SW_64KB_S,
            Swizzle::SW_64KB_D,
            Swizzle::SW_64KB_S_T,
            Swizzle::SW_64KB_D_T,
            Swizzle::SW_4KB_S_X,
            Swizzle::SW_4KB_D_X,
            Swizzle::SW_64KB_Z_X,
            Swizzle::SW_64KB_S_X,
            Swizzle::SW_64KB_D_X,
            Swizzle::SW_64KB_R_X,
        ] {
            for (width, height, slices, mips, element_bytes, block) in [
                (256, 256, 1, 9, 4, 1),
                (300, 200, 3, 5, 4, 1),
                (512, 256, 2, 10, 8, 4),
                (1024, 1024, 1, 11, 16, 4),
                (129, 65, 4, 3, 2, 1),
                (64, 64, 6, 1, 4, 1),
                (700, 36, 1, 4, 1, 1),
            ] {
                if let Ok(mut layout) = Layout::new(&Desc { dimension: Dimension::Tex2d, width, height, depth: slices, mips, element_bytes, block, samples: 1, swizzle }) {
                    if swizzle.xor() {
                        layout.configure_xor(PipeConfig::Pipes32Packers8);
                    }
                    if layout.addressable() {
                        all.push(layout);
                    }
                }
            }
        }
        assert!(all.len() > 60, "too few layouts made: {}", all.len());
        all
    }

    fn parts_of(layout: &Layout) -> usize {
        (layout.desc.mips * layout.slices) as usize
    }

    /// Part `i`'s mip and slice, as `Staging::part` has them.
    fn part(layout: &Layout, first: u32, i: usize) -> (u32, u32) {
        let per = (layout.desc.mips - first) as usize;
        (first + (i % per) as u32, (i / per) as u32)
    }

    /// Every part of the texture detiled from `tiled`, tightly packed rows.
    fn detile_all(layout: &Layout, tiled: &[u8], only: Option<&[bool]>, into: &mut [Vec<u8>]) {
        for (i, out) in into.iter_mut().enumerate() {
            if only.is_some_and(|only| !only[i]) {
                continue;
            }
            let (mip, slice) = part(layout, 0, i);
            let m = layout.mips[mip as usize];
            let pitch = (m.width * layout.desc.element_bytes) as usize;
            layout.detile(tiled, mip, slice, out, pitch, pitch * m.height as usize).unwrap();
        }
    }

    fn linear_parts(layout: &Layout) -> Vec<Vec<u8>> {
        (0..parts_of(layout))
            .map(|i| {
                let m = layout.mips[part(layout, 0, i).0 as usize];
                vec![0u8; (m.width * m.height * layout.desc.element_bytes) as usize]
            })
            .collect()
    }

    #[test]
    fn every_element_of_a_subresource_lies_in_its_stretch() {
        let mut planned = 0;
        for layout in layouts() {
            let parts = parts_of(&layout);
            let plan = match Plan::new(&layout, layout.size, layout.desc.mips, 0, parts) {
                Ok(plan) => plan,
                Err(Fallback::Single) => continue,
                Err(other) => panic!("{:?} not planned: {other:?}", layout.desc),
            };
            planned += 1;
            let element = u64::from(layout.desc.element_bytes);
            for (i, &(start, end)) in plan.parts.iter().enumerate() {
                let (mip, slice) = part(&layout, 0, i);
                let m = layout.mips[mip as usize];
                for y in 0..m.height {
                    for x in 0..m.width {
                        let at = layout.offset(mip, x, y, slice).unwrap();
                        assert!(
                            at >= start && at + element <= end,
                            "{:?}: mip {mip} slice {slice} element ({x}, {y}) at {at} outside {start}..{end}",
                            layout.desc
                        );
                    }
                }
            }
        }
        assert!(planned > 50, "too few layouts planned: {planned}");
    }

    #[test]
    fn subresources_with_mips_of_their_own_do_not_share_bytes() {
        // Tail mips share their block (and are written together); every
        // other pair of stretches is apart, or a write to one would always
        // reach the other and nothing would ever be left out.
        for layout in layouts() {
            let parts = parts_of(&layout);
            let Ok(plan) = Plan::new(&layout, layout.size, layout.desc.mips, 0, parts) else { continue };
            for i in 0..parts {
                for j in i + 1..parts {
                    let (a, b) = (plan.parts[i], plan.parts[j]);
                    let (tail_i, tail_j) = (layout.mips[part(&layout, 0, i).0 as usize].tail.is_some(), layout.mips[part(&layout, 0, j).0 as usize].tail.is_some());
                    let same_slice = part(&layout, 0, i).1 == part(&layout, 0, j).1;
                    if tail_i && tail_j && same_slice {
                        assert_eq!(a, b, "{:?}: tail mips of a slice in different stretches", layout.desc);
                    } else {
                        assert!(a.1 <= b.0 || b.1 <= a.0, "{:?}: parts {i} and {j} share bytes: {a:?} {b:?}", layout.desc);
                    }
                }
            }
        }
    }

    /// The heart of it: after writes to some pages, detiling only the parts
    /// those pages reach, from a buffer that holds the texture's bytes in
    /// those parts' stretches alone and noise everywhere else, leaves the
    /// staging bytes exactly as detiling everything from the whole memory.
    #[test]
    fn a_partial_detile_gives_the_bytes_of_a_whole_one() {
        let mut noise = Noise(0x9e37_79b9_7f4a_7c15);
        let (mut partial_runs, mut kept_parts) = (0, 0);
        for layout in layouts() {
            let parts = parts_of(&layout);
            let Ok(plan) = Plan::new(&layout, layout.size, layout.desc.mips, 0, parts) else { continue };
            let size = layout.size as usize;
            // The texture's memory does not begin on a page of the journal.
            for (page, start) in [(4096usize, 0x7_3000usize), (65536, 0x34_31a000), (4096, 0x1_0800)] {
                let mut title = vec![0u8; size];
                noise.fill(&mut title);
                let mut staged = linear_parts(&layout);
                detile_all(&layout, &title, None, &mut staged);
                for round in 0..6 {
                    // The title writes a few pages (whole pages of the journal: all it tells).
                    let first_page = start / page;
                    let page_count = (start + size).div_ceil(page) - first_page;
                    let writes = 1 + (noise.next() % 3) as usize;
                    let mut pages = Vec::new();
                    for _ in 0..writes {
                        let number = first_page + (noise.next() as usize % page_count);
                        let from = (number * page).saturating_sub(start).min(size);
                        let to = ((number + 1) * page).saturating_sub(start).min(size);
                        noise.fill(&mut title[from..to]);
                        pages.push((number, 100 + round));
                    }
                    // And pages written before the last detile are in the journal too.
                    pages.push((first_page + (noise.next() as usize % page_count), 99));
                    let since = 99 + round;
                    let written = plan.written(start, page, &pages, since);
                    // What a partial read brings: the written parts' stretches, noise elsewhere.
                    let mut read = vec![0u8; size];
                    noise.fill(&mut read);
                    for (a, b) in plan.spans(&written) {
                        read[a..b].copy_from_slice(&title[a..b]);
                    }
                    detile_all(&layout, &read, Some(&written), &mut staged);
                    let mut whole = linear_parts(&layout);
                    detile_all(&layout, &title, None, &mut whole);
                    for i in 0..parts {
                        assert!(
                            staged[i] == whole[i],
                            "{:?}, page {page}: part {i} (written: {}) differs from a whole detile",
                            layout.desc,
                            written[i]
                        );
                    }
                    partial_runs += 1;
                    kept_parts += written.iter().filter(|w| !**w).count();
                    let (done, kept) = plan.bytes(&written);
                    assert!(done + kept <= layout.size && done > 0);
                }
            }
        }
        assert!(partial_runs > 500);
        assert!(kept_parts > 1000, "the test left almost nothing out: {kept_parts}");
    }

    #[test]
    fn a_staging_buffer_that_begins_at_a_smaller_mip_is_planned_from_there() {
        // `VICTORY_HELD_ONLY`: the staging buffer holds mips `first..` of one
        // slice, read from the first `bytes_from(first)` bytes.
        let layout = layout(1024, 1024, 1, 11, 4, 1, Swizzle::SW_64KB_S);
        let first = 2;
        let read = layout.bytes_from(first);
        assert!(read < layout.size);
        let plan = Plan::new(&layout, read, 11, first, 9).unwrap();
        assert_eq!(plan.parts.len(), 9);
        assert!(plan.parts.iter().all(|&(_, end)| end <= read));
        // With the whole chain asked for, the same bytes are too few.
        assert_eq!(Plan::new(&layout, read, 11, 0, 11), Err(Fallback::Bounds));
    }

    #[test]
    fn what_is_not_covered_is_refused() {
        let volume = Layout::new(&Desc { dimension: Dimension::Tex3d, width: 64, height: 64, depth: 16, mips: 3, element_bytes: 4, block: 1, samples: 1, swizzle: Swizzle::SW_4KB_S }).unwrap();
        assert_eq!(Plan::new(&volume, volume.size, 3, 0, 3), Err(Fallback::Volume));
        let single = layout(256, 256, 1, 1, 4, 1, Swizzle::SW_64KB_S);
        assert_eq!(Plan::new(&single, single.size, 1, 0, 1), Err(Fallback::Single));
        let array = layout(64, 64, 6, 1, 4, 1, Swizzle::SW_64KB_S);
        // More parts than the texture has slices.
        assert_eq!(Plan::new(&array, array.size, 1, 0, 7), Err(Fallback::Bounds));
        assert!(Plan::new(&array, array.size, 1, 0, 6).is_ok());
        // An XOR mode nobody configured has no addresses.
        let unconfigured = Layout::new(&Desc { dimension: Dimension::Tex2d, width: 256, height: 256, depth: 2, mips: 1, element_bytes: 4, block: 1, samples: 1, swizzle: Swizzle::SW_64KB_S_X }).unwrap();
        assert_eq!(Plan::new(&unconfigured, unconfigured.size, 1, 0, 2), Err(Fallback::Unaddressable));
    }

    #[test]
    fn pages_written_before_the_last_detile_reach_nothing() {
        let layout = layout(256, 256, 4, 1, 4, 1, Swizzle::SW_64KB_S);
        let plan = Plan::new(&layout, layout.size, 1, 0, 4).unwrap();
        let start = 0x10_0000;
        let page = 65536;
        let all: Vec<(usize, u64)> = (start / page..(start + layout.size as usize).div_ceil(page)).map(|p| (p, 7)).collect();
        assert_eq!(plan.written(start, page, &all, 7), vec![false; 4]);
        assert_eq!(plan.written(start, page, &all, 6), vec![true; 4]);
        // One page of the third slice.
        let third = plan.parts[2].0 as usize;
        let one = [((start + third) / page, 9)];
        assert_eq!(plan.written(start, page, &one, 7), vec![false, false, true, false]);
        assert_eq!(plan.spans(&[false, false, true, false]), vec![(plan.parts[2].0 as usize, plan.parts[2].1 as usize)]);
    }

    /// What a partial detile saves of a whole one's time, on made-up
    /// textures of the sizes titles stream: `cargo test --release -p
    /// victory-gpu --lib amre::texplan -- --ignored --nocapture`.
    #[test]
    #[ignore = "a measurement, not a check"]
    fn measure_partial_against_whole() {
        let mut noise = Noise(7);
        for (name, layout, written_part) in [
            ("2048x2048 BC 12 mips, mip 0 written", layout(2048, 2048, 1, 12, 16, 4, Swizzle::SW_64KB_S), 0usize),
            ("2048x2048 BC 12 mips, mip 2 written", layout(2048, 2048, 1, 12, 16, 4, Swizzle::SW_64KB_S), 2),
            ("1024x1024 RGBA8 x6 array, slice 3 written", layout(1024, 1024, 6, 1, 4, 1, Swizzle::SW_64KB_S), 3),
            ("4096x4096 BC 13 mips (XOR), mip 1 written", layout(4096, 4096, 1, 13, 8, 4, Swizzle::SW_64KB_S_X), 1),
        ] {
            let parts = parts_of(&layout);
            let plan = Plan::new(&layout, layout.size, layout.desc.mips, 0, parts).unwrap();
            let mut title = vec![0u8; layout.size as usize];
            noise.fill(&mut title);
            let mut staged = linear_parts(&layout);
            let mut written = vec![false; parts];
            written[written_part] = true;
            let (done, kept) = plan.bytes(&written);
            let rounds = 20;
            let whole = std::time::Instant::now();
            for _ in 0..rounds {
                detile_all(&layout, &title, None, &mut staged);
            }
            let whole = whole.elapsed();
            let partial = std::time::Instant::now();
            for _ in 0..rounds {
                detile_all(&layout, &title, Some(&written), &mut staged);
            }
            let partial = partial.elapsed();
            println!(
                "{name}: whole {:.2} ms, partial {:.2} ms ({:.0}% less); bytes walked {:.1} of {:.1} MiB ({:.0}% less)",
                whole.as_secs_f64() * 1e3 / f64::from(rounds),
                partial.as_secs_f64() * 1e3 / f64::from(rounds),
                100.0 - partial.as_secs_f64() * 100.0 / whole.as_secs_f64(),
                done as f64 / 1048576.0,
                (done + kept) as f64 / 1048576.0,
                kept as f64 * 100.0 / (done + kept) as f64,
            );
        }
    }

    #[test]
    fn stretches_that_touch_are_read_as_one() {
        let plan = Plan { parts: vec![(0, 100), (100, 300), (500, 600), (250, 520)] };
        assert_eq!(plan.spans(&[true, true, false, false]), vec![(0, 300)]);
        assert_eq!(plan.spans(&[true, false, true, false]), vec![(0, 100), (500, 600)]);
        assert_eq!(plan.spans(&[true, true, true, true]), vec![(0, 600)]);
        assert_eq!(plan.bytes(&[true, false, true, false]), (200, 400));
        assert_eq!(plan.spans(&[false; 4]), vec![]);
    }
}
