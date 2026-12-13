use std::{
    collections::HashMap,
    f32::consts::{FRAC_PI_2, PI},
};

use bevy::{
    camera::{ScalingMode, visibility::NoFrustumCulling},
    input::mouse::{MouseMotion, MouseWheel},
    mesh::{Indices, PrimitiveTopology, VertexAttributeValues},
    pbr::{MaterialPipeline, MaterialPipelineKey},
    prelude::*,
    render::render_resource::{
        AsBindGroup, RenderPipelineDescriptor, ShaderType, SpecializedMeshPipelineError,
    },
    shader::ShaderRef,
    window::RequestRedraw,
};
use bevy_egui::{
    EguiContexts, EguiStartupSet,
    egui::{Color32, Pos2},
};

use crate::{
    hdri::{
        self, GlobalHdriState, HdriBackdropMaterial, HdriBackdropUniform,
    },
    materials::{self, CadMatUniform, CadSurfaceMaterial},
    scene_objects::{
        CadObjectAction, CadObjectActionQueue, CadObjectKind, CadObjectOverlays, CadObjectSequence,
        CadSceneObject, GlobalMaterialState, LocalViewModes,
    },
    ui::{ShredderPalette, ShredderThemeState, lerp_color},
};

const THIN_GRID_WGSL: &str = include_str!("../assets/shaders/thin_grid.wgsl");
const THIN_GRID_SHADER_HANDLE: Handle<Shader> =
    bevy::asset::uuid_handle!("9f2e1d5c-3b4a-4e8f-9a1b-7c8d9e0f1a2b");

pub const MIN_ZOOM_DISTANCE: f32 = 1e-4;
pub const MAX_ZOOM_DISTANCE: f32 = 1e6;

#[derive(Default, Reflect, GizmoConfigGroup)]
pub struct SketchDraftGizmoGroup;

/// Always-on-top gizmo group for Setup Mode 3D Move/Rotate/Scale gizmos and calibration rulers.
#[derive(Default, Reflect, GizmoConfigGroup)]
pub struct SetupGizmoGroup;

pub struct ShredderViewportPlugin;

impl Plugin for ShredderViewportPlugin {
    fn build(&self, app: &mut App) {
        let _ = app.world_mut().resource_mut::<Assets<Shader>>().insert(
            &THIN_GRID_SHADER_HANDLE,
            Shader::from_wgsl(THIN_GRID_WGSL, "shredder/thin_grid.wgsl"),
        );

        materials::register_cad_surface_shader(app);
        hdri::register_hdri_plugin(app);

        app.add_plugins(MaterialPlugin::<ThinGridMaterial>::default())
            .init_gizmo_group::<SketchDraftGizmoGroup>()
            .init_gizmo_group::<SetupGizmoGroup>()
            .init_resource::<ViewportCameraState>()
            .init_resource::<ViewportDisplayState>()
            .init_resource::<GlobalMaterialState>()
            .init_resource::<CadObjectActionQueue>()
            .init_resource::<CadObjectSequence>()
            .init_resource::<ViewportObjectPickState>()
            .init_resource::<ViewportInputGate>()
            .init_resource::<ViewportDragSession>()
            .init_resource::<crate::cad_tools::ActiveToolState>()
            .init_resource::<crate::cad_tools::SceneHistory>()
            .init_resource::<crate::cad_tools::SceneClipboard>()
            .init_resource::<crate::cad_tools::PendingProjectLoad>()
            .init_resource::<crate::cad_tools::SketchEvalCache>()
            .init_resource::<OverlaySyncCacheReset>()
            .add_systems(
                PreStartup,
                setup_viewport_scene
                    .after(hdri::setup_hdri_resources)
                    .before(EguiStartupSet::InitContexts),
            )
            .add_systems(
                Update,
                (
                    (
                        crate::cad_tools::handle_project_load_queue,
                        crate::cad_tools::handle_tool_mode_and_draft_requests,
                        ApplyDeferred,
                        crate::cad_tools::handle_tool_hotkeys_and_clipboard,
                        ApplyDeferred,
                        handle_cad_object_actions,
                        ApplyDeferred,
                    )
                        .chain(),
                    (
                        handle_viewport_navigation,
                        crate::cad_tools::handle_cad_gizmo_box_sketch_plane_interaction,
                        crate::cad_tools::handle_sketch_text_and_wrap_system,
                        crate::cad_tools::sync_dependent_sketches_to_planes,
                        handle_cad_viewport_picking,
                        animate_viewport_camera,
                        sync_infinite_grid_and_theme,
                        draw_axis_gizmos,
                        crate::cad_tools::sync_draft_gizmo_config,
                        crate::cad_tools::draw_active_tool_overlays_and_gizmos,
                        sync_cad_objects_and_overlays,
                        crate::cad_tools::sync_datum_plane_fill_visuals,
                    )
                        .chain(),
                )
                    .chain(),
            );
    }
}

#[derive(Clone, Copy, Debug, ShaderType)]
pub struct GridUniform {
    /// `(focus_u, focus_v, fade_radius, view_scale)`
    pub grid_params: Vec4,
    /// `(light_mode, minor_alpha, major_alpha, axis_alpha)`
    pub color_params: Vec4,
    /// `(r, g, b, 1.0)` grid line tint in sRGB.
    pub grid_rgb: Vec4,
    /// `(plane_mode, 0, 0, 0)` where `0 = XY`, `1 = XZ`, `2 = YZ`.
    pub plane_params: Vec4,
}

impl Default for GridUniform {
    fn default() -> Self {
        Self {
            grid_params: Vec4::new(0.0, 0.0, 33.6, 5.8),
            color_params: Vec4::new(0.0, 0.048, 0.11, 0.65),
            grid_rgb: Vec4::new(0.36, 0.36, 0.38, 1.0),
            plane_params: Vec4::ZERO,
        }
    }
}

pub fn color32_to_srgba(c: bevy_egui::egui::Color32, alpha: f32) -> Color {
    Color::srgba(
        c.r() as f32 / 255.0,
        c.g() as f32 / 255.0,
        c.b() as f32 / 255.0,
        alpha,
    )
}

#[derive(Asset, TypePath, AsBindGroup, Debug, Clone, Default)]
pub struct ThinGridMaterial {
    #[uniform(0)]
    pub uniform: GridUniform,
}

#[derive(Component)]
struct InfiniteGridPlane;

impl Material for ThinGridMaterial {
    fn fragment_shader() -> ShaderRef {
        ShaderRef::Handle(THIN_GRID_SHADER_HANDLE)
    }

    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Blend
    }

    fn specialize(
        _pipeline: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &bevy::mesh::MeshVertexBufferLayoutRef,
        _key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        descriptor.primitive.cull_mode = None;
        Ok(())
    }
}

/// Canonical CAD views in Blender Z-up convention (`+X` right, `+Y` depth, `+Z` up).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewPreset {
    Front,
    Back,
    Right,
    Left,
    Top,
    Bottom,
}

impl ViewPreset {
    pub fn orientation(self) -> Quat {
        let front = Quat::from_rotation_x(FRAC_PI_2);
        match self {
            Self::Front => front,
            Self::Back => (Quat::from_rotation_z(PI) * front).normalize(),
            Self::Right => (Quat::from_rotation_z(FRAC_PI_2) * front).normalize(),
            Self::Left => (Quat::from_rotation_z(-FRAC_PI_2) * front).normalize(),
            Self::Top => Quat::IDENTITY,
            Self::Bottom => Quat::from_rotation_x(PI),
        }
    }

    pub fn opposite(self) -> Self {
        match self {
            Self::Front => Self::Back,
            Self::Back => Self::Front,
            Self::Right => Self::Left,
            Self::Left => Self::Right,
            Self::Top => Self::Bottom,
            Self::Bottom => Self::Top,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Front => "FRONT",
            Self::Back => "BACK",
            Self::Right => "RIGHT",
            Self::Left => "LEFT",
            Self::Top => "TOP",
            Self::Bottom => "BOTTOM",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Front => "FRONT",
            Self::Back => "BACK",
            Self::Right => "RIGHT",
            Self::Left => "LEFT",
            Self::Top => "TOP",
            Self::Bottom => "BOT",
        }
    }
}

/// Tracks whether the pointer is over an opaque/frosted UI bar or toolbar control so navigation
/// never fights UI interactions.
#[derive(Resource, Default)]
pub struct ViewportInputGate {
    pub pointer_over_ui: bool,
    pub is_dragging_view_cube: bool,
    pub context_menu_open: bool,
    /// Suppresses whole-object picking while Surface Mode edge/rail/point or Freedom CV picking is active.
    pub suppress_object_picking: bool,
    /// Suppresses the whole-object 3D transform gizmo while Freedom NURBS CV edit mode is active.
    pub suppress_object_gizmo: bool,
}

/// Viewport object picking state produced in 3D picking and consumed by UI Chrome.
#[derive(Resource, Default)]
pub struct ViewportObjectPickState {
    pub right_clicked_entity: Option<(Entity, Pos2)>,
}

/// CAD viewport visibility toggles for surfaces, wireframe triangulation, boundary/seam edges,
/// and geometric vertices.
#[derive(Resource, Clone, Copy, Debug, PartialEq, Eq)]
pub struct ViewportDisplayState {
    pub show_surfaces: bool,
    pub show_wireframe_edges: bool,
    pub show_boundary_edges: bool,
    pub show_vertices: bool,
}

impl Default for ViewportDisplayState {
    fn default() -> Self {
        Self {
            show_surfaces: true,
            show_wireframe_edges: false,
            show_boundary_edges: true,
            show_vertices: false,
        }
    }
}

/// Resolves an object's effective display modes from global viewport toggles and its local override.
pub fn effective_view_modes(
    obj: &CadSceneObject,
    display: &ViewportDisplayState,
) -> LocalViewModes {
    obj.view_mode_override.unwrap_or(LocalViewModes {
        show_surfaces: display.show_surfaces,
        show_wireframe_edges: display.show_wireframe_edges,
        show_boundary_edges: display.show_boundary_edges,
        // Never flood surfaces with tessellated mesh vertices when global show_vertices is
        // toggled on (e.g. entering Sketch Mode); users can still override per-object.
        show_vertices: display.show_vertices && obj.kind != CadObjectKind::Surface,
    })
}

/// Marker component for renderable CAD surface entities controlled by [`ViewportDisplayState`].
#[derive(Component)]
pub struct CadGeometry;

/// Shared reusable primitive geometry handles for CAD overlays (3D vertex spheres).
#[derive(Resource, Clone)]
pub struct CadSharedPrimitives {
    pub unit_sphere_mesh: Handle<Mesh>,
}

/// Cached geometric topology (unique spatial vertices, triangle wireframe edges, naked/crease
/// boundary edges, triangles, bounding sphere, and discrete curvature attributes).
#[derive(Component, Clone, Debug)]
pub struct CadTopology {
    /// `(local_position, averaged_outward_normal)` for each unique geometric vertex.
    pub vertices: Vec<(Vec3, Vec3)>,
    /// `(p0, p1, averaged_outward_normal)` for every unique undirected triangle edge.
    pub wireframe_edges: Vec<(Vec3, Vec3, Vec3)>,
    /// `(p0, p1, averaged_outward_normal)` for open boundaries or sharp surface-patch seams.
    pub boundary_edges: Vec<(Vec3, Vec3, Vec3)>,
    /// Indexed triangle list in local space for ray picking.
    pub triangles: Vec<[Vec3; 3]>,
    pub bounds_center: Vec3,
    pub bounds_radius: f32,
    /// Per-unique-vertex normalized `[gaussian_k, mean_h]` in `[-1.0, 1.0]`.
    pub vert_curvature: Vec<[f32; 2]>,
    /// Cached mesh handle-free source copy used when duplicating an object.
    pub source_mesh: Option<Mesh>,
}

fn spatial_vertex_key(p: Vec3) -> IVec3 {
    IVec3::new(
        (p.x * 10_000.0).round() as i32,
        (p.y * 10_000.0).round() as i32,
        (p.z * 10_000.0).round() as i32,
    )
}

