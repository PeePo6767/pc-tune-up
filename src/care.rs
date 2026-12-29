//! Bigger jobs that Windows does for its own drive, with its own tools. They need administrator rights.

use std::fs;
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::Storage::FileSystem::{CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, GetVolumeNameForVolumeMountPointW, OPEN_EXISTING};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::{
    DEVICE_SEEK_PENALTY_DESCRIPTOR, IOCTL_STORAGE_QUERY_PROPERTY, PropertyStandardQuery, STORAGE_PROPERTY_QUERY, StorageDeviceSeekPenaltyProperty,
};
use windows::Win32::System::Power::{GetPwrCapabilities, SYSTEM_POWER_CAPABILITIES};
use windows::Win32::UI::Shell::FOLDERID_Windows;
use windows::core::HSTRING;
use winreg::RegKey;
use winreg::enums::HKEY_LOCAL_MACHINE;

use crate::win::{self, Owned};

/// The state of the drive Windows is on.
#[derive(Clone, Default, Debug)]
pub struct DriveCare {
    /// Such as "C:".
    pub drive: String,
    /// None when Windows can't tell, for example in a virtual machine.
    pub solid_state: Option<bool>,
    /// The date it was last optimized, as this PC writes dates.
    pub optimized: Option<String>,
    pub can_hibernate: bool,
    /// Size of the hibernation file, or 0 when hibernation is off.
    pub hibernation: u64,
    pub has_battery: bool,
    /// Windows was upgraded and the version before it is still there.
    pub old_windows: bool,
}

impl DriveCare {
    pub fn read() -> Self {
        let drive = windows_drive();
        let root = PathBuf::from(format!("{drive}\\"));
        let mut power = SYSTEM_POWER_CAPABILITIES::default();
        // SAFETY: plain query into a local. A failed one leaves everything off.
        unsafe { let _ = GetPwrCapabilities(&mut power); }
        Self {
            solid_state: is_solid_state(&drive),
            optimized: last_optimized(&root),
            can_hibernate: power.SystemS4,
            hibernation: file_size(&root, "hiberfil.sys"),
            has_battery: power.SystemBatteriesPresent,
            old_windows: root.join("Windows.old").is_dir(),
            drive,
        }
    }
}

pub(crate) fn windows_drive() -> String {
    let windows = win::known_folder(&FOLDERID_Windows).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    windows.to_string_lossy().chars().take(2).collect()
}

/// Windows never lets go of this file, so its size comes from the folder it is in.
fn file_size(folder: &Path, name: &str) -> u64 {
    let files = fs::read_dir(folder).into_iter().flatten().flatten();
    files.filter(|f| f.file_name().eq_ignore_ascii_case(name)).filter_map(|f| f.metadata().ok()).map(|m| m.len()).next().unwrap_or(0)
}

/// A hard disk has to move its head to reach a file. A solid-state drive does not.
pub(crate) fn is_solid_state(drive: &str) -> Option<bool> {
    let query = STORAGE_PROPERTY_QUERY { PropertyId: StorageDeviceSeekPenaltyProperty, QueryType: PropertyStandardQuery, ..Default::default() };
    // Windows fills in the last field with one byte, so read it as plain memory first.
    let mut answer = [0u32; size_of::<DEVICE_SEEK_PENALTY_DESCRIPTOR>().div_ceil(4)];
    let mut length = 0;
    // SAFETY: both buffers are as long as they say. Asking needs no right to read the drive itself.
    unsafe {
        let share = FILE_SHARE_READ | FILE_SHARE_WRITE;
        let volume = CreateFileW(&HSTRING::from(format!(r"\\.\{drive}")), 0, share, None, OPEN_EXISTING, FILE_FLAGS_AND_ATTRIBUTES(0), None);
        let volume = Owned(volume.ok()?);
        DeviceIoControl(
            volume.0, IOCTL_STORAGE_QUERY_PROPERTY, Some((&raw const query).cast()), size_of_val(&query) as u32,
            Some(answer.as_mut_ptr().cast()), size_of_val(&answer) as u32, Some(&mut length), None,
        ).ok()?;
    }
    (length as usize >= size_of::<DEVICE_SEEK_PENALTY_DESCRIPTOR>()).then_some(answer[2] & 0xFF == 0)
}

