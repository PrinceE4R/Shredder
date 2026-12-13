//! SHREDDER Setup Mode Workbench (`WORKSPACE_MODE_SETUP = 0`).
//!
//! Unlocks:
//! 1. **Import Image (`PNG`, `JPEG`, `SVG`)**:
//!    - PNG/JPEG spawn double-sided textured 3D Reference Canvases with Move/Rotate/Scale,
//!      Opacity, Plane alignment (`XY`/`XZ`/`YZ`), Direct Width/Height, AND interactive
//!      **2-Point Calibration** (pick two points on the canvas + type real distance).
//!    - SVG files import directly as editable **Fit-Point Bezier Sketches** (`BezierHandles`)
//!      preserving exact cubic handles, transformable in Setup Mode.
//! 2. **Import Mesh (`OBJ`, `GLTF`, `GLB` with full textures)**:
//!    - Loads multi-primitive textured PBR meshes with Move/Rotate/Scale gizmos & scrubbers.
//! 3. **STEP Import (`STEP` / `STP`)**:
//!    - Imports STEP models as **exploded independent `CadSurfaceData` faces**.
//! 4. **Multi-Format Mesh Export (`OBJ + MTL`, `STL`, `GLB`, `GLTF + Textures`)** alongside STEP.
//! 5. **Visibility & Selection Policy**:
//!    - Reference Images & Imported Meshes stay **visible in all modes** (Setup, Observe, Sketch,
//!      Surface) while being **selectable and transformable exclusively in Setup Mode**.
//! 6. **Unified Sketch-Mode Right Panel & Shared 22×22 Collapse Caret**.

use bevy::{
    camera::visibility::NoFrustumCulling,
    ecs::system::SystemParam,
    mesh::{Indices, PrimitiveTopology},
    prelude::*,
    window::RequestRedraw,
};
use bevy_egui::egui::{
    self, Align, CornerRadius, CursorIcon, Id, Layout, Rect, Response, Sense, pos2, vec2,
};
use egui_phosphor::fill as icons;

use crate::{
    cad_io::{
        EmbeddedTextureData, ImportedMeshPayload, MeshExportFormat, MeshPrimitivePayload,
        decode_image_rgba, export_mesh_primitives_to_path, import_mesh_from_path,
        import_step_exploded_surfaces, import_svg_to_fitpoint_sketch,
    },
    cad_sketch::SketchData,
    cad_surface::{CadSurfaceData, StepExportScope, StepExportUnit},
    cad_tools::{GizmoAxis, spawn_sketch_entity},
    hdri::GlobalHdriState,
    materials::CadSurfaceMaterial,
    scene_objects::{CadObjectKind, CadObjectSequence, CadSceneObject},
    surface_tools::{SurfaceWorkbenchState, spawn_nurbs_surface_entity},
    ui::{
        ShredderAccent, ShredderNumberField, ShredderPillButton, ShredderSegmentedControl,
        ShredderSwitch, active_palette, icon_font, lerp_color, metrics, shredder_divider,
        text_font,
    },
    view_cube::WORKSPACE_MODE_SETUP,
    viewport::{
        CadSharedPrimitives, CadTopology, MainViewportCamera, OverlaySyncCacheReset,
        ViewportInputGate, make_unique_copy_name, ray_triangle_intersect,
    },
};

// ============================================================================
// 1. SHARED UNIFIED RIGHT-PANEL WIDGETS (SETUP / SKETCH / SURFACE PARITY)
// ============================================================================

/// Shared minimal `22×22` right-caret collapse icon button used identically across
/// Setup Mode, Observe Mode, Sketch Mode, Surface Mode, and Scene Objects.
pub fn render_shared_collapse_caret(ui: &mut egui::Ui, tooltip: &str) -> bool {
    let pal = active_palette(ui.ctx());
    let (col_rect, col_resp) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
    if col_resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        ui.painter()
            .rect_filled(col_rect, CornerRadius::from(6.0), pal.surface_hover);
    }
    let tint = if col_resp.hovered() {
        pal.accent_primary
    } else {
        pal.text_muted
    };
    let g = ui.painter().layout_no_wrap(
        icons::CARET_RIGHT.to_owned(),
        icon_font(13.0),
        tint,
    );
    ui.painter()
        .galley(col_rect.center() - g.size() * 0.5, g, tint);
    col_resp.on_hover_text(tooltip).clicked()
}

/// Shared Sketch-Mode-style full-width `38px` squircle action row for idle Setup / Sketch / Surface panels.
pub fn render_unified_action_row(
    ui: &mut egui::Ui,
    width: f32,
    id_salt: &str,
    icon: &str,
    label: &str,
    trailing_icon: &str,
) -> Response {
    let pal = active_palette(ui.ctx());
    let row_h = 38.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(width, row_h), Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let t = ui.ctx().animate_bool_with_time(
        Id::new(id_salt),
        resp.hovered(),
        metrics::ANIM_DURATION,
    );
    let bg = if resp.is_pointer_button_down_on() {
        pal.surface_pressed
    } else {
        lerp_color(pal.surface, pal.accent_primary, t * 0.85)
    };
    let fg = if t > 0.45 {
        pal.accent_fg
    } else {
        pal.text_primary
    };
    ui.painter()
        .rect_filled(rect, CornerRadius::from(metrics::SQUIRCLE_RADIUS + 2.0), bg);

    let ig = ui
        .painter()
        .layout_no_wrap(icon.to_owned(), icon_font(15.0), fg);
    ui.painter().galley(
        pos2(rect.left() + 14.0, rect.center().y - ig.size().y * 0.5),
        ig,
        fg,
    );
    let lg = ui
        .painter()
        .layout_no_wrap(label.to_owned(), text_font(12.5), fg);
    ui.painter().galley(
        pos2(rect.left() + 38.0, rect.center().y - lg.size().y * 0.5),
        lg,
        fg,
    );
    if !trailing_icon.is_empty() {
        let pg = ui
            .painter()
            .layout_no_wrap(trailing_icon.to_owned(), icon_font(14.0), fg);
        ui.painter().galley(
            pos2(
                rect.right() - 14.0 - pg.size().x,
                rect.center().y - pg.size().y * 0.5,
            ),
            pg,
            fg,
        );
    }
    resp
}

// ============================================================================
// 2. SETUP MODE SCENE COMPONENTS & WORKBENCH STATE
// ============================================================================

/// Reference image canvas component (PNG/JPEG) visible in all modes, editable only in Setup Mode.
#[derive(Component, Clone, Debug)]
pub struct ReferenceImageData {
    pub texture: EmbeddedTextureData,
    pub pixel_width: u32,
    pub pixel_height: u32,
    pub width_m: f32,
    pub height_m: f32,
    pub lock_aspect: bool,
    pub opacity: f32,
    pub position: [f32; 3],
    pub rotation_deg: [f32; 3],
    pub scale: f32,
    pub mesh_handle: Handle<Mesh>,
    pub mat_handle: Handle<StandardMaterial>,
    pub dirty_mesh: bool,
    pub dirty_mat: bool,
}

impl ReferenceImageData {
    pub fn aspect(&self) -> f32 {
        (self.pixel_width.max(1) as f32) / (self.pixel_height.max(1) as f32)
    }

    pub fn effective_transform(&self) -> Transform {
        let rot = Quat::from_euler(
            EulerRot::XYZ,
            self.rotation_deg[0].to_radians(),
            self.rotation_deg[1].to_radians(),
            self.rotation_deg[2].to_radians(),
        );
        let s = self.scale.clamp(0.01, 200.0);
        Transform {
            translation: Vec3::from_array(self.position),
            rotation: rot,
            scale: Vec3::splat(s),
        }
    }

    pub fn effective_width(&self) -> f32 {
        (self.width_m * self.scale).max(1e-4)
    }

    pub fn effective_height(&self) -> f32 {
        (self.height_m * self.scale).max(1e-4)
    }

    pub fn build_quad_mesh(&self) -> Mesh {
        let hw = (self.width_m * 0.5).max(0.01);
        let hh = (self.height_m * 0.5).max(0.01);
        let positions = vec![
            [-hw, -hh, 0.0],
            [hw, -hh, 0.0],
            [hw, hh, 0.0],
            [-hw, hh, 0.0],
        ];
        let normals = vec![[0.0, 0.0, 1.0]; 4];
        let uvs = vec![[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]];
        let indices = vec![0u32, 1, 2, 0, 2, 3];
        let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, default());
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
        mesh.insert_indices(Indices::U32(indices));
        mesh
    }

    /// Ray-intersects the bounded reference image quad in world space, returning `(t, world_hit)`.
    pub fn ray_intersect(&self, ray_origin: Vec3, ray_dir: Vec3) -> Option<(f32, Vec3)> {
        let tf = self.effective_transform();
        let origin = tf.translation;
        let u = tf.rotation * Vec3::X;
        let v = tf.rotation * Vec3::Y;
        let n = tf.rotation * Vec3::Z;
        let denom = ray_dir.dot(n);
        if denom.abs() < 1e-5 {
            return None;
        }
        let t = (origin - ray_origin).dot(n) / denom;
        if t <= 1e-4 {
            return None;
        }
        let hit = ray_origin + ray_dir * t;
        let rel = hit - origin;
        let hw = self.effective_width() * 0.5;
        let hh = self.effective_height() * 0.5;
        if rel.dot(u).abs() <= hw && rel.dot(v).abs() <= hh {
            Some((t, hit))
        } else {
            None
        }
    }
}

/// Imported textured mesh root component (OBJ/GLTF/GLB), visible in all modes, editable only in Setup Mode.
#[derive(Component, Clone, Debug)]
pub struct ImportedMeshData {
    pub payload: ImportedMeshPayload,
    pub position: [f32; 3],
    pub rotation_deg: [f32; 3],
    pub scale: [f32; 3],
    pub uniform_scale: bool,
    pub child_entities: Vec<Entity>,
}

impl ImportedMeshData {
    pub fn effective_transform(&self) -> Transform {
        let rot = Quat::from_euler(
            EulerRot::XYZ,
            self.rotation_deg[0].to_radians(),
            self.rotation_deg[1].to_radians(),
            self.rotation_deg[2].to_radians(),
        );
        Transform {
            translation: Vec3::from_array(self.position),
            rotation: rot,
            scale: Vec3::new(
                self.scale[0].clamp(0.001, 500.0),
                self.scale[1].clamp(0.001, 500.0),
                self.scale[2].clamp(0.001, 500.0),
            ),
        }
    }

