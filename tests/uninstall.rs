//! Checks uninstalling and the search for leftovers, on made-up apps in throwaway folders and registry keys.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use common::{Sandbox, TestKey};
use pc_tune_up::apps::{Ending, Hive, InstalledApp, Names, Places, Source, Watch, split_command, uninstall};
use pc_tune_up::leftovers::{Fence, Footprint, Leftover, SERVICES, Trace, What};
use pc_tune_up::remove::{self, remove};
use pc_tune_up::win;
use windows::Win32::UI::Shell::*;
use winreg::RegKey;
use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, REG_BINARY, REG_EXPAND_SZ, REG_MULTI_SZ, REG_QWORD};
use winreg::RegValue;

struct Pc {
    sandbox: Sandbox,
    key: TestKey,
    places: Places,
}

impl Pc {
    fn new(name: &str) -> Self {
        let (sandbox, key) = (Sandbox::new(name), TestKey::new(name));
        let places = Places::at(&key.0, &sandbox.path(""));
        for folder in ["Programs", "Settings", "Shared", "Start", "Desk", "Dumps"] {
            fs::create_dir_all(sandbox.path(folder)).unwrap();
        }
        Self { sandbox, key, places }
    }

    fn install(&self, key_name: &str, name: &str, publisher: &str, folder: Option<&str>) -> InstalledApp {
        common::install(&self.sandbox, &self.key, key_name, publisher, folder);
        self.key.create(&format!(r"Microsoft\Windows\CurrentVersion\Uninstall\{key_name}")).set_value("DisplayName", &name).unwrap();
        if let Some(folder) = folder.filter(|_| key_name != name) {
            fs::rename(self.sandbox.path(&format!(r"{folder}\{key_name}.exe")), self.sandbox.path(&format!(r"{folder}\{name}.exe"))).unwrap();
        }
        self.app(name)
    }

    fn app(&self, name: &str) -> InstalledApp {
        self.places.apps().into_iter().find(|a| a.name == name).unwrap_or_else(|| panic!("{name} should be on the list"))
    }

    fn traces(&self, found: &[Leftover], sure: bool) -> Vec<String> {
        let base = self.sandbox.path("").to_string_lossy().into_owned();
        let short = |t: &Trace| t.place().replace(base.trim_end_matches('\\'), "~").replace(&format!(r"HKEY_CURRENT_USER\{}", self.key.0), "HKCU");
        let mut list: Vec<String> = found.iter().filter(|l| l.sure == sure).flat_map(|l| &l.traces).map(short).collect();
        list.sort();
        list
    }
}

fn all(found: &[Leftover]) -> Vec<Trace> {
    found.iter().flat_map(|l| l.traces.clone()).collect()
}

fn shortcut(from: &Path, to: &Path) {
    let script = format!("$s = (New-Object -ComObject WScript.Shell).CreateShortcut('{}'); $s.TargetPath = '{}'; $s.Save()", from.display(), to.display());
    assert!(Command::new("powershell").args(["-NoProfile", "-Command", &script]).status().unwrap().success());
}

