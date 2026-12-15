use crate::rect::Rect;

#[derive(Clone, Copy)]
pub(crate) struct Space {
    pub(crate) scale: i32,
    pub(crate) density: i32,
}

impl Space {
    pub(crate) fn uniform(scale: i32) -> Self {
        Self {
            scale,
            density: scale,
        }
    }

    pub(crate) fn upscaled(scale: i32) -> Self {
        Self { scale, density: 1 }
    }

    pub(crate) fn x11_rect(self, rect: Rect) -> Rect {
        Rect::new(
            rect.x0 * self.scale,
            rect.y0 * self.scale,
            rect.width() * self.density,
            rect.height() * self.density,
        )
    }

    pub(crate) fn logical_rect(self, rect: Rect) -> Rect {
        let (width, height) = self.logical_size((rect.width(), rect.height()));
        Rect::new(
            rect.x0.div_euclid(self.scale),
            rect.y0.div_euclid(self.scale),
            width,
            height,
        )
    }

    pub(crate) fn logical_size(self, (width, height): (i32, i32)) -> (i32, i32) {
        (div_up(width, self.density), div_up(height, self.density))
    }
}

fn div_up(length: i32, divisor: i32) -> i32 {
    (length + divisor - 1).div_euclid(divisor)
}
