use std::os::fd::AsFd;

use drm::buffer::{DrmFourcc, DrmModifier, Handle as GemHandle, PlanarBuffer};
use drm::control::atomic::AtomicModeReq;
use drm::control::{AtomicCommitFlags, Device as _, FbCmd2Flags, framebuffer};

use crate::Error;
use crate::backend::native::drm::device::Card;
use crate::backend::native::drm::head::{Content, Flip, Head};
use crate::render::texture::DmabufParams;

const LINEAR: u64 = 0;

pub(crate) struct ClientFramebuffer {
    framebuffer: framebuffer::Handle,
    gems: Vec<GemHandle>,
    fits: Option<bool>,
    tears: bool,
    format: (u32, u64),
}

impl ClientFramebuffer {
    fn new(card: &Card, params: &DmabufParams) -> Result<Self, Error> {
        DrmFourcc::try_from(params.fourcc).map_err(|_| "the format has no DRM code")?;
        if !card.modifiers && params.modifier != LINEAR {
            return Err("the card takes only linear buffers".into());
        }
        let mut gems = Vec::with_capacity(params.planes.len());
        for plane in &params.planes {
            match card.prime_fd_to_buffer(plane.fd.as_fd()) {
                Ok(gem) => gems.push(gem),
                Err(error) => {
                    close_all(card, &gems);
                    return Err(error.into());
                }
            }
        }
        let planes = ClientPlanes {
            params,
            gems: &gems,
            modifiers: card.modifiers,
        };
        let flags = if card.modifiers {
            FbCmd2Flags::MODIFIERS
        } else {
            FbCmd2Flags::empty()
        };
        match card.add_planar_framebuffer(&planes, flags) {
            Ok(framebuffer) => Ok(Self {
                framebuffer,
                gems,
                fits: None,
                tears: card.tears,
                format: (params.fourcc, params.modifier),
            }),
            Err(error) => {
                close_all(card, &gems);
                Err(error.into())
            }
        }
    }

    fn destroy(self, card: &Card) {
        let _ = card.destroy_framebuffer(self.framebuffer);
        close_all(card, &self.gems);
    }
}

fn close_all(card: &Card, gems: &[GemHandle]) {
    let mut closed: Vec<GemHandle> = Vec::with_capacity(gems.len());
    for &gem in gems {
        if !closed.contains(&gem) {
            let _ = card.close_buffer(gem);
            closed.push(gem);
        }
    }
}

impl Head {
    pub(crate) fn scan_out(
        &mut self,
        card: &Card,
        key: u64,
        params: &DmabufParams,
        tears: bool,
    ) -> Result<bool, Error> {
        if params.size != self.info.mode || self.busy() {
            return Ok(false);
        }
        let Some(framebuffer) = self.client_framebuffer(card, key, params) else {
            return Ok(false);
        };
        let known = self.clients.get(&key).and_then(|client| client.fits);
        if !known.unwrap_or_else(|| self.test_client(card, key, framebuffer)) {
            return Ok(false);
        }
        if tears && self.can_tear(key) && self.tear(card, key, framebuffer)? {
            return Ok(true);
        }
        let mut request = self.client_request(framebuffer)?;
        self.add_cursor(&mut request);
        self.add_color(&mut request, self.modeset)?;
        if let Err(error) = self.commit(card, request) {
            let error = error.into();
            if self.refuse_client(key, &error) {
                eprintln!(
                    "kestrel: {} refused a client buffer: {error}",
                    self.info.name
                );
            }
            return Ok(false);
        }
        self.updates_committed(card);
        self.content_committed(
            Flip {
                content: Some(Content::Client(key)),
                damage_blob: None,
                overlays: Some(self.planned_overlays()),
                torn: false,
            },
            self.wants_vrr,
        );
        Ok(true)
    }

    fn can_tear(&self, key: u64) -> bool {
        let Some(Content::Client(shown)) = self.shown else {
            return false;
        };
        let formats = self.clients.get(&shown).zip(self.clients.get(&key));
        formats.is_some_and(|(shown, next)| next.tears && shown.format == next.format)
            && !self.modeset
            && !self.updates_pending()
            && !self.overlays_on_screen()
            && self.vrr == (self.wants_vrr && self.vrr_capable())
    }

    fn tear(
        &mut self,
        card: &Card,
        key: u64,
        framebuffer: framebuffer::Handle,
    ) -> Result<bool, Error> {
        let mut request = AtomicModeReq::new();
        request.add_raw_property(
            self.primary.into(),
            self.primary_props.handle("FB_ID")?,
            u32::from(framebuffer).into(),
        );
        let flags = AtomicCommitFlags::NONBLOCK
            | AtomicCommitFlags::PAGE_FLIP_EVENT
            | AtomicCommitFlags::PAGE_FLIP_ASYNC;
        if let Err(error) = card.atomic_commit(flags, request) {
            if !self.passes(&error.into())
                && let Some(client) = self.clients.get_mut(&key)
            {
                client.tears = false;
            }
            return Ok(false);
        }
        self.drop_overlays();
        self.committed(Flip {
            content: Some(Content::Client(key)),
            damage_blob: None,
            overlays: None,
            torn: true,
        });
        Ok(true)
    }

