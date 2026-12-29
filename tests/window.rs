//! Drives the real window without showing it: finds controls by the names screen readers use, and clicks them.

mod common;

use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{Dummy, Mode, Sandbox, SpeedServer, StandIn, TestKey, dead_address, install, no_controls};
use egui::{Key, accesskit::Role};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use pc_tune_up::advisor::Page;
use pc_tune_up::apps::Places;
use pc_tune_up::boost::{Boost, Controls};
use pc_tune_up::care::{DriveCare, Job};
use pc_tune_up::cleaner::{CleanPath, CleanResult, CleanTarget};
use pc_tune_up::games::Shops;
use pc_tune_up::graphics::{Card, Graphics, Scheduling};
use pc_tune_up::hardware::{Hardware, MemorySpeed, Screen};
use pc_tune_up::monitor::CardLoad;
use pc_tune_up::mouse;
use pc_tune_up::network::{Kind, Lag};
use pc_tune_up::power::{Power, PowerState};
use pc_tune_up::regions;
use pc_tune_up::proxy::{ProxyState, ProxyStore, WindowsProxy};
use pc_tune_up::services::{Checkup, Reading, Services};
use pc_tune_up::settings::{Switches, Tweak, animations_on};
use pc_tune_up::speedtest::Trouble;
use pc_tune_up::startup::StartupManager;
use pc_tune_up::system::{ProcessMonitor, RunningApp, Vitals, Window};
use pc_tune_up::ui::App;
use pc_tune_up::win;
use windows::Win32::UI::Shell::FOLDERID_System;
use windows::core::GUID;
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
        speed: Arc::new(|_, _| Err(Trouble::NoAnswer)),
        clean_targets: Vec::new(),
        switches: Switches { read: |_| true, write: |_, _| Err("Not in a test.".into()), before: sandbox.path("before.txt") },
        care: |_| Err("Not in a test.".into()),
        places: Places::at(&key.0, &sandbox.path("")),
        shops: Shops::at(&key.0, &sandbox.path("")),
        boost: Boost::open(&sandbox.path("Notes"), no_controls()),
        graphics: Graphics::default,
        lag: || None,
        regions: Vec::new,
        mouse: |_, _| Err(mouse::Trouble::Refused),
        flush_dns: || false,
        diary: sandbox.path("played.txt"),
        play: |_, _| Err("Not in a test.".into()),
        pick_program: |_| None,
        restart_driver: || Err("Not in a test.".into()),
        look: sandbox.path("look.txt"),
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
        ("Uninstall apps", "No apps found"),
        ("Startup apps", "No apps start with Windows"),
        ("Running apps", "Biggest memory users first."),
        ("Gaming", "No games found."),
        ("Network", "DNS server"),
        ("Speed settings", "Power plan"),
        ("Themes", "Every theme has its own animal"),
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
fn a_theme_is_worn_at_once_and_remembered() {
    let (sandbox, key) = (Sandbox::new("themes"), TestKey::new("themes"));
    let chosen = |window: &Harness<App>, name: &str| {
        window.get_by_role_and_label(Role::RadioButton, name).accesskit_node().toggled() == Some(egui::accesskit::Toggled::True)
    };
    let page = |window: &Harness<App>| window.ctx.global_style().visuals.panel_fill;
    let mut window = open(harmless(&sandbox, &key));
    window.state_mut().go(Page::Themes);
    wait_for(&mut window, "Every theme has its own animal");
    assert!(chosen(&window, "Dust") && !sandbox.path("look.txt").exists());

    let mut seen = vec![page(&window)];
    for name in ["Ember", "Deep sea", "Frost", "Blossom", "Night"] {
        click(&mut window, Role::RadioButton, name);
        assert!(chosen(&window, name) && !chosen(&window, "Dust"));
        assert!(!seen.contains(&page(&window)), "{name} has colors of its own");
        seen.push(page(&window));
        assert_eq!(window.ctx.global_style().visuals.dark_mode, !["Frost", "Blossom"].contains(&name));
        assert_eq!(std::fs::read_to_string(sandbox.path("look.txt")).unwrap(), name);
    }
    drop(window);

    let mut window = open(harmless(&sandbox, &key));
    assert_eq!(page(&window), seen[5], "Night is still on");
    window.state_mut().go(Page::Themes);
    wait_for(&mut window, "Every theme has its own animal");
    assert!(chosen(&window, "Night"));
    click(&mut window, Role::RadioButton, "Dust");
    assert_eq!(page(&window), seen[0]);
}

