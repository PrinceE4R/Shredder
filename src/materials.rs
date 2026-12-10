use std::f32::consts::PI;

use bevy::{
    asset::RenderAssetUsages,
    pbr::{MaterialPipeline, MaterialPipelineKey},
    prelude::*,
    render::render_resource::{
        AsBindGroup, Extent3d, RenderPipelineDescriptor, ShaderType,
        SpecializedMeshPipelineError, TextureDimension, TextureFormat,
    },
    shader::ShaderRef,
};
use bevy_egui::{
    EguiTextureHandle, EguiUserTextures,
    egui::{self, Color32, CornerRadius, CursorIcon, Pos2, Rect, Sense, TextureId, pos2, vec2},
};
use egui_phosphor::fill as icons;

use crate::ui::{ShredderTextField, active_palette, lerp_color, metrics, text_font};

const CAD_SURFACE_WGSL: &str = include_str!("../assets/shaders/cad_surface.wgsl");
pub const CAD_SURFACE_SHADER_HANDLE: Handle<Shader> =
    bevy::asset::uuid_handle!("4c8a1f3d-27b9-4e11-b86d-50a2c7e3190f");

/// All surface & analysis materials available in SHREDDER.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(usize)]
pub enum CadMaterialKind {
    #[default]
    Default = 0,
    SculptClay = 1,
    AluminiumSteel = 2,
    BronzeGold = 3,
    RainbowMetalLight = 4,
    RainbowMetalDark = 5,
    GreenPlastic = 6,
    DarkRubber = 7,
    RainbowGlass = 8,
    ZebraStripes = 9,
    CheckNormalMatcap = 10,
    GaussianK = 11,
    MeanH = 12,
    ReflectivePolycarbonate = 13,
    Hologram = 14,
}

impl CadMaterialKind {
    pub const ALL: [Self; 15] = [
        Self::Default,
        Self::SculptClay,
        Self::AluminiumSteel,
        Self::ReflectivePolycarbonate,
        Self::BronzeGold,
        Self::RainbowMetalLight,
        Self::RainbowMetalDark,
        Self::GreenPlastic,
        Self::DarkRubber,
        Self::RainbowGlass,
        Self::Hologram,
        Self::ZebraStripes,
        Self::CheckNormalMatcap,
        Self::GaussianK,
        Self::MeanH,
    ];

    #[inline]
    pub const fn index(self) -> usize {
        self as usize
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::SculptClay => "Sculpt Clay",
            Self::AluminiumSteel => "Brushed Steel",
            Self::ReflectivePolycarbonate => "Reflective Poly",
            Self::BronzeGold => "Bronze Gold",
            Self::RainbowMetalLight => "Prism Silver",
            Self::RainbowMetalDark => "Prism Obsidian",
            Self::GreenPlastic => "Emerald Gloss",
            Self::DarkRubber => "Matte Rubber",
            Self::RainbowGlass => "Prism Glass",
            Self::Hologram => "Hologram",
            Self::ZebraStripes => "Zebra Iso",
            Self::CheckNormalMatcap => "Normal Map",
            Self::GaussianK => "Gaussian K",
            Self::MeanH => "Mean H",
        }
    }

    pub const fn short_name(self) -> &'static str {
        self.name()
    }

    /// Extra keywords matched by material & object search bars alongside [`Self::name`].
    pub const fn search_keywords(self) -> &'static str {
        match self {
            Self::Default => "studio matte grey",
            Self::SculptClay => "terracotta clay sculpt",
            Self::AluminiumSteel => "solid metallic aluminium steel brushed",
            Self::ReflectivePolycarbonate => "reflective polycarbonate metallic chrome mirror hdri",
            Self::BronzeGold => "bronze gold brass metallic",
            Self::RainbowMetalLight => "rainbow metal light iridescent silver",
            Self::RainbowMetalDark => "rainbow metal dark iridescent obsidian",
            Self::GreenPlastic => "green plastic emerald gloss polymer",
            Self::DarkRubber => "dark rubber matte black",
            Self::RainbowGlass => "rainbow glass dispersion clearcoat crystal",
            Self::Hologram => "hologram holographic sci-fi translucent scanline cyan neon glow",
            Self::ZebraStripes => "zebra stripes surface analyser curvature",
            Self::CheckNormalMatcap => "check normal matcap normals",
            Self::GaussianK => "gaussian curvature k heatmap",
            Self::MeanH => "mean curvature h heatmap",
        }
    }

    #[inline]
    pub const fn is_translucent(self) -> bool {
        matches!(self, Self::RainbowGlass | Self::Hologram)
    }
}

