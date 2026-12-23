//! Finds and removes files that can go. The rules that protect everything else live here too.

use std::fs;
use std::os::windows::fs::MetadataExt;
use std::path::{Path, PathBuf};

use windows::Win32::UI::Shell::*;
use windows::core::PCWSTR;
use winreg::RegKey;
use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};

use crate::{system, win};

/// The rule Windows Disk Cleanup uses: a temp file untouched for a week is not part of a running install.
const TEMP_AGE_DAYS: u64 = 7;

/// One folder a category may empty. The folder itself is never removed.
#[derive(Clone)]
pub struct CleanPath {
    pub root: PathBuf,
    /// 0 means any age.
    pub min_age_days: u64,
}

/// A program that must be closed first, so a live cache is never half deleted.
#[derive(Clone)]
pub struct Blocker {
    pub process: String,
    pub name: String,
}

#[derive(Clone, Default)]
pub struct CleanTarget {
    pub id: String,
    pub name: String,
    pub detail: String,
    pub on_by_default: bool,
    pub is_recycle_bin: bool,
    /// A program whose icon stands for this category, if any.
    pub icon: Option<PathBuf>,
    pub blocker: Option<Blocker>,
    pub paths: Vec<CleanPath>,
}

#[derive(Clone, Default, Debug)]
pub struct CleanResult {
    pub bytes: u64,
    pub files: u64,
    /// In use or protected.
    pub left_alone: u64,
    pub blocked: Option<String>,
}

pub fn build_targets() -> Vec<CleanTarget> {
    let local = win::known_folder(&FOLDERID_LocalAppData).unwrap_or_default();
    let windows = win::known_folder(&FOLDERID_Windows).unwrap_or_default();
    let program_data = win::known_folder(&FOLDERID_ProgramData).unwrap_or_default();
    if local.as_os_str().is_empty() || windows.as_os_str().is_empty() || program_data.as_os_str().is_empty() {
        return Vec::new(); // without these, every path below would point somewhere else
    }
    let any_age = |root: PathBuf| CleanPath { root, min_age_days: 0 };
    let existing = |paths: &[PathBuf]| paths.iter().filter(|p| p.is_dir()).cloned().map(any_age).collect::<Vec<_>>();
    let mut list = vec![
        CleanTarget {
            id: "temp".into(),
            name: "Temporary files".into(),
            detail: "Leftovers from apps and installers, untouched for 7 days or more.".into(),
            on_by_default: true,
            paths: vec![
                CleanPath { root: std::env::temp_dir(), min_age_days: TEMP_AGE_DAYS },
                CleanPath { root: windows.join("Temp"), min_age_days: TEMP_AGE_DAYS },
            ],
            ..Default::default()
        },
        CleanTarget {
            id: "reports".into(),
            name: "Crash dumps and error reports".into(),
            detail: "Diagnostic files saved when an app crashed.".into(),
            on_by_default: true,
            paths: vec![
                any_age(local.join("CrashDumps")),
                any_age(local.join(r"Microsoft\Windows\WER\ReportArchive")),
                any_age(local.join(r"Microsoft\Windows\WER\ReportQueue")),
                any_age(program_data.join(r"Microsoft\Windows\WER\ReportArchive")),
                any_age(program_data.join(r"Microsoft\Windows\WER\ReportQueue")),
            ],
            ..Default::default()
        },
    ];

    for (process, name, data) in [
        ("chrome", "Chrome", r"Google\Chrome\User Data"),
        ("msedge", "Edge", r"Microsoft\Edge\User Data"),
        ("brave", "Brave", r"BraveSoftware\Brave-Browser\User Data"),
    ] {
        let caches: Vec<PathBuf> = folders(&local.join(data))
            .filter(|p| p.file_name().is_some_and(|n| n == "Default" || n.to_string_lossy().to_lowercase().starts_with("profile ")))
            .flat_map(|p| [p.join("Cache"), p.join("Code Cache"), p.join("GPUCache")])
            .collect();
        list.extend(browser(process, name, existing(&caches)));
    }
    let caches: Vec<PathBuf> = folders(&local.join(r"Mozilla\Firefox\Profiles")).map(|p| p.join("cache2")).collect();
    list.extend(browser("firefox", "Firefox", existing(&caches)));

    let dev = existing(&[local.join(r"npm-cache\_cacache"), local.join(r"pip\Cache")]);
    if !dev.is_empty() {
        list.push(CleanTarget {
            id: "dev".into(),
            name: "npm and pip download caches".into(),
            detail: "Packages are downloaded again the next time a project needs them.".into(),
            paths: dev,
            ..Default::default()
        });
    }
    let shaders = existing(
        &["D3DSCache", r"NVIDIA\DXCache", r"NVIDIA\GLCache", r"AMD\DxCache", r"AMD\DxcCache", r"AMD\GLCache", r"AMD\VkCache"]
            .map(|p| local.join(p)),
    );
    if !shaders.is_empty() {
        list.push(CleanTarget {
            id: "shaders".into(),
            name: "Graphics shader cache".into(),
            detail: "Can grow very large. Games rebuild it, so they may stutter the first time you play again.".into(),
            paths: shaders,
            ..Default::default()
        });
    }
    list.push(CleanTarget {
        id: "bin".into(),
        name: "Recycle Bin".into(),
        detail: "Files you deleted earlier. Check the bin first if you might want something back.".into(),
        is_recycle_bin: true,
        ..Default::default()
    });
    list
}

