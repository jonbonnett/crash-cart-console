//! Windows: the Openterface's picture through Media Foundation, the way any Windows app reads a
//! USB camera. Windows has the driver built in (it's a standard USB video device). Media
//! Foundation's own video processor turns whatever the chip sends (MJPEG or YUV) into 32-bit
//! BGRA pixels.

use super::{is_device, CapturePref, Failure, Sink};
use std::sync::atomic::{AtomicBool, Ordering};
use windows::core::{Interface, GUID, PWSTR};
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::{CoInitializeEx, CoTaskMemFree, CoUninitialize, COINIT_MULTITHREADED};

fn gone(what: &str, e: windows::core::Error) -> Failure {
    Failure::Gone(format!("{what}: {}", e.message()))
}

/// A string attribute of a camera (its name or its device path).
unsafe fn text(a: &IMFActivate, key: &GUID) -> String {
    let mut p = PWSTR::null();
    let mut n = 0u32;
    if a.GetAllocatedString(key, &mut p, &mut n).is_err() || p.is_null() {
        return String::new();
    }
    let s = p.to_string().unwrap_or_default();
    CoTaskMemFree(Some(p.0 as *const _));
    s
}

/// The camera that is this Openterface's video chip, and its name.
unsafe fn find(id: (u16, u16)) -> windows::core::Result<Option<(IMFActivate, String)>> {
    let mut attrs: Option<IMFAttributes> = None;
    MFCreateAttributes(&mut attrs, 1)?;
    let attrs = attrs.ok_or_else(windows::core::Error::empty)?;
    attrs.SetGUID(&MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID)?;
    let mut list: *mut Option<IMFActivate> = std::ptr::null_mut();
    let mut count = 0u32;
    MFEnumDeviceSources(&attrs, &mut list, &mut count)?;
    let mut found = None;
    if !list.is_null() {
        for item in std::slice::from_raw_parts_mut(list, count as usize) {
            // Take each one out so it's released either way.
            let Some(a) = item.take() else { continue };
            if found.is_none() {
                let path = text(&a, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK);
                let name = text(&a, &MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME);
                if is_device(&path, &name, id) {
                    found = Some((a, name));
                }
            }
        }
        CoTaskMemFree(Some(list as *const _));
    }
    Ok(found)
}

/// (width, height), frames per second, and subtype label/uncompressed flag of a media type.
unsafe fn format_info(t: &IMFMediaType) -> Option<(u32, u32, f64, &'static str, bool)> {
    let size = t.GetUINT64(&MF_MT_FRAME_SIZE).ok()?;
    let (w, h) = ((size >> 32) as u32, size as u32);
    let rate = t.GetUINT64(&MF_MT_FRAME_RATE).ok().map(|r| {
        let (n, d) = ((r >> 32) as u32, r as u32);
        if d == 0 { 0.0 } else { n as f64 / d as f64 }
    });
    let sub = t.GetGUID(&MF_MT_SUBTYPE).ok();
    let (label, raw) = match sub {
        Some(g) if g == MFVideoFormat_YUY2 => ("YUY2", true),
        Some(g) if g == MFVideoFormat_NV12 => ("NV12", true),
        Some(g) if g == MFVideoFormat_UYVY => ("UYVY", true),
        Some(g) if g == MFVideoFormat_RGB24 => ("RGB24", true),
        Some(g) if g == MFVideoFormat_RGB32 => ("RGB32", true),
        Some(g) if g == MFVideoFormat_MJPG => ("MJPEG", false),
        _ => ("Video", false),
    };
    Some((w, h, rate.unwrap_or(0.0), label, raw))
}

/// Current video dimensions, frame rate and row stride; rejects empty formats so downstream
/// stride math never underflows on `h - 1`.
unsafe fn current_format(reader: &IMFSourceReader, stream: u32) -> Result<(usize, usize, f64, i32), Failure> {
    let current = reader.GetCurrentMediaType(stream).map_err(|e| gone("Media Foundation", e))?;
    let Some((w, h, fps, _, _)) = format_info(&current).filter(|&(w, h, _, _, _)| w > 0 && h > 0) else {
        return Err(Failure::Gone("The KVM-Go reported an empty video format.".into()));
    };
    let (w, h) = (w as usize, h as usize);
    // Uncompressed RGB can be stored bottom-up (a negative stride).
    let stride = current.GetUINT32(&MF_MT_DEFAULT_STRIDE).map(|s| s as i32).unwrap_or((w * 4) as i32);
    Ok((w, h, fps, stride))
}

unsafe fn capture(id: (u16, u16), pref: CapturePref, sink: &Sink, alive: &AtomicBool) -> Result<(), Failure> {
    let Some((activate, name)) = find(id).map_err(|e| gone("Couldn't list the cameras", e))? else {
        return Err(Failure::Gone("The KVM-Go's video isn't showing as a camera yet.".into()));
    };
    let source: IMFMediaSource = activate
        .ActivateObject()
        .map_err(|e| gone("Couldn't open the KVM-Go's video (is another app using it?)", e))?;
    let result = read(&source, name, pref, sink, alive);
    let _ = source.Shutdown();
    let _ = activate.ShutdownObject();
    result
}

