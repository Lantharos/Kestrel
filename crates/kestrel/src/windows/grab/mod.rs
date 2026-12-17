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
use throw::Throw;

pub(crate) const EDGE_TOP: u32 = 1;
pub(crate) const EDGE_BOTTOM: u32 = 2;
pub(crate) const EDGE_LEFT: u32 = 4;
pub(crate) const EDGE_RIGHT: u32 = 8;

pub(crate) enum Grab {
    Move {
        window: ObjectId,
        pointer: (f64, f64),
        start: (i32, i32),
        size: (i32, i32),
        zone: Option<Rect>,
        throw: Throw,
    },
    Resize {
        window: ObjectId,
        edges: u32,
        pointer: (f64, f64),
        start: Rect,
    },
}

impl Grab {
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
        let Some(window) = self.windows.window(id) else {
            return;
        };
        if window.fullscreen {
            return;
        }
        self.loosen_for_move(id);
        self.let_go_of_lift(id);
        let Some(window) = self.windows.window(id) else {
            return;
        };
        let start = window.position;
        let size = self
            .windows
            .frame(window, &self.surfaces)
            .map_or(window.size, |frame| (frame.width(), frame.height()));
        self.windows.grab = Some(Grab::Move {
            window: id.clone(),
            pointer: self.seat.position,
            start,
            size,
            zone: None,
            throw: Throw::default(),
        });
        self.tell_interaction(id, 16);
    }

    pub(crate) fn start_resize(&mut self, id: &ObjectId, edges: u32) {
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
            pointer: self.seat.position,
            start: Rect::new(window.position.0, window.position.1, size.0, size.1),
        });
        self.tell_interaction(id, edges);
    }

    pub(crate) fn update_grab(&mut self) -> bool {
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
            None => self.seat.position,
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
                let wanted = if keyboard.is_some()
                    || self
                        .windows
                        .window(&id)
                        .is_some_and(|window| window.floating.is_some())
                {
                    None
                } else {
                    self.snap_zone()
                };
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
            } => {
                let (dx, dy) = (
                    (x - pointer.0).round() as i32,
                    (y - pointer.1).round() as i32,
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
                self.snap(&window, zone, size, throw.velocity(Instant::now()));
            }
            Grab::Resize { window, .. } => {
                if let Some(state) = self.windows.window_mut(&window) {
                    state.resizing = false;
                    self.configure_window(&window);
                }
            }
            Grab::Move { .. } => {}
        }
        true
    }
}
