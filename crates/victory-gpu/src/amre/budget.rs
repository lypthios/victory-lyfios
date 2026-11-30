//! The adaptive budget controller: the card's budget and use, the PC's free
//! memory and commit, and how fast the use grows, as one pressure state.
//!
//! Only the optional texture prefetch allowance uses the pressure state.
//! Required allocations, DXGI budgets and the upstream trims keep their policy.
//!
//! The numbers below are starting values to be checked against sessions,
//! not measured optima. The state never goes by a single sample down: a
//! state is left for a calmer one only after [`MIN_DWELL_MS`] in it and
//! with the readings under its lines by a margin ([`Controller::step`]).
//! Up it goes at once: a budget the system cut is not waited out.
//!
//! Nothing here evicts (`ID3D12Device::Evict`) or frees anything itself:
//! see `docs/AMRE_BUDGET_CONTROLLER.md` in the lab for why not.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};

const MIB: u64 = 1 << 20;
const GIB: u64 = 1 << 30;

/// The least time in a state before a calmer one is taken.
pub(crate) const MIN_DWELL_MS: u64 = 3_000;
/// The time [`State::Recovery`] lasts with calm readings before
/// [`State::Normal`].
pub(crate) const RECOVERY_MS: u64 = 5_000;
/// A fall of the budget by this much between two looks is a cut, not drift.
const CUT: u64 = 256 * MIB;
/// How far ahead the growth of the use is projected.
const AHEAD_MS: u64 = 3_000;

/// The lines, in thousandths of the budget, the use is compared with.
const ELEVATED: u64 = 920;
const HIGH: u64 = 960;
const CRITICAL: u64 = 1000;
/// What a line is lowered by for the way down.
const MARGIN: u64 = 30;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub(crate) enum State {
    Normal = 0,
    /// After high pressure, a dwell before returning to Normal.
    Recovery = 1,
    Elevated = 2,
    High = 3,
    Critical = 4,
}

impl State {
    fn from_u8(raw: u8) -> State {
        match raw {
            1 => State::Recovery,
            2 => State::Elevated,
            3 => State::High,
            4 => State::Critical,
            _ => State::Normal,
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            State::Normal => "NORMAL",
            State::Recovery => "RECOVERY",
            State::Elevated => "ELEVATED",
            State::High => "HIGH",
            State::Critical => "CRITICAL",
        }
    }

    /// Whether speculative work is held back.
    pub(crate) fn holds_speculation(self) -> bool {
        self >= State::Elevated
    }
}

/// One look at the memory.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Sample {
    pub(crate) now_ms: u64,
    /// The card's own memory as the system counts it for this process
    /// (`DXGI_MEMORY_SEGMENT_GROUP_LOCAL`): 0 when it could not be asked.
    pub(crate) local_budget: u64,
    pub(crate) local_used: u64,
    /// `DXGI_MEMORY_SEGMENT_GROUP_NON_LOCAL`.
    pub(crate) shared_budget: u64,
    pub(crate) shared_used: u64,
    /// The PC's free physical memory and the commit still to be had;
    /// `u64::MAX` when Windows did not say.
    pub(crate) physical_free: u64,
    pub(crate) commit_free: u64,
    /// Objects let go that wait for a submission to finish.
    pub(crate) retiring: u64,
    /// Shader compiles running or waiting.
    pub(crate) compiling: u64,
}

/// Why the state is what it is: bits, for the log.
pub(crate) mod why {
    pub(crate) const CARD: u32 = 1;
    pub(crate) const PHYSICAL: u32 = 2;
    pub(crate) const COMMIT: u32 = 4;
    pub(crate) const GROWTH: u32 = 8;
    pub(crate) const CUT: u32 = 16;
    pub(crate) const COMPILING: u32 = 32;
}

#[derive(Debug)]
pub(crate) struct Controller {
    state: State,
    since_ms: u64,
    /// The growth of the card's use, bytes a second, smoothed.
    slope: f64,
    last: Option<Sample>,
    why: u32,
    /// Changes of state, cuts of the budget seen, since the start.
    pub(crate) transitions: u64,
    pub(crate) cuts: u64,
}

