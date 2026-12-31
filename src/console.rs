//! The console window: the server's screen and the logic behind the controls. The chrome
//! (toolbar, Settings window, keyboard viewer, alerts) is in `chrome`: the Mac look in
//! `chrome.rs`, the Windows (Fluent 2) look in `fluent/chrome.rs`. What the commands do is in
//! `commands`, the Mac menu bar in `macmenu`, the dongle's protocol in `proto` and the USB link
//! in `usbdev`.

#[cfg_attr(not(any(windows, feature = "fluent-preview")), path = "chrome.rs")]
#[cfg_attr(any(windows, feature = "fluent-preview"), path = "fluent/chrome.rs")]
mod chrome;
#[path = "commands.rs"]
mod commands;
#[path = "textgrab.rs"]
mod textgrab;

use crate::proto::{self, Status, TileDecoder, FB_H, FB_W};
use crate::files;
use crate::macmenu::MacMenu;
use crate::theme::{accent, alpha, bg, good, muted, text, warn};
use commands::SettingsTab;
use crate::usbdev::{self, DevEvent, Dongle};
use eframe::egui::{self, Color32, Pos2, Rect, RichText, Rounding, Sense, Stroke, Vec2};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq)]
enum Zoom {
    Fit,
    Scale(f32),
}
#[derive(Clone, Copy, PartialEq)]
enum ModState {
    Once,
    Held,
}

#[derive(Default)]
struct DevState {
    fpga_loaded: bool,
    fpga_loading: bool,
    fpga_total: usize,
    fpga_base: usize,
    fpga_done_at: Option<Instant>,
    fpga_powered: bool,
    kbd_type: Option<u8>,
    km_okay: bool,
    leds: u8,
    no_video: u8,
    w: u16,
    h: u16,
    hz: u8,
    bps: f64,
    fps: u8,
    misc: Option<[u8; 9]>,
    cooked: [i32; 9],
    versions: Vec<(String, String)>,
    need_versions: bool,
    main_stamp: Option<u32>,
    ddc_which: u8,
    vmode_text: Option<String>,
    /// Openterface KVM-Go: where its USB drive is (true: on the server), once it has said.
    drive_on_server: Option<bool>,
}

/// Steps the app takes, on its own, when the dongle reports a picture size no server sends
/// (it measured the signal while the server was switching modes). See `check_mode_fix`.
struct ModeFix {
    /// The misread mode, as `mode_key` writes it.
    key: String,
    /// 0 and 1: reset the video engine; 2: load the FPGA again (what a replug does); 3: give up.
    step: u8,
    /// When to take the next step.
    at: Instant,
    /// Give up waiting when the picture stays away this long.
    started: Instant,
}

/// How the local mouse pointer is displayed over live server video in Absolute mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(super) enum CursorStyle {
    #[default]
    Dot,
    Hidden,
    System,
}

impl CursorStyle {
    pub(super) const ALL: [CursorStyle; 3] = [CursorStyle::Dot, CursorStyle::Hidden, CursorStyle::System];
    pub(super) fn label(self) -> &'static str {
        match self {
            CursorStyle::Dot => "Subtle dot (avoids double cursor)",
            CursorStyle::Hidden => "Hidden (server pointer only)",
            CursorStyle::System => "System crosshair",
        }
    }
    pub(super) fn code(self) -> &'static str {
        match self {
            CursorStyle::Dot => "dot",
            CursorStyle::Hidden => "hidden",
            CursorStyle::System => "system",
        }
    }
    pub(super) fn from_code(s: &str) -> Self {
        match s {
            "hidden" => CursorStyle::Hidden,
            "system" => CursorStyle::System,
            _ => CursorStyle::Dot,
        }
    }
}

pub struct Console {
    decoder: Arc<Mutex<TileDecoder>>,
    dongle: Option<Dongle>,
    st: DevState,
    data_dir: Option<PathBuf>,
    folder_text: String,
    texture: Option<egui::TextureHandle>,
    ctx: Option<egui::Context>,
    active: (usize, usize),
    zoom: Zoom,
    pan: Vec2,
    pin_toolbar: bool,
    cursor_style: CursorStyle,
    show_settings: bool,
    show_keyboard: bool,
    overlay: Option<String>,
    progress: Option<(String, f32)>,
    message: String,
    last_scan: Instant,
    auto_connect: bool,
    first_seen: Option<Instant>,
    open_failures: u32,
    usb_seen: Vec<usbdev::Seen>,
    /// All crash-cart adapters seen in the most recent USB scan: `(id, display_label)`.
    adapters: Vec<(String, String)>,
    preferred_adapter: Option<String>,
    active_adapter_id: Option<String>,
    openterface_video_id: Option<(u16, u16)>,
    capture_pref: crate::capture::CapturePref,
    crop_mode: proto::CropMode,
    kb_layout: proto::KeyboardLayout,
    toast_text: String,
    toast_at: Instant,
    /// Why the connection last dropped by itself, shown as the toolbar status's help tag
    /// rather than as a notice (it happens every time the server restarts).
    quiet_note: String,
    status_retry: Option<Instant>,
    last_status_poll: Instant,
    mode_fix: Option<ModeFix>,
    /// Misread modes the automatic fix couldn't clear, so it isn't tried again and again.
    mode_fix_gave_up: BTreeSet<String>,
    // keyboard
    kb_focus: bool,
    /// Windows: whether the keyboard hook was sending keys to the server last frame.
    #[cfg(windows)]
    hooked: bool,
    /// Windows: last seen hook event count, to distinguish injected keys from a dropped hook.
    #[cfg(windows)]
    hook_events_seen: u32,
    /// Windows: rate-limits re-arming the low-level keyboard hook.
    #[cfg(windows)]
    last_rearm: Instant,
    held: BTreeSet<u8>,
    prev_mods: [bool; 4],
    vmods: BTreeMap<u8, ModState>,
    scheduled: Vec<(Instant, Vec<u8>)>,
    /// When the last key was let go: "everything is up" is said once more shortly after, in
    /// case the first one was lost on the way (a server whose key-up never arrives keeps
    /// repeating that key, e.g. racing down a boot menu).
    confirm_up: std::cell::Cell<Option<(Instant, u8)>>,
    /// Openterface: when this computer's key repeat last tapped a held key.
    last_repeat_tap: Instant,
    repeat: Option<(u8, Duration, Instant, String)>,
    repeat_key: usize,
    repeat_every: usize,
    // mouse
    rel_mode: bool,
    locked: bool,
    buttons: u8,
    pos: (i32, i32),
    pending: bool,
    dx: i32,
    dy: i32,
    fx: f32,
    fy: f32,
    dz: i32,
    wheel_acc: f32,
    dh: i32,
    hpan_acc: f32,
    last_send: Instant,
    mouse_hz: u32,
    sensitivity: f32,
    lefty: bool,
    // keep-awake mouse jiggler
    keep_awake: bool,
    last_jiggle: Instant,
    jiggle_dir: i32,
    // clip recording & rolling 15s boot buffer
    recorder: crate::clip::Recorder,
    clip_saving: Option<std::sync::mpsc::Receiver<Result<PathBuf, String>>>,
    // optional Openterface HDMI/DP audio monitor
    audio: Option<crate::audio::AudioMonitor>,
    audio_enabled: bool,
    audio_volume: f32,
    // opt-in GitHub update check
    update_rx: Option<std::sync::mpsc::Receiver<crate::update::UpdateResult>>,
    update_status: Option<crate::update::UpdateResult>,
    // remembered window geometry
    last_win_geom: Option<([i32; 2], Option<[i32; 2]>)>,
    // firmware
    firmware_prompt: Option<Vec<u8>>,
    installing_until: Option<Instant>,
    // screenshot mode
    screenshot: Option<PathBuf>,
    frames: u32,
    shot_requested: bool,
    quit_at: Option<Instant>,
    fullscreen: bool,
    // minimal toolbar
    bar_until: Instant,
    bar_rect: Option<Rect>,
    show_type: bool,
    type_text: String,
    type_enter: bool,
    mask_type_text: bool,
    snippets: Vec<(String, String)>,
    snippet_name: String,
    // picture rate actually shown
    shown_fps: u32,
    fps_count: u32,
    fps_at: Instant,
    tex_nearest: bool,
    shown_scale: f32,
    vkb_rect: Option<Rect>,
    type_rect: Option<Rect>,
    type_focus: bool,
    title: String,
    settings_tab: SettingsTab,
    menu: Option<MacMenu>,
    menu_tried: bool,
    popup: u8,
    popup_rect: Option<Rect>,
    type_button: Option<Rect>,
    /// The Mac Settings window's height (fits its pane); Windows Settings is resizable.
    #[cfg_attr(any(windows, feature = "fluent-preview"), allow(dead_code))]
    settings_height: f32,
    /// The Settings choices as last written to the preferences file.
    saved_prefs: String,
    /// Text from Screen: choosing an area, reading it, and the text read.
    grab: textgrab::TextGrab,
    grab_button: Option<Rect>,
    grab_rect: Option<Rect>,
}

const REPEAT_KEYS: [(&str, u8); 10] = [("F1", 0x3A), ("F2", 0x3B), ("F8", 0x41), ("F10", 0x43), ("F11", 0x44),
    ("F12", 0x45), ("Del", 0x4C), ("Esc", 0x29), ("Enter", 0x28), ("Space", 0x2C)];
use crate::keyflow::{KEY_UP_AGAIN, REPEAT_TAP_EVERY};
const REPEAT_EVERY: [(&str, u64); 4] = [("0.25 s", 250), ("0.5 s", 500), ("1 s", 1000), ("2 s", 2000)];

