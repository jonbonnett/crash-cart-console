//! Openterface KVM-Go (and the older Openterface Mini-KVM): a KVM-over-USB adapter of a
//! different kind from the StarTech dongle. It is two ordinary USB devices in one:
//!
//! - a video capture chip (MS2130S on the KVM-Go) that the computer sees as a webcam, read
//!   through the system's camera support (`capture`);
//! - a keyboard-and-mouse chip (CH32V208 on the KVM-Go, CH9329 behind a CH340 on the Mini-KVM)
//!   that the computer sees as a USB serial port, spoken to with the CH9329 serial protocol.
//!
//! The rest of the app speaks the StarTech dongle's messages (`proto`). This link takes the
//! same messages and turns them into the Openterface's own: key and mouse messages become
//! CH9329 reports, and status and version requests are answered here from what the picture
//! and the chip report. So the console works the same with either adapter.
//!
//! The protocol is written from WCH's CH9329 serial protocol description (frames
//! `57 AB 00 cmd len data… sum`), not from Openterface's own (AGPL) apps.

use crate::capture::{self, VideoState};
use crate::proto::{self, Status, TileDecoder};
use crate::usbdev::{DevEvent, Dongle, Kind, Waker};
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// Openterface video chips: (vendor, product, model).
pub const VIDEO_CHIPS: &[(u16, u16, &str)] = &[
    (0x345F, 0x2132, "KVM-Go"),   // MS2130S
    (0x345F, 0x2109, "KVM-Go"),   // MS2109S (KVM-Go VGA; it names itself "USB2.0 HUB")
    (0x345F, 0x2130, "Mini-KVM"), // MS2130
    (0x534D, 0x2109, "Mini-KVM"), // MS2109
];
/// Their keyboard-and-mouse chips, as USB serial ports: (vendor, product).
pub const HID_CHIPS: &[(u16, u16)] = &[
    (0x1A86, 0xFE0C), // CH32V208 (KVM-Go)
    (0x1A86, 0x7523), // CH340 in front of a CH9329 (Mini-KVM)
];

/// The chip's normal speed; a CH9329 that was never set up may still be at its factory 9600.
const BAUD: u32 = 115_200;
const BAUD_FACTORY: u32 = 9_600;

/// What a USB scan found of an Openterface.
#[derive(Clone, Debug)]
pub struct Found {
    pub model: &'static str,
    pub video: (u16, u16),
    /// The keyboard-and-mouse chip, if it showed up too.
    pub hid: Option<(u16, u16)>,
}

/// Whether this USB device is part of an Openterface. A CH340 is a common serial chip, so it
/// only counts when an Openterface video chip is plugged in too.
pub fn is_part(vendor: u16, product: u16, all: &[(u16, u16)]) -> bool {
    let video = |v: u16, p: u16| VIDEO_CHIPS.iter().any(|c| (c.0, c.1) == (v, p));
    video(vendor, product)
        || (vendor, product) == KVM_GO_HID
        || (HID_CHIPS.contains(&(vendor, product)) && all.iter().any(|&(v, p)| video(v, p)))
}

/// The KVM-Go's own keyboard-and-mouse chip: only Openterface uses this id.
const KVM_GO_HID: (u16, u16) = (0x1A86, 0xFE0C);

/// Finds all Openterface adapters among the USB devices the computer sees.
pub fn find_all(all: &[(u16, u16)]) -> Vec<Found> {
    let hid = HID_CHIPS.iter().find(|h| all.contains(h)).copied();
    let mut out = Vec::new();
    for &(v, p, model) in VIDEO_CHIPS {
        if all.contains(&(v, p)) {
            out.push(Found { model, video: (v, p), hid });
        }
    }
    // A KVM-Go whose video chip has an id we don't know yet: its keyboard chip is enough to
    // know it's there, and its camera is found by its maker (product 0 = any).
    if out.is_empty() && hid == Some(KVM_GO_HID) {
        out.push(Found { model: "KVM-Go", video: (0x345F, 0), hid });
    }
    out
}

/// Finds an Openterface among the USB devices the computer sees.
#[cfg_attr(not(test), allow(dead_code))]
pub fn find(all: &[(u16, u16)]) -> Option<Found> {
    find_all(all).into_iter().next()
}

// ---------------------------------------------------------------- CH9329 serial protocol

pub mod ch9329 {
    //! Frames: `57 AB` head, address `00`, command, data length, data, then a checksum that is
    //! the low byte of the sum of every byte before it. Each command is answered with the same
    //! command | 0x80 (or | 0xC0 for an error).

    pub const HEAD: [u8; 3] = [0x57, 0xAB, 0x00];
    pub const GET_INFO: u8 = 0x01;
    pub const KEYBOARD: u8 = 0x02;
    pub const MOUSE_ABS: u8 = 0x04;
    pub const MOUSE_REL: u8 = 0x05;
    /// The chip's settings (50 bytes; its serial speed is bytes 3 to 6, high byte first),
    /// read and written. New settings take effect after a reset.
    pub const GET_CONFIG: u8 = 0x08;
    pub const SET_CONFIG: u8 = 0x09;
    pub const RESET: u8 = 0x0F;
    /// KVM-Go only (its CH32V208): which side its USB drive (microSD slot) is on.
    pub const DRIVE: u8 = 0x17;
    pub const DRIVE_TO_HOST: u8 = 0x00;
    pub const DRIVE_TO_SERVER: u8 = 0x01;
    pub const DRIVE_QUERY: u8 = 0x03;
    /// Absolute mouse positions run from 0 to this, whatever the server's screen size.
    pub const ABS_MAX: u32 = 4095;
    /// `GET_INFO` reply `data[4]` bit 0: firmware supports extended mouse frames (Back/Forward
    /// buttons in bits 3..4 and signed horizontal pan in `data[0]`).
    pub const CAP_MOUSE_EXT: u8 = 0x01;
    pub const BUTTONS_LEGACY: u8 = 0x07;
    pub const BUTTONS_EXT: u8 = 0x1F;

    pub fn frame(cmd: u8, data: &[u8]) -> Vec<u8> {
        let mut f = Vec::with_capacity(6 + data.len());
        f.extend_from_slice(&HEAD);
        f.push(cmd);
        f.push(data.len() as u8);
        f.extend_from_slice(data);
        let sum = f.iter().fold(0u8, |a, b| a.wrapping_add(*b));
        f.push(sum);
        f
    }

    /// A standard keyboard report: modifier bits, a reserved byte, up to six keys held.
    pub fn keyboard(mods: u8, keys: &[u8]) -> Vec<u8> {
        let mut d = [0u8; 8];
        d[0] = mods;
        for (i, k) in keys.iter().take(6).enumerate() {
            d[2 + i] = *k;
        }
        frame(KEYBOARD, &d)
    }

    /// Legacy absolute mouse (stock CH9329 / older firmware): `data[0]` is mode `0x02`, buttons
    /// (1 left, 2 right, 4 middle), position 0..=4095 each way, and the wheel (positive = up).
    pub fn mouse_abs(buttons: u8, x: u16, y: u16, wheel: i8) -> Vec<u8> {
        let (x, y) = (x.min(ABS_MAX as u16).to_le_bytes(), y.min(ABS_MAX as u16).to_le_bytes());
        frame(MOUSE_ABS, &[0x02, buttons & BUTTONS_LEGACY, x[0], x[1], y[0], y[1], wheel as u8])
    }

    /// Extended absolute mouse (Openterface firmware with `CAP_MOUSE_EXT`): `data[0]` carries
    /// horizontal pan (`hpan`, 0 when idle, positive = pan right) and `buttons` adds Back (`0x08`)
    /// and Forward (`0x10`). Payload length stays 7 bytes.
    pub fn mouse_abs_ext(buttons: u8, x: u16, y: u16, wheel: i8, hpan: i8) -> Vec<u8> {
        let (x, y) = (x.min(ABS_MAX as u16).to_le_bytes(), y.min(ABS_MAX as u16).to_le_bytes());
        frame(MOUSE_ABS, &[hpan as u8, buttons & BUTTONS_EXT, x[0], x[1], y[0], y[1], wheel as u8])
    }

    /// Legacy relative mouse (stock CH9329 / older firmware): `data[0]` is mode `0x01`, buttons,
    /// a move of -127..=127 each way, and the wheel.
    pub fn mouse_rel(buttons: u8, dx: i8, dy: i8, wheel: i8) -> Vec<u8> {
        frame(MOUSE_REL, &[0x01, buttons & BUTTONS_LEGACY, dx as u8, dy as u8, wheel as u8])
    }

    /// Extended relative mouse (Openterface firmware with `CAP_MOUSE_EXT`): `data[0]` carries
    /// horizontal pan (`hpan`, 0 when idle, positive = pan right) and `buttons` adds Back (`0x08`)
    /// and Forward (`0x10`). Payload length stays 5 bytes.
    pub fn mouse_rel_ext(buttons: u8, dx: i8, dy: i8, wheel: i8, hpan: i8) -> Vec<u8> {
        frame(MOUSE_REL, &[hpan as u8, buttons & BUTTONS_EXT, dx as u8, dy as u8, wheel as u8])
    }

    /// Moves the KVM-Go's USB drive to this computer or the server, or asks where it is
    /// (`DRIVE_QUERY`). Four reserved bytes, then the side. The answer, `0x97`, carries the
    /// side it's on: 0 this computer, 1 the server.
    pub fn drive(side: u8) -> Vec<u8> {
        frame(DRIVE, &[0, 0, 0, 0, side])
    }

    /// Picks whole frames out of the bytes the chip sends, skipping noise and bad checksums.
    #[derive(Default)]
    pub struct Parser {
        buf: Vec<u8>,
    }

    impl Parser {
        pub fn push(&mut self, bytes: &[u8]) -> Vec<(u8, Vec<u8>)> {
            self.buf.extend_from_slice(bytes);
            let mut out = Vec::new();
            loop {
                let Some(start) = self.buf.windows(2).position(|w| w == [HEAD[0], HEAD[1]]) else {
                    // Keep a trailing 0x57: it may be the start of the next frame.
                    let keep = usize::from(self.buf.last() == Some(&HEAD[0]));
                    self.buf.drain(..self.buf.len() - keep);
                    break;
                };
                self.buf.drain(..start);
                if self.buf.len() < 5 {
                    break;
                }
                let len = self.buf[4] as usize;
                if self.buf.len() < 6 + len {
                    break;
                }
                let sum = self.buf[..5 + len].iter().fold(0u8, |a, b| a.wrapping_add(*b));
                if sum == self.buf[5 + len] {
                    out.push((self.buf[3], self.buf[5..5 + len].to_vec()));
                    self.buf.drain(..6 + len);
                } else {
                    self.buf.drain(..2); // not a real frame: look for the next head
                }
            }
            out
        }
    }
}

