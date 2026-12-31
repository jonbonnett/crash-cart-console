//! The dongle's protocol and picture format.
//! Every number is written down in `docs/PROTOCOL.md`.

pub const USB_VENDOR: u16 = 0x152A;
pub const USB_PRODUCT: u16 = 0x8460;
pub const EP_CMD_OUT: u8 = 0x04;
pub const EP_REPLY_IN: u8 = 0x83;
pub const EP_VIDEO_IN: u8 = 0x82;
pub const FB_W: usize = 1920;
pub const FB_H: usize = 1600;
pub const TILE: usize = 16;
pub const MISC_NAMES: [&str; 9] =
    ["phase", "posX", "posY", "noise", "flatness", "mouseDis", "macosMouse", "mouseRel", "forceRel"];
pub const NO_VIDEO_NAMES: [&str; 8] = [
    "Okay", "No video signal", "Bad video mode", "DPMS Standby mode", "DPMS Power down", "No power",
    "Changing video", "Authcode issue",
];
#[allow(dead_code)]
pub const KBD_TYPES: [&str; 3] = ["USB", "PS/2", "Sun"];
pub const LED_NUM: u8 = 1;
pub const LED_CAPS: u8 = 2;
pub const LED_SCROLL: u8 = 4;

pub fn misc_index(name: &str) -> u8 {
    MISC_NAMES.iter().position(|n| *n == name).unwrap_or(0) as u8
}

#[inline]
pub fn rgb565(p: u16) -> [u8; 4] {
    [((p >> 8) & 0xF8) as u8, ((p >> 3) & 0xFC) as u8, ((p << 3) & 0xFF) as u8, 255]
}

/// Video tile stream -> RGBA picture (1920x1600, the largest the dongle sends).
pub struct TileDecoder {
    pub rgba: Vec<u8>,
    left: Vec<u8>,
    need: usize,
    pub padding: u64,
    pub bogus: u64,
    pub tiles: u64,
    /// Per row of tiles: the leftmost and rightmost changed tile (min > max means none).
    dirty_rows: Vec<(u8, u8)>,
}

/// A changed part of the picture, ready to copy onto the screen texture.
pub struct Patch {
    pub x: usize,
    pub y: usize,
    pub w: usize,
    pub h: usize,
    pub rgba: Vec<u8>,
}

const CLEAN: (u8, u8) = (u8::MAX, 0);

impl Default for TileDecoder {
    fn default() -> Self {
        let mut rgba = vec![0u8; FB_W * FB_H * 4];
        for px in rgba.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }
        Self { rgba, left: Vec::new(), need: 0, padding: 0, bogus: 0, tiles: 0, dirty_rows: vec![(0, (FB_W / TILE - 1) as u8); FB_H / TILE] }
    }
}

impl TileDecoder {
    pub fn reset_partial(&mut self) {
        self.left.clear();
        self.need = 0;
    }

    /// One USB transfer of stream. Returns true when it looked damaged.
    pub fn feed(&mut self, chunk: &[u8]) -> bool {
        let bogus_before = self.bogus;
        let mut off = 0;
        if !self.left.is_empty() {
            let take = (self.need - self.left.len()).min(chunk.len());
            self.left.extend_from_slice(&chunk[..take]);
            off = take;
            if self.left.len() < self.need {
                return false;
            }
            let merged = std::mem::take(&mut self.left);
            self.process(&merged, 0, false);
        }
        self.process(chunk, off, true);
        self.bogus != bogus_before
    }

    fn process(&mut self, b: &[u8], mut pos: usize, keep_leftover: bool) {
        let end = b.len();
        let tiles_w = FB_W / TILE;
        let tiles_h = FB_H / TILE;
        while pos + 4 <= end {
            let w0 = u16::from_le_bytes([b[pos], b[pos + 1]]);
            let w1 = u16::from_le_bytes([b[pos + 2], b[pos + 3]]);
            if w0 & w1 == 0xFFFF {
                // padding up to the next 512-byte boundary of the transfer
                self.padding += 1;
                pos += 512 - (pos & 511);
                continue;
            }
            let solid = w1 & 0x4000 != 0;
            if !solid && pos + 0x204 > end {
                if keep_leftover {
                    self.left = b[pos..end].to_vec();
                    self.need = 0x204;
                }
                return;
            }
            let tx = (w1 & 0x7F) as usize;
            let ty = ((w1 >> 7) & 0x7F) as usize;
            if tx >= tiles_w || ty >= tiles_h {
                self.bogus += 1;
                pos += 4;
                continue;
            }
            let base = (ty * TILE * FB_W + tx * TILE) * 4;
            if solid {
                let c = rgb565(w0);
                for row in 0..TILE {
                    let i = base + row * FB_W * 4;
                    for px in self.rgba[i..i + TILE * 4].as_chunks_mut::<4>().0 {
                        px.copy_from_slice(&c);
                    }
                }
                pos += 4;
            } else {
                let mut p = pos + 4;
                for row in 0..TILE {
                    let i = base + row * FB_W * 4;
                    for col in 0..TILE {
                        let v = u16::from_le_bytes([b[p], b[p + 1]]);
                        self.rgba[i + col * 4..i + col * 4 + 4].copy_from_slice(&rgb565(v));
                        p += 2;
                    }
                }
                pos += 0x204;
            }
            self.tiles += 1;
            let r = &mut self.dirty_rows[ty];
            r.0 = r.0.min(tx as u8);
            r.1 = r.1.max(tx as u8);
        }
    }

