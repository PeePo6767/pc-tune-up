//! Power plans, and Windows settings that can be switched off for speed and back on again.

use std::path::PathBuf;
use std::{fs, io};

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Power::{ACCESS_SCHEME, PowerEnumerate, PowerGetActiveScheme, PowerReadFriendlyName, PowerSetActiveScheme};
use windows::Win32::UI::Shell::FOLDERID_RoamingAppData;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, GUID, HSTRING};
use winreg::RegKey;
use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};

use crate::win::{self, LocalMemory};

#[derive(Clone, Debug)]
pub struct PowerPlan {
    pub id: GUID,
    pub name: String,
    pub detail: &'static str,
    /// How hard the plan pushes the PC, from 0 to 1. Only for the picture next to it.
    pub push: f32,
    pub active: bool,
}

const BALANCED: GUID = GUID::from_u128(0x381b4222_f694_41f0_9685_ff5bb260df2e);
const HIGH: GUID = GUID::from_u128(0x8c5e7fda_e8bf_4a96_9a85_a6e23a8c635c);
const ULTIMATE: GUID = GUID::from_u128(0xe9a42b02_d5df_448d_aa00_03f14749eb61);
const SAVER: GUID = GUID::from_u128(0xa1841308_3541_4fab_bc81_f71556f20b4a);

pub fn power_plans() -> Vec<PowerPlan> {
    let active = active_plan();
    let mut plans = Vec::new();
    for index in 0.. {
        let mut id = GUID::zeroed();
        let mut size = size_of::<GUID>() as u32;
        // SAFETY: the buffer is a GUID, which is what this kind of entry returns.
        if unsafe { PowerEnumerate(None, None, None, ACCESS_SCHEME, index, Some((&raw mut id).cast()), &mut size) }.is_err() {
            break;
        }
        let name = plan_name(&id);
        let (detail, push) = match id {
            BALANCED => ("Full speed when you need it, less heat and power when you don't. Right for most PCs.", 0.5),
            HIGH => ("Keeps the processor ready at higher speed. Uses more power.", 0.8),
            SAVER => ("Slows the PC to save energy. Avoid this if the PC feels sluggish.", 0.2),
            // Ultimate Performance is usually a copy with its own id, so go by the name too.
            _ if id == ULTIMATE || name.to_lowercase().starts_with("ultimate") => {
                ("Never lets hardware slow down. Runs hotter, and rarely feels faster than High performance.", 1.0)
            }
            _ => ("Custom plan.", 0.5),
        };
        plans.push(PowerPlan { id, name, detail, push, active: active == Some(id) });
    }
    plans.sort_by(|a, b| a.push.total_cmp(&b.push)); // from slow to fast
    plans
}

fn active_plan() -> Option<GUID> {
    let mut plan = std::ptr::null_mut();
    // SAFETY: Windows allocates the id, and it is freed after copying.
    unsafe {
        PowerGetActiveScheme(None, &mut plan).ok().ok()?;
        let memory = LocalMemory(plan.cast());
        Some(memory.0.cast::<GUID>().read())
    }
}

pub fn is_saving_power() -> bool {
    active_plan() == Some(SAVER)
}

fn plan_name(id: &GUID) -> String {
    let mut buffer = [0u16; 256];
    let mut size = size_of_val(&buffer) as u32;
    // SAFETY: the buffer is as long as it says.
    let read = unsafe { PowerReadFriendlyName(None, Some(id), None, None, Some(buffer.as_mut_ptr().cast()), &mut size) };
    let name = win::text(&buffer);
    if read.is_err() || name.is_empty() { "Unnamed plan".into() } else { name }
}

