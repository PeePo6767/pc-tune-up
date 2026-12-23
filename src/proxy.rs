//! The Windows proxy setting, the user's list of proxies, and a test that a proxy really works.

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::time::Instant;
use std::{fs, io};

use windows::Win32::Foundation::{GetLastError, GlobalFree, HGLOBAL};
use windows::Win32::Networking::WinHttp::*;
use windows::Win32::Networking::WinInet::{
    INTERNET_OPTION_PER_CONNECTION_OPTION, INTERNET_OPTION_PROXY_SETTINGS_CHANGED, INTERNET_OPTION_REFRESH, INTERNET_PER_CONN,
    INTERNET_PER_CONN_AUTOCONFIG_URL, INTERNET_PER_CONN_FLAGS, INTERNET_PER_CONN_FLAGS_UI, INTERNET_PER_CONN_OPTION_LISTW,
    INTERNET_PER_CONN_OPTIONW, INTERNET_PER_CONN_OPTIONW_0, INTERNET_PER_CONN_PROXY_BYPASS, INTERNET_PER_CONN_PROXY_SERVER,
    InternetQueryOptionW, InternetSetOptionW, PROXY_TYPE_AUTO_DETECT, PROXY_TYPE_AUTO_PROXY_URL, PROXY_TYPE_DIRECT, PROXY_TYPE_PROXY,
};
use windows::Win32::UI::Shell::FOLDERID_RoamingAppData;
use windows::core::{HSTRING, PCWSTR, PWSTR};

use crate::{format, win};

#[derive(Clone, Default, PartialEq, Eq, Debug)]
pub struct ProxyState {
    pub on: bool,
    pub server: String,
    pub skip: String,
    pub script_on: bool,
    pub script_url: String,
    pub auto_detect: bool,
}

/// The proxy Windows, Chrome, Edge and most apps use, changed through the documented Windows call.
#[derive(Clone, Default)]
pub struct WindowsProxy {
    /// None is the normal connection. Tests use a made-up name, which nothing reads.
    pub connection: Option<String>,
}

fn option(id: INTERNET_PER_CONN) -> INTERNET_PER_CONN_OPTIONW {
    INTERNET_PER_CONN_OPTIONW { dwOption: id, Value: INTERNET_PER_CONN_OPTIONW_0 { pszValue: PWSTR::null() } }
}

impl WindowsProxy {
    pub fn read(&self) -> Result<ProxyState, String> {
        let ask = |flags| [flags, INTERNET_PER_CONN_PROXY_SERVER, INTERNET_PER_CONN_PROXY_BYPASS, INTERNET_PER_CONN_AUTOCONFIG_URL].map(option);
        let mut options = ask(INTERNET_PER_CONN(INTERNET_PER_CONN_FLAGS_UI));
        if self.call(&mut options, false).is_err() {
            options = ask(INTERNET_PER_CONN_FLAGS);
            self.call(&mut options, false)?;
        }
        // SAFETY: the first option holds a number, the others text that Windows allocated for us or null.
        unsafe {
            let flags = options[0].Value.dwValue;
            let [server, skip, script_url] = [1, 2, 3].map(|i| {
                let raw = options[i].Value.pszValue;
                if raw.is_null() {
                    return String::new();
                }
                let text = String::from_utf16_lossy(raw.as_wide());
                let _ = GlobalFree(Some(HGLOBAL(raw.0.cast())));
                text
            });
            Ok(ProxyState {
                on: flags & PROXY_TYPE_PROXY != 0,
                script_on: flags & PROXY_TYPE_AUTO_PROXY_URL != 0,
                auto_detect: flags & PROXY_TYPE_AUTO_DETECT != 0,
                server,
                skip,
                script_url,
            })
        }
    }

    pub fn write(&self, state: &ProxyState) -> Result<(), String> {
        let flag = |on, value| if on { value } else { 0 };
        let flags = PROXY_TYPE_DIRECT | flag(state.on, PROXY_TYPE_PROXY)
            | flag(state.script_on, PROXY_TYPE_AUTO_PROXY_URL) | flag(state.auto_detect, PROXY_TYPE_AUTO_DETECT);
        let texts = [&state.server, &state.skip, &state.script_url].map(|s| HSTRING::from(s.as_str()));
        let text = |i: usize| INTERNET_PER_CONN_OPTIONW_0 { pszValue: PWSTR(texts[i].as_ptr().cast_mut()) };
        let mut options = [
            INTERNET_PER_CONN_OPTIONW { dwOption: INTERNET_PER_CONN_FLAGS, Value: INTERNET_PER_CONN_OPTIONW_0 { dwValue: flags } },
            INTERNET_PER_CONN_OPTIONW { dwOption: INTERNET_PER_CONN_PROXY_SERVER, Value: text(0) },
            INTERNET_PER_CONN_OPTIONW { dwOption: INTERNET_PER_CONN_PROXY_BYPASS, Value: text(1) },
            INTERNET_PER_CONN_OPTIONW { dwOption: INTERNET_PER_CONN_AUTOCONFIG_URL, Value: text(2) },
        ];
        self.call(&mut options, true)?;
        // Lets running apps pick up the change without a restart.
        // SAFETY: these two options take no data.
        unsafe {
            let _ = InternetSetOptionW(None, INTERNET_OPTION_PROXY_SETTINGS_CHANGED, None, 0);
            let _ = InternetSetOptionW(None, INTERNET_OPTION_REFRESH, None, 0);
        }
        Ok(())
    }