    /// Mark the whole picture as changed (e.g. after the screen size changes).
    pub fn mark_all(&mut self) {
        self.dirty_rows.fill((0, (FB_W / TILE - 1) as u8));
    }

    /// The parts of the top-left w x h that changed since the last call, as few rectangles as
    /// practical: neighbouring rows of changed tiles are merged into one band.
    pub fn take_patches(&mut self, w: usize, h: usize) -> Vec<Patch> {
        let (w, h) = (w.min(FB_W), h.min(FB_H));
        let mut out = Vec::new();
        let mut band: Option<(usize, usize, usize, usize)> = None; // first row, last row, x0 tile, x1 tile
        let rows = h.div_ceil(TILE);
        for ty in 0..=rows {
            let r = if ty < rows { std::mem::replace(&mut self.dirty_rows[ty], CLEAN) } else { CLEAN };
            if r.0 <= r.1 && (r.0 as usize) * TILE < w {
                band = Some(match band {
                    Some((a, _, x0, x1)) => (a, ty, x0.min(r.0 as usize), x1.max(r.1 as usize)),
                    None => (ty, ty, r.0 as usize, r.1 as usize),
                });
            } else if let Some((a, b, x0, x1)) = band.take() {
                let (px, py) = (x0 * TILE, a * TILE);
                let pw = ((x1 + 1) * TILE).min(w) - px;
                let ph = ((b + 1) * TILE).min(h) - py;
                let mut rgba = Vec::with_capacity(pw * ph * 4);
                for y in py..py + ph {
                    let i = (y * FB_W + px) * 4;
                    rgba.extend_from_slice(&self.rgba[i..i + pw * 4]);
                }
                out.push(Patch { x: px, y: py, w: pw, h: ph, rgba });
            }
        }
        // Rows below the visible picture don't matter.
        for r in self.dirty_rows.iter_mut().skip(rows) {
            *r = CLEAN;
        }
        out
    }

    /// One row of a picture that came in whole (Openterface: a webcam-style frame), as BGRA
    /// (or BGRX) pixels. Only the 16-pixel tiles that really changed are marked, so a still
    /// screen costs no texture uploads, as with the dongle's own stream.
    #[cfg_attr(not(any(target_os = "macos", windows)), allow(dead_code))]
    pub fn put_bgra_row(&mut self, y: usize, row: &[u8]) {
        if y >= FB_H {
            return;
        }
        let w = (row.len() / 4).min(FB_W);
        let start = y * FB_W * 4;
        let dst = &mut self.rgba[start..start + w * 4];
        let ty = y / TILE;
        for (tx, (d, s)) in dst.chunks_mut(TILE * 4).zip(row[..w * 4].chunks(TILE * 4)).enumerate() {
            let mut changed = false;
            for (d, s) in d.as_chunks_mut::<4>().0.iter_mut().zip(s.as_chunks::<4>().0) {
                let px = [s[2], s[1], s[0], 255];
                if *d != px {
                    *d = px;
                    changed = true;
                }
            }
            if changed {
                let r = &mut self.dirty_rows[ty];
                r.0 = r.0.min(tx as u8);
                r.1 = r.1.max(tx as u8);
            }
        }
    }

    /// The top-left w x h of the picture, as tightly packed RGBA.
    pub fn crop(&self, w: usize, h: usize) -> Vec<u8> {
        let (w, h) = (w.min(FB_W), h.min(FB_H));
        let mut out = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            let i = y * FB_W * 4;
            out.extend_from_slice(&self.rgba[i..i + w * 4]);
        }
        out
    }
}

/// Status message `S` (29 bytes, `>6B2H3BHLB9s`).
#[derive(Clone, Debug, Default)]
pub struct Status {
    pub fpga_loaded: bool,
    pub fpga_powered: bool,
    pub kbd_type: u8,
    pub km_okay: bool,
    pub leds: u8,
    pub no_video: u8,
    pub w: u16,
    pub h: u16,
    pub hz: u8,
    pub ticks: u16,
    pub words: u32,
    pub fps: u8,
    pub misc: [u8; 9],
}

impl Status {
    /// The status as the dongle sends it (the reverse of `parse_status`). The Openterface
    /// link answers the app's status requests with one of these.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut a = vec![
            self.fpga_loaded as u8, self.fpga_powered as u8, self.kbd_type, self.km_okay as u8,
            self.leds, self.no_video,
        ];
        a.extend_from_slice(&self.w.to_be_bytes());
        a.extend_from_slice(&self.h.to_be_bytes());
        a.extend_from_slice(&[self.hz, 1, 0]);
        a.extend_from_slice(&self.ticks.to_be_bytes());
        a.extend_from_slice(&self.words.to_be_bytes());
        a.push(self.fps);
        a.extend_from_slice(&self.misc);
        a
    }
}

pub fn parse_status(a: &[u8]) -> Option<Status> {
    if a.len() != 29 {
        return None;
    }
    let mut misc = [0u8; 9];
    misc.copy_from_slice(&a[20..29]);
    Some(Status {
        fpga_loaded: a[0] != 0,
        fpga_powered: a[1] != 0,
        kbd_type: a[2],
        km_okay: a[3] != 0,
        leds: a[4],
        no_video: a[5],
        w: u16::from_be_bytes([a[6], a[7]]),
        h: u16::from_be_bytes([a[8], a[9]]),
        hz: a[10],
        ticks: u16::from_be_bytes([a[13], a[14]]),
        words: u32::from_be_bytes([a[15], a[16], a[17], a[18]]),
        fps: a[19],
        misc,
    })
}

