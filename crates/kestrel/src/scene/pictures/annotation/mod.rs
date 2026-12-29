mod edge;
mod glow;
mod ink;
mod pointer;
mod strip;
use crate::{
    Error,
    rect::Rect,
    render::TextureId,
    scene::{Element, Motion},
    shortcuts::{ALT, CONTROL, SHIFT},
    state::State,
    windows::Window,
};
use edge::Seen;
use glow::Glow;
use std::time::{Duration, Instant};

const PULSE: Duration = Duration::from_secs(3);
const FADE: Duration = Duration::from_millis(330);
use wayland_server::{Resource, backend::ObjectId};

#[derive(Default)]
pub(crate) struct Annotation {
    accent: Option<[u8; 3]>,
    observer: Option<ObjectId>,
    pub(crate) hosted: bool,
    desktop: bool,
    seen: Option<Seen>,
    edges: edge::Edges,
    ink: ink::Ink,
    since: Option<Instant>,
    activity: Option<Instant>,
    pub(crate) moving: bool,
    mark_until: Option<std::time::Instant>,
    stroke: Vec<i32>,
    pointer: pointer::Pointer,
    strip: strip::Strip,
    perimeter: Option<TextureId>,
    highlight: Option<TextureId>,
    mark: Option<(ObjectId, Rect)>,
    start: Option<(ObjectId, i32, i32)>,
}

impl Annotation {
    pub(crate) fn observing(&self) -> bool {
        self.observer.is_some()
    }
    pub(crate) fn owner(&self, id: &ObjectId) -> bool {
        self.observer.as_ref().is_some_and(|o| o.same_client_as(id))
    }
    pub(crate) fn forget_pictures(&mut self) {
        self.perimeter = None;
        self.highlight = None;
        self.pointer.image = None;
        self.strip.forget_pictures();
        self.ink.forget_pictures();
    }
}

impl State {
    pub(crate) fn agent_activity(&mut self) {
        if self.annotation.observing() {
            self.annotation.activity = Some(Instant::now());
        }
    }

    fn animate_annotations(&self) -> bool {
        self.animations == crate::settings::Animations::Full
            && !self.power_saver
            && !self.lock.locked
            && self.display_power.on
    }

    pub(crate) fn step_annotations(&mut self, timer: &mut crate::timer::Timer) {
        if !self.annotation.observing() && self.annotation.edges.dark() {
            timer.arm(None);
            return;
        }
        let animate = self.animate_annotations();
        let now = Instant::now();
        let brightening = self.step_edges(now, animate);
        let pulse = animate
            && !self.annotation.edges.dark()
            && self
                .annotation
                .activity
                .is_some_and(|last| now.duration_since(last) < PULSE);
        if !pulse {
            self.annotation.activity = None;
        }
        let (fade, ink) = self.step_ink(now, animate);
        if self.annotation.mark_until.is_some_and(|end| end <= now) {
            self.annotation.mark = None;
            self.annotation.mark_until = None;
            self.damaged = true;
        }
        timer.arm(ink.into_iter().chain(self.annotation.mark_until).min());
        let moving = pulse || fade || brightening;
        self.damaged |= self.annotation.moving != moving;
        self.annotation.moving = moving;
    }

    pub(crate) fn agent_color(&mut self, rgb: u32) {
        let [_, r, g, b] = rgb.to_be_bytes();
        let accent = (rgb <= 0xffffff).then_some([r, g, b]);
        let state = &mut self.annotation;
        if state.accent == accent {
            return;
        }
        state.accent = accent;
        for texture in [
            state.perimeter.take(),
            state.highlight.take(),
            state.pointer.image.take().map(|(_, image)| image),
        ]
        .into_iter()
        .flatten()
        {
            self.renderer.textures.remove(texture);
        }
        self.damaged = true;
    }

