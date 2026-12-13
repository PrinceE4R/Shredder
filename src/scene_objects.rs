#[cfg(all(not(target_os = "windows"), not(target_arch = "wasm32")))]
use std::time::{SystemTime, UNIX_EPOCH};

use bevy::{
    mesh::{Indices, PrimitiveTopology},
    prelude::*,
};
use egui_phosphor::fill as icons;

use crate::materials::CadMaterialKind;

pub const DEFAULT_EDGE_WIDTH_PX: f32 = 1.6;
pub const DEFAULT_VERTEX_RADIUS_PX: f32 = 4.6;

/// Semantic CAD object category controlling its directory icon and search metadata.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CadObjectKind {
    PackedSolid,
    Surface,
    Sketch,
    Plane,
    ReferenceImage,
    ImportedMesh,
}

impl CadObjectKind {
    pub fn icon(self) -> &'static str {
        match self {
            Self::PackedSolid => icons::CUBE,
            Self::Surface => icons::SQUARES_FOUR,
            Self::Sketch => icons::PENCIL_SIMPLE,
            Self::Plane => icons::SQUARE,
            Self::ReferenceImage => icons::IMAGE,
            Self::ImportedMesh => icons::POLYGON,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::PackedSolid => "Packed Solid",
            Self::Surface => "Surface",
            Self::Sketch => "Sketch",
            Self::Plane => "Datum Plane",
            Self::ReferenceImage => "Reference Image",
            Self::ImportedMesh => "Imported Mesh",
        }
    }

    /// Setup-owned reference canvases & imported meshes stay visible across all modes
    /// while only being selectable/editable in Setup Mode.
    pub fn is_setup_only(self) -> bool {
        matches!(self, Self::ReferenceImage | Self::ImportedMesh)
    }
}

/// Per-object local override for CAD display modes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalViewModes {
    pub show_surfaces: bool,
    pub show_wireframe_edges: bool,
    pub show_boundary_edges: bool,
    pub show_vertices: bool,
}

/// Global CAD surface material selected from the viewport toolbar.
#[derive(Resource, Clone, Copy, Debug)]
pub struct GlobalMaterialState {
    pub active: CadMaterialKind,
}

impl Default for GlobalMaterialState {
    fn default() -> Self {
        Self {
            active: CadMaterialKind::Default,
        }
    }
}

/// Core metadata and per-object local rendering overrides for every CAD object in the scene.
#[derive(Component, Clone, Debug)]
pub struct CadSceneObject {
    pub name: String,
    pub kind: CadObjectKind,
    pub created_time_24h: String,
    pub created_date: String,
    pub created_date_short: String,
    pub created_order: u64,
    pub selectable: bool,
    pub visible: bool,
    pub selected: bool,
    pub material_override: Option<CadMaterialKind>,
    pub view_mode_override: Option<LocalViewModes>,
    pub edge_color_override: Option<[u8; 3]>,
    pub edge_width_override: Option<f32>,
    pub vertex_color_override: Option<[u8; 3]>,
    pub vertex_radius_override: Option<f32>,
}

impl CadSceneObject {
    pub fn new(name: impl Into<String>, kind: CadObjectKind, created_order: u64) -> Self {
        let (created_time_24h, created_date, created_date_short) = current_local_timestamp_24h();
        Self::with_timestamp(
            name,
            kind,
            created_order,
            created_time_24h,
            created_date,
            created_date_short,
        )
    }

    pub fn with_timestamp(
        name: impl Into<String>,
        kind: CadObjectKind,
        created_order: u64,
        created_time_24h: String,
        created_date: String,
        created_date_short: String,
    ) -> Self {
        Self {
            name: name.into(),
            kind,
            created_time_24h,
            created_date,
            created_date_short,
            created_order,
            selectable: true,
            visible: true,
            selected: false,
            material_override: None,
            view_mode_override: None,
            edge_color_override: None,
            edge_width_override: None,
            vertex_color_override: None,
            vertex_radius_override: None,
        }
    }

    pub fn effective_material(&self, global: CadMaterialKind) -> CadMaterialKind {
        self.material_override.unwrap_or(global)
    }

