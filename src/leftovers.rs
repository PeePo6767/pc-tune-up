//! Finds what an app leaves behind, and decides what may be removed at all.
//!
//! Something only counts as a leftover when it points into the app's own folder, or when it is named exactly like the app
//! and no other installed app could mean it. Nothing here can delete.

use std::path::{Path, PathBuf};

use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::System::TaskScheduler::{ITaskFolder, ITaskService, TASK_ENUM_HIDDEN, TaskScheduler};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::{FOLDERID_LocalAppData, FOLDERID_Windows};
use windows::core::BSTR;
use winreg::types::FromRegValue;

use crate::apps::{Hive, Holds, InstalledApp, Names, Places, Source, plain, programs_in, uninstaller_of, usable};
use crate::startup::{expand, resolve_shortcut};
use crate::{cleaner, files, win};

/// One thing that can be removed.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Trace {
    Folder(PathBuf),
    File(PathBuf),
    Key(Hive, String),
    /// A single value in a key that holds things of other apps too.
    Value(Hive, String, String),
    Service(String),
    Task(String),
}

/// What a leftover is, for its name and symbol on the page.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum What {
    Program,
    Settings,
    SharedData,
    StartMenu,
    Shortcuts,
    CrashDumps,
    ListEntry,
    Registry,
    Startup,
    Links,
    Service,
    Task,
    Firewall,
    Notes,
}

#[derive(Clone, Debug)]
pub struct Leftover {
    pub what: What,
    /// One thing, or many small ones that belong together.
    pub traces: Vec<Trace>,
    pub size: u64,
    /// False when it might belong to something else, so nobody should remove it without a look.
    pub sure: bool,
}

pub const SERVICES: &str = r"SYSTEM\CurrentControlSet\Services";
const FIREWALL: &str = r"SYSTEM\CurrentControlSet\Services\SharedAccess\Parameters\FirewallPolicy\FirewallRules";

impl Trace {
    /// How the path reads on the page.
    pub fn place(&self) -> String {
        match self {
            Self::Folder(path) | Self::File(path) => path.to_string_lossy().into_owned(),
            Self::Key(hive, path) => format!(r"{}\{path}", hive.name()),
            Self::Value(hive, path, name) => format!(r"{}\{path}: {name}", hive.name()),
            Self::Service(name) | Self::Task(name) => name.clone(),
        }
    }

    pub fn exists(&self) -> bool {
        match self {
            Self::Folder(path) => path.is_dir(),
            Self::File(path) => path.is_file(),
            Self::Key(hive, path) => hive.key().open_subkey(path).is_ok(),
            Self::Value(hive, path, name) => hive.key().open_subkey(path).is_ok_and(|key| key.get_raw_value(name).is_ok()),
            Self::Service(name) => Hive::Machine.key().open_subkey(format!(r"{SERVICES}\{name}")).is_ok(),
            Self::Task(path) => tasks().iter().any(|(task, _)| task == path),
        }
    }

    /// For the administrator copy of the app. None when it can't be passed along safely.
    pub fn to_argument(&self) -> Option<String> {
        let text = match self {
            Self::Folder(path) => format!("folder:{}", path.to_str()?),
            Self::File(path) => format!("file:{}", path.to_str()?),
            Self::Key(hive, path) => format!("key:{}:{path}", hive.name()),
            Self::Value(hive, path, name) => format!("value:{}:{path}::{name}", hive.name()),
            Self::Service(name) => format!("service:{name}"),
            Self::Task(path) => format!("task:{path}"),
        };
        (!text.contains(['"', '\r', '\n', '\0']) && !text.ends_with('\\')).then_some(text)
    }

    pub fn from_argument(text: &str) -> Option<Self> {
        let (kind, rest) = text.split_once(':')?;
        let in_hive = || {
            let (name, path) = rest.split_once(':')?;
            Some(([Hive::User, Hive::Machine].into_iter().find(|h| h.name() == name)?, path.to_owned()))
        };
        Some(match kind {
            "folder" => Self::Folder(rest.into()),
            "file" => Self::File(rest.into()),
            "key" => in_hive().map(|(hive, path)| Self::Key(hive, path))?,
            "value" => in_hive().and_then(|(hive, path)| path.split_once("::").map(|(key, name)| Self::Value(hive, key.into(), name.into())))?,
            "service" => Self::Service(rest.into()),
            "task" => Self::Task(rest.into()),
            _ => return None,
        })
    }
}

