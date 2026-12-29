//! Checks the parts that can do damage. Uses throwaway folders and registry keys only: nothing here
//! touches real temp files or real startup entries, and real settings are only written back with the
//! value they already have.

mod common;

use std::fs::{self, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use common::{Mode, Sandbox, SpeedServer, StandIn, TestKey, dead_address, set_age};
use pc_tune_up::advisor::{self, Level, Page};
use pc_tune_up::care::{self, DriveCare, Job};
use pc_tune_up::cleaner::{self, Blocker, CleanPath, CleanTarget};
use pc_tune_up::hardware::{self, Hardware, MemorySpeed, Screen};
use pc_tune_up::network::{self, Connection, DnsChoice};
use pc_tune_up::proxy::{ProxyStore, SavedProxy, parse_address, test_proxy};
use pc_tune_up::services::Checkup;
use pc_tune_up::settings::{self, Group, Switches, Tweak};
use pc_tune_up::speedtest::{self, Server, Step, Trouble};
use pc_tune_up::startup::{StartupManager, find_task, parse_exe};
use pc_tune_up::system::{self, ProcessId, ProcessMonitor, RunningApp, Vitals};
use pc_tune_up::{files, format, win};
use windows::Win32::UI::Shell::*;

const GB: u64 = 1 << 30;

fn target(root: &Path, min_age_days: u64) -> CleanTarget {
    CleanTarget { name: "test".into(), paths: vec![CleanPath { root: root.into(), min_age_days }], ..Default::default() }
}

#[test]
fn cleaning_removes_only_old_files() {
    let sandbox = Sandbox::new("cleaning");
    let junk = sandbox.path("junk");
    let old = sandbox.file(r"junk\old.tmp", 1000, 30);
    let nested = sandbox.file(r"junk\a\b\old.tmp", 2000, 30);
    let read_only = sandbox.file(r"junk\readonly.tmp", 500, 30);
    let mut rights = fs::metadata(&read_only).unwrap().permissions();
    rights.set_readonly(true);
    fs::set_permissions(&read_only, rights).unwrap();
    let fresh = sandbox.file(r"junk\fresh.tmp", 1000, 1);
    let unpacked = sandbox.file(r"junk\unpacked-today.dll", 1000, 30);
    set_age(&unpacked, 0, 30);
    let locked = sandbox.file(r"junk\locked.tmp", 1000, 30);
    let treasure = sandbox.file(r"precious\photo.jpg", 1000, 30);
    let junction = junk.join("link");
    let linked = Command::new("cmd.exe").args(["/c", "mklink", "/J"]).arg(&junction).arg(sandbox.path("precious")).stdout(Stdio::null()).status();
    assert!(linked.unwrap().success() && junction.is_dir(), "the junction for this test exists");
    set_age(&junk.join(r"a\b"), 30, 30);
    set_age(&junk.join("a"), 30, 30);

    let target = target(&junk, 7);
    let scan = cleaner::scan(&target);
    assert_eq!((scan.files, scan.bytes), (4, 4500), "a scan counts only old files");
    assert!(old.exists() && nested.exists(), "a scan deletes nothing");

    let clean = {
        let _in_use = OpenOptions::new().read(true).share_mode(0).open(&locked).unwrap();
        cleaner::clean(&target)
    };
    assert!(!old.exists() && !nested.exists(), "old files are removed, including nested ones");
    assert!(!junk.join("a").exists(), "and so are old folders that end up empty");
    assert!(!read_only.exists(), "old read-only files are removed");
    assert!(fresh.exists(), "a recent file is kept");
    assert!(unpacked.exists(), "a file unpacked today with an old modified date is kept");
    assert!(locked.exists(), "a file in use is skipped");
    assert_eq!(clean.left_alone, 1, "and reported");
    assert_eq!((clean.files, clean.bytes), (3, 3500), "freed space counts only what was really deleted");
    assert!(treasure.exists() && junction.exists(), "files behind a junction are never touched");
    assert!(junk.is_dir(), "the cleaned folder itself stays");
    fs::remove_dir(&junction).unwrap(); // removes the link, not what it leads to
    assert!(treasure.exists());
}

#[test]
fn a_browser_cache_waits_until_the_browser_is_closed() {
    let sandbox = Sandbox::new("blocked");
    let cache = sandbox.file(r"cache\data", 100, 30);
    let mut busy = target(&sandbox.path("cache"), 0);
    let me = std::env::current_exe().unwrap().file_stem().unwrap().to_string_lossy().into_owned();
    busy.blocker = Some(Blocker { process: me, name: "Test".into() });
    let result = cleaner::clean(&busy);
    assert_eq!(result.blocked.as_deref(), Some("Test is open. Close it to clean this."));
    assert!(cache.exists() && result.files == 0);
}

#[test]
fn the_cleaner_refuses_folders_that_matter() {
    let profile = win::known_folder(&FOLDERID_Profile).unwrap();
    let mut refuse = vec![
        r"C:\".into(),
        "".into(),
        "Temp".into(),
        r"\\server\share".into(),
        profile.parent().unwrap().to_path_buf(),
        profile.join("Downloads"),
        profile.join("does-not-exist"),
        profile.join("DOCUM~1"),
        profile.join(r"AppData\Local\..\..\Desktop"),
    ];
    for id in [
        FOLDERID_Profile, FOLDERID_Windows, FOLDERID_ProgramFiles, FOLDERID_ProgramData, FOLDERID_LocalAppData, FOLDERID_RoamingAppData,
        FOLDERID_Documents, FOLDERID_Desktop, FOLDERID_Pictures, FOLDERID_Downloads,
    ] {
        refuse.extend(win::known_folder(&id));
    }
    for path in refuse {
        assert!(!cleaner::is_safe_root(&path), "must refuse {path:?}");
    }
    assert!(cleaner::is_safe_root(&std::env::temp_dir()), "accepts the real temp folder");
    let targets = cleaner::build_targets();
    assert!(targets.iter().any(|t| t.is_recycle_bin) && targets.iter().any(|t| t.id == "temp"));
    for path in targets.iter().flat_map(|t| &t.paths).filter(|p| p.root.is_dir()) {
        assert!(cleaner::is_safe_root(&path.root), "must accept {:?}", path.root);
    }
}

/// Apps keep sign-ins, messages and settings right next to their caches.
#[test]
fn only_the_cache_folders_of_apps_are_cleaned() {
    let caches = [
        "cache", "code cache", "gpucache", "cache2", "cacheddata", "cachedextensionvsixs", "_cacache", "v3-cache", "go-build", "data", "temp",
        "crashdumps", "reportarchive", "reportqueue", "minidump", "livekernelreports", "d3dscache", "dxcache", "glcache", "dxccache", "vkcache",
        "displaydriver", "amd",
    ];
    let own_temp = std::env::temp_dir();
    for target in cleaner::build_targets() {
        for path in target.paths.iter().filter(|p| p.root != own_temp) {
            let name = path.root.file_name().unwrap().to_string_lossy().to_lowercase();
            assert!(caches.contains(&name.as_str()), "{} would clean {:?}", target.name, path.root);
            assert!(name != "data" || path.root.ends_with(r"Spotify\Data"), "{:?} is not a cache", path.root);
        }
        let is_app = target.name.ends_with(" cache") && target.id != "shaders";
        assert!(!is_app || target.blocker.is_some(), "{} waits until the app is closed", target.name);
    }
}

#[test]
fn startup_entries_switch_off_and_on() {
    let key = TestKey::new("flags");
    key.add_startup("Demo", r#""C:\Windows\System32\notepad.exe" /x"#);
    let manager = StartupManager::at(&key.0);
    let only = || manager.list().pop().unwrap();
    let mut entry = only();
    assert!(entry.enabled, "an entry with no flag counts as on");
    manager.set_enabled(&mut entry, false).unwrap();
    assert!(!entry.enabled && !only().enabled, "switching off sticks");
    let flag = key.open(r"Explorer\StartupApproved\Run").get_raw_value("Demo").unwrap().bytes;
    assert!(flag.len() == 12 && flag[0] == 3, "the flag has the format Task Manager writes");
    assert!(i64::from_le_bytes(flag[4..].try_into().unwrap()) > 0, "with the time it was switched off");
    manager.set_enabled(&mut entry, true).unwrap();
    assert!(only().enabled, "switching back on works");
    assert!(key.open("Run").get_raw_value("Demo").is_ok(), "the startup entry itself is never removed");
}

#[test]
fn startup_commands_lead_to_the_program() {
    let sandbox = Sandbox::new("commands");
    let exe = sandbox.file(r"My App\app.exe", 10, 0);
    let path = exe.display();
    assert_eq!(parse_exe(&format!("\"{path}\" --hidden")), Some(exe.clone()), "quoted path with arguments");
    assert_eq!(parse_exe(&format!("{path} --hidden")), Some(exe.clone()), "unquoted path with spaces");
    assert!(parse_exe(r"%WINDIR%\System32\notepad.exe").is_some(), "environment variables");
    assert!(parse_exe("rundll32.exe shell32.dll,Something").is_some(), "bare program name");
    assert!(parse_exe("notepad").is_some(), "without .exe");
    assert_eq!(parse_exe(r#""C:\gone\app.exe""#), None, "a missing program is reported as missing");

    // Some apps start through a launcher that lives next to folders named after each version.
    let launcher = sandbox.file(r"Chat\Update.exe", 10, 0);
    let real = sandbox.file(r"Chat\app-1.2.3\Chat.exe", 10, 0);
    let key = TestKey::new("commands");
    key.add_startup("Chat", &format!("\"{}\" --processStart Chat.exe", launcher.display()));
    let entry = StartupManager::at(&key.0).list().pop().unwrap();
    assert_eq!((entry.name.as_str(), entry.process.as_deref()), ("Chat", Some("Chat")), "an entry is named after the app, not its launcher");
    assert_eq!(entry.icon, Some(real), "and shows the app's icon");
}

#[test]
fn store_apps_switch_off_and_on() {
    let (sandbox, key) = (Sandbox::new("store-apps"), TestKey::new("store-apps"));
    let folder = sandbox.path("Maker.Chat");
    fs::create_dir_all(&folder).unwrap();
    let manifest = r#"<Package><Properties><DisplayName>Chat app</DisplayName><PublisherDisplayName>Maker &amp; Co</PublisherDisplayName></Properties>
        <Applications><Application Id="App" Executable="app\Chat.exe" EntryPoint="x"><Extensions>
        <desktop:Extension Category="windows.startupTask" Executable="app\Starter.exe" EntryPoint="x">
        <desktop:StartupTask TaskId="ChatStart" Enabled="true" DisplayName="Chat" /></desktop:Extension>
        <uap5:Extension Category="windows.startupTask"><uap5:StartupTask TaskId="Second"/></uap5:Extension>
        </Extensions></Application></Applications></Package>"#;
    fs::write(folder.join("AppxManifest.xml"), manifest).unwrap();
    key.create(r"AppModel\Repository\Packages\Maker.Chat_1.2.3.4_x64__abc123").set_value("PackageRootFolder", &folder.as_os_str()).unwrap();
    let task = key.create(r"AppModel\SystemAppData\Maker.Chat_abc123\ChatStart");
    task.set_value("State", &2u32).unwrap();
    key.create(r"AppModel\SystemAppData\Maker.Chat_abc123\SomethingElse").set_value("State", &2u32).unwrap();
    key.create(r"AppModel\SystemAppData\Gone.App_abc123\Start").set_value("State", &2u32).unwrap();

    let manager = StartupManager::at(&key.0);
    let mut list = manager.list();
    assert_eq!(list.len(), 1, "lists only startup tasks of apps that are installed: {list:?}");
    let mut entry = list.pop().unwrap();
    assert_eq!((entry.name.as_str(), entry.publisher.as_deref()), ("Chat", Some("Maker & Co")));
    assert_eq!(entry.exe, Some(folder.join(r"app\Starter.exe")));
    assert!(entry.enabled);
    let state = || task.get_value::<u32, _>("State").unwrap();
    manager.set_enabled(&mut entry, false).unwrap();
    assert!(!entry.enabled && !manager.list()[0].enabled && state() == 1, "switching off writes what Task Manager writes");
    assert!(task.get_value::<u64, _>("LastDisabledTime").unwrap() > 1_700_000_000, "with the time it was switched off");
    manager.set_enabled(&mut entry, true).unwrap();
    assert!(entry.enabled && state() == 2, "and back on");
    task.set_value("State", &4u32).unwrap();
    assert!(manager.set_enabled(&mut entry, false).is_err() && state() == 4, "a choice made by an organization stays");

    let second = find_task(manifest, "Second").unwrap();
    assert_eq!(second.executable.as_deref(), Some(r"app\Chat.exe"), "a task without its own program starts the app");
    assert_eq!(second.name.as_deref(), Some("Chat app"), "and one without a name is named after it");
    assert_eq!(find_task(manifest, "Third"), None);
}

/// Real names and folders, read only.
#[test]
fn installed_store_apps_have_names() {
    for entry in StartupManager::default().list() {
        assert!(!entry.name.trim().is_empty() && !entry.name.contains("ms-resource"), "{entry:?}");
    }
}

#[test]
fn the_process_list_adds_up() {
    let mut monitor = ProcessMonitor::default();
    monitor.read();
    std::thread::sleep(Duration::from_millis(500));
    let apps = monitor.read();
    assert!(apps.len() > 20, "finds running programs ({})", apps.len());
    let me = apps.iter().find(|a| a.ids.iter().any(|i| i.pid == std::process::id())).unwrap();
    assert!(!me.can_close, "never offers to close itself");
    for name in ["explorer", "svchost", "csrss", "lsass", "dwm", "winlogon", "services", "system"] {
        assert!(!apps.iter().any(|a| a.process.eq_ignore_ascii_case(name) && a.can_close), "never offers to close {name}");
    }
    let cpu: f64 = apps.iter().map(|a| a.cpu).sum();
    assert!((0.0..=1.05).contains(&cpu), "processor shares add up to 100% or less ({cpu:.2})");
    let (used, total) = (apps.iter().map(|a| a.memory).sum::<u64>(), Vitals::read().memory_total);
    assert!(used > 0 && used < total, "memory adds up to less than installed ({} of {})", format::size(used), format::size(total));
}

#[test]
fn closing_an_app_is_polite_first() {
    // A second copy of a console program that this test owns, renamed so the group holds nothing else.
    let sandbox = Sandbox::new("closing");
    let copy = sandbox.path("pctuneup-dummy.exe");
    fs::copy(win::known_folder(&FOLDERID_System).unwrap().join("ping.exe"), &copy).unwrap();
    const NO_WINDOW: u32 = 0x0800_0000;
    let mut dummy = Command::new(&copy).args(["-n", "60", "127.0.0.1"]).creation_flags(NO_WINDOW).stdout(Stdio::null()).spawn().unwrap();
    std::thread::sleep(Duration::from_millis(300));
    let app = ProcessMonitor::default().read().into_iter().find(|a| a.process == "pctuneup-dummy").unwrap();
    assert!(app.can_close, "an ordinary program can be closed");

    assert_eq!(system::close(&app, false, Duration::from_millis(500)), 1);
    assert!(dummy.try_wait().unwrap().is_none(), "a polite close never kills a program that ignores it");

    let reused = RunningApp { ids: vec![ProcessId { created: app.ids[0].created - 1, ..app.ids[0] }], ..app.clone() };
    assert_eq!(system::close(&reused, true, Duration::from_millis(200)), 0);
    assert!(dummy.try_wait().unwrap().is_none(), "a reused process id is not killed by mistake");

    assert_eq!(system::close(&app, true, Duration::from_secs(3)), 0);
    assert!(dummy.try_wait().unwrap().is_some(), "force close ends it");
    // Windows can hold a program file for a moment after it ends.
    for _ in 0..50 {
        if fs::remove_file(&copy).is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn an_app_can_be_slowed_down_and_sped_up() {
    let sandbox = Sandbox::new("pace");
    let copy = sandbox.path("pctuneup-pace.exe");
    fs::copy(win::known_folder(&FOLDERID_System).unwrap().join("ping.exe"), &copy).unwrap();
    const NO_WINDOW: u32 = 0x0800_0000;
    const BELOW_NORMAL: u32 = 0x4000;
    let mut dummy = Command::new(&copy).args(["-n", "60", "127.0.0.1"]).creation_flags(NO_WINDOW | BELOW_NORMAL).stdout(Stdio::null()).spawn().unwrap();
    std::thread::sleep(Duration::from_millis(300));
    let look = || ProcessMonitor::default().read().into_iter().find(|a| a.process == "pctuneup-pace").unwrap();
    let app = look();
    let before = system::slow_down(&app);
    let slowed = look().slowed;
    let known = before.as_ref().is_some_and(|b| b.len() == 1 && b[0].priority == BELOW_NORMAL);
    // Asking again tells how it runs now. How it started differs: programs on build servers begin with less.
    const IDLE: u32 = 0x40;
    let during = system::slow_down(&app).unwrap_or_default();
    let is_held = during.iter().all(|p| p.priority == IDLE && p.memory <= 2) && during.len() == 1;
    let stale = RunningApp { ids: vec![ProcessId { created: app.ids[0].created - 1, ..app.ids[0] }], ..app.clone() };
    let refuses_stale = !system::full_speed(&stale, &[]) && look().slowed;
    let restored = system::full_speed(&app, before.as_deref().unwrap_or_default());
    let again = system::slow_down(&look()).unwrap_or_default();
    let is_back = Some(&again) == before.as_ref();
    dummy.kill().unwrap();
    dummy.wait().unwrap();
    assert!(!app.slowed, "an ordinary app is not shown as slowed down");
    assert!(slowed && is_held, "slowing down works: {during:?}");
    assert!(known, "and the old priority is noted: {before:?}");
    assert!(refuses_stale, "a reused process id is left alone");
    assert!(restored && is_back, "full speed brings back the old priority");
    for _ in 0..50 {
        if fs::remove_file(&copy).is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn drive_jobs_use_only_fixed_commands() {
    let commands = |job: Job| {
        job.commands("C:").into_iter().map(|(tool, arguments)| format!("{tool} {}", arguments.join(" "))).collect::<Vec<_>>().join(", ")
    };
    assert_eq!(Job::ALL.map(commands), [
        "defrag.exe C: /O",
        "Dism.exe /Online /Cleanup-Image /StartComponentCleanup",
        "powercfg.exe /hibernate off",
        "powercfg.exe /hibernate on",
        r"reg.exe add HKLM\SYSTEM\CurrentControlSet\Control\GraphicsDrivers /v HwSchMode /t REG_DWORD /d 2 /f",
        r"reg.exe add HKLM\SYSTEM\CurrentControlSet\Control\GraphicsDrivers /v HwSchMode /t REG_DWORD /d 1 /f",
        "net.exe stop Audiosrv /y, net.exe start Audiosrv",
        "net.exe stop bthserv /y, net.exe start bthserv",
    ]);
    for bad in [&[][..], &["format"], &["optimize", "D:"], &["optimize & calc"], &[""]] {
        let arguments: Vec<String> = bad.iter().map(|s| s.to_string()).collect();
        assert_eq!(care::run_from_arguments(&arguments), 2, "the administrator step refuses {bad:?}");
    }
    let drive = DriveCare::read();
    assert!(drive.drive.len() == 2 && drive.drive.ends_with(':'));
    assert!(drive.hibernation == 0 || drive.hibernation > 100 << 20, "the hibernation file has a believable size");
}

#[test]
fn hardware_speed_is_read_from_the_firmware() {
    // One part of another kind, a module, an empty slot and a slower module, as firmware lays them out.
    let module = |size: u16, rated: u16, now: u16| {
        let mut part = vec![0u8; 0x28];
        (part[0], part[1]) = (17, 0x28);
        part[0x0C..0x0E].copy_from_slice(&size.to_le_bytes());
        part[0x15..0x17].copy_from_slice(&rated.to_le_bytes());
        part[0x20..0x22].copy_from_slice(&now.to_le_bytes());
        part.extend(b"DIMM 1\0Maker\0\0");
        part
    };
    let other = vec![4, 6, 1, 0, 9, 9, 0, 0];
    let table = [other, module(8192, 3600, 2133), module(0, 0, 0), module(8192, 3200, 2133)].concat();
    let speed = hardware::memory_speed(&table).unwrap();
    assert_eq!(speed, MemorySpeed { now: 2133, rated: 3200 }, "goes by the slowest module, and skips empty slots");
    assert!(speed.is_held_back() && !MemorySpeed { now: 5200, rated: 5600 }.is_held_back());
    assert_eq!(hardware::memory_speed(&module(8192, 0, 2133)), None, "does not guess what the firmware leaves out");
    for end in 0..table.len() {
        hardware::memory_speed(&table[..end]); // a table that is cut short must not crash the app
    }
    assert!(Screen { now: 60, best: 144 }.is_held_back() && !Screen { now: 59, best: 60 }.is_held_back());
    for screen in Hardware::read().screens {
        assert!(screen.now > 1 && screen.best >= screen.now, "{screen:?}");
    }
}

#[test]
fn the_real_program_opens_and_closes_when_asked() {
    let mut program = Command::new(env!("CARGO_BIN_EXE_pc-tune-up")).spawn().unwrap();
    let list = ProcessMonitor::default().read();
    let id = *list.iter().flat_map(|a| &a.ids).find(|i| i.pid == program.id()).unwrap();
    let app = RunningApp { ids: vec![id], ..Default::default() };
    // Its window takes a moment to appear. From then on, starting it again only brings that window to the front.
    let has_window = || ProcessMonitor::default().read().iter().any(|a| !a.windows.is_empty() && a.ids.contains(&id));
    let is_open = (0..100).any(|_| has_window() || { std::thread::sleep(Duration::from_millis(100)); false });
    if is_open && !win::is_elevated() {
        let mut second = Command::new(env!("CARGO_BIN_EXE_pc-tune-up")).spawn().unwrap();
        let done = (0..100).any(|_| second.try_wait().unwrap().is_some() || { std::thread::sleep(Duration::from_millis(50)); false });
        if !done {
            second.kill().unwrap();
            program.kill().unwrap();
        }
        assert!(done && has_window(), "a second copy leaves, and the first one stays");
    }
    let closed = (0..60).any(|_| system::close(&app, false, Duration::from_millis(500)) == 0);
    if !closed {
        program.kill().unwrap();
    }
    assert!(program.wait().unwrap().success(), "it opens a window, and ends without an error when that is closed");
}

#[test]
fn large_files_come_largest_first() {
    let sandbox = Sandbox::new("large");
    sandbox.file(r"large\small.bin", 1000, 1);
    sandbox.file(r"large\big.bin", 300_000, 1);
    sandbox.file(r"large\sub\bigger.bin", 500_000, 1);
    let roots = [sandbox.path("large")];
    let found = files::find(&roots, 200_000, 10, &AtomicBool::new(false), &|_, _, _| {}).unwrap();
    let names: Vec<_> = found.iter().map(|f| f.path.file_name().unwrap().to_string_lossy().into_owned()).collect();
    assert_eq!(names, ["bigger.bin", "big.bin"]);
    assert!(!win::short_date(found[0].modified).is_empty());
    assert!(files::find(&roots, 200_000, 10, &AtomicBool::new(true), &|_, _, _| {}).is_none(), "and the search can be stopped");
}

#[test]
fn settings_can_be_read_and_written_back() {
    // The NVIDIA driver has a check of its own, which stays away from the real settings.
    for tweak in Tweak::ALL.into_iter().filter(|t| t.group() != Group::Nvidia) {
        let before = tweak.read();
        tweak.write(before).unwrap();
        assert_eq!(tweak.read(), before, "{}", tweak.name());
    }
    let active = || settings::power_plans().into_iter().find(|p| p.active).unwrap().id;
    let before = active();
    settings::activate_plan(&before).unwrap();
    assert_eq!(active(), before);
}

#[test]
fn one_graphics_option_changes_without_the_others() {
    let change = |line, on| settings::with_option(line, "SwapEffectUpgradeEnable", on);
    assert_eq!(change("", true), "SwapEffectUpgradeEnable=1;");
    assert_eq!(change("VRROptimizeEnable=0;SwapEffectUpgradeEnable=1;", false), "VRROptimizeEnable=0;SwapEffectUpgradeEnable=0;");
}

#[test]
fn the_fastest_settings_can_be_undone() {
    static ON: Mutex<Vec<Tweak>> = Mutex::new(Vec::new());
    fn read(tweak: Tweak) -> bool {
        ON.lock().unwrap().contains(&tweak)
    }
    fn write(tweak: Tweak, on: bool) -> Result<(), String> {
        let mut all = ON.lock().unwrap();
        all.retain(|t| *t != tweak);
        if on {
            all.push(tweak);
        }
        Ok(())
    }
    let sandbox = Sandbox::new("fastest");
    let start = [Tweak::Animations, Tweak::GameMode, Tweak::GameCapture];
    let is_as_before = || Tweak::ALL.iter().all(|t| read(*t) == start.contains(t));
    ON.lock().unwrap().extend(start);

    // The folder for the note can't be made where a file is in the way.
    let blocked = Switches { read, write, before: sandbox.file("file", 1, 0).join("before.txt") };
    assert!(blocked.speed_up(&blocked.slow(Group::Windows)).is_err() && is_as_before(), "nothing changes when the old settings can't be noted");

    let switches = Switches { read, write, before: sandbox.path(r"new\before.txt") };
    let slow = || [Group::Windows, Group::Games].map(|g| switches.slow(g)).concat();
    assert!(!switches.can_put_back(Group::Windows) && slow().contains(&Tweak::Animations) && !slow().contains(&Tweak::GameMode));
    switches.speed_up(&slow()).unwrap();
    assert!(slow().is_empty(), "every switch is in its fastest position");
    assert!(!read(Tweak::FullPower) && !read(Tweak::EndTask), "what is a matter of taste stays as it is");
    write(Tweak::Transparency, true).unwrap();
    switches.speed_up(&slow()).unwrap();
    write(Tweak::Animations, true).unwrap();
    switches.speed_up(&slow()).unwrap();
    let again = Switches { ..switches.clone() }; // as after a restart
    again.put_back(Group::Windows).unwrap();
    assert!(!read(Tweak::GameCapture) && again.can_put_back(Group::Games) && !again.can_put_back(Group::Windows), "each page puts back its own");
    again.put_back(Group::Games).unwrap();
    assert!(read(Tweak::Animations) && read(Tweak::GameMode) && read(Tweak::GameCapture), "the first settings come back, not later ones");
    assert!(!again.can_put_back(Group::Games) && !again.before.exists(), "and there is nothing left to put back");
}

#[test]
fn proxy_addresses_are_checked() {
    assert_eq!(parse_address(" http://10.0.0.5:8080/ ").as_deref(), Ok("10.0.0.5:8080"), "accepts a pasted proxy link");
    assert_eq!(parse_address("proxy.example.com:3128").as_deref(), Ok("proxy.example.com:3128"), "accepts a host name");
    assert_eq!(parse_address("[2606:4700::1111]:80").as_deref(), Ok("[2606:4700::1111]:80"), "accepts an IPv6 address");
    for bad in [
        "", "10.0.0.5", "10.0.0.5:0", "10.0.0.5:99999", "10.0.0.5:abc", ":80", "bad host:80", "a;b:80", "socks5://1.2.3.4:1080",
        "user:pass@1.2.3.4:80", "1.2.3.4:80:user:pass",
    ] {
        assert!(parse_address(bad).is_err(), "explains what is wrong with '{bad}'");
    }
    let sandbox = Sandbox::new("store");
    let file = sandbox.path(r"store\proxies.txt");
    let mut store = ProxyStore::open(&file);
    store.items.push(SavedProxy { address: "10.0.0.5:8080".into(), name: "Home\tserver".into() });
    store.save().unwrap();
    assert_eq!(ProxyStore::open(&file).items, [SavedProxy { address: "10.0.0.5:8080".into(), name: "Home server".into() }], "the list survives a restart");
    fs::write(&file, b"\xEF\xBB\xBF10.0.0.5:8080\tCaf\xE9\r\n10.0.0.6:80").unwrap();
    assert_eq!(ProxyStore::open(&file).items.len(), 2, "a list saved by another editor is not lost");
}

#[test]
fn the_connection_is_found() {
    let link = Connection::read().expect("these checks need an internet connection");
    assert!(link.index > 0 && link.address.is_some() && link.traffic().is_some());
    assert!(DnsChoice::presets().iter().filter(|p| p.matches(&link.manual_dns)).count() <= 1, "recognises the current DNS setting");
}

#[test]
fn dns_servers_are_timed() {
    assert!(network::measure_dns("1.1.1.1").is_some(), "a working one");
    assert!(network::measure_dns("127.0.0.77").is_none(), "one that does not answer");
}

#[test]
fn dns_changes_use_only_safe_commands() {
    let ip = |list: &[String]| list.iter().map(|s| s.parse().unwrap()).collect::<Vec<_>>();
    let cloudflare = &DnsChoice::presets()[1];
    let (v4, v6) = (ip(&cloudflare.v4), ip(&cloudflare.v6));
    assert_eq!(
        network::dns_commands(12, 0, &v4, &v6),
        [
            "interface ipv4 set dnsservers name=12 source=static address=1.1.1.1 validate=no",
            "interface ipv4 add dnsservers name=12 address=1.0.0.1 index=2 validate=no",
        ],
        "leaves IPv6 alone when it is not in use"
    );
    assert_eq!(network::dns_commands(12, 9, &v4, &v6).len(), 4);
    let automatic = ["interface ipv4 set dnsservers name=12 source=dhcp", "interface ipv6 set dnsservers name=9 source=dhcp"];
    assert_eq!(network::dns_commands(12, 9, &[], &[]), automatic, "automatic undoes both kinds of address");
    for bad in [
        &["12", "0", "1.1.1.1&calc", "auto"][..], &["x", "0", "auto", "auto"], &["12", "0", "auto"], &["12", "0", "", "auto"],
        &["12", "0", "2606:4700::1111", "auto"], &["12", "0", "auto", "1.1.1.1"], &[],
    ] {
        let arguments: Vec<String> = bad.iter().map(|s| s.to_string()).collect();
        assert_eq!(network::set_dns_from_arguments(&arguments), 2, "the administrator step refuses {bad:?}");
    }
}

#[test]
fn proxies_are_tested_before_use() {
    let good = StandIn::start(Mode::Works);
    let result = test_proxy(&good.address, 8000);
    assert!(result.works && result.message.starts_with("Works"), "a working proxy: {}", result.message);
    let locked = StandIn::start(Mode::WantsSignIn);
    let result = test_proxy(&locked.address, 8000);
    assert!(result.works && result.message.contains("sign-in"), "a proxy with a password: {}", result.message);
    let junk = StandIn::start(Mode::NotAProxy);
    let result = test_proxy(&junk.address, 8000);
    assert!(!result.works && result.message.contains("doesn't work as a proxy"), "a server that is not a proxy: {}", result.message);
    let result = test_proxy(&dead_address(), 8000);
    assert!(!result.works && result.message == "No answer", "a proxy that is down: {}", result.message);
}

#[test]
fn advice_fits_the_pc() {
    let day = |n: u64| Duration::from_secs(n * 86_400);
    let healthy = Vitals { memory_total: 32 * GB, memory_free: 16 * GB, disk_total: 1000 * GB, disk_free: 500 * GB, disk_name: "C:".into(), uptime: day(1) };
    let fine = Checkup::default();
    assert!(advisor::review(&healthy, &[], 5, &fine).is_empty(), "a healthy PC gets no advice");
    assert!(advisor::summarize(0, 0, 0).title.contains("good shape"), "and is told so");

    let struggling = Vitals { memory_free: GB, disk_free: 100 * GB, uptime: day(12), ..healthy };
    let all = advisor::review(&struggling, &[], 18, &fine);
    assert_eq!(all.len(), 4, "a struggling PC gets all four");
    assert!(all[0].level == Level::Bad && all[0].action.unwrap().1 == Page::Running, "worst first");
    let app = |name: &str, memory| RunningApp { name: name.into(), can_close: true, memory, ..Default::default() };
    let detail = |app| advisor::review(&struggling, &[app], 0, &fine)[0].detail.clone();
    assert!(detail(app("Game", 25 * GB)).contains("Game"), "names the app when an app is using the memory");
    assert!(!detail(app("Notes", 2 * GB)).contains("Notes"), "does not blame a small app for memory it isn't using");

    let held_back = Checkup {
        drive: DriveCare { hibernation: 12 * GB, ..Default::default() },
        hardware: Hardware { screens: vec![Screen { now: 60, best: 60 }, Screen { now: 60, best: 144 }], memory: None },
        saving_power: true,
    };
    let pages: Vec<Page> = advisor::review(&Vitals { disk_free: 500 * GB, memory_free: 16 * GB, uptime: day(1), ..struggling.clone() }, &[], 0, &held_back)
        .iter().filter_map(|f| f.action).map(|a| a.1).collect();
    assert_eq!(pages, [Page::Settings, Page::Settings], "mentions a slow screen and power plan, and hibernation only when space is short");
    assert!(advisor::review(&struggling, &[], 0, &held_back).iter().any(|f| f.action.is_some_and(|a| a.1 == Page::Care) && f.figure == "12.0 GB"));

    let headline = advisor::summarize(4, 4 * GB, 96 * GB);
    assert!(headline.offers_cleanup && headline.title.ends_with("100.0\u{a0}GB") && headline.detail.contains("96.0\u{a0}GB"), "leads with the space that can be freed");
    assert!(!advisor::summarize(4, GB / 2, 0).offers_cleanup, "does not make a fuss about a little junk");
}

#[test]
fn numbers_read_well() {
    assert_eq!([0, 1023, 1024, 5 << 20, 999 << 20, 1000 << 20, 3 * GB / 2].map(format::size), ["0 B", "1023 B", "1 KB", "5 MB", "999 MB", "1.0 GB", "1.5 GB"]);
    assert_eq!([format::count(1, "day"), format::count(1_234_567, "file")], ["1 day", "1,234,567 files"]);
    assert_eq!([0.0, 40e3, 60e3, 9.96e6, 54e6, 1e9, 2.5e9].map(format::speed), ["0 Mbps", "0 Mbps", "0.1 Mbps", "10.0 Mbps", "54 Mbps", "1 Gbps", "2.5 Gbps"]);
}

#[test]
fn the_speed_test_measures_both_directions() {
    let server = SpeedServer::start(1.5);
    let news = Mutex::new(Vec::new());
    let speed = speedtest::measure(&server.at, &AtomicBool::new(false), &|p| news.lock().unwrap().push(p)).unwrap();
    // Nothing on this PC is as slow as the server pretends to be, so what it sent and got is what has to come out.
    for (name, rate, moved) in [("down", speed.down, &server.sent), ("up", speed.up, &server.received)] {
        let real = moved.load(Ordering::SeqCst) as f64 * 8.0 / 1.5;
        assert!((0.6..1.6).contains(&(rate / real)), "{name}: {rate:.0} instead of {real:.0}");
    }
    assert!(speed.ping.is_some_and(|ms| ms < 20) && speed.ping_down.is_some() && speed.ping_up.is_some());
    assert!(speed.bytes > 1_000_000);
    let news = news.into_inner().unwrap();
    for step in [Step::Ping, Step::Down, Step::Up] {
        let mut shares = news.iter().filter(|p| p.step == step).map(|p| p.share);
        assert!(shares.clone().is_sorted() && shares.next_back() == Some(1.0), "{step:?} goes from start to end");
    }
}

#[test]
fn a_speed_test_that_cant_run_says_why() {
    let server = SpeedServer::start(1.0);
    let quiet = |_: speedtest::Progress| {};
    assert_eq!(speedtest::measure(&server.at, &AtomicBool::new(true), &quiet).unwrap_err(), Trouble::Stopped);
    let port = dead_address().rsplit(':').next().unwrap().parse().unwrap();
    let dead = Server { port, ..server.at.clone() };
    assert_eq!(speedtest::measure(&dead, &AtomicBool::new(false), &quiet).unwrap_err(), Trouble::NoAnswer);
    let refusing = StandIn::start(Mode::NotAProxy);
    let port = refusing.address.rsplit(':').next().unwrap().parse().unwrap();
    assert_eq!(speedtest::measure(&Server { port, ..server.at.clone() }, &AtomicBool::new(false), &quiet).unwrap_err(), Trouble::Refused);
}

/// Uses the real servers and some data, so only when asked for.
#[test]
#[ignore]
fn the_real_speed_test_works() {
    let speed = speedtest::measure(&Server { seconds: 3.0, ..Server::default() }, &AtomicBool::new(false), &|_| {}).unwrap();
    println!("{speed:?}\n{:?}", speed.verdict());
    assert!(speed.down > 1e5 && speed.up > 1e5);
}