    pub fn effective_edge_width(&self) -> f32 {
        self.edge_width_override.unwrap_or(DEFAULT_EDGE_WIDTH_PX)
    }

    pub fn effective_vertex_radius(&self) -> f32 {
        self.vertex_radius_override
            .unwrap_or(DEFAULT_VERTEX_RADIUS_PX)
    }

    pub fn has_any_override(&self) -> bool {
        self.material_override.is_some()
            || self.view_mode_override.is_some()
            || self.edge_color_override.is_some()
            || self.edge_width_override.is_some()
            || self.vertex_color_override.is_some()
            || self.vertex_radius_override.is_some()
    }

    pub fn reset_overrides(&mut self) {
        self.material_override = None;
        self.view_mode_override = None;
        self.edge_color_override = None;
        self.edge_width_override = None;
        self.vertex_color_override = None;
        self.vertex_radius_override = None;
    }

    pub fn created_label(&self) -> String {
        format!("{}-{}", self.created_time_24h, self.created_date)
    }

    /// Multi-token case-insensitive search across name, object kind, exact 24h time, date,
    /// effective material, and state attributes (`visible`/`hidden`, `selectable`/`locked`, etc.).
    pub fn matches_query(&self, query: &str, global_material: CadMaterialKind) -> bool {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return true;
        }
        let mat = self.effective_material(global_material);
        let vis_word = if self.visible { "visible shown" } else { "hidden" };
        let sel_word = if self.selectable {
            "selectable unlocked"
        } else {
            "unselectable locked"
        };
        let active_word = if self.selected { "selected active" } else { "" };
        let override_word = if self.has_any_override() {
            "custom override"
        } else {
            "default"
        };

        let extra_words = format!("{active_word} {override_word}");
        let haystack = format!(
            "{} {} {} {} {} {}-{} {}-{} {} {} {} {} {}",
            self.name,
            self.kind.label(),
            self.created_time_24h,
            self.created_date,
            self.created_date_short,
            self.created_time_24h,
            self.created_date,
            self.created_time_24h,
            self.created_date_short,
            mat.name(),
            mat.search_keywords(),
            vis_word,
            sel_word,
            extra_words
        )
        .to_lowercase();

        trimmed
            .split_whitespace()
            .all(|token| haystack.contains(&token.to_lowercase()))
    }
}

/// Companion overlay entity links owned by each `CadSceneObject`.
#[derive(Component, Clone, Debug)]
pub struct CadObjectOverlays {
    pub wireframe_edge_entity: Entity,
    pub boundary_edge_entity: Entity,
    pub vertex_balls: Vec<Entity>,
}

/// Built-in procedural CAD surface/solid presets spawnable from the Top-Bar Add menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CadPrimitivePreset {
    Cube,
    ChamferedCylinder,
    CurvedPatch,
    TorusKnot,
    StudioSphere,
}

impl CadPrimitivePreset {
    pub fn default_name(self) -> &'static str {
        match self {
            Self::Cube => "Cube",
            Self::ChamferedCylinder => "Chamfered Cylinder",
            Self::CurvedPatch => "Class-A Patch",
            Self::TorusKnot => "Torus Knot",
            Self::StudioSphere => "Studio Sphere",
        }
    }

    pub fn kind(self) -> CadObjectKind {
        match self {
            Self::CurvedPatch => CadObjectKind::Surface,
            Self::Cube | Self::ChamferedCylinder | Self::TorusKnot | Self::StudioSphere => {
                CadObjectKind::PackedSolid
            }
        }
    }

    pub fn default_z_offset(self) -> f32 {
        match self {
            Self::Cube => 0.9,
            Self::ChamferedCylinder => 1.0,
            Self::CurvedPatch => 0.65,
            Self::TorusKnot => 1.35,
            Self::StudioSphere => 1.05,
        }
    }

    /// Builds a clean Z-up triangle-list `Mesh` with positions, smooth normals, and UVs.
    pub fn build_mesh(self) -> Mesh {
        match self {
            Self::Cube => Mesh::from(Cuboid::new(1.8, 1.8, 1.8)),
            Self::ChamferedCylinder => build_chamfered_cylinder_mesh(0.95, 2.0, 0.14, 48),
            Self::CurvedPatch => build_class_a_patch_mesh(3.2, 2.4, 36, 28),
            Self::TorusKnot => build_torus_knot_mesh(0.88, 0.27, 2, 3, 120, 20),
            Self::StudioSphere => build_z_up_uv_sphere_mesh(1.05, 48, 28),
        }
    }
}

