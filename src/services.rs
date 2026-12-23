//! Everything the window needs from the PC. Tests swap parts of this for harmless stand-ins.

use std::sync::{Arc, Mutex};

use crate::cleaner::{self, CleanResult, CleanTarget};
use crate::proxy::{ProxyStore, WindowsProxy};
use crate::startup::StartupManager;
use crate::system::{CpuMeter, ProcessMonitor, RunningApp, Vitals};

/// One look at the PC, taken every two seconds.
#[derive(Clone, Default)]
pub struct Reading {
    pub vitals: Vitals,
    pub cpu: f64,
    pub apps: Vec<RunningApp>,
}

#[derive(Clone)]
pub struct Services {
    pub startup: StartupManager,
    pub proxy: WindowsProxy,
    pub proxies: ProxyStore,
    pub read: Arc<dyn Fn() -> Reading + Send + Sync>,
    pub clean_targets: Vec<CleanTarget>,
    pub scan: fn(&CleanTarget) -> CleanResult,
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
        }
    }
}
