//! AMRE's numbers: what the layer already counts, read once a second by
//! the engine's thread, a few counters of AMRE's own, and the frame times.
//!
//! The render and title threads pay for this with relaxed atomic adds on
//! paths AMRE itself added (a frame's time, a detile's plan) and nothing
//! else: the existing counters are read where they are, from the engine's
//! thread, with no lock held across anything and no wait on the card.
//! Several of those counters go back to 0 with the frame-rate line; a
//! reset between two looks loses what came since the look before it, so
//! their sums here are a little low, never high ([`Since`]).
//!
//! With `VICTORY_AMRE_LOG_DIR` the looks go to
//! `amre-<process>-<started>.jsonl` there: one JSON object a line, numbers
//! and fixed words only (no address, no name, nothing of the title's
//! content), first a line that names the schema. A folder inside a source
//! tree is refused (the `.victory-root` marker, as
//! `victory_core::ensure_outside_repo` does).

use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};

use super::budget;

/// The schema of the lines written; raised with every change of a field's
/// meaning.
pub(crate) const SCHEMA: u32 = 2;

/// AMRE's own counters (everything else is read from the layer's).
#[derive(Clone, Copy)]
#[repr(usize)]
pub(crate) enum T {
    /// Textures detiled whole and subresource by subresource; the
    /// subresources detiled and left as they were on the second way.
    DetileFull,
    DetilePartial,
    DetilePartsDone,
    DetilePartsKept,
    /// Bytes of title memory a partial detile did not have to walk, and
    /// did not have to read ([`super::texplan`]).
    DetileBytesKept,
    ReadBytesKept,
    /// A plan asked for that fell back to the whole texture, by reason
    /// ([`super::texplan::Fallback`]).
    PlanFallback,
    /// Failures told to AMRE: allocations refused, and the last HRESULT.
    AllocationRefused,
    LastAllocationHresult,
    /// Device removals, and the reason's HRESULT.
    DeviceRemoved,
    DeviceRemovedReason,
    /// The sweep's trims of idle pools: bytes its scratch and upload
    /// counters fell by and times it ran; of those, because AMRE asked
    /// before the layer's own rule did.
    Reclaimed,
    Trims,
    ReclaimedEarly,
    TrimsEarly,
    Count,
}

static OWN: [AtomicU64; T::Count as usize] = [const { AtomicU64::new(0) }; T::Count as usize];

/// Adds to a counter of AMRE's own. For callers that already know AMRE is on.
pub(crate) fn add(which: T, n: u64) {
    OWN[which as usize].fetch_add(n, Relaxed);
}

fn counted(which: T) -> u64 {
    OWN[which as usize].load(Relaxed)
}

/// An allocation the host refused (`residency.rs` `allocation_error`).
pub(crate) fn allocation_refused(hresult: i32) {
    if !super::observing() {
        return;
    }
    add(T::AllocationRefused, 1);
    OWN[T::LastAllocationHresult as usize].store(u64::from(hresult as u32), Relaxed);
}

/// The device is gone (`host.rs` `fail`): record the HRESULT and cancel
/// without waiting for file I/O before the original fatal diagnostics.
pub(crate) fn device_removed(reason: i32) {
    if !super::observing() {
        return;
    }
    add(T::DeviceRemoved, 1);
    OWN[T::DeviceRemovedReason as usize].store(u64::from(reason as u32), Relaxed);
    budget::notify::cancel();
    tracing::error!(hresult = format_args!("{:#010x}", reason as u32), state = budget::current().name(), "AMRE: device removed");
}

// ---------------------------------------------------------------- frames

/// Frame times in tenths of a millisecond, up to [`BUCKETS`] of them; the
/// last bucket holds everything longer.
pub(crate) const BUCKETS: usize = 2001;
static FRAMES: [AtomicU32; BUCKETS] = [const { AtomicU32::new(0) }; BUCKETS];
static FRAME_LAST_NS: AtomicU64 = AtomicU64::new(0);
static FRAME_SUM_US: AtomicU64 = AtomicU64::new(0);

fn now_ns() -> u64 {
    static EPOCH: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    EPOCH.get_or_init(std::time::Instant::now).elapsed().as_nanos() as u64 + 1
}

/// A frame the title rendered is presented (`Host::present_placed`, the
/// presenting thread): its time since the one before goes into the
/// histogram. Frames a frame generator adds are not seen here.
pub(crate) fn frame() {
    if !super::observing() {
        return;
    }
    let now = now_ns();
    let last = FRAME_LAST_NS.fetch_max(now, Relaxed);
    if last == 0 || last >= now {
        return;
    }
    let us = now.saturating_sub(last) / 1000;
    FRAME_SUM_US.fetch_add(us, Relaxed);
    FRAMES[((us / 100) as usize).min(BUCKETS - 1)].fetch_add(1, Relaxed);
}

