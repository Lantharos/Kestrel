use std::env;
use std::fs;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::{Path, PathBuf};

use gvdb::read::File;
use rustix::fs::inotify::{self, CreateFlags, WatchFlags};

use crate::Error;
use schemas::Schemas;

mod access;
mod desktop;
mod glass;
mod palette;
mod pen;
mod schemas;
mod see_through;
mod write;
mod writer;

pub(crate) use access::{Access, KeyboardAccess, Magnifier, Tracking};
pub(crate) use desktop::Desktop;
pub(crate) use glass::{GlassChoice, GlassFeeds};
pub(crate) use palette::Palette;
pub(crate) use pen::{PenAction, PenButton, PenSettings, TabletSettings, tablet_id};
pub(crate) use see_through::SeeThrough;
pub(crate) use write::write_tablet_output;
pub(crate) use writer::write_flag;

const COLOR_SCHEME: &str = "/org/gnome/desktop/interface/color-scheme";
const INPUT_SOURCES: &str = "/org/gnome/desktop/input-sources/sources";
const RECENT_SOURCES: &str = "/org/gnome/desktop/input-sources/mru-sources";
const XKB_OPTIONS: &str = "/org/gnome/desktop/input-sources/xkb-options";
const XKB_MODEL: &str = "/org/gnome/desktop/input-sources/xkb-model";
const PER_WINDOW: &str = "/org/gnome/desktop/input-sources/per-window";
const NUM_LOCK: &str = "/org/gnome/desktop/peripherals/keyboard/numlock-state";
const DEFAULT_LAYOUT: &str = "us";
const VARIABLE_REFRESH: &str = "/com/lantharos/kestrel/variable-refresh";
const EDGE_TILING: &str = "/org/gnome/mutter/edge-tiling";
const ATTACH_MODAL_DIALOGS: &str = "/org/gnome/mutter/attach-modal-dialogs";
const CENTER_NEW_WINDOWS: &str = "/org/gnome/mutter/center-new-windows";
const AUTO_MAXIMIZE: &str = "/org/gnome/mutter/auto-maximize";
const ENABLE_ANIMATIONS: &str = "/org/gnome/desktop/interface/enable-animations";
const REDUCED_MOTION: &str = "/org/gnome/desktop/a11y/interface/reduced-motion";
const ORIENTATION_LOCK: &str = "/com/lantharos/kestrel/touchscreen/orientation-lock";
const VISUAL_BELL: &str = "/org/gnome/desktop/wm/preferences/visual-bell";
const VISUAL_BELL_TYPE: &str = "/org/gnome/desktop/wm/preferences/visual-bell-type";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Animations {
    #[default]
    Full,
    Reduced,
    Off,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Scheme {
    Light,
    #[default]
    Dark,
}

impl Scheme {
    pub(crate) fn glass_shade(self) -> [f32; 3] {
        match self {
            Self::Light => [0.0, 0.7, 1.9],
            Self::Dark => [0.55, 0.0, 1.0],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BellFlash {
    Screen,
    Window,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SourceKind {
    Layout,
    Engine,
}

impl SourceKind {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Layout => "xkb",
            Self::Engine => "ibus",
        }
    }

    fn named(name: &str) -> Option<Self> {
        [Self::Layout, Self::Engine]
            .into_iter()
            .find(|kind| kind.name() == name)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Source {
    pub(crate) kind: SourceKind,
    pub(crate) id: String,
}

impl Source {
    fn layout(id: &str) -> Self {
        Self {
            kind: SourceKind::Layout,
            id: id.into(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Sources {
    pub(crate) chosen: Vec<Source>,
    pub(crate) recent: Vec<Source>,
    pub(crate) options: String,
    pub(crate) model: String,
    pub(crate) per_window: bool,
    pub(crate) num_lock: Option<bool>,
}

pub(crate) struct Settings {
    inotify: OwnedFd,
    database: PathBuf,
    schemas: Schemas,
}

impl Settings {
    pub(crate) fn new() -> Result<Self, Error> {
        let database = config_dir()
            .ok_or("there is no home folder")?
            .join("dconf/user");
        let folder = database.parent().expect("the database lives in a folder");
        fs::create_dir_all(folder)?;
        let inotify = inotify::init(CreateFlags::NONBLOCK | CreateFlags::CLOEXEC)?;
        inotify::add_watch(
            &inotify,
            folder,
            WatchFlags::CLOSE_WRITE | WatchFlags::MOVED_TO | WatchFlags::CREATE,
        )?;
        Ok(Self {
            inotify,
            database,
            schemas: Schemas::open(),
        })
    }

    pub(crate) fn fd(&self) -> BorrowedFd<'_> {
        self.inotify.as_fd()
    }

    pub(crate) fn drain(&self) {
        let mut buffer = [0u8; 4096];
        while rustix::io::read(&self.inotify, &mut buffer).is_ok_and(|read| read > 0) {}
    }

    pub(crate) fn reopen_apps(&self) -> bool {
        self.flag("/com/lantharos/kestrel/reopen-apps", false)
    }

    fn flag(&self, key: &str, default: bool) -> bool {
        File::from_file(&self.database)
            .ok()
            .and_then(|file| file.hash_table().ok()?.get::<bool>(key).ok())
            .unwrap_or(default)
    }

    fn choice(&self, key: &str) -> Option<String> {
        File::from_file(&self.database)
            .ok()
            .and_then(|file| file.hash_table().ok()?.get::<String>(key).ok())
    }

    pub(crate) fn scheme(&self) -> Scheme {
        if self
            .choice(COLOR_SCHEME)
            .is_some_and(|scheme| scheme == "prefer-dark")
        {
            Scheme::Dark
        } else {
            Scheme::Light
        }
    }

    pub(crate) fn refresh_follows_fullscreen(&self) -> bool {
        self.choice(VARIABLE_REFRESH)
            .is_some_and(|choice| choice == "fullscreen")
    }

    pub(crate) fn gapless_tiles(&self) -> bool {
        self.choice("/com/lantharos/kestrel/tiling-gaps").as_deref() == Some("none")
    }

    pub(crate) fn edge_tiling(&self) -> bool {
        self.flag(EDGE_TILING, true)
            && self
                .choice("/com/lantharos/kestrel/window-tiling")
                .is_none_or(|mode| mode == "off")
    }

    pub(crate) fn attach_modal_dialogs(&self) -> bool {
        self.flag(ATTACH_MODAL_DIALOGS, true)
    }

    pub(crate) fn center_new_windows(&self) -> bool {
        self.flag(CENTER_NEW_WINDOWS, true)
    }

    pub(crate) fn auto_maximize(&self) -> bool {
        self.flag(AUTO_MAXIMIZE, true)
    }

    pub(crate) fn bell_flash(&self) -> Option<BellFlash> {
        let file = File::from_file(&self.database).ok()?;
        let table = file.hash_table().ok()?;
        table.get::<bool>(VISUAL_BELL).ok().filter(|on| *on)?;
        match table.get::<String>(VISUAL_BELL_TYPE).ok().as_deref() {
            Some("frame-flash") => Some(BellFlash::Window),
            _ => Some(BellFlash::Screen),
        }
    }

    pub(crate) fn orientation_locked(&self) -> bool {
        File::from_file(&self.database)
            .ok()
            .and_then(|file| file.hash_table().ok()?.get::<bool>(ORIENTATION_LOCK).ok())
            .unwrap_or(false)
    }

    pub(crate) fn animations(&self) -> Animations {
        let file = File::from_file(&self.database).ok();
        let table = file.as_ref().and_then(|file| file.hash_table().ok());
        let table = table.as_ref();
        if table
            .and_then(|table| table.get::<String>(REDUCED_MOTION).ok())
            .is_some_and(|choice| choice == "reduce")
        {
            Animations::Reduced
        } else if table.and_then(|table| table.get::<bool>(ENABLE_ANIMATIONS).ok()) == Some(false) {
            Animations::Off
        } else {
            Animations::Full
        }
    }

    pub(crate) fn string_lists(&self, keys: &[String]) -> Vec<Option<Vec<String>>> {
        let file = File::from_file(&self.database).ok();
        let table = file.as_ref().and_then(|file| file.hash_table().ok());
        keys.iter()
            .map(|key| table.as_ref()?.get::<Vec<String>>(key).ok())
            .collect()
    }

    pub(crate) fn sources(&self) -> Sources {
        let fallback = || Sources {
            chosen: vec![Source::layout(DEFAULT_LAYOUT)],
            ..Sources::default()
        };
        let Ok(file) = File::from_file(&self.database) else {
            return fallback();
        };
        let Ok(table) = file.hash_table() else {
            return fallback();
        };
        let sources = |key| -> Vec<Source> {
            table
                .get::<Vec<(String, String)>>(key)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|(kind, id)| {
                    Some(Source {
                        kind: SourceKind::named(&kind)?,
                        id,
                    })
                })
                .collect()
        };
        let mut chosen = sources(INPUT_SOURCES);
        if chosen.is_empty() {
            chosen.push(Source::layout(DEFAULT_LAYOUT));
        }
        Sources {
            chosen,
            recent: sources(RECENT_SOURCES),
            options: table
                .get::<Vec<String>>(XKB_OPTIONS)
                .unwrap_or_default()
                .join(","),
            model: table.get::<String>(XKB_MODEL).unwrap_or_default(),
            per_window: table.get::<bool>(PER_WINDOW).unwrap_or(false),
            num_lock: table.get::<bool>(NUM_LOCK).ok(),
        }
    }
}

pub(crate) fn config_dir() -> Option<PathBuf> {
    env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| Path::new(&home).join(".config")))
}
