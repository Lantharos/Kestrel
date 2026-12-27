mod build;
mod damage;
mod direct;
mod element;
mod frame;
mod look;
mod outputs;
mod pictures;
mod seen;

use std::collections::{HashMap, HashSet};

use wayland_server::backend::ObjectId;

pub(crate) use direct::Lifted;
pub(crate) use element::{Element, ElementGlass};
pub(crate) use frame::CLEAR;
pub(crate) use look::{Look, Motion, SeeThroughLook};
pub(crate) use pictures::{Annotation, CursorImage, Flash, SoftwareCursor, TilePreview};

use crate::render::{Frosting, TextureId};
use crate::settings::Scheme;
use crate::state::State;
use crate::surface::Surface;

#[derive(Default)]
pub(crate) struct Scene {
    pub(crate) elements: Vec<Element>,
    pub(crate) wallpaper: usize,
    pub(crate) frosting: Frosting,
    pub(crate) scheme: Scheme,
}

impl Scene {
    pub(crate) fn forget(&mut self, gone: &HashSet<TextureId>) {
        let kept = |element: &Element| {
            !gone.contains(&element.texture)
                && element
                    .edge
                    .is_none_or(|edge| edge.textures().iter().all(|id| !gone.contains(id)))
        };
        let wallpaper = &self.elements[..self.wallpaper];
        self.wallpaper = wallpaper.iter().filter(|element| kept(element)).count();
        self.elements.retain(kept);
    }

    pub(crate) fn shows(&self, texture: TextureId) -> bool {
        self.elements.iter().any(|element| {
            element.texture == texture
                || element
                    .edge
                    .is_some_and(|edge| edge.textures().contains(&texture))
        })
    }

    pub(crate) fn hit(
        &self,
        surfaces: &HashMap<ObjectId, Surface>,
        (x, y): (f64, f64),
    ) -> Option<ObjectId> {
        self.elements
            .iter()
            .rev()
            .find(|element| element.accepts_input(surfaces, (x, y)))
            .map(|element| element.surface.clone())
    }
}

impl State {
    pub(crate) fn global_origin(&self, surface: &ObjectId) -> Option<(i32, i32)> {
        self.scene
            .elements
            .iter()
            .find(|element| element.surface == *surface && element.copy.is_none())
            .map(Element::origin)
    }
}
