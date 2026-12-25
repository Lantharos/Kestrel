use std::collections::HashMap;
use std::time::Duration;

use wayland_server::protocol::wl_output::Transform;
use xcursor::CursorTheme;
use xcursor::parser::{Image, parse_xcursor};

use super::dot::dot;
use crate::output::{map_point, oriented};
use crate::seat::PEN_SHAPE;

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

const SHORTEST_FRAME: Duration = Duration::from_millis(16);

pub(crate) struct Picture {
    pub(crate) nominal: u32,
    pub(crate) size: (u32, u32),
    pub(crate) hotspot: (u32, u32),
    pub(crate) pixels: Vec<u8>,
}

pub(crate) struct Theme {
    name: String,
    theme: CursorTheme,
    size: u32,
    loaded: HashMap<u32, Vec<Vec<Image>>>,
    serial: u32,
}

impl Theme {
    pub(crate) fn load(name: &str, size: u32) -> Self {
        Self {
            name: name.to_owned(),
            theme: CursorTheme::load(name),
            size,
            loaded: HashMap::new(),
            serial: 0,
        }
    }

    pub(crate) fn follow(&mut self, name: &str, size: u32) -> bool {
        if self.name == name && self.size == size {
            return false;
        }
        let serial = self.serial.wrapping_add(1);
        *self = Self::load(name, size);
        self.serial = serial;
        true
    }

    pub(crate) fn serial(&self) -> u32 {
        self.serial
    }

    pub(crate) fn size(&self) -> u32 {
        self.size
    }

    pub(crate) fn nominal(&mut self, shape: u32, scale: f64, fits: (u32, u32)) -> Option<u32> {
        if shape == PEN_SHAPE {
            let side = (32.0 * (f64::from(self.size) / 24.0 * scale)).round() as u32;
            return (side <= fits.0 && side <= fits.1).then_some(self.size);
        }
        Some(self.frames(shape, scale, fits)?[0].size)
    }

    pub(crate) fn frame(
        &mut self,
        shape: u32,
        scale: f64,
        fits: (u32, u32),
        elapsed: Duration,
    ) -> Option<(usize, Duration)> {
        let frames = self.frames(shape, scale, fits)?;
        if shape == PEN_SHAPE || frames.len() < 2 {
            return None;
        }
        let round: Duration = frames.iter().map(shown_for).sum();
        let mut into = Duration::from_nanos((elapsed.as_nanos() % round.as_nanos()) as u64);
        for (index, image) in frames.iter().enumerate() {
            let length = shown_for(image);
            if into < length {
                return Some((index, length - into));
            }
            into -= length;
        }
        None
    }

    pub(crate) fn picture(
        &mut self,
        shape: u32,
        scale: f64,
        fits: (u32, u32),
        frame: usize,
    ) -> Option<Picture> {
        if shape == PEN_SHAPE {
            return dot(self.size, scale, fits);
        }
        let image = self.frames(shape, scale, fits)?.get(frame)?;
        Some(Picture {
            nominal: image.size,
            size: (image.width, image.height),
            hotspot: (image.xhot, image.yhot),
            pixels: image.pixels_rgba.clone(),
        })
    }

    fn frames(&mut self, shape: u32, scale: f64, fits: (u32, u32)) -> Option<&[Image]> {
        if !self.loaded.contains_key(&shape) {
            let images = self
                .read(shape)
                .or_else(|| self.read(1))
                .unwrap_or_default();
            self.loaded.insert(shape, by_size(images));
        }
        let wanted = (f64::from(self.size) * scale).round() as u32;
        self.loaded[&shape]
            .iter()
            .filter(|frames| {
                frames
                    .iter()
                    .all(|image| image.width <= fits.0 && image.height <= fits.1)
            })
            .min_by_key(|frames| frames[0].size.abs_diff(wanted))
            .map(Vec::as_slice)
    }

    fn read(&self, shape: u32) -> Option<Vec<Image>> {
        let name = NAMES.get(shape.checked_sub(1)? as usize)?;
        let path = self.theme.load_icon(name)?;
        parse_xcursor(&std::fs::read(path).ok()?)
    }
}

fn shown_for(image: &Image) -> Duration {
    Duration::from_millis(image.delay.into()).max(SHORTEST_FRAME)
}

fn by_size(images: Vec<Image>) -> Vec<Vec<Image>> {
    let mut sizes: Vec<Vec<Image>> = Vec::new();
    for image in images {
        match sizes.iter_mut().find(|size| size[0].size == image.size) {
            Some(size) => size.push(image),
            None => sizes.push(vec![image]),
        }
    }
    sizes
}

impl Picture {
    pub(crate) fn turned(self, transform: Transform) -> Self {
        if transform == Transform::Normal {
            return self;
        }
        let (width, height) = self.size;
        let size = oriented(transform, self.size);
        let bounds = (f64::from(width), f64::from(height));
        let mut pixels = vec![0; self.pixels.len()];
        for (index, pixel) in self.pixels.as_chunks::<4>().0.iter().enumerate() {
            let source = (index as u32 % width, index as u32 / width);
            let (x, y) = map_point(
                transform,
                (f64::from(source.0) + 0.5, f64::from(source.1) + 0.5),
                bounds,
            );
            let at = (y as usize * size.0 as usize + x as usize) * 4;
            pixels[at..at + 4].copy_from_slice(pixel);
        }
        let hotspot = map_point(
            transform,
            (
                f64::from(self.hotspot.0) + 0.5,
                f64::from(self.hotspot.1) + 0.5,
            ),
            bounds,
        );
        Self {
            nominal: self.nominal,
            size,
            hotspot: (hotspot.0 as u32, hotspot.1 as u32),
            pixels,
        }
    }
}
