//! The Network page: connection figures, proxies, DNS servers and quick fixes.

use egui::{Align2, Key, Rect, Ui, pos2, vec2};

use super::chart::History;
use super::pictures::{Picture, Subject};
use super::scene::Stage;
use super::speed::SpeedPage;
use super::theme::theme;
use super::{App, Meter, show_meters, widgets as w};
use crate::format;
use crate::network::{self, Connection, DnsChoice, Kind, Traffic};
use crate::proxy::{self, ProxyResult, ProxyState, SavedProxy, join_skip, parse_address, split_skip};

const PING_TARGET: &str = "1.1.1.1";
const PROXY_TIMEOUT_MS: i32 = 8000;

struct DnsRow {
    choice: DnsChoice,
    on: bool,
    value: String,
    share: f64,
}

struct ProxyRow {
    proxy: SavedProxy,
    on: bool,
    testing: bool,
    /// What the last test said.
    note: Option<String>,
}

impl ProxyRow {
    fn name(&self) -> &str {
        if self.proxy.name.trim().is_empty() { &self.proxy.address } else { &self.proxy.name }
    }
}

pub struct Network {
    /// None until the page was opened once. Inside, None means offline.
    link: Option<Option<Connection>>,
    sampling: bool,
    last: Option<Traffic>,
    down: History,
    up: History,
    ping: History,
    down_now: String,
    up_now: String,
    ping_now: String,
    ping_detail: String,

    dns: Vec<DnsRow>,
    own_dns: Option<DnsChoice>,
    dns_busy: bool,
    dns_status: String,

    proxies: Vec<ProxyRow>,
    state: Option<ProxyState>,
    address: String,
    name: String,
    error: String,
    focus_address: bool,
    skip: String,
    skip_focused: bool,
    skip_status: String,

    fix_status: String,

    pub speed: SpeedPage,
}

impl Default for Network {
    fn default() -> Self {
        let none = || String::from("–");
        Self {
            link: None,
            sampling: false,
            last: None,
            down: History::fitted(1e6),
            up: History::fitted(1e6),
            ping: History::fitted(50.0),
            down_now: none(),
            up_now: none(),
            ping_now: none(),
            ping_detail: "To the internet".into(),
            dns: Vec::new(),
            own_dns: None,
            dns_busy: false,
            dns_status: String::new(),
            proxies: Vec::new(),
            state: None,
            address: String::new(),
            name: String::new(),
            error: String::new(),
            focus_address: false,
            skip: String::new(),
            skip_focused: false,
            skip_status: String::new(),
            fix_status: String::new(),
            speed: SpeedPage::default(),
        }
    }
}

impl Network {
    pub fn is_online(&self) -> bool {
        self.connected().is_some()
    }

    pub fn uses_proxy(&self) -> bool {
        self.state.as_ref().is_some_and(|s| s.on)
    }

    fn connected(&self) -> Option<&Connection> {
        self.link.as_ref()?.as_ref()
    }

    fn set_link(&mut self, link: Option<Connection>) {
        let mut choices = DnsChoice::presets();
        if let Some(link) = &link
            && !choices.iter().any(|c| c.matches(&link.manual_dns))
        {
            self.own_dns = Some(DnsChoice::own(&link.manual_dns));
        }
        choices.extend(self.own_dns.clone()); // stays listed, so it can be chosen again after a change
        if self.dns.len() != choices.len() {
            self.dns = choices.into_iter().map(|choice| DnsRow { choice, on: false, value: String::new(), share: 0.0 }).collect();
        }
        for row in &mut self.dns {
            row.on = link.as_ref().is_some_and(|l| row.choice.matches(&l.manual_dns));
        }
        self.link = Some(link);
    }
}

// ---- Connection ----------------------------------------------------------------------------

impl App {
    pub(super) fn open_network(&mut self) {
        self.network.last = None;
        self.network.speed.put_away();
        self.refresh_proxies();
        self.spawn(Connection::read, |app, link| {
            app.network.set_link(link);
            app.sample_network();
        });
    }

