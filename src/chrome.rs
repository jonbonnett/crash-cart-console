//! The app's chrome, following Apple's macOS Human Interface Guidelines
//! (https://developer.apple.com/design/human-interface-guidelines/designing-for-macos):
//! a floating HUD toolbar with icon buttons and help tags, a Settings window with General /
//! Picture / Advanced tabs, a HUD keyboard viewer, alerts, and the empty state.

use super::*;
use crate::macmenu::Action;
use crate::native;
#[allow(unused_imports)] // hud_key_hi is unused here but kept so this list matches the open branches
use crate::theme::{
    bold, default_button, hud_frame, hud_key, hud_key_hi, hud_modkey, hud_muted, hud_style, hud_text, push_button, tertiary, video_bg,
};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Icon {
    Keyboard,
    Text,
    TextGrab,
    Tap,
    Fit,
    ActualSize,
    FullScreen,
    ExitFullScreen,
    Gear,
    More,
    Display,
    Picture,
    Advanced,
    Close,
    Drive,
    Pin,
}

impl Icon {
    /// The SF Symbols for this icon, best first: later names are for older versions of macOS.
    fn symbols(self) -> &'static [&'static str] {
        match self {
            Icon::Keyboard => &["keyboard"],
            Icon::Text => &["character.cursor.ibeam", "textformat"],
            Icon::TextGrab => &["text.viewfinder", "viewfinder"],
            Icon::Tap => &["hand.tap", "hand.point.up.left"],
            Icon::Fit => &["rectangle.arrowtriangle.2.inward", "arrow.down.right.and.arrow.up.left"],
            Icon::ActualSize => &["1.magnifyingglass"],
            Icon::FullScreen => &["arrow.up.left.and.arrow.down.right"],
            Icon::ExitFullScreen => &["arrow.down.right.and.arrow.up.left"],
            Icon::Gear => &["gearshape"],
            Icon::More => &["ellipsis"],
            Icon::Display => &["display"],
            Icon::Picture => &["photo"],
            Icon::Advanced => &["slider.horizontal.3"],
            Icon::Close => &["xmark.circle.fill"],
            Icon::Drive => &["externaldrive"],
            Icon::Pin => &["pin"],
        }
    }
}

type SymbolCache = std::collections::HashMap<(Icon, u32), Option<(egui::TextureHandle, Vec2)>>;

thread_local! {
    /// SF Symbols already drawn: (icon, size in device pixels × 4) → texture and size in points.
    static SYMBOLS: std::cell::RefCell<SymbolCache> = Default::default();
}

/// Draw the icon as the Mac's own SF Symbol at `pt` points. False when the symbol isn't
/// available (not a Mac, or an older macOS), so the caller can draw its own.
fn paint_symbol(p: &egui::Painter, r: Rect, icon: Icon, c: Color32, pt: f32) -> bool {
    let ctx = p.ctx().clone();
    let ppp = ctx.pixels_per_point();
    let key = (icon, (pt * ppp * 4.0).round() as u32);
    let tex = SYMBOLS.with(|cache| {
        cache
            .borrow_mut()
            .entry(key)
            .or_insert_with(|| {
                let (w, h, alpha) = icon.symbols().iter().find_map(|n| native::symbol_alpha(n, pt, ppp))?;
                let rgba: Vec<u8> = alpha.iter().flat_map(|a| [255, 255, 255, *a]).collect();
                let img = egui::ColorImage::from_rgba_unmultiplied([w, h], &rgba);
                let t = ctx.load_texture(format!("symbol-{:?}-{}", key.1, icon.symbols()[0]), img, egui::TextureOptions::LINEAR);
                Some((t, Vec2::new(w as f32, h as f32) / ppp))
            })
            .clone()
    });
    let Some((t, size)) = tex else { return false };
    let at = Rect::from_center_size(r.center(), size);
    p.image(t.id(), at, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), c);
    true
}

/// An icon at `pt` points: the Mac's own SF Symbol, or a simple line drawing in the same
/// spirit where the symbols aren't available.
pub(super) fn draw_icon(p: &egui::Painter, r: Rect, icon: Icon, c: Color32, pt: f32) {
    if paint_symbol(p, r, icon, c, pt) {
        return;
    }
    let s = Stroke::new(1.4_f32, c);
    let ctr = r.center();
    let line = |a: Vec2, b: Vec2| p.line_segment([ctr + a, ctr + b], s);
    let arrow = |from: Vec2, to: Vec2| {
        p.line_segment([ctr + from, ctr + to], s);
        let d = (to - from).normalized() * 3.5;
        let n = Vec2::new(-d.y, d.x);
        p.line_segment([ctr + to, ctr + to - d + n], s);
        p.line_segment([ctr + to, ctr + to - d - n], s);
    };
    match icon {
        Icon::Keyboard => {
            let k = Rect::from_center_size(ctr, Vec2::new(17.0, 11.0));
            p.rect_stroke(k, Rounding::same(2.0), s);
            for row in 0..2 {
                for col in 0..4 {
                    p.circle_filled(Pos2::new(k.min.x + 3.5 + col as f32 * 3.4, k.min.y + 3.0 + row as f32 * 2.6), 0.75, c);
                }
            }
            line(Vec2::new(-3.5, 3.0), Vec2::new(3.5, 3.0));
        }
        Icon::Text => {
            p.text(ctr + Vec2::new(-1.0, 0.0), egui::Align2::CENTER_CENTER, "Aa", egui::FontId::proportional(13.0), c);
            line(Vec2::new(8.0, -6.0), Vec2::new(8.0, 6.0));
        }
        Icon::TextGrab => {
            // Viewfinder corners around lines of text (like SF Symbols' text.viewfinder).
            let (a, b) = (8.0, 3.5);
            for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                let c = Vec2::new(sx * a, sy * a);
                line(c, c - Vec2::new(sx * b, 0.0));
                line(c, c - Vec2::new(0.0, sy * b));
            }
            line(Vec2::new(-4.0, -2.5), Vec2::new(4.0, -2.5));
            line(Vec2::new(-4.0, 0.5), Vec2::new(4.0, 0.5));
            line(Vec2::new(-4.0, 3.5), Vec2::new(1.0, 3.5));
        }
        Icon::Tap => {
            // A hand with the index finger raised, tapping (like SF Symbols' hand.tap).
            let k = r.height().min(r.width()) / 27.0;
            let at = |x: f32, y: f32| ctr + Vec2::new(x, y + 1.5) * k;
            let mut pts: Vec<Pos2> = Vec::new();
            let arc = |pts: &mut Vec<Pos2>, cx: f32, cy: f32, rad: f32, a0: f32, a1: f32| {
                for i in 0..=8 {
                    let t = a0 + (a1 - a0) * i as f32 / 8.0;
                    pts.push(at(cx + rad * t.cos(), cy + rad * t.sin()));
                }
            };
            use std::f32::consts::PI;
            pts.push(at(-4.0, 2.5));
            arc(&mut pts, -2.0, -4.0, 2.0, PI, 2.0 * PI); // index fingertip
            pts.push(at(0.0, -0.8));
            arc(&mut pts, 1.5, -0.6, 1.5, PI, 2.0 * PI); // middle finger
            pts.push(at(3.0, 0.4));
            arc(&mut pts, 4.5, 0.6, 1.5, PI, 2.0 * PI); // ring finger
            pts.push(at(6.0, 5.5));
            pts.push(at(5.0, 8.5));
            pts.push(at(4.0, 9.5));
            pts.push(at(-0.5, 9.5));
            pts.push(at(-2.0, 8.0));
            pts.push(at(-6.2, 3.2));
            arc(&mut pts, -5.2, 2.2, 1.4, 0.75 * PI, 1.75 * PI); // thumb
            pts.push(at(-4.0, 2.5));
            p.add(egui::Shape::line(pts, s));
            // Knuckle lines and the "tap" rays above the fingertip.
            p.line_segment([at(0.0, -0.8), at(0.0, 2.0)], s);
            p.line_segment([at(3.0, 0.4), at(3.0, 2.6)], s);
            for ang in [-PI / 2.0, -0.78 * PI, -0.22 * PI] {
                let d = Vec2::new(ang.cos(), ang.sin());
                p.line_segment([at(-2.0 + d.x * 4.6, -4.0 + d.y * 4.6), at(-2.0 + d.x * 6.6, -4.0 + d.y * 6.6)], s);
            }
        }
        Icon::Fit => {
            p.rect_stroke(Rect::from_center_size(ctr, Vec2::new(17.0, 13.0)), Rounding::same(2.0), s);
            arrow(Vec2::new(-6.5, -4.5), Vec2::new(-2.5, -1.5));
            arrow(Vec2::new(6.5, 4.5), Vec2::new(2.5, 1.5));
        }
        Icon::ActualSize => {
            p.rect_stroke(Rect::from_center_size(ctr, Vec2::new(17.0, 13.0)), Rounding::same(2.0), s);
            p.text(ctr, egui::Align2::CENTER_CENTER, "1:1", egui::FontId::proportional(8.5), c);
        }
        Icon::FullScreen => {
            arrow(Vec2::new(-1.5, 1.5), Vec2::new(-7.0, 7.0));
            arrow(Vec2::new(1.5, -1.5), Vec2::new(7.0, -7.0));
        }
        Icon::ExitFullScreen => {
            arrow(Vec2::new(-7.0, 7.0), Vec2::new(-2.0, 2.0));
            arrow(Vec2::new(7.0, -7.0), Vec2::new(2.0, -2.0));
        }
        Icon::Gear => {
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::FRAC_PI_4;
                let d = Vec2::new(a.cos(), a.sin());
                p.line_segment([ctr + d * 5.0, ctr + d * 8.0], Stroke::new(2.2_f32, c));
            }
            p.circle_stroke(ctr, 5.5, s);
            p.circle_stroke(ctr, 2.2, s);
        }
        Icon::More => {
            // A plain ellipsis, like the system's More button (no circle around it).
            for i in -1..=1 {
                p.circle_filled(ctr + Vec2::new(i as f32 * 5.0, 0.0), 1.7, c);
            }
        }
        Icon::Display => {
            let m = Rect::from_center_size(ctr - Vec2::new(0.0, 2.0), Vec2::new(r.width() * 0.9, r.height() * 0.62));
            let w = (r.width() / 24.0).max(1.4);
            p.rect_stroke(m, Rounding::same(r.width() * 0.06), Stroke::new(w, c));
            p.line_segment([Pos2::new(ctr.x, m.max.y), Pos2::new(ctr.x, m.max.y + r.height() * 0.12)], Stroke::new(w, c));
            p.line_segment(
                [Pos2::new(ctr.x - r.width() * 0.2, m.max.y + r.height() * 0.14), Pos2::new(ctr.x + r.width() * 0.2, m.max.y + r.height() * 0.14)],
                Stroke::new(w, c),
            );
        }
        Icon::Picture => {
            p.rect_stroke(Rect::from_center_size(ctr, Vec2::new(18.0, 14.0)), Rounding::same(2.5), s);
            p.add(egui::Shape::line(vec![ctr + Vec2::new(-7.0, 5.0), ctr + Vec2::new(-2.0, -1.0), ctr + Vec2::new(2.0, 3.0), ctr + Vec2::new(4.0, 1.0), ctr + Vec2::new(7.0, 5.0)], s));
            p.circle_filled(ctr + Vec2::new(4.0, -3.0), 1.5, c);
        }
        Icon::Advanced => {
            for (y, x) in [(-4.0, 3.0), (0.0, -3.0), (4.0, 1.0)] {
                line(Vec2::new(-8.0, y), Vec2::new(8.0, y));
                p.circle_filled(ctr + Vec2::new(x, y), 2.2, c);
            }
        }
        Icon::Close => {
            let rad = r.width().min(r.height()) / 2.0;
            p.circle_filled(ctr, rad, c);
            let d = rad * 0.4;
            let x = Stroke::new(1.4_f32, Color32::from_rgb(28, 28, 30));
            p.line_segment([ctr + Vec2::new(-d, -d), ctr + Vec2::new(d, d)], x);
            p.line_segment([ctr + Vec2::new(-d, d), ctr + Vec2::new(d, -d)], x);
        }
        Icon::Drive => {
            // A drive box with its light (like SF Symbols' externaldrive).
            let b = Rect::from_center_size(ctr + Vec2::new(0.0, 1.0), Vec2::new(17.0, 9.0));
            p.rect_stroke(b, Rounding::same(2.5), s);
            line(Vec2::new(-8.5, -0.5), Vec2::new(8.5, -0.5));
            p.circle_filled(ctr + Vec2::new(5.0, 3.0), 1.1, c);
        }
        Icon::Pin => {
            // A simple angled pushpin matching SF Symbols' pin.
            line(Vec2::new(-1.5, -6.5), Vec2::new(5.5, 0.5));
            line(Vec2::new(0.0, -5.0), Vec2::new(-3.5, -1.5));
            line(Vec2::new(4.0, -1.0), Vec2::new(0.5, 2.5));
            line(Vec2::new(-4.5, -2.5), Vec2::new(1.5, 3.5));
            line(Vec2::new(-1.5, 1.0), Vec2::new(-6.0, 5.5));
        }
    }
}

