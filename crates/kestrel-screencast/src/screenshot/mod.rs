mod compose;
mod settle;

use std::fs::File;
use std::io::BufWriter;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use crate::Error;
use crate::wayland::capture::{Capture, Constraints};
use crate::wayland::source::{CursorMode, Subject, Target};

pub(crate) struct Image {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

impl Image {
    fn from_capture(constraints: &Constraints, mut bgra: Vec<u8>) -> Self {
        for pixel in bgra.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
            if !constraints.alpha {
                pixel[3] = u8::MAX;
            }
        }
        Self {
            width: constraints.size.0,
            height: constraints.size.1,
            rgba: bgra,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Shot {
    Kept,
    Settled,
    Passing,
}

pub(crate) fn save(subject: &Subject, path: &Path, kind: Shot) -> Result<(), Error> {
    let paints_cursor = subject.cursor == CursorMode::Embedded;
    if path.is_dir() {
        return save_each(&subject.targets, paints_cursor, path);
    }
    let image = match subject.targets.as_slice() {
        [target] => {
            let mut capture = Capture::new(target, paints_cursor)?;
            let (constraints, bgra) = if kind == Shot::Settled {
                capture.settled_shot()?
            } else {
                capture.shot()?
            };
            Image::from_capture(&constraints, bgra)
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
    let compression = match kind {
        Shot::Passing => png::Compression::Fastest,
        Shot::Kept | Shot::Settled => png::Compression::Balanced,
    };
    write_png(path, &image, compression)
}

fn save_each(targets: &[Target], paints_cursor: bool, folder: &Path) -> Result<(), Error> {
    let cores = thread::available_parallelism().map_or(1, usize::from);
    let next = AtomicUsize::new(0);
    let save_next = || {
        while let index = next.fetch_add(1, Ordering::Relaxed)
            && let Some(target) = targets.get(index)
        {
            save_one(index, target, paints_cursor, folder)?;
        }
        Ok(())
    };
    thread::scope(|scope| {
        let savers: Vec<_> = (0..targets.len().min(cores.div_ceil(2)))
            .map(|_| scope.spawn(save_next))
            .collect();
        savers
            .into_iter()
            .try_for_each(|saver| saver.join().expect("saving a picture doesn't panic"))
    })
}

fn save_one(
    index: usize,
    target: &Target,
    paints_cursor: bool,
    folder: &Path,
) -> Result<(), Error> {
    let shot = Capture::new(target, paints_cursor).and_then(|mut capture| capture.shot());
    let Ok((constraints, bgra)) = shot else {
        return Ok(());
    };
    let image = Image::from_capture(&constraints, bgra);
    write_png(
        &folder.join(format!("{index}.png")),
        &image,
        png::Compression::Fastest,
    )?;
    println!("{index} {} {}", image.width, image.height);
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
