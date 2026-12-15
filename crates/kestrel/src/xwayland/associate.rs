use wayland_server::backend::ObjectId;

use crate::state::State;
use crate::surface::Role;
use crate::windows::{Shell, Unmanaged, Window};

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
        if x11.override_redirect {
            self.set_role(&surface, Role::Unmanaged);
            self.windows.unmanaged.push(Unmanaged {
                surface,
                position: (geometry.x0, geometry.y0),
            });
            self.damaged = true;
            return;
        }
        let properties = &x11.properties;
        let inner = properties.inner(geometry);
        let mut window = Window::new(surface.clone(), Shell::X11(id), identifier);
        window.configured = true;
        window.geometry = properties.geometry(geometry);
        window.size = (inner.width(), inner.height());
        window.min_size = properties.min_size;
        window.max_size = properties.max_size;
        window.requested = properties.positioned.then_some((inner.x0, inner.y0));
        window.decorated = decorations && properties.framed();
        window.listing.title = properties.title.clone();
        window.pid = properties.pid;
        let class = properties.class.clone();
        let (maximized, fullscreen) = (x11.wants_maximized, x11.wants_fullscreen);
        self.set_role(&surface, Role::Toplevel);
        self.windows.stack.insert(0, window);
        self.describe_window(&surface, None, Some(class));
        if maximized {
            self.set_maximized(&surface, true);
        }
        if fullscreen {
            self.set_fullscreen(&surface, true);
        }
        if self
            .surfaces
            .get(&surface)
            .is_some_and(|surface| surface.content.is_some())
        {
            self.toplevel_committed(&surface);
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
