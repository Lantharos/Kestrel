use crate::settings::Animations;
use wayland_server::backend::ObjectId;

use crate::rect::Rect;
use crate::state::State;
use crate::windows::{Shell, Window};

impl Window {
    pub(crate) fn dialog(&self) -> bool {
        match self.shell {
            Shell::Xdg { .. } => self.parent.is_some(),
            Shell::X11(_) => self.x11_dialog,
        }
    }
}

impl State {
    pub(crate) fn target_frame(&self, id: &ObjectId) -> Option<Rect> {
        let window = self.windows.window(id)?;
        if window.size.0 <= 0 || window.size.1 <= 0 {
            return self.window_frame(id);
        }
        Some(window.outer(Rect::new(
            window.position.0,
            window.position.1,
            window.size.0,
            window.size.1,
        )))
    }

    pub(crate) fn opens_as_dialog(&self, id: &ObjectId) -> bool {
        self.windows.window(id).is_some_and(Window::dialog)
    }

    pub(crate) fn morphs_window(&self, id: &ObjectId) -> bool {
        self.windows
            .window(id)
            .is_some_and(|window| window.visible() && !window.dialog())
    }

    pub(crate) fn minimize_target(&self, id: &ObjectId) -> Option<Rect> {
        let frame = self.window_frame(id)?;
        let window = self.windows.window(id)?;
        let output = self.output_rects_for(frame).0;
        if window.fullscreen || frame == output {
            return None;
        }
        Some(self.icon_rect(id).unwrap_or(Rect::new(
            output.x0 + output.width() / 2,
            output.y1,
            0,
            0,
        )))
    }

    fn icon_rect(&self, id: &ObjectId) -> Option<Rect> {
        let (surface, rect) = self.windows.window(id)?.icon.as_ref()?;
        let origin = self.windows.geometry_origin(surface)?;
        Some(rect.translate(origin.0, origin.1))
    }

    fn only_window_of_app(&self, id: &ObjectId) -> bool {
        let Some(window) = self.windows.window(id) else {
            return false;
        };
        let app = &window.listing.app_id;
        self.windows
            .stack
            .iter()
            .filter(|other| other.mapped && other.listing.app_id == *app)
            .count()
            == 1
    }

    pub(crate) fn open_origin(&self, id: &ObjectId) -> Option<Rect> {
        if !self.only_window_of_app(id) || self.opens_as_dialog(id) {
            return None;
        }
        self.icon_rect(id)
    }

    pub(crate) fn awaits_icon(&self, id: &ObjectId) -> bool {
        self.animations == Animations::Full
            && !self.opens_as_dialog(id)
            && self.only_window_of_app(id)
            && !self.toplevel_lists.is_empty()
    }
}
