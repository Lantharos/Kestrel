use wayland_protocols_misc::zwp_input_method_v2::server::{
    zwp_input_method_v2::ZwpInputMethodV2,
    zwp_input_popup_surface_v2::{self, ZwpInputPopupSurfaceV2},
};
use wayland_server::backend::{ClientId, ObjectId};
use wayland_server::protocol::wl_surface::WlSurface;
use wayland_server::{Client, DataInit, Dispatch, DisplayHandle, New, Resource};

use crate::rect::Rect;
use crate::scene::Element;
use crate::state::State;
use crate::surface::Role;

pub(crate) struct InputPopup {
    agent: bool,
    resource: ZwpInputPopupSurfaceV2,
    pub(crate) surface: ObjectId,
    told: Option<Rect>,
}

impl Dispatch<ZwpInputPopupSurfaceV2, ()> for State {
    fn request(
        state: &mut Self,
        _: &Client,
        resource: &ZwpInputPopupSurfaceV2,
        request: zwp_input_popup_surface_v2::Request,
        _: &(),
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        if let zwp_input_popup_surface_v2::Request::Destroy = request {
            state.forget_input_popup(resource);
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, resource: &ZwpInputPopupSurfaceV2, _: &()) {
        state.forget_input_popup(resource);
    }
}

impl State {
    pub(super) fn add_input_popup(
        &mut self,
        method: &ZwpInputMethodV2,
        id: New<ZwpInputPopupSurfaceV2>,
        surface: &WlSurface,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let resource = data_init.init(id, ());
        let Some(popup) = self.surfaces.get_mut(&surface.id()) else {
            return;
        };
        if !matches!(popup.role, Role::None | Role::InputPopup) {
            method.post_error(0u32, "the surface already has a role");
            return;
        }
        popup.role = Role::InputPopup;
        self.text.popups.push(InputPopup {
            agent: self
                .text
                .methods
                .iter()
                .any(|m| m.agent && &m.resource == method),
            resource,
            surface: surface.id(),
            told: None,
        });
    }

    fn forget_input_popup(&mut self, resource: &ZwpInputPopupSurfaceV2) {
        self.text.popups.retain(|popup| &popup.resource != resource);
        self.damaged = true;
    }

    fn text_cursor(&self, elements: &[Element], agent: bool) -> Option<Rect> {
        let input = self.field_for(agent)?;
        let (x, y, width, height) = input.current.cursor?;
        let focus = input.focus.as_ref()?;
        let field = elements
            .iter()
            .find(|element| &element.surface == focus && element.copy.is_none())?;
        Some(Rect::new(
            field.rect.x0 + x,
            field.rect.y0 + y,
            width.max(1),
            height.max(1),
        ))
    }

    pub(crate) fn input_popup_origin(
        &self,
        popup: &InputPopup,
        elements: &[Element],
    ) -> Option<(i32, i32)> {
        let cursor = self.text_cursor(elements, popup.agent)?;
        let (width, height) = self.surfaces.get(&popup.surface)?.size()?;
        let output = self
            .output_at((f64::from(cursor.x0), f64::from(cursor.y0)))?
            .rect();
        let x = cursor.x0.min(output.x1 - width).max(output.x0);
        let below = cursor.y1;
        let y = if below + height <= output.y1 || cursor.y0 - height < output.y0 {
            below
        } else {
            cursor.y0 - height
        };
        Some((x, y))
    }

    pub(crate) fn tell_input_popups(&mut self) {
        let cursors = [false, true].map(|agent| self.text_cursor(&self.scene.elements, agent));
        for popup in &mut self.text.popups {
            let Some(cursor) = cursors[usize::from(popup.agent)] else {
                continue;
            };
            let Some(shown) = self
                .scene
                .elements
                .iter()
                .find(|element| element.surface == popup.surface)
            else {
                continue;
            };
            let relative = cursor.translate(-shown.rect.x0, -shown.rect.y0);
            if popup.told != Some(relative) {
                popup.resource.text_input_rectangle(
                    relative.x0,
                    relative.y0,
                    relative.width(),
                    relative.height(),
                );
                popup.told = Some(relative);
            }
        }
    }
}
