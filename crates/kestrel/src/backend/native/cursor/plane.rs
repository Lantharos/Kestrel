use drm::buffer::DrmFourcc;
use drm::control::atomic::AtomicModeReq;
use drm::control::dumbbuffer::DumbBuffer;
use drm::control::{Device as _, crtc, framebuffer, plane};

use crate::Error;
use crate::backend::cursor::Picture;
use crate::backend::native::drm::device::{Card, Props};

const FIXED_POINT: u64 = 1 << 16;

struct Slot {
    buffer: DumbBuffer,
    framebuffer: framebuffer::Handle,
}

pub(crate) struct CursorPlane {
    pub(crate) plane: plane::Handle,
    props: Props,
    size: (u32, u32),
    slots: Vec<Slot>,
    front: usize,
    hotspot: (i32, i32),
    position: Option<(i32, i32)>,
    shown: bool,
}

impl CursorPlane {
    pub(crate) fn new(card: &Card, plane: plane::Handle, size: (u32, u32)) -> Result<Self, Error> {
        let slots = (0..2)
            .map(|_| {
                let buffer = card.create_dumb_buffer(size, DrmFourcc::Argb8888, 32)?;
                let framebuffer = card.add_framebuffer(&buffer, 32, 32)?;
                Ok(Slot {
                    buffer,
                    framebuffer,
                })
            })
            .collect::<Result<Vec<_>, Error>>()?;
        Ok(Self {
            plane,
            props: card.props(plane)?,
            size,
            slots,
            front: 0,
            hotspot: (0, 0),
            position: None,
            shown: false,
        })
    }

    pub(crate) fn size(&self) -> (u32, u32) {
        self.size
    }

    pub(crate) fn draw(&mut self, card: &Card, picture: &Picture) -> Result<(), Error> {
        let back = 1 - self.front;
        let slot = &mut self.slots[back];
        let pitch = drm::buffer::Buffer::pitch(&slot.buffer) as usize;
        let mut mapping = card.map_dumb_buffer(&mut slot.buffer)?;
        mapping.fill(0);
        let row = picture.size.0 as usize * 4;
        for (y, line) in picture.pixels.chunks_exact(row).enumerate() {
            mapping[y * pitch..y * pitch + row].copy_from_slice(line);
        }
        self.front = back;
        self.hotspot = (picture.hotspot.0 as i32, picture.hotspot.1 as i32);
        Ok(())
    }

    pub(crate) fn shown(&self) -> bool {
        self.shown
    }

    pub(crate) fn place(&mut self, position: Option<(i32, i32)>) -> bool {
        let position = position.map(|(x, y)| (x - self.hotspot.0, y - self.hotspot.1));
        let changed = position != self.position;
        self.position = position;
        changed
    }

    pub(crate) fn add_to(
        &mut self,
        request: &mut AtomicModeReq,
        crtc: crtc::Handle,
    ) -> Result<(), Error> {
        let props = &self.props;
        let set = |request: &mut AtomicModeReq, name: &str, value: u64| -> Result<(), Error> {
            request.add_raw_property(self.plane.into(), props.handle(name)?, value);
            Ok(())
        };
        match self.position {
            Some((x, y)) => {
                let (width, height) = (u64::from(self.size.0), u64::from(self.size.1));
                set(
                    request,
                    "FB_ID",
                    u32::from(self.slots[self.front].framebuffer).into(),
                )?;
                set(request, "CRTC_ID", u32::from(crtc).into())?;
                set(request, "SRC_X", 0)?;
                set(request, "SRC_Y", 0)?;
                set(request, "SRC_W", width * FIXED_POINT)?;
                set(request, "SRC_H", height * FIXED_POINT)?;
                set(request, "CRTC_X", x as i64 as u64)?;
                set(request, "CRTC_Y", y as i64 as u64)?;
                set(request, "CRTC_W", width)?;
                set(request, "CRTC_H", height)?;
                if props.has("HOTSPOT_X") {
                    set(request, "HOTSPOT_X", self.hotspot.0 as u64)?;
                    set(request, "HOTSPOT_Y", self.hotspot.1 as u64)?;
                }
                self.shown = true;
            }
            None if self.shown => {
                set(request, "FB_ID", 0)?;
                set(request, "CRTC_ID", 0)?;
                self.shown = false;
            }
            None => {}
        }
        Ok(())
    }

    pub(crate) fn destroy(self, card: &Card) {
        for slot in self.slots {
            let _ = card.destroy_framebuffer(slot.framebuffer);
            let _ = card.destroy_dumb_buffer(slot.buffer);
        }
    }
}