    pub fn ray_intersect(&self, ray_origin: Vec3, ray_dir: Vec3) -> Option<(f32, Vec3)> {
        let tf = self.effective_transform();
        let mat = tf.to_matrix();
        let mut best: Option<(f32, Vec3)> = None;
        for prim in &self.payload.primitives {
            for tri in prim.indices.chunks_exact(3) {
                let (i0, i1, i2) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
                if i0 >= prim.positions.len()
                    || i1 >= prim.positions.len()
                    || i2 >= prim.positions.len()
                {
                    continue;
                }
                let a = mat.transform_point3(Vec3::from_array(prim.positions[i0]));
                let b = mat.transform_point3(Vec3::from_array(prim.positions[i1]));
                let c = mat.transform_point3(Vec3::from_array(prim.positions[i2]));
                if let Some(t) = ray_triangle_intersect(ray_origin, ray_dir, a, b, c)
                    && best.is_none_or(|(bt, _)| t < bt)
                {
                    best = Some((t, ray_origin + ray_dir * t));
                }
            }
        }
        best
    }
}

/// Tag linking rendered sub-primitive child mesh entities back to their `ImportedMeshData` root.
#[derive(Component, Clone, Copy, Debug)]
pub struct ImportedMeshChild {
    pub root: Entity,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SetupToolKind {
    #[default]
    Idle,
    EditObject,
    CalibrateImage,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SetupTransformMode {
    #[default]
    Move,
    Rotate,
    Scale,
}

impl SetupTransformMode {
    pub const ALL: [Self; 3] = [Self::Move, Self::Rotate, Self::Scale];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Move => "Move",
            Self::Rotate => "Rotate",
            Self::Scale => "Scale",
        }
    }
}

/// Interactive 2-Point Image Calibration state.
#[derive(Clone, Debug)]
pub struct ImageCalibrationState {
    pub target_entity: Entity,
    pub point_a: Option<Vec3>,
    pub point_b: Option<Vec3>,
    pub target_distance_m: f32,
}

impl ImageCalibrationState {
    pub fn measured_distance(&self) -> Option<f32> {
        let (Some(a), Some(b)) = (self.point_a, self.point_b) else {
            return None;
        };
        let d = a.distance(b);
        (d > 1e-5).then_some(d)
    }
}

/// Active 3D viewport gizmo drag for Move / Rotate / Scale in Setup Mode.
#[derive(Clone, Debug)]
pub struct SetupGizmoDrag {
    pub entity: Entity,
    pub mode: SetupTransformMode,
    pub axis: GizmoAxis,
    pub origin_world: Vec3,
    pub drag_plane_normal: Vec3,
    pub start_hit: Vec3,
    pub start_axis_param: f32,
    pub start_pos: [f32; 3],
    pub start_rot_deg: [f32; 3],
    pub start_scale: [f32; 3],
}

/// Actions dispatched from the Setup Right Panel or unified Export Modal.
#[derive(Clone, Debug)]
pub enum SetupAction {
    ImportImageOrSvg,
    ImportMesh,
    ImportStep,
    OpenExportModal,
    SelectForEdit(Entity),
    StartCalibration(Entity),
    ApplyCalibration,
    CancelCalibration,
    ExitActiveSession,
    DeleteSetupEntity(Entity),
    TransformSketch {
        entity: Entity,
        delta: Vec3,
        scale_factor: f32,
        rotate_z_rad: f32,
    },
    ExecuteMeshExport {
        format: MeshExportFormat,
        scope: StepExportScope,
        unit: StepExportUnit,
    },
}

/// Active state of the Setup Workbench.
#[derive(Resource, Default)]
pub struct SetupWorkbenchState {
    pub active_tool: SetupToolKind,
    pub transform_mode: SetupTransformMode,
    pub selected_entity: Option<Entity>,
    pub calibration: Option<ImageCalibrationState>,
    pub gizmo_hover: Option<GizmoAxis>,
    pub gizmo_drag: Option<SetupGizmoDrag>,
    /// Synced from `WindowChromeState.workspace_mode` each frame so Setup systems know mode cleanly.
    pub workspace_mode: usize,
    pub pending_actions: Vec<SetupAction>,
    pub pending_toasts: Vec<(&'static str, String, ShredderAccent)>,
    /// Export modal selection state (shared with `File > Export...` & Setup Mode Export).
    pub export_is_mesh_tab: bool,
    pub export_mesh_format: MeshExportFormat,
}

impl SetupWorkbenchState {
    pub fn push_action(&mut self, act: SetupAction) {
        self.pending_actions.push(act);
    }

    pub fn push_toast(&mut self, icon: &'static str, msg: impl Into<String>, accent: ShredderAccent) {
        self.pending_toasts.push((icon, msg.into(), accent));
    }

    pub fn is_active_session(&self) -> bool {
        self.active_tool != SetupToolKind::Idle && self.selected_entity.is_some()
    }
}

// ============================================================================
// 3. SETUP MODE PLUGIN & BEVY SYSTEMS
// ============================================================================

pub struct ShredderSetupPlugin;

impl Plugin for ShredderSetupPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<SetupWorkbenchState>().add_systems(
            Update,
            (
                setup_process_actions_system,
                setup_sync_visuals_system,
                setup_viewport_interaction_system,
                setup_draw_gizmos_system,
            )
                .chain(),
        );
    }
}

#[derive(SystemParam)]
struct SetupSpawnAssets<'w> {
    meshes: ResMut<'w, Assets<Mesh>>,
    std_materials: ResMut<'w, Assets<StandardMaterial>>,
    cad_materials: ResMut<'w, Assets<CadSurfaceMaterial>>,
    images: ResMut<'w, Assets<Image>>,
    shared: Res<'w, CadSharedPrimitives>,
    hdri: Option<Res<'w, GlobalHdriState>>,
    seq: ResMut<'w, CadObjectSequence>,
    cache_reset: ResMut<'w, OverlaySyncCacheReset>,
    redraw: MessageWriter<'w, RequestRedraw>,
}

#[derive(SystemParam)]
struct SetupSceneQueries<'w, 's> {
    objects_q: Query<
        'w,
        's,
        (
            Entity,
            &'static mut CadSceneObject,
            Option<&'static mut ReferenceImageData>,
            Option<&'static mut ImportedMeshData>,
            Option<&'static CadSurfaceData>,
            Option<&'static Transform>,
        ),
    >,
    sketch_q: Query<'w, 's, (&'static mut SketchData, &'static mut CadTopology)>,
}

fn spawn_reference_image_entity(
    commands: &mut Commands,
    assets: &mut SetupSpawnAssets,
    name: String,
    tex: EmbeddedTextureData,
    pixel_width: u32,
    pixel_height: u32,
) -> Option<Entity> {
    let bevy_img = tex.to_bevy_image(true)?;
    let img_handle = assets.images.add(bevy_img);
    let aspect = (pixel_width.max(1) as f32) / (pixel_height.max(1) as f32);
    let width_m = 4.0_f32;
    let height_m = (width_m / aspect.max(0.05)).clamp(0.1, 40.0);

    let mut data = ReferenceImageData {
        texture: tex,
        pixel_width,
        pixel_height,
        width_m,
        height_m,
        lock_aspect: true,
        opacity: 0.90,
        position: [0.0, 0.0, 0.0],
        rotation_deg: [0.0, 0.0, 0.0],
        scale: 1.0,
        mesh_handle: Handle::default(),
        mat_handle: Handle::default(),
        dirty_mesh: false,
        dirty_mat: false,
    };
    let mesh_h = assets.meshes.add(data.build_quad_mesh());
    let mat_h = assets.std_materials.add(StandardMaterial {
        base_color: Color::srgba(1.0, 1.0, 1.0, data.opacity),
        base_color_texture: Some(img_handle),
        alpha_mode: AlphaMode::Blend,
        unlit: true,
        double_sided: true,
        cull_mode: None,
        ..default()
    });
    data.mesh_handle = mesh_h.clone();
    data.mat_handle = mat_h.clone();

    let scene_obj = CadSceneObject::new(name, CadObjectKind::ReferenceImage, assets.seq.next());
    let ent = commands
        .spawn((
            scene_obj,
            data,
            Mesh3d(mesh_h),
            MeshMaterial3d(mat_h),
            Transform::IDENTITY,
            Visibility::Visible,
            NoFrustumCulling,
        ))
        .id();
    Some(ent)
}

fn spawn_imported_mesh_entity(
    commands: &mut Commands,
    assets: &mut SetupSpawnAssets,
    name: String,
    payload: ImportedMeshPayload,
) -> Entity {
    let scene_obj = CadSceneObject::new(name, CadObjectKind::ImportedMesh, assets.seq.next());
    let root_ent = commands
        .spawn((
            scene_obj,
            Transform::IDENTITY,
            Visibility::Visible,
        ))
        .id();

    let mut child_entities = Vec::with_capacity(payload.primitives.len());
    for prim in &payload.primitives {
        let mesh_h = assets.meshes.add(prim.to_bevy_mesh());
        let base_tex = prim
            .base_color_texture
            .as_ref()
            .and_then(|t| t.to_bevy_image(true))
            .map(|img| assets.images.add(img));
        let normal_tex = prim
            .normal_texture
            .as_ref()
            .and_then(|t| t.to_bevy_image(false))
            .map(|img| assets.images.add(img));
        let mr_tex = prim
            .metallic_roughness_texture
            .as_ref()
            .and_then(|t| t.to_bevy_image(false))
            .map(|img| assets.images.add(img));

        let alpha_mode = if prim.base_color[3] < 0.99 {
            AlphaMode::Blend
        } else {
            AlphaMode::Opaque
        };
        let mat_h = assets.std_materials.add(StandardMaterial {
            base_color: Color::srgba(
                prim.base_color[0],
                prim.base_color[1],
                prim.base_color[2],
                prim.base_color[3],
            ),
            base_color_texture: base_tex,
            normal_map_texture: normal_tex,
            metallic_roughness_texture: mr_tex,
            metallic: prim.metallic,
            perceptual_roughness: prim.roughness.clamp(0.04, 1.0),
            alpha_mode,
            double_sided: true,
            cull_mode: None,
            ..default()
        });

        let child = commands
            .spawn((
                ImportedMeshChild { root: root_ent },
                Mesh3d(mesh_h),
                MeshMaterial3d(mat_h),
                Transform::IDENTITY,
                Visibility::Visible,
                NoFrustumCulling,
            ))
            .id();
        commands.entity(root_ent).add_child(child);
        child_entities.push(child);
    }

    commands.entity(root_ent).insert(ImportedMeshData {
        payload,
        position: [0.0, 0.0, 0.0],
        rotation_deg: [0.0, 0.0, 0.0],
        scale: [1.0, 1.0, 1.0],
        uniform_scale: true,
        child_entities,
    });
    root_ent
}

