use std::time::{Duration, Instant};

use wayland_server::backend::ObjectId;

use crate::rect::Rect;
use crate::settings::Animations;
use crate::state::State;

const RECENT: Duration = Duration::from_millis(350);
const STEADY: Duration = Duration::from_secs(3);
const RETURN: Duration = Duration::from_secs(2);
const REPLACE: Duration = Duration::from_secs(1);
const MIN_FRAMES: u8 = 6;
const PAGE_EDGE: i32 = 8;

struct Player {
    region: Rect,
    since: Instant,
    last: Instant,
}

struct Rival {
    region: Rect,
    since: Instant,
    last: Instant,
    frames: u8,
}

#[derive(Default)]
pub(super) struct Playback {
    player: Option<Player>,
    rival: Option<Rival>,
    covered: bool,
    returned: Option<Instant>,
}

fn within(inner: Rect, outer: Rect) -> bool {
    inner.intersect(outer) == inner
}

fn plausible(region: Rect, window: Rect) -> bool {
    let (width, height) = (region.width(), region.height());
    let page = region.y1 >= window.y1 - PAGE_EDGE && width >= window.width() * 9 / 10;
    width >= 240
        && height >= 135
        && !page
        && region.area() >= window.area() / 16
        && (0.4..=2.6).contains(&(width as f32 / height as f32))
}

impl Playback {
    fn remembered(&self) -> bool {
        self.player
            .as_ref()
            .is_some_and(|player| player.last.duration_since(player.since) >= STEADY)
            && !self.covered
    }

    fn observe(&mut self, region: Rect, window: Rect, now: Instant) {
        if let Some(player) = &mut self.player {
            if region == player.region {
                if now.duration_since(player.last) >= RECENT {
                    player.since = now;
                }
                player.last = now;
                self.covered = false;
                self.rival = None;
                return;
            }
            self.covered |= within(player.region, region)
                && region.x0 < player.region.x0
                && region.y1 >= window.y1 - PAGE_EDGE
                && self
                    .returned
                    .is_none_or(|returned| now.duration_since(returned) >= RETURN);
        }
        let remembered = self.remembered();
        if let Some(rival) = &mut self.rival
            && rival.region == region
            && now.duration_since(rival.last) < RECENT
        {
            rival.last = now;
            rival.frames = rival.frames.saturating_add(1);
            if rival.frames >= MIN_FRAMES
                && (!remembered || now.duration_since(rival.since) >= REPLACE)
            {
                self.player = Some(Player {
                    region,
                    since: now,
                    last: now,
                });
                self.rival = None;
                self.covered = false;
            }
        } else if plausible(region, window) {
            self.rival = Some(Rival {
                region,
                since: now,
                last: now,
                frames: 1,
            });
        }
    }

    pub(super) fn player(&self, window: Rect) -> Option<Rect> {
        let player = self.player.as_ref()?;
        ((self.remembered() || player.last.elapsed() < RECENT) && within(player.region, window))
            .then(|| player.region.translate(-window.x0, -window.y0))
    }

    pub(super) fn returned(&mut self) {
        let now = Instant::now();
        self.returned = Some(now);
        if let Some(player) = &mut self.player {
            player.last = now;
        }
    }
}

impl State {
    pub(crate) fn watch_playback(&mut self, id: &ObjectId) {
        if self.animations != Animations::Full {
            return;
        }
        let Some(surface) = self.surfaces.get(id) else {
            return;
        };
        let (mut root, mut at) = (id, (0, 0));
        while let Some(subsurface) = self
            .surfaces
            .get(root)
            .and_then(|surface| surface.subsurface.as_ref())
        {
            at.0 += subsurface.position.0;
            at.1 += subsurface.position.1;
            root = &subsurface.parent;
        }
        let Some(window) = self.windows.window_mut(root) else {
            return;
        };
        let Some(geometry) = window.geometry else {
            return;
        };
        if !window.activated || window.game || window.fullscreen {
            return;
        }
        let now = Instant::now();
        for region in &surface.damage {
            window
                .playback
                .observe(region.translate(at.0, at.1), geometry, now);
        }
    }
}