#[test]
fn reads_the_list_the_way_windows_shows_it() {
    let pc = Pc::new("list");
    let demo = pc.install("Demo_is1", "Demo Tool 2.5", "Demo Company, Inc.", Some(r"Programs\Demo Tool"));
    assert!(matches!(&demo.source, Source::Desktop { hive: Hive::User, .. }));
    assert_eq!((demo.publisher.as_deref(), demo.size, demo.installed), (Some("Demo Company, Inc."), None, None), "what an app does not say stays unknown");

    let entry = |name: &str| pc.key.create(&format!(r"Microsoft\Windows\CurrentVersion\Uninstall\{name}"));
    let set = |name: &str, values: &[(&str, &str)]| values.iter().for_each(|(k, v)| entry(name).set_value(k, v).unwrap());
    set("Full", &[("DisplayName", "Uninstall Full"), ("UninstallString", "x.exe"), ("InstallDate", "20261224"), ("DisplayVersion", "1.2")]);
    entry("Full").set_value("EstimatedSize", &2048u32).unwrap();
    set("NoName", &[("UninstallString", "x.exe")]);
    set("NoWayOut", &[("DisplayName", "No way out")]);
    set("Update", &[("DisplayName", "Update"), ("UninstallString", "x.exe"), ("ParentKeyName", "Full")]);
    set("Hidden", &[("DisplayName", "Hidden"), ("UninstallString", "x.exe")]);
    entry("Hidden").set_value("SystemComponent", &1u32).unwrap();
    let guid = "{11111111-2222-3333-4444-555555555555}";
    set(guid, &[("DisplayName", "By Windows Installer"), ("UninstallString", &format!("MsiExec.exe /I{guid}"))]);

    let names: Vec<String> = pc.places.apps().into_iter().map(|a| a.name).collect();
    assert_eq!(names, ["By Windows Installer", "Demo Tool 2.5", "Full"]);
    let full = pc.app("Full");
    assert_eq!((full.size, full.installed, full.version.as_deref()), (Some(2 << 20), Some(20_261_224), Some("1.2")));
    assert!(full.date().unwrap().contains("24"));
    let Source::Desktop { uninstaller, .. } = pc.app("By Windows Installer").source else { panic!() };
    assert_eq!(uninstaller, format!("MsiExec.exe /X{guid}"), "/I would open the repair window");
}

#[test]
fn a_folder_is_only_guessed_when_it_is_named_after_the_app() {
    let pc = Pc::new("guess");
    let store = pc.sandbox.file(r"Programs\Store\store.exe", 10, 0);
    let entry = |name: &str, shown: &str, command: &str| {
        let key = pc.key.create(&format!(r"Microsoft\Windows\CurrentVersion\Uninstall\{name}"));
        key.set_value("DisplayName", &shown).unwrap();
        key.set_value("UninstallString", &command).unwrap();
    };
    entry("Store", "Store", &format!("\"{}\" /remove", store.display()));
    entry("Store App 12", "Hunting Game", &format!("\"{}\" store://uninstall/12", store.display()));
    let deep = pc.sandbox.file(r"Programs\Maker\Sound Box\uninstall\helper.exe", 10, 0);
    entry("SoundBox", "Sound Box (x64)", &deep.display().to_string());

    assert_eq!(pc.app("Store").folder, Some(pc.sandbox.path(r"Programs\Store")));
    assert_eq!(pc.app("Hunting Game").folder, None, "the store's folder is not the game's");
    assert_eq!(pc.app("Sound Box (x64)").folder, Some(pc.sandbox.path(r"Programs\Maker\Sound Box")));
}

#[test]
fn splits_commands_with_and_without_quotes() {
    let sandbox = Sandbox::new("commands");
    let spaced = sandbox.file(r"My App\remove me.exe", 1, 0).display().to_string();
    let is = |command: &str, program: &str, rest: &str| assert_eq!(split_command(command), (program.to_owned(), rest.to_owned()), "{command}");
    is(&format!("\"{spaced}\"  /S _?=C:\\x"), &spaced, "/S _?=C:\\x");
    is(&format!("{spaced} --uninstall"), &spaced, "--uninstall");
    is(&spaced, &spaced, "");
    is(r"C:\Gone App\un install.exe --now", r"C:\Gone App\un install.exe", "--now");
    is("MsiExec.exe /X{1}", "MsiExec.exe", "/X{1}");
    is("winget uninstall --id x", "winget", "uninstall --id x");
}

