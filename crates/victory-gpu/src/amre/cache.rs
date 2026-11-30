//! A cache of transformed bytes by what they were made from: for now, the
//! linear bytes of a title texture detiled on the PC (`texture.rs`
//! `Staging::detile`), kept in memory, so that a texture let go and made
//! again with the same content is copied instead of walked again.
//!
//! What the layer caches already is something else and stays as it is:
//! translated shaders and host pipelines on disk (`shader_cache.rs`,
//! `pipeline/library.rs`, `pipeline/known.rs`), and under the cache folder
//! `images` (the title's executable as prepared by the loader) and
//! `cpu-mirrors` (file-backed pages, `VICTORY_FILE_BACKED_PAGES`). None of
//! them holds a transformed resource.
//!
//! The key names everything the bytes depend on and nothing else: the
//! transform and its version, this build, the shape (layout, formats,
//! footprints: whatever the caller's `shape` words say) and the content
//! itself, hashed. A texture whose memory changes has another key; a
//! build that detiles differently has another key; nothing is ever looked
//! up by address or by name. The card and its driver are not in it: a
//! detile on the PC does not depend on them.
//!
//! In memory only, bounded ([`Cache::set_capacity`]), least recently used
//! out first, emptied when memory is short ([`pressure`]). Off unless
//! `VICTORY_AMRE_CACHE=1` in the adaptive mode. The on-disk form
//! ([`disk`]) is written and tested with made-up bytes and is built into
//! tests only: nothing derived from a title is stored on disk by this
//! until its owner says so.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

/// The version of the detile transform as cached: raised when the bytes a
/// detile produces for the same input change.
pub(crate) const DETILE_VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Key([u8; 32]);

impl Key {
    /// The key of `content` transformed by `transform` at `version`, in a
    /// shape said by `shape`, by build `build`.
    pub(crate) fn new(transform: &str, version: u32, build: &str, shape: &[u64], content: &[u8]) -> Key {
        let mut h = blake3::Hasher::new();
        // Each part with its length before it: no two lists of parts give
        // the same bytes to the hash.
        for part in [transform.as_bytes(), build.as_bytes()] {
            h.update(&(part.len() as u64).to_le_bytes());
            h.update(part);
        }
        h.update(&version.to_le_bytes());
        h.update(&(shape.len() as u64).to_le_bytes());
        for word in shape {
            h.update(&word.to_le_bytes());
        }
        h.update(&(content.len() as u64).to_le_bytes());
        h.update(content);
        Key(*h.finalize().as_bytes())
    }

    #[cfg(test)]
    fn hex(&self) -> String {
        self.0.iter().map(|b| format!("{b:02x}")).collect()
    }
}

struct Entry {
    bytes: Arc<Vec<u8>>,
    used: u64,
}

#[derive(Default)]
struct Inner {
    entries: HashMap<Key, Entry>,
    bytes: u64,
    clock: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Stats {
    pub(crate) hits: u64,
    pub(crate) misses: u64,
    pub(crate) bytes: u64,
    pub(crate) entries: u64,
    pub(crate) evicted: u64,
    /// Entries found with a length other than asked for, and dropped.
    pub(crate) corrupt: u64,
}

pub(crate) struct Cache {
    inner: Mutex<Inner>,
    capacity: AtomicU64,
    hits: AtomicU64,
    misses: AtomicU64,
    evicted: AtomicU64,
    corrupt: AtomicU64,
}

impl Cache {
    pub(crate) fn new(capacity: u64) -> Cache {
        Cache {
            inner: Mutex::new(Inner::default()),
            capacity: AtomicU64::new(capacity),
            hits: AtomicU64::new(0),
            misses: AtomicU64::new(0),
            evicted: AtomicU64::new(0),
            corrupt: AtomicU64::new(0),
        }
    }

    /// The bytes kept under `key`, if they are `len` long. An entry of
    /// another length is not what the caller's shape describes: dropped,
    /// counted, and a miss.
    pub(crate) fn get(&self, key: &Key, len: usize) -> Option<Arc<Vec<u8>>> {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.clock += 1;
        let clock = inner.clock;
        let found = match inner.entries.get_mut(key) {
            Some(entry) if entry.bytes.len() == len => {
                entry.used = clock;
                Some(entry.bytes.clone())
            }
            Some(_) => {
                let gone = inner.entries.remove(key).map_or(0, |e| e.bytes.len() as u64);
                inner.bytes -= gone;
                self.corrupt.fetch_add(1, Relaxed);
                None
            }
            None => None,
        };
        match &found {
            Some(_) => self.hits.fetch_add(1, Relaxed),
            None => self.misses.fetch_add(1, Relaxed),
        };
        found
    }

