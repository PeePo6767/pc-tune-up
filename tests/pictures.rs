//! Draws the README pictures with made-up data, so nobody's real files or apps end up in them.
//! Run with: ./build.ps1 -Screenshots

mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

use common::{Sandbox, TestKey, install, no_controls};
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use pc_tune_up::advisor::Page;
use pc_tune_up::apps::Places;
use pc_tune_up::boost::Boost;
use pc_tune_up::care::DriveCare;
use pc_tune_up::cleaner::{self, CleanResult, CleanTarget};
use pc_tune_up::games::Shops;
use pc_tune_up::graphics::{Card, Graphics, Scheduling};
use pc_tune_up::hardware::{Hardware, MemorySpeed, Screen};
use pc_tune_up::mouse;
use pc_tune_up::proxy::ProxyStore;
use pc_tune_up::regions;
use pc_tune_up::services::{Checkup, Reading, Services};
use pc_tune_up::settings::{Switches, Tweak};
use pc_tune_up::speedtest::{Progress, Speed, Step, Trouble};
use pc_tune_up::startup::StartupManager;
use pc_tune_up::system::{ProcessId, RunningApp, Vitals};
use pc_tune_up::ui::App;
use pc_tune_up::win;
use windows::Win32::UI::Shell::FOLDERID_System;

const MB: u64 = 1 << 20;
const GB: u64 = 1 << 30;

#[test]
#[ignore = "redraws the pictures in docs"]
fn draw() {
    let docs = Path::new(env!("CARGO_MANIFEST_DIR")).join("docs");
    let (sandbox, key) = (Sandbox::new("pictures"), TestKey::new("pictures"));
    for exe in ["notepad", "charmap", "mspaint", "calc", "write", "osk", "magnify", "msinfo32", "cleanmgr", "dfrgui", "mstsc"] {
        key.add_startup(exe, &format!("{exe}.exe"));
    }
    // Name, maker, version, date, megabytes and the Windows program that lends its icon.
    for (name, maker, version, date, megabytes, icon) in [
        ("Mountain Racer", "Pine Games", "1.8.2", "20261103", 64_300, "mstsc"),
        ("Photo Editor", "Lightbox", "26.1", "20260914", 4_120, "msinfo32"),
        ("Video Call", "Hello Apps", "5.17", "20261201", 612, "osk"),
        ("Web Browser", "Open Web", "143.0", "20261218", 538, "magnify"),
        ("Music Player", "Tune Works", "1.2.77", "20260806", 402, "charmap"),
        ("Notes", "Paperless", "3.4.1", "20260522", 255, "calc"),
        ("Zip Tool", "Small Tools", "24.08", "20250130", 6, "cleanmgr"),
        ("Graphics Driver", "Chip Maker", "617.14", "20261209", 1_180, "dfrgui"),
    ] {
        install(&sandbox, &key, name, maker, None);
        let entry = key.create(&format!(r"Microsoft\Windows\CurrentVersion\Uninstall\{name}"));
        for (field, value) in [("DisplayVersion", version), ("InstallDate", date), ("DisplayIcon", &format!(r"%windir%\System32\{icon}.exe,0"))] {
            entry.set_value(field, &value).unwrap();
        }
        entry.set_value("EstimatedSize", &(megabytes as u32 * 1024)).unwrap();
    }
    // Games from two stores, and one without any.
    key.create(r"Valve\Steam").set_value("SteamPath", &sandbox.path("Steam").to_str().unwrap()).unwrap();
    for (id, name, folder, megabytes, days_ago, icon) in [(101, "Mountain Racer", "Racer", 64_300, 1, "mstsc"), (102, "Deep Sea Diver", "Diver", 21_400, 6, "osk")] {
        let played = std::time::SystemTime::UNIX_EPOCH.elapsed().unwrap().as_secs() - days_ago * 86_400;
        let text = format!("\"appid\" \"{id}\"\n\"name\" \"{name}\"\n\"installdir\" \"{folder}\"\n\"LastPlayed\" \"{played}\"\n\"SizeOnDisk\" \"{}\"\n", megabytes * MB);
        sandbox.file(&format!(r"Steam\steamapps\common\{folder}\game.exe"), 10, 0);
        std::fs::write(sandbox.path(&format!(r"Steam\steamapps\appmanifest_{id}.acf")), text).unwrap();
        let icon = win::known_folder(&FOLDERID_System).unwrap().join(format!("{icon}.exe"));
        key.create(&format!(r"Microsoft\Windows\CurrentVersion\Uninstall\Steam App {id}")).set_value("DisplayIcon", &icon.to_str().unwrap()).unwrap();
    }
    let tower = sandbox.file(r"Games\Tower Builder.exe", 10, 0);
    Shops::at(&key.0, &sandbox.path("")).add(&tower).unwrap();
    Boost::open(&sandbox.path("Notes"), no_controls()).turn(true).unwrap();
    let pages = [
        (Page::Overview, "overview"), (Page::Cleanup, "cleanup"), (Page::Running, "running"), (Page::Gaming, "gaming"),
        (Page::Uninstall, "uninstall"), (Page::Gaming, "gaming-checks"), (Page::Themes, "themes"), (Page::Settings, "settings"),
        (Page::Gaming, "gaming-settings"), (Page::Large, "large"), (Page::Care, "care"), (Page::Startup, "startup"), (Page::Network, "network"),
    ];
    // To look at every page in every theme, without touching the README pictures. Not for sharing: some pages show this PC.
    let everything = std::env::var_os("EVERY_PICTURE_TO").map(PathBuf::from);
    let looks = [
        ("Dust", true, "dark", 0..6), ("Dust", false, "light", 0..6), ("Night", true, "night", 6..7),
        ("Ember", true, "ember", 0..0), ("Deep sea", true, "sea", 0..0), ("Frost", false, "frost", 0..0), ("Blossom", false, "blossom", 0..0),
    ];
    std::thread::scope(|s| {
        for (look, dark, kind, wanted) in looks {
            let wanted = if everything.is_some() { &pages[..] } else { &pages[wanted] };
            let (sandbox, key, folder) = (&sandbox, &key, everything.as_ref().unwrap_or(&docs));
            if !wanted.is_empty() {
                s.spawn(move || draw_pages(look, dark, wanted, demo(sandbox, key, kind), &|name| folder.join(format!("{name}-{kind}.png"))));
            }
            if everything.is_none() && wanted.len() == 6 {
                // Halfway through the download, which shows no address of this PC.
                let services = Services { speed: Arc::new(made_up_speed), ..demo(sandbox, key, &format!("{kind}-speed")) };
                s.spawn(move || draw_speed_test(look, dark, services, &[("network", 4.4)], &|name| folder.join(format!("{name}-{kind}.png"))));
            }
        }
    });
}

