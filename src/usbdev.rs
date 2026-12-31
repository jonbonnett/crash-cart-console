//! USB link to the dongle: three worker threads for commands, replies
//! and the video stream, all recovering from passing USB errors.

use crate::proto::{self, TileDecoder};
use nusb::descriptors::TransferType;
use nusb::transfer::{Buffer, Bulk, Completion, EndpointDirection, In, Interrupt, Out, TransferError};
use nusb::MaybeFuture;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

/// Video read size, as in the original app (0xA0000). The dongle ends each transfer with a
/// short packet, so a big read returns as soon as a burst is over and doesn't add delay.
const VIDEO_READ: usize = 0xA0000;
/// Reads kept waiting on the dongle, so it never has to pause while one is handed back.
const VIDEO_QUEUE: usize = 4;

/// Extra advice when the dongle is found but can't be opened. Windows only lets apps like this
/// one use a USB device that has the WinUSB driver.
pub const DRIVER_HINT: &str = if cfg!(windows) {
    "\nOn Windows the dongle needs StarTech's driver (from their app) or WinUSB: see Settings → Advanced → USB driver."
} else {
    ""
};

/// Called from the USB threads to have the window redraw now.
pub type Waker = Arc<dyn Fn() + Send + Sync>;

/// One of the dongle's pipes, opened as the kind its description says it is: a "bulk" or an
/// "interrupt" pipe. Both carry the same messages; only the USB bookkeeping differs. On
/// Windows it can also be a pipe of StarTech's own driver (see usbio.rs).
enum Pipe<D: EndpointDirection> {
    Bulk(nusb::Endpoint<Bulk, D>),
    Int(nusb::Endpoint<Interrupt, D>),
    #[cfg(windows)]
    Usbio(crate::usbio::Pipe, std::marker::PhantomData<D>),
}

macro_rules! each {
    ($pipe:expr, $ep:ident => $body:expr) => {
        match $pipe {
            Pipe::Bulk($ep) => $body,
            Pipe::Int($ep) => $body,
            #[cfg(windows)]
            Pipe::Usbio($ep, _) => $body,
        }
    };
}

impl<D: EndpointDirection> Pipe<D> {
    fn open(iface: &nusb::Interface, address: u8, kind: TransferType) -> Result<Self, String> {
        let r = match kind {
            TransferType::Bulk => iface.endpoint::<Bulk, D>(address).map(Pipe::Bulk),
            TransferType::Interrupt => iface.endpoint::<Interrupt, D>(address).map(Pipe::Int),
            other => return Err(format!("pipe {address:02x} is {other:?}, which this app can't use")),
        };
        r.map_err(|e| format!("pipe {address:02x}: {e}"))
    }
    fn max_packet_size(&self) -> usize {
        each!(self, e => e.max_packet_size())
    }
    fn pending(&self) -> usize {
        each!(self, e => e.pending())
    }
    fn submit(&mut self, b: Buffer) {
        each!(self, e => e.submit(b))
    }
    fn wait_next_complete(&mut self, t: Duration) -> Option<Completion> {
        each!(self, e => e.wait_next_complete(t))
    }
    fn transfer_blocking(&mut self, b: Buffer, t: Duration) -> Completion {
        each!(self, e => e.transfer_blocking(b, t))
    }
    fn cancel_all(&mut self) {
        each!(self, e => e.cancel_all())
    }
    /// Clear a stalled pipe (no transfers may be pending).
    fn clear_halt(&mut self) {
        match self {
            Pipe::Bulk(e) => { let _ = e.clear_halt().wait(); }
            Pipe::Int(e) => { let _ = e.clear_halt().wait(); }
            #[cfg(windows)]
            Pipe::Usbio(e, _) => e.clear_halt(),
        }
    }
}

/// The dongle's three pipes, however they were opened, and what keeps the device open.
struct Opened {
    keep: Option<nusb::Device>,
    pipes: String,
    out: Pipe<Out>,
    reply: Pipe<In>,
    video: Pipe<In>,
    how: &'static str,
}

