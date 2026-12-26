//! Finds big files. It only lists them; nothing here can delete.

use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use windows::Win32::Foundation::{GetLastError, HANDLE, NO_ERROR, SetLastError};
use windows::Win32::Storage::FileSystem::*;
use windows::Win32::System::WindowsProgramming::DRIVE_FIXED;
use windows::Win32::UI::Shell::FOLDERID_Windows;
use windows::core::{HSTRING, PCWSTR};

use crate::win;

#[derive(Clone, Debug)]
pub struct LargeFile {
    pub path: PathBuf,
    pub size: u64,
    /// In Windows file time.
    pub modified: u64,
}

const CLOUD_ONLY: u32 = FILE_ATTRIBUTE_OFFLINE.0 | FILE_ATTRIBUTE_RECALL_ON_OPEN.0 | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0;

/// The drives inside this PC, without memory sticks, discs and network drives.
pub fn drives() -> Vec<PathBuf> {
    // SAFETY: plain queries.
    let bits = unsafe { GetLogicalDrives() };
    (0..26)
        .filter(|i| bits & (1 << i) != 0)
        .map(|i| format!("{}:\\", (b'A' + i) as char))
        .filter(|d| unsafe { GetDriveTypeW(&HSTRING::from(d.as_str())) } == DRIVE_FIXED && Path::new(d).is_dir())
        .map(PathBuf::from)
        .collect()
}

struct Finder<'a> {
    pending: Mutex<Vec<Vec<u16>>>,
    found: Mutex<Vec<LargeFile>>,
    folders_left: AtomicUsize,
    folders_done: AtomicUsize,
    files_seen: AtomicU64,
    windows: String,
    min_bytes: u64,
    max: usize,
    stop: &'a AtomicBool,
    progress: &'a Progress<'a>,
    /// How many large files were known at the last report.
    reported: AtomicUsize,
}

/// Hears how many files were checked, in which folder the search is, and the largest files so far if there are new ones.
pub type Progress<'a> = dyn Fn(u64, String, Option<Vec<LargeFile>>) + Sync + 'a;

/// Returns the `max` largest files, or None when stopped.
pub fn find(roots: &[PathBuf], min_bytes: u64, max: usize, stop: &AtomicBool, progress: &Progress) -> Option<Vec<LargeFile>> {
    // The long form of a path must be complete and have only backslashes, which `absolute` takes care of.
    let wide = |p: &PathBuf| HSTRING::from(std::path::absolute(p).unwrap_or_else(|_| p.clone()).as_path()).to_vec();
    let finder = Finder {
        pending: Mutex::new(roots.iter().map(wide).collect()),
        found: Mutex::default(),
        folders_left: AtomicUsize::new(roots.len()),
        folders_done: AtomicUsize::new(0),
        files_seen: AtomicU64::new(0),
        windows: win::known_folder(&FOLDERID_Windows).unwrap_or_default().to_string_lossy().to_lowercase(),
        min_bytes,
        max,
        stop,
        progress,
        reported: AtomicUsize::new(0),
    };
    // Four at a time keeps a fast drive busy without making the PC feel slow.
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get().min(4));
    std::thread::scope(|scope| {
        for _ in 0..workers {
            scope.spawn(|| finder.work());
        }
    });
    if stop.load(Ordering::Relaxed) {
        return None;
    }
    Some(largest(finder.found.into_inner().unwrap_or_default(), max))
}

fn largest(mut found: Vec<LargeFile>, max: usize) -> Vec<LargeFile> {
    found.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.path.cmp(&b.path)));
    found.truncate(max);
    found
}

