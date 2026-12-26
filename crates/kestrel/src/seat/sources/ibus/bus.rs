use std::collections::HashMap;
use std::io::ErrorKind;
use std::os::fd::OwnedFd;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender};
use std::thread;

use futures_lite::StreamExt;
use zbus::connection::Builder;
use zbus::message::Message as Signal;
use zbus::{Connection, MatchRule, MessageStream, OwnedVariant, Variant};

use super::properties::{self, Property};
use super::{Engine, Message, Offered, Update, Wanted, read_address};

const SERVICE: &str = "org.freedesktop.IBus";
const PATH: &str = "/org/freedesktop/IBus";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
const ENGINE: &str = "org.freedesktop.IBus.Engine";
const CHECKED: u32 = 1;
const UNCHECKED: u32 = 0;
const FALLBACK_ENGINE: &str = "xkb:us::eng";
const DEFAULT_LAYOUT: &str = "default";
const XKB_PREFIX: &str = "xkb:";

const NAME: usize = 2;
const LONG_NAME: usize = 3;
const LANGUAGE: usize = 5;
const LAYOUT: usize = 9;
const SYMBOL: usize = 12;
const LAYOUT_VARIANT: usize = 14;

pub(super) struct Worker {
    address_file: PathBuf,
    messages: Sender<Message>,
    update: Sender<Update>,
    wake: OwnedFd,
    address: Option<String>,
    connection: Option<Connection>,
    layouts: Vec<String>,
    wanted: Option<Wanted>,
    current_engine: Option<String>,
    preload: Vec<String>,
    described: usize,
    offered: Option<Offered>,
    properties: Vec<Property>,
}

impl Worker {
    pub(super) fn new(
        address_file: PathBuf,
        messages: Sender<Message>,
        update: Sender<Update>,
        wake: OwnedFd,
    ) -> Self {
        Self {
            address_file,
            messages,
            update,
            wake,
            address: None,
            connection: None,
            layouts: Vec::new(),
            wanted: None,
            current_engine: None,
            preload: Vec::new(),
            described: 0,
            offered: None,
            properties: Vec::new(),
        }
    }

    pub(super) fn run(mut self, received: Receiver<Message>) {
        for message in received {
            let handled = zbus::block_on(self.handle(message));
            if let Err(error) = handled {
                eprintln!("kestrel: IBus: {error}");
            }
        }
    }

    async fn handle(&mut self, message: Message) -> zbus::Result<()> {
        match message {
            Message::Use(wanted) => {
                self.wanted = Some(wanted);
                self.apply().await
            }
            Message::Preload(engines) => {
                self.preload = engines;
                self.load().await?;
                self.reread_registry().await
            }
            Message::Address => self.connect().await,
            Message::Ended(address) => {
                if self.address.as_ref() == Some(&address) {
                    self.disconnect();
                }
                Ok(())
            }
            Message::Registry => self.load().await,
            Message::GlobalEngine(engine) => {
                self.current_engine = Some(engine);
                self.apply().await
            }
            Message::Registered(offered, properties) => {
                self.offered = Some(offered);
                self.offer(properties);
                Ok(())
            }
            Message::Updated(offered, property) => {
                if self.offered.as_ref() == Some(&offered)
                    && properties::replace(&mut self.properties, &property)
                {
                    self.offer(self.properties.clone());
                }
                Ok(())
            }
            Message::Activate(key, checked) => self.activate(key, checked).await,
        }
    }

    fn offer(&mut self, properties: Vec<Property>) {
        self.properties = properties.clone();
        self.send(Update::Properties(properties));
    }

    fn send(&self, update: Update) {
        if self.update.send(update).is_ok() {
            let _ = rustix::io::write(&self.wake, &[1]);
        }
    }

    async fn activate(&self, key: String, checked: bool) -> zbus::Result<()> {
        let (Some(connection), Some(offered)) = (&self.connection, &self.offered) else {
            return Ok(());
        };
        let state = if checked { CHECKED } else { UNCHECKED };
        connection
            .call_method(
                Some(offered.engine.as_ref()),
                offered.path.as_ref(),
                Some(ENGINE),
                "PropertyActivate",
                &(key, state),
            )
            .await?;
        Ok(())
    }

    fn disconnect(&mut self) {
        self.address = None;
        self.current_engine = None;
        self.offered = None;
        if !self.properties.is_empty() {
            self.offer(Vec::new());
        }
        if self.connection.take().is_some() {
            self.send(Update::Connected(false));
        }
    }

    async fn connect(&mut self) -> zbus::Result<()> {
        let address = read_address(&self.address_file);
        if address == self.address && self.connection.is_some() {
            return Ok(());
        }
        self.disconnect();
        let Some(address) = address else {
            return Ok(());
        };
        let connection = match Builder::address(address.as_str()).build().await {
            Ok(connection) => connection,
            Err(zbus::Error::Connection(error, _))
                if matches!(
                    error.kind(),
                    ErrorKind::ConnectionRefused | ErrorKind::NotFound
                ) =>
            {
                return Ok(());
            }
            Err(error) => return Err(error),
        };
        listen(&connection, self.messages.clone(), address.clone()).await?;
        self.address = Some(address);
        self.connection = Some(connection);
        self.send(Update::Connected(true));
        self.load().await?;
        self.apply().await
    }