    pub(crate) fn observe(&mut self, manager: ObjectId, mode: u32) {
        let state = &mut self.annotation;
        if mode == 0 && state.observer.as_ref() != Some(&manager) {
            return;
        }
        if state.observer.as_ref() == Some(&manager) && mode != 0 && state.desktop == (mode == 2) {
            return;
        }
        let began = mode != 0 && state.observer.as_ref() != Some(&manager);
        state.observer = (mode != 0).then_some(manager);
        if mode == 0 {
            state.seen = None;
        } else {
            state.desktop = mode == 2;
            state.since = Some(Instant::now());
            state.activity = state.since;
        }
        state.mark_until = None;
        state.mark = None;
        state.start = None;
        state.stroke.clear();
        self.clear_ink();
        if began {
            self.agent_color(u32::MAX);
        }
        if mode == 0 {
            self.clear_agent();
            self.return_handoffs();
            let paused: Vec<_> = self
                .windows
                .stack
                .iter_mut()
                .filter_map(|w| std::mem::take(&mut w.tandem_paused).then(|| w.surface.clone()))
                .collect();
            for window in paused {
                self.window_state_changed(&window)
            }
        }
        self.damaged = true;
    }

    pub(crate) fn mark(&mut self, id: &ObjectId, area: Rect) {
        let Some(frame) = self.capture_bounds(id) else {
            return;
        };
        let bounded = area.intersect(Rect::new(0, 0, frame.width(), frame.height()));
        if bounded.is_empty() {
            self.clear_ink()
        } else {
            self.clear_layer(0)
        }
        self.agent_sees(id);
        self.annotation.mark_until =
            (!bounded.is_empty()).then(|| Instant::now() + Duration::from_secs(15));
        self.annotation.mark = (!bounded.is_empty()).then(|| (id.clone(), bounded));
        self.damaged = true;
    }

    pub(crate) fn update_selection(&mut self) -> bool {
        let Some((id, x, y)) = &self.annotation.start else {
            return false;
        };
        if self.lock.locked || self.annotation.observer.is_none() {
            return true;
        }
        if let Some(frame) = self.capture_bounds(id) {
            let (px, py) = self.seat.position;
            if !self.annotation.stroke.is_empty() {
                self.extend_stroke(&id.clone(), frame);
                return true;
            }
            self.mark(
                &id.clone(),
                selection(*x, *y, px as i32 - frame.x0, py as i32 - frame.y0),
            );
        }
        true
    }

    pub(crate) fn point_for_tandem(&mut self, pressed: bool) -> bool {
        let (x, y) = self.seat.position;
        if !pressed {
            let Some((id, ax, ay)) = self.annotation.start.take() else {
                return false;
            };
            if !self.annotation.stroke.is_empty() {
                self.finish_stroke(&id);
                return true;
            }
            if self.annotation.observer.is_some()
                && !self.lock.locked
                && let Some(frame) = self.capture_bounds(&id)
                && let Some(window) = self.windows.window(&id)
            {
                let bx = x as i32 - frame.x0;
                let by = y as i32 - frame.y0;
                let area = selection(ax, ay, bx, by).intersect(Rect::new(
                    0,
                    0,
                    frame.width(),
                    frame.height(),
                ));
                for control in window.listing.controls.all() {
                    if control.version() >= 11 && self.annotation.owner(&control.id()) {
                        control.pointed(area.x0, area.y0, area.width(), area.height());
                    }
                }
                self.mark(&id, area);
            }
            return true;
        }
        if self.annotation.observer.is_none()
            || self.lock.locked
            || self.seat.buttons != 0
            || !self.shortcuts.symbols.as_ref().is_some_and(|s| {
                [CONTROL | SHIFT, CONTROL | ALT].contains(&s.modifiers(self.seat.modifiers))
            })
        {
            return false;
        }
        let Some(id) = self
            .scene
            .elements
            .iter()
            .rev()
            .find(|e| e.accepts_input(&self.surfaces, (x, y)))
            .and_then(|e| e.window.clone())
        else {
            return false;
        };
        let Some(frame) = self.capture_bounds(&id) else {
            return false;
        };
        if self.windows.window(&id).is_some_and(|w| w.tandem) {
            return false;
        }
        if self
            .shortcuts
            .symbols
            .as_ref()
            .is_some_and(|s| s.modifiers(self.seat.modifiers) == (CONTROL | ALT))
        {
            self.annotation.stroke = vec![x as i32 - frame.x0, y as i32 - frame.y0];
        }
        self.annotation.start = Some((id, x as i32 - frame.x0, y as i32 - frame.y0));
        true
    }