    fn test_client(&mut self, card: &Card, key: u64, framebuffer: framebuffer::Handle) -> bool {
        let flags = if self.modeset {
            AtomicCommitFlags::TEST_ONLY | AtomicCommitFlags::ALLOW_MODESET
        } else {
            AtomicCommitFlags::TEST_ONLY
        };
        let tested = self
            .client_request(framebuffer)
            .and_then(|request| Ok(card.atomic_commit(flags, request)?));
        match &tested {
            Ok(()) => self.judge_client(key, true),
            Err(error) => {
                self.refuse_client(key, error);
            }
        }
        tested.is_ok()
    }

    fn refuse_client(&mut self, key: u64, error: &Error) -> bool {
        let refused = !self.modeset && !self.passes(error);
        if refused {
            self.judge_client(key, false);
        }
        refused
    }

    fn judge_client(&mut self, key: u64, fits: bool) {
        if let Some(client) = self.clients.get_mut(&key) {
            client.fits = Some(fits);
        }
    }

    pub(super) fn retest_clients(&mut self) {
        self.refused.clear();
        for client in self.clients.values_mut() {
            client.fits = None;
        }
    }

    fn client_request(&mut self, framebuffer: framebuffer::Handle) -> Result<AtomicModeReq, Error> {
        let mut request = AtomicModeReq::new();
        self.drop_overlays();
        self.add_overlays(&mut request)?;
        if self.modeset {
            self.add_modeset(&mut request)?;
        }
        request.add_raw_property(
            self.primary.into(),
            self.primary_props.handle("FB_ID")?,
            u32::from(framebuffer).into(),
        );
        self.add_vrr(&mut request, self.wants_vrr)?;
        Ok(request)
    }

    pub(super) fn client_framebuffer(
        &mut self,
        card: &Card,
        key: u64,
        params: &DmabufParams,
    ) -> Option<framebuffer::Handle> {
        if self.refused.contains(&key) {
            return None;
        }
        if let Some(known) = self.clients.get(&key) {
            return Some(known.framebuffer);
        }
        let Ok(created) = ClientFramebuffer::new(card, params) else {
            self.refused.insert(key);
            return None;
        };
        let framebuffer = created.framebuffer;
        self.clients.insert(key, created);
        Some(framebuffer)
    }

    pub(crate) fn forget_client(&mut self, card: &Card, key: u64) {
        self.refused.remove(&key);
        let Some(framebuffer) = self.clients.remove(&key) else {
            return;
        };
        if self.uses(key) {
            self.retiring.push((key, framebuffer));
        } else {
            framebuffer.destroy(card);
        }
    }

    pub(super) fn shows(&self, key: u64) -> bool {
        self.shown == Some(Content::Client(key)) || self.shows_on_overlay(key)
    }

    pub(super) fn uses(&self, key: u64) -> bool {
        self.shows(key)
            || self.in_flight.as_ref().is_some_and(|flip| {
                flip.content == Some(Content::Client(key))
                    || flip
                        .overlays
                        .as_ref()
                        .is_some_and(|overlays| overlays.contains(&Some(key)))
            })
    }

    pub(super) fn destroy_retired(&mut self, card: &Card) {
        for (key, framebuffer) in std::mem::take(&mut self.retiring) {
            if self.uses(key) {
                self.retiring.push((key, framebuffer));
            } else {
                framebuffer.destroy(card);
            }
        }
    }

    pub(super) fn destroy_clients(&mut self, card: &Card) {
        for (_, framebuffer) in self.clients.drain().chain(self.retiring.drain(..)) {
            framebuffer.destroy(card);
        }
    }
}

struct ClientPlanes<'a> {
    params: &'a DmabufParams,
    gems: &'a [GemHandle],
    modifiers: bool,
}

impl PlanarBuffer for ClientPlanes<'_> {
    fn size(&self) -> (u32, u32) {
        self.params.size
    }

    fn format(&self) -> DrmFourcc {
        DrmFourcc::try_from(self.params.fourcc).expect("the format was checked")
    }

    fn modifier(&self) -> Option<DrmModifier> {
        self.modifiers
            .then(|| DrmModifier::from(self.params.modifier))
    }

    fn pitches(&self) -> [u32; 4] {
        let mut pitches = [0; 4];
        for (pitch, plane) in pitches.iter_mut().zip(&self.params.planes) {
            *pitch = plane.stride;
        }
        pitches
    }

    fn handles(&self) -> [Option<GemHandle>; 4] {
        let mut handles = [None; 4];
        for (handle, gem) in handles.iter_mut().zip(self.gems) {
            *handle = Some(*gem);
        }
        handles
    }

    fn offsets(&self) -> [u32; 4] {
        let mut offsets = [0; 4];
        for (offset, plane) in offsets.iter_mut().zip(&self.params.planes) {
            *offset = plane.offset;
        }
        offsets
    }
}
