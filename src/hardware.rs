//! Whether the screens and the memory run at the speed they were bought for.

use windows::Win32::Graphics::Gdi::{
    DEVMODEW, DISPLAY_DEVICE_ATTACHED_TO_DESKTOP, DISPLAY_DEVICEW, DM_INTERLACED, ENUM_CURRENT_SETTINGS, ENUM_DISPLAY_SETTINGS_MODE,
    EnumDisplayDevicesW, EnumDisplaySettingsW,
};
use windows::Win32::System::SystemInformation::{FIRMWARE_TABLE_PROVIDER, GetSystemFirmwareTable};
use windows::core::{HSTRING, PCWSTR};

use crate::win;

#[derive(Clone, Default, Debug)]
pub struct Hardware {
    pub screens: Vec<Screen>,
    pub memory: Option<MemorySpeed>,
}

/// Pictures per second.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Screen {
    pub now: u32,
    /// The most it can do at the size it is set to.
    pub best: u32,
}

/// Million transfers per second, the number on the box.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct MemorySpeed {
    pub now: u32,
    pub rated: u32,
}

impl Screen {
    /// Small differences are not worth a word: 59 and 60 are the same thing to Windows.
    pub fn is_held_back(self) -> bool {
        self.best * 5 >= self.now * 6
    }
}

impl MemorySpeed {
    /// A laptop processor often runs memory one step below its rating, and nothing can be done about that.
    pub fn is_held_back(self) -> bool {
        self.rated * 5 >= self.now * 6
    }
}

impl Hardware {
    pub fn read() -> Self {
        Self { screens: screens(), memory: memory_speed(&firmware_table()) }
    }
}

/// Pictures per second of the fastest screen, as it is set now.
pub(crate) fn fastest_screen() -> u32 {
    screens().iter().map(|s| s.now).max().unwrap_or(60)
}

fn screens() -> Vec<Screen> {
    let mut list = Vec::new();
    for index in 0.. {
        let mut device = DISPLAY_DEVICEW { cb: size_of::<DISPLAY_DEVICEW>() as u32, ..Default::default() };
        // SAFETY: the struct is a local with its size filled in.
        if !unsafe { EnumDisplayDevicesW(PCWSTR::null(), index, &mut device, 0) }.as_bool() {
            break;
        }
        if device.StateFlags.contains(DISPLAY_DEVICE_ATTACHED_TO_DESKTOP) {
            list.extend(screen(&win::text(&device.DeviceName)));
        }
    }
    list
}

fn screen(device: &str) -> Option<Screen> {
    let device = HSTRING::from(device);
    let mode = |which| {
        let mut mode = DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() };
        // SAFETY: the struct is a local with its size filled in.
        unsafe { EnumDisplaySettingsW(&device, which, &mut mode) }.as_bool().then_some(mode)
    };
    let now = mode(ENUM_CURRENT_SETTINGS)?;
    let modes = (0..).map_while(|i| mode(ENUM_DISPLAY_SETTINGS_MODE(i)));
    let same_picture = |m: &DEVMODEW| {
        // SAFETY: for a screen, this field holds the display flags.
        let interlaced = unsafe { m.Anonymous2.dmDisplayFlags } & DM_INTERLACED.0 != 0;
        !interlaced && (m.dmPelsWidth, m.dmPelsHeight, m.dmBitsPerPel) == (now.dmPelsWidth, now.dmPelsHeight, now.dmBitsPerPel)
    };
    let best = modes.filter(same_picture).map(|m| m.dmDisplayFrequency).max().unwrap_or(0);
    let now = now.dmDisplayFrequency;
    (now > 1).then_some(Screen { now, best: best.max(now) }) // 0 and 1 mean "whatever the hardware does"
}

/// What the PC's firmware says about its parts.
fn firmware_table() -> Vec<u8> {
    const SMBIOS: FIRMWARE_TABLE_PROVIDER = FIRMWARE_TABLE_PROVIDER(u32::from_be_bytes(*b"RSMB"));
    const HEADER: usize = 8;
    // SAFETY: the second call gets a buffer of the size the first one asked for.
    unsafe {
        let mut table = vec![0; GetSystemFirmwareTable(SMBIOS, 0, None) as usize];
        let written = GetSystemFirmwareTable(SMBIOS, 0, Some(&mut table)) as usize;
        table.truncate(written);
        table.split_off(HEADER.min(table.len()))
    }
}

/// Reads the memory modules from the table. Mixed modules run at the speed of the slowest.
pub fn memory_speed(table: &[u8]) -> Option<MemorySpeed> {
    const MEMORY_MODULE: u8 = 17;
    let (mut now, mut rated) = (None, None);
    let mut rest = table;
    while let [kind, length, ..] = *rest {
        let length = length as usize;
        if length < 4 || length > rest.len() {
            break;
        }
        let (part, texts) = rest.split_at(length);
        let number = |at: usize| part.get(at..at + 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]) as u32);
        let lowest = |so_far: Option<u32>, speed: u32| Some(so_far.map_or(speed, |s| s.min(speed)));
        if kind == MEMORY_MODULE && number(0x0C) != 0 { // an empty slot has size 0
            let (rating, speed) = (number(0x15), number(0x20));
            if [rating, speed].iter().any(|&s| s == 0 || s == 0xFFFF) {
                return None; // the firmware doesn't know
            }
            (now, rated) = (lowest(now, speed), lowest(rated, rating));
        }
        // Each part is followed by its texts, and two zeros close it.
        let Some(end) = texts.windows(2).position(|two| two == [0, 0]) else { break };
        rest = &texts[end + 2..];
    }
    Some(MemorySpeed { now: now?, rated: rated? })
}
