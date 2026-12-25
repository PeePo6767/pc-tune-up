//! Everything the window needs from the PC. Tests swap parts of this for harmless stand-ins.

use std::sync::{Arc, Mutex};

use crate::apps::Places;
use crate::care::{self, DriveCare, Job};
use crate::cleaner::{self, CleanResult, CleanTarget};
use crate::hardware::Hardware;
use crate::proxy::{ProxyStore, WindowsProxy};
use crate::settings::{self, Switches};
use crate::startup::StartupManager;
use crate::system::{CpuMeter, ProcessMonitor, RunningApp, Vitals};

/// One look at the PC, taken every two seconds.
#[derive(Clone, Default)]
pub struct Reading {
    pub vitals: Vitals,
    pub cpu: f64,
    pub apps: Vec<RunningApp>,
}

/// Things that hardly ever change, so they are looked up when a page needs them.
#[derive(Clone, Default, Debug)]
pub struct Checkup {
    pub drive: DriveCare,
    pub hardware: Hardware,
    /// The power saver plan is on.
    pub saving_power: bool,
}

impl Checkup {
    pub fn read() -> Self {
        Self { drive: DriveCare::read(), hardware: Hardware::read(), saving_power: settings::is_saving_power() }
    }
}

#[derive(Clone)]
pub struct Services {
    pub startup: StartupManager,
    pub proxy: WindowsProxy,
    pub proxies: ProxyStore,
    pub read: Arc<dyn Fn() -> Reading + Send + Sync>,
    pub clean_targets: Vec<CleanTarget>,
    pub scan: fn(&CleanTarget) -> CleanResult,
    pub switches: Switches,
    pub check: fn() -> Checkup,
    /// Where the Uninstall page looks for apps and for what they leave behind.
    pub places: Places,
    /// Does one of the bigger jobs. False when the user said no to the Windows prompt.
    pub care: fn(Job) -> Result<bool, String>,
}

impl Services {
    pub fn real() -> Self {
        let meters = Mutex::new((CpuMeter::default(), ProcessMonitor::default()));
        Self {
            startup: StartupManager::default(),
            proxy: WindowsProxy::default(),
            proxies: ProxyStore::open(&ProxyStore::default_file()),
            read: Arc::new(move || {
                let mut meters = meters.lock().unwrap_or_else(|e| e.into_inner());
                Reading { vitals: Vitals::read(), cpu: meters.0.read(), apps: meters.1.read() }
            }),
            clean_targets: cleaner::build_targets(),
            scan: cleaner::scan,
            switches: Switches::default(),
            check: Checkup::read,
            places: Places::real(),
            care: care::run,
        }
    }
}
