//! Fixed native pipeline state for the paced renderer shaders. Shader
//! compilation is offline; the game embeds the verified SPIR-V modules.
use super::context::{Context, Result};
use ash::vk;
use deadlib_render_core::{BlendMode, DepthMode};
use std::{io::Cursor, sync::Arc};

pub(super) const BLENDS: [BlendMode; 5] = [
    BlendMode::Alpha,
    BlendMode::Add,
    BlendMode::Multiply,
    BlendMode::Subtract,
    BlendMode::NoEffect,
];
fn blend_index(mode: BlendMode) -> usize {
    match mode {
        BlendMode::Alpha => 0,
        BlendMode::Add => 1,
        BlendMode::Multiply => 2,
        BlendMode::Subtract => 3,
        BlendMode::NoEffect => 4,
    }
}
fn blend_state(mode: BlendMode, alpha: bool) -> vk::PipelineColorBlendAttachmentState {
    use vk::BlendFactor as F;
    use vk::BlendOp as O;
    let (src, dst, alpha_src, alpha_dst, op) = match mode {
        BlendMode::Alpha => (
            F::SRC_ALPHA,
            F::ONE_MINUS_SRC_ALPHA,
            F::ONE,
            F::ONE_MINUS_SRC_ALPHA,
            O::ADD,
        ),
        BlendMode::Add => (F::SRC_ALPHA, F::ONE, F::ONE, F::ONE_MINUS_SRC_ALPHA, O::ADD),
        BlendMode::Multiply => (
            F::DST_COLOR,
            F::ZERO,
            F::ONE,
            F::ONE_MINUS_SRC_ALPHA,
            O::ADD,
        ),
        BlendMode::Subtract => (
            F::SRC_ALPHA,
            F::ONE_MINUS_SRC_ALPHA,
            F::ONE,
            F::ONE_MINUS_SRC_ALPHA,
            O::REVERSE_SUBTRACT,
        ),
        BlendMode::NoEffect => (F::ZERO, F::ONE, F::ZERO, F::ONE, O::ADD),
    };
    let mask = vk::ColorComponentFlags::R | vk::ColorComponentFlags::G | vk::ColorComponentFlags::B;
    vk::PipelineColorBlendAttachmentState::default()
        .blend_enable(true)
        .src_color_blend_factor(src)
        .dst_color_blend_factor(dst)
        .color_blend_op(op)
        .src_alpha_blend_factor(alpha_src)
        .dst_alpha_blend_factor(alpha_dst)
        .alpha_blend_op(op)
        .color_write_mask(if alpha {
            mask | vk::ColorComponentFlags::A
        } else {
            mask
        })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Sprite,
    Yuv,
    Mesh,
    Textured,
}

