use std::collections::HashSet;
use std::fs;
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};

use rustix::fs::inotify::{self, CreateFlags, WatchFlags};

use super::config_dir;
use crate::Error;

pub(crate) struct Folder {
    inotify: OwnedFd,
}

impl Folder {
    pub(crate) fn follow(name: &str) -> Result<Self, Error> {
        let folder = config_dir().ok_or("there is no home folder")?.join(name);
        let inotify = inotify::init(CreateFlags::NONBLOCK | CreateFlags::CLOEXEC)?;
        let changes = WatchFlags::CLOSE_WRITE | WatchFlags::MOVED_TO;
        let watched = fs::create_dir_all(&folder)
            .and_then(|()| Ok(inotify::add_watch(&inotify, &folder, changes)?));
        if let Err(error) = watched {
            eprintln!(
                "kestrel: could not follow changes in {}: {error}",
                folder.display()
            );
        }
        Ok(Self { inotify })
    }

    pub(crate) fn fd(&self) -> BorrowedFd<'_> {
        self.inotify.as_fd()
    }

    pub(crate) fn changed(&self) -> HashSet<String> {
        let mut buffer = [MaybeUninit::uninit(); 4096];
        let mut reader = inotify::Reader::new(&self.inotify, &mut buffer);
        let mut changed = HashSet::new();
        while let Ok(event) = reader.next() {
            let name = event.file_name().and_then(|name| name.to_str().ok());
            changed.extend(name.map(str::to_owned));
        }
        changed
    }
}