/// Picture sizes that real servers send (VESA/CEA modes). The dongle measures the incoming
/// signal itself; when a server switches mode while it measures (for example, Linux taking
/// over the screen during boot), it can latch on to an in-between mode such as 1600x1208 at
/// 63 Hz and keep it. The picture then shows squeezed and shifted, with an edge cut off, until
/// the dongle measures again.
pub const KNOWN_SIZES: &[(u16, u16)] = &[
    (640, 350), (640, 400), (640, 480), (720, 400), (720, 480), (720, 576), (800, 600),
    (832, 624), (848, 480), (1024, 600), (1024, 768), (1152, 864), (1152, 870), (1152, 900),
    (1280, 720), (1280, 768), (1280, 800), (1280, 960), (1280, 1024), (1360, 768), (1366, 768),
    (1400, 1050), (1440, 900), (1600, 900), (1600, 1200), (1680, 1050), (1792, 1344),
    (1856, 1392), (1920, 1080), (1920, 1200), (1920, 1440),
];
/// Refresh rates those modes use (a measured rate within 1 Hz of one counts).
pub const KNOWN_HZ: &[u8] = &[50, 56, 60, 67, 70, 72, 75, 85];

/// Whether a mode the dongle reports looks like one a server really sends.
pub fn mode_is_plausible(w: u16, h: u16, hz: u8) -> bool {
    let size = KNOWN_SIZES.contains(&(w, h));
    let rate = KNOWN_HZ.iter().any(|&k| (hz as i32 - k as i32).abs() <= 1);
    size && rate
}

pub fn asciiz(b: &[u8]) -> String {
    b.iter().take_while(|c| **c != 0).map(|c| *c as char).collect()
}

/// Versions `V` (`>IB16s16s8s12s2B`, short replies padded): (main stamp, rows, ddc choice).
pub fn parse_versions(a: &[u8]) -> (u32, Vec<(String, String)>, u8) {
    let mut f = [0u8; 59];
    let n = a.len().min(59);
    f[..n].copy_from_slice(&a[..n]);
    let stamp = u32::from_be_bytes([f[0], f[1], f[2], f[3]]);
    let hexs = |s: &[u8]| s.iter().map(|x| format!("{x:02x}")).collect::<String>();
    let rows = vec![
        ("Serial".into(), hexs(&f[37..45])),
        ("Mainline".into(), asciiz(&f[21..37])),
        ("Boot".into(), asciiz(&f[5..21])),
        ("FPGA revision".into(), f[4].to_string()),
        ("Stampcode".into(), format!("0x{stamp:08x}")),
        ("Branding".into(), format!("{:03}", f[57])),
    ];
    (stamp, rows, f[58])
}

/// Not the dongle's: the app's own message for the Openterface KVM-Go's USB drive
/// (`openterface.rs`). One byte follows: 1 to put the drive on the server, 0 on this computer.
pub const DRIVE_MSG: u8 = b'#';

pub fn drive_msg(to_server: bool) -> Vec<u8> {
    vec![DRIVE_MSG, to_server as u8]
}

/// Openterface-only message selecting black-bar cropping for absolute mouse mapping.
pub const CROP_MSG: u8 = b'C';

/// How Openterface absolute mouse coordinates handle black pillarbox/letterbox bars inside the
/// capture frame (e.g. a 4:3 VGA BIOS screen inside a 16:9 capture stream).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum CropMode {
    /// Map the full capture frame (0..width, 0..height).
    Off = 0,
    /// Auto-detect symmetric black bars on the capture edges and map inside the active video.
    #[default]
    Auto = 1,
    /// Assume a centered 4:3 picture inside a wider capture frame.
    FourThree = 2,
}

impl CropMode {
    pub const ALL: [CropMode; 3] = [CropMode::Auto, CropMode::Off, CropMode::FourThree];
    pub fn label(self) -> &'static str {
        match self {
            CropMode::Auto => "Automatic (detect black bars)",
            CropMode::Off => "Off (full capture frame)",
            CropMode::FourThree => "Centered 4:3 area",
        }
    }
    pub fn code(self) -> &'static str {
        match self {
            CropMode::Auto => "auto",
            CropMode::Off => "off",
            CropMode::FourThree => "4:3",
        }
    }
    pub fn from_code(s: &str) -> Self {
        match s {
            "off" => CropMode::Off,
            "4:3" => CropMode::FourThree,
            _ => CropMode::Auto,
        }
    }
    pub fn from_byte(b: u8) -> Self {
        match b {
            0 => CropMode::Off,
            2 => CropMode::FourThree,
            _ => CropMode::Auto,
        }
    }
}

pub fn crop_msg(mode: CropMode) -> Vec<u8> {
    vec![CROP_MSG, mode as u8]
}

pub fn key_msg(usage: u8, down: bool, all_up: bool) -> Vec<u8> {
    vec![b'k', usage, 0, down as u8, all_up as u8]
}

pub fn mouse_msg(abs: bool, buttons: u8, x: i32, y: i32, dz: i32) -> Vec<u8> {
    let c = |v: i32| (v.clamp(-32768, 32767) as i16).to_be_bytes();
    let (x, y, z) = (c(x), c(y), c(dz));
    vec![b'm', abs as u8, buttons, x[0], x[1], y[0], y[1], z[0], z[1]]
}