    /// Called every two seconds, but only while the page is open.
    pub(super) fn sample_network(&mut self) {
        let Some(link) = self.network.connected().filter(|_| !self.network.sampling).cloned() else { return };
        self.network.sampling = true;
        let work = move || (link.traffic(), network::ping(PING_TARGET), link.router.as_deref().and_then(network::ping));
        self.spawn(work, |app, (traffic, internet, router)| {
            let n = &mut app.network;
            n.sampling = false;
            let Some(traffic) = traffic else {
                n.set_link(None); // the adapter is gone
                return;
            };
            if let Some(last) = n.last.replace(traffic) {
                let seconds = (traffic.at - last.at).as_secs_f64().max(0.1);
                let rate = |now: u64, before: u64| now.saturating_sub(before) as f64 * 8.0 / seconds;
                let (down, up) = (rate(traffic.received, last.received), rate(traffic.sent, last.sent));
                n.down.add(Some(down));
                n.up.add(Some(up));
                n.down_now = format::speed(down);
                n.up_now = format::speed(up);
            }
            n.ping.add(internet.map(f64::from));
            n.ping_now = internet.map_or("No answer".into(), |ms| format!("{ms} ms"));
            n.ping_detail = match router {
                None => "To the internet".into(),
                Some(0) => "Router: under 1 ms".into(),
                Some(ms) => format!("Router: {ms} ms"),
            };
        });
    }

    // ---- DNS -------------------------------------------------------------------------------

    fn test_dns(&mut self) {
        if self.network.dns_busy || self.network.connected().is_none() {
            return;
        }
        self.network.dns_busy = true;
        self.network.dns_status = "Testing. This takes a few seconds...".into();
        for row in &mut self.network.dns {
            row.share = 0.0;
        }
        self.test_dns_from(0, Vec::new());
    }

    /// One after the other, so the tests don't slow each other down.
    fn test_dns_from(&mut self, index: usize, mut times: Vec<(usize, f64)>) {
        let n = &mut self.network;
        if index < n.dns.len() {
            n.dns[index].value = "Testing...".into();
            let server = n.link.as_ref().and_then(Option::as_ref).and_then(|link| n.dns[index].choice.server(link));
            self.spawn(move || server.and_then(|s| network::measure_dns(&s)), move |app, ms| {
                if let Some(row) = app.network.dns.get_mut(index) {
                    row.value = match ms {
                        None => "No answer".into(),
                        Some(ms) if ms < 10.0 => format!("{ms:.1} ms"),
                        Some(ms) => format!("{ms:.0} ms"),
                    };
                    times.extend(ms.map(|ms| (index, ms)));
                }
                app.test_dns_from(index + 1, times);
            });
            return;
        }
        n.dns_busy = false;
        let slowest = times.iter().map(|t| t.1).fold(0.0, f64::max);
        for (index, ms) in &times {
            if let Some(row) = n.dns.get_mut(*index) {
                row.share = ms / slowest;
            }
        }
        let fastest = times.iter().min_by(|a, b| a.1.total_cmp(&b.1)).and_then(|(i, _)| n.dns.get(*i));
        n.dns_status = match fastest {
            None => "No server answered. Your network may block outside DNS servers.".into(),
            Some(row) => {
                let advice = if row.on { "You already use it." } else { "Differences of a few milliseconds are not noticeable." };
                format!("{} answered fastest just now. {advice}", row.choice.name)
            }
        };
    }

