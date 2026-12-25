use wayland_protocols::ext::image_copy_capture::v1::server::{
    ext_image_copy_capture_cursor_session_v1::{self, ExtImageCopyCaptureCursorSessionV1},
    ext_image_copy_capture_session_v1::ExtImageCopyCaptureSessionV1,
};
use wayland_server::Resource;
use wayland_server::backend::ObjectId;

use crate::Error;
use crate::capture::{Kind, Source};
use crate::rect::{Area, Rect};
use crate::render::texture::{ClientFormat, ShmUpload};
use crate::render::{DrawItem, TextureId};
use crate::scene::{Element, Motion};
use crate::seat::Cursor;
use crate::state::State;

const LIMIT: (u32, u32) = (512, 512);

pub(crate) struct Pointer {
    resource: ExtImageCopyCaptureCursorSessionV1,
    source: Source,
    image: bool,
    position: Option<(i32, i32)>,
    hotspot: Option<(i32, i32)>,
    picture: Option<Picture>,
}

struct Picture {
    shape: u32,
    scale: f64,
    serial: u32,
    frame: usize,
    factor: f64,
    size: (u32, u32),
    hotspot: (u32, u32),
    texture: TextureId,
    pending: Option<Vec<u8>>,
}

struct Look {
    elements: Vec<Element>,
    bounds: Rect,
    scale: f64,
}

impl State {
    pub(crate) fn start_pointer(
        &mut self,
        resource: ExtImageCopyCaptureCursorSessionV1,
        source: Source,
    ) {
        self.captures.pointers.push(Pointer {
            resource,
            source,
            image: false,
            position: None,
            hotspot: None,
            picture: None,
        });
        self.track_pointers();
    }

    pub(crate) fn end_pointer(&mut self, resource: &ExtImageCopyCaptureCursorSessionV1) {
        let Some(index) = self
            .captures
            .pointers
            .iter()
            .position(|pointer| pointer.resource == *resource)
        else {
            return;
        };
        if let Some(picture) = self.captures.pointers.remove(index).picture {
            self.renderer.textures.remove(picture.texture);
        }
    }

    pub(crate) fn pointer_image(
        &mut self,
        resource: &ExtImageCopyCaptureCursorSessionV1,
        session: ExtImageCopyCaptureSessionV1,
    ) {
        let Some(pointer) = self
            .captures
            .pointers
            .iter_mut()
            .find(|pointer| pointer.resource == *resource)
        else {
            session.stopped();
            return;
        };
        if std::mem::replace(&mut pointer.image, true) {
            resource.post_error(
                ext_image_copy_capture_cursor_session_v1::Error::DuplicateSession,
                "the cursor session already has a capture session",
            );
            return;
        }
        let source = pointer.source.clone();
        self.start_capture(session, source, Kind::Pointer, false, None);
    }

    pub(super) fn stop_pointers(&mut self, source: &Source) {
        for pointer in &mut self.captures.pointers {
            if pointer.source == *source && pointer.position.take().is_some() {
                pointer.resource.leave();
            }
        }
    }

    pub(crate) fn cursor_image_changed(&mut self) {
        for session in &mut self.captures.sessions {
            session.dirty |= session.kind == Kind::Pointer;
        }
        self.track_pointers();
    }

    pub(crate) fn draw_pointers_again(&mut self) {
        for pointer in &mut self.captures.pointers {
            pointer.picture = None;
        }
        self.track_pointers();
    }

    pub(super) fn is_cursor_surface(&self, surface: &ObjectId) -> bool {
        matches!(&self.seat.cursor, Cursor::Surface { surface: shown, .. } if shown == surface)
    }

    pub(crate) fn track_pointers(&mut self) {
        if self.lock.locked {
            for pointer in &mut self.captures.pointers {
                if pointer.position.take().is_some() {
                    pointer.hotspot = None;
                    pointer.resource.leave();
                }
            }
            return;
        }
        for index in 0..self.captures.pointers.len() {
            self.refresh_picture(index);
            let pointer = &self.captures.pointers[index];
            let look = self.look(&pointer.source, pointer.picture.as_ref());
            let place = self.source_place(&pointer.source);
            let seen = look
                .zip(place)
                .filter(|(look, (rect, _))| !look.bounds.intersect(*rect).is_empty());
            let pointer = &mut self.captures.pointers[index];
            let Some((look, (rect, scale))) = seen else {
                if pointer.position.take().is_some() {
                    pointer.hotspot = None;
                    pointer.resource.leave();
                }
                continue;
            };
            let (x, y) = self.seat.position;
            let position = (
                ((x - f64::from(rect.x0)) * scale).floor() as i32,
                ((y - f64::from(rect.y0)) * scale).floor() as i32,
            );
            let hotspot = (
                ((x.floor() - f64::from(look.bounds.x0)) * look.scale).round() as i32,
                ((y.floor() - f64::from(look.bounds.y0)) * look.scale).round() as i32,
            );
            if pointer.position.is_none() {
                pointer.resource.enter();
            }
            if pointer.position.replace(position) != Some(position) {
                pointer.resource.position(position.0, position.1);
            }
            if pointer.hotspot.replace(hotspot) != Some(hotspot) {
                pointer.resource.hotspot(hotspot.0, hotspot.1);
            }
        }
    }

