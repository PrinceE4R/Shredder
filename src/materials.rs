use std::f32::consts::PI;

use bevy::{
    asset::RenderAssetUsages,
    image::ImageSampler,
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

const CAD_SURFACE_WGSL: &str = include_str!("cad_surface.wgsl");
pub const CAD_SURFACE_SHADER_HANDLE: Handle<Shader> =
    bevy::asset::uuid_handle!("4c8a1f3d-27b9-4e11-b86d-50a2c7e3190f");

/// Category grouping for the Material picker filter pills.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MaterialCategory {
    #[default]
    All,
    Studio,
    Metals,
    Analysis,
}

impl MaterialCategory {
    pub const ALL: [Self; 4] = [Self::All, Self::Studio, Self::Metals, Self::Analysis];

    pub const fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Studio => "Studio",
            Self::Metals => "Metals",
            Self::Analysis => "Analysis",
        }
    }
}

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
    LiquidChrome = 15,
}

impl CadMaterialKind {
    pub const ALL: [Self; 16] = [
        Self::Default,
        Self::SculptClay,
        Self::AluminiumSteel,
        Self::BronzeGold,
        Self::RainbowMetalLight,
        Self::RainbowMetalDark,
        Self::GreenPlastic,
        Self::DarkRubber,
        Self::RainbowGlass,
        Self::ZebraStripes,
        Self::CheckNormalMatcap,
        Self::GaussianK,
        Self::MeanH,
        Self::ReflectivePolycarbonate,
        Self::Hologram,
        Self::LiquidChrome,
    ];

    #[inline]
    pub const fn index(self) -> usize {
        self as usize
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::SculptClay => "Sculpt Clay",
            Self::AluminiumSteel => "Aluminium Steel",
            Self::BronzeGold => "Bronze-Gold",
            Self::RainbowMetalLight => "Rainbow Metal Light",
            Self::RainbowMetalDark => "Rainbow Metal Dark",
            Self::GreenPlastic => "Green Plastic",
            Self::DarkRubber => "Dark Rubber",
            Self::RainbowGlass => "Rainbow Glass",
            Self::ZebraStripes => "Zebra Stripes",
            Self::CheckNormalMatcap => "Check Normal Matcap",
            Self::GaussianK => "Gaussian K",
            Self::MeanH => "Mean H",
            Self::ReflectivePolycarbonate => "Reflective Poly",
            Self::Hologram => "Hologram",
            Self::LiquidChrome => "Liquid Chrome",
        }
    }

    /// Compact tile label that fits cleanly inside 3-column material grid tiles without clipping.
    pub const fn short_name(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::SculptClay => "Sculpt Clay",
            Self::AluminiumSteel => "Aluminium",
            Self::BronzeGold => "Bronze-Gold",
            Self::RainbowMetalLight => "Rainbow Light",
            Self::RainbowMetalDark => "Rainbow Dark",
            Self::GreenPlastic => "Green Plastic",
            Self::DarkRubber => "Dark Rubber",
            Self::RainbowGlass => "Rainbow Glass",
            Self::ZebraStripes => "Zebra Stripes",
            Self::CheckNormalMatcap => "Check Normal",
            Self::GaussianK => "Gaussian K",
            Self::MeanH => "Mean H",
            Self::ReflectivePolycarbonate => "Reflective Poly",
            Self::Hologram => "Hologram",
            Self::LiquidChrome => "Liquid Chrome",
        }
    }

    /// Descriptive style note displayed in tooltips.
    pub const fn subtitle(self) -> &'static str {
        match self {
            Self::Default => "Neutral Studio CAD Grey",
            Self::SculptClay => "Warm Terracotta Sculpting Clay",
            Self::AluminiumSteel => "Solid Metallic / Aluminium Steel",
            Self::BronzeGold => "Satin Architectural Bronze-Gold",
            Self::RainbowMetalLight => "Iridescent SilverMetal",
            Self::RainbowMetalDark => "Iridescent DarkSilverMetal",
            Self::GreenPlastic => "Glossy Emerald CAD Polymer",
            Self::DarkRubber => "Matte Vulcanized Elastomer",
            Self::RainbowGlass => "Clear Glass with Angle Dispersion",
            Self::ZebraStripes => "Surface Analyser Reflection Lines",
            Self::CheckNormalMatcap => "Blender View-Space Normal Matcap",
            Self::GaussianK => "Gaussian Curvature Heatmap",
            Self::MeanH => "Mean Curvature Heatmap",
            Self::ReflectivePolycarbonate => "Smoked Mirror Clearcoat",
            Self::Hologram => "Translucent Lattice Scanline",
            Self::LiquidChrome => "Mirror Chrome with Cobalt & Magenta Rim",
        }
    }

    /// Extra keywords matched by material & object search bars alongside [`Self::name`].
    pub const fn search_keywords(self) -> &'static str {
        match self {
            Self::Default => "studio matte grey",
            Self::SculptClay => "terracotta clay sculpt zbrush",
            Self::AluminiumSteel => "solid metallic aluminium aluminum steel brushed metal",
            Self::ReflectivePolycarbonate => "reflective polycarbonate metallic chrome mirror hdri",
            Self::BronzeGold => "bronze gold brass metallic",
            Self::RainbowMetalLight => "rainbow metal light iridescent silver silvermetal prism",
            Self::RainbowMetalDark => "rainbow metal dark iridescent darksilvermetal obsidian prism",
            Self::GreenPlastic => "green plastic emerald gloss polymer",
            Self::DarkRubber => "dark rubber matte black elastomer",
            Self::RainbowGlass => "rainbow glass dispersion clearcoat crystal prism",
            Self::Hologram => "hologram holographic sci-fi translucent scanline cyan neon glow",
            Self::LiquidChrome => "liquid chrome mirror metallic cobalt magenta dispersion reflection",
            Self::ZebraStripes => "zebra stripes surface analyser analyzer curvature iso",
            Self::CheckNormalMatcap => "check normal matcap blender normals map",
            Self::GaussianK => "gaussian curvature k heatmap",
            Self::MeanH => "mean curvature h heatmap",
        }
    }

    #[inline]
    pub const fn is_translucent(self) -> bool {
        matches!(self, Self::RainbowGlass | Self::Hologram)
    }

    #[inline]
    pub const fn category(self) -> MaterialCategory {
        match self {
            Self::Default
            | Self::SculptClay
            | Self::GreenPlastic
            | Self::DarkRubber
            | Self::RainbowGlass
            | Self::Hologram => MaterialCategory::Studio,
            Self::AluminiumSteel
            | Self::ReflectivePolycarbonate
            | Self::BronzeGold
            | Self::RainbowMetalLight
            | Self::RainbowMetalDark
            | Self::LiquidChrome => MaterialCategory::Metals,
            Self::ZebraStripes
            | Self::CheckNormalMatcap
            | Self::GaussianK
            | Self::MeanH => MaterialCategory::Analysis,
        }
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

/// CPU-rendered 4x4-supersampled sphere preview thumbnails matching the viewport shaders.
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
        let img = rasterize_material_sphere_preview(kind, 64);
        let handle = images.add(img);
        let tid = egui_user_textures.add_image(EguiTextureHandle::Strong(handle.clone()));
        handles[kind.index()] = handle;
        egui_ids[kind.index()] = tid;
    }

    commands.insert_resource(MaterialPreviewTextures { handles, egui_ids });
}

