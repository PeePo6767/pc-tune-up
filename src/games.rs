//! The games on this PC, and telling whether a running program is one of them.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use windows::Win32::Storage::Packaging::Appx::{PACKAGE_ID, PackageFamilyNameFromId};
use windows::Win32::UI::Shell::*;
use windows::core::{HSTRING, PWSTR};
use winreg::RegKey;

use crate::apps::Hive;
use crate::system::{RunningApp, Window};
use crate::win;

#[derive(Clone, Debug)]
pub struct Game {
    pub name: String,
    /// The store it came from. None for a game the user added.
    pub shop: Option<&'static str>,
    sign: Sign,
    pub icon: Option<PathBuf>,
    /// What to open to play it, and what to pass along. None when it has to be started some other way.
    pub start: Option<(String, String)>,
    pub size: Option<u64>,
    /// When it was last played, in seconds since 1970. 0 when unknown.
    pub played: u64,
}

/// How to recognize a game among the running programs.
#[derive(Clone, Debug)]
enum Sign {
    /// Everything in this folder belongs to the game.
    Folder(PathBuf),
    /// This program, and those named after it in folders below: a small starter often runs the real one from there.
    Program(PathBuf),
    /// Its folder changes with every update, but this name doesn't.
    Process(&'static str),
    /// Runs in Java, wherever its launcher keeps that. The window has the name.
    Minecraft,
}

impl Game {
    /// Only counts once there is a window, so a helper that stays in memory is not taken for a game.
    pub fn runs_as(&self, app: &RunningApp) -> bool {
        app.windows.iter().any(|window| self.shows(&app.process, window))
    }

    fn shows(&self, process: &str, window: &Window) -> bool {
        let path = || window.program.as_deref().map(lower).unwrap_or_default();
        match &self.sign {
            Sign::Folder(folder) => path().starts_with(&format!("{}\\", lower(folder))),
            Sign::Program(program) => {
                let (path, program) = (path(), lower(program));
                let below = program.rsplit_once('\\').and_then(|(folder, file)| Some((path.strip_prefix(folder)?.rsplit_once('\\')?, file)));
                path == program || below.is_some_and(|((_, running), file)| running.starts_with(file.trim_end_matches(".exe")) && running.ends_with("-shipping.exe"))
            }
            Sign::Process(name) => process.eq_ignore_ascii_case(name),
            Sign::Minecraft => {
                let java = ["javaw", "java"].iter().any(|j| process.eq_ignore_ascii_case(j));
                java && ["Minecraft", "Lunar Client", "Badlion Client", "Feather Client"].iter().any(|name| window.title.starts_with(name))
                    || process.eq_ignore_ascii_case("Minecraft.Windows")
            }
        }
    }

    pub fn folder(&self) -> Option<&Path> {
        match &self.sign {
            Sign::Folder(folder) => Some(folder),
            Sign::Program(program) => program.parent(),
            _ => None,
        }
    }

    /// The program the user picked, when this is a game they added.
    pub fn added(&self) -> Option<&Path> {
        match &self.sign {
            Sign::Program(program) => Some(program),
            _ => None,
        }
    }

    fn in_folder(name: String, shop: &'static str, folder: PathBuf) -> Self {
        Self { name, shop: Some(shop), sign: Sign::Folder(folder), icon: None, start: None, size: None, played: 0 }
    }
}

fn lower(path: &Path) -> String {
    path.to_string_lossy().replace('/', "\\").to_lowercase()
}

/// Where the stores note which games are installed. Tests have places of their own.
#[derive(Clone)]
pub struct Shops {
    /// The "Software" keys, as in `Places`.
    pub software: Vec<(Hive, String)>,
    pub shared: PathBuf,
    pub settings: PathBuf,
    pub local: PathBuf,
    /// Where Xbox games go.
    pub xbox: Vec<PathBuf>,
    /// The programs the user added, one on each line.
    pub own: PathBuf,
}

impl Shops {
    pub fn real() -> Self {
        let folder = |id| win::known_folder(&id).unwrap_or_default();
        let settings = folder(FOLDERID_RoamingAppData);
        Self {
            software: vec![(Hive::User, "Software".into()), (Hive::Machine, r"Software\WOW6432Node".into()), (Hive::Machine, "Software".into())],
            shared: folder(FOLDERID_ProgramData),
            local: folder(FOLDERID_LocalAppData),
            xbox: ('C'..='Z').map(|drive| PathBuf::from(format!(r"{drive}:\XboxGames"))).collect(),
            own: win::own_folder().join("games.txt"),
            settings,
        }
    }

