use crate::Error;
use crate::scene::CursorImage;
use crate::state::State;

use super::Theme;

const LIMIT: (u32, u32) = (512, 512);

pub(crate) struct CursorPainter {
    theme: Theme,
    painted: Option<Option<(u32, u32)>>,
}

impl CursorPainter {
    pub(crate) fn new() -> Self {
        Self {
            theme: Theme::load(),
            painted: None,
        }
    }

    pub(crate) fn theme(&mut self) -> &mut Theme {
        &mut self.theme
    }

    pub(crate) fn painting(&self) -> bool {
        self.painted.is_some()
    }

    pub(crate) fn paint(
        &mut self,
        state: &mut State,
        shape: Option<u32>,
        moved: bool,
    ) -> Result<(), Error> {
        let scale = state.largest_scale();
        let wanted = shape.map(|shape| (shape, (scale * 120.0).round() as u32));
        if self.painted != Some(wanted) {
            self.painted = Some(wanted);
            let image = wanted
                .and_then(|(shape, _)| self.theme.picture(shape, scale, LIMIT))
                .map(|picture| CursorImage {
                    size: picture.size,
                    hotspot: picture.hotspot,
                    pixels: picture.pixels,
                    scale,
                });
            state.set_software_cursor(image)?;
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