#[test]
fn knows_an_app_by_its_names() {
    let names = |name: &str, key: &str, maker: &str| Names::new(name, key, Some(maker));
    let demo = names("Demo-Studio 2.43.1 (64-bit)", "{AA73B3E3-C6C8-45C8-B1DC-4AE56C751432}_is1", "Demo Software Inc.");
    for (name, sure) in [("demo studio", Some(true)), ("Demo_Studio", Some(true)), ("Demo", None), ("Demo Studio Pro", None), ("DemoStudio2", None)] {
        assert_eq!(demo.find(name), sure, "{name}");
    }
    assert!(demo.is_publisher("DemoSoftware") && !demo.is_publisher("Demo"));

    // Inside the maker's folder, the maker's name can be missing.
    let browser = names("Acme Browse", "Acme Browse", "Acme LLC");
    assert_eq!((browser.find("Browse"), browser.find_inside_publisher("Browse"), browser.find_inside_publisher("Update")), (None, Some(true), None));

    assert_eq!(names("Farm 4", "Steam App 12", "x").find("Farm"), None, "a number at the end can be part of the name");
    assert_eq!(names("Farm 4", "Steam App 12", "x").find("Steam App 12"), None);
    assert_eq!(names("Git", "Git_is1", "x").find("git"), Some(false), "three letters prove little");
    for vague in ["Launcher", "Update", "Microsoft", "Google", "42"] {
        assert_eq!(names(vague, vague, "x").find(vague), None, "{vague} could be anyone's");
    }
    assert!(names("x", "x", "Microsoft Corporation").publisher.is_none(), "Microsoft's folder is Windows' too");
}

#[test]
fn uninstalls_an_app_and_removes_every_trace_but_nothing_else() {
    let pc = Pc::new("full");
    let app = pc.install("DemoPlayer", "Demo Player", "Demo Works Ltd.", Some(r"Programs\Demo Player"));
    let neighbor = pc.install("Neighbor", "Neighbor", "Demo Works Ltd.", Some(r"Programs\Neighbor"));
    let exe = pc.sandbox.path(r"Programs\Demo Player\Demo Player.exe");
    let (exe, near) = (exe.to_str().unwrap(), pc.sandbox.path(r"Programs\Neighbor\Neighbor.exe"));
    let near = near.to_str().unwrap();

    pc.sandbox.file(r"Settings\demo-player\settings.ini", 500, 9);
    pc.sandbox.file(r"Settings\Demo Works\Demo Player\cache\a.bin", 1500, 9);
    pc.sandbox.file(r"Settings\Demo Works\Neighbor\keep.txt", 10, 9);
    pc.sandbox.file(r"Settings\Demo Player 2\keep.txt", 10, 9);
    pc.sandbox.file(r"Shared\DemoPlayer\log.txt", 100, 9);
    pc.sandbox.file(r"Settings\Neighbor\keep.txt", 10, 9);
    pc.sandbox.file(r"Dumps\Demo Player.exe.1234.dmp", 200, 1);
    pc.sandbox.file(r"Dumps\Neighbor.exe.1234.dmp", 200, 1);
    fs::create_dir_all(pc.sandbox.path(r"Start\Tools")).unwrap();
    shortcut(&pc.sandbox.path(r"Start\Tools\Play.lnk"), Path::new(exe));
    shortcut(&pc.sandbox.path(r"Desk\Neighbor.lnk"), Path::new(near));

    let set = |key: &str, name: &str, value: &str| pc.key.create(key).set_value(name, &value).unwrap();
    let run = r"Microsoft\Windows\CurrentVersion\Run";
    set(run, "Player", &format!("\"{exe}\" --hidden"));
    set(run, "Neighbor", near);
    let approved = r"Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
    set(approved, "Player", "");
    set(approved, "Neighbor", "");
    set("DemoPlayer", "Volume", "7");
    set(r"Demo Works\Demo Player\Recent", "1", "a");
    set(r"Demo Works\Neighbor", "x", "keep");
    set(r"Classes\demo-play\shell\open\command", "", &format!("\"{exe}\" \"%1\""));
    set(r"Classes\near-play\shell\open\command", "", near);
    set(r"Classes\http\shell\open\command", "", exe); // Windows needs this one, whoever it leads to
    set(r"Classes\*\shell\Play with Demo\command", "", exe);
    set(r"Classes\CLSID\{11111111-2222-3333-4444-555555555555}\InprocServer32", "", &exe.replace(".exe", ".dll"));
    set(r"Microsoft\Windows\CurrentVersion\App Paths\demo.exe", "", exe);
    let cache = r"Classes\Local Settings\Software\Microsoft\Windows\Shell\MuiCache";
    set(cache, &format!("{exe}.FriendlyAppName"), "Demo Player");
    set(cache, &format!("{near}.FriendlyAppName"), "Neighbor");

    let print = Footprint::new(&pc.places, &app);
    let watch = Watch::default();
    assert_eq!(uninstall(&app, &watch), Ok(Ending::Gone));
    assert!(!app.source.is_installed() && neighbor.source.is_installed());

    let found = print.find_leftovers(&pc.places);
    assert_eq!(pc.traces(&found, true), [
        r"HKCU\Classes\*\shell\Play with Demo",
        r"HKCU\Classes\CLSID\{11111111-2222-3333-4444-555555555555}",
        &format!(r"HKCU\{cache}: {exe}.FriendlyAppName").replace(pc.sandbox.path("").to_str().unwrap().trim_end_matches('\\'), "~"),
        r"HKCU\Classes\demo-play",
        r"HKCU\Demo Works\Demo Player",
        r"HKCU\DemoPlayer",
        r"HKCU\Microsoft\Windows\CurrentVersion\App Paths\demo.exe",
        &format!(r"HKCU\{approved}: Player"),
        &format!(r"HKCU\{run}: Player"),
        r"~\Dumps\Demo Player.exe.1234.dmp",
        r"~\Programs\Demo Player",
        r"~\Settings\Demo Works\Demo Player",
        r"~\Settings\demo-player",
        r"~\Shared\DemoPlayer",
        r"~\Start\Tools\Play.lnk",
    ]);
    assert_eq!(pc.traces(&found, false), [""; 0]);
    assert_eq!(found.iter().find(|l| l.what == What::Program).unwrap().size, 1000);

    let result = remove(&pc.places, &app, &all(&found), false).unwrap();
    assert_eq!((result.gone, result.left, &result.saved), (15, 0, &None));
    assert!(print.find_leftovers(&pc.places).is_empty(), "no trace is left");
    assert!(!pc.sandbox.path(r"Start\Tools").exists(), "a menu folder goes when nothing is left in it");
    for kept in [r"Settings\Demo Works\Neighbor\keep.txt", r"Settings\Demo Player 2\keep.txt", r"Settings\Neighbor\keep.txt", r"Dumps\Neighbor.exe.1234.dmp", r"Desk\Neighbor.lnk", r"Programs\Neighbor\Neighbor.exe"] {
        assert!(pc.sandbox.path(kept).exists(), "{kept} belongs to another app");
    }
    for (key, name) in [(run, "Neighbor"), (approved, "Neighbor"), (r"Demo Works\Neighbor", "x"), (r"Classes\near-play\shell\open\command", ""), (r"Classes\http\shell\open\command", "")] {
        assert!(pc.key.open(key).get_raw_value(name).is_ok(), "{key} has to stay");
    }
    assert_eq!(pc.key.open(cache).enum_values().count(), 1);
}

