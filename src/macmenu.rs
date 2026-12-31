//! The Mac menu bar (App, View, Server, Window menus) with the standard items and shortcuts.
//! Every command in the floating toolbar is also here, as Apple's guidelines ask.
//!
//! Only a few Command shortcuts are used (⌘, ⌘Q ⌘H ⌘M ⌃⌘F): every other Command key press
//! goes to the server as its Windows key, so menu shortcuts must not take them.
//! On other systems this module does nothing.

/// Something chosen from the menu bar.
#[allow(dead_code)] // some are only reachable from the Mac menu bar
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Settings,
    CheckUpdates,
    Snapshot,
    ToggleRecordClip,
    SaveRollingClip,
    TypeText,
    TypeClipboard,
    /// Text from Screen: read the text in part of the picture and copy it.
    CopyText,
    FitWindow,
    ActualSize,
    ZoomIn,
    ZoomOut,
    TogglePinToolbar,
    ToggleKeyboard,
    ToggleFullScreen,
    CtrlAltDel,
    WindowsKey,
    CapsLock,
    NumLock,
    ScrollLock,
    BootKey(usize),
    StopBootKey,
    ToggleKeepAwake,
    ToggleAudio,
    AutoAdjust,
    /// Openterface KVM-Go: move its USB drive to the other side.
    ToggleDrive,
    ReplugKeyboard,
    Connect,
    Disconnect,
}

/// What the menu items should show (ticks, enabled) this frame.
#[derive(Clone, PartialEq, Default)]
pub struct MenuState {
    pub connected: bool,
    pub openterface: bool,
    pub drive_on_server: Option<bool>,
    pub fit: bool,
    pub actual: bool,
    pub pin_toolbar: bool,
    pub keyboard: bool,
    pub fullscreen: bool,
    pub boot_running: bool,
    pub recording: bool,
    pub has_rolling: bool,
    pub keep_awake: bool,
    pub audio_on: bool,
    /// Caps / Num / Scroll Lock lights, as the server reports them.
    pub caps: bool,
    pub num: bool,
    pub scroll: bool,
}

#[cfg(target_os = "macos")]
mod imp {
    use super::{Action, MenuState};
    use muda::accelerator::{Accelerator, Code, Modifiers};
    use muda::{AboutMetadata, CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};

    pub struct MacMenu {
        _menu: Menu,
        items: Vec<(String, Action)>,
        fit: CheckMenuItem,
        actual: CheckMenuItem,
        pin_toolbar: CheckMenuItem,
        keyboard: MenuItem,
        fullscreen: MenuItem,
        record_clip: MenuItem,
        save_rolling: MenuItem,
        keep_awake: CheckMenuItem,
        audio: CheckMenuItem,
        locks: [CheckMenuItem; 3],
        server_items: Vec<MenuItem>,
        auto: MenuItem,
        drive: MenuItem,
        connect: MenuItem,
        disconnect: MenuItem,
        stop_boot: MenuItem,
        last: Option<MenuState>,
    }

