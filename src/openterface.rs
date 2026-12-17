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
use std::io::{Read, Write};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Arc, Mutex};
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

/// Finds an Openterface among the USB devices the computer sees.
pub fn find(all: &[(u16, u16)]) -> Option<Found> {
    // The KVM-Go's own chip first; a CH340 only stands in for the Mini-KVM's.
    let hid = HID_CHIPS.iter().find(|h| all.contains(h)).copied();
    if let Some((v, p, model)) = VIDEO_CHIPS.iter().find(|c| all.contains(&(c.0, c.1))) {
        return Some(Found { model, video: (*v, *p), hid });
    }
    // A KVM-Go whose video chip has an id we don't know yet: its keyboard chip is enough to
    // know it's there, and its camera is found by its maker (product 0 = any).
    if hid == Some(KVM_GO_HID) {
        return Some(Found { model: "KVM-Go", video: (0x345F, 0), hid });
    }
    None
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
    /// KVM-Go only (its CH32V208): which side its USB drive (microSD slot) is on.
    pub const DRIVE: u8 = 0x17;
    pub const DRIVE_TO_HOST: u8 = 0x00;
    pub const DRIVE_TO_SERVER: u8 = 0x01;
    pub const DRIVE_QUERY: u8 = 0x03;
    /// Absolute mouse positions run from 0 to this, whatever the server's screen size.
    pub const ABS_MAX: u32 = 4095;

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

    /// Absolute mouse: buttons (1 left, 2 right, 4 middle), position 0..=4095 each way, and
    /// the wheel (positive scrolls up).
    pub fn mouse_abs(buttons: u8, x: u16, y: u16, wheel: i8) -> Vec<u8> {
        let (x, y) = (x.min(ABS_MAX as u16).to_le_bytes(), y.min(ABS_MAX as u16).to_le_bytes());
        frame(MOUSE_ABS, &[0x02, buttons, x[0], x[1], y[0], y[1], wheel as u8])
    }

    /// Relative mouse: buttons, a move of -127..=127 each way, and the wheel.
    pub fn mouse_rel(buttons: u8, dx: i8, dy: i8, wheel: i8) -> Vec<u8> {
        frame(MOUSE_REL, &[0x01, buttons, dx as u8, dy as u8, wheel as u8])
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

/// The modifier keys held on the server, kept as the chip wants them: one whole report each
/// time.
///
/// Other keys are tapped, not held: a press goes out as the key's report and, `TAP_HOLD`
/// later, the same report without it; the key's release then sends nothing. The chip repeats
/// its last report to the server for as long as it stands, and some servers' setup screens
/// and boot menus take every copy as another press: one arrow press held for a moment raced
/// down a boot menu. Holding a key still repeats it, through this computer's own key repeat.
#[derive(Default)]
struct Keys {
    mods: u8,
}

impl Keys {
    /// Applies one of the app's key messages; returns the reports to send, in order, with
    /// `TAP_HOLD` between them.
    fn apply(&mut self, usage: u8, down: bool, all_up: bool) -> Vec<Vec<u8>> {
        if all_up {
            self.mods = 0;
            if down && !proto::is_modifier(usage) {
                return vec![ch9329::keyboard(0, &[usage]), ch9329::keyboard(0, &[])];
            }
            return vec![ch9329::keyboard(0, &[])];
        }
        if proto::is_modifier(usage) {
            let bit = 1u8 << (usage - 0xE0);
            if down { self.mods |= bit } else { self.mods &= !bit }
            vec![ch9329::keyboard(self.mods, &[])]
        } else if down {
            vec![ch9329::keyboard(self.mods, &[usage]), ch9329::keyboard(self.mods, &[])]
        } else {
            Vec::new() // already let go when it was tapped
        }
    }
    fn clear(&mut self) -> Vec<u8> {
        self.mods = 0;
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

/// Scales a position on the picture (0..size) to the chip's 0..=4095.
fn scale(v: i32, size: u32) -> u16 {
    if size <= 1 {
        return 0;
    }
    let v = v.clamp(0, size as i32 - 1) as u32;
    (v * ch9329::ABS_MAX / (size - 1)) as u16
}

/// Turns one of the app's messages into the chip's frames (key and mouse messages only).
fn translate(msg: &[u8], keys: &mut Keys, size: (u32, u32)) -> Vec<Vec<u8>> {
    match msg {
        [b'k', usage, _meta, down, all_up] => keys.apply(*usage, *down != 0, *all_up != 0),
        [b'm', abs, buttons, x0, x1, y0, y1, z0, z1] => {
            let x = i16::from_be_bytes([*x0, *x1]) as i32;
            let y = i16::from_be_bytes([*y0, *y1]) as i32;
            let w = wheel(i16::from_be_bytes([*z0, *z1]) as i32);
            if *abs != 0 {
                return vec![ch9329::mouse_abs(*buttons, scale(x, size.0), scale(y, size.1), w)];
            }
            // Big moves go as several steps of at most 127.
            let (mut dx, mut dy) = (x, y);
            let mut out = Vec::new();
            let mut w = w;
            loop {
                let sx = dx.clamp(-127, 127);
                let sy = dy.clamp(-127, 127);
                out.push(ch9329::mouse_rel(*buttons, sx as i8, sy as i8, w));
                w = 0;
                dx -= sx;
                dy -= sy;
                if dx == 0 && dy == 0 {
                    break out;
                }
            }
        }
        _ => Vec::new(),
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

type Port = Box<dyn serialport::SerialPort>;

/// Opens the chip's port and checks it answers, at its normal speed or else its factory one.
fn open_port(name: &str) -> Result<(Port, ChipInfo, u32), String> {
    let mut last = String::new();
    for baud in [BAUD, BAUD_FACTORY] {
        let mut port = match serialport::new(name, baud).timeout(Duration::from_millis(100)).open() {
            Ok(p) => p,
            Err(e) => {
                last = e.to_string();
                continue;
            }
        };
        let _ = port.write_data_terminal_ready(true);
        let _ = port.clear(serialport::ClearBuffer::All);
        if port.write_all(&ch9329::frame(ch9329::GET_INFO, &[])).is_err() {
            continue;
        }
        let mut parser = ch9329::Parser::default();
        let until = Instant::now() + Duration::from_millis(400);
        let mut buf = [0u8; 64];
        while Instant::now() < until {
            let n = port.read(&mut buf).unwrap_or(0);
            for (cmd, data) in parser.push(&buf[..n]) {
                if cmd == ch9329::GET_INFO | 0x80 {
                    let mut info = ChipInfo::default();
                    read_info(&mut info, &data);
                    return Ok((port, info, baud));
                }
            }
        }
        last = "it didn't answer".into();
    }
    // Keep it at the normal speed anyway: the server may only be powering it up.
    serialport::new(name, BAUD)
        .timeout(Duration::from_millis(100))
        .open()
        .map(|p| (p, ChipInfo::default(), BAUD))
        .map_err(|e| format!("{e} ({last})"))
}

/// Info reply: chip version, whether the server side is connected, then the keyboard lights
/// (bit 0 Num Lock, bit 1 Caps Lock, bit 2 Scroll Lock: the same bits the dongle uses).
fn read_info(info: &mut ChipInfo, d: &[u8]) {
    if d.len() >= 3 {
        info.answered = true;
        info.version = d[0];
        info.server_connected = d[1] != 0;
        info.leds = d[2] & 7;
    }
}

/// Opens an Openterface: the picture through the system's camera support, the keyboard and
/// mouse through the chip's serial port. Returns a `Dongle` the console drives as usual.
pub fn open(found: &Found, decoder: Arc<Mutex<TileDecoder>>, wake: Waker) -> Result<Dongle, String> {
    let (dongle, rx, etx, alive) = Dongle::other(Kind::Openterface, found.model);
    let video = Arc::new(VideoState::default());
    decoder.lock().unwrap().reset_partial();

    // Keyboard and mouse chip.
    let chip = Arc::new(Mutex::new(ChipInfo::default()));
    let mut port = None;
    let mut port_baud = BAUD;
    let chip_note = match found.hid.and_then(find_port) {
        Some(name) => match open_port(&name) {
            Ok((p, info, baud)) => {
                let quiet = if info.answered { "" } else { " (not answering yet)" };
                *chip.lock().unwrap() = info;
                port = Some(p);
                port_baud = baud;
                format!("keyboard and mouse on {name} at {baud} baud{quiet}")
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
    capture::start(found.video, decoder, video.clone(), dongle.paused.clone(), alive.clone(), etx.clone(), wake.clone());

    // Keyboard reports the chip has taken (it answers each one); counted so a report it
    // didn't take can be sent again. A lost key-up leaves the key held on the server, which
    // then repeats it.
    let key_acks = Arc::new(AtomicU32::new(0));

    // Replies from the chip.
    let reader = match &port {
        Some(p) => p.try_clone().ok(),
        None => None,
    };
    if let Some(mut r) = reader {
        let alive = alive.clone();
        let chip = chip.clone();
        let gone = gone.clone();
        let wake = wake.clone();
        let etx = etx.clone();
        let key_acks = key_acks.clone();
        thread::spawn(move || {
            let mut parser = ch9329::Parser::default();
            let mut buf = [0u8; 256];
            while alive.load(Ordering::SeqCst) {
                match r.read(&mut buf) {
                    Ok(n) => {
                        for (cmd, data) in parser.push(&buf[..n]) {
                            if cmd == ch9329::KEYBOARD | 0x80 && data.first() == Some(&0) {
                                key_acks.fetch_add(1, Ordering::SeqCst);
                            } else if cmd == ch9329::GET_INFO | 0x80 {
                                let mut c = chip.lock().unwrap();
                                let before = c.leds;
                                read_info(&mut c, &data);
                                if c.leds != before {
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
                    Err(e) => {
                        gone(format!("The Openterface's keyboard and mouse port closed ({e})."));
                        break;
                    }
                }
            }
        });
    }

    // The app's messages, turned into the chip's.
    let has_drive = found.hid == Some(KVM_GO_HID);
    {
        let alive = alive.clone();
        let model = found.model;
        let misc = Arc::new(Mutex::new([0u8; 9]));
        thread::spawn(move || {
            let mut port = port;
            let mut keys = Keys::default();
            let mut unanswered = 0u32;
            let mut last_info = Instant::now() - Duration::from_secs(10);
            let mut last_drive = Instant::now() - Duration::from_secs(10);
            while alive.load(Ordering::SeqCst) {
                let msg = match rx.recv_timeout(Duration::from_millis(250)) {
                    Ok(m) => m,
                    Err(RecvTimeoutError::Timeout) => continue,
                    Err(RecvTimeoutError::Disconnected) => break,
                };
                let mut frames = Vec::new();
                match msg.first().copied() {
                    Some(b'k') | Some(b'm') => frames = translate(&msg, &mut keys, video.size()),
                    // Re-attach the keyboard and mouse: let go of everything.
                    Some(b'h') => {
                        frames.push(keys.clear());
                        frames.push(ch9329::mouse_rel(0, 0, 0, 0));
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
                    Some(b'v') => {
                        let _ = etx.send(DevEvent::Versions(details(model, &video, &chip.lock().unwrap())));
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
                    let answered = chip.lock().unwrap().answered;
                    if let Err(e) = write_frames(p, frames, &key_acks, answered, &mut unanswered, port_baud) {
                        gone(format!("The Openterface's keyboard and mouse port closed ({e})."));
                        return;
                    }
                }
            }
            if let Some(p) = &mut port {
                let _ = p.write_all(&keys.clear());
            }
        });
    }
    Ok(dongle)
}

/// Sends of one keyboard report before giving up on the chip's answer.
const KEY_TRIES: usize = 3;

/// Writes the chip's frames in order. Keyboard reports wait for the chip's answer (`acks`
/// counts them) and go again if it doesn't come; a chip that never answers (`answered` false,
/// or `unanswered` reports in a row) isn't waited on. The second of two keyboard reports in a
/// row (a tap's release) goes `TAP_HOLD` after the chip had the first.
fn write_frames<W: Write + ?Sized>(
    p: &mut W,
    frames: Vec<Vec<u8>>,
    acks: &AtomicU32,
    answered: bool,
    unanswered: &mut u32,
    baud: u32,
) -> std::io::Result<()> {
    let mut after_key = false;
    // When the last keyboard report reached the chip (or will have, if it wasn't waited on:
    // it may still be on its way down the line).
    let mut key_at = Instant::now();
    for f in frames {
        let is_key = f.get(3) == Some(&ch9329::KEYBOARD);
        if is_key && after_key {
            // The second half of a tap: the key stays down TAP_HOLD from when the chip had it.
            let until = key_at + TAP_HOLD;
            let now = Instant::now();
            if until > now {
                thread::sleep(until - now);
            }
        }
        after_key = is_key;
        let wait = is_key && *unanswered < 8 && answered;
        let tries = if wait { KEY_TRIES } else { 1 };
        for t in 0..tries {
            let before = acks.load(Ordering::SeqCst);
            p.write_all(&f)?;
            if !wait {
                key_at = Instant::now() + wire_time(f.len(), baud);
                break;
            }
            if wait_for_ack(acks, before) {
                key_at = Instant::now();
                *unanswered = 0;
                break;
            }
            key_at = Instant::now();
            if t + 1 == tries {
                *unanswered += 1;
            }
        }
    }
    Ok(())
}

/// Waits briefly for the chip to answer a keyboard report (about 2 ms at 115200 baud, 25 ms at 9600).
fn wait_for_ack(acks: &AtomicU32, before: u32) -> bool {
    let until = Instant::now() + Duration::from_millis(40);
    while Instant::now() < until {
        if acks.load(Ordering::SeqCst) != before {
            return true;
        }
        thread::sleep(Duration::from_millis(1));
    }
    false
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
fn details(model: &str, video: &VideoState, chip: &ChipInfo) -> Vec<(String, String)> {
    let mut rows = vec![("Model".to_string(), format!("Openterface {model}"))];
    if let Some(n) = video.camera_name() {
        rows.push(("Video".into(), n));
    }
    let (w, h) = video.size();
    if w > 0 {
        rows.push(("Capture".into(), format!("{w} × {h} at up to {:.0} fps", video.rate())));
    }
    if chip.answered {
        rows.push(("Keyboard chip".into(), format!("version {:#04x}", chip.version)));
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

    #[test]
    fn keys_become_whole_reports() {
        let mut k = Keys::default();
        let body = |r: &Vec<Vec<u8>>| r.iter().map(|f| f[5..13].to_vec()).collect::<Vec<_>>();
        let r = k.apply(proto::LSHIFT, true, false);
        assert_eq!(body(&r), vec![vec![0x02, 0, 0, 0, 0, 0, 0, 0]]);
        // Shift+A: the A is tapped (down, then up again) with Shift held throughout.
        let r = k.apply(0x04, true, false);
        assert_eq!(body(&r), vec![vec![0x02, 0, 0x04, 0, 0, 0, 0, 0], vec![0x02, 0, 0, 0, 0, 0, 0, 0]]);
        let r = k.apply(proto::LSHIFT, false, false);
        assert_eq!(body(&r), vec![vec![0; 8]]);
        // Letting go of a tapped key sends nothing; "all up" always sends an empty report.
        assert!(k.apply(0x04, false, false).is_empty());
        assert_eq!(body(&k.apply(0x04, false, true)), vec![vec![0; 8]]);
        // GUI (Windows key) is modifier bit 3; Ctrl+Alt+Del.
        assert_eq!(k.apply(proto::LWIN, true, false)[0][5], 0x08);
        k.clear();
        k.apply(proto::LCTRL, true, false);
        k.apply(proto::LALT, true, false);
        let r = k.apply(0x4C, true, false);
        assert_eq!(&r[0][5..8], &[0x05, 0, 0x4C]);
        assert_eq!(&r[1][5..8], &[0x05, 0, 0]);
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
    /// keyboard reports (after `drop` of them go unanswered) unless `mute`.
    struct FakeChip {
        log: Vec<(Instant, Vec<u8>)>,
        acks: Arc<AtomicU32>,
        drop: usize,
        mute: bool,
    }

    impl FakeChip {
        fn new(acks: &Arc<AtomicU32>) -> Self {
            FakeChip { log: Vec::new(), acks: acks.clone(), drop: 0, mute: false }
        }
    }

    impl Write for FakeChip {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.log.push((Instant::now(), buf.to_vec()));
            if buf.get(3) == Some(&ch9329::KEYBOARD) && !self.mute {
                if self.drop > 0 {
                    self.drop -= 1;
                } else {
                    self.acks.fetch_add(1, Ordering::SeqCst);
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
    fn a_tapped_arrow_stays_down_long_enough_to_be_seen() {
        let acks = Arc::new(AtomicU32::new(0));
        let mut chip = FakeChip::new(&acks);
        let mut keys = Keys::default();
        let mut unanswered = 0;
        let frames = translate(&proto::key_msg(DOWN_ARROW, true, false), &mut keys, (1920, 1080));
        write_frames(&mut chip, frames, &acks, true, &mut unanswered, BAUD).unwrap();
        assert_eq!(chip.log.len(), 2, "one press and one release, each sent once");
        assert_eq!(&chip.log[0].1[5..13], &[0, 0, DOWN_ARROW, 0, 0, 0, 0, 0]);
        assert_eq!(&chip.log[1].1[5..13], &[0u8; 8]);
        let held = chip.log[1].0 - chip.log[0].0;
        assert!(held >= TAP_HOLD, "held {held:?}");
        assert!(held < Duration::from_millis(250), "held {held:?}: a server would start repeating it");
        assert_eq!(unanswered, 0);
        // Letting the key go afterwards sends nothing more: it was already let go.
        let frames = translate(&proto::key_msg(DOWN_ARROW, false, false), &mut keys, (1920, 1080));
        assert!(frames.is_empty());
    }

    #[test]
    fn a_report_the_chip_misses_goes_again() {
        let acks = Arc::new(AtomicU32::new(0));
        let mut chip = FakeChip::new(&acks);
        chip.drop = 1;
        let mut unanswered = 0;
        let frames = Keys::default().apply(DOWN_ARROW, true, false);
        write_frames(&mut chip, frames, &acks, true, &mut unanswered, BAUD).unwrap();
        assert_eq!(chip.log.len(), 3, "press, press again, release");
        assert_eq!(chip.log[0].1, chip.log[1].1);
        assert!(chip.log[2].0 - chip.log[1].0 >= TAP_HOLD);
        assert_eq!(unanswered, 0);
    }

    #[test]
    fn a_chip_that_never_answers_still_gets_a_full_tap() {
        let acks = Arc::new(AtomicU32::new(0));
        let mut chip = FakeChip::new(&acks);
        chip.mute = true;
        let mut unanswered = 0;
        // Not waited on at all (it never answered when asked who it was), at the factory 9600 baud.
        let frames = Keys::default().apply(DOWN_ARROW, true, false);
        write_frames(&mut chip, frames, &acks, false, &mut unanswered, BAUD_FACTORY).unwrap();
        assert_eq!(chip.log.len(), 2);
        // The press is still on the wire for a while after it's written; the hold counts from
        // when the chip has all of it.
        assert!(chip.log[1].0 - chip.log[0].0 >= TAP_HOLD + wire_time(chip.log[0].1.len(), BAUD_FACTORY));
    }

    #[test]
    fn a_chip_that_stops_answering_is_no_longer_waited_on() {
        let acks = Arc::new(AtomicU32::new(0));
        let mut chip = FakeChip::new(&acks);
        chip.mute = true;
        let mut unanswered = 7;
        let frames = Keys::default().apply(DOWN_ARROW, true, false);
        write_frames(&mut chip, frames, &acks, true, &mut unanswered, BAUD).unwrap();
        // Three tries for the press, all unanswered: that's eight reports in a row...
        assert_eq!(unanswered, 8);
        let n = chip.log.len();
        let frames = Keys::default().apply(DOWN_ARROW, true, false);
        let started = Instant::now();
        write_frames(&mut chip, frames, &acks, true, &mut unanswered, BAUD).unwrap();
        // ...and from then on each report goes once, without waiting.
        assert_eq!(chip.log.len(), n + 2);
        assert!(started.elapsed() < TAP_HOLD + Duration::from_millis(100));
    }

    #[test]
    fn nine_six_hundred_baud_takes_its_time() {
        // A 14-byte keyboard frame: about 1.2 ms at 115200, 14.6 ms at 9600.
        assert_eq!(wire_time(14, 115_200), Duration::from_micros(1215));
        assert_eq!(wire_time(14, 9_600), Duration::from_micros(14583));
    }

    #[test]
    fn mouse_frames_go_without_waiting() {
        let acks = Arc::new(AtomicU32::new(0));
        let mut chip = FakeChip::new(&acks);
        chip.mute = true;
        let mut unanswered = 0;
        let started = Instant::now();
        write_frames(&mut chip, vec![ch9329::mouse_rel(0, 1, 1, 0), ch9329::mouse_rel(0, 1, 1, 0)], &acks, true, &mut unanswered, BAUD).unwrap();
        assert_eq!(chip.log.len(), 2);
        assert!(started.elapsed() < Duration::from_millis(30));
        assert_eq!(unanswered, 0);
    }

}
