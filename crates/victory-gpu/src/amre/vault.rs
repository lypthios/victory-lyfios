//! AMRE v0.3: the vault, the file-backed store's keeper.
//!
//! What is in files today is the CPU side of a title buffer's copy with two
//! sides (`shadow.rs` `CardCpu::File`, `VICTORY_CARD_CPU_FILE=1`): bytes the
//! card never reads (it reads its own side, sent up from snapshots), that
//! the layer owns alone and that a temporary file of the session holds, so
//! they cost no commit. Nothing else is eligible: title memory is the
//! title's own and hot, a copy with one side is what the card reads, and no
//! file mapping is ever opened as a Direct3D heap.
//!
//! The vault adds what the files lacked:
//!
//! - **admission**: a limit on the bytes in files (`VICTORY_AMRE_VAULT_MB`,
//!   20 GiB) and room left on the disk ([`RESERVE`]); a mirror turned down
//!   is made in process memory as before ([`admit`]);
//! - **three tiers**: the card's side is the hot one; a mirror's pages in
//!   the working set are the warm one; pages taken out of the working set
//!   are the cold one, held by the system's cache or the file, at no cost
//!   to the process's memory. While the PC's memory is short the vault
//!   takes idle mirrors' pages out of the working set ([`pass`]), from its
//!   own thread, a bounded part each look;
//! - **promotion**: it measures what came back. A mirror whose pages are
//!   back in the working set by the next visit is in use: it is left alone
//!   for a time that doubles with each such finding ([`after_visit`]), so a
//!   mirror the title writes every frame is not sent to the disk and
//!   fetched again in a cycle.
//!
//! Taking pages out of the working set loses nothing: the view stays
//! mapped at its address, a later touch brings the page back from the
//! system's cache (a soft fault) or from the file (a hard fault, on
//! whichever thread touches it). No thread of the renderer reads or writes
//! a file here. What it costs is those faults, which is why only idle
//! mirrors go and why the numbers are counted: bytes taken out, bytes found
//! back, mirrors held as hot.
//!
//! Every number here is measured (`QueryWorkingSetEx`), none estimated. The
//! bytes in files are commit not charged; the cold bytes are physical
//! memory the process gave back. They are not the same thing and are shown
//! apart.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

const PAGE: usize = 4096;
/// What one pass looks at, at most (a look is every 250 ms while memory is
/// short): 64k pages asked about, a millisecond or two of the engine's thread.
const PASS_BYTES: usize = 256 << 20;
/// What is asked about or taken out under one hold of the lock, which a
/// mirror's drop waits for at most.
const CHUNK: usize = 16 << 20;
/// A mirror younger than this is still being filled.
const SETTLE_MS: u64 = 2_000;
/// The first time a mirror found in use is left alone, and the longest.
const HOLD_MS: u64 = 30_000;
const HOLD_MOST_MS: u64 = 600_000;
/// The disk keeps this much free whatever the limit says: the system's own
/// files, the title's and the shader cache grow on the same disk.
pub(crate) const RESERVE: u64 = 8 << 30;
/// `VICTORY_AMRE_VAULT_MB` unset.
const LIMIT_MB: u64 = 20 * 1024;

/// Why a mirror got no file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// The files hold the limit already.
    Limit,
    /// The disk would be left with less than [`RESERVE`].
    Disk,
}

/// Whether `bytes` more may go to files that hold `held`, with `limit` and
/// `free` bytes left on the disk (`None`: it could not be asked, which is
/// no reason to refuse what worked before).
pub(crate) fn admits(bytes: u64, held: u64, limit: u64, free: Option<u64>) -> Result<(), Refusal> {
    if held.saturating_add(bytes) > limit {
        return Err(Refusal::Limit);
    }
    if free.is_some_and(|free| free.saturating_sub(bytes) < RESERVE) {
        return Err(Refusal::Disk);
    }
    Ok(())
}

fn limit() -> u64 {
    static LIMIT: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *LIMIT.get_or_init(|| {
        std::env::var("VICTORY_AMRE_VAULT_MB").ok().and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(LIMIT_MB).saturating_mul(1 << 20)
    })
}

