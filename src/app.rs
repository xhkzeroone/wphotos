//! The window: a tab per photo in the title bar, the photo, the filmstrip, the info panel.

use std::path::{Path, PathBuf};
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

use egui::{
    Align, Color32, Id, Key, KeyboardShortcut, Modifiers, Pos2, Rect, RichText, Sense, Ui, Vec2,
    pos2, vec2,
};
use w11ui::dnd::{Dnd, DndEvent};
use w11ui::icons::{FileKind, Icon};
use w11ui::instance::Instance;
use w11ui::tabdrag::{Outcome, TabDrag};
use w11ui::tabs::{TabEvent, TabIcon};
use w11ui::xdg::{AppDb, DesktopApp};
use w11ui::{GlobalMenu, ctxmenu};

use crate::dialogs;
use crate::draw::{self, PIcon};
use crate::edit::{self, Editor};
use crate::folder::{self, Listing};
use crate::loader::{Cache, Pic, Slot};
use crate::menu::{self, Action, Entry, MenuState};
use crate::meta;
use crate::settings::Settings;

const TAB_MIME: &str = "application/x-wphotos-tab";
/// Zoom levels of Ctrl+ / Ctrl- (screen pixels per photo pixel).
const ZOOM_STEPS: [f32; 21] = [
    0.02, 0.05, 0.1, 0.15, 0.2, 0.25, 0.33, 0.5, 0.67, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0, 4.0, 6.0,
    8.0, 12.0, 16.0, 32.0,
];
const MIN_ZOOM: f32 = 0.01;
const MAX_ZOOM: f32 = 32.0;
const STRIP_CELL: f32 = 70.0;

struct Tab {
    id: String,
    /// `None`: the start page.
    path: Option<PathBuf>,
    listing: Listing,
    /// Quarter turns clockwise (for the screen only).
    rot: u8,
    /// `None`: fit to the window; else screen pixels per photo pixel.
    zoom: Option<f32>,
    /// Photo centre from the centre of the view, in points.
    offset: Vec2,
    frame: usize,
    frame_at: Instant,
    /// File size and modification time.
    file: Option<(u64, Option<std::time::SystemTime>)>,
    /// The edit mode, when open.
    edit: Option<Box<Editor>>,
    /// The filmstrip and the info panel, for this tab only (a new tab starts as they were
    /// last set).
    filmstrip: bool,
    info_panel: bool,
}

fn new_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(1);
    format!(
        "{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    )
}

impl Tab {
    fn start() -> Tab {
        let s = crate::settings::Settings::load();
        Tab {
            id: new_id(),
            path: None,
            listing: Listing::default(),
            rot: 0,
            zoom: None,
            offset: Vec2::ZERO,
            frame: 0,
            frame_at: Instant::now(),
            file: None,
            edit: None,
            filmstrip: s.filmstrip,
            info_panel: s.info_panel,
        }
    }

    fn with(path: PathBuf) -> Tab {
        let mut t = Tab::start();
        t.show(path);
        t
    }

    /// Show another photo in this tab.
    fn show(&mut self, path: PathBuf) {
        let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
        if self.listing.dir != dir || self.listing.stale() || self.listing.index_of(&path).is_none()
        {
            self.listing = Listing::read(&dir);
        }
        self.file = std::fs::metadata(&path)
            .ok()
            .map(|m| (m.len(), m.modified().ok()));
        self.path = Some(path);
        self.edit = None;
        self.rot = 0;
        self.zoom = None;
        self.offset = Vec2::ZERO;
        self.frame = 0;
        self.frame_at = Instant::now();
    }

    fn title(&self) -> String {
        match &self.path {
            Some(p) => p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            None => tr!("tab.start"),
        }
    }

    fn index(&self) -> Option<usize> {
        self.listing.index_of(self.path.as_ref()?)
    }

    /// The photo `step` places away in the folder (wrapping around).
    fn neighbour(&self, step: isize) -> Option<PathBuf> {
        let n = self.listing.files.len() as isize;
        let i = self.index()? as isize;
        if n < 2 {
            return None;
        }
        Some(self.listing.files[(i + step).rem_euclid(n) as usize].clone())
    }
}

struct Slideshow {
    next_at: Instant,
    /// The window was full screen before (stays so after the slideshow).
    was_fullscreen: bool,
}

struct CtxMenu {
    pos: Pos2,
    fresh: bool,
}

pub struct App {
    settings: Settings,
    tabs: Vec<Tab>,
    active: usize,
    cache: Cache,
    instance: Option<Instance>,
    menu: Option<GlobalMenu<Action>>,
    dnd: Option<Dnd>,
    tabdrag: TabDrag,
    first_frame: bool,
    pending: Vec<Action>,
    file_dlg: Option<dialogs::Pending>,
    /// Main window, for opening file dialogs as its child.
    window: Option<w11ui::filechooser::WindowRef>,
    error: Option<String>,
    about: bool,
    /// Photo waiting for "Move to Trash?".
    confirm_delete: Option<PathBuf>,
    dont_ask: bool,
    toast: Option<(String, Instant)>,
    ctx_menu: Option<CtxMenu>,
    last_title: String,
    fullscreen: bool,
    slideshow: Option<Slideshow>,
    last_check: Instant,
    apps: Option<AppDb>,
    /// "Open with" list of the current photo: (path, apps).
    open_with: (Option<PathBuf>, Vec<DesktopApp>),
    copy_job: Option<Receiver<Result<egui::ColorImage, String>>>,
    /// Lists of the start page (recent photos, Pictures folder) and when they were read.
    start_data: Option<(Instant, crate::recent::StartData)>,
    start_job: Option<Receiver<crate::recent::StartData>>,
    view_rect: Rect,
    strip_reveal: bool,
    /// Last pointer movement (the controls hide in full screen when it rests).
    pointer_moved: Instant,
}

fn spawn_self(args: &[&std::ffi::OsStr]) -> std::io::Result<()> {
    use std::os::unix::process::CommandExt;
    let exe = std::env::current_exe()?;
    std::process::Command::new(exe)
        .args(args)
        .process_group(0)
        .spawn()
        .map(|_| ())
}

fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"))
}

/// `/home/me/x/y.png` -> `~/x/y.png`.
fn tilde(p: &Path) -> String {
    let h = home();
    match p.strip_prefix(&h) {
        Ok(r) if h != Path::new("/") => format!("~/{}", r.display()),
        _ => p.display().to_string(),
    }
}

/// A photo on the start page: thumbnail and name.
const START_TILE: Vec2 = vec2(140.0, 150.0);

/// Icon, title, hint and the Open button of the start page.
fn start_header(ui: &mut Ui, icon: f32, out: &mut Vec<Action>) {
    ui.add(
        egui::Image::new(egui::include_image!("../assets/wphotos.svg"))
            .fit_to_exact_size(vec2(icon, icon)),
    );
    use w11ui::tokens as tk;
    let c = tk::colors(ui.visuals());
    ui.add_space(tk::SPACE_16);
    ui.label(
        RichText::new(tr!("start.title"))
            .size(tk::TEXT_TITLE)
            .strong(),
    );
    ui.add_space(tk::SPACE_4);
    ui.label(RichText::new(tr!("start.hint")).color(c.text_secondary));
    ui.add_space(tk::SPACE_16);
    // the one accent button of the page
    if ui
        .add(w11ui::button::accent(tr!("act.open")).min_width(140.0))
        .clicked()
    {
        out.push(Action::Open);
    }
}

/// One photo of the start page; `true` when clicked.
fn start_tile(ui: &mut Ui, p: &Path, key: (usize, usize)) -> bool {
    let (rect, _) = ui.allocate_exact_size(START_TILE, Sense::hover());
    if !ui.is_rect_visible(rect) {
        return false;
    }
    let r = rect.shrink(4.0);
    if ui.rect_contains_pointer(r) {
        ui.painter()
            .rect_filled(r, 6.0, ui.visuals().widgets.hovered.weak_bg_fill);
    }
    let img_rect = Rect::from_min_size(r.min + vec2(6.0, 6.0), vec2(r.width() - 12.0, 100.0));
    // the whole photo, centred in its box (painted: no layout of its own in the wrapped row)
    let img = egui::Image::new(file_uri(p)).corner_radius(4.0);
    match img.load_for_size(ui.ctx(), img_rect.size()) {
        Ok(egui::load::TexturePoll::Ready { texture }) => {
            let k = (img_rect.width() / texture.size.x.max(1.0))
                .min(img_rect.height() / texture.size.y.max(1.0));
            img.paint_at(
                ui,
                Rect::from_center_size(img_rect.center(), texture.size * k),
            );
        }
        _ => {
            let c = ui.visuals().widgets.inactive.bg_fill;
            ui.painter()
                .rect_filled(img_rect.shrink2(vec2(20.0, 10.0)), 4.0, c);
        }
    }
    let name = p
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut job = egui::text::LayoutJob::simple_singleline(
        name,
        egui::FontId::proportional(12.5),
        ui.visuals().text_color(),
    );
    job.wrap = egui::text::TextWrapping::truncate_at_width(r.width() - 12.0);
    let g = ui.painter().layout_job(job);
    ui.painter().galley(
        pos2(r.center().x - g.size().x / 2.0, img_rect.max.y + 8.0),
        g,
        ui.visuals().text_color(),
    );
    // after the image, so that the click and the tooltip are ours
    ui.interact(r, Id::unique(("start_tile", key)), Sense::click())
        .on_hover_text(tilde(p))
        .clicked()
}

