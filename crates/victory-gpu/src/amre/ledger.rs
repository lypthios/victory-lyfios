//! The memory ledger: one record for each host object AMRE is told of, so
//! that what the layer holds can be added up without counting anything
//! twice, and set against what the system says the process uses.
//!
//! It observes. Nothing is allocated, freed or moved because of it, and
//! the layer's own counts (`resource.rs` `HOST_TEXTURES`, `residency.rs`'s
//! placement ledger, `book.rs` in diagnostics builds) stay what they were:
//! this adds what they lack, an identity per object with its generation,
//! what backs it, and its way out (retiring behind a submission).
//!
//! How bytes are counted, so that the sums mean something:
//! - `logical`: the size of the object as its user sees it.
//! - `committed`: memory this object alone commits. A resource placed in a
//!   heap, a reserved resource and an alias commit none of their own: the
//!   heap (or the tile pool, or the object aliased) is the record that
//!   does. Adding `committed` over all records counts every byte once.
//! - Where it lies is what was *asked for* ([`Place`]). Whether the system
//!   keeps it on the card at this moment is not known to the layer, and
//!   the ledger does not pretend it is: the gap shows as the difference
//!   to DXGI's `CurrentUsage` in the telemetry.
//!
//! Keys are the caller's (a serial number, never an address that could be
//! used again while the old record lives); a key registered twice ends the
//! older record and counts a stale release when that one's owner lets go
//! later ([`Ledger::release`] takes the generation).

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// What kind of thing a record is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
// (Laid out for every kind of host object; so far only the host copies of
// title textures are told to the ledger: `docs/AMRE_MEMORY_LEDGER.md`.)
#[allow(dead_code)]
pub(crate) enum Category {
    /// A host copy of a texture the title fills.
    TitleTexture = 0,
    /// A host render target, depth buffer or texture shaders write.
    Target = 1,
    /// The linear copy of a title texture its upload reads.
    TextureStaging = 2,
    /// A host copy of a title buffer.
    BufferMirror = 3,
    /// A heap resources are placed in.
    Heap = 4,
    /// Scratch and upload memory of host lists.
    Scratch = 5,
    Other = 6,
}

pub(crate) const CATEGORIES: usize = 7;

/// Where a record's memory was asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
// (Laid out for every kind of host object; so far only the host copies of
// title textures are told to the ledger: `docs/AMRE_MEMORY_LEDGER.md`.)
#[allow(dead_code)]
pub(crate) enum Place {
    /// The card's own memory (a DEFAULT or card-local custom heap).
    Card,
    /// The card's own memory, mapped for the CPU (GPU_UPLOAD).
    CardMapped,
    /// The PC's memory the card reads (UPLOAD, READBACK, shared custom).
    System,
    /// Not known to the caller.
    Unknown,
}

/// What a record's memory is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
// (Laid out for every kind of host object; so far only the host copies of
// title textures are told to the ledger: `docs/AMRE_MEMORY_LEDGER.md`.)
#[allow(dead_code)]
pub(crate) enum Backing {
    /// Memory of its own.
    Committed,
    /// Placed in the heap of that key: commits nothing itself.
    Placed { heap: u64 },
    /// Reserved address space; its tiles are another record's.
    Reserved,
    /// Another view of that record's memory.
    Alias { of: u64 },
}

/// Whether what a record holds could be made again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
// (Laid out for every kind of host object; so far only the host copies of
// title textures are told to the ledger: `docs/AMRE_MEMORY_LEDGER.md`.)
#[allow(dead_code)]
pub(crate) enum Rebuild {
    /// From title memory, at the cost of an upload (and a detile).
    FromTitle,
    /// Nothing else holds its content (a target the card wrote).
    No,
    Unknown,
}

/// How a record's two sides stand to each other, as last told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Coherence {
    /// Nothing written since both sides agreed.
    Same,
    /// The title's side was written after the host's was last brought up.
    CpuAhead,
    Unknown,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Record {
    /// The record's own number: never given twice in a run.
    pub(crate) id: u64,
    /// How many records this key has had, this one included.
    pub(crate) generation: u32,
    pub(crate) category: Category,
    pub(crate) logical: u64,
    pub(crate) committed: u64,
    pub(crate) place: Place,
    pub(crate) backing: Backing,
    pub(crate) rebuild: Rebuild,
    pub(crate) coherence: Coherence,
    /// Higher: kept longer. 0 where nothing was said.
    pub(crate) priority: u8,
    /// The frame it was made in, last used in, and how often it was used.
    pub(crate) made_frame: u64,
    pub(crate) used_frame: u64,
    pub(crate) uses: u64,
    /// The frame of the title's last write told of (0: none).
    pub(crate) cpu_write_frame: u64,
    /// The newest submission that may use it (0: none told).
    pub(crate) fence: u64,
    /// Let go, waiting for that submission to finish.
    pub(crate) retiring: Option<u64>,
    /// What making it again would cost, as bytes to bring up.
    pub(crate) rebuild_bytes: u64,
}

