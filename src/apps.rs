//! The apps on this PC, where they keep their things, and starting their own uninstallers.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::Duration;

use windows::ApplicationModel::{Package, PackageSignatureKind};
use windows::Management::Deployment::PackageManager;
use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::UI::Shell::*;
use windows::core::HSTRING;
use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
use winreg::{HKEY, RegKey};

use crate::startup::expand;
use crate::win::{self, Started};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hive {
    User,
    Machine,
}

impl Hive {
    pub fn key(self) -> RegKey {
        RegKey::predef(self.id())
    }

    fn id(self) -> HKEY {
        match self {
            Self::User => HKEY_CURRENT_USER,
            Self::Machine => HKEY_LOCAL_MACHINE,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::User => "HKEY_CURRENT_USER",
            Self::Machine => "HKEY_LOCAL_MACHINE",
        }
    }
}

/// What a folder holds that has folders of apps in it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Holds {
    Programs,
    Settings,
    SharedData,
    StartMenu,
}

/// Where apps and Windows keep things about apps. Tests have places of their own, so they can't reach anything real.
#[derive(Clone)]
pub struct Places {
    /// The "Software" keys: of this user, of everyone, and of everyone's 32-bit apps.
    pub software: Vec<(Hive, String)>,
    pub folders: Vec<(Holds, PathBuf)>,
    /// Folders with shortcuts, and whether to look in the folders inside them too.
    pub shortcuts: Vec<(PathBuf, bool)>,
    pub crash_dumps: PathBuf,
    /// Copies of registry entries from before they were removed.
    pub saved: PathBuf,
    /// Also look at what belongs to no folder: Store apps, services, scheduled tasks and the firewall.
    pub whole_pc: bool,
}

impl Places {
    pub fn real() -> Self {
        let folder = |id| win::known_folder(&id);
        let folders = [
            (Holds::Programs, FOLDERID_ProgramFiles), (Holds::Programs, FOLDERID_ProgramFilesX86), (Holds::Programs, FOLDERID_UserProgramFiles),
            (Holds::Settings, FOLDERID_RoamingAppData), (Holds::Settings, FOLDERID_LocalAppData), (Holds::Settings, FOLDERID_LocalAppDataLow),
            (Holds::SharedData, FOLDERID_ProgramData), (Holds::StartMenu, FOLDERID_Programs), (Holds::StartMenu, FOLDERID_CommonPrograms),
        ];
        let shortcuts = [
            (FOLDERID_Programs, true), (FOLDERID_CommonPrograms, true), (FOLDERID_UserPinned, true), (FOLDERID_Desktop, false), (FOLDERID_PublicDesktop, false),
        ];
        Self {
            software: vec![
                (Hive::User, "Software".into()), (Hive::Machine, r"Software\WOW6432Node".into()), (Hive::Machine, "Software".into()),
            ],
            folders: folders.into_iter().filter_map(|(holds, id)| Some((holds, folder(id)?))).collect(),
            shortcuts: shortcuts.into_iter().filter_map(|(id, deep)| Some((folder(id)?, deep))).collect(),
            crash_dumps: folder(FOLDERID_LocalAppData).unwrap_or_default().join("CrashDumps"),
            saved: folder(FOLDERID_RoamingAppData).unwrap_or_default().join("PC Tune-Up").join("Removed apps"),
            whole_pc: true,
        }
    }

    /// For tests: `key` stands in for "Software", and `folder` for the user's profile.
    pub fn at(key: &str, folder: &Path) -> Self {
        let inside = |name: &str| folder.join(name);
        Self {
            software: vec![(Hive::User, key.into())],
            folders: vec![
                (Holds::Programs, inside("Programs")), (Holds::Settings, inside("Settings")), (Holds::SharedData, inside("Shared")),
                (Holds::StartMenu, inside("Start")),
            ],
            shortcuts: vec![(inside("Start"), true), (inside("Desk"), false)],
            crash_dumps: inside("Dumps"),
            saved: inside("Saved"),
            whole_pc: false,
        }
    }

    /// The installed apps by name. What Windows itself hides from its own list is left out.
    pub fn apps(&self) -> Vec<InstalledApp> {
        let mut list = Vec::new();
        for (hive, software) in &self.software {
            let path = format!(r"{software}\{UNINSTALL}");
            let Ok(all) = hive.key().open_subkey(&path) else { continue };
            for name in all.enum_keys().flatten() {
                if let Ok(entry) = all.open_subkey(&name) {
                    list.extend(read_entry(*hive, format!(r"{path}\{name}"), &name, &entry));
                }
            }
        }
        if self.whole_pc {
            list.extend(store_apps().unwrap_or_default());
        }
        list.sort_by_key(|a| a.name.to_lowercase());
        list
    }
}

