//! Where the dongle's support files are, and the few preferences the app remembers
//! (the support-file folder, picture positions and a few Settings choices), kept in one small
//! text file.

use std::path::{Path, PathBuf};

/// The picture engine the dongle loads every time it starts.
pub const FPGA_FILE: &str = "usbip.fgz";
/// Optional: the firmware image, used to check whether the dongle is up to date.
pub const FIRMWARE_FILE: &str = "cc.fc5";

/// The settings file. Windows: beside the app when it can write there (so the app and its
/// settings travel together on a USB stick), otherwise in %APPDATA%\Crash Cart Console.
#[cfg(windows)]
fn prefs_path() -> Option<PathBuf> {
    static PATH: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    PATH.get_or_init(|| {
        let beside = exe_dir().map(|d| d.join("Crash Cart Console settings.txt"));
        let roaming = std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("Crash Cart Console").join("settings.txt"));
        // Whichever already holds settings wins; a new one goes beside the app if it can.
        if let Some(p) = [&beside, &roaming].into_iter().flatten().find(|p| p.is_file()) {
            return Some(p.clone());
        }
        match beside {
            Some(p) if std::fs::OpenOptions::new().append(true).create(true).open(&p).is_ok() => {
                let _ = std::fs::remove_file(&p); // only checking it can be written
                Some(p)
            }
            _ => roaming,
        }
    })
    .clone()
}

/// The folder the app itself is in.
#[cfg(windows)]
fn exe_dir() -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.parent()?.to_path_buf())
}

#[cfg(not(windows))]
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

fn merge_prefs(old: &str, pairs: &[(&str, &str)]) -> String {
    let mut lines: Vec<String> = old
        .lines()
        .filter(|l| !pairs.iter().any(|(k, _)| l.strip_prefix(k).is_some_and(|rest| rest.starts_with('='))))
        .map(str::to_string)
        .collect();
    for (k, v) in pairs {
        lines.push(format!("{k}={v}"));
    }
    lines.join("\n") + "\n"
}

fn write_prefs(pairs: &[(&str, &str)]) {
    let Some(path) = prefs_path() else { return };
    let old = std::fs::read_to_string(&path).unwrap_or_default();
    let updated = merge_prefs(&old, pairs);
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(path, updated);
}

fn write_pref(key: &str, value: &str) {
    write_prefs(&[(key, value)]);
}

/// A remembered setting, if there is one and it reads back as a `T`.
pub fn saved<T: std::str::FromStr>(key: &str) -> Option<T> {
    read_pref(key)?.parse().ok()
}

