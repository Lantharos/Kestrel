use ash::vk;
use ash::vk::TaggedStructure;

use crate::gpu::Gpu;

const DRM_FORMAT_MOD_INVALID: u64 = 0x00ff_ffff_ffff_ffff;
pub(crate) const SHM_ARGB8888: u32 = 0;
pub(crate) const SHM_XRGB8888: u32 = 1;
pub(crate) const CAPTURE_USAGE: vk::ImageUsageFlags = vk::ImageUsageFlags::from_raw(
    vk::ImageUsageFlags::COLOR_ATTACHMENT.as_raw() | vk::ImageUsageFlags::TRANSFER_DST.as_raw(),
);
const CAPTURE_FEATURES: vk::FormatFeatureFlags = vk::FormatFeatureFlags::from_raw(
    vk::FormatFeatureFlags::COLOR_ATTACHMENT.as_raw()
        | vk::FormatFeatureFlags::COLOR_ATTACHMENT_BLEND.as_raw()
        | vk::FormatFeatureFlags::TRANSFER_DST.as_raw(),
);

#[derive(Clone, Copy)]
pub(crate) struct ClientFormat {
    pub(crate) fourcc: u32,
    pub(crate) vk: vk::Format,
    pub(crate) opaque: bool,
    pub(crate) bytes_per_pixel: u32,
    pub(crate) video: bool,
}

const fn format(
    code: &[u8; 4],
    vk: vk::Format,
    opaque: bool,
    bytes_per_pixel: u32,
) -> ClientFormat {
    ClientFormat {
        fourcc: u32::from_le_bytes(*code),
        vk,
        opaque,
        bytes_per_pixel,
        video: false,
    }
}

const CLIENT_FORMATS: [ClientFormat; 11] = [
    format(b"AR24", vk::Format::B8G8R8A8_UNORM, false, 4),
    format(b"XR24", vk::Format::B8G8R8A8_UNORM, true, 4),
    format(b"AB24", vk::Format::R8G8B8A8_UNORM, false, 4),
    format(b"XB24", vk::Format::R8G8B8A8_UNORM, true, 4),
    format(b"AR30", vk::Format::A2R10G10B10_UNORM_PACK32, false, 4),
    format(b"XR30", vk::Format::A2R10G10B10_UNORM_PACK32, true, 4),
    format(b"AB30", vk::Format::A2B10G10R10_UNORM_PACK32, false, 4),
    format(b"XB30", vk::Format::A2B10G10R10_UNORM_PACK32, true, 4),
    format(b"AB4H", vk::Format::R16G16B16A16_SFLOAT, false, 8),
    format(b"XB4H", vk::Format::R16G16B16A16_SFLOAT, true, 8),
    ClientFormat {
        video: true,
        ..format(b"NV12", vk::Format::R8_UNORM, true, 1)
    },
];

impl ClientFormat {
    pub(crate) fn holds(&self, (width, height): (u32, u32)) -> bool {
        !self.video || (width.is_multiple_of(2) && height.is_multiple_of(2))
    }

    pub(crate) fn planes(&self, size: (u32, u32), stride: u32) -> Vec<Plane> {
        let plane = |format, step, offset, bytes_per_pixel| Plane {
            format,
            step,
            offset,
            bytes_per_pixel,
        };
        if self.video {
            vec![
                plane(self.vk, 1, 0, 1),
                plane(
                    vk::Format::R8G8_UNORM,
                    2,
                    stride as usize * size.1 as usize,
                    2,
                ),
            ]
        } else {
            vec![plane(self.vk, 1, 0, self.bytes_per_pixel as usize)]
        }
    }

    pub(crate) fn rows(&self, height: u32) -> u32 {
        if self.video { height / 2 * 3 } else { height }
    }

    pub(crate) fn from_fourcc(fourcc: u32) -> Option<Self> {
        CLIENT_FORMATS
            .into_iter()
            .find(|format| format.fourcc == fourcc)
    }

    pub(crate) fn from_shm(code: u32) -> Option<Self> {
        match code {
            SHM_ARGB8888 => Self::from_fourcc(u32::from_le_bytes(*b"AR24")),
            SHM_XRGB8888 => Self::from_fourcc(u32::from_le_bytes(*b"XR24")),
            fourcc => Self::from_fourcc(fourcc),
        }
    }

    pub(crate) fn shm_codes() -> impl Iterator<Item = u32> {
        [SHM_ARGB8888, SHM_XRGB8888]
            .into_iter()
            .chain(CLIENT_FORMATS[2..].iter().map(|format| format.fourcc))
    }
}

pub(crate) struct Plane {
    pub(crate) format: vk::Format,
    pub(crate) step: i32,
    pub(crate) offset: usize,
    pub(crate) bytes_per_pixel: usize,
}

