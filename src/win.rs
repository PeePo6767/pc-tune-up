//! Windows calls used in more than one place.

use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use windows::Win32::Foundation::{CloseHandle, ERROR_CANCELLED, FILETIME, HANDLE, HLOCAL, HWND, LPARAM, LocalFree, SYSTEMTIME, WAIT_OBJECT_0, WPARAM};
use windows::Win32::Globalization::{DATE_SHORTDATE, GetDateFormatEx};
use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use windows::Win32::Storage::FileSystem::{FileTimeToLocalFileTime, GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree};
use windows::Win32::System::Threading::{GetCurrentProcess, GetExitCodeProcess, INFINITE, OpenProcessToken, WaitForSingleObject};
use windows::Win32::System::Time::FileTimeToSystemTime;
use windows::Win32::UI::Shell::{
    FOLDERID_RoamingAppData, FOLDERID_System, FOLDERID_Windows, FOS_DONTADDTORECENT, FOS_FILEMUSTEXIST, FOS_FORCEFILESYSTEM, FileOpenDialog,
    IFileOpenDialog, KF_FLAG_DONT_VERIFY, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, SHGetKnownFolderPath, SIGDN_FILESYSPATH, ShellExecuteExW,
};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, ICON_BIG, ICON_SMALL, IMAGE_ICON, LR_SHARED, LoadImageW, MB_ICONERROR, MB_OK, MessageBoxW, SM_CXICON, SM_CXSMICON,
    SW_SHOWNORMAL, SendMessageW, WM_SETICON,
};
use windows::core::{GUID, HSTRING, PCWSTR, w};

/// Closes the handle when it goes out of scope.
pub struct Owned(pub HANDLE);

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: the handle came from Windows and is closed only here.
        unsafe { let _ = CloseHandle(self.0); }
    }
}

/// Frees memory that Windows handed out with LocalAlloc.
pub struct LocalMemory(pub *mut core::ffi::c_void);

impl Drop for LocalMemory {
    fn drop(&mut self) {
        // SAFETY: the pointer came from Windows and is freed only here.
        unsafe { LocalFree(Some(HLOCAL(self.0))); }
    }
}

/// Text from a buffer, up to the first zero.
pub fn text(buffer: &[u16]) -> String {
    let end = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
    String::from_utf16_lossy(&buffer[..end])
}

pub fn known_folder(id: &GUID) -> Option<PathBuf> {
    // SAFETY: Windows allocates the string, and it is freed after copying.
    unsafe {
        let raw = SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY, None).ok()?;
        let path = PathBuf::from(OsString::from_wide(raw.as_wide()));
        CoTaskMemFree(Some(raw.0 as *const _));
        (!path.as_os_str().is_empty()).then_some(path)
    }
}

/// Where this app keeps its own notes.
pub fn own_folder() -> PathBuf {
    known_folder(&FOLDERID_RoamingAppData).unwrap_or_default().join("PC Tune-Up")
}

/// The time now, in the 100-nanosecond steps since 1601 that Windows uses for files.
pub fn now() -> u64 {
    const UNIX_EPOCH_IN_FILETIME: u64 = 116_444_736_000_000_000;
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    UNIX_EPOCH_IN_FILETIME + (since.as_nanos() / 100) as u64
}

/// Seconds since 1970 in those same steps.
pub fn from_unix(seconds: u64) -> u64 {
    (seconds + 11_644_473_600) * 10_000_000
}

/// Whether a program belongs to Windows itself.
pub fn is_in_windows(program: &Path) -> bool {
    let windows = known_folder(&FOLDERID_Windows).unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    program.to_string_lossy().to_lowercase().starts_with(&format!("{}\\", windows.to_string_lossy().to_lowercase()))
}

/// Lets the user choose a program. Returns None when they change their mind.
pub fn pick_program(window: isize) -> Option<PathBuf> {
    // SAFETY: standard dialog, used on this thread only. The strings outlive the calls, and Windows' own is freed after copying.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        dialog.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: w!("Programs"), pszSpec: w!("*.exe;*.lnk") }]).ok()?;
        dialog.SetTitle(w!("Choose the program of the game")).ok()?;
        dialog.SetOptions(dialog.GetOptions().ok()? | FOS_FILEMUSTEXIST | FOS_FORCEFILESYSTEM | FOS_DONTADDTORECENT).ok()?;
        dialog.Show((window != 0).then_some(HWND(window as *mut _))).ok()?;
        let raw = dialog.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = PathBuf::from(OsString::from_wide(raw.as_wide()));
        CoTaskMemFree(Some(raw.0 as *const _));
        Some(path)
    }
}