/// What is asked of a new record.
#[derive(Clone, Copy, Debug)]
pub(crate) struct New {
    pub(crate) category: Category,
    pub(crate) logical: u64,
    pub(crate) committed: u64,
    pub(crate) place: Place,
    pub(crate) backing: Backing,
    pub(crate) rebuild: Rebuild,
    pub(crate) priority: u8,
}

/// The sums.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Totals {
    pub(crate) live: u64,
    pub(crate) logical: u64,
    /// Every committed byte once.
    pub(crate) committed: u64,
    /// Of that, asked for on the card.
    pub(crate) card_committed: u64,
    pub(crate) retiring: u64,
    pub(crate) retiring_bytes: u64,
    pub(crate) aliases: u64,
    /// Records made and ended since the start; releases that named a
    /// generation already ended.
    pub(crate) made: u64,
    pub(crate) released: u64,
    pub(crate) stale: u64,
    pub(crate) by_category: [(u64, u64, u64); CATEGORIES],
}

const SHARDS: usize = 16;

pub(crate) struct Ledger {
    shards: [Mutex<HashMap<(Category, u64), Record>>; SHARDS],
    next_id: AtomicU64,
    made: AtomicU64,
    released: AtomicU64,
    stale: AtomicU64,
}

impl Default for Ledger {
    fn default() -> Self {
        Ledger::new()
    }
}

impl Ledger {
    pub(crate) fn new() -> Ledger {
        Ledger {
            shards: std::array::from_fn(|_| Mutex::new(HashMap::new())),
            next_id: AtomicU64::new(0),
            made: AtomicU64::new(0),
            released: AtomicU64::new(0),
            stale: AtomicU64::new(0),
        }
    }

    fn shard(&self, key: u64) -> std::sync::MutexGuard<'_, HashMap<(Category, u64), Record>> {
        // (Keys are serials and aligned addresses: the low bits alone are poor.)
        let mixed = key.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 60;
        self.shards[mixed as usize % SHARDS].lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A new record for `key`; its generation, to release it with. A
    /// record the key still had is ended first (its owner's release, when
    /// it comes, is counted stale and changes nothing).
    pub(crate) fn register(&self, key: u64, new: New, frame: u64) -> u32 {
        let id = self.next_id.fetch_add(1, Relaxed) + 1;
        self.made.fetch_add(1, Relaxed);
        let mut shard = self.shard(key);
        let generation = match shard.get(&(new.category, key)) {
            Some(old) => {
                self.released.fetch_add(1, Relaxed);
                old.generation.wrapping_add(1)
            }
            None => 1,
        };
        shard.insert(
            (new.category, key),
            Record {
                id,
                generation,
                category: new.category,
                logical: new.logical,
                committed: match new.backing {
                    Backing::Committed => new.committed,
                    // Placed, reserved and aliased objects commit nothing of
                    // their own, whatever the caller put down.
                    Backing::Placed { .. } | Backing::Reserved | Backing::Alias { .. } => 0,
                },
                place: new.place,
                backing: new.backing,
                rebuild: new.rebuild,
                coherence: Coherence::Unknown,
                priority: new.priority,
                made_frame: frame,
                used_frame: frame,
                uses: 0,
                cpu_write_frame: 0,
                fence: 0,
                retiring: None,
                rebuild_bytes: match new.rebuild {
                    Rebuild::FromTitle => new.logical,
                    Rebuild::No | Rebuild::Unknown => 0,
                },
            },
        );
        generation
    }

    fn with(&self, category: Category, key: u64, f: impl FnOnce(&mut Record)) -> bool {
        match self.shard(key).get_mut(&(category, key)) {
            Some(record) => {
                f(record);
                true
            }
            None => false,
        }
    }

