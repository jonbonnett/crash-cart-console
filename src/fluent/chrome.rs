//! The app's chrome on Windows, following Microsoft's Fluent 2 design system and Windows
//! controls guidance (https://learn.microsoft.com/en-us/windows/apps/develop/ui/controls/;
//! see `fluent/theme.rs` for colour, type, spacing, shapes and elevation):
//!
//! - A floating **command bar** over the top of the picture. The commands used most are on the
//!   bar; the rest are in its "See more" (…) **menu**, as Fluent's CommandBar does. Labels are
//!   in sentence case, keys are written the Windows way (Ctrl+Alt+Del), and tooltips name
//!   each command's shortcut.
//! - **Flyouts** (One-tap key, Type text) open under their button: 8 px corners, no arrow.
//! - **Settings** in a window of its own, laid out like Windows 11 Settings: a navigation pane
//!   (General, Picture, Advanced, About) and pages of setting cards with toggle switches,
//!   combo boxes and sliders.
//! - **Dialogs** (firmware update) as a Fluent ContentDialog: title, text, and the primary
//!   button first.
//! - Shortcuts while the server doesn't have the keyboard: F11 full screen, Esc to leave full
//!   screen, Ctrl+, for Settings.
//!
//! What the commands do is shared with the Mac (`commands.rs`); only the look is here.

use super::*;
use crate::macmenu::Action;
use crate::native;
use crate::theme::{
    self as fl, accent_hover, accent_press, accent_text, body, body_strong, caption, card, card_stroke, control, control_stroke,
    default_button, flyout_frame, on_accent, push_button, strong_stroke, subtitle, subtle_hover, subtle_press, tertiary, text_off,
    title, CONTROL_RADIUS, OVERLAY_RADIUS,
};
use egui::{Align, Align2, FontId, Layout, Response, Ui};

// ---------------------------------------------------------------- icons

/// Fluent System Icons used in the app (20 px designs).
#[derive(Clone, Copy, PartialEq)]
enum Glyph {
    Keyboard,
    TextField,
    ScanText,
    Tap,
    Fit,
    ActualSize,
    FullScreen,
    ExitFullScreen,
    Settings,
    More,
    Desktop,
    Image,
    Options,
    Dismiss,
    Checkmark,
    ChevronDown,
    ArrowUp,
    ArrowDown,
    ArrowLeft,
    ArrowRight,
    Warning,
    Info,
    Camera,
    Plug,
    Sync,
    UsbStick,
    Pin,
}

impl Glyph {
    /// The glyph's character in the regular and filled icon fonts.
    fn ch(self, filled: bool) -> char {
        let (regular, fill) = match self {
            Glyph::Keyboard => (0xF4B8, 0xF4C2),
            Glyph::TextField => (0xF7DF, 0xF7F7),
            Glyph::ScanText => (0xEA65, 0xEA6D),
            Glyph::Tap => (0xEC8D, 0xEC8B),
            Glyph::Fit => (0xF689, 0xF693),
            Glyph::ActualSize => (0xF70A, 0xF713),
            Glyph::FullScreen => (0xE684, 0xE691),
            Glyph::ExitFullScreen => (0xE687, 0xE694),
            Glyph::Settings => (0xF6A9, 0xF6B2),
            Glyph::More => (0xE824, 0xE832),
            Glyph::Desktop => (0xF359, 0xF359),
            Glyph::Image => (0xF488, 0xF48F),
            Glyph::Options => (0xF587, 0xF591),
            Glyph::Dismiss => (0xF369, 0xF369),
            Glyph::Checkmark => (0xF294, 0xF294),
            Glyph::ChevronDown => (0xF2A3, 0xF2A3),
            Glyph::ArrowUp => (0xF19B, 0xF19B),
            Glyph::ArrowDown => (0xF148, 0xF148),
            Glyph::ArrowLeft => (0xF15B, 0xF15B),
            Glyph::ArrowRight => (0xF181, 0xF181),
            Glyph::Warning => (0xF869, 0xF881),
            Glyph::Info => (0xF4A3, 0xF4AA),
            Glyph::Camera => (0xF254, 0xF254),
            Glyph::Plug => (0xF609, 0xF613),
            Glyph::Sync => (0xF190, 0xF190),
            Glyph::UsbStick => (0xF83F, 0xF857),
            Glyph::Pin => (0x0020, 0x0020),
        };
        char::from_u32(if filled { fill } else { regular }).unwrap_or(' ')
    }
}

/// Paint an icon centred on `at`, `size` px tall. Filled icons mark a selected state.
fn glyph(p: &egui::Painter, at: Pos2, g: Glyph, size: f32, color: Color32, filled: bool) {
    if g == Glyph::Pin {
        let k = size / 20.0;
        let pt = |x: f32, y: f32| at + Vec2::new(x, y) * k;
        let s = Stroke::new((1.5 * k).max(1.2), color);
        if filled {
            p.add(egui::Shape::convex_polygon(
                vec![pt(-1.5, -7.0), pt(6.5, 1.0), pt(1.5, 4.0), pt(-4.5, -2.0)],
                color,
                Stroke::NONE,
            ));
        } else {
            p.line_segment([pt(-1.5, -7.0), pt(6.0, 0.5)], s);
            p.line_segment([pt(0.0, -5.5), pt(-3.5, -2.0)], s);
            p.line_segment([pt(4.5, -1.0), pt(1.0, 2.5)], s);
            p.line_segment([pt(-4.5, -3.0), pt(2.0, 3.5)], s);
        }
        p.line_segment([pt(-1.5, 1.0), pt(-6.5, 6.0)], s);
        return;
    }
    let font = FontId::new(size, fl::icons(filled));
    let galley = p.layout_no_wrap(g.ch(filled).to_string(), font, color);
    // Centre the glyph's own box (the icons fill their em square).
    let r = galley.rect;
    let pos = at - Vec2::new(r.width() / 2.0, size / 2.0 + (r.height() - size) * 0.5);
    p.galley(pos, galley, color);
}

/// A compact clickable pill badge on the CommandBar (mouse mode, lock LEDs, recording, etc.).
fn status_pill(ui: &mut Ui, label: &str, fill: Color32, fg: Color32, tip: &str) -> Response {
    let b = egui::Button::new(RichText::new(label).font(caption()).color(fg))
        .fill(fill)
        .stroke(Stroke::NONE)
        .rounding(Rounding::same(CONTROL_RADIUS))
        .min_size(Vec2::new(0.0, 24.0));
    ui.add(b).on_hover_text(tip)
}

/// Name a control drawn here, so Narrator can read it.
fn name_it(resp: &Response, kind: egui::WidgetType, name: &str) {
    let enabled = resp.enabled();
    resp.widget_info(|| egui::WidgetInfo::labeled(kind, enabled, name));
}

/// Windows writes key combinations with plus signs (Ctrl+Alt+Del).
fn keys_label(s: &str) -> String {
    s.replace('-', "+")
}

// ---------------------------------------------------------------- controls

/// A command bar button (AppBarButton): an icon on a subtle background that shows on hover.
/// `on` is a toggled state (AppBarToggleButton): accent fill, filled icon. `open` shows that
/// the button's flyout or menu is open.
fn bar_button(ui: &mut Ui, g: Glyph, name: &str, tip: &str, on: bool, enabled: bool) -> Response {
    bar_button_open(ui, g, name, tip, on, false, enabled)
}

fn bar_button_open(ui: &mut Ui, g: Glyph, name: &str, tip: &str, on: bool, open: bool, enabled: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(40.0, 36.0), if enabled { Sense::click() } else { Sense::hover() });
    name_it(&resp, egui::WidgetType::Button, name);
    let p = ui.painter();
    let pressed = resp.is_pointer_button_down_on();
    let fill = match (on && enabled, enabled && resp.hovered(), pressed) {
        (true, _, true) => accent_press(),
        (true, true, _) => accent_hover(),
        (true, _, _) => accent(),
        (false, _, true) if enabled => subtle_press(),
        (false, true, _) => subtle_hover(),
        _ if open && enabled => subtle_press(),
        _ => Color32::TRANSPARENT,
    };
    p.rect_filled(rect, Rounding::same(CONTROL_RADIUS), fill);
    let c = if !enabled { text_off() } else if on { on_accent() } else { text() };
    glyph(p, rect.center(), g, 20.0, c, on);
    if resp.has_focus() {
        focus_ring(p, rect);
    }
    resp.on_hover_text(tip)
}

/// A command bar button with a text label.
fn bar_text_button(ui: &mut Ui, label: &str, tip: &str, enabled: bool) -> Response {
    let c = if enabled { text() } else { text_off() };
    let galley = ui.painter().layout_no_wrap(label.to_string(), body(), c);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(galley.size().x + 24.0, 36.0), if enabled { Sense::click() } else { Sense::hover() });
    name_it(&resp, egui::WidgetType::Button, label);
    let p = ui.painter();
    let fill = if !enabled {
        Color32::TRANSPARENT
    } else if resp.is_pointer_button_down_on() {
        subtle_press()
    } else if resp.hovered() {
        subtle_hover()
    } else {
        Color32::TRANSPARENT
    };
    p.rect_filled(rect, Rounding::same(CONTROL_RADIUS), fill);
    p.galley(rect.center() - galley.size() / 2.0, galley, c);
    if resp.has_focus() {
        focus_ring(p, rect);
    }
    resp.on_hover_text(tip)
}

/// Two toggle buttons joined into one control: the selected side is filled with the accent
/// colour (a checked ToggleButton), the other is a plain button. `tips` line up with `options`.
fn toggle_pair<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, options: &[(T, &str); 2], tips: &[&str; 2], enabled: bool) -> bool {
    let mut changed = false;
    let h = 32.0;
    let pad = 12.0;
    let widths: Vec<f32> = options.iter().map(|(_, l)| ui.painter().layout_no_wrap(l.to_string(), body(), text()).size().x + pad * 2.0).collect();
    let w = widths.iter().sum::<f32>().max(0.0);
    let (outer, _) = ui.allocate_exact_size(Vec2::new(w, 36.0), Sense::hover());
    let top = outer.center().y - h / 2.0;
    let mut x = outer.min.x;
    let r = CONTROL_RADIUS;
    for (i, ((v, label), bw)) in options.iter().zip(&widths).enumerate() {
        let rect = Rect::from_min_size(Pos2::new(x, top), Vec2::new(*bw, h));
        x += bw;
        let id = ui.id().with(("toggle-pair", i, *label));
        let resp = ui.interact(rect, id, if enabled { Sense::click() } else { Sense::hover() });
        let on = *value == *v;
        let spoken = format!("USB drive: {label}");
        resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::RadioButton, enabled, on, &spoken));
        let rounding = if i == 0 { Rounding { nw: r, sw: r, ne: 0.0, se: 0.0 } } else { Rounding { nw: 0.0, sw: 0.0, ne: r, se: r } };
        let pressed = resp.is_pointer_button_down_on();
        let fill = match (on, enabled && resp.hovered(), pressed) {
            (true, _, true) => accent_press(),
            (true, true, _) => accent_hover(),
            (true, _, _) => accent(),
            (false, _, true) => subtle_press(),
            (false, true, _) => subtle_hover(),
            _ => control(),
        };
        let p = ui.painter();
        p.rect_filled(rect, rounding, if enabled { fill } else { control() });
        let c = if !enabled { text_off() } else if on { on_accent() } else { text() };
        p.text(rect.center(), Align2::CENTER_CENTER, *label, body(), c);
        if resp.has_focus() {
            focus_ring(p, rect);
        }
        if resp.on_hover_text(tips[i]).clicked() && !on {
            *value = *v;
            changed = true;
        }
    }
    let frame = Rect::from_min_size(Pos2::new(outer.min.x, top), Vec2::new(w, h));
    let p = ui.painter();
    p.rect_stroke(frame, Rounding::same(r), Stroke::new(1.0_f32, control_stroke()));
    p.vline(outer.min.x + widths[0], (top + 1.0)..=(top + h - 1.0), Stroke::new(1.0_f32, control_stroke()));
    changed
}

