//! Things the checks share: throwaway folders, registry keys and stand-in proxies.
#![allow(dead_code)] // each test file uses a part of this

use std::fs::{self, File, FileTimes, OpenOptions};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::windows::fs::{FileTimesExt, OpenOptionsExt};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use pc_tune_up::boost::Controls;
use pc_tune_up::power::Power;
use pc_tune_up::services::SpeedTest;
use pc_tune_up::speedtest::{self, Server};
use pc_tune_up::system::{ProcessMonitor, RunningApp};
use pc_tune_up::win;
use windows::Win32::UI::Shell::FOLDERID_System;
use winreg::RegKey;
use winreg::enums::HKEY_CURRENT_USER;

/// A folder that disappears at the end of the test.
pub struct Sandbox(PathBuf);

impl Sandbox {
    pub fn new(name: &str) -> Self {
        let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("sandbox-{name}-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        Self(std::path::absolute(folder).unwrap())
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    /// Makes a file of the given size and age.
    pub fn file(&self, name: &str, bytes: usize, age_days: u64) -> PathBuf {
        let path = self.path(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, vec![0; bytes]).unwrap();
        set_age(&path, age_days, age_days);
        path
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

pub const BELOW_NORMAL: u32 = 0x4000;

/// A copy of a console program under its own name, so nothing else is in its group.
pub struct Dummy {
    child: Child,
    name: String,
}

impl Dummy {
    pub fn start(sandbox: &Sandbox, name: &str) -> Self {
        let copy = sandbox.path(&format!("{name}.exe"));
        if !copy.exists() {
            fs::copy(win::known_folder(&FOLDERID_System).unwrap().join("ping.exe"), &copy).unwrap();
        }
        const NO_WINDOW: u32 = 0x0800_0000;
        let child = Command::new(&copy).args(["-n", "60", "127.0.0.1"]).creation_flags(NO_WINDOW | BELOW_NORMAL).stdout(Stdio::null()).spawn().unwrap();
        let dummy = Self { child, name: name.into() };
        std::thread::sleep(Duration::from_millis(300)); // until the console next to it is there too
        dummy
    }

    pub fn look(&self) -> RunningApp {
        ProcessMonitor::default().read().into_iter().find(|a| a.process == self.name).unwrap()
    }
}

impl Drop for Dummy {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        std::thread::sleep(Duration::from_millis(300)); // Windows can hold a program file for a moment after it ends
    }
}

/// A boost that changes nothing in Windows.
pub fn no_controls() -> Controls {
    let power = Power { read: || None, write: |_| Err("Not in a test.".into()), faster: |_| None };
    Controls { power, read_mouse: || [0; 3], write_mouse: |_| false, keep_screen_on: |_| {} }
}

/// Works for files and folders.
pub fn set_age(path: &Path, created_days: u64, modified_days: u64) {
    const BACKUP_SEMANTICS: u32 = 0x0200_0000; // needed to open a folder
    let file: File = OpenOptions::new().write(true).custom_flags(BACKUP_SEMANTICS).open(path).unwrap();
    let ago = |days: u64| SystemTime::now() - Duration::from_secs(days * 86_400);
    file.set_times(FileTimes::new().set_created(ago(created_days)).set_modified(ago(modified_days))).unwrap();
}

/// A registry key that disappears at the end of the test. Real startup entries live elsewhere.
pub struct TestKey(pub String);

impl TestKey {
    pub fn new(name: &str) -> Self {
        Self(format!(r"Software\PCTuneUpTest-{name}"))
    }

    pub fn add_startup(&self, name: &str, command: &str) {
        let (run, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(format!(r"{}\Run", self.0)).unwrap();
        run.set_value(name, &command).unwrap();
    }

    pub fn create(&self, name: &str) -> RegKey {
        RegKey::predef(HKEY_CURRENT_USER).create_subkey(format!(r"{}\{name}", self.0)).unwrap().0
    }

    pub fn open(&self, name: &str) -> RegKey {
        RegKey::predef(HKEY_CURRENT_USER).open_subkey(format!(r"{}\{name}", self.0)).unwrap()
    }
}

/// Adds a made-up app to the list in `key`. Its uninstaller only takes it off that list again.
pub fn install(sandbox: &Sandbox, key: &TestKey, name: &str, publisher: &str, folder: Option<&str>) {
    let entry = key.create(&format!(r"Microsoft\Windows\CurrentVersion\Uninstall\{name}"));
    entry.set_value("DisplayName", &name).unwrap();
    entry.set_value("Publisher", &publisher).unwrap();
    entry.set_value("UninstallString", &format!(r#"reg.exe delete "HKCU\{}\Microsoft\Windows\CurrentVersion\Uninstall\{name}" /f"#, key.0)).unwrap();
    if let Some(folder) = folder {
        sandbox.file(&format!(r"{folder}\{name}.exe"), 1000, 0);
        entry.set_value("InstallLocation", &sandbox.path(folder).to_str().unwrap()).unwrap();
    }
}

impl Drop for TestKey {
    fn drop(&mut self) {
        let _ = RegKey::predef(HKEY_CURRENT_USER).delete_subkey_all(&self.0);
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Mode {
    /// Passes everything on, as a proxy should.
    Works,
    WantsSignIn,
    /// Answers, but is not a proxy.
    NotAProxy,
}

/// A small stand-in proxy on this PC.
pub struct StandIn {
    pub address: String,
    stop: Arc<AtomicBool>,
}

impl StandIn {
    pub fn start(mode: Mode) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        std::thread::spawn(move || {
            for client in listener.incoming().flatten() {
                if stopped.load(Ordering::SeqCst) {
                    return;
                }
                std::thread::spawn(move || serve(client, mode));
            }
        });
        Self { address, stop }
    }
}

impl Drop for StandIn {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(&self.address); // wakes the listener, so it can end
    }
}

fn serve(mut client: TcpStream, mode: Mode) -> Option<()> {
    let mut head = Vec::new();
    let mut byte = [0];
    while !head.ends_with(b"\r\n\r\n") {
        client.read_exact(&mut byte).ok()?;
        head.push(byte[0]);
    }
    let reply = match mode {
        Mode::Works => "HTTP/1.1 200 OK\r\n\r\n",
        Mode::WantsSignIn => "HTTP/1.1 407 Proxy Authentication Required\r\nProxy-Authenticate: Basic realm=\"x\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        Mode::NotAProxy => "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
    };
    if mode != Mode::Works {
        return client.write_all(reply.as_bytes()).ok();
    }
    let head = String::from_utf8(head).ok()?;
    let mut server = TcpStream::connect(head.split(' ').nth(1)?).ok()?;
    client.write_all(reply.as_bytes()).ok()?;
    let (mut from_client, mut to_server) = (client.try_clone().ok()?, server.try_clone().ok()?);
    std::thread::spawn(move || std::io::copy(&mut from_client, &mut to_server));
    std::io::copy(&mut server, &mut client).ok()?;
    client.shutdown(std::net::Shutdown::Both).ok()
}

/// An address nothing listens on.
pub fn dead_address() -> String {
    TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().to_string()
}

/// A stand-in for the servers of the speed test, on this PC. It holds back a little, so its speed is known.
pub struct SpeedServer {
    pub at: Server,
    /// How many bytes went out and came in.
    pub sent: Arc<AtomicU64>,
    pub received: Arc<AtomicU64>,
    stop: Arc<AtomicBool>,
}

impl SpeedServer {
    /// The speed test of the app, but with this server.
    pub fn test(&self) -> SpeedTest {
        let at = self.at.clone();
        Arc::new(move |stop, progress| speedtest::measure(&at, stop, progress))
    }

    pub fn start(seconds: f64) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = Server { host: "127.0.0.1".into(), port: listener.local_addr().unwrap().port(), secure: false, ping: "127.0.0.1".into(), seconds };
        let (sent, received, stop) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0)), Arc::new(AtomicBool::new(false)));
        let counters = (sent.clone(), received.clone(), stop.clone());
        std::thread::spawn(move || {
            for client in listener.incoming().flatten() {
                if counters.2.load(Ordering::SeqCst) {
                    return;
                }
                let (sent, received) = (counters.0.clone(), counters.1.clone());
                std::thread::spawn(move || while serve_speed(&client, &sent, &received).is_some() {});
            }
        });
        Self { at, sent, received, stop }
    }
}

impl Drop for SpeedServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(("127.0.0.1", self.at.port));
    }
}

