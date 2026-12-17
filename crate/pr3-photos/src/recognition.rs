use crate::{Cell, Grid, check_image, layout};
use ocrs::{ImageSource, OcrEngine, OcrEngineParams, TextItem};
use rten::Model;

/// Both networks are part of the executable, including in Wasm. Loading never
/// searches a user folder, fetches a model, or initializes a remote backend.
pub struct Scanner(OcrEngine);

impl Scanner {
    pub fn new() -> Result<Self, String> {
        let load = |bytes| Model::load_static_slice(bytes).map_err(|e| e.to_string());
        OcrEngine::new(OcrEngineParams {
            detection_model: Some(load(include_bytes!("../models/text-detection.onnx"))?),
            recognition_model: Some(load(include_bytes!("../models/text-recognition.onnx"))?),
            ..Default::default()
        })
        .map(Self)
        .map_err(|e| e.to_string())
    }

    pub fn scan(&self, gray: &[u8], width: u32, height: u32) -> Result<Grid, String> {
        check_image(gray, width, height)?;
        let image = ImageSource::from_bytes(gray, (width, height)).map_err(|e| e.to_string())?;
        let input = self.0.prepare_input(image).map_err(|e| e.to_string())?;
        let boxes = self.0.detect_words(&input).map_err(|e| e.to_string())?;
        if boxes.len() > 4096 {
            return Err("Too many words. Crop to a smaller table.".into());
        }
        let lines = self.0.find_text_lines(&input, &boxes);
        let text = self
            .0
            .recognize_text(&input, &lines)
            .map_err(|e| e.to_string())?;
        let mut words = Vec::new();
        for line in text.iter().flatten() {
            for word in line.words() {
                let bounds = word.bounding_rect();
                let x = bounds.left().max(0) as u32;
                let y = bounds.top().max(0) as u32;
                let w = (bounds.right().max(0) as u32).min(width).saturating_sub(x);
                let h = (bounds.bottom().max(0) as u32)
                    .min(height)
                    .saturating_sub(y);
                if w > 0 && h > 0 {
                    words.push(Cell {
                        text: word.to_string(),
                        x,
                        y,
                        width: w,
                        height: h,
                    });
                }
            }
        }
        layout(words).map_err(String::from)
    }

    /// Bounded in-memory decoding for headless hosts. Webviews supply pixels directly.
    #[cfg(feature = "decode")]
    pub fn scan_file(&self, bytes: &[u8]) -> Result<Grid, String> {
        use image::{DynamicImage, ImageDecoder, ImageReader};
        use std::io::Cursor;
        let mut reader = ImageReader::new(Cursor::new(bytes))
            .with_guessed_format()
            .map_err(|e| e.to_string())?;
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(8192);
        limits.max_image_height = Some(8192);
        limits.max_alloc = Some(128 * 1024 * 1024);
        reader.limits(limits);
        let mut decoder = reader.into_decoder().map_err(|e| e.to_string())?;
        let (w, h) = decoder.dimensions();
        if w < 8 || h < 8 || u64::from(w) * u64::from(h) > 24_000_000 {
            return Err("Use a photo of at most 24 megapixels.".into());
        }
        let orientation = decoder.orientation().map_err(|e| e.to_string())?;
        let mut img = DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?;
        img.apply_orientation(orientation);
        // Composite transparent pixels onto white as the webview canvas does.
        // Dropping alpha alone turns black text on a transparent PNG solid black.
        let mut grey = if img.color().has_alpha() {
            let pixels = img.into_luma_alpha8();
            image::GrayImage::from_fn(pixels.width(), pixels.height(), |x, y| {
                let [value, alpha] = pixels.get_pixel(x, y).0;
                let ink = u16::from(255 - value) * u16::from(alpha);
                image::Luma([255 - ((ink + 127) / 255) as u8])
            })
        } else {
            img.into_luma8()
        };
        let scale = (crate::MAX_EDGE as f64 / w.max(h) as f64)
            .min((crate::MAX_PIXELS as f64 / f64::from(w * h)).sqrt());
        if scale < 1.0 {
            grey = image::imageops::resize(
                &grey,
                (grey.width() as f64 * scale) as u32,
                (grey.height() as f64 * scale) as u32,
                image::imageops::FilterType::Triangle,
            );
        }
        self.scan(&grey, grey.width(), grey.height())
    }
}
