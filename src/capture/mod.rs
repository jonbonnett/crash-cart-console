//! The Openterface's picture. Its video chip is a webcam as far as the computer is concerned,
//! so the picture is read through the system's own camera support: AVFoundation on a Mac
//! (`mac.rs`), Media Foundation on Windows (`windows.rs`). Both ask for 32-bit BGRA pixels,
//! which the system decodes from whatever the chip sends (MJPEG or YUV), and hand each frame to
//! `Sink::frame`, which copies it into the same picture the dongle's stream fills.

use crate::proto::{TileDecoder, FB_H, FB_W};
use crate::usbdev::{DevEvent, Waker};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

#[cfg(target_os = "macos")]
#[path = "mac.rs"]
mod platform;
#[cfg(windows)]
#[path = "windows.rs"]
mod platform;
#[cfg(not(any(target_os = "macos", windows)))]
mod platform {
    pub fn run(_id: (u16, u16), _sink: &super::Sink, _alive: &std::sync::atomic::AtomicBool) -> Result<(), super::Failure> {
        Err(super::Failure::Stop("This build can't read the Openterface's picture: that needs the Mac or Windows app.".into()))
    }
}

/// Why the picture stopped.
pub enum Failure {
    /// Passing trouble (unplugged, not ready yet): the app tries again by itself.
    Gone(String),
    /// Something the user has to sort out first (e.g. camera permission).
    Stop(String),
}

/// What the picture is doing, for the status the console asks for.
pub struct VideoState {
    w: AtomicU32,
    h: AtomicU32,
    /// The capture format's frame rate, in thousandths.
    rate_milli: AtomicU32,
    started: Instant,
    last_frame: Mutex<Option<Instant>>,
    /// Frames counted this second, and the count for the second before.
    fps: Mutex<(Instant, u32, u8)>,
    name: Mutex<Option<String>>,
    /// The console asked for a whole frame: mark all of the next one as changed.
    pub whole_frame_wanted: AtomicBool,
}

impl Default for VideoState {
    fn default() -> Self {
        Self {
            w: AtomicU32::new(0),
            h: AtomicU32::new(0),
            rate_milli: AtomicU32::new(0),
            started: Instant::now(),
            last_frame: Mutex::new(None),
            fps: Mutex::new((Instant::now(), 0, 0)),
            name: Mutex::new(None),
            whole_frame_wanted: AtomicBool::new(true),
        }
    }
}

impl VideoState {
    pub fn size(&self) -> (u32, u32) {
        (self.w.load(Ordering::Relaxed), self.h.load(Ordering::Relaxed))
    }
    pub fn rate(&self) -> f64 {
        self.rate_milli.load(Ordering::Relaxed) as f64 / 1000.0
    }
    pub fn fps(&self) -> u8 {
        self.fps.lock().unwrap().2
    }
    pub fn camera_name(&self) -> Option<String> {
        self.name.lock().unwrap().clone()
    }
    /// The dongle's "no video" code: 0 while frames come in, 99 ("not known yet") while the
    /// camera starts, 1 ("no video signal") when they stop.
    pub fn no_video(&self) -> u8 {
        match *self.last_frame.lock().unwrap() {
            Some(t) if t.elapsed() < Duration::from_secs(2) => 0,
            Some(_) => 1,
            None if self.started.elapsed() < Duration::from_secs(8) => 99,
            None => 1,
        }
    }
    /// The capture format chosen: the camera's name, its size and its frame rate.
    pub fn set_format(&self, name: String, w: u32, h: u32, rate: f64) {
        *self.name.lock().unwrap() = Some(name);
        self.w.store(w.min(FB_W as u32), Ordering::Relaxed);
        self.h.store(h.min(FB_H as u32), Ordering::Relaxed);
        self.rate_milli.store((rate * 1000.0).round() as u32, Ordering::Relaxed);
    }
}

/// Where the platform code puts each frame.
pub struct Sink {
    decoder: Arc<Mutex<TileDecoder>>,
    pub state: Arc<VideoState>,
    paused: Arc<AtomicBool>,
    wake: Waker,
}

