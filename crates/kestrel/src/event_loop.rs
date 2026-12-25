use std::process::{Child, Command};
use std::sync::Arc;

use rustix::process::{Pid, PidfdFlags, pidfd_open};
use wayland_server::Display;

use crate::Error;
use crate::backend::{Backend, Event};
use crate::color::Colord;
use crate::gpu::is_device_lost;
use crate::options::Options;
use crate::output::Handoff;
use crate::poller::{
    ACCESS, BACKEND, CUSTOM_LAYOUTS, DISPLAY, FOCUS, IBUS, IDLE, KEYS, LAUNCHES, LISTENER,
    ORIENTATION, PALETTE, PINGS, POWER_PROFILE, PROFILES, Poller, SESSION_INHIBITORS, SETTINGS,
    SHORTCUT_REPEAT, VISUALS, WORKSPACES, XWAYLAND,
};
use crate::recovery::Recovery;
use crate::remote::{Delivery, Injected};
use crate::render::Renderer;
use crate::seat::{AxisEvent, CustomLayouts, Ibus, InputSources, KeyboardRequest, Keymap};
use crate::settings::Settings;
use crate::state::State;
use crate::trust::{Permitted, Trust};
use crate::wayland::text::Pointing;
use crate::wayland::{self, ClientState, Listener};
use crate::xwayland::Xwayland;

