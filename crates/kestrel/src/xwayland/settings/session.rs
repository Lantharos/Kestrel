use std::os::fd::OwnedFd;
use std::sync::mpsc::{self, Receiver};
use std::thread;

use rustix::pipe::{PipeFlags, pipe_with};

use super::preferences;
use crate::Error;
use crate::follow::{Bus, Followed, Properties, Service};

#[derive(Default)]
pub(crate) struct Gtk {
    pub(super) timestamp: i32,
    pub(super) modules: String,
}

impl Gtk {
    pub(crate) fn follow() -> Result<Followed<Self>, Error> {
        let service = Service {
            bus: Bus::Session,
            name: "org.gtk.Settings",
            path: "/org/gtk/Settings",
            interface: "org.gtk.Settings",
        };
        Followed::start(service, Self::read)
    }

    fn read(properties: &Properties) -> Self {
        let micros = properties
            .get("FontconfigTimestamp")
            .and_then(|value| i64::try_from(value).ok())
            .unwrap_or_default();
        Self {
            timestamp: (micros / 1_000_000) as i32,
            modules: properties
                .get("Modules")
                .and_then(|value| <&str>::try_from(value).ok())
                .unwrap_or_default()
                .to_owned(),
        }
    }
}

#[derive(Default)]
pub(crate) struct Session {
    pub(super) bus_id: String,
    pub(super) accessibility: String,
    pub(super) resources: preferences::Resources,
}

pub(crate) struct Loading {
    pub(crate) ready: OwnedFd,
    result: Receiver<Session>,
}

impl Loading {
    pub(crate) fn start() -> Result<Self, Error> {
        let (ready, signal) = pipe_with(PipeFlags::CLOEXEC | PipeFlags::NONBLOCK)?;
        let (sender, result) = mpsc::channel();
        thread::Builder::new()
            .name("kestrel-x11-session".into())
            .spawn(move || {
                let mut session = Session {
                    resources: preferences::load(),
                    ..Session::default()
                };
                if let Err(error) = zbus::block_on(session.connect()) {
                    eprintln!("kestrel: X11 session settings: {error}");
                }
                let _ = sender.send(session);
                drop(signal);
            })?;
        Ok(Self { ready, result })
    }

    pub(crate) fn finish(self) -> Session {
        self.result.try_recv().unwrap_or_default()
    }
}

impl Session {
    async fn connect(&mut self) -> zbus::Result<()> {
        let bus = zbus::Connection::session().await?;
        self.bus_id = zbus::fdo::DBusProxy::new(&bus)
            .await?
            .get_id()
            .await?
            .to_string();
        self.accessibility = bus
            .call_method(
                Some("org.a11y.Bus"),
                "/org/a11y/bus",
                Some("org.a11y.Bus"),
                "GetAddress",
                &(),
            )
            .await?
            .body()
            .deserialize()?;
        Ok(())
    }
}
