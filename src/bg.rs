//! Custom window background: still images or animated GIFs.

use eframe::egui::{self, Color32, ColorImage, Rect, TextureHandle, TextureOptions, pos2};
use image::AnimationDecoder;
use std::io::BufReader;
use std::path::Path;
use std::time::Duration;

const MAX_SIDE: u32 = 1920;
const MAX_FRAMES: usize = 600;

pub struct Background {
    frames: Vec<(TextureHandle, Duration)>,
    total: Duration,
    pub size: [usize; 2],
}

fn to_color_image(img: image::RgbaImage) -> ColorImage {
    let img = if img.width() > MAX_SIDE || img.height() > MAX_SIDE {
        let scale = MAX_SIDE as f32 / img.width().max(img.height()) as f32;
        let w = ((img.width() as f32 * scale) as u32).max(1);
        let h = ((img.height() as f32 * scale) as u32).max(1);
        image::imageops::resize(&img, w, h, image::imageops::FilterType::Triangle)
    } else {
        img
    };
    let size = [img.width() as usize, img.height() as usize];
    ColorImage::from_rgba_unmultiplied(size, img.as_raw())
}

pub fn is_gif(path: &Path) -> bool {
    path.extension().map(|e| e.eq_ignore_ascii_case("gif")).unwrap_or(false)
}

impl Background {
    pub fn load(ctx: &egui::Context, path: &Path) -> Result<Self, String> {
        let mut frames = Vec::new();
        if is_gif(path) {
            let f = std::fs::File::open(path).map_err(|e| format!("Could not open the picture: {e}"))?;
            let dec = image::codecs::gif::GifDecoder::new(BufReader::new(f))
                .map_err(|e| format!("That GIF couldn't be read: {e}"))?;
            for (i, fr) in dec.into_frames().enumerate() {
                if i >= MAX_FRAMES {
                    break;
                }
                let fr = fr.map_err(|e| format!("That GIF couldn't be read: {e}"))?;
                let (num, den) = fr.delay().numer_denom_ms();
                let mut ms = if den == 0 { 100 } else { num / den };
                // browsers treat 0-10 ms frames as 100 ms; do the same
                if ms <= 10 {
                    ms = 100;
                }
                let ci = to_color_image(fr.into_buffer());
                let tex = ctx.load_texture(format!("bg-frame-{i}"), ci, TextureOptions::LINEAR);
                frames.push((tex, Duration::from_millis(ms as u64)));
            }
        } else {
            let img = image::ImageReader::open(path)
                .map_err(|e| format!("Could not open the picture: {e}"))?
                .with_guessed_format()
                .map_err(|e| format!("Could not open the picture: {e}"))?
                .decode()
                .map_err(|e| format!("That picture type isn't supported: {e}"))?;
            let ci = to_color_image(img.to_rgba8());
            let tex = ctx.load_texture("bg-still", ci, TextureOptions::LINEAR);
            frames.push((tex, Duration::from_secs(3600)));
        }
        if frames.is_empty() {
            return Err("That picture has no frames.".into());
        }
        let size = frames[0].0.resolution();
        let total = frames.iter().map(|(_, d)| *d).sum();
        Ok(Self { frames, total, size })
    }

    pub fn is_animated(&self) -> bool {
        self.frames.len() > 1
    }

    pub fn frame_count(&self) -> usize {
        self.frames.len()
    }

    /// Paint the background covering `rect`, then a dark layer on top.
    pub fn paint(&self, ui: &egui::Ui, rect: Rect, dim: f32) {
        let (tex, wait) = if self.frames.len() == 1 {
            (&self.frames[0].0, None)
        } else {
            let t = ui.input(|i| i.time);
            let total_ms = self.total.as_millis().max(1) as u64;
            let mut pos = ((t * 1000.0) as u64) % total_ms;
            let mut chosen = (&self.frames[0].0, Duration::from_millis(100));
            for (tex, d) in &self.frames {
                let ms = d.as_millis() as u64;
                if pos < ms {
                    chosen = (tex, Duration::from_millis(ms - pos));
                    break;
                }
                pos -= ms;
            }
            (chosen.0, Some(chosen.1))
        };
        // "cover" fit: fill the window, crop the overflow, keep the shape
        let img_w = self.size[0] as f32;
        let img_h = self.size[1] as f32;
        let scale = (rect.width() / img_w).max(rect.height() / img_h);
        let vis_w = rect.width() / (img_w * scale);
        let vis_h = rect.height() / (img_h * scale);
        let u0 = (1.0 - vis_w) / 2.0;
        let v0 = (1.0 - vis_h) / 2.0;
        let uv = Rect::from_min_max(pos2(u0, v0), pos2(u0 + vis_w, v0 + vis_h));
        let painter = ui.painter();
        painter.image(tex.id(), rect, uv, Color32::WHITE);
        let a = (dim.clamp(0.0, 1.0) * 255.0) as u8;
        painter.rect_filled(rect, 0.0, Color32::from_rgba_unmultiplied(8, 10, 16, a));
        if let Some(w) = wait {
            ui.ctx().request_repaint_after(w.max(Duration::from_millis(10)));
        }
    }
}

#[cfg(test)]
mod tests {
    use image::{Delay, Frame, RgbaImage, codecs::gif::GifEncoder};

    #[test]
    fn gif_frames_and_delays() {
        let p = std::env::temp_dir().join("sm809-control-test.gif");
        {
            let f = std::fs::File::create(&p).unwrap();
            let mut enc = GifEncoder::new(f);
            for (ms, c) in [(50u32, [255u8, 0, 0, 255]), (120, [0, 255, 0, 255]), (0, [0, 0, 255, 255])] {
                let img = RgbaImage::from_pixel(64, 40, image::Rgba(c));
                enc.encode_frame(Frame::from_parts(img, 0, 0, Delay::from_numer_denom_ms(ms, 1))).unwrap();
            }
        }
        let ctx = eframe::egui::Context::default();
        let b = super::Background::load(&ctx, &p).unwrap();
        assert_eq!(b.frame_count(), 3);
        assert!(b.is_animated());
        let d: Vec<u128> = b.frames.iter().map(|(_, d)| d.as_millis()).collect();
        assert_eq!(d, vec![50, 120, 100]);
    }
}