/// What a histogram of frame times says.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct FrameStats {
    pub(crate) frames: u64,
    /// Milliseconds: the median, the 95th and 99th hundredths, the 999th
    /// thousandth, each the upper edge of its bucket.
    pub(crate) p50: f64,
    pub(crate) p95: f64,
    pub(crate) p99: f64,
    pub(crate) p999: f64,
}

impl FrameStats {
    /// Frames a second at the slowest hundredth and thousandth of the frames
    /// ("1% low", "0.1% low"), as the frame time there says.
    pub(crate) fn lows(&self) -> (f64, f64) {
        let fps = |ms: f64| if ms > 0.0 { 1000.0 / ms } else { 0.0 };
        (fps(self.p99), fps(self.p999))
    }
}

/// The frame time under which `share` (thousandths) of the frames lie.
fn quantile(counts: &[u64], total: u64, share: u64) -> f64 {
    // The frame at that rank, counted from 1, rounded up: of 100 frames the
    // 99th hundredth is the 99th frame.
    let rank = (total * share).div_ceil(1000).max(1);
    let mut seen = 0;
    for (i, &n) in counts.iter().enumerate() {
        seen += n;
        if seen >= rank {
            return (i + 1) as f64 / 10.0;
        }
    }
    counts.len() as f64 / 10.0
}

pub(crate) fn frame_stats(counts: &[u64]) -> FrameStats {
    let frames: u64 = counts.iter().sum();
    if frames == 0 {
        return FrameStats::default();
    }
    FrameStats {
        frames,
        p50: quantile(counts, frames, 500),
        p95: quantile(counts, frames, 950),
        p99: quantile(counts, frames, 990),
        p999: quantile(counts, frames, 999),
    }
}

fn frames_now() -> Vec<u64> {
    FRAMES.iter().map(|b| u64::from(b.load(Relaxed))).collect()
}

// ------------------------------------------------------- existing counters

/// A counter that grows and that someone else sets back to 0 now and then:
/// what it grew by since the start, as far as our looks saw it.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Since {
    last: u64,
    total: u64,
}

impl Since {
    /// Takes the counter's value now; what it grew by since the last look.
    pub(crate) fn feed(&mut self, now: u64) -> u64 {
        let grown = if now >= self.last { now - self.last } else { now };
        self.last = now;
        self.total += grown;
        grown
    }

    pub(crate) fn total(&self) -> u64 {
        self.total
    }
}

/// What `host.rs` counts, as it is now ([`crate::host::amre_numbers`]).
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct HostNumbers {
    /// Objects waiting for a submission to finish before they are dropped;
    /// dropped at once and after such a wait, since the start.
    pub(crate) retiring: u64,
    pub(crate) retired: [u64; 2],
    /// `MakeResident` waits: times, microseconds, the longest.
    pub(crate) resident: [u64; 3],
    /// Since the last frame-rate line. The card's clock: microseconds idle
    /// behind us, busy, and waited for by the submitting thread.
    pub(crate) card_clock: [u64; 3],
    /// Title memory copied up (microseconds, bytes), textures refreshed
    /// (microseconds, bytes hashed).
    pub(crate) preparing: [u64; 4],
    /// Shader-written ranges copied back (microseconds, bytes that differed).
    pub(crate) copy_back: [u64; 2],
    /// Sends to card copies: bytes, runs.
    pub(crate) sends: [u64; 2],
    /// Scratch of the host lists: chunks alive and their bytes, of them
    /// spare, chunks taken again instead of made, other upload buffers.
    pub(crate) alive: [u64; 8],
    /// Submissions begun and finished.
    pub(crate) submissions: (u64, u64),
}

#[derive(Default)]
struct Engine {
    started_ms: u64,
    last_line_ms: u64,
    lines: u64,
    frames_before: Vec<u64>,
    frame_sum_before: u64,
    card_clock: [Since; 3],
    preparing: [Since; 4],
    copy_back: [Since; 2],
    sends: [Since; 2],
    detiled: [Since; 3],
    /// For the panel: the last line's figures.
    was_critical: bool,
}

static ENGINE: Mutex<Option<Engine>> = Mutex::new(None);

