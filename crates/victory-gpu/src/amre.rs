//! AMRE, the Adaptive Memory & Resource Engine (local experiment, not
//! upstream): one place that looks at the card's budget, the PC's memory and
//! what the layer's own mechanisms already count, and coordinates them.
//!
//! It adds no second memory manager. What frees, trims, admits and retires
//! is what did before (`host.rs` `sweep`, `residency.rs`, `resource.rs`
//! `room`, `pool.rs`); AMRE reads their counters ([`telemetry`]), keeps a
//! record of the host objects it is told of ([`ledger`]), turns the budget
//! and the PC's memory into one pressure state ([`budget`]) and, in the
//! adaptive mode only, limits optional texture prefetch during pressure.
//!
//! `VICTORY_AMRE` is read once, like every switch of this crate:
//! - unset or `0`: off. No thread, no file, no counter is touched; every
//!   call in here returns at its first load of a `OnceLock`.
//! - `observe`: counters, ledger, the pressure state and what it *would*
//!   do are computed and written down; no decision of the layer changes.
//! - `adaptive`: as `observe`, and the modules below act.
//!
//! The modules, each `VICTORY_AMRE_<NAME>=0|1` (read once; they only act
//! in the adaptive mode):
//! - `BUDGET` (default 0): limits optional texture prefetch during pressure.
//! - DETILE, TRANSFER and CACHE are held out of runtime pending coherence work.
//! - `PREDICT` (default 0, observational either way): [`predict`].
//! - `VAULT` (default 0; v0.3): the file-backed store's limit and its cold
//!   tier ([`vault`]). It acts on the CPU mirrors `VICTORY_CARD_CPU_FILE=1`
//!   puts in files and on nothing else.
//! - `STAGING` (default 0; v0.3): while memory is short and no burst of
//!   loading is under way, spare send memory is kept by a shorter window
//!   of what submissions used ([`staging_window`]).
//!
//! `VICTORY_AMRE_LOG_DIR=<folder outside every source tree>`: a JSONL file
//! of numbers there, one line a second ([`telemetry`]). Without it nothing
//! is written.

pub(crate) mod budget;
#[cfg(test)]
pub(crate) mod cache;
pub(crate) mod ledger;
pub(crate) mod predict;
pub(crate) mod telemetry;
pub(crate) mod texqueue;
pub(crate) mod vault;
pub(crate) mod texplan;

use std::sync::OnceLock;

/// What `VICTORY_AMRE` asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    Off,
    Observe,
    Adaptive,
}

impl Mode {
    /// The mode a value of `VICTORY_AMRE` names. Anything not known is off:
    /// a typo must not switch an experiment on.
    pub(crate) fn parse(value: Option<&str>) -> Mode {
        match value.map(str::trim) {
            Some(v) if v.eq_ignore_ascii_case("observe") => Mode::Observe,
            Some(v) if v.eq_ignore_ascii_case("adaptive") => Mode::Adaptive,
            _ => Mode::Off,
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Mode::Off => "off",
            Mode::Observe => "observe",
            Mode::Adaptive => "adaptive",
        }
    }
}

/// The modules of the adaptive mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Modules {
    pub(crate) budget: bool,
    pub(crate) transfer: bool,
    pub(crate) detile: bool,
    pub(crate) cache: bool,
    pub(crate) predict: bool,
    pub(crate) vault: bool,
    pub(crate) staging: bool,
    pub(crate) pools: bool,
}

impl Modules {
    /// Only explicitly enabled policy can act. Keep the texture experiments
    /// out of the runtime until their snapshot and identity contracts hold.
    pub(crate) fn resolve(mode: Mode, get: impl Fn(&str) -> Option<String>) -> Modules {
        let asked = |name: &str, default: bool| match get(name).as_deref().map(str::trim) {
            Some("1") => true,
            Some("0") => false,
            _ => default,
        };
        let adaptive = mode == Mode::Adaptive;
        Modules {
            budget: adaptive && asked("VICTORY_AMRE_BUDGET", false),
            detile: false,
            transfer: false,
            cache: false,
            predict: mode != Mode::Off && asked("VICTORY_AMRE_PREDICT", false),
            vault: adaptive && asked("VICTORY_AMRE_VAULT", false),
            staging: adaptive && asked("VICTORY_AMRE_STAGING", false),
            pools: adaptive && asked("VICTORY_AMRE_POOLS", false),
        }
    }
}

struct Settings {
    mode: Mode,
    modules: Modules,
}