/// The bytes free on `folder`'s disk for this user, asked at most once a second.
fn disk_free(folder: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    static AT: AtomicU64 = AtomicU64::new(0);
    static FREE: AtomicU64 = AtomicU64::new(u64::MAX);
    let now = crate::host::now_ms().max(1);
    let at = AT.load(Relaxed);
    if at != 0 && now < at + 1000 {
        let free = FREE.load(Relaxed);
        return (free != u64::MAX).then_some(free);
    }
    let wide: Vec<u16> = folder.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let mut free = 0u64;
    // SAFETY: a terminated path and one number the call fills in.
    let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut()) } != 0;
    FREE.store(if ok { free } else { u64::MAX }, Relaxed);
    AT.store(now, Relaxed);
    ok.then_some(free)
}

/// Mirrors refused a file: by the limit, by the disk's room.
static REFUSED: [AtomicU64; 2] = [const { AtomicU64::new(0) }; 2];

/// `shadow.rs`: whether a mirror of `bytes` may be a file in `folder`, with
/// `held` bytes in files now. With the vault off (`VICTORY_AMRE_VAULT=0` or
/// no adaptive mode) every one may, as before.
pub(crate) fn admit(folder: &Path, bytes: u64, held: u64) -> bool {
    if !super::modules().vault {
        return true;
    }
    match admits(bytes, held, limit(), disk_free(folder)) {
        Ok(()) => true,
        Err(why) => {
            let n = REFUSED[why as usize].fetch_add(1, Relaxed);
            if n == 0 {
                tracing::warn!(?why, bytes, held_mib = held >> 20, limit_mib = limit() >> 20, "AMRE vault: a CPU mirror gets no file; process memory instead");
            }
            false
        }
    }
}

/// A mirror the vault knows.
#[derive(Clone, Copy, Debug)]
struct Entry {
    base: usize,
    len: usize,
    made_ms: u64,
    /// Taken out of the working set at the last visit.
    taken: bool,
    /// Left alone until then.
    hold_until_ms: u64,
    /// Times in a row it was found in use after being taken out.
    strikes: u32,
    /// Its bytes in the working set as last measured (all of it until then).
    resident: usize,
}

struct Vault {
    entries: BTreeMap<u64, Entry>,
    next_id: u64,
    /// The pass goes on after this id.
    cursor: u64,
}

static VAULT: Mutex<Vault> = Mutex::new(Vault { entries: BTreeMap::new(), next_id: 1, cursor: 0 });
/// Bytes of mirrors known, and of them in the working set as last measured.
static KNOWN: AtomicU64 = AtomicU64::new(0);
static RESIDENT: AtomicU64 = AtomicU64::new(0);
/// Since the start: bytes taken out of the working set, bytes found back in
/// it at the visit after, mirrors found in use (held), passes, their microseconds.
static DONE: [AtomicU64; 5] = [const { AtomicU64::new(0) }; 5];

/// A mirror's place in the vault; dropped before its view is unmapped.
pub(crate) struct Kept(u64);

/// `shadow.rs`: the view at `base` of `len` bytes is a mirror's file.
pub(crate) fn keep(base: *mut u8, len: usize) -> Kept {
    let mut vault = VAULT.lock().unwrap_or_else(|e| e.into_inner());
    let id = vault.next_id;
    vault.next_id += 1;
    let entry = Entry { base: base as usize, len, made_ms: crate::host::now_ms(), taken: false, hold_until_ms: 0, strikes: 0, resident: len };
    vault.entries.insert(id, entry);
    KNOWN.fetch_add(len as u64, Relaxed);
    RESIDENT.fetch_add(len as u64, Relaxed);
    Kept(id)
}

impl Drop for Kept {
    fn drop(&mut self) {
        // Under the lock: no pass is inside this view when it goes.
        let mut vault = VAULT.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = vault.entries.remove(&self.0) {
            KNOWN.fetch_sub(entry.len as u64, Relaxed);
            RESIDENT.fetch_sub(entry.resident as u64, Relaxed);
        }
    }
}