fn setup_process_actions_system(
    mut commands: Commands,
    mut setup_wb: ResMut<SetupWorkbenchState>,
    mut surface_wb: ResMut<SurfaceWorkbenchState>,
    mut assets: SetupSpawnAssets,
    mut scene: SetupSceneQueries,
) {
    if setup_wb.pending_actions.is_empty() {
        return;
    }
    let actions: Vec<SetupAction> = setup_wb.pending_actions.drain(..).collect();

    for action in actions {
        match action {
            SetupAction::OpenExportModal => {
                surface_wb.step_modal.open = true;
                assets.redraw.write(RequestRedraw);
            }
            SetupAction::SelectForEdit(ent) => {
                for (e, mut o, _, _, _, _) in scene.objects_q.iter_mut() {
                    o.selected = e == ent;
                }
                setup_wb.selected_entity = Some(ent);
                setup_wb.active_tool = SetupToolKind::EditObject;
                setup_wb.calibration = None;
                assets.redraw.write(RequestRedraw);
            }
            SetupAction::StartCalibration(ent) => {
                setup_wb.selected_entity = Some(ent);
                setup_wb.active_tool = SetupToolKind::CalibrateImage;
                setup_wb.calibration = Some(ImageCalibrationState {
                    target_entity: ent,
                    point_a: None,
                    point_b: None,
                    target_distance_m: 1.0,
                });
                assets.redraw.write(RequestRedraw);
            }
            SetupAction::ApplyCalibration => {
                if let Some(cal) = setup_wb.calibration.take()
                    && let Some(measured) = cal.measured_distance()
                    && cal.target_distance_m > 1e-5
                    && let Ok((_, _, Some(mut img), _, _, _)) =
                        scene.objects_q.get_mut(cal.target_entity)
                {
                    let ratio = (cal.target_distance_m / measured).clamp(0.01, 500.0);
                    img.width_m *= ratio;
                    img.height_m *= ratio;
                    img.dirty_mesh = true;
                    setup_wb.push_toast(
                        icons::RULER,
                        format!(
                            "Calibrated image -> {:.3} m × {:.3} m",
                            img.effective_width(),
                            img.effective_height()
                        ),
                        ShredderAccent::Green,
                    );
                }
                setup_wb.active_tool = if setup_wb.selected_entity.is_some() {
                    SetupToolKind::EditObject
                } else {
                    SetupToolKind::Idle
                };
                assets.redraw.write(RequestRedraw);
            }
            SetupAction::CancelCalibration => {
                setup_wb.calibration = None;
                setup_wb.active_tool = if setup_wb.selected_entity.is_some() {
                    SetupToolKind::EditObject
                } else {
                    SetupToolKind::Idle
                };
                assets.redraw.write(RequestRedraw);
            }
            SetupAction::ExitActiveSession => {
                setup_wb.active_tool = SetupToolKind::Idle;
                setup_wb.calibration = None;
                setup_wb.gizmo_drag = None;
                setup_wb.selected_entity = None;
                for (_, mut o, _, _, _, _) in scene.objects_q.iter_mut() {
                    if o.kind.is_setup_only() {
                        o.selected = false;
                    }
                }
                assets.redraw.write(RequestRedraw);
            }
            SetupAction::DeleteSetupEntity(ent) => {
                if let Ok((_, _, _, Some(mesh_data), _, _)) = scene.objects_q.get(ent) {
                    for &ch in &mesh_data.child_entities {
                        commands.entity(ch).despawn();
                    }
                }
                commands.entity(ent).despawn();
                if setup_wb.selected_entity == Some(ent) {
                    setup_wb.selected_entity = None;
                    setup_wb.active_tool = SetupToolKind::Idle;
                    setup_wb.calibration = None;
                }
                assets.redraw.write(RequestRedraw);
            }
            SetupAction::ImportImageOrSvg => {
                #[cfg(not(target_arch = "wasm32"))]
                if let Some(path) = rfd::FileDialog::new()
                    .set_title("Import Image (PNG / JPEG) or Vector SVG")
                    .add_filter("Images & SVG", &["png", "jpg", "jpeg", "svg"])
                    .pick_file()
                {
                    let ext = path
                        .extension()
                        .and_then(|e| e.to_str())
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    let stem = path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("Imported")
                        .to_owned();
                    let existing_names: Vec<String> = scene
                        .objects_q
                        .iter()
                        .map(|(_, o, _, _, _, _)| o.name.clone())
                        .collect();

                    if ext == "svg" {
                        match std::fs::read_to_string(&path) {
                            Ok(svg_txt) => {
                                if let Some(sketch) = import_svg_to_fitpoint_sketch(&svg_txt, 4.0) {
                                    let curve_cnt = sketch.segments.len();
                                    let final_name = make_unique_copy_name(&stem, &existing_names);
                                    let env_tex = assets
                                        .hdri
                                        .as_ref()
                                        .map(|h| h.env_texture.clone())
                                        .unwrap_or_default();
                                    let scene_obj = CadSceneObject::new(
                                        final_name.clone(),
                                        CadObjectKind::Sketch,
                                        assets.seq.next(),
                                    );
                                    let ent = spawn_sketch_entity(
                                        &mut commands,
                                        &mut assets.meshes,
                                        &mut assets.std_materials,
                                        &mut assets.cad_materials,
                                        &assets.shared,
                                        scene_obj,
                                        sketch,
                                        Transform::IDENTITY,
                                        env_tex,
                                    );
                                    setup_wb.selected_entity = Some(ent);
                                    setup_wb.active_tool = SetupToolKind::EditObject;
                                    setup_wb.push_toast(
                                        icons::BEZIER_CURVE,
                                        format!(
                                            "Imported SVG '{final_name}' ({curve_cnt} fit-point Bezier curve(s))"
                                        ),
                                        ShredderAccent::Green,
                                    );
                                } else {
                                    setup_wb.push_toast(
                                        icons::WARNING,
                                        "SVG contained no supported vector paths",
                                        ShredderAccent::Red,
                                    );
                                }
                            }
                            Err(e) => {
                                setup_wb.push_toast(
                                    icons::WARNING,
                                    format!("Could not read SVG: {e}"),
                                    ShredderAccent::Red,
                                );
                            }
                        }
                    } else {
                        match std::fs::read(&path) {
                            Ok(bytes) => {
                                if let Some((w, h, rgba)) = decode_image_rgba(&bytes)
                                    && let Some(tex) =
                                        EmbeddedTextureData::from_rgba(&stem, w, h, &rgba)
                                {
                                    let final_name = make_unique_copy_name(&stem, &existing_names);
                                    if let Some(ent) = spawn_reference_image_entity(
                                        &mut commands,
                                        &mut assets,
                                        final_name.clone(),
                                        tex,
                                        w,
                                        h,
                                    ) {
                                        for (_, mut o, _, _, _, _) in scene.objects_q.iter_mut() {
                                            o.selected = false;
                                        }
                                        setup_wb.selected_entity = Some(ent);
                                        setup_wb.active_tool = SetupToolKind::EditObject;
                                        setup_wb.push_toast(
                                            icons::IMAGE,
                                            format!("Imported reference '{final_name}' ({w}×{h}px)"),
                                            ShredderAccent::Green,
                                        );
                                    }
                                } else {
                                    setup_wb.push_toast(
                                        icons::WARNING,
                                        "Failed to decode PNG/JPEG image",
                                        ShredderAccent::Red,
                                    );
                                }
                            }
                            Err(e) => {
                                setup_wb.push_toast(
                                    icons::WARNING,
                                    format!("Could not read image: {e}"),
                                    ShredderAccent::Red,
                                );
                            }
                        }
                    }
                    assets.redraw.write(RequestRedraw);
                }
            }
            SetupAction::ImportMesh => {
                #[cfg(not(target_arch = "wasm32"))]
                if let Some(path) = rfd::FileDialog::new()
                    .set_title("Import 3D Mesh (OBJ / GLTF / GLB)")
                    .add_filter("3D Meshes", &["obj", "gltf", "glb"])
                    .pick_file()
                {
                    let stem = path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("Imported Mesh")
                        .to_owned();
                    let existing_names: Vec<String> = scene
                        .objects_q
                        .iter()
                        .map(|(_, o, _, _, _, _)| o.name.clone())
                        .collect();
                    match import_mesh_from_path(&path) {
                        Ok(payload) => {
                            let part_cnt = payload.primitives.len();
                            let tex_cnt: usize = payload
                                .primitives
                                .iter()
                                .map(|p| {
                                    usize::from(p.base_color_texture.is_some())
                                        + usize::from(p.normal_texture.is_some())
                                        + usize::from(p.metallic_roughness_texture.is_some())
                                })
                                .sum();
                            let final_name = make_unique_copy_name(&stem, &existing_names);
                            let ent = spawn_imported_mesh_entity(
                                &mut commands,
                                &mut assets,
                                final_name.clone(),
                                payload,
                            );
                            for (_, mut o, _, _, _, _) in scene.objects_q.iter_mut() {
                                o.selected = false;
                            }
                            setup_wb.selected_entity = Some(ent);
                            setup_wb.active_tool = SetupToolKind::EditObject;
                            setup_wb.push_toast(
                                icons::POLYGON,
                                format!(
                                    "Imported '{final_name}' ({part_cnt} part(s), {tex_cnt} texture(s))"
                                ),
                                ShredderAccent::Green,
                            );
                        }
                        Err(e) => {
                            setup_wb.push_toast(icons::WARNING, e, ShredderAccent::Red);
                        }
                    }
                    assets.redraw.write(RequestRedraw);
                }
            }
            SetupAction::ImportStep => {
                #[cfg(not(target_arch = "wasm32"))]
                if let Some(path) = rfd::FileDialog::new()
                    .set_title("Import STEP as Exploded Surfaces")
                    .add_filter("STEP CAD", &["step", "stp"])
                    .pick_file()
                {
                    match std::fs::read_to_string(&path) {
                        Ok(step_txt) => match import_step_exploded_surfaces(&step_txt) {
                            Ok(faces) => {
                                let count = faces.len();
                                let mut existing_names: Vec<String> = scene
                                    .objects_q
                                    .iter()
                                    .map(|(_, o, _, _, _, _)| o.name.clone())
                                    .collect();
                                let env_tex = assets
                                    .hdri
                                    .as_ref()
                                    .map(|h| h.env_texture.clone())
                                    .unwrap_or_default();
                                for (fname, surf_data) in faces {
                                    let uniq = make_unique_copy_name(&fname, &existing_names);
                                    existing_names.push(uniq.clone());
                                    let scene_obj = CadSceneObject::new(
                                        uniq,
                                        CadObjectKind::Surface,
                                        assets.seq.next(),
                                    );
                                    spawn_nurbs_surface_entity(
                                        &mut commands,
                                        &mut assets.meshes,
                                        &mut assets.std_materials,
                                        &mut assets.cad_materials,
                                        &assets.shared,
                                        scene_obj,
                                        surf_data,
                                        Transform::IDENTITY,
                                        env_tex.clone(),
                                    );
                                }
                                setup_wb.push_toast(
                                    icons::SQUARES_FOUR,
                                    format!("Imported STEP -> {count} exploded surface(s)"),
                                    ShredderAccent::Green,
                                );
                            }
                            Err(e) => {
                                setup_wb.push_toast(icons::WARNING, e, ShredderAccent::Red);
                            }
                        },
                        Err(e) => {
                            setup_wb.push_toast(
                                icons::WARNING,
                                format!("Could not read STEP file: {e}"),
                                ShredderAccent::Red,
                            );
                        }
                    }
                    assets.redraw.write(RequestRedraw);
                }
            }
            SetupAction::ExecuteMeshExport {
                format,
                scope,
                unit,
            } => {
                let mut prims: Vec<MeshPrimitivePayload> = Vec::new();
                for (_, obj, _, mesh_opt, surf_opt, tf_opt) in scene.objects_q.iter() {
                    let include = match scope {
                        StepExportScope::SelectedSurfaces => obj.selected,
                        StepExportScope::VisibleSurfaces => obj.visible,
                    };
                    if !include {
                        continue;
                    }
                    let xform = tf_opt.copied().unwrap_or(Transform::IDENTITY).to_matrix();
                    let nmat = Mat3::from_mat4(xform).inverse().transpose();

                    if let Some(im) = mesh_opt {
                        let im_mat = im.effective_transform().to_matrix();
                        let im_nmat = Mat3::from_mat4(im_mat).inverse().transpose();
                        for p in &im.payload.primitives {
                            let mut cp = p.clone();
                            cp.ensure_normals_and_uvs();
                            for pos in &mut cp.positions {
                                *pos = im_mat.transform_point3(Vec3::from_array(*pos)).to_array();
                            }
                            for n in &mut cp.normals {
                                *n = (im_nmat * Vec3::from_array(*n)).normalize_or(Vec3::Z).to_array();
                            }
                            prims.push(cp);
                        }
                    } else if let Some(sd) = surf_opt {
                        let bevy_mesh = sd.build_render_mesh();
                        if let Some(prim) =
                            bevy_mesh_to_export_primitive(&obj.name, &bevy_mesh, xform, nmat)
                        {
                            prims.push(prim);
                        }
                    }
                }

                if prims.is_empty() {
                    setup_wb.push_toast(
                        icons::WARNING,
                        "No matching surfaces or meshes to export",
                        ShredderAccent::Red,
                    );
                } else {
                    #[cfg(not(target_arch = "wasm32"))]
                    {
                        let ext = format.ext();
                        let default_name = format!("shredder_model.{ext}");
                        if let Some(path) = rfd::FileDialog::new()
                            .set_title(format!("Export Mesh ({})", format.label()))
                            .set_file_name(&default_name)
                            .add_filter(format.label(), &[ext])
                            .save_file()
                        {
                            match export_mesh_primitives_to_path(&path, format, unit, &prims) {
                                Ok(msg) => {
                                    surface_wb.step_modal.open = false;
                                    setup_wb.push_toast(icons::EXPORT, msg, ShredderAccent::Green);
                                }
                                Err(e) => {
                                    setup_wb.push_toast(icons::WARNING, e, ShredderAccent::Red);
                                }
                            }
                        }
                    }
                }
                assets.redraw.write(RequestRedraw);
            }
            SetupAction::TransformSketch {
                entity,
                delta,
                scale_factor,
                rotate_z_rad,
            } => {
                if let Ok((mut sk, mut topo)) = scene.sketch_q.get_mut(entity) {
                    let c = sketch_centroid(&sk);
                    if delta.length_squared() > 1e-10 {
                        translate_sketch(&mut sk, delta);
                    }
                    if (scale_factor - 1.0).abs() > 1e-5 {
                        scale_sketch_around(&mut sk, c, scale_factor);
                    }
                    if rotate_z_rad.abs() > 1e-5 {
                        rotate_sketch_z_around(&mut sk, c, rotate_z_rad);
                    }
                    let n = sk
                        .support
                        .frame()
                        .map(|(_, _, _, n)| n)
                        .unwrap_or(Vec3::Z);
                    *topo = sk.build_topology(n);
                    assets.cache_reset.0 = true;
                    assets.redraw.write(RequestRedraw);
                }
            }
        }
    }
}

