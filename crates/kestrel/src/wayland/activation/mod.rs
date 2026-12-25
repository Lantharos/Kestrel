mod process;

use std::sync::Mutex;

use wayland_protocols::xdg::activation::v1::server::{
    xdg_activation_token_v1::{self, XdgActivationTokenV1},
    xdg_activation_v1::{self, XdgActivationV1},
};
use wayland_server::backend::ObjectId;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use crate::state::State;
use crate::wayland::strings::{LONGEST_NAME, shortened};
use crate::wayland::unconfined;

#[derive(Default)]
pub(crate) struct TokenRequest {
    serial: Option<u32>,
    app_id: Option<String>,
    committed: bool,
}

pub(crate) fn create_globals(display: &DisplayHandle) {
    display.create_global::<State, XdgActivationV1, ()>(1, ());
    process::create_global(display);
}

impl GlobalDispatch<XdgActivationV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<XdgActivationV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<XdgActivationV1, ()> for State {
    fn request(
        state: &mut Self,
        client: &Client,
        _: &XdgActivationV1,
        request: xdg_activation_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            xdg_activation_v1::Request::GetActivationToken { id } => {
                data_init.init(id, Mutex::new(TokenRequest::default()));
            }
            xdg_activation_v1::Request::Activate { token, surface } => {
                let surface: ObjectId = surface.id();
                state.activate_with_token(&token, &surface, unconfined(client));
            }
            _ => {}
        }
    }
}

impl Dispatch<XdgActivationTokenV1, Mutex<TokenRequest>> for State {
    fn request(
        state: &mut Self,
        client: &Client,
        resource: &XdgActivationTokenV1,
        request: xdg_activation_token_v1::Request,
        data: &Mutex<TokenRequest>,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let mut data = data.lock().expect("token locks are never poisoned");
        match request {
            xdg_activation_token_v1::Request::SetSerial { serial, .. } => {
                data.serial = Some(serial);
            }
            xdg_activation_token_v1::Request::SetAppId { app_id } => {
                data.app_id = Some(shortened(app_id, LONGEST_NAME));
            }
            xdg_activation_token_v1::Request::Commit => {
                if std::mem::replace(&mut data.committed, true) {
                    resource.post_error(
                        xdg_activation_token_v1::Error::AlreadyUsed,
                        "the token was already committed",
                    );
                    return;
                }
                let serial = data.serial.map(|serial| (serial, client.id()));
                let token = state.activation.make_token(serial);
                if let Some(app_id) = data.app_id.take() {
                    state.launch_started(token.clone(), &app_id);
                }
                resource.done(token);
            }
            _ => {}
        }
    }
}
