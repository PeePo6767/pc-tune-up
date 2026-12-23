//! Drives the real window without showing it: finds controls by the names screen readers use, and clicks them.

mod common;

use std::time::{Duration, Instant};

use common::{Mode, Sandbox, StandIn, TestKey, dead_address};
use egui::{Key, accesskit::Role};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use pc_tune_up::advisor::Page;
use pc_tune_up::cleaner::{CleanPath, CleanTarget};
use pc_tune_up::proxy::{ProxyState, ProxyStore, WindowsProxy};
use pc_tune_up::services::Services;
use pc_tune_up::startup::StartupManager;
use pc_tune_up::ui::App;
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
        ("Startup apps", "No apps start with Windows"),
        ("Running apps", "Biggest memory users first."),
        ("Network", "DNS server"),
        ("Speed settings", "Power plan"),
        ("Large files", "The 100 biggest files over 250 MB."),
        ("Overview", "Processor in use"),
    ] {
        click(&mut window, Role::Tab, name);
        assert!(shows(&window, sign), "{name} should show '{sign}'");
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
