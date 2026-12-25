use kestrel_protocols::toplevel_control::server::kestrel_toplevel_control_v1::Arrangement;
use wayland_server::{Resource, backend::ObjectId};

use crate::rect::Rect;
use crate::state::State;
use crate::windows::Window;

#[derive(Default)]
pub(crate) struct Grid {
    pub(crate) base: (i32, i32),
    pub(crate) increment: (i32, i32),
}

impl Grid {
    fn units(&self, size: (i32, i32)) -> (i32, i32) {
        let (w, h) = self.increment;
        if w <= 1 && h <= 1 {
            return (0, 0);
        }
        (
            size.0.saturating_sub(self.base.0).max(0) / w.max(1),
            size.1.saturating_sub(self.base.1).max(0) / h.max(1),
        )
    }
}

impl Window {
    fn can_tile(&self) -> bool {
        self.listed()
            && !self.modal
            && !self.dialog()
            && self.sheet.is_none()
            && (self.max_size.0 == 0 || self.max_size.0 > self.min_size.0)
            && (self.max_size.1 == 0 || self.max_size.1 > self.min_size.1)
    }

    pub(in crate::windows) fn constrained(&self, width: i32, height: i32) -> (i32, i32) {
        let axis = |value: i32, min: i32, max: i32, base: i32, step: i32| {
            let clamp = |v: i32| v.clamp(min.max(1), if max > 0 { max.max(min) } else { i32::MAX });
            let value = clamp(value);
            if step <= 1 {
                return value;
            }
            clamp(value.saturating_sub(value.saturating_sub(base).rem_euclid(step)))
        };
        (
            axis(
                width,
                self.min_size.0,
                self.max_size.0,
                self.grid.base.0,
                self.grid.increment.0,
            ),
            axis(
                height,
                self.min_size.1,
                self.max_size.1,
                self.grid.base.1,
                self.grid.increment.1,
            ),
        )
    }

    pub(super) fn bounds(&self) -> Rect {
        self.outer(Rect::new(
            self.position.0,
            self.position.1,
            self.size.0,
            self.size.1,
        ))
    }
}

impl State {
    pub(crate) fn sync_work_areas(&mut self) {
        for index in 0..self.windows.stack.len() {
            let window = &self.windows.stack[index];
            if !window.mapped {
                continue;
            }
            let Some(output) = window
                .tile_output
                .and_then(|key| self.output(key))
                .or_else(|| {
                    self.output_for(
                        self.windows
                            .frame(window, &self.surfaces)
                            .map_or_else(|| window.bounds(), |rect| window.outer(rect)),
                    )
                })
            else {
                continue;
            };
            let area = output.usable.translate(-output.origin.0, -output.origin.1);
            let tileable = window.can_tile();
            if window.work_area == Some((area, tileable)) {
                continue;
            }
            let window = &mut self.windows.stack[index];
            window.work_area = Some((area, tileable));
            for control in window
                .listing
                .controls
                .all()
                .iter()
                .filter(|c| c.version() >= 10)
            {
                control.work_area(
                    area.x0,
                    area.y0,
                    area.width(),
                    area.height(),
                    u32::from(tileable),
                );
            }
        }
    }

    pub(super) fn tell_interaction(&self, id: &ObjectId, edges: u32) {
        let Some(window) = self.windows.window(id) else {
            return;
        };
        let frame = if window.resizing {
            window.bounds()
        } else {
            self.window_frame(id).unwrap_or_else(|| window.bounds())
        };
        let (output, _) = self.output_rects_for(frame);
        let (columns, rows) = if window.resizing {
            window.grid.units(window.size)
        } else {
            (0, 0)
        };
        for control in window
            .listing
            .controls
            .all()
            .iter()
            .filter(|c| c.version() >= 10)
        {
            control.interaction(
                edges,
                frame.x0 - output.x0,
                frame.y0 - output.y0,
                frame.width(),
                frame.height(),
                columns,
                rows,
            );
        }
    }

    pub(crate) fn snap_half(&mut self, id: &ObjectId, right: bool) {
        let Some(window) = self.windows.window(id) else {
            return;
        };
        let (output, usable) = self.window_rects(window);
        let split = usable.width() / 2;
        let (left, width) = if right {
            (split, usable.width() - split)
        } else {
            (0, split)
        };
        let tile = Rect::new(usable.x0 + left, usable.y0, width, usable.height());
        if !window.maximized && window.snapped.is_some_and(|snap| snap.tile == tile) {
            self.unsnap(id);
        } else {
            self.arrange_toplevel(
                id,
                Arrangement::Snap,
                [
                    tile.x0 - output.x0,
                    tile.y0 - output.y0,
                    width,
                    tile.height(),
                ],
            );
        }
    }

