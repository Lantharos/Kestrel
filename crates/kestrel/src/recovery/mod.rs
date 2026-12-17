mod note;
mod processes;
mod returning;
mod session;

pub(crate) use note::SavedWindow;
pub(crate) use session::save_session;

use std::cell::Cell;
use std::env;
use std::ffi::OsStr;
use std::fs::{self, DirBuilder, File};
use std::os::fd::OwnedFd;
use std::os::unix::fs::DirBuilderExt;
use std::path::PathBuf;
use std::time::Duration;

use kestrel_protocols::activation::server::kestrel_activation_v1::KestrelActivationV1;
use rustix::time::{
    Itimerspec, TimerfdClockId, TimerfdFlags, TimerfdTimerFlags, Timespec, timerfd_create,
    timerfd_settime,
};

use wayland_server::Resource;

use crate::Error;
use crate::poller::Poller;
use crate::state::State;
use note::Writer;
use returning::Returning;

const RESTARTED: &str = "KESTREL_RESTARTED";
const LOCKED: &str = "locked";
const NOTE_AFTER: Duration = Duration::from_millis(500);

pub(crate) struct Recovery {
    folder: PathBuf,
    writer: Writer,
    changed: Cell<bool>,
    unpublished: Cell<bool>,
    timer: OwnedFd,
    token: u64,
    armed: bool,
    returning: Returning,
    lost: Vec<String>,
    reopener: Option<KestrelActivationV1>,
    pub(crate) locked_before: bool,
    pub(crate) restarted: bool,
}

impl Recovery {
    pub(crate) fn open(
        socket: &OsStr,
        poller: &mut Poller,
        reopen: bool,
        session: bool,
    ) -> Result<Self, Error> {
        let folder =
            PathBuf::from(env::var_os("XDG_RUNTIME_DIR").ok_or("XDG_RUNTIME_DIR isn't set")?)
                .join("kestrel")
                .join(socket);
        DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&folder)?;
        let restarted = env::var_os(RESTARTED).is_some();
        unsafe { env::remove_var(RESTARTED) };
        let locked = folder.join(LOCKED);
        let (returning, lost, locked_before) = if restarted {
            let (returning, lost) = Returning::after_crash(note::read(&folder), poller);
            (returning, lost, locked.exists())
        } else {
            let _ = fs::remove_file(&locked);
            let (returning, lost) = Returning::at_login(if session {
                session::take(reopen)
            } else {
                Vec::new()
            });
            (returning, lost, false)
        };
        let timer = timerfd_create(
            TimerfdClockId::Monotonic,
            TimerfdFlags::NONBLOCK | TimerfdFlags::CLOEXEC,
        )?;
        let token = poller.reserve();
        poller.watch(&timer, token)?;
        let mut recovery = Self {
            writer: Writer::start(folder.clone()),
            folder,
            changed: Cell::new(false),
            unpublished: Cell::new(false),
            timer,
            token,
            armed: false,
            returning,
            lost,
            reopener: None,
            locked_before,
            restarted,
        };
        if let Some(left) = recovery.returning.awaiting_for() {
            recovery.arm(left);
        }
        Ok(recovery)
    }

    pub(crate) fn reopen(&mut self, app_id: String) {
        match self
            .reopener
            .as_ref()
            .filter(|reopener| reopener.is_alive())
        {
            Some(reopener) => reopener.reopen(app_id),
            None => self.lost.push(app_id),
        }
    }

    pub(crate) fn offer_reopener(&mut self, listener: &KestrelActivationV1) {
        if self.reopener.as_ref().is_some_and(Resource::is_alive) {
            return;
        }
        for app_id in std::mem::take(&mut self.lost) {
            listener.reopen(app_id);
        }
        self.reopener = Some(listener.clone());
    }

    pub(crate) fn windows_changed(&self) {
        self.changed.set(true);
        self.unpublished.set(true);
    }

    pub(crate) fn note_locked(&self, locked: bool) {
        let marker = self.folder.join(LOCKED);
        let noted = if locked {
            File::create(marker).map(drop)
        } else {
            fs::remove_file(marker)
        };
        if let Err(error) = noted {
            eprintln!("kestrel: whether the session is locked couldn't be noted: {error}");
        }
    }

    fn arm(&mut self, after: Duration) {
        let spec = Itimerspec {
            it_interval: Timespec {
                tv_sec: 0,
                tv_nsec: 0,
            },
            it_value: Timespec::try_from(after.max(Duration::from_millis(1)))
                .expect("note waits fit a timespec"),
        };
        timerfd_settime(&self.timer, TimerfdTimerFlags::empty(), &spec)
            .expect("the note timer can always be armed");
        self.armed = true;
    }
}

impl State {
    pub(crate) fn schedule_note(&mut self) {
        if self.recovery.unpublished.replace(false) {
            self.publish_windows();
        }
        if self.recovery.changed.get() && !self.recovery.armed {
            self.recovery.arm(NOTE_AFTER);
        }
    }

    pub(crate) fn note_due(&mut self, token: u64) -> bool {
        if token != self.recovery.token {
            return false;
        }
        let mut expirations = [0; 8];
        let _ = rustix::io::read(&self.recovery.timer, &mut expirations);
        self.recovery.armed = false;
        if let Some(left) = self.recovery.returning.awaiting_for() {
            self.recovery.arm(left);
            return true;
        }
        self.recovery.returning.end(&mut self.poller);
        self.recovery.changed.set(false);
        let page = serde_json::to_string(&self.open_windows()).expect("windows always serialize");
        self.recovery.writer.write(page);
        true
    }
}
