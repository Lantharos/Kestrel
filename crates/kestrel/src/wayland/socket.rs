use std::env;
use std::ffi::{OsStr, OsString};
use std::io;
use std::os::fd::{AsFd, BorrowedFd, FromRawFd, RawFd};
use std::os::unix::net::{UnixListener, UnixStream};

use rustix::io::{FdFlags, fcntl_setfd};
use wayland_server::ListeningSocket;

use crate::Error;

const INHERITED_NAME: &str = "WAYLAND_SOCKET_NAME";
const INHERITED_FD: &str = "WAYLAND_SOCKET_FD";

pub(crate) enum Listener {
    Own(ListeningSocket),
    Inherited {
        listener: UnixListener,
        name: OsString,
    },
}

impl Listener {
    pub(crate) fn open(own_name: Option<String>) -> Result<Self, Error> {
        let name = env::var_os(INHERITED_NAME);
        let fd = env::var(INHERITED_FD).ok();
        unsafe {
            env::remove_var(INHERITED_NAME);
            env::remove_var(INHERITED_FD);
        }
        match (name, fd) {
            (None, None) => Ok(Self::Own(match own_name {
                Some(name) => ListeningSocket::bind(name)?,
                None => ListeningSocket::bind_auto("wayland", 1..33)?,
            })),
            (Some(name), Some(fd)) => {
                let fd: RawFd = fd.parse()?;
                let listener = unsafe { UnixListener::from_raw_fd(fd) };
                fcntl_setfd(&listener, FdFlags::CLOEXEC)?;
                listener.set_nonblocking(true)?;
                Ok(Self::Inherited { listener, name })
            }
            _ => Err(format!("{INHERITED_NAME} and {INHERITED_FD} come together").into()),
        }
    }

    pub(crate) fn name(&self) -> Result<&OsStr, Error> {
        match self {
            Self::Own(socket) => Ok(socket.socket_name().ok_or("the socket has no name")?),
            Self::Inherited { name, .. } => Ok(name),
        }
    }

    pub(crate) fn accept(&self) -> io::Result<Option<UnixStream>> {
        match self {
            Self::Own(socket) => socket.accept(),
            Self::Inherited { listener, .. } => match listener.accept() {
                Ok((stream, _)) => Ok(Some(stream)),
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => Ok(None),
                Err(error) => Err(error),
            },
        }
    }
}

impl AsFd for Listener {
    fn as_fd(&self) -> BorrowedFd<'_> {
        match self {
            Self::Own(socket) => socket.as_fd(),
            Self::Inherited { listener, .. } => listener.as_fd(),
        }
    }
}
