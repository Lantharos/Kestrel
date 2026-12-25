use wayland_server::backend::ObjectId;

use crate::rect::Rect;
use crate::state::State;
use crate::windows::Window;
use crate::windows::decoration::{with_bar, without_bar};
use crate::windows::grab::scaled;

const CASCADE_FUZZ: i32 = 15;
const CASCADE_INTERVAL: i32 = 50;
const CASCADE_STEP: i32 = 50;
const ROOMY_SHARE: f64 = 0.8;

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

fn overlaps(rect: Rect, others: &[Rect]) -> bool {
    others
        .iter()
        .any(|other| !rect.intersect(*other).is_empty())
}

fn centered_corner(area: Rect, size: (i32, i32)) -> (i32, i32) {
    (
        area.x0 + area.width() / 2 - size.0 / 2,
        area.y0 + area.height() / 2 - size.1 / 2,
    )
}

fn next_cascade(area: Rect, others: &[Rect], size: (i32, i32), centered: bool) -> (i32, i32) {
    let (center_x, center_y) = centered_corner(area, size);
    let mut sorted = others.to_vec();
    if centered {
        let corner = (
            area.width() / 2 - size.0 / 2,
            area.height() / 2 - size.1 / 2,
        );
        sorted.sort_by_key(|frame| {
            let (x, y) = (frame.x0 - area.x0, frame.y0 - area.y0);
            (corner.0 - x).pow(2) + (corner.1 - y).pow(2)
        });
    } else {
        sorted.sort_by_key(|frame| (frame.x0 - area.x0).pow(2) + (frame.y0 - area.y0).pow(2));
    }
    let origin_x = if centered { center_x } else { area.x0.max(0) };
    let origin_y = if centered { center_y } else { area.y0 }.max(0);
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

fn first_fit(area: Rect, others: &[Rect], size: (i32, i32)) -> Option<(i32, i32)> {
    let rect = |x: i32, y: i32| Rect::new(x, y, size.0, size.1);
    let start = rect(
        area.x0 + (area.width() % (size.0 + 1)) / 2,
        area.y0 + (area.height() % (size.1 + 1)) / 3,
    );
    if fits(area, start) && !overlaps(start, others) {
        return Some((start.x0, start.y0));
    }
    let mut below = others.to_vec();
    below.sort_by_key(|frame| (frame.y0, frame.x0));
    let mut beside = others.to_vec();
    beside.sort_by_key(|frame| (frame.x0, frame.y0));
    below
        .iter()
        .map(|frame| rect(frame.x0, frame.y1))
        .chain(beside.iter().map(|frame| rect(frame.x1, frame.y0)))
        .find(|candidate| fits(area, *candidate) && !overlaps(*candidate, others))
        .map(|found| (found.x0, found.y0))
}

impl Window {
    fn size_within(&self, frame: Rect, area: Rect) -> (i32, i32) {
        let bar = self.framed_bar_height();
        if frame.width() > area.width() || frame.height() + bar > area.height() {
            self.constrained(
                frame.width().min(area.width()),
                frame.height().min(area.height() - bar),
            )
        } else {
            (frame.width(), frame.height())
        }
    }

    pub(crate) fn carry(&mut self, frame: Rect, from: Rect, to: Rect) {
        let bar = self.framed_bar_height();
        let moved = self.carried(frame, from, to);
        self.position = (moved.x0, moved.y0);
        if (moved.width(), moved.height()) != (frame.width(), frame.height()) {
            self.size = (moved.width(), moved.height());
        }
        self.restore = self.restore.map(|rect| self.carried(rect, from, to));
        self.floating = self
            .floating
            .map(|outer| with_bar(self.carried(without_bar(outer, bar), from, to), bar));
        self.tile_output = None;
        self.refit_snap(to);
        let Some(snapped) = self.snapped else {
            return;
        };
        let tile = without_bar(snapped.tile, bar);
        if self.maximized || self.fullscreen {
            self.restore = Some(tile);
        } else {
            self.position = (tile.x0, tile.y0);
            self.size = (tile.width(), tile.height());
        }
    }

    pub(in crate::windows) fn carried(&self, frame: Rect, from: Rect, to: Rect) -> Rect {
        let bar = self.framed_bar_height();
        let (width, height) = self.size_within(frame, to);
        let along = |at: i32, free: i32, next: i32| {
            if free > 0 {
                scaled(at.clamp(0, free), free, next.max(0))
            } else {
                next.max(0) / 2
            }
        };
        let x = along(
            frame.x0 - from.x0,
            from.width() - frame.width(),
            to.width() - width,
        );
        let y = along(
            frame.y0 - bar - from.y0,
            from.height() - frame.height() - bar,
            to.height() - height - bar,
        );
        Rect::new(to.x0 + x, to.y0 + bar + y, width, height)
    }
}

impl State {
    pub(crate) fn fit_floating_windows(&mut self) {
        let mut changed = false;
        for index in 0..self.windows.stack.len() {
            let window = &self.windows.stack[index];
            if !window.mapped || window.resizing() || !window.listed() {
                continue;
            }
            if let Some(floating) = window.floating {
                let bar = window.framed_bar_height();
                if let Some(fitted) = self.fitted(window, without_bar(floating, bar)) {
                    self.windows.stack[index].floating = Some(with_bar(fitted, bar));
                    changed = true;
                }
            }
            let window = &self.windows.stack[index];
            if window.tile_output.is_some() || window.snapped.is_some() {
                continue;
            }
            if window.maximized || window.fullscreen {
                if let Some(fitted) = window.restore.and_then(|rect| self.fitted(window, rect)) {
                    self.windows.stack[index].restore = Some(fitted);
                    changed = true;
                }
                continue;
            }
            let Some(fitted) = self
                .windows
                .frame(window, &self.surfaces)
                .and_then(|frame| self.fitted(window, frame))
            else {
                continue;
            };
            let window = &mut self.windows.stack[index];
            let position = (fitted.x0, fitted.y0);
            let size = (fitted.width(), fitted.height());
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

    fn fitted(&self, window: &Window, frame: Rect) -> Option<Rect> {
        let bar = window.framed_bar_height();
        let outer = with_bar(frame, bar);
        let output = self.output_for(outer)?;
        let area = output.usable;
        if area.is_empty()
            || fits(area, outer)
            || self.outputs.iter().any(|other| {
                other.key() != output.key() && !outer.intersect(other.rect()).is_empty()
            })
        {
            return None;
        }
        let (width, height) = window.size_within(frame, area);
        let (x, y) = fit_position(area, (frame.x0, frame.y0), (width, height), bar);
        Some(Rect::new(x, y, width, height))
    }

    pub(crate) fn arrange_as_asked(&mut self, id: &ObjectId, asked: Rect, moved: bool) {
        let held = self
            .windows
            .grab
            .as_ref()
            .is_some_and(|grab| grab.window() == id);
        let Some(window) = self.windows.window(id).filter(|window| {
            !held
                && !window.maximized
                && !window.fullscreen
                && window.snapped.is_none()
                && window.tile_output.is_none()
        }) else {
            return;
        };
        let size = (asked.width(), asked.height());
        let mut position = window.position;
        if moved {
            let reachable = self
                .outputs
                .iter()
                .any(|output| !asked.intersect(output.rect()).is_empty());
            let near = if reachable {
                asked
            } else {
                self.target_frame(id).unwrap_or(asked)
            };
            let usable = self.output_rects_for(near).1;
            position = fit_position(usable, (asked.x0, asked.y0), size, window.bar_height());
        }
        let window = self.windows.window_mut(id).expect("checked above");
        window.position = position;
        window.size = size;
        self.damaged = true;
    }

    fn owner_frame(&self, window: &Window) -> Option<Rect> {
        self.window_frame(window.parent.as_ref()?)
    }

    pub(super) fn opening_area(&self, window: &Window, (width, height): (i32, i32)) -> Rect {
        let near = window
            .requested
            .map(|(x, y)| Rect::new(x, y, width, height))
            .or_else(|| self.owner_frame(window));
        match near {
            Some(near) => self.output_rects_for(near).1,
            None => self.pointer_output_rects().1,
        }
    }

    pub(super) fn place_new(&self, new: &Window, outer: (i32, i32), usable: Rect) -> (i32, i32) {
        if let Some(parent) = self.owner_frame(new) {
            let x = parent.x0 + parent.width() / 2 - outer.0 / 2;
            let y = parent.y0 + (parent.height() - outer.1) / 3;
            return fit_position(usable, (x, y), outer, 0);
        }
        let others: Vec<Rect> = self
            .windows
            .stack
            .iter()
            .filter(|window| window.surface != new.surface && window.visible() && !window.dialog())
            .filter_map(|window| self.window_frame(&window.surface))
            .collect();
        if self.center_new_windows {
            return next_cascade(usable, &others, outer, true);
        }
        first_fit(usable, &others, outer)
            .unwrap_or_else(|| next_cascade(usable, &others, outer, false))
    }

    pub(super) fn wants_auto_maximize(
        &self,
        window: &Window,
        outer: (i32, i32),
        usable: Rect,
    ) -> bool {
        let resizable = window.max_size.0 <= 0
            || window.max_size.1 <= 0
            || window.max_size.0 > window.min_size.0
            || window.max_size.1 > window.min_size.1;
        self.auto_maximize
            && !window.fullscreen
            && resizable
            && window.parent.is_none()
            && f64::from(outer.0) * f64::from(outer.1)
                > f64::from(usable.width()) * f64::from(usable.height()) * ROOMY_SHARE
    }

    pub(super) fn open_maximized(&mut self, id: &ObjectId, usable: Rect) {
        self.set_maximized(id, true);
        let Some(window) = self.windows.window_mut(id) else {
            return;
        };
        let Some(asked) = window.restore.filter(|_| window.maximized) else {
            return;
        };
        let bar = window.bar_height();
        let share = |length: i32| (f64::from(length) * ROOMY_SHARE) as i32;
        let (width, height) = window.constrained(
            asked.width().min(share(usable.width())),
            asked.height().min(share(usable.height()) - bar),
        );
        let (x, y) = centered_corner(usable, (width, height + bar));
        let (x, y) = fit_position(usable, (x, y + bar), (width, height), bar);
        window.restore = Some(Rect::new(x, y, width, height));
    }
}