    fn call(&self, options: &mut [INTERNET_PER_CONN_OPTIONW], write: bool) -> Result<(), String> {
        let name = self.connection.as_deref().map(HSTRING::from);
        let mut size = size_of::<INTERNET_PER_CONN_OPTION_LISTW>() as u32;
        let mut list = INTERNET_PER_CONN_OPTION_LISTW {
            dwSize: size,
            pszConnection: name.as_ref().map_or(PWSTR::null(), |n| PWSTR(n.as_ptr().cast_mut())),
            dwOptionCount: options.len() as u32,
            dwOptionError: 0,
            pOptions: options.as_mut_ptr(),
        };
        let data = (&raw mut list).cast::<c_void>();
        // SAFETY: the list, its options and the strings they point to all outlive the call.
        let done = unsafe {
            if write {
                InternetSetOptionW(None, INTERNET_OPTION_PER_CONNECTION_OPTION, Some(data), size)
            } else {
                InternetQueryOptionW(None, INTERNET_OPTION_PER_CONNECTION_OPTION, Some(data), &mut size)
            }
        };
        done.map_err(|e| e.message())
    }
}

// ---- The skip list -------------------------------------------------------------------------

/// How Windows writes "addresses on the local network".
const LOCAL_ADDRESSES: &str = "<local>";

/// The addresses in a skip list, without the local network, which this app always includes.
pub fn split_skip(text: &str) -> Vec<String> {
    let mut list: Vec<String> = Vec::new();
    for part in text.split([';', ',', ' ', '\t']).filter(|s| !s.is_empty() && *s != LOCAL_ADDRESSES) {
        if !list.iter().any(|s| s == part) {
            list.push(part.into());
        }
    }
    list
}

pub fn join_skip(addresses: &[String]) -> String {
    addresses.iter().map(String::as_str).chain([LOCAL_ADDRESSES]).collect::<Vec<_>>().join(";")
}

// ---- The user's list -----------------------------------------------------------------------

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SavedProxy {
    pub name: String,
    pub address: String,
}

/// The user's list of proxies, one per line in a text file. Passwords are never stored.
#[derive(Clone, Default)]
pub struct ProxyStore {
    file: PathBuf,
    pub items: Vec<SavedProxy>,
}

impl ProxyStore {
    pub fn open(file: &Path) -> Self {
        // Read leniently: a list edited in another program may not be clean UTF-8, and must not come out empty.
        let bytes = fs::read(file).unwrap_or_default();
        let text = String::from_utf8_lossy(&bytes);
        let items = text.trim_start_matches('\u{feff}').lines().filter_map(|line| {
            let (address, name) = line.split_once('\t').unwrap_or((line, ""));
            Some(SavedProxy { address: parse_address(address).ok()?, name: name.into() })
        });
        Self { file: file.into(), items: items.collect() }
    }

    pub fn default_file() -> PathBuf {
        win::known_folder(&FOLDERID_RoamingAppData).unwrap_or_default().join("PC Tune-Up").join("proxies.txt")
    }

    pub fn save(&self) -> io::Result<()> {
        if let Some(folder) = self.file.parent() {
            fs::create_dir_all(folder)?;
        }
        let lines: Vec<String> = self.items.iter().map(|p| format!("{}\t{}\r\n", p.address, p.name.replace(['\t', '\r', '\n'], " "))).collect();
        fs::write(&self.file, lines.concat())
    }

    pub fn contains(&self, address: &str) -> bool {
        self.items.iter().any(|p| p.address.eq_ignore_ascii_case(address))
    }
}

/// Returns "host:port", or a reason the user can act on.
pub fn parse_address(text: &str) -> Result<String, &'static str> {
    let trimmed = text.trim().trim_end_matches('/');
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("socks") {
        return Err("Windows has no full support for SOCKS proxies. Use an HTTP proxy, or set this one inside the app that needs it.");
    }
    let scheme = ["http://", "https://"].iter().find(|s| lower.starts_with(**s)).map_or(0, |s| s.len());
    let s = &trimmed[scheme..];
    if s.contains('@') || (s.split(':').count() == 4 && !s.contains('[')) {
        return Err("Leave out the user name and password. Windows can't save them here; your browser asks for them when you connect.");
    }
    const NO_PORT: &str = "Add the port after a colon, for example 192.168.1.10:8080.";
    let (host, port) = s.rsplit_once(':').filter(|(host, _)| !host.is_empty()).ok_or(NO_PORT)?;
    let port: u16 = port.parse().ok().filter(|p| *p > 0).ok_or(NO_PORT)?;
    if !is_host(host) {
        return Err("That doesn't look like a server address. Try the form 192.168.1.10:8080.");
    }
    Ok(format!("{host}:{port}"))
}