/// Picks commands out (normally 04), video in (82) and replies in (83) from the pipes the
/// dongle offers. Each may be a bulk or an interrupt pipe.
#[allow(clippy::type_complexity)]
fn pick_pipes(eps: &[(u8, TransferType)]) -> Result<((u8, TransferType), (u8, TransferType), (u8, TransferType)), String> {
    let pipes = eps.iter().map(|(a, t)| format!("{a:02x} {t:?}")).collect::<Vec<_>>().join(", ");
    let pick = |want: u8, is_in: bool, not: Option<u8>| {
        eps.iter()
            .find(|(a, _)| *a == want)
            .or_else(|| eps.iter().find(|(a, _)| (a & 0x80 != 0) == is_in && Some(*a) != not))
            .copied()
    };
    let missing = || format!("The dongle doesn't offer the expected pipes (it has: {pipes}).");
    let out_ep = pick(proto::EP_CMD_OUT, false, None).ok_or_else(missing)?;
    let video_ep = pick(proto::EP_VIDEO_IN, true, None).ok_or_else(missing)?;
    let reply_ep = pick(proto::EP_REPLY_IN, true, Some(video_ep.0)).ok_or_else(missing)?;
    Ok((out_ep, reply_ep, video_ep))
}

fn describe(eps: &[(u8, TransferType)]) -> String {
    eps.iter().map(|(a, t)| format!("{a:02x} {t:?}")).collect::<Vec<_>>().join(", ")
}

/// Opens the dongle with nusb (WinUSB on Windows, the system's USB stack elsewhere).
fn open_nusb(info: &nusb::DeviceInfo) -> Result<Opened, String> {
    let device = info.open().wait().map_err(|e| format!("Could not open the dongle: {e}"))?;
    if device.active_configuration().is_err() {
        let _ = device.set_configuration(1).wait();
    }
    let iface = device.claim_interface(0).wait().map_err(|e| {
        let text = e.to_string();
        if cfg!(windows) && text.contains("incompatible driver") {
            "Windows has another driver on the dongle (probably the vendor's), not WinUSB.".to_string()
        } else {
            format!("Could not use the dongle ({e}). Is another program using it? Quit it and try again.")
        }
    })?;
    let eps: Vec<(u8, TransferType)> = iface
        .descriptor()
        .map(|d| d.endpoints().map(|e| (e.address(), e.transfer_type())).collect())
        .unwrap_or_default();
    let pipes = describe(&eps);
    let (out_ep, reply_ep, video_ep) = pick_pipes(&eps)?;
    let opened = |e: String| format!("Couldn't open the dongle's {e} (it has: {pipes}).");
    let out = Pipe::<Out>::open(&iface, out_ep.0, out_ep.1).map_err(opened)?;
    let reply = Pipe::<In>::open(&iface, reply_ep.0, reply_ep.1).map_err(opened)?;
    let video = Pipe::<In>::open(&iface, video_ep.0, video_ep.1).map_err(opened)?;
    Ok(Opened { keep: Some(device), pipes, out, reply, video, how: if cfg!(windows) { "WinUSB" } else { "USB" } })
}

/// Opens the dongle through StarTech's own driver (Windows, when that driver is on it).
#[cfg(windows)]
fn open_usbio(path: Vec<u16>) -> Result<Opened, String> {
    use crate::usbio;
    let dev = usbio::Device::open(path)?;
    let eps: Vec<(u8, TransferType)> = dev
        .endpoints
        .iter()
        .map(|e| (e.address, if e.interrupt { TransferType::Interrupt } else { TransferType::Bulk }))
        .collect();
    let pipes = describe(&eps);
    let (out_ep, reply_ep, video_ep) = pick_pipes(&eps)?;
    let opened = |e: String| format!("Couldn't open the dongle's {e} (it has: {pipes}).");
    let out = Pipe::<Out>::Usbio(usbio::Pipe::open(&dev, out_ep.0).map_err(opened)?, std::marker::PhantomData);
    let reply = Pipe::<In>::Usbio(usbio::Pipe::open(&dev, reply_ep.0).map_err(opened)?, std::marker::PhantomData);
    let video = Pipe::<In>::Usbio(usbio::Pipe::open(&dev, video_ep.0).map_err(opened)?, std::marker::PhantomData);
    Ok(Opened { keep: None, pipes, out, reply, video, how: "StarTech's driver" })
}

pub enum DevEvent {
    Reply(u8, Vec<u8>),
    Gone(String),
    Log(String),
    /// The adapter's details for Settings (the Openterface link sends these itself; the
    /// dongle's come in its `V` reply).
    Versions(Vec<(String, String)>),
    /// Something the user has to fix before it can work (e.g. no permission to read the
    /// Openterface's picture): stop trying by ourselves and show this.
    Stop(String),
    /// Where the Openterface KVM-Go's USB drive is: true on the server, false on this computer.
    Drive(bool),
}

