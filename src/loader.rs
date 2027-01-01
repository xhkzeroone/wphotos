//! Decoding photos on worker threads, and a small cache of the textures on the GPU.
//!
//! The photo being looked at is decoded first (the queue is last in, first out); the ones
//! next to it in the folder are decoded ahead, so ← / → feel instant. Photos larger than the
//! GPU's texture limit are scaled down for the screen (the info panel shows the real size).

use std::collections::HashMap;
use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, SystemTime};

use egui::{ColorImage, Context, TextureHandle, TextureOptions};
use image::{AnimationDecoder, DynamicImage, ImageDecoder};

use crate::meta::{self, Exif};

/// Animations bigger than this (all frames, RGBA) keep only the frames that fit.
const MAX_ANIM_BYTES: usize = 768 << 20;
/// Photos kept on the GPU besides those shown in a tab.
const KEEP: usize = 6;
const WORKERS: usize = 2;
const MAX_QUEUE: usize = 8;

pub struct Decoded {
    pub frames: Vec<(ColorImage, Duration)>,
    /// Size of the photo in pixels (after the EXIF orientation).
    pub size: [usize; 2],
    pub format: String,
    pub exif: Exif,
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn to_color(img: image::RgbaImage) -> ColorImage {
    let size = [img.width() as usize, img.height() as usize];
    ColorImage::from_rgba_unmultiplied(size, img.as_raw())
}

/// Scale down so that the longest side is at most `max` pixels.
fn fit(img: DynamicImage, max: u32) -> DynamicImage {
    if img.width().max(img.height()) <= max {
        return img;
    }
    img.resize(max, max, image::imageops::FilterType::Triangle)
}

fn frames_of<'a>(
    frames: image::Frames<'a>,
    max: u32,
) -> Result<(Vec<(ColorImage, Duration)>, [usize; 2]), String> {
    let mut out = vec![];
    let mut size = [0, 0];
    let mut bytes = 0;
    for f in frames {
        let f = f.map_err(err)?;
        let (n, d) = f.delay().numer_denom_ms();
        let ms = if d == 0 { 100 } else { n / d };
        // browsers play 0 / 10 ms frames at 100 ms
        let delay = Duration::from_millis(if ms <= 10 { 100 } else { ms as u64 });
        let buf = f.into_buffer();
        if out.is_empty() {
            size = [buf.width() as usize, buf.height() as usize];
        }
        let img = fit(DynamicImage::ImageRgba8(buf), max).to_rgba8();
        bytes += img.as_raw().len();
        if bytes > MAX_ANIM_BYTES && !out.is_empty() {
            break;
        }
        out.push((to_color(img), delay));
    }
    if out.is_empty() {
        return Err("no frames".into());
    }
    Ok((out, size))
}

fn decode_svg(path: &Path, max: u32) -> Result<Decoded, String> {
    // light-dark() colours (draw.io), system fonts with fontconfig's generic families, relative
    // images: as the file manager's preview (w11ui::imgload)
    let data = std::fs::read(path).map_err(err)?;
    let data = w11ui::imgload::svg_fix(&data);
    let opt = w11ui::imgload::svg_options(path, &data);
    let tree = resvg::usvg::Tree::from_data(&data, &opt).map_err(err)?;
    let s = tree.size();
    let long = s.width().max(s.height()).max(1.0);
    // sharp at a few times its size, within the texture limit
    let target = (long * 4.0).clamp(1024.0, 4096.0).min(max as f32);
    let scale = target / long;
    let (w, h) = (
        (s.width() * scale).ceil().max(1.0) as u32,
        (s.height() * scale).ceil().max(1.0) as u32,
    );
    let mut pm = resvg::tiny_skia::Pixmap::new(w, h).ok_or("bad size")?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale),
        &mut pm.as_mut(),
    );
    Ok(Decoded {
        frames: vec![(
            ColorImage::from_rgba_premultiplied([w as usize, h as usize], pm.data()),
            Duration::ZERO,
        )],
        size: [s.width().round() as usize, s.height().round() as usize],
        format: "SVG".into(),
        exif: Exif::default(),
    })
}

fn reader(path: &Path) -> Result<BufReader<File>, String> {
    File::open(path).map(BufReader::new).map_err(err)
}

