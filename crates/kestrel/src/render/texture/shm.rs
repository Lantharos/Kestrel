use ash::vk;
use wayland_server::protocol::wl_output::Transform;

use crate::Error;
use crate::gpu::{Gpu, Staging};
use crate::rect::Rect;
use crate::render::texture::{
    ClientFormat, Layout, LostTexture, Source, Texture, TextureId, Textures, create_view,
};

pub(crate) struct ShmUpload<'a> {
    pub(crate) pixels: &'a [u8],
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
    ) -> Result<PendingCopy, Error> {
        let texture = self.get(id);
        let bounds = Rect::new(0, 0, texture.size.0 as i32, texture.size.1 as i32);
        let bytes_per_pixel = texture.format.bytes_per_pixel as usize;
        let damage: Vec<Rect> = if texture.layout == Layout::Fresh {
            vec![bounds]
        } else {
            upload
                .damage
                .iter()
                .map(|rect| rect.intersect(bounds))
                .filter(|rect| !rect.is_empty())
                .collect()
        };
        let total: u64 = damage
            .iter()
            .map(|rect| (rect.width() * rect.height()) as u64 * bytes_per_pixel as u64)
            .sum();
        if total == 0 {
            return Ok(PendingCopy {
                texture: id,
                buffer: vk::Buffer::null(),
                regions: Vec::new(),
            });
        }
        let slice = staging.allocate(gpu, total)?;
        let mut written = 0;
        let mut regions = Vec::with_capacity(damage.len());
        for rect in damage {
            let row_bytes = rect.width() as usize * bytes_per_pixel;
            let start = written;
            if rect.x0 == 0 && row_bytes == upload.stride as usize {
                let len = row_bytes * rect.height() as usize;
                let source = rect.y0 as usize * upload.stride as usize;
                slice.bytes[written..written + len]
                    .copy_from_slice(&upload.pixels[source..source + len]);
                written += len;
            } else {
                for row in rect.y0..rect.y1 {
                    let source =
                        row as usize * upload.stride as usize + rect.x0 as usize * bytes_per_pixel;
                    slice.bytes[written..written + row_bytes]
                        .copy_from_slice(&upload.pixels[source..source + row_bytes]);
                    written += row_bytes;
                }
            }
            regions.push(
                vk::BufferImageCopy::default()
                    .buffer_offset(slice.offset + start as u64)
                    .image_subresource(vk::ImageSubresourceLayers {
                        aspect_mask: vk::ImageAspectFlags::COLOR,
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
        Ok(PendingCopy {
            texture: id,
            buffer: slice.buffer,
            regions,
        })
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
    let device = &gpu.device;
    let image = unsafe {
        device.create_image(
            &vk::ImageCreateInfo::default()
                .image_type(vk::ImageType::TYPE_2D)
                .format(format.vk)
                .extent(vk::Extent3D {
                    width: size.0,
                    height: size.1,
                    depth: 1,
                })
                .mip_levels(1)
                .array_layers(1)
                .samples(vk::SampleCountFlags::TYPE_1)
                .tiling(vk::ImageTiling::OPTIMAL)
                .usage(usage)
                .sharing_mode(vk::SharingMode::EXCLUSIVE)
                .initial_layout(vk::ImageLayout::UNDEFINED),
            None,
        )?
    };
    let requirements = unsafe { device.get_image_memory_requirements(image) };
    let memory = gpu.allocate(
        &vk::MemoryAllocateInfo::default()
            .allocation_size(requirements.size)
            .memory_type_index(
                gpu.memory_type(requirements, vk::MemoryPropertyFlags::DEVICE_LOCAL)?,
            ),
    )?;
    unsafe { device.bind_image_memory(image, memory, 0)? };
    let view = create_view(gpu, image, format.vk)?;
    Ok(Texture {
        image,
        view,
        memory,
        size,
        format,
        source,
        transform: Transform::Normal,
        layout: Layout::Fresh,
        last_used: 0,
        revision: 0,
    })
}
