mod control;
mod decoration;
mod icon;
mod output;
mod overlap;
mod preview;
mod semantics;
mod window_state;

use wayland_protocols::ext::foreign_toplevel_list::v1::server::{
    ext_foreign_toplevel_handle_v1::{self, ExtForeignToplevelHandleV1},
    ext_foreign_toplevel_list_v1::{self, ExtForeignToplevelListV1},
};
use wayland_server::backend::{ClientId, ObjectId};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use wayland_protocols::xdg::toplevel_icon::v1::server::xdg_toplevel_icon_manager_v1::XdgToplevelIconManagerV1;

use kestrel_protocols::decoration::server::kestrel_decoration_manager_v1::KestrelDecorationManagerV1;
use kestrel_protocols::toplevel_control::server::kestrel_toplevel_control_manager_v1::KestrelToplevelControlManagerV1;
use kestrel_protocols::window::server::kestrel_window_manager_v1::KestrelWindowManagerV1;
use kestrel_protocols::window_overlap::server::kestrel_window_overlap_manager_v1::KestrelWindowOverlapManagerV1;
use kestrel_protocols::window_preview::server::kestrel_window_preview_manager_v1::KestrelWindowPreviewManagerV1;

pub(crate) use control::Controls;
pub(crate) use icon::Icon;
pub(crate) use overlap::OverlapWatch;

use crate::state::State;
use crate::trust::Permitted;
use crate::trust::Sandbox;
use crate::wayland::ClientState;
use crate::wayland::capture::records_windows;
use crate::wayland::strings::{LONGEST_NAME, shortened};
use crate::windows::{Class, Shell, Window, identify};

pub(crate) fn create_globals(display: &DisplayHandle, permitted: &Permitted) {
    display.create_global::<State, ExtForeignToplevelListV1, _>(1, permitted.clone());
    display.create_global::<State, KestrelToplevelControlManagerV1, ()>(18, ());
    display.create_global::<State, semantics::AdlerSemanticsV1, ()>(1, ());
    display.create_global::<State, XdgToplevelIconManagerV1, ()>(1, ());
    display.create_global::<State, KestrelDecorationManagerV1, ()>(2, ());
    display.create_global::<State, KestrelWindowPreviewManagerV1, ()>(4, ());
    display.create_global::<State, KestrelWindowManagerV1, ()>(5, ());
    display.create_global::<State, KestrelWindowOverlapManagerV1, ()>(1, ());
}

#[derive(Default)]
pub(crate) struct Listing {
    pub(crate) semantics: Option<semantics::AdlerSemanticsV1>,
    pub(crate) identifier: String,
    pub(crate) key: Option<String>,
    pub(crate) title: String,
    pub(crate) app_id: String,
    pub(crate) handles: Vec<ExtForeignToplevelHandleV1>,
    pub(crate) controls: Controls,
    pub(crate) output: Option<u32>,
    pub(crate) icon: Icon,
}

impl Listing {
    fn describe(&self, handle: &ExtForeignToplevelHandleV1) {
        handle.title(self.title.clone());
        handle.app_id(self.app_id.clone());
        handle.done();
    }
}

impl State {
    pub(crate) fn list_window(&mut self, surface: &ObjectId) {
        if self.windows.window(surface).is_some_and(Window::listed) {
            let lists = self.toplevel_lists.clone();
            for list in lists {
                self.announce_to(&list, surface);
            }
        }
        if let Some(window) = self.windows.window_mut(surface) {
            let app_id = window.listing.app_id.clone();
            let launch = window.launch.take();
            self.launch_shown(&app_id);
            if let Some(token) = launch {
                self.launch_used(&token);
            }
        }
    }

    fn announce_to(&mut self, list: &ExtForeignToplevelListV1, surface: &ObjectId) {
        let Some(client) = list.client() else {
            return;
        };
        let Some(window) = self.windows.window_mut(surface) else {
            return;
        };
        let Ok(handle) = client.create_resource::<ExtForeignToplevelHandleV1, _, State>(
            &self.display,
            list.version(),
            surface.clone(),
        ) else {
            return;
        };
        list.toplevel(&handle);
        handle.identifier(window.listing.identifier.clone());
        window.listing.describe(&handle);
        window.listing.handles.push(handle);
    }

    pub(crate) fn unlist_window(&mut self, surface: &ObjectId) {
        if let Some(window) = self.windows.window_mut(surface) {
            for handle in window.listing.handles.drain(..) {
                handle.closed();
            }
        }
    }

