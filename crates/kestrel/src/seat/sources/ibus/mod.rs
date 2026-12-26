use std::ffi::OsStr;
use std::fs::{self, DirBuilder};
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use rustix::fs::inotify::{self, CreateFlags, WatchFlags};
use rustix::pipe::{PipeFlags, pipe_with};

use crate::Error;
use crate::settings::config_dir;

mod bus;
mod properties;

pub(crate) use properties::Property;

const MACHINE_IDS: [&str; 2] = ["/var/lib/dbus/machine-id", "/etc/machine-id"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Engine {
    pub(crate) id: String,
    pub(crate) name: String,
    pub(crate) symbol: String,
    pub(crate) language: String,
    pub(crate) layout: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Wanted {
    Engine(String),
    Layout(String),
}

pub(crate) enum Update {
    Connected(bool),
    Engines(Vec<Engine>),
    Properties(Vec<Property>),
}

enum Message {
    Use(Wanted),
    Activate(String, bool),
    Preload(Vec<String>),
    Address,
    Ended(String),
    Registry,
    GlobalEngine(String),
    Registered(Offered, Vec<Property>),
    Updated(Offered, Property),
}

#[derive(Clone, PartialEq)]
struct Offered {
    engine: zbus::names::OwnedUniqueName,
    path: zbus::OwnedObjectPath,
}

pub(crate) struct Ibus {
    messages: Sender<Message>,
    updates: Receiver<Update>,
    wake: OwnedFd,
}

impl Ibus {
    pub(crate) fn start(socket: &OsStr) -> Result<Self, Error> {
        let address = address_file(socket).ok_or("there is no home folder")?;
        let folder = address.parent().expect("the address lives in a folder");
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(folder)?;
        let watch = inotify::init(CreateFlags::CLOEXEC)?;
        inotify::add_watch(
            &watch,
            folder,
            WatchFlags::CLOSE_WRITE | WatchFlags::MOVED_TO,
        )?;

        let (messages, received) = mpsc::channel();
        let (update, updates) = mpsc::channel();
        let (wake, woken) = pipe_with(PipeFlags::CLOEXEC | PipeFlags::NONBLOCK)?;
        let changes = messages.clone();
        thread::Builder::new()
            .name("kestrel-ibus-address".into())
            .spawn(move || follow_address(watch, changes))?;
        let worker = bus::Worker::new(address, messages.clone(), update, woken);
        thread::Builder::new()
            .name("kestrel-ibus".into())
            .spawn(move || worker.run(received))?;
        let _ = messages.send(Message::Address);
        Ok(Self {
            messages,
            updates,
            wake,
        })
    }

    pub(crate) fn fd(&self) -> BorrowedFd<'_> {
        self.wake.as_fd()
    }

    pub(crate) fn want(&self, wanted: Wanted) {
        let _ = self.messages.send(Message::Use(wanted));
    }

    pub(crate) fn preload(&self, engines: Vec<String>) {
        let _ = self.messages.send(Message::Preload(engines));
    }

    pub(crate) fn activate(&self, key: String, checked: bool) {
        let _ = self.messages.send(Message::Activate(key, checked));
    }

    pub(crate) fn updates(&self) -> Vec<Update> {
        let mut buffer = [0u8; 64];
        while rustix::io::read(&self.wake, &mut buffer).is_ok_and(|read| read > 0) {}
        self.updates.try_iter().collect()
    }
}

fn follow_address(watch: OwnedFd, changes: Sender<Message>) {
    let mut buffer = [0u8; 4096];
    while rustix::io::read(&watch, &mut buffer).is_ok_and(|read| read > 0) {
        if changes.send(Message::Address).is_err() {
            return;
        }
    }
}

fn address_file(socket: &OsStr) -> Option<PathBuf> {
    let machine = MACHINE_IDS
        .iter()
        .find_map(|path| fs::read_to_string(path).ok())?;
    let name = format!("{}-unix-{}", machine.trim(), socket.to_string_lossy());
    Some(config_dir()?.join("ibus/bus").join(name))
}

fn read_address(file: &Path) -> Option<String> {
    fs::read_to_string(file)
        .ok()?
        .lines()
        .find_map(|line| line.strip_prefix("IBUS_ADDRESS=").map(str::to_owned))
}
