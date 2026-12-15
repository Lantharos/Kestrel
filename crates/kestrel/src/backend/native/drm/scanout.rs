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
            Ok(framebuffer) => Ok(Self { framebuffer, gems }),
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
    ) -> Result<bool, Error> {
        if self.refused.contains(&key) || params.size != self.info.mode || self.busy() {
            return Ok(false);
        }
        if !self.clients.contains_key(&key) {
            let Ok(framebuffer) = ClientFramebuffer::new(card, params) else {
                self.refused.insert(key);
                return Ok(false);
            };
            let (request, flags) = self.client_request(framebuffer.framebuffer)?;
            if card
                .atomic_commit(flags | AtomicCommitFlags::TEST_ONLY, request)
                .is_err()
            {
                framebuffer.destroy(card);
                self.refused.insert(key);
                return Ok(false);
            }
            self.clients.insert(key, framebuffer);
        }
        let (mut request, flags) = self.client_request(self.clients[&key].framebuffer)?;
        self.add_cursor(&mut request)?;
        if let Err(error) = card.atomic_commit(
            flags | AtomicCommitFlags::NONBLOCK | AtomicCommitFlags::PAGE_FLIP_EVENT,
            request,
        ) {
            eprintln!(
                "kestrel: {} refused a client buffer: {error}",
                self.info.name
            );
            self.refused.insert(key);
            return Ok(false);
        }
        self.vrr = self.wants_vrr && self.vrr_capable();
        self.modeset = false;
        self.fallback = None;
        self.in_flight = Some(Flip {
            content: Some(Content::Client(key)),
            damage_blob: None,
        });
        Ok(true)
    }

    fn client_request(
        &self,
        framebuffer: framebuffer::Handle,
    ) -> Result<(AtomicModeReq, AtomicCommitFlags), Error> {
        let mut request = AtomicModeReq::new();
        let mut flags = AtomicCommitFlags::empty();
        if self.modeset {
            self.add_modeset(&mut request)?;
            flags |= AtomicCommitFlags::ALLOW_MODESET;
        }
        request.add_raw_property(
            self.primary.into(),
            self.primary_props.handle("FB_ID")?,
            u32::from(framebuffer).into(),
        );
        self.add_vrr(&mut request)?;
        Ok((request, flags))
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

    fn uses(&self, key: u64) -> bool {
        self.shown == Some(Content::Client(key))
            || self
                .in_flight
                .as_ref()
                .is_some_and(|flip| flip.content == Some(Content::Client(key)))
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
