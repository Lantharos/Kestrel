use ash::vk;
use ash::vk::TaggedStructure;

use crate::Error;
use crate::gpu::Gpu;
use crate::render::CANVAS;

const DRM_FORMAT_MOD_INVALID: u64 = 0x00ff_ffff_ffff_ffff;
const RENDERABLE: vk::FormatFeatureFlags = vk::FormatFeatureFlags::from_raw(
    vk::FormatFeatureFlags::COLOR_ATTACHMENT.as_raw()
        | vk::FormatFeatureFlags::COLOR_ATTACHMENT_BLEND.as_raw()
        | vk::FormatFeatureFlags::SAMPLED_IMAGE_FILTER_LINEAR.as_raw()
        | vk::FormatFeatureFlags::TRANSFER_SRC.as_raw(),
);

#[derive(Clone, Copy)]
pub(crate) struct Modifier {
    pub(crate) value: u64,
    pub(crate) planes: u32,
}

pub(crate) struct OutputFormat {
    pub(crate) fourcc: u32,
    pub(crate) vk: vk::Format,
    pub(crate) modifiers: Vec<Modifier>,
    pub(super) usage: vk::ImageUsageFlags,
}

impl OutputFormat {
    pub(crate) fn choose(gpu: &Gpu, fourcc: u32, offered: &[(u32, u64)]) -> Result<Self, Error> {
        let format = vk::Format::B8G8R8A8_UNORM;
        let properties = modifier_properties(gpu, format);
        for (features, usage) in [
            (RENDERABLE, CANVAS),
            (
                vk::FormatFeatureFlags::TRANSFER_DST,
                vk::ImageUsageFlags::TRANSFER_DST,
            ),
        ] {
            let supported: Vec<_> = properties
                .iter()
                .filter(|entry| {
                    entry.drm_format_modifier != DRM_FORMAT_MOD_INVALID
                        && entry.drm_format_modifier_tiling_features.contains(features)
                        && exportable(gpu, format, entry.drm_format_modifier, usage)
                })
                .map(|entry| Modifier {
                    value: entry.drm_format_modifier,
                    planes: entry.drm_format_modifier_plane_count,
                })
                .collect();
            let modifiers = if offered.is_empty() {
                supported
            } else {
                offered_modifiers(fourcc, offered, &supported)
            };
            if !modifiers.is_empty() {
                return Ok(Self {
                    fourcc,
                    vk: format,
                    modifiers,
                    usage,
                });
            }
        }
        Err("the display offers no layout this GPU can present to".into())
    }

    pub(super) fn modifier_values(&self) -> impl Iterator<Item = u64> {
        self.modifiers.iter().map(|modifier| modifier.value)
    }

    pub(crate) fn planes(&self, value: u64) -> u32 {
        self.modifiers
            .iter()
            .find(|modifier| modifier.value == value)
            .map_or(1, |modifier| modifier.planes)
    }
}

fn offered_modifiers(fourcc: u32, offered: &[(u32, u64)], supported: &[Modifier]) -> Vec<Modifier> {
    let mut modifiers: Vec<Modifier> = Vec::new();
    for &(offered_fourcc, value) in offered {
        if offered_fourcc != fourcc || modifiers.iter().any(|known| known.value == value) {
            continue;
        }
        if let Some(&modifier) = supported.iter().find(|modifier| modifier.value == value) {
            modifiers.push(modifier);
        }
    }
    modifiers
}

fn modifier_properties(gpu: &Gpu, format: vk::Format) -> Vec<vk::DrmFormatModifierPropertiesEXT> {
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
}

fn exportable(gpu: &Gpu, format: vk::Format, modifier: u64, usage: vk::ImageUsageFlags) -> bool {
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
            .contains(vk::ExternalMemoryFeatureFlags::EXPORTABLE)
}
