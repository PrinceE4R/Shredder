use std::{
    collections::HashMap,
    f32::consts::{PI, TAU},
    io::Cursor,
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    },
};

use bevy::{
    asset::RenderAssetUsages,
    image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor},
    pbr::{MaterialPipeline, MaterialPipelineKey},
    prelude::*,
    render::render_resource::{
        AsBindGroup, CompareFunction, Extent3d, RenderPipelineDescriptor, ShaderType,
        SpecializedMeshPipelineError, TextureDimension, TextureFormat, TextureUsages,
    },
    shader::ShaderRef,
    window::RequestRedraw,
};
use bevy_egui::{
    EguiTextureHandle, EguiUserTextures,
    egui::{self, Color32, CornerRadius, CursorIcon, Pos2, Rect, Sense, TextureId, pos2, vec2},
};
use egui_phosphor::fill as icons;
use half::f16;
use image::{ColorType, ImageDecoder};

use crate::ui::{
    ShredderAccent, ShredderNumberField, ShredderPillButton, ShredderTextField, active_palette,
    lerp_color, metrics, shredder_divider, text_font,
};

const HDRI_BACKDROP_WGSL: &str = include_str!("../assets/shaders/hdri_backdrop.wgsl");
pub const HDRI_BACKDROP_SHADER_HANDLE: Handle<Shader> =
    bevy::asset::uuid_handle!("9f32b4a1-6e84-49d0-942c-1c78e6b40219");

