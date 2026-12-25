use wayland_server::protocol::wl_output::Transform;

use crate::output::{inverse, map_rect, oriented};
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
    transform: Transform,
    laid: (i32, i32),
    upright: (i32, i32),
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
        transform: Transform,
        scale: i32,
        source: Option<ViewportSource>,
        destination: Option<(i32, i32)>,
    ) -> Self {
        let scale = f64::from(scale);
        let laid = (buffer.0 as i32, buffer.1 as i32);
        let upright = oriented(transform, laid);
        let source = source.unwrap_or(ViewportSource {
            x: 0.0,
            y: 0.0,
            width: f64::from(upright.0) / scale,
            height: f64::from(upright.1) / scale,
        });
        let shown = destination.map_or((source.width, source.height), |(width, height)| {
            (f64::from(width), f64::from(height))
        });
        Self {
            scale,
            source: (source.x, source.y),
            stretch: (shown.0 / source.width, shown.1 / source.height),
            transform,
            laid,
            upright,
            surface: outward([0.0, 0.0, shown.0, shown.1]),
        }
    }

    pub(super) fn whole(&self) -> Rect {
        self.surface
    }

    pub(super) fn to_surface(&self, rect: Rect) -> Rect {
        let rect = rect.intersect(Rect::new(0, 0, self.laid.0, self.laid.1));
        if rect.is_empty() {
            return rect;
        }
        let rect = map_rect(inverse(self.transform), rect, self.laid);
        let x = |value| (f64::from(value) / self.scale - self.source.0) * self.stretch.0;
        let y = |value| (f64::from(value) / self.scale - self.source.1) * self.stretch.1;
        outward([x(rect.x0), y(rect.y0), x(rect.x1), y(rect.y1)]).intersect(self.surface)
    }

    pub(super) fn to_buffer(&self, rect: Rect) -> Rect {
        let rect = rect.intersect(self.surface);
        let x = |value| (f64::from(value) / self.stretch.0 + self.source.0) * self.scale;
        let y = |value| (f64::from(value) / self.stretch.1 + self.source.1) * self.scale;
        let upright = outward([x(rect.x0), y(rect.y0), x(rect.x1), y(rect.y1)])
            .intersect(Rect::new(0, 0, self.upright.0, self.upright.1));
        if upright.is_empty() {
            upright
        } else {
            map_rect(self.transform, upright, self.upright)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fractional_scales_keep_whole_pixels() {
        let mapping = Mapping::new((1200, 900), Transform::Normal, 1, None, Some((800, 600)));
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
        let mapping = Mapping::new(
            (400, 400),
            Transform::Normal,
            2,
            Some(source),
            Some((200, 100)),
        );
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

    #[test]
    fn turned_buffers_are_damaged_where_they_show() {
        let mapping = Mapping::new((200, 100), Transform::_90, 1, None, None);
        let shown = mapping.to_surface(Rect::new(0, 0, 20, 10));
        assert_eq!(mapping.to_buffer(shown), Rect::new(0, 0, 20, 10));
        assert_eq!((shown.width(), shown.height()), (10, 20));
        assert_eq!(mapping.whole(), Rect::new(0, 0, 100, 200));
    }
}