#[test]
fn what_might_be_someone_elses_is_not_certain() {
    let pc = Pc::new("maybe");
    // The folder is called differently, nothing in it says whose it is, and its name turns up in the settings.
    let app = pc.install("{11111111-2222-3333-4444-555555555555}", "Fancy Editor", "Fancy", Some(r"Programs\Suite\FEdit"));
    pc.sandbox.file(r"Settings\FEdit\a.txt", 10, 1);
    pc.sandbox.file(r"Settings\Fancy Editor\a.txt", 10, 1);
    let found = Footprint::new(&pc.places, &app).find_leftovers(&pc.places);
    assert_eq!(pc.traces(&found, false), [r"~\Programs\Suite\FEdit", r"~\Settings\FEdit"]);
    assert!(pc.traces(&found, true).contains(&r"~\Settings\Fancy Editor".to_owned()));

    // With its uninstaller in it, the folder is certain. One named after the maker is not, and not even mentioned when it holds another app.
    let tool = pc.install("Tool", "Handy Tool", "Handy Works", Some(r"Programs\HT\tool-files"));
    let remover = pc.sandbox.file(r"Programs\HT\tool-files\unins000.exe", 10, 0);
    pc.key.create(r"Microsoft\Windows\CurrentVersion\Uninstall\Tool").set_value("UninstallString", &remover.to_str().unwrap()).unwrap();
    let found = Footprint::new(&pc.places, &pc.app("Handy Tool")).find_leftovers(&pc.places);
    assert!(pc.traces(&found, true).contains(&r"~\Programs\HT\tool-files".to_owned()), "{:?}", tool.name);
    let starter = pc.install("Works Starter", "Works Starter", "Big Works", Some(r"Programs\Big Works"));
    pc.sandbox.file(r"Settings\Big Works\Side Kick\a.txt", 10, 1);
    pc.key.create(r"Big Works\Side Kick");
    let list = |pc: &Pc| pc.traces(&Footprint::new(&pc.places, &starter).find_leftovers(&pc.places), false);
    assert_eq!(list(&pc), [r"HKCU\Big Works", r"~\Programs\Big Works", r"~\Settings\Big Works"]);
    pc.install("Side Kick", "Side Kick", "Big Works", None);
    assert_eq!(list(&pc), [r"~\Programs\Big Works"]);

    // Two versions of one app: the name means both, so it proves nothing.
    let old = pc.install("Script-3.14", "Script 3.14.1", "Script Makers", Some(r"Programs\Script\314"));
    pc.install("Script-3.15", "Script 3.15.2", "Script Makers", Some(r"Programs\Script\315"));
    pc.sandbox.file(r"Settings\Script\shared.txt", 10, 1);
    let found = Footprint::new(&pc.places, &old).find_leftovers(&pc.places);
    let listed = [pc.traces(&found, true), pc.traces(&found, false)].concat();
    assert!(!listed.iter().any(|t| t.contains("Settings") || t.ends_with(r"Programs\Script") || t.contains("315")), "{listed:?}");
}

