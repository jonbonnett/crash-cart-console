//! Windows only: while the server has the keyboard, every key goes to the server, including
//! the Windows key, Alt+Tab, Alt+Esc, Ctrl+Esc and Alt+F4, which Windows would otherwise act on
//! itself. This is what Remote Desktop does when it's set to send Windows key combinations to
//! the remote PC. (Ctrl+Alt+Del always stays with Windows; the toolbar has a button for it.)
//!
//! A low-level keyboard hook sees each key before Windows does. It runs on a thread of its own
//! and hands the keys over as USB key codes. A second thread sends them on to the adapter at
//! once (`keyflow` decides what to send), without waiting for the window's next frame.
//!
//! Windows takes the hook away, without saying so, when it is slow to answer (longer than
//! LowLevelHooksTimeout, a fraction of a second). Then the keys stop coming. So the hook does as
//! little as it can: it never waits on a lock or on the window. And the window puts the hook
//! back (`rearm`) each time the server takes the keyboard, and whenever a key reaches the
//! window that the hook should have caught.

use crate::keyflow::HookedKeys;
use eframe::egui;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::Threading::{GetCurrentProcessId, GetCurrentThreadId};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{MapVirtualKeyW, MAPVK_VK_TO_VSC_EX};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetForegroundWindow, GetMessageW, GetWindowThreadProcessId, PeekMessageW, PostThreadMessageW,
    SetWindowsHookExW, UnhookWindowsHookEx, HC_ACTION, KBDLLHOOKSTRUCT, LLKHF_EXTENDED, LLKHF_INJECTED, MSG,
    PM_NOREMOVE, WH_KEYBOARD_LL, WM_APP, WM_KEYDOWN, WM_SYSKEYDOWN,
};

/// True while keys should go to the server.
static ACTIVE: AtomicBool = AtomicBool::new(false);
/// True once the hook is in place.
static RUNNING: AtomicBool = AtomicBool::new(false);
/// The hook's thread, to ask it to put the hook back.
static HOOK_THREAD: AtomicU32 = AtomicU32::new(0);
/// From the hook to the thread that passes keys on: (USB key code, pressed). Sending never waits.
static TX: OnceLock<Sender<(u8, bool)>> = OnceLock::new();
/// Where caught keys go: the adapter's message queue, and what the hook has pressed there.
static OUT: Mutex<Option<(Sender<Vec<u8>>, HookedKeys)>> = Mutex::new(None);
/// The window holds keys of its own on the server (the on-screen keyboard's).
static OTHERS_DOWN: AtomicBool = AtomicBool::new(false);
/// Ctrl+Alt+Shift was pressed: the window should take the keyboard back.
static RELEASED: AtomicBool = AtomicBool::new(false);
/// Count of keyboard events seen by the hook (proves Windows hasn't silently removed it).
static HOOK_EVENTS: AtomicU32 = AtomicU32::new(0);
static CTX: OnceLock<egui::Context> = OnceLock::new();

/// The message that asks the hook's thread to put a fresh hook in place.
const REARM: u32 = WM_APP + 1;