fn file_uri(p: &Path) -> String {
    // the image loaders of egui_extras and w11ui read the path as it is
    format!("file://{}", p.display())
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, settings: Settings, files: Vec<PathBuf>) -> Self {
        let ctx = &cc.egui_ctx;
        w11ui::style::install(ctx, &w11ui::style::Options::default());
        // Ctrl+= / Ctrl+- / Ctrl+0 zoom the photo, not the whole window
        ctx.options_mut(|o| o.zoom_with_keyboard = false);
        let menu = match GlobalMenu::start(ctx) {
            Ok(m) => Some(m),
            Err(e) => {
                eprintln!("DBusMenu: {e}");
                None
            }
        };
        let instance = match Instance::listen(crate::APP_ID, ctx) {
            Ok(i) => Some(i),
            Err(e) => {
                eprintln!("instance: {e}");
                None
            }
        };
        let mut app = App {
            settings,
            tabs: vec![Tab::start()],
            start_data: None,
            start_job: None,
            active: 0,
            cache: Cache::new(ctx),
            instance,
            menu,
            dnd: None,
            tabdrag: TabDrag::new(TAB_MIME),
            first_frame: true,
            pending: vec![],
            file_dlg: None,
            window: None,
            error: None,
            about: false,
            confirm_delete: None,
            dont_ask: false,
            toast: None,
            ctx_menu: None,
            last_title: String::new(),
            fullscreen: false,
            slideshow: None,
            last_check: Instant::now(),
            apps: None,
            open_with: (None, vec![]),
            copy_job: None,
            view_rect: Rect::NOTHING,
            strip_reveal: true,
            pointer_moved: Instant::now(),
        };
        for f in &files {
            app.open_path(f);
        }
        app
    }

    fn tab(&self) -> &Tab {
        &self.tabs[self.active]
    }

    fn tab_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.active]
    }

    fn path(&self) -> Option<PathBuf> {
        self.tab().path.clone()
    }

    /// The decoded photo of the active tab, if it is ready.
    fn pic(&mut self) -> Option<std::sync::Arc<Pic>> {
        let p = self.path()?;
        match self.cache.get(&p) {
            Slot::Ready(pic) => Some(pic.clone()),
            _ => None,
        }
    }

    /// Can the photo of this tab be edited? (a still photo, of a kind that can be written)
    fn can_edit(&mut self) -> bool {
        let Some(p) = self.path() else { return false };
        if folder::is_svg(&p) || !edit::can_save(&p) {
            return false;
        }
        self.pic().is_some_and(|pic| !pic.animated())
    }

    fn editing(&self) -> bool {
        self.tab().edit.is_some()
    }

    /// What the edit mode asks for.
    fn edit_out(&mut self, ctx: &egui::Context, out: edit::Out) {
        match out {
            edit::Out::None => {}
            edit::Out::Close => self.tab_mut().edit = None,
            edit::Out::Failed(e) => self.error = Some(tr!("err.save", e = e)),
            edit::Out::Saved { path, copy } => {
                if let Some(old) = self.path() {
                    self.cache.forget(&old);
                }
                self.cache.forget(&path);
                // the thumbnails (filmstrip, start page) of the file written
                ctx.forget_image(&file_uri(&path));
                let name = path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                crate::recent::add(&path);
                self.tab_mut().show(path);
                self.toast(if copy {
                    tr!("toast.saved_copy", name = name)
                } else {
                    tr!("toast.saved")
                });
            }
        }
    }

    fn toast(&mut self, s: String) {
        self.toast = Some((s, Instant::now()));
    }

    // -----------------------------------------------------------------------------------------
    // Tabs and files

    fn activate(&mut self, i: usize) {
        if i < self.tabs.len() {
            self.active = i;
            self.strip_reveal = true;
        }
    }

    /// Open a photo (or the first photo of a folder) in a tab of its own.
    fn open_path(&mut self, path: &Path) {
        let mut path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        if path.is_dir() {
            match Listing::read(&path).files.first() {
                Some(f) => path = f.clone(),
                None => {
                    self.error = Some(tr!("err.no_photos", p = tilde(&path)));
                    return;
                }
            }
        }
        if !path.exists() {
            self.error = Some(tr!("err.missing", p = tilde(&path)));
            return;
        }
        crate::recent::add(&path);
        self.start_data = None;
        if let Some(i) = self
            .tabs
            .iter()
            .position(|t| t.path.as_deref() == Some(path.as_path()))
        {
            self.activate(i);
            return;
        }
        if self.tab().path.is_none() {
            self.tab_mut().show(path);
            let a = self.active;
            self.activate(a);
        } else {
            self.tabs.push(Tab::with(path));
            self.activate(self.tabs.len() - 1);
        }
    }

    /// Move the active tab to another photo of its folder.
    fn go(&mut self, path: PathBuf) {
        self.tab_mut().show(path);
        self.strip_reveal = true;
    }

    fn step(&mut self, step: isize) {
        if let Some(p) = self.tab().neighbour(step) {
            self.go(p);
        }
    }

    fn go_end(&mut self, last: bool) {
        let f = &self.tab().listing.files;
        let p = if last { f.last() } else { f.first() };
        if let Some(p) = p.cloned() {
            self.go(p);
        }
    }

    fn close_tab(&mut self, ctx: &egui::Context, i: usize) {
        if i >= self.tabs.len() {
            return;
        }
        self.tabs.remove(i);
        if self.tabs.is_empty() {
            // last tab: the window goes, like the other apps
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            self.tabs.push(Tab::start());
            self.active = 0;
            return;
        }
        let a = if self.active > i || self.active >= self.tabs.len() {
            self.active.saturating_sub(1)
        } else {
            self.active
        };
        self.activate(a.min(self.tabs.len() - 1));
    }

    /// Tab dragged out to nowhere: a new window of its own.
    fn tear_off(&mut self, ctx: &egui::Context, i: usize) {
        if i >= self.tabs.len() || self.tabs.len() < 2 {
            return;
        }
        // a start page: a new window shows one too
        let r = match &self.tabs[i].path {
            Some(p) => spawn_self(&[crate::NEW_WINDOW_ARG.as_ref(), p.as_os_str()]),
            None => spawn_self(&[crate::NEW_WINDOW_ARG.as_ref()]),
        };
        if let Err(e) = r {
            eprintln!("tear off: {e}");
            return;
        }
        self.close_tab(ctx, i);
    }

    /// What to do after a step of dragging a tab (see `w11ui::tabdrag`).
    fn tab_outcome(&mut self, ctx: &egui::Context, o: Outcome) {
        let find = |tabs: &[Tab], id: &str| tabs.iter().position(|t| t.id == id);
        match o {
            Outcome::Received { at, payload } => {
                // an empty path is a start page
                if payload.is_empty() {
                    let at = at.min(self.tabs.len());
                    self.tabs.insert(at, Tab::start());
                    self.activate(at);
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                    return;
                }
                let p = PathBuf::from(payload);
                if !p.is_file() {
                    return;
                }
                if self.tabs.len() == 1 && self.tabs[0].path.is_none() {
                    self.tabs.clear();
                }
                let mut at = at.min(self.tabs.len());
                if let Some(j) = self.tabs.iter().position(|t| t.path.as_ref() == Some(&p)) {
                    self.tabs.remove(j);
                    if j < at {
                        at -= 1;
                    }
                }
                self.tabs.insert(at, Tab::with(p));
                self.activate(at);
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
            Outcome::Reorder { id, to } => {
                if let Some(from) = find(&self.tabs, &id) {
                    let to = w11ui::tabdrag::reorder_target(from, to, self.tabs.len());
                    let t = self.tabs.remove(from);
                    self.tabs.insert(to, t);
                    self.activate(to);
                }
            }
            // another window has the tab now
            Outcome::Gone { id } => {
                if let Some(i) = find(&self.tabs, &id) {
                    self.close_tab(ctx, i);
                }
            }
            Outcome::Detach { id, .. } => {
                if let Some(i) = find(&self.tabs, &id) {
                    self.tear_off(ctx, i);
                }
            }
        }
    }

    fn open_dialog(&mut self, ctx: &egui::Context) {
        if self.file_dlg.is_some() {
            return;
        }
        let start = self
            .path()
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| {
                let pics = home().join("Pictures");
                if pics.is_dir() { pics } else { home() }
            });
        self.file_dlg = Some(dialogs::open(ctx, &start, &tr!("act.open"), self.window));
    }

    fn poll_file_dialog(&mut self, ctx: &egui::Context) {
        let Some(p) = &mut self.file_dlg else { return };
        let Some(paths) = p.poll(ctx) else { return };
        self.file_dlg = None;
        for f in paths {
            self.open_path(&f);
        }
    }

    // -----------------------------------------------------------------------------------------
    // Zoom

    /// Size of the (turned) photo in pixels.
    fn turned_size(pic: &Pic, rot: u8) -> Vec2 {
        let [w, h] = pic.size;
        if rot % 2 == 1 {
            vec2(h as f32, w as f32)
        } else {
            vec2(w as f32, h as f32)
        }
    }

    /// Zoom that fits the photo in the view (never above 100 %, except for drawings).
    fn fit_zoom(&self, ctx: &egui::Context, pic: &Pic, rot: u8, svg: bool) -> f32 {
        let s = Self::turned_size(pic, rot).max(vec2(1.0, 1.0));
        let ppp = ctx.pixels_per_point();
        let view = self.view_rect.size() - vec2(if self.fullscreen { 0.0 } else { 24.0 }, 0.0);
        let z = (view.x / s.x).min(view.y / s.y).max(0.0) * ppp;
        if svg { z } else { z.min(1.0) }
    }

    fn zoom_now(&mut self, ctx: &egui::Context) -> Option<f32> {
        let pic = self.pic()?;
        let t = self.tab();
        let svg = t.path.as_deref().is_some_and(folder::is_svg);
        Some(
            t.zoom
                .unwrap_or_else(|| self.fit_zoom(ctx, &pic, t.rot, svg)),
        )
    }

    /// Zoom to `z`, keeping the photo point under `anchor` (screen) where it is.
    fn zoom_to(&mut self, ctx: &egui::Context, z: f32, anchor: Option<Pos2>) {
        let Some(cur) = self.zoom_now(ctx) else {
            return;
        };
        let z = z.clamp(MIN_ZOOM, MAX_ZOOM);
        let c = self.view_rect.center();
        let a = anchor
            .filter(|a| self.view_rect.contains(*a))
            .map_or(Vec2::ZERO, |a| a - c);
        let t = self.tab_mut();
        t.offset = a - (a - t.offset) * (z / cur);
        t.zoom = Some(z);
    }

    fn zoom_step(&mut self, ctx: &egui::Context, up: bool) {
        let Some(cur) = self.zoom_now(ctx) else {
            return;
        };
        let z = if up {
            ZOOM_STEPS
                .iter()
                .copied()
                .find(|&s| s > cur * 1.01)
                .unwrap_or(MAX_ZOOM)
        } else {
            ZOOM_STEPS
                .iter()
                .rev()
                .copied()
                .find(|&s| s < cur / 1.01)
                .unwrap_or(MIN_ZOOM)
        };
        self.zoom_to(ctx, z, None);
    }

    fn fit(&mut self) {
        let t = self.tab_mut();
        t.zoom = None;
        t.offset = Vec2::ZERO;
    }

    // -----------------------------------------------------------------------------------------
    // Actions

    fn set_fullscreen(&mut self, ctx: &egui::Context, on: bool) {
        self.fullscreen = on;
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(on));
        self.fit();
    }

    fn start_slideshow(&mut self, ctx: &egui::Context) {
        if self.tab().path.is_none() {
            return;
        }
        self.slideshow = Some(Slideshow {
            next_at: Instant::now()
                + Duration::from_secs(self.settings.slideshow_secs.max(1) as u64),
            was_fullscreen: self.fullscreen,
        });
        if !self.fullscreen {
            self.set_fullscreen(ctx, true);
        }
        self.pointer_moved = Instant::now() - Duration::from_secs(10);
    }

    fn stop_slideshow(&mut self, ctx: &egui::Context) {
        if let Some(s) = self.slideshow.take() {
            if !s.was_fullscreen {
                self.set_fullscreen(ctx, false);
            }
        }
    }

    fn apps_for_current(&mut self) -> &[DesktopApp] {
        let p = self.path();
        if self.open_with.0 != p {
            let apps = match &p {
                Some(p) => {
                    let db = self.apps.get_or_insert_with(AppDb::load);
                    let mime = w11ui::xdg::mime_of(p);
                    db.apps_for(&mime)
                        .into_iter()
                        .filter(|a| !a.no_display && a.id != "wphotos.desktop")
                        .cloned()
                        .collect()
                }
                None => vec![],
            };
            self.open_with = (p, apps);
        }
        &self.open_with.1
    }

    /// Move the photo to the Trash and show the next one.
    fn delete_now(&mut self, path: &Path) {
        if let Err(e) = trash::delete(path) {
            self.error = Some(tr!("err.trash", p = tilde(path), e = e.to_string()));
            return;
        }
        self.cache.forget(path);
        for i in 0..self.tabs.len() {
            let t = &self.tabs[i];
            if t.path.as_deref() != Some(path) {
                continue;
            }
            let idx = t.index().unwrap_or(0);
            let dir = t.listing.dir.clone();
            let listing = Listing::read(&dir);
            let next = listing.files.get(idx).or(listing.files.last()).cloned();
            let t = &mut self.tabs[i];
            t.listing = listing;
            match next {
                Some(n) => t.show(n),
                None => *t = Tab::start(),
            }
        }
        self.strip_reveal = true;
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.toast(tr!("toast.trashed", name = name));
    }

    fn copy_image(&mut self, ctx: &egui::Context) {
        let Some(p) = self.path() else { return };
        if self.copy_job.is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let c = ctx.clone();
        std::thread::spawn(move || {
            let r = crate::loader::decode(&p, 16384).map(|mut d| d.frames.swap_remove(0).0);
            let _ = tx.send(r);
            c.request_repaint();
        });
        self.copy_job = Some(rx);
    }

    fn poll_copy(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.copy_job else { return };
        let Ok(r) = rx.try_recv() else { return };
        self.copy_job = None;
        match r {
            Ok(img) => {
                ctx.copy_image(img);
                self.toast(tr!("toast.copied"));
            }
            Err(e) => self.error = Some(e),
        }
    }

    fn run(&mut self, ctx: &egui::Context, a: Action) {
        use Action::*;
        let has = self.tab().path.is_some();
        // the edit mode is open: only what leaves the photo as it is
        if self.editing()
            && !matches!(
                a,
                Open | NewWindow
                    | CloseTab
                    | CloseWindow
                    | SetLanguage(_)
                    | About
                    | NextTab
                    | PrevTab
            )
        {
            return;
        }
        match a {
            Edit => {
                if self.can_edit() {
                    let p = self.path().unwrap_or_default();
                    self.slideshow = None;
                    self.tab_mut().edit = Some(Box::new(Editor::new(ctx, &p)));
                }
            }
            Open => self.open_dialog(ctx),
            NewWindow => {
                let _ = spawn_self(&[crate::NEW_WINDOW_ARG.as_ref()]);
            }
            _ if !has
                && !matches!(
                    a,
                    CloseTab
                        | CloseWindow
                        | ToggleFilmstrip
                        | ToggleInfo
                        | Fullscreen
                        | SetLanguage(_)
                        | About
                        | NextTab
                        | PrevTab
                ) => {}
            OpenWith(i) => {
                let p = self.path().unwrap_or_default();
                if let Some(app) = self.apps_for_current().get(i).cloned() {
                    if let Err(e) = w11ui::xdg::launch(&app, &[p]) {
                        self.error = Some(tr!("err.launch", app = app.name, e = e.to_string()));
                    }
                }
            }
            OpenFolder => {
                if let Some(p) = self.path() {
                    w11ui::xdg::show_in_folder(&p);
                }
            }
            Delete => {
                if let Some(p) = self.path() {
                    if self.settings.confirm_delete {
                        self.dont_ask = false;
                        self.confirm_delete = Some(p);
                    } else {
                        self.delete_now(&p);
                    }
                }
            }
            CloseTab => {
                let i = self.active;
                self.close_tab(ctx, i);
            }
            CloseWindow => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            CopyImage => self.copy_image(ctx),
            CopyPath => {
                if let Some(p) = self.path() {
                    ctx.copy_text(p.display().to_string());
                    self.toast(tr!("toast.path_copied"));
                }
            }
            RotateLeft | RotateRight => {
                let t = self.tab_mut();
                t.rot = (t.rot + if a == RotateLeft { 3 } else { 1 }) % 4;
                t.offset = Vec2::ZERO;
                if t.zoom.is_some() {
                    t.offset = Vec2::ZERO;
                }
            }
            Prev => self.step(-1),
            Next => self.step(1),
            First => self.go_end(false),
            Last => self.go_end(true),
            ZoomIn => self.zoom_step(ctx, true),
            ZoomOut => self.zoom_step(ctx, false),
            Fit => self.fit(),
            Actual => {
                let pointer = ctx.input(|i| i.pointer.hover_pos());
                self.zoom_to(ctx, 1.0, pointer);
            }
            // this tab only; the choice is kept for the tabs opened next
            ToggleFilmstrip => {
                let t = self.tab_mut();
                t.filmstrip = !t.filmstrip;
                self.settings.filmstrip = self.tab().filmstrip;
                self.settings.save();
                self.strip_reveal = true;
            }
            ToggleInfo => {
                let t = self.tab_mut();
                t.info_panel = !t.info_panel;
                self.settings.info_panel = self.tab().info_panel;
                self.settings.save();
            }
            Fullscreen => {
                if self.slideshow.is_some() {
                    self.slideshow = None;
                }
                let on = !self.fullscreen;
                self.set_fullscreen(ctx, on);
            }
            Slideshow => {
                if self.slideshow.is_some() {
                    self.stop_slideshow(ctx);
                } else {
                    self.start_slideshow(ctx);
                }
            }
            SetLanguage(i) => {
                if let Some((code, _)) = w11ui::i18n::LANGUAGES.get(i) {
                    w11ui::i18n::set(code);
                    self.settings.language = code.to_string();
                    self.settings.save();
                }
            }
            About => self.about = true,
            NextTab => {
                let n = self.tabs.len();
                self.activate((self.active + 1) % n);
            }
            PrevTab => {
                let n = self.tabs.len();
                self.activate((self.active + n - 1) % n);
            }
        }
        ctx.request_repaint();
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        use Action::*;
        let c = Modifiers::COMMAND;
        let cs = Modifiers::COMMAND | Modifiers::SHIFT;
        let n = Modifiers::NONE;
        // the more specific ones first: Ctrl+N would also match Ctrl+Shift+N
        let list: Vec<(Modifiers, Key, Action)> = vec![
            (cs, Key::N, NewWindow),
            (cs, Key::W, CloseWindow),
            (cs, Key::C, CopyPath),
            (cs, Key::Tab, PrevTab),
            (c, Key::O, Open),
            (c, Key::W, CloseTab),
            (c, Key::C, CopyImage),
            (c, Key::E, Edit),
            (c, Key::L, RotateLeft),
            (c, Key::R, RotateRight),
            (c, Key::Plus, ZoomIn),
            (c, Key::Equals, ZoomIn),
            (c, Key::Minus, ZoomOut),
            (c, Key::Num0, Fit),
            (c, Key::Num1, Actual),
            (c, Key::Tab, NextTab),
            (c, Key::PageDown, NextTab),
            (c, Key::PageUp, PrevTab),
            (Modifiers::ALT, Key::Enter, ToggleInfo),
            (n, Key::ArrowLeft, Prev),
            (n, Key::ArrowRight, Next),
            (n, Key::PageUp, Prev),
            (n, Key::PageDown, Next),
            (n, Key::Home, First),
            (n, Key::End, Last),
            (n, Key::Delete, Delete),
            (n, Key::F11, Fullscreen),
            (n, Key::F5, Slideshow),
            (n, Key::I, ToggleInfo),
            (n, Key::Plus, ZoomIn),
            (n, Key::Equals, ZoomIn),
            (n, Key::Minus, ZoomOut),
        ];
        let mut out = vec![];
        let esc = ctx.input_mut(|i| {
            for (m, k, a) in &list {
                if i.consume_shortcut(&KeyboardShortcut::new(*m, *k)) {
                    out.push(*a);
                }
            }
            i.consume_key(n, Key::Escape)
        });
        if esc && self.ctx_menu.is_none() {
            if self.slideshow.is_some() {
                self.stop_slideshow(ctx);
            } else if self.fullscreen {
                self.set_fullscreen(ctx, false);
            }
        }
        self.pending.extend(out);
    }

    fn menu_state(&mut self) -> MenuState {
        let open_with = self
            .apps_for_current()
            .iter()
            .map(|a| a.name.clone())
            .collect();
        let can_edit = self.can_edit();
        MenuState {
            has_photo: self.tab().path.is_some(),
            editing: self.editing(),
            can_edit,
            open_with,
            filmstrip: self.tab().filmstrip,
            info: self.tab().info_panel,
            fullscreen: self.fullscreen,
            lang: w11ui::i18n::current(),
        }
    }

    /// Photos changed or gone on disk; folders that changed.
    fn check_files(&mut self, ctx: &egui::Context) {
        if self.last_check.elapsed() < Duration::from_millis(1000) {
            return;
        }
        self.last_check = Instant::now();
        for i in 0..self.tabs.len() {
            let Some(p) = self.tabs[i].path.clone() else {
                continue;
            };
            if self.cache.changed(&p) {
                self.cache.forget(&p);
                ctx.forget_image(&file_uri(&p));
                let t = &mut self.tabs[i];
                t.file = std::fs::metadata(&p)
                    .ok()
                    .map(|m| (m.len(), m.modified().ok()));
                ctx.request_repaint();
            }
            if self.tabs[i].listing.stale() {
                let dir = self.tabs[i].listing.dir.clone();
                self.tabs[i].listing = Listing::read(&dir);
                ctx.request_repaint();
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Frame

impl eframe::App for App {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        if let Some(d) = &mut self.dnd {
            d.fix_input(raw);
        }
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if self.first_frame {
            self.first_frame = false;
            match Dnd::new(frame, &ctx) {
                Ok(d) => self.dnd = Some(d),
                Err(e) => eprintln!("{e}"),
            }
        }
        if let Some(m) = &mut self.menu {
            m.attach(frame);
            self.pending.extend(m.poll());
        }
        w11ui::sysconf::poll(&ctx);

        // photos from a later `wphotos FILE…`
        let mut raise = false;
        if let Some(inst) = &mut self.instance {
            inst.set_focused(ctx.input(|i| i.focused));
            // open one of these again: it comes to this window
            inst.set_open(self.tabs.iter().filter_map(|t| t.path.as_deref()));
            for args in inst.poll_raise(&ctx, frame) {
                raise = true;
                for a in args {
                    self.open_path(Path::new(&a));
                }
            }
        }
        if raise {
            ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(
                egui::UserAttentionType::Informational,
            ));
        }
        // the compositor may leave full screen on its own
        if let Some(fs) = ctx.input(|i| i.viewport().fullscreen) {
            if fs != self.fullscreen && ctx.cumulative_frame_nr() > 2 {
                self.fullscreen = fs;
                if !fs {
                    self.slideshow = None;
                }
            }
        }

        let modal = self.error.is_some() || self.about || self.confirm_delete.is_some();
        if !modal {
            let a = self.active;
            match self.tabs[a].edit.as_mut() {
                Some(e) => {
                    let o = e.keys(&ctx);
                    self.edit_out(&ctx, o);
                }
                None => self.shortcuts(&ctx),
            }
        }
        self.handle_drops(&ctx);
        self.window = w11ui::filechooser::WindowRef::from_frame(frame);
        self.poll_file_dialog(&ctx);
        self.poll_copy(&ctx);
        for a in std::mem::take(&mut self.pending) {
            self.run(&ctx, a);
        }
        self.active = self.active.min(self.tabs.len() - 1);
        self.check_files(&ctx);
        self.slideshow_tick(&ctx);
        let shown: Vec<PathBuf> = self.tabs.iter().filter_map(|t| t.path.clone()).collect();
        let shown_ref: Vec<&Path> = shown.iter().map(PathBuf::as_path).collect();
        self.cache.poll(&ctx, &shown_ref);
        ctx.request_repaint_after(Duration::from_millis(1000));
        if ctx.input(|i| i.pointer.delta() != Vec2::ZERO) {
            self.pointer_moved = Instant::now();
        }

        let mut out: Vec<Action> = vec![];
        let has = self.tab().path.is_some();
        let menus = menu::build(&self.menu_state());
        let bg_edit = if ui.visuals().dark_mode {
            Color32::from_gray(28)
        } else {
            Color32::from_gray(243)
        };
        if self.editing() {
            // the edit mode: its own bars instead of the viewer's
            if self.fullscreen {
                self.set_fullscreen(&ctx, false);
            }
            self.title_bar(ui);
            let a = self.active;
            if let Some(e) = self.tabs.get_mut(a).and_then(|t| t.edit.as_mut()) {
                let o = e.ui(ui, bg_edit);
                self.edit_out(&ctx, o);
            }
        } else if !self.fullscreen {
            self.title_bar(ui);
            self.tool_bar(ui, &menus, &mut out);
            if has {
                self.status_bar(ui, &mut out);
                if self.tab().filmstrip {
                    self.filmstrip(ui);
                }
                if self.tab().info_panel {
                    self.info_panel(ui, &mut out);
                }
            }
        }
        let bg = if self.fullscreen {
            Color32::BLACK
        } else if ui.visuals().dark_mode {
            Color32::from_gray(28)
        } else {
            Color32::from_gray(243)
        };
        if !self.editing() {
            let r = egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(bg))
                .show(ui, |ui| {
                    if has {
                        self.view(ui, &mut out);
                    } else {
                        self.start_page(ui, &mut out);
                    }
                });
            self.view_rect = r.response.rect;
        }
        self.context_menu(&ctx, &menus, &mut out);
        self.toast_ui(&ctx);
        self.dialogs(&ctx);
        self.pending.extend(out);

        // built again: this frame may have changed the tab (a click on the tab bar)
        if self.menu.is_some() {
            let menus = menu::build(&self.menu_state());
            if let Some(m) = &mut self.menu {
                m.set(menu::global(&menus));
            }
        }
        // decode the neighbours ahead
        if let Some(t) = self.tabs.get(self.active) {
            let next: Vec<PathBuf> = [1, -1].iter().filter_map(|s| t.neighbour(*s)).collect();
            if self.pic().is_some() {
                for p in next {
                    self.cache.prefetch(&p);
                }
            }
        }

        if !self.fullscreen {
            w11ui::chrome::window_frame(ui);
        }
        let title = tr!("app.title", name = self.tab().title());
        if title != self.last_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.last_title = title;
        }
        if !self.pending.is_empty() {
            ctx.request_repaint();
        }
    }
}

