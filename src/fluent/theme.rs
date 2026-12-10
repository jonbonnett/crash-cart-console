//! Windows look, following Microsoft's Fluent 2 design system (fluent2.microsoft.design) as
//! Windows 11 applies it:
//!
//! - **Colour**: the Windows 11 neutral fills, strokes and text colours for light and dark
//!   themes, and the accent colour the person chose in Settings (Dark 1 shade in the light
//!   theme, Light 2 in the dark theme, as WinUI does). Interaction makes controls lighter on
//!   Windows. Green, amber and red only carry status.
//! - **Type**: Segoe UI Variable (Segoe UI on Windows 10), on the Windows type ramp: Caption
//!   12/16, Body 14/20, Body Strong 14/20 semibold, Subtitle 20/28 and Title 28/36 semibold.
//! - **Spacing**: a 4 px grid; 32 px tall controls.
//! - **Shapes**: 4 px corners on in-page controls, 8 px on windows, flyouts and dialogs.
//! - **Elevation**: soft shadows that grow with height (flyouts 16, dialogs 64).
//! - **Icons**: Fluent System Icons (MIT), regular for actions and filled for selected states.
//!
//! The same functions as the Mac theme (`theme.rs`) are here, so the shared code can draw
//! notices and the picture's frame without knowing which look is in use.

use crate::native;
use eframe::egui::{self, Color32, FontData, FontDefinitions, FontFamily, FontId, Rounding, Stroke, Vec2};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

static DARK: AtomicBool = AtomicBool::new(true);
pub fn is_dark() -> bool {
    DARK.load(Ordering::Relaxed)
}

/// Settings → Accessibility → Visual effects: animation effects off / transparency effects off.
static REDUCE_MOTION: AtomicBool = AtomicBool::new(false);
static REDUCE_TRANSPARENCY: AtomicBool = AtomicBool::new(false);
/// True when Windows' animation effects are off: things appear without sliding.
pub fn reduce_motion() -> bool {
    REDUCE_MOTION.load(Ordering::Relaxed)
}
fn reduce_transparency() -> bool {
    REDUCE_TRANSPARENCY.load(Ordering::Relaxed)
}

/// Windows' accent shades (lightest first), read from the registry every couple of seconds.
static ACCENT: Mutex<Option<[[u8; 3]; 7]>> = Mutex::new(None);
static ACCENT_CHECKED: Mutex<Option<Instant>> = Mutex::new(None);

/// Read the accent colour again (cheap, but not every frame). True if it changed.
fn refresh_accent() -> bool {
    let mut last = ACCENT_CHECKED.lock().unwrap();
    if last.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) {
        return false;
    }
    *last = Some(Instant::now());
    let (motion, transparency) = native::display_accommodations();
    REDUCE_MOTION.store(motion, Ordering::Relaxed);
    REDUCE_TRANSPARENCY.store(transparency, Ordering::Relaxed);
    let new = native::accent_palette();
    let mut cur = ACCENT.lock().unwrap();
    let changed = *cur != new;
    *cur = new;
    changed
}

const fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}
/// White at `a` opacity, blended in sRGB as Fluent's colour tokens are (egui's
/// `from_white_alpha` works in linear light, which comes out much brighter).
fn white(a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(255, 255, 255, a)
}
fn black(a: u8) -> Color32 {
    Color32::from_black_alpha(a)
}