pub fn activate_plan(id: &GUID) -> Result<(), String> {
    // SAFETY: the id outlives the call.
    unsafe { PowerSetActiveScheme(None, Some(id)) }.ok().map_err(|e| e.message())
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tweak {
    Animations,
    MenuDelay,
    Transparency,
    Suggestions,
    GameMode,
    WindowedGames,
    GameCapture,
}

const PERSONALIZE: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
const GAME_DVR: &str = r"Software\Microsoft\Windows\CurrentVersion\GameDVR";
const GAME_BAR: &str = r"Software\Microsoft\GameBar";
const GAME_STORE: &str = r"System\GameConfigStore";
const GRAPHICS: &str = r"Software\Microsoft\DirectX\UserGpuPreferences";
const SUGGESTIONS: &str = r"Software\Microsoft\Windows\CurrentVersion\ContentDeliveryManager";
const USUAL_MENU_DELAY: u32 = 400;

impl Tweak {
    pub const ALL: [Self; 7] =
        [Self::Animations, Self::MenuDelay, Self::Transparency, Self::Suggestions, Self::GameMode, Self::WindowedGames, Self::GameCapture];

    /// The ones this version of Windows has.
    pub fn available() -> impl Iterator<Item = Self> {
        const WINDOWS_11: u32 = 22000;
        let version = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion");
        let build: String = version.and_then(|key| key.get_value("CurrentBuildNumber")).unwrap_or_default();
        let is_new = build.parse().is_ok_and(|b: u32| b >= WINDOWS_11);
        Self::ALL.into_iter().filter(move |t| is_new || *t != Self::WindowedGames)
    }

    /// The position that makes the PC faster.
    pub fn fast(self) -> bool {
        matches!(self, Self::GameMode | Self::WindowedGames)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Animations => "Window animations",
            Self::MenuDelay => "Menu delay",
            Self::Transparency => "Transparency effects",
            Self::Suggestions => "Tips and suggested apps",
            Self::GameMode => "Game Mode",
            Self::WindowedGames => "Optimizations for windowed games",
            Self::GameCapture => "Game capture (Xbox Game Bar)",
        }
    }

    pub fn detail(self) -> &'static str {
        match self {
            Self::Animations => "Turn off to make windows open and minimize instantly.",
            Self::MenuDelay => "Turn off to open submenus straight away instead of after a short wait.",
            Self::Transparency => "Turn off to take a little work off the graphics card. Helps most on older PCs.",
            Self::Suggestions => "Turn off to stop Windows from showing tips and adding suggested apps by itself.",
            Self::GameMode => "Best left on. Holds back Windows updates and background work while you play.",
            Self::WindowedGames => "Best left on. Games in a window respond faster. Restart a game to notice it.",
            Self::GameCapture => "Turn off if you never record games. Can improve frame rates.",
        }
    }

    pub fn read(self) -> bool {
        match self {
            Self::Animations => animations_on(),
            Self::MenuDelay => menu_delay() > 0,
            Self::Transparency => read_number(PERSONALIZE, "EnableTransparency", 1) != 0,
            Self::Suggestions => ["SilentInstalledAppsEnabled", "SubscribedContent-338389Enabled"].iter().any(|n| read_number(SUGGESTIONS, n, 1) != 0),
            Self::GameMode => read_number(GAME_BAR, "AutoGameModeEnabled", 1) != 0,
            Self::WindowedGames => graphics_options().split(';').any(|o| o.trim() == "SwapEffectUpgradeEnable=1"),
            Self::GameCapture => read_number(GAME_DVR, "AppCaptureEnabled", 1) != 0 && read_number(GAME_STORE, "GameDVR_Enabled", 1) != 0,
        }
    }

    pub fn write(self, on: bool) -> Result<(), String> {
        let store = |path, name| write_number(path, name, on as u32).map_err(|e| e.to_string());
        match self {
            // SAFETY: this setting takes its value in place of a pointer.
            Self::Animations => unsafe {
                let value = on.then_some(std::ptr::without_provenance_mut(1));
                SystemParametersInfoW(SPI_SETCLIENTAREAANIMATION, 0, value, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE).map_err(|e| e.message())
            },
            // SAFETY: this setting takes its value in place of a size, and no pointer.
            Self::MenuDelay => unsafe {
                let value = match (on, menu_delay()) {
                    (false, _) => 0,
                    (true, 0) => USUAL_MENU_DELAY,
                    (true, own) => own,
                };
                SystemParametersInfoW(SPI_SETMENUSHOWDELAY, value, None, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE).map_err(|e| e.message())
            },
            Self::Suggestions => {
                store(SUGGESTIONS, "SilentInstalledAppsEnabled")?;
                store(SUGGESTIONS, "SubscribedContent-338389Enabled")
            }
            Self::Transparency => {
                store(PERSONALIZE, "EnableTransparency")?;
                let area = HSTRING::from("ImmersiveColorSet");
                // Tells the taskbar and open windows to pick up the change without signing out.
                // SAFETY: the string outlives the call, which waits for the answers.
                unsafe { SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(0), LPARAM(area.as_ptr() as isize), SMTO_ABORTIFHUNG, 200, None); }
                Ok(())
            }
            Self::GameMode => store(GAME_BAR, "AutoGameModeEnabled"),
            Self::WindowedGames => {
                let options = with_option(&graphics_options(), "SwapEffectUpgradeEnable", on);
                let key = RegKey::predef(HKEY_CURRENT_USER).create_subkey(GRAPHICS);
                key.and_then(|(key, _)| key.set_value(GRAPHICS_OPTIONS, &options)).map_err(|e| e.to_string())
            }
            Self::GameCapture => {
                store(GAME_DVR, "AppCaptureEnabled")?;
                store(GAME_STORE, "GameDVR_Enabled")
            }
        }
    }
}

/// Several graphics settings share one line of text: Name=1;Other=0;
const GRAPHICS_OPTIONS: &str = "DirectXUserGlobalSettings";

fn graphics_options() -> String {
    RegKey::predef(HKEY_CURRENT_USER).open_subkey(GRAPHICS).and_then(|key| key.get_value(GRAPHICS_OPTIONS)).unwrap_or_default()
}

