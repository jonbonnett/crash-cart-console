//! The few things the app asks macOS for directly: the accent colour chosen in System
//! Settings, and the standard folder picker. On other systems these return nothing and the
//! app falls back to its own colours and a typed path.

use std::path::{Path, PathBuf};

/// The accent colour from System Settings → Appearance, as sRGB. None when unknown.
#[cfg(target_os = "macos")]
pub fn accent_color() -> Option<[u8; 3]> {
    use objc2_app_kit::{NSColor, NSColorSpace};
    objc2::rc::autoreleasepool(|_| {
        let c = NSColor::controlAccentColor();
        let c = c.colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())?;
        let to8 = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        Some([to8(c.redComponent()), to8(c.greenComponent()), to8(c.blueComponent())])
    })
}

#[cfg(not(target_os = "macos"))]
pub fn accent_color() -> Option<[u8; 3]> {
    None
}

/// Whether this system has a standard folder picker we can show.
pub const HAS_FOLDER_PICKER: bool = cfg!(target_os = "macos");

/// Show the standard Open panel for picking one folder. None if cancelled.
#[cfg(target_os = "macos")]
pub fn choose_folder(message: &str, start: Option<&Path>) -> Option<PathBuf> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSModalResponseOK, NSOpenPanel};
    use objc2_foundation::{NSString, NSURL};
    let mtm = MainThreadMarker::new()?;
    objc2::rc::autoreleasepool(|_| {
        let panel = NSOpenPanel::openPanel(mtm);
        panel.setCanChooseDirectories(true);
        panel.setCanChooseFiles(false);
        panel.setAllowsMultipleSelection(false);
        panel.setPrompt(Some(&NSString::from_str("Choose")));
        panel.setMessage(Some(&NSString::from_str(message)));
        if let Some(dir) = start.filter(|d| d.is_dir()) {
            let url = NSURL::fileURLWithPath(&NSString::from_str(&dir.display().to_string()));
            panel.setDirectoryURL(Some(&url));
        }
        if panel.runModal() != NSModalResponseOK {
            return None;
        }
        let path = panel.URL()?.path()?;
        Some(PathBuf::from(path.to_string()))
    })
}

#[cfg(not(target_os = "macos"))]
pub fn choose_folder(_message: &str, _start: Option<&Path>) -> Option<PathBuf> {
    None
}

/// One of the Mac's SF Symbols, drawn at `point_size` × `scale` pixels: (width, height,
/// alpha per pixel). The symbol's colour comes from the caller. None when this Mac doesn't
/// have the symbol (or this isn't a Mac).
#[cfg(target_os = "macos")]
pub fn symbol_alpha(name: &str, point_size: f32, scale: f32) -> Option<(usize, usize, Vec<u8>)> {
    use objc2::rc::Retained;
    use objc2::AllocAnyThread;
    use objc2_app_kit::{
        NSBitmapImageRep, NSCalibratedRGBColorSpace, NSFontWeightRegular, NSGraphicsContext, NSImage, NSImageSymbolConfiguration,
    };
    use objc2_foundation::{NSPoint, NSRect, NSSize, NSString};
    objc2::rc::autoreleasepool(|_| unsafe {
        let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(&NSString::from_str(name), None)?;
        let config = NSImageSymbolConfiguration::configurationWithPointSize_weight(point_size as f64, NSFontWeightRegular);
        let image = image.imageWithSymbolConfiguration(&config)?;
        let size = image.size();
        let w = (size.width * scale as f64).ceil().max(1.0) as isize;
        let h = (size.height * scale as f64).ceil().max(1.0) as isize;
        let rep: Retained<NSBitmapImageRep> = NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(),
            std::ptr::null_mut(),
            w,
            h,
            8,
            4,
            true,
            false,
            NSCalibratedRGBColorSpace,
            0,
            0,
        )?;
        let gc = NSGraphicsContext::graphicsContextWithBitmapImageRep(&rep)?;
        NSGraphicsContext::saveGraphicsState_class();
        NSGraphicsContext::setCurrentContext(Some(&gc));
        image.drawInRect(NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(w as f64, h as f64)));
        gc.flushGraphics();
        NSGraphicsContext::restoreGraphicsState_class();
        let data = rep.bitmapData();
        if data.is_null() {
            return None;
        }
        let row = rep.bytesPerRow() as usize;
        let (w, h) = (w as usize, h as usize);
        let mut alpha = Vec::with_capacity(w * h);
        for y in 0..h {
            for x in 0..w {
                alpha.push(*data.add(y * row + x * 4 + 3));
            }
        }
        Some((w, h, alpha))
    })
}

#[cfg(not(target_os = "macos"))]
pub fn symbol_alpha(_name: &str, _point_size: f32, _scale: f32) -> Option<(usize, usize, Vec<u8>)> {
    None
}

/// Whether this system shows real alerts. Elsewhere the app draws its own.
pub const HAS_ALERTS: bool = cfg!(target_os = "macos");

/// A standard alert with the app's icon, a bold message, details, and buttons from right to
/// left (the first is the default). Returns the index of the button chosen.
#[cfg(target_os = "macos")]
pub fn alert(message: &str, details: &str, buttons: &[&str]) -> Option<usize> {
    use objc2::MainThreadMarker;
    use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn};
    use objc2_foundation::NSString;
    let mtm = MainThreadMarker::new()?;
    objc2::rc::autoreleasepool(|_| {
        let a = NSAlert::new(mtm);
        a.setMessageText(&NSString::from_str(message));
        a.setInformativeText(&NSString::from_str(details));
        for b in buttons {
            a.addButtonWithTitle(&NSString::from_str(b));
        }
        let r = a.runModal();
        usize::try_from(r - NSAlertFirstButtonReturn).ok().filter(|i| *i < buttons.len())
    })
}

#[cfg(not(target_os = "macos"))]
pub fn alert(_message: &str, _details: &str, _buttons: &[&str]) -> Option<usize> {
    None
}

/// System Settings → Accessibility → Display: (Reduce motion, Reduce transparency).
#[cfg(target_os = "macos")]
pub fn display_accommodations() -> (bool, bool) {
    use objc2_app_kit::NSWorkspace;
    objc2::rc::autoreleasepool(|_| {
        let ws = NSWorkspace::sharedWorkspace();
        (ws.accessibilityDisplayShouldReduceMotion(), ws.accessibilityDisplayShouldReduceTransparency())
    })
}

#[cfg(not(target_os = "macos"))]
pub fn display_accommodations() -> (bool, bool) {
    (false, false)
}