/// Renders a 4x4-supersampled, border-halo-free sphere preview thumbnail for `kind`.
pub fn rasterize_material_sphere_preview(kind: CadMaterialKind, size: u32) -> Image {
    let size = size.max(16);
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    let center = size as f32 * 0.5;
    let radius = size as f32 * 0.455;

    let v = Vec3::Z;
    let l1 = Vec3::new(0.56, 0.54, 0.63).normalize();
    let l2 = Vec3::new(-0.62, -0.35, 0.70).normalize();

    const SSAA: usize = 4;
    const INV_SSAA: f32 = 1.0 / (SSAA as f32);
    const INV_SAMPLES: f32 = 1.0 / ((SSAA * SSAA) as f32);

    for py in 0..size {
        for px in 0..size {
            let mut sum_rgb = Vec3::ZERO;
            let mut sum_a = 0.0_f32;

            for sy in 0..SSAA {
                let fy = py as f32 + (sy as f32 + 0.5) * INV_SSAA;
                let dy = -(fy - center) / radius;
                for sx in 0..SSAA {
                    let fx = px as f32 + (sx as f32 + 0.5) * INV_SSAA;
                    let dx = (fx - center) / radius;
                    let r2 = dx * dx + dy * dy;
                    if r2 >= 1.0 {
                        continue;
                    }
                    let dz = (1.0 - r2).sqrt();
                    let n = Vec3::new(dx, dy, dz).normalize();
                    let (srgb, alpha) = shade_preview_sample(kind, n, v, l1, l2, dx, dy, dz);
                    sum_rgb += srgb * alpha;
                    sum_a += alpha;
                }
            }

            if sum_a > 1e-4 {
                let straight = (sum_rgb / sum_a).clamp(Vec3::ZERO, Vec3::ONE);
                let out_a = (sum_a * INV_SAMPLES).clamp(0.0, 1.0);
                let idx = ((py * size + px) * 4) as usize;
                rgba[idx] = (straight.x * 255.0).round() as u8;
                rgba[idx + 1] = (straight.y * 255.0).round() as u8;
                rgba[idx + 2] = (straight.z * 255.0).round() as u8;
                rgba[idx + 3] = (out_a * 255.0).round() as u8;
            }
        }
    }

    // 1px RGB alpha-bleed dilation into empty border pixels (keeping alpha = 0) so linear
    // texture filtering along the silhouette never blends with black or white background texels.
    let src = rgba.clone();
    let w = size as i32;
    let h = size as i32;
    for py in 0..h {
        for px in 0..w {
            let idx = ((py * w + px) * 4) as usize;
            if src[idx + 3] > 0 {
                continue;
            }
            let mut acc_r = 0u32;
            let mut acc_g = 0u32;
            let mut acc_b = 0u32;
            let mut hits = 0u32;
            for oy in -1..=1 {
                let ny = py + oy;
                if ny < 0 || ny >= h {
                    continue;
                }
                for ox in -1..=1 {
                    let nx = px + ox;
                    if nx < 0 || nx >= w {
                        continue;
                    }
                    let nidx = ((ny * w + nx) * 4) as usize;
                    if src[nidx + 3] > 0 {
                        acc_r += src[nidx] as u32;
                        acc_g += src[nidx + 1] as u32;
                        acc_b += src[nidx + 2] as u32;
                        hits += 1;
                    }
                }
            }
            if hits > 0 {
                rgba[idx] = (acc_r / hits) as u8;
                rgba[idx + 1] = (acc_g / hits) as u8;
                rgba[idx + 2] = (acc_b / hits) as u8;
                rgba[idx + 3] = 0;
            }
        }
    }

    let mut image = Image::new(
        Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        rgba,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = ImageSampler::linear();
    image
}

#[inline]
fn smoothstep_cpu(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0).max(1e-5)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn aces_filmic_cpu(x: Vec3) -> Vec3 {
    let a = 2.51;
    let b = 0.03;
    let c = 2.43;
    let d = 0.59;
    let e = 0.14;
    ((x * (x * a + Vec3::splat(b))) / (x * (x * c + Vec3::splat(d)) + Vec3::splat(e)))
        .clamp(Vec3::ZERO, Vec3::ONE)
}

fn linear_to_srgb_cpu(c: Vec3) -> Vec3 {
    Vec3::new(
        c.x.clamp(0.0, 1.0).powf(1.0 / 2.2),
        c.y.clamp(0.0, 1.0).powf(1.0 / 2.2),
        c.z.clamp(0.0, 1.0).powf(1.0 / 2.2),
    )
}

fn iridescent_rainbow_cpu(phase_in: f32) -> Vec3 {
    let p = phase_in * 2.0 * PI;
    let raw = Vec3::new(
        0.5 + 0.5 * p.cos(),
        0.5 + 0.5 * (p + 2.094_395_2).cos(),
        0.5 + 0.5 * (p + 4.188_790_3).cos(),
    )
    .clamp(Vec3::splat(0.02), Vec3::ONE);
    Vec3::new(raw.x.powf(1.15), raw.y.powf(1.15), raw.z.powf(1.15))
}

fn studio_env_cpu(dir: Vec3, roughness: f32) -> Vec3 {
    let d = dir.normalize_or_zero();
    let up = d.y;
    let floor_col = Vec3::new(0.065, 0.070, 0.084);
    let mid_col = Vec3::new(0.21, 0.23, 0.27);
    let zenith_col = Vec3::new(0.48, 0.53, 0.62);
    let t0 = smoothstep_cpu(-0.52, 0.06, up);
    let t1 = smoothstep_cpu(-0.32, 0.48, up);
    let mut col = floor_col.lerp(mid_col, t0).lerp(zenith_col, t1);
    let blur = 0.05 + (0.46 - 0.05) * roughness * roughness;
    let sb1_d = Vec3::new(0.44, 0.56, 0.70).normalize();
    let sb1 = smoothstep_cpu(0.84 - blur, 0.97, d.dot(sb1_d));
    col += Vec3::new(1.55, 1.50, 1.42) * sb1 * (1.0 - 0.52 * roughness);
    let sb2_d = Vec3::new(-0.72, 0.38, 0.58).normalize();
    let sb2 = smoothstep_cpu(0.76 - blur, 0.95, d.dot(sb2_d));
    col += Vec3::new(0.74, 0.88, 1.12) * sb2 * (1.0 - 0.42 * roughness);
    let band = (-((up - 0.14) / (0.085 + roughness * 0.34)).powi(2)).exp();
    col += Vec3::new(0.36, 0.39, 0.45) * band * (1.0 - 0.48 * roughness);
    col
}

fn ggx_pbr_cpu(
    n: Vec3,
    v: Vec3,
    l1: Vec3,
    l2: Vec3,
    albedo: Vec3,
    metallic: f32,
    roughness: f32,
    f0_override: Vec3,
    clearcoat: f32,
    cc_rough: f32,
    ibl_scale: f32,
) -> Vec3 {
    // Clamp grazing ndotv cleanly so the 1px sphere silhouette never spikes to pure white.
    let ndotv = n.dot(v).max(0.12);
    let f0 = f0_override.lerp(albedo, metallic);
    let eval_l = |l: Vec3, rad: Vec3| -> Vec3 {
        let ndotl = n.dot(l).max(0.0);
        if ndotl <= 1e-4 {
            return Vec3::ZERO;
        }
        let h = (l + v).normalize();
        let ndoth = n.dot(h).max(0.0);
        let hdotv = h.dot(v).max(0.0);
        let a = (roughness * roughness).max(0.003);
        let a2 = a * a;
        let denom = ndoth * ndoth * (a2 - 1.0) + 1.0;
        let d = a2 / (PI * denom * denom).max(1e-5);
        let r = roughness + 1.0;
        let k = (r * r) / 8.0;
        let g = (ndotv / (ndotv * (1.0 - k) + k)) * (ndotl / (ndotl * (1.0 - k) + k));
        let p = (1.0 - hdotv).clamp(0.0, 1.0).powi(5);
        let f = f0 + (Vec3::ONE - f0) * p;
        let spec = (f * (d * g)) / (4.0 * ndotv * ndotl).max(0.02);
        let kd = (Vec3::ONE - f) * (1.0 - metallic);
        let mut out = (kd * albedo / PI + spec) * rad * ndotl;
        if clearcoat > 0.001 {
            let acc = (cc_rough * cc_rough).max(0.002);
            let acc2 = acc * acc;
            let dcc_den = ndoth * ndoth * (acc2 - 1.0) + 1.0;
            let dcc = acc2 / (PI * dcc_den * dcc_den).max(1e-5);
            let fcc = 0.04 + 0.96 * p;
            out += Vec3::splat((dcc * 0.5 * fcc) / (4.0 * ndotv * ndotl).max(0.02))
                * rad
                * ndotl
                * clearcoat;
        }
        out
    };
    let mut lo = eval_l(l1, Vec3::new(2.35, 2.28, 2.18)) + eval_l(l2, Vec3::new(0.88, 1.00, 1.20));
    let p_ibl = (1.0 - ndotv).clamp(0.0, 1.0).powi(5);
    let max_f = Vec3::splat(1.0 - roughness).max(f0);
    let f_ibl = f0 + (max_f - f0) * p_ibl;
    let kd_ibl = (Vec3::ONE - f_ibl) * (1.0 - metallic);
    lo += studio_env_cpu(n, 0.92) * albedo * kd_ibl * 0.78;
    let r = (-v).reflect(n);
    lo += studio_env_cpu(r, roughness) * f_ibl * (0.95 - 0.53 * roughness) * ibl_scale;
    if clearcoat > 0.001 {
        let ccf = 0.045 + (1.0 - cc_rough - 0.045).max(0.0) * p_ibl;
        lo += studio_env_cpu(r, cc_rough) * Vec3::splat(ccf * clearcoat * 1.10);
    }
    lo
}

fn heatmap_scientific_k_cpu(t_in: f32) -> Vec3 {
    let u = (t_in * 0.5 + 0.5).clamp(0.0, 1.0);
    let c0 = Vec3::new(0.06, 0.16, 0.78);
    let c1 = Vec3::new(0.02, 0.72, 0.88);
    let c2 = Vec3::new(0.10, 0.80, 0.30);
    let c3 = Vec3::new(0.98, 0.80, 0.08);
    let c4 = Vec3::new(0.92, 0.12, 0.14);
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

fn heatmap_scientific_h_cpu(t_in: f32) -> Vec3 {
    let u = (t_in * 0.5 + 0.5).clamp(0.0, 1.0);
    let c_neg = Vec3::new(0.06, 0.46, 0.96);
    let c_mid = Vec3::new(0.14, 0.82, 0.48);
    let c_pos = Vec3::new(0.96, 0.16, 0.44);
    if u < 0.5 {
        c_neg.lerp(c_mid, u * 2.0)
    } else {
        c_mid.lerp(c_pos, (u - 0.5) * 2.0)
    }
}

#[allow(clippy::too_many_arguments)]
fn shade_preview_sample(
    kind: CadMaterialKind,
    n: Vec3,
    v: Vec3,
    l1: Vec3,
    l2: Vec3,
    dx: f32,
    dy: f32,
    dz: f32,
) -> (Vec3, f32) {
    let ndotv = dz.clamp(0.08, 1.0);
    // Gentle silhouette vignette on shaded PBR orbs prevents any harsh white edge halo on dark/light cards.
    let edge_vignette = 0.78 + 0.22 * smoothstep_cpu(0.0, 0.30, dz);
    let finish_pbr = |lin: Vec3, a: f32, vignette: bool| -> (Vec3, f32) {
        let s = linear_to_srgb_cpu(aces_filmic_cpu(lin.max(Vec3::ZERO)));
        (if vignette { s * edge_vignette } else { s }, a)
    };

    match kind {
        CadMaterialKind::Default => {
            let lin = ggx_pbr_cpu(
                n,
                v,
                l1,
                l2,
                Vec3::new(0.40, 0.42, 0.45),
                0.0,
                0.48,
                Vec3::splat(0.04),
                0.0,
                0.2,
                0.62,
            );
            finish_pbr(lin, 1.0, true)
        }
        CadMaterialKind::SculptClay => {
            let mut lin = ggx_pbr_cpu(
                n,
                v,
                l1,
                l2,
                Vec3::new(0.56, 0.145, 0.075),
                0.0,
                0.62,
                Vec3::splat(0.035),
                0.0,
                0.2,
                0.40,
            );
            let wrap = ((n.dot(l1) + 0.45) / 1.45).clamp(0.0, 1.0);
            let sss = wrap * (1.0 - n.dot(l1).max(0.0));
            let rim = (1.0 - ndotv).powf(2.8) * 0.15;
            lin += Vec3::new(0.58, 0.16, 0.06) * (sss * 0.46) + Vec3::new(0.62, 0.26, 0.15) * rim;
            finish_pbr(lin, 1.0, true)
        }
        CadMaterialKind::AluminiumSteel => {
            let f0 = Vec3::new(0.85, 0.88, 0.92);
            let lin = ggx_pbr_cpu(n, v, l1, l2, f0, 1.0, 0.22, f0, 0.0, 0.1, 1.15);
            finish_pbr(lin, 1.0, true)
        }
        CadMaterialKind::BronzeGold => {
            let f0 = Vec3::new(0.96, 0.72, 0.29);
            let lin = ggx_pbr_cpu(n, v, l1, l2, f0, 1.0, 0.23, f0, 0.0, 0.1, 1.12);
            finish_pbr(lin, 1.0, true)
        }
        CadMaterialKind::RainbowMetalLight => {
            let phase = (1.0 - ndotv) * 1.15 + n.x * 0.28 + n.y * 0.22 + 0.08;
            let irid = iridescent_rainbow_cpu(phase);
            let irid_mix = 0.26 + 0.56 * smoothstep_cpu(0.05, 0.85, 1.0 - ndotv);
            let silver = Vec3::new(0.88, 0.90, 0.94);
            let f0 = silver.lerp(silver.lerp(irid * 1.22, 0.78), irid_mix);
            let mut lin = ggx_pbr_cpu(n, v, l1, l2, f0, 1.0, 0.16, f0, 0.45, 0.06, 1.20);
            lin += irid * (0.07 + 0.24 * (1.0 - ndotv).powf(1.55));
            finish_pbr(lin, 1.0, true)
        }
        CadMaterialKind::RainbowMetalDark => {
            let phase = (1.0 - ndotv) * 1.25 - n.x * 0.26 + n.y * 0.28 + 0.42;
            let irid = iridescent_rainbow_cpu(phase);
            let irid_strength = 0.24 + 0.68 * smoothstep_cpu(0.06, 0.86, 1.0 - ndotv);
            let base_dark = Vec3::new(0.15, 0.17, 0.21).lerp(irid * 0.62, irid_strength * 0.72);
            let f0 = Vec3::new(0.24, 0.27, 0.33).lerp(irid * 1.12, irid_strength);
            let mut lin =
                ggx_pbr_cpu(n, v, l1, l2, base_dark, 0.96, 0.17, f0, 0.58, 0.06, 1.14);
            lin += irid * (0.045 + 0.24 * (1.0 - ndotv).powf(1.65));
            finish_pbr(lin, 1.0, true)
        }
        CadMaterialKind::GreenPlastic => {
            let mut lin = ggx_pbr_cpu(
                n,
                v,
                l1,
                l2,
                Vec3::new(0.028, 0.40, 0.11),
                0.0,
                0.30,
                Vec3::splat(0.044),
                0.95,
                0.055,
                0.85,
            );
            lin += Vec3::new(0.015, 0.14, 0.04) * ((1.0 - ndotv) * 0.22);
            finish_pbr(lin, 1.0, true)
        }
        CadMaterialKind::DarkRubber => {
            let mut lin = ggx_pbr_cpu(
                n,
                v,
                l1,
                l2,
                Vec3::new(0.052, 0.055, 0.062),
                0.0,
                0.78,
                Vec3::splat(0.028),
                0.0,
                0.4,
                0.34,
            );
            lin += Vec3::new(0.20, 0.21, 0.24) * ((1.0 - ndotv).powf(3.2) * 0.12);
            finish_pbr(lin, 1.0, true)
        }
        CadMaterialKind::RainbowGlass => {
            let r = (-v).reflect(n);
            let env_refl = studio_env_cpu(r, 0.03);
            let env_refr = studio_env_cpu((n * -0.35 - v).normalize(), 0.05);
            let fres = (1.0 - ndotv).powf(2.4);
            let disp_phase = (1.0 - ndotv) * 1.85 + n.x * 0.45 - n.y * 0.35;
            let disp_spec = iridescent_rainbow_cpu(disp_phase);
            let prism_angle = smoothstep_cpu(0.30, 0.78, 1.0 - ndotv);
            let caustic_band = 0.45 + 0.55 * ((n.x * 1.5 + n.y * 1.2) * PI).sin().abs();
            let prism_mask = prism_angle * caustic_band;
            let h1 = (l1 + v).normalize();
            let spec = h1.dot(n).max(0.0).powf(110.0) * 1.6;
            let clear_body = env_refr * Vec3::new(0.92, 0.98, 1.0);
            let lin = clear_body.lerp(env_refl * 1.20, (0.08 + 0.74 * fres).clamp(0.0, 0.92))
                + disp_spec * prism_mask * 0.88
                + Vec3::splat(spec);
            let a = (0.28 + 0.58 * fres + prism_mask * 0.22 + spec * 0.35).clamp(0.24, 0.94);
            finish_pbr(lin, a, false)
        }
        CadMaterialKind::ZebraStripes => {
            let r = (-v).reflect(n).normalize();
            let proj = (r.x * 0.35 + r.y * 0.92) * 5.2;
            let s = (proj * 2.0 * PI).sin();
            let z = smoothstep_cpu(-0.18, 0.18, s);
            let shade = 0.84 + 0.16 * n.dot(l1).max(0.0);
            (
                Vec3::new(0.035, 0.038, 0.044).lerp(Vec3::splat(0.96), z) * shade,
                1.0,
            )
        }
        CadMaterialKind::CheckNormalMatcap => (
            Vec3::new(
                0.5 + 0.5 * n.x,
                0.5 + 0.5 * n.y,
                0.5 + 0.5 * n.z.max(0.0),
            ),
            1.0,
        ),
        CadMaterialKind::GaussianK => {
            let k_val = ((dx * dx - dy * dy) * 1.35 + 0.15).clamp(-1.0, 1.0);
            let c = heatmap_scientific_k_cpu(k_val);
            let diff = 0.62 + 0.30 * n.dot(l1).max(0.0) + 0.10 * n.dot(l2).max(0.0);
            let h1 = (l1 + v).normalize();
            let spec = n.dot(h1).max(0.0).powf(36.0) * 0.14;
            ((c * diff + Vec3::splat(spec)).clamp(Vec3::ZERO, Vec3::ONE), 1.0)
        }
        CadMaterialKind::MeanH => {
            let h_val = ((dx * 0.7 + dy * 0.7) * 0.95).clamp(-1.0, 1.0);
            let c = heatmap_scientific_h_cpu(h_val);
            let diff = 0.62 + 0.30 * n.dot(l1).max(0.0) + 0.10 * n.dot(l2).max(0.0);
            let h1 = (l1 + v).normalize();
            let spec = n.dot(h1).max(0.0).powf(36.0) * 0.14;
            ((c * diff + Vec3::splat(spec)).clamp(Vec3::ZERO, Vec3::ONE), 1.0)
        }
        CadMaterialKind::ReflectivePolycarbonate => {
            let lin = ggx_pbr_cpu(
                n,
                v,
                l1,
                l2,
                Vec3::new(0.055, 0.062, 0.078),
                0.58,
                0.22,
                Vec3::new(0.24, 0.27, 0.32),
                1.0,
                0.045,
                1.25,
            );
            finish_pbr(lin, 1.0, true)
        }
        CadMaterialKind::Hologram => {
            let holo_fres = (1.0 - ndotv).powf(1.85);
            let scan_beam = (1.0 - ((dy - 0.15).abs() * 4.5).clamp(0.0, 1.0)).powf(1.8);
            let fine_scan = 0.78 + 0.22 * ((dy * 26.0).sin() * 0.5 + 0.5);
            let gx = (dx * 4.0).fract().abs();
            let gy = (dy * 4.0).fract().abs();
            let grid_hit = if gx < 0.08 || gx > 0.92 || gy < 0.08 || gy > 0.92 {
                1.0
            } else {
                0.0
            };
            let irid = iridescent_rainbow_cpu((1.0 - ndotv) * 0.85 + n.x * 0.14);
            let rim_col = Vec3::new(0.10, 0.88, 1.0)
                .lerp(
                    Vec3::new(0.68, 0.20, 1.0),
                    ((n.y * 3.0).sin() * 0.5 + 0.5) * 0.52,
                )
                .lerp(irid, 0.28);
            let mut lin = Vec3::new(0.015, 0.32, 0.68)
                .lerp(rim_col * 1.35, (0.16 + 0.86 * holo_fres).clamp(0.0, 1.0))
                * fine_scan;
            lin += rim_col * grid_hit * (0.16 + 0.48 * holo_fres + 0.30 * scan_beam);
            lin += Vec3::new(0.25, 0.92, 1.0).lerp(irid, 0.32) * scan_beam * 0.42;
            let a = (0.26 + 0.60 * holo_fres + scan_beam * 0.20 + grid_hit * 0.14).clamp(0.24, 0.94);
            finish_pbr(lin, a, false)
        }
        CadMaterialKind::LiquidChrome => {
            let r = (-v).reflect(n).normalize();
            let y = r.y;
            let az = r.z.atan2(r.x);
            let base = Vec3::new(0.03, 0.035, 0.045)
                .lerp(Vec3::new(0.14, 0.16, 0.20), smoothstep_cpu(-0.4, 0.6, y));
            let strip1 = smoothstep_cpu(0.55, 0.92, r.dot(Vec3::new(0.35, 0.88, 0.30).normalize()));
            let strip2 = smoothstep_cpu(0.68, 0.96, r.dot(Vec3::new(-0.65, 0.52, -0.50).normalize()));
            let horizon = (-y.abs() * 9.0).exp() * (0.55 + 0.45 * (az * 2.0).sin());
            let env = base
                + Vec3::new(1.0, 1.0, 1.02) * strip1 * 1.25
                + Vec3::new(0.75, 0.85, 1.0) * strip2 * 0.72
                + Vec3::new(0.32, 0.36, 0.42) * horizon;
            let fresnel = (1.0 - ndotv).powf(3.2);
            let ndotl = n.dot(Vec3::new(0.45, 0.82, 0.38).normalize()).max(0.0);
            let disp = Vec3::new(0.0, 0.42, 0.95).lerp(
                Vec3::new(0.86, 0.08, 0.72),
                0.5 + 0.5 * (r.x * 4.2 + r.z * 3.1).sin(),
            );
            let raw = env * (0.92 + 0.15 * ndotl) + disp * fresnel * 0.52;
            let col = Vec3::new(
                raw.x / (raw.x + 0.35) * 1.28,
                raw.y / (raw.y + 0.35) * 1.28,
                raw.z / (raw.z + 0.35) * 1.28,
            )
            .clamp(Vec3::ZERO, Vec3::ONE);
            (col * edge_vignette, 1.0)
        }
    }
}

pub fn paint_material_sphere_preview(
    ui: &egui::Ui,
    center: Pos2,
    radius: f32,
    kind: CadMaterialKind,
    previews: Option<&MaterialPreviewTextures>,
) {
    // Subtle soft contact shadow grounds the orb cleanly on both dark and light themes.
    ui.painter().circle_filled(
        pos2(center.x, center.y + radius * 0.12),
        radius * 0.92,
        Color32::from_black_alpha(38),
    );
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
            CadMaterialKind::SculptClay => Color32::from_rgb(184, 86, 56),
            CadMaterialKind::BronzeGold => Color32::from_rgb(206, 154, 72),
            CadMaterialKind::GreenPlastic => Color32::from_rgb(32, 168, 76),
            CadMaterialKind::DarkRubber => Color32::from_rgb(48, 50, 56),
            CadMaterialKind::ReflectivePolycarbonate => Color32::from_rgb(84, 92, 104),
            CadMaterialKind::Hologram => Color32::from_rgb(48, 212, 245),
            CadMaterialKind::LiquidChrome => Color32::from_rgb(168, 186, 218),
            _ => Color32::from_rgb(154, 158, 166),
        };
        ui.painter().circle_filled(center, radius * 0.91, fallback);
    }
}