pub(super) struct Pipelines {
    ctx: Arc<Context>,
    pub(super) texture_layout: vk::DescriptorSetLayout,
    pub(super) layout: vk::PipelineLayout,
    sprites: [vk::Pipeline; 5],
    yuv: [vk::Pipeline; 5],
    meshes: [vk::Pipeline; 5],
    textured: [[vk::Pipeline; 5]; 6],
}
impl Pipelines {
    pub(super) fn new(ctx: Arc<Context>, pass: vk::RenderPass) -> Result<Self> {
        Self::for_pass(ctx, pass, true, false)
    }
    pub(super) fn for_pass(
        ctx: Arc<Context>,
        pass: vk::RenderPass,
        with_depth: bool,
        alpha: bool,
    ) -> Result<Self> {
        let mut result = Self {
            ctx,
            texture_layout: vk::DescriptorSetLayout::null(),
            layout: vk::PipelineLayout::null(),
            sprites: [vk::Pipeline::null(); 5],
            yuv: [vk::Pipeline::null(); 5],
            meshes: [vk::Pipeline::null(); 5],
            textured: [[vk::Pipeline::null(); 5]; 6],
        };
        let device = result.ctx.device();
        let bindings = std::array::from_fn::<_, 5, _>(|i| {
            vk::DescriptorSetLayoutBinding::default()
                .binding(i as u32)
                .descriptor_type(match i {
                    0 => vk::DescriptorType::SAMPLER,
                    4 => vk::DescriptorType::UNIFORM_BUFFER,
                    _ => vk::DescriptorType::SAMPLED_IMAGE,
                })
                .descriptor_count(1)
                .stage_flags(vk::ShaderStageFlags::FRAGMENT)
        });
        result.texture_layout = unsafe {
            device.create_descriptor_set_layout(
                &vk::DescriptorSetLayoutCreateInfo::default().bindings(&bindings),
                None,
            )?
        };
        let layouts = [result.texture_layout; 2];
        let push = [vk::PushConstantRange::default()
            .stage_flags(vk::ShaderStageFlags::VERTEX)
            .size(64)];
        result.layout = unsafe {
            device.create_pipeline_layout(
                &vk::PipelineLayoutCreateInfo::default()
                    .set_layouts(&layouts)
                    .push_constant_ranges(&push),
                None,
            )?
        };
        for kind in [Kind::Sprite, Kind::Yuv, Kind::Mesh, Kind::Textured] {
            let shaders = Shaders::new(Arc::clone(&result.ctx), kind)?;
            let depth_modes = if kind == Kind::Textured && with_depth {
                &DepthMode::ALL[..]
            } else {
                &[DepthMode::Off][..]
            };
            for &depth in depth_modes {
                for (i, blend) in BLENDS.into_iter().enumerate() {
                    let pipeline =
                        result.create(pass, &shaders, kind, depth, blend, with_depth, alpha)?;
                    match kind {
                        Kind::Sprite => result.sprites[i] = pipeline,
                        Kind::Yuv => result.yuv[i] = pipeline,
                        Kind::Mesh => result.meshes[i] = pipeline,
                        Kind::Textured => result.textured[depth as usize][i] = pipeline,
                    }
                }
            }
        }
        Ok(result)
    }
    pub(super) fn get(&self, kind: Kind, depth: DepthMode, blend: BlendMode) -> vk::Pipeline {
        let i = blend_index(blend);
        match kind {
            Kind::Sprite => self.sprites[i],
            Kind::Yuv => self.yuv[i],
            Kind::Mesh => self.meshes[i],
            Kind::Textured => self.textured[depth as usize][i],
        }
    }
    fn create(
        &self,
        pass: vk::RenderPass,
        shaders: &Shaders,
        kind: Kind,
        depth: DepthMode,
        blend: BlendMode,
        with_depth: bool,
        alpha: bool,
    ) -> Result<vk::Pipeline> {
        // The native and WGPU backends already consume the same C-layout
        // upload records. Reuse exactly their vertex attribute descriptions.
        let (sprite_bindings, sprite_attrs) = crate::vertex_input_descriptions_textured_instanced();
        let (mesh_bindings, mesh_attrs) = crate::vertex_input_descriptions_mesh();
        let (tmesh_bindings, tmesh_attrs) = crate::textured_mesh_vertex_input();
        let (bindings, attrs): (&[_], &[_]) = match kind {
            Kind::Sprite | Kind::Yuv => (&sprite_bindings, &sprite_attrs),
            Kind::Mesh => (&mesh_bindings, &mesh_attrs),
            Kind::Textured => (&tmesh_bindings, &tmesh_attrs),
        };
        let vertex = vk::PipelineVertexInputStateCreateInfo::default()
            .vertex_binding_descriptions(bindings)
            .vertex_attribute_descriptions(attrs);
        let stages = [
            vk::PipelineShaderStageCreateInfo::default()
                .stage(vk::ShaderStageFlags::VERTEX)
                .module(shaders.vertex)
                .name(c"vs_main"),
            vk::PipelineShaderStageCreateInfo::default()
                .stage(vk::ShaderStageFlags::FRAGMENT)
                .module(shaders.fragment)
                .name(c"fs_main"),
        ];
        let assembly = vk::PipelineInputAssemblyStateCreateInfo::default()
            .topology(vk::PrimitiveTopology::TRIANGLE_LIST);
        let viewport = vk::PipelineViewportStateCreateInfo::default()
            .viewport_count(1)
            .scissor_count(1);
        let raster = vk::PipelineRasterizationStateCreateInfo::default()
            .front_face(vk::FrontFace::COUNTER_CLOCKWISE)
            .cull_mode(if matches!(kind, Kind::Sprite | Kind::Yuv) {
                vk::CullModeFlags::BACK
            } else {
                vk::CullModeFlags::NONE
            })
            .polygon_mode(vk::PolygonMode::FILL)
            .line_width(1.0);
        let samples = vk::PipelineMultisampleStateCreateInfo::default()
            .rasterization_samples(vk::SampleCountFlags::TYPE_1);
        let depth_state = vk::PipelineDepthStencilStateCreateInfo::default()
            .depth_test_enable(with_depth)
            .depth_write_enable(depth.writes())
            .depth_compare_op(if depth.on_fail() {
                vk::CompareOp::GREATER
            } else if depth.tests() {
                vk::CompareOp::LESS_OR_EQUAL
            } else {
                vk::CompareOp::ALWAYS
            });
        let attachments = [blend_state(blend, alpha)];
        let color = vk::PipelineColorBlendStateCreateInfo::default().attachments(&attachments);
        let dynamic = vk::PipelineDynamicStateCreateInfo::default()
            .dynamic_states(&[vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR]);
        let info = vk::GraphicsPipelineCreateInfo::default()
            .stages(&stages)
            .vertex_input_state(&vertex)
            .input_assembly_state(&assembly)
            .viewport_state(&viewport)
            .rasterization_state(&raster)
            .multisample_state(&samples)
            .depth_stencil_state(&depth_state)
            .color_blend_state(&color)
            .dynamic_state(&dynamic)
            .layout(self.layout)
            .render_pass(pass);
        let device = self.ctx.device();
        match unsafe { device.create_graphics_pipelines(vk::PipelineCache::null(), &[info], None) }
        {
            Ok(pipelines) => Ok(pipelines[0]),
            Err((pipelines, e)) => {
                for p in pipelines {
                    if p != vk::Pipeline::null() {
                        unsafe {
                            device.destroy_pipeline(p, None);
                        }
                    }
                }
                Err(e.into())
            }
        }
    }
}
impl Drop for Pipelines {
    fn drop(&mut self) {
        let device = self.ctx.device();
        unsafe {
            for p in self
                .sprites
                .into_iter()
                .chain(self.yuv)
                .chain(self.meshes)
                .chain(self.textured.into_iter().flatten())
            {
                if p != vk::Pipeline::null() {
                    device.destroy_pipeline(p, None);
                }
            }
            if self.layout != vk::PipelineLayout::null() {
                device.destroy_pipeline_layout(self.layout, None);
            }
            if self.texture_layout != vk::DescriptorSetLayout::null() {
                device.destroy_descriptor_set_layout(self.texture_layout, None);
            }
        }
    }
}
struct Shaders {
    ctx: Arc<Context>,
    vertex: vk::ShaderModule,
    fragment: vk::ShaderModule,
}
impl Shaders {
    fn new(ctx: Arc<Context>, kind: Kind) -> Result<Self> {
        macro_rules! modules {
            ($name:literal) => {
                (
                    include_bytes!(concat!("spirv/", $name, ".vert.spv")).as_slice(),
                    include_bytes!(concat!("spirv/", $name, ".frag.spv")).as_slice(),
                )
            };
        }
        let (vertex, fragment) = match kind {
            Kind::Sprite => modules!("sprite"),
            Kind::Yuv => modules!("yuv"),
            Kind::Mesh => modules!("mesh"),
            Kind::Textured => modules!("tmesh"),
        };
        let mut result = Self {
            ctx,
            vertex: vk::ShaderModule::null(),
            fragment: vk::ShaderModule::null(),
        };
        let device = result.ctx.device();
        let make = |bytes| -> Result<vk::ShaderModule> {
            let words = ash::util::read_spv(&mut Cursor::new(bytes))?;
            Ok(unsafe {
                device.create_shader_module(
                    &vk::ShaderModuleCreateInfo::default().code(&words),
                    None,
                )?
            })
        };
        result.vertex = make(vertex)?;
        result.fragment = make(fragment)?;
        Ok(result)
    }
}
impl Drop for Shaders {
    fn drop(&mut self) {
        let device = self.ctx.device();
        unsafe {
            if self.fragment != vk::ShaderModule::null() {
                device.destroy_shader_module(self.fragment, None);
            }
            if self.vertex != vk::ShaderModule::null() {
                device.destroy_shader_module(self.vertex, None);
            }
        }
    }
}
