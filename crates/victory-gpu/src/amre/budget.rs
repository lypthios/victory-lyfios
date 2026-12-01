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

/// The lines the card's use is compared with, in thousandths of its budget:
/// over 95% is elevated, over the budget itself one more sign of high
/// pressure. Starting values for an 8 GB card with 32 GB of RAM, to be
/// calibrated against sessions.
const ELEVATED: u64 = 950;
const OVER: u64 = 1000;
/// What a line is lowered by for the way down.
const MARGIN: u64 = 30;
/// The PC's free memory and the commit still to be had: under these it is
/// elevated, high, critical. (`residency.rs` calls the PC's memory short at
/// 3 GiB free or 4 GiB of commit: the elevated lines here come before it.)
const RAM_LINES: [u64; 3] = [4 * GIB, 2 * GIB, GIB];
const COMMIT_LINES: [u64; 3] = [6 * GIB, 3 * GIB, 3 * GIB / 2];
/// What those lines are raised by for the way down.
const RAM_MARGIN: u64 = GIB / 2;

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

    /// Whether the sweep's trims of idle pools (spare uploads and chunks,
    /// idle lists, read-backs, send memory, spare linear buffers, the
    /// snapshot pool) are asked for although `residency.rs` does not yet
    /// call the PC's memory short: from HIGH on, and already when ELEVATED
    /// if it is the PC's memory or its commit that is running out (`why`),
    /// or while a burst of allocation is under way (`burst`): what is idle
    /// goes before the memory is needed, not after.
    pub(crate) fn trims(self, why: u32, burst: bool) -> bool {
        self >= State::High || (self == State::Elevated && (burst || why & (why::PHYSICAL | why::COMMIT) != 0))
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
        let ram = if relaxed { RAM_MARGIN } else { 0 };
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
            if share + u128::from(margin) > u128::from(OVER) {
                // Over the budget: the system moves the card's memory into
                // the PC's from here on. One more sign of high pressure,
                // not by itself a reason to call it critical.
                raise(State::High, why::CARD);
            } else if share + u128::from(margin) > u128::from(ELEVATED) {
                raise(State::Elevated, why::CARD);
            }
            // The system cut the budget and what is in use is now near it:
            // what the layer admitted against the old budget is too much.
            if cut && share >= u128::from(ELEVATED) {
                raise(State::High, why::CUT);
            }
            // Growing towards the budget: slowed before it is there.
            if !relaxed && self.slope > 0.0 {
                let ahead = s.local_used as f64 + self.slope * (AHEAD_MS as f64 / 1000.0);
                if ahead * 1000.0 >= OVER as f64 * s.local_budget as f64 {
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
        let by_lines = |free: u64, lines: [u64; 3]| {
            if free < lines[2] + ram {
                State::Critical
            } else if free < lines[1] + ram {
                State::High
            } else if free < lines[0] + ram {
                State::Elevated
            } else {
                State::Normal
            }
        };
        if s.physical_free != u64::MAX {
            let level = by_lines(s.physical_free, RAM_LINES);
            if level != State::Normal {
                raise(level, why::PHYSICAL);
            }
        }
        if s.commit_free != u64::MAX {
            let level = by_lines(s.commit_free, COMMIT_LINES);
            if level != State::Normal {
                raise(level, why::COMMIT);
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

/// What the layer is doing, as counters that only grow or as sizes: for
/// the governor of load transitions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Load {
    pub(crate) now_ms: u64,
    /// Host copies of title textures made, and of them made again after
    /// they were let go, since the start.
    pub(crate) made: u64,
    pub(crate) made_again: u64,
    /// Bytes of title memory copied up (a counter someone else sets back to
    /// 0 now and then: a fall is taken as a new start).
    pub(crate) up_bytes: u64,
    /// The linear copies of title textures alive, in bytes.
    pub(crate) staging: u64,
    /// Host pipelines queued and not made yet.
    pub(crate) waiting: u64,
}

/// Whether the layer's work has just changed abruptly.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Phase {
    Calm = 0,
    /// A burst of allocation is under way.
    Burst = 1,
    /// It has ebbed; held a little longer, so that a second wave right
    /// behind the first finds the optional work still held back.
    Settling = 2,
}

/// Rates over which a look is part of a burst whatever the run did before:
/// host copies of textures made a second, bytes copied up a second, growth
/// of the staging copies a second, textures made again a second, pipelines
/// newly queued between two looks.
const BURST_MADE: f64 = 120.0;
const BURST_UP: f64 = (512 * MIB) as f64;
const BURST_STAGING: f64 = (96 * MIB) as f64;
const BURST_AGAIN: f64 = 40.0;
const BURST_QUEUED: u64 = 256;
/// How many times the run's own usual rate a rate has to be as well.
const BURST_TIMES: f64 = 4.0;
/// The burst is over when the rates have been under half of those for this
/// long; the settling after it lasts this long.
const EBB_MS: u64 = 2_000;
const SETTLE_MS: u64 = 5_000;

/// The governor of load transitions: it sees a burst of allocation (a scene
/// being streamed in, the end of a stretch that needed little: it does not
/// know which, and does not say) in the rates of what the layer itself
/// counts, and says so for as long as it lasts and a little longer. What is
/// done with that is the callers': optional work is held back and idle
/// pools are let go early ([`State::trims`]), nothing waits and nothing
/// that a draw needs is delayed.
#[derive(Debug)]
pub(crate) struct Governor {
    phase: Phase,
    since_ms: u64,
    calm_since_ms: Option<u64>,
    last: Option<Load>,
    /// The run's usual rates (made a second, bytes up a second), learned
    /// only while calm: a burst does not raise the bar it is measured by.
    usual: [f64; 2],
    pub(crate) bursts: u64,
}

impl Default for Governor {
    fn default() -> Self {
        Governor::new()
    }
}

impl Governor {
    pub(crate) const fn new() -> Governor {
        Governor { phase: Phase::Calm, since_ms: 0, calm_since_ms: None, last: None, usual: [0.0; 2], bursts: 0 }
    }

    pub(crate) fn phase(&self) -> Phase {
        self.phase
    }

    pub(crate) fn step(&mut self, load: Load) -> Phase {
        let Some(last) = self.last else {
            self.last = Some(load);
            self.since_ms = load.now_ms;
            return self.phase;
        };
        let ms = load.now_ms.saturating_sub(last.now_ms);
        // (Looks closer than 200 ms give no rate worth the name.)
        if ms < 200 {
            return self.phase;
        }
        self.last = Some(load);
        let seconds = ms as f64 / 1000.0;
        // A counter that fell was set back to 0: what it holds now came since.
        let grown = |now: u64, before: u64| if now >= before { now - before } else { now } as f64 / seconds;
        let made = grown(load.made, last.made);
        let again = grown(load.made_again, last.made_again);
        let up = grown(load.up_bytes, last.up_bytes);
        let staging = load.staging.saturating_sub(last.staging) as f64 / seconds;
        let queued = load.waiting.saturating_sub(last.waiting);
        let over = |rate: f64, floor: f64, usual: f64, share: f64| rate >= floor * share && rate >= usual * BURST_TIMES * share;
        let hot = |share: f64| {
            over(made, BURST_MADE, self.usual[0], share)
                || over(up, BURST_UP, self.usual[1], share)
                || staging >= BURST_STAGING * share
                || again >= BURST_AGAIN * share
                || queued as f64 >= BURST_QUEUED as f64 * share
        };
        let (burst, ebbed) = (hot(1.0), !hot(0.5));
        match self.phase {
            Phase::Calm => {
                if burst {
                    self.enter(Phase::Burst, load.now_ms);
                    self.bursts += 1;
                } else {
                    self.usual[0] = self.usual[0] * 0.95 + made * 0.05;
                    self.usual[1] = self.usual[1] * 0.95 + up * 0.05;
                }
            }
            Phase::Burst => {
                if !ebbed {
                    self.calm_since_ms = None;
                } else if load.now_ms.saturating_sub(*self.calm_since_ms.get_or_insert(load.now_ms)) >= EBB_MS {
                    self.enter(Phase::Settling, load.now_ms);
                }
            }
            Phase::Settling => {
                if burst {
                    // The next wave: the same burst, not another.
                    self.enter(Phase::Burst, load.now_ms);
                } else if load.now_ms.saturating_sub(self.since_ms) >= SETTLE_MS {
                    self.enter(Phase::Calm, load.now_ms);
                }
            }
        }
        self.phase
    }

    fn enter(&mut self, phase: Phase, now_ms: u64) {
        self.phase = phase;
        self.since_ms = now_ms;
        self.calm_since_ms = None;
    }
}

static GOVERNOR: Mutex<Governor> = Mutex::new(Governor::new());
/// The governor's phase and the controller's reasons as of the last look.
static PHASE: AtomicU8 = AtomicU8::new(Phase::Calm as u8);
static WHY: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// Bursts seen since the start.
pub(crate) static BURSTS: AtomicU64 = AtomicU64::new(0);

/// Whether a burst of allocation is under way or just over.
pub(crate) fn burst() -> bool {
    PHASE.load(Ordering::Relaxed) != Phase::Calm as u8
}

/// The reasons of the state as of the last look ([`why`]).
pub(crate) fn reasons() -> u32 {
    WHY.load(Ordering::Relaxed)
}

/// Whether the sweep's trims are asked for now ([`State::trims`]).
pub(crate) fn trims() -> bool {
    current().trims(reasons(), burst())
}

/// The governor's look, from the engine's thread.
pub(crate) fn load(load: Load) -> Phase {
    let mut governor = GOVERNOR.lock().unwrap_or_else(|e| e.into_inner());
    let before = governor.phase();
    let phase = governor.step(load);
    PHASE.store(phase as u8, Ordering::Relaxed);
    if phase != before {
        if phase == Phase::Burst && before == Phase::Calm {
            BURSTS.fetch_add(1, Ordering::Relaxed);
        }
        tracing::info!(from = ?before, to = ?phase, state = current().name(), acts = super::modules().budget, "AMRE: load transition");
    }
    phase
}

/// How long the engine's thread waits between looks: a quarter of a second
/// while memory is short or a burst is under way, a second otherwise.
pub(crate) fn look_every_ms() -> u32 {
    if burst() || current() >= State::High { 250 } else { 1000 }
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
    WHY.store(controller.why(), Ordering::Relaxed);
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
                let result = unsafe { WaitForSingleObject(event, super::look_every_ms()) };
                if result == WAIT_FAILED {
                    listen = false;
                    tracing::warn!("AMRE: budget notification wait failed; using polling");
                }
                result == WAIT_OBJECT_0
            } else {
                std::thread::park_timeout(std::time::Duration::from_millis(u64::from(super::look_every_ms())));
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
    fn the_card_alone_is_elevated_over_95_percent_and_high_over_its_budget() {
        for (used, state) in [(6800, State::Normal), (6850, State::Elevated), (7200, State::Elevated), (7210, State::High), (9000, State::High)] {
            let mut c = Controller::new();
            assert_eq!(c.step(card(0, used, 7200)), state, "{used} MiB of 7200");
        }
    }

    #[test]
    fn the_pcs_memory_has_its_three_lines() {
        // Free memory: under 4 GiB elevated, under 2 high, under 1 critical.
        for (free_mib, state) in [(4200, State::Normal), (3900, State::Elevated), (1900, State::High), (900, State::Critical)] {
            let mut c = Controller::new();
            let mut s = card(0, 3000, 7200);
            s.physical_free = free_mib * MIB;
            assert_eq!(c.step(s), state, "{free_mib} MiB free");
            assert_ne!(c.why() & why::PHYSICAL != 0, state == State::Normal);
        }
        // Commit: under 6 GiB elevated, under 3 high, under 1.5 critical.
        for (commit_mib, state) in [(6200, State::Normal), (5900, State::Elevated), (2900, State::High), (1400, State::Critical)] {
            let mut c = Controller::new();
            let mut s = card(0, 3000, 7200);
            s.commit_free = commit_mib * MIB;
            assert_eq!(c.step(s), state, "{commit_mib} MiB of commit");
        }
        // Readings Windows did not give press nothing.
        let mut c = Controller::new();
        let mut s = card(0, 3000, 7200);
        s.physical_free = u64::MAX;
        s.commit_free = u64::MAX;
        assert_eq!(c.step(s), State::Normal);
    }

    /// The first session's two captures: 1.4 GiB free with 1.7 GiB of commit
    /// and the card over its budget, then 0.9 and 1.2.
    #[test]
    fn the_first_sessions_readings_are_high_and_then_critical() {
        let mut c = Controller::new();
        let mut s = card(0, 7270, 6860);
        (s.physical_free, s.commit_free) = (1434 * MIB, 1740 * MIB);
        assert_eq!(c.step(s), State::High);
        assert_eq!(c.why() & (why::CARD | why::PHYSICAL | why::COMMIT), why::CARD | why::PHYSICAL | why::COMMIT);
        (s.now_ms, s.physical_free, s.commit_free) = (1000, 920 * MIB, 1230 * MIB);
        assert_eq!(c.step(s), State::Critical);
    }

    #[test]
    fn one_calm_sample_does_not_bring_it_down() {
        let mut c = Controller::new();
        assert_eq!(c.step(card(0, 7300, 7200)), State::High);
        assert_eq!(c.step(card(1000, 5000, 7200)), State::High);
        assert_eq!(c.step(card(2000, 5000, 7200)), State::High);
        // Dwelt: down, but by way of RECOVERY, and that lasts its time.
        assert_eq!(c.step(card(3000, 5000, 7200)), State::Recovery);
        assert_eq!(c.step(card(7000, 5000, 7200)), State::Recovery);
        assert_eq!(c.step(card(8000, 5000, 7200)), State::Normal);
    }

    #[test]
    fn readings_around_a_line_do_not_flip_the_state() {
        // 95% is the ELEVATED line; the way down needs under 92%.
        let mut c = Controller::new();
        assert_eq!(c.step(card(0, 6860, 7200)), State::Elevated);
        let mut changes = 0;
        let mut was = c.state();
        for i in 1..120 {
            // 94.4% and 95.4% in turns: either side of the line.
            let used = if i % 2 == 0 { 6870 } else { 6800 };
            let now = c.step(card(i * 1000, used, 7200));
            if now != was {
                changes += 1;
                was = now;
            }
        }
        assert_eq!(changes, 0, "the state flipped around its line");
        assert_eq!(hold(&mut c, 200_000, 2, 6000, 7200), State::Normal);
        // The same around the PC's 4 GiB line.
        let mut c = Controller::new();
        let mut s = card(0, 3000, 7200);
        let mut changes = 0;
        for i in 0..120u64 {
            s.now_ms = i * 1000;
            s.physical_free = if i % 2 == 0 { 3900 * MIB } else { 4300 * MIB };
            let before = c.state();
            if c.step(s) != before {
                changes += 1;
            }
        }
        assert_eq!(changes, 1, "up once, and not down while the readings stay within the margin");
    }

    #[test]
    fn recovery_goes_up_again_at_once() {
        let mut c = Controller::new();
        c.step(card(0, 7300, 7200));
        assert_eq!(hold(&mut c, 1000, 4, 5000, 7200), State::Recovery);
        assert_eq!(c.step(card(6000, 7300, 7200)), State::High);
    }

    #[test]
    fn a_cut_of_the_budget_is_high_at_once() {
        let mut c = Controller::new();
        assert_eq!(hold(&mut c, 0, 5, 6500, 7200), State::Normal);
        // The system takes 400 MiB of the budget: the same use is 95.6% of it.
        assert_eq!(c.step(card(5000, 6500, 6800)), State::High);
        assert_eq!(c.cuts, 1);
        assert_ne!(c.why() & why::CUT, 0);
        // A cut that leaves the use far from the budget changes nothing.
        let mut c = Controller::new();
        hold(&mut c, 0, 5, 3000, 7200);
        assert_eq!(c.step(card(5000, 3000, 6800)), State::Normal);
        // And a budget that grows back is no cut.
        let mut c = Controller::new();
        hold(&mut c, 0, 3, 6300, 6800);
        c.step(card(3000, 6300, 7200));
        assert_eq!(c.cuts, 0);
    }

    #[test]
    fn fast_growth_is_slowed_before_the_budget() {
        let mut c = Controller::new();
        assert_eq!(hold(&mut c, 0, 3, 6000, 7200), State::Normal);
        // 400 MiB a second from there: three seconds on it would be past the budget.
        let mut state = State::Normal;
        for i in 0..2u64 {
            state = c.step(card(3000 + i * 1000, 6000 + (i + 1) * 400, 7200));
            if state != State::Normal {
                break;
            }
        }
        assert!(state >= State::Elevated, "growth towards the budget was not seen");
        assert_ne!(c.why() & (why::GROWTH | why::CARD), 0);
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
        // 93.5%: under ELEVATED's line by itself.
        let mut s = card(0, 6732, 7200);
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
        assert_eq!(c.step(sample), State::High);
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
                c.step(card(t, 7300, 7200));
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

    #[test]
    fn idle_pools_go_early_when_it_is_the_pcs_memory_or_a_burst() {
        // The card near its line, alone: optional work waits, nothing is let go yet.
        assert!(!State::Elevated.trims(why::CARD, false));
        assert!(!State::Elevated.trims(why::CARD | why::GROWTH | why::COMPILING, false));
        // The PC's memory or its commit running out: idle pools go at ELEVATED already.
        assert!(State::Elevated.trims(why::PHYSICAL, false));
        assert!(State::Elevated.trims(why::CARD | why::COMMIT, false));
        // A burst with the card near its line as well.
        assert!(State::Elevated.trims(why::CARD, true));
        // From HIGH on always; never while nothing presses, burst or not.
        assert!(State::High.trims(0, false) && State::Critical.trims(0, false));
        assert!(!State::Normal.trims(why::PHYSICAL, true) && !State::Recovery.trims(0, true));
        assert!(State::Elevated.holds_speculation() && !State::Recovery.holds_speculation());
    }

    fn at(now_ms: u64, made: u64, up_mib: u64, staging_mib: u64) -> Load {
        Load { now_ms, made, up_bytes: up_mib * MIB, staging: staging_mib * MIB, ..Load::default() }
    }

    /// A minute of steady play: 20 textures and 60 MiB up a second.
    fn steady(g: &mut Governor, from_ms: u64, seconds: u64, made: &mut u64, up: &mut u64) -> u64 {
        let mut t = from_ms;
        for _ in 0..seconds {
            *made += 20;
            *up += 60;
            g.step(at(t, *made, *up, 200));
            t += 1000;
        }
        t
    }

    #[test]
    fn steady_play_is_no_burst() {
        let mut g = Governor::new();
        let (mut made, mut up) = (0, 0);
        steady(&mut g, 0, 120, &mut made, &mut up);
        assert_eq!((g.phase(), g.bursts), (Phase::Calm, 0));
    }

    /// What the end of a stretch that needed little looks like from here:
    /// seconds of almost nothing, then thousands of textures and gigabytes.
    #[test]
    fn an_abrupt_change_of_load_is_a_burst_until_it_has_ebbed_and_settled() {
        let mut g = Governor::new();
        let (mut made, mut up) = (0, 0);
        let mut t = steady(&mut g, 0, 30, &mut made, &mut up);
        // Quiet: two textures a second.
        for _ in 0..20 {
            made += 2;
            g.step(at(t, made, up, 200));
            t += 1000;
        }
        assert_eq!(g.phase(), Phase::Calm);
        // The world comes in: 900 textures and 1.5 GiB a second, staging growing.
        let mut staging = 200;
        for i in 0..6 {
            made += 900;
            up += 1536;
            staging += 150;
            assert_eq!(g.step(at(t, made, up, staging)), Phase::Burst, "second {i} of the burst");
            t += 1000;
        }
        assert_eq!(g.bursts, 1);
        // It ebbs: still a burst for two seconds, then settling for five, then calm.
        let mut phases = Vec::new();
        for _ in 0..10 {
            made += 20;
            up += 60;
            phases.push(g.step(at(t, made, up, staging)));
            t += 1000;
        }
        assert_eq!(&phases[..2], [Phase::Burst; 2]);
        assert_eq!(phases[2], Phase::Settling);
        assert_eq!(phases[6], Phase::Settling);
        assert_eq!(phases[9], Phase::Calm);
        assert_eq!(g.bursts, 1);
    }

    #[test]
    fn a_second_wave_while_settling_is_the_same_burst() {
        let mut g = Governor::new();
        let (mut made, mut up) = (0, 0);
        let mut t = steady(&mut g, 0, 30, &mut made, &mut up);
        for wave in 0..2 {
            for _ in 0..3 {
                made += 800;
                g.step(at(t, made, up, 200));
                t += 1000;
            }
            for _ in 0..4 {
                made += 10;
                g.step(at(t, made, up, 200));
                t += 1000;
            }
            assert_eq!(g.phase(), Phase::Settling, "after wave {wave}");
        }
        assert_eq!(g.bursts, 1);
    }

    #[test]
    fn a_run_that_is_always_busy_is_not_always_a_burst() {
        // 100 textures a second all the time is this run's usual rate: only
        // several times that, and over the floor, is a burst.
        let mut g = Governor::new();
        let mut made = 0;
        let mut t = 0;
        for _ in 0..120 {
            made += 100;
            g.step(at(t, made, 0, 200));
            t += 1000;
        }
        assert_eq!(g.bursts, 0);
        made += 150;
        assert_eq!(g.step(at(t, made, 0, 200)), Phase::Calm);
        made += 600;
        assert_eq!(g.step(at(t + 1000, made, 0, 200)), Phase::Burst);
    }

    #[test]
    fn each_sign_alone_can_start_a_burst_and_a_reset_counter_does_not() {
        let quiet = |g: &mut Governor| {
            for i in 0..10u64 {
                g.step(Load { now_ms: i * 1000, made: i, up_bytes: 500 * MIB, staging: 100 * MIB, ..Load::default() });
            }
        };
        let base = Load { now_ms: 10_000, made: 10, up_bytes: 500 * MIB, staging: 100 * MIB, ..Load::default() };
        for (name, load) in [
            ("staging", Load { staging: 300 * MIB, ..base }),
            ("made again", Load { made_again: 60, ..base }),
            ("pipelines queued", Load { waiting: 400, ..base }),
            ("uploads", Load { up_bytes: 1300 * MIB, ..base }),
        ] {
            let mut g = Governor::new();
            quiet(&mut g);
            assert_eq!(g.step(load), Phase::Burst, "{name}");
        }
        // The upload counter set back to 0 by the frame-rate line: what it
        // holds now is what came since, not a jump from where it was.
        let mut g = Governor::new();
        quiet(&mut g);
        assert_eq!(g.step(Load { up_bytes: 40 * MIB, ..base }), Phase::Calm);
        // Staging that shrinks, pipelines that get made: never a burst.
        assert_eq!(g.step(Load { now_ms: 11_000, staging: 0, ..base }), Phase::Calm);
    }

    #[test]
    fn looks_too_close_together_are_not_judged() {
        let mut g = Governor::new();
        g.step(at(0, 0, 0, 0));
        // 50 textures in 20 ms is 2500 a second by arithmetic, and nothing in fact.
        assert_eq!(g.step(at(20, 50, 0, 0)), Phase::Calm);
        assert_eq!(g.bursts, 0);
    }
}
