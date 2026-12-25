use kestrel_protocols::alert::server::{
    kestrel_alert_manager_v1::{self, KestrelAlertManagerV1},
    kestrel_alert_v1::{self, KestrelAlertV1},
};
use wayland_server::backend::{ClientId, ObjectId};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use super::{Alert, Owner, Stage};
use crate::state::State;
use crate::wayland::strings::{LONGEST_NAME, LONGEST_TEXT, shortened};

const MAX_BUTTONS: usize = 6;
const DEFAULT: u32 = 1;
const CANCEL: u32 = 2;
const DESTRUCTIVE: u32 = 3;

impl GlobalDispatch<KestrelAlertManagerV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<KestrelAlertManagerV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }
}

impl Dispatch<KestrelAlertManagerV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &KestrelAlertManagerV1,
        request: kestrel_alert_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let kestrel_alert_manager_v1::Request::GetAlert { id, parent } = request else {
            return;
        };
        let resource = data_init.init(id, ());
        state.alerts.alerts.push(Alert {
            resource,
            parent: parent.and_then(|parent| parent.data::<ObjectId>().cloned()),
            title: String::new(),
            message: String::new(),
            buttons: Vec::new(),
            field: None,
            details: None,
            titlebar_height: -1,
            stage: Stage::Describing,
        });
    }
}

impl Dispatch<KestrelAlertV1, ()> for State {
    fn request(
        state: &mut Self,
        client: &Client,
        resource: &KestrelAlertV1,
        request: kestrel_alert_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if matches!(request, kestrel_alert_v1::Request::Destroy) {
            return;
        }
        let Some(alert) = state.alerts.get_mut(&resource.id()) else {
            return;
        };
        if !matches!(alert.stage, Stage::Describing) {
            resource.post_error(
                kestrel_alert_v1::Error::AlreadyShown,
                "kestrel_alert_v1 can't change after show",
            );
            return;
        }
        match request {
            kestrel_alert_v1::Request::SetTitle { title } => {
                alert.title = shortened(title, LONGEST_NAME);
            }
            kestrel_alert_v1::Request::SetMessage { message } => {
                alert.message = shortened(message, LONGEST_TEXT);
            }
            kestrel_alert_v1::Request::AddButton { label, role } => {
                let role = crate::wayland::shell::raw(role);
                if role > DESTRUCTIVE {
                    resource.post_error(
                        kestrel_alert_v1::Error::InvalidRole,
                        format!("{role} isn't a kestrel_alert_v1 button role"),
                    );
                } else if alert.buttons.len() == MAX_BUTTONS {
                    resource.post_error(
                        kestrel_alert_v1::Error::TooManyButtons,
                        "a kestrel_alert_v1 has at most 6 buttons",
                    );
                } else if matches!(role, DEFAULT | CANCEL)
                    && alert.buttons.iter().any(|(_, known)| *known == role)
                {
                    resource.post_error(
                        kestrel_alert_v1::Error::DuplicateRole,
                        "a kestrel_alert_v1 has only one default and one cancel button",
                    );
                } else {
                    alert.buttons.push((shortened(label, LONGEST_NAME), role));
                }
            }
            kestrel_alert_v1::Request::SetField { text, placeholder } => {
                alert.field = Some((
                    shortened(text, LONGEST_TEXT),
                    shortened(placeholder, LONGEST_NAME),
                ));
            }
            kestrel_alert_v1::Request::SetDetails { text } => {
                alert.details = Some(shortened(text, LONGEST_TEXT));
            }
            kestrel_alert_v1::Request::SetTitlebarHeight { height } => {
                alert.titlebar_height = i32::try_from(height).unwrap_or(i32::MAX);
            }
            kestrel_alert_v1::Request::Show => {
                if alert.buttons.is_empty() {
                    resource.post_error(
                        kestrel_alert_v1::Error::NoButtons,
                        "a kestrel_alert_v1 needs a button",
                    );
                    return;
                }
                let parent = alert.parent.take();
                let owner = match parent.filter(|parent| {
                    state
                        .windows
                        .window(parent)
                        .is_some_and(|window| window.mapped)
                }) {
                    Some(window) => Owner::Window(window),
                    None => Owner::Client(client.id()),
                };
                let alert = state.alerts.get_mut(&resource.id()).expect("found above");
                alert.stage = Stage::Waiting(owner.clone());
                state.present_next(&owner);
            }
            _ => {}
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, resource: &KestrelAlertV1, _: &()) {
        let Some(index) = state
            .alerts
            .alerts
            .iter()
            .position(|alert| alert.resource == *resource)
        else {
            return;
        };
        let alert = state.alerts.alerts.remove(index);
        if let Stage::Presented(owner, shell) = alert.stage {
            shell.dismissed();
            state.present_next(&owner);
        }
    }
}
