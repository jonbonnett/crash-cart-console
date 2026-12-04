//! Colours, fonts and control styling that follow Apple's macOS guidelines: the system font
//! (SF Pro, loaded from macOS itself), system colours for light and dark appearance, the
//! system blue accent, 13 pt body text, and dark "HUD" panels for controls that float over the
//! server's picture (like QuickTime Player). Light or dark follows the system unless the person
//! picks one in Settings (remembered by `files`).

use crate::files;
use eframe::egui::{self, Color32, FontData, FontDefinitions, FontFamily, Rounding, Stroke, Vec2};
use std::sync::atomic::{AtomicBool, Ordering};

static DARK: AtomicBool = AtomicBool::new(true);
pub fn is_dark() -> bool {
    DARK.load(Ordering::Relaxed)
}

const fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

struct Pal {
    window: Color32,     // windowBackgroundColor
    content: Color32,    // controlBackgroundColor (content areas, text fields)
    control: Color32,    // push-button face
    control_hi: Color32, // hovered / pressed button
    separator: Color32,  // separatorColor
    label: Color32,      // labelColor
    secondary: Color32,  // secondaryLabelColor
    tertiary: Color32,   // tertiaryLabelColor
    accent: Color32,     // systemBlue (controlAccentColor default)
    green: Color32,      // systemGreen
    orange: Color32,     // systemOrange
}

fn pal(dark: bool) -> Pal {
    if dark {
        Pal {
            window: rgb(30, 30, 30),
            content: rgb(40, 40, 40),
            control: rgb(85, 85, 87),
            control_hi: rgb(105, 105, 108),
            separator: rgb(56, 56, 58),
            label: rgb(223, 223, 223),
            secondary: rgb(152, 152, 157),
            tertiary: rgb(99, 99, 102),
            accent: rgb(10, 132, 255),
            green: rgb(48, 209, 88),
            orange: rgb(255, 159, 10),
        }
    } else {
        Pal {
            window: rgb(236, 236, 236),
            content: rgb(255, 255, 255),
            control: rgb(255, 255, 255),
            control_hi: rgb(242, 242, 242),
            separator: rgb(214, 214, 214),
            label: rgb(38, 38, 38),
            secondary: rgb(128, 128, 133),
            tertiary: rgb(176, 176, 181),
            accent: rgb(0, 122, 255),
            green: rgb(40, 167, 69),
            orange: rgb(230, 138, 0),
        }
    }
}

/// Window background.
pub fn bg() -> Color32 { pal(is_dark()).window }
/// Content area / text field background.
#[allow(dead_code)]
pub fn surface() -> Color32 { pal(is_dark()).content }
/// Separators and hairlines.
#[allow(dead_code)]
pub fn surface2() -> Color32 { pal(is_dark()).separator }
pub fn text() -> Color32 { pal(is_dark()).label }
pub fn muted() -> Color32 { pal(is_dark()).secondary }
pub fn tertiary() -> Color32 { pal(is_dark()).tertiary }
pub fn good() -> Color32 { pal(is_dark()).green }
pub fn warn() -> Color32 { pal(is_dark()).orange }
/// The system accent (blue): selections, default buttons, toggled items.
pub fn accent() -> Color32 { pal(is_dark()).accent }
pub fn alpha(c: Color32, a: u8) -> Color32 { Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a) }

/// The letterbox around the server's picture: black, as in QuickTime and Screen Sharing.
pub fn video_bg() -> Color32 { Color32::BLACK }

// Dark heads-up-display material for controls floating over the picture. It's dark in both
// appearances, as macOS HUD panels are.
pub fn hud_fill() -> Color32 { Color32::from_rgba_unmultiplied(28, 28, 30, 222) }
pub fn hud_stroke() -> Color32 { Color32::from_rgba_unmultiplied(255, 255, 255, 28) }
pub fn hud_text() -> Color32 { Color32::from_rgb(235, 235, 240) }
pub fn hud_muted() -> Color32 { Color32::from_rgb(160, 160, 166) }
pub fn hud_key() -> Color32 { Color32::from_rgba_unmultiplied(255, 255, 255, 30) }
pub fn hud_key_hi() -> Color32 { Color32::from_rgba_unmultiplied(255, 255, 255, 55) }
pub fn hud_modkey() -> Color32 { Color32::from_rgba_unmultiplied(255, 255, 255, 16) }
pub fn hud_shadow() -> egui::epaint::Shadow {
    egui::epaint::Shadow { offset: Vec2::new(0.0, 8.0), blur: 28.0, spread: 0.0, color: Color32::from_black_alpha(90) }
}

/// A frame in the HUD material.
pub fn hud_frame() -> egui::Frame {
    egui::Frame::none()
        .fill(hud_fill())
        .stroke(Stroke::new(1.0_f32, hud_stroke()))
        .rounding(Rounding::same(12.0))
        .shadow(hud_shadow())
}

/// Make a Ui use the HUD look (light text and controls on the dark panel).
pub fn hud_style(ui: &mut egui::Ui) {
    let v = ui.visuals_mut();
    *v = egui::Visuals::dark();
    v.override_text_color = Some(hud_text());
    v.selection.bg_fill = rgb(10, 132, 255);
    v.selection.stroke = Stroke::new(1.0_f32, Color32::WHITE);
    for (w, fill) in [
        (&mut v.widgets.inactive, Color32::TRANSPARENT),
        (&mut v.widgets.hovered, hud_key()),
        (&mut v.widgets.active, hud_key_hi()),
        (&mut v.widgets.open, hud_key()),
    ] {
        w.rounding = Rounding::same(6.0);
        w.bg_fill = fill;
        w.weak_bg_fill = fill;
        w.bg_stroke = Stroke::NONE;
        w.fg_stroke.color = hud_text();
    }
    v.widgets.noninteractive.fg_stroke.color = hud_text();
    v.window_fill = rgb(40, 40, 42);
    v.window_stroke = Stroke::new(1.0_f32, hud_stroke());
    v.menu_rounding = Rounding::same(8.0);
}

