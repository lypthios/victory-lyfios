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
//! (a subresource is not one array slice there), multisampled ones, and a
//! layout whose stretches do not fit the bytes read.
//!
//! That is the geometry. *When* the journal is asked, the bytes read and
//! the asking taken as consumed is [`pass`], which also says what else
//! may put other bytes under a subresource with no page written (a page
//! the runtime swapped, memory the title gave back and got again, a
//! detile by another way) and takes the whole texture whenever any of it
//! happened since the last pass or happens during this one. The first
//! attempt had the geometry right and the order wrong, and was taken out
//! after a review; `coherence` below is the title writing, swapping and
//! freeing between any two steps of a pass.
//!
//! Still locked (`crate::amre::Modules::resolve`): nothing here runs in a
//! session until a review with measurements from real ones says so.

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

/// What may put other bytes under a texture with no page of it written,
/// each a number that only grows, taken before a pass and again after it:
/// `watch::changes` (the runtime's changes of a mapping, odd while one is
/// under way), `watch::handovers` (memory given to the title or given
/// back), the staging buffer's detiles by another way than [`pass`] (the
/// hashed ways, a bake), and last `watch::handing`, which does not grow:
/// how many handovers are under way, 0 when the others can be gone by.
pub(crate) type Stamp = [u64; 4];

/// What a staging buffer is known to hold after a [`pass`]: every part
/// detiled from bytes read after the asking `asked`, or kept from an
/// earlier pass because no page of it was written before that asking, and
/// nothing else changed while `stamp` stood.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Held {
    asked: u64,
    stamp: Stamp,
}

/// A texture's memory and staging buffer, as a [`pass`] uses them
/// (`texture.rs`: the journal, the kernel's copy and `Layout::detile`; the
/// tests: the same journal over memory of their own, with a hook between
/// any two steps).
pub(crate) trait Source {
    fn stamp(&self) -> Stamp;
    /// `watch::writes` of the texture's memory: the asking's number and
    /// the pages written since tracking began. `None`: not write-watched.
    fn ask(&mut self) -> Option<(u64, Vec<(usize, u64)>)>;
    /// Reads title memory into the bytes detiled from: the stretches
    /// given, or with `None` all of it.
    fn read(&mut self, stretches: Option<&[(usize, usize)]>);
    /// Detiles the parts marked (`None`: every part) from what was read;
    /// whether every one of them was detiled.
    fn detile(&mut self, only: Option<&[bool]>) -> bool;
}

/// Why a [`pass`] detiled every part.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Why {
    /// Nothing is known of what the staging buffer holds: the first pass,
    /// or the asking or the stamp it was left with are not those found.
    Untrusted,
    /// The runtime is changing a mapping, or memory is being handed over.
    Changing,
    /// The written pages reach every part, or none.
    Reach,
    /// A part was refused by the detile.
    Refused,
    /// The stamp moved while the parts were read and detiled.
    Moved,
}

/// What a [`pass`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pass {
    /// No page written since the last pass: nothing read, nothing detiled.
    Unchanged,
    /// Only the parts written pages reach: how many, how many were kept,
    /// and the bytes of title memory in the stretches of each.
    Partial { done: usize, kept: usize, read: u64, left: u64 },
    Whole(Why),
}

