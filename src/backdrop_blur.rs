use bevy::{
    asset::RenderAssetUsages,
    core_pipeline::{Core3d, Core3dSystems, FullscreenShader},
    image::ImageSampler,
    prelude::*,
    render::{
        Render, RenderApp, RenderStartup, RenderSystems,
        camera::ExtractedCamera,
        extract_resource::{ExtractResource, ExtractResourcePlugin},
        render_asset::RenderAssets,
        render_resource::{
            AddressMode, BindGroup, BindGroupEntries, BindGroupLayoutDescriptor,
            BindGroupLayoutEntries, CachedRenderPipelineId, ColorTargetState, ColorWrites,
            DynamicUniformBuffer, Extent3d, FilterMode, FragmentState, LoadOp, MipmapFilterMode,
            Operations, PipelineCache, RenderPassColorAttachment, RenderPassDescriptor,
            RenderPipelineDescriptor, Sampler, SamplerBindingType, SamplerDescriptor, ShaderStages,
            ShaderType, StoreOp, Texture, TextureDescriptor, TextureDimension, TextureFormat,
            TextureSampleType, TextureUsages, TextureView, TextureViewDescriptor,
            TextureViewId,
            binding_types::{sampler, texture_2d, uniform_buffer},
        },
        renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery},
        texture::GpuImage,
        view::ViewTarget,
    },
};
use bevy_egui::{EguiTextureHandle, EguiUserTextures, egui};

const BLUR_SHADER_WGSL: &str = include_str!("../assets/shaders/backdrop_blur.wgsl");
const BLUR_TARGET_FORMAT: TextureFormat = TextureFormat::Rgba8UnormSrgb;
const BLUR_DOWNSAMPLE: u32 = 4;

/// Registers the multi-pass GPU Gaussian backdrop blur (`blur = 50`) executed after 3D post-processing
/// and before `bevy_egui::render::egui_pass`.
pub struct BackdropBlurPlugin;

impl Plugin for BackdropBlurPlugin {
    fn build(&self, app: &mut App) {
        let shader_handle = app
            .world_mut()
            .resource_mut::<Assets<Shader>>()
            .add(Shader::from_wgsl(
                BLUR_SHADER_WGSL,
                "shredder/backdrop_blur.wgsl",
            ));

        app.add_plugins(ExtractResourcePlugin::<BlurBackdropTarget>::default())
            .add_systems(Startup, setup_blur_backdrop_image)
            .add_systems(Update, sync_blur_backdrop_size);

        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };

        render_app
            .insert_resource(BlurShaderHandle(shader_handle))
            .init_resource::<BlurBuffers>()
            .init_resource::<BlurUniforms>()
            .add_systems(RenderStartup, init_blur_pipeline)
            .add_systems(
                Render,
                prepare_blur_buffers.in_set(RenderSystems::PrepareResources),
            )
            .add_systems(
                Core3d,
                backdrop_blur_pass
                    .after(Core3dSystems::PostProcess)
                    .before(bevy_egui::render::egui_pass),
            );
    }
}

#[derive(Resource, Clone)]
struct BlurShaderHandle(Handle<Shader>);

/// Main-world handle and egui texture id of the live blurred 3D viewport texture.
#[derive(Resource, Clone, ExtractResource)]
#[extract_app(RenderApp)]
pub struct BlurBackdropTarget {
    pub image: Handle<Image>,
    pub egui_tex_id: egui::TextureId,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, ShaderType)]
struct BlurParams {
    step_and_mode: Vec4,
}

#[derive(Resource, Default)]
struct BlurUniforms {
    buffer: DynamicUniformBuffer<BlurParams>,
}

#[derive(Resource)]
struct BlurPipeline {
    layout: BindGroupLayoutDescriptor,
    sampler: Sampler,
    pipeline_id: CachedRenderPipelineId,
}