/// The whole still photo at full size, turned by its EXIF orientation (for the edit mode).
pub fn decode_still(path: &Path) -> Result<image::RgbaImage, String> {
    let mut r = image::ImageReader::open(path)
        .map_err(err)?
        .with_guessed_format()
        .map_err(err)?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(4 << 30);
    r.limits(limits);
    let mut dec = r.into_decoder().map_err(err)?;
    let orientation = dec.orientation().ok();
    let mut img = DynamicImage::from_decoder(dec).map_err(err)?;
    if let Some(o) = orientation {
        img.apply_orientation(o);
    }
    Ok(img.to_rgba8())
}

/// Decode a photo for the screen: at most `max` pixels on its longest side.
pub fn decode(path: &Path, max: u32) -> Result<Decoded, String> {
    if crate::folder::is_svg(path) {
        return decode_svg(path, max);
    }
    let mut r = image::ImageReader::open(path)
        .map_err(err)?
        .with_guessed_format()
        .map_err(err)?;
    let fmt = r.format().ok_or_else(|| tr!("err.format"))?;
    let format = fmt.extensions_str().first().unwrap_or(&"?").to_uppercase();
    let format = if format == "JPG" {
        "JPEG".into()
    } else {
        format
    };
    let exif = meta::read_exif(path);
    // animations
    let anim = match fmt {
        image::ImageFormat::Gif => {
            let d = image::codecs::gif::GifDecoder::new(reader(path)?).map_err(err)?;
            Some(frames_of(d.into_frames(), max)?)
        }
        image::ImageFormat::WebP => {
            let d = image::codecs::webp::WebPDecoder::new(reader(path)?).map_err(err)?;
            if d.has_animation() {
                Some(frames_of(d.into_frames(), max)?)
            } else {
                None
            }
        }
        image::ImageFormat::Png => {
            let d = image::codecs::png::PngDecoder::new(reader(path)?).map_err(err)?;
            if d.is_apng().unwrap_or(false) {
                Some(frames_of(d.apng().map_err(err)?.into_frames(), max)?)
            } else {
                None
            }
        }
        _ => None,
    };
    if let Some((frames, size)) = anim {
        return Ok(Decoded {
            frames,
            size,
            format,
            exif,
        });
    }
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(4 << 30);
    r.limits(limits);
    let mut dec = r.into_decoder().map_err(err)?;
    let orientation = dec.orientation().ok();
    let mut img = DynamicImage::from_decoder(dec).map_err(err)?;
    if let Some(o) = orientation {
        img.apply_orientation(o);
    }
    let size = [img.width() as usize, img.height() as usize];
    let img = fit(img, max).to_rgba8();
    Ok(Decoded {
        frames: vec![(to_color(img), Duration::ZERO)],
        size,
        format,
        exif,
    })
}

// ---------------------------------------------------------------------------------------------

/// A photo ready to be drawn.
pub struct Pic {
    pub frames: Vec<(TextureHandle, Duration)>,
    pub size: [usize; 2],
    pub format: String,
    pub exif: Exif,
}

impl Pic {
    pub fn animated(&self) -> bool {
        self.frames.len() > 1
    }
}

pub enum Slot {
    Loading,
    Ready(Arc<Pic>),
    Failed(String),
}

struct Entry {
    slot: Slot,
    used: u64,
    mtime: Option<SystemTime>,
}

#[derive(Default)]
struct Queue {
    jobs: Vec<PathBuf>,
    done: Vec<(PathBuf, Result<Decoded, String>)>,
    /// Jobs dropped because the queue was full: asked again when needed.
    dropped: Vec<PathBuf>,
}

pub struct Cache {
    entries: HashMap<PathBuf, Entry>,
    queue: Arc<(Mutex<Queue>, Condvar)>,
    tick: u64,
}

fn mtime(p: &Path) -> Option<SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

