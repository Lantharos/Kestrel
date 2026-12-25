mod configuration;
mod hold;
mod trial;

use kestrel_protocols::display_hold::server::kestrel_display_hold_manager_v1::KestrelDisplayHoldManagerV1;
use wayland_protocols_wlr::output_management::v1::server::{
    zwlr_output_head_v1::{self, AdaptiveSyncState, ZwlrOutputHeadV1},
    zwlr_output_manager_v1::{self, ZwlrOutputManagerV1},
    zwlr_output_mode_v1::{self, ZwlrOutputModeV1},
};
use wayland_server::backend::ClientId;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

pub(crate) use hold::Hold;
pub(crate) use trial::Trials;

use crate::backend::{DisplayMode, OutputInfo};
use crate::output::Output;
use crate::state::State;
use crate::wayland::unconfined;

const VERSION: u32 = 4;

pub(crate) struct DisplayManager {
    resource: ZwlrOutputManagerV1,
    heads: Vec<ZwlrOutputHeadV1>,
    modes: Vec<ZwlrOutputModeV1>,
}

pub(crate) fn create_global(display: &DisplayHandle) {
    display.create_global::<State, ZwlrOutputManagerV1, ()>(VERSION, ());
    display.create_global::<State, KestrelDisplayHoldManagerV1, ()>(1, ());
}

impl State {
    pub(crate) fn displays_changed(&mut self) {
        self.map_screens();
        self.display_serial = self.display_serial.wrapping_add(1);
        for index in 0..self.display_managers.len() {
            let manager = &mut self.display_managers[index];
            for mode in manager.modes.drain(..) {
                mode.finished();
            }
            for head in manager.heads.drain(..) {
                head.finished();
            }
            self.announce(index);
        }
    }

    fn announce(&mut self, index: usize) {
        let primary = self.main_output().map(Output::key);
        let manager = &mut self.display_managers[index];
        let Some(client) = manager.resource.client() else {
            return;
        };
        let heads = self
            .outputs
            .iter()
            .filter(|o| Some(o.key()) == primary)
            .chain(self.outputs.iter().filter(|o| Some(o.key()) != primary))
            .map(|output| (&output.info, Some(output)))
            .chain(self.disabled_outputs.iter().map(|info| (info, None)));
        for (info, output) in heads {
            if let Some((head, modes)) =
                advertise(&self.display, &client, &manager.resource, info, output)
            {
                manager.heads.push(head);
                manager.modes.extend(modes);
            }
        }
        manager.resource.done(self.display_serial);
    }
}

fn advertise(
    display: &DisplayHandle,
    client: &Client,
    manager: &ZwlrOutputManagerV1,
    info: &OutputInfo,
    output: Option<&Output>,
) -> Option<(ZwlrOutputHeadV1, Vec<ZwlrOutputModeV1>)> {
    let version = manager.version();
    let head = client
        .create_resource::<ZwlrOutputHeadV1, u32, State>(display, version, info.key)
        .ok()?;
    manager.head(&head);
    head.name(info.name.clone());
    head.description(format!("{} {} ({})", info.make, info.model, info.name));
    if info.physical_mm.0 > 0 && info.physical_mm.1 > 0 {
        head.physical_size(info.physical_mm.0, info.physical_mm.1);
    }
    head.enabled(output.is_some().into());
    let mut modes = Vec::with_capacity(info.modes.len());
    for &mode in &info.modes {
        let Ok(resource) = client.create_resource::<ZwlrOutputModeV1, (u32, DisplayMode), State>(
            display,
            version,
            (info.key, mode),
        ) else {
            continue;
        };
        head.mode(&resource);
        resource.size(mode.size.0 as i32, mode.size.1 as i32);
        resource.refresh(mode.refresh as i32);
        if mode == info.preferred {
            resource.preferred();
        }
        if output.is_some_and(|output| output.mode() == mode) {
            head.current_mode(&resource);
        }
        modes.push(resource);
    }
    if let Some(output) = output {
        head.position(output.origin.0, output.origin.1);
        head.transform(output.transform);
        head.scale(output.scale);
    }
    if version >= 2 {
        head.make(info.make.clone());
        head.model(info.model.clone());
        if !info.serial.is_empty() {
            head.serial_number(info.serial.clone());
        }
    }
    if version >= 4
        && info.vrr_capable
        && let Some(output) = output
    {
        head.adaptive_sync(if output.adaptive_sync {
            AdaptiveSyncState::Enabled
        } else {
            AdaptiveSyncState::Disabled
        });
    }
    Some((head, modes))
}

impl GlobalDispatch<ZwlrOutputManagerV1, ()> for State {
    fn bind(
        state: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<ZwlrOutputManagerV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        state.display_managers.push(DisplayManager {
            resource: data_init.init(resource, ()),
            heads: Vec::new(),
            modes: Vec::new(),
        });
        state.announce(state.display_managers.len() - 1);
    }

    fn can_view(client: Client, _: &()) -> bool {
        unconfined(&client)
    }
}

impl Dispatch<ZwlrOutputManagerV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        manager: &ZwlrOutputManagerV1,
        request: zwlr_output_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            zwlr_output_manager_v1::Request::CreateConfiguration { id, serial } => {
                data_init.init(id, configuration::Configuration::new(serial));
            }
            zwlr_output_manager_v1::Request::Stop => {
                state
                    .display_managers
                    .retain(|known| &known.resource != manager);
                manager.finished();
            }
            _ => {}
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, manager: &ZwlrOutputManagerV1, _: &()) {
        state
            .display_managers
            .retain(|known| &known.resource != manager);
    }
}

impl Dispatch<ZwlrOutputHeadV1, u32> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ZwlrOutputHeadV1,
        _: zwlr_output_head_v1::Request,
        _: &u32,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
}

impl Dispatch<ZwlrOutputModeV1, (u32, DisplayMode)> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ZwlrOutputModeV1,
        _: zwlr_output_mode_v1::Request,
        _: &(u32, DisplayMode),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
}
