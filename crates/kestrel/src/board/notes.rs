use super::{KestrelWorkspaceManagerV1 as Manager, Motion, ObjectId, Rect, State};
use crate::{scene::Element, windows::LAYER_BOTTOM};

struct Point {
    id: u32,
    workspace: u64,
    x: f32,
    y: f32,
}

#[derive(Default)]
pub(crate) struct Notes {
    editor: Option<Manager>,
    next: u32,
    pending: Option<Point>,
    placed: Vec<(ObjectId, Point)>,
}

impl Notes {
    pub(crate) fn manage(&mut self, manager: &Manager) {
        self.editor.get_or_insert_with(|| manager.clone());
    }

    pub(crate) fn disconnect(&mut self, manager: &Manager) {
        if self.editor.as_ref() == Some(manager) {
            self.editor = None;
            self.pending = None;
        }
    }

    pub(crate) fn occupied(&self, workspace: u64) -> bool {
        self.placed.iter().any(|(_, p)| p.workspace == workspace)
    }

    pub(crate) fn contains(&self, surface: &ObjectId) -> bool {
        self.placed.iter().any(|(id, _)| id == surface)
    }

    pub(crate) fn remove(&mut self, surface: &ObjectId) -> bool {
        let Some(index) = self.placed.iter().position(|(id, _)| id == surface) else {
            return false;
        };
        self.placed.remove(index);
        true
    }

    pub(super) fn translate(&mut self, id: u32, dx: f32, dy: f32) {
        if let Some((_, point)) = self.placed.iter_mut().find(|(_, p)| p.id == id) {
            point.x += dx;
            point.y += dy;
        }
    }
}

impl State {
    pub(crate) fn place_note(&mut self, manager: &Manager, surface: ObjectId, id: u32) {
        let notes = &mut self.boards.notes;
        if notes.editor.as_ref() != Some(manager)
            || notes.contains(&surface)
            || !self
                .windows
                .layers
                .iter()
                .any(|layer| layer.surface == surface && layer.current.layer == LAYER_BOTTOM)
        {
            return;
        }
        if let Some(point) = notes
            .pending
            .take_if(|p| p.id == id && self.workspaces.ids.contains(&p.workspace))
        {
            notes.placed.push((surface, point));
            self.workspaces.dirty = true;
            self.damaged = true;
        }
    }

    fn visible_notes(&self) -> impl DoubleEndedIterator<Item = (&ObjectId, &Point, Rect)> {
        self.boards.notes.placed.iter().filter_map(|(surface, p)| {
            if p.workspace != self.workspaces.active {
                return None;
            }
            let (w, h) = self.surfaces.get(surface)?.size()?;
            Some((
                surface,
                p,
                Rect::new(p.x.round() as i32, p.y.round() as i32, w, h),
            ))
        })
    }

    pub(super) fn note_bounds(&self) -> impl Iterator<Item = Rect> {
        self.visible_notes().map(|(_, _, rect)| rect)
    }

    pub(super) fn note_at(&self, (x, y): (f64, f64)) -> Option<u32> {
        let view = self.boards.spaces[&self.workspaces.active].shown_view;
        self.visible_notes()
            .rev()
            .find(|(_, _, rect)| view.project(*rect).contains(x, y))
            .map(|(_, p, _)| p.id)
    }

    pub(super) fn edit_board_note(&mut self, note: Option<u32>, (x, y): (f64, f64)) {
        let workspace = self.workspaces.active;
        let canvas = self.boards.spaces.get_mut(&workspace).unwrap();
        let view = canvas.shown_view;
        canvas.coast = None;
        canvas.glide = None;
        canvas.view = view;
        let notes = &mut self.boards.notes;
        let Some(editor) = &notes.editor else { return };
        if let Some(id) = note {
            if let Some((_, p)) = notes.placed.iter().find(|(_, p)| p.id == id) {
                editor.edit_note(
                    id,
                    (view.x + p.x * view.scale).round() as i32,
                    (view.y + p.y * view.scale).round() as i32,
                );
            }
        } else {
            notes.next += 1;
            notes.pending = Some(Point {
                id: notes.next,
                workspace,
                x: (x as f32 - view.x) / view.scale,
                y: (y as f32 - view.y) / view.scale,
            });
            editor.edit_note(notes.next, x.round() as i32, y.round() as i32);
        }
    }

    pub(crate) fn push_board_notes(&self, elements: &mut Vec<Element>) {
        if !self.boards.active {
            return;
        }
        let view = self.boards.spaces[&self.workspaces.active].shown_view;
        for (surface, _, rect) in self.visible_notes() {
            let start = elements.len();
            self.push_tree(surface, (rect.x0, rect.y0), elements, false);
            for element in &mut elements[start..] {
                element.board = true;
                element.moved(Motion {
                    origin: (0., 0.),
                    offset: (view.x, view.y),
                    scale: (view.scale, view.scale),
                    opacity: self.boards.progress,
                });
            }
        }
    }
}