#[derive(Clone, Copy, Debug, ShaderType)]
pub struct CadMatUniform {
    /// `(cam_pos.xyz, is_ortho)`
    pub cam_pos_ortho: Vec4,
    /// `(cam_forward.xyz, material_id_as_f32)`
    pub cam_fwd_kind: Vec4,
    /// `(cam_right.xyz, selected_highlight)`
    pub cam_right_sel: Vec4,
    /// `(cam_up.xyz, env_max_mip)`
    pub cam_up_pad: Vec4,
    /// `(env_intensity, env_rotation_rad, env_exposure, has_env)`
    pub env_params: Vec4,
    /// `(time_sec, anim_speed, phase, 0.0)`
    pub time_params: Vec4,
}

impl Default for CadMatUniform {
    fn default() -> Self {
        Self {
            cam_pos_ortho: Vec4::new(3.0, -3.0, 4.0, 1.0),
            cam_fwd_kind: Vec4::new(-0.5, 0.5, -0.7, 0.0),
            cam_right_sel: Vec4::new(0.7, 0.7, 0.0, 0.0),
            cam_up_pad: Vec4::new(-0.5, 0.5, 0.7, 8.0),
            env_params: Vec4::new(1.0, 0.0, 1.0, 0.0),
            time_params: Vec4::ZERO,
        }
    }
}

#[derive(Asset, TypePath, AsBindGroup, Debug, Clone, Default)]
pub struct CadSurfaceMaterial {
    #[uniform(0)]
    pub uniform: CadMatUniform,
    #[texture(1)]
    #[sampler(2)]
    pub env_texture: Handle<Image>,
}

impl Material for CadSurfaceMaterial {
    fn fragment_shader() -> ShaderRef {
        ShaderRef::Handle(CAD_SURFACE_SHADER_HANDLE)
    }

    fn alpha_mode(&self) -> AlphaMode {
        let kind_idx = self.uniform.cam_fwd_kind.w.round() as usize;
        if kind_idx == CadMaterialKind::RainbowGlass.index()
            || kind_idx == CadMaterialKind::Hologram.index()
        {
            AlphaMode::Blend
        } else {
            AlphaMode::Opaque
        }
    }

    fn specialize(
        _pipeline: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &bevy::mesh::MeshVertexBufferLayoutRef,
        _key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        // Keep backfaces available for translucent Rainbow Glass dispersion views.
        if let Some(target) = descriptor.fragment.as_mut() {
            let _ = target;
        }
        descriptor.primitive.cull_mode = None;
        Ok(())
    }
}

/// CPU-rendered 96x96 sphere preview thumbnails matching the 13 materials in `Materials.txt`.
#[derive(Resource)]
pub struct MaterialPreviewTextures {
    pub handles: Vec<Handle<Image>>,
    pub egui_ids: Vec<TextureId>,
}

impl MaterialPreviewTextures {
    pub fn texture_id(&self, kind: CadMaterialKind) -> Option<TextureId> {
        self.egui_ids.get(kind.index()).copied()
    }
}

pub fn setup_material_previews(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    mut egui_user_textures: ResMut<EguiUserTextures>,
) {
    let count = CadMaterialKind::ALL.len();
    let mut handles = vec![Handle::default(); count];
    let mut egui_ids = vec![TextureId::default(); count];

    for kind in CadMaterialKind::ALL {
        let img = rasterize_material_sphere_preview(kind, 96);
        let handle = images.add(img);
        let tid = egui_user_textures.add_image(EguiTextureHandle::Strong(handle.clone()));
        handles[kind.index()] = handle;
        egui_ids[kind.index()] = tid;
    }

    commands.insert_resource(MaterialPreviewTextures { handles, egui_ids });
}

