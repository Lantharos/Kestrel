use wayland_server::Resource;
use wayland_server::backend::ObjectId;
use wayland_server::protocol::wl_pointer::{Axis, AxisRelativeDirection, AxisSource, ButtonState};

use crate::output::travel;
use crate::rect::Rect;
use crate::seat::{Cursor, DEFAULT_SHAPE, Motion};
use crate::state::State;
use crate::windows::{KEYBOARD_EXCLUSIVE, KEYBOARD_ON_DEMAND};

pub(crate) enum AxisEvent {
    Value { time: u32, axis: u32, value: f64 },
    Source(u32),
    Stop { time: u32, axis: u32 },
    Value120 { axis: u32, value: i32 },
    Direction { axis: u32, direction: u32 },
}

impl State {
    pub(crate) fn pointer_relative(&mut self, time: u32, motion: Motion) {
        self.send_relative_motion(motion);
        if self.pointer_locked() {
            return;
        }
        let (x, y) = self.seat.position;
        let (dx, dy) = motion.delta;
        let wanted = self.confine((x + dx, y + dy));
        if self
            .outputs
            .iter()
            .any(|output| output.rect().contains(wanted.0, wanted.1))
        {
            return self.pointer_moved(time, wanted);
        }
        let displays: Vec<Rect> = self.outputs.iter().map(|output| output.rect()).collect();
        if let Some(reached) = travel(&displays, (x, y), wanted) {
            self.pointer_moved(time, reached);
        }
    }

    pub(crate) fn pointer_absolute(&mut self, time: u32, (x, y): (f64, f64)) {
        let bounds = self.layout_bounds();
        if bounds.is_empty() {
            return;
        }
        let position = (
            f64::from(bounds.x0) + x * f64::from(bounds.width()),
            f64::from(bounds.y0) + y * f64::from(bounds.height()),
        );
        self.absolute_motion(time, position);
    }

    pub(crate) fn pointer_moved_on(&mut self, output: u32, time: u32, (x, y): (f64, f64)) {
        let Some(shown) = self.outputs.iter().find(|shown| shown.key() == output) else {
            return;
        };
        self.seat.outside_host = false;
        let position = (
            x / shown.scale + f64::from(shown.origin.0),
            y / shown.scale + f64::from(shown.origin.1),
        );
        self.absolute_motion(time, position);
    }

    pub(crate) fn pointer_at(&mut self, time: u32, position: (f64, f64)) {
        if !self.pointer_constrained() {
            return self.pointer_moved(time, position);
        }
        let (x, y) = self.seat.position;
        let delta = (position.0 - x, position.1 - y);
        self.pointer_relative(
            time,
            Motion {
                delta,
                raw: delta,
                micros: u64::from(time) * 1000,
            },
        );
    }

    pub(crate) fn absolute_motion(&mut self, time: u32, position: (f64, f64)) {
        let last = self.seat.host_position.replace(position);
        if !self.pointer_constrained() {
            return self.pointer_moved(time, position);
        }
        if let Some(last) = last {
            let delta = (position.0 - last.0, position.1 - last.1);
            self.pointer_relative(
                time,
                Motion {
                    delta,
                    raw: delta,
                    micros: u64::from(time) * 1000,
                },
            );
        }
    }

    pub(crate) fn pointer_moved(&mut self, time: u32, position: (f64, f64)) {
        self.zoom_follows(position);
        self.pointer_placed(time, position);
    }

    pub(super) fn pointer_placed(&mut self, time: u32, position: (f64, f64)) {
        self.move_held_click(position);
        let from = std::mem::replace(&mut self.seat.position, position);
        self.access_pointer_moved(time, from);
        self.seat.moved_at = time;
        self.cursor_moved = true;
        self.cursor_over_captures();
        if self.board_drag(position) {
            return;
        }
        self.update_constraints();
        if matches!(self.seat.cursor, Cursor::Surface { .. }) && !self.cursor_on_plane {
            self.damaged = true;
        }
        if self.update_selection() {
            return;
        }
        self.follow_x11_drag();
        if self.pointer_dragging() {
            self.drag_motion(time, position);
            if !self.dragging_from_x11() {
                return;
            }
        }
        if self.update_grab() {
            return;
        }
        if self.visual_pointer(0, time, position, "move") {
            return;
        }
        self.send_pointer_position();
        if let Some(focus) = self.seat.pointer_focus.clone() {
            let window = self.windows.root_of(&self.root_surface(&focus));
            self.check_alive(&window);
        }
    }

