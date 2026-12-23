//! Turns startup apps on and off with the same per-entry flag Task Manager uses.
//! The entry itself is never deleted, so every change can be reversed here or in Task Manager.

use std::io;
use std::path::{Path, PathBuf};

use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, IPersistFile, STGM_READ};
use windows::Win32::System::Environment::ExpandEnvironmentStringsW;
use windows::Win32::UI::Shell::{FOLDERID_CommonStartup, FOLDERID_Startup, FOLDERID_System, FOLDERID_Windows, IShellLinkW, ShellLink};
use windows::core::{HSTRING, Interface};
use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, REG_BINARY, REG_EXPAND_SZ, REG_SZ};
use winreg::types::FromRegValue;
use winreg::{HKEY, RegKey, RegValue};

use crate::win;

#[derive(Clone, Debug)]
pub struct StartupEntry {
    pub name: String,
    pub value_name: String,
    pub command: String,
    /// None when the program is gone.
    pub exe: Option<PathBuf>,
    pub icon: Option<PathBuf>,
    pub publisher: Option<String>,
    pub for_all_users: bool,
    pub enabled: bool,
    /// The key under StartupApproved that holds the on/off flag.
    approved: &'static str,
    /// The process this entry ends up starting, without ".exe".
    pub process: Option<String>,
}

#[derive(Clone)]
pub struct StartupManager {
    base: String,
    user_only: bool,
}

impl Default for StartupManager {
    fn default() -> Self {
        Self { base: r"Software\Microsoft\Windows\CurrentVersion".into(), user_only: false }
    }
}

impl StartupManager {
    /// Tests use their own registry path, so they never touch real startup entries.
    pub fn at(base: &str) -> Self {
        Self { base: base.into(), user_only: true }
    }

    pub fn list(&self) -> Vec<StartupEntry> {
        let mut list = Vec::new();
        self.read_run_key(&mut list, HKEY_CURRENT_USER, &format!(r"{}\Run", self.base), "Run");
        if !self.user_only {
            self.read_run_key(&mut list, HKEY_LOCAL_MACHINE, &format!(r"{}\Run", self.base), "Run");
            self.read_run_key(&mut list, HKEY_LOCAL_MACHINE, r"Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Run", "Run32");
            self.read_folder(&mut list, win::known_folder(&FOLDERID_Startup), false);
            self.read_folder(&mut list, win::known_folder(&FOLDERID_CommonStartup), true);
        }
        list.sort_by_key(|e| e.name.to_lowercase());
        list
    }

    fn read_run_key(&self, list: &mut Vec<StartupEntry>, hive: HKEY, path: &str, approved: &'static str) {
        let Ok(key) = RegKey::predef(hive).open_subkey(path) else { return };
        for (value_name, value) in key.enum_values().flatten() {
            if value.vtype != REG_SZ && value.vtype != REG_EXPAND_SZ {
                continue;
            }
            let Ok(command) = String::from_reg_value(&value) else { continue };
            if value_name.trim().is_empty() || command.trim().is_empty() {
                continue;
            }
            let exe = parse_exe(&command);
            list.push(self.describe(value_name.clone(), value_name, command, exe, hive == HKEY_LOCAL_MACHINE, approved));
        }
    }

    fn read_folder(&self, list: &mut Vec<StartupEntry>, folder: Option<PathBuf>, for_all_users: bool) {
        let Some(Ok(files)) = folder.map(std::fs::read_dir) else { return };
        for file in files.flatten().map(|f| f.path()).filter(|p| p.is_file()) {
            let leaf = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
            if leaf.eq_ignore_ascii_case("desktop.ini") {
                continue;
            }
            let is_shortcut = file.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk"));
            let exe = if is_shortcut { resolve_shortcut(&file) } else { Some(file.clone()) };
            let command = file.to_string_lossy().into_owned();
            list.push(self.describe(stem(&file), leaf, command, exe, for_all_users, "StartupFolder"));
        }
    }

    fn describe(&self, fallback: String, value_name: String, command: String, exe: Option<PathBuf>, for_all_users: bool, approved: &'static str) -> StartupEntry {
        let mut entry = StartupEntry {
            name: fallback, value_name, command, exe: None, icon: None, publisher: None, for_all_users, enabled: true, approved, process: None,
        };
        if let Some(exe) = exe {
            let process = launched_process(&entry.command).unwrap_or_else(|| stem(&exe));
            let starts_itself = process.eq_ignore_ascii_case(&stem(&exe));
            let in_windows = win::known_folder(&FOLDERID_Windows)
                .is_some_and(|w| exe.to_string_lossy().to_lowercase().starts_with(&format!("{}\\", w.to_string_lossy().to_lowercase())));
            let about = win::about(&exe);
            // Some apps ship with the template text "TODO: <Company name>" still in place.
            entry.publisher = about.company.filter(|c| !in_windows && !c.starts_with("TODO"));
            // Launchers such as Update.exe or cmd.exe describe themselves, not the app they start.
            if let Some(description) = about.description.filter(|_| starts_itself && !in_windows) {
                entry.name = description;
            }
            entry.icon = if starts_itself { None } else { find_launched(&exe, &process) }.or_else(|| Some(exe.clone()));
            entry.process = Some(process);
            entry.exe = Some(exe);
        }
        entry.enabled = self.read_enabled(&entry);
        entry
    }

