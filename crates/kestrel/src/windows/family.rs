use std::iter::successors;

use wayland_server::backend::ObjectId;

use crate::rect::Rect;
use crate::state::State;
use crate::windows::{Window, Windows};

type Layer = (bool, bool);

fn layer(window: &Window) -> Layer {
    (
        window.always_on_top,
        window.floating.is_none() || window.maximized || window.fullscreen,
    )
}

impl Windows {
    fn position(&self, id: &ObjectId) -> Option<usize> {
        self.stack.iter().position(|window| window.surface == *id)
    }

    fn lineage(&self, id: &ObjectId) -> impl Iterator<Item = usize> {
        successors(self.position(id), |&index| {
            self.position(self.stack[index].parent.as_ref()?)
        })
    }

    pub(crate) fn restack(&mut self) {
        if self.stack.iter().all(|window| window.parent.is_none()) {
            self.stack.sort_by_key(layer);
            return;
        }
        let places: Vec<_> = self
            .stack
            .iter()
            .map(|window| self.place_above_parents(window))
            .collect();
        let mut placed: Vec<_> = places.into_iter().zip(self.stack.drain(..)).collect();
        placed.sort_by(|(place, _), (other, _)| place.cmp(other));
        self.stack
            .extend(placed.into_iter().map(|(_, window)| window));
    }

    fn place_above_parents(&self, window: &Window) -> (Layer, Vec<usize>) {
        let mut lineage: Vec<_> = self.lineage(&window.surface).collect();
        lineage.reverse();
        let mut reached = Layer::default();
        let mut path = Vec::with_capacity(lineage.len());
        for index in lineage {
            let (top, floating) = layer(&self.stack[index]);
            let lifted = (reached.0 || top, reached.1 || floating);
            if lifted != reached {
                path.clear();
                reached = lifted;
            }
            path.push(index);
        }
        (reached, path)
    }

    pub(crate) fn raise(&mut self, id: &ObjectId) {
        let mut lineage: Vec<_> = self
            .lineage(id)
            .map(|index| self.stack[index].surface.clone())
            .collect();
        while let Some(member) = lineage.pop() {
            if let Some(index) = self.position(&member) {
                let window = self.stack.remove(index);
                self.stack.push(window);
            }
        }
        self.restack();
    }

    pub(crate) fn last_dialog(&self, depth: usize) -> usize {
        (depth + 1..self.stack.len())
            .rev()
            .find(|&index| {
                self.lineage(&self.stack[index].surface)
                    .any(|member| member == depth)
            })
            .unwrap_or(depth)
    }

    pub(crate) fn blocking_dialog(&self, id: &ObjectId) -> Option<&ObjectId> {
        self.stack
            .iter()
            .rev()
            .filter(|window| window.modal && window.visible())
            .find(|window| {
                self.lineage(&window.surface)
                    .skip(1)
                    .any(|index| self.stack[index].surface == *id)
            })
            .map(|window| &window.surface)
    }
}

impl State {
    pub(crate) fn set_parent(&mut self, id: &ObjectId, parent: Option<ObjectId>) {
        let parent = parent.filter(|parent| {
            self.windows.position(parent).is_some()
                && !self
                    .windows
                    .lineage(parent)
                    .any(|index| self.windows.stack[index].surface == *id)
        });
        let Some(window) = self.windows.window_mut(id) else {
            return;
        };
        let previous = std::mem::replace(&mut window.parent, parent.clone());
        if previous == parent {
            return;
        }
        window.parent_frame = None;
        if let Some(previous) = previous {
            self.dim_behind_dialogs(&previous);
        }
        self.family_changed(id);
    }

    pub(crate) fn set_modal(&mut self, id: &ObjectId, modal: bool) {
        let Some(window) = self.windows.window_mut(id) else {
            return;
        };
        if window.modal != modal {
            window.modal = modal;
            window.parent_frame = None;
            self.family_changed(id);
        }
    }

    fn family_changed(&mut self, id: &ObjectId) {
        self.windows.restack();
        self.dim_parent_of(id);
        if let Some(focused) = self.windows.focused.clone()
            && self.windows.blocking_dialog(&focused).is_some()
        {
            self.focus(Some(focused));
        }
        self.damaged = true;
    }

    pub(crate) fn dialogs_follow(&mut self) {
        for index in 0..self.windows.stack.len() {
            let dialog = &self.windows.stack[index];
            if !dialog.modal || !dialog.mapped {
                continue;
            }
            let frame = dialog
                .parent
                .as_ref()
                .and_then(|parent| self.target_frame(parent));
            let dialog = &mut self.windows.stack[index];
            if let (Some(from), Some(to)) = (dialog.parent_frame, frame) {
                let (x, y) = shift_between(from, to);
                dialog.position.0 += x;
                dialog.position.1 += y;
            }
            dialog.parent_frame = frame;
        }
    }
}

fn shift_between(from: Rect, to: Rect) -> (i32, i32) {
    (
        (to.x0 + to.x1 - from.x0 - from.x1) / 2,
        (to.y0 + to.y1 - from.y0 - from.y1) / 2,
    )
}