    pub(crate) fn surfaces_moved_under_pointer(&mut self) {
        self.send_pointer_position();
        if let Some(focus) = self.seat.pointer_focus.clone() {
            for pointer in self.seat.pointers_for(&focus) {
                if pointer.version() >= 5 {
                    pointer.frame();
                }
            }
        }
    }

    pub(crate) fn scene_changed_under_pointer(&mut self, damage: &[Rect]) {
        let (x, y) = self.seat.position;
        if self.seat.buttons == 0
            && !self.dragging()
            && damage.iter().any(|rect| rect.contains(x, y))
        {
            self.refocus_pointer();
        }
    }

    fn send_pointer_position(&mut self) {
        if self.seat.buttons == 0 {
            self.refocus_pointer();
        }
        let Some(focus) = self.seat.pointer_focus.clone() else {
            return;
        };
        let Some((x, y)) = self.client_pointer_position(&focus) else {
            return;
        };
        for pointer in self.seat.pointers_for(&focus) {
            pointer.motion(self.seat.moved_at, x, y);
        }
    }

    pub(crate) fn pointer_left(&mut self) {
        self.corners.cancel();
        self.cancel_click();
        self.seat.outside_host = true;
        self.seat.host_position = None;
        if self.seat.buttons != 0 {
            if self.pointer_dragging() {
                self.cancel_drag();
            }
            if self.touch_grab().is_none() && self.windows.keyboard_grab.is_none() {
                self.finish_grab(true);
            }
            self.seat.buttons = 0;
            self.seat.swallowed.clear();
        }
        self.set_pointer_focus(None);
    }

    fn client_pointer_position(&self, surface: &ObjectId) -> Option<(f64, f64)> {
        self.client_position(surface, self.seat.position)
    }

    pub(crate) fn client_position(
        &self,
        surface: &ObjectId,
        (x, y): (f64, f64),
    ) -> Option<(f64, f64)> {
        let element = self
            .scene
            .elements
            .iter()
            .find(|e| e.surface == *surface && e.copy.is_none())?;
        let origin = element.origin();
        let (x, y) = element.input_point((x, y));
        let scale = f64::from(self.surface_x11_scale(surface));
        Some((
            (x - f64::from(origin.0)) * scale,
            (y - f64::from(origin.1)) * scale,
        ))
    }

    pub(crate) fn refocus_pointer(&mut self) {
        if self.seat.outside_host {
            return;
        }
        let target = self.scene.hit(&self.surfaces, self.seat.position);
        let edge = self.edge_at(target.as_ref());
        match &edge {
            Some(edge) => {
                self.set_pointer_focus(None);
                self.set_cursor(Cursor::Shape(edge.cursor()));
            }
            None => {
                if self.seat.edge.is_some() {
                    self.set_cursor(Cursor::Shape(DEFAULT_SHAPE));
                }
                self.set_pointer_focus(target);
            }
        }
        self.seat.edge = edge;
    }

    pub(crate) fn set_pointer_focus(&mut self, target: Option<ObjectId>) {
        if self.seat.pointer_focus == target {
            return;
        }
        self.cancel_click();
        let serial = self.next_serial();
        if let Some(old) = self.seat.pointer_focus.take()
            && let Some(surface) = self.surfaces.get(&old)
        {
            for pointer in self.seat.pointers_for(&old) {
                pointer.leave(serial, &surface.resource);
                if pointer.version() >= 5 {
                    pointer.frame();
                }
            }
        }
        match &target {
            Some(new) => {
                if let (Some(surface), Some((x, y))) =
                    (self.surfaces.get(new), self.client_pointer_position(new))
                {
                    for pointer in self.seat.pointers_for(new) {
                        pointer.enter(serial, &surface.resource, x, y);
                        if pointer.version() >= 5 {
                            pointer.frame();
                        }
                    }
                }
            }
            None => self.set_cursor(Cursor::Shape(DEFAULT_SHAPE)),
        }
        self.seat.pointer_focus = target;
        self.refresh_cursor_warp();
        self.update_constraints();
    }

