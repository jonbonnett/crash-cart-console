//! Linux: the Openterface's picture through Video4Linux2 (`/dev/video*`), using standard
//! Linux ioctls and mmap streaming with zero external libraries. Requests uncompressed YUYV
//! frames (up to 1920×1600) and converts each frame to 32-bit BGRA for `Sink::frame`.

use super::{CapturePref, Failure, Sink};
use std::fs::{self, OpenOptions};
use std::os::unix::io::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

const V4L2_BUF_TYPE_VIDEO_CAPTURE: u32 = 1;
const V4L2_MEMORY_MMAP: u32 = 1;
const V4L2_CAP_VIDEO_CAPTURE: u32 = 0x0000_0001;
const V4L2_PIX_FMT_YUYV: u32 = u32::from_le_bytes(*b"YUYV");

const VIDIOC_QUERYCAP: libc::c_ulong = 0x8068_5600;
const VIDIOC_S_FMT: libc::c_ulong = 0xC0D0_5605;
const VIDIOC_REQBUFS: libc::c_ulong = 0xC014_5608;
const VIDIOC_QUERYBUF: libc::c_ulong = 0xC058_5609;
const VIDIOC_QBUF: libc::c_ulong = 0xC058_560F;
const VIDIOC_DQBUF: libc::c_ulong = 0xC058_5611;
const VIDIOC_STREAMON: libc::c_ulong = 0x4004_5612;
const VIDIOC_STREAMOFF: libc::c_ulong = 0x4004_5613;

