mod arrange;
mod keyboard;
pub(crate) use arrange::Grid;
pub(crate) use keyboard::KeyboardGrab;
mod edges;
mod snap;
mod throw;

use std::time::Instant;

use wayland_server::backend::ObjectId;

use crate::rect::Rect;
use crate::state::State;

pub(crate) use edges::Edge;
pub(crate) use snap::Snapped;
pub(super) use snap::scaled;
use throw::Throw;

pub(crate) const EDGE_TOP: u32 = 1;
pub(crate) const EDGE_BOTTOM: u32 = 2;
pub(crate) const EDGE_LEFT: u32 = 4;
pub(crate) const EDGE_RIGHT: u32 = 8;

pub(crate) enum Grab {
    Move {
        window: ObjectId,
        pointer: (f64, f64),
        slot: Option<i32>,
        start: (i32, i32),
        size: (i32, i32),
        zone: Option<Rect>,
        throw: Throw,
    },
    Resize {
        window: ObjectId,
        edges: u32,
        pointer: (f64, f64),
        slot: Option<i32>,
        start: Rect,
    },
}

impl Grab {
    pub(crate) fn slot(&self) -> Option<i32> {
        match self {
            Grab::Move { slot, .. } | Grab::Resize { slot, .. } => *slot,
        }
    }

    pub(crate) fn window(&self) -> &ObjectId {
        match self {
            Grab::Move { window, .. } | Grab::Resize { window, .. } => window,
        }
    }

    pub(crate) fn resize_anchor(&self, id: &ObjectId) -> Option<(Rect, u32)> {
        match self {
            Grab::Resize {
                window,
                edges,
                start,
                ..
            } if window == id => Some((*start, *edges)),
            _ => None,
        }
    }
}

impl State {
    pub(crate) fn start_move(&mut self, id: &ObjectId) {
        self.move_at(id, self.seat.position, None);
    }

    pub(crate) fn move_at(&mut self, id: &ObjectId, pointer: (f64, f64), slot: Option<i32>) {
        if self.touch_grab().is_some() {
            return;
        }
        let Some(window) = self.windows.window(id) else {
            return;
        };
        if window.fullscreen {
            return;
        }
        let loosened = self.loosen_for_move(id, pointer.0);
        self.let_go_of_lift(id);
        let Some(window) = self.windows.window(id) else {
            return;
        };
        let start = self
            .board_box(id)
            .map_or(window.position, |(r, _)| (r.x0, r.y0));
        let size = loosened
            .or_else(|| {
                let frame = self.windows.frame(window, &self.surfaces)?;
                Some((frame.width(), frame.height()))
            })
            .unwrap_or(window.size);
        self.windows.grab = Some(Grab::Move {
            window: id.clone(),
            pointer,
            slot,
            start,
            size,
            zone: None,
            throw: Throw::default(),
        });
        self.set_drag_lift(id, true);
        self.tell_interaction(id, 16);
    }

    pub(crate) fn start_resize(&mut self, id: &ObjectId, edges: u32) {
        self.resize_at(id, edges, self.seat.position, None);
    }

    pub(crate) fn resize_at(
        &mut self,
        id: &ObjectId,
        edges: u32,
        pointer: (f64, f64),
        slot: Option<i32>,
    ) {
        if self.touch_grab().is_some() {
            return;
        }
        let surface_size = self.surfaces.get(id).and_then(|surface| surface.size());
        let Some(window) = self.windows.window_mut(id) else {
            return;
        };
        if window.maximized || window.fullscreen || edges == 0 {
            return;
        }
        window.snapped = None;
        let size = window
            .geometry
            .map(|geometry| (geometry.width(), geometry.height()))
            .or(surface_size)
            .unwrap_or((0, 0));
        window.resizing = true;
        self.windows.grab = Some(Grab::Resize {
            window: id.clone(),
            edges,
            pointer,
            slot,
            start: Rect::new(window.position.0, window.position.1, size.0, size.1),
        });
        self.tell_interaction(id, edges);
    }

    pub(crate) fn touch_grab(&self) -> Option<i32> {
        self.windows.grab.as_ref().and_then(Grab::slot)
    }

