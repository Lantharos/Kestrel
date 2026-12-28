use wayland_server::backend::{ClientId, ObjectId};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use kestrel_protocols::window_preview::server::{
    kestrel_window_preview_manager_v1::{self, KestrelWindowPreviewManagerV1},
    kestrel_window_preview_v1::{self, KestrelWindowPreviewV1},
};

use crate::rect::Rect;
use crate::state::State;
use crate::surface::{PreviewChange, Role, WindowPreview};
use crate::wayland::unconfined;

impl GlobalDispatch<KestrelWindowPreviewManagerV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<KestrelWindowPreviewManagerV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }

    fn can_view(client: Client, _: &()) -> bool {
        unconfined(&client)
    }
}

impl Dispatch<KestrelWindowPreviewManagerV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        manager: &KestrelWindowPreviewManagerV1,
        request: kestrel_window_preview_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let kestrel_window_preview_manager_v1::Request::GetPreview {
            id,
            surface,
            toplevel,
        } = request
        else {
            return;
        };
        let host = surface.id();
        let preview = data_init.init(id, host.clone());
        if !state.shows_previews(&host) {
            manager.post_error(
                kestrel_window_preview_manager_v1::Error::NotLayer,
                "window previews are shown only in layer-shell surfaces and their popups",
            );
            return;
        }
        let Some(known) = state.surfaces.get_mut(&host) else {
            return;
        };
        let window = toplevel.data::<ObjectId>().cloned();
        known
            .window_previews
            .push(WindowPreview::new(preview.id(), window));
    }
}

impl State {
    fn shows_previews(&self, host: &ObjectId) -> bool {
        let role_of = |id: &ObjectId| self.surfaces.get(id).map(|surface| surface.role);
        match role_of(host) {
            Some(Role::Layer) => true,
            Some(Role::Popup) => role_of(&self.windows.root_of(host)) == Some(Role::Layer),
            _ => false,
        }
    }
}

impl Dispatch<KestrelWindowPreviewV1, ObjectId> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        preview: &KestrelWindowPreviewV1,
        request: kestrel_window_preview_v1::Request,
        host: &ObjectId,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let change = match request {
            kestrel_window_preview_v1::Request::SetArea {
                x,
                y,
                width,
                height,
            } => PreviewChange::Area(Rect::new(x, y, width.max(0), height.max(0))),
            kestrel_window_preview_v1::Request::SetClip {
                x,
                y,
                width,
                height,
            } => PreviewChange::Clip(Rect::new(x, y, width.max(0), height.max(0))),
            kestrel_window_preview_v1::Request::SetOpacity { opacity } => {
                PreviewChange::Opacity(opacity.clamp(0.0, 1.0) as f32)
            }
            kestrel_window_preview_v1::Request::Raise => PreviewChange::Raised,
            _ => return,
        };
        if let Some(known) = state.surfaces.get_mut(host) {
            known.pending.window_previews.push((preview.id(), change));
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, preview: &KestrelWindowPreviewV1, host: &ObjectId) {
        if let Some(known) = state.surfaces.get_mut(host) {
            known
                .pending
                .window_previews
                .push((preview.id(), PreviewChange::Gone));
        }
    }
}