/// What's held on the server, kept as the chip wants it: one whole report each time.
///
/// Modifier keys are held for as long as they're held here. Other keys are tapped: a press
/// goes out at once, and the key is let go `hold` later, by itself; its release here sends
/// nothing. The chip repeats its last report to the server for as long as it stands, and
/// some servers' setup screens and boot menus take every copy as another press: one arrow
/// press held for a moment raced down a boot menu. Holding a key still repeats it, through
/// this computer's own key repeat.
///
/// Taps overlap: a key pressed while another is still down joins it in the report (up to
/// six), so fast typing goes out as fast as it's typed, and nothing waits for a tap to end.
struct Keys {
    mods: u8,
    /// Tapped keys still down on the server, oldest first, with when each is let go.
    down: Vec<(u8, Instant)>,
    /// How long a tap holds its key down.
    hold: Duration,
    /// Stock WCH CH9329 chips (Mini-KVM) can drop Alt/GUI bits in the modifier byte; keep
    /// Ctrl/Shift in byte 0 and also expand active modifiers to `0xE0..=0xE7` in the 6-key slots.
    ch9329_mod_workaround: bool,
}

impl Default for Keys {
    fn default() -> Self {
        Keys { mods: 0, down: Vec::new(), hold: TAP_HOLD, ch9329_mod_workaround: false }
    }
}

impl Keys {
    fn report(&self) -> Vec<u8> {
        if self.ch9329_mod_workaround && self.mods != 0 {
            let mut slots = Vec::with_capacity(6);
            for bit in 0..8u8 {
                if self.mods & (1 << bit) != 0 && slots.len() < 6 {
                    slots.push(0xE0 + bit);
                }
            }
            let room = 6 - slots.len();
            let skip = self.down.len().saturating_sub(room);
            for k in self.down.iter().skip(skip) {
                slots.push(k.0);
            }
            // Keep LCtrl|LShift|RCtrl|RShift (0x33) in byte 0 as well.
            return ch9329::keyboard(self.mods & 0x33, &slots);
        }
        let keys: Vec<u8> = self.down.iter().map(|k| k.0).collect();
        // A report holds six keys; the most recent six win.
        let skip = keys.len().saturating_sub(6);
        ch9329::keyboard(self.mods, &keys[skip..])
    }
    /// Applies one of the app's key messages at `now`; returns the report to send now, if
    /// anything changed.
    fn apply(&mut self, usage: u8, down: bool, all_up: bool, now: Instant) -> Option<Vec<u8>> {
        let before = (self.mods, self.down.len());
        if all_up {
            self.mods = 0;
        }
        if proto::is_modifier(usage) {
            let bit = 1u8 << (usage - 0xE0);
            if down { self.mods |= bit } else { self.mods &= !bit }
        } else if down {
            match self.down.iter_mut().find(|k| k.0 == usage) {
                // Pressed again while still down (a fast repeat): it just stays down longer.
                Some(k) => k.1 = now + self.hold,
                None => self.down.push((usage, now + self.hold)),
            }
        }
        // "Everything is up" always goes out: it's also said again in case it was lost.
        if (all_up && !down) || (self.mods, self.down.len()) != before {
            Some(self.report())
        } else {
            None
        }
    }
    /// Lets go of the taps that are due by `now`; returns the report to send, if any were.
    fn expire(&mut self, now: Instant) -> Option<Vec<u8>> {
        let n = self.down.len();
        self.down.retain(|k| k.1 > now);
        (self.down.len() != n).then(|| self.report())
    }
    /// When the next tap is due to be let go.
    fn next_due(&self) -> Option<Instant> {
        self.down.iter().map(|k| k.1).min()
    }
    fn clear(&mut self) -> Vec<u8> {
        self.mods = 0;
        self.down.clear();
        ch9329::keyboard(0, &[])
    }
}

/// How long a tapped key stays down on the server. Long enough that the server surely sees it:
/// a PC's setup screen (UEFI) can be slow to read the keyboard, and a tap it never saw is a
/// lost key (12 ms was too short: arrows did nothing in a ThinkPad's setup screen). Still far
/// shorter than the quarter second or more a server waits before it repeats a held key itself.
const TAP_HOLD: Duration = Duration::from_millis(40);

/// How long `bytes` take to go down the serial line at `baud` (start and stop bits included).
fn wire_time(bytes: usize, baud: u32) -> Duration {
    Duration::from_micros(bytes as u64 * 10 * 1_000_000 / baud.max(1) as u64)
}

/// Wheel steps: the app counts 120 per notch, scrolling up negative; the chip wants notches,
/// up positive.
fn wheel(dz: i32) -> i8 {
    let n = -dz / 120;
    let n = if n == 0 && dz != 0 { -dz.signum() } else { n };
    n.clamp(-127, 127) as i8
}

/// Horizontal pan steps: the app counts 120 per notch, panning right positive; the chip's
/// extended mouse `data[0]` wants signed notches, right positive.
fn hpan(dh: i32) -> i8 {
    let n = dh / 120;
    let n = if n == 0 && dh != 0 { dh.signum() } else { n };
    n.clamp(-127, 127) as i8
}

/// Scales a position on the picture (offset..offset+size) to the chip's 0..=4095.
fn scale_in(v: i32, offset: u32, size: u32) -> u16 {
    if size <= 1 {
        return 0;
    }
    let v = (v - offset as i32).clamp(0, size as i32 - 1) as u32;
    (v * ch9329::ABS_MAX / (size - 1)) as u16
}

/// Active content rect `(x, y, w, h)` inside a capture frame for absolute mouse scaling.
fn active_bounds(size: (u32, u32), crop: proto::CropMode, detected: Option<(u32, u32, u32, u32)>) -> (u32, u32, u32, u32) {
    let (w, h) = size;
    if w == 0 || h == 0 {
        return (0, 0, w, h);
    }
    match crop {
        proto::CropMode::Off => (0, 0, w, h),
        proto::CropMode::Auto => detected.unwrap_or((0, 0, w, h)),
        proto::CropMode::FourThree => {
            let aw = (h * 4 / 3).min(w);
            ((w - aw) / 2, 0, aw, h)
        }
    }
}

/// Cap on split relative packets emitted from a single mouse flush (up to ±1016 counts).
const MAX_REL_PACKETS: usize = 8;

/// Turns one of the app's messages into the chip's frames (key and mouse messages only).
#[cfg(test)]
fn translate(msg: &[u8], keys: &mut Keys, size: (u32, u32)) -> Vec<Vec<u8>> {
    translate_at(msg, keys, (0, 0, size.0, size.1), Instant::now(), false)
}

#[cfg(test)]
fn translate_ext(msg: &[u8], keys: &mut Keys, size: (u32, u32)) -> Vec<Vec<u8>> {
    translate_at(msg, keys, (0, 0, size.0, size.1), Instant::now(), true)
}

fn translate_at(
    msg: &[u8],
    keys: &mut Keys,
    bounds: (u32, u32, u32, u32),
    now: Instant,
    mouse_ext: bool,
) -> Vec<Vec<u8>> {
    match msg {
        [b'k', usage, _meta, down, all_up] => keys.apply(*usage, *down != 0, *all_up != 0, now).into_iter().collect(),
        [b'm', abs, buttons, x0, x1, y0, y1, z0, z1] | [b'm', abs, buttons, x0, x1, y0, y1, z0, z1, _, _] => {
            let x = i16::from_be_bytes([*x0, *x1]) as i32;
            let y = i16::from_be_bytes([*y0, *y1]) as i32;
            let w = wheel(i16::from_be_bytes([*z0, *z1]) as i32);
            let h = if msg.len() >= 11 { hpan(i16::from_be_bytes([msg[9], msg[10]]) as i32) } else { 0 };
            if *abs != 0 {
                let (ax, ay) = (scale_in(x, bounds.0, bounds.2), scale_in(y, bounds.1, bounds.3));
                let frame = if mouse_ext {
                    ch9329::mouse_abs_ext(*buttons, ax, ay, w, h)
                } else {
                    ch9329::mouse_abs(*buttons, ax, ay, w)
                };
                return vec![frame];
            }
            // Big moves go as several steps of at most 127.
            let (mut dx, mut dy) = (x, y);
            let mut out = Vec::new();
            let (mut w, mut h) = (w, h);
            loop {
                let sx = dx.clamp(-127, 127);
                let sy = dy.clamp(-127, 127);
                let frame = if mouse_ext {
                    ch9329::mouse_rel_ext(*buttons, sx as i8, sy as i8, w, h)
                } else {
                    ch9329::mouse_rel(*buttons, sx as i8, sy as i8, w)
                };
                out.push(frame);
                w = 0;
                h = 0;
                dx -= sx;
                dy -= sy;
                if (dx == 0 && dy == 0) || out.len() >= MAX_REL_PACKETS {
                    break out;
                }
            }
        }
        _ => Vec::new(),
    }
}

/// Expires due key taps and translates one incoming key or mouse message without losing the
/// expiry's release report.
fn expire_and_translate(
    msg: &[u8],
    keys: &mut Keys,
    bounds: (u32, u32, u32, u32),
    now: Instant,
    mouse_ext: bool,
) -> Vec<Vec<u8>> {
    let mut frames: Vec<Vec<u8>> = keys.expire(now).into_iter().collect();
    let next = translate_at(msg, keys, bounds, now, mouse_ext);
    // Avoid sending an identical empty keyboard report twice when "all keys up" lands on the
    // same tick as the last tap expiring.
    if next.len() == 1 && frames.last() == next.first() {
        return frames;
    }
    frames.extend(next);
    frames
}

/// Merges `next` into `cur` when both are mouse messages with the same layout, mode and button
/// state and summing their deltas/scrolls does not overflow `i16`. Returns `false` if they
/// cannot merge.
fn merge_mouse_msgs(cur: &mut [u8], next: &[u8]) -> bool {
    if cur.first() != Some(&b'm')
        || cur.len() < 9
        || next.first() != Some(&b'm')
        || next.len() != cur.len()
        || next[1] != cur[1]
        || next[2] != cur[2]
    {
        return false;
    }
    let z0 = i16::from_be_bytes([cur[7], cur[8]]) as i32;
    let z1 = i16::from_be_bytes([next[7], next[8]]) as i32;
    let Ok(z) = i16::try_from(z0 + z1) else {
        return false;
    };
    let h = if cur.len() >= 11 {
        let h0 = i16::from_be_bytes([cur[9], cur[10]]) as i32;
        let h1 = i16::from_be_bytes([next[9], next[10]]) as i32;
        let Ok(h) = i16::try_from(h0 + h1) else {
            return false;
        };
        Some(h)
    } else {
        None
    };
    if cur[1] != 0 {
        // Absolute: latest position wins; scroll steps accumulate.
        cur[3..7].copy_from_slice(&next[3..7]);
        cur[7..9].copy_from_slice(&z.to_be_bytes());
        if let Some(h) = h {
            cur[9..11].copy_from_slice(&h.to_be_bytes());
        }
        true
    } else {
        // Relative: accumulate dx, dy and scrolls without overflowing i16.
        let x0 = i16::from_be_bytes([cur[3], cur[4]]) as i32;
        let y0 = i16::from_be_bytes([cur[5], cur[6]]) as i32;
        let x1 = i16::from_be_bytes([next[3], next[4]]) as i32;
        let y1 = i16::from_be_bytes([next[5], next[6]]) as i32;
        let (Ok(x), Ok(y)) = (i16::try_from(x0 + x1), i16::try_from(y0 + y1)) else {
            return false;
        };
        cur[3..5].copy_from_slice(&x.to_be_bytes());
        cur[5..7].copy_from_slice(&y.to_be_bytes());
        cur[7..9].copy_from_slice(&z.to_be_bytes());
        if let Some(h) = h {
            cur[9..11].copy_from_slice(&h.to_be_bytes());
        }
        true
    }
}

