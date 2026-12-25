//! Drives the real window without showing it: finds controls by the names screen readers use, and clicks them.

mod common;

use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{Mode, Sandbox, StandIn, TestKey, dead_address};
use egui::{Key, accesskit::Role};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use pc_tune_up::advisor::Page;
use pc_tune_up::care::{DriveCare, Job};
use pc_tune_up::cleaner::{CleanPath, CleanTarget};
use pc_tune_up::proxy::{ProxyState, ProxyStore, WindowsProxy};
use pc_tune_up::services::{Checkup, Reading, Services};
use pc_tune_up::settings::{Switches, Tweak};
use pc_tune_up::startup::StartupManager;
use pc_tune_up::system::{ProcessMonitor, Vitals};
use pc_tune_up::ui::App;
use pc_tune_up::win;
use windows::Win32::UI::Shell::FOLDERID_System;
use winreg::RegKey;
use winreg::enums::{HKEY_CURRENT_USER, KEY_WRITE};

/// Windows keeps proxy settings per connection name. Nothing uses this one, so the real proxy never changes.
const TEST_CONNECTION: &str = "PCTuneUpTest";

/// The real thing, except that a click can only reach things made for the test.
fn harmless(sandbox: &Sandbox, key: &TestKey) -> Services {
    Services {
        startup: StartupManager::at(&key.0),
        proxy: WindowsProxy { connection: Some(TEST_CONNECTION.into()) },
        proxies: ProxyStore::open(&sandbox.path("proxies.txt")),
        clean_targets: Vec::new(),
        switches: Switches { read: |_| true, write: |_, _| Err("Not in a test.".into()), before: sandbox.path("before.txt") },
        care: |_| Err("Not in a test.".into()),
        ..Services::real()
    }
}

fn open(services: Services) -> Harness<'static, App> {
    Harness::builder().with_size([1100.0, 780.0]).build_eframe(|cc| App::new(&cc.egui_ctx, Some(true), services).unwrap())
}