fn settings() -> &'static Settings {
    static SETTINGS: OnceLock<Settings> = OnceLock::new();
    SETTINGS.get_or_init(|| {
        let mode = Mode::parse(std::env::var("VICTORY_AMRE").ok().as_deref());
        let modules = Modules::resolve(mode, |name| std::env::var(name).ok());
        if mode != Mode::Off {
            tracing::info!(
                mode = mode.name(),
                budget = modules.budget,
                detile = modules.detile,
                transfer = modules.transfer,
                cache = modules.cache,
                predict = modules.predict,
                vault = modules.vault,
                staging = modules.staging,
                pools = modules.pools,
                asked_mode = std::env::var("VICTORY_AMRE").unwrap_or_default().trim(),
                asked_budget = std::env::var("VICTORY_AMRE_BUDGET").unwrap_or_default().trim(),
                telemetry_file = std::env::var_os("VICTORY_AMRE_LOG_DIR").is_some_and(|v| !v.is_empty()),
                "AMRE (VICTORY_AMRE): the experimental memory and resource engine is on"
            );
        }
        Settings { mode, modules }
    })
}

pub(crate) fn mode() -> Mode {
    settings().mode
}

/// Whether anything of AMRE runs at all (observe or adaptive).
pub(crate) fn observing() -> bool {
    settings().mode != Mode::Off
}

pub(crate) fn modules() -> Modules {
    settings().modules
}

/// Once a second, from the submission sweep (`host.rs` `sweep`): starts the
/// engine's own thread at the first call. Nothing else is done on the
/// caller's thread.
pub(crate) fn tick() {
    if !observing() {
        return;
    }
    static STARTED: std::sync::Once = std::sync::Once::new();
    STARTED.call_once(budget::notify::start);
}

/// Whether work that only pays off later (the texture prefetch, buffers
/// made ahead) is held back: from [`budget::State::Elevated`] on, and while
/// a burst of allocation is under way ([`budget::Governor`]).
pub(crate) fn speculation_held() -> bool {
    settings().modules.budget && (budget::current().holds_speculation() || budget::burst())
}

/// Whether the sweep does its trims of idle pools now although
/// `residency.rs` does not yet call the PC's memory short
/// ([`budget::State::trims`]). The trims are the sweep's own, of what is
/// idle; nothing a list, a descriptor or a pending submission names is
/// touched by them, and nothing of the budget the layer reads changes.
pub(crate) fn trims_asked() -> bool {
    settings().modules.budget && budget::trims()
}

/// The window of sweeps (one a second) whose use spare send memory is kept
/// by under pressure (`host/send.rs` `trim`), of `full` (the layer's own,
/// ten by default). With the staging module on it is shorter while the
/// PC's memory is short: half in [`budget::State::High`], three sweeps in
/// [`budget::State::Critical`]. Never during a burst of loading or while it
/// settles, when what the last seconds used is about to be used again, and
/// never under three: what a frame sends is made again within frames when
/// it goes, so a window under the busiest frames' spacing only churns.
pub(crate) fn staging_window(full: usize) -> usize {
    if !settings().modules.staging {
        return full;
    }
    staging_window_for(full, budget::current(), budget::burst())
}

/// [`staging_window`]'s rule, pure.
pub(crate) fn staging_window_for(full: usize, state: budget::State, burst: bool) -> usize {
    if burst {
        return full;
    }
    match state {
        budget::State::Critical => full.min(3),
        budget::State::High => full.min((full / 2).max(3)),
        _ => full,
    }
}

/// The size of a block the pools of CPU buffers (`pool.rs`: uploads and
/// shared memory, pieces of 4 MiB at most) make next, with the pools module
/// on (`VICTORY_AMRE_POOLS`); `None` with it off, when the layer's own size
/// stands. `limited`: a PC of 32 GiB of RAM or less.
pub(crate) fn pool_block(limited: bool) -> Option<u64> {
    settings().modules.pools.then(|| pool_block_for(budget::current(), limited))
}

/// [`pool_block`]'s rule, pure. A block stays whole while one buffer in it
/// is alive, so after a burst of loading a pool holds far more than its
/// buffers: measured on a fixed sequence of 4000 buffers of which a tenth
/// outlive the burst (`pool.rs`, `block_sizes_compared_for_cpu_buffers`),
/// 4224 MB held for 440 MB in use with 64 MiB blocks, 3840 with 32, 2976
/// with 16, 2000 with 8, for 66, 132, 264 and 529 blocks made. Smaller
/// blocks cost that many more allocations, each a call into the driver, so
/// the size follows what memory is worth at the time: 8 MiB while the PC's
/// memory is short, 16 MiB otherwise on a PC of 32 GiB or less (what
/// upstream's pull request 4737 chose for such PCs), 32 MiB on a larger
/// one. Blocks already made keep their size; only the next one differs.
pub(crate) fn pool_block_for(state: budget::State, limited: bool) -> u64 {
    const MIB: u64 = 1 << 20;
    match state {
        budget::State::Elevated | budget::State::High | budget::State::Critical => 8 * MIB,
        _ if limited => 16 * MIB,
        _ => 32 * MIB,
    }
}

