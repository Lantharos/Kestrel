mod cvt;
pub(crate) mod device;
mod edid;
mod formats;
mod gamma;
mod head;
mod overlay;
mod probe;
mod report;
mod scanout;

use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::time::Duration;

use drm::control::atomic::AtomicModeReq;
use drm::control::{AtomicCommitFlags, Device as _, Event as DrmEvent, connector};
use drm::{Device as _, DriverCapability};

use crate::Error;
use crate::backend::cursor::Picture;
use crate::backend::{DisplayMode, Event, Placed, Placement};
use crate::color::Correction;
use crate::rect::Rect;
use crate::render::NewTarget;
use crate::render::texture::DmabufParams;
use crate::surface::Shown;
use device::Card;
use head::{Head, Presented};
use probe::Probe;
use report::PlaneLog;

const DEFAULT_CURSOR_SIZE: u64 = 64;

pub(crate) struct Drm {
    card: Card,
    pub(crate) path: PathBuf,
    heads: Vec<Head>,
    disabled: Vec<connector::Handle>,
    pending: Vec<Event>,
    cursor_size: (u32, u32),
    pub(crate) log: PlaneLog,
}

impl Drm {
    pub(crate) fn new(fd: OwnedFd, path: &Path) -> Result<Self, Error> {
        let card = Card::new(fd)?;
        let capability = |cap| {
            card.get_driver_capability(cap)
                .unwrap_or(DEFAULT_CURSOR_SIZE) as u32
        };
        let cursor_size = (
            capability(DriverCapability::CursorWidth),
            capability(DriverCapability::CursorHeight),
        );
        Ok(Self {
            card,
            path: path.to_owned(),
            heads: Vec::new(),
            disabled: Vec::new(),
            pending: Vec::new(),
            cursor_size,
            log: PlaneLog::default(),
        })
    }