#[test]
fn a_folder_with_other_apps_in_it_stays() {
    let pc = Pc::new("shared");
    let launcher = pc.install("Launcher One", "Launcher One", "One", Some(r"Programs\Launcher One"));
    let game = pc.install("Game", "Some Game", "Studio", Some(r"Programs\Launcher One\games\Some Game"));
    let twin = pc.install("Suite - de", "Suite - de", "Maker", Some(r"Programs\Suite"));
    pc.install("Suite - en", "Suite - en", "Maker", Some(r"Programs\Suite"));
    for app in [&launcher, &twin] {
        let found = Footprint::new(&pc.places, app).find_leftovers(&pc.places);
        assert!(!all(&found).iter().any(|t| matches!(t, Trace::Folder(_))), "{}: {found:?}", app.name);
        let folder = Trace::Folder(app.folder.clone().unwrap());
        let result = remove(&pc.places, app, &[folder], false).unwrap();
        assert_eq!((result.gone, result.left), (0, 1), "also when asked directly");
        assert!(app.folder.as_ref().unwrap().is_dir());
    }
    let found = Footprint::new(&pc.places, &game).find_leftovers(&pc.places);
    assert!(all(&found).contains(&Trace::Folder(game.folder.clone().unwrap())), "the game itself can go");
}

