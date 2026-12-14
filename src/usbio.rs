//! Windows only: talks to the dongle through StarTech's own driver, so the dongle works with
//! this app and with the vendor's app without swapping drivers.
//!
//! The vendor's driver (dccdrv.sys / dccdrv64.sys) is Thesycon's USBIO 2.x under another
//! name. Its interface is documented in the USBIO Reference Manual (usbio_i.h): each pipe is
//! a file handle bound to one endpoint with IOCTL_USBIO_BIND_PIPE, then read or written with
//! ReadFile and WriteFile. The pipes here behave like nusb's endpoints (submit, wait for the
//! next completion, cancel, clear halt), so the rest of usbdev.rs works the same either way.

use nusb::transfer::{Buffer, Completion, TransferError};
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use windows_sys::core::GUID;
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::*;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, ReadFile, WriteFile, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
};
use windows_sys::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows_sys::Win32::System::IO::{CancelIoEx, DeviceIoControl, GetOverlappedResult, OVERLAPPED};

/// The device interface StarTech's dccdrv.inf gives the dongle (DriverUserInterfaceGuid).
const DCCDRV_INTERFACE: GUID = GUID::from_u128(0x4ee237aa_1270_4b0b_8a7f_f25575e844f0);

// IOCTL codes from usbio_i.h: CTL_CODE(FILE_DEVICE_USBIO, 0x800 + n, method, FILE_ANY_ACCESS).
const FILE_DEVICE_USBIO: u32 = 0x8094;
const METHOD_BUFFERED: u32 = 0;
const fn usbio_ioctl(n: u32, method: u32) -> u32 {
    (FILE_DEVICE_USBIO << 16) | ((0x800 + n) << 2) | method
}
const IOCTL_SET_CONFIGURATION: u32 = usbio_ioctl(9, METHOD_BUFFERED);
const IOCTL_GET_CONFIGURATION_INFO: u32 = usbio_ioctl(20, METHOD_BUFFERED);
const IOCTL_BIND_PIPE: u32 = usbio_ioctl(30, METHOD_BUFFERED);
const IOCTL_RESET_PIPE: u32 = usbio_ioctl(32, METHOD_BUFFERED);

const MAX_INTERFACES: usize = 32;
const MAX_PIPES: usize = 32;
/// Largest single read or write the app asks the driver for (the video read is 0xA0000).
const MAX_TRANSFER: u32 = 0x10_0000;

#[repr(C, packed)]
#[derive(Clone, Copy)]
struct InterfaceSetting {
    interface_index: u16,
    alternate_setting_index: u16,
    maximum_transfer_size: u32,
}

