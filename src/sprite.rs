//! Custom runner images: decode a GIF (animated or still) or PNG at startup,
//! shrink it to what the bar can show, and pick the frame to draw.

use std::io::Cursor;
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use image::codecs::gif::GifDecoder;
use image::imageops::{self, FilterType};
use image::{AnimationDecoder, ImageDecoder, ImageFormat, RgbaImage};

/// The largest a runner is drawn, in points (the emoji size cap in `ui.rs`).
const MAX_RUNNER_POINTS: u32 = 36;

/// Guard rails against images that would bloat memory or startup time.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub max_bytes: u64,
    pub max_frames: usize,
    /// Frames taller than this are scaled down at load (about 3x the largest
    /// runner, enough for a Retina display); wider than 3x this as well.
    pub max_height: u32,
}

impl Limits {
    pub const DEFAULT: Self = Self {
        max_bytes: 20 * 1024 * 1024,
        max_frames: 500,
        max_height: 3 * MAX_RUNNER_POINTS,
    };
}

/// Delays below this are treated as [`SHORT_DELAY_AS`], as browsers do.
const MIN_DELAY: Duration = Duration::from_millis(20);
const SHORT_DELAY_AS: Duration = Duration::from_millis(100);

/// A decoded runner image: one frame for a still, several for an animation.
#[derive(Debug, Clone)]
pub struct Sprite {
    pub frames: Vec<RgbaImage>,
    /// How long each frame shows, already clamped by [`frame_delay`].
    pub delays: Vec<Duration>,
    /// Width and height of the file's canvas before any downscaling.
    pub source_size: (u32, u32),
}

impl Sprite {
    /// Read and decode `path` for the runner called `name`; every failure
    /// names the file.
    pub fn load(name: &str, path: &Path, flip: bool) -> Result<Self> {
        Self::load_with(path, flip, Limits::DEFAULT)
            .with_context(|| format!("loading {name} image {}", path.display()))
    }

    fn load_with(path: &Path, flip: bool, limits: Limits) -> Result<Self> {
        let len = std::fs::metadata(path)?.len();
        check_bytes(len, limits)?;
        Self::decode(&std::fs::read(path)?, flip, limits)
    }

    pub fn decode(bytes: &[u8], flip: bool, limits: Limits) -> Result<Self> {
        check_bytes(bytes.len() as u64, limits)?;
        let format = image::guess_format(bytes).ok();
        let mut sprite = match format {
            Some(ImageFormat::Gif) => decode_gif(bytes, limits)?,
            Some(ImageFormat::Png) => {
                let img = image::load_from_memory_with_format(bytes, ImageFormat::Png)?.to_rgba8();
                Self {
                    source_size: img.dimensions(),
                    frames: vec![shrink(img, limits.max_height)],
                    delays: vec![SHORT_DELAY_AS],
                }
            }
            _ => bail!("unsupported image format (use a GIF or a PNG)"),
        };
        trim_transparent_border(&mut sprite.frames);
        if flip {
            for frame in &mut sprite.frames {
                imageops::flip_horizontal_in_place(frame);
            }
        }
        Ok(sprite)
    }

    /// Width over height of the frames as stored.
    pub fn aspect(&self) -> f32 {
        let (w, h) = self.frames[0].dimensions();
        w as f32 / h as f32
    }

    /// Share (0 to 1) of the frame area that is visible (not fully
    /// transparent), averaged over the frames. Used to draw runners with
    /// different shapes at the same visible size.
    pub fn coverage(&self) -> f32 {
        let (w, h) = self.frames[0].dimensions();
        let area = (w as f32 * h as f32).max(1.0);
        let visible: usize = self
            .frames
            .iter()
            .map(|f| f.pixels().filter(|px| px[3] > 0).count())
            .sum();
        (visible as f32 / self.frames.len() as f32 / area).clamp(0.01, 1.0)
    }
}

fn check_bytes(len: u64, limits: Limits) -> Result<()> {
    if len > limits.max_bytes {
        bail!(
            "file is over the {} MB limit for a runner image ({len} bytes)",
            limits.max_bytes / 1_048_576
        );
    }
    Ok(())
}