/// Extended mouse message for Openterface (`openterface.rs`), appending horizontal pan (`dh`,
/// 120 per notch, positive = pan right) and allowing Back (`0x08`) / Forward (`0x10`) button bits.
pub fn mouse_msg_ext(abs: bool, buttons: u8, x: i32, y: i32, dz: i32, dh: i32) -> Vec<u8> {
    let c = |v: i32| (v.clamp(-32768, 32767) as i16).to_be_bytes();
    let (x, y, z, h) = (c(x), c(y), c(dz), c(dh));
    vec![b'm', abs as u8, buttons, x[0], x[1], y[0], y[1], z[0], z[1], h[0], h[1]]
}

pub fn set_misc_msg(name: &str, value: i32) -> Vec<u8> {
    let v = if value < 0 { value + 256 } else { value };
    vec![b'y', misc_index(name), (v & 0xFF) as u8]
}

/// FPGA blocks: `f` + seq + len + data padded to the block size (512 or 64 bytes in all).
pub fn fpga_messages(data: &[u8], high_speed: bool) -> Vec<Vec<u8>> {
    let blk = if high_speed { 507 } else { 507 - 448 };
    let mut out = Vec::new();
    let mut seq: u16 = 0;
    let mut off = 0;
    loop {
        let here = &data[off.min(data.len())..(off + blk).min(data.len())];
        let mut m = vec![0u8; 5 + blk];
        m[0] = b'f';
        m[1..3].copy_from_slice(&seq.to_be_bytes());
        m[3..5].copy_from_slice(&(here.len() as u16).to_be_bytes());
        m[5..5 + here.len()].copy_from_slice(here);
        out.push(m);
        if here.is_empty() {
            break;
        }
        seq = seq.wrapping_add(1);
        off += blk;
    }
    out
}

/// Firmware blocks: `w` + offset + 64 bytes; the last has offset 65535 and no data.
pub fn firmware_messages(fw: &[u8]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let mut off = 0usize;
    loop {
        let here = &fw[off.min(fw.len())..(off + 64).min(fw.len())];
        let o: u16 = if here.is_empty() { 65535 } else { off as u16 };
        let mut m = vec![0u8; 67];
        m[0] = b'w';
        m[1..3].copy_from_slice(&o.to_be_bytes());
        m[3..3 + here.len()].copy_from_slice(here);
        out.push(m);
        if here.is_empty() {
            break;
        }
        off += 64;
    }
    out
}

pub fn firmware_stamp(fw: &[u8]) -> Option<u32> {
    (fw.len() > 24_000).then(|| u32::from_be_bytes([fw[34], fw[35], fw[36], fw[37]]))
}

/// Keyboard key (egui) -> USB HID usage.
pub fn hid_for(key: eframe::egui::Key) -> Option<u8> {
    use eframe::egui::Key::*;
    Some(match key {
        A => 0x04, B => 0x05, C => 0x06, D => 0x07, E => 0x08, F => 0x09, G => 0x0A, H => 0x0B,
        I => 0x0C, J => 0x0D, K => 0x0E, L => 0x0F, M => 0x10, N => 0x11, O => 0x12, P => 0x13,
        Q => 0x14, R => 0x15, S => 0x16, T => 0x17, U => 0x18, V => 0x19, W => 0x1A, X => 0x1B,
        Y => 0x1C, Z => 0x1D,
        Num1 => 0x1E, Num2 => 0x1F, Num3 => 0x20, Num4 => 0x21, Num5 => 0x22, Num6 => 0x23,
        Num7 => 0x24, Num8 => 0x25, Num9 => 0x26, Num0 => 0x27,
        Enter => 0x28, Escape => 0x29, Backspace => 0x2A, Tab => 0x2B, Space => 0x2C,
        Minus => 0x2D, Equals | Plus => 0x2E, OpenBracket => 0x2F, CloseBracket => 0x30,
        Backslash | Pipe => 0x31, Semicolon | Colon => 0x33, Quote => 0x34, Backtick => 0x35,
        Comma => 0x36, Period => 0x37, Slash | Questionmark => 0x38,
        F1 => 0x3A, F2 => 0x3B, F3 => 0x3C, F4 => 0x3D, F5 => 0x3E, F6 => 0x3F, F7 => 0x40,
        F8 => 0x41, F9 => 0x42, F10 => 0x43, F11 => 0x44, F12 => 0x45,
        F13 => 0x68, F14 => 0x69, F15 => 0x6A, F16 => 0x6B, F17 => 0x6C, F18 => 0x6D,
        F19 => 0x6E, F20 => 0x6F, F21 => 0x70, F22 => 0x71, F23 => 0x72, F24 => 0x73,
        Insert => 0x49, Home => 0x4A, PageUp => 0x4B, Delete => 0x4C, End => 0x4D,
        PageDown => 0x4E, ArrowRight => 0x4F, ArrowLeft => 0x50, ArrowDown => 0x51, ArrowUp => 0x52,
        _ => return None,
    })
}

/// Target server keyboard layout used by "Type Text on Server".
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum KeyboardLayout {
    #[default]
    Us,
    Uk,
    De,
    Fr,
    CaFr,
}

