use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hasher};

use xcursor::CursorTheme;
use xcursor::parser::parse_xcursor;

use super::names::named_shapes;
use super::surface::{ARGB8888, cursor_buffer};
use crate::surface::Surface;

#[derive(Default)]
pub(crate) struct KnownPictures(HashMap<u64, u32>);

impl KnownPictures {
    pub(crate) fn of_theme(name: &str) -> Self {
        let theme = CursorTheme::load(name);
        let mut files = HashSet::new();
        let mut shapes = HashMap::new();
        for (shape, name) in named_shapes() {
            let Some(path) = theme
                .load_icon(name)
                .and_then(|path| path.canonicalize().ok())
                .filter(|path| files.insert(path.clone()))
            else {
                continue;
            };
            let images = std::fs::read(path)
                .ok()
                .and_then(|file| parse_xcursor(&file));
            for image in images.unwrap_or_default() {
                let size = (image.width, image.height);
                let picture = digest(size, &image.pixels_rgba, size.0 as usize * 4);
                shapes.entry(picture).or_insert(shape);
            }
        }
        Self(shapes)
    }

    pub(crate) fn learn(&mut self, newer: Self) {
        self.0.extend(newer.0);
    }

    pub(crate) fn shape_on(&self, surface: &Surface) -> Option<u32> {
        let shm = cursor_buffer(surface).filter(|shm| shm.format.fourcc == ARGB8888)?;
        let length = (shm.size.1 as usize).checked_mul(shm.stride as usize)?;
        let picture = shm.pool.read_range(shm.offset, length, |bytes| {
            digest(shm.size, bytes, shm.stride as usize)
        })?;
        self.0.get(&picture).copied()
    }
}

fn digest((width, height): (u32, u32), pixels: &[u8], stride: usize) -> u64 {
    let mut hasher = DefaultHasher::new();
    hasher.write_u32(width);
    hasher.write_u32(height);
    for row in pixels.chunks(stride) {
        hasher.write(&row[..width as usize * 4]);
    }
    hasher.finish()
}
