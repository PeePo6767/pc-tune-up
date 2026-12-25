//! Removes leftovers. What needs administrator rights is done by a copy of the app that checks every item again.

use std::path::{Path, PathBuf};
use std::{fs, io};

use windows::Win32::Storage::FileSystem::DELETE;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::System::Services::{
    CloseServiceHandle, ControlService, DeleteService, OpenSCManagerW, OpenServiceW, SC_HANDLE, SC_MANAGER_CONNECT, SERVICE_CONTROL_STOP, SERVICE_STATUS, SERVICE_STOP,
};
use windows::Win32::UI::Shell::{
    FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_WANTNUKEWARNING, FOFX_RECYCLEONDELETE, FileOperation, IFileOperation, IShellItem,
    SHCreateItemFromParsingName,
};
use windows::core::{BSTR, HSTRING, PCWSTR};
use winreg::enums::{KEY_READ, KEY_WRITE, REG_DWORD, REG_SZ};
use winreg::types::FromRegValue;
use winreg::{RegKey, RegValue};

use crate::apps::{Hive, InstalledApp, Places};
use crate::leftovers::{Fence, SERVICES, Trace, others, task_service, tasks};
use crate::{cleaner, win};

pub const REMOVE: &str = "--remove-leftovers";

#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct Removed {
    pub gone: usize,
    /// In use, protected, or the user said no when Windows asked for permission.
    pub left: usize,
    pub refused: bool,
    /// Where the registry entries were saved.
    pub saved: Option<PathBuf>,
}

/// Removes the traces of an app. With `keep_copy`, files go to the Recycle Bin and registry entries are saved to a file first.
pub fn remove(places: &Places, app: &InstalledApp, traces: &[Trace], keep_copy: bool) -> Result<Removed, String> {
    let others = others(places, app);
    let fence = Fence::new(places, &others);
    let allowed: Vec<Trace> = traces.iter().filter(|t| fence.allows(t)).cloned().collect();
    let mut result = Removed::default();
    if keep_copy {
        // Nothing goes before there is a copy.
        result.saved = save_copy(places, &app.name, &allowed).map_err(|e| format!("The registry entries could not be saved first, so nothing was removed. {e}"))?;
    }
    take_all(places, &allowed, keep_copy);
    let left = || allowed.iter().filter(|t| t.exists()).cloned().collect::<Vec<_>>();
    let stuck = left();
    if !stuck.is_empty() && places.whole_pc && !win::is_elevated() {
        let mut arguments = vec![if keep_copy { "keep" } else { "delete" }.to_owned(), app.source.id().to_owned()];
        // Windows takes no more than about 32,000 letters. Whatever doesn't fit turns up again in the next search.
        let mut room = 30_000;
        for argument in stuck.iter().filter_map(Trace::to_argument) {
            if argument.len() + 3 > room {
                break;
            }
            room -= argument.len() + 3;
            arguments.push(argument);
        }
        result.refused = win::as_admin(REMOVE, &arguments, run_from_arguments)?.is_none();
        tidy_up(places, &allowed);
    }
    result.left = left().len() + traces.len() - allowed.len();
    result.gone = traces.len() - result.left;
    Ok(result)
}

/// Runs in the administrator copy of the app: --remove-leftovers keep|delete app trace...
/// Returns 0 when it has tried everything, or 2 when the arguments make no sense.
pub fn run_from_arguments(arguments: &[String]) -> i32 {
    let [mode, id, traces @ ..] = arguments else { return 2 };
    let keep_copy = match mode.as_str() {
        "keep" => true,
        "delete" => false,
        _ => return 2,
    };
    let Some(traces) = traces.iter().map(|t| Trace::from_argument(t)).collect::<Option<Vec<_>>>() else { return 2 };
    let places = Places::real();
    let mut others = places.apps();
    others.retain(|app| app.source.id() != id);
    let fence = Fence::new(&places, &others);
    let allowed: Vec<Trace> = traces.into_iter().filter(|t| fence.allows(t)).collect();
    take_all(&places, &allowed, keep_copy);
    0
}

fn take_all(places: &Places, traces: &[Trace], keep_copy: bool) {
    // Services first: they hold on to files.
    let order = |t: &&Trace| match t {
        Trace::Service(_) => 0,
        Trace::Task(_) => 1,
        _ => 2,
    };
    let mut sorted: Vec<&Trace> = traces.iter().collect();
    sorted.sort_by_key(order);
    for trace in sorted {
        let _ = take(trace, keep_copy); // whether it worked shows in what still exists afterwards
    }
    tidy_up(places, traces);
}

