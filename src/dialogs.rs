//! Native Open dialog (kdialog on KDE, zenity elsewhere), run on a thread.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{Receiver, channel};

pub struct Pending {
    rx: Receiver<Vec<PathBuf>>,
}

impl Pending {
    /// `Some(paths)` when the dialog closed (empty = cancelled).
    pub fn poll(&self) -> Option<Vec<PathBuf>> {
        match self.rx.try_recv() {
            Ok(v) => Some(v),
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(vec![]),
            Err(_) => None,
        }
    }
}

fn has(cmd: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(cmd).is_file()))
}

pub fn open(ctx: &egui::Context, start: &Path, title: &str) -> Pending {
    let (tx, rx) = channel();
    let ctx = ctx.clone();
    let start = start.to_path_buf();
    let title = title.to_string();
    let patterns: Vec<String> = crate::folder::EXTENSIONS
        .iter()
        .flat_map(|e| [format!("*.{e}"), format!("*.{}", e.to_uppercase())])
        .collect();
    let filter = format!(
        "{}|{}\n*|{}",
        patterns.join(" "),
        tr!("dlg.filter_images"),
        tr!("dlg.filter_all")
    );
    std::thread::spawn(move || {
        let out = if has("kdialog") {
            Command::new("kdialog")
                .arg("--title")
                .arg(&title)
                .args(["--multiple", "--separate-output", "--getopenfilename"])
                .arg(&start)
                .arg(&filter)
                .output()
        } else {
            Command::new("zenity")
                .args(["--file-selection", "--title"])
                .arg(&title)
                .arg("--filename")
                .arg(format!("{}/", start.display()))
                .args(["--multiple", "--separator=\n"])
                .arg(format!("--file-filter={} | {}", tr!("dlg.filter_images"), patterns.join(" ")))
                .output()
        };
        let paths = match out {
            Ok(o) if o.status.success() => String::from_utf8_lossy(&o.stdout)
                .lines()
                .filter(|l| !l.is_empty())
                .map(PathBuf::from)
                .collect(),
            _ => vec![],
        };
        let _ = tx.send(paths);
        ctx.request_repaint();
    });
    Pending { rx }
}