    pub(super) fn cursor_capture_size(&self, source: &Source) -> (u32, u32) {
        let picture = self
            .captures
            .pointers
            .iter()
            .find(|pointer| pointer.source == *source)
            .and_then(|pointer| pointer.picture.as_ref());
        self.look(source, picture).map_or((1, 1), |look| {
            let length = |logical: i32| ((f64::from(logical) * look.scale).ceil() as u32).max(1);
            (length(look.bounds.width()), length(look.bounds.height()))
        })
    }

    pub(super) fn pointer_items(&mut self, source: &Source) -> Result<Vec<DrawItem>, Error> {
        let Some(index) = self
            .captures
            .pointers
            .iter()
            .position(|pointer| pointer.source == *source)
        else {
            return Ok(Vec::new());
        };
        if let Some(picture) = self.captures.pointers[index].picture.as_mut()
            && let Some(pixels) = picture.pending.take()
        {
            let (width, height) = picture.size;
            self.renderer.upload(
                picture.texture,
                &ShmUpload {
                    pixels: &pixels,
                    stride: width * 4,
                    damage: &[Rect::new(0, 0, width as i32, height as i32)],
                },
            )?;
        }
        let pointer = &self.captures.pointers[index];
        let Some(look) = self.look(source, pointer.picture.as_ref()) else {
            return Ok(Vec::new());
        };
        let scale = look.scale as f32;
        Ok(look
            .elements
            .iter()
            .map(|element| {
                let destination =
                    Area::of(element.rect.translate(-look.bounds.x0, -look.bounds.y0)).scale(scale);
                DrawItem {
                    edge: element.edge,
                    ..DrawItem::plain(element.texture, destination, element.source)
                }
            })
            .collect())
    }

    fn look(&self, source: &Source, picture: Option<&Picture>) -> Option<Look> {
        let (_, scale) = self.source_place(source)?;
        let (x, y) = self.seat.position;
        let mut elements = Vec::new();
        match &self.seat.cursor {
            Cursor::Surface {
                surface,
                hotspot,
                base_offset,
            } => {
                let offset = self.surfaces.get(surface)?.offset;
                let origin = (
                    x.floor() as i32 - hotspot.0 + offset.0 - base_offset.0,
                    y.floor() as i32 - hotspot.1 + offset.1 - base_offset.1,
                );
                self.push_tree(surface, origin, &mut elements, false);
            }
            Cursor::Shape(_) => {
                let picture = picture?;
                let logical = |length: u32| (f64::from(length) * picture.factor).round() as i32;
                elements.push(picture_element(
                    picture.texture,
                    Rect::new(
                        x.floor() as i32 - logical(picture.hotspot.0),
                        y.floor() as i32 - logical(picture.hotspot.1),
                        logical(picture.size.0),
                        logical(picture.size.1),
                    ),
                ));
            }
            Cursor::Hidden => return None,
        }
        let bounds = elements
            .iter()
            .fold(Rect::default(), |all, element| all.union(element.rect));
        (!bounds.is_empty()).then_some(Look {
            elements,
            bounds,
            scale,
        })
    }

    fn refresh_picture(&mut self, index: usize) {
        let place = self.source_place(&self.captures.pointers[index].source);
        let wanted = match (&self.seat.cursor, place) {
            (&Cursor::Shape(shape), Some((_, scale))) => {
                let frame = self.cursor_frame(shape, scale, LIMIT);
                Some((shape, scale, self.cursor_theme.serial(), frame))
            }
            _ => None,
        };
        let known = self.captures.pointers[index]
            .picture
            .as_ref()
            .map(|picture| (picture.shape, picture.scale, picture.serial, picture.frame));
        if known == wanted {
            return;
        }
        if let Some(old) = self.captures.pointers[index].picture.take() {
            self.renderer.textures.remove(old.texture);
        }
        let Some((shape, scale, serial, frame)) = wanted else {
            return;
        };
        let Some(image) = self.cursor_theme.picture(shape, scale, LIMIT, frame) else {
            return;
        };
        let format = ClientFormat::from_fourcc(u32::from_le_bytes(*b"AR24"))
            .expect("ARGB8888 is a client format");
        let Ok(texture) = self.renderer.create_shm_texture(image.size, format) else {
            return;
        };
        self.captures.pointers[index].picture = Some(Picture {
            shape,
            scale,
            serial,
            frame,
            factor: f64::from(self.cursor_theme.size()) / f64::from(image.nominal),
            size: image.size,
            hotspot: image.hotspot,
            texture,
            pending: Some(image.pixels),
        });
        for session in &mut self.captures.sessions {
            session.dirty |= session.kind == Kind::Pointer;
        }
    }
}

fn picture_element(texture: TextureId, rect: Rect) -> Element {
    Element {
        surface: ObjectId::null(),
        window: None,
        rect,
        texture,
        source: [0.0, 0.0, 1.0, 1.0],
        input: false,
        crop_offset: (0, 0),
        glass: None,
        look: None,
        shadow: false,
        motion: Motion::default(),
        copy: None,
        lane: None,
        board: false,
        edge: None,
        piece: 0,
        shaped: None,
        dim: 0.0,
    }
}