/// What a visit does with a mirror.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// Nothing: too young, held as hot, nothing in memory, or no pressure.
    Leave,
    /// Its pages go out of the working set.
    Take,
}

/// The visit's rule, pure. `resident` of `len` bytes are in the working
/// set now; `taken` says the visit before took them all out. Gives the
/// entry's new `(strikes, hold_until_ms)` and what to do.
///
/// A quarter or more back after being taken out is use: the hold starts at
/// [`HOLD_MS`] and doubles with each finding in a row, up to
/// [`HOLD_MOST_MS`]. A mirror that stayed out loses a strike, so one busy
/// minute does not mark it for the session.
#[allow(clippy::too_many_arguments)]
pub(crate) fn after_visit(taken: bool, strikes: u32, hold_until_ms: u64, made_ms: u64, resident: usize, len: usize, now_ms: u64, acts: bool) -> (u32, u64, Verdict) {
    let (mut strikes, mut hold_until_ms) = (strikes, hold_until_ms);
    if taken {
        if resident.saturating_mul(4) >= len.max(1) {
            strikes = strikes.saturating_add(1);
            let hold = HOLD_MS.saturating_mul(1u64 << (strikes - 1).min(16)).min(HOLD_MOST_MS);
            hold_until_ms = now_ms.saturating_add(hold);
        } else {
            strikes = strikes.saturating_sub(1);
        }
    }
    let take = acts && resident > 0 && now_ms >= hold_until_ms && now_ms >= made_ms.saturating_add(SETTLE_MS);
    (strikes, hold_until_ms, if take { Verdict::Take } else { Verdict::Leave })
}

/// The bytes of `[base, base + len)` in this process's working set.
pub(crate) fn resident_bytes(base: usize, len: usize) -> usize {
    use windows_sys::Win32::System::ProcessStatus::{K32QueryWorkingSetEx, PSAPI_WORKING_SET_EX_INFORMATION};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let pages = len.div_ceil(PAGE);
    // SAFETY: plain data, zero is a valid value of it.
    let mut asked: Vec<PSAPI_WORKING_SET_EX_INFORMATION> = vec![unsafe { std::mem::zeroed() }; pages];
    for (i, page) in asked.iter_mut().enumerate() {
        page.VirtualAddress = (base + i * PAGE) as *mut _;
    }
    // SAFETY: our process and a sized array the call fills in; it reads the
    // working set's bookkeeping, not the pages.
    let ok = unsafe { K32QueryWorkingSetEx(GetCurrentProcess(), asked.as_mut_ptr().cast(), size_of_val(asked.as_slice()) as u32) } != 0;
    if !ok {
        return len;
    }
    // SAFETY: the flags word of the union the call filled in; bit 0 says the page is valid.
    let valid = asked.iter().filter(|page| unsafe { page.VirtualAttributes.Flags } & 1 != 0).count();
    (valid * PAGE).min(len)
}

/// Takes `[base, base + len)` out of the working set. The pages stay what
/// they are: changed ones go to the file by the system's own writer, and a
/// touch brings any of them back.
pub(crate) fn take_out(base: usize, len: usize) {
    use windows_sys::Win32::System::Memory::VirtualUnlock;
    // SAFETY: a mapped view of ours, kept alive by the vault's lock. On pages
    // that are not locked the call fails (ERROR_NOT_LOCKED) after removing
    // them from the working set, which is what is asked of it here.
    unsafe { VirtualUnlock(base as *const _, len) };
}