fn decode_gif(bytes: &[u8], limits: Limits) -> Result<Sprite> {
    let decoder = GifDecoder::new(Cursor::new(bytes))?;
    let source_size = decoder.dimensions();
    let mut frames = Vec::new();
    let mut delays = Vec::new();
    for frame in decoder.into_frames() {
        if frames.len() == limits.max_frames {
            bail!(
                "animation has more than {} frames; trim it or lower its frame rate",
                limits.max_frames
            );
        }
        let frame = frame?;
        delays.push(frame_delay(frame.delay().into()));
        frames.push(shrink(frame.into_buffer(), limits.max_height));
    }
    if frames.is_empty() {
        bail!("GIF has no frames");
    }
    Ok(Sprite {
        frames,
        delays,
        source_size,
    })
}

/// Crop every frame to the smallest box that holds a visible pixel in any
/// frame, so transparent padding around the art does not make the runner look
/// small. All frames keep the same size; a fully transparent sprite is left as
/// it is.
fn trim_transparent_border(frames: &mut [RgbaImage]) {
    let Some(first) = frames.first() else {
        return;
    };
    let (w, h) = first.dimensions();
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for frame in frames.iter() {
        for (x, y, px) in frame.enumerate_pixels() {
            if px[3] > 0 {
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x + 1);
                y1 = y1.max(y + 1);
            }
        }
    }
    if x0 >= x1 || (x0, y0, x1, y1) == (0, 0, w, h) {
        return;
    }
    for frame in frames.iter_mut() {
        *frame = imageops::crop_imm(frame, x0, y0, x1 - x0, y1 - y0).to_image();
    }
}

/// Scale `img` down (never up), keeping its aspect ratio, so it is at most
/// `max_height` tall and `3 * max_height` wide.
fn shrink(img: RgbaImage, max_height: u32) -> RgbaImage {
    let (w, h) = img.dimensions();
    let scale = (max_height as f64 / h as f64).min(3.0 * max_height as f64 / w as f64);
    if scale >= 1.0 {
        return img;
    }
    let nw = ((w as f64 * scale).round() as u32).max(1);
    let nh = ((h as f64 * scale).round() as u32).max(1);
    imageops::resize(&img, nw, nh, FilterType::Triangle)
}

/// A GIF frame's delay as it is played: under 20 ms counts as 100 ms.
pub fn frame_delay(delay: Duration) -> Duration {
    if delay < MIN_DELAY {
        SHORT_DELAY_AS
    } else {
        delay
    }
}

/// Which frame shows `t` into a looping animation with these delays.
pub fn frame_at(delays: &[Duration], t: Duration) -> usize {
    let cycle: Duration = delays.iter().sum();
    if delays.len() <= 1 || cycle.is_zero() {
        return 0;
    }
    let mut left = t.as_nanos() % cycle.as_nanos();
    for (i, d) in delays.iter().enumerate() {
        if left < d.as_nanos() {
            return i;
        }
        left -= d.as_nanos();
    }
    delays.len() - 1
}

#[cfg(test)]
mod tests {
    use image::codecs::gif::{GifEncoder, Repeat};
    use image::codecs::png::PngEncoder;
    use image::{Delay, Frame, ImageEncoder, Rgba};

    use super::*;

    const MS: fn(u64) -> Duration = Duration::from_millis;

