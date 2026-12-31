//! Optional Openterface HDMI/DP USB audio monitoring (muted by default).
//! Uses built-in OS audio APIs with zero external crates:
//! - Windows: `winmm.dll` (`waveIn` → `waveOut` low-latency PCM pass-through)
//! - macOS: `AVCaptureSession` + `AVCaptureAudioPreviewOutput`

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;

/// Live audio monitoring session for an Openterface capture adapter.
pub struct AudioMonitor {
    alive: Arc<AtomicBool>,
    volume_milli: Arc<AtomicU32>,
    pub device_name: String,
}

impl AudioMonitor {
    /// Starts monitoring audio from the Openterface USB audio input device.
    pub fn start(video_id: (u16, u16), volume: f32) -> Result<Self, String> {
        let alive = Arc::new(AtomicBool::new(true));
        let volume_milli = Arc::new(AtomicU32::new((volume.clamp(0.0, 1.0) * 1000.0).round() as u32));
        let device_name = platform::start(video_id, alive.clone(), volume_milli.clone())?;
        Ok(Self { alive, volume_milli, device_name })
    }

    pub fn set_volume(&self, volume: f32) {
        self.volume_milli
            .store((volume.clamp(0.0, 1.0) * 1000.0).round() as u32, Ordering::Relaxed);
    }

    pub fn stop(&self) {
        self.alive.store(false, Ordering::SeqCst);
    }
}

impl Drop for AudioMonitor {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Whether an audio input device name looks like an Openterface / MacroSilicon USB capture card.
#[cfg_attr(not(any(target_os = "macos", windows, test)), allow(dead_code))]
pub(crate) fn is_openterface_audio(name: &str, id_text: &str, video_id: (u16, u16)) -> bool {
    if !id_text.is_empty() && crate::capture::is_device(id_text, name, video_id) {
        return true;
    }
    let n = name.to_ascii_lowercase();
    ["openterface", "kvm-go", "ms2130", "ms2109", "macrosilicon", "digital audio interface"]
        .iter()
        .any(|k| n.contains(k))
}

#[cfg(target_os = "macos")]
mod platform {
    use super::is_openterface_audio;
    use objc2_av_foundation::{
        AVCaptureAudioPreviewOutput, AVCaptureDevice, AVCaptureDeviceInput, AVCaptureSession, AVMediaTypeAudio,
    };
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::sync::Arc;
    use std::thread;
    use std::time::Duration;

    #[allow(deprecated)]
    pub fn start(
        video_id: (u16, u16),
        alive: Arc<AtomicBool>,
        volume_milli: Arc<AtomicU32>,
    ) -> Result<String, String> {
        let audio_type = unsafe { AVMediaTypeAudio }.ok_or_else(|| "macOS audio capture is unavailable.".to_string())?;
        let devices = unsafe { AVCaptureDevice::devicesWithMediaType(audio_type) };
        let Some(dev) = devices.iter().find(|d| {
            let (model, name) = unsafe { (d.modelID().to_string(), d.localizedName().to_string()) };
            is_openterface_audio(&name, &model, video_id)
        }) else {
            return Err("No Openterface USB audio input was found (HDMI/DP KVM-Go required).".into());
        };
        let dev_name = unsafe { dev.localizedName() }.to_string();
        let unique_id = unsafe { dev.uniqueID() }.to_string();
        thread::spawn(move || {
            let Some(dev) = (unsafe { AVCaptureDevice::deviceWithUniqueID(&objc2_foundation::NSString::from_str(&unique_id)) }) else {
                return;
            };
            let Ok(input) = (unsafe { AVCaptureDeviceInput::deviceInputWithDevice_error(&dev) }) else { return };
            let session = unsafe { AVCaptureSession::new() };
            let output = unsafe { AVCaptureAudioPreviewOutput::new() };
            unsafe {
                session.beginConfiguration();
                if !session.canAddInput(&input) || !session.canAddOutput(&output) {
                    session.commitConfiguration();
                    return;
                }
                session.addInput(&input);
                session.addOutput(&output);
                output.setVolume(volume_milli.load(Ordering::Relaxed) as f32 / 1000.0);
                session.commitConfiguration();
                session.startRunning();
            }
            while alive.load(Ordering::SeqCst) {
                let vol = volume_milli.load(Ordering::Relaxed) as f32 / 1000.0;
                unsafe { output.setVolume(vol) };
                thread::sleep(Duration::from_millis(50));
            }
            unsafe { session.stopRunning() };
        });
        Ok(dev_name)
    }
}

#[cfg(windows)]
mod platform {
    use super::is_openterface_audio;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::sync::Arc;
    use std::thread;
    use std::time::Duration;
    use windows_sys::Win32::Media::Audio::{
        waveInAddBuffer, waveInClose, waveInGetDevCapsW, waveInGetNumDevs, waveInOpen, waveInPrepareHeader,
        waveInReset, waveInStart, waveInUnprepareHeader, waveOutClose, waveOutOpen, waveOutPrepareHeader,
        waveOutReset, waveOutUnprepareHeader, waveOutWrite, CALLBACK_NULL, HWAVEIN, HWAVEOUT, WAVEFORMATEX,
        WAVEHDR, WAVEINCAPSW, WAVE_FORMAT_PCM, WAVE_MAPPER, WHDR_DONE,
    };

    fn find_device(video_id: (u16, u16)) -> Option<(u32, String)> {
        let n = unsafe { waveInGetNumDevs() };
        for id in 0..n {
            let mut caps: WAVEINCAPSW = unsafe { std::mem::zeroed() };
            if unsafe { waveInGetDevCapsW(id as usize, &mut caps, std::mem::size_of::<WAVEINCAPSW>() as u32) } != 0 {
                continue;
            }
            let pname = caps.szPname;
            let len = pname.iter().position(|&c| c == 0).unwrap_or(pname.len());
            let name = String::from_utf16_lossy(&pname[..len]);
            if is_openterface_audio(&name, "", video_id) {
                return Some((id, name));
            }
        }
        None
    }

