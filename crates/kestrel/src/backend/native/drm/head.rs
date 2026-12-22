use std::collections::{HashMap, HashSet};
use std::os::fd::{AsRawFd, OwnedFd};

use drm::Device as _;
use drm::buffer::{DrmFourcc, DrmModifier, Handle as GemHandle, PlanarBuffer};
use drm::control::atomic::AtomicModeReq;
use drm::control::{
    AtomicCommitFlags, Device as _, FbCmd2Flags, Mode, connector, crtc, framebuffer, plane,
};

use crate::Error;
use crate::backend::cursor::Picture;
use crate::backend::native::cursor::CursorPlane;
use crate::backend::native::drm::cvt::reduced_blanking;
use crate::backend::native::drm::device::{Card, Props};
use crate::backend::native::drm::gamma::Gamma;
use crate::backend::native::drm::overlay::OverlayPlane;
use crate::backend::native::drm::probe::display_mode;
use crate::backend::native::drm::scanout::ClientFramebuffer;
use crate::backend::{DisplayMode, OutputInfo};
use crate::rect::Rect;
use crate::render::NewTarget;

const FIXED_POINT: u64 = 1 << 16;

struct Framebuffer {
    framebuffer: framebuffer::Handle,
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
}

pub(crate) struct Flipped {
    pub(crate) released: Option<(u32, u64)>,
    pub(crate) left_screen: Vec<u64>,
    pub(crate) content: bool,
    pub(crate) zero_copy: bool,
}

pub(crate) struct Head {
    pub(crate) info: OutputInfo,
    pub(crate) connector: connector::Handle,
    pub(crate) crtc: crtc::Handle,
    pub(crate) pipe: u32,
    pub(super) primary: plane::Handle,
    pub(crate) cursor: Option<CursorPlane>,
    pub(super) overlays: Vec<OverlayPlane>,
    mode: Mode,
    pub(super) fallback: Option<Mode>,
    modes: Vec<Mode>,
    mode_blob: u64,
    connector_props: Props,
    pub(super) crtc_props: Props,
    pub(super) primary_props: Props,
    framebuffers: HashMap<u32, Framebuffer>,
    pub(super) clients: HashMap<u64, ClientFramebuffer>,
    pub(super) refused: HashSet<u64>,
    pub(super) retiring: Vec<(u64, ClientFramebuffer)>,
    pub(super) in_flight: Option<Flip>,
    pub(super) shown: Option<Content>,
    pub(crate) modeset: bool,
    pub(crate) vblank_requested: bool,
    pub(super) cursor_dirty: bool,
    pub(super) vrr: bool,
    pub(crate) wants_vrr: bool,
    pub(super) gamma: Gamma,
    pub(crate) asleep: bool,
}

pub(crate) enum Presented {
    Flipping,
    Refused,
}