    impl MacMenu {
        pub fn install(ctx: &eframe::egui::Context, boot_keys: &[&str]) -> Option<MacMenu> {
            let mut items = Vec::new();
            let mut item = |label: &str, action: Action, acc: Option<Accelerator>| {
                let m = MenuItem::new(label, true, acc);
                items.push((m.id().0.clone(), action));
                m
            };
            let settings = item("Settings…", Action::Settings, Some(Accelerator::new(Some(Modifiers::META), Code::Comma)));
            let check_updates = item("Check for Updates…", Action::CheckUpdates, None);
            let snapshot = item("Save Snapshot to Desktop", Action::Snapshot, None);
            let record_clip = item("Start Recording Clip", Action::ToggleRecordClip, None);
            let save_rolling = item("Save Last 15 Seconds", Action::SaveRollingClip, None);
            let type_text = item("Type Text on Server…", Action::TypeText, None);
            let type_clipboard = item("Type Clipboard on Server", Action::TypeClipboard, None);
            let copy_text = item("Copy Text from Screen", Action::CopyText, None);
            let zoom_in = item("Zoom In", Action::ZoomIn, None);
            let zoom_out = item("Zoom Out", Action::ZoomOut, None);
            let ctrl_alt_del = item("Send Ctrl-Alt-Delete", Action::CtrlAltDel, None);
            let win = item("Send Windows Key", Action::WindowsKey, None);
            let drive = item("Move USB Drive to Server", Action::ToggleDrive, None);
            let auto = item("Auto-Adjust Picture", Action::AutoAdjust, None);
            let replug = item("Reconnect Keyboard and Mouse", Action::ReplugKeyboard, None);
            let connect = item("Connect", Action::Connect, None);
            let disconnect = item("Disconnect", Action::Disconnect, None);
            let stop_boot = item("Stop Tapping", Action::StopBootKey, None);
            let boot_items: Vec<MenuItem> = boot_keys
                .iter()
                .enumerate()
                .map(|(i, k)| item(&format!("Keep Tapping {k}"), Action::BootKey(i), None))
                .collect();
            let fullscreen = item("Enter Full Screen", Action::ToggleFullScreen,
                Some(Accelerator::new(Some(Modifiers::META | Modifiers::CONTROL), Code::KeyF)));
            let keyboard = item("Show Keyboard", Action::ToggleKeyboard, None);

            let mut check = |label: &str, action: Action| {
                let m = CheckMenuItem::new(label, true, false, None);
                items.push((m.id().0.clone(), action));
                m
            };
            let fit = check("Fit to Window", Action::FitWindow);
            let actual = check("Actual Size (100%)", Action::ActualSize);
            let pin_toolbar = check("Keep Toolbar Visible", Action::TogglePinToolbar);
            let keep_awake = check("Keep Server Awake (Mouse Jiggler)", Action::ToggleKeepAwake);
            let audio = check("Monitor HDMI/DP Audio", Action::ToggleAudio);
            // Ticked while the server's keyboard light is on.
            let caps = check("Caps Lock", Action::CapsLock);
            let num = check("Num Lock", Action::NumLock);
            let scroll = check("Scroll Lock", Action::ScrollLock);

            let menu = Menu::new();
            let about = AboutMetadata {
                name: Some("Crash Cart Console".into()),
                version: Some(env!("CARGO_PKG_VERSION").into()),
                comments: Some("The server's screen, keyboard and mouse through a USB crash cart dongle.".into()),
                ..Default::default()
            };
            let app = Submenu::with_items("Crash Cart Console", true, &[
                &PredefinedMenuItem::about(Some("About Crash Cart Console"), Some(about)),
                &check_updates,
                &PredefinedMenuItem::separator(),
                &settings,
                &PredefinedMenuItem::separator(),
                &PredefinedMenuItem::services(None),
                &PredefinedMenuItem::separator(),
                &PredefinedMenuItem::hide(None),
                &PredefinedMenuItem::hide_others(None),
                &PredefinedMenuItem::show_all(None),
                &PredefinedMenuItem::separator(),
                &PredefinedMenuItem::quit(None),
            ]).ok()?;
            let file = Submenu::with_items("File", true, &[
                &snapshot,
                &PredefinedMenuItem::separator(),
                &record_clip,
                &save_rolling,
            ]).ok()?;
            let edit = Submenu::with_items("Edit", true, &[
                &PredefinedMenuItem::copy(None),
                &PredefinedMenuItem::paste(None),
                &PredefinedMenuItem::select_all(None),
                &PredefinedMenuItem::separator(),
                &copy_text,
                &type_text,
                &type_clipboard,
            ]).ok()?;
            let view = Submenu::with_items("View", true, &[
                &fit,
                &actual,
                &zoom_in,
                &zoom_out,
                &PredefinedMenuItem::separator(),
                &pin_toolbar,
                &keyboard,
                &PredefinedMenuItem::separator(),
                &fullscreen,
            ]).ok()?;
            let boot = Submenu::new("One-Tap Key", true);
            for b in &boot_items {
                boot.append(b).ok()?;
            }
            boot.append(&PredefinedMenuItem::separator()).ok()?;
            boot.append(&stop_boot).ok()?;
            let server = Submenu::with_items("Server", true, &[
                &ctrl_alt_del,
                &win,
                &PredefinedMenuItem::separator(),
                &caps,
                &num,
                &scroll,
                &PredefinedMenuItem::separator(),
                &boot,
                &keep_awake,
                &PredefinedMenuItem::separator(),
                &drive,
                &audio,
                &auto,
                &replug,
                &PredefinedMenuItem::separator(),
                &connect,
                &disconnect,
            ]).ok()?;
            let window = Submenu::with_items("Window", true, &[
                &PredefinedMenuItem::minimize(None),
                &PredefinedMenuItem::maximize(Some("Zoom")),
                &PredefinedMenuItem::separator(),
                &PredefinedMenuItem::bring_all_to_front(None),
            ]).ok()?;
            menu.append_items(&[&app, &file, &edit, &view, &server, &window]).ok()?;
            menu.init_for_nsapp();
            window.set_as_windows_menu_for_nsapp();

            // Wake the window when something is chosen.
            let c = ctx.clone();
            MenuEvent::set_event_handler(Some(move |e: MenuEvent| {
                PENDING.lock().unwrap().push(e.id.0);
                c.request_repaint();
            }));

            let mut server_items = vec![ctrl_alt_del, win, replug, type_text, type_clipboard, copy_text, snapshot, zoom_in, zoom_out];
            server_items.extend(boot_items);
            Some(MacMenu {
                _menu: menu,
                items,
                fit,
                actual,
                pin_toolbar,
                keyboard,
                fullscreen,
                record_clip,
                save_rolling,
                keep_awake,
                audio,
                locks: [caps, num, scroll],
                server_items,
                auto,
                drive,
                connect,
                disconnect,
                stop_boot,
                last: None,
            })
        }