/// Changes one option in such a line and leaves the others alone.
pub fn with_option(line: &str, name: &str, on: bool) -> String {
    let others = line.split(';').map(str::trim).filter(|o| !o.is_empty() && o.split('=').next() != Some(name));
    let mut text: String = others.map(|o| format!("{o};")).collect();
    text += &format!("{name}={};", on as u8);
    text
}

/// The switches as the window uses them. Tests put harmless ones in their place.
#[derive(Clone)]
pub struct Switches {
    pub read: fn(Tweak) -> bool,
    pub write: fn(Tweak, bool) -> Result<(), String>,
    /// Holds the settings from before `speed_up`, so they can be put back, also after a restart.
    pub before: PathBuf,
}

impl Default for Switches {
    fn default() -> Self {
        let folder = win::known_folder(&FOLDERID_RoamingAppData).unwrap_or_default().join("PC Tune-Up");
        Self { read: Tweak::read, write: Tweak::write, before: folder.join("settings-before.txt") }
    }
}

impl Switches {
    /// The ones that are not in their fastest position.
    pub fn slow(&self) -> Vec<Tweak> {
        Tweak::available().filter(|t| (self.read)(*t) != t.fast()).collect()
    }

    /// The settings from before `speed_up`. Empty when there is nothing to put back.
    pub fn remembered(&self) -> Vec<(Tweak, bool)> {
        let bytes = fs::read(&self.before).unwrap_or_default();
        let known = |line: &str| {
            let (name, value) = line.split_once('=')?;
            Some((Tweak::ALL.into_iter().find(|t| format!("{t:?}") == name)?, value == "on"))
        };
        String::from_utf8_lossy(&bytes).lines().filter_map(|l| known(l.trim())).collect()
    }

    /// Puts these switches in their fastest position. Nothing changes unless the old settings could be noted first.
    pub fn speed_up(&self, tweaks: &[Tweak]) -> Result<(), String> {
        let mut before = self.remembered();
        for &tweak in tweaks {
            // Whatever was noted earlier is older, so that is what the user had before this app changed it.
            if !before.iter().any(|(t, _)| *t == tweak) {
                before.push((tweak, (self.read)(tweak)));
            }
        }
        let lines: String = before.iter().map(|(t, on)| format!("{t:?}={}\r\n", if *on { "on" } else { "off" })).collect();
        let folder = self.before.parent().map_or(Ok(()), fs::create_dir_all);
        folder.and_then(|()| fs::write(&self.before, lines)).map_err(|e| e.to_string())?;
        self.write_all(tweaks.iter().map(|t| (*t, t.fast())))
    }

    pub fn put_back(&self) -> Result<(), String> {
        self.write_all(self.remembered().into_iter())?;
        fs::remove_file(&self.before).map_err(|e| e.to_string())
    }

    /// Goes on after a failure, so one stubborn setting doesn't hold up the rest.
    fn write_all(&self, all: impl Iterator<Item = (Tweak, bool)>) -> Result<(), String> {
        let failed: Vec<String> = all.filter_map(|(t, on)| (self.write)(t, on).err().map(|why| format!("{}: {why}", t.name()))).collect();
        if failed.is_empty() { Ok(()) } else { Err(failed.join("\n")) }
    }
}

/// In thousandths of a second.
fn menu_delay() -> u32 {
    let mut delay = USUAL_MENU_DELAY;
    // SAFETY: the setting is a number, which is what the pointer leads to.
    let read = unsafe { SystemParametersInfoW(SPI_GETMENUSHOWDELAY, 0, Some((&raw mut delay).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) };
    if read.is_err() { USUAL_MENU_DELAY } else { delay }
}

pub fn animations_on() -> bool {
    let mut on = BOOL(1);
    // SAFETY: the setting is a BOOL, which is what the pointer leads to.
    let read = unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, Some((&raw mut on).cast()), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0)) };
    read.is_err() || on.as_bool()
}

pub fn windows_is_dark() -> bool {
    read_number(PERSONALIZE, "AppsUseLightTheme", 1) == 0
}

fn read_number(path: &str, name: &str, fallback: u32) -> u32 {
    RegKey::predef(HKEY_CURRENT_USER).open_subkey(path).and_then(|key| key.get_value(name)).unwrap_or(fallback)
}

fn write_number(path: &str, name: &str, value: u32) -> io::Result<()> {
    RegKey::predef(HKEY_CURRENT_USER).create_subkey(path)?.0.set_value(name, &value)
}

/// Whether a window is minimized, so nothing is measured while nobody can see it.
pub fn is_minimized(window: isize) -> bool {
    // SAFETY: asking about a window that is gone is allowed, and answers no.
    window != 0 && unsafe { IsIconic(HWND(window as *mut _)) }.as_bool()
}
