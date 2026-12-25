use crate::{
    Error,
    rect::Rect,
    render::{
        TextureId,
        texture::{ClientFormat, ShmUpload},
    },
    state::State,
};
use image::{ImageReader, Limits};
use std::{os::unix::net::UnixDatagram, sync::mpsc, thread};
pub(super) struct Sheet {
    pub(super) texture: TextureId,
    alpha: Vec<u64>,
    width: usize,
    height: usize,
}

impl Sheet {
    pub(super) fn opaque(&self, u: f32, v: f32) -> bool {
        let x = ((u * self.width as f32) as usize).min(self.width - 1);
        let y = ((v * self.height as f32) as usize).min(self.height - 1);
        let i = y * self.width + x;
        self.alpha[i / 64] & (1 << (i % 64)) != 0
    }
}

struct Image {
    alpha: Vec<u64>,
    id: u64,
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}
fn read(id: u64, path: String) -> Result<Image, Error> {
    let mut reader = ImageReader::open(path)?.with_guessed_format()?;
    let mut limits = Limits::default();
    limits.max_alloc = Some(64 << 20);
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    reader.limits(limits);
    let image = reader.decode()?;
    let (width, height) = (image.width(), image.height());
    if width * height > 8388608 || width == 0 || height == 0 {
        return Err("invalid sheet dimensions".into());
    }
    let mut pixels = image.into_rgba8().into_raw();
    let mut alpha = vec![0u64; (width as usize * height as usize).div_ceil(64)];
    for (i, pixel) in pixels.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        if pixel[3] > 0 {
            alpha[i / 64] |= 1 << (i % 64);
        }
        let [r, g, b, a] = pixel.map(u16::from);
        *pixel = [b * a / 255, g * a / 255, r * a / 255, a].map(|v| v as u8);
    }
    Ok(Image {
        id,
        width,
        height,
        alpha,
        pixels,
    })
}
pub(super) struct Loader {
    send: mpsc::Sender<(u64, String)>,
    receive: mpsc::Receiver<Image>,
}
impl Loader {
    pub(super) fn new(peer: UnixDatagram) -> Self {
        let (send, jobs) = mpsc::channel();
        let (ready, receive) = mpsc::sync_channel(2);
        thread::spawn(move || {
            for (id, path) in jobs {
                match read(id, path) {
                    Ok(image) => {
                        if ready.send(image).is_err() {
                            break;
                        }
                        let _ = peer.send(br#"{"ready":true}"#);
                    }
                    Err(error) => eprintln!("kestrel: sprite sheet: {error}"),
                }
            }
        });
        Self { send, receive }
    }
    pub(super) fn load(&self, id: u64, path: String) {
        let _ = self.send.send((id, path));
    }
}
impl State {
    pub(super) fn upload_sheets(&mut self) {
        while let Ok(image) = self.visuals.loader.receive.try_recv() {
            let uploaded = self.upload_sheet(image);
            self.survive(uploaded);
        }
    }

    fn upload_sheet(&mut self, image: Image) -> Result<(), Error> {
        let Image {
            alpha,
            id,
            width,
            height,
            pixels,
        } = image;
        if !self.visuals.sheets.contains_key(&id) {
            return Ok(());
        }
        let format = ClientFormat::from_fourcc(u32::from_le_bytes(*b"AR24")).expect("ARGB8888");
        let texture = self.renderer.create_shm_texture((width, height), format)?;
        self.renderer.begin()?;
        self.renderer
            .upload(
                texture,
                &ShmUpload {
                    pixels: &pixels,
                    stride: width * 4,
                    damage: &[Rect::new(0, 0, width as i32, height as i32)],
                },
            )
            .inspect_err(|_| self.renderer.textures.remove(texture))?;
        self.visuals.sheets.insert(
            id,
            Some(Sheet {
                texture,
                alpha,
                width: width as usize,
                height: height as usize,
            }),
        );
        for sprite in self.visuals.sprites.values().filter(|s| s.sheet == id) {
            if let Some(output) = self.outputs.iter_mut().find(|o| o.key() == sprite.display) {
                output.damage.push(
                    sprite
                        .area(output)
                        .rotated_bounds(sprite.spin)
                        .intersect(output.rect()),
                );
            }
        }
        Ok(())
    }
}