impl Plane {
    pub(super) fn size(&self, (width, height): (u32, u32)) -> (u32, u32) {
        let step = self.step as u32;
        (width / step, height / step)
    }
}

#[derive(Clone, Copy)]
pub(crate) struct ImportableModifier {
    pub(crate) fourcc: u32,
    pub(crate) modifier: u64,
    pub(crate) planes: u32,
    pub(crate) video: bool,
}

pub(crate) fn importable_modifiers(gpu: &Gpu) -> Vec<ImportableModifier> {
    CLIENT_FORMATS
        .iter()
        .filter(|format| {
            gpu.virgl_formats
                .as_ref()
                .is_none_or(|formats| formats.supports(format.fourcc))
        })
        .flat_map(|format| {
            let pictures = format.planes((0, 0), 0);
            let mut shared = sampled_modifiers(gpu, pictures[0].format);
            for picture in &pictures[1..] {
                let others = sampled_modifiers(gpu, picture.format);
                shared.retain(|known| known.1 == 1 && others.contains(known));
            }
            let count = pictures.len() as u32;
            shared
                .into_iter()
                .map(move |(modifier, planes)| ImportableModifier {
                    fourcc: format.fourcc,
                    modifier,
                    planes: planes * count,
                    video: format.video,
                })
        })
        .collect()
}

fn sampled_modifiers(gpu: &Gpu, format: vk::Format) -> Vec<(u64, u32)> {
    let mut modifiers = modifiers_with(
        gpu,
        format,
        vk::FormatFeatureFlags::SAMPLED_IMAGE_FILTER_LINEAR,
    );
    modifiers
        .retain(|&(modifier, _)| importable(gpu, format, modifier, vk::ImageUsageFlags::SAMPLED));
    modifiers
}

pub(crate) fn capture_modifiers(gpu: &Gpu) -> Vec<u64> {
    let format = vk::Format::B8G8R8A8_UNORM;
    modifiers_with(gpu, format, CAPTURE_FEATURES)
        .into_iter()
        .filter(|&(modifier, planes)| {
            planes == 1 && importable(gpu, format, modifier, CAPTURE_USAGE)
        })
        .map(|(modifier, _)| modifier)
        .collect()
}

fn modifiers_with(
    gpu: &Gpu,
    format: vk::Format,
    features: vk::FormatFeatureFlags,
) -> Vec<(u64, u32)> {
    let mut list = vk::DrmFormatModifierPropertiesListEXT::default();
    unsafe {
        gpu.instance.get_physical_device_format_properties2(
            gpu.physical,
            format,
            &mut vk::FormatProperties2::default().push(&mut list),
        )
    };
    let mut properties = vec![
        vk::DrmFormatModifierPropertiesEXT::default();
        list.drm_format_modifier_count as usize
    ];
    list.p_drm_format_modifier_properties = properties.as_mut_ptr();
    unsafe {
        gpu.instance.get_physical_device_format_properties2(
            gpu.physical,
            format,
            &mut vk::FormatProperties2::default().push(&mut list),
        )
    };
    properties.truncate(list.drm_format_modifier_count as usize);
    properties
        .into_iter()
        .filter(|properties| {
            properties.drm_format_modifier != DRM_FORMAT_MOD_INVALID
                && properties
                    .drm_format_modifier_tiling_features
                    .contains(features)
        })
        .map(|properties| {
            (
                properties.drm_format_modifier,
                properties.drm_format_modifier_plane_count,
            )
        })
        .collect()
}

fn importable(gpu: &Gpu, format: vk::Format, modifier: u64, usage: vk::ImageUsageFlags) -> bool {
    let mut external_info = vk::PhysicalDeviceExternalImageFormatInfo::default()
        .handle_type(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
    let mut modifier_info = vk::PhysicalDeviceImageDrmFormatModifierInfoEXT::default()
        .drm_format_modifier(modifier)
        .sharing_mode(vk::SharingMode::EXCLUSIVE);
    let info = vk::PhysicalDeviceImageFormatInfo2::default()
        .format(format)
        .ty(vk::ImageType::TYPE_2D)
        .tiling(vk::ImageTiling::DRM_FORMAT_MODIFIER_EXT)
        .usage(usage)
        .push(&mut external_info)
        .push(&mut modifier_info);
    let mut external = vk::ExternalImageFormatProperties::default();
    let supported = unsafe {
        gpu.instance.get_physical_device_image_format_properties2(
            gpu.physical,
            &info,
            &mut vk::ImageFormatProperties2::default().push(&mut external),
        )
    };
    supported.is_ok()
        && external
            .external_memory_properties
            .external_memory_features
            .contains(vk::ExternalMemoryFeatureFlags::IMPORTABLE)
}