    /// For tests: `key` stands in for "Software", and `folder` for the user's profile.
    pub fn at(key: &str, folder: &Path) -> Self {
        let inside = |name: &str| folder.join(name);
        Self {
            software: vec![(Hive::User, key.into())],
            shared: inside("Shared"),
            settings: inside("Settings"),
            local: inside("Local"),
            xbox: vec![inside("XboxGames")],
            own: inside("games.txt"),
        }
    }

    /// Every game that is really there. The one played last comes first, and those without a date go by name.
    pub fn games(&self) -> Vec<Game> {
        let mut list: Vec<Game> = [self.steam(), self.epic(), self.gog(), self.ubisoft(), self.riot(), self.xbox(), self.others(), self.own()].into_iter().flatten().collect();
        let mut seen = HashSet::new();
        list.retain(|g| match &g.sign {
            Sign::Folder(path) | Sign::Program(path) => path.exists() && seen.insert(lower(path)),
            _ => true,
        });
        list.sort_by_key(|g| (std::cmp::Reverse(g.played), g.name.to_lowercase()));
        list
    }

    fn keys<'a>(&'a self, path: &'a str) -> impl Iterator<Item = RegKey> + 'a {
        self.software.iter().filter_map(move |(hive, software)| hive.key().open_subkey(format!(r"{software}\{path}")).ok())
    }

    /// The keys inside a key, with their names.
    fn entries(&self, path: &str) -> Vec<(String, RegKey)> {
        let open = |key: RegKey| key.enum_keys().flatten().filter_map(|name| Some((name.clone(), key.open_subkey(&name).ok()?))).collect::<Vec<_>>();
        self.keys(path).flat_map(open).collect()
    }

    fn steam(&self) -> Vec<Game> {
        let Some(steam) = self.keys(r"Valve\Steam").find_map(|key| key.get_value::<String, _>("SteamPath").ok()) else { return Vec::new() };
        let steam = PathBuf::from(steam.replace('/', "\\"));
        let libraries = read(&steam.join(r"steamapps\libraryfolders.vdf"));
        let mut folders: Vec<PathBuf> = steam_pairs(&libraries).into_iter().filter(|(name, _)| name == "path").map(|(_, path)| path.into()).collect();
        folders.push(steam.clone());
        let mut found = HashMap::new();
        for folder in folders.iter().map(|f| f.join("steamapps")) {
            for file in files(&folder).into_iter().filter(|f| f.extension().is_some_and(|e| e == "acf")) {
                let text = read(&file);
                let pairs = steam_pairs(&text);
                let value = |wanted: &str| pairs.iter().find(|(name, _)| name == wanted).map(|(_, value)| value.clone());
                let (Some(id), Some(name), Some(place)) = (value("appid").and_then(|id| id.parse::<u32>().ok()), value("name"), value("installdir")) else { continue };
                let number = |wanted| value(wanted).and_then(|v| v.parse().ok());
                let icon = self.keys(&format!(r"Microsoft\Windows\CurrentVersion\Uninstall\Steam App {id}")).find_map(|key| key.get_value::<String, _>("DisplayIcon").ok());
                found.insert(id, Game {
                    icon: icon.map(PathBuf::from).filter(|i| i.is_file()),
                    start: Some((format!("steam://rungameid/{id}"), String::new())),
                    size: number("SizeOnDisk").filter(|&s| s > 0),
                    played: number("LastPlayed").unwrap_or(0),
                    ..Game::in_folder(name, "Steam", folder.join("common").join(place))
                });
            }
        }
        // Steam also has tools, such as recorders and moving wallpapers. Those run all day and are no games.
        let kinds = steam_kinds(&steam.join(r"appcache\appinfo"), &found.keys().copied().collect());
        found.retain(|id, _| kinds.get(id).map_or(!STEAM_TOOLS.contains(id), |kind| ["game", "demo", "beta"].contains(&kind.to_lowercase().as_str())));
        found.into_values().collect()
    }

