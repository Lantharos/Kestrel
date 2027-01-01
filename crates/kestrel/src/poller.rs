use std::collections::HashMap;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};

use rustix::event::epoll::{self, CreateFlags, Event, EventData, EventFlags};
use rustix::io::Errno;
use rustix::time::Timespec;

use crate::Error;

pub(crate) const LISTENER: u64 = 1;
pub(crate) const DISPLAY: u64 = 2;
pub(crate) const SETTINGS: u64 = 3;
pub(crate) const IDLE: u64 = 4;
pub(crate) const SHORTCUT_REPEAT: u64 = 5;
pub(crate) const LAUNCHES: u64 = 6;
pub(crate) const IBUS: u64 = 7;
pub(crate) const SESSION_INHIBITORS: u64 = 8;
pub(crate) const ORIENTATION: u64 = 9;
pub(crate) const ACCESS: u64 = 10;
pub(crate) const PROFILES: u64 = 11;
pub(crate) const POWER_PROFILE: u64 = 12;
pub(crate) const PALETTE: u64 = 13;
pub(crate) const BACKEND: std::ops::Range<u64> = 14..22;
pub(crate) const XWAYLAND: std::ops::Range<u64> = 22..32;
pub(crate) const PINGS: u64 = XWAYLAND.end;
pub(crate) const WORKSPACES: u64 = PINGS + 1;
pub(crate) const KEYS: u64 = WORKSPACES + 1;
pub(crate) const VISUALS: u64 = KEYS + 1;
pub(crate) const FOCUS: u64 = VISUALS + 1;
pub(crate) const HIDDEN: u64 = FOCUS + 1;
pub(crate) const VISITOR: u64 = HIDDEN + 1;
pub(crate) const CORNER: u64 = VISITOR + 1;
pub(crate) const RELIGHT: u64 = CORNER + 1;
pub(crate) const TANDEM_LABELS: u64 = RELIGHT + 1;
pub(crate) const TANDEM_INK: u64 = TANDEM_LABELS + 1;
pub(crate) const TANDEM_TIMER: u64 = TANDEM_INK + 1;
pub(crate) const TANDEM_PACE: u64 = TANDEM_TIMER + 1;
pub(crate) const WALLPAPER: u64 = TANDEM_PACE + 1;
pub(crate) const DISPLAY_TRIAL: u64 = WALLPAPER + 1;
pub(crate) const CURSOR: u64 = DISPLAY_TRIAL + 1;
pub(crate) const WITHDRAWN: u64 = CURSOR + 1;
pub(crate) const PACE: u64 = WITHDRAWN + 1;
pub(crate) const TONES: u64 = PACE + 1;
pub(crate) const CLIENT_READY: u64 = TONES + 1;
pub(crate) const CUSTOM_LAYOUTS: u64 = CLIENT_READY + 1;
pub(crate) const COMPOSE: u64 = CUSTOM_LAYOUTS + 1;
pub(crate) const CAPTURES: u64 = COMPOSE + 1;
pub(crate) const LAUNCHERS: u64 = CAPTURES + 1;
const FIRST_DYNAMIC: u64 = CAPTURES + 1;

pub(crate) struct Poller {
    epoll: OwnedFd,
    owned: HashMap<u64, OwnedFd>,
    next: u64,
    events: Vec<Event>,
}

impl Poller {
    pub(crate) fn new() -> Result<Self, Error> {
        Ok(Self {
            epoll: epoll::create(CreateFlags::CLOEXEC)?,
            owned: HashMap::new(),
            next: FIRST_DYNAMIC,
            events: Vec::with_capacity(64),
        })
    }

    pub(crate) fn watch(&self, fd: impl AsFd, token: u64) -> Result<(), Error> {
        Ok(epoll::add(
            &self.epoll,
            fd,
            EventData::new_u64(token),
            EventFlags::IN,
        )?)
    }

    pub(crate) fn wake_when_writable(&self, fd: BorrowedFd<'_>) -> Result<(), Error> {
        let token = EventData::new_u64(CLIENT_READY);
        let once = EventFlags::OUT | EventFlags::ONESHOT;
        match epoll::modify(&self.epoll, fd, token, once) {
            Err(Errno::NOENT) => Ok(epoll::add(&self.epoll, fd, token, once)?),
            result => Ok(result?),
        }
    }

    pub(crate) fn unwatch(&self, fd: impl AsFd) -> Result<(), Error> {
        Ok(epoll::delete(&self.epoll, fd)?)
    }

    pub(crate) fn reserve(&mut self) -> u64 {
        self.next += 1;
        self.next - 1
    }

    pub(crate) fn own(&mut self, fd: OwnedFd) -> Result<u64, Error> {
        let token = self.next;
        self.next += 1;
        self.watch(&fd, token)?;
        self.owned.insert(token, fd);
        Ok(token)
    }

    pub(crate) fn forget(&mut self, token: u64) {
        if let Some(fd) = self.owned.remove(&token) {
            let _ = epoll::delete(&self.epoll, &fd);
        }
    }

    pub(crate) fn wait_into(&mut self, tokens: &mut Vec<u64>, settled: bool) -> Result<(), Error> {
        let at_once = Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        loop {
            self.events.clear();
            match epoll::wait(
                &self.epoll,
                rustix::buffer::spare_capacity(&mut self.events),
                (!settled).then_some(&at_once),
            ) {
                Err(Errno::INTR) => continue,
                result => result?,
            };
            break;
        }
        tokens.clear();
        tokens.extend(self.events.iter().map(|event| event.data.u64()));
        Ok(())
    }
}