fn bevy_mesh_to_export_primitive(
    name: &str,
    mesh: &Mesh,
    xform: Mat4,
    nmat: Mat3,
) -> Option<MeshPrimitivePayload> {
    let pos_attr = mesh.attribute(Mesh::ATTRIBUTE_POSITION)?.as_float3()?;
    let positions: Vec<[f32; 3]> = pos_attr
        .iter()
        .map(|p| xform.transform_point3(Vec3::from_array(*p)).to_array())
        .collect();
    let normals: Vec<[f32; 3]> = mesh
        .attribute(Mesh::ATTRIBUTE_NORMAL)
        .and_then(|a| a.as_float3())
        .map(|arr| {
            arr.iter()
                .map(|n| (nmat * Vec3::from_array(*n)).normalize_or(Vec3::Z).to_array())
                .collect()
        })
        .unwrap_or_default();
    let uvs: Vec<[f32; 2]> = match mesh.attribute(Mesh::ATTRIBUTE_UV_0) {
        Some(bevy::mesh::VertexAttributeValues::Float32x2(v)) => v.clone(),
        _ => Vec::new(),
    };
    let indices: Vec<u32> = match mesh.indices()? {
        Indices::U32(v) => v.clone(),
        Indices::U16(v) => v.iter().map(|&i| i as u32).collect(),
    };
    if positions.is_empty() || indices.is_empty() {
        return None;
    }
    let mut prim = MeshPrimitivePayload {
        name: name.to_owned(),
        positions,
        normals,
        uvs,
        indices,
        base_color: [0.80, 0.84, 0.90, 1.0],
        metallic: 0.12,
        roughness: 0.35,
        ..Default::default()
    };
    prim.ensure_normals_and_uvs();
    Some(prim)
}

/// Syncs transforms, mesh dimensions, opacity, and global visibility for Reference Images & Imported Meshes.
fn setup_sync_visuals_system(
    mut meshes: ResMut<Assets<Mesh>>,
    mut std_materials: ResMut<Assets<StandardMaterial>>,
    mut img_q: Query<(&CadSceneObject, &mut ReferenceImageData, &mut Transform, &mut Visibility)>,
    mut mesh_q: Query<
        (&CadSceneObject, &ImportedMeshData, &mut Transform, &mut Visibility),
        Without<ReferenceImageData>,
    >,
    mut child_q: Query<
        (&ImportedMeshChild, &mut Visibility),
        (Without<ReferenceImageData>, Without<ImportedMeshData>),
    >,
) {
    for (obj, mut img, mut tf, mut vis) in img_q.iter_mut() {
        let want_vis = if obj.visible {
            Visibility::Visible
        } else {
            Visibility::Hidden
        };
        if *vis != want_vis {
            *vis = want_vis;
        }
        let target_tf = img.effective_transform();
        if *tf != target_tf {
            *tf = target_tf;
        }
        if img.dirty_mesh {
            if let Some(mut m) = meshes.get_mut(&img.mesh_handle) {
                *m = img.build_quad_mesh();
            }
            img.dirty_mesh = false;
        }
        if img.dirty_mat {
            if let Some(mut mat) = std_materials.get_mut(&img.mat_handle) {
                mat.base_color = Color::srgba(1.0, 1.0, 1.0, img.opacity.clamp(0.05, 1.0));
            }
            img.dirty_mat = false;
        }
    }

    let mut root_vis = std::collections::HashMap::new();
    for (obj, im, mut tf, mut vis) in mesh_q.iter_mut() {
        let want_vis = if obj.visible {
            Visibility::Visible
        } else {
            Visibility::Hidden
        };
        if *vis != want_vis {
            *vis = want_vis;
        }
        let target_tf = im.effective_transform();
        if *tf != target_tf {
            *tf = target_tf;
        }
        for &c in &im.child_entities {
            root_vis.insert(c, want_vis);
        }
    }
    for (ch, mut vis) in child_q.iter_mut() {
        if let Some(&want) = root_vis.get(&ch.root)
            && *vis != want
        {
            *vis = want;
        }
    }
}

