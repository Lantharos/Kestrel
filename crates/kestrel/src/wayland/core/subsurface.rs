use wayland_server::backend::ObjectId;
use wayland_server::protocol::{wl_subcompositor, wl_subsurface};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use crate::state::State;
use crate::surface::{Role, Subsurface};

impl GlobalDispatch<wl_subcompositor::WlSubcompositor, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<wl_subcompositor::WlSubcompositor>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<wl_subcompositor::WlSubcompositor, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        subcompositor: &wl_subcompositor::WlSubcompositor,
        request: wl_subcompositor::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let wl_subcompositor::Request::GetSubsurface {
            id,
            surface,
            parent,
        } = request
        else {
            return;
        };
        let (child, parent) = (surface.id(), parent.id());
        let valid = child != parent
            && !state.is_ancestor(&child, &parent)
            && state.subsurface_depth(&parent) < 32
            && state.surfaces.get(&child).is_some_and(|surface| {
                matches!(surface.role, Role::None | Role::Subsurface)
                    && surface.subsurface.is_none()
            });
        if !valid || !state.surfaces.contains_key(&parent) {
            subcompositor.post_error(
                wl_subcompositor::Error::BadSurface,
                "this surface cannot be a subsurface of that parent",
            );
            return;
        }
        data_init.init(id, child.clone());
        let surface = state.surfaces.get_mut(&child).expect("checked above");
        surface.role = Role::Subsurface;
        surface.subsurface = Some(Subsurface {
            parent: parent.clone(),
            position: (0, 0),
            pending_position: None,
            synchronized: true,
        });
        let parent = state.surfaces.get_mut(&parent).expect("checked above");
        parent.stack.push(child.clone());
        if let Some(pending) = &mut parent.pending_stack {
            pending.push(child);
        }
    }
}

impl Dispatch<wl_subsurface::WlSubsurface, ObjectId> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        resource: &wl_subsurface::WlSubsurface,
        request: wl_subsurface::Request,
        child: &ObjectId,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let Some(parent) = state
            .surfaces
            .get(child)
            .and_then(|surface| surface.subsurface.as_ref())
            .map(|subsurface| subsurface.parent.clone())
        else {
            return;
        };
        match request {
            wl_subsurface::Request::SetPosition { x, y } => {
                if let Some(subsurface) = state
                    .surfaces
                    .get_mut(child)
                    .and_then(|surface| surface.subsurface.as_mut())
                {
                    subsurface.pending_position = Some((x, y));
                }
            }
            wl_subsurface::Request::PlaceAbove { sibling } => {
                state.restack(resource, child, &parent, &sibling.id(), true)
            }
            wl_subsurface::Request::PlaceBelow { sibling } => {
                state.restack(resource, child, &parent, &sibling.id(), false)
            }
            wl_subsurface::Request::SetSync => {
                if let Some(subsurface) = state
                    .surfaces
                    .get_mut(child)
                    .and_then(|surface| surface.subsurface.as_mut())
                {
                    subsurface.synchronized = true;
                }
            }
            wl_subsurface::Request::SetDesync => {
                if let Some(subsurface) = state
                    .surfaces
                    .get_mut(child)
                    .and_then(|surface| surface.subsurface.as_mut())
                {
                    subsurface.synchronized = false;
                }
                state.release_cached(child);
            }
            _ => {}
        }
    }

    fn destroyed(
        state: &mut Self,
        _: wayland_server::backend::ClientId,
        _: &wl_subsurface::WlSubsurface,
        child: &ObjectId,
    ) {
        state.unlink_subsurface(child);
    }
}

impl State {
    fn release_cached(&mut self, id: &ObjectId) {
        if self.is_synchronized(id) {
            return;
        }
        if let Some(cached) = self
            .surfaces
            .get_mut(id)
            .and_then(|surface| surface.cached.take())
        {
            self.apply_state(id, cached);
        }
        let Some(surface) = self.surfaces.get(id) else {
            return;
        };
        let children: Vec<ObjectId> = surface
            .stack
            .iter()
            .filter(|child| *child != id)
            .cloned()
            .collect();
        for child in children {
            self.release_cached(&child);
        }
    }

    fn restack(
        &mut self,
        resource: &wl_subsurface::WlSubsurface,
        child: &ObjectId,
        parent: &ObjectId,
        sibling: &ObjectId,
        above: bool,
    ) {
        let Some(parent_surface) = self.surfaces.get_mut(parent) else {
            return;
        };
        let mut stack = parent_surface
            .pending_stack
            .take()
            .unwrap_or_else(|| parent_surface.stack.clone());
        stack.retain(|id| id != child);
        let Some(index) = stack.iter().position(|id| id == sibling) else {
            parent_surface.pending_stack = Some(stack);
            resource.post_error(
                wl_subsurface::Error::BadSurface,
                "the sibling is not a sibling or the parent",
            );
            return;
        };
        stack.insert(if above { index + 1 } else { index }, child.clone());
        parent_surface.pending_stack = Some(stack);
    }

    fn subsurface_depth(&self, of: &ObjectId) -> usize {
        let mut depth = 0;
        let mut current = self
            .surfaces
            .get(of)
            .and_then(|surface| surface.subsurface.as_ref());
        while let Some(subsurface) = current {
            depth += 1;
            if depth >= 32 {
                break;
            }
            current = self
                .surfaces
                .get(&subsurface.parent)
                .and_then(|surface| surface.subsurface.as_ref());
        }
        depth
    }

    fn is_ancestor(&self, candidate: &ObjectId, of: &ObjectId) -> bool {
        let mut current = self
            .surfaces
            .get(of)
            .and_then(|surface| surface.subsurface.as_ref());
        while let Some(subsurface) = current {
            if subsurface.parent == *candidate {
                return true;
            }
            current = self
                .surfaces
                .get(&subsurface.parent)
                .and_then(|surface| surface.subsurface.as_ref());
        }
        false
    }

    pub(crate) fn unlink_subsurface(&mut self, child: &ObjectId) {
        let Some(subsurface) = self
            .surfaces
            .get_mut(child)
            .and_then(|surface| surface.subsurface.take())
        else {
            return;
        };
        if let Some(parent) = self.surfaces.get_mut(&subsurface.parent) {
            parent.stack.retain(|id| id != child);
            if let Some(pending) = &mut parent.pending_stack {
                pending.retain(|id| id != child);
            }
        }
        self.damaged = true;
    }
}