impl Finder<'_> {
    fn work(&self) {
        while self.folders_left.load(Ordering::Acquire) > 0 && !self.stop.load(Ordering::Relaxed) {
            let next = self.pending.lock().ok().and_then(|mut p| p.pop());
            let Some(folder) = next else {
                std::thread::sleep(Duration::from_millis(1));
                continue;
            };
            self.read(&folder);
            self.folders_left.fetch_sub(1, Ordering::AcqRel);
            if self.folders_done.fetch_add(1, Ordering::Relaxed) % 1000 == 999 {
                let found = self.found.lock().ok().filter(|f| self.reported.swap(f.len(), Ordering::Relaxed) != f.len()).map(|f| f.clone());
                (self.progress)(self.files_seen.load(Ordering::Relaxed), String::from_utf16_lossy(&folder), found.map(|f| largest(f, self.max)));
            }
        }
    }

    fn read(&self, folder: &[u16]) {
        let slash = b'\\' as u16;
        let mut prefix = folder.to_vec();
        if prefix.last() != Some(&slash) {
            prefix.push(slash);
        }
        // The \\?\ form reaches paths longer than 260 characters.
        let mut pattern: Vec<u16> = r"\\?\".encode_utf16().collect();
        pattern.extend_from_slice(&prefix);
        pattern.extend([b'*' as u16, 0]);

        let mut item = WIN32_FIND_DATAW::default();
        // SAFETY: the pattern ends in a zero, and `item` is a local of the type this info level fills in.
        let handle = unsafe {
            FindFirstFileExW(PCWSTR(pattern.as_ptr()), FindExInfoBasic, (&raw mut item).cast(), FindExSearchNameMatch, None, FIND_FIRST_EX_LARGE_FETCH)
        };
        let Ok(handle) = handle else { return }; // no access, or the folder vanished meanwhile
        let _close = FindHandle(handle);
        let mut folders = Vec::new();
        loop {
            self.look_at(&item, &prefix, &mut folders);
            // SAFETY: the handle stays open until `_close` goes.
            if unsafe { FindNextFileW(handle, &mut item) }.is_err() {
                break;
            }
        }
        if !folders.is_empty() {
            self.folders_left.fetch_add(folders.len(), Ordering::AcqRel);
            if let Ok(mut pending) = self.pending.lock() {
                pending.append(&mut folders);
            }
        }
    }

    fn look_at(&self, item: &WIN32_FIND_DATAW, prefix: &[u16], folders: &mut Vec<Vec<u16>>) {
        let length = item.cFileName.iter().position(|&c| c == 0).unwrap_or(item.cFileName.len());
        let name = &item.cFileName[..length];
        let dot = b'.' as u16;
        if name == [dot] || name == [dot, dot] {
            return;
        }
        let mut path = prefix.to_vec();
        path.extend_from_slice(name);
        let attributes = item.dwFileAttributes;
        if attributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0 {
            // Links lead to files counted elsewhere. Cloud folders are also marked as links but are real.
            let is_link = attributes & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 && attributes & CLOUD_ONLY == 0 && !is_cloud_tag(item.dwReserved0);
            if !is_link && String::from_utf16_lossy(&path).to_lowercase() != self.windows {
                folders.push(path);
            }
            return;
        }
        self.files_seen.fetch_add(1, Ordering::Relaxed);
        let size = (item.nFileSizeHigh as u64) << 32 | item.nFileSizeLow as u64;
        if size >= self.min_bytes {
            self.add(path, String::from_utf16_lossy(name), size, item);
        }
    }

    fn add(&self, path: Vec<u16>, name: String, size: u64, item: &WIN32_FIND_DATAW) {
        // Cloud-only files show a size but take no space on this drive.
        if item.dwFileAttributes & CLOUD_ONLY != 0 || ["pagefile.sys", "hiberfil.sys", "swapfile.sys"].contains(&name.to_lowercase().as_str()) {
            return;
        }
        let size = size_on_disk(&path).unwrap_or(size);
        if size < self.min_bytes {
            return;
        }
        let modified = (item.ftLastWriteTime.dwHighDateTime as u64) << 32 | item.ftLastWriteTime.dwLowDateTime as u64;
        if let Ok(mut found) = self.found.lock() {
            found.push(LargeFile { path: PathBuf::from(OsString::from_wide(&path)), size, modified });
        }
    }
}

struct FindHandle(HANDLE);

impl Drop for FindHandle {
    fn drop(&mut self) {
        // SAFETY: opened by FindFirstFileExW and closed only here.
        unsafe { let _ = FindClose(self.0); }
    }
}

/// OneDrive and other sync folders use link tags of the form 0x9000x01A.
fn is_cloud_tag(tag: u32) -> bool {
    tag & 0xFFFF_0FFF == 0x9000_001A
}

/// Virtual disks and compressed files can use far less space than their length says.
fn size_on_disk(path: &[u16]) -> Option<u64> {
    let mut full: Vec<u16> = r"\\?\".encode_utf16().collect();
    full.extend_from_slice(path);
    full.push(0);
    let mut high = 0;
    // SAFETY: the path ends in a zero. This number is also a valid size, so only the error code tells them apart.
    unsafe {
        SetLastError(NO_ERROR);
        let low = GetCompressedFileSizeW(PCWSTR(full.as_ptr()), Some(&mut high));
        let failed = low == u32::MAX && GetLastError() != NO_ERROR;
        (!failed).then_some((high as u64) << 32 | low as u64)
    }
}

/// Everything in a folder together. Links are not followed.
pub fn folder_size(folder: &Path) -> u64 {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    entries.filter_map(|e| Some((e.metadata().ok()?, e))).map(|(info, entry)| match () {
        _ if crate::cleaner::is_link(&info) => 0,
        _ if info.is_dir() => folder_size(&entry.path()),
        _ => info.len(),
    }).sum()
}