    pub(in crate::scene) fn prepare_annotation(&mut self) -> Result<(), Error> {
        self.prepare_agent()?;
        self.prepare_ink()?;
        if !self.annotation.hosted
            && (self.agent_use().is_some()
                || self.windows.stack.iter().any(|w| w.agent_use.is_some()))
        {
            self.load_strip()?;
        }
        if !self.annotation.edges.dark() && self.annotation.perimeter.is_none() {
            self.annotation.perimeter = Some(self.glow_texture(Glow::Desktop)?);
        }
        if self.annotation.observing() && self.annotation.highlight.is_none() {
            self.annotation.highlight = Some(self.glow_texture(Glow::Mark)?);
        }
        Ok(())
    }

    fn glow_texture(&mut self, glow: Glow) -> Result<TextureId, Error> {
        self.renderer.create_picture(
            (glow::SIZE, glow::SIZE),
            &glow.pixels(self.annotation.accent),
        )
    }

    pub(in crate::scene) fn observation_outline(&self, elements: &mut Vec<Element>) {
        if self.annotation.observing()
            && !self.lock.locked
            && self.windows.exclusive_focus().is_none()
            && let Some(output) = self.main_output()
        {
            self.draw_layer(2, None, output.rect(), Motion::default(), elements);
        }
        if !self.lock.locked {
            self.draw_edges(elements);
        }
    }

    pub(in crate::scene) fn window_annotation(
        &self,
        window: &Window,
        frame: Rect,
        motion: Motion,
        elements: &mut Vec<Element>,
    ) {
        if self.lock.locked {
            return;
        }
        if self.remote.agent.target.as_ref() == Some(&window.surface) {
            let mut edge = motion;
            edge.opacity *= 0.55;
            self.outline(Glow::Mark, frame, edge, elements);
        }
        self.draw_strip(window, frame, motion, elements);
        if !self.annotation.observing() {
            return;
        }
        let frame = self.with_popups(&window.surface, frame);
        self.draw_ink(window, frame, motion, elements);
        if self.remote.agent.target.as_ref() == Some(&window.surface) {
            self.draw_agent(self.agent_position(), elements, frame, motion);
        } else if !window.tandem_paused
            && let Some(point) = self.remote.parked_pointer(&window.surface)
        {
            self.draw_agent(Some(point), elements, frame, motion);
        }
        if let Some((id, area)) = &self.annotation.mark
            && *id == window.surface
        {
            let mut rect = area.translate(frame.x0, frame.y0);
            if rect.width() < 6 && rect.height() < 6 {
                rect = Rect::new(rect.x0 - 12, rect.y0 - 12, 24, 24)
            }
            self.outline(Glow::Mark, rect.intersect(frame), motion, elements);
        }
    }

    fn outline(&self, glow: Glow, area: Rect, motion: Motion, elements: &mut Vec<Element>) {
        let texture = match glow {
            Glow::Desktop => self.annotation.perimeter,
            Glow::Mark => self.annotation.highlight,
        };
        let Some(texture) = texture else { return };
        let mut motion = motion;
        if let Glow::Desktop = glow {
            let wave = match (self.annotation.since, self.annotation.activity) {
                (Some(start), Some(last)) => {
                    let now = Instant::now();
                    let remaining = PULSE.saturating_sub(now.duration_since(last));
                    let amplitude = (remaining.as_secs_f32() / 0.5).min(1.);
                    amplitude * (now.duration_since(start).as_secs_f32() * 1.9).sin()
                }
                _ => 0.,
            };
            motion.opacity *=
                (0.81 + 0.18 * wave) * if self.annotation.desktop { 1. } else { 0.42 };
        }
        glow.patches(area, |rect, source| {
            elements.push(Element {
                board: false,
                surface: ObjectId::null(),
                window: None,
                rect,
                texture,
                source,
                input: false,
                crop_offset: (0, 0),
                glass: None,
                look: None,
                shadow: false,
                lane: None,
                motion,
                copy: None,
                edge: None,
                piece: 0,
                shaped: None,
                dim: 0.,
            });
        });
    }
}

fn selection(ax: i32, ay: i32, bx: i32, by: i32) -> Rect {
    Rect::new(
        ax.min(bx),
        ay.min(by),
        (ax - bx).abs().max(1),
        (ay - by).abs().max(1),
    )
}