/// Renders an anti-aliased sphere preview thumbnail for `kind` into an RGBA Bevy `Image`.
pub fn rasterize_material_sphere_preview(kind: CadMaterialKind, size: u32) -> Image {
    let size = size.max(16);
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    let half = (size as f32 - 1.0) * 0.5;
    let radius = size as f32 * 0.47;

    let v = Vec3::Z;
    let l1 = Vec3::new(0.58, 0.52, 0.63).normalize();
    let l2 = Vec3::new(-0.62, -0.35, 0.70).normalize();

    for py in 0..size {
        for px in 0..size {
            let dx = (px as f32 - half) / radius;
            let dy = -(py as f32 - half) / radius;
            let r2 = dx * dx + dy * dy;
            if r2 > 1.06 {
                continue;
            }
            let edge_alpha = ((1.0 - r2.sqrt()) * (radius * 0.45)).clamp(0.0, 1.0);
            let dz = (1.0 - r2.min(1.0)).sqrt();
            let n = Vec3::new(dx, dy, dz).normalize();
            let (srgb, alpha) = shade_preview_sample(kind, n, v, l1, l2, dx, dy);
            let final_a = (edge_alpha * alpha * 255.0).round().clamp(0.0, 255.0) as u8;
            let idx = ((py * size + px) * 4) as usize;
            rgba[idx] = (srgb.x.clamp(0.0, 1.0) * 255.0).round() as u8;
            rgba[idx + 1] = (srgb.y.clamp(0.0, 1.0) * 255.0).round() as u8;
            rgba[idx + 2] = (srgb.z.clamp(0.0, 1.0) * 255.0).round() as u8;
            rgba[idx + 3] = final_a;
        }
    }

    Image::new(
        Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        rgba,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    )
}

fn spectral(t: f32) -> Vec3 {
    let x = t.rem_euclid(1.0) * 2.0 * PI;
    Vec3::new(
        0.5 + 0.5 * x.cos(),
        0.5 + 0.5 * (x - 2.094_395_2).cos(),
        0.5 + 0.5 * (x - 4.188_790_3).cos(),
    )
    .clamp(Vec3::ZERO, Vec3::ONE)
}

fn heatmap_jet_cpu(t_in: f32) -> Vec3 {
    let u = (t_in * 0.5 + 0.5).clamp(0.0, 1.0);
    let c0 = Vec3::new(0.08, 0.28, 0.92);
    let c1 = Vec3::new(0.10, 0.78, 0.88);
    let c2 = Vec3::new(0.18, 0.80, 0.34);
    let c3 = Vec3::new(0.96, 0.78, 0.14);
    let c4 = Vec3::new(0.92, 0.16, 0.14);
    if u < 0.25 {
        c0.lerp(c1, u * 4.0)
    } else if u < 0.50 {
        c1.lerp(c2, (u - 0.25) * 4.0)
    } else if u < 0.75 {
        c2.lerp(c3, (u - 0.50) * 4.0)
    } else {
        c3.lerp(c4, (u - 0.75) * 4.0)
    }
}