#[test]
fn nothing_important_can_be_removed() {
    let places = Places::real();
    let fence = Fence::new(&places, &[]);
    let folder = |id| win::known_folder(&id).unwrap();
    let (windows, programs, local) = (folder(FOLDERID_Windows), folder(FOLDERID_ProgramFiles), folder(FOLDERID_LocalAppData));
    let mut folders = vec![
        PathBuf::from("C:\\"), PathBuf::from("C:"), windows.clone(), windows.join("Temp"), windows.join("System32"), windows.join(r"System32\drivers"),
        programs.clone(), programs.join("Common Files"), programs.join("WindowsApps"), programs.join("Windows Media Player"), programs.join("Windows NT"), local.clone(), local.join("Microsoft"), local.join("Packages"),
        local.join("Temp"), local.join("Programs"), folder(FOLDERID_ProgramFilesX86), folder(FOLDERID_ProgramData), folder(FOLDERID_ProgramData).join("Package Cache"),
        folder(FOLDERID_RoamingAppData), folder(FOLDERID_RoamingAppData).join("Microsoft"), folder(FOLDERID_Profile), folder(FOLDERID_Profile).join("Documents"),
        folder(FOLDERID_Documents), folder(FOLDERID_Desktop), folder(FOLDERID_Downloads), folder(FOLDERID_Pictures), PathBuf::from(r"\\server\share\x"),
        folder(FOLDERID_Programs), folder(FOLDERID_CommonPrograms), PathBuf::from("Relative"), PathBuf::new(), local.join(r"Microsoft\..\Temp"),
    ];
    folders.extend(windows.parent().map(|drive| drive.join("Users")));
    for path in folders {
        assert!(!fence.allows(&Trace::Folder(path.clone())), "{} must stay", path.display());
    }
    for path in [windows.join("explorer.exe"), folder(FOLDERID_Desktop).join("letter.docx"), folder(FOLDERID_Desktop).join(r"..\Documents\x.lnk"), local.join("x.dmp")] {
        assert!(!fence.allows(&Trace::File(path.clone())), "{} must stay", path.display());
    }
    for path in [
        "Software", r"Software\Microsoft", r"Software\Microsoft\Windows", r"Software\Classes", r"Software\Classes\.txt", r"Software\Classes\exefile", r"Software\Classes\CLSID",
        r"Software\Classes\Directory", r"Software\Classes\*", r"Software\Policies", r"Software\Policies\Microsoft", r"Software\WOW6432Node", r"Software\WOW6432Node\Microsoft",
        r"Software\Microsoft\Windows\CurrentVersion", r"Software\Microsoft\Windows\CurrentVersion\Run", r"Software\Microsoft\Windows\CurrentVersion\Uninstall", "SYSTEM",
        r"SYSTEM\CurrentControlSet\Services\Tcpip", r"Software\", r"Software\\x", "", r"Softwarex\Demo", r"Software\A\B\C", r"Software\Clients\Mail", r"Software\Classes\http",
        r"Software\Google",
    ] {
        for hive in [Hive::User, Hive::Machine] {
            assert!(!fence.allows(&Trace::Key(hive, path.into())), "{path} must stay");
        }
    }
    for path in [r"Software\Microsoft\Windows\CurrentVersion\Policies", r"Software\Microsoft\Windows NT\CurrentVersion\Winlogon", r"Software\Demo", r"SYSTEM\CurrentControlSet\Control"] {
        assert!(!fence.allows(&Trace::Value(Hive::Machine, path.into(), "x".into())), "values in {path} must stay");
    }
    // Every service that Windows runs from its own folder, however that is written. C:\WindowsAzure, for one, is not that folder.
    let services = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(SERVICES).unwrap();
    let is_own = |name: &String| {
        let program = services.open_subkey(name).and_then(|k| k.get_value::<String, _>("ImagePath")).unwrap_or_default().to_lowercase();
        let program = program.trim_start_matches(['"', '\\', '?']);
        ["%systemroot%\\", "systemroot\\", "system32\\", "c:\\windows\\", "%windir%\\"].iter().any(|start| program.starts_with(start))
    };
    let own: Vec<String> = services.enum_keys().flatten().filter(is_own).collect();
    assert!(own.len() > 100);
    for name in own.iter().map(String::as_str).chain(["Tcpip", "Schedule", "EventLog", "", r"Tcpip\Parameters", "NoSuchService"]) {
        assert!(!fence.allows(&Trace::Service(name.into())), "service {name} must stay");
    }
    assert!(!fence.allows(&Trace::Task(r"\Microsoft\Windows\Defrag\ScheduledDefrag".into())));

    for path in [r"Software\Demo", r"Software\Google\Chrome", r"Software\Valve\Steam", r"Software\Classes\demo", r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Demo"] {
        assert!(fence.allows(&Trace::Key(Hive::User, path.into())), "{path} is an app's own");
    }
    assert!(fence.allows(&Trace::Value(Hive::User, r"Software\Microsoft\Windows\CurrentVersion\Run".into(), "Demo".into())));
}

