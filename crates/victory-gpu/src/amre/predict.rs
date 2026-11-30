//! A predictor of what comes back: host copies of title textures the sweep
//! lets go and the title then uses again (`resource.rs` counts them:
//! "made again"). Plain statistics, kept in the run's memory, nothing
//! learned across runs and nothing sent anywhere.
//!
//! It recommends and measures; it starts no work. At every letting go it
//! says whether that texture will be wanted again within [`HORIZON_MS`],
//! and is held to it: right or wrong is counted when the texture comes
//! back or the time is up, with the bytes that keeping it would have held
//! for nothing (said "back", it stayed away) and the bytes of uploads
//! that keeping it would have saved (it came back). Its other output is
//! how long an idle texture would have to be kept for four in five of the
//! returns seen to find it still there
//! ([`Stats::recommended_keep_ms`]), to set against the sweep's idle
//! rules (`host.rs` `vram_keep_below`, `residency.rs`
//! `host_texture_idle_ms`).
//!
//! The rule is the simplest that uses the history: a texture that came
//! back before is said to come back again. What was true of a stretch of
//! a run need not stay true (another place in the world, a cutscene): the
//! record of a texture is halved in weight at every miss, and the whole
//! is bounded ([`MOST`]).
//!
//! Off unless `VICTORY_AMRE_PREDICT=1` (observe or adaptive).

use std::collections::HashMap;
use std::sync::Mutex;

/// How far ahead a prediction reaches.
pub(crate) const HORIZON_MS: u64 = 30_000;
/// The most textures remembered; past it the ones seen longest ago go.
const MOST: usize = 65_536;
/// The upper edges of the delays counted, in milliseconds.
const EDGES: [u64; 8] = [500, 1_000, 2_000, 5_000, 10_000, 30_000, 60_000, 300_000];

#[derive(Clone, Copy, Debug, Default)]
struct Known {
    /// Times it came back within the horizon, weighted (halved at a miss).
    returns: f32,
    seen_ms: u64,
    /// Let go at this time and not back yet, its bytes, and what was said.
    gone: Option<(u64, u64, bool)>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Stats {
    /// Lettings go judged so far (their horizon is over or they came back).
    pub(crate) predictions: u64,
    pub(crate) right: u64,
    pub(crate) wrong: u64,
    /// Bytes said to come back that did not: kept for nothing, had the
    /// prediction been acted on.
    pub(crate) wasted_bytes: u64,
    /// Bytes that came back as said: uploads keeping them would have saved.
    pub(crate) saved_bytes: u64,
    /// Returns seen, and the keeping time that would have caught four in
    /// five of them (0: none seen).
    pub(crate) returns: u64,
    pub(crate) recommended_keep_ms: u64,
}

#[derive(Default)]
pub(crate) struct Predictor {
    known: HashMap<u64, Known>,
    delays: [u64; EDGES.len() + 1],
    stats: Stats,
}

impl Predictor {
    fn forget(&mut self, key: u64) {
        if let Some(known) = self.known.remove(&key)
            && let Some((_, bytes, said)) = known.gone
        {
            Self::judge(&mut self.stats, said, false, bytes);
        }
    }

    /// A host copy of texture `key` (`bytes` of the card's memory) is let
    /// go at `now_ms`. What is said of it: back within the horizon or not.
    pub(crate) fn let_go(&mut self, key: u64, bytes: u64, now_ms: u64) -> bool {
        if self.known.len() >= MOST && !self.known.contains_key(&key) {
            self.forget_oldest();
        }
        let known = self.known.entry(key).or_default();
        // Let go twice with no return between: the first one is judged now.
        if let Some((_, bytes, said)) = known.gone.take() {
            Self::judge(&mut self.stats, said, false, bytes);
            if said {
                known.returns /= 2.0;
            }
        }
        let said = known.returns >= 0.75;
        known.gone = Some((now_ms, bytes, said));
        known.seen_ms = now_ms;
        said
    }

    /// Texture `key` has a host copy again at `now_ms`.
    pub(crate) fn made(&mut self, key: u64, now_ms: u64) {
        let Some(known) = self.known.get_mut(&key) else { return };
        known.seen_ms = now_ms;
        let Some((gone_ms, bytes, said)) = known.gone.take() else { return };
        let delay = now_ms.saturating_sub(gone_ms);
        self.delays[EDGES.iter().position(|&edge| delay < edge).unwrap_or(EDGES.len())] += 1;
        self.stats.returns += 1;
        let back = delay < HORIZON_MS;
        if back {
            known.returns += 1.0;
        } else if said {
            known.returns /= 2.0;
        }
        Self::judge(&mut self.stats, said, back, bytes);
        self.stats.recommended_keep_ms = self.keep_ms();
    }

