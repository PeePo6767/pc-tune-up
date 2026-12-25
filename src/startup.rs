//! Turns startup apps on and off with the same per-entry flag Task Manager uses.
//! The entry itself is never deleted, so every change can be reversed here or in Task Manager.
//! Apps from the Microsoft Store keep their flag somewhere else, but it works the same way.

use std::io;
use std::path::{Path, PathBuf};

use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, IPersistFile, STGM_READ};
use windows::Win32::System::Environment::ExpandEnvironmentStringsW;
use windows::Win32::UI::Shell::{FOLDERID_CommonStartup, FOLDERID_Startup, FOLDERID_System, FOLDERID_Windows, IShellLinkW, SHLoadIndirectString, ShellLink};
use windows::core::{HSTRING, Interface};
use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WRITE, REG_BINARY, REG_EXPAND_SZ, REG_SZ};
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
    flag: Flag,
    /// The process this entry ends up starting, without ".exe".
    pub process: Option<String>,
}

/// Where the on/off flag of an entry is kept.
#[derive(Clone, Debug)]
enum Flag {
    /// The key under StartupApproved.
    Approved(&'static str),
    /// The key of a Store app's startup task.
    Store(String),
}

/// What the flag of a Store app can say.
mod state {
    pub const OFF: u32 = 1;
    pub const ON: u32 = 2;
    pub const FORCED_OFF: u32 = 3;
    pub const FORCED_ON: u32 = 4;
}

#[derive(Clone)]
pub struct StartupManager {
    base: String,
    /// Where Windows keeps track of Store apps.
    store: String,
    user_only: bool,
}

impl Default for StartupManager {
    fn default() -> Self {
        Self {
            base: r"Software\Microsoft\Windows\CurrentVersion".into(),
            store: r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel".into(),
            user_only: false,
        }
    }
}

impl StartupManager {
    /// Tests use their own registry path, so they never touch real startup entries.
    pub fn at(base: &str) -> Self {
        Self { base: base.into(), store: format!(r"{base}\AppModel"), user_only: true }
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
        self.read_store_apps(&mut list);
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

    /// An app only counts when its own description names the startup task, because Windows keeps other things here too.
    fn read_store_apps(&self, list: &mut Vec<StartupEntry>) {
        let user = RegKey::predef(HKEY_CURRENT_USER);
        let Ok(packages) = user.open_subkey(format!(r"{}\Repository\Packages", self.store)) else { return };
        for package in packages.enum_keys().flatten() {
            // Name_version_processor_resources_publisher. The family leaves out everything in between.
            let (Some((name, _)), Some((_, publisher))) = (package.split_once('_'), package.rsplit_once('_')) else { continue };
            let family = format!(r"{}\SystemAppData\{name}_{publisher}", self.store);
            let Ok(data) = user.open_subkey(&family) else { continue };
            let tasks: Vec<String> = data.enum_keys().flatten()
                .filter(|task| data.open_subkey(task).is_ok_and(|key| key.get_value::<u32, _>("State").is_ok()))
                .collect();
            if tasks.is_empty() {
                continue;
            }
            let Ok(root) = packages.open_subkey(&package).and_then(|key| key.get_value::<String, _>("PackageRootFolder")) else { continue };
            let root = PathBuf::from(root);
            let Ok(manifest) = std::fs::read_to_string(root.join("AppxManifest.xml")) else { continue };
            for task in tasks {
                let Some(found) = find_task(&manifest, &task) else { continue };
                let text = |raw: &str| resolve_text(&package, name, raw);
                let exe = found.executable.map(|file| root.join(file));
                let mut entry = StartupEntry {
                    name: found.name.as_deref().and_then(text).unwrap_or_else(|| name.rsplit('.').next().unwrap_or(name).to_owned()),
                    value_name: task.clone(),
                    command: exe.as_ref().unwrap_or(&root).to_string_lossy().into_owned(),
                    icon: exe.clone(),
                    process: exe.as_deref().map(stem),
                    exe: Some(exe.unwrap_or_else(|| root.clone())),
                    publisher: found.publisher.as_deref().and_then(text),
                    for_all_users: false,
                    enabled: true,
                    flag: Flag::Store(format!(r"{family}\{task}")),
                };
                entry.enabled = self.read_enabled(&entry);
                list.push(entry);
            }
        }
    }

    fn describe(&self, fallback: String, value_name: String, command: String, exe: Option<PathBuf>, for_all_users: bool, approved: &'static str) -> StartupEntry {
        let mut entry = StartupEntry {
            name: fallback, value_name, command, exe: None, icon: None, publisher: None, for_all_users, enabled: true, flag: Flag::Approved(approved), process: None,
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

    fn approved_key(&self, entry: &StartupEntry, name: &str) -> (RegKey, String) {
        let hive = if entry.for_all_users { HKEY_LOCAL_MACHINE } else { HKEY_CURRENT_USER };
        (RegKey::predef(hive), format!(r"{}\Explorer\StartupApproved\{name}", self.base))
    }

    fn read_enabled(&self, entry: &StartupEntry) -> bool {
        let name = match &entry.flag {
            Flag::Approved(name) => name,
            Flag::Store(key) => return matches!(read_state(key), Ok(state::ON | state::FORCED_ON)),
        };
        let (hive, path) = self.approved_key(entry, name);
        let flag = hive.open_subkey(path).and_then(|key| key.get_raw_value(&entry.value_name));
        // No flag means never switched off. The lowest bit of the first byte marks "disabled".
        !flag.is_ok_and(|v| v.vtype == REG_BINARY && v.bytes.first().is_some_and(|b| b & 1 == 1))
    }

    /// Fails if Windows refuses, for example for all-user entries without administrator rights.
    pub fn set_enabled(&self, entry: &mut StartupEntry, enabled: bool) -> io::Result<()> {
        let name = match &entry.flag {
            Flag::Approved(name) => name,
            Flag::Store(key) => {
                write_state(key, enabled)?;
                entry.enabled = self.read_enabled(entry);
                return Ok(());
            }
        };
        let (hive, path) = self.approved_key(entry, name);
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

fn read_state(key: &str) -> io::Result<u32> {
    RegKey::predef(HKEY_CURRENT_USER).open_subkey(key)?.get_value("State")
}

/// Leaves the same traces as Task Manager.
fn write_state(key: &str, on: bool) -> io::Result<()> {
    if matches!(read_state(key)?, state::FORCED_OFF | state::FORCED_ON) {
        return Err(io::Error::other("Your organization decides about this app."));
    }
    let key = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(key, KEY_READ | KEY_WRITE)?;
    if on {
        key.set_value("UserEnabledStartupOnce", &1u32)?;
    } else {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        key.set_value("LastDisabledTime", &now.as_secs())?;
    }
    key.set_value("State", &if on { state::ON } else { state::OFF })
}

#[derive(Default, Debug, PartialEq, Eq)]
pub struct StoreTask {
    pub name: Option<String>,
    pub publisher: Option<String>,
    pub executable: Option<String>,
}

/// Looks up a startup task in the file in which a Store app describes itself.
pub fn find_task(manifest: &str, task: &str) -> Option<StoreTask> {
    let id = manifest.find(&format!("TaskId=\"{task}\""))?;
    let start = manifest[..id].rfind('<')?;
    let tag = &manifest[start..start + manifest[start..].find('>')?];
    // The program is named by the part around the task, or else by the app itself.
    let before = &manifest[..start];
    let around = |name: &str| {
        let open = before.rfind(name)?;
        let tag = &before[open..];
        attribute(&tag[..tag.find('>')?], "Executable")
    };
    let about = |field: &str| manifest.split_once(&format!("<{field}>")).and_then(|(_, rest)| rest.split('<').next()).map(plain);
    let name = attribute(tag, "DisplayName").or_else(|| about("DisplayName"));
    Some(StoreTask { name, publisher: about("PublisherDisplayName"), executable: around("Extension ").or_else(|| around("<Application ")) })
}

fn attribute(tag: &str, name: &str) -> Option<String> {
    let (_, rest) = tag.split_once(&format!(" {name}=\""))?;
    rest.split('"').next().map(plain)
}

fn plain(text: &str) -> String {
    text.replace("&quot;", "\"").replace("&apos;", "'").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&")
}

/// Names can be plain text, or point to a translation inside the app.
fn resolve_text(package: &str, name: &str, raw: &str) -> Option<String> {
    let Some(place) = raw.strip_prefix("ms-resource:") else {
        return (!raw.trim().is_empty()).then(|| raw.to_owned());
    };
    let short = place.trim_start_matches('/');
    [format!("ms-resource:{place}"), format!("ms-resource://{name}/{short}"), format!("ms-resource://{name}/Resources/{short}")].iter().find_map(|place| {
        let mut buffer = [0u16; 256];
        // SAFETY: the buffer is as long as it says.
        unsafe { SHLoadIndirectString(&HSTRING::from(format!("@{{{package}?{place}}}")), &mut buffer, None) }.ok()?;
        Some(win::text(&buffer)).filter(|text| !text.is_empty())
    })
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
pub(crate) fn find_launched(exe: &Path, process: &str) -> Option<PathBuf> {
    let mut versions: Vec<_> = std::fs::read_dir(exe.parent()?).ok()?.flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("app-"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    versions.sort_by_key(|(changed, _)| std::cmp::Reverse(*changed));
    versions.into_iter().map(|(_, folder)| folder.join(format!("{process}.exe"))).find(|p| p.is_file())
}

pub(crate) fn resolve_shortcut(file: &Path) -> Option<PathBuf> {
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

pub(crate) fn expand(text: &str) -> String {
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