/// A compact clickable pill badge in the HUD toolbar (mouse mode, lock LEDs, recording, etc.).
fn status_pill(ui: &mut egui::Ui, label: &str, fill: Color32, fg: Color32, help: &str) -> egui::Response {
    let b = egui::Button::new(RichText::new(label).size(10.5).color(fg))
        .fill(fill)
        .rounding(Rounding::same(5.0))
        .min_size(Vec2::new(0.0, 20.0));
    ui.add(b).on_hover_text(help)
}

/// Name a control we draw ourselves, so VoiceOver can read it.
fn name_for_voiceover(resp: &egui::Response, kind: egui::WidgetType, name: &str) {
    let enabled = resp.enabled();
    resp.widget_info(|| egui::WidgetInfo::labeled(kind, enabled, name));
}

/// A borderless toolbar button showing an icon, with a help tag. `name` is what VoiceOver says.
fn icon_button(ui: &mut egui::Ui, icon: Icon, name: &str, help: &str, on: bool, enabled: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(30.0, 26.0), if enabled { Sense::click() } else { Sense::hover() });
    name_for_voiceover(&resp, egui::WidgetType::Button, name);
    let p = ui.painter();
    // Under the pointer: the accent colour, as the ••• menu's rows are. Pressed: a little darker.
    // Turned on (keyboard shown, tapping…): a softer accent fill, so it still stands out.
    let hovered = enabled && resp.hovered();
    if hovered {
        let fill = if resp.is_pointer_button_down_on() { accent().gamma_multiply(0.8) } else { accent() };
        p.rect_filled(rect, Rounding::same(6.0), fill);
    } else if enabled && on {
        p.rect_filled(rect, Rounding::same(6.0), alpha(accent(), 90));
    }
    let c = if !enabled {
        Color32::from_white_alpha(70)
    } else if hovered || on {
        Color32::WHITE
    } else {
        hud_text()
    };
    draw_icon(p, rect, icon, c, 15.0);
    resp.on_hover_text(help)
}

/// A small text button in the toolbar.
fn text_button(ui: &mut egui::Ui, label: &str, help: &str, enabled: bool) -> egui::Response {
    ui.add_enabled(enabled, egui::Button::new(RichText::new(label).size(12.0)).min_size(Vec2::new(0.0, 26.0)))
        .on_hover_text(help)
}

/// A macOS segmented control. `dark` picks the dark look (dark mode, or a HUD panel).
fn segmented<T: PartialEq + Copy>(ui: &mut egui::Ui, value: &mut T, options: &[(T, &str)], dark: bool) -> bool {
    segmented_named(ui, value, options, &[], "", dark)
}

/// A segmented control with a hover tooltip on each segment (`helps` lines up with
/// `options`), as the Mac guidelines ask for in toolbars. VoiceOver reads each segment as
/// `group` then its label, for a control that has an icon, not words, beside it.
fn segmented_named<T: PartialEq + Copy>(ui: &mut egui::Ui, value: &mut T, options: &[(T, &str)], helps: &[&str], group: &str, dark: bool) -> bool {
    let mut changed = false;
    let track = if dark { Color32::from_rgb(44, 44, 46) } else { Color32::from_rgb(222, 222, 222) };
    let sel = if dark { Color32::from_rgb(92, 92, 95) } else { Color32::WHITE };
    let fg = if dark { hud_text() } else { text() };
    egui::Frame::none().fill(track).rounding(Rounding::same(7.0)).inner_margin(egui::Margin::same(2.0)).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;
            for (i, (v, label)) in options.iter().enumerate() {
                let on = *value == *v;
                let b = egui::Button::new(RichText::new(*label).size(12.0).color(fg))
                    .fill(if on { sel } else { Color32::TRANSPARENT })
                    .stroke(if on && !dark { Stroke::new(0.5_f32, Color32::from_black_alpha(25)) } else { Stroke::NONE })
                    .rounding(Rounding::same(5.0))
                    .min_size(Vec2::new(if dark { 52.0 } else { 64.0 }, 20.0));
                let mut resp = ui.add(b);
                if let Some(h) = helps.get(i) {
                    resp = resp.on_hover_text(*h);
                }
                let spoken = if group.is_empty() { label.to_string() } else { format!("{group}: {label}") };
                resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::RadioButton, true, on, &spoken));
                if resp.clicked() && !on {
                    *value = *v;
                    changed = true;
                }
            }
        });
    });
    changed
}

/// A Mac checkbox: a small rounded square, filled with the accent colour and a white tick
/// when on, with its label on the trailing side.
fn checkbox(ui: &mut egui::Ui, on: &mut bool, label: &str) -> egui::Response {
    let font = egui::FontId::proportional(13.0);
    let enabled = ui.is_enabled();
    let dark = ui.visuals().dark_mode;
    let text_color = ui.visuals().text_color();
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, text_color);
    let size = Vec2::new(14.0 + 6.0 + galley.size().x, 22.0_f32.max(galley.size().y));
    let (rect, mut resp) = ui.allocate_exact_size(size, Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let checked = *on;
    resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, enabled, checked, label));
    let p = ui.painter();
    let fade = if enabled { 1.0 } else { 0.45 };
    let bx = Rect::from_center_size(Pos2::new(rect.min.x + 7.0, rect.center().y), Vec2::splat(14.0));
    if checked {
        p.rect_filled(bx, Rounding::same(3.5), accent().gamma_multiply(fade));
        let pts = vec![bx.min + Vec2::new(3.5, 7.2), bx.min + Vec2::new(6.0, 9.8), bx.min + Vec2::new(10.5, 4.2)];
        p.add(egui::Shape::line(pts, Stroke::new(1.8_f32, Color32::WHITE.gamma_multiply(fade))));
    } else {
        let (fill, border) = if dark {
            (Color32::from_rgb(58, 58, 61), Color32::from_rgb(98, 98, 102))
        } else {
            (Color32::WHITE, Color32::from_black_alpha(60))
        };
        let hover = enabled && resp.hovered();
        p.rect_filled(bx, Rounding::same(3.5), if hover { fill.gamma_multiply(1.4) } else { fill }.gamma_multiply(fade));
        p.rect_stroke(bx, Rounding::same(3.5), Stroke::new(0.75_f32, border.gamma_multiply(fade)));
    }
    let gpos = Pos2::new(bx.max.x + 6.0, rect.center().y - galley.size().y / 2.0);
    p.galley(gpos, galley, text_color.gamma_multiply(fade));
    resp
}

/// A small arrow on top of a popover, pointing up at the toolbar button that opened it.
fn popover_arrow(ctx: &egui::Context, layer: egui::LayerId, panel: Rect, button: Rect) {
    let x = button.center().x.clamp(panel.min.x + 16.0, panel.max.x - 16.0);
    let y = panel.min.y;
    let p = ctx.layer_painter(layer);
    p.add(egui::Shape::convex_polygon(
        vec![Pos2::new(x - 9.0, y + 0.5), Pos2::new(x, y - 8.0), Pos2::new(x + 9.0, y + 0.5)],
        crate::theme::hud_fill(),
        Stroke::NONE,
    ));
    let edge = Stroke::new(1.0_f32, crate::theme::hud_stroke());
    p.line_segment([Pos2::new(x - 9.0, y), Pos2::new(x, y - 8.5)], edge);
    p.line_segment([Pos2::new(x, y - 8.5), Pos2::new(x + 9.0, y)], edge);
}

