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
#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod platform;
#[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
mod platform {
    pub fn run(
        _id: (u16, u16),
        _pref: super::CapturePref,
        _sink: &super::Sink,
        _alive: &std::sync::atomic::AtomicBool,
    ) -> Result<(), super::Failure> {
        Err(super::Failure::Stop(
            "This build can't read the Openterface's picture: that needs macOS, Windows, or Linux.".into(),
        ))
    }
}

/// Preferred camera stream format for Openterface capture devices.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum CapturePref {
    /// Highest resolution, then highest frame rate (the default).
    #[default]
    Auto,
    /// Prefer uncompressed YUV (YUY2/NV12) for razor-sharp console and BIOS text.
    Sharp,
    /// Prefer compressed MJPEG / highest frame rate for smooth motion.
    Smooth,
}

impl CapturePref {
    pub const ALL: [CapturePref; 3] = [CapturePref::Auto, CapturePref::Sharp, CapturePref::Smooth];
    pub fn label(self) -> &'static str {
        match self {
            CapturePref::Auto => "Automatic (best size & rate)",
            CapturePref::Sharp => "Sharp text (prefer uncompressed YUV)",
            CapturePref::Smooth => "Smooth motion (prefer high-FPS MJPEG)",
        }
    }
    pub fn code(self) -> &'static str {
        match self {
            CapturePref::Auto => "auto",
            CapturePref::Sharp => "sharp",
            CapturePref::Smooth => "smooth",
        }
    }
    pub fn from_code(s: &str) -> Self {
        match s {
            "sharp" => CapturePref::Sharp,
            "smooth" => CapturePref::Smooth,
            _ => CapturePref::Auto,
        }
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
    pixel_format: Mutex<Option<String>>,
    /// Non-black active video area `(x, y, w, h)` inside the capture frame, when symmetric
    /// pillarbox or letterbox bars are detected (e.g. 4:3 VGA inside a 16:9 capture stream).
    active_rect: Mutex<Option<(u32, u32, u32, u32)>>,
    frame_seq: AtomicU32,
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
            pixel_format: Mutex::new(None),
            active_rect: Mutex::new(None),
            frame_seq: AtomicU32::new(0),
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
    pub fn pixel_format(&self) -> Option<String> {
        self.pixel_format.lock().unwrap().clone()
    }
    pub fn set_pixel_format(&self, fmt: impl Into<String>) {
        *self.pixel_format.lock().unwrap() = Some(fmt.into());
    }
    /// Detected active content rect `(x, y, w, h)` inside the capture frame, or `None` when
    /// the entire frame is active content.
    pub fn active_rect(&self) -> Option<(u32, u32, u32, u32)> {
        *self.active_rect.lock().unwrap()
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

/// Detects symmetric pillarbox or letterbox black bars in an RGBA framebuffer (`stride_px` pixels
/// per row). Returns `Some((x, y, active_w, active_h))` only when a clean bar of at least 5%
/// exists on opposing sides and the remaining active region is at least 40% of the frame.
pub fn detect_active_rect(rgba: &[u8], stride_px: usize, w: usize, h: usize) -> Option<(u32, u32, u32, u32)> {
    if w < 64 || h < 64 || stride_px < w || rgba.len() < (h - 1) * stride_px * 4 + w * 4 {
        return None;
    }
    const DARK: u8 = 16;
    let is_lit = |x: usize, y: usize| -> bool {
        let i = (y * stride_px + x) * 4;
        rgba[i] > DARK || rgba[i + 1] > DARK || rgba[i + 2] > DARK
    };
    let y_step = (h / 24).max(1);
    let x_step = (w / 24).max(1);
    let col_lit = |x: usize| (0..h).step_by(y_step).any(|y| is_lit(x, y));
    let row_lit = |y: usize| (0..w).step_by(x_step).any(|x| is_lit(x, y));

    let max_bar_x = w * 3 / 10;
    let max_bar_y = h * 3 / 10;
    let left = (0..max_bar_x).find(|&x| col_lit(x))?;
    let right_bar = (0..max_bar_x).find(|&d| col_lit(w - 1 - d))?;
    let top = (0..max_bar_y).find(|&y| row_lit(y))?;
    let bottom_bar = (0..max_bar_y).find(|&d| row_lit(h - 1 - d))?;

    // Only accept bars that are roughly symmetric (within 5% of frame) and significant (≥5%).
    let min_x = w / 20;
    let min_y = h / 20;
    let (x0, x1) = if left >= min_x && right_bar >= min_x && left.abs_diff(right_bar) <= min_x {
        (left, w - right_bar)
    } else {
        (0, w)
    };
    let (y0, y1) = if top >= min_y && bottom_bar >= min_y && top.abs_diff(bottom_bar) <= min_y {
        (top, h - bottom_bar)
    } else {
        (0, h)
    };
    let (aw, ah) = (x1.saturating_sub(x0), y1.saturating_sub(y0));
    if (x0 == 0 && y0 == 0 && aw == w && ah == h) || aw * 5 < w * 2 || ah * 5 < h * 2 {
        return None;
    }
    Some((x0 as u32, y0 as u32, aw as u32, ah as u32))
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
        let seq = s.frame_seq.fetch_add(1, Ordering::Relaxed);
        if whole || seq.is_multiple_of(30) {
            let rect = detect_active_rect(&d.rgba, FB_W, w, h);
            *s.active_rect.lock().unwrap() = rect;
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
#[allow(clippy::too_many_arguments)]
pub fn start(
    id: (u16, u16),
    pref: CapturePref,
    decoder: Arc<Mutex<TileDecoder>>,
    state: Arc<VideoState>,
    paused: Arc<AtomicBool>,
    alive: Arc<AtomicBool>,
    events: Sender<DevEvent>,
    wake: Waker,
) {
    thread::spawn(move || {
        let sink = Sink { decoder, state, paused, wake: wake.clone() };
        let result = platform::run(id, pref, &sink, &alive);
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

    #[test]
    fn detects_pillarbox_and_ignores_full_or_black_frames() {
        // 160x90 frame with 20 px black pillarbox bars on left & right (active 120x90 = 4:3).
        let (w, h) = (160usize, 90usize);
        let mut rgba = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 20..140 {
                let i = (y * w + x) * 4;
                rgba[i..i + 4].copy_from_slice(&[80, 90, 100, 255]);
            }
        }
        assert_eq!(detect_active_rect(&rgba, w, w, h), Some((20, 0, 120, 90)));

        // Full bright frame has no bars.
        let bright = vec![100u8; w * h * 4];
        assert_eq!(detect_active_rect(&bright, w, w, h), None);

        // All-black frame returns None (never collapses active region).
        let black = vec![0u8; w * h * 4];
        assert_eq!(detect_active_rect(&black, w, w, h), None);
    }
}