impl Default for Controller {
    fn default() -> Self {
        Controller::new()
    }
}

impl Controller {
    pub(crate) const fn new() -> Controller {
        Controller { state: State::Normal, since_ms: 0, slope: 0.0, last: None, why: 0, transitions: 0, cuts: 0 }
    }

    pub(crate) fn state(&self) -> State {
        self.state
    }

    pub(crate) fn why(&self) -> u32 {
        self.why
    }

    pub(crate) fn slope(&self) -> f64 {
        self.slope
    }

    /// The level the readings alone ask for, and why. `relaxed`: with every
    /// line moved by its margin, for the way down.
    fn level(&self, s: &Sample, relaxed: bool, cut: bool) -> (State, u32) {
        let margin = if relaxed { MARGIN } else { 0 };
        let ram = if relaxed { GIB } else { 0 };
        let mut level = State::Normal;
        let mut why = 0;
        let mut raise = |to: State, bit: u32| {
            if to > level {
                level = to;
            }
            why |= bit;
        };
        if s.local_budget != 0 {
            // (Thousandths, in 128 bits: a use of many GiB times 1000.)
            let share = u128::from(s.local_used) * 1000 / u128::from(s.local_budget);
            if share + u128::from(margin) >= u128::from(CRITICAL) {
                raise(State::Critical, why::CARD);
            } else if share + u128::from(margin) >= u128::from(HIGH) {
                raise(State::High, why::CARD);
            } else if share + u128::from(margin) >= u128::from(ELEVATED) {
                raise(State::Elevated, why::CARD);
            }
            // The system cut the budget and what is in use is now near it:
            // what the layer admitted against the old budget is too much.
            if cut && share >= u128::from(ELEVATED) {
                raise(State::High, why::CUT);
            }
            // Growing towards the line: slowed before it is there.
            if !relaxed && self.slope > 0.0 {
                let ahead = s.local_used as f64 + self.slope * (AHEAD_MS as f64 / 1000.0);
                if ahead * 1000.0 >= HIGH as f64 * s.local_budget as f64 {
                    raise(State::Elevated, why::GROWTH);
                }
            }
            // The driver's compiler takes memory of both kinds while it
            // works (`compilemem.rs`): with the card near its line already,
            // new optional work waits.
            if s.compiling != 0 && share + u128::from(margin) >= u128::from(ELEVATED - 20) {
                raise(State::Elevated, why::COMPILING);
            }
        }
        // The PC's own memory: `residency.rs` `next_pressure`'s numbers for
        // HIGH (3 and 4 GiB on, 5 and 6 GiB off), a step before them and a
        // step after.
        if s.physical_free != u64::MAX {
            if s.physical_free < 3 * GIB / 2 + ram {
                raise(State::Critical, why::PHYSICAL);
            } else if s.physical_free <= 3 * GIB + ram {
                raise(State::High, why::PHYSICAL);
            } else if s.physical_free < 5 * GIB + ram {
                raise(State::Elevated, why::PHYSICAL);
            }
        }
        if s.commit_free != u64::MAX {
            if s.commit_free < 2 * GIB + ram {
                raise(State::Critical, why::COMMIT);
            } else if s.commit_free <= 4 * GIB + ram {
                raise(State::High, why::COMMIT);
            } else if s.commit_free < 6 * GIB + ram {
                raise(State::Elevated, why::COMMIT);
            }
        }
        (level, why)
    }

