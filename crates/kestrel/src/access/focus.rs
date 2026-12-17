use std::os::fd::OwnedFd;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use futures_channel::oneshot;
use futures_lite::{StreamExt, future, stream};
use rustix::event::{EventfdFlags, eventfd};
use zbus::connection::Builder;
use zbus::message::Type;
use zbus::{Connection, MatchRule, Message, MessageStream};

use crate::Error;
use crate::poller::{FOCUS, Poller};
use crate::state::State;

const OBJECT: &str = "org.a11y.atspi.Event.Object";
const REGISTRY: &str = "org.a11y.atspi.Registry";
const WINDOW_COORDINATES: u32 = 1;
const FOCUSED: u32 = 1 << 12;
const TIMEOUT: Duration = Duration::from_millis(250);

#[derive(PartialEq)]
struct Target {
    pid: u32,
    caret: bool,
    x: f64,
    y: f64,
}

#[derive(Default)]
pub(super) struct Focus {
    worker: Option<Worker>,
}

struct Worker {
    _lifetime: oneshot::Sender<()>,
    update: Arc<Update>,
}

struct Update {
    wake: OwnedFd,
    target: Mutex<Option<Target>>,
}

impl Focus {
    pub(super) fn follow(&mut self, enabled: bool, poller: &Poller) {
        if !enabled {
            self.worker = None;
        } else if self.worker.is_none() {
            match Worker::start(poller) {
                Ok(worker) => self.worker = Some(worker),
                Err(error) => eprintln!("kestrel: couldn't track focus: {error}"),
            }
        }
    }
}

impl Worker {
    fn start(poller: &Poller) -> Result<Self, Error> {
        let update = Arc::new(Update {
            wake: eventfd(0, EventfdFlags::CLOEXEC | EventfdFlags::NONBLOCK)?,
            target: Mutex::default(),
        });
        poller.watch(&update.wake, FOCUS)?;
        let (lifetime, stopped) = oneshot::channel();
        let sender = Arc::clone(&update);
        thread::Builder::new()
            .name("kestrel-focus".into())
            .spawn(move || {
                let run = async {
                    if let Err(error) = watch(&sender).await {
                        eprintln!("kestrel: accessibility events unavailable: {error}");
                    }
                };
                zbus::block_on(future::or(
                    async {
                        let _ = stopped.await;
                    },
                    run,
                ));
            })?;
        Ok(Self {
            _lifetime: lifetime,
            update,
        })
    }

    fn take(&self) -> Option<Target> {
        let _ = rustix::io::read(&self.update.wake, &mut [0; 8]);
        self.update.target.lock().expect("never poisoned").take()
    }
}

impl State {
    pub(crate) fn focus_moved(&mut self) {
        let Some(target) = self.access.focus.worker.as_ref().and_then(Worker::take) else {
            return;
        };
        if self.lock.locked
            || (target.caret
                && self
                    .active_text_input()
                    .is_some_and(|input| input.current.cursor.is_some()))
        {
            return;
        }
        let Some(surface) = &self.seat.keyboard_focus else {
            return;
        };
        let root = self.windows.root_of(surface);
        let Some(window) = self.windows.window(&root) else {
            return;
        };
        if window.pid.and_then(|pid| u32::try_from(pid).ok()) != Some(target.pid) {
            return;
        }
        let Some((x, y)) = self.global_origin(&root) else {
            return;
        };
        let point = (f64::from(x) + target.x, f64::from(y) + target.y);
        if self
            .windows
            .frame(window, &self.surfaces)
            .is_none_or(|frame| !frame.contains(point.0, point.1))
        {
            return;
        }
        if target.caret {
            self.caret_moved(point);
        } else {
            self.access.zoom.focus(point);
            self.show_zoom();
        }
    }
}

async fn watch(update: &Update) -> zbus::Result<()> {
    let address: String = Connection::session()
        .await?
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
    let bus = Builder::address(address.as_str())
        .method_timeout(TIMEOUT)
        .build()
        .await?;
    let connection = &bus;
    let signals = |member: &'static str| async move {
        MessageStream::for_match_rule(
            MatchRule::builder()
                .msg_type(Type::Signal)
                .interface(OBJECT)
                .member(member)
                .build()?,
            connection,
            None,
        )
        .await
    };
    let mut events = stream::or(
        signals("StateChanged").await?,
        signals("TextCaretMoved").await?,
    );
    for event in [
        "object:state-changed:focused",
        "object:state-changed:selected",
        "object:text-caret-moved",
    ] {
        bus.call_method(
            Some(REGISTRY),
            "/org/a11y/atspi/registry",
            Some(REGISTRY),
            "RegisterEvent",
            &(event, Vec::<&str>::new(), ""),
        )
        .await?;
    }
    while let Some(signal) = events.next().await {
        if let Some(target) = locate(&bus, &signal?).await {
            *update.target.lock().expect("never poisoned") = Some(target);
            let _ = rustix::io::write(&update.wake, &1u64.to_ne_bytes());
        }
    }
    Ok(())
}

async fn locate(bus: &Connection, signal: &Message) -> Option<Target> {
    let header = signal.header();
    let sender = header.sender()?.as_str();
    let path = header.path()?.as_str();
    let caret = header.member()?.as_str() == "TextCaretMoved";
    let body = signal.body();
    let (detail, value): (&str, i32) = body.deserialize_ignore_signature().ok()?;
    if !caret && !(matches!(detail, "focused" | "selected") && value == 1) {
        return None;
    }
    let state: Vec<u32> = bus
        .call_method(
            Some(sender),
            path,
            Some("org.a11y.atspi.Accessible"),
            "GetState",
            &(),
        )
        .await
        .ok()?
        .body()
        .deserialize()
        .ok()?;
    if state.first()? & FOCUSED == 0 {
        return None;
    }
    let bounds = if caret {
        bus.call_method(
            Some(sender),
            path,
            Some("org.a11y.atspi.Text"),
            "GetCharacterExtents",
            &(value, WINDOW_COORDINATES),
        )
        .await
    } else {
        bus.call_method(
            Some(sender),
            path,
            Some("org.a11y.atspi.Component"),
            "GetExtents",
            &WINDOW_COORDINATES,
        )
        .await
    }
    .ok()?;
    let (x, y, width, height): (i32, i32, i32, i32) = bounds.body().deserialize().ok()?;
    if height <= 0 || width < 0 {
        return None;
    }
    let pid = bus
        .call_method(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            Some("org.freedesktop.DBus"),
            "GetConnectionUnixProcessID",
            &sender,
        )
        .await
        .ok()?
        .body()
        .deserialize()
        .ok()?;
    Some(Target {
        pid,
        caret,
        x: f64::from(x) + f64::from(width) / 2.0,
        y: f64::from(y) + f64::from(height) / 2.0,
    })
}
