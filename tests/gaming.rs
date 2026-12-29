//! Checks for the Gaming page, on made-up games and on programs that the checks start themselves.

mod common;

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::time::{Duration, Instant};

use common::{BELOW_NORMAL, Dummy, Sandbox, TestKey};
use pc_tune_up::boost::{self, Boost, Controls};
use pc_tune_up::games::{self, Game, Shops};
use pc_tune_up::graphics::{Card, Graphics, Maker};
use pc_tune_up::monitor::CardMeter;
use pc_tune_up::mouse;
use pc_tune_up::network::{Kind, Lag};
use pc_tune_up::nvidia::{self, Scope, Setting};
use pc_tune_up::power::{self, Power, PowerState};
use pc_tune_up::regions;
use pc_tune_up::system::{self, ProcessMonitor, RunningApp, Window};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_POPUP, WS_VISIBLE};
use windows::core::{GUID, w};

fn write(sandbox: &Sandbox, name: &str, text: impl AsRef<[u8]>) {
    let path = sandbox.path(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

/// A program with a window, as the process list would show it.
fn running(path: &Path, window: &str) -> RunningApp {
    RunningApp {
        process: path.file_stem().unwrap().to_string_lossy().into(),
        path: Some(path.into()),
        windows: vec![Window { title: window.into(), program: Some(path.into()) }],
        can_close: true,
        ..Default::default()
    }
}

/// One file in which Steam says what its apps are, laid out as Steam does.
fn steam_notes(apps: &[(u32, &str)]) -> Vec<u8> {
    let words = b"appinfo\0appid\0common\0name\0type\0";
    let (mut index, mut notes) = (Vec::new(), Vec::new());
    for (id, kind) in apps {
        let note = [&[0][..], &0u32.to_le_bytes(), &[1], &3u32.to_le_bytes(), b"Some name\0", &[1], &4u32.to_le_bytes(), kind.as_bytes(), &[0, 8, 8]].concat();
        let mut entry = [id.to_le_bytes(), (notes.len() as u32).to_le_bytes(), (note.len() as u32).to_le_bytes()].concat();
        entry.resize(80, 0);
        index.extend(entry);
        notes.extend(note);
    }
    let head = [0x0756_442A, 1, 0, 256, apps.len() as u32, index.len() as u32, 5, words.len() as u32, notes.len() as u32, 0, 0];
    let mut file: Vec<u8> = head.iter().flat_map(|n: &u32| n.to_le_bytes()).collect();
    file.extend(index);
    file.extend(words);
    file.extend(notes);
    file
}

#[test]
fn games_of_every_store_are_found() {
    let (sandbox, key) = (Sandbox::new("shops"), TestKey::new("shops"));
    let real = |name: &str| sandbox.path(name).to_string_lossy().into_owned();
    // Steam, with a second library, a tool, a demo and a game whose folder is gone.
    key.create(r"Valve\Steam").set_value("SteamPath", &real("Steam").replace('\\', "/")).unwrap();
    let libraries = format!("\"libraryfolders\"\n{{\n\t\"0\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n}}\n", real("Library").replace('\\', "\\\\"));
    write(&sandbox, r"Steam\steamapps\libraryfolders.vdf", libraries);
    let steam = |library: &str, id: u32, name: &str, folder: &str, played: u64| {
        let text = format!("\"AppState\"\n{{\n\t\"appid\"\t\t\"{id}\"\n\t\"name\"\t\t\"{name}\"\n\t\"installdir\"\t\t\"{folder}\"\n\t\"LastPlayed\"\t\t\"{played}\"\n\t\"SizeOnDisk\"\t\t\"3000000000\"\n}}\n");
        write(&sandbox, &format!(r"{library}\steamapps\appmanifest_{id}.acf"), text);
    };
    steam("Steam", 101, "Hill Racer", "Hill", 1_700_000_000);
    steam("Library", 102, "Deep \\\"Sea\\\"", "Sea", 1_800_000_000);
    steam("Library", 103, "Moving Wallpapers", "Walls", 1_900_000_000);
    steam("Library", 104, "Gone Game", "Gone", 1_900_000_000);
    steam("Library", 105, "Space Demo", "Space", 0);
    steam("Library", 431_960, "Nothing known", "Unknown", 0);
    write(&sandbox, r"Steam\appcache\appinfo\appinfo_00.vdf", steam_notes(&[(101, "Game"), (103, "Application")]));
    write(&sandbox, r"Steam\appcache\appinfo\appinfo_01.vdf", steam_notes(&[(102, "game"), (105, "Demo"), (999, "Tool")]));
    let icon = sandbox.file(r"Steam\hill.ico", 10, 0);
    key.create(r"Microsoft\Windows\CurrentVersion\Uninstall\Steam App 101").set_value("DisplayIcon", &icon.to_str().unwrap()).unwrap();
    for file in [r"Steam\steamapps\common\Hill\hill.exe", r"Library\steamapps\common\Sea\sea.exe", r"Library\steamapps\common\Walls\w.exe", r"Library\steamapps\common\Space\s.exe", r"Library\steamapps\common\Unknown\u.exe"] {
        sandbox.file(file, 10, 0);
    }
    // Epic Games, with an extra for a game.
    let epic = |app: &str, main: &str, name: &str| format!(
        "{{\n\"DisplayName\": \"{name}\",\n\"InstallLocation\": \"{}\",\n\"LaunchExecutable\": \"Bin/Farm.exe\",\n\"InstallSize\": 5000,\n\"CatalogNamespace\": \"ns\",\n\"CatalogItemId\": \"item\",\n\"AppCategories\": [\"public\", \"games\"],\n\"AppName\": \"{app}\",\n\"MainGameAppName\": \"{main}\"\n}}",
        real("Farm").replace('\\', "\\\\"));
    write(&sandbox, r"Shared\Epic\EpicGamesLauncher\Data\Manifests\A.item", epic("Farm", "Farm", "Farm Life"));
    write(&sandbox, r"Shared\Epic\EpicGamesLauncher\Data\Manifests\B.item", epic("FarmHats", "Farm", "Farm Hats"));
    sandbox.file(r"Farm\Bin\Farm.exe", 10, 0);
    // GOG and Ubisoft write to the registry.
    let gog = key.create(r"GOG.com\Games\77");
    let program = sandbox.file(r"Old\old.exe", 10, 0);
    for (name, value) in [("gameName", "Old Classic"), ("path", &real("Old")), ("exe", program.to_str().unwrap())] {
        gog.set_value(name, &value).unwrap();
    }
    key.create(r"GOG.com\Games\78").set_value("dependsOn", &"77").unwrap();
    sandbox.file(r"Ubi\Island\island.exe", 10, 0);
    key.create(r"Ubisoft\Launcher\Installs\55").set_value("InstallDir", &format!("{}/", real(r"Ubi\Island").replace('\\', "/"))).unwrap();
    // Riot Games, with a product that is not installed.
    write(&sandbox, r"Shared\Riot Games\Metadata\valorant.live\valorant.live.product_settings.yaml", format!("product_install_full_path: \"{}\"\nproduct_install_root: \"x\"\n", real(r"Riot\VALORANT\live").replace('\\', "/")));
    write(&sandbox, r"Shared\Riot Games\Metadata\league_of_legends.live\league_of_legends.live.product_settings.yaml", "product_install_root: \"C:/Riot Games\"\n");
    let launcher = sandbox.file(r"Riot\RiotClientServices.exe", 10, 0);
    write(&sandbox, r"Shared\Riot Games\RiotClientInstalls.json", format!("{{ \"rc_default\": \"{}\" }}", launcher.to_str().unwrap().replace('\\', "/")));
    sandbox.file(r"Riot\VALORANT\live\v.exe", 10, 0);
    // Xbox, with Minecraft's launcher, which is no game.
    let config = |name: &str, shown: &str| format!("<?xml version=\"1.0\"?>\n<Game configVersion=\"1\">\n<Identity Name=\"{name}\"\n  Publisher=\"CN=Microsoft Corporation, O=Microsoft Corporation, L=Redmond, S=Washington, C=US\" Version=\"1.0.0.0\" />\n<ExecutableList><Executable Name=\"cars.exe\" Id=\"Cars\" /></ExecutableList>\n<ShellVisuals DefaultDisplayName=\"{shown}\" />\n</Game>");
    write(&sandbox, r"XboxGames\Cars\Content\MicrosoftGame.Config", config("Demo.Cars", "Cars &amp; Tracks"));
    write(&sandbox, r"XboxGames\Minecraft Launcher\Content\MicrosoftGame.Config", config("Microsoft.4297127D64EC6", "Minecraft Launcher"));
    // Games with launchers of their own, and one the user added.
    sandbox.file(r"Local\Fishstrap\Versions\version-1\RobloxPlayerBeta.exe", 10, 0);
    fs::create_dir_all(sandbox.path(r"Settings\.minecraft")).unwrap();

    let shops = Shops::at(&key.0, &sandbox.path(""));
    let own = sandbox.file(r"Mine\MyGame.exe", 10, 0);
    shops.add(&own).unwrap();
    shops.add(&own).unwrap();
    let all = shops.games();
    let names: Vec<&str> = all.iter().map(|g| g.name.as_str()).collect();
    assert_eq!(names, [
        "Deep \"Sea\"", "Hill Racer", "Cars & Tracks", "Farm Life", "Island", "Minecraft", "MyGame", "Old Classic", "Roblox", "Space Demo", "VALORANT",
    ], "the one played last comes first, and tools, extras and what is gone are left out");
    let start = |name: &str| all.iter().find(|g| g.name == name).unwrap().start.clone();
    let link = |text: &str| Some((text.to_owned(), String::new()));
    assert_eq!(start("Hill Racer"), link("steam://rungameid/101"));
    assert_eq!(start("Farm Life"), link("com.epicgames.launcher://apps/ns%3Aitem%3AFarm?action=launch&silent=true"));
    assert_eq!(start("Island"), link("uplay://launch/55/0"));
    assert_eq!(start("Cars & Tracks"), link(r"shell:AppsFolder\Demo.Cars_8wekyb3d8bbwe!Cars"), "Windows makes the last part from the publisher");
    assert_eq!(start("Old Classic").unwrap().0, program.to_str().unwrap());
    assert_eq!(start("VALORANT").unwrap(), (launcher.to_string_lossy().into(), "--launch-product=valorant --launch-patchline=live".into()));
    assert!(start("Minecraft").is_none() && start("Roblox").is_none(), "these start from their own launchers");
    let hill = all.iter().find(|g| g.name == "Hill Racer").unwrap();
    assert!(hill.icon.as_deref() == Some(&*icon) && hill.size == Some(3_000_000_000) && hill.shop == Some("Steam"));

    shops.forget(&own).unwrap();
    assert!(!shops.games().iter().any(|g| g.name == "MyGame"));
    let real_games = Shops::real().games();
    assert!(real_games.iter().all(|g| !g.name.is_empty()), "the real stores can be read too");
}

#[test]
fn a_damaged_steam_file_does_no_harm() {
    let sandbox = Sandbox::new("damaged");
    let whole = steam_notes(&[(1, "Game"), (2, "Tool")]);
    let wanted = HashSet::from([1, 2]);
    write(&sandbox, r"whole\a.vdf", &whole);
    assert_eq!(games::steam_kinds(&sandbox.path("whole"), &wanted), HashMap::from([(1, "Game".into()), (2, "Tool".into())]));
    for end in (0..whole.len()).step_by(7) {
        write(&sandbox, r"cut\a.vdf", &whole[..end]);
        games::steam_kinds(&sandbox.path("cut"), &wanted); // must not crash
        let mut wrong = whole.clone();
        wrong[end] = 0xFF;
        write(&sandbox, r"cut\a.vdf", &wrong);
        games::steam_kinds(&sandbox.path("cut"), &wanted);
    }
}

#[test]
fn a_game_is_recognized_while_it_runs() {
    let (sandbox, key) = (Sandbox::new("signs"), TestKey::new("signs"));
    let shops = Shops::at(&key.0, &sandbox.path(""));
    fs::create_dir_all(sandbox.path(r"Settings\.minecraft")).unwrap();
    sandbox.file(r"Local\Roblox\Versions\version-1\RobloxPlayerBeta.exe", 10, 0);
    key.create(r"Ubisoft\Launcher\Installs\1").set_value("InstallDir", &sandbox.path(r"Games\Hill").to_str().unwrap()).unwrap();
    sandbox.file(r"Games\Hill\hill.exe", 10, 0);
    let own = sandbox.file(r"Mine\Tower.exe", 10, 0);
    shops.add(&own).unwrap();
    let all = shops.games();
    let which = |app: RunningApp| all.iter().find(|g| g.runs_as(&app)).map(|g| g.name.clone());
    let at = |name: &str, window: &str| running(&sandbox.path(name), window);

    assert_eq!(which(at(r"games\HILL\bin\win64\hill.exe", "Hill")).as_deref(), Some("Hill"), "anything in its folder counts");
    assert_eq!(which(at(r"Games\Hill Editor\hill.exe", "Hill")), None, "a folder that only starts the same does not");
    assert_eq!(which(RunningApp { windows: Vec::new(), ..at(r"Games\Hill\hill.exe", "") }), None, "nor does a helper without a window");
    assert_eq!(which(at(r"Mine\tower.exe", "Tower")).as_deref(), Some("Tower"));
    assert_eq!(which(at(r"Mine\Tower\Binaries\Win64\Tower-Win64-Shipping.exe", "Tower")).as_deref(), Some("Tower"), "a starter runs the real game from below");
    assert_eq!(which(at(r"Mine\Other.exe", "Other")), None, "its neighbors are something else");
    let mut two = at(r"Work\Tower.exe", "Another program with this name");
    two.windows.extend(at(r"Mine\Tower.exe", "Tower").windows);
    assert_eq!(which(two).as_deref(), Some("Tower"), "a program with the same name does not hide the game");
    assert_eq!(which(at(r"Anywhere\version-9\RobloxPlayerBeta.exe", "Roblox")).as_deref(), Some("Roblox"));
    assert_eq!(which(at(r"Anywhere\RobloxStudioBeta.exe", "Roblox Studio")), None);
    assert_eq!(which(at(r"Java\bin\javaw.exe", "Minecraft* 1.21.4")).as_deref(), Some("Minecraft"));
    assert_eq!(which(at(r"Java\bin\javaw.exe", "Some Java tool")), None);
}

/// Two checks open a window of their own, and each looks for the windows of this program. So they take turns.
static WINDOW: Mutex<()> = Mutex::new(());

#[test]
fn the_process_list_knows_which_apps_have_a_window() {
    let _turn = WINDOW.lock();
    let look = || {
        let list = ProcessMonitor::default().read();
        list.into_iter().find(|a| a.ids.iter().any(|id| id.pid == std::process::id())).unwrap().windows.first().map(|w| w.title.clone())
    };
    let before = look();
    // Far outside the screen, and without taking the keyboard.
    // SAFETY: a plain window of a kind that Windows brings along, closed below on the same thread.
    let window: HWND = unsafe { CreateWindowExW(WS_EX_NOACTIVATE | WS_EX_APPWINDOW, w!("STATIC"), w!("A test"), WS_POPUP | WS_VISIBLE, -30_000, -30_000, 50, 50, None, None, None, None) }.unwrap();
    let during = look();
    unsafe { DestroyWindow(window) }.unwrap();
    assert_eq!((before, during.as_deref(), look()), (None, Some("A test"), None));
}

const SLOW: PowerState = PowerState { plan: GUID::from_u128(1), mode: GUID::from_u128(2) };
const FAST: PowerState = PowerState { plan: GUID::from_u128(3), mode: GUID::from_u128(2) };

/// The whole course of a boost, with real programs to hold back and a stand-in for the power plan.
#[test]
fn a_boost_puts_everything_back() {
    static POWER: Mutex<PowerState> = Mutex::new(SLOW);
    static MOUSE: Mutex<[i32; 3]> = Mutex::new([4, 9, 1]);
    static SCREEN: AtomicBool = AtomicBool::new(false);
    let power = Power {
        read: || Some(*POWER.lock().unwrap()),
        write: |state| { *POWER.lock().unwrap() = state; Ok(()) },
        faster: |now| (now == SLOW).then_some(FAST),
    };
    let controls = Controls {
        power,
        read_mouse: || *MOUSE.lock().unwrap(),
        write_mouse: |values| { *MOUSE.lock().unwrap() = values; true },
        keep_screen_on: |on| SCREEN.store(on, SeqCst),
    };
    let mouse = || *MOUSE.lock().unwrap();
    let screen = || SCREEN.load(SeqCst);
    let plan = || *POWER.lock().unwrap();
    let (sandbox, key) = (Sandbox::new("boost"), TestKey::new("boost"));
    let shops = Shops::at(&key.0, &sandbox.path(""));
    let program = sandbox.file(r"Mine\Tower.exe", 10, 0);
    shops.add(&program).unwrap();
    let games: Vec<Game> = shops.games();
    let game = running(&program, "Tower");
    let (busy, other) = (Dummy::start(&sandbox, "pctuneup-busy"), Dummy::start(&sandbox, "pctuneup-other"));
    let with_game = |playing: bool| {
        let mut apps = vec![busy.look(), other.look()];
        apps.extend(playing.then(|| game.clone()));
        apps
    };
    let is_slow = |dummy: &Dummy| dummy.look().slowed;
    let folder = sandbox.path("Notes");
    let record = folder.join("playing.txt");
    let open = || {
        let boost = Boost::open(&folder, controls.clone());
        boost.recover();
        boost.set_games(games.clone());
        boost
    };

    let pace = |dummy: &Dummy| {
        let app = dummy.look();
        let before = system::slow_down(&app).unwrap();
        system::full_speed(&app, &before);
        (before[0].priority, before[0].throttling, before[0].memory)
    };
    let usual = pace(&busy);
    assert_eq!(usual.0, BELOW_NORMAL);

    let boost = open();
    boost.choose("PCTuneUp-Busy", true).unwrap();
    assert_eq!(boost.update(&with_game(true)), Default::default(), "nothing happens while the switch is off");
    assert!(!is_slow(&busy) && plan() == SLOW);

    boost.turn(true).unwrap();
    let status = boost.update(&with_game(true));
    assert_eq!((status.game.as_deref(), status.held.len(), status.full_power), (Some("Tower"), 1, true));
    assert!(is_slow(&busy) && !is_slow(&other) && plan() == FAST && record.is_file(), "only the chosen app is held back");
    assert!(boost.is_playing() && screen() && mouse() == [4, 9, 1], "the screen stays on, and the mouse is only changed for those who want it");
    boost.change(|c| (c.aim, c.screen) = (true, false)).unwrap();
    boost.update(&with_game(true));
    assert!(!screen() && mouse() == [0; 3], "both can be changed during the game");
    boost.change(|c| c.aim = false).unwrap();
    boost.update(&with_game(true));
    assert_eq!(mouse(), [4, 9, 1], "with the user's own values");
    boost.change(|c| (c.aim, c.screen) = (true, true)).unwrap();
    boost.update(&with_game(true));
    boost.choose("pctuneup-other", true).unwrap();
    assert_eq!(boost.update(&with_game(true)).held.len(), 2, "an app chosen during the game joins in");
    assert!(is_slow(&other));
    boost.choose("pctuneup-other", false).unwrap();
    boost.update(&with_game(true));
    assert!(!is_slow(&other) && is_slow(&busy), "and one that is no longer chosen is let go");

    // A second copy of the held app starts during the game.
    let late = Dummy::start(&sandbox, "pctuneup-busy");
    boost.update(&with_game(true));
    assert!(is_slow(&late) && late.look().ids.len() == 2, "new processes of a held app are held too");
    drop(late);

    assert!(boost.update(&with_game(false)).ending && boost.update(&[]).game.is_some() && boost.update(&with_game(false)).game.is_some());
    assert!(is_slow(&busy), "a game that closes for a moment does not end the boost");
    assert_eq!(boost.update(&with_game(false)), Default::default());
    assert!(!is_slow(&busy) && plan() == SLOW && !record.exists(), "but its end does");
    assert!(!boost.is_playing() && !screen() && mouse() == [4, 9, 1]);
    assert_eq!(pace(&busy), usual, "the app runs exactly as before");

    // The app is ended in the middle of a game, and started again later.
    boost.update(&with_game(true));
    assert!(is_slow(&busy) && plan() == FAST && mouse() == [0; 3]);
    drop(boost);
    let boost = open();
    assert!(!is_slow(&busy) && plan() == SLOW && !record.exists(), "the next start puts back what was left");
    assert!(mouse() == [4, 9, 1] && boost.choices().aim && boost.choices().screen);
    assert_eq!(pace(&busy), usual);
    assert!(boost.choices().on && boost.choices().holds("pctuneup-busy") && !boost.choices().holds("pctuneup-other"), "and the choices are kept");

    // The user picks another plan during the game. That choice stays.
    boost.update(&with_game(true));
    let own = PowerState { plan: GUID::from_u128(9), ..SLOW };
    *POWER.lock().unwrap() = own;
    *MOUSE.lock().unwrap() = [6, 10, 1];
    boost.turn(false).unwrap();
    assert_eq!(boost.update(&with_game(true)), Default::default(), "switching the boost off ends it during a game");
    assert!(!is_slow(&busy) && plan() == own && mouse() == [6, 10, 1], "the same goes for the mouse");

    // Play works with the switch off, for one game.
    boost.expect_game();
    assert_eq!(boost.update(&with_game(false)), Default::default());
    assert!(boost.update(&with_game(true)).game.is_some() && is_slow(&busy));
    (0..3).for_each(|_| { boost.update(&with_game(false)); });
    assert!(!is_slow(&busy) && boost.update(&with_game(true)).game.is_none(), "the next game waits for the switch or for Play");

    // One that the user slowed down before stays slow.
    let before = system::slow_down(&busy.look()).unwrap();
    boost.turn(true).unwrap();
    assert!(boost.update(&with_game(true)).held.is_empty());
    boost.close();
    assert!(is_slow(&busy) && boost.update(&with_game(true)).game.is_none(), "and nothing starts after the end");
    system::full_speed(&busy.look(), &before);
}

#[test]
fn only_harmless_apps_are_held_back() {
    let sandbox = Sandbox::new("choices");
    let choices = Boost::open(&sandbox.path("Notes"), Controls::default()).choices();
    assert!(!choices.on, "the boost is off until the user wants it");
    assert!(["Chrome", "OneDrive", "wallpaper64"].iter().all(|p| choices.holds(p)));
    assert!(["Discord", "obs64", "Spotify"].iter().all(|p| !choices.holds(p)), "talking, recording and music go on unless the user chooses otherwise");
    let app = |process: &str, can_close| RunningApp { process: process.into(), can_close, ..Default::default() };
    assert!(boost::is_offered(&app("Discord", true)) && !boost::is_offered(&app("svchost", false)));
    assert!(["Steam", "steamwebhelper", "vgtray", "EpicGamesLauncher"].iter().all(|p| !boost::is_offered(&app(p, true))), "a game may be waiting for these");
}

#[test]
fn the_power_plan_is_only_changed_when_it_is_slow() {
    let plan = |id: u128| PowerState { plan: GUID::from_u128(id), mode: GUID::zeroed() };
    let (balanced, high, saver, ultimate) = (
        plan(0x381b4222_f694_41f0_9685_ff5bb260df2e), plan(0x8c5e7fda_e8bf_4a96_9a85_a6e23a8c635c),
        plan(0xa1841308_3541_4fab_bc81_f71556f20b4a), plan(0xe9a42b02_d5df_448d_aa00_03f14749eb61),
    );
    assert_eq!((power::faster(balanced, true), power::faster(saver, true)), (Some(high), Some(high)));
    assert_eq!((power::faster(high, true), power::faster(ultimate, true), power::faster(plan(7), true)), (None, None, None));
    let best = power::faster(saver, false).unwrap();
    assert!(best.plan == balanced.plan && best.mode != balanced.mode && power::faster(best, false).is_none(), "a laptop with one plan gets its fastest mode");
    let real = Power::default();
    let now = (real.read)().unwrap();
    (real.write)(now).unwrap();
    assert_eq!((real.read)(), Some(now), "the real settings can be read, and the same value written back");
}

#[test]
fn drivers_are_read_the_way_their_makers_write_them() {
    let card = |device, version, date| Card::from_notes("A card", device, version, date);
    let nvidia = card(r"PCI\VEN_10DE&DEV_2D05", "32.0.16.1714", "9-17-2026").unwrap();
    assert_eq!((nvidia.maker, nvidia.driver.as_str(), nvidia.date), (Maker::Nvidia, "617.14", Some(20260917)));
    let ages = [20260917, 20261016, 20261017, 20270916, 20270917, 20260101].map(|today| nvidia.driver_age(today));
    assert_eq!(ages, [Some(0), Some(0), Some(1), Some(11), Some(12), None]);
    let amd = card(r"pci\ven_1002&dev_7480", "32.0.12011.1036", "not a date").unwrap();
    assert_eq!((amd.maker, amd.driver.as_str(), amd.date, amd.driver_age(20261226)), (Maker::Amd, "32.0.12011.1036", None, None));
    assert_eq!(card(r"root\virtualdisplay", "1.0", "1-1-2026"), None, "a screen that only exists in software is no card");
    let real = Graphics::read();
    assert!(real.cards.iter().all(|c| !c.name.is_empty() && !c.driver.is_empty()), "{real:?}");
}

#[test]
fn the_lag_check_blames_the_right_part() {
    let steady = |ms: u32| (0..30).map(|i| Some(ms + i % 2)).collect::<Vec<_>>();
    let shaky = |ms: u32| (0..30).map(|i| Some(ms + i % 3 * 20)).collect::<Vec<_>>();
    let lossy = |ms: u32| (0..30).map(|i| (i % 10 != 0).then_some(ms)).collect::<Vec<_>>();
    let verdict = |kind, router: Vec<_>, internet: Vec<_>| Lag { kind, router, internet }.verdict();
    for (kind, router, internet, title) in [
        (Kind::WiFi, steady(2), steady(14), "Good for games"),
        (Kind::WiFi, shaky(2), steady(14), "Good for games"), // a router that is only slow to answer itself
        (Kind::Ethernet, steady(1), steady(110), "Steady, but slow"),
        (Kind::WiFi, shaky(3), shaky(20), "Your Wi-Fi causes lag"),
        (Kind::Ethernet, lossy(1), lossy(20), "The way to your router causes lag"),
        (Kind::WiFi, steady(2), lossy(20), "Your internet connection is shaky"),
        (Kind::WiFi, Vec::new(), shaky(20), "Your internet connection is shaky"),
        (Kind::WiFi, steady(2), vec![None; 30], "No answer"),
        (Kind::WiFi, Vec::new(), Vec::new(), "No answer"),
        (Kind::WiFi, Vec::new(), vec![Some(9)], "Good for games"),
    ] {
        assert_eq!(verdict(kind, router, internet).0, title);
    }
    let (_, detail) = verdict(Kind::WiFi, steady(2), lossy(20));
    assert!(detail.contains("answers in 20 ms") && detail.contains("3 of 30 got no answer"), "{detail}");
}

/// Uses a driver profile that no program belongs to, so no game ever sees the change.
#[test]
fn nvidia_settings_switch_on_and_off() {
    const NAME: &str = "PCTuneUpTest";
    let spare = Scope::Spare(NAME);
    if !nvidia::is_here() || nvidia::read(Setting::FullPower, Scope::Everything).is_none() {
        return; // no NVIDIA card
    }
    let all = || [Setting::FullPower, Setting::LowLatency, Setting::FrameLimit].map(|s| nvidia::read(s, Scope::Everything));
    let before = all();
    nvidia::remove_spare_profile(NAME).unwrap();
    nvidia::add_spare_profile(NAME).unwrap();
    let results = [Setting::FullPower, Setting::LowLatency, Setting::FrameLimit].map(|setting| {
        let start = nvidia::read(setting, spare);
        let on = nvidia::write(setting, true, spare).map(|()| nvidia::read(setting, spare));
        let off = nvidia::write(setting, false, spare).map(|()| nvidia::read(setting, spare));
        let again = nvidia::write(setting, false, spare); // already off
        (start, on, off, again)
    });
    nvidia::remove_spare_profile(NAME).unwrap();
    let expected = (Some(false), Ok(Some(true)), Ok(Some(false)), Ok(()));
    assert_eq!(results, [expected.clone(), expected.clone(), expected]);
    assert!(nvidia::read(Setting::FullPower, spare).is_none(), "nothing of the test is left");
    assert_eq!(all(), before, "and the real settings are as before");
}

#[test]
fn a_frame_limit_stays_just_below_the_screen() {
    assert_eq!([60, 120, 144, 165, 240, 360].map(nvidia::frame_limit), [59, 116, 138, 157, 224, 324]);
    assert_eq!([0, 1, 60_000].map(nvidia::frame_limit), [30, 30, 30], "nonsense does not make games unplayable");
}

#[test]
fn the_graphics_card_is_measured() {
    let mut meter = CardMeter::default();
    assert_eq!(meter.read(), None, "there is nothing to compare with yet");
    std::thread::sleep(Duration::from_millis(300));
    let start = Instant::now();
    let second = meter.read();
    let took = start.elapsed();
    println!("{second:?} in {took:?}");
    assert!(took < Duration::from_millis(100), "this happens during games, so it has to be quick: {took:?}");
    let Some(card) = second else { return }; // a PC without a graphics card
    assert!((0.0..=1.0).contains(&card.busy) && card.memory <= card.memory_total, "{card:?}");
}

/// The busiest thread is what decides whether a faster processor would help.
#[test]
fn a_busy_thread_is_noticed() {
    let _turn = WINDOW.lock();
    // Far outside the screen, because only programs with a window are looked at this closely.
    // SAFETY: a plain window of a kind that Windows brings along, closed below on the same thread.
    let window: HWND = unsafe { CreateWindowExW(WS_EX_NOACTIVATE | WS_EX_APPWINDOW, w!("STATIC"), w!("A busy test"), WS_POPUP | WS_VISIBLE, -30_000, -30_000, 50, 50, None, None, None, None) }.unwrap();
    let stop = AtomicBool::new(false);
    let own = |list: Vec<RunningApp>| list.into_iter().find(|a| a.ids.iter().any(|id| id.pid == std::process::id())).unwrap();
    let (first, busy, other) = std::thread::scope(|s| {
        s.spawn(|| while !stop.load(SeqCst) { std::hint::spin_loop() });
        let mut monitor = ProcessMonitor::default();
        let first = own(monitor.read());
        std::thread::sleep(Duration::from_millis(1000));
        let list = monitor.read();
        stop.store(true, SeqCst);
        let other = list.iter().find(|a| a.windows.is_empty() && a.cpu > 0.0).map_or(0.0, |a| a.busiest);
        (first, own(list), other)
    });
    unsafe { DestroyWindow(window) }.unwrap();
    assert!(first.busiest == 0.0 && other == 0.0);
    assert!((0.4..=1.0).contains(&busy.busiest), "a thread that never waits uses about one whole core: {}", busy.busiest);
}

#[test]
fn the_screen_can_be_kept_on() {
    use windows::Win32::System::Power::{CallNtPowerInformation, ES_DISPLAY_REQUIRED, SystemExecutionState};
    let is_kept_on = || {
        let mut state = 0u32;
        // SAFETY: the answer is one number, which is what the pointer leads to.
        let status = unsafe { CallNtPowerInformation(SystemExecutionState, None, 0, Some((&raw mut state).cast()), 4) };
        assert!(status.is_ok());
        state & ES_DISPLAY_REQUIRED.0 != 0
    };
    let before = is_kept_on(); // a film may be playing
    power::keep_screen_on(true);
    power::keep_screen_on(true);
    let during = is_kept_on();
    power::keep_screen_on(false);
    assert!(during && is_kept_on() == before);
}

/// Sends reports that move the pointer by nothing at all, so nobody notices.
#[test]
fn the_reports_of_the_mouse_are_counted() {
    use windows::Win32::UI::Input::KeyboardAndMouse::{INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_MOVE, MOUSEINPUT, SendInput};
    let stop = AtomicBool::new(false);
    let seen = Mutex::new(Vec::new());
    let result = std::thread::scope(|s| {
        s.spawn(|| {
            let start = Instant::now();
            while !stop.load(SeqCst) && start.elapsed() < Duration::from_secs(2) {
                let still = INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dwFlags: MOUSEEVENTF_MOVE, ..Default::default() } } };
                // SAFETY: the list is as long as the slice says.
                unsafe { SendInput(&[still; 4], size_of::<INPUT>() as i32) };
                std::thread::sleep(Duration::from_millis(2));
            }
            stop.store(true, SeqCst);
        });
        mouse::measure(&stop, &|news| seen.lock().unwrap().push(news))
    });
    let seen = seen.into_inner().unwrap();
    println!("{result:?} {seen:?}");
    assert_eq!(result, Err(mouse::Trouble::Stopped));
    assert!(seen.len() > 10 && seen.windows(2).all(|w| w[0].1 <= w[1].1));
    // An invisible desktop, or one that is locked, gets no input at all.
    if seen.iter().any(|(rate, _)| *rate > 0) {
        assert!(seen.iter().filter(|(rate, _)| *rate >= 40).count() > seen.len() / 2, "{seen:?}");
    }
}

/// Asks the real places. Not every network lets that through, so only the answers are checked.
#[test]
fn the_places_of_game_servers_answer() {
    let start = Instant::now();
    let found = regions::measure();
    println!("{} places in {:?}: {:?}", found.len(), start.elapsed(), found.iter().map(|(p, ms)| (p.name, *ms)).collect::<Vec<_>>());
    assert!(found.is_sorted_by_key(|(_, ms)| *ms) && found.iter().all(|(_, ms)| (1..1500).contains(ms)));
    assert!(start.elapsed() < Duration::from_secs(20));
}