    /// Takes a look into account; the state after it.
    pub(crate) fn step(&mut self, s: Sample) -> State {
        let mut cut = false;
        if let Some(last) = self.last {
            let ms = s.now_ms.saturating_sub(last.now_ms);
            // (Looks closer than 50 ms give no slope worth the name.)
            if s.local_budget == 0 || last.local_budget == 0 {
                self.slope = 0.0;
            } else if ms >= 50 {
                let now = (s.local_used as f64 - last.local_used as f64) * 1000.0 / ms as f64;
                self.slope = self.slope * 0.7 + now * 0.3;
            }
            if s.local_budget != 0 && last.local_budget.saturating_sub(s.local_budget) >= CUT {
                cut = true;
                self.cuts += 1;
            }
        } else {
            self.since_ms = s.now_ms;
        }
        self.last = Some(s);
        let (asked, why) = self.level(&s, false, cut);
        let before = self.state;
        if asked > self.state {
            // Up: at once.
            self.enter(asked, s.now_ms);
            self.why = why;
        } else {
            let (calm, calm_why) = self.level(&s, true, cut);
            let dwelt = s.now_ms.saturating_sub(self.since_ms);
            let next = match self.state {
                State::Normal => State::Normal,
                State::Recovery if calm == State::Normal && dwelt >= RECOVERY_MS => State::Normal,
                State::Recovery => State::Recovery,
                _ if dwelt < MIN_DWELL_MS || calm >= self.state => self.state,
                // Down from where things were let go: by way of RECOVERY.
                State::High | State::Critical if calm == State::Normal => State::Recovery,
                _ => calm,
            };
            if next != self.state {
                self.enter(next, s.now_ms);
                self.why = calm_why;
            } else if self.state != State::Normal && self.state != State::Recovery {
                self.why = why | calm_why;
            }
        }
        if self.state != before {
            self.transitions += 1;
        }
        self.state
    }

    fn enter(&mut self, state: State, now_ms: u64) {
        self.state = state;
        self.since_ms = now_ms;
    }
}

static CONTROLLER: Mutex<Controller> = Mutex::new(Controller::new());
static STATE: AtomicU8 = AtomicU8::new(State::Normal as u8);
/// Looks taken; of them, after the system's own notice of a budget change.
pub(crate) static LOOKS: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];
/// Entries into [`State::Critical`] since the start.
pub(crate) static CRITICALS: AtomicU64 = AtomicU64::new(0);

/// The state as of the last look. One atomic load: asked on hot paths.
pub(crate) fn current() -> State {
    State::from_u8(STATE.load(Ordering::Relaxed))
}

/// What a look left: the state, why, the slope, and the counts.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Reading {
    pub(crate) state: State,
    pub(crate) why: u32,
    pub(crate) slope: f64,
    pub(crate) transitions: u64,
    pub(crate) cuts: u64,
}

/// A look, from the engine's thread: the controller's step, published.
pub(crate) fn look(sample: Sample, noticed: bool) -> Reading {
    let mut controller = CONTROLLER.lock().unwrap_or_else(|e| e.into_inner());
    let before = controller.state();
    let state = controller.step(sample);
    STATE.store(state as u8, Ordering::Relaxed);
    LOOKS[0].fetch_add(1, Ordering::Relaxed);
    if noticed {
        LOOKS[1].fetch_add(1, Ordering::Relaxed);
    }
    if state != before {
        if state == State::Critical {
            CRITICALS.fetch_add(1, Ordering::Relaxed);
        }
        tracing::info!(
            from = before.name(),
            to = state.name(),
            why = controller.why(),
            card_used_mib = sample.local_used / MIB,
            card_budget_mib = sample.local_budget / MIB,
            shared_used_mib = sample.shared_used / MIB,
            acts = super::modules().budget,
            "AMRE: memory pressure state"
        );
    }
    Reading {
        state,
        why: controller.why(),
        slope: controller.slope(),
        transitions: controller.transitions,
        cuts: controller.cuts,
    }
}

/// The engine's thread: woken by the system when the budget changes
/// (`IDXGIAdapter3::RegisterVideoMemoryBudgetChangeNotificationEvent`), and
/// once a second without it. It takes the looks and writes the telemetry;
/// no thread of the title or of the renderer waits for it.
pub(crate) mod notify {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

    use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_FAILED, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::SetEvent;
    use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

    /// The look without a notice: every this many milliseconds.
    const POLL_MS: u32 = 1000;

    static STOP: AtomicBool = AtomicBool::new(false);
    /// The event's handle (as a number) while the thread runs, and the thread.
    static RUNNING: Mutex<Option<(usize, std::thread::JoinHandle<()>)>> = Mutex::new(None);
    /// Whether the system took the registration (0: not tried, 1: yes,
    /// 2: refused, polling only).
    pub(crate) static REGISTERED: AtomicU64 = AtomicU64::new(0);

