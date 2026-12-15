use wayland_protocols::wp::text_input::zv3::server::zwp_text_input_v3::{
    ChangeCause, ContentHint, ContentPurpose,
};
use wayland_protocols_misc::zwp_input_method_v2::server::{
    zwp_input_method_manager_v2::{self, ZwpInputMethodManagerV2},
    zwp_input_method_v2::{self, ZwpInputMethodV2},
    zwp_input_popup_surface_v2::{self, ZwpInputPopupSurfaceV2},
};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New};

use crate::state::State;

#[derive(Default)]
struct Pending {
    preedit: Option<(String, i32, i32)>,
    delete: Option<(u32, u32)>,
    commit: Option<String>,
}

pub(crate) struct Method {
    pub(crate) resource: ZwpInputMethodV2,
    pub(crate) grab: Option<super::grab::Grab>,
    pending: Pending,
    dones: u32,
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
}

impl Dispatch<ZwpInputMethodManagerV2, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &ZwpInputMethodManagerV2,
        request: zwp_input_method_manager_v2::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let zwp_input_method_manager_v2::Request::GetInputMethod { input_method, .. } = request {
            let resource = data_init.init(input_method, ());
            if state.text.method.is_some() {
                resource.unavailable();
                return;
            }
            state.text.method = Some(Method {
                resource,
                grab: None,
                pending: Pending::default(),
                dones: 0,
            });
            if state.active_text_input().is_some() {
                state.activate_method();
            }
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
        let Some(method) = state
            .text
            .method
            .as_mut()
            .filter(|method| &method.resource == resource)
        else {
            if let zwp_input_method_v2::Request::GetInputPopupSurface { id, .. } = request {
                data_init.init(id, ());
            }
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
                if serial == method.dones {
                    state.send_to_field(pending.preedit, pending.delete, pending.commit);
                }
            }
            zwp_input_method_v2::Request::GetInputPopupSurface { id, .. } => {
                data_init.init(id, ());
            }
            zwp_input_method_v2::Request::GrabKeyboard { keyboard } => {
                let grab = data_init.init(keyboard, ());
                state.start_keyboard_grab(grab);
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

impl Dispatch<ZwpInputPopupSurfaceV2, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ZwpInputPopupSurfaceV2,
        _: zwp_input_popup_surface_v2::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }
}

impl State {
    pub(crate) fn activate_method(&mut self) {
        let Some(method) = &self.text.method else {
            return;
        };
        method.resource.activate();
        self.update_method();
    }

    pub(crate) fn update_method(&mut self) {
        let Some(field) = self.active_text_input().map(|input| input.current.clone()) else {
            return;
        };
        let Some(method) = &mut self.text.method else {
            return;
        };
        if let Some((text, cursor, anchor)) = field.surrounding {
            method
                .resource
                .surrounding_text(text, cursor as u32, anchor as u32);
        }
        method
            .resource
            .text_change_cause(field.cause.unwrap_or(ChangeCause::InputMethod));
        let (hint, purpose) = field
            .content
            .unwrap_or((ContentHint::None, ContentPurpose::Normal));
        method.resource.content_type(hint, purpose);
        method.resource.done();
        method.dones = method.dones.wrapping_add(1);
    }

    pub(crate) fn deactivate_method(&mut self) {
        let Some(method) = &mut self.text.method else {
            return;
        };
        method.resource.deactivate();
        method.resource.done();
        method.dones = method.dones.wrapping_add(1);
    }

    fn forget_method(&mut self, resource: &ZwpInputMethodV2) {
        if self
            .text
            .method
            .as_ref()
            .is_some_and(|method| &method.resource == resource)
        {
            self.text.method = None;
        }
    }
}
