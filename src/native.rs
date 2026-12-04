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