    async fn load(&mut self) -> zbus::Result<()> {
        let Some(connection) = &self.connection else {
            return Ok(());
        };
        let mut properties: HashMap<String, OwnedVariant> = connection
            .call_method(Some(SERVICE), PATH, Some(PROPERTIES), "GetAll", &SERVICE)
            .await?
            .body()
            .deserialize()?;
        self.current_engine = properties
            .get("GlobalEngine")
            .and_then(fields)
            .and_then(|values| values.get(NAME))
            .and_then(text);
        let all: Vec<OwnedVariant> = properties
            .remove("Engines")
            .ok_or(zbus::Error::InvalidReply)?
            .try_into()?;
        self.layouts = all
            .iter()
            .filter_map(|value| fields(value)?.get(NAME).and_then(text))
            .filter(|name| name.starts_with(XKB_PREFIX))
            .collect();
        if self.preload.is_empty() {
            return Ok(());
        }
        let described: Vec<OwnedVariant> = connection
            .call_method(
                Some(SERVICE),
                PATH,
                Some(SERVICE),
                "GetEnginesByNames",
                &self.preload,
            )
            .await?
            .body()
            .deserialize()?;
        let engines: Vec<Engine> = described.iter().filter_map(engine).collect();
        self.described = engines.len();
        connection
            .call_method(
                Some(SERVICE),
                PATH,
                Some(PROPERTIES),
                "Set",
                &(SERVICE, "PreloadEngines", Variant::from(&self.preload)),
            )
            .await?;
        self.send(Update::Engines(engines));
        Ok(())
    }

    async fn reread_registry(&self) -> zbus::Result<()> {
        if let Some(connection) = &self.connection
            && self.described < self.preload.len()
        {
            connection
                .call_method(Some(SERVICE), PATH, Some(SERVICE), "Exit", &false)
                .await?;
        }
        Ok(())
    }

    async fn apply(&mut self) -> zbus::Result<()> {
        let (Some(connection), Some(wanted), Some(current)) =
            (&self.connection, &self.wanted, &self.current_engine)
        else {
            return Ok(());
        };
        let engine = match wanted {
            Wanted::Engine(engine) => engine.clone(),
            Wanted::Layout(layout) => self.layout_engine(layout),
        };
        if current == &engine {
            return Ok(());
        }
        let connection = connection.clone();
        self.offered = None;
        if !self.properties.is_empty() {
            self.offer(Vec::new());
        }
        connection
            .call_method(
                Some(SERVICE),
                PATH,
                Some(SERVICE),
                "SetGlobalEngine",
                &engine,
            )
            .await?;
        self.current_engine = Some(engine);
        Ok(())
    }

    fn layout_engine(&self, layout: &str) -> String {
        let (name, variant) = layout.split_once('+').unwrap_or((layout, ""));
        let prefix = format!("{XKB_PREFIX}{name}:{variant}:");
        self.layouts
            .iter()
            .find(|engine| engine.starts_with(&prefix))
            .cloned()
            .unwrap_or_else(|| FALLBACK_ENGINE.into())
    }
}

async fn listen(
    connection: &Connection,
    messages: Sender<Message>,
    address: String,
) -> zbus::Result<()> {
    let daemon = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface(SERVICE)
        .path(PATH)
        .build()?;
    let engines = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface(ENGINE)
        .build()?;
    let daemon = MessageStream::for_match_rule(daemon, connection, None).await?;
    let engines = MessageStream::for_match_rule(engines, connection, None).await?;
    let mut stream = daemon.or(engines);
    thread::Builder::new()
        .name("kestrel-ibus-signals".into())
        .spawn(move || {
            zbus::block_on(async {
                while let Some(Ok(signal)) = stream.next().await {
                    let Some(message) = message(&signal) else {
                        continue;
                    };
                    if messages.send(message).is_err() {
                        return;
                    }
                }
                let _ = messages.send(Message::Ended(address));
            })
        })?;
    Ok(())
}

fn message(signal: &Signal) -> Option<Message> {
    let header = signal.header();
    let offered = || {
        Some(Offered {
            engine: header.sender()?.to_owned().into(),
            path: header.path()?.to_owned().into(),
        })
    };
    let body = || -> Option<Variant<'static>> {
        Some(signal.body().deserialize::<OwnedVariant>().ok()?.into())
    };
    match header.member()?.as_str() {
        "RegistryChanged" => Some(Message::Registry),
        "GlobalEngineChanged" => signal.body().deserialize().ok().map(Message::GlobalEngine),
        "RegisterProperties" => {
            let offered = offered()?;
            let properties = properties::list(&body()?);
            (!properties.is_empty()).then_some(Message::Registered(offered, properties))
        }
        "UpdateProperty" => Some(Message::Updated(
            offered()?,
            properties::property(&body()?)?,
        )),
        _ => None,
    }
}

fn fields(value: &OwnedVariant) -> Option<&[Variant<'static>]> {
    match &**value {
        Variant::Variant(inner) => match &**inner {
            Variant::Structure(structure) => Some(structure.fields()),
            _ => None,
        },
        Variant::Structure(structure) => Some(structure.fields()),
        _ => None,
    }
}

fn text(value: &Variant) -> Option<String> {
    match value {
        Variant::Str(text) => Some(text.to_string()),
        _ => None,
    }
}

fn engine(value: &OwnedVariant) -> Option<Engine> {
    let fields = fields(value)?;
    let field = |index: usize| fields.get(index).and_then(text).unwrap_or_default();
    let layout = field(LAYOUT);
    let variant = field(LAYOUT_VARIANT);
    Some(Engine {
        id: field(NAME),
        name: field(LONG_NAME),
        symbol: field(SYMBOL),
        language: field(LANGUAGE),
        layout: match (layout.as_str(), variant.as_str()) {
            ("" | DEFAULT_LAYOUT, _) => None,
            (layout, "") => Some(layout.into()),
            (layout, variant) => Some(format!("{layout}+{variant}")),
        },
    })
}
