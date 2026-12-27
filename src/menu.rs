//! Actions and the menus (in-window menu bar and Plasma global menu share the same list).

use w11ui::MenuItem as M;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Open,
    NewWindow,
    OpenWith(usize),
    OpenFolder,
    Delete,
    CloseTab,
    CloseWindow,
    CopyImage,
    CopyPath,
    RotateLeft,
    RotateRight,
    Prev,
    Next,
    First,
    Last,
    ZoomIn,
    ZoomOut,
    Fit,
    Actual,
    ToggleFilmstrip,
    ToggleInfo,
    Fullscreen,
    Slideshow,
    SetLanguage(usize),
    About,
    NextTab,
    PrevTab,
    /// Into the edit mode (crop, adjustments, filters).
    Edit,
}

pub struct MenuState {
    pub has_photo: bool,
    /// The edit mode is open (the viewer's commands wait).
    pub editing: bool,
    /// The photo can be edited (a still photo of a kind that can be written).
    pub can_edit: bool,
    pub open_with: Vec<String>,
    pub filmstrip: bool,
    pub info: bool,
    pub fullscreen: bool,
    pub lang: String,
}

/// One entry of the menus.
pub enum Entry {
    Item {
        label: String,
        action: Action,
        keys: &'static [&'static str],
        enabled: bool,
        icon: &'static str,
        check: Option<bool>,
    },
    Sub {
        label: String,
        children: Vec<Entry>,
        enabled: bool,
    },
    Sep,
}

fn item(label: String, action: Action, keys: &'static [&'static str], icon: &'static str) -> Entry {
    Entry::Item {
        label,
        action,
        keys,
        enabled: true,
        icon,
        check: None,
    }
}

impl Entry {
    fn enabled(mut self, e: bool) -> Self {
        match &mut self {
            Entry::Item { enabled, .. } | Entry::Sub { enabled, .. } => *enabled = e,
            Entry::Sep => {}
        }
        self
    }
    fn checked(mut self, c: bool) -> Self {
        if let Entry::Item { check, .. } = &mut self {
            *check = Some(c);
        }
        self
    }
}

/// Shortcut text as shown in the in-window menu ("Ctrl+Shift+S").
pub fn keys_text(keys: &[&str]) -> String {
    keys.iter()
        .map(|k| match *k {
            "Control" => "Ctrl".to_string(),
            "=" => "+".to_string(),
            "Left" => "←".to_string(),
            "Right" => "→".to_string(),
            k if k.len() == 1 => k.to_uppercase(),
            k => k.to_string(),
        })
        .collect::<Vec<_>>()
        .join("+")
}

/// "Open with" entries: the apps for the photo's type.
pub fn open_with(st: &MenuState) -> Entry {
    let mut apps: Vec<Entry> = st
        .open_with
        .iter()
        .enumerate()
        .map(|(i, n)| item(n.clone(), Action::OpenWith(i), &[], ""))
        .collect();
    if apps.is_empty() {
        apps.push(item(tr!("act.no_apps"), Action::OpenWith(usize::MAX), &[], "").enabled(false));
    }
    Entry::Sub {
        label: tr!("act.open_with"),
        children: apps,
        enabled: st.has_photo,
    }
}