pub const FILETIME_PER_DAY: u64 = 24 * 60 * 60 * 10_000_000;

/// A date the way this PC writes them.
pub fn short_date(filetime: u64) -> String {
    let utc = FILETIME { dwLowDateTime: filetime as u32, dwHighDateTime: (filetime >> 32) as u32 };
    let (mut local, mut parts) = (FILETIME::default(), SYSTEMTIME::default());
    // SAFETY: every pointer is to a local that outlives the call.
    let known = unsafe { FileTimeToLocalFileTime(&utc, &mut local).is_ok() && FileTimeToSystemTime(&local, &mut parts).is_ok() };
    if known { date_text(&parts) } else { String::new() }
}

/// Year, month and day in one number, such as 20261224.
pub fn date_number(filetime: u64) -> Option<u32> {
    let utc = FILETIME { dwLowDateTime: filetime as u32, dwHighDateTime: (filetime >> 32) as u32 };
    let mut parts = SYSTEMTIME::default();
    // SAFETY: both pointers are to locals that outlive the call.
    unsafe { FileTimeToSystemTime(&utc, &mut parts) }.ok()?;
    Some(u32::from(parts.wYear) * 10_000 + u32::from(parts.wMonth) * 100 + u32::from(parts.wDay))
}

/// The same for a date in parts. Empty when there is no such day.
pub fn date_text(parts: &SYSTEMTIME) -> String {
    let mut buffer = [0u16; 80];
    // SAFETY: every pointer is to a local that outlives the call.
    unsafe { GetDateFormatEx(PCWSTR::null(), DATE_SHORTDATE, Some(parts), PCWSTR::null(), Some(&mut buffer), PCWSTR::null()); }
    text(&buffer)
}

/// What a program says about itself.
#[derive(Default)]
pub struct About {
    pub description: Option<String>,
    pub company: Option<String>,
}

pub fn about(path: &Path) -> About {
    let name = HSTRING::from(path);
    // SAFETY: the buffer has the size Windows asked for, and lives until the strings are copied.
    unsafe {
        let size = GetFileVersionInfoSizeW(&name, None);
        if size == 0 {
            return About::default();
        }
        let mut data = vec![0u8; size as usize];
        if GetFileVersionInfoW(&name, None, size, data.as_mut_ptr().cast()).is_err() {
            return About::default();
        }
        // The strings sit under the language the program was made in.
        let mut languages = Vec::new();
        let (mut at, mut length) = (std::ptr::null_mut(), 0u32);
        if VerQueryValueW(data.as_ptr().cast(), w!("\\VarFileInfo\\Translation"), &mut at, &mut length).as_bool() && !at.is_null() {
            for i in 0..length as usize / 4 {
                let pair = at.cast::<[u16; 2]>().add(i).read_unaligned();
                languages.push(format!("{:04x}{:04x}", pair[0], pair[1]));
            }
        }
        languages.extend(["040904b0", "040904e4", "04090000"].map(String::from));

        let read = |field: &str| {
            languages.iter().find_map(|language| {
                let (mut at, mut length) = (std::ptr::null_mut(), 0u32);
                let query = HSTRING::from(format!("\\StringFileInfo\\{language}\\{field}"));
                if !VerQueryValueW(data.as_ptr().cast(), &query, &mut at, &mut length).as_bool() || at.is_null() || length == 0 {
                    return None;
                }
                let value = text(std::slice::from_raw_parts(at.cast::<u16>(), length as usize)).trim().to_owned();
                (!value.is_empty()).then_some(value)
            })
        };
        About { description: read("FileDescription"), company: read("CompanyName") }
    }
}

pub fn is_elevated() -> bool {
    // SAFETY: plain queries about this process, into locals of the right size.
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let token = Owned(token);
        let mut elevation = TOKEN_ELEVATION::default();
        let mut size = 0;
        GetTokenInformation(token.0, TokenElevation, Some((&raw mut elevation).cast()), size_of::<TOKEN_ELEVATION>() as u32, &mut size).is_ok()
            && elevation.TokenIsElevated != 0
    }
}

pub enum Started {
    Yes(Option<Owned>),
    /// The user said no to the Windows prompt.
    Refused,
}

