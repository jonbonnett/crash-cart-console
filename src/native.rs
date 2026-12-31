//! The few things the app asks the system for directly: the accent colour the person chose,
//! and the standard folder picker (macOS and Windows), plus the Pictures folder on Windows.
//! Elsewhere these return nothing and the app falls back to its own colours and a typed path.

use std::path::{Path, PathBuf};

/// The accent colour from System Settings → Appearance, as sRGB. None when unknown.
#[cfg(target_os = "macos")]
#[cfg_attr(feature = "fluent-preview", allow(dead_code))]
pub fn accent_color() -> Option<[u8; 3]> {
    use objc2_app_kit::{NSColor, NSColorSpace};
    objc2::rc::autoreleasepool(|_| {
        let c = NSColor::controlAccentColor();
        let c = c.colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())?;
        let to8 = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        Some([to8(c.redComponent()), to8(c.greenComponent()), to8(c.blueComponent())])
    })
}

/// Windows: the seven shades Windows makes from the accent colour, lightest first
/// (Light 3, Light 2, Light 1, the accent itself, Dark 1, Dark 2, Dark 3). Fluent uses Dark 1
/// for accent controls in the light theme and Light 2 in the dark theme.
#[cfg(windows)]
pub fn accent_palette() -> Option<[[u8; 3]; 7]> {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_BINARY};
    let key: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Accent\0".encode_utf16().collect();
    let value: Vec<u16> = "AccentPalette\0".encode_utf16().collect();
    let mut data = [0u8; 32];
    let mut len = data.len() as u32;
    let r = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), value.as_ptr(), RRF_RT_REG_BINARY, std::ptr::null_mut(), data.as_mut_ptr().cast(), &mut len)
    };
    if r != 0 || len < 28 {
        return None;
    }
    let mut out = [[0u8; 3]; 7];
    for (i, c) in out.iter_mut().enumerate() {
        *c = [data[i * 4], data[i * 4 + 1], data[i * 4 + 2]];
    }
    Some(out)
}

#[cfg(not(any(target_os = "macos", windows)))]
#[cfg_attr(feature = "fluent-preview", allow(dead_code))]
pub fn accent_color() -> Option<[u8; 3]> {
    None
}

/// Windows: the person's Pictures folder (wherever they've moved it, e.g. into OneDrive).
#[cfg(windows)]
pub fn pictures_folder() -> Option<PathBuf> {
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::{FOLDERID_Pictures, SHGetKnownFolderPath};
    unsafe {
        let mut p: windows_sys::core::PWSTR = std::ptr::null_mut();
        if SHGetKnownFolderPath(&FOLDERID_Pictures, 0, std::ptr::null_mut(), &mut p) != 0 || p.is_null() {
            return None;
        }
        let len = (0..).take_while(|&i| *p.add(i) != 0).count();
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, len));
        CoTaskMemFree(p as *const _);
        Some(PathBuf::from(s))
    }
}

/// Elsewhere: Windows' accent shades aren't known (only the Windows look asks for them).
#[cfg(not(windows))]
#[allow(dead_code)]
pub fn accent_palette() -> Option<[[u8; 3]; 7]> {
    None
}

/// Whether this system has a standard folder picker we can show (the Mac chrome asks; the
/// Windows chrome always has one).
#[cfg_attr(any(windows, feature = "fluent-preview"), allow(dead_code))]
pub const HAS_FOLDER_PICKER: bool = cfg!(any(target_os = "macos", windows));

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

/// Windows: the standard folder picker (File Explorer's "Select Folder" dialog).
#[cfg(windows)]
pub fn choose_folder(message: &str, start: Option<&Path>) -> Option<PathBuf> {
    let mut d = rfd::FileDialog::new().set_title(message);
    if let Some(dir) = start.filter(|d| d.is_dir()) {
        d = d.set_directory(dir);
    }
    d.pick_folder()
}

#[cfg(not(any(target_os = "macos", windows)))]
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
#[cfg_attr(any(windows, feature = "fluent-preview"), allow(dead_code))] // the Mac chrome asks
pub fn symbol_alpha(_name: &str, _point_size: f32, _scale: f32) -> Option<(usize, usize, Vec<u8>)> {
    None
}

/// Whether this system shows real alerts. Elsewhere the app draws its own.
#[cfg_attr(any(windows, feature = "fluent-preview"), allow(dead_code))]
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
#[cfg_attr(any(windows, feature = "fluent-preview"), allow(dead_code))] // the Mac chrome asks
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

/// Windows: Settings → Accessibility → Visual effects: (animation effects off, transparency
/// effects off).
#[cfg(windows)]
pub fn display_accommodations() -> (bool, bool) {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    use windows_sys::Win32::UI::WindowsAndMessaging::{SystemParametersInfoW, SPI_GETCLIENTAREAANIMATION};
    let mut animate: i32 = 1;
    unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&mut animate as *mut i32).cast(), 0) };
    let key: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize\0".encode_utf16().collect();
    let value: Vec<u16> = "EnableTransparency\0".encode_utf16().collect();
    let mut on: u32 = 1;
    let mut len = 4u32;
    let r = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), value.as_ptr(), RRF_RT_REG_DWORD, std::ptr::null_mut(), (&mut on as *mut u32).cast(), &mut len)
    };
    (animate == 0, r == 0 && on == 0)
}

#[cfg(not(any(target_os = "macos", windows)))]
pub fn display_accommodations() -> (bool, bool) {
    (false, false)
}

/// Opens a web URL or system settings deep link (`x-apple.systempreferences:...`) in the OS handler.
pub fn open_url(url: &str) {
    #[cfg(target_os = "macos")]
    {
        use objc2_app_kit::NSWorkspace;
        use objc2_foundation::{NSString, NSURL};
        objc2::rc::autoreleasepool(|_| {
            if let Some(nsurl) = NSURL::URLWithString(&NSString::from_str(url)) {
                let _ = NSWorkspace::sharedWorkspace().openURL(&nsurl);
            }
        });
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        let op: Vec<u16> = "open\0".encode_utf16().collect();
        let target: Vec<u16> = url.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                op.as_ptr(),
                target.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            );
        }
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = std::process::Command::new("xdg-open").arg(url).spawn();
    }
}

/// Reads plain text from the system clipboard (used by one-click "Type Clipboard").
pub fn clipboard_text() -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        let out = std::process::Command::new("pbpaste").output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned()).filter(|s| !s.is_empty())
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
        use windows_sys::Win32::System::Memory::{GlobalLock, GlobalUnlock};
        const CF_UNICODETEXT: u32 = 13;
        unsafe {
            if OpenClipboard(std::ptr::null_mut()) == 0 {
                return None;
            }
            let mut result = None;
            let h = GetClipboardData(CF_UNICODETEXT);
            if !h.is_null() {
                let p = GlobalLock(h) as *const u16;
                if !p.is_null() {
                    let len = (0..).take_while(|&i| *p.add(i) != 0).count();
                    let s = String::from_utf16_lossy(std::slice::from_raw_parts(p, len));
                    if !s.is_empty() {
                        result = Some(s);
                    }
                    GlobalUnlock(h);
                }
            }
            CloseClipboard();
            result
        }
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        for (cmd, args) in [("wl-paste", &["-n"][..]), ("xclip", &["-o", "-selection", "clipboard"][..])] {
            if let Ok(out) = std::process::Command::new(cmd).args(args).output() {
                if out.status.success() {
                    let s = String::from_utf8_lossy(&out.stdout).into_owned();
                    if !s.is_empty() {
                        return Some(s);
                    }
                }
            }
        }
        None
    }
}