#[test]
fn a_theme_that_cant_be_saved_is_worn_anyway() {
    let (sandbox, key) = (Sandbox::new("no-themes"), TestKey::new("no-themes"));
    let in_the_way = sandbox.file("file", 1, 0);
    let mut window = open(Services { look: in_the_way.join("look.txt"), ..harmless(&sandbox, &key) });
    let before = window.ctx.global_style().visuals.panel_fill;
    window.state_mut().go(Page::Themes);
    wait_for(&mut window, "Every theme has its own animal");
    click(&mut window, Role::RadioButton, "Night");
    wait_for(&mut window, "The theme could not be saved for the next time.");
    assert_ne!(window.ctx.global_style().visuals.panel_fill, before);
}

#[test]
fn an_app_is_uninstalled_together_with_what_it_leaves_behind() {
    let (sandbox, key) = (Sandbox::new("uninstall"), TestKey::new("uninstall"));
    install(&sandbox, &key, "Demo Player", "Demo Works", Some(r"Programs\Demo Player"));
    install(&sandbox, &key, "Demo Runtime", "Demo Works", None);
    let settings = sandbox.file(r"Settings\Demo Player\settings.ini", 10, 1);
    let shared = sandbox.file(r"Shared\Demo Player\keep.txt", 10, 1);
    key.create("Demo Player").set_value("Volume", &"7").unwrap();

    let mut window = open(harmless(&sandbox, &key));
    window.state_mut().go(Page::Uninstall);
    wait_for(&mut window, "Demo Player");
    assert!(shows(&window, "Parts that other apps need"), "the runtime is kept apart");
    fill(&mut window, "Find an app", "runtime");
    assert!(!shows(&window, "Uninstall Demo Player") && shows(&window, "Uninstall Demo Runtime"));
    fill(&mut window, "Find an app", "demo player");

    press(&mut window, "Uninstall Demo Player");
    assert!(shows(&window, "Uninstall Demo Player?"));
    press(&mut window, "Cancel");
    assert!(key.open(r"Microsoft\Windows\CurrentVersion\Uninstall").open_subkey("Demo Player").is_ok(), "Cancel changes nothing");

    press(&mut window, "Uninstall Demo Player");
    press(&mut window, "Uninstall");
    wait_for(&mut window, "Demo Player is gone, but left 4 things behind");
    let kept = format!("Data for all users: {}", shared.parent().unwrap().display());
    click(&mut window, Role::CheckBox, &kept);
    click(&mut window, Role::CheckBox, "Keep a way back"); // leaves the real Recycle Bin alone
    press(&mut window, "Remove leftovers");
    assert!(shows(&window, "This can't be undone.") && shows(&window, "This includes what the app saved"));
    assert!(settings.is_file(), "nothing goes before the answer");
    press(&mut window, "Delete for good");
    wait_for(&mut window, "1 thing of Demo Player left");
    assert!(!settings.exists() && shared.is_file() && !sandbox.path(r"Programs\Demo Player").exists());
    assert!(RegKey::predef(HKEY_CURRENT_USER).open_subkey(format!(r"{}\Demo Player", key.0)).is_err());

    click(&mut window, Role::CheckBox, &kept);
    press(&mut window, "Remove leftovers");
    press(&mut window, "Delete for good");
    wait_for(&mut window, "No trace of Demo Player is left");
    press(&mut window, "Done");
    wait_for(&mut window, "Demo Runtime");
}