impl Cache {
    pub fn new(ctx: &Context) -> Cache {
        let queue: Arc<(Mutex<Queue>, Condvar)> = Arc::default();
        let max = (ctx.input(|i| i.max_texture_side) as u32).clamp(2048, 16384);
        for _ in 0..WORKERS {
            let q = queue.clone();
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                loop {
                    let job = {
                        let (m, cv) = &*q;
                        let mut g = m.lock().unwrap();
                        loop {
                            if let Some(j) = g.jobs.pop() {
                                break j;
                            }
                            g = cv.wait(g).unwrap();
                        }
                    };
                    let r = decode(&job, max);
                    q.0.lock().unwrap().done.push((job, r));
                    ctx.request_repaint();
                }
            });
        }
        Cache {
            entries: HashMap::new(),
            queue,
            tick: 0,
        }
    }

    fn request(&mut self, p: &Path) {
        let (m, cv) = &*self.queue;
        let mut q = m.lock().unwrap();
        q.jobs.retain(|j| j != p);
        q.jobs.push(p.to_path_buf());
        if q.jobs.len() > MAX_QUEUE {
            let j = q.jobs.remove(0);
            q.dropped.push(j);
        }
        cv.notify_one();
    }

    /// The photo at `p`; starts decoding it if needed.
    pub fn get(&mut self, p: &Path) -> &Slot {
        self.tick += 1;
        let tick = self.tick;
        if !self.entries.contains_key(p) {
            self.request(p);
            self.entries.insert(
                p.to_path_buf(),
                Entry {
                    slot: Slot::Loading,
                    used: tick,
                    mtime: mtime(p),
                },
            );
        }
        let e = self.entries.get_mut(p).unwrap();
        e.used = tick;
        &e.slot
    }

    /// Decode ahead (does nothing if it is there or on its way).
    pub fn prefetch(&mut self, p: &Path) {
        if !self.entries.contains_key(p) {
            let _ = self.get(p);
        }
    }

    /// Drop a photo (deleted or changed on disk).
    pub fn forget(&mut self, p: &Path) {
        self.entries.remove(p);
    }

    /// Was the file changed since it was decoded?
    pub fn changed(&self, p: &Path) -> bool {
        self.entries
            .get(p)
            .is_some_and(|e| !matches!(e.slot, Slot::Loading) && e.mtime != mtime(p))
    }

    /// Take finished jobs: upload them to the GPU. `shown`: photos open in tabs (kept).
    pub fn poll(&mut self, ctx: &Context, shown: &[&Path]) {
        let (done, dropped) = {
            let mut q = self.queue.0.lock().unwrap();
            (std::mem::take(&mut q.done), std::mem::take(&mut q.dropped))
        };
        for p in dropped {
            if matches!(self.entries.get(&p).map(|e| &e.slot), Some(Slot::Loading)) {
                self.entries.remove(&p);
            }
        }
        for (p, r) in done {
            let Some(e) = self.entries.get_mut(&p) else {
                continue;
            };
            e.slot = match r {
                Ok(d) => {
                    let opts = TextureOptions {
                        mipmap_mode: Some(egui::TextureFilter::Linear),
                        ..TextureOptions::LINEAR
                    };
                    let name = p.to_string_lossy();
                    let frames = d
                        .frames
                        .into_iter()
                        .enumerate()
                        .map(|(i, (img, delay))| {
                            (ctx.load_texture(format!("{name}#{i}"), img, opts), delay)
                        })
                        .collect();
                    Slot::Ready(Arc::new(Pic {
                        frames,
                        size: d.size,
                        format: d.format,
                        exif: d.exif,
                    }))
                }
                Err(e) => Slot::Failed(e),
            };
        }
        // keep the photos in tabs and the few used last
        if self.entries.len() > KEEP + shown.len() {
            let mut v: Vec<(u64, PathBuf)> = self
                .entries
                .iter()
                .filter(|(p, _)| !shown.contains(&p.as_path()))
                .map(|(p, e)| (e.used, p.clone()))
                .collect();
            v.sort();
            let n = v.len().saturating_sub(KEEP);
            for (_, p) in v.into_iter().take(n) {
                self.entries.remove(&p);
            }
        }
    }
}

#[cfg(test)]
mod svg_tests {
    /// Text in an SVG is drawn (system fonts, generic family from fontconfig) and a draw.io
    /// light-dark() background is the light colour, not transparent.
    #[test]
    fn svg_text_and_light_dark() {
        let dir = std::env::temp_dir().join(format!("wphotos-svg-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("t.svg");
        std::fs::write(
            &p,
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="400" height="100"><rect width="100%" height="100%" style="fill: light-dark(rgb(0, 0, 255), rgb(0, 0, 0));"/><text x="10" y="70" font-family="sans-serif" font-size="60" fill="#ff0000">Xin chào</text></svg>"##,
        )
        .unwrap();
        let d = super::decode(&p, 800).unwrap();
        let px = d.frames[0].0.pixels();
        let red = px
            .iter()
            .filter(|c| c.r() > 200 && c.g() < 80 && c.b() < 80)
            .count();
        let blue = px.iter().filter(|c| c.b() > 200 && c.r() < 80).count();
        assert!(red > 500, "{red} red");
        assert!(blue > px.len() / 2, "{blue} blue of {}", px.len());
        let _ = std::fs::remove_dir_all(dir);
    }
}
