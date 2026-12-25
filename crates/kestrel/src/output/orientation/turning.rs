use std::f32::consts::FRAC_PI_2;
use std::time::Instant;

use wayland_server::protocol::wl_output::Transform;

use crate::Error;
use crate::motion::curve;
use crate::output::oriented;
use crate::render::{Picture, Spin, TextureId, Wallpaper};
use crate::scene::CLEAR;
use crate::settings::Animations;
use crate::state::State;

const QUICK_SECONDS: f32 = 0.167;
const STANDARD_SECONDS: f32 = 0.25;

pub(super) struct Turning {
    output: u32,
    picture: TextureId,
    size: (f32, f32),
    from: f32,
    started: Instant,
    reduced: bool,
}

fn quarters(transform: Transform) -> i32 {
    match transform {
        Transform::_90 => 1,
        Transform::_180 => 2,
        Transform::_270 => 3,
        _ => 0,
    }
}

fn pixels((width, height): (u32, u32)) -> (f32, f32) {
    (width as f32, height as f32)
}

fn cover(area: (f32, f32), content: (f32, f32)) -> f32 {
    (area.0 / content.0).max(area.1 / content.1)
}

impl State {
    pub(super) fn start_turning(&mut self, to: Transform) -> Result<(), Error> {
        let Some(output) = self.outputs.iter().find(|output| output.built_in()) else {
            return Ok(());
        };
        let from = output.transform;
        if from == to {
            return Ok(());
        }
        let (key, view) = (output.key(), output.view);
        let size = pixels(oriented(from, output.info.mode));
        self.pacing.drawing();
        self.renderer.begin()?;
        let mut items = self.items_for(output, true);
        let wallpaper = self.wallpaper_for(output);
        let changed = output.wallpaper_changed;
        self.renderer.stage_lenses(&mut items)?;
        let wallpaper = Wallpaper {
            items: &wallpaper,
            changed,
            frosting: self.scene.frosting,
        };
        let frozen = self.renderer.freeze(view, &items, &wallpaper, CLEAR)?;
        let (fence, _) = self.renderer.submit()?;
        self.track_frame(fence)?;
        if let Some(output) = self.output_mut(key) {
            output.wallpaper_changed = false;
        }
        let Some(picture) = frozen else {
            return Ok(());
        };
        self.finish_turning()?;
        let turned = (quarters(to) - quarters(from)).rem_euclid(4);
        let turned = if turned > 2 { turned - 4 } else { turned };
        self.orientation.turning = Some(Turning {
            output: key,
            picture,
            size,
            from: turned as f32 * FRAC_PI_2,
            started: Instant::now(),
            reduced: self.animations == Animations::Reduced,
        });
        Ok(())
    }

    pub(crate) fn turning(&self) -> Option<u32> {
        self.orientation
            .turning
            .as_ref()
            .map(|turning| turning.output)
    }

    pub(crate) fn spin_for(&self, key: u32) -> Option<Spin> {
        let turning = self
            .orientation
            .turning
            .as_ref()
            .filter(|turning| turning.output == key)?;
        let output = self.output(key)?;
        let seconds = turning.started.elapsed().as_secs_f32();
        let screen = pixels(oriented(output.transform, output.info.mode));
        let physical = |(width, height): (f32, f32)| oriented(output.transform, (width, height));
        if turning.reduced {
            return Some(Spin {
                angle: 0.0,
                layer: physical(screen),
                scale: 1.0,
                picture: Some(Picture {
                    texture: turning.picture,
                    angle: turning.from,
                    size: physical(turning.size),
                    opacity: 1.0 - curve::fade(seconds, STANDARD_SECONDS),
                }),
            });
        }
        let progress = curve::smooth(seconds);
        let layer = (
            turning.size.0 + (screen.0 - turning.size.0) * progress,
            turning.size.1 + (screen.1 - turning.size.1) * progress,
        );
        let fill = cover(layer, turning.size);
        let angle = turning.from * (1.0 - progress);
        Some(Spin {
            angle,
            layer: physical(layer),
            scale: cover(layer, screen),
            picture: Some(Picture {
                texture: turning.picture,
                angle,
                size: physical((turning.size.0 * fill, turning.size.1 * fill)),
                opacity: 1.0 - curve::fade(seconds - QUICK_SECONDS, QUICK_SECONDS),
            }),
        })
    }

    pub(crate) fn finish_turning(&mut self) -> Result<(), Error> {
        let Some(turning) = self.orientation.turning.take() else {
            return Ok(());
        };
        self.renderer.textures.remove(turning.picture);
        if let Some(output) = self.output(turning.output) {
            self.renderer.settle_view(output.view)?;
        }
        if let Some(output) = self.output_mut(turning.output) {
            output.damage_all();
        }
        self.damaged = true;
        Ok(())
    }

    pub(crate) fn turning_finished(&self) -> bool {
        self.orientation.turning.as_ref().is_some_and(|turning| {
            let seconds = turning.started.elapsed().as_secs_f32();
            if turning.reduced {
                seconds >= STANDARD_SECONDS
            } else {
                curve::settled(curve::smooth(seconds)) && seconds >= 2.0 * QUICK_SECONDS
            }
        })
    }
}
