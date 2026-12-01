//! The order of the texture pass as a policy AMRE has a say in (local, not
//! upstream): which classes of due slots a pass takes first, how many
//! looks that only may pay off it takes at all, and whether its time
//! ceiling and its catching up are held back.
//!
//! Why this exists. `VICTORY_TEXTURE_FAST_QUEUE=1` (henriazz10's pull
//! request 4756 to VIctory-NVIDIA, here since 9783778d) serves textures
//! that have no copy on the card before the second looks at those that
//! have one, and with it holds the pass's catching up back only by
//! `residency::critical_commit`: a memory rule of its own, blind to the
//! PC's memory being merely short, and beside AMRE's ([`super::budget`]),
//! which knows of the same memory in five states. Two rules for one memory
//! that do not know of each other is what `amre.rs` says this engine is
//! not; so with both on, the queue asks here.
//!
//! What the queue can tell apart (`descriptor/host.rs` `Due`), and so what
//! this models, no more:
//! - [`Class::Hot`]: no whole copy on the card, and a shader sampled the
//!   slot in the last 60 frames. A draw needs it: mandatory.
//! - [`Class::Retry`]: looked at before and not uploaded whole (its memory
//!   not mapped then, mapped in part, or come back after being given up).
//!   Mandatory.
//! - [`Class::Fresh`]: written since the last look, by a descriptor write
//!   or by the runtime telling that the texture's memory was mapped,
//!   unmapped or written. Never uploaded, or content the title wrote over
//!   what the card has: the queue does not know which, and both are
//!   mandatory.
//! - [`Class::Recheck`]: uploaded whole, and looked at again a few times
//!   for a title that fills a texture's memory after it wrote the view
//!   (a 48 KiB fingerprint). Nearly all of them find nothing: speculative.
//!   Of them, those [`AGED_AFTER`] frames past the frame they were due
//!   are *aged*.
//!
//! What it cannot tell apart, said plainly: a texture present at a lower
//! detail (a partly mapped one is a `Retry` like one not mapped at all,
//! once the due slots are taken), a first upload from a refresh of written
//! content (both `Fresh`), and how many passes passed a slot over: the
//! queue keeps the frame a slot is due from, not a count of deferrals, so
//! age is frames past due.
//!
//! The rules ([`plan`], [`cap_held`]):
//! - Switch off: [`Plan::AS_BEFORE`] and the cap by `residency::pressured`,
//!   whatever AMRE says. Nothing here is consulted for the order.
//! - Switch on, AMRE's budget module not acting (off, observing, or
//!   `VICTORY_AMRE_BUDGET` unset), or a bake's pass: [`Plan::FIRST_UPLOADS`]
//!   and the cap by `critical_commit`, the community change as merged.
//! - Both on: aged re-checks first, a small reserved share of the pass
//!   ([`Plan::promoted`]); then hot, retries, fresh; then the other
//!   re-checks up to [`Plan::speculative`]. The reserve is what bounds the
//!   wait of a re-check under an endless stream of first uploads: the
//!   community order leaves them behind a backlog for as long as it lasts,
//!   and a texture whose memory the title filled late then shows what was
//!   there at the first look for all of it. It is at the head and not
//!   behind the hot slots because the pass stops at a time ceiling: a
//!   place behind an unbounded class is no bound. It costs little there (a
//!   look reads 48 KiB), is 1/64 of the pass (1/16 once the oldest has
//!   waited twice [`AGED_AFTER`]), and is one slot at CRITICAL.
//! - Memory short sheds speculative looks only: half a pass's worth when
//!   ELEVATED, an eighth at HIGH, none but the aged one at CRITICAL. No
//!   state takes a hot, retried or fresh slot out of the order.
//! - A burst of loading with first uploads waiting halves the speculative
//!   share, and leaves the cap as the switch has it (`critical_commit`)
//!   until AMRE calls the memory short (HIGH); outside a burst the cap
//!   also follows `residency::pressured`, the signal the switch ignored.
//!
//! The numbers ([`numbers`]) are counted only while AMRE observes or acts.

use std::sync::atomic::{AtomicU64, Ordering};

use super::budget::State;

/// A class of due slots (the module's documentation says which is which).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Class {
    Hot,
    Retry,
    Fresh,
    Recheck,
    /// Re-checks past [`Plan::aged_after`], in the reserved share.
    Aged,
    /// Retries and re-checks as one class, newest write first: the order
    /// before the switch, which did not tell them apart.
    Looked,
}

/// Frames past its due frame from which a re-check is aged: two seconds
/// at 60 frames a second, about half of the longest a slot with nothing
/// to upload waits between looks anyway (`draw.rs` `most`, four seconds).
pub(crate) const AGED_AFTER: u32 = 120;