    /// An animated GIF with one solid-colour frame per entry.
    fn gif(size: (u32, u32), frames: &[([u8; 4], u64)]) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut enc = GifEncoder::new(&mut out);
            enc.set_repeat(Repeat::Infinite).unwrap();
            for (colour, ms) in frames {
                let buf = RgbaImage::from_pixel(size.0, size.1, Rgba(*colour));
                let delay = Delay::from_numer_denom_ms(*ms as u32, 1);
                enc.encode_frame(Frame::from_parts(buf, 0, 0, delay))
                    .unwrap();
            }
        }
        out
    }

    fn png(img: &RgbaImage) -> Vec<u8> {
        let mut out = Vec::new();
        PngEncoder::new(&mut out)
            .write_image(
                img,
                img.width(),
                img.height(),
                image::ExtendedColorType::Rgba8,
            )
            .unwrap();
        out
    }

    const RED: [u8; 4] = [255, 0, 0, 255];
    const GREEN: [u8; 4] = [0, 255, 0, 255];
    const BLUE: [u8; 4] = [0, 0, 255, 255];

    #[test]
    fn frame_selection_follows_mixed_delays_and_loops() {
        let delays = [MS(100), MS(50), MS(250)];
        assert_eq!(frame_at(&delays, MS(0)), 0);
        assert_eq!(frame_at(&delays, MS(99)), 0);
        assert_eq!(frame_at(&delays, MS(100)), 1);
        assert_eq!(frame_at(&delays, MS(149)), 1);
        assert_eq!(frame_at(&delays, MS(150)), 2);
        assert_eq!(frame_at(&delays, MS(399)), 2);
        // Loops after 400 ms.
        assert_eq!(frame_at(&delays, MS(400)), 0);
        assert_eq!(frame_at(&delays, MS(4_000 + 120)), 1);
    }

    #[test]
    fn single_frame_and_empty_always_pick_the_first() {
        assert_eq!(frame_at(&[MS(100)], MS(12_345)), 0);
        assert_eq!(frame_at(&[], MS(5)), 0);
    }

    #[test]
    fn short_delays_count_as_100_ms() {
        assert_eq!(frame_delay(MS(0)), MS(100));
        assert_eq!(frame_delay(MS(10)), MS(100));
        assert_eq!(frame_delay(MS(19)), MS(100));
        assert_eq!(frame_delay(MS(20)), MS(20));
        assert_eq!(frame_delay(MS(70)), MS(70));
        let delays: Vec<_> = [MS(0), MS(30)].into_iter().map(frame_delay).collect();
        assert_eq!(frame_at(&delays, MS(99)), 0);
        assert_eq!(frame_at(&delays, MS(100)), 1);
    }

    #[test]
    fn decodes_an_animated_gif_with_its_delays() {
        let bytes = gif((8, 4), &[(RED, 100), (GREEN, 10), (BLUE, 250)]);
        let s = Sprite::decode(&bytes, false, Limits::DEFAULT).unwrap();
        assert_eq!(s.frames.len(), 3);
        assert_eq!(s.source_size, (8, 4));
        assert_eq!(s.delays, vec![MS(100), MS(100), MS(250)]);
        assert_eq!(s.frames[0].dimensions(), (8, 4));
        assert_eq!(s.frames[1].get_pixel(3, 2).0, GREEN);
        assert_eq!(s.aspect(), 2.0);
    }

    #[test]
    fn a_still_gif_or_png_is_one_frame() {
        let still = gif((4, 4), &[(RED, 0)]);
        assert_eq!(
            Sprite::decode(&still, false, Limits::DEFAULT)
                .unwrap()
                .frames
                .len(),
            1
        );
        let img = RgbaImage::from_pixel(6, 3, Rgba(BLUE));
        let s = Sprite::decode(&png(&img), false, Limits::DEFAULT).unwrap();
        assert_eq!(s.frames.len(), 1);
        assert_eq!(s.delays.len(), 1);
        assert_eq!(s.source_size, (6, 3));
        assert_eq!(s.frames[0].get_pixel(5, 2).0, BLUE);
    }

    #[test]
    fn rejects_unsupported_formats() {
        let err = Sprite::decode(b"not an image at all", false, Limits::DEFAULT).unwrap_err();
        assert!(err.to_string().contains("unsupported"), "{err}");
        // A truncated GIF fails to decode instead of showing garbage.
        let bytes = gif((4, 4), &[(RED, 100), (GREEN, 100)]);
        assert!(Sprite::decode(&bytes[..bytes.len() / 2], false, Limits::DEFAULT).is_err());
    }

    #[test]
    fn rejects_files_over_the_size_limit() {
        let bytes = gif((4, 4), &[(RED, 100)]);
        let limits = Limits {
            max_bytes: bytes.len() as u64 - 1,
            ..Limits::DEFAULT
        };
        let err = Sprite::decode(&bytes, false, limits).unwrap_err();
        assert!(err.to_string().contains("limit"), "{err}");
        assert!(
            Sprite::decode(
                &bytes,
                false,
                Limits {
                    max_bytes: bytes.len() as u64,
                    ..limits
                }
            )
            .is_ok()
        );
    }

    #[test]
    fn rejects_too_many_frames() {
        let bytes = gif((2, 2), &[(RED, 100), (GREEN, 100), (BLUE, 100)]);
        let limits = Limits {
            max_frames: 2,
            ..Limits::DEFAULT
        };
        let err = Sprite::decode(&bytes, false, limits).unwrap_err();
        assert!(err.to_string().contains("more than 2 frames"), "{err}");
        let limits = Limits {
            max_frames: 3,
            ..Limits::DEFAULT
        };
        assert_eq!(
            Sprite::decode(&bytes, false, limits).unwrap().frames.len(),
            3
        );
    }

    #[test]
    fn missing_file_names_the_path() {
        let path = Path::new("/nonexistent/tortoise.gif");
        let err = format!("{:#}", Sprite::load("tortoise", path, false).unwrap_err());
        assert!(
            err.contains("loading tortoise image /nonexistent/tortoise.gif"),
            "{err}"
        );
    }

    #[test]
    fn large_frames_shrink_keeping_aspect() {
        let limits = Limits::DEFAULT;
        let bytes = gif((400, 200), &[(RED, 100), (GREEN, 100)]);
        let s = Sprite::decode(&bytes, false, limits).unwrap();
        assert_eq!(s.source_size, (400, 200));
        assert_eq!(s.frames[0].dimensions(), (216, 108));
        assert_eq!(s.frames[1].dimensions(), (216, 108));
        // Very wide: capped at 3x the height limit in width.
        let img = RgbaImage::from_pixel(1000, 100, Rgba(RED));
        let s = Sprite::decode(&png(&img), false, limits).unwrap();
        assert_eq!(s.frames[0].dimensions(), (324, 32));
        // Small images are left alone.
        let img = RgbaImage::from_pixel(20, 10, Rgba(RED));
        let s = Sprite::decode(&png(&img), false, limits).unwrap();
        assert_eq!(s.frames[0].dimensions(), (20, 10));
    }

    #[test]
    fn trims_the_transparent_border_shared_by_all_frames() {
        let clear = Rgba([0, 0, 0, 0]);
        let mut a = RgbaImage::from_pixel(10, 8, clear);
        let mut b = RgbaImage::from_pixel(10, 8, clear);
        a.put_pixel(2, 3, Rgba([255, 0, 0, 255]));
        b.put_pixel(6, 5, Rgba([0, 255, 0, 255]));
        let mut frames = vec![a, b];
        trim_transparent_border(&mut frames);
        assert_eq!(frames[0].dimensions(), (5, 3));
        assert_eq!(frames[1].dimensions(), (5, 3));
        assert_eq!(frames[0].get_pixel(0, 0), &Rgba([255, 0, 0, 255]));
        assert_eq!(frames[1].get_pixel(4, 2), &Rgba([0, 255, 0, 255]));

        let mut empty = vec![RgbaImage::from_pixel(4, 4, clear)];
        trim_transparent_border(&mut empty);
        assert_eq!(empty[0].dimensions(), (4, 4));
    }

    #[test]
    fn coverage_is_the_visible_share_of_the_frame() {
        let clear = Rgba([0, 0, 0, 0]);
        let mut a = RgbaImage::from_pixel(2, 2, clear);
        a.put_pixel(0, 0, Rgba(RED));
        let mut b = a.clone();
        b.put_pixel(1, 1, Rgba(RED));
        let s = Sprite {
            frames: vec![a, b],
            delays: vec![SHORT_DELAY_AS; 2],
            source_size: (2, 2),
        };
        assert_eq!(s.coverage(), 0.375);
    }

    #[test]
    fn flip_mirrors_every_frame() {
        let mut img = RgbaImage::from_pixel(3, 1, Rgba(BLUE));
        img.put_pixel(0, 0, Rgba(RED));
        let s = Sprite::decode(&png(&img), true, Limits::DEFAULT).unwrap();
        assert_eq!(s.frames[0].get_pixel(2, 0).0, RED);
        assert_eq!(s.frames[0].get_pixel(0, 0).0, BLUE);
    }
}