fn wait(window: &mut Harness<App>, what: &str, done: impl Fn(&Harness<App>) -> bool) {
    let start = Instant::now();
    loop {
        window.step();
        if done(window) {
            window.step();
            return;
        }
        assert!(start.elapsed() < Duration::from_secs(30), "waited too long for: {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn shows(window: &Harness<App>, text: &str) -> bool {
    window.query_all_by_label_contains(text).next().is_some()
}

fn wait_for(window: &mut Harness<App>, text: &str) {
    wait(window, text, |w| shows(w, text));
}

fn click(window: &mut Harness<App>, role: Role, name: &str) {
    window.get_by_role_and_label(role, name).click_accesskit();
    window.step();
    window.step();
}

fn press(window: &mut Harness<App>, button: &str) {
    click(window, Role::Button, button);
}

fn is_on(window: &Harness<App>, name: &str) -> bool {
    window.get_by_role_and_label(Role::Switch, name).accesskit_node().toggled() == Some(egui::accesskit::Toggled::True)
}

fn fill(window: &mut Harness<App>, field: &str, text: &str) {
    window.get_by_role_and_label(Role::TextInput, field).focus();
    window.step();
    window.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
    window.step();
    window.get_by_role_and_label(Role::TextInput, field).type_text(text);
    window.step();
}

#[test]
fn every_page_opens_from_the_menu() {
    let (sandbox, key) = (Sandbox::new("pages"), TestKey::new("pages"));
    let mut window = open(harmless(&sandbox, &key));
    wait_for(&mut window, "Memory in use");
    for (name, sign) in [
        ("Cleanup", "Choose what to remove."),
        ("Drive care", "Optimize drive"),
        ("Startup apps", "No apps start with Windows"),
        ("Running apps", "Biggest memory users first."),
        ("Network", "DNS server"),
        ("Speed settings", "Power plan"),
        ("Large files", "The 100 biggest files over 250 MB."),
        ("Overview", "Processor in use"),
    ] {
        click(&mut window, Role::Tab, name);
        wait(&mut window, &format!("{name} to show '{sign}'"), |w| shows(w, sign));
        if name == "Large files" {
            press(&mut window, "Stop"); // no need to go through every drive
            wait_for(&mut window, "Stopped.");
        }
    }
}

#[test]
fn a_startup_switch_changes_windows() {
    let (sandbox, key) = (Sandbox::new("switch"), TestKey::new("switch"));
    key.add_startup("Demo", "notepad.exe");
    let services = harmless(&sandbox, &key);
    let manager = services.startup.clone();
    let enabled = || manager.list()[0].enabled;
    let mut window = open(services);
    window.state_mut().go(Page::Startup);
    wait_for(&mut window, "1 app starts with Windows");
    let name = manager.list()[0].name.clone();
    assert!(is_on(&window, &name));

    window.state_mut().go(Page::Overview);
    window.state_mut().go(Page::Startup); // reads the list again, and that must not undo the click
    click(&mut window, Role::Switch, &name);
    for _ in 0..20 {
        window.step();
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!enabled() && !is_on(&window, &name), "switching it off changes Windows, also from a screen reader");
    assert!(shows(&window, "No apps start with Windows"));

    // The same with a real pointer.
    window.get_by_role_and_label(Role::Switch, &name).click();
    window.step();
    window.step();
    assert!(enabled() && is_on(&window, &name), "switching it back on changes Windows");
}

#[test]
fn cleaning_up_asks_first_and_deletes_only_what_is_ticked() {
    let (sandbox, key) = (Sandbox::new("cleanup"), TestKey::new("cleanup"));
    let (junk, keep) = (sandbox.file(r"junk\a.tmp", 3000, 30), sandbox.file(r"keep\b.tmp", 5000, 30));
    let target = |name: &str, folder: &str, on_by_default| CleanTarget {
        id: name.into(),
        name: name.into(),
        on_by_default,
        paths: vec![CleanPath { root: sandbox.path(folder), min_age_days: 0 }],
        ..Default::default()
    };
    let mut services = harmless(&sandbox, &key);
    services.clean_targets = vec![target("Ticked", "junk", true), target("Unticked", "keep", false)];
    let mut window = open(services);
    window.state_mut().go(Page::Cleanup);
    wait_for(&mut window, "3 KB selected");
    let top = |window: &Harness<App>, name| window.get_by_role_and_label(Role::CheckBox, name).rect().top();
    assert!(top(&window, "Unticked") < top(&window, "Ticked"), "the largest item is listed first");

    press(&mut window, "Clean up");
    assert!(shows(&window, "Permanently delete these files?") && shows(&window, "Ticked (3 KB)") && !shows(&window, "Unticked (5 KB)"));
    press(&mut window, "Cancel");
    assert!(junk.exists() && !shows(&window, "Permanently delete"), "Cancel deletes nothing");

    press(&mut window, "Clean up");
    window.key_press(Key::Enter);
    window.step();
    window.step();
    assert!(junk.exists() && !shows(&window, "Permanently delete"), "Enter means the safe answer");

    press(&mut window, "Clean up");
    window.key_press(Key::Escape);
    window.step();
    window.step();
    assert!(junk.exists() && !shows(&window, "Permanently delete"), "and so does Esc");

    press(&mut window, "Clean up");
    press(&mut window, "Delete files");
    wait_for(&mut window, "Freed 3 KB.");
    assert!(!junk.exists() && keep.exists(), "only what was ticked is deleted");
}

#[test]
fn hibernation_is_turned_off_only_after_a_yes() {
    static OFF: AtomicBool = AtomicBool::new(false);
    static JOBS: Mutex<Vec<Job>> = Mutex::new(Vec::new());
    static ALLOWED: AtomicBool = AtomicBool::new(false);
    let (sandbox, key) = (Sandbox::new("care"), TestKey::new("care"));
    let mut services = harmless(&sandbox, &key);
    services.check = || {
        let hibernation = if OFF.load(SeqCst) { 0 } else { 6 << 30 };
        Checkup { drive: DriveCare { drive: "C:".into(), can_hibernate: true, hibernation, ..Default::default() }, ..Default::default() }
    };
    services.care = |job| {
        JOBS.lock().unwrap().push(job);
        let allowed = ALLOWED.load(SeqCst);
        if allowed && job != Job::Optimize {
            OFF.store(job == Job::HibernationOff, SeqCst);
        }
        Ok(allowed)
    };
    let jobs = || JOBS.lock().unwrap().clone();
    let mut window = open(services);
    window.state_mut().go(Page::Care);
    wait_for(&mut window, "Keeps 6.0 GB of C:");

    click(&mut window, Role::Switch, "Hibernation");
    assert!(shows(&window, "Turn off hibernation?"));
    press(&mut window, "Cancel");
    assert!(jobs().is_empty() && is_on(&window, "Hibernation"), "Cancel starts nothing");

    click(&mut window, Role::Switch, "Hibernation");
    press(&mut window, "Turn it off");
    wait_for(&mut window, "Nothing was changed, because Windows did not get permission.");
    assert!(is_on(&window, "Hibernation"), "a no to the Windows prompt leaves it on");

    ALLOWED.store(true, SeqCst);
    click(&mut window, Role::Switch, "Hibernation");
    press(&mut window, "Turn it off");
    wait_for(&mut window, "Hibernation is off. That freed 6.0 GB.");
    assert!(!is_on(&window, "Hibernation"));
    click(&mut window, Role::Switch, "Hibernation");
    wait_for(&mut window, "Hibernation is on.");
    assert!(is_on(&window, "Hibernation") && jobs() == [Job::HibernationOff, Job::HibernationOff, Job::HibernationOn]);

    press(&mut window, "Optimize now");
    wait_for(&mut window, "Drive C: is optimized.");
    press(&mut window, "Remove them");
    assert!(shows(&window, "Remove replaced Windows updates?"));
    press(&mut window, "Cancel");
    assert_eq!(jobs().last(), Some(&Job::Optimize), "removing updates asks first too");
}

#[test]
fn the_fastest_settings_come_with_a_way_back() {
    static ON: Mutex<Vec<Tweak>> = Mutex::new(Vec::new());
    let (sandbox, key) = (Sandbox::new("speed"), TestKey::new("speed"));
    let start = [Tweak::Animations, Tweak::Transparency, Tweak::GameMode];
    ON.lock().unwrap().extend(start);
    let mut services = harmless(&sandbox, &key);
    services.switches.read = |t| ON.lock().unwrap().contains(&t);
    services.switches.write = |t, on| {
        let mut all = ON.lock().unwrap();
        all.retain(|x| *x != t);
        all.extend(on.then_some(t));
        Ok(())
    };
    let mut window = open(services);
    window.state_mut().go(Page::Settings);
    wait_for(&mut window, "Use fastest settings");
    assert!(!shows(&window, "Put them back"));
    press(&mut window, "Use fastest settings");
    assert!(shows(&window, "Window animations: off") && !shows(&window, "Game Mode: on"), "lists what would change, and nothing else");
    press(&mut window, "Cancel");
    assert_eq!(ON.lock().unwrap().as_slice(), start, "Cancel changes nothing");

    press(&mut window, "Use fastest settings");
    press(&mut window, "Change them");
    wait_for(&mut window, "Every switch below is already in its fastest position.");
    assert!(!is_on(&window, "Window animations") && is_on(&window, "Game Mode"));
    press(&mut window, "Put them back");
    wait(&mut window, "the old settings", |w| is_on(w, "Window animations") && !shows(w, "Put them back"));
    let now = ON.lock().unwrap().clone();
    assert!(now.len() == start.len() && start.iter().all(|t| now.contains(t)), "everything is as it was");
}

#[test]
fn an_app_can_be_slowed_down_from_the_list() {
    let (sandbox, key) = (Sandbox::new("list"), TestKey::new("list"));
    let copy = sandbox.path("pctuneup-list.exe");
    std::fs::copy(win::known_folder(&FOLDERID_System).unwrap().join("ping.exe"), &copy).unwrap();
    const NO_WINDOW: u32 = 0x0800_0000;
    let mut dummy = Command::new(&copy).args(["-n", "60", "127.0.0.1"]).creation_flags(NO_WINDOW).stdout(Stdio::null()).spawn().unwrap();
    // Only the stand-in is on the list, so nothing else can be clicked.
    let look = || {
        let mut apps = ProcessMonitor::default().read();
        apps.retain(|a| a.process == "pctuneup-list");
        apps
    };
    let services = Services { read: Arc::new(move || Reading { vitals: Vitals::read(), cpu: 0.0, apps: look() }), ..harmless(&sandbox, &key) };
    let mut window = open(services);
    window.state_mut().go(Page::Running);
    wait_for(&mut window, "Slow down: ");
    let name = look()[0].name.clone();
    press(&mut window, &format!("Slow down: {name}"));
    let slowed = look()[0].slowed;
    wait_for(&mut window, "Slowed down. pctuneup-list");
    press(&mut window, &format!("Full speed: {name}"));
    let back = !look()[0].slowed;
    wait_for(&mut window, "runs at full speed again.");
    dummy.kill().unwrap();
    dummy.wait().unwrap();
    for _ in 0..50 {
        if std::fs::remove_file(&copy).is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(slowed && back);
}

fn forget_test_connection() {
    let path = r"Software\Microsoft\Windows\CurrentVersion\Internet Settings\Connections";
    if let Ok(key) = RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(path, KEY_WRITE) {
        let _ = key.delete_value(TEST_CONNECTION);
    }
}

/// Uses the real page, but on the made-up connection.
#[test]
fn the_proxy_section_is_careful() {
    let real = WindowsProxy::default();
    let before = real.read().unwrap();
    let (sandbox, key) = (Sandbox::new("proxy"), TestKey::new("proxy"));
    let (good, dead) = (StandIn::start(Mode::Works), dead_address());
    let services = harmless(&sandbox, &key);
    let proxy = services.proxy.clone();
    let saved = || ProxyStore::open(&sandbox.path("proxies.txt")).items.len();

    let original = ProxyState { skip: "*.corp.example".into(), script_url: "http://corp/x.pac".into(), auto_detect: true, ..Default::default() };
    proxy.write(&original).unwrap();
    assert_eq!(proxy.read().unwrap(), original, "settings are written and read back unchanged");

    let mut window = open(services);
    window.state_mut().go(Page::Network);
    wait_for(&mut window, "No proxy in use. This PC connects directly.");

    fill(&mut window, "Proxy address and port", "socks5://1.2.3.4:1080");
    press(&mut window, "Add proxy");
    assert!(shows(&window, "Windows has no full support for SOCKS proxies.") && saved() == 0, "a bad address is explained, not saved");

    fill(&mut window, "Proxy address and port", &good.address);
    fill(&mut window, "Proxy name", "Good");
    press(&mut window, "Add proxy");
    wait(&mut window, "the good proxy", |w| w.query_by_role_and_label(Role::Switch, "Good").is_some());
    fill(&mut window, "Proxy address and port", &dead);
    fill(&mut window, "Proxy name", "Dead");
    window.key_press(Key::Enter);
    wait(&mut window, "the dead proxy", |w| w.query_by_role_and_label(Role::Switch, "Dead").is_some());
    assert!(!shows(&window, "Windows has no full support") && saved() == 2, "good addresses are saved, by button and by Enter");

    click(&mut window, Role::Switch, "Dead");
    wait_for(&mut window, "Dead may not work");
    press(&mut window, "Leave it off");
    wait(&mut window, "the switch to go back", |w| !is_on(w, "Dead"));
    assert!(!proxy.read().unwrap().on, "a dead proxy brings a warning, and the safe answer leaves it off");

    click(&mut window, Role::Switch, "Good");
    wait_for(&mut window, "Web traffic goes through Good.");
    assert!(!shows(&window, "may not work"), "a working proxy turns on without questions");
    let now = proxy.read().unwrap();
    let expected = ProxyState { on: true, server: good.address.clone(), skip: "*.corp.example;<local>".into(), ..original.clone() };
    assert_eq!(now, expected, "and other proxy settings are kept");

    fill(&mut window, "Sites that skip the proxy", "192.168.*, *.lan");
    press(&mut window, "Save sites that skip the proxy");
    click(&mut window, Role::Switch, "Good"); // straight away: neither change may undo the other
    assert!(shows(&window, "No proxy in use.") && shows(&window, "Saved."));
    let now = proxy.read().unwrap();
    assert!(!now.on, "turning it off goes back to a direct connection");
    assert_eq!(now.skip, "192.168.*;*.lan;<local>", "the skip list is saved");

    press(&mut window, "Remove Good");
    wait(&mut window, "the good proxy to go", |w| w.query_by_role_and_label(Role::Switch, "Good").is_none());
    assert!(saved() == 1 && proxy.read().unwrap().server.is_empty(), "removing one also makes Windows forget it");

    forget_test_connection();
    let untouched = real.read().unwrap() == before;
    if !untouched {
        real.write(&before).unwrap();
    }
    assert!(untouched, "the real proxy setting never changed");
}