    fn epic(&self) -> Vec<Game> {
        let manifests = files(&self.shared.join(r"Epic\EpicGamesLauncher\Data\Manifests")).into_iter().filter(|f| f.extension().is_some_and(|e| e == "item"));
        let read_one = |file: PathBuf| {
            let text = read(&file);
            let field = |name: &str| json_text(&text, name);
            let app = field("AppName")?;
            let is_part = field("MainGameAppName").is_some_and(|main| !main.is_empty() && main != app);
            let is_game = !text.contains("\"AppCategories\"") || text.contains("\"games\"");
            let start = format!("com.epicgames.launcher://apps/{}%3A{}%3A{app}?action=launch&silent=true", field("CatalogNamespace")?, field("CatalogItemId")?);
            let folder = PathBuf::from(field("InstallLocation")?);
            let program = folder.join(field("LaunchExecutable").unwrap_or_default());
            (!is_part && is_game).then(|| Game {
                icon: program.is_file().then_some(program),
                start: is_plain(&start).then_some((start, String::new())),
                size: json_number(&text, "InstallSize"),
                ..Game::in_folder(field("DisplayName").unwrap_or(app), "Epic Games", folder)
            })
        };
        manifests.filter_map(read_one).collect()
    }

    fn gog(&self) -> Vec<Game> {
        self.entries(r"GOG.com\Games").into_iter().filter_map(|(_, key)| {
            let field = |name: &str| key.get_value::<String, _>(name).ok().filter(|v| !v.is_empty());
            if field("dependsOn").is_some() {
                return None; // an extra for another game
            }
            let program = field("exe").map(PathBuf::from).filter(|p| p.is_file());
            Some(Game {
                start: program.as_ref().map(|p| (p.to_string_lossy().into(), String::new())),
                icon: program,
                ..Game::in_folder(field("gameName")?, "GOG", field("path")?.into())
            })
        }).collect()
    }

    fn ubisoft(&self) -> Vec<Game> {
        self.entries(r"Ubisoft\Launcher\Installs").into_iter().filter_map(|(id, key)| {
            let folder = PathBuf::from(key.get_value::<String, _>("InstallDir").ok()?.replace('/', "\\").trim_end_matches('\\'));
            let start = id.parse::<u32>().ok().map(|id| (format!("uplay://launch/{id}/0"), String::new()));
            Some(Game { start, ..Game::in_folder(folder.file_name()?.to_string_lossy().into(), "Ubisoft", folder) })
        }).collect()
    }

    fn riot(&self) -> Vec<Game> {
        let riot = self.shared.join("Riot Games");
        let launcher = json_text(&read(&riot.join("RiotClientInstalls.json")), "rc_default").map(|p| PathBuf::from(p.replace('/', "\\"))).filter(|p| p.is_file());
        files(&riot.join("Metadata")).into_iter().filter_map(|product| {
            let id = product.file_name()?.to_str()?.to_owned();
            let (game, line) = id.split_once('.')?;
            let name = match game {
                "valorant" => "VALORANT",
                "league_of_legends" => "League of Legends",
                _ => return None,
            };
            let text = read(&product.join(format!("{id}.product_settings.yaml")));
            let folder = text.lines().find_map(|l| l.trim().strip_prefix("product_install_full_path:"))?.trim().trim_matches('"').replace('/', "\\");
            Some(Game {
                icon: Some(product.join(format!("{id}.ico"))).filter(|i| i.is_file()),
                start: launcher.as_ref().map(|p| (p.to_string_lossy().into(), format!("--launch-product={game} --launch-patchline={line}"))),
                ..Game::in_folder(name.into(), "Riot Games", folder.trim_end_matches('\\').into())
            })
        }).collect()
    }

    fn xbox(&self) -> Vec<Game> {
        const MINECRAFT_LAUNCHER: &str = "Microsoft.4297127D64EC6"; // the game itself runs in Java
        self.xbox.iter().flat_map(|root| files(root)).filter_map(|folder| {
            let text = read(&folder.join(r"Content\MicrosoftGame.config"));
            let (identity, program, looks) = (tag(&text, "Identity")?, tag(&text, "Executable"), tag(&text, "ShellVisuals"));
            let (package, publisher) = (attribute(identity, "Name")?, attribute(identity, "Publisher")?);
            if package == MINECRAFT_LAUNCHER {
                return None;
            }
            let field = |tag: Option<&str>, name| tag.and_then(|t| attribute(t, name));
            let name = field(looks, "DefaultDisplayName").filter(|n| !n.starts_with("ms-resource"));
            let family = package_family(&package, &publisher);
            let id = field(program, "Id").unwrap_or("Game".into());
            Some(Game {
                icon: field(program, "Name").map(|p| folder.join("Content").join(p)).filter(|p| p.is_file()),
                start: family.map(|f| (format!(r"shell:AppsFolder\{f}!{id}"), String::new())),
                ..Game::in_folder(name.or_else(|| Some(folder.file_name()?.to_string_lossy().into()))?, "Xbox", folder)
            })
        }).collect()
    }