/// Interactive Setup Mode viewport picking, 2-Point Image Calibration, and 3D XYZ Transform Gizmo.
/// Runs strictly in `WORKSPACE_MODE_SETUP` so Reference Images & Imported Meshes cannot be
/// accidentally picked in Sketch, Surface, or Observe modes.
#[allow(clippy::too_many_arguments)]
fn setup_viewport_interaction_system(
    mut setup_wb: ResMut<SetupWorkbenchState>,
    gate: Res<ViewportInputGate>,
    mouse: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    windows: Query<&Window>,
    camera_q: Query<(&Camera, &GlobalTransform), With<MainViewportCamera>>,
    mut objects_q: Query<(
        Entity,
        &mut CadSceneObject,
        Option<&mut ReferenceImageData>,
        Option<&mut ImportedMeshData>,
        Option<&mut SketchData>,
    )>,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    if setup_wb.workspace_mode != WORKSPACE_MODE_SETUP {
        setup_wb.gizmo_drag = None;
        setup_wb.gizmo_hover = None;
        return;
    }
    if gate.pointer_over_ui {
        return;
    }

    // Keyboard shortcuts inside Setup Mode: G = Move, R = Rotate, S = Scale, Esc = Exit
    if keys.just_pressed(KeyCode::Escape) {
        if setup_wb.active_tool == SetupToolKind::CalibrateImage {
            setup_wb.push_action(SetupAction::CancelCalibration);
        } else if setup_wb.active_tool == SetupToolKind::EditObject {
            setup_wb.push_action(SetupAction::ExitActiveSession);
        }
        return;
    }
    if setup_wb.active_tool == SetupToolKind::EditObject {
        if keys.just_pressed(KeyCode::KeyG) {
            setup_wb.transform_mode = SetupTransformMode::Move;
            redraw.write(RequestRedraw);
        } else if keys.just_pressed(KeyCode::KeyR) {
            setup_wb.transform_mode = SetupTransformMode::Rotate;
            redraw.write(RequestRedraw);
        } else if keys.just_pressed(KeyCode::KeyS) {
            setup_wb.transform_mode = SetupTransformMode::Scale;
            redraw.write(RequestRedraw);
        }
    }

    let Ok(window) = windows.single() else { return };
    let Some(cursor) = window.cursor_position() else { return };
    let Ok((camera, cam_gtf)) = camera_q.single() else { return };
    let Ok(ray) = camera.viewport_to_world(cam_gtf, cursor) else { return };
    let ray_o = ray.origin;
    let ray_d = *ray.direction;

    // 1. Active 2-Point Image Calibration picking on selected Reference Image
    if setup_wb.active_tool == SetupToolKind::CalibrateImage {
        if mouse.just_pressed(MouseButton::Left)
            && let Some(ref mut cal) = setup_wb.calibration
            && let Ok((_, _, Some(img), _, _)) = objects_q.get(cal.target_entity)
            && let Some((_, hit)) = img.ray_intersect(ray_o, ray_d)
        {
            if cal.point_a.is_none() {
                cal.point_a = Some(hit);
            } else if cal.point_b.is_none() {
                cal.point_b = Some(hit);
            } else {
                // Clicking a 3rd time restarts A cleanly
                cal.point_a = Some(hit);
                cal.point_b = None;
            }
            redraw.write(RequestRedraw);
        }
        return;
    }

    // 2. Active 3D Gizmo Dragging
    if let Some(drag) = setup_wb.gizmo_drag.clone() {
        if mouse.pressed(MouseButton::Left) {
            let denom = ray_d.dot(drag.drag_plane_normal);
            if denom.abs() > 1e-4 {
                let t = (drag.origin_world - ray_o).dot(drag.drag_plane_normal) / denom;
                if t > 0.0 {
                    let hit = ray_o + ray_d * t;
                    let axis_vec = match drag.axis {
                        GizmoAxis::X => Vec3::X,
                        GizmoAxis::Y => Vec3::Y,
                        GizmoAxis::Z => Vec3::Z,
                        GizmoAxis::Center => Vec3::ZERO,
                    };
                    let delta_world = hit - drag.start_hit;
                    let delta_scalar = if drag.axis == GizmoAxis::Center {
                        delta_world.length()
                    } else {
                        hit.dot(axis_vec) - drag.start_axis_param
                    };

                    if let Ok((_, _, mut img_opt, mut im_opt, mut sk_opt)) =
                        objects_q.get_mut(drag.entity)
                    {
                        match drag.mode {
                            SetupTransformMode::Move => {
                                let shift = if drag.axis == GizmoAxis::Center {
                                    delta_world
                                } else {
                                    axis_vec * delta_scalar
                                };
                                let np = [
                                    drag.start_pos[0] + shift.x,
                                    drag.start_pos[1] + shift.y,
                                    drag.start_pos[2] + shift.z,
                                ];
                                if let Some(ref mut img) = img_opt {
                                    img.position = np;
                                } else if let Some(ref mut im) = im_opt {
                                    im.position = np;
                                } else if let Some(ref mut sk) = sk_opt {
                                    let prev_center = sketch_centroid(sk);
                                    let step = Vec3::from_array(np) - prev_center;
                                    translate_sketch(sk, step);
                                }
                            }
                            SetupTransformMode::Rotate => {
                                let ang_deg = delta_scalar * 55.0;
                                let mut nr = drag.start_rot_deg;
                                match drag.axis {
                                    GizmoAxis::X => nr[0] += ang_deg,
                                    GizmoAxis::Y => nr[1] += ang_deg,
                                    GizmoAxis::Z | GizmoAxis::Center => nr[2] += ang_deg,
                                }
                                if let Some(ref mut img) = img_opt {
                                    img.rotation_deg = nr;
                                } else if let Some(ref mut im) = im_opt {
                                    im.rotation_deg = nr;
                                }
                            }
                            SetupTransformMode::Scale => {
                                let factor = (1.0 + delta_scalar * 0.45).clamp(0.05, 50.0);
                                if let Some(ref mut img) = img_opt {
                                    img.scale = (drag.start_scale[0] * factor).clamp(0.01, 200.0);
                                } else if let Some(ref mut im) = im_opt {
                                    if im.uniform_scale || drag.axis == GizmoAxis::Center {
                                        im.scale = [
                                            (drag.start_scale[0] * factor).clamp(0.005, 500.0),
                                            (drag.start_scale[1] * factor).clamp(0.005, 500.0),
                                            (drag.start_scale[2] * factor).clamp(0.005, 500.0),
                                        ];
                                    } else {
                                        let mut ns = drag.start_scale;
                                        match drag.axis {
                                            GizmoAxis::X => ns[0] = (ns[0] * factor).clamp(0.005, 500.0),
                                            GizmoAxis::Y => ns[1] = (ns[1] * factor).clamp(0.005, 500.0),
                                            GizmoAxis::Z => ns[2] = (ns[2] * factor).clamp(0.005, 500.0),
                                            GizmoAxis::Center => {}
                                        }
                                        im.scale = ns;
                                    }
                                }
                            }
                        }
                        redraw.write(RequestRedraw);
                    }
                }
            }
        } else {
            setup_wb.gizmo_drag = None;
            redraw.write(RequestRedraw);
        }
        return;
    }

    // 3. Hover & start 3D XYZ gizmo on currently selected Setup entity
    setup_wb.gizmo_hover = None;
    if let Some(sel_e) = setup_wb.selected_entity
        && let Ok((_, _, img_opt, im_opt, sk_opt)) = objects_q.get(sel_e)
    {
        let origin_opt = img_opt
            .as_ref()
            .map(|i| Vec3::from_array(i.position))
            .or_else(|| im_opt.as_ref().map(|m| Vec3::from_array(m.position)))
            .or_else(|| sk_opt.as_ref().map(|s| sketch_centroid(s)));

        if let Some(origin) = origin_opt {
            let wpp = setup_world_per_pixel(camera, cam_gtf, origin);
            let axis_len = (wpp * 84.0).clamp(0.25, 12.0);
            let hit_axis = pick_setup_gizmo_axis(camera, cam_gtf, cursor, origin, axis_len);
            setup_wb.gizmo_hover = hit_axis;

            if mouse.just_pressed(MouseButton::Left)
                && let Some(axis) = hit_axis
            {
                let view_n = (cam_gtf.translation() - origin).normalize_or(Vec3::Z);
                let axis_vec = match axis {
                    GizmoAxis::X => Vec3::X,
                    GizmoAxis::Y => Vec3::Y,
                    GizmoAxis::Z => Vec3::Z,
                    GizmoAxis::Center => view_n,
                };
                let plane_n = if axis == GizmoAxis::Center {
                    view_n
                } else {
                    let side = axis_vec.cross(view_n);
                    side.cross(axis_vec).normalize_or(view_n)
                };
                let denom = ray_d.dot(plane_n);
                let start_hit = if denom.abs() > 1e-4 {
                    let t = (origin - ray_o).dot(plane_n) / denom;
                    ray_o + ray_d * t.max(0.0)
                } else {
                    origin
                };
                let (start_pos, start_rot_deg, start_scale) = if let Some(img) = img_opt {
                    (img.position, img.rotation_deg, [img.scale; 3])
                } else if let Some(im) = im_opt {
                    (im.position, im.rotation_deg, im.scale)
                } else {
                    (origin.to_array(), [0.0; 3], [1.0; 3])
                };
                setup_wb.gizmo_drag = Some(SetupGizmoDrag {
                    entity: sel_e,
                    mode: setup_wb.transform_mode,
                    axis,
                    origin_world: origin,
                    drag_plane_normal: plane_n,
                    start_hit,
                    start_axis_param: start_hit.dot(axis_vec),
                    start_pos,
                    start_rot_deg,
                    start_scale,
                });
                redraw.write(RequestRedraw);
                return;
            }
        }
    }

    // 4. Click Reference Image or Imported Mesh in Setup Mode to select & enter EditObject
    if mouse.just_pressed(MouseButton::Left) {
        let mut best: Option<(f32, Entity)> = None;
        for (ent, obj, img_opt, im_opt, _) in objects_q.iter() {
            if !obj.visible || !obj.selectable || !obj.kind.is_setup_only() {
                continue;
            }
            let hit_t = img_opt
                .and_then(|i| i.ray_intersect(ray_o, ray_d).map(|(t, _)| t))
                .or_else(|| im_opt.and_then(|m| m.ray_intersect(ray_o, ray_d).map(|(t, _)| t)));
            if let Some(t) = hit_t
                && best.is_none_or(|(bt, _)| t < bt)
            {
                best = Some((t, ent));
            }
        }
        if let Some((_, hit_ent)) = best {
            setup_wb.push_action(SetupAction::SelectForEdit(hit_ent));
        }
    }
}

