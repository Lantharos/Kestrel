use std::time::Duration;

use wayland_protocols::wp::commit_timing::v1::server::{
    wp_commit_timer_v1::{self, WpCommitTimerV1},
    wp_commit_timing_manager_v1::{self, WpCommitTimingManagerV1},
};
use wayland_server::backend::{ClientId, ObjectId};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use crate::state::State;

const NANOS_PER_SECOND: u32 = 1_000_000_000;

impl GlobalDispatch<WpCommitTimingManagerV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<WpCommitTimingManagerV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<WpCommitTimingManagerV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        manager: &WpCommitTimingManagerV1,
        request: wp_commit_timing_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let wp_commit_timing_manager_v1::Request::GetTimer { id, surface } = request else {
            return;
        };
        let Some(known) = state.surfaces.get_mut(&surface.id()) else {
            data_init.init(id, surface.id());
            return;
        };
        if known.timing.timer {
            manager.post_error(
                wp_commit_timing_manager_v1::Error::CommitTimerExists,
                "the surface already has a commit timer",
            );
            return;
        }
        known.timing.timer = true;
        data_init.init(id, surface.id());
    }
}

impl Dispatch<WpCommitTimerV1, ObjectId> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        timer: &WpCommitTimerV1,
        request: wp_commit_timer_v1::Request,
        surface: &ObjectId,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let wp_commit_timer_v1::Request::SetTimestamp {
            tv_sec_hi,
            tv_sec_lo,
            tv_nsec,
        } = request
        else {
            return;
        };
        let Some(surface) = state.surfaces.get_mut(surface) else {
            timer.post_error(
                wp_commit_timer_v1::Error::SurfaceDestroyed,
                "the surface was destroyed",
            );
            return;
        };
        if tv_nsec >= NANOS_PER_SECOND {
            timer.post_error(
                wp_commit_timer_v1::Error::InvalidTimestamp,
                "tv_nsec is a second or more",
            );
            return;
        }
        if surface.pending.timing.target.is_some() {
            timer.post_error(
                wp_commit_timer_v1::Error::TimestampExists,
                "the commit already has a timestamp",
            );
            return;
        }
        let seconds = (u64::from(tv_sec_hi) << 32) | u64::from(tv_sec_lo);
        surface.pending.timing.target = Some(Duration::new(seconds, tv_nsec));
    }

    fn destroyed(state: &mut Self, _: ClientId, _: &WpCommitTimerV1, surface: &ObjectId) {
        if let Some(surface) = state.surfaces.get_mut(surface) {
            surface.timing.timer = false;
        }
    }
}