impl CadTopology {
    pub fn from_mesh(mesh: &Mesh) -> Self {
        let empty = Self {
            vertices: Vec::new(),
            wireframe_edges: Vec::new(),
            boundary_edges: Vec::new(),
            triangles: Vec::new(),
            bounds_center: Vec3::ZERO,
            bounds_radius: 1.0,
            vert_curvature: Vec::new(),
            source_mesh: None,
        };
        if mesh.primitive_topology() != PrimitiveTopology::TriangleList {
            return empty;
        }
        let Some(VertexAttributeValues::Float32x3(raw_pos)) =
            mesh.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            return empty;
        };

        let indices: Vec<usize> = match mesh.indices() {
            Some(Indices::U16(v)) => v.iter().map(|&i| i as usize).collect(),
            Some(Indices::U32(v)) => v.iter().map(|&i| i as usize).collect(),
            None => (0..raw_pos.len()).collect(),
        };

        let mut vert_map: HashMap<IVec3, usize> = HashMap::new();
        let mut unique_pos: Vec<Vec3> = Vec::new();
        let mut vert_normal_accum: Vec<Vec3> = Vec::new();
        let mut raw_to_unique: Vec<usize> = Vec::with_capacity(raw_pos.len());

        let mut min_b = Vec3::splat(f32::INFINITY);
        let mut max_b = Vec3::splat(f32::NEG_INFINITY);

        for p_arr in raw_pos {
            let p = Vec3::from_array(*p_arr);
            min_b = min_b.min(p);
            max_b = max_b.max(p);
            let key = spatial_vertex_key(p);
            let uid = *vert_map.entry(key).or_insert_with(|| {
                let id = unique_pos.len();
                unique_pos.push(p);
                vert_normal_accum.push(Vec3::ZERO);
                id
            });
            raw_to_unique.push(uid);
        }

        let (bounds_center, bounds_radius) = if unique_pos.is_empty() {
            (Vec3::ZERO, 1.0)
        } else {
            let center = (min_b + max_b) * 0.5;
            let rad = unique_pos
                .iter()
                .map(|&p| (p - center).length())
                .fold(0.0_f32, f32::max)
                .max(0.05);
            (center, rad)
        };

        let mut angle_sum = vec![0.0_f32; unique_pos.len()];
        let mut first_face_n = vec![None::<Vec3>; unique_pos.len()];
        let mut is_non_planar = vec![false; unique_pos.len()];
        let mut edge_normals: HashMap<(usize, usize), Vec<Vec3>> = HashMap::new();
        let mut edge_order: Vec<(usize, usize)> = Vec::new();
        let mut triangles = Vec::with_capacity(indices.len() / 3);

        for tri in indices.chunks_exact(3) {
            let Some(&ua) = raw_to_unique.get(tri[0]) else {
                continue;
            };
            let Some(&ub) = raw_to_unique.get(tri[1]) else {
                continue;
            };
            let Some(&uc) = raw_to_unique.get(tri[2]) else {
                continue;
            };
            if ua == ub || ub == uc || uc == ua {
                continue;
            }
            let pa = unique_pos[ua];
            let pb = unique_pos[ub];
            let pc = unique_pos[uc];
            triangles.push([pa, pb, pc]);

            let face_n = (pb - pa).cross(pc - pa).normalize_or_zero();
            for u in [ua, ub, uc] {
                match first_face_n[u] {
                    None => first_face_n[u] = Some(face_n),
                    Some(n0) if n0.dot(face_n) < 0.9999 => is_non_planar[u] = true,
                    Some(_) => {}
                }
            }
            vert_normal_accum[ua] += face_n;
            vert_normal_accum[ub] += face_n;
            vert_normal_accum[uc] += face_n;

            let ab = (pb - pa).normalize_or_zero();
            let ac = (pc - pa).normalize_or_zero();
            let ba = -ab;
            let bc = (pc - pb).normalize_or_zero();
            let ca = -ac;
            let cb = -bc;
            angle_sum[ua] += ab.dot(ac).clamp(-1.0, 1.0).acos();
            angle_sum[ub] += ba.dot(bc).clamp(-1.0, 1.0).acos();
            angle_sum[uc] += ca.dot(cb).clamp(-1.0, 1.0).acos();

            for (e0, e1) in [(ua, ub), (ub, uc), (uc, ua)] {
                let key = (e0.min(e1), e0.max(e1));
                edge_normals
                    .entry(key)
                    .or_insert_with(|| {
                        edge_order.push(key);
                        Vec::new()
                    })
                    .push(face_n);
            }
        }

        let unit_normals: Vec<Vec3> = vert_normal_accum
            .iter()
            .map(|n| n.normalize_or_zero())
            .collect();

        let vertices: Vec<(Vec3, Vec3)> = unique_pos
            .iter()
            .zip(unit_normals.iter())
            .map(|(&p, &n)| (p, n))
            .collect();

        let mut is_open_vert = vec![false; unique_pos.len()];
        let mut mean_accum = vec![0.0_f32; unique_pos.len()];
        let mut mean_count = vec![0u32; unique_pos.len()];

        let mut wireframe_edges = Vec::with_capacity(edge_order.len());
        let mut boundary_edges = Vec::new();
        for key in edge_order {
            let normals = &edge_normals[&key];
            let avg_n = normals.iter().copied().sum::<Vec3>().normalize_or_zero();
            let p0 = unique_pos[key.0];
            let p1 = unique_pos[key.1];
            let entry = (p0, p1, avg_n);
            wireframe_edges.push(entry);

            let is_open = normals.len() == 1;
            if is_open {
                is_open_vert[key.0] = true;
                is_open_vert[key.1] = true;
            }

            // Weingarten normal curvature projection along each incident edge:
            // (p1 - p0) . (n1 - n0) / |p1 - p0|^2
            let dp = p1 - p0;
            let len2 = dp.length_squared();
            if len2 > 1e-8 {
                let dn = unit_normals[key.1] - unit_normals[key.0];
                let kappa = dp.dot(dn) / len2;
                mean_accum[key.0] += kappa;
                mean_accum[key.1] += kappa;
                mean_count[key.0] += 1;
                mean_count[key.1] += 1;
            }

            let is_crease = normals.iter().any(|&n0| normals.iter().any(|&n1| n0.dot(n1) < 0.85));
            if is_open || is_crease {
                boundary_edges.push(entry);
            }
        }

        let mut k_raw = vec![0.0_f32; unique_pos.len()];
        let mut h_raw = vec![0.0_f32; unique_pos.len()];
        let mut k_max = 0.2_f32;
        let mut h_max = 0.2_f32;

        for u in 0..unique_pos.len() {
            let k = if !is_non_planar[u] {
                0.0
            } else if is_open_vert[u] {
                PI - angle_sum[u]
            } else {
                std::f32::consts::TAU - angle_sum[u]
            };
            k_raw[u] = k;
            k_max = k_max.max(k.abs());

            let h = if mean_count[u] > 0 {
                mean_accum[u] / mean_count[u] as f32
            } else {
                0.0
            };
            h_raw[u] = h;
            h_max = h_max.max(h.abs());
        }

        let vert_curvature = (0..unique_pos.len())
            .map(|u| {
                [
                    (k_raw[u] / k_max).clamp(-1.0, 1.0),
                    (h_raw[u] / h_max).clamp(-1.0, 1.0),
                ]
            })
            .collect();

        Self {
            vertices,
            wireframe_edges,
            boundary_edges,
            triangles,
            bounds_center,
            bounds_radius,
            vert_curvature,
            source_mesh: None,
        }
    }

    /// Writes normalized `(gaussian_k, mean_h)` curvature values into `Mesh::ATTRIBUTE_UV_0`.
    pub fn apply_curvature_uvs(&self, mesh: &mut Mesh) {
        let Some(VertexAttributeValues::Float32x3(raw_pos)) =
            mesh.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            return;
        };
        let mut lookup: HashMap<IVec3, [f32; 2]> = HashMap::with_capacity(self.vertices.len());
        for (&(p, _), &curv) in self.vertices.iter().zip(self.vert_curvature.iter()) {
            lookup.insert(spatial_vertex_key(p), curv);
        }
        let uvs: Vec<[f32; 2]> = raw_pos
            .iter()
            .map(|p| {
                lookup
                    .get(&spatial_vertex_key(Vec3::from_array(*p)))
                    .copied()
                    .unwrap_or([0.0, 0.0])
            })
            .collect();
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewportDragKind {
    Orbit,
    Pan,
    Zoom,
}

#[derive(Resource, Default)]
pub struct ViewportDragSession {
    pub kind: Option<ViewportDragKind>,
    pub via_alt_lmb: bool,
}

/// Z-up Blender-style camera rig driving the 3D viewport camera smoothly.
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub struct ViewportCameraState {
    pub pivot: Vec3,
    pub target_pivot: Vec3,
    pub distance: f32,
    pub target_distance: f32,
    pub orientation: Quat,
    pub target_orientation: Quat,
    pub orthographic: bool,
    pub orbit_yaw_sign: f32,
    pub orbit_use_trackball: bool,
}

impl Default for ViewportCameraState {
    fn default() -> Self {
        let initial = (Quat::from_rotation_z(0.68) * Quat::from_rotation_x(1.06)).normalize();
        Self {
            pivot: Vec3::ZERO,
            target_pivot: Vec3::ZERO,
            distance: 5.8,
            target_distance: 5.8,
            orientation: initial,
            target_orientation: initial,
            orthographic: true,
            orbit_yaw_sign: 1.0,
            orbit_use_trackball: false,
        }
    }
}

impl ViewportCameraState {
    pub fn snap_to(&mut self, preset: ViewPreset) {
        self.target_orientation = preset.orientation();
    }

    /// Snaps the camera to look cleanly from outward direction `dir` (supports 45° edge/corner views).
    pub fn snap_to_dir(&mut self, dir: Vec3) {
        self.target_orientation = orientation_for_view_dir(dir);
    }

    /// Aligns the camera perpendicularly toward a working plane with local `+right` horizontal and `+up` vertical.
    pub fn align_to_plane(&mut self, origin: Vec3, right: Vec3, up: Vec3, normal: Vec3) {
        let n_u = normal.normalize_or_zero();
        if n_u == Vec3::ZERO {
            return;
        }
        let mut r_u = (right - n_u * right.dot(n_u)).normalize_or_zero();
        if r_u.length_squared() < 1e-6 {
            r_u = up.cross(n_u).normalize_or_zero();
        }
        if r_u.length_squared() < 1e-6 {
            self.snap_to_dir(n_u);
            self.target_pivot = origin;
            return;
        }
        let u_v = n_u.cross(r_u).normalize_or_zero();
        self.target_orientation = Quat::from_mat3(&Mat3::from_cols(r_u, u_v, n_u)).normalize();
        self.target_pivot = origin;
    }

    pub fn is_aligned_to_dir(&self, dir: Vec3) -> bool {
        let n = dir.normalize_or_zero();
        if n == Vec3::ZERO {
            return false;
        }
        let view_fwd = self.orientation * Vec3::NEG_Z;
        view_fwd.dot(-n) > 0.992
    }

    /// Rotates the current camera view clockwise or anticlockwise by 90 degrees around the view axis.
    pub fn rotate_roll_90(&mut self, clockwise: bool) {
        let angle = if clockwise { FRAC_PI_2 } else { -FRAC_PI_2 };
        self.target_orientation =
            (self.target_orientation * Quat::from_rotation_z(angle)).normalize();
    }

    /// Flips directly to the opposite side (`Front<->Back`, `Left<->Right`, `Top<->Bottom`).
    pub fn flip_opposite(&mut self) {
        self.target_orientation = (self.target_orientation * Quat::from_rotation_y(PI)).normalize();
    }

    /// Latches turntable/trackball mode and horizontal direction at the start of a drag stroke
    /// so crossing poles never reverses control mid-drag and rolled camera views rotate freely
    /// without Z-axis / local-X gimbal lock.
    pub fn begin_orbit_stroke(&mut self) {
        let q = self.target_orientation;
        let cam_right_z = (q * Vec3::X).z;
        let cam_up_z = (q * Vec3::Y).z;
        self.orbit_use_trackball = cam_right_z.abs() > 0.08;
        self.orbit_yaw_sign = if cam_up_z < -0.05 { -1.0 } else { 1.0 };
    }