/// The Windows 11 colour tokens this app uses (WinUI names in the comments).
struct Tok {
    base: Color32,           // SolidBackgroundFillColorBase (window background)
    layer: Color32,          // LayerFillColorDefault (the content area of a page)
    card: Color32,           // CardBackgroundFillColorDefault
    card_stroke: Color32,    // CardStrokeColorDefault
    control: Color32,        // ControlFillColorDefault
    control_hover: Color32,  // ControlFillColorSecondary
    control_press: Color32,  // ControlFillColorTertiary
    stroke: Color32,         // ControlStrokeColorDefault
    strong_stroke: Color32,  // ControlStrongStrokeColorDefault (checkbox and radio outlines)
    input: Color32,          // ControlFillColorInputActive (a focused text box)
    subtle_hover: Color32,   // SubtleFillColorSecondary
    subtle_press: Color32,   // SubtleFillColorTertiary
    divider: Color32,        // DividerStrokeColorDefault
    flyout: Color32,         // AcrylicInAppFillColorDefault (solid fallback)
    flyout_stroke: Color32,  // SurfaceStrokeColorFlyout
    text: Color32,           // TextFillColorPrimary
    text2: Color32,          // TextFillColorSecondary
    text3: Color32,          // TextFillColorTertiary
    text_off: Color32,       // TextFillColorDisabled
    accent_default: Color32, // AccentFillColorDefault with Windows' default blue
    accent_text: Color32,    // AccentTextFillColorPrimary with Windows' default blue
    on_accent: Color32,      // TextOnAccentFillColorPrimary
    success: Color32,        // SystemFillColorSuccess
    caution: Color32,        // SystemFillColorCaution
    smoke: Color32,          // SmokeFillColorDefault (behind a dialog)
}

fn tok(dark: bool) -> Tok {
    if dark {
        Tok {
            base: rgb(32, 32, 32),
            layer: rgb(39, 39, 39),
            card: rgb(43, 43, 43),
            card_stroke: black(26),
            control: rgb(45, 45, 45),
            control_hover: rgb(50, 50, 50),
            control_press: rgb(39, 39, 39),
            stroke: white(18),
            strong_stroke: white(139),
            input: rgb(31, 31, 31),
            subtle_hover: white(15),
            subtle_press: white(10),
            divider: white(21),
            flyout: rgb(44, 44, 44),
            flyout_stroke: black(51),
            text: rgb(255, 255, 255),
            text2: rgb(206, 206, 206),
            text3: rgb(159, 159, 159),
            text_off: rgb(113, 113, 113),
            accent_default: rgb(0x60, 0xCD, 0xFF),
            accent_text: rgb(0x99, 0xEB, 0xFF),
            on_accent: rgb(0, 0, 0),
            success: rgb(0x6C, 0xCB, 0x5F),
            caution: rgb(0xFC, 0xE1, 0x00),
            smoke: black(77),
        }
    } else {
        Tok {
            base: rgb(243, 243, 243),
            layer: rgb(249, 249, 249),
            card: rgb(251, 251, 251),
            card_stroke: black(15),
            control: rgb(251, 251, 251),
            control_hover: rgb(246, 246, 246),
            control_press: rgb(245, 245, 245),
            stroke: black(15),
            strong_stroke: black(114),
            input: rgb(255, 255, 255),
            subtle_hover: black(9),
            subtle_press: black(6),
            divider: black(15),
            flyout: rgb(249, 249, 249),
            flyout_stroke: black(15),
            text: rgb(27, 27, 27),
            text2: rgb(96, 96, 96),
            text3: rgb(133, 133, 133),
            text_off: rgb(160, 160, 160),
            accent_default: rgb(0x00, 0x5F, 0xB8),
            accent_text: rgb(0x00, 0x3E, 0x92),
            on_accent: rgb(255, 255, 255),
            success: rgb(0x0F, 0x7B, 0x0F),
            caution: rgb(0x9D, 0x5D, 0x00),
            smoke: black(77),
        }
    }
}

fn t() -> Tok {
    tok(is_dark())
}

/// One of Windows' accent shades: 0 = Light 3 … 3 = the accent … 6 = Dark 3.
fn accent_shade(i: usize) -> Option<Color32> {
    ACCENT.lock().unwrap().map(|p| rgb(p[i][0], p[i][1], p[i][2]))
}

// ---------------------------------------------------------------- colours (shared names)

