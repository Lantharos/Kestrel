use std::io::Cursor;

use ash::vk;
use ash::vk::TaggedStructure;

use crate::Error;
use crate::gpu::Gpu;

const SURFACE_SPIRV: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/surface.spv"));
const BLUR_SPIRV: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/blur.spv"));
const SHADOW_SPIRV: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/shadow.spv"));
const RINA_SPIRV: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/rina.spv"));

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct SurfaceDraw {
    pub(crate) output: [f32; 2],
    pub(crate) opacity: f32,
    pub(crate) ignore_alpha: f32,
    pub(crate) destination: [f32; 4],
    pub(crate) source: [f32; 4],
    pub(crate) shape: [f32; 4],
    pub(crate) radius: f32,
    pub(crate) outline: f32,
    pub(crate) round: f32,
    pub(crate) turn: u32,
    pub(crate) spin: [f32; 2],
    pub(crate) clip: [f32; 2],
    pub(crate) see_through: [f32; 2],
    pub(crate) dim: f32,
    pub(crate) black: f32,
    pub(crate) sample: [f32; 4],
}

pub(crate) const SOLID: [f32; 4] = [0.0; 4];

pub(crate) const UPRIGHT: [f32; 2] = [1.0, 0.0];
pub(crate) const UNCLIPPED: [f32; 2] = [0.0, 0.0];

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct BlurPass {
    pub(crate) output: [f32; 2],
    pub(crate) texel: [f32; 2],
    pub(crate) destination: [f32; 4],
    pub(crate) color: [f32; 4],
    pub(crate) shape: [f32; 4],
    pub(crate) radius: f32,
    pub(crate) round: f32,
    pub(crate) blend: [f32; 2],
    pub(crate) shade: f32,
    pub(crate) scale: f32,
    pub(crate) base: [u32; 2],
    pub(crate) bridge: [f32; 4],
    pub(crate) wallpaper_shift: f32,
    pub(crate) tip: f32,
    pub(crate) wallpaper_stretch: f32,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct RinaPass {
    pub(crate) output: [f32; 2],
    pub(crate) texel: [f32; 2],
    pub(crate) destination: [f32; 4],
    pub(crate) shade: [f32; 4],
    pub(crate) slab: [f32; 4],
    pub(crate) bridge: [f32; 4],
    pub(crate) radius: f32,
    pub(crate) round: f32,
    pub(crate) frost: f32,
    pub(crate) scale: f32,
    pub(crate) lenses: [u32; 2],
    pub(crate) base: [u32; 2],
    pub(crate) softness: f32,
    pub(crate) wallpaper_shift: f32,
    pub(crate) tip: f32,
    pub(crate) wallpaper_stretch: f32,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct ShadowPass {
    pub(crate) output: [f32; 2],
    pub(crate) blur: f32,
    pub(crate) alpha: f32,
    pub(crate) destination: [f32; 4],
    pub(crate) shape: [f32; 4],
    pub(crate) hole: [f32; 4],
    pub(crate) radius: f32,
    pub(crate) padding: [f32; 3],
}

pub(crate) struct Pipelines {
    pub(crate) set_layout: vk::DescriptorSetLayout,
    pub(crate) layout: vk::PipelineLayout,
    pub(crate) surface: vk::Pipeline,
    pub(crate) solid: vk::Pipeline,
    pub(crate) video: vk::Pipeline,
    pub(crate) solid_video: vk::Pipeline,
    pub(crate) titlebar: vk::Pipeline,
    pub(crate) tone: vk::Pipeline,
    pub(crate) finish: vk::Pipeline,
    pub(crate) finish_blend: vk::Pipeline,
    pub(crate) down: vk::Pipeline,
    pub(crate) up: vk::Pipeline,
    pub(crate) glass: vk::Pipeline,
    pub(crate) outline: vk::Pipeline,
    pub(crate) maris: vk::Pipeline,
    pub(crate) tint: vk::Pipeline,
    pub(crate) rina: vk::Pipeline,
    pub(crate) shadow: vk::Pipeline,
    pub(crate) sampler: vk::Sampler,
    pub(crate) pixelated: vk::Sampler,
}

impl Pipelines {
    pub(crate) fn new(gpu: &Gpu, format: vk::Format) -> Result<Self, Error> {
        let device = &gpu.device;
        let mut bindings = vec![
            vk::DescriptorSetLayoutBinding::default()
                .binding(0)
                .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                .descriptor_count(1)
                .stage_flags(vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT),
            vk::DescriptorSetLayoutBinding::default()
                .binding(1)
                .descriptor_type(vk::DescriptorType::SAMPLER)
                .descriptor_count(1)
                .stage_flags(vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT),
            vk::DescriptorSetLayoutBinding::default()
                .binding(2)
                .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                .descriptor_count(1)
                .stage_flags(vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT),
            vk::DescriptorSetLayoutBinding::default()
                .binding(3)
                .descriptor_type(vk::DescriptorType::UNIFORM_BUFFER)
                .descriptor_count(1)
                .stage_flags(vk::ShaderStageFlags::FRAGMENT),
        ];
        bindings.extend((4..12).map(|binding| {
            vk::DescriptorSetLayoutBinding::default()
                .binding(binding)
                .descriptor_type(vk::DescriptorType::SAMPLED_IMAGE)
                .descriptor_count(1)
                .stage_flags(vk::ShaderStageFlags::FRAGMENT)
        }));
        let set_layout = unsafe {
            device.create_descriptor_set_layout(
                &vk::DescriptorSetLayoutCreateInfo::default()
                    .flags(vk::DescriptorSetLayoutCreateFlags::PUSH_DESCRIPTOR)
                    .bindings(&bindings),
                None,
            )?
        };
        let constants = [vk::PushConstantRange::default()
            .stage_flags(vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT)
            .size(
                size_of::<SurfaceDraw>()
                    .max(size_of::<BlurPass>())
                    .max(size_of::<RinaPass>())
                    .max(size_of::<ShadowPass>()) as u32,
            )];
        let set_layouts = [set_layout];
        let layout = unsafe {
            device.create_pipeline_layout(
                &vk::PipelineLayoutCreateInfo::default()
                    .set_layouts(&set_layouts)
                    .push_constant_ranges(&constants),
                None,
            )?
        };
        let sampler = |filter| unsafe {
            device.create_sampler(
                &vk::SamplerCreateInfo::default()
                    .mag_filter(filter)
                    .min_filter(filter)
                    .address_mode_u(vk::SamplerAddressMode::CLAMP_TO_EDGE)
                    .address_mode_v(vk::SamplerAddressMode::CLAMP_TO_EDGE)
                    .address_mode_w(vk::SamplerAddressMode::CLAMP_TO_EDGE),
                None,
            )
        };
        let surface_module = shader_module(device, SURFACE_SPIRV)?;
        let surface = stages(
            device,
            layout,
            format,
            surface_module,
            surface_module,
            c"fs_main",
            true,
        );
        let solid = stages(
            device,
            layout,
            format,
            surface_module,
            surface_module,
            c"fs_main",
            false,
        );
        let video = stages(
            device,
            layout,
            format,
            surface_module,
            surface_module,
            c"fs_video",
            true,
        );
        let solid_video = stages(
            device,
            layout,
            format,
            surface_module,
            surface_module,
            c"fs_video",
            false,
        );
        let titlebar = stages(
            device,
            layout,
            format,
            surface_module,
            surface_module,
            c"fs_titlebar",
            true,
        );
        let tone = stages(
            device,
            layout,
            vk::Format::R16G16B16A16_SFLOAT,
            surface_module,
            surface_module,
            c"fs_tone",
            false,
        );
        let finish = stages(
            device,
            layout,
            format,
            surface_module,
            surface_module,
            c"fs_finish",
            false,
        );
        let finish_blend = stages(
            device,
            layout,
            format,
            surface_module,
            surface_module,
            c"fs_finish",
            true,
        );
        unsafe { device.destroy_shader_module(surface_module, None) };
        let (surface, solid) = (surface?, solid?);
        let (video, solid_video) = (video?, solid_video?);
        let (finish, finish_blend) = (finish?, finish_blend?);

        let blur_module = shader_module(device, BLUR_SPIRV)?;
        let down = stages(
            device,
            layout,
            format,
            blur_module,
            blur_module,
            c"fs_down",
            false,
        );
        let up = stages(
            device,
            layout,
            format,
            blur_module,
            blur_module,
            c"fs_up",
            false,
        );
        let glass = stages(
            device,
            layout,
            format,
            blur_module,
            blur_module,
            c"fs_glass",
            true,
        );
        let outline = stages(
            device,
            layout,
            format,
            blur_module,
            blur_module,
            c"fs_outline",
            true,
        );
        let maris = stages(
            device,
            layout,
            format,
            blur_module,
            blur_module,
            c"fs_maris",
            true,
        );
        let tint = stages(
            device,
            layout,
            format,
            blur_module,
            blur_module,
            c"fs_tint",
            true,
        );
        unsafe { device.destroy_shader_module(blur_module, None) };
        let (down, up, glass, outline, maris) = (down?, up?, glass?, outline?, maris?);
        let tint = tint?;

        Ok(Self {
            surface,
            solid,
            video,
            solid_video,
            titlebar: titlebar?,
            tone: tone?,
            finish,
            finish_blend,
            down,
            up,
            glass,
            outline,
            maris,
            tint,
            rina: pipeline(gpu, layout, format, RINA_SPIRV, c"fs_main", true)?,
            shadow: pipeline(gpu, layout, format, SHADOW_SPIRV, c"fs_main", true)?,
            set_layout,
            layout,
            sampler: sampler(vk::Filter::LINEAR)?,
            pixelated: sampler(vk::Filter::NEAREST)?,
        })
    }

    pub(crate) fn destroy(&self, gpu: &Gpu) {
        unsafe {
            for pipeline in [
                self.surface,
                self.solid,
                self.video,
                self.solid_video,
                self.titlebar,
                self.tone,
                self.finish,
                self.finish_blend,
                self.down,
                self.up,
                self.glass,
                self.outline,
                self.maris,
                self.tint,
                self.rina,
                self.shadow,
            ] {
                gpu.device.destroy_pipeline(pipeline, None);
            }
            gpu.device.destroy_sampler(self.sampler, None);
            gpu.device.destroy_sampler(self.pixelated, None);
            gpu.device.destroy_pipeline_layout(self.layout, None);
            gpu.device
                .destroy_descriptor_set_layout(self.set_layout, None);
        }
    }
}

fn shader_module(device: &ash::Device, spirv: &[u8]) -> Result<vk::ShaderModule, Error> {
    let code = ash::util::read_spv(&mut Cursor::new(spirv))?;
    Ok(unsafe {
        device.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&code), None)?
    })
}

