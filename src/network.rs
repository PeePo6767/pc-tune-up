//! The connection this PC uses, its speed and ping, and DNS servers.

use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, HANDLE};
use windows::Win32::NetworkManagement::IpHelper::*;
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6, AF_UNSPEC, SOCKADDR_IN, SOCKET_ADDRESS};
use winreg::RegKey;
use winreg::enums::HKEY_LOCAL_MACHINE;

use crate::win;

/// The adapter this PC uses to reach the internet.
#[derive(Clone, Default, Debug)]
pub struct Connection {
    pub name: String,
    pub kind: Kind,
    pub address: Option<String>,
    pub router: Option<String>,
    /// Bits per second.
    pub link_speed: u64,
    pub index: u32,
    /// 0 when the adapter has no IPv6 route, so there is nothing to set there.
    pub index6: u32,
    pub manual_dns: Vec<String>,
    pub router_dns: Vec<String>,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum Kind {
    WiFi,
    Ethernet,
    #[default]
    Other,
}

#[derive(Clone, Copy, Debug)]
pub struct Traffic {
    pub received: u64,
    pub sent: u64,
    pub at: Instant,
}

impl Connection {
    /// Returns None when offline.
    pub fn read() -> Option<Self> {
        let mut best = 0;
        // SAFETY: plain query into a local.
        if unsafe { GetBestInterface(u32::from_ne_bytes([1, 1, 1, 1]), &mut best) } != 0 {
            return None;
        }
        let flags = GAA_FLAG_INCLUDE_GATEWAYS | GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST;
        let mut size = 32 * 1024u32;
        let mut buffer: Vec<u64>;
        loop {
            buffer = vec![0; (size as usize).div_ceil(8)];
            // SAFETY: the buffer is at least as long as it says.
            match unsafe { GetAdaptersAddresses(AF_UNSPEC.0 as u32, flags, None, Some(buffer.as_mut_ptr().cast()), &mut size) } {
                0 => break,
                e if e == ERROR_BUFFER_OVERFLOW.0 => continue,
                _ => return None,
            }
        }
        let mut next = buffer.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        // SAFETY: Windows filled the buffer with a linked list that points into it.
        unsafe {
            while let Some(adapter) = next.as_ref() {
                next = adapter.Next;
                if adapter.Anonymous1.Anonymous.IfIndex != best || adapter.OperStatus != IfOperStatusUp {
                    continue;
                }
                let (mut address, mut router, mut router6) = (None, None, false);
                let mut unicast = adapter.FirstUnicastAddress;
                while let Some(u) = unicast.as_ref() {
                    address = address.or_else(|| ipv4(&u.Address));
                    unicast = u.Next;
                }
                let mut gateway = adapter.FirstGatewayAddress;
                while let Some(g) = gateway.as_ref() {
                    router = router.or_else(|| ipv4(&g.Address).filter(|a| !a.is_unspecified()));
                    router6 |= g.Address.lpSockaddr.as_ref().is_some_and(|s| s.sa_family == AF_INET6);
                    gateway = g.Next;
                }
                let id = adapter.AdapterName.to_string().unwrap_or_default();
                let (manual_dns, router_dns) = read_dns(&id);
                return Some(Self {
                    name: adapter.FriendlyName.to_string().unwrap_or_default(),
                    kind: match adapter.IfType {
                        IF_TYPE_IEEE80211 => Kind::WiFi,
                        IF_TYPE_ETHERNET_CSMACD => Kind::Ethernet,
                        _ => Kind::Other,
                    },
                    address: address.map(|a| a.to_string()),
                    router: router.map(|a| a.to_string()),
                    link_speed: adapter.ReceiveLinkSpeed,
                    index: best,
                    index6: if router6 { adapter.Ipv6IfIndex } else { 0 },
                    manual_dns,
                    router_dns,
                });
            }
        }
        None
    }

