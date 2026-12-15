mod compose;

use std::fs::File;
use std::io::BufWriter;
use std::path::Path;

use crate::Error;
use crate::wayland::capture::{Capture, Constraints};
use crate::wayland::source::{CursorMode, Subject};

pub(crate) struct Image {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

impl Image {
    fn from_capture(constraints: &Constraints, bgra: &[u8]) -> Self {
        let rgba = bgra
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|&[blue, green, red, alpha]| {
                [
                    red,
                    green,
                    blue,
                    if constraints.alpha { alpha } else { u8::MAX },
                ]
            })
            .collect();
        Self {
            width: constraints.size.0,
            height: constraints.size.1,
            rgba,
        }
    }
}

pub(crate) fn save(subject: &Subject, path: &Path) -> Result<(), Error> {
    let paints_cursor = subject.cursor == CursorMode::Embedded;
    let image = match subject.targets.as_slice() {
        [target] => {
            let (constraints, bgra) = Capture::new(target, paints_cursor)?.shot()?;
            Image::from_capture(&constraints, &bgra)
        }
        [] => {
            let (image, placed) = compose::everything(paints_cursor)?;
            for display in placed {
                println!(
                    "{} {} {} {} {}",
                    display.name, display.x, display.y, display.width, display.height
                );
            }
            image
        }
        _ => return Err(Error::Usage),
    };
    write_png(path, &image)
}

fn write_png(path: &Path, image: &Image) -> Result<(), Error> {
    let mut encoder = png::Encoder::new(
        BufWriter::new(File::create(path)?),
        image.width,
        image.height,
    );
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header()?.write_image_data(&image.rgba)?;
    Ok(())
}
