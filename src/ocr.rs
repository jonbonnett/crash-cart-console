//! Text from Screen: read the text in part of the server's picture with the computer's own,
//! on-device text recognition. A Mac uses Apple's Vision framework (`VNRecognizeTextRequest`),
//! Windows uses Windows.Media.Ocr. Both work offline and need nothing installed. Other
//! systems (the Linux test builds) have none.

/// Read the text in a picture (tightly packed RGBA, `w` × `h`). Lines come out top to
/// bottom, separated by newlines. Slow (up to a second or so): call it off the UI thread.
pub fn recognize(rgba: &[u8], w: usize, h: usize) -> Result<String, String> {
    if w < 4 || h < 4 || rgba.len() < w * h * 4 {
        return Err("That area is too small to read.".into());
    }
    let (img, w, h) = prepare(rgba, w, h);
    let text = imp::recognize(&img, w, h)?;
    Ok(tidy(&text))
}

/// The largest side the picture is enlarged to. Windows OCR refuses pictures bigger than
/// `OcrEngine.MaxImageDimension` (2600 px), so stay under that everywhere.
const MAX_SIDE: usize = 2400;
/// The blank border added around the picture, in pixels after enlarging.
const PAD: usize = 16;

/// Make the picture easier to read: enlarge small selections (a server's console font is often
/// only 8 × 16 pixels, smaller than either recogniser likes) by a whole number, so pixels stay
/// sharp, and add a border in the background colour, so text that touches the selection's
/// edge isn't cut off.
fn prepare(rgba: &[u8], w: usize, h: usize) -> (Vec<u8>, usize, usize) {
    let k = ((MAX_SIDE - 2 * PAD) / w.max(h)).clamp(1, 3);
    let (ow, oh) = (w * k + 2 * PAD, h * k + 2 * PAD);
    let bg = edge_colour(rgba, w, h);
    let mut out = Vec::with_capacity(ow * oh * 4);
    for _ in 0..ow * oh {
        out.extend_from_slice(&bg);
    }
    for y in 0..h * k {
        let src = &rgba[(y / k) * w * 4..(y / k + 1) * w * 4];
        let row = (y + PAD) * ow * 4 + PAD * 4;
        for x in 0..w * k {
            let s = &src[(x / k) * 4..(x / k) * 4 + 3];
            let d = row + x * 4;
            out[d..d + 3].copy_from_slice(s);
            out[d + 3] = 255;
        }
    }
    (out, ow, oh)
}

/// The commonest colour along the picture's edges: usually its background.
fn edge_colour(rgba: &[u8], w: usize, h: usize) -> [u8; 4] {
    let mut counts = std::collections::HashMap::<[u8; 3], usize>::new();
    let mut add = |x: usize, y: usize| {
        let i = (y * w + x) * 4;
        *counts.entry([rgba[i], rgba[i + 1], rgba[i + 2]]).or_default() += 1;
    };
    for x in 0..w {
        add(x, 0);
        add(x, h - 1);
    }
    for y in 0..h {
        add(0, y);
        add(w - 1, y);
    }
    let c = counts.into_iter().max_by_key(|(_, n)| *n).map(|(c, _)| c).unwrap_or([0, 0, 0]);
    [c[0], c[1], c[2], 255]
}

/// Trim trailing spaces from each line and blank lines from both ends.
fn tidy(text: &str) -> String {
    let lines: Vec<&str> = text.lines().map(|l| l.trim_end()).collect();
    let first = lines.iter().position(|l| !l.is_empty()).unwrap_or(lines.len());
    let last = lines.iter().rposition(|l| !l.is_empty()).map(|i| i + 1).unwrap_or(first);
    lines[first..last].join("\n")
}

/// One piece of recognised text and where it is (0..1, top-left origin).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
struct Piece {
    text: String,
    x: f64,
    top: f64,
    bottom: f64,
}

/// Put pieces of text into lines: pieces whose middles are level go on one line, left to
/// right, and lines go top to bottom.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn into_lines(mut pieces: Vec<Piece>) -> String {
    pieces.sort_by(|a, b| (a.top + a.bottom).total_cmp(&(b.top + b.bottom)));
    let mut lines: Vec<Vec<Piece>> = Vec::new();
    for p in pieces {
        let mid = (p.top + p.bottom) / 2.0;
        match lines.last_mut() {
            Some(line) if line.iter().any(|q| mid > q.top && mid < q.bottom) => line.push(p),
            _ => lines.push(vec![p]),
        }
    }
    lines
        .into_iter()
        .map(|mut line| {
            line.sort_by(|a, b| a.x.total_cmp(&b.x));
            line.into_iter().map(|p| p.text).collect::<Vec<_>>().join(" ")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(target_os = "macos")]
mod imp {
    use super::Piece;
    use objc2::AllocAnyThread;
    use objc2_foundation::{NSArray, NSData, NSDictionary};
    use objc2_vision::{VNImageRequestHandler, VNRecognizeTextRequest, VNRequest, VNRequestTextRecognitionLevel};

    pub fn recognize(rgba: &[u8], w: usize, h: usize) -> Result<String, String> {
        // Vision reads image files; a PNG in memory is the simplest one to hand it.
        let mut png = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut png, w as u32, h as u32);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            enc.set_compression(png::Compression::Fast);
            let mut wr = enc.write_header().map_err(|e| e.to_string())?;
            wr.write_image_data(rgba).map_err(|e| e.to_string())?;
        }
        objc2::rc::autoreleasepool(|_| {
            let data = NSData::with_bytes(&png);
            let handler = VNImageRequestHandler::initWithData_options(VNImageRequestHandler::alloc(), &data, &NSDictionary::new());
            let req = VNRecognizeTextRequest::new();
            req.setRecognitionLevel(VNRequestTextRecognitionLevel::Accurate);
            // Server screens are full of codes, addresses and paths, not sentences: don't
            // "correct" them into words.
            req.setUsesLanguageCorrection(false);
            // Read small text too: a console line can be under 1/60 of the screen's height
            // (Vision's default skips text under 1/32).
            req.setMinimumTextHeight((10.0 / h as f32).min(0.03));
            let r: &VNRequest = &req;
            handler.performRequests_error(&NSArray::from_slice(&[r])).map_err(|e| e.localizedDescription().to_string())?;
            let mut pieces = Vec::new();
            for obs in req.results().iter().flat_map(|a| a.to_vec()) {
                let Some(best) = obs.topCandidates(1).firstObject() else { continue };
                // Vision's boxes have their origin at the bottom left.
                let b = unsafe { obs.boundingBox() };
                pieces.push(Piece {
                    text: best.string().to_string(),
                    x: b.origin.x,
                    top: 1.0 - (b.origin.y + b.size.height),
                    bottom: 1.0 - b.origin.y,
                });
            }
            Ok(super::into_lines(pieces))
        })
    }
}