pub const SYNTHETIC_DEFAULT_ID: &str = "__synthetic_studio__";
pub const EXTERNAL_ENTRY_ID: &str = "external";
const PREFERRED_DEFAULT_FILE: &str = "brown_photostudio_02_1k.exr";
const MAX_BASE_WIDTH: u32 = 2048;
const MAX_BASE_HEIGHT: u32 = 1024;
const PREVIEW_SIZE: u32 = 96;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HdriEntry {
    pub id: String,
    pub display_name: String,
    pub ext_badge: String,
    pub path: PathBuf,
    pub is_external: bool,
    pub fallback_rgb: [u8; 3],
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HdriSettings {
    pub active_id: String,
    pub full_viewport_env: bool,
    pub external_path: Option<PathBuf>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum HdriAction {
    Select(String),
    SetFullViewportEnv(bool),
    SetRotationRad(f32),
    SetExposure(f32),
    PickExternal,
    EnsureThumbnails,
    ApplyProjectSettings {
        active_id: String,
        full_viewport_env: bool,
        external_path: Option<PathBuf>,
        rotation_rad: f32,
        exposure: f32,
    },
}

#[derive(Resource, Default)]
pub struct HdriActionQueue {
    pub pending: Vec<HdriAction>,
}

#[derive(Resource, Default)]
pub struct HdriToastQueue {
    pub items: Vec<(String, ShredderAccent)>,
}

#[derive(Resource, Clone, Debug)]
pub struct GlobalHdriState {
    pub entries: Vec<HdriEntry>,
    pub default_id: String,
    pub active_id: String,
    pub full_viewport_env: bool,
    pub external_path: Option<PathBuf>,
    pub env_texture: Handle<Image>,
    pub max_mip_level: f32,
    pub active_mean_luma: f32,
    pub env_rotation_rad: f32,
    pub env_exposure: f32,
    pub is_loading_active: bool,
    pub is_picking_external: bool,
    pub thumbs_requested: bool,
    pub load_gen: u64,
}

impl GlobalHdriState {
    pub fn active_entry(&self) -> Option<&HdriEntry> {
        self.entries
            .iter()
            .find(|e| e.id == self.active_id)
            .or_else(|| self.entries.iter().find(|e| e.id == self.default_id))
            .or_else(|| self.entries.first())
    }

    pub fn active_display_name(&self) -> &str {
        self.active_entry()
            .map(|e| e.display_name.as_str())
            .unwrap_or("Studio Neutral")
    }

    pub fn active_fallback_color(&self) -> Color32 {
        let [r, g, b] = self
            .active_entry()
            .map(|e| e.fallback_rgb)
            .unwrap_or([156, 162, 170]);
        Color32::from_rgb(r, g, b)
    }

    pub fn to_settings(&self) -> HdriSettings {
        HdriSettings {
            active_id: self.active_id.clone(),
            full_viewport_env: self.full_viewport_env,
            external_path: self.external_path.clone(),
        }
    }
}

#[derive(Resource, Default)]
pub struct HdriPreviewTextures {
    pub by_id: HashMap<String, TextureId>,
    handles: HashMap<String, Handle<Image>>,
}

impl HdriPreviewTextures {
    pub fn texture_id(&self, id: &str) -> Option<TextureId> {
        self.by_id.get(id).copied()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, ShaderType)]
pub struct HdriBackdropUniform {
    pub right_aspect: Vec4,
    pub up_tan_fov: Vec4,
    pub fwd_exposure: Vec4,
    pub screen_params: Vec4,
}

impl Default for HdriBackdropUniform {
    fn default() -> Self {
        Self {
            right_aspect: Vec4::new(1.0, 0.0, 0.0, 16.0 / 9.0),
            up_tan_fov: Vec4::new(0.0, 0.0, 1.0, 0.43),
            fwd_exposure: Vec4::new(0.0, 1.0, 0.0, 1.0),
            screen_params: Vec4::new(1440.0, 900.0, 0.0, 8.0),
        }
    }
}

#[derive(Asset, TypePath, AsBindGroup, Debug, Clone, Default)]
pub struct HdriBackdropMaterial {
    #[uniform(0)]
    pub uniform: HdriBackdropUniform,
    #[texture(1)]
    #[sampler(2)]
    pub env_texture: Handle<Image>,
}

impl Material for HdriBackdropMaterial {
    fn fragment_shader() -> ShaderRef {
        ShaderRef::Handle(HDRI_BACKDROP_SHADER_HANDLE)
    }

    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Opaque
    }

    fn specialize(
        _pipeline: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &bevy::mesh::MeshVertexBufferLayoutRef,
        _key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        descriptor.primitive.cull_mode = None;
        if let Some(ds) = descriptor.depth_stencil.as_mut() {
            ds.depth_write_enabled = Some(false);
            ds.depth_compare = Some(CompareFunction::GreaterEqual);
        }
        Ok(())
    }
}

struct DecodedEnvResult {
    load_seq: u64,
    entry_id: String,
    is_external: bool,
    image: Option<Image>,
    mean_luma: f32,
    preview_image: Option<(Image, [u8; 3])>,
    error: Option<String>,
}

struct DecodedThumbResult {
    entry_id: String,
    preview_image: Image,
    fallback_rgb: [u8; 3],
}

#[derive(Resource)]
pub struct HdriWorkerChannels {
    env_tx: mpsc::Sender<DecodedEnvResult>,
    env_rx: Mutex<mpsc::Receiver<DecodedEnvResult>>,
    thumb_tx: mpsc::Sender<DecodedThumbResult>,
    thumb_rx: Mutex<mpsc::Receiver<DecodedThumbResult>>,
    picker_tx: mpsc::Sender<Option<PathBuf>>,
    picker_rx: Mutex<mpsc::Receiver<Option<PathBuf>>>,
    thumbs_pending: AtomicUsize,
}

#[derive(Default)]
struct ExternalWatchState {
    elapsed: f32,
}

pub fn register_hdri_plugin(app: &mut App) {
    let _ = app.world_mut().resource_mut::<Assets<Shader>>().insert(
        &HDRI_BACKDROP_SHADER_HANDLE,
        Shader::from_wgsl(HDRI_BACKDROP_WGSL, "shredder/hdri_backdrop.wgsl"),
    );

    let (env_tx, env_rx) = mpsc::channel();
    let (thumb_tx, thumb_rx) = mpsc::channel();
    let (picker_tx, picker_rx) = mpsc::channel();

    app.add_plugins(MaterialPlugin::<HdriBackdropMaterial>::default())
        .insert_resource(HdriWorkerChannels {
            env_tx,
            env_rx: Mutex::new(env_rx),
            thumb_tx,
            thumb_rx: Mutex::new(thumb_rx),
            picker_tx,
            picker_rx: Mutex::new(picker_rx),
            thumbs_pending: AtomicUsize::new(0),
        })
        .init_resource::<HdriPreviewTextures>()
        .init_resource::<HdriActionQueue>()
        .init_resource::<HdriToastQueue>()
        .add_systems(PreStartup, setup_hdri_resources)
        .add_systems(Update, poll_hdri_workers_and_fallback);
}

pub fn setup_hdri_resources(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    channels: Res<HdriWorkerChannels>,
) {
    let hdris_dir = locate_hdris_directory();
    let mut entries = hdris_dir
        .as_deref()
        .map(discover_hdris_in_dir)
        .unwrap_or_default();

    let default_id = pick_default_entry_id(&entries);
    let saved = load_hdri_settings();

    let mut pending_toast: Option<(String, ShredderAccent)> = None;
    let mut external_path = saved.external_path.clone();

    if let Some(ext) = external_path.clone() {
        if ext.is_file() && is_supported_hdri_path(&ext) {
            entries.insert(0, make_external_entry(&ext));
        } else {
            if saved.active_id == EXTERNAL_ENTRY_ID {
                pending_toast = Some((
                    "Saved external HDRI not found — using default".to_owned(),
                    ShredderAccent::Red,
                ));
            }
            external_path = None;
        }
    }

    let active_id = resolve_initial_active_id(&entries, &saved.active_id, &default_id);
    if !saved.active_id.is_empty()
        && saved.active_id != active_id
        && pending_toast.is_none()
        && saved.active_id == EXTERNAL_ENTRY_ID
    {
        pending_toast = Some((
            "External HDRI unavailable — using default".to_owned(),
            ShredderAccent::Red,
        ));
    }

    let (fallback_img, fallback_luma) = make_synthetic_studio_hdri_image();
    let max_mip_level = (fallback_img.texture_descriptor.mip_level_count.saturating_sub(1)) as f32;
    let env_texture = images.add(fallback_img);

    let mut state = GlobalHdriState {
        entries: entries.clone(),
        default_id: default_id.clone(),
        active_id: active_id.clone(),
        full_viewport_env: saved.full_viewport_env,
        external_path,
        env_texture,
        max_mip_level,
        active_mean_luma: fallback_luma,
        env_rotation_rad: 0.0,
        env_exposure: 1.0,
        is_loading_active: false,
        is_picking_external: false,
        thumbs_requested: false,
        load_gen: 0,
    };

    if saved.active_id != active_id || state.external_path != saved.external_path {
        let _ = save_hdri_settings(&state.to_settings());
    }

    if let Some(active) = state.entries.iter().find(|e| e.id == state.active_id).cloned() {
        dispatch_env_load(&mut state, &channels, &active);
    }

    // Load any cached 96x96 sphere thumbnails from disk immediately without decoding unopened EXRs at startup.
    if let Some(cache_dir) = hdri_thumb_cache_dir() {
        for entry in &mut entries {
            if let Some((preview_image, fallback_rgb)) = load_cached_thumb(&cache_dir, entry) {
                entry.fallback_rgb = fallback_rgb;
                let _ = channels.thumb_tx.send(DecodedThumbResult {
                    entry_id: entry.id.clone(),
                    preview_image,
                    fallback_rgb,
                });
            }
        }
        state.entries = entries;
    }

    if let Some(toast) = pending_toast {
        commands.insert_resource(HdriToastQueue { items: vec![toast] });
    }
    commands.insert_resource(state);
}

pub fn select_hdri_entry(
    state: &mut GlobalHdriState,
    channels: &HdriWorkerChannels,
    toasts: &mut HdriToastQueue,
    entry_id: &str,
) {
    let Some(entry) = state.entries.iter().find(|e| e.id == entry_id).cloned() else {
        revert_to_default_hdri(
            state,
            channels,
            toasts,
            Some("HDRI missing — reverted to default"),
        );
        return;
    };

    if !entry.path.is_file() {
        if entry.is_external {
            state.entries.retain(|e| !e.is_external);
            state.external_path = None;
        }
        revert_to_default_hdri(
            state,
            channels,
            toasts,
            Some("HDRI file not found — reverted to default"),
        );
        return;
    }

    state.active_id = entry.id.clone();
    dispatch_env_load(state, channels, &entry);
    let _ = save_hdri_settings(&state.to_settings());
}

#[cfg(not(target_arch = "wasm32"))]
pub fn trigger_external_hdri_picker(
    state: &mut GlobalHdriState,
    channels: &HdriWorkerChannels,
) {
    if state.is_picking_external {
        return;
    }
    state.is_picking_external = true;
    let tx = channels.picker_tx.clone();
    let initial_dir = state
        .external_path
        .as_ref()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .or_else(locate_hdris_directory);

    std::thread::spawn(move || {
        let mut dialog = rfd::FileDialog::new()
            .set_title("Connect External HDRI (.exr / .hdr)")
            .add_filter("HDRI Images", &["exr", "hdr"]);
        if let Some(dir) = initial_dir
            && dir.is_dir()
        {
            dialog = dialog.set_directory(dir);
        }
        let picked = dialog.pick_file();
        let _ = tx.send(picked);
    });
}

#[cfg(target_arch = "wasm32")]
pub fn trigger_external_hdri_picker(
    _state: &mut GlobalHdriState,
    _channels: &HdriWorkerChannels,
) {
}

pub fn save_hdri_mode_settings(state: &GlobalHdriState) {
    let _ = save_hdri_settings(&state.to_settings());
}

#[cfg(not(target_arch = "wasm32"))]
fn dispatch_env_load(
    state: &mut GlobalHdriState,
    channels: &HdriWorkerChannels,
    entry: &HdriEntry,
) {
    state.load_gen = state.load_gen.wrapping_add(1);
    let load_seq = state.load_gen;
    state.is_loading_active = true;

    let tx = channels.env_tx.clone();
    let entry_id = entry.id.clone();
    let entry_clone = entry.clone();
    let path = entry.path.clone();
    let is_external = entry.is_external;

    std::thread::spawn(move || {
        let res = match decode_hdri_file(&path) {
            Ok((w, h, rgba)) => {
                let (preview, fallback) = render_hdri_sphere_preview(w, h, &rgba, PREVIEW_SIZE);
                if let Some(cache_dir) = hdri_thumb_cache_dir() {
                    let _ = save_cached_thumb(&cache_dir, &entry_clone, &preview, fallback);
                }
                let (env_img, mean_luma) = build_mipmapped_hdr_image(w, h, &rgba);
                DecodedEnvResult {
                    load_seq,
                    entry_id,
                    is_external,
                    image: Some(env_img),
                    mean_luma,
                    preview_image: Some((preview, fallback)),
                    error: None,
                }
            }
            Err(err) => DecodedEnvResult {
                load_seq,
                entry_id,
                is_external,
                image: None,
                mean_luma: 0.4,
                preview_image: None,
                error: Some(err),
            },
        };
        let _ = tx.send(res);
    });
}

#[cfg(target_arch = "wasm32")]
fn dispatch_env_load(
    state: &mut GlobalHdriState,
    _channels: &HdriWorkerChannels,
    _entry: &HdriEntry,
) {
    state.is_loading_active = false;
}

fn revert_to_default_hdri(
    state: &mut GlobalHdriState,
    channels: &HdriWorkerChannels,
    toasts: &mut HdriToastQueue,
    reason: Option<&str>,
) {
    if let Some(msg) = reason {
        toasts.items.push((msg.to_owned(), ShredderAccent::Red));
    }
    let fallback_id = state
        .entries
        .iter()
        .find(|e| !e.is_external && e.id == state.default_id)
        .or_else(|| state.entries.iter().find(|e| !e.is_external))
        .map(|e| e.id.clone())
        .unwrap_or_else(|| SYNTHETIC_DEFAULT_ID.to_owned());

    state.active_id = fallback_id.clone();
    if let Some(default_entry) = state.entries.iter().find(|e| e.id == fallback_id).cloned()
        && default_entry.path.is_file()
    {
        dispatch_env_load(state, channels, &default_entry);
    } else {
        state.is_loading_active = false;
    }
    let _ = save_hdri_settings(&state.to_settings());
}

#[allow(clippy::too_many_arguments)]
fn poll_hdri_workers_and_fallback(
    time: Res<Time>,
    mut watch: Local<ExternalWatchState>,
    mut state: ResMut<GlobalHdriState>,
    mut action_queue: ResMut<HdriActionQueue>,
    mut toasts: ResMut<HdriToastQueue>,
    mut previews: ResMut<HdriPreviewTextures>,
    channels: Res<HdriWorkerChannels>,
    mut images: ResMut<Assets<Image>>,
    mut egui_user_textures: ResMut<EguiUserTextures>,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    // 0. Process UI action queue only when non-empty so idle frames never mark state dirty.
    if !action_queue.pending.is_empty() {
        let actions = std::mem::take(&mut action_queue.pending);
        for action in actions {
            match action {
                HdriAction::Select(id) => {
                    select_hdri_entry(&mut state, &channels, &mut toasts, &id);
                }
                HdriAction::SetFullViewportEnv(full) => {
                    if state.full_viewport_env != full {
                        state.full_viewport_env = full;
                        save_hdri_mode_settings(&state);
                    }
                }
                HdriAction::SetRotationRad(rad) => {
                    state.env_rotation_rad = rad.rem_euclid(TAU);
                }
                HdriAction::SetExposure(exp) => {
                    state.env_exposure = exp.clamp(0.2, 3.0);
                }
                HdriAction::PickExternal => {
                    trigger_external_hdri_picker(&mut state, &channels);
                }
                HdriAction::EnsureThumbnails => {
                    if !state.thumbs_requested {
                        state.thumbs_requested = true;
                        #[cfg(not(target_arch = "wasm32"))]
                        {
                            let missing: Vec<HdriEntry> = state
                                .entries
                                .iter()
                                .filter(|e| !previews.by_id.contains_key(&e.id))
                                .cloned()
                                .collect();
                            if !missing.is_empty() {
                                channels.thumbs_pending.store(missing.len(), Ordering::Relaxed);
                                let thumb_tx = channels.thumb_tx.clone();
                                std::thread::spawn(move || {
                                    let cache_dir = hdri_thumb_cache_dir();
                                    for entry in missing {
                                        if let Some(ref dir) = cache_dir
                                            && let Some((preview_image, fallback_rgb)) =
                                                load_cached_thumb(dir, &entry)
                                        {
                                            let _ = thumb_tx.send(DecodedThumbResult {
                                                entry_id: entry.id,
                                                preview_image,
                                                fallback_rgb,
                                            });
                                            continue;
                                        }
                                        if let Ok((w, h, rgba)) = decode_hdri_file(&entry.path) {
                                            let (preview_image, fallback_rgb) =
                                                render_hdri_sphere_preview(w, h, &rgba, PREVIEW_SIZE);
                                            if let Some(ref dir) = cache_dir {
                                                let _ = save_cached_thumb(
                                                    dir,
                                                    &entry,
                                                    &preview_image,
                                                    fallback_rgb,
                                                );
                                            }
                                            let _ = thumb_tx.send(DecodedThumbResult {
                                                entry_id: entry.id,
                                                preview_image,
                                                fallback_rgb,
                                            });
                                        }
                                    }
                                });
                            }
                        }
                    }
                }
                HdriAction::ApplyProjectSettings {
                    active_id,
                    full_viewport_env,
                    external_path,
                    rotation_rad,
                    exposure,
                } => {
                    state.full_viewport_env = full_viewport_env;
                    state.env_rotation_rad = rotation_rad;
                    state.env_exposure = exposure;

                    state.entries.retain(|e| !e.is_external);
                    state.external_path = None;
                    if let Some(ext) = external_path {
                        if ext.is_file() && is_supported_hdri_path(&ext) {
                            state.external_path = Some(ext.clone());
                            state.entries.insert(0, make_external_entry(&ext));
                        } else if active_id == EXTERNAL_ENTRY_ID {
                            toasts.items.push((
                                "Project's external HDRI not found — using default".to_owned(),
                                ShredderAccent::Red,
                            ));
                        }
                    }

                    let target_id = if !active_id.is_empty()
                        && state
                            .entries
                            .iter()
                            .any(|e| e.id == active_id && e.path.is_file())
                    {
                        active_id
                    } else {
                        if !active_id.is_empty() && active_id != EXTERNAL_ENTRY_ID {
                            toasts.items.push((
                                "Project HDRI unavailable — using default".to_owned(),
                                ShredderAccent::Red,
                            ));
                        }
                        state.default_id.clone()
                    };
                    select_hdri_entry(&mut state, &channels, &mut toasts, &target_id);
                }
            }
        }
        redraw.write(RequestRedraw);
    }

    // 1. Poll external file dialog result
    if let Ok(rx) = channels.picker_rx.lock() {
        while let Ok(maybe_path) = rx.try_recv() {
            state.is_picking_external = false;
            if let Some(path) = maybe_path {
                if is_supported_hdri_path(&path) && path.is_file() {
                    let ext_entry = make_external_entry(&path);
                    state.external_path = Some(path);
                    if let Some(existing) = state.entries.iter_mut().find(|e| e.is_external) {
                        *existing = ext_entry.clone();
                    } else {
                        state.entries.insert(0, ext_entry.clone());
                    }
                    state.active_id = ext_entry.id.clone();
                    dispatch_env_load(&mut state, &channels, &ext_entry);
                    let _ = save_hdri_settings(&state.to_settings());
                } else {
                    toasts.items.push((
                        "Unsupported HDRI file — choose .exr or .hdr".to_owned(),
                        ShredderAccent::Red,
                    ));
                }
            }
            redraw.write(RequestRedraw);
        }
    }

    // 2. Poll active HDRI environment decode results
    if let Ok(rx) = channels.env_rx.lock() {
        while let Ok(res) = rx.try_recv() {
            if res.entry_id == state.active_id && res.load_seq == state.load_gen {
                let cur = channels.thumbs_pending.load(Ordering::Relaxed);
                if cur > 0 {
                    channels.thumbs_pending.store(cur - 1, Ordering::Relaxed);
                }
            }
            if let Some((preview_img, fallback_rgb)) = res.preview_image {
                if let Some(entry) = state.entries.iter_mut().find(|e| e.id == res.entry_id) {
                    entry.fallback_rgb = fallback_rgb;
                }
                register_preview_texture(
                    &res.entry_id,
                    preview_img,
                    &mut previews,
                    &mut images,
                    &mut egui_user_textures,
                );
            }

            if res.load_seq != state.load_gen {
                continue;
            }
            state.is_loading_active = false;
            if let Some(decoded) = res.image {
                state.max_mip_level =
                    (decoded.texture_descriptor.mip_level_count.saturating_sub(1)) as f32;
                state.active_mean_luma = res.mean_luma;
                state.env_texture = images.add(decoded);
                if res.is_external {
                    let name = state.active_display_name().to_owned();
                    toasts
                        .items
                        .push((format!("HDRI linked: {name}"), ShredderAccent::Green));
                }
            } else {
                if res.is_external {
                    state.entries.retain(|e| !e.is_external);
                    state.external_path = None;
                }
                let reason = res
                    .error
                    .as_deref()
                    .map(|_| "Cannot read HDRI file — reverted to default")
                    .unwrap_or("HDRI unavailable — reverted to default");
                revert_to_default_hdri(&mut state, &channels, &mut toasts, Some(reason));
            }
            redraw.write(RequestRedraw);
        }
    }

    // 3. Poll background sphere thumbnail results
    if let Ok(rx) = channels.thumb_rx.lock() {
        while let Ok(res) = rx.try_recv() {
            if res.entry_id.is_empty() {
                continue;
            }
            if let Some(entry) = state.entries.iter_mut().find(|e| e.id == res.entry_id) {
                entry.fallback_rgb = res.fallback_rgb;
            }
            register_preview_texture(
                &res.entry_id,
                res.preview_image,
                &mut previews,
                &mut images,
                &mut egui_user_textures,
            );
            let cur = channels.thumbs_pending.load(Ordering::Relaxed);
            if cur > 0 {
                channels.thumbs_pending.store(cur - 1, Ordering::Relaxed);
            }
            redraw.write(RequestRedraw);
        }
    }

    // 4. Periodically verify external HDRI still exists at its linked location;
    //    if moved/deleted on disk, fall back automatically to default.
    if state.active_id == EXTERNAL_ENTRY_ID && !state.is_loading_active {
        watch.elapsed += time.delta_secs();
        if watch.elapsed >= 1.5 {
            watch.elapsed = 0.0;
            let still_present = state
                .external_path
                .as_ref()
                .is_some_and(|p| p.is_file());
            if !still_present {
                state.entries.retain(|e| !e.is_external);
                state.external_path = None;
                revert_to_default_hdri(
                    &mut state,
                    &channels,
                    &mut toasts,
                    Some("Linked HDRI file moved or missing — reverted to default"),
                );
                redraw.write(RequestRedraw);
            }
        }
    } else {
        watch.elapsed = 0.0;
    }

    // Keep Bevy awake only while background work is actively in flight (0% idle CPU once finished).
    if state.is_loading_active || state.is_picking_external {
        redraw.write(RequestRedraw);
    }
}

fn register_preview_texture(
    entry_id: &str,
    preview_img: Image,
    previews: &mut HdriPreviewTextures,
    images: &mut Assets<Image>,
    egui_user_textures: &mut EguiUserTextures,
) {
    if let Some(existing_handle) = previews.handles.get(entry_id)
        && let Some(mut slot) = images.get_mut(existing_handle)
    {
        *slot = preview_img;
        return;
    }
    let handle = images.add(preview_img);
    let tid = egui_user_textures.add_image(EguiTextureHandle::Strong(handle.clone()));
    previews.by_id.insert(entry_id.to_owned(), tid);
    previews.handles.insert(entry_id.to_owned(), handle);
}

#[cfg(not(target_arch = "wasm32"))]
pub fn locate_hdris_directory() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(assets_dir) = std::env::var_os("SHREDDER_ASSETS_DIR") {
        let base = PathBuf::from(assets_dir);
        candidates.push(base.join("hdris"));
        candidates.push(base);
    }
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("assets").join("hdris"));
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(parent) = exe.parent()
    {
        candidates.push(parent.join("assets").join("hdris"));
        if let Some(grand) = parent.parent() {
            candidates.push(grand.join("assets").join("hdris"));
            candidates.push(grand.join("share").join("shredder").join("assets").join("hdris"));
            if let Some(root) = grand.parent() {
                candidates.push(root.join("assets").join("hdris"));
            }
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Some(data_dirs) = std::env::var_os("XDG_DATA_DIRS") {
            for dir in std::env::split_paths(&data_dirs) {
                candidates.push(dir.join("shredder").join("assets").join("hdris"));
            }
        }
        candidates.push(PathBuf::from("/app/share/shredder/assets/hdris"));
        candidates.push(PathBuf::from("/usr/local/share/shredder/assets/hdris"));
        candidates.push(PathBuf::from("/usr/share/shredder/assets/hdris"));
    }
    if let Some(manifest) = option_env!("CARGO_MANIFEST_DIR") {
        candidates.push(PathBuf::from(manifest).join("assets").join("hdris"));
    }
    candidates.into_iter().find(|p| p.is_dir())
}