/// Window background (the Mica fallback colour).
pub fn bg() -> Color32 { t().base }
/// The content area of a page.
pub fn surface() -> Color32 { t().layer }
/// Dividers.
pub fn surface2() -> Color32 { t().divider }
pub fn text() -> Color32 { t().text }
pub fn muted() -> Color32 { t().text2 }
pub fn tertiary() -> Color32 { t().text3 }
pub fn good() -> Color32 { t().success }
pub fn warn() -> Color32 { t().caution }
/// Accent fill for selected and primary controls: the person's accent colour, in the shade
/// Fluent uses for this theme.
pub fn accent() -> Color32 {
    accent_shade(if is_dark() { 1 } else { 4 }).unwrap_or(t().accent_default)
}
pub fn alpha(c: Color32, a: u8) -> Color32 { Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a) }
/// The letterbox around the server's picture.
pub fn video_bg() -> Color32 { Color32::BLACK }

// Notices drawn over the server's picture use a dark surface in both themes, so they stay
// readable over any picture (like the Windows volume and media flyouts over video).
/// Solid when Windows' transparency effects are off.
pub fn hud_fill() -> Color32 { Color32::from_rgba_unmultiplied(32, 32, 32, if reduce_transparency() { 255 } else { 235 }) }
pub fn hud_stroke() -> Color32 { white(24) }
pub fn hud_text() -> Color32 { Color32::WHITE }
pub fn hud_muted() -> Color32 { rgb(206, 206, 206) }

// ---------------------------------------------------------------- Fluent-only tokens

pub fn card() -> Color32 { t().card }
pub fn card_stroke() -> Color32 { t().card_stroke }
pub fn control() -> Color32 { t().control }
pub fn control_stroke() -> Color32 { t().stroke }
pub fn strong_stroke() -> Color32 { t().strong_stroke }
pub fn subtle_hover() -> Color32 { t().subtle_hover }
pub fn subtle_press() -> Color32 { t().subtle_press }
pub fn flyout() -> Color32 { t().flyout }
pub fn flyout_stroke() -> Color32 { t().flyout_stroke }
pub fn text_off() -> Color32 { t().text_off }
pub fn on_accent() -> Color32 { t().on_accent }
pub fn smoke() -> Color32 { t().smoke }
/// Accent colour for text and links.
pub fn accent_text() -> Color32 {
    accent_shade(if is_dark() { 0 } else { 5 }).unwrap_or(t().accent_text)
}
/// Accent fill while hovered and pressed (WinUI: 90% and 80% opacity).
pub fn accent_hover() -> Color32 { accent().gamma_multiply(0.9) }
pub fn accent_press() -> Color32 { accent().gamma_multiply(0.8) }

// ---------------------------------------------------------------- shapes and elevation

/// Corner radius of in-page controls (buttons, boxes, check boxes, cards).
pub const CONTROL_RADIUS: f32 = 4.0;
/// Corner radius of windows, flyouts, menus and dialogs.
pub const OVERLAY_RADIUS: f32 = 8.0;

/// Fluent shadow at elevation `n` (blur n, offset n/2), stronger in the dark theme.
pub fn shadow(n: f32) -> egui::epaint::Shadow {
    let a = if is_dark() { 0.28 } else { 0.14 } * if n >= 28.0 { 1.6 } else { 1.0 };
    egui::epaint::Shadow { offset: Vec2::new(0.0, n / 2.0), blur: n, spread: 0.0, color: black((a * 255.0) as u8) }
}

/// A flyout or menu: flyout material, 8 px corners, a hairline edge and elevation 16.
pub fn flyout_frame() -> egui::Frame {
    egui::Frame::none()
        .fill(flyout())
        .stroke(Stroke::new(1.0_f32, flyout_stroke()))
        .rounding(Rounding::same(OVERLAY_RADIUS))
        .shadow(shadow(16.0))
}

// ---------------------------------------------------------------- type

/// Caption: 12/16 regular.
pub fn caption() -> FontId { FontId::proportional(12.0) }
/// Body: 14/20 regular.
pub fn body() -> FontId { FontId::proportional(14.0) }
/// Body Strong: 14/20 semibold.
pub fn body_strong() -> FontId { FontId::new(14.0, semibold()) }
/// Subtitle: 20/28 semibold.
pub fn subtitle() -> FontId { FontId::new(20.0, semibold()) }
/// Title: 28/36 semibold.
pub fn title() -> FontId { FontId::new(28.0, semibold()) }
pub fn semibold() -> FontFamily { FontFamily::Name("semibold".into()) }
/// Fluent System Icons, regular (actions) or filled (selected states).
pub fn icons(filled: bool) -> FontFamily { FontFamily::Name(if filled { "icons-filled" } else { "icons" }.into()) }