    fn choose_dns(&mut self, index: usize) {
        let n = &mut self.network;
        let Some(link) = n.link.clone().flatten().filter(|_| !n.dns_busy) else { return };
        let choice = n.dns[index].choice.clone();
        let before = n.dns.iter().find(|r| r.on).map(|r| r.choice.name.clone());
        for (i, row) in n.dns.iter_mut().enumerate() {
            row.on = i == index;
        }
        n.dns_busy = true;
        n.dns_status = format!("Checking that {} answers...", choice.name);
        let server = choice.server(&link);
        self.spawn(move || server.and_then(|s| network::measure_dns(&s)), move |app, ms| {
            if ms.is_some() {
                app.apply_dns(link, choice, before);
                return;
            }
            let title = format!("{} did not answer", choice.name);
            let text = "It can't be reached from this network. If you switch to it, websites may stop loading.";
            app.ask(title, text, "Switch anyway", "Don't switch", move |app, yes| {
                if yes {
                    app.apply_dns(link, choice, before);
                } else {
                    app.finish_dns("DNS was not changed.".into(), Some(link));
                }
            });
        });
    }

    fn apply_dns(&mut self, link: Connection, choice: DnsChoice, before: Option<String>) {
        let wanted = choice.clone();
        self.spawn(move || (network::apply_dns(&link, &wanted), Connection::read()), move |app, (done, link)| {
            let kept = link.as_ref().is_some_and(|l| choice.matches(&l.manual_dns));
            let status = match (done, before) {
                (Err(why), _) => format!("DNS was not changed. {why}"),
                (Ok(false), _) => "DNS was not changed.".into(),
                (Ok(true), _) if !kept => "Windows did not keep the change.".into(),
                (Ok(true), Some(before)) => format!("Now using {}. Before: {before}.", choice.name),
                (Ok(true), None) => format!("Now using {}.", choice.name),
            };
            app.finish_dns(status, link);
        });
    }

    fn finish_dns(&mut self, status: String, link: Option<Connection>) {
        self.network.dns_busy = false;
        self.network.dns_status = status;
        self.network.set_link(link);
    }

    // ---- Proxy -----------------------------------------------------------------------------

    fn refresh_proxies(&mut self) {
        match self.pc.proxy.read() {
            Ok(state) => self.show_proxy_state(state),
            Err(why) => self.tell(format!("Windows would not say which proxy it uses. {why}")),
        }
    }

    fn show_proxy_state(&mut self, state: ProxyState) {
        let mut wanted = self.pc.proxies.items.clone();
        // A proxy set by another program shows up too. An unexpected one here is worth knowing about.
        if !state.server.is_empty() && !self.pc.proxies.contains(&state.server) {
            wanted.push(SavedProxy { name: "Set outside this app".into(), address: state.server.clone() });
        }
        let n = &mut self.network;
        let mut old = std::mem::take(&mut n.proxies);
        n.proxies = wanted
            .into_iter()
            .map(|proxy| {
                let known = old.iter().position(|r| r.proxy == proxy).map(|i| old.remove(i));
                known.unwrap_or(ProxyRow { proxy, on: false, testing: false, note: None })
            })
            .collect();
        for row in &mut n.proxies {
            row.on = state.on && row.proxy.address.eq_ignore_ascii_case(&state.server);
        }
        if !n.skip_focused {
            n.skip = split_skip(&state.skip).join("; ");
        }
        n.state = Some(state);
    }

    /// Reads the current settings, changes one thing and writes them back, so nothing else is lost.
    /// Not in the background: it takes milliseconds, and quick changes must not overtake each other.
    /// Returns whether it worked.
    fn change_proxy(&mut self, edit: impl FnOnce(&mut ProxyState)) -> bool {
        let done = self.pc.proxy.read().and_then(|mut state| {
            edit(&mut state);
            self.pc.proxy.write(&state)
        });
        if let Ok(state) = self.pc.proxy.read() {
            self.show_proxy_state(state);
        }
        if let Err(why) = &done {
            self.tell(format!("Windows would not change the proxy. {why}"));
        }
        done.is_ok()
    }