fn shade_preview_sample(
    kind: CadMaterialKind,
    n: Vec3,
    v: Vec3,
    l1: Vec3,
    l2: Vec3,
    dx: f32,
    dy: f32,
) -> (Vec3, f32) {
    let ndotv = n.dot(v).max(0.0);
    let fres = (1.0 - ndotv).powf(2.8);
    let diff = (0.24 + n.dot(l1).max(0.0) * 0.72 + n.dot(l2).max(0.0) * 0.28).clamp(0.0, 1.3);
    let h1 = (l1 + v).normalize();
    let h2 = (l2 + v).normalize();
    let spec_with = |pow: f32, strg: f32| -> f32 {
        h1.dot(n).max(0.0).powf(pow) * strg + h2.dot(n).max(0.0).powf(pow * 0.65) * strg * 0.35
    };

    match kind {
        CadMaterialKind::Default => {
            let s = spec_with(24.0, 0.14);
            (Vec3::new(0.58, 0.59, 0.61) * diff + Vec3::splat(s), 1.0)
        }
        CadMaterialKind::SculptClay => {
            let s = spec_with(14.0, 0.09);
            let rim = (1.0 - ndotv).powf(2.5) * 0.16;
            (
                Vec3::new(0.68, 0.33, 0.23) * diff + Vec3::new(0.92, 0.64, 0.52) * (s + rim),
                1.0,
            )
        }
        CadMaterialKind::AluminiumSteel => {
            let s = spec_with(56.0, 0.55);
            let r = (-v).reflect(n);
            let env = 0.5 + 0.5 * (r.z * 0.7 + r.x * 0.3).clamp(-1.0, 1.0);
            let base = Vec3::new(0.42, 0.45, 0.50).lerp(Vec3::new(0.88, 0.91, 0.95), env);
            (
                base * (0.55 + 0.55 * diff) + Vec3::new(0.94, 0.96, 1.0) * s + Vec3::splat(fres * 0.18),
                1.0,
            )
        }
        CadMaterialKind::BronzeGold => {
            let s = spec_with(44.0, 0.62);
            let r = (-v).reflect(n);
            let env = 0.5 + 0.5 * (r.z * 0.75 + r.y * 0.25).clamp(-1.0, 1.0);
            let base = Vec3::new(0.42, 0.26, 0.10).lerp(Vec3::new(0.90, 0.68, 0.28), env);
            (
                base * (0.52 + 0.56 * diff)
                    + Vec3::new(1.0, 0.86, 0.48) * s
                    + Vec3::new(0.95, 0.76, 0.32) * (fres * 0.18),
                1.0,
            )
        }
        CadMaterialKind::RainbowMetalLight => {
            let s = spec_with(58.0, 0.58);
            let irid = spectral(ndotv * 1.15 + n.x * 0.18 + n.y * 0.12);
            let silver = Vec3::new(0.76, 0.78, 0.82) * diff;
            (
                silver.lerp(irid * (0.65 + 0.45 * diff), 0.36 + 0.52 * fres) + Vec3::splat(s),
                1.0,
            )
        }
        CadMaterialKind::RainbowMetalDark => {
            let s = spec_with(64.0, 0.55);
            let irid = spectral(ndotv * 1.25 + n.y * 0.22 - n.x * 0.14);
            let dark = Vec3::new(0.15, 0.17, 0.20) * (0.45 + 0.65 * diff);
            (dark.lerp(irid * 0.88, 0.34 + 0.62 * fres) + Vec3::splat(s), 1.0)
        }
        CadMaterialKind::GreenPlastic => {
            let s = spec_with(68.0, 0.52);
            (
                Vec3::new(0.09, 0.62, 0.28) * diff + Vec3::new(0.96, 1.0, 0.96) * s + Vec3::splat(fres * 0.14),
                1.0,
            )
        }
        CadMaterialKind::DarkRubber => {
            let s = spec_with(10.0, 0.05);
            (
                Vec3::new(0.11, 0.115, 0.125) * diff + Vec3::new(0.24, 0.25, 0.26) * (s + fres * 0.06),
                1.0,
            )
        }
        CadMaterialKind::RainbowGlass => {
            let s = spec_with(96.0, 0.95);
            let disp = spectral(ndotv * 1.55 + n.x * 0.28 - n.y * 0.24);
            let tint = Vec3::new(0.76, 0.90, 0.98).lerp(disp, 0.48 + 0.45 * fres);
            let col = tint * (0.42 + 0.40 * diff) + Vec3::splat(s) + disp * (fres * 0.45);
            let a = (0.36 + 0.58 * fres + s * 0.45).clamp(0.32, 0.96);
            (col, a)
        }
        CadMaterialKind::ZebraStripes => {
            let r = (-v).reflect(n).normalize();
            let proj = r.x * 0.35 + r.y * 0.92;
            let t = (((proj * 18.0).sin() + 0.15) / 0.30).clamp(0.0, 1.0);
            let z = Vec3::new(0.06, 0.06, 0.07).lerp(vec3_one() * 0.96, t);
            (z * (0.72 + 0.28 * diff), 1.0)
        }
        CadMaterialKind::CheckNormalMatcap => (
            Vec3::new(0.5 + 0.5 * n.x, 0.5 + 0.5 * n.y, 0.5 + 0.5 * n.z.max(0.0)),
            1.0,
        ),
        CadMaterialKind::GaussianK => {
            // Sample sphere variation showing negative->zero->positive curvature heatmap across preview
            let k_val = ((dx * dx - dy * dy) * 1.35 + 0.15).clamp(-1.0, 1.0);
            let s = spec_with(24.0, 0.14);
            (heatmap_jet_cpu(k_val) * (0.64 + 0.40 * diff) + Vec3::splat(s * 0.5), 1.0)
        }
        CadMaterialKind::MeanH => {
            let h_val = ((dx * 0.7 + dy * 0.7) * 0.95).clamp(-1.0, 1.0);
            let u = (h_val * 0.5 + 0.5).clamp(0.0, 1.0);
            let c = if u < 0.5 {
                Vec3::new(0.08, 0.58, 0.96).lerp(Vec3::new(0.24, 0.82, 0.48), u * 2.0)
            } else {
                Vec3::new(0.24, 0.82, 0.48).lerp(Vec3::new(0.96, 0.22, 0.52), (u - 0.5) * 2.0)
            };
            let s = spec_with(24.0, 0.14);
            (c * (0.64 + 0.40 * diff) + Vec3::splat(s * 0.5), 1.0)
        }
        CadMaterialKind::ReflectivePolycarbonate => {
            let s = spec_with(84.0, 0.72);
            let r = (-v).reflect(n);
            let sky_band = (0.5 + 0.5 * (r.z * 0.8 + r.y * 0.35)).clamp(0.0, 1.0);
            let softbox = (r.x + 0.25).abs() * 0.6 + (r.z - 0.55).abs() * 1.4;
            let env_col = Vec3::new(0.14, 0.16, 0.20)
                .lerp(Vec3::new(0.62, 0.69, 0.78), sky_band.powf(1.4))
                + Vec3::splat((1.0 - softbox.clamp(0.0, 1.0)).powf(3.0) * 0.36);
            let base = Vec3::new(0.16, 0.175, 0.20) * (0.42 + 0.52 * diff);
            let refl = env_col * (0.34 + 0.52 * fres);
            (base.lerp(refl, 0.72) + Vec3::splat(s * 0.85), 1.0)
        }
        CadMaterialKind::Hologram => {
            let s = spec_with(84.0, 0.65);
            let holo_fres = (1.0 - ndotv).powf(1.8);
            let scan_beam = (1.0 - ((dy - 0.15).abs() * 4.5).clamp(0.0, 1.0)).powf(1.8);
            let fine_scan = 0.80 + 0.20 * ((dy * 24.0).sin() * 0.5 + 0.5);
            let gx = (dx * 4.0).fract().abs();
            let gy = (dy * 4.0).fract().abs();
            let grid_hit = if gx < 0.09 || gx > 0.91 || gy < 0.09 || gy > 0.91 { 1.0 } else { 0.0 };
            let irid = spectral(ndotv * 0.42 + n.x * 0.16 - n.y * 0.14);
            let rim_col = Vec3::new(0.22, 0.96, 1.0)
                .lerp(Vec3::new(0.74, 0.30, 1.0), ((n.y * 3.0).sin() * 0.5 + 0.5) * 0.55)
                .lerp(irid, 0.24);
            let mut col = Vec3::new(0.04, 0.58, 0.92)
                .lerp(rim_col * 1.15, (0.20 + 0.82 * holo_fres).clamp(0.0, 1.0))
                * fine_scan
                * (0.70 + 0.36 * diff);
            col += rim_col * grid_hit * (0.16 + 0.42 * holo_fres + 0.25 * scan_beam);
            col += Vec3::new(0.45, 0.96, 1.0).lerp(irid, 0.3) * scan_beam * 0.38;
            col += Vec3::new(0.75, 0.98, 1.0) * (s * 0.85);
            let a = (0.24 + 0.60 * holo_fres + scan_beam * 0.20 + grid_hit * 0.12 + s * 0.30)
                .clamp(0.22, 0.96);
            (col.clamp(Vec3::ZERO, Vec3::ONE), a)
        }
    }
}

