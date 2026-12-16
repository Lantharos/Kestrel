use crate::rect::{Area, Rect};
use crate::render::{SeeThroughDraw, ShadowDraw, Shape};
use crate::scene::Element;

const RADIUS: f32 = 15.0;
const OUTLINE: f32 = 1.0;
const SAMPLE_MARGIN: i32 = 6;
const FOCUSED_SHADOW: (f32, f32, f32) = (24.0, 8.0, 0.59);
const SHADOW: (f32, f32, f32) = (14.0, 4.0, 0.35);

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Look {
    pub(crate) frame: Rect,
    pub(crate) radius: f32,
    pub(crate) outline: bool,
    pub(crate) shadow: bool,
    pub(crate) focused: bool,
    pub(crate) see_through: Option<SeeThroughLook>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct SeeThroughLook {
    pub(crate) opacity: f32,
    pub(crate) keep_text: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Motion {
    pub(crate) scale: f32,
    pub(crate) origin: (f32, f32),
    pub(crate) offset: (f32, f32),
    pub(crate) opacity: f32,
}

impl Default for Motion {
    fn default() -> Self {
        Self {
            scale: 1.0,
            origin: (0.0, 0.0),
            offset: (0.0, 0.0),
            opacity: 1.0,
        }
    }
}

impl Motion {
    pub(crate) fn apply(self, area: Area) -> Area {
        Area {
            x: self.origin.0 + (area.x - self.origin.0) * self.scale + self.offset.0,
            y: self.origin.1 + (area.y - self.origin.1) * self.scale + self.offset.1,
            width: area.width * self.scale,
            height: area.height * self.scale,
        }
    }
}

impl Look {
    pub(crate) fn window(frame: Rect, plain: bool, focused: bool) -> Self {
        Self {
            frame,
            radius: if plain { 0.0 } else { RADIUS },
            outline: true,
            shadow: !plain,
            focused,
            see_through: None,
        }
    }

    pub(crate) fn shape(self, motion: Motion) -> Option<Shape> {
        (self.radius > 0.0).then(|| Shape {
            area: motion.apply(Area::of(self.frame)),
            radius: self.radius * motion.scale,
            outline: if self.outline { OUTLINE } else { 0.0 },
            round: false,
        })
    }

    pub(crate) fn see_through_draw(self, element: &Element) -> Option<SeeThroughDraw> {
        let look = self.see_through?;
        let rect = element.rect;
        let sampled = self.frame.intersect(rect);
        let [x, y, width, height] = element.source;
        let at = |value: i32, start: i32, size: i32| {
            ((value - start) as f32 / size as f32).clamp(0.0, 1.0)
        };
        let u = |value| x + at(value, rect.x0, rect.width()) * width;
        let v = |value| y + at(value, rect.y0, rect.height()) * height;
        Some(SeeThroughDraw {
            opacity: look.opacity,
            keep_text: look.keep_text,
            sample: [
                u(sampled.x0 + SAMPLE_MARGIN),
                v(sampled.y0 + SAMPLE_MARGIN),
                u(sampled.x1 - SAMPLE_MARGIN),
                v(sampled.y1 - SAMPLE_MARGIN),
            ],
        })
    }

    pub(crate) fn shadow(self, motion: Motion) -> Option<ShadowDraw> {
        let (blur, offset, alpha) = if self.focused { FOCUSED_SHADOW } else { SHADOW };
        self.shadow.then(|| ShadowDraw {
            frame: motion.apply(Area::of(self.frame)),
            radius: self.radius * motion.scale,
            blur: blur * motion.scale,
            offset: offset * motion.scale,
            alpha: alpha * motion.opacity,
        })
    }
}

pub(crate) fn placed_shape(shape: Shape, origin: (f32, f32), scale: f32) -> Shape {
    Shape {
        area: shape.area.translate(-origin.0, -origin.1).scale(scale),
        radius: shape.radius * scale,
        outline: shape.outline * scale,
        round: shape.round,
    }
}

pub(crate) fn placed_shadow(shadow: ShadowDraw, origin: (f32, f32), scale: f32) -> ShadowDraw {
    ShadowDraw {
        frame: shadow.frame.translate(-origin.0, -origin.1).scale(scale),
        radius: shadow.radius * scale,
        blur: shadow.blur * scale,
        offset: shadow.offset * scale,
        alpha: shadow.alpha,
    }
}