/// One pass, from the engine's thread at each look: up to [`PASS_BYTES`] of
/// mirrors after the last pass's are measured, and with `acts` (the PC's
/// memory is short and no burst of loading is under way) the idle ones are
/// taken out of the working set.
pub(crate) fn pass(acts: bool) {
    if KNOWN.load(Relaxed) == 0 {
        return;
    }
    let started = std::time::Instant::now();
    let now = crate::host::now_ms();
    let ids: Vec<(u64, usize)> = {
        let vault = VAULT.lock().unwrap_or_else(|e| e.into_inner());
        let mut left = PASS_BYTES;
        let mut ids = Vec::new();
        for (&id, entry) in vault.entries.range(vault.cursor + 1..).chain(vault.entries.range(..=vault.cursor)) {
            if left == 0 {
                break;
            }
            left = left.saturating_sub(entry.len);
            ids.push((id, entry.len));
        }
        ids
    };
    for &(id, len) in &ids {
        // Measured a chunk a hold; the entry may go between two.
        let mut resident = 0usize;
        let mut gone = false;
        for at in (0..len).step_by(CHUNK) {
            let vault = VAULT.lock().unwrap_or_else(|e| e.into_inner());
            let Some(entry) = vault.entries.get(&id) else {
                gone = true;
                break;
            };
            resident += resident_bytes(entry.base + at, CHUNK.min(len - at));
        }
        if gone {
            continue;
        }
        let verdict = {
            let mut vault = VAULT.lock().unwrap_or_else(|e| e.into_inner());
            vault.cursor = id;
            let Some(entry) = vault.entries.get_mut(&id) else { continue };
            if entry.taken && resident > 0 {
                DONE[1].fetch_add(resident as u64, Relaxed);
            }
            let (strikes, hold_until_ms, verdict) =
                after_visit(entry.taken, entry.strikes, entry.hold_until_ms, entry.made_ms, resident, len, now, acts);
            if strikes > entry.strikes {
                DONE[2].fetch_add(1, Relaxed);
            }
            (entry.strikes, entry.hold_until_ms, entry.taken) = (strikes, hold_until_ms, false);
            RESIDENT.fetch_add(resident as u64, Relaxed);
            RESIDENT.fetch_sub(entry.resident as u64, Relaxed);
            entry.resident = resident;
            verdict
        };
        if verdict != Verdict::Take {
            continue;
        }
        for at in (0..len).step_by(CHUNK) {
            let vault = VAULT.lock().unwrap_or_else(|e| e.into_inner());
            let Some(entry) = vault.entries.get(&id) else {
                gone = true;
                break;
            };
            take_out(entry.base + at, CHUNK.min(len - at));
        }
        if gone {
            continue;
        }
        let mut vault = VAULT.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = vault.entries.get_mut(&id) {
            entry.taken = true;
            RESIDENT.fetch_sub(entry.resident as u64, Relaxed);
            entry.resident = 0;
            DONE[0].fetch_add(resident as u64, Relaxed);
        }
    }
    DONE[3].fetch_add(1, Relaxed);
    DONE[4].fetch_add(started.elapsed().as_micros() as u64, Relaxed);
}

/// The vault's numbers, in bytes where they are bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Numbers {
    /// In files now (commit not charged to the process).
    pub(crate) file: u64,
    /// Of them out of the working set as last measured (physical memory
    /// given back; the system's cache may still hold the pages).
    pub(crate) cold: u64,
    /// Since the start: taken out, found back at the next visit.
    pub(crate) taken: u64,
    pub(crate) back: u64,
    /// Mirrors found in use after being taken out (held as hot since).
    pub(crate) held: u64,
    /// Mirrors refused a file by the limit and by the disk's room.
    pub(crate) refused: [u64; 2],
    pub(crate) passes: u64,
    pub(crate) pass_us: u64,
}