    /// The object was used in `frame`, by a submission numbered `fence`
    /// (0: not known).
    pub(crate) fn used(&self, category: Category, key: u64, frame: u64, fence: u64) -> bool {
        self.with(category, key, |r| {
            r.used_frame = r.used_frame.max(frame);
            r.uses += 1;
            r.fence = r.fence.max(fence);
        })
    }

    /// The title wrote its side in `frame`.
    pub(crate) fn cpu_wrote(&self, category: Category, key: u64, frame: u64) -> bool {
        self.with(category, key, |r| {
            r.cpu_write_frame = frame;
            r.coherence = Coherence::CpuAhead;
        })
    }

    /// Both sides were made the same (an upload was recorded).
    pub(crate) fn settled(&self, category: Category, key: u64) -> bool {
        self.with(category, key, |r| r.coherence = Coherence::Same)
    }

    /// The object was let go and waits for submission `until` to finish:
    /// still memory, no longer anyone's.
    pub(crate) fn retire(&self, category: Category, key: u64, generation: u32, until: u64) -> bool {
        let mut known = false;
        self.with(category, key, |r| {
            if r.generation == generation {
                r.retiring = Some(until);
                known = true;
            }
        });
        known
    }

    /// The object is gone. `false` (and a stale release counted) when the
    /// key's record is another generation's, or there is none: the key was
    /// taken again before its old owner let go, and the new record stays.
    pub(crate) fn release(&self, category: Category, key: u64, generation: u32) -> bool {
        let mut shard = self.shard(key);
        match shard.get(&(category, key)) {
            Some(record) if record.generation == generation => {
                shard.remove(&(category, key));
                self.released.fetch_add(1, Relaxed);
                true
            }
            _ => {
                self.stale.fetch_add(1, Relaxed);
                false
            }
        }
    }

    /// Records let go whose submission (up to `finished`) is over and that
    /// are memory still: how many, and their committed bytes. Some lag is
    /// meant (`host.rs` `bury_lag` keeps what was let go two frames
    /// longer); what stays here for long is held by something else.
    pub(crate) fn overdue(&self, finished: u64) -> (u64, u64) {
        let (mut n, mut bytes) = (0, 0);
        for shard in &self.shards {
            for r in shard.lock().unwrap_or_else(|e| e.into_inner()).values() {
                if r.retiring.is_some_and(|until| until <= finished) {
                    n += 1;
                    bytes += r.committed;
                }
            }
        }
        (n, bytes)
    }

    /// The `n` records that commit the most, largest first.
    pub(crate) fn largest(&self, n: usize) -> Vec<Record> {
        let mut all: Vec<Record> = Vec::new();
        for shard in &self.shards {
            all.extend(shard.lock().unwrap_or_else(|e| e.into_inner()).values().copied());
        }
        all.sort_unstable_by_key(|r| std::cmp::Reverse((r.committed, r.id)));
        all.truncate(n);
        all
    }

    /// Records and committed bytes by [`Class`], as of `frame`.
    pub(crate) fn classes(&self, frame: u64) -> [(u64, u64); CLASSES] {
        let mut by = [(0, 0); CLASSES];
        for shard in &self.shards {
            for r in shard.lock().unwrap_or_else(|e| e.into_inner()).values() {
                let c = &mut by[classify(r, frame) as usize];
                c.0 += 1;
                c.1 += r.committed;
            }
        }
        by
    }

    pub(crate) fn get(&self, category: Category, key: u64) -> Option<Record> {
        self.shard(key).get(&(category, key)).copied()
    }

    /// The sums, each shard taken in turn: records made or ended while
    /// they are added may or may not be in them, none is in them twice.
    pub(crate) fn totals(&self) -> Totals {
        let mut t = Totals {
            made: self.made.load(Relaxed),
            released: self.released.load(Relaxed),
            stale: self.stale.load(Relaxed),
            ..Totals::default()
        };
        for shard in &self.shards {
            for r in shard.lock().unwrap_or_else(|e| e.into_inner()).values() {
                t.live += 1;
                t.logical += r.logical;
                t.committed += r.committed;
                if matches!(r.place, Place::Card | Place::CardMapped) {
                    t.card_committed += r.committed;
                }
                if r.retiring.is_some() {
                    t.retiring += 1;
                    t.retiring_bytes += r.committed;
                }
                if matches!(r.backing, Backing::Alias { .. }) {
                    t.aliases += 1;
                }
                let c = &mut t.by_category[r.category as usize];
                c.0 += 1;
                c.1 += r.logical;
                c.2 += r.committed;
            }
        }
        t
    }
}

