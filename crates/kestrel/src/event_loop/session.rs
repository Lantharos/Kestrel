use std::ffi::OsStr;
use std::process::{Child, Command};

use rustix::process::{Pid, PidfdFlags, pidfd_open};

use crate::Error;
use crate::options::Handed;
use crate::state::State;

pub(super) struct Session {
    child: Option<Child>,
    token: u64,
}

impl Session {
    pub(super) fn open(
        state: &mut State,
        socket: &OsStr,
        command: &[String],
        handed: &Handed,
    ) -> Result<Option<Self>, Error> {
        if state.recovery.restarted {
            return Self::resume(state);
        }
        let Some((program, arguments)) = command.split_first() else {
            state.recovery.note_session(None);
            return Ok(None);
        };
        let desktop = state.settings.desktop();
        let mut child = Command::new(program);
        crate::confinement::configure(&mut child);
        crate::limits::restore(&mut child);
        child
            .args(arguments)
            .env("WAYLAND_DISPLAY", socket)
            .env("XCURSOR_THEME", desktop.cursor_theme)
            .env("XCURSOR_SIZE", desktop.cursor_size.to_string())
            .env_remove("WAYLAND_SOCKET");
        if state.renderer.venus_without_virgl_modifiers() {
            child.env("KESTREL_VENUS_NO_MODIFIERS", "1");
        } else {
            child.env_remove("KESTREL_VENUS_NO_MODIFIERS");
        }
        match state.xwayland.display() {
            Some(display) => child.env("DISPLAY", display),
            None => child.env_remove("DISPLAY"),
        };
        handed.pass_to(&mut child);
        let child = child.spawn()?;
        let pid = Pid::from_child(&child);
        state.recovery.note_session(Some(pid));
        Ok(Some(Self {
            child: Some(child),
            token: state.poller.own(pidfd_open(pid, PidfdFlags::empty())?)?,
        }))
    }

    fn resume(state: &mut State) -> Result<Option<Self>, Error> {
        let Some(pid) = state.recovery.session else {
            return Ok(None);
        };
        match pidfd_open(pid, PidfdFlags::empty()) {
            Ok(running) => Ok(Some(Self {
                child: None,
                token: state.poller.own(running)?,
            })),
            Err(_) => {
                state.running = false;
                Ok(None)
            }
        }
    }

    pub(super) fn token(&self) -> u64 {
        self.token
    }

    pub(super) fn end(self) -> Result<bool, Error> {
        let Some(mut child) = self.child else {
            return Ok(false);
        };
        if let Some(status) = child.try_wait()? {
            return Ok(status.success());
        }
        let _ = child.kill();
        let _ = child.wait();
        Ok(false)
    }
}
