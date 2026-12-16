use crate::backend::tablet::{Axes, ToolKind};
use crate::output::Output;
use crate::seat::touch::on_output;
use crate::settings::write_tablet_output;
use crate::state::State;

use super::Tablet;

const BISECTIONS: u32 = 24;

enum Area<'a> {
    Output(&'a Output),
    Layout,
}

impl State {
    pub(super) fn tool_position(
        &self,
        device: u64,
        kind: ToolKind,
        axes: &Axes,
    ) -> Option<(f64, f64)> {
        let tablet = self.tablets.tablet(device)?;
        if tablet.settings.relative || matches!(kind, ToolKind::Mouse | ToolKind::Lens) {
            return self.moved_by(axes.delta);
        }
        let area = self.area_of(tablet)?;
        let (width, height) = match area {
            Area::Output(output) => (output.rect().width(), output.rect().height()),
            Area::Layout => {
                let bounds = self.layout_bounds();
                (bounds.width(), bounds.height())
            }
        };
        let (x, y) = kept_in_aspect(tablet, axes.position, f64::from(width) / f64::from(height));
        Some(match area {
            Area::Output(output) => on_output(output, (x, y)),
            Area::Layout => {
                let bounds = self.layout_bounds();
                (
                    f64::from(bounds.x0) + x * f64::from(bounds.width()),
                    f64::from(bounds.y0) + y * f64::from(bounds.height()),
                )
            }
        })
    }

    fn area_of(&self, tablet: &Tablet) -> Option<Area<'_>> {
        if self.outputs.is_empty() {
            return None;
        }
        let chosen = tablet
            .settings
            .output
            .as_ref()
            .and_then(|[make, model, serial]| {
                self.outputs.iter().find(|output| {
                    &output.info.make == make
                        && &output.info.model == model
                        && &output.info.serial == serial
                })
            });
        Some(match chosen {
            Some(output) => Area::Output(output),
            None if tablet.info.screen => Area::Output(self.built_in_output()?),
            None => Area::Layout,
        })
    }

    fn moved_by(&self, (dx, dy): (f64, f64)) -> Option<(f64, f64)> {
        let bounds = self.layout_bounds();
        if bounds.is_empty() {
            return None;
        }
        let (x, y) = self.seat.position;
        Some((
            (x + dx).clamp(f64::from(bounds.x0), f64::from(bounds.x1) - 1.0 / 256.0),
            (y + dy).clamp(f64::from(bounds.y0), f64::from(bounds.y1) - 1.0 / 256.0),
        ))
    }

    pub(super) fn switch_monitor(&mut self, id: u64) {
        let Some(device) = self
            .tablets
            .near(self.tablets.routed(id))
            .map(|near| near.device)
        else {
            return;
        };
        let Some(next) = self.next_tablet_output(device) else {
            return;
        };
        if let Some(tablet) = self
            .tablets
            .tablets
            .iter_mut()
            .find(|tablet| tablet.device == device)
        {
            tablet.settings.output = next.clone();
            write_tablet_output(tablet.id(), next);
        }
    }

    fn next_tablet_output(&self, device: u64) -> Option<Option<[String; 3]>> {
        let tablet = self.tablets.tablet(device)?;
        let names: Vec<[String; 3]> = self
            .outputs
            .iter()
            .map(|output| {
                [
                    output.info.make.clone(),
                    output.info.model.clone(),
                    output.info.serial.clone(),
                ]
            })
            .collect();
        let current = tablet
            .settings
            .output
            .as_ref()
            .and_then(|current| names.iter().position(|name| name == current));
        Some(match current {
            Some(index) => names.get(index + 1).cloned(),
            None => names.first().cloned(),
        })
    }
}

fn kept_in_aspect(tablet: &Tablet, (x, y): (f64, f64), output_ratio: f64) -> (f64, f64) {
    let Some((width, height)) = tablet.info.size_mm.filter(|_| tablet.settings.keep_aspect) else {
        return (x, y);
    };
    let ratio = (width / height) / output_ratio;
    let (x, y) = if ratio > 1.0 {
        (x * ratio, y)
    } else {
        (x, y / ratio)
    };
    (x.clamp(0.0, 1.0), y.clamp(0.0, 1.0))
}

pub(super) fn curved(pressure: f64, [x1, y1, x2, y2]: [f64; 4]) -> f64 {
    let bezier = |t: f64, a: f64, b: f64| {
        let rest = 1.0 - t;
        3.0 * rest * rest * t * a + 3.0 * rest * t * t * b + t * t * t
    };
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..BISECTIONS {
        let middle = (low + high) / 2.0;
        if bezier(middle, x1, x2) < pressure {
            low = middle;
        } else {
            high = middle;
        }
    }
    bezier((low + high) / 2.0, y1, y2).clamp(0.0, 1.0)
}
