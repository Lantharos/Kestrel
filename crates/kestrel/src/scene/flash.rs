use std::time::{Duration, Instant};

use wayland_server::backend::ObjectId;

use crate::Error;
use crate::rect::Rect;
use crate::render::TextureId;
use crate::render::texture::{ClientFormat, ShmUpload};
use crate::scene::{Element, Look, Motion};
use crate::settings::BellFlash;
use crate::state::State;
use crate::windows::Window;

const STEP: Duration = Duration::from_millis(50);
const QUIETEST_GAP: Duration = Duration::from_millis(500);
const SINGLE_WITHIN: Duration = Duration::from_millis(3000);
const DARKEST: f32 = 192.0 / 255.0;
const BLACK: [u8; 4] = [0, 0, 0, 255];

#[derive(Default)]
pub(crate) struct Flash {
    texture: Option<TextureId>,
    shown: Option<Shown>,
    last: Option<Instant>,
}

struct Shown {
    window: Option<ObjectId>,
    started: Instant,
    steps: u32,
}

impl Shown {
    fn opacity(&self, now: Instant) -> Option<f32> {
        let elapsed =
            now.saturating_duration_since(self.started).as_secs_f32() / STEP.as_secs_f32();
        let step = elapsed.floor() as u32;
        if step >= self.steps {
            return None;
        }
        let progress = elapsed.fract();
        let eased = if step.is_multiple_of(2) {
            progress
        } else {
            1.0 - progress
        };
        Some(eased * eased * DARKEST)
    }
}

impl Flash {
    pub(crate) fn flashing(&self, now: Instant) -> bool {
        self.shown
            .as_ref()
            .is_some_and(|shown| shown.opacity(now).is_some())
    }

    pub(crate) fn advance(&mut self, now: Instant) {
        if self
            .shown
            .as_ref()
            .is_some_and(|shown| shown.opacity(now).is_none())
        {
            self.shown = None;
        }
    }

    fn start(&mut self, window: Option<ObjectId>, now: Instant) {
        let since = self.last.map(|last| now.saturating_duration_since(last));
        if since.is_some_and(|since| since < QUIETEST_GAP) {
            return;
        }
        self.last = Some(now);
        let flashes = if since.is_some_and(|since| since < SINGLE_WITHIN) {
            1
        } else {
            2
        };
        self.shown = Some(Shown {
            window,
            started: now,
            steps: flashes + 1,
        });
    }
}

impl State {
    pub(crate) fn flash_for_bell(&mut self, window: Option<ObjectId>) {
        let window = match self.settings.bell_flash() {
            None => return,
            Some(BellFlash::Screen) => None,
            Some(BellFlash::Window) => window,
        };
        self.flash.start(window, Instant::now());
        self.damaged = true;
    }

    pub(super) fn prepare_flash(&mut self) -> Result<(), Error> {
        if self.flash.shown.is_none() || self.flash.texture.is_some() {
            return Ok(());
        }
        let format = ClientFormat::from_fourcc(u32::from_le_bytes(*b"AR24"))
            .expect("ARGB8888 is a client format");
        let texture = self.renderer.create_shm_texture((1, 1), format)?;
        self.renderer.begin()?;
        self.renderer.upload(
            texture,
            &ShmUpload {
                pixels: &BLACK,
                stride: 4,
                damage: &[Rect::new(0, 0, 1, 1)],
            },
        )?;
        self.flash.texture = Some(texture);
        Ok(())
    }

    pub(super) fn window_flash(&self, window: &Window, frame: Rect) -> Option<Element> {
        let shown = self.flash.shown.as_ref()?;
        (shown.window.as_ref() == Some(&window.surface)).then_some(())?;
        let look = self.window_look(window, frame);
        self.flash_element(frame, look.radius, look.corners)
    }

    pub(super) fn screen_flash(&self) -> Option<Element> {
        let shown = self.flash.shown.as_ref()?;
        if shown.window.is_some() {
            return None;
        }
        let screen = self
            .outputs
            .iter()
            .map(|output| output.rect())
            .reduce(|all, rect| all.union(rect))?;
        self.flash_element(screen, 0.0, 0)
    }

    fn flash_element(&self, rect: Rect, radius: f32, corners: u8) -> Option<Element> {
        let texture = self.flash.texture?;
        let opacity = self.flash.shown.as_ref()?.opacity(self.motions.now?)?;
        Some(Element {
            surface: ObjectId::null(),
            window: None,
            rect,
            texture,
            source: [0.0, 0.0, 1.0, 1.0],
            input: false,
            crop_offset: (0, 0),
            glass: None,
            look: Some(Look {
                frame: rect,
                radius,
                corners,
                outline: false,
                shadow: false,
                focused: false,
                lift: 0.0,
                see_through: None,
            }),
            shadow: false,
            lane: None,
            motion: Motion {
                opacity,
                ..Motion::default()
            },
            copy: None,
            board: false,
            edge: None,
            piece: 0,
            shaped: None,
            dim: 0.0,
        })
    }
}