/// What a pass does with the slots due.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Plan {
    /// The classes in the order they are served.
    pub(crate) order: &'static [Class],
    /// Places at the head of the pass for aged re-checks, oldest first.
    pub(crate) promoted: usize,
    /// Frames past due from which a re-check is aged.
    pub(crate) aged_after: u32,
    /// The most re-checks served behind the first uploads.
    pub(crate) speculative: usize,
}

impl Plan {
    /// The order before 9783778d.
    pub(crate) const AS_BEFORE: Plan = Plan {
        order: &[Class::Hot, Class::Looked, Class::Fresh],
        promoted: 0,
        aged_after: u32::MAX,
        speculative: usize::MAX,
    };

    /// The community order (`VICTORY_TEXTURE_FAST_QUEUE=1` alone).
    pub(crate) const FIRST_UPLOADS: Plan = Plan {
        order: &[Class::Hot, Class::Retry, Class::Fresh, Class::Recheck],
        promoted: 0,
        aged_after: u32::MAX,
        speculative: usize::MAX,
    };

    /// Whether re-checks are a class of their own, behind the first uploads.
    pub(crate) fn splits(&self) -> bool {
        self.order.contains(&Class::Recheck)
    }
}

/// What is due, by what the plan depends on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Depth {
    /// Slots without a whole copy on the card (hot, retried, fresh).
    pub(crate) first: usize,
    /// Re-checks [`AGED_AFTER`] frames or more past due.
    pub(crate) aged: usize,
    /// Frames past due of the oldest re-check.
    pub(crate) oldest: u32,
}

/// The plan of a pass of at most `max` slots. `fast_queue`: the switch;
/// `amre`: the state and whether a burst of loading is under way, `None`
/// when AMRE's budget module does not act. Pure.
pub(crate) fn plan(fast_queue: bool, amre: Option<(State, bool)>, max: usize, depth: Depth) -> Plan {
    if !fast_queue {
        return Plan::AS_BEFORE;
    }
    let Some((state, burst)) = amre else {
        return Plan::FIRST_UPLOADS;
    };
    // The reserve: never more than half a pass (a pass of one slot has
    // none: its one place is a first upload's), and none without need.
    let share = match state {
        State::Critical => 1,
        _ if depth.oldest >= AGED_AFTER.saturating_mul(2) => (max / 16).max(1),
        _ => (max / 64).max(1),
    };
    let promoted = depth.aged.min(share).min(max / 2);
    // Behind the first uploads; a burst with first uploads waiting leaves
    // them more of the pass's time.
    let favoured = burst && depth.first > 0;
    let speculative = match state {
        State::Normal | State::Recovery if favoured => max / 2,
        State::Normal | State::Recovery => usize::MAX,
        State::Elevated if favoured => max / 4,
        State::Elevated => max / 2,
        State::High => max / 8,
        State::Critical => 0,
    };
    Plan {
        order: &[Class::Aged, Class::Hot, Class::Retry, Class::Fresh, Class::Recheck],
        promoted,
        aged_after: AGED_AFTER,
        speculative,
    }
}

/// Whether the pass's time ceiling and its catching up (three times the
/// bytes and the time while a backlog drains) are held back. `pressured`:
/// `residency::pressured`; `critical`: `residency::critical_commit`. Pure.
pub(crate) fn cap_held(fast_queue: bool, amre: Option<(State, bool)>, pressured: bool, critical: bool) -> bool {
    if !fast_queue {
        return pressured;
    }
    match amre {
        None => critical,
        Some((state, burst)) => critical || state >= State::High || (!burst && pressured),
    }
}

/// AMRE's state and whether a burst is under way, when its budget module
/// acts (adaptive mode and `VICTORY_AMRE_BUDGET=1`); `None` otherwise.
pub(crate) fn acting() -> Option<(State, bool)> {
    super::modules().budget.then(|| (super::budget::current(), super::budget::burst()))
}

/// [`plan`] for the pass at hand. `depth` is asked only when the plan
/// depends on it. A bake's pass keeps the community order: it is a pass a
/// draw waits for, with its own budget, and sheds nothing.
pub(crate) fn pass_plan(max: usize, depth: impl FnOnce() -> Depth) -> Plan {
    if !crate::descriptor::host::texture_fast_queue_on() {
        return Plan::AS_BEFORE;
    }
    match acting() {
        Some(amre) if !crate::texture::BAKING.get() => plan(true, Some(amre), max, depth()),
        _ => Plan::FIRST_UPLOADS,
    }
}

/// [`cap_held`] for the pass at hand (`draw.rs`). `critical_commit` is
/// asked only with the switch on, as in the change as merged.
pub(crate) fn pass_cap_held(pressured: bool) -> bool {
    let fast_queue = crate::descriptor::host::texture_fast_queue_on();
    cap_held(fast_queue, acting(), pressured, fast_queue && crate::residency::critical_commit())
}

