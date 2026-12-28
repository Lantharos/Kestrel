use wayland_server::backend::ObjectId;

use crate::rect::Rect;
use crate::surface::{PreviewChange, Surface};

pub(crate) struct WindowPreview {
    pub(crate) id: ObjectId,
    pub(crate) window: Option<ObjectId>,
    pub(crate) area: Option<Rect>,
    pub(crate) clip: Option<Rect>,
    pub(crate) opacity: f32,
}

impl WindowPreview {
    pub(crate) fn new(id: ObjectId, window: Option<ObjectId>) -> Self {
        Self {
            id,
            window,
            area: None,
            clip: None,
            opacity: 1.0,
        }
    }
}

impl Surface {
    pub(super) fn change_window_preview(&mut self, id: &ObjectId, change: PreviewChange) {
        let Some(index) = self
            .window_previews
            .iter()
            .position(|preview| preview.id == *id)
        else {
            return;
        };
        let preview = &mut self.window_previews[index];
        match change {
            PreviewChange::Area(area) => preview.area = Some(area),
            PreviewChange::Clip(clip) => preview.clip = (!clip.is_empty()).then_some(clip),
            PreviewChange::Opacity(opacity) => preview.opacity = opacity,
            PreviewChange::Raised => self.window_previews[index..].rotate_left(1),
            PreviewChange::Gone => {
                self.window_previews.remove(index);
            }
        }
    }
}
