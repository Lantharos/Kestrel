use kestrel_protocols::alert_shell::server::kestrel_alert_sheet_v1::KestrelAlertSheetV1;
use wayland_server::backend::ObjectId;

use crate::state::State;
use crate::windows::{Window, Windows};

pub(crate) struct Sheet {
    pub(crate) surface: ObjectId,
    pub(crate) resource: KestrelAlertSheetV1,
    pub(crate) top: i32,
    pub(crate) sent: Option<(u32, u32)>,
    pub(crate) color: SheetColor,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SheetColor {
    Wanted,
    Reading(u32, u64),
    Known,
}

impl Windows {
    pub(crate) fn window_of_sheet(&self, surface: &ObjectId) -> Option<(&Window, &Sheet)> {
        self.stack.iter().find_map(|window| {
            window
                .sheet
                .as_ref()
                .filter(|sheet| sheet.surface == *surface)
                .map(|sheet| (window, sheet))
        })
    }
}

impl State {
    pub(crate) fn configure_sheet(&mut self, id: &ObjectId) {
        let Some(window) = self.windows.window(id) else {
            return;
        };
        let Some(sheet) = &window.sheet else {
            return;
        };
        let Some(frame) = self.windows.frame(window, &self.surfaces) else {
            return;
        };
        let samples = window.bar_height() == 0
            && self
                .surfaces
                .get(&window.surface)
                .is_some_and(|surface| surface.content.is_some());
        let wanted = (
            frame.width().max(1) as u32,
            (frame.height() - sheet.top).max(1) as u32,
        );
        match sheet.color {
            SheetColor::Wanted if samples => return,
            SheetColor::Reading(..) => return,
            _ => {}
        }
        if sheet.sent == Some(wanted) {
            return;
        }
        let serial = self.next_serial();
        let sheet = self
            .windows
            .window_mut(id)
            .and_then(|window| window.sheet.as_mut())
            .expect("found above");
        sheet.color = SheetColor::Known;
        sheet.resource.configure(serial, wanted.0, wanted.1);
        sheet.sent = Some(wanted);
    }

    pub(crate) fn move_sheet(&mut self, resource: &KestrelAlertSheetV1, top: u32) {
        let Some(window) = self.windows.stack.iter_mut().find(|window| {
            window
                .sheet
                .as_ref()
                .is_some_and(|sheet| sheet.resource == *resource)
        }) else {
            return;
        };
        let id = window.surface.clone();
        let sheet = window.sheet.as_mut().expect("found above");
        sheet.top = i32::try_from(top).unwrap_or(i32::MAX);
        sheet.color = SheetColor::Wanted;
        sheet.sent = None;
        self.configure_sheet(&id);
        self.damaged = true;
    }

    pub(crate) fn sheet_focus(&self, id: &ObjectId) -> ObjectId {
        self.windows
            .window(id)
            .and_then(|window| window.sheet.as_ref())
            .filter(|sheet| {
                self.surfaces
                    .get(&sheet.surface)
                    .is_some_and(|surface| surface.content.is_some())
            })
            .map_or_else(|| id.clone(), |sheet| sheet.surface.clone())
    }

    pub(crate) fn close_sheet(&mut self, id: &ObjectId) {
        if let Some(sheet) = self
            .windows
            .window_mut(id)
            .and_then(|window| window.sheet.take())
        {
            sheet.resource.closed();
            self.forget_sheet_role(&sheet.surface);
        }
    }

    pub(crate) fn forget_sheet(&mut self, surface: &ObjectId) {
        let Some(window) = self
            .windows
            .window_of_sheet(surface)
            .map(|(window, _)| window.surface.clone())
        else {
            return;
        };
        if let Some(window) = self.windows.window_mut(&window) {
            window.sheet = None;
        }
        self.refocus();
        self.damaged = true;
    }

    fn forget_sheet_role(&mut self, surface: &ObjectId) {
        if let Some(surface) = self.surfaces.get_mut(surface) {
            surface.role = crate::surface::Role::None;
        }
        self.refocus();
        self.damaged = true;
    }

    pub(crate) fn drop_sheet(&mut self, resource: &KestrelAlertSheetV1) {
        let Some(window) = self.windows.stack.iter_mut().find(|window| {
            window
                .sheet
                .as_ref()
                .is_some_and(|sheet| sheet.resource == *resource)
        }) else {
            return;
        };
        let sheet = window.sheet.take().expect("found above");
        self.forget_sheet_role(&sheet.surface);
    }
}
