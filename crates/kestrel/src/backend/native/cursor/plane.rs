use drm::buffer::DrmFourcc;
use drm::control::atomic::AtomicModeReq;
use drm::control::dumbbuffer::DumbBuffer;
use drm::control::{Device as _, crtc, framebuffer, plane, property};

use crate::Error;
use crate::backend::cursor::Picture;
use crate::backend::native::drm::device::Card;

const FIXED_POINT: u64 = 1 << 16;

struct Slot {
    buffer: DumbBuffer,
    framebuffer: framebuffer::Handle,
    drawn: (usize, usize),
}

struct CursorProps {
    fb_id: property::Handle,
    crtc_id: property::Handle,
    src_x: property::Handle,
    src_y: property::Handle,
    src_w: property::Handle,
    src_h: property::Handle,
    crtc_x: property::Handle,
    crtc_y: property::Handle,
    crtc_w: property::Handle,
    crtc_h: property::Handle,
    hotspot: Option<(property::Handle, property::Handle)>,
}

pub(crate) struct CursorPlane {
    pub(crate) plane: plane::Handle,
    props: CursorProps,
    size: (u32, u32),
    slots: Vec<Slot>,
    front: usize,
    hotspot: (i32, i32),
    position: Option<(i32, i32)>,
    shown: bool,
}

impl CursorPlane {
    pub(crate) fn new(card: &Card, plane: plane::Handle, size: (u32, u32)) -> Result<Self, Error> {
        let raw = card.props(plane)?;
        let props = CursorProps {
            fb_id: raw.handle("FB_ID")?,
            crtc_id: raw.handle("CRTC_ID")?,
            src_x: raw.handle("SRC_X")?,
            src_y: raw.handle("SRC_Y")?,
            src_w: raw.handle("SRC_W")?,
            src_h: raw.handle("SRC_H")?,
            crtc_x: raw.handle("CRTC_X")?,
            crtc_y: raw.handle("CRTC_Y")?,
            crtc_w: raw.handle("CRTC_W")?,
            crtc_h: raw.handle("CRTC_H")?,
            hotspot: raw
                .handle("HOTSPOT_X")
                .ok()
                .zip(raw.handle("HOTSPOT_Y").ok()),
        };
        let slots = (0..2)
            .map(|_| {
                let mut buffer = card.create_dumb_buffer(size, DrmFourcc::Argb8888, 32)?;
                card.map_dumb_buffer(&mut buffer)?.fill(0);
                let framebuffer = card.add_framebuffer(&buffer, 32, 32)?;
                Ok(Slot {
                    buffer,
                    framebuffer,
                    drawn: (0, 0),
                })
            })
            .collect::<Result<Vec<_>, Error>>()?;
        Ok(Self {
            plane,
            props,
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
        let (prev_row, prev_rows) = slot.drawn;
        let row = picture.size.0 as usize * 4;
        let rows = picture.size.1 as usize;
        let mut mapping = card.map_dumb_buffer(&mut slot.buffer)?;
        for (y, line) in picture.pixels.chunks_exact(row).enumerate() {
            let offset = y * pitch;
            mapping[offset..offset + row].copy_from_slice(line);
            if prev_row > row {
                mapping[offset + row..offset + prev_row].fill(0);
            }
        }
        for y in rows..prev_rows {
            let offset = y * pitch;
            mapping[offset..offset + prev_row].fill(0);
        }
        slot.drawn = (row, rows);
        self.front = back;
        self.hotspot = (picture.hotspot.0 as i32, picture.hotspot.1 as i32);
        Ok(())
    }

    pub(crate) fn shown(&self) -> bool {
        self.shown
    }

    pub(crate) fn visible(&self) -> bool {
        self.position.is_some()
    }

    pub(crate) fn place(&mut self, position: Option<(i32, i32)>) -> bool {
        let position = position.map(|(x, y)| (x - self.hotspot.0, y - self.hotspot.1));
        let changed = position != self.position;
        self.position = position;
        changed
    }

    pub(crate) fn add_to(&self, request: &mut AtomicModeReq, crtc: crtc::Handle) {
        let plane = self.plane.into();
        let props = &self.props;
        match self.position {
            Some((x, y)) => {
                let (width, height) = (u64::from(self.size.0), u64::from(self.size.1));
                request.add_raw_property(
                    plane,
                    props.fb_id,
                    u32::from(self.slots[self.front].framebuffer).into(),
                );
                request.add_raw_property(plane, props.crtc_id, u32::from(crtc).into());
                request.add_raw_property(plane, props.src_x, 0);
                request.add_raw_property(plane, props.src_y, 0);
                request.add_raw_property(plane, props.src_w, width * FIXED_POINT);
                request.add_raw_property(plane, props.src_h, height * FIXED_POINT);
                request.add_raw_property(plane, props.crtc_x, x as i64 as u64);
                request.add_raw_property(plane, props.crtc_y, y as i64 as u64);
                request.add_raw_property(plane, props.crtc_w, width);
                request.add_raw_property(plane, props.crtc_h, height);
                if let Some((hx, hy)) = props.hotspot {
                    request.add_raw_property(plane, hx, self.hotspot.0 as u64);
                    request.add_raw_property(plane, hy, self.hotspot.1 as u64);
                }
            }
            None if self.shown => {
                request.add_raw_property(plane, props.fb_id, 0);
                request.add_raw_property(plane, props.crtc_id, 0);
            }
            None => {}
        }
    }

    pub(crate) fn committed(&mut self) {
        self.shown = self.position.is_some();
    }

    pub(crate) fn destroy(self, card: &Card) {
        for slot in self.slots {
            let _ = card.destroy_framebuffer(slot.framebuffer);
            let _ = card.destroy_dumb_buffer(slot.buffer);
        }
    }
}