/// Renders the searchable, categorized 3-column material sphere swatch grid inside any menu or popup.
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
    let cat_key = base_id.with("material_category");
    let mut active_cat = ui
        .ctx()
        .data(|d| d.get_temp::<MaterialCategory>(cat_key))
        .unwrap_or_default();
    let mut picked = false;

    ui.spacing_mut().item_spacing.y = 6.0;
    ShredderTextField::new(search)
        .icon(icons::MAGNIFYING_GLASS)
        .placeholder("Search materials...")
        .width(width)
        .height(metrics::FIELD_HEIGHT)
        .show(ui);

    // Compact category filter pills (All | Studio | Metals | Analysis)
    let pill_h = 24.0_f32;
    let pill_gap = 4.0_f32;
    let pill_w = ((width - pill_gap * (MaterialCategory::ALL.len() as f32 - 1.0))
        / MaterialCategory::ALL.len() as f32)
        .floor()
        .max(42.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = pill_gap;
        for cat in MaterialCategory::ALL {
            let is_active = active_cat == cat;
            let (rect, resp) = ui.allocate_exact_size(vec2(pill_w, pill_h), Sense::click());
            if resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            let t = ui.ctx().animate_bool_with_time(
                base_id.with(("cat_pill", cat.label())),
                is_active || resp.hovered(),
                0.12,
            );
            let bg = lerp_color(
                pal.surface_pressed,
                if is_active {
                    pal.accent_primary
                } else {
                    pal.surface_hover
                },
                t,
            );
            ui.painter()
                .rect_filled(rect, metrics::pill_radius(pill_h), bg);
            let fg = if is_active {
                pal.accent_fg
            } else if resp.hovered() {
                pal.text_primary
            } else {
                pal.text_muted
            };
            let g = ui
                .painter()
                .layout_no_wrap(cat.label().to_owned(), text_font(10.5), fg);
            ui.painter().galley(
                pos2(
                    rect.center().x - g.size().x * 0.5,
                    rect.center().y - g.size().y * 0.5,
                ),
                g,
                fg,
            );
            if resp.clicked() {
                active_cat = cat;
                ui.ctx().data_mut(|d| d.insert_temp(cat_key, active_cat));
            }
        }
    });

    let q = search.trim().to_lowercase();
    let filtered: Vec<CadMaterialKind> = CadMaterialKind::ALL
        .into_iter()
        .filter(|&kind| {
            if active_cat != MaterialCategory::All && kind.category() != active_cat {
                return false;
            }
            if !q.is_empty()
                && !kind.name().to_lowercase().contains(&q)
                && !kind.short_name().to_lowercase().contains(&q)
                && !kind.subtitle().to_lowercase().contains(&q)
                && !kind.search_keywords().contains(&q)
            {
                return false;
            }
            true
        })
        .collect();

    egui::ScrollArea::vertical()
        .id_salt(base_id.with("scroll"))
        .max_height(max_height)
        .auto_shrink([false, true])
        .show(ui, |ui| {
            let row_w = ui.available_width().max(width - 4.0);
            let gap = 6.0_f32;
            let cols: usize = if row_w >= 216.0 { 3 } else { 2 };
            let tile_w = ((row_w - gap * (cols as f32 - 1.0)) / cols as f32)
                .floor()
                .max(66.0);
            let tile_h = 68.0_f32;

            if filtered.is_empty() {
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new("No matching materials")
                        .font(text_font(11.5))
                        .color(pal.text_muted),
                );
                return;
            }

            ui.spacing_mut().item_spacing.y = gap;
            for chunk in filtered.chunks(cols) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for &kind in chunk {
                        let label = kind.short_name();
                        let is_selected = *selected == kind;
                        let (rect, resp) =
                            ui.allocate_exact_size(vec2(tile_w, tile_h), Sense::click());
                        if resp.hovered() {
                            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                        }

                        let t = ui.ctx().animate_bool_with_time(
                            base_id.with(("mat_tile", kind.index())),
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

                        let sphere_center = pos2(rect.center().x, rect.top() + 24.0);
                        paint_material_sphere_preview(ui, sphere_center, 16.5, kind, previews);

                        let text_col = if is_selected {
                            pal.accent_fg
                        } else {
                            pal.text_primary
                        };
                        let label_galley = ui.painter().layout_no_wrap(
                            label.to_owned(),
                            text_font(10.2),
                            text_col,
                        );
                        let pad_x = 4.0;
                        let avail_w = (rect.width() - pad_x * 2.0).max(16.0);
                        let text_x = if label_galley.size().x <= avail_w {
                            rect.center().x - label_galley.size().x * 0.5
                        } else {
                            rect.left() + pad_x
                        };
                        let text_y = rect.bottom() - 12.0 - label_galley.size().y * 0.5;
                        ui.painter()
                            .with_clip_rect(Rect::from_min_max(
                                pos2(rect.left() + pad_x, rect.bottom() - 22.0),
                                pos2(rect.right() - pad_x, rect.bottom() - 2.0),
                            ))
                            .galley(pos2(text_x, text_y), label_galley, text_col);

                        let _ = resp.clone().on_hover_text(format!(
                            "{} — {} ({})",
                            kind.name(),
                            kind.subtitle(),
                            kind.category().label()
                        ));
                        if resp.clicked() {
                            *selected = kind;
                            picked = true;
                        }
                    }
                });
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
        assert_eq!(CadMaterialKind::ALL.len(), 16);
        let mut names = std::collections::HashSet::new();
        let mut short_names = std::collections::HashSet::new();
        let mut indices = std::collections::HashSet::new();
        for kind in CadMaterialKind::ALL {
            assert!(
                kind.short_name().len() <= 16,
                "material short_name '{}' should be concise",
                kind.short_name()
            );
            assert!(
                kind.name().len() <= 24,
                "material name '{}' should be concise",
                kind.name()
            );
            assert!(names.insert(kind.name()));
            assert!(short_names.insert(kind.short_name()));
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