/// One refresh of a texture in write-watched memory with one asking of
/// the journal, partial where that is known to be right and whole wherever
/// it is not. `None`: the memory is not write-watched; nothing was done.
///
/// What a review of the first attempt refused (two askings, the stamp read
/// once and after the first of them; `texture.rs` `Staging::amre_partial`
/// has the story) is closed by order and by one rule, with nothing held
/// over the title's memory:
///
/// 1. **The stamp, then one asking, then the reads.** The asking takes the
///    kernel's written bits and arms them again in one call
///    (`GetWriteWatch` with reset), before a byte is read. A write that
///    lands later, while the parts are chosen, read or detiled, sets its
///    bit again and is told by a later asking under a higher number: the
///    part is torn or stale for now, as it is on the whole way, and is not
///    forgotten. That is all the whole way relies on, part by part: a part
///    is left out exactly when the whole way's own test (`asked > since`)
///    is false for every page of its stretch.
/// 2. **`asked` moves last.** The journal is not used up by reading it: a
///    page stays "written at asking n" for every asker. What counts as
///    consumed is `asked` alone, and it is set to this asking's number only
///    after every marked part was read after the asking and detiled, and
///    the stamp was read again and found as before. Until then a pass that
///    gives up has consumed nothing.
/// 3. **Anything else is the whole way, in the same pass, on the same
///    asking**: nothing trusted yet, another way detiled the buffer or
///    moved `asked` since ([`Held`] is compared whole), a mapping changing
///    or changed, memory handed over or being handed over (we are told of
///    a free before the memory goes and of an allocation after it is
///    there: between the word and the deed nothing is built upon), a part
///    refused. The whole way reads
///    everything after the asking, so it owes nothing to what the buffer
///    held; it is trusted again only if the stamp stood still across it.
///
/// So after a pass every part holds bytes read after every write the
/// journal told at or before `asked`, or `asked` did not move. A part that
/// is older than a write always has that write ahead of `asked`.
pub(crate) fn pass(
    plan: &Plan,
    start: usize,
    page: usize,
    asked: &mut u64,
    held: &mut Option<Held>,
    source: &mut impl Source,
) -> Option<Pass> {
    let before = source.stamp();
    let (now, pages) = source.ask()?;
    // The whole way's own rule, untouched: nothing written, nothing done.
    if *asked != 0 && !pages.iter().any(|&(_, at)| at > *asked) {
        return Some(Pass::Unchanged);
    }
    let still = before[0].is_multiple_of(2) && before[3] == 0;
    let why = if !still {
        Why::Changing
    } else if *asked == 0 || *held != Some(Held { asked: *asked, stamp: before }) {
        Why::Untrusted
    } else {
        let written = plan.written(start, page, &pages, *asked);
        let done = written.iter().filter(|w| **w).count();
        if done == 0 || done == written.len() {
            Why::Reach
        } else {
            source.read(Some(&plan.spans(&written)));
            if !source.detile(Some(&written)) {
                Why::Refused
            } else if source.stamp() != before {
                Why::Moved
            } else {
                *asked = now;
                *held = Some(Held { asked: now, stamp: before });
                let (read, left) = plan.bytes(&written);
                return Some(Pass::Partial { done, kept: written.len() - done, read, left });
            }
        }
    };
    // Not trusted while it is being filled, nor after if it was not filled.
    *held = None;
    source.read(None);
    let all = source.detile(None);
    *asked = now;
    if all && still && source.stamp() == before {
        *held = Some(Held { asked: now, stamp: before });
    }
    Some(Pass::Whole(why))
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

    /// [`pass`] itself, against the real journal (`crate::watch::writes`)
    /// over write-watched memory of the tests' own, with a "title" that
    /// writes between any two steps of a pass: every test ends by holding
    /// the staging bytes, byte for byte, against a whole detile of what the
    /// memory holds then. The stamp is the tests' own number (the real
    /// ones are moved by every other test that maps a view), but for the
    /// handovers where it says so.
    #[cfg(windows)]
    mod coherence {
        use super::*;
        use std::cell::Cell;
        use std::rc::Rc;
        use windows_sys::Win32::System::Memory::{
            MEM_COMMIT, MEM_DECOMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, ResetWriteWatch, VirtualAlloc, VirtualFree,
        };

        const MEM_WRITE_WATCH: u32 = 0x20_0000;
        const PAGE: usize = crate::watch::PAGE;
        const KERNEL_PAGE: usize = 4096;
        /// Where in its allocation a texture begins: on no page's edge, the
        /// journal's or the kernel's.
        const LEAD: usize = 0x3800;

        /// Write-watched memory with a texture's `size` bytes in it.
        struct Arena {
            base: usize,
            len: usize,
            size: usize,
        }

        impl Arena {
            fn new(size: usize) -> Arena {
                let len = (LEAD + size).next_multiple_of(PAGE);
                // SAFETY: a fresh write-watched allocation, freed when dropped.
                let base = unsafe { VirtualAlloc(std::ptr::null(), len, MEM_RESERVE | MEM_COMMIT | MEM_WRITE_WATCH, PAGE_READWRITE) } as usize;
                assert_ne!(base, 0);
                Arena { base, len, size }
            }

            /// The texture's address.
            fn at(&self) -> usize {
                self.base + LEAD
            }

            /// What the texture's memory holds now.
            fn bytes(&self) -> Vec<u8> {
                let mut bytes = vec![0u8; self.size];
                crate::host::copy_mapped(bytes.as_mut_ptr(), self.at() as *const u8, self.size, false);
                bytes
            }

            /// The title writes `[from, to)` of the texture.
            fn write(&self, from: usize, to: usize, noise: &mut Noise) {
                let to = to.min(self.size);
                if from >= to {
                    return;
                }
                let mut bytes = vec![0u8; to - from];
                noise.fill(&mut bytes);
                // SAFETY: committed bytes of our allocation; whoever reads
                // them meanwhile does so through the kernel's copy.
                unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), (self.at() + from) as *mut u8, bytes.len()) };
            }

            /// `[from, to)` of the texture shows other bytes with no write
            /// told: as a page the runtime swapped under it, or memory that
            /// was given back and given again.
            fn swap(&self, from: usize, to: usize, noise: &mut Noise) {
                self.write(from, to, noise);
                let first = (self.at() + from) / KERNEL_PAGE * KERNEL_PAGE;
                let last = (self.at() + to.min(self.size)).next_multiple_of(KERNEL_PAGE);
                // SAFETY: pages of our write-watched allocation.
                assert_eq!(unsafe { ResetWriteWatch(first as *const _, last - first) }, 0);
            }
        }

        impl Drop for Arena {
            fn drop(&mut self) {
                // SAFETY: the allocation made in `new`.
                unsafe { VirtualFree(self.base as *mut _, 0, MEM_RELEASE) };
            }
        }

        /// Between which steps of a pass the title does something.
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        enum At {
            /// The stamp is taken, the journal not asked yet.
            Planning,
            /// The journal was asked: the parts are chosen next.
            Asked,
            /// Half of the first stretch is read.
            Reading,
            /// Everything is read, nothing detiled.
            Read,
            /// Detiled; the stamp is looked at next.
            Detiled,
        }

        const POINTS: [At; 5] = [At::Planning, At::Asked, At::Reading, At::Read, At::Detiled];

        /// `f`, the first time a pass comes to `point`.
        fn once(point: At, f: impl FnOnce()) -> impl FnMut(At) {
            let mut f = Some(f);
            move |at| {
                if at == point
                    && let Some(f) = f.take()
                {
                    f()
                }
            }
        }

        /// The staging buffer's parts: `(mip, slice)` each (3D: a mip with
        /// all its depth).
        fn shape(layout: &Layout) -> Vec<(u32, u32)> {
            if layout.desc.dimension == Dimension::Tex3d {
                (0..layout.desc.mips).map(|mip| (mip, 0)).collect()
            } else {
                (0..parts_of(layout)).map(|i| part(layout, 0, i)).collect()
            }
        }

        fn empty(layout: &Layout) -> Vec<Vec<u8>> {
            shape(layout)
                .iter()
                .map(|&(mip, _)| {
                    let m = layout.mips[mip as usize];
                    vec![0u8; (m.width * m.height * m.depth.max(1) * layout.desc.element_bytes) as usize]
                })
                .collect()
        }

        /// The parts marked (`None`: all) detiled from `tiled`.
        fn rows(layout: &Layout, tiled: &[u8], only: Option<&[bool]>, into: &mut [Vec<u8>]) {
            for (i, (&(mip, slice), out)) in shape(layout).iter().zip(into.iter_mut()).enumerate() {
                if only.is_some_and(|only| !only[i]) {
                    continue;
                }
                let m = layout.mips[mip as usize];
                let pitch = (m.width * layout.desc.element_bytes) as usize;
                layout.detile(tiled, mip, slice, out, pitch, pitch * m.height as usize).unwrap();
            }
        }

        /// What `texture.rs` keeps of a texture, and does with it.
        struct Texture<'a> {
            layout: &'a Layout,
            arena: &'a Arena,
            plan: Option<Plan>,
            staged: Vec<Vec<u8>>,
            read: Vec<u8>,
            asked: u64,
            held: Option<Held>,
            stamp: Rc<Cell<Stamp>>,
            /// Only the written parts' stretches are read, into noise
            /// (unless the time is what is looked at).
            stretches: bool,
            noisy: bool,
            /// The handovers are `crate::watch`'s own.
            real: bool,
            /// A partial detile gives up after its first part.
            refuse: bool,
            noise: Noise,
        }

        impl<'a> Texture<'a> {
            fn new(layout: &'a Layout, arena: &'a Arena) -> Texture<'a> {
                assert!(arena.size as u64 >= layout.size);
                let parts = shape(layout).len();
                Texture {
                    layout,
                    arena,
                    plan: Plan::new(layout, layout.size, layout.desc.mips, 0, parts).ok(),
                    staged: empty(layout),
                    read: vec![0u8; layout.size as usize],
                    asked: 0,
                    held: None,
                    stamp: Rc::new(Cell::new([0; 4])),
                    stretches: true,
                    noisy: true,
                    real: false,
                    refuse: false,
                    noise: Noise(0x5bd1_e995_0bad_cafe),
                }
            }

            /// The texture's bytes that are part `i`'s.
            fn stretch(&self, i: usize) -> (usize, usize) {
                let (a, b) = self.plan.as_ref().expect("planned").parts[i];
                (a as usize, b as usize)
            }

            /// Bytes of part `i` on pages of the journal that hold no byte
            /// of another part: a write there marks part `i` alone.
            fn inside(&self, i: usize) -> (usize, usize) {
                let (a, b) = self.stretch(i);
                let at = self.arena.at();
                let (from, to) = ((at + a).next_multiple_of(PAGE) - at, (at + b) / PAGE * PAGE - at);
                assert!(from < to, "part {i} holds no whole page");
                (from, to)
            }

            fn bump(&self, which: usize, by: u64) {
                let mut stamp = self.stamp.get();
                stamp[which] += by;
                self.stamp.set(stamp);
            }

            /// One refresh, as `Staging::refresh_timed` does it: AMRE's
            /// pass where there is a plan, the whole way where there is
            /// none.
            fn pass(&mut self, mut hook: impl FnMut(At)) -> Pass {
                let (at, size) = (self.arena.at(), self.layout.size as usize);
                let Some(plan) = self.plan.clone() else {
                    let (now, changed) = crate::watch::writes_since(at, at + size, false, self.asked).expect("write-watched");
                    if self.asked != 0 && !changed {
                        return Pass::Unchanged;
                    }
                    self.asked = now;
                    crate::host::copy_mapped(self.read.as_mut_ptr(), at as *const u8, size, false);
                    rows(self.layout, &self.read, None, &mut self.staged);
                    return Pass::Whole(Why::Untrusted);
                };
                let (mut asked, mut held) = (self.asked, self.held);
                let passed = pass(&plan, at, PAGE, &mut asked, &mut held, &mut Run { texture: self, hook: &mut hook }).expect("write-watched");
                (self.asked, self.held) = (asked, held);
                passed
            }

            fn quiet(&mut self) -> Pass {
                self.pass(|_| {})
            }

            /// The parts that are not what a whole detile of the memory as
            /// it is now gives.
            fn stale(&self) -> Vec<usize> {
                let mut whole = empty(self.layout);
                rows(self.layout, &self.arena.bytes()[..self.layout.size as usize], None, &mut whole);
                (0..whole.len()).filter(|&i| whole[i] != self.staged[i]).collect()
            }

            #[track_caller]
            fn assert_whole(&self, what: &str) {
                assert_eq!(self.stale(), Vec::<usize>::new(), "{what}: parts that differ from a whole detile ({:?})", self.layout.desc);
            }

            /// With the title at rest: passes until one finds nothing
            /// written, and then the staging bytes are a whole detile's.
            #[track_caller]
            fn settle(&mut self, what: &str) {
                let mut passes = 0;
                while self.quiet() != Pass::Unchanged {
                    passes += 1;
                    assert!(passes < 4, "{what}: never at rest");
                }
                self.assert_whole(what);
            }
        }

        struct Run<'r, 'a> {
            texture: &'r mut Texture<'a>,
            hook: &'r mut dyn FnMut(At),
        }

        impl Run<'_, '_> {
            fn copy(&mut self, from: usize, to: usize) {
                let t = &mut *self.texture;
                assert!(from <= to && to <= t.read.len());
                // SAFETY: `from..to` lies in the read buffer and in the texture's memory.
                let into = unsafe { t.read.as_mut_ptr().add(from) };
                crate::host::copy_mapped(into, (t.arena.at() + from) as *const u8, to - from, false);
            }
        }

        impl Source for Run<'_, '_> {
            fn stamp(&self) -> Stamp {
                let mut stamp = self.texture.stamp.get();
                if self.texture.real {
                    stamp[1] = crate::watch::handovers();
                    stamp[3] = crate::watch::handing();
                }
                stamp
            }

            fn ask(&mut self) -> Option<(u64, Vec<(usize, u64)>)> {
                (self.hook)(At::Planning);
                let (at, size) = (self.texture.arena.at(), self.texture.layout.size as usize);
                let told = crate::watch::writes(at, at + size, false);
                (self.hook)(At::Asked);
                told
            }

            fn read(&mut self, stretches: Option<&[(usize, usize)]>) {
                let whole = [(0, self.texture.read.len())];
                let stretches = match stretches {
                    Some(stretches) if self.texture.stretches => {
                        // Whatever the last texture left: nothing of it may show.
                        let t = &mut *self.texture;
                        if t.noisy {
                            t.noise.fill(&mut t.read);
                        }
                        stretches
                    }
                    _ => &whole[..],
                };
                let mut told = false;
                for &(from, to) in stretches {
                    let half = from + (to - from) / 2;
                    self.copy(from, half);
                    if !told {
                        (self.hook)(At::Reading);
                        told = true;
                    }
                    self.copy(half, to);
                }
            }

            fn detile(&mut self, only: Option<&[bool]>) -> bool {
                (self.hook)(At::Read);
                let t = &mut *self.texture;
                if t.refuse
                    && let Some(only) = only
                {
                    let mut first = vec![false; only.len()];
                    if let Some(i) = only.iter().position(|w| *w) {
                        first[i] = true;
                    }
                    rows(t.layout, &t.read, Some(&first), &mut t.staged);
                    return false;
                }
                rows(t.layout, &t.read, only, &mut t.staged);
                (self.hook)(At::Detiled);
                true
            }
        }

        /// Six slices of four pages each: parts far enough apart to be
        /// written one at a time.
        fn array() -> Layout {
            layout(256, 256, 6, 1, 4, 1, Swizzle::SW_64KB_S)
        }

        /// A texture over fresh memory full of noise, detiled once (whole:
        /// nothing is trusted yet) and at rest.
        fn begun<'a>(layout: &'a Layout, arena: &'a Arena, noise: &mut Noise) -> Texture<'a> {
            arena.write(0, arena.size, noise);
            let mut texture = Texture::new(layout, arena);
            assert_eq!(texture.quiet(), Pass::Whole(Why::Untrusted));
            texture.settle("the first detile");
            texture
        }

        #[test]
        fn only_the_parts_written_are_detiled_and_read() {
            let layout = array();
            let arena = Arena::new(layout.size as usize);
            let mut noise = Noise(11);
            let mut texture = begun(&layout, &arena, &mut noise);
            let (from, to) = texture.inside(2);
            arena.write(from + 100, from + 200, &mut noise);
            let passed = texture.quiet();
            let (a, b) = texture.stretch(2);
            assert_eq!(passed, Pass::Partial { done: 1, kept: 5, read: (b - a) as u64, left: layout.size - (b - a) as u64 });
            texture.assert_whole("one slice written");
            assert_eq!(texture.quiet(), Pass::Unchanged);
            // The whole slice and the last byte of the one before it.
            arena.write(from, to, &mut noise);
            arena.write(a - 1, a, &mut noise);
            assert!(matches!(texture.quiet(), Pass::Partial { done: 2, kept: 4, .. }));
            texture.assert_whole("two slices written");
        }

        #[test]
        fn a_write_while_the_parts_are_chosen_is_detiled_in_the_same_pass() {
            let layout = array();
            let arena = Arena::new(layout.size as usize);
            let mut noise = Noise(12);
            let mut texture = begun(&layout, &arena, &mut noise);
            let (one, other) = (texture.inside(1), texture.inside(4));
            arena.write(one.0, one.1, &mut noise);
            // After the stamp, before the journal is asked: the asking tells it.
            let passed = texture.pass(once(At::Planning, || arena.write(other.0, other.1, &mut noise)));
            assert!(matches!(passed, Pass::Partial { done: 2, kept: 4, .. }), "{passed:?}");
            texture.assert_whole("a write before the asking");
            assert_eq!(texture.quiet(), Pass::Unchanged);
        }

        #[test]
        fn a_write_after_the_asking_is_not_taken_for_read_and_comes_with_the_next_pass() {
            for point in [At::Asked, At::Reading, At::Read, At::Detiled] {
                let layout = array();
                let arena = Arena::new(layout.size as usize);
                let mut noise = Noise(13);
                let mut texture = begun(&layout, &arena, &mut noise);
                let (one, other) = (texture.inside(1), texture.inside(4));
                arena.write(one.0, one.1, &mut noise);
                // Into a part this pass leaves out, and into the one it is at.
                let passed = texture.pass(once(point, || {
                    arena.write(other.0, other.1, &mut noise);
                    arena.write(one.0, one.1, &mut noise);
                }));
                assert!(matches!(passed, Pass::Partial { done: 1, kept: 5, .. }), "{point:?}: {passed:?}");
                // The part left out is behind the memory now, as it is after a
                // whole detile that such a write follows: and the journal has
                // the write ahead of what the pass took.
                let stale = texture.stale();
                assert!(stale.contains(&4), "{point:?}: {stale:?}");
                assert_eq!(stale.contains(&1), point != At::Asked, "{point:?}: {stale:?}");
                let passed = texture.quiet();
                assert!(matches!(passed, Pass::Partial { done: 2, kept: 4, .. }), "{point:?}: {passed:?}");
                texture.assert_whole("the pass after a late write");
                assert_eq!(texture.quiet(), Pass::Unchanged);
            }
        }

        #[test]
        fn a_write_across_a_page_and_two_parts_marks_both() {
            let layout = array();
            let arena = Arena::new(layout.size as usize);
            let mut noise = Noise(14);
            let mut texture = begun(&layout, &arena, &mut noise);
            // Two bytes, one in each of two slices that meet inside a page.
            let edge = texture.stretch(3).0;
            assert_eq!(texture.stretch(2).1, edge);
            assert_ne!((arena.at() + edge) % PAGE, 0);
            arena.write(edge - 1, edge + 1, &mut noise);
            assert!(matches!(texture.quiet(), Pass::Partial { done: 2, kept: 4, .. }));
            texture.assert_whole("a write across two slices");
            // And one that crosses a page of the journal's as well, from the
            // end of one slice to the middle of the next, while it is read.
            let page = (arena.at() + edge).next_multiple_of(PAGE) - arena.at();
            arena.write(texture.inside(0).0, texture.inside(0).0 + 1, &mut noise);
            let passed = texture.pass(once(At::Reading, || arena.write(edge - 3000, page + 3000, &mut noise)));
            assert!(matches!(passed, Pass::Partial { done: 1, kept: 5, .. }), "{passed:?}");
            assert!(matches!(texture.quiet(), Pass::Partial { done: 2, kept: 4, .. }));
            texture.assert_whole("a late write across a page and two slices");
        }

        #[test]
        fn a_mapping_changed_between_two_passes_is_detiled_whole() {
            let layout = array();
            let arena = Arena::new(layout.size as usize);
            let mut noise = Noise(15);
            let mut texture = begun(&layout, &arena, &mut noise);
            let (one, other) = (texture.inside(1), texture.inside(4));
            // What the stamp is for: a part shows other bytes with no write
            // told. By the pages alone it would be left as it was.
            arena.swap(other.0, other.1, &mut noise);
            arena.write(one.0, one.1, &mut noise);
            let mut blind = Texture { staged: texture.staged.clone(), read: texture.read.clone(), plan: texture.plan.clone(), stamp: Rc::new(Cell::new(texture.stamp.get())), noise: Noise(1), ..texture };
            // (Only one of the two may ask first: the journal answers both.)
            assert!(matches!(blind.quiet(), Pass::Partial { done: 1, kept: 5, .. }));
            assert_eq!(blind.stale(), vec![4], "the test's swap is not one the journal misses");
            // The runtime says it changed a mapping.
            texture.bump(0, 2);
            assert_eq!(texture.quiet(), Pass::Whole(Why::Untrusted));
            texture.assert_whole("a mapping changed since the last pass");
            // And is built upon again.
            arena.write(one.0, one.1, &mut noise);
            assert!(matches!(texture.quiet(), Pass::Partial { done: 1, kept: 5, .. }));
            texture.assert_whole("after it");
        }

        #[test]
        fn a_mapping_changing_while_the_parts_are_read_is_detiled_whole() {
            for point in POINTS {
                for done_by_the_end in [true, false] {
                    let layout = array();
                    let arena = Arena::new(layout.size as usize);
                    let mut noise = Noise(16);
                    let mut texture = begun(&layout, &arena, &mut noise);
                    let (one, other) = (texture.inside(1), texture.inside(4));
                    arena.write(one.0, one.1, &mut noise);
                    let stamp = texture.stamp.clone();
                    let passed = texture.pass(once(point, || {
                        arena.swap(other.0, other.1, &mut noise);
                        let mut now = stamp.get();
                        now[0] += if done_by_the_end { 2 } else { 1 };
                        stamp.set(now);
                    }));
                    assert_eq!(passed, Pass::Whole(Why::Moved), "{point:?}");
                    // The whole detile read everything after the swap.
                    texture.assert_whole("a mapping changed during the pass");
                    if !done_by_the_end {
                        // Still under way: whatever is written, whole.
                        arena.write(one.0, one.1, &mut noise);
                        assert_eq!(texture.quiet(), Pass::Whole(Why::Changing), "{point:?}");
                        texture.bump(0, 1);
                    }
                    // Not trusted after a pass the stamp moved under: whole
                    // once more, and by parts from then on.
                    arena.write(one.0, one.1, &mut noise);
                    assert_eq!(texture.quiet(), Pass::Whole(Why::Untrusted), "{point:?}");
                    arena.write(one.0, one.1, &mut noise);
                    assert!(matches!(texture.quiet(), Pass::Partial { done: 1, kept: 5, .. }), "{point:?}");
                    texture.assert_whole("after the change");
                }
            }
        }

        #[test]
        fn a_mapping_that_is_changing_is_never_read_by_parts() {
            let layout = array();
            let arena = Arena::new(layout.size as usize);
            let mut noise = Noise(17);
            let mut texture = begun(&layout, &arena, &mut noise);
            let (one, other) = (texture.inside(1), texture.inside(4));
            // Under way when the pass begins, and for two passes more: the
            // pages go while they are read.
            texture.bump(0, 1);
            for _ in 0..3 {
                arena.write(one.0, one.1, &mut noise);
                let passed = texture.pass(once(At::Reading, || arena.swap(other.0, other.1, &mut noise)));
                assert_eq!(passed, Pass::Whole(Why::Changing));
                assert_eq!(texture.held, None);
            }
            texture.bump(0, 1);
            arena.write(one.0, one.1, &mut noise);
            assert_eq!(texture.quiet(), Pass::Whole(Why::Untrusted));
            texture.assert_whole("after a long change");
        }

        #[test]
        fn memory_handed_over_is_detiled_whole() {
            // The generation of what lies at the address: between two
            // passes, and at every step of one.
            for point in [None, Some(At::Planning), Some(At::Asked), Some(At::Reading), Some(At::Read), Some(At::Detiled)] {
                let layout = array();
                let arena = Arena::new(layout.size as usize);
                let mut noise = Noise(18);
                let mut texture = begun(&layout, &arena, &mut noise);
                let (one, other) = (texture.inside(1), texture.inside(4));
                let stamp = texture.stamp.clone();
                let mut hand_over = || {
                    arena.swap(other.0, other.1, &mut noise);
                    let mut now = stamp.get();
                    now[1] += 1;
                    stamp.set(now);
                };
                let passed = match point {
                    None => {
                        hand_over();
                        arena.write(one.0, one.0 + 1, &mut Noise(3));
                        texture.quiet()
                    }
                    Some(point) => {
                        arena.write(one.0, one.0 + 1, &mut Noise(3));
                        texture.pass(once(point, hand_over))
                    }
                };
                assert_eq!(passed, Pass::Whole(if point.is_none() { Why::Untrusted } else { Why::Moved }), "{point:?}");
                texture.assert_whole("memory handed over");
            }
        }

        #[test]
        fn memory_that_is_being_handed_over_is_never_read_by_parts() {
            let layout = array();
            let arena = Arena::new(layout.size as usize);
            let mut noise = Noise(28);
            let mut texture = begun(&layout, &arena, &mut noise);
            let (one, other) = (texture.inside(1), texture.inside(4));
            // The title's free has been told (the count says so already) and
            // the memory is still there: the bytes of before the free.
            texture.bump(3, 1);
            texture.bump(1, 1);
            arena.write(one.0, one.1, &mut noise);
            assert_eq!(texture.quiet(), Pass::Whole(Why::Changing));
            assert_eq!(texture.held, None);
            // Now it goes (other bytes, no write told), and the call is over.
            arena.swap(other.0, other.1, &mut noise);
            let mut stamp = texture.stamp.get();
            stamp[1] += 1;
            stamp[3] -= 1;
            texture.stamp.set(stamp);
            // A slice is written: by the count alone, which stood at "freed"
            // through the pass above, the other would be kept as it was.
            arena.write(one.0, one.1, &mut noise);
            assert_eq!(texture.quiet(), Pass::Whole(Why::Untrusted));
            texture.assert_whole("after a free that was told before it was done");
            // One that begins while the parts are read.
            arena.write(one.0, one.1, &mut noise);
            let stamp = texture.stamp.clone();
            let passed = texture.pass(once(At::Reading, || {
                let mut now = stamp.get();
                now[3] += 1;
                stamp.set(now);
                arena.swap(other.0, other.1, &mut Noise(5));
            }));
            assert_eq!(passed, Pass::Whole(Why::Moved));
            assert_eq!(texture.held, None);
            texture.assert_whole("a handover begun during the pass");
        }

        #[test]
        fn an_address_used_again_is_detiled_whole() {
            let layout = array();
            let arena = Arena::new(layout.size as usize);
            let mut noise = Noise(19);
            let mut texture = begun(&layout, &arena, &mut noise);
            texture.real = true;
            // (The handovers are the real ones from here on, which other
            // tests move too: whole or not, as it comes.)
            arena.write(texture.inside(1).0, texture.inside(1).1, &mut noise);
            texture.quiet();
            texture.settle("before the memory goes");
            // The title gives the memory back and is given the same
            // addresses again, as `xmem` tells of both: zeros now, and no
            // page of them written.
            let before = crate::watch::handovers();
            {
                let _handing = crate::watch::title_memory_handing_over();
                crate::watch::title_memory_freed(arena.base, arena.len);
                assert!(crate::watch::handovers() > before);
                // Told, and the memory still there: a pass now has the
                // count that says "freed" and the bytes from before it.
                // Nothing is built on that.
                arena.write(texture.inside(1).0, texture.inside(1).1, &mut noise);
                assert_eq!(texture.quiet(), Pass::Whole(Why::Changing));
                assert_eq!(texture.held, None);
                // SAFETY: our allocation, committed again below.
                assert_ne!(unsafe { VirtualFree(arena.base as *mut _, arena.len, MEM_DECOMMIT) }, 0);
            }
            {
                let _handing = crate::watch::title_memory_handing_over();
                // SAFETY: the pages just decommitted, of our allocation.
                assert_eq!(unsafe { VirtualAlloc(arena.base as *const _, arena.len, MEM_COMMIT, PAGE_READWRITE) } as usize, arena.base);
                let between = crate::watch::handovers();
                crate::watch::title_memory_allocated(arena.base, arena.len);
                assert!(crate::watch::handovers() > between);
            }
            assert_eq!(crate::watch::handing(), 0);
            assert!(arena.bytes().iter().all(|&b| b == 0));
            // It writes one slice of what is there now.
            arena.write(texture.inside(1).0, texture.inside(1).1, &mut noise);
            assert!(matches!(texture.quiet(), Pass::Whole(_)));
            texture.assert_whole("an address used again");
            assert!(texture.staged[4].iter().all(|&b| b == 0), "a slice of the memory that was there before");
            // Another texture at the address begins with nothing trusted,
            // whatever the journal holds of the memory that was there.
            let mut next = Texture::new(&layout, &arena);
            arena.write(texture.inside(3).0, texture.inside(3).1, &mut noise);
            assert_eq!(next.quiet(), Pass::Whole(Why::Untrusted));
            next.assert_whole("another texture at the address");
        }

        #[test]
        fn two_textures_over_the_same_pages_each_see_every_write() {
            // An array and a chain of mips over the same memory, each with a
            // journal number and a staging buffer of its own.
            let (slices, chain) = (array(), layout(512, 512, 1, 10, 4, 1, Swizzle::SW_64KB_S));
            let arena = Arena::new(slices.size.max(chain.size) as usize);
            let mut noise = Noise(20);
            let mut one = begun(&slices, &arena, &mut noise);
            let mut two = Texture::new(&chain, &arena);
            assert_eq!(two.quiet(), Pass::Whole(Why::Untrusted));
            two.stretches = false;
            let (mut by_parts, mut whole) = (0, 0);
            for round in 0..40 {
                // Written as either texture's part, or anywhere.
                let (from, to) = match round % 3 {
                    0 => one.inside(noise.next() as usize % 6),
                    1 => two.stretch(noise.next() as usize % 10),
                    _ => {
                        let from = noise.next() as usize % arena.size;
                        (from, from + 1 + noise.next() as usize % (3 * PAGE))
                    }
                };
                arena.write(from, to, &mut noise);
                // Whichever asks first takes the kernel's bits: the other
                // has them from the journal. And the title writes on while
                // the first is read.
                let late = one.inside(noise.next() as usize % 6);
                let order = round % 2 == 0;
                for first in [order, !order] {
                    let texture = if first { &mut one } else { &mut two };
                    let passed = if first == order {
                        texture.pass(once(POINTS[round % 5], || arena.write(late.0, late.0 + 9, &mut Noise(round as u64 + 1))))
                    } else {
                        texture.quiet()
                    };
                    match passed {
                        Pass::Partial { .. } => by_parts += 1,
                        _ => whole += 1,
                    }
                }
                one.settle("the array");
                two.settle("the chain");
            }
            assert!(by_parts > 20 && whole > 0, "{by_parts} by parts, {whole} whole");
        }

        #[test]
        fn several_mips_and_slices_written_at_any_step_come_out_as_a_whole_detile() {
            let mut noise = Noise(21);
            let (mut by_parts, mut kept, mut late) = (0, 0, 0);
            for (n, layout) in [
                layout(300, 200, 3, 5, 4, 1, Swizzle::SW_64KB_S),
                layout(512, 256, 2, 10, 8, 4, Swizzle::SW_64KB_D),
                layout(1024, 1024, 1, 11, 16, 4, Swizzle::SW_64KB_S_X),
                layout(129, 65, 4, 3, 2, 1, Swizzle::SW_4KB_S),
                layout(256, 256, 1, 9, 4, 1, Swizzle::LINEAR),
                layout(512, 512, 4, 10, 4, 1, Swizzle::SW_64KB_Z_X),
                layout(64, 64, 6, 1, 4, 1, Swizzle::SW_256B_S),
            ]
            .iter()
            .enumerate()
            {
                let arena = Arena::new(layout.size as usize);
                let mut texture = begun(layout, &arena, &mut noise);
                texture.stretches = n % 2 == 0;
                let parts = shape(layout).len();
                for round in 0..24 {
                    // Before the pass: one part, a few bytes anywhere, or both.
                    if round % 4 != 3 {
                        let (from, to) = texture.stretch(noise.next() as usize % parts);
                        let from = from + noise.next() as usize % (to - from);
                        arena.write(from, to.min(from + 1 + noise.next() as usize % (2 * PAGE)), &mut noise);
                    }
                    if round % 3 == 0 {
                        let from = noise.next() as usize % arena.size;
                        arena.write(from, from + 1 + noise.next() as usize % 9000, &mut noise);
                    }
                    // During it: the same, at one step or another.
                    let point = POINTS[noise.next() as usize % 5];
                    let (from, to) = texture.stretch(noise.next() as usize % parts);
                    let mut theirs = Noise(noise.next() | 1);
                    let passed = if round % 5 == 4 {
                        texture.quiet()
                    } else {
                        late += 1;
                        texture.pass(once(point, || arena.write(from, to.min(from + 20_000), &mut theirs)))
                    };
                    if let Pass::Partial { kept: k, .. } = passed {
                        by_parts += 1;
                        kept += k;
                    }
                    texture.settle("mips and slices");
                }
            }
            assert!(by_parts > 40 && kept > 200 && late > 100, "{by_parts} passes by parts kept {kept} parts; {late} late writes");
        }

        #[test]
        fn what_has_no_plan_takes_the_whole_way() {
            let volume = Layout::new(&Desc { dimension: Dimension::Tex3d, width: 64, height: 64, depth: 16, mips: 3, element_bytes: 4, block: 1, samples: 1, swizzle: Swizzle::SW_4KB_S }).unwrap();
            let single = layout(256, 256, 1, 1, 4, 1, Swizzle::SW_64KB_S);
            let mut noise = Noise(22);
            for layout in [&volume, &single] {
                let arena = Arena::new(layout.size as usize);
                arena.write(0, arena.size, &mut noise);
                let mut texture = Texture::new(layout, &arena);
                assert!(texture.plan.is_none(), "{:?}", layout.desc);
                for round in 0..6 {
                    let from = noise.next() as usize % arena.size;
                    arena.write(from, from + 1 + noise.next() as usize % 5000, &mut noise);
                    assert_eq!(texture.pass(once(POINTS[round % 5], || arena.write(from, from + 64, &mut Noise(9)))), Pass::Whole(Why::Untrusted));
                    assert_eq!(texture.held, None);
                    texture.settle("no plan");
                }
            }
        }

        #[test]
        fn a_detile_that_gives_up_is_done_again_whole() {
            let layout = array();
            let arena = Arena::new(layout.size as usize);
            let mut noise = Noise(23);
            let mut texture = begun(&layout, &arena, &mut noise);
            for i in [1, 4] {
                let (from, to) = texture.inside(i);
                arena.write(from, to, &mut noise);
            }
            texture.refuse = true;
            assert_eq!(texture.quiet(), Pass::Whole(Why::Refused));
            texture.assert_whole("a part refused");
            assert_eq!(texture.quiet(), Pass::Unchanged);
        }

        #[test]
        fn what_another_way_did_to_the_buffer_or_the_asking_is_not_built_upon() {
            let layout = array();
            let arena = Arena::new(layout.size as usize);
            let mut noise = Noise(24);
            let mut texture = begun(&layout, &arena, &mut noise);
            let (one, other) = (texture.inside(1), texture.inside(4));
            // Another way detiled the buffer (and left a part of it undone).
            texture.staged[4].fill(0xee);
            texture.bump(2, 1);
            arena.write(one.0, one.1, &mut noise);
            assert_eq!(texture.quiet(), Pass::Whole(Why::Untrusted));
            texture.assert_whole("after another way's detile");
            // Another way moved the asking on, past a write nobody detiled.
            arena.write(other.0, other.1, &mut noise);
            let (now, _) = crate::watch::writes(arena.at(), arena.at() + arena.size, false).unwrap();
            texture.asked = now;
            arena.write(one.0, one.1, &mut noise);
            assert_eq!(texture.quiet(), Pass::Whole(Why::Untrusted));
            texture.assert_whole("after another way's asking");
            // And forgot it.
            texture.asked = 0;
            assert_eq!(texture.quiet(), Pass::Whole(Why::Untrusted));
            arena.write(one.0, one.1, &mut noise);
            assert!(matches!(texture.quiet(), Pass::Partial { done: 1, kept: 5, .. }));
            texture.assert_whole("built upon again");
        }

        #[test]
        fn a_title_thread_that_writes_all_the_while_loses_nothing() {
            use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
            let layout = array();
            let arena = Arena::new(layout.size as usize);
            let mut noise = Noise(25);
            let mut texture = begun(&layout, &arena, &mut noise);
            let stretches: Vec<(usize, usize)> = (0..6).map(|i| texture.stretch(i)).collect();
            let (stop, begin) = (AtomicBool::new(false), std::sync::Barrier::new(2));
            let (mut by_parts, mut passes) = (0, 0);
            std::thread::scope(|scope| {
                scope.spawn(|| {
                    let mut noise = Noise(26);
                    begin.wait();
                    while !stop.load(Relaxed) {
                        // A while at one slice, then at another; now and then across two.
                        let (from, to) = stretches[noise.next() as usize % 6];
                        for _ in 0..1 + noise.next() % 40 {
                            let at = from + noise.next() as usize % (to - from);
                            arena.write(at, at + 1 + noise.next() as usize % 6000, &mut noise);
                            std::thread::yield_now();
                        }
                    }
                });
                begin.wait();
                let started = std::time::Instant::now();
                while by_parts < 200 && started.elapsed().as_secs() < 5 {
                    if matches!(texture.quiet(), Pass::Partial { .. }) {
                        by_parts += 1;
                    }
                    passes += 1;
                }
                stop.store(true, Relaxed);
            });
            // The title is at rest: what the passes left behind is in the journal.
            texture.settle("after a thread's writes");
            assert!(passes > 0);
            println!("{by_parts} of {passes} passes by parts");
        }

        /// A pass with one mip written against one that detiles the whole
        /// texture, journal and reads included, on made-up textures:
        /// `cargo test --release -p victory-gpu --lib measure_a_pass -- --ignored --nocapture`.
        #[test]
        #[ignore = "a measurement, not a check"]
        fn measure_a_pass_with_one_mip_written() {
            let mut noise = Noise(27);
            for (name, layout, written) in [
                ("2048x2048 BC 12 mips, mip 0 written", layout(2048, 2048, 1, 12, 16, 4, Swizzle::SW_64KB_S), 0usize),
                ("2048x2048 BC 12 mips, mip 2 written", layout(2048, 2048, 1, 12, 16, 4, Swizzle::SW_64KB_S), 2),
                ("4096x4096 BC 13 mips (XOR), mip 1 written", layout(4096, 4096, 1, 13, 8, 4, Swizzle::SW_64KB_S_X), 1),
                ("1024x1024 RGBA8 x6 array, slice 3 written", layout(1024, 1024, 6, 1, 4, 1, Swizzle::SW_64KB_S), 3),
            ] {
                let arena = Arena::new(layout.size as usize);
                let mut texture = begun(&layout, &arena, &mut noise);
                texture.noisy = false;
                let (from, _) = texture.inside(written);
                const ROUNDS: u32 = 20;
                let mut time = |texture: &mut Texture, whole: bool, stretches: bool| {
                    texture.stretches = stretches;
                    let mut spent = std::time::Duration::ZERO;
                    for _ in 0..ROUNDS {
                        arena.write(from, from + 64, &mut noise);
                        if whole {
                            texture.held = None;
                        }
                        let started = std::time::Instant::now();
                        let passed = texture.quiet();
                        spent += started.elapsed();
                        assert_eq!(matches!(passed, Pass::Whole(_)), whole, "{passed:?}");
                    }
                    spent.as_secs_f64() * 1e3 / f64::from(ROUNDS)
                };
                let whole = time(&mut texture, true, false);
                let detiled = time(&mut texture, false, false);
                let read = time(&mut texture, false, true);
                texture.settle("measured");
                println!(
                    "{name} ({:.1} MiB): whole {whole:.3} ms; by parts {detiled:.3} ms ({:.0}% less); by parts, their stretches read alone {read:.3} ms ({:.0}% less)",
                    layout.size as f64 / 1048576.0,
                    100.0 - detiled * 100.0 / whole,
                    100.0 - read * 100.0 / whole,
                );
            }
        }
    }
}