/// Put the hook in place (once). Keys only go to the server after `set_active(true)`.
pub fn start(ctx: &egui::Context) {
    if CTX.set(ctx.clone()).is_err() {
        return;
    }
    let (tx, rx) = channel::<(u8, bool)>();
    let _ = TX.set(tx);
    // Taking locks, sending and waking the window happen here, never in the hook.
    let ctx = ctx.clone();
    std::thread::Builder::new()
        .name("keyboard keys".into())
        .spawn(move || loop {
            let wait = OUT.lock().unwrap().as_ref().and_then(|o| o.1.next_due());
            let wait = wait.map_or(Duration::from_secs(1), |t| t.saturating_duration_since(Instant::now()));
            let key = match rx.recv_timeout(wait) {
                Ok(k) => Some(k),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => break,
            };
            let others = OTHERS_DOWN.load(Ordering::SeqCst);
            let now = Instant::now();
            let mut out = OUT.lock().unwrap();
            // Keys that come while nothing is connected are dropped: the hook already kept
            // them from Windows.
            let Some((tx, keys)) = out.as_mut() else { continue };
            if let Some(m) = keys.due(others, now) {
                let _ = tx.send(m);
            }
            let Some((u, down)) = key else { continue };
            let o = keys.key(u, down, others, now);
            if o.released {
                // Stop catching keys first, then let go of them on the server.
                ACTIVE.store(false, Ordering::SeqCst);
                RELEASED.store(true, Ordering::SeqCst);
                ctx.request_repaint();
            }
            for m in o.send {
                let _ = tx.send(m);
            }
        })
        .ok();
    std::thread::Builder::new()
        .name("keyboard hook".into())
        .spawn(|| unsafe {
            // Make this thread's message queue now, so a REARM sent early isn't lost.
            let mut msg: MSG = std::mem::zeroed();
            PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);
            HOOK_THREAD.store(GetCurrentThreadId(), Ordering::SeqCst);
            let mut h = SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook), std::ptr::null_mut(), 0);
            if h.is_null() {
                return;
            }
            RUNNING.store(true, Ordering::SeqCst);
            // The hook is called from this thread's message loop.
            while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                if msg.message == REARM {
                    UnhookWindowsHookEx(h);
                    h = SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook), std::ptr::null_mut(), 0);
                    RUNNING.store(!h.is_null(), Ordering::SeqCst);
                }
            }
            RUNNING.store(false, Ordering::SeqCst);
        })
        .ok();
}

/// Whether the hook is in place (if not, the app falls back to the window's own key events).
pub fn running() -> bool {
    RUNNING.load(Ordering::SeqCst)
}

/// Put a fresh hook in place, in case Windows quietly took the old one away.
pub fn rearm() {
    let t = HOOK_THREAD.load(Ordering::SeqCst);
    if t != 0 {
        unsafe { PostThreadMessageW(t, REARM, 0, 0) };
    }
}

/// Send keys to the server (true) or leave them with Windows (false).
pub fn set_active(on: bool) {
    ACTIVE.store(on, Ordering::SeqCst);
}

/// Where caught keys go: the adapter's message queue, and whether it's an Openterface (which
/// taps keys). `None` when the server doesn't have the keyboard. Either way, keys the hook
/// still holds on the old adapter are let go first.
pub fn connect(to: Option<(Sender<Vec<u8>>, bool)>) {
    let mut out = OUT.lock().unwrap();
    if let Some((tx, keys)) = out.as_mut() {
        for m in keys.release_all(OTHERS_DOWN.load(Ordering::SeqCst), Instant::now()) {
            let _ = tx.send(m);
        }
    }
    *out = to.map(|(tx, openterface)| (tx, HookedKeys::new(openterface)));
}

/// Whether the window holds keys of its own on the server.
pub fn set_others_down(on: bool) {
    OTHERS_DOWN.store(on, Ordering::SeqCst);
}

/// Whether the hook holds any keys down on the server.
pub fn holding() -> bool {
    OUT.lock().unwrap().as_ref().is_some_and(|o| o.1.holding())
}

/// Whether Ctrl+Alt+Shift was pressed since the last call.
pub fn take_released() -> bool {
    RELEASED.swap(false, Ordering::SeqCst)
}

/// Monotonic count of keyboard events seen by the hook (including injected and unmapped keys),
/// so the window can tell an alive hook from one Windows quietly removed.
pub fn hook_events() -> u32 {
    HOOK_EVENTS.load(Ordering::Relaxed)
}

/// Passes a key from the window's own events through the hook's `HookedKeys` state machine,
/// keeping presses and releases paired when a key bypasses the hook (injected keys or a brief
/// rearm gap).
pub fn feed_key(usage: u8, down: bool) {
    if let Some(tx) = TX.get() {
        let _ = tx.send((usage, down));
    }
}

/// Whether the window in front belongs to this app.
unsafe fn ours_in_front() -> bool {
    let w = GetForegroundWindow();
    if w.is_null() {
        return false;
    }
    let mut pid = 0u32;
    GetWindowThreadProcessId(w, &mut pid);
    pid == GetCurrentProcessId()
}

/// Tests: take keys typed by the test itself (SendInput), with no window of ours in front.
#[cfg(test)]
static TESTING: AtomicBool = AtomicBool::new(false);
fn testing() -> bool {
    #[cfg(test)]
    return TESTING.load(Ordering::SeqCst);
    #[cfg(not(test))]
    false
}

