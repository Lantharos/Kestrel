use std::collections::HashMap;

use xcursor::CursorTheme;
use xcursor::parser::{Image, parse_xcursor};

const NAMES: [&str; 36] = [
    "default",
    "context-menu",
    "help",
    "pointer",
    "progress",
    "wait",
    "cell",
    "crosshair",
    "text",
    "vertical-text",
    "alias",
    "copy",
    "move",
    "no-drop",
    "not-allowed",
    "grab",
    "grabbing",
    "e-resize",
    "n-resize",
    "ne-resize",
    "nw-resize",
    "s-resize",
    "se-resize",
    "sw-resize",
    "w-resize",
    "ew-resize",
    "ns-resize",
    "nesw-resize",
    "nwse-resize",
    "col-resize",
    "row-resize",
    "all-scroll",
    "zoom-in",
    "zoom-out",
    "dnd-ask",
    "all-resize",
];
const DEFAULT_SIZE: u32 = 24;

pub(crate) struct Picture {
    pub(crate) size: (u32, u32),
    pub(crate) hotspot: (u32, u32),
    pub(crate) pixels: Vec<u8>,
}

pub(crate) struct Theme {
    theme: CursorTheme,
    size: u32,
    loaded: HashMap<u32, Vec<Image>>,
}

impl Theme {
    pub(crate) fn load() -> Self {
        let name = std::env::var("XCURSOR_THEME").unwrap_or_else(|_| "default".into());
        let size = std::env::var("XCURSOR_SIZE")
            .ok()
            .and_then(|size| size.parse().ok())
            .unwrap_or(DEFAULT_SIZE);
        Self {
            theme: CursorTheme::load(&name),
            size,
            loaded: HashMap::new(),
        }
    }

    pub(crate) fn picture(&mut self, shape: u32, scale: f64, fits: (u32, u32)) -> Option<Picture> {
        if !self.loaded.contains_key(&shape) {
            let images = self
                .read(shape)
                .or_else(|| self.read(1))
                .unwrap_or_default();
            self.loaded.insert(shape, images);
        }
        let wanted = (f64::from(self.size) * scale).round() as u32;
        let image = self.loaded[&shape]
            .iter()
            .filter(|image| image.width <= fits.0 && image.height <= fits.1)
            .min_by_key(|image| image.size.abs_diff(wanted))?;
        Some(Picture {
            size: (image.width, image.height),
            hotspot: (image.xhot, image.yhot),
            pixels: image.pixels_rgba.clone(),
        })
    }

    fn read(&self, shape: u32) -> Option<Vec<Image>> {
        let name = NAMES.get(shape.checked_sub(1)? as usize)?;
        let path = self.theme.load_icon(name)?;
        parse_xcursor(&std::fs::read(path).ok()?)
    }
}
