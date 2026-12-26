//! The graphics cards, how old their driver is, and what else in Windows decides how fast a game runs.

use windows::Wdk::Graphics::Direct3D::{
    D3DKMT_ADAPTERINFO, D3DKMT_CLOSEADAPTER, D3DKMT_ENUMADAPTERS2, D3DKMT_QUERYADAPTERINFO, D3DKMTCloseAdapter, D3DKMTEnumAdapters2, D3DKMTQueryAdapterInfo,
    KMTQAITYPE_WDDM_2_7_CAPS,
};
use windows::Wdk::System::SystemInformation::{NtQuerySystemInformation, SYSTEM_INFORMATION_CLASS};
use windows::Win32::Graphics::Gdi::{DISPLAY_DEVICEW, EnumDisplayDevicesW};
use windows::Win32::UI::Input::KeyboardAndMouse::{INPUT, INPUT_0, INPUT_KEYBOARD, KEYBD_EVENT_FLAGS, KEYBDINPUT, KEYEVENTF_KEYUP, SendInput, VIRTUAL_KEY, VK_B, VK_CONTROL, VK_LWIN, VK_SHIFT};
use windows::core::PCWSTR;
use winreg::RegKey;
use winreg::enums::HKEY_LOCAL_MACHINE;

use crate::{power, win};

#[derive(Clone, Default, Debug)]
pub struct Graphics {
    pub cards: Vec<Card>,
    /// None when the card or its driver can't do it.
    pub scheduling: Option<Scheduling>,
    /// Windows checks every driver before it runs. Safer, but some games lose speed.
    pub memory_integrity: bool,
    pub on_battery: bool,
}

/// Whether the graphics card plans its own work instead of the processor.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Scheduling {
    pub now: bool,
    pub after_restart: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Card {
    pub name: String,
    pub maker: Maker,
    /// The version the way its maker writes it.
    pub driver: String,
    /// Year, month and day of the driver in one number, such as 20260917.
    pub date: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Maker {
    Nvidia,
    Amd,
    Intel,
    Other,
}

impl Maker {
    /// Where the maker offers its drivers.
    pub fn page(self) -> Option<&'static str> {
        match self {
            Self::Nvidia => Some("https://www.nvidia.com/en-us/drivers/"),
            Self::Amd => Some("https://www.amd.com/en/support/download/drivers.html"),
            Self::Intel => Some("https://www.intel.com/content/www/us/en/download-center/home.html"),
            Self::Other => None,
        }
    }
}

impl Card {
    /// Reads what Windows notes about a driver. None for screens that only exist in software.
    pub fn from_notes(name: &str, device: &str, version: &str, date: &str) -> Option<Self> {
        let device = device.to_lowercase();
        let maker = match device.split_once(r"pci\ven_")?.1.get(..4)? {
            "10de" => Maker::Nvidia,
            "1002" | "1022" => Maker::Amd,
            "8086" => Maker::Intel,
            _ => Maker::Other,
        };
        let digits: String = version.chars().filter(char::is_ascii_digit).collect();
        // NVIDIA's own number is hidden in the last five digits: 32.0.16.1714 is 617.14.
        let driver = match maker {
            Maker::Nvidia if digits.len() > 5 => {
                let own = &digits[digits.len() - 5..];
                format!("{}.{}", &own[..3], &own[3..])
            }
            _ => version.into(),
        };
        let parts: Vec<u32> = date.split('-').filter_map(|p| p.parse().ok()).collect();
        let date = if let [month, day, year] = parts[..] { Some(year * 10_000 + month * 100 + day) } else { None };
        Some(Self { name: name.into(), maker, driver, date })
    }

    /// Whole months between the driver and `today`, both as year, month and day in one number.
    pub fn driver_age(&self, today: u32) -> Option<u32> {
        let months = |date: u32| date / 10_000 * 12 + date / 100 % 100;
        let date = self.date?;
        Some(months(today).checked_sub(months(date))? - (today % 100 < date % 100 && months(today) > months(date)) as u32)
    }
}

impl Graphics {
    pub fn read() -> Self {
        Self { cards: cards(), scheduling: scheduling(), memory_integrity: memory_integrity(), on_battery: power::is_on_battery() }
    }
}

