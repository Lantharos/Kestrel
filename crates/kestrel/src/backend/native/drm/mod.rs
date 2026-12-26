mod connectors;
pub(crate) mod device;
mod formats;
mod gamma;
mod head;
mod mode;
mod overlay;
mod present;
mod report;
mod scanout;
mod vblank;

use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use drm::control::atomic::AtomicModeReq;
use drm::control::{AtomicCommitFlags, Device as _, Event as DrmEvent, connector};
use drm::{Device as _, DriverCapability};

use crate::Error;
use crate::backend::cursor::Picture;
use crate::backend::{DisplayMode, Event, Placed, Placement};
use crate::color::Correction;
use crate::gpu::ScreenMemory;
use crate::render::texture::DmabufParams;
use crate::render::{NewTarget, Presentation};
use crate::surface::Shown;
use crate::timer::{Timer, monotonic};
pub(crate) use connectors::Detect;
use device::Card;
use head::{Flipped, Head};
use overlay::Flipping;
use present::{Presented, Work};
use report::PlaneLog;
use vblank::Vblank;

const DEFAULT_CURSOR_SIZE: u64 = 64;

pub(crate) struct Drm {
    card: Card,
    pub(crate) path: PathBuf,
    heads: Vec<Head>,
    disabled: Vec<connector::Handle>,
    pending: Vec<Event>,
    retry: Timer,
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
            retry: Timer::new()?,
            cursor_size,
            log: PlaneLog::default(),
        })
    }

    pub(crate) fn fd(&self) -> BorrowedFd<'_> {
        self.card.as_fd()
    }

    pub(crate) fn retry_fd(&self) -> BorrowedFd<'_> {
        self.retry.fd()
    }

    pub(crate) fn device_number(&self) -> Result<u64, Error> {
        self.card.device_number()
    }

    pub(crate) fn screen_memory(&self) -> Result<ScreenMemory, Error> {
        Ok(ScreenMemory::new(self.card.as_fd().try_clone_to_owned()?))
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

    pub(crate) fn take_pending(&mut self) -> Vec<Event> {
        for head in &mut self.heads {
            settle(head, &mut self.pending);
        }
        std::mem::take(&mut self.pending)
    }

    pub(crate) fn ready(&self, key: u32) -> bool {
        self.head(key)
            .is_some_and(|head| !head.busy() && !head.asleep)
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

    pub(crate) fn set_asleep(&mut self, asleep: bool) {
        if !asleep {
            for head in self.heads.iter_mut().filter(|head| head.asleep) {
                head.wake();
            }
            return;
        }
        let awake: Vec<&Head> = self.heads.iter().filter(|head| !head.asleep).collect();
        if self.darken(&awake).is_err() {
            for head in awake {
                if let Err(error) = self.darken(&[head]) {
                    eprintln!("kestrel: could not turn {} off: {error}", head.info.name);
                }
            }
        }
        for head in &mut self.heads {
            head.asleep = true;
            stop_waiting(head, &mut self.pending);
            self.log.note(&head.info.name, || "asleep".to_owned());
        }
    }

    fn darken(&self, heads: &[&Head]) -> Result<(), Error> {
        let mut request = AtomicModeReq::new();
        for head in heads {
            request.add_raw_property(head.crtc.into(), head.crtc_props.handle("ACTIVE")?, 0);
        }
        self.card
            .atomic_commit(AtomicCommitFlags::ALLOW_MODESET, request)?;
        Ok(())
    }

    pub(crate) fn add_target(&mut self, key: u32, target: NewTarget) {
        if let Some(head) = self.heads.iter_mut().find(|head| head.key() == key)
            && let Err(error) = head.add_target(&self.card, target)
        {
            eprintln!("kestrel: {} can't show a picture: {error}", head.info.name);
        }
    }

    pub(crate) fn remove_target(&mut self, id: u32) {
        for head in &mut self.heads {
            if head.remove_target(&self.card, id) {
                return;
            }
        }
    }

    pub(crate) fn present(&mut self, key: u32, frame: Presentation) {
        let Some(index) = self.heads.iter().position(|head| head.key() == key) else {
            return;
        };
        let head = &mut self.heads[index];
        match head.present(&self.card, frame) {
            Presented::Committed => {}
            Presented::Recompose { released, dropped } => {
                self.redraw(key, Some((released.target, released.release)), dropped);
            }
            Presented::Refused {
                released,
                lit: true,
            } => self.redraw(key, Some((released.target, released.release)), Vec::new()),
            Presented::Refused { lit: false, .. } => {
                eprintln!(
                    "kestrel: {} refused every mode, leaving it off",
                    head.info.name
                );
                let mut settled = Vec::new();
                settle(head, &mut settled);
                let disabled = self.turn_off(index);
                self.pending.push(disabled);
                self.pending.append(&mut settled);
            }
        }
    }

    fn redraw(&mut self, key: u32, released: Option<(u32, u64)>, dropped: Vec<u64>) {
        let Some(head) = self.head(key) else {
            return;
        };
        self.pending.push(Event::OutputChanged(head.info.clone()));
        self.pending.push(unshown(key, released, dropped));
    }

    pub(crate) fn retry(&mut self, events: &mut Vec<Event>) {
        self.retry.fired();
        let due = Instant::now();
        let keys: Vec<u32> = self.heads.iter().map(Head::key).collect();
        for key in keys {
            let Some(head) = self.head_mut(key) else {
                continue;
            };
            if head.vblank_due(due) {
                events.push(Event::Vblank {
                    output: key,
                    time: monotonic(),
                });
            }
            let Some(waiting) = head.waiting.take_if(|waiting| waiting.until <= due) else {
                continue;
            };
            match waiting.work {
                Work::Frame(frame) => self.present(key, frame),
                Work::Planes => {
                    if !self.flip_planes(key) {
                        events.push(unshown(key, None, Vec::new()));
                    }
                }
                Work::Updates => {}
            }
        }
    }

    fn arm_retry(&mut self) {
        self.retry.arm(
            self.heads
                .iter()
                .flat_map(|head| {
                    let waiting = head.waiting.as_ref().map(|waiting| waiting.until);
                    waiting.into_iter().chain(head.vblank.due())
                })
                .min(),
        );
    }

    pub(crate) fn scan_out(
        &mut self,
        key: u32,
        buffer: u64,
        params: &DmabufParams,
        tears: bool,
    ) -> Result<bool, Error> {
        let card = &self.card;
        match self.heads.iter_mut().find(|head| head.key() == key) {
            Some(head) => head.scan_out(card, buffer, params, tears),
            None => Ok(false),
        }
    }

    pub(crate) fn place(&mut self, key: u32, placements: &[Placement]) -> Placed {
        let card = &self.card;
        match self.heads.iter_mut().find(|head| head.key() == key) {
            Some(head) => head.place(card, placements),
            None => Placed::none(placements.len()),
        }
    }

    pub(crate) fn flip_planes(&mut self, key: u32) -> bool {
        let card = &self.card;
        let Some(head) = self.heads.iter_mut().find(|head| head.key() == key) else {
            return false;
        };
        match head.flip_planes(card) {
            Flipping::Unneeded => false,
            Flipping::Committed => true,
            Flipping::Refused(dropped) => {
                self.redraw(key, None, dropped);
                false
            }
        }
    }

    pub(crate) fn forget_client(&mut self, buffer: u64) {
        for head in &mut self.heads {
            head.forget_client(&self.card, buffer);
        }
    }

    pub(crate) fn set_mode(&mut self, key: u32, mode: DisplayMode, events: &mut Vec<Event>) {
        let card = &self.card;
        if let Some(head) = self.heads.iter_mut().find(|head| head.key() == key) {
            if head.set_mode(card, mode) {
                events.push(Event::OutputChanged(head.info.clone()));
                stop_waiting(head, events);
            }
            settle(head, events);
        }
    }

    pub(crate) fn request_vblank(&mut self, key: u32) {
        let card = &self.card;
        if let Some(head) = self.heads.iter_mut().find(|head| head.key() == key) {
            head.request_vblank(card);
            self.arm_retry();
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
                    let flipped = head.flipped(card);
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
                            torn: flipped.torn,
                        }),
                    });
                }
                DrmEvent::Vblank(vblank) => {
                    let Some(head) = self.heads.iter_mut().find(|head| head.crtc == vblank.crtc)
                    else {
                        continue;
                    };
                    if head.vblank_passed(vblank.frame) {
                        events.push(Event::Vblank {
                            output: head.key(),
                            time: vblank.time,
                        });
                    }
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

    pub(crate) fn pause(&mut self, events: &mut Vec<Event>) {
        for head in &mut self.heads {
            let Flipped {
                released,
                left_screen,
                ..
            } = head.paused(&self.card);
            events.push(unshown(head.key(), released, left_screen));
        }
        self.arm_retry();
    }

    fn head(&self, key: u32) -> Option<&Head> {
        self.heads.iter().find(|head| head.key() == key)
    }

    pub(crate) fn blanking(&self, key: u32) -> Option<Duration> {
        self.head(key)?.blanking()
    }

    pub(crate) fn updates_pending(&self, key: u32) -> bool {
        self.head(key).is_some_and(Head::updates_pending)
    }

    pub(crate) fn flush_updates(&mut self, held: impl Fn(u32) -> bool) {
        for index in 0..self.heads.len() {
            let head = &mut self.heads[index];
            if !held(head.key()) && !head.flush_updates(&self.card) {
                let key = head.key();
                self.redraw(key, None, Vec::new());
            }
        }
        self.arm_retry();
    }

    pub(crate) fn set_vrr(&mut self, key: u32, wanted: bool) {
        if let Some(head) = self.head_mut(key) {
            head.wants_vrr = wanted;
        }
    }
}

fn stop_waiting(head: &mut Head, events: &mut Vec<Event>) {
    let wanted = std::mem::replace(&mut head.vblank, Vblank::Unwanted) != Vblank::Unwanted;
    if head.waiting.is_some() || wanted {
        let released = head.stop_waiting();
        events.push(unshown(head.key(), released, Vec::new()));
    }
}

fn unshown(output: u32, released: Option<(u32, u64)>, left_screen: Vec<u64>) -> Event {
    Event::Frame {
        output,
        time: monotonic(),
        released,
        left_screen,
        shown: None,
    }
}

fn settle(head: &mut Head, events: &mut Vec<Event>) {
    let output = head.key();
    events.extend(
        head.settled
            .drain(..)
            .map(|(mode, accepted)| Event::ModeSettled {
                output,
                mode,
                accepted,
            }),
    );
}

impl Drop for Drm {
    fn drop(&mut self) {
        for head in self.heads.drain(..) {
            head.destroy(&self.card);
        }
    }
}
