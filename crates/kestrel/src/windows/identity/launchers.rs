use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use rustix::event::{EventfdFlags, PollFd, PollFlags, Timespec, eventfd, poll};
use rustix::fs::inotify::{self, CreateFlags, WatchFlags};

use super::entries::{DesktopEntries, folders};
use crate::Error;

const SETTLE: Timespec = Timespec {
    tv_sec: 0,
    tv_nsec: 100_000_000,
};

pub(crate) struct Launchers {
    pub(crate) entries: DesktopEntries,
    changes: Receiver<DesktopEntries>,
    signal: Arc<OwnedFd>,
}

impl Launchers {
    pub(crate) fn follow() -> Result<Self, Error> {
        let folders = folders();
        let inotify = inotify::init(CreateFlags::CLOEXEC)?;
        watch(&inotify, &folders);
        let entries = DesktopEntries::read(&folders);
        let signal = Arc::new(eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?);
        let (sender, changes) = mpsc::channel();
        let (known, wake) = (entries.clone(), signal.clone());
        thread::Builder::new()
            .name("kestrel-launchers".into())
            .spawn(move || read_changes(&inotify, &folders, known, &sender, &wake))?;
        Ok(Self {
            entries,
            changes,
            signal,
        })
    }

    pub(crate) fn fd(&self) -> BorrowedFd<'_> {
        self.signal.as_fd()
    }

    pub(crate) fn update(&mut self) -> bool {
        let _ = rustix::io::read(&self.signal, &mut [0; 8]);
        let Some(entries) = self.changes.try_iter().last() else {
            return false;
        };
        self.entries = entries;
        true
    }
}

fn read_changes(
    inotify: &OwnedFd,
    folders: &[PathBuf],
    mut known: DesktopEntries,
    changes: &Sender<DesktopEntries>,
    wake: &OwnedFd,
) {
    while settled(inotify) {
        watch(inotify, folders);
        let entries = DesktopEntries::read(folders);
        if entries == known {
            continue;
        }
        known = entries.clone();
        if changes.send(entries).is_err() {
            return;
        }
        let _ = rustix::io::write(wake, &1u64.to_ne_bytes());
    }
}

fn settled(inotify: &OwnedFd) -> bool {
    let mut buffer = [0u8; 4096];
    loop {
        if !rustix::io::read(inotify, &mut buffer).is_ok_and(|read| read > 0) {
            return false;
        }
        let mut more = [PollFd::new(inotify, PollFlags::IN)];
        if poll(&mut more, Some(&SETTLE)) == Ok(0) {
            return true;
        }
    }
}

fn watch(inotify: &OwnedFd, folders: &[PathBuf]) {
    let launchers = WatchFlags::CLOSE_WRITE
        | WatchFlags::CREATE
        | WatchFlags::DELETE
        | WatchFlags::MOVE
        | WatchFlags::DELETE_SELF
        | WatchFlags::MOVE_SELF;
    let appearing = WatchFlags::CREATE | WatchFlags::MOVED_TO | WatchFlags::ONESHOT;
    for folder in folders {
        if inotify::add_watch(inotify, folder, launchers).is_ok() {
            continue;
        }
        folder
            .ancestors()
            .skip(1)
            .find(|parent: &&Path| inotify::add_watch(inotify, *parent, appearing).is_ok());
    }
}