impl KeyboardLayout {
    pub const ALL: [KeyboardLayout; 5] = [
        KeyboardLayout::Us,
        KeyboardLayout::Uk,
        KeyboardLayout::De,
        KeyboardLayout::Fr,
        KeyboardLayout::CaFr,
    ];
    pub fn name(self) -> &'static str {
        match self {
            KeyboardLayout::Us => "US QWERTY",
            KeyboardLayout::Uk => "UK QWERTY",
            KeyboardLayout::De => "German QWERTZ",
            KeyboardLayout::Fr => "French AZERTY",
            KeyboardLayout::CaFr => "Canadian French",
        }
    }
    pub fn code(self) -> &'static str {
        match self {
            KeyboardLayout::Us => "us",
            KeyboardLayout::Uk => "uk",
            KeyboardLayout::De => "de",
            KeyboardLayout::Fr => "fr",
            KeyboardLayout::CaFr => "ca-fr",
        }
    }
    pub fn from_code(s: &str) -> Self {
        match s {
            "uk" => KeyboardLayout::Uk,
            "de" => KeyboardLayout::De,
            "fr" => KeyboardLayout::Fr,
            "ca-fr" => KeyboardLayout::CaFr,
            _ => KeyboardLayout::Us,
        }
    }
}

/// Modifier flags returned by [`hid_for_char_in`].
pub const TYPING_SHIFT: u8 = 0x01;
pub const TYPING_ALTGR: u8 = 0x02;

/// HID key and whether Shift is needed to type one character (US layout).
#[cfg_attr(not(test), allow(dead_code))]
pub fn hid_for_char(c: char) -> Option<(u8, bool)> {
    let (u, m) = hid_for_char_in(c, KeyboardLayout::Us)?;
    Some((u, m & TYPING_SHIFT != 0))
}

/// HID key usage and modifier flags (`TYPING_SHIFT` / `TYPING_ALTGR`) for `c` on `layout`.
pub fn hid_for_char_in(c: char, layout: KeyboardLayout) -> Option<(u8, u8)> {
    match layout {
        KeyboardLayout::Us => hid_us(c),
        KeyboardLayout::Uk => hid_uk(c),
        KeyboardLayout::De => hid_de(c),
        KeyboardLayout::Fr => hid_fr(c),
        KeyboardLayout::CaFr => hid_ca_fr(c),
    }
}

fn hid_us(c: char) -> Option<(u8, u8)> {
    let plain = "abcdefghijklmnopqrstuvwxyz";
    if let Some(i) = plain.find(c) {
        return Some((0x04 + i as u8, 0));
    }
    if let Some(i) = plain.to_uppercase().find(c) {
        return Some((0x04 + i as u8, TYPING_SHIFT));
    }
    if let Some(i) = "1234567890".find(c) {
        return Some((0x1E + i as u8, 0));
    }
    if let Some(i) = "!@#$%^&*()".find(c) {
        return Some((0x1E + i as u8, TYPING_SHIFT));
    }
    Some(match c {
        '\n' => (0x28, 0),
        '\t' => (0x2B, 0),
        ' ' => (0x2C, 0),
        '-' => (0x2D, 0), '_' => (0x2D, TYPING_SHIFT),
        '=' => (0x2E, 0), '+' => (0x2E, TYPING_SHIFT),
        '[' => (0x2F, 0), '{' => (0x2F, TYPING_SHIFT),
        ']' => (0x30, 0), '}' => (0x30, TYPING_SHIFT),
        '\\' => (0x31, 0), '|' => (0x31, TYPING_SHIFT),
        ';' => (0x33, 0), ':' => (0x33, TYPING_SHIFT),
        '\'' => (0x34, 0), '"' => (0x34, TYPING_SHIFT),
        '`' => (0x35, 0), '~' => (0x35, TYPING_SHIFT),
        ',' => (0x36, 0), '<' => (0x36, TYPING_SHIFT),
        '.' => (0x37, 0), '>' => (0x37, TYPING_SHIFT),
        '/' => (0x38, 0), '?' => (0x38, TYPING_SHIFT),
        _ => return None,
    })
}

fn hid_uk(c: char) -> Option<(u8, u8)> {
    Some(match c {
        '"' => (0x1F, TYPING_SHIFT),
        '£' => (0x20, TYPING_SHIFT),
        '@' => (0x34, TYPING_SHIFT),
        '#' => (0x32, 0),
        '~' => (0x32, TYPING_SHIFT),
        '\\' => (0x64, 0),
        '|' => (0x64, TYPING_SHIFT),
        _ => return hid_us(c),
    })
}

fn hid_de(c: char) -> Option<(u8, u8)> {
    Some(match c {
        'y' => (0x1D, 0), 'Y' => (0x1D, TYPING_SHIFT),
        'z' => (0x1C, 0), 'Z' => (0x1C, TYPING_SHIFT),
        '"' => (0x1F, TYPING_SHIFT),
        '§' => (0x20, TYPING_SHIFT),
        '&' => (0x23, TYPING_SHIFT),
        '/' => (0x24, TYPING_SHIFT),
        '(' => (0x25, TYPING_SHIFT),
        ')' => (0x26, TYPING_SHIFT),
        '=' => (0x27, TYPING_SHIFT),
        '?' => (0x2D, TYPING_SHIFT),
        '+' => (0x30, 0), '*' => (0x30, TYPING_SHIFT),
        '#' => (0x32, 0), '\'' => (0x32, TYPING_SHIFT),
        '-' => (0x38, 0), '_' => (0x38, TYPING_SHIFT),
        ';' => (0x36, TYPING_SHIFT),
        ':' => (0x37, TYPING_SHIFT),
        '<' => (0x64, 0), '>' => (0x64, TYPING_SHIFT), '|' => (0x64, TYPING_ALTGR),
        '@' => (0x14, TYPING_ALTGR),
        '{' => (0x24, TYPING_ALTGR), '[' => (0x25, TYPING_ALTGR),
        ']' => (0x26, TYPING_ALTGR), '}' => (0x27, TYPING_ALTGR),
        '\\' => (0x2D, TYPING_ALTGR), '~' => (0x30, TYPING_ALTGR),
        _ => return hid_us(c),
    })
}