    /// Once a second: lettings go whose horizon is over are judged.
    pub(crate) fn tick(&mut self, now_ms: u64) {
        for known in self.known.values_mut() {
            if let Some((gone_ms, bytes, said)) = known.gone
                && now_ms.saturating_sub(gone_ms) >= HORIZON_MS
            {
                // (Kept as gone: a later return still counts its delay.)
                known.gone = Some((gone_ms, 0, false));
                if bytes != 0 || said {
                    Self::judge(&mut self.stats, said, false, bytes);
                    if said {
                        known.returns /= 2.0;
                    }
                }
            }
        }
    }

    fn judge(stats: &mut Stats, said: bool, back: bool, bytes: u64) {
        // A letting go judged at its horizon and coming back later is not judged twice.
        if bytes == 0 && !said {
            return;
        }
        stats.predictions += 1;
        if said == back {
            stats.right += 1;
        } else {
            stats.wrong += 1;
        }
        match (said, back) {
            (true, false) => stats.wasted_bytes += bytes,
            (_, true) => stats.saved_bytes += bytes,
            (false, false) => {}
        }
    }

    /// The edge under which four in five of the returns seen lie.
    fn keep_ms(&self) -> u64 {
        let total: u64 = self.delays.iter().sum();
        if total == 0 {
            return 0;
        }
        let mut seen = 0;
        for (i, &n) in self.delays.iter().enumerate() {
            seen += n;
            if seen * 5 >= total * 4 {
                return EDGES.get(i).copied().unwrap_or(u64::MAX);
            }
        }
        u64::MAX
    }

    fn forget_oldest(&mut self) {
        // A sixteenth at once: not a search of the whole table at every new texture.
        let mut by_age: Vec<(u64, u64)> = self.known.iter().map(|(&k, v)| (v.seen_ms, k)).collect();
        by_age.sort_unstable();
        for &(_, key) in by_age.iter().take(MOST / 16) {
            self.known.remove(&key);
        }
    }

    pub(crate) fn stats(&self) -> Stats {
        self.stats
    }
}

pub(crate) struct Shared(Mutex<Predictor>);

impl Shared {
    pub(crate) fn stats(&self) -> Stats {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).stats()
    }
}

pub(crate) fn global() -> &'static Shared {
    static SHARED: std::sync::OnceLock<Shared> = std::sync::OnceLock::new();
    SHARED.get_or_init(|| Shared(Mutex::new(Predictor::default())))
}

/// A texture is named here by a number made of its address in title memory
/// and never by the address itself, which leaves this process nowhere.
fn key_of(address: usize) -> u64 {
    (address as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15).rotate_left(29)
}

/// `resource.rs`: the host copy of the title texture at `address` was let go.
pub(crate) fn let_go(address: usize, bytes: u64) {
    if !super::modules().predict {
        return;
    }
    let now = crate::host::now_ms();
    global().0.lock().unwrap_or_else(|e| e.into_inner()).let_go(key_of(address), bytes, now);
}

/// `resource.rs`: the title texture at `address` has a host copy again.
pub(crate) fn made_again(address: usize) {
    if !super::modules().predict {
        return;
    }
    let now = crate::host::now_ms();
    global().0.lock().unwrap_or_else(|e| e.into_inner()).made(key_of(address), now);
}

/// Clear the old resource before its object address can identify another one.
pub(crate) fn released(address: usize) {
    if super::modules().predict {
        global().0.lock().unwrap_or_else(|e| e.into_inner()).forget(key_of(address));
    }
}

