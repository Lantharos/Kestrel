use wayland_protocols::wp::cursor_shape::v1::client::wp_cursor_shape_device_v1::Shape;

use crate::Error;
use crate::state::{CursorRequest, State};

use super::Host;

impl Host {
    pub(crate) fn update_cursor(
        &mut self,
        state: &mut State,
        requests: Vec<CursorRequest>,
        moved: bool,
    ) -> Result<(), Error> {
        let asked = !requests.is_empty();
        for request in requests {
            self.shape = match request {
                CursorRequest::CursorShape(shape) => Some(shape),
                CursorRequest::HideCursor | CursorRequest::Surface => None,
            };
        }
        let unknown_to_host = self
            .shape
            .is_some_and(|shape| Shape::try_from(shape).is_err());
        if self.state.workspace.is_some()
            || state.paint_cursor()
            || state.pointer_scaled()
            || unknown_to_host
        {
            if !self.painter.painting() {
                self.hide_cursor();
            }
            return self.painter.paint(state, self.shape, moved);
        }
        if self.painter.stop(state)? || asked {
            match self.shape {
                Some(shape) => self.set_cursor_shape(shape),
                None => self.hide_cursor(),
            }
        }
        Ok(())
    }

    fn set_cursor_shape(&self, shape: u32) {
        let (Some(device), Some(serial)) = (&self.state.cursor_device, self.state.enter_serial)
        else {
            return;
        };
        if let Ok(shape) = Shape::try_from(shape) {
            device.set_shape(serial, shape);
        }
    }

    fn hide_cursor(&self) {
        if let (Some(pointer), Some(serial)) = (&self.state.pointer, self.state.enter_serial) {
            pointer.set_cursor(serial, None, 0, 0);
        }
    }
}
