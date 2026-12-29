//! Numbers as people read them.

pub fn size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let b = bytes as f64;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if b < KB * KB {
        format!("{:.0} KB", b / KB)
    } else if b < 1000.0 * KB * KB {
        format!("{:.0} MB", b / KB / KB)
    } else {
        format!("{:.1} GB", b / KB / KB / KB)
    }
}

/// Such as "2 h 5 min". Nobody cares about the seconds of a game.
pub fn time(seconds: f64) -> String {
    match (seconds / 60.0) as u64 {
        0 => "less than a minute".into(),
        minutes @ 1..60 => format!("{minutes} min"),
        minutes if minutes % 60 == 0 => format!("{} h", number(minutes / 60)),
        minutes => format!("{} h {} min", number(minutes / 60), minutes % 60),
    }
}

/// 1234567 becomes 1,234,567.
pub fn number(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

pub fn count(n: u64, noun: &str) -> String {
    format!("{} {noun}{}", number(n), if n == 1 { "" } else { "s" })
}

pub fn percent(share: f64) -> String {
    format!("{:.0}%", share * 100.0)
}

pub fn speed(bits_per_second: f64) -> String {
    let mbps = bits_per_second / 1e6;
    if mbps >= 1000.0 {
        format!("{} Gbps", format!("{:.1}", mbps / 1000.0).trim_end_matches(".0"))
    } else if mbps >= 10.0 || mbps < 0.05 {
        format!("{mbps:.0} Mbps")
    } else {
        format!("{mbps:.1} Mbps")
    }
}

/// The first few names, and how many more there are.
pub fn names(all: &[&str], most: usize) -> String {
    match all.len().checked_sub(most) {
        None | Some(0) => all.join(", "),
        Some(more) => format!("{} and {more} more", all[..most].join(", ")),
    }
}
