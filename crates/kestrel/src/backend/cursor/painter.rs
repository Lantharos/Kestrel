use crate::Error;
use crate::scene::CursorImage;
use crate::state::State;

const LIMIT: (u32, u32) = (512, 512);

#[derive(Clone, Copy, PartialEq)]
struct Painted {
    shape: u32,
    nominal: u32,
    serial: u32,
    frame: usize,
}

#[derive(Default)]
pub(crate) struct CursorPainter {
    painted: Option<Option<Painted>>,
}

impl CursorPainter {
    pub(crate) fn painting(&self) -> bool {
        self.painted.is_some()
    }

    pub(crate) fn paint(
        &mut self,
        state: &mut State,
        shape: Option<u32>,
        moved: bool,
    ) -> Result<(), Error> {
        let growth = state.pointer_growth();
        let scale = state.largest_scale() * state.zoom_factor() * growth;
        let serial = state.cursor_theme.serial();
        let theme_size = f64::from(state.cursor_theme.size());
        let wanted = shape.and_then(|shape| {
            let nominal = state.cursor_theme.nominal(shape, scale, LIMIT)?;
            Some(Painted {
                shape,
                nominal,
                serial,
                frame: state.cursor_frame(shape, scale, LIMIT),
            })
        });
        if self.painted != Some(wanted) {
            self.painted = Some(wanted);
            let image = wanted.and_then(|painted| {
                let Painted { shape, frame, .. } = painted;
                let picture = state.cursor_theme.picture(shape, scale, LIMIT, frame)?;
                Some(CursorImage {
                    size: picture.size,
                    hotspot: picture.hotspot,
                    pixels: picture.pixels,
                })
            });
            state.set_software_cursor(image)?;
        }
        if let Some(painted) = wanted {
            state.size_software_cursor(theme_size * growth / f64::from(painted.nominal));
        }
        state.damaged |= moved && state.software_cursor.is_some();
        Ok(())
    }

    pub(crate) fn stop(&mut self, state: &mut State) -> Result<bool, Error> {
        if self.painted.take().is_none() {
            return Ok(false);
        }
        state.set_software_cursor(None)?;
        Ok(true)
    }
}
