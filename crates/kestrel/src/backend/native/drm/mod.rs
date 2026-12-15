pub(crate) mod device;
mod edid;
mod formats;
mod head;
mod probe;

use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::{Path, PathBuf};

use drm::control::atomic::AtomicModeReq;
use drm::control::{AtomicCommitFlags, Device as _, Event as DrmEvent};
use drm::{Device as _, DriverCapability};

use crate::Error;
use crate::backend::native::cursor::Picture;
use crate::backend::{DisplayMode, Event};
use crate::rect::Rect;
use crate::render::NewTarget;
use crate::surface::Shown;
use device::Card;
use head::Head;
use probe::Probe;

const DEFAULT_CURSOR_SIZE: u64 = 64;

pub(crate) struct Drm {
    card: Card,
    pub(crate) path: PathBuf,
    heads: Vec<Head>,
    cursor_size: (u32, u32),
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
            cursor_size,
        })
    }

    pub(crate) fn fd(&self) -> BorrowedFd<'_> {
        self.card.as_fd()
    }

    pub(crate) fn device_number(&self) -> Result<u64, Error> {
        self.card.device_number()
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
                head.destroy(&self.card);
            }
        }
        self.heads = kept;
        for info in &connected {
            if self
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

    pub(crate) fn ready(&self, key: u32) -> bool {
        self.heads
            .iter()
            .any(|head| head.key() == key && !head.busy())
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
        match self.heads.iter_mut().find(|head| head.key() == key) {
            Some(head) => head.present(card, target, release, fence, damage),
            None => Ok(()),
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
                    let (released, content) = head.flipped(card)?;
                    events.push(Event::Frame {
                        output: head.key(),
                        time: flip.duration,
                        released,
                        shown: content.then_some(Shown {
                            time: flip.duration,
                            sequence: flip.frame.into(),
                            hardware: true,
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

    pub(crate) fn set_vrr(&mut self, key: u32, wanted: bool) {
        if let Some(head) = self.head_mut(key) {
            head.wants_vrr = wanted;
        }
    }
}

impl Drop for Drm {
    fn drop(&mut self) {
        for head in self.heads.drain(..) {
            head.destroy(&self.card);
        }
    }
}
