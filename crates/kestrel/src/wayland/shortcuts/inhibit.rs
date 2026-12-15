use wayland_protocols::wp::keyboard_shortcuts_inhibit::zv1::server::{
    zwp_keyboard_shortcuts_inhibit_manager_v1::{self, ZwpKeyboardShortcutsInhibitManagerV1},
    zwp_keyboard_shortcuts_inhibitor_v1::{self, ZwpKeyboardShortcutsInhibitorV1},
};
use wayland_server::backend::ClientId;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use crate::shortcuts::Inhibitor;
use crate::state::State;

pub(crate) fn create_globals(display: &DisplayHandle) {
    display.create_global::<State, ZwpKeyboardShortcutsInhibitManagerV1, ()>(1, ());
}

impl GlobalDispatch<ZwpKeyboardShortcutsInhibitManagerV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<ZwpKeyboardShortcutsInhibitManagerV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<ZwpKeyboardShortcutsInhibitManagerV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        manager: &ZwpKeyboardShortcutsInhibitManagerV1,
        request: zwp_keyboard_shortcuts_inhibit_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let zwp_keyboard_shortcuts_inhibit_manager_v1::Request::InhibitShortcuts {
            id,
            surface,
            ..
        } = request
        else {
            return;
        };
        let surface = surface.id();
        let resource = data_init.init(id, ());
        if state
            .shortcuts
            .inhibitors
            .iter()
            .any(|inhibitor| inhibitor.surface == surface)
        {
            manager.post_error(
                zwp_keyboard_shortcuts_inhibit_manager_v1::Error::AlreadyInhibited,
                "the surface already inhibits shortcuts",
            );
            return;
        }
        let inhibitor = resource.id();
        state.shortcuts.inhibitors.push(Inhibitor {
            surface: surface.clone(),
            resource,
            allowed: false,
            request: None,
            restored: false,
        });
        state.ask_inhibit(&inhibitor, &surface);
    }
}

impl Dispatch<ZwpKeyboardShortcutsInhibitorV1, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ZwpKeyboardShortcutsInhibitorV1,
        _: zwp_keyboard_shortcuts_inhibitor_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }

    fn destroyed(
        state: &mut Self,
        _: ClientId,
        resource: &ZwpKeyboardShortcutsInhibitorV1,
        _: &(),
    ) {
        state.shortcuts.inhibitors.retain(|inhibitor| {
            let gone = inhibitor.resource == *resource;
            if gone && let Some(request) = &inhibitor.request {
                request.cancelled();
            }
            !gone
        });
    }
}