/// A vertical separator between groups of command bar buttons (AppBarSeparator).
fn bar_separator(ui: &mut Ui) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(9.0, 36.0), Sense::hover());
    ui.painter().vline(r.center().x, (r.center().y - 10.0)..=(r.center().y + 10.0), Stroke::new(1.0_f32, fl::surface2()));
}

/// The keyboard focus ring: a 2 px outer line in the text colour.
fn focus_ring(p: &egui::Painter, r: Rect) {
    p.rect_stroke(r.expand(2.0), Rounding::same(CONTROL_RADIUS + 2.0), Stroke::new(2.0_f32, text()));
}

/// A check box: a 20 px square with 4 px corners, accent-filled with a check mark when on.
fn checkbox(ui: &mut Ui, on: &mut bool, label: &str) -> Response {
    let enabled = ui.is_enabled();
    let galley = ui.painter().layout_no_wrap(label.to_string(), body(), if enabled { text() } else { text_off() });
    let (rect, mut resp) = ui.allocate_exact_size(Vec2::new(20.0 + 8.0 + galley.size().x, 32.0), Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let checked = *on;
    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, enabled, checked, label));
    let p = ui.painter();
    let bx = Rect::from_center_size(Pos2::new(rect.min.x + 10.0, rect.center().y), Vec2::splat(20.0));
    if checked {
        let fill = if !enabled { text_off() } else if resp.is_pointer_button_down_on() { accent_press() } else if resp.hovered() { accent_hover() } else { accent() };
        p.rect_filled(bx, Rounding::same(CONTROL_RADIUS), fill);
        glyph(p, bx.center(), Glyph::Checkmark, 14.0, on_accent(), false);
    } else {
        let fill = if enabled && resp.hovered() { subtle_hover() } else { fl::alpha(control(), 128) };
        p.rect_filled(bx, Rounding::same(CONTROL_RADIUS), fill);
        p.rect_stroke(bx.shrink(0.5), Rounding::same(CONTROL_RADIUS), Stroke::new(1.0_f32, if enabled { strong_stroke() } else { text_off() }));
    }
    p.galley(Pos2::new(bx.max.x + 8.0, rect.center().y - galley.size().y / 2.0), galley, if enabled { text() } else { text_off() });
    if resp.has_focus() {
        focus_ring(p, bx);
    }
    resp
}

/// A radio button: a 20 px circle, accent-filled with a dot when chosen.
fn radio(ui: &mut Ui, chosen: bool, label: &str) -> Response {
    let enabled = ui.is_enabled();
    let galley = ui.painter().layout_no_wrap(label.to_string(), body(), if enabled { text() } else { text_off() });
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(20.0 + 8.0 + galley.size().x, 32.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::RadioButton, enabled, chosen, label));
    let p = ui.painter();
    let c = Pos2::new(rect.min.x + 10.0, rect.center().y);
    if chosen {
        p.circle_filled(c, 10.0, if enabled { accent() } else { text_off() });
        let dot = if resp.is_pointer_button_down_on() { 4.0 } else if resp.hovered() { 6.0 } else { 5.0 };
        p.circle_filled(c, dot, on_accent());
    } else {
        p.circle_filled(c, 10.0, if enabled && resp.hovered() { subtle_hover() } else { fl::alpha(control(), 128) });
        p.circle_stroke(c, 9.5, Stroke::new(1.0_f32, if enabled { strong_stroke() } else { text_off() }));
    }
    p.galley(Pos2::new(c.x + 18.0, rect.center().y - galley.size().y / 2.0), galley, if enabled { text() } else { text_off() });
    if resp.has_focus() {
        focus_ring(p, Rect::from_center_size(c, Vec2::splat(20.0)));
    }
    resp
}

/// A toggle switch (40×20 pill) with "On" or "Off" beside it, as in Windows Settings.
fn toggle(ui: &mut Ui, on: &mut bool, name: &str) -> Response {
    let enabled = ui.is_enabled();
    let word = if *on { "On" } else { "Off" };
    let galley = ui.painter().layout_no_wrap(word.to_string(), body(), if enabled { text() } else { text_off() });
    let (rect, mut resp) = ui.allocate_exact_size(Vec2::new(galley.size().x + 12.0 + 40.0, 32.0), Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let checked = *on;
    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, enabled, checked, name));
    let p = ui.painter();
    p.galley(Pos2::new(rect.min.x, rect.center().y - galley.size().y / 2.0), galley, if enabled { text() } else { text_off() });
    let track = Rect::from_min_size(Pos2::new(rect.max.x - 40.0, rect.center().y - 10.0), Vec2::new(40.0, 20.0));
    let t = ui.ctx().animate_bool_with_time(resp.id, checked, 0.12);
    let hover = enabled && resp.hovered();
    if checked {
        p.rect_filled(track, Rounding::same(10.0), if !enabled { text_off() } else if hover { accent_hover() } else { accent() });
    } else {
        p.rect_filled(track, Rounding::same(10.0), if hover { subtle_hover() } else { fl::alpha(control(), 128) });
        p.rect_stroke(track.shrink(0.5), Rounding::same(10.0), Stroke::new(1.0_f32, if enabled { strong_stroke() } else { text_off() }));
    }
    let knob = if hover || resp.is_pointer_button_down_on() { 7.0 } else { 6.0 };
    let x = egui::lerp((track.min.x + 10.0)..=(track.max.x - 10.0), t);
    p.circle_filled(Pos2::new(x, track.center().y), knob, if checked { on_accent() } else if enabled { muted() } else { text_off() });
    if resp.has_focus() {
        focus_ring(p, track);
    }
    resp
}

/// A slider: a 4 px rail filled with the accent colour up to the thumb, and a round thumb with
/// an accent centre. Returns the new value when it changes.
fn slider(ui: &mut Ui, id: &str, value: f64, range: std::ops::RangeInclusive<f64>, step: f64, name: &str) -> Option<f64> {
    let enabled = ui.is_enabled();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.spacing().slider_width, 32.0), Sense::click_and_drag());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    resp.widget_info(|| egui::WidgetInfo::slider(enabled, value, name));
    let (lo, hi) = (*range.start(), *range.end());
    let rail = Rect::from_min_max(Pos2::new(rect.min.x + 10.0, rect.center().y - 2.0), Pos2::new(rect.max.x - 10.0, rect.center().y + 2.0));
    let mut v = value;
    if let Some(pos) = resp.interact_pointer_pos() {
        if resp.dragged() || resp.clicked() || resp.drag_started() {
            let f = ((pos.x - rail.min.x) / rail.width()).clamp(0.0, 1.0) as f64;
            v = lo + f * (hi - lo);
        }
    }
    if resp.has_focus() {
        ui.input(|i| {
            if i.key_pressed(egui::Key::ArrowRight) || i.key_pressed(egui::Key::ArrowUp) {
                v += step;
            }
            if i.key_pressed(egui::Key::ArrowLeft) || i.key_pressed(egui::Key::ArrowDown) {
                v -= step;
            }
        });
    }
    v = ((v / step).round() * step).clamp(lo, hi);
    let p = ui.painter();
    let f = ((v - lo) / (hi - lo)) as f32;
    let x = rail.min.x + rail.width() * f;
    p.rect_filled(rail, Rounding::same(2.0), strong_stroke());
    p.rect_filled(Rect::from_min_max(rail.min, Pos2::new(x, rail.max.y)), Rounding::same(2.0), if enabled { accent() } else { text_off() });
    let c = Pos2::new(x, rail.center().y);
    p.circle_filled(c, 10.0, control());
    p.circle_stroke(c, 10.0, Stroke::new(1.0_f32, control_stroke()));
    let inner = if resp.is_pointer_button_down_on() { 5.0 } else if resp.hovered() { 7.0 } else { 6.0 };
    p.circle_filled(c, inner, if enabled { accent() } else { text_off() });
    if resp.has_focus() {
        focus_ring(p, Rect::from_center_size(c, Vec2::splat(20.0)));
    }
    let _ = id;
    (v != value).then_some(v)
}

/// The chevron of a combo box.
fn combo_icon(ui: &Ui, rect: Rect, _visuals: &egui::style::WidgetVisuals, _open: bool, _dir: egui::AboveOrBelow) {
    glyph(ui.painter(), rect.center(), Glyph::ChevronDown, 12.0, muted(), false);
}

/// A combo box: the chosen item shows in a standard control; the list marks the chosen item
/// with an accent bar, as Fluent lists do. Returns true when the choice changes.
fn combo(ui: &mut Ui, id: &str, chosen: &mut usize, items: &[String], width: f32) -> bool {
    let mut changed = false;
    let shown = items.get(*chosen).cloned().unwrap_or_default();
    egui::ComboBox::from_id_salt(id)
        .width(width)
        .height(320.0)
        .icon(combo_icon)
        .selected_text(shown)
        .show_ui(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for (i, item) in items.iter().enumerate() {
                if list_row(ui, item, i == *chosen).clicked() && i != *chosen {
                    *chosen = i;
                    changed = true;
                }
            }
        });
    changed
}

/// A row in a list or menu: subtle fill on hover, an accent bar on the leading edge when chosen.
fn list_row(ui: &mut Ui, label: &str, chosen: bool) -> Response {
    let w = ui.available_width().max(120.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 32.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, chosen, label));
    let p = ui.painter();
    let fill = if resp.is_pointer_button_down_on() {
        subtle_press()
    } else if resp.hovered() || chosen {
        subtle_hover()
    } else {
        Color32::TRANSPARENT
    };
    p.rect_filled(rect, Rounding::same(CONTROL_RADIUS), fill);
    if chosen {
        p.rect_filled(Rect::from_center_size(Pos2::new(rect.min.x + 1.5, rect.center().y), Vec2::new(3.0, 16.0)), Rounding::same(1.5), accent());
    }
    p.text(Pos2::new(rect.min.x + 12.0, rect.center().y), Align2::LEFT_CENTER, label, body(), text());
    if resp.has_focus() {
        focus_ring(p, rect.shrink(1.0));
    }
    resp
}

// ---------------------------------------------------------------- settings cards

/// A settings card, as in Windows 11 Settings: the setting's name and a short description on
/// the left, its control on the right.
fn card_row(ui: &mut Ui, name: &str, desc: &str, control: impl FnOnce(&mut Ui)) {
    card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        let avail = ui.available_width();
        let text_w = (avail * 0.55).min((avail - 236.0).max(140.0)).max(140.0);
        // The text's height, measured last frame, so text and control can both be centred.
        let id = ui.id().with(("card-text", name));
        let text_h = ui.ctx().data(|d| d.get_temp::<f32>(id)).unwrap_or(20.0);
        let row = Vec2::new(ui.available_width(), text_h.max(44.0));
        ui.allocate_ui_with_layout(row, Layout::left_to_right(Align::Center), |ui| {
            ui.set_min_size(row);
            let measured = ui
                .allocate_ui_with_layout(Vec2::new(text_w, text_h), Layout::top_down(Align::Min), |ui| {
                    ui.set_width(text_w);
                    card_text(ui, name, desc);
                })
                .response
                .rect
                .height();
            if (measured - text_h).abs() > 0.5 {
                ui.ctx().data_mut(|d| d.insert_temp(id, measured));
                ui.ctx().request_repaint();
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                control(ui);
            });
        });
    });
}