const UNINSTALL: &str = r"Microsoft\Windows\CurrentVersion\Uninstall";

#[derive(Clone, Debug)]
pub struct InstalledApp {
    pub name: String,
    pub version: Option<String>,
    pub publisher: Option<String>,
    /// Year, month and day in one number, so 20261224 is a date.
    pub installed: Option<u32>,
    /// What the app says it takes. None when it says nothing.
    pub size: Option<u64>,
    pub folder: Option<PathBuf>,
    /// A program, a picture or the shell's own name for a Store app.
    pub icon: Option<PathBuf>,
    /// A part that other apps may need, such as a runtime or a driver.
    pub is_part: bool,
    /// Its files and its uninstaller were deleted some other way. Only the entry is left.
    pub is_gone: bool,
    pub source: Source,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Source {
    Desktop { hive: Hive, key: String, uninstaller: String },
    Store { package: String, family: String },
}

impl Source {
    /// Tells one app from another, also in the administrator copy of this app.
    pub fn id(&self) -> &str {
        match self {
            Self::Desktop { key, .. } => key,
            Self::Store { package, .. } => package,
        }
    }

    pub fn is_installed(&self) -> bool {
        match self {
            Self::Desktop { hive, key, .. } => hive.key().open_subkey(key).is_ok(),
            Self::Store { package, .. } => PackageManager::new()
                .and_then(|all| all.FindPackageByUserSecurityIdPackageFullName(&HSTRING::new(), &HSTRING::from(package))).is_ok(),
        }
    }
}

impl InstalledApp {
    /// Such as "24.12.2026", the way this PC writes dates.
    pub fn date(&self) -> Option<String> {
        let date = self.installed?;
        let parts = SYSTEMTIME { wYear: (date / 10_000) as u16, wMonth: (date / 100 % 100) as u16, wDay: (date % 100) as u16, ..Default::default() };
        Some(win::date_text(&parts)).filter(|text| !text.is_empty())
    }
}

fn read_entry(hive: Hive, key: String, key_name: &str, entry: &RegKey) -> Option<InstalledApp> {
    let text = |name: &str| entry.get_value::<String, _>(name).ok().map(|t| expand(&t).trim().to_owned()).filter(|t| !t.is_empty());
    let number = |name: &str| entry.get_value::<u32, _>(name).unwrap_or(0);
    let shown = text("DisplayName")?;
    if number("SystemComponent") == 1 || number("NoRemove") == 1 || text("ParentKeyName").is_some() || text("ReleaseType").is_some() {
        return None;
    }
    let mut uninstaller = text("UninstallString")?;
    let is_guid = key_name.len() == 38 && key_name.starts_with('{') && key_name.ends_with('}');
    if is_guid && uninstaller.to_lowercase().starts_with("msiexec") {
        uninstaller = format!("MsiExec.exe /X{key_name}"); // what is noted there often opens a repair window instead
    }
    let name = shown.strip_prefix("Uninstall ").unwrap_or(&shown).to_owned();
    let icon = text("DisplayIcon").map(|raw| PathBuf::from(raw.rsplit_once(',').map_or(raw.as_str(), |(file, _)| file).trim_matches(['"', ' ']).replace('/', "\\")));
    let own = Names::new(&name, key_name, None);
    let recorded = text("InstallLocation").and_then(|raw| tidy_folder(&raw)).filter(|f| f.is_dir());
    // Without a note of the folder, the place of the icon or the uninstaller tells it, but only when it is named after the app:
    // the uninstaller of a game is often the store it came from.
    let guessed = || {
        let program = split_command(&uninstaller).0;
        [icon.as_deref(), Some(Path::new(&program))].into_iter().flatten()
            .flat_map(|file| file.ancestors().skip(1).take(3))
            .find(|folder| folder.is_dir() && folder.file_name().is_some_and(|n| own.sure.contains(&plain(&n.to_string_lossy()))))
            .map(PathBuf::from)
    };
    let folder = recorded.or_else(guessed);
    let program = split_command(&uninstaller).0;
    let is_gone = folder.is_none() && Path::new(&program).is_absolute() && !Path::new(&program).is_file();
    let icon = icon.filter(|i| i.is_file()).or_else(|| folder.as_deref().and_then(|f| main_program(f, &own)));
    Some(InstalledApp {
        version: text("DisplayVersion"),
        publisher: text("Publisher"),
        installed: text("InstallDate").and_then(|d| d.parse().ok()).filter(|d| (19_900_101..=29_991_231).contains(d)),
        size: Some(u64::from(number("EstimatedSize")) << 10).filter(|&s| s > 0 && !is_gone),
        is_part: is_part(&name),
        name, folder, icon, is_gone,
        source: Source::Desktop { hive, key, uninstaller },
    })
}

fn tidy_folder(raw: &str) -> Option<PathBuf> {
    let text = raw.trim_matches(['"', ' ']).replace('/', "\\");
    let path = PathBuf::from(text.trim_end_matches('\\'));
    path.is_absolute().then_some(path)
}

fn main_program(folder: &Path, names: &Names) -> Option<PathBuf> {
    let programs = programs_in(folder);
    let is_main = |p: &&PathBuf| p.file_stem().is_some_and(|s| names.sure.contains(&plain(&s.to_string_lossy())));
    programs.iter().find(is_main).or_else(|| programs.first().filter(|_| programs.len() == 1)).cloned()
}

/// The programs directly in a folder.
pub fn programs_in(folder: &Path) -> Vec<PathBuf> {
    let files = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|f| f.path());
    files.filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe"))).collect()
}