/// The size of the window, which can be changed to look at small ones.
fn size() -> [f32; 2] {
    let wanted = std::env::var("PICTURE_SIZE").ok();
    let wanted = wanted.as_deref().and_then(|s| s.split_once('x')).and_then(|(w, h)| Some([w.parse().ok()?, h.parse().ok()?]));
    wanted.unwrap_or([1100.0, 800.0])
}

fn draw_pages(look: &str, dark: bool, pages: &[(Page, &str)], services: Services, file: &dyn Fn(&str) -> PathBuf) {
    std::fs::write(&services.look, look).unwrap();
    let mut window = Harness::builder()
        .with_size(size())
        .with_pixels_per_point(1.5)
        .with_theme(if dark { egui::Theme::Dark } else { egui::Theme::Light })
        .wgpu()
        .build_eframe(|cc| App::new(&cc.egui_ctx, Some(dark), services).unwrap());
    for step in 0..60 {
        window.state_mut().show_reading(reading(step));
    }
    for &(page, name) in pages {
        // With PICTURES_OF=gaming, only those that start like this.
        if std::env::var("PICTURES_OF").is_ok_and(|start| !name.starts_with(&start)) {
            continue;
        }
        if std::env::var_os("PICTURE_SIZE").is_none() {
            // High enough for the report about the last game.
            window.set_size(egui::vec2(1100.0, if name == "gaming" { 930.0 } else { 800.0 }));
        }
        window.state_mut().go(page);
        let part = match name {
            "gaming-settings" => Some("Settings for games"),
            "gaming-checks" => Some("Checks and fixes"),
            _ => None,
        };
        if let Some(part) = part {
            window.step();
            window.get_by_role_and_label(Role::Tab, part).click_accesskit();
            window.step();
            window.step();
        }
        if name == "gaming-checks" {
            window.get_by_role_and_label(Role::Button, "Find it").click_accesskit();
            window.step();
            window.get_by_role_and_label(Role::Button, "Check my mouse").click_accesskit();
        }
        window.event(egui::Event::PointerGone); // keeps the animal awake
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(1800) || window.state().is_settling() && start.elapsed() < Duration::from_secs(8) {
            window.step();
            std::thread::sleep(Duration::from_millis(10));
        }
        window.render().unwrap().save(file(name)).unwrap();
        println!("Drew {name}");
    }
}