/// A settings card whose controls sit under its name and description.
fn card_block(ui: &mut Ui, name: &str, desc: &str, content: impl FnOnce(&mut Ui)) {
    card_frame().show(ui, |ui| {
        ui.set_width(ui.available_width());
        card_text(ui, name, desc);
        ui.add_space(8.0);
        content(ui);
    });
}

fn card_frame() -> egui::Frame {
    egui::Frame::none()
        .fill(card())
        .stroke(Stroke::new(1.0_f32, card_stroke()))
        .rounding(Rounding::same(CONTROL_RADIUS))
        .inner_margin(egui::Margin::symmetric(16.0, 12.0))
        .outer_margin(egui::Margin { left: 0.0, right: 0.0, top: 0.0, bottom: 4.0 })
}

fn card_text(ui: &mut Ui, name: &str, desc: &str) {
    ui.spacing_mut().item_spacing.y = 2.0;
    ui.label(RichText::new(name).font(body()).color(text()));
    if !desc.is_empty() {
        ui.add(egui::Label::new(RichText::new(desc).font(caption()).color(muted())).wrap());
    }
}

/// A group heading above some cards (Body Strong).
fn section(ui: &mut Ui, heading: &str) {
    ui.add_space(20.0);
    ui.label(RichText::new(heading).font(body_strong()).color(text()));
    ui.add_space(4.0);
}

// ---------------------------------------------------------------- the console's chrome

impl Console {
    /// (dot colour, short status) for the command bar.
    pub(super) fn status_line(&self) -> (Color32, String) {
        if !self.connected() {
            let t = if self.auto_connect { "Looking for the dongle…" } else { "Not connected" };
            return (if self.auto_connect { warn() } else { tertiary() }, t.to_string());
        }
        if self.st.no_video == 0 && self.st.w > 0 {
            let keys = if self.st.km_okay { "" } else { " · keyboard not attached" };
            return (good(), format!("{}×{} · {} Hz · {} fps{keys}", self.st.w, self.st.h, self.st.hz, self.shown_fps));
        }
        let why = if self.st.fpga_loading || self.st.no_video == 99 {
            "Starting…"
        } else {
            proto::NO_VIDEO_NAMES.get(self.st.no_video as usize).copied().unwrap_or("No picture")
        };
        (warn(), why.to_string())
    }

