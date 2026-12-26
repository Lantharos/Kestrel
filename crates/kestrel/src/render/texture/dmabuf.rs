use std::os::fd::{AsFd, AsRawFd, IntoRawFd, OwnedFd};

use ash::vk;
use ash::vk::TaggedStructure;
use wayland_server::protocol::wl_output::Transform;

use rustix::fs::{SeekFrom, seek};

use crate::Error;
use crate::gpu::{Gpu, view_flags, view_formats};
use crate::render::texture::{
    CAPTURE_USAGE, ClientFormat, Layout, Source, Texture, TextureId, Textures, Video,
};

pub(super) const LINEAR: u64 = 0;

pub(crate) struct DmabufPlane {
    pub(crate) fd: OwnedFd,
    pub(crate) offset: u32,
    pub(crate) stride: u32,
}

pub(crate) struct DmabufParams {
    pub(crate) size: (u32, u32),
    pub(crate) fourcc: u32,
    pub(crate) modifier: u64,
    pub(crate) bottom_up: bool,
    pub(crate) planes: Vec<DmabufPlane>,
}

impl DmabufParams {
    pub(crate) fn reaches_past_its_end(&self, format: ClientFormat) -> Result<bool, Error> {
        if self.modifier != LINEAR {
            return Ok(false);
        }
        let length = seek(&self.planes[0].fd, SeekFrom::End(0))?;
        Ok(format
            .planes(self.size, 0)
            .iter()
            .zip(&self.planes)
            .any(|(part, plane)| {
                let rows = u64::from(self.size.1 / part.step as u32);
                u64::from(plane.offset) + u64::from(plane.stride) * rows > length
            }))
    }

    fn holds_whole_rows(&self, format: ClientFormat) -> bool {
        format
            .planes(self.size, 0)
            .iter()
            .zip(&self.planes)
            .all(|(part, plane)| {
                let pixel = part.bytes_per_pixel as u64;
                let row = u64::from(self.size.0 / part.step as u32) * pixel;
                let stride = u64::from(plane.stride);
                stride >= row && stride.is_multiple_of(pixel)
            })
    }
}

impl Textures {
    pub(crate) fn import_dmabuf(
        &mut self,
        gpu: &Gpu,
        params: &DmabufParams,
    ) -> Result<TextureId, Error> {
        Ok(self.insert(import(gpu, params, vk::ImageUsageFlags::SAMPLED)?))
    }

    pub(crate) fn restore_dmabuf(
        &mut self,
        gpu: &Gpu,
        id: TextureId,
        params: &DmabufParams,
    ) -> Result<(), Error> {
        self.place(id, import(gpu, params, vk::ImageUsageFlags::SAMPLED)?);
        Ok(())
    }
}

pub(crate) fn import_capture_target(gpu: &Gpu, params: &DmabufParams) -> Result<Texture, Error> {
    import(gpu, params, CAPTURE_USAGE)
}

pub(crate) fn import(
    gpu: &Gpu,
    params: &DmabufParams,
    usage: vk::ImageUsageFlags,
) -> Result<Texture, Error> {
    let format = ClientFormat::from_fourcc(params.fourcc).ok_or("unsupported dmabuf format")?;
    gpu.fits(params.size)?;
    if !format.holds(params.size) {
        return Err("the picture's sides must be even".into());
    }
    if !params.holds_whole_rows(format) {
        return Err("the dmabuf's rows are shorter than its picture's".into());
    }
    if !shares_one_buffer(&params.planes)? {
        return Err("dmabuf planes from separate buffers are not supported".into());
    }
    let device = &gpu.device;
    let layouts: Vec<_> = params
        .planes
        .iter()
        .map(|plane| layout(plane.offset, plane.stride))
        .collect();
    let image = image_over(
        gpu,
        params.size,
        format.vk,
        params.modifier,
        &layouts,
        usage,
    )?;
    let memory = match import_memory(gpu, image, params) {
        Ok(memory) => memory,
        Err(error) => {
            unsafe { device.destroy_image(image, None) };
            return Err(error);
        }
    };
    let (view, chroma) = match gpu.views_of(image, format.vk) {
        Ok(views) => views,
        Err(error) => {
            unsafe { device.destroy_image(image, None) };
            gpu.free(memory);
            return Err(error.into());
        }
    };
    Ok(Texture {
        image,
        view,
        chroma,
        memory,
        size: params.size,
        format,
        source: Source::Dmabuf,
        transform: Transform::Normal,
        video: Video::new(params.size.1, None, None),
        layout: Layout::Fresh,
        last_used: 0,
        revision: 0,
    })
}