/// One row of a Settings form: the label right-aligned in its column, the controls beside it.
fn form_row(ui: &mut egui::Ui, label: &str, add: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(Vec2::new(150.0, 22.0), Sense::hover());
        if !label.is_empty() {
            ui.painter().text(Pos2::new(r.max.x, r.center().y), egui::Align2::RIGHT_CENTER, label, egui::FontId::proportional(13.0), text());
        }
        ui.vertical(|ui| add(ui));
    });
}

fn form_note(ui: &mut egui::Ui, note: &str) {
    ui.horizontal(|ui| {
        ui.add_space(158.0);
        ui.add(egui::Label::new(RichText::new(note).size(11.0).color(muted())).wrap());
    });
}

fn form_separator(ui: &mut egui::Ui) {
    ui.add_space(4.0);
    ui.separator();
    ui.add_space(4.0);
}

impl Console {
    /// (dot colour, short status) for the toolbar and window title.
    pub(super) fn status_line(&self) -> (Color32, String) {
        if !self.connected() {
            let t = if self.auto_connect { "Looking for the dongle…" } else { "Not connected" };
            return (if self.auto_connect { Color32::from_rgb(255, 159, 10) } else { hud_muted() }, t.to_string());
        }
        if self.st.no_video == 0 && self.st.w > 0 {
            let keys = if self.st.km_okay { "" } else { " · keyboard not attached" };
            return (Color32::from_rgb(48, 209, 88), format!("{}×{} · {} Hz · {} fps{keys}", self.st.w, self.st.h, self.st.hz, self.shown_fps));
        }
        let why = if self.st.fpga_loading || self.st.no_video == 99 {
            "Starting…"
        } else {
            proto::NO_VIDEO_NAMES.get(self.st.no_video as usize).copied().unwrap_or("No picture")
        };
        (Color32::from_rgb(255, 159, 10), why.to_string())
    }