    /// Keyboard shortcuts, while the server doesn't have the keyboard.
    fn shortcuts(&mut self, ctx: &egui::Context) {
        if self.kb_focus && self.connected() {
            return;
        }
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::F11)) {
            self.run_action(ctx, Action::ToggleFullScreen);
        }
        let nothing_open = self.popup == 0 && !self.show_type && self.grab.text.is_none() && !ctx.memory(|m| m.any_popup_open());
        if self.fullscreen && nothing_open && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            self.run_action(ctx, Action::ToggleFullScreen);
        }
    }

    // ------------------------------------------------------------ command bar
    /// A floating command bar over the top of the picture. It shows while there's no
    /// picture, when the pointer comes near the top of the window, or while one of its
    /// flyouts is open; otherwise the server's screen has the whole window.
    pub(super) fn toolbar(&mut self, ctx: &egui::Context) {
        self.shortcuts(ctx);
        let live = self.connected() && self.st.no_video == 0;
        let pointer = ctx.input(|i| i.pointer.latest_pos());
        // While choosing an area for Copy text from screen, the bar keeps out of the way.
        let picking = self.grab.picking;
        let near_top = !self.locked && !picking && pointer.is_some_and(|p| p.y < 72.0);
        let over_bar = !picking && self.bar_rect.is_some_and(|r| pointer.is_some_and(|p| r.expand(12.0).contains(p)));
        let want = self.pin_toolbar
            || !live
            || near_top
            || over_bar
            || self.popup != 0
            || ctx.memory(|m| m.any_popup_open())
            || self.show_type
            || self.repeat.is_some()
            || self.recorder.recording
            || (self.grab.busy() && !picking);
        if want {
            self.bar_until = Instant::now() + Duration::from_millis(1200);
        }
        let shown = Instant::now() < self.bar_until;
        let a = ctx.animate_bool_with_time(egui::Id::new("bar-fade"), shown, 0.167);
        if a <= 0.0 {
            self.bar_rect = None;
            return;
        }
        if shown && !want {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        let on = self.connected();
        let r = egui::Area::new(egui::Id::new("bar"))
            .anchor(Align2::CENTER_TOP, Vec2::new(0.0, if fl::reduce_motion() { 12.0 } else { 12.0 - (1.0 - a) * 12.0 }))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                ui.set_opacity(a);
                flyout_frame().inner_margin(egui::Margin::same(4.0)).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 4.0;
                        let (dot, words) = self.status_line();
                        ui.add_space(8.0);
                        let (r, _) = ui.allocate_exact_size(Vec2::new(8.0, 36.0), Sense::hover());
                        ui.painter().circle_filled(r.center(), 4.0, dot);
                        let status = ui.label(RichText::new(words).font(caption()).color(muted()));
                        // The last message (or why the connection last dropped) stays readable
                        // here after its notice fades.
                        let note = if !self.connected() && !self.quiet_note.is_empty() { &self.quiet_note } else { &self.message };
                        if !note.is_empty() {
                            status.on_hover_text(note.as_str());
                        }
                        if live {
                            if !self.st.km_okay {
                                let _ = status_pill(
                                    ui,
                                    "No K/M",
                                    fl::alpha(warn(), 40),
                                    warn(),
                                    "Keyboard and mouse aren't reaching the server — check the USB cable to the server.",
                                );
                            }
                            let (mlabel, mtip) = if self.rel_mode {
                                ("Rel", "Relative mouse mode (select to switch to Absolute)")
                            } else {
                                ("Abs", "Absolute mouse mode (select to switch to Relative)")
                            };
                            if status_pill(ui, mlabel, subtle_hover(), text(), mtip).clicked() {
                                self.rel_mode = !self.rel_mode;
                                if !self.rel_mode {
                                    self.unlock(ctx);
                                }
                                self.send(proto::set_misc_msg("mouseRel", self.rel_mode as i32));
                            }
                            for (lbl, bit, act) in [
                                ("CAPS", proto::LED_CAPS, Action::CapsLock),
                                ("NUM", proto::LED_NUM, Action::NumLock),
                                ("SCR", proto::LED_SCROLL, Action::ScrollLock),
                            ] {
                                if self.st.leds & bit != 0
                                    && status_pill(ui, lbl, accent(), on_accent(), &format!("{lbl} Lock is on — select to toggle")).clicked()
                                {
                                    self.run_action(ctx, act);
                                }
                            }
                            if self.keep_awake
                                && status_pill(
                                    ui,
                                    "Awake",
                                    fl::alpha(good(), 40),
                                    good(),
                                    "Keep server awake is on (select to turn off)",
                                )
                                .clicked()
                            {
                                self.run_action(ctx, Action::ToggleKeepAwake);
                            }
                            if self.recorder.recording {
                                let secs = self.recorder.elapsed_secs();
                                let rec = format!("● Rec {}:{:02}", secs / 60, secs % 60);
                                if status_pill(
                                    ui,
                                    &rec,
                                    Color32::from_rgb(196, 43, 28),
                                    Color32::WHITE,
                                    "Recording screen clip (select to stop and save)",
                                )
                                .clicked()
                                {
                                    self.run_action(ctx, Action::ToggleRecordClip);
                                }
                                ctx.request_repaint_after(Duration::from_millis(500));
                            }
                        }
                        ui.add_space(4.0);
                        bar_separator(ui);
                        if let Some((_, _, _, label)) = self.repeat.clone() {
                            let b = egui::Button::new(RichText::new(format!("Tapping {label} · Stop")).color(on_accent()))
                                .fill(accent())
                                .rounding(Rounding::same(CONTROL_RADIUS))
                                .min_size(Vec2::new(0.0, 32.0));
                            if ui.add(b).on_hover_text("Stop tapping the key").clicked() {
                                self.repeat = None;
                            }
                            bar_separator(ui);
                        }
                        if bar_text_button(ui, "Ctrl+Alt+Del", "Send Ctrl+Alt+Del to the server", on).clicked() {
                            self.run_action(ctx, Action::CtrlAltDel);
                        }
                        bar_separator(ui);
                        let kb = if self.show_keyboard { "Hide keyboard" } else { "Show keyboard" };
                        if bar_button(ui, Glyph::Keyboard, kb, "On-screen keyboard", self.show_keyboard, on).clicked() {
                            self.run_action(ctx, Action::ToggleKeyboard);
                        }
                        let typ = bar_button_open(ui, Glyph::TextField, "Type text on server", "Type text on the server (paste a password or command)", false, self.show_type, on);
                        self.type_button = Some(typ.rect);
                        if typ.clicked() {
                            if self.show_type {
                                self.show_type = false;
                            } else {
                                self.popup = 0;
                                self.run_action(ctx, Action::TypeText);
                            }
                        }
                        let grab = bar_button_open(ui, Glyph::ScanText, "Copy text from screen", "Copy text from the screen: drag across text to read it and copy it", false, self.grab.busy(), on && live);
                        self.grab_button = Some(grab.rect);
                        if grab.clicked() {
                            if self.grab.picking {
                                self.cancel_text_grab();
                            } else {
                                self.run_action(ctx, Action::CopyText);
                            }
                        }
                        let tip = format!("One-tap key: keep tapping {} while the server starts, to open its setup or boot menu", REPEAT_KEYS[self.repeat_key].0);
                        let boot = bar_button_open(ui, Glyph::Tap, "One-tap key", &tip, self.repeat.is_some(), self.popup == 1, on);
                        if boot.clicked() {
                            self.toggle_popup(1);
                        }
                        bar_separator(ui);
                        if self.has_drive() {
                            ui.add_space(4.0);
                            let (r, resp) = ui.allocate_exact_size(Vec2::new(24.0, 36.0), Sense::hover());
                            name_it(&resp, egui::WidgetType::Label, "USB drive");
                            glyph(ui.painter(), r.center(), Glyph::UsbStick, 20.0, if on { muted() } else { text_off() }, false);
                            resp.on_hover_text("USB drive: the KVM-Go's microSD card shows up as a USB drive on one side at a time.");
                            ui.add_space(6.0);
                            let mut on_server = self.st.drive_on_server.unwrap_or(false);
                            let tips = [
                                "Use the USB drive on this PC. Eject it on the server first, so no files are lost.",
                                "Move the USB drive to the server. Eject it on this PC first, or files may be lost.",
                            ];
                            if toggle_pair(ui, &mut on_server, &[(false, "This PC"), (true, "Server")], &tips, on) {
                                self.set_drive(on_server);
                            }
                            ui.add_space(2.0);
                            bar_separator(ui);
                        }
                        let fit = self.zoom == Zoom::Fit;
                        let (g, name, tip) = match self.zoom {
                            Zoom::Fit => (Glyph::ActualSize, "Actual size", "Actual size (100%; Ctrl+scroll to zoom)".to_string()),
                            Zoom::Scale(s) => (
                                Glyph::Fit,
                                "Fit to window",
                                format!("Zoom {}% — select to fit window (Ctrl+scroll to zoom, middle-drag to pan)", (s * 100.0).round() as i32),
                            ),
                        };
                        if bar_button(ui, g, name, &tip, false, true).clicked() {
                            self.run_action(ctx, if fit { Action::ActualSize } else { Action::FitWindow });
                        }
                        let (g, name, tip) = if self.fullscreen {
                            (Glyph::ExitFullScreen, "Exit full screen", "Exit full screen (F11)")
                        } else {
                            (Glyph::FullScreen, "Full screen", "Full screen (F11)")
                        };
                        if bar_button(ui, g, name, tip, false, true).clicked() {
                            self.run_action(ctx, Action::ToggleFullScreen);
                        }
                        let pin_tip = if self.pin_toolbar {
                            "Toolbar pinned (select to auto-hide over live picture)"
                        } else {
                            "Pin toolbar so it stays visible over the live picture"
                        };
                        if bar_button(ui, Glyph::Pin, "Pin toolbar", pin_tip, self.pin_toolbar, true).clicked() {
                            self.run_action(ctx, Action::TogglePinToolbar);
                        }
                        let more = bar_button_open(ui, Glyph::More, "See more", "See more", false, self.popup == 2, true);
                        if more.clicked() {
                            self.toggle_popup(2);
                        }
                        self.boot_flyout(ctx, &boot);
                        self.more_menu(ctx, &more);
                    });
                });
            });
        self.bar_rect = Some(r.response.rect);
        self.type_flyout(ctx, r.response.rect);
    }

    fn toggle_popup(&mut self, which: u8) {
        self.popup = if self.popup == which { 0 } else { which };
        self.show_type = false;
    }

    /// Keeps a flyout centred under its button without clipping past either window edge.
    fn clamp_flyout_x(ctx: &egui::Context, center_x: f32, width: f32) -> f32 {
        let max_x = (ctx.screen_rect().max.x - width - 8.0).max(8.0);
        (center_x - width / 2.0).clamp(8.0, max_x)
    }

    /// A flyout under a command bar button. Light dismiss: closes on a click elsewhere or Esc.
    fn flyout(&mut self, ctx: &egui::Context, which: u8, button: &Response, width: f32, add: impl FnOnce(&mut Self, &mut Ui)) {
        if self.popup != which {
            return;
        }
        let x = Self::clamp_flyout_x(ctx, button.rect.center().x, width);
        let r = egui::Area::new(egui::Id::new(("flyout", which)))
            .fixed_pos(Pos2::new(x, button.rect.max.y + 8.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                flyout_frame().inner_margin(egui::Margin::same(16.0)).show(ui, |ui| {
                    ui.set_width(width - 32.0);
                    add(self, ui);
                });
            });
        self.popup_rect = Some(r.response.rect);
        let menu_open = ctx.memory(|m| m.any_popup_open());
        let clicked_outside = !menu_open
            && ctx.input(|i| i.pointer.any_click())
            && ctx.input(|i| i.pointer.interact_pos()).is_some_and(|p| !r.response.rect.contains(p) && !button.rect.contains(p));
        if clicked_outside || (!menu_open && ctx.input(|i| i.key_pressed(egui::Key::Escape))) {
            self.popup = 0;
        }
    }

    /// The menu of a command bar button (MenuFlyout), with 4 px around its items.
    fn menu(&mut self, ctx: &egui::Context, which: u8, button: &Response, width: f32, add: impl FnOnce(&mut Self, &mut Ui)) {
        if self.popup != which {
            return;
        }
        let screen = ctx.screen_rect();
        let x = (button.rect.max.x - width).clamp(8.0, (screen.max.x - width - 8.0).max(8.0));
        let r = egui::Area::new(egui::Id::new(("menu", which)))
            .fixed_pos(Pos2::new(x, button.rect.max.y + 8.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                flyout_frame().inner_margin(egui::Margin::same(4.0)).show(ui, |ui| {
                    ui.set_width(width - 8.0);
                    ui.spacing_mut().item_spacing.y = 0.0;
                    add(self, ui);
                });
            });
        self.popup_rect = Some(r.response.rect);
        let clicked_outside = ctx.input(|i| i.pointer.any_click())
            && ctx.input(|i| i.pointer.interact_pos()).is_some_and(|p| !r.response.rect.contains(p) && !button.rect.contains(p));
        if clicked_outside || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.popup = 0;
        }
    }

    /// One-tap key: which key, how often, and a button to start or stop.
    fn boot_flyout(&mut self, ctx: &egui::Context, button: &Response) {
        self.flyout(ctx, 1, button, 320.0, |this, ui| {
            ui.label(RichText::new("One-tap key").font(body_strong()));
            ui.add(egui::Label::new(RichText::new("Keeps tapping a key while the server starts, to open its setup or boot menu.").font(caption()).color(muted())).wrap());
            ui.add_space(8.0);
            egui::Grid::new("one-tap-grid").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                ui.label("Key");
                let keys: Vec<String> = REPEAT_KEYS.iter().map(|(n, _)| n.to_string()).collect();
                combo(ui, "one-tap-key", &mut this.repeat_key, &keys, 120.0);
                ui.end_row();
                ui.label("Every");
                let every: Vec<String> = REPEAT_EVERY.iter().map(|(n, _)| n.to_string()).collect();
                combo(ui, "one-tap-every", &mut this.repeat_every, &every, 120.0);
                ui.end_row();
            });
            ui.add_space(12.0);
            let running = this.repeat.is_some();
            let wide = Vec2::new(ui.available_width(), 32.0);
            let clicked = if running {
                ui.add_sized(wide, push_button("Stop tapping")).clicked()
            } else {
                ui.add_sized(wide, default_button(&format!("Start tapping {}", REPEAT_KEYS[this.repeat_key].0))).clicked()
            };
            if clicked {
                if running {
                    this.repeat = None;
                } else {
                    this.start_boot_key(this.repeat_key);
                }
                this.popup = 0;
            }
        });
    }

    /// "See more": the commands that aren't on the bar itself, as Fluent's CommandBar puts
    /// its secondary commands in an overflow menu.
    fn more_menu(&mut self, ctx: &egui::Context, button: &Response) {
        let on = self.connected();
        self.menu(ctx, 2, button, 316.0, |this, ui| {
            let mut chosen = None;
            let mut item = |ui: &mut Ui, icon: Option<Glyph>, label: &str, keys: &str, enabled: bool, checked: bool, a: Action| {
                if menu_item(ui, icon, label, keys, enabled, checked) {
                    chosen = Some(a);
                }
            };
            item(ui, Some(Glyph::TextField), "Type clipboard", "", on, false, Action::TypeClipboard);
            item(ui, None, "Send Windows key", "", on, false, Action::WindowsKey);
            for (label, a, bit) in [("Caps Lock", Action::CapsLock, proto::LED_CAPS), ("Num Lock", Action::NumLock, proto::LED_NUM), ("Scroll Lock", Action::ScrollLock, proto::LED_SCROLL)] {
                item(ui, None, label, "", on, on && this.st.leds & bit != 0, a);
            }
            menu_separator(ui);
            item(ui, Some(Glyph::Camera), "Save snapshot to Pictures", "", on, false, Action::Snapshot);
            let rec_label = if this.recorder.recording {
                let s = this.recorder.elapsed_secs();
                format!("Stop & save clip ({}:{:02})", s / 60, s % 60)
            } else {
                "Start recording clip".to_string()
            };
            item(ui, None, &rec_label, "", on, this.recorder.recording, Action::ToggleRecordClip);
            if this.recorder.rolling_enabled || this.recorder.rolling_count() > 0 {
                item(ui, None, "Save last 15 seconds", "", on && this.recorder.rolling_count() > 0, false, Action::SaveRollingClip);
            }
            menu_separator(ui);
            item(ui, None, "Zoom in", "Ctrl+Scroll", on, false, Action::ZoomIn);
            item(ui, None, "Zoom out", "Ctrl+Scroll", on, false, Action::ZoomOut);
            item(ui, None, "Fit to window", "", true, this.zoom == Zoom::Fit, Action::FitWindow);
            item(ui, None, "Actual size (100%)", "", true, matches!(this.zoom, Zoom::Scale(s) if (s - 1.0).abs() < 0.01), Action::ActualSize);
            item(ui, Some(Glyph::Pin), "Keep toolbar visible", "", true, this.pin_toolbar, Action::TogglePinToolbar);
            menu_separator(ui);
            item(ui, None, "Keep server awake", "", on, this.keep_awake, Action::ToggleKeepAwake);
            if this.openterface() {
                item(ui, None, "Monitor HDMI/DP audio", "", on, this.audio_enabled, Action::ToggleAudio);
            }
            if this.has_drive() {
                let on_server = this.st.drive_on_server == Some(true);
                let label = if on_server { "Move USB drive to this PC" } else { "Move USB drive to server" };
                item(ui, Some(Glyph::Sync), label, "", on, false, Action::ToggleDrive);
            }
            // An Openterface's picture is digital: nothing to adjust.
            if !this.openterface() {
                item(ui, Some(Glyph::Sync), "Auto-adjust picture", "", on, false, Action::AutoAdjust);
            }
            let replug_label = if this.openterface() { "Let go of all keys" } else { "Reconnect keyboard and mouse" };
            item(ui, Some(Glyph::Keyboard), replug_label, "", on, false, Action::ReplugKeyboard);
            if this.adapters.len() > 1 {
                menu_separator(ui);
                let mut switch_to = None;
                for (id, label) in &this.adapters {
                    let active = this.active_adapter_id.as_deref() == Some(id.as_str());
                    if menu_item(ui, Some(Glyph::Plug), &format!("Use {label}"), "", true, active) && !active {
                        switch_to = Some(id.clone());
                    }
                }
                if let Some(id) = switch_to {
                    this.popup = 0;
                    this.switch_adapter(Some(id));
                }
            }
            menu_separator(ui);
            if on {
                item(ui, Some(Glyph::Plug), "Disconnect", "", true, false, Action::Disconnect);
            } else {
                item(ui, Some(Glyph::Plug), "Connect", "", true, false, Action::Connect);
            }
            menu_separator(ui);
            item(ui, Some(Glyph::Info), "Check for updates…", "", this.update_rx.is_none(), false, Action::CheckUpdates);
            item(ui, Some(Glyph::Settings), "Settings", "Ctrl+,", true, false, Action::Settings);
            if let Some(a) = chosen {
                this.popup = 0;
                this.run_action(ui.ctx(), a);
            }
        });
    }

    /// Type text: paste text, press Type, and it's typed on the server.
    /// Supports password masking, target keyboard layouts, clipboard typing, and saved snippets.
    fn type_flyout(&mut self, ctx: &egui::Context, bar: Rect) {
        if !self.show_type {
            self.type_rect = None;
            return;
        }
        let button = self.type_button.unwrap_or(bar);
        let width = 440.0;
        let x = Self::clamp_flyout_x(ctx, button.center().x, width);
        let can_type = !self.type_text.is_empty() && self.connected();
        let submit_key = can_type && ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Enter));
        let r = egui::Area::new(egui::Id::new("type-box"))
            .fixed_pos(Pos2::new(x, button.max.y + 12.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                flyout_frame().inner_margin(egui::Margin::same(16.0)).show(ui, |ui| {
                    ui.set_width(width - 32.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Type text on server").font(body_strong()));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let names: Vec<String> = proto::KeyboardLayout::ALL.iter().map(|l| l.name().to_string()).collect();
                            let mut idx = proto::KeyboardLayout::ALL.iter().position(|l| *l == self.kb_layout).unwrap_or(0);
                            if combo(ui, "type-kb-layout", &mut idx, &names, 148.0) {
                                self.kb_layout = proto::KeyboardLayout::ALL[idx];
                            }
                        });
                    });
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!(
                                "Paste or write text. Typed with {} layout. Nothing is sent until you select Type.",
                                self.kb_layout.name()
                            ))
                            .font(caption())
                            .color(muted()),
                        )
                        .wrap(),
                    );
                    ui.add_space(4.0);
                    // A focused text box gets an accent outline.
                    ui.visuals_mut().selection.stroke = Stroke::new(1.0_f32, accent());
                    let edit = if self.mask_type_text {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.type_text)
                                .password(true)
                                .hint_text("Masked password or secret…")
                                .desired_width(f32::INFINITY)
                                .margin(egui::Margin::symmetric(10.0, 6.0)),
                        )
                    } else {
                        ui.add(
                            egui::TextEdit::multiline(&mut self.type_text)
                                .desired_rows(3)
                                .desired_width(f32::INFINITY)
                                .margin(egui::Margin::symmetric(10.0, 6.0)),
                        )
                    };
                    if self.type_focus {
                        edit.request_focus();
                        self.type_focus = false;
                    }
                    ui.horizontal(|ui| {
                        checkbox(ui, &mut self.type_enter, "Press Enter at the end");
                        ui.add_space(12.0);
                        checkbox(ui, &mut self.mask_type_text, "Mask text");
                    });
                    let skipped = self.type_text.chars().filter(|c| proto::hid_for_char_in(*c, self.kb_layout).is_none()).count();
                    if skipped > 0 {
                        ui.horizontal(|ui| {
                            let (r, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                            glyph(ui.painter(), r.center(), Glyph::Warning, 16.0, warn(), true);
                            ui.label(
                                RichText::new(format!("{skipped} character(s) can't be typed with {} and will be skipped.", self.kb_layout.name()))
                                    .font(caption())
                                    .color(muted()),
                            );
                        });
                    }
                    ui.add_space(4.0);
                    // Windows puts the primary button first.
                    ui.horizontal(|ui| {
                        let clip = push_button("Type clipboard").min_size(Vec2::new(112.0, 32.0));
                        if ui.add_enabled(self.connected(), clip).on_hover_text("Immediately type plain text from your clipboard").clicked() {
                            self.type_clipboard();
                            self.show_type = false;
                        }
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let cancel = ui.add(push_button("Cancel").min_size(Vec2::new(88.0, 32.0)));
                            let typed = ui.add_enabled(can_type, default_button("Type")).on_hover_text("Type text (Ctrl+Enter)").clicked();
                            if typed || submit_key {
                                let text = std::mem::take(&mut self.type_text);
                                self.type_out(&text, self.type_enter);
                                self.show_type = false;
                            }
                            if cancel.clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                self.show_type = false;
                            }
                        });
                    });
                    ui.add_space(8.0);
                    menu_separator(ui);
                    ui.add_space(4.0);
                    ui.label(RichText::new("Saved snippets (select to type; Shift+select to load; right-click to remove)").font(caption()).color(muted()));
                    ui.add_space(4.0);
                    let mut remove_idx = None;
                    let mut run_snippet: Option<String> = None;
                    let mut load_snippet: Option<String> = None;
                    let shift_down = ui.input(|i| i.modifiers.shift);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                        for (i, (name, body)) in self.snippets.iter().enumerate() {
                            let b = push_button(name).min_size(Vec2::new(0.0, 28.0));
                            let resp = ui.add(b).on_hover_text(body.as_str());
                            if resp.clicked() {
                                if shift_down || !self.connected() {
                                    load_snippet = Some(body.clone());
                                } else {
                                    run_snippet = Some(body.clone());
                                }
                            } else if resp.secondary_clicked() {
                                remove_idx = Some(i);
                            }
                        }
                    });
                    if let Some(body) = run_snippet {
                        self.type_out(&body, self.type_enter);
                        self.show_type = false;
                    } else if let Some(body) = load_snippet {
                        self.type_text = body;
                    } else if let Some(i) = remove_idx {
                        self.snippets.remove(i);
                        files::save_snippets(&self.snippets);
                    }
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.snippet_name)
                                .hint_text("Snippet name…")
                                .desired_width(180.0)
                                .margin(egui::Margin::symmetric(8.0, 5.0)),
                        );
                        let can_save = !self.snippet_name.trim().is_empty() && !self.type_text.is_empty();
                        if ui
                            .add_enabled(can_save, push_button("Save snippet").min_size(Vec2::new(0.0, 30.0)))
                            .on_hover_text("Save current text as a reusable snippet")
                            .clicked()
                        {
                            let name = self.snippet_name.trim().to_string();
                            let body = self.type_text.clone();
                            if let Some(existing) = self.snippets.iter_mut().find(|(n, _)| n == &name) {
                                existing.1 = body;
                            } else {
                                self.snippets.push((name, body));
                            }
                            self.snippet_name.clear();
                            files::save_snippets(&self.snippets);
                        }
                    });
                });
            });
        self.type_rect = Some(r.response.rect);
    }

    /// A flyout under the Copy text from screen button with the text that was read (and
    /// copied). It can be corrected here, copied again or typed on the server.
    pub(super) fn text_grab_panel(&mut self, ctx: &egui::Context) {
        self.grab_rect = None;
        if self.grab.text.is_none() {
            return;
        }
        let Some(button) = self.grab_button.filter(|_| self.bar_rect.is_some()) else { return };
        let width = 540.0;
        let x = Self::clamp_flyout_x(ctx, button.center().x, width);
        let r = egui::Area::new(egui::Id::new("text-grab-panel"))
            .fixed_pos(Pos2::new(x, button.max.y + 12.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                flyout_frame().inner_margin(egui::Margin::same(16.0)).show(ui, |ui| {
                    ui.set_width(width - 32.0);
                    ui.label(RichText::new("Text from screen").font(body_strong()));
                    ui.add(egui::Label::new(RichText::new("Copied to the clipboard. Check it, and correct anything that was misread.").font(caption()).color(muted())).wrap());
                    ui.add_space(4.0);
                    ui.visuals_mut().selection.stroke = Stroke::new(1.0_f32, accent());
                    let Some(text) = self.grab.text.as_mut() else { return };
                    let edit = textgrab::text_box(ui, text, 4, CONTROL_RADIUS, Vec2::new(10.0, 6.0));
                    if self.grab.focus {
                        edit.request_focus();
                        self.grab.focus = false;
                    }
                    ui.add_space(4.0);
                    // Windows puts the primary button first.
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let typ = push_button("Type on server").min_size(Vec2::new(96.0, 32.0));
                        if ui.add_enabled(self.connected(), typ).on_hover_text("Type this text on the server, after a check").clicked() {
                            self.type_grabbed();
                        }
                        if ui.add(push_button("Copy").min_size(Vec2::new(96.0, 32.0))).on_hover_text("Copy the text as it is now").clicked() {
                            self.copy_grabbed(ui.ctx());
                        }
                        if ui.add(default_button("Done")).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                            self.grab.text = None;
                        }
                    });
                });
            });
        self.grab_rect = Some(r.response.rect);
    }

    // ------------------------------------------------------------ on-screen keyboard
    /// An on-screen keyboard in a flyout panel over the bottom of the picture.
    pub(super) fn keyboard_panel(&mut self, ctx: &egui::Context) {
        if !self.show_keyboard {
            self.vkb_rect = None;
            return;
        }
        let screen_w = ctx.screen_rect().width();
        let unit = ((screen_w - 80.0) / 19.0).clamp(24.0, 36.0);
        let gap = 4.0;
        // A panel people can drag out of the way of the picture.
        let screen = ctx.screen_rect();
        let r = egui::Area::new(egui::Id::new("vkb"))
            .pivot(Align2::CENTER_BOTTOM)
            .default_pos(Pos2::new(screen.center().x, screen.max.y - 12.0))
            .movable(true)
            .constrain(true)
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                flyout_frame().inner_margin(egui::Margin::symmetric(12.0, 8.0)).show(ui, |ui| {
                    ui.set_max_width(unit * 18.6);
                    // Header: title and hint on the left, close button on the right (Windows).
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Keyboard").font(body_strong()));
                        ui.label(RichText::new("Modifier keys: select once for the next key, twice to hold, again to let go.").font(caption()).color(muted()));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if bar_button(ui, Glyph::Dismiss, "Close keyboard", "Close", false, true).clicked() {
                                self.show_keyboard = false;
                            }
                        });
                    });
                    ui.add_enabled_ui(self.connected(), |ui| {
                        ui.spacing_mut().item_spacing.y = gap;
                        ui.spacing_mut().button_padding = Vec2::new(4.0, 0.0);
                        for row in proto::vkb_rows() {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = gap;
                                for (label, u, w, shift) in row {
                                    let size = Vec2::new(unit * w + gap * (w - 1.0).max(0.0), unit * 0.86);
                                    if u == 0 {
                                        ui.add_space(size.x);
                                        continue;
                                    }
                                    let (fill, color) = match self.vmods.get(&u).copied() {
                                        Some(ModState::Once) => (fl::alpha(accent(), 110), text()),
                                        Some(ModState::Held) => (accent(), on_accent()),
                                        None if proto::is_modifier(u) => (subtle_hover(), muted()),
                                        None => (control(), text()),
                                    };
                                    let (cap, size_pt) = if shift.is_empty() { (label.to_string(), 12.0) } else { (format!("{shift}\n{label}"), 10.5) };
                                    let b = egui::Button::new(RichText::new(cap).size(size_pt).line_height(Some(size_pt + 1.0)).color(color))
                                        .fill(fill)
                                        .rounding(Rounding::same(CONTROL_RADIUS))
                                        .min_size(size);
                                    if ui.add_sized(size, b).clicked() {
                                        self.vkb_tap(u);
                                    }
                                }
                            });
                        }
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            ui.label(RichText::new("Shortcuts").font(caption()).color(muted()));
                            for (label, seq) in proto::SHORTCUTS {
                                let b = egui::Button::new(RichText::new(keys_label(label)).font(caption())).min_size(Vec2::new(0.0, 28.0));
                                if ui.add(b).clicked() {
                                    self.press_sequence(seq);
                                }
                            }
                            if ui.add(egui::Button::new(RichText::new("Release all keys").font(caption())).min_size(Vec2::new(0.0, 28.0))).clicked() {
                                self.release_all();
                            }
                        });
                    });
                });
            });
        self.vkb_rect = Some(r.response.rect);
    }

    // ------------------------------------------------------------ settings window
    /// Settings in a window of its own, laid out like Windows 11 Settings.
    pub(super) fn settings_window(&mut self, ctx: &egui::Context) {
        if !self.show_settings {
            return;
        }
        let vb = egui::ViewportBuilder::default()
            .with_title("Settings")
            .with_inner_size([860.0, 620.0])
            .with_min_inner_size([640.0, 440.0])
            .with_minimize_button(false);
        ctx.show_viewport_immediate(egui::ViewportId::from_hash_of("settings"), vb, |ctx, class| {
            if class == egui::ViewportClass::Embedded {
                let mut open = true;
                egui::Window::new("Settings").open(&mut open).collapsible(false).default_size([720.0, 520.0]).show(ctx, |ui| {
                    self.settings_contents(ui);
                });
                if !open {
                    self.show_settings = false;
                }
                return;
            }
            if ctx.input(|i| i.viewport().close_requested() || i.key_pressed(egui::Key::Escape)) && !ctx.memory(|m| m.any_popup_open()) {
                self.show_settings = false;
            }
            fl::follow(ctx);
            egui::CentralPanel::default()
                .frame(egui::Frame::none().fill(bg()))
                .show(ctx, |ui| self.settings_contents(ui));
        });
    }

    fn settings_contents(&mut self, ui: &mut Ui) {
        let about_id = egui::Id::new("settings-about");
        let mut about = ui.ctx().data(|d| d.get_temp::<bool>(about_id).unwrap_or(false));
        let full = ui.available_rect_before_wrap();
        // Navigation pane (narrows on compact windows so settings cards keep room for controls).
        let compact = full.width() < 760.0;
        let nav_w = if compact { 180.0 } else { 240.0 };
        let pad_x = if compact { 20.0 } else { 36.0 };
        let nav = Rect::from_min_size(full.min, Vec2::new(nav_w, full.height()));
        let mut pane = ui.new_child(egui::UiBuilder::new().max_rect(nav.shrink2(Vec2::new(8.0, 12.0))).layout(Layout::top_down(Align::Min)));
        pane.spacing_mut().item_spacing.y = 4.0;
        pane.add_space(4.0);
        pane.label(RichText::new("Settings").font(caption()).color(muted()));
        pane.add_space(8.0);
        for (tab, g, label) in [
            (Some(SettingsTab::General), Glyph::Settings, "General"),
            (Some(SettingsTab::Picture), Glyph::Image, "Picture"),
            (Some(SettingsTab::Advanced), Glyph::Options, "Advanced"),
            (None, Glyph::Info, "About"),
        ] {
            let on = match tab {
                Some(t) => !about && self.settings_tab == t,
                None => about,
            };
            if nav_item(&mut pane, g, label, on).clicked() {
                match tab {
                    Some(t) => {
                        self.settings_tab = t;
                        about = false;
                    }
                    None => about = true,
                }
            }
        }
        ui.ctx().data_mut(|d| d.insert_temp(about_id, about));
        // The page, on the content layer with its rounded top-left corner, as in Settings.
        let page = Rect::from_min_max(Pos2::new(nav.max.x, full.min.y), full.max);
        ui.painter().rect(
            page,
            Rounding { nw: OVERLAY_RADIUS, ..Rounding::ZERO },
            fl::surface(),
            Stroke::new(1.0_f32, card_stroke()),
        );
        let mut content = ui.new_child(egui::UiBuilder::new().max_rect(page.shrink2(Vec2::new(1.0, 1.0))).layout(Layout::top_down(Align::Min)));
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(&mut content, |ui| {
            egui::Frame::none().inner_margin(egui::Margin { left: pad_x, right: pad_x, top: 24.0, bottom: 28.0 }).show(ui, |ui| {
                // Pages stop growing past 1000 px, as Settings pages do.
                let w = ui.available_width().min(1000.0);
                ui.set_max_width(w);
                let heading = if about {
                    "About"
                } else {
                    match self.settings_tab {
                        SettingsTab::General => "General",
                        SettingsTab::Picture => "Picture",
                        SettingsTab::Advanced => "Advanced",
                    }
                };
                ui.label(RichText::new(heading).font(title()));
                ui.add_space(8.0);
                if about {
                    self.settings_about(ui);
                } else {
                    match self.settings_tab {
                        SettingsTab::General => self.settings_general(ui),
                        SettingsTab::Picture => self.settings_picture(ui),
                        SettingsTab::Advanced => self.settings_advanced(ui),
                    }
                }
            });
        });
        ui.allocate_rect(full, Sense::hover());
    }

    fn settings_general(&mut self, ui: &mut Ui) {
        // Light and dark follow Windows' own setting, so there's no choice here.
        let ctx = ui.ctx().clone();
        section(ui, "Mouse");
        card_block(ui, "Mouse mode", "How the server's pointer follows yours.", |ui| {
            let mut rel = self.rel_mode;
            if radio(ui, !rel, "Absolute: the pointer goes where you point").clicked() {
                rel = false;
            }
            if radio(ui, rel, "Relative: works like a desk mouse").clicked() {
                rel = true;
            }
            if rel != self.rel_mode {
                self.rel_mode = rel;
                if !rel {
                    self.unlock(&ctx);
                }
                self.send(proto::set_misc_msg("mouseRel", rel as i32));
            }
        });
        if self.rel_mode {
            let desc = format!("Select the picture to capture the pointer; press {} to release it.", crate::platform::RELEASE_KEYS);
            card_row(ui, "Tracking speed", &desc, |ui| {
                if let Some(v) = slider(ui, "speed", self.sensitivity as f64, 0.25..=3.0, 0.05, "Tracking speed") {
                    self.sensitivity = v as f32;
                }
            });
        } else {
            card_row(ui, "Pointer over video", "How your local pointer looks over the live picture in Absolute mode.", |ui| {
                let names: Vec<String> = CursorStyle::ALL.iter().map(|c| c.label().to_string()).collect();
                let mut i = CursorStyle::ALL.iter().position(|c| *c == self.cursor_style).unwrap_or(0);
                if combo(ui, "cursor-style", &mut i, &names, 240.0) {
                    self.cursor_style = CursorStyle::ALL[i];
                }
            });
        }
        card_row(ui, "Swap left and right buttons", "", |ui| {
            toggle(ui, &mut self.lefty, "Swap left and right buttons");
        });
        card_row(ui, "Mouse updates", "How often pointer movements are sent to the server.", |ui| {
            let rates = [60, 125, 250];
            let mut i = rates.iter().position(|r| *r == self.mouse_hz).unwrap_or(1);
            let names: Vec<String> = rates.iter().map(|r| format!("{r} per second")).collect();
            if combo(ui, "hz", &mut i, &names, 160.0) {
                self.mouse_hz = rates[i];
            }
        });
        section(ui, "Keyboard & typing");
        card_row(ui, "Target keyboard layout", "Used by Type text and Type clipboard when sending punctuation to the server.", |ui| {
            let names: Vec<String> = proto::KeyboardLayout::ALL.iter().map(|l| l.name().to_string()).collect();
            let mut i = proto::KeyboardLayout::ALL.iter().position(|l| *l == self.kb_layout).unwrap_or(0);
            if combo(ui, "kb-layout", &mut i, &names, 180.0) {
                self.kb_layout = proto::KeyboardLayout::ALL[i];
            }
        });
        card_row(ui, "One-tap key", "The default for the One-tap key button on the command bar, used while the server restarts.", |ui| {
            let every: Vec<String> = REPEAT_EVERY.iter().map(|(n, _)| n.to_string()).collect();
            combo(ui, "be", &mut self.repeat_every, &every, 90.0);
            ui.label("every");
            let keys: Vec<String> = REPEAT_KEYS.iter().map(|(n, _)| n.to_string()).collect();
            combo(ui, "bk", &mut self.repeat_key, &keys, 90.0);
        });
        section(ui, "Session");
        card_row(ui, "Keep toolbar visible", "Keep the command bar pinned over the live picture instead of auto-hiding.", |ui| {
            toggle(ui, &mut self.pin_toolbar, "Keep toolbar visible");
        });
        card_row(ui, "Rolling 15-second boot capture", "Continuously buffer the last 15 seconds so you can save fast POST or BSOD screens.", |ui| {
            toggle(ui, &mut self.recorder.rolling_enabled, "Rolling 15-second boot capture");
        });
        card_row(ui, "Keep server awake", "Periodically nudge the server's mouse by 1 pixel when idle to prevent screen lock.", |ui| {
            let mut awake = self.keep_awake;
            if toggle(ui, &mut awake, "Keep server awake").changed() {
                self.keep_awake = awake;
                self.last_jiggle = Instant::now();
            }
        });
        if self.openterface() {
            section(ui, "HDMI/DP audio");
            card_row(ui, "Monitor server audio", "Play the server's HDMI/DP audio through this PC's default audio output.", |ui| {
                let mut on = self.audio_enabled;
                if toggle(ui, &mut on, "Monitor server audio").changed() {
                    self.set_audio_enabled(on);
                }
            });
            if self.audio_enabled {
                card_row(ui, "Monitor volume", "", |ui| {
                    ui.label(RichText::new(format!("{}%", (self.audio_volume * 100.0).round() as i32)).color(muted()));
                    if let Some(v) = slider(ui, "audio-vol", self.audio_volume as f64, 0.0..=1.0, 0.05, "Monitor volume") {
                        self.set_audio_volume(v as f32);
                    }
                });
            }
        }
    }

    fn settings_picture(&mut self, ui: &mut Ui) {
        if self.openterface() {
            info_bar(ui, &format!("The {}'s picture is digital, so it needs no analog tuning.", self.adapter_name()));
            section(ui, "Digital capture");
            card_row(ui, "Capture format", "Sharp prefers uncompressed YUV for crisp BIOS and console text; Smooth prefers high-FPS MJPEG.", |ui| {
                let names: Vec<String> = crate::capture::CapturePref::ALL.iter().map(|p| p.label().to_string()).collect();
                let mut i = crate::capture::CapturePref::ALL.iter().position(|p| *p == self.capture_pref).unwrap_or(0);
                if combo(ui, "capture-pref", &mut i, &names, 260.0) {
                    self.set_capture_pref(crate::capture::CapturePref::ALL[i]);
                }
            });
            card_row(ui, "Absolute mouse area", "When a 4:3 BIOS or console screen sits inside a 16:9 capture with black bars, Automatic maps mouse clicks inside the active picture.", |ui| {
                let names: Vec<String> = proto::CropMode::ALL.iter().map(|m| m.label().to_string()).collect();
                let mut i = proto::CropMode::ALL.iter().position(|m| *m == self.crop_mode).unwrap_or(0);
                if combo(ui, "crop-mode", &mut i, &names, 240.0) {
                    self.set_crop_mode(proto::CropMode::ALL[i]);
                }
            });
            return;
        }
        let on = self.connected();
        if !on {
            info_bar(ui, "Connect the dongle to change these settings.");
        }
        ui.add_enabled_ui(on, |ui| {
            section(ui, "Picture");
            card_row(ui, "Sharpness", "Or let the dongle find the sharpest setting.", |ui| {
                if ui.add(push_button("Auto-adjust")).clicked() {
                    self.cmd(b'p');
                    self.message = "Adjusting the picture…".into();
                }
                ui.label(RichText::new(self.st.cooked[0].to_string()).color(muted()));
                if let Some(v) = slider(ui, "phase", self.st.cooked[0] as f64, 0.0..=31.0, 1.0, "Sharpness") {
                    self.st.cooked[0] = v as i32;
                    self.send(proto::set_misc_msg("phase", v as i32));
                }
            });
            card_row(ui, "Position", "If an edge of the picture is cut off, move it here. It's remembered for each screen size.", |ui| {
                ui.label(RichText::new(format!("{}, {}", self.st.cooked[1], self.st.cooked[2])).color(muted()));
                for (g, idx, name, d, help) in [
                    (Glyph::ArrowDown, 2, "posY", 1, "Move down"),
                    (Glyph::ArrowUp, 2, "posY", -1, "Move up"),
                    (Glyph::ArrowRight, 1, "posX", 1, "Move right"),
                    (Glyph::ArrowLeft, 1, "posX", -1, "Move left"),
                ] {
                    let b = ui.add(egui::Button::new("").min_size(Vec2::new(36.0, 32.0)));
                    name_it(&b, egui::WidgetType::Button, help);
                    glyph(ui.painter(), b.rect.center(), g, 16.0, if b.enabled() { text() } else { text_off() }, false);
                    if b.on_hover_text(help).clicked() {
                        let v = (self.st.cooked[idx] + d).clamp(-128, 127);
                        self.st.cooked[idx] = v;
                        self.send(proto::set_misc_msg(name, v));
                        files::save_position(&self.mode_key(), self.st.cooked[1], self.st.cooked[2]);
                    }
                }
            });
            for (i, name, label, desc, max) in [
                (3, "noise", "Noise filter", "Smooths out speckles in the picture.", 10.0),
                (4, "flatness", "Flatness", "Evens out colour bands in large flat areas.", 15.0),
            ] {
                card_row(ui, label, desc, |ui| {
                    ui.label(RichText::new(self.st.cooked[i].to_string()).color(muted()));
                    if let Some(v) = slider(ui, name, self.st.cooked[i] as f64, 0.0..=max, 1.0, label) {
                        self.st.cooked[i] = v as i32;
                        self.send(proto::set_misc_msg(name, v as i32));
                    }
                });
            }
            section(ui, "Picture settings in the dongle");
            card_block(ui, "Keep, reset or restore", "Save these settings in the dongle itself, go back to the dongle's defaults, or start the video again.", |ui| {
                ui.horizontal(|ui| {
                    if ui.add(push_button("Save in dongle")).clicked() {
                        for n in ["phase", "posX", "posY", "noise", "flatness"] {
                            self.send(vec![b'u', proto::misc_index(n)]);
                        }
                        self.message = "Saved in the dongle.".into();
                    }
                    if ui.add(push_button("Restore defaults")).clicked() {
                        for n in ["phase", "posX", "posY", "noise", "flatness"] {
                            self.send(vec![b'z', proto::misc_index(n)]);
                        }
                    }
                    if ui.add(push_button("Reset video")).clicked() {
                        self.cmd(b'r');
                    }
                });
            });
        });
    }

    fn settings_advanced(&mut self, ui: &mut Ui) {
        if self.openterface() {
            self.settings_advanced_openterface(ui);
            return;
        }
        let on = self.connected();
        if !on {
            info_bar(ui, "Connect the dongle to change the settings in the first two groups.");
        }
        ui.add_enabled_ui(on, |ui| {
            section(ui, "Dongle mouse");
            for (i, name, label, desc) in [
                (8, "forceRel", "Force relative mouse", "Always send relative movements, for servers that ignore absolute ones."),
                (6, "macosMouse", "Mac server mouse scaling", "Scale movements the way a Mac server expects."),
                (5, "mouseDis", "Turn the mouse off", "Send keys only."),
            ] {
                card_row(ui, label, desc, |ui| {
                    let mut v = self.st.cooked[i] != 0;
                    if toggle(ui, &mut v, label).changed() {
                        self.st.cooked[i] = v as i32;
                        self.send(proto::set_misc_msg(name, v as i32));
                    }
                });
            }
            card_row(ui, "Re-sync pointer", "Move the server's pointer to its top-left corner (relative mouse only).", |ui| {
                if ui.add_enabled(self.rel_mode, push_button("Re-sync")).clicked() {
                    for _ in 0..40 {
                        self.send(proto::mouse_msg(false, self.buttons, -100, -100, 0));
                    }
                    self.message = "Pointer moved to the top-left corner.".into();
                }
            });
            section(ui, "Dongle");
            card_row(ui, "Largest screen size", "The biggest screen mode the dongle tells the server it can show.", |ui| {
                let names: Vec<String> = ["1280×1024 (default)", "1024×768", "1920×1200"].iter().map(|s| s.to_string()).collect();
                let mut w = self.st.ddc_which.min(2) as usize;
                if combo(ui, "ddc", &mut w, &names, 200.0) {
                    self.st.ddc_which = w as u8;
                    self.send(vec![b'd', w as u8]);
                    self.cmd(b'v');
                }
            });
            card_row(ui, "Keyboard and mouse", "Make the server see the dongle's keyboard and mouse as newly plugged in.", |ui| {
                if ui.add(push_button("Reconnect")).clicked() {
                    self.cmd(b'h');
                }
            });
            card_block(ui, "Video timing", "What the dongle measures of the server's video signal.", |ui| {
                if ui.add(push_button("Measure")).clicked() {
                    self.cmd(b'j');
                }
                if let Some(t) = &self.st.vmode_text {
                    ui.label(RichText::new(t).monospace().color(muted()));
                }
            });
        });
        section(ui, "Files and drivers");
        let (fpga, fw) = files::file_state(self.data_dir.as_deref());
        let shown = self.data_dir.as_ref().map(|d| d.display().to_string()).unwrap_or_else(|| "No folder chosen".into());
        let state = format!(
            "{shown}\nPicture engine (usbip.fgz) {} · firmware (cc.fc5) {}",
            if fpga { "found" } else { "missing" },
            if fw { "found" } else { "missing" }
        );
        card_row(ui, "Dongle files", &state, |ui| {
            if ui.add(push_button("Browse…")).on_hover_text("Choose the folder that has usbip.fgz").clicked() {
                if let Some(p) = native::choose_folder("Choose the folder that has usbip.fgz", self.data_dir.as_deref()) {
                    if files::choose_data_dir(&p) {
                        self.folder_text = p.display().to_string();
                        self.data_dir = Some(p);
                        self.message = "Folder set.".into();
                        if self.connected() && !self.st.fpga_loaded && !self.st.fpga_loading {
                            self.load_fpga();
                        }
                    } else {
                        self.message = "That folder has no usbip.fgz.".into();
                    }
                }
            }
        });
        card_block(
            ui,
            "USB driver",
            "If StarTech's USB Crash Cart Adapter app is installed, this app uses its driver, and both apps work with the dongle (one at a time). Without it, the dongle needs Windows' own WinUSB driver: plug the dongle in and select Install driver, and allow the change. StarTech's app won't work with the dongle after that until you reinstall its driver.\n\nTo add WinUSB by hand instead: in Device Manager, right-click the dongle (with the vendor's driver it's \"Analog VGA with USB/PS2 Adapter\" under Digital Crash Carts; hardware ID VID_152A&PID_8460) → Update driver → Browse my computer for drivers → Let me pick from a list → Have Disk → Browse to C:\\Windows\\INF\\winusb.inf → WinUsb Device, then replug the dongle.",
            |ui| {
                #[cfg(windows)]
                let state = crate::windriver::state();
                #[cfg(not(windows))]
                let state: Option<()> = None;
                ui.horizontal(|ui| {
                    #[cfg(windows)]
                    {
                        let working = state == crate::windriver::State::Working;
                        let label = if working { "Installing…" } else { "Install driver" };
                        if ui.add_enabled(!working, default_button(label)).clicked() {
                            crate::windriver::start(ui.ctx());
                        }
                    }
                    #[cfg(not(windows))]
                    let _ = ui.add_enabled(false, default_button("Install driver"));
                    if ui.add(push_button("Open Device Manager")).clicked() {
                        let _ = std::process::Command::new("control.exe").args(["/name", "Microsoft.DeviceManager"]).spawn();
                    }
                });
                #[cfg(windows)]
                match &state {
                    crate::windriver::State::Done(m) => {
                        ui.add(egui::Label::new(RichText::new(m).font(caption()).color(good())).wrap());
                    }
                    crate::windriver::State::Failed(m) => {
                        ui.add(egui::Label::new(RichText::new(m).font(caption()).color(warn())).wrap());
                    }
                    _ => {}
                }
                #[cfg(not(windows))]
                let _ = state;
            },
        );
        self.adapter_selector_card(ui);
        self.usb_devices(ui, "Everything this PC can see. The dongle shows as 152a:8460 (an Openterface KVM-Go as 1a86:fe0c plus 345f:2132 or 345f:2109); if it isn't listed, try a powered hub or a port on the PC itself.");
        self.adapter_details(ui, "Dongle versions");
    }

    /// Settings → Advanced with an Openterface: it has no picture engine, firmware files,
    /// driver or dongle settings, only the keyboard and mouse.
    fn settings_advanced_openterface(&mut self, ui: &mut Ui) {
        if !self.st.km_okay {
            info_bar(ui, "The keyboard and mouse aren't reaching the server yet. Check the KVM-Go's USB cable to the server.");
        }
        section(ui, "Keyboard and mouse");
        card_row(ui, "Let go of all keys", "Release every key and mouse button on the server.", |ui| {
            if ui.add(push_button("Release")).clicked() {
                self.cmd(b'h');
            }
        });
        card_row(ui, "Re-sync pointer", "Move the server's pointer to its top-left corner (relative mouse only).", |ui| {
            if ui.add_enabled(self.rel_mode, push_button("Re-sync")).clicked() {
                for _ in 0..40 {
                    self.send(proto::mouse_msg(false, self.buttons, -100, -100, 0));
                }
                self.message = "Pointer moved to the top-left corner.".into();
            }
        });
        section(ui, "Openterface");
        self.adapter_selector_card(ui);
        self.usb_devices(ui, "The KVM-Go shows as two devices: its video (345f:2132, or 345f:2109 on some models) and its keyboard and mouse (1a86:fe0c). Windows has the drivers for both built in.");
        self.adapter_details(ui, "Details");
    }

    fn adapter_selector_card(&mut self, ui: &mut Ui) {
        if self.adapters.len() <= 1 && self.preferred_adapter.is_none() {
            return;
        }
        let mut names = vec!["Automatic (first detected)".to_string()];
        let mut ids: Vec<Option<String>> = vec![None];
        for (id, label) in &self.adapters {
            names.push(label.clone());
            ids.push(Some(id.clone()));
        }
        let mut chosen = ids.iter().position(|id| id == &self.preferred_adapter).unwrap_or(0);
        let mut switched = None;
        card_row(ui, "Active adapter", "Choose which crash-cart adapter to use when more than one is plugged in.", |ui| {
            if combo(ui, "adapter-select", &mut chosen, &names, 240.0) {
                switched = Some(ids[chosen].clone());
            }
        });
        if let Some(choice) = switched {
            self.switch_adapter(choice);
        }
    }

    fn usb_devices(&mut self, ui: &mut Ui, note: &str) {
        card_block(ui, "USB devices", note, |ui| {
            for d in &self.usb_seen {
                let t = RichText::new(&d.label).monospace();
                ui.label(if d.ours { t.color(good()) } else if d.same_maker { t.color(accent_text()) } else { t.color(muted()) });
            }
            if ui.add(push_button("Scan again")).clicked() {
                let (found, seen) = usbdev::scan_all();
                self.usb_seen = seen;
                self.adapters = found.into_iter().map(|f| (f.id(), f.label())).collect();
            }
        });
    }

    fn adapter_details(&mut self, ui: &mut Ui, title: &str) {
        if !self.st.versions.is_empty() {
            card_block(ui, title, "", |ui| {
                egui::Grid::new("versions").num_columns(2).spacing([16.0, 4.0]).show(ui, |ui| {
                    for (k, v) in &self.st.versions {
                        ui.label(RichText::new(k).font(caption()).color(muted()));
                        ui.label(RichText::new(v).font(caption()));
                        ui.end_row();
                    }
                });
            });
        }
    }

    fn settings_about(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let tex = ui.ctx().data_mut(|d| d.get_temp::<egui::TextureHandle>(egui::Id::new("app-icon"))).unwrap_or_else(|| {
                    let img = eframe::icon_data::from_png_bytes(include_bytes!("../../packaging/windows/icon.png"))
                        .map(|i| egui::ColorImage::from_rgba_unmultiplied([i.width as usize, i.height as usize], &i.rgba))
                        .unwrap_or_default();
                    let t = ui.ctx().load_texture("app-icon", img, egui::TextureOptions::LINEAR);
                    ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("app-icon"), t.clone()));
                    t
                });
                ui.add(egui::Image::new((tex.id(), Vec2::splat(48.0))));
                ui.add_space(8.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.label(RichText::new("Crash Cart Console").font(subtitle()));
                    ui.label(RichText::new(format!("Version {}", env!("CARGO_PKG_VERSION"))).font(caption()).color(muted()));
                });
            });
            ui.add_space(8.0);
            ui.add(egui::Label::new("The server's screen, keyboard and mouse through a USB crash cart dongle.").wrap());
        });
        card_row(ui, "Updates", "Check GitHub Releases for a newer version of Crash Cart Console (runs only when requested).", |ui| {
            let checking = self.update_rx.is_some();
            if let Some(crate::update::UpdateResult::Available { url, .. }) = self.update_status.clone() {
                if ui.add(default_button("Open release page")).clicked() {
                    native::open_url(&url);
                }
            }
            let label = if checking { "Checking…" } else { "Check for updates" };
            if ui.add_enabled(!checking, push_button(label)).clicked() {
                self.start_update_check(&ctx);
            }
        });
        match self.update_status.clone() {
            Some(crate::update::UpdateResult::UpToDate(v)) => {
                info_bar(ui, &format!("You're up to date (version {v})."));
            }
            Some(crate::update::UpdateResult::Available { latest, .. }) => {
                info_bar(ui, &format!("A newer version ({latest}) is available on GitHub Releases."));
            }
            Some(crate::update::UpdateResult::Error(e)) => {
                info_bar(ui, &e);
            }
            None => {}
        }
        card_block(ui, "Acknowledgements", "", |ui| {
            ui.add(egui::Label::new(RichText::new("Icons: Fluent System Icons, © Microsoft Corporation, MIT licence.").font(caption()).color(muted())).wrap());
            ui.add(egui::Label::new(RichText::new("Not affiliated with or endorsed by the dongle's manufacturer.").font(caption()).color(muted())).wrap());
        });
    }

    // ------------------------------------------------------------ dialog
    /// The firmware question as a Fluent ContentDialog: a smoke layer over the window, the
    /// dialog with its title and text, and the buttons in a footer, primary first.
    pub(super) fn firmware_dialog(&mut self, ctx: &egui::Context) {
        let Some(fw) = self.firmware_prompt.clone() else { return };
        egui::Area::new(egui::Id::new("smoke")).fixed_pos(Pos2::ZERO).order(egui::Order::Middle).show(ctx, |ui| {
            let r = ctx.screen_rect();
            ui.painter().rect_filled(r, Rounding::ZERO, fl::smoke());
            ui.allocate_rect(r, Sense::click());
        });
        let width = 400.0;
        egui::Area::new(egui::Id::new("firmware"))
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                egui::Frame::none()
                    .fill(bg())
                    .stroke(Stroke::new(1.0_f32, fl::flyout_stroke()))
                    .rounding(Rounding::same(OVERLAY_RADIUS))
                    .shadow(fl::shadow(64.0))
                    .show(ui, |ui| {
                        ui.set_width(width);
                        ui.spacing_mut().item_spacing.y = 0.0;
                        // Content area.
                        egui::Frame::none()
                            .fill(fl::surface())
                            .rounding(Rounding { nw: OVERLAY_RADIUS, ne: OVERLAY_RADIUS, ..Rounding::ZERO })
                            .inner_margin(egui::Margin::same(24.0))
                            .show(ui, |ui| {
                                ui.set_width(width - 48.0);
                                ui.spacing_mut().item_spacing.y = 12.0;
                                ui.label(RichText::new("Update the dongle's firmware?").font(subtitle()));
                                ui.add(
                                    egui::Label::new(RichText::new(format!(
                                        "The dongle has firmware {:08x}; this PC has {:08x}. Keep it plugged in while it updates (about 20 seconds).",
                                        self.st.main_stamp.unwrap_or(0),
                                        proto::firmware_stamp(&fw).unwrap_or(0)
                                    )))
                                    .wrap(),
                                );
                            });
                        ui.painter().hline(ui.min_rect().x_range(), ui.min_rect().max.y, Stroke::new(1.0_f32, card_stroke()));
                        // Footer.
                        egui::Frame::none().inner_margin(egui::Margin::same(24.0)).show(ui, |ui| {
                            ui.columns(2, |cols| {
                                let w = cols[0].available_width();
                                if cols[0].add_sized([w, 32.0], default_button("Update")).clicked() {
                                    for m in proto::firmware_messages(&fw) {
                                        self.send(m);
                                    }
                                    self.installing_until = Some(Instant::now() + Duration::from_secs(16));
                                    self.firmware_prompt = None;
                                }
                                let w = cols[1].available_width();
                                if cols[1].add_sized([w, 32.0], push_button("Not now")).clicked() {
                                    self.firmware_prompt = None;
                                }
                            });
                        });
                    });
            });
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.firmware_prompt = None;
        }
    }

    // ------------------------------------------------------------ empty state
    /// What the window shows with no picture: a large icon, a title and a short explanation,
    /// plus a Connect button or a progress ring.
    pub(super) fn idle_view(&mut self, ctx: &egui::Context, p: &egui::Painter, r: Rect) {
        p.rect_filled(r, Rounding::ZERO, bg());
        let c = r.center() - Vec2::new(0.0, 48.0);
        glyph(p, c - Vec2::new(0.0, 44.0), Glyph::Desktop, 64.0, tertiary(), false);
        let connected = self.connected();
        let pc = crate::platform::THIS_COMPUTER;
        let (heading, sub) = if connected {
            ("Starting the picture…", "Waiting for the server's screen.".to_string())
        } else if self.auto_connect {
            ("Looking for the crash cart dongle", format!("Plug the dongle (or an Openterface KVM-Go) into the server, then into {pc}."))
        } else {
            ("Not connected", format!("Plug the dongle into the server and {pc}, then select Connect."))
        };
        p.text(c + Vec2::new(0.0, 14.0), Align2::CENTER_CENTER, heading, subtitle(), text());
        p.text(c + Vec2::new(0.0, 42.0), Align2::CENTER_CENTER, sub, body(), muted());
        let hint = self.idle_hint();
        egui::Area::new(egui::Id::new("idle-action"))
            .fixed_pos(c + Vec2::new(-240.0, 64.0))
            .order(egui::Order::Middle)
            .show(ctx, |ui| {
                ui.set_width(480.0);
                ui.vertical_centered(|ui| {
                    if let Some(h) = &hint {
                        ui.add(egui::Label::new(RichText::new(h).font(caption()).color(warn())).wrap());
                        ui.add_space(8.0);
                    }
                    if connected || self.auto_connect {
                        ui.add(egui::Spinner::new().size(28.0).color(accent()));
                        ui.add_space(10.0);
                    }
                    ui.horizontal(|ui| {
                        let w = if connected { 112.0 } else { 232.0 };
                        ui.add_space(((ui.available_width() - w) / 2.0).max(0.0));
                        if !connected {
                            if self.auto_connect {
                                if ui.add(push_button("Scan again").min_size(Vec2::new(108.0, 32.0))).clicked() {
                                    self.try_connect(true);
                                }
                            } else if ui.add(default_button("Connect").min_size(Vec2::new(108.0, 32.0))).clicked() {
                                self.run_action(ctx, Action::Connect);
                            }
                        }
                        if ui.add(push_button("Settings").min_size(Vec2::new(108.0, 32.0))).clicked() {
                            self.run_action(ctx, Action::Settings);
                        }
                    });
                });
            });
    }
}

