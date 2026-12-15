use wayland_protocols::xdg::xdg_output::zv1::server::{
    zxdg_output_manager_v1::{self, ZxdgOutputManagerV1},
    zxdg_output_v1::{self, ZxdgOutputV1},
};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use crate::output::Output;
use crate::state::State;
use crate::xwayland::x11_scale_for;

const VERSION: u32 = 3;

pub(crate) fn create_global(display: &DisplayHandle) {
    display.create_global::<State, ZxdgOutputManagerV1, ()>(VERSION, ());
}

impl Output {
    pub(super) fn describe_logical(&self, output: &ZxdgOutputV1, x11_scale: i32) {
        let scale = x11_scale_for(output, x11_scale);
        output.logical_position(self.origin.0 * scale, self.origin.1 * scale);
        output.logical_size(self.size.0 * scale, self.size.1 * scale);
        if output.version() < 3 {
            output.done();
        }
    }
}

impl GlobalDispatch<ZxdgOutputManagerV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<ZxdgOutputManagerV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<ZxdgOutputManagerV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &ZxdgOutputManagerV1,
        request: zxdg_output_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let zxdg_output_manager_v1::Request::GetXdgOutput {
            id,
            output: wl_output,
        } = request
        else {
            return;
        };
        let key = *wl_output.data::<u32>().expect("outputs carry their key");
        let resource = data_init.init(id, key);
        let x11_scale = state.xwayland.scale;
        let Some(output) = state.output_mut(key) else {
            return;
        };
        if resource.version() >= 2 {
            resource.name(output.info.name.clone());
            resource.description(format!("{} {}", output.info.make, output.info.model));
        }
        output.describe_logical(&resource, x11_scale);
        if resource.version() >= 3 {
            wl_output.done();
        }
        output.logical.push(resource);
    }
}

impl Dispatch<ZxdgOutputV1, u32> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ZxdgOutputV1,
        _: zxdg_output_v1::Request,
        _: &u32,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }

    fn destroyed(
        state: &mut Self,
        _: wayland_server::backend::ClientId,
        resource: &ZxdgOutputV1,
        key: &u32,
    ) {
        if let Some(output) = state.output_mut(*key) {
            output.logical.retain(|known| known != resource);
        }
    }
}
