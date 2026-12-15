use std::fs::File;
use std::io::BufWriter;
use std::path::Path;

use crate::Error;
use crate::capture::{Capture, Frame, Layout};
use crate::source::Subject;

pub(crate) fn save(subject: &Subject, path: &Path) -> Result<(), Error> {
    let mut capture = Capture::new(subject)?;
    loop {
        capture.request()?;
        if let Frame::Ready(layout, bytes) = capture.wait()? {
            return write_png(path, layout, bytes);
        }
    }
}

fn write_png(path: &Path, layout: Layout, bytes: &[u8]) -> Result<(), Error> {
    let mut encoder = png::Encoder::new(
        BufWriter::new(File::create(path)?),
        layout.width,
        layout.height,
    );
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let rgba: Vec<u8> = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|&[blue, green, red, alpha]| {
            [red, green, blue, if layout.alpha { alpha } else { u8::MAX }]
        })
        .collect();
    encoder.write_header()?.write_image_data(&rgba)?;
    Ok(())
}