/// The engine's thread, each look: the vault's pass ([`vault::pass`]). It
/// takes idle mirrors out of the working set only with the vault module on,
/// the PC's memory short ([`budget::State::High`] and up) and no burst of
/// loading under way; otherwise it only measures.
pub(crate) fn vault_pass() {
    let acts = settings().modules.vault && budget::current() >= budget::State::High && !budget::burst();
    vault::pass(acts);
}

/// `host.rs` `sweep`: its trims gave back `bytes` of scratch and upload
/// memory (what its own counters fell by). `early`: they ran because AMRE
/// asked, before the layer's own rule would have.
pub(crate) fn reclaimed(bytes: u64, early: bool) {
    if !observing() {
        return;
    }
    telemetry::add(telemetry::T::Reclaimed, bytes);
    telemetry::add(telemetry::T::Trims, 1);
    if early {
        telemetry::add(telemetry::T::ReclaimedEarly, bytes);
        telemetry::add(telemetry::T::TrimsEarly, 1);
    }
}

/// `resource.rs` `let_go_idle`: whether the idle host copy of the title
/// texture at `address` (`bytes` of the card's memory) stays this time. Only
/// one that keeps being let go and made again within seconds, only while
/// nothing presses and no burst is under way, and only up to a small sum
/// ([`predict::Predictor::keep`]): what it saves is the upload and the
/// detile of a texture that is wanted again at once.
pub(crate) fn keeps_idle(address: usize, bytes: u64) -> bool {
    if !settings().modules.budget || budget::current() != budget::State::Normal || budget::burst() {
        return false;
    }
    predict::keep(address, bytes)
}

/// What `flags` (a host texture's `D3D12_RESOURCE_FLAGS`) make of it in the
/// ledger: a target (render target, depth, or written by shaders: 1, 2, 4)
/// or a copy of a texture the title fills.
fn texture_category(flags: u32) -> ledger::Category {
    if flags & 0x7 != 0 { ledger::Category::Target } else { ledger::Category::TitleTexture }
}

/// `resource.rs`: title texture `address` got a host copy (`serial`: the
/// copy's own number, never given twice). `own_memory`: not an alias of
/// the transient targets' pages nor a texture given its tiles on demand,
/// whose memory other counts hold.
pub(crate) fn texture_made(serial: u64, flags: u32, bytes: u64, own_memory: bool, address: usize) {
    if !observing() {
        return;
    }
    let category = texture_category(flags);
    ledger::global().register(
        serial,
        ledger::New {
            category,
            logical: bytes,
            committed: bytes,
            place: ledger::Place::Card,
            backing: if own_memory { ledger::Backing::Committed } else { ledger::Backing::Reserved },
            rebuild: if category == ledger::Category::Target { ledger::Rebuild::No } else { ledger::Rebuild::FromTitle },
            priority: u8::from(category == ledger::Category::Target),
        },
        crate::frame::current(),
    );
    predict::made_again(address);
}

/// `resource.rs`: the sweep let that host copy go. It is memory until the
/// submissions that may use it have finished and its last holder drops it.
pub(crate) fn texture_let_go(serial: u64, flags: u32, bytes: u64, address: usize) {
    texture_retiring(serial, flags);
    predict::let_go(address, bytes);
}

/// A registered host copy can outlive the title resource that owned it.
pub(crate) fn texture_retiring(serial: u64, flags: u32) {
    if !observing() {
        return;
    }
    let until = crate::host::submissions().0.saturating_add(crate::queue::queued());
    ledger::global().retire(texture_category(flags), serial, 1, until);
}

/// `resource.rs`: the host copy is dropped.
pub(crate) fn texture_dropped(serial: u64, flags: u32) {
    if !observing() {
        return;
    }
    let category = texture_category(flags);
    // (Twins and other host textures no title texture owns are in no record.)
    if ledger::global().get(category, serial).is_some() {
        ledger::global().release(category, serial, 1);
    }
}