/// How a record behaves, from what was seen of it and what its kind
/// promises: not from its size, and not from how often it is used alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Class {
    /// Let go, waiting for its submission.
    Leaving = 0,
    /// Made and never used by a list: made ahead of a need that has not come.
    Speculative = 1,
    /// Nothing else holds its content and the card works on it now: must stay.
    Critical = 2,
    /// The card writes it (a target); not in use in the last frames.
    GpuWritten = 3,
    /// The title writes it again and again: both sides are needed.
    CpuWritten = 4,
    /// Written once by the title, read by the card since: a copy that
    /// could be made again from title memory.
    Static = 5,
    /// Not used for a long time.
    Idle = 6,
    /// Used, and nothing more is known.
    Other = 7,
}

pub(crate) const CLASSES: usize = 8;

/// The names of the classes, in their order, for the telemetry's fields.
pub(crate) const CLASS_NAMES: [&str; CLASSES] = ["leaving", "speculative", "critical", "gpu_written", "cpu_written", "static", "idle", "other"];

/// Frames without a use after which a record is idle, and without a write
/// of the title's after which its content counts as settled.
const IDLE_FRAMES: u64 = 600;
const SETTLED_FRAMES: u64 = 64;

pub(crate) fn classify(r: &Record, frame: u64) -> Class {
    let unused = frame.saturating_sub(r.used_frame);
    if r.retiring.is_some() {
        Class::Leaving
    } else if r.rebuild == Rebuild::No || r.category == Category::Target {
        // What only the card holds is never "idle" in the sense of "may go".
        if unused <= 2 { Class::Critical } else { Class::GpuWritten }
    } else if r.uses == 0 {
        Class::Speculative
    } else if unused > IDLE_FRAMES {
        Class::Idle
    } else if r.cpu_write_frame > r.made_frame + 1 && frame.saturating_sub(r.cpu_write_frame) <= SETTLED_FRAMES {
        Class::CpuWritten
    } else if r.rebuild == Rebuild::FromTitle && r.coherence != Coherence::CpuAhead {
        Class::Static
    } else {
        Class::Other
    }
}

