//! Windows only: puts Windows' own WinUSB driver on the dongle, the same as picking
//! "WinUsb Device" by hand in Device Manager (Update driver → Let me pick). WinUSB is part of
//! Windows and signed by Microsoft, so nothing has to be downloaded or signed by us.
//!
//! Changing a driver needs an administrator, so the app starts a second copy of itself
//! elevated ("runas") with `--install-winusb`; that copy does the work and exits with a code.

use eframe::egui;
use std::sync::Mutex;

use windows_sys::core::GUID;
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::*;
use windows_sys::Win32::Foundation::{CloseHandle, FALSE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE};
use windows_sys::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};

/// The flag that makes the app install the driver and exit.
pub const INSTALL_ARG: &str = "--install-winusb";

const HW_ID: &str = "USB\\VID_152A&PID_8460";
/// The "Universal Serial Bus devices" class that winusb.inf installs into.
const GUID_DEVCLASS_USBDEVICE: GUID = GUID::from_u128(0x88bae032_5a81_49f0_bc3d_a4ff138216d6);

const OK: u32 = 0;
const NOT_FOUND: u32 = 10;
const NO_WINUSB: u32 = 11;
const FAILED: u32 = 12;
const OK_REBOOT: u32 = 13;

/// What the last "Install driver" press came to, for Settings to show.
#[derive(Clone, PartialEq)]
pub enum State {
    Idle,
    Working,
    Done(String),
    Failed(String),
}

static STATE: Mutex<State> = Mutex::new(State::Idle);

pub fn state() -> State {
    STATE.lock().map(|s| s.clone()).unwrap_or(State::Idle)
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Starts the elevated installer in the background. Windows asks the user to allow it.
pub fn start(ctx: &egui::Context) {
    if let Ok(mut s) = STATE.lock() {
        if *s == State::Working {
            return;
        }
        *s = State::Working;
    }
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let result = match run_elevated() {
            Ok(OK) => State::Done("WinUSB is now the dongle's driver. If it doesn't connect within a few seconds, unplug the dongle and plug it back in.".into()),
            Ok(OK_REBOOT) => State::Done("WinUSB is installed. Restart this PC to finish.".into()),
            Ok(NOT_FOUND) => State::Failed("The dongle (152a:8460) isn't plugged in. Plug it in and try again.".into()),
            Ok(NO_WINUSB) => State::Failed("Windows didn't offer its WinUSB driver for the dongle. Use the steps above in Device Manager instead.".into()),
            Ok(code) => State::Failed(format!("Windows couldn't change the driver (error {code:#x}). Use the steps above in Device Manager instead.")),
            Err(e) => State::Failed(e),
        };
        if let Ok(mut s) = STATE.lock() {
            *s = result;
        }
        ctx.request_repaint();
    });
}

/// Runs this app again as administrator with INSTALL_ARG and waits for its exit code.
fn run_elevated() -> Result<u32, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let file = wide(&exe.to_string_lossy());
    let verb = wide("runas");
    let params = wide(INSTALL_ARG);
    unsafe {
        let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOCLOSEPROCESS;
        info.lpVerb = verb.as_ptr();
        info.lpFile = file.as_ptr();
        info.lpParameters = params.as_ptr();
        info.nShow = 0; // SW_HIDE: the elevated copy has no window anyway.
        if ShellExecuteExW(&mut info) == FALSE || info.hProcess.is_null() {
            return Err("The driver wasn't changed: Windows didn't get permission to make the change.".into());
        }
        WaitForSingleObject(info.hProcess, INFINITE);
        let mut code = 0u32;
        GetExitCodeProcess(info.hProcess, &mut code);
        CloseHandle(info.hProcess);
        Ok(code)
    }
}

/// The elevated side: find the dongle and install winusb.inf's "WinUsb Device" on it.
/// Returns the process exit code.
pub fn install_here() -> u32 {
    unsafe {
        let devs = SetupDiGetClassDevsW(std::ptr::null(), wide("USB").as_ptr(), std::ptr::null_mut(), DIGCF_ALLCLASSES | DIGCF_PRESENT);
        if devs == INVALID_HANDLE_VALUE as HDEVINFO {
            return FAILED;
        }
        let code = install_in(devs);
        SetupDiDestroyDeviceInfoList(devs);
        code
    }
}

/// A class GUID as the registry stores it: "{XXXXXXXX-XXXX-…}", wide and 0-terminated.
fn guid_text(g: &GUID) -> Vec<u16> {
    wide(&format!(
        "{{{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}}}",
        g.data1, g.data2, g.data3, g.data4[0], g.data4[1], g.data4[2], g.data4[3], g.data4[4], g.data4[5], g.data4[6], g.data4[7]
    ))
}

