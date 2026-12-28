use wayland_server::backend::ObjectId;

use crate::output::Output;
use crate::rect::Rect;
use crate::state::State;
use crate::windows::LayerSurface;

pub(crate) const LAYER_BACKGROUND: u32 = 0;
pub(crate) const LAYER_BOTTOM: u32 = 1;
pub(crate) const LAYER_TOP: u32 = 2;
pub(crate) const LAYER_OVERLAY: u32 = 3;

const TOP: u32 = 1;
const BOTTOM: u32 = 2;
const LEFT: u32 = 4;
const RIGHT: u32 = 8;

pub(crate) const KEYBOARD_EXCLUSIVE: u32 = 1;
pub(crate) const KEYBOARD_ON_DEMAND: u32 = 2;

#[derive(Clone, Copy, Default, PartialEq)]
pub(crate) struct LayerState {
    pub(crate) layer: u32,
    pub(crate) size: (i32, i32),
    pub(crate) anchor: u32,
    pub(crate) exclusive_zone: i32,
    pub(crate) exclusive_edge: u32,
    pub(crate) margin: [i32; 4],
    pub(crate) keyboard: u32,
    pub(crate) acked: u32,
}

impl LayerState {
    pub(super) fn reserves_bottom_overlay(&self) -> bool {
        self.layer == LAYER_OVERLAY
            && self.exclusive_zone > 0
            && self.exclusive_edge() == Some(BOTTOM)
    }

