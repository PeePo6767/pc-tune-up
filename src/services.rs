//! Everything the window needs from the PC. Tests swap parts of this for harmless stand-ins.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use crate::apps::Places;
use crate::boost::{Boost, Controls};
use crate::care::{self, DriveCare, Job};
use crate::cleaner::{self, CleanResult, CleanTarget};
use crate::games::Shops;
use crate::graphics::{self, Graphics};
use crate::hardware::Hardware;
use crate::monitor::{CardLoad, CardMeter};
use crate::mouse;
use crate::network::{self, Lag};
use crate::proxy::{ProxyStore, WindowsProxy};
use crate::regions::{self, Distance};
use crate::settings::{self, Switches};
use crate::speedtest::{self, Progress, Speed, Trouble};
use crate::startup::StartupManager;
use crate::system::{CpuMeter, ProcessMonitor, RunningApp, Vitals};
use crate::win;

/// One look at the PC, taken every two seconds.
#[derive(Clone, Default)]
pub struct Reading {
    pub vitals: Vitals,
    pub cpu: f64,
    /// What the busiest graphics card does. Only known during a game.
    pub card: Option<CardLoad>,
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

/// Measures the internet speed: takes something to stop it with, and something that hears the news.
pub type SpeedTest = Arc<dyn Fn(&AtomicBool, &(dyn Fn(Progress) + Sync)) -> Result<Speed, Trouble> + Send + Sync>;

#[derive(Clone)]
pub struct Services {
    pub startup: StartupManager,
    pub proxy: WindowsProxy,
    pub proxies: ProxyStore,
    pub speed: SpeedTest,
    pub read: Arc<dyn Fn() -> Reading + Send + Sync>,
    pub clean_targets: Vec<CleanTarget>,
    pub scan: fn(&CleanTarget) -> CleanResult,
    pub switches: Switches,
    pub check: fn() -> Checkup,
    /// Where the Uninstall page looks for apps and for what they leave behind.
    pub places: Places,
    /// Does one of the bigger jobs. False when the user said no to the Windows prompt.
    pub care: fn(Job) -> Result<bool, String>,
    pub shops: Shops,
    pub boost: Boost,
    pub graphics: fn() -> Graphics,
    pub lag: fn() -> Option<Lag>,
    /// How far away the servers of games are.
    pub regions: fn() -> Vec<Distance>,
    /// Counts the reports of the mouse while it moves.
    pub mouse: mouse::Measure,
    /// Makes Windows look up every address again. False when it would not.
    pub flush_dns: fn() -> bool,
    /// Opens a game: what to open, and what to pass along.
    pub play: fn(&str, &str) -> Result<(), String>,
    /// Lets the user choose a program. Takes the window to stay in front of.
    pub pick_program: fn(isize) -> Option<PathBuf>,
    pub restart_driver: fn() -> Result<(), String>,
    /// Where the chosen theme is kept.
    pub look: PathBuf,
    /// Where the times of the games are kept.
    pub diary: PathBuf,
}

impl Services {
    pub fn real() -> Self {
        let boost = Boost::open(&win::own_folder(), Controls::default());
        let playing = boost.clone();
        let meters = Mutex::new((CpuMeter::default(), ProcessMonitor::default(), CardMeter::default()));
        Self {
            startup: StartupManager::default(),
            proxy: WindowsProxy::default(),
            proxies: ProxyStore::open(&ProxyStore::default_file()),
            speed: Arc::new(|stop, progress| speedtest::measure(&speedtest::Server::default(), stop, progress)),
            read: Arc::new(move || {
                let mut meters = meters.lock().unwrap_or_else(|e| e.into_inner());
                // Nobody needs this without a game, and asking could keep the card of a laptop awake.
                let card = if playing.is_playing() { meters.2.read() } else { meters.2 = CardMeter::default(); None };
                Reading { vitals: Vitals::read(), cpu: meters.0.read(), apps: meters.1.read(), card }
            }),
            clean_targets: cleaner::build_targets(),
            scan: cleaner::scan,
            switches: Switches::default(),
            check: Checkup::read,
            places: Places::real(),
            care: care::run,
            shops: Shops::real(),
            boost,
            graphics: Graphics::read,
            lag: Lag::measure,
            regions: regions::measure,
            mouse: mouse::measure,
            flush_dns: network::flush_dns,
            play: win::open_at_home,
            pick_program: win::pick_program,
            restart_driver: graphics::restart_driver,
            look: win::own_folder().join("look.txt"),
            diary: win::own_folder().join("played.txt"),
        }
    }
}