/// Other apps may stop working without these.
fn is_part(name: &str) -> bool {
    const PARTS: [&str; 14] = [
        "redistributable", "runtime", "webview", "driver", "physx", "directx", "openal", "vulkan", "framework", "clr types", "gameinput", ".net", "visual c++",
        "online services",
    ];
    let name = name.to_lowercase();
    PARTS.iter().any(|part| name.contains(part))
}

fn store_apps() -> windows::core::Result<Vec<InstalledApp>> {
    // Windows needs these to install and protect everything else.
    const KEEP: [&str; 4] = ["Microsoft.WindowsStore", "Microsoft.DesktopAppInstaller", "Microsoft.SecHealthUI", "Microsoft.StorePurchaseApp"];
    let read = |package: Package| -> windows::core::Result<Option<InstalledApp>> {
        if package.IsFramework()? || package.IsResourcePackage()? || package.SignatureKind()? == PackageSignatureKind::System {
            return Ok(None);
        }
        let id = package.Id()?;
        let entries = package.GetAppListEntries()?;
        if entries.Size()? == 0 || KEEP.contains(&id.Name()?.to_string().as_str()) {
            return Ok(None); // nothing a person could open, so nothing they would look for here
        }
        let first = entries.GetAt(0)?;
        let name = package.DisplayName().map(|n| n.to_string()).ok().filter(|n| !n.is_empty()).or_else(|| Some(first.DisplayInfo().ok()?.DisplayName().ok()?.to_string()));
        let version = id.Version()?;
        Ok(name.filter(|n| !n.is_empty()).map(|name| InstalledApp {
            is_part: is_part(&name),
            is_gone: false,
            name,
            version: Some(format!("{}.{}.{}", version.Major, version.Minor, version.Build)),
            publisher: package.PublisherDisplayName().ok().map(|p| p.to_string()).filter(|p| !p.is_empty()),
            installed: package.InstalledDate().ok().and_then(|d| u64::try_from(d.UniversalTime).ok()).and_then(win::date_number),
            size: None,
            folder: package.InstalledPath().ok().map(|p| PathBuf::from(p.to_string())),
            icon: first.AppUserModelId().ok().map(|id| PathBuf::from(format!(r"{STORE_ICON}{id}"))),
            source: Source::Store { package: id.FullName().unwrap_or_default().to_string(), family: id.FamilyName().unwrap_or_default().to_string() },
        }))
    };
    let all = PackageManager::new()?.FindPackagesByUserSecurityId(&HSTRING::new())?;
    Ok(all.into_iter().filter_map(|package| read(package).ok().flatten()).collect())
}

/// The shell's folder with every app in it. A Store app has no program file to take an icon from.
pub const STORE_ICON: &str = r"shell:AppsFolder\";

// ---- Names ---------------------------------------------------------------------------------

