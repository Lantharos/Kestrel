use std::collections::HashMap;
use std::os::fd::BorrowedFd;
use std::time::{Duration, Instant};

use wayland_server::backend::ObjectId;

use crate::Error;
use crate::render::{Blend, TextureId};
use crate::state::State;
use crate::timer::Timer;

const LONE: Duration = Duration::from_millis(500);
const PAUSE: Duration = Duration::from_millis(120);
const SETTLE: Duration = Duration::from_millis(900);
const FRAME: Duration = Duration::from_millis(34);
const FOLLOW: f32 = 0.5;
const RELEASE: f32 = 3.0;
const EASE: f32 = 0.25;
const AT_ONCE: Blend = Blend {
    toward: 1.0,
    release: 1.0,
};

type Place = ([f32; 3], i32);

pub(crate) struct Tones {
    timer: Timer,
    bars: HashMap<ObjectId, Tone>,
}

struct Tone {
    shown: TextureId,
    spare: TextureId,
    place: Option<Place>,
    changed: Instant,
    stepped: Instant,
    phase: Phase,
    fresh: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Resting,
    Following,
    Settling,
}

impl Tones {
    pub(crate) fn new() -> Result<Self, Error> {
        Ok(Self {
            timer: Timer::new()?,
            bars: HashMap::new(),
        })
    }

    pub(crate) fn fd(&self) -> BorrowedFd<'_> {
        self.timer.fd()
    }

    pub(crate) fn settling(&self) -> bool {
        self.bars.values().any(|tone| tone.phase == Phase::Settling)
    }

    pub(crate) fn fresh(&self, window: &ObjectId) -> bool {
        self.bars.get(window).is_some_and(|tone| tone.fresh)
    }

    pub(crate) fn forget_pictures(&mut self) {
        self.bars.clear();
    }

    pub(super) fn shown(&self, window: &ObjectId) -> Option<TextureId> {
        self.bars.get(window).map(|tone| tone.shown)
    }
}

impl Tone {
    fn blend(&mut self, place: Place, damaged: bool, now: Instant) -> Option<Blend> {
        let still = now.saturating_duration_since(self.changed);
        let passed = now.saturating_duration_since(self.stepped);
        let first = self.place.is_none();
        let blend = if damaged || self.place != Some(place) {
            self.place = Some(place);
            self.changed = now;
            if first || still >= LONE {
                self.phase = Phase::Resting;
                AT_ONCE
            } else {
                self.phase = Phase::Following;
                Blend {
                    toward: eased(passed, FOLLOW),
                    release: eased(passed, RELEASE),
                }
            }
        } else if self.phase == Phase::Resting || still < PAUSE {
            return None;
        } else if still < PAUSE + SETTLE {
            self.phase = Phase::Settling;
            let toward = eased(passed.min(FRAME), EASE);
            Blend {
                toward,
                release: toward,
            }
        } else {
            self.phase = Phase::Resting;
            AT_ONCE
        };
        self.stepped = now;
        Some(blend)
    }
}

fn eased(passed: Duration, time: f32) -> f32 {
    1.0 - (-passed.as_secs_f32() / time).exp()
}

impl State {
    pub(crate) fn prepare_tones(&mut self) -> Result<(), Error> {
        let bars: Vec<(ObjectId, i32)> = self
            .windows
            .stack
            .iter()
            .filter(|window| window.mapped && window.bar.is_some() && window.bar_height() > 0)
            .map(|window| (window.surface.clone(), window.committed_size.0))
            .collect();
        let textures = &mut self.renderer.textures;
        self.tones.bars.retain(|id, tone| {
            let kept = bars.iter().any(|(bar, _)| bar == id);
            if !kept {
                textures.remove(tone.shown);
                textures.remove(tone.spare);
            }
            kept
        });
        for (id, width) in bars {
            self.step_tone(&id, width, Instant::now())?;
        }
        let follows = self
            .tones
            .bars
            .values()
            .filter(|tone| tone.phase == Phase::Following)
            .map(|tone| tone.changed + PAUSE)
            .min();
        self.tones.timer.arm(follows);
        Ok(())
    }

    fn step_tone(&mut self, id: &ObjectId, width: i32, now: Instant) -> Result<(), Error> {
        if !self.tones.bars.contains_key(id) {
            self.renderer.begin()?;
            let tone = Tone {
                shown: self.renderer.create_tone()?,
                spare: self.renderer.create_tone()?,
                place: None,
                changed: now,
                stepped: now,
                phase: Phase::Resting,
                fresh: false,
            };
            self.tones.bars.insert(id.clone(), tone);
        }
        let edge = self
            .windows
            .window(id)
            .and_then(|window| self.titlebar_edge(window, width));
        let tone = self.tones.bars.get_mut(id).expect("inserted above");
        tone.fresh = false;
        let (Some(edge), Some(surface)) = (edge, self.surfaces.get(id)) else {
            return Ok(());
        };
        let damaged = surface
            .damage
            .iter()
            .any(|rect| rect.y0 <= edge.row && rect.y1 > edge.row);
        let Some(blend) = tone.blend((edge.uv, edge.row), damaged, now) else {
            return Ok(());
        };
        self.renderer.begin()?;
        self.renderer.step_tone(edge, tone.spare, blend);
        std::mem::swap(&mut tone.shown, &mut tone.spare);
        tone.fresh = true;
        Ok(())
    }

    pub(crate) fn tones_followed(&mut self) {
        self.tones.timer.fired();
        self.damaged = true;
    }
}
