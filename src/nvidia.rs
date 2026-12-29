//! A few settings of the NVIDIA driver, changed through NVIDIA's own library, which comes with the driver.
//! Numbers and layouts are those of NVIDIA's public NVAPI headers.

use std::ffi::c_void;
use std::mem::transmute;
use std::sync::Mutex;

use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::Win32::UI::Shell::FOLDERID_System;
use windows::core::{s, w};

use crate::{hardware, win};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Setting {
    /// Keeps the card at full speed for as long as a game runs.
    FullPower,
    /// Lets the processor prepare one picture ahead instead of up to three.
    LowLatency,
    /// The most pictures per second any game makes.
    FrameLimit,
}

impl Setting {
    fn id(self) -> u32 {
        match self {
            Self::FullPower => 0x1057_EB71,
            Self::LowLatency => 0x007B_A09E,
            Self::FrameLimit => 0x1083_5002,
        }
    }

    /// The value that puts it on.
    fn value(self) -> u32 {
        match self {
            Self::FullPower | Self::LowLatency => 1,
            Self::FrameLimit => frame_limit(hardware::fastest_screen()),
        }
    }

    fn is_on(self, value: u32) -> bool {
        match self {
            Self::FullPower | Self::LowLatency => value == 1,
            Self::FrameLimit => value != 0, // the user may have chosen a limit of their own
        }
    }
}

/// A little below what the screen can show, the way NVIDIA's own Reflex does it: 138 on a screen with 144 pictures per second.
/// At the full speed, games on a G-SYNC screen would wait for the screen, and answer later.
pub fn frame_limit(screen: u32) -> u32 {
    const MOST: u32 = 1023;
    screen.saturating_sub((screen * screen).div_ceil(3600)).clamp(30, MOST)
}

type Handle = *mut c_void;
type Text = [u16; 2048];

const NOT_ALLOWED: i32 = -137;
const NOT_SET: i32 = -160;
const NO_SUCH_PROFILE: i32 = -163;

/// What NVIDIA calls NVDRS_SETTING_V1.
#[repr(C, packed(4))]
struct Entry {
    version: u32,
    name: Text,
    id: u32,
    kind: u32,
    location: u32,
    is_predefined: u32,
    has_predefined: u32,
    predefined: [u32; 1025],
    current: [u32; 1025],
}

/// What NVIDIA calls NVDRS_PROFILE_V1.
#[repr(C, packed(4))]
struct Profile {
    version: u32,
    name: Text,
    cards: u32,
    is_predefined: u32,
    apps: u32,
    settings: u32,
}

const fn version<T>() -> u32 {
    size_of::<T>() as u32 | 1 << 16
}

/// Which part of the driver's settings to use.
#[derive(Clone, Copy)]
pub enum Scope<'a> {
    /// What counts for every game without settings of its own.
    Everything,
    /// A profile that no program uses. For tests.
    Spare(&'a str),
}

/// The driver is asked by one thread at a time.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

/// A copy of the driver's settings, as they are now.
struct Session {
    handle: Handle,
    find: unsafe extern "C" fn(u32) -> *const c_void,
}