unsafe fn hardware_ids(devs: HDEVINFO, dev: &SP_DEVINFO_DATA) -> Vec<String> {
    let mut buf = vec![0u16; 2048];
    let mut need = 0u32;
    if SetupDiGetDeviceRegistryPropertyW(devs, dev, SPDRP_HARDWAREID, std::ptr::null_mut(), buf.as_mut_ptr() as *mut u8, (buf.len() * 2) as u32, &mut need) == FALSE {
        return Vec::new();
    }
    String::from_utf16_lossy(&buf).split('\0').filter(|s| !s.is_empty()).map(str::to_uppercase).collect()
}

unsafe fn install_in(devs: HDEVINFO) -> u32 {
    let mut dev: SP_DEVINFO_DATA = std::mem::zeroed();
    dev.cbSize = std::mem::size_of::<SP_DEVINFO_DATA>() as u32;
    let mut found = false;
    let mut i = 0;
    while SetupDiEnumDeviceInfo(devs, i, &mut dev) != FALSE {
        if hardware_ids(devs, &dev).iter().any(|id| id.starts_with(HW_ID)) {
            found = true;
            break;
        }
        i += 1;
    }
    if !found {
        return NOT_FOUND;
    }

    // Look only in Windows' own winusb.inf, and allow a driver that doesn't name this
    // device (that's what "Let me pick" in Device Manager does).
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into());
    let inf = format!("{windir}\\INF\\winusb.inf");
    let mut params: SP_DEVINSTALL_PARAMS_W = std::mem::zeroed();
    params.cbSize = std::mem::size_of::<SP_DEVINSTALL_PARAMS_W>() as u32;
    if SetupDiGetDeviceInstallParamsW(devs, &dev, &mut params) == FALSE {
        return FAILED;
    }
    params.Flags |= DI_ENUMSINGLEINF;
    params.FlagsEx |= DI_FLAGSEX_ALLOWEXCLUDEDDRVS;
    let path = wide(&inf);
    if path.len() > params.DriverPath.len() {
        return FAILED;
    }
    params.DriverPath[..path.len()].copy_from_slice(&path);
    if SetupDiSetDeviceInstallParamsW(devs, &dev, &params) == FALSE {
        return FAILED;
    }

    // A class driver list is built for the device's class, so list it as a "Universal
    // Serial Bus device" first, as Device Manager does when you pick that class.
    let old_class = dev.ClassGuid;
    let class_changed = guid_text(&old_class) != guid_text(&GUID_DEVCLASS_USBDEVICE);
    if class_changed {
        let g = GUID_DEVCLASS_USBDEVICE;
        let guid_text = guid_text(&g);
        if SetupDiSetDeviceRegistryPropertyW(devs, &mut dev, SPDRP_CLASSGUID, guid_text.as_ptr() as *const u8, (guid_text.len() * 2) as u32) == FALSE {
            return FAILED;
        }
        dev.ClassGuid = g;
    }

    let restore = |dev: &mut SP_DEVINFO_DATA| {
        if class_changed {
            let g = old_class;
            let t = guid_text(&g);
            SetupDiSetDeviceRegistryPropertyW(devs, dev, SPDRP_CLASSGUID, t.as_ptr() as *const u8, (t.len() * 2) as u32);
        }
    };

    if SetupDiBuildDriverInfoList(devs, &mut dev, SPDIT_CLASSDRIVER) == FALSE {
        restore(&mut dev);
        return NO_WINUSB;
    }
    let mut drv: SP_DRVINFO_DATA_V2_W = std::mem::zeroed();
    drv.cbSize = std::mem::size_of::<SP_DRVINFO_DATA_V2_W>() as u32;
    let mut chosen = false;
    let mut j = 0;
    while SetupDiEnumDriverInfoW(devs, &dev, SPDIT_CLASSDRIVER, j, &mut drv) != FALSE {
        let end = drv.Description.iter().position(|&c| c == 0).unwrap_or(drv.Description.len());
        if String::from_utf16_lossy(&drv.Description[..end]).to_lowercase().contains("winusb") {
            chosen = true;
            break;
        }
        j += 1;
    }
    if !chosen {
        SetupDiDestroyDriverInfoList(devs, &dev, SPDIT_CLASSDRIVER);
        restore(&mut dev);
        return NO_WINUSB;
    }

    let mut reboot = FALSE;
    let ok = DiInstallDevice(std::ptr::null_mut(), devs, &dev, &drv, 0, &mut reboot);
    let err = windows_sys::Win32::Foundation::GetLastError();
    SetupDiDestroyDriverInfoList(devs, &dev, SPDIT_CLASSDRIVER);
    if ok == FALSE {
        restore(&mut dev);
        return if err == 0 { FAILED } else { err };
    }
    if reboot != FALSE { OK_REBOOT } else { OK }
}