fn pick_setup_gizmo_axis(
    camera: &Camera,
    cam_gtf: &GlobalTransform,
    cursor: Vec2,
    origin: Vec3,
    axis_len: f32,
) -> Option<GizmoAxis> {
    let o_s = camera.world_to_viewport(cam_gtf, origin).ok()?;
    if cursor.distance(o_s) <= 13.0 {
        return Some(GizmoAxis::Center);
    }
    let axes = [
        (GizmoAxis::X, origin + Vec3::X * axis_len),
        (GizmoAxis::Y, origin + Vec3::Y * axis_len),
        (GizmoAxis::Z, origin + Vec3::Z * axis_len),
    ];
    let mut best: Option<(f32, GizmoAxis)> = None;
    for (ax, tip) in axes {
        let Ok(t_s) = camera.world_to_viewport(cam_gtf, tip) else {
            continue;
        };
        let d = point_seg_dist_2d(cursor, o_s, t_s);
        if d <= 12.0 && best.is_none_or(|(bd, _)| d < bd) {
            best = Some((d, ax));
        }
    }
    best.map(|(_, ax)| ax)
}

fn point_seg_dist_2d(p: Vec2, a: Vec2, b: Vec2) -> f32 {
    let ab = b - a;
    let l2 = ab.length_squared();
    if l2 < 1e-6 {
        return p.distance(a);
    }
    let t = ((p - a).dot(ab) / l2).clamp(0.0, 1.0);
    p.distance(a + ab * t)
}

fn sketch_centroid(sk: &SketchData) -> Vec3 {
    if sk.points.is_empty() {
        return Vec3::ZERO;
    }
    let sum: Vec3 = sk.points.iter().map(|p| Vec3::from_array(*p)).sum();
    sum / sk.points.len() as f32
}

fn translate_sketch(sk: &mut SketchData, delta: Vec3) {
    if delta.length_squared() < 1e-10 {
        return;
    }
    for p in &mut sk.points {
        p[0] += delta.x;
        p[1] += delta.y;
        p[2] += delta.z;
    }
}

fn setup_world_per_pixel(camera: &Camera, cam_gtf: &GlobalTransform, point: Vec3) -> f32 {
    let h = camera
        .logical_viewport_size()
        .map(|v| v.y)
        .unwrap_or(900.0)
        .max(120.0);
    let depth = (point - cam_gtf.translation())
        .dot(*cam_gtf.forward())
        .abs()
        .max(0.02);
    let view_h = depth * (2.0 * std::f32::consts::FRAC_PI_8.tan());
    (view_h / h).max(1e-6)
}

/// Draws 3D Move/Rotate/Scale gizmos and 2-Point Calibration ruler in Setup Mode.
fn setup_draw_gizmos_system(
    mut gizmos: Gizmos,
    setup_wb: Res<SetupWorkbenchState>,
    camera_q: Query<(&Camera, &GlobalTransform), With<MainViewportCamera>>,
    objects_q: Query<(
        Entity,
        Option<&ReferenceImageData>,
        Option<&ImportedMeshData>,
        Option<&SketchData>,
    )>,
) {
    if setup_wb.workspace_mode != WORKSPACE_MODE_SETUP {
        return;
    }
    let Ok((camera, cam_gtf)) = camera_q.single() else { return };

    // 1. 2-Point Image Calibration glowing ruler & crosshairs
    if let Some(ref cal) = setup_wb.calibration {
        let col_a = Color::srgb(0.14, 0.92, 0.56);
        let col_b = Color::srgb(0.98, 0.62, 0.14);
        if let Some(a) = cal.point_a {
            let r = (setup_world_per_pixel(camera, cam_gtf, a) * 10.0).clamp(0.02, 1.0);
            gizmos.line(a - Vec3::X * r, a + Vec3::X * r, col_a);
            gizmos.line(a - Vec3::Y * r, a + Vec3::Y * r, col_a);
            gizmos.line(a - Vec3::Z * r, a + Vec3::Z * r, col_a);
            if let Some(b) = cal.point_b {
                let rb = (setup_world_per_pixel(camera, cam_gtf, b) * 10.0).clamp(0.02, 1.0);
                gizmos.line(b - Vec3::X * rb, b + Vec3::X * rb, col_b);
                gizmos.line(b - Vec3::Y * rb, b + Vec3::Y * rb, col_b);
                gizmos.line(b - Vec3::Z * rb, b + Vec3::Z * rb, col_b);
                gizmos.line(a, b, Color::srgb(0.18, 0.96, 0.88));
            }
        }
        return;
    }

    // 2. 3D XYZ Transform Gizmo on selected Setup object
    if setup_wb.active_tool == SetupToolKind::EditObject
        && let Some(sel_e) = setup_wb.selected_entity
        && let Ok((_, img_opt, im_opt, sk_opt)) = objects_q.get(sel_e)
    {
        let origin_opt = img_opt
            .map(|i| Vec3::from_array(i.position))
            .or_else(|| im_opt.map(|m| Vec3::from_array(m.position)))
            .or_else(|| sk_opt.map(sketch_centroid));
        if let Some(origin) = origin_opt {
            let wpp = setup_world_per_pixel(camera, cam_gtf, origin);
            let len = (wpp * 84.0).clamp(0.25, 12.0);
            let active_ax = setup_wb
                .gizmo_drag
                .as_ref()
                .map(|d| d.axis)
                .or(setup_wb.gizmo_hover);
            let col_for = |ax: GizmoAxis, base: Color| {
                if active_ax == Some(ax) {
                    Color::srgb(1.0, 0.94, 0.28)
                } else {
                    base
                }
            };
            gizmos.line(origin, origin + Vec3::X * len, col_for(GizmoAxis::X, Color::srgb(0.95, 0.25, 0.28)));
            gizmos.line(origin, origin + Vec3::Y * len, col_for(GizmoAxis::Y, Color::srgb(0.18, 0.86, 0.42)));
            gizmos.line(origin, origin + Vec3::Z * len, col_for(GizmoAxis::Z, Color::srgb(0.22, 0.56, 0.98)));

            // Mode indicator tip marks (box tips for Scale, ring arcs for Rotate)
            let tip_r = len * 0.11;
            match setup_wb.transform_mode {
                SetupTransformMode::Move => {
                    for (ax, dir, c) in [
                        (GizmoAxis::X, Vec3::X, Color::srgb(0.95, 0.25, 0.28)),
                        (GizmoAxis::Y, Vec3::Y, Color::srgb(0.18, 0.86, 0.42)),
                        (GizmoAxis::Z, Vec3::Z, Color::srgb(0.22, 0.56, 0.98)),
                    ] {
                        let tip = origin + dir * len;
                        let perp = if dir.z.abs() < 0.9 { dir.cross(Vec3::Z) } else { dir.cross(Vec3::X) };
                        let col = col_for(ax, c);
                        gizmos.line(tip, tip - dir * (tip_r * 1.6) + perp * (tip_r * 0.7), col);
                        gizmos.line(tip, tip - dir * (tip_r * 1.6) - perp * (tip_r * 0.7), col);
                    }
                }
                SetupTransformMode::Scale => {
                    for (ax, dir, c) in [
                        (GizmoAxis::X, Vec3::X, Color::srgb(0.95, 0.25, 0.28)),
                        (GizmoAxis::Y, Vec3::Y, Color::srgb(0.18, 0.86, 0.42)),
                        (GizmoAxis::Z, Vec3::Z, Color::srgb(0.22, 0.56, 0.98)),
                    ] {
                        let tip = origin + dir * len;
                        let col = col_for(ax, c);
                        gizmos.line(tip - Vec3::X * tip_r, tip + Vec3::X * tip_r, col);
                        gizmos.line(tip - Vec3::Y * tip_r, tip + Vec3::Y * tip_r, col);
                        gizmos.line(tip - Vec3::Z * tip_r, tip + Vec3::Z * tip_r, col);
                    }
                }
                SetupTransformMode::Rotate => {
                    let ring_r = len * 0.68;
                    for (ax, u, v, c) in [
                        (GizmoAxis::X, Vec3::Y, Vec3::Z, Color::srgb(0.95, 0.25, 0.28)),
                        (GizmoAxis::Y, Vec3::X, Vec3::Z, Color::srgb(0.18, 0.86, 0.42)),
                        (GizmoAxis::Z, Vec3::X, Vec3::Y, Color::srgb(0.22, 0.56, 0.98)),
                    ] {
                        let col = col_for(ax, c);
                        let segs = 28usize;
                        for k in 0..segs {
                            let a0 = std::f32::consts::TAU * (k as f32 / segs as f32);
                            let a1 = std::f32::consts::TAU * ((k + 1) as f32 / segs as f32);
                            let p0 = origin + (u * a0.cos() + v * a0.sin()) * ring_r;
                            let p1 = origin + (u * a1.cos() + v * a1.sin()) * ring_r;
                            gizmos.line(p0, p1, col);
                        }
                    }
                }
            }
        }
    }
}

// ============================================================================
// 4. UNIFIED SETUP MODE RIGHT PANEL (MATCHES SKETCH MODE EXACTLY)
// ============================================================================

