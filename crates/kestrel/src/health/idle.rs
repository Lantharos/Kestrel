use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Instant;

use zbus::object_server::SignalEmitter;
use zbus::runtime::traits::TaskHandle;
use zbus::{Connection, interface};

const PATH: &str = "/com/lantharos/Kestrel/Idle";

pub(crate) struct Activity {
    start: Instant,
    last_ns: AtomicU64,
    idle: AtomicBool,
    bus: OnceLock<Connection>,
}

impl Activity {
    pub(crate) fn new(start: Instant) -> Self {
        Self {
            start,
            last_ns: AtomicU64::new(0),
            idle: AtomicBool::new(false),
            bus: OnceLock::new(),
        }
    }

    pub(crate) fn input(&self, now: Instant) {
        self.last_ns.store(
            now.duration_since(self.start).as_nanos() as u64,
            Ordering::Relaxed,
        );
    }

    pub(crate) fn set_idle(&self, idle: bool) {
        if self.idle.swap(idle, Ordering::AcqRel) == idle {
            return;
        }
        if let Some(bus) = self.bus.get() {
            let connection = bus.clone();
            bus.spawn("idle state changed", async move {
                let emitter = SignalEmitter::new(&connection, PATH).expect("valid path");
                let _ = Service::changed(&emitter).await;
            })
            .detach();
        }
    }

    pub(crate) fn idle(&self) -> bool {
        self.idle.load(Ordering::Acquire)
    }
}

struct Service(Arc<Activity>);

#[cfg_attr(test, luft_dbus_macros::introspect)]
#[interface(name = "com.lantharos.Kestrel.Idle")]
impl Service {
    fn is_idle(&self) -> bool {
        self.0.idle()
    }

    fn seconds(&self) -> u32 {
        let last = self.0.last_ns.load(Ordering::Relaxed);
        let elapsed = self.0.start.elapsed().as_nanos() as u64 - last;
        u32::try_from(elapsed / 1_000_000_000).unwrap_or(u32::MAX)
    }

    #[zbus(signal)]
    async fn changed(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
}

pub(super) async fn serve(bus: &Connection, activity: Arc<Activity>) -> zbus::Result<()> {
    bus.object_server()
        .at(PATH, Service(activity.clone()))
        .await?;
    let _ = activity.bus.set(bus.clone());
    Ok(())
}
