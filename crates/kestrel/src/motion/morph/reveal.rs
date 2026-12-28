use std::time::Instant;
use wayland_server::backend::ObjectId;

use super::{CLIENT_DEADLINE, Morph, Phase, Picture, Sampled, area_of};
use crate::motion::{channel::Channel, curve};
use crate::rect::{Area, Rect};
use crate::render::GlassPiece;
use crate::scene::{Element, ElementGlass, Motion};
use crate::settings::Animations;
use crate::state::State;

const PLAYER_HANDOFF: f32 = 0.19;
const SWAP: f32 = 0.14;
const PIECES: u8 = 4;
const EDGE_INSET: i32 = 3;
const APP_CORNER: i32 = 24;

pub(super) struct Reveal {
    from: Area,
    to: Area,
    pub(super) expanding: bool,
    fullscreen: bool,
    player: Option<Rect>,
    started: Instant,
    progress: Channel,
    pub(super) ready: Option<Instant>,
}

impl Reveal {
    fn area(&self, now: Instant) -> Area {
        let t = self.progress.value(now);
        let mix = |a: f32, b: f32| a + (b - a) * t;
        let mut area = Area {
            x: mix(self.from.x, self.to.x),
            y: mix(self.from.y, self.to.y),
            width: mix(self.from.width, self.to.width),
            height: mix(self.from.height, self.to.height),
        };
        if let Some(player) = self.player {
            let aspect = player.width() as f32 / player.height() as f32;
            let seconds = now.saturating_duration_since(self.started).as_secs_f32();
            let bars = if self.expanding {
                curve::fade(seconds - 0.32, 0.16)
            } else {
                1. - curve::fade(seconds, 0.16)
            };
            let dx = (area.width - area.height * aspect).max(0.) * (1. - bars);
            let dy = (area.height - area.width / aspect).max(0.) * (1. - bars);
            area.x += dx * 0.5;
            area.y += dy * 0.5;
            area.width -= dx;
            area.height -= dy;
        } else if self.fullscreen {
            area.x += self.from.width.max(self.to.width) * 0.14 * 4.0 * t * (1.0 - t);
        }
        area
    }

    pub(super) fn sample(&self, now: Instant) -> [Sampled; 4] {
        let a = self.area(now);
        [a.x, a.y, a.width, a.height].map(Sampled::at)
    }

    pub(super) fn aim(&mut self, target: Rect) {
        self.to = Area::of(target);
    }

    pub(super) fn shift(&mut self, [x, y]: [f32; 2]) {
        for area in [&mut self.from, &mut self.to] {
            area.x += x;
            area.y += y;
        }
    }

    pub(super) fn advance(&mut self, frame: Option<Rect>, target: Option<Rect>, now: Instant) {
        if self.ready.is_none()
            && (frame.is_some() && frame == target
                || now.saturating_duration_since(self.started) >= CLIENT_DEADLINE)
        {
            self.ready = Some(now);
        }
    }

    pub(super) fn finished(&self, now: Instant) -> bool {
        self.ready.is_some() && self.progress.done(now) && self.remaining(now) == 0.
    }

    fn remaining(&self, now: Instant) -> f32 {
        if !self.expanding || self.player.is_some() {
            return 0.;
        }
        self.ready.map_or(1., |ready| {
            let seconds = now.saturating_duration_since(ready).as_secs_f32();
            1. - (seconds / SWAP).min(1.)
        })
    }

    fn showing_live(&self, now: Instant) -> bool {
        self.ready.is_some()
            && (self.player.is_none()
                || now.saturating_duration_since(self.started).as_secs_f32() >= PLAYER_HANDOFF)
    }

    pub(super) fn live(&self, frame: Rect, now: Instant) -> Motion {
        if !self.expanding && self.player.is_some() {
            let elapsed = now.saturating_duration_since(self.started).as_secs_f32();
            let reveal = curve::fade(elapsed - PLAYER_HANDOFF, 0.18);
            return Motion {
                offset: (-self.from.width * 0.08 * (1. - reveal), 0.),
                opacity: if self.ready.is_some() { reveal } else { 0. },
                ..Default::default()
            };
        }
        let mut motion = placement(frame, self.area(now), self.player.is_some());
        if !self.expanding && self.ready.is_some() {
            let t = self.progress.value(now);
            motion.opacity = ((t - 0.92) / 0.08).clamp(0., 1.);
        } else if !self.expanding || !self.showing_live(now) {
            motion.opacity = 0.;
        }
        motion
    }

    pub(super) fn foreground(
        &self,
        picture: &Picture,
        id: &ObjectId,
        now: Instant,
        elements: &mut Vec<Element>,
    ) {
        if self.expanding && self.player.is_none() {
            self.push_extended(picture, id, now, elements);
        } else {
            elements.extend(self.clipped(picture, id, now));
        }
    }