/// Windows' own fonts: Segoe UI Variable (Windows 11) or Segoe UI (Windows 10), its semibold,
/// and Cascadia Mono or Consolas. egui's built-in fonts stay as fallbacks for other scripts.
fn install_fonts(ctx: &egui::Context) {
    let dir = std::env::var_os("WINDIR").map(std::path::PathBuf::from).unwrap_or_else(|| "C:\\Windows".into()).join("Fonts");
    let load = |names: &[&str]| names.iter().find_map(|n| std::fs::read(dir.join(n)).ok());
    let mut fonts = FontDefinitions::default();
    let fallbacks = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let add = |fonts: &mut FontDefinitions, key: &str, bytes: Vec<u8>, family: FontFamily, first: bool| {
        fonts.font_data.insert(key.into(), std::sync::Arc::new(FontData::from_owned(bytes)));
        let list = fonts.families.entry(family).or_default();
        if first { list.insert(0, key.into()) } else { list.push(key.into()) }
    };
    if let Some(b) = load(&["SegUIVar.ttf", "segoeui.ttf"]) {
        add(&mut fonts, "segoe", b, FontFamily::Proportional, true);
    }
    // Semibold: its own family, falling back to the regular face and egui's fonts.
    let mut semi = Vec::new();
    if let Some(b) = load(&["seguisb.ttf"]) {
        fonts.font_data.insert("segoe-semibold".into(), std::sync::Arc::new(FontData::from_owned(b)));
        semi.push("segoe-semibold".to_string());
    }
    semi.extend(fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default());
    fonts.families.insert(semibold(), semi);
    if let Some(b) = load(&["CascadiaMono.ttf", "consola.ttf"]) {
        add(&mut fonts, "mono", b, FontFamily::Monospace, true);
    }
    // Fluent System Icons (MIT licence, see ICONS-LICENSE.txt), just the glyphs used here.
    for (key, bytes, filled) in [
        ("fluent-icons", &include_bytes!("icons-regular.ttf")[..], false),
        ("fluent-icons-filled", &include_bytes!("icons-filled.ttf")[..], true),
    ] {
        fonts.font_data.insert(key.into(), std::sync::Arc::new(FontData::from_static(bytes)));
        let mut list = vec![key.to_string()];
        list.extend(fallbacks.iter().cloned());
        fonts.families.insert(icons(filled), list);
    }
    ctx.set_fonts(fonts);
}

// ---------------------------------------------------------------- egui styling