impl Console {
    pub fn new(data_dir: Option<PathBuf>, screenshot: Option<PathBuf>, quit_at: Option<Instant>) -> Self {
        let shooting = screenshot.is_some();
        let mut recorder = crate::clip::Recorder::default();
        recorder.rolling_enabled = files::saved::<bool>("rolling_clip").unwrap_or(false);
        let preferred_adapter = files::saved::<String>("preferred_adapter").filter(|s| !s.is_empty());
        Self {
            decoder: Arc::new(Mutex::new(TileDecoder::default())),
            dongle: None,
            st: DevState { no_video: 99, need_versions: true, ..Default::default() },
            folder_text: data_dir.as_ref().map(|d| d.display().to_string()).unwrap_or_default(),
            data_dir,
            texture: None,
            ctx: None,
            active: (1024, 768),
            zoom: Zoom::Fit,
            pan: Vec2::ZERO,
            pin_toolbar: files::saved::<bool>("pin_toolbar").unwrap_or(false),
            cursor_style: files::saved::<String>("cursor_style").map(|s| CursorStyle::from_code(&s)).unwrap_or_default(),
            show_settings: false,
            show_keyboard: false,
            overlay: None,
            progress: None,
            message: String::new(),
            last_scan: Instant::now() - Duration::from_secs(5),
            auto_connect: !shooting,
            first_seen: None,
            open_failures: 0,
            usb_seen: Vec::new(),
            adapters: Vec::new(),
            preferred_adapter,
            active_adapter_id: None,
            openterface_video_id: None,
            capture_pref: files::saved::<String>("capture_pref").map(|s| crate::capture::CapturePref::from_code(&s)).unwrap_or_default(),
            crop_mode: files::saved::<String>("crop_mode").map(|s| proto::CropMode::from_code(&s)).unwrap_or_default(),
            kb_layout: files::saved::<String>("keyboard_layout").map(|s| proto::KeyboardLayout::from_code(&s)).unwrap_or_default(),
            toast_text: String::new(),
            toast_at: Instant::now(),
            quiet_note: String::new(),
            status_retry: None,
            last_status_poll: Instant::now(),
            mode_fix: None,
            mode_fix_gave_up: BTreeSet::new(),
            kb_focus: false,
            #[cfg(windows)]
            hooked: false,
            #[cfg(windows)]
            hook_events_seen: 0,
            #[cfg(windows)]
            last_rearm: Instant::now() - Duration::from_secs(1),
            held: BTreeSet::new(),
            prev_mods: [false; 4],
            vmods: BTreeMap::new(),
            scheduled: Vec::new(),
            confirm_up: std::cell::Cell::new(None),
            last_repeat_tap: Instant::now(),
            repeat: None,
            repeat_key: files::saved::<usize>("one_tap_key").filter(|i| *i < REPEAT_KEYS.len()).unwrap_or(0), // F1
            repeat_every: files::saved::<usize>("one_tap_every").filter(|i| *i < REPEAT_EVERY.len()).unwrap_or(2), // 1 s
            rel_mode: false,
            locked: false,
            buttons: 0,
            pos: (0, 0),
            pending: false,
            dx: 0,
            dy: 0,
            fx: 0.0,
            fy: 0.0,
            dz: 0,
            wheel_acc: 0.0,
            dh: 0,
            hpan_acc: 0.0,
            last_send: Instant::now(),
            mouse_hz: files::saved::<u32>("mouse_hz").filter(|hz| [60, 125, 250].contains(hz)).unwrap_or(125),
            sensitivity: files::saved::<f32>("tracking_speed").map(|v| v.clamp(0.25, 3.0)).unwrap_or(1.0),
            lefty: files::saved::<bool>("swap_buttons").unwrap_or(false),
            keep_awake: false,
            last_jiggle: Instant::now(),
            jiggle_dir: 1,
            recorder,
            clip_saving: None,
            audio: None,
            audio_enabled: false,
            audio_volume: 0.8,
            update_rx: None,
            update_status: None,
            last_win_geom: None,
            firmware_prompt: None,
            installing_until: None,
            screenshot,
            frames: 0,
            shot_requested: false,
            quit_at,
            fullscreen: false,
            bar_until: Instant::now() + Duration::from_secs(3),
            bar_rect: None,
            show_type: false,
            type_text: String::new(),
            type_enter: false,
            mask_type_text: files::saved::<bool>("mask_type_text").unwrap_or(false),
            snippets: files::saved_snippets(),
            snippet_name: String::new(),
            shown_fps: 0,
            fps_count: 0,
            fps_at: Instant::now(),
            tex_nearest: false,
            shown_scale: 1.0,
            vkb_rect: None,
            type_rect: None,
            type_focus: false,
            title: String::new(),
            settings_tab: files::saved::<String>("settings_pane").map(|n| SettingsTab::from_name(&n)).unwrap_or_default(),
            menu: None,
            menu_tried: false,
            popup: 0,
            popup_rect: None,
            type_button: None,
            settings_height: 330.0,
            saved_prefs: String::new(),
            grab: Default::default(),
            grab_button: None,
            grab_rect: None,
        }
    }