/// The speed test in motion, to look at.
#[test]
#[ignore]
fn draw_the_speed_test() {
    let Some(folder) = std::env::var_os("EVERY_PICTURE_TO").map(PathBuf::from) else { return };
    const SHOTS: [(&str, f32); 7] = [("speed1", 0.7), ("speed2", 2.8), ("speed3", 2.4), ("speed4", 2.8), ("speed5", 1.3), ("speed6", 0.5), ("speed7", 2.5)];
    let sandbox = Sandbox::new("speed-pictures");
    let key = TestKey::new("speed-pictures");
    std::thread::scope(|s| {
        for (look, dark, kind) in [("Dust", true, "dark"), ("Night", true, "night"), ("Deep sea", true, "sea"), ("Frost", false, "frost")] {
            let services = Services { speed: Arc::new(made_up_speed), ..demo(&sandbox, &key, kind) };
            let folder = &folder;
            s.spawn(move || draw_speed_test(look, dark, services, &SHOTS, &|name| folder.join(format!("{name}-{kind}.png"))));
        }
    });
}

/// Moves no data at all.
fn made_up_speed(stop: &AtomicBool, progress: &(dyn Fn(Progress) + Sync)) -> Result<Speed, Trouble> {
    for (step, steps, value) in [(Step::Ping, 12, 14.0), (Step::Down, 45, 412e6), (Step::Up, 45, 86e6)] {
        for i in 1..=steps {
            if stop.load(Relaxed) {
                return Err(Trouble::Stopped);
            }
            std::thread::sleep(Duration::from_millis(90));
            let i = i as f64;
            let start = if step == Step::Ping { 1.0 } else { (i / 14.0).min(1.0).powf(0.7) };
            let sway = 1.0 + 0.05 * (i * 0.9).sin() + 0.04 * (i * 0.37).cos();
            progress(Progress { step, value: Some(value * start * sway), share: (i / steps as f64) as f32 });
        }
        progress(Progress { step, value: Some(value), share: 1.0 });
    }
    Ok(Speed { down: 412e6, up: 86e6, ping: Some(14), ping_down: Some(29), ping_up: Some(24), bytes: 436_000_000 })
}

fn draw_speed_test(look: &str, dark: bool, services: Services, shots: &[(&str, f32)], file: &dyn Fn(&str) -> PathBuf) {
    std::fs::write(&services.look, look).unwrap();
    let mut window = Harness::builder()
        .with_size(size())
        .with_pixels_per_point(1.5)
        .with_theme(if dark { egui::Theme::Dark } else { egui::Theme::Light })
        .wgpu()
        .build_eframe(|cc| App::new(&cc.egui_ctx, Some(dark), services).unwrap());
    window.state_mut().go(Page::Network);
    let run = |window: &mut Harness<App>, seconds: f32| {
        let start = Instant::now();
        while start.elapsed().as_secs_f32() < seconds {
            window.step();
            std::thread::sleep(Duration::from_millis(8));
        }
    };
    run(&mut window, 1.5);
    window.get_by_role_and_label(Role::Button, "Test my speed").click();
    for &(name, seconds) in shots {
        run(&mut window, seconds);
        window.render().unwrap().save(file(name)).unwrap();
    }
}

fn demo(sandbox: &Sandbox, key: &TestKey, kind: &str) -> Services {
    let target = |id: &str, name: &str, detail: &str, on_by_default| CleanTarget {
        id: id.into(), name: name.into(), detail: detail.into(), on_by_default, ..Default::default()
    };
    let mut clean_targets = cleaner::build_targets();
    clean_targets.retain(|t| ["temp", "reports", "bin"].contains(&t.id.as_str()));
    clean_targets.extend([
        target("web", "Browser cache", "Saved copies of web pages. Passwords, history and sign-ins are not touched.", true),
        target("dev", "Developer caches", "Kept by npm, pip, Yarn, NuGet, Go and Cargo, and downloaded or built again when a project needs them.", false),
        target("shaders", "Graphics shader cache", "Can grow very large. Games rebuild it, so they may stutter the first time you play again.", false),
    ]);
    Services {
        startup: StartupManager::at(&key.0),
        proxies: ProxyStore::open(&sandbox.path("none.txt")),
        read: Arc::new(|| reading(60)),
        clean_targets,
        scan: |target| {
            let bytes = match target.id.as_str() {
                "shaders" => 38 * GB,
                "temp" => 5 * GB + 300 * MB,
                "web" => 2 * GB + 100 * MB,
                "dev" => 940 * MB,
                "bin" => 610 * MB,
                _ => 85 * MB,
            };
            CleanResult { bytes, files: 100, ..Default::default() }
        },
        switches: Switches { read: |t| t != Tweak::WindowedGames, write: |_, _| Ok(()), before: sandbox.path("before.txt") },
        check: || Checkup {
            drive: DriveCare {
                drive: "C:".into(),
                solid_state: Some(true),
                can_hibernate: true,
                hibernation: 6 * GB + 400 * MB,
                ..Default::default()
            },
            hardware: Hardware { screens: vec![Screen { now: 60, best: 144 }], memory: Some(MemorySpeed { now: 3200, rated: 3200 }) },
            saving_power: false,
        },
        care: |_| Ok(false),
        places: Places::at(&key.0, &sandbox.path("")),
        shops: Shops::at(&key.0, &sandbox.path("")),
        boost: Boost::open(&sandbox.path("Notes"), no_controls()),
        look: sandbox.path(&format!("look-{kind}.txt")),
        diary: diary(sandbox, kind),
        regions: || {
            let ms = [14, 21, 24, 38, 43, 96, 104, 158, 201, 117, 163, 129, 176, 243, 251, 282];
            let mut all: Vec<_> = regions::PLACES.into_iter().zip(ms).collect();
            all.sort_by_key(|(_, ms)| *ms);
            all
        },
        mouse: made_up_mouse,
        graphics: || Graphics {
            cards: Card::from_notes("Graphics card", r"pci\ven_10de", "32.0.16.1714", "12-9-2026").into_iter().collect(),
            scheduling: Some(Scheduling { now: true, after_restart: true }),
            ..Default::default()
        },
        ..Services::real()
    }
}