    fn flip_proxy(&mut self, index: usize) {
        let row = &mut self.network.proxies[index];
        row.on = !row.on;
        if !row.on {
            self.change_proxy(|state| state.on = false);
            return;
        }
        let (name, address) = (row.name().to_owned(), row.proxy.address.clone());
        let turn_on = move |app: &mut App| {
            app.change_proxy(move |state| {
                state.on = true;
                state.server = address;
                state.skip = join_skip(&split_skip(&state.skip));
            });
        };
        self.test_proxy(index, move |app, result| match result {
            Some(result) if !result.works => {
                let title = format!("{name} may not work");
                let text = format!("The test said: {}.\n\nIf you turn it on, websites may stop loading.", result.message);
                app.ask(title, text, "Turn it on anyway", "Leave it off", |app, yes| {
                    if yes { turn_on(app) } else { app.refresh_proxies() }
                });
            }
            _ => turn_on(app),
        });
    }

    fn test_proxy(&mut self, index: usize, then: impl FnOnce(&mut App, Option<ProxyResult>) + Send + 'static) {
        let row = &mut self.network.proxies[index];
        let address = row.proxy.address.clone();
        // Windows also allows one proxy per protocol ("http=a:80;https=b:80"), which this test can't cover.
        if parse_address(&address).is_err() {
            row.note = Some("Can't be tested here".into());
            then(self, None);
            return;
        }
        row.testing = true;
        row.note = Some("Testing...".into());
        let tested = address.clone();
        self.spawn(move || proxy::test_proxy(&tested, PROXY_TIMEOUT_MS), move |app, result| {
            if let Some(row) = app.network.proxies.iter_mut().find(|r| r.proxy.address == address) {
                row.testing = false;
                row.note = Some(result.message.clone());
            }
            then(app, Some(result));
        });
    }

    fn add_proxy(&mut self) {
        let parsed = parse_address(&self.network.address).and_then(|address| {
            if self.pc.proxies.contains(&address) { Err("That proxy is already in the list.") } else { Ok(address) }
        });
        match parsed {
            Err(why) => {
                self.network.error = why.into();
                self.network.focus_address = true;
            }
            Ok(address) => {
                let name = self.network.name.trim().to_owned();
                self.pc.proxies.items.push(SavedProxy { name, address });
                if self.save_proxies() {
                    self.network.error.clear();
                    self.network.address.clear();
                    self.network.name.clear();
                    self.refresh_proxies();
                }
            }
        }
    }

    fn remove_proxy(&mut self, index: usize) {
        let address = self.network.proxies[index].proxy.address.clone();
        self.pc.proxies.items.retain(|p| p.address != address);
        if self.save_proxies() {
            // Windows remembers the last address even when the proxy is off. Forget it too, or the row comes back.
            if self.network.state.as_ref().is_some_and(|s| s.server == address) {
                self.change_proxy(|state| state.server.clear());
            } else {
                self.refresh_proxies();
            }
        }
    }

    fn save_proxies(&mut self) -> bool {
        let saved = self.pc.proxies.save();
        if let Err(why) = &saved {
            self.tell(format!("The proxy list could not be saved. {why}"));
        }
        saved.is_ok()
    }

    fn save_skip(&mut self) {
        let addresses = split_skip(&self.network.skip);
        let status = if addresses.is_empty() { "Saved. Only local addresses skip the proxy." } else { "Saved." };
        if self.change_proxy(|state| state.skip = join_skip(&addresses)) {
            self.network.skip_status = status.into();
        }
    }

    // ---- The page --------------------------------------------------------------------------

    pub(super) fn show_network(&mut self, ui: &mut Ui) {
        w::scroll(ui, "network", |ui| {
            if self.network.speed.is_open {
                self.show_dial(ui);
            } else {
                self.show_connection(ui);
            }
            self.show_speed_row(ui);
            ui.add_space(10.0);
            if self.network.speed.is_open {
                self.show_speeds(ui);
            } else {
                self.show_traffic(ui);
            }
            self.show_proxies(ui);
            self.show_dns(ui);
            self.show_fixes(ui);
            ui.add_space(28.0);
        });
    }

