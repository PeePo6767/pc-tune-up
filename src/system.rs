//! Memory, processor, disk and running programs.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use windows::Wdk::System::SystemInformation::{NtQuerySystemInformation, SYSTEM_INFORMATION_CLASS};
use windows::Win32::Foundation::{ERROR_INVALID_PARAMETER, FILETIME, HWND, LPARAM, STATUS_INFO_LENGTH_MISMATCH, WAIT_OBJECT_0, WPARAM};
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows::Win32::System::SystemInformation::{GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::FOLDERID_Windows;
use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GW_OWNER, GWL_EXSTYLE, GetWindow, GetWindowLongPtrW, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_CLOSE, WS_EX_TOOLWINDOW};
use windows::core::{BOOL, HSTRING, PWSTR};

use crate::win::{self, Owned};

#[derive(Clone, Default, Debug)]
pub struct Vitals {
    pub memory_total: u64,
    pub memory_free: u64,
    pub disk_total: u64,
    pub disk_free: u64,
    pub disk_name: String,
    pub uptime: Duration,
}

impl Vitals {
    pub fn memory_used_share(&self) -> f64 {
        if self.memory_total == 0 { 0.0 } else { 1.0 - self.memory_free as f64 / self.memory_total as f64 }
    }

    pub fn disk_used_share(&self) -> f64 {
        if self.disk_total == 0 { 0.0 } else { 1.0 - self.disk_free as f64 / self.disk_total as f64 }
    }

    pub fn read() -> Self {
        let mut memory = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
        let windows = win::known_folder(&FOLDERID_Windows).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        let disk_name = windows.to_string_lossy().chars().take(2).collect::<String>();
        let (mut disk_free, mut disk_total) = (0, 0);
        // SAFETY: plain queries into locals. A failed one leaves zeros, which the window shows as unknown.
        unsafe {
            let _ = GlobalMemoryStatusEx(&mut memory);
            let _ = GetDiskFreeSpaceExW(&HSTRING::from(format!("{disk_name}\\")), Some(&mut disk_free), Some(&mut disk_total), None);
            Self {
                memory_total: memory.ullTotalPhys,
                memory_free: memory.ullAvailPhys,
                disk_total,
                disk_free,
                disk_name,
                uptime: Duration::from_millis(GetTickCount64()),
            }
        }
    }
}

#[derive(Default)]
pub struct CpuMeter {
    last_idle: u64,
    last_total: u64,
}

impl CpuMeter {
    /// Share of the processor used since the previous call, 0 to 1. The first call returns 0.
    pub fn read(&mut self) -> f64 {
        let (mut idle, mut kernel, mut user) = (FILETIME::default(), FILETIME::default(), FILETIME::default());
        // SAFETY: plain query into locals.
        if unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.is_err() {
            return 0.0;
        }
        let number = |t: FILETIME| (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64;
        let (idle, total) = (number(idle), number(kernel) + number(user)); // kernel time already includes idle time
        let first = self.last_total == 0;
        let (d_idle, d_total) = (idle.saturating_sub(self.last_idle), total.saturating_sub(self.last_total));
        (self.last_idle, self.last_total) = (idle, total);
        if first || d_total == 0 { 0.0 } else { (1.0 - d_idle as f64 / d_total as f64).clamp(0.0, 1.0) }
    }
}

/// Windows reuses process ids, so the start time is needed to be sure it is still the same process.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ProcessId {
    pub pid: u32,
    pub created: i64,
}

#[derive(Clone, Default, Debug)]
pub struct RunningApp {
    /// Without ".exe".
    pub process: String,
    pub name: String,
    /// None when Windows keeps the location private.
    pub path: Option<PathBuf>,
    pub memory: u64,
    pub cpu: f64,
    pub can_close: bool,
    /// Lets everything else go first, as set by `slow_down` or by Task Manager's efficiency mode.
    pub slowed: bool,
    pub ids: Vec<ProcessId>,
}

/// Windows hides the details of these from normal programs, so their own names never load.
const KNOWN_NAMES: [(&str, &str); 10] = [
    ("msmpeng", "Microsoft Defender Antivirus"),
    ("svchost", "Windows services"),
    ("dwm", "Windows desktop display"),
    ("system", "Windows core and drivers"),
    ("registry", "Windows registry"),
    ("memory compression", "Windows memory compression"),
    ("csrss", "Windows session manager"),
    ("lsass", "Windows sign-in and security"),
    ("wmiprvse", "Windows management service"),
    ("searchindexer", "Windows Search"),
];