    pub fn orbit_delta(&mut self, delta: Vec2) {
        let sens = 0.0075;
        if self.orbit_use_trackball {
            let yaw = Quat::from_axis_angle(Vec3::Y, -delta.x * sens);
            let pitch = Quat::from_axis_angle(Vec3::X, -delta.y * sens);
            self.target_orientation = (self.target_orientation * yaw * pitch).normalize();
        } else {
            let yaw = Quat::from_axis_angle(Vec3::Z, -delta.x * sens * self.orbit_yaw_sign);
            let pitch = Quat::from_axis_angle(Vec3::X, -delta.y * sens);
            self.target_orientation = (yaw * self.target_orientation * pitch).normalize();
        }
        self.orientation = self.target_orientation;
    }

    /// Pans 1:1 in logical screen pixels matched to active Orthographic/Perspective frustum height.
    pub fn pan_delta(&mut self, delta: Vec2, viewport_h_px: f32) {
        let world_view_h = if self.orthographic {
            self.distance * 0.85
        } else {
            self.distance * (2.0 * std::f32::consts::FRAC_PI_8.tan())
        };
        let world_per_px = world_view_h / viewport_h_px.max(120.0);
        let right = self.orientation * Vec3::X;
        let up = self.orientation * Vec3::Y;
        let shift = (-right * delta.x + up * delta.y) * world_per_px;
        self.target_pivot += shift;
        self.pivot = self.target_pivot;
    }

    pub fn zoom_delta(&mut self, lines: f32) {
        let factor = 0.89_f32.powf(lines.clamp(-24.0, 24.0));
        self.target_distance = (self.target_distance * factor).clamp(MIN_ZOOM_DISTANCE, MAX_ZOOM_DISTANCE);
    }

    pub fn frame_cube(&mut self) {
        self.target_pivot = Vec3::ZERO;
        self.target_distance = 5.8;
    }

    pub fn frame_bounds(&mut self, world_center: Vec3, world_radius: f32) {
        self.target_pivot = world_center;
        self.target_distance = (world_radius * 2.9).clamp(1.2, 500.0);
    }

    pub fn nearest_preset(&self) -> Option<ViewPreset> {
        let presets = [
            ViewPreset::Front,
            ViewPreset::Back,
            ViewPreset::Right,
            ViewPreset::Left,
            ViewPreset::Top,
            ViewPreset::Bottom,
        ];
        let view_fwd = self.orientation * Vec3::NEG_Z;
        presets.into_iter().find(|p| {
            let pf = p.orientation() * Vec3::NEG_Z;
            view_fwd.dot(pf) > 0.985
        })
    }

    /// Active orthogonal sketch/constraint workplane:
    /// - `Top / Bottom` (ortho): `WorkplaneKind::XY` (Blue, Normal `Z`)
    /// - `Right / Left` (ortho): `WorkplaneKind::YZ` (Red, Normal `X`)
    /// - `Front / Back` (ortho): `WorkplaneKind::XZ` (Green, Normal `Y`)
    /// - Otherwise: `WorkplaneKind::Free3D`
    pub fn active_workplane(&self) -> crate::cad_sketch::WorkplaneKind {
        use crate::cad_sketch::WorkplaneKind;
        if !self.orthographic {
            return WorkplaneKind::Free3D;
        }
        match self.nearest_preset() {
            Some(ViewPreset::Top | ViewPreset::Bottom) => WorkplaneKind::XY,
            Some(ViewPreset::Right | ViewPreset::Left) => WorkplaneKind::YZ,
            Some(ViewPreset::Front | ViewPreset::Back) => WorkplaneKind::XZ,
            None => WorkplaneKind::Free3D,
        }
    }

    /// Active world grid plane mode (`0 = XY ground`, `1 = XZ Front/Back`, `2 = YZ Right/Left`).
    /// Free 3D view always uses `XY` ground plane; orthographic preset views dynamically align to their active plane.
    pub fn active_grid_plane_mode(&self) -> u8 {
        if !self.orthographic {
            return 0;
        }
        match self.nearest_preset() {
            Some(ViewPreset::Front | ViewPreset::Back) => 1,
            Some(ViewPreset::Right | ViewPreset::Left) => 2,
            _ => 0,
        }
    }

    pub fn active_grid_view_scale(&self) -> f32 {
        let perp_offset = match self.active_grid_plane_mode() {
            1 => self.pivot.y.abs(),
            2 => self.pivot.x.abs(),
            _ => self.pivot.z.abs(),
        };
        (self.distance + perp_offset * 0.25).max(MIN_ZOOM_DISTANCE)
    }
}

/// Returns the finest currently visible grid spacing step matching [`thin_grid.wgsl`] logarithmic LOD.
pub fn visible_grid_step_for_scale(view_scale: f32) -> f32 {
    let log_s = (view_scale.max(1e-5) * 0.18).log10();
    let level = log_s.floor();
    let frac_l = log_s - level;
    let step0 = 10.0_f32.powf(level);
    if frac_l >= 0.72 { step0 * 10.0 } else { step0 }
}

/// Computes a level Z-up camera orientation looking from outward direction `dir` toward origin.
pub fn orientation_for_view_dir(dir: Vec3) -> Quat {
    let cam_z = dir.normalize_or_zero();
    if cam_z == Vec3::ZERO || cam_z.z > 0.999 {
        return ViewPreset::Top.orientation();
    }
    if cam_z.z < -0.999 {
        return ViewPreset::Bottom.orientation();
    }
    let cam_x = Vec3::Z.cross(cam_z).normalize();
    let cam_y = cam_z.cross(cam_x).normalize();
    Quat::from_mat3(&Mat3::from_cols(cam_x, cam_y, cam_z)).normalize()
}

#[derive(Component)]
pub struct MainViewportCamera;

#[derive(Component)]
struct HdriBackdropTag;

