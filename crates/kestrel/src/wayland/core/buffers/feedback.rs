use std::collections::HashMap;
use std::os::fd::{AsFd, OwnedFd};

use rustix::fs::{MemfdFlags, SealFlags};
use wayland_protocols::wp::linux_dmabuf::zv1::server::zwp_linux_dmabuf_feedback_v1::{
    self, TrancheFlags, ZwpLinuxDmabufFeedbackV1,
};
use wayland_server::backend::{ClientId, ObjectId};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle};

use crate::Error;
use crate::render::Renderer;
use crate::render::texture::ImportableModifier;
use crate::state::State;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Plane {
    Primary(u32),
    Overlay(u32),
}

struct SurfaceFeedback {
    surface: ObjectId,
    resource: ZwpLinuxDmabufFeedbackV1,
    scanout: Option<Plane>,
}

pub(crate) struct DmabufFeedback {
    table: OwnedFd,
    table_size: u32,
    pub(super) modifiers: Vec<ImportableModifier>,
    device: u64,
    pub(crate) scanout_device: Option<u64>,
    surfaces: Vec<SurfaceFeedback>,
}

impl DmabufFeedback {
    pub(crate) fn new(renderer: &Renderer) -> Result<Self, Error> {
        let modifiers = renderer.importable_modifiers().to_vec();
        let mut bytes = Vec::with_capacity(modifiers.len() * 16);
        for modifier in &modifiers {
            bytes.extend_from_slice(&modifier.fourcc.to_ne_bytes());
            bytes.extend_from_slice(&0u32.to_ne_bytes());
            bytes.extend_from_slice(&modifier.modifier.to_ne_bytes());
        }
        let table = rustix::fs::memfd_create(
            "kestrel-dmabuf-formats",
            MemfdFlags::CLOEXEC | MemfdFlags::ALLOW_SEALING,
        )?;
        rustix::io::write(&table, &bytes)?;
        rustix::fs::fcntl_add_seals(
            &table,
            SealFlags::SHRINK | SealFlags::GROW | SealFlags::WRITE | SealFlags::SEAL,
        )?;
        Ok(Self {
            table,
            table_size: bytes.len() as u32,
            modifiers,
            device: renderer.gpu().render_device,
            scanout_device: None,
            surfaces: Vec::new(),
        })
    }

    pub(super) fn send(&self, feedback: &ZwpLinuxDmabufFeedbackV1, scanout: Option<&[(u32, u64)]>) {
        let device = self.device.to_ne_bytes().to_vec();
        feedback.format_table(self.table.as_fd(), self.table_size);
        feedback.main_device(device.clone());
        if let (Some(formats), Some(scanout_device)) = (scanout, self.scanout_device) {
            let indices: Vec<u8> = self
                .modifiers
                .iter()
                .enumerate()
                .filter(|(_, known)| {
                    !known.video && formats.contains(&(known.fourcc, known.modifier))
                })
                .flat_map(|(index, _)| (index as u16).to_ne_bytes())
                .collect();
            if !indices.is_empty() {
                feedback.tranche_target_device(scanout_device.to_ne_bytes().to_vec());
                feedback.tranche_flags(TrancheFlags::Scanout);
                feedback.tranche_formats(indices);
                feedback.tranche_done();
            }
        }
        feedback.tranche_target_device(device);
        feedback.tranche_flags(TrancheFlags::empty());
        feedback.tranche_formats(
            (0..self.modifiers.len() as u16)
                .flat_map(u16::to_ne_bytes)
                .collect(),
        );
        feedback.tranche_done();
        feedback.done();
    }

    pub(super) fn find(&self, fourcc: u32, modifier: u64) -> Option<&ImportableModifier> {
        self.modifiers
            .iter()
            .find(|known| known.fourcc == fourcc && known.modifier == modifier)
    }
}

impl State {
    pub(super) fn follow_feedback(
        &mut self,
        surface: ObjectId,
        resource: ZwpLinuxDmabufFeedbackV1,
    ) {
        let scanout = self.planes_by_surface().remove(&surface);
        self.send_surface_feedback(&resource, scanout);
        self.dmabuf_feedback.surfaces.push(SurfaceFeedback {
            surface,
            resource,
            scanout,
        });
    }

    pub(crate) fn refresh_feedback(&mut self) {
        if self.dmabuf_feedback.surfaces.is_empty() {
            return;
        }
        let planes = self.planes_by_surface();
        for index in 0..self.dmabuf_feedback.surfaces.len() {
            let followed = &self.dmabuf_feedback.surfaces[index];
            let scanout = planes.get(&followed.surface).copied();
            if scanout != followed.scanout {
                self.send_surface_feedback(&followed.resource, scanout);
                self.dmabuf_feedback.surfaces[index].scanout = scanout;
            }
        }
    }

    fn planes_by_surface(&self) -> HashMap<ObjectId, Plane> {
        let mut planes = HashMap::new();
        for output in &self.outputs {
            for element in self.free_on(output) {
                planes.insert(element.surface.clone(), Plane::Overlay(output.key()));
            }
            if let Some(surface) = self.alone_on(output) {
                planes.insert(surface.clone(), Plane::Primary(output.key()));
            }
        }
        planes
    }

    fn send_surface_feedback(&self, resource: &ZwpLinuxDmabufFeedbackV1, scanout: Option<Plane>) {
        let formats = scanout.and_then(|plane| match plane {
            Plane::Primary(key) => self
                .output(key)
                .map(|output| output.info.scanout_formats.as_slice()),
            Plane::Overlay(key) => self
                .output(key)
                .map(|output| output.info.overlay_formats.as_slice()),
        });
        self.dmabuf_feedback.send(resource, formats);
    }
}

impl Dispatch<ZwpLinuxDmabufFeedbackV1, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ZwpLinuxDmabufFeedbackV1,
        _: zwp_linux_dmabuf_feedback_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }

    fn destroyed(state: &mut Self, _: ClientId, resource: &ZwpLinuxDmabufFeedbackV1, _: &()) {
        state
            .dmabuf_feedback
            .surfaces
            .retain(|followed| &followed.resource != resource);
    }
}