/// A look, from the engine's thread: the controller's step, and once a
/// second the line. `noticed`: the system's budget notice woke the thread.
pub(crate) fn look(noticed: bool) {
    let now_ms = crate::host::now_ms();
    let host = crate::host::host_made();
    let groups = host.and_then(|h| h.video_memory_groups());
    let [own, shared] = groups.unwrap_or_default();
    let status = crate::residency::memory_status();
    let (physical_free, commit_free, physical_total, commit_limit) = match &status {
        Some(s) => (s.ullAvailPhys, crate::residency::available_commit(s), s.ullTotalPhys, s.ullTotalPageFile),
        None => (u64::MAX, u64::MAX, 0, 0),
    };
    let compiling = crate::pipeline::making();
    let reading = budget::look(
        budget::Sample {
            now_ms,
            local_budget: own[0],
            local_used: own[1],
            shared_budget: shared[0],
            shared_used: shared[1],
            physical_free,
            commit_free,
            retiring: 0,
            compiling,
        },
        noticed,
    );
    // The governor of load transitions: what the layer counts, as it is now.
    let kinds = crate::resource::kind_numbers();
    budget::load(budget::Load {
        now_ms,
        made: kinds[6],
        made_again: kinds[4],
        up_bytes: crate::host::amre_up_bytes(),
        staging: crate::texture::live_staging_bytes(),
        waiting: compiling,
    });
    if super::predict::on() {
        super::predict::tick(now_ms);
    }
    // The vault's pass over file-backed mirrors (v0.3), a bounded part a look.
    super::vault_pass();
    let mut guard = ENGINE.lock().unwrap_or_else(|e| e.into_inner());
    let engine = guard.get_or_insert_with(|| Engine { started_ms: now_ms, frames_before: vec![0; BUCKETS], ..Engine::default() });
    if engine.lines != 0 && now_ms < engine.last_line_ms + 1000 {
        return;
    }
    let seconds = if engine.lines == 0 { 1.0 } else { (now_ms - engine.last_line_ms) as f64 / 1000.0 };
    engine.last_line_ms = now_ms;
    engine.lines += 1;
    let numbers = crate::host::amre_numbers();

    // Frames: this second's, and the run's.
    let frames = frames_now();
    let lately: Vec<u64> = frames.iter().zip(&engine.frames_before).map(|(now, before)| now.saturating_sub(*before)).collect();
    let (second, run) = (frame_stats(&lately), frame_stats(&frames));
    let sum_us = FRAME_SUM_US.load(Relaxed);
    let second_us = sum_us.saturating_sub(engine.frame_sum_before);
    engine.frames_before = frames;
    engine.frame_sum_before = sum_us;
    let fps = if second_us != 0 { second.frames as f64 * 1e6 / second_us as f64 } else { 0.0 };
    let mean_ms = if second.frames != 0 { second_us as f64 / 1000.0 / second.frames as f64 } else { 0.0 };
    let run_mean_ms = if run.frames != 0 { sum_us as f64 / 1000.0 / run.frames as f64 } else { 0.0 };

    // The layer's counters that go back to 0 with the frame-rate line.
    let grown = |since: &mut [Since], now: &[u64]| -> Vec<u64> { since.iter_mut().zip(now).map(|(s, &n)| s.feed(n)).collect() };
    let clock = grown(&mut engine.card_clock, &numbers.card_clock);
    let preparing = grown(&mut engine.preparing, &numbers.preparing);
    let copy_back = grown(&mut engine.copy_back, &numbers.copy_back);
    let sends = grown(&mut engine.sends, &numbers.sends);
    let detiled_now: [u64; 3] = [0, 1, 2].map(|i| crate::texture::DETILED[i].load(Relaxed));
    let detiled = grown(&mut engine.detiled, &detiled_now);

    let ledger = super::ledger::global().totals();
    let host_textures = crate::resource::host_texture_numbers();
    let kinds = crate::resource::kind_numbers();
    let pool_free = crate::pool::texture_room();
    let aliased = crate::alias_rt::allocated_bytes();
    let mirrors = crate::shadow::live_span_bytes();
    let staging = crate::texture::live_staging_bytes();
    let fallback = crate::residency::fallback_live_bytes();
    let direct = crate::residency::direct_live_bytes();
    let (hits, misses) = crate::shader_cache::counts();
    let predict = super::predict::global().stats();
    let committed = process_committed();


    let mut line = Line::new("look");
    line.u("t_ms", now_ms - engine.started_ms);
    line.u("frame", crate::frame::current());
    line.s("mode", super::mode().name());
    line.s("state", reading.state.name());
    line.u("why", u64::from(reading.why));
    line.u("transitions", reading.transitions);
    line.u("budget_cuts", reading.cuts);
    line.u("bursts", budget::BURSTS.load(Relaxed));
    line.u("burst_now", u64::from(budget::burst()));
    line.u("reclaimed_bytes", counted(T::Reclaimed));
    line.u("reclaimed_early_bytes", counted(T::ReclaimedEarly));
    line.u("trims", counted(T::Trims));
    line.u("trims_early", counted(T::TrimsEarly));
    // v0.3. Measured, each a different thing: bytes in files now (commit not
    // charged), of them out of the working set (physical memory given back),
    // since the start taken out and found back; spare staging held now; bytes
    // of title memory in place (no host copy).
    let vault = super::vault::numbers();
    line.u("vault_file_bytes", vault.file);
    line.u("vault_cold_bytes", vault.cold);
    line.u("vault_taken_bytes", vault.taken);
    line.u("vault_back_bytes", vault.back);
    line.u("vault_held_mirrors", vault.held);
    line.u("vault_refused_limit", vault.refused[0]);
    line.u("vault_refused_disk", vault.refused[1]);
    line.u("vault_passes", vault.passes);
    line.u("vault_pass_us", vault.pass_us);
    line.u("staging_spare_bytes", crate::host::staging_spare_bytes());
    line.u("staging_window_sweeps", crate::host::staging_window_now());
    line.u("in_place_bytes", crate::inplace::placed_bytes());
    line.u("looks", budget::LOOKS[0].load(Relaxed));
    line.u("looks_noticed", budget::LOOKS[1].load(Relaxed));
    line.u("notice_registered", budget::notify::REGISTERED.load(Relaxed));
    line.u("critical_events", budget::CRITICALS.load(Relaxed));
    // Memory.
    line.u("local_budget", own[0]);
    line.u("local_used", own[1]);
    line.u("local_budget_given", own[0]);
    line.u("dxgi_memory_sample_available", u64::from(groups.is_some()));
    line.i("local_margin", own[0] as i64 - own[1] as i64);
    line.u("shared_budget", shared[0]);
    line.u("shared_used", shared[1]);
    line.f("local_slope_mib_s", reading.slope / f64::from(1u32 << 20));
    line.opt("ram_free", (physical_free != u64::MAX).then_some(physical_free));
    line.u("ram_total", physical_total);
    line.opt("commit_free", (commit_free != u64::MAX).then_some(commit_free));
    line.u("commit_limit", commit_limit);
    line.opt("process_committed", committed);
    // Bytes by class, from the layer's own counts.
    line.u("host_textures", host_textures[0]);
    line.u("host_texture_bytes", host_textures[1]);
    line.u("title_filled_textures", kinds[0]);
    line.u("title_filled_texture_bytes", kinds[1]);
    line.u("aliased_target_bytes", aliased);
    line.u("texture_pool_free_bytes", pool_free);
    line.u("buffer_mirror_bytes", mirrors);
    line.u("texture_staging_bytes", staging);
    line.u("system_fallback_bytes", fallback);
    line.u("card_direct_bytes", direct);
    line.u("scratch_chunks", numbers.alive[1]);
    line.u("scratch_bytes", numbers.alive[2]);
    line.u("scratch_spare_bytes", numbers.alive[4]);
    line.u("scratch_reused", numbers.alive[5]);
    line.u("upload_other_bytes", numbers.alive[7]);
    line.null("local_unaccounted");
    // Twice in memory, as far as it can be told: the PC's copies of title
    // buffers (needed: the card cannot read title memory) and the linear
    // copies of title textures (needed while a texture can change; the
    // most that letting idle ones go could give back).
    line.u("duplicate_bytes", mirrors + staging);
    line.u("duplicate_reducible_upper_bytes", staging);
    // The ledger covers the host copies registered for title textures.
    line.s("ledger_scope", "observed_title_host_texture_copies");
    line.u("ledger_live", ledger.live);
    line.u("ledger_logical", ledger.logical);
    line.u("ledger_committed", ledger.committed);
    line.u("ledger_card_committed", ledger.card_committed);
    line.u("ledger_retiring", ledger.retiring);
    line.u("ledger_retiring_bytes", ledger.retiring_bytes);
    line.u("ledger_aliases", ledger.aliases);
    line.u("ledger_made", ledger.made);
    line.u("ledger_released", ledger.released);
    line.u("ledger_stale_releases", ledger.stale);
    let overdue = super::ledger::global().overdue(numbers.submissions.1);
    line.u("ledger_overdue", overdue.0);
    line.u("ledger_overdue_bytes", overdue.1);
    let frame_now = crate::frame::current();
    for (name, (count, bytes)) in super::ledger::CLASS_NAMES.iter().zip(super::ledger::global().classes(frame_now)) {
        line.u(&format!("class_{name}"), count);
        line.u(&format!("class_{name}_bytes"), bytes);
    }
    // Memory has just become critically short: what holds the most, in
    // numbers (no address, no name), once for each time it does.
    let critical = reading.state == budget::State::Critical;
    if critical && !engine.was_critical {
        for r in super::ledger::global().largest(5) {
            tracing::info!(
                id = r.id,
                generation = r.generation,
                category = r.category as u8,
                class = super::ledger::CLASS_NAMES[super::ledger::classify(&r, frame_now) as usize],
                committed_mib = r.committed >> 20,
                logical_mib = r.logical >> 20,
                rebuild_mib = r.rebuild_bytes >> 20,
                place = ?r.place,
                backing = ?r.backing,
                priority = r.priority,
                uses = r.uses,
                idle_frames = frame_now.saturating_sub(r.used_frame),
                fence = r.fence,
                "AMRE: memory is critically short; one of the five largest records"
            );
        }
    }
    engine.was_critical = critical;
    // Resources.
    line.u("retiring_objects", numbers.retiring);
    line.u("retired_at_once", numbers.retired[0]);
    line.u("retired_after_wait", numbers.retired[1]);
    line.u("textures_let_go", kinds[2]);
    line.u("textures_let_go_bytes", kinds[3]);
    line.u("textures_made_again", kinds[4]);
    line.u("textures_made_again_bytes", kinds[5]);
    line.u("textures_made", kinds[6]);
    // Transfers (sums since the start; see the module's note on resets).
    line.u("up_bytes", engine.preparing[1].total());
    line.u("up_us", engine.preparing[0].total());
    line.u("up_bytes_s", (preparing[1] as f64 / seconds) as u64);
    line.u("send_bytes", engine.sends[0].total());
    line.u("send_runs", engine.sends[1].total());
    line.u("send_bytes_s", (sends[0] as f64 / seconds) as u64);
    line.u("back_bytes", engine.copy_back[1].total());
    line.u("back_us", engine.copy_back[0].total());
    line.u("back_bytes_s", (copy_back[1] as f64 / seconds) as u64);
    line.u("texture_refresh_us", engine.preparing[2].total());
    line.u("texture_hashed_bytes", engine.preparing[3].total());
    line.u("detile_us", engine.detiled[0].total());
    line.u("detile_bytes", engine.detiled[1].total());
    line.u("detile_textures", engine.detiled[2].total());
    line.u("detile_bytes_s", (detiled[1] as f64 / seconds) as u64);
    line.u("detile_whole", counted(T::DetileFull));
    line.u("detile_partial", counted(T::DetilePartial));
    line.u("detile_parts_done", counted(T::DetilePartsDone));
    line.u("detile_parts_kept", counted(T::DetilePartsKept));
    line.u("detile_bytes_kept", counted(T::DetileBytesKept));
    line.u("read_bytes_kept", counted(T::ReadBytesKept));
    line.u("plan_fallbacks", counted(T::PlanFallback));
    // Waits.
    line.u("card_idle_us", engine.card_clock[0].total());
    line.u("card_busy_us", engine.card_clock[1].total());
    line.u("wait_for_card_us", engine.card_clock[2].total());
    line.f("wait_for_card_ms_s", clock[2] as f64 / 1000.0 / seconds);
    line.u("resident_waits", numbers.resident[0]);
    line.u("resident_wait_us", numbers.resident[1]);
    line.u("resident_wait_longest_us", numbers.resident[2]);
    line.u("submissions_begun", numbers.submissions.0);
    line.u("submissions_finished", numbers.submissions.1);
    line.u("queued_submissions", crate::queue::queued());
    line.u("pipelines_waiting", compiling);
    // Caches.
    line.u("shader_cache_hits", hits);
    line.u("shader_cache_misses", misses);
    line.u("detile_cache_hits", 0);
    line.u("detile_cache_misses", 0);
    line.u("detile_cache_bytes", 0);
    line.u("detile_cache_entries", 0);
    line.u("detile_cache_evicted", 0);
    line.u("detile_cache_corrupt", 0);
    // The predictor.
    line.u("predict_asked", predict.predictions);
    line.u("predict_right", predict.right);
    line.u("predict_wrong", predict.wrong);
    line.u("predict_keep_ms", predict.recommended_keep_ms);
    line.u("predict_wasted_bytes", predict.wasted_bytes);
    line.u("thrash_returns", predict.thrash);
    line.u("kept_idle", predict.kept);
    line.u("kept_idle_bytes_now", predict.kept_bytes);
    // Frames.
    line.f("present_calls_per_second", fps);
    line.null("generated_per_rendered");
    line.null("fps_presented");
    line.u("frames", second.frames);
    line.f("frame_ms_mean", mean_ms);
    line.f("frame_ms_p50", second.p50);
    line.f("frame_ms_p95", second.p95);
    line.f("frame_ms_p99", second.p99);
    line.u("run_frames", run.frames);
    line.f("run_frame_ms_mean", run_mean_ms);
    line.f("run_frame_ms_p50", run.p50);
    line.f("run_frame_ms_p95", run.p95);
    line.f("run_frame_ms_p99", run.p99);
    line.f("run_fps_low_1", run.lows().0);
    line.f("run_fps_low_01", run.lows().1);
    // Failures.
    line.u("allocations_refused", counted(T::AllocationRefused));
    line.hex("allocation_last_hresult", counted(T::LastAllocationHresult) as u32);
    line.u("device_removed", counted(T::DeviceRemoved));
    line.hex("device_removed_reason", counted(T::DeviceRemovedReason) as u32);

    line.u("upload_bytes_s", (preparing[1] as f64 / seconds) as u64);
    line.u("copy_back_bytes_s", (copy_back[1] as f64 / seconds) as u64);
    line.u("reused", numbers.alive[5] + crate::texback::pool_hits());
    // The file is written with the engine's state let go: the panel reads
    // that state from the presenting thread and must not wait for a disk.
    drop(guard);
    write_line(line);
}