fn hid_fr(c: char) -> Option<(u8, u8)> {
    Some(match c {
        'a' => (0x14, 0), 'A' => (0x14, TYPING_SHIFT),
        'z' => (0x1A, 0), 'Z' => (0x1A, TYPING_SHIFT),
        'q' => (0x04, 0), 'Q' => (0x04, TYPING_SHIFT),
        'w' => (0x1D, 0), 'W' => (0x1D, TYPING_SHIFT),
        'm' => (0x33, 0), 'M' => (0x33, TYPING_SHIFT),
        '1'..='9' => (0x1E + (c as u8 - b'1'), TYPING_SHIFT),
        '0' => (0x27, TYPING_SHIFT),
        '&' => (0x1E, 0), '"' => (0x20, 0), '\'' => (0x21, 0),
        '(' => (0x22, 0), '-' => (0x23, 0), '_' => (0x25, 0),
        ')' => (0x2D, 0), '=' => (0x2E, 0), '+' => (0x2E, TYPING_SHIFT),
        '#' => (0x20, TYPING_ALTGR), '{' => (0x21, TYPING_ALTGR),
        '[' => (0x22, TYPING_ALTGR), '|' => (0x23, TYPING_ALTGR),
        '\\' => (0x25, TYPING_ALTGR), '@' => (0x27, TYPING_ALTGR),
        ']' => (0x2D, TYPING_ALTGR), '}' => (0x2E, TYPING_ALTGR),
        '$' => (0x30, 0), '*' => (0x32, 0),
        ',' => (0x10, 0), '?' => (0x10, TYPING_SHIFT),
        ';' => (0x36, 0), '.' => (0x36, TYPING_SHIFT),
        ':' => (0x37, 0), '/' => (0x37, TYPING_SHIFT),
        '!' => (0x38, 0),
        '<' => (0x64, 0), '>' => (0x64, TYPING_SHIFT),
        _ => return hid_us(c),
    })
}

fn hid_ca_fr(c: char) -> Option<(u8, u8)> {
    Some(match c {
        '#' => (0x35, 0), '|' => (0x35, TYPING_SHIFT),
        '\\' => (0x35, TYPING_ALTGR),
        '"' => (0x1F, TYPING_SHIFT), '@' => (0x1F, TYPING_ALTGR),
        '/' => (0x20, TYPING_SHIFT),
        '<' => (0x36, TYPING_SHIFT), '>' => (0x37, TYPING_SHIFT),
        '[' => (0x2F, TYPING_ALTGR), ']' => (0x30, TYPING_ALTGR),
        '{' => (0x34, TYPING_ALTGR), '}' => (0x32, TYPING_ALTGR),
        '~' => (0x30, TYPING_ALTGR),
        '?' => (0x23, TYPING_SHIFT),
        _ => return hid_us(c),
    })
}

pub const LCTRL: u8 = 0xE0;
pub const LSHIFT: u8 = 0xE1;
pub const LALT: u8 = 0xE2;
pub const LWIN: u8 = 0xE3;
pub const RCTRL: u8 = 0xE4;
pub const RSHIFT: u8 = 0xE5;
pub const RALT: u8 = 0xE6;
pub const RWIN: u8 = 0xE7;
pub fn is_modifier(u: u8) -> bool {
    (0xE0..=0xE7).contains(&u)
}

