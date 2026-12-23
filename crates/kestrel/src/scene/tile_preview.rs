use std::time::Instant;

use wayland_server::backend::ObjectId;

use crate::Error;
use crate::motion::curve;
use crate::rect::{Area, Rect};
use crate::render::texture::{ClientFormat, ShmUpload};
use crate::render::{GlassPiece, TextureId};
use crate::scene::{Element, ElementGlass, Look, Motion};
use crate::settings::Scheme;
use crate::state::State;

const GAP: i32 = 8;
const RADIUS: f32 = 16.0;
const FADE_SECONDS: f32 = 0.25;

#[derive(Default)]
pub(crate) struct TilePreview {
    texture: Option<(TextureId, Scheme)>,
    shown: Option<Shown>,
}

struct Shown {
    window: ObjectId,
    from: Area,
    to: Area,
    moved: Instant,
    opacity_from: f32,
    opacity_to: f32,
    faded: Instant,
}

impl Shown {
    fn area(&self, now: Instant) -> Area {
        let spring = curve::smooth(seconds_since(self.moved, now));
        let mix = |from: f32, to: f32| from + (to - from) * spring;
        Area {
            x: mix(self.from.x, self.to.x),
            y: mix(self.from.y, self.to.y),
            width: mix(self.from.width, self.to.width),
            height: mix(self.from.height, self.to.height),
        }
    }

    fn opacity(&self, now: Instant) -> f32 {
        let fade = curve::fade(seconds_since(self.faded, now), FADE_SECONDS);
        self.opacity_from + (self.opacity_to - self.opacity_from) * fade
    }

    fn settled(&self, now: Instant) -> bool {
        curve::settled(curve::smooth(seconds_since(self.moved, now)))
            && seconds_since(self.faded, now) >= FADE_SECONDS
    }

    fn closed(&self, now: Instant) -> bool {
        self.opacity_to == 0.0 && seconds_since(self.faded, now) >= FADE_SECONDS
    }
}

fn seconds_since(start: Instant, now: Instant) -> f32 {
    now.saturating_duration_since(start).as_secs_f32()
}

fn tint(scheme: Scheme) -> u8 {
    match scheme {
        Scheme::Light => 89,
        Scheme::Dark => 20,
    }
}

impl TilePreview {
    pub(crate) fn moving(&self, now: Instant) -> bool {
        self.shown.as_ref().is_some_and(|shown| !shown.settled(now))
    }

    pub(crate) fn advance(&mut self, now: Instant) {
        if self.shown.as_ref().is_some_and(|shown| shown.closed(now)) {
            self.shown = None;
        }
    }

    fn open(&mut self, window: &ObjectId, frame: Area, tile: Rect, now: Instant) {
        let to = Area::of(tile.inset(GAP));
        let visible = self
            .shown
            .as_ref()
            .filter(|shown| shown.window == *window && shown.opacity_to > 0.0);
        let (from, opacity_from) = match visible {
            Some(shown) => (shown.area(now), shown.opacity(now)),
            None => (frame, 0.0),
        };
        self.shown = Some(Shown {
            window: window.clone(),
            from,
            to,
            moved: now,
            opacity_from,
            opacity_to: 1.0,
            faded: visible.map_or(now, |shown| shown.faded),
        });
    }

    fn close(&mut self, now: Instant) {
        let Some(shown) = self.shown.as_mut().filter(|shown| shown.opacity_to > 0.0) else {
            return;
        };
        shown.opacity_from = shown.opacity(now);
        shown.opacity_to = 0.0;
        shown.faded = now;
    }
}

impl State {
    pub(crate) fn preview_tile(&mut self, window: &ObjectId, tile: Option<Rect>) {
        let now = Instant::now();
        match tile {
            Some(tile) => {
                let Some(frame) = self
                    .windows
                    .window(window)
                    .and_then(|state| {
                        self.windows
                            .frame(state, &self.surfaces)
                            .map(|frame| state.outer(frame))
                    })
                    .map(|frame| frame.intersect(self.output_rects_for(tile).0))
                else {
                    return;
                };
                self.tile_preview.open(window, Area::of(frame), tile, now);
            }
            None => self.tile_preview.close(now),
        }
        self.damaged = true;
    }

    pub(super) fn prepare_tile_preview(&mut self) -> Result<(), Error> {
        if self.tile_preview.shown.is_none()
            || self
                .tile_preview
                .texture
                .is_some_and(|(_, scheme)| scheme == self.scheme)
        {
            return Ok(());
        }
        if let Some((old, _)) = self.tile_preview.texture.take() {
            self.renderer.textures.remove(old);
        }
        let format = ClientFormat::from_fourcc(u32::from_le_bytes(*b"AR24"))
            .expect("ARGB8888 is a client format");
        let texture = self.renderer.create_shm_texture((1, 1), format)?;
        self.renderer.begin()?;
        self.renderer.upload(
            texture,
            &ShmUpload {
                pixels: &[tint(self.scheme); 4],
                stride: 4,
                damage: &[Rect::new(0, 0, 1, 1)],
            },
        )?;
        self.tile_preview.texture = Some((texture, self.scheme));
        Ok(())
    }

    pub(super) fn tile_preview_below(&self, window: &ObjectId) -> Option<Element> {
        let shown = self
            .tile_preview
            .shown
            .as_ref()
            .filter(|shown| shown.window == *window)?;
        let (texture, _) = self.tile_preview.texture?;
        let now = self.motions.now?;
        let rect = shown.area(now).bounds();
        Some(Element {
            surface: ObjectId::null(),
            window: None,
            rect,
            texture,
            source: [0.0, 0.0, 1.0, 1.0],
            input: false,
            crop_offset: (0, 0),
            glass: Some(ElementGlass {
                fade: None,
                material: self.glass_choice.material,
                wallpaper: self.wallpaper_glass(),
                scheme: None,
                pieces: vec![GlassPiece {
                    rect,
                    radius: RADIUS,
                    round: false,
                    shade: None,
                }],
                lenses: Vec::new(),
                drop: None,
            }),
            look: Some(Look {
                frame: rect,
                corners: 0b1111,
                radius: RADIUS,
                outline: false,
                shadow: false,
                focused: false,
                lift: 0.0,
                see_through: None,
            }),
            shadow: false,
            motion: Motion {
                opacity: shown.opacity(now),
                ..Motion::default()
            },
            copy: None,
            lane: None,
            board: false,
            edge: None,
            piece: 0,
            shaped: None,
            dim: 0.0,
        })
    }
}