#[derive(Resource, Default)]
struct BlurBuffers {
    width: u32,
    height: u32,
    ping_tex: Option<Texture>,
    ping_view: Option<TextureView>,
    pong_tex: Option<Texture>,
    pong_view: Option<TextureView>,
    cached_uniform_key: Option<(u32, u32, u32, u32, bool)>,
    off0: u32,
    hv_offsets: [(u32, u32); 2],
    bg_ping: Option<BindGroup>,
    bg_pong: Option<BindGroup>,
    bg_main_slots: [(Option<TextureViewId>, Option<BindGroup>); 2],
    bg_main_next_slot: usize,
}

fn setup_blur_backdrop_image(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    mut egui_user_textures: ResMut<EguiUserTextures>,
    window: Single<&Window>,
) {
    let bw = (window.physical_width() / BLUR_DOWNSAMPLE).max(64);
    let bh = (window.physical_height() / BLUR_DOWNSAMPLE).max(64);
    let image = make_blur_image(bw, bh);
    let handle = images.add(image);
    let egui_tex_id = egui_user_textures.add_image(EguiTextureHandle::Strong(handle.clone()));

    commands.insert_resource(BlurBackdropTarget {
        image: handle,
        egui_tex_id,
        width: bw,
        height: bh,
    });
}

fn sync_blur_backdrop_size(
    window: Single<&Window>,
    mut target: ResMut<BlurBackdropTarget>,
    mut images: ResMut<Assets<Image>>,
) {
    let bw = (window.physical_width() / BLUR_DOWNSAMPLE).max(64);
    let bh = (window.physical_height() / BLUR_DOWNSAMPLE).max(64);
    if target.width == bw && target.height == bh {
        return;
    }

    if let Some(mut img) = images.get_mut(&target.image) {
        *img = make_blur_image(bw, bh);
        target.width = bw;
        target.height = bh;
    }
}

fn make_blur_image(width: u32, height: u32) -> Image {
    let size = Extent3d {
        width,
        height,
        depth_or_array_layers: 1,
    };
    let mut img = Image {
        texture_descriptor: TextureDescriptor {
            label: Some("shredder_blur_backdrop"),
            size,
            dimension: TextureDimension::D2,
            format: BLUR_TARGET_FORMAT,
            mip_level_count: 1,
            sample_count: 1,
            usage: TextureUsages::TEXTURE_BINDING | TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        },
        sampler: ImageSampler::linear(),
        asset_usage: RenderAssetUsages::RENDER_WORLD | RenderAssetUsages::MAIN_WORLD,
        ..default()
    };
    img.resize(size);
    img
}

fn init_blur_pipeline(
    mut commands: Commands,
    render_device: Res<RenderDevice>,
    pipeline_cache: Res<PipelineCache>,
    fullscreen_shader: Res<FullscreenShader>,
    shader_handle: Res<BlurShaderHandle>,
) {
    let layout = BindGroupLayoutDescriptor::new(
        "shredder_blur_bind_group_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                texture_2d(TextureSampleType::Float { filterable: true }),
                sampler(SamplerBindingType::Filtering),
                uniform_buffer::<BlurParams>(true),
            ),
        ),
    );

    let sampler = render_device.create_sampler(&SamplerDescriptor {
        label: Some("shredder_blur_sampler"),
        mag_filter: FilterMode::Linear,
        min_filter: FilterMode::Linear,
        mipmap_filter: MipmapFilterMode::Linear,
        address_mode_u: AddressMode::ClampToEdge,
        address_mode_v: AddressMode::ClampToEdge,
        ..default()
    });

    let pipeline_id = pipeline_cache.queue_render_pipeline(RenderPipelineDescriptor {
        label: Some("shredder_backdrop_blur_pipeline".into()),
        layout: vec![layout.clone()],
        vertex: fullscreen_shader.to_vertex_state(),
        fragment: Some(FragmentState {
            shader: shader_handle.0.clone(),
            entry_point: Some("fs_main".into()),
            targets: vec![Some(ColorTargetState {
                format: BLUR_TARGET_FORMAT,
                blend: None,
                write_mask: ColorWrites::ALL,
            })],
            ..default()
        }),
        ..default()
    });

    commands.insert_resource(BlurPipeline {
        layout,
        sampler,
        pipeline_id,
    });
}