fn browser(process: &str, name: &str, paths: Vec<CleanPath>) -> Option<CleanTarget> {
    (!paths.is_empty()).then(|| CleanTarget {
        id: process.into(),
        name: format!("{name} cache"),
        detail: "Saved copies of web pages. Passwords, history and sign-ins are not touched.".into(),
        on_by_default: true,
        icon: find_program(&format!("{process}.exe")),
        blocker: Some(Blocker { process: process.into(), name: name.into() }),
        paths,
        ..Default::default()
    })
}

fn folders(path: &Path) -> impl Iterator<Item = PathBuf> {
    fs::read_dir(path).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir())
}

fn find_program(exe: &str) -> Option<PathBuf> {
    [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE].into_iter().find_map(|hive| {
        let key = RegKey::predef(hive).open_subkey(format!(r"Software\Microsoft\Windows\CurrentVersion\App Paths\{exe}")).ok()?;
        let path = PathBuf::from(key.get_value::<String, _>("").ok()?.trim_matches('"'));
        path.is_file().then_some(path)
    })
}

pub fn scan(target: &CleanTarget) -> CleanResult {
    run(target, false)
}

pub fn clean(target: &CleanTarget) -> CleanResult {
    run(target, true)
}

fn run(target: &CleanTarget, delete: bool) -> CleanResult {
    if target.is_recycle_bin {
        return recycle_bin(delete);
    }
    let mut result = CleanResult::default();
    if let Some(blocker) = &target.blocker
        && system::is_running(&blocker.process)
    {
        result.blocked = Some(format!("{} is open. Close it to clean this.", blocker.name));
        if delete {
            return result;
        }
    }
    for path in &target.paths {
        if !is_safe_root(&path.root) {
            continue;
        }
        let before = (path.min_age_days > 0).then(|| win::now() - path.min_age_days * win::FILETIME_PER_DAY);
        walk(&path.root, before, delete, &mut result);
    }
    result
}

/// Refuses any folder that is, or contains, something that must never be emptied.
/// This matters because %TEMP% is a user setting and can point anywhere.
pub fn is_safe_root(root: &Path) -> bool {
    if root.as_os_str().is_empty() || !root.is_absolute() {
        return false;
    }
    let Ok(info) = fs::symlink_metadata(root) else { return false };
    if !info.is_dir() || is_link(&info) {
        return false;
    }
    // Checked both as written and as Windows resolves it: a short name such as C:\Users\SOMEON~1,
    // or a link higher up, can hide which folder this really is.
    for full in forms(root) {
        if full.starts_with(r"\\") {
            return false; // a network folder
        }
        let inside = |folder: &str, of: &str| format!("{folder}\\").starts_with(&format!("{of}\\"));
        if protected_folders().iter().any(|keep| inside(keep, &full)) || personal_folders().iter().any(|mine| inside(&full, mine)) {
            return false;
        }
    }
    true
}