/// Which adapter is on the other end. The app speaks the StarTech dongle's messages to both;
/// the Openterface link (`openterface.rs`) turns them into its own.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    StarTech,
    Openterface,
}

pub struct Dongle {
    tx: Sender<Vec<u8>>,
    pub events: Receiver<DevEvent>,
    alive: Arc<AtomicBool>,
    pub fpga_sent: Arc<AtomicUsize>,
    pub high_speed: bool,
    pub paused: Arc<AtomicBool>,
    pub kind: Kind,
    /// Short name for messages: "dongle" or "KVM-Go".
    pub name: &'static str,
}

/// What a scan found: the StarTech dongle, or an Openterface (video chip and, usually, its
/// keyboard and mouse chip).
#[allow(clippy::large_enum_variant)] // one at a time, briefly
pub enum Found {
    StarTech(nusb::DeviceInfo),
    Openterface(crate::openterface::Found),
}

impl Found {
    /// Stable identifier used to remember or pick a specific adapter when multiple are plugged in.
    pub fn id(&self) -> String {
        match self {
            Found::StarTech(d) => format!("startech:{:04x}:{:04x}:{:?}", d.vendor_id(), d.product_id(), d.port_chain()),
            Found::Openterface(f) => format!("openterface:{:04x}:{:04x}", f.video.0, f.video.1),
        }
    }
    /// Short human-readable label for adapter switchers.
    pub fn label(&self) -> String {
        match self {
            Found::StarTech(_) => "StarTech Crash Cart (152a:8460)".into(),
            Found::Openterface(f) => format!("Openterface {} ({:04x}:{:04x})", f.model, f.video.0, f.video.1),
        }
    }
}

/// One USB device the computer sees, for the "USB devices" list in Settings.
#[derive(Clone)]
pub struct Seen {
    pub label: String,
    pub ours: bool,
    pub same_maker: bool,
}

/// Every USB device the computer sees, plus all recognised crash-cart adapters (StarTech first,
/// followed by any Openterface models).
pub fn scan_all() -> (Vec<Found>, Vec<Seen>) {
    let Ok(list) = nusb::list_devices().wait() else { return (Vec::new(), Vec::new()) };
    let list: Vec<nusb::DeviceInfo> = list.collect();
    let ids: Vec<(u16, u16)> = list.iter().map(|d| (d.vendor_id(), d.product_id())).collect();
    let mut found = Vec::new();
    let mut seen = Vec::new();
    for d in list {
        let openterface = crate::openterface::is_part(d.vendor_id(), d.product_id(), &ids);
        let dongle = d.vendor_id() == proto::USB_VENDOR && d.product_id() == proto::USB_PRODUCT;
        let ours = dongle || openterface;
        let same_maker = d.vendor_id() == proto::USB_VENDOR;
        let speed = match d.speed() {
            Some(nusb::Speed::Low) => "low speed",
            Some(nusb::Speed::Full) => "full speed",
            Some(nusb::Speed::High) => "high speed",
            Some(_) => "super speed",
            None => "speed unknown",
        };
        let hubs = d.port_chain().len().saturating_sub(1);
        let place = if hubs == 0 { "plugged in directly".to_string() } else { format!("behind {hubs} hub(s)") };
        let name = [d.manufacturer_string().unwrap_or(""), d.product_string().unwrap_or("")]
            .iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" ");
        seen.push(Seen {
            label: format!("{:04x}:{:04x} {} ({speed}, {place})", d.vendor_id(), d.product_id(),
                if name.is_empty() { "(no name)" } else { &name }),
            ours,
            same_maker,
        });
        if dongle {
            found.push(Found::StarTech(d));
        }
    }
    for opf in crate::openterface::find_all(&ids) {
        found.push(Found::Openterface(opf));
    }
    seen.sort_by_key(|s| (!s.ours, !s.same_maker, s.label.clone()));
    (found, seen)
}

/// Every USB device the computer sees, wherever it is plugged in (directly or behind any
/// number of hubs), plus the first recognised adapter if any is among them.
#[cfg(test)]
pub fn scan() -> (Option<Found>, Vec<Seen>) {
    let (found, seen) = scan_all();
    (found.into_iter().next(), seen)
}