    fn approved_key(&self, entry: &StartupEntry) -> (RegKey, String) {
        let hive = if entry.for_all_users { HKEY_LOCAL_MACHINE } else { HKEY_CURRENT_USER };
        (RegKey::predef(hive), format!(r"{}\Explorer\StartupApproved\{}", self.base, entry.approved))
    }

    fn read_enabled(&self, entry: &StartupEntry) -> bool {
        let (hive, path) = self.approved_key(entry);
        let flag = hive.open_subkey(path).and_then(|key| key.get_raw_value(&entry.value_name));
        // No flag means never switched off. The lowest bit of the first byte marks "disabled".
        !flag.is_ok_and(|v| v.vtype == REG_BINARY && v.bytes.first().is_some_and(|b| b & 1 == 1))
    }

    /// Fails if Windows refuses, for example for all-user entries without administrator rights.
    pub fn set_enabled(&self, entry: &mut StartupEntry, enabled: bool) -> io::Result<()> {
        let (hive, path) = self.approved_key(entry);
        let (key, _) = hive.create_subkey(path)?;
        let old = key.get_raw_value(&entry.value_name).ok().and_then(|v| v.bytes.first().copied()).unwrap_or(2);
        let mut flag = vec![0u8; 12];
        flag[0] = if enabled { old & !1 } else { old | 1 };
        if !enabled {
            flag[4..].copy_from_slice(&win::now().to_le_bytes());
        }
        key.set_raw_value(&entry.value_name, &RegValue { bytes: flag.into(), vtype: REG_BINARY })?;
        entry.enabled = self.read_enabled(entry);
        Ok(())
    }
}

fn stem(path: &Path) -> String {
    path.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

/// Squirrel apps (Discord and others) start as: Update.exe --processStart App.exe
fn launched_process(command: &str) -> Option<String> {
    const FLAG: &str = "--processstart ";
    let at = command.to_ascii_lowercase().find(FLAG)?;
    let rest = command[at + FLAG.len()..].trim();
    let name = match rest.strip_prefix('"') {
        Some(quoted) => quoted.split('"').next(),
        None => rest.split(' ').next(),
    }?;
    (!name.is_empty()).then(|| stem(Path::new(name)))
}

/// Update.exe has a plain icon. The app itself sits next to it, in the newest folder named app-1.2.3.
fn find_launched(exe: &Path, process: &str) -> Option<PathBuf> {
    let mut versions: Vec<_> = std::fs::read_dir(exe.parent()?).ok()?.flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("app-"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    versions.sort_by_key(|(changed, _)| std::cmp::Reverse(*changed));
    versions.into_iter().map(|(_, folder)| folder.join(format!("{process}.exe"))).find(|p| p.is_file())
}

fn resolve_shortcut(file: &Path) -> Option<PathBuf> {
    let mut buffer = [0u16; 1024];
    // SAFETY: standard shell objects, used on this thread only.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        link.cast::<IPersistFile>().ok()?.Load(&HSTRING::from(file), STGM_READ).ok()?;
        link.GetPath(&mut buffer, std::ptr::null_mut(), 0).ok()?;
    }
    let target = win::text(&buffer);
    (!target.is_empty()).then(|| PathBuf::from(target))
}

fn expand(text: &str) -> String {
    let source = HSTRING::from(text);
    // SAFETY: the second call gets a buffer of the size the first one asked for.
    unsafe {
        let mut buffer = vec![0u16; ExpandEnvironmentStringsW(&source, None) as usize];
        ExpandEnvironmentStringsW(&source, Some(&mut buffer));
        win::text(&buffer)
    }
}

/// Finds the program in a command line. Returns None if it no longer exists.
pub fn parse_exe(command: &str) -> Option<PathBuf> {
    let text = expand(command);
    let text = text.trim();
    if let Some(quoted) = text.strip_prefix('"') {
        return find_file(quoted.split('"').next()?);
    }
    // Unquoted paths can contain spaces, so try a longer piece one word at a time.
    text.match_indices(' ').map(|(at, _)| at).chain([text.len()]).find_map(|end| find_file(&text[..end]))
}

fn find_file(name: &str) -> Option<PathBuf> {
    if name.is_empty() {
        return None;
    }
    let mut path = PathBuf::from(name);
    if !path.has_root() {
        path = win::known_folder(&FOLDERID_System)?.join(path);
    }
    if path.is_file() {
        return Some(path);
    }
    let with_exe = PathBuf::from(format!("{}.exe", path.display()));
    with_exe.is_file().then_some(with_exe)
}