/// A menu item (MenuFlyoutItem): an icon or check mark column, the label, and the shortcut in
/// the secondary text colour on the right.
fn menu_item(ui: &mut Ui, icon: Option<Glyph>, label: &str, keys: &str, enabled: bool, checked: bool) -> bool {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 32.0), if enabled { Sense::click() } else { Sense::hover() });
    let kind = if checked { egui::WidgetType::Checkbox } else { egui::WidgetType::Button };
    resp.widget_info(|| egui::WidgetInfo::selected(kind, enabled, checked, label));
    let p = ui.painter();
    if enabled {
        let fill = if resp.is_pointer_button_down_on() { subtle_press() } else if resp.hovered() { subtle_hover() } else { Color32::TRANSPARENT };
        p.rect_filled(rect, Rounding::same(CONTROL_RADIUS), fill);
    }
    let c = if enabled { text() } else { text_off() };
    let icon_at = Pos2::new(rect.min.x + 20.0, rect.center().y);
    if checked {
        glyph(p, icon_at, Glyph::Checkmark, 16.0, c, false);
    } else if let Some(g) = icon {
        glyph(p, icon_at, g, 16.0, c, false);
    }
    p.text(Pos2::new(rect.min.x + 40.0, rect.center().y), Align2::LEFT_CENTER, label, body(), c);
    if !keys.is_empty() {
        p.text(Pos2::new(rect.max.x - 12.0, rect.center().y), Align2::RIGHT_CENTER, keys, caption(), if enabled { muted() } else { text_off() });
    }
    if resp.has_focus() {
        focus_ring(p, rect.shrink(1.0));
    }
    resp.clicked()
}

