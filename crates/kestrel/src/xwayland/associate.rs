use wayland_server::backend::ObjectId;

use crate::state::State;
use crate::surface::{Role, RoleChange};
use crate::windows::{Shell, Unmanaged, Window};
use crate::xwayland::wm::Wants;

impl State {
    pub(crate) fn associate(&mut self, id: u32) {
        let identifier = format!("kestrel-{}", self.next_serial());
        let decorations = self.decoration_managers > 0;
        let Some(wm) = self.xwayland.wm.as_mut() else {
            return;
        };
        let Some(x11) = wm.windows.get_mut(&id) else {
            return;
        };
        let Some(surface) = x11
            .serial
            .and_then(|serial| self.xwayland.committed_serials.remove(&serial))
        else {
            return;
        };
        x11.surface = Some(surface.clone());
        let geometry = x11.geometry;
        let scale = self.xwayland.scale;
        let space = wm.space(id, scale);
        if let Some(known) = self.surfaces.get_mut(&surface) {
            known.upscaled = space.density != scale;
            known.scale = space.density;
        }
        let x11 = &wm.windows[&id];
        if x11.override_redirect {
            let position = wm.unmanaged_position(id, geometry, scale);
            let drag_icon = wm.is_drag_icon(id);
            self.set_role(&surface, Role::Unmanaged);
            self.windows.unmanaged.push(Unmanaged {
                surface,
                position,
                drag_icon,
            });
            self.damaged = true;
            return;
        }
        let properties = &x11.properties;
        let logical = properties.logical(geometry, space);
        let inner = logical.inner;
        let mut window = Window::new(surface.clone(), Shell::X11(id), identifier);
        window.configured = true;
        window.geometry = logical.geometry;
        window.size = (inner.width(), inner.height());
        window.min_size = logical.min_size;
        window.grid.increment = logical.increment;
        window.grid.base = logical.base;
        window.max_size = logical.max_size;
        window.requested = properties.positioned.then_some((inner.x0, inner.y0));
        window.decorated = decorations && properties.framed();
        window.listing.title = properties.title.clone();
        window.pid = wm.process_of(id).map(|process| process.pid);
        window.launched = wm.inputs_of(id);
        window.x11_dialog = properties.dialog;
        window.x11_utility = properties.utility;
        window.modal = x11.wants.modal;
        let startup = properties.startup.clone();
        let transient_for = properties.transient_for;
        let class = properties.class.clone();
        let wants = x11.wants;
        self.set_role(&surface, Role::Toplevel);
        self.windows.stack.insert(0, window);
        let parent = transient_for.and_then(|parent| self.x11_surface(parent));
        self.set_parent(&surface, parent);
        self.adopt_x11_dialogs(id, &surface);
        self.describe_window(&surface, None, Some(class));
        if let Some(token) = startup {
            self.activate_with_token(&token, &surface, false);
        }
        self.set_always_on_top(&surface, wants.above);
        if wants.fullscreen || (crate::confinement::kiosk() && !self.opens_as_dialog(&surface)) {
            self.set_fullscreen(&surface, true, None);
        }
        if self
            .surfaces
            .get(&surface)
            .is_some_and(|surface| surface.content.is_some())
        {
            self.toplevel_committed(&surface, RoleChange::default());
        }
    }

    fn adopt_x11_dialogs(&mut self, id: u32, parent: &ObjectId) {
        let Some(wm) = &self.xwayland.wm else {
            return;
        };
        let dialogs: Vec<_> = wm
            .windows
            .values()
            .filter(|window| window.properties.transient_for == Some(id))
            .filter_map(|window| window.surface.clone())
            .collect();
        for dialog in dialogs {
            self.set_parent(&dialog, Some(parent.clone()));
        }
    }

    pub(crate) fn dissociate(&mut self, id: u32) {
        let Some(wm) = self.xwayland.wm.as_mut() else {
            return;
        };
        let Some(x11) = wm.windows.get_mut(&id) else {
            return;
        };
        x11.serial = None;
        x11.wants = Wants::default();
        x11.net_state.clear();
        let surface = x11.surface.take();
        if !x11.override_redirect {
            wm.withdraw(id);
        }
        if let Some(surface) = surface {
            self.windows_forget(&surface);
            self.set_role(&surface, Role::Xwayland);
        }
    }

    fn set_role(&mut self, surface: &ObjectId, role: Role) {
        if let Some(surface) = self.surfaces.get_mut(surface) {
            surface.role = role;
        }
    }
}
