use std::sync::Mutex;

use wayland_server::WEnum;
use wayland_server::protocol::wl_data_device_manager::DndAction;
use wayland_server::protocol::{
    wl_data_device, wl_data_device_manager, wl_data_offer, wl_data_source,
};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use crate::seat::{Drag, DragSource, Selection};
use crate::state::State;
use crate::surface::Role;
use crate::wayland::strings::add_mime_type;

pub(crate) struct SourceData {
    pub(crate) mime_types: Vec<String>,
    pub(crate) actions: DndAction,
}

pub(crate) struct OfferData {
    pub(crate) source: Selection,
    pub(crate) drag: bool,
    pub(crate) agent: bool,
}

impl GlobalDispatch<wl_data_device_manager::WlDataDeviceManager, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<wl_data_device_manager::WlDataDeviceManager>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<wl_data_device_manager::WlDataDeviceManager, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &wl_data_device_manager::WlDataDeviceManager,
        request: wl_data_device_manager::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            wl_data_device_manager::Request::CreateDataSource { id } => {
                let source = data_init.init(
                    id,
                    Mutex::new(SourceData {
                        mime_types: Vec::new(),
                        actions: DndAction::empty(),
                    }),
                );
                if source.version() < 3
                    && let Some(data) = source.data::<Mutex<SourceData>>()
                {
                    data.lock()
                        .expect("source locks are never poisoned")
                        .actions = DndAction::Copy;
                }
            }
            wl_data_device_manager::Request::GetDataDevice { id, seat } => {
                if seat.data::<super::tandem::Agent>().is_some() {
                    let device = data_init.init(id, super::tandem::Agent);
                    if state.seat.settled_on_agent(&device.id()) {
                        state.introduce_data_device(device);
                        return;
                    }
                    if state.agent_device(&device) {
                        state.offer_clipboard(&device);
                    }
                    state.remote.agent.devices.push(device);
                    return;
                }
                let device = data_init.init(id, ());
                state.introduce_data_device(device);
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_data_source::WlDataSource, Mutex<SourceData>> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &wl_data_source::WlDataSource,
        request: wl_data_source::Request,
        data: &Mutex<SourceData>,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let mut data = data.lock().expect("source locks are never poisoned");
        match request {
            wl_data_source::Request::Offer { mime_type } => {
                add_mime_type(&mut data.mime_types, mime_type);
            }
            wl_data_source::Request::SetActions {
                dnd_actions: WEnum::Value(actions),
            } => data.actions = actions,
            _ => {}
        }
    }

    fn destroyed(
        state: &mut Self,
        _: wayland_server::backend::ClientId,
        source: &wl_data_source::WlDataSource,
        _: &Mutex<SourceData>,
    ) {
        state.drag_source_gone(source);
        if state.remote.agent.selection == Some(Selection::Client(source.clone())) {
            state.set_agent_selection(None);
        }
        if state.seat.selection == Some(Selection::Client(source.clone())) {
            state.set_selection(None);
        }
    }
}

impl Dispatch<wl_data_device::WlDataDevice, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        device: &wl_data_device::WlDataDevice,
        request: wl_data_device::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        state.data_request(device, request);
    }

    fn destroyed(
        state: &mut Self,
        _: wayland_server::backend::ClientId,
        device: &wl_data_device::WlDataDevice,
        _: &(),
    ) {
        state.seat.data_devices.retain(|known| known != device);
    }
}

impl Dispatch<wl_data_offer::WlDataOffer, OfferData> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        offer: &wl_data_offer::WlDataOffer,
        request: wl_data_offer::Request,
        data: &OfferData,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        match request {
            wl_data_offer::Request::Receive { mime_type, fd } => {
                let allowed = if data.agent {
                    !state.lock.locked
                        && (if data.drag {
                            state
                                .remote
                                .agent
                                .drag
                                .as_ref()
                                .and_then(|d| d.target.as_ref())
                                .is_some_and(|t| t.offers.contains(offer))
                        } else {
                            state.remote.agent.selection.as_ref() == Some(&data.source)
                        })
                        && state
                            .remote
                            .agent
                            .target
                            .as_ref()
                            .is_some_and(|w| w.same_client_as(&offer.id()))
                } else {
                    data.drag
                        || (!state.lock.locked
                            && !state.agent_clipboard(&offer.id())
                            && state
                                .seat
                                .keyboard_focus
                                .as_ref()
                                .is_some_and(|focus| focus.same_client_as(&offer.id())))
                };
                if allowed {
                    state.receive_selection(&data.source, mime_type, fd);
                }
            }
            wl_data_offer::Request::Accept { mime_type, .. } if data.drag => {
                state.drag_accepted(offer, mime_type);
            }
            wl_data_offer::Request::SetActions {
                dnd_actions: WEnum::Value(actions),
                preferred_action: WEnum::Value(preferred),
            } if data.drag => state.drag_actions(offer, actions, preferred),
            wl_data_offer::Request::Finish if data.drag => state.finish_drag(offer, true),
            _ => {}
        }
    }

    fn destroyed(
        state: &mut Self,
        _: wayland_server::backend::ClientId,
        offer: &wl_data_offer::WlDataOffer,
        data: &OfferData,
    ) {
        if data.drag {
            state.finish_drag(offer, false);
        }
    }
}

