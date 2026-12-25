use wayland_protocols::xdg::shell::server::xdg_toplevel::{self, WmCapabilities};
use wayland_protocols::xdg::shell::server::{xdg_surface, xdg_wm_base};
use wayland_server::backend::ObjectId;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, New, Resource};

use crate::state::State;
use crate::surface::Role;
use crate::wayland::shell::raw;
use crate::windows::{Class, Shell, Window};

const CAPABILITIES: &[WmCapabilities] = &[
    WmCapabilities::WindowMenu,
    WmCapabilities::Maximize,
    WmCapabilities::Fullscreen,
    WmCapabilities::Minimize,
];
const KIOSK_CAPABILITIES: &[WmCapabilities] =
    &[WmCapabilities::Maximize, WmCapabilities::Fullscreen];

impl State {
    pub(super) fn create_toplevel(
        &mut self,
        xdg_surface: &xdg_surface::XdgSurface,
        surface: &ObjectId,
        id: New<xdg_toplevel::XdgToplevel>,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let Some(wl_surface) = self.surfaces.get_mut(surface) else {
            xdg_surface.post_error(xdg_wm_base::Error::DefunctSurfaces, "the surface is gone");
            return;
        };
        if wl_surface.role != Role::None && wl_surface.role != Role::Toplevel
            || self.windows.window(surface).is_some()
        {
            xdg_surface.post_error(xdg_wm_base::Error::Role, "the surface already has a role");
            return;
        }
        wl_surface.role = Role::Toplevel;
        let toplevel = data_init.init(id, surface.clone());
        if toplevel.version() >= 5 {
            let capabilities = if crate::confinement::kiosk() {
                KIOSK_CAPABILITIES
            } else {
                CAPABILITIES
            };
            toplevel.wm_capabilities(
                capabilities
                    .iter()
                    .flat_map(|&capability| u32::from(capability).to_ne_bytes())
                    .collect(),
            );
        }
        let identifier = format!("kestrel-{}", self.next_serial());
        let pid = toplevel
            .client()
            .and_then(|client| client.get_credentials(&self.display).ok())
            .map(|credentials| credentials.pid);
        let mut window = Window::new(
            surface.clone(),
            Shell::Xdg {
                xdg_surface: xdg_surface.clone(),
                toplevel,
            },
            identifier,
        );
        window.pid = pid;
        self.windows.stack.insert(0, window);
        self.describe_window(surface, None, Some(Class::default()));
    }

    fn pointer_grab_allowed(&self, surface: &ObjectId) -> bool {
        let pointer = self.seat.buttons > 0
            && self.seat.pointer_focus.as_ref().is_some_and(|focus| {
                self.windows.root_of(focus) == *surface || focus.same_client_as(surface)
            });
        pointer || self.tool_grab_allowed(surface)
    }
}

impl Dispatch<xdg_toplevel::XdgToplevel, ObjectId> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &xdg_toplevel::XdgToplevel,
        request: xdg_toplevel::Request,
        surface: &ObjectId,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        match request {
            xdg_toplevel::Request::Move { serial, .. } => {
                if !state.grab_touch(surface, surface, serial, None)
                    && state.pointer_grab_allowed(surface)
                {
                    state.start_move(surface);
                }
            }
            xdg_toplevel::Request::Resize { edges, serial, .. } => {
                let edges = raw(edges);
                if !state.grab_touch(surface, surface, serial, Some(edges))
                    && state.pointer_grab_allowed(surface)
                {
                    state.start_resize(surface, edges);
                }
            }
            xdg_toplevel::Request::SetMaxSize { width, height } => {
                if let Some(window) = state.windows.window_mut(surface) {
                    window.max_size = (width, height);
                    state.workspaces.dirty = true;
                }
            }
            xdg_toplevel::Request::SetMinSize { width, height } => {
                if let Some(window) = state.windows.window_mut(surface) {
                    window.min_size = (width, height);
                    state.workspaces.dirty = true;
                }
            }
            xdg_toplevel::Request::SetTitle { title } => {
                state.describe_window(surface, Some(title), None)
            }
            xdg_toplevel::Request::SetAppId { app_id } => {
                state.describe_window(surface, None, Some(Class::of(app_id)))
            }
            xdg_toplevel::Request::SetParent { parent } => {
                let parent = parent.and_then(|parent| parent.data::<ObjectId>().cloned());
                state.set_parent(surface, parent);
            }
            xdg_toplevel::Request::SetMinimized => state.minimize_window(surface),
            xdg_toplevel::Request::SetMaximized => state.set_maximized(surface, true),
            xdg_toplevel::Request::UnsetMaximized => state.set_maximized(surface, false),
            xdg_toplevel::Request::SetFullscreen { output } => state.set_fullscreen(
                surface,
                true,
                output
                    .as_ref()
                    .and_then(|output| output.data::<u32>().copied()),
            ),
            xdg_toplevel::Request::UnsetFullscreen => state.set_fullscreen(surface, false, None),
            xdg_toplevel::Request::ShowWindowMenu { x, y, .. } => {
                state.show_window_menu(surface, (x, y))
            }
            _ => {}
        }
    }

    fn destroyed(
        state: &mut Self,
        _: wayland_server::backend::ClientId,
        _: &xdg_toplevel::XdgToplevel,
        surface: &ObjectId,
    ) {
        state.windows_forget(surface);
    }
}