    pub fn traffic(&self) -> Option<Traffic> {
        let mut row = MIB_IF_ROW2 { InterfaceIndex: self.index, ..Default::default() };
        // SAFETY: the struct is a local with its key filled in.
        unsafe { GetIfEntry2(&mut row) }.is_ok().then(|| Traffic { received: row.InOctets, sent: row.OutOctets, at: Instant::now() })
    }
}

fn ipv4(address: &SOCKET_ADDRESS) -> Option<Ipv4Addr> {
    // SAFETY: the family says which type the address has.
    unsafe {
        let family = address.lpSockaddr.as_ref()?.sa_family;
        (family == AF_INET).then(|| {
            let v4 = address.lpSockaddr.cast::<SOCKADDR_IN>().read_unaligned();
            Ipv4Addr::from(v4.sin_addr.S_un.S_addr.to_ne_bytes())
        })
    }
}

fn read_dns(adapter: &str) -> (Vec<String>, Vec<String>) {
    let key = RegKey::predef(HKEY_LOCAL_MACHINE).open_subkey(format!(r"SYSTEM\CurrentControlSet\Services\Tcpip\Parameters\Interfaces\{adapter}"));
    let read = |name: &str| {
        let list: String = key.as_ref().ok().and_then(|k| k.get_value(name).ok()).unwrap_or_default();
        list.split([',', ' ']).filter(|s| !s.is_empty()).map(String::from).collect()
    };
    (read("NameServer"), read("DhcpNameServer"))
}

/// Round trip in milliseconds, or None without an answer.
pub fn ping(address: &str) -> Option<u32> {
    struct Icmp(HANDLE);
    impl Drop for Icmp {
        fn drop(&mut self) {
            // SAFETY: opened below and closed only here.
            unsafe { let _ = IcmpCloseHandle(self.0); }
        }
    }
    let target: Ipv4Addr = address.parse().ok()?;
    let payload = [0u8; 32];
    let mut reply = [0u64; 32]; // room for one ICMP_ECHO_REPLY, the payload and an error message
    // SAFETY: both buffers are as long as they say.
    unsafe {
        let icmp = Icmp(IcmpCreateFile().ok()?);
        let answers = IcmpSendEcho(
            icmp.0, u32::from_ne_bytes(target.octets()), payload.as_ptr().cast(), payload.len() as u16,
            None, reply.as_mut_ptr().cast(), size_of_val(&reply) as u32, 1000,
        );
        let reply = reply.as_ptr().cast::<ICMP_ECHO_REPLY>().read_unaligned();
        (answers > 0 && reply.Status == IP_SUCCESS).then_some(reply.RoundTripTime)
    }
}

// ---- Lag ----------------------------------------------------------------------------------

/// Many quick questions to the router and to the internet at the same time. None for one that got no answer.
#[derive(Clone, Default, Debug)]
pub struct Lag {
    pub kind: Kind,
    pub router: Vec<Option<u32>>,
    pub internet: Vec<Option<u32>>,
}

/// What a list of answers says, in thousandths of a second.
struct Steadiness {
    typical: u32,
    /// How much one answer differs from the next, on average.
    sway: u32,
    lost: usize,
}

impl Lag {
    /// Takes about four seconds. None when offline.
    pub fn measure() -> Option<Self> {
        let link = Connection::read()?;
        let ask = |address: String| {
            std::thread::spawn(move || {
                (0..30).map(|_| {
                    let answer = ping(&address);
                    std::thread::sleep(Duration::from_millis(100));
                    answer
                }).collect::<Vec<_>>()
            })
        };
        let router = link.router.clone().map(ask);
        let internet = ask("1.1.1.1".into());
        Some(Self { kind: link.kind, router: router.and_then(|r| r.join().ok()).unwrap_or_default(), internet: internet.join().ok()? })
    }