fn take(trace: &Trace, keep_copy: bool) -> io::Result<()> {
    match trace {
        Trace::Folder(path) | Trace::File(path) if keep_copy => recycle(path).map_err(io::Error::other),
        Trace::Folder(path) => delete_folder(path),
        Trace::File(path) => delete_file(path),
        Trace::Key(hive, path) => hive.key().delete_subkey_all(path),
        Trace::Value(hive, path, name) => hive.key().open_subkey_with_flags(path, KEY_WRITE)?.delete_value(name),
        Trace::Service(name) => delete_service(name).map_err(io::Error::other),
        Trace::Task(path) => {
            let (folder, name) = path.rsplit_once('\\').unwrap_or(("", path));
            let folder = if folder.is_empty() { "\\" } else { folder };
            // SAFETY: standard automation calls on this thread.
            task_service().and_then(|service| unsafe { service.GetFolder(&BSTR::from(folder))?.DeleteTask(&BSTR::from(name), 0) }).map_err(io::Error::other)
        }
    }
}

/// Removes folders and keys that only held what is gone now, such as the maker's folder around the app's.
fn tidy_up(places: &Places, traces: &[Trace]) {
    for trace in traces.iter().filter(|t| !t.exists()) {
        match trace {
            Trace::Folder(path) | Trace::File(path) => {
                let shelves = places.folders.iter().map(|(_, f)| f).chain(places.shortcuts.iter().map(|(f, _)| f));
                if let Some(parent) = path.parent()
                    && shelves.into_iter().any(|shelf| parent.parent() == Some(shelf))
                {
                    let _ = fs::remove_dir(parent); // Windows refuses when anything is left in it
                }
            }
            Trace::Key(hive, path) => {
                if let Some((parent, _)) = path.rsplit_once('\\')
                    && places.software.iter().any(|(h, root)| h == hive && parent.rsplit_once('\\').is_some_and(|(above, _)| above.eq_ignore_ascii_case(root)))
                    && hive.key().open_subkey(parent).is_ok_and(|key| key.enum_keys().next().is_none() && key.enum_values().next().is_none())
                {
                    let _ = hive.key().delete_subkey(parent);
                }
            }
            _ => {}
        }
    }
}

// ---- Files ---------------------------------------------------------------------------------

/// Moves a file or folder to the Recycle Bin. Windows itself asks when something is too big for it.
fn recycle(path: &Path) -> windows::core::Result<()> {
    // SAFETY: standard shell objects, used on this thread only.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let work: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_INPROC_SERVER)?;
        work.SetOperationFlags(FOF_ALLOWUNDO | FOFX_RECYCLEONDELETE | FOF_NOCONFIRMATION | FOF_WANTNUKEWARNING | FOF_NOERRORUI)?;
        let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(path), None)?;
        work.DeleteItem(&item, None)?;
        work.PerformOperations()
    }
}

/// Deletes a folder for good. A link inside it is removed, and what it leads to stays.
fn delete_folder(folder: &Path) -> io::Result<()> {
    let mut problem = None;
    for entry in fs::read_dir(folder)?.flatten() {
        let path = entry.path();
        let result = entry.metadata().and_then(|info| match () {
            _ if cleaner::is_link(&info) => fs::remove_dir(&path).or_else(|_| fs::remove_file(&path)),
            _ if info.is_dir() => delete_folder(&path),
            _ => delete_file(&path),
        });
        problem = result.err().or(problem);
    }
    match problem {
        Some(problem) => Err(problem),
        None => fs::remove_dir(folder),
    }
}

fn delete_file(path: &Path) -> io::Result<()> {
    let info = fs::symlink_metadata(path)?;
    if cleaner::remove_file(path, &info) { Ok(()) } else { Err(io::ErrorKind::PermissionDenied.into()) }
}

// ---- Services ------------------------------------------------------------------------------

struct ServiceHandle(SC_HANDLE);

impl Drop for ServiceHandle {
    fn drop(&mut self) {
        // SAFETY: the handle came from Windows and is closed only here.
        unsafe { let _ = CloseServiceHandle(self.0); }
    }
}