fn process_committed() -> Option<u64> {
    use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut c = PROCESS_MEMORY_COUNTERS { cb: size_of::<PROCESS_MEMORY_COUNTERS>() as u32, ..Default::default() };
    // SAFETY: our own process and a structure of the size said.
    let ok = unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c, c.cb) };
    (ok != 0).then_some(c.PagefileUsage as u64)
}

/// The panel's lines (`host/panel.rs`): the mode and the state, the budget,
/// transfers, what was taken again instead of made, alerts.
pub(crate) fn panel_lines(mode: super::Mode, modules: super::Modules) -> [String; super::PANEL_LINES as usize] {
    // Read from the engine's own published words, with no lock: the
    // presenting thread never waits for a look.
    let looked = budget::LOOKS[0].load(Relaxed) != 0;
    let state = budget::current();
    let pressure = match (looked, budget::burst()) {
        (false, _) => "STARTING".to_owned(),
        (true, false) => state.name().to_owned(),
        (true, true) => format!("{}  LOAD BURST", state.name()),
    };
    // ACTIVE only when the controller both runs and may act; a mode that
    // only watches says so, and a controller not asked for is OFF.
    let controller = match (mode, modules.budget, looked) {
        (super::Mode::Adaptive, true, true) => "ACTIVE",
        (super::Mode::Adaptive, true, false) => "STARTING",
        (super::Mode::Adaptive, false, _) => "OFF",
        _ => "WATCHING ONLY",
    };
    let lazy = crate::shadow::LAZY_MIRRORS.each_ref().map(|n| n.load(Relaxed));
    let queue = super::texqueue::numbers();
    [
        format!("AMRE: {}  PROFILE {}", mode.name().to_uppercase(), super::profile()),
        format!("MEMORY PRESSURE: {pressure}"),
        format!("BUDGET CONTROLLER: {controller}"),
        // Since the start.
        format!("RECLAIMED: {} MB  EARLY {} MB", counted(T::Reclaimed) >> 20, counted(T::ReclaimedEarly) >> 20),
        // Now.
        vault_line(super::vault::numbers()),
        format!("STAGING: {} MB  IN PLACE {} MB", crate::host::staging_spare_bytes() >> 20, crate::inplace::placed_bytes() >> 20),
        lazy_line(crate::shadow::no_mirror(), lazy),
        queue_line(modules.pools, crate::descriptor::host::texture_fast_queue_on(), queue.deferred, queue.promoted),
        "PARTIAL DETILE: LOCKED  UPLOAD: LOCKED".to_owned(),
    ]
}

