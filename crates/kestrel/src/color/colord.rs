use std::collections::HashMap;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use futures_lite::StreamExt;
use rustix::event::{EventfdFlags, eventfd};
use zbus::message::Type;
use zbus::{Connection, MatchRule, MessageStream, OwnedObjectPath, OwnedVariant};

use crate::Error;
use crate::color::icc::{self, Calibration};

const SERVICE: &str = "org.freedesktop.ColorManager";
const MANAGER_PATH: &str = "/org/freedesktop/ColorManager";
const DEVICE: &str = "org.freedesktop.ColorManager.Device";
const PROFILE: &str = "org.freedesktop.ColorManager.Profile";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ColordDevice {
    pub(crate) id: String,
    pub(crate) vendor: String,
    pub(crate) model: String,
    pub(crate) serial: String,
    pub(crate) connector: String,
    pub(crate) embedded: bool,
}

enum Message {
    Add(u32, ColordDevice),
    Remove(u32),
    Changed(OwnedObjectPath),
}

pub(crate) struct Colord {
    messages: Sender<Message>,
    updates: Receiver<(u32, Option<Arc<Calibration>>)>,
    signal: Arc<OwnedFd>,
}

impl Colord {
    pub(crate) fn start() -> Result<Self, Error> {
        let (messages, received) = mpsc::channel();
        let (update, updates) = mpsc::channel();
        let signal = Arc::new(eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?);
        let wake = signal.clone();
        let changes = messages.clone();
        thread::Builder::new()
            .name("kestrel-colord".into())
            .spawn(move || {
                let worked = zbus::block_on(async {
                    let system = Connection::system().await?;
                    thread::Builder::new()
                        .name("kestrel-colord-changes".into())
                        .spawn({
                            let system = system.clone();
                            move || follow_changes(&system, &changes)
                        })?;
                    Worker {
                        system,
                        devices: HashMap::new(),
                        update,
                        wake,
                    }
                    .run(received)
                    .await;
                    Ok::<_, Error>(())
                });
                if let Err(error) = worked {
                    eprintln!("kestrel: colour profiles can't be followed: {error}");
                }
            })?;
        Ok(Self {
            messages,
            updates,
            signal,
        })
    }

    pub(crate) fn fd(&self) -> BorrowedFd<'_> {
        self.signal.as_fd()
    }

    pub(crate) fn add(&self, key: u32, device: ColordDevice) {
        let _ = self.messages.send(Message::Add(key, device));
    }

    pub(crate) fn remove(&self, key: u32) {
        let _ = self.messages.send(Message::Remove(key));
    }

    pub(crate) fn updates(&self) -> Vec<(u32, Option<Arc<Calibration>>)> {
        let _ = rustix::io::read(&self.signal, &mut [0; 8]);
        self.updates.try_iter().collect()
    }
}

fn follow_changes(system: &Connection, changes: &Sender<Message>) {
    let followed = zbus::block_on(async {
        let rule = MatchRule::builder()
            .msg_type(Type::Signal)
            .sender(SERVICE)
            .interface(SERVICE)
            .member("DeviceChanged")
            .build()?;
        let mut signals = MessageStream::for_match_rule(rule, system, None).await?;
        while let Some(signal) = signals.next().await {
            if let Ok(path) = signal?.body().deserialize::<OwnedObjectPath>()
                && changes.send(Message::Changed(path)).is_err()
            {
                break;
            }
        }
        Ok::<_, zbus::Error>(())
    });
    if let Err(error) = followed {
        eprintln!("kestrel: colour profile changes can't be followed: {error}");
    }
}

struct Device {
    path: OwnedObjectPath,
    profile: Option<String>,
}

struct Worker {
    system: Connection,
    devices: HashMap<u32, Device>,
    update: Sender<(u32, Option<Arc<Calibration>>)>,
    wake: Arc<OwnedFd>,
}

impl Worker {
    async fn run(mut self, received: Receiver<Message>) {
        while let Ok(message) = received.recv() {
            let handled = match message {
                Message::Add(key, device) => self.add(key, &device).await,
                Message::Remove(key) => self.remove(key).await,
                Message::Changed(path) => self.changed(&path).await,
            };
            if let Err(error) = handled {
                eprintln!("kestrel: colord didn't answer: {error}");
            }
        }
    }

    async fn add(&mut self, key: u32, device: &ColordDevice) -> zbus::Result<()> {
        let mut properties = HashMap::from([
            ("Kind", "display"),
            ("Mode", "physical"),
            ("Colorspace", "rgb"),
            ("Vendor", device.vendor.as_str()),
            ("Model", device.model.as_str()),
            ("Serial", device.serial.as_str()),
            ("XRANDR_name", device.connector.as_str()),
        ]);
        if device.embedded {
            properties.insert("Embedded", "");
        }
        let created = self
            .manager("CreateDevice", &(device.id.as_str(), "temp", properties))
            .await;
        let path = match created {
            Ok(path) => path,
            Err(_) => {
                self.manager("FindDeviceById", &(device.id.as_str()))
                    .await?
            }
        };
        self.devices.insert(
            key,
            Device {
                path,
                profile: None,
            },
        );
        self.refresh(key).await
    }

    async fn remove(&mut self, key: u32) -> zbus::Result<()> {
        let Some(device) = self.devices.remove(&key) else {
            return Ok(());
        };
        self.system
            .call_method(
                Some(SERVICE),
                MANAGER_PATH,
                Some(SERVICE),
                "DeleteDevice",
                &(device.path),
            )
            .await?;
        Ok(())
    }

    async fn changed(&mut self, path: &OwnedObjectPath) -> zbus::Result<()> {
        let key = self
            .devices
            .iter()
            .find(|(_, device)| device.path == *path)
            .map(|(&key, _)| key);
        match key {
            Some(key) => self.refresh(key).await,
            None => Ok(()),
        }
    }

    async fn refresh(&mut self, key: u32) -> zbus::Result<()> {
        let path = self.devices[&key].path.clone();
        let profiles: Vec<OwnedObjectPath> =
            self.property(&path, DEVICE, "Profiles").await?.try_into()?;
        let profile = match profiles.first() {
            Some(profile) => Some(String::try_from(
                self.property(profile, PROFILE, "Filename").await?,
            )?),
            None => None,
        };
        let device = self.devices.get_mut(&key).expect("looked up above");
        if device.profile == profile {
            return Ok(());
        }
        device.profile = profile;
        let calibration = device
            .profile
            .as_ref()
            .and_then(|file| std::fs::read(file).ok())
            .and_then(|bytes| icc::calibration(&bytes))
            .map(Arc::new);
        let _ = self.update.send((key, calibration));
        let _ = rustix::io::write(&self.wake, &1u64.to_ne_bytes());
        Ok(())
    }

    async fn manager(
        &self,
        method: &str,
        arguments: &(impl zbus::export::serde::Serialize + zbus::zvariant::DynamicType),
    ) -> zbus::Result<OwnedObjectPath> {
        self.system
            .call_method(
                Some(SERVICE),
                MANAGER_PATH,
                Some(SERVICE),
                method,
                arguments,
            )
            .await?
            .body()
            .deserialize()
    }

    async fn property(
        &self,
        path: &OwnedObjectPath,
        interface: &str,
        name: &str,
    ) -> zbus::Result<OwnedVariant> {
        self.system
            .call_method(
                Some(SERVICE),
                path,
                Some(PROPERTIES),
                "Get",
                &(interface, name),
            )
            .await?
            .body()
            .deserialize()
    }
}
