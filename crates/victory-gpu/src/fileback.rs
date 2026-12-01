//! Owned CPU bytes backed by a temporary file. The optional CPU sides of
//! two-sided GPU buffers can otherwise add several GiB of private commit.
//! These mappings are never imported into D3D12;
//! submission snapshots still carry the bytes the GPU consumes. The caller
//! validates the destination with the asset-policy guard before using it.

use std::fs::File;
use std::io;
use std::os::windows::io::AsRawHandle;
use std::path::Path;

use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP_WRITE, MEM_REPLACE_PLACEHOLDER, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile,
    MapViewOfFile3, PAGE_READWRITE, UnmapViewOfFile,
};

pub(crate) struct MappedStorage {
    at: MEMORY_MAPPED_VIEW_ADDRESS,
    // Unmapped before this handle closes and deletes the temporary file.
    _file: File,
}

impl MappedStorage {
    pub(crate) fn new(folder: &Path, len: usize) -> io::Result<Self> {
        Self::make(folder, len, None)
    }

    /// As [`MappedStorage::new`], with the view put where a placeholder of
    /// exactly `len` bytes (a multiple of the page size) is reserved at
    /// `at`: the pointer others hold to that address stays good, and nothing
    /// else can take the address in between (a mirror made late,
    /// `crate::shadow`'s `LazyMirror`). On an error the placeholder is as
    /// it was.
    pub(crate) fn new_at(folder: &Path, len: usize, at: *mut u8) -> io::Result<Self> {
        Self::make(folder, len, Some(at))
    }

    fn make(folder: &Path, len: usize, place: Option<*mut u8>) -> io::Result<Self> {
        if len == 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "empty file-backed CPU storage"));
        }
        let file = tempfile::tempfile_in(folder)?;
        file.set_len(len as u64)?;
        // SAFETY: our open, writable file has len zero-initialised bytes.
        // The view remains valid until Drop; the file stays open meanwhile.
        let at = unsafe {
            let section = CreateFileMappingW(file.as_raw_handle(), std::ptr::null(), PAGE_READWRITE, 0, 0, std::ptr::null());
            if section.is_null() {
                return Err(io::Error::last_os_error());
            }
            let at = match place {
                None => MapViewOfFile(section, FILE_MAP_WRITE, 0, 0, len),
                // The placeholder is replaced whole or not at all.
                Some(place) => MapViewOfFile3(
                    section,
                    std::ptr::null_mut(),
                    place.cast(),
                    0,
                    len,
                    MEM_REPLACE_PLACEHOLDER,
                    PAGE_READWRITE,
                    std::ptr::null_mut(),
                    0,
                ),
            };
            let error = at.Value.is_null().then(io::Error::last_os_error);
            CloseHandle(section);
            if let Some(error) = error {
                return Err(error);
            }
            at
        };
        Ok(Self { at, _file: file })
    }

    /// The caller must restrict concurrent writes to disjoint ranges and
    /// keep this storage alive while using the returned pointer.
    pub(crate) fn as_mut_ptr(&mut self) -> *mut u8 {
        self.at.Value.cast()
    }
}

impl Drop for MappedStorage {
    fn drop(&mut self) {
        // SAFETY: this is the live view created by new, owned by this value.
        unsafe { UnmapViewOfFile(self.at); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_snapshots_start_zero_and_keep_each_written_page() {
        let folder = tempfile::tempdir().unwrap();
        let len = 3 * 4096 + 37;
        let mut stored = MappedStorage::new(folder.path(), len).unwrap();
        // SAFETY: the view owns exactly len writable bytes until stored drops.
        let bytes = unsafe { std::slice::from_raw_parts_mut(stored.as_mut_ptr(), len) };
        assert!(bytes.iter().all(|&v| v == 0));
        for (i, byte) in bytes.iter_mut().enumerate() {
            *byte = i.wrapping_mul(71) as u8;
        }
        for (i, byte) in bytes.iter().enumerate() {
            assert_eq!(*byte, i.wrapping_mul(71) as u8);
        }
        drop(stored);
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 0);
    }

    /// A view put over a placeholder is at the placeholder's address, holds
    /// what is written, and leaves the address free again when dropped.
    #[test]
    fn a_view_takes_the_place_of_a_placeholder() {
        use windows_sys::Win32::System::Memory::{
            MEM_FREE, MEM_RESERVE, MEM_RESERVE_PLACEHOLDER, MEMORY_BASIC_INFORMATION, PAGE_NOACCESS, VirtualAlloc2, VirtualQuery,
        };
        let folder = tempfile::tempdir().unwrap();
        let len = 3 * 65536;
        // SAFETY: a fresh reservation of ours.
        let hole = unsafe {
            VirtualAlloc2(std::ptr::null_mut(), std::ptr::null(), len, MEM_RESERVE | MEM_RESERVE_PLACEHOLDER, PAGE_NOACCESS, std::ptr::null_mut(), 0)
        };
        assert!(!hole.is_null());
        // A length that is not the placeholder's is refused, and the
        // placeholder stays.
        assert!(MappedStorage::new_at(folder.path(), len - 65536, hole.cast()).is_err());
        let mut stored = MappedStorage::new_at(folder.path(), len, hole.cast()).unwrap();
        assert_eq!(stored.as_mut_ptr(), hole.cast());
        // SAFETY: the view owns exactly len writable bytes until stored drops.
        let bytes = unsafe { std::slice::from_raw_parts_mut(stored.as_mut_ptr(), len) };
        assert!(bytes.iter().all(|&v| v == 0));
        bytes[len - 1] = 7;
        assert_eq!(bytes[len - 1], 7);
        drop(stored);
        // The view's end freed the address.
        // SAFETY: a query of an address, into a struct of ours.
        let state = unsafe {
            let mut info: MEMORY_BASIC_INFORMATION = std::mem::zeroed();
            VirtualQuery(hole, &mut info, size_of::<MEMORY_BASIC_INFORMATION>());
            info.State
        };
        assert_eq!(state, MEM_FREE);
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 0);
    }

    #[test]
    fn empty_snapshots_are_rejected_without_creating_a_file() {
        let folder = tempfile::tempdir().unwrap();
        assert!(MappedStorage::new(folder.path(), 0).is_err());
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), 0);
    }
}
