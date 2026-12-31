//! Crash Cart Console: the server's screen in its own window, with the dongle on USB.
//! The same code builds the Mac app and the portable Windows app; the few places they differ
//! are marked with `cfg(windows)` / `cfg(target_os = "macos")`.
//!
//! Usage:
//!   crash-cart-console                 open the console window
//!   --data-dir <folder>                where usbip.fgz / cc.fc5 live (default: search)
//!   --quit-after <seconds>             close by itself after this long (for tests)
//!   --screenshot <file.png>            draw ~120 frames, save the window as PNG, quit

// A Windows release build is a window app: no console window opens behind it.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

// Linux builds (for tests and screenshots) have no camera code, so parts go unused there.
#[cfg_attr(not(any(target_os = "macos", windows, target_os = "linux")), allow(dead_code))]
#[path = "capture/mod.rs"]
mod capture;
mod audio;
mod clip;
mod console;
mod files;
// The Windows keyboard hook's key handling (tested everywhere, used on Windows).
#[cfg_attr(not(windows), allow(dead_code))]
mod keyflow;
mod macmenu;
mod native;
mod ocr;
mod openterface;
mod platform;
mod proto;
// Mac (and Linux): Apple's look. Windows: Fluent 2. Build with `--features fluent-preview` to
// see the Windows look on a Mac.
#[cfg_attr(any(windows, feature = "fluent-preview"), path = "fluent/theme.rs")]
mod theme;
mod update;
mod usbdev;
#[cfg(windows)]
mod winkeys;
#[cfg(windows)]
mod windriver;
#[cfg(windows)]
mod usbio;

use eframe::egui;
use std::path::PathBuf;
use std::time::{Duration, Instant};

struct Args {
    screenshot: Option<PathBuf>,
    data_dir: Option<PathBuf>,
    quit_after: Option<u64>,
}

fn parse_args() -> Args {
    let mut a = Args { screenshot: None, data_dir: None, quit_after: None };
    let mut it = std::env::args().skip(1);
    while let Some(x) = it.next() {
        match x.as_str() {
            "--screenshot" => a.screenshot = it.next().map(PathBuf::from),
            "--data-dir" => a.data_dir = it.next().map(PathBuf::from),
            "--quit-after" | "--serve-seconds" => a.quit_after = it.next().and_then(|v| v.parse().ok()),
            _ => {}
        }
    }
    a
}

/// Save an egui picture as a PNG file.
fn save_png(path: &std::path::Path, img: &egui::ColorImage) -> Result<(), Box<dyn std::error::Error>> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    let bytes: Vec<u8> = img.pixels.iter().flat_map(|p| p.to_srgba_unmultiplied()).collect();
    write_png(path, img.size[0] as u32, img.size[1] as u32, &bytes)
}

/// Write tightly packed RGBA pixels as a PNG file.
fn write_png(path: &std::path::Path, w: u32, h: u32, rgba: &[u8]) -> Result<(), Box<dyn std::error::Error>> {
    let file = std::fs::File::create(path)?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()?.write_image_data(rgba)?;
    Ok(())
}

fn main() -> eframe::Result<()> {
    // The elevated copy started by Settings → Advanced → Install driver.
    #[cfg(windows)]
    if std::env::args().any(|a| a == windriver::INSTALL_ARG) {
        std::process::exit(windriver::install_here() as i32);
    }
    let args = parse_args();
    let data_dir = files::find_data_dir(args.data_dir);
    let quit_at = args.quit_after.map(|s| Instant::now() + Duration::from_secs(s));
    let screenshot = args.screenshot;

    let (saved_size, saved_pos) = if screenshot.is_none() {
        files::saved_window_geometry()
    } else {
        (None, None)
    };
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Crash Cart Console")
        .with_inner_size(saved_size.unwrap_or([1000.0, 700.0]))
        .with_min_inner_size([640.0, 420.0]);
    if let Some(pos) = saved_pos {
        viewport = viewport.with_position(pos);
    }
    // Our own icon for the Dock or taskbar while running (otherwise the toolkit shows its
    // default "e").
    #[cfg(any(windows, feature = "fluent-preview"))]
    let icon_bytes: &[u8] = include_bytes!("../packaging/windows/icon.png");
    #[cfg(not(any(windows, feature = "fluent-preview")))]
    let icon_bytes: &[u8] = include_bytes!("../packaging/macos/icon.png");
    if let Ok(icon) = eframe::icon_data::from_png_bytes(icon_bytes) {
        viewport = viewport.with_icon(icon);
    }
    // A screenshot run opens without taking focus, so it never gets in the way.
    if screenshot.is_some() {
        viewport = viewport.with_active(false);
    }
    #[allow(unused_mut)]
    let mut options = eframe::NativeOptions { viewport, ..Default::default() };
    #[cfg(target_os = "macos")]
    if screenshot.is_some() {
        options.event_loop_builder = Some(Box::new(|b| {
            use winit::platform::macos::EventLoopBuilderExtMacOS;
            b.with_activate_ignoring_other_apps(false);
        }));
    }

    eframe::run_native(
        "Crash Cart Console",
        options,
        Box::new(move |cc| {
            theme::apply_theme(&cc.egui_ctx);
            #[cfg(windows)]
            winkeys::start(&cc.egui_ctx);
            Ok(Box::new(console::Console::new(data_dir, screenshot, quit_at)))
        }),
    )
}