fn build_chamfered_cylinder_mesh(
    radius: f32,
    height: f32,
    chamfer: f32,
    segments: usize,
) -> Mesh {
    let segs = segments.max(12);
    let half_h = height * 0.5;
    let c = chamfer.clamp(0.02, (radius * 0.4).min(half_h * 0.4));
    let inner_r = radius - c;
    let profile: [(f32, f32); 6] = [
        (0.0, -half_h),
        (inner_r, -half_h),
        (radius, -half_h + c),
        (radius, half_h - c),
        (inner_r, half_h),
        (0.0, half_h),
    ];

    let mut positions: Vec<[f32; 3]> = Vec::new();
    let mut normals: Vec<[f32; 3]> = Vec::new();
    let mut uvs: Vec<[f32; 2]> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();

    for ring in 0..(profile.len() - 1) {
        let (r0, z0) = profile[ring];
        let (r1, z1) = profile[ring + 1];
        let dr = r1 - r0;
        let dz = z1 - z0;
        let (nr, nz) = {
            let len = (dr * dr + dz * dz).sqrt().max(1e-6);
            (dz / len, -dr / len)
        };
        let base = positions.len() as u32;
        for i in 0..=segs {
            let u = i as f32 / segs as f32;
            let theta = u * std::f32::consts::TAU;
            let (sin_t, cos_t) = theta.sin_cos();
            let n = Vec3::new(nr * cos_t, nr * sin_t, nz).normalize_or_zero();
            positions.push([r0 * cos_t, r0 * sin_t, z0]);
            normals.push(n.to_array());
            uvs.push([u, ring as f32 / (profile.len() - 1) as f32]);

            positions.push([r1 * cos_t, r1 * sin_t, z1]);
            normals.push(n.to_array());
            uvs.push([u, (ring + 1) as f32 / (profile.len() - 1) as f32]);
        }
        for i in 0..segs {
            let a = base + (i * 2) as u32;
            let b = a + 1;
            let c_idx = a + 2;
            let d = a + 3;
            indices.extend_from_slice(&[a, c_idx, b, b, c_idx, d]);
        }
    }

    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, default());
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_indices(Indices::U32(indices));
    mesh
}

fn build_class_a_patch_mesh(width: f32, depth: f32, u_steps: usize, v_steps: usize) -> Mesh {
    let eval = |u: f32, v: f32| -> Vec3 {
        let x = (u - 0.5) * width;
        let y = (v - 0.5) * depth;
        let s = (u - 0.5) * 2.0;
        let t = (v - 0.5) * 2.0;
        let z = 0.42 * (1.0 - s * s * 0.72) * (1.0 - t * t * 0.55)
            + 0.16 * (s * std::f32::consts::FRAC_PI_2).sin() * (1.0 - t * t * 0.4)
            - 0.12 * (s * s - t * t) * 0.55;
        Vec3::new(x, y, z)
    };

    let nu = u_steps.max(4);
    let nv = v_steps.max(4);
    let mut positions = Vec::with_capacity((nu + 1) * (nv + 1));
    let mut normals = Vec::with_capacity((nu + 1) * (nv + 1));
    let mut uvs = Vec::with_capacity((nu + 1) * (nv + 1));
    let mut indices = Vec::with_capacity(nu * nv * 6);
    let eps = 0.002_f32;

    for iv in 0..=nv {
        let v = iv as f32 / nv as f32;
        for iu in 0..=nu {
            let u = iu as f32 / nu as f32;
            let p = eval(u, v);
            let du = eval((u + eps).min(1.0), v) - eval((u - eps).max(0.0), v);
            let dv = eval(u, (v + eps).min(1.0)) - eval(u, (v - eps).max(0.0));
            let n = du.cross(dv).normalize_or(Vec3::Z);
            positions.push(p.to_array());
            normals.push(n.to_array());
            uvs.push([u, v]);
        }
    }

    let stride = (nu + 1) as u32;
    for iv in 0..nv as u32 {
        for iu in 0..nu as u32 {
            let a = iv * stride + iu;
            let b = a + 1;
            let c = a + stride;
            let d = c + 1;
            indices.extend_from_slice(&[a, b, d, a, d, c]);
        }
    }

    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, default());
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_indices(Indices::U32(indices));
    mesh
}