// ---- What may be removed -------------------------------------------------------------------

/// Stands between the search and everything that must stay, whatever an app has noted about itself.
/// The administrator copy of the app builds its own and checks every item again.
pub struct Fence<'a> {
    places: &'a Places,
    windows: Vec<String>,
    /// Folders of the other apps, and of this one.
    kept: Vec<String>,
}

/// Folders in which many apps have something.
const SHARED_FOLDERS: [&str; 24] = [
    "common files", "comms", "connecteddevicesplatform", "crashdumps", "desktop", "documents", "games", "google", "intel", "internet explorer", "microsoft",
    "microsoft.net", "msbuild", "nvidia", "nvidia corporation", "package cache", "packages", "programs", "publishers", "reference assemblies", "startup", "temp",
    "virtualstore", "windowsapps",
];

/// Registry keys in which many apps have something.
const SHARED_KEYS: [&str; 17] = [
    "classes", "clients", "google", "intel", "khronos", "microsoft", "mozilla", "nvidia", "nvidia corporation", "odbc", "openssh", "policies", "registeredapplications", "setup",
    "valve", "windows", "wow6432node",
];

/// Kinds of files and links that Windows itself knows how to open.
const WINDOWS_CLASSES: [&str; 32] = [
    "*", "allfilesystemobjects", "appid", "applications", "batfile", "clsid", "cmdfile", "comfile", "component categories", "directory", "dllfile", "drive", "exefile",
    "file", "folder", "ftp", "htmlfile", "http", "https", "inifile", "installer", "interface", "jsfile", "lnkfile", "local settings", "mailto", "regfile", "txtfile",
    "typelib", "unknown", "vbsfile", "wow6432node",
];

fn inside(path: &str, folder: &str) -> bool {
    path.strip_prefix(folder).is_some_and(|rest| rest.is_empty() || rest.starts_with('\\'))
}

impl<'a> Fence<'a> {
    pub fn new(places: &'a Places, others: &[InstalledApp]) -> Self {
        let me = std::env::current_exe().ok().and_then(|exe| exe.parent().map(PathBuf::from));
        let kept = others.iter().filter_map(|app| app.folder.clone()).chain(me).flat_map(|f| cleaner::forms(&f)).collect();
        let windows = win::known_folder(&FOLDERID_Windows).iter().flat_map(|w| cleaner::forms(w)).collect();
        Self { places, windows, kept }
    }

