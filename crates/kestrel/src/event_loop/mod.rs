mod events;
mod faults;
mod pacing;
mod session;

use wayland_server::Display;

use crate::Error;
use crate::backend::Backend;
use crate::color::Colord;
use crate::options::Options;
use crate::output::Handoff;
use crate::poller::{
    ACCESS, BACKEND, COMPOSE, CUSTOM_LAYOUTS, DISPLAY, FOCUS, IBUS, IDLE, KEYS, LAUNCHERS,
    LAUNCHES, LISTENER, ORIENTATION, PALETTE, PINGS, POWER_PROFILE, PROFILES, Poller,
    SESSION_INHIBITORS, SETTINGS, SHORTCUT_REPEAT, VISUALS, WORKSPACES, XWAYLAND,
};
use crate::recovery::Recovery;
use crate::remote::{Delivery, Injected};
use crate::render::Renderer;
use crate::seat::{Ibus, InputSources, KeyboardRequest};
use crate::settings::{Folder, Settings};
use crate::state::State;
use crate::trust::{Permitted, Trust};
use crate::wayland::{self, ClientState, Flusher, Listener};
use crate::xwayland::Xwayland;
use events::handle_events;
pub(crate) use faults::Faults;
pub(crate) use pacing::{Pace, Pacing};
use session::Session;