/// Windows keeps the date of the last run, by hand or by itself, next to its other notes on each drive.
fn last_optimized(root: &Path) -> Option<String> {
    let mut volume = [0u16; 64];
    // SAFETY: the buffer is as long as it says.
    unsafe { GetVolumeNameForVolumeMountPointW(&HSTRING::from(root), &mut volume) }.ok()?;
    let volume = win::text(&volume);
    let name = volume.trim_start_matches(r"\\?\").trim_end_matches('\\');
    let key = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(format!(r"SOFTWARE\Microsoft\Dfrg\Statistics\{name}")).ok()?;
    let bytes = key.get_raw_value("LastRunTime").ok()?.bytes;
    let part = |i: usize| bytes.get(i * 2..i * 2 + 2).map(|b| u16::from_le_bytes([b[0], b[1]]));
    let date = SYSTEMTIME { wYear: part(0)?, wMonth: part(1)?, wDay: part(3)?, ..Default::default() };
    Some(win::date_text(&date)).filter(|text| date.wYear > 1601 && !text.is_empty())
}

pub const CARE: &str = "--care";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Job {
    Optimize,
    RemoveOldUpdates,
    HibernationOff,
    HibernationOn,
    /// The graphics card plans its own work, from the next restart on.
    SchedulingOn,
    SchedulingOff,
    RestartSound,
    RestartBluetooth,
}

impl Job {
    pub const ALL: [Self; 8] = [
        Self::Optimize, Self::RemoveOldUpdates, Self::HibernationOff, Self::HibernationOn, Self::SchedulingOn, Self::SchedulingOff,
        Self::RestartSound, Self::RestartBluetooth,
    ];

    /// How the app names this job to its administrator copy.
    pub fn word(self) -> &'static str {
        match self {
            Self::Optimize => "optimize",
            Self::RemoveOldUpdates => "remove-old-updates",
            Self::HibernationOff => "hibernation-off",
            Self::HibernationOn => "hibernation-on",
            Self::SchedulingOn => "scheduling-on",
            Self::SchedulingOff => "scheduling-off",
            Self::RestartSound => "restart-sound",
            Self::RestartBluetooth => "restart-bluetooth",
        }
    }

    /// The Windows tools that do it, one after the other, and what to pass along. Only the last one has to work out.
    pub fn commands(self, drive: &str) -> Vec<(&'static str, Vec<String>)> {
        // The same value that the Windows settings change.
        let scheduling = |value| vec!["add", r"HKLM\SYSTEM\CurrentControlSet\Control\GraphicsDrivers", "/v", "HwSchMode", "/t", "REG_DWORD", "/d", value, "/f"];
        // Stopping fails when the service isn't running, which is fine. "/y" also stops what depends on it.
        let restart = |service| vec![("net.exe", vec!["stop", service, "/y"]), ("net.exe", vec!["start", service])];
        let steps = match self {
            // Picks what suits the drive: TRIM for solid-state drives, defragmenting for hard disks.
            Self::Optimize => vec![("defrag.exe", vec![drive, "/O"])],
            Self::RemoveOldUpdates => vec![("Dism.exe", vec!["/Online", "/Cleanup-Image", "/StartComponentCleanup"])],
            Self::HibernationOff => vec![("powercfg.exe", vec!["/hibernate", "off"])],
            Self::HibernationOn => vec![("powercfg.exe", vec!["/hibernate", "on"])],
            Self::SchedulingOn => vec![("reg.exe", scheduling("2"))],
            Self::SchedulingOff => vec![("reg.exe", scheduling("1"))],
            Self::RestartSound => restart("Audiosrv"),
            Self::RestartBluetooth => restart("bthserv"),
        };
        steps.into_iter().map(|(tool, arguments)| (tool, arguments.into_iter().map(String::from).collect())).collect()
    }
}

/// Does the job and waits for it. Windows asks for permission unless the app already runs as administrator.
/// Returns false when the user said no to that prompt.
pub fn run(job: Job) -> Result<bool, String> {
    let arguments = [job.word().to_owned()];
    match win::as_admin(CARE, &arguments, run_from_arguments)? {
        None => Ok(false),
        Some(0) => Ok(true),
        Some(code) => Err(format!("The Windows tool for this stopped with code {code}.")),
    }
}

/// Runs in the administrator copy of the app: --care job.
/// Returns 0 when done, 2 when the arguments make no sense, or else what the Windows tool returned.
pub fn run_from_arguments(arguments: &[String]) -> i32 {
    let [word] = arguments else { return 2 };
    let Some(job) = Job::ALL.into_iter().find(|j| j.word() == word) else { return 2 };
    const DONE_AFTER_RESTART: i32 = 3010;
    // Every step runs, one after the other, and the last one says how it went.
    let mut last = None;
    for (tool, arguments) in job.commands(&windows_drive()) {
        last = win::run_tool(tool, &arguments);
    }
    match last {
        Some(DONE_AFTER_RESTART) => 0,
        Some(code) => code,
        None => 1,
    }
}
