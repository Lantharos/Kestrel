use std::collections::HashMap;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use futures_lite::StreamExt;
use rustix::event::{EventfdFlags, eventfd};
use wayland_server::protocol::wl_output::Transform;
use zbus::{Connection, MatchRule, MessageStream, OwnedVariant};

use crate::Error;

const SERVICE: &str = "net.hadess.SensorProxy";
const PATH: &str = "/net/hadess/SensorProxy";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const BUS: &str = "org.freedesktop.DBus";
const HAS_ACCELEROMETER: &str = "HasAccelerometer";
const ORIENTATION: &str = "AccelerometerOrientation";

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Sensed {
    pub(super) accelerometer: bool,
    pub(super) facing: Option<Transform>,
}

enum Message {
    Want(bool),
    Owner(bool),
    Changed(HashMap<String, OwnedVariant>),
}

pub(super) struct Accelerometer {
    messages: Sender<Message>,
    sensed: Receiver<Sensed>,
    wake: Arc<OwnedFd>,
}

impl Accelerometer {
    pub(super) fn start() -> Result<Self, Error> {
        let (messages, received) = mpsc::channel();
        let (update, sensed) = mpsc::channel();
        let wake = Arc::new(eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?);
        let signal = wake.clone();
        let listened = messages.clone();
        thread::Builder::new()
            .name("kestrel-sensors".into())
            .spawn(move || {
                let worker = zbus::block_on(Worker::connect(update, signal, listened));
                match worker {
                    Ok(worker) => worker.run(received),
                    Err(error) => eprintln!("kestrel: the accelerometer is unavailable: {error}"),
                }
            })?;
        Ok(Self {
            messages,
            sensed,
            wake,
        })
    }

    pub(super) fn fd(&self) -> BorrowedFd<'_> {
        self.wake.as_fd()
    }

    pub(super) fn want(&self, wanted: bool) {
        let _ = self.messages.send(Message::Want(wanted));
    }

    pub(super) fn latest(&self) -> Option<Sensed> {
        let _ = rustix::io::read(&self.wake, &mut [0; 8]);
        self.sensed.try_iter().last()
    }
}

struct Worker {
    system: Connection,
    update: Sender<Sensed>,
    wake: Arc<OwnedFd>,
    present: bool,
    wanted: bool,
    claimed: bool,
    sensed: Sensed,
}

impl Worker {
    async fn connect(
        update: Sender<Sensed>,
        wake: Arc<OwnedFd>,
        messages: Sender<Message>,
    ) -> zbus::Result<Self> {
        let system = Connection::system().await?;
        listen(&system, messages.clone()).await?;
        let present: bool = system
            .call_method(
                Some(BUS),
                "/org/freedesktop/DBus",
                Some(BUS),
                "NameHasOwner",
                &SERVICE,
            )
            .await?
            .body()
            .deserialize()?;
        let _ = messages.send(Message::Owner(present));
        Ok(Self {
            system,
            update,
            wake,
            present: false,
            wanted: false,
            claimed: false,
            sensed: Sensed::default(),
        })
    }

    fn run(mut self, received: Receiver<Message>) {
        for message in received {
            if let Err(error) = zbus::block_on(self.handle(message)) {
                eprintln!("kestrel: the accelerometer: {error}");
            }
        }
    }

    async fn handle(&mut self, message: Message) -> zbus::Result<()> {
        let before = self.sensed;
        match message {
            Message::Want(wanted) => self.wanted = wanted,
            Message::Owner(present) => {
                self.present = present;
                self.claimed = false;
                self.sensed.accelerometer = present && self.property(HAS_ACCELEROMETER).await?;
            }
            Message::Changed(changed) => {
                if let Some(value) = changed.get(HAS_ACCELEROMETER) {
                    self.sensed.accelerometer = bool::try_from(value)?;
                }
                if let Some(value) = changed.get(ORIENTATION).filter(|_| self.claimed) {
                    self.sensed.facing = facing(<&str>::try_from(value)?).or(self.sensed.facing);
                }
            }
        }
        self.claim().await?;
        if self.sensed != before {
            self.send();
        }
        Ok(())
    }

    async fn claim(&mut self) -> zbus::Result<()> {
        let wanted = self.present && self.wanted;
        if wanted == self.claimed {
            return Ok(());
        }
        self.claimed = wanted;
        if !wanted {
            return self.call("ReleaseAccelerometer").await;
        }
        self.call("ClaimAccelerometer").await?;
        let facing: String = self.property(ORIENTATION).await?;
        if let Some(facing) = self::facing(&facing) {
            self.sensed.facing = Some(facing);
            self.send();
        }
        Ok(())
    }

    async fn call(&self, method: &str) -> zbus::Result<()> {
        self.system
            .call_method(Some(SERVICE), PATH, Some(SERVICE), method, &())
            .await?;
        Ok(())
    }

    async fn property<T>(&self, name: &str) -> zbus::Result<T>
    where
        T: TryFrom<OwnedVariant>,
        T::Error: Into<zbus::Error>,
    {
        let value: OwnedVariant = self
            .system
            .call_method(
                Some(SERVICE),
                PATH,
                Some(PROPERTIES),
                "Get",
                &(SERVICE, name),
            )
            .await?
            .body()
            .deserialize()?;
        T::try_from(value).map_err(Into::into)
    }

    fn send(&self) {
        if self.update.send(self.sensed).is_ok() {
            let _ = rustix::io::write(&self.wake, &1u64.to_ne_bytes());
        }
    }
}

fn facing(orientation: &str) -> Option<Transform> {
    match orientation {
        "normal" => Some(Transform::Normal),
        "bottom-up" => Some(Transform::_180),
        "left-up" => Some(Transform::_90),
        "right-up" => Some(Transform::_270),
        _ => None,
    }
}

async fn listen(system: &Connection, messages: Sender<Message>) -> zbus::Result<()> {
    let owner = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(BUS)
        .interface(BUS)
        .member("NameOwnerChanged")
        .arg(0, SERVICE)
        .build()?;
    let properties = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .sender(SERVICE)
        .path(PATH)
        .interface(PROPERTIES)
        .member("PropertiesChanged")
        .build()?;
    let owner = MessageStream::for_match_rule(owner, system, None).await?;
    let properties = MessageStream::for_match_rule(properties, system, None).await?;
    let mut stream = owner.or(properties);
    thread::Builder::new()
        .name("kestrel-sensors-signals".into())
        .spawn(move || {
            zbus::block_on(async {
                while let Some(Ok(signal)) = stream.next().await {
                    let message = match signal.header().member().map(|member| member.as_str()) {
                        Some("NameOwnerChanged") => signal
                            .body()
                            .deserialize::<(String, String, String)>()
                            .ok()
                            .map(|(_, _, owner)| Message::Owner(!owner.is_empty())),
                        _ => signal
                            .body()
                            .deserialize::<(String, HashMap<String, OwnedVariant>, Vec<String>)>()
                            .ok()
                            .map(|(_, changed, _)| Message::Changed(changed)),
                    };
                    if let Some(message) = message
                        && messages.send(message).is_err()
                    {
                        return;
                    }
                }
            })
        })?;
    Ok(())
}
