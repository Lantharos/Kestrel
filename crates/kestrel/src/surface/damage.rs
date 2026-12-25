use crate::rect::Rect;
use crate::surface::ViewportSource;

const MOST_RECTS: usize = 128;
const TOLERANCE: f64 = 1e-6;
pub(crate) const EVERYWHERE: Rect = Rect {
    x0: 0,
    y0: 0,
    x1: i32::MAX / 4,
    y1: i32::MAX / 4,
};

pub(crate) fn add(damage: &mut Vec<Rect>, rect: Rect) {
    if damage.len() < MOST_RECTS {
        damage.push(rect);
    } else if let Some(last) = damage.last_mut() {
        *last = last.union(rect);
    }
}

pub(super) struct Mapping {
    scale: f64,
    source: (f64, f64),
    stretch: (f64, f64),
    buffer: Rect,
    surface: Rect,
}

fn outward([x0, y0, x1, y1]: [f64; 4]) -> Rect {
    Rect {
        x0: (x0 + TOLERANCE).floor() as i32,
        y0: (y0 + TOLERANCE).floor() as i32,
        x1: (x1 - TOLERANCE).ceil() as i32,
        y1: (y1 - TOLERANCE).ceil() as i32,
    }
}

impl Mapping {
    pub(super) fn new(
        buffer: (u32, u32),
        scale: i32,
        source: Option<ViewportSource>,
        destination: Option<(i32, i32)>,
    ) -> Self {
        let scale = f64::from(scale);
        let source = source.unwrap_or(ViewportSource {
            x: 0.0,
            y: 0.0,
            width: f64::from(buffer.0) / scale,
            height: f64::from(buffer.1) / scale,
        });
        let shown = destination.map_or((source.width, source.height), |(width, height)| {
            (f64::from(width), f64::from(height))
        });
        Self {
            scale,
            source: (source.x, source.y),
            stretch: (shown.0 / source.width, shown.1 / source.height),
            buffer: Rect::new(0, 0, buffer.0 as i32, buffer.1 as i32),
            surface: outward([0.0, 0.0, shown.0, shown.1]),
        }
    }

    pub(super) fn whole(&self) -> Rect {
        self.surface
    }

    pub(super) fn to_surface(&self, rect: Rect) -> Rect {
        let rect = rect.intersect(self.buffer);
        let x = |value| (f64::from(value) / self.scale - self.source.0) * self.stretch.0;
        let y = |value| (f64::from(value) / self.scale - self.source.1) * self.stretch.1;
        outward([x(rect.x0), y(rect.y0), x(rect.x1), y(rect.y1)]).intersect(self.surface)
    }

    pub(super) fn to_buffer(&self, rect: Rect) -> Rect {
        let rect = rect.intersect(self.surface);
        let x = |value| (f64::from(value) / self.stretch.0 + self.source.0) * self.scale;
        let y = |value| (f64::from(value) / self.stretch.1 + self.source.1) * self.scale;
        outward([x(rect.x0), y(rect.y0), x(rect.x1), y(rect.y1)]).intersect(self.buffer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fractional_scales_keep_whole_pixels() {
        let mapping = Mapping::new((1200, 900), 1, None, Some((800, 600)));
        assert_eq!(
            mapping.to_surface(Rect::new(15, 30, 150, 3)),
            Rect::new(10, 20, 100, 2)
        );
        assert_eq!(
            mapping.to_surface(Rect::new(16, 31, 1, 1)),
            Rect::new(10, 20, 2, 2)
        );
        assert_eq!(
            mapping.to_buffer(Rect::new(1, 1, 1, 1)),
            Rect::new(1, 1, 2, 2)
        );
    }

    #[test]
    fn crops_shift_and_clip_damage() {
        let source = ViewportSource {
            x: 10.0,
            y: 20.0,
            width: 100.0,
            height: 50.0,
        };
        let mapping = Mapping::new((400, 400), 2, Some(source), Some((200, 100)));
        assert_eq!(
            mapping.to_surface(Rect::new(20, 40, 20, 20)),
            Rect::new(0, 0, 20, 20)
        );
        assert!(mapping.to_surface(Rect::new(0, 0, 20, 20)).is_empty());
        assert_eq!(
            mapping.to_buffer(Rect::new(0, 0, 200, 100)),
            Rect::new(20, 40, 200, 100)
        );
    }
}