impl Session {
    fn open() -> Option<Self> {
        // SAFETY: the library is NVIDIA's own, from the Windows folder. It stays loaded, and hands out its functions by number.
        unsafe {
            let library = LoadLibraryExW(w!("nvapi64.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
            let find: unsafe extern "C" fn(u32) -> *const c_void = transmute(GetProcAddress(library, s!("nvapi_QueryInterface"))?);
            let start = find(0x0150_E828);
            if start.is_null() || transmute::<*const c_void, unsafe extern "C" fn() -> i32>(start)() != 0 {
                return None;
            }
            let mut session = Self { handle: std::ptr::null_mut(), find };
            let create = session.function(0x0694_D52E).ok()?;
            if transmute::<*const c_void, unsafe extern "C" fn(*mut Handle) -> i32>(create)(&mut session.handle) != 0 {
                return None;
            }
            session.call(0x375D_BD6B).ok()?; // loads the settings
            Some(session)
        }
    }

    fn function(&self, number: u32) -> Result<*const c_void, i32> {
        // SAFETY: an unknown number gives a null pointer.
        let function = unsafe { (self.find)(number) };
        if function.is_null() { Err(-3) } else { Ok(function) }
    }

    /// Calls a function that needs nothing but the session.
    fn call(&self, number: u32) -> Result<(), i32> {
        // SAFETY: the caller picks a function of this shape.
        let status = unsafe { transmute::<*const c_void, unsafe extern "C" fn(Handle) -> i32>(self.function(number)?)(self.handle) };
        if status == 0 { Ok(()) } else { Err(status) }
    }

    fn save(&self) -> Result<(), i32> {
        self.call(0xFCBC_7E14)
    }

    fn profile(&self, scope: Scope) -> Result<Handle, i32> {
        let mut profile = std::ptr::null_mut();
        // SAFETY: the handle and the name are locals that outlive the call.
        let status = unsafe {
            match scope {
                Scope::Everything => {
                    let current: unsafe extern "C" fn(Handle, *mut Handle) -> i32 = transmute(self.function(0x617B_FF9F)?);
                    current(self.handle, &mut profile)
                }
                Scope::Spare(name) => {
                    let by_name: unsafe extern "C" fn(Handle, *const Text, *mut Handle) -> i32 = transmute(self.function(0x7E4A_9A0B)?);
                    by_name(self.handle, &wide(name), &mut profile)
                }
            }
        };
        if status == 0 { Ok(profile) } else { Err(status) }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            let _ = self.call(0xDAD9_CFF8);
        }
    }
}

fn wide(text: &str) -> Text {
    let mut buffer = [0; 2048];
    for (to, from) in buffer[..2047].iter_mut().zip(text.encode_utf16()) {
        *to = from;
    }
    buffer
}

/// A cheap check for the driver, without waking the card.
pub fn is_here() -> bool {
    win::known_folder(&FOLDERID_System).is_some_and(|f| f.join("nvapi64.dll").is_file())
}

/// Whether a setting is on. None when the driver can't be asked.
pub fn read(setting: Setting, scope: Scope) -> Option<bool> {
    let _alone = ONE_AT_A_TIME.lock();
    let session = Session::open()?;
    let profile = session.profile(scope).ok()?;
    let mut entry = Box::new(Entry { version: version::<Entry>(), name: [0; 2048], id: 0, kind: 0, location: 0, is_predefined: 0, has_predefined: 0, predefined: [0; 1025], current: [0; 1025] });
    // SAFETY: the entry has the layout and the version that the function expects.
    let status = unsafe {
        let get: unsafe extern "C" fn(Handle, Handle, u32, *mut Entry) -> i32 = transmute(session.function(0x73BF_8338).ok()?);
        get(session.handle, profile, setting.id(), &mut *entry)
    };
    let current = entry.current;
    match status {
        0 => Some(setting.is_on(current[0])),
        NOT_SET => Some(false),
        _ => None,
    }
}

/// Switches a setting on, or back to what NVIDIA chose for it. A game notices the next time it starts.
pub fn write(setting: Setting, on: bool, scope: Scope) -> Result<(), String> {
    let _alone = ONE_AT_A_TIME.lock();
    let session = Session::open().ok_or("The NVIDIA driver did not answer.")?;
    let change = || {
        let profile = session.profile(scope)?;
        // SAFETY: both functions get what they expect, and the entry outlives the call.
        let status = unsafe {
            if on {
                let mut entry = Box::new(Entry {
                    version: version::<Entry>(), name: [0; 2048], id: setting.id(), kind: 0, location: 0, is_predefined: 0, has_predefined: 0,
                    predefined: [0; 1025], current: [0; 1025],
                });
                entry.current = { let mut value = [0; 1025]; value[0] = setting.value(); value };
                let set: unsafe extern "C" fn(Handle, Handle, *mut Entry) -> i32 = transmute(session.function(0x577D_D202)?);
                set(session.handle, profile, &mut *entry)
            } else {
                let restore: unsafe extern "C" fn(Handle, Handle, u32) -> i32 = transmute(session.function(0x53F0_381E)?);
                restore(session.handle, profile, setting.id())
            }
        };
        match status {
            0 => session.save(),
            NOT_SET if !on => Ok(()), // it already is what NVIDIA chose
            _ => Err(status),
        }
    };
    change().map_err(explain)
}

fn explain(status: i32) -> String {
    match status {
        NOT_ALLOWED => "The NVIDIA driver only allows this to an administrator.".into(),
        _ => format!("The NVIDIA driver answered with error {status}."),
    }
}

/// Makes an empty profile that no program uses, so tests have something to change. The driver refuses names with a comma.
pub fn add_spare_profile(name: &str) -> Result<(), String> {
    let _alone = ONE_AT_A_TIME.lock();
    let session = Session::open().ok_or("The NVIDIA driver did not answer.")?;
    let make = || {
        let mut info = Box::new(Profile { version: version::<Profile>(), name: wide(name), cards: 0, is_predefined: 0, apps: 0, settings: 0 });
        let mut profile = std::ptr::null_mut();
        // SAFETY: the record has the layout and the version that the function expects.
        let status = unsafe {
            let create: unsafe extern "C" fn(Handle, *mut Profile, *mut Handle) -> i32 = transmute(session.function(0xCC17_6068)?);
            create(session.handle, &mut *info, &mut profile)
        };
        if status == 0 { session.save() } else { Err(status) }
    };
    make().map_err(explain)
}

pub fn remove_spare_profile(name: &str) -> Result<(), String> {
    let _alone = ONE_AT_A_TIME.lock();
    let session = Session::open().ok_or("The NVIDIA driver did not answer.")?;
    let remove = || {
        let profile = match session.profile(Scope::Spare(name)) {
            Err(NO_SUCH_PROFILE) => return Ok(()),
            other => other?,
        };
        // SAFETY: the profile belongs to this session.
        let status = unsafe {
            let delete: unsafe extern "C" fn(Handle, Handle) -> i32 = transmute(session.function(0x1709_3206)?);
            delete(session.handle, profile)
        };
        if status == 0 { session.save() } else { Err(status) }
    };
    remove().map_err(explain)
}

const _: () = assert!(size_of::<Entry>() == 12_320 && size_of::<Profile>() == 4_116);
