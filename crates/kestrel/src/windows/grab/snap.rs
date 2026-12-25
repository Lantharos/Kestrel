use wayland_server::backend::ObjectId;

use crate::rect::Rect;
use crate::state::State;
use crate::windows::Window;
use crate::windows::decoration::without_bar;
use crate::windows::grab::{EDGE_BOTTOM, EDGE_LEFT, EDGE_RIGHT, EDGE_TOP};

const CORNER_REACH: i32 = 96;
const EDGE_REACH: i32 = 4;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Snapped {
    pub(crate) zone: Rect,
    pub(crate) tile: Rect,
    pub(crate) area: Rect,
    pub(crate) edges: u32,
    pub(crate) restore: (i32, i32),
}

impl Snapped {
    pub(crate) fn translate(self, x: i32, y: i32) -> Self {
        Self {
            zone: self.zone.translate(x, y),
            tile: self.tile.translate(x, y),
            area: self.area.translate(x, y),
            edges: self.edges,
            restore: self.restore,
        }
    }
}

impl Window {
    fn snapped_to(&self, zone: Rect, area: Rect, restore: (i32, i32)) -> Snapped {
        let bar = self.framed_bar_height();
        let (width, height) = self.constrained(zone.width(), zone.height() - bar);
        let height = height + bar;
        let tile = Rect::new(
            tile_start((zone.x0, zone.x1), width, (area.x0, area.x1)),
            tile_start((zone.y0, zone.y1), height, (area.y0, area.y1)),
            width,
            height,
        );
        Snapped {
            zone,
            tile,
            area,
            edges: edges_against(tile, area),
            restore,
        }
    }

    pub(in crate::windows) fn refit_snap(&mut self, area: Rect) -> bool {
        let Some(snapped) = self.snapped else {
            return false;
        };
        let from = snapped.area;
        if from == area || from.is_empty() || area.is_empty() {
            return false;
        }
        let x = |x: i32| area.x0 + scaled(x - from.x0, from.width(), area.width());
        let y = |y: i32| area.y0 + scaled(y - from.y0, from.height(), area.height());
        let zone = Rect {
            x0: x(snapped.zone.x0),
            y0: y(snapped.zone.y0),
            x1: x(snapped.zone.x1),
            y1: y(snapped.zone.y1),
        };
        self.snapped = Some(self.snapped_to(zone, area, snapped.restore));
        true
    }
}

fn tile_start((start, end): (i32, i32), length: i32, (first, last): (i32, i32)) -> i32 {
    let start = if end == last && start != first {
        last - length
    } else {
        start
    };
    start.min(last - length).max(first)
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
        zone: Rect,
        restore: (i32, i32),
        thrown: Option<(f32, f32)>,
    ) {
        let usable = self.output_rects_for(zone).1;
        let start = self.begin_morph(id, thrown);
        if zone == usable {
            self.set_maximized(id, true);
            if let Some(window) = self.windows.window_mut(id)
                && window.maximized
                && window.snapped.is_none()
            {
                window.restore = window
                    .restore
                    .map(|rect| Rect::new(rect.x0, rect.y0, restore.0, restore.1));
            }
            self.finish_morph(id, start);
            return;
        }
        let Some(window) = self.windows.window_mut(id) else {
            return;
        };
        let snapped = window.snapped_to(zone, usable, restore);
        let frame = without_bar(snapped.tile, window.framed_bar_height());
        window.snapped = Some(snapped);
        window.position = (frame.x0, frame.y0);
        window.size = (frame.width(), frame.height());
        self.damaged = true;
        self.configure_window(id);
        self.finish_morph(id, start);
    }

    pub(super) fn loosen_for_move(&mut self, id: &ObjectId, pointer: f64) -> Option<(i32, i32)> {
        let window = self.windows.window_mut(id)?;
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
            if let (Some(snapped), Some(rect)) = (snapped, &mut window.restore) {
                *rect = Rect::new(rect.x0, rect.y0, snapped.restore.0, snapped.restore.1);
            }
            start = self.begin_morph(id, None);
            self.set_maximized(id, false);
        } else if let Some(snapped) = snapped.filter(|snapped| snapped.tile == frame) {
            window.size = snapped.restore;
            start = self.begin_morph(id, None);
            self.configure_window(id);
        } else {
            if snapped.is_some() {
                self.configure_window(id);
            }
            return None;
        }
        let window = self.windows.window_mut(id)?;
        let grabbed = (pointer - f64::from(frame.x0)) / f64::from(frame.width());
        window.position = (
            (pointer - grabbed * f64::from(window.size.0)).round() as i32,
            frame.y0 + bar,
        );
        let size = window.size;
        self.damaged = true;
        self.finish_morph(id, start);
        Some(size)
    }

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
        let mut members = vec![snap.zone];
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
                    .any(|zone| !zone.intersect(candidate.zone).is_empty())
            {
                continue;
            }
            members.push(candidate.zone);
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
            let raised = self.windows.stack.remove(index);
            self.windows.stack.push(raised);
            self.set_minimized(&member, false);
        }
    }
}