fn gone_kind(e: &TransferError) -> bool {
    matches!(e, TransferError::Disconnected)
}

impl Dongle {
    pub fn open(info: &nusb::DeviceInfo, decoder: Arc<Mutex<TileDecoder>>, wake: Waker) -> Result<Dongle, String> {
        // On Windows, use StarTech's driver when it's on the dongle, so the vendor's app
        // keeps working too; otherwise WinUSB.
        #[cfg(windows)]
        let opened = match crate::usbio::find() {
            Some(path) => open_usbio(path)?,
            None => open_nusb(info)?,
        };
        #[cfg(not(windows))]
        let opened = open_nusb(info)?;
        let Opened { keep: device, pipes, mut out, mut reply, mut video, how } = opened;
        // A dongle unplugged mid-stream can leave its pipes halted.
        out.clear_halt();
        reply.clear_halt();
        video.clear_halt();
        let high_speed = out.max_packet_size() >= 512;

        let (tx, rx) = mpsc::channel::<Vec<u8>>();
        let (etx, events) = mpsc::channel::<DevEvent>();
        let alive = Arc::new(AtomicBool::new(true));
        let fpga_sent = Arc::new(AtomicUsize::new(0));
        let paused = Arc::new(AtomicBool::new(false));
        decoder.lock().unwrap().reset_partial();
        let _ = etx.send(DevEvent::Log(format!(
            "Dongle opened through {how} ({} speed; pipes {pipes}).",
            if high_speed { "high" } else { "full" }
        )));

        let gone = {
            let wake = wake.clone();
            let alive = alive.clone();
            let etx = etx.clone();
            move |why: String| {
                if alive.swap(false, Ordering::SeqCst) {
                    let _ = etx.send(DevEvent::Gone(why));
                    wake();
                }
            }
        };

        // Commands out, one transfer per message, in order.
        {
            let alive = alive.clone();
            let fpga_sent = fpga_sent.clone();
            let gone = gone.clone();
            thread::spawn(move || {
                let _keep = device;
                while alive.load(Ordering::SeqCst) {
                    let Ok(msg) = rx.recv_timeout(Duration::from_millis(250)) else { continue };
                    let is_fpga = msg.first() == Some(&b'f');
                    let mut c = out.transfer_blocking(Buffer::from(msg.clone()), Duration::from_secs(1));
                    if let Err(e) = &c.status {
                        if gone_kind(e) {
                            gone("Disconnected.".into());
                            break;
                        }
                        out.clear_halt();
                        c = out.transfer_blocking(Buffer::from(msg), Duration::from_secs(1));
                    }
                    if c.status.is_ok() && is_fpga {
                        fpga_sent.fetch_add(1, Ordering::SeqCst);
                    }
                }
            });
        }

        // Replies in.
        {
            let wake = wake.clone();
            let alive = alive.clone();
            let etx = etx.clone();
            let gone = gone.clone();
            thread::spawn(move || {
                let mps = reply.max_packet_size().max(64);
                let mut errors = 0u32;
                while alive.load(Ordering::SeqCst) {
                    let c = reply.transfer_blocking(Buffer::new(mps), Duration::from_millis(300));
                    match c.status {
                        Ok(()) => {
                            errors = 0;
                            let n = c.actual_len.min(c.buffer.len());
                            if n >= 1 {
                                let _ = etx.send(DevEvent::Reply(c.buffer[0], c.buffer[1..n].to_vec()));
                                wake();
                            }
                        }
                        Err(TransferError::Cancelled) => {}
                        Err(e) if gone_kind(&e) => {
                            gone("Disconnected.".into());
                            break;
                        }
                        Err(e) => {
                            errors += 1;
                            // The dongle stops answering for a while when the server
                            // powers off or restarts. Give up on this connection and let the
                            // app quietly open it again.
                            if errors > 20 {
                                gone(format!("The dongle stopped answering ({e})."));
                                break;
                            }
                            thread::sleep(Duration::from_millis(100 << errors.min(4)));
                            reply.clear_halt();
                        }
                    }
                }
            });
        }

        // Video in: several reads queued; a failed read is retried, not fatal.
        {
            let alive = alive.clone();
            let etx = etx.clone();
            let tx = tx.clone();
            let paused = paused.clone();
            thread::spawn(move || {
                let mut errors = 0u32;
                let mut last_full = std::time::Instant::now();
                let fill = |video: &mut Pipe<In>| {
                    while video.pending() < VIDEO_QUEUE {
                        video.submit(Buffer::new(VIDEO_READ));
                    }
                };
                fill(&mut video);
                while alive.load(Ordering::SeqCst) {
                    if paused.load(Ordering::SeqCst) {
                        thread::sleep(Duration::from_millis(200));
                        continue;
                    }
                    let Some(c) = video.wait_next_complete(Duration::from_millis(500)) else { continue };
                    match c.status {
                        Ok(()) => {
                            if errors > 0 {
                                errors = 0;
                                decoder.lock().unwrap().reset_partial();
                                let _ = tx.send(vec![b'i']);
                                let _ = etx.send(DevEvent::Log("Picture back.".into()));
                            }
                            let n = c.actual_len.min(c.buffer.len());
                            if n > 0 {
                                                let damaged = decoder.lock().unwrap().feed(&c.buffer[..n]);
                                // Damaged: ask for a whole frame, but not more than twice a second,
                                // or the extra frames themselves would slow the picture down.
                                if damaged && last_full.elapsed() > Duration::from_millis(500) {
                                    last_full = std::time::Instant::now();
                                    let _ = tx.send(vec![b'i']);
                                }
                                wake();
                            }
                            let mut b = c.buffer;
                            b.clear();
                            b.set_requested_len(VIDEO_READ);
                            video.submit(b);
                        }
                        Err(e) if gone_kind(&e) => {
                            gone("Disconnected.".into());
                            break;
                        }
                        Err(e) => {
                            errors += 1;
                            if errors == 1 {
                                let _ = etx.send(DevEvent::Log(format!("Video pipe hiccup ({e}), recovering…")));
                            }
                            if errors > 30 {
                                gone(format!("Video reader stopped: {e}. Unplug the dongle, wait a few seconds and plug it in again."));
                                break;
                            }
                            video.cancel_all();
                            while video.pending() > 0 {
                                if !alive.load(Ordering::SeqCst) {
                                    break;
                                }
                                if video.wait_next_complete(Duration::from_millis(500)).is_none() {
                                    gone(format!("Video reader stopped: {e}. Unplug the dongle, wait a few seconds and plug it in again."));
                                    break;
                                }
                            }
                            if !alive.load(Ordering::SeqCst) {
                                break;
                            }
                            decoder.lock().unwrap().reset_partial();
                            thread::sleep(Duration::from_millis(100 << errors.min(4)));
                            video.clear_halt();
                            fill(&mut video);
                        }
                    }
                }
                video.cancel_all();
                while video.pending() > 0 {
                    if video.wait_next_complete(Duration::from_millis(500)).is_none() {
                        break;
                    }
                }
            });
        }

        Ok(Dongle { tx, events, alive, fpga_sent, high_speed, paused, kind: Kind::StarTech, name: "dongle" })
    }

