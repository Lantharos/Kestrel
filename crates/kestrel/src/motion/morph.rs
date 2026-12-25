mod reveal;

use std::time::{Duration, Instant};

use wayland_server::backend::ObjectId;

use crate::motion::channel::{Channel, Sampled};
use crate::motion::curve;
use crate::motion::ghost::Picture;
use crate::motion::spring;
use crate::motion::transform::{PIXEL_EPSILON, Pose, Transform, scale_epsilon};
use crate::rect::{Area, Rect};
use crate::render::Renderer;
use crate::scene::{Element, Motion};
use crate::settings::Animations;
use crate::state::State;
use reveal::Reveal;

const CLIENT_DEADLINE: Duration = Duration::from_millis(400);
const EDGE: f32 = 48.0;

enum Phase {
    Resize(Box<Reveal>),
    Waiting {
        deadline: Instant,
        drawn: bool,
    },
    Live {
        transform: Option<Box<Transform>>,
        fade: Channel,
    },
}

pub(crate) struct Morph {
    pub(crate) picture: Picture,
    rect: [Channel; 4],
    heading: (i32, i32),
    phase: Phase,
}

fn sampled_rect(rect: &[Channel; 4], now: Instant) -> [Sampled; 4] {
    rect.map(|channel| channel.sample(now))
}

fn aim(from: [Sampled; 4], to: Rect, now: Instant) -> [Channel; 4] {
    let target = [to.x0, to.y0, to.width(), to.height()].map(|value| value as f32);
    [0, 1, 2, 3]
        .map(|side| Channel::spring(from[side], target[side], spring::SMOOTH, PIXEL_EPSILON, now))
}

fn area_of(rect: [Sampled; 4]) -> Area {
    Area {
        x: rect[0].value,
        y: rect[1].value,
        width: rect[2].value.max(1.0),
        height: rect[3].value.max(1.0),
    }
}

impl Morph {
    pub(crate) fn forget(self, renderer: &mut Renderer) {
        self.picture.forget(renderer);
    }

    pub(crate) fn live_motion(&self, frame: Rect, now: Instant) -> Motion {
        match &self.phase {
            Phase::Resize(reveal) => reveal.live(frame, now),
            Phase::Waiting { .. } => Motion {
                opacity: 0.0,
                ..Motion::default()
            },
            Phase::Live { transform, .. } => transform
                .as_ref()
                .map_or_else(Motion::default, |t| t.motion(frame, now)),
        }
    }

    fn follow(&mut self, target: Rect) {
        let heading = (target.x0, target.y0);
        let by = [heading.0 - self.heading.0, heading.1 - self.heading.1].map(|by| by as f32);
        if by == [0.0; 2] {
            return;
        }
        self.heading = heading;
        for (side, by) in self.rect.iter_mut().zip(by) {
            side.shift(by);
        }
        if let Phase::Resize(reveal) = &mut self.phase {
            reveal.shift(by);
        }
    }

    fn opacity(&self, now: Instant) -> f32 {
        match &self.phase {
            Phase::Waiting { .. } | Phase::Resize(_) => 1.0,
            Phase::Live { fade, .. } => fade.value(now),
        }
    }

    fn finished(&self, now: Instant) -> bool {
        if let Phase::Resize(reveal) = &self.phase {
            return reveal.finished(now);
        }
        matches!(&self.phase, Phase::Live { transform, fade } if transform.as_ref().is_none_or(|t| t.done(now)) && fade.done(now))
    }

