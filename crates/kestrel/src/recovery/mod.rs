mod key;
mod lost;
mod note;
mod processes;
mod returning;
mod session;

pub(crate) use key::window_key;
pub(crate) use note::{SavedWindow, Writer};

use std::cell::Cell;
use std::env;
use std::ffi::OsStr;
use std::fs::{self, DirBuilder, File};
use std::os::unix::fs::DirBuilderExt;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use kestrel_protocols::activation::server::kestrel_activation_v1::KestrelActivationV1;
use rustix::process::Pid;

use wayland_server::Resource;

use crate::Error;
use crate::poller::Poller;
use crate::state::State;
use crate::timer::Timer;
use lost::LostApp;
use returning::Returning;

const RESTARTED: &str = "KESTREL_RESTARTED";
const LOCKED: &str = "locked";
const SESSION: &str = "session";
const NOTE_AFTER: Duration = Duration::from_millis(500);

pub(crate) struct Recovery {
    folder: PathBuf,
    pub(crate) writer: Writer,
    changed: Cell<bool>,
    unpublished: Cell<bool>,
    timer: Timer,
    token: u64,
    returning: Returning,
    lost: Vec<LostApp>,
    reopener: Option<KestrelActivationV1>,
    pub(crate) locked_before: bool,
    pub(crate) restarted: bool,
    pub(crate) session: Option<Pid>,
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
        let session_note = folder.join(SESSION);
        let noted = env::var_os(RESTARTED).and_then(|_| fs::read_to_string(&session_note).ok());
        unsafe { env::remove_var(RESTARTED) };
        let restarted = noted.is_some();
        let running = noted.and_then(|pid| Pid::from_raw(pid.parse().ok()?));
        let locked = folder.join(LOCKED);
        let (returning, lost, locked_before) = if restarted {
            let (returning, lost) = Returning::after_crash(note::read(&folder), poller);
            (returning, lost, locked.exists())
        } else {
            let _ = fs::remove_file(&locked);
            let _ = fs::remove_file(&session_note);
            let (returning, lost) = Returning::at_login(if session {
                session::read(reopen)
            } else {
                Vec::new()
            });
            (returning, lost, false)
        };
        let timer = Timer::new()?;
        let token = poller.reserve();
        poller.watch(timer.fd(), token)?;
        let mut recovery = Self {
            writer: Writer::start(folder.clone(), session),
            folder,
            changed: Cell::new(session),
            unpublished: Cell::new(false),
            timer,
            token,
            returning,
            lost,
            reopener: None,
            locked_before,
            restarted,
            session: running,
        };
        if let Some(left) = recovery.returning.awaiting_for() {
            recovery.arm(left);
        }
        Ok(recovery)
    }

    fn reopen(&mut self, app: LostApp) {
        match self
            .reopener
            .as_ref()
            .filter(|reopener| reopener.is_alive())
        {
            Some(reopener) => app.offer(reopener),
            None => self.lost.push(app),
        }
    }

    pub(crate) fn offer_reopener(&mut self, listener: &KestrelActivationV1) {
        if self.reopener.as_ref().is_some_and(Resource::is_alive) {
            return;
        }
        for app in std::mem::take(&mut self.lost) {
            app.offer(listener);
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

    pub(crate) fn note_session(&self, command: Option<Pid>) {
        let pid = command.map_or_else(String::new, |pid| pid.as_raw_nonzero().to_string());
        if let Err(error) = fs::write(self.folder.join(SESSION), pid) {
            eprintln!("kestrel: the running session couldn't be noted: {error}");
        }
    }

    fn arm(&mut self, after: Duration) {
        self.timer.arm(Some(Instant::now() + after));
    }
}

impl State {
    pub(crate) fn schedule_note(&mut self) {
        if self.recovery.unpublished.replace(false) {
            self.publish_windows();
        }
        if self.recovery.changed.get() && self.recovery.timer.armed().is_none() {
            self.recovery.arm(NOTE_AFTER);
        }
    }

    pub(crate) fn note_due(&mut self, token: u64) -> bool {
        if token != self.recovery.token {
            return false;
        }
        self.recovery.timer.fired();
        if let Some(left) = self.recovery.returning.awaiting_for() {
            self.recovery.arm(left);
            return true;
        }
        self.recovery.returning.end(&mut self.poller);
        self.recovery.changed.set(false);
        self.recovery.writer.write(self.open_windows());
        true
    }
}
