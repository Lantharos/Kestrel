mod damage;
mod frame;

use std::collections::HashMap;

use wayland_server::backend::ObjectId;

use crate::rect::Rect;
use crate::render::TextureId;
use crate::seat::Cursor;
use crate::state::State;
use crate::surface::Surface;
use crate::windows::{LAYER_BACKGROUND, LAYER_BOTTOM, LAYER_OVERLAY, LAYER_TOP};

#[derive(Clone)]
pub(crate) struct Element {
    pub(crate) surface: ObjectId,
    pub(crate) rect: Rect,
    pub(crate) texture: TextureId,
    pub(crate) source: [f32; 4],
    pub(crate) input: bool,
}

#[derive(Default)]
pub(crate) struct Scene {
    pub(crate) elements: Vec<Element>,
}

impl Scene {
    pub(crate) fn hit(
        &self,
        surfaces: &HashMap<ObjectId, Surface>,
        (x, y): (f64, f64),
    ) -> Option<ObjectId> {
        self.elements
            .iter()
            .rev()
            .filter(|element| element.input)
            .find(|element| {
                surfaces.get(&element.surface).is_some_and(|surface| {
                    surface.accepts_input(
                        x - f64::from(element.rect.x0),
                        y - f64::from(element.rect.y0),
                    )
                })
            })
            .map(|element| element.surface.clone())
    }
}

impl State {
    pub(crate) fn global_origin(&self, surface: &ObjectId) -> Option<(i32, i32)> {
        self.scene
            .elements
            .iter()
            .find(|element| element.surface == *surface)
            .map(|element| (element.rect.x0, element.rect.y0))
    }

    fn build_scene(&self) -> Vec<Element> {
        let mut elements = Vec::with_capacity(self.scene.elements.len());
        let layers = |level: u32| {
            self.windows
                .layers
                .iter()
                .filter(move |layer| layer.mapped && layer.current.layer == level)
                .map(|layer| layer.surface.clone())
        };
        let roots: Vec<ObjectId> = layers(LAYER_BACKGROUND)
            .chain(layers(LAYER_BOTTOM))
            .chain(
                self.windows
                    .stack
                    .iter()
                    .filter(|window| window.mapped)
                    .map(|window| window.surface.clone()),
            )
            .chain(layers(LAYER_TOP))
            .chain(layers(LAYER_OVERLAY))
            .collect();
        for root in roots {
            if let Some(origin) = self.windows.surface_origin(&root) {
                self.push_tree(&root, origin, &mut elements, true);
            }
            for popup in self.windows.popups_of(&root) {
                if let Some(origin) = self.windows.surface_origin(&popup) {
                    self.push_tree(&popup, origin, &mut elements, true);
                }
            }
        }
        if let Cursor::Surface {
            surface,
            hotspot,
            base_offset,
        } = &self.seat.cursor
            && let Some(cursor) = self.surfaces.get(surface)
        {
            let origin = (
                self.seat.position.0.floor() as i32 - hotspot.0 + cursor.offset.0 - base_offset.0,
                self.seat.position.1.floor() as i32 - hotspot.1 + cursor.offset.1 - base_offset.1,
            );
            self.push_tree(surface, origin, &mut elements, false);
        }
        elements
    }

    fn push_tree(
        &self,
        id: &ObjectId,
        origin: (i32, i32),
        elements: &mut Vec<Element>,
        input: bool,
    ) {
        let Some(surface) = self.surfaces.get(id) else {
            return;
        };
        for child in &surface.stack {
            if child == id {
                if let (Some(content), Some((width, height))) = (surface.content, surface.size()) {
                    elements.push(Element {
                        surface: id.clone(),
                        rect: Rect::new(origin.0, origin.1, width, height),
                        texture: content.texture,
                        source: surface.source(),
                        input,
                    });
                }
                continue;
            }
            let Some(position) = self
                .surfaces
                .get(child)
                .and_then(|child| child.subsurface.as_ref())
                .map(|subsurface| subsurface.position)
            else {
                continue;
            };
            if surface.content.is_some() {
                self.push_tree(
                    child,
                    (origin.0 + position.0, origin.1 + position.1),
                    elements,
                    input,
                );
            }
        }
    }
}