/// The classes the numbers are kept by.
pub(crate) const HOT: usize = 0;
pub(crate) const RETRY: usize = 1;
pub(crate) const FRESH: usize = 2;
pub(crate) const RECHECK: usize = 3;

/// What one ordering of the due slots did, by [`HOT`], [`RETRY`],
/// [`FRESH`], [`RECHECK`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Tally {
    /// Due, by class.
    pub(crate) depth: [u64; 4],
    /// Placed in the pass's order, by class (promoted ones are re-checks).
    pub(crate) served: [u64; 4],
    /// Of the re-checks served, those in the reserved share.
    pub(crate) promoted: u64,
    /// Frames past due of the oldest re-check, and how many are aged
    /// (filled only when the due slots were measured: [`Depth`]).
    pub(crate) oldest: u64,
    pub(crate) aged: u64,
}

/// The queue's numbers for telemetry.
// (Nothing reads them yet: the panel and the JSONL file are to.)
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Numbers {
    /// Orderings counted.
    pub(crate) passes: u64,
    /// Slots due at the last one, by [`HOT`], [`RETRY`], [`FRESH`], [`RECHECK`].
    pub(crate) depth: [u64; 4],
    /// Of the re-checks due at the last one, those aged.
    pub(crate) aged: u64,
    /// Frames past due of the oldest re-check at the last one. (Frames,
    /// not passes: the queue keeps no count of deferrals.)
    pub(crate) oldest: u64,
    /// Slots placed in a pass's order since the start, by class. The pass
    /// may stop short of the order's end at its time or byte ceiling.
    pub(crate) served: [u64; 4],
    /// Re-checks due and left out of a pass's order, since the start.
    pub(crate) deferred: u64,
    /// Re-checks served in the reserved share (by ageing), since the start.
    pub(crate) promoted: u64,
}

/// The counters behind [`numbers`].
pub(crate) struct Counters {
    passes: AtomicU64,
    depth: [AtomicU64; 4],
    aged: AtomicU64,
    oldest: AtomicU64,
    served: [AtomicU64; 4],
    deferred: AtomicU64,
    promoted: AtomicU64,
}

impl Counters {
    pub(crate) const fn new() -> Counters {
        Counters {
            passes: AtomicU64::new(0),
            depth: [const { AtomicU64::new(0) }; 4],
            aged: AtomicU64::new(0),
            oldest: AtomicU64::new(0),
            served: [const { AtomicU64::new(0) }; 4],
            deferred: AtomicU64::new(0),
            promoted: AtomicU64::new(0),
        }
    }

    pub(crate) fn note(&self, tally: &Tally) {
        self.passes.fetch_add(1, Ordering::Relaxed);
        for class in 0..4 {
            self.depth[class].store(tally.depth[class], Ordering::Relaxed);
            self.served[class].fetch_add(tally.served[class], Ordering::Relaxed);
        }
        self.aged.store(tally.aged, Ordering::Relaxed);
        self.oldest.store(tally.oldest, Ordering::Relaxed);
        self.deferred.fetch_add(tally.depth[RECHECK].saturating_sub(tally.served[RECHECK]), Ordering::Relaxed);
        self.promoted.fetch_add(tally.promoted, Ordering::Relaxed);
    }

    pub(crate) fn read(&self) -> Numbers {
        Numbers {
            passes: self.passes.load(Ordering::Relaxed),
            depth: self.depth.each_ref().map(|n| n.load(Ordering::Relaxed)),
            aged: self.aged.load(Ordering::Relaxed),
            oldest: self.oldest.load(Ordering::Relaxed),
            served: self.served.each_ref().map(|n| n.load(Ordering::Relaxed)),
            deferred: self.deferred.load(Ordering::Relaxed),
            promoted: self.promoted.load(Ordering::Relaxed),
        }
    }
}

static COUNTERS: Counters = Counters::new();

/// Whether the orderings are counted: only while AMRE runs at all.
pub(crate) fn counting() -> bool {
    super::observing()
}

/// One ordering of the due slots (`descriptor/host.rs` `Due::ordered`).
pub(crate) fn note(tally: &Tally) {
    COUNTERS.note(tally);
}

