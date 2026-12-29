use wayland_server::backend::{ClientId, ObjectId};
use wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum,
};

use kestrel_protocols::toplevel_control::server::{
    kestrel_toplevel_control_manager_v1::{self, KestrelToplevelControlManagerV1},
    kestrel_toplevel_control_v1::{self, KestrelToplevelControlV1},
};

use crate::motion::Peeking;
use crate::rect::Rect;
use crate::state::State;
use crate::surface::Shows;
use crate::wayland::toplevels::Icon;
use crate::wayland::unconfined;
use crate::windows::Shell;

const URGENT_SINCE: u32 = 3;
const X11_SINCE: u32 = 4;
const FULLSCREEN_SINCE: u32 = 6;
const ALIVE_SINCE: u32 = 7;
const WORKSPACES_SINCE: u32 = 9;

#[derive(Default)]
pub(crate) struct Controls(Vec<KestrelToplevelControlV1>);

impl Controls {
    fn send(&self, state: kestrel_toplevel_control_v1::State) {
        for control in &self.0 {
            send_state(control, state);
        }
    }

    pub(crate) fn all(&self) -> &[KestrelToplevelControlV1] {
        &self.0
    }

    pub(crate) fn send_place(&self, workspace: i32, displays: u32) {
        for control in self
            .0
            .iter()
            .filter(|control| control.version() >= WORKSPACES_SINCE)
        {
            send_place(control, workspace, displays);
        }
    }

    pub(crate) fn send_icon(&self, icon: &Icon) {
        for control in &self.0 {
            icon.send(control);
        }
    }
}

impl State {
    fn control_state(&self, surface: &ObjectId) -> kestrel_toplevel_control_v1::State {
        let mut flags = kestrel_toplevel_control_v1::State::empty();
        if let Some(window) = self.windows.window(surface) {
            flags.set(
                kestrel_toplevel_control_v1::State::Semantics,
                window.listing.semantics.is_some(),
            );
            flags.set(
                kestrel_toplevel_control_v1::State::TandemWorkspace,
                window.tandem_home.is_some(),
            );
            flags.set(
                kestrel_toplevel_control_v1::State::TandemSeat,
                self.remote.independent(surface),
            );
            flags.set(
                kestrel_toplevel_control_v1::State::TandemPaused,
                window.tandem_paused,
            );
            flags.set(
                kestrel_toplevel_control_v1::State::Activated,
                window.activated,
            );
            flags.set(
                kestrel_toplevel_control_v1::State::Minimized,
                window.hidden(),
            );
            flags.set(
                kestrel_toplevel_control_v1::State::Decorated,
                window.decorated,
            );
            flags.set(
                kestrel_toplevel_control_v1::State::Maximized,
                window.maximized,
            );
            flags.set(
                kestrel_toplevel_control_v1::State::AlwaysOnTop,
                window.always_on_top,
            );
            flags.set(kestrel_toplevel_control_v1::State::Urgent, window.urgent);
            flags.set(kestrel_toplevel_control_v1::State::Sticky, window.sticky);
            flags.set(
                kestrel_toplevel_control_v1::State::X11,
                matches!(window.shell, Shell::X11(_)),
            );
            flags.set(
                kestrel_toplevel_control_v1::State::Fullscreen,
                window.fullscreen,
            );
            flags.set(
                kestrel_toplevel_control_v1::State::Enlarged,
                self.surfaces
                    .get(surface)
                    .is_some_and(|known| known.upscaled),
            );
            flags.set(
                kestrel_toplevel_control_v1::State::Game,
                match self.surfaces.get(surface).map(|known| known.shows) {
                    Some(Shows::Game) => true,
                    Some(Shows::Media) => false,
                    _ => window.game,
                },
            );
            flags.set(
                kestrel_toplevel_control_v1::State::NotResponding,
                window.alive.frozen,
            );
        }
        flags
    }

    fn send_geometry(&self, control: &KestrelToplevelControlV1, surface: &ObjectId) {
        let frame = if self.annotation.owner(&control.id()) {
            self.capture_bounds(surface)
        } else {
            self.window_frame(surface)
        };
        let shown = frame.and_then(|frame| {
            let output = self.output_for(frame)?;
            let resource = output
                .resources
                .iter()
                .find(|resource| resource.id().same_client_as(&control.id()))?;
            Some((
                resource,
                frame.translate(-output.origin.0, -output.origin.1),
            ))
        });
        match shown {
            Some((output, rect)) => {
                control.geometry(Some(output), rect.x0, rect.y0, rect.width(), rect.height())
            }
            None => control.geometry(None, 0, 0, 0, 0),
        }
    }

    pub(crate) fn window_state_changed(&self, surface: &ObjectId) {
        self.recovery.windows_changed();
        if let Some(window) = self.windows.window(surface) {
            window.listing.controls.send(self.control_state(surface));
        }
    }
}

impl GlobalDispatch<KestrelToplevelControlManagerV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<KestrelToplevelControlManagerV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }

    fn can_view(client: Client, _: &()) -> bool {
        unconfined(&client)
    }
}

