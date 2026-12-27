use crate::rect::{Area, Rect};
use crate::render::{GlassPiece, SeeThroughDraw, ShadowDraw, Shape};
use crate::scene::Element;
use crate::settings::LiftedBars;
use crate::state::State;
use crate::windows::Window;

const RADIUS: f32 = 15.0;
const OUTLINE: f32 = 1.0;
const SAMPLE_MARGIN: i32 = 6;
const FOCUSED_SHADOW: (f32, f32, f32) = (24.0, 8.0, 0.59);
const SHADOW: (f32, f32, f32) = (14.0, 4.0, 0.35);
const LIFTED_SHADOW: (f32, f32, f32) = (52.0, 24.0, 0.68);

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Look {
    pub(crate) frame: Rect,
    pub(crate) radius: f32,
    pub(crate) corners: u8,
    pub(crate) outline: bool,
    pub(crate) shadow: bool,
    pub(crate) focused: bool,
    pub(crate) lift: f32,
    pub(crate) see_through: Option<SeeThroughLook>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct SeeThroughLook {
    pub(crate) opacity: f32,
    pub(crate) keep_text: bool,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Motion {
    pub(crate) scale: (f32, f32),
    pub(crate) origin: (f32, f32),
    pub(crate) offset: (f32, f32),
    pub(crate) opacity: f32,
}

impl Default for Motion {
    fn default() -> Self {
        Self {
            scale: (1.0, 1.0),
            origin: (0.0, 0.0),
            offset: (0.0, 0.0),
            opacity: 1.0,
        }
    }
}

impl Motion {
    pub(crate) fn apply(self, area: Area) -> Area {
        Area {
            x: self.origin.0 + (area.x - self.origin.0) * self.scale.0 + self.offset.0,
            y: self.origin.1 + (area.y - self.origin.1) * self.scale.1 + self.offset.1,
            width: area.width * self.scale.0,
            height: area.height * self.scale.1,
        }
    }

    pub(crate) fn smaller_scale(self) -> f32 {
        self.scale.0.min(self.scale.1)
    }
}

const ALL: u8 = 0b1111;

impl State {
    pub(crate) fn window_look(&self, window: &Window, frame: Rect) -> Look {
        let floating = !window.fullscreen
            && !window.maximized
            && window.snapped.is_none()
            && (!self.gapless_tiles || window.tile_output.is_none());
        let corners = if !self.rounded_windows || window.fullscreen {
            0
        } else if floating {
            ALL
        } else if self.lifted_bars != LiftedBars::default() {
            let (screen, area) = self.window_rects(window);
            exposed(frame, screen, area, self.lifted_bars)
        } else {
            0
        };
        Look {
            frame,
            corners,
            radius: if corners == 0 { 0. } else { RADIUS },
            outline: floating,
            shadow: floating,
            focused: window.activated,
            lift: if floating {
                self.drag_lift_of(&window.surface)
            } else {
                0.0
            },
            see_through: None,
        }
    }
}

fn exposed(frame: Rect, screen: Rect, area: Rect, lifted: LiftedBars) -> u8 {
    let top = frame.y0 <= area.y0;
    let bottom = frame.y1 >= area.y1;
    let left = frame.x0 <= area.x0;
    let right = frame.x1 >= area.x1;
    let gap_top = lifted.top && frame.y0 > screen.y0;
    let gap_bottom = lifted.bottom && frame.y1 < screen.y1;
    let gap_left = lifted.left && frame.x0 > screen.x0;
    let gap_right = lifted.right && frame.x1 < screen.x1;
    let corners = [
        top && left && (gap_top || gap_left),
        top && right && (gap_top || gap_right),
        bottom && right && (gap_bottom || gap_right),
        bottom && left && (gap_bottom || gap_left),
    ];
    corners
        .into_iter()
        .enumerate()
        .fold(0, |mask, (i, round)| mask | (u8::from(round) << i))
}

impl Look {
    pub(crate) fn radii(self) -> [f32; 4] {
        std::array::from_fn(|i| {
            if self.corners & (1 << i) != 0 {
                self.radius
            } else {
                0.
            }
        })
    }

    pub(super) fn fill_corners(self, pieces: &mut Vec<GlassPiece>) {
        if self.corners == 0 || pieces.len() < 2 || pieces.iter().any(|piece| piece.radius > 0.) {
            return;
        }
        let frame = self.frame;
        let extents = pieces
            .iter()
            .filter(|piece| piece.shade.is_none())
            .fold(Rect::default(), |all, piece| all.union(piece.rect));
        let side = (self.radius.ceil() as i32)
            .min(frame.width() / 2)
            .min(frame.height() / 2);
        for (i, (x, y)) in [
            (frame.x0, frame.y0),
            (frame.x1 - side, frame.y0),
            (frame.x1 - side, frame.y1 - side),
            (frame.x0, frame.y1 - side),
        ]
        .into_iter()
        .enumerate()
        {
            if self.corners & (1 << i) == 0 {
                continue;
            }
            let square = Rect::new(x, y, side, side).intersect(extents);
            if square.is_empty() {
                continue;
            }
            let mut missing = vec![square];
            for piece in pieces.iter().filter(|piece| piece.shade.is_none()) {
                if piece.rect.intersect(square).is_empty() {
                    continue;
                }
                missing = missing
                    .into_iter()
                    .flat_map(|part| part.subtract(piece.rect))
                    .collect();
                if missing.is_empty() {
                    break;
                }
            }
            if missing != [square] {
                pieces.extend(missing.into_iter().map(|rect| GlassPiece {
                    rect,
                    radius: 0.,
                    round: false,
                    shade: None,
                }));
            }
        }
    }

    pub(super) fn accepts(self, x: f64, y: f64) -> bool {
        if self.corners == 0 {
            return true;
        }
        let [left, top, right, bottom] =
            [self.frame.x0, self.frame.y0, self.frame.x1, self.frame.y1].map(f64::from);
        let dx = (x - left).min(right - x);
        let dy = (y - top).min(bottom - y);
        let reach =
            (f64::from(self.radius) * 28. / 15.).min((right - left).min(bottom - top) * 0.5);
        if dx >= reach || dy >= reach || dx < 0. || dy < 0. {
            return true;
        }
        let corner = match (x - left < right - x, y - top < bottom - y) {
            (true, true) => 0,
            (false, true) => 1,
            (false, false) => 2,
            (true, false) => 3,
        };
        if self.corners & (1 << corner) == 0 {
            return true;
        }
        let n = 0.5f64.ln()
            / (1.
                - (1. - std::f64::consts::FRAC_1_SQRT_2) * f64::from(self.radius).min(reach)
                    / reach)
                .ln();
        (1. - dx / reach).powf(n) + (1. - dy / reach).powf(n) <= 1.
    }

    pub(crate) fn rounded(self) -> bool {
        self.radius > 0.0
    }

    pub(crate) fn shape(self, area: Area, scale: f32) -> Option<Shape> {
        (self.radius > 0.0 || self.outline).then_some(Shape {
            area,
            radius: self.radius * scale,
            outline: if self.outline { OUTLINE } else { 0.0 },
            profile: if self.corners == ALL || self.corners == 0 {
                0.
            } else {
                2. + f32::from(self.corners)
            },
        })
    }

    pub(super) fn sampled(self, rect: Rect, mut changed: impl Iterator<Item = Rect>) -> bool {
        if self.see_through.is_none() {
            return false;
        }
        let corners = self.frame.intersect(rect).inset(SAMPLE_MARGIN);
        changed.any(|changed| {
            let changed = changed.grow(1);
            [corners.x0, corners.x1].into_iter().any(|x| {
                [corners.y0.midpoint(corners.y1), corners.y1]
                    .into_iter()
                    .any(|y| changed.contains(f64::from(x), f64::from(y)))
            })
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
        let (base_blur, base_offset, base_alpha) =
            if self.focused { FOCUSED_SHADOW } else { SHADOW };
        let lift = self.lift;
        let blur = base_blur + (LIFTED_SHADOW.0 - base_blur) * lift;
        let offset = base_offset + (LIFTED_SHADOW.1 - base_offset) * lift;
        let alpha = base_alpha + (LIFTED_SHADOW.2 - base_alpha) * lift;
        let scale = motion.smaller_scale();
        self.shadow.then(|| ShadowDraw {
            frame: motion.apply(Area::of(self.frame)),
            radius: self.radius * scale,
            blur: blur * scale,
            offset: offset * scale,
            alpha: alpha * motion.opacity,
        })
    }
}

pub(crate) fn placed_shape(shape: Shape, origin: (f32, f32), scale: f32) -> Shape {
    Shape {
        area: shape.area.translate(-origin.0, -origin.1).scale(scale),
        radius: shape.radius * scale,
        outline: shape.outline * scale,
        profile: shape.profile,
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
