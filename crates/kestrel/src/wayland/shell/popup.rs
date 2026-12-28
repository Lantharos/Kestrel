use std::sync::Mutex;

use wayland_protocols::xdg::shell::server::{xdg_popup, xdg_surface, xdg_wm_base};
use wayland_server::backend::ObjectId;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, New, Resource};

use crate::rect::Rect;
use crate::state::State;
use crate::surface::Role;
use crate::windows::{Popup, Positioner};

impl State {
    pub(super) fn create_popup(
        &mut self,
        xdg_surface: &xdg_surface::XdgSurface,
        surface: &ObjectId,
        parent: Option<ObjectId>,
        positioner: Positioner,
        id: New<xdg_popup::XdgPopup>,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let Some(wl_surface) = self.surfaces.get_mut(surface) else {
            xdg_surface.post_error(xdg_wm_base::Error::DefunctSurfaces, "the surface is gone");
            return;
        };
        if wl_surface.role != Role::None && wl_surface.role != Role::Popup
            || self.windows.popup(surface).is_some()
        {
            xdg_surface.post_error(xdg_wm_base::Error::Role, "the surface already has a role");
            return;
        }
        if let Some(parent_id) = &parent {
            let mut current = Some(parent_id.clone());
            let mut depth = 0;
            while let Some(ancestor) = current {
                if ancestor == *surface || depth >= 32 {
                    xdg_surface.post_error(
                        xdg_wm_base::Error::InvalidPopupParent,
                        "invalid popup parent",
                    );
                    return;
                }
                depth += 1;
                current = self
                    .windows
                    .popup(&ancestor)
                    .and_then(|popup| popup.parent.clone());
            }
        }
        if positioner.size == (0, 0) {
            xdg_surface.post_error(
                xdg_wm_base::Error::InvalidPositioner,
                "the positioner has no size",
            );
            return;
        }
        wl_surface.role = Role::Popup;
        let popup = data_init.init(id, surface.clone());
        self.windows.popups.push(Popup {
            surface: surface.clone(),
            xdg_surface: xdg_surface.clone(),
            popup,
            parent,
            positioner,
            placement: Rect::default(),
            pending_placements: Vec::new(),
            geometry: None,
            requested_geometry: None,
            configured: false,
            mapped: false,
            grabbed: false,
            handles_parent_press: false,
            yields: false,
            agent_grab: false,
            shared_grab: false,
            dismissed: false,
        });
    }
}

impl Dispatch<xdg_popup::XdgPopup, ObjectId> for State {
    fn request(
        state: &mut Self,
        client: &Client,
        _: &xdg_popup::XdgPopup,
        request: xdg_popup::Request,
        surface: &ObjectId,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        match request {
            xdg_popup::Request::Grab { seat, serial } => {
                let root = state.windows.root_of(surface);
                let agent_target = state.remote.agent.target.as_ref() == Some(&root);
                let native = seat.data::<crate::wayland::seat::tandem::Agent>().is_some()
                    && !state.seat.settled_on_agent(surface);
                if native
                    || state.seat.borrowed_by_agent(surface)
                    || (agent_target
                        && state
                            .remote
                            .agent
                            .last_input
                            .is_some_and(|last| serial == 0 || last.wrapping_sub(serial) < 1 << 31))
                {
                    if agent_target && let Some(popup) = state.windows.popup_mut(surface) {
                        popup.agent_grab = true;
                        popup.shared_grab = !native;
                    }
                    return;
                }
                if state.lock.locked {
                    return;
                }
                let allowed = state.activation.answers_input(serial, &client.id())
                    || state
                        .seat
                        .keyboard_focus
                        .as_ref()
                        .is_some_and(|focus| focus.same_client_as(surface))
                    || state
                        .seat
                        .pointer_focus
                        .as_ref()
                        .is_some_and(|focus| focus.same_client_as(surface))
                    || state.windows.focused.as_ref() == Some(&root);
                if allowed && let Some(popup) = state.windows.popup_mut(surface) {
                    popup.grabbed = true;
                }
            }
            xdg_popup::Request::Reposition { positioner, token } => {
                let positioner = *positioner
                    .data::<Mutex<Positioner>>()
                    .expect("positioners carry their state")
                    .lock()
                    .expect("positioner locks are never poisoned");
                if let Some(popup) = state.windows.popup_mut(surface) {
                    popup.positioner = positioner;
                    state.configure_popup(surface, Some(token));
                }
            }
            _ => {}
        }
    }

    fn destroyed(
        state: &mut Self,
        _: wayland_server::backend::ClientId,
        _: &xdg_popup::XdgPopup,
        surface: &ObjectId,
    ) {
        state.windows_forget(surface);
    }
}