/// Renders the Setup Mode Right Card matching Sketch Mode's exact clean vertical action list
/// when idle, hiding creation options when inside an active edit/calibration session, and
/// sharing the identical `22×22` right-caret collapse button.
pub fn render_setup_right_card(
    ctx: &egui::Context,
    right_rect: Rect,
    setup_wb: &mut SetupWorkbenchState,
    right_panel_open: &mut bool,
    img_q: &mut Query<(Entity, &mut ReferenceImageData)>,
    mesh_q: &mut Query<(Entity, &mut ImportedMeshData), Without<ReferenceImageData>>,
    setup_scene_items: &[(Entity, String, CadObjectKind, Vec3, usize)],
) {
    let pal = active_palette(ctx);
    let pad = metrics::CARD_RADIUS;
    let inner = Rect::from_min_max(
        pos2(right_rect.left() + pad, right_rect.top() + pad),
        pos2(right_rect.right() - pad, right_rect.bottom() - pad),
    );
    if inner.width() < 120.0 || inner.height() < 110.0 {
        return;
    }

    let in_session = setup_wb.is_active_session();
    let header_title = match setup_wb.active_tool {
        SetupToolKind::Idle => "Setup",
        SetupToolKind::CalibrateImage => "Calibrate Image",
        SetupToolKind::EditObject => {
            if let Some(sel) = setup_wb.selected_entity {
                if img_q.get(sel).is_ok() {
                    "Reference Image"
                } else if mesh_q.get(sel).is_ok() {
                    "Imported Mesh"
                } else {
                    "Transform Sketch"
                }
            } else {
                "Setup"
            }
        }
    };

    egui::Area::new(Id::new("shredder_setup_right_card"))
        .order(egui::Order::Middle)
        .fixed_pos(inner.min)
        .default_size(inner.size())
        .constrain_to(right_rect)
        .show(ctx, |ui| {
            let content_w = inner.width().max(110.0);
            ui.set_min_size(vec2(content_w, inner.height()));
            ui.set_max_size(vec2(content_w, inner.height()));
            ui.spacing_mut().item_spacing.y = 8.0;

            // Header with identical 22x22 caret collapse button
            ui.horizontal(|ui| {
                ui.set_width(content_w);
                ui.label(
                    egui::RichText::new(header_title)
                        .font(text_font(15.0))
                        .strong()
                        .color(pal.text_primary),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if render_shared_collapse_caret(ui, "Collapse Panel") {
                        *right_panel_open = false;
                    }
                });
            });
            shredder_divider(ui);

            let footer_reserve = if in_session { 52.0 } else { 0.0 };
            let scroll_h = (ui.available_height() - footer_reserve).max(80.0);

            egui::ScrollArea::vertical()
                .id_salt("shredder_setup_right_scroll")
                .auto_shrink([false, false])
                .max_height(scroll_h)
                .show(ui, |ui| {
                    if !in_session {
                        // ---- IDLE SETUP MENU (Matches Sketch Mode Create New) ----
                        ui.label(
                            egui::RichText::new("IMPORT")
                                .font(text_font(10.0))
                                .color(pal.text_muted),
                        );
                        if render_unified_action_row(
                            ui,
                            content_w,
                            "setup_import_img_svg",
                            icons::IMAGE,
                            "Import Image / SVG",
                            icons::PLUS,
                        )
                        .on_hover_text(
                            "Import PNG/JPEG reference canvas (with calibration) or SVG as Fit-Point Bezier Sketch",
                        )
                        .clicked()
                        {
                            setup_wb.push_action(SetupAction::ImportImageOrSvg);
                        }

                        if render_unified_action_row(
                            ui,
                            content_w,
                            "setup_import_mesh",
                            icons::POLYGON,
                            "Import Mesh",
                            icons::PLUS,
                        )
                        .on_hover_text("Import OBJ, GLTF, or GLB 3D mesh with full PBR textures")
                        .clicked()
                        {
                            setup_wb.push_action(SetupAction::ImportMesh);
                        }

                        if render_unified_action_row(
                            ui,
                            content_w,
                            "setup_import_step",
                            icons::SQUARES_FOUR,
                            "Import STEP",
                            icons::PLUS,
                        )
                        .on_hover_text("Import STEP (.step / .stp) as exploded independent surfaces")
                        .clicked()
                        {
                            setup_wb.push_action(SetupAction::ImportStep);
                        }

                        ui.add_space(4.0);
                        shredder_divider(ui);
                        ui.add_space(2.0);
                        ui.label(
                            egui::RichText::new("EXPORT")
                                .font(text_font(10.0))
                                .color(pal.text_muted),
                        );

                        if render_unified_action_row(
                            ui,
                            content_w,
                            "setup_export_model",
                            icons::EXPORT,
                            "Export Mesh / STEP",
                            icons::CARET_RIGHT,
                        )
                        .on_hover_text("Export as OBJ+MTL, STL, GLB, GLTF with textures, or STEP AP214")
                        .clicked()
                        {
                            setup_wb.export_is_mesh_tab = true;
                            setup_wb.push_action(SetupAction::OpenExportModal);
                        }

                        // List existing Setup reference items for 1-click edit access
                        let ref_items: Vec<&(Entity, String, CadObjectKind, Vec3, usize)> =
                            setup_scene_items
                                .iter()
                                .filter(|(_, _, kind, _, _)| kind.is_setup_only())
                                .collect();
                        if !ref_items.is_empty() {
                            ui.add_space(4.0);
                            shredder_divider(ui);
                            ui.add_space(2.0);
                            ui.label(
                                egui::RichText::new("SCENE REFERENCES")
                                    .font(text_font(10.0))
                                    .color(pal.text_muted),
                            );
                            for &&(ent, ref name, kind, _, _) in &ref_items {
                                let row_id = format!("setup_edit_item_{}", ent.to_bits());
                                if render_unified_action_row(
                                    ui,
                                    content_w,
                                    &row_id,
                                    kind.icon(),
                                    name,
                                    icons::CARET_RIGHT,
                                )
                                .on_hover_text("Click to Move, Rotate, Scale, or Calibrate in Setup Mode")
                                .clicked()
                                {
                                    setup_wb.push_action(SetupAction::SelectForEdit(ent));
                                }
                            }
                        }
                        ui.add_space(4.0);
                        ui.label(
                            egui::RichText::new(
                                "Click any reference image or imported mesh in the viewport to Move, Rotate, Scale, or Calibrate. Reference items stay visible in all modes and are editable only in Setup Mode.",
                            )
                            .font(text_font(10.0))
                            .color(pal.text_subtle),
                        );
                    } else if setup_wb.active_tool == SetupToolKind::CalibrateImage {
                        // ---- 2-POINT IMAGE CALIBRATION SESSION ----
                        if let Some(ref mut cal) = setup_wb.calibration {
                            let step_msg = if cal.point_a.is_none() {
                                "Step 1: Click Point A on the reference image in the viewport."
                            } else if cal.point_b.is_none() {
                                "Step 2: Click Point B on the reference image."
                            } else {
                                "Points picked! Enter the real-world distance between A and B, then click Apply."
                            };
                            ui.label(
                                egui::RichText::new(step_msg)
                                    .font(text_font(11.0))
                                    .color(pal.text_primary),
                            );
                            ui.add_space(4.0);
                            if let Some(cur_d) = cal.measured_distance() {
                                ui.label(
                                    egui::RichText::new(format!("Current Span: {:.4} m", cur_d))
                                        .font(text_font(10.5))
                                        .color(pal.accent_primary),
                                );
                            }
                            ui.add_space(4.0);
                            let mut dist_mm = cal.target_distance_m * 1000.0;
                            if ShredderNumberField::new(&mut dist_mm)
                                .prefix("Real Distance")
                                .unit("mm")
                                .range(0.1, 100_000.0)
                                .speed(1.0)
                                .decimals(2)
                                .height(28.0)
                                .show(ui)
                                .changed()
                            {
                                cal.target_distance_m = (dist_mm / 1000.0).max(0.0001);
                            }
                        }
                    } else if let Some(sel_e) = setup_wb.selected_entity {
                        // ---- FOCUSED TRANSFORM & CALIBRATION INSPECTOR ----
                        let mut mode_idx = match setup_wb.transform_mode {
                            SetupTransformMode::Move => 0,
                            SetupTransformMode::Rotate => 1,
                            SetupTransformMode::Scale => 2,
                        };
                        let mode_opts = ["Move (G)", "Rotate (R)", "Scale (S)"];
                        if ShredderSegmentedControl::new(&mut mode_idx, &mode_opts)
                            .show(ui)
                            .changed()
                        {
                            setup_wb.transform_mode = SetupTransformMode::ALL[mode_idx.min(2)];
                        }
                        ui.add_space(4.0);

                        let sel_name = setup_scene_items
                            .iter()
                            .find(|(e, ..)| *e == sel_e)
                            .map(|(_, n, ..)| n.as_str())
                            .unwrap_or("Setup Item");

                        if let Ok((_, mut img)) = img_q.get_mut(sel_e) {
                            ui.label(
                                egui::RichText::new(format!(
                                    "{sel_name} · {}×{} px",
                                    img.pixel_width, img.pixel_height
                                ))
                                .font(text_font(10.5))
                                .color(pal.text_muted),
                            );
                            ui.add_space(4.0);

                            // Quick Alignment Presets (XY / XZ / YZ)
                            ui.label(
                                egui::RichText::new("CANVAS PLANE")
                                    .font(text_font(9.5))
                                    .color(pal.text_muted),
                            );
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                if ShredderPillButton::new("XY (Top)")
                                    .accent(ShredderAccent::Blue)
                                    .height(26.0)
                                    .show(ui)
                                    .clicked()
                                {
                                    img.rotation_deg = [0.0, 0.0, 0.0];
                                }
                                if ShredderPillButton::new("XZ (Front)")
                                    .accent(ShredderAccent::Blue)
                                    .height(26.0)
                                    .show(ui)
                                    .clicked()
                                {
                                    img.rotation_deg = [90.0, 0.0, 0.0];
                                }
                                if ShredderPillButton::new("YZ (Side)")
                                    .accent(ShredderAccent::Blue)
                                    .height(26.0)
                                    .show(ui)
                                    .clicked()
                                {
                                    img.rotation_deg = [90.0, 0.0, 90.0];
                                }
                            });
                            ui.add_space(4.0);

                            // CALIBRATION SECTION (Both 2-Point Calibrate & Direct Width/Height)
                            shredder_divider(ui);
                            ui.label(
                                egui::RichText::new("CALIBRATION")
                                    .font(text_font(9.5))
                                    .color(pal.text_muted),
                            );
                            if ShredderPillButton::new("2-Point Calibrate")
                                .icon(icons::RULER)
                                .accent(ShredderAccent::Magenta)
                                .height(30.0)
                                .show(ui)
                                .on_hover_text("Click 2 points on the image & enter real physical distance")
                                .clicked()
                            {
                                setup_wb.push_action(SetupAction::StartCalibration(sel_e));
                            }
                            ui.add_space(4.0);

                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new("Lock Aspect Ratio")
                                        .font(text_font(10.5))
                                        .color(pal.text_primary),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ShredderSwitch::new(&mut img.lock_aspect).size(24.0).show(ui);
                                });
                            });
                            let mut w_mm = img.effective_width() * 1000.0;
                            if ShredderNumberField::new(&mut w_mm)
                                .prefix("Width")
                                .unit("mm")
                                .range(1.0, 500_000.0)
                                .speed(2.0)
                                .decimals(1)
                                .height(26.0)
                                .show(ui)
                                .changed()
                            {
                                let new_w = (w_mm / 1000.0) / img.scale.max(0.01);
                                let asp = img.aspect().max(0.05);
                                img.width_m = new_w.max(0.005);
                                if img.lock_aspect {
                                    img.height_m = (img.width_m / asp).max(0.005);
                                }
                                img.dirty_mesh = true;
                            }
                            let mut h_mm = img.effective_height() * 1000.0;
                            if ShredderNumberField::new(&mut h_mm)
                                .prefix("Height")
                                .unit("mm")
                                .range(1.0, 500_000.0)
                                .speed(2.0)
                                .decimals(1)
                                .height(26.0)
                                .show(ui)
                                .changed()
                            {
                                let new_h = (h_mm / 1000.0) / img.scale.max(0.01);
                                let asp = img.aspect().max(0.05);
                                img.height_m = new_h.max(0.005);
                                if img.lock_aspect {
                                    img.width_m = (img.height_m * asp).max(0.005);
                                }
                                img.dirty_mesh = true;
                            }

                            let mut op_pct = img.opacity * 100.0;
                            if ShredderNumberField::new(&mut op_pct)
                                .prefix("Opacity")
                                .unit("%")
                                .range(5.0, 100.0)
                                .speed(1.0)
                                .decimals(0)
                                .height(26.0)
                                .show(ui)
                                .changed()
                            {
                                img.opacity = (op_pct / 100.0).clamp(0.05, 1.0);
                                img.dirty_mat = true;
                            }

                            shredder_divider(ui);
                            let img_ref: &mut ReferenceImageData = &mut img;
                            render_xyz_transform_fields(
                                ui,
                                &mut img_ref.position,
                                &mut img_ref.rotation_deg,
                            );
                            if ShredderNumberField::new(&mut img.scale)
                                .prefix("Scale")
                                .unit("x")
                                .range(0.01, 200.0)
                                .speed(0.01)
                                .decimals(3)
                                .height(26.0)
                                .show(ui)
                                .changed()
                            {
                                img.scale = img.scale.clamp(0.01, 200.0);
                            }
                        } else if let Ok((_, mut im)) = mesh_q.get_mut(sel_e) {
                            ui.label(
                                egui::RichText::new(format!(
                                    "{sel_name} ({}) · {} part(s)",
                                    im.payload.source_format,
                                    im.payload.primitives.len()
                                ))
                                .font(text_font(10.5))
                                .color(pal.text_muted),
                            );
                            ui.add_space(4.0);
                            let im_ref: &mut ImportedMeshData = &mut im;
                            render_xyz_transform_fields(
                                ui,
                                &mut im_ref.position,
                                &mut im_ref.rotation_deg,
                            );
                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new("Uniform Scale")
                                        .font(text_font(10.5))
                                        .color(pal.text_primary),
                                );
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ShredderSwitch::new(&mut im.uniform_scale)
                                        .size(24.0)
                                        .show(ui);
                                });
                            });
                            if im.uniform_scale {
                                let mut s = im.scale[0];
                                if ShredderNumberField::new(&mut s)
                                    .prefix("Scale")
                                    .unit("x")
                                    .range(0.001, 500.0)
                                    .speed(0.01)
                                    .decimals(3)
                                    .height(26.0)
                                    .show(ui)
                                    .changed()
                                {
                                    im.scale = [s, s, s];
                                }
                            } else {
                                for (idx, lbl) in [(0, "Scale X"), (1, "Scale Y"), (2, "Scale Z")] {
                                    ShredderNumberField::new(&mut im.scale[idx])
                                        .prefix(lbl)
                                        .unit("x")
                                        .range(0.001, 500.0)
                                        .speed(0.01)
                                        .decimals(3)
                                        .height(24.0)
                                        .show(ui);
                                }
                            }
                        } else if let Some(&(_, _, CadObjectKind::Sketch, c, seg_count)) =
                            setup_scene_items.iter().find(|(e, ..)| *e == sel_e)
                        {
                            ui.label(
                                egui::RichText::new(format!(
                                    "{sel_name} · {seg_count} fit-point curve(s)"
                                ))
                                .font(text_font(10.5))
                                .color(pal.text_muted),
                            );
                            ui.add_space(4.0);
                            let mut pos = c.to_array();
                            let mut moved = false;
                            for (idx, lbl) in [(0, "Move X"), (1, "Move Y"), (2, "Move Z")] {
                                if ShredderNumberField::new(&mut pos[idx])
                                    .prefix(lbl)
                                    .unit("m")
                                    .range(-500.0, 500.0)
                                    .speed(0.02)
                                    .decimals(3)
                                    .height(24.0)
                                    .show(ui)
                                    .changed()
                                {
                                    moved = true;
                                }
                            }
                            if moved {
                                setup_wb.push_action(SetupAction::TransformSketch {
                                    entity: sel_e,
                                    delta: Vec3::from_array(pos) - c,
                                    scale_factor: 1.0,
                                    rotate_z_rad: 0.0,
                                });
                            }
                            ui.add_space(4.0);
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                if ShredderPillButton::new("Scale ×0.5")
                                    .accent(ShredderAccent::Blue)
                                    .height(26.0)
                                    .show(ui)
                                    .clicked()
                                {
                                    setup_wb.push_action(SetupAction::TransformSketch {
                                        entity: sel_e,
                                        delta: Vec3::ZERO,
                                        scale_factor: 0.5,
                                        rotate_z_rad: 0.0,
                                    });
                                }
                                if ShredderPillButton::new("Scale ×2")
                                    .accent(ShredderAccent::Blue)
                                    .height(26.0)
                                    .show(ui)
                                    .clicked()
                                {
                                    setup_wb.push_action(SetupAction::TransformSketch {
                                        entity: sel_e,
                                        delta: Vec3::ZERO,
                                        scale_factor: 2.0,
                                        rotate_z_rad: 0.0,
                                    });
                                }
                                if ShredderPillButton::new("Rot +90°")
                                    .accent(ShredderAccent::Blue)
                                    .height(26.0)
                                    .show(ui)
                                    .clicked()
                                {
                                    setup_wb.push_action(SetupAction::TransformSketch {
                                        entity: sel_e,
                                        delta: Vec3::ZERO,
                                        scale_factor: 1.0,
                                        rotate_z_rad: 90.0_f32.to_radians(),
                                    });
                                }
                            });
                        }
                    }
                });

            // ---- PINNED BOTTOM FOOTER WHEN ACTIVE ----
            if in_session {
                shredder_divider(ui);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if setup_wb.active_tool == SetupToolKind::CalibrateImage {
                        let ready = setup_wb
                            .calibration
                            .as_ref()
                            .and_then(|c| c.measured_distance())
                            .is_some();
                        if ShredderPillButton::new("Apply")
                            .icon(icons::CHECK)
                            .accent(ShredderAccent::Green)
                            .height(32.0)
                            .enabled(ready)
                            .selected(ready)
                            .show(ui)
                            .clicked()
                        {
                            setup_wb.push_action(SetupAction::ApplyCalibration);
                        }
                        if ShredderPillButton::new("Cancel")
                            .icon(icons::X)
                            .accent(ShredderAccent::Red)
                            .height(32.0)
                            .show(ui)
                            .clicked()
                        {
                            setup_wb.push_action(SetupAction::CancelCalibration);
                        }
                    } else if ShredderPillButton::new("Done")
                        .icon(icons::CHECK)
                        .accent(ShredderAccent::Green)
                        .height(32.0)
                        .selected(true)
                        .show(ui)
                        .on_hover_text("Finish editing & return to Setup menu (Esc)")
                        .clicked()
                    {
                        setup_wb.push_action(SetupAction::ExitActiveSession);
                    }
                });
            }
        });
}