    pub fn allows(&self, trace: &Trace) -> bool {
        match trace {
            Trace::Folder(path) => self.allows_folder(path),
            Trace::File(path) => {
                let is = |ending: &str| path.extension().is_some_and(|e| e.eq_ignore_ascii_case(ending));
                let is_shortcut = is("lnk") && self.places.shortcuts.iter().any(|(folder, _)| path.starts_with(folder));
                let clean = !path.components().any(|c| c == std::path::Component::ParentDir);
                clean && (is_shortcut || is("dmp") && path.parent() == Some(&self.places.crash_dumps))
            }
            Trace::Key(hive, path) => self.allows_key(*hive, path),
            Trace::Value(hive, path, _) => self.allows_value(*hive, path),
            Trace::Service(name) => {
                self.places.whole_pc && !name.contains('\\') && !name.is_empty() && service_program(name).is_some_and(|program| !self.is_windows(&program))
            }
            Trace::Task(path) => self.places.whole_pc && path.starts_with('\\') && !path.to_lowercase().starts_with(r"\microsoft\"),
        }
    }

    pub fn allows_folder(&self, path: &Path) -> bool {
        // Refuses system and personal folders, whatever contains one, links and network folders.
        if !cleaner::is_safe_root(path) {
            return false;
        }
        let shelves: Vec<String> = self.places.folders.iter().flat_map(|(_, f)| cleaner::forms(f)).collect();
        cleaner::forms(path).iter().all(|full| {
            let Some((parent, name)) = full.rsplit_once('\\') else { return false }; // a whole drive
            let on_shelf = shelves.iter().any(|s| s == parent) || !parent.contains('\\');
            !self.windows.iter().any(|w| inside(full, w))
                && !shelves.iter().any(|s| inside(s, full))
                && !(on_shelf && (SHARED_FOLDERS.contains(&name) || name.starts_with("windows"))) // such as Windows Media Player
                && !full.split('\\').any(|part| ["windowsapps", "package cache", "$recycle.bin", "system volume information"].contains(&part))
                && !self.kept.iter().any(|other| inside(other, full))
        })
    }

    fn is_windows(&self, program: &str) -> bool {
        let program = expand(program).to_lowercase().replace('/', "\\");
        let program = program.trim_start_matches(['"', '\\', '?', ' ']);
        program.starts_with("system32") || program.starts_with("systemroot") || self.windows.iter().any(|w| inside(program, w))
    }

    /// The part of the path below the "Software" key it is in.
    fn below_software(&self, hive: Hive, path: &str) -> Option<Vec<String>> {
        let path = path.to_lowercase();
        // The longest comes first, because one of them is inside another.
        let root = self.places.software.iter().filter(|(h, root)| *h == hive && inside(&path, &root.to_lowercase())).max_by_key(|(_, root)| root.len())?;
        let parts: Vec<String> = path[root.1.len()..].split('\\').skip(1).map(String::from).collect();
        parts.iter().all(|p| !p.is_empty()).then_some(parts)
    }

    fn allows_key(&self, hive: Hive, path: &str) -> bool {
        let Some(parts) = self.below_software(hive, path) else { return false };
        let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
        match parts[..] {
            ["microsoft", "windows", "currentversion", "uninstall" | "app paths", _] => true,
            ["classes", class] => !class.starts_with('.') && !WINDOWS_CLASSES.contains(&class),
            ["classes", "applications", _] | ["classes", "*" | "directory" | "drive" | "folder", "shell", _] | ["classes", "directory", "background", "shell", _] => true,
            ["classes", "clsid", id] | ["classes", "wow6432node", "clsid", id] => id.starts_with('{'),
            [name] => !SHARED_KEYS.contains(&name),
            [publisher, _] => !["classes", "clients", "microsoft", "policies", "windows", "wow6432node"].contains(&publisher),
            _ => false,
        }
    }

    fn allows_value(&self, hive: Hive, path: &str) -> bool {
        if hive == Hive::Machine && path == FIREWALL {
            return self.places.whole_pc;
        }
        let Some(parts) = self.below_software(hive, path) else { return false };
        let path = parts.join("\\");
        [RUN, MUI_CACHE, LAYERS, COMPATIBILITY].iter().any(|p| p.eq_ignore_ascii_case(&path))
            || [APPROVED, FEATURE_USAGE].iter().any(|p| path.rsplit_once('\\').is_some_and(|(parent, _)| p.eq_ignore_ascii_case(parent)))
    }
}

const RUN: &str = r"Microsoft\Windows\CurrentVersion\Run";
const APPROVED: &str = r"Microsoft\Windows\CurrentVersion\Explorer\StartupApproved";
const APP_PATHS: &str = r"Microsoft\Windows\CurrentVersion\App Paths";
// Where Windows notes which programs were opened, how often, and how they get along with it.
const MUI_CACHE: &str = r"Classes\Local Settings\Software\Microsoft\Windows\Shell\MuiCache";
const FEATURE_USAGE: &str = r"Microsoft\Windows\CurrentVersion\Explorer\FeatureUsage";
const LAYERS: &str = r"Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers";
const COMPATIBILITY: &str = r"Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Compatibility Assistant\Store";

// ---- What belongs to an app ----------------------------------------------------------------

/// What to look for. Must be made before the app is uninstalled, because most of it is gone afterwards.
#[derive(Clone, Debug)]
pub struct Footprint {
    pub app: InstalledApp,
    names: Names,
    /// Only when it is the app's alone.
    folder: Option<PathBuf>,
    /// The folder is called like the app, or something else proves that it was made for it.
    folder_is_sure: bool,
    /// In lower case and with a slash at the end, to look for in commands.
    prefixes: Vec<String>,
    /// File names of its programs, for the crash reports.
    programs: Vec<String>,
}

impl Footprint {
    pub fn new(places: &Places, app: &InstalledApp) -> Self {
        let others = others(places, app);
        let fence = Fence::new(places, &others);
        let is_store = matches!(app.source, Source::Store { .. });
        let mut names = Names::new(&app.name, key_name(app), app.publisher.as_deref());
        let folder = app.folder.clone().filter(|f| !is_store && fence.allows_folder(f));
        let leaf = folder.as_deref().and_then(Path::file_name).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let is_named = names.find(&leaf).or_else(|| names.find_inside_publisher(&leaf)).is_some();
        let folder = folder.filter(|f| is_named || f.components().count() > 3); // never something like D:\Games
        // Installers put their uninstaller into the folder they made, and Steam gives every game one of its own.
        // The folder of a maker or one called "Games" can still hold more than this app.
        let is_made_for_it = |f: &PathBuf| {
            usable(&plain(&leaf)) && !names.is_publisher(&leaf)
                && (uninstaller_of(app).is_some_and(|file| file.parent() == Some(f)) || f.parent().is_some_and(|p| p.to_string_lossy().to_lowercase().ends_with(r"\steamapps\common")))
        };
        let folder_is_sure = is_named || folder.as_ref().is_some_and(is_made_for_it);
        let mut programs = Vec::new();
        if let Some(folder) = &folder {
            names.add(&plain(&leaf), false);
            let stem = app.icon.as_deref().filter(|i| i.starts_with(folder)).and_then(Path::file_stem);
            names.add(&plain(&stem.unwrap_or_default().to_string_lossy()), false);
            let deeper = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir());
            programs = std::iter::once(folder.clone()).chain(deeper).flat_map(|f| programs_in(&f))
                .filter_map(|p| Some(p.file_name()?.to_string_lossy().to_lowercase()))
                .filter(|name| !["update.exe", "uninstall.exe", "setup.exe", "launcher.exe", "installer.exe", "helper.exe", "unins000.exe"].contains(&name.as_str()))
                .collect();
        }
        // A name that also means another app proves nothing.
        let theirs: Vec<(Names, String)> = others.iter().map(|other| {
            let leaf = other.folder.as_deref().and_then(Path::file_name).map(|leaf| plain(&leaf.to_string_lossy())).unwrap_or_default();
            (Names::new(&other.name, key_name(other), other.publisher.as_deref()), leaf)
        }).collect();
        let is_taken = |name: &String| theirs.iter().any(|(other, leaf)| other.sure.contains(name) || other.maybe.contains(name) || leaf == name);
        let is_maker = |name: &String| theirs.iter().any(|(other, _)| other.publisher.as_ref() == Some(name));
        let (mut sure, mut maybe) = (Vec::new(), Vec::new());
        for name in names.sure.iter().chain(&names.maybe).filter(|n| !is_taken(n)) {
            // Windows removes everything of a Store app itself, so a namesake is probably another program.
            // And a folder named after a maker with more apps on this PC may hold something of those.
            if names.sure.contains(name) && !is_store && !is_maker(name) { sure.push(name.clone()) } else { maybe.push(name.clone()) }
        }
        let prefixes = folder.iter().flat_map(|f| cleaner::forms(f)).map(|f| f + "\\").collect();
        Self { app: app.clone(), names: Names { sure, maybe, ..names }, folder, folder_is_sure, prefixes, programs }
    }

