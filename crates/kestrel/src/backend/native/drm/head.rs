use std::collections::{HashMap, HashSet};

use drm::buffer::{DrmFourcc, DrmModifier, Handle as GemHandle, PlanarBuffer};
use drm::control::atomic::AtomicModeReq;
use drm::control::{Device as _, FbCmd2Flags, Mode, connector, crtc, framebuffer, plane};

use crate::Error;
use crate::backend::cursor::Picture;
use crate::backend::native::cursor::CursorPlane;
use crate::backend::native::drm::connectors::Monitor;
use crate::backend::native::drm::device::{Card, Props};
use crate::backend::native::drm::gamma::Gamma;
use crate::backend::native::drm::mode::display_mode;
use crate::backend::native::drm::overlay::{Geometry, OverlayPlane};
use crate::backend::native::drm::present::{Waiting, Work};
use crate::backend::native::drm::scanout::ClientFramebuffer;
use crate::backend::native::drm::vblank::Vblank;
use crate::backend::{DisplayMode, OutputInfo};
use crate::render::NewTarget;

const FIXED_POINT: u64 = 1 << 16;
const LINK_GOOD: u64 = 0;

pub(super) struct Framebuffer {
    pub(super) framebuffer: framebuffer::Handle,
    gem: GemHandle,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Content {
    Target(u32, u64),
    Client(u64),
}

pub(super) struct Flip {
    pub(super) content: Option<Content>,
    pub(super) damage_blob: Option<u64>,
    pub(super) overlays: Option<Vec<Option<u64>>>,
    pub(super) torn: bool,
}

pub(crate) struct Flipped {
    pub(crate) released: Option<(u32, u64)>,
    pub(crate) left_screen: Vec<u64>,
    pub(crate) content: bool,
    pub(crate) zero_copy: bool,
    pub(crate) torn: bool,
}

pub(crate) struct Head {
    pub(crate) info: OutputInfo,
    pub(crate) connector: connector::Handle,
    pub(crate) crtc: crtc::Handle,
    pub(crate) pipe: u32,
    pub(super) primary: plane::Handle,
    pub(crate) cursor: Option<CursorPlane>,
    pub(super) overlays: Vec<OverlayPlane>,
    pub(super) placed: Vec<Geometry>,
    pub(super) mode: Mode,
    pub(super) wanted: DisplayMode,
    pub(super) fallback: Option<Mode>,
    pub(super) modes: Vec<Mode>,
    pub(super) mode_blob: u64,
    pub(super) settled: Vec<(DisplayMode, bool)>,
    pub(super) connector_props: Props,
    pub(super) crtc_props: Props,
    pub(super) primary_props: Props,
    pub(super) framebuffers: HashMap<u32, Framebuffer>,
    pub(super) clients: HashMap<u64, ClientFramebuffer>,
    pub(super) refused: HashSet<u64>,
    pub(super) retiring: Vec<(u64, ClientFramebuffer)>,
    pub(super) in_flight: Option<Flip>,
    pub(super) waiting: Option<Waiting>,
    pub(super) attempts: u32,
    pub(super) shown: Option<Content>,
    pub(crate) modeset: bool,
    pub(super) vblank: Vblank,
    pub(super) cursor_dirty: bool,
    pub(super) vrr: bool,
    pub(crate) wants_vrr: bool,
    pub(super) gamma: Gamma,
    pub(crate) asleep: bool,
}

pub(crate) struct Assignment {
    pub(crate) connector: connector::Handle,
    pub(crate) connector_props: Props,
    pub(crate) crtc: crtc::Handle,
    pub(crate) pipe: u32,
    pub(crate) primary: plane::Handle,
    pub(crate) cursor: Option<plane::Handle>,
    pub(crate) overlays: Vec<OverlayPlane>,
    pub(crate) mode: Mode,
    pub(crate) modes: Vec<Mode>,
    pub(crate) info: OutputInfo,
}

impl Head {
    pub(crate) fn new(
        card: &Card,
        assignment: Assignment,
        cursor_size: (u32, u32),
    ) -> Result<Self, Error> {
        let mode_blob = card.create_property_blob(&assignment.mode)?.into();
        let cursor = assignment.cursor.and_then(|plane| {
            CursorPlane::new(card, plane, cursor_size)
                .inspect_err(|error| eprintln!("kestrel: a cursor plane can't be used: {error}"))
                .ok()
        });
        let crtc_props = card.props(assignment.crtc)?;
        Ok(Self {
            connector_props: assignment.connector_props,
            gamma: Gamma::of(&crtc_props),
            crtc_props,
            primary_props: card.props(assignment.primary)?,
            info: assignment.info,
            connector: assignment.connector,
            crtc: assignment.crtc,
            pipe: assignment.pipe,
            primary: assignment.primary,
            cursor,
            overlays: assignment.overlays,
            placed: Vec::new(),
            mode: assignment.mode,
            wanted: display_mode(&assignment.mode),
            fallback: None,
            modes: assignment.modes,
            mode_blob,
            settled: Vec::new(),
            framebuffers: HashMap::new(),
            clients: HashMap::new(),
            refused: HashSet::new(),
            retiring: Vec::new(),
            in_flight: None,
            waiting: None,
            attempts: 0,
            shown: None,
            modeset: true,
            vblank: Vblank::Unwanted,
            cursor_dirty: false,
            vrr: false,
            wants_vrr: false,
            asleep: false,
        })
    }

