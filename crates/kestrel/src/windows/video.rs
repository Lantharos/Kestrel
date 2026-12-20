use crate::rect::Rect;
use std::time::{Duration, Instant};

const RECENT: Duration = Duration::from_millis(350);
const MIN_FRAMES: u8 = 6;

#[derive(Default)]
pub(super) struct Playback {
    region: Rect,
    last: Option<Instant>,
    frames: u8,
}

impl Playback {
    pub(super) fn observe(&mut self, damage: &[Rect], size: (i32, i32)) {
        let [region] = damage else { return };
        let (width, height) = (region.width(), region.height());
        if width < 240
            || height < 135
            || width >= size.0
            || height >= size.1
            || i64::from(width) * i64::from(height) < i64::from(size.0) * i64::from(size.1) / 8
            || !(1.25..=2.5).contains(&(width as f32 / height as f32))
        {
            return;
        }
        let now = Instant::now();
        if *region == self.region
            && self
                .last
                .is_some_and(|last| now.duration_since(last) < RECENT)
        {
            self.frames = self.frames.saturating_add(1);
        } else {
            self.region = *region;
            self.frames = 1;
        }
        self.last = Some(now);
    }

    pub(super) fn player(&self, geometry: Rect) -> Option<Rect> {
        (self.frames >= MIN_FRAMES
            && self.last?.elapsed() < RECENT
            && self.region.intersect(geometry) == self.region)
            .then(|| self.region.translate(-geometry.x0, -geometry.y0))
    }
}
