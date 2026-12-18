use kestrel_protocols::alert_shell::server::{
    kestrel_alert_sheet_manager_v1::{self, KestrelAlertSheetManagerV1},
    kestrel_alert_sheet_v1::{self, KestrelAlertSheetV1},
    kestrel_alert_shell_v1::{self, KestrelAlertShellV1},
    kestrel_shell_alert_v1::{self, KestrelShellAlertV1},
};
use wayland_server::backend::{ClientId, ObjectId};
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource};

use super::{Alert, Owner, Stage};
use crate::state::State;
use crate::surface::Role;
use crate::wayland::{ClientState, unconfined};
use crate::windows::{Sheet, SheetColor};

impl State {
    pub(super) fn present_next(&mut self, owner: &Owner) {
        loop {
            if self
                .alerts
                .alerts
                .iter()
                .any(|alert| alert.presented().is_some() && alert.owner() == Some(owner))
            {
                return;
            }
            let Some(index) = self
                .alerts
                .alerts
                .iter()
                .position(|alert| alert.owner() == Some(owner))
            else {
                return;
            };
            let Some(shell) = self.alerts.shells.last().cloned() else {
                let alert = &mut self.alerts.alerts[index];
                alert.resource.cancelled();
                alert.stage = Stage::Settled;
                continue;
            };
            let Some(shown) = shell.client().and_then(|client| {
                client
                    .create_resource::<KestrelShellAlertV1, _, State>(
                        &self.display,
                        shell.version(),
                        (),
                    )
                    .ok()
            }) else {
                return;
            };
            shell.alert(&shown);
            let alert = &self.alerts.alerts[index];
            self.describe_alert(alert, owner, &shown);
            self.alerts.alerts[index].stage = Stage::Presented(owner.clone(), shown);
            return;
        }
    }

    fn describe_alert(&self, alert: &Alert, owner: &Owner, shown: &KestrelShellAlertV1) {
        shown.text(alert.title.clone(), alert.message.clone());
        for (label, role) in &alert.buttons {
            let role = kestrel_shell_alert_v1::Role::try_from(*role)
                .expect("roles are checked when buttons are added");
            shown.button(label.clone(), role);
        }
        if let Some((text, placeholder)) = &alert.field {
            shown.field(text.clone(), placeholder.clone());
        }
        if let Some(details) = &alert.details {
            shown.details(details.clone());
        }
        if let Owner::Window(window) = owner
            && let Some(window) = self.windows.window(window)
        {
            shown.sheet(window.listing.identifier.clone(), alert.titlebar_height);
        }
        if let Some(app_id) = self.app_of(alert) {
            shown.app(app_id);
        }
        shown.done();
    }

    fn app_of(&self, alert: &Alert) -> Option<String> {
        let client = alert.resource.client()?;
        let trust = &client.get_data::<ClientState>()?.trust;
        if let Some(app_id) = trust.sandbox.app_id() {
            return Some(app_id.to_owned());
        }
        if trust.confined {
            return None;
        }
        let resource = alert.resource.id();
        self.windows
            .stack
            .iter()
            .find(|window| {
                window.mapped
                    && !window.listing.app_id.is_empty()
                    && window.surface.same_client_as(&resource)
            })
            .map(|window| window.listing.app_id.clone())
    }

    fn answer_alert(&mut self, shown: &KestrelShellAlertV1, choice: Option<(u32, String)>) {
        let Some(alert) = self
            .alerts
            .alerts
            .iter_mut()
            .find(|alert| alert.presented() == Some(shown))
        else {
            return;
        };
        match choice {
            Some((index, _)) if index as usize >= alert.buttons.len() => return,
            Some((index, field)) => alert.resource.chosen(index, field),
            None => alert.resource.cancelled(),
        }
        if let Stage::Presented(owner, _) = std::mem::replace(&mut alert.stage, Stage::Settled) {
            self.present_next(&owner);
        }
    }

    pub(crate) fn cancel_alerts_on(&mut self, window: &ObjectId) {
        let owner = Owner::Window(window.clone());
        for alert in &mut self.alerts.alerts {
            if alert.owner() != Some(&owner) {
                continue;
            }
            if let Some(shown) = alert.presented() {
                shown.dismissed();
            }
            alert.resource.cancelled();
            alert.stage = Stage::Settled;
        }
    }

