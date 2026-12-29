//! The photos of a folder, in the order a file manager shows them (natural sort by name).

use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// File extensions opened by the viewer (lower case).
pub const EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "jpe", "jfif", "gif", "webp", "avif", "bmp", "dib", "ico", "tif", "tiff",
    "svg", "svgz",
];

pub fn ext_of(p: &Path) -> String {
    p.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

pub fn is_image(p: &Path) -> bool {
    EXTENSIONS.contains(&ext_of(p).as_str())
}

pub fn is_svg(p: &Path) -> bool {
    matches!(ext_of(p).as_str(), "svg" | "svgz")
}

/// "IMG_2.jpg" before "IMG_10.jpg", case ignored.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(c), Some(d)) if c.is_ascii_digit() && d.is_ascii_digit() => {
                let mut n = String::new();
                while let Some(c) = x.peek().copied().filter(char::is_ascii_digit) {
                    n.push(c);
                    x.next();
                }
                let mut m = String::new();
                while let Some(d) = y.peek().copied().filter(char::is_ascii_digit) {
                    m.push(d);
                    y.next();
                }
                let (n2, m2) = (n.trim_start_matches('0'), m.trim_start_matches('0'));
                let o = n2.len().cmp(&m2.len()).then_with(|| n2.cmp(m2));
                if o != Ordering::Equal {
                    return o;
                }
            }
            (Some(c), Some(d)) => {
                let o = c.to_lowercase().cmp(d.to_lowercase());
                if o != Ordering::Equal {
                    return o;
                }
                x.next();
                y.next();
            }
        }
    }
}

/// Photos of a folder, and when it was last read.
#[derive(Clone, Default)]
pub struct Listing {
    pub dir: PathBuf,
    pub files: Vec<PathBuf>,
    pub mtime: Option<SystemTime>,
}

fn dir_mtime(dir: &Path) -> Option<SystemTime> {
    std::fs::metadata(dir).and_then(|m| m.modified()).ok()
}

impl Listing {
    pub fn read(dir: &Path) -> Listing {
        let mtime = dir_mtime(dir);
        let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
            .map(|rd| {
                rd.flatten()
                    .map(|e| e.path())
                    .filter(|p| is_image(p) && p.is_file())
                    .filter(|p| {
                        !p.file_name()
                            .is_some_and(|n| n.to_string_lossy().starts_with('.'))
                    })
                    .collect()
            })
            .unwrap_or_default();
        files.sort_by(|a, b| {
            natural_cmp(
                &a.file_name().unwrap_or_default().to_string_lossy(),
                &b.file_name().unwrap_or_default().to_string_lossy(),
            )
        });
        Listing {
            dir: dir.to_path_buf(),
            files,
            mtime,
        }
    }

    /// The folder changed on disk since it was read.
    pub fn stale(&self) -> bool {
        dir_mtime(&self.dir) != self.mtime
    }

    pub fn index_of(&self, p: &Path) -> Option<usize> {
        self.files.iter().position(|f| f == p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural() {
        let mut v = vec!["IMG_10.jpg", "img_2.jpg", "IMG_1.jpg", "a.png", "B.png"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(
            v,
            ["a.png", "B.png", "IMG_1.jpg", "img_2.jpg", "IMG_10.jpg"]
        );
    }
}