    pub(crate) fn fd(&self) -> BorrowedFd<'_> {
        self.card.as_fd()
    }

    pub(crate) fn device_number(&self) -> Result<u64, Error> {
        self.card.device_number()
    }

    pub(super) fn leave_greeter_frame(&mut self) {
        for head in &mut self.heads {
            if let Err(error) = head.leave_greeter_frame(&self.card) {
                eprintln!(
                    "kestrel: could not keep the login screen on {}: {error}",
                    head.info.name
                );
            }
        }
    }

    pub(crate) fn heads(&self) -> &[Head] {
        &self.heads
    }

    fn head_mut(&mut self, key: u32) -> Option<&mut Head> {
        self.heads.iter_mut().find(|head| head.key() == key)
    }

    pub(crate) fn probe(&mut self, events: &mut Vec<Event>) -> Result<(), Error> {
        let probe = Probe::new(&self.card)?;
        let connected = probe.connected()?;
        let mut kept = Vec::new();
        for head in std::mem::take(&mut self.heads) {
            let still = connected
                .iter()
                .find(|info| info.handle() == head.connector);
            let same = still
                .and_then(|info| probe.assign(info, &[]).ok().flatten())
                .is_some_and(|assignment| {
                    assignment.info.preferred == head.info.preferred
                        && assignment.info.model == head.info.model
                        && assignment.info.serial == head.info.serial
                });
            if same {
                kept.push(head);
            } else {
                events.push(Event::OutputRemoved(head.key()));
                self.log.note(&head.info.name, || "unplugged".to_owned());
                head.destroy(&self.card);
            }
        }
        self.heads = kept;
        let unplugged: Vec<connector::Handle> = self
            .disabled
            .iter()
            .copied()
            .filter(|&handle| !connected.iter().any(|info| info.handle() == handle))
            .collect();
        for handle in unplugged {
            self.disabled.retain(|&disabled| disabled != handle);
            events.push(Event::OutputRemoved(u32::from(handle)));
        }
        for info in &connected {
            if self.disabled.contains(&info.handle())
                || self
                    .heads
                    .iter()
                    .any(|head| head.connector == info.handle())
            {
                continue;
            }
            let Some(assignment) = probe.assign(info, &self.heads)? else {
                eprintln!("kestrel: no free CRTC for {:?}", info.interface());
                continue;
            };
            let head = Head::new(&self.card, assignment, self.cursor_size)?;
            eprintln!(
                "kestrel: {} {} {} at {}x{} {:.2} Hz, scale {}%",
                head.info.name,
                head.info.make,
                head.info.model,
                head.info.mode.0,
                head.info.mode.1,
                f64::from(head.info.refresh) / 1000.0,
                head.info.scale_120 * 100 / 120
            );
            events.push(Event::OutputAdded(head.info.clone()));
            self.heads.push(head);
        }
        self.disable_unused(&probe)
    }

    fn disable_unused(&self, probe: &Probe<'_>) -> Result<(), Error> {
        let mut request = AtomicModeReq::new();
        for &crtc in probe.resources.crtcs() {
            if self.heads.iter().any(|head| head.crtc == crtc) {
                continue;
            }
            let props = self.card.props(crtc)?;
            request.add_raw_property(crtc.into(), props.handle("ACTIVE")?, 0);
            request.add_raw_property(crtc.into(), props.handle("MODE_ID")?, 0);
        }
        for &connector in probe.resources.connectors() {
            if self.heads.iter().any(|head| head.connector == connector) {
                continue;
            }
            let props = self.card.props(connector)?;
            request.add_raw_property(connector.into(), props.handle("CRTC_ID")?, 0);
        }
        for plane in probe.plane_handles() {
            if self.heads.iter().any(|head| head.owns_plane(plane)) {
                continue;
            }
            let props = self.card.props(plane)?;
            request.add_raw_property(plane.into(), props.handle("FB_ID")?, 0);
            request.add_raw_property(plane.into(), props.handle("CRTC_ID")?, 0);
        }
        self.card
            .atomic_commit(AtomicCommitFlags::ALLOW_MODESET, request)
            .map_err(|error| format!("could not turn off unused displays: {error}"))?;
        Ok(())
    }

    pub(crate) fn set_enabled(
        &mut self,
        key: u32,
        enabled: bool,
        events: &mut Vec<Event>,
    ) -> Result<(), Error> {
        if enabled {
            if self.disabled.iter().any(|&handle| u32::from(handle) == key) {
                self.disabled.retain(|&handle| u32::from(handle) != key);
                self.probe(events)?;
            }
            return Ok(());
        }
        let Some(index) = self.heads.iter().position(|head| head.key() == key) else {
            return Ok(());
        };
        let head = self.heads.remove(index);
        self.log.note(&head.info.name, || "turned off".to_owned());
        self.disabled.push(head.connector);
        head.destroy(&self.card);
        events.push(Event::OutputDisabled(key));
        self.disable_unused(&Probe::new(&self.card)?)
    }

    pub(crate) fn take_pending(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.pending)
    }

    pub(crate) fn ready(&self, key: u32) -> bool {
        self.heads
            .iter()
            .any(|head| head.key() == key && !head.busy() && !head.asleep)
    }

    pub(crate) fn set_color(&mut self, key: u32, correction: &Correction) -> Result<bool, Error> {
        let card = &self.card;
        let Some(head) = self.heads.iter_mut().find(|head| head.key() == key) else {
            return Ok(false);
        };
        let applied = head.set_color(card, correction)?;
        let subject = format!("{} colour", head.info.name);
        self.log
            .note(&subject, || head.gamma.describe(correction, applied));
        Ok(applied)
    }

    pub(crate) fn set_asleep(&mut self, asleep: bool) -> Result<(), Error> {
        if !asleep {
            for head in self.heads.iter_mut().filter(|head| head.asleep) {
                head.wake();
            }
            return Ok(());
        }
        let mut request = AtomicModeReq::new();
        for head in self.heads.iter().filter(|head| !head.asleep) {
            request.add_raw_property(head.crtc.into(), head.crtc_props.handle("ACTIVE")?, 0);
        }
        self.card
            .atomic_commit(AtomicCommitFlags::ALLOW_MODESET, request)
            .map_err(|error| format!("could not turn the displays off: {error}"))?;
        for head in &mut self.heads {
            head.asleep = true;
            self.log.note(&head.info.name, || "asleep".to_owned());
        }
        Ok(())
    }

    pub(crate) fn add_target(&mut self, key: u32, target: NewTarget) -> Result<(), Error> {
        let card = &self.card;
        match self.heads.iter_mut().find(|head| head.key() == key) {
            Some(head) => head.add_target(card, target),
            None => Ok(()),
        }
    }

    pub(crate) fn remove_target(&mut self, id: u32) {
        for head in &mut self.heads {
            if head.remove_target(&self.card, id) {
                return;
            }
        }
    }

    pub(crate) fn present(
        &mut self,
        key: u32,
        target: u32,
        release: u64,
        fence: OwnedFd,
        damage: &[Rect],
    ) -> Result<(), Error> {
        let card = &self.card;
        let Some(head) = self.heads.iter_mut().find(|head| head.key() == key) else {
            return Ok(());
        };
        if let Presented::Refused = head.present(card, target, release, fence, damage)? {
            self.pending.push(Event::OutputChanged(head.info.clone()));
            self.pending.push(Event::Frame {
                output: key,
                time: now(),
                released: Some((target, release)),
                left_screen: Vec::new(),
                shown: None,
            });
        }
        Ok(())
    }

    pub(crate) fn scan_out(
        &mut self,
        key: u32,
        buffer: u64,
        params: &DmabufParams,
    ) -> Result<bool, Error> {
        let card = &self.card;
        match self.heads.iter_mut().find(|head| head.key() == key) {
            Some(head) => head.scan_out(card, buffer, params),
            None => Ok(false),
        }
    }

    pub(crate) fn place(&mut self, key: u32, placements: &[Placement]) -> Result<Placed, Error> {
        let card = &self.card;
        match self.heads.iter_mut().find(|head| head.key() == key) {
            Some(head) => head.place(card, placements),
            None => Ok(Placed::none(placements.len())),
        }
    }

    pub(crate) fn flip_planes(&mut self, key: u32) -> Result<bool, Error> {
        let card = &self.card;
        match self.heads.iter_mut().find(|head| head.key() == key) {
            Some(head) => head.flip_planes(card),
            None => Ok(false),
        }
    }

    pub(crate) fn forget_client(&mut self, buffer: u64) {
        for head in &mut self.heads {
            head.forget_client(&self.card, buffer);
        }
    }

    pub(crate) fn set_mode(
        &mut self,
        key: u32,
        mode: DisplayMode,
        events: &mut Vec<Event>,
    ) -> Result<(), Error> {
        let card = &self.card;
        if let Some(head) = self.heads.iter_mut().find(|head| head.key() == key)
            && head.set_mode(card, mode)?
        {
            events.push(Event::OutputChanged(head.info.clone()));
        }
        Ok(())
    }

    pub(crate) fn request_vblank(&mut self, key: u32) -> Result<(), Error> {
        let card = &self.card;
        match self.heads.iter_mut().find(|head| head.key() == key) {
            Some(head) => head.request_vblank(card),
            None => Ok(()),
        }
    }

    pub(crate) fn set_cursor(
        &mut self,
        key: u32,
        picture: Option<&Picture>,
        position: Option<(i32, i32)>,
    ) -> Result<(), Error> {
        let card = &self.card;
        match self.heads.iter_mut().find(|head| head.key() == key) {
            Some(head) => head.set_cursor(card, picture, position),
            None => Ok(()),
        }
    }

    pub(crate) fn dispatch(&mut self, events: &mut Vec<Event>) -> Result<(), Error> {
        for event in self.card.receive_events()? {
            match event {
                DrmEvent::PageFlip(flip) => {
                    let card = &self.card;
                    let Some(head) = self.heads.iter_mut().find(|head| head.crtc == flip.crtc)
                    else {
                        continue;
                    };
                    let flipped = head.flipped(card)?;
                    if !head.asleep {
                        self.log.note(&head.info.name, || head.describe());
                    }
                    events.push(Event::Frame {
                        output: head.key(),
                        time: flip.duration,
                        released: flipped.released,
                        left_screen: flipped.left_screen,
                        shown: flipped.content.then_some(Shown {
                            time: flip.duration,
                            sequence: flip.frame.into(),
                            hardware: true,
                            zero_copy: flipped.zero_copy,
                        }),
                    });
                }
                DrmEvent::Vblank(vblank) => {
                    let Some(head) = self.heads.iter_mut().find(|head| head.crtc == vblank.crtc)
                    else {
                        continue;
                    };
                    head.vblank_requested = false;
                    events.push(Event::Vblank {
                        output: head.key(),
                        time: vblank.time,
                    });
                }
                DrmEvent::Unknown(_) => {}
            }
        }
        Ok(())
    }

    pub(crate) fn is_master(&self) -> bool {
        !matches!(
            drm_ffi::auth::auth_magic_token(self.fd(), 0),
            Err(error) if error.raw_os_error() == Some(rustix::io::Errno::ACCESS.raw_os_error())
        )
    }

    pub(crate) fn pause(&mut self) {
        for head in &mut self.heads {
            head.paused();
        }
    }

    pub(crate) fn flush_updates(&mut self) -> Result<(), Error> {
        let card = &self.card;
        for head in &mut self.heads {
            head.flush_updates(card)?;
        }
        Ok(())
    }

    pub(crate) fn set_vrr(&mut self, key: u32, wanted: bool) {
        if let Some(head) = self.head_mut(key) {
            head.wants_vrr = wanted;
        }
    }
}

fn now() -> Duration {
    let time = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
    Duration::new(time.tv_sec as u64, time.tv_nsec as u32)
}

impl Drop for Drm {
    fn drop(&mut self) {
        for head in self.heads.drain(..) {
            head.destroy(&self.card);
        }
    }
}
