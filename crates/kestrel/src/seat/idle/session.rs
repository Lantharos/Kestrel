use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use futures_lite::StreamExt;
use rustix::pipe::{PipeFlags, pipe_with};
use zbus::message::Type;
use zbus::{Connection, MatchRule, MessageStream, OwnedVariant};

use crate::Error;

const MANAGER: &str = "org.gnome.SessionManager";
const MANAGER_PATH: &str = "/org/gnome/SessionManager";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const BUS: &str = "org.freedesktop.DBus";
const INHIBITED_ACTIONS: &str = "InhibitedActions";
const INHIBIT_IDLE: u32 = 8;

pub(super) struct SessionInhibitors {
    changes: Receiver<bool>,
    woken: OwnedFd,
}

impl SessionInhibitors {
    pub(super) fn follow() -> Result<Self, Error> {
        let (woken, wake) = pipe_with(PipeFlags::CLOEXEC | PipeFlags::NONBLOCK)?;
        let (changes, received) = mpsc::channel();
        thread::Builder::new()
            .name("kestrel-session-inhibitors".into())
            .spawn(move || {
                if let Err(error) = zbus::block_on(listen(changes, wake)) {
                    eprintln!("kestrel: the session's idle inhibitors can't be followed: {error}");
                }
            })?;
        Ok(Self {
            changes: received,
            woken,
        })
    }

    pub(super) fn fd(&self) -> BorrowedFd<'_> {
        self.woken.as_fd()
    }

    pub(super) fn latest(&self) -> Option<bool> {
        let mut buffer = [0u8; 64];
        while rustix::io::read(&self.woken, &mut buffer).is_ok_and(|read| read > 0) {}
        self.changes.try_iter().last()
    }
}

async fn listen(changes: Sender<bool>, wake: OwnedFd) -> zbus::Result<()> {
    let connection = Connection::session().await?;
    let properties = MatchRule::builder()
        .msg_type(Type::Signal)
        .interface(PROPERTIES)
        .member("PropertiesChanged")
        .path(MANAGER_PATH)
        .arg(0, MANAGER)
        .build()?;
    let owners = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender(BUS)
        .interface(BUS)
        .member("NameOwnerChanged")
        .arg(0, MANAGER)
        .build()?;
    let properties = MessageStream::for_match_rule(properties, &connection, None).await?;
    let owners = MessageStream::for_match_rule(owners, &connection, None).await?;
    let mut heard = properties.or(owners);
    let mut inhibited = None;
    loop {
        let now = idle_inhibited(&connection).await;
        if inhibited != Some(now) {
            inhibited = Some(now);
            if changes.send(now).is_err() {
                return Ok(());
            }
            let _ = rustix::io::write(&wake, &[1]);
        }
        if heard.next().await.is_none() {
            return Ok(());
        }
    }
}

async fn idle_inhibited(connection: &Connection) -> bool {
    let reply = connection
        .call_method(
            Some(MANAGER),
            MANAGER_PATH,
            Some(PROPERTIES),
            "Get",
            &(MANAGER, INHIBITED_ACTIONS),
        )
        .await;
    reply
        .ok()
        .and_then(|reply| reply.body().deserialize::<OwnedVariant>().ok())
        .and_then(|value| u32::try_from(value).ok())
        .is_some_and(|flags| flags & INHIBIT_IDLE != 0)
}