/// On-screen keyboard rows: (label, usage or 0 for a gap, width in key units, shifted label).
pub type VKey = (&'static str, u8, f32, &'static str);
pub fn vkb_rows() -> Vec<Vec<VKey>> {
    const G: u8 = 0;
    vec![
        vec![("Esc", 0x29, 1.0, ""), ("", G, 1.0, ""), ("F1", 0x3A, 1.0, ""), ("F2", 0x3B, 1.0, ""), ("F3", 0x3C, 1.0, ""),
            ("F4", 0x3D, 1.0, ""), ("", G, 0.5, ""), ("F5", 0x3E, 1.0, ""), ("F6", 0x3F, 1.0, ""), ("F7", 0x40, 1.0, ""),
            ("F8", 0x41, 1.0, ""), ("", G, 0.5, ""), ("F9", 0x42, 1.0, ""), ("F10", 0x43, 1.0, ""), ("F11", 0x44, 1.0, ""),
            ("F12", 0x45, 1.0, ""), ("", G, 0.5, ""), ("PrtSc", 0x46, 1.0, ""), ("ScrLk", 0x47, 1.0, ""), ("Pause", 0x48, 1.0, "")],
        vec![("`", 0x35, 1.0, "~"), ("1", 0x1E, 1.0, "!"), ("2", 0x1F, 1.0, "@"), ("3", 0x20, 1.0, "#"), ("4", 0x21, 1.0, "$"),
            ("5", 0x22, 1.0, "%"), ("6", 0x23, 1.0, "^"), ("7", 0x24, 1.0, "&"), ("8", 0x25, 1.0, "*"), ("9", 0x26, 1.0, "("),
            ("0", 0x27, 1.0, ")"), ("-", 0x2D, 1.0, "_"), ("=", 0x2E, 1.0, "+"), ("Backspace", 0x2A, 2.0, ""), ("", G, 0.5, ""),
            ("Ins", 0x49, 1.0, ""), ("Home", 0x4A, 1.0, ""), ("PgUp", 0x4B, 1.0, "")],
        vec![("Tab", 0x2B, 1.5, ""), ("Q", 0x14, 1.0, ""), ("W", 0x1A, 1.0, ""), ("E", 0x08, 1.0, ""), ("R", 0x15, 1.0, ""),
            ("T", 0x17, 1.0, ""), ("Y", 0x1C, 1.0, ""), ("U", 0x18, 1.0, ""), ("I", 0x0C, 1.0, ""), ("O", 0x12, 1.0, ""),
            ("P", 0x13, 1.0, ""), ("[", 0x2F, 1.0, "{"), ("]", 0x30, 1.0, "}"), ("\\", 0x31, 1.5, "|"), ("", G, 0.5, ""),
            ("Del", 0x4C, 1.0, ""), ("End", 0x4D, 1.0, ""), ("PgDn", 0x4E, 1.0, "")],
        vec![("Caps Lock", 0x39, 1.75, ""), ("A", 0x04, 1.0, ""), ("S", 0x16, 1.0, ""), ("D", 0x07, 1.0, ""), ("F", 0x09, 1.0, ""),
            ("G", 0x0A, 1.0, ""), ("H", 0x0B, 1.0, ""), ("J", 0x0D, 1.0, ""), ("K", 0x0E, 1.0, ""), ("L", 0x0F, 1.0, ""),
            (";", 0x33, 1.0, ":"), ("'", 0x34, 1.0, "\""), ("Enter", 0x28, 2.25, "")],
        vec![("Shift", LSHIFT, 2.25, ""), ("Z", 0x1D, 1.0, ""), ("X", 0x1B, 1.0, ""), ("C", 0x06, 1.0, ""), ("V", 0x19, 1.0, ""),
            ("B", 0x05, 1.0, ""), ("N", 0x11, 1.0, ""), ("M", 0x10, 1.0, ""), (",", 0x36, 1.0, "<"), (".", 0x37, 1.0, ">"),
            ("/", 0x38, 1.0, "?"), ("Shift", RSHIFT, 2.75, ""), ("", G, 1.5, ""), ("⬆", 0x52, 1.0, "")],
        vec![("Ctrl", LCTRL, 1.25, ""), ("Win", LWIN, 1.25, ""), ("Alt", LALT, 1.25, ""), ("Space", 0x2C, 6.25, ""),
            ("AltGr", RALT, 1.25, ""), ("Win", RWIN, 1.25, ""), ("Menu", 0x65, 1.25, ""), ("Ctrl", RCTRL, 1.25, ""),
            ("", G, 0.5, ""), ("⬅", 0x50, 1.0, ""), ("⬇", 0x51, 1.0, ""), ("➡", 0x4F, 1.0, "")],
    ]
}

pub const SHORTCUTS: &[(&str, &[u8])] = &[
    ("Ctrl-Alt-Del", &[LCTRL, LALT, 0x4C]), ("Win+R", &[LWIN, 0x15]), ("Win+D", &[LWIN, 0x07]),
    ("Win+L", &[LWIN, 0x0F]), ("Alt-Tab", &[LALT, 0x2B]), ("Shift-Alt-Tab", &[LSHIFT, LALT, 0x2B]),
    ("Alt-F4", &[LALT, 0x3D]), ("Ctrl-Esc", &[LCTRL, 0x29]), ("Alt-Esc", &[LALT, 0x29]),
    ("Alt-PrtScn", &[LALT, 0x46]), ("Ctrl-PrtScn", &[LCTRL, 0x46]), ("Power", &[0x66]),
];

#[cfg(test)]
mod tests {
    use super::*;

    fn encode(rgba: &[u8], w: usize, h: usize) -> Vec<u8> {
        let mut out = Vec::new();
        for ty in 0..h.div_ceil(TILE) {
            for tx in 0..w.div_ceil(TILE) {
                let mut px = [0u16; 256];
                for r in 0..TILE {
                    for c in 0..TILE {
                        let k = ((ty * TILE + r).min(h - 1) * w + (tx * TILE + c).min(w - 1)) * 4;
                        px[r * TILE + c] = ((rgba[k] as u16 & 0xF8) << 8) | ((rgba[k + 1] as u16 & 0xFC) << 3) | (rgba[k + 2] as u16 >> 3);
                    }
                }
                let same = px.iter().all(|p| *p == px[0]);
                let w1 = (tx as u16 & 0x7F) | ((ty as u16 & 0x7F) << 7) | if same { 0x4000 } else { 0 };
                if same {
                    out.extend_from_slice(&px[0].to_le_bytes());
                    out.extend_from_slice(&w1.to_le_bytes());
                } else {
                    out.extend_from_slice(&[0, 0]);
                    out.extend_from_slice(&w1.to_le_bytes());
                    for p in px {
                        out.extend_from_slice(&p.to_le_bytes());
                    }
                }
            }
        }
        out
    }

