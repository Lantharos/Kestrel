use std::os::fd::OwnedFd;
use std::time::Duration;

use rustix::time::{
    Itimerspec, TimerfdClockId, TimerfdFlags, TimerfdTimerFlags, Timespec, timerfd_create,
    timerfd_settime,
};
use x11rb::connection::Connection;
use x11rb::protocol::res;

use crate::Error;
use crate::state::State;
use crate::xwayland::wm::Wm;

const LINGER: Duration = Duration::from_secs(10);
const SERVER: u32 = 0;

pub(super) fn timer() -> Result<OwnedFd, Error> {
    Ok(timerfd_create(
        TimerfdClockId::Monotonic,
        TimerfdFlags::NONBLOCK | TimerfdFlags::CLOEXEC,
    )?)
}

fn set(timer: &OwnedFd, wait: Duration) {
    let spec = Itimerspec {
        it_interval: Timespec {
            tv_sec: 0,
            tv_nsec: 0,
        },
        it_value: Timespec::try_from(wait).expect("the linger time fits a timespec"),
    };
    timerfd_settime(timer, TimerfdTimerFlags::empty(), &spec)
        .expect("the linger timer can always be armed");
}

impl Wm {
    fn alone(&self) -> bool {
        let ours = self.connection.setup().resource_id_base;
        self.windows.is_empty()
            && res::query_clients(&self.connection)
                .ok()
                .and_then(|cookie| cookie.reply().ok())
                .is_some_and(|reply| {
                    reply
                        .clients
                        .iter()
                        .all(|client| [ours, SERVER].contains(&client.resource_base))
                })
    }
}

impl State {
    pub(super) fn x11_windows_changed(&mut self) {
        let (Some(wm), Some(timer)) = (&self.xwayland.wm, &self.xwayland.linger) else {
            return;
        };
        let wait = if wm.windows.is_empty() {
            LINGER
        } else {
            Duration::ZERO
        };
        set(timer, wait);
    }

    pub(super) fn xwayland_lingered(&mut self) -> Result<(), Error> {
        if let Some(timer) = &self.xwayland.linger {
            let mut expirations = [0; 8];
            let _ = rustix::io::read(timer, &mut expirations);
        }
        if self.xwayland.wm.as_ref().is_some_and(Wm::alone) {
            self.xwayland.process = None;
            return self.xwayland_exited();
        }
        Ok(())
    }
}
