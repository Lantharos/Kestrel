use wayland_server::backend::ObjectId;

use crate::Error;
use crate::gpu::unless_lost;
use crate::rect::Rect;
use crate::render::TextureId;
use crate::render::texture::{ClientFormat, ShmUpload};
use crate::scene::{Element, Motion};
use crate::seat::Cursor;
use crate::state::State;

pub(crate) struct CursorImage {
    pub(crate) size: (u32, u32),
    pub(crate) hotspot: (u32, u32),
    pub(crate) pixels: Vec<u8>,
}

pub(crate) struct SoftwareCursor {
    texture: TextureId,
    image: CursorImage,
    factor: f64,
    uploaded: bool,
}

impl State {
    pub(crate) fn set_software_cursor(&mut self, image: Option<CursorImage>) -> Result<(), Error> {
        if let Some(old) = self.software_cursor.take() {
            self.renderer.textures.remove(old.texture);
        }
        if let Some(image) = image {
            let format = ClientFormat::from_fourcc(u32::from_le_bytes(*b"AR24"))
                .expect("ARGB8888 is a client format");
            match unless_lost(self.renderer.create_shm_texture(image.size, format))? {
                Ok(texture) => {
                    self.software_cursor = Some(SoftwareCursor {
                        texture,
                        image,
                        factor: 1.0,
                        uploaded: false,
                    });
                }
                Err(error) => eprintln!("kestrel: the cursor can't be drawn: {error}"),
            }
        }
        self.damaged = true;
        Ok(())
    }

    pub(crate) fn size_software_cursor(&mut self, factor: f64) {
        if let Some(cursor) = &mut self.software_cursor
            && cursor.factor != factor
        {
            cursor.factor = factor;
            self.damaged = true;
        }
    }

    pub(crate) fn software_cursor_texture(&self) -> Option<TextureId> {
        self.software_cursor.as_ref().map(|cursor| cursor.texture)
    }

    pub(crate) fn upload_software_cursor_again(&mut self) {
        if let Some(cursor) = &mut self.software_cursor {
            cursor.uploaded = false;
        }
    }

    pub(in crate::scene) fn software_cursor_waiting(&self) -> bool {
        self.software_cursor
            .as_ref()
            .is_some_and(|cursor| !cursor.uploaded)
    }

    pub(in crate::scene) fn upload_software_cursor(&mut self) -> Result<(), Error> {
        let Some(cursor) = self
            .software_cursor
            .as_mut()
            .filter(|cursor| !cursor.uploaded)
        else {
            return Ok(());
        };
        let (width, height) = cursor.image.size;
        cursor.uploaded = true;
        let uploaded = self.renderer.upload(
            cursor.texture,
            &ShmUpload {
                pixels: &cursor.image.pixels,
                stride: width * 4,
                damage: &[Rect::new(0, 0, width as i32, height as i32)],
            },
        );
        if let Err(error) = unless_lost(uploaded)? {
            eprintln!("kestrel: the cursor can't be drawn: {error}");
        }
        Ok(())
    }

    pub(in crate::scene) fn software_cursor_element(&self) -> Option<Element> {
        let cursor = self.software_cursor.as_ref()?;
        if !matches!(self.seat.cursor, Cursor::Shape(_)) {
            return None;
        }
        let image = &cursor.image;
        let logical = |length: u32| (f64::from(length) * cursor.factor).round() as i32;
        let rect = Rect::new(
            self.seat.position.0.floor() as i32 - logical(image.hotspot.0),
            self.seat.position.1.floor() as i32 - logical(image.hotspot.1),
            logical(image.size.0),
            logical(image.size.1),
        );
        Some(Element {
            surface: ObjectId::null(),
            window: None,
            rect,
            texture: cursor.texture,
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
        })
    }
}