        /// What was chosen since the last call.
        pub fn poll(&mut self) -> Vec<Action> {
            let ids = std::mem::take(&mut *PENDING.lock().unwrap());
            if !ids.is_empty() {
                // A check item ticks itself when chosen; put every tick back in step next sync.
                self.last = None;
            }
            ids.iter().filter_map(|id| self.items.iter().find(|(i, _)| i == id).map(|(_, a)| *a)).collect()
        }

        /// Keep ticks and greyed-out items in step with the app.
        pub fn sync(&mut self, s: &MenuState) {
            if self.last.as_ref() == Some(s) {
                return;
            }
            self.fit.set_checked(s.fit);
            self.actual.set_checked(s.actual);
            self.pin_toolbar.set_checked(s.pin_toolbar);
            // Show/hide and enter/exit items say what choosing them will do.
            self.keyboard.set_text(if s.keyboard { "Hide Keyboard" } else { "Show Keyboard" });
            self.fullscreen.set_text(if s.fullscreen { "Exit Full Screen" } else { "Enter Full Screen" });
            self.record_clip.set_enabled(s.connected);
            self.record_clip.set_text(if s.recording { "Stop Recording Clip" } else { "Start Recording Clip" });
            self.save_rolling.set_enabled(s.connected && s.has_rolling);
            self.keep_awake.set_enabled(s.connected);
            self.keep_awake.set_checked(s.keep_awake);
            self.audio.set_enabled(s.connected && s.openterface);
            self.audio.set_checked(s.audio_on);
            for m in &self.server_items {
                m.set_enabled(s.connected);
            }
            self.auto.set_enabled(s.connected && !s.openterface);
            self.drive.set_enabled(s.connected && s.drive_on_server.is_some());
            self.drive.set_text(if s.drive_on_server == Some(true) {
                "Move USB Drive to This Mac"
            } else {
                "Move USB Drive to Server"
            });
            for (m, on) in self.locks.iter().zip([s.caps, s.num, s.scroll]) {
                m.set_enabled(s.connected);
                m.set_checked(s.connected && on);
            }
            self.connect.set_enabled(!s.connected);
            self.disconnect.set_enabled(s.connected);
            self.stop_boot.set_enabled(s.boot_running);
            self.last = Some(s.clone());
        }
    }

    static PENDING: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
}

#[cfg(not(target_os = "macos"))]
mod imp {
    use super::{Action, MenuState};
    pub struct MacMenu;
    impl MacMenu {
        pub fn install(_ctx: &eframe::egui::Context, _boot_keys: &[&str]) -> Option<MacMenu> {
            None
        }
        pub fn poll(&mut self) -> Vec<Action> {
            Vec::new()
        }
        pub fn sync(&mut self, _s: &MenuState) {}
    }
}

pub use imp::MacMenu;