struct Raw {
    pid: u32,
    session: u32,
    name: String,
    created: i64,
    cpu: i64,
    memory: u64,
    priority: i32,
}

/// Every process, in one call.
fn snapshot() -> Vec<Raw> {
    const PROCESS_INFORMATION: SYSTEM_INFORMATION_CLASS = SYSTEM_INFORMATION_CLASS(5);
    let mut buffer: Vec<u64> = vec![0; 1 << 17]; // u64, so the records are aligned
    loop {
        let size = buffer.len() * 8;
        let mut needed = 0;
        // SAFETY: the buffer is as long as it says.
        let status = unsafe { NtQuerySystemInformation(PROCESS_INFORMATION, buffer.as_mut_ptr().cast(), size as u32, &mut needed) };
        if status == STATUS_INFO_LENGTH_MISMATCH {
            buffer.resize((size * 2).max(needed as usize + (1 << 16)) / 8, 0);
            continue;
        }
        if status.is_err() {
            return Vec::new();
        }
        break;
    }

    // Offsets are those of the 64-bit SYSTEM_PROCESS_INFORMATION. The app is built for 64-bit only.
    const _: () = assert!(size_of::<usize>() == 8);
    let mut list = Vec::new();
    let mut at = buffer.as_ptr().cast::<u8>();
    // SAFETY: Windows filled the buffer with records linked by their first field, and names that point into it.
    unsafe {
        loop {
            let number = |offset: usize| at.add(offset).cast::<i64>().read_unaligned();
            let pid = number(80) as u32;
            if pid != 0 { // 0 is the idle process
                let length = at.add(56).cast::<u16>().read_unaligned() as usize / 2;
                let name = at.add(64).cast::<*const u16>().read_unaligned();
                let image = if name.is_null() { "System".to_owned() } else { String::from_utf16_lossy(std::slice::from_raw_parts(name, length)) };
                let short = image.len().checked_sub(4).filter(|&n| image.is_char_boundary(n) && image[n..].eq_ignore_ascii_case(".exe"));
                list.push(Raw {
                    pid,
                    session: at.add(100).cast::<u32>().read_unaligned(),
                    name: short.map(|n| image[..n].to_owned()).unwrap_or(image),
                    created: number(32),
                    cpu: number(40) + number(48),
                    memory: number(8).max(0) as u64, // the private working set
                    priority: at.add(72).cast::<i32>().read_unaligned(),
                });
            }
            let next = at.cast::<u32>().read_unaligned();
            if next == 0 {
                return list;
            }
            at = at.add(next as usize);
        }
    }
}

/// Also true when Windows does not say, because the answer decides whether files may be deleted.
pub fn is_running(process: &str) -> bool {
    let all = snapshot();
    all.is_empty() || all.iter().any(|p| p.name.eq_ignore_ascii_case(process))
}

struct Identity {
    created: i64,
    path: Option<PathBuf>,
    description: Option<String>,
}

pub struct ProcessMonitor {
    last: HashMap<u32, (i64, i64)>, // created, processor time
    last_time: Option<Instant>,
    identities: HashMap<u32, Identity>,
    own_pid: u32,
    own_session: u32,
    windows: String,
    processors: f64,
}

impl Default for ProcessMonitor {
    fn default() -> Self {
        let own_pid = std::process::id();
        let mut own_session = u32::MAX;
        // SAFETY: plain query into a local.
        unsafe { let _ = ProcessIdToSessionId(own_pid, &mut own_session); }
        let windows = win::known_folder(&FOLDERID_Windows).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        Self {
            last: HashMap::new(),
            last_time: None,
            identities: HashMap::new(),
            own_pid,
            own_session,
            windows: format!("{}\\", windows.to_string_lossy().to_lowercase()),
            processors: std::thread::available_parallelism().map_or(1.0, |n| n.get() as f64),
        }
    }
}

