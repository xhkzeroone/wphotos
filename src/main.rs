rust_i18n::i18n!("locales", fallback = "en");

/// Translate by key, returns `String` (`rust_i18n::t!` returns `Cow`).
macro_rules! tr {
    ($($t:tt)*) => { rust_i18n::t!($($t)*).into_owned() };
}

mod app;
mod dialogs;
mod draw;
mod edit;
mod folder;
mod loader;
mod menu;
mod meta;
mod recent;
mod settings;
mod tile;

/// Name of the runtime folder, config folder, app id and window class.
pub const APP_ID: &str = "wphotos";
/// Started by "New window" (or a tab torn off): never hands files to another window.
pub const NEW_WINDOW_ARG: &str = "--new-window";

fn main() -> eframe::Result {
    let mut files = vec![];
    let mut new_window = false;
    for a in std::env::args_os().skip(1) {
        if a == NEW_WINDOW_ARG {
            new_window = true;
        } else if a == "--tile" {
            // the live tile of the wdock Start screen (X-W11-Tile): write it, exit
            std::process::exit(tile::run());
        } else if a == "--help" || a == "-h" {
            println!("Usage: wphotos [--new-window] [FILE…] | --tile");
            return Ok(());
        } else if a == "--version" {
            println!("wphotos {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        } else if let Some(s) = a.to_str().and_then(|s| s.strip_prefix("file://")) {
            files.push(std::path::PathBuf::from(percent_decode(s)));
        } else {
            let p = std::path::PathBuf::from(a);
            files.push(std::path::absolute(&p).unwrap_or(p));
        }
    }
    // Files and a window already open: they become tabs in the window used last
    if !new_window && !files.is_empty() {
        let list: Vec<String> = files
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        if w11ui::instance::forward(APP_ID, &list) {
            return Ok(());
        }
    }
    let settings = settings::Settings::load();
    settings::init_language(&settings);
    let opts = w11ui::chrome::native_options(&tr!("app.name"), APP_ID, [1100.0, 760.0]);
    eframe::run_native(
        APP_ID,
        opts,
        Box::new(move |cc| Ok(Box::new(app::App::new(cc, settings, files)))),
    )
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Some(v) = s
                .get(i + 1..i + 3)
                .and_then(|h| u8::from_str_radix(h, 16).ok())
            {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
