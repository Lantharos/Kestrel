use std::env;
use std::fs;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::{Path, PathBuf};

use gvdb::read::File;
use rustix::fs::inotify::{self, CreateFlags, WatchFlags};
use rustix::io::Errno;
use zgvariant::Variant;

use crate::Error;
use schemas::Schemas;

mod access;
mod desktop;
mod folder;
mod glass;
mod palette;
mod pen;
mod schemas;
mod see_through;
mod writer;

pub(crate) use access::{Access, KeyboardAccess, Magnifier, Tracking};
pub(crate) use desktop::Desktop;
pub(crate) use folder::Folder;
pub(crate) use glass::{GlassChoice, GlassFeeds};
pub(crate) use palette::Palette;
pub(crate) use pen::{
    PenAction, PenButton, PenSettings, TabletSettings, tablet_id, write_tablet_output,
};
pub(crate) use see_through::SeeThrough;
pub(crate) use writer::write_setting;

const INTERFACE: &str = "org.gnome.desktop.interface";
const A11Y_INTERFACE: &str = "org.gnome.desktop.a11y.interface";
const KESTREL: &str = "com.lantharos.luft";
const KEYBOARD: &str = "org.gnome.desktop.peripherals.keyboard";
const INPUT_SOURCES: &str = "org.gnome.desktop.input-sources";
const DEFAULT_LAYOUT: &str = "us";
const POLICY_FOLDER: &str = "/etc/dconf/db";
const POLICY: &str = "/etc/dconf/db/luft_policy";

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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct OpenEdges {
    pub(crate) top: bool,
    pub(crate) right: bool,
    pub(crate) bottom: bool,
    pub(crate) left: bool,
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
    policy: Option<File<'static>>,
    user: Option<File<'static>>,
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
            WatchFlags::CLOSE_WRITE
                | WatchFlags::MOVED_TO
                | WatchFlags::DELETE
                | WatchFlags::MOVED_FROM,
        )?;
        match inotify::add_watch(&inotify, POLICY_FOLDER, WatchFlags::MOVED_TO) {
            Ok(_) | Err(Errno::NOENT) => {}
            Err(error) => return Err(error.into()),
        }
        Ok(Self {
            inotify,
            policy: File::from_file(Path::new(POLICY)).ok(),
            user: File::from_file(&database).ok(),
            database,
            schemas: Schemas::open(),
        })
    }

    pub(crate) fn fd(&self) -> BorrowedFd<'_> {
        self.inotify.as_fd()
    }

    pub(crate) fn drain(&mut self) {
        let mut buffer = [0u8; 4096];
        while rustix::io::read(&self.inotify, &mut buffer).is_ok_and(|read| read > 0) {}
        self.policy = File::from_file(Path::new(POLICY)).ok();
        self.user = File::from_file(&self.database).ok();
    }

    fn value_at(&self, schema: &str, path: &str, key: &str) -> Option<Variant<'static>> {
        self.policy
            .iter()
            .chain(&self.user)
            .find_map(|file| {
                let table = file.hash_table().ok()?;
                table.get_value(path).ok()?.try_into_owned().ok()
            })
            .map(Variant::from)
            .or_else(|| self.schemas.default(schema, key))
    }

    pub(crate) fn value(&self, schema: &str, key: &str) -> Option<Variant<'static>> {
        self.value_at(schema, &format!("/{}/{key}", schema.replace('.', "/")), key)
    }

    pub(crate) fn get<T: TryFrom<Variant<'static>>>(&self, schema: &str, key: &str) -> Option<T> {
        self.value(schema, key)?.try_into().ok()
    }

    pub(crate) fn hot_corners(&self) -> bool {
        self.get(INTERFACE, "enable-hot-corners").unwrap_or(true)
    }

    pub(crate) fn reopen_apps(&self) -> bool {
        self.get(KESTREL, "reopen-apps").unwrap_or(false)
    }

    pub(crate) fn scheme(&self) -> Scheme {
        match self.get::<String>(INTERFACE, "color-scheme").as_deref() {
            Some("prefer-dark") | None => Scheme::Dark,
            Some(_) => Scheme::Light,
        }
    }

    pub(crate) fn refresh_follows_fullscreen(&self) -> bool {
        self.get::<String>(KESTREL, "variable-refresh").as_deref() == Some("fullscreen")
    }

    pub(crate) fn rounded_windows(&self) -> bool {
        self.get(KESTREL, "rounded-window-corners").unwrap_or(true)
    }

    pub(crate) fn high_contrast(&self) -> bool {
        self.get(A11Y_INTERFACE, "high-contrast").unwrap_or(false)
    }

    pub(crate) fn open_edges(&self) -> OpenEdges {
        let contrast = self.high_contrast();
        let open = |edge: &str| {
            let bar = format!("{KESTREL}.taskbar.{edge}");
            let is = |key: &str, choices: [&str; 2]| {
                self.get::<String>(&bar, key)
                    .is_some_and(|value| choices.contains(&value.as_str()))
            };
            is("shape", ["floating", "separate"])
                || !contrast && is("look", ["gradient", "transparent"])
        };
        OpenEdges {
            top: open("top"),
            right: open("right"),
            bottom: open("bottom"),
            left: open("left"),
        }
    }

    pub(crate) fn gapless_tiles(&self) -> bool {
        self.get::<String>(KESTREL, "tiling-gaps").as_deref() == Some("none")
    }

    pub(crate) fn edge_tiling(&self) -> bool {
        self.get::<String>(KESTREL, "window-tiling")
            .is_none_or(|mode| mode == "off")
    }

    pub(crate) fn bell_flash(&self) -> Option<BellFlash> {
        let preferences = "org.gnome.desktop.wm.preferences";
        self.get::<bool>(preferences, "visual-bell")
            .filter(|on| *on)?;
        match self
            .get::<String>(preferences, "visual-bell-type")
            .as_deref()
        {
            Some("frame-flash") => Some(BellFlash::Window),
            _ => Some(BellFlash::Screen),
        }
    }

    pub(crate) fn orientation_locked(&self) -> bool {
        self.get("com.lantharos.luft.touchscreen", "orientation-lock")
            .unwrap_or(false)
    }

    pub(crate) fn animations(&self) -> Animations {
        if self
            .get::<String>(A11Y_INTERFACE, "reduced-motion")
            .as_deref()
            == Some("reduce")
        {
            Animations::Reduced
        } else if self.get(INTERFACE, "enable-animations") == Some(false) {
            Animations::Off
        } else {
            Animations::Full
        }
    }

    pub(crate) fn string_list(&self, schema: &str, key: &str) -> Option<Vec<String>> {
        self.get(schema, key)
    }

    pub(crate) fn keyboard_repeat(&self) -> (i32, i32) {
        let interval = self.get::<u32>(KEYBOARD, "repeat-interval").unwrap_or(30);
        let delay = self.get::<u32>(KEYBOARD, "delay").unwrap_or(500);
        let rate = if self.get(KEYBOARD, "repeat").unwrap_or(true) && interval > 0 {
            (1000.0 / interval as f64).round().max(1.0) as i32
        } else {
            0
        };
        (rate, delay.min(i32::MAX as u32) as i32)
    }

    pub(crate) fn sources(&self) -> Sources {
        let sources = |key| -> Vec<Source> {
            self.get::<Vec<(String, String)>>(INPUT_SOURCES, key)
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
        let mut chosen = sources("sources");
        if chosen.is_empty() {
            chosen.push(Source::layout(DEFAULT_LAYOUT));
        }
        Sources {
            chosen,
            recent: sources("mru-sources"),
            options: self
                .string_list(INPUT_SOURCES, "xkb-options")
                .unwrap_or_default()
                .join(","),
            model: self.get(INPUT_SOURCES, "xkb-model").unwrap_or_default(),
            per_window: self.get(INPUT_SOURCES, "per-window").unwrap_or(false),
            num_lock: self.get(KEYBOARD, "numlock-state"),
        }
    }
}

pub(crate) fn config_dir() -> Option<PathBuf> {
    env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| Path::new(&home).join(".config")))
}
