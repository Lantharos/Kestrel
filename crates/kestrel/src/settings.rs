use std::env;
use std::fs;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::{Path, PathBuf};

use gvdb::read::File;
use rustix::fs::inotify::{self, CreateFlags, WatchFlags};

use crate::Error;

const COLOR_SCHEME: &str = "/org/gnome/desktop/interface/color-scheme";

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
}

fn config_dir() -> Option<PathBuf> {
    env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| Path::new(&home).join(".config")))
}