/// True when `msg` is a pure pointer move (same effective button state as last sent, no wheel
/// or horizontal pan scroll).
fn is_pure_mouse_move(msg: &[u8], last_buttons: u8, mouse_ext: bool) -> bool {
    if msg.first() != Some(&b'm') || msg.len() < 9 {
        return false;
    }
    let mask = if mouse_ext { ch9329::BUTTONS_EXT } else { ch9329::BUTTONS_LEGACY };
    let no_vscroll = msg[7] == 0 && msg[8] == 0;
    let no_hpan = !mouse_ext || msg.len() < 11 || (msg[9] == 0 && msg[10] == 0);
    (msg[2] & mask) == (last_buttons & mask) && no_vscroll && no_hpan
}

/// Combines back-to-back mouse moves already waiting in `rx` that share the same mode and
/// button state, keeping the newest absolute position or summing relative deltas and wheel
/// steps. Stops at the first non-mouse or button-changing message and returns it as `stashed`
/// so ordering relative to clicks, keys and commands is never altered.
fn coalesce_mouse(mut cur: Vec<u8>, rx: &Receiver<Vec<u8>>) -> (Vec<u8>, Option<Vec<u8>>) {
    if cur.first() != Some(&b'm') || cur.len() < 9 {
        return (cur, None);
    }
    loop {
        let Ok(next) = rx.try_recv() else {
            return (cur, None);
        };
        if !merge_mouse_msgs(&mut cur, &next) {
            return (cur, Some(next));
        }
    }
}

/// What the keyboard-and-mouse chip last said about itself.
#[derive(Default, Clone)]
struct ChipInfo {
    answered: bool,
    version: u8,
    /// Plugged into the server (its USB side is up).
    server_connected: bool,
    leds: u8,
    /// Firmware version reported in `GET_INFO` `data[3]` (0 on stock CH9329).
    fw_version: u8,
    /// Capability bitmap reported in `GET_INFO` `data[4]` (bit 0 = `CAP_MOUSE_EXT`).
    capabilities: u8,
}

impl ChipInfo {
    fn mouse_ext(&self) -> bool {
        self.capabilities & ch9329::CAP_MOUSE_EXT != 0
    }
}

/// Finds the chip's serial port (on a Mac, its "callout" device, /dev/cu.*).
fn find_port(id: (u16, u16)) -> Option<String> {
    let ports = serialport::available_ports().ok()?;
    let mut names: Vec<String> = ports
        .into_iter()
        .filter(|p| matches!(&p.port_type, serialport::SerialPortType::UsbPort(u) if (u.vid, u.pid) == id))
        .map(|p| p.port_name)
        .collect();
    names.sort_by_key(|n| !n.starts_with("/dev/cu."));
    names.into_iter().next()
}

#[cfg(not(windows))]
struct Port(Box<dyn serialport::SerialPort>);

#[cfg(not(windows))]
impl Port {
    fn open(name: &str, baud: u32, timeout: Duration) -> std::io::Result<Self> {
        serialport::new(name, baud)
            .timeout(timeout)
            .open()
            .map(Port)
            .map_err(std::io::Error::from)
    }
    fn set_dtr(&mut self) {
        let _ = self.0.write_data_terminal_ready(true);
    }
    fn pulse_rts(&mut self) {
        let _ = self.0.write_request_to_send(false);
        thread::sleep(Duration::from_millis(25));
        let _ = self.0.write_request_to_send(true);
    }
    fn clear(&mut self) {
        let _ = self.0.clear(serialport::ClearBuffer::All);
    }
    fn try_clone(&self) -> std::io::Result<Self> {
        self.0.try_clone().map(Port).map_err(std::io::Error::from)
    }
}

#[cfg(not(windows))]
impl Read for Port {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.0.read(buf)
    }
}

#[cfg(not(windows))]
impl Write for Port {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.write(buf)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.0.flush()
    }
}

/// Windows full-duplex serial port opened with `FILE_FLAG_OVERLAPPED`.
///
/// `serialport::COMPort` opens COM ports synchronously and `try_clone()` duplicates that same
/// synchronous kernel file object, which serializes `ReadFile` and `WriteFile` in the Windows
/// I/O manager: a reader waiting on its 100 ms read timeout stalls every keyboard and mouse
/// write behind it. Opening with `FILE_FLAG_OVERLAPPED` and separate per-direction events lets
/// reads and writes run concurrently without blocking each other.
#[cfg(windows)]
mod winport {
    use std::io::{self, Read, Write};
    use std::sync::Arc;
    use std::time::Duration;
    use windows_sys::Win32::Devices::Communication::{
        EscapeCommFunction, GetCommState, PurgeComm, SetCommState, SetCommTimeouts, CLRRTS, COMMTIMEOUTS, DCB,
        NOPARITY, ONESTOPBIT, PURGE_RXCLEAR, PURGE_TXCLEAR, SETDTR, SETRTS,
    };
    use windows_sys::Win32::Foundation::{
        CloseHandle, GetLastError, ERROR_IO_PENDING, FALSE, GENERIC_READ, GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE,
        TRUE, WAIT_OBJECT_0,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FlushFileBuffers, ReadFile, WriteFile, FILE_FLAG_OVERLAPPED, OPEN_EXISTING,
    };
    use windows_sys::Win32::System::Threading::{CreateEventW, ResetEvent, WaitForSingleObject};
    use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};

    struct RawHandle(HANDLE);
    unsafe impl Send for RawHandle {}
    unsafe impl Sync for RawHandle {}
    impl Drop for RawHandle {
        fn drop(&mut self) {
            unsafe {
                CancelIoEx(self.0, std::ptr::null());
                CloseHandle(self.0);
            }
        }
    }

    struct Event(HANDLE);
    unsafe impl Send for Event {}
    impl Event {
        fn new() -> io::Result<Self> {
            let h = unsafe { CreateEventW(std::ptr::null(), TRUE, FALSE, std::ptr::null()) };
            if h.is_null() {
                Err(io::Error::last_os_error())
            } else {
                Ok(Event(h))
            }
        }
    }
    impl Drop for Event {
        fn drop(&mut self) {
            unsafe { CloseHandle(self.0) };
        }
    }

    pub struct Port {
        h: Arc<RawHandle>,
        read_ev: Event,
        write_ev: Event,
        timeout_ms: u32,
    }

    impl Port {
        pub fn open(name: &str, baud: u32, timeout: Duration) -> io::Result<Self> {
            let full = if name.starts_with(r"\\.\") { name.to_string() } else { format!(r"\\.\{name}") };
            let wide: Vec<u16> = full.encode_utf16().chain(std::iter::once(0)).collect();
            let raw = unsafe {
                CreateFileW(
                    wide.as_ptr(),
                    GENERIC_READ | GENERIC_WRITE,
                    0,
                    std::ptr::null(),
                    OPEN_EXISTING,
                    FILE_FLAG_OVERLAPPED,
                    std::ptr::null_mut(),
                )
            };
            if raw == INVALID_HANDLE_VALUE {
                return Err(io::Error::last_os_error());
            }
            let h = Arc::new(RawHandle(raw));
            let timeout_ms = timeout.as_millis().clamp(1, u32::MAX as u128 - 1) as u32;
            unsafe {
                let mut dcb: DCB = std::mem::zeroed();
                dcb.DCBlength = std::mem::size_of::<DCB>() as u32;
                if GetCommState(h.0, &mut dcb) == FALSE {
                    return Err(io::Error::last_os_error());
                }
                dcb.BaudRate = baud;
                dcb.ByteSize = 8;
                dcb.Parity = NOPARITY;
                dcb.StopBits = ONESTOPBIT;
                // fBinary = 1, fDtrControl = ENABLE (bit 4); parity, flow control and abort-on-error off.
                dcb._bitfield = 1 | (1 << 4);
                if SetCommState(h.0, &dcb) == FALSE {
                    return Err(io::Error::last_os_error());
                }
                // Return immediately once any byte arrives; otherwise complete after timeout_ms.
                let timeouts = COMMTIMEOUTS {
                    ReadIntervalTimeout: u32::MAX,
                    ReadTotalTimeoutMultiplier: u32::MAX,
                    ReadTotalTimeoutConstant: timeout_ms,
                    WriteTotalTimeoutMultiplier: 0,
                    WriteTotalTimeoutConstant: 1000,
                };
                if SetCommTimeouts(h.0, &timeouts) == FALSE {
                    return Err(io::Error::last_os_error());
                }
            }
            Ok(Port { h, read_ev: Event::new()?, write_ev: Event::new()?, timeout_ms })
        }

        pub fn set_dtr(&mut self) {
            unsafe { EscapeCommFunction(self.h.0, SETDTR) };
        }

        pub fn pulse_rts(&mut self) {
            unsafe { EscapeCommFunction(self.h.0, CLRRTS) };
            std::thread::sleep(Duration::from_millis(25));
            unsafe { EscapeCommFunction(self.h.0, SETRTS) };
        }

        pub fn clear(&mut self) {
            unsafe { PurgeComm(self.h.0, PURGE_RXCLEAR | PURGE_TXCLEAR) };
        }

        pub fn try_clone(&self) -> io::Result<Self> {
            Ok(Port {
                h: self.h.clone(),
                read_ev: Event::new()?,
                write_ev: Event::new()?,
                timeout_ms: self.timeout_ms,
            })
        }
    }

    impl Read for Port {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            if buf.is_empty() {
                return Ok(0);
            }
            let len = buf.len().min(u32::MAX as usize) as u32;
            unsafe {
                ResetEvent(self.read_ev.0);
                let mut ov: OVERLAPPED = std::mem::zeroed();
                ov.hEvent = self.read_ev.0;
                let ok = ReadFile(self.h.0, buf.as_mut_ptr(), len, std::ptr::null_mut(), &mut ov);
                if ok == FALSE {
                    let err = GetLastError();
                    if err != ERROR_IO_PENDING {
                        return Err(io::Error::from_raw_os_error(err as i32));
                    }
                    if WaitForSingleObject(self.read_ev.0, self.timeout_ms.saturating_add(250)) != WAIT_OBJECT_0 {
                        CancelIoEx(self.h.0, &ov);
                        let mut ignored = 0u32;
                        let _ = GetOverlappedResult(self.h.0, &ov, &mut ignored, TRUE);
                        return Err(io::Error::new(io::ErrorKind::TimedOut, "serial read timed out"));
                    }
                }
                let mut n = 0u32;
                if GetOverlappedResult(self.h.0, &ov, &mut n, TRUE) == FALSE {
                    return Err(io::Error::last_os_error());
                }
                if n == 0 {
                    return Err(io::Error::new(io::ErrorKind::TimedOut, "serial read timed out"));
                }
                Ok(n as usize)
            }
        }
    }

    impl Write for Port {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            if buf.is_empty() {
                return Ok(0);
            }
            let len = buf.len().min(u32::MAX as usize) as u32;
            unsafe {
                ResetEvent(self.write_ev.0);
                let mut ov: OVERLAPPED = std::mem::zeroed();
                ov.hEvent = self.write_ev.0;
                let ok = WriteFile(self.h.0, buf.as_ptr(), len, std::ptr::null_mut(), &mut ov);
                if ok == FALSE {
                    let err = GetLastError();
                    if err != ERROR_IO_PENDING {
                        return Err(io::Error::from_raw_os_error(err as i32));
                    }
                    if WaitForSingleObject(self.write_ev.0, 1500) != WAIT_OBJECT_0 {
                        CancelIoEx(self.h.0, &ov);
                        let mut ignored = 0u32;
                        let _ = GetOverlappedResult(self.h.0, &ov, &mut ignored, TRUE);
                        return Err(io::Error::new(io::ErrorKind::TimedOut, "serial write timed out"));
                    }
                }
                let mut n = 0u32;
                if GetOverlappedResult(self.h.0, &ov, &mut n, TRUE) == FALSE {
                    return Err(io::Error::last_os_error());
                }
                if n == 0 {
                    return Err(io::Error::new(io::ErrorKind::TimedOut, "serial write timed out"));
                }
                Ok(n as usize)
            }
        }

        fn flush(&mut self) -> io::Result<()> {
            if unsafe { FlushFileBuffers(self.h.0) } == FALSE {
                Err(io::Error::last_os_error())
            } else {
                Ok(())
            }
        }
    }
}

