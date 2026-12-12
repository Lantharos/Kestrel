use wayland_server::backend::ObjectId;

use crate::Error;
use crate::motion::{Animation, Kind};
use crate::rect::{Area, Rect};
use crate::render::{DrawItem, Renderer, TextureId};
use crate::scene::{Element, Look};
use crate::state::State;

pub(crate) struct PendingSnapshot {
    texture: TextureId,
    rect: Rect,
    source: [f32; 4],
}

pub(crate) struct Ghost {
    pub(crate) root: ObjectId,
    pub(crate) look: Look,
    pub(crate) depth: usize,
    pub(crate) animation: Animation,
    pub(crate) texture: Option<TextureId>,
    pending: Vec<PendingSnapshot>,
}

impl Ghost {
    pub(crate) fn forget(self, renderer: &mut Renderer) {
        for piece in &self.pending {
            renderer.textures.unpin(piece.texture);
        }
        if let Some(texture) = self.texture {
            renderer.textures.remove(texture);
        }
    }

    pub(crate) fn element(&self) -> Option<Element> {
        Some(Element {
            surface: self.root.clone(),
            window: None,
            rect: self.look.frame,
            texture: self.texture?,
            source: [0.0, 0.0, 1.0, 1.0],
            input: false,
            background: false,
            glass: None,
            look: Some(self.look),
            shadow: true,
            motion: Default::default(),
        })
    }
}

impl State {
    pub(crate) fn leave_ghost(&mut self, root: &ObjectId, depth: usize) {
        let Some(look) = self
            .scene
            .elements
            .iter()
            .find(|element| element.window.as_ref() == Some(root))
            .and_then(|element| element.look)
        else {
            return;
        };
        let pending: Vec<PendingSnapshot> = self
            .scene
            .elements
            .iter()
            .filter(|element| element.window.as_ref() == Some(root))
            .map(|element| PendingSnapshot {
                texture: element.texture,
                rect: element.rect,
                source: element.source,
            })
            .collect();
        for piece in &pending {
            self.renderer.textures.pin(piece.texture);
        }
        self.motions.ghosts.push(Ghost {
            root: root.clone(),
            look,
            depth,
            animation: Animation {
                kind: Kind::Close,
                started: std::time::Instant::now(),
            },
            texture: None,
            pending,
        });
        self.damaged = true;
    }

    pub(crate) fn snapshots_pending(&self) -> bool {
        self.motions
            .ghosts
            .iter()
            .any(|ghost| !ghost.pending.is_empty())
    }

    pub(crate) fn take_snapshots(&mut self) -> Result<(), Error> {
        let scale = self.largest_scale() as f32;
        for ghost in &mut self.motions.ghosts {
            if ghost.pending.is_empty() {
                continue;
            }
            let frame = ghost.look.frame;
            let items: Vec<DrawItem> = ghost
                .pending
                .iter()
                .map(|piece| DrawItem {
                    texture: piece.texture,
                    destination: Area::of(piece.rect.translate(-frame.x0, -frame.y0)).scale(scale),
                    source: piece.source,
                    opacity: 1.0,
                    background: false,
                    glass: None,
                    shape: None,
                    shadow: None,
                })
                .collect();
            let size = (
                (frame.width() as f32 * scale).ceil() as u32,
                (frame.height() as f32 * scale).ceil() as u32,
            );
            ghost.texture = Some(self.renderer.snapshot(&items, size)?);
            for piece in ghost.pending.drain(..) {
                self.renderer.textures.unpin(piece.texture);
            }
        }
        Ok(())
    }
}
