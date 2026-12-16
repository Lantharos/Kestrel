use kestrel_protocols::screen_sharing::server::{
    kestrel_screen_share_v1::{self, KestrelScreenShareV1},
    kestrel_screen_sharing_v1::{self, KestrelScreenSharingV1},
};
use wayland_server::backend::ClientId;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use crate::state::State;
use crate::wayland::capture::may_capture;
use crate::wayland::unconfined;

#[derive(Default)]
pub(crate) struct ScreenSharing {
    watchers: Vec<KestrelScreenSharingV1>,
    shares: usize,
}

impl ScreenSharing {
    fn active(&self) -> u32 {
        u32::from(self.shares > 0)
    }

    fn change(&mut self, by: isize) {
        let before = self.active();
        self.shares = self.shares.saturating_add_signed(by);
        if self.active() != before {
            for watcher in &self.watchers {
                watcher.sharing(self.active());
            }
        }
    }
}

impl GlobalDispatch<KestrelScreenSharingV1, ()> for State {
    fn bind(
        state: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<KestrelScreenSharingV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        let watcher = data_init.init(resource, ());
        watcher.sharing(state.screen_sharing.active());
        state.screen_sharing.watchers.push(watcher);
    }

    fn can_view(client: Client, _: &()) -> bool {
        unconfined(&client)
    }
}

impl Dispatch<KestrelScreenSharingV1, ()> for State {
    fn request(
        state: &mut Self,
        client: &Client,
        resource: &KestrelScreenSharingV1,
        request: kestrel_screen_sharing_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let kestrel_screen_sharing_v1::Request::Share { id } = request else {
            return;
        };
        if !may_capture(client) {
            resource.post_error(
                kestrel_screen_sharing_v1::Error::NotAllowed,
                "only the screen capture program may share the screen",
            );
            return;
        }
        data_init.init(id, ());
        state.screen_sharing.change(1);
    }

    fn destroyed(state: &mut Self, _: ClientId, resource: &KestrelScreenSharingV1, _: &()) {
        state
            .screen_sharing
            .watchers
            .retain(|watcher| watcher != resource);
    }
}

impl Dispatch<KestrelScreenShareV1, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &KestrelScreenShareV1,
        _: kestrel_screen_share_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }

    fn destroyed(state: &mut Self, _: ClientId, _: &KestrelScreenShareV1, _: &()) {
        state.screen_sharing.change(-1);
    }
}