/// The path as written and as Windows resolves it, in lower case and without a slash at the end.
fn forms(path: &Path) -> Vec<String> {
    let tidy = |p: PathBuf| {
        let text = p.to_string_lossy().to_lowercase();
        let text = text.strip_prefix(r"\\?\unc\").map(|rest| format!(r"\\{rest}")).unwrap_or(text);
        text.strip_prefix(r"\\?\").unwrap_or(&text).trim_end_matches('\\').to_owned()
    };
    let mut list: Vec<String> = [std::path::absolute(path), fs::canonicalize(path)].into_iter().flatten().map(tidy).collect();
    list.dedup();
    list
}

fn protected_folders() -> Vec<String> {
    let ids = [
        FOLDERID_Windows, FOLDERID_System, FOLDERID_SystemX86, FOLDERID_ProgramFiles, FOLDERID_ProgramFilesX86,
        FOLDERID_ProgramData, FOLDERID_Profile, FOLDERID_LocalAppData, FOLDERID_RoamingAppData,
    ];
    let mut list: Vec<String> = ids.iter().filter_map(win::known_folder).flat_map(|p| forms(&p)).collect();
    list.extend(personal_folders());
    list
}

fn personal_folders() -> Vec<String> {
    let ids = [FOLDERID_Documents, FOLDERID_Desktop, FOLDERID_Pictures, FOLDERID_Music, FOLDERID_Videos, FOLDERID_Downloads, FOLDERID_SkyDrive];
    let profile = win::known_folder(&FOLDERID_Profile);
    let usual = profile.iter().flat_map(|p| [p.join("Downloads"), p.join("OneDrive")]);
    ids.iter().filter_map(win::known_folder).chain(usual).flat_map(|p| forms(&p)).collect()
}

fn is_link(info: &fs::Metadata) -> bool {
    const REPARSE_POINT: u32 = 0x400;
    info.file_attributes() & REPARSE_POINT != 0
}

/// Uses the newest of created and modified: a file unpacked today from an old archive
/// keeps its old modified date but is still in use.
fn is_old(info: &fs::Metadata, before: Option<u64>) -> bool {
    before.is_none_or(|cutoff| info.last_write_time() < cutoff && info.creation_time() < cutoff)
}

/// Returns true when the folder ended up empty.
fn walk(dir: &Path, before: Option<u64>, delete: bool, result: &mut CleanResult) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        result.left_alone += 1;
        return false;
    };
    let mut empty = true;
    for entry in entries {
        let Ok(entry) = entry else { empty = false; continue };
        let Ok(info) = entry.metadata() else { empty = false; continue };

        // Junctions and symlinks can lead to real files elsewhere. Never follow or remove them.
        if is_link(&info) {
            empty = false;
            continue;
        }
        let path = entry.path();
        if info.is_dir() {
            let gone = walk(&path, before, delete, result) && delete && is_old(&info, before) && fs::remove_dir(&path).is_ok();
            empty &= gone;
            continue;
        }
        if !is_old(&info, before) {
            empty = false;
            continue;
        }
        if delete && !remove_file(&path, &info) {
            result.left_alone += 1;
            empty = false;
            continue;
        }
        result.bytes += info.len();
        result.files += 1;
    }
    empty
}

fn remove_file(path: &Path, info: &fs::Metadata) -> bool {
    let mut rights = info.permissions();
    if rights.readonly() {
        #[allow(clippy::permissions_set_readonly_false)] // on Windows this only clears the read-only mark
        rights.set_readonly(false);
        if fs::set_permissions(path, rights).is_err() {
            return false;
        }
    }
    fs::remove_file(path).is_ok()
}

fn recycle_bin(delete: bool) -> CleanResult {
    let mut info = SHQUERYRBINFO { cbSize: size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
    // SAFETY: the struct is a local with its size filled in.
    if unsafe { SHQueryRecycleBinW(PCWSTR::null(), &mut info) }.is_err() {
        return CleanResult::default();
    }
    let (bytes, files) = (info.i64Size.max(0) as u64, info.i64NumItems.max(0) as u64);
    if delete && files > 0 {
        let quiet = SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND;
        // SAFETY: no pointers are passed.
        if unsafe { SHEmptyRecycleBinW(None, PCWSTR::null(), quiet) }.is_err() {
            return CleanResult { left_alone: files, ..Default::default() };
        }
    }
    CleanResult { bytes, files, ..Default::default() }
}
