use std::iter::successors;

use wayland_server::backend::ObjectId;

use crate::motion::Kind;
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

    pub(crate) fn blocked_by(&self, id: &ObjectId) -> ObjectId {
        self.lineage(id)
            .map(|index| &self.stack[index])
            .find(|window| !window.modal || window.parent.is_none())
            .map_or_else(|| id.clone(), |window| window.surface.clone())
    }

    pub(crate) fn belongs_to(&self, window: &Window, ancestor: &ObjectId) -> bool {
        window.surface == *ancestor
            || self
                .ancestors(window)
                .any(|window| window.surface == *ancestor)
    }

    pub(crate) fn ancestors(&self, window: &Window) -> impl Iterator<Item = &Window> {
        window
            .parent
            .iter()
            .flat_map(|parent| self.lineage(parent))
            .map(|index| &self.stack[index])
    }

    pub(crate) fn family(&self, id: &ObjectId) -> Vec<ObjectId> {
        self.stack
            .iter()
            .filter(|window| self.belongs_to(window, id))
            .map(|window| window.surface.clone())
            .collect()
    }

    pub(super) fn hide_with_parents(&mut self) {
        for index in 0..self.stack.len() {
            let hidden = self
                .ancestors(&self.stack[index])
                .any(|parent| parent.minimized);
            self.stack[index].parent_minimized = hidden;
        }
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
        self.windows.hide_with_parents();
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

    pub(crate) fn set_minimized(&mut self, id: &ObjectId, minimized: bool) {
        if self
            .windows
            .window(id)
            .is_none_or(|window| window.minimized == minimized)
        {
            return;
        }
        let shown: Vec<_> = self
            .windows
            .family(id)
            .into_iter()
            .filter_map(|member| {
                let shown = self.windows.window(&member)?.visible();
                Some((member, shown))
            })
            .collect();
        self.windows
            .window_mut(id)
            .expect("checked above")
            .minimized = minimized;
        self.windows.hide_with_parents();
        for (member, shown) in shown {
            let shows = self.windows.window(&member).is_some_and(Window::visible);
            if shows != shown {
                self.animate(&member, if shows { Kind::Restore } else { Kind::Minimize });
            }
            self.window_state_changed(&member);
        }
    }

    pub(super) fn restore_with_parents(&mut self, id: &ObjectId) {
        let minimized: Vec<_> = self
            .windows
            .lineage(id)
            .map(|index| &self.windows.stack[index])
            .filter(|window| window.minimized)
            .map(|window| window.surface.clone())
            .collect();
        for window in minimized {
            self.set_minimized(&window, false);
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
        self.workspaces.dirty = true;
        self.damaged = true;
    }

    pub(crate) fn dialogs_follow(&mut self) {
        for index in 0..self.windows.stack.len() {
            let dialog = &self.windows.stack[index];
            if !dialog.modal || !dialog.mapped || dialog.maximized || dialog.fullscreen {
                continue;
            }
            let frame = dialog
                .parent
                .as_ref()
                .filter(|parent| {
                    self.windows
                        .window(parent)
                        .is_some_and(|parent| parent.mapped)
                })
                .and_then(|parent| self.target_frame(parent));
            let dialog = &mut self.windows.stack[index];
            if let (Some(from), Some(to)) = (dialog.parent_frame.map(center), frame.map(center)) {
                dialog.position.0 += to.0 - from.0;
                dialog.position.1 += to.1 - from.1;
            }
            dialog.parent_frame = frame;
        }
    }
}

fn center(frame: Rect) -> (i32, i32) {
    (
        (frame.x0 + frame.x1).div_euclid(2),
        (frame.y0 + frame.y1).div_euclid(2),
    )
}