/// A line between groups of menu items.
fn menu_separator(ui: &mut Ui) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 9.0), Sense::hover());
    ui.painter().hline((r.min.x - 4.0)..=(r.max.x + 4.0), r.center().y, Stroke::new(1.0_f32, fl::surface2()));
}

/// An informational InfoBar at the top of a page.
fn info_bar(ui: &mut Ui, message: &str) {
    egui::Frame::none()
        .fill(card())
        .stroke(Stroke::new(1.0_f32, card_stroke()))
        .rounding(Rounding::same(CONTROL_RADIUS))
        .inner_margin(egui::Margin::symmetric(16.0, 12.0))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
                ui.painter().circle_filled(r.center(), 8.0, accent());
                glyph(ui.painter(), r.center(), Glyph::Info, 16.0, on_accent(), true);
                ui.add(egui::Label::new(RichText::new(message).font(body())).wrap());
            });
        });
}

/// A navigation pane item: icon and label, a subtle fill and an accent bar when selected.
fn nav_item(ui: &mut Ui, g: Glyph, label: &str, selected: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 36.0), Sense::click());
    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, label));
    let p = ui.painter();
    let fill = if resp.is_pointer_button_down_on() {
        subtle_press()
    } else if selected || resp.hovered() {
        subtle_hover()
    } else {
        Color32::TRANSPARENT
    };
    p.rect_filled(rect, Rounding::same(CONTROL_RADIUS), fill);
    if selected {
        p.rect_filled(Rect::from_center_size(Pos2::new(rect.min.x + 1.5, rect.center().y), Vec2::new(3.0, 16.0)), Rounding::same(1.5), accent());
    }
    glyph(p, Pos2::new(rect.min.x + 24.0, rect.center().y), g, 16.0, text(), selected);
    p.text(Pos2::new(rect.min.x + 48.0, rect.center().y), Align2::LEFT_CENTER, label, body(), text());
    if resp.has_focus() {
        focus_ring(p, rect.shrink(1.0));
    }
    resp
}

/// Black letterbox for the live picture.
pub(super) fn letterbox() -> Color32 {
    fl::video_bg()
}
