mod slide;
mod window_preview;
mod windows;

use wayland_server::backend::ObjectId;

pub(super) use slide::wallpaper_layers;

use crate::rect::Rect;
use crate::render::{GlassPiece, Material};
use crate::scene::{Element, ElementGlass, Motion};
use crate::seat::Cursor;
use crate::state::State;
use crate::surface::{Lens, Surface};
use crate::windows::{LAYER_BACKGROUND, LAYER_BOTTOM, LAYER_OVERLAY, LAYER_TOP};

impl State {
    pub(super) fn build_scene(&self) -> (Vec<Element>, usize) {
        let mut elements = Vec::with_capacity(self.scene.elements.len());
        let mut wallpaper = 0;
        if !self.lock.locked || self.lock.revealed {
            wallpaper = self.push_session(&mut elements);
        }
        if self.lock.locked {
            for element in &mut elements {
                element.input = false;
            }
            for surface in self.lock.shown() {
                if let Some(origin) = self.lock_surface_origin(surface) {
                    self.push_tree(&surface.surface, origin, &mut elements, true);
                }
            }
            for layer in self.over_lock() {
                self.push_root(&layer.surface, &mut elements);
            }
        }
        elements.extend(self.click_countdown());
        let cursor = elements.len();
        self.push_cursor(&mut elements);
        self.warp_cursor(&mut elements, wallpaper, cursor);
        (elements, wallpaper)
    }

    fn push_session(&self, elements: &mut Vec<Element>) -> usize {
        let lanes = self.slide_lanes();
        for layer in &self.windows.layers {
            if layer.mapped && layer.current.layer == LAYER_BACKGROUND {
                self.push_wallpaper(&layer.surface, &lanes, elements);
            }
        }
        let wallpaper = elements.len();
        for layer in &self.windows.layers {
            if !layer.mapped
                || layer.current.layer != LAYER_BOTTOM
                || self.boards.notes.contains(&layer.surface)
            {
                continue;
            }
            if layer.current.exclusive_edge().is_some() {
                self.push_root(&layer.surface, elements);
            } else {
                self.push_sliding_root(&layer.surface, &lanes, elements);
            }
        }
        let shifts = lanes.as_ref().map(|l| l.shifts.as_slice());
        self.push_board_grid(elements, shifts);
        self.push_board_notes(elements, shifts);
        let covered = self.fullscreen_outputs();
        let first = self.outputs.first().map(|output| output.key());
        let top = |beneath: bool| {
            let covered = &covered;
            self.windows.layers.iter().filter(move |layer| {
                let output = layer.output.or(first);
                layer.mapped
                    && layer.current.layer == LAYER_TOP
                    && output.is_some_and(|key| covered.contains(&key)) == beneath
            })
        };
        for layer in top(true) {
            self.push_root(&layer.surface, elements);
        }
        self.push_windows(elements);
        for layer in top(false) {
            self.push_root(&layer.surface, elements);
        }
        for unmanaged in &self.windows.unmanaged {
            let start = elements.len();
            self.push_tree(
                &unmanaged.surface,
                unmanaged.position,
                elements,
                !unmanaged.drag_icon,
            );
            if self.boards.active
                && let Some(motion) = self.board_popup(&unmanaged.surface, unmanaged.position)
            {
                for element in &mut elements[start..] {
                    element.board = true;
                    element.moved(motion)
                }
            }
        }
        for layer in self
            .windows
            .layers
            .iter()
            .filter(|layer| layer.mapped && layer.current.layer == LAYER_OVERLAY)
        {
            let start = elements.len();
            self.push_root(&layer.surface, elements);
            if layer.passive {
                for element in &mut elements[start..] {
                    element.input = false;
                }
            }
        }
        elements.extend(self.screen_flash());
        self.observation_outline(elements);
        for popup in &self.text.popups {
            if let Some(origin) = self.input_popup_origin(popup, elements) {
                self.push_tree(&popup.surface, origin, elements, false);
            }
        }
        if let Some(drag) = &self.seat.drag
            && let Some(icon) = &drag.icon
            && let Some(surface) = self.surfaces.get(icon)
        {
            let origin = (
                drag.position.0.floor() as i32 + surface.offset.0,
                drag.position.1.floor() as i32 + surface.offset.1,
            );
            self.push_tree(icon, origin, elements, false);
        }
        wallpaper
    }