    pub(crate) fn describe_window(
        &mut self,
        surface: &ObjectId,
        title: Option<String>,
        class: Option<Class>,
    ) {
        let Some(window) = self
            .windows
            .stack
            .iter_mut()
            .find(|window| window.surface == *surface)
        else {
            return;
        };
        let title = title
            .map(|title| shortened(title, LONGEST_NAME))
            .filter(|title| *title != window.listing.title);
        let class = class.filter(|class| window.class.as_ref() != Some(class));
        if title.is_none() && class.is_none() {
            return;
        }
        if let Some(title) = title {
            window.listing.title = title;
        }
        let was_game = window.game;
        if let Some(class) = class {
            window.class = Some(class);
            self.identify_window(surface);
        }
        self.window_described(surface, was_game);
    }

    pub(crate) fn launchers_changed(&mut self) {
        if !self.launchers.update() {
            return;
        }
        self.identify_x11_windows();
        let known: Vec<(ObjectId, String, bool)> = self
            .windows
            .stack
            .iter()
            .map(|window| {
                let app_id = window.listing.app_id.clone();
                (window.surface.clone(), app_id, window.game)
            })
            .collect();
        for (surface, app_id, was_game) in known {
            self.identify_window(&surface);
            let changed = self
                .windows
                .window(&surface)
                .is_some_and(|window| window.listing.app_id != app_id || window.game != was_game);
            if changed {
                self.window_described(&surface, was_game);
            }
        }
    }

    fn identify_window(&mut self, surface: &ObjectId) {
        let Some(window) = self.windows.window_mut(surface) else {
            return;
        };
        let Some(class) = &window.class else {
            return;
        };
        let identity = match &window.shell {
            Shell::Xdg { toplevel, .. } => {
                let sandbox = toplevel
                    .client()
                    .and_then(|client| {
                        Some(client.get_data::<ClientState>()?.trust.sandbox.clone())
                    })
                    .unwrap_or_else(Sandbox::unknown);
                let entries = &self.launchers.entries;
                Some(identify(entries, class, window.pid, &sandbox))
            }
            Shell::X11(window) => self.xwayland.identity_of(*window),
        };
        if let Some(identity) = identity {
            window.listing.app_id = shortened(identity.app_id, LONGEST_NAME);
            window.game = identity.game;
        }
    }

    fn window_described(&mut self, surface: &ObjectId, was_game: bool) {
        let Some(window) = self.windows.window(surface) else {
            return;
        };
        for handle in &window.listing.handles {
            window.listing.describe(handle);
        }
        let game_changed = window.game != was_game;
        let shown = window.mapped.then(|| window.listing.app_id.clone());
        self.recovery.windows_changed();
        if let Some(app_id) = shown {
            self.launch_shown(&app_id);
        }
        if game_changed {
            self.window_state_changed(surface);
        }
    }
}

impl GlobalDispatch<ExtForeignToplevelListV1, Permitted> for State {
    fn bind(
        state: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<ExtForeignToplevelListV1>,
        _: &Permitted,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let list = data_init.init(resource, ());
        let mapped: Vec<ObjectId> = state
            .windows
            .stack
            .iter()
            .filter(|window| window.mapped && window.listed())
            .map(|window| window.surface.clone())
            .collect();
        for surface in mapped {
            state.announce_to(&list, &surface);
        }
        state.toplevel_lists.push(list);
    }

    fn can_view(client: Client, permitted: &Permitted) -> bool {
        records_windows(&client, permitted)
    }
}

impl Dispatch<ExtForeignToplevelListV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        list: &ExtForeignToplevelListV1,
        request: ext_foreign_toplevel_list_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let ext_foreign_toplevel_list_v1::Request::Stop = request {
            state.toplevel_lists.retain(|known| known != list);
            list.finished();
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, list: &ExtForeignToplevelListV1, _: &()) {
        state.toplevel_lists.retain(|known| known != list);
    }
}

impl Dispatch<ExtForeignToplevelHandleV1, ObjectId> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ExtForeignToplevelHandleV1,
        _: ext_foreign_toplevel_handle_v1::Request,
        _: &ObjectId,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }

    fn destroyed(
        state: &mut Self,
        _: ClientId,
        handle: &ExtForeignToplevelHandleV1,
        surface: &ObjectId,
    ) {
        if let Some(window) = state.windows.window_mut(surface) {
            window.listing.handles.retain(|known| known != handle);
        }
    }
}
