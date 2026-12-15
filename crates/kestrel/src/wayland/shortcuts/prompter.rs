use kestrel_protocols::shortcuts::server::{
    kestrel_shortcut_inhibit_prompter_v1::{self, KestrelShortcutInhibitPrompterV1},
    kestrel_shortcut_inhibit_request_v1::{self, KestrelShortcutInhibitRequestV1},
};
use wayland_server::backend::{ClientId, ObjectId};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use crate::state::State;
use crate::wayland::unconfined;

pub(super) fn create_global(display: &DisplayHandle) {
    display.create_global::<State, KestrelShortcutInhibitPrompterV1, ()>(1, ());
}

impl GlobalDispatch<KestrelShortcutInhibitPrompterV1, ()> for State {
    fn bind(
        state: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<KestrelShortcutInhibitPrompterV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        state.shortcuts.prompter = Some(data_init.init(resource, ()));
    }

    fn can_view(client: Client, _: &()) -> bool {
        unconfined(&client)
    }
}

impl Dispatch<KestrelShortcutInhibitPrompterV1, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &KestrelShortcutInhibitPrompterV1,
        _: kestrel_shortcut_inhibit_prompter_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }

    fn destroyed(
        state: &mut Self,
        _: ClientId,
        prompter: &KestrelShortcutInhibitPrompterV1,
        _: &(),
    ) {
        if state.shortcuts.prompter.as_ref() == Some(prompter) {
            state.shortcuts.prompter = None;
        }
    }
}

impl Dispatch<KestrelShortcutInhibitRequestV1, ObjectId> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        request: &KestrelShortcutInhibitRequestV1,
        message: kestrel_shortcut_inhibit_request_v1::Request,
        inhibitor: &ObjectId,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        let allowed = match message {
            kestrel_shortcut_inhibit_request_v1::Request::Allow => true,
            kestrel_shortcut_inhibit_request_v1::Request::Deny => false,
            _ => return,
        };
        state.answer_inhibit(request, inhibitor, allowed);
    }

    fn destroyed(
        state: &mut Self,
        _: ClientId,
        request: &KestrelShortcutInhibitRequestV1,
        inhibitor: &ObjectId,
    ) {
        state.answer_inhibit(request, inhibitor, false);
    }
}

impl State {
    pub(crate) fn ask_inhibit(&mut self, inhibitor: &ObjectId, surface: &ObjectId) {
        let Some(prompter) = self.shortcuts.prompter.clone() else {
            return;
        };
        let Some(client) = prompter.client() else {
            return;
        };
        let Ok(request) = client.create_resource::<KestrelShortcutInhibitRequestV1, _, State>(
            &self.display,
            prompter.version(),
            inhibitor.clone(),
        ) else {
            return;
        };
        let window = self.windows.window(&self.windows.root_of(surface));
        let (app_id, title) = window.map_or_else(Default::default, |window| {
            (window.listing.app_id.clone(), window.listing.title.clone())
        });
        let pid = window
            .and_then(|window| window.pid)
            .and_then(|pid| u32::try_from(pid).ok())
            .unwrap_or(0);
        prompter.request(&request, app_id, title, pid);
        if let Some(asking) = self
            .shortcuts
            .inhibitors
            .iter_mut()
            .find(|known| known.resource.id() == *inhibitor)
        {
            asking.request = Some(request);
        }
    }

    fn answer_inhibit(
        &mut self,
        request: &KestrelShortcutInhibitRequestV1,
        inhibitor: &ObjectId,
        allowed: bool,
    ) {
        let focus = self.seat.keyboard_focus.clone();
        let Some(asked) = self.shortcuts.inhibitors.iter_mut().find(|known| {
            known.resource.id() == *inhibitor && known.request.as_ref() == Some(request)
        }) else {
            return;
        };
        asked.request = None;
        asked.allowed = allowed;
        if allowed && focus.as_ref() == Some(&asked.surface) {
            asked.resource.active();
        }
    }
}
