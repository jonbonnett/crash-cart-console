//! Lossless animated PNG (APNG) clip recording and rolling 15-second boot-capture buffer,
//! built on the existing `png` crate with zero extra dependencies.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Frame capture rate for clips (2 fps = 500 ms per frame: crisp for POST/BIOS/console logs
/// while keeping RAM and file sizes small).
const FRAME_INTERVAL: Duration = Duration::from_millis(500);
/// Rolling boot-capture window: 30 frames at 2 fps = 15 seconds.
const ROLLING_MAX_FRAMES: usize = 30;
/// Manual recording cap: 180 frames at 2 fps = 90 seconds.
const RECORD_MAX_FRAMES: usize = 180;

#[derive(Clone)]
pub struct ClipFrame {
    pub w: u32,
    pub h: u32,
    pub rgba: Vec<u8>,
}

#[derive(Default)]
pub struct Recorder {
    pub recording: bool,
    pub rolling_enabled: bool,
    rec_frames: Vec<ClipFrame>,
    rolling_frames: VecDeque<ClipFrame>,
    last_sample: Option<Instant>,
    started_at: Option<Instant>,
}

impl Recorder {
    pub fn start_recording(&mut self) {
        self.rec_frames.clear();
        self.recording = true;
        self.started_at = Some(Instant::now());
        self.last_sample = None;
    }

    pub fn stop_recording(&mut self) -> Vec<ClipFrame> {
        self.recording = false;
        self.started_at = None;
        std::mem::take(&mut self.rec_frames)
    }

    pub fn elapsed_secs(&self) -> u64 {
        self.started_at.map_or(0, |t| t.elapsed().as_secs())
    }

    pub fn rolling_count(&self) -> usize {
        self.rolling_frames.len()
    }

    pub fn take_rolling(&self) -> Vec<ClipFrame> {
        self.rolling_frames.iter().cloned().collect()
    }

    pub fn clear(&mut self) {
        self.recording = false;
        self.started_at = None;
        self.rec_frames.clear();
        self.rolling_frames.clear();
        self.last_sample = None;
    }

    /// Samples one frame from the RGBA framebuffer (`stride_px` pixels wide) if recording or
    /// rolling capture is active and `FRAME_INTERVAL` has elapsed.
    pub fn maybe_sample(&mut self, rgba: &[u8], stride_px: usize, w: usize, h: usize) {
        if (!self.recording && !self.rolling_enabled) || w == 0 || h == 0 {
            return;
        }
        if self.last_sample.is_some_and(|t| t.elapsed() < FRAME_INTERVAL) {
            return;
        }
        self.last_sample = Some(Instant::now());
        let frame = capture_frame(rgba, stride_px, w, h);
        if self.rolling_enabled {
            if self.rolling_frames.len() >= ROLLING_MAX_FRAMES {
                self.rolling_frames.pop_front();
            }
            self.rolling_frames.push_back(frame.clone());
        }
        if self.recording && self.rec_frames.len() < RECORD_MAX_FRAMES {
            self.rec_frames.push(frame);
        }
    }
}

/// Copies the active `w × h` region out of the framebuffer; downscales by 2× only when wider
/// than 1280 px so 1080p clips stay fast and lightweight while BIOS/VGA text stays 1:1.
fn capture_frame(rgba: &[u8], stride_px: usize, w: usize, h: usize) -> ClipFrame {
    let step = if w > 1280 { 2 } else { 1 };
    let (ow, oh) = ((w / step).max(1), (h / step).max(1));
    let mut out = Vec::with_capacity(ow * oh * 4);
    for y in 0..oh {
        let sy = y * step;
        let row_off = sy * stride_px * 4;
        if step == 1 {
            out.extend_from_slice(&rgba[row_off..row_off + ow * 4]);
        } else {
            for x in 0..ow {
                let i = row_off + x * step * 4;
                out.extend_from_slice(&rgba[i..i + 4]);
            }
        }
    }
    ClipFrame { w: ow as u32, h: oh as u32, rgba: out }
}

/// Writes `frames` as a lossless animated PNG (APNG) file at 2 fps. If frame sizes changed
/// mid-clip (e.g. BIOS → OS resolution switch), frames are centered/padded into the maximum
/// canvas size so every frame is preserved.
pub fn write_apng(path: &Path, frames: &[ClipFrame]) -> Result<(), String> {
    if frames.is_empty() {
        return Err("No frames were captured.".into());
    }
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let max_w = frames.iter().map(|f| f.w).max().unwrap_or(1);
    let max_h = frames.iter().map(|f| f.h).max().unwrap_or(1);
    let file = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), max_w, max_h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_compression(png::Compression::Fast);
    if frames.len() > 1 {
        enc.set_animated(frames.len() as u32, 0).map_err(|e| e.to_string())?;
        enc.set_frame_delay(1, 2).map_err(|e| e.to_string())?;
    }
    let mut writer = enc.write_header().map_err(|e| e.to_string())?;
    let mut canvas = Vec::new();
    for f in frames {
        if f.w == max_w && f.h == max_h {
            writer.write_image_data(&f.rgba).map_err(|e| e.to_string())?;
        } else {
            canvas.clear();
            canvas.resize((max_w * max_h * 4) as usize, 0);
            for i in (3..canvas.len()).step_by(4) {
                canvas[i] = 255;
            }
            let ox = ((max_w - f.w) / 2) as usize;
            let oy = ((max_h - f.h) / 2) as usize;
            for y in 0..f.h as usize {
                let src = &f.rgba[y * f.w as usize * 4..(y + 1) * f.w as usize * 4];
                let dst_off = ((oy + y) * max_w as usize + ox) * 4;
                canvas[dst_off..dst_off + src.len()].copy_from_slice(src);
            }
            writer.write_image_data(&canvas).map_err(|e| e.to_string())?;
        }
    }
    writer.finish().map_err(|e| e.to_string())?;
    Ok(())
}

/// Destination path for a saved clip, beside snapshots (`Clip 2026-12-30 at 21.30.00.png`).
pub fn clip_path(prefix: &str) -> PathBuf {
    let dir = crate::files::snapshot_dir();
    let stamp = chrono::Local::now().format("%Y-%m-%d at %H.%M.%S");
    let mut path = dir.join(format!("{prefix} {stamp}.png"));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("{prefix} {stamp} ({n}).png"));
        n += 1;
    }
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_valid_apng_across_resolution_changes() {
        let f1 = ClipFrame { w: 4, h: 4, rgba: vec![200u8; 4 * 4 * 4] };
        let f2 = ClipFrame { w: 8, h: 6, rgba: vec![100u8; 8 * 6 * 4] };
        let path = std::env::temp_dir().join("crash_cart_test_clip.png");
        write_apng(&path, &[f1, f2]).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
        assert!(bytes.windows(4).any(|w| w == b"acTL"), "APNG animation control chunk present");
        assert!(bytes.windows(4).any(|w| w == b"fcTL"), "APNG frame control chunk present");
    }
}
