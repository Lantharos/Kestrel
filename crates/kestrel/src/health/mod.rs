mod idle;
pub(crate) use idle::Activity;
mod profile;
pub(crate) use profile::Path as FramePath;
mod service;
mod windows;

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use rustix::time::{ClockId, clock_gettime};

use crate::Error;

const NOT_WAITING: u64 = u64::MAX;

struct Shared {
    activity: Arc<Activity>,
    windows: Arc<windows::Windows>,
    oldest_dispatch_us: AtomicU64,
    recovering: AtomicBool,
}

impl Shared {
    fn presentation_wait_ms(&self) -> u64 {
        match self.oldest_dispatch_us.load(Ordering::Acquire) {
            NOT_WAITING => 0,
            dispatched => now_us().saturating_sub(dispatched) / 1000,
        }
    }

    fn recovering(&self) -> bool {
        self.recovering.load(Ordering::Acquire)
    }
}

pub(crate) struct Health {
    pub(crate) profile: Option<Box<profile::Profile>>,
    shared: Arc<Shared>,
    frame_started_us: u64,
    waiting_since_us: HashMap<u32, u64>,
}

impl Health {
    pub(crate) fn serve(
        activity: Arc<Activity>,
        strikes: crate::seat::Strikes,
        peer: std::os::unix::net::UnixDatagram,
        writer: crate::recovery::Writer,
    ) -> Result<Self, Error> {
        let shared = Arc::new(Shared {
            activity,
            windows: Arc::new(windows::Windows::new(writer)),
            oldest_dispatch_us: AtomicU64::new(NOT_WAITING),
            recovering: AtomicBool::new(false),
        });
        service::start(shared.clone(), strikes, peer)?;
        Ok(Self {
            profile: profile::Profile::open()?,
            shared,
            frame_started_us: now_us(),
            waiting_since_us: HashMap::new(),
        })
    }

    pub(crate) fn frame_started(&mut self) {
        self.frame_started_us = now_us();
    }

    pub(crate) fn flushed(&mut self) {
        if let Some(profile) = &mut self.profile {
            profile.flushed(self.frame_started_us);
        }
    }

    pub(crate) fn dispatched(&mut self, info: &crate::backend::OutputInfo, path: FramePath) {
        if let Some(profile) = &mut self.profile {
            profile.dispatched(info, path, self.frame_started_us);
        }
        let output = info.key;
        self.waiting_since_us
            .entry(output)
            .or_insert(self.frame_started_us);
        self.publish();
    }

    pub(crate) fn stop_waiting(&mut self, output: u32) {
        if self.waiting_since_us.remove(&output).is_some() {
            self.publish();
        }
    }

    pub(crate) fn set_recovering(&self, recovering: bool) {
        self.shared.recovering.store(recovering, Ordering::Release);
    }

    fn publish(&self) {
        let oldest = self
            .waiting_since_us
            .values()
            .min()
            .copied()
            .unwrap_or(NOT_WAITING);
        self.shared
            .oldest_dispatch_us
            .store(oldest, Ordering::Release);
    }
}

fn now_us() -> u64 {
    let now = clock_gettime(ClockId::Monotonic);
    now.tv_sec as u64 * 1_000_000 + now.tv_nsec as u64 / 1000
}