#[inline]
fn vec3_one() -> Vec3 {
    Vec3::ONE
}

pub fn paint_material_sphere_preview(
    ui: &egui::Ui,
    center: Pos2,
    radius: f32,
    kind: CadMaterialKind,
    previews: Option<&MaterialPreviewTextures>,
) {
    let rect = Rect::from_center_size(center, vec2(radius * 2.0, radius * 2.0));
    if let Some(tid) = previews.and_then(|p| p.texture_id(kind)) {
        ui.painter().image(
            tid,
            rect,
            Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    } else {
        let fallback = match kind {
            CadMaterialKind::SculptClay => Color32::from_rgb(174, 84, 58),
            CadMaterialKind::BronzeGold => Color32::from_rgb(194, 146, 68),
            CadMaterialKind::GreenPlastic => Color32::from_rgb(24, 158, 72),
            CadMaterialKind::DarkRubber => Color32::from_rgb(36, 38, 42),
            CadMaterialKind::ReflectivePolycarbonate => Color32::from_rgb(84, 92, 104),
            CadMaterialKind::Hologram => Color32::from_rgb(48, 212, 245),
            _ => Color32::from_rgb(148, 150, 156),
        };
        ui.painter().circle_filled(center, radius, fallback);
    }
}

/// Renders the searchable 13-material list with sphere previews inside any menu or popup.
/// Returns `true` when the user picks a material.
pub fn render_material_picker_list(
    ui: &mut egui::Ui,
    selected: &mut CadMaterialKind,
    previews: Option<&MaterialPreviewTextures>,
    search: &mut String,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    width: f32,
    max_height: f32,
) -> bool {
    let pal = active_palette(ui.ctx());
    let base_id = egui::Id::new(id_salt);
    let mut picked = false;

    ui.spacing_mut().item_spacing.y = 6.0;
    ShredderTextField::new(search)
        .icon(icons::MAGNIFYING_GLASS)
        .placeholder("Search materials...")
        .width(width)
        .height(metrics::FIELD_HEIGHT)
        .show(ui);

    let q = search.trim().to_lowercase();
    egui::ScrollArea::vertical()
        .id_salt(base_id.with("scroll"))
        .max_height(max_height)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 3.0;
            let row_w = ui.available_width().max(width - 4.0);
            let mut any_match = false;
            for kind in CadMaterialKind::ALL {
                let name = kind.name();
                if !q.is_empty()
                    && !name.to_lowercase().contains(&q)
                    && !kind.search_keywords().contains(&q)
                {
                    continue;
                }
                any_match = true;
                let is_selected = *selected == kind;
                let (rect, resp) =
                    ui.allocate_exact_size(vec2(row_w, metrics::DROPDOWN_HEIGHT), Sense::click());
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                }

                let t = ui.ctx().animate_bool_with_time(
                    base_id.with(("mat_row", kind.index())),
                    is_selected || resp.hovered(),
                    0.12,
                );
                let row_bg = lerp_color(
                    Color32::TRANSPARENT,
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
                    row_bg,
                );

                let sphere_center = pos2(rect.left() + 18.0, rect.center().y);
                paint_material_sphere_preview(ui, sphere_center, 12.0, kind, previews);

                let text_col = if is_selected {
                    pal.accent_fg
                } else {
                    pal.text_primary
                };
                let label_galley = ui.painter().layout_no_wrap(
                    name.to_owned(),
                    text_font(13.0),
                    text_col,
                );
                let text_left = rect.left() + 38.0;
                let max_text_w = (rect.right() - 8.0 - text_left).max(20.0);
                let text_pos = pos2(text_left, rect.center().y - label_galley.size().y * 0.5);
                ui.painter()
                    .with_clip_rect(Rect::from_min_max(
                        pos2(text_left, rect.top()),
                        pos2(text_left + max_text_w, rect.bottom()),
                    ))
                    .galley(text_pos, label_galley, text_col);

                if resp.clicked() {
                    *selected = kind;
                    picked = true;
                }
            }

            if !any_match {
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new("No matching materials")
                        .font(text_font(11.5))
                        .color(pal.text_muted),
                );
            }
        });

    picked
}

