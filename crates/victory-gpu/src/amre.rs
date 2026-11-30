//! AMRE, the Adaptive Memory & Resource Engine (local experiment, not
//! upstream): one place that looks at the card's budget, the PC's memory and
//! what the layer's own mechanisms already count, and coordinates them.
//!
//! It adds no second memory manager. What frees, trims, admits and retires
//! is what did before (`host.rs` `sweep`, `residency.rs`, `resource.rs`
//! `room`, `pool.rs`); AMRE reads their counters ([`telemetry`]), keeps a
//! record of the host objects it is told of ([`ledger`]), turns the budget
//! and the PC's memory into one pressure state ([`budget`]) and, in the
//! adaptive mode only, feeds that state back through two existing doors:
//! the budget every admission line is computed from
//! (`Host::video_memory`) and the sweep's "pressured" trims.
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
//! - `BUDGET` (default 1): the pressure state lowers the budget the layer
//!   sees and asks the sweep for its pressured trims.
//! - `DETILE` (default 0): a texture in write-watched memory is detiled
//!   subresource by subresource, only those with written pages
//!   ([`texplan`]).
//! - `TRANSFER` (default 0): with `DETILE`, only the written
//!   subresources' bytes are read out of title memory.
//! - `CACHE` (default 0): detiled bytes kept in memory by content
//!   ([`cache`]); nothing on disk.
//! - `PREDICT` (default 0, observational either way): [`predict`].
//!
//! `VICTORY_AMRE_LOG_DIR=<folder outside every source tree>`: a JSONL file
//! of numbers there, one line a second ([`telemetry`]). Without it nothing
//! is written.

pub(crate) mod budget;
pub(crate) mod cache;
pub(crate) mod ledger;
pub(crate) mod predict;
pub(crate) mod telemetry;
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
}

impl Modules {
    /// The modules a mode and the module switches give. Only the adaptive
    /// mode has any; `TRANSFER` needs `DETILE` (it reads what `DETILE` is
    /// about to detile, and nothing else).
    pub(crate) fn resolve(mode: Mode, get: impl Fn(&str) -> Option<String>) -> Modules {
        let asked = |name: &str, default: bool| match get(name).as_deref().map(str::trim) {
            Some("1") => true,
            Some("0") => false,
            _ => default,
        };
        let adaptive = mode == Mode::Adaptive;
        let detile = adaptive && asked("VICTORY_AMRE_DETILE", false);
        Modules {
            budget: adaptive && asked("VICTORY_AMRE_BUDGET", true),
            detile,
            transfer: detile && asked("VICTORY_AMRE_TRANSFER", false),
            cache: adaptive && asked("VICTORY_AMRE_CACHE", false),
            predict: mode != Mode::Off && asked("VICTORY_AMRE_PREDICT", false),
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

/// The budget of the card's memory the layer's admission lines are computed
/// from: `budget` itself unless the adaptive budget module holds it lower
/// ([`budget::effective`]).
pub(crate) fn effective_budget(budget: u64) -> u64 {
    if !settings().modules.budget {
        return budget;
    }
    budget::effective(budget)
}

/// Whether the sweep does its pressured trims (spare uploads, chunks,
/// read-backs, send memory, spare linear buffers) although the PC's own
/// memory is not short: the card's is ([`budget::State::High`] and above).
pub(crate) fn trims_asked() -> bool {
    settings().modules.budget && budget::current().trims()
}

/// Whether work that only pays off later (prefetch, textures made ahead)
/// is held back: from [`budget::State::Elevated`] on.
pub(crate) fn speculation_held() -> bool {
    settings().modules.budget && budget::current().holds_speculation()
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
/// whose memory other counts hold. `again`: it had one before that was let go.
pub(crate) fn texture_made(serial: u64, flags: u32, bytes: u64, own_memory: bool, again: bool, address: usize) {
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
    if again {
        predict::made_again(address);
    }
}

/// `resource.rs`: the sweep let that host copy go. It is memory until the
/// submissions that may use it have finished and its last holder drops it.
pub(crate) fn texture_let_go(serial: u64, flags: u32, bytes: u64, address: usize) {
    if !observing() {
        return;
    }
    let until = crate::host::submissions().0 + crate::queue::queued();
    ledger::global().retire(texture_category(flags), serial, 1, until);
    predict::let_go(address, bytes);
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
    telemetry::panel_lines(mode(), modules())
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
        assert!(!m.budget && !m.detile && !m.transfer && !m.cache && !m.predict);
        for budget in [0, 1, 7 << 30, u64::MAX] {
            assert_eq!(effective_budget(budget), budget);
        }
        assert!(!trims_asked() && !speculation_held());
        assert!(panel_lines().is_empty());
        // The ledger and the predictor are told nothing.
        let before = (ledger::global().totals(), predict::global().stats());
        texture_made(u64::MAX - 3, 0, 1 << 20, true, true, 0x1234_0000);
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
    fn adaptive_starts_with_the_budget_module_alone() {
        let m = Modules::resolve(Mode::Adaptive, none);
        assert_eq!(m, Modules { budget: true, transfer: false, detile: false, cache: false, predict: false });
    }

    #[test]
    fn each_module_is_switched_on_its_own() {
        let only = |name: &'static str| move |asked: &str| (asked == name).then(|| "1".to_owned());
        assert!(Modules::resolve(Mode::Adaptive, only("VICTORY_AMRE_DETILE")).detile);
        assert!(Modules::resolve(Mode::Adaptive, only("VICTORY_AMRE_CACHE")).cache);
        assert!(Modules::resolve(Mode::Adaptive, only("VICTORY_AMRE_PREDICT")).predict);
        let off = |asked: &str| (asked == "VICTORY_AMRE_BUDGET").then(|| "0".to_owned());
        assert!(!Modules::resolve(Mode::Adaptive, off).budget);
    }

    #[test]
    fn the_partial_read_needs_the_partial_detile() {
        let only_transfer = |asked: &str| (asked == "VICTORY_AMRE_TRANSFER").then(|| "1".to_owned());
        assert!(!Modules::resolve(Mode::Adaptive, only_transfer).transfer);
        let both = |asked: &str| matches!(asked, "VICTORY_AMRE_TRANSFER" | "VICTORY_AMRE_DETILE").then(|| "1".to_owned());
        let m = Modules::resolve(Mode::Adaptive, both);
        assert!(m.transfer && m.detile);
    }
}
