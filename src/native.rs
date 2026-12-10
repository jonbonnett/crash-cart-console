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