/// The line of the mirrors left out (`VICTORY_CARD_NO_MIRROR`), since the
/// start: the bytes of copies made without one, and of those the bytes that
/// got one later. Copies let go since are still counted, so this is what was
/// not allocated, not what is saved now.
pub(crate) fn lazy_line(on: bool, [_, bytes, _, late]: [u64; 4]) -> String {
    if !on {
        return "LAZY MIRRORS: OFF".to_owned();
    }
    format!("NO MIRROR: {} MB  MADE LATE {} MB", bytes >> 20, late >> 20)
}

/// The pools' and the texture queue's line: whether each follows AMRE, and
/// since the start the speculative looks the queue put off and those it
/// let through by age.
pub(crate) fn queue_line(pools: bool, queue: bool, deferred: u64, promoted: u64) -> String {
    let pools = if pools { "ON" } else { "OFF" };
    if !queue {
        return format!("POOLS: {pools}  TEX QUEUE: OFF");
    }
    format!("POOLS: {pools}  QUEUE: OFF {deferred} AGED {promoted}")
}

/// The vault's line: the bytes in files now, of them out of the working set
/// now, and how many mirrors are held in memory as in use.
pub(crate) fn vault_line(vault: super::vault::Numbers) -> String {
    format!("FILE: {} MB  COLD {} MB  HOT {}", vault.file >> 20, vault.cold >> 20, vault.held)
}

