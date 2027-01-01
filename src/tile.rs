//! The live tile on the dock's Start screen (`w11ui::tile`, rules:
//! `w11ui/docs/design/6-tiles.md`): a slideshow of up to five photos, the ones opened lately
//! first, then the newest of the Pictures folder. Each frame carries the name of the photo's
//! folder. The dock gets small copies (`~/.cache/wphotos/tile/`), not the photos: it never
//! decodes a 24 MP JPEG for a 310 px tile. The tile is written when a photo is opened, and by
//! `wphotos --tile`, which the dock runs every hour (`X-W11-Tile`).

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use w11ui::tile::{Frame, Template, Tile};

pub const DESKTOP_ID: &str = "wphotos";
/// Photos in the slideshow.
const PHOTOS: usize = 5;
/// Longest side of a copy: a large tile is 310 px, twice that on a HiDPI screen.
const SIDE: u32 = 640;

fn dir() -> PathBuf {
    let cache = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| w11ui::xdg::home_dir().join(".cache"));
    cache.join(crate::APP_ID).join("tile")
}

/// The copy's name changes with the photo (path, time, size): the dock's texture cache, keyed
/// by the file's path, never shows an old picture.
fn copy_name(p: &Path) -> Option<String> {
    let m = std::fs::metadata(p).ok()?;
    let mut h = DefaultHasher::new();
    p.hash(&mut h);
    m.modified().ok()?.hash(&mut h);
    m.len().hash(&mut h);
    Some(format!("{:016x}.jpg", h.finish()))
}

/// A small JPEG of the photo (turned by its EXIF orientation; transparent parts on dark grey).
fn make_copy(src: &Path, dst: &Path) -> Result<(), String> {
    let d = crate::loader::decode(src, SIDE)?;
    let (img, _) = d.frames.first().ok_or("no frame")?;
    let [w, h] = img.resolution();
    let mut rgb = Vec::with_capacity(w * h * 3);
    for c in img.pixels() {
        let [r, g, b, a] = c.to_srgba_unmultiplied();
        let a = a as u32;
        for v in [r, g, b] {
            rgb.push(((v as u32 * a + 0x20 * (255 - a)) / 255) as u8);
        }
    }
    let buf = image::RgbImage::from_raw(w as u32, h as u32, rgb).ok_or("size")?;
    let tmp = dst.with_extension("tmp");
    let f = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
    let mut enc =
        image::codecs::jpeg::JpegEncoder::new_with_quality(std::io::BufWriter::new(f), 85);
    enc.encode_image(&buf).map_err(|e| e.to_string())?;
    drop(enc);
    std::fs::rename(&tmp, dst).map_err(|e| e.to_string())
}

fn content_id(p: &Path) -> Option<(u64, u64)> {
    use std::io::Read;
    let mut f = std::fs::File::open(p).ok()?;
    let len = f.metadata().ok()?.len();
    let mut buf = vec![0; 64 << 10];
    let n = f.read(&mut buf).ok()?;
    let mut h = DefaultHasher::new();
    buf[..n].hash(&mut h);
    Some((len, h.finish()))
}

fn folder_name(p: &Path) -> String {
    p.parent()
        .and_then(|d| d.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// Writes the tile (or clears it when there is no photo to show).
pub fn publish() {
    let data = crate::recent::start_data();
    let dir = dir();
    let _ = std::fs::create_dir_all(&dir);
    let mut frames = vec![];
    let mut keep = vec![];
    // the same photo copied to two folders (any names) shows once: same size and first 64 KiB
    let mut seen = vec![];
    for p in data.recent.iter().chain(data.pictures.iter()) {
        if frames.len() == PHOTOS {
            break;
        }
        let Some(id) = content_id(p) else { continue };
        if seen.contains(&id) {
            continue;
        }
        seen.push(id);
        let Some(name) = copy_name(p) else { continue };
        let copy = dir.join(&name);
        if !copy.is_file() && make_copy(p, &copy).is_err() {
            continue;
        }
        keep.push(name);
        frames.push(Frame {
            template: Template::Image,
            title: folder_name(p),
            image: Some(copy),
            ..Default::default()
        });
    }
    // copies no frame uses any more
    if let Ok(rd) = std::fs::read_dir(&dir) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().into_owned();
            if !keep.contains(&n) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    let r = if frames.is_empty() {
        w11ui::tile::clear(DESKTOP_ID)
    } else {
        let tile = Tile {
            frames,
            // a copy may have been removed by a cache cleaner: fall back to the icon after two days
            expires: Some(w11ui::tile::now() + 2 * 86400),
            ..Default::default()
        };
        w11ui::tile::publish(DESKTOP_ID, &tile)
    };
    if let Err(e) = r {
        eprintln!("wphotos: tile: {e}");
    }
}

static BUSY: AtomicBool = AtomicBool::new(false);

/// [`publish`] on a worker thread (a photo was opened); at most one at a time.
pub fn publish_soon() {
    if BUSY.swap(true, Ordering::AcqRel) {
        return;
    }
    std::thread::spawn(|| {
        publish();
        BUSY.store(false, Ordering::Release);
    });
}

/// `wphotos --tile`: write the tile, exit.
pub fn run() -> i32 {
    publish();
    0
}