    pub(crate) fn pointer_button(&mut self, time: u32, button: u32, pressed: bool) {
        if button == 0x111 && self.point_for_tandem(pressed) {
            return;
        }
        if pressed {
            if self.seat.buttons == 0 {
                self.abandon_x11_drag();
            }
            self.corners.cancel();
            self.activation.pressed();
            self.access_button();
            if !self.lock.locked {
                self.seat.strikes.click();
            }
        }
        if self.pointer_dragging() && !self.dragging_from_x11() {
            if pressed {
                self.seat.buttons += 1;
                if self.windows.keyboard_grab.is_some() {
                    self.end_grab();
                    self.seat.swallowed.push(button);
                    return;
                }
            } else {
                self.seat.buttons = self.seat.buttons.saturating_sub(1);
                if self.seat.buttons == 0 {
                    self.drop_drag();
                }
            }
            return;
        }
        if self.board_button(time, button, pressed, self.seat.position) {
            return;
        }
        if button == 272
            && self.visual_pointer(
                0,
                time,
                self.seat.position,
                if pressed { "down" } else { "up" },
            )
        {
            return;
        }
        if pressed {
            self.cancel_held_shortcuts();
            self.seat.buttons += 1;
            if self.windows.keyboard_grab.is_some() {
                self.end_grab();
                self.seat.swallowed.push(button);
                return;
            }
            if let Some(edge) = self.seat.edge.clone() {
                self.focus(Some(edge.window.clone()));
                self.start_resize(&edge.window, edge.edges);
                return;
            }
            if self.protected_menu().is_some_and(|target| {
                self.seat
                    .pointer_focus
                    .as_ref()
                    .is_some_and(|focus| self.windows.root_of(&self.root_surface(focus)) == *target)
            }) {
                self.seat.swallowed.push(button);
                return;
            }
            if button == 0x110
                && let Some(focus) = &self.seat.pointer_focus
                && let Some(popup) = self.popup_over_layer(focus)
            {
                self.send_pointer_button(time, button, true);
                self.popup_parent_pressed(&popup);
                return;
            }
            if self.activate_under(self.seat.pointer_focus.clone()) {
                self.seat.swallowed.push(button);
                return;
            }
        } else {
            self.seat.buttons = self.seat.buttons.saturating_sub(1);
            if let Some(index) = self.seat.swallowed.iter().position(|&held| held == button) {
                self.seat.swallowed.swap_remove(index);
                if self.seat.buttons == 0 {
                    self.refocus_pointer();
                }
                return;
            }
            if self.end_grab() {
                self.refocus_pointer();
                return;
            }
        }
        self.send_pointer_button(time, button, pressed);
        if !pressed && self.seat.buttons == 0 {
            self.follow_x11_drag();
            self.refocus_pointer();
        }
    }

    fn send_pointer_button(&mut self, time: u32, button: u32, pressed: bool) {
        if let Some(focus) = self.seat.pointer_focus.clone() {
            let serial = self.next_serial();
            if pressed && self.agent_clipboard(&focus) {
                self.route_input(None)
            }
            let state = if pressed {
                ButtonState::Pressed
            } else {
                ButtonState::Released
            };
            if let Ok(client) = self.display.get_client(focus.clone()) {
                self.activation.delivered(serial, client.id());
            }
            for pointer in self.seat.pointers_for(&focus) {
                pointer.button(serial, time, button, state);
            }
        }
    }