    fn push_extended(
        &self,
        picture: &Picture,
        id: &ObjectId,
        now: Instant,
        elements: &mut Vec<Element>,
    ) {
        let opacity = self.remaining(now);
        let Some(whole) = snapshot(picture, id).filter(|_| opacity > 0.) else {
            return;
        };
        let area = self.area(now);
        let frame = picture.frame();
        let alone = self.ready.is_none();
        let mut look = picture.look;
        look.frame = Rect::new(
            frame.x0,
            frame.y0,
            area.width.round() as i32,
            area.height.round() as i32,
        );
        look.radius *= 1. - self.progress.value(now);
        for (index, (across, down)) in pieces(frame, look.frame).into_iter().enumerate() {
            let first = index == 0;
            let mut element = whole.clone();
            element.rect = Rect::new(
                frame.x0 + across.start,
                frame.y0 + down.start,
                across.length,
                down.length,
            );
            element.source = [across.source, down.source, across.share, down.share];
            element.motion = placement(frame, area, false);
            element.motion.opacity = opacity;
            element.look = Some(look);
            element.shaped = Some(area);
            element.shadow = first && alone;
            element.piece = PIECES + index as u8;
            element.glass = if first && alone {
                backdrop(picture, look.frame)
            } else {
                None
            };
            elements.push(element);
        }
    }

    fn clipped(&self, picture: &Picture, id: &ObjectId, now: Instant) -> Option<Element> {
        if self.expanding && self.showing_live(now) {
            return None;
        }
        let area = self.area(now);
        let frame = picture.frame();
        let mut element = snapshot(picture, id)?;
        if let Some(player) = self.player
            && self.expanding
        {
            element.rect = player;
            element.source = source(frame, player);
            element.motion = placement(player, area, true);
            if let Some(look) = element.look.as_mut() {
                look.frame = player;
                look.radius = look.radius.max(12.);
                look.corners = 15;
                look.outline = false;
                look.shadow = false;
            }
            return Some(element);
        }
        let motion = placement(frame, area, self.player.is_some());
        let width = (area.width / motion.scale.0).round() as i32;
        let height = (area.height / motion.scale.1).round() as i32;
        let rect = if self.player.is_some() {
            Rect::new(
                frame.x0 + (frame.width() - width) / 2,
                frame.y0 + (frame.height() - height) / 2,
                width,
                height,
            )
        } else {
            Rect::new(frame.x0, frame.y0, width, height)
        }
        .intersect(frame);
        element.rect = rect;
        element.source = source(frame, rect);
        element.motion = motion;
        if !self.expanding && self.ready.is_some() && self.player.is_none() {
            element.motion.opacity = ((1. - self.progress.value(now)) / 0.025).clamp(0., 1.);
        }
        element.shaped = Some(area);
        if let Some(look) = element.look.as_mut() {
            look.frame = rect;
        }
        if self.player.is_none() {
            element.glass = backdrop(picture, rect);
        }
        Some(element)
    }
}

#[derive(Clone, Copy)]
struct Span {
    start: i32,
    length: i32,
    source: f32,
    share: f32,
}

impl Span {
    fn drawn(start: i32, end: i32, drawn: i32) -> Self {
        Self {
            start,
            length: end - start,
            source: start as f32 / drawn as f32,
            share: (end - start) as f32 / drawn as f32,
        }
    }

    fn stretched(start: i32, end: i32, from: i32, drawn: i32) -> Self {
        Self {
            start,
            length: end - start,
            source: (from as f32 + 0.25) / drawn as f32,
            share: 0.5 / drawn as f32,
        }
    }
}

fn pieces(drawn: Rect, wanted: Rect) -> Vec<(Span, Span)> {
    let (width, height) = (drawn.width(), drawn.height());
    let (across, right) = extended(width, wanted.width());
    let (down, below) = extended(height, wanted.height());
    let mut pieces = vec![(across, down)];
    if let Some(right) = right {
        pieces.extend(beside(height, wanted.height()).map(|down| (right, down)));
    }
    if let Some(below) = below {
        pieces.extend(beside(width, across.length).map(|across| (across, below)));
    }
    pieces
}

fn extended(drawn: i32, wanted: i32) -> (Span, Option<Span>) {
    if wanted <= drawn {
        return (Span::drawn(0, wanted, drawn), None);
    }
    let edge = (drawn - EDGE_INSET).max(1);
    (
        Span::drawn(0, edge, drawn),
        Some(Span::stretched(edge, wanted, edge - 1, drawn)),
    )
}

fn beside(drawn: i32, end: i32) -> impl Iterator<Item = Span> {
    let corner = APP_CORNER.min(drawn / 3);
    let far = drawn - corner;
    [
        Span::stretched(0, corner.min(end), corner, drawn),
        Span::drawn(corner, far.min(end), drawn),
        Span::stretched(far, end, far - 1, drawn),
    ]
    .into_iter()
    .filter(|span| span.length > 0)
}

fn backdrop(picture: &Picture, rect: Rect) -> Option<ElementGlass> {
    let glass = picture.glass.clone()?;
    Some(ElementGlass {
        pieces: vec![GlassPiece {
            rect,
            radius: 0.,
            round: false,
            shade: None,
        }],
        lenses: Vec::new(),
        drop: None,
        foot: None,
        ..glass
    })
}

