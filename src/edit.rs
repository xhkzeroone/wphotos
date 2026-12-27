//! Edit mode, as in the Photos app of Windows 11: crop and rotate, adjustments, filters.
//!
//! The photo is edited on a copy scaled for the screen; saving does the same to the whole
//! photo on a thread and writes it, over the file or as a copy next to it.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

use egui::{
    Align, Color32, CursorIcon, Key, Modifiers, Rect, RichText, Sense, Stroke, Ui, pos2, vec2,
};
use image::{DynamicImage, RgbaImage};

use crate::draw::{self, PIcon};

/// Longest side of the copy edited on screen.
const PREVIEW: u32 = 1600;
/// Longest side of the filter thumbnails.
const THUMB: u32 = 132;
/// Smallest crop, as a part of the photo.
const MIN_CROP: f32 = 0.03;

// --- What the edit does ------------------------------------------------------------------------

/// Sliders of "Adjustment", each from -100 to 100 (0: unchanged).
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Adjust {
    pub brightness: f32,
    pub exposure: f32,
    pub contrast: f32,
    pub highlights: f32,
    pub shadows: f32,
    pub vignette: f32,
    pub saturation: f32,
    pub warmth: f32,
    pub tint: f32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Filter {
    #[default]
    Original,
    Vivid,
    Punch,
    Warm,
    Cool,
    Fade,
    Vintage,
    Mono,
    Noir,
    Sepia,
}

const FILTERS: [Filter; 10] = [
    Filter::Original,
    Filter::Vivid,
    Filter::Punch,
    Filter::Warm,
    Filter::Cool,
    Filter::Fade,
    Filter::Vintage,
    Filter::Mono,
    Filter::Noir,
    Filter::Sepia,
];

impl Filter {
    fn label(self) -> String {
        match self {
            Filter::Original => tr!("edit.f_original"),
            Filter::Vivid => tr!("edit.f_vivid"),
            Filter::Punch => tr!("edit.f_punch"),
            Filter::Warm => tr!("edit.f_warm"),
            Filter::Cool => tr!("edit.f_cool"),
            Filter::Fade => tr!("edit.f_fade"),
            Filter::Vintage => tr!("edit.f_vintage"),
            Filter::Mono => tr!("edit.f_mono"),
            Filter::Noir => tr!("edit.f_noir"),
            Filter::Sepia => tr!("edit.f_sepia"),
        }
    }
}

/// The whole edit: applied in this order to the photo (as turned by its EXIF orientation).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Params {
    /// Quarter turns clockwise, then the flips (as seen on screen).
    pub rot: u8,
    pub flip_h: bool,
    pub flip_v: bool,
    /// Part kept, from 0 to 1 of the turned photo.
    pub crop: Rect,
    pub adjust: Adjust,
    pub filter: Filter,
    /// 0 to 100.
    pub strength: f32,
}

impl Default for Params {
    fn default() -> Self {
        Params {
            rot: 0,
            flip_h: false,
            flip_v: false,
            crop: Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            adjust: Adjust::default(),
            filter: Filter::Original,
            strength: 100.0,
        }
    }
}

impl Params {
    fn full_crop(&self) -> bool {
        self.crop == Params::default().crop
    }
    /// The same without the crop (what the Crop tool shows under its frame).
    fn uncropped(&self) -> Params {
        Params {
            crop: Params::default().crop,
            ..*self
        }
    }
    /// The same without the filter (the thumbnails of the filters start from it).
    fn unfiltered(&self) -> Params {
        Params {
            filter: Filter::Original,
            strength: 100.0,
            ..*self
        }
    }
}

// --- The processing ----------------------------------------------------------------------------

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn to_linear(x: f32) -> f32 {
    if x <= 0.04045 {
        x / 12.92
    } else {
        ((x + 0.055) / 1.055).powf(2.4)
    }
}

fn to_srgb(x: f32) -> f32 {
    if x <= 0.0031308 {
        x * 12.92
    } else {
        1.055 * x.powf(1.0 / 2.4) - 0.055
    }
}

/// Curve of the light sliders, the same for the three channels.
fn tone_curve(a: &Adjust) -> [f32; 256] {
    let mut lut = [0.0; 256];
    for (i, out) in lut.iter_mut().enumerate() {
        let mut x = i as f32 / 255.0;
        if a.exposure != 0.0 {
            // in linear light: ±1.5 stops
            x = to_srgb((to_linear(x) * 2f32.powf(a.exposure / 100.0 * 1.5)).min(1.0));
        }
        if a.brightness != 0.0 {
            // a gamma: the mid tones move, black and white stay
            x = x.powf(2f32.powf(-a.brightness / 100.0 * 0.8));
        }
        if a.contrast != 0.0 {
            let k = if a.contrast > 0.0 {
                1.0 + a.contrast / 100.0
            } else {
                1.0 + a.contrast / 100.0 * 0.7
            };
            x = (x - 0.5) * k + 0.5;
        }
        x += a.highlights / 100.0 * 0.25 * smoothstep(0.5, 1.0, x);
        x += a.shadows / 100.0 * 0.25 * (1.0 - smoothstep(0.0, 0.5, x));
        *out = x.clamp(0.0, 1.0);
    }
    lut
}