impl Dispatch<KestrelToplevelControlManagerV1, ()> for State {
    fn request(
        state: &mut Self,
        client: &Client,
        manager: &KestrelToplevelControlManagerV1,
        request: kestrel_toplevel_control_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let (id, handle) = match request {
            kestrel_toplevel_control_manager_v1::Request::GetControl { id, handle } => (id, handle),
            kestrel_toplevel_control_manager_v1::Request::AgentScope { unit, enabled } => {
                if state.annotation.owner(&manager.id()) {
                    if enabled == 0 {
                        state.workspaces.agent_scopes.remove(&unit);
                    } else {
                        state.workspaces.agent_scopes.insert(unit);
                    }
                }
                return;
            }
            kestrel_toplevel_control_manager_v1::Request::AgentActivity => {
                if state.annotation.owner(&manager.id()) {
                    state.agent_sees_screen();
                }
                return;
            }
            kestrel_toplevel_control_manager_v1::Request::AgentColor { rgb } => {
                if state.annotation.owner(&manager.id()) {
                    state.agent_color(rgb);
                }
                return;
            }
            kestrel_toplevel_control_manager_v1::Request::Caption { text, placed, x, y } => {
                if state.annotation.owner(&manager.id())
                    && !state.lock.locked
                    && state.windows.exclusive_focus().is_none()
                {
                    state.caption(
                        manager.id(),
                        text,
                        (placed != 0).then_some((
                            x.clamp(-1_000_000, 1_000_000),
                            y.clamp(-1_000_000, 1_000_000),
                        )),
                    );
                }
                return;
            }
            kestrel_toplevel_control_manager_v1::Request::Observe { mode } => {
                if client
                    .get_data::<crate::wayland::ClientState>()
                    .is_some_and(|data| data.trust.tandem)
                {
                    state.observe(manager.id(), mode);
                }
                return;
            }
            kestrel_toplevel_control_manager_v1::Request::Peek { mode } => {
                let mode = match mode {
                    WEnum::Value(kestrel_toplevel_control_manager_v1::Peek::Fade) => Peeking::Fade,
                    WEnum::Value(kestrel_toplevel_control_manager_v1::Peek::Hide) => Peeking::Hide,
                    _ => Peeking::Off,
                };
                return state.peek(manager.id(), mode);
            }
            kestrel_toplevel_control_manager_v1::Request::Destroy => {
                return state.peek(manager.id(), Peeking::Off);
            }
            _ => return,
        };
        let surface = handle.data::<ObjectId>().cloned();
        let control = data_init.init(id, surface.clone());
        let Some(surface) = surface else {
            return;
        };
        let flags = state.control_state(&surface);
        let Some(window) = state.windows.window_mut(&surface) else {
            return;
        };
        if window
            .listing
            .controls
            .0
            .iter()
            .any(|known| known.id().same_client_as(&control.id()))
        {
            manager.post_error(
                kestrel_toplevel_control_manager_v1::Error::ControlExists,
                "the window already has a control object",
            );
            return;
        }
        if control.version() >= FULLSCREEN_SINCE
            && let Some(pid) = window.pid.and_then(|pid| u32::try_from(pid).ok())
        {
            control.process(pid);
        }
        send_state(&control, flags);
        window.listing.icon.send(&control);
        if let Some((workspace, displays)) = window.told
            && control.version() >= WORKSPACES_SINCE
        {
            send_place(&control, workspace, displays);
        }
        if let Some((area, tileable)) = window.work_area
            && control.version() >= 10
        {
            control.work_area(
                area.x0,
                area.y0,
                area.width(),
                area.height(),
                u32::from(tileable),
            );
        }
        window.listing.controls.0.push(control.clone());
        state.send_window_output(&control, &surface);
    }

    fn destroyed(state: &mut Self, _: ClientId, manager: &KestrelToplevelControlManagerV1, _: &()) {
        state.observe(manager.id(), 0);
        state.peek(manager.id(), Peeking::Off);
    }
}

