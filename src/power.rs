//! Full speed for the processor while a game runs: another power plan, or Windows' own "Best performance" mode.

use std::sync::Mutex;

use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::Win32::System::Power::{GetSystemPowerStatus, PowerCreateRequest, PowerRequestDisplayRequired, PowerSetRequest, SYSTEM_POWER_STATUS};
use windows::Win32::System::Threading::{POWER_REQUEST_CONTEXT_SIMPLE_STRING, REASON_CONTEXT, REASON_CONTEXT_0};
use windows::core::{GUID, PCSTR, PWSTR, s, w};

use crate::settings::{self, BALANCED, HIGH, SAVER};
use crate::win::Owned;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PowerState {
    pub plan: GUID,
    /// The slider in the Windows settings. It only counts with the Balanced plan.
    pub mode: GUID,
}

const BEST_PERFORMANCE: GUID = GUID::from_u128(0xded574b5_45a0_4f42_8737_46345c09c238);

/// The power settings as the boost uses them. Tests put harmless ones in their place.
#[derive(Clone)]
pub struct Power {
    pub read: fn() -> Option<PowerState>,
    pub write: fn(PowerState) -> Result<(), String>,
    /// What to change these to for a game. None when nothing needs to change.
    pub faster: fn(PowerState) -> Option<PowerState>,
}

impl Default for Power {
    fn default() -> Self {
        Self {
            read,
            write,
            faster: |now| if is_on_battery() { None } else { faster(now, settings::power_plans().iter().any(|p| p.id == HIGH)) },
        }
    }
}

/// Fast plans and the user's own are left alone. Many laptops only have Balanced, and there the mode does the work.
pub fn faster(now: PowerState, has_high: bool) -> Option<PowerState> {
    let is_slow = [BALANCED, SAVER].contains(&now.plan);
    let next = if has_high { PowerState { plan: HIGH, ..now } } else { PowerState { plan: BALANCED, mode: BEST_PERFORMANCE } };
    (is_slow && next != now).then_some(next)
}

pub fn is_on_battery() -> bool {
    let mut status = SYSTEM_POWER_STATUS::default();
    // SAFETY: plain query into a local.
    unsafe { GetSystemPowerStatus(&mut status) }.is_ok() && status.ACLineStatus == 0
}

/// The wish that Windows leaves the screen on. It ends with this app, whatever happens.
static SCREEN: Mutex<Option<Wish>> = Mutex::new(None);

struct Wish(#[allow(dead_code)] Owned);

// SAFETY: a handle like this may be closed by any thread.
unsafe impl Send for Wish {}

pub fn keep_screen_on(on: bool) {
    let mut wish = SCREEN.lock().unwrap_or_else(|e| e.into_inner());
    if !on {
        *wish = None;
    } else if wish.is_none() {
        let why = REASON_CONTEXT {
            Version: 0, Flags: POWER_REQUEST_CONTEXT_SIMPLE_STRING,
            Reason: REASON_CONTEXT_0 { SimpleReasonString: PWSTR(w!("A game is running").as_ptr().cast_mut()) },
        };
        // SAFETY: Windows only reads the reason, and the handle is closed when the wish is dropped.
        unsafe {
            if let Ok(request) = PowerCreateRequest(&why).map(Owned)
                && PowerSetRequest(request.0, PowerRequestDisplayRequired).is_ok()
            {
                *wish = Some(Wish(request));
            }
        }
    }
}

fn read() -> Option<PowerState> {
    let mut mode = GUID::zeroed();
    if let Some(function) = find(s!("PowerGetActualOverlayScheme")) {
        // SAFETY: the function fills in one GUID.
        unsafe {
            let get: unsafe extern "system" fn(*mut GUID) -> u32 = std::mem::transmute(function);
            get(&mut mode);
        }
    }
    Some(PowerState { plan: settings::active_plan()?, mode })
}

fn write(state: PowerState) -> Result<(), String> {
    let now = read().ok_or("Windows did not say which power plan is on.")?;
    if now.plan != state.plan {
        settings::activate_plan(&state.plan)?;
    }
    if now.mode != state.mode {
        let function = find(s!("PowerSetActiveOverlayScheme")).ok_or("This version of Windows has no power mode.")?;
        // SAFETY: the function takes one GUID.
        let status = unsafe {
            let set: unsafe extern "system" fn(GUID) -> u32 = std::mem::transmute(function);
            set(state.mode)
        };
        if status != 0 {
            return Err(format!("Windows answered with error {status}."));
        }
    }
    Ok(())
}

/// Microsoft's own list of functions leaves these out, and Windows 10 before 2017 doesn't have them.
fn find(name: PCSTR) -> Option<unsafe extern "system" fn() -> isize> {
    // SAFETY: a library of Windows itself, which stays loaded.
    unsafe { GetProcAddress(LoadLibraryExW(w!("powrprof.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?, name) }
}