/// The run's ledger.
pub(crate) fn global() -> &'static Ledger {
    static LEDGER: std::sync::OnceLock<Ledger> = std::sync::OnceLock::new();
    LEDGER.get_or_init(Ledger::new)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: u64 = 1 << 20;

    fn texture(bytes: u64) -> New {
        New {
            category: Category::TitleTexture,
            logical: bytes,
            committed: bytes,
            place: Place::Card,
            backing: Backing::Committed,
            rebuild: Rebuild::FromTitle,
            priority: 0,
        }
    }

    #[test]
    fn made_and_released_leaves_nothing() {
        let l = Ledger::new();
        let g = l.register(7, texture(4 * MIB), 10);
        let t = l.totals();
        assert_eq!((t.live, t.logical, t.committed, t.card_committed), (1, 4 * MIB, 4 * MIB, 4 * MIB));
        assert_eq!(t.by_category[Category::TitleTexture as usize], (1, 4 * MIB, 4 * MIB));
        assert!(l.release(Category::TitleTexture, 7, g));
        let t = l.totals();
        assert_eq!((t.live, t.committed, t.made, t.released, t.stale), (0, 0, 1, 1, 0));
    }

    #[test]
    fn records_get_ids_that_are_never_given_twice() {
        let l = Ledger::new();
        let g = l.register(1, texture(MIB), 0);
        let first = l.get(Category::TitleTexture, 1).unwrap().id;
        l.release(Category::TitleTexture, 1, g);
        l.register(1, texture(MIB), 0);
        let second = l.get(Category::TitleTexture, 1).unwrap().id;
        assert_ne!(first, second);
    }

    #[test]
    fn a_key_taken_again_before_its_old_owner_lets_go_keeps_the_new_record() {
        // An address the allocator hands out again while the old object's
        // release is still on its way: the late release must not take the
        // new object out of the books.
        let l = Ledger::new();
        let old = l.register(0x1000, texture(MIB), 1);
        let new = l.register(0x1000, texture(3 * MIB), 2);
        assert_eq!((old, new), (1, 2));
        assert!(!l.release(Category::TitleTexture, 0x1000, old));
        let t = l.totals();
        assert_eq!((t.live, t.committed, t.stale), (1, 3 * MIB, 1));
        assert!(l.release(Category::TitleTexture, 0x1000, new));
        assert_eq!(l.totals().live, 0);
        // And a release for a key that has nothing is stale too, not a panic.
        assert!(!l.release(Category::TitleTexture, 0x1000, new));
        assert_eq!(l.totals().stale, 2);
    }

    #[test]
    fn the_same_key_in_two_categories_is_two_objects() {
        let l = Ledger::new();
        l.register(5, texture(MIB), 0);
        l.register(5, New { category: Category::TextureStaging, place: Place::System, ..texture(2 * MIB) }, 0);
        let t = l.totals();
        assert_eq!((t.live, t.committed, t.card_committed), (2, 3 * MIB, MIB));
    }

    #[test]
    fn what_is_placed_in_a_heap_is_counted_once_with_the_heap() {
        let l = Ledger::new();
        l.register(1, New { category: Category::Heap, logical: 64 * MIB, committed: 64 * MIB, place: Place::Card, backing: Backing::Committed, rebuild: Rebuild::No, priority: 0 }, 0);
        for key in 10..14 {
            // The caller's own size is put down as committed by mistake: the ledger does not take it.
            l.register(key, New { backing: Backing::Placed { heap: 1 }, ..texture(8 * MIB) }, 0);
        }
        let t = l.totals();
        assert_eq!(t.live, 5);
        assert_eq!(t.logical, 64 * MIB + 4 * 8 * MIB);
        assert_eq!(t.committed, 64 * MIB, "placed resources were added to their heap's bytes");
    }

    #[test]
    fn aliases_and_reserved_resources_commit_nothing_of_their_own() {
        let l = Ledger::new();
        l.register(1, New { category: Category::Target, rebuild: Rebuild::No, ..texture(32 * MIB) }, 0);
        l.register(2, New { category: Category::Target, backing: Backing::Alias { of: 1 }, rebuild: Rebuild::No, ..texture(32 * MIB) }, 0);
        l.register(3, New { category: Category::Target, backing: Backing::Reserved, rebuild: Rebuild::No, ..texture(128 * MIB) }, 0);
        let t = l.totals();
        assert_eq!((t.live, t.aliases, t.committed), (3, 1, 32 * MIB));
        assert_eq!(t.logical, 192 * MIB);
        // What cannot be made again costs nothing to make again: it is not offered.
        assert_eq!(l.get(Category::Target, 1).unwrap().rebuild_bytes, 0);
    }

    #[test]
    fn retiring_is_still_memory_until_its_submission_has_finished() {
        let l = Ledger::new();
        let a = l.register(1, texture(MIB), 0);
        let b = l.register(2, texture(2 * MIB), 0);
        assert!(l.retire(Category::TitleTexture, 1, a, 40));
        assert!(l.retire(Category::TitleTexture, 2, b, 42));
        let t = l.totals();
        assert_eq!((t.live, t.committed, t.retiring, t.retiring_bytes), (2, 3 * MIB, 2, 3 * MIB));
        // Submission 39 finished: neither is overdue.
        assert_eq!(l.overdue(39), (0, 0));
        // 40: the first only. Overdue is still memory: nothing leaves the books by a fence alone.
        assert_eq!(l.overdue(40), (1, MIB));
        assert_eq!(l.overdue(100), (2, 3 * MIB));
        assert_eq!(l.totals().live, 2);
        // Its owner drops it: gone.
        assert!(l.release(Category::TitleTexture, 1, a));
        let t = l.totals();
        assert_eq!((t.live, t.retiring, t.retiring_bytes), (1, 1, 2 * MIB));
        assert_eq!(l.overdue(100), (1, 2 * MIB));
    }

    #[test]
    fn retiring_an_ended_generation_touches_nothing() {
        let l = Ledger::new();
        let old = l.register(9, texture(MIB), 0);
        let _new = l.register(9, texture(MIB), 0);
        assert!(!l.retire(Category::TitleTexture, 9, old, 5));
        assert_eq!(l.overdue(u64::MAX), (0, 0));
        assert_eq!(l.totals().live, 1);
    }

    #[test]
    fn uses_and_writes_are_kept_with_the_newest_fence() {
        let l = Ledger::new();
        l.register(3, texture(MIB), 100);
        assert!(l.used(Category::TitleTexture, 3, 101, 7));
        assert!(l.used(Category::TitleTexture, 3, 105, 5));
        assert!(l.cpu_wrote(Category::TitleTexture, 3, 106));
        let r = l.get(Category::TitleTexture, 3).unwrap();
        assert_eq!((r.made_frame, r.used_frame, r.uses, r.fence), (100, 105, 2, 7));
        assert_eq!((r.coherence, r.cpu_write_frame), (Coherence::CpuAhead, 106));
        assert!(l.settled(Category::TitleTexture, 3));
        assert_eq!(l.get(Category::TitleTexture, 3).unwrap().coherence, Coherence::Same);
        // An object nobody registered: said so, nothing made up.
        assert!(!l.used(Category::TitleTexture, 4, 1, 1));
        assert!(l.get(Category::TitleTexture, 4).is_none());
    }

    #[test]
    fn records_are_classed_by_what_was_seen_of_them() {
        let l = Ledger::new();
        let class = |key: u64, category: Category, frame: u64| classify(&l.get(category, key).unwrap(), frame);
        // A title texture made in frame 100 and never used: made ahead.
        let g = l.register(1, texture(MIB), 100);
        assert_eq!(class(1, Category::TitleTexture, 130), Class::Speculative);
        // Used and uploaded once: a copy of title memory.
        l.cpu_wrote(Category::TitleTexture, 1, 100);
        l.used(Category::TitleTexture, 1, 101, 5);
        l.settled(Category::TitleTexture, 1);
        assert_eq!(class(1, Category::TitleTexture, 140), Class::Static);
        // The title writes it again, later: both sides are live.
        l.cpu_wrote(Category::TitleTexture, 1, 150);
        l.used(Category::TitleTexture, 1, 151, 9);
        assert_eq!(class(1, Category::TitleTexture, 152), Class::CpuWritten);
        // Long after the last write and the last upload: settled again.
        l.settled(Category::TitleTexture, 1);
        l.used(Category::TitleTexture, 1, 400, 20);
        assert_eq!(class(1, Category::TitleTexture, 401), Class::Static);
        // Not used for a long time; and let go.
        assert_eq!(class(1, Category::TitleTexture, 400 + IDLE_FRAMES + 1), Class::Idle);
        l.retire(Category::TitleTexture, 1, g, 30);
        assert_eq!(class(1, Category::TitleTexture, 402), Class::Leaving);
        // A target is the card's alone: critical while in use, never idle, never speculative.
        l.register(2, New { category: Category::Target, rebuild: Rebuild::No, ..texture(MIB) }, 100);
        assert_eq!(class(2, Category::Target, 101), Class::Critical);
        assert_eq!(class(2, Category::Target, 100 + 10 * IDLE_FRAMES), Class::GpuWritten);
        let by = l.classes(402);
        assert_eq!(by[Class::Leaving as usize], (1, MIB));
        assert_eq!(by[Class::GpuWritten as usize], (1, MIB));
        assert_eq!(CLASS_NAMES.len(), CLASSES);
    }

    #[test]
    fn the_largest_come_first() {
        let l = Ledger::new();
        for (key, mib) in [(1u64, 4u64), (2, 64), (3, 16), (4, 1)] {
            l.register(key, texture(mib * MIB), 0);
        }
        let top: Vec<u64> = l.largest(2).iter().map(|r| r.committed / MIB).collect();
        assert_eq!(top, vec![64, 16]);
        assert_eq!(l.largest(10).len(), 4);
    }

    #[test]
    fn many_threads_leave_the_books_balanced() {
        let l = std::sync::Arc::new(Ledger::new());
        let threads: Vec<_> = (0..8u64)
            .map(|t| {
                let l = l.clone();
                std::thread::spawn(move || {
                    for i in 0..2000u64 {
                        // Half the keys are shared between two threads.
                        let key = if i % 2 == 0 { t * 1_000_000 + i } else { (t / 2) * 1_000_000 + 500_000 + i };
                        let g = l.register(key, texture(MIB), i);
                        l.used(Category::TitleTexture, key, i, i);
                        let _ = l.totals().live;
                        if i % 3 == 0 {
                            l.retire(Category::TitleTexture, key, g, i);
                        } else {
                            l.release(Category::TitleTexture, key, g);
                        }
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        let t = l.totals();
        // Whatever the interleaving: every record made was ended or is
        // alive, and what is left is whole records (those let go and not
        // dropped among them).
        assert!(t.retiring <= t.live);
        assert_eq!(l.overdue(u64::MAX).0, t.retiring);
        assert_eq!(t.made, 16_000);
        assert_eq!(t.made, t.released + t.live);
        assert_eq!(t.committed, t.live * MIB);
    }
}
