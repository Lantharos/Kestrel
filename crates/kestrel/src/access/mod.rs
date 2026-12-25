mod clicks;
mod focus;
mod growth;
mod shake;
mod zoom;

use std::time::Instant;

use kestrel_protocols::access::server::kestrel_access_v1::KestrelAccessV1;
use xkbcommon::xkb::keysyms::KEY_Control_L;

use crate::Error;
use crate::rect::Rect;
use crate::scene::{Element, Motion};
use crate::seat::Cursor;
use crate::settings::Access as Settings;
use crate::state::State;
use crate::timer::Timer;
use growth::Growth;
use shake::Shake;
use zoom::Zoom;

pub(crate) use zoom::View;

const LARGEST_ZOOMED_SCALE_120: u32 = 4 * 120;

pub(crate) struct Access {
    pub(crate) settings: Settings,
    clicks: clicks::Clicks,
    growth: Growth,
    focus: focus::Focus,
    shake: Shake,
    zoom: Zoom,
    shown: Option<View>,
    timer: Timer,
    tap: bool,
    pub(crate) listeners: Vec<KestrelAccessV1>,
}

impl Access {
    pub(crate) fn new(settings: Settings) -> Result<Self, Error> {
        Ok(Self {
            zoom: Zoom::new(settings.magnifier),
            settings,
            growth: Growth::default(),
            clicks: clicks::Clicks::default(),
            focus: focus::Focus::default(),
            shake: Shake::default(),
            shown: None,
            timer: Timer::new()?,
            tap: false,
            listeners: Vec::new(),
        })
    }

    pub(crate) fn fd(&self) -> std::os::fd::BorrowedFd<'_> {
        self.timer.fd()
    }
}

impl State {
    pub(crate) fn pointer_growth(&self) -> f64 {
        self.access.growth.value()
    }

    pub(crate) fn pointer_scaled(&self) -> bool {
        self.access.growth.value() != 1.0 || self.access.shown.is_some()
    }

    pub(crate) fn zoom(&self) -> Option<View> {
        self.access.shown
    }

    pub(crate) fn zoom_factor(&self) -> f64 {
        self.access.shown.map_or(1.0, |view| view.factor)
    }

    pub(crate) fn zoomed_scale_120(&self, scale_120: u32) -> u32 {
        let magnifier = self.access.zoom.settings;
        if !magnifier.enabled {
            return scale_120;
        }
        ((f64::from(scale_120) * magnifier.factor).round() as u32)
            .min(LARGEST_ZOOMED_SCALE_120)
            .max(scale_120)
    }

    pub(crate) fn access_settings_changed(&mut self) {
        let settings = self.settings.access();
        let before = std::mem::replace(&mut self.access.settings, settings);
        if before.clicks != settings.clicks {
            self.reset_clicks();
        }
        if !settings.shake_pointer {
            self.access.shake.reset();
        }
        if !settings.shake_pointer && !settings.locate_pointer {
            self.access.growth.reset();
            self.rearm_access();
            self.cursor_moved = true;
        }
        if before.magnifier != settings.magnifier {
            self.follow_magnifier();
        }
    }

    pub(crate) fn follow_magnifier(&mut self) {
        let scales_before = self.access.zoom.settings;
        let stage = self.layout_bounds();
        let pointer = self.seat.position;
        self.access.zoom.follow(
            self.access.settings.magnifier,
            stage,
            pointer,
            Instant::now(),
        );
        let after = self.access.zoom.settings;
        self.access.focus.follow(after.enabled, &self.poller);
        if (scales_before.enabled, scales_before.factor) != (after.enabled, after.factor) {
            self.surface_scales_changed();
        }
        self.show_zoom();
    }

    pub(crate) fn beneath_zoom(&self, output: Rect, position: (f64, f64)) -> (f64, f64) {
        self.zoom()
            .map_or(position, |view| view.beneath(output, position))
    }

    pub(crate) fn zoom_follows(&mut self, position: (f64, f64)) {
        if self.access.zoom.pointer_moved(position, Instant::now()) {
            self.show_zoom();
        }
    }

    pub(crate) fn access_pointer_moved(&mut self, time: u32, from: (f64, f64)) {
        if !self.access.settings.shake_pointer {
            return;
        }
        let shown = !matches!(self.seat.cursor, Cursor::Hidden);
        if self.seat.buttons > 0 || self.pointer_constrained() || !shown {
            self.access.shake.reset();
            return;
        }
        let (x, y) = self.seat.position;
        if self
            .access
            .shake
            .feed(u64::from(time) * 1000, x - from.0, y - from.1)
        {
            self.grow_pointer();
        }
    }

    pub(crate) fn access_key(&mut self, key: u32, pressed: bool) {
        if !self.access.settings.locate_pointer {
            return;
        }
        let control = self.shortcuts.symbols.as_ref().is_some_and(|symbols| {
            symbols.symbols(key, self.seat.modifiers[3])[0].raw() == KEY_Control_L
        });
        if pressed {
            self.access.tap = control && self.seat.pressed.is_empty();
        } else if std::mem::take(&mut self.access.tap) && control {
            self.grow_pointer();
        }
    }

    pub(crate) fn access_button(&mut self) {
        self.access.tap = false;
    }

    pub(crate) fn caret_moved(&mut self, (x, y): (f64, f64)) {
        if self.access.shown.is_some() {
            self.access.zoom.scroll_to((x, y), Instant::now());
            self.show_zoom();
        }
    }

    pub(crate) fn access_timer_fired(&mut self) {
        self.access.timer.fired();
        self.advance_click();
        let now = Instant::now();
        self.access
            .growth
            .release(now, !self.access.settings.animations);
        self.access.zoom.rested(now);
        self.show_zoom();
        self.cursor_moved = true;
    }

    pub(crate) fn access_animating(&self) -> bool {
        self.access.growth.animating() || self.access.zoom.animating()
    }

    pub(crate) fn step_access(&mut self) {
        if self.access_animating() {
            let now = Instant::now();
            self.access.growth.step(now);
            self.access.zoom.step(now);
            self.cursor_moved = true;
            self.damaged = true;
        }
        self.show_zoom();
    }

    pub(crate) fn grow_with_pointer(&self, elements: &mut [Element]) {
        let growth = self.pointer_growth() as f32;
        if growth == 1.0 {
            return;
        }
        let origin = (
            self.seat.position.0.floor() as f32,
            self.seat.position.1.floor() as f32,
        );
        for element in elements {
            element.motion = Motion {
                scale: (growth, growth),
                origin,
                ..Motion::default()
            };
        }
    }

    fn grow_pointer(&mut self) {
        let size = self.cursor_theme.size();
        self.access
            .growth
            .enlarge(size, Instant::now(), !self.access.settings.animations);
        self.rearm_access();
        self.cursor_moved = true;
        self.damaged = true;
    }

    fn show_zoom(&mut self) {
        self.rearm_access();
        let view = self.access.zoom.view();
        if view == self.access.shown {
            return;
        }
        self.access.shown = view;
        for output in &mut self.outputs {
            output.damage_all();
        }
        self.cursor_moved = true;
        self.damaged = true;
    }

    fn rearm_access(&mut self) {
        let deadline = [
            self.access.clicks.deadline(),
            self.access.growth.deadline(),
            self.access.zoom.deadline(),
        ]
        .into_iter()
        .flatten()
        .min();
        self.access.timer.arm(deadline);
    }
}
