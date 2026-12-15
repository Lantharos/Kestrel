use std::mem::size_of;

use pipewire::spa::param::video::VideoFormat;
use pipewire::spa::sys;

use crate::stream::params::{CURSOR_LIMIT, cursor_meta_size};
use crate::wayland::cursor::{Cursor, CursorImage};

const SHOWN: u32 = 1;

pub(crate) fn describe(buffer: *mut sys::spa_buffer, cursor: &Cursor, image: &mut CursorImage) {
    let Some(meta) = cursor_meta(buffer) else {
        return;
    };
    let header = meta.cast::<sys::spa_meta_cursor>();
    let Some((x, y)) = cursor.position else {
        unsafe { (*header).id = 0 };
        return;
    };
    unsafe {
        (*header).id = SHOWN;
        (*header).flags = 0;
        (*header).position = sys::spa_point { x, y };
        (*header).hotspot = sys::spa_point {
            x: cursor.hotspot.0,
            y: cursor.hotspot.1,
        };
        (*header).bitmap_offset = 0;
    }
    let Some(bitmap) = image.bitmap.as_ref().filter(|_| image.fresh) else {
        return;
    };
    let (width, height) = bitmap.size;
    if width > CURSOR_LIMIT || height > CURSOR_LIMIT {
        return;
    }
    image.fresh = false;
    let offset = size_of::<sys::spa_meta_cursor>();
    unsafe {
        (*header).bitmap_offset = offset as u32;
        let described = meta.add(offset).cast::<sys::spa_meta_bitmap>();
        (*described).format = VideoFormat::BGRA.as_raw();
        (*described).size = sys::spa_rectangle { width, height };
        (*described).stride = (width * 4) as i32;
        (*described).offset = size_of::<sys::spa_meta_bitmap>() as u32;
        let pixels = described
            .cast::<u8>()
            .add(size_of::<sys::spa_meta_bitmap>());
        std::ptr::copy_nonoverlapping(bitmap.pixels.as_ptr(), pixels, bitmap.pixels.len());
    }
}

fn cursor_meta(buffer: *mut sys::spa_buffer) -> Option<*mut u8> {
    let metas = unsafe { std::slice::from_raw_parts((*buffer).metas, (*buffer).n_metas as usize) };
    metas
        .iter()
        .find(|meta| meta.type_ == sys::SPA_META_Cursor && meta.size as usize >= cursor_meta_size())
        .map(|meta| meta.data.cast())
}
