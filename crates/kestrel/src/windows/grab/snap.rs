use wayland_server::backend::ObjectId;

use crate::rect::Rect;
use crate::state::State;
use crate::windows::grab::{EDGE_BOTTOM, EDGE_LEFT, EDGE_RIGHT, EDGE_TOP};

const CORNER_REACH: i32 = 96;
const EDGE_REACH: i32 = 4;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Snapped {
    pub(crate) tile: Rect,
    pub(crate) area: Rect,
    pub(crate) edges: u32,
    pub(crate) restore: (i32, i32),
}

impl Snapped {
    pub(crate) fn refit(&mut self, area: Rect) {
        let from = self.area;
        if from == area || from.is_empty() || area.is_empty() {
            return;
        }
        let x = |x: i32| area.x0 + scaled(x - from.x0, from.width(), area.width());
        let y = |y: i32| area.y0 + scaled(y - from.y0, from.height(), area.height());
        self.tile = Rect {
            x0: x(self.tile.x0),
            y0: y(self.tile.y0),
            x1: x(self.tile.x1),
            y1: y(self.tile.y1),
        };
        self.area = area;
    }
}

pub(crate) fn scaled(at: i32, from: i32, to: i32) -> i32 {
    (f64::from(at) * f64::from(to) / f64::from(from)).round() as i32
}

fn zone_at((x, y): (i32, i32), output: Rect, usable: Rect) -> Option<Rect> {
    let at_left = x <= output.x0 + EDGE_REACH;
    let at_right = x >= output.x1 - 1 - EDGE_REACH;
    let at_top = y <= output.y0 + EDGE_REACH;
    let near_top = y < usable.y0 + CORNER_REACH;
    let near_bottom = y > usable.y1 - CORNER_REACH;
    let near_left = x < usable.x0 + CORNER_REACH;
    let near_right = x > usable.x1 - CORNER_REACH;
    let (column, row) = if (at_left && near_top) || (at_top && near_left) {
        (0, Some(0))
    } else if (at_right && near_top) || (at_top && near_right) {
        (1, Some(0))
    } else if at_left && near_bottom {
        (0, Some(1))
    } else if at_right && near_bottom {
        (1, Some(1))
    } else if at_left {
        (0, None)
    } else if at_right {
        (1, None)
    } else if at_top {
        return Some(usable);
    } else {
        return None;
    };
    let half = |length: i32, second: bool| {
        if second {
            (length / 2, length - length / 2)
        } else {
            (0, length / 2)
        }
    };
    let (x, width) = half(usable.width(), column == 1);
    let (y, height) = match row {
        Some(row) => half(usable.height(), row == 1),
        None => (0, usable.height()),
    };
    Some(Rect::new(usable.x0 + x, usable.y0 + y, width, height))
}

fn edges_against(tile: Rect, usable: Rect) -> u32 {
    [
        (tile.x0 == usable.x0, EDGE_LEFT),
        (tile.y0 == usable.y0, EDGE_TOP),
        (tile.x1 == usable.x1, EDGE_RIGHT),
        (tile.y1 == usable.y1, EDGE_BOTTOM),
    ]
    .into_iter()
    .filter(|(against, _)| *against)
    .fold(0, |edges, (_, edge)| edges | edge)
}

impl State {
    pub(super) fn snap_zone(&self, (x, y): (f64, f64)) -> Option<Rect> {
        if !self.edge_tiling {
            return None;
        }
        let output = self.output_at((x, y))?;
        zone_at(
            (x.floor() as i32, y.floor() as i32),
            output.rect(),
            output.usable,
        )
    }

    pub(super) fn snap(
        &mut self,
        id: &ObjectId,
        tile: Rect,
        restore: (i32, i32),
        thrown: Option<(f32, f32)>,
    ) {
        let usable = self.output_rects_for(tile).1;
        let start = self.begin_morph(id, thrown);
        if tile == usable {
            self.set_maximized(id, true);
            self.finish_morph(id, start);
            return;
        }
        let Some(window) = self.windows.window_mut(id) else {
            return;
        };
        let bar = window.bar_height();
        window.snapped = Some(Snapped {
            tile,
            area: usable,
            edges: edges_against(tile, usable),
            restore,
        });
        window.position = (tile.x0, tile.y0 + bar);
        window.size = (tile.width(), tile.height() - bar);
        self.damaged = true;
        self.configure_window(id);
        self.finish_morph(id, start);
    }

    pub(super) fn loosen_for_move(&mut self, id: &ObjectId, pointer: f64) {
        let Some(window) = self.windows.window_mut(id) else {
            return;
        };
        let bar = window.bar_height();
        let frame = Rect::new(
            window.position.0,
            window.position.1 - bar,
            window.size.0,
            window.size.1 + bar,
        );
        let snapped = window.snapped.take();
        let start;
        if window.maximized {
            start = self.begin_morph(id, None);
            self.set_maximized(id, false);
        } else if let Some(snapped) = snapped.filter(|snapped| snapped.tile == frame) {
            start = self.begin_morph(id, None);
            let Some(window) = self.windows.window_mut(id) else {
                return;
            };
            window.size = snapped.restore;
            self.configure_window(id);
        } else {
            if snapped.is_some() {
                self.configure_window(id);
            }
            return;
        }
        let Some(window) = self.windows.window_mut(id) else {
            return;
        };
        let grabbed = (pointer - f64::from(frame.x0)) / f64::from(frame.width());
        window.position = (
            (pointer - grabbed * f64::from(window.size.0)).round() as i32,
            frame.y0 + bar,
        );
        self.damaged = true;
        self.finish_morph(id, start);
    }
}

impl State {
    pub(crate) fn raise_snap_group(&mut self, id: &ObjectId) {
        let Some(window) = self.windows.window(id) else {
            return;
        };
        let Some(snap) = window
            .snapped
            .filter(|_| !window.maximized && !window.fullscreen)
        else {
            return;
        };
        let mut members = vec![snap.tile];
        let mut ids = Vec::new();
        for other in self.windows.stack.iter().rev() {
            let Some(candidate) = other.snapped else {
                continue;
            };
            if !other.mapped
                || other.maximized
                || other.fullscreen
                || other.workspace != window.workspace
                || other.listing.output != window.listing.output
                || members
                    .iter()
                    .any(|tile| !tile.intersect(candidate.tile).is_empty())
            {
                continue;
            }
            members.push(candidate.tile);
            ids.push(other.surface.clone());
        }
        for member in ids.into_iter().rev() {
            let Some(index) = self
                .windows
                .stack
                .iter()
                .position(|window| window.surface == member)
            else {
                continue;
            };
            let mut raised = self.windows.stack.remove(index);
            let restored = std::mem::take(&mut raised.minimized);
            self.windows.stack.push(raised);
            if restored {
                self.window_state_changed(&member);
            }
        }
    }
}
