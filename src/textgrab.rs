//! Text from Screen: drag a box over part of the server's picture, and the text in it is read
//! (with the computer's own text recognition, `ocr.rs`) and copied to the clipboard. The
//! result can also be typed back on the server. How the result panel looks is up to each
//! chrome (`text_grab_panel`); picking the area works the same on both.

use super::*;
use std::sync::mpsc;

#[derive(Default)]
pub(super) struct TextGrab {
    /// Choosing an area: the picture takes clicks and drags for that, not for the server.
    pub picking: bool,
    /// Where the drag started, in server pixels.
    start: Option<(f32, f32)>,
    /// The area chosen (or being chosen), in server pixels: x, y, width, height.
    pub area: Option<(usize, usize, usize, usize)>,
    /// The text being read in the background.
    reading: Option<mpsc::Receiver<Result<String, String>>>,
    /// The text read, shown in the result panel until it's closed. It can be edited there.
    pub text: Option<String>,
    /// Put the cursor in the result's text box once, when the panel opens.
    pub focus: bool,
}

impl TextGrab {
    /// Something of Text from Screen is on screen (keep the toolbar showing).
    pub fn busy(&self) -> bool {
        self.picking || self.reading.is_some() || self.text.is_some()
    }
    pub fn reading(&self) -> bool {
        self.reading.is_some()
    }
}

impl Console {
    /// Start choosing an area of the picture to read.
    pub(super) fn start_text_grab(&mut self, ctx: &egui::Context) {
        if !(self.connected() && self.st.no_video == 0 && self.texture.is_some()) || self.grab.reading() {
            return;
        }
        // The keyboard and mouse stay here while choosing.
        self.release_all();
        self.kb_focus = false;
        self.unlock(ctx);
        self.popup = 0;
        self.show_type = false;
        self.grab = TextGrab { picking: true, ..Default::default() };
        // Get the toolbar out of the way, so the top of the screen can be chosen too.
        self.bar_until = Instant::now();
    }

    pub(super) fn cancel_text_grab(&mut self) {
        self.grab.picking = false;
        self.grab.start = None;
        self.grab.area = None;
    }