fn build_torus_knot_mesh(
    major_r: f32,
    tube_r: f32,
    p_loops: u32,
    q_loops: u32,
    tubular_segments: usize,
    radial_segments: usize,
) -> Mesh {
    let pf = p_loops as f32;
    let qf = q_loops as f32;
    let eval_center = |t: f32| -> Vec3 {
        let qt = qf * t;
        let pt = pf * t;
        let r = major_r * (0.68 + 0.32 * qt.cos());
        Vec3::new(r * pt.cos(), r * pt.sin(), major_r * 0.42 * qt.sin())
    };

    let t_segs = tubular_segments.max(24);
    let r_segs = radial_segments.max(8);
    let mut positions = Vec::with_capacity((t_segs + 1) * (r_segs + 1));
    let mut normals = Vec::with_capacity((t_segs + 1) * (r_segs + 1));
    let mut uvs = Vec::with_capacity((t_segs + 1) * (r_segs + 1));
    let mut indices = Vec::with_capacity(t_segs * r_segs * 6);
    let eps = 0.0015_f32;

    for i in 0..=t_segs {
        let u = i as f32 / t_segs as f32;
        let t = u * std::f32::consts::TAU;
        let c = eval_center(t);
        let tangent = (eval_center(t + eps) - eval_center(t - eps)).normalize_or(Vec3::X);
        let up_ref = if tangent.z.abs() < 0.92 {
            Vec3::Z
        } else {
            Vec3::Y
        };
        let side = tangent.cross(up_ref).normalize_or(Vec3::Y);
        let binormal = side.cross(tangent).normalize_or(Vec3::Z);

        for j in 0..=r_segs {
            let v = j as f32 / r_segs as f32;
            let phi = v * std::f32::consts::TAU;
            let (sin_p, cos_p) = phi.sin_cos();
            let n = (side * cos_p + binormal * sin_p).normalize_or(Vec3::Z);
            let pos = c + n * tube_r;
            positions.push(pos.to_array());
            normals.push(n.to_array());
            uvs.push([u * 6.0, v]);
        }
    }

    let stride = (r_segs + 1) as u32;
    for i in 0..t_segs as u32 {
        for j in 0..r_segs as u32 {
            let a = i * stride + j;
            let b = (i + 1) * stride + j;
            let c = b + 1;
            let d = a + 1;
            indices.extend_from_slice(&[a, b, c, a, c, d]);
        }
    }

    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, default());
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_indices(Indices::U32(indices));
    mesh
}

fn build_z_up_uv_sphere_mesh(radius: f32, sectors: usize, stacks: usize) -> Mesh {
    let sec = sectors.max(12);
    let stk = stacks.max(8);
    let mut positions = Vec::with_capacity((stk + 1) * (sec + 1));
    let mut normals = Vec::with_capacity((stk + 1) * (sec + 1));
    let mut uvs = Vec::with_capacity((stk + 1) * (sec + 1));
    let mut indices = Vec::with_capacity(stk * sec * 6);

    for i in 0..=stk {
        let v = i as f32 / stk as f32;
        let phi = v * std::f32::consts::PI;
        let (sin_p, cos_p) = phi.sin_cos();
        for j in 0..=sec {
            let u = j as f32 / sec as f32;
            let theta = u * std::f32::consts::TAU;
            let (sin_t, cos_t) = theta.sin_cos();
            let n = Vec3::new(sin_p * cos_t, sin_p * sin_t, cos_p).normalize_or(Vec3::Z);
            positions.push((n * radius).to_array());
            normals.push(n.to_array());
            uvs.push([u, v]);
        }
    }

    let stride = (sec + 1) as u32;
    for i in 0..stk as u32 {
        for j in 0..sec as u32 {
            let a = i * stride + j;
            let b = a + stride;
            let c = b + 1;
            let d = a + 1;
            if i > 0 {
                indices.extend_from_slice(&[a, b, d]);
            }
            if i + 1 < stk as u32 {
                indices.extend_from_slice(&[d, b, c]);
            }
        }
    }

    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, default());
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_indices(Indices::U32(indices));
    mesh
}