// ------------------------------------------------------------------ file

/// A line of the file: a flat JSON object, built in order.
pub(crate) struct Line(String);

impl Line {
    pub(crate) fn new(kind: &str) -> Line {
        Line(format!("{{\"schema\":{SCHEMA},\"kind\":\"{kind}\""))
    }

    pub(crate) fn u(&mut self, key: &str, value: u64) {
        let _ = write!(self.0, ",\"{key}\":{value}");
    }

    pub(crate) fn i(&mut self, key: &str, value: i64) {
        let _ = write!(self.0, ",\"{key}\":{value}");
    }

    pub(crate) fn f(&mut self, key: &str, value: f64) {
        if value.is_finite() {
            let _ = write!(self.0, ",\"{key}\":{value:.3}");
        } else {
            self.null(key);
        }
    }

    pub(crate) fn opt(&mut self, key: &str, value: Option<u64>) {
        match value {
            Some(value) => self.u(key, value),
            None => self.null(key),
        }
    }

    /// A value that could not be measured: said so, not put as 0.
    pub(crate) fn null(&mut self, key: &str) {
        let _ = write!(self.0, ",\"{key}\":null");
    }

    /// A fixed word of ours (a state, a mode): never anything read from the title.
    pub(crate) fn s(&mut self, key: &str, word: &str) {
        debug_assert!(word.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'));
        let _ = write!(self.0, ",\"{key}\":\"{word}\"");
    }

    pub(crate) fn hex(&mut self, key: &str, value: u32) {
        let _ = write!(self.0, ",\"{key}\":\"0x{value:08x}\"");
    }

    pub(crate) fn finish(mut self) -> String {
        self.0.push_str("}\n");
        self.0
    }
}

/// Whether `dir` or a folder above it is a VIctory source tree (holds the
/// `.victory-root` marker): nothing a run writes may land in one.
pub(crate) fn inside_source_tree(dir: &Path) -> bool {
    dir.ancestors()
        .find_map(|ancestor| std::fs::canonicalize(ancestor).ok())
        .is_none_or(|resolved| resolved.ancestors().any(|a| a.join(".victory-root").is_file() || a.join(".git").exists()))
}

/// The file's path in `dir` for this process.
fn file_in(dir: &Path) -> PathBuf {
    let started = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    dir.join(format!("amre-{}-{started}.jsonl", std::process::id()))
}

/// The file, opened at the first line: `None` for good when no folder is
/// named, or the one named is refused or cannot be written.
fn file() -> &'static Mutex<Option<(std::fs::File, usize)>> {
    static FILE: std::sync::OnceLock<Mutex<Option<(std::fs::File, usize)>>> = std::sync::OnceLock::new();
    FILE.get_or_init(|| {
        let opened = std::env::var_os("VICTORY_AMRE_LOG_DIR").filter(|v| !v.is_empty()).map(PathBuf::from).and_then(|dir| {
            if !dir.is_absolute() || inside_source_tree(&dir) {
                tracing::warn!("AMRE: VICTORY_AMRE_LOG_DIR must be an absolute folder outside every source tree; nothing is written");
                return None;
            }
            std::fs::create_dir_all(&dir).ok()?;
            if inside_source_tree(&dir) {
                return None;
            }
            let mut file = std::fs::File::create_new(file_in(&dir)).ok()?;
            let mut head = Line::new("start");
            head.s("mode", super::mode().name());
            let build: String = option_env!("VICTORY_BUILD")
                .unwrap_or("unknown")
                .chars()
                .take(48)
                .map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' })
                .collect();
            head.s("build", &build);
            let modules = super::modules();
            for (key, on) in [("budget", modules.budget), ("detile", modules.detile), ("transfer", modules.transfer), ("cache", modules.cache), ("predict", modules.predict)] {
                head.u(key, u64::from(on));
            }
            let head = head.finish();
            file.write_all(head.as_bytes()).ok()?;
            Some((file, head.len()))
        });
        Mutex::new(opened)
    })
}

