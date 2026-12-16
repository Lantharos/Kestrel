use std::time::{Duration, Instant};

use xkbcommon::xkb::keysyms::{
    KEY_KP_Add, KEY_KP_Begin, KEY_KP_Delete, KEY_KP_Divide, KEY_KP_Down, KEY_KP_End, KEY_KP_Home,
    KEY_KP_Insert, KEY_KP_Left, KEY_KP_Multiply, KEY_KP_Page_Down, KEY_KP_Page_Up, KEY_KP_Right,
    KEY_KP_Subtract, KEY_KP_Up,
};

use crate::backend::Event;
use crate::seat::Motion;
use crate::settings::KeyboardAccess;

const BTN_LEFT: u32 = 0x110;
const BTN_RIGHT: u32 = 0x111;
const BTN_MIDDLE: u32 = 0x112;
const INTERVAL: Duration = Duration::from_millis(100);
const CURVE: f64 = 1.05;

#[derive(Default)]
pub(super) struct MouseKeys {
    button: u32,
    held: Vec<u32>,
    first_motion: Option<Instant>,
    last_motion: Option<Instant>,
    direction: (i32, i32),
    pub(super) next_move: Option<Instant>,
}

const DIRECTIONS: [(u32, (i32, i32)); 8] = [
    (KEY_KP_Home, (-1, -1)),
    (KEY_KP_Up, (0, -1)),
    (KEY_KP_Page_Up, (1, -1)),
    (KEY_KP_Left, (-1, 0)),
    (KEY_KP_Right, (1, 0)),
    (KEY_KP_End, (-1, 1)),
    (KEY_KP_Down, (0, 1)),
    (KEY_KP_Page_Down, (1, 1)),
];
const BUTTON_KEYS: [u32; 7] = [
    KEY_KP_Divide,
    KEY_KP_Multiply,
    KEY_KP_Subtract,
    KEY_KP_Begin,
    KEY_KP_Insert,
    KEY_KP_Delete,
    KEY_KP_Add,
];

fn direction(sym: u32) -> Option<(i32, i32)> {
    DIRECTIONS
        .iter()
        .find(|(key, _)| *key == sym)
        .map(|&(_, direction)| direction)
}

pub(super) fn handles(sym: u32) -> bool {
    BUTTON_KEYS.contains(&sym) || direction(sym).is_some()
}

impl MouseKeys {
    pub(super) fn press(
        &mut self,
        sym: u32,
        time: u32,
        now: Instant,
        settings: &KeyboardAccess,
        events: &mut Vec<Event>,
    ) {
        self.stop();
        if self.button == 0 {
            self.button = BTN_LEFT;
        }
        if sym == KEY_KP_Divide {
            self.button = BTN_LEFT;
        } else if sym == KEY_KP_Multiply {
            self.button = BTN_MIDDLE;
        } else if sym == KEY_KP_Subtract {
            self.button = BTN_RIGHT;
        } else if sym == KEY_KP_Begin {
            self.click(time, events);
        } else if sym == KEY_KP_Insert {
            self.set_button(time, true, events);
        } else if sym == KEY_KP_Delete {
            self.set_button(time, false, events);
        } else if sym == KEY_KP_Add {
            self.click(time, events);
            self.click(time, events);
        } else if let Some(direction) = direction(sym) {
            self.direction = direction;
            self.step(time, now, settings, events);
        }
    }

    pub(super) fn stop(&mut self) {
        self.first_motion = None;
        self.last_motion = None;
        self.next_move = None;
    }

    pub(super) fn release_all(&mut self, time: u32, events: &mut Vec<Event>) {
        self.stop();
        for button in std::mem::take(&mut self.held) {
            events.push(Event::PointerButton {
                time,
                button,
                pressed: false,
            });
            events.push(Event::PointerFrame);
        }
    }

    pub(super) fn step(
        &mut self,
        time: u32,
        now: Instant,
        settings: &KeyboardAccess,
        events: &mut Vec<Event>,
    ) {
        let first = self.first_motion.is_none();
        let speed = self.speed(now, settings);
        self.next_move = Some(if first {
            now + Duration::from_millis(u64::from(settings.mouse_init_delay))
        } else {
            now + INTERVAL
        });
        let along = |direction: i32| {
            let moved = f64::from(direction) * speed;
            if direction < 0 {
                moved.floor()
            } else {
                moved.ceil()
            }
        };
        let delta = (along(self.direction.0), along(self.direction.1));
        if delta == (0.0, 0.0) {
            return;
        }
        events.push(Event::PointerRelative {
            time,
            motion: Motion {
                delta,
                raw: delta,
                micros: u64::from(time) * 1000,
            },
        });
        events.push(Event::PointerFrame);
    }

    fn speed(&mut self, now: Instant, settings: &KeyboardAccess) -> f64 {
        let Some(first) = self.first_motion else {
            let first = now + Duration::from_millis(u64::from(settings.mouse_init_delay));
            self.first_motion = Some(first);
            self.last_motion = Some(first);
            return 1.0;
        };
        let last = self.last_motion.unwrap_or(first);
        let since_first = now.saturating_duration_since(first).as_secs_f64() * 1000.0;
        let delta = now.saturating_duration_since(last).as_secs_f64();
        self.last_motion = Some(now);
        let max_speed = f64::from(settings.mouse_max_speed);
        let accel = f64::from(settings.mouse_accel_time);
        if since_first < accel {
            max_speed / accel.powf(CURVE) * since_first.powf(CURVE) * delta
        } else {
            max_speed * delta
        }
    }

    fn click(&mut self, time: u32, events: &mut Vec<Event>) {
        self.set_button(time, true, events);
        self.set_button(time, false, events);
    }

    fn set_button(&mut self, time: u32, pressed: bool, events: &mut Vec<Event>) {
        let button = self.button;
        if self.held.contains(&button) == pressed {
            return;
        }
        if pressed {
            self.held.push(button);
        } else {
            self.held.retain(|&held| held != button);
        }
        events.push(Event::PointerButton {
            time,
            button,
            pressed,
        });
        events.push(Event::PointerFrame);
    }
}