    #[test]
    fn decodes_tiles_split_across_transfers() {
        let (w, h) = (48, 32);
        let mut rgba = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let k = (y * w + x) * 4;
                if x < 16 {
                    rgba[k..k + 3].copy_from_slice(&[255, 136, 0]);
                } else {
                    rgba[k..k + 3].copy_from_slice(&[(x * 5) as u8, (y * 7) as u8, ((x + y) * 3) as u8]);
                }
            }
        }
        let mut s = encode(&rgba, w, h);
        s.extend_from_slice(&[0xFF; 4]);
        let mut d = TileDecoder::default();
        let mut last = 0;
        for cut in [8, 600, 1100, s.len()] {
            d.feed(&s[last..cut]);
            last = cut;
        }
        assert_eq!(d.tiles, 6);
        for y in 0..h {
            for x in 0..w {
                let k = (y * w + x) * 4;
                let i = (y * FB_W + x) * 4;
                assert_eq!(d.rgba[i], rgba[k] & 0xF8);
                assert_eq!(d.rgba[i + 1], rgba[k + 1] & 0xFC);
                assert_eq!(d.rgba[i + 2], rgba[k + 2] & 0xF8);
            }
        }
    }

    #[test]
    fn only_changed_tiles_are_handed_out() {
        let mut d = TileDecoder::default();
        // Everything is new at first: one band covering the visible picture.
        let p = d.take_patches(1024, 768);
        assert_eq!(p.len(), 1);
        assert_eq!((p[0].x, p[0].y, p[0].w, p[0].h), (0, 0, 1024, 768));
        assert!(d.take_patches(1024, 768).is_empty());
        // Two solid tiles in neighbouring rows, one far away.
        let mut s = Vec::new();
        for (tx, ty) in [(3u16, 5u16), (4, 6), (10, 20)] {
            s.extend_from_slice(&0xF800u16.to_le_bytes());
            s.extend_from_slice(&(tx | (ty << 7) | 0x4000).to_le_bytes());
        }
        d.feed(&s);
        let p = d.take_patches(1024, 768);
        assert_eq!(p.len(), 2);
        assert_eq!((p[0].x, p[0].y, p[0].w, p[0].h), (48, 80, 32, 32));
        assert_eq!((p[1].x, p[1].y, p[1].w, p[1].h), (160, 320, 16, 16));
        assert_eq!(p[1].rgba.len(), 16 * 16 * 4);
        assert_eq!(&p[1].rgba[..4], &[0xF8, 0, 0, 255]);
        // A partial tile at the picture's edge is clipped.
        let mut s = Vec::new();
        s.extend_from_slice(&0u16.to_le_bytes());
        s.extend_from_slice(&(62u16 | (47 << 7) | 0x4000).to_le_bytes());
        d.feed(&s);
        let p = d.take_patches(1000, 760);
        assert_eq!((p[0].x, p[0].y, p[0].w, p[0].h), (992, 752, 8, 8));
    }

    #[test]
    fn typing_map() {
        assert_eq!(hid_for_char('a'), Some((0x04, false)));
        assert_eq!(hid_for_char('Z'), Some((0x1D, true)));
        assert_eq!(hid_for_char('0'), Some((0x27, false)));
        assert_eq!(hid_for_char('@'), Some((0x1F, true)));
        assert_eq!(hid_for_char('?'), Some((0x38, true)));
        assert_eq!(hid_for_char('\n'), Some((0x28, false)));
        assert_eq!(hid_for_char('é'), None);
    }

    #[test]
    fn spots_misread_modes() {
        assert!(mode_is_plausible(1920, 1200, 60));
        assert!(mode_is_plausible(1024, 768, 59));
        assert!(mode_is_plausible(720, 400, 70));
        assert!(!mode_is_plausible(1600, 1208, 63));
        assert!(!mode_is_plausible(1920, 1200, 63));
        assert!(!mode_is_plausible(1600, 1208, 60));
    }

    #[test]
    fn status_round_trip() {
        let s = Status { fpga_loaded: true, fpga_powered: true, km_okay: true, leds: 2, w: 1920, h: 1080, hz: 60,
            ticks: 1000, words: 7, fps: 59, misc: [0, 0, 0, 0, 0, 0, 0, 1, 0], ..Default::default() };
        let b = s.to_bytes();
        assert_eq!(b.len(), 29);
        let t = parse_status(&b).unwrap();
        assert_eq!((t.w, t.h, t.hz, t.fps, t.leds, t.misc[7]), (1920, 1080, 60, 59, 2, 1));
        assert!(t.fpga_loaded && t.fpga_powered && t.km_okay);
    }

    #[test]
    fn whole_frame_rows_mark_only_changed_tiles() {
        let mut d = TileDecoder::default();
        d.take_patches(FB_W, FB_H);
        let mut row = vec![0u8; 64 * 4];
        row[40 * 4..40 * 4 + 4].copy_from_slice(&[10, 20, 30, 0]); // BGRX: blue 10, red 30
        d.put_bgra_row(0, &row);
        let p = d.take_patches(64, 16);
        assert_eq!(p.len(), 1);
        assert_eq!((p[0].x, p[0].w), (32, 16), "only the tile holding x=40 changed");
        assert_eq!(&d.rgba[40 * 4..40 * 4 + 4], &[30, 20, 10, 255]);
        d.put_bgra_row(0, &row);
        assert!(d.take_patches(64, 16).is_empty(), "the same row again changes nothing");
    }

    #[test]
    fn message_layouts() {
        assert_eq!(key_msg(0x45, true, false), vec![b'k', 0x45, 0, 1, 0]);
        assert_eq!(mouse_msg(true, 1, 300, -2, -120), vec![b'm', 1, 1, 0x01, 0x2C, 0xFF, 0xFE, 0xFF, 0x88]);
        let f = fpga_messages(&vec![7u8; 1000], true);
        assert!(f.iter().all(|m| m.len() == 512));
        assert_eq!(f.last().unwrap()[3..5], [0, 0]);
        assert_eq!(fpga_messages(&[1, 2, 3], false)[0].len(), 64);
    }
}