    /// Games with a launcher of their own.
    fn others(&self) -> Vec<Game> {
        let mut list = Vec::new();
        // Players often use another launcher, and each keeps its own copy.
        let roblox = ["Roblox", "Fishstrap", "Bloxstrap"].iter().flat_map(|launcher| files(&self.local.join(launcher).join("Versions")));
        if let Some(program) = roblox.map(|version| version.join("RobloxPlayerBeta.exe")).find(|p| p.is_file()) {
            list.push(Game { name: "Roblox".into(), shop: Some("Roblox"), sign: Sign::Process("RobloxPlayerBeta"), icon: Some(program), start: None, size: None, played: 0 });
        }
        if self.settings.join(".minecraft").is_dir() {
            list.push(Game { name: "Minecraft".into(), shop: Some("Minecraft"), sign: Sign::Minecraft, icon: None, start: None, size: None, played: 0 });
        }
        list
    }

    fn own(&self) -> Vec<Game> {
        let programs = read(&self.own);
        programs.lines().map(str::trim).filter(|l| !l.is_empty()).filter_map(|line| {
            let program = PathBuf::from(line);
            let name = win::about(&program).description.or_else(|| Some(program.file_stem()?.to_string_lossy().into()))?;
            Some(Game {
                name, shop: None, icon: Some(program.clone()), start: Some((line.into(), String::new())), size: None, played: 0, sign: Sign::Program(program),
            })
        }).collect()
    }

    /// Adds a program to the user's own list.
    pub fn add(&self, program: &Path) -> Result<(), String> {
        let mut all: Vec<String> = read(&self.own).lines().map(String::from).collect();
        let line = program.to_string_lossy().into_owned();
        if !all.iter().any(|l| l.eq_ignore_ascii_case(&line)) {
            all.push(line);
        }
        self.save(&all)
    }

    pub fn forget(&self, program: &Path) -> Result<(), String> {
        let text = read(&self.own);
        let line = program.to_string_lossy();
        self.save(&text.lines().filter(|l| !l.trim().eq_ignore_ascii_case(&line)).map(String::from).collect::<Vec<_>>())
    }