/// Answers one request. None once the other side is gone.
fn serve_speed(mut client: &TcpStream, sent: &AtomicU64, received: &AtomicU64) -> Option<()> {
    let mut head = Vec::new();
    let mut byte = [0];
    while !head.ends_with(b"\r\n\r\n") {
        client.read_exact(&mut byte).ok()?;
        head.push(byte[0]);
    }
    let head = String::from_utf8(head).ok()?;
    let mut buffer = vec![7u8; 32 << 10];
    let pause = || std::thread::sleep(std::time::Duration::from_millis(5));
    if let Some(rest) = head.strip_prefix("GET /__down?bytes=") {
        let mut left: usize = rest.split(' ').next()?.parse().ok()?;
        write!(client, "HTTP/1.1 200 OK\r\nContent-Length: {left}\r\n\r\n").ok()?;
        while left > 0 {
            let part = left.min(buffer.len());
            client.write_all(&buffer[..part]).ok()?;
            sent.fetch_add(part as u64, Ordering::SeqCst);
            left -= part;
            pause();
        }
        return Some(());
    }
    assert!(head.starts_with("POST /__up "), "{head}");
    let length = head.lines().find_map(|l| l.strip_prefix("Content-Length: "))?;
    let mut left: usize = length.parse().ok()?;
    while left > 0 {
        let most = left.min(buffer.len());
        let read = client.read(&mut buffer[..most]).ok().filter(|read| *read > 0)?;
        received.fetch_add(read as u64, Ordering::SeqCst);
        left -= read;
        pause();
    }
    client.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n").ok()
}