pub(crate) fn run(options: Options) -> Result<(), Error> {
    crate::limits::raise();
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
        Folder::follow("xkb/symbols")?,
    );
    let (xkb, group) = input_sources.initial();
    let mut backend = Backend::open(choice, &xkb, group, &settings)?;
    let renderer = Renderer::new(backend.main_device()?, backend.screen_card()?)?;
    let mut display = Display::<State>::new()?;
    let handle = display.handle();
    handle.set_default_max_buffer_size(wayland::MOST_UNSENT);
    let mut flusher = Flusher::new(&handle);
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
    state.annotation.hosted = backend.in_tandem_window();
    state.poller.watch(state.settings.fd(), SETTINGS)?;
    state.poller.watch(state.access.fd(), ACCESS)?;
    let mut annotation_timer = crate::timer::Timer::new()?;
    state
        .poller
        .watch(annotation_timer.fd(), crate::poller::TANDEM_TIMER)?;
    state
        .poller
        .watch(state.hidden_pace.fd(), crate::poller::HIDDEN)?;
    state
        .poller
        .watch(state.tandem_pace.fd(), crate::poller::TANDEM_PACE)?;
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
    state
        .poller
        .watch(state.trials.timer.fd(), crate::poller::DISPLAY_TRIAL)?;
    state
        .poller
        .watch(state.withdrawn.timer.fd(), crate::poller::WITHDRAWN)?;
    state
        .poller
        .watch(state.pacing.timer.fd(), crate::poller::PACE)?;
    state.poller.watch(state.tones.fd(), crate::poller::TONES)?;
    state
        .poller
        .watch(state.cursor_animation.fd(), crate::poller::CURSOR)?;
    state.poller.watch(state.idle.fd(), IDLE)?;
    state
        .poller
        .watch(state.idle.session_fd(), SESSION_INHIBITORS)?;
    state.poller.watch(state.input_sources.ibus().fd(), IBUS)?;
    state
        .poller
        .watch(state.input_sources.custom_layouts_fd(), CUSTOM_LAYOUTS)?;
    state.poller.watch(state.text.compose.fd(), COMPOSE)?;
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
    state.poller.watch(state.launchers.fd(), LAUNCHERS)?;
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
    let session = Session::open(&mut state, &socket, &command, &handed)?;
    drop(handed);
    let session_token = session.as_ref().map(Session::token);

    let mut keys = Vec::new();
    let mut tokens = Vec::with_capacity(64);
    while state.running {
        for request in std::mem::take(&mut state.display_requests) {
            let events = backend.apply(request)?;
            handle_events(&mut state, events);
        }
        while !state.input_sources.requests.is_empty() {
            for request in std::mem::take(&mut state.input_sources.requests) {
                let events = match request {
                    KeyboardRequest::Keymap(xkb, group) => backend
                        .set_keymap(&xkb, group)
                        .inspect_err(|error| eprintln!("kestrel: {error}"))
                        .unwrap_or_default(),
                    KeyboardRequest::Group(group) => backend.lock_group(group),
                    KeyboardRequest::NumLock(on) => backend.lock_num(on),
                    KeyboardRequest::ConsumeHeld(resource, serial) => {
                        let keys = state.consume_held(&resource, serial);
                        backend.consume_modifiers(keys)
                    }
                };
                handle_events(&mut state, events);
            }
        }
        let events = backend.follow_keyboard_access(state.access.settings.keyboard);
        handle_events(&mut state, events);
        state.step_access();
        state.step_annotations(&mut annotation_timer);
        state.apply_colors(&mut backend);
        if state.workspaces.dirty {
            state.sync_workspaces();
        }
        if let Some(config) = state.tablets.configured.take() {
            backend.configure_tablets(config);
        }
        while !state.tablets.keys.is_empty() {
            for (time, keysym, pressed) in std::mem::take(&mut state.tablets.keys) {
                let events = backend.press_keysym(time, keysym, pressed);
                handle_events(&mut state, events);
            }
        }
        let updated = backend.update_cursor(&mut state);
        state.survive(updated);
        backend.show_agent_use(&state);
        keys.clear();
        keys.extend(state.outputs.iter().map(|output| output.key()));
        for &key in &keys {
            backend.set_variable_refresh(key, state.wants_variable_refresh(key));
        }
        let holds_back = state.holds_back(&backend);
        if !holds_back {
            flusher.flush(&state.poller);
        }
        let started_over = state.draw(&mut backend, holds_back)?;
        if !holds_back
            && !state.damaged
            && let Some(profile) = &mut state.health.profile
        {
            profile.defer_input(&state.outputs);
        }
        backend.flush_updates(|key| state.output(key).is_some_and(|output| output.pace.held));
        let pending = backend.take_pending();
        let settled = pending.is_empty() && !started_over;
        handle_events(&mut state, pending);
        state.health.flushed();
        state.announce_lock();
        state.schedule_note();
        for output in &mut state.outputs {
            if !backend.ready(output.key()) {
                output.pace.committed();
            }
        }
        for &key in &keys {
            let held = state.output(key).is_some_and(|output| output.pace.held);
            if !held && backend.ready(key) && state.wants_frame(key) {
                backend.request_frame(key);
            }
        }
        state.pace_tandem();
        state.sync_xwayland();
        flusher.flush(&state.poller);
        backend.flush()?;

        let settled = settled && state.display_requests.is_empty();
        state.poller.wait_into(&mut tokens, settled)?;
        for &token in &tokens {
            match token {
                token if BACKEND.contains(&token) => {
                    handle_backend(&mut state, &mut backend, token)?
                }
                token if XWAYLAND.contains(&token) => state.xwayland_event(token),
                LISTENER => welcome(&mut state, &listener),
                DISPLAY => {
                    display.dispatch_clients(&mut state)?;
                    let injected = state.take_injected();
                    deliver_remote(&mut state, &mut backend, Delivery::unconfined(injected));
                }
                token if Some(token) == session_token => state.running = false,
                SETTINGS => {
                    state.settings_changed();
                    backend.input_settings_changed(&mut state);
                }
                ACCESS => state.access_timer_fired(),
                crate::poller::TANDEM_TIMER => annotation_timer.fired(),
                crate::poller::TANDEM_INK => {
                    let drawn = state.ink_ready();
                    state.survive(drawn);
                }
                crate::poller::TANDEM_LABELS => {
                    let drawn = state.strip_ready();
                    state.survive(drawn);
                }
                crate::poller::HIDDEN => state.release_hidden(),
                crate::poller::TANDEM_PACE => state.release_tandem(),
                crate::poller::CAPTURES => state.captures_written(),
                crate::poller::VISITOR => state.visitor_timer(),
                crate::poller::CORNER => state.corner_due(),
                crate::poller::RELIGHT => state.restore_monitors(),
                crate::poller::DISPLAY_TRIAL => state.abandon_trial(),
                crate::poller::CURSOR => state.cursor_frame_due(),
                crate::poller::WITHDRAWN => state.remove_withdrawn(),
                crate::poller::PACE => state.pacing.due(),
                FOCUS => state.focus_moved(),
                KEYS => {
                    let events = backend.keyboard_access_due();
                    handle_events(&mut state, events);
                }
                IDLE => state.idle_timer_fired(),
                SESSION_INHIBITORS => state.session_inhibitors_changed(),
                SHORTCUT_REPEAT => state.repeat_shortcut(),
                LAUNCHES => state.launches_timed_out(),
                LAUNCHERS => state.launchers_changed(),
                PINGS => state.pings_due(),
                VISUALS => {
                    let updated = state.update_visuals();
                    state.survive(updated);
                }
                WORKSPACES => state.workspaces_timer(),
                crate::poller::TONES => state.tones_followed(),
                IBUS => state.ibus_changed(),
                CUSTOM_LAYOUTS => state.input_sources.custom_layouts_changed(),
                COMPOSE => state.compose_file_changed(),
                ORIENTATION => state.orientation_sensed(),
                crate::poller::WALLPAPER => state.tick_handoff(),
                PROFILES => state.color.profiles_changed(),
                POWER_PROFILE => state.power_profile_changed(),
                PALETTE => state.palette_changed(),
                crate::poller::CLIENT_READY => {}
                token => {
                    if let Some(delivery) = state.remote_ready(token) {
                        deliver_remote(&mut state, &mut backend, delivery);
                    } else if !state.unblock(token)
                        && !state.x11_transfer(token)
                        && !state.security_context_ready(token)
                        && !state.note_due(token)
                        && !state.returning_process_ended(token)
                        && !state.frame_finished(token)
                    {
                        let released = state.renderer.target_released(token);
                        state.survive(released);
                    }
                }
            }
        }
        state.dispatch_x11();
    }
    if let Some(session) = session
        && session.end()?
        && state.handoff.greeter
        && let Backend::Native(native) = &mut backend
    {
        native.leave_greeter_frame();
    }
    if let Some(profile) = &mut state.health.profile {
        profile.write(state.renderer.gpu())?;
    }
    Ok(())
}

fn welcome(state: &mut State, listener: &Listener) {
    loop {
        let stream = match listener.accept() {
            Ok(Some(stream)) => stream,
            Ok(None) => return,
            Err(error) => {
                eprintln!("kestrel: an app couldn't connect: {error}");
                return;
            }
        };
        let trust = Trust::of_peer(&stream, &state.permitted);
        if let Err(error) = ClientState::connect(
            &mut state.display,
            stream,
            state.activation.inputs,
            false,
            trust,
        ) {
            eprintln!("kestrel: an app couldn't connect: {error}");
        }
    }
}

fn deliver_remote(state: &mut State, backend: &mut Backend, delivery: Delivery) {
    let Some(confined) = delivery.confined else {
        for input in delivery.injected {
            let events = match input {
                Injected::Event(event) => vec![*event],
                Injected::Key { time, key, pressed } => backend.remote_key(time, key, pressed),
            };
            handle_events(state, events);
        }
        return;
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
}

fn handle_backend(state: &mut State, backend: &mut Backend, token: u64) -> Result<(), Error> {
    for event in backend.dispatch(token)? {
        if !state.takeover(&event) {
            handle_events(state, std::iter::once(event));
        }
    }
    Ok(())
}