/// `texture.rs`: a list samples the title texture whose host copy is `serial`.
pub(crate) fn texture_used(serial: u64) {
    if !observing() {
        return;
    }
    ledger::global().used(ledger::Category::TitleTexture, serial, crate::frame::current(), crate::host::submissions().0);
}

/// `texture.rs`: its memory was found written and detiled again.
pub(crate) fn texture_written(serial: u64) {
    if !observing() {
        return;
    }
    ledger::global().cpu_wrote(ledger::Category::TitleTexture, serial, crate::frame::current());
}

/// `texture.rs`: a list recorded the upload that brings the host copy up to date.
pub(crate) fn texture_uploaded(serial: u64) {
    if !observing() {
        return;
    }
    ledger::global().settled(ledger::Category::TitleTexture, serial);
}

/// The lines the F3 panel adds while AMRE is on (none when it is off).
pub(crate) fn panel_lines() -> Vec<String> {
    if !observing() {
        return Vec::new();
    }
    telemetry::panel_lines(mode(), modules()).to_vec()
}

/// How many lines [`panel_lines`] gives: the panel's box is made that much taller.
pub(crate) const PANEL_LINES: u32 = 9;

/// The memory profile `victory play` applied (`VICTORY_AMRE_PROFILE`: F1,
/// AMRE: MEMORY PROFILE), for the panel; `CUSTOM` when the switches were
/// set some other way. The engine reads the switches, not this name.
pub(crate) fn profile() -> &'static str {
    static NAME: OnceLock<&'static str> = OnceLock::new();
    NAME.get_or_init(|| match std::env::var("VICTORY_AMRE_PROFILE").as_deref().map(str::trim) {
        Ok("compatible") => "COMPATIBLE",
        Ok("balanced") => "BALANCED",
        Ok("experimental") => "EXPERIMENTAL",
        _ => "CUSTOM",
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn none(_: &str) -> Option<String> {
        None
    }

    /// The tests run with `VICTORY_AMRE` unset, as a run without AMRE does:
    /// every door the layer's files call must then be shut, so that the
    /// layer does what it did before AMRE existed.
    #[test]
    fn with_the_switch_unset_every_door_is_shut() {
        if std::env::var_os("VICTORY_AMRE").is_some() {
            return;
        }
        assert_eq!(mode(), Mode::Off);
        assert!(!observing());
        let m = modules();
        assert!(!m.budget && !m.detile && !m.transfer && !m.cache && !m.predict && !m.vault && !m.staging && !m.pools);
        assert_eq!(staging_window(10), 10);
        assert!(!speculation_held());
        assert!(panel_lines().is_empty());
        assert!(!trims_asked() && !speculation_held() && !keeps_idle(0x1234_0000, 1 << 20));
        reclaimed(1 << 30, true);
        assert_eq!(telemetry::panel_lines(Mode::Off, m)[0], "AMRE: OFF  PROFILE CUSTOM");
        // The ledger and the predictor are told nothing.
        let before = (ledger::global().totals(), predict::global().stats());
        texture_made(u64::MAX - 3, 0, 1 << 20, true, 0x1234_0000);
        texture_used(u64::MAX - 3);
        texture_written(u64::MAX - 3);
        texture_uploaded(u64::MAX - 3);
        texture_let_go(u64::MAX - 3, 0, 1 << 20, 0x1234_0000);
        texture_dropped(u64::MAX - 3, 0);
        telemetry::allocation_refused(-1);
        assert_eq!((ledger::global().totals(), predict::global().stats()), before);
        // And no thread is started.
        tick();
    }

    /// On the PC's real card (skipped where the tests have none): with AMRE
    /// off the budget the layer reads is the system's own, the system takes
    /// the registration for budget notices on the adapter the device is on
    /// and lets it go again, and a look of the engine runs through every
    /// counter it reads.
    #[test]
    fn on_the_real_adapter_the_budget_is_the_systems_and_the_notice_registers() {
        use windows::Win32::Foundation::CloseHandle;
        use windows::Win32::System::Threading::CreateEventW;
        let Some(host) = crate::host::host() else { return };
        let Some([own, _shared]) = host.video_memory_groups() else { return };
        if std::env::var_os("VICTORY_AMRE").is_none() && std::env::var_os("VICTORY_VRAM_BUDGET_MB").is_none() {
            let [budget, ..] = host.video_memory().unwrap();
            // (The system may move the budget between the two askings: by
            // little, on a PC that runs tests.)
            assert!(budget.abs_diff(own[0]) < (512 << 20), "the budget read {budget} is not the system's {}", own[0]);
        }
        // SAFETY: an unnamed event of our own, closed below.
        let event = unsafe { CreateEventW(None, false, false, None) }.unwrap();
        let cookie = host.budget_notice(event);
        if let Some(cookie) = cookie {
            host.budget_notice_end(cookie);
        }
        // SAFETY: registered with nothing any more.
        unsafe { CloseHandle(event) }.unwrap();
        assert!(cookie.is_some(), "the system refused the budget notice on a real adapter");
        println!("budget notice registered on the real adapter; the card's budget {} MiB, in use {} MiB", own[0] >> 20, own[1] >> 20);
        // A look: the controller's step and the line (written nowhere:
        // no folder is named in the tests).
        telemetry::look(false);
        telemetry::look(true);
        assert!(budget::LOOKS[0].load(std::sync::atomic::Ordering::Relaxed) >= 2);
    }

    #[test]
    fn only_the_two_known_words_switch_it_on() {
        assert_eq!(Mode::parse(None), Mode::Off);
        assert_eq!(Mode::parse(Some("0")), Mode::Off);
        assert_eq!(Mode::parse(Some("1")), Mode::Off);
        assert_eq!(Mode::parse(Some("")), Mode::Off);
        assert_eq!(Mode::parse(Some("adaptve")), Mode::Off);
        assert_eq!(Mode::parse(Some("observe")), Mode::Observe);
        assert_eq!(Mode::parse(Some(" Observe ")), Mode::Observe);
        assert_eq!(Mode::parse(Some("ADAPTIVE")), Mode::Adaptive);
    }

    #[test]
    fn off_and_observe_have_no_acting_module() {
        let all_on = |_: &str| Some("1".to_owned());
        for mode in [Mode::Off, Mode::Observe] {
            let m = Modules::resolve(mode, all_on);
            assert!(!m.budget && !m.transfer && !m.detile && !m.cache, "{mode:?} acts: {m:?}");
        }
        assert!(!Modules::resolve(Mode::Off, all_on).predict);
        // The predictor only records and recommends: observe may run it.
        assert!(Modules::resolve(Mode::Observe, all_on).predict);
    }

    #[test]
    fn adaptive_requires_explicit_opt_in_and_cannot_activate_texture_experiments() {
        let defaults = Modules::resolve(Mode::Adaptive, none);
        assert_eq!(defaults, Modules { budget: false, transfer: false, detile: false, cache: false, predict: false, vault: false, staging: false, pools: false });
        let enabled = Modules::resolve(Mode::Adaptive, |_| Some("1".to_owned()));
        assert_eq!(enabled, Modules { budget: true, predict: true, vault: true, staging: true, pools: true, ..defaults });
        let observe = Modules::resolve(Mode::Observe, |_| Some("1".to_owned()));
        assert!(!observe.vault && !observe.staging && !observe.pools, "only the adaptive mode acts");
        assert!(!Modules::resolve(Mode::Adaptive, |_| Some("typo".to_owned())).budget);
    }

    #[test]
    fn the_staging_window_narrows_only_under_pressure_without_a_burst() {
        use budget::State::*;
        for state in [Normal, Recovery, Elevated] {
            assert_eq!(staging_window_for(10, state, false), 10, "{state:?}");
        }
        assert_eq!(staging_window_for(10, High, false), 5);
        assert_eq!(staging_window_for(10, Critical, false), 3);
        for state in [High, Critical] {
            assert_eq!(staging_window_for(10, state, true), 10, "a burst keeps the whole window");
        }
        // Never under three sweeps, never over the layer's own, and 0 (no window) stays 0.
        assert_eq!(staging_window_for(4, High, false), 3);
        assert_eq!(staging_window_for(2, Critical, false), 2);
        assert_eq!(staging_window_for(0, Critical, false), 0);
    }
    /// The pools' blocks are smaller while memory is short, and never under
    /// twice the largest piece a pool of CPU buffers takes (4 MiB).
    #[test]
    fn pool_blocks_follow_the_state_and_the_pc() {
        use budget::State::*;
        const MIB: u64 = 1 << 20;
        assert_eq!(pool_block_for(Normal, true), 16 * MIB);
        assert_eq!(pool_block_for(Recovery, true), 16 * MIB);
        assert_eq!(pool_block_for(Normal, false), 32 * MIB);
        for state in [Elevated, High, Critical] {
            assert_eq!(pool_block_for(state, true), 8 * MIB);
            assert_eq!(pool_block_for(state, false), 8 * MIB);
        }
        // With the module off (the tests' state) the layer's size stands.
        if std::env::var_os("VICTORY_AMRE").is_none() {
            assert_eq!(pool_block(true), None);
        }
    }

}
