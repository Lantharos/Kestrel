use std::env;
use std::fs;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::{Path, PathBuf};

use gvdb::read::File;
use rustix::fs::inotify::{self, CreateFlags, WatchFlags};

use crate::Error;

const COLOR_SCHEME: &str = "/org/gnome/desktop/interface/color-scheme";
const INPUT_SOURCES: &str = "/org/gnome/desktop/input-sources/sources";
const XKB_OPTIONS: &str = "/org/gnome/desktop/input-sources/xkb-options";
const VARIABLE_REFRESH: &str = "/com/lantharos/kestrel/variable-refresh";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Scheme {
    Light,
    #[default]
    Dark,
}

impl Scheme {
    pub(crate) fn glass_shade(self) -> [f32; 4] {
        match self {
            Self::Light => [0.0, 0.7, 1.9, 0.0],
            Self::Dark => [0.55, 0.0, 1.0, 0.0],
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Layout {
    pub(crate) layout: String,
    pub(crate) variant: String,
    pub(crate) options: String,
}

pub(crate) struct Settings {
    inotify: OwnedFd,
    database: PathBuf,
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
        Ok(Self { inotify, database })
    }

    pub(crate) fn fd(&self) -> BorrowedFd<'_> {
        self.inotify.as_fd()
    }

    pub(crate) fn drain(&self) {
        let mut buffer = [0u8; 4096];
        while rustix::io::read(&self.inotify, &mut buffer).is_ok_and(|read| read > 0) {}
    }

    pub(crate) fn scheme(&self) -> Scheme {
        let dark = File::from_file(&self.database)
            .ok()
            .and_then(|file| file.hash_table().ok()?.get::<String>(COLOR_SCHEME).ok())
            .is_some_and(|scheme| scheme == "prefer-dark");
        if dark { Scheme::Dark } else { Scheme::Light }
    }

    pub(crate) fn refresh_follows_fullscreen(&self) -> bool {
        File::from_file(&self.database)
            .ok()
            .and_then(|file| file.hash_table().ok()?.get::<String>(VARIABLE_REFRESH).ok())
            .is_some_and(|choice| choice == "fullscreen")
    }

    pub(crate) fn string_lists(&self, keys: &[String]) -> Vec<Option<Vec<String>>> {
        let file = File::from_file(&self.database).ok();
        let table = file.as_ref().and_then(|file| file.hash_table().ok());
        keys.iter()
            .map(|key| table.as_ref()?.get::<Vec<String>>(key).ok())
            .collect()
    }

    pub(crate) fn layout(&self) -> Layout {
        let Ok(file) = File::from_file(&self.database) else {
            return Layout::default();
        };
        let Ok(table) = file.hash_table() else {
            return Layout::default();
        };
        let source = table
            .get::<Vec<(String, String)>>(INPUT_SOURCES)
            .unwrap_or_default()
            .into_iter()
            .find_map(|(kind, source)| (kind == "xkb").then_some(source))
            .unwrap_or_default();
        let (layout, variant) = source.split_once('+').unwrap_or((&source, ""));
        Layout {
            layout: layout.to_owned(),
            variant: variant.to_owned(),
            options: table
                .get::<Vec<String>>(XKB_OPTIONS)
                .unwrap_or_default()
                .join(","),
        }
    }
}

pub(crate) fn config_dir() -> Option<PathBuf> {
    env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| Path::new(&home).join(".config")))
}