    // ------------------------------------------------------------ toolbar
    /// A floating HUD toolbar, like QuickTime Player's controls. It shows while there's no
    /// picture, when the pointer comes to the top of the window, or while one of its menus is
    /// open; otherwise the server's screen has the whole window.
    pub(super) fn toolbar(&mut self, ctx: &egui::Context) {
        let live = self.connected() && self.st.no_video == 0;
        let pointer = ctx.input(|i| i.pointer.latest_pos());
        // While choosing an area for Text from Screen, the toolbar keeps out of the way.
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
        let a = ctx.animate_bool_with_time(egui::Id::new("bar-fade"), shown, 0.2);
        if a <= 0.0 {
            self.bar_rect = None;
            return;
        }
        if shown && !want {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        let on = self.connected();
        let r = egui::Area::new(egui::Id::new("bar"))
            .anchor(egui::Align2::CENTER_TOP, Vec2::new(0.0, if crate::theme::reduce_motion() { 12.0 } else { 12.0 - (1.0 - a) * 20.0 }))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                ui.set_opacity(a);
                hud_style(ui);
                hud_frame().inner_margin(egui::Margin::symmetric(10.0, 5.0)).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        let (dot, words) = self.status_line();
                        ui.add_space(4.0);
                        let (r, p) = ui.allocate_painter(Vec2::new(10.0, 26.0), Sense::hover());
                        p.circle_filled(r.rect.center(), 3.5, dot);
                        ui.add_space(2.0);
                        let status = ui.label(RichText::new(words).size(11.5).color(hud_muted()));
                        // The last message (or why the connection last dropped) stays readable
                        // here after its notice fades.
                        let note = if !self.connected() && !self.quiet_note.is_empty() { &self.quiet_note } else { &self.message };
                        if !note.is_empty() {
                            status.on_hover_text(note.as_str());
                        }
                        if live {
                            ui.add_space(4.0);
                            if !self.st.km_okay {
                                let _ = status_pill(
                                    ui,
                                    "No K/M",
                                    Color32::from_rgba_unmultiplied(255, 159, 10, 55),
                                    Color32::from_rgb(255, 185, 60),
                                    "Keyboard and mouse aren't reaching the server — check the USB cable to the server.",
                                );
                            }
                            let (mlabel, mhelp) = if self.rel_mode {
                                ("Rel", "Relative mouse mode (click to switch to Absolute)")
                            } else {
                                ("Abs", "Absolute mouse mode (click to switch to Relative)")
                            };
                            if status_pill(ui, mlabel, Color32::from_white_alpha(20), hud_text(), mhelp).clicked() {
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
                                    && status_pill(ui, lbl, alpha(accent(), 85), Color32::WHITE, &format!("{lbl} Lock is on — click to toggle")).clicked()
                                {
                                    self.run_action(ctx, act);
                                }
                            }
                            if self.keep_awake
                                && status_pill(
                                    ui,
                                    "Awake",
                                    Color32::from_rgba_unmultiplied(48, 209, 88, 50),
                                    Color32::from_rgb(90, 230, 125),
                                    "Keep Server Awake is on (click to turn off)",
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
                                    Color32::from_rgb(220, 48, 48),
                                    Color32::WHITE,
                                    "Recording screen clip (click to stop and save)",
                                )
                                .clicked()
                                {
                                    self.run_action(ctx, Action::ToggleRecordClip);
                                }
                                ctx.request_repaint_after(Duration::from_millis(500));
                            }
                        }
                        ui.add_space(6.0);
                        ui.separator();
                        if let Some((_, _, _, label)) = self.repeat.clone() {
                            let b = egui::Button::new(RichText::new(format!("Tapping {label} — Stop")).size(12.0).color(Color32::WHITE))
                                .fill(accent())
                                .min_size(Vec2::new(0.0, 24.0));
                            if ui.add(b).on_hover_text("Stop tapping the boot key").clicked() {
                                self.repeat = None;
                            }
                            ui.separator();
                        }
                        // The text button gets a group of its own, so it doesn't read as part of
                        // the symbol buttons beside it.
                        if text_button(ui, "Ctrl-Alt-Del", "Send Control-Alt-Delete to the server", on).clicked() {
                            self.run_action(ctx, Action::CtrlAltDel);
                        }
                        ui.separator();
                        let kb_name = if self.show_keyboard { "Hide Keyboard" } else { "Show Keyboard" };
                        if icon_button(ui, Icon::Keyboard, kb_name, "Show or hide the on-screen keyboard", self.show_keyboard, on).clicked() {
                            self.run_action(ctx, Action::ToggleKeyboard);
                        }
                        let typ = icon_button(ui, Icon::Text, "Type Text on Server", "Type text on the server (paste a password or command)", self.show_type, on);
                        self.type_button = Some(typ.rect);
                        if typ.clicked() {
                            if self.show_type {
                                self.show_type = false;
                            } else {
                                self.popup = 0;
                                self.run_action(ctx, Action::TypeText);
                            }
                        }
                        let grab = icon_button(ui, Icon::TextGrab, "Copy Text from Screen", "Copy text from the screen: drag across text to read it and copy it", self.grab.busy(), on && live);
                        self.grab_button = Some(grab.rect);
                        if grab.clicked() {
                            if self.grab.picking {
                                self.cancel_text_grab();
                            } else {
                                self.run_action(ctx, Action::CopyText);
                            }
                        }
                        let help = format!(
                            "One-Tap Key: keep tapping {} while the server starts, to open its setup or boot menu",
                            REPEAT_KEYS[self.repeat_key].0
                        );
                        let boot = icon_button(ui, Icon::Tap, "One-Tap Key", &help, self.repeat.is_some(), on);
                        self.boot_popup(ui, &boot);
                        ui.separator();
                        if self.has_drive() {
                            self.drive_switch(ui);
                            ui.separator();
                        }
                        let fit = self.zoom == Zoom::Fit;
                        let (icon, help) = match self.zoom {
                            Zoom::Fit => (Icon::Fit, "Fit to window (click for 100%; ⌘-scroll to zoom)".to_string()),
                            Zoom::Scale(s) => (
                                Icon::ActualSize,
                                format!("Zoom {}% (click to fit window; ⌘-scroll to zoom, middle-drag to pan)", (s * 100.0).round() as i32),
                            ),
                        };
                        let name = if fit { "Actual Size" } else { "Fit to Window" };
                        if icon_button(ui, icon, name, &help, false, true).clicked() {
                            self.run_action(ctx, if fit { Action::ActualSize } else { Action::FitWindow });
                        }
                        let (icon, help) = if self.fullscreen {
                            (Icon::ExitFullScreen, "Exit full screen (Control-Command-F)")
                        } else {
                            (Icon::FullScreen, "Enter full screen (Control-Command-F)")
                        };
                        let name = if self.fullscreen { "Exit Full Screen" } else { "Enter Full Screen" };
                        if icon_button(ui, icon, name, help, false, true).clicked() {
                            self.run_action(ctx, Action::ToggleFullScreen);
                        }
                        let pin_help = if self.pin_toolbar {
                            "Toolbar pinned (click to auto-hide over live picture)"
                        } else {
                            "Pin toolbar so it stays visible over the live picture"
                        };
                        if icon_button(ui, Icon::Pin, "Pin Toolbar", pin_help, self.pin_toolbar, true).clicked() {
                            self.run_action(ctx, Action::TogglePinToolbar);
                        }
                        // Settings live in the app menu (Command-Comma), not in the toolbar.
                        let more = icon_button(ui, Icon::More, "More", "More commands", false, true);
                        self.more_popup(ui, &more);
                    });
                });
            });
        self.bar_rect = Some(r.response.rect);
        self.type_box(ctx, r.response.rect);
    }

    /// The KVM-Go USB drive switch in the toolbar: which side its microSD card shows up on.
    fn drive_switch(&mut self, ui: &mut egui::Ui) {
        ui.add_space(4.0);
        let (r, resp) = ui.allocate_exact_size(Vec2::new(22.0, 26.0), Sense::hover());
        name_for_voiceover(&resp, egui::WidgetType::Label, "USB Drive");
        draw_icon(ui.painter(), r, Icon::Drive, hud_muted(), 15.0);
        resp.on_hover_text("USB Drive: the KVM-Go's microSD card shows up as a USB drive on one side at a time.");
        ui.add_space(4.0);
        let mut on_server = self.st.drive_on_server.unwrap_or(false);
        let helps = [
            "Use the USB drive on this Mac. Eject it on the server first, so no files are lost.",
            "Move the USB drive to the server. Eject it on this Mac first, or files may be lost.",
        ];
        if segmented_named(ui, &mut on_server, &[(false, "This Mac"), (true, "Server")], &helps, "USB Drive", true) {
            self.set_drive(on_server);
        }
        ui.add_space(2.0);
    }

    /// Keeps a popover centered under its button without clipping past either window edge.
    fn clamp_popup_x(ctx: &egui::Context, center_x: f32, width: f32) -> f32 {
        let max_x = (ctx.screen_rect().max.x - width - 8.0).max(8.0);
        (center_x - width / 2.0).clamp(8.0, max_x)
    }

    /// A HUD popover hanging under a toolbar button, with an arrow pointing at it. Closes when
    /// clicking elsewhere or pressing Escape. Only one popover shows at a time.
    fn hud_popup(&mut self, ui: &mut egui::Ui, which: u8, button: &egui::Response, width: f32, add: impl FnOnce(&mut Self, &mut egui::Ui)) {
        if button.clicked() {
            self.popup = if self.popup == which { 0 } else { which };
            self.show_type = false;
        }
        if self.popup != which {
            return;
        }
        let ctx = ui.ctx().clone();
        let x = Self::clamp_popup_x(&ctx, button.rect.center().x, width);
        let r = egui::Area::new(egui::Id::new(("hud-popup", which)))
            .fixed_pos(Pos2::new(x, button.rect.max.y + 12.0))
            .order(egui::Order::Foreground)
            .show(&ctx, |ui| {
                hud_style(ui);
                hud_frame().inner_margin(egui::Margin::same(12.0)).show(ui, |ui| {
                    ui.set_width(width - 24.0);
                    add(self, ui);
                });
            });
        popover_arrow(&ctx, r.response.layer_id, r.response.rect, button.rect);
        self.popup_rect = Some(r.response.rect);
        // A pop-up button's menu inside the popover counts as inside.
        let menu_open = ctx.memory(|m| m.any_popup_open());
        let clicked_outside = !menu_open
            && ctx.input(|i| i.pointer.any_click())
            && ctx.input(|i| i.pointer.interact_pos()).is_some_and(|p| !r.response.rect.contains(p) && !button.rect.contains(p));
        if clicked_outside || (!menu_open && ctx.input(|i| i.key_pressed(egui::Key::Escape))) {
            self.popup = 0;
        }
    }

    fn boot_popup(&mut self, ui: &mut egui::Ui, button: &egui::Response) {
        self.hud_popup(ui, 1, button, 280.0, |this, ui| {
            ui.label(RichText::new("One-Tap Key").font(bold(13.0)).color(hud_text()));
            ui.label(RichText::new("Keeps tapping a key while the server starts, to open its setup or boot menu.").size(11.0).color(hud_muted()));
            ui.add_space(6.0);
            egui::Grid::new("one-tap-grid").num_columns(2).spacing([8.0, 8.0]).show(ui, |ui| {
                ui.label(RichText::new("Key:").color(hud_muted()));
                // More than a handful of choices: a pop-up button rather than a row of buttons.
                egui::ComboBox::from_id_salt("one-tap-key")
                    .width(90.0)
                    .selected_text(REPEAT_KEYS[this.repeat_key].0)
                    .show_ui(ui, |ui| {
                        // egui draws the menu's frame with the HUD's dark fill but lays out its
                        // items with the app's own (light) theme; restyle them to match.
                        hud_style(ui);
                        for (i, (n, _)) in REPEAT_KEYS.iter().enumerate() {
                            ui.selectable_value(&mut this.repeat_key, i, *n);
                        }
                    });
                ui.end_row();
                ui.label(RichText::new("Every:").color(hud_muted()));
                let options: Vec<(usize, &str)> = REPEAT_EVERY.iter().enumerate().map(|(i, (n, _))| (i, *n)).collect();
                segmented(ui, &mut this.repeat_every, &options, true);
                ui.end_row();
            });
            ui.add_space(8.0);
            let running = this.repeat.is_some();
            let label = if running { "Stop Tapping".to_string() } else { format!("Start Tapping {}", REPEAT_KEYS[this.repeat_key].0) };
            let b = egui::Button::new(RichText::new(label).color(Color32::WHITE))
                .fill(if running { Color32::from_rgb(72, 72, 76) } else { accent() })
                .rounding(Rounding::same(6.0))
                .min_size(Vec2::new(ui.available_width(), 26.0));
            if ui.add(b).clicked() {
                if running {
                    this.repeat = None;
                } else {
                    this.start_boot_key(this.repeat_key);
                }
                this.popup = 0;
            }
        });
    }

    fn more_popup(&mut self, ui: &mut egui::Ui, button: &egui::Response) {
        let on = self.connected();
        let ctx = ui.ctx().clone();
        self.hud_popup(ui, 2, button, 268.0, |this, ui| {
            // A menu row drawn the way Mac menus draw them: a tick column on the leading side,
            // and the row under the pointer highlighted in the accent colour with white text.
            let item = |ui: &mut egui::Ui, label: &str, enabled: bool, ticked: bool| -> bool {
                let size = Vec2::new(ui.available_width(), 22.0);
                let (rect, resp) = ui.allocate_exact_size(size, if enabled { Sense::click() } else { Sense::hover() });
                let lit = enabled && (resp.hovered() || resp.has_focus());
                let fg = if lit {
                    Color32::WHITE
                } else if enabled {
                    hud_text()
                } else {
                    hud_muted()
                };
                let p = ui.painter();
                if lit {
                    p.rect_filled(rect, Rounding::same(5.0), accent());
                }
                if ticked {
                    let c = Pos2::new(rect.min.x + 10.0, rect.center().y);
                    let pts = vec![c + Vec2::new(-3.5, 0.0), c + Vec2::new(-1.0, 2.8), c + Vec2::new(3.5, -3.2)];
                    p.add(egui::Shape::line(pts, Stroke::new(1.6_f32, fg)));
                }
                p.text(Pos2::new(rect.min.x + 22.0, rect.center().y), egui::Align2::LEFT_CENTER, label, egui::FontId::proportional(13.0), fg);
                let label = label.to_string();
                resp.widget_info(|| {
                    if ticked {
                        egui::WidgetInfo::selected(egui::WidgetType::Checkbox, enabled, true, &label)
                    } else {
                        egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, &label)
                    }
                });
                resp.clicked()
            };
            ui.spacing_mut().item_spacing.y = 1.0;
            let mut chosen = None;
            if item(ui, "Type Clipboard", on, false) {
                chosen = Some(Action::TypeClipboard);
            }
            if item(ui, "Send Windows Key", on, false) {
                chosen = Some(Action::WindowsKey);
            }
            for (label, a, bit) in [("Caps Lock", Action::CapsLock, proto::LED_CAPS), ("Num Lock", Action::NumLock, proto::LED_NUM), ("Scroll Lock", Action::ScrollLock, proto::LED_SCROLL)] {
                let lit = on && this.st.leds & bit != 0;
                if item(ui, label, on, lit) {
                    chosen = Some(a);
                }
            }
            ui.separator();
            if item(ui, "Save Snapshot to Desktop", on, false) {
                chosen = Some(Action::Snapshot);
            }
            let rec_label = if this.recorder.recording {
                let s = this.recorder.elapsed_secs();
                format!("Stop & Save Clip ({}:{:02})", s / 60, s % 60)
            } else {
                "Start Recording Clip".to_string()
            };
            if item(ui, &rec_label, on, this.recorder.recording) {
                chosen = Some(Action::ToggleRecordClip);
            }
            if this.recorder.rolling_enabled || this.recorder.rolling_count() > 0 {
                let has_roll = on && this.recorder.rolling_count() > 0;
                if item(ui, "Save Last 15 Seconds", has_roll, false) {
                    chosen = Some(Action::SaveRollingClip);
                }
            }
            ui.separator();
            if item(ui, "Zoom In", on, false) {
                chosen = Some(Action::ZoomIn);
            }
            if item(ui, "Zoom Out", on, false) {
                chosen = Some(Action::ZoomOut);
            }
            if item(ui, "Fit to Window", true, this.zoom == Zoom::Fit) {
                chosen = Some(Action::FitWindow);
            }
            if item(ui, "Actual Size (100%)", true, matches!(this.zoom, Zoom::Scale(s) if (s - 1.0).abs() < 0.01)) {
                chosen = Some(Action::ActualSize);
            }
            if item(ui, "Keep Toolbar Visible", true, this.pin_toolbar) {
                chosen = Some(Action::TogglePinToolbar);
            }
            ui.separator();
            if item(ui, "Keep Server Awake", on, this.keep_awake) {
                chosen = Some(Action::ToggleKeepAwake);
            }
            if this.openterface() && item(ui, "Monitor HDMI/DP Audio", on, this.audio_enabled) {
                chosen = Some(Action::ToggleAudio);
            }
            if this.has_drive() {
                let on_server = this.st.drive_on_server == Some(true);
                let label = if on_server { "Move USB Drive to This Mac" } else { "Move USB Drive to Server" };
                if item(ui, label, on, false) {
                    this.set_drive(!on_server);
                    this.popup = 0;
                }
            }
            // An Openterface's picture is digital: nothing to adjust.
            if !this.openterface() && item(ui, "Auto-Adjust Picture", on, false) {
                chosen = Some(Action::AutoAdjust);
            }
            let replug_label = if this.openterface() { "Let Go of All Keys" } else { "Reconnect Keyboard and Mouse" };
            if item(ui, replug_label, on, false) {
                chosen = Some(Action::ReplugKeyboard);
            }
            if this.adapters.len() > 1 {
                ui.separator();
                let mut switch_to = None;
                for (id, label) in &this.adapters {
                    let active = this.active_adapter_id.as_deref() == Some(id.as_str());
                    if item(ui, &format!("Use {label}"), true, active) && !active {
                        switch_to = Some(id.clone());
                    }
                }
                if let Some(id) = switch_to {
                    this.switch_adapter(Some(id));
                    this.popup = 0;
                }
            }
            ui.separator();
            if item(ui, "Check for Updates…", this.update_rx.is_none(), false) {
                chosen = Some(Action::CheckUpdates);
            }
            if item(ui, "Settings…", true, false) {
                chosen = Some(Action::Settings);
            }
            ui.separator();
            if on {
                if item(ui, "Disconnect", true, false) {
                    chosen = Some(Action::Disconnect);
                }
            } else if item(ui, "Connect", true, false) {
                chosen = Some(Action::Connect);
            }
            if let Some(a) = chosen {
                this.run_action(&ctx, a);
                this.popup = 0;
            }
        });
    }

    /// A HUD popover under the Type Text button: paste text, press Type, and it's typed on the
    /// server. Supports password masking, target keyboard layouts, clipboard typing, and saved snippets.
    fn type_box(&mut self, ctx: &egui::Context, bar: Rect) {
        if !self.show_type {
            self.type_rect = None;
            return;
        }
        let button = self.type_button.unwrap_or(bar);
        let width = 420.0;
        let x = Self::clamp_popup_x(ctx, button.center().x, width);
        let can_type = !self.type_text.is_empty() && self.connected();
        let submit_key = can_type && ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Enter));
        let r = egui::Area::new(egui::Id::new("type-box"))
            .fixed_pos(Pos2::new(x, button.max.y + 12.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                hud_style(ui);
                hud_frame().inner_margin(egui::Margin::same(12.0)).show(ui, |ui| {
                    ui.set_width(width - 24.0);
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("Type Text on Server").font(bold(13.0)).color(hud_text()));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            egui::ComboBox::from_id_salt("type-kb-layout")
                                .width(126.0)
                                .selected_text(self.kb_layout.name())
                                .show_ui(ui, |ui| {
                                    hud_style(ui);
                                    for l in proto::KeyboardLayout::ALL {
                                        ui.selectable_value(&mut self.kb_layout, l, l.name());
                                    }
                                });
                        });
                    });
                    ui.label(
                        RichText::new(format!(
                            "Paste or write text. Typed with {} layout. Nothing is sent until you click Type.",
                            self.kb_layout.name()
                        ))
                        .size(11.0)
                        .color(hud_muted()),
                    );
                    ui.add_space(2.0);
                    ui.visuals_mut().extreme_bg_color = Color32::from_black_alpha(90);
                    ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.0_f32, Color32::from_white_alpha(30));
                    let edit = if self.mask_type_text {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.type_text)
                                .password(true)
                                .hint_text("Masked password or secret…")
                                .desired_width(f32::INFINITY),
                        )
                    } else {
                        ui.add(egui::TextEdit::multiline(&mut self.type_text).desired_rows(3).desired_width(f32::INFINITY))
                    };
                    if self.type_focus {
                        edit.request_focus();
                        self.type_focus = false;
                    }
                    ui.horizontal(|ui| {
                        checkbox(ui, &mut self.type_enter, "Press Return at the end");
                        ui.add_space(8.0);
                        checkbox(ui, &mut self.mask_type_text, "Mask text");
                    });
                    let skipped = self.type_text.chars().filter(|c| proto::hid_for_char_in(*c, self.kb_layout).is_none()).count();
                    if skipped > 0 {
                        ui.label(RichText::new(format!("{skipped} character(s) can't be typed with {} and will be skipped.", self.kb_layout.name())).size(11.0).color(Color32::from_rgb(255, 159, 10)));
                    }
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        let clip_btn = egui::Button::new("Type Clipboard").fill(Color32::from_rgb(72, 72, 76)).min_size(Vec2::new(0.0, 22.0));
                        if ui.add_enabled(self.connected(), clip_btn).on_hover_text("Immediately type plain text from your clipboard").clicked() {
                            self.type_clipboard();
                            self.show_type = false;
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let clicked = ui.add_enabled(can_type, default_button("Type")).on_hover_text("Type text (⌘Return)").clicked();
                            if clicked || submit_key {
                                let text = std::mem::take(&mut self.type_text);
                                self.type_out(&text, self.type_enter);
                                self.show_type = false;
                            }
                            let cancel = egui::Button::new("Cancel").fill(Color32::from_rgb(72, 72, 76)).min_size(Vec2::new(72.0, 22.0));
                            if ui.add(cancel).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                self.show_type = false;
                            }
                        });
                    });
                    ui.add_space(6.0);
                    ui.separator();
                    ui.add_space(4.0);
                    ui.label(RichText::new("Saved Snippets (click to type; Shift-click to load)").size(11.0).color(hud_muted()));
                    let mut remove_idx = None;
                    let mut run_snippet: Option<String> = None;
                    let mut load_snippet: Option<String> = None;
                    let shift_down = ui.input(|i| i.modifiers.shift);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
                        for (i, (name, body)) in self.snippets.iter().enumerate() {
                            let b = egui::Button::new(RichText::new(name).size(11.5).color(hud_text()))
                                .fill(Color32::from_white_alpha(20))
                                .rounding(Rounding::same(5.0))
                                .min_size(Vec2::new(0.0, 22.0));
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
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.snippet_name)
                                .hint_text("Snippet name…")
                                .desired_width(140.0),
                        );
                        let can_save = !self.snippet_name.trim().is_empty() && !self.type_text.is_empty();
                        let save = egui::Button::new("Save Snippet").fill(Color32::from_rgb(72, 72, 76)).min_size(Vec2::new(0.0, 22.0));
                        if ui.add_enabled(can_save, save).on_hover_text("Save current text as a reusable snippet (right-click any snippet to remove)").clicked() {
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
        popover_arrow(ctx, r.response.layer_id, r.response.rect, button);
        self.type_rect = Some(r.response.rect);
    }

    /// A HUD panel under the Copy Text from Screen button with the text that was read (and
    /// copied). It can be corrected here, copied again or typed on the server.
    pub(super) fn text_grab_panel(&mut self, ctx: &egui::Context) {
        self.grab_rect = None;
        if self.grab.text.is_none() {
            return;
        }
        let Some(button) = self.grab_button.filter(|_| self.bar_rect.is_some()) else { return };
        let width = 520.0;
        let x = Self::clamp_popup_x(ctx, button.center().x, width);
        let r = egui::Area::new(egui::Id::new("text-grab-panel"))
            .fixed_pos(Pos2::new(x, button.max.y + 12.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                hud_style(ui);
                hud_frame().inner_margin(egui::Margin::same(12.0)).show(ui, |ui| {
                    ui.set_width(width - 24.0);
                    ui.label(RichText::new("Text from Screen").font(bold(13.0)).color(hud_text()));
                    ui.label(RichText::new("Copied to the clipboard. Check it, and correct anything that was misread.").size(11.0).color(hud_muted()));
                    ui.add_space(2.0);
                    ui.visuals_mut().extreme_bg_color = Color32::from_black_alpha(90);
                    ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.0_f32, Color32::from_white_alpha(30));
                    let Some(text) = self.grab.text.as_mut() else { return };
                    let edit = textgrab::text_box(ui, text, 3, 6.0, Vec2::new(6.0, 4.0));
                    if self.grab.focus {
                        edit.request_focus();
                        self.grab.focus = false;
                    }
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        let typ = egui::Button::new("Type on Server…").fill(Color32::from_rgb(72, 72, 76)).min_size(Vec2::new(0.0, 22.0));
                        if ui.add_enabled(self.connected(), typ).on_hover_text("Type this text on the server, after a check").clicked() {
                            self.type_grabbed();
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.add(default_button("Done")).clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                                self.grab.text = None;
                            }
                            let copy = egui::Button::new("Copy").fill(Color32::from_rgb(72, 72, 76)).min_size(Vec2::new(72.0, 22.0));
                            if ui.add(copy).on_hover_text("Copy the text as it is now").clicked() {
                                self.copy_grabbed(ui.ctx());
                            }
                        });
                    });
                });
            });
        popover_arrow(ctx, r.response.layer_id, r.response.rect, button);
        self.grab_rect = Some(r.response.rect);
    }

    // ------------------------------------------------------------ keyboard viewer
    /// An on-screen keyboard in a HUD panel floating over the bottom of the picture, like the
    /// macOS Keyboard Viewer. No numeric keypad.
    pub(super) fn keyboard_panel(&mut self, ctx: &egui::Context) {
        if !self.show_keyboard {
            self.vkb_rect = None;
            return;
        }
        let screen_w = ctx.screen_rect().width();
        let unit = ((screen_w - 80.0) / 19.0).clamp(24.0, 32.0);
        let gap = 4.0;
        // A HUD panel people can drag out of the way of the picture (by its title or edges).
        let screen = ctx.screen_rect();
        let r = egui::Area::new(egui::Id::new("vkb"))
            .pivot(egui::Align2::CENTER_BOTTOM)
            .default_pos(Pos2::new(screen.center().x, screen.max.y - 14.0))
            .movable(true)
            .constrain(true)
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                hud_style(ui);
                hud_frame().inner_margin(egui::Margin::symmetric(12.0, 10.0)).show(ui, |ui| {
                    ui.set_max_width(unit * 18.6);
                    // Title row: the HUD close button (an x in a circle) on the leading side.
                    ui.horizontal(|ui| {
                        let (r, resp) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::click());
                        let c = if resp.hovered() { hud_text() } else { hud_muted() };
                        draw_icon(ui.painter(), r.shrink(1.0), Icon::Close, c, 14.0);
                        name_for_voiceover(&resp, egui::WidgetType::Button, "Close Keyboard");
                        if resp.on_hover_text("Close the keyboard").clicked() {
                            self.show_keyboard = false;
                        }
                        ui.add_space(6.0);
                        ui.label(RichText::new("Keyboard").font(bold(12.0)));
                        ui.label(RichText::new("Modifier keys: click once for the next key, twice to hold, again to let go.").size(11.0).color(hud_muted()));
                    });
                    ui.add_space(4.0);
                    ui.add_enabled_ui(self.connected(), |ui| {
                        ui.spacing_mut().item_spacing.y = gap;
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
                                        Some(ModState::Once) => (alpha(accent(), 120), Color32::WHITE),
                                        Some(ModState::Held) => (accent(), Color32::WHITE),
                                        None if proto::is_modifier(u) => (hud_modkey(), hud_muted()),
                                        None => (hud_key(), hud_text()),
                                    };
                                    let cap = if shift.is_empty() { label.to_string() } else { format!("{shift}\n{label}") };
                                    let b = egui::Button::new(RichText::new(cap).size(11.0).color(color))
                                        .fill(fill)
                                        .rounding(Rounding::same(5.0))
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
                            ui.label(RichText::new("Shortcuts").size(11.0).color(hud_muted()));
                            for (label, seq) in proto::SHORTCUTS {
                                if ui.add(egui::Button::new(RichText::new(*label).size(11.0)).fill(hud_modkey())).clicked() {
                                    self.press_sequence(seq);
                                }
                            }
                            if ui.add(egui::Button::new(RichText::new("Release All Keys").size(11.0)).fill(hud_modkey())).clicked() {
                                self.release_all();
                            }
                        });
                    });
                });
            });
        self.vkb_rect = Some(r.response.rect);
    }

    // ------------------------------------------------------------ settings window
    /// Settings in a window of its own (Command-Comma), with General, Picture and Advanced
    /// tabs in its toolbar. The window's title is the tab's name.
    pub(super) fn settings_window(&mut self, ctx: &egui::Context) {
        if !self.show_settings {
            return;
        }
        let title = match self.settings_tab {
            SettingsTab::General => "General",
            SettingsTab::Picture => "Picture",
            SettingsTab::Advanced => "Advanced",
        };
        // The pane buttons sit in the title-bar area, as a Mac settings toolbar does, and the
        // window takes the height of the pane shown (measured on the previous frame).
        let vb = egui::ViewportBuilder::default()
            .with_title(title)
            .with_inner_size([560.0, self.settings_height])
            .with_resizable(false)
            .with_minimize_button(false)
            .with_maximize_button(false)
            .with_fullsize_content_view(true)
            .with_titlebar_shown(false)
            .with_title_shown(true);
        ctx.show_viewport_immediate(egui::ViewportId::from_hash_of("settings"), vb, |ctx, class| {
            if class == egui::ViewportClass::Embedded {
                // This system can't open another window: show it inside the main one.
                let mut open = true;
                egui::Window::new(title).open(&mut open).collapsible(false).resizable(false).default_width(560.0).show(ctx, |ui| {
                    self.settings_contents(ui);
                });
                if !open {
                    self.show_settings = false;
                }
                return;
            }
            let close = ctx.input(|i| {
                i.viewport().close_requested()
                    || i.key_pressed(egui::Key::Escape)
                    || (i.modifiers.command && i.key_pressed(egui::Key::W))
            });
            if close {
                self.show_settings = false;
            }
            crate::theme::follow(ctx);
            // Room for the window's title above the pane buttons.
            let (top, bottom) = (30.0, 18.0);
            egui::CentralPanel::default()
                .frame(egui::Frame::none().fill(bg()).inner_margin(egui::Margin { left: 20.0, right: 20.0, top, bottom }))
                .show(ctx, |ui| {
                    // Measured in a scope of its own: the panel itself always fills the window.
                    // Cap height and scroll if e.g. Advanced lists many USB devices.
                    let mut used = 0.0_f32;
                    egui::ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
                        used = ui.scope(|ui| self.settings_contents(ui)).response.rect.height();
                    });
                    let wanted = (used + top + bottom).ceil().min(680.0);
                    if (wanted - self.settings_height).abs() > 1.0 {
                        self.settings_height = wanted;
                        ctx.request_repaint();
                    }
                });
        });
    }

    fn settings_contents(&mut self, ui: &mut egui::Ui) {
        // Toolbar tabs: icon above label, the selected one tinted.
        ui.horizontal(|ui| {
            let total = 3.0 * 76.0;
            ui.add_space(((ui.available_width() - total) / 2.0).max(0.0));
            for (tab, icon, label) in [
                (SettingsTab::General, Icon::Gear, "General"),
                (SettingsTab::Picture, Icon::Picture, "Picture"),
                (SettingsTab::Advanced, Icon::Advanced, "Advanced"),
            ] {
                let (r, resp) = ui.allocate_exact_size(Vec2::new(72.0, 48.0), Sense::click());
                let on = self.settings_tab == tab;
                resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::RadioButton, true, on, label));
                let p = ui.painter();
                if on || resp.hovered() {
                    let f = match (crate::theme::is_dark(), on) {
                        (true, true) => Color32::from_rgb(52, 52, 54),
                        (true, false) => Color32::from_rgb(40, 40, 42),
                        (false, true) => Color32::from_rgb(222, 222, 222),
                        (false, false) => Color32::from_rgb(229, 229, 229),
                    };
                    p.rect_filled(r, Rounding::same(6.0), f);
                }
                let c = if on { accent() } else { muted() };
                draw_icon(p, Rect::from_center_size(r.center() - Vec2::new(0.0, 8.0), Vec2::splat(22.0)), icon, c, 18.0);
                p.text(r.center() + Vec2::new(0.0, 13.0), egui::Align2::CENTER_CENTER, label, egui::FontId::proportional(11.0), if on { accent() } else { text() });
                if resp.clicked() {
                    self.settings_tab = tab;
                }
            }
        });
        ui.add_space(6.0);
        // The toolbar's hairline runs the full width of the window.
        let (line, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
        let full = ui.ctx().screen_rect();
        ui.painter().hline(full.x_range(), line.center().y, Stroke::new(1.0_f32, crate::theme::surface2()));
        ui.add_space(14.0);
        match self.settings_tab {
            SettingsTab::General => self.settings_general(ui),
            SettingsTab::Picture => self.settings_picture(ui),
            SettingsTab::Advanced => self.settings_advanced(ui),
        }
    }

    fn settings_general(&mut self, ui: &mut egui::Ui) {
        // Light and dark follow the Mac's own Appearance setting, so there's no choice here.
        let ctx = ui.ctx().clone();
        form_row(ui, "Mouse:", |ui| {
            let mut rel = self.rel_mode;
            ui.radio_value(&mut rel, false, "Absolute — the pointer goes where you point");
            ui.radio_value(&mut rel, true, "Relative — works like a desk mouse");
            if rel != self.rel_mode {
                self.rel_mode = rel;
                if !rel {
                    self.unlock(&ctx);
                }
                self.send(proto::set_misc_msg("mouseRel", rel as i32));
            }
        });
        if self.rel_mode {
            form_row(ui, "Tracking speed:", |ui| {
                ui.add(egui::Slider::new(&mut self.sensitivity, 0.25..=3.0).show_value(false));
            });
            form_note(ui, "Click the picture to capture the mouse; press left Control-Option-Shift to release it.");
        } else {
            form_row(ui, "Pointer over video:", |ui| {
                egui::ComboBox::from_id_salt("cursor-style")
                    .selected_text(self.cursor_style.label())
                    .show_ui(ui, |ui| {
                        for c in CursorStyle::ALL {
                            ui.selectable_value(&mut self.cursor_style, c, c.label());
                        }
                    });
            });
        }
        form_row(ui, "", |ui| {
            checkbox(ui, &mut self.lefty, "Swap left and right buttons");
        });
        form_row(ui, "Mouse updates:", |ui| {
            egui::ComboBox::from_id_salt("hz").selected_text(format!("{} per second", self.mouse_hz)).show_ui(ui, |ui| {
                for hz in [60, 125, 250] {
                    ui.selectable_value(&mut self.mouse_hz, hz, format!("{hz} per second"));
                }
            });
        });
        form_separator(ui);
        form_row(ui, "Target keyboard:", |ui| {
            egui::ComboBox::from_id_salt("kb-layout")
                .selected_text(self.kb_layout.name())
                .show_ui(ui, |ui| {
                    for l in proto::KeyboardLayout::ALL {
                        ui.selectable_value(&mut self.kb_layout, l, l.name());
                    }
                });
        });
        form_note(ui, "Used by Type Text and Type Clipboard when sending punctuation to the server.");
        form_row(ui, "One-tap key:", |ui| {
            ui.horizontal(|ui| {
                egui::ComboBox::from_id_salt("bk").width(80.0).selected_text(REPEAT_KEYS[self.repeat_key].0).show_ui(ui, |ui| {
                    for (i, (n, _)) in REPEAT_KEYS.iter().enumerate() {
                        ui.selectable_value(&mut self.repeat_key, i, *n);
                    }
                });
                ui.label("every");
                egui::ComboBox::from_id_salt("be").width(80.0).selected_text(REPEAT_EVERY[self.repeat_every].0).show_ui(ui, |ui| {
                    for (i, (n, _)) in REPEAT_EVERY.iter().enumerate() {
                        ui.selectable_value(&mut self.repeat_every, i, *n);
                    }
                });
            });
        });
        form_note(ui, "The default for the One-Tap Key button (the pointing finger) in the toolbar, used while the server restarts.");
        form_separator(ui);
        form_row(ui, "Session:", |ui| {
            checkbox(ui, &mut self.pin_toolbar, "Keep toolbar visible over live picture");
            checkbox(ui, &mut self.recorder.rolling_enabled, "Keep a rolling 15-second boot capture buffer");
            let mut awake = self.keep_awake;
            if checkbox(ui, &mut awake, "Keep server awake (subtle mouse jiggler)").changed() {
                self.keep_awake = awake;
                self.last_jiggle = Instant::now();
            }
        });
        if self.openterface() {
            form_separator(ui);
            form_row(ui, "HDMI/DP audio:", |ui| {
                let mut audio_on = self.audio_enabled;
                if checkbox(ui, &mut audio_on, "Monitor server audio through this Mac").changed() {
                    self.set_audio_enabled(audio_on);
                }
                if self.audio_enabled {
                    let mut vol = self.audio_volume;
                    if ui.add(egui::Slider::new(&mut vol, 0.0..=1.0).text("Volume").show_value(false)).changed() {
                        self.set_audio_volume(vol);
                    }
                }
            });
        }
    }

    fn settings_picture(&mut self, ui: &mut egui::Ui) {
        if self.openterface() {
            form_note(ui, &format!("The {}'s picture is digital, so it needs no analog tuning.", self.adapter_name()));
            ui.add_space(6.0);
            form_row(ui, "Capture format:", |ui| {
                let mut pref = self.capture_pref;
                egui::ComboBox::from_id_salt("capture-pref")
                    .selected_text(pref.label())
                    .show_ui(ui, |ui| {
                        for p in crate::capture::CapturePref::ALL {
                            ui.selectable_value(&mut pref, p, p.label());
                        }
                    });
                if pref != self.capture_pref {
                    self.set_capture_pref(pref);
                }
            });
            form_note(ui, "Sharp prefers uncompressed YUV for crisp BIOS and console text; Smooth prefers high-FPS MJPEG.");
            form_separator(ui);
            form_row(ui, "Absolute mouse area:", |ui| {
                let mut mode = self.crop_mode;
                egui::ComboBox::from_id_salt("crop-mode")
                    .selected_text(mode.label())
                    .show_ui(ui, |ui| {
                        for m in proto::CropMode::ALL {
                            ui.selectable_value(&mut mode, m, m.label());
                        }
                    });
                if mode != self.crop_mode {
                    self.set_crop_mode(mode);
                }
            });
            form_note(ui, "When a 4:3 BIOS or console screen sits inside a 16:9 capture with black bars, Automatic maps mouse clicks inside the active picture.");
            return;
        }
        let on = self.connected();
        if !on {
            form_note(ui, "Connect the dongle to change these.");
            ui.add_space(6.0);
        }
        ui.add_enabled_ui(on, |ui| {
            form_row(ui, "Sharpness:", |ui| {
                ui.horizontal(|ui| {
                    let mut v = self.st.cooked[0];
                    if ui.add(egui::Slider::new(&mut v, 0..=31)).changed() {
                        self.st.cooked[0] = v;
                        self.send(proto::set_misc_msg("phase", v));
                    }
                    if ui.add(push_button("Auto-Adjust")).on_hover_text("Let the dongle find the sharpest setting").clicked() {
                        self.cmd(b'p');
                        self.message = "Adjusting the picture…".into();
                    }
                });
            });
            form_row(ui, "Position:", |ui| {
                ui.horizontal(|ui| {
                    for (dir, idx, name, d, help) in [
                        (Vec2::new(-1.0, 0.0), 1, "posX", -1, "Move left"),
                        (Vec2::new(1.0, 0.0), 1, "posX", 1, "Move right"),
                        (Vec2::new(0.0, -1.0), 2, "posY", -1, "Move up"),
                        (Vec2::new(0.0, 1.0), 2, "posY", 1, "Move down"),
                    ] {
                        let b = ui.add(egui::Button::new("").min_size(Vec2::new(28.0, 22.0)));
                        name_for_voiceover(&b, egui::WidgetType::Button, help);
                        let c = b.rect.center();
                        let n = Vec2::new(-dir.y, dir.x);
                        let col = if b.enabled() { text() } else { tertiary() };
                        ui.painter().add(egui::Shape::convex_polygon(vec![c + dir * 4.0, c - dir * 3.0 + n * 4.0, c - dir * 3.0 - n * 4.0], col, Stroke::NONE));
                        if b.on_hover_text(help).clicked() {
                            let v = (self.st.cooked[idx] + d).clamp(-128, 127);
                            self.st.cooked[idx] = v;
                            self.send(proto::set_misc_msg(name, v));
                            // Remembered for this screen mode and put back whenever the server
                            // switches to it again.
                            files::save_position(&self.mode_key(), self.st.cooked[1], self.st.cooked[2]);
                        }
                    }
                    ui.label(RichText::new(format!("{}, {}", self.st.cooked[1], self.st.cooked[2])).color(muted()));
                });
            });
            form_note(ui, "If an edge of the picture is cut off, move it here. It's remembered for each screen size.");
            form_separator(ui);
            for (i, name, label, max) in [(3, "noise", "Noise filter:", 10), (4, "flatness", "Flatness:", 15)] {
                form_row(ui, label, |ui| {
                    let mut v = self.st.cooked[i];
                    if ui.add(egui::Slider::new(&mut v, 0..=max)).changed() {
                        self.st.cooked[i] = v;
                        self.send(proto::set_misc_msg(name, v));
                    }
                });
            }
            form_separator(ui);
            form_row(ui, "", |ui| {
                ui.horizontal(|ui| {
                    if ui.add(push_button("Restore Defaults")).clicked() {
                        for n in ["phase", "posX", "posY", "noise", "flatness"] {
                            self.send(vec![b'z', proto::misc_index(n)]);
                        }
                    }
                    if ui.add(push_button("Save in Dongle")).on_hover_text("Keep these settings in the dongle itself").clicked() {
                        for n in ["phase", "posX", "posY", "noise", "flatness"] {
                            self.send(vec![b'u', proto::misc_index(n)]);
                        }
                        self.message = "Saved in the dongle.".into();
                    }
                    if ui.add(push_button("Reset Video")).clicked() {
                        self.cmd(b'r');
                    }
                });
            });
        });
    }

    fn settings_advanced(&mut self, ui: &mut egui::Ui) {
        if self.openterface() {
            self.settings_advanced_openterface(ui);
            return;
        }
        let on = self.connected();
        if !on {
            form_note(ui, "Connect the dongle to change the settings in the first two groups.");
            ui.add_space(6.0);
        }
        ui.add_enabled_ui(on, |ui| {
            form_row(ui, "Dongle mouse:", |ui| {
                for (i, name, label) in [(8, "forceRel", "Force relative mouse"), (6, "macosMouse", "Mac server mouse scaling"), (5, "mouseDis", "Turn the mouse off")] {
                    let mut v = self.st.cooked[i] != 0;
                    if checkbox(ui, &mut v, label).changed() {
                        self.st.cooked[i] = v as i32;
                        self.send(proto::set_misc_msg(name, v as i32));
                    }
                }
                if ui.add_enabled(self.rel_mode, push_button("Re-sync Pointer")).on_hover_text("Move the server's pointer to its top-left corner").clicked() {
                    for _ in 0..40 {
                        self.send(proto::mouse_msg(false, self.buttons, -100, -100, 0));
                    }
                    self.message = "Pointer moved to the top-left corner.".into();
                }
            });
            form_separator(ui);
            form_row(ui, "Largest screen size:", |ui| {
                let names = ["1280×1024 (default)", "1024×768", "1920×1200"];
                let mut w = self.st.ddc_which.min(2);
                egui::ComboBox::from_id_salt("ddc").selected_text(names[w as usize]).show_ui(ui, |ui| {
                    for (i, n) in names.iter().enumerate() {
                        ui.selectable_value(&mut w, i as u8, *n);
                    }
                });
                if w != self.st.ddc_which.min(2) {
                    self.st.ddc_which = w;
                    self.send(vec![b'd', w]);
                    self.cmd(b'v');
                }
            });
            form_row(ui, "", |ui| {
                ui.horizontal(|ui| {
                    if ui.add(push_button("Reconnect Keyboard and Mouse")).clicked() {
                        self.cmd(b'h');
                    }
                    if ui.add(push_button("Video Timing")).clicked() {
                        self.cmd(b'j');
                    }
                });
                if let Some(t) = &self.st.vmode_text {
                    ui.label(RichText::new(t).monospace().color(muted()));
                }
            });
        });
        form_separator(ui);
        let (fpga, fw) = files::file_state(self.data_dir.as_deref());
        form_row(ui, "Dongle files:", |ui| {
            let mut picked = None;
            if native::HAS_FOLDER_PICKER {
                // The standard Open panel, as Mac apps do, rather than typing a path.
                ui.horizontal(|ui| {
                    if ui.add(push_button("Choose…")).on_hover_text("Choose the folder that has usbip.fgz").clicked() {
                        picked = native::choose_folder("Choose the folder that has usbip.fgz.", self.data_dir.as_deref());
                    }
                    let shown = self.data_dir.as_ref().map(|d| d.display().to_string()).unwrap_or_else(|| "No folder chosen".into());
                    ui.add(egui::Label::new(RichText::new(shown).size(11.0).color(muted())).truncate());
                });
            } else {
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.folder_text).hint_text("Folder with usbip.fgz").desired_width(220.0));
                    if ui.add(push_button("Use")).clicked() {
                        picked = Some(PathBuf::from(self.folder_text.trim()));
                    }
                });
            }
            if let Some(p) = picked {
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
            ui.label(RichText::new(format!(
                "Picture engine {} · Firmware {}",
                if fpga { "found" } else { "missing" },
                if fw { "found" } else { "missing" }
            )).size(11.0).color(if fpga { muted() } else { warn() }));
        });
        form_separator(ui);
        self.adapter_selector(ui);
        self.usb_devices(ui);
        form_note(ui, "The dongle shows as 152a:8460 (an Openterface KVM-Go as 1a86:fe0c plus 345f:2132 or 345f:2109). If it isn't listed, try a powered hub or a port on the Mac itself.");
        self.adapter_details(ui, "Dongle:");
        self.updates_row(ui);
    }

    /// Settings → Advanced with an Openterface: it has no picture engine, firmware files or
    /// dongle settings, only the keyboard and mouse.
    fn settings_advanced_openterface(&mut self, ui: &mut egui::Ui) {
        form_row(ui, "Keyboard and mouse:", |ui| {
            ui.horizontal(|ui| {
                if ui.add(push_button("Let Go of All Keys")).on_hover_text("Release every key and button on the server").clicked() {
                    self.cmd(b'h');
                }
                if ui.add_enabled(self.rel_mode, push_button("Re-sync Pointer")).on_hover_text("Move the server's pointer to its top-left corner").clicked() {
                    for _ in 0..40 {
                        self.send(proto::mouse_msg(false, self.buttons, -100, -100, 0));
                    }
                    self.message = "Pointer moved to the top-left corner.".into();
                }
            });
        });
        if !self.st.km_okay {
            form_note(ui, "The keyboard and mouse aren't reaching the server yet. Check the KVM-Go's USB cable to the server.");
        }
        form_separator(ui);
        self.adapter_selector(ui);
        self.usb_devices(ui);
        form_note(ui, "The KVM-Go shows as two devices: its video (345f:2132, or 345f:2109 on some models) and its keyboard and mouse (1a86:fe0c).");
        self.adapter_details(ui, "KVM:");
        self.updates_row(ui);
    }

    fn adapter_selector(&mut self, ui: &mut egui::Ui) {
        if self.adapters.len() <= 1 && self.preferred_adapter.is_none() {
            return;
        }
        let current_label = match &self.preferred_adapter {
            None => "Automatic (first detected)".to_string(),
            Some(id) => self
                .adapters
                .iter()
                .find(|(aid, _)| aid == id)
                .map(|(_, l)| l.clone())
                .unwrap_or_else(|| id.clone()),
        };
        let mut next: Option<Option<String>> = None;
        form_row(ui, "Adapter:", |ui| {
            egui::ComboBox::from_id_salt("adapter-select")
                .selected_text(current_label)
                .show_ui(ui, |ui| {
                    if ui.selectable_label(self.preferred_adapter.is_none(), "Automatic (first detected)").clicked() {
                        next = Some(None);
                    }
                    for (id, label) in &self.adapters {
                        let sel = self.preferred_adapter.as_deref() == Some(id.as_str());
                        if ui.selectable_label(sel, label).clicked() {
                            next = Some(Some(id.clone()));
                        }
                    }
                });
        });
        if let Some(choice) = next {
            self.switch_adapter(choice);
        }
        form_separator(ui);
    }

    fn usb_devices(&mut self, ui: &mut egui::Ui) {
        form_row(ui, "USB devices:", |ui| {
            for d in &self.usb_seen {
                let t = RichText::new(&d.label).monospace();
                ui.label(if d.ours { t.color(good()) } else if d.same_maker { t.color(accent()) } else { t.color(muted()) });
            }
            if ui.add(push_button("Scan Again")).clicked() {
                let (found, seen) = usbdev::scan_all();
                self.usb_seen = seen;
                self.adapters = found.into_iter().map(|f| (f.id(), f.label())).collect();
            }
        });
    }

    fn adapter_details(&mut self, ui: &mut egui::Ui, label: &str) {
        if !self.st.versions.is_empty() {
            form_separator(ui);
            form_row(ui, label, |ui| {
                egui::Grid::new("versions").num_columns(2).spacing([12.0, 2.0]).show(ui, |ui| {
                    for (k, v) in &self.st.versions {
                        ui.label(RichText::new(k).size(11.0).color(muted()));
                        ui.label(RichText::new(v).size(11.0));
                        ui.end_row();
                    }
                });
            });
        }
    }

    fn updates_row(&mut self, ui: &mut egui::Ui) {
        form_separator(ui);
        let ctx = ui.ctx().clone();
        form_row(ui, "Updates:", |ui| {
            ui.horizontal(|ui| {
                let checking = self.update_rx.is_some();
                let label = if checking { "Checking…" } else { "Check for Updates…" };
                if ui.add_enabled(!checking, push_button(label)).clicked() {
                    self.start_update_check(&ctx);
                }
                ui.label(RichText::new(format!("Version {}", env!("CARGO_PKG_VERSION"))).size(11.0).color(muted()));
            });
            match self.update_status.clone() {
                Some(crate::update::UpdateResult::UpToDate(v)) => {
                    ui.label(RichText::new(format!("You're up to date (v{v}).")).size(11.0).color(good()));
                }
                Some(crate::update::UpdateResult::Available { latest, url }) => {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(format!("Update available: {latest}")).size(11.0).color(accent()));
                        if ui.add(push_button("Open Release Page")).clicked() {
                            native::open_url(&url);
                        }
                    });
                }
                Some(crate::update::UpdateResult::Error(e)) => {
                    ui.label(RichText::new(e).size(11.0).color(warn()));
                }
                None => {}
            }
        });
    }

    // ------------------------------------------------------------ alert
    /// The firmware question as a Mac alert: icon, bold message, details, and two buttons with
    /// the default one in blue.
    pub(super) fn firmware_dialog(&mut self, ctx: &egui::Context) {
        let Some(fw) = self.firmware_prompt.clone() else { return };
        let details = format!(
            "The dongle has firmware {:08x}; this Mac has {:08x}. Keep it plugged in while it updates (about 20 seconds).",
            self.st.main_stamp.unwrap_or(0),
            proto::firmware_stamp(&fw).unwrap_or(0)
        );
        if native::HAS_ALERTS {
            // A standard Mac alert, with the app's icon and Update as the default button.
            self.firmware_prompt = None;
            if native::alert("Update the dongle's firmware?", &details, &["Update", "Not Now"]) == Some(0) {
                self.install_firmware(&fw);
            }
            return;
        }
        egui::Area::new(egui::Id::new("dim")).fixed_pos(Pos2::ZERO).order(egui::Order::Middle).show(ctx, |ui| {
            ui.painter().rect_filled(ctx.screen_rect(), Rounding::ZERO, Color32::from_black_alpha(80));
        });
        egui::Window::new("firmware")
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .fixed_size([260.0, 0.0])
            .anchor(egui::Align2::CENTER_CENTER, [0.0, -40.0])
            .frame(egui::Frame::window(&ctx.style()).inner_margin(egui::Margin::same(16.0)).rounding(Rounding::same(12.0)))
            .show(ctx, |ui| {
                ui.vertical_centered(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(56.0), Sense::hover());
                    ui.painter().rect_filled(r.shrink(2.0), Rounding::same(12.0), Color32::from_rgb(255, 138, 0));
                    draw_icon(ui.painter(), r.shrink(12.0), Icon::Display, Color32::WHITE, 26.0);
                    ui.add_space(6.0);
                    ui.label(RichText::new("Update the dongle's firmware?").font(bold(13.0)));
                    ui.add_space(2.0);
                    ui.label(RichText::new(&details).size(11.0));
                    ui.add_space(12.0);
                    ui.columns(2, |cols| {
                        if cols[0].add_sized([118.0, 24.0], push_button("Not Now")).clicked() {
                            self.firmware_prompt = None;
                        }
                        if cols[1].add_sized([118.0, 24.0], default_button("Update")).clicked() {
                            self.install_firmware(&fw);
                            self.firmware_prompt = None;
                        }
                    });
                });
            });
    }

    fn install_firmware(&mut self, fw: &[u8]) {
        for m in proto::firmware_messages(fw) {
            self.send(m);
        }
        self.installing_until = Some(Instant::now() + Duration::from_secs(16));
    }

    // ------------------------------------------------------------ empty state
    /// What the window shows with no picture: a large symbol, a title and a short explanation,
    /// plus a Connect button when there's something to do.
    pub(super) fn idle_view(&mut self, ctx: &egui::Context, p: &egui::Painter, r: Rect) {
        p.rect_filled(r, Rounding::ZERO, bg());
        let c = r.center() - Vec2::new(0.0, 44.0);
        draw_icon(p, Rect::from_center_size(c - Vec2::new(0.0, 40.0), Vec2::new(84.0, 64.0)), Icon::Display, tertiary(), 56.0);
        let connected = self.connected();
        let (title, sub) = if connected {
            ("Starting the Picture…", "Waiting for the server's screen.")
        } else if self.auto_connect {
            ("Looking for the Crash Cart Dongle", "Plug the dongle (or an Openterface KVM-Go) into the server, then into this Mac.")
        } else {
            ("Not Connected", "Plug the dongle into the server and this Mac, then click Connect.")
        };
        p.text(c + Vec2::new(0.0, 16.0), egui::Align2::CENTER_CENTER, title, bold(17.0), text());
        p.text(c + Vec2::new(0.0, 40.0), egui::Align2::CENTER_CENTER, sub, egui::FontId::proportional(13.0), muted());
        let hint = self.idle_hint();
        let cam_denied = self.overlay.as_deref().is_some_and(|m| m.contains("Camera"));
        egui::Area::new(egui::Id::new("idle-action"))
            .fixed_pos(c + Vec2::new(-220.0, 60.0))
            .order(egui::Order::Middle)
            .show(ctx, |ui| {
                ui.set_width(440.0);
                ui.vertical_centered(|ui| {
                    if let Some(h) = &hint {
                        ui.add(egui::Label::new(RichText::new(h).size(11.5).color(warn())).wrap());
                        ui.add_space(6.0);
                    }
                    if connected || self.auto_connect {
                        ui.add(egui::Spinner::new().size(16.0).color(muted()));
                        ui.add_space(8.0);
                    }
                    ui.horizontal(|ui| {
                        let w = if connected { 110.0 } else { 220.0 };
                        ui.add_space(((ui.available_width() - w) / 2.0).max(0.0));
                        if !connected {
                            if self.auto_connect {
                                if ui.add(push_button("Scan Again")).clicked() {
                                    self.try_connect(true);
                                }
                            } else if ui.add(default_button("Connect")).clicked() {
                                self.run_action(ctx, Action::Connect);
                            }
                        }
                        if ui.add(push_button("Settings…")).clicked() {
                            self.run_action(ctx, Action::Settings);
                        }
                        if cam_denied && ui.add(push_button("Open Camera Privacy…")).clicked() {
                            native::open_url("x-apple.systempreferences:com.apple.preference.security?Privacy_Camera");
                        }
                    });
                });
            });
    }
}

/// Black letterbox for the live picture.
pub(super) fn letterbox() -> Color32 {
    video_bg()
}