impl Dispatch<KestrelToplevelControlV1, Option<ObjectId>> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        control: &KestrelToplevelControlV1,
        request: kestrel_toplevel_control_v1::Request,
        surface: &Option<ObjectId>,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let Some(surface) = surface else {
            if let kestrel_toplevel_control_v1::Request::GetGeometry = request {
                control.geometry(None, 0, 0, 0, 0);
            }
            return;
        };
        if let kestrel_toplevel_control_v1::Request::GetGeometry = request {
            state.send_geometry(control, surface);
            return;
        }
        if !state
            .windows
            .window(surface)
            .is_some_and(|window| window.mapped)
        {
            return;
        }
        match request {
            kestrel_toplevel_control_v1::Request::Arrange {
                mode: WEnum::Value(mode),
                x,
                y,
                width,
                height,
            } => state.arrange_toplevel(surface, mode, [x, y, width, height]),
            kestrel_toplevel_control_v1::Request::Draw { kind, points, text } => {
                if state.annotation.owner(&control.id())
                    && !state.lock.locked
                    && !state.tandem_paused(surface)
                    && state.windows.exclusive_focus().is_none()
                {
                    let points = points
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|v| i32::from_ne_bytes(*v))
                        .collect();
                    state.draw_for_agent(surface, kind, points, text);
                }
            }
            kestrel_toplevel_control_v1::Request::AgentActivity => {
                if state.annotation.owner(&control.id()) {
                    state.agent_sees(surface);
                }
            }
            kestrel_toplevel_control_v1::Request::Handoff { away } => {
                if state.annotation.owner(&control.id())
                    && !state.lock.locked
                    && state.windows.exclusive_focus().is_none()
                    && (!state.tandem_paused(surface) || away == 0)
                {
                    state.handoff(surface, away != 0)
                }
            }
            kestrel_toplevel_control_v1::Request::Inspect { reply } => {
                use std::os::fd::AsFd;
                if state.annotation.owner(&control.id())
                    && !state.lock.locked
                    && state.windows.exclusive_focus().is_none()
                    && let Some(window) = state.windows.window(surface)
                    && !window.tandem
                    && let Some(provider) = &window.listing.semantics
                    && let Some(s) = state.surfaces.get(surface)
                {
                    provider.inspect(&s.resource, reply.as_fd());
                }
            }
            kestrel_toplevel_control_v1::Request::Mark {
                x,
                y,
                width,
                height,
            } => {
                if state.annotation.owner(&control.id())
                    && !state.lock.locked
                    && state.windows.exclusive_focus().is_none()
                    && (!state.tandem_paused(surface) || width == 0 || height == 0)
                {
                    state.mark(surface, Rect::new(x, y, width, height));
                }
            }
            kestrel_toplevel_control_v1::Request::Activate => {
                if !state.annotation.owner(&control.id()) || !state.tandem_paused(surface) {
                    state.activate_window(surface)
                }
            }
            kestrel_toplevel_control_v1::Request::Minimize => state.minimize_window(surface),
            kestrel_toplevel_control_v1::Request::SetAlwaysOnTop { on } => {
                state.set_always_on_top(surface, on != 0);
            }
            kestrel_toplevel_control_v1::Request::SetMaximized { on } => {
                state.set_maximized(surface, on != 0);
            }
            kestrel_toplevel_control_v1::Request::Close => state.close_window(surface),
            kestrel_toplevel_control_v1::Request::Wait => state.keep_waiting(surface),
            kestrel_toplevel_control_v1::Request::ForceQuit => state.force_quit(surface),
            kestrel_toplevel_control_v1::Request::MoveToWorkspace { index } => {
                state.move_window_to_workspace(surface, index as usize);
            }
            kestrel_toplevel_control_v1::Request::SetSticky { on } => {
                state.set_sticky(surface, on != 0);
            }
            kestrel_toplevel_control_v1::Request::MoveToDisplay {
                direction: wayland_server::WEnum::Value(direction),
            } => state.move_to_display(surface, direction.bits()),
            kestrel_toplevel_control_v1::Request::SetRectangle {
                surface: shown_on,
                x,
                y,
                width,
                height,
            } => {
                if let Some(window) = state.windows.window_mut(surface) {
                    window.icon = (width > 0 && height > 0)
                        .then(|| (shown_on.id(), Rect::new(x, y, width, height)));
                    state.icon_placed(surface);
                }
            }
            _ => {}
        }
    }

    fn destroyed(
        state: &mut Self,
        _: ClientId,
        control: &KestrelToplevelControlV1,
        surface: &Option<ObjectId>,
    ) {
        if let Some(window) = surface
            .as_ref()
            .and_then(|surface| state.windows.window_mut(surface))
        {
            window.listing.controls.0.retain(|known| known != control);
        }
    }
}

fn send_state(control: &KestrelToplevelControlV1, mut state: kestrel_toplevel_control_v1::State) {
    if control.version() < 13 {
        state.remove(
            kestrel_toplevel_control_v1::State::TandemWorkspace
                | kestrel_toplevel_control_v1::State::Semantics,
        );
    }
    if control.version() < 12 {
        state.remove(
            kestrel_toplevel_control_v1::State::TandemSeat
                | kestrel_toplevel_control_v1::State::TandemPaused,
        );
    }
    if control.version() < URGENT_SINCE {
        state.remove(kestrel_toplevel_control_v1::State::Urgent);
    }
    if control.version() < WORKSPACES_SINCE {
        state.remove(kestrel_toplevel_control_v1::State::Sticky);
    }
    if control.version() < X11_SINCE {
        state.remove(
            kestrel_toplevel_control_v1::State::X11 | kestrel_toplevel_control_v1::State::Enlarged,
        );
    }
    if control.version() < FULLSCREEN_SINCE {
        state.remove(kestrel_toplevel_control_v1::State::Fullscreen);
    }
    if control.version() < ALIVE_SINCE {
        state.remove(
            kestrel_toplevel_control_v1::State::Game
                | kestrel_toplevel_control_v1::State::NotResponding,
        );
    }
    control.state(state);
}

fn send_place(control: &KestrelToplevelControlV1, workspace: i32, displays: u32) {
    control.workspace(workspace);
    control.displays(kestrel_toplevel_control_v1::Direction::from_bits_truncate(
        displays,
    ));
}