    /// Whether a command, a rule or a path leads into the app's folder.
    fn is_meant_by(&self, text: &str) -> bool {
        if self.prefixes.is_empty() {
            return false;
        }
        let text = expand(text).to_lowercase().replace('/', "\\");
        self.prefixes.iter().any(|prefix| {
            text.match_indices(prefix.as_str()).any(|(at, _)| !text[..at].ends_with(char::is_alphanumeric))
        })
    }

    /// What is on this PC of the app, largest certainty first.
    pub fn find_leftovers(&self, places: &Places) -> Vec<Leftover> {
        let mut found = self.find_leftovers_unmeasured(places);
        for leftover in &mut found {
            leftover.size = leftover.traces.iter().map(|trace| match trace {
                Trace::Folder(path) => files::folder_size(path),
                Trace::File(path) => path.metadata().map_or(0, |m| m.len()),
                _ => 0,
            }).sum();
        }
        found
    }

    /// The same without the sizes, which can take a while for a large game.
    pub fn find_leftovers_unmeasured(&self, places: &Places) -> Vec<Leftover> {
        let others = others(places, &self.app);
        let search = Search {
            print: self,
            places,
            fence: Fence::new(places, &others),
            other_names: others.iter().flat_map(|other| Names::new(&other.name, key_name(other), None).sure).collect(),
            other_folders: others.iter().filter_map(|other| other.folder.as_deref()).flat_map(cleaner::forms).collect(),
        };
        let mut found = Vec::new();
        search.folders(&mut found);
        search.shortcuts(&mut found);
        search.registry(&mut found);
        if places.whole_pc {
            search.system(&mut found);
        }
        for leftover in &mut found {
            leftover.traces.retain(|trace| search.fence.allows(trace));
        }
        found.retain(|leftover| !leftover.traces.is_empty());
        found.sort_by_key(|leftover| !leftover.sure);
        found
    }
}