    /// Starts the thread (once: [`super::super::tick`]).
    pub(crate) fn start() {
        let mut running = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
        if running.is_some() || STOP.load(Ordering::Acquire) {
            return;
        }
        // SAFETY: an unnamed auto-reset event of our own.
        let event = match unsafe { CreateEventW(None, false, false, None) } {
            Ok(event) => event,
            Err(error) => {
                tracing::warn!(%error, "AMRE: no event for the budget notice; using polling");
                HANDLE::default()
            }
        };
        let raw = event.0 as usize;
        let spawned = std::thread::Builder::new().name("victory-amre".into()).spawn(move || run(HANDLE(raw as *mut _)));
        match spawned {
            Ok(thread) => *running = Some((raw, thread)),
            Err(error) => {
                tracing::warn!(%error, "AMRE: its thread could not be started");
                // SAFETY: the event made above, used by nothing.
                if !event.is_invalid() {
                    let _ = unsafe { CloseHandle(event) };
                }
            }
        }
    }

    /// Requests cancellation on a fatal path without waiting for the worker,
    /// which may be inside DXGI or writing telemetry.
    pub(crate) fn cancel() {
        STOP.store(true, Ordering::Release);
        if let Ok(running) = RUNNING.try_lock()
            && let Some(worker) = running.as_ref()
        {
            wake(worker);
        }
    }

    fn wake((raw, thread): &(usize, std::thread::JoinHandle<()>)) {
        let event = HANDLE(*raw as *mut _);
        if !event.is_invalid() {
            // SAFETY: held under RUNNING; the owner closes it only after join.
            let _ = unsafe { SetEvent(event) };
        }
        thread.thread().unpark();
    }

    /// The normal title exit joins the worker before closing its handle.
    pub(crate) fn stop() {
        let mut running = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
        STOP.store(true, Ordering::Release);
        if let Some(worker) = running.take() {
            wake(&worker);
            let (raw, thread) = worker;
            let _ = thread.join();
            let event = HANDLE(raw as *mut _);
            if !event.is_invalid() {
                // SAFETY: the worker has joined and unregistered this event.
                let _ = unsafe { CloseHandle(event) };
            }
        }
    }

