use crate::{
    Error,
    rect::Rect,
    render::texture::{ClientFormat, ShmUpload},
    state::State,
};
use std::{fs::File, io::BufReader, os::unix::net::UnixDatagram, sync::mpsc, thread};
struct Image {
    id: u64,
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}
fn read(id: u64, path: String) -> Result<Image, Error> {
    let mut decoder = png::Decoder::new(BufReader::new(File::open(path)?));
    decoder.set_transformations(
        png::Transformations::normalize_to_color8() | png::Transformations::ALPHA,
    );
    let mut reader = decoder.read_info()?;
    let mut pixels = vec![
        0;
        reader
            .output_buffer_size()
            .filter(|n| *n <= 32 << 20)
            .ok_or("sheet too large")?
    ];
    let info = reader.next_frame(&mut pixels)?;
    if info.color_type != png::ColorType::Rgba {
        return Err("expected RGBA sprites".into());
    }
    for pixel in pixels.as_chunks_mut::<4>().0 {
        let [r, g, b, a] = pixel.map(u16::from);
        *pixel = [b * a / 255, g * a / 255, r * a / 255, a].map(|v| v as u8);
    }
    Ok(Image {
        id,
        width: info.width,
        height: info.height,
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
    pub(super) fn upload_sheets(&mut self) -> Result<(), Error> {
        while let Ok(Image {
            id,
            width,
            height,
            pixels,
        }) = self.visuals.loader.receive.try_recv()
        {
            let Some(slot) = self.visuals.sheets.get_mut(&id) else {
                continue;
            };
            let format = ClientFormat::from_fourcc(u32::from_le_bytes(*b"AR24")).expect("ARGB8888");
            let tex = self.renderer.create_shm_texture((width, height), format)?;
            self.renderer.begin()?;
            self.renderer.upload(
                tex,
                &ShmUpload {
                    pixels: &pixels,
                    stride: width * 4,
                    damage: &[Rect::new(0, 0, width as i32, height as i32)],
                },
            )?;
            *slot = Some(tex);
            for s in self.visuals.sprites.values().filter(|s| s.sheet == id) {
                if let Some(o) = self.outputs.iter_mut().find(|o| o.key() == s.display) {
                    o.damage
                        .push(s.area(o).rotated_bounds(s.spin).intersect(o.rect()));
                }
            }
        }
        Ok(())
    }
}