fn is_host(host: &str) -> bool {
    if let Some(v6) = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')) {
        return v6.parse::<std::net::Ipv6Addr>().is_ok();
    }
    host.len() <= 253
        && host.split('.').all(|label| {
            !label.is_empty() && label.len() <= 63 && !label.starts_with('-') && !label.ends_with('-')
                && label.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_')
        })
}

// ---- Testing -------------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct ProxyResult {
    pub works: bool,
    pub message: String,
}

/// The page Windows itself loads to see whether it is online. Its text is fixed, so a tampered reply shows.
const PLAIN_TEXT: &str = "Microsoft Connect Test";

/// Loads a page through the proxy, the way a browser would.
pub fn test_proxy(address: &str, timeout_ms: i32) -> ProxyResult {
    let secure = || load(address, true, "www.microsoft.com", "/robots.txt", timeout_ms);
    let result = |works, message: &str| ProxyResult { works, message: message.into() };
    match secure() {
        Ok((200, _)) => {
            // The first request also pays for one-off setup, so time a second one.
            let clock = Instant::now();
            if matches!(secure(), Ok((200, _))) {
                let ms = clock.elapsed().as_millis() as u64;
                return ProxyResult { works: true, message: format!("Works, loads a page in {} ms", format::number(ms)) };
            }
            return result(true, "Works, but not reliably");
        }
        Ok((407, _)) => return result(true, "Answers, but needs a sign-in. Your browser will ask"),
        Err(ERROR_WINHTTP_CANNOT_CONNECT | ERROR_WINHTTP_TIMEOUT | ERROR_WINHTTP_NAME_NOT_RESOLVED) => return result(false, "No answer"),
        Err(ERROR_WINHTTP_SECURE_FAILURE) => return result(false, "Unsafe: it tried to read secure traffic"),
        _ => {}
    }
    match load(address, false, "www.msftconnecttest.com", "/connecttest.txt", timeout_ms) {
        Ok((200, body)) if body == PLAIN_TEXT => result(false, "Can't open secure (https) sites"),
        Ok((200, _)) => result(false, "Unsafe: it changes the pages it loads"),
        _ => result(false, "Answers, but doesn't work as a proxy"),
    }
}

struct Http(*mut c_void);

impl Drop for Http {
    fn drop(&mut self) {
        // SAFETY: opened by WinHTTP and closed only here.
        unsafe { let _ = WinHttpCloseHandle(self.0); }
    }
}

impl Http {
    fn new(handle: *mut c_void) -> Result<Self, u32> {
        // SAFETY: reads this thread's last error.
        if handle.is_null() { Err(unsafe { GetLastError() }.0) } else { Ok(Self(handle)) }
    }
}

/// Returns the status and the start of the page, or a WinHTTP error code. Every call uses a new connection.
fn load(proxy: &str, secure: bool, host: &str, path: &str, timeout_ms: i32) -> Result<(u32, String), u32> {
    let failed = |e: windows::core::Error| e.code().0 as u32 & 0xFFFF;
    let (proxy, host, path) = (HSTRING::from(proxy), HSTRING::from(host), HSTRING::from(path));
    // SAFETY: the strings outlive the calls, buffers are as long as they say, and handles close in reverse order.
    unsafe {
        let session = Http::new(WinHttpOpen(PCWSTR::null(), WINHTTP_ACCESS_TYPE_NAMED_PROXY, &proxy, PCWSTR::null(), 0))?;
        WinHttpSetTimeouts(session.0, timeout_ms, timeout_ms, timeout_ms, timeout_ms).map_err(failed)?;
        let port = if secure { INTERNET_DEFAULT_HTTPS_PORT } else { INTERNET_DEFAULT_HTTP_PORT };
        let connection = Http::new(WinHttpConnect(session.0, &host, port, 0))?;
        let flags = if secure { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) };
        let request = Http::new(WinHttpOpenRequest(connection.0, windows::core::w!("GET"), &path, PCWSTR::null(), PCWSTR::null(), std::ptr::null(), flags))?;
        WinHttpSendRequest(request.0, None, None, 0, 0, 0).map_err(failed)?;
        WinHttpReceiveResponse(request.0, std::ptr::null_mut()).map_err(failed)?;

        let (mut status, mut size) = (0u32, 4u32);
        WinHttpQueryHeaders(
            request.0, WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(),
            Some((&raw mut status).cast()), &mut size, std::ptr::null_mut(),
        ).map_err(failed)?;

        let mut body = Vec::new();
        let mut buffer = [0u8; 4096];
        while body.len() < 4096 {
            let mut read = 0;
            WinHttpReadData(request.0, buffer.as_mut_ptr().cast(), buffer.len() as u32, &mut read).map_err(failed)?;
            if read == 0 {
                break;
            }
            body.extend_from_slice(&buffer[..read as usize]);
        }
        Ok((status, String::from_utf8_lossy(&body).into_owned()))
    }
}