#[cfg(windows)]
mod imp {
    use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::Streams::DataWriter;
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_MULTITHREADED};

    pub fn recognize(rgba: &[u8], w: usize, h: usize) -> Result<String, String> {
        // Windows runtime classes need COM on this (background) thread.
        struct ComGuard(bool);
        impl Drop for ComGuard {
            fn drop(&mut self) {
                if self.0 {
                    unsafe { CoUninitialize() };
                }
            }
        }
        let _com = ComGuard(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok());
        let max = OcrEngine::MaxImageDimension().unwrap_or(2600) as usize;
        if w > max || h > max {
            return Err("That area is too big to read. Select a smaller part of the screen.".into());
        }
        let run = || -> windows::core::Result<Option<String>> {
            // The languages chosen in Settings first, then any that has text recognition.
            let engine = match OcrEngine::TryCreateFromUserProfileLanguages() {
                Ok(e) => e,
                Err(_) => {
                    let langs = OcrEngine::AvailableRecognizerLanguages()?;
                    if langs.Size()? == 0 {
                        return Ok(None);
                    }
                    OcrEngine::TryCreateFromLanguage(&langs.GetAt(0)?)?
                }
            };
            // Windows wants blue, green, red, alpha.
            let bgra: Vec<u8> = rgba.as_chunks::<4>().0.iter().flat_map(|p| [p[2], p[1], p[0], 255]).collect();
            let writer = DataWriter::new()?;
            writer.WriteBytes(&bgra)?;
            let bitmap = SoftwareBitmap::CreateCopyFromBuffer(&writer.DetachBuffer()?, BitmapPixelFormat::Bgra8, w as i32, h as i32)?;
            let result = engine.RecognizeAsync(&bitmap)?.get()?;
            let mut lines = Vec::new();
            for line in result.Lines()? {
                lines.push(line.Text()?.to_string_lossy());
            }
            Ok(Some(lines.join("\n")))
        };
        match run() {
            Ok(Some(text)) => Ok(text),
            Ok(None) => Err("Windows has no text recognition installed. Add a language with “Optical character recognition” in Settings → Time & language → Language & region.".into()),
            Err(e) => Err(format!("Windows couldn't read the text: {}", e.message())),
        }
    }
}

#[cfg(not(any(target_os = "macos", windows)))]
mod imp {
    pub fn recognize(_rgba: &[u8], _w: usize, _h: usize) -> Result<String, String> {
        Err("Text from Screen needs macOS or Windows.".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_pictures_are_enlarged_and_padded() {
        // 4 × 4 white with one black pixel at (2, 1).
        let mut px = vec![255u8; 4 * 4 * 4];
        let p = (4 + 2) * 4;
        px[p..p + 3].copy_from_slice(&[0, 0, 0]);
        let (out, w, h) = prepare(&px, 4, 4);
        assert_eq!((w, h), (4 * 3 + 2 * PAD, 4 * 3 + 2 * PAD));
        // The border takes the background colour (white), the black pixel becomes 3 × 3.
        assert_eq!(&out[0..4], &[255, 255, 255, 255]);
        let at = |x: usize, y: usize| out[(y * w + x) * 4];
        assert_eq!(at(PAD + 2 * 3, PAD + 3), 0);
        assert_eq!(at(PAD + 2 * 3 + 2, PAD + 3 + 2), 0);
        assert_eq!(at(PAD + 2 * 3 + 3, PAD + 3), 255);
    }

    #[test]
    fn big_pictures_stay_the_same_size() {
        let px = vec![0u8; 1920 * 1080 * 4];
        let (_, w, h) = prepare(&px, 1920, 1080);
        assert_eq!((w, h), (1920 + 2 * PAD, 1080 + 2 * PAD));
    }

    #[test]
    fn pieces_make_lines() {
        let p = |t: &str, x: f64, top: f64| Piece { text: t.into(), x, top, bottom: top + 0.05 };
        let text = into_lines(vec![p("world", 0.5, 0.101), p("second", 0.1, 0.2), p("hello", 0.1, 0.1)]);
        assert_eq!(text, "hello world\nsecond");
    }

    #[test]
    fn tidy_trims() {
        assert_eq!(tidy("\n  \nabc  \n\ndef \n\n"), "abc\n\ndef");
    }
}