pub fn build(st: &MenuState) -> Vec<(String, Vec<Entry>)> {
    use Action::*;
    let p = st.has_photo && !st.editing;
    let file = vec![
        item(tr!("act.open"), Open, &["Control", "o"], "document-open"),
        item(
            tr!("act.new_window"),
            NewWindow,
            &["Control", "Shift", "n"],
            "window-new",
        ),
        Entry::Sep,
        open_with(st),
        item(
            tr!("act.open_folder"),
            OpenFolder,
            &[],
            "document-open-folder",
        )
        .enabled(p),
        Entry::Sep,
        item(tr!("act.delete"), Delete, &["Delete"], "edit-delete").enabled(p),
        Entry::Sep,
        item(
            tr!("act.close_tab"),
            CloseTab,
            &["Control", "w"],
            "tab-close",
        ),
        item(
            tr!("act.close_window"),
            CloseWindow,
            &["Control", "Shift", "w"],
            "window-close",
        ),
    ];
    let edit = vec![
        item(tr!("act.edit"), Edit, &["Control", "e"], "document-edit").enabled(p && st.can_edit),
        Entry::Sep,
        item(tr!("act.copy"), CopyImage, &["Control", "c"], "edit-copy").enabled(p),
        item(
            tr!("act.copy_path"),
            CopyPath,
            &["Control", "Shift", "c"],
            "edit-copy-path",
        )
        .enabled(p),
        Entry::Sep,
        item(
            tr!("act.rotate_left"),
            RotateLeft,
            &["Control", "l"],
            "object-rotate-left",
        )
        .enabled(p),
        item(
            tr!("act.rotate_right"),
            RotateRight,
            &["Control", "r"],
            "object-rotate-right",
        )
        .enabled(p),
    ];
    let langs: Vec<Entry> = w11ui::i18n::LANGUAGES
        .iter()
        .enumerate()
        .map(|(i, (code, name))| {
            item((*name).into(), SetLanguage(i), &[], "").checked(st.lang == *code)
        })
        .collect();
    let view = vec![
        item(tr!("act.prev"), Prev, &["Left"], "go-previous").enabled(p),
        item(tr!("act.next"), Next, &["Right"], "go-next").enabled(p),
        Entry::Sep,
        item(tr!("act.zoom_in"), ZoomIn, &["Control", "="], "zoom-in").enabled(p),
        item(tr!("act.zoom_out"), ZoomOut, &["Control", "-"], "zoom-out").enabled(p),
        item(tr!("act.fit"), Fit, &["Control", "0"], "zoom-fit-best").enabled(p),
        item(
            tr!("act.actual"),
            Actual,
            &["Control", "1"],
            "zoom-original",
        )
        .enabled(p),
        Entry::Sep,
        item(tr!("act.filmstrip"), ToggleFilmstrip, &[], "").checked(st.filmstrip),
        item(tr!("act.info"), ToggleInfo, &["i"], "").checked(st.info),
        Entry::Sep,
        item(
            tr!("act.fullscreen"),
            Fullscreen,
            &["F11"],
            "view-fullscreen",
        )
        .checked(st.fullscreen),
        item(
            tr!("act.slideshow"),
            Slideshow,
            &["F5"],
            "media-playback-start",
        )
        .enabled(p),
        Entry::Sep,
        Entry::Sub {
            label: tr!("menu.language"),
            children: langs,
            enabled: true,
        },
    ];
    let help = vec![item(tr!("act.about"), About, &[], "help-about")];
    vec![
        (tr!("menu.file"), file),
        (tr!("menu.edit"), edit),
        (tr!("menu.view"), view),
        (tr!("menu.help"), help),
    ]
}

/// Same menus for the Plasma global menu.
pub fn global(menus: &[(String, Vec<Entry>)]) -> Vec<M<Action>> {
    fn conv(e: &Entry) -> M<Action> {
        match e {
            Entry::Sep => M::separator(),
            Entry::Sub {
                label,
                children,
                enabled,
            } => M::submenu(label.clone(), children.iter().map(conv).collect()).enabled(*enabled),
            Entry::Item {
                label,
                action,
                keys,
                enabled,
                icon,
                check,
            } => {
                let mut m = M::action(label.clone(), *action).enabled(*enabled);
                if !keys.is_empty() {
                    m = m.shortcut(keys);
                }
                if !icon.is_empty() {
                    m = m.icon(icon);
                }
                if let Some(c) = check {
                    m = m.checked(*c);
                }
                m
            }
        }
    }
    menus
        .iter()
        .map(|(l, items)| M::submenu(l.clone(), items.iter().map(conv).collect()))
        .collect()
}
