use std::collections::HashMap;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use futures_lite::StreamExt;
use rustix::pipe::{PipeFlags, pipe_with};
use zbus::message::Type;
use zbus::{Connection, MatchRule, MessageStream, OwnedVariant};

use crate::Error;

const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const BUS: &str = "org.freedesktop.DBus";

pub(crate) type Properties = HashMap<String, OwnedVariant>;

#[derive(Clone, Copy)]
pub(crate) enum Bus {
    System,
    Session,
}

#[derive(Clone, Copy)]
pub(crate) struct Service {
    pub(crate) bus: Bus,
    pub(crate) name: &'static str,
    pub(crate) path: &'static str,
    pub(crate) interface: &'static str,
}

pub(crate) struct Followed<T> {
    changes: Receiver<T>,
    woken: OwnedFd,
}

impl<T: Send + 'static> Followed<T> {
    pub(crate) fn start(service: Service, read: fn(&Properties) -> T) -> Result<Self, Error> {
        let (woken, wake) = pipe_with(PipeFlags::CLOEXEC | PipeFlags::NONBLOCK)?;
        let (changes, received) = mpsc::channel();
        thread::Builder::new()
            .name(format!("kestrel-{}", service.interface))
            .spawn(move || {
                if let Err(error) = zbus::block_on(listen(service, read, changes, wake)) {
                    eprintln!("kestrel: {} can't be followed: {error}", service.interface);
                }
            })?;
        Ok(Self {
            changes: received,
            woken,
        })
    }

    pub(crate) fn fd(&self) -> BorrowedFd<'_> {
        self.woken.as_fd()
    }

    pub(crate) fn latest(&self) -> Option<T> {
        let mut buffer = [0u8; 64];
        while rustix::io::read(&self.woken, &mut buffer).is_ok_and(|read| read > 0) {}
        self.changes.try_iter().last()
    }
}

async fn listen<T>(
    service: Service,
    read: fn(&Properties) -> T,
    changes: Sender<T>,
    wake: OwnedFd,
) -> zbus::Result<()> {
    let connection = match service.bus {
        Bus::System => Connection::system().await?,
        Bus::Session => Connection::session().await?,
    };
    let properties = MatchRule::builder()
        .msg_type(Type::Signal)
        .interface(PROPERTIES)
        .member("PropertiesChanged")
        .path(service.path)
        .arg(0, service.interface)
        .build()?;
    let owners = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender(BUS)
        .interface(BUS)
        .member("NameOwnerChanged")
        .arg(0, service.name)
        .build()?;
    let properties = MessageStream::for_match_rule(properties, &connection, None).await?;
    let owners = MessageStream::for_match_rule(owners, &connection, None).await?;
    let mut heard = properties.or(owners);
    loop {
        let all = every_property(&connection, service)
            .await
            .unwrap_or_default();
        if changes.send(read(&all)).is_err() {
            return Ok(());
        }
        let _ = rustix::io::write(&wake, &[1]);
        if heard.next().await.is_none() {
            return Ok(());
        }
    }
}

async fn every_property(connection: &Connection, service: Service) -> zbus::Result<Properties> {
    connection
        .call_method(
            Some(service.name),
            service.path,
            Some(PROPERTIES),
            "GetAll",
            &(service.interface,),
        )
        .await?
        .body()
        .deserialize()
}