#[allow(clippy::too_many_arguments)]
fn setup_viewport_scene(
    mut commands: Commands,
    theme: Option<Res<ShredderThemeState>>,
    hdri: Option<Res<GlobalHdriState>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut std_materials: ResMut<Assets<StandardMaterial>>,
    mut cad_materials: ResMut<Assets<CadSurfaceMaterial>>,
    mut grid_materials: ResMut<Assets<ThinGridMaterial>>,
    mut backdrop_materials: ResMut<Assets<HdriBackdropMaterial>>,
    mut gizmo_store: ResMut<GizmoConfigStore>,
    mut seq: ResMut<CadObjectSequence>,
) {

    // Smooth anti-aliased gizmo lines with rounded joints
    let (config, _) = gizmo_store.config_mut::<DefaultGizmoConfigGroup>();
    config.line.width = 1.6;
    config.line.joints = GizmoLineJoint::Round(6);
    let (draft_cfg, _) = gizmo_store.config_mut::<SketchDraftGizmoGroup>();
    draft_cfg.line.width = 1.6;
    draft_cfg.line.joints = GizmoLineJoint::Round(6);
    let (setup_cfg, _) = gizmo_store.config_mut::<SetupGizmoGroup>();
    setup_cfg.line.width = 2.6;
    setup_cfg.line.joints = GizmoLineJoint::Round(6);
    setup_cfg.depth_bias = -1.0;

    // Soft studio ambient light
    commands.insert_resource(GlobalAmbientLight {
        color: Color::WHITE,
        brightness: 260.0,
        affects_lightmapped_meshes: false,
    });

    // Key light (upper front-right in Z-up)
    commands.spawn((
        DirectionalLight {
            color: Color::srgb(0.98, 0.98, 1.0),
            illuminance: 4200.0,
            shadow_maps_enabled: false,
            ..default()
        },
        Transform::from_xyz(6.0, -5.0, 8.0).looking_at(Vec3::ZERO, Vec3::Z),
    ));

    // Cool fill light (back-left)
    commands.spawn((
        DirectionalLight {
            color: Color::srgb(0.76, 0.84, 0.96),
            illuminance: 1650.0,
            shadow_maps_enabled: false,
            ..default()
        },
        Transform::from_xyz(-7.0, 6.0, 4.0).looking_at(Vec3::ZERO, Vec3::Z),
    ));

    // Gentle bottom bounce light so underside stays readable when flipped
    commands.spawn((
        DirectionalLight {
            color: Color::srgb(0.75, 0.77, 0.82),
            illuminance: 950.0,
            shadow_maps_enabled: false,
            ..default()
        },
        Transform::from_xyz(2.0, 3.0, -7.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));

    let shared = CadSharedPrimitives {
        unit_sphere_mesh: meshes.add(Mesh::from(Sphere::new(1.0))),
    };
    commands.insert_resource(shared.clone());

    let env_tex = hdri
        .as_ref()
        .map(|h| h.env_texture.clone())
        .unwrap_or_default();
    let full_env = hdri.as_ref().is_some_and(|h| h.full_viewport_env);

    // Initial startup object: exact creation timestamp captured at app open
    let cube_mesh = Mesh::from(Cuboid::new(1.8, 1.8, 1.8));
    let cube_obj = CadSceneObject::new("Cube", CadObjectKind::PackedSolid, seq.next());
    spawn_cad_object(
        &mut commands,
        &mut meshes,
        &mut std_materials,
        &mut cad_materials,
        &shared,
        cube_obj,
        cube_mesh,
        Transform::IDENTITY,
        env_tex.clone(),
    );

    // Infinite dynamically-resizing XY ground grid + X/Y axes (Z-up: rotate XZ plane into XY plane)
    commands.spawn((
        InfiniteGridPlane,
        NoFrustumCulling,
        Mesh3d(meshes.add(Plane3d::default().mesh().size(1.0, 1.0))),
        MeshMaterial3d(grid_materials.add(ThinGridMaterial::default())),
        Transform::from_rotation(Quat::from_rotation_x(FRAC_PI_2)).with_scale(Vec3::new(88.0, 1.0, 88.0)),
    ));

    // Full-viewport 360 HDRI sky backdrop quad (active when full_viewport_env is enabled)
    commands.spawn((
        HdriBackdropTag,
        NoFrustumCulling,
        Mesh3d(meshes.add(Mesh::from(Rectangle::new(1.0, 1.0)))),
        MeshMaterial3d(backdrop_materials.add(HdriBackdropMaterial {
            uniform: HdriBackdropUniform::default(),
            env_texture: env_tex,
        })),
        Transform::from_xyz(0.0, 50.0, 0.0),
        if full_env {
            Visibility::Visible
        } else {
            Visibility::Hidden
        },
    ));

    // Main 3D camera (also carries PrimaryEguiContext automatically), defaulting to Orthographic
    let init_pal = theme
        .as_deref()
        .map(ShredderPalette::for_theme_state)
        .unwrap_or_else(ShredderPalette::dark_default);
    let state = ViewportCameraState::default();
    let cam_pos = state.pivot + (state.orientation * Vec3::Z) * state.distance;
    commands.spawn((
        MainViewportCamera,
        Camera3d::default(),
        Msaa::Sample4,
        Projection::Orthographic(ortho_for_distance(state.distance)),
        Camera {
            clear_color: ClearColorConfig::Custom(color32_to_srgba(init_pal.canvas_bg, 1.0)),
            ..default()
        },
        Transform::from_translation(cam_pos).with_rotation(state.orientation),
    ));
}

fn ortho_for_distance(distance: f32) -> OrthographicProjection {
    let span = (distance * 25.0).max(50.0);
    OrthographicProjection {
        scaling_mode: ScalingMode::FixedVertical {
            viewport_height: (distance * 0.85).max(1e-4),
        },
        near: -span,
        far: span,
        ..OrthographicProjection::default_3d()
    }
}

fn perspective_for_distance(distance: f32) -> PerspectiveProjection {
    PerspectiveProjection {
        near: (distance * 0.01).clamp(1e-5, 2.0),
        far: (distance * 150.0).max(200.0),
        ..default()
    }
}

fn handle_viewport_navigation(
    window: Single<&Window>,
    mouse_buttons: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    mut cursor_msgs: MessageReader<CursorMoved>,
    mut motion_msgs: MessageReader<MouseMotion>,
    mut wheel_msgs: MessageReader<MouseWheel>,
    tool: Option<Res<crate::cad_tools::ActiveToolState>>,
    mut cam_state: ResMut<ViewportCameraState>,
    mut drag_session: ResMut<ViewportDragSession>,
    gate: Res<ViewportInputGate>,
    mut contexts: EguiContexts,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    let mut cursor_delta = Vec2::ZERO;
    for msg in cursor_msgs.read() {
        if let Some(d) = msg.delta {
            cursor_delta += d;
        }
    }

    let mut raw_motion = Vec2::ZERO;
    for msg in motion_msgs.read() {
        raw_motion += msg.delta;
    }
    let scale_factor = window.scale_factor().max(1.0);
    let delta = if cursor_delta.length_squared() > 0.0 {
        cursor_delta
    } else {
        raw_motion / scale_factor
    };

    let mut scroll_y = 0.0_f32;
    for msg in wheel_msgs.read() {
        let step = match msg.unit {
            bevy::input::mouse::MouseScrollUnit::Line => msg.y,
            bevy::input::mouse::MouseScrollUnit::Pixel => msg.y / 24.0,
        };
        scroll_y += step;
    }

    let egui_wants_kbd = contexts
        .ctx_mut()
        .map(|ctx| ctx.egui_wants_keyboard_input())
        .unwrap_or(false);

    if !egui_wants_kbd {
        let ctrl = keys.pressed(KeyCode::ControlLeft) || keys.pressed(KeyCode::ControlRight);
        if keys.just_pressed(KeyCode::Numpad1) || keys.just_pressed(KeyCode::Digit1) {
            cam_state.snap_to(if ctrl {
                ViewPreset::Back
            } else {
                ViewPreset::Front
            });
        }
        if keys.just_pressed(KeyCode::Numpad3) || keys.just_pressed(KeyCode::Digit3) {
            cam_state.snap_to(if ctrl {
                ViewPreset::Left
            } else {
                ViewPreset::Right
            });
        }
        if keys.just_pressed(KeyCode::Numpad7) || keys.just_pressed(KeyCode::Digit7) {
            cam_state.snap_to(if ctrl {
                ViewPreset::Bottom
            } else {
                ViewPreset::Top
            });
        }
        if keys.just_pressed(KeyCode::Numpad5) || keys.just_pressed(KeyCode::Digit5) {
            cam_state.orthographic = !cam_state.orthographic;
        }
        if keys.just_pressed(KeyCode::Home) || keys.just_pressed(KeyCode::NumpadDecimal) {
            cam_state.frame_cube();
        }
    }

    let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
    let ctrl = keys.pressed(KeyCode::ControlLeft) || keys.pressed(KeyCode::ControlRight);
    let alt = keys.pressed(KeyCode::AltLeft) || keys.pressed(KeyCode::AltRight);

    let active_held = if drag_session.via_alt_lmb {
        mouse_buttons.pressed(MouseButton::Left)
    } else {
        mouse_buttons.pressed(MouseButton::Middle)
    };
    if !active_held || gate.is_dragging_view_cube {
        drag_session.kind = None;
        drag_session.via_alt_lmb = false;
    }

    if !gate.pointer_over_ui && !gate.is_dragging_view_cube {
        let handle_override = tool
            .as_ref()
            .is_some_and(|t| t.pointer_on_bezier_handle || t.handle_drag.is_some());
        let started_mmb = mouse_buttons.just_pressed(MouseButton::Middle);
        let started_alt_lmb =
            alt && mouse_buttons.just_pressed(MouseButton::Left) && !handle_override;
        if started_mmb || started_alt_lmb {
            drag_session.via_alt_lmb = started_alt_lmb && !started_mmb;
            let kind = if shift {
                ViewportDragKind::Pan
            } else if ctrl {
                ViewportDragKind::Zoom
            } else {
                cam_state.begin_orbit_stroke();
                ViewportDragKind::Orbit
            };
            drag_session.kind = Some(kind);
        }
    }

    if drag_session.kind.is_some() {
        let next_kind = if shift {
            ViewportDragKind::Pan
        } else if ctrl {
            ViewportDragKind::Zoom
        } else {
            if drag_session.kind != Some(ViewportDragKind::Orbit) {
                cam_state.begin_orbit_stroke();
            }
            ViewportDragKind::Orbit
        };
        drag_session.kind = Some(next_kind);

        if delta.length_squared() > 0.0 {
            match next_kind {
                ViewportDragKind::Pan => cam_state.pan_delta(delta, window.height()),
                ViewportDragKind::Zoom => cam_state.zoom_delta(-delta.y * 0.06),
                ViewportDragKind::Orbit => cam_state.orbit_delta(delta),
            }
        }
        // Keep redrawing smoothly every frame throughout an active 3D drag under reactive WinitSettings.
        redraw.write(RequestRedraw);
    }

    if gate.is_dragging_view_cube {
        redraw.write(RequestRedraw);
    }

    if !gate.pointer_over_ui && !gate.is_dragging_view_cube && scroll_y.abs() > 0.001 {
        cam_state.zoom_delta(scroll_y);
        redraw.write(RequestRedraw);
    }
}

fn animate_viewport_camera(
    time: Res<Time>,
    mut startup_frames: Local<u8>,
    mut did_sync_cam: Local<bool>,
    mut cam_state: ResMut<ViewportCameraState>,
    mut tool: Option<ResMut<crate::cad_tools::ActiveToolState>>,
    mut cam_query: Query<(&mut Transform, &mut Projection), With<MainViewportCamera>>,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    if *startup_frames < 12 {
        *startup_frames += 1;
        redraw.write(RequestRedraw);
    }

    if let Some(t) = tool.as_deref_mut() {
        if let Some((o, u, v, n)) = t.pending_align_to_plane.take() {
            if t.saved_3d_camera_pose.is_none() {
                t.saved_3d_camera_pose = Some((
                    cam_state.target_orientation,
                    cam_state.target_pivot,
                    cam_state.target_distance,
                    cam_state.orthographic,
                ));
            }
            cam_state.orthographic = true;
            cam_state.align_to_plane(o, u, v, n);
            redraw.write(RequestRedraw);
        } else if t.pending_restore_3d_camera {
            t.pending_restore_3d_camera = false;
            if let Some((orient, pivot, dist, ortho)) = t.saved_3d_camera_pose.take() {
                cam_state.target_orientation = orient;
                cam_state.target_pivot = pivot;
                cam_state.target_distance = dist;
                cam_state.orthographic = ortho;
                redraw.write(RequestRedraw);
            }
        }
    }

    let dt = time.delta_secs().clamp(1e-4, 0.05);
    let t = 1.0 - (-14.0 * dt).exp();

    let prev_orient = cam_state.orientation;
    let prev_pivot = cam_state.pivot;
    let prev_dist = cam_state.distance;

    cam_state.orientation = cam_state
        .orientation
        .slerp(cam_state.target_orientation, t)
        .normalize();
    cam_state.pivot = cam_state.pivot.lerp(cam_state.target_pivot, t);
    cam_state.distance += (cam_state.target_distance - cam_state.distance) * t;

    let orient_diff = 1.0 - cam_state.orientation.dot(cam_state.target_orientation).abs();
    let pivot_diff = cam_state.pivot.distance_squared(cam_state.target_pivot);
    let dist_diff = (cam_state.distance - cam_state.target_distance).abs()
        / cam_state.distance.max(1e-6);
    let animating = orient_diff > 1e-6
        || pivot_diff > 1e-8 * cam_state.distance.max(1.0)
        || dist_diff > 2e-4;

    if animating {
        redraw.write(RequestRedraw);
    } else if cam_state.orientation != cam_state.target_orientation
        || cam_state.pivot != cam_state.target_pivot
        || cam_state.distance != cam_state.target_distance
    {
        cam_state.orientation = cam_state.target_orientation;
        cam_state.pivot = cam_state.target_pivot;
        cam_state.distance = cam_state.target_distance;
    }

    let cam_moved = !*did_sync_cam
        || animating
        || cam_state.is_changed()
        || prev_orient != cam_state.orientation
        || prev_pivot != cam_state.pivot
        || (prev_dist - cam_state.distance).abs() > 1e-7;
    if !cam_moved {
        return;
    }
    *did_sync_cam = true;

    let Ok((mut transform, mut proj)) = cam_query.single_mut() else {
        return;
    };

    let cam_pos = cam_state.pivot + (cam_state.orientation * Vec3::Z) * cam_state.distance;
    if transform.translation != cam_pos {
        transform.translation = cam_pos;
    }
    if transform.rotation != cam_state.orientation {
        transform.rotation = cam_state.orientation;
    }

    let want_ortho = cam_state.orthographic;
    if want_ortho {
        *proj = Projection::Orthographic(ortho_for_distance(cam_state.distance));
    } else {
        *proj = Projection::Perspective(perspective_for_distance(cam_state.distance));
    }
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn sync_infinite_grid_and_theme(
    mut did_init: Local<bool>,
    cam_state: Res<ViewportCameraState>,
    theme: Res<ShredderThemeState>,
    hdri: Option<Res<GlobalHdriState>>,
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
    mut clear_color: ResMut<ClearColor>,
    mut cameras: Query<
        (&mut Camera, &Transform),
        (
            With<MainViewportCamera>,
            Without<InfiniteGridPlane>,
            Without<HdriBackdropTag>,
        ),
    >,
    mut grid_query: Query<
        (&mut Transform, &MeshMaterial3d<ThinGridMaterial>),
        (With<InfiniteGridPlane>, Without<HdriBackdropTag>),
    >,
    mut backdrop_query: Query<
        (&mut Transform, &MeshMaterial3d<HdriBackdropMaterial>, &mut Visibility),
        (With<HdriBackdropTag>, Without<InfiniteGridPlane>),
    >,
    mut grid_materials: ResMut<Assets<ThinGridMaterial>>,
    mut backdrop_materials: ResMut<Assets<HdriBackdropMaterial>>,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    let pal = ShredderPalette::for_theme_state(&theme);
    let full_env = hdri.as_ref().is_some_and(|h| h.full_viewport_env);
    let hdri_changed = hdri.as_ref().is_some_and(|h| h.is_changed());

    if !*did_init || theme.is_changed() || hdri_changed {
        *did_init = true;
        let bg = color32_to_srgba(pal.canvas_bg, 1.0);
        clear_color.0 = bg;
        if let Ok((mut cam, _)) = cameras.single_mut() {
            cam.clear_color = ClearColorConfig::Custom(bg);
        }
        redraw.write(RequestRedraw);
    }

    let (phys_w, phys_h) = windows
        .single()
        .map(|w| (w.physical_width().max(1) as f32, w.physical_height().max(1) as f32))
        .unwrap_or((1440.0, 900.0));
    let aspect = (phys_w / phys_h).max(0.1);

    let (cam_pos, cam_rot) = cameras
        .single()
        .map(|(_, tf)| (tf.translation, tf.rotation))
        .unwrap_or_else(|_| {
            (
                cam_state.pivot + (cam_state.orientation * Vec3::Z) * cam_state.distance,
                cam_state.orientation,
            )
        });
    let cam_fwd = cam_rot * Vec3::NEG_Z;
    let cam_right = cam_rot * Vec3::X;
    let cam_up = cam_rot * Vec3::Y;

    for (mut bd_tf, bd_mat_h, mut bd_vis) in &mut backdrop_query {
        let target_vis = if full_env {
            Visibility::Visible
        } else {
            Visibility::Hidden
        };
        if *bd_vis != target_vis {
            *bd_vis = target_vis;
        }
        if !full_env {
            continue;
        }

        let (sky_dist, tan_half, half_h) = if cam_state.orthographic {
            let ortho = ortho_for_distance(cam_state.distance);
            let dist = ortho.far * 0.72;
            let hh = (cam_state.distance * 0.85).max(1e-4) * 0.5;
            (dist, 0.43_f32, hh)
        } else {
            let persp = perspective_for_distance(cam_state.distance);
            let dist = persp.far * 0.72;
            let th = (persp.fov * 0.5).tan();
            (dist, th, th * dist)
        };
        let half_w = half_h * aspect;
        let next_bd_trans = cam_pos + cam_fwd * sky_dist;
        let next_bd_scale = Vec3::new(half_w * 2.4, half_h * 2.4, 1.0);
        if bd_tf.translation != next_bd_trans {
            bd_tf.translation = next_bd_trans;
        }
        if bd_tf.rotation != cam_rot {
            bd_tf.rotation = cam_rot;
        }
        if bd_tf.scale != next_bd_scale {
            bd_tf.scale = next_bd_scale;
        }

        if let Some(h) = hdri.as_ref() {
            let next_bd_u = HdriBackdropUniform {
                right_aspect: cam_right.extend(aspect),
                up_tan_fov: cam_up.extend(tan_half),
                fwd_exposure: cam_fwd.extend(h.env_exposure),
                screen_params: Vec4::new(phys_w, phys_h, h.env_rotation_rad, h.max_mip_level),
            };
            let needs_bd_write = backdrop_materials.get(&bd_mat_h.0).is_some_and(|cur| {
                cur.uniform != next_bd_u || cur.env_texture != h.env_texture
            });
            if needs_bd_write && let Some(mut mat) = backdrop_materials.get_mut(&bd_mat_h.0) {
                mat.uniform = next_bd_u;
                if mat.env_texture != h.env_texture {
                    mat.env_texture = h.env_texture.clone();
                }
            }
        }
    }

    let plane_mode = cam_state.active_grid_plane_mode();
    let view_scale = cam_state.active_grid_view_scale();
    let fade_radius = (view_scale * 5.8).max(0.002);
    let plane_size = fade_radius * 2.5;
    let (focus_u, focus_v, next_pos, next_rot) = match plane_mode {
        1 => (
            cam_state.pivot.x,
            cam_state.pivot.z,
            Vec3::new(cam_state.pivot.x, 0.0, cam_state.pivot.z),
            Quat::IDENTITY,
        ),
        2 => (
            cam_state.pivot.y,
            cam_state.pivot.z,
            Vec3::new(0.0, cam_state.pivot.y, cam_state.pivot.z),
            Quat::from_rotation_z(FRAC_PI_2),
        ),
        _ => (
            cam_state.pivot.x,
            cam_state.pivot.y,
            Vec3::new(cam_state.pivot.x, cam_state.pivot.y, 0.0),
            Quat::from_rotation_x(FRAC_PI_2),
        ),
    };
    let next_grid_params = Vec4::new(focus_u, focus_v, fade_radius, view_scale);
    let next_plane_params = Vec4::new(plane_mode as f32, 0.0, 0.0, 0.0);
    let (next_color_params, next_grid_rgb) = if full_env {
        let bright_env = hdri.as_ref().is_some_and(|h| h.active_mean_luma >= 0.36);
        if bright_env {
            (
                Vec4::new(1.0, 0.085, 0.18, 0.72),
                Vec4::new(0.14, 0.16, 0.19, 1.0),
            )
        } else {
            (
                Vec4::new(0.0, 0.070, 0.155, 0.68),
                Vec4::new(0.84, 0.88, 0.94, 1.0),
            )
        }
    } else {
        let cp = if theme.light_mode {
            Vec4::new(1.0, 0.055, 0.118, 0.65)
        } else {
            Vec4::new(0.0, 0.048, 0.11, 0.65)
        };
        let rgb = if theme.accented_mode {
            let g = lerp_color(pal.text_subtle, pal.text_muted, 0.5);
            Vec4::new(
                g.r() as f32 / 255.0,
                g.g() as f32 / 255.0,
                g.b() as f32 / 255.0,
                1.0,
            )
        } else if theme.light_mode {
            Vec4::new(0.32, 0.35, 0.40, 1.0)
        } else {
            Vec4::new(0.36, 0.36, 0.38, 1.0)
        };
        (cp, rgb)
    };

    for (mut tf, mat_handle) in &mut grid_query {
        let next_scale = Vec3::new(plane_size, 1.0, plane_size);
        if tf.translation != next_pos {
            tf.translation = next_pos;
        }
        if tf.rotation != next_rot {
            tf.rotation = next_rot;
        }
        if tf.scale != next_scale {
            tf.scale = next_scale;
        }
        if let Some(cur) = grid_materials.get(&mat_handle.0)
            && cur.uniform.grid_params == next_grid_params
            && cur.uniform.color_params == next_color_params
            && cur.uniform.grid_rgb == next_grid_rgb
            && cur.uniform.plane_params == next_plane_params
        {
            continue;
        }
        if let Some(mut mat) = grid_materials.get_mut(&mat_handle.0) {
            mat.uniform.grid_params = next_grid_params;
            mat.uniform.color_params = next_color_params;
            mat.uniform.grid_rgb = next_grid_rgb;
            mat.uniform.plane_params = next_plane_params;
        }
    }
}

fn draw_axis_gizmos(
    mut gizmos: Gizmos,
    cam_state: Res<ViewportCameraState>,
    theme: Res<ShredderThemeState>,
    hdri: Option<Res<GlobalHdriState>>,
) {
    let plane_mode = cam_state.active_grid_plane_mode();
    let view_scale = cam_state.active_grid_view_scale();
    let half = (view_scale * 4.5).max(0.002);

    let full_env = hdri.as_ref().is_some_and(|h| h.full_viewport_env);
    let bright_bg = if full_env {
        hdri.as_ref().is_some_and(|h| h.active_mean_luma >= 0.36)
    } else {
        theme.light_mode
    };
    let (perp_axis, center_offset, strong_c, fade_c) = match plane_mode {
        1 => {
            let (s, f) = if bright_bg {
                (
                    Color::srgba(0.12, 0.50, 0.27, 0.70),
                    Color::srgba(0.12, 0.50, 0.27, 0.0),
                )
            } else {
                (
                    Color::srgba(0.12, 0.68, 0.34, 0.70),
                    Color::srgba(0.12, 0.68, 0.34, 0.0),
                )
            };
            (Vec3::Y, cam_state.pivot.y, s, f)
        }
        2 => {
            let (s, f) = if bright_bg {
                (
                    Color::srgba(0.76, 0.18, 0.20, 0.72),
                    Color::srgba(0.76, 0.18, 0.20, 0.0),
                )
            } else {
                (
                    Color::srgba(0.84, 0.20, 0.22, 0.72),
                    Color::srgba(0.84, 0.20, 0.22, 0.0),
                )
            };
            (Vec3::X, cam_state.pivot.x, s, f)
        }
        _ => {
            let (s, f) = if bright_bg {
                (
                    Color::srgba(0.14, 0.44, 0.80, 0.65),
                    Color::srgba(0.14, 0.44, 0.80, 0.0),
                )
            } else {
                (
                    Color::srgba(0.14, 0.48, 0.90, 0.65),
                    Color::srgba(0.14, 0.48, 0.90, 0.0),
                )
            };
            (Vec3::Z, cam_state.pivot.z, s, f)
        }
    };

    let c_pt = perp_axis * center_offset;
    gizmos.line_gradient(c_pt, c_pt + perp_axis * half, strong_c, fade_c);
    gizmos.line_gradient(c_pt, c_pt - perp_axis * half, strong_c, fade_c);

    // When viewing straight along the perpendicular axis (e.g. X axis in orthographic YZ view),
    // also draw a small crosshair/ring at the origin so the perpendicular axis never disappears end-on.
    let view_fwd = cam_state.orientation * Vec3::NEG_Z;
    if view_fwd.dot(perp_axis).abs() > 0.94 {
        let u = (cam_state.orientation * Vec3::X).normalize_or_zero();
        let v = (cam_state.orientation * Vec3::Y).normalize_or_zero();
        let r = (view_scale * 0.011).max(0.002);
        gizmos.line(-u * r, u * r, strong_c);
        gizmos.line(-v * r, v * r, strong_c);
    }
}

#[derive(Component)]
struct CadEdgeOverlayTag;

#[derive(Component)]
struct CadVertexBallTag;

#[allow(clippy::too_many_arguments)]
/// Forces [`sync_cad_objects_and_overlays`] to clear its geometry cache on next run.
#[derive(Resource, Default)]
pub struct OverlaySyncCacheReset(pub bool);

#[allow(clippy::too_many_arguments)]
pub fn spawn_cad_overlays(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    std_materials: &mut Assets<StandardMaterial>,
    shared: &CadSharedPrimitives,
    topo: &CadTopology,
    transform: Transform,
) -> CadObjectOverlays {
    let wireframe_mesh_h = meshes.add(build_edge_quad_mesh(topo.wireframe_edges.len()));
    let wireframe_mat_h = std_materials.add(StandardMaterial {
        base_color: Color::WHITE,
        unlit: true,
        cull_mode: None,
        ..default()
    });
    let wireframe_edge_entity = commands
        .spawn((
            CadEdgeOverlayTag,
            Mesh3d(wireframe_mesh_h),
            MeshMaterial3d(wireframe_mat_h),
            Transform::IDENTITY,
            Visibility::Hidden,
            NoFrustumCulling,
        ))
        .id();

    let boundary_mesh_h = meshes.add(build_edge_quad_mesh(topo.boundary_edges.len()));
    let boundary_mat_h = std_materials.add(StandardMaterial {
        base_color: Color::WHITE,
        unlit: true,
        cull_mode: None,
        ..default()
    });
    let boundary_edge_entity = commands
        .spawn((
            CadEdgeOverlayTag,
            Mesh3d(boundary_mesh_h),
            MeshMaterial3d(boundary_mat_h),
            Transform::IDENTITY,
            Visibility::Hidden,
            NoFrustumCulling,
        ))
        .id();

    let vertex_mat_h = std_materials.add(StandardMaterial {
        base_color: Color::WHITE,
        emissive: LinearRgba::BLACK,
        perceptual_roughness: 0.30,
        metallic: 0.06,
        ..default()
    });
    let mut vertex_balls = Vec::with_capacity(topo.vertices.len());
    for &(p, _) in &topo.vertices {
        let ball = commands
            .spawn((
                CadVertexBallTag,
                Mesh3d(shared.unit_sphere_mesh.clone()),
                MeshMaterial3d(vertex_mat_h.clone()),
                Transform::from_translation(transform.transform_point(p))
                    .with_scale(Vec3::splat(0.03)),
                Visibility::Hidden,
                NoFrustumCulling,
            ))
            .id();
        vertex_balls.push(ball);
    }

    CadObjectOverlays {
        wireframe_edge_entity,
        boundary_edge_entity,
        vertex_balls,
    }
}

#[allow(clippy::too_many_arguments)]
pub fn spawn_cad_object(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    std_materials: &mut Assets<StandardMaterial>,
    cad_materials: &mut Assets<CadSurfaceMaterial>,
    shared: &CadSharedPrimitives,
    scene_obj: CadSceneObject,
    mut mesh: Mesh,
    transform: Transform,
    env_texture: Handle<Image>,
) -> Entity {
    let mut topo = CadTopology::from_mesh(&mesh);
    topo.apply_curvature_uvs(&mut mesh);
    topo.source_mesh = Some(mesh.clone());

    let surface_mesh_h = meshes.add(mesh);
    let cad_mat_h = cad_materials.add(CadSurfaceMaterial {
        uniform: CadMatUniform::default(),
        env_texture,
    });
    let overlays = spawn_cad_overlays(commands, meshes, std_materials, shared, &topo, transform);

    commands
        .spawn((
            CadGeometry,
            scene_obj,
            topo,
            overlays,
            Mesh3d(surface_mesh_h),
            MeshMaterial3d(cad_mat_h),
            transform,
            Visibility::Visible,
        ))
        .id()
}

pub fn build_edge_quad_mesh(edge_count: usize) -> Mesh {
    let vert_count = edge_count * 4;
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, default());
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0_f32, 0.0, 0.0]; vert_count]);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0_f32, 0.0, 1.0]; vert_count]);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0_f32, 0.0]; vert_count]);

    let mut indices = Vec::with_capacity(edge_count * 6);
    for i in 0..edge_count {
        let base = (i * 4) as u32;
        indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    mesh.insert_indices(Indices::U32(indices));
    mesh
}