impl App {
    fn slideshow_tick(&mut self, ctx: &egui::Context) {
        let Some(s) = &self.slideshow else { return };
        let now = Instant::now();
        if now >= s.next_at {
            // wait for the photo being shown before counting the next interval
            if self.pic().is_none() && self.tab().path.is_some() {
                ctx.request_repaint_after(Duration::from_millis(100));
                return;
            }
            self.step(1);
            if let Some(s) = &mut self.slideshow {
                s.next_at = now + Duration::from_secs(self.settings.slideshow_secs.max(1) as u64);
            }
        }
        if let Some(s) = &self.slideshow {
            ctx.request_repaint_after(s.next_at.saturating_duration_since(now));
        }
    }

    fn handle_drops(&mut self, ctx: &egui::Context) {
        let mut paths: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .filter(|p| !p.as_os_str().is_empty())
                .collect()
        });
        let events = match &mut self.dnd {
            Some(d) => {
                self.tabdrag.accept(ctx, d);
                d.poll()
            }
            None => vec![],
        };
        for ev in events {
            match self.tabdrag.event(ctx, ev) {
                Ok(Some(o)) => self.tab_outcome(ctx, o),
                Ok(None) => {}
                Err(DndEvent::Drop { paths: p, .. }) => paths.extend(p),
                Err(_) => {}
            }
        }
        let tabs = &self.tabs;
        let out = self.tabdrag.tick(ctx, self.dnd.as_mut(), |id| {
            let t = tabs.iter().find(|t| t.id == id)?;
            // the start page travels as an empty path
            Some(
                t.path
                    .as_ref()
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            )
        });
        if let Some(o) = out {
            self.tab_outcome(ctx, o);
        }
        let mut opened = false;
        for p in paths {
            if p.is_dir() || folder::is_image(&p) {
                self.open_path(&p);
                opened = true;
            }
        }
        if opened {
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
    }

    fn title_bar(&mut self, ui: &mut Ui) {
        let titles: Vec<(String, Option<String>, String)> = self
            .tabs
            .iter()
            .map(|t| {
                (
                    t.title(),
                    t.path.as_ref().map(|p| tilde(p)),
                    t.path.as_deref().map(folder::ext_of).unwrap_or_default(),
                )
            })
            .collect();
        let strip = w11ui::chrome::title_bar(ui, "titlebar", |ui| {
            let tabs: Vec<w11ui::tabs::Tab<'_>> = titles
                .iter()
                .map(|(t, tip, ext)| w11ui::tabs::Tab {
                    title: t,
                    tooltip: tip.as_deref(),
                    icon: if ext.is_empty() {
                        TabIcon::Line(Icon::Pictures, None)
                    } else {
                        TabIcon::File(FileKind::Image, ext.clone())
                    },
                    modified: false,
                })
                .collect();
            w11ui::tabs::tab_strip_ex(ui, &tabs, self.active, 80.0, self.tabdrag.drop_x())
        });
        let ctx = ui.ctx().clone();
        self.tabdrag.after_strip(&ctx, &strip, self.dnd.is_some());
        for ev in strip.events {
            match ev {
                TabEvent::Select(i) => {
                    if i != self.active {
                        self.activate(i);
                    }
                }
                TabEvent::Close(i) => self.close_tab(&ctx, i),
                // "+": a new tab with the start page, as in the other apps with tabs
                TabEvent::New => {
                    self.tabs.push(Tab::start());
                    self.activate(self.tabs.len() - 1);
                }
                TabEvent::Move(from, to) => {
                    if from < self.tabs.len() && to < self.tabs.len() {
                        let t = self.tabs.remove(from);
                        self.tabs.insert(to, t);
                        self.active = to;
                    }
                }
                TabEvent::DragOut(i) => {
                    let id = self.tabs.get(i).map(|t| t.id.clone());
                    if let Some(id) = id {
                        if let Some(o) = self.tabdrag.begin(&ctx, self.dnd.as_ref(), id) {
                            self.tab_outcome(&ctx, o);
                        }
                    }
                }
            }
        }
    }

    /// Menu bar (unless Plasma's Global Menu shows it) and, on the right, the photo's commands.
    fn tool_bar(&mut self, ui: &mut Ui, menus: &[(String, Vec<Entry>)], out: &mut Vec<Action>) {
        let global = self.menu.as_ref().is_some_and(|m| m.is_shown());
        let has = self.tab().path.is_some();
        let info = self.tab().info_panel;
        let can_edit = self.can_edit();
        // Toolbar: 36 high, 12 at both ends (no sidebar); the commands on the right are laid
        // out first, the menu bar gets what is left (rule "Khoảng cách" §5)
        egui::Panel::top("toolbar")
            .exact_size(w11ui::tokens::TOOLBAR_H)
            .frame(
                egui::Frame::new()
                    .fill(ui.visuals().panel_fill)
                    .inner_margin(w11ui::tokens::margin_bar_single()),
            )
            .show_separator_line(true)
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = w11ui::tokens::SPACE_2;
                        ui.add_enabled_ui(has, |ui| {
                            let b = |ui: &mut Ui, i: PIcon, tip: String, keys: &str, on: bool| {
                                let tip = if keys.is_empty() {
                                    tip
                                } else {
                                    format!("{tip} ({keys})")
                                };
                                draw::button(ui, i, &tip, on).clicked()
                            };
                            if b(ui, PIcon::W(Icon::Info), tr!("act.info"), "I", info) {
                                out.push(Action::ToggleInfo);
                            }
                            if b(ui, PIcon::Play, tr!("act.slideshow"), "F5", false) {
                                out.push(Action::Slideshow);
                            }
                            separator(ui);
                            if b(ui, PIcon::W(Icon::Delete), tr!("act.delete"), "Del", false) {
                                out.push(Action::Delete);
                            }
                            if b(ui, PIcon::W(Icon::Copy), tr!("act.copy"), "Ctrl+C", false) {
                                out.push(Action::CopyImage);
                            }
                            separator(ui);
                            if b(
                                ui,
                                PIcon::RotateRight,
                                tr!("act.rotate_right"),
                                "Ctrl+R",
                                false,
                            ) {
                                out.push(Action::RotateRight);
                            }
                            if b(
                                ui,
                                PIcon::RotateLeft,
                                tr!("act.rotate_left"),
                                "Ctrl+L",
                                false,
                            ) {
                                out.push(Action::RotateLeft);
                            }
                            separator(ui);
                            ui.add_enabled_ui(can_edit, |ui| {
                                if b(ui, PIcon::Edit, tr!("act.edit"), "Ctrl+E", false) {
                                    out.push(Action::Edit);
                                }
                            });
                        });
                        if !global {
                            ui.with_layout(egui::Layout::left_to_right(Align::Center), |ui| {
                                // the menus keep the usual 8 between them, not the buttons' 2
                                ui.spacing_mut().item_spacing.x = w11ui::tokens::SPACE_8;
                                egui::MenuBar::new().ui(ui, |ui| {
                                    for (label, entries) in menus {
                                        ui.menu_button(label.replace('_', ""), |ui| {
                                            ctxmenu::begin(ui);
                                            entries_ui(ui, entries, out);
                                        });
                                    }
                                });
                            });
                        }
                    });
                });
            });
    }

    /// Bottom bar: where the photo is in its folder, its size, and the zoom.
    fn status_bar(&mut self, ui: &mut Ui, out: &mut Vec<Action>) {
        let ctx = ui.ctx().clone();
        let pic = self.pic();
        let zoom = self.zoom_now(&ctx);
        let t = self.tab();
        let pos = match t.index() {
            Some(i) => format!("{} / {}", i + 1, t.listing.files.len()),
            None => String::new(),
        };
        let mut parts = vec![];
        if let Some(p) = &pic {
            parts.push(format!("{} × {}", p.size[0], p.size[1]));
        }
        if let Some((n, _)) = t.file {
            parts.push(meta::human_size(n));
        }
        let fit = t.zoom.is_none();
        let filmstrip = self.tab().filmstrip;
        w11ui::chrome::status_bar(ui, "status", |ui| {
            let weak = ui.visuals().weak_text_color();
            if !pos.is_empty() {
                ui.label(RichText::new(&pos).color(ui.visuals().text_color()));
                w11ui::tokens::vsep(ui);
            }
            ui.label(RichText::new(parts.join("   ")).color(weak));
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                if draw::status_button(
                    ui,
                    PIcon::Fullscreen,
                    &format!("{} (F11)", tr!("act.fullscreen")),
                    false,
                )
                .clicked()
                {
                    out.push(Action::Fullscreen);
                }
                if draw::status_button(ui, PIcon::Filmstrip, &tr!("act.filmstrip"), filmstrip)
                    .clicked()
                {
                    out.push(Action::ToggleFilmstrip);
                }
                separator(ui);
                if draw::status_button(
                    ui,
                    PIcon::Actual,
                    &format!("{} (Ctrl+1)", tr!("act.actual")),
                    zoom == Some(1.0) && !fit,
                )
                .clicked()
                {
                    out.push(Action::Actual);
                }
                if draw::status_button(ui, PIcon::Fit, &format!("{} (Ctrl+0)", tr!("act.fit")), fit)
                    .clicked()
                {
                    out.push(Action::Fit);
                }
                separator(ui);
                if draw::status_button(
                    ui,
                    PIcon::ZoomIn,
                    &format!("{} (Ctrl++)", tr!("act.zoom_in")),
                    false,
                )
                .clicked()
                {
                    out.push(Action::ZoomIn);
                }
                let z = zoom.map_or(String::new(), |z| format!("{:.0} %", z * 100.0));
                ui.add_sized(
                    vec2(52.0, 24.0),
                    egui::Label::new(RichText::new(z).monospace().size(12.0)),
                );
                if draw::status_button(
                    ui,
                    PIcon::ZoomOut,
                    &format!("{} (Ctrl+-)", tr!("act.zoom_out")),
                    false,
                )
                .clicked()
                {
                    out.push(Action::ZoomOut);
                }
            });
        });
    }

    /// The photos of the folder in a row; the current one is outlined.
    fn filmstrip(&mut self, ui: &mut Ui) {
        let t = &self.tabs[self.active];
        let files = t.listing.files.clone();
        let cur = t.index();
        let reveal = std::mem::take(&mut self.strip_reveal);
        let mut go = None;
        let accent = w11ui::style::accent(ui.visuals());
        egui::Panel::bottom("filmstrip")
            .exact_size(STRIP_CELL + 16.0)
            .frame(
                egui::Frame::new()
                    .fill(ui.visuals().panel_fill)
                    .inner_margin(egui::Margin::symmetric(8, 8)),
            )
            .show_separator_line(true)
            .show(ui, |ui| {
                let total = files.len() as f32 * STRIP_CELL;
                // a short row is centred
                let pad = ((ui.available_width() - total) / 2.0).max(0.0);
                egui::ScrollArea::horizontal()
                    .id_salt(("strip", &self.tabs[self.active].listing.dir))
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                    .show_viewport(ui, |ui, vp| {
                        let origin = ui.max_rect().min + vec2(pad, 0.0);
                        ui.set_min_size(vec2(total + pad, STRIP_CELL));
                        let first = ((vp.min.x - pad) / STRIP_CELL).floor().max(0.0) as usize;
                        let last = (((vp.max.x - pad) / STRIP_CELL).ceil().max(0.0) as usize + 1)
                            .min(files.len());
                        let cell = |i: usize| {
                            Rect::from_min_size(
                                origin + vec2(i as f32 * STRIP_CELL, 0.0),
                                vec2(STRIP_CELL, STRIP_CELL),
                            )
                            .shrink(3.0)
                        };
                        if reveal {
                            if let Some(c) = cur {
                                ui.scroll_to_rect(cell(c), Some(Align::Center));
                            }
                        }
                        for (i, f) in files.iter().enumerate().take(last).skip(first) {
                            let r = cell(i);
                            let sel = Some(i) == cur;
                            let hovered = ui.rect_contains_pointer(r);
                            let v = ui.visuals();
                            if hovered && !sel {
                                ui.painter().rect_filled(
                                    r.expand(2.0),
                                    w11ui::tokens::RADIUS_MD,
                                    w11ui::tokens::colors(v).subtle_hover,
                                );
                            }
                            let img = egui::Image::new(file_uri(f))
                                .maintain_aspect_ratio(true)
                                .corner_radius(4.0)
                                .show_loading_spinner(false);
                            ui.put(r.shrink(2.0), img);
                            if sel {
                                ui.painter().rect_stroke(
                                    r.expand(1.0),
                                    6.0,
                                    egui::Stroke::new(2.5, accent),
                                    egui::StrokeKind::Outside,
                                );
                            }
                            // after the image, so that the click and the tooltip are ours
                            let resp = ui.interact(r, Id::unique(("thumb", i)), Sense::click());
                            if resp
                                .on_hover_text(f.file_name().unwrap_or_default().to_string_lossy())
                                .clicked()
                            {
                                go = Some(f.clone());
                            }
                        }
                    });
            });
        if let Some(p) = go {
            self.go(p);
        }
    }

    fn info_panel(&mut self, ui: &mut Ui, out: &mut Vec<Action>) {
        let pic = self.pic();
        let t = self.tab();
        let Some(path) = t.path.clone() else { return };
        let file = t.file;
        egui::Panel::right("info")
            .resizable(true)
            .default_size(300.0)
            .size_range(220.0..=520.0)
            .frame(
                egui::Frame::new()
                    .fill(ui.visuals().panel_fill)
                    .inner_margin(w11ui::tokens::margin_pane()),
            )
            .show(ui, |ui| {
                let ui = &mut w11ui::chrome::contained(ui); // chỉ người dùng đổi cỡ panel
                use w11ui::tokens as tk;
                egui::ScrollArea::vertical().show(ui, |ui| {
                    ui.label(
                        RichText::new(tr!("info.title"))
                            .strong()
                            .size(tk::TEXT_SUBTITLE),
                    );
                    ui.add_space(tk::SPACE_12);
                    let name = path
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned();
                    ui.add(egui::Label::new(RichText::new(name).strong()).wrap());
                    ui.add_space(tk::SPACE_8);
                    let row = |ui: &mut Ui, k: String, v: String| {
                        ui.label(
                            RichText::new(k)
                                .size(tk::TEXT_CAPTION)
                                .color(tk::colors(ui.visuals()).text_secondary),
                        );
                        ui.add(egui::Label::new(v).wrap());
                        ui.add_space(tk::SPACE_8);
                    };
                    if let Some(p) = &pic {
                        let [w, h] = p.size;
                        let mp = w as f64 * h as f64 / 1e6;
                        let dims = if mp >= 0.1 {
                            format!("{w} × {h} ({mp:.1} MP)")
                        } else {
                            format!("{w} × {h}")
                        };
                        row(ui, tr!("info.dimensions"), dims);
                        let mut kind = p.format.clone();
                        if p.animated() {
                            kind = tr!("info.animated", f = kind, n = p.frames.len());
                        }
                        row(ui, tr!("info.type"), kind);
                    }
                    if let Some((n, m)) = file {
                        row(ui, tr!("info.size"), meta::human_size(n));
                        if let Some(m) = m {
                            row(ui, tr!("info.modified"), meta::local_time(m));
                        }
                    }
                    let dir = path.parent().map(tilde).unwrap_or_default();
                    row(ui, tr!("info.folder"), dir);
                    if ui.link(tr!("act.open_folder")).clicked() {
                        out.push(Action::OpenFolder);
                    }
                    if let Some(p) = &pic {
                        if !p.exif.fields.is_empty() {
                            ui.add_space(12.0);
                            ui.label(RichText::new(tr!("info.camera")).strong().size(13.5));
                            ui.add_space(8.0);
                            for (k, v) in &p.exif.fields {
                                row(ui, tr!(*k), v.clone());
                            }
                        }
                    }
                });
            });
    }

    fn start_page(&mut self, ui: &mut Ui, out: &mut Vec<Action>) {
        // the lists are read on a thread: again after a while, or after a photo was opened
        if let Some(d) = self.start_job.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.start_data = Some((Instant::now(), d));
            self.start_job = None;
        }
        let stale = self
            .start_data
            .as_ref()
            .is_none_or(|(t, _)| t.elapsed() > Duration::from_secs(20));
        if stale && self.start_job.is_none() {
            let (tx, rx) = std::sync::mpsc::channel();
            let c = ui.ctx().clone();
            std::thread::spawn(move || {
                let _ = tx.send(crate::recent::start_data());
                c.request_repaint();
            });
            self.start_job = Some(rx);
        }
        let Some((_, data)) = self
            .start_data
            .as_ref()
            .filter(|(_, d)| !d.recent.is_empty() || !d.pictures.is_empty())
        else {
            // nothing to show yet: only the invitation, in the middle
            let r = ui.max_rect();
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(Rect::from_center_size(r.center(), vec2(420.0, 300.0)))
                    .layout(egui::Layout::top_down(Align::Center)),
            );
            start_header(&mut child, 96.0, out);
            return;
        };
        let mut go = None;
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add_space(28.0);
                ui.vertical_centered(|ui| start_header(ui, 64.0, out));
                ui.add_space(20.0);
                // a column of whole tiles, in the middle of the window
                let per_row = ((ui.available_width() - 48.0) / START_TILE.x)
                    .floor()
                    .clamp(1.0, 8.0);
                let col_w = per_row * START_TILE.x;
                let margin = ((ui.available_width() - col_w) / 2.0).max(0.0);
                for (sec, title, list) in [
                    (0, tr!("start.recent"), &data.recent),
                    (1, tr!("start.pictures"), &data.pictures),
                ] {
                    if list.is_empty() {
                        continue;
                    }
                    ui.horizontal(|ui| {
                        ui.add_space(margin);
                        ui.vertical(|ui| {
                            ui.set_width(col_w);
                            ui.label(RichText::new(title).strong().size(15.0));
                            ui.add_space(6.0);
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = Vec2::ZERO;
                                for (i, p) in list.iter().enumerate() {
                                    if start_tile(ui, p, (sec, i)) {
                                        go = Some(p.clone());
                                    }
                                }
                            });
                        });
                    });
                    ui.add_space(18.0);
                }
            });
        if let Some(p) = go {
            self.open_path(&p);
        }
    }

    /// The photo, with the previous / next buttons over it.
    fn view(&mut self, ui: &mut Ui, out: &mut Vec<Action>) {
        let ctx = ui.ctx().clone();
        let rect = ui.max_rect();
        self.view_rect = rect;
        let Some(path) = self.path() else { return };
        let resp = ui.interact(rect, Id::unique("photo_view"), Sense::click_and_drag());
        let slot = match self.cache.get(&path) {
            Slot::Ready(p) => Ok(p.clone()),
            Slot::Loading => Err(None),
            Slot::Failed(e) => Err(Some(e.clone())),
        };
        let pic = match slot {
            Ok(p) => p,
            Err(None) => {
                ui.put(
                    Rect::from_center_size(rect.center(), vec2(32.0, 32.0)),
                    egui::Spinner::new().size(32.0),
                );
                self.nav_buttons(ui, rect, out);
                return;
            }
            Err(Some(e)) => {
                let mut c = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(Rect::from_center_size(rect.center(), vec2(460.0, 120.0)))
                        .layout(egui::Layout::top_down(Align::Center)),
                );
                // empty state: icon 32, title 15 strong, the line in secondary text
                let tc = w11ui::tokens::colors(c.visuals());
                let (ir, _) = c.allocate_exact_size(
                    vec2(w11ui::tokens::ICON_XL, w11ui::tokens::ICON_XL),
                    Sense::hover(),
                );
                draw::paint(c.painter(), ir, PIcon::W(Icon::Pictures), tc.danger);
                c.add_space(w11ui::tokens::SPACE_12 - c.spacing().item_spacing.y);
                c.label(
                    RichText::new(tr!("err.cannot_show"))
                        .size(w11ui::tokens::TEXT_SUBTITLE)
                        .strong(),
                );
                c.add(egui::Label::new(RichText::new(e).color(tc.text_secondary)).wrap());
                self.nav_buttons(ui, rect, out);
                if resp.secondary_clicked() {
                    self.open_ctx_menu(&ctx);
                }
                return;
            }
        };
        let ppp = ctx.pixels_per_point();
        let svg = folder::is_svg(&path);
        let (rot, zoom) = {
            let t = self.tab();
            (t.rot, t.zoom)
        };
        let z = zoom.unwrap_or_else(|| self.fit_zoom(&ctx, &pic, rot, svg));
        let size = Self::turned_size(&pic, rot) * z / ppp;

        // zoom: Ctrl + wheel, touchpad pinch
        let hover = ctx.input(|i| i.pointer.hover_pos());
        let over = hover.is_some_and(|p| rect.contains(p)) && self.ctx_menu.is_none();
        if over {
            let zd = ctx.input(|i| i.zoom_delta());
            if zd != 1.0 {
                self.zoom_to(&ctx, z * zd, hover);
            } else {
                // wheel without Ctrl: move a photo larger than the window
                let d = ctx.input(|i| i.smooth_scroll_delta);
                if d != Vec2::ZERO && (size.x > rect.width() || size.y > rect.height()) {
                    self.tab_mut().offset += d;
                }
            }
        }
        if resp.dragged_by(egui::PointerButton::Primary) {
            self.tab_mut().offset += resp.drag_delta();
            ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
        } else if resp.hovered() && (size.x > rect.width() + 0.5 || size.y > rect.height() + 0.5) {
            ctx.set_cursor_icon(egui::CursorIcon::Grab);
        }
        if resp.double_clicked() {
            if self.tab().zoom.is_none() {
                let a = resp.interact_pointer_pos();
                self.zoom_to(&ctx, 1.0, a);
            } else {
                self.fit();
            }
        }
        if resp.secondary_clicked() {
            self.open_ctx_menu(&ctx);
        }
        if resp.clicked() && self.slideshow.is_some() {
            self.stop_slideshow(&ctx);
        }

        // after the input: this frame's zoom and position
        let t = self.tab();
        let z = t
            .zoom
            .unwrap_or_else(|| self.fit_zoom(&ctx, &pic, t.rot, svg));
        let size = Self::turned_size(&pic, t.rot) * z / ppp;
        let half = ((size - rect.size()) / 2.0).max(Vec2::ZERO);
        let offset = t.offset.clamp(-half, half);
        let rot = t.rot;
        self.tab_mut().offset = offset;
        let center = rect.center() + offset;
        // whole points on screen: sharp at 100 %
        let min = (center - size / 2.0) * ppp;
        let photo = Rect::from_min_size(pos2(min.x.round(), min.y.round()) / ppp, size);

        let painter = ui.painter_at(rect);
        let n = pic.frames.len();
        let t = self.tab_mut();
        if n > 1 {
            // play the animation
            let mut frame = t.frame.min(n - 1);
            let mut at = t.frame_at;
            let now = Instant::now();
            let mut guard = 0;
            while now.duration_since(at) >= pic.frames[frame].1 && guard < n {
                at += pic.frames[frame].1;
                frame = (frame + 1) % n;
                guard += 1;
            }
            if now.duration_since(at) > Duration::from_secs(1) {
                at = now;
            }
            t.frame = frame;
            t.frame_at = at;
            let left = pic.frames[frame].1.saturating_sub(now.duration_since(at));
            ctx.request_repaint_after(left);
        }
        let frame = t.frame.min(n - 1);
        draw::photo(&painter, pic.frames[frame].0.id(), photo, rot);
        self.nav_buttons(ui, rect, out);
        self.exit_fullscreen_button(ui, rect, out);
    }

    fn nav_buttons(&mut self, ui: &Ui, rect: Rect, out: &mut Vec<Action>) {
        if self.tab().listing.files.len() < 2 {
            return;
        }
        let ctx = ui.ctx();
        let hover = ctx.input(|i| i.pointer.hover_pos());
        let resting = self.pointer_moved.elapsed() > Duration::from_secs(2);
        if self.fullscreen && resting {
            ctx.set_cursor_icon(egui::CursorIcon::None);
            ctx.request_repaint_after(Duration::from_millis(300));
            return;
        }
        if !hover.is_some_and(|p| rect.contains(p)) || self.ctx_menu.is_some() {
            return;
        }
        let size = vec2(36.0, 64.0);
        let l = Rect::from_center_size(pos2(rect.min.x + 30.0, rect.center().y), size);
        let r = Rect::from_center_size(pos2(rect.max.x - 30.0, rect.center().y), size);
        if draw::nav_button(ui, l, true, "nav_prev")
            .on_hover_text(format!("{} (←)", tr!("act.prev")))
            .clicked()
        {
            out.push(Action::Prev);
        }
        if draw::nav_button(ui, r, false, "nav_next")
            .on_hover_text(format!("{} (→)", tr!("act.next")))
            .clicked()
        {
            out.push(Action::Next);
        }
        if self.fullscreen {
            ctx.request_repaint_after(Duration::from_millis(2100));
        }
    }

    /// Full screen: a button to leave it, in the top right corner while the pointer moves.
    fn exit_fullscreen_button(&mut self, ui: &mut Ui, rect: Rect, out: &mut Vec<Action>) {
        if !self.fullscreen || self.pointer_moved.elapsed() > Duration::from_secs(2) {
            return;
        }
        let r = Rect::from_min_size(pos2(rect.max.x - 52.0, rect.min.y + 12.0), vec2(40.0, 36.0));
        let mut c = ui.new_child(egui::UiBuilder::new().max_rect(r));
        c.visuals_mut().override_text_color = Some(Color32::WHITE);
        c.painter()
            .rect_filled(r, 6.0, Color32::from_black_alpha(150));
        let tip = if self.slideshow.is_some() {
            format!("{} (Esc)", tr!("act.stop_slideshow"))
        } else {
            format!("{} (F11)", tr!("act.exit_fullscreen"))
        };
        if draw::button(&mut c, PIcon::ExitFullscreen, &tip, false).clicked() {
            out.push(if self.slideshow.is_some() {
                Action::Slideshow
            } else {
                Action::Fullscreen
            });
        }
    }

    fn open_ctx_menu(&mut self, ctx: &egui::Context) {
        if let Some(p) = ctx.input(|i| i.pointer.interact_pos()) {
            self.ctx_menu = Some(CtxMenu {
                pos: p,
                fresh: true,
            });
        }
    }

    fn context_menu(
        &mut self,
        ctx: &egui::Context,
        menus: &[(String, Vec<Entry>)],
        out: &mut Vec<Action>,
    ) {
        if self.ctx_menu.is_none() {
            return;
        }
        let can_edit = self.can_edit();
        let Some(m) = &mut self.ctx_menu else { return };
        let fresh = std::mem::take(&mut m.fresh);
        let pos = m.pos;
        let mut act: Vec<Action> = vec![];
        let st_open_with = menus
            .iter()
            .flat_map(|(_, e)| e.iter())
            .find(|e| matches!(e, Entry::Sub { children, .. } if children.iter().any(|c| matches!(c, Entry::Item { action: Action::OpenWith(_), .. }))));
        let resp = egui::Area::new(Id::unique("wphotos_ctxmenu"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos)
            .constrain(true)
            .show(ctx, |ui| {
                // the shared menu frame (justified rows, as every w11ui menu)
                ctxmenu::panel(ui, |ui| {
                    citem(
                        &mut act,
                        ui,
                        Some(PIcon::W(Icon::Copy)),
                        tr!("act.copy"),
                        "Ctrl+C",
                        Action::CopyImage,
                    );
                    citem(
                        &mut act,
                        ui,
                        Some(PIcon::W(Icon::Link)),
                        tr!("act.copy_path"),
                        "Ctrl+Shift+C",
                        Action::CopyPath,
                    );
                    if can_edit {
                        citem(
                            &mut act,
                            ui,
                            Some(PIcon::Edit),
                            tr!("act.edit"),
                            "Ctrl+E",
                            Action::Edit,
                        );
                    }
                    if let Some(Entry::Sub {
                        label, children, ..
                    }) = st_open_with
                    {
                        ctxmenu::submenu(ui, Some(Icon::Apps), label, |ui| {
                            entries_ui(ui, children, &mut act);
                        });
                    }
                    citem(
                        &mut act,
                        ui,
                        Some(PIcon::W(Icon::Folder)),
                        tr!("act.open_folder"),
                        "",
                        Action::OpenFolder,
                    );
                    ctxmenu::separator(ui);
                    citem(
                        &mut act,
                        ui,
                        Some(PIcon::RotateLeft),
                        tr!("act.rotate_left"),
                        "Ctrl+L",
                        Action::RotateLeft,
                    );
                    citem(
                        &mut act,
                        ui,
                        Some(PIcon::RotateRight),
                        tr!("act.rotate_right"),
                        "Ctrl+R",
                        Action::RotateRight,
                    );
                    ctxmenu::separator(ui);
                    citem(
                        &mut act,
                        ui,
                        Some(PIcon::Fit),
                        tr!("act.fit"),
                        "Ctrl+0",
                        Action::Fit,
                    );
                    citem(
                        &mut act,
                        ui,
                        Some(PIcon::Actual),
                        tr!("act.actual"),
                        "Ctrl+1",
                        Action::Actual,
                    );
                    citem(
                        &mut act,
                        ui,
                        Some(PIcon::Fullscreen),
                        tr!("act.fullscreen"),
                        "F11",
                        Action::Fullscreen,
                    );
                    citem(
                        &mut act,
                        ui,
                        Some(PIcon::Play),
                        tr!("act.slideshow"),
                        "F5",
                        Action::Slideshow,
                    );
                    ctxmenu::separator(ui);
                    citem(
                        &mut act,
                        ui,
                        Some(PIcon::W(Icon::Info)),
                        tr!("act.info"),
                        "I",
                        Action::ToggleInfo,
                    );
                    ctxmenu::separator(ui);
                    citem(
                        &mut act,
                        ui,
                        Some(PIcon::W(Icon::Delete)),
                        tr!("act.delete"),
                        "Del",
                        Action::Delete,
                    );
                });
            })
            .response;
        let outside = ctx.input(|i| {
            i.pointer.any_pressed()
                && i.pointer
                    .interact_pos()
                    .is_some_and(|p| !resp.rect.contains(p))
        });
        let esc = ctx.input(|i| i.key_pressed(Key::Escape));
        // a click inside a submenu lands outside this area: give its action a chance first
        if !act.is_empty() || esc || (outside && !fresh) {
            self.ctx_menu = None;
        }
        out.extend(act);
    }

    fn toast_ui(&mut self, ctx: &egui::Context) {
        let Some((text, at)) = &self.toast else {
            return;
        };
        let age = at.elapsed();
        if age > Duration::from_millis(2500) {
            self.toast = None;
            return;
        }
        ctx.request_repaint_after(Duration::from_millis(100));
        let r = self.view_rect;
        egui::Area::new(Id::unique("toast"))
            .order(egui::Order::Foreground)
            .pivot(egui::Align2::CENTER_BOTTOM)
            .fixed_pos(pos2(r.center().x, r.max.y - 24.0))
            .interactable(false)
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style())
                    .inner_margin(egui::Margin::symmetric(
                        w11ui::tokens::INSET_PANE,
                        w11ui::tokens::SPACE_8 as i8,
                    ))
                    .show(ui, |ui| {
                        ui.label(text.as_str());
                    });
            });
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        if self.about {
            let open = w11ui::chrome::dialog_window(
                ctx,
                "about",
                &tr!("about.title"),
                [420.0, 300.0],
                |ui| {
                    ui.vertical_centered(|ui| {
                        ui.add_space(10.0);
                        ui.add(
                            egui::Image::new(egui::include_image!("../assets/wphotos.svg"))
                                .fit_to_exact_size(vec2(72.0, 72.0)),
                        );
                        ui.add_space(6.0);
                        ui.label(RichText::new(tr!("app.name")).size(20.0).strong());
                        ui.label(tr!("about.version", v = env!("CARGO_PKG_VERSION")));
                        ui.add_space(6.0);
                        ui.label(tr!("about.desc"));
                        ui.add_space(6.0);
                        ui.hyperlink_to(
                            "github.com/xhkzeroone/wphotos",
                            env!("CARGO_PKG_REPOSITORY"),
                        );
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(tr!("about.license"))
                                .small()
                                .color(ui.visuals().weak_text_color()),
                        );
                    });
                },
            );
            if !open {
                self.about = false;
            }
        }
        if let Some(e) = self.error.clone() {
            let mut ok = false;
            let open = w11ui::chrome::dialog_window(
                ctx,
                "error",
                &tr!("app.name"),
                [440.0, 160.0],
                |ui| {
                    w11ui::chrome::dialog_body(
                        ui,
                        |ui| {
                            ui.add(egui::Label::new(&e).wrap());
                        },
                        |ui| {
                            if ui
                                .add(w11ui::button::accent(tr!("dlg.ok")).dialog())
                                .clicked()
                                || ui.input(|i| i.key_pressed(Key::Enter))
                            {
                                ok = true;
                            }
                        },
                    );
                },
            );
            if ok || !open {
                self.error = None;
            }
        }
        if let Some(p) = self.confirm_delete.clone() {
            let name = p
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            let mut answer: Option<bool> = None;
            let mut dont_ask = self.dont_ask;
            let open = w11ui::chrome::dialog_window(
                ctx,
                "delete",
                &tr!("delete.title"),
                [460.0, 190.0],
                |ui| {
                    use w11ui::tokens as tk;
                    w11ui::chrome::dialog_body(
                        ui,
                        |ui| {
                            ui.label(
                                RichText::new(tr!("delete.question"))
                                    .size(tk::TEXT_SUBTITLE)
                                    .strong(),
                            );
                            ui.add_space(tk::SPACE_4);
                            ui.add(egui::Label::new(tr!("delete.text", name = name)).wrap());
                            ui.add_space(tk::SPACE_12);
                            w11ui::check::checkbox(ui, &mut dont_ask, tr!("delete.dont_ask"));
                        },
                        // right to left: Cancel at the edge, the main button left of it
                        |ui| {
                            if ui
                                .add(w11ui::button::standard(tr!("dlg.cancel")).dialog())
                                .clicked()
                            {
                                answer = Some(false);
                            }
                            if ui
                                .add(w11ui::button::accent(tr!("delete.ok")).dialog())
                                .clicked()
                                || ui.input(|i| i.key_pressed(Key::Enter))
                            {
                                answer = Some(true);
                            }
                        },
                    );
                },
            );
            self.dont_ask = dont_ask;
            if !open {
                answer = Some(false);
            }
            if let Some(yes) = answer {
                self.confirm_delete = None;
                if yes {
                    if dont_ask {
                        self.settings.confirm_delete = false;
                        self.settings.save();
                    }
                    self.delete_now(&p);
                }
            }
        }
    }
}

