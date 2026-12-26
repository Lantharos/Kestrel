use wayland_protocols::wp::text_input::zv3::server::zwp_text_input_v3::{
    ChangeCause, ContentHint, ContentPurpose,
};
use wayland_protocols_misc::zwp_input_method_v2::server::{
    zwp_input_method_manager_v2::{self, ZwpInputMethodManagerV2},
    zwp_input_method_v2::{self, ZwpInputMethodV2},
};
use wayland_server::Resource;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New};

use crate::state::State;
use crate::wayland::{ClientState, unconfined};

use super::text_input::Field;

#[derive(Default)]
struct Pending {
    preedit: Option<(String, i32, i32)>,
    delete: Option<(u32, u32)>,
    commit: Option<String>,
}

pub(crate) struct Method {
    pub(super) agent: bool,
    pub(super) auxiliary: bool,
    serial: u32,
    field_since: u32,
    pub(crate) resource: ZwpInputMethodV2,
    pub(crate) grab: Option<super::grab::Grab>,
    pending: Pending,
}

impl GlobalDispatch<ZwpInputMethodManagerV2, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<ZwpInputMethodManagerV2>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }

    fn can_view(client: Client, _: &()) -> bool {
        unconfined(&client)
    }
}

impl Dispatch<ZwpInputMethodManagerV2, ()> for State {
    fn request(
        state: &mut Self,
        client: &Client,
        _: &ZwpInputMethodManagerV2,
        request: zwp_input_method_manager_v2::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let zwp_input_method_manager_v2::Request::GetInputMethod { input_method, seat } = request
        {
            let resource = data_init.init(input_method, ());
            let agent = seat.data::<crate::wayland::seat::tandem::Agent>().is_some();
            let auxiliary = !agent
                && client
                    .get_data::<ClientState>()
                    .is_some_and(|data| data.trust.shell || data.trust.keyboard);
            if !auxiliary
                && state
                    .text
                    .methods
                    .iter()
                    .any(|m| m.agent == agent && !m.auxiliary)
            {
                resource.unavailable();
                return;
            }
            let mut method = Method {
                agent,
                auxiliary,
                serial: 0,
                field_since: 1,
                resource,
                grab: None,
                pending: Pending::default(),
            };
            if let Some(input) = state.field_for(agent) {
                method.resource.activate();
                method.update(&input.current, state.lock.locked);
            }
            state.text.methods.push(method);
        }
    }
}

impl Dispatch<ZwpInputMethodV2, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        resource: &ZwpInputMethodV2,
        request: zwp_input_method_v2::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let request = match request {
            zwp_input_method_v2::Request::GetInputPopupSurface { id, surface } => {
                return state.add_input_popup(resource, id, &surface, data_init);
            }
            zwp_input_method_v2::Request::GrabKeyboard { keyboard } => {
                let grab = data_init.init(keyboard, ());
                return state.start_keyboard_grab(resource, grab);
            }
            request => request,
        };
        let Some(method) = state
            .text
            .methods
            .iter_mut()
            .find(|method| &method.resource == resource)
        else {
            return;
        };
        match request {
            zwp_input_method_v2::Request::CommitString { text } => {
                method.pending.commit = Some(text);
            }
            zwp_input_method_v2::Request::SetPreeditString {
                text,
                cursor_begin,
                cursor_end,
            } => method.pending.preedit = Some((text, cursor_begin, cursor_end)),
            zwp_input_method_v2::Request::DeleteSurroundingText {
                before_length,
                after_length,
            } => method.pending.delete = Some((before_length, after_length)),
            zwp_input_method_v2::Request::Commit { serial } => {
                let pending = std::mem::take(&mut method.pending);
                if !method.knew_field(serial) {
                    return;
                }
                let agent = method.agent;
                state.send_to_field(agent, pending.preedit, pending.delete, pending.commit);
            }
            zwp_input_method_v2::Request::Destroy => state.forget_method(resource),
            _ => {}
        }
    }

    fn destroyed(
        state: &mut Self,
        _: wayland_server::backend::ClientId,
        resource: &ZwpInputMethodV2,
        _: &(),
    ) {
        state.forget_method(resource);
    }
}

impl State {
    pub(crate) fn activate_methods(&mut self, agent: bool) {
        if !agent {
            self.field_left();
        }
        for method in self.text.methods.iter_mut().filter(|m| m.agent == agent) {
            method.resource.activate();
            method.field_since = method.serial.wrapping_add(1);
        }
        self.update_methods(agent);
    }

    pub(crate) fn update_methods(&mut self, agent: bool) {
        let Some(field) = self.field_for(agent).map(|input| input.current.clone()) else {
            return;
        };
        for method in self.text.methods.iter_mut().filter(|m| m.agent == agent) {
            method.update(&field, self.lock.locked);
        }
    }

    pub(crate) fn deactivate_methods(&mut self, agent: bool) {
        if !agent {
            self.field_left();
        }
        for method in self.text.methods.iter_mut().filter(|m| m.agent == agent) {
            method.pending = Pending::default();
            method.resource.deactivate();
            method.serial = method.serial.wrapping_add(1);
            method.resource.done();
        }
    }

    fn field_left(&mut self) {
        self.text.grabbed.clear();
        self.text.compose.leave();
    }

    fn forget_method(&mut self, resource: &ZwpInputMethodV2) {
        self.text
            .methods
            .retain(|method| &method.resource != resource);
    }
}

impl Method {
    fn knew_field(&self, serial: u32) -> bool {
        serial.wrapping_sub(self.field_since) <= self.serial.wrapping_sub(self.field_since)
    }

    fn update(&mut self, field: &Field, locked: bool) {
        let (hint, purpose) = field
            .content
            .unwrap_or((ContentHint::None, ContentPurpose::Normal));
        let sensitive = locked || field.secret();
        if !sensitive && let Some((text, cursor, anchor)) = &field.surrounding {
            self.resource
                .surrounding_text(text.clone(), *cursor as u32, *anchor as u32);
        }
        self.resource
            .text_change_cause(field.cause.unwrap_or(ChangeCause::InputMethod));
        self.resource.content_type(hint, purpose);
        self.serial = self.serial.wrapping_add(1);
        self.resource.done();
    }
}