    fn connected(&self) -> bool {
        self.dongle.is_some()
    }
    /// An Openterface KVM-Go (or Mini-KVM) rather than the StarTech dongle: its picture is
    /// digital and needs none of the dongle's picture settings, files or firmware.
    pub(crate) fn openterface(&self) -> bool {
        self.dongle.as_ref().is_some_and(|d| d.kind == usbdev::Kind::Openterface)
    }
    /// Whether the connected adapter has a USB drive to switch (the KVM-Go, once it answered).
    pub(crate) fn has_drive(&self) -> bool {
        self.openterface() && self.st.drive_on_server.is_some()
    }
    /// Moves the KVM-Go's USB drive to the server or to this computer.
    pub(crate) fn set_drive(&mut self, to_server: bool) {
        if self.st.drive_on_server == Some(to_server) {
            return;
        }
        self.send(proto::drive_msg(to_server));
        self.message = format!("Moving the USB drive to {}…", if to_server { "the server" } else { crate::platform::THIS_COMPUTER });
    }
    fn drive_text(on_server: bool) -> String {
        if on_server {
            "The USB drive is on the server now.".into()
        } else {
            format!("The USB drive is on {} now.", crate::platform::THIS_COMPUTER)
        }
    }
    /// The adapter's short name for messages.
    pub(crate) fn adapter_name(&self) -> &'static str {
        self.dongle.as_ref().map(|d| d.name).unwrap_or("dongle")
    }
    fn send(&self, m: Vec<u8>) {
        if let [b'k', usage, _, down, all_up] = m[..] {
            self.confirm_up.set(match (down, all_up) {
                (0, 1) => Some((Instant::now() + KEY_UP_AGAIN, usage)),
                (0, _) => self.confirm_up.get(),
                _ => None,
            });
        }
        if let Some(d) = &self.dongle {
            d.send(m);
        }
    }
    fn cmd(&self, c: u8) {
        self.send(vec![c]);
    }

    // ------------------------------------------------------------ connection
    fn try_connect(&mut self, by_hand: bool) {
        let (all_found, seen) = usbdev::scan_all();
        self.usb_seen = seen;
        self.adapters = all_found.iter().map(|f| (f.id(), f.label())).collect();
        let chosen = self
            .preferred_adapter
            .as_deref()
            .and_then(|pref| all_found.iter().find(|f| f.id() == pref))
            .or_else(|| all_found.first());
        let Some(found) = chosen else {
            self.first_seen = None;
            let other = self.usb_seen.iter().find(|s| s.same_maker && !s.ours).map(|s| s.label.clone());
            if by_hand {
                let why = match other {
                    Some(l) => format!("Found a device from the same maker, but not the crash cart dongle:\n{l}"),
                    None => format!(
                        "No dongle or Openterface KVM-Go found. Check both cables. On a USB hub, try a powered hub\nor a port directly on {pc} (the dongle needs full power).\nSettings → USB devices shows everything {pc} can see.",
                        pc = crate::platform::THIS_COMPUTER
                    ),
                };
                self.overlay = Some(why.clone());
                self.message = why.lines().next().unwrap_or("").into();
            }
            return;
        };
        // Behind a hub the dongle can take a moment to be ready after it appears.
        if !by_hand {
            let first = *self.first_seen.get_or_insert_with(Instant::now);
            if first.elapsed() < Duration::from_millis(800) {
                return;
            }
        }
        let wake: usbdev::Waker = match &self.ctx {
            Some(c) => {
                let c = c.clone();
                std::sync::Arc::new(move || c.request_repaint())
            }
            None => std::sync::Arc::new(|| {}),
        };
        let adapter_id = found.id();
        let opf_vid = match found {
            usbdev::Found::Openterface(f) => Some(f.video),
            usbdev::Found::StarTech(_) => None,
        };
        let opened = match found {
            usbdev::Found::StarTech(info) => Dongle::open(info, self.decoder.clone(), wake),
            usbdev::Found::Openterface(f) => {
                crate::openterface::open(f, self.capture_pref, self.crop_mode, self.decoder.clone(), wake)
            }
        };
        let name = match found {
            usbdev::Found::StarTech(_) => "dongle",
            usbdev::Found::Openterface(f) => f.model,
        };
        match opened {
            Ok(d) => {
                self.open_failures = 0;
                self.st = DevState { no_video: 99, need_versions: true, ..Default::default() };
                self.mode_fix = None;
                self.dongle = Some(d);
                self.active_adapter_id = Some(adapter_id);
                self.openterface_video_id = opf_vid;
                self.quiet_note.clear();
                self.overlay = Some("Connecting…".into());
                // Start-up: (Linux mode), versions, status.
                if cfg!(target_os = "linux") && !self.openterface() {
                    std::thread::sleep(Duration::from_millis(100));
                    self.cmd(b'l');
                }
                self.cmd(b'v');
                self.cmd(b's');
                self.status_retry = Some(Instant::now() + Duration::from_secs(3));
            }
            Err(e) => {
                // Keep trying, a little less often each time (1 s up to 5 s).
                self.open_failures += 1;
                let wait = self.open_failures.min(5) as u64;
                self.last_scan = Instant::now() + Duration::from_secs(wait.saturating_sub(1));
                self.message = format!("Found the {name} but couldn't open it yet: {e} Retrying…");
                if by_hand || self.open_failures >= 3 {
                    let hint = if name == "dongle" { usbdev::DRIVER_HINT } else { "" };
                    self.overlay = Some(format!(
                        "Found the {name} but couldn't open it.\n{e}\nStill trying. If it's on a hub, try a powered hub\nor a port directly on {}.{hint}",
                        crate::platform::THIS_COMPUTER,
                    ));
                }
            }
        }
    }
    pub(super) fn switch_adapter(&mut self, id: Option<String>) {
        self.preferred_adapter = id;
        if self.connected() {
            self.disconnect("Switching adapter…");
        }
        self.auto_connect = true;
        self.try_connect(true);
    }
    pub(super) fn set_crop_mode(&mut self, mode: proto::CropMode) {
        if self.crop_mode == mode {
            return;
        }
        self.crop_mode = mode;
        if self.connected() && self.openterface() {
            self.send(proto::crop_msg(mode));
            self.cmd(b'v');
        }
    }
    pub(super) fn set_capture_pref(&mut self, pref: crate::capture::CapturePref) {
        if self.capture_pref == pref {
            return;
        }
        self.capture_pref = pref;
        if self.connected() && self.openterface() {
            self.disconnect("Applying capture format…");
            self.auto_connect = true;
            self.try_connect(true);
        }
    }
    pub(super) fn set_audio_enabled(&mut self, on: bool) {
        if on == self.audio_enabled {
            return;
        }
        if !on {
            if let Some(a) = self.audio.take() {
                a.stop();
            }
            self.audio_enabled = false;
            self.message = "Audio monitoring muted.".into();
            return;
        }
        let Some(vid) = self.openterface_video_id else {
            self.message = "Audio monitoring requires an Openterface HDMI/DP adapter.".into();
            return;
        };
        match crate::audio::AudioMonitor::start(vid, self.audio_volume) {
            Ok(mon) => {
                self.message = format!("Monitoring audio from {}.", mon.device_name);
                self.audio = Some(mon);
                self.audio_enabled = true;
            }
            Err(e) => {
                self.audio_enabled = false;
                self.message = e;
            }
        }
    }
    pub(super) fn set_audio_volume(&mut self, vol: f32) {
        self.audio_volume = vol.clamp(0.0, 1.0);
        if let Some(a) = &self.audio {
            a.set_volume(self.audio_volume);
        }
    }
    pub(super) fn step_zoom(&mut self, factor: f32) {
        let base = match self.zoom {
            Zoom::Fit => (self.shown_scale / self.ctx.as_ref().map(|c| c.pixels_per_point()).unwrap_or(1.0)).max(0.5),
            Zoom::Scale(s) => s,
        };
        let next = (base * factor).clamp(0.5, 3.0);
        // Snap cleanly to 100% if within 5%.
        let next = if (next - 1.0).abs() < 0.05 { 1.0 } else { next };
        self.zoom = Zoom::Scale(next);
        self.message = format!("Zoom {}%", (next * 100.0).round() as i32);
    }
    pub(super) fn toggle_record_clip(&mut self, ctx: &egui::Context) {
        if self.recorder.recording {
            let frames = self.recorder.stop_recording();
            self.save_clip_async(ctx, frames, "Clip");
        } else {
            self.recorder.start_recording();
            self.message = "Recording screen clip…".into();
        }
    }
    pub(super) fn save_rolling_clip(&mut self, ctx: &egui::Context) {
        let frames = self.recorder.take_rolling();
        if frames.is_empty() {
            self.message = "No rolling clip frames buffered yet (enable Rolling Boot Capture in Settings).".into();
            return;
        }
        self.save_clip_async(ctx, frames, "Boot Clip");
    }
    fn save_clip_async(&mut self, ctx: &egui::Context, frames: Vec<crate::clip::ClipFrame>, prefix: &'static str) {
        if frames.is_empty() {
            self.message = "No frames were recorded.".into();
            return;
        }
        let path = crate::clip::clip_path(prefix);
        let (tx, rx) = std::sync::mpsc::channel();
        let c = ctx.clone();
        self.message = format!("Saving {} frames to {}…", frames.len(), path.file_name().unwrap_or_default().to_string_lossy());
        std::thread::spawn(move || {
            let res = crate::clip::write_apng(&path, &frames).map(|()| path);
            let _ = tx.send(res);
            c.request_repaint();
        });
        self.clip_saving = Some(rx);
    }
    pub(super) fn type_clipboard(&mut self) {
        match crate::native::clipboard_text() {
            Some(text) => {
                let n = text.chars().count();
                self.type_out(&text, false);
                self.message = format!("Typing {n} character(s) from clipboard…");
            }
            None => self.message = "Clipboard is empty or has no plain text.".into(),
        }
    }
    pub(super) fn start_update_check(&mut self, ctx: &egui::Context) {
        if self.update_rx.is_some() {
            return;
        }
        let c = ctx.clone();
        self.update_status = None;
        self.message = "Checking GitHub Releases for updates…".into();
        self.update_rx = Some(crate::update::check_async(move || c.request_repaint()));
    }
    fn tick_keep_awake(&mut self) {
        if !self.keep_awake || !self.connected() || self.st.no_video != 0 {
            return;
        }
        if self.last_jiggle.elapsed() < Duration::from_secs(45) || self.last_send.elapsed() < Duration::from_secs(30) {
            return;
        }
        self.last_jiggle = Instant::now();
        let d = self.jiggle_dir;
        self.jiggle_dir = -d;
        let msg = if self.openterface() {
            proto::mouse_msg_ext(false, self.buttons, d, 0, 0, 0)
        } else {
            proto::mouse_msg(false, self.buttons & 7, d, 0, 0)
        };
        self.send(msg);
    }
    fn maybe_save_window_geometry(&mut self, ctx: &egui::Context) {
        if self.screenshot.is_some() || self.fullscreen {
            return;
        }
        let (minimized, inner, outer) = ctx.input(|i| {
            let vp = i.viewport();
            (vp.minimized.unwrap_or(false), vp.inner_rect, vp.outer_rect)
        });
        if minimized {
            return;
        }
        let Some(ir) = inner else { return };
        let size = [ir.width().round() as i32, ir.height().round() as i32];
        if size[0] < 640 || size[1] < 420 {
            return;
        }
        let pos = outer.map(|r| [r.min.x.round() as i32, r.min.y.round() as i32]);
        let cur = (size, pos);
        if self.last_win_geom.as_ref() == Some(&cur) {
            return;
        }
        // Only write once we've observed an initial geometry and then it changed (or on exit).
        if self.last_win_geom.is_some() {
            files::save_window_geometry([size[0] as f32, size[1] as f32], pos.map(|[x, y]| [x as f32, y as f32]));
        }
        self.last_win_geom = Some(cur);
    }
    fn disconnect(&mut self, reason: &str) {
        self.first_seen = None;
        if let Some(d) = self.dongle.take() {
            d.close();
        }
        if let Some(a) = self.audio.take() {
            a.stop();
        }
        self.audio_enabled = false;
        self.openterface_video_id = None;
        self.active_adapter_id = None;
        self.keep_awake = false;
        self.recorder.clear();
        self.held.clear();
        self.vmods.clear();
        self.scheduled.clear();
        self.confirm_up.set(None);
        self.mode_fix = None;
        self.status_retry = None;
        self.firmware_prompt = None;
        self.installing_until = None;
        self.cancel_text_grab();
        self.overlay = Some(reason.to_string());
        self.progress = None;
        self.message = reason.lines().next().unwrap_or("").to_string();
    }

    fn poll_device(&mut self) {
        let mut events = Vec::new();
        if let Some(d) = &self.dongle {
            while let Ok(e) = d.events.try_recv() {
                events.push(e);
            }
        }
        for e in events {
            match e {
                DevEvent::Reply(c, a) => self.on_reply(c, &a),
                DevEvent::Log(t) => self.message = t,
                DevEvent::Versions(rows) => {
                    self.st.versions = rows;
                    self.st.need_versions = false;
                }
                DevEvent::Drive(on_server) => {
                    if self.st.drive_on_server.is_some() && self.st.drive_on_server != Some(on_server) {
                        self.message = Self::drive_text(on_server);
                    }
                    self.st.drive_on_server = Some(on_server);
                }
                DevEvent::Stop(why) => {
                    // Needs the user (e.g. camera permission): stop trying until they press
                    // Connect again.
                    self.auto_connect = false;
                    self.disconnect(&why);
                }
                DevEvent::Gone(why) => {
                    // Lost by itself (unplugged, or the server powered off): no notice, just
                    // go back to looking for it, which the window and toolbar already show.
                    let note = why.lines().next().unwrap_or("").to_string();
                    let message = std::mem::take(&mut self.message);
                    self.disconnect(&why);
                    self.overlay = None;
                    self.message = message;
                    self.quiet_note = note;
                    self.auto_connect = true;
                    self.last_scan = Instant::now(); // give it a moment before reconnecting
                }
            }
        }
        if let Some(t) = self.status_retry {
            if Instant::now() >= t {
                self.status_retry = None;
                if self.connected() && self.st.no_video == 99 && !self.st.fpga_loading {
                    self.cmd(b's');
                }
            }
        }
        // Ask the dongle for its status regularly, so a server that starts sending a picture
        // (or changes mode) after we connected is noticed even if the dongle doesn't report it
        // by itself: every second while there's no picture, every 3 s otherwise.
        if self.connected() && !self.st.fpga_loading && self.installing_until.is_none() {
            let every = if self.st.no_video != 0 { 1000 } else { 3000 };
            if self.last_status_poll.elapsed() >= Duration::from_millis(every) {
                self.last_status_poll = Instant::now();
                self.cmd(b's');
            }
        }
        self.check_mode_fix();
        // FPGA load progress, then the 2 s settle.
        if self.st.fpga_loading {
            if let Some(d) = &self.dongle {
                let done = d.fpga_sent.load(Ordering::SeqCst).saturating_sub(self.st.fpga_base);
                let f = done as f32 / self.st.fpga_total.max(1) as f32;
                self.progress = Some(("Initializing...".into(), f.min(1.0)));
                if done >= self.st.fpga_total && self.st.fpga_done_at.is_none() {
                    self.st.fpga_done_at = Some(Instant::now() + Duration::from_secs(2));
                }
            }
            if self.st.fpga_done_at.is_some_and(|t| Instant::now() >= t) {
                self.st.fpga_loading = false;
                self.st.fpga_done_at = None;
                self.progress = None;
            }
        }
        if let Some(t) = self.installing_until {
            let left = t.saturating_duration_since(Instant::now()).as_secs_f32();
            self.progress = Some(("Installing firmware...".into(), 1.0 - left / 15.0));
            if left <= 0.0 {
                self.installing_until = None;
                self.progress = None;
            }
        }
        if !self.connected() && self.auto_connect && self.last_scan.elapsed() > Duration::from_secs(1) {
            self.last_scan = Instant::now();
            self.try_connect(false);
        }
    }

    fn on_reply(&mut self, cmd: u8, a: &[u8]) {
        if a.len() == 63 {
            return; // a 63-byte reply is a bogus one: drop it
        }
        match cmd {
            b'F' => {
                self.cmd(b's');
                self.st.fpga_loaded = true;
                self.st.no_video = 99;
                self.overlay = None;
            }
            b'W' => self.message = format!("Firmware upgrade failed: {}", proto::asciiz(a)),
            b'X' => {
                self.st.fpga_loading = false;
                self.st.fpga_loaded = false;
                self.overlay = Some(format!("FPGA load failed: {}", proto::asciiz(a)));
            }
            b'T' if a.len() >= 61 => {
                self.message = format!(
                    "Self test {}: {} {}",
                    if a[0] != 0 { "failed" } else { "passed" },
                    proto::asciiz(&a[1..31]),
                    proto::asciiz(&a[31..61])
                )
            }
            b'P' if !a.is_empty() => {
                self.st.cooked[0] = a[0] as i32;
                self.message = format!("Autophase completed. ({})", a[0]);
            }
            b'V' => {
                let (stamp, rows, ddc) = proto::parse_versions(a);
                self.st.main_stamp = Some(stamp);
                self.st.versions = rows;
                self.st.ddc_which = ddc;
                self.st.need_versions = false;
                self.check_firmware(stamp);
            }
            b'D' if a.len() >= 2 => {
                let arg = u16::from_be_bytes([a[0], a[1]]);
                self.message = format!("Dongle: {}", proto::asciiz(&a[2..]).replacen("%d", &arg.to_string(), 1));
            }
            b'I' if a.len() >= 26 => {
                let h = |i: usize| u16::from_be_bytes([a[i * 2], a[i * 2 + 1]]);
                let pix = u32::from_be_bytes([a[22], a[23], a[24], a[25]]);
                self.st.vmode_text = Some(format!(
                    "Active area: {} x {}\nHorizontal: time={} width={} blank={}\nVertical: count={} width={} blank={}\nStatus {} mode {} ADC PLL {} ADC mode {}\nPixel clock: {}",
                    h(5), h(4), h(1), h(3), h(7), h(0), h(2), h(6), a[16], a[17],
                    u16::from_be_bytes([a[18], a[19]]), a[21], pix
                ));
            }
            b'S' => {
                if let Some(s) = proto::parse_status(a) {
                    self.on_status(s);
                }
                if !self.st.fpga_loaded && !self.st.fpga_loading {
                    self.load_fpga();
                }
            }
            _ => {}
        }
    }

    fn on_status(&mut self, s: Status) {
        if s.ticks != 0 {
            self.st.bps = s.words as f64 * 16.0 * 1000.0 / s.ticks as f64;
        }
        self.st.fps = s.fps;
        if self.st.misc != Some(s.misc) {
            self.st.misc = Some(s.misc);
            for (i, v) in s.misc.iter().enumerate() {
                let mut v = *v as i32;
                if (i == 1 || i == 2) && v >= 128 {
                    v -= 256;
                }
                self.st.cooked[i] = v;
            }
            self.rel_mode = s.misc[7] != 0;
        }
        if self.st.no_video != s.no_video {
            self.st.no_video = s.no_video;
            if s.no_video == 0 {
                // The server's picture is (back) on: start the stream and ask for a whole frame,
                // so nothing from before the gap stays on screen.
                self.overlay = None;
                self.cmd(b'g');
                self.cmd(b'i');
                self.decoder.lock().unwrap().mark_all();
            } else {
                self.overlay = Some(
                    proto::NO_VIDEO_NAMES.get(s.no_video as usize).map(|t| t.to_string())
                        .unwrap_or_else(|| format!("Video problem {}", s.no_video)),
                );
            }
        }
        if s.no_video == 0 && (self.st.w, self.st.h, self.st.hz) != (s.w, s.h, s.hz) {
            self.st.w = s.w;
            self.st.h = s.h;
            self.st.hz = s.hz;
            self.active = ((s.w as usize).clamp(16, FB_W), (s.h as usize).clamp(16, FB_H));
            self.decoder.lock().unwrap().mark_all();
            self.cmd(b'g');
            // Put back the position chosen for this mode (the server's BIOS and its operating
            // system usually need different ones; otherwise an edge of the picture is cut off).
            if let Some((x, y)) = files::saved_position(&self.mode_key()) {
                self.st.cooked[1] = x;
                self.st.cooked[2] = y;
                self.send(proto::set_misc_msg("posX", x));
                self.send(proto::set_misc_msg("posY", y));
                self.decoder.lock().unwrap().mark_all();
            }
        }
        // The automatic fix for a misread mode is the dongle's: an Openterface's picture size
        // is the capture format it was given, not a measurement.
        if s.no_video == 0 && !self.openterface() {
            self.watch_mode();
        }
        self.st.km_okay = s.km_okay;
        self.st.leds = s.leds;
        self.st.kbd_type = Some(s.kbd_type);
        self.st.fpga_powered = s.fpga_powered;
        self.st.fpga_loaded = s.fpga_loaded;
        if self.st.fpga_powered && self.st.need_versions {
            self.cmd(b'v');
        }
    }

    /// Called with each status while there's a picture: notices a misread mode (or that one
    /// has cleared up).
    fn watch_mode(&mut self) {
        let key = self.mode_key();
        if proto::mode_is_plausible(self.st.w, self.st.h, self.st.hz) {
            if let Some(f) = self.mode_fix.take() {
                if f.step > 0 {
                    self.message = format!("Picture size fixed: {} × {} · {} Hz.", self.st.w, self.st.h, self.st.hz);
                }
            }
            return;
        }
        if self.mode_fix_gave_up.contains(&key) || self.mode_fix.as_ref().is_some_and(|f| f.key == key) {
            return;
        }
        // Give the server a moment to settle on its mode first: during boot it can switch
        // several times, and the dongle often catches up by itself.
        let now = Instant::now();
        self.mode_fix = Some(ModeFix { key, step: 0, at: now + Duration::from_millis(2000), started: now });
    }

    /// When the dongle keeps reporting a mode no server sends (e.g. 1600 × 1208 at 63 Hz right
    /// after Linux takes over the screen), make it measure the signal again, the way unplugging
    /// and plugging it back in does: first reset its video engine (twice, a few seconds apart),
    /// then, if that doesn't do it, load its FPGA again. Stops at the first step that works.
    fn check_mode_fix(&mut self) {
        let Some(f) = &self.mode_fix else { return };
        let now = Instant::now();
        if now < f.at || !self.connected() || self.st.fpga_loading || self.installing_until.is_some() {
            return;
        }
        // Still waiting for the picture (it goes away for a moment after a reset or a reload).
        if self.st.no_video != 0 || self.mode_key() != f.key {
            if now.duration_since(f.started) > Duration::from_secs(45) {
                self.mode_fix = None;
            }
            return;
        }
        let (key, step) = (f.key.clone(), f.step);
        let shown = format!("{} × {} · {} Hz", self.st.w, self.st.h, self.st.hz);
        let next = match step {
            0 | 1 => {
                self.message = format!("The dongle reports {shown}, which looks misread. Resetting its video…");
                self.cmd(b'r');
                let at = now + Duration::from_millis(500);
                for m in *b"gis" {
                    self.scheduled.push((at, vec![m]));
                }
                self.decoder.lock().unwrap().mark_all();
                Some(now + Duration::from_secs(4))
            }
            2 => {
                self.message = format!("The dongle still reports {shown}. Reloading its picture engine…");
                // What a replug does: the FPGA starts afresh and measures the signal again.
                self.st.fpga_loaded = false;
                self.st.no_video = 99;
                self.st.w = 0;
                self.st.h = 0;
                self.st.hz = 0;
                self.load_fpga();
                if self.st.fpga_loading { Some(now + Duration::from_secs(6)) } else { None }
            }
            _ => None,
        };
        match next {
            Some(at) => {
                if let Some(f) = &mut self.mode_fix {
                    f.step = step + 1;
                    f.at = at;
                }
            }
            None => {
                self.mode_fix = None;
                self.mode_fix_gave_up.insert(key);
                self.message = format!(
                    "The dongle reports {shown}, which looks misread. If the picture is cut off, unplug the dongle and plug it back in."
                );
            }
        }
    }

    fn read_file(&self, name: &str) -> Option<Vec<u8>> {
        let p = self.data_dir.as_ref()?.join(name);
        std::fs::read(p).ok()
    }

    fn load_fpga(&mut self) {
        let Some(raw) = self.read_file(files::FPGA_FILE) else {
            self.overlay = Some(
                "The dongle needs its picture engine file (usbip.fgz).\nOpen Settings, Advanced, and choose its folder.".into(),
            );
            self.show_settings = true;
            return;
        };
        let data = if raw.starts_with(&[0x1F, 0x8B]) {
            let mut out = Vec::new();
            if flate2::read::GzDecoder::new(&raw[..]).read_to_end(&mut out).is_err() {
                self.overlay = Some("usbip.fgz could not be unpacked.".into());
                return;
            }
            out
        } else {
            raw
        };
        let Some(d) = &self.dongle else { return };
        let msgs = proto::fpga_messages(&data, d.high_speed);
        self.st.fpga_loading = true;
        self.st.fpga_total = msgs.len();
        self.st.fpga_base = d.fpga_sent.load(Ordering::SeqCst);
        self.st.fpga_done_at = None;
        for m in msgs {
            d.send(m);
        }
    }

    fn check_firmware(&mut self, stamp: u32) {
        if self.openterface() {
            return;
        }
        if let Some(fw) = self.read_file(files::FIRMWARE_FILE) {
            if let Some(have) = proto::firmware_stamp(&fw) {
                if have != 0 && have != stamp {
                    self.firmware_prompt = Some(fw);
                }
            }
        }
    }

    // ------------------------------------------------------------ keyboard
    /// Nothing is held down on the server any more (by the window, the on-screen keyboard, or
    /// on Windows the keyboard hook).
    fn all_up(&self) -> bool {
        #[cfg(windows)]
        if crate::winkeys::holding() {
            return false;
        }
        self.held.is_empty() && self.vmods.is_empty()
    }
    fn key(&mut self, usage: u8, down: bool) {
        if down {
            self.held.insert(usage);
        } else {
            self.held.remove(&usage);
        }
        let all_up = self.all_up();
        self.send(proto::key_msg(usage, down, all_up));
    }
    /// Openterface: this computer repeated a held key; tap it again on the server (no more
    /// often than the taps can go out). Other adapters' servers repeat held keys themselves.
    fn repeat_tap(&mut self, usage: u8) {
        if self.openterface() && !proto::is_modifier(usage) && self.last_repeat_tap.elapsed() >= REPEAT_TAP_EVERY {
            self.last_repeat_tap = Instant::now();
            self.send(proto::key_msg(usage, true, false));
        }
    }
    /// Press keys in order, release them in reverse 50 ms later.
    fn press_sequence(&mut self, seq: &[u8]) {
        for &u in seq {
            self.held.insert(u);
            self.send(proto::key_msg(u, true, false));
        }
        let at = Instant::now() + Duration::from_millis(50);
        for (i, &u) in seq.iter().rev().enumerate() {
            let last = i == seq.len() - 1;
            self.held.remove(&u);
            let all_up = last && self.all_up();
            self.scheduled.push((at, proto::key_msg(u, false, all_up)));
        }
    }
    fn vkb_tap(&mut self, u: u8) {
        if proto::is_modifier(u) {
            match self.vmods.get(&u).copied() {
                None => {
                    self.vmods.insert(u, ModState::Once);
                    self.send(proto::key_msg(u, true, false));
                }
                Some(ModState::Once) => {
                    self.vmods.insert(u, ModState::Held);
                }
                Some(ModState::Held) => {
                    self.vmods.remove(&u);
                    let all_up = self.all_up();
                    self.send(proto::key_msg(u, false, all_up));
                }
            }
            return;
        }
        self.press_sequence(&[u]);
        let once: Vec<u8> = self.vmods.iter().filter(|(_, s)| **s == ModState::Once).map(|(k, _)| *k).collect();
        let at = Instant::now() + Duration::from_millis(55);
        for m in once.iter().rev() {
            self.vmods.remove(m);
            let all_up = self.all_up();
            self.scheduled.push((at, proto::key_msg(*m, false, all_up)));
        }
    }
    fn release_all(&mut self) {
        let keys: Vec<u8> = self.held.iter().chain(self.vmods.keys()).copied().collect();
        self.held.clear();
        self.vmods.clear();
        for (i, u) in keys.iter().enumerate() {
            self.send(proto::key_msg(*u, false, i == keys.len() - 1));
        }
    }
    fn run_scheduled(&mut self) {
        let now = Instant::now();
        let (due, later): (Vec<_>, Vec<_>) = std::mem::take(&mut self.scheduled).into_iter().partition(|(t, _)| *t <= now);
        self.scheduled = later;
        for (_, m) in due {
            self.send(m);
        }
        if let Some((at, u)) = self.confirm_up.get() {
            if at <= now {
                self.confirm_up.set(None);
                if self.all_up() {
                    if let Some(d) = &self.dongle {
                        d.send(proto::key_msg(u, false, true));
                    }
                }
            }
        }
        if let Some((u, every, last, _)) = self.repeat.clone() {
            if now.duration_since(last) >= every {
                if let Some(r) = &mut self.repeat {
                    r.2 = now;
                }
                if self.connected() {
                    self.send(proto::key_msg(u, true, false));
                    let all_up = self.all_up();
                    self.scheduled.push((now + Duration::from_millis(50), proto::key_msg(u, false, all_up)));
                }
            }
        }
    }

    /// Keys typed on this computer go to the server while the picture has the keyboard.
    fn take_keyboard(&mut self, ctx: &egui::Context) {
        #[cfg(windows)]
        {
            // Windows: keys come from a keyboard hook while the server has them, so the Windows
            // key, Alt+Tab and the like reach the server instead of this PC.
            let focused = ctx.input(|i| i.viewport().focused.unwrap_or(false));
            let want = self.kb_focus && self.connected() && focused;
            let was_hooked = self.hooked;
            crate::winkeys::set_others_down(!self.held.is_empty() || !self.vmods.is_empty());
            if want && !was_hooked {
                // Caught keys go straight to the adapter, not through this window's frames.
                if let Some(d) = &self.dongle {
                    crate::winkeys::connect(Some((d.sender(), self.openterface())));
                }
                // Windows can take the hook away while the window is in the background (or the
                // PC sleeps or locks): start each turn at the keyboard with a fresh one.
                crate::winkeys::rearm();
                self.last_rearm = Instant::now();
                self.hook_events_seen = crate::winkeys::hook_events();
            }
            crate::winkeys::set_active(want);
            if !want && was_hooked {
                crate::winkeys::connect(None);
            }
            self.hooked = want;
            if crate::winkeys::take_released() {
                // Ctrl+Alt+Shift: the hook already let go of its keys and of the keyboard.
                crate::winkeys::connect(None);
                self.hooked = false;
                self.release_all();
                self.kb_focus = false;
                self.unlock(ctx);
                self.message = "Released the mouse and keyboard.".into();
                return;
            }
            if want && crate::winkeys::running() {
                let (events, mods) = ctx.input_mut(|i| {
                    let mut taken = Vec::new();
                    i.events.retain(|e| {
                        let ours = matches!(e, egui::Event::Key { .. } | egui::Event::Text(_) | egui::Event::Copy
                            | egui::Event::Cut | egui::Event::Paste(_));
                        if ours {
                            taken.push(e.clone());
                        }
                        !ours
                    });
                    (taken, i.modifiers)
                });
                let now = [mods.ctrl, mods.shift, mods.alt, mods.mac_cmd];
                // On the frame the hook first activates, events in `i.events` were queued before
                // `set_active(true)` (e.g. a stray Tab release after Alt+Tab into this window):
                // drop them and sync modifiers rather than sending phantom presses or rearming.
                if !was_hooked {
                    self.prev_mods = now;
                    return;
                }
                let hook_now = crate::winkeys::hook_events();
                let hook_saw_activity = hook_now != self.hook_events_seen;
                self.hook_events_seen = hook_now;
                let has_key = events.iter().any(|e| matches!(e, egui::Event::Key { .. }));
                // Route keys that bypassed the hook (injected keys or a dropped hook) through
                // `winkeys::feed_key` so presses and releases stay paired in one `HookedKeys`
                // state instead of splitting across `self.held` and the hook.
                if has_key || !hook_saw_activity {
                    let usages = [proto::LCTRL, proto::LSHIFT, proto::LALT, proto::LWIN];
                    for i in 0..4 {
                        if now[i] != self.prev_mods[i] {
                            crate::winkeys::feed_key(usages[i], now[i]);
                        }
                    }
                }
                self.prev_mods = now;
                let mut saw_unhooked_press = false;
                for e in events {
                    if let egui::Event::Key { key, physical_key, pressed, repeat, .. } = e {
                        let Some(u) = proto::hid_for(physical_key.unwrap_or(key)) else { continue };
                        if pressed && !repeat {
                            saw_unhooked_press = true;
                        }
                        crate::winkeys::feed_key(u, pressed);
                    }
                }
                // Only rearm when a new key press reached the window and the hook saw no events
                // at all (meaning Windows actually dropped the hook, not an injected key).
                if saw_unhooked_press && !hook_saw_activity && self.last_rearm.elapsed() >= Duration::from_millis(500) {
                    crate::winkeys::rearm();
                    self.last_rearm = Instant::now();
                }
                return;
            }
        }
        if !self.kb_focus || !self.connected() {
            return;
        }
        let (events, mods) = ctx.input_mut(|i| {
            let mut taken = Vec::new();
            i.events.retain(|e| {
                let ours = matches!(e, egui::Event::Key { .. } | egui::Event::Text(_) | egui::Event::Copy
                    | egui::Event::Cut | egui::Event::Paste(_));
                if ours {
                    taken.push(e.clone());
                }
                !ours
            });
            (taken, i.modifiers)
        });
        // Modifier keys aren't key events: follow their state instead. Cmd on a Mac = Windows key.
        let now = [mods.ctrl, mods.shift, mods.alt, mods.mac_cmd];
        let usages = [proto::LCTRL, proto::LSHIFT, proto::LALT, proto::LWIN];
        for i in 0..4 {
            if now[i] != self.prev_mods[i] {
                self.key(usages[i], now[i]);
            }
        }
        self.prev_mods = now;
        if mods.ctrl && mods.alt && mods.shift {
            self.release_all();
            self.prev_mods = [true; 4]; // wait for them to be let go before sending again
            self.kb_focus = false;
            self.unlock(ctx);
            self.message = "Released the mouse and keyboard.".into();
            return;
        }
        for e in events {
            if let egui::Event::Key { key, physical_key, pressed, repeat, .. } = e {
                let Some(u) = proto::hid_for(physical_key.unwrap_or(key)) else { continue };
                if repeat {
                    // The server repeats held keys itself, except through an Openterface,
                    // which taps keys instead of holding them: there this computer's repeat
                    // carries on tapping.
                    if self.held.contains(&u) {
                        self.repeat_tap(u);
                    }
                    continue;
                }
                if pressed {
                    self.key(u, true);
                } else if self.held.contains(&u) {
                    self.key(u, false);
                } else if cfg!(target_os = "macos") && mods.mac_cmd && matches!(u, 0x06 | 0x19 | 0x1B) {
                    // macOS Cmd+C/V/X: the press became a copy/cut/paste event, only the release came.
                    self.press_sequence(&[u]);
                }
            }
        }
    }

    // ------------------------------------------------------------ mouse
    fn unlock(&mut self, ctx: &egui::Context) {
        if self.locked {
            self.locked = false;
            ctx.send_viewport_cmd(egui::ViewportCommand::CursorGrab(egui::CursorGrab::None));
            ctx.send_viewport_cmd(egui::ViewportCommand::CursorVisible(true));
        }
    }
    fn lock(&mut self, ctx: &egui::Context) {
        self.locked = true;
        // Windows can't pin the pointer in place, only keep it inside the window; the moves
        // still arrive as raw mouse movement either way.
        let grab = if cfg!(windows) { egui::CursorGrab::Confined } else { egui::CursorGrab::Locked };
        ctx.send_viewport_cmd(egui::ViewportCommand::CursorGrab(grab));
        ctx.send_viewport_cmd(egui::ViewportCommand::CursorVisible(false));
    }
    fn flush_mouse(&mut self) {
        if !self.pending {
            return;
        }
        self.last_send = Instant::now();
        let opf = self.openterface();
        if self.rel_mode {
            let msg = if opf {
                proto::mouse_msg_ext(false, self.buttons, self.dx, self.dy, self.dz, self.dh)
            } else {
                proto::mouse_msg(false, self.buttons & 7, self.dx, self.dy, self.dz)
            };
            self.send(msg);
            self.dx = 0;
            self.dy = 0;
        } else {
            let msg = if opf {
                proto::mouse_msg_ext(true, self.buttons, self.pos.0, self.pos.1, self.dz, self.dh)
            } else {
                proto::mouse_msg(true, self.buttons & 7, self.pos.0, self.pos.1, self.dz)
            };
            self.send(msg);
        }
        self.dz = 0;
        self.dh = 0;
        self.pending = false;
    }
    fn mouse(&mut self, ctx: &egui::Context, resp: &egui::Response, img: Rect) {
        if !self.connected() {
            return;
        }
        if resp.clicked() || resp.drag_started() {
            self.kb_focus = true;
            if self.rel_mode && !self.locked {
                self.lock(ctx);
                return;
            }
        }
        let opf = self.openterface();
        let (pointer, down, raw, scroll, hscroll) = ctx.input(|i| {
            let mut b = 0u8;
            if i.pointer.button_down(egui::PointerButton::Primary) { b |= 1; }
            if i.pointer.button_down(egui::PointerButton::Secondary) { b |= 2; }
            if i.pointer.button_down(egui::PointerButton::Middle) { b |= 4; }
            if opf {
                if i.pointer.button_down(egui::PointerButton::Extra1) { b |= 8; }
                if i.pointer.button_down(egui::PointerButton::Extra2) { b |= 16; }
            }
            let raw: Vec2 = i.raw.events.iter().filter_map(|e| match e {
                egui::Event::MouseMoved(d) => Some(*d),
                _ => None,
            }).fold(Vec2::ZERO, |a, d| a + d);
            // A mouse wheel reports whole lines (one per notch); count each as a full notch here.
            // Trackpads report points, which add up as before.
            let (wheel, hwheel) = i.raw.events.iter().filter_map(|e| match e {
                egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta, .. } => {
                    Some((delta.y * 100.0, delta.x * 100.0))
                }
                egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta, .. } => {
                    Some((delta.y, delta.x))
                }
                _ => None,
            }).fold((0.0f32, 0.0f32), |(wy, wx), (dy, dx)| (wy + dy, wx + dx));
            (i.pointer.latest_pos(), b, raw, wheel, hwheel)
        });
        let on_bar = ctx.memory(|m| m.any_popup_open()) || self.popup != 0
            || pointer.is_some_and(|p| [self.bar_rect, self.vkb_rect, self.type_rect, self.grab_rect, if self.popup != 0 { self.popup_rect } else { None }].iter().flatten().any(|r| r.contains(p)));
        let over = (pointer.is_some_and(|p| img.contains(p)) && !on_bar) || self.locked;
        let mut b = if over || resp.dragged() { down } else { 0 };
        if self.lefty {
            b = (b & !3) | ((b & 1) << 1) | ((b & 2) >> 1);
        }
        if self.rel_mode {
            if !self.locked {
                return;
            }
            self.fx += raw.x * self.sensitivity;
            self.fy += raw.y * self.sensitivity;
            let (ix, iy) = (self.fx.trunc(), self.fy.trunc());
            self.fx -= ix;
            self.fy -= iy;
            self.dx += ix as i32;
            self.dy += iy as i32;
            if self.dx != 0 || self.dy != 0 {
                self.pending = true;
            }
        } else if let Some(p) = pointer {
            if over || resp.dragged() {
                let (w, h) = (self.active.0 as f32, self.active.1 as f32);
                let x = (((p.x - img.min.x) * w / img.width()).floor()).clamp(0.0, w - 1.0) as i32;
                let y = (((p.y - img.min.y) * h / img.height()).floor()).clamp(0.0, h - 1.0) as i32;
                if (x, y) != self.pos {
                    self.pos = (x, y);
                    self.pending = true;
                }
            }
        }
        if over && scroll != 0.0 {
            self.wheel_acc += scroll;
            let notches = (self.wheel_acc / 100.0).trunc();
            if notches != 0.0 {
                self.wheel_acc -= notches * 100.0;
                self.dz -= notches as i32 * 120; // scrolling up = negative
                self.pending = true;
            } else if scroll.abs() >= 50.0 {
                self.wheel_acc = 0.0;
                self.dz -= scroll.signum() as i32 * 120;
                self.pending = true;
            }
        }
        if over && opf && hscroll != 0.0 {
            self.hpan_acc += hscroll;
            let notches = (self.hpan_acc / 100.0).trunc();
            if notches != 0.0 {
                self.hpan_acc -= notches * 100.0;
                self.dh -= notches as i32 * 120; // egui +x = content right = pan left (negative)
                self.pending = true;
            } else if hscroll.abs() >= 50.0 {
                self.hpan_acc = 0.0;
                self.dh -= hscroll.signum() as i32 * 120;
                self.pending = true;
            }
        }
        if b != self.buttons {
            self.flush_mouse();
            self.buttons = b;
            self.pending = true;
            self.flush_mouse();
        } else if self.pending && self.last_send.elapsed() >= Duration::from_micros(1_000_000 / self.mouse_hz as u64) {
            self.flush_mouse();
        }
    }

    // ------------------------------------------------------------ picture
    fn update_texture(&mut self, ctx: &egui::Context) {
        if !self.connected() {
            return;
        }
        let size = self.active;
        let opts = self.texture_options();
        let stale = self.texture.as_ref().map(|t| t.size() != [size.0, size.1]).unwrap_or(true)
            || self.tex_nearest != (opts == egui::TextureOptions::NEAREST);
        self.tex_nearest = opts == egui::TextureOptions::NEAREST;
        if self.fps_at.elapsed() >= Duration::from_secs(1) {
            self.shown_fps = self.fps_count;
            self.fps_count = 0;
            self.fps_at = Instant::now();
        }
        if stale {
            // New or resized picture: upload all of it once.
            let mut dec = self.decoder.lock().unwrap();
            let data = dec.crop(size.0, size.1);
            dec.take_patches(size.0, size.1);
            drop(dec);
            let img = egui::ColorImage::from_rgba_premultiplied([size.0, size.1], &data);
            match &mut self.texture {
                Some(t) => t.set(img, opts),
                None => self.texture = Some(ctx.load_texture("server-screen", img, opts)),
            }
            return;
        }
        // Otherwise copy only the tiles that changed (the lock is held just for that copy).
        let mut dec = self.decoder.lock().unwrap();
        let patches = dec.take_patches(size.0, size.1);
        if self.st.no_video == 0 && (self.recorder.recording || self.recorder.rolling_enabled) {
            self.recorder.maybe_sample(&dec.rgba, proto::FB_W, size.0, size.1);
        }
        drop(dec);
        if !patches.is_empty() {
            self.fps_count += 1;
        }
        if let Some(t) = &mut self.texture {
            for p in patches {
                let img = egui::ColorImage::from_rgba_premultiplied([p.w, p.h], &p.rgba);
                t.set_partial([p.x, p.y], img, opts);
            }
        }
    }

    /// Sharp pixels when the picture is shown at a whole-number size (100%, 200%), smooth otherwise.
    fn texture_options(&self) -> egui::TextureOptions {
        let whole = self.shown_scale >= 0.99 && (self.shown_scale - self.shown_scale.round()).abs() < 0.01;
        if whole { egui::TextureOptions::NEAREST } else { egui::TextureOptions::LINEAR }
    }

    fn snapshot(&mut self) {
        let (w, h) = self.active;
        let data = self.decoder.lock().unwrap().crop(w, h);
        let path = files::snapshot_path();
        let res = crate::write_png(&path, w as u32, h as u32, &data);
        self.message = match res {
            Ok(()) => format!("Saved {}", path.display()),
            Err(e) => format!("Couldn't save the snapshot: {e}"),
        };
    }

    // ------------------------------------------------------------ drawing
    /// Queue key presses that type `text` using the selected target keyboard layout (each key down,
    /// then up 15 ms later).
    fn type_out(&mut self, text: &str, enter: bool) {
        let mut at = Instant::now();
        let step = Duration::from_millis(15);
        // Openterface taps each key for TAP_HOLD + serial wire time (~41 ms at 115200 baud,
        // ~55 ms at 9600) and merges a re-press that arrives while the key is still down.
        // Leave enough room between presses of the same HID usage (e.g. "oo", "11", "Aa",
        // "aba") so the first tap has cleanly ended before the second begins.
        let min_same_key = if self.openterface() { Duration::from_millis(80) } else { Duration::ZERO };
        let mut last_press: BTreeMap<u8, Instant> = BTreeMap::new();
        let layout = self.kb_layout;
        let mut keys: Vec<(u8, u8)> = text.chars().filter_map(|c| proto::hid_for_char_in(c, layout)).collect();
        if enter {
            keys.push((0x28, 0));
        }
        for (u, mods) in keys {
            if let Some(&prev) = last_press.get(&u) {
                let earliest = prev + min_same_key;
                if at < earliest {
                    at = earliest;
                }
            }
            last_press.insert(u, at);
            let shift = mods & proto::TYPING_SHIFT != 0;
            let altgr = mods & proto::TYPING_ALTGR != 0;
            if shift {
                self.scheduled.push((at, proto::key_msg(proto::LSHIFT, true, false)));
            }
            if altgr {
                self.scheduled.push((at, proto::key_msg(proto::RALT, true, false)));
            }
            self.scheduled.push((at, proto::key_msg(u, true, false)));
            at += step;
            self.scheduled.push((at, proto::key_msg(u, false, !(shift || altgr))));
            if altgr {
                self.scheduled.push((at, proto::key_msg(proto::RALT, false, !shift)));
            }
            if shift {
                self.scheduled.push((at, proto::key_msg(proto::LSHIFT, false, true)));
            }
            at += step;
        }
    }

    fn screen(&mut self, ctx: &egui::Context) {
        let live_now = self.connected() && self.st.no_video == 0 && self.texture.is_some();
        let fill = if live_now { chrome::letterbox() } else { bg() };
        egui::CentralPanel::default().frame(egui::Frame::none().fill(fill)).show(ctx, |ui| {
            let avail = ui.available_rect_before_wrap();
            let (w, h) = (self.active.0 as f32, self.active.1 as f32);
            // Pinch or Ctrl/Cmd + scroll zooms continuously (50%–300%) when not typing to server.
            if live_now && !self.grab.picking && !self.locked {
                let (zoom_delta, mid_drag) = ctx.input(|i| {
                    let zd = if !self.kb_focus && i.modifiers.command {
                        i.raw.events.iter().filter_map(|e| match e {
                            egui::Event::MouseWheel { delta, .. } if delta.y != 0.0 => Some(delta.y),
                            _ => None,
                        }).sum::<f32>()
                    } else {
                        0.0
                    };
                    let drag = if i.pointer.button_down(egui::PointerButton::Middle) && !self.kb_focus {
                        i.pointer.delta()
                    } else {
                        Vec2::ZERO
                    };
                    (zd, drag)
                });
                if zoom_delta != 0.0 {
                    self.step_zoom(if zoom_delta > 0.0 { 1.15 } else { 1.0 / 1.15 });
                }
                if mid_drag != Vec2::ZERO && self.zoom != Zoom::Fit {
                    self.pan += mid_drag;
                }
            }
            let s = match self.zoom {
                Zoom::Fit => {
                    self.pan = Vec2::ZERO;
                    (avail.width() / w).min(avail.height() / h).max(0.05)
                }
                Zoom::Scale(s) => s,
            };
            // Snap "fit" to exactly 100% when it's within a hair, for crisp text.
            let s = if (s - 1.0).abs() < 0.02 { 1.0 } else { s };
            self.shown_scale = s * ctx.pixels_per_point();
            let img_size = Vec2::new(w * s, h * s);
            let max_pan_x = ((img_size.x - avail.width()) / 2.0).max(0.0);
            let max_pan_y = ((img_size.y - avail.height()) / 2.0).max(0.0);
            self.pan.x = self.pan.x.clamp(-max_pan_x, max_pan_x);
            self.pan.y = self.pan.y.clamp(-max_pan_y, max_pan_y);
            let img = Rect::from_center_size(avail.center() + self.pan, img_size);
            let resp = ui.allocate_rect(avail, Sense::click_and_drag());
            let p = ui.painter();
            let live = self.connected() && self.st.no_video == 0 && self.texture.is_some();
            if live {
                if let Some(t) = &self.texture {
                    p.image(t.id(), img, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
                }
                if self.kb_focus {
                    p.rect_stroke(img.expand(1.5), Rounding::same(2.0), Stroke::new(2.0_f32, alpha(accent(), 170)));
                }
            } else {
                self.idle_view(ctx, p, avail);
                ctx.request_repaint_after(Duration::from_millis(50));
            }
            // Text from Screen: choosing an area takes the pointer instead of the server.
            let grabbing = self.grab.picking;
            if live && (grabbing || self.grab.reading()) {
                self.text_grab_pick(ctx, p, &resp, img);
            } else if grabbing {
                self.cancel_text_grab();
            }
            if self.connected() {
                let ptr = ctx.input(|i| i.pointer.latest_pos());
                let on_ui = ctx.memory(|m| m.any_popup_open()) || self.popup != 0
                    || ptr.is_some_and(|q| {
                        [self.bar_rect, self.vkb_rect, self.type_rect, self.grab_rect, if self.popup != 0 { self.popup_rect } else { None }]
                            .iter()
                            .flatten()
                            .any(|r| r.contains(q))
                    });
                let hovering = resp.hovered() && !on_ui && ptr.is_some_and(|q| img.contains(q));
                if hovering && !self.rel_mode && !grabbing && live {
                    match self.cursor_style {
                        CursorStyle::System => ctx.set_cursor_icon(egui::CursorIcon::Crosshair),
                        CursorStyle::Hidden => ctx.set_cursor_icon(egui::CursorIcon::None),
                        CursorStyle::Dot => {
                            ctx.set_cursor_icon(egui::CursorIcon::None);
                            if let Some(q) = ptr {
                                p.circle_filled(q, 3.0, Color32::from_rgba_unmultiplied(0, 0, 0, 190));
                                p.circle_filled(q, 2.0, Color32::from_rgba_unmultiplied(255, 255, 255, 235));
                            }
                        }
                    }
                }
                // Clicking the on-screen keyboard doesn't take the keyboard back from the server,
                // so the real keyboard keeps working alongside it.
                let on_vkb = self.vkb_rect.is_some_and(|r| ctx.input(|i| i.pointer.interact_pos()).is_some_and(|q| r.contains(q)));
                if resp.clicked_elsewhere() && !self.locked && !on_vkb {
                    self.kb_focus = false;
                }
                if live && !grabbing {
                    self.mouse(ctx, &resp, img);
                }
            }
            // Status card (progress, no signal, problems).
            let card = match &self.progress {
                Some((l, f)) => Some(format!("{l} {}%", (f * 100.0).round() as i32)),
                None => self.overlay.clone(),
            };
            if let Some(t) = card {
                // A HUD bezel, like the ones macOS shows for volume or brightness.
                let hud_t = crate::theme::hud_text();
                let galley = p.layout(t, egui::FontId::proportional(13.0), hud_t, 460.0);
                let at = if live { avail.center() } else { Pos2::new(avail.center().x, avail.max.y - 110.0) };
                let pad = Vec2::new(40.0, if self.progress.is_some() { 44.0 } else { 26.0 });
                let r = Rect::from_center_size(at, galley.size() + pad);
                p.rect(r, Rounding::same(12.0), crate::theme::hud_fill(), Stroke::new(1.0_f32, crate::theme::hud_stroke()));
                p.galley(Pos2::new(r.center().x - galley.size().x / 2.0, r.min.y + 13.0), galley, hud_t);
                if let Some((_, f)) = &self.progress {
                    let bar = Rect::from_min_size(Pos2::new(r.min.x + 20.0, r.max.y - 16.0), Vec2::new(r.width() - 40.0, 4.0));
                    p.rect_filled(bar, Rounding::same(2.0), Color32::from_white_alpha(40));
                    p.rect_filled(Rect::from_min_size(bar.min, Vec2::new(bar.width() * f.clamp(0.0, 1.0), 4.0)), Rounding::same(2.0), Color32::WHITE);
                }
            }
            // Keep notices above the on-screen keyboard when it's open.
            let bottom = self.vkb_rect.map(|r| r.min.y - 4.0).unwrap_or(avail.max.y);
            // Small notices at the bottom that fade away.
            let age = self.toast_at.elapsed().as_secs_f32();
            // A notice that only repeats the status card's first line isn't shown twice.
            let repeats_card = self.overlay.as_deref().is_some_and(|o| o.lines().next() == Some(self.toast_text.as_str()));
            if !self.toast_text.is_empty() && age < 4.0 && !repeats_card {
                let fade = ((4.0 - age).min(0.5) / 0.5).clamp(0.0, 1.0);
                let galley = p.layout(self.toast_text.clone(), egui::FontId::proportional(12.5), crate::theme::hud_text().gamma_multiply(fade), 560.0);
                let r = Rect::from_center_size(Pos2::new(avail.center().x, bottom - 56.0), galley.size() + Vec2::new(28.0, 14.0));
                p.rect_filled(r, Rounding::same(10.0), crate::theme::hud_fill().gamma_multiply(fade));
                p.galley(r.min + Vec2::new(14.0, 7.0), galley, Color32::WHITE);
                ctx.request_repaint_after(Duration::from_millis(50));
            }
            let hint_y = bottom - 18.0;
            let keys = crate::platform::RELEASE_KEYS;
            let hint = if self.locked {
                Some(format!("Mouse captured — press {keys} to release it"))
            } else if self.kb_focus && live {
                Some(format!("Typing goes to the server — press {keys} to stop"))
            } else {
                None
            };
            if let Some(h) = hint {
                let galley = p.layout_no_wrap(h, egui::FontId::proportional(11.5), crate::theme::hud_muted());
                let r = Rect::from_center_size(Pos2::new(avail.center().x, hint_y), galley.size() + Vec2::new(24.0, 10.0));
                p.rect_filled(r, Rounding::same(11.0), crate::theme::hud_fill());
                p.galley(r.min + Vec2::new(12.0, 5.0), galley, crate::theme::hud_muted());
            }
        });
    }
}