    pub(crate) fn key(&self) -> u32 {
        self.info.key
    }

    pub(super) fn shows_on(&self, monitor: &Monitor) -> bool {
        self.connector == monitor.info.handle()
            && self.info.make == monitor.make()
            && self.info.model == monitor.model()
            && self.info.serial == monitor.serial()
    }

    pub(crate) fn owns_plane(&self, plane: plane::Handle) -> bool {
        self.primary == plane
            || self
                .cursor
                .as_ref()
                .is_some_and(|cursor| cursor.plane == plane)
            || self.overlays.iter().any(|overlay| overlay.plane == plane)
    }

    pub(crate) fn busy(&self) -> bool {
        self.in_flight.is_some() || self.waiting.is_some()
    }

    pub(crate) fn vrr_capable(&self) -> bool {
        self.crtc_props.has("VRR_ENABLED") && self.connector_props.value("vrr_capable") == Some(1)
    }

    pub(crate) fn add_target(&mut self, card: &Card, target: NewTarget) -> Result<(), Error> {
        let gem = card.prime_fd_to_buffer(std::os::fd::AsFd::as_fd(&target.memory))?;
        let buffer = Planes {
            target: &target,
            gem,
            modifiers: card.modifiers,
        };
        let flags = if card.modifiers {
            FbCmd2Flags::MODIFIERS
        } else {
            FbCmd2Flags::empty()
        };
        let framebuffer = card.add_planar_framebuffer(&buffer, flags)?;
        self.framebuffers
            .insert(target.id, Framebuffer { framebuffer, gem });
        Ok(())
    }

    pub(crate) fn remove_target(&mut self, card: &Card, id: u32) -> bool {
        let Some(entry) = self.framebuffers.remove(&id) else {
            return false;
        };
        let _ = card.destroy_framebuffer(entry.framebuffer);
        let _ = card.close_buffer(entry.gem);
        self.waiting
            .take_if(|waiting| matches!(&waiting.work, Work::Frame(frame) if frame.target == id));
        if matches!(self.shown, Some(Content::Target(shown, _)) if shown == id) {
            self.shown = None;
            self.modeset = true;
            self.cursor_dirty = true;
        }
        true
    }

    pub(super) fn add_vrr(&self, request: &mut AtomicModeReq, vrr: bool) -> Result<(), Error> {
        if self.vrr_capable() && (self.modeset || self.vrr != vrr) {
            request.add_raw_property(
                self.crtc.into(),
                self.crtc_props.handle("VRR_ENABLED")?,
                vrr.into(),
            );
        }
        Ok(())
    }

    pub(super) fn add_modeset(&self, request: &mut AtomicModeReq) -> Result<(), Error> {
        let (width, height) = self.mode.size();
        let (width, height) = (u64::from(width), u64::from(height));
        request.add_raw_property(
            self.connector.into(),
            self.connector_props.handle("CRTC_ID")?,
            u32::from(self.crtc).into(),
        );
        if self.connector_props.has("link-status") {
            request.add_raw_property(
                self.connector.into(),
                self.connector_props.handle("link-status")?,
                LINK_GOOD,
            );
        }
        request.add_raw_property(
            self.crtc.into(),
            self.crtc_props.handle("MODE_ID")?,
            self.mode_blob,
        );
        request.add_raw_property(self.crtc.into(), self.crtc_props.handle("ACTIVE")?, 1);
        let primary = self.primary.into();
        for (name, value) in [
            ("CRTC_ID", u64::from(u32::from(self.crtc))),
            ("SRC_X", 0),
            ("SRC_Y", 0),
            ("SRC_W", width * FIXED_POINT),
            ("SRC_H", height * FIXED_POINT),
            ("CRTC_X", 0),
            ("CRTC_Y", 0),
            ("CRTC_W", width),
            ("CRTC_H", height),
        ] {
            request.add_raw_property(primary, self.primary_props.handle(name)?, value);
        }
        Ok(())
    }

    pub(super) fn add_cursor(&self, request: &mut AtomicModeReq) {
        if let Some(cursor) = self.cursor.as_ref().filter(|_| self.cursor_dirty) {
            cursor.add_to(request, self.crtc);
        }
    }

