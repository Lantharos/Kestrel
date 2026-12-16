use crate::rect::Rect;

const INSIDE: f64 = 1.0 / 256.0;
const ACROSS: f64 = 1e-6;

pub(crate) fn travel(displays: &[Rect], from: (f64, f64), to: (f64, f64)) -> Option<(f64, f64)> {
    let mut on = *displays
        .iter()
        .find(|rect| rect.contains(from.0, from.1))
        .or(displays.first())?;
    let mut start = clamp_into(on, from);
    for _ in 0..displays.len() {
        if on.contains(to.0, to.1) {
            return Some(to);
        }
        let exit = leave(on, start, to);
        let across = (
            exit.0 + (to.0 - start.0).signum() * ACROSS,
            exit.1 + (to.1 - start.1).signum() * ACROSS,
        );
        let Some(&next) = displays
            .iter()
            .find(|rect| **rect != on && rect.contains(across.0, across.1))
        else {
            break;
        };
        start = across;
        on = next;
    }
    Some(clamp_into(on, to))
}

fn leave(rect: Rect, from: (f64, f64), to: (f64, f64)) -> (f64, f64) {
    let delta = (to.0 - from.0, to.1 - from.1);
    let until = |position: f64, step: f64, low: i32, high: i32| {
        if step > 0.0 {
            (f64::from(high) - position) / step
        } else if step < 0.0 {
            (f64::from(low) - position) / step
        } else {
            f64::INFINITY
        }
    };
    let t = until(from.0, delta.0, rect.x0, rect.x1)
        .min(until(from.1, delta.1, rect.y0, rect.y1))
        .clamp(0.0, 1.0);
    let exit = (from.0 + delta.0 * t, from.1 + delta.1 * t);
    (
        exit.0.clamp(f64::from(rect.x0), f64::from(rect.x1)),
        exit.1.clamp(f64::from(rect.y0), f64::from(rect.y1)),
    )
}

fn clamp_into(rect: Rect, (x, y): (f64, f64)) -> (f64, f64) {
    (
        x.clamp(f64::from(rect.x0), f64::from(rect.x1) - INSIDE),
        y.clamp(f64::from(rect.y0), f64::from(rect.y1) - INSIDE),
    )
}

#[cfg(test)]
mod tests {
    use super::travel;
    use crate::rect::Rect;

    const DISPLAYS: [Rect; 2] = [
        Rect {
            x0: 0,
            y0: 0,
            x1: 1920,
            y1: 1080,
        },
        Rect {
            x0: 1920,
            y0: 0,
            x1: 3200,
            y1: 800,
        },
    ];

    #[test]
    fn a_diagonal_move_crosses_where_it_meets_the_shared_edge() {
        assert_eq!(
            travel(&DISPLAYS, (1900.0, 700.0), (2000.0, 900.0)),
            Some((2000.0, 800.0 - 1.0 / 256.0))
        );
    }

    #[test]
    fn a_diagonal_move_that_misses_the_shared_edge_stays() {
        assert_eq!(
            travel(&DISPLAYS, (1900.0, 1000.0), (2000.0, 700.0)),
            Some((1920.0 - 1.0 / 256.0, 700.0))
        );
    }
}