/// The last part of the key an installer made for its app. Often a second name.
fn key_name(app: &InstalledApp) -> &str {
    match &app.source {
        Source::Desktop { key, .. } => key.rsplit('\\').next().unwrap_or_default(),
        Source::Store { .. } => "",
    }
}

pub fn others(places: &Places, app: &InstalledApp) -> Vec<InstalledApp> {
    let mut all = places.apps();
    all.retain(|other| other.source.id() != app.source.id());
    all
}

struct Search<'a> {
    print: &'a Footprint,
    places: &'a Places,
    fence: Fence<'a>,
    /// What the other installed apps are called, and where they are.
    other_names: Vec<String>,
    other_folders: Vec<String>,
}

impl Search<'_> {
    /// Something found by a doubtful name is no leftover of this app when another app has its place in it.
    fn holds_others(&self, names: impl IntoIterator<Item = String>) -> bool {
        names.into_iter().any(|name| self.other_names.contains(&plain(&name)))
    }

    fn add(&self, found: &mut Vec<Leftover>, what: What, traces: Vec<Trace>, sure: bool) {
        if !traces.is_empty() {
            found.push(Leftover { what, traces, size: 0, sure });
        }
    }

    fn folders(&self, found: &mut Vec<Leftover>) {
        let mut folders: Vec<(What, PathBuf, bool)> = Vec::new();
        if let Some(folder) = self.print.folder.as_ref().filter(|f| f.is_dir()) {
            folders.push((What::Program, folder.clone(), self.print.folder_is_sure));
        }
        for (holds, shelf) in &self.places.folders {
            let what = match holds {
                Holds::Programs => What::Program,
                Holds::Settings => What::Settings,
                Holds::SharedData => What::SharedData,
                Holds::StartMenu => What::StartMenu,
            };
            for (name, path) in subfolders(shelf) {
                if let Some(sure) = self.print.names.find(&name) {
                    folders.push((what, path, sure));
                } else if self.print.names.is_publisher(&name) {
                    folders.extend(subfolders(&path).filter_map(|(name, path)| Some((what, path, self.print.names.find_inside_publisher(&name)?))));
                }
            }
        }
        if let Source::Store { family, .. } = &self.print.app.source {
            let data = win::known_folder(&FOLDERID_LocalAppData).unwrap_or_default().join("Packages").join(family);
            if self.places.whole_pc && !family.is_empty() && data.is_dir() {
                folders.push((What::Settings, data, true));
            }
        }
        // What lies in the folder of another app is that app's business, whatever it is called.
        let own = self.print.folder.clone();
        folders.retain(|(_, path, sure)| {
            Some(path) == own.as_ref()
                || !cleaner::forms(path).iter().any(|p| self.other_folders.iter().any(|o| inside(p, o))) && (*sure || !self.holds_others(subfolders(path).map(|(name, _)| name)))
        });
        // The app's folder can turn up twice, and one folder can be inside another.
        folders.sort_by_key(|(_, path, sure)| (path.components().count(), !sure));
        let mut seen: Vec<PathBuf> = Vec::new();
        for (what, path, sure) in folders {
            let lower = PathBuf::from(path.to_string_lossy().to_lowercase());
            if self.fence.allows_folder(&path) && !seen.iter().any(|s| lower.starts_with(s)) {
                seen.push(lower);
                self.add(found, what, vec![Trace::Folder(path)], sure);
            }
        }
        let dumps = std::fs::read_dir(&self.places.crash_dumps).into_iter().flatten().flatten().map(|f| f.path());
        let is_ours = |path: &PathBuf| {
            let name = path.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
            name.ends_with(".dmp") && self.print.programs.iter().any(|p| name.strip_prefix(p.as_str()).is_some_and(|rest| rest.starts_with('.')))
        };
        self.add(found, What::CrashDumps, dumps.filter(is_ours).map(Trace::File).collect(), true);
    }

    fn shortcuts(&self, found: &mut Vec<Leftover>) {
        let mut files = Vec::new();
        for (folder, deep) in &self.places.shortcuts {
            shortcuts_in(folder, if *deep { 4 } else { 0 }, &mut files);
        }
        let covered = |file: &Path| found.iter().flat_map(|l| &l.traces).any(|t| matches!(t, Trace::Folder(folder) if file.starts_with(folder)));
        files.retain(|file| !covered(file) && resolve_shortcut(file).is_some_and(|target| self.print.is_meant_by(&target.to_string_lossy())));
        files.sort();
        files.dedup();
        self.add(found, What::Shortcuts, files.into_iter().map(Trace::File).collect(), true);
    }

    fn registry(&self, found: &mut Vec<Leftover>) {
        let (mut startup, mut links, mut notes) = (Vec::new(), Vec::new(), Vec::new());
        if let Source::Desktop { hive, key, .. } = &self.print.app.source
            && self.print.app.source.is_installed()
        {
            self.add(found, What::ListEntry, vec![Trace::Key(*hive, key.clone())], true);
        }
        for (hive, software) in &self.places.software {
            let hive = *hive;
            let below = |rest: &str| format!(r"{software}\{rest}");
            // Settings, under the name of the app or of its maker.
            for name in subkeys(hive, software) {
                if let Some(sure) = self.print.names.find(&name) {
                    if sure || !self.holds_others(subkeys(hive, &below(&name))) {
                        self.add(found, What::Registry, vec![Trace::Key(hive, below(&name))], sure);
                    }
                } else if self.print.names.is_publisher(&name) {
                    for inner in subkeys(hive, &below(&name)) {
                        if let Some(sure) = self.print.names.find_inside_publisher(&inner) {
                            self.add(found, What::Registry, vec![Trace::Key(hive, below(&format!(r"{name}\{inner}")))], sure);
                        }
                    }
                }
            }
            let run = below(RUN);
            let started: Vec<String> = values(hive, &run).into_iter().filter(|(_, command)| self.print.is_meant_by(command)).map(|(name, _)| name).collect();
            for list in subkeys(hive, &below(APPROVED)) {
                let path = below(&format!(r"{APPROVED}\{list}"));
                let flags = values(hive, &path).into_iter().map(|(name, _)| name);
                startup.extend(flags.filter(|n| started.contains(n) || self.print.names.find(n) == Some(true)).map(|n| Trace::Value(hive, path.clone(), n)));
            }
            startup.extend(started.into_iter().map(|name| Trace::Value(hive, run.clone(), name)));

            // What Windows opens with the app.
            let leads_here = |path: &str| default_text(hive, path).is_some_and(|text| self.print.is_meant_by(&text));
            let mut check = |parent: &str, inner: &[&str]| {
                for name in subkeys(hive, &below(parent)).into_iter().filter(|n| !n.starts_with('.')) {
                    let path = below(&format!(r"{parent}\{name}"));
                    if inner.iter().any(|i| leads_here(&if i.is_empty() { path.clone() } else { format!(r"{path}\{i}") })) {
                        links.push(Trace::Key(hive, path));
                    }
                }
            };
            if !self.print.prefixes.is_empty() {
                check(APP_PATHS, &[""]);
            }
            // The 32-bit "Classes" are the same as those inside the usual ones.
            if !self.print.prefixes.is_empty() && !software.ends_with("WOW6432Node") {
                check("Classes", &[r"shell\open\command"]);
                check(r"Classes\Applications", &[r"shell\open\command"]);
                for id in [r"Classes\CLSID", r"Classes\WOW6432Node\CLSID"] {
                    check(id, &["InprocServer32", "LocalServer32"]);
                }
                for menu in [r"Classes\*\shell", r"Classes\Directory\shell", r"Classes\Directory\Background\shell", r"Classes\Drive\shell", r"Classes\Folder\shell"] {
                    check(menu, &["command"]);
                }
            }

            let usage = subkeys(hive, &below(FEATURE_USAGE)).into_iter().map(|name| format!(r"{FEATURE_USAGE}\{name}"));
            for path in [MUI_CACHE, LAYERS, COMPATIBILITY].into_iter().map(String::from).chain(usage).map(|p| below(&p)) {
                notes.extend(values(hive, &path).into_iter().filter(|(name, _)| self.print.is_meant_by(name)).map(|(name, _)| Trace::Value(hive, path.clone(), name)));
            }
        }
        self.add(found, What::Startup, startup, true);
        self.add(found, What::Links, links, true);
        self.add(found, What::Notes, notes, true);
    }

    fn system(&self, found: &mut Vec<Leftover>) {
        if self.print.prefixes.is_empty() {
            return;
        }
        for name in subkeys(Hive::Machine, SERVICES) {
            if service_program(&name).is_some_and(|program| self.print.is_meant_by(&program)) {
                self.add(found, What::Service, vec![Trace::Service(name)], true);
            }
        }
        for (path, xml) in tasks() {
            if self.print.is_meant_by(&xml.replace("&quot;", "\"").replace("&amp;", "&").replace("&apos;", "'")) {
                self.add(found, What::Task, vec![Trace::Task(path)], true);
            }
        }
        let rules = values(Hive::Machine, FIREWALL).into_iter().filter(|(_, rule)| self.print.is_meant_by(rule));
        self.add(found, What::Firewall, rules.map(|(name, _)| Trace::Value(Hive::Machine, FIREWALL.into(), name)).collect(), true);
    }
}

