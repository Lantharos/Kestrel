use wayland_server::backend::ObjectId;

use crate::rect::Rect;
use crate::scene::{Element, Motion};
use crate::state::State;
use crate::surface::WindowPreview;

impl State {
    pub(super) fn push_window_previews(
        &self,
        host: &ObjectId,
        origin: (i32, i32),
        elements: &mut Vec<Element>,
    ) {
        let Some(surface) = self.surfaces.get(host) else {
            return;
        };
        for preview in &surface.window_previews {
            self.push_window_preview(preview, origin, elements);
        }
    }

    fn push_window_preview(
        &self,
        preview: &WindowPreview,
        origin: (i32, i32),
        elements: &mut Vec<Element>,
    ) {
        let (Some(area), Some(window)) = (
            preview.area.filter(|area| !area.is_empty()),
            preview
                .window
                .as_ref()
                .and_then(|window| self.windows.window(window))
                .filter(|window| window.mapped),
        ) else {
            return;
        };
        let Some(frame) = self
            .windows
            .frame(window, &self.surfaces)
            .map(|frame| window.outer(frame))
        else {
            return;
        };
        let start = elements.len();
        self.push_window(window, frame, elements, false);
        let motion = fitted(frame, area.translate(origin.0, origin.1), preview.opacity);
        for element in &mut elements[start..] {
            element.motion = motion;
            element.copy = Some(preview.id.clone());
        }
    }
}

fn fitted(frame: Rect, area: Rect, opacity: f32) -> Motion {
    let (width, height) = (frame.width() as f32, frame.height() as f32);
    let scale = (area.width() as f32 / width)
        .min(area.height() as f32 / height)
        .min(1.0);
    let x = (area.x0 as f32 + (area.width() as f32 - width * scale) / 2.0).round();
    let y = (area.y0 as f32 + (area.height() as f32 - height * scale) / 2.0).round();
    Motion {
        scale: (scale, scale),
        origin: (frame.x0 as f32, frame.y0 as f32),
        offset: (x - frame.x0 as f32, y - frame.y0 as f32),
        opacity,
    }
}
