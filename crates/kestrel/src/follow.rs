use std::collections::HashMap;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use futures_lite::StreamExt;
use rustix::event::{EventfdFlags, eventfd};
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
    signal: Arc<OwnedFd>,
}

impl<T: Send + 'static> Followed<T> {
    pub(crate) fn start(service: Service, read: fn(&Properties) -> T) -> Result<Self, Error> {
        let signal = Arc::new(eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?);
        let wake = signal.clone();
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
            signal,
        })
    }

    pub(crate) fn fd(&self) -> BorrowedFd<'_> {
        self.signal.as_fd()
    }

    pub(crate) fn latest(&self) -> Option<T> {
        let _ = rustix::io::read(&self.signal, &mut [0; 8]);
        self.changes.try_iter().last()
    }
}

async fn listen<T>(
    service: Service,
    read: fn(&Properties) -> T,
    changes: Sender<T>,
    wake: Arc<OwnedFd>,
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
        let _ = rustix::io::write(&wake, &1u64.to_ne_bytes());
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