#[repr(C, packed)]
struct SetConfiguration {
    configuration_index: u16,
    nb_of_interfaces: u16,
    interface_list: [InterfaceSetting; MAX_INTERFACES],
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
struct InterfaceInfo {
    interface_number: u8,
    alternate_setting: u8,
    class: u8,
    sub_class: u8,
    protocol: u8,
    number_of_pipes: u8,
    reserved: [u8; 2],
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
struct PipeInfo {
    pipe_type: u32, // 0 control, 1 isochronous, 2 bulk, 3 interrupt
    maximum_transfer_size: u32,
    maximum_packet_size: u16,
    endpoint_address: u8,
    interval: u8,
    interface_number: u8,
    reserved: [u8; 3],
}

#[repr(C, packed)]
struct ConfigurationInfo {
    nb_of_interfaces: u32,
    nb_of_pipes: u32,
    interface_info: [InterfaceInfo; MAX_INTERFACES],
    pipe_info: [PipeInfo; MAX_PIPES],
}

/// One endpoint as the driver reports it.
#[derive(Clone, Copy, Debug)]
pub struct Endpoint {
    pub address: u8,
    pub interrupt: bool,
    pub max_packet_size: usize,
}

/// An open handle; closed when dropped.
struct Handle(HANDLE);
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

/// The dongle, opened through StarTech's driver. Pipes keep it open.
pub struct Device {
    path: Vec<u16>,
    _config: Handle,
    pub endpoints: Vec<Endpoint>,
}

/// The device path of the dongle under StarTech's driver, if that driver is on it.
pub fn find() -> Option<Vec<u16>> {
    unsafe {
        let set = SetupDiGetClassDevsW(&DCCDRV_INTERFACE, std::ptr::null(), std::ptr::null_mut(), DIGCF_PRESENT | DIGCF_DEVICEINTERFACE);
        if set == INVALID_HANDLE_VALUE as HDEVINFO {
            return None;
        }
        let mut iface: SP_DEVICE_INTERFACE_DATA = std::mem::zeroed();
        iface.cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DATA>() as u32;
        let mut path = None;
        if SetupDiEnumDeviceInterfaces(set, std::ptr::null(), &DCCDRV_INTERFACE, 0, &mut iface) != FALSE {
            let mut need = 0u32;
            SetupDiGetDeviceInterfaceDetailW(set, &iface, std::ptr::null_mut(), 0, &mut need, std::ptr::null_mut());
            if need as usize > std::mem::size_of::<u32>() {
                // A u32-aligned buffer for SP_DEVICE_INTERFACE_DETAIL_DATA_W: cbSize, then the path.
                let mut buf = vec![0u32; (need as usize).div_ceil(4)];
                let detail = buf.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
                (*detail).cbSize = std::mem::size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
                if SetupDiGetDeviceInterfaceDetailW(set, &iface, detail, need, std::ptr::null_mut(), std::ptr::null_mut()) != FALSE {
                    let start = std::ptr::addr_of!((*detail).DevicePath) as *const u16;
                    let max = (need as usize - 4) / 2;
                    let s = std::slice::from_raw_parts(start, max);
                    let end = s.iter().position(|&c| c == 0).unwrap_or(max);
                    let mut p = s[..end].to_vec();
                    p.push(0);
                    path = Some(p);
                }
            }
        }
        SetupDiDestroyDeviceInfoList(set);
        path
    }
}

fn open_handle(path: &[u16]) -> Result<Handle, u32> {
    let h = unsafe {
        CreateFileW(
            path.as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_OVERLAPPED,
            std::ptr::null_mut(),
        )
    };
    if h == INVALID_HANDLE_VALUE {
        Err(unsafe { GetLastError() })
    } else {
        Ok(Handle(h))
    }
}

/// A DeviceIoControl on an overlapped handle, waited for. Returns the bytes returned.
fn ioctl(h: &Handle, code: u32, input: &[u8], output: &mut [u8]) -> Result<u32, u32> {
    unsafe {
        let ev = CreateEventW(std::ptr::null(), TRUE, FALSE, std::ptr::null());
        if ev.is_null() {
            return Err(GetLastError());
        }
        let mut ov: OVERLAPPED = std::mem::zeroed();
        ov.hEvent = ev;
        let mut n = 0u32;
        let ok = DeviceIoControl(
            h.0,
            code,
            if input.is_empty() { std::ptr::null() } else { input.as_ptr() as *const _ },
            input.len() as u32,
            if output.is_empty() { std::ptr::null_mut() } else { output.as_mut_ptr() as *mut _ },
            output.len() as u32,
            &mut n,
            &mut ov,
        );
        let r = if ok != FALSE {
            Ok(n)
        } else if GetLastError() == ERROR_IO_PENDING {
            if GetOverlappedResult(h.0, &ov, &mut n, TRUE) != FALSE { Ok(n) } else { Err(GetLastError()) }
        } else {
            Err(GetLastError())
        };
        CloseHandle(ev);
        r
    }
}

fn as_bytes<T>(v: &T) -> &[u8] {
    unsafe { std::slice::from_raw_parts(v as *const T as *const u8, std::mem::size_of::<T>()) }
}

fn as_bytes_mut<T>(v: &mut T) -> &mut [u8] {
    unsafe { std::slice::from_raw_parts_mut(v as *mut T as *mut u8, std::mem::size_of::<T>()) }
}

impl Device {
    /// Opens the dongle through StarTech's driver and selects its configuration.
    pub fn open(path: Vec<u16>) -> Result<Arc<Device>, String> {
        let config = open_handle(&path).map_err(|e| match e {
            ERROR_ACCESS_DENIED | ERROR_SHARING_VIOLATION => "The dongle is in use by another program (StarTech's app?). Quit it and try again.".to_string(),
            e => format!("Could not open the dongle through StarTech's driver (error {e:#x})."),
        })?;
        // The driver unconfigures the dongle when the last handle closes
        // (UnconfigureOnClose), so select configuration 1, interface 0 each time.
        let mut set: SetConfiguration = unsafe { std::mem::zeroed() };
        set.configuration_index = 0;
        set.nb_of_interfaces = 1;
        set.interface_list[0] = InterfaceSetting { interface_index: 0, alternate_setting_index: 0, maximum_transfer_size: MAX_TRANSFER };
        // An error here usually means it's configured already, which is fine.
        let configured = ioctl(&config, IOCTL_SET_CONFIGURATION, as_bytes(&set), &mut []);
        let mut info: ConfigurationInfo = unsafe { std::mem::zeroed() };
        ioctl(&config, IOCTL_GET_CONFIGURATION_INFO, &[], as_bytes_mut(&mut info)).map_err(|e| {
            format!("StarTech's driver didn't describe the dongle (error {e:#x}; configure: {configured:?}).")
        })?;
        let count = (info.nb_of_pipes as usize).min(MAX_PIPES);
        let endpoints = info.pipe_info[..count]
            .iter()
            .filter(|p| p.pipe_type == 2 || p.pipe_type == 3)
            .map(|p| Endpoint { address: p.endpoint_address, interrupt: p.pipe_type == 3, max_packet_size: p.maximum_packet_size as usize })
            .collect();
        Ok(Arc::new(Device { path, _config: config, endpoints }))
    }
}

/// One transfer handed to the driver and not yet given back.
struct Pending {
    ov: Box<OVERLAPPED>,
    data: Vec<u8>,
    is_in: bool,
    /// Set when the driver refused the transfer straight away.
    failed: Option<u32>,
}

/// One pipe of the dongle, used like an nusb endpoint.
pub struct Pipe {
    _dev: Arc<Device>,
    h: Handle,
    is_in: bool,
    mps: usize,
    pending: VecDeque<Pending>,
}

unsafe impl Send for Pipe {}

fn error_of(code: u32) -> TransferError {
    match code {
        ERROR_OPERATION_ABORTED => TransferError::Cancelled,
        ERROR_DEVICE_NOT_CONNECTED | ERROR_NO_SUCH_DEVICE | ERROR_FILE_NOT_FOUND | ERROR_INVALID_HANDLE | ERROR_BAD_COMMAND => {
            TransferError::Disconnected
        }
        other => TransferError::Unknown(other),
    }
}

impl Pipe {
    pub fn open(dev: &Arc<Device>, address: u8) -> Result<Pipe, String> {
        let ep = dev.endpoints.iter().find(|e| e.address == address).copied().ok_or_else(|| format!("pipe {address:02x} isn't there"))?;
        let h = open_handle(&dev.path).map_err(|e| format!("pipe {address:02x}: error {e:#x}"))?;
        ioctl(&h, IOCTL_BIND_PIPE, &[address], &mut []).map_err(|e| format!("pipe {address:02x}: bind error {e:#x}"))?;
        Ok(Pipe { _dev: dev.clone(), h, is_in: address & 0x80 != 0, mps: ep.max_packet_size, pending: VecDeque::new() })
    }

