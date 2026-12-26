use futures_lite::StreamExt;
use luft_identity::caller::refuse_sandboxed;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, OnceLock};
use zbus::{
    Connection, MatchRule, MessageStream, fdo, interface,
    message::{Header, Type},
    object_server::SignalEmitter,
    runtime::traits::TaskHandle,
};

use crate::recovery::{SavedWindow, Writer};
use crate::state::State;

pub(super) const PATH: &str = "/com/lantharos/Kestrel/OpenWindows";
type Apps = BTreeMap<String, Vec<(u32, String, bool)>>;

#[derive(Default)]
struct Snapshot {
    apps: Apps,
    saved: Vec<SavedWindow>,
}

pub(super) struct Windows {
    writer: Writer,
    snapshot: Mutex<Snapshot>,
    bus: OnceLock<Connection>,
}

impl Windows {
    pub(super) fn new(writer: Writer) -> Self {
        Self {
            writer,
            snapshot: Mutex::default(),
            bus: OnceLock::new(),
        }
    }

    fn saved(&self) -> Vec<SavedWindow> {
        self.snapshot.lock().expect("window snapshot").saved.clone()
    }
}

pub(super) struct Service(pub(super) Arc<Windows>);

#[cfg_attr(test, luft_dbus_macros::introspect)]
#[interface(name = "com.lantharos.Kestrel.OpenWindows")]
impl Service {
    async fn list(
        &self,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<Apps> {
        refuse_sandboxed(connection, &header).await?;
        Ok(self
            .0
            .snapshot
            .lock()
            .expect("window snapshot")
            .apps
            .clone())
    }

    async fn save_session(
        &self,
        update: bool,
        #[zbus(connection)] connection: &Connection,
        #[zbus(header)] header: Header<'_>,
    ) -> fdo::Result<()> {
        refuse_sandboxed(connection, &header).await?;
        self.0
            .writer
            .end(self.0.saved(), update)
            .await
            .map_err(|error| fdo::Error::Failed(error.to_string()))
    }

    #[zbus(signal)]
    async fn changed(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
}

pub(super) async fn serve(bus: &Connection, windows: Arc<Windows>) -> zbus::Result<()> {
    bus.object_server()
        .at(PATH, Service(windows.clone()))
        .await?;
    let _ = windows.bus.set(bus.clone());
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender("org.gnome.SessionManager")
        .interface("org.gnome.SessionManager")
        .path("/org/gnome/SessionManager")
        .build()?;
    let mut signals = MessageStream::for_match_rule(rule, bus, None).await?;
    bus.spawn("session endings", async move {
        while let Some(Ok(message)) = signals.next().await {
            match message.header().member().map(|member| member.as_str()) {
                Some("SessionOver") => {
                    if let Err(error) = windows.writer.end(windows.saved(), false).await {
                        eprintln!("kestrel: the session couldn't be saved: {error}");
                    }
                }
                Some("SessionRunning") => windows.writer.resume(windows.saved()),
                _ => {}
            }
        }
    })
    .detach();
    Ok(())
}

impl State {
    pub(crate) fn publish_windows(&self) {
        let service = &self.health.shared.windows;
        let mut apps = Apps::new();
        for window in &self.windows.stack {
            if !window.mapped || window.listing.app_id.is_empty() {
                continue;
            }
            let app = window.listing.app_id.trim_end_matches(".desktop");
            let pid = window.pid.unwrap_or_default().max(0) as u32;
            apps.entry(format!("{app}.desktop")).or_default().push((
                pid,
                window.listing.title.clone(),
                !window.alive.frozen,
            ));
        }
        for windows in apps.values_mut() {
            windows.sort_unstable()
        }
        let saved = self.open_windows();
        let mut snapshot = service.snapshot.lock().expect("window snapshot");
        snapshot.saved = saved;
        if snapshot.apps == apps {
            return;
        }
        snapshot.apps = apps;
        drop(snapshot);
        if let Some(bus) = service.bus.get() {
            let connection = bus.clone();
            bus.spawn("open windows changed", async move {
                let emitter = SignalEmitter::new(&connection, PATH).expect("valid path");
                let _ = Service::changed(&emitter).await;
            })
            .detach();
        }
    }
}