#[cfg(target_arch = "wasm32")]
pub fn locate_hdris_directory() -> Option<PathBuf> {
    None
}

#[cfg(not(target_arch = "wasm32"))]
pub fn discover_hdris_in_dir(dir: &Path) -> Vec<HdriEntry> {
    let Ok(read_dir) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = read_dir
        .filter_map(|res| res.ok().map(|e| e.path()))
        .filter(|p| p.is_file() && is_supported_hdri_path(p))
        .collect();
    paths.sort_by(|a, b| {
        a.file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_lowercase()
            .cmp(
                &b.file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_lowercase(),
            )
    });

    paths
        .into_iter()
        .map(|path| {
            let file_name = path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("studio.exr")
                .to_owned();
            let ext_badge = path
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or("HDRI")
                .to_uppercase();
            HdriEntry {
                id: format!("builtin:{file_name}"),
                display_name: format_hdri_display_name(&file_name),
                ext_badge,
                path,
                is_external: false,
                fallback_rgb: [132, 138, 148],
            }
        })
        .collect()
}

#[cfg(target_arch = "wasm32")]
pub fn discover_hdris_in_dir(_dir: &Path) -> Vec<HdriEntry> {
    Vec::new()
}

fn make_external_entry(path: &Path) -> HdriEntry {
    let file_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("External HDRI");
    let ext_badge = path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("HDRI")
        .to_uppercase();
    HdriEntry {
        id: EXTERNAL_ENTRY_ID.to_owned(),
        display_name: format_hdri_display_name(file_name),
        ext_badge,
        path: path.to_path_buf(),
        is_external: true,
        fallback_rgb: [110, 138, 168],
    }
}