    pub(crate) fn exclusive_edge(&self) -> Option<u32> {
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

impl LayerSurface {
    /// Moves to where the size drawn since `acked` belongs, so a surface never shows its old size
    /// in its new place.
    fn arrive(&mut self, acked: u32) -> bool {
        let Some(index) = self.moving.iter().position(|(serial, _)| *serial == acked) else {
            return false;
        };
        let (_, origin) = self
            .moving
            .drain(..=index)
            .next_back()
            .expect("the range has the size that was drawn");
        let moved = self.origin != origin;
        self.origin = origin;
        moved
    }
}

impl State {
    pub(crate) fn arrange(&mut self) {
        let fallback = self.outputs.first().map(|output| output.key());
        for layer in &mut self.windows.layers {
            layer.output = layer.output.or(fallback);
        }
        let mut placements = Vec::with_capacity(self.windows.layers.len());
        let mut usable_areas = Vec::with_capacity(self.outputs.len());
        for output in &self.outputs {
            let key = Some(output.key());
            let on_output = self
                .windows
                .layers
                .iter()
                .filter(|layer| layer.committed && !layer.closed && layer.output == key);
            let bounds = output.rect();
            let mut usable = bounds;
            let mut reserving: Vec<_> = on_output
                .clone()
                .filter(|layer| layer.current.exclusive_zone > 0)
                .collect();
            reserving.sort_by_key(|layer| layer.current.layer);
            for layer in reserving {
                let state = &layer.current;
                placements.push((layer.surface.clone(), state.place(usable)));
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
            for layer in on_output.filter(|layer| layer.current.exclusive_zone <= 0) {
                let state = &layer.current;
                let area = if state.exclusive_zone < 0 {
                    bounds
                } else {
                    usable
                };
                placements.push((layer.surface.clone(), state.place(area)));
            }
            usable_areas.push(usable);
        }
        for (surface, rect) in placements {
            self.place_layer(&surface, rect);
        }
        let mut changed = false;
        for (output, usable) in self.outputs.iter_mut().zip(usable_areas) {
            changed |= output.usable != usable;
            output.usable = usable;
        }
        if changed {
            self.fit_windows();
            self.workspaces.dirty = true;
        }
        self.configure_lock_surfaces();
        self.lift_for_text();
        self.damaged = true;
    }

    pub(crate) fn clear_layers_from(&mut self, key: u32) {
        for layer in &mut self.windows.layers {
            if layer.output != Some(key) || layer.closed {
                continue;
            }
            if layer.roaming {
                layer.output = None;
            } else {
                layer.closed = true;
                layer.mapped = false;
                layer.resource.closed();
            }
        }
    }

    fn place_layer(&mut self, surface: &ObjectId, rect: Rect) {
        let serial = self.next_serial();
        let Some(layer) = self.windows.layer_mut(surface) else {
            return;
        };
        layer.rect = rect;
        let (size, origin) = ((rect.width(), rect.height()), (rect.x0, rect.y0));
        let resized = layer.configured_size != Some(size);
        if !layer.mapped {
            layer.moving.clear();
            layer.origin = origin;
        } else if resized {
            layer.moving.push((serial, origin));
        } else if let Some((_, target)) = layer.moving.last_mut() {
            *target = origin;
        } else {
            layer.origin = origin;
        }
        if resized {
            layer.configured_size = Some(size);
            layer
                .resource
                .configure(serial, size.0 as u32, size.1 as u32);
        }
    }

    fn roaming_output(&self, layer: &LayerSurface) -> Option<u32> {
        self.types_text(layer)
            .then(|| self.typing_output())
            .flatten()
            .or_else(|| self.output_at(self.seat.position).map(Output::key))
    }

    fn typing_output(&self) -> Option<u32> {
        let focus = self
            .active_text_input()
            .and_then(|input| input.focus.as_ref())
            .or(self.seat.keyboard_focus.as_ref())?;
        let root = self.windows.root_of(&self.root_surface(focus));
        match self
            .windows
            .layers
            .iter()
            .find(|layer| layer.surface == root)
        {
            Some(layer) => layer.output,
            None => self.output_for(self.window_frame(&root)?).map(Output::key),
        }
    }

    pub(crate) fn layer_committed(
        &mut self,
        id: &ObjectId,
        state: Option<LayerState>,
        detached: bool,
    ) {
        let has_content = self
            .surfaces
            .get(id)
            .is_some_and(|surface| surface.content.is_some());
        let chosen = self
            .windows
            .layers
            .iter()
            .find(|layer| layer.surface == *id && layer.roaming && !layer.committed)
            .and_then(|layer| self.roaming_output(layer));
        let Some(layer) = self.windows.layer_mut(id) else {
            return;
        };
        layer.output = chosen.or(layer.output);
        let state = state.unwrap_or(layer.current);
        let acked = LayerState {
            acked: state.acked,
            ..layer.current
        };
        let changed = acked != state || !layer.committed;
        let moved = layer.arrive(state.acked);
        layer.current = state;
        layer.committed = true;
        let was_mapped = layer.mapped;
        layer.mapped = has_content && layer.configured_size.is_some() && !layer.closed;
        let mapped_changed = was_mapped != layer.mapped;
        let takes_keyboard = !was_mapped
            && layer.mapped
            && layer.current.layer == LAYER_OVERLAY
            && layer.current.keyboard == KEYBOARD_EXCLUSIVE;
        let takes_focus = !was_mapped
            && layer.mapped
            && layer.current.layer >= LAYER_TOP
            && layer.current.keyboard == KEYBOARD_ON_DEMAND;
        if !has_content && (was_mapped || detached) {
            layer.committed = false;
            layer.configured_size = None;
        }
        if takes_keyboard {
            self.dismiss_grabbed_popups();
        }
        if takes_focus {
            self.windows.focused_layer = Some(id.clone());
        }
        if changed || mapped_changed {
            self.arrange();
        }
        if changed || mapped_changed || moved {
            self.refocus();
        }
        self.damaged = true;
    }
}

impl State {
    pub(crate) fn focus_layer(&mut self, id: &ObjectId) {
        let focusable = self.windows.layers.iter().any(|layer| {
            layer.surface == *id
                && layer.mapped
                && layer.current.layer >= LAYER_TOP
                && layer.current.keyboard == KEYBOARD_ON_DEMAND
        });
        if focusable {
            self.windows.focused_layer = Some(id.clone());
            self.refocus();
        }
    }
}