fn visuals(dark: bool) -> egui::Visuals {
    let p = pal(dark);
    let mut v = if dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    v.panel_fill = p.window;
    v.window_fill = p.window;
    v.extreme_bg_color = p.content; // text fields
    v.faint_bg_color = p.content;
    v.code_bg_color = p.content;
    v.window_rounding = Rounding::same(10.0);
    v.menu_rounding = Rounding::same(6.0);
    v.window_stroke = Stroke::new(1.0_f32, p.separator);
    v.window_shadow = egui::epaint::Shadow { offset: Vec2::new(0.0, 10.0), blur: 30.0, spread: 0.0, color: Color32::from_black_alpha(if dark { 120 } else { 50 }) };
    v.popup_shadow = egui::epaint::Shadow { offset: Vec2::new(0.0, 4.0), blur: 14.0, spread: 0.0, color: Color32::from_black_alpha(if dark { 110 } else { 40 }) };
    v.selection.bg_fill = p.accent;
    v.selection.stroke = Stroke::new(1.0_f32, Color32::WHITE);
    v.hyperlink_color = p.accent;
    v.slider_trailing_fill = true;
    v.handle_shape = egui::style::HandleShape::Circle;
    v.striped = false;
    // Push buttons: a light face with a hairline border (light), a grey face (dark).
    let border = if dark { Color32::from_white_alpha(18) } else { Color32::from_black_alpha(30) };
    let set = |w: &mut egui::style::WidgetVisuals, fill: Color32| {
        w.rounding = Rounding::same(6.0);
        w.bg_fill = fill;
        w.weak_bg_fill = fill;
        w.bg_stroke = Stroke::new(0.5_f32, border);
        w.expansion = 0.0;
    };
    set(&mut v.widgets.inactive, p.control);
    set(&mut v.widgets.hovered, p.control_hi);
    set(&mut v.widgets.active, if dark { rgb(120, 120, 124) } else { rgb(225, 225, 225) });
    set(&mut v.widgets.open, p.control_hi);
    for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.fg_stroke.color = p.label;
    }
    v.widgets.noninteractive.fg_stroke.color = p.label;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, p.separator);
    v.widgets.noninteractive.bg_fill = p.window;
    v
}

/// Use the Mac's own system font (SF Pro) when it's there; egui's built-in fonts otherwise.
fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let candidates = [
        "/System/Library/Fonts/SFNS.ttf",
        "/System/Library/Fonts/SFNSText.ttf",
        "/System/Library/Fonts/Helvetica.ttc",
    ];
    if let Some(bytes) = candidates.iter().find_map(|p| std::fs::read(p).ok()) {
        fonts.font_data.insert("system".into(), std::sync::Arc::new(FontData::from_owned(bytes)));
        fonts.families.entry(FontFamily::Proportional).or_default().insert(0, "system".into());
    }
    let mono = ["/System/Library/Fonts/SFNSMono.ttf", "/System/Library/Fonts/Menlo.ttc"];
    if let Some(bytes) = mono.iter().find_map(|p| std::fs::read(p).ok()) {
        fonts.font_data.insert("system-mono".into(), std::sync::Arc::new(FontData::from_owned(bytes)));
        fonts.families.entry(FontFamily::Monospace).or_default().insert(0, "system-mono".into());
    }
    ctx.set_fonts(fonts);
}

/// Light and dark looks; which one shows follows the system or the saved choice.
pub fn apply_theme(ctx: &egui::Context) {
    install_fonts(ctx);
    ctx.set_visuals_of(egui::Theme::Dark, visuals(true));
    ctx.set_visuals_of(egui::Theme::Light, visuals(false));
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        ctx.style_mut_of(theme, |s| {
            s.spacing.button_padding = Vec2::new(12.0, 3.0);
            s.spacing.item_spacing = Vec2::new(8.0, 8.0);
            s.spacing.interact_size.y = 22.0; // regular macOS control height
            s.spacing.menu_margin = egui::Margin::same(5.0);
            s.spacing.slider_width = 200.0;
            s.spacing.combo_width = 180.0;
            s.spacing.icon_width = 14.0;
            s.spacing.icon_width_inner = 8.0;
            use egui::{FontId, TextStyle};
            s.text_styles.insert(TextStyle::Body, FontId::proportional(13.0));
            s.text_styles.insert(TextStyle::Button, FontId::proportional(13.0));
            s.text_styles.insert(TextStyle::Small, FontId::proportional(11.0));
            s.text_styles.insert(TextStyle::Heading, FontId::proportional(15.0));
            s.text_styles.insert(TextStyle::Monospace, FontId::monospace(11.0));
        });
    }
    ctx.set_theme(files::saved_theme());
}

/// Called once a frame so the colour helpers match the look on screen.
pub fn follow(ctx: &egui::Context) {
    DARK.store(ctx.style().visuals.dark_mode, Ordering::Relaxed);
}

/// The default ("prominent") push button: accent fill, white label.
pub fn default_button(label: &str) -> egui::Button<'static> {
    egui::Button::new(egui::RichText::new(label.to_string()).color(Color32::WHITE))
        .fill(accent())
        .stroke(Stroke::NONE)
        .rounding(Rounding::same(6.0))
        .min_size(Vec2::new(72.0, 22.0))
}

/// A regular push button with the usual minimum width.
pub fn push_button(label: &str) -> egui::Button<'static> {
    egui::Button::new(label.to_string()).min_size(Vec2::new(72.0, 22.0))
}