pub(crate) fn run(options: Options) -> Result<(), Error> {
    crate::confinement::read_policy()?;
    let Options {
        choice,
        socket,
        command,
        handed,
    } = options;
    let listener = Listener::open(socket)?;
    let socket = listener.name()?.to_owned();
    let settings = Settings::new()?;
    let input_sources = InputSources::new(
        settings.sources(),
        Ibus::start(&socket)?,
        CustomLayouts::watch()?,
    );
    let (xkb, group) = input_sources.initial();
    let mut backend = Backend::open(choice, &xkb, group, &settings)?;
    let renderer = Renderer::new(backend.main_device()?)?;
    let mut display = Display::<State>::new()?;
    let handle = display.handle();
    let permitted = Permitted::follow();
    wayland::create_globals(&handle, &permitted);
    if backend.is_headless() {
        wayland::create_test_input(&handle);
    }

    let mut poller = Poller::new()?;
    let session =
        matches!(backend, Backend::Native(_)) || std::env::var_os("KESTREL_SESSION_DIR").is_some();
    let recovery = Recovery::open(
        &socket,
        &mut poller,
        settings.reopen_apps() && !crate::confinement::kiosk(),
        session,
    )?;
    backend.watch(&poller)?;
    poller.watch(&listener, LISTENER)?;
    poller.watch(display.backend().poll_fd(), DISPLAY)?;
    let mut state = State::new(
        handle.clone(),
        renderer,
        poller,
        settings,
        input_sources,
        permitted,
        recovery,
    )?;
    if state.recovery.locked_before {
        state.start_locked();
    }
    state.dmabuf_feedback.scanout_device = backend.scanout_device()?;
    state.poller.watch(state.settings.fd(), SETTINGS)?;
    state.poller.watch(state.access.fd(), ACCESS)?;
    let mut annotation_timer = crate::timer::Timer::new()?;
    state
        .poller
        .watch(annotation_timer.fd(), crate::poller::TANDEM_TIMER)?;
    if let Some(visitor) = &state.visitor {
        state
            .poller
            .watch(visitor.timer.fd(), crate::poller::VISITOR)?;
    }
    state
        .poller
        .watch(state.corners.timer.fd(), crate::poller::CORNER)?;
    state
        .poller
        .watch(state.relight.timer.fd(), crate::poller::RELIGHT)?;
    state.poller.watch(state.idle.fd(), IDLE)?;
    state
        .poller
        .watch(state.idle.session_fd(), SESSION_INHIBITORS)?;
    state.poller.watch(state.input_sources.ibus().fd(), IBUS)?;
    state
        .poller
        .watch(state.input_sources.custom_layouts_fd(), CUSTOM_LAYOUTS)?;
    state.poller.watch(state.orientation.fd(), ORIENTATION)?;
    state
        .poller
        .watch(state.glass_feeds.power_saver.fd(), POWER_PROFILE)?;
    state
        .poller
        .watch(state.glass_feeds.palette.fd(), PALETTE)?;
    state
        .poller
        .watch(state.shortcuts.repeat.fd(), SHORTCUT_REPEAT)?;
    state
        .poller
        .watch(state.activation.launches.fd(), LAUNCHES)?;
    state.poller.watch(state.pings.fd(), PINGS)?;
    state.poller.watch(&state.visuals.socket, VISUALS)?;
    state.poller.watch(state.workspaces.fd(), WORKSPACES)?;
    state.xwayland = Xwayland::open(&state.poller, &socket);
    if matches!(backend, Backend::Native(_)) {
        let colord = Colord::start()?;
        state.poller.watch(colord.fd(), PROFILES)?;
        state.color.follow_profiles(colord);
    }
    handle_backend(&mut state, &mut backend, BACKEND.start)?;

    if matches!(backend, Backend::Native(_)) {
        state.handoff = Handoff::start(&state)?;
    }
    eprintln!("kestrel: listening on {}", socket.to_string_lossy());
    let mut session: Option<(Child, u64)> = None;
    if let Some((program, arguments)) = command.split_first()
        && !state.recovery.restarted
    {
        let desktop = state.settings.desktop();
        let mut child = Command::new(program);
        crate::confinement::configure(&mut child);
        child
            .args(arguments)
            .env("WAYLAND_DISPLAY", &socket)
            .env("XCURSOR_THEME", desktop.cursor_theme)
            .env("XCURSOR_SIZE", desktop.cursor_size.to_string())
            .env_remove("WAYLAND_SOCKET");
        if state.renderer.venus_without_virgl_modifiers() {
            child.env("KESTREL_VENUS_NO_MODIFIERS", "1");
        } else {
            child.env_remove("KESTREL_VENUS_NO_MODIFIERS");
        }
        match state.xwayland.display() {
            Some(display) => child.env("DISPLAY", display),
            None => child.env_remove("DISPLAY"),
        };
        handed.pass_to(&mut child);
        let child = child.spawn()?;
        let ended = pidfd_open(Pid::from_child(&child), PidfdFlags::empty())?;
        session = Some((child, state.poller.own(ended)?));
    }
    drop(handed);
    let session_token = session.as_ref().map(|(_, token)| *token);

    let mut keys = Vec::new();
    let mut tokens = Vec::with_capacity(64);
    while state.running {
        for request in std::mem::take(&mut state.display_requests) {
            let events = backend.apply(request)?;
            handle_events(&mut state, events)?;
        }
        while !state.input_sources.requests.is_empty() {
            for request in std::mem::take(&mut state.input_sources.requests) {
                let events = match request {
                    KeyboardRequest::Keymap(xkb, group) => backend.set_keymap(&xkb, group)?,
                    KeyboardRequest::Group(group) => backend.lock_group(group),
                    KeyboardRequest::NumLock(on) => backend.lock_num(on),
                    KeyboardRequest::ConsumeHeld(resource, serial) => {
                        let keys = state.consume_held(&resource, serial);
                        backend.consume_modifiers(keys)
                    }
                };
                handle_events(&mut state, events)?;
            }
        }
        state.dispatch_x11();
        let events = backend.follow_keyboard_access(state.access.settings.keyboard);
        handle_events(&mut state, events)?;
        state.step_access();
        state.step_annotations(&mut annotation_timer);
        state.apply_colors(&mut backend)?;
        if state.workspaces.dirty {
            state.sync_workspaces();
        }
        if let Some(config) = state.tablets.configured.take() {
            backend.configure_tablets(config);
        }
        while !state.tablets.keys.is_empty() {
            for (time, keysym, pressed) in std::mem::take(&mut state.tablets.keys) {
                let events = backend.press_keysym(time, keysym, pressed);
                handle_events(&mut state, events)?;
            }
        }
        backend.update_cursor(&mut state)?;
        keys.clear();
        keys.extend(state.outputs.iter().map(|output| output.key()));
        for &key in &keys {
            backend.set_variable_refresh(key, state.wants_variable_refresh(key));
        }
        if let Err(error) = state.render(&mut backend) {
            if !is_device_lost(&error) {
                return Err(error);
            }
            state.recover_gpu(&mut backend)?;
        }
        if let Some(profile) = &mut state.health.profile {
            profile.defer_input(&state.outputs);
        }
        handle_events(&mut state, backend.take_pending())?;
        backend.flush_updates()?;
        state.health.flushed();
        state.announce_lock();
        state.schedule_note();
        for &key in &keys {
            if backend.ready(key) && state.wants_frame(key) {
                backend.request_frame(key)?;
            }
        }
        state.sync_xwayland();
        display.flush_clients()?;
        backend.flush()?;

        state.poller.wait_into(&mut tokens)?;
        for &token in &tokens {
            match token {
                token if BACKEND.contains(&token) => {
                    handle_backend(&mut state, &mut backend, token)?
                }
                token if XWAYLAND.contains(&token) => state.xwayland_event(token),
                LISTENER => {
                    while let Some(stream) = listener.accept()? {
                        let trust = Trust::of_peer(&stream, &state.permitted);
                        handle.clone().insert_client(
                            stream,
                            Arc::new(ClientState {
                                inputs: state.activation.inputs,
                                xwayland: false,
                                trust,
                            }),
                        )?;
                    }
                }
                DISPLAY => {
                    display.dispatch_clients(&mut state)?;
                    let injected = state.take_injected();
                    deliver_remote(&mut state, &mut backend, Delivery::unconfined(injected))?;
                }
                token if Some(token) == session_token => state.running = false,
                SETTINGS => {
                    state.settings_changed();
                    backend.input_settings_changed(&mut state);
                }
                ACCESS => state.access_timer_fired(),
                crate::poller::TANDEM_TIMER => annotation_timer.fired(),
                crate::poller::TANDEM_INK => state.ink_ready()?,
                crate::poller::TANDEM_LABELS => state.strip_ready()?,
                crate::poller::VISITOR => state.visitor_timer(),
                crate::poller::CORNER => state.corner_due(),
                crate::poller::RELIGHT => state.restore_monitors(),
                FOCUS => state.focus_moved(),
                KEYS => {
                    let events = backend.keyboard_access_due();
                    handle_events(&mut state, events)?;
                }
                IDLE => state.idle_timer_fired(),
                SESSION_INHIBITORS => state.session_inhibitors_changed(),
                SHORTCUT_REPEAT => state.repeat_shortcut(),
                LAUNCHES => state.launches_timed_out(),
                PINGS => state.pings_due(),
                VISUALS => state.update_visuals()?,
                WORKSPACES => state.workspaces_timer(),
                IBUS => state.input_sources.ibus_changed(),
                CUSTOM_LAYOUTS => state.input_sources.custom_layouts_changed(),
                ORIENTATION => state.orientation_sensed(),
                crate::poller::WALLPAPER => state.handoff.expire(&mut state.outputs),
                PROFILES => state.color.profiles_changed(),
                POWER_PROFILE => state.power_profile_changed(),
                PALETTE => state.palette_changed(),
                token => {
                    if let Some(delivery) = state.remote_ready(token) {
                        deliver_remote(&mut state, &mut backend, delivery)?;
                    } else if !state.unblock(token)
                        && !state.x11_transfer(token)
                        && !state.security_context_ready(token)
                        && !state.note_due(token)
                        && !state.returning_process_ended(token)
                        && !state.frame_finished(token)
                    {
                        state.renderer.target_released(token)?;
                    }
                }
            }
        }
    }
    if let Some((mut child, _)) = session {
        if let Some(status) = child.try_wait()? {
            if status.success()
                && state.handoff.greeter
                && let Backend::Native(native) = &mut backend
            {
                native.leave_greeter_frame();
            }
        } else {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
    if let Some(profile) = &mut state.health.profile {
        profile.write(state.renderer.gpu())?;
    }
    Ok(())
}

fn deliver_remote(
    state: &mut State,
    backend: &mut Backend,
    delivery: Delivery,
) -> Result<(), Error> {
    let Some(confined) = delivery.confined else {
        for input in delivery.injected {
            let events = match input {
                Injected::Event(event) => vec![*event],
                Injected::Key { time, key, pressed } => backend.remote_key(time, key, pressed),
            };
            handle_events(state, events)?;
        }
        return Ok(());
    };
    let mut dropped = None;
    for input in delivery.injected {
        if let Some(reason) = state.deliver_agent(&confined, &input) {
            dropped = Some(reason);
            break;
        }
    }
    if let Some(reason) = dropped {
        confined.dropped(reason);
    }
    Ok(())
}

fn handle_backend(state: &mut State, backend: &mut Backend, token: u64) -> Result<(), Error> {
    for event in backend.dispatch(token)? {
        if !state.takeover(&event) {
            handle_events(state, std::iter::once(event))?;
        }
    }
    Ok(())
}

fn handle_events(state: &mut State, events: impl IntoIterator<Item = Event>) -> Result<(), Error> {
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
        match event {
            Event::StopTandem => state.stop_tandem(),
            Event::OutputAdded(info) => state.add_output(info)?,
            Event::OutputChanged(info) => state.change_output(info)?,
            Event::OutputRemoved(key) => state.remove_output(key)?,
            Event::OutputDisabled(key) => state.disable_output(key)?,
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
                if let Some((target, point)) = released {
                    state.renderer.release(target, point)?;
                }
                for buffer in left_screen {
                    state.left_screen(output, buffer);
                }
                if let Some(shown) = shown {
                    state.presented(output, shown);
                }
                state.release_barriers(output);
                state.release_timed(output, time);
                state.damaged |= state.animating();
                state.send_frame_callbacks(output, time);
                state.step_color();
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
            Event::PointerMotion { output, time, x, y } => {
                state.pointer_moved_on(output, time, (x, y))
            }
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
        if moved {
            state.check_corner();
            state.hover_click();
        }
        if wakes {
            state.set_display_power(true);
        }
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
