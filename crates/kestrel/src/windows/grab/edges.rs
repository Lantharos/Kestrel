use wayland_protocols::wp::cursor_shape::v1::server::wp_cursor_shape_device_v1::Shape;
use wayland_server::backend::ObjectId;

use crate::rect::Rect;
use crate::state::State;
use crate::windows::grab::{EDGE_BOTTOM, EDGE_LEFT, EDGE_RIGHT, EDGE_TOP};
use crate::windows::{LAYER_TOP, Shell, Window};

const MARGIN: i32 = 8;
const CORNER_REACH: i32 = 20;

enum Under {
    Desktop,
    Window(ObjectId),
    Shell,
}

#[derive(Clone, PartialEq)]
pub(crate) struct Edge {
    pub(crate) window: ObjectId,
    pub(crate) edges: u32,
}

impl Edge {
    pub(crate) fn cursor(&self) -> u32 {
        let shape = match self.edges {
            EDGE_TOP => Shape::NResize,
            EDGE_BOTTOM => Shape::SResize,
            EDGE_LEFT => Shape::WResize,
            EDGE_RIGHT => Shape::EResize,
            edges if edges == EDGE_TOP | EDGE_LEFT => Shape::NwResize,
            edges if edges == EDGE_TOP | EDGE_RIGHT => Shape::NeResize,
            edges if edges == EDGE_BOTTOM | EDGE_LEFT => Shape::SwResize,
            _ => Shape::SeResize,
        };
        shape as u32
    }
}

impl Window {
    pub(super) fn resizable(&self, edges: u32) -> u32 {
        let fixed = |min: i32, max: i32, axis: u32| if max > 0 && min == max { axis } else { 0 };
        edges
            & !fixed(self.min_size.0, self.max_size.0, EDGE_LEFT | EDGE_RIGHT)
            & !fixed(self.min_size.1, self.max_size.1, EDGE_TOP | EDGE_BOTTOM)
    }
}

impl State {
    pub(crate) fn edge_at(&self, target: Option<&ObjectId>) -> Option<Edge> {
        self.resize_edge_at(target, self.seat.position)
    }

    pub(crate) fn resize_edge_at(
        &self,
        target: Option<&ObjectId>,
        (x, y): (f64, f64),
    ) -> Option<Edge> {
        if self.lock.locked {
            return None;
        }
        let owner = match target.map(|surface| self.under(surface)) {
            None | Some(Under::Desktop) => None,
            Some(Under::Window(window)) => Some(window),
            Some(Under::Shell) => return None,
        };
        for window in self.windows.stack.iter().rev() {
            if !window.visible()
                || window
                    .tile_output
                    .and_then(|key| self.output(key))
                    .is_some_and(|display| !display.rect().contains(x, y))
            {
                continue;
            }
            let Some(frame) = self
                .windows
                .frame(window, &self.surfaces)
                .map(|frame| window.outer(frame))
            else {
                continue;
            };
            let frame = self
                .board_motion(window, frame)
                .map_or(frame, |m| m.apply(crate::rect::Area::of(frame)).bounds());
            if frame.contains(x, y) {
                return None;
            }
            let framed = (window.decorated || self.draws_only_inside(window))
                && !window.maximized
                && !window.fullscreen;
            if framed && frame.grow(MARGIN).contains(x, y) {
                let edges = window.resizable(edges_at(frame, x, y));
                if edges != 0 {
                    return Some(Edge {
                        window: window.surface.clone(),
                        edges,
                    });
                }
            }
            if owner.as_ref() == Some(&window.surface) {
                return None;
            }
        }
        None
    }

    fn draws_only_inside(&self, window: &Window) -> bool {
        let Shell::Xdg { .. } = window.shell else {
            return false;
        };
        let size = self
            .surfaces
            .get(&window.surface)
            .and_then(|surface| surface.size());
        window.geometry.is_none_or(|geometry| {
            geometry.x0 == 0
                && geometry.y0 == 0
                && Some((geometry.width(), geometry.height())) == size
        })
    }

    fn under(&self, surface: &ObjectId) -> Under {
        let root = self.root_surface(surface);
        if self.windows.popup(&root).is_some() {
            return Under::Shell;
        }
        let window = self.windows.root_of(&root);
        if self.windows.window(&window).is_some() {
            return Under::Window(window);
        }
        let below = self
            .windows
            .layers
            .iter()
            .any(|layer| layer.surface == window && layer.current.layer < LAYER_TOP);
        if below { Under::Desktop } else { Under::Shell }
    }
}

fn edges_at(frame: Rect, x: f64, y: f64) -> u32 {
    let (x, y) = (x.floor() as i32, y.floor() as i32);
    let near = |value: i32, start: i32, end: i32, before: u32, after: u32| {
        if value < start + CORNER_REACH {
            before
        } else if value >= end - CORNER_REACH {
            after
        } else {
            0
        }
    };
    let horizontal = if x < frame.x0 {
        EDGE_LEFT
    } else if x >= frame.x1 {
        EDGE_RIGHT
    } else {
        0
    };
    let vertical = if y < frame.y0 {
        EDGE_TOP
    } else if y >= frame.y1 {
        EDGE_BOTTOM
    } else {
        0
    };
    match (horizontal, vertical) {
        (0, vertical) => vertical | near(x, frame.x0, frame.x1, EDGE_LEFT, EDGE_RIGHT),
        (horizontal, 0) => horizontal | near(y, frame.y0, frame.y1, EDGE_TOP, EDGE_BOTTOM),
        (horizontal, vertical) => horizontal | vertical,
    }
}