    pub(crate) fn ring_bell(&mut self, window: Option<ObjectId>) {
        let window = window.filter(|window| self.windows.window(window).is_some());
        let identifier = window
            .as_ref()
            .and_then(|window| self.windows.window(window))
            .map(|window| window.listing.identifier.clone())
            .unwrap_or_default();
        for shell in &self.alerts.shells {
            shell.bell(identifier.clone());
        }
        self.flash_for_bell(window);
    }

    fn add_sheet(
        &mut self,
        manager: &KestrelAlertSheetManagerV1,
        resource: KestrelAlertSheetV1,
        surface: ObjectId,
        window: Option<ObjectId>,
        top: u32,
    ) {
        let Some(window) = window else {
            resource.closed();
            return;
        };
        if self
            .windows
            .window(&window)
            .is_some_and(|window| window.sheet.is_some())
        {
            manager.post_error(
                kestrel_alert_sheet_manager_v1::Error::SheetExists,
                "the window already has a sheet",
            );
            return;
        }
        if let Some(wl_surface) = self.surfaces.get_mut(&surface) {
            wl_surface.role = Role::Sheet;
        }
        if let Some(known) = self.windows.window_mut(&window) {
            known.sheet = Some(Sheet {
                surface,
                resource,
                top: i32::try_from(top).unwrap_or(i32::MAX),
                sent: None,
                color: SheetColor::Wanted,
            });
        }
        self.configure_sheet(&window);
        self.damaged = true;
    }
}

impl GlobalDispatch<KestrelAlertShellV1, ()> for State {
    fn bind(
        state: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<KestrelAlertShellV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        state.alerts.shells.push(data_init.init(resource, ()));
    }

    fn can_view(client: Client, _: &()) -> bool {
        unconfined(&client)
    }
}

impl Dispatch<KestrelAlertShellV1, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &KestrelAlertShellV1,
        _: kestrel_alert_shell_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }

    fn destroyed(state: &mut Self, _: ClientId, shell: &KestrelAlertShellV1, _: &()) {
        state.alerts.shells.retain(|known| known != shell);
    }
}

impl GlobalDispatch<KestrelAlertSheetManagerV1, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<KestrelAlertSheetManagerV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
    }

    fn can_view(client: Client, _: &()) -> bool {
        unconfined(&client)
    }
}

impl Dispatch<KestrelAlertSheetManagerV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        manager: &KestrelAlertSheetManagerV1,
        request: kestrel_alert_sheet_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let kestrel_alert_sheet_manager_v1::Request::GetSheet {
            id,
            surface,
            handle,
            top,
        } = request
        else {
            return;
        };
        if state
            .surfaces
            .get(&surface.id())
            .is_some_and(|surface| surface.role != Role::None)
        {
            manager.post_error(
                kestrel_alert_sheet_manager_v1::Error::Role,
                "the surface already has a role",
            );
            return;
        }
        let window = handle
            .data::<ObjectId>()
            .filter(|window| {
                state
                    .windows
                    .window(window)
                    .is_some_and(|window| window.mapped)
            })
            .cloned();
        let resource = data_init.init(id, ());
        state.add_sheet(manager, resource, surface.id(), window, top);
    }
}

impl Dispatch<KestrelShellAlertV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        shown: &KestrelShellAlertV1,
        request: kestrel_shell_alert_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        match request {
            kestrel_shell_alert_v1::Request::Choose { index, field } => {
                state.answer_alert(shown, Some((index, field)));
            }
            kestrel_shell_alert_v1::Request::Cancel => state.answer_alert(shown, None),
            _ => {}
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, shown: &KestrelShellAlertV1, _: &()) {
        state.answer_alert(shown, None);
    }
}

impl Dispatch<KestrelAlertSheetV1, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        sheet: &KestrelAlertSheetV1,
        request: kestrel_alert_sheet_v1::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let kestrel_alert_sheet_v1::Request::SetTop { top } = request {
            state.move_sheet(sheet, top);
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, sheet: &KestrelAlertSheetV1, _: &()) {
        state.drop_sheet(sheet);
    }
}