/// The queue's numbers. All zero while AMRE is off.
#[allow(dead_code)]
pub(crate) fn numbers() -> Numbers {
    COUNTERS.read()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::descriptor::host::order_for_tests;

    const STATES: [State; 5] = [State::Normal, State::Recovery, State::Elevated, State::High, State::Critical];
    const MAX: usize = 4096;

    /// A queue of the three kinds the due slots come in, by slot.
    #[derive(Default)]
    struct Model {
        /// (slot, write, the frame it is due from).
        rechecks: Vec<(u32, u64, u64)>,
        retries: Vec<(u32, u64)>,
        fresh: Vec<(u32, u64)>,
        writes: u64,
        slots: u32,
    }

    /// Which of the plans a model pass runs with.
    #[derive(Clone, Copy)]
    enum Rule {
        Before,
        Community,
        Coordinated(State, bool),
    }

    impl Model {
        fn write(&mut self) -> u64 {
            self.writes += 1;
            self.writes
        }

        fn slot(&mut self) -> u32 {
            self.slots += 1;
            self.slots
        }

        fn add_fresh(&mut self, n: usize) {
            for _ in 0..n {
                let entry = (self.slot(), self.write());
                self.fresh.push(entry);
            }
        }

        fn add_retries(&mut self, n: usize) {
            for _ in 0..n {
                let entry = (self.slot(), self.write());
                self.retries.push(entry);
            }
        }

        fn add_rechecks(&mut self, n: usize, due: u64) {
            for _ in 0..n {
                let entry = (self.slot(), self.write(), due);
                self.rechecks.push(entry);
            }
        }

        /// The order of a pass at `frame`: each slot with whether it is a
        /// re-check, and the tally.
        fn order(&self, frame: u64, max: usize, rule: Rule, hot: impl FnMut(u32) -> bool) -> (Vec<(u32, u64)>, Vec<bool>, Tally) {
            let rechecks: Vec<(u32, u64, u32)> = self
                .rechecks
                .iter()
                .filter(|r| r.2 <= frame)
                .map(|&(slot, write, due)| (slot, write, (frame - due).min(u64::from(u32::MAX)) as u32))
                .collect();
            order_for_tests(&rechecks, &self.retries, &self.fresh, max, hot, |depth| match rule {
                Rule::Before => plan(false, None, max, depth),
                Rule::Community => plan(true, None, max, depth),
                Rule::Coordinated(state, burst) => plan(true, Some((state, burst)), max, depth),
            })
        }

        /// A pass that gets through the first `reach` of its order: those
        /// leave the queue. What it served, as [`Model::order`] gives it.
        fn pass(&mut self, frame: u64, max: usize, reach: usize, rule: Rule) -> (Vec<(u32, u64)>, Vec<bool>, Tally) {
            let (mut order, mut speculative, tally) = self.order(frame, max, rule, |_| false);
            order.truncate(reach);
            speculative.truncate(reach);
            let served: std::collections::HashSet<u32> = order.iter().map(|e| e.0).collect();
            self.rechecks.retain(|e| !served.contains(&e.0));
            self.retries.retain(|e| !served.contains(&e.0));
            self.fresh.retain(|e| !served.contains(&e.0));
            (order, speculative, tally)
        }
    }

    #[test]
    fn switch_off_is_the_order_and_the_cap_as_before_whatever_amre_says() {
        let depth = Depth { first: 5000, aged: 4000, oldest: 100_000 };
        for max in [0, 1, 2, 64, MAX, 1 << 16] {
            assert_eq!(plan(false, None, max, depth), Plan::AS_BEFORE);
            for state in STATES {
                for burst in [false, true] {
                    assert_eq!(plan(false, Some((state, burst)), max, depth), Plan::AS_BEFORE);
                    for pressured in [false, true] {
                        for critical in [false, true] {
                            assert_eq!(cap_held(false, Some((state, burst)), pressured, critical), pressured);
                            assert_eq!(cap_held(false, None, pressured, critical), pressured);
                        }
                    }
                }
            }
        }
        assert!(!Plan::AS_BEFORE.splits());
    }

    #[test]
    fn switch_alone_is_the_community_order_and_its_cap() {
        let depth = Depth { first: 5000, aged: 4000, oldest: 100_000 };
        assert_eq!(plan(true, None, MAX, depth), Plan::FIRST_UPLOADS);
        for pressured in [false, true] {
            for critical in [false, true] {
                assert_eq!(cap_held(true, None, pressured, critical), critical);
            }
        }
        assert!(Plan::FIRST_UPLOADS.splits());
        assert_eq!(Plan::FIRST_UPLOADS.promoted, 0);
    }

    /// The orders of the two plans that are not this module's, against
    /// plain full sorts written here.
    #[test]
    fn as_before_and_community_orders_match_plain_references() {
        let mut model = Model::default();
        // Interleaved, so that write numbers do not sort the classes.
        for round in 0..300u64 {
            model.add_rechecks(3, round);
            model.add_fresh(2);
            model.add_retries(1);
        }
        let newest_first = |mut v: Vec<(u32, u64)>| {
            v.sort_unstable_by_key(|e| std::cmp::Reverse(e.1));
            v
        };
        let ends_inwards = |v: &[(u32, u64)], room: usize| {
            let mut out = Vec::new();
            let (mut new, mut old) = (0, v.len());
            while new < old && out.len() < room {
                out.push(v[new]);
                new += 1;
                if new < old && out.len() < room {
                    old -= 1;
                    out.push(v[old]);
                }
            }
            out
        };
        let rechecks: Vec<(u32, u64)> = model.rechecks.iter().map(|e| (e.0, e.1)).collect();
        for max in [1, 7, 500, 1000, 1700, 5000] {
            let looked = newest_first(rechecks.iter().chain(&model.retries).copied().collect());
            let fresh = newest_first(model.fresh.clone());
            let mut before: Vec<(u32, u64)> = looked.into_iter().take(max).collect();
            let room = max - before.len();
            before.extend(ends_inwards(&fresh, room));
            assert_eq!(model.order(1000, max, Rule::Before, |_| false).0, before, "as before, max {max}");

            let mut community: Vec<(u32, u64)> = newest_first(model.retries.clone()).into_iter().take(max).collect();
            let room = max - community.len();
            community.extend(ends_inwards(&fresh, room));
            let room = max - community.len();
            community.extend(newest_first(rechecks.clone()).into_iter().take(room));
            assert_eq!(model.order(1000, max, Rule::Community, |_| false).0, community, "community, max {max}");
        }
    }

    #[test]
    fn first_uploads_come_before_rechecks_that_are_not_aged() {
        let mut model = Model::default();
        model.add_rechecks(50, 10);
        model.add_retries(20);
        model.add_fresh(30);
        let hot = |slot: u32| slot.is_multiple_of(10) && slot > 50;
        // At frame 20 no re-check is aged.
        let (order, speculative, tally) = model.order(20, MAX, Rule::Coordinated(State::Normal, false), hot);
        assert_eq!(order.len(), 100);
        assert!(speculative[..50].iter().all(|s| !s), "a re-check ahead of a first upload");
        assert!(speculative[50..].iter().all(|s| *s));
        // The hot ones lead.
        assert!(order[..5].iter().all(|e| hot(e.0)));
        assert_eq!(tally.depth, [5, 18, 27, 50]);
        assert_eq!(tally.served, [5, 18, 27, 50]);
        assert_eq!(tally.promoted, 0);
    }

    /// The ageing rule's bound. 2,000 re-checks fall due at once while 150
    /// first uploads arrive every pass, 80 of them sampled, and the pass
    /// gets through 100 slots: the backlog of first uploads only grows.
    /// The community order serves no re-check at all; the policy serves
    /// every one within `AGED_AFTER` frames and the passes the reserve
    /// needs for them.
    #[test]
    fn rechecks_wait_a_bounded_number_of_passes_under_an_endless_stream_of_first_uploads() {
        const RECHECKS: usize = 2000;
        const REACH: usize = 100;
        // What is left, and the frame the last one was served in.
        let run = |rule: Rule, frames: u64, rechecks: usize| -> (usize, u64) {
            let mut model = Model::default();
            model.add_rechecks(rechecks, 0);
            let mut last = 0;
            for frame in 0..frames {
                let first = model.slots;
                model.add_fresh(150);
                let (mut order, _, _) = model.order(frame, MAX, rule, |slot| slot > first && slot <= first + 80);
                order.truncate(REACH);
                let served: std::collections::HashSet<u32> = order.iter().map(|e| e.0).collect();
                let before = model.rechecks.len();
                model.rechecks.retain(|e| !served.contains(&e.0));
                model.fresh.retain(|e| !served.contains(&e.0));
                if model.rechecks.len() != before {
                    last = frame;
                }
            }
            assert!(model.fresh.len() as u64 >= frames * 50, "the stream let up");
            (model.rechecks.len(), last)
        };
        // The reserve is 64 of 4096 a pass, 256 once the oldest is twice
        // aged; the pass reaches 100. So from frame 120 on at least 64 a
        // pass: all gone within 120 + ceil(2000 / 64) = 152 frames.
        let bound = u64::from(AGED_AFTER) + (RECHECKS as u64).div_ceil(64);
        for rule in [
            Rule::Coordinated(State::Normal, false),
            Rule::Coordinated(State::Elevated, true),
            Rule::Coordinated(State::High, false),
        ] {
            let (left, last) = run(rule, 200, RECHECKS);
            assert_eq!(left, 0, "re-checks left after 200 frames");
            assert!(last <= bound, "the last re-check was served at frame {last}, bound {bound}");
        }
        // At CRITICAL one a pass: still bounded, by the depth.
        let (left, last) = run(Rule::Coordinated(State::Critical, false), 400, 200);
        assert_eq!(left, 0);
        assert!(last <= u64::from(AGED_AFTER) + 200);
        // What the bound is for: the community order starves them.
        assert_eq!(run(Rule::Community, 200, RECHECKS).0, RECHECKS);
    }

    /// NORMAL, HIGH, CRITICAL and NORMAL again over one stream: every hot,
    /// retried and fresh slot due is in every pass's order, in the same
    /// places relative to each other, and only re-checks are left out.
    #[test]
    fn pressure_changing_mid_stream_sheds_rechecks_and_never_first_uploads() {
        let mut model = Model::default();
        let mut served_by_state = Vec::new();
        let states = [State::Normal, State::High, State::Critical, State::Normal];
        for (step, state) in states.into_iter().enumerate() {
            for tick in 0..20u64 {
                let frame = step as u64 * 20 + tick;
                model.add_fresh(120);
                model.add_retries(30);
                model.add_rechecks(1500, frame);
                let mandatory = model.fresh.len() + model.retries.len();
                assert!(mandatory <= MAX);
                let (calm, _, _) = model.order(frame, MAX, Rule::Community, |slot| slot.is_multiple_of(7));
                let (order, speculative, tally) = model.order(frame, MAX, Rule::Coordinated(state, false), |slot| slot.is_multiple_of(7));
                let first: Vec<(u32, u64)> =
                    order.iter().zip(&speculative).filter(|(_, s)| !**s).map(|(e, _)| *e).collect();
                assert_eq!(first.len(), mandatory, "{state:?}: a first upload left out at frame {frame}");
                assert_eq!(first[..], calm[..mandatory], "{state:?}: first uploads in another order");
                assert_eq!(tally.served[HOT] + tally.served[RETRY] + tally.served[FRESH], mandatory as u64);
                let looks = speculative.iter().filter(|s| **s).count();
                let quota = match state {
                    State::High => MAX / 8,
                    State::Critical => 1,
                    _ => MAX,
                };
                assert!(looks <= quota + MAX / 16, "{state:?}: {looks} re-checks in a pass");
                if tick == 19 {
                    served_by_state.push(looks);
                }
                // The pass gets through all of it.
                model.pass(frame, MAX, MAX, Rule::Coordinated(state, false));
                assert!(model.fresh.is_empty() && model.retries.is_empty());
            }
        }
        // NORMAL serves what the pass has room for, HIGH an eighth of a
        // pass and the reserve, CRITICAL the one aged slot at most, and
        // NORMAL again takes the backlog up.
        assert!(served_by_state[0] >= 1500, "{served_by_state:?}");
        assert!(served_by_state[1] <= MAX / 8 + MAX / 16, "{served_by_state:?}");
        assert!(served_by_state[2] <= 1, "{served_by_state:?}");
        assert!(served_by_state[3] > served_by_state[1], "{served_by_state:?}");
        assert!(!model.rechecks.is_empty(), "nothing was shed");
        // And nothing shed is lost: with the pressure gone the queue drains.
        for frame in 80..200 {
            model.pass(frame, MAX, MAX, Rule::Coordinated(State::Normal, false));
        }
        assert!(model.rechecks.is_empty());
    }

    #[test]
    fn a_burst_of_loading_favours_first_uploads_and_keeps_the_cap_until_memory_is_short() {
        let waiting = Depth { first: 3000, aged: 0, oldest: 0 };
        let idle = Depth { first: 0, ..waiting };
        // Fewer speculative looks in a burst, when first uploads wait.
        for state in [State::Normal, State::Recovery, State::Elevated] {
            let calm = plan(true, Some((state, false)), MAX, waiting).speculative;
            let burst = plan(true, Some((state, true)), MAX, waiting).speculative;
            assert!(burst < calm, "{state:?}");
            assert!(burst > 0, "{state:?}");
            // With nothing to favour the burst changes nothing.
            assert_eq!(plan(true, Some((state, true)), MAX, idle), plan(true, Some((state, false)), MAX, idle));
        }
        // The first uploads themselves are all there, ahead of the looks.
        let mut model = Model::default();
        model.add_rechecks(3000, 0);
        model.add_fresh(3000);
        let (order, speculative, _) = model.order(1, MAX, Rule::Coordinated(State::Normal, true), |_| false);
        assert!(speculative[..3000].iter().all(|s| !s));
        assert_eq!(order.len(), 3000 + (MAX - 3000).min(MAX / 2));
        // The cap in a burst is the switch's (critical commit alone) until
        // AMRE calls the memory short; outside a burst it also follows the
        // PC's memory being short, which the switch alone ignored.
        for state in [State::Normal, State::Recovery, State::Elevated] {
            assert!(!cap_held(true, Some((state, true)), true, false), "{state:?}");
            assert!(cap_held(true, Some((state, true)), true, true), "{state:?}");
            assert!(cap_held(true, Some((state, false)), true, false), "{state:?}");
            assert!(!cap_held(true, Some((state, false)), false, false), "{state:?}");
        }
        for state in [State::High, State::Critical] {
            for burst in [false, true] {
                assert!(cap_held(true, Some((state, burst)), false, false), "{state:?}");
            }
        }
    }

    /// A slot the title writes every frame is one entry with a new write
    /// number each time: it takes one place of a pass, and the backlog
    /// behind it drains at the rate it would without it.
    #[test]
    fn a_slot_written_every_pass_takes_one_place_and_the_rest_drains() {
        const REACH: usize = 64;
        let mut model = Model::default();
        model.add_fresh(1280);
        let busy = model.slot();
        let mut frames = 0;
        while !model.fresh.is_empty() {
            // Written again: the entry it had is replaced.
            model.fresh.retain(|e| e.0 != busy);
            let write = model.write();
            model.fresh.push((busy, write));
            let (order, _, _) = model.pass(frames, MAX, REACH, Rule::Coordinated(State::Normal, false));
            assert_eq!(order.iter().filter(|e| e.0 == busy).count(), 1);
            frames += 1;
            assert!(frames < 100, "the backlog did not drain");
        }
        // 1280 others at 63 a pass.
        assert_eq!(frames, 1280u64.div_ceil(REACH as u64 - 1));
        // A hot one that stays hot does no more.
        let mut model = Model::default();
        model.add_fresh(500);
        let (order, _, tally) = model.order(0, MAX, Rule::Coordinated(State::High, false), |slot| slot == 1);
        assert_eq!(order[0].0, 1);
        assert_eq!(order.iter().filter(|e| e.0 == 1).count(), 1);
        assert_eq!(tally.served[HOT], 1);
    }

    /// CRITICAL: the cap is held, no look that is not aged is taken, one
    /// aged one is, and what a draw needs is all still there.
    #[test]
    fn critical_memory_holds_the_cap_and_leaves_one_aged_look_a_pass() {
        let mut model = Model::default();
        model.add_rechecks(5000, 0);
        model.add_rechecks(5000, 290);
        model.add_retries(700);
        model.add_fresh(2000);
        let (order, speculative, tally) = model.order(300, MAX, Rule::Coordinated(State::Critical, true), |slot| slot.is_multiple_of(3));
        assert_eq!(order.len(), 2701);
        assert!(speculative[0], "the aged look is not at the head");
        assert!(speculative[1..].iter().all(|s| !s));
        assert_eq!(tally.promoted, 1);
        assert_eq!(tally.served[RECHECK], 1);
        assert_eq!(tally.depth[RECHECK], 10_000);
        assert_eq!(tally.aged, 5000);
        assert_eq!(tally.oldest, 300);
        assert!(cap_held(true, Some((State::Critical, true)), false, false));
        // A pass of one slot is a first upload's.
        let (order, speculative, _) = model.order(300, 1, Rule::Coordinated(State::Critical, false), |_| false);
        assert_eq!((order.len(), speculative[0]), (1, false));
        // And the plan never reserves more than half of any pass.
        let depth = Depth { first: 10, aged: 100_000, oldest: u32::MAX };
        for state in STATES {
            for max in 0..200 {
                let plan = plan(true, Some((state, false)), max, depth);
                assert!(plan.promoted <= max / 2, "{state:?} max {max}");
            }
        }
    }

    /// The reserve follows what is aged: none without, more when the
    /// oldest has waited twice the age.
    #[test]
    fn the_reserved_share_follows_the_depth_and_the_age() {
        let at = |aged, oldest| plan(true, Some((State::Normal, false)), MAX, Depth { first: 100, aged, oldest });
        assert_eq!(at(0, 119).promoted, 0);
        assert_eq!(at(10, 120).promoted, 10);
        assert_eq!(at(9000, 120).promoted, 64);
        assert_eq!(at(9000, 240).promoted, 256);
        assert_eq!(plan(true, Some((State::Critical, false)), MAX, Depth { first: 0, aged: 9, oldest: 900 }).promoted, 1);
    }

    #[test]
    fn tens_of_thousands_of_due_slots_are_ordered_well_within_a_frame_budget_of_a_test() {
        let mut model = Model::default();
        for round in 0..1000u64 {
            model.add_rechecks(30, round);
            model.add_fresh(25);
            model.add_retries(5);
        }
        assert_eq!(model.slots, 60_000);
        let began = std::time::Instant::now();
        let mut placed = 0;
        for (rule, expect) in [
            (Rule::Before, MAX),
            (Rule::Community, MAX),
            (Rule::Coordinated(State::Normal, false), MAX),
            (Rule::Coordinated(State::High, true), MAX),
            (Rule::Coordinated(State::Critical, false), MAX),
        ] {
            let (order, speculative, tally) = model.order(2000, MAX, rule, |slot| slot.is_multiple_of(97));
            assert_eq!(order.len(), expect);
            assert_eq!(order.len(), speculative.len());
            assert_eq!(tally.served.iter().sum::<u64>(), order.len() as u64);
            assert_eq!(tally.depth.iter().sum::<u64>(), 60_000);
            let unique: std::collections::HashSet<u32> = order.iter().map(|e| e.0).collect();
            assert_eq!(unique.len(), order.len(), "a slot twice in one order");
            placed += order.len();
        }
        assert_eq!(placed, 5 * MAX);
        // A sanity bound, far above what it takes (milliseconds, also in
        // an unoptimised build): an order that went quadratic would not
        // make it.
        assert!(began.elapsed() < std::time::Duration::from_secs(5), "took {:?}", began.elapsed());
    }

    #[test]
    fn the_numbers_add_up_over_passes() {
        let counters = Counters::new();
        let mut model = Model::default();
        model.add_rechecks(600, 0);
        model.add_retries(10);
        model.add_fresh(90);
        let mut all = Tally::default();
        for frame in [0, 130] {
            let (order, speculative, tally) = model.order(frame, 256, Rule::Coordinated(State::High, false), |slot| slot == 601);
            assert_eq!(tally.served.iter().sum::<u64>(), order.len() as u64);
            assert_eq!(tally.served[RECHECK], speculative.iter().filter(|s| **s).count() as u64);
            counters.note(&tally);
            for class in 0..4 {
                all.served[class] += tally.served[class];
            }
            all.promoted += tally.promoted;
        }
        let numbers = counters.read();
        assert_eq!(numbers.passes, 2);
        assert_eq!(numbers.depth, [1, 9, 90, 600]);
        assert_eq!(numbers.aged, 600);
        assert_eq!(numbers.oldest, 130);
        assert_eq!(numbers.served, all.served);
        // HIGH with 100 first uploads in a pass of 256: 32 looks behind
        // them; in the second pass 4 aged ones ahead as well.
        assert_eq!(numbers.served, [2, 18, 180, 32 + 36]);
        assert_eq!(numbers.promoted, 4);
        assert_eq!(numbers.deferred, 1200 - 68);
    }

    /// Synthetic, not a session: 10,000 fresh slots and 10,000 re-checks
    /// due at once, 60 more fresh a frame, a pass that gets through 200
    /// slots. Said after 30 frames, after 150, and when the queue of the
    /// first 10,000 fresh slots is empty.
    #[test]
    #[ignore = "a measurement, not a check"]
    fn measures_the_three_orders_over_ten_thousand_fresh_and_ten_thousand_rechecks() {
        const REACH: usize = 200;
        for (name, rule) in [
            ("as before", Rule::Before),
            ("community", Rule::Community),
            ("coordinated NORMAL", Rule::Coordinated(State::Normal, false)),
            ("coordinated HIGH", Rule::Coordinated(State::High, false)),
            ("coordinated CRITICAL", Rule::Coordinated(State::Critical, false)),
        ] {
            let mut model = Model::default();
            model.add_fresh(10_000);
            model.add_rechecks(10_000, 0);
            let (mut first, mut looks, mut promoted) = (0u64, 0u64, 0u64);
            let mut nanos = 0u128;
            let mut backlog_gone = None;
            for frame in 0..150u64 {
                model.add_fresh(60);
                let began = std::time::Instant::now();
                let (order, speculative, tally) = model.pass(frame, MAX, REACH, rule);
                nanos += began.elapsed().as_nanos();
                let served_looks = speculative.iter().filter(|s| **s).count() as u64;
                looks += served_looks;
                first += order.len() as u64 - served_looks;
                promoted += tally.promoted.min(served_looks);
                if backlog_gone.is_none() && !model.fresh.iter().any(|e| e.0 <= 10_000) {
                    backlog_gone = Some(frame + 1);
                }
                if frame == 29 || frame == 149 {
                    let oldest = model.rechecks.iter().map(|e| frame + 1 - e.2).max().unwrap_or(0);
                    println!(
                        "synthetic, {name}, after {} frames: served {first} first uploads and {looks} re-checks \
                         ({promoted} by ageing); depth {} fresh, {} re-checks; oldest re-check {oldest} frames past due",
                        frame + 1,
                        model.fresh.len(),
                        model.rechecks.len(),
                    );
                }
            }
            println!(
                "synthetic, {name}: the first 10,000 fresh slots were all served after {backlog_gone:?} frames; \
                 ordering {:.2} ms a pass (unoptimised unless run with --release)",
                nanos as f64 / 150.0 / 1e6,
            );
        }
    }
}
