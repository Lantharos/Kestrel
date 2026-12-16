use std::io::{self, IoSliceMut};
use std::mem::MaybeUninit;
use std::os::fd::{AsFd, OwnedFd};

use kestrel_protocols::remote_input::client::{
    kestrel_remote_input_manager_v1::KestrelRemoteInputManagerV1,
    kestrel_remote_input_session_v1::{self, Devices, KestrelRemoteInputSessionV1, Reason},
};
use rustix::event::{PollFd, PollFlags, poll};
use rustix::net::{RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, recvmsg};
use wayland_client::globals::registry_queue_init;
use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle, WEnum, delegate_noop};

use crate::Error;
use crate::wayland::capture::Events;
use crate::wayland::source::{self, Subject};

const SOCKETS_PER_MESSAGE: usize = 4;

const CONFINED_SINCE: u32 = 2;

pub(crate) fn run(subject: &Subject, confined: bool) -> Result<(), Error> {
    let connection = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<Events>(&connection)?;
    let handle = queue.handle();
    let lowest = if confined { CONFINED_SINCE } else { 1 };
    let manager: KestrelRemoteInputManagerV1 =
        globals.bind(&handle, lowest..=CONFINED_SINCE, ())?;
    let session = manager.create_session(&handle, ());
    let mut events = Events::default();
    for target in &subject.targets {
        let (source, resolved) = source::create(target, &globals, &mut queue, &mut events)?;
        session.add_source(&source, resolved.mapping_id());
    }
    if confined {
        session.confine();
    }
    queue.roundtrip(&mut events)?;
    println!("ready");
    serve(&connection, &mut queue, &mut events, &session)?;
    session.destroy();
    connection.flush()?;
    Ok(())
}

fn serve(
    connection: &Connection,
    queue: &mut EventQueue<Events>,
    events: &mut Events,
    session: &KestrelRemoteInputSessionV1,
) -> Result<(), Error> {
    let control = io::stdin();
    let backend = connection.backend();
    loop {
        let display = backend.poll_fd();
        let mut watched = [
            PollFd::new(&control, PollFlags::IN),
            PollFd::new(&display, PollFlags::IN),
        ];
        poll(&mut watched, None)?;
        let (asked, displayed) = (watched[0].revents(), watched[1].revents());
        if !asked.is_empty() {
            let Some((devices, sockets)) = receive(&control)? else {
                return Ok(());
            };
            if sockets.is_empty() {
                queue.roundtrip(events)?;
                println!("synced");
            }
            for socket in sockets {
                session.connect(socket.as_fd(), Devices::from_bits_truncate(devices));
            }
            connection.flush()?;
        }
        if !displayed.is_empty() {
            if let Some(guard) = queue.prepare_read() {
                guard.read()?;
            }
            queue.dispatch_pending(events)?;
        }
    }
}

fn receive(control: &impl AsFd) -> Result<Option<(u32, Vec<OwnedFd>)>, Error> {
    let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(SOCKETS_PER_MESSAGE))];
    let mut ancillary = RecvAncillaryBuffer::new(&mut space);
    let mut byte = [0; 1];
    let received = recvmsg(
        control,
        &mut [IoSliceMut::new(&mut byte)],
        &mut ancillary,
        RecvFlags::CMSG_CLOEXEC,
    )?;
    if received.bytes == 0 {
        return Ok(None);
    }
    let sockets = ancillary
        .drain()
        .filter_map(|message| match message {
            RecvAncillaryMessage::ScmRights(fds) => Some(fds),
            _ => None,
        })
        .flatten()
        .collect();
    Ok(Some((u32::from(byte[0]), sockets)))
}

delegate_noop!(Events: KestrelRemoteInputManagerV1);

impl Dispatch<KestrelRemoteInputSessionV1, ()> for Events {
    fn event(
        _: &mut Self,
        _: &KestrelRemoteInputSessionV1,
        event: kestrel_remote_input_session_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let kestrel_remote_input_session_v1::Event::Dropped { reason } = event {
            let held = reason == WEnum::Value(Reason::Held);
            println!("dropped {}", if held { "held" } else { "elsewhere" });
        }
    }
}