pub fn register_cad_surface_shader(app: &mut App) {
    let _ = app.world_mut().resource_mut::<Assets<Shader>>().insert(
        &CAD_SURFACE_SHADER_HANDLE,
        Shader::from_wgsl(CAD_SURFACE_WGSL, "shredder/cad_surface.wgsl"),
    );
    app.add_plugins(MaterialPlugin::<CadSurfaceMaterial>::default())
        .add_systems(Startup, setup_material_previews);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_materials_have_short_distinct_names_and_reflective_poly_exists() {
        assert_eq!(CadMaterialKind::ALL.len(), 15);
        let mut names = std::collections::HashSet::new();
        let mut indices = std::collections::HashSet::new();
        for kind in CadMaterialKind::ALL {
            assert!(
                kind.name().len() <= 16,
                "material name '{}' should be concise",
                kind.name()
            );
            assert!(names.insert(kind.name()));
            assert!(indices.insert(kind.index()));
            let preview = rasterize_material_sphere_preview(kind, 32);
            assert_eq!(preview.width(), 32);
            assert_eq!(preview.height(), 32);
        }
        assert!(
            CadMaterialKind::ReflectivePolycarbonate
                .search_keywords()
                .contains("polycarbonate")
        );
        assert!(
            CadMaterialKind::Hologram
                .search_keywords()
                .contains("hologram")
        );
        assert!(CadMaterialKind::Hologram.is_translucent());
    }
}