    pub fn start(
        video_id: (u16, u16),
        alive: Arc<AtomicBool>,
        volume_milli: Arc<AtomicU32>,
    ) -> Result<String, String> {
        let Some((dev_id, dev_name)) = find_device(video_id) else {
            return Err("No Openterface USB audio input was found (HDMI/DP KVM-Go required).".into());
        };
        thread::spawn(move || unsafe {
            let fmt = WAVEFORMATEX {
                wFormatTag: WAVE_FORMAT_PCM as u16,
                nChannels: 2,
                nSamplesPerSec: 48_000,
                nAvgBytesPerSec: 48_000 * 4,
                nBlockAlign: 4,
                wBitsPerSample: 16,
                cbSize: 0,
            };
            let mut h_in: HWAVEIN = std::ptr::null_mut();
            let mut h_out: HWAVEOUT = std::ptr::null_mut();
            if waveInOpen(&mut h_in, dev_id, &fmt, 0, 0, CALLBACK_NULL) != 0 {
                return;
            }
            if waveOutOpen(&mut h_out, WAVE_MAPPER, &fmt, 0, 0, CALLBACK_NULL) != 0 {
                waveInClose(h_in);
                return;
            }

            const BUFS: usize = 4;
            const CHUNK_BYTES: usize = 48_000 * 4 / 50; // 20 ms stereo 16-bit PCM
            let mut in_data: Vec<Vec<u8>> = (0..BUFS).map(|_| vec![0u8; CHUNK_BYTES]).collect();
            let mut out_data: Vec<Vec<u8>> = (0..BUFS).map(|_| vec![0u8; CHUNK_BYTES]).collect();
            let mut in_hdrs: Vec<WAVEHDR> = in_data
                .iter_mut()
                .map(|b| WAVEHDR {
                    lpData: b.as_mut_ptr(),
                    dwBufferLength: CHUNK_BYTES as u32,
                    ..std::mem::zeroed()
                })
                .collect();
            let mut out_hdrs: Vec<WAVEHDR> = out_data
                .iter_mut()
                .map(|b| WAVEHDR {
                    lpData: b.as_mut_ptr(),
                    dwBufferLength: CHUNK_BYTES as u32,
                    dwFlags: WHDR_DONE,
                    ..std::mem::zeroed()
                })
                .collect();

            let hdr_size = std::mem::size_of::<WAVEHDR>() as u32;
            for h in &mut in_hdrs {
                waveInPrepareHeader(h_in, h, hdr_size);
                waveInAddBuffer(h_in, h, hdr_size);
            }
            for h in &mut out_hdrs {
                waveOutPrepareHeader(h_out, h, hdr_size);
                h.dwFlags |= WHDR_DONE;
            }
            waveInStart(h_in);

            let mut out_idx = 0usize;
            while alive.load(Ordering::SeqCst) {
                let mut any = false;
                let vol = volume_milli.load(Ordering::Relaxed) as f32 / 1000.0;
                for i in 0..BUFS {
                    if in_hdrs[i].dwFlags & WHDR_DONE != 0 {
                        any = true;
                        let n = (in_hdrs[i].dwBytesRecorded as usize).min(CHUNK_BYTES);
                        if n > 0 && out_hdrs[out_idx].dwFlags & WHDR_DONE != 0 {
                            let dst = &mut out_data[out_idx][..n];
                            let src = &in_data[i][..n];
                            for j in (0..(n & !1)).step_by(2) {
                                let sample = i16::from_le_bytes([src[j], src[j + 1]]) as f32 * vol;
                                let bytes = (sample.clamp(i16::MIN as f32, i16::MAX as f32) as i16).to_le_bytes();
                                dst[j] = bytes[0];
                                dst[j + 1] = bytes[1];
                            }
                            out_hdrs[out_idx].dwBufferLength = n as u32;
                            out_hdrs[out_idx].dwFlags &= !WHDR_DONE;
                            waveOutWrite(h_out, &mut out_hdrs[out_idx], hdr_size);
                            out_idx = (out_idx + 1) % BUFS;
                        }
                        in_hdrs[i].dwFlags &= !WHDR_DONE;
                        waveInAddBuffer(h_in, &mut in_hdrs[i], hdr_size);
                    }
                }
                if !any {
                    thread::sleep(Duration::from_millis(5));
                }
            }

            waveInReset(h_in);
            waveOutReset(h_out);
            for h in &mut in_hdrs {
                waveInUnprepareHeader(h_in, h, hdr_size);
            }
            for h in &mut out_hdrs {
                waveOutUnprepareHeader(h_out, h, hdr_size);
            }
            waveInClose(h_in);
            waveOutClose(h_out);
        });
        Ok(dev_name)
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod platform {
    use std::sync::atomic::{AtomicBool, AtomicU32};
    use std::sync::Arc;

    pub fn start(
        _video_id: (u16, u16),
        _alive: Arc<AtomicBool>,
        _volume_milli: Arc<AtomicU32>,
    ) -> Result<String, String> {
        Err("USB audio monitoring is available on macOS and Windows.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_openterface_audio_names() {
        assert!(is_openterface_audio("Digital Audio Interface (MS2130)", "", (0x345F, 0x2132)));
        assert!(is_openterface_audio("Openterface KVM-Go Audio", "", (0x345F, 0x2132)));
        assert!(!is_openterface_audio("MacBook Pro Microphone", "", (0x345F, 0x2132)));
    }
}