    /// What it means for games: in short, and then in full.
    pub fn verdict(&self) -> (&'static str, String) {
        let Some(internet) = steadiness(&self.internet) else {
            return ("No answer", "Nothing on the internet answered. A VPN or the firewall of your router may block this check.".into());
        };
        let measured = format!("The internet answers in {} ms, give or take {} ms.", internet.typical, internet.sway);
        let is_shaky = |s: &Steadiness, sway| s.lost >= 2 || s.sway > sway;
        if !is_shaky(&internet, 8) {
            return match internet.typical {
                ..=60 => ("Good for games", format!("{measured} Lag in a game then comes from its own server, or from the PC.")),
                _ => ("Steady, but slow", format!("{measured} A VPN, a mobile connection or a long way to the provider adds that much. Choose game servers close to you.")),
            };
        }
        let lost = if internet.lost > 0 { format!(" {} of {} got no answer at all.", internet.lost, self.internet.len()) } else { String::new() };
        // Many routers are slow to answer when they are asked themselves, so only blame the way there when both are shaky.
        let near = steadiness(&self.router).is_some_and(|router| is_shaky(&router, 5));
        match (near, self.kind) {
            (true, Kind::WiFi) => ("Your Wi-Fi causes lag", format!("{measured}{lost} The way to your router is already shaky. A network cable fixes that best. Otherwise, move closer or use the 5 GHz network.")),
            (true, _) => ("The way to your router causes lag", format!("{measured}{lost} Try another cable or another port, and restart the router.")),
            (false, _) => ("Your internet connection is shaky", format!("{measured}{lost} The way to your router is fine, so look for downloads on other devices, or ask your provider.")),
        }
    }
}

fn steadiness(answers: &[Option<u32>]) -> Option<Steadiness> {
    let times: Vec<u32> = answers.iter().flatten().copied().collect();
    let mut sorted = times.clone();
    sorted.sort_unstable();
    let typical = *sorted.get(sorted.len() / 2)?;
    let steps: u32 = times.windows(2).map(|two| two[0].abs_diff(two[1])).sum();
    let sway = (steps as f64 / (times.len() as f64 - 1.0).max(1.0)).round() as u32;
    Some(Steadiness { typical, sway, lost: answers.len() - times.len() })
}

// ---- DNS ----------------------------------------------------------------------------------

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct DnsChoice {
    pub name: String,
    pub detail: String,
    /// Empty means automatic: whatever the router hands out.
    pub v4: Vec<String>,
    pub v6: Vec<String>,
}

impl DnsChoice {
    pub fn is_automatic(&self) -> bool {
        self.v4.is_empty()
    }

    pub fn matches(&self, manual: &[String]) -> bool {
        self.v4.len() == manual.len() && self.v4.iter().all(|s| manual.contains(s))
    }

    pub fn own(servers: &[String]) -> Self {
        Self { name: "Your own servers".into(), detail: servers.join(" and "), v4: servers.to_vec(), v6: Vec::new() }
    }

    pub fn presets() -> Vec<Self> {
        let choice = |name: &str, detail: &str, v4: &[&str], v6: &[&str]| Self {
            name: name.into(),
            detail: detail.into(),
            v4: v4.iter().map(|s| s.to_string()).collect(),
            v6: v6.iter().map(|s| s.to_string()).collect(),
        };
        vec![
            choice("Automatic", "Uses the servers your router or provider hands out.", &[], &[]),
            choice("Cloudflare", "1.1.1.1 and 1.0.0.1", &["1.1.1.1", "1.0.0.1"], &["2606:4700:4700::1111", "2606:4700:4700::1001"]),
            choice("Google", "8.8.8.8 and 8.8.4.4", &["8.8.8.8", "8.8.4.4"], &["2001:4860:4860::8888", "2001:4860:4860::8844"]),
            choice(
                "Quad9", "9.9.9.9 and 149.112.112.112. Blocks sites known to be malicious.",
                &["9.9.9.9", "149.112.112.112"], &["2620:fe::fe", "2620:fe::9"],
            ),
        ]
    }

