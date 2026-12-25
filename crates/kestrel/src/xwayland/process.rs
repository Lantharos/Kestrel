use std::os::fd::{AsRawFd, BorrowedFd, OwnedFd, RawFd};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::process::{Child, Command};
use std::sync::Arc;
use std::thread;
use std::time::Instant;

use rustix::io::FdFlags;
use rustix::net::{AddressFamily, SocketFlags, SocketType};
use rustix::pipe::PipeFlags;
use rustix::process::{Pid, PidfdFlags, WaitOptions, waitpid};
use wayland_server::DisplayHandle;

use crate::Error;
use crate::trust::Trust;
use crate::wayland::ClientState;
use crate::xwayland::sockets::Sockets;

pub(crate) struct Process {
    child: Child,
    pub(super) ibus: Option<Child>,
    pub(crate) exited: OwnedFd,
    pub(crate) ready: OwnedFd,
    pub(crate) wm: Option<UnixStream>,
    pub(super) started: Instant,
}

impl Process {
    pub(crate) fn spawn(
        sockets: &Sockets,
        display: &mut DisplayHandle,
        inputs: u64,
    ) -> Result<Self, Error> {
        let (wayland, xwayland_wayland) = pair()?;
        let (wm, xwayland_wm) = pair()?;
        let (ready, ready_writer) = rustix::pipe::pipe_with(PipeFlags::CLOEXEC)?;
        let inherited: [RawFd; 4] = [
            sockets.listener.as_raw_fd(),
            xwayland_wayland.as_raw_fd(),
            xwayland_wm.as_raw_fd(),
            ready_writer.as_raw_fd(),
        ];
        let mut command = Command::new("Xwayland");
        command
            .arg(format!(":{}", sockets.display))
            .args(["-rootless", "-nolisten", "tcp"])
            .args(["-listenfd", &inherited[0].to_string()])
            .args(["-wm", &inherited[2].to_string()])
            .args(["-displayfd", &inherited[3].to_string()])
            .env("WAYLAND_SOCKET", inherited[1].to_string())
            .env_remove("WAYLAND_DISPLAY")
            .env_remove("DISPLAY");
        unsafe {
            command.pre_exec(move || {
                for fd in inherited {
                    rustix::io::fcntl_setfd(BorrowedFd::borrow_raw(fd), FdFlags::empty())?;
                }
                Ok(())
            });
        }
        let child = command.spawn()?;
        display.insert_client(
            UnixStream::from(wayland),
            Arc::new(ClientState {
                inputs,
                xwayland: true,
                trust: Trust::outside(),
            }),
        )?;
        let exited = rustix::process::pidfd_open(Pid::from_child(&child), PidfdFlags::empty())?;
        Ok(Self {
            child,
            ibus: None,
            exited,
            ready,
            wm: Some(UnixStream::from(wm)),
            started: Instant::now(),
        })
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let mut ended = Vec::with_capacity(2);
        for child in self.ibus.iter_mut().chain([&mut self.child]) {
            let _ = child.kill();
            ended.push(Pid::from_child(child));
        }
        let _ = thread::Builder::new()
            .name("kestrel-x11-ended".into())
            .spawn(move || {
                for pid in ended {
                    let _ = waitpid(Some(pid), WaitOptions::empty());
                }
            });
    }
}

fn pair() -> Result<(OwnedFd, OwnedFd), Error> {
    Ok(rustix::net::socketpair(
        AddressFamily::UNIX,
        SocketType::STREAM,
        SocketFlags::CLOEXEC,
        None,
    )?)
}