fn delete_service(name: &str) -> windows::core::Result<()> {
    // SAFETY: the handles stay open until the end of the block, and the status is a local.
    unsafe {
        let manager = ServiceHandle(OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT)?);
        let service = ServiceHandle(OpenServiceW(manager.0, &HSTRING::from(name), SERVICE_STOP | DELETE.0)?);
        let mut status = SERVICE_STATUS::default();
        let _ = ControlService(service.0, SERVICE_CONTROL_STOP, &mut status); // fails when it is not running
        DeleteService(service.0)
    }
}

// ---- The way back --------------------------------------------------------------------------

/// Writes registry entries to a file that puts them back with a double-click, and scheduled tasks next to it.
/// Returns the folder, or None when there was nothing to save.
fn save_copy(places: &Places, app: &str, traces: &[Trace]) -> io::Result<Option<PathBuf>> {
    let mut text = String::new();
    for trace in traces.iter().filter(|t| t.exists()) {
        match trace {
            Trace::Key(hive, path) => export_key(*hive, path, &mut text)?,
            Trace::Service(name) => export_key(Hive::Machine, &format!(r"{SERVICES}\{name}"), &mut text)?,
            Trace::Value(hive, path, name) => {
                let value = hive.key().open_subkey(path)?.get_raw_value(name)?;
                text += &format!("[{}\\{path}]\r\n{}\r\n", hive.name(), value_line(name, &value));
            }
            _ => {}
        }
    }
    let wanted: Vec<&String> = traces.iter().filter_map(|t| if let Trace::Task(path) = t { Some(path) } else { None }).collect();
    let tasks: Vec<(String, String)> = if wanted.is_empty() { Vec::new() } else { tasks().into_iter().filter(|(path, _)| wanted.contains(&path)).collect() };
    if text.is_empty() && tasks.is_empty() {
        return Ok(None);
    }
    let file_name = |text: &str| text.chars().map(|c| if c.is_alphanumeric() || " .-_".contains(c) { c } else { '_' }).collect::<String>().trim().to_owned();
    let folder = places.saved.join(format!("{} {}", file_name(app), win::now() / 10_000_000));
    fs::create_dir_all(&folder)?;
    let write = |name: String, text: &str| {
        let bytes: Vec<u8> = "\u{FEFF}".encode_utf16().chain(text.encode_utf16()).flat_map(u16::to_le_bytes).collect();
        fs::write(folder.join(name), bytes)
    };
    if !text.is_empty() {
        write("Registry entries.reg".into(), &format!("Windows Registry Editor Version 5.00\r\n\r\n{text}"))?;
    }
    for (path, xml) in &tasks {
        write(format!("Task {}.xml", file_name(path.trim_start_matches('\\'))), xml)?;
    }
    Ok(Some(folder))
}

fn export_key(hive: Hive, path: &str, text: &mut String) -> io::Result<()> {
    fn export(key: &RegKey, path: &str, text: &mut String) -> io::Result<()> {
        *text += &format!("[{path}]\r\n");
        for value in key.enum_values() {
            let (name, value) = value?;
            *text += &value_line(&name, &value);
        }
        *text += "\r\n";
        for name in key.enum_keys() {
            let name = name?;
            export(&key.open_subkey_with_flags(&name, KEY_READ)?, &format!(r"{path}\{name}"), text)?;
        }
        Ok(())
    }
    export(&hive.key().open_subkey(path)?, &format!(r"{}\{path}", hive.name()), text)
}

/// One line the way regedit writes it.
fn value_line(name: &str, value: &RegValue) -> String {
    let quoted = |text: &str| format!("\"{}\"", text.replace('\\', r"\\").replace('"', "\\\""));
    let name = if name.is_empty() { "@".into() } else { quoted(name) };
    // Only plain text and numbers have a short form. Everything else is written byte by byte, so nothing gets lost.
    if value.vtype == REG_SZ
        && value.bytes.ends_with(&[0, 0])
        && let Ok(text) = String::from_reg_value(value)
        && !text.contains(char::is_control)
        && text.encode_utf16().count() * 2 + 2 == value.bytes.len()
    {
        return format!("{name}={}\r\n", quoted(&text));
    }
    if value.vtype == REG_DWORD && value.bytes.len() == 4 {
        let number = u32::from_le_bytes([value.bytes[0], value.bytes[1], value.bytes[2], value.bytes[3]]);
        return format!("{name}=dword:{number:08x}\r\n");
    }
    let bytes: Vec<String> = value.bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!("{name}=hex({:x}):{}\r\n", value.vtype.clone() as u32, bytes.join(","))
}