#[cfg(windows)]
use winport::Port;

/// Opens the chip's port and checks it answers, at its normal speed or else its factory one.
/// A chip still at its factory 9600 baud is moved to 115200 (it keeps that), so each key
/// takes about 1 ms on the line instead of 15. Returns the port, what the chip said, its
/// speed, and whether it was just moved.
fn open_port(name: &str) -> Result<(Port, ChipInfo, u32, bool), String> {
    let mut last = String::new();
    for baud in [BAUD, BAUD_FACTORY] {
        match probe(name, baud) {
            Ok(Some((mut port, info))) => {
                if baud == BAUD_FACTORY && speed_up(&mut port) {
                    // The chip is restarting at its new speed (its port may go and come back).
                    drop(port);
                    for b in [BAUD, BAUD_FACTORY] {
                        if let Some((p, info)) = probe_for(name, b, Duration::from_secs(3)) {
                            return Ok((p, info, b, b == BAUD));
                        }
                    }
                    return Err("it stopped answering after being moved to 115200 baud".into());
                }
                return Ok((port, info, baud, false));
            }
            Ok(None) => last = "it didn't answer".into(),
            Err(e) => last = e,
        }
    }
    // Keep it at the normal speed anyway: the server may only be powering it up.
    Port::open(name, BAUD, Duration::from_millis(100))
        .map(|mut p| {
            p.set_dtr();
            (p, ChipInfo::default(), BAUD, false)
        })
        .map_err(|e| format!("{e} ({last})"))
}

/// Opens the port at `baud` and asks the chip who it is. `Ok(None)`: it opened, but the chip
/// didn't answer.
fn probe(name: &str, baud: u32) -> Result<Option<(Port, ChipInfo)>, String> {
    let mut port = Port::open(name, baud, Duration::from_millis(100)).map_err(|e| e.to_string())?;
    port.set_dtr();
    port.clear();
    Ok(ask(&mut port, ch9329::GET_INFO, &[], Duration::from_millis(400)).map(|d| {
        let mut info = ChipInfo::default();
        read_info(&mut info, &d);
        (port, info)
    }))
}

/// `probe`, tried again and again for up to `limit` (a chip that was just reset takes a moment).
fn probe_for(name: &str, baud: u32, limit: Duration) -> Option<(Port, ChipInfo)> {
    let until = Instant::now() + limit;
    loop {
        thread::sleep(Duration::from_millis(300));
        if let Ok(Some(found)) = probe(name, baud) {
            return Some(found);
        }
        if Instant::now() >= until {
            return None;
        }
    }
}

/// Sends a command and waits up to `limit` for its answer; `None` if none came or the chip
/// said it failed.
fn ask(port: &mut Port, cmd: u8, data: &[u8], limit: Duration) -> Option<Vec<u8>> {
    port.write_all(&ch9329::frame(cmd, data)).ok()?;
    let mut parser = ch9329::Parser::default();
    let until = Instant::now() + limit;
    let mut buf = [0u8; 128];
    while Instant::now() < until {
        let n = port.read(&mut buf).unwrap_or(0);
        for (c, d) in parser.push(&buf[..n]) {
            if c == cmd | 0x80 {
                return Some(d);
            }
            if c == cmd | 0xC0 {
                return None;
            }
        }
    }
    None
}

/// Asks a chip at 9600 baud to use 115200 from now on, and restarts it. True if it took the
/// new setting and was told to restart; false leaves it as it was, at 9600.
fn speed_up(port: &mut Port) -> bool {
    let Some(config) = ask(port, ch9329::GET_CONFIG, &[], Duration::from_millis(500)) else { return false };
    let Some(faster) = with_baud(&config, BAUD) else { return false };
    let ok = ask(port, ch9329::SET_CONFIG, &faster, Duration::from_millis(500)).is_some_and(|d| d.first() == Some(&0));
    if ok {
        let _ = port.write_all(&ch9329::frame(ch9329::RESET, &[]));
        let _ = port.flush();
    }
    ok
}

/// The chip's settings with its serial speed changed; `None` if they don't look like settings.
fn with_baud(config: &[u8], baud: u32) -> Option<Vec<u8>> {
    if config.len() != 50 {
        return None;
    }
    let mut c = config.to_vec();
    c[3..7].copy_from_slice(&baud.to_be_bytes());
    Some(c)
}

/// Info reply (`GET_INFO` `0x01` or unsolicited `0x81` push): chip/board version, whether the
/// server side is connected, keyboard lights (bit 0 Num Lock, bit 1 Caps Lock, bit 2 Scroll Lock),
/// firmware version (`data[3]`), and capability bitmap (`data[4]`, bit 0 = `CAP_MOUSE_EXT`).
fn read_info(info: &mut ChipInfo, d: &[u8]) {
    if d.len() >= 3 {
        info.answered = true;
        info.version = d[0];
        info.server_connected = d[1] != 0;
        info.leds = d[2] & 7;
        info.fw_version = d.get(3).copied().unwrap_or(0);
        info.capabilities = d.get(4).copied().unwrap_or(0);
    }
}

