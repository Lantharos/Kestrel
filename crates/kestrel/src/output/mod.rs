mod arrange;
mod crossing;
mod global;
mod handoff;
mod homes;
pub(crate) use handoff::Handoff;
pub(crate) use homes::{Home, Shown};
mod layout;
mod relight;
pub(crate) use relight::Relight;
mod orientation;
mod scale;
mod transform;
mod xdg;

use std::time::Duration;

use wayland_protocols::wp::presentation_time::server::wp_presentation_feedback::WpPresentationFeedback;
use wayland_protocols::xdg::xdg_output::zv1::server::zxdg_output_v1::ZxdgOutputV1;
use wayland_server::DisplayHandle;
use wayland_server::backend::GlobalId;
use wayland_server::protocol::wl_output::{Transform, WlOutput};

pub(crate) use crossing::travel;
pub(crate) use global::{VERSION, Withdrawn};
pub(crate) use layout::{Layouts, Placement, Saved, identity, monitor_set};
pub(crate) use orientation::Orientation;
pub(crate) use scale::default_scale;
pub(crate) use transform::{bottom_up, from_wire, inverse, map_point, map_rect, oriented};
pub(crate) use xdg::create_global as create_xdg_global;

use crate::Error;
use crate::backend::OutputInfo;
use crate::event_loop::Pace;
use crate::rect::Rect;
use crate::render::Renderer;
use crate::scene::Lifted;
use crate::state::State;

pub(crate) struct Output {
    pub(crate) info: OutputInfo,
    pub(crate) origin: (i32, i32),
    pub(crate) size: (i32, i32),
    pub(crate) scale: f64,
    pub(crate) view: u32,
    pub(crate) global: GlobalId,
    pub(crate) resources: Vec<WlOutput>,
    pub(crate) logical: Vec<ZxdgOutputV1>,
    pub(crate) usable: Rect,
    pub(crate) damage: Vec<Rect>,
    pub(crate) settled: bool,
    pub(crate) presenting: Vec<WpPresentationFeedback>,
    pub(crate) transform: Transform,
    pub(crate) placed: Transform,
    pub(crate) adaptive_sync: bool,
    pub(crate) custom_mode: bool,
    pub(crate) lifted: Vec<Lifted>,
    pub(crate) recolored: bool,
    pub(crate) starved: bool,
    pub(crate) wallpaper_changed: bool,
    pub(crate) refreshed: Duration,
    pub(crate) pace: Pace,
    default_scale_120: u32,
}

impl Output {
    pub(crate) fn new(
        info: OutputInfo,
        origin: (i32, i32),
        display: &DisplayHandle,
        renderer: &mut Renderer,
    ) -> Result<Self, Error> {
        let view = renderer.create_view(info.fourcc, &info.formats, info.mode)?;
        let default_scale_120 = info.scale_120;
        let global = display.create_global::<State, WlOutput, u32>(VERSION, info.key);
        let mut output = Self {
            info,
            origin,
            size: (0, 0),
            scale: 1.0,
            view,
            global,
            resources: Vec::new(),
            logical: Vec::new(),
            usable: Rect::default(),
            damage: Vec::new(),
            settled: false,
            presenting: Vec::new(),
            transform: Transform::Normal,
            placed: Transform::Normal,
            adaptive_sync: true,
            custom_mode: false,
            lifted: Vec::new(),
            recolored: false,
            starved: false,
            wallpaper_changed: true,
            refreshed: Duration::ZERO,
            pace: Pace::default(),
            default_scale_120,
        };
        output.apply_scale();
        output.usable = output.rect();
        output.damage_all();
        Ok(output)
    }

    pub(crate) fn key(&self) -> u32 {
        self.info.key
    }

    pub(crate) fn refresh_interval(&self) -> Duration {
        Duration::from_secs(1000) / self.info.refresh.max(1)
    }

    pub(crate) fn next_refresh(&self, now: Duration) -> Duration {
        let interval = self.refresh_interval();
        let passed = now.saturating_sub(self.refreshed).as_nanos() / interval.as_nanos();
        self.refreshed + interval * (passed as u32 + 1)
    }

    pub(crate) fn scale_120(&self) -> u32 {
        self.info.scale_120
    }

    pub(crate) fn physical(&self) -> (i32, i32) {
        (self.info.mode.0 as i32, self.info.mode.1 as i32)
    }

    pub(crate) fn upright(&self) -> (i32, i32) {
        oriented(self.transform, self.physical())
    }

    fn apply_scale(&mut self) {
        let scale_120 = self.info.scale_120.max(1);
        self.scale = f64::from(scale_120) / 120.0;
        let logical = |length: u32| ((length * 120 + scale_120 / 2) / scale_120).max(1) as i32;
        let (width, height) = oriented(self.transform, self.info.mode);
        self.size = (logical(width), logical(height));
    }

    pub(crate) fn rect(&self) -> Rect {
        Rect::new(self.origin.0, self.origin.1, self.size.0, self.size.1)
    }

    pub(crate) fn integer_scale(&self) -> i32 {
        self.scale.ceil() as i32
    }

    pub(crate) fn to_logical(&self, rect: Rect) -> Rect {
        let scale = self.scale;
        let logical = Rect {
            x0: (f64::from(rect.x0) / scale).floor() as i32,
            y0: (f64::from(rect.y0) / scale).floor() as i32,
            x1: (f64::from(rect.x1) / scale).ceil() as i32,
            y1: (f64::from(rect.y1) / scale).ceil() as i32,
        };
        logical.translate(self.origin.0, self.origin.1)
    }

