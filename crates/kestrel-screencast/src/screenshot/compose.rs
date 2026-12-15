use crate::Error;
use crate::screenshot::Image;
use crate::wayland::capture::Capture;
use crate::wayland::displays::{self, Display};
use crate::wayland::source::Target;

pub(crate) struct Placed {
    pub(crate) name: String,
    pub(crate) x: u32,
    pub(crate) y: u32,
    pub(crate) width: u32,
    pub(crate) height: u32,
}

struct Shot {
    display: Display,
    image: Image,
}

pub(crate) fn everything(paints_cursor: bool) -> Result<(Image, Vec<Placed>), Error> {
    let shots = displays::list()?
        .into_iter()
        .filter(|display| display.size.0 > 0 && display.size.1 > 0)
        .map(|display| {
            let target = Target::Output(Some(display.name.clone()));
            let (constraints, bgra) = Capture::new(&target, paints_cursor)?.shot()?;
            let image = Image::from_capture(&constraints, &bgra);
            Ok(Shot { display, image })
        })
        .collect::<Result<Vec<_>, Error>>()?;
    let scale = shots
        .iter()
        .map(|shot| f64::from(shot.image.width) / f64::from(shot.display.size.0))
        .fold(0.0, f64::max);
    let left = shots
        .iter()
        .map(|shot| shot.display.position.0)
        .min()
        .ok_or(Error::NoOutput)?;
    let top = shots
        .iter()
        .map(|shot| shot.display.position.1)
        .min()
        .ok_or(Error::NoOutput)?;
    let to_pixels = |logical: i32| (f64::from(logical) * scale).round() as u32;
    let right = shots
        .iter()
        .map(|shot| to_pixels(shot.display.position.0 - left + shot.display.size.0))
        .max()
        .unwrap_or_default();
    let bottom = shots
        .iter()
        .map(|shot| to_pixels(shot.display.position.1 - top + shot.display.size.1))
        .max()
        .unwrap_or_default();
    let mut canvas = Image {
        width: right,
        height: bottom,
        rgba: vec![0; right as usize * bottom as usize * 4],
    };
    let mut placed = Vec::new();
    for shot in shots {
        let (x, y) = (
            to_pixels(shot.display.position.0 - left),
            to_pixels(shot.display.position.1 - top),
        );
        let (width, height) = (
            to_pixels(shot.display.size.0).min(canvas.width - x),
            to_pixels(shot.display.size.1).min(canvas.height - y),
        );
        draw(&mut canvas, &shot.image, (x, y), (width, height));
        placed.push(Placed {
            name: shot.display.name,
            x,
            y,
            width,
            height,
        });
    }
    Ok((canvas, placed))
}

fn draw(canvas: &mut Image, image: &Image, (x, y): (u32, u32), (width, height): (u32, u32)) {
    let same = image.width == width && image.height == height;
    let row = width as usize * 4;
    for line in 0..height {
        let start = ((y + line) as usize * canvas.width as usize + x as usize) * 4;
        let target = &mut canvas.rgba[start..start + row];
        if same {
            let from = line as usize * row;
            target.copy_from_slice(&image.rgba[from..from + row]);
            continue;
        }
        for (column, pixel) in target.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            *pixel = sample(
                image,
                (column as f64 + 0.5) * f64::from(image.width) / f64::from(width) - 0.5,
                (f64::from(line) + 0.5) * f64::from(image.height) / f64::from(height) - 0.5,
            );
        }
    }
}

fn sample(image: &Image, x: f64, y: f64) -> [u8; 4] {
    let clamp = |value: f64, limit: u32| value.clamp(0.0, f64::from(limit - 1));
    let (x, y) = (clamp(x, image.width), clamp(y, image.height));
    let (left, top) = (x.floor() as u32, y.floor() as u32);
    let (right, bottom) = (
        (left + 1).min(image.width - 1),
        (top + 1).min(image.height - 1),
    );
    let (across, down) = (x - f64::from(left), y - f64::from(top));
    let at = |column: u32, line: u32| {
        let index = (line as usize * image.width as usize + column as usize) * 4;
        &image.rgba[index..index + 4]
    };
    let mut pixel = [0; 4];
    for (channel, value) in pixel.iter_mut().enumerate() {
        let upper = f64::from(at(left, top)[channel]) * (1.0 - across)
            + f64::from(at(right, top)[channel]) * across;
        let lower = f64::from(at(left, bottom)[channel]) * (1.0 - across)
            + f64::from(at(right, bottom)[channel]) * across;
        *value = (upper * (1.0 - down) + lower * down).round() as u8;
    }
    pixel
}
