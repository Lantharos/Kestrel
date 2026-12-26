use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::Path;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Weak};
use std::thread;

use luft_identity::caller::pid_of;
use rustix::net::netlink::SOCK_DIAG;
use rustix::net::sockopt::socket_peercred;
use rustix::net::{AddressFamily, RecvFlags, SendFlags, SocketFlags, SocketType};
use rustix::pipe::{PipeFlags, pipe_with};
use rustix::process::{PidfdGetfdFlags, pidfd_getfd};

use crate::Error;
use crate::trust::Sandbox;
use crate::xwayland::wm::client::ClientProcess;

const REQUEST: u16 = 1;
const SOCK_DIAG_BY_FAMILY: u16 = 20;
const EVERY_STATE: u32 = u32::MAX;
const SHOW_PEER: u32 = 4;
const PEER: u16 = 2;
const NO_COOKIE: [u32; 2] = [u32::MAX; 2];
const ANSWER: usize = 512;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Header {
    len: u32,
    kind: u16,
    flags: u16,
    sequence: u32,
    port: u32,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Question {
    header: Header,
    family: u8,
    protocol: u8,
    pad: u16,
    states: u32,
    inode: u32,
    show: u32,
    cookie: [u32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Socket {
    header: Header,
    family: u8,
    kind: u8,
    state: u8,
    pad: u8,
    inode: u32,
    cookie: [u32; 2],
}

pub(crate) struct HolderSearch {
    pub(crate) ready: OwnedFd,
    found: Receiver<Sandbox>,
    _wanted: Arc<()>,
}

impl HolderSearch {
    pub(crate) fn start(server: OwnedFd, connected: i32) -> Result<Self, Error> {
        let (ready, signal) = pipe_with(PipeFlags::CLOEXEC | PipeFlags::NONBLOCK)?;
        let (sender, found) = mpsc::channel();
        let wanted = Arc::new(());
        let still_wanted = Arc::downgrade(&wanted);
        thread::Builder::new()
            .name("kestrel-x11-owner".into())
            .spawn(move || {
                let holder = running_holder(server.as_fd(), connected, &still_wanted)
                    .and_then(ClientProcess::open);
                let _ = sender.send(holder.map_or_else(Sandbox::unknown, |holder| holder.sandbox));
                drop(signal);
            })?;
        Ok(Self {
            ready,
            found,
            _wanted: wanted,
        })
    }

    pub(crate) fn found(&self) -> Option<Sandbox> {
        match self.found.try_recv() {
            Err(TryRecvError::Empty) => None,
            found => Some(found.unwrap_or_else(|_| Sandbox::unknown())),
        }
    }
}

fn running_holder(server: BorrowedFd<'_>, connected: i32, wanted: &Weak<()>) -> Option<i32> {
    let folder = format!("/proc/{}", pid_of(server)?);
    let diagnostics = rustix::net::socket_with(
        AddressFamily::NETLINK,
        SocketType::DGRAM,
        SocketFlags::CLOEXEC,
        Some(SOCK_DIAG),
    )
    .ok()?;
    let peers: Vec<u32> = sockets(folder.as_ref())
        .filter_map(|(fd, inode)| Some((fd, peer(&diagnostics, inode)?)))
        .filter(|&(fd, _)| made_by(server, fd, connected))
        .map(|(_, peer)| peer)
        .collect();
    if peers.is_empty() {
        return None;
    }
    let mut running: Vec<i32> = std::fs::read_dir("/proc")
        .ok()?
        .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse().ok())
        .collect();
    running.sort_unstable_by_key(|&pid| (pid < connected, pid));
    running
        .into_iter()
        .take_while(|_| wanted.strong_count() > 0)
        .find(|pid| {
            sockets(format!("/proc/{pid}").as_ref()).any(|(_, inode)| peers.contains(&inode))
        })
}

fn sockets(process: &Path) -> impl Iterator<Item = (i32, u32)> {
    std::fs::read_dir(process.join("fd"))
        .into_iter()
        .flatten()
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let target = std::fs::read_link(entry.path()).ok()?;
            let inode = target
                .to_str()?
                .strip_prefix("socket:[")?
                .strip_suffix(']')?;
            Some((
                entry.file_name().to_str()?.parse().ok()?,
                inode.parse().ok()?,
            ))
        })
}

fn made_by(server: BorrowedFd<'_>, fd: i32, pid: i32) -> bool {
    pidfd_getfd(server, fd, PidfdGetfdFlags::empty())
        .and_then(socket_peercred)
        .is_ok_and(|credentials| credentials.pid.as_raw_nonzero().get() == pid)
}

fn peer(diagnostics: &OwnedFd, inode: u32) -> Option<u32> {
    let question = Question {
        header: Header {
            len: size_of::<Question>() as u32,
            kind: SOCK_DIAG_BY_FAMILY,
            flags: REQUEST,
            sequence: 0,
            port: 0,
        },
        family: AddressFamily::UNIX.as_raw() as u8,
        protocol: 0,
        pad: 0,
        states: EVERY_STATE,
        inode,
        show: SHOW_PEER,
        cookie: NO_COOKIE,
    };
    rustix::net::send(
        diagnostics,
        bytemuck::bytes_of(&question),
        SendFlags::empty(),
    )
    .ok()?;
    let mut answer = [0; ANSWER];
    let (_, len) = rustix::net::recv(diagnostics, &mut answer, RecvFlags::empty()).ok()?;
    peer_in(&answer[..len])
}

fn peer_in(answer: &[u8]) -> Option<u32> {
    let (socket, mut attributes) = answer.split_at_checked(size_of::<Socket>())?;
    if bytemuck::pod_read_unaligned::<Socket>(socket).header.kind != SOCK_DIAG_BY_FAMILY {
        return None;
    }
    while let Some((&[len, more, kind, class], rest)) = attributes.split_first_chunk() {
        let len = usize::from(u16::from_ne_bytes([len, more]));
        let value = rest.get(..len.checked_sub(4)?)?;
        if u16::from_ne_bytes([kind, class]) == PEER {
            return Some(u32::from_ne_bytes(value.try_into().ok()?));
        }
        attributes = rest.get(value.len().next_multiple_of(4)..)?;
    }
    None
}