impl State {
    fn introduce_data_device(&mut self, device: wl_data_device::WlDataDevice) {
        if let Some(focus) = self.seat.keyboard_focus.clone()
            && !self.seat.borrowed_by_agent(&focus)
            && focus.same_client_as(&device.id())
        {
            self.offer_clipboard(&device);
        }
        self.seat.data_devices.push(device);
    }

    fn data_request(
        &mut self,
        device: &wl_data_device::WlDataDevice,
        request: wl_data_device::Request,
    ) {
        if self.seat.borrowed_by_agent(&device.id())
            || (self.agent_clipboard(&device.id())
                && matches!(request, wl_data_device::Request::SetSelection { .. }))
        {
            self.agent_data_request(device, request);
            return;
        }
        match request {
            wl_data_device::Request::StartDrag {
                source,
                origin,
                icon,
                serial,
            } => {
                let icon = icon.and_then(|icon| {
                    let surface = self.surfaces.get_mut(&icon.id())?;
                    if !matches!(surface.role, Role::None | Role::DragIcon) {
                        device.post_error(wl_data_device::Error::Role, "the icon has a role");
                        return None;
                    }
                    surface.role = Role::DragIcon;
                    Some(icon.id())
                });
                self.start_drag(device, source, origin.id(), icon, serial);
            }
            wl_data_device::Request::SetSelection { source, .. } => {
                let focused = !self.seat.borrowed_by_agent(&device.id())
                    && self
                        .seat
                        .keyboard_focus
                        .as_ref()
                        .is_some_and(|focus| focus.same_client_as(&device.id()));
                if !focused {
                    if let Some(source) = source {
                        source.cancelled();
                    }
                    return;
                }
                self.set_selection(source.map(Selection::Client));
            }
            _ => {}
        }
    }

    fn agent_data_request(
        &mut self,
        device: &wl_data_device::WlDataDevice,
        request: wl_data_device::Request,
    ) {
        match request {
            wl_data_device::Request::StartDrag {
                source,
                origin,
                serial,
                ..
            } if self.agent_device(device)
                && self.remote.agent.press == Some(serial)
                && self.remote.agent.pointer.as_ref() == Some(&origin.id()) =>
            {
                self.cancel_agent_drag();
                self.remote.agent.drag = Some(Drag::new(
                    source.map(DragSource::Client),
                    origin.id(),
                    (0.0, 0.0),
                ));
            }
            wl_data_device::Request::SetSelection { source, .. } if self.agent_device(device) => {
                self.set_agent_selection(source.map(Selection::Client))
            }
            wl_data_device::Request::SetSelection {
                source: Some(source),
                ..
            }
            | wl_data_device::Request::StartDrag {
                source: Some(source),
                ..
            } => source.cancelled(),
            _ => {}
        }
    }
}

impl Dispatch<wl_data_device::WlDataDevice, super::tandem::Agent> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        device: &wl_data_device::WlDataDevice,
        request: wl_data_device::Request,
        _: &super::tandem::Agent,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if state.seat.settled_on_agent(&device.id()) {
            state.data_request(device, request);
        } else {
            state.agent_data_request(device, request);
        }
    }
    fn destroyed(
        state: &mut Self,
        _: wayland_server::backend::ClientId,
        device: &wl_data_device::WlDataDevice,
        _: &super::tandem::Agent,
    ) {
        state.remote.agent.devices.retain(|d| d != device);
        state.seat.data_devices.retain(|d| d != device);
    }
}