    fn reveal(&mut self, frame: Rect, now: Instant) {
        let shown = sampled_rect(&self.rect, now);
        let (width, height) = (frame.width().max(1) as f32, frame.height().max(1) as f32);
        let from = Pose {
            scale: [
                Sampled {
                    value: shown[2].value / width,
                    velocity: shown[2].velocity / width,
                },
                Sampled {
                    value: shown[3].value / height,
                    velocity: shown[3].velocity / height,
                },
            ],
            position: [
                Sampled {
                    value: shown[0].value - frame.x0 as f32,
                    velocity: shown[0].velocity,
                },
                Sampled {
                    value: shown[1].value - frame.y0 as f32,
                    velocity: shown[1].velocity,
                },
            ],
            opacity: Sampled::at(1.0),
        };
        let scale_epsilon = scale_epsilon(frame);
        let transform = Transform {
            pivot: (0.0, 0.0),
            scale: [0, 1].map(|axis| {
                Channel::spring(from.scale[axis], 1.0, spring::SMOOTH, scale_epsilon, now)
            }),
            translation: [0, 1].map(|axis| {
                Channel::spring(from.position[axis], 0.0, spring::SMOOTH, PIXEL_EPSILON, now)
            }),
            opacity: Channel::Still(1.0),
        };
        self.rect = aim(shown, frame, now);
        self.phase = Phase::Live {
            transform: Some(Box::new(transform)),
            fade: Channel::tween(1.0, 0.0, curve::QUICK, curve::LINEAR, now),
        };
    }

    pub(crate) fn push_foreground(
        &self,
        root: &ObjectId,
        now: Instant,
        motion: Motion,
        elements: &mut Vec<Element>,
    ) {
        if let Phase::Resize(reveal) = &self.phase {
            if !reveal.expanding {
                elements.extend(reveal.player_mask(&self.picture, root, motion));
            }
            elements.extend(reveal.foreground(&self.picture, root, now));
            return;
        }
        let Some(texture) = self.picture.texture else {
            return;
        };
        let look = self.picture.look;
        let from = look.frame;
        let to = area_of(sampled_rect(&self.rect, now));
        let opacity = self.opacity(now);
        let (width, height) = (from.width() as f32, from.height() as f32);
        let edge_x = EDGE.min((width / 3.0).floor());
        let edge_y = EDGE.min((height / 3.0).floor());
        let source = |length: f32, edge: f32| [0.0, edge, length - edge, length];
        let target = |start: f32, length: f32, edge: f32| {
            [start, start + edge, start + length - edge, start + length]
        };
        let (columns, rows) = (source(width, edge_x), source(height, edge_y));
        let (to_columns, to_rows) = (
            target(to.x, to.width, edge_x.min(to.width / 2.0)),
            target(to.y, to.height, edge_y.min(to.height / 2.0)),
        );
        elements.reserve(9);
        for row in 0..3 {
            for column in 0..3 {
                let piece = Area {
                    x: from.x0 as f32 + columns[column],
                    y: from.y0 as f32 + rows[row],
                    width: columns[column + 1] - columns[column],
                    height: rows[row + 1] - rows[row],
                };
                if piece.width <= 0.0 || piece.height <= 0.0 {
                    continue;
                }
                let placed = Area {
                    x: to_columns[column],
                    y: to_rows[row],
                    width: to_columns[column + 1] - to_columns[column],
                    height: to_rows[row + 1] - to_rows[row],
                };
                let rect = piece.bounds();
                elements.push(Element {
                    surface: root.clone(),
                    window: None,
                    rect,
                    texture,
                    source: [
                        columns[column] / width,
                        rows[row] / height,
                        piece.width / width,
                        piece.height / height,
                    ],
                    input: false,
                    crop_offset: (0, 0),
                    glass: None,
                    look: Some(look),
                    shadow: false,
                    motion: Motion {
                        scale: (placed.width / piece.width, placed.height / piece.height),
                        origin: (piece.x, piece.y),
                        offset: (placed.x - piece.x, placed.y - piece.y),
                        opacity,
                    },
                    copy: None,
                    lane: None,
                    board: false,
                    edge: None,
                    piece: (row * 3 + column + 1) as u8,
                    shaped: Some(to),
                    dim: 0.0,
                });
            }
        }
    }
}