    pub(crate) fn push_cursor(&self, elements: &mut Vec<Element>) {
        if let Cursor::Surface {
            surface,
            hotspot,
            base_offset,
        } = &self.seat.cursor
            && !self.cursor_on_plane
            && let Some(cursor) = self.surfaces.get(surface)
        {
            let origin = (
                self.seat.position.0.floor() as i32 - hotspot.0 + cursor.offset.0 - base_offset.0,
                self.seat.position.1.floor() as i32 - hotspot.1 + cursor.offset.1 - base_offset.1,
            );
            let start = elements.len();
            self.push_tree(surface, origin, elements, false);
            self.grow_with_pointer(&mut elements[start..]);
        }
        elements.extend(self.software_cursor_element());
    }

    fn push_root(&self, root: &ObjectId, elements: &mut Vec<Element>) {
        if let Some(origin) = self.windows.surface_origin(root) {
            self.push_tree(root, origin, elements, true);
            self.push_window_previews(root, origin, elements);
        }
        for popup in self.windows.popups_of(root) {
            if let Some(origin) = self.windows.surface_origin(&popup.surface) {
                self.push_tree(&popup.surface, origin, elements, !popup.dismissed);
                self.push_window_previews(&popup.surface, origin, elements);
            }
        }
    }

    fn glass_of(&self, surface: &Surface, rect: Rect) -> Option<ElementGlass> {
        let region = surface.blur.as_ref().filter(|region| !region.is_empty())?;
        let bounds = Rect::new(0, 0, rect.width(), rect.height());
        let rects: Vec<GlassPiece> = region
            .rects()
            .iter()
            .map(|&piece| {
                let corner = surface
                    .corners
                    .iter()
                    .find(|corner| corner.rect.intersect(piece) == piece);
                GlassPiece {
                    rect: piece.intersect(bounds).translate(rect.x0, rect.y0),
                    radius: corner.map_or(0.0, |corner| corner.radius),
                    round: corner.is_some_and(|corner| corner.round),
                    shade: None,
                }
            })
            .chain(surface.outlines.iter().map(|outline| GlassPiece {
                rect: outline.rect.intersect(bounds).translate(rect.x0, rect.y0),
                radius: 0.0,
                round: false,
                shade: Some(outline.shade),
            }))
            .filter(|piece| !piece.rect.is_empty())
            .collect();
        let material = self.glass_material(surface.glass.as_ref());
        let lenses = match material {
            Material::Rina => surface
                .lenses
                .iter()
                .map(|lens| Lens {
                    rect: lens.rect.translate(rect.x0, rect.y0),
                    clip: lens.clip.intersect(bounds).translate(rect.x0, rect.y0),
                    ..*lens
                })
                .collect(),
            Material::Luca | Material::Maris => Vec::new(),
        };
        (!rects.is_empty() && surface.glass_opacity > 0.0).then(|| ElementGlass {
            material,
            frost: self.glass_choice.rina_frost,
            opacity: surface.glass_opacity,
            wallpaper: self.wallpaper_glass(),
            scheme: surface.glass.as_ref().and_then(|glass| glass.scheme),
            foot: None,
            drop: surface.drop.filter(|_| rects.len() == 1),
            pieces: rects,
            lenses,
        })
    }

    pub(crate) fn push_tree(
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
                    let rect = Rect::new(origin.0, origin.1, width, height);
                    let mut glass = self.glass_of(surface, rect);
                    if let Some(glass) = &mut glass {
                        glass.foot = glass
                            .drop
                            .and_then(|drop| drop.foot(origin, glass.pieces[0].rect, elements));
                    }
                    elements.push(Element {
                        surface: id.clone(),
                        window: None,
                        rect,
                        texture: content.texture,
                        source: surface.source(),
                        input,
                        crop_offset: (0, 0),
                        glass,
                        look: None,
                        shadow: false,
                        motion: Motion {
                            opacity: surface.alpha,
                            ..Motion::default()
                        },
                        copy: None,
                        lane: None,
                        board: false,
                        edge: None,
                        piece: 0,
                        shaped: None,
                        dim: 0.0,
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
