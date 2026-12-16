mod compose;
mod settle;

use std::fs::File;
use std::io::BufWriter;
use std::path::Path;

use crate::Error;
use crate::wayland::capture::{Capture, Constraints};
use crate::wayland::source::{CursorMode, Subject, Target};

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

pub(crate) fn save(subject: &Subject, path: &Path, settled: bool) -> Result<(), Error> {
    let paints_cursor = subject.cursor == CursorMode::Embedded;
    if path.is_dir() {
        return save_each(&subject.targets, paints_cursor, path);
    }
    let image = match subject.targets.as_slice() {
        [target] => {
            let mut capture = Capture::new(target, paints_cursor)?;
            let (constraints, bgra) = if settled {
                capture.settled_shot()?
            } else {
                capture.shot()?
            };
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
    write_png(path, &image, png::Compression::Balanced)
}

fn save_each(targets: &[Target], paints_cursor: bool, folder: &Path) -> Result<(), Error> {
    for (index, target) in targets.iter().enumerate() {
        let shot = Capture::new(target, paints_cursor).and_then(|mut capture| capture.shot());
        let Ok((constraints, bgra)) = shot else {
            continue;
        };
        let image = Image::from_capture(&constraints, &bgra);
        write_png(
            &folder.join(format!("{index}.png")),
            &image,
            png::Compression::Fastest,
        )?;
        println!("{index} {} {}", image.width, image.height);
    }
    Ok(())
}

fn write_png(path: &Path, image: &Image, compression: png::Compression) -> Result<(), Error> {
    let mut encoder = png::Encoder::new(
        BufWriter::new(File::create(path)?),
        image.width,
        image.height,
    );
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(compression);
    encoder.write_header()?.write_image_data(&image.rgba)?;
    Ok(())
}
