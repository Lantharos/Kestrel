use std::io;
use std::os::fd::{AsRawFd, BorrowedFd, RawFd};
use std::os::unix::net::UnixStream;
use std::sync::Arc;

use wayland_server::backend::{ClientData, ClientId, Handle};
use wayland_server::{Client, DisplayHandle};

use crate::poller::Poller;
use crate::trust::Trust;

pub(crate) const MOST_UNSENT: usize = 1024 * 1024;

pub(crate) struct ClientState {
    pub(crate) inputs: u64,
    pub(crate) xwayland: bool,
    pub(crate) trust: Trust,
    socket: RawFd,
}

impl ClientData for ClientState {}

impl ClientState {
    pub(crate) fn connect(
        display: &mut DisplayHandle,
        stream: UnixStream,
        inputs: u64,
        xwayland: bool,
        trust: Trust,
    ) -> io::Result<Client> {
        let socket = stream.as_raw_fd();
        display.insert_client(
            stream,
            Arc::new(Self {
                inputs,
                xwayland,
                trust,
                socket,
            }),
        )
    }
}

pub(crate) fn unconfined(client: &Client) -> bool {
    client
        .get_data::<ClientState>()
        .is_some_and(|data| !data.trust.confined)
}

pub(crate) struct Flusher {
    handle: Handle,
    clients: Vec<ClientId>,
}

impl Flusher {
    pub(crate) fn new(display: &DisplayHandle) -> Self {
        Self {
            handle: display.backend_handle(),
            clients: Vec::new(),
        }
    }

    pub(crate) fn flush(&mut self, poller: &Poller) {
        let clients = &mut self.clients;
        self.handle.with_all_clients(|client| clients.push(client));
        for client in self.clients.drain(..) {
            let blocked = self
                .handle
                .flush(Some(client.clone()))
                .is_err_and(|error| error.kind() == io::ErrorKind::WouldBlock);
            if blocked && let Ok(data) = self.handle.get_client_data(client) {
                let state = data
                    .downcast_ref::<ClientState>()
                    .expect("every client is connected with its state");
                let socket = unsafe { BorrowedFd::borrow_raw(state.socket) };
                if let Err(error) = poller.wake_when_writable(socket) {
                    eprintln!("kestrel: an app that fell behind can't be waited for: {error}");
                }
            }
        }
    }
}