fn placement(frame: Rect, area: Area, video: bool) -> Motion {
    let (w, h) = (frame.width() as f32, frame.height() as f32);
    let scale = if video {
        (area.width / w).max(area.height / h)
    } else {
        1.
    };
    let offset = if video {
        (
            (area.width - w * scale) * 0.5,
            (area.height - h * scale) * 0.5,
        )
    } else {
        (0., 0.)
    };
    Motion {
        origin: (frame.x0 as f32, frame.y0 as f32),
        offset: (
            (area.x + offset.0).round() - frame.x0 as f32,
            (area.y + offset.1).round() - frame.y0 as f32,
        ),
        scale: (scale, scale),
        opacity: 1.,
    }
}

fn source(frame: Rect, part: Rect) -> [f32; 4] {
    let (w, h) = (frame.width() as f32, frame.height() as f32);
    [
        (part.x0 - frame.x0) as f32 / w,
        (part.y0 - frame.y0) as f32 / h,
        part.width() as f32 / w,
        part.height() as f32 / h,
    ]
}

fn snapshot(picture: &Picture, id: &ObjectId) -> Option<Element> {
    Some(Element {
        surface: id.clone(),
        window: None,
        rect: picture.frame(),
        texture: picture.texture?,
        source: [0., 0., 1., 1.],
        input: false,
        crop_offset: (0, 0),
        glass: None,
        look: Some(picture.look),
        shadow: true,
        motion: Motion::default(),
        copy: None,
        lane: None,
        board: false,
        edge: None,
        piece: 1,
        shaped: None,
        dim: 0.,
    })
}

impl State {
    pub(crate) fn finish_resize(
        &mut self,
        id: &ObjectId,
        start: Option<[Sampled; 4]>,
        expanding: bool,
        fullscreen: bool,
        player: Option<Rect>,
    ) {
        if self.animations != Animations::Full {
            return self.finish_morph(id, start);
        }
        let (Some(start), Some(target)) = (start, self.target_frame(id)) else {
            return;
        };
        let Some(morph) = self.motions.morphs.get_mut(id) else {
            return;
        };
        morph.heading = (target.x0, target.y0);
        let mut from = area_of(start);
        let mut to = Area::of(target);
        let window = if expanding {
            morph.picture.frame()
        } else {
            target
        };
        let player = player
            .map(|rect| rect.translate(window.x0, window.y0))
            .filter(|rect| rect.intersect(window) == *rect);
        if let Some(player) = player {
            if expanding && from.bounds() == window {
                from = Area::of(player);
            } else if !expanding {
                to = Area::of(player);
            }
        }
        let started = Instant::now();
        let progress = if fullscreen {
            Channel::tween(0., 1., 0.48, curve::EXPAND, started)
        } else {
            Channel::tween(0., 1., curve::STANDARD, curve::GLIDE, started)
        };
        morph.phase = Phase::Resize(Box::new(Reveal {
            from,
            to,
            expanding,
            fullscreen,
            player,
            started,
            progress,
            ready: None,
        }));
    }
}
impl Morph {
    pub(crate) fn resize_clip(&self, now: Instant) -> Option<(Rect, f32)> {
        let Phase::Resize(reveal) = &self.phase else {
            return None;
        };
        if !reveal.expanding {
            return None;
        }
        let a = reveal.area(now);
        let radius = self.picture.look.radius * (1. - reveal.progress.value(now));
        Some((
            Rect::new(
                a.x.round() as i32,
                a.y.round() as i32,
                a.width.round() as i32,
                a.height.round() as i32,
            ),
            radius,
        ))
    }

    pub(crate) fn push_backdrop(&self, id: &ObjectId, now: Instant, elements: &mut Vec<Element>) {
        let Phase::Resize(reveal) = &self.phase else {
            return;
        };
        if !reveal.expanding || reveal.player.is_none() {
            return;
        }
        let t = reveal.progress.value(now);
        let shift = 1. - (1. - t).powi(2);
        let Some(mut old) = snapshot(&self.picture, id) else {
            return;
        };
        old.piece = 2;
        old.motion.offset.0 = -shift * reveal.to.width;
        old.motion.opacity = 1. - shift * shift;
        let mask = reveal.player_mask(&self.picture, id, old.motion);
        elements.push(old);
        elements.extend(mask);
    }
}

impl Reveal {
    pub(super) fn player_mask(
        &self,
        picture: &Picture,
        id: &ObjectId,
        motion: Motion,
    ) -> Option<Element> {
        let player = self.player?;
        if motion.opacity == 0. {
            return None;
        }
        let mut mask = snapshot(picture, id)?;
        mask.rect = player;
        mask.look = None;
        mask.dim = 1.;
        mask.piece = 3;
        mask.motion = motion;
        mask.motion.opacity = 1.;
        Some(mask)
    }
}