impl ProcessMonitor {
    /// Every running program, with its processes added together, largest memory use first.
    /// Memory is the private working set: what Task Manager shows, and what closing the app gives back.
    pub fn read(&mut self) -> Vec<RunningApp> {
        let now = Instant::now();
        let elapsed = self.last_time.replace(now).map(|t| (now - t).as_secs_f64() * 1e7);
        let processes = snapshot();
        let mut groups: HashMap<String, RunningApp> = HashMap::new();
        let mut times = HashMap::with_capacity(processes.len());

        for p in processes {
            times.insert(p.pid, (p.created, p.cpu));
            let (own_pid, own_session) = (self.own_pid, self.own_session);
            let in_windows = |path: &PathBuf| path.to_string_lossy().to_lowercase().starts_with(&self.windows);
            let id = match self.identities.entry(p.pid) {
                std::collections::hash_map::Entry::Occupied(known) if known.get().created == p.created => known.into_mut(),
                std::collections::hash_map::Entry::Occupied(mut reused) => {
                    reused.insert(identify(p.pid, p.created));
                    reused.into_mut()
                }
                std::collections::hash_map::Entry::Vacant(new) => new.insert(identify(p.pid, p.created)),
            };
            let can_close = p.pid != own_pid && p.session == own_session && id.path.as_ref().is_some_and(|path| !in_windows(path));

            let key = p.name.to_lowercase();
            let app = groups.entry(key).or_insert_with_key(|key| {
                let known = KNOWN_NAMES.iter().find(|(process, _)| !can_close && process == key).map(|(_, name)| name.to_string());
                RunningApp {
                    name: known.or_else(|| id.description.clone()).unwrap_or_else(|| p.name.clone()),
                    process: p.name,
                    path: id.path.clone(),
                    can_close,
                    slowed: true,
                    ..Default::default()
                }
            });
            app.memory += p.memory;
            app.can_close &= can_close;
            app.slowed &= p.priority == IDLE_PRIORITY;
            app.ids.push(ProcessId { pid: p.pid, created: p.created });
            if let (Some(elapsed), Some(&(created, cpu))) = (elapsed, self.last.get(&p.pid))
                && created == p.created && elapsed > 0.0
            {
                app.cpu += ((p.cpu - cpu) as f64 / elapsed / self.processors).max(0.0);
            }
        }

        self.identities.retain(|pid, _| times.contains_key(pid));
        self.last = times;
        let mut apps: Vec<RunningApp> = groups.into_values().collect();
        for app in &mut apps {
            // Some programs choose a low priority themselves, so look for the other half of it too.
            app.slowed = app.slowed && app.can_close && app.ids.iter().any(|id| is_throttled(id.pid));
        }
        apps.sort_by(|a, b| b.memory.cmp(&a.memory).then_with(|| a.process.cmp(&b.process)));
        apps
    }
}

/// What Windows calls the lowest priority in its process list.
const IDLE_PRIORITY: i32 = 4;

fn is_throttled(pid: u32) -> bool {
    let mut state = PROCESS_POWER_THROTTLING_STATE { Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION, ..Default::default() };
    // SAFETY: the struct is a local with its version filled in.
    let read = unsafe {
        OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).map(Owned).and_then(|process| {
            GetProcessInformation(process.0, ProcessPowerThrottling, (&raw mut state).cast(), size_of_val(&state) as u32)
        })
    };
    read.is_ok() && state.StateMask & PROCESS_POWER_THROTTLING_EXECUTION_SPEED != 0
}

/// The priority each process had before it was slowed down.
pub type Priorities = Vec<(ProcessId, PROCESS_CREATION_FLAGS)>;

/// Keeps an app open but lets everything else go first: the lowest priority, on the processor's efficient cores.
/// This is what Task Manager calls efficiency mode. It ends when the app is closed, or with `full_speed`.
/// Returns the old priorities, or None when Windows refused every process.
pub fn slow_down(app: &RunningApp) -> Option<Priorities> {
    let mut before = Vec::new();
    for id in &app.ids {
        // SAFETY: the handle is open, and was checked to be the process the user chose.
        if let Opened::Yes(process) = open_same(*id, PROCESS_SET_INFORMATION) {
            let old = unsafe { GetPriorityClass(process.0) };
            if unsafe { SetPriorityClass(process.0, IDLE_PRIORITY_CLASS) }.is_ok() {
                throttle(&process, true);
                before.push((*id, PROCESS_CREATION_FLAGS(old)));
            }
        }
    }
    (!before.is_empty()).then_some(before)
}

/// Undoes `slow_down`. A process without a known old priority gets the normal one.
/// Returns false when Windows refused every process.
pub fn full_speed(app: &RunningApp, before: &Priorities) -> bool {
    let mut done = false;
    for id in &app.ids {
        if let Opened::Yes(process) = open_same(*id, PROCESS_SET_INFORMATION) {
            let old = before.iter().find(|(known, _)| known == id).map(|(_, priority)| *priority).filter(|p| p.0 != 0);
            // SAFETY: the handle is open, and was checked to be the process the user chose.
            if unsafe { SetPriorityClass(process.0, old.unwrap_or(NORMAL_PRIORITY_CLASS)) }.is_ok() {
                throttle(&process, false);
                done = true;
            }
        }
    }
    done
}