fn subfolders(folder: &Path) -> impl Iterator<Item = (String, PathBuf)> + use<> {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    entries.filter(|e| e.file_type().is_ok_and(|t| t.is_dir())).map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
}

fn shortcuts_in(folder: &Path, deeper: u32, list: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let Ok(kind) = entry.file_type() else { continue };
        let path = entry.path();
        if kind.is_dir() && deeper > 0 {
            shortcuts_in(&path, deeper - 1, list);
        } else if kind.is_file() && path.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk")) {
            list.push(path);
        }
    }
}

fn subkeys(hive: Hive, path: &str) -> Vec<String> {
    hive.key().open_subkey(path).map(|key| key.enum_keys().flatten().collect()).unwrap_or_default()
}

/// The names in a key with their text. Anything that is not text comes out empty.
fn values(hive: Hive, path: &str) -> Vec<(String, String)> {
    let Ok(key) = hive.key().open_subkey(path) else { return Vec::new() };
    key.enum_values().flatten().filter(|(name, _)| !name.is_empty()).map(|(name, value)| (name, String::from_reg_value(&value).unwrap_or_default())).collect()
}

fn default_text(hive: Hive, path: &str) -> Option<String> {
    hive.key().open_subkey(path).ok()?.get_value("").ok()
}

fn service_program(name: &str) -> Option<String> {
    let key = Hive::Machine.key().open_subkey(format!(r"{SERVICES}\{name}")).ok()?;
    key.get_value::<String, _>("ImagePath").ok().filter(|p| !p.trim().is_empty())
}