fn pipeline(
    gpu: &Gpu,
    layout: vk::PipelineLayout,
    format: vk::Format,
    spirv: &[u8],
    fragment: &std::ffi::CStr,
    blend: bool,
) -> Result<vk::Pipeline, Error> {
    let module = shader_module(&gpu.device, spirv)?;
    let result = stages(&gpu.device, layout, format, module, module, fragment, blend);
    unsafe {
        gpu.device.destroy_shader_module(module, None);
    }
    result
}

pub(super) fn effect(
    device: &ash::Device,
    layout: vk::PipelineLayout,
    code: &[u32],
) -> Result<vk::Pipeline, Error> {
    let vert = ash::util::read_spv(&mut Cursor::new(SURFACE_SPIRV))?;
    unsafe {
        let vertex = device
            .create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&vert), None)?;
        let result = match device
            .create_shader_module(&vk::ShaderModuleCreateInfo::default().code(code), None)
        {
            Ok(module) => {
                let result = stages(
                    device,
                    layout,
                    super::OUTPUT_FORMAT,
                    vertex,
                    module,
                    c"main",
                    true,
                );
                device.destroy_shader_module(module, None);
                result
            }
            Err(e) => Err(e.into()),
        };
        device.destroy_shader_module(vertex, None);
        result
    }
}