fn visuals(dark: bool) -> egui::Visuals {
    let k = tok(dark);
    let mut v = if dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    v.panel_fill = k.base;
    v.window_fill = k.flyout;
    v.window_stroke = Stroke::new(1.0_f32, k.flyout_stroke);
    v.window_rounding = Rounding::same(OVERLAY_RADIUS);
    v.menu_rounding = Rounding::same(OVERLAY_RADIUS);
    v.extreme_bg_color = k.input; // text boxes
    v.faint_bg_color = k.card;
    v.code_bg_color = k.card;
    let shadow_a = |a: f32| black(((if dark { 0.28 } else { 0.14 }) * a * 255.0) as u8);
    v.window_shadow = egui::epaint::Shadow { offset: Vec2::new(0.0, 32.0), blur: 64.0, spread: 0.0, color: shadow_a(1.6) };
    v.popup_shadow = egui::epaint::Shadow { offset: Vec2::new(0.0, 8.0), blur: 16.0, spread: 0.0, color: shadow_a(1.0) };
    let accent = accent_shade(if dark { 1 } else { 4 }).unwrap_or(k.accent_default);
    v.selection.bg_fill = accent;
    v.selection.stroke = Stroke::new(1.0_f32, k.on_accent);
    v.hyperlink_color = accent_shade(if dark { 0 } else { 5 }).unwrap_or(k.accent_text);
    v.slider_trailing_fill = true;
    v.handle_shape = egui::style::HandleShape::Circle;
    v.striped = false;
    v.text_cursor.stroke = Stroke::new(1.0_f32, k.text);
    let set = |w: &mut egui::style::WidgetVisuals, fill: Color32| {
        w.rounding = Rounding::same(CONTROL_RADIUS);
        w.bg_fill = fill;
        w.weak_bg_fill = fill;
        w.bg_stroke = Stroke::new(1.0_f32, k.stroke);
        w.expansion = 0.0;
        w.fg_stroke.color = k.text;
    };
    set(&mut v.widgets.inactive, k.control);
    set(&mut v.widgets.hovered, k.control_hover);
    set(&mut v.widgets.active, k.control_press);
    set(&mut v.widgets.open, k.control_press);
    v.widgets.active.fg_stroke.color = k.text2;
    v.widgets.noninteractive.fg_stroke.color = k.text;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, k.divider);
    v.widgets.noninteractive.bg_fill = k.base;
    v.widgets.noninteractive.rounding = Rounding::same(CONTROL_RADIUS);
    v
}

fn set_visuals(ctx: &egui::Context) {
    ctx.set_visuals_of(egui::Theme::Dark, visuals(true));
    ctx.set_visuals_of(egui::Theme::Light, visuals(false));
}

/// Light and dark themes; which one shows follows Windows (Settings → Personalization → Colors).
pub fn apply_theme(ctx: &egui::Context) {
    install_fonts(ctx);
    refresh_accent();
    set_visuals(ctx);
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        ctx.style_mut_of(theme, |s| {
            // 4 px grid; 32 px controls; 8 px between related items.
            s.spacing.button_padding = Vec2::new(12.0, 6.0);
            s.spacing.item_spacing = Vec2::new(8.0, 8.0);
            s.spacing.interact_size = Vec2::new(40.0, 32.0);
            s.spacing.menu_margin = egui::Margin::same(4.0);
            s.spacing.window_margin = egui::Margin::same(16.0);
            s.spacing.slider_width = 220.0;
            s.spacing.slider_rail_height = 4.0;
            s.spacing.combo_width = 200.0;
            s.spacing.combo_height = 320.0;
            s.spacing.icon_width = 20.0;
            s.spacing.icon_width_inner = 12.0;
            s.spacing.icon_spacing = 8.0;
            s.spacing.text_edit_width = 280.0;
            use egui::TextStyle;
            s.text_styles.insert(TextStyle::Body, body());
            s.text_styles.insert(TextStyle::Button, body());
            s.text_styles.insert(TextStyle::Small, caption());
            s.text_styles.insert(TextStyle::Heading, subtitle());
            s.text_styles.insert(TextStyle::Monospace, FontId::monospace(13.0));
        });
    }
    ctx.set_theme(egui::ThemePreference::System);
}

/// Called once a frame so the colour helpers match the theme on screen, and so a new accent
/// colour chosen in Windows Settings shows up within a couple of seconds.
pub fn follow(ctx: &egui::Context) {
    DARK.store(ctx.style().visuals.dark_mode, Ordering::Relaxed);
    if refresh_accent() {
        set_visuals(ctx);
    }
}

/// The accent ("primary") button: accent fill, text on accent.
pub fn default_button(label: &str) -> egui::Button<'static> {
    egui::Button::new(egui::RichText::new(label.to_string()).color(on_accent()))
        .fill(accent())
        .stroke(Stroke::NONE)
        .rounding(Rounding::same(CONTROL_RADIUS))
        .min_size(Vec2::new(96.0, 32.0))
}

/// A standard button.
pub fn push_button(label: &str) -> egui::Button<'static> {
    egui::Button::new(label.to_string()).min_size(Vec2::new(0.0, 32.0))
}