impl State {
    pub(crate) fn begin_morph(
        &mut self,
        id: &ObjectId,
        velocity: Option<(f32, f32)>,
    ) -> Option<[Sampled; 4]> {
        if self.animations == Animations::Off || !self.morphs_window(id) {
            return None;
        }
        let now = Instant::now();
        let waiting = Phase::Waiting {
            deadline: now + CLIENT_DEADLINE,
            drawn: false,
        };
        if let Some(mut running) = self.motions.morphs.remove(id) {
            let shown = match &running.phase {
                Phase::Resize(reveal) => reveal.sample(now),
                _ => sampled_rect(&running.rect, now),
            };
            if matches!(running.phase, Phase::Waiting { .. })
                || matches!(&running.phase, Phase::Resize(r) if !r.ready)
            {
                running.phase = waiting;
                self.motions.morphs.insert(id.clone(), running);
                return Some(shown);
            }
            let frame = self.window_frame(id);
            let live = frame.map(|frame| self.window_motion(id, frame));
            let heading = running.heading;
            running.forget(&mut self.renderer);
            let mut picture = self.picture_of(id)?;
            if let (Some(frame), Some(live)) = (frame, live) {
                picture.look.frame = live.apply(Area::of(frame)).bounds();
            }
            self.motions.morphs.insert(
                id.clone(),
                Morph {
                    rect: shown.map(|side| Channel::Still(side.value)),
                    heading,
                    picture,
                    phase: waiting,
                },
            );
            return Some(shown);
        }
        let picture = self.picture_of(id)?;
        self.motions.windows.remove(id);
        let from = self
            .apply_drag_lift(id, picture.frame(), Motion::default())
            .apply(Area::of(picture.frame()));
        self.motions.lifts.remove(id);
        let thrown = velocity.unwrap_or((0.0, 0.0));
        let start = [
            Sampled {
                value: from.x,
                velocity: thrown.0,
            },
            Sampled {
                value: from.y,
                velocity: thrown.1,
            },
            Sampled::at(from.width),
            Sampled::at(from.height),
        ];
        self.motions.morphs.insert(
            id.clone(),
            Morph {
                rect: start.map(|side| Channel::Still(side.value)),
                heading: (picture.frame().x0, picture.frame().y0),
                picture,
                phase: waiting,
            },
        );
        self.damaged = true;
        Some(start)
    }

    pub(crate) fn finish_morph(&mut self, id: &ObjectId, start: Option<[Sampled; 4]>) {
        let (Some(start), Some(target)) = (start, self.target_frame(id)) else {
            return;
        };
        if let Some(morph) = self.motions.morphs.get_mut(id) {
            morph.heading = (target.x0, target.y0);
            if let Phase::Resize(reveal) = &mut morph.phase {
                reveal.aim(target);
            } else if self.animations == Animations::Reduced {
                morph.rect = start.map(|side| Channel::Still(side.value));
            } else {
                morph.rect = aim(start, target, Instant::now());
            }
        }
    }

    pub(super) fn advance_morphs(&mut self, now: Instant) {
        let ids: Vec<ObjectId> = self.motions.morphs.keys().cloned().collect();
        for id in ids {
            let frame = self.window_frame(&id);
            let target = self.target_frame(&id);
            let Some(morph) = self.motions.morphs.get_mut(&id) else {
                continue;
            };
            if let Some(target) = target {
                morph.follow(target);
            }
            if let Phase::Resize(reveal) = &mut morph.phase {
                reveal.advance(frame, target, now);
            } else if let (Phase::Waiting { deadline, drawn }, Some(frame)) =
                (&mut morph.phase, frame)
            {
                let at_target = Some(frame) == target;
                if (*drawn && at_target) || now >= *deadline {
                    if self.animations == Animations::Reduced {
                        morph.phase = Phase::Live {
                            transform: None,
                            fade: Channel::tween(1.0, 0.0, curve::QUICK, curve::LINEAR, now),
                        };
                    } else {
                        morph.reveal(frame, now);
                    }
                } else {
                    *drawn = at_target;
                }
            }
            if morph.finished(now) {
                let morph = self.motions.morphs.remove(&id).expect("looked up above");
                morph.forget(&mut self.renderer);
            }
        }
    }
}