    /// Keeps `bytes` under `key`. Not kept: more than a quarter of the
    /// capacity in one entry. Whatever was used least recently goes until
    /// it fits.
    pub(crate) fn put(&self, key: Key, bytes: impl Into<Vec<u8>>) -> bool {
        let bytes: Vec<u8> = bytes.into();
        let capacity = self.capacity.load(Relaxed);
        let len = bytes.len() as u64;
        if len == 0 || len > capacity / 4 {
            return false;
        }
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.clock += 1;
        let clock = inner.clock;
        if let Some(old) = inner.entries.insert(key, Entry { bytes: Arc::new(bytes), used: clock }) {
            inner.bytes -= old.bytes.len() as u64;
        }
        inner.bytes += len;
        self.trim(&mut inner, capacity);
        true
    }

    fn trim(&self, inner: &mut Inner, capacity: u64) {
        while inner.bytes > capacity {
            let Some(oldest) = inner.entries.iter().min_by_key(|(_, e)| e.used).map(|(k, _)| *k) else { break };
            if let Some(gone) = inner.entries.remove(&oldest) {
                inner.bytes -= gone.bytes.len() as u64;
                self.evicted.fetch_add(1, Relaxed);
            }
        }
    }

    /// Forgets `key` (its source is known to be gone for good). The run
    /// itself never needs to: a source that changed has another key, and
    /// what is not asked for again ages out.
    #[cfg(test)]
    pub(crate) fn invalidate(&self, key: &Key) -> bool {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        match inner.entries.remove(key) {
            Some(gone) => {
                inner.bytes -= gone.bytes.len() as u64;
                true
            }
            None => false,
        }
    }

    /// The most bytes kept from now on; what is over goes at once.
    pub(crate) fn set_capacity(&self, capacity: u64) {
        self.capacity.store(capacity, Relaxed);
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        self.trim(&mut inner, capacity);
    }

    pub(crate) fn stats(&self) -> Stats {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        Stats {
            hits: self.hits.load(Relaxed),
            misses: self.misses.load(Relaxed),
            bytes: inner.bytes,
            entries: inner.entries.len() as u64,
            evicted: self.evicted.load(Relaxed),
            corrupt: self.corrupt.load(Relaxed),
        }
    }
}

/// The capacity asked for (`VICTORY_AMRE_CACHE_MB`, 16 to 2048; 256 without it).
fn asked_capacity() -> u64 {
    static ASKED: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *ASKED.get_or_init(|| {
        let mb = std::env::var("VICTORY_AMRE_CACHE_MB").ok().and_then(|v| v.trim().parse::<u64>().ok()).unwrap_or(256);
        mb.clamp(16, 2048) << 20
    })
}

/// The run's cache of detiled bytes.
pub(crate) fn global() -> &'static Cache {
    static CACHE: std::sync::OnceLock<Cache> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| Cache::new(asked_capacity()))
}

/// The capacity a pressure state leaves of the one asked for: all of it
/// while there is room, a quarter when memory is being watched, none when
/// it is short (the cache is the PC's memory spent to save time: the
/// first thing to give back).
pub(crate) fn capacity_under(state: super::budget::State, asked: u64) -> u64 {
    use super::budget::State;
    match state {
        State::Normal => asked,
        State::Recovery | State::Elevated => asked / 4,
        State::High | State::Critical => 0,
    }
}

/// The engine's look: the cache follows the pressure state.
pub(crate) fn pressure(state: super::budget::State) {
    if !super::modules().cache {
        return;
    }
    static LAST: AtomicU64 = AtomicU64::new(u64::MAX);
    if LAST.swap(state as u64, Relaxed) != state as u64 {
        global().set_capacity(capacity_under(state, asked_capacity()));
    }
}

/// The cache on disk: a folder of files named by their keys. Built into
/// tests only (see the module's note); the form is fixed here so that it
/// is tested before anything real is ever written with it.
///
/// A file: `AMRC`, the form's version, the payload's length, the
/// payload's BLAKE3, the payload. Written beside its place under another
/// name and renamed onto it, so that a reader sees a whole file or none.
/// A file that does not check is removed and is a miss.
#[cfg(test)]
pub(crate) mod disk {
    use super::Key;
    use std::io::Write;
    use std::path::{Path, PathBuf};