    fn run(event: HANDLE) {
        // The host is made by the time the first sweep runs; without one
        // (a run that executes nothing) there is nothing to register with.
        let host = crate::host::host_made();
        let cookie = host.filter(|_| !event.is_invalid()).and_then(|host| host.budget_notice(event));
        REGISTERED.store(if cookie.is_some() { 1 } else { 2 }, Ordering::Relaxed);
        if cookie.is_none() {
            tracing::info!("AMRE: no budget notice from the system; the budget is looked at once a second");
        }
        let mut listen = cookie.is_some();
        while !STOP.load(Ordering::Acquire) {
            let noticed = if listen {
                // SAFETY: the owning thread retains the registered event through join.
                let result = unsafe { WaitForSingleObject(event, POLL_MS) };
                if result == WAIT_FAILED {
                    listen = false;
                    tracing::warn!("AMRE: budget notification wait failed; using polling");
                }
                result == WAIT_OBJECT_0
            } else {
                std::thread::park_timeout(std::time::Duration::from_millis(u64::from(POLL_MS)));
                false
            };
            if !STOP.load(Ordering::Acquire) {
                crate::amre::telemetry::look(noticed);
            }
        }
        if let (Some(cookie), Some(host)) = (cookie, host) {
            host.budget_notice_end(cookie);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(now_ms: u64, used_mib: u64, budget_mib: u64) -> Sample {
        Sample {
            now_ms,
            local_budget: budget_mib * MIB,
            local_used: used_mib * MIB,
            physical_free: 16 * GIB,
            commit_free: 20 * GIB,
            ..Sample::default()
        }
    }

    /// Steady looks, a second apart, at one reading; the state after them.
    fn hold(c: &mut Controller, from_ms: u64, seconds: u64, used_mib: u64, budget_mib: u64) -> State {
        let mut state = c.state();
        for i in 0..seconds {
            state = c.step(card(from_ms + i * 1000, used_mib, budget_mib));
        }
        state
    }

    #[test]
    fn the_engines_thread_starts_and_ends_cleanly() {
        // Without a host (no title runs here) there is nothing to register
        // with: the thread polls, and must still end when told to, at once
        // and not at its next poll.
        notify::start();
        notify::start();
        let began = std::time::Instant::now();
        // Model the cancellation request from the device-removal path.
        notify::cancel();
        notify::stop();
        assert!(began.elapsed() < std::time::Duration::from_millis(900), "the thread ended at a poll, not when told");
        // Stopped twice and late sweeps cannot restart the worker.
        notify::stop();
        notify::start();
        notify::stop();
    }

    #[test]
    fn a_calm_card_stays_normal() {
        let mut c = Controller::new();
        assert_eq!(hold(&mut c, 0, 30, 5000, 7200), State::Normal);
        assert_eq!(c.transitions, 0);
    }

    #[test]
    fn the_state_goes_up_at_once_and_by_the_share_of_the_budget() {
        for (used, state) in [(6600, State::Normal), (6700, State::Elevated), (6950, State::High), (7200, State::Critical), (7900, State::Critical)] {
            let mut c = Controller::new();
            assert_eq!(c.step(card(0, used, 7200)), state, "{used} MiB of 7200");
        }
    }

    #[test]
    fn one_calm_sample_does_not_bring_it_down() {
        let mut c = Controller::new();
        assert_eq!(c.step(card(0, 7000, 7200)), State::High);
        // A second later the use is far down: still HIGH until it has dwelt.
        assert_eq!(c.step(card(1000, 5000, 7200)), State::High);
        assert_eq!(c.step(card(2000, 5000, 7200)), State::High);
        // Dwelt: down, but by way of RECOVERY, and that lasts its time.
        assert_eq!(c.step(card(3000, 5000, 7200)), State::Recovery);
        assert_eq!(c.step(card(7000, 5000, 7200)), State::Recovery);
        assert_eq!(c.step(card(8000, 5000, 7200)), State::Normal);
    }

    #[test]
    fn readings_around_a_line_do_not_flip_the_state() {
        // 92% is the ELEVATED line; the way down needs under 89%.
        let mut c = Controller::new();
        assert_eq!(c.step(card(0, 6650, 7200)), State::Elevated);
        let mut changes = 0;
        let mut was = c.state();
        for i in 1..120 {
            // 91.0% and 92.5% in turns: either side of the line.
            let used = if i % 2 == 0 { 6660 } else { 6552 };
            let now = c.step(card(i * 1000, used, 7200));
            if now != was {
                changes += 1;
                was = now;
            }
        }
        assert_eq!(changes, 0, "the state flipped around its line");
        assert_eq!(c.state(), State::Elevated);
        // Well under the margin, and dwelt: back to NORMAL (never HIGH: no RECOVERY).
        assert_eq!(hold(&mut c, 200_000, 2, 6000, 7200), State::Normal);
    }

    #[test]
    fn recovery_goes_up_again_at_once() {
        let mut c = Controller::new();
        c.step(card(0, 7100, 7200));
        assert_eq!(hold(&mut c, 1000, 4, 5000, 7200), State::Recovery);
        assert_eq!(c.step(card(6000, 7250, 7200)), State::Critical);
    }

    #[test]
    fn a_cut_of_the_budget_is_high_at_once() {
        let mut c = Controller::new();
        assert_eq!(hold(&mut c, 0, 5, 6300, 7200), State::Normal);
        // The system takes 400 MiB of the budget: the same use is 92.6% of it.
        assert_eq!(c.step(card(5000, 6300, 6800)), State::High);
        assert_eq!(c.cuts, 1);
        assert_ne!(c.why() & why::CUT, 0);
        // A cut that leaves the use far from the budget changes nothing.
        let mut c = Controller::new();
        hold(&mut c, 0, 5, 3000, 7200);
        assert_eq!(c.step(card(5000, 3000, 6800)), State::Normal);
        assert_eq!(c.cuts, 1);
    }

    #[test]
    fn a_budget_that_grows_back_is_no_cut() {
        let mut c = Controller::new();
        hold(&mut c, 0, 3, 6300, 6800);
        c.step(card(3000, 6300, 7200));
        assert_eq!(c.cuts, 0);
    }

    #[test]
    fn fast_growth_is_slowed_before_the_line() {
        let mut c = Controller::new();
        // 85% and still: normal.
        assert_eq!(hold(&mut c, 0, 3, 6120, 7200), State::Normal);
        // 300 MiB a second from there: three seconds on it would be past HIGH.
        let mut state = State::Normal;
        for i in 0..2u64 {
            state = c.step(card(3000 + i * 1000, 6120 + (i + 1) * 300, 7200));
            if state != State::Normal {
                break;
            }
        }
        assert!(state >= State::Elevated, "growth towards the line was not seen");
        assert_ne!(c.why() & (why::GROWTH | why::CARD), 0);
    }

    #[test]
    fn the_pcs_memory_presses_too() {
        let mut c = Controller::new();
        let mut s = card(0, 3000, 7200);
        s.physical_free = 4 * GIB;
        assert_eq!(c.step(s), State::Elevated);
        s.now_ms = 1000;
        s.commit_free = 3 * GIB;
        assert_eq!(c.step(s), State::High);
        assert_ne!(c.why() & why::COMMIT, 0);
        s.now_ms = 2000;
        s.physical_free = GIB;
        assert_eq!(c.step(s), State::Critical);
        // Unknown readings (Windows did not say) press nothing.
        let mut c = Controller::new();
        let mut s = card(0, 3000, 7200);
        s.physical_free = u64::MAX;
        s.commit_free = u64::MAX;
        assert_eq!(c.step(s), State::Normal);
    }

    #[test]
    fn without_a_budget_only_the_pc_is_judged() {
        let mut c = Controller::new();
        let s = Sample { now_ms: 0, physical_free: 16 * GIB, commit_free: 20 * GIB, local_used: 9 * GIB, ..Sample::default() };
        assert_eq!(c.step(s), State::Normal);
    }

    #[test]
    fn compiling_with_the_card_near_its_line_holds_optional_work() {
        let mut c = Controller::new();
        // 90.5%: under ELEVATED's line by itself.
        let mut s = card(0, 6516, 7200);
        assert_eq!(c.step(s), State::Normal);
        s.now_ms = 1000;
        s.compiling = 4;
        assert_eq!(c.step(s), State::Elevated);
        assert_ne!(c.why() & why::COMPILING, 0);
    }

    #[test]
    fn zero_or_missing_samples_do_not_create_cuts_or_growth() {
        let mut c = Controller::new();
        c.step(card(1000, 7100, 7200));
        c.step(card(2000, 0, 0));
        c.step(card(3000, 1000, 7200));
        assert_eq!(c.cuts, 0);
        assert_eq!(c.slope(), 0.0);
        assert_eq!(hold(&mut c, 4000, 20, 1000, 7200), State::Normal);
    }

    #[test]
    fn extreme_usage_and_budget_do_not_overflow() {
        let mut c = Controller::new();
        let mut sample = card(1000, 0, 0);
        sample.local_used = u64::MAX;
        sample.local_budget = 1;
        assert_eq!(c.step(sample), State::Critical);
        sample.now_ms += 1000;
        sample.local_budget = u64::MAX;
        c.step(sample);
        assert_eq!(c.cuts, 0);
    }

    #[test]
    fn a_long_swing_between_extremes_changes_state_a_bounded_number_of_times() {
        // 20 s under pressure, 20 s calm, five times: up once and down
        // (RECOVERY, NORMAL) once in each, however many samples there are.
        let mut c = Controller::new();
        let mut t = 0;
        for _ in 0..5 {
            for _ in 0..200 {
                c.step(card(t, 7100, 7200));
                t += 100;
            }
            for _ in 0..200 {
                c.step(card(t, 4000, 7200));
                t += 100;
            }
        }
        assert_eq!(c.state(), State::Normal);
        assert_eq!(c.transitions, 15);
    }
}
