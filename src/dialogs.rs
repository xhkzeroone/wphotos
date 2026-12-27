//! Open dialog through `w11ui::filechooser`: the desktop's own dialog over xdg-desktop-portal
//! (any desktop), or w11ui's dialog inside the app when there is no portal.

use std::path::{Path, PathBuf};

use w11ui::filechooser::{self, FileChooser, Outcome, WindowRef};
use w11ui::filedialog::Filter;

pub struct Pending {
    inner: filechooser::Pending,
}

impl Pending {
    /// Call every frame. `Some(paths)` when the dialog closed (empty = cancelled).
    pub fn poll(&mut self, ctx: &egui::Context) -> Option<Vec<PathBuf>> {
        Some(match self.inner.poll(ctx)? {
            Outcome::Accepted(s) => s.paths,
            Outcome::Cancelled => vec![],
        })
    }
}

/// `window`: the app's window, so the dialog opens as its child.
pub fn open(ctx: &egui::Context, start: &Path, title: &str, window: Option<WindowRef>) -> Pending {
    let patterns: Vec<String> = crate::folder::EXTENSIONS
        .iter()
        .flat_map(|e| [format!("*.{e}"), format!("*.{}", e.to_uppercase())])
        .collect();
    let pats: Vec<&str> = patterns.iter().map(String::as_str).collect();
    let fc = FileChooser::open()
        .title(title)
        .multiple(true)
        .directory(start)
        .filters(vec![
            Filter::globs(tr!("dlg.filter_images"), &pats),
            Filter::globs(tr!("dlg.filter_all"), &["*"]),
        ])
        .remember("wphotos");
    Pending {
        inner: fc.spawn(ctx, window),
    }
}