fn citem(
    act: &mut Vec<Action>,
    ui: &mut Ui,
    icon: Option<PIcon>,
    label: String,
    keys: &str,
    a: Action,
) {
    if pitem(ui, icon, &label, keys, true).clicked() {
        act.push(a);
    }
}

/// A menu row with a photo icon (two tones, one tone when off), as `ctxmenu::item` draws them.
fn pitem(
    ui: &mut Ui,
    icon: Option<PIcon>,
    label: &str,
    keys: &str,
    enabled: bool,
) -> egui::Response {
    match icon {
        Some(i) => {
            let paint = move |ui: &Ui, r: Rect, c: Color32| {
                if enabled {
                    draw::paint_color(ui.painter(), r, i, c, ui.visuals().dark_mode)
                } else {
                    draw::paint(ui.painter(), r, i, c)
                }
            };
            ctxmenu::row(ui, Some(&paint), label, keys, enabled, false, false)
        }
        None => ctxmenu::row(ui, None, label, keys, enabled, false, false),
    }
}

/// Between two groups of buttons: 4, a 1 × 16 line, 4.
fn separator(ui: &mut Ui) {
    ui.add_space(w11ui::tokens::SPACE_4);
    w11ui::tokens::vsep(ui);
    ui.add_space(w11ui::tokens::SPACE_4);
}