/// The scheduled tasks this user can see: their paths, and how each describes itself.
pub fn tasks() -> Vec<(String, String)> {
    fn read(folder: &ITaskFolder, list: &mut Vec<(String, String)>) -> windows::core::Result<()> {
        // SAFETY: standard automation calls, on objects that live until the end of the block.
        unsafe {
            let tasks = folder.GetTasks(TASK_ENUM_HIDDEN.0)?;
            for i in 1..=tasks.Count()? {
                if let Ok(task) = tasks.get_Item(&VARIANT::from(i))
                    && let (Ok(path), Ok(xml)) = (task.Path(), task.Xml())
                {
                    list.push((path.to_string(), xml.to_string()));
                }
            }
            let folders = folder.GetFolders(0)?;
            for i in 1..=folders.Count()? {
                if let Ok(inner) = folders.get_Item(&VARIANT::from(i))
                    && inner.Path().is_ok_and(|p| p != r"\Microsoft")
                {
                    let _ = read(&inner, list);
                }
            }
        }
        Ok(())
    }
    let mut list = Vec::new();
    let _ = task_service().and_then(|service| {
        // SAFETY: the service is connected.
        let root = unsafe { service.GetFolder(&BSTR::from("\\")) }?;
        read(&root, &mut list)
    });
    list
}

pub fn task_service() -> windows::core::Result<ITaskService> {
    // SAFETY: a standard Windows object, used on this thread only.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let service: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
        let nothing = VARIANT::default();
        service.Connect(&nothing, &nothing, &nothing, &nothing)?;
        Ok(service)
    }
}
