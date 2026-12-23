//! Power plans, and Windows settings that can be switched off for speed and back on again.

use std::io;

use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Power::{ACCESS_SCHEME, PowerEnumerate, PowerGetActiveScheme, PowerReadFriendlyName, PowerSetActiveScheme};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, GUID, HSTRING};
use winreg::RegKey;
use winreg::enums::HKEY_CURRENT_USER;

use crate::win::{self, LocalMemory};

#[derive(Clone, Debug)]
pub struct PowerPlan {
    pub id: GUID,
    pub name: String,
    pub detail: &'static str,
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
        let detail = match id {
            BALANCED => "Full speed when you need it, less heat and power when you don't. Right for most PCs.",
            HIGH => "Keeps the processor ready at higher speed. Uses more power.",
            SAVER => "Slows the PC to save energy. Avoid this if the PC feels sluggish.",
            // Ultimate Performance is usually a copy with its own id, so go by the name too.
            _ if id == ULTIMATE || name.to_lowercase().starts_with("ultimate") => {
                "Never lets hardware slow down. Runs hotter, and rarely feels faster than High performance."
            }
            _ => "Custom plan.",
        };
        plans.push(PowerPlan { id, name, detail, active: active == Some(id) });
    }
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
    Transparency,
    GameMode,
    GameCapture,
}

const PERSONALIZE: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";
const GAME_DVR: &str = r"Software\Microsoft\Windows\CurrentVersion\GameDVR";
const GAME_BAR: &str = r"Software\Microsoft\GameBar";
const GAME_STORE: &str = r"System\GameConfigStore";

impl Tweak {
    pub const ALL: [Self; 4] = [Self::Animations, Self::Transparency, Self::GameMode, Self::GameCapture];

    pub fn name(self) -> &'static str {
        match self {
            Self::Animations => "Window animations",
            Self::Transparency => "Transparency effects",
            Self::GameMode => "Game Mode",
            Self::GameCapture => "Game capture (Xbox Game Bar)",
        }
    }

    pub fn detail(self) -> &'static str {
        match self {
            Self::Animations => "Turn off to make windows open and minimize instantly.",
            Self::Transparency => "Turn off to take a little work off the graphics card. Helps most on older PCs.",
            Self::GameMode => "Best left on. Holds back Windows updates and background work while you play.",
            Self::GameCapture => "Turn off if you never record games. Can improve frame rates.",
        }
    }

    pub fn read(self) -> bool {
        match self {
            Self::Animations => animations_on(),
            Self::Transparency => read_number(PERSONALIZE, "EnableTransparency", 1) != 0,
            Self::GameMode => read_number(GAME_BAR, "AutoGameModeEnabled", 1) != 0,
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
            Self::Transparency => {
                store(PERSONALIZE, "EnableTransparency")?;
                let area = HSTRING::from("ImmersiveColorSet");
                // Tells the taskbar and open windows to pick up the change without signing out.
                // SAFETY: the string outlives the call, which waits for the answers.
                unsafe { SendMessageTimeoutW(HWND_BROADCAST, WM_SETTINGCHANGE, WPARAM(0), LPARAM(area.as_ptr() as isize), SMTO_ABORTIFHUNG, 200, None); }
                Ok(())
            }
            Self::GameMode => store(GAME_BAR, "AutoGameModeEnabled"),
            Self::GameCapture => {
                store(GAME_DVR, "AppCaptureEnabled")?;
                store(GAME_STORE, "GameDVR_Enabled")
            }
        }
    }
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