/// The icon of a menu item: the one its toolbar / status bar button has.
fn entry_icon(a: Action) -> Option<PIcon> {
    Some(match a {
        Action::Open => PIcon::W(Icon::Open),
        Action::NewWindow => PIcon::W(Icon::NewTab),
        Action::OpenFolder => PIcon::W(Icon::Folder),
        Action::CopyImage => PIcon::W(Icon::Copy),
        Action::CopyPath => PIcon::W(Icon::Link),
        Action::Delete => PIcon::W(Icon::Delete),
        Action::CloseTab => PIcon::W(Icon::Close),
        Action::About => PIcon::W(Icon::Info),
        Action::ToggleInfo => PIcon::W(Icon::Info),
        Action::RotateLeft => PIcon::RotateLeft,
        Action::RotateRight => PIcon::RotateRight,
        Action::ZoomIn => PIcon::ZoomIn,
        Action::ZoomOut => PIcon::ZoomOut,
        Action::Fit => PIcon::Fit,
        Action::Actual => PIcon::Actual,
        Action::Fullscreen => PIcon::Fullscreen,
        Action::Slideshow => PIcon::Play,
        Action::Edit => PIcon::Edit,
        Action::Prev => PIcon::ChevronLeft,
        Action::Next => PIcon::ChevronRight,
        _ => return None,
    })
}

fn entries_ui(ui: &mut Ui, entries: &[Entry], out: &mut Vec<Action>) {
    for e in entries {
        match e {
            Entry::Sep => ctxmenu::separator(ui),
            Entry::Sub {
                label,
                children,
                enabled,
            } => {
                ui.add_enabled_ui(*enabled, |ui| {
                    let icon = children
                        .iter()
                        .any(|c| {
                            matches!(
                                c,
                                Entry::Item {
                                    action: Action::OpenWith(_),
                                    ..
                                }
                            )
                        })
                        .then_some(Icon::Apps);
                    ctxmenu::submenu(ui, icon, label, |ui| entries_ui(ui, children, out));
                });
            }
            Entry::Item {
                label,
                action,
                keys,
                enabled,
                check,
                ..
            } => {
                let icon = match check {
                    Some(true) => Some(PIcon::W(Icon::Check)),
                    Some(false) => None,
                    None => entry_icon(*action),
                };
                if pitem(ui, icon, label, &menu::keys_text(keys), *enabled).clicked() {
                    out.push(*action);
                    ui.close();
                }
            }
        }
    }
}