pub(crate) struct Assignment {
    pub(crate) connector: connector::Handle,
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
        let cursor = match assignment.cursor {
            Some(plane) => Some(CursorPlane::new(card, plane, cursor_size)?),
            None => None,
        };
        let crtc_props = card.props(assignment.crtc)?;
        Ok(Self {
            connector_props: card.props(assignment.connector)?,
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
            mode: assignment.mode,
            fallback: None,
            modes: assignment.modes,
            mode_blob,
            framebuffers: HashMap::new(),
            clients: HashMap::new(),
            refused: HashSet::new(),
            retiring: Vec::new(),
            in_flight: None,
            shown: None,
            modeset: true,
            vblank_requested: false,
            cursor_dirty: false,
            vrr: false,
            wants_vrr: false,
            asleep: false,
        })
    }

    pub(crate) fn key(&self) -> u32 {
        self.info.key
    }

    pub(crate) fn owns_plane(&self, plane: plane::Handle) -> bool {
        self.primary == plane
            || self
                .cursor
                .as_ref()
                .is_some_and(|cursor| cursor.plane == plane)
            || self.overlays.iter().any(|overlay| overlay.plane == plane)
    }

    pub(crate) fn set_mode(&mut self, card: &Card, wanted: DisplayMode) -> Result<bool, Error> {
        if wanted.size.0 > self.info.largest.0 || wanted.size.1 > self.info.largest.1 {
            return Ok(false);
        }
        let mode = self
            .modes
            .iter()
            .find(|mode| display_mode(mode) == wanted)
            .copied()
            .unwrap_or_else(|| reduced_blanking(wanted.size.0, wanted.size.1, wanted.refresh));
        if display_mode(&self.mode) == display_mode(&mode) {
            return Ok(false);
        }
        if !self.modes.contains(&mode) {
            self.modes.push(mode);
            self.info.modes.push(display_mode(&mode));
        }
        let previous = self.mode;
        self.use_mode(card, mode)?;
        self.fallback.get_or_insert(previous);
        Ok(true)
    }

    fn use_mode(&mut self, card: &Card, mode: Mode) -> Result<(), Error> {
        let blob = card.create_property_blob(&mode)?.into();
        let _ = card.destroy_property_blob(std::mem::replace(&mut self.mode_blob, blob));
        let shown = display_mode(&mode);
        self.mode = mode;
        self.info.mode = shown.size;
        self.info.refresh = shown.refresh;
        self.modeset = true;
        self.cursor_dirty = true;
        Ok(())
    }

    pub(crate) fn busy(&self) -> bool {
        self.in_flight.is_some() || self.vblank_requested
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
        if matches!(self.shown, Some(Content::Target(shown, _)) if shown == id) {
            self.shown = None;
            self.modeset = true;
            self.cursor_dirty = true;
        }
        true
    }

    pub(crate) fn present(
        &mut self,
        card: &Card,
        target: u32,
        release: u64,
        fence: OwnedFd,
        damage: &[Rect],
    ) -> Result<Presented, Error> {
        let framebuffer = self.framebuffers[&target].framebuffer;
        let mut request = AtomicModeReq::new();
        let flags = AtomicCommitFlags::NONBLOCK | AtomicCommitFlags::PAGE_FLIP_EVENT;
        if self.modeset {
            self.add_modeset(&mut request)?;
        }
        let primary = self.primary.into();
        request.add_raw_property(
            primary,
            self.primary_props.handle("FB_ID")?,
            u32::from(framebuffer).into(),
        );
        request.add_raw_property(
            primary,
            self.primary_props.handle("IN_FENCE_FD")?,
            fence.as_raw_fd() as u64,
        );
        let damage_blob = self.damage_blob(card, damage, &mut request)?;
        self.add_overlays(&mut request)?;
        self.add_vrr(&mut request)?;
        self.add_cursor(&mut request)?;
        self.add_color(&mut request, self.modeset)?;
        let commit = if self.modeset {
            card.atomic_commit(flags, request.clone()).or_else(|error| {
                if error.kind() != std::io::ErrorKind::InvalidInput {
                    return Err(error);
                }
                card.atomic_commit(flags | AtomicCommitFlags::ALLOW_MODESET, request)
            })
        } else {
            card.atomic_commit(flags, request)
        };
        if let Err(error) = commit {
            if let Some(blob) = damage_blob {
                let _ = card.destroy_property_blob(blob);
            }
            if self.modeset
                && let Some(previous) = self.fallback.take()
            {
                eprintln!(
                    "kestrel: {} refused {}x{}, going back: {error}",
                    self.info.name, self.info.mode.0, self.info.mode.1
                );
                self.use_mode(card, previous)?;
                return Ok(Presented::Refused);
            }
            return Err(format!("could not show a frame on {}: {error}", self.info.name).into());
        }
        self.vrr = self.wants_vrr && self.vrr_capable();
        self.color_committed(card);
        self.modeset = false;
        self.fallback = None;
        self.in_flight = Some(Flip {
            content: Some(Content::Target(target, release)),
            damage_blob,
            overlays: Some(self.planned_overlays()),
        });
        Ok(Presented::Flipping)
    }

    pub(super) fn add_vrr(&self, request: &mut AtomicModeReq) -> Result<(), Error> {
        if self.vrr != self.wants_vrr && self.vrr_capable() {
            request.add_raw_property(
                self.crtc.into(),
                self.crtc_props.handle("VRR_ENABLED")?,
                self.wants_vrr.into(),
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
        request.add_raw_property(
            self.crtc.into(),
            self.crtc_props.handle("MODE_ID")?,
            self.mode_blob,
        );
        request.add_raw_property(self.crtc.into(), self.crtc_props.handle("ACTIVE")?, 1);
        if self.vrr_capable() {
            request.add_raw_property(self.crtc.into(), self.crtc_props.handle("VRR_ENABLED")?, 0);
        }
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

    fn damage_blob(
        &self,
        card: &Card,
        damage: &[Rect],
        request: &mut AtomicModeReq,
    ) -> Result<Option<u64>, Error> {
        if self.modeset || !self.primary_props.has("FB_DAMAGE_CLIPS") || damage.is_empty() {
            return Ok(None);
        }
        let clips: Vec<[i32; 4]> = damage
            .iter()
            .map(|rect| [rect.x0, rect.y0, rect.x1, rect.y1])
            .collect();
        let blob: u64 = card.create_property_blob(clips.as_slice())?.into();
        request.add_raw_property(
            self.primary.into(),
            self.primary_props.handle("FB_DAMAGE_CLIPS")?,
            blob,
        );
        Ok(Some(blob))
    }

    pub(super) fn add_cursor(&mut self, request: &mut AtomicModeReq) -> Result<(), Error> {
        if let Some(cursor) = &mut self.cursor
            && std::mem::take(&mut self.cursor_dirty)
        {
            cursor.add_to(request, self.crtc)?;
        }
        Ok(())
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
        if let Some(picture) = picture {
            cursor.draw(card, picture)?;
            self.cursor_dirty = true;
        }
        self.cursor_dirty |= cursor.place(position);
        Ok(())
    }

    pub(crate) fn flush_updates(&mut self, card: &Card) -> Result<(), Error> {
        if (self.cursor_dirty || self.color_pending())
            && !self.busy()
            && !self.modeset
            && !self.asleep
        {
            self.commit_updates(card)?;
        }
        Ok(())
    }

    pub(super) fn commit_updates(&mut self, card: &Card) -> Result<(), Error> {
        let mut request = AtomicModeReq::new();
        self.add_cursor(&mut request)?;
        self.add_color(&mut request, false)?;
        card.atomic_commit(
            AtomicCommitFlags::NONBLOCK | AtomicCommitFlags::PAGE_FLIP_EVENT,
            request,
        )?;
        self.color_committed(card);
        self.in_flight = Some(Flip {
            content: None,
            damage_blob: None,
            overlays: None,
        });
        Ok(())
    }

    pub(crate) fn flipped(&mut self, card: &Card) -> Result<Flipped, Error> {
        let mut flipped = Flipped {
            released: None,
            left_screen: Vec::new(),
            content: false,
            zero_copy: false,
        };
        let Some(flip) = self.in_flight.take() else {
            return Ok(flipped);
        };
        if let Some(blob) = flip.damage_blob {
            let _ = card.destroy_property_blob(blob);
        }
        if let Some(content) = flip.content {
            flipped.content = true;
            flipped.zero_copy = matches!(content, Content::Client(_));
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
        if ((self.cursor_dirty && self.cursor.is_some()) || self.color_pending()) && !self.asleep {
            self.commit_updates(card)?;
        }
        Ok(flipped)
    }

    pub(crate) fn request_vblank(&mut self, card: &Card) -> Result<(), Error> {
        if self.busy() || self.modeset || self.asleep {
            return Ok(());
        }
        card.wait_vblank(
            drm::VblankWaitTarget::Relative(1),
            drm::VblankWaitFlags::EVENT,
            self.pipe,
            u32::from(self.crtc) as usize,
        )?;
        self.vblank_requested = true;
        Ok(())
    }

    pub(crate) fn wake(&mut self) {
        self.asleep = false;
        self.modeset = true;
        self.cursor_dirty = true;
    }

    pub(crate) fn paused(&mut self) {
        self.in_flight = None;
        self.vblank_requested = false;
        self.modeset = true;
        self.cursor_dirty = true;
        self.vrr = false;
        self.overlays_paused();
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
