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
    fn alone(&self, ibus: Option<u32>) -> Result<bool, Error> {
        let ours = self.connection.setup().resource_id_base;
        let others: Vec<_> = res::query_clients(&self.connection)?
            .reply()?
            .clients
            .into_iter()
            .filter(|client| ![ours, SERVER].contains(&client.resource_base))
            .map(|client| res::ClientIdSpec {
                client: client.resource_base,
                mask: res::ClientIdMask::LOCAL_CLIENT_PID,
            })
            .collect();
        if others.is_empty() {
            return Ok(true);
        }
        let Some(ibus) = ibus else { return Ok(false) };
        let owners = res::query_client_ids(&self.connection, &others)?
            .reply()?
            .ids;
        Ok(others.iter().all(|client| {
            owners
                .iter()
                .any(|owner| owner.spec.client == client.client && owner.value == [ibus])
        }))
    }
}

impl State {
    pub(super) fn x11_windows_changed(&mut self) {
        let (Some(wm), Some(timer)) = (&self.xwayland.wm, &self.xwayland.linger) else {
            return;
        };
        let wait = if wm.windows.values().all(|window| window.surface.is_none()) {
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
        let ibus = self
            .xwayland
            .process
            .as_ref()
            .and_then(|process| process.ibus.as_ref())
            .map(std::process::Child::id);
        if self
            .xwayland
            .wm
            .as_ref()
            .is_some_and(|wm| wm.alone(ibus).unwrap_or(false))
        {
            self.xwayland.process = None;
            return self.xwayland_exited();
        }
        Ok(())
    }
}