    /// The server to test for this choice.
    pub fn server(&self, link: &Connection) -> Option<String> {
        self.v4.first().or(link.router_dns.first()).or(link.router.as_ref()).cloned()
    }
}

/// Typical answer time in milliseconds, or None if the server did not answer.
pub fn measure_dns(server: &str) -> Option<f64> {
    let mut times = Vec::new();
    let mut missed = 0;
    for i in 0..5u16 {
        match ask_dns(server, "www.microsoft.com", 0x5A00 | i) {
            Some(ms) => times.push(ms),
            None => missed += 1,
        }
        if missed == 2 {
            break;
        }
    }
    times.sort_by(f64::total_cmp);
    times.get(times.len() / 2).copied()
}

fn ask_dns(server: &str, host: &str, salt: u16) -> Option<f64> {
    let address: IpAddr = server.parse().ok()?;
    let id = salt ^ (win::now() >> 7) as u16; // different every time, so a late answer is not taken for this one
    let query = dns_query(id, host);
    let socket = UdpSocket::bind(if address.is_ipv4() { "0.0.0.0:0" } else { "[::]:0" }).ok()?;
    socket.set_read_timeout(Some(Duration::from_secs(1))).ok()?;
    socket.connect(SocketAddr::new(address, 53)).ok()?;
    let clock = Instant::now();
    socket.send(&query).ok()?;
    let mut answer = [0u8; 1500];
    let length = socket.recv(&mut answer).ok()?;
    let ms = clock.elapsed().as_secs_f64() * 1000.0;
    let ours = length > 12 && answer[..2] == query[..2];
    (ours && answer[2] & 0x80 != 0 && answer[3] & 0x0F == 0).then_some(ms)
}

fn dns_query(id: u16, host: &str) -> Vec<u8> {
    let mut bytes = vec![(id >> 8) as u8, id as u8, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0];
    for label in host.split('.') {
        bytes.push(label.len() as u8);
        bytes.extend(label.as_bytes());
    }
    bytes.extend([0, 0, 1, 0, 1]); // an ordinary address lookup
    bytes
}

pub const SET_DNS: &str = "--set-dns";

/// The netsh commands that make the change. Only numbers and parsed addresses go in.
pub fn dns_commands(index: u32, index6: u32, v4: &[IpAddr], v6: &[IpAddr]) -> Vec<String> {
    let mut list = Vec::new();
    let mut add = |family: &str, index: u32, servers: &[IpAddr]| {
        if servers.is_empty() {
            list.push(format!("interface {family} set dnsservers name={index} source=dhcp"));
        }
        for (i, address) in servers.iter().enumerate() {
            list.push(match i {
                0 => format!("interface {family} set dnsservers name={index} source=static address={address} validate=no"),
                _ => format!("interface {family} add dnsservers name={index} address={address} index={} validate=no", i + 1),
            });
        }
    };
    add("ipv4", index, v4);
    // Going back to automatic must also undo IPv6. Otherwise only set it where IPv6 is in use.
    if index6 > 0 {
        add("ipv6", index6, if v4.is_empty() { &[] } else { v6 });
    }
    list
}

/// Changes the servers. Windows asks for permission unless the app already runs as administrator.
/// Returns false when the user said no to that prompt.
pub fn apply_dns(link: &Connection, choice: &DnsChoice) -> Result<bool, String> {
    let pack = |servers: &[String]| if servers.is_empty() { "auto".to_owned() } else { servers.join(",") };
    let arguments = [link.index.to_string(), link.index6.to_string(), pack(&choice.v4), pack(&choice.v6)];
    match win::as_admin(SET_DNS, &arguments, set_dns_from_arguments)? {
        None => return Ok(false),
        Some(0) => {}
        Some(_) => return Err("The change was refused.".into()),
    }
    flush_dns();
    Ok(true)
}

/// Runs in the elevated copy of the app: --set-dns index index6 servers servers6.
/// Returns 0 when done, 1 when Windows refused, 2 when the arguments make no sense.
pub fn set_dns_from_arguments(arguments: &[String]) -> i32 {
    let servers = |text: &str| -> Option<Vec<IpAddr>> {
        if text == "auto" { Some(Vec::new()) } else { text.split(',').map(|s| s.parse().ok()).collect() }
    };
    let parsed = match arguments {
        [index, index6, v4, v6] => (index.parse().ok(), index6.parse().ok(), servers(v4), servers(v6)),
        _ => return 2,
    };
    let (Some(index), Some(index6), Some(v4), Some(v6)) = parsed else { return 2 };
    let all_right = v4.iter().all(IpAddr::is_ipv4) && v6.iter().all(IpAddr::is_ipv6);
    if !all_right {
        return 2;
    }
    let refused = dns_commands(index, index6, &v4, &v6).iter().any(|command| {
        let arguments: Vec<String> = command.split(' ').map(String::from).collect();
        win::run_tool("netsh.exe", &arguments) != Some(0)
    });
    refused as i32
}

pub fn flush_dns() -> bool {
    // What "ipconfig /flushdns" calls. Microsoft's own list of functions leaves it out.
    #[link(name = "dnsapi")]
    unsafe extern "system" {
        fn DnsFlushResolverCache() -> windows::core::BOOL;
    }
    // SAFETY: takes no arguments.
    unsafe { DnsFlushResolverCache() }.as_bool()
}