/// Windows 10 before 2017 has no such setting, and then the priority alone does the work.
fn throttle(process: &Owned, on: bool) {
    let mask = if on { PROCESS_POWER_THROTTLING_EXECUTION_SPEED } else { 0 }; // 0 leaves the choice to Windows again
    let state = PROCESS_POWER_THROTTLING_STATE { Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION, ControlMask: mask, StateMask: mask };
    // SAFETY: the struct is a local, and the handle is open.
    unsafe { let _ = SetProcessInformation(process.0, ProcessPowerThrottling, (&raw const state).cast(), size_of_val(&state) as u32); }
}

fn identify(pid: u32, created: i64) -> Identity {
    // SAFETY: the buffer is as long as it says.
    let path = unsafe {
        OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok().map(Owned).and_then(|process| {
            let mut buffer = [0u16; 1024];
            let mut size = buffer.len() as u32;
            QueryFullProcessImageNameW(process.0, PROCESS_NAME_WIN32, PWSTR(buffer.as_mut_ptr()), &mut size).ok()?;
            Some(PathBuf::from(win::text(&buffer)))
        })
    };
    let description = path.as_deref().and_then(|p| win::about(p).description);
    Identity { created, path, description }
}

/// Asks each window of an app to close, as if the user pressed X, and waits. Returns how many processes are
/// still running. With `force`, ends whatever is left, which loses unsaved work.
pub fn close(app: &RunningApp, force: bool, patience: Duration) -> usize {
    let mut open = Vec::new();
    let mut protected = 0;
    for id in &app.ids {
        match open_same(*id, if force { PROCESS_TERMINATE } else { PROCESS_ACCESS_RIGHTS(0) }) {
            Opened::Yes(process) => open.push((id.pid, process)),
            Opened::Protected => protected += 1,
            Opened::Gone => {}
        }
    }
    if force {
        for (_, process) in &open {
            // SAFETY: the handle is open, and was checked to be the process the user chose.
            unsafe { let _ = TerminateProcess(process.0, 1); }
        }
    } else {
        ask_windows_to_close(&open.iter().map(|(pid, _)| *pid).collect::<Vec<_>>());
    }
    let deadline = Instant::now() + patience;
    loop {
        // SAFETY: the handles stay open until the end of this function.
        let left = open.iter().filter(|(_, p)| unsafe { WaitForSingleObject(p.0, 0) } != WAIT_OBJECT_0).count() + protected;
        if left == 0 || Instant::now() >= deadline {
            return left;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

enum Opened {
    Yes(Owned),
    Protected,
    Gone,
}

fn open_same(id: ProcessId, extra: PROCESS_ACCESS_RIGHTS) -> Opened {
    let rights = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE | extra;
    // SAFETY: plain queries into locals.
    unsafe {
        let process = match OpenProcess(rights, false, id.pid) {
            Ok(handle) => Owned(handle),
            Err(e) if e.code() == ERROR_INVALID_PARAMETER.to_hresult() => return Opened::Gone,
            Err(_) => return Opened::Protected,
        };
        let mut times = [FILETIME::default(); 4];
        let [created, exited, kernel, user] = &mut times;
        if GetProcessTimes(process.0, created, exited, kernel, user).is_err() {
            return Opened::Protected;
        }
        let created = (created.dwHighDateTime as i64) << 32 | created.dwLowDateTime as i64;
        if created == id.created { Opened::Yes(process) } else { Opened::Gone }
    }
}

fn ask_windows_to_close(pids: &[u32]) {
    unsafe extern "system" fn each(window: HWND, pids: LPARAM) -> BOOL {
        // SAFETY: `pids` points at the slice below, which outlives the enumeration.
        unsafe {
            let pids = &*(pids.0 as *const &[u32]);
            let mut pid = 0;
            GetWindowThreadProcessId(window, Some(&mut pid));
            // Many apps have helper windows that count as visible but never show. Closing those can break the app.
            let is_helper = GetWindowLongPtrW(window, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0;
            let is_main = IsWindowVisible(window).as_bool() && !is_helper && GetWindow(window, GW_OWNER).map_or(true, |owner| owner.is_invalid());
            if is_main && pids.contains(&pid) {
                let _ = PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
        }
        true.into()
    }
    // SAFETY: the callback only runs during this call.
    unsafe { let _ = EnumWindows(Some(each), LPARAM(&raw const pids as isize)); }
}