    fn save(&self, lines: &[String]) -> Result<(), String> {
        let folder = self.own.parent().map_or(Ok(()), fs::create_dir_all);
        folder.and_then(|()| fs::write(&self.own, lines.iter().map(|l| format!("{l}\r\n")).collect::<String>())).map_err(|e| e.to_string())
    }
}

/// Used only for things that Steam's own notes don't mention: shared parts, SteamVR, Wallpaper Engine, OBS, Blender and the like.
const STEAM_TOOLS: [u32; 8] = [228_980, 250_820, 431_960, 1_905_180, 365_670, 629_520, 993_090, 1_325_860];

fn read(file: &Path) -> String {
    let bytes = fs::read(file).unwrap_or_default();
    String::from_utf8_lossy(&bytes).trim_start_matches('\u{feff}').to_owned()
}

fn files(folder: &Path) -> Vec<PathBuf> {
    fs::read_dir(folder).into_iter().flatten().flatten().map(|f| f.path()).collect()
}

/// Goes into a link, so it must not contain anything that ends one.
fn is_plain(link: &str) -> bool {
    link.chars().all(|c| c.is_ascii_alphanumeric() || ":/.%?=&_-".contains(c))
}

/// Steam writes a name and a value on each line, both between quotes.
pub fn steam_pairs(text: &str) -> Vec<(String, String)> {
    let pair = |line: &str| {
        let mut parts = Vec::new();
        let mut open: Option<String> = None;
        let mut letters = line.chars();
        while let Some(letter) = letters.next() {
            match (letter, &mut open) {
                ('"', None) => open = Some(String::new()),
                ('"', Some(_)) => parts.extend(open.take()),
                ('\\', Some(part)) => part.extend(letters.next()),
                (other, Some(part)) => part.push(other),
                _ => {}
            }
        }
        let mut parts = parts.into_iter();
        Some((parts.next()?, parts.next()?))
    };
    text.lines().filter_map(pair).collect()
}

/// What Steam says these are, such as "Game" or "Application". It keeps that in 256 files.
pub fn steam_kinds(folder: &Path, wanted: &HashSet<u32>) -> HashMap<u32, String> {
    let mut kinds = HashMap::new();
    for file in files(folder) {
        if kinds.len() == wanted.len() {
            break;
        }
        kinds.extend(steam_kinds_in(&fs::read(file).unwrap_or_default(), wanted).unwrap_or_default());
    }
    kinds
}

/// One such file has a head of 11 numbers, an index, a list of words, and then the notes about each app.
fn steam_kinds_in(file: &[u8], wanted: &HashSet<u32>) -> Option<Vec<(u32, String)>> {
    const HEAD: usize = 44;
    const INDEX_ENTRY: usize = 80;
    let number = |at: usize| Some(u32::from_le_bytes(file.get(at..at + 4)?.try_into().ok()?));
    if number(0)? != 0x0756_442A {
        return None; // some other version
    }
    let (count, index, words) = (number(16)? as usize, number(20)? as usize, number(28)? as usize);
    let (words_at, notes_at) = (HEAD + index, HEAD + index + words);
    let kind_word = file.get(words_at..notes_at)?.split(|&b| b == 0).position(|word| word == b"type")? as u32;
    let mut kinds = Vec::new();
    for entry in (0..count.min(index / INDEX_ENTRY)).map(|i| HEAD + i * INDEX_ENTRY) {
        let id = number(entry)?;
        if wanted.contains(&id) {
            let from = notes_at + number(entry + 4)? as usize;
            let notes = file.get(from..from + number(entry + 8)? as usize)?;
            // A text is a 1, the number of its name, and then the text up to a zero.
            let mark = [&[1][..], &kind_word.to_le_bytes()].concat();
            let at = notes.windows(mark.len()).position(|w| w == mark)? + mark.len();
            kinds.push((id, String::from_utf8_lossy(notes[at..].split(|&b| b == 0).next()?).into_owned()));
        }
    }
    Some(kinds)
}

/// The text behind a name in a JSON file, at any depth. Enough for the flat files the stores write.
pub fn json_text(text: &str, name: &str) -> Option<String> {
    let rest = json_after(text, name)?.strip_prefix('"')?;
    let mut value = String::new();
    let mut letters = rest.chars();
    loop {
        match letters.next()? {
            '"' => return Some(value),
            '\\' => value.push(letters.next()?),
            other => value.push(other),
        }
    }
}

fn json_number(text: &str, name: &str) -> Option<u64> {
    let rest = json_after(text, name)?;
    rest[..rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len())].parse().ok()
}

fn json_after<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let quoted = format!("\"{name}\"");
    let after = &text[text.find(&quoted)? + quoted.len()..];
    Some(after.trim_start().strip_prefix(':')?.trim_start())
}

/// The inside of the first tag with this name in an XML file.
fn tag<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let start = text.match_indices(&format!("<{name}")).map(|(at, found)| at + found.len()).find(|&at| text[at..].starts_with(char::is_whitespace))?;
    let rest = &text[start..];
    Some(&rest[..rest.find('>')?])
}

fn attribute(tag: &str, name: &str) -> Option<String> {
    let start = tag.match_indices(&format!("{name}=\"")).find(|(at, _)| tag[..*at].ends_with(char::is_whitespace)).map(|(at, found)| at + found.len())?;
    let value = &tag[start..];
    Some(value[..value.find('"')?].replace("&amp;", "&").replace("&apos;", "'").replace("&quot;", "\""))
}

/// The name Windows gives a Store app, made from its own name and its publisher's.
pub fn package_family(name: &str, publisher: &str) -> Option<String> {
    let (name, publisher) = (HSTRING::from(name), HSTRING::from(publisher));
    let id = PACKAGE_ID { name: PWSTR(name.as_ptr().cast_mut()), publisher: PWSTR(publisher.as_ptr().cast_mut()), ..Default::default() };
    let mut buffer = [0u16; 128];
    let mut length = buffer.len() as u32;
    // SAFETY: Windows only reads the names, which outlive the call, and the buffer is as long as it says.
    unsafe { PackageFamilyNameFromId(&id, &mut length, Some(PWSTR(buffer.as_mut_ptr()))) }.ok().ok()?;
    Some(win::text(&buffer))
}