fn luma(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

fn saturate(c: [f32; 3], k: f32) -> [f32; 3] {
    let l = luma(c);
    c.map(|x| l + (x - l) * k)
}

fn contrast(c: [f32; 3], k: f32) -> [f32; 3] {
    c.map(|x| (x - 0.5) * k + 0.5)
}

fn sepia(c: [f32; 3]) -> [f32; 3] {
    let [r, g, b] = c;
    [
        0.393 * r + 0.769 * g + 0.189 * b,
        0.349 * r + 0.686 * g + 0.168 * b,
        0.272 * r + 0.534 * g + 0.131 * b,
    ]
}

fn filtered(f: Filter, c: [f32; 3]) -> [f32; 3] {
    match f {
        Filter::Original => c,
        Filter::Vivid => contrast(saturate(c, 1.4), 1.08),
        Filter::Punch => saturate(contrast(c, 1.25), 1.25),
        Filter::Warm => [c[0] * 1.08 + 0.02, c[1] * 1.02, c[2] * 0.88],
        Filter::Cool => [c[0] * 0.90, c[1], c[2] * 1.10 + 0.02],
        Filter::Fade => saturate(c.map(|x| x * 0.82 + 0.10), 0.75),
        Filter::Vintage => {
            let s = sepia(c);
            let m = [0, 1, 2].map(|i| c[i] + (s[i] - c[i]) * 0.45);
            m.map(|x| x * 0.88 + 0.06)
        }
        Filter::Mono => [luma(c); 3],
        Filter::Noir => contrast([luma(c); 3], 1.45),
        Filter::Sepia => sepia(c),
    }
}

/// Light, colour, filter and vignette, on all cores.
fn colour(img: &mut RgbaImage, a: &Adjust, f: Filter, strength: f32) {
    let filter = f != Filter::Original && strength > 0.0;
    if *a == Adjust::default() && !filter {
        return;
    }
    let lut = tone_curve(a);
    let (w, h) = (img.width() as usize, img.height() as usize);
    if w == 0 || h == 0 {
        return;
    }
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .min(16);
    let rows = h.div_ceil(threads).max(1);
    let (warm, tint, sat) = (a.warmth / 100.0, a.tint / 100.0, 1.0 + a.saturation / 100.0);
    let (vig, s) = (a.vignette / 100.0, strength / 100.0);
    let img: &mut [u8] = img;
    std::thread::scope(|sc| {
        for (k, chunk) in img.chunks_mut(rows * w * 4).enumerate() {
            let lut = &lut;
            sc.spawn(move || {
                for (j, px) in chunk.chunks_exact_mut(4).enumerate() {
                    let mut c = [
                        lut[px[0] as usize],
                        lut[px[1] as usize],
                        lut[px[2] as usize],
                    ];
                    if warm != 0.0 {
                        c[0] *= 1.0 + warm * 0.12;
                        c[2] *= 1.0 - warm * 0.12;
                    }
                    if tint != 0.0 {
                        // +: magenta, -: green
                        c[1] *= 1.0 - tint * 0.10;
                        c[0] *= 1.0 + tint * 0.04;
                        c[2] *= 1.0 + tint * 0.04;
                    }
                    if sat != 1.0 {
                        c = saturate(c, sat);
                    }
                    if filter {
                        let t = filtered(f, c);
                        c = [0, 1, 2].map(|i| c[i] + (t[i] - c[i]) * s);
                    }
                    if vig != 0.0 {
                        let (x, y) = (j % w, k * rows + j / w);
                        let dx = (x as f32 + 0.5) / w as f32 * 2.0 - 1.0;
                        let dy = (y as f32 + 0.5) / h as f32 * 2.0 - 1.0;
                        let m = smoothstep(0.3, 1.0, ((dx * dx + dy * dy) / 2.0).sqrt());
                        if vig > 0.0 {
                            let k = 1.0 - vig * 0.75 * m;
                            c = c.map(|x| x * k);
                        } else {
                            c = c.map(|x| x + (1.0 - x) * -vig * 0.6 * m);
                        }
                    }
                    for i in 0..3 {
                        px[i] = (c[i].clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                    }
                }
            });
        }
    });
}

fn orient(img: &RgbaImage, p: &Params) -> RgbaImage {
    use image::imageops as o;
    let mut out = match p.rot % 4 {
        1 => o::rotate90(img),
        2 => o::rotate180(img),
        3 => o::rotate270(img),
        _ => img.clone(),
    };
    if p.flip_h {
        o::flip_horizontal_in_place(&mut out);
    }
    if p.flip_v {
        o::flip_vertical_in_place(&mut out);
    }
    out
}

/// Pixels kept by `crop` in a photo of `w` × `h`: x, y, width, height.
fn crop_px(w: u32, h: u32, c: Rect) -> (u32, u32, u32, u32) {
    let x0 = ((c.min.x.clamp(0.0, 1.0) * w as f32).round() as u32).min(w.saturating_sub(1));
    let y0 = ((c.min.y.clamp(0.0, 1.0) * h as f32).round() as u32).min(h.saturating_sub(1));
    let x1 = ((c.max.x.clamp(0.0, 1.0) * w as f32).round() as u32).clamp(x0 + 1, w.max(1));
    let y1 = ((c.max.y.clamp(0.0, 1.0) * h as f32).round() as u32).clamp(y0 + 1, h.max(1));
    (x0, y0, x1 - x0, y1 - y0)
}

/// The edited photo.
pub fn render(src: &RgbaImage, p: &Params) -> RgbaImage {
    let mut img = orient(src, p);
    if !p.full_crop() {
        let (x, y, w, h) = crop_px(img.width(), img.height(), p.crop);
        img = image::imageops::crop_imm(&img, x, y, w, h).to_image();
    }
    colour(&mut img, &p.adjust, p.filter, p.strength);
    img
}

fn shrink(img: &RgbaImage, max: u32) -> RgbaImage {
    if img.width().max(img.height()) <= max {
        return img.clone();
    }
    DynamicImage::ImageRgba8(img.clone())
        .resize(max, max, image::imageops::FilterType::Triangle)
        .to_rgba8()
}

// --- Saving ------------------------------------------------------------------------------------

/// Can the edit mode write this kind of file?
pub fn can_save(p: &Path) -> bool {
    use image::ImageFormat as F;
    matches!(
        F::from_path(p),
        Ok(F::Png | F::Jpeg | F::Bmp | F::Tiff | F::WebP | F::Gif | F::Ico)
    )
}

/// `photo.jpg` -> `photo (edited).jpg`, `photo (edited 2).jpg`, … (one not taken yet).
pub fn copy_name(p: &Path) -> PathBuf {
    let stem = p
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let ext = p
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    let word = tr!("edit.copy_suffix");
    (1..)
        .map(|n| {
            let name = if n == 1 {
                format!("{stem} ({word}){ext}")
            } else {
                format!("{stem} ({word} {n}){ext}")
            };
            p.with_file_name(name)
        })
        .find(|c| !c.exists())
        .unwrap()
}

/// Write `img` to `dest` (format from its extension) through a file next to it, keeping the
/// permissions of `like`.
fn write(img: RgbaImage, dest: &Path, like: &Path) -> Result<(), String> {
    use std::io::Write;
    let fmt = image::ImageFormat::from_path(dest).map_err(|e| e.to_string())?;
    let name = dest
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let tmp = dest.with_file_name(format!(".{name}.wphotos-tmp"));
    let res = (|| -> Result<(), String> {
        let f = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
        let mut w = std::io::BufWriter::new(f);
        let img = DynamicImage::ImageRgba8(img);
        match fmt {
            image::ImageFormat::Jpeg => {
                image::codecs::jpeg::JpegEncoder::new_with_quality(&mut w, 92)
                    .encode_image(&img.to_rgb8())
                    .map_err(|e| e.to_string())?
            }
            _ => img.write_to(&mut w, fmt).map_err(|e| e.to_string())?,
        }
        w.flush().map_err(|e| e.to_string())?;
        if let Ok(m) = std::fs::metadata(like) {
            let _ = std::fs::set_permissions(&tmp, m.permissions());
        }
        std::fs::rename(&tmp, dest).map_err(|e| e.to_string())
    })();
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

// --- The editor --------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool {
    Crop,
    Adjust,
    Filter,
}

/// Aspect ratios of the crop: label and width / height (0: free, -1: the photo's).
const ASPECTS: [(&str, f32); 9] = [
    ("free", 0.0),
    ("original", -1.0),
    ("1:1", 1.0),
    ("4:3", 4.0 / 3.0),
    ("3:4", 3.0 / 4.0),
    ("3:2", 1.5),
    ("2:3", 2.0 / 3.0),
    ("16:9", 16.0 / 9.0),
    ("9:16", 9.0 / 16.0),
];

/// What a drag on the crop frame moves: the left (-1) or right (1) side, the top (-1) or
/// bottom (1); both 0: the whole frame.
#[derive(Clone, Copy)]
struct Grab {
    sx: i8,
    sy: i8,
    start: Rect,
    from: egui::Pos2,
}

pub enum Out {
    None,
    Close,
    Saved { path: PathBuf, copy: bool },
    Failed(String),
}

type Job = Receiver<(Params, RgbaImage)>;

pub struct Editor {
    pub path: PathBuf,
    tool: Tool,
    p: Params,
    /// Last state put on the undo list.
    committed: Params,
    undo: Vec<Params>,
    redo: Vec<Params>,
    /// The photo scaled for the screen, turned by its EXIF orientation.
    src: Option<Arc<RgbaImage>>,
    /// Size of the whole photo (after its EXIF orientation).
    full: Option<(u32, u32)>,
    load: Option<Receiver<Result<(RgbaImage, (u32, u32)), String>>>,
    failed: Option<String>,
    /// Texture of what is shown, and the edit it shows.
    tex: Option<(Params, egui::TextureHandle)>,
    job: Option<Job>,
    thumbs: Option<(Params, Vec<egui::TextureHandle>)>,
    aspect: usize,
    grab: Option<Grab>,
    saving: Option<(bool, Receiver<Result<PathBuf, String>>)>,
    ask_close: bool,
}

impl Editor {
    pub fn new(ctx: &egui::Context, path: &Path) -> Editor {
        let (tx, rx) = channel();
        let p = path.to_path_buf();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let r = crate::loader::decode_still(&p).map(|img| {
                let full = img.dimensions();
                (shrink(&img, PREVIEW), full)
            });
            let _ = tx.send(r);
            ctx.request_repaint();
        });
        Editor {
            path: path.to_path_buf(),
            tool: Tool::Crop,
            p: Params::default(),
            committed: Params::default(),
            undo: vec![],
            redo: vec![],
            src: None,
            full: None,
            load: Some(rx),
            failed: None,
            tex: None,
            job: None,
            thumbs: None,
            aspect: 0,
            grab: None,
            saving: None,
            ask_close: false,
        }
    }

    pub fn changed(&self) -> bool {
        self.p != Params::default()
    }

    /// Size of the photo after its turns, in pixels of the copy on screen.
    fn turned(&self) -> Option<(f32, f32)> {
        let s = self.src.as_ref()?;
        let (w, h) = (s.width() as f32, s.height() as f32);
        Some(if self.p.rot % 2 == 1 { (h, w) } else { (w, h) })
    }

    fn commit(&mut self) {
        if self.p != self.committed {
            self.undo.push(self.committed);
            self.redo.clear();
            self.committed = self.p;
        }
    }

    fn undo(&mut self) {
        self.commit();
        if let Some(q) = self.undo.pop() {
            self.redo.push(self.p);
            self.p = q;
            self.committed = q;
        }
    }

    fn redo(&mut self) {
        self.commit();
        if let Some(q) = self.redo.pop() {
            self.undo.push(self.p);
            self.p = q;
            self.committed = q;
        }
    }

    fn rotate(&mut self, cw: bool) {
        let c = self.p.crop;
        // a turn of the flipped photo is the turned photo flipped the other way
        std::mem::swap(&mut self.p.flip_h, &mut self.p.flip_v);
        if cw {
            self.p.rot = (self.p.rot + 1) % 4;
            self.p.crop =
                Rect::from_min_max(pos2(1.0 - c.max.y, c.min.x), pos2(1.0 - c.min.y, c.max.x));
        } else {
            self.p.rot = (self.p.rot + 3) % 4;
            self.p.crop =
                Rect::from_min_max(pos2(c.min.y, 1.0 - c.max.x), pos2(c.max.y, 1.0 - c.min.x));
        }
        if self.aspect >= 2 {
            self.apply_aspect();
        }
    }

    fn flip(&mut self, horizontal: bool) {
        let c = self.p.crop;
        if horizontal {
            self.p.flip_h = !self.p.flip_h;
            self.p.crop =
                Rect::from_min_max(pos2(1.0 - c.max.x, c.min.y), pos2(1.0 - c.min.x, c.max.y));
        } else {
            self.p.flip_v = !self.p.flip_v;
            self.p.crop =
                Rect::from_min_max(pos2(c.min.x, 1.0 - c.max.y), pos2(c.max.x, 1.0 - c.min.y));
        }
    }

    /// Width / height wanted for the crop, in pixels (`None`: free).
    fn ratio(&self) -> Option<f32> {
        match ASPECTS[self.aspect].1 {
            0.0 => None,
            r if r < 0.0 => {
                // the photo's own ratio (as loaded, before the turns)
                let s = self.src.as_ref()?;
                let r = s.width() as f32 / s.height() as f32;
                Some(if self.p.rot % 2 == 1 { 1.0 / r } else { r })
            }
            r => Some(r),
        }
    }

    /// The largest frame of the ratio, centred where the frame is.
    fn apply_aspect(&mut self) {
        let (Some(r), Some((w, h))) = (self.ratio(), self.turned()) else {
            return;
        };
        // part of the photo: width cw, height ch, with cw * w / (ch * h) = r
        let (mut cw, mut ch) = (1.0, w / (r * h));
        if ch > 1.0 {
            ch = 1.0;
            cw = r * h / w;
        }
        let c = self.p.crop.center();
        let x = (c.x - cw / 2.0).clamp(0.0, 1.0 - cw);
        let y = (c.y - ch / 2.0).clamp(0.0, 1.0 - ch);
        self.p.crop = Rect::from_min_size(pos2(x, y), vec2(cw, ch));
    }

    /// Keyboard of the edit mode (instead of the viewer's).
    pub fn keys(&mut self, ctx: &egui::Context) -> Out {
        let c = Modifiers::COMMAND;
        let cs = Modifiers::COMMAND | Modifiers::SHIFT;
        let (mut undo, mut redo, mut save, mut copy, mut esc) = (false, false, false, false, false);
        ctx.input_mut(|i| {
            redo = i.consume_key(cs, Key::Z) || i.consume_key(c, Key::Y);
            undo = i.consume_key(c, Key::Z);
            copy = i.consume_key(cs, Key::S);
            save = i.consume_key(c, Key::S);
            esc = i.consume_key(Modifiers::NONE, Key::Escape);
        });
        if self.saving.is_some() {
            return Out::None;
        }
        if undo {
            self.undo();
        }
        if redo {
            self.redo();
        }
        if save || copy {
            self.start_save(ctx, copy);
        }
        if esc {
            return self.close();
        }
        Out::None
    }

    fn close(&mut self) -> Out {
        if self.changed() {
            self.ask_close = true;
            Out::None
        } else {
            Out::Close
        }
    }

    fn start_save(&mut self, ctx: &egui::Context, copy: bool) {
        if self.saving.is_some() || self.src.is_none() || (!copy && !self.changed()) {
            return;
        }
        self.ask_close = false;
        let (tx, rx) = channel();
        let (path, p, ctx) = (self.path.clone(), self.p, ctx.clone());
        std::thread::spawn(move || {
            let r = (|| {
                let full = crate::loader::decode_still(&path)?;
                let img = render(&full, &p);
                drop(full);
                let dest = if copy { copy_name(&path) } else { path.clone() };
                write(img, &dest, &path)?;
                Ok(dest)
            })();
            let _ = tx.send(r);
            ctx.request_repaint();
        });
        self.saving = Some((copy, rx));
    }

    /// The edit to show, and whether it is ready.
    fn wanted(&self) -> Params {
        if self.tool == Tool::Crop {
            self.p.uncropped()
        } else {
            self.p
        }
    }

    fn poll(&mut self, ctx: &egui::Context) -> Out {
        if let Some(rx) = &self.load {
            match rx.try_recv() {
                Ok(Ok((img, full))) => {
                    self.src = Some(Arc::new(img));
                    self.full = Some(full);
                    self.load = None;
                }
                Ok(Err(e)) => {
                    self.failed = Some(e);
                    self.load = None;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.load = None,
                Err(_) => {}
            }
        }
        if let Some((copy, rx)) = &self.saving {
            let copy = *copy;
            match rx.try_recv() {
                Ok(Ok(path)) => {
                    self.saving = None;
                    return Out::Saved { path, copy };
                }
                Ok(Err(e)) => {
                    self.saving = None;
                    return Out::Failed(e);
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.saving = None,
                Err(_) => {}
            }
        }
        // the picture on screen: one render at a time, the latest edit when it ends
        if let Some(rx) = &self.job {
            if let Ok((p, img)) = rx.try_recv() {
                let size = [img.width() as usize, img.height() as usize];
                let ci = egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw());
                let opts = egui::TextureOptions {
                    mipmap_mode: Some(egui::TextureFilter::Linear),
                    ..egui::TextureOptions::LINEAR
                };
                match &mut self.tex {
                    Some((q, t)) => {
                        t.set(ci, opts);
                        *q = p;
                    }
                    None => self.tex = Some((p, ctx.load_texture("wphotos-edit", ci, opts))),
                }
                self.job = None;
            }
        }
        let want = self.wanted();
        if self.job.is_none() && self.tex.as_ref().is_none_or(|(q, _)| *q != want) {
            if let Some(src) = self.src.clone() {
                let (tx, rx) = channel();
                let ctx = ctx.clone();
                std::thread::spawn(move || {
                    let _ = tx.send((want, render(&src, &want)));
                    ctx.request_repaint();
                });
                self.job = Some(rx);
            }
        }
        Out::None
    }

    pub fn ui(&mut self, ui: &mut Ui, bg: Color32) -> Out {
        let ctx = ui.ctx().clone();
        let mut out = self.poll(&ctx);
        let busy = self.saving.is_some();
        self.tool_bar(ui, busy, &mut out);
        egui::Panel::right("edit_panel")
            .resizable(false)
            .exact_size(300.0)
            .frame(
                egui::Frame::new()
                    .fill(ui.visuals().panel_fill)
                    .inner_margin(egui::Margin {
                        left: 16,
                        right: 14,
                        top: 14,
                        bottom: 10,
                    }),
            )
            .show(ui, |ui| {
                ui.add_enabled_ui(!busy && self.src.is_some(), |ui| {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        // room for the scroll bar, which floats over the right edge
                        egui::Frame::new()
                            .inner_margin(egui::Margin {
                                right: 12,
                                ..Default::default()
                            })
                            .show(ui, |ui| match self.tool {
                                Tool::Crop => self.crop_panel(ui),
                                Tool::Adjust => self.adjust_panel(ui),
                                Tool::Filter => self.filter_panel(ui),
                            });
                    });
                });
            });
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(bg))
            .show(ui, |ui| self.canvas(ui, busy));
        if !ctx.input(|i| i.pointer.any_down()) {
            self.commit();
        }
        if let Some(o) = self.close_dialog(&ctx) {
            out = o;
        }
        out
    }

    fn tool_bar(&mut self, ui: &mut Ui, busy: bool, out: &mut Out) {
        let ctx = ui.ctx().clone();
        egui::Panel::top("edit_bar")
            .frame(
                egui::Frame::new()
                    .fill(ui.visuals().panel_fill)
                    .inner_margin(egui::Margin {
                        left: 8,
                        right: 8,
                        top: 4,
                        bottom: 4,
                    }),
            )
            .show_separator_line(true)
            .show(ui, |ui| {
                ui.add_enabled_ui(!busy, |ui| {
                    let full = ui.available_rect_before_wrap();
                    ui.horizontal(|ui| {
                        ui.set_min_height(32.0);
                        ui.spacing_mut().item_spacing.x = 2.0;
                        ui.add_enabled_ui(
                            !self.undo.is_empty() || self.p != self.committed,
                            |ui| {
                                if draw::button(
                                    ui,
                                    PIcon::Undo,
                                    &format!("{} (Ctrl+Z)", tr!("edit.undo")),
                                    false,
                                )
                                .clicked()
                                {
                                    self.undo();
                                }
                            },
                        );
                        ui.add_enabled_ui(!self.redo.is_empty(), |ui| {
                            if draw::button(
                                ui,
                                PIcon::Redo,
                                &format!("{} (Ctrl+Y)", tr!("edit.redo")),
                                false,
                            )
                            .clicked()
                            {
                                self.redo();
                            }
                        });
                        ui.add_space(6.0);
                        ui.add_enabled_ui(self.changed(), |ui| {
                            if ui.button(tr!("edit.reset")).clicked() {
                                self.p = Params::default();
                                self.aspect = 0;
                            }
                        });
                        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            if draw::button(
                                ui,
                                PIcon::W(w11ui::icons::Icon::Close),
                                &format!("{} (Esc)", tr!("edit.close")),
                                false,
                            )
                            .clicked()
                            {
                                *out = self.close();
                            }
                            let accent = w11ui::style::accent(ui.visuals());
                            let ready = self.src.is_some();
                            ui.add_enabled_ui(ready && self.changed(), |ui| {
                                let b = egui::Button::new(
                                    RichText::new(tr!("edit.save_copy")).color(Color32::WHITE),
                                )
                                .fill(accent)
                                .min_size(vec2(0.0, 28.0));
                                if ui.add(b).on_hover_text("Ctrl+Shift+S").clicked() {
                                    self.start_save(&ctx, true);
                                }
                                if ui
                                    .add(
                                        egui::Button::new(tr!("edit.save"))
                                            .min_size(vec2(0.0, 28.0)),
                                    )
                                    .on_hover_text("Ctrl+S")
                                    .clicked()
                                {
                                    self.start_save(&ctx, false);
                                }
                            });
                        });
                    });
                    // the three tools, in the middle of the bar
                    let tools = [
                        (Tool::Crop, PIcon::Crop, tr!("edit.crop")),
                        (Tool::Adjust, PIcon::Adjust, tr!("edit.adjust")),
                        (Tool::Filter, PIcon::Filter, tr!("edit.filter")),
                    ];
                    let font = egui::FontId::proportional(13.5);
                    let widths: Vec<f32> = tools
                        .iter()
                        .map(|(_, _, l)| {
                            ui.painter()
                                .layout_no_wrap(l.clone(), font.clone(), Color32::WHITE)
                                .size()
                                .x
                                + 50.0
                        })
                        .collect();
                    let total: f32 = widths.iter().sum::<f32>() + 8.0 * 2.0;
                    let mut x = full.center().x - total / 2.0;
                    let y = full.center().y;
                    for ((tool, icon, label), w) in tools.iter().zip(widths) {
                        let r = Rect::from_min_size(pos2(x, y - 16.0), vec2(w, 32.0));
                        x += w + 8.0;
                        let resp = ui.interact(
                            r,
                            ui.scope_id().with(("edit_tool", label)),
                            Sense::click(),
                        );
                        let v = ui.visuals();
                        let on = self.tool == *tool;
                        if on {
                            ui.painter()
                                .rect_filled(r, 5.0, v.widgets.hovered.weak_bg_fill);
                            let a = w11ui::style::accent(v);
                            ui.painter().line_segment(
                                [
                                    pos2(r.center().x - 9.0, r.bottom() - 2.0),
                                    pos2(r.center().x + 9.0, r.bottom() - 2.0),
                                ],
                                Stroke::new(3.0, a),
                            );
                        } else if resp.hovered() {
                            ui.painter().rect_filled(
                                r,
                                5.0,
                                v.widgets.hovered.weak_bg_fill.gamma_multiply(0.7),
                            );
                        }
                        let ir = Rect::from_center_size(
                            pos2(r.left() + 20.0, r.center().y),
                            vec2(16.0, 16.0),
                        );
                        draw::paint_color(ui.painter(), ir, *icon, v.text_color(), v.dark_mode);
                        ui.painter().text(
                            pos2(r.left() + 36.0, r.center().y),
                            egui::Align2::LEFT_CENTER,
                            label,
                            font.clone(),
                            v.text_color(),
                        );
                        if resp.clicked() {
                            self.tool = *tool;
                        }
                    }
                });
            });
    }

    fn heading(ui: &mut Ui, s: String) {
        ui.label(RichText::new(s).size(14.5).strong());
        ui.add_space(6.0);
    }

    fn crop_panel(&mut self, ui: &mut Ui) {
        Self::heading(ui, tr!("edit.crop"));
        ui.label(tr!("edit.aspect"));
        let label = |i: usize| match ASPECTS[i].0 {
            "free" => tr!("edit.free"),
            "original" => tr!("edit.original"),
            s => s.to_string(),
        };
        let mut a = self.aspect;
        egui::ComboBox::from_id_salt("edit_aspect")
            .width(ui.available_width())
            .selected_text(label(a))
            .show_ui(ui, |ui| {
                for i in 0..ASPECTS.len() {
                    ui.selectable_value(&mut a, i, label(i));
                }
            });
        if a != self.aspect {
            self.aspect = a;
            self.apply_aspect();
        }
        ui.add_space(14.0);
        ui.label(tr!("edit.rotate_flip"));
        ui.horizontal(|ui| {
            if draw::button(ui, PIcon::RotateLeft, &tr!("act.rotate_left"), false).clicked() {
                self.rotate(false);
            }
            if draw::button(ui, PIcon::RotateRight, &tr!("act.rotate_right"), false).clicked() {
                self.rotate(true);
            }
            if draw::button(ui, PIcon::FlipH, &tr!("edit.flip_h"), false).clicked() {
                self.flip(true);
            }
            if draw::button(ui, PIcon::FlipV, &tr!("edit.flip_v"), false).clicked() {
                self.flip(false);
            }
        });
        ui.add_space(14.0);
        ui.add_enabled_ui(!self.p.full_crop(), |ui| {
            if ui.button(tr!("edit.reset_crop")).clicked() {
                self.p.crop = Params::default().crop;
                if self.aspect >= 1 {
                    self.apply_aspect();
                }
            }
        });
        if let Some((w, h)) = self.full {
            // the size the saved photo will have (the copy on screen may be smaller)
            let (w, h) = if self.p.rot % 2 == 1 { (h, w) } else { (w, h) };
            let (_, _, cw, ch) = crop_px(w, h, self.p.crop);
            ui.add_space(10.0);
            ui.label(RichText::new(format!("{cw} × {ch}")).color(ui.visuals().weak_text_color()));
        }
    }

    fn slider(ui: &mut Ui, label: String, v: &mut f32, range: std::ops::RangeInclusive<f32>) {
        ui.horizontal(|ui| {
            ui.label(&label);
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(format!("{}", v.round() as i32))
                        .color(ui.visuals().weak_text_color()),
                );
            });
        });
        ui.spacing_mut().slider_width = ui.available_width();
        let r = ui.add(egui::Slider::new(v, range).show_value(false));
        // double-click: back to 0
        if r.double_clicked() {
            *v = 0.0;
        }
        ui.add_space(6.0);
    }

    fn adjust_panel(&mut self, ui: &mut Ui) {
        let a = &mut self.p.adjust;
        Self::heading(ui, tr!("edit.light"));
        Self::slider(
            ui,
            tr!("edit.brightness"),
            &mut a.brightness,
            -100.0..=100.0,
        );
        Self::slider(ui, tr!("edit.exposure"), &mut a.exposure, -100.0..=100.0);
        Self::slider(ui, tr!("edit.contrast"), &mut a.contrast, -100.0..=100.0);
        Self::slider(
            ui,
            tr!("edit.highlights"),
            &mut a.highlights,
            -100.0..=100.0,
        );
        Self::slider(ui, tr!("edit.shadows"), &mut a.shadows, -100.0..=100.0);
        Self::slider(ui, tr!("edit.vignette"), &mut a.vignette, -100.0..=100.0);
        ui.add_space(8.0);
        Self::heading(ui, tr!("edit.colour"));
        Self::slider(
            ui,
            tr!("edit.saturation"),
            &mut a.saturation,
            -100.0..=100.0,
        );
        Self::slider(ui, tr!("edit.warmth"), &mut a.warmth, -100.0..=100.0);
        Self::slider(ui, tr!("edit.tint"), &mut a.tint, -100.0..=100.0);
        ui.add_space(4.0);
        ui.add_enabled_ui(*a != Adjust::default(), |ui| {
            if ui.button(tr!("edit.reset_adjust")).clicked() {
                self.p.adjust = Adjust::default();
            }
        });
    }

    fn filter_panel(&mut self, ui: &mut Ui) {
        Self::heading(ui, tr!("edit.filter"));
        let ctx = ui.ctx().clone();
        let key = self.p.unfiltered();
        if self.thumbs.as_ref().is_none_or(|(k, _)| *k != key) {
            if let Some(src) = &self.src {
                let small = shrink(src, THUMB * 2);
                let base = render(&small, &key);
                let base = shrink(&base, THUMB);
                let texs = FILTERS
                    .iter()
                    .map(|f| {
                        let mut img = base.clone();
                        colour(&mut img, &Adjust::default(), *f, 100.0);
                        let size = [img.width() as usize, img.height() as usize];
                        let ci = egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw());
                        ctx.load_texture(
                            format!("wphotos-filter-{f:?}"),
                            ci,
                            egui::TextureOptions::LINEAR,
                        )
                    })
                    .collect();
                self.thumbs = Some((key, texs));
            }
        }
        let Some((_, texs)) = &self.thumbs else {
            return;
        };
        let cell = vec2(84.0, 104.0);
        let cols = ((ui.available_width() + 8.0) / (cell.x + 8.0))
            .floor()
            .max(1.0) as usize;
        let mut pick = None;
        for row in FILTERS.chunks(cols).enumerate() {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                for (j, f) in row.1.iter().enumerate() {
                    let i = row.0 * cols + j;
                    let (r, resp) = ui.allocate_exact_size(cell, Sense::click());
                    let v = ui.visuals();
                    let img = Rect::from_min_size(r.min, vec2(cell.x, cell.x));
                    let t = &texs[i];
                    let ts = t.resolution_vec2();
                    // cover the square, cut in the middle
                    let k = (ts.x / ts.y).max(1e-3);
                    let uv = if k > 1.0 {
                        let d = (1.0 - 1.0 / k) / 2.0;
                        Rect::from_min_max(pos2(d, 0.0), pos2(1.0 - d, 1.0))
                    } else {
                        let d = (1.0 - k) / 2.0;
                        Rect::from_min_max(pos2(0.0, d), pos2(1.0, 1.0 - d))
                    };
                    ui.painter().image(t.id(), img, uv, Color32::WHITE);
                    let on = self.p.filter == *f;
                    if on {
                        ui.painter().rect_stroke(
                            img,
                            4.0,
                            Stroke::new(2.5, w11ui::style::accent(v)),
                            egui::StrokeKind::Inside,
                        );
                    } else if resp.hovered() {
                        ui.painter().rect_stroke(
                            img,
                            4.0,
                            Stroke::new(1.0, v.text_color().gamma_multiply(0.5)),
                            egui::StrokeKind::Inside,
                        );
                    }
                    ui.painter().text(
                        pos2(r.center().x, img.bottom() + 11.0),
                        egui::Align2::CENTER_CENTER,
                        f.label(),
                        egui::FontId::proportional(12.5),
                        if on {
                            v.strong_text_color()
                        } else {
                            v.text_color()
                        },
                    );
                    if resp.clicked() {
                        pick = Some(*f);
                    }
                }
            });
            ui.add_space(4.0);
        }
        if let Some(f) = pick {
            self.p.filter = f;
        }
        if self.p.filter != Filter::Original {
            ui.add_space(8.0);
            let mut s = self.p.strength;
            Self::slider(ui, tr!("edit.intensity"), &mut s, 0.0..=100.0);
            self.p.strength = s;
        }
    }

    fn canvas(&mut self, ui: &mut Ui, busy: bool) {
        let rect = ui.max_rect();
        let ctx = ui.ctx().clone();
        if let Some(e) = &self.failed {
            ui.put(
                Rect::from_center_size(rect.center(), vec2(460.0, 80.0)),
                egui::Label::new(
                    RichText::new(format!("{}\n{e}", tr!("err.cannot_show"))).size(15.0),
                )
                .wrap(),
            );
            return;
        }
        let Some((shown, tex)) = &self.tex else {
            ui.put(
                Rect::from_center_size(rect.center(), vec2(32.0, 32.0)),
                egui::Spinner::new().size(32.0),
            );
            return;
        };
        let (shown, tex) = (*shown, tex.clone());
        let ts = tex.resolution_vec2();
        let area = rect.shrink(28.0);
        let k = (area.width() / ts.x)
            .min(area.height() / ts.y)
            .min(1.0 / ctx.pixels_per_point() * 2.0)
            .max(0.01);
        let img = Rect::from_center_size(area.center(), ts * k);
        let painter = ui.painter_at(rect);
        painter.image(
            tex.id(),
            img,
            Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
            Color32::WHITE,
        );
        // the Crop tool shows the whole photo with the frame over it
        if self.tool == Tool::Crop && shown.full_crop() && !busy {
            self.crop_frame(ui, img, &painter);
        }
        if busy {
            painter.rect_filled(rect, 0.0, Color32::from_black_alpha(90));
            let c = rect.center();
            ui.put(
                Rect::from_center_size(c - vec2(0.0, 18.0), vec2(28.0, 28.0)),
                egui::Spinner::new().size(28.0),
            );
            painter.text(
                c + vec2(0.0, 16.0),
                egui::Align2::CENTER_CENTER,
                tr!("edit.saving"),
                egui::FontId::proportional(14.0),
                Color32::WHITE,
            );
        }
    }

    fn crop_frame(&mut self, ui: &mut Ui, img: Rect, painter: &egui::Painter) {
        let to_screen = |c: Rect| {
            Rect::from_min_max(
                img.min + vec2(c.min.x * img.width(), c.min.y * img.height()),
                img.min + vec2(c.max.x * img.width(), c.max.y * img.height()),
            )
        };
        let cs = to_screen(self.p.crop);
        let resp = ui.interact(
            img.expand(14.0),
            ui.scope_id().with("crop_frame"),
            Sense::drag(),
        );
        let hit = 12.0;
        let side = |p: egui::Pos2| -> (i8, i8, bool) {
            let near = |a: f32, b: f32| (a - b).abs() <= hit;
            let inside_y = p.y > cs.top() - hit && p.y < cs.bottom() + hit;
            let inside_x = p.x > cs.left() - hit && p.x < cs.right() + hit;
            let sx = if near(p.x, cs.left()) && inside_y {
                -1
            } else if near(p.x, cs.right()) && inside_y {
                1
            } else {
                0
            };
            let sy = if near(p.y, cs.top()) && inside_x {
                -1
            } else if near(p.y, cs.bottom()) && inside_x {
                1
            } else {
                0
            };
            (sx, sy, cs.contains(p))
        };
        let cursor = |sx: i8, sy: i8| match (sx, sy) {
            (-1, -1) | (1, 1) => CursorIcon::ResizeNwSe,
            (1, -1) | (-1, 1) => CursorIcon::ResizeNeSw,
            (0, _) => CursorIcon::ResizeVertical,
            _ => CursorIcon::ResizeHorizontal,
        };
        if let Some(p) = resp.hover_pos() {
            let (sx, sy, inside) = side(p);
            if sx != 0 || sy != 0 {
                ui.ctx().set_cursor_icon(cursor(sx, sy));
            } else if inside {
                ui.ctx().set_cursor_icon(CursorIcon::Move);
            }
        }
        if resp.drag_started() {
            if let Some(p) = resp.interact_pointer_pos() {
                let (sx, sy, inside) = side(p);
                if sx != 0 || sy != 0 || inside {
                    self.grab = Some(Grab {
                        sx,
                        sy,
                        start: self.p.crop,
                        from: p,
                    });
                }
            }
        }
        if resp.drag_stopped() {
            self.grab = None;
        }
        if let (Some(g), Some(p)) = (self.grab, resp.interact_pointer_pos()) {
            let d = vec2(
                (p.x - g.from.x) / img.width(),
                (p.y - g.from.y) / img.height(),
            );
            self.p.crop = self.dragged(g, d);
            if g.sx != 0 || g.sy != 0 {
                ui.ctx().set_cursor_icon(cursor(g.sx, g.sy));
            } else {
                ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
            }
        }
        let cs = to_screen(self.p.crop);
        // dim what is cut away
        let dim = Color32::from_black_alpha(150);
        for r in [
            Rect::from_min_max(img.min, pos2(img.max.x, cs.min.y)),
            Rect::from_min_max(pos2(img.min.x, cs.max.y), img.max),
            Rect::from_min_max(pos2(img.min.x, cs.min.y), pos2(cs.min.x, cs.max.y)),
            Rect::from_min_max(pos2(cs.max.x, cs.min.y), pos2(img.max.x, cs.max.y)),
        ] {
            if r.is_positive() {
                painter.rect_filled(r, 0.0, dim);
            }
        }
        let thin = Stroke::new(1.0, Color32::from_white_alpha(110));
        for i in 1..3 {
            let x = cs.left() + cs.width() * i as f32 / 3.0;
            let y = cs.top() + cs.height() * i as f32 / 3.0;
            painter.line_segment([pos2(x, cs.top()), pos2(x, cs.bottom())], thin);
            painter.line_segment([pos2(cs.left(), y), pos2(cs.right(), y)], thin);
        }
        painter.rect_stroke(
            cs,
            0.0,
            Stroke::new(1.5, Color32::WHITE),
            egui::StrokeKind::Middle,
        );
        // corner handles
        let l = 16.0f32.min(cs.width() / 2.0).min(cs.height() / 2.0);
        let s = Stroke::new(4.0, Color32::WHITE);
        for (c, dx, dy) in [
            (cs.left_top(), 1.0, 1.0),
            (cs.right_top(), -1.0, 1.0),
            (cs.left_bottom(), 1.0, -1.0),
            (cs.right_bottom(), -1.0, -1.0),
        ] {
            painter.line_segment([c, c + vec2(dx * l, 0.0)], s);
            painter.line_segment([c, c + vec2(0.0, dy * l)], s);
        }
    }

    /// The crop after a drag of `d` (a part of the photo) from the grab.
    fn dragged(&self, g: Grab, d: egui::Vec2) -> Rect {
        let mut c = g.start;
        if g.sx == 0 && g.sy == 0 {
            let dx = d.x.clamp(-c.min.x, 1.0 - c.max.x);
            let dy = d.y.clamp(-c.min.y, 1.0 - c.max.y);
            return c.translate(vec2(dx, dy));
        }
        match g.sx {
            -1 => c.min.x = (c.min.x + d.x).clamp(0.0, c.max.x - MIN_CROP),
            1 => c.max.x = (c.max.x + d.x).clamp(c.min.x + MIN_CROP, 1.0),
            _ => {}
        }
        match g.sy {
            -1 => c.min.y = (c.min.y + d.y).clamp(0.0, c.max.y - MIN_CROP),
            1 => c.max.y = (c.max.y + d.y).clamp(c.min.y + MIN_CROP, 1.0),
            _ => {}
        }
        let (Some(r), Some((w, h))) = (self.ratio(), self.turned()) else {
            return c;
        };
        // keep the ratio: height from width (the side dragged), anchored on the other side
        let k = w / (r * h); // height part for a width part of 1
        let mut cw = c.width();
        let mut ch = cw * k;
        if g.sx == 0 {
            ch = c.height();
            cw = ch / k;
        }
        // room left on each side for the anchored frame
        let max_h = match g.sy {
            -1 => c.max.y,
            1 => 1.0 - c.min.y,
            _ => 2.0 * c.center().y.min(1.0 - c.center().y),
        };
        let max_w = match g.sx {
            -1 => c.max.x,
            1 => 1.0 - c.min.x,
            _ => 2.0 * c.center().x.min(1.0 - c.center().x),
        };
        if ch > max_h {
            ch = max_h;
            cw = ch / k;
        }
        if cw > max_w {
            cw = max_w;
            ch = cw * k;
        }
        let (x0, x1) = match g.sx {
            -1 => (c.max.x - cw, c.max.x),
            1 => (c.min.x, c.min.x + cw),
            _ => (c.center().x - cw / 2.0, c.center().x + cw / 2.0),
        };
        let (y0, y1) = match g.sy {
            -1 => (c.max.y - ch, c.max.y),
            1 => (c.min.y, c.min.y + ch),
            _ => (c.center().y - ch / 2.0, c.center().y + ch / 2.0),
        };
        Rect::from_min_max(pos2(x0, y0), pos2(x1, y1))
    }

    fn close_dialog(&mut self, ctx: &egui::Context) -> Option<Out> {
        if !self.ask_close {
            return None;
        }
        let name = self
            .path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let mut answer = None;
        let open = w11ui::chrome::dialog_window(
            ctx,
            "edit_close",
            &tr!("edit.close_title"),
            [480.0, 170.0],
            |ui| {
                ui.add_space(6.0);
                ui.label(RichText::new(tr!("edit.close_title")).size(15.0).strong());
                ui.add_space(4.0);
                ui.add(egui::Label::new(tr!("edit.close_text", name = name)).wrap());
                ui.with_layout(egui::Layout::bottom_up(Align::Max), |ui| {
                    ui.horizontal(|ui| {
                        if ui.button(tr!("dlg.cancel")).clicked() {
                            answer = Some(0);
                        }
                        if ui.button(tr!("edit.dont_save")).clicked() {
                            answer = Some(1);
                        }
                        if ui.button(tr!("edit.save")).clicked() {
                            answer = Some(2);
                        }
                        let b = egui::Button::new(
                            RichText::new(tr!("edit.save_copy")).color(Color32::WHITE),
                        )
                        .fill(w11ui::style::accent(ui.visuals()));
                        if ui.add(b).clicked() || ui.input(|i| i.key_pressed(Key::Enter)) {
                            answer = Some(3);
                        }
                    });
                });
            },
        );
        let answer = if open { answer } else { Some(0) };
        match answer {
            Some(0) => self.ask_close = false,
            Some(1) => return Some(Out::Close),
            Some(2) => self.start_save(ctx, false),
            Some(3) => self.start_save(ctx, true),
            _ => {}
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn photo() -> RgbaImage {
        RgbaImage::from_fn(4, 2, |x, y| {
            image::Rgba([(x * 60) as u8, (y * 100) as u8, 30, 255])
        })
    }

    #[test]
    fn nothing_changes_nothing() {
        let img = photo();
        assert_eq!(render(&img, &Params::default()), img);
    }

    #[test]
    fn turns_flips_and_crop() {
        let img = photo();
        let p = Params {
            rot: 1,
            ..Params::default()
        };
        let r = render(&img, &p);
        assert_eq!(r.dimensions(), (2, 4));
        // turned clockwise: the top left pixel was the bottom left one
        assert_eq!(r.get_pixel(0, 0), img.get_pixel(0, 1));
        let p = Params {
            flip_h: true,
            ..Params::default()
        };
        assert_eq!(render(&img, &p).get_pixel(0, 0), img.get_pixel(3, 0));
        let p = Params {
            crop: Rect::from_min_max(pos2(0.5, 0.0), pos2(1.0, 0.5)),
            ..Params::default()
        };
        let r = render(&img, &p);
        assert_eq!(r.dimensions(), (2, 1));
        assert_eq!(r.get_pixel(0, 0), img.get_pixel(2, 0));
    }

    #[test]
    fn rotating_keeps_the_crop_on_the_same_part() {
        let img = RgbaImage::from_fn(6, 4, |x, y| {
            image::Rgba([(x * 40) as u8, (y * 60) as u8, 0, 255])
        });
        let mut e = Editor::new(&egui::Context::default(), Path::new("/nonexistent.png"));
        e.p.crop = Rect::from_min_max(pos2(0.0, 0.0), pos2(0.5, 0.5));
        e.p.flip_h = true;
        let before = render(&img, &e.p);
        e.rotate(true);
        let after = render(&img, &e.p);
        // the same pixels, turned clockwise
        assert_eq!(after, image::imageops::rotate90(&before));
        e.rotate(false);
        e.rotate(false);
        assert_eq!(render(&img, &e.p), image::imageops::rotate270(&before));
        e.flip(false);
        let mut flipped = image::imageops::rotate270(&before);
        image::imageops::flip_vertical_in_place(&mut flipped);
        assert_eq!(render(&img, &e.p), flipped);
    }

    #[test]
    fn mono_is_grey_and_strength_zero_is_original() {
        let img = photo();
        let p = Params {
            filter: Filter::Mono,
            ..Params::default()
        };
        let r = render(&img, &p);
        assert!(r.pixels().all(|px| px[0] == px[1] && px[1] == px[2]));
        let p = Params {
            filter: Filter::Mono,
            strength: 0.0,
            ..Params::default()
        };
        assert_eq!(render(&img, &p), img);
    }

    #[test]
    fn copy_names() {
        let p = Path::new("/nonexistent/dir/photo.jpg");
        assert_eq!(
            copy_name(p)
                .file_name()
                .unwrap()
                .to_string_lossy()
                .ends_with(").jpg"),
            true
        );
    }
}