/// The notes about an evening with a made-up game.
fn diary(sandbox: &Sandbox, kind: &str) -> PathBuf {
    let file = sandbox.path(&format!("played-{kind}.txt"));
    let started = std::time::SystemTime::UNIX_EPOCH.elapsed().unwrap().as_secs() - 86_400;
    let course = |name: &str, middle: f64, sway: f64| {
        let part = |i: i32| {
            let i = f64::from(i);
            let loading = if [0.0, 1.0, 23.0, 41.0].contains(&i) { 0.45 } else { 0.0 };
            ((middle + sway * ((i / 3.0).sin() + (i * 1.7).sin() / 2.0) - loading).clamp(0.08, 0.99) * 1000.0).round().to_string()
        };
        format!("{name} {}\r\n", (0..60).map(part).collect::<Vec<_>>().join(" "))
    };
    let text = format!(
        "played 45240 Mountain Racer\r\nplayed 12300 Deep Sea Diver\r\nplayed 2400 Tower Builder\r\nlast {started} 6240 71 {} {} 1200 1050 40 0 0 Mountain Racer\r\n{}{}{}",
        6 * GB + 700 * MB, 8 * GB, course("card", 0.95, 0.03), course("processor", 0.44, 0.09), course("memory", 0.68, 0.03));
    std::fs::write(&file, text).unwrap();
    file
}

fn made_up_mouse(stop: &AtomicBool, progress: &dyn Fn(mouse::Progress)) -> Result<u32, mouse::Trouble> {
    for i in 0..30 {
        if stop.load(Relaxed) {
            return Err(mouse::Trouble::Stopped);
        }
        progress((970 + i * 37 % 60, i as f32 / 30.0));
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(1000)
}

fn reading(step: u32) -> Reading {
    let step = f64::from(step + 1);
    let wave = (step / 5.0).sin() + (step / 2.3).sin() / 2.0;
    Reading {
        vitals: Vitals {
            memory_total: 16 * GB,
            memory_free: ((4.6 - 0.5 * wave) * GB as f64) as u64,
            disk_total: 476 * GB,
            disk_free: 58 * GB,
            disk_name: "C:".into(),
            uptime: Duration::from_secs(30 * 3600),
        },
        cpu: (0.19 + 0.09 * wave).max(0.04),
        card: None,
        apps: vec![
            app("msedge", "Web browser", "magnify.exe", 2300, 0.021, 24),
            app("photos", "Photo editor", "charmap.exe", 890, 0.048, 1),
            app("explorer", "Windows Explorer", "", 412, 0.004, 1),
            app("svchost", "Windows services", "", 388, 0.003, 71),
            app("MsMpEng", "Microsoft Defender Antivirus", "", 341, 0.012, 1),
            app("notepad", "Notepad", "notepad.exe", 164, 0.0, 3),
            app("dwm", "Windows desktop display", "", 142, 0.009, 1),
            app("mstsc", "Remote Desktop", "mstsc.exe", 118, 0.001, 1),
            app("osk", "On-Screen Keyboard", "osk.exe", 46, 0.0, 1),
            app("calc", "Calculator", "calc.exe", 38, 0.0, 1),
        ],
    }
}

fn app(process: &str, name: &str, icon: &str, megabytes: u64, cpu: f64, count: u32) -> RunningApp {
    let path: Option<PathBuf> = (!icon.is_empty()).then(|| win::known_folder(&FOLDERID_System).unwrap().join(icon));
    RunningApp {
        process: process.into(),
        name: name.into(),
        can_close: path.is_some(),
        slowed: process == "notepad",
        path,
        memory: megabytes * MB,
        windows: Vec::new(),
        cpu,
        busiest: 0.0,
        ids: (1..=count).map(|pid| ProcessId { pid, created: 0 }).collect(),
    }
}
