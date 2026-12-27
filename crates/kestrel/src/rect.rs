#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Rect {
    pub(crate) x0: i32,
    pub(crate) y0: i32,
    pub(crate) x1: i32,
    pub(crate) y1: i32,
}

impl Rect {
    pub(crate) fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            x0: x,
            y0: y,
            x1: x.saturating_add(width),
            y1: y.saturating_add(height),
        }
    }

    pub(crate) fn is_empty(self) -> bool {
        self.x1 <= self.x0 || self.y1 <= self.y0
    }

    pub(crate) fn width(self) -> i32 {
        (self.x1 - self.x0).max(0)
    }

    pub(crate) fn height(self) -> i32 {
        (self.y1 - self.y0).max(0)
    }

    pub(crate) fn contains(self, x: f64, y: f64) -> bool {
        x >= f64::from(self.x0)
            && x < f64::from(self.x1)
            && y >= f64::from(self.y0)
            && y < f64::from(self.y1)
    }

    pub(crate) fn union(self, other: Self) -> Self {
        if self.is_empty() {
            return other;
        }
        if other.is_empty() {
            return self;
        }
        Self {
            x0: self.x0.min(other.x0),
            y0: self.y0.min(other.y0),
            x1: self.x1.max(other.x1),
            y1: self.y1.max(other.y1),
        }
    }

    pub(crate) fn intersect(self, other: Self) -> Self {
        Self {
            x0: self.x0.max(other.x0),
            y0: self.y0.max(other.y0),
            x1: self.x1.min(other.x1),
            y1: self.y1.min(other.y1),
        }
    }

    pub(crate) fn inset(self, by: i32) -> Self {
        Self {
            x0: self.x0 + by,
            y0: self.y0 + by,
            x1: self.x1 - by,
            y1: self.y1 - by,
        }
    }

    pub(crate) fn area(self) -> i64 {
        i64::from(self.width()) * i64::from(self.height())
    }

    pub(crate) fn translate(self, dx: i32, dy: i32) -> Self {
        Self {
            x0: self.x0 + dx,
            y0: self.y0 + dy,
            x1: self.x1 + dx,
            y1: self.y1 + dy,
        }
    }

    pub(crate) fn scale_down(self, divisor: i32) -> Self {
        Self {
            x0: self.x0.div_euclid(divisor),
            y0: self.y0.div_euclid(divisor),
            x1: (self.x1 + divisor - 1).div_euclid(divisor),
            y1: (self.y1 + divisor - 1).div_euclid(divisor),
        }
    }

    pub(crate) fn scale_up(self, factor: i32) -> Self {
        Self {
            x0: self.x0 * factor,
            y0: self.y0 * factor,
            x1: self.x1 * factor,
            y1: self.y1 * factor,
        }
    }

    pub(crate) fn subtract(self, cut: Self) -> Vec<Self> {
        let overlap = self.intersect(cut);
        if overlap.is_empty() {
            return vec![self];
        }
        let pieces = [
            Self {
                y1: overlap.y0,
                ..self
            },
            Self {
                y0: overlap.y1,
                ..self
            },
            Self {
                x1: overlap.x0,
                y0: overlap.y0,
                y1: overlap.y1,
                ..self
            },
            Self {
                x0: overlap.x1,
                y0: overlap.y0,
                y1: overlap.y1,
                ..self
            },
        ];
        pieces
            .into_iter()
            .filter(|piece| !piece.is_empty())
            .collect()
    }

    pub(crate) fn grow(self, by: i32) -> Self {
        Self {
            x0: self.x0 - by,
            y0: self.y0 - by,
            x1: self.x1 + by,
            y1: self.y1 + by,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Area {
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) width: f32,
    pub(crate) height: f32,
}

impl Area {
    pub(crate) fn rotated_bounds(self, [c, s]: [f32; 2]) -> Rect {
        if s == 0. {
            return self.bounds();
        }
        let width = self.width * c.abs() + self.height * s.abs();
        let height = self.height * c.abs() + self.width * s.abs();
        Self {
            x: self.x + (self.width - width) * 0.5,
            y: self.y + (self.height - height) * 0.5,
            width,
            height,
        }
        .bounds()
    }
    pub(crate) fn of(rect: Rect) -> Self {
        Self {
            x: rect.x0 as f32,
            y: rect.y0 as f32,
            width: rect.width() as f32,
            height: rect.height() as f32,
        }
    }

    pub(crate) fn bounds(self) -> Rect {
        let x0 = self.x.floor() as i32;
        let y0 = self.y.floor() as i32;
        let x1 = (self.x + self.width).ceil() as i32;
        let y1 = (self.y + self.height).ceil() as i32;
        Rect::new(x0, y0, x1 - x0, y1 - y0)
    }

    pub(crate) fn nearest(self) -> Rect {
        Rect {
            x0: self.x.round() as i32,
            y0: self.y.round() as i32,
            x1: (self.x + self.width).round() as i32,
            y1: (self.y + self.height).round() as i32,
        }
    }

    pub(crate) fn inside(self) -> Rect {
        Rect {
            x0: self.x.ceil() as i32,
            y0: self.y.ceil() as i32,
            x1: (self.x + self.width).floor() as i32,
            y1: (self.y + self.height).floor() as i32,
        }
    }

    pub(crate) fn grow(self, by: f32) -> Self {
        Self {
            x: self.x - by,
            y: self.y - by,
            width: self.width + by * 2.0,
            height: self.height + by * 2.0,
        }
    }

    pub(crate) fn translate(self, dx: f32, dy: f32) -> Self {
        Self {
            x: self.x + dx,
            y: self.y + dy,
            ..self
        }
    }

    pub(crate) fn scale(self, factor: f32) -> Self {
        Self {
            x: self.x * factor,
            y: self.y * factor,
            width: self.width * factor,
            height: self.height * factor,
        }
    }

    pub(crate) fn array(self) -> [f32; 4] {
        [self.x, self.y, self.width, self.height]
    }
}
