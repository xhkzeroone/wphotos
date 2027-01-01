//! Photos opened lately and the newest photos of the Pictures folder, for the start page.
//! The list is shared by all windows: `~/.config/wphotos/recent.json`.

use crate::folder;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

const MAX: usize = 24;
/// Thumbnails in a section of the start page.
pub const SHOWN: usize = 12;

fn path() -> PathBuf {
    w11ui::xdg::config_home()
        .join(crate::APP_ID)
        .join("recent.json")
}

pub fn load() -> Vec<PathBuf> {
    std::fs::read(path())
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// Put a photo first in the list.
pub fn add(p: &Path) {
    let mut v = load();
    v.retain(|x| x != p);
    v.insert(0, p.to_path_buf());
    v.truncate(MAX);
    let f = path();
    let _ = std::fs::create_dir_all(f.parent().unwrap());
    if let Ok(s) = serde_json::to_string_pretty(&v) {
        let tmp = f.with_extension("json.tmp");
        if std::fs::write(&tmp, s).is_ok() {
            let _ = std::fs::rename(&tmp, &f);
        }
    }
    // the live tile shows the photos opened lately
    crate::tile::publish_soon();
}

/// The Pictures folder (XDG_PICTURES_DIR, else ~/Pictures).
pub fn pictures_dir() -> PathBuf {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"));
    let dirs = w11ui::xdg::config_home().join("user-dirs.dirs");
    let from_file = std::fs::read_to_string(dirs).ok().and_then(|s| {
        s.lines().find_map(|l| {
            let v = l
                .trim()
                .strip_prefix("XDG_PICTURES_DIR=")?
                .trim_matches('"');
            Some(match v.strip_prefix("$HOME") {
                Some(r) => home.join(r.trim_start_matches('/')),
                None => PathBuf::from(v),
            })
        })
    });
    from_file
        .filter(|p| p.is_dir())
        .unwrap_or_else(|| home.join("Pictures"))
}

pub struct StartData {
    /// Photos opened lately that still exist.
    pub recent: Vec<PathBuf>,
    /// The newest photos in the Pictures folder and its subfolders (one level), minus `recent`.
    pub pictures: Vec<PathBuf>,
}

/// Read both lists (on a worker thread: the Pictures folder may be big).
pub fn start_data() -> StartData {
    let recent: Vec<PathBuf> = load()
        .into_iter()
        .filter(|p| folder::is_image(p) && p.is_file())
        .take(SHOWN)
        .collect();
    let mut found: Vec<(SystemTime, PathBuf)> = vec![];
    let mut scan = |dir: &Path, deeper: &mut Vec<PathBuf>| {
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        for e in rd.flatten() {
            let p = e.path();
            let hidden = e.file_name().to_string_lossy().starts_with('.');
            let Ok(m) = e.metadata() else { continue };
            if m.is_dir() {
                if !hidden {
                    deeper.push(p);
                }
            } else if !hidden && folder::is_image(&p) && !recent.contains(&p) {
                found.push((m.modified().unwrap_or(SystemTime::UNIX_EPOCH), p));
            }
        }
    };
    let mut subdirs = vec![];
    scan(&pictures_dir(), &mut subdirs);
    for d in subdirs.iter().take(200) {
        scan(d, &mut vec![]);
    }
    found.sort_by(|a, b| b.0.cmp(&a.0));
    StartData {
        recent,
        pictures: found.into_iter().take(SHOWN).map(|(_, p)| p).collect(),
    }
}