/// CAD scene actions queued from the object directory, right-click menu, toolbar, or keyboard.
#[derive(Clone, Debug)]
pub enum CadObjectAction {
    Frame(Entity),
    Duplicate(Entity),
    SpawnPrimitive(CadPrimitivePreset),
    CreateMirrorSketch {
        source: Option<Entity>,
        plane: crate::cad_sketch::MirrorPlaneSpec,
        dependent: bool,
    },
    CreateLinearArray {
        source: Option<Entity>,
        count: usize,
        step: Vec3,
    },
    CreatePolarArray {
        source: Option<Entity>,
        count: usize,
        total_angle_deg: f32,
        axis: Vec3,
        center: Vec3,
    },
    Delete(Entity),
    DeleteSelected,
    SelectAll,
    CopySelected,
    CutSelected,
    Paste,
    Undo,
    Redo,
    Isolate(Entity),
    ShowAll,
    SelectOnly(Option<Entity>),
    ToggleSelect(Entity),
    ResetOverrides(Entity),
}

#[derive(Resource, Default)]
pub struct CadObjectActionQueue {
    pub pending: Vec<CadObjectAction>,
}

impl CadObjectActionQueue {
    pub fn push(&mut self, action: CadObjectAction) {
        self.pending.push(action);
    }
}

/// Monotonic creation index counter for deterministic ordering of `CadSceneObject` rows.
#[derive(Resource, Default)]
pub struct CadObjectSequence {
    next_id: u64,
}