pub fn is_supported_hdri_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| matches!(ext.to_ascii_lowercase().as_str(), "exr" | "hdr"))
}

pub fn format_hdri_display_name(file_name: &str) -> String {
    let stem = Path::new(file_name)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(file_name);
    let cleaned = stem.replace(['_', '-'], " ");
    let mut words: Vec<String> = cleaned
        .split_whitespace()
        .filter(|w| {
            let lw = w.to_ascii_lowercase();
            !matches!(lw.as_str(), "1k" | "2k" | "4k" | "8k" | "16k" | "hdri")
        })
        .map(|w| {
            let mut chars = w.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + &chars.as_str().to_lowercase(),
                None => String::new(),
            }
        })
        .collect();
    if words.is_empty() {
        return stem.to_owned();
    }
    if words.len() > 3 {
        words.truncate(3);
    }
    words.join(" ")
}

fn pick_default_entry_id(entries: &[HdriEntry]) -> String {
    let preferred = format!("builtin:{PREFERRED_DEFAULT_FILE}");
    if entries.iter().any(|e| e.id == preferred) {
        preferred
    } else if let Some(first) = entries.first() {
        first.id.clone()
    } else {
        SYNTHETIC_DEFAULT_ID.to_owned()
    }
}

pub fn resolve_initial_active_id(
    entries: &[HdriEntry],
    requested_id: &str,
    default_id: &str,
) -> String {
    if !requested_id.is_empty()
        && entries
            .iter()
            .any(|e| e.id == requested_id && e.path.is_file())
    {
        return requested_id.to_owned();
    }
    default_id.to_owned()
}

pub fn hdri_config_path() -> Option<PathBuf> {
    #[cfg(target_arch = "wasm32")]
    {
        None
    }
    #[cfg(all(not(target_arch = "wasm32"), target_os = "windows"))]
    {
        let base = std::env::var_os("APPDATA")
            .or_else(|| std::env::var_os("LOCALAPPDATA"))?;
        Some(PathBuf::from(base).join("SHREDDER").join("hdri.cfg"))
    }
    #[cfg(all(not(target_arch = "wasm32"), not(target_os = "windows")))]
    {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
        Some(PathBuf::from(base).join("shredder").join("hdri.cfg"))
    }
}

pub fn encode_hdri_settings(s: &HdriSettings) -> String {
    let ext_str = s
        .external_path
        .as_ref()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();
    format!(
        "active_id={}\nfull_viewport_env={}\nexternal_path={}\n",
        s.active_id, s.full_viewport_env, ext_str
    )
}

