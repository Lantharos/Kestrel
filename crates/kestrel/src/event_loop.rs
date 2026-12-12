use std::process::{Child, Command};
use std::sync::Arc;

use wayland_server::{Display, ListeningSocket};

use crate::Error;
use crate::host::{Host, HostEvent};
use crate::output::Output;
use crate::poller::{DISPLAY, HOST, LISTENER, Poller, SETTINGS};
use crate::render::Renderer;
use crate::seat::{AxisEvent, Keymap};
use crate::state::{HostRequest, State};
use crate::wayland::{self, ClientState};

const INITIAL_SIZE: (u32, u32) = (1280, 800);

pub(crate) fn run(command: &[String]) -> Result<(), Error> {
    let mut host = Host::open(INITIAL_SIZE)?;
    let renderer = Renderer::new(
        host.main_device(),
        host.preferred_formats(),
        host.physical_size(),
    )?;
    let mut display = Display::<State>::new()?;
    let handle = display.handle();
    wayland::create_globals(&handle);
    let listener = ListeningSocket::bind_auto("wayland", 1..33)?;
    let socket = listener
        .socket_name()
        .ok_or("the socket has no name")?
        .to_owned();

    let poller = Poller::new()?;
    poller.watch(host.fd(), HOST)?;
    poller.watch(&listener, LISTENER)?;
    poller.watch(display.backend().poll_fd(), DISPLAY)?;
    let output = Output::new(host.logical_size(), host.physical_size(), host.scale_120());
    let mut state = State::new(handle.clone(), renderer, poller, output)?;
    state.poller.watch(state.settings.fd(), SETTINGS)?;
    state.arrange();

    eprintln!("kestrel: listening on {}", socket.to_string_lossy());
    let mut children: Vec<Child> = Vec::new();
    if let Some((program, arguments)) = command.split_first() {
        children.push(
            Command::new(program)
                .args(arguments)
                .env("WAYLAND_DISPLAY", &socket)
                .env_remove("WAYLAND_SOCKET")
                .spawn()?,
        );
    }

    let mut frame_arrived = handle_host(&mut state, &mut host)?;
    while state.running {
        for request in state.host_requests.drain(..) {
            match request {
                HostRequest::CursorShape(shape) => host.set_cursor_shape(shape),
                HostRequest::HideCursor => host.hide_cursor(),
            }
        }
        if !host.frame_pending() {
            state.render(&mut host)?;
        }
        if frame_arrived {
            state.send_frame_callbacks();
            frame_arrived = false;
        }
        if !host.frame_pending() && state.wants_frame() {
            host.request_frame();
        }
        display.flush_clients()?;
        host.flush()?;

        for token in state.poller.wait()? {
            match token {
                HOST => frame_arrived |= handle_host(&mut state, &mut host)?,
                LISTENER => {
                    while let Some(stream) = listener.accept()? {
                        handle
                            .clone()
                            .insert_client(stream, Arc::new(ClientState))?;
                    }
                }
                DISPLAY => {
                    display.dispatch_clients(&mut state)?;
                }
                SETTINGS => state.settings_changed(),
                token => {
                    if !state.unblock(token) {
                        state.frame_finished(token);
                    }
                }
            }
        }
    }
    for mut child in children {
        let _ = child.kill();
        let _ = child.wait();
    }
    Ok(())
}

fn handle_host(state: &mut State, host: &mut Host) -> Result<bool, Error> {
    let mut frame = false;
    for event in host.dispatch()? {
        match event {
            HostEvent::Configured => {
                state.output_changed(host.logical_size(), host.physical_size(), host.scale_120())?
            }
            HostEvent::Frame => {
                frame = true;
                state.damaged |= state.animating();
            }
            HostEvent::Close => state.running = false,
            HostEvent::PointerEnter { x, y, .. } => {
                state.host_requests.push(state.seat_cursor_request());
                let time = state.now();
                state.pointer_moved(time, (x, y));
            }
            HostEvent::PointerLeave => state.pointer_left(),
            HostEvent::PointerMotion { time, x, y } => state.pointer_moved(time, (x, y)),
            HostEvent::PointerButton {
                time,
                button,
                pressed,
            } => state.pointer_button(time, button, pressed),
            HostEvent::Axis { time, axis, value } => {
                state.pointer_axis(AxisEvent::Value { time, axis, value })
            }
            HostEvent::AxisSource(source) => state.pointer_axis(AxisEvent::Source(source)),
            HostEvent::AxisStop { time, axis } => {
                state.pointer_axis(AxisEvent::Stop { time, axis })
            }
            HostEvent::AxisValue120 { axis, value } => {
                state.pointer_axis(AxisEvent::Value120 { axis, value })
            }
            HostEvent::AxisDirection { axis, direction } => {
                state.pointer_axis(AxisEvent::Direction { axis, direction })
            }
            HostEvent::PointerFrame => state.pointer_frame(),
            HostEvent::Keymap { format, fd, size } => {
                state.keymap_changed(Keymap { format, fd, size })
            }
            HostEvent::KeyboardEnter { keys } => state.seat.pressed = keys,
            HostEvent::KeyboardLeave => state.keyboard_left(),
            HostEvent::Key { time, key, pressed } => state.key(time, key, pressed),
            HostEvent::Modifiers {
                depressed,
                latched,
                locked,
                group,
            } => state.modifiers_changed([depressed, latched, locked, group]),
            HostEvent::RepeatInfo { rate, delay } => state.repeat_changed(rate, delay),
        }
    }
    Ok(frame)
}