    pub(crate) fn activate_under(&mut self, focus: Option<ObjectId>) -> bool {
        let Some(focus) = focus else {
            return self.dismiss_grabbed_popups();
        };
        let surface = self.root_surface(&focus);
        let root = self.windows.root_of(&surface);
        if self.lock.surface(&root).is_some() {
            self.set_keyboard_focus(Some(root));
            return false;
        }
        let grabbing_client = self
            .windows
            .popups
            .iter()
            .find(|popup| popup.grabbed && popup.mapped)
            .map(|popup| popup.surface.clone());
        let dismissed = grabbing_client.is_some_and(|popup| {
            !popup.same_client_as(&focus) || self.windows.popup(&surface).is_none()
        }) && self.dismiss_grabbed_popups();
        if self.windows.window(&root).is_some() {
            let blocked = surface == root && self.windows.blocking_dialog(&root).is_some();
            if self.windows.focused.as_ref() != Some(&root)
                || self.windows.stack.last().map(|window| &window.surface) != Some(&root)
            {
                self.focus(Some(root.clone()));
            }
            if self.windows.focused_layer.take().is_some() {
                self.refocus();
            }
            self.check_alive(&root);
            return dismissed || blocked;
        }
        if let Some(layer) = self.windows.layer_mut(&root)
            && matches!(
                layer.current.keyboard,
                KEYBOARD_ON_DEMAND | KEYBOARD_EXCLUSIVE
            )
        {
            self.windows.focused_layer = Some(root.clone());
            self.set_keyboard_focus(Some(root));
        }
        dismissed
    }

    pub(crate) fn root_surface(&self, surface: &ObjectId) -> ObjectId {
        let mut current = surface.clone();
        while let Some(parent) = self
            .surfaces
            .get(&current)
            .and_then(|surface| surface.subsurface.as_ref())
            .map(|subsurface| subsurface.parent.clone())
        {
            current = parent;
        }
        current
    }

    pub(crate) fn pointer_axis(&mut self, event: AxisEvent) {
        if matches!(event, AxisEvent::Value { .. }) {
            self.corners.cancel();
            self.cancel_click();
            self.cancel_held_shortcuts();
        }
        if let AxisEvent::Source(source) = event {
            self.seat.smooth_axis = matches!(
                AxisSource::try_from(source),
                Ok(AxisSource::Finger | AxisSource::Continuous)
            );
        }
        if self.board_axis(&event) || self.workspace_scroll(&event) {
            return;
        }
        let Some(focus) = self.seat.pointer_focus.clone() else {
            return;
        };
        for pointer in self.seat.pointers_for(&focus) {
            let version = pointer.version();
            match event {
                AxisEvent::Value { time, axis, value } => {
                    if let Ok(axis) = Axis::try_from(axis) {
                        let scale = if self.seat.smooth_axis {
                            pointer.data::<f64>().copied().unwrap_or(1.)
                        } else {
                            1.
                        };
                        pointer.axis(time, axis, value * scale);
                    }
                }
                AxisEvent::Source(source) if version >= 5 => {
                    if let Ok(source) = AxisSource::try_from(source) {
                        pointer.axis_source(source);
                    }
                }
                AxisEvent::Stop { time, axis } if version >= 5 => {
                    if let Ok(axis) = Axis::try_from(axis) {
                        pointer.axis_stop(time, axis);
                    }
                }
                AxisEvent::Value120 { axis, value } if version >= 8 => {
                    if let Ok(axis) = Axis::try_from(axis) {
                        pointer.axis_value120(axis, value);
                    }
                }
                AxisEvent::Direction { axis, direction } if version >= 9 => {
                    if let (Ok(axis), Ok(direction)) = (
                        Axis::try_from(axis),
                        AxisRelativeDirection::try_from(direction),
                    ) {
                        pointer.axis_relative_direction(axis, direction);
                    }
                }
                _ => {}
            }
        }
    }

    pub(crate) fn pointer_frame(&mut self) {
        self.seat.smooth_axis = false;
        if self.workspace_scroll_frame() {
            return;
        }
        let Some(focus) = self.seat.pointer_focus.clone() else {
            return;
        };
        for pointer in self
            .seat
            .pointers_for(&focus)
            .filter(|pointer| pointer.version() >= 5)
        {
            pointer.frame();
        }
    }
}