    /// Escape stops choosing (before anything else sees it, such as leaving full screen).
    pub(super) fn text_grab_keys(&mut self, ctx: &egui::Context) {
        if self.grab.picking && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            self.cancel_text_grab();
        }
    }

    /// While choosing: dim the picture outside the area, and take the pointer's clicks and
    /// drags. A click without dragging reads the whole screen.
    pub(super) fn text_grab_pick(&mut self, ctx: &egui::Context, p: &egui::Painter, resp: &egui::Response, img: Rect) {
        let (w, h) = (self.active.0 as f32, self.active.1 as f32);
        let to_px = |p: Pos2| -> (f32, f32) {
            (((p.x - img.min.x) * w / img.width()).clamp(0.0, w), ((p.y - img.min.y) * h / img.height()).clamp(0.0, h))
        };
        if self.grab.picking {
            let pointer = ctx.input(|i| i.pointer.latest_pos());
            if resp.hovered() {
                ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
            }
            if resp.secondary_clicked() {
                self.cancel_text_grab();
                return;
            }
            if resp.drag_started_by(egui::PointerButton::Primary) {
                if let Some(p) = ctx.input(|i| i.pointer.press_origin()) {
                    self.grab.start = Some(to_px(p));
                }
            }
            if let (Some(a), Some(p)) = (self.grab.start, pointer) {
                let b = to_px(p);
                let (x0, y0) = (a.0.min(b.0).floor() as usize, a.1.min(b.1).floor() as usize);
                let (x1, y1) = (a.0.max(b.0).ceil() as usize, a.1.max(b.1).ceil() as usize);
                self.grab.area = Some((x0, y0, x1 - x0, y1 - y0));
            }
            if resp.drag_stopped() && self.grab.start.is_some() {
                self.grab.start = None;
                match self.grab.area {
                    Some((x, y, aw, ah)) if aw >= 6 && ah >= 6 => self.read_text(ctx, (x, y, aw, ah)),
                    _ => {
                        self.grab.area = None;
                        self.message = "Drag across the text you want to copy.".into();
                    }
                }
            } else if resp.clicked() {
                self.read_text(ctx, (0, 0, self.active.0, self.active.1));
            }
        }
        // Dim everything but the area (the whole picture until a drag starts).
        let dim = Color32::from_black_alpha(if self.grab.picking { 110 } else { 70 });
        match self.grab.area {
            Some((x, y, aw, ah)) => {
                let a = Rect::from_min_max(
                    Pos2::new(img.min.x + x as f32 * img.width() / w, img.min.y + y as f32 * img.height() / h),
                    Pos2::new(img.min.x + (x + aw) as f32 * img.width() / w, img.min.y + (y + ah) as f32 * img.height() / h),
                );
                for r in [
                    Rect::from_min_max(img.min, Pos2::new(img.max.x, a.min.y)),
                    Rect::from_min_max(Pos2::new(img.min.x, a.max.y), img.max),
                    Rect::from_min_max(Pos2::new(img.min.x, a.min.y), Pos2::new(a.min.x, a.max.y)),
                    Rect::from_min_max(Pos2::new(a.max.x, a.min.y), Pos2::new(img.max.x, a.max.y)),
                ] {
                    p.rect_filled(r, Rounding::ZERO, dim);
                }
                p.rect_stroke(a, Rounding::ZERO, Stroke::new(1.0_f32, Color32::from_white_alpha(230)));
                p.rect_stroke(a.expand(1.0), Rounding::ZERO, Stroke::new(1.0_f32, alpha(accent(), 200)));
            }
            None if self.grab.picking => {
                p.rect_filled(img, Rounding::ZERO, dim);
            }
            None => {}
        }
        if self.grab.picking {
            let hint = "Drag across the text to copy  ·  Click to read the whole screen  ·  Esc to cancel";
            let galley = p.layout_no_wrap(hint.to_string(), egui::FontId::proportional(12.5), crate::theme::hud_text());
            let r = Rect::from_center_size(Pos2::new(resp.rect.center().x, resp.rect.min.y + 34.0), galley.size() + Vec2::new(28.0, 14.0));
            p.rect(r, Rounding::same(r.height() / 2.0), crate::theme::hud_fill(), Stroke::new(1.0_f32, crate::theme::hud_stroke()));
            p.galley(r.min + Vec2::new(14.0, 7.0), galley, crate::theme::hud_text());
        }
    }

    /// Read the text in an area of the picture (server pixels), in the background.
    fn read_text(&mut self, ctx: &egui::Context, (x, y, w, h): (usize, usize, usize, usize)) {
        self.grab.picking = false;
        self.grab.area = Some((x, y, w, h));
        let (fw, fh) = (self.active.0.min(FB_W), self.active.1.min(FB_H));
        let (w, h) = (w.min(fw - x.min(fw)), h.min(fh - y.min(fh)));
        let frame = self.decoder.lock().unwrap().crop(fw, fh);
        let mut px = Vec::with_capacity(w * h * 4);
        for row in y..y + h {
            px.extend_from_slice(&frame[(row * fw + x) * 4..(row * fw + x + w) * 4]);
        }
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(crate::ocr::recognize(&px, w, h));
            ctx.request_repaint();
        });
        self.grab.reading = Some(rx);
        self.message = "Reading the text…".into();
    }

    /// Pick up the text once it's read: copy it, and show it.
    pub(super) fn poll_text_grab(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.grab.reading else { return };
        let got = match rx.try_recv() {
            Ok(r) => r,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Err("Couldn't read the text.".into()),
        };
        self.grab.reading = None;
        self.grab.area = None;
        match got {
            Ok(t) if t.trim().is_empty() => self.message = "No text found there. Try a larger area.".into(),
            Ok(t) => {
                ctx.copy_text(t.clone());
                let lines = t.lines().count();
                self.message = if lines == 1 { "Copied 1 line of text.".into() } else { format!("Copied {lines} lines of text.") };
                self.grab.text = Some(t);
                self.grab.focus = true;
            }
            Err(e) => self.message = e,
        }
    }

    /// Result panel: copy the (edited) text again.
    pub(super) fn copy_grabbed(&mut self, ctx: &egui::Context) {
        if let Some(t) = &self.grab.text {
            ctx.copy_text(t.clone());
            self.message = "Copied.".into();
        }
        self.grab.text = None;
    }

    /// Result panel: type the text on the server, through the Type Text box (so it can be
    /// checked first).
    pub(super) fn type_grabbed(&mut self) {
        if let Some(t) = self.grab.text.take() {
            self.type_text = t;
            self.show_type = true;
            self.type_focus = true;
            self.popup = 0;
        }
    }
}

/// The result panel's text box: monospaced and not wrapped, so columns (tables, command
/// output) stay lined up; long text scrolls inside the box. Uses the panel's text box colours.
pub(super) fn text_box(ui: &mut egui::Ui, text: &mut String, rows: usize, rounding: f32, margin: Vec2) -> egui::Response {
    let mut no_wrap = |ui: &egui::Ui, s: &str, _width: f32| {
        let font = egui::TextStyle::Monospace.resolve(ui.style());
        let job = egui::text::LayoutJob::simple(s.to_owned(), font, ui.visuals().text_color(), f32::INFINITY);
        ui.fonts(|f| f.layout_job(job))
    };
    let line = ui.text_style_height(&egui::TextStyle::Monospace);
    let v = ui.visuals().clone();
    egui::Frame::none()
        .fill(v.extreme_bg_color)
        .stroke(v.widgets.inactive.bg_stroke)
        .rounding(Rounding::same(rounding))
        .inner_margin(egui::Margin::symmetric(margin.x, margin.y))
        .show(ui, |ui| {
            egui::ScrollArea::both()
                .min_scrolled_height(line * rows as f32)
                .max_height(line * 12.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.add(egui::TextEdit::multiline(text).layouter(&mut no_wrap).frame(false).margin(egui::Margin::ZERO).desired_rows(rows).desired_width(ui.available_width()))
                })
                .inner
        })
        .inner
}
