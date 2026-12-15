use std::io;
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::net::UnixStream;

use reis::eis::{self, connection::DisconnectReason, handshake::ContextType};
use reis::handshake::EisHandshaker;
use reis::request::{DeviceCapability, EisRequest, EisRequestConverter};
use reis::{PendingRequestResult, enumflags2::BitFlags};
use wayland_server::backend::ObjectId;

use kestrel_protocols::remote_input::server::kestrel_remote_input_session_v1::Devices as Allowed;

use crate::remote::devices::Devices;
use crate::remote::inject::Held;

const FIRST_SERIAL: u32 = 1;

pub(super) fn allowed(devices: Allowed) -> BitFlags<DeviceCapability> {
    let mut allowed = BitFlags::empty();
    if devices.contains(Allowed::Keyboard) {
        allowed |= DeviceCapability::Keyboard;
    }
    if devices.contains(Allowed::Pointer) {
        allowed |= DeviceCapability::Pointer
            | DeviceCapability::PointerAbsolute
            | DeviceCapability::Scroll
            | DeviceCapability::Button;
    }
    if devices.contains(Allowed::Touchscreen) {
        allowed |= DeviceCapability::Touch;
    }
    allowed
}

enum Phase {
    Greeting(EisHandshaker),
    Talking(EisRequestConverter),
}

pub(crate) struct Connection {
    pub(crate) session: ObjectId,
    pub(crate) token: u64,
    context: eis::Context,
    phase: Phase,
    pub(super) allowed: BitFlags<DeviceCapability>,
    pub(super) devices: Devices,
    pub(super) held: Held,
}

impl Connection {
    pub(super) fn accept(
        socket: UnixStream,
        session: ObjectId,
        token: u64,
        allowed: BitFlags<DeviceCapability>,
    ) -> io::Result<Self> {
        let context = eis::Context::new(socket)?;
        let handshaker = EisHandshaker::new(&context, FIRST_SERIAL);
        Ok(Self {
            session,
            token,
            context,
            phase: Phase::Greeting(handshaker),
            allowed,
            devices: Devices::default(),
            held: Held::default(),
        })
    }

    pub(super) fn fd(&self) -> BorrowedFd<'_> {
        self.context.as_fd()
    }

    pub(super) fn read(&mut self) -> Result<Vec<EisRequest>, reis::Error> {
        self.context.read()?;
        let mut requests = Vec::new();
        while let Some(pending) = self.context.pending_request() {
            let request = match pending {
                PendingRequestResult::Request(request) => request,
                PendingRequestResult::ParseError(error) => return Err(error.into()),
                PendingRequestResult::InvalidObject(_) => continue,
            };
            match &mut self.phase {
                Phase::Greeting(handshaker) => {
                    if let Some(greeted) = handshaker.handle_request(request)? {
                        self.start(EisRequestConverter::new(
                            &self.context,
                            greeted,
                            FIRST_SERIAL,
                        ))?;
                    }
                }
                Phase::Talking(converter) => {
                    converter.handle_request(request)?;
                    while let Some(request) = converter.next_request() {
                        requests.push(request);
                    }
                }
            }
        }
        Ok(requests)
    }

    fn start(&mut self, converter: EisRequestConverter) -> Result<(), reis::Error> {
        let handle = converter.handle();
        if handle.context_type() != ContextType::Sender {
            handle.disconnected(
                DisconnectReason::Mode,
                Some("Kestrel only takes input from senders"),
            );
            return Err(io::Error::from(io::ErrorKind::Unsupported).into());
        }
        self.devices.seat = Some(handle.add_seat(Some("remote"), self.allowed));
        let _ = handle.flush();
        self.phase = Phase::Talking(converter);
        Ok(())
    }

    pub(super) fn handle(&self) -> Option<&reis::request::Connection> {
        match &self.phase {
            Phase::Talking(converter) => Some(converter.handle()),
            Phase::Greeting(_) => None,
        }
    }

    pub(super) fn flush(&self) {
        let _ = self.context.flush();
    }

    pub(super) fn close(mut self) -> Vec<crate::remote::Injected> {
        if let Some(handle) = self.handle() {
            handle.disconnected(DisconnectReason::Disconnected, None);
        }
        self.held.release_all()
    }
}