    pub(crate) fn unsnap(&mut self, id: &ObjectId) {
        let Some(window) = self.windows.window(id) else {
            return;
        };
        let Some(snap) = window.snapped.filter(|_| !window.fullscreen) else {
            return;
        };
        let start = self.begin_morph(id, None);
        let window = self.windows.window_mut(id).expect("window is present");
        window.snapped = None;
        let (width, height) = snap.restore;
        let centered = Rect::new(
            snap.tile.x0 + (snap.tile.width() - width) / 2,
            snap.tile.y0 + (snap.tile.height() - height) / 2,
            width,
            height,
        );
        let frame = window.carried(centered, snap.area, snap.area);
        window.size = (frame.width(), frame.height());
        window.position = (frame.x0, frame.y0);
        self.configure_window(id);
        self.finish_morph(id, start);
        self.recovery.windows_changed();
        self.damaged = true;
    }

    pub(crate) fn arrange_toplevel(
        &mut self,
        id: &ObjectId,
        mode: Arrangement,
        [x, y, w, h]: [i32; 4],
    ) {
        let Some(window) = self.windows.window(id) else {
            return;
        };
        if self.lock.locked
            || self
                .windows
                .grab
                .as_ref()
                .is_some_and(|grab| grab.window() == id)
        {
            return;
        }
        let Some(frame) = self.window_frame(id) else {
            return;
        };
        let Some(display) = window
            .tile_output
            .and_then(|key| self.output(key))
            .or_else(|| self.output_for(frame))
        else {
            return;
        };
        let (output, usable, key) = (display.rect(), display.usable, display.key());
        let mut tile = match mode {
            Arrangement::KeyboardMove | Arrangement::KeyboardResize => {
                return self.start_window_keys(id, mode == Arrangement::KeyboardResize);
            }
            Arrangement::Float => {
                let Some(window) = self.windows.window_mut(id) else {
                    return;
                };
                window.parked = false;
                window.tile_output = None;
                let Some(frame) = window.floating.take() else {
                    return;
                };
                if window.maximized || window.fullscreen {
                    return;
                }
                frame
            }
            Arrangement::Park => {
                if window.can_tile()
                    && !window.maximized
                    && !window.fullscreen
                    && let Some(window) = self.windows.window_mut(id)
                {
                    window.floating.get_or_insert(frame);
                    window.parked = true;
                    window.tile_output = Some(key);
                    self.damaged = true;
                }
                return;
            }
            Arrangement::Snap | Arrangement::Tile => {
                if !window.can_tile()
                    || window.fullscreen
                    || !(1..=65535).contains(&w)
                    || !(1..=65535).contains(&h)
                    || x.unsigned_abs() > 65535
                    || y.unsigned_abs() > 65535
                {
                    return;
                }
                if window.maximized {
                    if mode == Arrangement::Tile {
                        return;
                    }
                    self.set_maximized(id, false);
                }
                let tile = Rect::new(x + output.x0, y + output.y0, w, h);
                if tile.intersect(usable).is_empty() {
                    return;
                }
                tile
            }
            _ => return,
        };
        let Some(window) = self.windows.window_mut(id) else {
            return;
        };
        let bar = window.bar_height();
        let size = window.constrained(tile.width(), tile.height() - bar);
        tile = Rect::new(tile.x0, tile.y0, size.0, size.1 + bar);
        let restore = window.snapped.map_or_else(
            || {
                if window.size.0 > 0 && window.size.1 > 0 {
                    window.size
                } else {
                    (frame.width(), frame.height() - bar)
                }
            },
            |snap| snap.restore,
        );
        if mode == Arrangement::Tile {
            window.tile_output = Some(key);
            if window.floating.is_some() && window.size == size {
                window.position = (tile.x0, tile.y0 + bar);
                window.parked = false;
                self.damaged = true;
                self.recovery.windows_changed();
                return;
            }
            window.floating.get_or_insert(frame);
        }
        window.parked = false;
        if mode == Arrangement::Snap {
            window.floating = None;
            self.snap(id, tile, restore, None);
        } else {
            let start = self.begin_morph(id, None);
            let Some(window) = self.windows.window_mut(id) else {
                return;
            };
            window.snapped = None;
            window.position = (tile.x0, tile.y0 + bar);
            window.size = size;
            self.configure_window(id);
            self.finish_morph(id, start);
            self.damaged = true;
        }
        self.windows.restack();
        self.recovery.windows_changed();
    }
}
