mod global;
mod scale;

use wayland_protocols::wp::presentation_time::server::wp_presentation_feedback::WpPresentationFeedback;
use wayland_server::DisplayHandle;
use wayland_server::backend::GlobalId;
use wayland_server::protocol::wl_output::WlOutput;

pub(crate) use global::VERSION;
pub(crate) use scale::default_scale;

use crate::Error;
use crate::backend::OutputInfo;
use crate::rect::Rect;
use crate::render::Renderer;
use crate::state::State;

pub(crate) struct Output {
    pub(crate) info: OutputInfo,
    pub(crate) origin: (i32, i32),
    pub(crate) size: (i32, i32),
    pub(crate) scale: f64,
    pub(crate) view: u32,
    pub(crate) global: GlobalId,
    pub(crate) resources: Vec<WlOutput>,
    pub(crate) usable: Rect,
    pub(crate) damage: Vec<Rect>,
    pub(crate) wallpaper_changed: bool,
    pub(crate) presenting: Vec<WpPresentationFeedback>,
}

impl Output {
    pub(crate) fn new(
        info: OutputInfo,
        origin: (i32, i32),
        display: &DisplayHandle,
        renderer: &mut Renderer,
    ) -> Result<Self, Error> {
        let view = renderer.create_view(info.fourcc, &info.formats, info.mode)?;
        let global = display.create_global::<State, WlOutput, u32>(VERSION, info.key);
        let mut output = Self {
            info,
            origin,
            size: (0, 0),
            scale: 1.0,
            view,
            global,
            resources: Vec::new(),
            usable: Rect::default(),
            damage: Vec::new(),
            wallpaper_changed: true,
            presenting: Vec::new(),
        };
        output.apply_scale();
        output.usable = output.rect();
        output.damage_all();
        Ok(output)
    }

    pub(crate) fn key(&self) -> u32 {
        self.info.key
    }

    pub(crate) fn scale_120(&self) -> u32 {
        self.info.scale_120
    }

    pub(crate) fn physical(&self) -> (i32, i32) {
        (self.info.mode.0 as i32, self.info.mode.1 as i32)
    }

    fn apply_scale(&mut self) {
        let scale_120 = self.info.scale_120.max(1);
        self.scale = f64::from(scale_120) / 120.0;
        let logical = |length: u32| ((length * 120 + scale_120 / 2) / scale_120).max(1) as i32;
        self.size = (logical(self.info.mode.0), logical(self.info.mode.1));
    }

    pub(crate) fn rect(&self) -> Rect {
        Rect::new(self.origin.0, self.origin.1, self.size.0, self.size.1)
    }

    pub(crate) fn integer_scale(&self) -> i32 {
        self.scale.ceil() as i32
    }

    pub(crate) fn to_physical(&self, rect: Rect) -> Rect {
        let scale = self.scale;
        let rect = rect.translate(-self.origin.0, -self.origin.1);
        let x0 = (f64::from(rect.x0) * scale).floor() as i32 - 1;
        let y0 = (f64::from(rect.y0) * scale).floor() as i32 - 1;
        let x1 = (f64::from(rect.x1) * scale).ceil() as i32 + 1;
        let y1 = (f64::from(rect.y1) * scale).ceil() as i32 + 1;
        Rect::new(x0, y0, x1 - x0, y1 - y0)
    }

    pub(crate) fn damage_all(&mut self) {
        self.damage = vec![self.rect()];
        self.wallpaper_changed = true;
    }
}

impl State {
    pub(crate) fn output(&self, key: u32) -> Option<&Output> {
        self.outputs.iter().find(|output| output.key() == key)
    }

    pub(crate) fn output_mut(&mut self, key: u32) -> Option<&mut Output> {
        self.outputs.iter_mut().find(|output| output.key() == key)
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
            .map(|output| {
                let overlap = rect.intersect(output.rect());
                (
                    output,
                    i64::from(overlap.width()) * i64::from(overlap.height()),
                )
            })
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
        let origin = (self.layout_bounds().x1, 0);
        let output = Output::new(info, origin, &self.display, &mut self.renderer)?;
        self.outputs.push(output);
        self.layout_changed();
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
        let output = &mut self.outputs[index];
        if output.info.mode != info.mode {
            self.renderer.resize_view(output.view, info.mode)?;
        }
        output.info = info;
        output.apply_scale();
        output.damage_all();
        output.describe_all();
        self.layout_changed();
        Ok(())
    }

    pub(crate) fn remove_output(&mut self, key: u32) -> Result<(), Error> {
        let Some(index) = self.outputs.iter().position(|output| output.key() == key) else {
            return Ok(());
        };
        let output = self.outputs.remove(index);
        for feedback in output.presenting {
            feedback.discarded();
        }
        self.display.remove_global::<State>(output.global);
        self.renderer.destroy_view(output.view)?;
        for surface in self.surfaces.values_mut() {
            surface.outputs.retain(|&entered| entered != key);
        }
        self.close_layers_on(key);
        self.layout_changed();
        Ok(())
    }

    fn layout_changed(&mut self) {
        let mut x = 0;
        for output in &mut self.outputs {
            if output.origin != (x, 0) {
                output.origin = (x, 0);
                output.damage_all();
            }
            x += output.size.0;
        }
        let bounds = self.layout_bounds();
        if !bounds.is_empty() && !bounds.contains(self.seat.position.0, self.seat.position.1) {
            self.seat.position = (
                f64::from(bounds.x0 + bounds.width() / 2),
                f64::from(bounds.y0 + bounds.height() / 2),
            );
        }
        self.surface_scales_changed();
        self.cursor_moved = true;
        self.arrange();
        self.fit_windows();
        self.damaged = true;
    }
}
