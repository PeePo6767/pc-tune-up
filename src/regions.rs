//! How far away the places are where games keep their servers. Most online games rent theirs in the same few cities.

use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Place {
    pub name: &'static str,
    /// What games call the region.
    pub region: &'static str,
    /// What Amazon calls its computers there.
    code: &'static str,
}

const fn place(name: &'static str, region: &'static str, code: &'static str) -> Place {
    Place { name, region, code }
}

pub const PLACES: [Place; 16] = [
    place("Frankfurt", "Europe Central", "eu-central-1"), place("London", "Europe West", "eu-west-2"), place("Paris", "Europe West", "eu-west-3"),
    place("Stockholm", "Europe North", "eu-north-1"), place("Madrid", "Europe South", "eu-south-2"), place("Virginia", "US East", "us-east-1"),
    place("Ohio", "US Central", "us-east-2"), place("Oregon", "US West", "us-west-2"), place("São Paulo", "South America", "sa-east-1"),
    place("Dubai", "Middle East", "me-central-1"), place("Cape Town", "Africa", "af-south-1"), place("Mumbai", "India", "ap-south-1"),
    place("Singapore", "Southeast Asia", "ap-southeast-1"), place("Tokyo", "Japan", "ap-northeast-1"), place("Seoul", "Korea", "ap-northeast-2"),
    place("Sydney", "Oceania", "ap-southeast-2"),
];

/// A place, and how many milliseconds away it is.
pub type Distance = (Place, u32);

/// Asks every place at the same time. The nearest comes first, and those that don't answer are left out.
pub fn measure() -> Vec<Distance> {
    let real = |place: &Place| format!("dynamodb.{}.amazonaws.com:443", place.code).to_socket_addrs().ok()?.find(SocketAddr::is_ipv4);
    measure_at(&PLACES, real)
}

/// The same with other addresses, for tests.
pub fn measure_at(places: &[Place], address: impl Fn(&Place) -> Option<SocketAddr> + Sync) -> Vec<Distance> {
    let mut found: Vec<Distance> = std::thread::scope(|s| {
        let asked: Vec<_> = places.iter().map(|place| (place, s.spawn(|| distance(address(place)?)))).collect();
        asked.into_iter().filter_map(|(place, answer)| Some((*place, answer.join().ok()??))).collect()
    });
    found.sort_by_key(|(_, ms)| *ms);
    found
}

/// Opens a connection a few times and closes it again, without sending anything. The quickest one counts:
/// the others waited for something on the way.
fn distance(address: SocketAddr) -> Option<u32> {
    const TIMES: usize = 5;
    const PATIENCE: Duration = Duration::from_millis(1500);
    let once = || {
        let start = Instant::now();
        TcpStream::connect_timeout(&address, PATIENCE).ok().map(|_| start.elapsed())
    };
    let first = once()?; // one that doesn't answer now won't do so later
    let best = (1..TIMES).filter_map(|_| once()).min().map_or(first, |b| b.min(first));
    Some((best.as_secs_f64() * 1000.0).round().max(1.0) as u32)
}

/// What the nearest place means for playing.
pub fn verdict(all: &[Distance]) -> (String, String) {
    let Some((nearest, ms)) = all.first() else {
        return ("No answer".into(), "None of the places could be reached. This PC may be offline.".into());
    };
    let feel = match ms {
        0..=40 => "which is great for any game",
        41..=80 => "which is fine for most games",
        81..=130 => "which you can notice in fast games",
        _ => "which is slow for fast games",
    };
    let title = format!("{} is nearest", nearest.name);
    (title, format!("It answers in {ms} ms, {feel}. Pick {} where a game lets you choose a region.", nearest.region))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_nearest_place_that_answers_wins() {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let open = server.local_addr().unwrap();
        // Bound but not listening, so it refuses at once.
        let found = measure_at(&PLACES, |p| match p.name {
            "Tokyo" | "Paris" => Some(open),
            _ => None,
        });
        assert_eq!(found.len(), 2);
        assert!(found.iter().all(|(p, ms)| ["Tokyo", "Paris"].contains(&p.name) && *ms < 200), "{found:?}");
        let [paris, tokyo] = ["Paris", "Tokyo"].map(|n| PLACES.into_iter().find(|p| p.name == n).unwrap());
        let (title, detail) = verdict(&[(paris, 18), (tokyo, 240)]);
        assert_eq!((title.as_str(), detail.as_str()), ("Paris is nearest", "It answers in 18 ms, which is great for any game. Pick Europe West where a game lets you choose a region."));
        assert_eq!(verdict(&[]).0, "No answer");
    }
}
