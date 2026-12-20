//! The app's commands and remembered choices, shared by the Mac chrome (`chrome.rs`) and the
//! Windows chrome (`fluent/chrome.rs`): what each menu or toolbar command does, the window
//! title, and the Settings choices saved between runs. How the commands look is up to each
//! chrome.

use super::*;
use crate::macmenu::{Action, MenuState};

#[derive(Clone, Copy, PartialEq, Default)]
pub(super) enum SettingsTab {
    #[default]
    General,
    Picture,
    Advanced,
}

impl SettingsTab {
    fn name(self) -> &'static str {
        match self {
            SettingsTab::General => "general",
            SettingsTab::Picture => "picture",
            SettingsTab::Advanced => "advanced",
        }
    }
    pub(super) fn from_name(n: &str) -> Self {
        match n {
            "picture" => SettingsTab::Picture,
            "advanced" => SettingsTab::Advanced,
            _ => SettingsTab::General,
        }
    }
}

impl Console {
    pub(super) fn mode_key(&self) -> String {
        format!("{}x{}@{}", self.st.w, self.st.h, self.st.hz)
    }

    /// The window title says what the window shows: the server's screen mode, like a
    /// document's name. A Mac leaves out the app's name, which its menu bar already shows;
    /// Windows puts the app's name after the document's, as "Document - App".
    pub(super) fn update_title(&mut self, ctx: &egui::Context) {
        let live = self.connected() && self.st.no_video == 0 && self.st.w > 0;
        let t = if cfg!(any(windows, feature = "fluent-preview")) {
            if live {
                format!("{}×{} · {} Hz - Crash Cart Console", self.st.w, self.st.h, self.st.hz)
            } else {
                "Crash Cart Console".to_string()
            }
        } else if live {
            format!("{}×{} · {} Hz", self.st.w, self.st.h, self.st.hz)
        } else if self.connected() {
            "Starting the Picture…".to_string()
        } else if self.auto_connect {
            "Looking for the Dongle…".to_string()
        } else {
            "Not Connected".to_string()
        };
        if t != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(t.clone()));
            self.title = t;
        }
    }

    // ------------------------------------------------------------ commands
    pub(super) fn run_action(&mut self, ctx: &egui::Context, a: Action) {
        let on = self.connected();
        match a {
            Action::Settings => self.show_settings = true,
            Action::Snapshot if on => self.snapshot(),
            Action::TypeText if on => {
                self.show_type = true;
                self.type_focus = true;
                self.kb_focus = false;
            }
            Action::CopyText if on => self.start_text_grab(ctx),
            Action::FitWindow => self.zoom = Zoom::Fit,
            Action::ActualSize => self.zoom = Zoom::Scale(1.0),
            Action::ToggleKeyboard => self.show_keyboard = !self.show_keyboard,
            Action::ToggleFullScreen => {
                self.fullscreen = !self.fullscreen;
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));
            }
            Action::CtrlAltDel if on => self.press_sequence(&[proto::LCTRL, proto::LALT, 0x4C]),
            Action::WindowsKey if on => self.press_sequence(&[proto::LWIN]),
            Action::CapsLock if on => self.press_sequence(&[0x39]),
            Action::NumLock if on => self.press_sequence(&[0x53]),
            Action::ScrollLock if on => self.press_sequence(&[0x47]),
            Action::BootKey(i) if on => self.start_boot_key(i),
            Action::StopBootKey => self.repeat = None,
            Action::AutoAdjust if on && self.openterface() => {
                self.message = format!("The {}'s picture is digital, so it needs no adjusting.", self.adapter_name());
            }
            Action::AutoAdjust if on => {
                self.cmd(b'p');
                self.message = "Adjusting the picture…".into();
            }
            Action::ReplugKeyboard if on => self.cmd(b'h'),
            Action::ToggleDrive if on && self.has_drive() => self.set_drive(self.st.drive_on_server != Some(true)),
            Action::Connect => {
                self.auto_connect = true;
                self.try_connect(true);
            }
            Action::Disconnect => {
                self.auto_connect = false;
                self.repeat = None;
                self.disconnect("Disconnected.");
            }
            _ => {}
        }
    }

    /// Remember the Settings choices (and the last pane shown) for next time, whenever one
    /// changes.
    pub(super) fn save_prefs(&mut self) {
        if self.screenshot.is_some() {
            return;
        }
        let now = format!(
            "{}|{}|{}|{}|{}|{}",
            self.repeat_key, self.repeat_every, self.mouse_hz, self.sensitivity, self.lefty, self.settings_tab.name()
        );
        if now == self.saved_prefs {
            return;
        }
        if !self.saved_prefs.is_empty() {
            files::save_many(&[
                ("one_tap_key", self.repeat_key.to_string()),
                ("one_tap_every", self.repeat_every.to_string()),
                ("mouse_hz", self.mouse_hz.to_string()),
                ("tracking_speed", self.sensitivity.to_string()),
                ("swap_buttons", self.lefty.to_string()),
                ("settings_pane", self.settings_tab.name().to_string()),
            ]);
        }
        self.saved_prefs = now;
    }

    pub(super) fn menu_state(&self) -> MenuState {
        MenuState {
            connected: self.connected(),
            openterface: self.openterface(),
            drive_on_server: if self.has_drive() { self.st.drive_on_server } else { None },
            fit: self.zoom == Zoom::Fit,
            keyboard: self.show_keyboard,
            fullscreen: self.fullscreen,
            boot_running: self.repeat.is_some(),
            caps: self.st.leds & proto::LED_CAPS != 0,
            num: self.st.leds & proto::LED_NUM != 0,
            scroll: self.st.leds & proto::LED_SCROLL != 0,
        }
    }

    pub(super) fn start_boot_key(&mut self, i: usize) {
        self.repeat_key = i.min(REPEAT_KEYS.len() - 1);
        let (n, u) = REPEAT_KEYS[self.repeat_key];
        let every = Duration::from_millis(REPEAT_EVERY[self.repeat_every].1);
        self.repeat = Some((u, every, Instant::now() - every, n.to_string()));
    }

}