/// Remember several settings in one file write.
pub fn save_many(pairs: &[(&str, String)]) {
    let refs: Vec<(&str, &str)> = pairs.iter().map(|(k, v)| (*k, v.as_str())).collect();
    write_prefs(&refs);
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

/// Last remembered window `(inner_size, outer_position)`.
pub fn saved_window_geometry() -> (Option<[f32; 2]>, Option<[f32; 2]>) {
    let size = read_pref("win_size").and_then(|s| {
        let (w, h) = s.split_once(',')?;
        let w: f32 = w.trim().parse().ok()?;
        let h: f32 = h.trim().parse().ok()?;
        (w >= 640.0 && h >= 420.0 && w <= 7680.0 && h <= 4320.0).then_some([w, h])
    });
    let pos = read_pref("win_pos").and_then(|s| {
        let (x, y) = s.split_once(',')?;
        let x: f32 = x.trim().parse().ok()?;
        let y: f32 = y.trim().parse().ok()?;
        ((-4000.0..=8000.0).contains(&x) && (-4000.0..=4000.0).contains(&y)).then_some([x, y])
    });
    (size, pos)
}

pub fn save_window_geometry(size: [f32; 2], pos: Option<[f32; 2]>) {
    let mut pairs = vec![("win_size", format!("{:.0},{:.0}", size[0], size[1]))];
    if let Some([x, y]) = pos {
        pairs.push(("win_pos", format!("{:.0},{:.0}", x, y)));
    }
    save_many(&pairs);
}

/// Default crash-cart command snippets shown before the user customizes their list.
pub fn default_snippets() -> Vec<(String, String)> {
    vec![
        ("IP addresses".into(), "ip -br a\n".into()),
        ("Boot errors".into(), "journalctl -xb -p err\n".into()),
        ("Disk usage".into(), "df -h\n".into()),
        ("Failed services".into(), "systemctl --failed\n".into()),
    ]
}

fn escape_snippet(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('\t', "\\t")
        .replace('|', "\\p")
}

fn unescape_snippet(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some('p') => out.push('|'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

pub fn saved_snippets() -> Vec<(String, String)> {
    let Some(raw) = read_pref("snippets") else {
        return default_snippets();
    };
    if raw.is_empty() {
        return Vec::new();
    }
    raw.split(";;")
        .filter_map(|entry| {
            let (name, text) = entry.split_once('|')?;
            Some((unescape_snippet(name), unescape_snippet(text)))
        })
        .collect()
}

pub fn save_snippets(items: &[(String, String)]) {
    let encoded = items
        .iter()
        .map(|(n, t)| format!("{}|{}", escape_snippet(n), escape_snippet(t)))
        .collect::<Vec<_>>()
        .join(";;");
    write_pref("snippets", &encoded);
}

fn has_fpga(dir: &Path) -> bool {
    dir.join(FPGA_FILE).is_file()
}

/// The support-file folder: the one given on the command line, the one chosen before,
/// or the first usual place that has the files.
#[allow(clippy::needless_return)] // each system returns from its own block
pub fn find_data_dir(given: Option<PathBuf>) -> Option<PathBuf> {
    let mut places: Vec<PathBuf> = given.into_iter().collect();
    places.extend(read_pref("data_dir").map(PathBuf::from));
    places.extend(std::env::var("CRASHCART_DATA").ok().map(PathBuf::from));
    #[cfg(windows)]
    {
        // Portable: the files can sit beside the app, or in a "data" folder beside it.
        if let Some(dir) = exe_dir() {
            places.push(dir.join("data"));
            places.push(dir.clone());
        }
        if let Some(found) = places.iter().find(|d| has_fpga(d)) {
            return Some(found.clone());
        }
        // The vendor's own Windows app, wherever it was installed under Program Files.
        return vendor_app_folders().into_iter().find_map(|d| find_fpga_under(&d, 3));
    }
    #[cfg(not(windows))]
    {
        places.push(PathBuf::from("/Applications/USB Crash Cart Adapter.app/Contents/Resources/data"));
        if let Ok(home) = std::env::var("HOME") {
            places.push(Path::new(&home).join("Applications/USB Crash Cart Adapter.app/Contents/Resources/data"));
            places.push(Path::new(&home).join(".crashcart"));
        }
        places.into_iter().find(|d| has_fpga(d))
    }
}

/// Folders under Program Files whose name suggests the vendor's crash cart app.
#[cfg(windows)]
fn vendor_app_folders() -> Vec<PathBuf> {
    let mut out = Vec::new();
    for var in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
        let Some(root) = std::env::var_os(var).map(PathBuf::from) else { continue };
        let Ok(entries) = std::fs::read_dir(&root) else { continue };
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_lowercase();
            if name.contains("crash cart") || name.contains("crashcart") || name.contains("startech") {
                out.push(e.path());
            }
        }
    }
    out
}

/// The first folder at most `depth` levels down that holds the picture engine file.
#[cfg(windows)]
fn find_fpga_under(dir: &Path, depth: u32) -> Option<PathBuf> {
    if has_fpga(dir) {
        return Some(dir.to_path_buf());
    }
    if depth == 0 {
        return None;
    }
    std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .find_map(|e| find_fpga_under(&e.path(), depth - 1))
}

/// Where snapshots are saved: the Desktop on a Mac, the Pictures folder on Windows (where
/// Windows keeps screenshots too).
pub fn snapshot_dir() -> PathBuf {
    #[cfg(windows)]
    if let Some(p) = crate::native::pictures_folder() {
        return p;
    }
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from);
    let sub = if cfg!(windows) { "Pictures" } else { "Desktop" };
    home.map(|h| h.join(sub)).unwrap_or_else(|| PathBuf::from("."))
}

/// A new snapshot file named with the local date and time, the way the Mac names screenshots:
/// "Snapshot 2026-12-16 at 14.45.12.png". Dots stand in for colons, which Windows doesn't allow
/// in file names. A second snapshot in the same second gets " (2)", " (3)" and so on.
pub fn snapshot_path() -> PathBuf {
    let dir = snapshot_dir();
    let stamp = chrono::Local::now().format("%Y-%m-%d at %H.%M.%S");
    let mut path = dir.join(format!("Snapshot {stamp}.png"));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("Snapshot {stamp} ({n}).png"));
        n += 1;
    }
    path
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_prefs_replaces_updated_keys_and_keeps_others() {
        let old = "data_dir=/opt/cart\nmouse_hz=60\npos_1024x768@60=1,-2\n";
        let merged = merge_prefs(old, &[("mouse_hz", "250"), ("swap_buttons", "true")]);
        assert_eq!(
            merged,
            "data_dir=/opt/cart\npos_1024x768@60=1,-2\nmouse_hz=250\nswap_buttons=true\n"
        );
    }
}