    fn show_connection(&mut self, ui: &mut Ui) {
        let n = &self.network;
        let (title, lead) = match &n.link {
            None => ("Network".to_owned(), " ".to_owned()),
            Some(None) => ("You're offline".into(), "Check your cable or Wi-Fi, then open this page again.".into()),
            Some(Some(link)) => {
                let kind = match link.kind {
                    Kind::WiFi => "Wi-Fi",
                    Kind::Ethernet => "Ethernet",
                    Kind::Other => &link.name,
                };
                let mut lead = format!("Link speed {}.", format::speed(link.link_speed as f64));
                if let Some(address) = &link.address {
                    lead += &format!(" This PC is {address}");
                    lead += &link.router.as_ref().map_or(".".into(), |r| format!(" and the router is {r}."));
                }
                (format!("Connected by {kind}"), lead)
            }
        };
        let picture = Picture::new(Subject::Globe).shares(if n.is_online() { 1.0 } else { 0.0 }, 0.0);
        self.scene.show_stage(ui, &Stage { title: &title, lead: &lead, news: "", picture, margin: 0.0 }, |_| None);
    }

    /// What all apps together are doing right now.
    fn show_traffic(&self, ui: &mut Ui) {
        let n = &self.network;
        let all = "All apps together";
        show_meters(ui, &[
            Meter { name: "Downloading", value: &n.down_now, history: &n.down, format: format::speed, detail: all, is_active: false },
            Meter { name: "Uploading", value: &n.up_now, history: &n.up, format: format::speed, detail: all, is_active: false },
            Meter { name: "Ping", value: &n.ping_now, history: &n.ping, format: |ms| format!("{ms:.0} ms"), detail: &n.ping_detail, is_active: false },
        ]);
    }

    fn show_proxies(&mut self, ui: &mut Ui) {
        let t = theme(ui);
        w::section(ui, "Proxy", 32.0, 2.0);
        let now = match &self.network.state {
            None => " ".into(),
            Some(state) => match self.network.proxies.iter().find(|r| r.on) {
                Some(row) if state.on => format!("Web traffic goes through {}.", row.name()),
                _ if state.script_on => "A setup script decides which proxy to use.".into(),
                _ => "No proxy in use. This PC connects directly.".into(),
            },
        };
        w::announce(&w::paragraph(ui, &now, w::BODY, t.ink, f32::INFINITY));
        ui.add_space(2.0);
        let note = "Used by Chrome, Edge and most apps. Each proxy is tested before it is turned on. Only add ones you trust, because a proxy can see which sites you visit.";
        w::paragraph(ui, note, w::LEAD_SMALL, t.muted, w::READING_WIDTH);
        ui.add_space(14.0);

        enum Do { Test(usize), Remove(usize), Flip(usize), Add, SaveSkip, Detect(bool), Script(bool) }
        let mut action = None;
        w::list(ui, |ui| {
            for (i, row) in self.network.proxies.iter().enumerate() {
                let detail = match &row.note {
                    Some(note) => format!("{}  •  {note}", row.proxy.address),
                    None => row.proxy.address.clone(),
                };
                let free = !row.testing;
                let test = w::Button::new("Test").name(format!("Test {}", row.name())).enabled(free);
                let remove = w::Button::new("Remove").name(format!("Remove {}", row.name())).enabled(free && !row.on);
                let buttons = test.size(ui).x + 8.0 + remove.size(ui).x + 100.0;
                let stack = w::Stack::new(ui, row.name(), &detail, ui.available_width() - buttons - 16.0);
                let area = w::row(ui, i == 0, 12.0, stack.height());
                let middle = area.center().y;
                stack.show(ui, area.left(), middle);
                let remove = remove.show(ui, Align2::RIGHT_CENTER, pos2(area.right() - 100.0, middle));
                if remove.clicked() {
                    action = Some(Do::Remove(i));
                }
                if test.show(ui, Align2::RIGHT_CENTER, pos2(remove.rect.left() - 8.0, middle)).clicked() {
                    action = Some(Do::Test(i));
                }
                if w::switch(ui, area.right(), middle, row.on, free, row.name()) {
                    action = Some(Do::Flip(i));
                }
            }

            let n = &mut self.network;
            if show_add_row(ui, n.proxies.is_empty(), n) {
                action = Some(Do::Add);
            }
            if show_skip_row(ui, n) {
                action = Some(Do::SaveSkip);
            }
            if let Some(state) = &n.state {
                let detail = "Windows default. Used by some work and school networks.";
                if w::switch_row(ui, false, "", "Detect proxy settings automatically", detail, state.auto_detect, true) {
                    action = Some(Do::Detect(!state.auto_detect));
                }
                if !state.script_url.is_empty() && w::switch_row(ui, false, "", "Use the setup script", &state.script_url, state.script_on, true) {
                    action = Some(Do::Script(!state.script_on));
                }
            }
        });
        match action {
            None => {}
            Some(Do::Test(i)) => self.test_proxy(i, |_, _| {}),
            Some(Do::Remove(i)) => self.remove_proxy(i),
            Some(Do::Flip(i)) => self.flip_proxy(i),
            Some(Do::Add) => self.add_proxy(),
            Some(Do::SaveSkip) => self.save_skip(),
            Some(Do::Detect(on)) => _ = self.change_proxy(|state| state.auto_detect = on),
            Some(Do::Script(on)) => _ = self.change_proxy(|state| state.script_on = on),
        }
    }