pub fn world_per_pixel_at(
    point: Vec3,
    cam_pos: Vec3,
    cam_fwd: Vec3,
    ortho: bool,
    distance: f32,
    viewport_h_px: f32,
) -> f32 {
    let h = viewport_h_px.max(120.0);
    let view_h = if ortho {
        distance * 0.85
    } else {
        let depth = (point - cam_pos).dot(cam_fwd).abs().max(0.02);
        depth * (2.0 * std::f32::consts::FRAC_PI_8.tan())
    };
    (view_h / h).max(1e-6)
}

#[allow(clippy::too_many_arguments)]
fn update_edge_quad_mesh(
    mesh: &mut Mesh,
    edges: &[(Vec3, Vec3, Vec3)],
    model: Mat4,
    rot: Quat,
    cam_pos: Vec3,
    cam_fwd: Vec3,
    ortho: bool,
    distance: f32,
    viewport_h_px: f32,
    width_px: f32,
    normal_bias_px: f32,
    view_bias_px: f32,
) {
    let realloc_needed = match mesh.attribute(Mesh::ATTRIBUTE_POSITION) {
        Some(VertexAttributeValues::Float32x3(pos)) => pos.len() != edges.len() * 4,
        _ => true,
    };
    if realloc_needed {
        *mesh = build_edge_quad_mesh(edges.len());
    }
    let Some(VertexAttributeValues::Float32x3(positions)) =
        mesh.attribute_mut(Mesh::ATTRIBUTE_POSITION)
    else {
        return;
    };
    if positions.len() != edges.len() * 4 {
        return;
    }

    for (i, &(p0, p1, n_local)) in edges.iter().enumerate() {
        let wa = model.transform_point3(p0);
        let wb = model.transform_point3(p1);
        let mid = (wa + wb) * 0.5;
        let view_dir = if ortho {
            -cam_fwd
        } else {
            (cam_pos - mid).normalize_or_zero()
        };
        let px_world = world_per_pixel_at(mid, cam_pos, cam_fwd, ortho, distance, viewport_h_px);
        let half_w = (width_px * px_world * 0.5).max(1e-5);
        let n_world = (rot * n_local).normalize_or_zero();
        let bias = n_world * (normal_bias_px * px_world) + view_dir * (view_bias_px * px_world);
        let a = wa + bias;
        let b = wb + bias;
        let dir = (b - a).normalize_or_zero();
        let side = dir.cross(view_dir).normalize_or_zero() * half_w;
        let cap = dir * (half_w * 0.65);

        let base = i * 4;
        positions[base] = (a - cap - side).to_array();
        positions[base + 1] = (b + cap - side).to_array();
        positions[base + 2] = (b + cap + side).to_array();
        positions[base + 3] = (a - cap + side).to_array();
    }
}