unsafe extern "system" fn hook(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        HOOK_EVENTS.fetch_add(1, Ordering::Relaxed);
        if ACTIVE.load(Ordering::SeqCst) && (testing() || ours_in_front()) {
            let k = &*(lparam as *const KBDLLHOOKSTRUCT);
            // Keys typed by other programs (on-screen keyboards, automation) are left alone.
            if k.flags & LLKHF_INJECTED == 0 || testing() {
                let down = matches!(wparam as u32, WM_KEYDOWN | WM_SYSKEYDOWN);
                match usage_for(k.vkCode, k.scanCode, k.flags & LLKHF_EXTENDED != 0) {
                    Some(Some(u)) => {
                        if let Some(tx) = TX.get() {
                            let _ = tx.send((u, down));
                        }
                        return 1;
                    }
                    // A key Windows makes up (e.g. the Ctrl it adds to AltGr): swallow it.
                    Some(None) => return 1,
                    // Keys the server has no use for (media keys and the like) stay with Windows.
                    None => {}
                }
            }
        }
    }
    CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam)
}

/// The USB key code (HID usage) for a key, from its virtual-key code and scan code.
/// `Some(None)` means "swallow it, send nothing"; `None` means "not ours, let Windows have it".
fn usage_for(vk: u32, scan: u32, extended: bool) -> Option<Option<u8>> {
    // AltGr arrives as a made-up left Ctrl (scan code 0x21D) followed by right Alt.
    if scan & 0x200 != 0 {
        return Some(None);
    }
    // The extra left Shift that Windows adds around some extended keys (arrows with Num Lock
    // on, Print Screen): it comes flagged as extended, which the real left Shift never is.
    if extended && scan & 0xFF == 0x2A {
        return Some(None);
    }
    // Modifiers and a few odd keys are clearer by their virtual-key code.
    let by_vk = match vk {
        0xA0 => Some(0xE1), // left Shift
        0xA1 => Some(0xE5), // right Shift
        0xA2 => Some(0xE0), // left Ctrl
        0xA3 => Some(0xE4), // right Ctrl
        0xA4 => Some(0xE2), // left Alt
        0xA5 => Some(0xE6), // right Alt
        0x5B => Some(0xE3), // left Windows key
        0x5C => Some(0xE7), // right Windows key
        0x5D => Some(0x65), // Menu (application) key
        0x90 => Some(0x53), // Num Lock
        0x13 => Some(0x48), // Pause
        0x2C => Some(0x46), // Print Screen
        _ => None,
    };
    if let Some(u) = by_vk {
        return Some(Some(u));
    }
    let mut scan = scan & 0xFF;
    let mut extended = extended;
    if scan == 0 {
        // No scan code given: work it out from the virtual key.
        let sc = unsafe { MapVirtualKeyW(vk, MAPVK_VK_TO_VSC_EX) };
        scan = sc & 0xFF;
        extended = sc & 0xFF00 == 0xE000;
    }
    usage_for_scan(scan, extended).map(Some)
}

