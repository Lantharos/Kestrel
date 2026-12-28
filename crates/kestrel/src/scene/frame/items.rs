use crate::output::Output;
use crate::rect::{Area, Rect};
use crate::render::{DrawItem, GlassDraw, GlassDrop, GlassLens, GlassPiece};
use crate::scene::Element;
use crate::scene::build::wallpaper_layers;
use crate::scene::look::{placed_shadow, placed_shape};
use crate::state::State;

impl State {
    pub(in crate::scene) fn on_pixels(&self, output: &Output, element: &Element) -> Rect {
        let texture = self.renderer.textures.get(element.texture).upright_size();
        let rect = element.rect.translate(-output.origin.0, -output.origin.1);
        let nearest = |length: i32| (f64::from(length) * output.scale).round() as i32;
        let length = |start: i32, end: i32, share: f32, pixels: u32| {
            let drawn = f64::from(share) * f64::from(pixels);
            if (drawn - f64::from(end - start) * output.scale).abs() < 1.0 {
                drawn.round() as i32
            } else {
                nearest(end) - nearest(start)
            }
        };
        let [_, _, across, down] = element.source;
        Rect::new(
            nearest(rect.x0),
            nearest(rect.y0),
            length(rect.x0, rect.x1, across, texture.0),
            length(rect.y0, rect.y1, down, texture.1),
        )
    }

