use wayland_server::backend::ObjectId;

use crate::rect::Rect;
use crate::state::State;

pub(crate) const LAYER_BACKGROUND: u32 = 0;
pub(crate) const LAYER_BOTTOM: u32 = 1;
pub(crate) const LAYER_TOP: u32 = 2;
pub(crate) const LAYER_OVERLAY: u32 = 3;

const TOP: u32 = 1;
const BOTTOM: u32 = 2;
const LEFT: u32 = 4;
const RIGHT: u32 = 8;

pub(crate) const KEYBOARD_EXCLUSIVE: u32 = 1;

#[derive(Clone, Copy, Default, PartialEq)]
pub(crate) struct LayerState {
    pub(crate) layer: u32,
    pub(crate) size: (i32, i32),
    pub(crate) anchor: u32,
    pub(crate) exclusive_zone: i32,
    pub(crate) exclusive_edge: u32,
    pub(crate) margin: [i32; 4],
    pub(crate) keyboard: u32,
}

impl LayerState {
    fn exclusive_edge(&self) -> Option<u32> {
        if self.exclusive_edge != 0 {
            return Some(self.exclusive_edge);
        }
        match self.anchor {
            TOP | 13 => Some(TOP),
            BOTTOM | 14 => Some(BOTTOM),
            LEFT | 7 => Some(LEFT),
            RIGHT | 11 => Some(RIGHT),
            _ => None,
        }
    }

    fn place(&self, bounds: Rect) -> Rect {
        let [top, right, bottom, left] = self.margin;
        let along = |start: i32,
                     end: i32,
                     size: i32,
                     near: bool,
                     far: bool,
                     near_margin: i32,
                     far_margin: i32| {
            let size = if size == 0 {
                end - start - near_margin - far_margin
            } else {
                size
            };
            let position = match (near, far) {
                (true, false) => start + near_margin,
                (false, true) => end - far_margin - size,
                (true, true) => {
                    start + near_margin + (end - start - near_margin - far_margin - size) / 2
                }
                (false, false) => start + (end - start - size) / 2,
            };
            (position, size.max(0))
        };
        let (x, width) = along(
            bounds.x0,
            bounds.x1,
            self.size.0,
            self.anchor & LEFT != 0,
            self.anchor & RIGHT != 0,
            left,
            right,
        );
        let (y, height) = along(
            bounds.y0,
            bounds.y1,
            self.size.1,
            self.anchor & TOP != 0,
            self.anchor & BOTTOM != 0,
            top,
            bottom,
        );
        Rect::new(x, y, width, height)
    }
}

impl State {
    pub(crate) fn arrange(&mut self) {
        let output = self.output.rect();
        let mut usable = output;
        let mut placements = Vec::with_capacity(self.windows.layers.len());
        for layer in &self.windows.layers {
            let state = &layer.current;
            if !layer.committed || state.exclusive_zone <= 0 {
                continue;
            }
            let rect = state.place(usable);
            placements.push((layer.surface.clone(), rect));
            let zone = state.exclusive_zone;
            let [top, right, bottom, left] = state.margin;
            match state.exclusive_edge() {
                Some(TOP) => usable.y0 += zone + top,
                Some(BOTTOM) => usable.y1 -= zone + bottom,
                Some(LEFT) => usable.x0 += zone + left,
                Some(RIGHT) => usable.x1 -= zone + right,
                _ => {}
            }
        }
        for layer in &self.windows.layers {
            let state = &layer.current;
            if !layer.committed || state.exclusive_zone > 0 {
                continue;
            }
            let bounds = if state.exclusive_zone < 0 {
                output
            } else {
                usable
            };
            placements.push((layer.surface.clone(), state.place(bounds)));
        }
        for (surface, rect) in placements {
            self.place_layer(&surface, rect);
        }
        if usable != self.windows.usable {
            self.windows.usable = usable;
            self.fit_windows();
        }
        self.damaged = true;
    }

    fn place_layer(&mut self, surface: &ObjectId, rect: Rect) {
        let serial = self.next_serial();
        let Some(layer) = self.windows.layer_mut(surface) else {
            return;
        };
        layer.rect = rect;
        let size = (rect.width(), rect.height());
        if layer.configured_size != Some(size) {
            layer.configured_size = Some(size);
            layer
                .resource
                .configure(serial, size.0 as u32, size.1 as u32);
        }
    }

    pub(crate) fn layer_committed(&mut self, id: &ObjectId) {
        let has_content = self
            .surfaces
            .get(id)
            .is_some_and(|surface| surface.content.is_some());
        let Some(layer) = self.windows.layer_mut(id) else {
            return;
        };
        let changed = layer.current != layer.pending || !layer.committed;
        layer.current = layer.pending;
        layer.committed = true;
        let was_mapped = layer.mapped;
        layer.mapped = has_content && layer.configured_size.is_some();
        let mapped_changed = was_mapped != layer.mapped;
        if was_mapped && !has_content {
            layer.committed = false;
            layer.configured_size = None;
        }
        if changed || mapped_changed {
            self.arrange();
            self.refocus();
        }
        self.damaged = true;
    }
}