fn layout(offset: u32, stride: u32) -> vk::SubresourceLayout {
    vk::SubresourceLayout {
        offset: u64::from(offset),
        row_pitch: u64::from(stride),
        ..Default::default()
    }
}

fn image_over(
    gpu: &Gpu,
    (width, height): (u32, u32),
    format: vk::Format,
    modifier: u64,
    layouts: &[vk::SubresourceLayout],
    usage: vk::ImageUsageFlags,
) -> Result<vk::Image, vk::Result> {
    let mut explicit = vk::ImageDrmFormatModifierExplicitCreateInfoEXT::default()
        .drm_format_modifier(modifier)
        .plane_layouts(layouts);
    let mut external = vk::ExternalMemoryImageCreateInfo::default()
        .handle_types(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
    let mut views = view_formats(format);
    unsafe {
        gpu.device.create_image(
            &vk::ImageCreateInfo::default()
                .flags(view_flags(format))
                .image_type(vk::ImageType::TYPE_2D)
                .format(format)
                .extent(vk::Extent3D {
                    width,
                    height,
                    depth: 1,
                })
                .mip_levels(1)
                .array_layers(1)
                .samples(vk::SampleCountFlags::TYPE_1)
                .tiling(vk::ImageTiling::DRM_FORMAT_MODIFIER_EXT)
                .usage(usage)
                .sharing_mode(vk::SharingMode::EXCLUSIVE)
                .initial_layout(vk::ImageLayout::UNDEFINED)
                .push(&mut external)
                .push(&mut explicit)
                .push(&mut views),
            None,
        )
    }
}

pub(super) fn keeps_video_planes_together(gpu: &Gpu, format: vk::Format) -> bool {
    const SIDE: u32 = 64;
    const STRIDE: u32 = 256;
    let layouts = [layout(0, STRIDE), layout(STRIDE * SIDE, STRIDE)];
    let usage = vk::ImageUsageFlags::SAMPLED;
    let Ok(image) = image_over(gpu, (SIDE, SIDE), format, LINEAR, &layouts, usage) else {
        return false;
    };
    let requirements = unsafe { gpu.device.get_image_memory_requirements(image) };
    unsafe { gpu.device.destroy_image(image, None) };
    requirements.size <= u64::from(STRIDE * SIDE / 2 * 3)
}

fn import_memory(
    gpu: &Gpu,
    image: vk::Image,
    params: &DmabufParams,
) -> Result<vk::DeviceMemory, Error> {
    let device = &gpu.device;
    let fd = params.planes[0].fd.try_clone()?;
    let mut fd_properties = vk::MemoryFdPropertiesKHR::default();
    unsafe {
        gpu.memory_fd.get_memory_fd_properties(
            vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT,
            fd.as_raw_fd(),
            &mut fd_properties,
        )?
    };
    let mut requirements = unsafe { device.get_image_memory_requirements(image) };
    if requirements.size > seek(&fd, SeekFrom::End(0))? {
        return Err("the dmabuf is too small for its picture".into());
    }
    requirements.memory_type_bits &= fd_properties.memory_type_bits;
    let memory_type = gpu.memory_type(requirements, vk::MemoryPropertyFlags::empty())?;
    let mut import = vk::ImportMemoryFdInfoKHR::default()
        .handle_type(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT)
        .fd(fd.as_raw_fd());
    let mut dedicated = vk::MemoryDedicatedAllocateInfo::default().image(image);
    let memory = unsafe {
        device.allocate_memory(
            &vk::MemoryAllocateInfo::default()
                .allocation_size(requirements.size)
                .memory_type_index(memory_type)
                .push(&mut import)
                .push(&mut dedicated),
            None,
        )?
    };
    let _ = fd.into_raw_fd();
    if let Err(error) = unsafe { device.bind_image_memory(image, memory, 0) } {
        unsafe { device.free_memory(memory, None) };
        return Err(error.into());
    }
    Ok(memory)
}

fn shares_one_buffer(planes: &[DmabufPlane]) -> Result<bool, Error> {
    let first = rustix::fs::fstat(planes[0].fd.as_fd())?;
    for plane in &planes[1..] {
        let stat = rustix::fs::fstat(plane.fd.as_fd())?;
        if (stat.st_dev, stat.st_ino) != (first.st_dev, first.st_ino) {
            return Ok(false);
        }
    }
    Ok(true)
}