    pub(super) fn cursor_committed(&mut self) {
        if std::mem::take(&mut self.cursor_dirty)
            && let Some(cursor) = &mut self.cursor
        {
            cursor.committed();
        }
    }

    pub(crate) fn set_cursor(
        &mut self,
        card: &Card,
        picture: Option<&Picture>,
        position: Option<(i32, i32)>,
    ) -> Result<(), Error> {
        let Some(cursor) = &mut self.cursor else {
            return Ok(());
        };
        let visible = cursor.visible();
        if let Some(picture) = picture {
            cursor.draw(card, picture)?;
            self.cursor_dirty = true;
        }
        self.cursor_dirty |= cursor.place(position);
        if cursor.visible() != visible {
            self.retest_overlays();
        }
        Ok(())
    }

    pub(crate) fn flipped(&mut self, card: &Card) -> Flipped {
        let mut flipped = Flipped {
            released: None,
            left_screen: Vec::new(),
            content: false,
            zero_copy: false,
            torn: false,
        };
        let Some(flip) = self.in_flight.take() else {
            return flipped;
        };
        self.vblank = Vblank::Unwanted;
        if let Some(blob) = flip.damage_blob {
            let _ = card.destroy_property_blob(blob);
        }
        if let Some(content) = flip.content {
            flipped.content = true;
            flipped.zero_copy = matches!(content, Content::Client(_));
            flipped.torn = flip.torn;
            match self.shown.replace(content) {
                Some(Content::Target(target, point)) => flipped.released = Some((target, point)),
                Some(Content::Client(key)) if content != Content::Client(key) => {
                    flipped.left_screen.push(key);
                }
                _ => {}
            }
        }
        if let Some(overlays) = flip.overlays {
            flipped.content = true;
            flipped.left_screen.extend(self.overlays_flipped(overlays));
        }
        flipped.left_screen.retain(|&key| !self.shows(key));
        self.destroy_retired(card);
        flipped
    }

    pub(crate) fn wake(&mut self) {
        self.asleep = false;
        self.start_over();
    }

    pub(super) fn start_over(&mut self) {
        self.modeset = true;
        self.cursor_dirty = true;
        self.overlays_paused();
        self.retest_clients();
    }

    pub(super) fn paused(&mut self, card: &Card) -> Flipped {
        let waiting = self.stop_waiting();
        let mut flipped = self.flipped(card);
        flipped.released = flipped.released.or(waiting);
        self.vblank = Vblank::Unwanted;
        self.start_over();
        flipped
    }

    pub(super) fn leave_greeter_frame(&mut self, card: &Card) -> Result<(), Error> {
        let pending = self.in_flight.as_ref().and_then(|flip| flip.content);
        for content in [self.shown, pending] {
            if let Some(Content::Target(id, _)) = content
                && let std::collections::hash_map::Entry::Occupied(entry) =
                    self.framebuffers.entry(id)
            {
                card.close_framebuffer(entry.get().framebuffer)?;
                if let Err(error) = card.close_buffer(entry.remove().gem) {
                    eprintln!(
                        "kestrel: could not release login buffer on {}: {error}",
                        self.info.name
                    );
                }
            }
        }
        Ok(())
    }

    pub(crate) fn destroy(mut self, card: &Card) {
        let ids: Vec<u32> = self.framebuffers.keys().copied().collect();
        for id in ids {
            self.remove_target(card, id);
        }
        if let Some(cursor) = self.cursor.take() {
            cursor.destroy(card);
        }
        self.destroy_clients(card);
        self.gamma.destroy(card);
        let _ = card.destroy_property_blob(self.mode_blob);
    }
}

struct Planes<'a> {
    target: &'a NewTarget,
    gem: GemHandle,
    modifiers: bool,
}

impl PlanarBuffer for Planes<'_> {
    fn size(&self) -> (u32, u32) {
        self.target.size
    }

    fn format(&self) -> DrmFourcc {
        DrmFourcc::try_from(self.target.fourcc).expect("targets use a known format")
    }

    fn modifier(&self) -> Option<DrmModifier> {
        self.modifiers
            .then(|| DrmModifier::from(self.target.modifier))
    }

    fn pitches(&self) -> [u32; 4] {
        let mut pitches = [0; 4];
        for (pitch, plane) in pitches.iter_mut().zip(&self.target.planes) {
            *pitch = plane.stride;
        }
        pitches
    }

    fn handles(&self) -> [Option<GemHandle>; 4] {
        let mut handles = [None; 4];
        for handle in handles.iter_mut().take(self.target.planes.len()) {
            *handle = Some(self.gem);
        }
        handles
    }

    fn offsets(&self) -> [u32; 4] {
        let mut offsets = [0; 4];
        for (offset, plane) in offsets.iter_mut().zip(&self.target.planes) {
            *offset = plane.offset;
        }
        offsets
    }
}