impl CadObjectSequence {
    pub fn next(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    pub fn ensure_above(&mut self, id: u64) {
        if self.next_id <= id {
            self.next_id = id.saturating_add(1);
        }
    }
}

/// Formats `(HH:MM:SS, DD/MM/YY, D/M/YY)` from calendar parts.
pub fn format_timestamp_24h(
    year: u16,
    month: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
) -> (String, String, String) {
    let time_24h = format!("{hour:02}:{minute:02}:{second:02}");
    let yy = year % 100;
    let date_padded = format!("{day:02}/{month:02}/{yy:02}");
    let date_short = format!("{day}/{month}/{yy:02}");
    (time_24h, date_padded, date_short)
}

#[cfg(target_os = "windows")]
#[repr(C)]
#[derive(Default)]
struct WinSystemTime {
    w_year: u16,
    w_month: u16,
    w_day_of_week: u16,
    w_day: u16,
    w_hour: u16,
    w_minute: u16,
    w_second: u16,
    w_milliseconds: u16,
}

#[cfg(target_os = "windows")]
unsafe extern "system" {
    fn GetLocalTime(lp_system_time: *mut WinSystemTime);
}

/// Captures exact local wall-clock creation time (24h) and date.
pub fn current_local_timestamp_24h() -> (String, String, String) {
    #[cfg(target_arch = "wasm32")]
    {
        format_timestamp_24h(2026, 1, 1, 12, 0, 0)
    }
    #[cfg(all(not(target_arch = "wasm32"), target_os = "windows"))]
    {
        let mut st = WinSystemTime::default();
        // SAFETY: `GetLocalTime` writes a initialized `SYSTEMTIME` struct in kernel32.
        unsafe {
            GetLocalTime(&mut st);
        }
        format_timestamp_24h(
            st.w_year,
            st.w_month,
            st.w_day,
            st.w_hour,
            st.w_minute,
            st.w_second,
        )
    }
    #[cfg(all(not(target_arch = "wasm32"), not(target_os = "windows")))]
    {
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let days = (secs / 86_400) as i64;
        let rem = secs % 86_400;
        let hour = (rem / 3_600) as u16;
        let minute = ((rem % 3_600) / 60) as u16;
        let second = (rem % 60) as u16;
        let (year, month, day) = civil_from_days(days);
        format_timestamp_24h(year as u16, month, day, hour, minute, second)
    }
}

#[cfg(all(not(target_arch = "wasm32"), not(target_os = "windows")))]
fn civil_from_days(z: i64) -> (i64, u16, u16) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u16;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u16;
    let year = y + i64::from(m <= 2);
    (year, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_24_hour_clock_and_dates_accurately() {
        let (t, padded, short) = format_timestamp_24h(2026, 4, 9, 17, 5, 42);
        assert_eq!(t, "17:05:42");
        assert_eq!(padded, "09/04/26");
        assert_eq!(short, "9/4/26");
    }

    #[test]
    fn search_matches_across_name_type_time_date_material_and_flags() {
        let mut obj = CadSceneObject::with_timestamp(
            "Wing Surface A",
            CadObjectKind::Surface,
            0,
            "18:42:07".to_owned(),
            "04/12/26".to_owned(),
            "4/12/26".to_owned(),
        );
        obj.material_override = Some(CadMaterialKind::SculptClay);
        obj.visible = false;
        obj.selectable = false;

        assert!(obj.matches_query("", CadMaterialKind::Default));
        assert!(obj.matches_query("wing", CadMaterialKind::Default));
        assert!(obj.matches_query("surface 18:42", CadMaterialKind::Default));
        assert!(obj.matches_query("4/12/26", CadMaterialKind::Default));
        assert!(obj.matches_query("04/12/26", CadMaterialKind::Default));
        assert!(obj.matches_query("sculpt clay", CadMaterialKind::Default));
        assert!(obj.matches_query("hidden locked custom", CadMaterialKind::Default));
        assert!(!obj.matches_query("zebra", CadMaterialKind::Default));
        assert!(!obj.matches_query("cube", CadMaterialKind::Default));
    }

    #[test]
    fn overrides_and_reset_behave_predictably() {
        let mut obj = CadSceneObject::with_timestamp(
            "Cube",
            CadObjectKind::PackedSolid,
            0,
            "10:27:00".to_owned(),
            "04/12/26".to_owned(),
            "4/12/26".to_owned(),
        );
        assert!(!obj.has_any_override());
        assert_eq!(
            obj.effective_material(CadMaterialKind::BronzeGold),
            CadMaterialKind::BronzeGold
        );
        assert_eq!(obj.effective_edge_width(), DEFAULT_EDGE_WIDTH_PX);
        assert_eq!(obj.effective_vertex_radius(), DEFAULT_VERTEX_RADIUS_PX);

        obj.material_override = Some(CadMaterialKind::ZebraStripes);
        obj.edge_width_override = Some(3.25);
        obj.vertex_radius_override = Some(8.0);
        obj.edge_color_override = Some([255, 80, 0]);
        assert!(obj.has_any_override());
        assert_eq!(
            obj.effective_material(CadMaterialKind::BronzeGold),
            CadMaterialKind::ZebraStripes
        );
        assert_eq!(obj.effective_edge_width(), 3.25);
        assert_eq!(obj.effective_vertex_radius(), 8.0);

        obj.reset_overrides();
        assert!(!obj.has_any_override());
        assert_eq!(obj.effective_edge_width(), DEFAULT_EDGE_WIDTH_PX);
    }

    #[test]
    fn primitive_presets_generate_non_empty_indexed_meshes() {
        for preset in [
            CadPrimitivePreset::Cube,
            CadPrimitivePreset::ChamferedCylinder,
            CadPrimitivePreset::CurvedPatch,
            CadPrimitivePreset::TorusKnot,
            CadPrimitivePreset::StudioSphere,
        ] {
            let mesh = preset.build_mesh();
            assert!(mesh.count_vertices() >= 24, "{preset:?} too few vertices");
            assert!(mesh.indices().is_some(), "{preset:?} missing indices");
        }
    }
}
