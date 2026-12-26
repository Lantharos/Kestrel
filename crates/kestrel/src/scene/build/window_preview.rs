use wayland_server::backend::ObjectId;

use crate::rect::Rect;
use crate::scene::{Element, Motion};
use crate::state::State;
use crate::surface::WindowPreview;

impl State {
    pub(in crate::scene) fn push_window_previews(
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
            element.moved(motion);
            element.copy = Some(preview.id.clone());
        }
        if let Some(clip) = preview.clip {
            crop_elements(elements, start, motion, clip.translate(origin.0, origin.1));
        }
    }
}

pub(in crate::scene) fn crop_elements(
    elements: &mut Vec<Element>,
    start: usize,
    motion: Motion,
    clip: Rect,
) {
    let kept = unshown(motion, clip);
    let mut index = start;
    while index < elements.len() {
        if crop(&mut elements[index], kept) {
            index += 1;
        } else {
            elements.remove(index);
        }
    }
}

fn unshown(motion: Motion, shown: Rect) -> Rect {
    let back = |value: i32, origin: f32, offset: f32, scale: f32| {
        origin + (value as f32 - offset - origin) / scale
    };
    let (x0, y0) = (
        back(shown.x0, motion.origin.0, motion.offset.0, motion.scale.0).floor() as i32,
        back(shown.y0, motion.origin.1, motion.offset.1, motion.scale.1).floor() as i32,
    );
    let (x1, y1) = (
        back(shown.x1, motion.origin.0, motion.offset.0, motion.scale.0).ceil() as i32,
        back(shown.y1, motion.origin.1, motion.offset.1, motion.scale.1).ceil() as i32,
    );
    Rect::new(x0, y0, x1 - x0, y1 - y0)
}

fn crop(element: &mut Element, kept: Rect) -> bool {
    let rect = element.rect;
    let cropped = rect.intersect(kept);
    if cropped.is_empty() {
        return false;
    }
    if cropped != rect {
        let [x, y, width, height] = element.source;
        let (w, h) = (rect.width() as f32, rect.height() as f32);
        element.source = [
            x + (cropped.x0 - rect.x0) as f32 / w * width,
            y + (cropped.y0 - rect.y0) as f32 / h * height,
            width * cropped.width() as f32 / w,
            height * cropped.height() as f32 / h,
        ];
        element.crop_offset.0 += cropped.x0 - rect.x0;
        element.crop_offset.1 += cropped.y0 - rect.y0;
        element.rect = cropped;
        if let Some(glass) = &mut element.glass {
            for piece in &mut glass.pieces {
                piece.rect = piece.rect.intersect(cropped);
            }
            glass.pieces.retain(|piece| !piece.rect.is_empty());
        }
    }
    true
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