    /// A link to some other adapter: its own threads take the app's messages from `rx` and
    /// send events back on `etx`; `alive` going false tells them to stop.
    pub fn other(kind: Kind, name: &'static str) -> (Dongle, Receiver<Vec<u8>>, Sender<DevEvent>, Arc<AtomicBool>) {
        let (tx, rx) = mpsc::channel::<Vec<u8>>();
        let (etx, events) = mpsc::channel::<DevEvent>();
        let alive = Arc::new(AtomicBool::new(true));
        let d = Dongle {
            tx,
            events,
            alive: alive.clone(),
            fpga_sent: Arc::new(AtomicUsize::new(0)),
            high_speed: true,
            paused: Arc::new(AtomicBool::new(false)),
            kind,
            name,
        };
        (d, rx, etx, alive)
    }

    pub fn send(&self, msg: Vec<u8>) {
        let _ = self.tx.send(msg);
    }
    /// The queue `send` puts messages on, for a thread of its own (the Windows keyboard hook).
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn sender(&self) -> Sender<Vec<u8>> {
        self.tx.clone()
    }
    pub fn close(&self) {
        self.alive.store(false, Ordering::SeqCst);
    }
}

impl Drop for Dongle {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn scan_lists_devices_without_failing() {
        let (found, seen) = super::scan();
        for s in &seen {
            println!("{}{}", if s.ours { "* " } else { "  " }, s.label);
        }
        println!("adapter present: {}", found.is_some());
    }
}