fn cards() -> Vec<Card> {
    // The notes also keep cards that are gone, so ask which ones are here.
    let mut here = Vec::new();
    for index in 0.. {
        let mut device = DISPLAY_DEVICEW { cb: size_of::<DISPLAY_DEVICEW>() as u32, ..Default::default() };
        // SAFETY: the struct is a local with its size filled in.
        if !unsafe { EnumDisplayDevicesW(PCWSTR::null(), index, &mut device, 0) }.as_bool() {
            break;
        }
        here.push(win::text(&device.DeviceString));
    }
    const NOTES: &str = r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";
    let Ok(notes) = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(NOTES) else { return Vec::new() };
    let mut cards: Vec<Card> = Vec::new();
    for key in notes.enum_keys().flatten().filter_map(|name| notes.open_subkey(name).ok()) {
        let field = |name| key.get_value::<String, _>(name).unwrap_or_default();
        let card = Card::from_notes(&field("DriverDesc"), &field("MatchingDeviceId"), &field("DriverVersion"), &field("DriverDate"));
        if let Some(card) = card.filter(|c| here.contains(&c.name) && !cards.contains(c)) {
            cards.push(card);
        }
    }
    cards
}

fn scheduling() -> Option<Scheduling> {
    const SUPPORTED: u32 = 1;
    const ENABLED: u32 = 2;
    let mut adapters = [D3DKMT_ADAPTERINFO::default(); 16];
    let mut list = D3DKMT_ENUMADAPTERS2 { NumAdapters: adapters.len() as u32, pAdapters: adapters.as_mut_ptr() };
    let mut found = None;
    // SAFETY: the list is as long as it says, and every adapter is closed again.
    unsafe {
        if D3DKMTEnumAdapters2(&mut list).is_err() {
            return None;
        }
        for adapter in &adapters[..(list.NumAdapters as usize).min(adapters.len())] {
            let mut answer = 0u32;
            let mut question = D3DKMT_QUERYADAPTERINFO {
                hAdapter: adapter.hAdapter, Type: KMTQAITYPE_WDDM_2_7_CAPS, pPrivateDriverData: (&raw mut answer).cast(), PrivateDriverDataSize: 4,
            };
            if D3DKMTQueryAdapterInfo(&mut question).is_ok() && answer & SUPPORTED != 0 {
                found = Some(found.unwrap_or(false) || answer & ENABLED != 0);
            }
            let _ = D3DKMTCloseAdapter(&D3DKMT_CLOSEADAPTER { hAdapter: adapter.hAdapter });
        }
    }
    let now = found?;
    let key = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(r"SYSTEM\CurrentControlSet\Control\GraphicsDrivers");
    let chosen: Option<u32> = key.and_then(|k| k.get_value("HwSchMode")).ok();
    Some(Scheduling { now, after_restart: chosen.map_or(now, |mode| mode == 2) })
}

fn memory_integrity() -> bool {
    const CODE_INTEGRITY: SYSTEM_INFORMATION_CLASS = SYSTEM_INFORMATION_CLASS(103);
    const CHECKED_BY_HYPERVISOR: u32 = 0x400;
    let mut answer = [8u32, 0]; // its own size, and then the options
    let mut length = 0;
    // SAFETY: the buffer is as long as it says.
    let status = unsafe { NtQuerySystemInformation(CODE_INTEGRITY, answer.as_mut_ptr().cast(), 8, &mut length) };
    status.is_ok() && answer[1] & CHECKED_BY_HYPERVISOR != 0
}

/// Presses Windows, Ctrl, Shift and B, which is how Windows itself restarts a graphics driver that is stuck.
pub fn restart_driver() -> Result<(), String> {
    let key = |key: VIRTUAL_KEY, up: bool| {
        let flags = if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) };
        INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: key, dwFlags: flags, ..Default::default() } } }
    };
    let keys = [VK_LWIN, VK_CONTROL, VK_SHIFT, VK_B];
    let presses: Vec<INPUT> = keys.iter().map(|k| key(*k, false)).chain(keys.iter().rev().map(|k| key(*k, true))).collect();
    // SAFETY: the list is as long as the slice says.
    let sent = unsafe { SendInput(&presses, size_of::<INPUT>() as i32) };
    if sent as usize == presses.len() { Ok(()) } else { Err("Windows did not accept the keys.".into()) }
}