unsafe fn read(
    source: &IMFMediaSource,
    name: String,
    pref: CapturePref,
    sink: &Sink,
    alive: &AtomicBool,
) -> Result<(), Failure> {
    let mut attrs: Option<IMFAttributes> = None;
    MFCreateAttributes(&mut attrs, 1).map_err(|e| gone("Media Foundation", e))?;
    let attrs = attrs.ok_or_else(|| Failure::Gone("Media Foundation gave no attributes.".into()))?;
    // Let the reader convert to BGRA itself.
    let _ = attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1);
    let reader = MFCreateSourceReaderFromMediaSource(source, &attrs).map_err(|e| gone("Couldn't read the KVM-Go's video", e))?;
    let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

    // Pick the best native format (up to 1920 x 1600) according to `pref`.
    let mut best: Option<(IMFMediaType, (u8, u32, u32), &'static str)> = None;
    let mut i = 0;
    while let Ok(t) = reader.GetNativeMediaType(stream, i) {
        i += 1;
        let Some((w, h, fps, label, raw)) = format_info(&t) else { continue };
        if w == 0 || h == 0 || w as usize > crate::proto::FB_W || h as usize > crate::proto::FB_H {
            continue;
        }
        let area = w * h;
        let fps_i = (fps * 100.0).round() as u32;
        let key = match pref {
            CapturePref::Auto => (0, area, fps_i),
            CapturePref::Sharp => (u8::from(raw), area, fps_i),
            CapturePref::Smooth => (u8::from(!raw), fps_i, area),
        };
        if best.as_ref().is_none_or(|(_, bk, _)| key > *bk) {
            best = Some((t, key, label));
        }
    }
    if let Some((t, _, label)) = &best {
        let _ = reader.SetCurrentMediaType(stream, None, t);
        sink.state.set_pixel_format(*label);
    }
    let out = MFCreateMediaType().map_err(|e| gone("Media Foundation", e))?;
    out.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).map_err(|e| gone("Media Foundation", e))?;
    out.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32).map_err(|e| gone("Media Foundation", e))?;
    reader
        .SetCurrentMediaType(stream, None, &out)
        .map_err(|e| gone("Windows can't turn the KVM-Go's video into pixels", e))?;
    let (mut w, mut h, mut fps, mut stride) = current_format(&reader, stream)?;
    sink.state.set_format(name.clone(), w as u32, h as u32, fps);

    while alive.load(Ordering::SeqCst) {
        let mut flags = 0u32;
        let mut sample: Option<IMFSample> = None;
        reader
            .ReadSample(stream, 0, None, Some(&mut flags), None, Some(&mut sample))
            .map_err(|_| Failure::Gone("Disconnected.".into()))?;
        if flags & (MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 | MF_SOURCE_READERF_ERROR.0 as u32) != 0 {
            return Err(Failure::Gone("Disconnected.".into()));
        }
        if flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32 != 0 {
            (w, h, fps, stride) = current_format(&reader, stream)?;
            sink.state.set_format(name.clone(), w as u32, h as u32, fps);
        }
        let Some(sample) = sample else { continue };
        let Ok(buf) = sample.ConvertToContiguousBuffer() else { continue };
        if let Ok(b2) = buf.cast::<IMF2DBuffer>() {
            let mut scan0 = std::ptr::null_mut();
            let mut pitch = 0i32;
            if b2.Lock2D(&mut scan0, &mut pitch).is_ok() {
                if !scan0.is_null() && pitch.unsigned_abs() as usize >= w * 4 {
                    let scan0 = scan0 as *const u8;
                    sink.frame(w, h, |y| std::slice::from_raw_parts(scan0.offset(y as isize * pitch as isize), w * 4));
                }
                let _ = b2.Unlock2D();
            }
            continue;
        }
        let mut p = std::ptr::null_mut();
        let mut len = 0u32;
        if buf.Lock(&mut p, None, Some(&mut len)).is_ok() {
            let row = stride.unsigned_abs() as usize;
            if !p.is_null() && row >= w * 4 && len as usize >= row * h {
                let p = p as *const u8;
                // Bottom-up: the top row is the last one in memory.
                let top = if stride < 0 { p.add(row * (h - 1)) } else { p };
                sink.frame(w, h, |y| std::slice::from_raw_parts(top.offset(y as isize * stride as isize), w * 4));
            }
            let _ = buf.Unlock();
        }
    }
    Ok(())
}

pub fn run(id: (u16, u16), pref: CapturePref, sink: &Sink, alive: &AtomicBool) -> Result<(), Failure> {
    unsafe {
        let com = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let result = match MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET) {
            Ok(()) => {
                let r = capture(id, pref, sink, alive);
                let _ = MFShutdown();
                r
            }
            Err(e) => Err(Failure::Stop(format!("Windows' video support (Media Foundation) isn't available: {}", e.message()))),
        };
        if com {
            CoUninitialize();
        }
        result
    }
}
