use crate::Error;
use crate::backend::Event;
use crate::seat::{AxisEvent, Keymap};
use crate::state::State;
use crate::wayland::text::Pointing;

pub(super) fn handle_events(state: &mut State, events: impl IntoIterator<Item = Event>) {
    for event in events {
        let wakes = wakes_displays(&event);
        let moved = pointer_motion(&event);
        if is_input(&event) {
            if let Some(profile) = &mut state.health.profile {
                profile.input();
            }
            state.idle.input();
            if let Some(visitor) = &mut state.visitor {
                visitor.input();
            }
            state.visuals.wake();
        }
        if let Some(pointing) = pointing(&event) {
            state.set_pointing(pointing);
        }
        let handled = handle_event(state, event);
        state.survive(handled);
        if moved {
            state.check_corner();
            state.hover_click();
        }
        if wakes {
            state.set_display_power(true);
        }
    }
}

fn handle_event(state: &mut State, event: Event) -> Result<(), Error> {
    match event {
        Event::StopTandem => state.stop_tandem(),
        Event::OutputAdded(info) => state.add_output(info)?,
        Event::OutputChanged(info) => state.change_output(info)?,
        Event::OutputRemoved(key) => state.remove_output(key)?,
        Event::OutputDisabled(info) => state.disable_output(info)?,
        Event::ModeSettled {
            output,
            mode,
            accepted,
        } => state.mode_settled(output, mode, accepted),
        Event::Frame {
            output,
            time,
            released,
            left_screen,
            shown,
        } => {
            if let Some(profile) = &mut state.health.profile {
                profile.frame(output);
            }
            state.health.stop_waiting(output);
            let released = released.map_or(Ok(()), |(target, point)| {
                state.renderer.release(target, point)
            });
            for buffer in left_screen {
                state.left_screen(output, buffer);
            }
            if let Some(shown) = shown {
                state.presented(output, shown);
            }
            if let Some(output) = state.output_mut(output) {
                output.pace.refreshed(time, output.refresh_interval());
            }
            state.release_barriers(output);
            state.release_timed(output, time);
            state.damaged |= state.animating();
            state.send_frame_callbacks(output, time);
            state.step_color();
            released?;
        }
        Event::Vblank { output, time } => {
            state.step_color();
            state.release_barriers(output);
            state.release_timed(output, time);
            state.damaged |= state.animating();
            state.send_frame_callbacks(output, time);
        }
        Event::SessionActive(active) => state.session_active(active),
        Event::Close => state.running = false,
        Event::PointerEnter { output, x, y } => {
            state.cursor_requests.push(state.seat_cursor_request());
            let time = state.now();
            state.pointer_moved_on(output, time, (x, y));
        }
        Event::PointerLeave => state.pointer_left(),
        Event::PointerMotion { output, time, x, y } => state.pointer_moved_on(output, time, (x, y)),
        Event::PointerRelative { time, motion } => state.pointer_relative(time, motion),
        Event::PointerAbsolute { time, x, y } => state.pointer_absolute(time, (x, y)),
        Event::PointerAt { time, x, y } => state.pointer_at(time, (x, y)),
        Event::PointerButton {
            time,
            button,
            pressed,
        } => state.access_pointer_button(time, button, pressed),
        Event::Axis { time, axis, value } => {
            state.pointer_axis(AxisEvent::Value { time, axis, value })
        }
        Event::AxisSource(source) => state.pointer_axis(AxisEvent::Source(source)),
        Event::AxisStop { time, axis } => state.pointer_axis(AxisEvent::Stop { time, axis }),
        Event::AxisValue120 { axis, value } => {
            state.pointer_axis(AxisEvent::Value120 { axis, value })
        }
        Event::AxisDirection { axis, direction } => {
            state.pointer_axis(AxisEvent::Direction { axis, direction })
        }
        Event::PointerFrame => state.pointer_frame(),
        Event::Touch(event) => state.touch(event),
        Event::TouchAt(event) => state.touch_at(event),
        Event::TouchscreenAdded {
            device,
            group,
            screen,
        } => state.touchscreen_added(device, group, screen),
        Event::TouchscreenRemoved(device) => state.touchscreen_removed(device),
        Event::Posture { tablet, keyboard } => state.set_posture(tablet, keyboard),
        Event::Gesture(event) => state.gesture(event),
        Event::Keymap { format, fd, size } => state.keymap_changed(Keymap { format, fd, size }),
        Event::KeyboardEnter { keys } => state.seat.pressed = keys,
        Event::KeyboardLeave => state.keyboard_left(),
        Event::ConsumedRelease { time, key } => state.release_consumed(time, key),
        Event::Key { time, key, pressed } => state.key(time, key, pressed),
        Event::Modifiers {
            depressed,
            latched,
            locked,
            group,
        } => state.modifiers_changed([depressed, latched, locked, group]),
        Event::RepeatInfo { rate, delay } => state.repeat_changed(rate, delay),
        Event::NextInputSource => state.next_input_source(),
        Event::Tablet(event) => state.tablet_event(event),
        Event::Bell => state.access_bell(),
        Event::KeysToggled { feature, enabled } => state.keys_toggled(feature, enabled),
    }
    Ok(())
}

fn pointing(event: &Event) -> Option<Pointing> {
    match event {
        Event::Touch(_) | Event::TouchAt(_) => Some(Pointing::Touch),
        Event::Tablet(event) if event.is_input() => Some(Pointing::Pen),
        Event::PointerButton { .. } | Event::Axis { .. } | Event::Gesture(_) => {
            Some(Pointing::Pointer)
        }
        event if pointer_motion(event) => Some(Pointing::Pointer),
        _ => None,
    }
}

fn wakes_displays(event: &Event) -> bool {
    match event {
        Event::Key { pressed, .. } | Event::PointerButton { pressed, .. } => *pressed,
        event => is_input(event),
    }
}

fn pointer_motion(event: &Event) -> bool {
    matches!(
        event,
        Event::PointerMotion { .. }
            | Event::PointerRelative { .. }
            | Event::PointerAbsolute { .. }
            | Event::PointerAt { .. }
    )
}

fn is_input(event: &Event) -> bool {
    pointer_motion(event)
        || matches!(
            event,
            Event::PointerButton { .. }
                | Event::Axis { .. }
                | Event::Key { .. }
                | Event::Touch(_)
                | Event::TouchAt(_)
                | Event::Gesture(_)
        )
        || matches!(event, Event::Tablet(event) if event.is_input())
}