    pub(crate) fn items_for(&self, output: &Output, lifted_too: bool) -> Vec<DrawItem> {
        let zoom = self.zoom();
        let zoomed = zoom.is_some();
        let (origin, scale, bounds) = match zoom {
            Some(view) => {
                let origin = view.origin_for(output.rect());
                (
                    (origin.0 as f32, origin.1 as f32),
                    (output.scale * view.factor) as f32,
                    view.shows(output.rect()),
                )
            }
            None => (
                (output.origin.0 as f32, output.origin.1 as f32),
                output.scale as f32,
                output.rect(),
            ),
        };
        let main = self.main_output().map(Output::key);
        let place = |area: Area| area.translate(-origin.0, -origin.1).scale(scale);
        let (wallpaper_shift, wallpaper_stretch) = if main == Some(output.key()) {
            let shift = self.scene.elements[..self.scene.wallpaper]
                .iter()
                .find(|e| e.lane.is_some())
                .map_or(0., |e| e.motion.offset.0 / output.rect().width() as f32);
            (shift, self.workspaces.pulled_past())
        } else {
            (0., 0.)
        };
        let target_windows = self.visuals.has_targets();
        let mut below = 0;
        let mut items: Vec<_> = self
            .scene
            .elements
            .iter()
            .enumerate()
            .filter(|(_, element)| {
                element.motion.opacity > 0.0
                    && !element.bounds().intersect(bounds).is_empty()
                    && (element.lane.is_none() || main == Some(output.key()))
                    && (lifted_too
                        || element.copy.is_some()
                        || !self.lifted_on(output, &element.surface))
            })
            .map(|(index, element)| {
                if index < self.scene.wallpaper {
                    below += 1;
                }
                let still = !zoomed && element.resting();
                let destination = if still {
                    Area::of(self.on_pixels(output, element))
                } else {
                    place(element.shown())
                };
                let exact = place(element.shown());
                let (dx, dy) = (destination.x - exact.x, destination.y - exact.y);
                let place = |area: Area| place(area).translate(dx, dy);
                let edges = if still { Area::nearest } else { Area::bounds };
                let shape = element.shape().map(|shape| {
                    let mut shape = placed_shape(shape, origin, scale);
                    if still {
                        shape.area = Area::of(shape.area.translate(dx, dy).nearest());
                    }
                    shape
                });
                let effect = if target_windows || !self.motions.ghosts.is_empty() {
                    self.transition_effect(element)
                } else {
                    None
                };
                DrawItem {
                    solid: if effect.is_some() {
                        Vec::new()
                    } else {
                        self.solid(element, shape, place)
                    },
                    texture: element.texture,
                    spin: [1., 0.],
                    pixelated: false,
                    bar: element.window.is_none()
                        && !self.visuals.layers_empty()
                        && self.visuals.on_bar(
                            output.key(),
                            f64::from(element.rect.x0 - output.origin.0)
                                + f64::from(element.rect.width()) * 0.5,
                            f64::from(element.rect.y0 - output.origin.1)
                                + f64::from(element.rect.height()) * 0.5,
                        )
                        && self
                            .windows
                            .layers
                            .iter()
                            .any(|layer| layer.surface == element.surface),
                    effect,
                    window: if target_windows {
                        element
                            .window
                            .as_ref()
                            .and_then(|id| self.windows.window(id))
                            .map(|w| w.listing.identifier.clone())
                    } else {
                        None
                    },
                    destination,
                    source: element.source,
                    edge: element.edge,
                    opacity: element.motion.opacity,
                    dim: element.dim,
                    glass: element.glass.as_ref().map(|glass| {
                        let scheme = glass.scheme.unwrap_or(self.scheme);
                        let (tint, blend) = self.palette.maris(scheme);
                        let shown = |rect: Rect| place(element.motion.apply(Area::of(rect)));
                        let mut pieces = Vec::with_capacity(
                            glass.pieces.len() + usize::from(glass.drop.is_some()),
                        );
                        pieces.extend(glass.pieces.iter().map(|piece| GlassPiece {
                            rect: edges(shown(piece.rect)),
                            radius: piece.radius * scale,
                            round: piece.round,
                            shade: piece.shade,
                        }));
                        let drop = glass.drop.and_then(|drop| {
                            let (rect, foot) =
                                drop.placed(element, glass.pieces.first()?.rect, glass.foot)?;
                            GlassDrop {
                                rect: edges(shown(rect)),
                                side: drop.side,
                                foot: foot.scaled(scale),
                                tip: drop.tip,
                                progress: drop.progress,
                            }
                            .join(&mut pieces)
                        });
                        GlassDraw {
                            material: glass.material,
                            wallpaper: glass.wallpaper,
                            wallpaper_shift: if glass.wallpaper { wallpaper_shift } else { 0. },
                            wallpaper_stretch: if glass.wallpaper {
                                wallpaper_stretch
                            } else {
                                0.
                            },
                            lenses: glass
                                .lenses
                                .iter()
                                .map(|lens| GlassLens {
                                    area: shown(lens.rect),
                                    radius: lens.radius * scale,
                                    round: lens.round,
                                    clip: edges(shown(lens.clip)),
                                    strength: lens.strength,
                                })
                                .collect(),
                            staged: None,
                            pieces,
                            drop,
                            shade: scheme.glass_shade(),
                            tint,
                            blend,
                            opacity: element.motion.opacity * glass.opacity,
                            scale,
                            frost: glass.frost,
                        }
                    }),
                    shape,
                    shadow: element
                        .look
                        .filter(|_| element.shadow)
                        .and_then(|look| look.shadow(element.motion))
                        .map(|shadow| placed_shadow(shadow, origin, scale)),
                    see_through: element.look.and_then(|look| look.see_through_draw(element)),
                }
            })
            .collect();
        if !self.lock.locked {
            self.visuals.draw(output, place, &mut items, below);
            self.draw_layers(output, place, &mut items, below);
        }
        items
    }

    pub(crate) fn wallpaper_for(&self, output: &Output) -> Vec<DrawItem> {
        let scale = output.scale as f32;
        let origin = (output.origin.0 as f32, output.origin.1 as f32);
        let bounds = output.rect();
        wallpaper_layers(&self.scene.elements[..self.scene.wallpaper])
            .filter(|element| !element.rect.intersect(bounds).is_empty())
            .map(|element| DrawItem {
                opacity: element.motion.opacity,
                ..DrawItem::plain(
                    element.texture,
                    Area::of(element.rect)
                        .translate(-origin.0, -origin.1)
                        .scale(scale),
                    element.source,
                )
            })
            .collect()
    }
}