    pub fn max_packet_size(&self) -> usize {
        self.mps
    }

    pub fn pending(&self) -> usize {
        self.pending.len()
    }

    pub fn submit(&mut self, b: Buffer) {
        let mut data = if self.is_in {
            let want = b.requested_len();
            let mut v = b.into_vec();
            v.clear();
            v.resize(want, 0);
            v
        } else {
            b.into_vec()
        };
        let mut ov: Box<OVERLAPPED> = Box::new(unsafe { std::mem::zeroed() });
        ov.hEvent = unsafe { CreateEventW(std::ptr::null(), TRUE, FALSE, std::ptr::null()) };
        let mut failed = None;
        if ov.hEvent.is_null() {
            failed = Some(unsafe { GetLastError() });
        } else {
            let ok = unsafe {
                if self.is_in {
                    ReadFile(self.h.0, data.as_mut_ptr(), data.len() as u32, std::ptr::null_mut(), &mut *ov)
                } else {
                    WriteFile(self.h.0, data.as_ptr(), data.len() as u32, std::ptr::null_mut(), &mut *ov)
                }
            };
            if ok == FALSE {
                let e = unsafe { GetLastError() };
                if e != ERROR_IO_PENDING {
                    failed = Some(e);
                }
            }
        }
        self.pending.push_back(Pending { ov, data, is_in: self.is_in, failed });
    }

