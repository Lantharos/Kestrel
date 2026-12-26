use std::sync::Arc;

use wayland_protocols::wp::linux_drm_syncobj::v1::server::{
    wp_linux_drm_syncobj_manager_v1, wp_linux_drm_syncobj_surface_v1,
    wp_linux_drm_syncobj_timeline_v1,
};
use wayland_server::backend::ObjectId;
use wayland_server::protocol::wl_surface::WlSurface;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use crate::gpu::Timeline;
use crate::state::State;
use crate::surface::{BufferData, SyncPoint};

use wp_linux_drm_syncobj_surface_v1::{Error as SurfaceError, WpLinuxDrmSyncobjSurfaceV1};

impl GlobalDispatch<wp_linux_drm_syncobj_manager_v1::WpLinuxDrmSyncobjManagerV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<wp_linux_drm_syncobj_manager_v1::WpLinuxDrmSyncobjManagerV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<wp_linux_drm_syncobj_manager_v1::WpLinuxDrmSyncobjManagerV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        manager: &wp_linux_drm_syncobj_manager_v1::WpLinuxDrmSyncobjManagerV1,
        request: wp_linux_drm_syncobj_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        use wp_linux_drm_syncobj_manager_v1::{Error, Request};
        match request {
            Request::GetSurface { id, surface } => {
                if state.syncobj_surfaces.contains_key(&surface.id()) {
                    manager.post_error(
                        Error::SurfaceExists,
                        "the surface already has a syncobj surface",
                    );
                    return;
                }
                let sync = data_init.init(id, surface.id());
                state.syncobj_surfaces.insert(surface.id(), sync);
            }
            Request::ImportTimeline { id, fd } => {
                match Timeline::import(
                    &state.renderer.gpu().render_node,
                    std::os::fd::AsFd::as_fd(&fd),
                ) {
                    Ok(timeline) => {
                        data_init.init(id, Arc::new(timeline));
                    }
                    Err(error) => manager.post_error(Error::InvalidTimeline, error.to_string()),
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<wp_linux_drm_syncobj_timeline_v1::WpLinuxDrmSyncobjTimelineV1, Arc<Timeline>>
    for State
{
    fn request(
        _: &mut Self,
        _: &Client,
        _: &wp_linux_drm_syncobj_timeline_v1::WpLinuxDrmSyncobjTimelineV1,
        _: wp_linux_drm_syncobj_timeline_v1::Request,
        _: &Arc<Timeline>,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
}

impl Dispatch<WpLinuxDrmSyncobjSurfaceV1, ObjectId> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        resource: &WpLinuxDrmSyncobjSurfaceV1,
        request: wp_linux_drm_syncobj_surface_v1::Request,
        surface: &ObjectId,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        use wp_linux_drm_syncobj_surface_v1::Request;
        let Some(surface) = state.surfaces.get_mut(surface) else {
            resource.post_error(SurfaceError::NoSurface, "the surface is gone");
            return;
        };
        let point = |timeline: &wp_linux_drm_syncobj_timeline_v1::WpLinuxDrmSyncobjTimelineV1,
                     hi: u32,
                     lo: u32| {
            timeline.data::<Arc<Timeline>>().map(|timeline| SyncPoint {
                timeline: timeline.clone(),
                point: (u64::from(hi) << 32) | u64::from(lo),
            })
        };
        match request {
            Request::SetAcquirePoint {
                timeline,
                point_hi,
                point_lo,
            } => surface.pending.acquire = point(&timeline, point_hi, point_lo),
            Request::SetReleasePoint {
                timeline,
                point_hi,
                point_lo,
            } => surface.pending.release = point(&timeline, point_hi, point_lo),
            _ => {}
        }
    }

    fn destroyed(
        state: &mut Self,
        _: wayland_server::backend::ClientId,
        _: &WpLinuxDrmSyncobjSurfaceV1,
        surface: &ObjectId,
    ) {
        state.syncobj_surfaces.remove(surface);
    }
}

impl State {
    pub(crate) fn validate_sync(&mut self, resource: &WlSurface) -> bool {
        let id = resource.id();
        let Some(sync) = self.syncobj_surfaces.get(&id) else {
            return true;
        };
        let Some(surface) = self.surfaces.get_mut(&id) else {
            return true;
        };
        let pending = &mut surface.pending;
        let failure = match &pending.buffer {
            Some(Some(buffer)) => {
                if matches!(buffer.data::<BufferData>(), Some(BufferData::Shm(_))) {
                    Some((
                        SurfaceError::UnsupportedBuffer,
                        "shm buffers carry no sync points",
                    ))
                } else if pending.acquire.is_none() {
                    Some((
                        SurfaceError::NoAcquirePoint,
                        "the buffer has no acquire point",
                    ))
                } else if pending.release.is_none() {
                    Some((
                        SurfaceError::NoReleasePoint,
                        "the buffer has no release point",
                    ))
                } else {
                    None
                }
            }
            _ if pending.acquire.is_some() || pending.release.is_some() => {
                Some((SurfaceError::NoBuffer, "sync points need a buffer"))
            }
            _ => None,
        };
        if let Some((error, message)) = failure {
            sync.post_error(error, message);
            return false;
        }
        true
    }
}