pub fn decode_hdri_settings(text: &str) -> HdriSettings {
    let mut out = HdriSettings::default();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((k, v)) = trimmed.split_once('=') else {
            continue;
        };
        let val = v.trim();
        match k.trim() {
            "active_id" => out.active_id = val.to_owned(),
            "full_viewport_env" => {
                if let Ok(b) = val.parse::<bool>() {
                    out.full_viewport_env = b;
                }
            }
            "external_path" => {
                if !val.is_empty() {
                    out.external_path = Some(PathBuf::from(val));
                }
            }
            _ => {}
        }
    }
    out
}

#[cfg(not(target_arch = "wasm32"))]
pub fn save_hdri_settings_to(path: &Path, settings: &HdriSettings) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, encode_hdri_settings(settings))
}

#[cfg(target_arch = "wasm32")]
pub fn save_hdri_settings_to(_path: &Path, _settings: &HdriSettings) -> std::io::Result<()> {
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
pub fn load_hdri_settings_from(path: &Path) -> HdriSettings {
    match std::fs::read_to_string(path) {
        Ok(content) => decode_hdri_settings(&content),
        Err(_) => HdriSettings::default(),
    }
}

#[cfg(target_arch = "wasm32")]
pub fn load_hdri_settings_from(_path: &Path) -> HdriSettings {
    HdriSettings::default()
}

pub fn save_hdri_settings(settings: &HdriSettings) -> std::io::Result<()> {
    if let Some(path) = hdri_config_path() {
        save_hdri_settings_to(&path, settings)?;
    }
    Ok(())
}

pub fn load_hdri_settings() -> HdriSettings {
    hdri_config_path()
        .map(|p| load_hdri_settings_from(&p))
        .unwrap_or_default()
}

fn hdri_thumb_cache_dir() -> Option<PathBuf> {
    hdri_config_path().and_then(|p| p.parent().map(|dir| dir.join("hdri_thumbs")))
}

#[cfg(not(target_arch = "wasm32"))]
fn thumb_cache_file(cache_dir: &Path, entry: &HdriEntry) -> Option<PathBuf> {
    let meta = std::fs::metadata(&entry.path).ok()?;
    let len = meta.len();
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for b in entry.path.to_string_lossy().as_bytes() {
        hash ^= *b as u64;
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    Some(cache_dir.join(format!("{hash:016x}_{len}.bin")))
}

#[cfg(not(target_arch = "wasm32"))]
fn load_cached_thumb(cache_dir: &Path, entry: &HdriEntry) -> Option<(Image, [u8; 3])> {
    let path = thumb_cache_file(cache_dir, entry)?;
    let bytes = std::fs::read(path).ok()?;
    let expected = 3 + (PREVIEW_SIZE * PREVIEW_SIZE * 4) as usize;
    if bytes.len() != expected {
        return None;
    }
    let fallback = [bytes[0], bytes[1], bytes[2]];
    let img = Image::new(
        Extent3d {
            width: PREVIEW_SIZE,
            height: PREVIEW_SIZE,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        bytes[3..].to_vec(),
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    Some((img, fallback))
}

#[cfg(target_arch = "wasm32")]
fn load_cached_thumb(_cache_dir: &Path, _entry: &HdriEntry) -> Option<(Image, [u8; 3])> {
    None
}

#[cfg(not(target_arch = "wasm32"))]
fn save_cached_thumb(
    cache_dir: &Path,
    entry: &HdriEntry,
    preview: &Image,
    fallback: [u8; 3],
) -> std::io::Result<()> {
    let Some(path) = thumb_cache_file(cache_dir, entry) else {
        return Ok(());
    };
    let Some(rgba) = preview.data.as_ref() else {
        return Ok(());
    };
    if rgba.len() != (PREVIEW_SIZE * PREVIEW_SIZE * 4) as usize {
        return Ok(());
    }
    std::fs::create_dir_all(cache_dir)?;
    let mut out = Vec::with_capacity(3 + rgba.len());
    out.extend_from_slice(&fallback);
    out.extend_from_slice(rgba);
    std::fs::write(path, out)
}

#[cfg(not(target_arch = "wasm32"))]
pub fn decode_hdri_file(path: &Path) -> Result<(u32, u32, Vec<f32>), String> {
    let bytes = std::fs::read(path).map_err(|e| format!("I/O error reading HDRI: {e}"))?;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    match ext.as_str() {
        "exr" => decode_exr_bytes(&bytes).or_else(|_| decode_hdr_bytes(&bytes)),
        "hdr" => decode_hdr_bytes(&bytes).or_else(|_| decode_exr_bytes(&bytes)),
        _ => Err("Unsupported HDRI extension".to_owned()),
    }
}

#[cfg(target_arch = "wasm32")]
pub fn decode_hdri_file(_path: &Path) -> Result<(u32, u32, Vec<f32>), String> {
    Err("Disk HDRI loading is available in the desktop SHREDDER build".to_owned())
}

pub fn decode_exr_bytes(bytes: &[u8]) -> Result<(u32, u32, Vec<f32>), String> {
    let decoder = image::codecs::openexr::OpenExrDecoder::with_alpha_preference(
        Cursor::new(bytes),
        Some(true),
    )
    .map_err(|e| format!("EXR decode error: {e}"))?;
    let (w, h) = decoder.dimensions();
    let color_type = decoder.color_type();
    let total_bytes = decoder.total_bytes() as usize;
    let mut raw = vec![0u8; total_bytes];
    decoder
        .read_image(&mut raw)
        .map_err(|e| format!("EXR pixel error: {e}"))?;

    let rgba = match color_type {
        ColorType::Rgba32F => raw
            .chunks_exact(4)
            .map(|c| {
                let v = f32::from_le_bytes([c[0], c[1], c[2], c[3]]);
                if v.is_finite() { v } else { 0.0 }
            })
            .collect(),
        ColorType::Rgb32F => {
            let mut out = Vec::with_capacity((w * h * 4) as usize);
            for px in raw.chunks_exact(12) {
                for ch in 0..3 {
                    let s = ch * 4;
                    let v = f32::from_le_bytes([px[s], px[s + 1], px[s + 2], px[s + 3]]);
                    out.push(if v.is_finite() { v } else { 0.0 });
                }
                out.push(1.0);
            }
            out
        }
        other => return Err(format!("Unsupported EXR color type: {other:?}")),
    };
    Ok((w, h, rgba))
}

pub fn decode_hdr_bytes(bytes: &[u8]) -> Result<(u32, u32, Vec<f32>), String> {
    let decoder = image::codecs::hdr::HdrDecoder::new(Cursor::new(bytes))
        .map_err(|e| format!("HDR decode error: {e}"))?;
    let (w, h) = decoder.dimensions();
    let dyn_img = image::DynamicImage::from_decoder(decoder)
        .map_err(|e| format!("HDR pixel error: {e}"))?;
    let rgb = dyn_img.to_rgb32f();
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for px in rgb.pixels() {
        rgba.push(if px[0].is_finite() { px[0] } else { 0.0 });
        rgba.push(if px[1].is_finite() { px[1] } else { 0.0 });
        rgba.push(if px[2].is_finite() { px[2] } else { 0.0 });
        rgba.push(1.0);
    }
    Ok((w, h, rgba))
}

pub fn make_synthetic_studio_hdri_image() -> (Image, f32) {
    let w = 128u32;
    let h = 64u32;
    let mut rgba = vec![0.0_f32; (w * h * 4) as usize];
    for y in 0..h {
        let v = (y as f32 + 0.5) / h as f32;
        let theta = v * PI;
        let z = theta.cos();
        let sin_t = theta.sin();
        for x in 0..w {
            let u = (x as f32 + 0.5) / w as f32;
            let phi = (u - 0.5) * TAU;
            let dx = sin_t * phi.sin();
            let dy = sin_t * phi.cos();
            let dir = Vec3::new(dx, dy, z).normalize();

            // Clean architectural softbox gradient + floor bounce
            let sky_t = (dir.z * 0.5 + 0.5).clamp(0.0, 1.0);
            let mut col = Vec3::new(0.08, 0.09, 0.11).lerp(Vec3::new(0.32, 0.36, 0.42), sky_t);
            let key1 = dir.dot(Vec3::new(0.55, 0.45, 0.70).normalize()).max(0.0).powf(18.0);
            let key2 = dir.dot(Vec3::new(-0.72, 0.32, 0.48).normalize()).max(0.0).powf(14.0);
            col += Vec3::new(2.2, 2.15, 2.05) * key1 + Vec3::new(0.95, 1.15, 1.45) * key2;

            let idx = ((y * w + x) * 4) as usize;
            rgba[idx] = col.x;
            rgba[idx + 1] = col.y;
            rgba[idx + 2] = col.z;
            rgba[idx + 3] = 1.0;
        }
    }
    build_mipmapped_hdr_image(w, h, &rgba)
}

pub fn build_mipmapped_hdr_image(width: u32, height: u32, rgba_f32: &[f32]) -> (Image, f32) {
    let (mut cur_w, mut cur_h, mut cur_rgba) = if width > MAX_BASE_WIDTH || height > MAX_BASE_HEIGHT {
        let scale = (MAX_BASE_WIDTH as f32 / width as f32)
            .min(MAX_BASE_HEIGHT as f32 / height as f32);
        let nw = ((width as f32 * scale).round() as u32).max(2);
        let nh = ((height as f32 * scale).round() as u32).max(2);
        let ds = downsample_rgba_f32(width, height, rgba_f32, nw, nh);
        (nw, nh, ds)
    } else {
        (width.max(1), height.max(1), rgba_f32.to_vec())
    };

    for v in &mut cur_rgba {
        *v = if v.is_finite() { v.clamp(0.0, 65000.0) } else { 0.0 };
    }

    let mean_luma = estimate_horizon_luma(cur_w, cur_h, &cur_rgba);
    let base_w = cur_w;
    let base_h = cur_h;
    let mip_count = ((base_w.max(base_h) as f32).log2().floor() as u32 + 1).clamp(1, 12);

    let mut total_pixels = 0usize;
    {
        let mut mw = base_w;
        let mut mh = base_h;
        for _ in 0..mip_count {
            total_pixels += (mw * mh) as usize;
            mw = (mw >> 1).max(1);
            mh = (mh >> 1).max(1);
        }
    }

    let mut data = Vec::with_capacity(total_pixels * 8);
    for level in 0..mip_count {
        for px in cur_rgba.chunks_exact(4) {
            for &comp in px {
                let hval = f16::from_f32(comp);
                data.extend_from_slice(&hval.to_le_bytes());
            }
        }
        if level + 1 < mip_count {
            let next_w = (cur_w >> 1).max(1);
            let next_h = (cur_h >> 1).max(1);
            cur_rgba = downsample_mip_2x(cur_w, cur_h, &cur_rgba, next_w, next_h);
            cur_w = next_w;
            cur_h = next_h;
        }
    }

    let mut img = Image::new_uninit(
        Extent3d {
            width: base_w,
            height: base_h,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        TextureFormat::Rgba16Float,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    img.data = Some(data);
    img.texture_descriptor.mip_level_count = mip_count;
    img.texture_descriptor.usage = TextureUsages::TEXTURE_BINDING;
    img.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::ClampToEdge,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        mipmap_filter: ImageFilterMode::Linear,
        ..default()
    });
    (img, mean_luma)
}

fn downsample_rgba_f32(sw: u32, sh: u32, src: &[f32], dw: u32, dh: u32) -> Vec<f32> {
    let mut dst = vec![0.0_f32; (dw * dh * 4) as usize];
    for dy in 0..dh {
        let v = (dy as f32 + 0.5) / dh as f32;
        let sy = v * sh as f32 - 0.5;
        let y0 = (sy.floor() as i32).clamp(0, sh as i32 - 1) as u32;
        let y1 = (y0 + 1).min(sh - 1);
        let fy = (sy - sy.floor()).clamp(0.0, 1.0);

        for dx in 0..dw {
            let u = (dx as f32 + 0.5) / dw as f32;
            let sx = u * sw as f32 - 0.5;
            let x0 = (sx.floor() as i32).rem_euclid(sw as i32) as u32;
            let x1 = (x0 + 1) % sw;
            let fx = (sx - sx.floor()).clamp(0.0, 1.0);

            let out_i = ((dy * dw + dx) * 4) as usize;
            for ch in 0..4 {
                let c00 = src[((y0 * sw + x0) * 4) as usize + ch];
                let c10 = src[((y0 * sw + x1) * 4) as usize + ch];
                let c01 = src[((y1 * sw + x0) * 4) as usize + ch];
                let c11 = src[((y1 * sw + x1) * 4) as usize + ch];
                let top = c00 + (c10 - c00) * fx;
                let bot = c01 + (c11 - c01) * fx;
                dst[out_i + ch] = top + (bot - top) * fy;
            }
        }
    }
    dst
}

fn downsample_mip_2x(sw: u32, sh: u32, src: &[f32], dw: u32, dh: u32) -> Vec<f32> {
    let mut dst = vec![0.0_f32; (dw * dh * 4) as usize];
    for dy in 0..dh {
        let sy0 = (dy * 2).min(sh - 1);
        let sy1 = (sy0 + 1).min(sh - 1);
        for dx in 0..dw {
            let sx0 = (dx * 2).min(sw - 1);
            let sx1 = (sx0 + 1) % sw;
            let out_i = ((dy * dw + dx) * 4) as usize;
            for ch in 0..4 {
                let s = src[((sy0 * sw + sx0) * 4) as usize + ch]
                    + src[((sy0 * sw + sx1) * 4) as usize + ch]
                    + src[((sy1 * sw + sx0) * 4) as usize + ch]
                    + src[((sy1 * sw + sx1) * 4) as usize + ch];
                dst[out_i + ch] = s * 0.25;
            }
        }
    }
    dst
}

fn aces_srgb(hdr: Vec3) -> Vec3 {
    let x = hdr.max(Vec3::ZERO);
    let mapped = (x * (2.51 * x + Vec3::splat(0.03)))
        / (x * (2.43 * x + Vec3::splat(0.59)) + Vec3::splat(0.14));
    mapped
        .clamp(Vec3::ZERO, Vec3::ONE)
        .powf(1.0 / 2.2)
}

fn estimate_horizon_luma(w: u32, h: u32, rgba: &[f32]) -> f32 {
    if w == 0 || h == 0 {
        return 0.4;
    }
    let step_x = (w / 32).max(1);
    let step_y = (h / 16).max(1);
    let mut sum = 0.0_f32;
    let mut count = 0.0_f32;
    let mut y = h / 8;
    while y < (h * 7) / 8 {
        let mut x = 0;
        while x < w {
            let i = ((y * w + x) * 4) as usize;
            let srgb = aces_srgb(Vec3::new(rgba[i], rgba[i + 1], rgba[i + 2]));
            sum += 0.2126 * srgb.x + 0.7152 * srgb.y + 0.0722 * srgb.z;
            count += 1.0;
            x += step_x;
        }
        y += step_y;
    }
    if count > 0.0 {
        (sum / count).clamp(0.0, 1.0)
    } else {
        0.4
    }
}

fn sample_equirect_f32(w: u32, h: u32, rgba: &[f32], dir: Vec3) -> Vec3 {
    let d = dir.normalize_or_zero();
    let u = (d.x.atan2(d.y) / TAU + 0.5).rem_euclid(1.0);
    let v = (d.z.clamp(-1.0, 1.0).acos() / PI).clamp(0.0, 1.0);

    let sx = u * w as f32 - 0.5;
    let sy = v * h as f32 - 0.5;
    let x0 = (sx.floor() as i32).rem_euclid(w as i32) as u32;
    let x1 = (x0 + 1) % w;
    let y0 = (sy.floor() as i32).clamp(0, h as i32 - 1) as u32;
    let y1 = (y0 + 1).min(h - 1);
    let fx = sx - sx.floor();
    let fy = sy - sy.floor();

    let mut res = Vec3::ZERO;
    for ch in 0..3 {
        let c00 = rgba[((y0 * w + x0) * 4) as usize + ch];
        let c10 = rgba[((y0 * w + x1) * 4) as usize + ch];
        let c01 = rgba[((y1 * w + x0) * 4) as usize + ch];
        let c11 = rgba[((y1 * w + x1) * 4) as usize + ch];
        let t = c00 + (c10 - c00) * fx;
        let b = c01 + (c11 - c01) * fx;
        res[ch] = t + (b - t) * fy;
    }
    res
}

/// Renders an anti-aliased 96x96 chrome/mirror sphere preview thumbnail of an equirectangular HDRI.
pub fn render_hdri_sphere_preview(
    w: u32,
    h: u32,
    rgba: &[f32],
    size: u32,
) -> (Image, [u8; 3]) {
    let size = size.max(16);
    let mut out = vec![0u8; (size * size * 4) as usize];
    let half = (size as f32 - 1.0) * 0.5;
    let radius = size as f32 * 0.47;

    // Camera view pointing along +Y in Z-up space: +dx is right (+X), +dy is up (+Z)
    let view_fwd = Vec3::Y;
    let mut sum_rgb = Vec3::ZERO;
    let mut sum_count = 0.0_f32;

    for py in 0..size {
        for px in 0..size {
            let dx = (px as f32 - half) / radius;
            let dy = -(py as f32 - half) / radius;
            let r2 = dx * dx + dy * dy;
            if r2 > 1.06 {
                continue;
            }
            let edge_alpha = ((1.0 - r2.sqrt()) * (radius * 0.45)).clamp(0.0, 1.0);
            let d_front = (1.0 - r2.min(1.0)).sqrt();
            // Normal on sphere facing toward Front camera (-Y toward camera, +Y away)
            let n = Vec3::new(dx, -d_front, dy).normalize();
            let refl = view_fwd - 2.0 * view_fwd.dot(n) * n;
            let hdr = sample_equirect_f32(w, h, rgba, refl);
            let srgb = aces_srgb(hdr);

            sum_rgb += srgb * edge_alpha;
            sum_count += edge_alpha;

            let idx = ((py * size + px) * 4) as usize;
            out[idx] = (srgb.x * 255.0).round() as u8;
            out[idx + 1] = (srgb.y * 255.0).round() as u8;
            out[idx + 2] = (srgb.z * 255.0).round() as u8;
            out[idx + 3] = (edge_alpha * 255.0).round() as u8;
        }
    }

    let avg = if sum_count > 0.0 {
        sum_rgb / sum_count
    } else {
        Vec3::splat(0.55)
    };
    let fallback_rgb = [
        (avg.x * 255.0).round() as u8,
        (avg.y * 255.0).round() as u8,
        (avg.z * 255.0).round() as u8,
    ];

    let img = Image::new(
        Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        out,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    (img, fallback_rgb)
}

pub fn paint_hdri_sphere_preview(
    ui: &egui::Ui,
    center: Pos2,
    radius: f32,
    entry_id: &str,
    fallback_col: Color32,
    previews: Option<&HdriPreviewTextures>,
) {
    let rect = Rect::from_center_size(center, vec2(radius * 2.0, radius * 2.0));
    if let Some(tid) = previews.and_then(|p| p.texture_id(entry_id)) {
        ui.painter().image(
            tid,
            rect,
            Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    } else {
        ui.painter().circle_filled(center, radius, fallback_col);
        ui.painter().circle_filled(
            pos2(center.x - radius * 0.28, center.y - radius * 0.28),
            radius * 0.28,
            Color32::from_rgba_unmultiplied(255, 255, 255, 75),
        );
    }
}

/// Renders the HDRI selector popup contents:
/// - Segmented mode switch ("Reflections Only" | "Full Backdrop")
/// - Live Rotation (0°–360°) and Exposure (0.2x–3.0x) tuning sliders
/// - Searchable 2-column spherical preview grid
/// - Footer button to connect an external `.exr` / `.hdr` environment
pub fn render_hdri_picker_list(
    ui: &mut egui::Ui,
    state: &GlobalHdriState,
    actions: &mut Vec<HdriAction>,
    previews: Option<&HdriPreviewTextures>,
    search: &mut String,
    width: f32,
    max_height: f32,
) -> bool {
    let pal = active_palette(ui.ctx());
    let base_id = egui::Id::new("global_hdri_picker_inner");
    let mut picked = false;

    ui.spacing_mut().item_spacing.y = 7.0;

    // Header + active environment name
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new("HDRI ENVIRONMENT")
                .font(text_font(11.0))
                .color(pal.text_muted),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                egui::RichText::new(state.active_display_name())
                    .font(text_font(11.0))
                    .color(pal.text_primary),
            );
        });
    });

    // Full-width segmented mode control: Reflections Only | Full Backdrop
    let seg_h = 28.0_f32;
    let inset = 3.0_f32;
    let (seg_outer, _) = ui.allocate_exact_size(vec2(width, seg_h), Sense::hover());
    ui.painter().rect_filled(
        seg_outer,
        metrics::pill_radius(seg_h),
        pal.surface_pressed,
    );
    let seg_w = ((width - inset * 2.0) * 0.5).max(40.0);
    let inner_h = seg_h - inset * 2.0;
    let active_idx = if state.full_viewport_env { 1.0_f32 } else { 0.0_f32 };
    let anim_idx = ui.ctx().animate_value_with_time(
        base_id.with("mode_indicator"),
        active_idx,
        metrics::ANIM_DURATION,
    );
    let ind_rect = Rect::from_min_size(
        pos2(seg_outer.left() + inset + anim_idx * seg_w, seg_outer.top() + inset),
        vec2(seg_w, inner_h),
    );
    ui.painter().rect_filled(
        ind_rect,
        metrics::pill_radius(inner_h),
        pal.accent_primary,
    );
    for (idx, (label, target_full)) in [("Reflections Only", false), ("Full Backdrop", true)]
        .into_iter()
        .enumerate()
    {
        let r = Rect::from_min_size(
            pos2(seg_outer.left() + inset + idx as f32 * seg_w, seg_outer.top() + inset),
            vec2(seg_w, inner_h),
        );
        let resp = ui.interact(r, base_id.with(("mode_seg", idx)), Sense::click());
        if resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        let selected = state.full_viewport_env == target_full;
        let fg = if selected {
            pal.accent_fg
        } else if resp.hovered() {
            pal.text_primary
        } else {
            pal.text_muted
        };
        let g = ui
            .painter()
            .layout_no_wrap(label.to_owned(), text_font(11.0), fg);
        ui.painter().galley(
            pos2(
                r.center().x - g.size().x * 0.5,
                r.center().y - g.size().y * 0.5,
            ),
            g,
            fg,
        );
        if resp.clicked() && !selected {
            actions.push(HdriAction::SetFullViewportEnv(target_full));
        }
    }

    // Live Rotation & Exposure value boxes with horizontal drag scrubbers
    let mut rot_deg = state.env_rotation_rad.to_degrees().rem_euclid(360.0);
    if ShredderNumberField::new(&mut rot_deg)
        .prefix("Rotation  ")
        .unit("°")
        .range(0.0, 360.0)
        .speed(1.0)
        .decimals(1)
        .width(width)
        .height(28.0)
        .show(ui)
        .changed()
    {
        actions.push(HdriAction::SetRotationRad(rot_deg.to_radians()));
    }

    let mut exposure = state.env_exposure.clamp(0.2, 3.0);
    if ShredderNumberField::new(&mut exposure)
        .prefix("Exposure  ")
        .unit("x")
        .range(0.2, 3.0)
        .speed(0.015)
        .decimals(2)
        .width(width)
        .height(28.0)
        .show(ui)
        .changed()
    {
        actions.push(HdriAction::SetExposure(exposure));
    }

    shredder_divider(ui);

    ShredderTextField::new(search)
        .icon(icons::MAGNIFYING_GLASS)
        .placeholder("Search HDRIs...")
        .width(width)
        .height(metrics::FIELD_HEIGHT)
        .show(ui);

    let q = search.trim().to_lowercase();
    let entries_snapshot: Vec<HdriEntry> = state
        .entries
        .iter()
        .filter(|entry| {
            if q.is_empty() {
                return true;
            }
            let hay = format!(
                "{} {} {} {}",
                entry.display_name,
                entry.ext_badge,
                if entry.is_external { "external linked" } else { "builtin" },
                entry.path.to_string_lossy()
            )
            .to_lowercase();
            hay.contains(&q)
        })
        .cloned()
        .collect();
    let mut clicked_id: Option<String> = None;

    egui::ScrollArea::vertical()
        .id_salt(base_id.with("scroll"))
        .max_height(max_height)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            let row_w = ui.available_width().max(width - 4.0);
            let gap = 6.0_f32;
            let cols: usize = 2;
            let tile_w = ((row_w - gap) / cols as f32).floor().max(92.0);
            let tile_h = 78.0_f32;

            if entries_snapshot.is_empty() {
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new("No matching HDRIs")
                        .font(text_font(11.5))
                        .color(pal.text_muted),
                );
                return;
            }

            ui.spacing_mut().item_spacing.y = gap;
            for chunk in entries_snapshot.chunks(cols) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for entry in chunk {
                        let is_selected = state.active_id == entry.id;
                        let (rect, resp) =
                            ui.allocate_exact_size(vec2(tile_w, tile_h), Sense::click());
                        if resp.hovered() {
                            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                        }

                        let t = ui.ctx().animate_bool_with_time(
                            base_id.with(("hdri_tile", &entry.id)),
                            is_selected || resp.hovered(),
                            0.12,
                        );
                        let tile_bg = lerp_color(
                            pal.surface_pressed,
                            if is_selected {
                                pal.accent_primary
                            } else {
                                pal.surface_hover
                            },
                            t,
                        );
                        ui.painter().rect_filled(
                            rect,
                            CornerRadius::from(metrics::ITEM_RADIUS),
                            tile_bg,
                        );

                        let sphere_center = pos2(rect.center().x, rect.top() + 27.0);
                        let [r, g, b] = entry.fallback_rgb;
                        paint_hdri_sphere_preview(
                            ui,
                            sphere_center,
                            18.0,
                            &entry.id,
                            Color32::from_rgb(r, g, b),
                            previews,
                        );

                        let badge_text = if entry.is_external {
                            "EXT".to_owned()
                        } else {
                            entry.ext_badge.clone()
                        };
                        let badge_col = if is_selected {
                            pal.accent_fg.gamma_multiply(0.85)
                        } else {
                            pal.text_muted
                        };
                        let badge_g =
                            ui.painter()
                                .layout_no_wrap(badge_text, text_font(9.0), badge_col);
                        ui.painter().galley(
                            pos2(rect.right() - 6.0 - badge_g.size().x, rect.top() + 5.0),
                            badge_g,
                            badge_col,
                        );

                        let text_col = if is_selected {
                            pal.accent_fg
                        } else {
                            pal.text_primary
                        };
                        let label_g = ui.painter().layout_no_wrap(
                            entry.display_name.clone(),
                            text_font(11.0),
                            text_col,
                        );
                        let pad_x = 6.0;
                        let avail_w = (rect.width() - pad_x * 2.0).max(20.0);
                        let text_x = if label_g.size().x <= avail_w {
                            rect.center().x - label_g.size().x * 0.5
                        } else {
                            rect.left() + pad_x
                        };
                        let text_y = rect.bottom() - 14.0 - label_g.size().y * 0.5;
                        ui.painter()
                            .with_clip_rect(Rect::from_min_max(
                                pos2(rect.left() + pad_x, rect.bottom() - 24.0),
                                pos2(rect.right() - pad_x, rect.bottom() - 3.0),
                            ))
                            .galley(pos2(text_x, text_y), label_g, text_col);

                        let _ = resp.clone().on_hover_text(entry.path.to_string_lossy());
                        if resp.clicked() {
                            clicked_id = Some(entry.id.clone());
                            picked = true;
                        }
                    }
                });
            }
        });

    if let Some(id) = clicked_id {
        actions.push(HdriAction::Select(id));
    }

    shredder_divider(ui);

    // Footer external HDRI linker
    let link_label = if state.is_picking_external {
        "Selecting HDRI..."
    } else if state.external_path.is_some() {
        "Change Linked HDRI..."
    } else {
        "Connect External HDRI..."
    };
    ui.horizontal(|ui| {
        if ShredderPillButton::new(link_label)
            .icon(icons::UPLOAD_SIMPLE)
            .accent(ShredderAccent::Blue)
            .height(30.0)
            .enabled(!state.is_picking_external)
            .show(ui)
            .on_hover_text("Browse for an external .exr or .hdr environment file")
            .clicked()
        {
            actions.push(HdriAction::PickExternal);
        }
    });

    picked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_hdri_filenames_into_clean_short_titles() {
        assert_eq!(
            format_hdri_display_name("brown_photostudio_02_1k.exr"),
            "Brown Photostudio 02"
        );
        assert_eq!(
            format_hdri_display_name("horn-koppe_snow_1k.exr"),
            "Horn Koppe Snow"
        );
        assert_eq!(format_hdri_display_name("goegap_1k.exr"), "Goegap");
    }

    #[test]
    fn discovers_assets_hdris_and_decodes_exr_into_mipmapped_rgbfa16() {
        let dir = locate_hdris_directory().expect("assets/hdris should exist");
        let found = discover_hdris_in_dir(&dir);
        assert!(
            found.iter().any(|e| e.id == format!("builtin:{PREFERRED_DEFAULT_FILE}")),
            "expected {PREFERRED_DEFAULT_FILE} in {dir:?}"
        );

        let sample = found.iter().find(|e| e.id == format!("builtin:{PREFERRED_DEFAULT_FILE}")).unwrap();
        let (w, h, rgba) = decode_hdri_file(&sample.path).expect("decode builtin exr");
        assert!(w >= 256 && h >= 128);
        assert_eq!(rgba.len(), (w * h * 4) as usize);

        let (img, mean_luma) = build_mipmapped_hdr_image(w, h, &rgba);
        assert_eq!(img.texture_descriptor.format, TextureFormat::Rgba16Float);
        assert!(img.texture_descriptor.mip_level_count > 1);
        assert!((0.0..=1.0).contains(&mean_luma));

        let (preview, fallback) = render_hdri_sphere_preview(w, h, &rgba, 64);
        assert_eq!(preview.width(), 64);
        assert_eq!(preview.height(), 64);
        assert!(fallback.iter().any(|&c| c > 0));
    }

    #[test]
    fn missing_external_hdri_falls_back_to_default_and_persists_round_trip() {
        let dir = locate_hdris_directory().expect("assets/hdris should exist");
        let entries = discover_hdris_in_dir(&dir);
        let default_id = pick_default_entry_id(&entries);

        let missing_resolved = resolve_initial_active_id(&entries, EXTERNAL_ENTRY_ID, &default_id);
        assert_eq!(missing_resolved, default_id);

        let tmp = std::env::temp_dir().join("shredder_hdri_cfg_test");
        let cfg = tmp.join("hdri.cfg");
        let _ = std::fs::remove_file(&cfg);

        let saved = HdriSettings {
            active_id: default_id.clone(),
            full_viewport_env: true,
            external_path: Some(PathBuf::from(r"C:\missing\custom_env.hdr")),
        };
        save_hdri_settings_to(&cfg, &saved).expect("save hdri.cfg");
        let reloaded = load_hdri_settings_from(&cfg);
        assert_eq!(reloaded, saved);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn decodes_radiance_hdr_format_cleanly() {
        let mut hdr_bytes = b"#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y 2 +X 4\n".to_vec();
        for _ in 0..8 {
            hdr_bytes.extend_from_slice(&[140, 160, 180, 128]);
        }
        let (w, h, rgba) = decode_hdr_bytes(&hdr_bytes).expect("decode radiance hdr");
        assert_eq!((w, h), (4, 2));
        assert_eq!(rgba.len(), 32);
        assert!(rgba[0] > 0.4 && rgba[2] > rgba[0]);
    }
}
