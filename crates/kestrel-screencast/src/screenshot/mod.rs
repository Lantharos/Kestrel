mod compose;
mod settle;

use std::fs::File;
use std::io::BufWriter;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use crate::Error;
use crate::wayland::capture::{Capture, Constraints};
use crate::wayland::cursor::CursorImage;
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
            let alpha = u16::from(pixel[3]);
            if (1..255).contains(&alpha) {
                for channel in &mut pixel[..3] {
                    *channel = ((u16::from(*channel) * 255 + alpha / 2) / alpha).min(255) as u8;
                }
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
        return save_each(subject, path);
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

fn save_each(subject: &Subject, folder: &Path) -> Result<(), Error> {
    let targets = &subject.targets;
    let cores = thread::available_parallelism().map_or(1, usize::from);
    let next = AtomicUsize::new(0);
    let save_next = || {
        while let index = next.fetch_add(1, Ordering::Relaxed)
            && let Some(target) = targets.get(index)
        {
            save_one(index, target, subject.cursor, folder)?;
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

fn save_one(index: usize, target: &Target, cursor: CursorMode, folder: &Path) -> Result<(), Error> {
    let Ok((image, pointer)) = shot_with_pointer(target, cursor) else {
        return Ok(());
    };
    write_png(
        &folder.join(format!("{index}.png")),
        &image,
        png::Compression::Fastest,
    )?;
    let mut saved = format!("{index} {} {}", image.width, image.height);
    if let Some(Pointer { image, x, y }) = pointer {
        write_png(
            &folder.join(format!("{index}-pointer.png")),
            &image,
            png::Compression::Fastest,
        )?;
        saved.push_str(&format!(" {x} {y} {} {}", image.width, image.height));
    }
    println!("{saved}");
    Ok(())
}

struct Pointer {
    image: Image,
    x: i32,
    y: i32,
}

fn shot_with_pointer(
    target: &Target,
    cursor: CursorMode,
) -> Result<(Image, Option<Pointer>), Error> {
    let mut capture = Capture::new(target, cursor == CursorMode::Embedded)?;
    let pointer = match cursor {
        CursorMode::Metadata => Some(CursorImage::start(&mut capture)?),
        CursorMode::Hidden | CursorMode::Embedded => None,
    };
    let (constraints, bgra) = capture.shot()?;
    let seen = match pointer {
        Some(pointer) => pointer.shot(&mut capture)?,
        None => None,
    };
    let pointer = seen.map(|(constraints, bgra, (x, y))| Pointer {
        image: Image::from_capture(&constraints, bgra),
        x,
        y,
    });
    Ok((Image::from_capture(&constraints, bgra), pointer))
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