#[test]
fn waiting_for_an_uninstaller_can_be_stopped() {
    let (sandbox, key) = (Sandbox::new("stop-waiting"), TestKey::new("stop-waiting"));
    install(&sandbox, &key, "Stubborn", "Maker", None);
    install(&sandbox, &key, "Ghost", "Maker", Some(r"Programs\Ghost"));
    let entry = |name: &str| key.create(&format!(r"Microsoft\Windows\CurrentVersion\Uninstall\{name}"));
    entry("Stubborn").set_value("UninstallString", &"whoami.exe").unwrap(); // ends without removing anything
    entry("Ghost").set_value("UninstallString", &r"C:\No Such Folder\gone.exe").unwrap();

    let mut window = open(harmless(&sandbox, &key));
    window.state_mut().go(Page::Uninstall);
    wait_for(&mut window, "Stubborn");
    press(&mut window, "Uninstall Stubborn");
    press(&mut window, "Uninstall");
    wait_for(&mut window, "The app is still on this PC");
    press(&mut window, "Stop waiting");
    wait_for(&mut window, "Uninstall Stubborn");

    press(&mut window, "Uninstall Ghost");
    press(&mut window, "Uninstall");
    wait_for(&mut window, "Ghost has no uninstaller");
    press(&mut window, "Look for it");
    wait_for(&mut window, "2 things of Ghost found");
    press(&mut window, "Leave the rest");
    wait_for(&mut window, "Uninstall Ghost");
    assert!(sandbox.path(r"Programs\Ghost\Ghost.exe").is_file());

    // A store that keeps its games in its own folder.
    install(&sandbox, &key, "Game Store", "Maker", Some(r"Programs\Game Store"));
    install(&sandbox, &key, "Hill Racer", "Maker", Some(r"Programs\Game Store\games\Hill Racer"));
    window.state_mut().go(Page::Overview);
    window.state_mut().go(Page::Uninstall);
    wait_for(&mut window, "Uninstall Game Store");
    press(&mut window, "Uninstall Game Store");
    assert!(shows(&window, "Hill Racer is inside its folder, and will probably be removed too."));
    press(&mut window, "Cancel");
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
fn a_click_on_the_tide_does_not_reach_the_buttons_below() {
    let (sandbox, key) = (Sandbox::new("tide"), TestKey::new("tide"));
    sandbox.file(r"junk\a.tmp", 2 << 20, 30);
    let mut services = harmless(&sandbox, &key);
    let paths = vec![CleanPath { root: sandbox.path("junk"), min_age_days: 0 }];
    services.clean_targets = vec![CleanTarget { id: "junk".into(), name: "Junk".into(), on_by_default: true, paths, ..Default::default() }];
    let mut window = open(services);
    window.state_mut().go(Page::Cleanup);
    wait_for(&mut window, "2 MB selected");
    press(&mut window, "Clean up");
    press(&mut window, "Delete files");
    wait_for(&mut window, "Freed 2 MB.");
    if !animations_on() {
        return; // no tide then
    }
    wait_for(&mut window, "Nothing selected"); // the scan after it, so the button works again
    let button = |window: &Harness<App>| window.get_by_role_and_label(Role::Button, "Scan again").rect().center();
    let click_there = |window: &mut Harness<App>| {
        let at = button(window);
        window.hover_at(at);
        window.step();
        window.drag_at(at);
        window.step();
        window.drop_at(at);
        window.step();
        window.step();
    };
    click_there(&mut window);
    assert!(shows(&window, "Freed 2 MB."), "the button is out of sight, so the click only sends the tide back");
    std::thread::sleep(Duration::from_millis(900));
    window.step();
    window.step();
    click_there(&mut window);
    assert!(!shows(&window, "Freed 2 MB."), "with the tide gone, the button works");
}

#[test]
fn sizes_stay_with_their_names_when_rows_move() {
    let (sandbox, key) = (Sandbox::new("rows"), TestKey::new("rows"));
    let mut services = harmless(&sandbox, &key);
    let target = |name: &str| CleanTarget { id: name.into(), name: name.into(), on_by_default: true, ..Default::default() };
    services.clean_targets = ["Small", "Empty one", "Large", "Busy"].map(target).into();
    services.scan = |t| {
        let bytes = match t.id.as_str() { "Small" => 3 << 20, "Large" => 7 << 20, "Busy" => 9 << 20, _ => 0 };
        CleanResult { bytes, files: bytes, blocked: (t.id == "Busy").then(|| "Busy is open.".into()), ..Default::default() }
    };
    let mut window = open(services);
    wait(&mut window, "the first scan", |w| !shows(w, "Checking this PC"));
    window.state_mut().go(Page::Cleanup); // moves the rows, while a second scan is on its way
    wait_for(&mut window, "10 MB selected");
    window.step();
    let height = |window: &Harness<App>, role, name| window.get_by_role_and_label(role, name).rect().center().y;
    for (name, size) in [("Large", "7 MB"), ("Small", "3 MB")] {
        let apart = height(&window, Role::CheckBox, name) - height(&window, Role::Label, size);
        assert!(apart.abs() < 6.0, "{size} should be next to {name}");
    }
    assert!(height(&window, Role::CheckBox, "Large") < height(&window, Role::CheckBox, "Small"), "the largest comes first");
    assert!(shows(&window, "Close these apps first") && window.query_by_role_and_label(Role::CheckBox, "Busy").is_none());
    assert!(shows(&window, "Already empty: Empty one.") && window.query_by_role_and_label(Role::CheckBox, "Empty one").is_none());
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

/// The whole Gaming page: a game that seems to run, a real program that is held back, and stand-ins for the rest.
#[test]
fn a_game_gets_more_of_the_pc_while_it_runs() {
    static PLAYING: AtomicBool = AtomicBool::new(false);
    static OPENED: Mutex<Vec<String>> = Mutex::new(Vec::new());
    static PICK: Mutex<Option<PathBuf>> = Mutex::new(None);
    static POWER: Mutex<u128> = Mutex::new(1);
    fn state(plan: u128) -> PowerState {
        PowerState { plan: GUID::from_u128(plan), mode: GUID::zeroed() }
    }
    let power = Power {
        read: || Some(state(*POWER.lock().unwrap())),
        write: |now| { *POWER.lock().unwrap() = now.plan.to_u128(); Ok(()) },
        faster: |now| (now == state(1)).then(|| state(2)),
    };
    let (sandbox, key) = (Sandbox::new("gaming"), TestKey::new("gaming"));
    let program = sandbox.file(r"Games\Hill Racer.exe", 10, 0);
    let dummy = Dummy::start(&sandbox, "pctuneup-window");
    let shown = dummy.look().name;
    let game = RunningApp { process: "Hill Racer".into(), path: Some(program.clone()), windows: vec![Window { title: "Hill Racer".into(), program: Some(program.clone()) }], can_close: true, ..Default::default() };
    let look = || {
        let mut apps = ProcessMonitor::default().read();
        apps.retain(|a| a.process == "pctuneup-window");
        // Small helpers without a window are not on offer.
        apps.iter_mut().for_each(|a| a.windows = vec![Window::default()]);
        apps
    };
    let read = move || {
        let mut apps = look();
        apps.extend(PLAYING.load(SeqCst).then(|| game.clone()));
        Reading { vitals: Vitals::read(), cpu: 0.0, card: Some(CardLoad { busy: 0.97, heat: Some(66.0), memory: 5 << 30, memory_total: 8 << 30 }), apps }
    };
    let services = Services {
        read: Arc::new(read),
        boost: Boost::open(&sandbox.path("Notes"), Controls { power, ..no_controls() }),
        pick_program: |_| PICK.lock().unwrap().clone(),
        play: |file, _| { OPENED.lock().unwrap().push(file.into()); Ok(()) },
        ..harmless(&sandbox, &key)
    };
    let boost = services.boost.clone();
    let mut window = open(services);
    window.state_mut().go(Page::Gaming);
    wait_for(&mut window, "No games found.");
    assert!(!is_on(&window, "Game boost"), "off until the user wants it");
    assert!(!is_on(&window, "Steady aim") && is_on(&window, "Keep the screen on") && shows(&window, "No game yet"));
    click(&mut window, Role::Switch, "Steady aim");
    click(&mut window, Role::Switch, "Keep the screen on");
    assert!(is_on(&window, "Steady aim") && !is_on(&window, "Keep the screen on") && boost.choices().aim && !boost.choices().screen);

    // The game is added, after a program that can't be one.
    *PICK.lock().unwrap() = Some(win::known_folder(&FOLDERID_System).unwrap().join("notepad.exe"));
    press(&mut window, "Add a game");
    wait_for(&mut window, "That program is a part of Windows.");
    press(&mut window, "OK");
    *PICK.lock().unwrap() = Some(program.clone());
    press(&mut window, "Add a game");
    wait_for(&mut window, "Added by you");

    press(&mut window, "Choose apps");
    wait_for(&mut window, &shown);
    click(&mut window, Role::CheckBox, &shown);
    press(&mut window, "Done");
    wait_for(&mut window, &format!("Open now: {shown}."));
    click(&mut window, Role::Switch, "Game boost");
    PLAYING.store(true, SeqCst);
    wait_for(&mut window, "Playing Hill Racer. 1 app is held back, and the processor stays at full speed.");
    assert!(dummy.look().slowed && *POWER.lock().unwrap() == 2);
    assert!(shows(&window, "Playing now") && shows(&window, "This game so far") && shows(&window, "Too short to judge"));
    PLAYING.store(false, SeqCst);
    wait_for(&mut window, "Hill Racer has ended, and everything is as it was before.");
    assert!(!dummy.look().slowed && *POWER.lock().unwrap() == 1);

    // Play works without the switch.
    click(&mut window, Role::Switch, "Game boost");
    wait(&mut window, "the switch", |w| !is_on(w, "Game boost"));
    press(&mut window, "Play Hill Racer");
    assert_eq!(OPENED.lock().unwrap().as_slice(), [program.to_string_lossy()]);
    assert!(shows(&window, "Starting Hill Racer."));
    PLAYING.store(true, SeqCst);
    wait_for(&mut window, "Playing Hill Racer. 1 app is held back");
    drop(window); // closing the window ends the boost, which `on_exit` does in the real program
    boost.close();
    assert!(!dummy.look().slowed && *POWER.lock().unwrap() == 1);

    let mut window = open(harmless(&sandbox, &key));
    window.state_mut().go(Page::Gaming);
    wait_for(&mut window, "Added by you");
    press(&mut window, "Remove Hill Racer");
    wait_for(&mut window, "No games found.");
    assert!(program.is_file(), "only the entry goes, not the game");
}

/// The window library draws a warning when two controls can't be told apart, which ends a check.
#[test]
fn programs_with_the_same_name_are_told_apart() {
    static STARTED: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let (sandbox, key) = (Sandbox::new("twins"), TestKey::new("twins"));
    let twin = |process: &str, memory| RunningApp {
        process: process.into(), name: "Twin".into(), memory, can_close: true, windows: vec![Window::default()], ..Default::default()
    };
    let apps = vec![twin("one", 300 << 20), twin("two", 200 << 20)];
    let services = Services {
        read: Arc::new(move || Reading { vitals: Vitals::read(), cpu: 0.0, card: None, apps: apps.clone() }),
        play: |file, _| { STARTED.lock().unwrap().push(file.into()); Ok(()) },
        ..harmless(&sandbox, &key)
    };
    let boost = services.boost.clone();
    let programs = ["First", "Second"].map(|folder| sandbox.file(&format!(r"{folder}\Twin.exe"), 10, 0));
    programs.iter().for_each(|p| services.shops.add(p).unwrap());
    let click_second = |window: &mut Harness<App>, role, name: &str| {
        window.get_all_by_role_and_label(role, name).nth(1).unwrap().click_accesskit();
        window.step();
        window.step();
    };
    let mut window = open(services);
    window.state_mut().go(Page::Running);
    wait_for(&mut window, "Close Twin");
    assert_eq!(window.query_all_by_role_and_label(Role::Button, "Close Twin").count(), 2);
    window.state_mut().go(Page::Gaming);
    wait_for(&mut window, "Added by you");
    press(&mut window, "Choose apps");
    click_second(&mut window, Role::CheckBox, "Twin");
    assert!(boost.choices().holds("two") && !boost.choices().holds("one"), "the second box belongs to the second program");
    click_second(&mut window, Role::Button, "Play Twin");
    assert_eq!(STARTED.lock().unwrap().as_slice(), [programs[1].to_string_lossy()], "and the second button to the second game");
}

#[test]
fn the_gaming_page_says_what_holds_games_back() {
    static JOBS: Mutex<Vec<Job>> = Mutex::new(Vec::new());
    static ON: Mutex<Vec<Tweak>> = Mutex::new(Vec::new());
    static RESTARTS: Mutex<u32> = Mutex::new(0);
    let (sandbox, key) = (Sandbox::new("checks"), TestKey::new("checks"));
    ON.lock().unwrap().extend([Tweak::Animations, Tweak::GameCapture, Tweak::StickyKeys, Tweak::MouseAcceleration]);
    let mut services = harmless(&sandbox, &key);
    services.switches.read = |t| ON.lock().unwrap().contains(&t);
    services.switches.write = |t, on| {
        let mut all = ON.lock().unwrap();
        all.retain(|x| *x != t);
        all.extend(on.then_some(t));
        Ok(())
    };
    services.graphics = || {
        let changed = !JOBS.lock().unwrap().is_empty();
        let card = |name, device, version, date| Card::from_notes(name, device, version, date).unwrap();
        Graphics {
            cards: vec![card("Fast Card", r"pci\ven_10de", "32.0.15.6094", "1-5-2024"), card("Small Card", r"pci\ven_8086", "31.0.101", "")],
            scheduling: Some(Scheduling { now: false, after_restart: changed }),
            memory_integrity: true,
            on_battery: true,
        }
    };
    services.care = |job| { JOBS.lock().unwrap().push(job); Ok(true) };
    services.lag = || Some(Lag { kind: Kind::Ethernet, router: vec![Some(1); 30], internet: vec![Some(12); 30] });
    services.restart_driver = || { *RESTARTS.lock().unwrap() += 1; Ok(()) };
    services.check = || Checkup {
        hardware: Hardware { screens: vec![Screen { now: 60, best: 144 }], memory: Some(MemorySpeed { now: 2133, rated: 3200 }) },
        ..Default::default()
    };
    static FLUSHED: AtomicBool = AtomicBool::new(false);
    services.flush_dns = || { FLUSHED.store(true, SeqCst); true };
    services.regions = || regions::PLACES.into_iter().zip(20..).collect();
    services.mouse = |stop, progress| {
        progress((990, 0.4));
        while !stop.load(SeqCst) {
            std::thread::sleep(Duration::from_millis(5));
        }
        Err(mouse::Trouble::Stopped)
    };
    let mut window = open(services);
    window.state_mut().go(Page::Gaming);
    wait_for(&mut window, "Game boost");
    click(&mut window, Role::Tab, "Checks and fixes");
    for text in [
        "Driver 560.94 from", "newer ones often make new games run better", "Driver 31.0.101.", "more than one graphics card", "Memory integrity is on",
        "runs on its battery", "Runs at 60 Hz but can do 144 Hz", "Runs at 2,133 MT/s",
    ] {
        wait_for(&mut window, text);
    }

    // The nearest place comes first, and the far ones only when asked for.
    press(&mut window, "Find it");
    wait_for(&mut window, "Frankfurt is nearest");
    assert!(shows(&window, "Pick Europe Central") && !shows(&window, "Sydney"));
    press(&mut window, "Show all 16 places");
    assert!(shows(&window, "Sydney") && !shows(&window, "Show all 16 places"));

    press(&mut window, "Check my mouse");
    wait_for(&mut window, "990 reports per second");
    press(&mut window, "Stop");
    wait_for(&mut window, "Counts how often it tells the PC where it is.");

    press(&mut window, "Forget old addresses");
    wait_for(&mut window, "Done. Try to connect again.");
    assert!(FLUSHED.load(SeqCst) && JOBS.lock().unwrap().is_empty());
    press(&mut window, "Restart sound");
    wait_for(&mut window, "The sound service was restarted.");
    press(&mut window, "Restart Bluetooth");
    wait_for(&mut window, "Bluetooth was restarted.");
    assert_eq!(std::mem::take(&mut *JOBS.lock().unwrap()), [Job::RestartSound, Job::RestartBluetooth]);

    // One button changes only what is better for everyone.
    click(&mut window, Role::Tab, "Settings for games");
    press(&mut window, "Use fastest settings");
    assert!(shows(&window, "Game capture (Xbox Game Bar): off") && !shows(&window, "Mouse acceleration: off") && !shows(&window, "Window animations: off"));
    press(&mut window, "Change them");
    wait_for(&mut window, "Everything that is better for everyone is set.");
    assert!(!is_on(&window, "Sticky Keys shortcut") && is_on(&window, "Mouse acceleration"));
    assert!(ON.lock().unwrap().contains(&Tweak::Animations), "the other page's switches stay as they are");
    press(&mut window, "Put them back");
    wait(&mut window, "the old settings", |w| is_on(w, "Sticky Keys shortcut") && !shows(w, "Put them back"));
    click(&mut window, Role::Switch, "Mouse acceleration");
    wait(&mut window, "the mouse", |_| !ON.lock().unwrap().contains(&Tweak::MouseAcceleration));

    click(&mut window, Role::Switch, "Graphics card scheduling");
    wait_for(&mut window, "Restart the PC to finish the change.");
    assert!(is_on(&window, "Graphics card scheduling") && JOBS.lock().unwrap().as_slice() == [Job::SchedulingOn]);
    click(&mut window, Role::Tab, "Checks and fixes");
    press(&mut window, "Check for lag");
    wait_for(&mut window, "Good for games");
    press(&mut window, "Restart driver");
    assert!(shows(&window, "Restart the graphics driver?") && *RESTARTS.lock().unwrap() == 0);
    press(&mut window, "Cancel");
    assert_eq!(*RESTARTS.lock().unwrap(), 0, "Cancel restarts nothing");
    press(&mut window, "Restart driver");
    press(&mut window, "Restart it");
    assert_eq!(*RESTARTS.lock().unwrap(), 1);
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
    assert!(!is_on(&window, "Window animations") && ON.lock().unwrap().contains(&Tweak::GameMode), "the switches for games are on a page of their own");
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
    let services = Services { read: Arc::new(move || Reading { vitals: Vitals::read(), cpu: 0.0, card: None, apps: look() }), ..harmless(&sandbox, &key) };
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

#[test]
fn the_speed_test_runs_stops_and_explains_itself() {
    let sandbox = Sandbox::new("speed-window");
    let key = TestKey::new("speed-window");
    let server = SpeedServer::start(1.2);
    let mut window = open(Services { speed: server.test(), ..harmless(&sandbox, &key) });
    window.state_mut().go(Page::Network);
    let is_ready = |window: &Harness<App>| window.query_by_role_and_label(Role::Button, "Test my speed").is_some_and(|b| !b.accesskit_node().is_disabled());
    let start = Instant::now();
    while !is_ready(&window) && start.elapsed() < Duration::from_secs(10) {
        window.step();
        std::thread::sleep(Duration::from_millis(10));
    }
    if !is_ready(&window) {
        println!("This PC is offline, so the test can't be started.");
        return;
    }

    press(&mut window, "Test my speed");
    wait_for(&mut window, "Testing your speed");
    wait_for(&mut window, "Step 2 of 3");
    wait_for(&mut window, "Step 3 of 3");
    wait(&mut window, "the result", |w| w.query_by_role_and_label(Role::Button, "Test again").is_some());
    let result = window.query_all_by_role(Role::Label).filter_map(|l| l.accesskit_node().value()).find(|text| text.starts_with("A 100 GB game"));
    assert!(result.is_some(), "it says what the speed is good for");
    press(&mut window, "Done");
    wait(&mut window, "the last result", |w| w.query_by_label_contains("Last time: ").is_some());

    // Nothing of a stopped test turns up later.
    press(&mut window, "Test my speed");
    wait_for(&mut window, "Step 1 of 3");
    press(&mut window, "Stop");
    for _ in 0..200 {
        window.step();
        std::thread::sleep(Duration::from_millis(10));
        assert!(!shows(&window, "Testing your speed") && !shows(&window, "Step "));
    }
    drop(window);

    let mut window = open(harmless(&sandbox, &key));
    window.state_mut().go(Page::Network);
    wait(&mut window, "the connection", is_ready);
    press(&mut window, "Test my speed");
    wait(&mut window, "the reason", |w| w.query_by_label_contains("servers could not be reached").is_some());
    assert!(is_ready(&window), "and it can be tried again");
}

#[test]
fn the_last_game_is_explained() {
    let (sandbox, key) = (Sandbox::new("report"), TestKey::new("report"));
    let program = sandbox.file(r"Games\Hill Racer.exe", 10, 0);
    let services = harmless(&sandbox, &key);
    services.shops.add(&program).unwrap();
    // Played for 90 minutes, with the graphics card at its limit in 9 of 10 looks.
    let notes = "played 9000 Hill Racer\r\nlast 1798000000 5400 88 6442450944 8589934592 1000 900 0 0 0 Hill Racer\r\ncard 950 990 930\r\nprocessor 410 390\r\nmemory 600\r\n";
    std::fs::write(sandbox.path("played.txt"), notes).unwrap();
    let mut window = open(services);
    window.state_mut().go(Page::Gaming);
    for text in ["The graphics card set the pace", "Hill Racer, 1 h 30 min on", "fully busy 90% of the time", "88 °C hot", "96%", "88 °C at most, 6.0 GB used", "40%", "60%"] {
        wait_for(&mut window, text);
    }
    wait_for(&mut window, "Added by you, 2 h 30 min with the boost");
    assert_eq!(std::fs::read_to_string(sandbox.path("played.txt")).unwrap(), notes, "looking changes nothing");
}