fn prepare_blur_buffers(
    target: Option<Res<BlurBackdropTarget>>,
    render_device: Res<RenderDevice>,
    mut buffers: ResMut<BlurBuffers>,
) {
    let Some(target) = target else {
        return;
    };

    if buffers.width == target.width
        && buffers.height == target.height
        && buffers.ping_view.is_some()
        && buffers.pong_view.is_some()
    {
        return;
    }

    let size = Extent3d {
        width: target.width,
        height: target.height,
        depth_or_array_layers: 1,
    };

    let ping_tex = render_device.create_texture(&TextureDescriptor {
        label: Some("shredder_blur_ping"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format: BLUR_TARGET_FORMAT,
        usage: TextureUsages::TEXTURE_BINDING | TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let ping_view = ping_tex.create_view(&TextureViewDescriptor::default());

    let pong_tex = render_device.create_texture(&TextureDescriptor {
        label: Some("shredder_blur_pong"),
        size,
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format: BLUR_TARGET_FORMAT,
        usage: TextureUsages::TEXTURE_BINDING | TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let pong_view = pong_tex.create_view(&TextureViewDescriptor::default());

    buffers.width = target.width;
    buffers.height = target.height;
    buffers.ping_tex = Some(ping_tex);
    buffers.ping_view = Some(ping_view);
    buffers.pong_tex = Some(pong_tex);
    buffers.pong_view = Some(pong_view);
    buffers.cached_uniform_key = None;
    buffers.bg_ping = None;
    buffers.bg_pong = None;
    buffers.bg_main_slots = [const { (None, None) }; 2];
}

fn backdrop_blur_pass(
    view: ViewQuery<(&ViewTarget, &ExtractedCamera)>,
    blur_target: Option<Res<BlurBackdropTarget>>,
    blur_pipeline: Option<Res<BlurPipeline>>,
    mut buffers: ResMut<BlurBuffers>,
    gpu_images: Res<RenderAssets<GpuImage>>,
    pipeline_cache: Res<PipelineCache>,
    render_queue: Res<RenderQueue>,
    mut uniforms: ResMut<BlurUniforms>,
    mut ctx: RenderContext,
) {
    let (Some(blur_target), Some(blur_pipeline)) = (blur_target, blur_pipeline) else {
        return;
    };

    let Some(pipeline) = pipeline_cache.get_render_pipeline(blur_pipeline.pipeline_id) else {
        return;
    };

    if buffers.ping_view.is_none() || buffers.pong_view.is_none() {
        return;
    }

    let Some(final_gpu) = gpu_images.get(&blur_target.image) else {
        return;
    };

    let (target, camera) = view.into_inner();
    let Some(full_size) = camera.physical_target_size else {
        return;
    };
    if full_size.x == 0 || full_size.y == 0 || buffers.width == 0 || buffers.height == 0 {
        return;
    }

    let is_srgb = target.main_texture_format().is_srgb();
    let uniform_key = (
        full_size.x,
        full_size.y,
        buffers.width,
        buffers.height,
        is_srgb,
    );
    let layout = pipeline_cache.get_bind_group_layout(&blur_pipeline.layout);

    if buffers.cached_uniform_key != Some(uniform_key)
        || buffers.bg_ping.is_none()
        || buffers.bg_pong.is_none()
    {
        let inv_full = Vec2::new(1.0 / full_size.x as f32, 1.0 / full_size.y as f32);
        let inv_blur = Vec2::new(1.0 / buffers.width as f32, 1.0 / buffers.height as f32);
        let decode_srgb = if is_srgb { 0.0 } else { 1.0 };

        // 5 passes: downsample + 2 wider H/V separable 9-tap Gaussian pairs (~46px spread)
        uniforms.buffer.clear();
        let off0 = uniforms.buffer.push(&BlurParams {
            step_and_mode: Vec4::new(inv_full.x, inv_full.y, 0.0, decode_srgb),
        });
        let radii = [1.5_f32, 3.6];
        let mut hv_offsets = [(0_u32, 0_u32); 2];
        for (i, &r) in radii.iter().enumerate() {
            let oh = uniforms.buffer.push(&BlurParams {
                step_and_mode: Vec4::new(inv_blur.x * r, 0.0, 1.0, 0.0),
            });
            let ov = uniforms.buffer.push(&BlurParams {
                step_and_mode: Vec4::new(0.0, inv_blur.y * r, 1.0, 0.0),
            });
            hv_offsets[i] = (oh, ov);
        }
        uniforms
            .buffer
            .write_buffer(ctx.render_device(), &render_queue);

        let Some(uniform_binding) = uniforms.buffer.binding() else {
            return;
        };

        let ping_v = buffers.ping_view.as_ref().unwrap();
        let pong_v = buffers.pong_view.as_ref().unwrap();
        let bg_ping: BindGroup = ctx.render_device().create_bind_group(
            Some("shredder_blur_bg_ping"),
            &layout,
            &BindGroupEntries::sequential((ping_v, &blur_pipeline.sampler, uniform_binding.clone())),
        );
        let bg_pong: BindGroup = ctx.render_device().create_bind_group(
            Some("shredder_blur_bg_pong"),
            &layout,
            &BindGroupEntries::sequential((pong_v, &blur_pipeline.sampler, uniform_binding)),
        );
        buffers.off0 = off0;
        buffers.hv_offsets = hv_offsets;
        buffers.bg_ping = Some(bg_ping);
        buffers.bg_pong = Some(bg_pong);
        buffers.bg_main_slots = [const { (None, None) }; 2];
        buffers.cached_uniform_key = Some(uniform_key);
    }

    let main_view = target.main_texture_view();
    let main_view_id = main_view.id();
    let main_slot = if buffers.bg_main_slots[0].0 == Some(main_view_id) {
        0
    } else if buffers.bg_main_slots[1].0 == Some(main_view_id) {
        1
    } else {
        let Some(uniform_binding) = uniforms.buffer.binding() else {
            return;
        };
        let slot = buffers.bg_main_next_slot & 1;
        buffers.bg_main_next_slot = slot ^ 1;
        let bg = ctx.render_device().create_bind_group(
            Some("shredder_blur_bg_main"),
            &layout,
            &BindGroupEntries::sequential((main_view, &blur_pipeline.sampler, uniform_binding)),
        );
        buffers.bg_main_slots[slot] = (Some(main_view_id), Some(bg));
        slot
    };

    let (Some(ping_view), Some(pong_view), Some(bg_ping), Some(bg_pong), Some(bg_main)) = (
        buffers.ping_view.as_ref(),
        buffers.pong_view.as_ref(),
        buffers.bg_ping.as_ref(),
        buffers.bg_pong.as_ref(),
        buffers.bg_main_slots[main_slot].1.as_ref(),
    ) else {
        return;
    };

    let off0 = buffers.off0;
    let hv_offsets = buffers.hv_offsets;

    let run_pass = |ctx: &mut RenderContext,
                    label: &'static str,
                    dst: &TextureView,
                    bg: &BindGroup,
                    dyn_offset: u32| {
        let mut rp = ctx.begin_tracked_render_pass(RenderPassDescriptor {
            label: Some(label),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: dst,
                depth_slice: None,
                resolve_target: None,
                ops: Operations {
                    load: LoadOp::Clear(LinearRgba::BLACK.into()),
                    store: StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        rp.set_render_pipeline(pipeline);
        rp.set_bind_group(0, bg, &[dyn_offset]);
        rp.draw(0..3, 0..1);
    };

    // Pass 0: downsample full-res 3D viewport -> ping
    run_pass(&mut ctx, "shredder_blur_downsample", ping_view, bg_main, off0);

    // Passes 1..4: H/V Gaussian blur pairs, last pass writes directly to BlurBackdropTarget
    for (i, &(oh, ov)) in hv_offsets.iter().enumerate() {
        run_pass(&mut ctx, "shredder_blur_h", pong_view, bg_ping, oh);
        let dst = if i + 1 == hv_offsets.len() {
            &final_gpu.texture_view
        } else {
            ping_view
        };
        run_pass(&mut ctx, "shredder_blur_v", dst, bg_pong, ov);
    }
}
