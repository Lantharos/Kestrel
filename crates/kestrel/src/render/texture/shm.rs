use ash::vk;
use wayland_server::protocol::wl_output::Transform;

use crate::Error;
use crate::gpu::{Gpu, OwnedImage, Staging};
use crate::rect::Rect;
use crate::render::texture::{
    ClientFormat, Layout, LostTexture, Plane, Source, Texture, TextureId, Textures, Video,
};

pub(crate) struct Rows {
    pub(crate) offset: usize,
    pub(crate) stride: usize,
    pub(crate) width: usize,
    pub(crate) height: usize,
}

impl Rows {
    fn of(start: usize, rect: Rect, stride: usize, bytes_per_pixel: usize) -> Self {
        let width = rect.width() as usize * bytes_per_pixel;
        let height = rect.height() as usize;
        let offset = start + rect.y0 as usize * stride + rect.x0 as usize * bytes_per_pixel;
        if width == stride {
            return Self {
                offset,
                stride,
                width: width * height,
                height: 1,
            };
        }
        Self {
            offset,
            stride,
            width,
            height,
        }
    }

    pub(crate) fn end(&self) -> usize {
        self.offset + self.stride * (self.height - 1) + self.width
    }

    pub(crate) fn fill<'a>(
        &self,
        into: &'a mut [u8],
    ) -> impl Iterator<Item = (usize, &'a mut [u8])> + use<'a> {
        let (offset, stride) = (self.offset, self.stride);
        into.chunks_exact_mut(self.width)
            .enumerate()
            .map(move |(row, into)| (offset + row * stride, into))
    }
}

pub(crate) trait Pixels {
    fn copy(&self, rows: &Rows, into: &mut [u8]) -> bool;
}

impl<T: AsRef<[u8]>> Pixels for T {
    fn copy(&self, rows: &Rows, into: &mut [u8]) -> bool {
        let bytes = self.as_ref();
        for (from, into) in rows.fill(into) {
            into.copy_from_slice(&bytes[from..from + into.len()]);
        }
        true
    }
}

pub(crate) struct ShmUpload<'a> {
    pub(crate) pixels: &'a dyn Pixels,
    pub(crate) stride: u32,
    pub(crate) damage: &'a [Rect],
}

pub(crate) struct PendingCopy {
    pub(crate) texture: TextureId,
    pub(crate) buffer: vk::Buffer,
    pub(crate) regions: Vec<vk::BufferImageCopy>,
}

impl Textures {
    pub(crate) fn create_shm(
        &mut self,
        gpu: &Gpu,
        size: (u32, u32),
        format: ClientFormat,
    ) -> Result<TextureId, Error> {
        Ok(self.insert(shm_texture(gpu, size, format)?))
    }

    pub(crate) fn restore_shm(&mut self, gpu: &Gpu, lost: &LostTexture) -> Result<(), Error> {
        self.place(lost.id, shm_texture(gpu, lost.size, lost.format)?);
        Ok(())
    }

    pub(crate) fn create_snapshot(
        &mut self,
        gpu: &Gpu,
        size: (u32, u32),
    ) -> Result<TextureId, Error> {
        let format = ClientFormat::from_fourcc(u32::from_le_bytes(*b"AR24"))
            .expect("ARGB8888 is a client format");
        Ok(self.insert(owned_texture(
            gpu,
            size,
            format,
            vk::ImageUsageFlags::COLOR_ATTACHMENT
                | vk::ImageUsageFlags::SAMPLED
                | vk::ImageUsageFlags::TRANSFER_SRC,
            Source::Snapshot,
        )?))
    }

    pub(crate) fn stage(
        &self,
        gpu: &Gpu,
        staging: &mut Staging,
        id: TextureId,
        upload: &ShmUpload<'_>,
    ) -> Result<Option<PendingCopy>, Error> {
        let texture = self.get(id);
        let bounds = Rect::new(0, 0, texture.size.0 as i32, texture.size.1 as i32);
        let planes = texture.format.planes(texture.size, upload.stride);
        let step = planes.iter().map(|plane| plane.step).max().unwrap_or(1);
        let damage: Vec<Rect> = upload
            .damage
            .iter()
            .map(|rect| rect.intersect(bounds).scale_down(step).scale_up(step))
            .filter(|rect| !rect.is_empty())
            .collect();
        let parts: Vec<(&Plane, Rect)> = planes
            .iter()
            .flat_map(|plane| {
                damage
                    .iter()
                    .map(move |rect| (plane, rect.scale_down(plane.step)))
            })
            .collect();
        let total: u64 = parts
            .iter()
            .map(|(plane, rect)| {
                (rect.width() * rect.height()) as u64 * plane.bytes_per_pixel as u64
            })
            .sum();
        if total == 0 {
            return Ok(Some(PendingCopy {
                texture: id,
                buffer: vk::Buffer::null(),
                regions: Vec::new(),
            }));
        }
        let slice = staging.allocate(gpu, total)?;
        let mut written = 0;
        let mut regions = Vec::with_capacity(parts.len());
        for (plane, rect) in parts {
            let rows = Rows::of(
                plane.offset,
                rect,
                upload.stride as usize,
                plane.bytes_per_pixel,
            );
            let start = written;
            written += rows.width * rows.height;
            if !upload.pixels.copy(&rows, &mut slice.bytes[start..written]) {
                return Ok(None);
            }
            regions.push(
                vk::BufferImageCopy::default()
                    .buffer_offset(slice.offset + start as u64)
                    .image_subresource(vk::ImageSubresourceLayers {
                        aspect_mask: plane.aspect,
                        mip_level: 0,
                        base_array_layer: 0,
                        layer_count: 1,
                    })
                    .image_offset(vk::Offset3D {
                        x: rect.x0,
                        y: rect.y0,
                        z: 0,
                    })
                    .image_extent(vk::Extent3D {
                        width: rect.width() as u32,
                        height: rect.height() as u32,
                        depth: 1,
                    }),
            );
        }
        Ok(Some(PendingCopy {
            texture: id,
            buffer: slice.buffer,
            regions,
        }))
    }
}

fn shm_texture(gpu: &Gpu, size: (u32, u32), format: ClientFormat) -> Result<Texture, Error> {
    owned_texture(
        gpu,
        size,
        format,
        vk::ImageUsageFlags::TRANSFER_DST | vk::ImageUsageFlags::SAMPLED,
        Source::Shm,
    )
}

fn owned_texture(
    gpu: &Gpu,
    size: (u32, u32),
    format: ClientFormat,
    usage: vk::ImageUsageFlags,
    source: Source,
) -> Result<Texture, Error> {
    let OwnedImage {
        image,
        view,
        chroma,
        memory,
        ..
    } = OwnedImage::new(gpu, size, format.vk, usage)?;
    Ok(Texture {
        image,
        view,
        chroma,
        memory,
        size,
        format,
        source,
        transform: Transform::Normal,
        video: Video::new(size.1, None, None),
        layout: Layout::Fresh,
        last_used: 0,
        revision: 0,
    })
}
