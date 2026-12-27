use crate::settings::Animations;
use std::time::Instant;

use wayland_server::backend::ObjectId;

use crate::Error;
use crate::gpu::unless_lost;
use crate::motion::transform::Pose;
use crate::motion::window::{self, Animation};
use crate::rect::{Area, Rect};
use crate::render::{DrawItem, Renderer, TextureId};
use crate::scene::{Element, ElementGlass, Look, Motion};
use crate::state::State;

const LONGEST_SIDE: f32 = 8192.0;
const PIECE: u8 = 11;

struct PendingPiece {
    edge: Option<crate::render::TitlebarEdge>,
    texture: TextureId,
    rect: Rect,
    source: [f32; 4],
}

impl PendingPiece {
    fn textures(&self) -> impl Iterator<Item = TextureId> {
        std::iter::once(self.texture).chain(
            self.edge
                .into_iter()
                .flat_map(crate::render::TitlebarEdge::textures),
        )
    }
}

pub(crate) struct Picture {
    pub(crate) look: Look,
    pub(crate) glass: Option<ElementGlass>,
    pub(crate) texture: Option<TextureId>,
    pending: Vec<PendingPiece>,
}

impl Picture {
    pub(crate) fn frame(&self) -> Rect {
        self.look.frame
    }

    fn unpin(&self, renderer: &mut Renderer) {
        for id in self.pending.iter().flat_map(PendingPiece::textures) {
            renderer.textures.unpin(id);
        }
    }

    pub(crate) fn forget(self, renderer: &mut Renderer) {
        self.unpin(renderer);
        if let Some(texture) = self.texture {
            renderer.textures.remove(texture);
        }
    }

    fn render(&mut self, renderer: &mut Renderer, scale: f32) -> Result<(), Error> {
        if self.pending.is_empty() {
            return Ok(());
        }
        let frame = self.look.frame;
        let scale = scale.min(LONGEST_SIDE / frame.width().max(frame.height()) as f32);
        let items: Vec<DrawItem> = self
            .pending
            .iter()
            .map(|piece| {
                let destination = Area::of(piece.rect.translate(-frame.x0, -frame.y0)).scale(scale);
                DrawItem {
                    edge: piece.edge,
                    ..DrawItem::plain(piece.texture, destination, piece.source)
                }
            })
            .collect();
        let size = (
            (frame.width() as f32 * scale).ceil() as u32,
            (frame.height() as f32 * scale).ceil() as u32,
        );
        let drawn = renderer.snapshot(&items, size);
        self.unpin(renderer);
        self.pending.clear();
        match unless_lost(drawn)? {
            Ok(texture) => self.texture = Some(texture),
            Err(error) => eprintln!("kestrel: a window changes without an animation: {error}"),
        }
        Ok(())
    }
}

pub(crate) struct Ghost {
    pub(crate) root: ObjectId,
    pub(crate) depth: usize,
    pub(crate) animation: Animation,
    pub(crate) transition: Option<crate::visuals::Transition>,
    pub(crate) picture: Picture,
}

impl Ghost {
    pub(crate) fn element(&self, now: Option<Instant>) -> Option<Element> {
        let look = self.picture.look;
        Some(Element {
            surface: self.root.clone(),
            window: None,
            rect: look.frame,
            texture: self.picture.texture?,
            source: [0.0, 0.0, 1.0, 1.0],
            input: false,
            crop_offset: (0, 0),
            glass: None,
            look: Some(look),
            shadow: true,
            motion: now.map_or_else(Motion::default, |now| {
                self.animation.motion(look.frame, now)
            }),
            copy: None,
            lane: None,
            board: false,
            edge: None,
            piece: PIECE,
            shaped: None,
            dim: 0.0,
        })
    }
}

impl State {
    pub(crate) fn picture_of(&mut self, root: &ObjectId) -> Option<Picture> {
        let shown =
            |element: &&Element| element.window.as_ref() == Some(root) && element.copy.is_none();
        let look = self
            .scene
            .elements
            .iter()
            .find(shown)
            .and_then(|element| element.look)?;
        let pending: Vec<PendingPiece> = self
            .scene
            .elements
            .iter()
            .filter(shown)
            .map(|element| PendingPiece {
                texture: self
                    .surfaces
                    .get(&element.surface)
                    .filter(|_| element.live())
                    .and_then(|surface| surface.content)
                    .map_or(element.texture, |content| content.texture),
                edge: element.edge,
                rect: element.rect,
                source: element.source,
            })
            .collect();
        for id in pending.iter().flat_map(PendingPiece::textures) {
            self.renderer.textures.pin(id);
        }
        let glass = self
            .scene
            .elements
            .iter()
            .filter(shown)
            .find_map(|element| element.glass.clone());
        Some(Picture {
            look,
            glass,
            texture: None,
            pending,
        })
    }

    pub(crate) fn leave_ghost(
        &mut self,
        root: &ObjectId,
        depth: usize,
        running: Option<Animation>,
    ) {
        if self.animations == Animations::Off {
            return;
        }
        let Some(picture) = self.picture_of(root) else {
            return;
        };
        let transition = self
            .windows
            .window(root)
            .filter(|_| self.animations == Animations::Full)
            .and_then(|w| self.visuals.transition(&w.listing.identifier, false));
        let now = Instant::now();
        let animation = match &transition {
            Some(effect) => Animation::shader(now, effect.duration),
            None => {
                let frame = picture.frame();
                let from = running.map_or_else(Pose::identity, |running| running.pose(frame, now));
                window::close(frame, from, self.animations == Animations::Full, now)
            }
        };
        let ghosts = &mut self.motions.ghosts;
        ghosts.insert(
            ghosts.partition_point(|ghost| ghost.depth <= depth),
            Ghost {
                root: root.clone(),
                depth,
                animation,
                transition,
                picture,
            },
        );
        self.damaged = true;
    }

    pub(crate) fn snapshots_pending(&self) -> bool {
        self.motions
            .ghosts
            .iter()
            .map(|ghost| &ghost.picture)
            .chain(self.motions.morphs.values().map(|morph| &morph.picture))
            .any(|picture| !picture.pending.is_empty())
    }

    pub(crate) fn take_snapshots(&mut self) -> Result<(), Error> {
        let scale = self.largest_scale() as f32;
        let renderer = &mut self.renderer;
        for picture in self
            .motions
            .ghosts
            .iter_mut()
            .map(|ghost| &mut ghost.picture)
            .chain(
                self.motions
                    .morphs
                    .values_mut()
                    .map(|morph| &mut morph.picture),
            )
        {
            picture.render(renderer, scale)?;
        }
        self.motions
            .ghosts
            .retain(|ghost| ghost.picture.texture.is_some());
        self.motions
            .morphs
            .retain(|_, morph| morph.picture.texture.is_some());
        Ok(())
    }
}