pub fn make_unique_copy_name(base: &str, existing: &[String]) -> String {
    let trimmed = base.trim();
    let stem = trimmed
        .rsplit_once(" (")
        .and_then(|(prefix, suffix)| {
            suffix
                .strip_suffix(')')
                .filter(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()))
                .map(|_| prefix)
        })
        .unwrap_or(trimmed);

    for n in 2..10_000 {
        let candidate = format!("{stem} ({n})");
        if !existing.iter().any(|e| e == &candidate) {
            return candidate;
        }
    }
    format!("{stem} Copy")
}

#[allow(clippy::too_many_arguments)]
fn handle_cad_object_actions(
    mut queue: ResMut<CadObjectActionQueue>,
    mut cam_state: ResMut<ViewportCameraState>,
    mut obj_query: Query<(
        Entity,
        &mut CadSceneObject,
        Option<&CadTopology>,
        Option<&CadObjectOverlays>,
        &Transform,
        &GlobalTransform,
    )>,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    if queue.pending.is_empty() {
        return;
    }
    let actions = std::mem::take(&mut queue.pending);

    for action in actions {
        match action {
            CadObjectAction::Frame(target) => {
                if let Ok((_, _, topo_opt, _, _, gtf)) = obj_query.get(target) {
                    let (scale, _, _) = gtf.to_scale_rotation_translation();
                    let max_s = scale.x.abs().max(scale.y.abs()).max(scale.z.abs()).max(0.1);
                    if let Some(topo) = topo_opt {
                        let world_center = gtf.to_matrix().transform_point3(topo.bounds_center);
                        cam_state.frame_bounds(world_center, topo.bounds_radius * max_s);
                    } else {
                        cam_state.frame_bounds(gtf.translation(), 2.5 * max_s);
                    }
                    redraw.write(RequestRedraw);
                }
            }
            CadObjectAction::Isolate(target) => {
                for (e, mut o, _, _, _, _) in &mut obj_query {
                    o.visible = e == target;
                }
                redraw.write(RequestRedraw);
            }
            CadObjectAction::ShowAll => {
                for (_, mut o, _, _, _, _) in &mut obj_query {
                    o.visible = true;
                }
                redraw.write(RequestRedraw);
            }
            CadObjectAction::SelectOnly(maybe_target) => {
                for (e, mut o, _, _, _, _) in &mut obj_query {
                    o.selected = Some(e) == maybe_target;
                }
                redraw.write(RequestRedraw);
            }
            CadObjectAction::ToggleSelect(target) => {
                if let Ok((_, mut o, _, _, _, _)) = obj_query.get_mut(target) {
                    o.selected = !o.selected;
                    redraw.write(RequestRedraw);
                }
            }
            CadObjectAction::ResetOverrides(target) => {
                if let Ok((_, mut o, _, _, _, _)) = obj_query.get_mut(target) {
                    o.reset_overrides();
                    redraw.write(RequestRedraw);
                }
            }
            _ => {}
        }
    }
}

pub fn ray_triangle_intersect(origin: Vec3, dir: Vec3, v0: Vec3, v1: Vec3, v2: Vec3) -> Option<f32> {
    let e1 = v1 - v0;
    let e2 = v2 - v0;
    let h = dir.cross(e2);
    let a = e1.dot(h);
    if a.abs() < 1e-6 {
        return None;
    }
    let f = 1.0 / a;
    let s = origin - v0;
    let u = f * s.dot(h);
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = s.cross(e1);
    let v = f * dir.dot(q);
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = f * e2.dot(q);
    if t > 1e-4 { Some(t) } else { None }
}

pub fn ray_segment_closest(origin: Vec3, dir: Vec3, a: Vec3, b: Vec3) -> (f32, f32) {
    let u = dir;
    let v = b - a;
    let w = origin - a;
    let a_len = u.dot(u);
    let b_dot = u.dot(v);
    let c_len = v.dot(v);
    let d_dot = u.dot(w);
    let e_dot = v.dot(w);
    let denom = a_len * c_len - b_dot * b_dot;

    let (sc, tc) = if denom < 1e-8 {
        (0.0, if c_len > 1e-8 { (e_dot / c_len).clamp(0.0, 1.0) } else { 0.0 })
    } else {
        let s = ((b_dot * e_dot - c_len * d_dot) / denom).max(0.0);
        let t = ((b_dot * s + e_dot) / c_len).clamp(0.0, 1.0);
        (s, t)
    };

    let p_ray = origin + u * sc;
    let p_seg = a + v * tc;
    (sc, (p_ray - p_seg).length())
}

pub fn ray_point_distance(origin: Vec3, dir: Vec3, pt: Vec3) -> (f32, f32) {
    let t = (pt - origin).dot(dir).max(0.0);
    let closest = origin + dir * t;
    (t, (pt - closest).length())
}

pub fn pick_cad_object(
    ray: Ray3d,
    window_h: f32,
    cam_state: &ViewportCameraState,
    display: &ViewportDisplayState,
    candidates: &[(Entity, &CadSceneObject, &GlobalTransform, &CadTopology)],
) -> Option<Entity> {
    let cam_pos = ray.origin;
    let ray_dir = *ray.direction;
    let cam_fwd = cam_state.orientation * Vec3::NEG_Z;

    let mut best: Option<(f32, Entity)> = None;

    for &(entity, obj, gtf, topo) in candidates {
        if !obj.visible || !obj.selectable {
            continue;
        }
        let modes = effective_view_modes(obj, display);
        let model = gtf.to_matrix();
        let inv = model.inverse();
        let local_origin = inv.transform_point3(cam_pos);
        let local_dir_raw = inv.transform_vector3(ray_dir);
        let local_dir_len = local_dir_raw.length();
        if local_dir_len < 1e-8 {
            continue;
        }
        let local_dir = local_dir_raw / local_dir_len;

        let mut hit_t: Option<f32> = None;

        if modes.show_surfaces {
            for tri in &topo.triangles {
                if let Some(t_local) =
                    ray_triangle_intersect(local_origin, local_dir, tri[0], tri[1], tri[2])
                {
                    let world_pt = model.transform_point3(local_origin + local_dir * t_local);
                    let world_t = (world_pt - cam_pos).dot(ray_dir);
                    if world_t > 1e-4 {
                        hit_t = Some(hit_t.map_or(world_t, |prev| prev.min(world_t)));
                    }
                }
            }
        }

        if hit_t.is_none() && (modes.show_boundary_edges || modes.show_wireframe_edges) {
            let edges = if modes.show_wireframe_edges {
                &topo.wireframe_edges
            } else {
                &topo.boundary_edges
            };
            for &(p0, p1, _) in edges {
                let wa = model.transform_point3(p0);
                let wb = model.transform_point3(p1);
                let mid = (wa + wb) * 0.5;
                let px_w = world_per_pixel_at(
                    mid,
                    cam_pos,
                    cam_fwd,
                    cam_state.orthographic,
                    cam_state.distance,
                    window_h,
                );
                let tol = (obj.effective_edge_width() * 0.5 + 8.0) * px_w;
                let (t_ray, dist) = ray_segment_closest(cam_pos, ray_dir, wa, wb);
                if dist <= tol && t_ray > 1e-4 {
                    hit_t = Some(hit_t.map_or(t_ray, |prev| prev.min(t_ray)));
                }
            }
        }

        if hit_t.is_none() && modes.show_vertices {
            for &(p, _) in &topo.vertices {
                let wp = model.transform_point3(p);
                let px_w = world_per_pixel_at(
                    wp,
                    cam_pos,
                    cam_fwd,
                    cam_state.orthographic,
                    cam_state.distance,
                    window_h,
                );
                let tol = (obj.effective_vertex_radius() + 5.0) * px_w;
                let (t_ray, dist) = ray_point_distance(cam_pos, ray_dir, wp);
                if dist <= tol && t_ray > 1e-4 {
                    hit_t = Some(hit_t.map_or(t_ray, |prev| prev.min(t_ray)));
                }
            }
        }

        if let Some(t) = hit_t
            && best.is_none_or(|(best_t, _)| t < best_t)
        {
            best = Some((t, entity));
        }
    }

    best.map(|(_, e)| e)
}

#[allow(clippy::too_many_arguments)]
fn handle_cad_viewport_picking(
    mouse_buttons: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
    cam_query: Query<(&Camera, &GlobalTransform), With<MainViewportCamera>>,
    cam_state: Res<ViewportCameraState>,
    display: Res<ViewportDisplayState>,
    gate: Res<ViewportInputGate>,
    drag_session: Res<ViewportDragSession>,
    tool: Option<Res<crate::cad_tools::ActiveToolState>>,
    mut pick_state: ResMut<ViewportObjectPickState>,
    mut obj_query: Query<(Entity, &mut CadSceneObject, &GlobalTransform, &CadTopology)>,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    if gate.pointer_over_ui
        || gate.is_dragging_view_cube
        || gate.suppress_object_picking
        || drag_session.kind.is_some()
    {
        return;
    }

    let alt = keys.pressed(KeyCode::AltLeft) || keys.pressed(KeyCode::AltRight);
    let left_click = !alt && mouse_buttons.just_pressed(MouseButton::Left);
    let right_click = mouse_buttons.just_pressed(MouseButton::Right);
    if !left_click && !right_click {
        return;
    }

    if tool.as_ref().is_some_and(|t| {
        t.mode != crate::cad_tools::BottomToolMode::Select
            || t.modal.is_some()
            || t.gizmo_drag.is_some()
            || (left_click && (t.gizmo_hover.is_some() || t.box_select.is_some()))
    }) {
        return;
    }

    // If a context menu is already open, let an outside left-click dismiss it first without
    // unexpectedly altering selection.
    if left_click && gate.context_menu_open {
        return;
    }

    let Ok(window) = windows.single() else {
        return;
    };
    let Some(cursor) = window.cursor_position() else {
        return;
    };
    let Ok((camera, cam_gtf)) = cam_query.single() else {
        return;
    };
    let Ok(ray) = camera.viewport_to_world(cam_gtf, cursor) else {
        return;
    };

    if tool
        .as_ref()
        .is_some_and(|t| t.wrap_session.active || t.workspace_mode == crate::view_cube::WORKSPACE_MODE_SETUP)
    {
        return;
    }

    let in_edit = tool.as_ref().is_some_and(|t| t.in_edit_workspace());
    let candidates: Vec<(Entity, &CadSceneObject, &GlobalTransform, &CadTopology)> = obj_query
        .iter()
        .filter(|(_, o, _, _)| (o.kind != CadObjectKind::Plane || in_edit) && !o.kind.is_setup_only())
        .map(|(e, o, g, t)| (e, o, g, t))
        .collect();
    let hit = pick_cad_object(ray, window.height(), &cam_state, &display, &candidates);

    if right_click {
        if let Some(hit_entity) = hit {
            for (e, mut o, _, _) in &mut obj_query {
                o.selected = e == hit_entity;
            }
            pick_state.right_clicked_entity = Some((hit_entity, Pos2::new(cursor.x, cursor.y)));
            redraw.write(RequestRedraw);
        }
        return;
    }

    if left_click {
        let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
        match hit {
            Some(hit_entity) => {
                if shift {
                    if let Ok((_, mut o, _, _)) = obj_query.get_mut(hit_entity) {
                        o.selected = !o.selected;
                    }
                } else {
                    for (e, mut o, _, _) in &mut obj_query {
                        o.selected = e == hit_entity;
                    }
                }
                redraw.write(RequestRedraw);
            }
            None if !shift => {
                for (_, mut o, _, _) in &mut obj_query {
                    o.selected = false;
                }
                redraw.write(RequestRedraw);
            }
            None => {}
        }
    }
}