fn start(verb: PCWSTR, file: &str, arguments: &str, folder: &str) -> Result<Started, String> {
    let (file, arguments, folder) = (HSTRING::from(file), HSTRING::from(arguments), HSTRING::from(folder));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: verb,
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(arguments.as_ptr()),
        lpDirectory: PCWSTR(folder.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    // SAFETY: the strings outlive the call.
    match unsafe { ShellExecuteExW(&mut info) } {
        Ok(()) => Ok(Started::Yes((!info.hProcess.is_invalid()).then(|| Owned(info.hProcess)))),
        Err(e) if e.code() == ERROR_CANCELLED.to_hresult() => Ok(Started::Refused),
        Err(e) => Err(e.message()),
    }
}

/// Opens a file, program or settings page the way double-clicking would.
pub fn open(file: &str, arguments: &str) -> Result<(), String> {
    start(PCWSTR::null(), file, arguments, "").map(|_| ())
}

/// The same for a program that expects to run in its own folder, as games do.
pub fn open_at_home(file: &str, arguments: &str) -> Result<(), String> {
    let folder = Path::new(file).parent().filter(|f| f.is_dir()).map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
    start(PCWSTR::null(), file, arguments, &folder).map(|_| ())
}

/// The same, for a program whose end matters.
pub fn start_program(file: &str, arguments: &str) -> Result<Started, String> {
    start(PCWSTR::null(), file, arguments, "")
}

/// Starts this app again with administrator rights. Windows asks the user first.
pub fn start_as_admin(arguments: &str) -> Result<Started, String> {
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    start(w!("runas"), &me.to_string_lossy(), arguments, "")
}

/// Makes one change that needs administrator rights: `here` when the app has them, or else in a copy of the app
/// that gets `flag` and the arguments, and exits when done. Returns the exit code, or None when the user said no.
pub fn as_admin(flag: &str, arguments: &[String], here: fn(&[String]) -> i32) -> Result<Option<i32>, String> {
    if is_elevated() {
        return Ok(Some(here(arguments)));
    }
    Ok(match start_as_admin(&format!("{flag} {}", arguments.iter().map(|a| quoted(a)).collect::<Vec<_>>().join(" ")))? {
        Started::Refused => None,
        Started::Yes(process) => Some(process.map_or(-1, |p| wait(&p) as i32)),
    })
}

/// Arguments must not contain quotes or end in a backslash when they have spaces.
fn quoted(argument: &str) -> String {
    if argument.contains(' ') { format!("\"{argument}\"") } else { argument.to_owned() }
}

/// Runs a tool that comes with Windows, without a window. Returns its exit code, or None if it could not run.
pub fn run_tool(name: &str, arguments: &[String]) -> Option<i32> {
    const NO_WINDOW: u32 = 0x0800_0000;
    let tool = known_folder(&FOLDERID_System)?.join(name);
    Command::new(tool).args(arguments).creation_flags(NO_WINDOW).output().ok()?.status.code()
}

/// Whether the program ends within the given time.
pub fn ends_within(process: &Owned, milliseconds: u32) -> bool {
    // SAFETY: the handle is open for as long as `process` lives.
    unsafe { WaitForSingleObject(process.0, milliseconds) == WAIT_OBJECT_0 }
}

/// Waits for a program to end and returns its exit code.
fn wait(process: &Owned) -> u32 {
    let mut code = u32::MAX;
    // SAFETY: the handle is open for as long as `process` lives.
    unsafe {
        WaitForSingleObject(process.0, INFINITE);
        let _ = GetExitCodeProcess(process.0, &mut code);
    }
    code
}

/// For the rare case where the window itself can't show a message.
pub fn message_box(message: &str) {
    // SAFETY: the string outlives the call, which returns when the user closes the box.
    unsafe { MessageBoxW(Some(HWND::default()), &HSTRING::from(message), w!("PC Tune-Up"), MB_OK | MB_ICONERROR); }
}

/// Shows the program's own icon in the title bar, at the exact sizes Windows asks for.
pub fn set_window_icon(window: isize) {
    const ICON_RESOURCE: PCWSTR = PCWSTR(std::ptr::without_provenance(1)); // the number the icon has inside the program file
    // SAFETY: the window belongs to this app. Shared icons stay loaded and need no cleaning up.
    unsafe {
        let Ok(program) = GetModuleHandleW(None) else { return };
        for (kind, metric) in [(ICON_BIG, SM_CXICON), (ICON_SMALL, SM_CXSMICON)] {
            let side = GetSystemMetrics(metric);
            if let Ok(icon) = LoadImageW(Some(program.into()), ICON_RESOURCE, IMAGE_ICON, side, side, LR_SHARED) {
                SendMessageW(HWND(window as *mut _), WM_SETICON, Some(WPARAM(kind as usize)), Some(LPARAM(icon.0 as isize)));
            }
        }
    }
}
