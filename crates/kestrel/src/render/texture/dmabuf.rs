use std::os::fd::{AsFd, AsRawFd, IntoRawFd, OwnedFd};

use ash::vk;
use ash::vk::TaggedStructure;

use rustix::fs::{SeekFrom, seek};

use crate::Error;
use crate::gpu::{Gpu, OwnedImage};
use crate::render::texture::{
    CAPTURE_USAGE, ClientFormat, Plane, Source, Texture, TextureId, Textures,
};

const LINEAR: u64 = 0;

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

    fn pictures(&self, format: ClientFormat) -> impl Iterator<Item = (Plane, &[DmabufPlane])> {
        let pictures = format.planes(self.size, 0);
        let each = self.planes.len() / pictures.len();
        pictures.into_iter().zip(self.planes.chunks(each))
    }

    fn laid(&self, gpu: &Gpu, picture: &Plane, plane: &DmabufPlane) -> Laid {
        let pixel = picture.bytes_per_pixel as u32;
        let (above, beside) = (plane.offset / plane.stride, plane.offset % plane.stride);
        let shown = picture.size(self.size);
        let whole = (beside / pixel + shown.0, above + shown.1);
        let reaches_back = picture.step > 1
            && self.modifier == LINEAR
            && gpu.fits(whole).is_ok()
            && beside.is_multiple_of(pixel)
            && whole.0 * pixel <= plane.stride;
        if reaches_back {
            Laid {
                start: 0,
                size: whole,
            }
        } else {
            Laid {
                start: plane.offset,
                size: shown,
            }
        }
    }
}

struct Laid {
    start: u32,
    size: (u32, u32),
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
    let pictures = params
        .pictures(format)
        .map(|(picture, planes)| import_picture(gpu, params, &picture, planes, usage));
    Texture::of(gpu, params.size, format, Source::Dmabuf, pictures)
}

fn import_picture(
    gpu: &Gpu,
    params: &DmabufParams,
    picture: &Plane,
    planes: &[DmabufPlane],
    usage: vk::ImageUsageFlags,
) -> Result<OwnedImage, Error> {
    let laid = params.laid(gpu, picture, &planes[0]);
    if !laid.start.is_multiple_of(gpu.picture_start_step) {
        return Err("the picture starts where the graphics card can't place one".into());
    }
    let mut layouts: Vec<_> = planes
        .iter()
        .map(|plane| vk::SubresourceLayout {
            offset: u64::from(plane.offset),
            row_pitch: u64::from(plane.stride),
            ..Default::default()
        })
        .collect();
    layouts[0].offset = u64::from(laid.start);
    let image = image_over(
        gpu,
        laid.size,
        picture.format,
        params.modifier,
        &layouts,
        usage,
    )?;
    let mut made = OwnedImage {
        image,
        view: vk::ImageView::null(),
        memory: vk::DeviceMemory::null(),
        bytes: 0,
    };
    let shared = params.planes.len() > planes.len() || laid.start > 0;
    if let Err(error) = made.import(gpu, &planes[0], &laid, picture.format, shared) {
        made.destroy(gpu);
        return Err(error);
    }
    Ok(made)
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
    unsafe {
        gpu.device.create_image(
            &vk::ImageCreateInfo::default()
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
                .push(&mut explicit),
            None,
        )
    }
}

impl OwnedImage {
    fn import(
        &mut self,
        gpu: &Gpu,
        plane: &DmabufPlane,
        laid: &Laid,
        format: vk::Format,
        shared: bool,
    ) -> Result<(), Error> {
        let device = &gpu.device;
        let fd = plane.fd.try_clone()?;
        let mut fd_properties = vk::MemoryFdPropertiesKHR::default();
        unsafe {
            gpu.memory_fd.get_memory_fd_properties(
                vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT,
                fd.as_raw_fd(),
                &mut fd_properties,
            )?
        };
        let mut separate = vk::MemoryDedicatedRequirements::default();
        let mut needs = vk::MemoryRequirements2::default().push(&mut separate);
        unsafe {
            device.get_image_memory_requirements2(
                &vk::ImageMemoryRequirementsInfo2::default().image(self.image),
                &mut needs,
            )
        };
        let mut requirements = needs.memory_requirements;
        let length = seek(&fd, SeekFrom::End(0))?;
        let whole = shared && separate.requires_dedicated_allocation == vk::FALSE;
        let size = if whole { length } else { requirements.size };
        let end = u64::from(laid.start) + u64::from(plane.stride) * u64::from(laid.size.1);
        if requirements.size > length || (laid.start > 0 && end > size) {
            return Err("the dmabuf is too small for its picture".into());
        }
        requirements.memory_type_bits &= fd_properties.memory_type_bits;
        let memory_type = gpu.memory_type(requirements, vk::MemoryPropertyFlags::empty())?;
        let mut import = vk::ImportMemoryFdInfoKHR::default()
            .handle_type(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT)
            .fd(fd.as_raw_fd());
        let mut dedicated = vk::MemoryDedicatedAllocateInfo::default().image(if whole {
            vk::Image::null()
        } else {
            self.image
        });
        self.bytes = size;
        self.memory = unsafe {
            device.allocate_memory(
                &vk::MemoryAllocateInfo::default()
                    .allocation_size(size)
                    .memory_type_index(memory_type)
                    .push(&mut import)
                    .push(&mut dedicated),
                None,
            )?
        };
        let _ = fd.into_raw_fd();
        unsafe { device.bind_image_memory(self.image, self.memory, 0)? };
        self.view = gpu.view_of(self.image, format)?;
        Ok(())
    }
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