#[test]
fn a_link_inside_is_removed_without_what_it_leads_to() {
    let pc = Pc::new("link");
    let app = pc.install("Linked", "Linked", "Maker", Some(r"Programs\Linked"));
    let precious = pc.sandbox.file(r"Precious\photo.jpg", 10, 1);
    let link = pc.sandbox.path(r"Programs\Linked\link");
    let made = Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&link).arg(precious.parent().unwrap()).output().unwrap();
    assert!(made.status.success() && link.join("photo.jpg").is_file());
    let read_only = pc.sandbox.file(r"Programs\Linked\deep\er\read-only.txt", 10, 1);
    let mut rights = fs::metadata(&read_only).unwrap().permissions();
    rights.set_readonly(true);
    fs::set_permissions(&read_only, rights).unwrap();

    let found = Footprint::new(&pc.places, &app).find_leftovers(&pc.places);
    assert_eq!(found.iter().find(|l| l.what == What::Program).unwrap().size, 1010, "what a link leads to does not count");
    let result = remove(&pc.places, &app, &all(&found), false).unwrap();
    assert_eq!(result.left, 0);
    assert!(!pc.sandbox.path(r"Programs\Linked").exists() && precious.is_file());
}

#[test]
fn saved_registry_entries_can_be_put_back() {
    let pc = Pc::new("saved");
    let app = pc.install("Saver", "Saver App", "Maker", None);
    let key = pc.key.create(r"Saver App\Deep \ key");
    pc.key.create(r"Saver App\Empty");
    let raw = |bytes: &[u8], vtype| RegValue { bytes: bytes.to_vec().into(), vtype };
    let values = [
        ("", raw(&"C:\\a \"b\"\0".encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>(), winreg::enums::REG_SZ)),
        ("Ünï \"code\\", raw(&"čau 🐇\0".encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>(), winreg::enums::REG_SZ)),
        ("lines", raw(&"one\r\ntwo\0".encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>(), winreg::enums::REG_SZ)),
        ("number", raw(&[1, 2, 3, 250], winreg::enums::REG_DWORD)),
        ("big", raw(&[1, 2, 3, 4, 5, 6, 7, 8], REG_QWORD)),
        ("bytes", raw(&[0, 255, 16], REG_BINARY)),
        ("none", raw(&[], REG_BINARY)),
        ("path", raw(&"%TEMP%\0".encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>(), REG_EXPAND_SZ)),
        ("many", raw(&"a\0b\0\0".encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>(), REG_MULTI_SZ)),
    ];
    for (name, value) in &values {
        key.set_raw_value(name, value).unwrap();
    }
    let run = r"Microsoft\Windows\CurrentVersion\Run";
    pc.key.create(run).set_value("Saver App", &"x").unwrap();
    pc.key.create(run).set_value("Other", &"y").unwrap();

    let root = pc.key.0.clone();
    let traces = [
        Trace::Key(Hive::User, format!(r"{root}\Saver App")),
        Trace::Value(Hive::User, format!(r"{root}\{run}"), "Saver App".into()),
    ];
    let result = remove(&pc.places, &app, &traces, true).unwrap();
    assert_eq!((result.gone, result.left), (2, 0));
    let open = |path: &str| RegKey::predef(HKEY_CURRENT_USER).open_subkey(format!(r"{root}\{path}"));
    assert!(open("Saver App").is_err());

    let file = result.saved.unwrap().join("Registry entries.reg");
    assert!(!String::from_utf8_lossy(&fs::read(&file).unwrap()).contains("Other"), "only what was removed is saved");
    assert!(Command::new("reg").arg("import").arg(&file).output().unwrap().status.success());
    let back = open(r"Saver App\Deep \ key").unwrap();
    for (name, value) in &values {
        let now = back.get_raw_value(name).unwrap();
        assert_eq!((now.bytes, now.vtype), (value.bytes.clone(), value.vtype.clone()), "{name:?} comes back as it was");
    }
    assert_eq!(back.enum_values().count(), values.len());
    assert!(open(r"Saver App\Empty").is_ok());
    assert_eq!(open(run).unwrap().enum_values().count(), 2);
}

