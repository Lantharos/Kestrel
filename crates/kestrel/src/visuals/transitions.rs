use crate::{
    motion::Animation, render::Effect, scene::Element, settings::Animations, state::State,
};
use serde::Deserialize;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

#[derive(Deserialize)]
pub(super) struct Timing {
    pub(super) open: bool,
    pub(super) close: bool,
    pub(super) duration: u64,
    pub(super) progress: usize,
}

#[derive(Clone)]
pub(crate) struct Transition {
    pub(crate) program: u64,
    pub(crate) frame: usize,
    pub(crate) data: Arc<[f32]>,
    pub(crate) progress: usize,
    pub(crate) duration: Duration,
}

impl State {
    pub(crate) fn transition_effect(&self, element: &Element) -> Option<Effect> {
        if self.animations != Animations::Full || self.lock.locked {
            return None;
        }
        let now = self.motions.now?;
        let (transition, progress) = if let Some(root) = &element.window {
            let progress = self.motions.windows.get(root)?.shader_progress(now)?;
            let id = &self.windows.window(root)?.listing.identifier;
            (self.visuals.transition(id, true)?, progress)
        } else {
            let ghost = self
                .motions
                .ghosts
                .iter()
                .find(|g| g.root == element.surface)?;
            (
                ghost.transition.as_ref()?.clone(),
                ghost.animation.shader_progress(now)?,
            )
        };
        let mut effect = self.renderer.effect(transition.program, &transition.data)?;
        effect.frame = Some((transition.frame, [0.; 4]));
        effect.progress = Some((transition.progress, progress));
        Some(effect)
    }

    pub(super) fn start_transitions(&mut self) {
        if self.animations != Animations::Full {
            return;
        }
        for (root, animation) in &mut self.motions.windows {
            if !animation.opening() {
                continue;
            }
            let Some(window) = self.windows.window(root) else {
                continue;
            };
            if let Some(effect) = self.visuals.transition(&window.listing.identifier, true) {
                *animation = Animation::shader(Instant::now(), effect.duration);
                self.damaged = true;
            }
        }
    }

    pub(crate) fn damage_transitions(&mut self) {
        let Some(now) = self.motions.now else { return };
        for (root, animation) in &self.motions.windows {
            if animation.shader_progress(now).is_none() {
                continue;
            }
            let frame = self
                .scene
                .elements
                .iter()
                .filter(|item| item.window.as_ref() == Some(root))
                .map(Element::bounds)
                .reduce(crate::rect::Rect::union);
            if let Some(frame) = frame {
                for output in &mut self.outputs {
                    let rect = frame.intersect(output.rect());
                    if !rect.is_empty() {
                        output.damage.push(rect);
                    }
                }
            }
        }
        for ghost in &self.motions.ghosts {
            if ghost.transition.is_none() {
                continue;
            }
            for output in &mut self.outputs {
                let bounds = ghost
                    .picture
                    .look
                    .shadow(Default::default())
                    .map_or(ghost.picture.frame(), |shadow| shadow.bounds());
                let rect = bounds.intersect(output.rect());
                if !rect.is_empty() {
                    output.damage.push(rect);
                }
            }
        }
    }
}