    fn show_dns(&mut self, ui: &mut Ui) {
        const TIME: f32 = 96.0;
        let t = theme(ui);
        ui.add_space(32.0);
        let top = ui.cursor().top();
        w::section(ui, "DNS server", 0.0, 2.0);
        let ready = self.network.connected().is_some() && !self.network.dns_busy;
        let button = w::Button::new("Test speeds").enabled(ready);
        let width = ui.available_width() - button.size(ui).x - 24.0;
        let note = "Looks up website addresses. A faster one makes pages start loading sooner, but doesn't change download speed or game ping.";
        w::paragraph(ui, note, w::LEAD_SMALL, t.muted, width.min(w::READING_WIDTH));
        let beside = pos2(ui.max_rect().right(), (top + ui.cursor().top()) / 2.0);
        let test = button.show(ui, Align2::RIGHT_CENTER, beside).clicked();
        ui.add_space(14.0);
        w::status(ui, &self.network.dns_status, w::STRONG, t.ink, 0.0, 12.0);

        let mut chosen = None;
        let connected = self.network.connected().is_some();
        w::list(ui, |ui| {
            for (i, row) in self.network.dns.iter().enumerate() {
                let flexible = ui.available_width() - w::CHOICE_INDENT - TIME;
                let (text_width, bar_width) = (flexible * 0.6, flexible * 0.4);
                let stack = w::Stack::new(ui, &row.choice.name, &row.choice.detail, text_width - 24.0);
                let area = w::row(ui, i == 0, 12.0, stack.height());
                let middle = area.center().y;
                if w::choice(ui, area, row.on, connected && !self.network.dns_busy, &row.choice.name) && !row.on {
                    chosen = Some(i);
                }
                stack.show(ui, area.left() + w::CHOICE_INDENT, middle);
                w::bar(ui, area.left() + w::CHOICE_INDENT + text_width, middle, bar_width, row.share);
                let time = w::one_line(ui, &row.value, w::FIGURE, t.ink, TIME);
                w::put(ui, Align2::RIGHT_CENTER, area.right_center(), time);
            }
        });
        if test {
            self.test_dns();
        }
        if let Some(index) = chosen {
            self.choose_dns(index);
        }
    }

