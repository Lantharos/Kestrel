use ash::vk;
use ash::vk::TaggedStructure;

use super::{Gpu, color_range};
use crate::Error;

const TWO_PLANES: vk::Format = vk::Format::G8_B8R8_2PLANE_420_UNORM;
const LUMA: vk::Format = vk::Format::R8_UNORM;
const CHROMA: vk::Format = vk::Format::R8G8_UNORM;

pub(crate) fn view_formats(format: vk::Format) -> vk::ImageFormatListCreateInfo<'static> {
    let formats: &[vk::Format] = if format == TWO_PLANES {
        &[TWO_PLANES, LUMA, CHROMA]
    } else {
        &[]
    };
    vk::ImageFormatListCreateInfo::default().view_formats(formats)
}

pub(crate) fn view_flags(format: vk::Format) -> vk::ImageCreateFlags {
    if format == TWO_PLANES {
        vk::ImageCreateFlags::MUTABLE_FORMAT
    } else {
        vk::ImageCreateFlags::empty()
    }
}

type Views = (vk::ImageView, Option<vk::ImageView>);

pub(crate) struct OwnedImage {
    pub(crate) image: vk::Image,
    pub(crate) view: vk::ImageView,
    pub(crate) chroma: Option<vk::ImageView>,
    pub(crate) memory: vk::DeviceMemory,
    pub(crate) bytes: u64,
}

impl OwnedImage {
    pub(crate) fn new(
        gpu: &Gpu,
        size: (u32, u32),
        format: vk::Format,
        usage: vk::ImageUsageFlags,
    ) -> Result<Self, Error> {
        gpu.fits(size)?;
        let mut views = view_formats(format);
        let image = unsafe {
            gpu.device.create_image(
                &vk::ImageCreateInfo::default()
                    .flags(view_flags(format))
                    .image_type(vk::ImageType::TYPE_2D)
                    .format(format)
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
                    .initial_layout(vk::ImageLayout::UNDEFINED)
                    .push(&mut views),
                None,
            )?
        };
        let mut made = Self {
            image,
            view: vk::ImageView::null(),
            chroma: None,
            memory: vk::DeviceMemory::null(),
            bytes: 0,
        };
        if let Err(error) = made.back(gpu, format) {
            made.destroy(gpu);
            return Err(error);
        }
        Ok(made)
    }

    fn back(&mut self, gpu: &Gpu, format: vk::Format) -> Result<(), Error> {
        let requirements = unsafe { gpu.device.get_image_memory_requirements(self.image) };
        self.bytes = requirements.size;
        (self.memory, _) = gpu.allocate_for(
            requirements,
            &[
                vk::MemoryPropertyFlags::DEVICE_LOCAL,
                vk::MemoryPropertyFlags::empty(),
            ],
        )?;
        unsafe {
            gpu.device.bind_image_memory(self.image, self.memory, 0)?;
        }
        (self.view, self.chroma) = gpu.views_of(self.image, format)?;
        Ok(())
    }

    fn destroy(&self, gpu: &Gpu) {
        gpu.destroy_views((self.view, self.chroma));
        unsafe { gpu.device.destroy_image(self.image, None) };
        gpu.free(self.memory);
    }
}

impl Gpu {
    pub(crate) fn fits(&self, (width, height): (u32, u32)) -> Result<(), Error> {
        if width.max(height) > self.largest_image {
            return Err(format!("a {width}x{height} image is larger than the GPU allows").into());
        }
        Ok(())
    }

    pub(crate) fn views_of(
        &self,
        image: vk::Image,
        format: vk::Format,
    ) -> Result<Views, vk::Result> {
        if format != TWO_PLANES {
            return Ok((self.view_of(image, format)?, None));
        }
        let luma = self.plane_view(image, LUMA, vk::ImageAspectFlags::PLANE_0)?;
        match self.plane_view(image, CHROMA, vk::ImageAspectFlags::PLANE_1) {
            Ok(chroma) => Ok((luma, Some(chroma))),
            Err(error) => {
                unsafe { self.device.destroy_image_view(luma, None) };
                Err(error)
            }
        }
    }

    pub(crate) fn destroy_views(&self, (view, chroma): Views) {
        for view in [view].into_iter().chain(chroma) {
            unsafe { self.device.destroy_image_view(view, None) };
        }
    }

    pub(crate) fn view_of(
        &self,
        image: vk::Image,
        format: vk::Format,
    ) -> Result<vk::ImageView, vk::Result> {
        self.plane_view(image, format, vk::ImageAspectFlags::COLOR)
    }

    fn plane_view(
        &self,
        image: vk::Image,
        format: vk::Format,
        aspect: vk::ImageAspectFlags,
    ) -> Result<vk::ImageView, vk::Result> {
        unsafe {
            self.device.create_image_view(
                &vk::ImageViewCreateInfo::default()
                    .image(image)
                    .view_type(vk::ImageViewType::TYPE_2D)
                    .format(format)
                    .subresource_range(color_range().aspect_mask(aspect)),
                None,
            )
        }
    }
}
