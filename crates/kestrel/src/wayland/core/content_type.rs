use wayland_protocols::wp::content_type::v1::server::{
    wp_content_type_manager_v1::{self, WpContentTypeManagerV1},
    wp_content_type_v1::{self, Type, WpContentTypeV1},
};
use wayland_server::backend::ObjectId;
use wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum,
};

use crate::state::State;
use crate::surface::Shows;

impl GlobalDispatch<WpContentTypeManagerV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<WpContentTypeManagerV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<WpContentTypeManagerV1, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &WpContentTypeManagerV1,
        request: wp_content_type_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let wp_content_type_manager_v1::Request::GetSurfaceContentType { id, surface } = request
        {
            data_init.init(id, surface.id());
        }
    }
}

impl Dispatch<WpContentTypeV1, ObjectId> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &WpContentTypeV1,
        request: wp_content_type_v1::Request,
        surface: &ObjectId,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let shows = match request {
            wp_content_type_v1::Request::SetContentType { content_type } => match content_type {
                WEnum::Value(Type::Game) => Shows::Game,
                WEnum::Value(Type::Photo | Type::Video) => Shows::Media,
                _ => Shows::Unknown,
            },
            wp_content_type_v1::Request::Destroy => Shows::Unknown,
            _ => return,
        };
        if let Some(surface) = state.surfaces.get_mut(surface) {
            surface.pending.shows = Some(shows);
        }
    }
}