    pub(crate) fn update_grab(&mut self) -> bool {
        self.touch_grab().is_none() && self.update_grab_at(self.seat.position)
    }

    pub(crate) fn update_grab_at(&mut self, position: (f64, f64)) -> bool {
        let Some(grab) = &self.windows.grab else {
            return false;
        };
        let keyboard = self.windows.keyboard_grab.as_ref().map(|k| k.delta);
        let (x, y) = match keyboard {
            Some(keyboard) => {
                let pointer = match grab {
                    Grab::Move { pointer, .. } | Grab::Resize { pointer, .. } => pointer,
                };
                (pointer.0 + keyboard.0, pointer.1 + keyboard.1)
            }
            None => position,
        };
        match grab {
            Grab::Move {
                window,
                pointer,
                start,
                zone,
                ..
            } => {
                let position = (
                    start.0 + (x - pointer.0).round() as i32,
                    start.1 + (y - pointer.1).round() as i32,
                );
                let (id, shown) = (window.clone(), *zone);
                let start = *start;
                let delta = (x - pointer.0, y - pointer.1);
                if self.move_on_board(&id, start, delta) {
                    return true;
                }
                if let Some(Grab::Move { throw, .. }) = &mut self.windows.grab {
                    throw.sample(Instant::now(), (x, y));
                }
                if let Some(window) = self.windows.window_mut(&id)
                    && window.position != position
                {
                    window.position = position;
                    window.tile_output = None;
                    self.damaged = true;
                }
                let snaps = keyboard.is_none()
                    && self
                        .windows
                        .window(&id)
                        .is_some_and(|window| window.floating.is_none() && window.can_tile());
                let wanted = if snaps { self.snap_zone((x, y)) } else { None };
                if wanted != shown {
                    if let Some(Grab::Move { zone, .. }) = &mut self.windows.grab {
                        *zone = wanted;
                    }
                    self.preview_tile(&id, wanted);
                }
            }
            Grab::Resize {
                window,
                edges,
                pointer,
                start,
                ..
            } => {
                let scale = self.board_box(window).map_or(1., |(_, s)| s);
                let (dx, dy) = (
                    ((x - pointer.0) / scale).round() as i32,
                    ((y - pointer.1) / scale).round() as i32,
                );
                let edges = *edges;
                let mut width = start.width();
                let mut height = start.height();
                if edges & EDGE_LEFT != 0 {
                    width -= dx;
                }
                if edges & EDGE_RIGHT != 0 {
                    width += dx;
                }
                if edges & EDGE_TOP != 0 {
                    height -= dy;
                }
                if edges & EDGE_BOTTOM != 0 {
                    height += dy;
                }
                let id = window.clone();
                let Some(window) = self.windows.window_mut(&id) else {
                    return true;
                };
                let size = window.constrained(width, height);
                if window.size != size {
                    window.size = size;
                    let grid = window.grid.increment;
                    self.configure_window(&id);
                    if grid.0 > 1 || grid.1 > 1 {
                        self.tell_interaction(&id, edges);
                    }
                }
            }
        }
        true
    }

    pub(crate) fn end_grab(&mut self) -> bool {
        self.touch_grab().is_none() && self.finish_grab(false)
    }

    pub(crate) fn finish_grab(&mut self, cancel: bool) -> bool {
        let Some(grab) = self.windows.grab.take() else {
            return false;
        };
        self.windows.keyboard_grab = None;
        self.tell_interaction(grab.window(), 0);
        self.recovery.windows_changed();
        self.workspaces.dirty = true;
        match grab {
            Grab::Move {
                window,
                size,
                zone: Some(zone),
                throw,
                ..
            } => {
                self.preview_tile(&window, None);
                if !cancel {
                    self.snap(&window, zone, size, throw.velocity(Instant::now()));
                }
                self.set_drag_lift(&window, false);
            }
            Grab::Resize { window, .. } => {
                if let Some(state) = self.windows.window_mut(&window) {
                    state.resizing = false;
                    self.configure_window(&window);
                }
            }
            Grab::Move { window, .. } => {
                self.set_drag_lift(&window, false);
            }
        }
        true
    }
}
