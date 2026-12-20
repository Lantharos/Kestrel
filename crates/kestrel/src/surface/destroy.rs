use wayland_server::backend::ObjectId;

use crate::state::State;

impl State {
    pub(crate) fn destroy_surface(&mut self, id: &ObjectId) {
        self.workspaces.dirty |= self.boards.notes.remove(id);
        self.forget_blockers(id);
        self.unlink_subsurface(id);
        self.windows_forget(id);
        self.forget_lock_surface(id);
        self.xwayland_forget_surface(id);
        self.seat_forget(id);
        self.syncobj_surfaces.remove(id);
        let Some(mut surface) = self.surfaces.remove(id) else {
            return;
        };
        surface.timing.discard();
        for child in &surface.stack {
            if let Some(child) = self.surfaces.get_mut(child) {
                child.subsurface = None;
            }
        }
        let last_used = surface.content.map_or(0, |content| {
            self.renderer.textures.get(content.texture).last_used
        });
        if let Some(attached) = surface.attached.take() {
            self.release(attached, last_used);
        }
        if let Some(texture) = surface.content.map(|content| content.texture) {
            self.retire_texture(texture);
        }
        if let Some(texture) = surface.shm_texture {
            self.renderer.textures.remove(texture);
        }
        self.damaged = true;
    }
}
