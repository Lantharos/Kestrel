use std::collections::HashMap;
use std::os::fd::{AsFd, OwnedFd};

use wayland_client::protocol::wl_buffer;
use wayland_client::{QueueHandle, delegate_noop};
use wayland_protocols::wp::linux_dmabuf::zv1::client::{
    zwp_linux_buffer_params_v1, zwp_linux_dmabuf_v1,
};
use wayland_protocols::wp::linux_drm_syncobj::v1::client::{
    wp_linux_drm_syncobj_manager_v1, wp_linux_drm_syncobj_surface_v1,
    wp_linux_drm_syncobj_timeline_v1,
};

use crate::backend::host::state::HostState as State;

pub(crate) struct Dmabuf {
    pub(crate) size: (u32, u32),
    pub(crate) fourcc: u32,
    pub(crate) modifier: u64,
    pub(crate) planes: Vec<(u32, u32)>,
    pub(crate) fd: OwnedFd,
}

struct Buffer {
    buffer: wl_buffer::WlBuffer,
    timeline: wp_linux_drm_syncobj_timeline_v1::WpLinuxDrmSyncobjTimelineV1,
}

pub(crate) struct Buffers {
    dmabuf: zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
    syncobj: wp_linux_drm_syncobj_manager_v1::WpLinuxDrmSyncobjManagerV1,
    pub(crate) surface_sync: wp_linux_drm_syncobj_surface_v1::WpLinuxDrmSyncobjSurfaceV1,
    buffers: HashMap<u32, Buffer>,
}

impl Buffers {
    pub(crate) fn new(
        dmabuf: zwp_linux_dmabuf_v1::ZwpLinuxDmabufV1,
        syncobj: wp_linux_drm_syncobj_manager_v1::WpLinuxDrmSyncobjManagerV1,
        surface_sync: wp_linux_drm_syncobj_surface_v1::WpLinuxDrmSyncobjSurfaceV1,
    ) -> Self {
        Self {
            dmabuf,
            syncobj,
            surface_sync,
            buffers: HashMap::new(),
        }
    }

    pub(crate) fn add(
        &mut self,
        id: u32,
        image: Dmabuf,
        timeline: OwnedFd,
        qh: &QueueHandle<State>,
    ) {
        let params = self.dmabuf.create_params(qh, ());
        for (plane, &(offset, stride)) in image.planes.iter().enumerate() {
            params.add(
                image.fd.as_fd(),
                plane as u32,
                offset,
                stride,
                (image.modifier >> 32) as u32,
                image.modifier as u32,
            );
        }
        let buffer = params.create_immed(
            image.size.0 as i32,
            image.size.1 as i32,
            image.fourcc,
            zwp_linux_buffer_params_v1::Flags::empty(),
            qh,
            (),
        );
        params.destroy();
        let timeline = self.syncobj.import_timeline(timeline.as_fd(), qh, ());
        self.buffers.insert(id, Buffer { buffer, timeline });
    }

    pub(crate) fn remove(&mut self, id: u32) {
        if let Some(entry) = self.buffers.remove(&id) {
            entry.buffer.destroy();
            entry.timeline.destroy();
        }
    }

    pub(crate) fn attach(&self, id: u32, acquire: u64, release: u64) -> &wl_buffer::WlBuffer {
        let entry = &self.buffers[&id];
        self.surface_sync.set_acquire_point(
            &entry.timeline,
            (acquire >> 32) as u32,
            acquire as u32,
        );
        self.surface_sync.set_release_point(
            &entry.timeline,
            (release >> 32) as u32,
            release as u32,
        );
        &entry.buffer
    }
}

delegate_noop!(State: ignore wl_buffer::WlBuffer);
delegate_noop!(State: wp_linux_drm_syncobj_manager_v1::WpLinuxDrmSyncobjManagerV1);
delegate_noop!(State: wp_linux_drm_syncobj_surface_v1::WpLinuxDrmSyncobjSurfaceV1);
delegate_noop!(State: wp_linux_drm_syncobj_timeline_v1::WpLinuxDrmSyncobjTimelineV1);
