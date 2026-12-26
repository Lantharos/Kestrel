use wayland_server::protocol::wl_output::Transform;

use crate::rect::Rect;

pub(crate) fn swaps_axes(transform: Transform) -> bool {
    matches!(
        transform,
        Transform::_90 | Transform::_270 | Transform::Flipped90 | Transform::Flipped270
    )
}

pub(crate) fn inverse(transform: Transform) -> Transform {
    match transform {
        Transform::_90 => Transform::_270,
        Transform::_270 => Transform::_90,
        other => other,
    }
}

pub(crate) fn bottom_up(transform: Transform) -> Transform {
    match transform {
        Transform::_90 => Transform::Flipped90,
        Transform::_180 => Transform::Flipped,
        Transform::_270 => Transform::Flipped270,
        Transform::Flipped => Transform::_180,
        Transform::Flipped90 => Transform::_90,
        Transform::Flipped180 => Transform::Normal,
        Transform::Flipped270 => Transform::_270,
        _ => Transform::Flipped180,
    }
}

pub(crate) fn oriented<T>(transform: Transform, (width, height): (T, T)) -> (T, T) {
    if swaps_axes(transform) {
        (height, width)
    } else {
        (width, height)
    }
}

pub(crate) fn map_point(
    transform: Transform,
    (x, y): (f64, f64),
    (width, height): (f64, f64),
) -> (f64, f64) {
    match transform {
        Transform::_90 => (y, width - x),
        Transform::_180 => (width - x, height - y),
        Transform::_270 => (height - y, x),
        Transform::Flipped => (width - x, y),
        Transform::Flipped90 => (y, x),
        Transform::Flipped180 => (x, height - y),
        Transform::Flipped270 => (height - y, width - x),
        _ => (x, y),
    }
}

pub(crate) fn map_rect(transform: Transform, rect: Rect, (width, height): (i32, i32)) -> Rect {
    let corner = |x: i32, y: i32| {
        let (x, y) = map_point(
            transform,
            (f64::from(x), f64::from(y)),
            (f64::from(width), f64::from(height)),
        );
        (x as i32, y as i32)
    };
    let (ax, ay) = corner(rect.x0, rect.y0);
    let (bx, by) = corner(rect.x1, rect.y1);
    Rect::new(
        ax.min(bx),
        ay.min(by),
        ax.abs_diff(bx) as i32,
        ay.abs_diff(by) as i32,
    )
}

pub(crate) fn from_wire(value: u32) -> Transform {
    Transform::try_from(value).unwrap_or(Transform::Normal)
}