/// Spawns the serial reader thread for `r`; returns a per-reader stop flag so silent serial
/// reconnects can retire the old reader without tearing down video.
#[allow(clippy::too_many_arguments)]
fn spawn_reader(
    mut r: Port,
    alive: Arc<std::sync::atomic::AtomicBool>,
    chip: Arc<Mutex<ChipInfo>>,
    wake: Waker,
    etx: std::sync::mpsc::Sender<DevEvent>,
    key_acks: Arc<AckSignal>,
    mouse_acks: Arc<AckSignal>,
    reader_failed: Arc<std::sync::atomic::AtomicBool>,
) -> Arc<std::sync::atomic::AtomicBool> {
    let reader_alive = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let ra = reader_alive.clone();
    thread::spawn(move || {
        let mut parser = ch9329::Parser::default();
        let mut buf = [0u8; 256];
        while alive.load(Ordering::SeqCst) && ra.load(Ordering::SeqCst) {
            match r.read(&mut buf) {
                Ok(n) => {
                    for (cmd, data) in parser.push(&buf[..n]) {
                        if cmd == ch9329::KEYBOARD | 0x80 && data.first() == Some(&0) {
                            key_acks.notify();
                        } else if (cmd == ch9329::MOUSE_ABS | 0x80 || cmd == ch9329::MOUSE_REL | 0x80)
                            && data.first() == Some(&0)
                        {
                            mouse_acks.notify();
                        } else if cmd == ch9329::GET_INFO | 0x80 {
                            // Handles both solicited GET_INFO replies and unsolicited 0x81
                            // connection-status pushes from newer KVM-Go firmware.
                            let mut c = chip.lock().unwrap();
                            let before = (c.leds, c.server_connected, c.capabilities);
                            read_info(&mut c, &data);
                            if (c.leds, c.server_connected, c.capabilities) != before {
                                wake();
                            }
                        } else if cmd == ch9329::DRIVE | 0x80 {
                            if let Some(&side) = data.first() {
                                if side <= 1 {
                                    let _ = etx.send(DevEvent::Drive(side == ch9329::DRIVE_TO_SERVER));
                                    wake();
                                }
                            }
                        }
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {}
                Err(_) => {
                    if ra.load(Ordering::SeqCst) {
                        reader_failed.store(true, Ordering::SeqCst);
                    }
                    break;
                }
            }
        }
    });
    reader_alive
}

/// Opens an Openterface: the picture through the system's camera support, the keyboard and
/// mouse through the chip's serial port. Returns a `Dongle` the console drives as usual.
pub fn open(
    found: &Found,
    pref: capture::CapturePref,
    initial_crop: proto::CropMode,
    decoder: Arc<Mutex<TileDecoder>>,
    wake: Waker,
) -> Result<Dongle, String> {
    let (dongle, rx, etx, alive) = Dongle::other(Kind::Openterface, found.model);
    let video = Arc::new(VideoState::default());
    decoder.lock().unwrap().reset_partial();

    // Keyboard and mouse chip.
    let chip = Arc::new(Mutex::new(ChipInfo::default()));
    let mut port = None;
    let mut port_baud = BAUD;
    let mut port_name = found.hid.and_then(find_port);
    let chip_note = match &port_name {
        Some(name) => match open_port(name) {
            Ok((p, info, baud, moved)) => {
                let quiet = if info.answered { "" } else { " (not answering yet)" };
                let moved = if moved { ", moved up from its factory 9600" } else { "" };
                let ext = if info.mouse_ext() { ", extended mouse" } else { "" };
                let fw = if info.fw_version > 0 { format!(", fw v{}", info.fw_version) } else { String::new() };
                *chip.lock().unwrap() = info;
                port = Some(p);
                port_baud = baud;
                format!("keyboard and mouse on {name} at {baud} baud{moved}{fw}{ext}{quiet}")
            }
            Err(e) => format!("couldn't open the keyboard and mouse port {name}: {e}"),
        },
        None => "its keyboard and mouse chip isn't showing as a serial port".into(),
    };
    let _ = etx.send(DevEvent::Log(format!("Openterface {} found: {chip_note}.", found.model)));

    let gone = {
        let wake = wake.clone();
        let alive = alive.clone();
        let etx = etx.clone();
        Arc::new(move |why: String| {
            if alive.swap(false, Ordering::SeqCst) {
                let _ = etx.send(DevEvent::Gone(why));
                wake();
            }
        })
    };

    // The picture. It runs on its own thread (the camera can take a moment to start, and a
    // Mac may first ask the user for permission); problems come back as events.
    capture::start(found.video, pref, decoder, video.clone(), dongle.paused.clone(), alive.clone(), etx.clone(), wake.clone());

    // Keyboard and mouse reports the chip has taken (it answers each one); tracked so dropped
    // keyboard reports and mouse clicks can be retried and mouse motion paces itself to the
    // chip's drain rate instead of overrunning it.
    let key_acks = Arc::new(AckSignal::default());
    let mouse_acks = Arc::new(AckSignal::default());
    let reader_failed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let mut reader_alive = port.as_ref().and_then(|p| p.try_clone().ok()).map(|r| {
        spawn_reader(r, alive.clone(), chip.clone(), wake.clone(), etx.clone(), key_acks.clone(), mouse_acks.clone(), reader_failed.clone())
    });

    // The app's messages, turned into the chip's.
    let has_drive = found.hid == Some(KVM_GO_HID);
    let hid_id = found.hid;
    let stock_ch9329 = found.hid.is_some() && found.hid != Some(KVM_GO_HID);
    {
        let alive = alive.clone();
        let model = found.model;
        let misc = Arc::new(Mutex::new([0u8; 9]));
        thread::spawn(move || {
            let mut port = port;
            // A tap counts from when the chip has the whole report.
            let mut keys = Keys {
                hold: TAP_HOLD + wire_time(14, port_baud),
                ch9329_mod_workaround: stock_ch9329,
                ..Default::default()
            };
            let mut state = WriterState::default();
            let mut crop = initial_crop;
            let mut prev_mouse_ext = chip.lock().unwrap().mouse_ext();
            let mut last_info = Instant::now() - Duration::from_secs(10);
            let mut last_drive = Instant::now() - Duration::from_secs(10);
            let mut pending_move: Option<Vec<u8>> = None;
            let mut stashed: VecDeque<Vec<u8>> = VecDeque::new();
            let mut move_gap = mouse_move_gap(port_baud);

            let recover_serial = |port: &mut Option<Port>,
                                      reader_alive: &mut Option<Arc<std::sync::atomic::AtomicBool>>,
                                      port_name: &mut Option<String>,
                                      port_baud: &mut u32,
                                      move_gap: &mut Duration,
                                      keys: &mut Keys,
                                      state: &mut WriterState|
             -> bool {
                if let Some(ra) = reader_alive.take() {
                    ra.store(false, Ordering::SeqCst);
                }
                if let Some(p) = port.as_mut() {
                    p.pulse_rts();
                }
                *port = None;
                reader_failed.store(false, Ordering::SeqCst);
                for _attempt in 0..3 {
                    if !alive.load(Ordering::SeqCst) {
                        return false;
                    }
                    thread::sleep(Duration::from_millis(150));
                    let candidate = hid_id.and_then(find_port).or_else(|| port_name.clone());
                    let Some(name) = candidate else { continue };
                    if let Ok((p, info, baud, _)) = open_port(&name) {
                        *chip.lock().unwrap() = info;
                        *port_name = Some(name.clone());
                        *port_baud = baud;
                        *move_gap = mouse_move_gap(baud);
                        keys.hold = TAP_HOLD + wire_time(14, baud);
                        state.key_unanswered = 0;
                        state.mouse_unanswered = 0;
                        *reader_alive = p.try_clone().ok().map(|r| {
                            spawn_reader(
                                r,
                                alive.clone(),
                                chip.clone(),
                                wake.clone(),
                                etx.clone(),
                                key_acks.clone(),
                                mouse_acks.clone(),
                                reader_failed.clone(),
                            )
                        });
                        *port = Some(p);
                        let _ = etx.send(DevEvent::Log(format!("Reconnected Openterface serial port on {name} at {baud} baud.")));
                        wake();
                        return true;
                    }
                }
                false
            };

            while alive.load(Ordering::SeqCst) {
                if reader_failed.swap(false, Ordering::SeqCst) && port.is_some()
                    && !recover_serial(&mut port, &mut reader_alive, &mut port_name, &mut port_baud, &mut move_gap, &mut keys, &mut state)
                {
                    gone("The Openterface's keyboard and mouse port closed.".into());
                    return;
                }
                let next_move_due = pending_move
                    .as_ref()
                    .and_then(|_| state.last_mouse_at.map(|t| t + move_gap));
                let mut msg = match stashed.pop_front() {
                    Some(m) => m,
                    None => {
                        let now = Instant::now();
                        if next_move_due.is_some_and(|t| t <= now) {
                            pending_move.take().unwrap()
                        } else {
                            // Wait for the next message, a tap expiry, or a paced mouse move.
                            let idle = Duration::from_millis(250);
                            let mut wait = keys.next_due().map_or(idle, |t| t.saturating_duration_since(now).min(idle));
                            if let Some(t) = next_move_due {
                                wait = wait.min(t.saturating_duration_since(now));
                            }
                            match rx.recv_timeout(wait) {
                                Ok(m) => m,
                                Err(RecvTimeoutError::Timeout) => {
                                    if next_move_due.is_some_and(|t| t <= Instant::now()) {
                                        pending_move.take().unwrap_or_default()
                                    } else {
                                        Vec::new()
                                    }
                                }
                                Err(RecvTimeoutError::Disconnected) => break,
                            }
                        }
                    }
                };
                let (answered, mouse_ext) = {
                    let c = chip.lock().unwrap();
                    (c.answered, c.mouse_ext())
                };
                if is_pure_mouse_move(&msg, state.last_mouse_buttons, mouse_ext) {
                    let (merged, next) = coalesce_mouse(msg, &rx);
                    if let Some(n) = next {
                        stashed.push_back(n);
                    }
                    let combined = match pending_move.take() {
                        Some(mut prev) => {
                            if merge_mouse_msgs(&mut prev, &merged) {
                                prev
                            } else {
                                stashed.push_front(merged);
                                prev
                            }
                        }
                        None => merged,
                    };
                    let still_cooling = state.last_mouse_at.is_some_and(|t| t.elapsed() < move_gap);
                    if still_cooling && stashed.is_empty() {
                        pending_move = Some(combined);
                        if keys.next_due().is_none_or(|t| t > Instant::now()) {
                            continue;
                        }
                        // A key tap is already due: expire it now while holding the move.
                        msg = Vec::new();
                    } else {
                        msg = combined;
                    }
                } else if !msg.is_empty() {
                    // Flush any deferred mouse move before a click, scroll, key, or command so
                    // pointer position always precedes clicks and input order stays exact.
                    if let Some(prev) = pending_move.take() {
                        stashed.push_front(msg);
                        msg = prev;
                    } else {
                        let (merged, next) = coalesce_mouse(msg, &rx);
                        if let Some(n) = next {
                            stashed.push_back(n);
                        }
                        msg = merged;
                    }
                }
                let now = Instant::now();
                let mut frames = Vec::new();
                // If extended mouse capability drops while Back/Forward were held, release them
                // using the extended layout before switching to legacy framing.
                if prev_mouse_ext && !mouse_ext && (state.last_mouse_buttons & !ch9329::BUTTONS_LEGACY) != 0 {
                    let kept = state.last_mouse_buttons & ch9329::BUTTONS_LEGACY;
                    frames.push(ch9329::mouse_rel_ext(kept, 0, 0, 0, 0));
                }
                prev_mouse_ext = mouse_ext;
                let bounds = active_bounds(video.size(), crop, video.active_rect());
                match msg.first().copied() {
                    Some(b'k') | Some(b'm') => frames.extend(expire_and_translate(&msg, &mut keys, bounds, now, mouse_ext)),
                    _ => frames.extend(keys.expire(now)),
                }
                match msg.first().copied() {
                    Some(b'k') | Some(b'm') => {}
                    // Re-attach the keyboard and mouse: let go of everything.
                    Some(b'h') => {
                        frames.push(keys.clear());
                        frames.push(if mouse_ext {
                            ch9329::mouse_rel_ext(0, 0, 0, 0, 0)
                        } else {
                            ch9329::mouse_rel(0, 0, 0, 0)
                        });
                    }
                    Some(b's') => {
                        // Ask the chip again now and then; its reply updates the next status.
                        if last_info.elapsed() >= Duration::from_millis(900) {
                            last_info = Instant::now();
                            frames.push(ch9329::frame(ch9329::GET_INFO, &[]));
                        }
                        // Where the USB drive is (it can also be switched by other apps). Only
                        // the KVM-Go's own chip has a drive; a Mini-KVM's CH9329 doesn't.
                        if has_drive && last_drive.elapsed() >= Duration::from_secs(2) {
                            last_drive = Instant::now();
                            frames.push(ch9329::drive(ch9329::DRIVE_QUERY));
                        }
                        let s = status(&video, &chip.lock().unwrap(), *misc.lock().unwrap(), port.is_some());
                        let _ = etx.send(DevEvent::Reply(b'S', s.to_bytes()));
                        wake();
                    }
                    Some(proto::DRIVE_MSG) if has_drive && msg.len() >= 2 => {
                        let side = if msg[1] != 0 { ch9329::DRIVE_TO_SERVER } else { ch9329::DRIVE_TO_HOST };
                        frames.push(ch9329::drive(side));
                        frames.push(ch9329::drive(ch9329::DRIVE_QUERY));
                    }
                    Some(proto::CROP_MSG) if msg.len() >= 2 => {
                        crop = proto::CropMode::from_byte(msg[1]);
                    }
                    Some(b'v') => {
                        let _ = etx.send(DevEvent::Versions(details(model, &video, &chip.lock().unwrap(), crop)));
                        wake();
                    }
                    // Settings the dongle keeps; only the mouse mode matters here.
                    Some(b'y') if msg.len() >= 3 && (msg[1] as usize) < 9 => misc.lock().unwrap()[msg[1] as usize] = msg[2],
                    Some(b'z') if msg.len() >= 2 && (msg[1] as usize) < 9 => misc.lock().unwrap()[msg[1] as usize] = 0,
                    // Start the picture / send a whole frame: it always comes whole.
                    Some(b'g') | Some(b'i') => video.whole_frame_wanted.store(true, Ordering::SeqCst),
                    _ => {} // the dongle's FPGA, firmware, phase and so on: nothing to do here
                }
                if let Some(p) = &mut port {
                    if let Err(e) = write_frames(p, frames, &key_acks, &mouse_acks, answered, mouse_ext, &mut state, port_baud) {
                        if !recover_serial(&mut port, &mut reader_alive, &mut port_name, &mut port_baud, &mut move_gap, &mut keys, &mut state) {
                            gone(format!("The Openterface's keyboard and mouse port closed ({e})."));
                            return;
                        }
                    }
                }
            }
            if let Some(ra) = reader_alive.take() {
                ra.store(false, Ordering::SeqCst);
            }
            if let Some(p) = &mut port {
                let _ = p.write_all(&keys.clear());
            }
        });
    }
    Ok(dongle)
}

/// Counts chip replies of one kind and wakes a waiting writer immediately (avoiding
/// Windows' 15.6 ms default sleep timer resolution).
#[derive(Default)]
struct AckSignal {
    count: Mutex<u32>,
    cvar: Condvar,
}

impl AckSignal {
    fn count(&self) -> u32 {
        *self.count.lock().unwrap()
    }
    fn notify(&self) {
        let mut c = self.count.lock().unwrap();
        *c = c.wrapping_add(1);
        self.cvar.notify_all();
    }
    fn wait_since(&self, before: u32, limit: Duration) -> bool {
        let deadline = Instant::now() + limit;
        let mut c = self.count.lock().unwrap();
        while *c == before {
            let Some(rem) = deadline.checked_duration_since(Instant::now()) else {
                return false;
            };
            let (guard, res) = self.cvar.wait_timeout(c, rem).unwrap();
            c = guard;
            if res.timed_out() && *c == before {
                return false;
            }
        }
        true
    }
}

/// Per-connection writer pacing and ACK health tracking.
#[derive(Default)]
struct WriterState {
    key_unanswered: u32,
    mouse_unanswered: u32,
    last_mouse_buttons: u8,
    last_mouse_at: Option<Instant>,
}

/// Sends of one keyboard report or mouse click before giving up on the chip's answer.
const KEY_TRIES: usize = 3;

/// Minimum spacing between any two consecutive mouse frames (one standard 8 ms USB Full-Speed
/// HID polling interval), so back-to-back move/click or split relative moves don't collide in
/// the chip's HID IN buffer.
const MIN_MOUSE_FRAME_GAP: Duration = Duration::from_millis(8);

/// Minimum interval between pure pointer moves (~60 Hz at 115200 baud, ~30 Hz at 9600) so the
/// CH32V208 / CH9329 chip is never overrun.
fn mouse_move_gap(baud: u32) -> Duration {
    if baud >= BAUD { Duration::from_millis(16) } else { Duration::from_millis(33) }
}

/// Wheel byte inside a CH9329 absolute (`0x04`) or relative (`0x05`) mouse frame.
fn frame_wheel(f: &[u8]) -> u8 {
    match f.get(3).copied() {
        Some(ch9329::MOUSE_ABS) => f.get(11).copied().unwrap_or(0),
        Some(ch9329::MOUSE_REL) => f.get(9).copied().unwrap_or(0),
        _ => 0,
    }
}

/// Writes the chip's frames in order. Keyboard reports and mouse button/scroll changes wait for
/// the chip's ACK and retry up to `KEY_TRIES` times if missed; pure mouse moves wait once for
/// an ACK (flow-controlling to the chip without retrying stale positions). A chip that stops
/// answering (8 reports in a row) is no longer waited on.
#[allow(clippy::too_many_arguments)]
fn write_frames<W: Write + ?Sized>(
    p: &mut W,
    frames: Vec<Vec<u8>>,
    key_acks: &AckSignal,
    mouse_acks: &AckSignal,
    answered: bool,
    mouse_ext: bool,
    state: &mut WriterState,
    baud: u32,
) -> std::io::Result<()> {
    for f in frames {
        let cmd = f.get(3).copied();
        if cmd == Some(ch9329::KEYBOARD) {
            let wait = answered && state.key_unanswered < 8;
            let tries = if wait { KEY_TRIES } else { 1 };
            for t in 0..tries {
                let before = key_acks.count();
                p.write_all(&f)?;
                if !wait {
                    break;
                }
                if key_acks.wait_since(before, ack_time(baud)) {
                    state.key_unanswered = 0;
                    break;
                }
                if t + 1 == tries {
                    state.key_unanswered += 1;
                }
            }
        } else if matches!(cmd, Some(ch9329::MOUSE_ABS | ch9329::MOUSE_REL)) {
            let buttons = f.get(6).copied().unwrap_or(0);
            let wheel = frame_wheel(&f);
            let hpan = if mouse_ext { f.get(5).copied().unwrap_or(0) } else { 0 };
            let important = buttons != state.last_mouse_buttons || wheel != 0 || hpan != 0;
            if let Some(last) = state.last_mouse_at {
                if let Some(gap) = MIN_MOUSE_FRAME_GAP.checked_sub(last.elapsed()) {
                    thread::sleep(gap);
                }
            }
            let wait = answered && state.mouse_unanswered < 8;
            let tries = if wait && important { KEY_TRIES } else { 1 };
            for t in 0..tries {
                let before = mouse_acks.count();
                p.write_all(&f)?;
                if !wait {
                    break;
                }
                if mouse_acks.wait_since(before, ack_time(baud)) {
                    state.mouse_unanswered = 0;
                    break;
                }
                if t + 1 == tries {
                    state.mouse_unanswered += 1;
                }
            }
            state.last_mouse_buttons = buttons;
            state.last_mouse_at = Some(Instant::now());
        } else {
            p.write_all(&f)?;
        }
    }
    Ok(())
}

/// How long to wait for the chip's answer to a keyboard or mouse report: the report going down
/// the line and the answer coming back, with room to spare (about 14 ms at 115200 baud).
fn ack_time(baud: u32) -> Duration {
    Duration::from_millis(10) + wire_time(14, baud) * 3
}

/// The status the console expects from the dongle, made from what the picture and the chip
/// say.
fn status(video: &VideoState, chip: &ChipInfo, misc: [u8; 9], have_port: bool) -> Status {
    let (w, h) = video.size();
    Status {
        // Nothing to load: the Openterface is ready as soon as it's plugged in.
        fpga_loaded: true,
        fpga_powered: true,
        kbd_type: 0,
        km_okay: have_port && chip.answered && chip.server_connected,
        leds: chip.leds,
        no_video: video.no_video(),
        w: w as u16,
        h: h as u16,
        hz: video.rate().round().clamp(0.0, 255.0) as u8,
        ticks: 0,
        words: 0,
        fps: video.fps(),
        misc,
    }
}

/// Rows for Settings → Advanced.
fn details(model: &str, video: &VideoState, chip: &ChipInfo, crop: proto::CropMode) -> Vec<(String, String)> {
    let mut rows = vec![("Model".to_string(), format!("Openterface {model}"))];
    if let Some(n) = video.camera_name() {
        rows.push(("Video".into(), n));
    }
    let (w, h) = video.size();
    if w > 0 {
        let fmt = video.pixel_format().map(|f| format!(" ({f})")).unwrap_or_default();
        rows.push(("Capture".into(), format!("{w} × {h} at up to {:.0} fps{fmt}", video.rate())));
    }
    if let Some((cx, cy, cw, ch)) = video.active_rect() {
        rows.push((
            "Active area".into(),
            format!("{cw} × {ch} at ({cx}, {cy}) · {}", crop.label()),
        ));
    }
    if chip.answered {
        let chip_ver = if chip.fw_version > 0 {
            format!("version {:#04x} (firmware v{})", chip.version, chip.fw_version)
        } else {
            format!("version {:#04x}", chip.version)
        };
        rows.push(("Keyboard chip".into(), chip_ver));
        if chip.mouse_ext() {
            rows.push(("Mouse protocol".into(), "extended (5-button, horizontal scroll)".into()));
        }
        rows.push(("Server USB".into(), if chip.server_connected { "connected" } else { "not connected" }.into()));
    } else {
        rows.push(("Keyboard chip".into(), "not answering".into()));
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_have_the_right_checksum() {
        // Get-info, as in WCH's description: 57 AB 00 01 00 03.
        assert_eq!(ch9329::frame(ch9329::GET_INFO, &[]), vec![0x57, 0xAB, 0x00, 0x01, 0x00, 0x03]);
        // "a" down: 57 AB 00 02 08 00 00 04 00 00 00 00 00 10.
        assert_eq!(ch9329::keyboard(0, &[0x04]), vec![0x57, 0xAB, 0x00, 0x02, 0x08, 0, 0, 0x04, 0, 0, 0, 0, 0, 0x10]);
        assert_eq!(ch9329::keyboard(0, &[]), vec![0x57, 0xAB, 0x00, 0x02, 0x08, 0, 0, 0, 0, 0, 0, 0, 0, 0x0C]);
    }

    #[test]
    fn drive_switch_frames() {
        // To the server: 57 AB 00 17 05 00 00 00 00 01, checksum 0x1F.
        assert_eq!(ch9329::drive(ch9329::DRIVE_TO_SERVER), vec![0x57, 0xAB, 0x00, 0x17, 0x05, 0, 0, 0, 0, 0x01, 0x1F]);
        assert_eq!(*ch9329::drive(ch9329::DRIVE_QUERY).last().unwrap(), 0x21);
        let mut p = ch9329::Parser::default();
        let got = p.push(&ch9329::frame(0x97, &[0x01]));
        assert_eq!(got, vec![(0x97, vec![0x01])]);
    }

    /// The eight report bytes of a keyboard frame.
    fn body(f: &Option<Vec<u8>>) -> Vec<u8> {
        f.as_ref().expect("a report")[5..13].to_vec()
    }

    #[test]
    fn keys_become_whole_reports() {
        let t = Instant::now();
        let mut k = Keys::default();
        assert_eq!(body(&k.apply(proto::LSHIFT, true, false, t)), vec![0x02, 0, 0, 0, 0, 0, 0, 0]);
        // Shift+A: the A goes down at once, with Shift held.
        assert_eq!(body(&k.apply(0x04, true, false, t)), vec![0x02, 0, 0x04, 0, 0, 0, 0, 0]);
        // Letting go of a tapped key sends nothing: it lets itself go.
        assert!(k.apply(0x04, false, false, t).is_none());
        assert_eq!(body(&k.apply(proto::LSHIFT, false, false, t)), vec![0, 0, 0x04, 0, 0, 0, 0, 0]);
        assert_eq!(k.next_due(), Some(t + TAP_HOLD));
        assert!(k.expire(t + TAP_HOLD - Duration::from_millis(1)).is_none());
        assert_eq!(body(&k.expire(t + TAP_HOLD)), vec![0; 8]);
        assert_eq!(k.next_due(), None);
        // "All up" always sends an empty report, even when nothing changed.
        assert_eq!(body(&k.apply(0x04, false, true, t)), vec![0; 8]);
        // GUI (Windows key) is modifier bit 3; Ctrl+Alt+Del.
        assert_eq!(body(&k.apply(proto::LWIN, true, false, t))[0], 0x08);
        k.clear();
        k.apply(proto::LCTRL, true, false, t);
        k.apply(proto::LALT, true, false, t);
        assert_eq!(&body(&k.apply(0x4C, true, false, t))[..3], &[0x05, 0, 0x4C]);
    }

    #[test]
    fn fast_typing_goes_out_as_it_is_typed() {
        // "the", typed 15 ms apart: each key goes down the moment it's pressed, joining the
        // ones still down; each is let go TAP_HOLD after its own press.
        let t = Instant::now();
        let ms = Duration::from_millis;
        let mut k = Keys::default();
        assert_eq!(body(&k.apply(0x17, true, false, t)), vec![0, 0, 0x17, 0, 0, 0, 0, 0]); // t
        assert_eq!(body(&k.apply(0x0B, true, false, t + ms(15))), vec![0, 0, 0x17, 0x0B, 0, 0, 0, 0]); // h
        assert_eq!(body(&k.apply(0x08, true, false, t + ms(30))), vec![0, 0, 0x17, 0x0B, 0x08, 0, 0, 0]); // e
        assert_eq!(body(&k.expire(t + TAP_HOLD)), vec![0, 0, 0x0B, 0x08, 0, 0, 0, 0]);
        assert_eq!(body(&k.expire(t + ms(15) + TAP_HOLD)), vec![0, 0, 0x08, 0, 0, 0, 0, 0]);
        assert_eq!(body(&k.expire(t + ms(30) + TAP_HOLD)), vec![0; 8]);
    }

    #[test]
    fn a_key_pressed_again_while_down_stays_down_longer() {
        let t = Instant::now();
        let mut k = Keys::default();
        k.apply(DOWN_ARROW, true, false, t);
        assert!(k.apply(DOWN_ARROW, true, false, t + Duration::from_millis(20)).is_none());
        assert!(k.expire(t + TAP_HOLD).is_none());
        assert!(k.expire(t + Duration::from_millis(20) + TAP_HOLD).is_some());
    }

    #[test]
    fn a_tap_is_held_long_enough_to_be_seen_and_short_of_a_repeat() {
        assert!(TAP_HOLD >= Duration::from_millis(40));
        // A server starts repeating a held key after 250 ms at the very soonest.
        assert!(TAP_HOLD + wire_time(14, BAUD_FACTORY) < Duration::from_millis(250));
    }

    #[test]
    fn more_than_six_keys_keep_the_newest_six() {
        let t = Instant::now();
        let mut k = Keys::default();
        let mut last = None;
        for u in 0x04..=0x0A {
            last = k.apply(u, true, false, t);
        }
        assert_eq!(body(&last), vec![0, 0, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0A]);
    }

    #[test]
    fn mouse_messages_translate() {
        let mut k = Keys::default();
        // Absolute: the picture's far corner is the chip's 4095.
        let f = translate(&proto::mouse_msg(true, 1, 1919, 1079, 0), &mut k, (1920, 1080));
        assert_eq!(f.len(), 1);
        assert_eq!(&f[0][3..13], &[0x04, 0x07, 0x02, 0x01, 0xFF, 0x0F, 0xFF, 0x0F, 0x00, f[0][12]]);
        let f = translate(&proto::mouse_msg(true, 0, 0, 0, -120), &mut k, (1920, 1080));
        assert_eq!(f[0][11], 1, "scrolling up is a positive notch");
        // Relative: a big move goes in steps of at most 127.
        let f = translate(&proto::mouse_msg(false, 0, 300, -5, 0), &mut k, (1920, 1080));
        assert_eq!(f.len(), 3);
        assert_eq!(f.iter().map(|m| m[7] as i8 as i32).sum::<i32>(), 300);
        assert_eq!(f.iter().map(|m| m[8] as i8 as i32).sum::<i32>(), -5);
        assert_eq!(f[0][3], ch9329::MOUSE_REL);
    }

    #[test]
    fn wheel_steps() {
        assert_eq!(wheel(-120), 1);
        assert_eq!(wheel(240), -2);
        assert_eq!(wheel(-30), 1);
        assert_eq!(wheel(0), 0);
    }

    #[test]
    fn parser_finds_frames_in_noise() {
        let mut p = ch9329::Parser::default();
        let mut bytes = vec![0x00, 0x57];
        let info = ch9329::frame(0x81, &[0x30, 0x01, 0x02, 0, 0, 0, 0, 0]);
        bytes.extend_from_slice(&info);
        let (a, b) = bytes.split_at(6);
        assert!(p.push(a).is_empty());
        let got = p.push(b);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].0, 0x81);
        let mut c = ChipInfo::default();
        read_info(&mut c, &got[0].1);
        assert!(c.answered && c.server_connected);
        assert_eq!(c.leds, proto::LED_CAPS);
        // A bad checksum is skipped.
        let mut bad = ch9329::frame(0x82, &[0]);
        *bad.last_mut().unwrap() ^= 1;
        assert!(p.push(&bad).is_empty());
    }

    #[test]
    fn finds_kvm_go_and_ignores_a_lone_ch340() {
        let ids = [(0x345F, 0x2132), (0x1A86, 0xFE0C), (0x05AC, 0x1234)];
        let f = find(&ids).unwrap();
        assert_eq!(f.model, "KVM-Go");
        assert_eq!(f.hid, Some((0x1A86, 0xFE0C)));
        assert!(is_part(0x1A86, 0xFE0C, &ids));
        // Jon's KVM-Go: video 345f:2109.
        let f = find(&[(0x1A86, 0xFE0C), (0x345F, 0x2109)]).unwrap();
        assert_eq!((f.model, f.video), ("KVM-Go", (0x345F, 0x2109)));
        // An unknown video id: found by the keyboard chip, camera matched by maker.
        let f = find(&[(0x1A86, 0xFE0C)]).unwrap();
        assert_eq!(f.video, (0x345F, 0));
        let lone = [(0x1A86, 0x7523)];
        assert!(find(&lone).is_none());
        assert!(!is_part(0x1A86, 0x7523, &lone));
    }

    /// A stand-in for the chip's serial port: notes when each frame arrives, and answers
    /// keyboard and mouse reports (after `drop` of them go unanswered) unless `mute`.
    struct FakeChip {
        log: Vec<(Instant, Vec<u8>)>,
        key_acks: Arc<AckSignal>,
        mouse_acks: Arc<AckSignal>,
        drop: usize,
        mute: bool,
    }

    impl FakeChip {
        fn new(key_acks: &Arc<AckSignal>, mouse_acks: &Arc<AckSignal>) -> Self {
            FakeChip {
                log: Vec::new(),
                key_acks: key_acks.clone(),
                mouse_acks: mouse_acks.clone(),
                drop: 0,
                mute: false,
            }
        }
    }

    impl Write for FakeChip {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.log.push((Instant::now(), buf.to_vec()));
            if !self.mute {
                let target = match buf.get(3).copied() {
                    Some(ch9329::KEYBOARD) => Some(&self.key_acks),
                    Some(ch9329::MOUSE_ABS | ch9329::MOUSE_REL) => Some(&self.mouse_acks),
                    _ => None,
                };
                if let Some(acks) = target {
                    if self.drop > 0 {
                        self.drop -= 1;
                    } else {
                        acks.notify();
                    }
                }
            }
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    const DOWN_ARROW: u8 = 0x51;

    #[test]
    fn a_report_the_chip_misses_goes_again() {
        let key_acks = Arc::new(AckSignal::default());
        let mouse_acks = Arc::new(AckSignal::default());
        let mut chip = FakeChip::new(&key_acks, &mouse_acks);
        chip.drop = 1;
        let mut state = WriterState::default();
        let frames = Keys::default().apply(DOWN_ARROW, true, false, Instant::now()).into_iter().collect();
        write_frames(&mut chip, frames, &key_acks, &mouse_acks, true, false, &mut state, BAUD).unwrap();
        assert_eq!(chip.log.len(), 2, "press, press again");
        assert_eq!(chip.log[0].1, chip.log[1].1);
        assert_eq!(state.key_unanswered, 0);
    }

    #[test]
    fn a_chip_that_stops_answering_is_no_longer_waited_on() {
        let key_acks = Arc::new(AckSignal::default());
        let mouse_acks = Arc::new(AckSignal::default());
        let mut chip = FakeChip::new(&key_acks, &mouse_acks);
        chip.mute = true;
        let mut state = WriterState { key_unanswered: 7, ..Default::default() };
        let press = || Keys::default().apply(DOWN_ARROW, true, false, Instant::now()).into_iter().collect::<Vec<_>>();
        write_frames(&mut chip, press(), &key_acks, &mouse_acks, true, false, &mut state, BAUD).unwrap();
        // Three tries for the press, all unanswered: that's eight reports in a row...
        assert_eq!(state.key_unanswered, 8);
        let n = chip.log.len();
        let started = Instant::now();
        write_frames(&mut chip, press(), &key_acks, &mouse_acks, true, false, &mut state, BAUD).unwrap();
        // ...and from then on each report goes once, without waiting.
        assert_eq!(chip.log.len(), n + 1);
        assert!(started.elapsed() < Duration::from_millis(30));
    }

    #[test]
    fn a_key_goes_out_without_waiting_behind_the_one_before() {
        // Two keys and a mouse move in a row reach the chip within a few milliseconds: no
        // tap holds the line any more.
        let key_acks = Arc::new(AckSignal::default());
        let mouse_acks = Arc::new(AckSignal::default());
        let mut chip = FakeChip::new(&key_acks, &mouse_acks);
        let mut keys = Keys::default();
        let mut state = WriterState::default();
        let started = Instant::now();
        for m in [proto::key_msg(0x04, true, false), proto::key_msg(0x05, true, false), proto::mouse_msg(false, 0, 5, 5, 0)] {
            let frames = translate(&m, &mut keys, (1920, 1080));
            write_frames(&mut chip, frames, &key_acks, &mouse_acks, true, false, &mut state, BAUD).unwrap();
        }
        assert_eq!(chip.log.len(), 3);
        assert!(started.elapsed() < Duration::from_millis(20), "took {:?}", started.elapsed());
    }

    #[test]
    fn settings_get_the_faster_speed() {
        // Factory settings as a CH9329 reports them: mode, serial mode, address, then 9600
        // (00 00 25 80), then the rest.
        let mut config = vec![0u8; 50];
        config[3..7].copy_from_slice(&[0x00, 0x00, 0x25, 0x80]);
        config[11] = 0x86;
        config[12] = 0x1A;
        let faster = with_baud(&config, BAUD).unwrap();
        assert_eq!(&faster[3..7], &[0x00, 0x01, 0xC2, 0x00]);
        // Everything else stays as it was.
        assert_eq!(&faster[..3], &config[..3]);
        assert_eq!(&faster[7..], &config[7..]);
        assert!(with_baud(&config[..49], BAUD).is_none());
        // The frames: 57 AB 00 08 00 0A (read), 57 AB 00 0F 00 11 (reset).
        assert_eq!(ch9329::frame(ch9329::GET_CONFIG, &[]), vec![0x57, 0xAB, 0x00, 0x08, 0x00, 0x0A]);
        assert_eq!(ch9329::frame(ch9329::RESET, &[]), vec![0x57, 0xAB, 0x00, 0x0F, 0x00, 0x11]);
        assert_eq!(ch9329::frame(ch9329::SET_CONFIG, &faster).len(), 56);
    }

    #[test]
    fn nine_six_hundred_baud_takes_its_time() {
        // A 14-byte keyboard frame: about 1.2 ms at 115200, 14.6 ms at 9600.
        assert_eq!(wire_time(14, 115_200), Duration::from_micros(1215));
        assert_eq!(wire_time(14, 9_600), Duration::from_micros(14583));
    }

    #[test]
    fn mouse_clicks_retry_when_missed_and_pure_moves_do_not() {
        let key_acks = Arc::new(AckSignal::default());
        let mouse_acks = Arc::new(AckSignal::default());
        let mut chip = FakeChip::new(&key_acks, &mouse_acks);
        let mut state = WriterState::default();

        // A missed pure move is sent once (never stalls retrying a stale position).
        chip.drop = 1;
        write_frames(&mut chip, vec![ch9329::mouse_abs(0, 100, 200, 0)], &key_acks, &mouse_acks, true, false, &mut state, BAUD).unwrap();
        assert_eq!(chip.log.len(), 1);
        assert_eq!(state.mouse_unanswered, 1);

        // A missed click (button changed 0 -> 1) is retried until ACKed.
        chip.drop = 1;
        write_frames(&mut chip, vec![ch9329::mouse_abs(1, 100, 200, 0)], &key_acks, &mouse_acks, true, false, &mut state, BAUD).unwrap();
        assert_eq!(chip.log.len(), 3, "move + dropped click + retried click");
        assert_eq!(chip.log[1].1, chip.log[2].1);
        assert_eq!(state.mouse_unanswered, 0);
        assert_eq!(state.last_mouse_buttons, 1);

        // Extended horizontal pan also retries when missed.
        chip.drop = 1;
        write_frames(&mut chip, vec![ch9329::mouse_abs_ext(1, 100, 200, 0, 2)], &key_acks, &mouse_acks, true, true, &mut state, BAUD).unwrap();
        assert_eq!(chip.log.len(), 5, "dropped hpan + retried hpan");
        assert_eq!(chip.log[3].1, chip.log[4].1);

        // Pure move detection distinguishes moves from button changes and vertical/horizontal scrolls.
        assert!(is_pure_mouse_move(&proto::mouse_msg(true, 1, 50, 60, 0), 1, false));
        assert!(!is_pure_mouse_move(&proto::mouse_msg(true, 0, 50, 60, 0), 1, false));
        assert!(!is_pure_mouse_move(&proto::mouse_msg(true, 1, 50, 60, -120), 1, false));
        assert!(is_pure_mouse_move(&proto::mouse_msg_ext(true, 0x08, 50, 60, 0, 0), 0x08, true));
        assert!(!is_pure_mouse_move(&proto::mouse_msg_ext(true, 0x08, 50, 60, 0, 120), 0x08, true));
        assert!(!is_pure_mouse_move(&proto::mouse_msg_ext(true, 0x10, 50, 60, 0, 0), 0x08, true));
        // On legacy firmware, side-button bits and hpan are ignored so they stay a pure move.
        assert!(is_pure_mouse_move(&proto::mouse_msg_ext(true, 0x08, 50, 60, 0, 120), 0, false));
    }

    #[test]
    fn mute_mouse_chip_stops_waiting_after_eight_misses() {
        let key_acks = Arc::new(AckSignal::default());
        let mouse_acks = Arc::new(AckSignal::default());
        let mut chip = FakeChip::new(&key_acks, &mouse_acks);
        chip.mute = true;
        let mut state = WriterState { mouse_unanswered: 7, ..Default::default() };
        write_frames(&mut chip, vec![ch9329::mouse_rel(0, 1, 1, 0)], &key_acks, &mouse_acks, true, false, &mut state, BAUD).unwrap();
        assert_eq!(state.mouse_unanswered, 8);
        state.last_mouse_at = None;
        let started = Instant::now();
        write_frames(&mut chip, vec![ch9329::mouse_rel(1, 0, 0, 0)], &key_acks, &mouse_acks, true, false, &mut state, BAUD).unwrap();
        assert_eq!(chip.log.len(), 2);
        assert!(started.elapsed() < Duration::from_millis(20));
    }

    #[test]
    fn expiring_tap_is_not_dropped_by_concurrent_mouse_or_key_up() {
        let t = Instant::now();
        let b = (0, 0, 1920, 1080);
        let mut keys = Keys::default();
        assert_eq!(expire_and_translate(&proto::key_msg(0x04, true, false), &mut keys, b, t, false).len(), 1);
        // Mouse move arriving right when the tap expires must send the key-up report AND the mouse move.
        let frames = expire_and_translate(&proto::mouse_msg(false, 0, 5, 0, 0), &mut keys, b, t + TAP_HOLD, false);
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0], ch9329::keyboard(0, &[]));
        assert_eq!(frames[1][3], ch9329::MOUSE_REL);

        // An ignored key-up arriving right when the tap expires must still send the expiry's key-up report.
        expire_and_translate(&proto::key_msg(0x05, true, false), &mut keys, b, t, false);
        let frames = expire_and_translate(&proto::key_msg(0x05, false, false), &mut keys, b, t + TAP_HOLD, false);
        assert_eq!(frames, vec![ch9329::keyboard(0, &[])]);

        // Re-pressing the same key at expiry sends the release first, then the fresh press.
        expire_and_translate(&proto::key_msg(0x06, true, false), &mut keys, b, t, false);
        let frames = expire_and_translate(&proto::key_msg(0x06, true, false), &mut keys, b, t + TAP_HOLD, false);
        assert_eq!(frames, vec![ch9329::keyboard(0, &[]), ch9329::keyboard(0, &[0x06])]);
    }

    #[test]
    fn coalesce_mouse_collapses_moves_without_reordering_clicks_or_keys() {
        let (tx, rx) = std::sync::mpsc::channel();
        // Absolute moves with the same buttons collapse to the newest position and summed wheel,
        // stopping before a button-down click.
        let first = proto::mouse_msg(true, 0, 10, 20, -120);
        tx.send(proto::mouse_msg(true, 0, 50, 60, 0)).unwrap();
        tx.send(proto::mouse_msg(true, 0, 100, 200, -120)).unwrap();
        let click = proto::mouse_msg(true, 1, 100, 200, 0);
        tx.send(click.clone()).unwrap();
        let (merged, stashed) = coalesce_mouse(first, &rx);
        assert_eq!(merged, proto::mouse_msg(true, 0, 100, 200, -240));
        assert_eq!(stashed, Some(click));

        // Extended 11-byte moves also accumulate horizontal pan.
        let first = proto::mouse_msg_ext(true, 0x08, 10, 20, 0, 120);
        tx.send(proto::mouse_msg_ext(true, 0x08, 30, 40, -120, 120)).unwrap();
        let (merged, stashed) = coalesce_mouse(first, &rx);
        assert_eq!(merged, proto::mouse_msg_ext(true, 0x08, 30, 40, -120, 240));
        assert!(stashed.is_none());

        // Relative moves sum dx, dy and wheel, stopping before a key press.
        let first = proto::mouse_msg(false, 0, 5, -3, 0);
        tx.send(proto::mouse_msg(false, 0, 10, -7, 120)).unwrap();
        let key = proto::key_msg(0x04, true, false);
        tx.send(key.clone()).unwrap();
        let (merged, stashed) = coalesce_mouse(first, &rx);
        assert_eq!(merged, proto::mouse_msg(false, 0, 15, -10, 120));
        assert_eq!(stashed, Some(key));

        // Relative sum stops before overflowing i16.
        let first = proto::mouse_msg(false, 0, 30_000, 0, 0);
        let big = proto::mouse_msg(false, 0, 10_000, 0, 0);
        tx.send(big.clone()).unwrap();
        let (merged, stashed) = coalesce_mouse(first.clone(), &rx);
        assert_eq!(merged, first);
        assert_eq!(stashed, Some(big));

        // Non-mouse messages are left untouched.
        let k = proto::key_msg(0x04, true, false);
        assert_eq!(coalesce_mouse(k.clone(), &rx), (k, None));
    }

    #[test]
    fn newer_firmware_get_info_and_extended_mouse_frames() {
        // Real newer KVM-Go GET_INFO reply: board=0x01, target=0x01, leds=0x01, fw=v6, cap=CAP_MOUSE_EXT.
        let mut info = ChipInfo::default();
        read_info(&mut info, &[0x01, 0x01, 0x01, 0x06, 0x01, 0x00, 0x00, 0x00]);
        assert!(info.answered && info.server_connected && info.mouse_ext());
        assert_eq!((info.version, info.leds, info.fw_version), (0x01, 0x01, 6));

        // Legacy/short GET_INFO reply leaves mouse_ext disabled.
        let mut legacy = ChipInfo::default();
        read_info(&mut legacy, &[0x38, 0x01, 0x00]);
        assert!(legacy.answered && !legacy.mouse_ext());
        assert_eq!(legacy.fw_version, 0);

        let mut k = Keys::default();
        // Extended absolute move with no pan MUST send data[0] = 0x00 (never legacy 0x02) and keep
        // Back (0x08) / Forward (0x10) bits in data[1].
        let f = translate_ext(&proto::mouse_msg_ext(true, 0x19, 1919, 1079, 0, 0), &mut k, (1920, 1080));
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].len(), 13);
        assert_eq!(&f[0][3..12], &[0x04, 0x07, 0x00, 0x19, 0xFF, 0x0F, 0xFF, 0x0F, 0x00]);

        // Extended absolute frame with horizontal pan right (+240 -> +2) and left (-120 -> -1).
        let f = translate_ext(&proto::mouse_msg_ext(true, 0, 0, 0, 0, 240), &mut k, (1920, 1080));
        assert_eq!(f[0][5], 2u8);
        let f = translate_ext(&proto::mouse_msg_ext(false, 0x08, 200, 0, 0, -120), &mut k, (1920, 1080));
        assert_eq!(f.len(), 2);
        assert_eq!(f[0].len(), 11);
        assert_eq!(&f[0][3..10], &[0x05, 0x05, (-1i8) as u8, 0x08, 127, 0, 0]);
        assert_eq!(&f[1][3..10], &[0x05, 0x05, 0x00, 0x08, 73, 0, 0], "hpan only sent on first split step");

        // Legacy firmware receives mode byte 0x02/0x01 and masks buttons to Left/Right/Middle.
        let f = translate(&proto::mouse_msg_ext(true, 0x19, 0, 0, 0, 240), &mut k, (1920, 1080));
        assert_eq!(&f[0][5..7], &[0x02, 0x01]);
    }

    #[test]
    fn active_bounds_and_ch9329_modifier_workaround() {
        // Centered 4:3 inside 1920x1080 is 1440x1080 at x=240.
        let b = active_bounds((1920, 1080), proto::CropMode::FourThree, None);
        assert_eq!(b, (240, 0, 1440, 1080));
        assert_eq!(scale_in(240, b.0, b.2), 0);
        assert_eq!(scale_in(240 + 1439, b.0, b.2), 4095);
        assert_eq!(active_bounds((1920, 1080), proto::CropMode::Auto, Some((200, 0, 1520, 1080))), (200, 0, 1520, 1080));
        assert_eq!(active_bounds((1920, 1080), proto::CropMode::Off, Some((200, 0, 1520, 1080))), (0, 0, 1920, 1080));

        // Stock CH9329 workaround keeps Ctrl/Shift in byte 0 and expands Alt/Win into 0xE0..0xE7 slots.
        let t = Instant::now();
        let mut k = Keys { ch9329_mod_workaround: true, ..Default::default() };
        k.apply(proto::LCTRL, true, false, t);
        k.apply(proto::LALT, true, false, t);
        let rep = body(&k.apply(0x4C, true, false, t));
        assert_eq!(rep[0], 0x01, "only Ctrl stays in modifier byte");
        assert_eq!(&rep[2..5], &[proto::LCTRL, proto::LALT, 0x4C]);
    }

}
