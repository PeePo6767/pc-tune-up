//! Draws the README pictures with made-up data, so nobody's real files or apps end up in them.
//! Run with: ./build.ps1 -Screenshots

mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::{Sandbox, TestKey, install, no_power};
use egui_kittest::Harness;
use pc_tune_up::advisor::Page;
use pc_tune_up::apps::Places;
use pc_tune_up::boost::Boost;
use pc_tune_up::care::DriveCare;
use pc_tune_up::cleaner::{self, CleanResult, CleanTarget};
use pc_tune_up::games::Shops;
use pc_tune_up::graphics::{Card, Graphics, Scheduling};
use pc_tune_up::hardware::{Hardware, MemorySpeed, Screen};
use pc_tune_up::proxy::ProxyStore;
use pc_tune_up::services::{Checkup, Reading, Services};
use pc_tune_up::settings::{Switches, Tweak};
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
    Boost::open(&sandbox.path("Notes"), no_power()).turn(true).unwrap();
    let pages = [
        (Page::Overview, "overview"), (Page::Cleanup, "cleanup"), (Page::Running, "running"), (Page::Gaming, "gaming"),
        (Page::Uninstall, "uninstall"), (Page::Themes, "themes"), (Page::Settings, "settings"),
    ];
    // To look at every page in every theme, without touching the README pictures.
    let everything = std::env::var_os("EVERY_PICTURE_TO").map(PathBuf::from);
    for (look, dark, kind, wanted) in [
        ("Dust", true, "dark", 0..5), ("Dust", false, "light", 0..5), ("Night", true, "night", 5..6),
        ("Ember", true, "ember", 0..0), ("Deep sea", true, "sea", 0..0), ("Frost", false, "frost", 0..0), ("Blossom", false, "blossom", 0..0),
    ] {
        let wanted = if everything.is_some() { &pages[..] } else { &pages[wanted] };
        if wanted.is_empty() {
            continue;
        }
        std::fs::write(sandbox.path("look.txt"), look).unwrap();
        let mut window = Harness::builder()
            .with_size([1100.0, 800.0])
            .with_pixels_per_point(1.5)
            .with_theme(if dark { egui::Theme::Dark } else { egui::Theme::Light })
            .wgpu()
            .build_eframe(|cc| App::new(&cc.egui_ctx, Some(dark), demo(&sandbox, &key)).unwrap());
        for step in 0..60 {
            window.state_mut().show_reading(reading(step));
        }
        for &(page, name) in wanted {
            window.state_mut().go(page);
            let start = Instant::now();
            while start.elapsed() < Duration::from_millis(600) || window.state().is_settling() {
                window.step();
                std::thread::sleep(Duration::from_millis(10));
                assert!(start.elapsed() < Duration::from_secs(20), "{name} never settled");
            }
            let file = everything.as_ref().unwrap_or(&docs).join(format!("{name}-{kind}.png"));
            window.render().unwrap().save(&file).unwrap();
            println!("Drew {}", file.display());
        }
    }
}

fn demo(sandbox: &Sandbox, key: &TestKey) -> Services {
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
        boost: Boost::open(&sandbox.path("Notes"), no_power()),
        look: sandbox.path("look.txt"),
        graphics: || Graphics {
            cards: Card::from_notes("Graphics card", r"pci\ven_10de", "32.0.16.1714", "12-9-2026").into_iter().collect(),
            scheduling: Some(Scheduling { now: true, after_restart: true }),
            ..Default::default()
        },
        ..Services::real()
    }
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
        ids: (1..=count).map(|pid| ProcessId { pid, created: 0 }).collect(),
    }
}