#[repr(C)]
struct V4l2Capability {
    driver: [u8; 16],
    card: [u8; 32],
    bus_info: [u8; 32],
    version: u32,
    capabilities: u32,
    device_caps: u32,
    reserved: [u32; 3],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct V4l2PixFormat {
    width: u32,
    height: u32,
    pixelformat: u32,
    field: u32,
    bytesperline: u32,
    sizeimage: u32,
    colorspace: u32,
    priv_: u32,
    flags: u32,
    ycbcr_enc: u32,
    quantization: u32,
    xfer_func: u32,
}

#[repr(C)]
struct V4l2Format {
    type_: u32,
    _pad: u32,
    pix: V4l2PixFormat,
    _rest: [u8; 200 - std::mem::size_of::<V4l2PixFormat>()],
}

#[repr(C)]
struct V4l2RequestBuffers {
    count: u32,
    type_: u32,
    memory: u32,
    capabilities: u32,
    flags: u8,
    reserved: [u8; 3],
}

#[repr(C)]
struct V4l2Buffer {
    index: u32,
    type_: u32,
    bytesused: u32,
    flags: u32,
    field: u32,
    timestamp: libc::timeval,
    timecode: [u32; 4],
    sequence: u32,
    memory: u32,
    m_offset: u64,
    length: u32,
    reserved2: u32,
    request_fd: i32,
}

fn read_hex_u16(path: &Path) -> Option<u16> {
    let s = fs::read_to_string(path).ok()?;
    u16::from_str_radix(s.trim(), 16).ok()
}

/// Finds `/dev/videoN` matching the Openterface USB VID/PID via sysfs.
fn find_video_node(id: (u16, u16)) -> Option<(PathBuf, String)> {
    let mut entries: Vec<_> = fs::read_dir("/sys/class/video4linux").ok()?.flatten().collect();
    entries.sort_by_key(|e| e.file_name());
    for entry in entries {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with("video") {
            continue;
        }
        let sys = entry.path();
        // Walk up from /sys/class/video4linux/videoN/device to find the USB device idVendor/idProduct.
        let Ok(mut cur) = fs::canonicalize(sys.join("device")) else { continue };
        let mut matched = false;
        for _ in 0..4 {
            if let (Some(v), Some(p)) = (read_hex_u16(&cur.join("idVendor")), read_hex_u16(&cur.join("idProduct"))) {
                matched = v == id.0 && (id.1 == 0 || p == id.1);
                break;
            }
            if !cur.pop() {
                break;
            }
        }
        if !matched {
            continue;
        }
        let dev = PathBuf::from("/dev").join(&name);
        let Ok(file) = OpenOptions::new().read(true).write(true).open(&dev) else { continue };
        let mut cap: V4l2Capability = unsafe { std::mem::zeroed() };
        let ok = unsafe { libc::ioctl(file.as_raw_fd(), VIDIOC_QUERYCAP, &mut cap) } == 0;
        let caps = if cap.device_caps != 0 { cap.device_caps } else { cap.capabilities };
        if ok && (caps & V4L2_CAP_VIDEO_CAPTURE) != 0 {
            let card = fs::read_to_string(sys.join("name")).unwrap_or_else(|_| name.clone());
            return Some((dev, card.trim().to_string()));
        }
    }
    None
}

/// Converts one YUYV (4:2:2) buffer into tightly packed 32-bit BGRA.
pub(crate) fn yuyv_to_bgra(src: &[u8], w: usize, h: usize, stride: usize, dst: &mut [u8]) {
    let clamp = |v: i32| v.clamp(0, 255) as u8;
    for y in 0..h {
        let row = &src[y * stride..];
        let out = &mut dst[y * w * 4..(y + 1) * w * 4];
        for pair in 0..(w / 2) {
            let s = pair * 4;
            if s + 3 >= row.len() {
                break;
            }
            let (y0, u, y1, v) = (row[s] as i32, row[s + 1] as i32 - 128, row[s + 2] as i32, row[s + 3] as i32 - 128);
            let r_add = (359 * v) >> 8;
            let g_sub = (88 * u + 183 * v) >> 8;
            let b_add = (454 * u) >> 8;
            let d = pair * 8;
            out[d] = clamp(y0 + b_add);
            out[d + 1] = clamp(y0 - g_sub);
            out[d + 2] = clamp(y0 + r_add);
            out[d + 3] = 255;
            out[d + 4] = clamp(y1 + b_add);
            out[d + 5] = clamp(y1 - g_sub);
            out[d + 6] = clamp(y1 + r_add);
            out[d + 7] = 255;
        }
    }
}

pub fn run(id: (u16, u16), _pref: CapturePref, sink: &Sink, alive: &AtomicBool) -> Result<(), Failure> {
    let Some((dev_path, name)) = find_video_node(id) else {
        return Err(Failure::Gone("The KVM-Go's video isn't showing as a /dev/video device yet.".into()));
    };
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .open(&dev_path)
        .map_err(|e| Failure::Stop(format!("Couldn't open {} ({e}). Check video group permissions.", dev_path.display())))?;
    let fd = file.as_raw_fd();

    let mut fmt: V4l2Format = unsafe { std::mem::zeroed() };
    fmt.type_ = V4L2_BUF_TYPE_VIDEO_CAPTURE;
    fmt.pix.width = 1920;
    fmt.pix.height = 1080;
    fmt.pix.pixelformat = V4L2_PIX_FMT_YUYV;
    if unsafe { libc::ioctl(fd, VIDIOC_S_FMT, &mut fmt) } < 0 {
        return Err(Failure::Gone("Couldn't set V4L2 YUYV capture format.".into()));
    }
    if fmt.pix.pixelformat != V4L2_PIX_FMT_YUYV || fmt.pix.width == 0 || fmt.pix.height == 0 {
        return Err(Failure::Gone("The video device did not accept uncompressed YUYV capture.".into()));
    }
    let w = (fmt.pix.width as usize).min(crate::proto::FB_W);
    let h = (fmt.pix.height as usize).min(crate::proto::FB_H);
    let stride = (fmt.pix.bytesperline as usize).max(w * 2);
    sink.state.set_pixel_format("YUYV");
    sink.state.set_format(name, w as u32, h as u32, 30.0);

    let mut req: V4l2RequestBuffers = unsafe { std::mem::zeroed() };
    req.count = 4;
    req.type_ = V4L2_BUF_TYPE_VIDEO_CAPTURE;
    req.memory = V4L2_MEMORY_MMAP;
    if unsafe { libc::ioctl(fd, VIDIOC_REQBUFS, &mut req) } < 0 || req.count == 0 {
        return Err(Failure::Gone("Couldn't allocate V4L2 capture buffers.".into()));
    }

    let mut maps: Vec<(*mut libc::c_void, usize)> = Vec::new();
    for idx in 0..req.count {
        let mut buf: V4l2Buffer = unsafe { std::mem::zeroed() };
        buf.type_ = V4L2_BUF_TYPE_VIDEO_CAPTURE;
        buf.memory = V4L2_MEMORY_MMAP;
        buf.index = idx;
        if unsafe { libc::ioctl(fd, VIDIOC_QUERYBUF, &mut buf) } < 0 {
            for (ptr, len) in maps {
                unsafe { libc::munmap(ptr, len) };
            }
            return Err(Failure::Gone("V4L2 buffer query failed.".into()));
        }
        let ptr = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                buf.length as usize,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_SHARED,
                fd,
                buf.m_offset as libc::off_t,
            )
        };
        if ptr == libc::MAP_FAILED {
            for (p, len) in maps {
                unsafe { libc::munmap(p, len) };
            }
            return Err(Failure::Gone("V4L2 mmap failed.".into()));
        }
        maps.push((ptr, buf.length as usize));
        let _ = unsafe { libc::ioctl(fd, VIDIOC_QBUF, &mut buf) };
    }

    let mut buf_type = V4L2_BUF_TYPE_VIDEO_CAPTURE;
    if unsafe { libc::ioctl(fd, VIDIOC_STREAMON, &mut buf_type) } < 0 {
        for (p, len) in maps {
            unsafe { libc::munmap(p, len) };
        }
        return Err(Failure::Gone("Couldn't start V4L2 stream.".into()));
    }

    let mut bgra = vec![0u8; w * h * 4];
    let mut result = Ok(());
    while alive.load(Ordering::SeqCst) {
        let mut pfd = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
        let pr = unsafe { libc::poll(&mut pfd, 1, 200) };
        if pr < 0 {
            let err = std::io::Error::last_os_error();
            if err.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            result = Err(Failure::Gone(format!("V4L2 poll failed ({err}).")));
            break;
        }
        if pr == 0 {
            continue;
        }
        let mut buf: V4l2Buffer = unsafe { std::mem::zeroed() };
        buf.type_ = V4L2_BUF_TYPE_VIDEO_CAPTURE;
        buf.memory = V4L2_MEMORY_MMAP;
        if unsafe { libc::ioctl(fd, VIDIOC_DQBUF, &mut buf) } < 0 {
            result = Err(Failure::Gone("Disconnected.".into()));
            break;
        }
        let idx = buf.index as usize;
        if let Some(&(ptr, len)) = maps.get(idx) {
            let used = (buf.bytesused as usize).min(len);
            if used >= stride * h {
                let raw = unsafe { std::slice::from_raw_parts(ptr as *const u8, used) };
                yuyv_to_bgra(raw, w, h, stride, &mut bgra);
                sink.frame(w, h, |y| &bgra[y * w * 4..(y + 1) * w * 4]);
            }
        }
        let _ = unsafe { libc::ioctl(fd, VIDIOC_QBUF, &mut buf) };
    }

    let _ = unsafe { libc::ioctl(fd, VIDIOC_STREAMOFF, &mut buf_type) };
    for (p, len) in maps {
        unsafe { libc::munmap(p, len) };
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yuyv_conversion_handles_neutral_white_and_black() {
        // Two pixels: Y0=255, U=128, Y1=0, V=128 -> white then black.
        let src = [255u8, 128, 0, 128];
        let mut dst = [0u8; 8];
        yuyv_to_bgra(&src, 2, 1, 4, &mut dst);
        assert_eq!(&dst[0..4], &[255, 255, 255, 255]);
        assert_eq!(&dst[4..8], &[0, 0, 0, 255]);
    }
}
