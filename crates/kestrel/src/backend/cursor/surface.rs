use wayland_server::Resource;
use wayland_server::protocol::wl_output::Transform;

use crate::backend::cursor::Picture;
use crate::seat::Cursor;
use crate::state::State;
use crate::surface::{Attached, BufferData, ShmBuffer, Surface};

pub(super) const ARGB8888: u32 = u32::from_le_bytes(*b"AR24");
const XRGB8888: u32 = u32::from_le_bytes(*b"XR24");

pub(crate) fn surface_picture(state: &State, scale: f64, fits: (u32, u32)) -> Option<Picture> {
    let Cursor::Surface {
        surface,
        hotspot,
        base_offset,
    } = &state.seat.cursor
    else {
        return None;
    };
    let cursor = state.surfaces.get(surface)?;
    if cursor.stack.len() > 1
        || cursor.viewport_source.is_some()
        || cursor.transform != Transform::Normal
    {
        return None;
    }
    let (shm, (width, height)) = (cursor_buffer(cursor)?, cursor.size()?);
    if shm.format.fourcc != ARGB8888 && shm.format.fourcc != XRGB8888 {
        return None;
    }
    let size = (
        (f64::from(width) * scale).round() as u32,
        (f64::from(height) * scale).round() as u32,
    );
    let spot = (
        f64::from(hotspot.0 - cursor.offset.0 + base_offset.0) * scale,
        f64::from(hotspot.1 - cursor.offset.1 + base_offset.1) * scale,
    );
    if size.0 == 0
        || size.1 == 0
        || size.0 > fits.0
        || size.1 > fits.1
        || spot.0 < 0.0
        || spot.1 < 0.0
    {
        return None;
    }
    let byte_len = (shm.size.1 as usize).checked_mul(shm.stride as usize)?;
    let pixels = shm
        .pool
        .read_range(shm.offset, byte_len, |bytes| resample(bytes, shm, size))?;
    Some(Picture {
        nominal: size.0,
        size,
        hotspot: (spot.0.round() as u32, spot.1.round() as u32),
        pixels,
    })
}

pub(super) fn cursor_buffer(cursor: &Surface) -> Option<&ShmBuffer> {
    let Some(Attached::Shm(buffer)) = &cursor.attached else {
        return None;
    };
    match buffer.data::<BufferData>()? {
        BufferData::Shm(shm) => Some(shm),
        _ => None,
    }
}

fn resample(bytes: &[u8], shm: &ShmBuffer, size: (u32, u32)) -> Vec<u8> {
    let opaque = shm.format.fourcc == XRGB8888;
    let (from_width, from_height) = shm.size;
    let mut pixels = Vec::with_capacity((size.0 * size.1 * 4) as usize);
    for y in 0..size.1 {
        let source_y = ((u64::from(y) * u64::from(from_height)) / u64::from(size.1)) as usize;
        let row = &bytes[source_y * shm.stride as usize..];
        for x in 0..size.0 {
            let source_x = ((u64::from(x) * u64::from(from_width)) / u64::from(size.0)) as usize;
            let pixel = &row[source_x * 4..source_x * 4 + 4];
            pixels.extend_from_slice(&[
                pixel[0],
                pixel[1],
                pixel[2],
                if opaque { 255 } else { pixel[3] },
            ]);
        }
    }
    pixels
}