    pub(crate) fn to_physical(&self, rect: Rect) -> Rect {
        let scale = self.scale;
        let rect = rect.translate(-self.origin.0, -self.origin.1);
        let physical = Rect {
            x0: (f64::from(rect.x0) * scale).floor() as i32,
            y0: (f64::from(rect.y0) * scale).floor() as i32,
            x1: (f64::from(rect.x1) * scale).ceil() as i32,
            y1: (f64::from(rect.y1) * scale).ceil() as i32,
        };
        if scale.fract() == 0.0 {
            physical
        } else {
            physical.grow(1)
        }
    }

    pub(crate) fn damage_all(&mut self) {
        self.damage = vec![self.rect()];
    }
}

impl State {
    pub(crate) fn output(&self, key: u32) -> Option<&Output> {
        self.outputs.iter().find(|output| output.key() == key)
    }

    pub(crate) fn output_mut(&mut self, key: u32) -> Option<&mut Output> {
        self.outputs.iter_mut().find(|output| output.key() == key)
    }

    pub(crate) fn main_output(&self) -> Option<&Output> {
        self.layouts
            .primary
            .and_then(|key| self.output(key))
            .or_else(|| self.outputs.iter().find(|output| output.built_in()))
            .or(self.outputs.first())
    }

    pub(crate) fn output_at(&self, (x, y): (f64, f64)) -> Option<&Output> {
        self.outputs
            .iter()
            .find(|output| output.rect().contains(x, y))
            .or(self.outputs.first())
    }

    pub(crate) fn output_for(&self, rect: Rect) -> Option<&Output> {
        self.outputs
            .iter()
            .map(|output| (output, rect.intersect(output.rect()).area()))
            .filter(|&(_, area)| area > 0)
            .max_by_key(|&(_, area)| area)
            .map(|(output, _)| output)
            .or_else(|| self.output_at(self.seat.position))
    }

    pub(crate) fn pointer_output_rects(&self) -> (Rect, Rect) {
        self.output_at(self.seat.position)
            .map_or_else(Default::default, |output| (output.rect(), output.usable))
    }

    pub(crate) fn output_rects_for(&self, rect: Rect) -> (Rect, Rect) {
        self.output_for(rect)
            .map_or_else(Default::default, |output| (output.rect(), output.usable))
    }

    pub(crate) fn layout_bounds(&self) -> Rect {
        self.outputs
            .iter()
            .map(Output::rect)
            .reduce(Rect::union)
            .unwrap_or_default()
    }

    pub(crate) fn add_output(&mut self, info: OutputInfo) -> Result<(), Error> {
        self.disabled_outputs
            .retain(|disabled| disabled.key != info.key);
        let origin = (self.layout_bounds().x1, 0);
        let output = Output::new(info, origin, &self.display, &mut self.renderer)?;
        let key = output.key();
        self.color.output_added(key, output.info.colord.clone());
        self.outputs.push(output);
        self.handoff.add_output(key);
        self.layout_changed();
        self.wake_monitors(Some(key));
        Ok(())
    }

    pub(crate) fn change_output(&mut self, info: OutputInfo) -> Result<(), Error> {
        let Some(index) = self
            .outputs
            .iter()
            .position(|output| output.key() == info.key)
        else {
            return self.add_output(info);
        };
        self.color.output_changed(info.key);
        let output = &mut self.outputs[index];
        output.default_scale_120 = info.scale_120;
        output.info = info;
        output.apply_scale();
        output.damage_all();
        output.describe_all(self.xwayland.scale);
        self.layout_changed();
        Ok(())
    }

    pub(crate) fn disable_output(&mut self, info: OutputInfo) -> Result<(), Error> {
        let key = info.key;
        if !info.unusable() {
            self.forget_refusals();
        }
        self.disabled_outputs.push(info);
        self.drop_output(key)
    }

    pub(crate) fn remove_output(&mut self, key: u32) -> Result<(), Error> {
        let before = self.disabled_outputs.len();
        self.disabled_outputs.retain(|disabled| disabled.key != key);
        if self.disabled_outputs.len() != before {
            self.displays_changed();
        } else {
            self.forget_refusals();
        }
        self.drop_output(key)
    }

    pub(crate) fn retry_displays(&mut self) {
        if self.outputs.is_empty() {
            self.forget_refusals();
            self.layout_changed();
        }
    }

    fn forget_refusals(&mut self) {
        let shown = self.outputs.iter_mut().map(|output| &mut output.info);
        for info in shown.chain(&mut self.disabled_outputs) {
            info.refused.clear();
        }
    }

    fn drop_output(&mut self, key: u32) -> Result<(), Error> {
        let Some(index) = self.outputs.iter().position(|output| output.key() == key) else {
            return Ok(());
        };
        self.relight.forget(key);
        self.handoff.remove_output(key);
        let output = self.outputs.remove(index);
        if let Some(profile) = &mut self.health.profile {
            profile.removed(key);
        }
        self.health.stop_waiting(key);
        self.color.output_removed(key);
        self.scanned_off(key);
        for feedback in output.presenting {
            feedback.discarded();
        }
        self.withdraw_output(output.global);
        self.visuals.windows.drop_display(&mut self.renderer, key);
        for surface in self.surfaces.values_mut() {
            surface.outputs.retain(|&entered| entered != key);
        }
        self.clear_layers_from(key);
        self.stop_captures(&crate::capture::Source::Output(key));
        self.layout_changed();
        self.renderer.destroy_view(output.view)
    }
}
