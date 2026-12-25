use crate::Error;
use crate::gpu::unless_lost;
use crate::rect::Rect;
use crate::render::Renderer;
use crate::render::texture::{ClientFormat, ShmUpload};

const ARGB8888: [u8; 4] = *b"AR24";
const MOST: u32 = 65535;

impl Renderer {
    pub(crate) fn set_tone(&mut self, id: u32, ramp: Option<Vec<[u16; 3]>>) -> Result<bool, Error> {
        let current = self.views[&id].tone;
        let Some(ramp) = ramp else {
            let Some(tone) = current else {
                return Ok(false);
            };
            self.textures.remove(tone);
            let view = self.views.get_mut(&id).expect("outputs keep their view");
            view.tone = None;
            view.recolor = true;
            return Ok(true);
        };
        let tone = match current {
            Some(tone) => tone,
            None => {
                let format = ClientFormat::from_fourcc(u32::from_le_bytes(ARGB8888))
                    .expect("ARGB8888 is a client format");
                match unless_lost(self.create_shm_texture((ramp.len() as u32, 1), format))? {
                    Ok(tone) => tone,
                    Err(error) => {
                        eprintln!("kestrel: the screen colours can't change: {error}");
                        return Ok(false);
                    }
                }
            }
        };
        let byte = |value: u16| ((u32::from(value) * 255 + MOST / 2) / MOST) as u8;
        let mut pixels = Vec::with_capacity(ramp.len() * 4);
        for &[red, green, blue] in &ramp {
            pixels.extend_from_slice(&[byte(blue), byte(green), byte(red), u8::MAX]);
        }
        self.begin()?;
        self.upload(
            tone,
            &ShmUpload {
                pixels: &pixels,
                stride: pixels.len() as u32,
                damage: &[Rect::new(0, 0, ramp.len() as i32, 1)],
            },
        )?;
        let view = self.views.get_mut(&id).expect("outputs keep their view");
        view.tone = Some(tone);
        view.recolor = true;
        Ok(true)
    }
}