/// Only the letters and digits, so "OBS Studio", "obs-studio" and "obs_studio" are the same.
pub fn plain(text: &str) -> String {
    text.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// What an app can be called in folders and in the registry, without spaces and signs.
#[derive(Clone, Default, Debug)]
pub struct Names {
    /// Certainly this app.
    pub sure: Vec<String>,
    /// Names such as that of its program file, which might be someone else's too.
    pub maybe: Vec<String>,
    pub publisher: Option<String>,
}

impl Names {
    pub fn new(name: &str, key_name: &str, publisher: Option<&str>) -> Self {
        let publisher = publisher.map(company).filter(|p| p.chars().count() > 1 && !["microsoft", "windows"].contains(&p.as_str()));
        let mut names = Self { publisher, ..Self::default() };
        names.add(&plain(name), true);
        let short = without_version(name);
        names.add(&plain(&short), true);
        // The key is another name of the app, unless it is only a number.
        let key = key_name.strip_suffix("_is1").unwrap_or(key_name);
        let is_code = key.starts_with('{') || key.len() >= 8 && key.chars().all(|c| c.is_ascii_hexdigit() || c == '-') || key.starts_with("Steam App ");
        if !is_code {
            names.add(&plain(&without_version(key)), true);
        }
        names
    }

    pub fn add(&mut self, name: &str, sure: bool) {
        if usable(name) && !self.sure.iter().chain(&self.maybe).any(|n| n == name) {
            // Three letters are easily the same by chance.
            if sure && name.chars().count() > 3 { self.sure.push(name.into()) } else { self.maybe.push(name.into()) }
        }
    }

    /// Whether something with this name is the app's, and whether that is certain.
    pub fn find(&self, name: &str) -> Option<bool> {
        let name = plain(name);
        if self.sure.contains(&name) { Some(true) } else { self.maybe.contains(&name).then_some(false) }
    }

    pub fn is_publisher(&self, name: &str) -> bool {
        self.publisher.as_ref().is_some_and(|p| *p == plain(name))
    }

    /// The same for something in the folder of the publisher. "Google Chrome" is just "Chrome" there.
    pub fn find_inside_publisher(&self, name: &str) -> Option<bool> {
        let short = plain(name);
        let whole = self.publisher.as_ref().map(|p| format!("{p}{short}"));
        let matches = |list: &[String]| list.iter().any(|n| *n == short || Some(n) == whole.as_ref());
        if short.is_empty() { None } else if matches(&self.sure) { Some(true) } else { matches(&self.maybe).then_some(false) }
    }
}

/// Names that say nothing about which app something belongs to.
pub fn usable(name: &str) -> bool {
    const VAGUE: [&str; 58] = [
        "app", "application", "applications", "apps", "bin", "browser", "cache", "client", "common", "commonfiles", "config", "current", "data", "default", "desktop",
        "driver", "drivers", "game", "games", "google", "helper", "install", "installer", "intel", "java", "launcher", "live", "main", "microsoft",
        "microsoftcorporation", "nvidia", "nvidiacorporation", "packagecache", "packages", "player", "program", "programs", "programfiles", "release", "sdk", "service", "services",
        "settings", "setup", "software", "start", "startup", "system", "temp", "tools", "uninstall", "uninstaller", "unins000", "update", "updater", "user", "users", "windows",
    ];
    name.chars().count() >= 3 && !VAGUE.contains(&name) && !name.chars().all(|c| c.is_ascii_digit())
}

/// "Valve Corporation" is "Valve" in folders and in the registry.
fn company(name: &str) -> String {
    const ENDINGS: [&str; 19] = [
        "inc", "llc", "ltd", "limited", "corp", "corporation", "co", "company", "gmbh", "ag", "ab", "sa", "sl", "sro", "bv", "pte", "pty", "team", "project",
    ];
    let mut words: Vec<&str> = name.split([' ', ',']).filter(|w| !w.is_empty()).collect();
    while words.len() > 1 && words.last().is_some_and(|w| ENDINGS.contains(&plain(w).as_str())) {
        words.pop();
    }
    plain(&words.concat())
}

/// "Demo 2.43.1 (64-bit)" is "Demo". A plain number stays, because it can be part of the name.
fn without_version(name: &str) -> String {
    let mut text = String::new();
    let mut depth = 0;
    for c in name.chars() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ if depth <= 0 => text.push(c),
            _ => {}
        }
    }
    let is_extra = |word: &str| {
        let word = word.to_lowercase();
        let number = word.strip_prefix('v').unwrap_or(&word);
        number.contains('.') && number.chars().all(|c| c.is_ascii_digit() || c == '.') || ["version", "x64", "x86", "64-bit", "32-bit", "-"].contains(&word.as_str())
    };
    let mut words: Vec<&str> = text.split_whitespace().collect();
    while words.len() > 1 && words.last().is_some_and(|w| is_extra(w)) {
        words.pop();
    }
    words.join(" ")
}