pub(crate) fn tick(now_ms: u64) {
    global().0.lock().unwrap_or_else(|e| e.into_inner()).tick(now_ms);
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: u64 = 1 << 20;

    #[test]
    fn a_reused_address_starts_without_the_old_textures_history() {
        let mut p = Predictor::default();
        p.let_go(42, MIB, 0);
        p.made(42, 100);
        assert!(p.let_go(42, MIB, 200));
        p.forget(42);
        p.made(42, 400);
        assert_eq!(p.stats().returns, 1);
        assert!(!p.let_go(42, MIB, 500));
    }

    #[test]
    fn a_texture_never_seen_is_not_said_to_come_back() {
        let mut p = Predictor::default();
        assert!(!p.let_go(1, MIB, 0));
        p.tick(HORIZON_MS);
        // It stayed away, as said.
        assert_eq!(p.stats(), Stats { predictions: 1, right: 1, ..Stats::default() });
    }

    #[test]
    fn one_that_came_back_is_said_to_come_back_and_held_to_it() {
        let mut p = Predictor::default();
        assert!(!p.let_go(1, 8 * MIB, 0));
        p.made(1, 3_000);
        // Said "gone", came back: wrong, and its upload would have been saved.
        let s = p.stats();
        assert_eq!((s.predictions, s.right, s.wrong, s.saved_bytes, s.returns), (1, 0, 1, 8 * MIB, 1));
        assert!(p.let_go(1, 8 * MIB, 10_000));
        p.made(1, 12_000);
        let s = p.stats();
        assert_eq!((s.predictions, s.right, s.wrong, s.saved_bytes, s.wasted_bytes), (2, 1, 1, 16 * MIB, 0));
    }

    #[test]
    fn said_to_come_back_and_staying_away_is_wrong_and_wasted() {
        let mut p = Predictor::default();
        p.let_go(1, 8 * MIB, 0);
        p.made(1, 1_000);
        assert!(p.let_go(1, 8 * MIB, 5_000));
        p.tick(5_000 + HORIZON_MS - 1);
        assert_eq!(p.stats().predictions, 1, "judged before its horizon was over");
        p.tick(5_000 + HORIZON_MS);
        let s = p.stats();
        assert_eq!((s.predictions, s.wrong, s.wasted_bytes), (2, 2, 8 * MIB));
        // Judged once: more ticks and a late return add no prediction.
        p.tick(5_000 + 2 * HORIZON_MS);
        p.made(1, 5_000 + 3 * HORIZON_MS);
        assert_eq!(p.stats().predictions, 2);
        assert_eq!(p.stats().returns, 2);
    }

    #[test]
    fn a_habit_that_ends_is_unlearned() {
        let mut p = Predictor::default();
        let mut t = 0;
        for _ in 0..4 {
            p.let_go(1, MIB, t);
            p.made(1, t + 1_000);
            t += 10_000;
        }
        assert!(p.let_go(1, MIB, t));
        // It stays away now, time after time.
        let mut said = true;
        for _ in 0..4 {
            p.tick(t + HORIZON_MS);
            t += 2 * HORIZON_MS;
            p.made(1, t);
            t += 1_000;
            said = p.let_go(1, MIB, t);
        }
        assert!(!said, "still said to come back after four misses");
    }

    #[test]
    fn let_go_twice_with_no_return_between_judges_the_first() {
        let mut p = Predictor::default();
        p.let_go(1, MIB, 0);
        p.made(1, 100);
        assert!(p.let_go(1, 4 * MIB, 1_000));
        // The same texture let go again (another host copy of it), no return seen.
        p.let_go(1, 4 * MIB, 2_000);
        let s = p.stats();
        assert_eq!((s.predictions, s.wasted_bytes), (2, 4 * MIB));
    }

    #[test]
    fn the_keeping_time_covers_four_in_five_of_the_returns() {
        let mut p = Predictor::default();
        let mut t = 0;
        // Eight returns after 1.5 s, two after 20 s.
        for (i, delay) in [1_500u64, 1_500, 1_500, 1_500, 20_000, 1_500, 1_500, 1_500, 1_500, 20_000].into_iter().enumerate() {
            p.let_go(i as u64, MIB, t);
            p.made(i as u64, t + delay);
            t += 100_000;
        }
        assert_eq!(p.stats().recommended_keep_ms, 2_000);
        assert_eq!(p.stats().returns, 10);
        assert_eq!(Predictor::default().stats().recommended_keep_ms, 0);
    }

    #[test]
    fn the_table_is_bounded() {
        let mut p = Predictor::default();
        for key in 0..(MOST as u64 + 5_000) {
            p.let_go(key, 1, key);
        }
        assert!(p.known.len() <= MOST);
        // The newest are still known.
        assert!(p.known.contains_key(&(MOST as u64 + 4_999)));
    }

    #[test]
    fn a_return_of_a_texture_never_let_go_is_nothing() {
        let mut p = Predictor::default();
        p.made(99, 1_000);
        assert_eq!(p.stats(), Stats::default());
    }

    #[test]
    fn addresses_become_numbers_that_differ() {
        assert_ne!(key_of(0x1000), key_of(0x2000));
        assert_ne!(key_of(0x1000), 0x1000);
    }
}
