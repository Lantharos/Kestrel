use super::{FADE, Glow};
use crate::{
    scene::{Element, Motion},
    state::State,
};
use std::time::Instant;
use wayland_server::backend::ObjectId;

/// What the agent looked at last.
pub(super) enum Seen {
    Window(ObjectId),
    Workspace(u64),
}

/// How bright the edge of each display is.
#[derive(Default)]
pub(super) struct Edges {
    shown: Vec<(u32, f32)>,
    stepped: Option<Instant>,
}

impl Edges {
    pub(super) fn dark(&self) -> bool {
        self.shown.is_empty()
    }
}

impl State {
    pub(crate) fn agent_sees(&mut self, window: &ObjectId) {
        self.annotation.seen = Some(Seen::Window(window.clone()));
        self.agent_activity();
    }

    pub(crate) fn agent_sees_screen(&mut self) {
        self.annotation.seen = Some(Seen::Workspace(self.workspaces.active));
        self.agent_activity();
    }

    pub(crate) fn agent_saw(&self, window: &ObjectId) -> bool {
        matches!(&self.annotation.seen, Some(Seen::Window(seen)) if seen == window)
    }

    fn edge_lit(&self, output: u32) -> bool {
        self.annotation.observing()
            && (matches!(self.annotation.seen, Some(Seen::Workspace(seen)) if seen == self.workspaces.active)
                || self.agent_works_on(output))
    }

    pub(super) fn step_edges(&mut self, now: Instant, animate: bool) -> bool {
        let edges = &self.annotation.edges;
        let step = match edges.stepped {
            _ if !animate => 1.,
            Some(last) => now.duration_since(last).as_secs_f32() / FADE.as_secs_f32(),
            None => 0.,
        };
        let mut moving = false;
        let shown: Vec<(u32, f32)> = self
            .outputs
            .iter()
            .filter_map(|output| {
                let key = output.key();
                let lit = self.edge_lit(key);
                let before = edges
                    .shown
                    .iter()
                    .find(|(shown, _)| *shown == key)
                    .map_or(0., |(_, brightness)| *brightness);
                let brightness = if lit {
                    (before + step).min(1.)
                } else {
                    (before - step).max(0.)
                };
                moving |= brightness != f32::from(u8::from(lit));
                (lit || brightness > 0.).then_some((key, brightness))
            })
            .collect();
        self.damaged |= shown != self.annotation.edges.shown;
        self.annotation.edges = Edges {
            shown,
            stepped: moving.then_some(now),
        };
        moving
    }

    pub(super) fn draw_edges(&self, elements: &mut Vec<Element>) {
        for output in &self.outputs {
            let brightness = self
                .annotation
                .edges
                .shown
                .iter()
                .find(|(shown, _)| *shown == output.key())
                .map_or(0., |(_, brightness)| *brightness);
            if brightness > 0. {
                let motion = Motion {
                    opacity: brightness,
                    ..Motion::default()
                };
                self.outline(Glow::Desktop, output.rect(), motion, elements);
            }
        }
    }
}
