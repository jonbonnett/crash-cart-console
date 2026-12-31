//! Mac: the Openterface's picture through AVFoundation, the way any Mac app reads a USB camera.
//! The first time, macOS asks the user whether Crash Cart Console may use the camera (the
//! Openterface counts as one); the app's Info.plist says why it asks.

use super::{is_device, CapturePref, Failure, Sink};
use block2::RcBlock;
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, ProtocolObject};
use objc2::{define_class, msg_send, AllocAnyThread, DefinedClass};
use objc2_av_foundation::{
    AVAuthorizationStatus, AVCaptureConnection, AVCaptureDevice, AVCaptureDeviceFormat, AVCaptureDeviceInput,
    AVCaptureOutput, AVCaptureSession, AVCaptureVideoDataOutput, AVCaptureVideoDataOutputSampleBufferDelegate,
    AVFrameRateRange, AVMediaTypeVideo,
};
use objc2_core_media::{CMFormatDescriptionGetMediaSubType, CMSampleBuffer, CMVideoFormatDescriptionGetDimensions};
use objc2_core_video::{
    CVPixelBufferGetBaseAddress, CVPixelBufferGetBytesPerRow, CVPixelBufferGetHeight, CVPixelBufferGetWidth,
    CVPixelBufferLockBaseAddress, CVPixelBufferLockFlags, CVPixelBufferUnlockBaseAddress,
};
use objc2_foundation::{NSDictionary, NSNumber, NSObject, NSObjectProtocol, NSString};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// 'BGRA': 32-bit pixels, blue first, the order `Sink::frame` takes.
const BGRA: u32 = u32::from_be_bytes(*b"BGRA");

pub struct Ivars {
    sink: SinkRef,
}

/// The sink, shared with AVFoundation's frame queue for as long as the session runs.
pub struct SinkRef(*const Sink);
// SAFETY: `run` keeps the `Sink` alive, and its fields are thread-safe, until the session has
// stopped and no more frames can come.
unsafe impl Send for SinkRef {}
unsafe impl Sync for SinkRef {}

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and FrameSink doesn't implement Drop.
    #[unsafe(super(NSObject))]
    #[name = "CrashCartConsoleFrameSink"]
    #[ivars = Ivars]
    struct FrameSink;

    unsafe impl NSObjectProtocol for FrameSink {}

    unsafe impl AVCaptureVideoDataOutputSampleBufferDelegate for FrameSink {
        #[unsafe(method(captureOutput:didOutputSampleBuffer:fromConnection:))]
        fn did_output(&self, _output: &AVCaptureOutput, sample: &CMSampleBuffer, _connection: &AVCaptureConnection) {
            // SAFETY: see SinkRef.
            let sink = unsafe { &*self.ivars().sink.0 };
            take_sample(sink, sample);
        }
    }
);

impl FrameSink {
    fn new(sink: &Sink) -> Retained<Self> {
        let this = Self::alloc().set_ivars(Ivars { sink: SinkRef(sink as *const Sink) });
        unsafe { msg_send![super(this), init] }
    }
}

/// Copies one frame's pixels out of AVFoundation's buffer.
fn take_sample(sink: &Sink, sample: &CMSampleBuffer) {
    let Some(img) = (unsafe { sample.image_buffer() }) else { return };
    if unsafe { CVPixelBufferLockBaseAddress(&img, CVPixelBufferLockFlags::ReadOnly) } != 0 {
        return;
    }
    let base = CVPixelBufferGetBaseAddress(&img) as *const u8;
    let (w, h, stride) = (CVPixelBufferGetWidth(&img), CVPixelBufferGetHeight(&img), CVPixelBufferGetBytesPerRow(&img));
    if !base.is_null() && w > 0 && h > 0 && stride >= w * 4 {
        // SAFETY: the buffer is locked and holds `h` rows of `stride` bytes.
        let data = unsafe { std::slice::from_raw_parts(base, stride * h) };
        sink.frame(w, h, |y| &data[y * stride..y * stride + w * 4]);
    }
    unsafe { CVPixelBufferUnlockBaseAddress(&img, CVPixelBufferLockFlags::ReadOnly) };
}

/// Asks for camera permission if it hasn't been given or refused yet. Waits for the answer,
/// stopping early if `alive` goes false.
fn permission(alive: &AtomicBool) -> Result<(), Failure> {
    let video = unsafe { AVMediaTypeVideo }.ok_or_else(|| Failure::Stop("This Mac has no video support.".into()))?;
    let refused = || {
        Failure::Stop(
            "Crash Cart Console isn't allowed to read the KVM-Go's picture.\nmacOS counts it as a camera: allow it in System Settings → Privacy & Security → Camera,\nthen click Connect."
                .into(),
        )
    };
    match unsafe { AVCaptureDevice::authorizationStatusForMediaType(video) } {
        AVAuthorizationStatus::Authorized => Ok(()),
        AVAuthorizationStatus::NotDetermined => {
            let (tx, rx) = std::sync::mpsc::channel();
            let block = RcBlock::new(move |granted: Bool| {
                let _ = tx.send(granted.as_bool());
            });
            unsafe { AVCaptureDevice::requestAccessForMediaType_completionHandler(video, &block) };
            let until = std::time::Instant::now() + Duration::from_secs(600);
            loop {
                if !alive.load(Ordering::SeqCst) {
                    return Ok(());
                }
                match rx.recv_timeout(Duration::from_millis(200)) {
                    Ok(true) => return Ok(()),
                    Ok(false) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return Err(refused()),
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) if std::time::Instant::now() >= until => return Err(refused()),
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                }
            }
        }
        _ => Err(refused()),
    }
}