#[derive(Clone, PartialEq)]
struct OverlaySyncKey {
    model: Mat4,
    cam_pos: Vec3,
    cam_fwd: Vec3,
    ortho: bool,
    distance: f32,
    win_h: f32,
    edge_width_px: f32,
    vert_radius_px: f32,
    selected: bool,
    show_wire: bool,
    show_bound: bool,
    show_verts: bool,
    sketch_px_bucket: i32,
    in_edit: bool,
}

#[derive(bevy::ecs::system::SystemParam)]
struct OverlaySyncAssets<'w> {
    time: Res<'w, Time>,
    meshes: ResMut<'w, Assets<Mesh>>,
    std_materials: ResMut<'w, Assets<StandardMaterial>>,
    cad_materials: ResMut<'w, Assets<CadSurfaceMaterial>>,
    redraw: MessageWriter<'w, RequestRedraw>,
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn sync_cad_objects_and_overlays(
    mut sync_cache: Local<HashMap<Entity, OverlaySyncKey>>,
    mut cache_reset: Option<ResMut<OverlaySyncCacheReset>>,
    tool: Option<Res<crate::cad_tools::ActiveToolState>>,
    display: Res<ViewportDisplayState>,
    global_mat: Res<GlobalMaterialState>,
    cam_state: Res<ViewportCameraState>,
    theme: Res<ShredderThemeState>,
    hdri: Option<Res<GlobalHdriState>>,
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
    cam_query: Query<&Transform, (With<MainViewportCamera>, Without<CadVertexBallTag>)>,
    mut obj_query: Query<(
        Entity,
        &CadSceneObject,
        &mut CadTopology,
        Option<&crate::cad_sketch::SketchData>,
        &CadObjectOverlays,
        &GlobalTransform,
        &MeshMaterial3d<CadSurfaceMaterial>,
        &mut Visibility,
    )>,
    mut edge_query: Query<
        (&Mesh3d, &MeshMaterial3d<StandardMaterial>, &mut Visibility),
        (
            With<CadEdgeOverlayTag>,
            Without<CadSceneObject>,
            Without<CadVertexBallTag>,
        ),
    >,
    mut ball_query: Query<
        (&MeshMaterial3d<StandardMaterial>, &mut Transform, &mut Visibility),
        (
            With<CadVertexBallTag>,
            Without<CadSceneObject>,
            Without<CadEdgeOverlayTag>,
        ),
    >,
    mut assets: OverlaySyncAssets<'_>,
) {
    if let Some(ref mut reset) = cache_reset
        && reset.0
    {
        sync_cache.clear();
        reset.0 = false;
    }
    let (win_h, win_focused) = windows
        .single()
        .map(|w| (w.height(), w.focused))
        .unwrap_or((800.0, false));
    let elapsed_secs = assets.time.elapsed_secs();
    let mut any_hologram_anim = false;
    let (cam_pos, cam_fwd, cam_right, cam_up) = if let Ok(cam_tf) = cam_query.single() {
        (
            cam_tf.translation,
            cam_tf.rotation * Vec3::NEG_Z,
            cam_tf.rotation * Vec3::X,
            cam_tf.rotation * Vec3::Y,
        )
    } else {
        (
            cam_state.pivot + (cam_state.orientation * Vec3::Z) * cam_state.distance,
            cam_state.orientation * Vec3::NEG_Z,
            cam_state.orientation * Vec3::X,
            cam_state.orientation * Vec3::Y,
        )
    };

    let pal = ShredderPalette::for_theme_state(&theme);
    let default_wire_c = lerp_color(pal.text_muted, pal.text_primary, 0.65);
    let default_bound_c = if theme.light_mode {
        pal.accent_primary
    } else {
        pal.accent_primary_hover
    };
    let default_vert_c = if theme.light_mode {
        pal.accent_secondary
    } else {
        pal.text_primary
    };

    let cam_px_w = world_per_pixel_at(
        cam_state.pivot,
        cam_pos,
        cam_fwd,
        cam_state.orthographic,
        cam_state.distance,
        win_h,
    );
    let sketch_px_bucket = (cam_px_w.max(1e-6).log2() * 6.0).round() as i32;
    let in_edit = tool.as_ref().is_some_and(|t| t.in_edit_workspace());

    for (entity, obj, mut topo, sk_opt, overlays, gtf, cad_mat_h, mut surf_vis) in &mut obj_query {
        let being_edited = tool.as_ref().is_some_and(|t| t.is_editing_entity(entity));
        let hidden_out_of_edit = obj.kind == CadObjectKind::Plane && !in_edit;
        let modes = effective_view_modes(obj, &display);
        let is_non_solid_surface = matches!(obj.kind, CadObjectKind::Plane | CadObjectKind::Sketch);
        let show_surf = !being_edited
            && !hidden_out_of_edit
            && !is_non_solid_surface
            && obj.visible
            && modes.show_surfaces;
        let next_surf_vis = if show_surf {
            Visibility::Visible
        } else {
            Visibility::Hidden
        };
        if *surf_vis != next_surf_vis {
            *surf_vis = next_surf_vis;
        }

        if let Some(sk) = sk_opt
            && !being_edited
            && sync_cache
                .get(&entity)
                .is_none_or(|prev| prev.sketch_px_bucket != sketch_px_bucket)
        {
            *topo = sk.build_topology_with_options(Vec3::Z, cam_px_w, false);
        }

        let mat_kind = obj.effective_material(global_mat.active);
        let (max_mip, env_rot, env_exp, has_env, active_env_tex) = match hdri.as_ref() {
            Some(h) => (
                h.max_mip_level,
                h.env_rotation_rad,
                h.env_exposure,
                1.0_f32,
                Some(h.env_texture.clone()),
            ),
            None => (8.0, 0.0, 1.0, 0.0, None),
        };
        let is_holo = show_surf && mat_kind == crate::materials::CadMaterialKind::Hologram;
        if is_holo {
            any_hologram_anim = true;
        }
        let next_u = CadMatUniform {
            cam_pos_ortho: Vec4::new(
                cam_pos.x,
                cam_pos.y,
                cam_pos.z,
                if cam_state.orthographic { 1.0 } else { 0.0 },
            ),
            cam_fwd_kind: Vec4::new(cam_fwd.x, cam_fwd.y, cam_fwd.z, mat_kind.index() as f32),
            cam_right_sel: Vec4::new(
                cam_right.x,
                cam_right.y,
                cam_right.z,
                if obj.selected { 1.0 } else { 0.0 },
            ),
            cam_up_pad: Vec4::new(cam_up.x, cam_up.y, cam_up.z, max_mip),
            env_params: Vec4::new(1.0, env_rot, env_exp, has_env),
            time_params: Vec4::new(
                if is_holo { elapsed_secs } else { 0.0 },
                1.0,
                0.0,
                if theme.light_mode { 1.0 } else { 0.0 },
            ),
        };
        let needs_mat_write = assets.cad_materials.get(&cad_mat_h.0).is_some_and(|cur| {
            cur.uniform.cam_pos_ortho != next_u.cam_pos_ortho
                || cur.uniform.cam_fwd_kind != next_u.cam_fwd_kind
                || cur.uniform.cam_right_sel != next_u.cam_right_sel
                || cur.uniform.cam_up_pad != next_u.cam_up_pad
                || cur.uniform.env_params != next_u.env_params
                || cur.uniform.time_params != next_u.time_params
                || active_env_tex
                    .as_ref()
                    .is_some_and(|t| cur.env_texture != *t)
        });
        if needs_mat_write && let Some(mut mat) = assets.cad_materials.get_mut(&cad_mat_h.0) {
            mat.uniform = next_u;
            if let Some(t) = active_env_tex {
                mat.env_texture = t;
            }
        }

        let model = gtf.to_matrix();
        let (_, rot, _) = gtf.to_scale_rotation_translation();
        let edge_width_px = obj.effective_edge_width();
        let effective_edge_px = if obj.selected {
            (edge_width_px * 1.65).max(edge_width_px + 1.2)
        } else {
            edge_width_px
        };
        let vert_radius_px = obj.effective_vertex_radius();
        let show_wire = !being_edited
            && !hidden_out_of_edit
            && obj.visible
            && modes.show_wireframe_edges
            && !topo.wireframe_edges.is_empty();
        let show_bound = !being_edited
            && !hidden_out_of_edit
            && obj.visible
            && modes.show_boundary_edges
            && !topo.boundary_edges.is_empty();
        let show_verts = !being_edited
            && !hidden_out_of_edit
            && obj.visible
            && !overlays.vertex_balls.is_empty()
            && (modes.show_vertices
                || (obj.kind == CadObjectKind::Sketch
                    && (obj.selected || topo.boundary_edges.is_empty())));

        let next_key = OverlaySyncKey {
            model,
            cam_pos,
            cam_fwd,
            ortho: cam_state.orthographic,
            distance: cam_state.distance,
            win_h,
            edge_width_px: effective_edge_px,
            vert_radius_px,
            selected: obj.selected,
            show_wire,
            show_bound,
            show_verts,
            sketch_px_bucket,
            in_edit,
        };
        let geom_dirty = sync_cache.get(&entity).is_none_or(|prev| prev != &next_key);
        if geom_dirty {
            sync_cache.insert(entity, next_key);
        }

        let sel_gold = Color32::from_rgb(255, 198, 56);
        let (bound_col, wire_col) = match obj.edge_color_override {
            Some([r, g, b]) => {
                let (br, bg, bb) = if obj.selected {
                    let c = lerp_color(Color32::from_rgb(r, g, b), sel_gold, 0.42);
                    (c.r(), c.g(), c.b())
                } else {
                    (r, g, b)
                };
                let custom = Color::srgb_u8(br, bg, bb);
                let dim = Color::srgb(
                    (br as f32 / 255.0) * 0.72 + 0.14,
                    (bg as f32 / 255.0) * 0.72 + 0.14,
                    (bb as f32 / 255.0) * 0.72 + 0.14,
                );
                (custom, dim)
            }
            None => {
                let b_c = if obj.selected {
                    lerp_color(pal.accent_primary, sel_gold, 0.48)
                } else {
                    default_bound_c
                };
                let w_c = if obj.selected {
                    lerp_color(default_wire_c, b_c, 0.35)
                } else {
                    default_wire_c
                };
                (
                    color32_to_srgba(b_c, 1.0),
                    color32_to_srgba(w_c, 1.0),
                )
            }
        };

        // Wireframe billboard edge overlay
        if let Ok((mesh_h, mat_h, mut vis)) = edge_query.get_mut(overlays.wireframe_edge_entity) {
            let next_vis = if show_wire {
                Visibility::Visible
            } else {
                Visibility::Hidden
            };
            if *vis != next_vis {
                *vis = next_vis;
            }
            if show_wire {
                if let Some(mut m) = assets.std_materials.get_mut(&mat_h.0)
                    && m.base_color != wire_col
                {
                    m.base_color = wire_col;
                }
                if geom_dirty && let Some(mut mesh) = assets.meshes.get_mut(&mesh_h.0) {
                    update_edge_quad_mesh(
                        &mut mesh,
                        &topo.wireframe_edges,
                        model,
                        rot,
                        cam_pos,
                        cam_fwd,
                        cam_state.orthographic,
                        cam_state.distance,
                        win_h,
                        (edge_width_px * 0.72).max(0.75),
                        0.9,
                        1.2,
                    );
                }
            }
        }

        // Boundary / crease billboard edge overlay
        if let Ok((mesh_h, mat_h, mut vis)) = edge_query.get_mut(overlays.boundary_edge_entity) {
            let next_vis = if show_bound {
                Visibility::Visible
            } else {
                Visibility::Hidden
            };
            if *vis != next_vis {
                *vis = next_vis;
            }
            if show_bound {
                if let Some(mut m) = assets.std_materials.get_mut(&mat_h.0)
                    && m.base_color != bound_col
                {
                    m.base_color = bound_col;
                }
                if geom_dirty && let Some(mut mesh) = assets.meshes.get_mut(&mesh_h.0) {
                    update_edge_quad_mesh(
                        &mut mesh,
                        &topo.boundary_edges,
                        model,
                        rot,
                        cam_pos,
                        cam_fwd,
                        cam_state.orthographic,
                        cam_state.distance,
                        win_h,
                        effective_edge_px,
                        1.4,
                        2.1,
                    );
                }
            }
        }

        // 3D Spherical Vertex Balls
        let vert_col = match obj.vertex_color_override {
            Some([r, g, b]) => Color::srgb_u8(r, g, b),
            None => color32_to_srgba(default_vert_c, 1.0),
        };
        let mut updated_mat = false;

        for (idx, &ball_e) in overlays.vertex_balls.iter().enumerate() {
            let Ok((mat_h, mut ball_tf, mut ball_vis)) = ball_query.get_mut(ball_e) else {
                continue;
            };
            let next_vis = if show_verts {
                Visibility::Visible
            } else {
                Visibility::Hidden
            };
            if *ball_vis != next_vis {
                *ball_vis = next_vis;
            }
            if !show_verts {
                continue;
            }
            if !updated_mat {
                updated_mat = true;
                if let Some(mut m) = assets.std_materials.get_mut(&mat_h.0)
                    && m.base_color != vert_col
                {
                    m.base_color = vert_col;
                    m.emissive = LinearRgba::from(vert_col) * 0.22;
                }
            }
            if geom_dirty && let Some(&(p_local, _)) = topo.vertices.get(idx) {
                let wp = model.transform_point3(p_local);
                let px_w = world_per_pixel_at(
                    wp,
                    cam_pos,
                    cam_fwd,
                    cam_state.orthographic,
                    cam_state.distance,
                    win_h,
                );
                let r_world = (vert_radius_px * px_w).max(1e-5);
                let view_dir = if cam_state.orthographic {
                    -cam_fwd
                } else {
                    (cam_pos - wp).normalize_or_zero()
                };
                ball_tf.translation = wp + view_dir * (r_world * 0.22);
                ball_tf.scale = Vec3::splat(r_world);
            }
        }
    }

    if any_hologram_anim && win_focused {
        assets.redraw.write(RequestRedraw);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn view_cube_flip_matches_opposite_presets() {
        for (a, b) in [
            (ViewPreset::Front, ViewPreset::Back),
            (ViewPreset::Right, ViewPreset::Left),
            (ViewPreset::Top, ViewPreset::Bottom),
        ] {
            let mut cam = ViewportCameraState::default();
            cam.snap_to(a);
            cam.flip_opposite();
            let fwd_flipped = cam.target_orientation * Vec3::NEG_Z;
            let fwd_expected = b.orientation() * Vec3::NEG_Z;
            assert!(
                fwd_flipped.dot(fwd_expected) > 0.999,
                "{a:?} flip forward {fwd_flipped:?} != {b:?} forward {fwd_expected:?}"
            );
        }
    }

    #[test]
    fn roll_cw_and_ccw_are_inverses() {
        let mut cam = ViewportCameraState::default();
        let initial = cam.target_orientation;
        cam.rotate_roll_90(true);
        assert!(cam.target_orientation.dot(initial).abs() < 0.95);
        cam.rotate_roll_90(false);
        assert!(cam.target_orientation.dot(initial).abs() > 0.9999);
    }

    #[test]
    fn default_camera_is_orthographic_with_wide_infinite_zoom() {
        let mut cam = ViewportCameraState::default();
        assert!(cam.orthographic);
        for _ in 0..80 {
            cam.zoom_delta(1.5);
        }
        assert!(cam.target_distance < 0.01);
        assert!(cam.target_distance >= MIN_ZOOM_DISTANCE);

        for _ in 0..160 {
            cam.zoom_delta(-1.5);
        }
        assert!(cam.target_distance > 10_000.0);
        assert!(cam.target_distance <= MAX_ZOOM_DISTANCE);
    }

    #[test]
    fn pan_matches_screen_height_and_orbit_latches_yaw_sign() {
        let mut cam = ViewportCameraState::default();
        cam.distance = 10.0;
        let start_pivot = cam.pivot;
        // Moving right by 1 viewport height in ortho (`viewport_height = distance * 0.85`)
        cam.pan_delta(Vec2::new(850.0, 0.0), 850.0);
        let moved = (cam.pivot - start_pivot).length();
        assert!((moved - 8.5).abs() < 1e-4, "expected 8.5m shift, got {moved}");

        // Crossing Top pole within a single drag keeps yaw sign fixed
        cam.snap_to(ViewPreset::Top);
        cam.orientation = cam.target_orientation;
        cam.begin_orbit_stroke();
        let locked_sign = cam.orbit_yaw_sign;
        cam.orbit_delta(Vec2::new(15.0, -40.0));
        cam.orbit_delta(Vec2::new(15.0, 80.0));
        assert!((cam.orbit_yaw_sign - locked_sign).abs() < f32::EPSILON);
    }

    #[test]
    fn roll_then_orbit_moves_freely_without_gimbal_lock() {
        for clockwise in [true, false] {
            for start_front in [false, true] {
                let mut cam = ViewportCameraState::default();
                if start_front {
                    cam.snap_to(ViewPreset::Front);
                    cam.orientation = cam.target_orientation;
                }
                cam.rotate_roll_90(clockwise);
                cam.begin_orbit_stroke();
                assert!(cam.orbit_use_trackball);

                let right_before = cam.target_orientation * Vec3::X;
                let up_before = cam.target_orientation * Vec3::Y;

                // Pure vertical drag should change view forward along screen up (never locked onto world Z)
                let fwd0 = cam.target_orientation * Vec3::NEG_Z;
                cam.orbit_delta(Vec2::new(0.0, 120.0));
                let fwd_vert = cam.target_orientation * Vec3::NEG_Z;
                let vert_change = (fwd_vert - fwd0).dot(up_before).abs();
                assert!(
                    vert_change > 0.5,
                    "vertical orbit locked after roll (cw={clockwise}, front={start_front}): {vert_change}"
                );

                // Reset and verify pure horizontal drag moves cleanly along screen right
                cam.orientation = cam.target_orientation;
                let fwd1 = cam.target_orientation * Vec3::NEG_Z;
                cam.orbit_delta(Vec2::new(120.0, 0.0));
                let fwd_horiz = cam.target_orientation * Vec3::NEG_Z;
                let horiz_change = (fwd_horiz - fwd1).length();
                assert!(
                    horiz_change > 0.5 && right_before.length() > 0.99,
                    "horizontal orbit stalled after roll: {horiz_change}"
                );
            }
        }
    }

    #[test]
    fn cad_topology_extracts_cube_and_open_patch_edges_and_vertices() {
        let cube_topo = CadTopology::from_mesh(&Mesh::from(Cuboid::new(1.8, 1.8, 1.8)));
        assert_eq!(cube_topo.vertices.len(), 8);
        assert_eq!(cube_topo.wireframe_edges.len(), 18);
        assert_eq!(cube_topo.boundary_edges.len(), 12);

        let patch_topo = CadTopology::from_mesh(&Mesh::from(Plane3d::default().mesh().size(1.0, 1.0)));
        assert_eq!(patch_topo.vertices.len(), 4);
        assert_eq!(patch_topo.wireframe_edges.len(), 5);
        assert_eq!(patch_topo.boundary_edges.len(), 4);
        assert!(patch_topo.vert_curvature.iter().all(|c| c[0].abs() < 1e-4 && c[1].abs() < 1e-4));
        assert!(cube_topo.vert_curvature.iter().all(|c| c[0] > 0.5 && c[1] > 0.5));
    }

    #[test]
    fn default_display_shows_boundary_edges_and_ray_picker_respects_flags() {
        let disp = ViewportDisplayState::default();
        assert!(disp.show_surfaces);
        assert!(disp.show_boundary_edges);
        assert!(!disp.show_wireframe_edges);
        assert!(!disp.show_vertices);

        let cube_topo = CadTopology::from_mesh(&Mesh::from(Cuboid::new(1.8, 1.8, 1.8)));
        let cam_state = ViewportCameraState::default();
        let ray = Ray3d::new(Vec3::new(0.0, -5.0, 0.0), Dir3::Y);
        let gtf = GlobalTransform::IDENTITY;

        let e_hit = Entity::from_bits(10);
        let e_locked = Entity::from_bits(11);
        let mut obj_ok = CadSceneObject::with_timestamp(
            "Cube",
            CadObjectKind::PackedSolid,
            0,
            "10:00:00".into(),
            "04/12/26".into(),
            "4/12/26".into(),
        );
        let mut obj_locked = obj_ok.clone();
        obj_locked.selectable = false;

        let picked = pick_cad_object(
            ray,
            800.0,
            &cam_state,
            &disp,
            &[(e_locked, &obj_locked, &gtf, &cube_topo), (e_hit, &obj_ok, &gtf, &cube_topo)],
        );
        assert_eq!(picked, Some(e_hit));

        obj_ok.visible = false;
        let picked_hidden = pick_cad_object(
            ray,
            800.0,
            &cam_state,
            &disp,
            &[(e_hit, &obj_ok, &gtf, &cube_topo)],
        );
        assert_eq!(picked_hidden, None);
    }

    #[test]
    fn active_grid_plane_aligns_to_ortho_views_and_drops_to_xy_ground_in_3d() {
        let mut cam = ViewportCameraState::default();
        assert_eq!(cam.active_grid_plane_mode(), 0); // free 3D iso view -> XY ground plane

        cam.orthographic = true;
        cam.orientation = ViewPreset::Front.orientation();
        assert_eq!(cam.active_grid_plane_mode(), 1); // XZ
        cam.orientation = ViewPreset::Back.orientation();
        assert_eq!(cam.active_grid_plane_mode(), 1); // XZ

        cam.orientation = ViewPreset::Right.orientation();
        assert_eq!(cam.active_grid_plane_mode(), 2); // YZ
        cam.orientation = ViewPreset::Left.orientation();
        assert_eq!(cam.active_grid_plane_mode(), 2); // YZ

        cam.orientation = ViewPreset::Top.orientation();
        assert_eq!(cam.active_grid_plane_mode(), 0); // XY
        cam.orientation = ViewPreset::Bottom.orientation();
        assert_eq!(cam.active_grid_plane_mode(), 0); // XY

        cam.orthographic = false;
        cam.orientation = ViewPreset::Right.orientation();
        assert_eq!(cam.active_grid_plane_mode(), 0); // Perspective -> ground XY only

        // Align camera perpendicular to a tilted Datum Plane with local X right & Y up
        let p_origin = Vec3::new(1.0, 2.0, 3.0);
        let rot = Quat::from_rotation_x(0.6);
        let right = rot * Vec3::X;
        let up = rot * Vec3::Y;
        let normal = rot * Vec3::Z;
        cam.align_to_plane(p_origin, right, up, normal);
        assert!(cam.target_pivot.distance(p_origin) < 1e-4);
        assert!((cam.target_orientation * Vec3::NEG_Z).dot(-normal) > 0.999);
        assert!((cam.target_orientation * Vec3::X).dot(right) > 0.999);
        assert!((cam.target_orientation * Vec3::Y).dot(up) > 0.999);
    }
}
