use wayland_server::backend::ObjectId;
use wayland_server::protocol::{wl_subcompositor, wl_subsurface};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use crate::state::State;
use crate::surface::{Role, Subsurface, Surface};

const DEEPEST: usize = 32;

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
            && state.ancestors(&parent).all(|(id, _)| *id != child)
            && state.ancestors(&parent).count() < DEEPEST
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
        parent.next_stack.push(child);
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
                state.settle(child);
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
        state.settle(child);
    }
}

impl State {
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
        let stack = &mut parent_surface.next_stack;
        stack.retain(|id| id != child);
        let Some(index) = stack.iter().position(|id| id == sibling) else {
            resource.post_error(
                wl_subsurface::Error::BadSurface,
                "the sibling is not a sibling or the parent",
            );
            return;
        };
        stack.insert(if above { index + 1 } else { index }, child.clone());
        parent_surface.restacked = true;
    }

    pub(crate) fn unlink_children(&mut self, id: &ObjectId) {
        let children = self.surfaces.get(id).map(Surface::children);
        for child in children.unwrap_or_default() {
            self.take_back(&child);
            if let Some(surface) = self.surfaces.get_mut(&child) {
                surface.subsurface = None;
            }
            self.settle(&child);
        }
    }

    pub(crate) fn unlink_subsurface(&mut self, child: &ObjectId) {
        let above = self.take_back(child);
        let Some(subsurface) = self
            .surfaces
            .get_mut(child)
            .and_then(|surface| surface.subsurface.take())
        else {
            return;
        };
        if let Some(parent) = self.surfaces.get_mut(&subsurface.parent) {
            parent.stack.retain(|id| id != child);
            parent.next_stack.retain(|id| id != child);
        }
        for id in above {
            self.drain(&id);
        }
        self.damaged = true;
    }
}
