use std::os::fd::OwnedFd;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender};
use std::thread;

use futures_lite::StreamExt;
use zbus::connection::Builder;
use zbus::{Connection, MatchRule, MessageStream, OwnedVariant, Variant};

use super::{Engine, Message, Wanted, read_address};

const SERVICE: &str = "org.freedesktop.IBus";
const PATH: &str = "/org/freedesktop/IBus";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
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
    describe: Sender<Vec<Engine>>,
    wake: OwnedFd,
    address: Option<String>,
    connection: Option<Connection>,
    layouts: Vec<String>,
    wanted: Option<Wanted>,
    applied: Option<String>,
    preload: Vec<String>,
}

impl Worker {
    pub(super) fn new(
        address_file: PathBuf,
        messages: Sender<Message>,
        describe: Sender<Vec<Engine>>,
        wake: OwnedFd,
    ) -> Self {
        Self {
            address_file,
            messages,
            describe,
            wake,
            address: None,
            connection: None,
            layouts: Vec::new(),
            wanted: None,
            applied: None,
            preload: Vec::new(),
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
                self.load().await
            }
            Message::Address => self.connect().await,
            Message::Registry => self.load().await,
            Message::GlobalEngine(engine) if self.applied.as_ref() != Some(&engine) => {
                self.applied = None;
                self.apply().await
            }
            Message::GlobalEngine(_) => Ok(()),
        }
    }

    async fn connect(&mut self) -> zbus::Result<()> {
        let address = read_address(&self.address_file);
        if address == self.address && self.connection.is_some() {
            return Ok(());
        }
        self.address = address.clone();
        self.connection = None;
        self.applied = None;
        let Some(address) = address else {
            return Ok(());
        };
        let connection = Builder::address(address.as_str()).build().await?;
        listen(&connection, self.messages.clone()).await?;
        self.connection = Some(connection);
        self.load().await?;
        self.apply().await
    }

    async fn load(&mut self) -> zbus::Result<()> {
        let Some(connection) = &self.connection else {
            return Ok(());
        };
        let all: OwnedVariant = connection
            .call_method(
                Some(SERVICE),
                PATH,
                Some(PROPERTIES),
                "Get",
                &(SERVICE, "Engines"),
            )
            .await?
            .body()
            .deserialize()?;
        let all: Vec<OwnedVariant> = all.try_into()?;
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
        connection
            .call_method(
                Some(SERVICE),
                PATH,
                Some(PROPERTIES),
                "Set",
                &(SERVICE, "PreloadEngines", Variant::from(&self.preload)),
            )
            .await?;
        if self.describe.send(engines).is_ok() {
            let _ = rustix::io::write(&self.wake, &[1]);
        }
        Ok(())
    }

    async fn apply(&mut self) -> zbus::Result<()> {
        let (Some(connection), Some(wanted)) = (&self.connection, &self.wanted) else {
            return Ok(());
        };
        let engine = match wanted {
            Wanted::Engine(engine) => engine.clone(),
            Wanted::Layout(layout) => self.layout_engine(layout),
        };
        if self.applied.as_ref() == Some(&engine) {
            return Ok(());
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
        self.applied = Some(engine);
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

async fn listen(connection: &Connection, messages: Sender<Message>) -> zbus::Result<()> {
    let rule = MatchRule::builder()
        .msg_type(zbus::message::Type::Signal)
        .interface(SERVICE)
        .path(PATH)
        .build()?;
    let mut stream = MessageStream::for_match_rule(rule, connection, None).await?;
    thread::Builder::new()
        .name("kestrel-ibus-signals".into())
        .spawn(move || {
            zbus::block_on(async {
                while let Some(Ok(signal)) = stream.next().await {
                    let header = signal.header();
                    let message = match header.member().map(|member| member.as_str()) {
                        Some("RegistryChanged") => Message::Registry,
                        Some("GlobalEngineChanged") => match signal.body().deserialize() {
                            Ok(engine) => Message::GlobalEngine(engine),
                            Err(_) => continue,
                        },
                        _ => continue,
                    };
                    if messages.send(message).is_err() {
                        return;
                    }
                }
            })
        })?;
    Ok(())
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