/// Scan code (set 1, as Windows reports it) to USB key code.
fn usage_for_scan(scan: u32, extended: bool) -> Option<u8> {
    if extended {
        return Some(match scan {
            0x1C => 0x58, // keypad Enter
            0x1D => 0xE4, // right Ctrl
            0x35 => 0x54, // keypad /
            0x37 => 0x46, // Print Screen
            0x38 => 0xE6, // right Alt
            0x46 => 0x48, // Ctrl+Break
            0x47 => 0x4A, // Home
            0x48 => 0x52, // Up
            0x49 => 0x4B, // Page Up
            0x4B => 0x50, // Left
            0x4D => 0x4F, // Right
            0x4F => 0x4D, // End
            0x50 => 0x51, // Down
            0x51 => 0x4E, // Page Down
            0x52 => 0x49, // Insert
            0x53 => 0x4C, // Delete
            0x5B => 0xE3, // left Windows key
            0x5C => 0xE7, // right Windows key
            0x5D => 0x65, // Menu key
            0x5E => 0x66, // Power
            _ => return None,
        });
    }
    Some(match scan {
        0x01 => 0x29, // Esc
        0x02..=0x0A => 0x1E + (scan - 0x02) as u8, // 1 to 9
        0x0B => 0x27, // 0
        0x0C => 0x2D, // -
        0x0D => 0x2E, // =
        0x0E => 0x2A, // Backspace
        0x0F => 0x2B, // Tab
        0x10 => 0x14, // Q
        0x11 => 0x1A, // W
        0x12 => 0x08, // E
        0x13 => 0x15, // R
        0x14 => 0x17, // T
        0x15 => 0x1C, // Y
        0x16 => 0x18, // U
        0x17 => 0x0C, // I
        0x18 => 0x12, // O
        0x19 => 0x13, // P
        0x1A => 0x2F, // [
        0x1B => 0x30, // ]
        0x1C => 0x28, // Enter
        0x1D => 0xE0, // left Ctrl
        0x1E => 0x04, // A
        0x1F => 0x16, // S
        0x20 => 0x07, // D
        0x21 => 0x09, // F
        0x22 => 0x0A, // G
        0x23 => 0x0B, // H
        0x24 => 0x0D, // J
        0x25 => 0x0E, // K
        0x26 => 0x0F, // L
        0x27 => 0x33, // ;
        0x28 => 0x34, // '
        0x29 => 0x35, // `
        0x2A => 0xE1, // left Shift
        0x2B => 0x31, // backslash
        0x2C => 0x1D, // Z
        0x2D => 0x1B, // X
        0x2E => 0x06, // C
        0x2F => 0x19, // V
        0x30 => 0x05, // B
        0x31 => 0x11, // N
        0x32 => 0x10, // M
        0x33 => 0x36, // ,
        0x34 => 0x37, // .
        0x35 => 0x38, // /
        0x36 => 0xE5, // right Shift
        0x37 => 0x55, // keypad *
        0x38 => 0xE2, // left Alt
        0x39 => 0x2C, // Space
        0x3A => 0x39, // Caps Lock
        0x3B..=0x44 => 0x3A + (scan - 0x3B) as u8, // F1 to F10
        0x45 => 0x53, // Num Lock
        0x46 => 0x47, // Scroll Lock
        0x47 => 0x5F, // keypad 7
        0x48 => 0x60, // keypad 8
        0x49 => 0x61, // keypad 9
        0x4A => 0x56, // keypad -
        0x4B => 0x5C, // keypad 4
        0x4C => 0x5D, // keypad 5
        0x4D => 0x5E, // keypad 6
        0x4E => 0x57, // keypad +
        0x4F => 0x59, // keypad 1
        0x50 => 0x5A, // keypad 2
        0x51 => 0x5B, // keypad 3
        0x52 => 0x62, // keypad 0
        0x53 => 0x63, // keypad .
        0x56 => 0x64, // the extra key beside left Shift on European keyboards
        0x57 => 0x44, // F11
        0x58 => 0x45, // F12
        0x70 => 0x88, // Japanese Katakana/Hiragana
        0x73 => 0x87, // Japanese Ro
        0x79 => 0x8A, // Japanese Henkan
        0x7B => 0x8B, // Japanese Muhenkan
        0x7D => 0x89, // Japanese Yen
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_digits_and_arrows() {
        assert_eq!(usage_for_scan(0x1E, false), Some(0x04)); // A
        assert_eq!(usage_for_scan(0x2C, false), Some(0x1D)); // Z
        assert_eq!(usage_for_scan(0x02, false), Some(0x1E)); // 1
        assert_eq!(usage_for_scan(0x0B, false), Some(0x27)); // 0
        assert_eq!(usage_for_scan(0x3B, false), Some(0x3A)); // F1
        assert_eq!(usage_for_scan(0x44, false), Some(0x43)); // F10
        assert_eq!(usage_for_scan(0x48, true), Some(0x52)); // Up
        assert_eq!(usage_for_scan(0x48, false), Some(0x60)); // keypad 8
    }

    #[test]
    fn windows_key_and_altgr() {
        assert_eq!(usage_for(0x5B, 0x5B, true), Some(Some(0xE3)));
        assert_eq!(usage_for(0xA2, 0x21D, false), Some(None));
        assert_eq!(usage_for(0xA0, 0x2A, false), Some(Some(0xE1))); // left Shift
        assert_eq!(usage_for(0xA0, 0x2A, true), Some(None)); // the made-up Shift
    }

    #[test]
    fn laptop_arrows_and_the_keys_around_them() {
        // Arrows, the block above them and their keypad twins (a ThinkPad has no keypad, but
        // its arrows and Home/End/PgUp/PgDn come as the same extended keys).
        let cases = [
            (0x26, 0x48, true, 0x52), // Up
            (0x28, 0x50, true, 0x51), // Down
            (0x25, 0x4B, true, 0x50), // Left
            (0x27, 0x4D, true, 0x4F), // Right
            (0x24, 0x47, true, 0x4A), // Home
            (0x23, 0x4F, true, 0x4D), // End
            (0x21, 0x49, true, 0x4B), // Page Up
            (0x22, 0x51, true, 0x4E), // Page Down
            (0x2D, 0x52, true, 0x49), // Insert
            (0x2E, 0x53, true, 0x4C), // Delete
            (0x0D, 0x1C, false, 0x28), // Enter
            (0x0D, 0x1C, true, 0x58), // keypad Enter
            (0x1B, 0x01, false, 0x29), // Esc
            (0x7A, 0x57, false, 0x44), // F11
            (0x7B, 0x58, false, 0x45), // F12
            (0x70, 0x3B, false, 0x3A), // F1
            (0x77, 0x42, false, 0x41), // F8
            (0x79, 0x44, false, 0x43), // F10
            (0x20, 0x39, false, 0x2C), // Space
        ];
        for (vk, scan, ext, want) in cases {
            assert_eq!(usage_for(vk, scan, ext), Some(Some(want)), "vk {vk:#x} scan {scan:#x}");
        }
    }

    #[test]
    fn arrows_with_num_lock_on_send_no_extra_shift() {
        // With Num Lock on, Windows wraps an arrow in a made-up Shift (flagged extended):
        // only the arrow itself may reach the server.
        let seq = [(0xA0, 0x2A, true), (0x28, 0x50, true), (0xA0, 0x2A, true)];
        let sent: Vec<_> = seq.iter().filter_map(|&(vk, sc, ext)| usage_for(vk, sc, ext).flatten()).collect();
        assert_eq!(sent, vec![0x51]);
    }

    #[test]
    fn a_key_with_no_scan_code_is_worked_out_from_its_virtual_key() {
        // Some keyboard drivers and remapping tools give no scan code.
        #[cfg(windows)]
        assert_eq!(usage_for(0x41, 0, false), Some(Some(0x04))); // A
        // Media keys have no USB key code here and stay with Windows.
        assert_eq!(usage_for_scan(0x22, true), None);
    }

    #[test]
    fn every_letter_and_digit_has_its_own_code() {
        let mut seen = std::collections::BTreeSet::new();
        for scan in (0x02..=0x0B).chain(0x10..=0x19).chain(0x1E..=0x26).chain(0x2C..=0x32) {
            let u = usage_for_scan(scan, false).unwrap();
            assert!(seen.insert(u), "scan {scan:#x} gives {u:#x} twice");
        }
        assert_eq!(seen.len(), 36);
    }

    /// The real hook on a real Windows desktop: keys typed with SendInput are caught, turned
    /// into USB key codes, kept from Windows, and still caught after the hook is put back.
    #[cfg(windows)]
    #[test]
    fn the_hook_catches_keys_on_a_real_desktop() {
        use std::time::{Duration, Instant};
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
            SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP,
        };

        fn press(vk: u16, scan: u16, extended: bool) -> u32 {
            let mut inputs = [false, true].map(|up| {
                let mut flags = if extended { KEYEVENTF_EXTENDEDKEY } else { 0 };
                if up {
                    flags |= KEYEVENTF_KEYUP;
                }
                INPUT {
                    r#type: INPUT_KEYBOARD,
                    Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: 0 } },
                }
            });
            unsafe { SendInput(2, inputs.as_mut_ptr(), std::mem::size_of::<INPUT>() as i32) }
        }
        fn key(vk: u16, scan: u16, up: bool) {
            let mut i = [INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: vk, wScan: scan, dwFlags: if up { KEYEVENTF_KEYUP } else { 0 }, time: 0, dwExtraInfo: 0 } },
            }];
            unsafe { SendInput(1, i.as_mut_ptr(), std::mem::size_of::<INPUT>() as i32) };
        }
        // What reached the stand-in adapter: (USB key code, pressed, all keys up).
        let (tx, rx) = channel::<Vec<u8>>();
        let caught = |want: usize| -> Vec<(u8, bool, bool)> {
            let until = Instant::now() + Duration::from_secs(2);
            let mut got = Vec::new();
            while got.len() < want && Instant::now() < until {
                if let Ok(m) = rx.recv_timeout(Duration::from_millis(20)) {
                    got.push((m[1], m[3] != 0, m[4] != 0));
                }
            }
            got
        };

        TESTING.store(true, Ordering::SeqCst);
        start(&egui::Context::default());
        let until = Instant::now() + Duration::from_secs(2);
        while !running() && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(running(), "the hook didn't go in");
        connect(Some((tx.clone(), false)));
        set_active(true);

        // A key reaches the adapter straight from the hook, with no window drawing frames.
        let events_before = hook_events();
        let typed = Instant::now();
        assert_eq!(press(0x28, 0x50, true), 2, "SendInput found no desktop to type on");
        assert_eq!(caught(2), vec![(0x51, true, false), (0x51, false, true)], "Down arrow");
        assert!(hook_events() != events_before, "hook_events should advance");
        let took = typed.elapsed();
        eprintln!("Down arrow pressed and let go reached the adapter in {took:?}");
        assert!(took < Duration::from_millis(100), "took {took:?}");
        // "All keys up" is said once more, 100 ms later.
        assert_eq!(caught(1), vec![(0x51, false, true)], "all up again");
        press(0x41, 0x1E, false);
        assert_eq!(caught(2), vec![(0x04, true, false), (0x04, false, true)], "A");
        assert_eq!(caught(1), vec![(0x04, false, true)], "all up again");

        // A fallback key press fed from the window pairs cleanly with its release from the hook.
        feed_key(0x05, true);
        assert_eq!(caught(1), vec![(0x05, true, false)], "fallback B down");
        key(0x42, 0x30, true); // B up via hook
        assert_eq!(caught(1), vec![(0x05, false, true)], "hook B up");
        assert_eq!(caught(1), vec![(0x05, false, true)], "all up again");

        // Put the hook back, as the app does when the server takes the keyboard again.
        rearm();
        std::thread::sleep(Duration::from_millis(200));
        assert!(running());
        press(0x26, 0x48, true);
        assert_eq!(caught(2), vec![(0x52, true, false), (0x52, false, true)], "Up arrow after rearm");
        let _ = caught(1);

        // A key still down when the server stops having the keyboard is let go.
        key(0x10, 0x2A, false); // Shift down
        assert_eq!(caught(1), vec![(0xE1, true, false)]);
        assert!(holding());
        set_active(false);
        connect(None);
        assert_eq!(caught(1), vec![(0xE1, false, true)], "Shift let go");
        key(0x10, 0x2A, true); // to Windows now

        // Ctrl+Alt+Shift gives the keyboard back.
        connect(Some((tx.clone(), false)));
        set_active(true);
        key(0xA2, 0x1D, false);
        key(0xA4, 0x38, false);
        key(0xA0, 0x2A, false);
        let got = caught(6);
        assert_eq!(got.len(), 6, "{got:?}");
        assert!(got[3..].iter().all(|k| !k.1));
        assert!(take_released());
        for (vk, sc) in [(0xA0, 0x2A), (0xA4, 0x38), (0xA2, 0x1D)] {
            key(vk, sc, true); // the hook let go of the keyboard: these go to Windows
        }

        // Inactive: keys stay with Windows.
        press(0x10, 0x2A, false);
        std::thread::sleep(Duration::from_millis(200));
        // (Only the second "all keys up" from Ctrl+Alt+Shift may still come.)
        assert!(rx.try_iter().all(|m| m[3] == 0 && m[4] != 0));
        connect(None);
        TESTING.store(false, Ordering::SeqCst);
    }

}
