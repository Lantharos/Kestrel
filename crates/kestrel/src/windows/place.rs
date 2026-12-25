use wayland_server::backend::ObjectId;

use crate::rect::Rect;
use crate::state::State;

const CASCADE_FUZZ: i32 = 15;
const CASCADE_INTERVAL: i32 = 50;
const CASCADE_STEP: i32 = 50;
const AUTO_MAXIMIZE_SHARE: f64 = 0.8;

fn fits(area: Rect, rect: Rect) -> bool {
    rect.x0 >= area.x0 && rect.y0 >= area.y0 && rect.x1 <= area.x1 && rect.y1 <= area.y1
}

pub(super) fn fit_position(
    area: Rect,
    (x, y): (i32, i32),
    (width, height): (i32, i32),
    bar: i32,
) -> (i32, i32) {
    let top = area.y0 + bar;
    (
        x.clamp(area.x0, (area.x1 - width).max(area.x0)),
        y.clamp(top, (area.y1 - height).max(top)),
    )
}

fn centered_corner(area: Rect, size: (i32, i32)) -> (i32, i32) {
    (
        area.x0 + area.width() / 2 - size.0 / 2,
        area.y0 + area.height() / 2 - size.1 / 2,
    )
}

fn next_cascade(area: Rect, others: &[Rect], size: (i32, i32)) -> (i32, i32) {
    let (origin_x, center_y) = centered_corner(area, size);
    let corner = (
        area.width() / 2 - size.0 / 2,
        area.height() / 2 - size.1 / 2,
    );
    let mut sorted = others.to_vec();
    sorted.sort_by_key(|frame| {
        let (x, y) = (frame.x0 - area.x0, frame.y0 - area.y0);
        (corner.0 - x).pow(2) + (corner.1 - y).pow(2)
    });
    let origin_y = center_y.max(0);
    let (mut x, mut y) = (origin_x, origin_y);
    let mut stage = 0;
    let mut index = 0;
    while let Some(frame) = sorted.get(index) {
        index += 1;
        if (frame.x0 - x).abs() >= CASCADE_FUZZ || (frame.y0 - y).abs() >= CASCADE_FUZZ {
            continue;
        }
        x = frame.x0 + CASCADE_STEP;
        y = frame.y0 + CASCADE_STEP;
        if x + size.0 > area.x1 || x < area.x0 || y + size.1 > area.y1 {
            stage += 1;
            x = origin_x + CASCADE_INTERVAL * stage;
            y = origin_y;
            if x + size.0 < area.x1 && x >= area.x0 {
                index = 0;
                continue;
            }
            x = origin_x;
            break;
        }
    }
    (x, y)
}

impl State {
    pub(crate) fn fit_floating_windows(&mut self) {
        let mut changed = false;
        for index in 0..self.windows.stack.len() {
            let window = &self.windows.stack[index];
            if !window.mapped
                || window.maximized
                || window.fullscreen
                || window.resizing
                || window.tile_output.is_some()
                || window.snapped.is_some()
                || !window.listed()
            {
                continue;
            }
            let Some(frame) = self.windows.frame(window, &self.surfaces) else {
                continue;
            };
            let outer = window.outer(frame);
            let Some(output) = self.output_for(outer) else {
                continue;
            };
            let area = output.usable;
            if area.is_empty()
                || fits(area, outer)
                || self.outputs.iter().any(|other| {
                    other.key() != output.key() && !outer.intersect(other.rect()).is_empty()
                })
            {
                continue;
            }
            let bar = window.bar_height();
            let size = if outer.width() > area.width() || outer.height() > area.height() {
                window.constrained(
                    frame.width().min(area.width()),
                    frame.height().min(area.height() - bar),
                )
            } else {
                window.committed_size
            };
            let position = fit_position(area, window.position, size, bar);
            let window = &mut self.windows.stack[index];
            changed |= window.position != position;
            window.position = position;
            if size != window.committed_size && size != window.size {
                window.size = size;
                let id = window.surface.clone();
                self.configure_window(&id);
            }
        }
        if changed {
            self.recovery.windows_changed();
        }
    }

    pub(crate) fn place_new(&self, id: &ObjectId, outer: (i32, i32)) -> (i32, i32) {
        let usable = self.pointer_output_rects().1;
        if let Some(parent) = self
            .windows
            .window(id)
            .and_then(|window| window.parent.as_ref())
            .and_then(|parent| self.window_frame(parent))
        {
            let x = parent.x0 + parent.width() / 2 - outer.0 / 2;
            let y = parent.y0 + (parent.height() - outer.1) / 3;
            return fit_position(usable, (x, y), outer, 0);
        }
        let others: Vec<Rect> = self
            .windows
            .stack
            .iter()
            .filter(|window| window.surface != *id && window.visible() && !window.dialog())
            .filter_map(|window| self.window_frame(&window.surface))
            .collect();
        next_cascade(usable, &others, outer)
    }

    pub(crate) fn wants_auto_maximize(&self, id: &ObjectId, outer: (i32, i32)) -> bool {
        let usable = self.pointer_output_rects().1;
        let Some(window) = self.windows.window(id) else {
            return false;
        };
        let resizable = window.max_size.0 <= 0
            || window.max_size.1 <= 0
            || window.max_size.0 > window.min_size.0
            || window.max_size.1 > window.min_size.1;
        !window.fullscreen
            && resizable
            && window.parent.is_none()
            && f64::from(outer.0) * f64::from(outer.1)
                > f64::from(usable.width()) * f64::from(usable.height()) * AUTO_MAXIMIZE_SHARE
    }
}