pub(crate) fn numbers() -> Numbers {
    let known = KNOWN.load(Relaxed);
    Numbers {
        file: known,
        cold: known.saturating_sub(RESIDENT.load(Relaxed)),
        taken: DONE[0].load(Relaxed),
        back: DONE[1].load(Relaxed),
        held: DONE[2].load(Relaxed),
        refused: [REFUSED[0].load(Relaxed), REFUSED[1].load(Relaxed)],
        passes: DONE[3].load(Relaxed),
        pass_us: DONE[4].load(Relaxed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_limit_and_the_disks_room_each_refuse_a_file() {
        let gib = 1u64 << 30;
        assert_eq!(admits(gib, 0, 20 * gib, Some(100 * gib)), Ok(()));
        assert_eq!(admits(gib, 19 * gib, 20 * gib, Some(100 * gib)), Ok(()));
        assert_eq!(admits(gib + 1, 19 * gib, 20 * gib, Some(100 * gib)), Err(Refusal::Limit));
        assert_eq!(admits(gib, 0, 0, Some(100 * gib)), Err(Refusal::Limit), "a limit of nothing admits nothing");
        assert_eq!(admits(gib, 0, 20 * gib, Some(RESERVE + gib)), Ok(()));
        assert_eq!(admits(gib, 0, 20 * gib, Some(RESERVE + gib - 1)), Err(Refusal::Disk));
        assert_eq!(admits(gib, 0, 20 * gib, Some(0)), Err(Refusal::Disk), "a full disk");
        assert_eq!(admits(gib, 0, 20 * gib, None), Ok(()), "a disk that cannot be asked is as before");
        assert_eq!(admits(u64::MAX, u64::MAX, u64::MAX, None), Ok(()), "no overflow");
        assert_eq!(admits(u64::MAX, 0, u64::MAX, Some(u64::MAX)), Err(Refusal::Disk));
    }

    #[test]
    fn an_idle_mirror_goes_and_one_in_use_is_held_longer_each_time() {
        let len = 1 << 20;
        // Young: left. No pressure: left. Settled under pressure: taken.
        assert_eq!(after_visit(false, 0, 0, 1_000, len, len, 2_000, true).2, Verdict::Leave);
        assert_eq!(after_visit(false, 0, 0, 1_000, len, len, 10_000, false).2, Verdict::Leave);
        assert_eq!(after_visit(false, 0, 0, 1_000, len, len, 10_000, true), (0, 0, Verdict::Take));
        // Nothing in memory: nothing to take.
        assert_eq!(after_visit(false, 0, 0, 1_000, 0, len, 10_000, true).2, Verdict::Leave);
        // Taken and all back: a strike, held 30 s, then 60, 120 ... up to ten minutes.
        let mut now = 10_000;
        let (mut strikes, mut hold) = (0, 0);
        let mut holds = Vec::new();
        for _ in 0..7 {
            let (s, h, verdict) = after_visit(true, strikes, hold, 1_000, len, len, now, true);
            assert_eq!(verdict, Verdict::Leave, "found in use: not taken again at once");
            holds.push(h - now);
            (strikes, hold) = (s, h);
            // Just before the hold ends it is still left; at its end it goes.
            assert_eq!(after_visit(false, strikes, hold, 1_000, len, len, hold - 1, true).2, Verdict::Leave);
            assert_eq!(after_visit(false, strikes, hold, 1_000, len, len, hold, true).2, Verdict::Take);
            now = hold;
        }
        assert_eq!(holds, [30_000, 60_000, 120_000, 240_000, 480_000, 600_000, 600_000]);
        // Taken and under a quarter back: no strike, one forgiven, taken again.
        assert_eq!(after_visit(true, 3, 0, 1_000, len / 4 - 1, len, now, true), (2, 0, Verdict::Take));
        assert_eq!(after_visit(true, 0, 0, 1_000, 0, len, now, true), (0, 0, Verdict::Leave), "all still out");
    }

    #[test]
    fn a_swing_between_use_and_rest_takes_a_bounded_number_of_times() {
        // A mirror written again right after every taking, visited four times a second for ten minutes.
        let len = 1 << 20;
        let (mut strikes, mut hold, mut taken, mut takes) = (0, 0, false, 0);
        for step in 0..2400u64 {
            let now = 10_000 + step * 250;
            let (s, h, verdict) = after_visit(taken, strikes, hold, 0, len, len, now, true);
            (strikes, hold, taken) = (s, h, verdict == Verdict::Take);
            takes += u32::from(taken);
        }
        assert!(takes <= 5, "{takes} takings in ten minutes of a mirror always in use");
    }

    /// The pass on real file-backed views: equal bytes after the pages went
    /// and came back, writes made while cold kept, the working set measured
    /// before and after, a dropped mirror never touched again.
    #[test]
    fn mirrors_taken_out_keep_their_bytes_and_leave_the_working_set() {
        const LEN: usize = 96 << 20;
        let folder = tempfile::tempdir().unwrap();
        let mut stored = crate::fileback::MappedStorage::new(folder.path(), LEN).unwrap();
        let base = stored.as_mut_ptr();
        // SAFETY: the view owns LEN writable bytes until stored drops.
        let bytes = unsafe { std::slice::from_raw_parts_mut(base, LEN) };
        let value = |i: usize| (i as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15).to_le_bytes()[3];
        for (i, byte) in bytes.iter_mut().enumerate() {
            *byte = value(i);
        }
        let (ws_full, _) = crate::procmem::process_memory();
        assert_eq!(resident_bytes(base as usize, LEN), LEN, "written whole: in the working set whole");
        let started = std::time::Instant::now();
        take_out(base as usize, LEN);
        let took = started.elapsed();
        let left = resident_bytes(base as usize, LEN);
        let (ws_out, _) = crate::procmem::process_memory();
        assert!(left <= LEN / 16, "{} of {} MB still in the working set", left >> 20, LEN >> 20);
        // Written while cold: one page comes back, and the write is kept.
        bytes[5 * PAGE + 7] = 0xa5;
        assert!(resident_bytes(base as usize + 5 * PAGE, PAGE) == PAGE);
        // A byte of each page read: what bringing the mirror back costs
        // (from the system's cache here, nothing else having asked for the memory).
        let started = std::time::Instant::now();
        let touched = (0..LEN).step_by(PAGE).fold(0u64, |sum, at| sum + u64::from(std::hint::black_box(bytes[at])));
        let back = started.elapsed();
        std::hint::black_box(touched);
        assert_eq!(resident_bytes(base as usize, LEN), LEN, "read whole: back whole");
        let same = bytes.iter().enumerate().all(|(i, &b)| b == if i == 5 * PAGE + 7 { 0xa5 } else { value(i) });
        assert!(same, "every byte is what was written");
        eprintln!(
            "vault: {} MB mirror; working set {} MB with it, {} MB after taking it out ({:.1} ms); {} MB left in; every page brought back in {:.1} ms ({:.2} us a page), bytes equal",
            LEN >> 20, ws_full >> 20, ws_out >> 20, took.as_secs_f64() * 1e3, left >> 20, back.as_secs_f64() * 1e3,
            back.as_secs_f64() * 1e6 / (LEN / PAGE) as f64
        );
        assert!(ws_out + (LEN as u64) * 3 / 4 <= ws_full, "the working set fell by the mirror: {} to {} MB", ws_full >> 20, ws_out >> 20);
    }

    /// The registry under a pass and drops on other threads at once.
    #[test]
    fn mirrors_dropped_during_passes_are_never_touched_after() {
        const LEN: usize = 4 << 20;
        let folder = tempfile::tempdir().unwrap();
        let stop = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|scope| {
            scope.spawn(|| {
                while !stop.load(Relaxed) {
                    pass(true);
                }
            });
            for round in 0..40usize {
                let mut made: Vec<(crate::fileback::MappedStorage, Kept)> = (0..8)
                    .map(|_| {
                        let mut stored = crate::fileback::MappedStorage::new(folder.path(), LEN).unwrap();
                        let base = stored.as_mut_ptr();
                        // SAFETY: LEN writable bytes of the view.
                        unsafe { std::ptr::write_bytes(base, round as u8, LEN) };
                        let kept = keep(base, LEN);
                        (stored, kept)
                    })
                    .collect();
                for (stored, _) in &mut made {
                    // SAFETY: the same view, alive.
                    let bytes = unsafe { std::slice::from_raw_parts(stored.as_mut_ptr(), LEN) };
                    assert!(bytes.iter().all(|&b| b == round as u8));
                }
                // The place goes first, then the view: the order shadow.rs keeps.
                for (stored, kept) in made {
                    drop(kept);
                    drop(stored);
                }
            }
            stop.store(true, Relaxed);
        });
    }
}