#[test]
fn copes_with_a_missing_uninstaller_and_with_giving_up() {
    let pc = Pc::new("missing");
    let mut app = pc.install("Ghost", "Ghost App", "Maker", Some(r"Programs\Ghost App"));
    let Source::Desktop { uninstaller, .. } = &mut app.source else { panic!() };
    *uninstaller = r"C:\No Such Folder\uninstall.exe /x".into();
    assert_eq!(uninstall(&app, &Watch::default()), Ok(Ending::NoUninstaller));
    let old = pc.key.create(r"Microsoft\Windows\CurrentVersion\Uninstall\Old Game");
    for (name, value) in [("DisplayName", "Old Game"), ("UninstallString", r"C:\No Such Folder\remove.exe")] {
        old.set_value(name, &value).unwrap();
    }
    old.set_value("EstimatedSize", &9_000_000u32).unwrap();
    let old = pc.app("Old Game");
    assert!(old.is_gone && old.size.is_none() && !app.is_gone, "what is not there takes no space");
    // Everything of it is a leftover then, its place on the list included.
    let found = Footprint::new(&pc.places, &app).find_leftovers(&pc.places);
    assert!(found.iter().any(|l| l.what == What::ListEntry) && found.iter().any(|l| l.what == What::Program));
    assert_eq!(remove(&pc.places, &app, &all(&found), false).unwrap().left, 0);
    assert!(!app.source.is_installed());

    // An uninstaller that closes without doing anything.
    let mut stubborn = pc.install("Stubborn", "Stubborn", "Maker", None);
    let Source::Desktop { uninstaller, .. } = &mut stubborn.source else { panic!() };
    *uninstaller = "whoami.exe".into();
    let watch = std::sync::Arc::new(Watch::default());
    let shared = watch.clone();
    let waiting = std::thread::spawn(move || uninstall(&stubborn, &shared));
    let start = std::time::Instant::now();
    while !watch.closed.load(std::sync::atomic::Ordering::Relaxed) {
        assert!(start.elapsed().as_secs() < 20, "the window has to know that the uninstaller closed");
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    watch.stop.store(true, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(waiting.join().unwrap(), Ok(Ending::Stopped));
}

#[test]
fn the_administrator_copy_checks_everything_again() {
    for trace in [
        Trace::Folder(r"C:\Some Folder\App".into()), Trace::File(r"C:\x y.lnk".into()), Trace::Key(Hive::Machine, r"Software\A: b".into()),
        Trace::Value(Hive::User, r"Software\X".into(), r"C:\a::b.exe".into()), Trace::Service("Demo Service".into()), Trace::Task(r"\Demo\Task".into()),
    ] {
        assert_eq!(Trace::from_argument(&trace.to_argument().unwrap()), Some(trace));
    }
    for odd in [Trace::Key(Hive::Machine, "Software\\a\" /b".into()), Trace::Folder("C:\\x\\".into())] {
        assert_eq!(odd.to_argument(), None);
    }
    let run = |list: &[&str]| remove::run_from_arguments(&list.iter().map(|a| a.to_string()).collect::<Vec<_>>());
    for wrong in [&[][..], &["keep"], &["burn", "x"], &["delete", "x", "folder"], &["delete", "x", "key:HKEY_USERS:x"], &["delete", "x", "nonsense:x"]] {
        assert_eq!(run(wrong), 2, "{wrong:?}");
    }
    let sandbox = Sandbox::new("admin");
    let letter = sandbox.file(r"letter.docx", 10, 1);
    assert_eq!(run(&["delete", "x", &format!("file:{}", letter.display())]), 0);
    assert!(letter.is_file(), "a file that is no shortcut and no crash report stays");
}

/// Puts one small file into the real Recycle Bin, so it only runs when asked for.
#[test]
#[ignore = "uses the real Recycle Bin"]
fn removed_folders_go_to_the_recycle_bin() {
    let pc = Pc::new("bin");
    let app = pc.install("Binned", "Binned", "Maker", Some(r"Programs\Binned"));
    let result = remove(&pc.places, &app, &[Trace::Folder(app.folder.clone().unwrap())], true).unwrap();
    assert_eq!((result.gone, result.left), (1, 0));
    assert!(!app.folder.unwrap().exists());
}
