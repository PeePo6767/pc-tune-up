//! How often the mouse says where it is, and the setting that makes it speed up.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

use windows::Win32::UI::Input::{RAWINPUTDEVICE, RAWINPUTDEVICE_FLAGS, RIDEV_INPUTSINK, RIDEV_REMOVE, RegisterRawInputDevices};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::w;

/// The first number is reports per second right now, and the second how far the check is, from 0 to 1.
pub type Progress = (u32, f32);

/// Something that measures: what stops it, and who hears how far it is.
pub type Measure = fn(&AtomicBool, &dyn Fn(Progress)) -> Result<u32, Trouble>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Trouble {
    Stopped,
    /// Nobody moved the mouse.
    NotMoved,
    Refused,
}

/// Windows collects this much before the rate is worked out.
const SLICE: Duration = Duration::from_millis(100);
/// How many slices with movement are enough.
const ENOUGH: usize = 30;
const PATIENCE: Duration = Duration::from_secs(15);

/// Counts the reports of the mouse while the user moves it. Takes about three seconds of movement.
pub fn measure(stop: &AtomicBool, progress: &dyn Fn(Progress)) -> Result<u32, Trouble> {
    let ears = Ears::open().ok_or(Trouble::Refused)?;
    let start = Instant::now();
    let mut slices: Vec<u32> = Vec::new();
    while slices.len() < ENOUGH {
        if stop.load(Relaxed) {
            return Err(Trouble::Stopped);
        }
        if start.elapsed() > PATIENCE {
            return Err(Trouble::NotMoved);
        }
        let from = Instant::now();
        let reports = ears.count(SLICE);
        let rate = (reports as f64 / from.elapsed().as_secs_f64()).round() as u32;
        // A resting hand shakes a little. That is no movement.
        const MOVING: u32 = 40;
        if rate >= MOVING {
            slices.push(rate);
        }
        progress((rate, slices.len() as f32 / ENOUGH as f32));
    }
    drop(ears);
    Ok(rate(&slices))
}

/// The rate the mouse is set to. Slow movement leaves reports out, so the fastest slices count.
pub fn rate(slices: &[u32]) -> u32 {
    const USUAL: [u32; 7] = [125, 250, 500, 1000, 2000, 4000, 8000];
    let mut sorted = slices.to_vec();
    sorted.sort_unstable();
    let fast = sorted.get(sorted.len() * 9 / 10).or(sorted.last()).copied().unwrap_or(0);
    USUAL.into_iter().find(|usual| fast.abs_diff(*usual) * 100 <= usual * 15).unwrap_or(fast)
}

/// What that means for playing.
pub fn verdict(rate: u32) -> (&'static str, &'static str) {
    match rate {
        ..=180 => ("That is slow for games", "Up to 8 thousandths of a second pass before the PC hears about a movement. A gaming mouse can do 1,000 reports. Look for the polling rate in its app."),
        181..=700 => ("That is good", "If your mouse can do 1,000 reports, you can set that as the polling rate in its app. The difference is small."),
        701..=2500 => ("That is as fast as games need", "The PC hears about every movement within a thousandth of a second."),
        _ => ("That is very fast", "It also keeps the processor busy. If a game stutters while you look around, set the polling rate to 1,000 in the app of the mouse."),
    }
}

/// A window that nobody sees. Windows tells it about every report of the mouse.
struct Ears(windows::Win32::Foundation::HWND);

const MOUSE: RAWINPUTDEVICE = RAWINPUTDEVICE { usUsagePage: 1, usUsage: 2, dwFlags: RAWINPUTDEVICE_FLAGS(0), hwndTarget: windows::Win32::Foundation::HWND(std::ptr::null_mut()) };

impl Ears {
    fn open() -> Option<Self> {
        // SAFETY: a window of a kind that Windows brings along. It lives on this thread until it is dropped.
        unsafe {
            let window = CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!("Mouse check"), WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, None, None).ok()?;
            let ears = Self(window);
            RegisterRawInputDevices(&[RAWINPUTDEVICE { dwFlags: RIDEV_INPUTSINK, hwndTarget: window, ..MOUSE }], size_of::<RAWINPUTDEVICE>() as u32).ok()?;
            Some(ears)
        }
    }

    /// How many reports arrive within this time.
    fn count(&self, time: Duration) -> u32 {
        let until = Instant::now() + time;
        let mut reports = 0;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return reports;
            }
            // SAFETY: the message is a local, and the window belongs to this thread.
            unsafe {
                MsgWaitForMultipleObjectsEx(None, left.as_millis().max(1) as u32, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
                let mut message = MSG::default();
                // Not all at once, so a fast mouse can't keep this from looking at the time.
                for _ in 0..64 {
                    if !PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                        break;
                    }
                    reports += (message.message == WM_INPUT) as u32;
                    DispatchMessageW(&message);
                }
            }
        }
    }
}

impl Drop for Ears {
    fn drop(&mut self) {
        // SAFETY: undoes what `open` did, on the same thread.
        unsafe {
            let _ = RegisterRawInputDevices(&[RAWINPUTDEVICE { dwFlags: RIDEV_REMOVE, ..MOUSE }], size_of::<RAWINPUTDEVICE>() as u32);
            let _ = DestroyWindow(self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rate_is_what_the_mouse_is_set_to() {
        assert_eq!(rate(&[990, 1010, 1000, 400, 970, 1000, 1020, 90, 1000, 1000]), 1000, "slow movement does not count");
        assert_eq!(rate(&[120, 130, 128, 125, 60]), 125);
        assert_eq!(rate(&[330; 30]), 330, "one that fits nothing is shown as it is");
        assert_eq!((rate(&[]), rate(&[7600; 30])), (0, 8000));
        assert!(verdict(125).0.contains("slow") && verdict(500).0.contains("good") && verdict(1000).0.contains("as fast") && verdict(8000).0.contains("very fast"));
    }
}