    /// The oldest transfer, once it's done; None if it isn't done within `t`.
    pub fn wait_next_complete(&mut self, t: Duration) -> Option<Completion> {
        let front = self.pending.front()?;
        if front.failed.is_none() {
            let ms = t.as_millis().min(u32::MAX as u128 - 1) as u32;
            if unsafe { WaitForSingleObject(front.ov.hEvent, ms) } != WAIT_OBJECT_0 {
                return None;
            }
        }
        let p = self.pending.pop_front()?;
        Some(self.finish(p))
    }

    fn finish(&self, mut p: Pending) -> Completion {
        let mut n = 0u32;
        let status = match p.failed {
            Some(e) => Err(error_of(e)),
            None => {
                if unsafe { GetOverlappedResult(self.h.0, &*p.ov, &mut n, TRUE) } != FALSE {
                    Ok(())
                } else {
                    Err(error_of(unsafe { GetLastError() }))
                }
            }
        };
        if !p.ov.hEvent.is_null() {
            unsafe { CloseHandle(p.ov.hEvent) };
        }
        let n = (n as usize).min(p.data.len());
        if p.is_in {
            p.data.truncate(n);
        }
        Completion { buffer: Buffer::from(p.data), actual_len: n, status }
    }

    pub fn transfer_blocking(&mut self, b: Buffer, t: Duration) -> Completion {
        self.submit(b);
        loop {
            if let Some(c) = self.wait_next_complete(t) {
                if self.pending.is_empty() {
                    return c;
                }
                continue;
            }
            // Timed out: cancel and hand back what came of it.
            self.cancel_all();
            let mut last = None;
            while let Some(p) = self.pending.pop_front() {
                last = Some(self.finish(p));
            }
            let mut c = last.expect("a transfer was submitted");
            if c.status.is_ok() && c.actual_len == 0 && self.is_in {
                c.status = Err(TransferError::Cancelled);
            }
            return c;
        }
    }

    pub fn cancel_all(&mut self) {
        unsafe { CancelIoEx(self.h.0, std::ptr::null()) };
    }

    /// Clears a stalled pipe (no transfers may be pending).
    pub fn clear_halt(&mut self) {
        let _ = ioctl(&self.h, IOCTL_RESET_PIPE, &[], &mut []);
    }
}

impl Drop for Pipe {
    fn drop(&mut self) {
        self.cancel_all();
        while let Some(p) = self.pending.pop_front() {
            let _ = self.finish(p);
        }
    }
}
