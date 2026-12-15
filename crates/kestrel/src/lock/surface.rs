use wayland_protocols::ext::session_lock::v1::server::ext_session_lock_surface_v1::{
    Error, ExtSessionLockSurfaceV1,
};
use wayland_server::Resource;
use wayland_server::backend::ObjectId;

use crate::state::State;

pub(crate) struct LockSurface {
    pub(crate) surface: ObjectId,
    pub(crate) resource: ExtSessionLockSurfaceV1,
    pub(crate) output: Option<u32>,
    pub(crate) configures: Vec<(u32, (i32, i32))>,
    pub(crate) acked: Option<(i32, i32)>,
    pub(crate) mapped: bool,
}

impl LockSurface {
    fn sent_size(&self) -> Option<(i32, i32)> {
        self.configures.last().map(|&(_, size)| size).or(self.acked)
    }
}

impl State {
    pub(crate) fn configure_lock_surfaces(&mut self) {
        let sizes: Vec<(ObjectId, (i32, i32))> = self
            .lock
            .surfaces
            .iter()
            .filter_map(|surface| {
                let rect = self.output(surface.output?)?.rect();
                let size = (rect.width(), rect.height());
                (surface.sent_size() != Some(size)).then(|| (surface.surface.clone(), size))
            })
            .collect();
        for (id, size) in sizes {
            let serial = self.next_serial();
            if let Some(surface) = self.lock.surface_mut(&id) {
                surface
                    .resource
                    .configure(serial, size.0 as u32, size.1 as u32);
                surface.configures.push((serial, size));
            }
        }
    }

    pub(crate) fn ack_lock_configure(&mut self, id: &ObjectId, serial: u32) {
        let Some(surface) = self.lock.surface_mut(id) else {
            return;
        };
        let Some(index) = surface
            .configures
            .iter()
            .position(|&(sent, _)| sent == serial)
        else {
            surface.resource.post_error(
                Error::InvalidSerial,
                "no configure was sent with this serial",
            );
            return;
        };
        surface.acked = Some(surface.configures[index].1);
        surface.configures.drain(..=index);
    }

    pub(crate) fn lock_surface_committed(&mut self, id: &ObjectId) {
        let size = self.surfaces.get(id).and_then(|surface| surface.size());
        let Some(surface) = self.lock.surface_mut(id) else {
            return;
        };
        let Some(acked) = surface.acked else {
            if size.is_some() {
                surface.resource.post_error(
                    Error::CommitBeforeFirstAck,
                    "a buffer was committed before the first configure was acked",
                );
            }
            return;
        };
        match size {
            None if surface.mapped => {
                surface
                    .resource
                    .post_error(Error::NullBuffer, "lock surfaces always show a buffer");
                return;
            }
            Some(size) if size != acked => {
                surface.resource.post_error(
                    Error::DimensionsMismatch,
                    "the buffer is not the size that was configured",
                );
                return;
            }
            _ => {}
        }
        let mapped = size.is_some();
        let newly = mapped && !surface.mapped;
        surface.mapped = mapped;
        self.damaged = true;
        if newly {
            self.refocus();
        }
    }
}