fn stages(
    device: &ash::Device,
    layout: vk::PipelineLayout,
    format: vk::Format,
    vertex: vk::ShaderModule,
    module: vk::ShaderModule,
    fragment: &std::ffi::CStr,
    blend: bool,
) -> Result<vk::Pipeline, Error> {
    let stages = [
        vk::PipelineShaderStageCreateInfo::default()
            .stage(vk::ShaderStageFlags::VERTEX)
            .module(vertex)
            .name(if fragment == c"fs_video" {
                c"vs_video"
            } else {
                c"vs_main"
            }),
        vk::PipelineShaderStageCreateInfo::default()
            .stage(vk::ShaderStageFlags::FRAGMENT)
            .module(module)
            .name(fragment),
    ];
    let vertex_input = vk::PipelineVertexInputStateCreateInfo::default();
    let assembly = vk::PipelineInputAssemblyStateCreateInfo::default()
        .topology(vk::PrimitiveTopology::TRIANGLE_STRIP);
    let viewport = vk::PipelineViewportStateCreateInfo::default()
        .viewport_count(1)
        .scissor_count(1);
    let raster = vk::PipelineRasterizationStateCreateInfo::default()
        .polygon_mode(vk::PolygonMode::FILL)
        .cull_mode(vk::CullModeFlags::NONE)
        .line_width(1.0);
    let multisample = vk::PipelineMultisampleStateCreateInfo::default()
        .rasterization_samples(vk::SampleCountFlags::TYPE_1);
    let blend_attachments = [vk::PipelineColorBlendAttachmentState::default()
        .blend_enable(blend)
        .src_color_blend_factor(vk::BlendFactor::ONE)
        .dst_color_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
        .color_blend_op(vk::BlendOp::ADD)
        .src_alpha_blend_factor(vk::BlendFactor::ONE)
        .dst_alpha_blend_factor(vk::BlendFactor::ONE_MINUS_SRC_ALPHA)
        .alpha_blend_op(vk::BlendOp::ADD)
        .color_write_mask(vk::ColorComponentFlags::RGBA)];
    let blend = vk::PipelineColorBlendStateCreateInfo::default().attachments(&blend_attachments);
    let dynamic_states = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR];
    let dynamic = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dynamic_states);
    let formats = [format];
    let mut rendering =
        vk::PipelineRenderingCreateInfo::default().color_attachment_formats(&formats);
    let info = vk::GraphicsPipelineCreateInfo::default()
        .stages(&stages)
        .vertex_input_state(&vertex_input)
        .input_assembly_state(&assembly)
        .viewport_state(&viewport)
        .rasterization_state(&raster)
        .multisample_state(&multisample)
        .color_blend_state(&blend)
        .dynamic_state(&dynamic)
        .layout(layout)
        .push(&mut rendering);
    let pipelines = unsafe {
        device
            .create_graphics_pipelines(vk::PipelineCache::null(), &[info], None)
            .map_err(|(_, error)| error)?
    };

    Ok(pipelines[0])
}