fn write_line(line: Line) {
    const FILE_LIMIT: usize = 64 << 20;
    let mut file = file().lock().unwrap_or_else(|e| e.into_inner());
    if let Some((open, written)) = file.as_mut() {
        let line = line.finish();
        if line.len() > FILE_LIMIT.saturating_sub(*written) || open.write_all(line.as_bytes()).is_err() {
            *file = None;
        } else {
            *written += line.len();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quantiles_are_the_upper_edges_of_their_buckets() {
        // 99 frames of 16.6..16.7 ms and one of 50.0..50.1 ms.
        let mut counts = vec![0u64; BUCKETS];
        counts[166] = 99;
        counts[500] = 1;
        let s = frame_stats(&counts);
        assert_eq!(s.frames, 100);
        assert_eq!((s.p50, s.p95, s.p99), (16.7, 16.7, 16.7));
        assert_eq!(s.p999, 50.1);
        let (low1, low01) = s.lows();
        assert!((low1 - 1000.0 / 16.7).abs() < 1e-9 && (low01 - 1000.0 / 50.1).abs() < 1e-9);
    }

    #[test]
    fn two_slow_frames_in_a_hundred_show_in_the_99th_hundredth() {
        let mut counts = vec![0u64; BUCKETS];
        counts[100] = 98;
        counts[900] = 2;
        let s = frame_stats(&counts);
        assert_eq!(s.p95, 10.1);
        assert_eq!(s.p99, 90.1);
    }

    /// What AMRE's own work on the render and title threads costs:
    /// `cargo test --release -p victory-gpu --lib amre::telemetry -- --ignored --nocapture`.
    #[test]
    #[ignore = "a measurement, not a check"]
    fn measure_the_hot_path() {
        let n = 5_000_000u32;
        // A frame's note, as when AMRE is on (the histogram and two adds).
        let began = std::time::Instant::now();
        for _ in 0..n {
            let now = now_ns();
            let last = FRAME_LAST_NS.swap(now, Relaxed);
            let us = now.saturating_sub(last) / 1000;
            FRAME_SUM_US.fetch_add(us, Relaxed);
            FRAMES[((us / 100) as usize).min(BUCKETS - 1)].fetch_add(1, Relaxed);
        }
        let per_frame = began.elapsed().as_nanos() as f64 / f64::from(n);
        let began = std::time::Instant::now();
        for _ in 0..n {
            add(T::DetileFull, 1);
        }
        let per_add = began.elapsed().as_nanos() as f64 / f64::from(n);
        // The doors as they are with AMRE off (the tests' state).
        let began = std::time::Instant::now();
        let mut sum = 0u64;
        for i in 0..n {
            sum = sum.wrapping_add(u64::from(i) + u64::from(crate::amre::speculation_held()));
            frame();
        }
        let per_door_off = began.elapsed().as_nanos() as f64 / f64::from(n) / 2.0;
        // The engine's own thread: a look's worth of frame statistics.
        let counts = frames_now();
        let began = std::time::Instant::now();
        for _ in 0..1000 {
            std::hint::black_box(frame_stats(std::hint::black_box(&counts)));
        }
        let per_stats = began.elapsed().as_nanos() as f64 / 1000.0;
        println!(
            "a frame's note {per_frame:.1} ns; a counter's add {per_add:.1} ns; a door with AMRE off {per_door_off:.1} ns; frame statistics (engine thread, once a second) {per_stats:.0} ns (sum {sum})"
        );
        // At 16.6 ms a frame: the share of a frame its note takes.
        println!("a frame's note is {:.6}% of a 16.6 ms frame", per_frame / 16.6e6 * 100.0);
    }

    #[test]
    fn no_frames_give_no_figures() {
        assert_eq!(frame_stats(&vec![0; BUCKETS]), FrameStats::default());
        assert_eq!(FrameStats::default().lows(), (0.0, 0.0));
    }

    #[test]
    fn a_frame_longer_than_the_histogram_lands_in_its_last_bucket() {
        let mut counts = vec![0u64; BUCKETS];
        counts[BUCKETS - 1] = 1;
        assert_eq!(frame_stats(&counts).p50, BUCKETS as f64 / 10.0);
    }

    #[test]
    fn a_counter_set_back_to_zero_loses_nothing_seen_and_adds_nothing_twice() {
        let mut s = Since::default();
        assert_eq!(s.feed(10), 10);
        assert_eq!(s.feed(25), 15);
        // Set back to 0 by the frame-rate line, then grown to 7.
        assert_eq!(s.feed(7), 7);
        assert_eq!(s.feed(7), 0);
        assert_eq!(s.total(), 32);
    }

    #[test]
    fn a_line_is_one_flat_json_object() {
        let mut line = Line::new("look");
        line.u("a", 7);
        line.i("b", -3);
        line.f("c", 1.5);
        line.f("bad", f64::NAN);
        line.opt("d", None);
        line.s("state", "HIGH");
        line.hex("hr", 0x887a_0005);
        let text = line.finish();
        assert_eq!(
            text,
            format!("{{\"schema\":{SCHEMA},\"kind\":\"look\",\"a\":7,\"b\":-3,\"c\":1.500,\"bad\":null,\"d\":null,\"state\":\"HIGH\",\"hr\":\"0x887a0005\"}}\n")
        );
    }

    #[test]
    fn a_folder_under_a_source_tree_is_refused() {
        let tree = tempfile::tempdir().unwrap();
        std::fs::write(tree.path().join(".victory-root"), "marker").unwrap();
        let inside = tree.path().join("out").join("logs");
        std::fs::create_dir_all(&inside).unwrap();
        assert!(inside_source_tree(&inside));
        assert!(inside_source_tree(tree.path()));
        let outside = tempfile::tempdir().unwrap();
        assert!(!inside_source_tree(outside.path()));
        // This crate's own folder is in a source tree.
        assert!(inside_source_tree(Path::new(env!("CARGO_MANIFEST_DIR"))));
    }

    #[test]
    fn the_file_is_named_for_the_process() {
        let dir = Path::new("X:\\somewhere");
        let name = file_in(dir).file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.starts_with(&format!("amre-{}-", std::process::id())) && name.ends_with(".jsonl"));
    }
}