// ---- Uninstalling --------------------------------------------------------------------------

/// How an uninstall went.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Ending {
    Gone,
    /// The user stopped waiting, or said no when Windows asked for permission.
    Stopped,
    /// The app is on the list, but its uninstaller is not on the PC any more.
    NoUninstaller,
}

/// Shared with the window while it waits.
#[derive(Default)]
pub struct Watch {
    pub stop: AtomicBool,
    /// The uninstaller has closed, but the app is still there.
    pub closed: AtomicBool,
}

/// The program that uninstalls an app, when it is one of the app's own files.
pub fn uninstaller_of(app: &InstalledApp) -> Option<PathBuf> {
    match &app.source {
        Source::Desktop { uninstaller, .. } => Some(PathBuf::from(split_command(uninstaller).0)).filter(|p| p.is_absolute()),
        Source::Store { .. } => None,
    }
}

/// Starts the app's own uninstaller and waits until the app is gone from the list. That is the only sure sign:
/// many uninstallers copy themselves elsewhere and end right away, and a game is removed by the store it came from.
pub fn uninstall(app: &InstalledApp, watch: &Watch) -> Result<Ending, String> {
    let process = match &app.source {
        Source::Store { package, .. } => {
            let result = PackageManager::new().and_then(|all| all.RemovePackageAsync(&HSTRING::from(package))).and_then(|work| work.join()).map_err(|e| e.message())?;
            let why = result.ErrorText().unwrap_or_default().to_string();
            if app.source.is_installed() && !why.is_empty() {
                return Err(why);
            }
            None
        }
        Source::Desktop { uninstaller, .. } => {
            let (program, arguments) = split_command(uninstaller);
            if Path::new(&program).is_absolute() && !Path::new(&program).is_file() {
                return Ok(Ending::NoUninstaller);
            }
            match win::start_program(&program, &arguments)? {
                Started::Refused => return Ok(Ending::Stopped),
                Started::Yes(process) => process,
            }
        }
    };
    const STEP: u32 = 250;
    let mut ended = process.is_none();
    while app.source.is_installed() {
        if watch.stop.load(Relaxed) {
            return Ok(Ending::Stopped);
        }
        match &process {
            Some(process) if !ended => ended = win::ends_within(process, STEP),
            _ => std::thread::sleep(Duration::from_millis(STEP.into())),
        }
        watch.closed.store(ended, Relaxed);
    }
    // The entry often goes first and the files after it.
    for _ in 0..16 {
        let files_left = app.folder.as_ref().is_some_and(|f| f.is_dir());
        if watch.stop.load(Relaxed) || ended && !files_left {
            break;
        }
        ended = process.as_ref().is_none_or(|p| win::ends_within(p, STEP));
        std::thread::sleep(Duration::from_millis(STEP.into()));
    }
    Ok(Ending::Gone)
}

/// Splits a command line into the program and what to pass to it.
pub fn split_command(command: &str) -> (String, String) {
    let text = expand(command);
    let text = text.trim();
    if let Some(quoted) = text.strip_prefix('"') {
        let (program, rest) = quoted.split_once('"').unwrap_or((quoted, ""));
        return (program.to_owned(), rest.trim().to_owned());
    }
    // Without quotes a path can still contain spaces, so try a longer piece one word at a time.
    let ends = text.match_indices(' ').map(|(at, _)| at).chain([text.len()]);
    for end in ends {
        let program = &text[..end];
        if Path::new(program).is_absolute() && [program.to_owned(), format!("{program}.exe")].iter().any(|p| Path::new(p).is_file()) {
            return (program.to_owned(), text[end..].trim().to_owned());
        }
    }
    // The program is gone, or it is one that Windows finds by its name alone.
    let end = text.to_lowercase().find(".exe").map(|at| at + 4).or_else(|| text.find(' ')).unwrap_or(text.len());
    (text[..end].to_owned(), text[end..].trim().to_owned())
}