fn render_xyz_transform_fields(
    ui: &mut egui::Ui,
    pos: &mut [f32; 3],
    rot_deg: &mut [f32; 3],
) {
    let pal = active_palette(ui.ctx());
    ui.label(
        egui::RichText::new("TRANSFORM")
            .font(text_font(9.5))
            .color(pal.text_muted),
    );
    for (idx, lbl) in [(0, "Pos X"), (1, "Pos Y"), (2, "Pos Z")] {
        ShredderNumberField::new(&mut pos[idx])
            .prefix(lbl)
            .unit("m")
            .range(-500.0, 500.0)
            .speed(0.02)
            .decimals(3)
            .height(24.0)
            .show(ui);
    }
    ui.add_space(2.0);
    for (idx, lbl) in [(0, "Rot X"), (1, "Rot Y"), (2, "Rot Z")] {
        ShredderNumberField::new(&mut rot_deg[idx])
            .prefix(lbl)
            .unit("°")
            .range(-360.0, 360.0)
            .speed(0.5)
            .decimals(1)
            .height(24.0)
            .show(ui);
    }
}

fn scale_sketch_around(sk: &mut SketchData, center: Vec3, factor: f32) {
    for p in &mut sk.points {
        let v = Vec3::from_array(*p);
        *p = (center + (v - center) * factor).to_array();
    }
    for seg in &mut sk.segments {
        for h in &mut seg.handles {
            h.in_offset = (Vec3::from_array(h.in_offset) * factor).to_array();
            h.out_offset = (Vec3::from_array(h.out_offset) * factor).to_array();
        }
    }
}

fn rotate_sketch_z_around(sk: &mut SketchData, center: Vec3, rad: f32) {
    let q = Quat::from_rotation_z(rad);
    for p in &mut sk.points {
        let v = Vec3::from_array(*p);
        *p = (center + q * (v - center)).to_array();
    }
    for seg in &mut sk.segments {
        for h in &mut seg.handles {
            h.in_offset = (q * Vec3::from_array(h.in_offset)).to_array();
            h.out_offset = (q * Vec3::from_array(h.out_offset)).to_array();
        }
    }
}