    const MAGIC: &[u8; 4] = b"AMRC";
    const FORM: u32 = 1;
    const HEAD: usize = 4 + 4 + 8 + 32;

    pub(crate) struct Store {
        dir: PathBuf,
        pub(crate) corrupt: u64,
    }

    impl Store {
        /// A store in `dir`, which must lie outside every source tree.
        pub(crate) fn open(dir: &Path) -> std::io::Result<Store> {
            if crate::amre::telemetry::inside_source_tree(dir) {
                return Err(std::io::Error::other("a cache folder inside a source tree"));
            }
            std::fs::create_dir_all(dir)?;
            Ok(Store { dir: dir.to_path_buf(), corrupt: 0 })
        }

        fn path(&self, key: &Key) -> PathBuf {
            self.dir.join(format!("{}.amrc", key.hex()))
        }

        pub(crate) fn put(&self, key: &Key, payload: &[u8]) -> std::io::Result<()> {
            let place = self.path(key);
            let beside = place.with_extension(format!("tmp-{}", std::process::id()));
            let written = (|| {
                let mut file = std::fs::File::create(&beside)?;
                file.write_all(MAGIC)?;
                file.write_all(&FORM.to_le_bytes())?;
                file.write_all(&(payload.len() as u64).to_le_bytes())?;
                file.write_all(blake3::hash(payload).as_bytes())?;
                file.write_all(payload)?;
                file.sync_all()?;
                std::fs::rename(&beside, &place)
            })();
            if written.is_err() {
                let _ = std::fs::remove_file(&beside);
            }
            written
        }

        /// The payload under `key`, checked; `None` (and the file removed)
        /// when it is short, of another form, or does not hash to what it says.
        pub(crate) fn get(&mut self, key: &Key) -> Option<Vec<u8>> {
            let place = self.path(key);
            let bytes = std::fs::read(&place).ok()?;
            let whole = (|| {
                let head = bytes.get(..HEAD)?;
                if &head[..4] != MAGIC || head[4..8] != FORM.to_le_bytes() {
                    return None;
                }
                let len = u64::from_le_bytes(head[8..16].try_into().ok()?) as usize;
                let payload = bytes.get(HEAD..)?;
                (payload.len() == len && blake3::hash(payload).as_bytes()[..] == head[16..48]).then(|| payload.to_vec())
            })();
            if whole.is_none() {
                self.corrupt += 1;
                let _ = std::fs::remove_file(&place);
            }
            whole
        }