impl Sink {
    /// One frame of `w` x `h` BGRA pixels; `row(y)` gives row `y` (at least `w * 4` bytes).
    pub fn frame<'a>(&self, w: usize, h: usize, row: impl Fn(usize) -> &'a [u8]) {
        let s = &self.state;
        *s.last_frame.lock().unwrap() = Some(Instant::now());
        {
            let mut f = s.fps.lock().unwrap();
            f.1 += 1;
            if f.0.elapsed() >= Duration::from_secs(1) {
                *f = (Instant::now(), 0, f.1.min(255) as u8);
            }
        }
        // Minimised: nothing to draw, but the picture still counts as there.
        if self.paused.load(Ordering::Relaxed) {
            return;
        }
        let (w, h) = (w.min(FB_W), h.min(FB_H));
        let mut whole = s.whole_frame_wanted.swap(false, Ordering::SeqCst);
        if s.size() != (w as u32, h as u32) {
            s.w.store(w as u32, Ordering::Relaxed);
            s.h.store(h as u32, Ordering::Relaxed);
            whole = true;
        }
        let mut d = self.decoder.lock().unwrap();
        for y in 0..h {
            d.put_bgra_row(y, &row(y)[..w * 4]);
        }
        if whole {
            d.mark_all();
        }
        drop(d);
        (self.wake)();
    }
}

/// Whether a camera is this Openterface's video chip. A Mac names a USB camera's model like
/// "UVC Camera VendorID_13407 ProductID_8498"; Windows puts "vid_345f&pid_2132" in its device
/// path. Either is passed as `id_text`.
/// A product of 0 means any product from that maker (the video id wasn't known).
pub fn is_device(id_text: &str, name: &str, id: (u16, u16)) -> bool {
    let t = id_text.to_ascii_lowercase();
    let any = id.1 == 0;
    let mac = t.contains(&format!("vendorid_{} ", id.0)) || t.ends_with(&format!("vendorid_{}", id.0));
    let mac = mac && (any || t.contains(&format!("productid_{}", id.1)));
    let win = t.contains(&format!("vid_{:04x}", id.0)) && (any || t.contains(&format!("pid_{:04x}", id.1)));
    // Older systems may not say: go by the name the chip gives.
    let n = name.to_ascii_lowercase();
    let named = t.is_empty()
        && ["openterface", "ms2130", "ms2109", "macrosilicon"].iter().any(|k| n.contains(k));
    mac || win || named
}

/// Starts reading the picture on a thread of its own. It stops when `alive` goes false; if
/// it fails, it says why through `events` and ends the link.
pub fn start(
    id: (u16, u16),
    decoder: Arc<Mutex<TileDecoder>>,
    state: Arc<VideoState>,
    paused: Arc<AtomicBool>,
    alive: Arc<AtomicBool>,
    events: Sender<DevEvent>,
    wake: Waker,
) {
    thread::spawn(move || {
        let sink = Sink { decoder, state, paused, wake: wake.clone() };
        let result = platform::run(id, &sink, &alive);
        let event = match result {
            Ok(()) => return,
            Err(Failure::Gone(why)) => DevEvent::Gone(why),
            Err(Failure::Stop(why)) => DevEvent::Stop(why),
        };
        if alive.swap(false, Ordering::SeqCst) {
            let _ = events.send(event);
            wake();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_the_kvm_go_camera() {
        let id = (0x345F, 0x2132);
        assert!(is_device("UVC Camera VendorID_13407 ProductID_8498", "Openterface", id));
        assert!(is_device(r"\\?\usb#vid_345f&pid_2132&mi_00#7&1234#{e5323777}", "KVM-GO", id));
        assert!(!is_device("UVC Camera VendorID_1452 ProductID_34068", "FaceTime HD Camera", id));
        assert!(!is_device(r"\\?\usb#vid_046d&pid_085b", "Logitech", id));
        let any = (0x345F, 0);
        assert!(is_device("UVC Camera VendorID_13407 ProductID_8457", "USB2.0 HUB", any));
        assert!(is_device(r"\\?\usb#vid_345f&pid_2109&mi_00", "USB Video", any));
        assert!(!is_device("UVC Camera VendorID_1452 ProductID_34068", "FaceTime HD Camera", any));
    }

    #[test]
    fn frames_fill_the_picture() {
        let decoder = Arc::new(Mutex::new(TileDecoder::default()));
        let state = Arc::new(VideoState::default());
        let sink = Sink { decoder: decoder.clone(), state: state.clone(), paused: Arc::new(AtomicBool::new(false)), wake: Arc::new(|| {}) };
        assert_eq!(state.no_video(), 99);
        let row = vec![0x40u8; 32 * 4];
        sink.frame(32, 2, |_| &row);
        assert_eq!(state.size(), (32, 2));
        assert_eq!(state.no_video(), 0);
        assert_eq!(&decoder.lock().unwrap().rgba[..4], &[0x40, 0x40, 0x40, 255]);
    }
}