impl eframe::App for Console {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.ctx.is_none() {
            self.ctx = Some(ctx.clone());
        }
        // New video and replies wake the window themselves; this only keeps timers ticking
        // (scheduled key releases, held-back mouse moves, the dongle scan).
        let busy = self.pending || !self.scheduled.is_empty() || self.repeat.is_some() || self.confirm_up.get().is_some();
        ctx.request_repaint_after(Duration::from_millis(if busy { 8 } else { 100 }));
        crate::theme::follow(ctx);
        // Full screen can also be entered with the green window button or the Window menu.
        if let Some(fs) = ctx.input(|i| i.viewport().fullscreen) {
            self.fullscreen = fs;
        }
        self.frames += 1;
        if let Some(path) = self.screenshot.clone() {
            if self.frames >= 120 && !self.shot_requested {
                self.shot_requested = true;
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
            }
            let shot = ctx.input(|i| i.raw.events.iter().find_map(|e| match e {
                egui::Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            }));
            if let Some(img) = shot {
                if let Err(e) = crate::save_png(&path, &img) {
                    eprintln!("could not save screenshot: {e}");
                }
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            if self.frames > 600 {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
        if self.quit_at.is_some_and(|t| Instant::now() >= t) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::WindowFocused(false)))) {
            self.release_all();
            self.prev_mods = [false; 4];
            self.unlock(ctx);
        }
        if let Some(d) = &self.dongle {
            d.paused.store(ctx.input(|i| i.viewport().minimized.unwrap_or(false)), Ordering::Relaxed);
        }
        self.poll_device();
        self.tick_keep_awake();
        if let Some(rx) = &self.clip_saving {
            if let Ok(res) = rx.try_recv() {
                self.clip_saving = None;
                self.message = match res {
                    Ok(path) => format!("Saved clip {}", path.display()),
                    Err(e) => format!("Couldn't save clip: {e}"),
                };
            }
        }
        if let Some(rx) = &self.update_rx {
            if let Ok(res) = rx.try_recv() {
                self.update_rx = None;
                self.message = match &res {
                    crate::update::UpdateResult::UpToDate(v) => format!("Crash Cart Console v{v} is up to date."),
                    crate::update::UpdateResult::Available { latest, .. } => format!("Update available: {latest}."),
                    crate::update::UpdateResult::Error(e) => e.clone(),
                };
                self.update_status = Some(res);
            }
        }
        self.take_keyboard(ctx);
        self.run_scheduled();
        self.update_texture(ctx);
        if self.message != self.toast_text {
            self.toast_text = self.message.clone();
            self.toast_at = Instant::now();
        }
        // The Mac menu bar: installed once, then its commands are run here.
        if !self.menu_tried {
            self.menu_tried = true;
            let keys: Vec<&str> = REPEAT_KEYS.iter().map(|(n, _)| *n).collect();
            self.menu = MacMenu::install(ctx, &keys);
        }
        if let Some(mut m) = self.menu.take() {
            for a in m.poll() {
                self.run_action(ctx, a);
            }
            m.sync(&self.menu_state());
            self.menu = Some(m);
        }
        // Command-Comma also works where there's no menu bar.
        if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Comma)) && !self.kb_focus {
            self.show_settings = true;
        }
        self.save_prefs();
        self.maybe_save_window_geometry(ctx);
        self.update_title(ctx);
        self.poll_text_grab(ctx);
        self.text_grab_keys(ctx);
        self.toolbar(ctx);
        self.keyboard_panel(ctx);
        self.screen(ctx);
        self.firmware_dialog(ctx);
        self.text_grab_panel(ctx);
        self.settings_window(ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.release_all();
        if let Some(a) = self.audio.take() {
            a.stop();
        }
        if let Some(d) = &self.dongle {
            d.close();
        }
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::Receiver;

    const DOWN_ARROW: u8 = 0x51;

    /// A console connected to a stand-in adapter; returns what the console sends it.
    fn console(kind: usbdev::Kind) -> (Console, Receiver<Vec<u8>>) {
        let mut c = Console::new(None, None, None);
        let (d, rx, _etx, _alive) = Dongle::other(kind, "test");
        c.dongle = Some(d);
        c.kb_focus = true;
        (c, rx)
    }

    /// The key messages sent so far: (USB key code, pressed, all keys up).
    fn keys_sent(rx: &Receiver<Vec<u8>>) -> Vec<(u8, bool, bool)> {
        rx.try_iter().filter_map(|m| match m[..] {
            [b'k', u, _, down, all_up] => Some((u, down != 0, all_up != 0)),
            _ => None,
        }).collect()
    }

    #[test]
    fn a_window_key_press_and_release_reach_the_server() {
        let (mut c, rx) = console(usbdev::Kind::StarTech);
        c.key(DOWN_ARROW, true);
        c.key(DOWN_ARROW, false);
        assert_eq!(keys_sent(&rx), vec![(DOWN_ARROW, true, false), (DOWN_ARROW, false, true)]);
    }

    #[test]
    fn kvm_go_window_repeats_are_tapped_no_faster_than_the_taps_go_out() {
        let (mut c, rx) = console(usbdev::Kind::Openterface);
        c.key(DOWN_ARROW, true);
        c.last_repeat_tap = Instant::now() - REPEAT_TAP_EVERY;
        c.repeat_tap(DOWN_ARROW);
        c.repeat_tap(DOWN_ARROW);
        assert_eq!(keys_sent(&rx), vec![(DOWN_ARROW, true, false), (DOWN_ARROW, true, false)]);
    }

    #[test]
    fn everything_up_is_said_again_shortly_after() {
        let (mut c, rx) = console(usbdev::Kind::Openterface);
        c.key(DOWN_ARROW, true);
        c.key(DOWN_ARROW, false);
        let _ = keys_sent(&rx);
        std::thread::sleep(KEY_UP_AGAIN + Duration::from_millis(5));
        c.run_scheduled();
        assert_eq!(keys_sent(&rx), vec![(DOWN_ARROW, false, true)]);
    }

    #[test]
    fn type_out_spaces_repeated_keys_on_kvm_go() {
        let (mut kvm, _rx) = console(usbdev::Kind::Openterface);
        kvm.type_out("book", false);
        let downs: Vec<(Instant, u8)> = kvm
            .scheduled
            .iter()
            .filter_map(|(t, m)| match m[..] {
                [b'k', u, _, 1, _] if !proto::is_modifier(u) => Some((*t, u)),
                _ => None,
            })
            .collect();
        assert_eq!(downs.len(), 4);
        // Distinct keys ('b' -> 'o') stay 30 ms apart; repeated 'o' -> 'o' waits >= 80 ms.
        assert_eq!(downs[1].0.duration_since(downs[0].0), Duration::from_millis(30));
        assert!(downs[2].0.duration_since(downs[1].0) >= Duration::from_millis(80));
        assert_eq!(downs[3].0.duration_since(downs[2].0), Duration::from_millis(30));

        // Shifted then unshifted of the same HID usage ("Aa") also waits >= 80 ms.
        kvm.scheduled.clear();
        kvm.type_out("Aa", false);
        let downs: Vec<Instant> = kvm
            .scheduled
            .iter()
            .filter_map(|(t, m)| match m[..] {
                [b'k', 0x04, _, 1, _] => Some(*t),
                _ => None,
            })
            .collect();
        assert_eq!(downs.len(), 2);
        assert!(downs[1].duration_since(downs[0]) >= Duration::from_millis(80));

        // StarTech keeps its 30 ms spacing for repeated keys.
        let (mut st, _rx) = console(usbdev::Kind::StarTech);
        st.type_out("oo", false);
        let downs: Vec<Instant> = st
            .scheduled
            .iter()
            .filter_map(|(t, m)| match m[..] {
                [b'k', u, _, 1, _] if !proto::is_modifier(u) => Some(*t),
                _ => None,
            })
            .collect();
        assert_eq!(downs.len(), 2);
        assert_eq!(downs[1].duration_since(downs[0]), Duration::from_millis(30));
    }

    #[test]
    fn disconnect_clears_stale_session_state() {
        let (mut c, _rx) = console(usbdev::Kind::StarTech);
        c.type_out("secret", true);
        c.confirm_up.set(Some((Instant::now() + KEY_UP_AGAIN, 0x04)));
        c.firmware_prompt = Some(vec![1, 2, 3]);
        c.installing_until = Some(Instant::now() + Duration::from_secs(10));
        c.status_retry = Some(Instant::now() + Duration::from_secs(3));
        c.grab.picking = true;
        c.start_boot_key(0);

        c.disconnect("Disconnected.");
        assert!(c.scheduled.is_empty());
        assert!(c.confirm_up.get().is_none());
        assert!(c.firmware_prompt.is_none());
        assert!(c.installing_until.is_none());
        assert!(c.status_retry.is_none());
        assert!(!c.grab.picking);
        // One-Tap Key stays armed across an automatic drop (e.g. server reboot).
        assert!(c.repeat.is_some());
    }

    #[test]
    fn stray_key_release_does_not_send_phantom_keypress() {
        let (mut c, rx) = console(usbdev::Kind::StarTech);
        let ctx = egui::Context::default();
        let mut raw = egui::RawInput::default();
        raw.events.push(egui::Event::Key {
            key: egui::Key::Tab,
            physical_key: Some(egui::Key::Tab),
            pressed: false,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        });
        ctx.begin_pass(raw);
        c.take_keyboard(&ctx);
        let _ = ctx.end_pass();
        assert!(keys_sent(&rx).is_empty(), "stray Tab release must not emit a press");
        assert!(c.scheduled.is_empty());
    }
}