    fn show_fixes(&mut self, ui: &mut Ui) {
        let t = theme(ui);
        w::section(ui, "Fixes", 32.0, 12.0);
        w::status(ui, &self.network.fix_status, w::STRONG, t.ink, 0.0, 12.0);
        let (mut clear, mut open) = (false, None);
        w::list(ui, |ui| {
            clear = w::action_row(ui, true, "\u{E774}", "One website won't load", "Clears saved website addresses so Windows looks them up again.", w::Button::new("Clear DNS cache"));
            let sharing = "Windows can send updates to other PCs from yours. Turn that off in Windows settings.";
            if w::action_row(ui, false, "\u{E78B}", "Uploads slow everything down", sharing, w::Button::new("Open update sharing")) {
                open = Some("ms-settings:delivery-optimization");
            }
            let reset = "Network reset, under Advanced network settings, reinstalls your adapters. You will need your Wi-Fi password afterwards.";
            if w::action_row(ui, false, "\u{E90F}", "Nothing else helped", reset, w::Button::new("Open network settings")) {
                open = Some("ms-settings:network-status");
            }
        });
        if clear {
            let done = network::flush_dns();
            self.network.fix_status = if done { "DNS cache cleared. Reload the page that wasn't working." } else { "Windows would not clear the DNS cache." }.into();
        }
        if let Some(page) = open {
            self.open(page, "");
        }
    }
}

/// A caption above a text box. Returns where the box goes.
fn caption(ui: &mut Ui, area: Rect, left: f32, width: f32, text: &str) -> Rect {
    let galley = w::one_line(ui, text, w::SMALL, theme(ui).muted, width);
    let caption = w::put(ui, Align2::LEFT_TOP, pos2(left, area.top()), galley);
    Rect::from_min_size(pos2(left, caption.rect.bottom() + 6.0), vec2(width, w::TEXT_BOX_HEIGHT))
}

fn show_add_row(ui: &mut Ui, first: bool, n: &mut Network) -> bool {
    let t = theme(ui);
    let error = (!n.error.is_empty()).then(|| w::wrapped(ui, &n.error, w::BODY, t.bad, ui.available_width()));
    let below = error.as_ref().map_or(0.0, |e| 8.0 + e.size().y);
    let area = w::row(ui, first, 16.0, 17.3 + 6.0 + w::TEXT_BOX_HEIGHT + below);
    let button = w::Button::new("Add proxy");
    let flexible = area.width() - button.size(ui).x - 24.0;

    let place = caption(ui, area, area.left(), flexible * 0.6, "Address and port, such as 192.168.1.10:8080");
    let address = w::text_box(ui, place, &mut n.address, "Proxy address and port");
    if std::mem::take(&mut n.focus_address) {
        address.request_focus();
    }
    let place = caption(ui, area, area.left() + flexible * 0.6 + 12.0, flexible * 0.4, "Name (optional)");
    let name = w::text_box(ui, place, &mut n.name, "Proxy name");
    let clicked = button.show(ui, Align2::RIGHT_BOTTOM, pos2(area.right(), place.bottom())).clicked();
    if let Some(error) = error {
        w::announce(&w::put(ui, Align2::LEFT_TOP, pos2(area.left(), place.bottom() + 8.0), error));
    }
    let entered = (address.lost_focus() || name.lost_focus()) && ui.input(|i| i.key_pressed(Key::Enter));
    clicked || entered
}

fn show_skip_row(ui: &mut Ui, n: &mut Network) -> bool {
    let t = theme(ui);
    let status = (!n.skip_status.is_empty()).then(|| w::one_line(ui, &n.skip_status, w::SMALL, t.muted, ui.available_width()));
    let below = status.as_ref().map_or(0.0, |s| 8.0 + s.size().y);
    let area = w::row(ui, false, 16.0, 17.3 + 6.0 + w::TEXT_BOX_HEIGHT + below);
    let button = w::Button::new("Save").name("Save sites that skip the proxy".into());
    let width = area.width() - button.size(ui).x - 12.0;
    let place = caption(ui, area, area.left(), width, "Sites that skip the proxy, such as *.example.com; 192.168.*");
    n.skip_focused = w::text_box(ui, place, &mut n.skip, "Sites that skip the proxy").has_focus();
    if let Some(status) = status {
        w::announce(&w::put(ui, Align2::LEFT_TOP, pos2(area.left(), place.bottom() + 8.0), status));
    }
    button.show(ui, Align2::RIGHT_BOTTOM, pos2(area.right(), place.bottom())).clicked()
}