        /// Removes the oldest files until at most `most` bytes are left,
        /// and whatever a writer left unfinished. Only files of this form's
        /// names are touched. The bytes left.
        pub(crate) fn clean(&self, most: u64) -> std::io::Result<u64> {
            let mut files = Vec::new();
            for entry in std::fs::read_dir(&self.dir)? {
                let entry = entry?;
                let path = entry.path();
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.contains(".tmp-") {
                    let _ = std::fs::remove_file(&path);
                } else if name.ends_with(".amrc") {
                    let meta = entry.metadata()?;
                    files.push((meta.modified()?, meta.len(), path));
                }
            }
            files.sort();
            let mut left: u64 = files.iter().map(|f| f.1).sum();
            for (_, len, path) in files {
                if left <= most {
                    break;
                }
                if std::fs::remove_file(&path).is_ok() {
                    left -= len;
                }
            }
            Ok(left)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::amre::budget::State;

    const MIB: u64 = 1 << 20;

    fn key(content: &[u8]) -> Key {
        Key::new("detile", DETILE_VERSION, "build-a", &[256, 256, 9, 4], content)
    }

    #[test]
    fn what_was_put_is_found_and_nothing_else() {
        let c = Cache::new(64 * MIB);
        assert!(c.get(&key(b"one"), 3).is_none());
        assert!(c.put(key(b"one"), b"ONE"));
        assert_eq!(&*c.get(&key(b"one"), 3).unwrap(), b"ONE");
        assert!(c.get(&key(b"two"), 3).is_none());
        let s = c.stats();
        assert_eq!((s.hits, s.misses, s.entries, s.bytes), (1, 2, 1, 3));
    }

    #[test]
    fn every_part_of_the_key_tells_entries_apart() {
        let base = Key::new("detile", 1, "build-a", &[256, 256, 9, 4], b"content");
        // Content that changed (a stale entry must never be served for it).
        assert_ne!(base, Key::new("detile", 1, "build-a", &[256, 256, 9, 4], b"contenT"));
        // The transform's version, the transform, the build.
        assert_ne!(base, Key::new("detile", 2, "build-a", &[256, 256, 9, 4], b"content"));
        assert_ne!(base, Key::new("tile", 1, "build-a", &[256, 256, 9, 4], b"content"));
        assert_ne!(base, Key::new("detile", 1, "build-b", &[256, 256, 9, 4], b"content"));
        // The shape: a size, the number of words.
        assert_ne!(base, Key::new("detile", 1, "build-a", &[256, 128, 9, 4], b"content"));
        assert_ne!(base, Key::new("detile", 1, "build-a", &[256, 256, 9], b"content"));
        // Parts that would run together without their lengths.
        assert_ne!(Key::new("ab", 1, "c", &[], b""), Key::new("a", 1, "bc", &[], b""));
        assert_ne!(Key::new("a", 1, "b", &[1], b""), Key::new("a", 1, "b", &[], &1u64.to_le_bytes()));
        assert_eq!(base, Key::new("detile", 1, "build-a", &[256, 256, 9, 4], b"content"));
    }

    #[test]
    fn a_source_that_changed_is_a_miss_not_the_old_bytes() {
        let c = Cache::new(64 * MIB);
        let mut source = vec![7u8; 4096];
        c.put(key(&source), [1; 64]);
        source[100] = 8;
        assert!(c.get(&key(&source), 64).is_none(), "served for a source that changed");
        source[100] = 7;
        assert!(c.get(&key(&source), 64).is_some());
    }

    #[test]
    fn the_least_recently_used_goes_first_and_the_bound_holds() {
        let c = Cache::new(4 * MIB);
        let entry = vec![0u8; MIB as usize];
        for i in 0..4u8 {
            assert!(c.put(key(&[i]), entry.clone()));
        }
        // The first is used again: the second is now the oldest.
        assert!(c.get(&key(&[0]), entry.len()).is_some());
        assert!(c.put(key(&[4]), entry.clone()));
        assert!(c.get(&key(&[1]), entry.len()).is_none());
        for i in [0u8, 2, 3, 4] {
            assert!(c.get(&key(&[i]), entry.len()).is_some(), "entry {i} was dropped");
        }
        let s = c.stats();
        assert!(s.bytes <= 4 * MIB);
        assert_eq!((s.entries, s.evicted), (4, 1));
    }

    #[test]
    fn one_entry_never_takes_more_than_a_quarter() {
        let c = Cache::new(4 * MIB);
        assert!(!c.put(key(b"big"), vec![0u8; MIB as usize + 1]));
        assert!(!c.put(key(b"none"), Vec::new()));
        assert_eq!(c.stats().entries, 0);
    }

    #[test]
    fn putting_a_key_again_replaces_and_counts_its_bytes_once() {
        let c = Cache::new(64 * MIB);
        c.put(key(b"k"), [0; 100]);
        c.put(key(b"k"), [0; 300]);
        assert_eq!(c.stats().bytes, 300);
        assert!(c.invalidate(&key(b"k")));
        assert!(!c.invalidate(&key(b"k")));
        assert_eq!(c.stats().bytes, 0);
    }

    #[test]
    fn an_entry_of_another_length_is_dropped_not_served() {
        let c = Cache::new(64 * MIB);
        c.put(key(b"k"), [0; 100]);
        assert!(c.get(&key(b"k"), 200).is_none());
        let s = c.stats();
        assert_eq!((s.corrupt, s.entries, s.bytes), (1, 0, 0));
    }

    #[test]
    fn pressure_empties_it_and_room_gives_the_capacity_back() {
        assert_eq!(capacity_under(State::Normal, 256 * MIB), 256 * MIB);
        assert_eq!(capacity_under(State::Elevated, 256 * MIB), 64 * MIB);
        assert_eq!(capacity_under(State::Recovery, 256 * MIB), 64 * MIB);
        assert_eq!(capacity_under(State::High, 256 * MIB), 0);
        assert_eq!(capacity_under(State::Critical, 256 * MIB), 0);
        let c = Cache::new(8 * MIB);
        for i in 0..6u8 {
            c.put(key(&[i]), vec![0u8; MIB as usize]);
        }
        c.set_capacity(0);
        assert_eq!(c.stats().bytes, 0);
        // With no capacity nothing is kept.
        assert!(!c.put(key(b"x"), [0; 16]));
        c.set_capacity(8 * MIB);
        assert!(c.put(key(b"x"), [0; 16]));
    }

    #[test]
    fn readers_and_writers_on_many_threads_keep_the_bound() {
        let c = std::sync::Arc::new(Cache::new(2 * MIB));
        let threads: Vec<_> = (0..8u8)
            .map(|t| {
                let c = c.clone();
                std::thread::spawn(move || {
                    for i in 0..400u32 {
                        let k = key(&[t % 4, (i % 16) as u8]);
                        match c.get(&k, 64 * 1024) {
                            Some(bytes) => assert!(bytes.iter().all(|&b| b == (i % 16) as u8)),
                            None => {
                                c.put(k, vec![(i % 16) as u8; 64 * 1024]);
                            }
                        }
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        let s = c.stats();
        assert!(s.bytes <= 2 * MIB);
        assert_eq!(s.hits + s.misses, 3200);
    }

    #[test]
    fn the_disk_form_gives_back_what_was_written() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = disk::Store::open(dir.path()).unwrap();
        let payload: Vec<u8> = (0..100_000u32).map(|i| (i * 31) as u8).collect();
        store.put(&key(b"a"), &payload).unwrap();
        assert_eq!(store.get(&key(b"a")).unwrap(), payload);
        assert!(store.get(&key(b"b")).is_none());
        assert_eq!(store.corrupt, 0);
        // Nothing is left of the name it was written under.
        let names: Vec<String> = std::fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(names.len(), 1);
        assert!(names[0].ends_with(".amrc"));
    }

    #[test]
    fn a_damaged_file_is_a_miss_and_is_removed() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = disk::Store::open(dir.path()).unwrap();
        let payload = vec![5u8; 4096];
        let damage: [&dyn Fn(&mut Vec<u8>); 5] = [
            // A byte of the payload, the length, the magic, the form; a file cut short.
            &|f| f[2000] ^= 1,
            &|f| f[8] ^= 1,
            &|f| f[0] = b'X',
            &|f| f[4] = 9,
            &|f| f.truncate(1000),
        ];
        for (i, damage) in damage.iter().enumerate() {
            let k = key(&[i as u8]);
            store.put(&k, &payload).unwrap();
            let path = std::fs::read_dir(dir.path()).unwrap().next().unwrap().unwrap().path();
            let mut file = std::fs::read(&path).unwrap();
            damage(&mut file);
            std::fs::write(&path, &file).unwrap();
            assert!(store.get(&k).is_none(), "damage {i} was served");
            assert!(!path.exists(), "damage {i}: the file was left");
            // And the next put and get of the key work again.
            store.put(&k, &payload).unwrap();
            assert_eq!(store.get(&k).unwrap(), payload);
            std::fs::remove_file(&path).unwrap();
        }
        assert_eq!(store.corrupt, 5);
        // A file too short to hold a head.
        let k = key(b"short");
        store.put(&k, &payload).unwrap();
        let path = std::fs::read_dir(dir.path()).unwrap().next().unwrap().unwrap().path();
        std::fs::write(&path, b"AM").unwrap();
        assert!(store.get(&k).is_none());
    }

    #[test]
    fn cleaning_keeps_the_newest_within_the_bound_and_takes_leftovers() {
        let dir = tempfile::tempdir().unwrap();
        let store = disk::Store::open(dir.path()).unwrap();
        for i in 0..5u8 {
            store.put(&key(&[i]), &vec![i; 10_000]).unwrap();
            // (File times are coarse on some volumes.)
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        std::fs::write(dir.path().join("abc.tmp-1234"), b"unfinished").unwrap();
        std::fs::write(dir.path().join("notes.txt"), b"someone else's").unwrap();
        let left = store.clean(25_000).unwrap();
        assert!(left <= 25_000 && left > 0);
        let mut store = store;
        assert!(store.get(&key(&[0])).is_none());
        assert!(store.get(&key(&[4])).is_some());
        assert!(!dir.path().join("abc.tmp-1234").exists());
        assert!(dir.path().join("notes.txt").exists(), "a file that is not the cache's was removed");
    }

    #[test]
    fn a_store_inside_a_source_tree_is_refused() {
        let tree = tempfile::tempdir().unwrap();
        std::fs::write(tree.path().join(".victory-root"), "marker").unwrap();
        assert!(disk::Store::open(&tree.path().join("cache")).is_err());
    }
}
