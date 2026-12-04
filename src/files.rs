//! Where the dongle's support files are, and the few preferences the app remembers
//! (light/dark choice and the support-file folder), kept in one small text file.

use eframe::egui::ThemePreference;
use std::path::{Path, PathBuf};

/// The picture engine the dongle loads every time it starts.
pub const FPGA_FILE: &str = "usbip.fgz";
/// Optional: the firmware image, used to check whether the dongle is up to date.
pub const FIRMWARE_FILE: &str = "cc.fc5";

fn prefs_path() -> Option<PathBuf> {
    let home = PathBuf::from(std::env::var("HOME").ok()?);
    let dir = if cfg!(target_os = "macos") {
        home.join("Library/Application Support/Crash Cart Console")
    } else {
        home.join(".config/crash-cart-console")
    };
    Some(dir.join("settings.txt"))
}

fn read_pref(key: &str) -> Option<String> {
    let text = std::fs::read_to_string(prefs_path()?).ok()?;
    text.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix('=')).map(|v| v.trim().to_string())
}

fn write_pref(key: &str, value: &str) {
    let Some(path) = prefs_path() else { return };
    let old = std::fs::read_to_string(&path).unwrap_or_default();
    let mut lines: Vec<String> = old
        .lines()
        .filter(|l| !l.starts_with(&format!("{key}=")))
        .map(str::to_string)
        .collect();
    lines.push(format!("{key}={value}"));
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(path, lines.join("\n") + "\n");
}

pub fn saved_theme() -> ThemePreference {
    match read_pref("theme").as_deref() {
        Some("light") => ThemePreference::Light,
        Some("dark") => ThemePreference::Dark,
        _ => ThemePreference::System,
    }
}

pub fn save_theme(t: ThemePreference) {
    let v = match t {
        ThemePreference::Light => "light",
        ThemePreference::Dark => "dark",
        ThemePreference::System => "system",
    };
    write_pref("theme", v);
}

/// Picture position (posX, posY) chosen for one screen mode, e.g. "1024x768@60".
pub fn saved_position(mode: &str) -> Option<(i32, i32)> {
    let v = read_pref(&format!("pos_{mode}"))?;
    let (x, y) = v.split_once(',')?;
    Some((x.trim().parse().ok()?, y.trim().parse().ok()?))
}

pub fn save_position(mode: &str, x: i32, y: i32) {
    write_pref(&format!("pos_{mode}"), &format!("{x},{y}"));
}

fn has_fpga(dir: &Path) -> bool {
    dir.join(FPGA_FILE).is_file()
}

/// The support-file folder: the one given on the command line, the one chosen before,
/// or the first usual place that has the files.
pub fn find_data_dir(given: Option<PathBuf>) -> Option<PathBuf> {
    let mut places: Vec<PathBuf> = given.into_iter().collect();
    places.extend(read_pref("data_dir").map(PathBuf::from));
    places.extend(std::env::var("CRASHCART_DATA").ok().map(PathBuf::from));
    places.push(PathBuf::from("/Applications/USB Crash Cart Adapter.app/Contents/Resources/data"));
    if let Ok(home) = std::env::var("HOME") {
        places.push(Path::new(&home).join("Applications/USB Crash Cart Adapter.app/Contents/Resources/data"));
        places.push(Path::new(&home).join(".crashcart"));
    }
    places.into_iter().find(|d| has_fpga(d))
}

/// Use this folder from now on. Returns false when it doesn't hold the picture engine file.
pub fn choose_data_dir(dir: &Path) -> bool {
    if !has_fpga(dir) {
        return false;
    }
    write_pref("data_dir", &dir.display().to_string());
    true
}

/// (picture engine found, firmware found)
pub fn file_state(dir: Option<&Path>) -> (bool, bool) {
    match dir {
        Some(d) => (has_fpga(d), d.join(FIRMWARE_FILE).is_file()),
        None => (false, false),
    }
}