/// The camera that is this Openterface's video chip.
#[allow(deprecated)] // devicesWithMediaType: the simplest way that also lists USB cameras
fn find(id: (u16, u16)) -> Option<Retained<AVCaptureDevice>> {
    let video = unsafe { AVMediaTypeVideo }?;
    let devices = unsafe { AVCaptureDevice::devicesWithMediaType(video) };
    devices.iter().find(|d| {
        let (model, name) = unsafe { (d.modelID().to_string(), d.localizedName().to_string()) };
        is_device(&model, &name, id)
    })
}

type Choice = (Retained<AVCaptureDeviceFormat>, Retained<AVFrameRateRange>, u32, u32, &'static str);

fn subtype_info(fourcc: u32) -> (&'static str, bool) {
    match &fourcc.to_be_bytes() {
        b"yuvs" => ("YUY2", true),
        b"2vuy" => ("UYVY", true),
        b"420v" | b"420f" => ("NV12", true),
        b"BGRA" => ("BGRA", true),
        b"dmb1" | b"jpeg" => ("MJPEG", false),
        _ => ("Video", false),
    }
}

/// The best capture format (up to 1920 x 1600) according to `pref`.
fn best_format(device: &AVCaptureDevice, pref: CapturePref) -> Option<Choice> {
    let mut best: Option<(Choice, (u8, u32, u32))> = None;
    for f in unsafe { device.formats() }.iter() {
        let desc = unsafe { f.formatDescription() };
        let dims = unsafe { CMVideoFormatDescriptionGetDimensions(&desc) };
        let (w, h) = (dims.width.max(0) as u32, dims.height.max(0) as u32);
        if w == 0 || h == 0 || w as usize > crate::proto::FB_W || h as usize > crate::proto::FB_H {
            continue;
        }
        let Some(range) = unsafe { f.videoSupportedFrameRateRanges() }
            .iter()
            .max_by(|a, b| unsafe { a.maxFrameRate().total_cmp(&b.maxFrameRate()) })
        else {
            continue;
        };
        let fps = unsafe { range.maxFrameRate() };
        let (label, raw) = subtype_info(unsafe { CMFormatDescriptionGetMediaSubType(&desc) });
        let area = w * h;
        let fps_i = (fps * 100.0).round() as u32;
        let key = match pref {
            CapturePref::Auto => (0, area, fps_i),
            CapturePref::Sharp => (u8::from(raw), area, fps_i),
            CapturePref::Smooth => (u8::from(!raw), fps_i, area),
        };
        if best.as_ref().is_none_or(|(_, bk)| key > *bk) {
            best = Some(((f, range, w, h, label), key));
        }
    }
    best.map(|(c, _)| c)
}

pub fn run(id: (u16, u16), pref: CapturePref, sink: &Sink, alive: &AtomicBool) -> Result<(), Failure> {
    permission(alive)?;
    if !alive.load(Ordering::SeqCst) {
        return Ok(());
    }
    let Some(device) = find(id) else {
        return Err(Failure::Gone("The KVM-Go's video isn't showing as a camera yet.".into()));
    };
    let name = unsafe { device.localizedName() }.to_string();
    let input = unsafe { AVCaptureDeviceInput::deviceInputWithDevice_error(&device) }
        .map_err(|e| Failure::Gone(format!("Couldn't open the KVM-Go's video: {}", e.localizedDescription())))?;
    let session = unsafe { AVCaptureSession::new() };
    let output = unsafe { AVCaptureVideoDataOutput::new() };
    let delegate = FrameSink::new(sink);
    let queue = DispatchQueue::new("crash-cart-console.video", None);
    unsafe {
        session.beginConfiguration();
        if !session.canAddInput(&input) {
            session.commitConfiguration();
            return Err(Failure::Gone("The KVM-Go's video is in use by another app. Quit it and try again.".into()));
        }
        session.addInput(&input);
        output.setAlwaysDiscardsLateVideoFrames(true);
        let key = NSString::from_str("PixelFormatType"); // kCVPixelBufferPixelFormatTypeKey
        let value = NSNumber::new_u32(BGRA);
        let value: &AnyObject = value.as_ref();
        let settings = NSDictionary::<NSString, AnyObject>::from_slices(&[&*key], &[value]);
        output.setVideoSettings(Some(&settings));
        output.setSampleBufferDelegate_queue(Some(ProtocolObject::from_ref(&*delegate)), Some(&queue));
        if !session.canAddOutput(&output) {
            output.setSampleBufferDelegate_queue(None, None);
            session.commitConfiguration();
            return Err(Failure::Gone("Couldn't attach the KVM-Go's video output.".into()));
        }
        session.addOutput(&output);
        // After adding the input, so the session doesn't put its own preset back.
        let mut size = (0, 0, 0.0);
        if let Some((format, range, w, h, label)) = best_format(&device, pref) {
            if device.lockForConfiguration().is_ok() {
                device.setActiveFormat(&format);
                device.setActiveVideoMinFrameDuration(range.minFrameDuration());
                device.unlockForConfiguration();
                size = (w, h, range.maxFrameRate());
                sink.state.set_pixel_format(label);
            }
        }
        session.commitConfiguration();
        sink.state.set_format(name, size.0, size.1, size.2);
        session.startRunning();
    }
    let mut result = Ok(());
    while alive.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(200));
        if !unsafe { device.isConnected() } {
            result = Err(Failure::Gone("Disconnected.".into()));
            break;
        }
    }
    unsafe {
        output.setSampleBufferDelegate_queue(None, None);
        session.stopRunning();
    }
    // Let a frame that was already being handed over finish before `sink` goes away.
    queue.exec_sync(|| {});
    result
}
