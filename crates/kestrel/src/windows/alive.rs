use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::time::{Duration, Instant};

use rustix::process::{Pid, Signal, kill_process};
use rustix::time::{
    Itimerspec, TimerfdClockId, TimerfdFlags, TimerfdTimerFlags, Timespec, timerfd_create,
    timerfd_settime,
};
use wayland_protocols::xdg::shell::server::xdg_wm_base::XdgWmBase;
use wayland_server::Resource;
use wayland_server::backend::ObjectId;

use crate::Error;
use crate::state::State;
use crate::windows::Shell;

const ANSWER_WITHIN: Duration = Duration::from_secs(5);

#[derive(Default)]
pub(crate) struct Alive {
    ping: Option<(u32, Instant)>,
    last_checked: Option<Instant>,
    recheck: Option<Instant>,
    pub(crate) frozen: bool,
}

impl Alive {
    fn due(&self) -> Option<Instant> {
        let ping = self
            .ping
            .filter(|_| !self.frozen && self.recheck.is_none())
            .map(|(_, sent)| sent + ANSWER_WITHIN);
        ping.into_iter().chain(self.recheck).min()
    }
}

pub(crate) struct Pings {
    timer: OwnedFd,
    pub(crate) wm_bases: Vec<XdgWmBase>,
}

impl Pings {
    pub(crate) fn new() -> Result<Self, Error> {
        Ok(Self {
            timer: timerfd_create(
                TimerfdClockId::Monotonic,
                TimerfdFlags::NONBLOCK | TimerfdFlags::CLOEXEC,
            )?,
            wm_bases: Vec::new(),
        })
    }

    pub(crate) fn fd(&self) -> BorrowedFd<'_> {
        self.timer.as_fd()
    }

    fn arm(&self, due: Option<Instant>) {
        let wait = due.map_or(Duration::ZERO, |due| {
            due.saturating_duration_since(Instant::now())
                .max(Duration::from_millis(1))
        });
        let spec = Itimerspec {
            it_interval: Timespec {
                tv_sec: 0,
                tv_nsec: 0,
            },
            it_value: Timespec::try_from(wait).expect("ping waits fit a timespec"),
        };
        timerfd_settime(&self.timer, TimerfdTimerFlags::empty(), &spec)
            .expect("the ping timer can always be armed");
    }
}

impl State {
    pub(crate) fn check_alive(&mut self, id: &ObjectId) {
        if !self.windows.window(id).is_some_and(|window| {
            window.mapped
                && window.alive.ping.is_none()
                && window
                    .alive
                    .last_checked
                    .is_none_or(|checked| checked.elapsed() >= ANSWER_WITHIN)
        }) {
            return;
        }
        let serial = self.next_serial();
        let window = self.windows.window(id).expect("checked above");
        let sent = match &window.shell {
            Shell::Xdg { toplevel, .. } => {
                let wm_base = self
                    .pings
                    .wm_bases
                    .iter()
                    .find(|wm_base| wm_base.id().same_client_as(&toplevel.id()));
                if let Some(wm_base) = wm_base {
                    wm_base.ping(serial);
                }
                wm_base.is_some()
            }
            Shell::X11(window) => self.xwayland.ping(*window, serial),
        };
        if !sent {
            return;
        }
        if let Some(window) = self.windows.window_mut(id) {
            window.alive.ping = Some((serial, Instant::now()));
        }
        self.arm_pings();
    }

    pub(crate) fn pong(&mut self, serial: u32) {
        let Some(window) = self
            .windows
            .stack
            .iter_mut()
            .find(|window| window.alive.ping.is_some_and(|(sent, _)| sent == serial))
        else {
            return;
        };
        let was_frozen = window.alive.frozen;
        window.alive = Alive {
            last_checked: Some(Instant::now()),
            ..Alive::default()
        };
        let id = window.surface.clone();
        if was_frozen {
            self.window_state_changed(&id);
        }
        self.arm_pings();
    }

    pub(crate) fn keep_waiting(&mut self, id: &ObjectId) {
        let Some(window) = self
            .windows
            .window_mut(id)
            .filter(|window| window.alive.frozen)
        else {
            return;
        };
        window.alive.frozen = false;
        window.alive.recheck = Some(Instant::now() + ANSWER_WITHIN);
        self.window_state_changed(id);
        self.arm_pings();
    }

    pub(crate) fn force_quit(&mut self, id: &ObjectId) {
        let Some(window) = self.windows.window(id) else {
            return;
        };
        match window.shell {
            Shell::X11(window) => self.xwayland.force_quit(window),
            Shell::Xdg { .. } => {
                if let Some(pid) = window.pid.and_then(Pid::from_raw) {
                    let _ = kill_process(pid, Signal::KILL);
                }
            }
        }
    }

    pub(crate) fn pings_due(&mut self) {
        let mut expirations = [0; 8];
        let _ = rustix::io::read(&self.pings.timer, &mut expirations);
        let now = Instant::now();
        let frozen: Vec<ObjectId> = self
            .windows
            .stack
            .iter_mut()
            .filter(|window| window.alive.due().is_some_and(|due| due <= now))
            .map(|window| {
                window.alive.recheck = None;
                window.alive.frozen = true;
                window.surface.clone()
            })
            .collect();
        for id in &frozen {
            self.window_state_changed(id);
        }
        self.arm_pings();
    }

    fn arm_pings(&self) {
        let due = self
            .windows
            .stack
            .iter()
            .filter_map(|window| window.alive.due())
            .min();
        self.pings.arm(due);
    }
}
