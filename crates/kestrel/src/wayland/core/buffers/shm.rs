use std::sync::Arc;

use wayland_server::protocol::{wl_buffer, wl_shm, wl_shm_pool};
use wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum,
};

use crate::render::texture::ClientFormat;
use crate::state::State;
use crate::surface::{BufferData, ShmBuffer, ShmPool};

impl GlobalDispatch<wl_shm::WlShm, ()> for State {
    fn bind(
        _: &mut Self,
        _: &DisplayHandle,
        _: &Client,
        resource: New<wl_shm::WlShm>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        let shm = data_init.init(resource, ());
        for format in
            ClientFormat::shm_codes().filter_map(|code| wl_shm::Format::try_from(code).ok())
        {
            shm.format(format);
        }
    }
}

impl Dispatch<wl_shm::WlShm, ()> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        shm: &wl_shm::WlShm,
        request: wl_shm::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let wl_shm::Request::CreatePool { id, fd, size } = request {
            if size <= 0 {
                shm.post_error(wl_shm::Error::InvalidStride, "pools need a positive size");
                return;
            }
            match ShmPool::new(&fd, size as usize) {
                Ok(pool) => {
                    data_init.init(id, Arc::new(pool));
                }
                Err(error) => shm.post_error(wl_shm::Error::InvalidFd, format!("pool: {error}")),
            }
        }
    }
}

impl Dispatch<wl_shm_pool::WlShmPool, Arc<ShmPool>> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        resource: &wl_shm_pool::WlShmPool,
        request: wl_shm_pool::Request,
        pool: &Arc<ShmPool>,
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            wl_shm_pool::Request::CreateBuffer {
                id,
                offset,
                width,
                height,
                stride,
                format,
            } => {
                let code = match format {
                    WEnum::Value(format) => format.into(),
                    WEnum::Unknown(code) => code,
                };
                let Some(format) = ClientFormat::from_shm(code) else {
                    resource.post_error(wl_shm::Error::InvalidFormat, "unsupported format");
                    return;
                };
                let fits = offset >= 0
                    && width > 0
                    && height > 0
                    && width <= 16_384
                    && height <= 16_384
                    && stride > 0
                    && format.holds((width as u32, height as u32))
                    && (width as u64)
                        .checked_mul(u64::from(format.bytes_per_pixel))
                        .is_some_and(|min_stride| (stride as u64) >= min_stride)
                    && (stride as u64)
                        .checked_mul(u64::from(format.rows(height as u32)))
                        .and_then(|bytes| bytes.checked_add(offset as u64))
                        .is_some_and(|end| end <= pool.len() as u64);
                if !fits {
                    resource.post_error(
                        wl_shm::Error::InvalidStride,
                        "the buffer does not fit its pool",
                    );
                    return;
                }
                data_init.init(
                    id,
                    BufferData::Shm(ShmBuffer {
                        pool: pool.clone(),
                        offset: offset as usize,
                        size: (width as u32, height as u32),
                        stride: stride as u32,
                        format,
                    }),
                );
            }
            wl_shm_pool::Request::Resize { size } => {
                if size <= 0 || (size as usize) < pool.len() {
                    resource.post_error(
                        wl_shm::Error::InvalidStride,
                        "pools cannot shrink or have a non-positive size",
                    );
                    return;
                }
                if let Err(error) = pool.resize(size as usize) {
                    resource.post_error(wl_shm::Error::InvalidFd, format!("resize: {error}"));
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_buffer::WlBuffer, BufferData> for State {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &wl_buffer::WlBuffer,
        _: wl_buffer::Request,
        _: &BufferData,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
    }

    fn destroyed(
        state: &mut Self,
        _: wayland_server::backend::ClientId,
        _: &wl_buffer::WlBuffer,
        data: &BufferData,
    ) {
        if let BufferData::Dmabuf(dmabuf) = data
            && let Some(texture) = state.imported(dmabuf)
        {
            state.orphaned_textures.insert(texture);
            state.retire_texture(texture);
        }
    }
}
