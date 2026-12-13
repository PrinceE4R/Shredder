use std::sync::Arc;

use bevy::{
    camera::visibility::NoFrustumCulling,
    mesh::Mesh,
    prelude::*,
    window::RequestRedraw,
};
use bevy_egui::{
    EguiContexts,
    egui::{self, Pos2, Rect, pos2},
};

use crate::{
    cad_plane::{DatumPlaneData, PlaneReference, rotation_from_normal_hint},
    cad_sketch::{
        BezierHandleMode, ConstraintAnchor, ConstraintAxisRef, ConstraintChannel,
        CurvePrimitiveKind, DistanceAxisFilter, EdgeFixTarget, EdgeTargetRef, EvaluatedCurveEntry,
        ExternalEdgeRef, HandleTarget, OffsetCornerStyle, PointConstraintStatus, SketchConstraint,
        SketchConstraintKind, SketchData, SketchPlaneSupport, SketchSolverDiagnostics,
        WorkplaneKind, evaluate_nurbs_knot_points, resolved_handles_for_curve,
    },
    cad_surface::CadSurfaceData,
    constraint_solver::analyze_sketch_dof,
    materials::{CadMatUniform, CadSurfaceMaterial},
    project_file::{
        SerializedDatumPlane, SerializedHistoryNode, SerializedHistoryTree, SerializedSketch,
        SerializedSurface, material_from_key,
    },
    scene_objects::{
        CadObjectAction, CadObjectActionQueue, CadObjectKind, CadObjectOverlays,
        CadObjectSequence, CadSceneObject, DEFAULT_EDGE_WIDTH_PX, DEFAULT_VERTEX_RADIUS_PX,
    },
    ui::{ShredderAccent, ShredderPalette, ShredderThemeState, lerp_color},
    viewport::{
        CadGeometry, CadSharedPrimitives, CadTopology, MainViewportCamera, OverlaySyncCacheReset,
        SketchDraftGizmoGroup, ViewportCameraState, ViewportDisplayState, ViewportDragSession,
        ViewportInputGate, color32_to_srgba, effective_view_modes, make_unique_copy_name,
        ray_triangle_intersect, spawn_cad_object, spawn_cad_overlays, visible_grid_step_for_scale,
        world_per_pixel_at,
    },
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BottomToolMode {
    #[default]
    Select,
    Sketch,
    Plane,
}

/// Dynamic 3D drawing plane passing through the last sketch vertex in Free 3D mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Free3dPlane {
    #[default]
    XY,
    YZ,
    XZ,
}

impl Free3dPlane {
    pub const ALL: [Self; 3] = [Self::XY, Self::YZ, Self::XZ];

    pub fn next(self) -> Self {
        match self {
            Self::XY => Self::YZ,
            Self::YZ => Self::XZ,
            Self::XZ => Self::XY,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::XY => "XY",
            Self::YZ => "YZ",
            Self::XZ => "XZ",
        }
    }

    /// Returns `(u_axis, v_axis, normal)` unit basis vectors in world coordinates.
    pub fn axes(self) -> (Vec3, Vec3, Vec3) {
        match self {
            Self::XY => (Vec3::X, Vec3::Y, Vec3::Z),
            Self::YZ => (Vec3::Y, Vec3::Z, Vec3::X),
            Self::XZ => (Vec3::X, Vec3::Z, Vec3::Y),
        }
    }

    pub fn u_axis_dir(self) -> AxisDir {
        match self {
            Self::XY => AxisDir::X,
            Self::YZ => AxisDir::Y,
            Self::XZ => AxisDir::X,
        }
    }

    pub fn v_axis_dir(self) -> AxisDir {
        match self {
            Self::XY => AxisDir::Y,
            Self::YZ => AxisDir::Z,
            Self::XZ => AxisDir::Z,
        }
    }

    pub fn accent(self) -> ShredderAccent {
        match self {
            Self::XY => ShredderAccent::Blue,
            Self::YZ => ShredderAccent::Red,
            Self::XZ => ShredderAccent::Green,
        }
    }

    pub fn color(self) -> Color {
        match self {
            Self::XY => Color::srgb(0.24, 0.56, 0.98),
            Self::YZ => Color::srgb(0.95, 0.30, 0.34),
            Self::XZ => Color::srgb(0.18, 0.82, 0.45),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DrawToolKind {
    Points,
    #[default]
    Polyline,
    TangentArc,
    CircleEllipse,
    Polygon,
    Fillet,
    Chamfer,
    Split,
}

impl DrawToolKind {
    pub const ALL: &'static [Self] = &[
        Self::Points,
        Self::Polyline,
        Self::TangentArc,
        Self::CircleEllipse,
        Self::Polygon,
        Self::Fillet,
        Self::Chamfer,
        Self::Split,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Points => "Points",
            Self::Polyline => "Curviline",
            Self::TangentArc => "Tangent Arc",
            Self::CircleEllipse => "Circle / Ellipse",
            Self::Polygon => "Polygon",
            Self::Fillet => "Fillet",
            Self::Chamfer => "Chamfer",
            Self::Split => "Split",
        }
    }
}

/// Live hover preview for the interactive viewport Split Knife tool.
#[derive(Clone, Copy, Debug)]
pub struct SplitCutPreview {
    pub host: EdgeTargetRef,
    pub t: f32,
    pub world_pos: Vec3,
    pub tangent: Vec3,
    pub screen_pos: Pos2,
    pub arc_pos: f32,
    pub total_len: f32,
    pub snapped_mid: bool,
}

#[derive(Clone, Copy, Debug)]
pub enum DrawShapeStage {
    /// Stage 1: Midpoint/center is placed; user picks Point 1 (`P1`) defining Radius 1 (`C -> P1`).
    CircleRadius1 {
        center: Vec3,
        plane_normal: Vec3,
    },
    /// Stage 2: Midpoint (`C`) and Point 1 (`P1`) are placed; user picks Point 2 (`P2`) perpendicular
    /// to `C -> P1` anywhere in 3D (equal distance = Circle, unequal = Ellipse).
    CircleRadius2 {
        center: Vec3,
        p1: Vec3,
        plane_normal: Vec3,
    },
    PolygonRadius {
        center: Vec3,
        plane_normal: Vec3,
        sides: usize,
    },
    Arc3PtEnd {
        start: Vec3,
        start_idx: Option<usize>,
        plane_normal: Vec3,
    },
    Arc3PtBulge {
        start: Vec3,
        start_idx: Option<usize>,
        end: Vec3,
        plane_normal: Vec3,
    },
    TangentArcEnd {
        start: Vec3,
        start_idx: Option<usize>,
        tangent: Vec3,
        plane_normal: Vec3,
    },
}

/// Live 3D corner hover preview for interactive Fillet & Chamfer tools.
#[derive(Clone, Debug)]
pub struct CornerPreview {
    pub segment_id: u64,
    pub corner_slot: usize,
    pub corner_pos: Vec3,
    pub trim_a: Vec3,
    pub trim_b: Vec3,
    pub arc_mid: Option<Vec3>,
    pub arc_samples: Vec<Vec3>,
    pub effective_value: f32,
    pub is_fillet: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SketchSubtool {
    #[default]
    Draw,
    Select,
    Ruler,
    Text,
}

/// Interactive Sketch Text session: converts user text in any installed OS font
/// (with adjustable size, letter spacing, and line height) into SVG and then
/// native fit-point cubic Bezier curves directly inside the active sketch.
#[derive(Clone, Debug)]
pub struct SketchTextSession {
    pub text: String,
    pub font_search: String,
    pub selected_font_idx: usize,
    pub font_size: f32,
    pub letter_spacing: f32,
    pub line_height: f32,
    pub offset_uv: [f32; 2],
    pub fonts_loaded: bool,
    pub fonts: Vec<crate::cad_io::SystemFontEntry>,
    pub cached_sig: u64,
    pub preview_polylines: Vec<Vec<Vec3>>,
    pub last_svg: String,
    pub last_subpath_count: usize,
    pub pending_commit: bool,
}

impl Default for SketchTextSession {
    fn default() -> Self {
        Self {
            text: "SHREDDER".to_owned(),
            font_search: String::new(),
            selected_font_idx: 0,
            font_size: 1.0,
            letter_spacing: 0.0,
            line_height: 1.25,
            offset_uv: [0.0, 0.0],
            fonts_loaded: false,
            fonts: Vec::new(),
            cached_sig: 0,
            preview_polylines: Vec::new(),
            last_svg: String::new(),
            last_subpath_count: 0,
            pending_commit: false,
        }
    }
}

/// SolidWorks-style Wrap-Project session: smoothly wraps an entire Datum Plane
/// and all sketches hosted on it onto a target CAD surface with an inward/outward normal offset.
#[derive(Clone, Debug)]
pub struct WrapProjectSession {
    pub active: bool,
    pub source_plane_entity: Option<Entity>,
    pub source_plane_name: String,
    pub target_surface_entity: Option<Entity>,
    pub target_surface_name: String,
    pub offset: f32,
    pub hosted_sketch_count: usize,
    pub preview: crate::cad_io::WrappedDatumPreview,
    pub preview_dirty: bool,
    pub pending_confirm: bool,
    pub pending_cancel: bool,
}

impl Default for WrapProjectSession {
    fn default() -> Self {
        Self {
            active: false,
            source_plane_entity: None,
            source_plane_name: String::new(),
            target_surface_entity: None,
            target_surface_name: String::new(),
            offset: 0.0,
            hosted_sketch_count: 0,
            preview: crate::cad_io::WrappedDatumPreview::default(),
            preview_dirty: true,
            pending_confirm: false,
            pending_cancel: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AxisDir {
    X,
    Y,
    Z,
}

impl AxisDir {
    pub fn unit(self) -> Vec3 {
        match self {
            Self::X => Vec3::X,
            Self::Y => Vec3::Y,
            Self::Z => Vec3::Z,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::X => "X",
            Self::Y => "Y",
            Self::Z => "Z",
        }
    }

    pub fn color(self) -> Color {
        match self {
            Self::X => Color::srgb(0.84, 0.20, 0.22),
            Self::Y => Color::srgb(0.12, 0.68, 0.34),
            Self::Z => Color::srgb(0.14, 0.48, 0.90),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AxisConstraint {
    Free,
    Axis(AxisDir),
    PlanePerp(AxisDir),
}

impl AxisConstraint {
    pub fn label(self) -> &'static str {
        match self {
            Self::Free => "Free",
            Self::Axis(AxisDir::X) => "X Axis",
            Self::Axis(AxisDir::Y) => "Y Axis",
            Self::Axis(AxisDir::Z) => "Z Axis",
            Self::PlanePerp(AxisDir::X) => "YZ Plane",
            Self::PlanePerp(AxisDir::Y) => "XZ Plane",
            Self::PlanePerp(AxisDir::Z) => "XY Plane",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GizmoAxis {
    X,
    Y,
    Z,
    Center,
}

impl GizmoAxis {
    pub fn to_axis_dir(self) -> Option<AxisDir> {
        match self {
            Self::X => Some(AxisDir::X),
            Self::Y => Some(AxisDir::Y),
            Self::Z => Some(AxisDir::Z),
            Self::Center => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransformOpKind {
    Grab,
    Scale,
    Rotate,
}

impl TransformOpKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Grab => "Move (G)",
            Self::Scale => "Scale (S)",
            Self::Rotate => "Rotate (R)",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnapKind {
    Vertex,
    MeshVertex,
    Midpoint,
    Intersect,
    Grid,
    Edge,
    Surface,
    Axis(AxisDir),
    Plane,
}

impl SnapKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Vertex => "Vertex",
            Self::MeshVertex => "Mesh Vertex",
            Self::Midpoint => "Midpoint",
            Self::Intersect => "Intersect",
            Self::Grid => "Grid",
            Self::Edge => "Edge",
            Self::Surface => "Surface",
            Self::Axis(AxisDir::X) => "X Axis",
            Self::Axis(AxisDir::Y) => "Y Axis",
            Self::Axis(AxisDir::Z) => "Z Axis",
            Self::Plane => "Plane",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SnapMasks {
    pub vertex: bool,
    pub mesh_vertex: bool,
    pub midpoint: bool,
    pub intersect: bool,
    pub edge: bool,
    pub surface: bool,
    pub grid: bool,
    pub axes: bool,
}

impl Default for SnapMasks {
    fn default() -> Self {
        Self {
            vertex: true,
            mesh_vertex: false,
            midpoint: true,
            intersect: true,
            edge: true,
            surface: true,
            grid: false,
            axes: true,
        }
    }
}

impl SnapMasks {
    pub fn any_active(self) -> bool {
        self.vertex
            || self.mesh_vertex
            || self.midpoint
            || self.intersect
            || self.edge
            || self.surface
            || self.grid
            || self.axes
    }
}

#[derive(Clone, Copy, Debug)]
pub struct SnapHit {
    pub kind: SnapKind,
    pub world_pos: Vec3,
    pub screen_pos: Pos2,
    pub is_origin: bool,
    pub source_pos: Option<Vec3>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SelectedBezierHandle {
    pub target: HandleTarget,
    pub point_idx: usize,
    pub is_out: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SketchSelectionFocus {
    #[default]
    None,
    Points,
    Handle,
    Group(u64),
    Chain(u64),
    Split(u64),
    SplitPiece { split_id: u64, piece_idx: usize },
    Trim(u64),
    Blend(u64),
    Constraint(u64),
}

#[derive(Clone, Debug, PartialEq)]
pub struct ExternalEdgePick {
    pub sketch_entity: Entity,
    pub ext_ref: ExternalEdgeRef,
    pub t_param: f32,
    pub world_anchor: Vec3,
}

#[derive(Clone, Debug)]
pub struct SketchDraftSession {
    pub editing_entity: Option<Entity>,
    pub name: String,
    pub data: SketchData,
    pub selected_points: Vec<usize>,
    /// Ordered selected anchors (`Point(idx)`, `WorldOrigin`, `PlaneOrigin`) used by Ruler constraints.
    pub selected_anchors: Vec<ConstraintAnchor>,
    /// Selected edges/curves/axes/gridlines for FreeCAD geometric constraints (`Edge Fix`, `Tangent`, `Parallel`, `Perp`, `Symmetry`, `Equal`).
    pub selected_edge_targets: Vec<EdgeFixTarget>,
    pub last_active_point: Option<usize>,
    pub selected_handle: Option<SelectedBezierHandle>,
    pub selected_group_ids: Vec<u64>,
    pub selected_chain_ids: Vec<u64>,
    pub selected_split_pieces: Vec<(u64, usize)>,
    pub selected_constraint_id: Option<u64>,
    pub selected_constraint_ids: Vec<u64>,
    pub last_clicked_tree_item: Option<String>,
    pub last_clicked_constraint_id: Option<u64>,
    /// Active eyedropper state in Constraint Settings linking `(constraint_id, channel)` to another dimension.
    pub picking_constraint_driver: Option<(u64, ConstraintChannel)>,
    /// Selected curve/endpoint picks residing on *other* visible sketches (for cross-sketch Blend).
    pub selected_external_blends: Vec<ExternalEdgePick>,
    pub selection_focus: SketchSelectionFocus,
    pub active_draw_group: Option<u64>,
    pub active_draw_chain: Option<u64>,
    pub active_draw_start: Option<usize>,
    pub draw_tool: DrawToolKind,
    pub regular_polygon: bool,
    pub polygon_sides: usize,
    pub draw_shape_stage: Option<DrawShapeStage>,
    /// Live resolved `(p2_world, snapped_equal_circle)` during `DrawShapeStage::CircleRadius2`.
    pub live_circle_p2_preview: Option<(Vec3, bool)>,
    pub offset_distance: f32,
    pub offset_corner_style: OffsetCornerStyle,
    pub offset_thickness: bool,
    pub mirror_plane_idx: usize,
    pub mirror_dependent: bool,
    pub array_linear_count: i32,
    pub array_linear_step: [f32; 3],
    pub array_polar_count: i32,
    pub array_polar_angle_deg: f32,
    pub array_polar_axis_idx: usize,
    pub array_polar_center: [f32; 3],
    pub last_view_normal: Vec3,
    pub active_workplane: WorkplaneKind,
    pub pending_distance_axis: AxisDir,
    /// When true, the 2-point Distance tool creates a Direct Euclidean distance (instead of single-axis projection).
    pub pending_distance_direct: bool,
    pub show_all_workplane_constraints: bool,
    pub subtool: SketchSubtool,
    pub panel_tab: SketchPanelTab,
    pub snap_section_open: bool,
    pub eyedropper_active: bool,
    /// Dynamic 3D sketch triad plane (`XY`/`YZ`/`XZ`, cycled with `Tab`) when in Free 3D mode.
    pub free_3d_plane: Free3dPlane,
    /// Single-axis lock (`X`/`Y`/`Z` keys) active during a 3D draw stroke.
    pub draw_axis_lock: Option<AxisDir>,
    /// Subtle auto-ortho inferred axis direction while moving near a triad axis.
    pub draw_ortho_inferred: Option<AxisDir>,
    /// Live keyboard numeric buffer while drawing (e.g. `"2.5"` or `"4, 30"`).
    pub draw_numeric_buf: String,
    /// Set by `Enter` when `draw_numeric_buf` is non-empty to commit the exact preview point.
    pub pending_numeric_commit: bool,
    /// Radius for interactive 3D Fillet tool.
    pub fillet_radius: f32,
    /// Symmetric trim distance for interactive 3D Chamfer tool.
    pub chamfer_distance: f32,
    /// Live hovered polyline corner preview for Fillet / Chamfer.
    pub hovered_corner: Option<CornerPreview>,
    /// FreeCAD-style automatic geometric constraint inference (`H`, `V`, `⊥`, `⊙`, `EF`) while drawing.
    pub auto_constraints: bool,
    /// Currently inferred live auto-constraint hint shown on cursor HUD and committed on click.
    pub live_auto_constraint: Option<AutoConstraintHint>,
    /// Show FreeCAD-style local `(U, V)` grid on active Datum/Work Plane (off by default; grid snapping activates only when visible).
    pub plane_grid_visible: bool,
    /// Last synced adaptive viewport grid step used for Datum/World gridline picking & quick constraints.
    pub last_grid_step: f32,
    /// Live curve cut preview when `DrawToolKind::Split` knife is active.
    pub hovered_split_cut: Option<SplitCutPreview>,
    /// Piece `(split_id, piece_idx)` hovered inside the Split controls panel for 3D highlight.
    pub hovered_split_piece: Option<(u64, usize)>,
    /// Cached live DOF, status, and per-point solver diagnostics (FreeCAD Sketcher style).
    pub solver_diagnostics: SketchSolverDiagnostics,
    /// Interactive Sketch Text (Font -> SVG -> Fit-Point Bezier) subtool state.
    pub text_tool: SketchTextSession,
}

/// FreeCAD Sketcher Workbench-style live auto-constraint hint while drawing segments.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutoConstraintHint {
    Horizontal,
    Vertical,
    Perpendicular,
    CoincidentOrigin,
    CoincidentPoint,
    PointOnEdge,
    Intersection,
    Midpoint,
}

impl AutoConstraintHint {
    pub fn glyph(self) -> &'static str {
        match self {
            Self::Horizontal => "H",
            Self::Vertical => "V",
            Self::Perpendicular => "⊥",
            Self::CoincidentOrigin => "⊙",
            Self::CoincidentPoint => "⊙",
            Self::PointOnEdge => "EF",
            Self::Intersection => "✕EF",
            Self::Midpoint => "><",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Horizontal => "Horizontal",
            Self::Vertical => "Vertical",
            Self::Perpendicular => "Perpendicular",
            Self::CoincidentOrigin => "Origin",
            Self::CoincidentPoint => "Coincident",
            Self::PointOnEdge => "Edge Fix",
            Self::Intersection => "Intersect Fix",
            Self::Midpoint => "Midpoint",
        }
    }
}

/// Active tab inside the right-hand `SKETCH` panel.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SketchPanelTab {
    #[default]
    Tools,
    Geometry,
    Constraints,
}

impl Default for SketchDraftSession {
    fn default() -> Self {
        Self {
            editing_entity: None,
            name: "Sketch".to_owned(),
            data: SketchData {
                support: SketchPlaneSupport::None3D,
                ..Default::default()
            },
            selected_points: Vec::new(),
            selected_anchors: Vec::new(),
            selected_edge_targets: Vec::new(),
            last_active_point: None,
            selected_handle: None,
            selected_group_ids: Vec::new(),
            selected_chain_ids: Vec::new(),
            selected_split_pieces: Vec::new(),
            selected_constraint_id: None,
            selected_constraint_ids: Vec::new(),
            last_clicked_tree_item: None,
            last_clicked_constraint_id: None,
            picking_constraint_driver: None,
            selected_external_blends: Vec::new(),
            selection_focus: SketchSelectionFocus::None,
            active_draw_group: None,
            active_draw_chain: None,
            active_draw_start: None,
            draw_tool: DrawToolKind::Polyline,
            regular_polygon: true,
            polygon_sides: 6,
            draw_shape_stage: None,
            live_circle_p2_preview: None,
            offset_distance: 0.5,
            offset_corner_style: OffsetCornerStyle::Arc,
            offset_thickness: false,
            mirror_plane_idx: 0,
            mirror_dependent: true,
            array_linear_count: 3,
            array_linear_step: [1.5, 0.0, 0.0],
            array_polar_count: 6,
            array_polar_angle_deg: 360.0,
            array_polar_axis_idx: 2,
            array_polar_center: [0.0, 0.0, 0.0],
            last_view_normal: Vec3::Z,
            active_workplane: WorkplaneKind::Free3D,
            pending_distance_axis: AxisDir::X,
            pending_distance_direct: false,
            show_all_workplane_constraints: false,
            subtool: SketchSubtool::Draw,
            panel_tab: SketchPanelTab::Tools,
            snap_section_open: true,
            eyedropper_active: false,
            free_3d_plane: Free3dPlane::XY,
            draw_axis_lock: None,
            draw_ortho_inferred: None,
            draw_numeric_buf: String::new(),
            pending_numeric_commit: false,
            fillet_radius: 0.25,
            chamfer_distance: 0.25,
            hovered_corner: None,
            auto_constraints: true,
            live_auto_constraint: None,
            plane_grid_visible: false,
            last_grid_step: 1.0,
            hovered_split_cut: None,
            hovered_split_piece: None,
            solver_diagnostics: SketchSolverDiagnostics::default(),
            text_tool: SketchTextSession::default(),
        }
    }
}

impl SketchDraftSession {
    pub fn apply_offset(&mut self, fallback_normal: Vec3) -> Result<String, &'static str> {
        self.finish_draw_stroke();
        let targets = self.selected_edge_refs();
        let created = self.data.offset_curve_targets(
            &targets,
            self.offset_distance,
            self.offset_corner_style,
            self.offset_thickness,
            fallback_normal,
        );
        if created.is_empty() {
            return Err("Select a curve (or non-empty sketch) and non-zero Offset distance");
        }
        self.clear_selection();
        for &sid in &created {
            self.select_group(sid, true);
        }
        let kind_lbl = if self.offset_thickness {
            "Thickness"
        } else {
            "Offset"
        };
        Ok(format!(
            "Created {} ({} curve(s))",
            kind_lbl,
            created.len()
        ))
    }

    /// Selects a single SplitMark vertex in Points mode.
    pub fn select_split_vertex(&mut self, point_idx: usize) {
        if point_idx >= self.data.points.len() {
            return;
        }
        self.clear_selection();
        self.selected_points = vec![point_idx];
        self.selected_anchors = vec![ConstraintAnchor::Point(point_idx)];
        self.last_active_point = Some(point_idx);
        self.selection_focus = SketchSelectionFocus::Points;
    }

    pub fn finish_draw_stroke(&mut self) {
        self.active_draw_group = None;
        self.active_draw_chain = None;
        self.active_draw_start = None;
        self.draw_shape_stage = None;
        self.live_circle_p2_preview = None;
        self.draw_axis_lock = None;
        self.draw_ortho_inferred = None;
        self.draw_numeric_buf.clear();
        self.pending_numeric_commit = false;
        self.hovered_corner = None;
        self.live_auto_constraint = None;
        self.hovered_split_cut = None;
    }

    /// Returns the world-space anchor point of the active draw stroke (last placed vertex or shape start).
    pub fn active_draw_anchor(&self) -> Option<Vec3> {
        if let Some(ref st) = self.draw_shape_stage {
            return Some(match *st {
                DrawShapeStage::CircleRadius1 { center, .. } => center,
                DrawShapeStage::CircleRadius2 { center, .. } => center,
                DrawShapeStage::PolygonRadius { center, .. } => center,
                DrawShapeStage::Arc3PtEnd { start, .. } => start,
                DrawShapeStage::Arc3PtBulge { start, end, .. } => (start + end) * 0.5,
                DrawShapeStage::TangentArcEnd { start, .. } => start,
            });
        }
        if let Some(gid) = self.active_draw_group
            && let Some(seg) = self.data.segments.iter().find(|s| s.id == gid)
            && let Some(&last_pi) = seg.point_indices.last()
            && let Some(arr) = self.data.points.get(last_pi)
        {
            return Some(Vec3::from_array(*arr));
        }
        self.last_active_point
            .and_then(|i| self.data.points.get(i))
            .map(|p| Vec3::from_array(*p))
    }

    /// Returns the outgoing unit tangent of the active polyline/arc stroke for G1 Tangent Arc continuation.
    pub fn active_draw_tangent(&self) -> Option<(usize, Vec3, Vec3)> {
        let gid = self.active_draw_group?;
        let seg = self.data.segments.iter().find(|s| s.id == gid)?;
        if seg.point_indices.len() < 2 {
            return None;
        }
        let n = seg.point_indices.len();
        let p_end_idx = seg.point_indices[n - 1];
        let p_prev_idx = seg.point_indices[n - 2];
        let p_end = Vec3::from_array(*self.data.points.get(p_end_idx)?);
        let p_prev = Vec3::from_array(*self.data.points.get(p_prev_idx)?);
        let tan = (p_end - p_prev).try_normalize()?;
        Some((p_end_idx, p_end, tan))
    }

    /// Returns `(origin, u, v, normal)` for the active drawing plane:
    /// - Planar support frame when attached to XY/YZ/XZ/Datum Plane.
    /// - Dynamic `free_3d_plane` passing through the active draw anchor (or world origin) in Free 3D mode.
    pub fn effective_draw_plane(&self) -> (Vec3, Vec3, Vec3, Vec3) {
        if let Some(frame) = self.data.support.frame() {
            return frame;
        }
        let origin = self.active_draw_anchor().unwrap_or(Vec3::ZERO);
        let (u, v, n) = self.free_3d_plane.axes();
        (origin, u, v, n)
    }

    /// Maps an `AxisDir` (`X`/`Y`/`Z`) to the Datum Plane's local `(U, V, N)` frame when sketching on a plane,
    /// or to canonical world axes in Free 3D mode.
    pub fn axis_dir_vector(&self, ax: AxisDir) -> Vec3 {
        if let Some((_, pu, pv, pn)) = self.data.support.frame() {
            match ax {
                AxisDir::X => pu,
                AxisDir::Y => pv,
                AxisDir::Z => pn,
            }
        } else {
            ax.unit()
        }
    }

    /// Returns `(prev_prev_idx, prev_idx, prev_prev_pos, prev_pos)` for the active polyline stroke
    /// so FreeCAD-style Perpendicular (`⊥`) auto-constraints can be inferred cleanly.
    pub fn active_polyline_prev_segment(&self) -> Option<(usize, usize, Vec3, Vec3)> {
        let gid = self.active_draw_group?;
        let seg = self.data.segments.iter().find(|s| s.id == gid)?;
        if seg.point_indices.len() < 2 {
            return None;
        }
        let n = seg.point_indices.len();
        let prev_prev_idx = seg.point_indices[n - 2];
        let prev_idx = seg.point_indices[n - 1];
        let a = Vec3::from_array(*self.data.points.get(prev_prev_idx)?);
        let b = Vec3::from_array(*self.data.points.get(prev_idx)?);
        Some((prev_prev_idx, prev_idx, a, b))
    }

    /// Parses live keyboard numeric input: `"3.5"` -> `(3.5, None)` or `"3.5, 45"` -> `(3.5, Some(45.0))`.
    pub fn parse_draw_numeric_input(&self) -> Option<(f32, Option<f32>)> {
        let s = self.draw_numeric_buf.trim();
        if s.is_empty() {
            return None;
        }
        if let Some((a, b)) = s.split_once(',') {
            let len = a.trim().parse::<f32>().ok()?;
            let ang = b.trim().parse::<f32>().ok();
            if len.is_finite() {
                return Some((len, ang.filter(|v| v.is_finite())));
            }
            return None;
        }
        let len = s.parse::<f32>().ok()?;
        len.is_finite().then_some((len, None))
    }

    pub fn sync_active_workplane(&mut self, wp: WorkplaneKind) {
        self.active_workplane = wp;
        let avail = self.available_distance_axes();
        if !avail.contains(&self.pending_distance_axis)
            && let Some(&first) = avail.first()
        {
            self.pending_distance_axis = first;
        }
    }

    pub fn can_create_constraints_in_view(&self) -> bool {
        self.data.support.frame().is_some() || self.active_workplane != WorkplaneKind::Free3D
    }

    pub fn available_distance_axes(&self) -> &'static [AxisDir] {
        if self.data.support.frame().is_some() {
            return &[AxisDir::X, AxisDir::Y];
        }
        match self.active_workplane {
            WorkplaneKind::XY => &[AxisDir::X, AxisDir::Y],
            WorkplaneKind::YZ => &[AxisDir::Y, AxisDir::Z],
            WorkplaneKind::XZ => &[AxisDir::X, AxisDir::Z],
            WorkplaneKind::Free3D => &[AxisDir::X, AxisDir::Y, AxisDir::Z],
        }
    }

    pub fn axis_to_distance_filter(ax: AxisDir) -> DistanceAxisFilter {
        match ax {
            AxisDir::X => DistanceAxisFilter::X,
            AxisDir::Y => DistanceAxisFilter::Y,
            AxisDir::Z => DistanceAxisFilter::Z,
        }
    }

    pub fn auto_pick_distance_axis(&mut self, a: ConstraintAnchor, b: ConstraintAnchor) -> AxisDir {
        let avail = self.available_distance_axes();
        let pts = self.data.vec3_points();
        let (ax_x, ax_y, ax_z) = self.data.constraint_local_axes();
        let diff = self
            .data
            .resolve_anchor_pos(a, &pts)
            .zip(self.data.resolve_anchor_pos(b, &pts))
            .map(|(pa, pb)| pb - pa)
            .unwrap_or(Vec3::X);

        let mut best_dom: Option<(f32, AxisDir)> = None;
        let mut best_free_nontrivial: Option<(f32, AxisDir)> = None;
        for &ax in avail {
            let v = match ax {
                AxisDir::X => diff.dot(ax_x).abs(),
                AxisDir::Y => diff.dot(ax_y).abs(),
                AxisDir::Z => diff.dot(ax_z).abs(),
            };
            if best_dom.is_none_or(|(bv, _)| v > bv) {
                best_dom = Some((v, ax));
            }
            let filter = Self::axis_to_distance_filter(ax);
            if v > 1e-3
                && self
                    .data
                    .find_existing_distance_constraint_on_axis(a, b, filter)
                    .is_none()
                && best_free_nontrivial.is_none_or(|(bv, _)| v > bv)
            {
                best_free_nontrivial = Some((v, ax));
            }
        }
        let chosen = best_free_nontrivial
            .or(best_dom)
            .map(|(_, ax)| ax)
            .unwrap_or_else(|| avail[0]);
        self.pending_distance_axis = chosen;
        chosen
    }

    pub fn refresh_solver_diagnostics(&mut self) {
        self.solver_diagnostics = analyze_sketch_dof(&self.data);
    }

    pub fn clear_selection(&mut self) {
        self.selected_points.clear();
        self.selected_anchors.clear();
        self.selected_edge_targets.clear();
        self.last_active_point = None;
        self.selected_handle = None;
        self.selected_group_ids.clear();
        self.selected_chain_ids.clear();
        self.selected_split_pieces.clear();
        self.selected_constraint_id = None;
        self.selected_constraint_ids.clear();
        self.picking_constraint_driver = None;
        self.selected_external_blends.clear();
        self.selection_focus = SketchSelectionFocus::None;
    }

    pub fn toggle_point_selection(&mut self, idx: usize, additive: bool) {
        if idx >= self.data.points.len() {
            return;
        }
        self.selected_handle = None;
        self.selected_constraint_id = None;
        self.selected_constraint_ids.clear();
        if !additive {
            self.selected_points.clear();
            self.selected_anchors.clear();
            self.selected_edge_targets.clear();
            self.selected_group_ids.clear();
            self.selected_chain_ids.clear();
            self.selected_split_pieces.clear();
            self.selected_points.push(idx);
            self.selected_anchors.push(ConstraintAnchor::Point(idx));
            self.last_active_point = Some(idx);
        } else if let Some(pos) = self.selected_points.iter().position(|&p| p == idx) {
            self.selected_points.remove(pos);
            self.selected_anchors
                .retain(|a| *a != ConstraintAnchor::Point(idx));
            self.last_active_point = self.selected_points.last().copied();
        } else {
            self.selected_points.push(idx);
            if !self.selected_anchors.contains(&ConstraintAnchor::Point(idx)) {
                self.selected_anchors.push(ConstraintAnchor::Point(idx));
            }
            self.last_active_point = Some(idx);
        }
        self.selection_focus = if self.selected_points.is_empty()
            && self.selected_external_blends.is_empty()
            && self.selected_edge_targets.is_empty()
        {
            SketchSelectionFocus::None
        } else {
            SketchSelectionFocus::Points
        };
    }

    pub fn toggle_edge_target_selection(&mut self, target: EdgeFixTarget, additive: bool) {
        if !self.data.is_valid_edge_fix_target(target) {
            return;
        }
        self.selected_handle = None;
        self.selected_constraint_id = None;
        self.selected_constraint_ids.clear();
        self.picking_constraint_driver = None;
        if !additive {
            self.selected_points.clear();
            self.selected_anchors.clear();
            self.selected_group_ids.clear();
            self.selected_chain_ids.clear();
            self.selected_split_pieces.clear();
            self.selected_external_blends.clear();
            self.selected_edge_targets.clear();
            self.selected_edge_targets.push(target);
        } else if let Some(pos) = self
            .selected_edge_targets
            .iter()
            .position(|t| t.approx_eq(target))
        {
            self.selected_edge_targets.remove(pos);
        } else {
            self.selected_edge_targets.push(target);
        }
        if !self.selected_edge_targets.is_empty() {
            self.selection_focus = match target {
                EdgeFixTarget::SegmentEdge { seg_id, .. }
                | EdgeFixTarget::CurveSegment(seg_id) => SketchSelectionFocus::Group(seg_id),
                EdgeFixTarget::SplitPiece { split_id, .. } => SketchSelectionFocus::Split(split_id),
                _ => SketchSelectionFocus::Points,
            };
        } else if !self.selected_anchors.is_empty() || !self.selected_points.is_empty() {
            self.selection_focus = SketchSelectionFocus::Points;
        } else {
            self.selection_focus = SketchSelectionFocus::None;
        }
    }

    pub fn toggle_ruler_anchor_selection(&mut self, anchor: ConstraintAnchor, additive: bool) {
        if !self.data.is_valid_anchor(anchor) {
            return;
        }
        if self.selected_constraint_id.is_some() {
            self.selected_anchors.clear();
        }
        self.selected_handle = None;
        self.selected_group_ids.clear();
        self.selected_chain_ids.clear();
        self.selected_split_pieces.clear();
        self.selected_external_blends.clear();
        self.selected_constraint_id = None;
        self.selected_constraint_ids.clear();
        self.picking_constraint_driver = None;
        if !additive {
            self.selected_anchors.clear();
            self.selected_edge_targets.clear();
            self.selected_anchors.push(anchor);
        } else if let Some(pos) = self.selected_anchors.iter().position(|&a| a == anchor) {
            self.selected_anchors.remove(pos);
        } else {
            if self.selected_anchors.len() >= 4 {
                self.selected_anchors.remove(0);
            }
            self.selected_anchors.push(anchor);
        }
        self.selected_points = self
            .selected_anchors
            .iter()
            .filter_map(|a| a.point_idx())
            .collect();
        if self.selected_anchors.len() == 2 {
            let (a, b) = (self.selected_anchors[0], self.selected_anchors[1]);
            self.auto_pick_distance_axis(a, b);
        }
        self.last_active_point = self.selected_points.last().copied();
        self.selection_focus = if self.selected_anchors.is_empty() && self.selected_edge_targets.is_empty() {
            SketchSelectionFocus::None
        } else {
            SketchSelectionFocus::Points
        };
    }

    pub fn toggle_ruler_point_selection(&mut self, idx: usize, additive: bool) {
        self.toggle_ruler_anchor_selection(ConstraintAnchor::Point(idx), additive);
    }

    pub fn effective_ruler_anchors(&self) -> Vec<ConstraintAnchor> {
        if !self.selected_anchors.is_empty() {
            return self.selected_anchors.clone();
        }
        self.selected_points
            .iter()
            .map(|&i| ConstraintAnchor::Point(i))
            .collect()
    }

    /// Collects all currently selected `EdgeFixTarget`s (explicitly picked edges, curves, axes, gridlines,
    /// plus any selected Curve Groups or Split Pieces).
    pub fn effective_selected_edge_targets(&self) -> Vec<EdgeFixTarget> {
        let mut out: Vec<EdgeFixTarget> = Vec::new();
        let push_unique = |list: &mut Vec<EdgeFixTarget>, t: EdgeFixTarget| {
            if !list.iter().any(|x| x.approx_eq(t)) {
                list.push(t);
            }
        };
        for &t in &self.selected_edge_targets {
            if self.data.is_valid_edge_fix_target(t) {
                push_unique(&mut out, t);
            }
        }
        for &gid in &self.selected_group_ids {
            // If specific sub-edge(s) of this group were explicitly picked (including Bezier/NURBS/FitPoint construction edges),
            // keep only those exact SegmentEdges so constraints operate cleanly on the picked segment(s)!
            let has_sub_edge = out.iter().any(|t| {
                matches!(t, EdgeFixTarget::SegmentEdge { seg_id, .. } if *seg_id == gid)
            });
            if has_sub_edge {
                continue;
            }
            if let Some(seg) = self.data.segments.iter().find(|s| s.id == gid) {
                let is_straight = matches!(
                    seg.effective_kind(),
                    CurvePrimitiveKind::Line | CurvePrimitiveKind::Polyline | CurvePrimitiveKind::None
                );
                if is_straight && seg.point_indices.len() == 2 {
                    push_unique(
                        &mut out,
                        EdgeFixTarget::SegmentEdge {
                            seg_id: gid,
                            edge_idx: 0,
                        },
                    );
                } else if !is_straight && seg.point_indices.len() >= 2 {
                    push_unique(&mut out, EdgeFixTarget::CurveSegment(gid));
                } else if is_straight && seg.point_indices.len() > 2 {
                    push_unique(
                        &mut out,
                        EdgeFixTarget::SegmentEdge {
                            seg_id: gid,
                            edge_idx: 0,
                        },
                    );
                }
            }
        }
        for &(split_id, piece_idx) in &self.selected_split_pieces {
            let t = EdgeFixTarget::SplitPiece { split_id, piece_idx };
            if self.data.is_valid_edge_fix_target(t) {
                push_unique(&mut out, t);
            }
        }
        out
    }

    /// Resolves straight `(pt_a, pt_b)` anchor pairs from all selected straight edges.
    pub fn selected_straight_anchor_pairs(&self) -> Vec<(ConstraintAnchor, ConstraintAnchor)> {
        let mut pairs = Vec::new();
        for t in self.effective_selected_edge_targets() {
            if let Some((a, b)) = self.data.resolve_edge_fix_target_endpoints(t) {
                let pair = (ConstraintAnchor::Point(a), ConstraintAnchor::Point(b));
                if !pairs.contains(&pair) {
                    pairs.push(pair);
                }
            }
        }
        pairs
    }

    /// Resolves any linear `EdgeFixTarget` (straight edge, Local Datum Axis, Global Axis, or Gridline)
    /// into an infinite line `(origin, unit_dir)` in world space.
    pub fn resolve_linear_edge_fix_target(&self, target: EdgeFixTarget) -> Option<(Vec3, Vec3)> {
        match target {
            EdgeFixTarget::SegmentEdge { .. } | EdgeFixTarget::CurveSegment(_) => {
                let (a, b) = self.data.resolve_edge_fix_target_endpoints(target)?;
                let pa = Vec3::from_array(*self.data.points.get(a)?);
                let pb = Vec3::from_array(*self.data.points.get(b)?);
                let dir = (pb - pa).try_normalize()?;
                Some((pa, dir))
            }
            EdgeFixTarget::GlobalAxis(ax) => {
                let dir = match ax {
                    ConstraintAxisRef::X => Vec3::X,
                    ConstraintAxisRef::Y => Vec3::Y,
                    ConstraintAxisRef::Z => Vec3::Z,
                };
                Some((Vec3::ZERO, dir))
            }
            EdgeFixTarget::LocalDatumAxis(ax) => {
                let (o, ux, uy, uz) = self
                    .data
                    .support
                    .frame()
                    .unwrap_or((Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z));
                let dir = match ax {
                    ConstraintAxisRef::X => ux,
                    ConstraintAxisRef::Y => uy,
                    ConstraintAxisRef::Z => uz,
                }
                .try_normalize()?;
                Some((o, dir))
            }
            EdgeFixTarget::GridLine {
                is_local,
                slide_axis,
                offset_a,
                offset_b,
            } => {
                let (o, ux, uy, uz) = if is_local {
                    self.data.support.frame()?
                } else {
                    (Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z)
                };
                match slide_axis {
                    ConstraintAxisRef::X => {
                        Some((o + uy * offset_a + uz * offset_b, ux.try_normalize()?))
                    }
                    ConstraintAxisRef::Y => {
                        Some((o + ux * offset_a + uz * offset_b, uy.try_normalize()?))
                    }
                    ConstraintAxisRef::Z => {
                        Some((o + ux * offset_a + uy * offset_b, uz.try_normalize()?))
                    }
                }
            }
            EdgeFixTarget::SplitPiece { .. } => None,
        }
    }

    /// Returns selected infinite reference line targets (Local Datum Axes, Global Axes, Gridlines).
    pub fn selected_reference_line_targets(&self) -> Vec<EdgeFixTarget> {
        self.effective_selected_edge_targets()
            .into_iter()
            .filter(|t| {
                matches!(
                    t,
                    EdgeFixTarget::GlobalAxis(_)
                        | EdgeFixTarget::LocalDatumAxis(_)
                        | EdgeFixTarget::GridLine { .. }
                )
            })
            .collect()
    }

    /// Resolves the effective constraint workplane for creation (uses active Datum / Ortho view or Free 3D triad).
    pub fn effective_constraint_workplane(&self) -> WorkplaneKind {
        if self.data.support.frame().is_some() {
            WorkplaneKind::from_support(&self.data.support)
        } else if self.active_workplane != WorkplaneKind::Free3D {
            self.active_workplane
        } else {
            match self.free_3d_plane {
                Free3dPlane::XY => WorkplaneKind::XY,
                Free3dPlane::YZ => WorkplaneKind::YZ,
                Free3dPlane::XZ => WorkplaneKind::XZ,
            }
        }
    }

    /// Computes the nearest local Datum Gridline or Global Gridline passing near `pt_idx` for one-click Edge Fix.
    pub fn nearest_gridline_edge_fix_target(
        &self,
        pt_idx: usize,
        slide_axis: ConstraintAxisRef,
        grid_step: f32,
    ) -> Option<EdgeFixTarget> {
        let arr = self.data.points.get(pt_idx)?;
        let p = Vec3::from_array(*arr);
        let step = grid_step.max(1e-3);
        if let Some((po, pu, pv, _)) = self.data.support.frame() {
            let rel = p - po;
            let u = rel.dot(pu);
            let v = rel.dot(pv);
            match slide_axis {
                ConstraintAxisRef::X => Some(EdgeFixTarget::GridLine {
                    is_local: true,
                    slide_axis: ConstraintAxisRef::X,
                    offset_a: (v / step).round() * step,
                    offset_b: 0.0,
                }),
                _ => Some(EdgeFixTarget::GridLine {
                    is_local: true,
                    slide_axis: ConstraintAxisRef::Y,
                    offset_a: (u / step).round() * step,
                    offset_b: 0.0,
                }),
            }
        } else {
            let (oa, ob) = match slide_axis {
                ConstraintAxisRef::X => ((p.y / step).round() * step, (p.z / step).round() * step),
                ConstraintAxisRef::Y => ((p.x / step).round() * step, (p.z / step).round() * step),
                ConstraintAxisRef::Z => ((p.x / step).round() * step, (p.y / step).round() * step),
            };
            Some(EdgeFixTarget::GridLine {
                is_local: false,
                slide_axis,
                offset_a: oa,
                offset_b: ob,
            })
        }
    }

    pub fn select_constraint(&mut self, constraint_id: u64) {
        let anchors = self
            .data
            .constraints
            .iter()
            .find(|c| c.id == constraint_id)
            .map(|c| {
                let mut v = vec![c.pt_a, c.pt_b];
                if let Some(pc) = c.pt_c {
                    v.push(pc);
                }
                v
            })
            .unwrap_or_default();
        let pts: Vec<usize> = anchors.iter().filter_map(|a| a.point_idx()).collect();
        self.clear_selection();
        self.selected_anchors = anchors;
        self.selected_points = pts;
        self.last_active_point = self.selected_points.last().copied();
        self.selected_constraint_id = Some(constraint_id);
        self.selected_constraint_ids = vec![constraint_id];
        self.last_clicked_constraint_id = Some(constraint_id);
        self.selection_focus = SketchSelectionFocus::Constraint(constraint_id);
    }

    /// Windows Explorer-style single / Ctrl-toggle / Shift-range selection in SKETCH CONSTRAINTS list.
    pub fn select_constraint_in_list(
        &mut self,
        ordered_ids: &[u64],
        clicked_id: u64,
        shift: bool,
        ctrl: bool,
    ) {
        if !ordered_ids.contains(&clicked_id) {
            return;
        }
        if shift {
            let anchor = self
                .last_clicked_constraint_id
                .filter(|id| ordered_ids.contains(id))
                .or(self.selected_constraint_id)
                .unwrap_or(clicked_id);
            let i0 = ordered_ids.iter().position(|&id| id == anchor).unwrap_or(0);
            let i1 = ordered_ids.iter().position(|&id| id == clicked_id).unwrap_or(0);
            let (lo, hi) = if i0 <= i1 { (i0, i1) } else { (i1, i0) };
            let range_ids: Vec<u64> = ordered_ids[lo..=hi].to_vec();
            if !ctrl {
                self.select_constraint(clicked_id);
                self.selected_constraint_ids = range_ids;
            } else {
                for id in range_ids {
                    if !self.selected_constraint_ids.contains(&id) {
                        self.selected_constraint_ids.push(id);
                    }
                }
                self.selected_constraint_id = Some(clicked_id);
                self.selection_focus = SketchSelectionFocus::Constraint(clicked_id);
            }
            if self.last_clicked_constraint_id.is_none() {
                self.last_clicked_constraint_id = Some(anchor);
            }
            return;
        }
        if ctrl {
            if let Some(pos) = self.selected_constraint_ids.iter().position(|&id| id == clicked_id) {
                self.selected_constraint_ids.remove(pos);
                let next_primary = self.selected_constraint_ids.last().copied();
                if let Some(pid) = next_primary {
                    let prev_multi = self.selected_constraint_ids.clone();
                    let last = self.last_clicked_constraint_id;
                    self.select_constraint(pid);
                    self.selected_constraint_ids = prev_multi;
                    self.last_clicked_constraint_id = last;
                } else {
                    self.clear_selection();
                }
            } else {
                let mut prev_multi = self.selected_constraint_ids.clone();
                prev_multi.push(clicked_id);
                self.select_constraint(clicked_id);
                self.selected_constraint_ids = prev_multi;
                self.last_clicked_constraint_id = Some(clicked_id);
            }
            return;
        }
        self.select_constraint(clicked_id);
    }

    /// Creates or focuses Position-Lock (`Fixed`) constraints for all currently selected points.
    pub fn create_fixed_from_selection(&mut self) -> Result<String, &'static str> {
        self.finish_draw_stroke();
        let mut pts: Vec<usize> = self.selected_points.clone();
        for a in self.effective_ruler_anchors() {
            if let Some(pi) = a.point_idx()
                && !pts.contains(&pi)
            {
                pts.push(pi);
            }
        }
        if pts.is_empty() {
            return Err("Select 1 or more vertices to Fix Position");
        }
        let mut created = 0usize;
        let mut ids = Vec::new();
        for &pi in &pts {
            if let Some((cid, was_created)) = self.data.get_or_create_fixed_constraint(pi) {
                ids.push(cid);
                if was_created {
                    created += 1;
                }
            }
        }
        self.refresh_solver_diagnostics();
        if let Some(&last_id) = ids.last() {
            self.select_constraint(last_id);
            self.selected_constraint_ids = ids;
        }
        if created > 0 {
            Ok(format!("Position-locked {created} point(s)"))
        } else {
            Ok("Selected point(s) already Position-locked (focused)".to_owned())
        }
    }

    /// Creates a Direct or Local-Axis Distance constraint from 2 selected anchors OR 1 selected straight edge.
    pub fn create_distance_from_selection(
        &mut self,
        filter: DistanceAxisFilter,
    ) -> Result<String, &'static str> {
        self.finish_draw_stroke();
        let eff_wp = self.effective_constraint_workplane();
        let anchors = self.effective_ruler_anchors();
        let pair = if anchors.len() == 2 {
            Some((anchors[0], anchors[1]))
        } else {
            let edges = self.selected_straight_anchor_pairs();
            if edges.len() == 1 {
                Some(edges[0])
            } else {
                None
            }
        };
        let Some((a, b)) = pair else {
            return Err("Select 2 points/origins or 1 straight edge for Distance");
        };
        let Some((cid, created)) =
            self.data
                .get_or_create_axis_distance_constraint(a, b, filter, eff_wp)
        else {
            return Err("Pick 2 distinct anchors for Distance");
        };
        self.data.solve_constraints(&[]);
        self.refresh_solver_diagnostics();
        self.select_constraint(cid);
        let axis_lbl = match filter {
            DistanceAxisFilter::Direct => "Direct",
            DistanceAxisFilter::X => {
                if self.data.support.frame().is_some() {
                    "Local X (U)"
                } else {
                    "X"
                }
            }
            DistanceAxisFilter::Y => {
                if self.data.support.frame().is_some() {
                    "Local Y (V)"
                } else {
                    "Y"
                }
            }
            DistanceAxisFilter::Z => "Z",
        };
        if created {
            Ok(format!(
                "Created {axis_lbl} Distance ({} <-> {})",
                a.short_label(),
                b.short_label()
            ))
        } else {
            Ok(format!("{axis_lbl} Distance already exists (focused)"))
        }
    }

    /// Creates a Corner (3-pt) or Segment (4-pt / 2-edge) Angle constraint using local Datum / view plane.
    pub fn create_angle_from_selection(&mut self) -> Result<String, &'static str> {
        self.finish_draw_stroke();
        let eff_wp = self.effective_constraint_workplane();
        let anchors = self.effective_ruler_anchors();
        let edges = self.selected_straight_anchor_pairs();
        if edges.len() >= 2 {
            let (p1, p2) = edges[0];
            let (p3, p4) = edges[1];
            if let Some((cid, created)) = self
                .data
                .get_or_create_angle4_constraint(p1, p2, p3, p4, eff_wp)
            {
                self.data.solve_constraints(&[]);
                self.refresh_solver_diagnostics();
                self.select_constraint(cid);
                return Ok(if created {
                    "Created Local Segment Angle".to_owned()
                } else {
                    "Segment Angle already exists (focused)".to_owned()
                });
            }
        }
        match anchors.as_slice() {
            &[a, corner, c] => {
                let Some((cid, created)) =
                    self.data.get_or_create_angle_constraint_on(a, corner, c, eff_wp)
                else {
                    return Err("Pick 3 distinct anchors (A -> Corner -> C) for Angle");
                };
                self.data.solve_constraints(&[]);
                self.refresh_solver_diagnostics();
                self.select_constraint(cid);
                Ok(if created {
                    format!(
                        "Created Local Angle ({} -> {} -> {})",
                        a.short_label(),
                        corner.short_label(),
                        c.short_label()
                    )
                } else {
                    "Angle already exists (focused)".to_owned()
                })
            }
            &[p1, p2, p3, p4] => {
                let Some((cid, created)) =
                    self.data
                        .get_or_create_angle4_constraint(p1, p2, p3, p4, eff_wp)
                else {
                    return Err("Pick 4 anchors with non-degenerate segments for Angle");
                };
                self.data.solve_constraints(&[]);
                self.refresh_solver_diagnostics();
                self.select_constraint(cid);
                Ok(if created {
                    "Created 4-Pt Local Angle".to_owned()
                } else {
                    "4-Pt Angle already exists (focused)".to_owned()
                })
            }
            _ => Err("Select 3 points (Corner), 4 points, or 2 straight edges for Angle"),
        }
    }

    /// FreeCAD Coincident (`C` / `M`):
    /// - 2+ anchors -> persistent `Coincident` constraint (dissolves old `M` Merge into parametric Coincident!)
    /// - 1+ point + 1+ edge/curve/axis/gridline -> smart bilateral `PointOnObject` (Edge Fix)
    /// - 2 linear targets (edges, axes, gridlines; 0 points) -> creates a live intersection vertex constrained to BOTH!
    pub fn apply_coincident_from_selection(&mut self) -> Result<String, &'static str> {
        self.finish_draw_stroke();
        let edge_targets = self.effective_selected_edge_targets();
        let explicit_anchors = self.effective_ruler_anchors();

        // Case 1: Point(s) + Edge/Curve/Axis/Gridline target(s) -> Smart Edge Fix!
        let loose_pts: Vec<usize> = explicit_anchors
            .iter()
            .filter_map(|a| a.point_idx())
            .filter(|pi| {
                edge_targets
                    .iter()
                    .any(|t| !self.data.resolve_edge_fix_target_points(*t).contains(pi))
            })
            .collect();
        if !loose_pts.is_empty() && !edge_targets.is_empty() {
            return self.apply_edge_fix_from_selection(None);
        }

        // Case 2: 2 linear targets (straight edges, local/global axes, gridlines) with no explicit point anchors
        //         -> create live sliding intersection vertex constrained to BOTH!
        let linear_targets: Vec<(EdgeFixTarget, Vec3, Vec3)> = edge_targets
            .iter()
            .copied()
            .filter_map(|t| self.resolve_linear_edge_fix_target(t).map(|(o, d)| (t, o, d)))
            .collect();
        if explicit_anchors.is_empty() && linear_targets.len() >= 2 {
            let (t0, p0, da) = linear_targets[0];
            let (t1, q0, db) = linear_targets[1];
            if da.length_squared() > 0.5 && db.length_squared() > 0.5 && da.cross(db).length() > 1e-4 {
                let (ta, tb) = closest_params_lines(p0, da, q0, db);
                let inter = self
                    .data
                    .support
                    .project_point(((p0 + da * ta) + (q0 + db * tb)) * 0.5);
                let idx = self.data.add_point(inter);
                let c1 = self
                    .data
                    .get_or_create_point_on_object_constraint(idx, t0);
                let c2 = self
                    .data
                    .get_or_create_point_on_object_constraint(idx, t1);
                self.data.solve_constraints(&[]);
                self.refresh_solver_diagnostics();
                self.clear_selection();
                self.selected_points = vec![idx];
                self.selected_anchors = vec![ConstraintAnchor::Point(idx)];
                self.last_active_point = Some(idx);
                self.selection_focus = SketchSelectionFocus::Points;
                if let Some((cid, _)) = c2.or(c1) {
                    self.selected_constraint_id = Some(cid);
                    self.selected_constraint_ids = [c1, c2]
                        .into_iter()
                        .flatten()
                        .map(|(id, _)| id)
                        .collect();
                }
                return Ok(format!(
                    "Created live intersection Pt {} fixed to {} & {}",
                    idx + 1,
                    self.data.edge_fix_target_label(t0),
                    self.data.edge_fix_target_label(t1),
                ));
            }
        }

        // Case 3: 2+ anchors -> Coincident constraint(s)
        let anchors = self.effective_ruler_anchors();
        if anchors.len() < 2 {
            return Err("Select 2+ points/origins for Coincident, a point + edge/axis/gridline for Edge Fix, or 2 edges/axes for Intersection");
        }
        let base = anchors[0];
        let mut created = 0usize;
        let mut ids = Vec::new();
        for &other in &anchors[1..] {
            if let Some((cid, was_created)) = self.data.get_or_create_coincident_constraint(base, other) {
                ids.push(cid);
                if was_created {
                    created += 1;
                }
            }
        }
        if ids.is_empty() {
            return Err("Pick 2 distinct points/origins for Coincident");
        }
        self.data.solve_constraints(&[]);
        self.refresh_solver_diagnostics();
        if let Some(&last_id) = ids.last() {
            self.select_constraint(last_id);
            self.selected_constraint_ids = ids;
        }
        if created > 0 {
            Ok(format!("Applied Coincident ({created} constraint(s))"))
        } else {
            Ok("Coincident already exists (focused)".to_owned())
        }
    }

    /// FreeCAD Point-on-Object / Bilateral Edge Fix (`O`):
    /// Fixes 1+ selected point(s) to 1+ selected edge(s)/curve(s) OR an explicit Global/Local Axis or Gridline.
    /// Supports multiple separate edges at once (live sliding intersection!).
    pub fn apply_edge_fix_from_selection(
        &mut self,
        explicit_target: Option<EdgeFixTarget>,
    ) -> Result<String, &'static str> {
        self.finish_draw_stroke();
        let targets: Vec<EdgeFixTarget> = if let Some(t) = explicit_target {
            vec![t]
        } else {
            self.effective_selected_edge_targets()
        };
        if targets.is_empty() {
            return Err("Shift-select 1+ point and 1+ edge, curve, axis, or gridline for Edge Fix");
        }
        // Prefer explicitly picked anchors; fallback to selected_points
        let candidate_anchors: Vec<ConstraintAnchor> = if !self.selected_anchors.is_empty() {
            self.selected_anchors.clone()
        } else {
            self.selected_points
                .iter()
                .map(|&i| ConstraintAnchor::Point(i))
                .collect()
        };
        let mut created = 0usize;
        let mut ids = Vec::new();
        for &anchor in &candidate_anchors {
            let Some(pi) = anchor.point_idx() else {
                continue;
            };
            for &target in &targets {
                // Skip attaching a segment's own defining vertex back onto itself when selected via group
                let host_pts = self.data.resolve_edge_fix_target_points(target);
                if host_pts.contains(&pi) {
                    continue;
                }
                if let Some((cid, was_created)) =
                    self.data.get_or_create_point_on_object_constraint(pi, target)
                {
                    ids.push(cid);
                    if was_created {
                        created += 1;
                    }
                }
            }
        }
        if ids.is_empty() {
            return Err("Select a point (not owned by the edge) + 1 or more edges/curves/axes/gridlines for Edge Fix");
        }
        self.data.solve_constraints(&[]);
        self.refresh_solver_diagnostics();
        if let Some(&last_id) = ids.last() {
            self.select_constraint(last_id);
            self.selected_constraint_ids = ids;
        }
        if created > 0 {
            let lbl = if targets.len() == 1 {
                self.data.edge_fix_target_label(targets[0])
            } else {
                format!("{} targets", targets.len())
            };
            Ok(format!("Edge Fix attached to {lbl} ({created} constraint(s))"))
        } else {
            Ok("Edge Fix already exists on selected target(s) (focused)".to_owned())
        }
    }

    /// FreeCAD Local Horizontal (`H`): aligns 2 selected points/origins OR 1+ straight edges along local Datum U / triad U.
    pub fn apply_horizontal_from_selection(&mut self) -> Result<String, &'static str> {
        self.finish_draw_stroke();
        let wp = self.effective_constraint_workplane();
        let mut pairs = self.selected_straight_anchor_pairs();
        if pairs.is_empty() {
            let anchors = self.effective_ruler_anchors();
            if anchors.len() >= 2 {
                for w in anchors.windows(2) {
                    pairs.push((w[0], w[1]));
                }
            }
        }
        if pairs.is_empty() {
            return Err("Select 2 points/origins or 1+ straight edge for Local Horizontal (H)");
        }
        let mut created = 0usize;
        let mut ids = Vec::new();
        for (a, b) in pairs {
            if let Some((cid, was_created)) = self.data.get_or_create_horizontal_constraint(a, b, wp) {
                ids.push(cid);
                if was_created {
                    created += 1;
                }
            }
        }
        if ids.is_empty() {
            return Err("Pick 2 distinct anchors for Horizontal");
        }
        self.data.solve_constraints(&[]);
        self.refresh_solver_diagnostics();
        if let Some(&last_id) = ids.last() {
            self.select_constraint(last_id);
            self.selected_constraint_ids = ids;
        }
        let scope = if self.data.support.frame().is_some() {
            "Local Datum"
        } else {
            wp.short_label()
        };
        if created > 0 {
            Ok(format!("Applied {scope} Horizontal ({created})"))
        } else {
            Ok("Horizontal constraint already exists (focused)".to_owned())
        }
    }

    /// FreeCAD Local Vertical (`V`): aligns 2 selected points/origins OR 1+ straight edges along local Datum V / triad V.
    pub fn apply_vertical_from_selection(&mut self) -> Result<String, &'static str> {
        self.finish_draw_stroke();
        let wp = self.effective_constraint_workplane();
        let mut pairs = self.selected_straight_anchor_pairs();
        if pairs.is_empty() {
            let anchors = self.effective_ruler_anchors();
            if anchors.len() >= 2 {
                for w in anchors.windows(2) {
                    pairs.push((w[0], w[1]));
                }
            }
        }
        if pairs.is_empty() {
            return Err("Select 2 points/origins or 1+ straight edge for Local Vertical (V)");
        }
        let mut created = 0usize;
        let mut ids = Vec::new();
        for (a, b) in pairs {
            if let Some((cid, was_created)) = self.data.get_or_create_vertical_constraint(a, b, wp) {
                ids.push(cid);
                if was_created {
                    created += 1;
                }
            }
        }
        if ids.is_empty() {
            return Err("Pick 2 distinct anchors for Vertical");
        }
        self.data.solve_constraints(&[]);
        self.refresh_solver_diagnostics();
        if let Some(&last_id) = ids.last() {
            self.select_constraint(last_id);
            self.selected_constraint_ids = ids;
        }
        let scope = if self.data.support.frame().is_some() {
            "Local Datum"
        } else {
            wp.short_label()
        };
        if created > 0 {
            Ok(format!("Applied {scope} Vertical ({created})"))
        } else {
            Ok("Vertical constraint already exists (focused)".to_owned())
        }
    }

    /// FreeCAD Parallel (`P`): constrains 2+ straight edges, 4 points, or 1+ edge/2 points + an Axis/Gridline to stay parallel.
    pub fn apply_parallel_from_selection(&mut self) -> Result<String, &'static str> {
        self.finish_draw_stroke();
        let wp = self.effective_constraint_workplane();
        let pairs = self.selected_straight_anchor_pairs();
        let ref_lines = self.selected_reference_line_targets();
        let mut created = 0usize;
        let mut ids = Vec::new();
        if !ref_lines.is_empty() && !pairs.is_empty() {
            let target = ref_lines[0];
            for &(a, b) in &pairs {
                if let Some((cid, was_created)) = self
                    .data
                    .get_or_create_parallel_to_target_constraint(a, b, target, wp)
                {
                    ids.push(cid);
                    if was_created {
                        created += 1;
                    }
                }
            }
        } else if !ref_lines.is_empty() {
            let anchors = self.effective_ruler_anchors();
            if anchors.len() >= 2
                && let Some((cid, was_created)) = self
                    .data
                    .get_or_create_parallel_to_target_constraint(anchors[0], anchors[1], ref_lines[0], wp)
            {
                ids.push(cid);
                if was_created {
                    created += 1;
                }
            }
        } else if pairs.len() >= 2 {
            let (a0, b0) = pairs[0];
            for &(c, d) in &pairs[1..] {
                if let Some((cid, was_created)) =
                    self.data.get_or_create_parallel_constraint(a0, b0, c, d, wp)
                {
                    ids.push(cid);
                    if was_created {
                        created += 1;
                    }
                }
            }
        } else {
            let anchors = self.effective_ruler_anchors();
            if anchors.len() == 4
                && let Some((cid, was_created)) = self.data.get_or_create_parallel_constraint(
                    anchors[0], anchors[1], anchors[2], anchors[3], wp,
                )
            {
                ids.push(cid);
                if was_created {
                    created += 1;
                }
            }
        }
        if ids.is_empty() {
            return Err("Select 2+ straight edges, 4 points, or an edge/2 points + Axis/Gridline for Parallel (P)");
        }
        self.data.solve_constraints(&[]);
        self.refresh_solver_diagnostics();
        if let Some(&last_id) = ids.last() {
            self.select_constraint(last_id);
            self.selected_constraint_ids = ids;
        }
        Ok(if created > 0 {
            format!("Applied Parallel ({created})")
        } else {
            "Parallel constraint already exists (focused)".to_owned()
        })
    }

    pub fn can_apply_perpendicular_from_selection(&self) -> bool {
        let pairs = self.selected_straight_anchor_pairs();
        let ref_lines = self.selected_reference_line_targets();
        if pairs.len() >= 2 {
            return true;
        }
        let n = self.effective_ruler_anchors().len();
        if !ref_lines.is_empty() && (!pairs.is_empty() || n == 2) {
            return true;
        }
        n == 3 || n == 4
    }

    /// FreeCAD Perpendicular (`N`): constrains 2 straight edges, 3 corner points, 4 points, or an edge/2 points + Axis/Gridline to 90°.
    pub fn apply_perpendicular_from_selection(&mut self) -> Result<String, &'static str> {
        self.finish_draw_stroke();
        let wp = self.effective_constraint_workplane();
        let pairs = self.selected_straight_anchor_pairs();
        let ref_lines = self.selected_reference_line_targets();
        let mut ids = Vec::new();
        let mut created = 0usize;
        if !ref_lines.is_empty() && !pairs.is_empty() {
            let target = ref_lines[0];
            for &(a, b) in &pairs {
                if let Some((cid, was_created)) = self
                    .data
                    .get_or_create_perpendicular_to_target_constraint(a, b, target, wp)
                {
                    ids.push(cid);
                    if was_created {
                        created += 1;
                    }
                }
            }
        } else if !ref_lines.is_empty() {
            let anchors = self.effective_ruler_anchors();
            if anchors.len() >= 2
                && let Some((cid, was_created)) = self
                    .data
                    .get_or_create_perpendicular_to_target_constraint(
                        anchors[0], anchors[1], ref_lines[0], wp,
                    )
            {
                ids.push(cid);
                if was_created {
                    created += 1;
                }
            }
        } else if pairs.len() >= 2 {
            let (a0, b0) = pairs[0];
            let (c0, d0) = pairs[1];
            if let Some((cid, was_created)) =
                self.data.get_or_create_perpendicular_constraint(a0, b0, c0, d0, wp)
            {
                ids.push(cid);
                if was_created {
                    created += 1;
                }
            }
        } else {
            let anchors = self.effective_ruler_anchors();
            if anchors.len() == 3 {
                if let Some((cid, was_created)) = self.data.get_or_create_perpendicular_constraint(
                    anchors[0], anchors[1], anchors[1], anchors[2], wp,
                ) {
                    ids.push(cid);
                    if was_created {
                        created += 1;
                    }
                }
            } else if anchors.len() == 4
                && let Some((cid, was_created)) = self.data.get_or_create_perpendicular_constraint(
                    anchors[0], anchors[1], anchors[2], anchors[3], wp,
                )
            {
                ids.push(cid);
                if was_created {
                    created += 1;
                }
            }
        }
        if ids.is_empty() {
            return Err("Select 2 straight edges, 3 corner points, 4 points, or an edge/2 points + Axis/Gridline for Perpendicular (N)");
        }
        self.data.solve_constraints(&[]);
        self.refresh_solver_diagnostics();
        if let Some(&last_id) = ids.last() {
            self.select_constraint(last_id);
            self.selected_constraint_ids = ids;
        }
        Ok(if created > 0 {
            "Applied Perpendicular (90°)".to_owned()
        } else {
            "Perpendicular constraint already exists (focused)".to_owned()
        })
    }

    /// FreeCAD Tangent (`T`): constrains 2 selected curves/edges/axes/gridlines (line/axis + circle/ellipse/arc, circle + circle, curve + curve).
    pub fn apply_tangent_from_selection(&mut self) -> Result<String, &'static str> {
        self.finish_draw_stroke();
        let targets = self.effective_selected_edge_targets();
        if targets.len() < 2 {
            return Err("Shift-select 2 curves/edges/axes (e.g. Line/Axis + Circle/Ellipse/Arc) for Tangent (T)");
        }
        let t_a = targets[0];
        let t_b = targets[1];
        let pts_a = self.data.resolve_edge_fix_target_points(t_a);
        let pts_b = self.data.resolve_edge_fix_target_points(t_b);
        let shared = pts_a.iter().copied().find(|p| pts_b.contains(p));
        let Some((cid, was_created)) = self.data.get_or_create_tangent_constraint(t_a, t_b, shared)
        else {
            return Err("Cannot apply Tangent to selected pair");
        };
        self.data.solve_constraints(&[]);
        self.refresh_solver_diagnostics();
        self.select_constraint(cid);
        Ok(if was_created {
            "Applied Tangent constraint".to_owned()
        } else {
            "Tangent constraint already exists (focused)".to_owned()
        })
    }

    pub fn can_apply_symmetry_from_selection(&self) -> bool {
        let eff_anchors = self.effective_ruler_anchors();
        let edges = self.effective_selected_edge_targets();
        let straight = self.selected_straight_anchor_pairs();
        eff_anchors.len() == 3
            || (eff_anchors.len() == 2 && !edges.is_empty())
            || (eff_anchors.len() == 1 && !straight.is_empty())
    }

    /// FreeCAD Symmetry / Midpoint (`S`):
    /// - 3 anchors `[A, B, Center]` -> Center is symmetric midpoint of A and B
    /// - 2 anchors `[A, B]` + 1 edge/axis/gridline -> A and B mirror symmetrically across the edge/axis/gridline
    /// - 1 straight edge + 1 anchor `M` -> M is symmetric midpoint of the edge!
    pub fn apply_symmetry_from_selection(&mut self) -> Result<String, &'static str> {
        self.finish_draw_stroke();
        let edges = self.effective_selected_edge_targets();
        let straight = self.selected_straight_anchor_pairs();
        let eff_anchors = self.effective_ruler_anchors();

        let res = if eff_anchors.len() == 2 && !edges.is_empty() {
            self.data.get_or_create_symmetry_line_constraint(
                eff_anchors[0],
                eff_anchors[1],
                edges[0],
            )
        } else if eff_anchors.len() == 1 && !straight.is_empty() {
            let (ea, eb) = straight[0];
            self.data
                .get_or_create_symmetry_point_constraint(ea, eb, eff_anchors[0])
        } else if eff_anchors.len() == 3 {
            self.data.get_or_create_symmetry_point_constraint(
                eff_anchors[0],
                eff_anchors[1],
                eff_anchors[2],
            )
        } else {
            None
        };
        let Some((cid, was_created)) = res else {
            return Err("Select 3 points (A, B, Midpoint), 2 points + 1 edge/axis/gridline, or 1 straight edge + 1 point for Symmetry (S)");
        };
        self.data.solve_constraints(&[]);
        self.refresh_solver_diagnostics();
        self.select_constraint(cid);
        Ok(if was_created {
            "Applied Symmetry / Midpoint constraint".to_owned()
        } else {
            "Symmetry constraint already exists (focused)".to_owned()
        })
    }

    /// FreeCAD Equal (`E`):
    /// - 2+ straight edges -> Equal length
    /// - 2+ circles/arcs -> Equal radius
    /// - 1 single 3-point Ellipse -> Equal semi-axes (turns into exact parametric Circle!)
    pub fn apply_equal_from_selection(&mut self) -> Result<String, &'static str> {
        self.finish_draw_stroke();
        let straight = self.selected_straight_anchor_pairs();
        let targets = self.effective_selected_edge_targets();
        let mut created = 0usize;
        let mut ids = Vec::new();

        if straight.len() >= 2 {
            let (a0, b0) = straight[0];
            for &(c, d) in &straight[1..] {
                if let Some((cid, was_created)) =
                    self.data.get_or_create_equal_segments_constraint(a0, b0, c, d)
                {
                    ids.push(cid);
                    if was_created {
                        created += 1;
                    }
                }
            }
        } else {
            let curve_targets: Vec<EdgeFixTarget> = targets
                .iter()
                .copied()
                .filter(|t| matches!(t, EdgeFixTarget::CurveSegment(_)))
                .collect();
            if curve_targets.len() >= 2 {
                let first = curve_targets[0];
                for &other in &curve_targets[1..] {
                    if let Some((cid, was_created)) =
                        self.data.get_or_create_equal_curves_constraint(first, other)
                    {
                        ids.push(cid);
                        if was_created {
                            created += 1;
                        }
                    }
                }
            } else if curve_targets.len() == 1
                && let EdgeFixTarget::CurveSegment(sid) = curve_targets[0]
                && let Some(seg) = self.data.segments.iter().find(|s| s.id == sid)
                && matches!(
                    seg.effective_kind(),
                    CurvePrimitiveKind::Circle | CurvePrimitiveKind::Ellipse
                )
                && seg.point_indices.len() >= 3
            {
                let c = ConstraintAnchor::Point(seg.point_indices[0]);
                let p1 = ConstraintAnchor::Point(seg.point_indices[1]);
                let p2 = ConstraintAnchor::Point(seg.point_indices[2]);
                if let Some((cid, was_created)) =
                    self.data.get_or_create_equal_segments_constraint(c, p1, c, p2)
                {
                    ids.push(cid);
                    if was_created {
                        created += 1;
                    }
                }
            }
        }
        if ids.is_empty() {
            return Err("Select 2+ straight edges, 2+ circles/arcs, or 1 ellipse for Equal (E)");
        }
        self.data.solve_constraints(&[]);
        self.refresh_solver_diagnostics();
        if let Some(&last_id) = ids.last() {
            self.select_constraint(last_id);
            self.selected_constraint_ids = ids;
        }
        Ok(if created > 0 {
            format!("Applied Equal constraint ({created})")
        } else {
            "Equal constraint already exists (focused)".to_owned()
        })
    }

    pub fn create_constraint_from_selection(&mut self) -> Result<String, &'static str> {
        self.create_constraint_from_selection_in_workplane(self.active_workplane)
    }

    pub fn create_constraint_from_selection_in_workplane(
        &mut self,
        view_wp: WorkplaneKind,
    ) -> Result<String, &'static str> {
        self.finish_draw_stroke();
        self.active_workplane = view_wp;
        let on_plane = self.data.support.frame().is_some();
        if !on_plane && !self.can_create_constraints_in_view() {
            return Err("Switch to an orthographic view (Top / Front / Right) on the View Cube to add axis dimensions, or use Direct Distance / Geometric Constraints");
        }
        let anchors = self.effective_ruler_anchors();
        let eff_wp = if on_plane {
            WorkplaneKind::from_support(&self.data.support)
        } else if view_wp != WorkplaneKind::Free3D {
            view_wp
        } else {
            self.effective_constraint_workplane()
        };
        let straight = self.selected_straight_anchor_pairs();
        if anchors.is_empty() && straight.len() == 1 {
            let filter = if self.pending_distance_direct {
                DistanceAxisFilter::Direct
            } else {
                let avail = self.available_distance_axes();
                let axis = if avail.contains(&self.pending_distance_axis) {
                    self.pending_distance_axis
                } else {
                    avail[0]
                };
                Self::axis_to_distance_filter(axis)
            };
            return self.create_distance_from_selection(filter);
        }
        if anchors.is_empty() && straight.len() >= 2 {
            return self.create_angle_from_selection();
        }
        match anchors.as_slice() {
            &[a, b] => {
                let (filter, axis_lbl) = if self.pending_distance_direct {
                    (DistanceAxisFilter::Direct, "Direct")
                } else {
                    let avail = self.available_distance_axes();
                    let axis = if avail.contains(&self.pending_distance_axis) {
                        self.pending_distance_axis
                    } else {
                        avail[0]
                    };
                    let lbl = if on_plane {
                        match axis {
                            AxisDir::X => "Local X (U)",
                            AxisDir::Y => "Local Y (V)",
                            AxisDir::Z => "Z",
                        }
                    } else {
                        axis.label()
                    };
                    (Self::axis_to_distance_filter(axis), lbl)
                };
                if let Some((cid, created)) =
                    self.data
                        .get_or_create_axis_distance_constraint(a, b, filter, eff_wp)
                {
                    self.data.solve_constraints(&[]);
                    self.refresh_solver_diagnostics();
                    self.select_constraint(cid);
                    if created {
                        Ok(format!(
                            "Created {} {axis_lbl} Distance ({} <-> {})",
                            if on_plane { "Datum" } else { eff_wp.short_label() },
                            a.short_label(),
                            b.short_label()
                        ))
                    } else {
                        Ok("Selected distance is already constrained between these points (focused)".to_owned())
                    }
                } else {
                    Err("Pick 2 distinct anchors for Distance")
                }
            }
            &[a, corner, c] => {
                if let Some((cid, created)) =
                    self.data.get_or_create_angle_constraint_on(a, corner, c, eff_wp)
                {
                    self.data.solve_constraints(&[]);
                    self.refresh_solver_diagnostics();
                    self.select_constraint(cid);
                    if created {
                        Ok(format!(
                            "Created {} Angle ({} -> {} -> {})",
                            if on_plane { "Datum Local" } else { eff_wp.short_label() },
                            a.short_label(),
                            corner.short_label(),
                            c.short_label()
                        ))
                    } else {
                        Ok(format!(
                            "Angle already exists at {} (focused)",
                            corner.short_label()
                        ))
                    }
                } else {
                    Err("Pick 3 distinct anchors (A -> Corner -> C) for Angle")
                }
            }
            &[p1, p2, p3, p4] => {
                if let Some((cid, created)) =
                    self.data
                        .get_or_create_angle4_constraint(p1, p2, p3, p4, eff_wp)
                {
                    self.data.solve_constraints(&[]);
                    self.refresh_solver_diagnostics();
                    self.select_constraint(cid);
                    if created {
                        Ok(format!(
                            "Created {} 4-Pt Angle ({}..{} <-> {}..{})",
                            if on_plane { "Datum Local" } else { eff_wp.short_label() },
                            p1.short_label(),
                            p2.short_label(),
                            p3.short_label(),
                            p4.short_label()
                        ))
                    } else {
                        Ok("4-Pt Angle already exists on this plane (focused)".to_owned())
                    }
                } else {
                    Err("Pick 4 anchors with non-degenerate segments (P1->P2, P3->P4)")
                }
            }
            _ => Err("Select 2 anchors (or 1 edge) for Distance, 3 for Corner Angle, or 4 (or 2 edges) for Segment Angle"),
        }
    }

    pub fn merge_selected_vertices(&mut self) -> Result<String, &'static str> {
        self.finish_draw_stroke();
        if self.selected_points.len() != 2 {
            return Err("Select exactly 2 vertices to Merge");
        }
        let keep_raw = self.selected_points[0];
        let drop_raw = self.selected_points[1];
        if !self.data.merge_vertices(keep_raw, drop_raw) {
            return Err("Cannot merge selected vertices");
        }
        let final_idx = if keep_raw > drop_raw {
            keep_raw - 1
        } else {
            keep_raw
        };
        self.clear_selection();
        self.selected_points = vec![final_idx];
        self.last_active_point = Some(final_idx);
        self.selection_focus = SketchSelectionFocus::Points;
        Ok(format!("Merged Pt {} into Pt {}", drop_raw + 1, final_idx + 1))
    }

    pub fn select_handle(&mut self, target: HandleTarget, point_idx: usize, is_out: bool) {
        if !self.selected_points.contains(&point_idx) {
            self.selected_points.push(point_idx);
        }
        self.last_active_point = Some(point_idx);
        self.selected_handle = Some(SelectedBezierHandle {
            target,
            point_idx,
            is_out,
        });
        self.selection_focus = SketchSelectionFocus::Handle;
    }

    pub fn select_group(&mut self, seg_id: u64, additive: bool) {
        let Some(pts) = self
            .data
            .segments
            .iter()
            .find(|s| s.id == seg_id)
            .map(|s| s.point_indices.clone())
        else {
            return;
        };
        self.selected_handle = None;
        if !additive {
            self.selected_group_ids.clear();
            self.selected_chain_ids.clear();
            self.selected_split_pieces.clear();
            self.selected_points.clear();
        }
        if additive {
            let prev_group_pts: std::collections::BTreeSet<usize> = self
                .selected_group_ids
                .iter()
                .filter_map(|&gid| self.data.segments.iter().find(|sg| sg.id == gid))
                .flat_map(|sg| sg.point_indices.iter().copied())
                .collect();
            let preserved_loose: Vec<usize> = self
                .selected_points
                .iter()
                .copied()
                .filter(|pi| !prev_group_pts.contains(pi))
                .collect();

            if let Some(pos) = self.selected_group_ids.iter().position(|&id| id == seg_id) {
                self.selected_group_ids.remove(pos);
            } else {
                self.selected_group_ids.push(seg_id);
            }
            self.selected_points = preserved_loose;
            for &gid in &self.selected_group_ids {
                if let Some(s) = self.data.segments.iter().find(|sg| sg.id == gid) {
                    for &pi in &s.point_indices {
                        if !self.selected_points.contains(&pi) {
                            self.selected_points.push(pi);
                        }
                    }
                }
            }
        } else {
            self.selected_group_ids.push(seg_id);
            self.selected_points = pts;
        }
        self.last_active_point = None;
        self.selection_focus = self
            .selected_group_ids
            .last()
            .copied()
            .map(SketchSelectionFocus::Group)
            .unwrap_or(SketchSelectionFocus::None);
    }

    pub fn select_chain(&mut self, chain_id: u64, additive: bool) {
        let pts_world = self.data.vec3_points();
        let Some(pts) = self.data.chain_ordered_points(chain_id, &pts_world) else {
            return;
        };
        self.selected_handle = None;
        if !additive {
            self.selected_chain_ids.clear();
            self.selected_group_ids.clear();
            self.selected_split_pieces.clear();
            self.selected_points.clear();
        }
        if additive {
            if let Some(pos) = self.selected_chain_ids.iter().position(|&id| id == chain_id) {
                self.selected_chain_ids.remove(pos);
            } else {
                self.selected_chain_ids.push(chain_id);
            }
        } else {
            self.selected_chain_ids.push(chain_id);
        }
        for &pi in &pts {
            if !self.selected_points.contains(&pi) {
                self.selected_points.push(pi);
            }
        }
        self.last_active_point = None;
        self.selection_focus = self
            .selected_chain_ids
            .last()
            .copied()
            .map(SketchSelectionFocus::Chain)
            .unwrap_or(SketchSelectionFocus::None);
    }

    pub fn select_split(&mut self, split_id: u64) {
        let pts = self
            .data
            .splits
            .iter()
            .find(|s| s.id == split_id)
            .map(|s| s.split_points.clone())
            .unwrap_or_default();
        self.clear_selection();
        self.selected_points = pts;
        self.selection_focus = SketchSelectionFocus::Split(split_id);
    }

    pub fn select_split_piece(&mut self, split_id: u64, piece_idx: usize, additive: bool) {
        self.selected_handle = None;
        if !additive {
            self.clear_selection();
        }
        let key = (split_id, piece_idx);
        if additive {
            if let Some(p) = self.selected_split_pieces.iter().position(|&x| x == key) {
                self.selected_split_pieces.remove(p);
            } else {
                self.selected_split_pieces.push(key);
            }
        } else {
            self.selected_split_pieces.push(key);
        }
        self.selection_focus = self
            .selected_split_pieces
            .last()
            .copied()
            .map(|(sid, pid)| SketchSelectionFocus::SplitPiece {
                split_id: sid,
                piece_idx: pid,
            })
            .unwrap_or(SketchSelectionFocus::None);
    }

    pub fn select_trim(&mut self, trim_id: u64) {
        let pts = self
            .data
            .trims
            .iter()
            .find(|t| t.id == trim_id)
            .map(|t| vec![t.pt_a, t.pt_b])
            .unwrap_or_default();
        self.clear_selection();
        self.selected_points = pts;
        self.selection_focus = SketchSelectionFocus::Trim(trim_id);
    }

    pub fn select_blend(&mut self, blend_id: u64) {
        self.clear_selection();
        self.selection_focus = SketchSelectionFocus::Blend(blend_id);
    }

    pub fn select_all_points(&mut self) {
        self.selected_points = (0..self.data.points.len()).collect();
        self.selected_anchors = self
            .selected_points
            .iter()
            .map(|&i| ConstraintAnchor::Point(i))
            .collect();
        self.last_active_point = self.selected_points.last().copied();
        self.selected_handle = None;
        self.selected_group_ids.clear();
        self.selected_chain_ids.clear();
        self.selected_split_pieces.clear();
        self.selected_constraint_id = None;
        self.picking_constraint_driver = None;
        self.selected_external_blends.clear();
        self.selected_anchors = self
            .selected_points
            .iter()
            .map(|&i| ConstraintAnchor::Point(i))
            .collect();
        self.selection_focus = if self.selected_points.is_empty() && self.selected_external_blends.is_empty() {
            SketchSelectionFocus::None
        } else {
            SketchSelectionFocus::Points
        };
    }

    pub fn selected_edge_refs(&self) -> Vec<EdgeTargetRef> {
        let mut refs = Vec::new();
        for &cid in &self.selected_chain_ids {
            let r = EdgeTargetRef::Chain(cid);
            if !refs.contains(&r) {
                refs.push(r);
            }
        }
        for &gid in &self.selected_group_ids {
            let r = EdgeTargetRef::Segment(gid);
            if !refs.contains(&r) {
                refs.push(r);
            }
        }
        for &(split_id, piece_idx) in &self.selected_split_pieces {
            let r = EdgeTargetRef::SplitPiece {
                split_id,
                piece_idx,
            };
            if !refs.contains(&r) {
                refs.push(r);
            }
        }
        refs
    }

    /// Returns `(host_edge, split_vertices)` for multi-pass **Mark Split**:
    /// Accepts `1 explicit Edge + 1+ Vertices` (contact or off-edge/control point),
    /// OR `1+ Vertices` lying on an edge or uniquely owned by a single Point Group curve.
    pub fn split_candidate_from_selection(&self) -> Option<(EdgeTargetRef, Vec<usize>)> {
        let edges = self.selected_edge_refs();
        if edges.len() == 1 {
            let host = self.data.canonical_split_host(edges[0]);
            let mut pts: Vec<usize> = self
                .selected_points
                .iter()
                .copied()
                .filter(|&pi| {
                    !self.selected_group_ids.iter().any(|&gid| {
                        self.data
                            .segments
                            .iter()
                            .find(|s| s.id == gid)
                            .is_some_and(|s| s.point_indices.contains(&pi))
                    })
                })
                .collect();
            if pts.is_empty()
                && let Some(active_pi) = self.last_active_point
                && self.selected_points.contains(&active_pi)
            {
                pts.push(active_pi);
            }
            if !pts.is_empty() {
                return Some((host, pts));
            }
        }
        if !self.selected_points.is_empty() {
            let pts: Vec<usize> = self.selected_points.clone();
            if let Some(host) = self.data.find_common_edge_for_points(&pts, Vec3::Z, 0.35) {
                return Some((self.data.canonical_split_host(host), pts));
            }
            // If all selected vertices belong cleanly to a single curve group, mark perpendicular split(s) against it!
            let matching_segs: Vec<u64> = self
                .data
                .segments
                .iter()
                .filter(|s| {
                    s.effective_kind() != CurvePrimitiveKind::None
                        && pts.iter().all(|pi| s.point_indices.contains(pi))
                })
                .map(|s| s.id)
                .collect();
            if matching_segs.len() == 1 {
                return Some((EdgeTargetRef::Segment(matching_segs[0]), pts));
            }
        }
        None
    }

    pub fn has_split_mark_on_selection(&self) -> bool {
        if self.selected_points.is_empty() {
            return false;
        }
        self.data.splits.iter().any(|sp| {
            sp.marks
                .iter()
                .any(|m| self.selected_points.contains(&m.point_idx))
                || (sp.marks.is_empty()
                    && sp
                        .split_points
                        .iter()
                        .any(|pi| self.selected_points.contains(pi)))
        })
    }

    pub fn remove_split_marks_from_selection(&mut self) -> Option<String> {
        self.finish_draw_stroke();
        let removed = self
            .data
            .remove_split_marks_for_points(&self.selected_points, Vec3::Z);
        if removed > 0 {
            Some(format!("Removed {removed} split mark(s)"))
        } else {
            None
        }
    }

    pub fn create_split_from_selection(&mut self, fallback_n: Vec3) -> Result<String, &'static str> {
        self.finish_draw_stroke();
        let Some((host_ref, split_pts)) = self.split_candidate_from_selection() else {
            return Err("Select 1 curve + 1+ vertex (or vertex on/owned by curve) to Mark Split");
        };
        if let Some(sid) = self.data.create_split(host_ref, &split_pts, fallback_n) {
            self.select_split(sid);
            Ok("Marked split on curve (select piece & X to dot/hide)".to_owned())
        } else {
            Err("Could not mark split on curve")
        }
    }

    /// Toggles construction/dotted state (`X` key or Construction button) for selected split part(s),
    /// Curve Group(s), Chain(s), or Blend(s). Dotted split parts disappear when closing the sketch.
    pub fn toggle_selected_construction(&mut self) -> Option<&'static str> {
        self.finish_draw_stroke();
        if !self.selected_split_pieces.is_empty()
            || matches!(self.selection_focus, SketchSelectionFocus::SplitPiece { .. })
        {
            let mut keys = self.selected_split_pieces.clone();
            if let SketchSelectionFocus::SplitPiece {
                split_id,
                piece_idx,
            } = self.selection_focus
                && !keys.contains(&(split_id, piece_idx))
            {
                keys.push((split_id, piece_idx));
            }
            let any_visible = keys.iter().any(|&(sid, pid)| {
                self.data
                    .splits
                    .iter()
                    .find(|s| s.id == sid)
                    .is_some_and(|s| !s.hidden_pieces.contains(&pid))
            });
            let mut toggled = false;
            for (sid, pid) in keys {
                if let Some(sp) = self.data.splits.iter_mut().find(|s| s.id == sid) {
                    if any_visible {
                        sp.hidden_pieces.insert(pid);
                    } else {
                        sp.hidden_pieces.remove(&pid);
                    }
                    toggled = true;
                }
            }
            return toggled.then_some(if any_visible {
                "Split piece dotted (hidden when sketch closes)"
            } else {
                "Split piece restored solid"
            });
        }

        match self.selection_focus {
            SketchSelectionFocus::Group(gid) => {
                let mut gids = self.selected_group_ids.clone();
                if !gids.contains(&gid) {
                    gids.push(gid);
                }
                let next = gids.iter().any(|&id| {
                    self.data
                        .segments
                        .iter()
                        .find(|s| s.id == id)
                        .is_some_and(|s| !s.is_construction)
                });
                let mut changed = false;
                for id in gids {
                    if let Some(seg) = self.data.segments.iter_mut().find(|s| s.id == id) {
                        seg.is_construction = next;
                        changed = true;
                    }
                }
                changed.then_some(if next {
                    "Curve marked construction (dotted)"
                } else {
                    "Curve restored solid"
                })
            }
            SketchSelectionFocus::Chain(cid) => {
                if let Some(ch) = self.data.chains.iter_mut().find(|c| c.id == cid) {
                    ch.is_construction = !ch.is_construction;
                    Some(if ch.is_construction {
                        "Chain marked construction (dotted)"
                    } else {
                        "Chain restored solid"
                    })
                } else {
                    None
                }
            }
            SketchSelectionFocus::Blend(bid) => {
                if let Some(bl) = self.data.blends.iter_mut().find(|b| b.id == bid) {
                    bl.is_construction = !bl.is_construction;
                    Some(if bl.is_construction {
                        "Blend marked construction (dotted)"
                    } else {
                        "Blend restored solid"
                    })
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    /// Unified Blend triggered identically by either 2 selected curves OR 2 endpoints.
    /// Stores pure curve references (`edge_a, edge_b, t_a, t_b`) with zero synthetic points.
    pub fn create_blend_from_selection(&mut self, fallback_n: Vec3) -> Result<String, &'static str> {
        self.finish_draw_stroke();
        let explicit = self.selected_edge_refs();
        if explicit.len() >= 2 && self.selection_focus != SketchSelectionFocus::Points {
            if let Some(bid) = self
                .data
                .create_blend_between_edges(explicit[0], explicit[1], 2, fallback_n)
            {
                self.select_blend(bid);
                return Ok("Created G2 Blend Curve".to_owned());
            }
        }
        if self.selected_points.len() == 2 {
            let (pa, pb) = (self.selected_points[0], self.selected_points[1]);
            let (ea, eb) = if explicit.len() >= 2 {
                (explicit[0], explicit[1])
            } else if let Some(pair) = self.data.find_two_edges_for_points(pa, pb, fallback_n, 0.35)
            {
                pair
            } else {
                return Err("Select 2 curves or 2 endpoints on distinct curves to Blend");
            };
            if let Some(bid) = self.data.create_blend(ea, pa, eb, pb, 2, fallback_n) {
                self.select_blend(bid);
                return Ok("Created G2 Blend Curve".to_owned());
            }
        }
        if explicit.len() >= 2
            && let Some(bid) = self
                .data
                .create_blend_between_edges(explicit[0], explicit[1], 2, fallback_n)
        {
            self.select_blend(bid);
            return Ok("Created G2 Blend Curve".to_owned());
        }
        Err("Select 2 curves or 2 endpoints to Blend")
    }

    pub fn group_selection(&mut self) -> Result<String, &'static str> {
        self.finish_draw_stroke();

        // Grouping selected points into a flat Point Group (Polyline by default; can share x2 points).
        if self.selected_points.is_empty() {
            return Err("Select points to create a Point Group");
        }
        let pts = self.selected_points.clone();
        if let Some(gid) = self.data.group_points(&pts, Some(CurvePrimitiveKind::Polyline)) {
            let count = pts.len();
            self.select_group(gid, false);
            Ok(format!("Grouped {count} point(s)"))
        } else {
            Err("Nothing to group")
        }
    }

    /// Non-destructive delete:
    /// - Deleting a Group removes ONLY the group wrapper without deleting point entities.
    /// - Deleting a Split restores the unsplit curve without deleting points.
    /// - Deleting a Blend removes ONLY the Blend curve without touching points or groups.
    /// - Deleting selected Points (`SketchSelectionFocus::Points`) removes those vertices.
    pub fn delete_active_selection(&mut self) -> Option<&'static str> {
        self.finish_draw_stroke();
        match self.selection_focus {
            SketchSelectionFocus::Chain(cid) => {
                let removed = self.data.ungroup_chain(cid);
                self.clear_selection();
                removed.then_some("Removed legacy chain")
            }
            SketchSelectionFocus::Split(sid)
            | SketchSelectionFocus::SplitPiece { split_id: sid, .. } => {
                let removed = self.data.ungroup_split(sid);
                self.clear_selection();
                removed.then_some("Split deleted (curve & points kept)")
            }
            SketchSelectionFocus::Trim(tid) => {
                let removed = self.data.ungroup_trim(tid);
                self.clear_selection();
                removed.then_some("Trim deleted")
            }
            SketchSelectionFocus::Blend(bid) => {
                let removed = self.data.ungroup_blend(bid);
                self.clear_selection();
                removed.then_some("Blend deleted")
            }
            SketchSelectionFocus::Constraint(cid) => {
                let mut cids = std::mem::take(&mut self.selected_constraint_ids);
                if !cids.contains(&cid) {
                    cids.push(cid);
                }
                let prev = self.data.constraints.len();
                self.data.constraints.retain(|c| !cids.contains(&c.id));
                self.clear_selection();
                (self.data.constraints.len() < prev).then_some("Constraint(s) deleted")
            }
            SketchSelectionFocus::Group(gid) => {
                let mut gids = std::mem::take(&mut self.selected_group_ids);
                if !gids.contains(&gid) {
                    gids.push(gid);
                }
                let mut any = false;
                for id in gids {
                    any |= self.data.delete_segment(id);
                }
                self.clear_selection();
                any.then_some("Group deleted (points kept)")
            }
            SketchSelectionFocus::Handle => {
                if let Some(sh) = self.selected_handle {
                    if let HandleTarget::Segment(sid) = sh.target {
                        self.data.set_segment_point_handle_mode(
                            sid,
                            sh.point_idx,
                            BezierHandleMode::Auto,
                        );
                    }
                    self.selected_handle = None;
                    self.selection_focus = SketchSelectionFocus::Points;
                    Some("Reset handle to Auto")
                } else {
                    None
                }
            }
            SketchSelectionFocus::Points => self
                .delete_selected_points()
                .then_some("Deleted selected point(s)"),
            SketchSelectionFocus::None => None,
        }
    }

    pub fn delete_selected_points(&mut self) -> bool {
        if self.selected_points.is_empty() {
            return false;
        }
        self.finish_draw_stroke();
        let victims = std::mem::take(&mut self.selected_points);
        self.data.remove_points(&victims);
        self.selected_handle = None;
        self.selected_group_ids.clear();
        self.selected_chain_ids.clear();
        self.selected_split_pieces.clear();
        self.selected_constraint_id = None;
        self.selected_constraint_ids.clear();
        self.last_active_point = None;
        self.selection_focus = SketchSelectionFocus::None;
        true
    }
}

#[derive(Clone, Debug, Default)]
pub struct PlaneDraftSession {
    pub editing_entity: Option<Entity>,
    pub name: String,
    pub data: DatumPlaneData,
    pub eyedropper_active: bool,
}

impl PlaneDraftSession {
    pub fn new(name: impl Into<String>, data: DatumPlaneData) -> Self {
        Self {
            editing_entity: None,
            name: name.into(),
            data,
            eyedropper_active: false,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct BoxSelectState {
    pub start: Pos2,
    pub current: Pos2,
    pub additive: bool,
}

impl BoxSelectState {
    pub fn rect(self) -> Rect {
        Rect::from_two_pos(self.start, self.current)
    }

    pub fn is_active_drag(self) -> bool {
        self.start.distance(self.current) >= 5.0
    }
}

#[derive(Clone, Debug)]
pub enum ModalBaseline {
    SketchPoints {
        initial_points: Vec<(usize, Vec3)>,
    },
    BezierHandle {
        target: HandleTarget,
        point_idx: usize,
        is_out: bool,
        anchor: Vec3,
        initial_offset: Vec3,
    },
    PlaneDraft {
        initial_data: DatumPlaneData,
    },
    SceneObjects {
        initial: Vec<(Entity, Transform, Option<DatumPlaneData>)>,
    },
}

#[derive(Clone, Debug)]
pub struct ModalTransformState {
    pub kind: TransformOpKind,
    pub axis: AxisConstraint,
    pub start_cursor: Pos2,
    pub centroid: Vec3,
    pub view_normal: Vec3,
    pub start_ray_hit: Vec3,
    pub start_angle_rad: f32,
    pub typed_input: String,
    pub readout: String,
    pub baseline: ModalBaseline,
    pub pre_snapshot: UndoRecord,
}

#[derive(Clone, Debug)]
pub struct GizmoDragState {
    pub axis: GizmoAxis,
    pub gizmo_origin: Vec3,
    pub view_normal: Vec3,
    pub start_axis_param: f32,
    pub start_plane_hit: Vec3,
    pub baseline: ModalBaseline,
    pub pre_snapshot: UndoRecord,
}

#[derive(Clone, Debug)]
pub enum CapturedPayload {
    Mesh(Arc<Mesh>),
    Sketch(SketchData),
    Plane(DatumPlaneData),
    NurbsSurface(CadSurfaceData),
}

#[derive(Clone, Debug)]
pub struct CapturedObject {
    pub obj: CadSceneObject,
    pub transform: Transform,
    pub payload: CapturedPayload,
}

#[derive(Clone, Debug)]
pub struct CapturedReferenceImage {
    pub obj: CadSceneObject,
    pub texture: std::sync::Arc<crate::cad_io::EmbeddedTextureData>,
    pub pixel_width: u32,
    pub pixel_height: u32,
    pub width_m: f32,
    pub height_m: f32,
    pub lock_aspect: bool,
    pub opacity: f32,
    pub position: [f32; 3],
    pub rotation_deg: [f32; 3],
    pub scale: f32,
}

#[derive(Clone, Debug)]
pub struct CapturedImportedMesh {
    pub obj: CadSceneObject,
    pub payload: std::sync::Arc<crate::cad_io::ImportedMeshPayload>,
    pub position: [f32; 3],
    pub rotation_deg: [f32; 3],
    pub scale: [f32; 3],
    pub uniform_scale: bool,
}

#[derive(Clone, Debug, Default)]
pub struct SceneSnapshot {
    pub objects: Vec<CapturedObject>,
    pub setup_images: Vec<CapturedReferenceImage>,
    pub setup_meshes: Vec<CapturedImportedMesh>,
    pub setup_captured: bool,
    pub mode: BottomToolMode,
    pub sketch_draft: Option<SketchDraftSession>,
    pub plane_draft: Option<PlaneDraftSession>,
    pub editing_created_order: Option<u64>,
}

/// Undo/Redo record supporting O(1) ECS-free draft snapshots for in-sketch edits alongside full scene snapshots.
#[derive(Clone, Debug)]
pub enum UndoRecord {
    Draft {
        mode: BottomToolMode,
        sketch_draft: Option<SketchDraftSession>,
        plane_draft: Option<PlaneDraftSession>,
        editing_created_order: Option<u64>,
    },
    Full(SceneSnapshot),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryNodeCategory {
    Root,
    Scene,
    Sketch,
    DatumPlane,
    Purged,
}

#[derive(Clone, Debug)]
pub struct HistoryObjectEntry {
    pub name: String,
    pub kind_label: String,
    pub estimated_bytes: usize,
    pub purged: bool,
    pub obj_created_order: Option<u64>,
    pub is_sketch_draft: bool,
    pub is_plane_draft: bool,
}

#[derive(Clone, Debug)]
pub struct HistoryNode {
    pub id: u64,
    pub parent_id: Option<u64>,
    pub children: Vec<u64>,
    pub preferred_child: Option<u64>,
    pub label: String,
    pub category: HistoryNodeCategory,
    pub seq_index: u64,
    pub payload: Option<UndoRecord>,
    pub purged: bool,
    pub estimated_bytes: usize,
    pub object_entries: Vec<HistoryObjectEntry>,
    pub purged_names: Vec<String>,
}

/// Format a byte count into a compact human-readable badge (`"512 B"`, `"24.5 KB"`, `"1.82 MB"`).
pub fn format_bytes_compact(bytes: usize) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.2} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

pub fn estimate_sketch_bytes(sk: &SketchData) -> usize {
    512 + sk.points.len() * 48
        + sk.point_weights.len() * 8
        + sk.point_pins.len() * 64
        + sk.segments.len() * 192
        + sk.chains.len() * 160
        + sk.splits.len() * 128
        + sk.blends.len() * 192
        + sk.constraints.len() * 128
}

fn estimate_captured_object(co: &CapturedObject) -> HistoryObjectEntry {
    let (kind_label, estimated_bytes) = match &co.payload {
        CapturedPayload::Mesh(mesh) => {
            let vbytes = mesh.count_vertices() * 48;
            let ibytes = mesh.indices().map(|i| i.len() * 4).unwrap_or(0);
            ("3D Mesh".to_string(), 512 + vbytes + ibytes)
        }
        CapturedPayload::Sketch(sk) => ("Sketch".to_string(), estimate_sketch_bytes(sk)),
        CapturedPayload::Plane(pl) => ("Datum Plane".to_string(), 384 + pl.references.len() * 48),
        CapturedPayload::NurbsSurface(sd) => {
            let cv_bytes = sd.nurbs.control_points.len() * 24 + sd.nurbs.knots_u.len() * 4 + sd.nurbs.knots_v.len() * 4;
            ("NURBS Surface".to_string(), 512 + cv_bytes)
        }
    };
    HistoryObjectEntry {
        name: co.obj.name.clone(),
        kind_label,
        estimated_bytes,
        purged: false,
        obj_created_order: Some(co.obj.created_order),
        is_sketch_draft: false,
        is_plane_draft: false,
    }
}

fn analyze_undo_record(
    rec: &UndoRecord,
    is_root: bool,
    custom_label: Option<&str>,
) -> (usize, Vec<HistoryObjectEntry>, String, HistoryNodeCategory) {
    let mut entries: Vec<HistoryObjectEntry> = Vec::new();
    let mut total_bytes: usize = 256;
    let (auto_label, category) = match rec {
        UndoRecord::Draft {
            sketch_draft,
            plane_draft,
            ..
        } => {
            if let Some(sd) = sketch_draft {
                let sz = estimate_sketch_bytes(&sd.data);
                total_bytes += sz;
                entries.push(HistoryObjectEntry {
                    name: format!("Sketch: {}", sd.name),
                    kind_label: "Sketch Draft".to_string(),
                    estimated_bytes: sz,
                    purged: false,
                    obj_created_order: None,
                    is_sketch_draft: true,
                    is_plane_draft: false,
                });
                let lbl = format!(
                    "Sketch '{}' ({}p · {}s · {}c)",
                    sd.name,
                    sd.data.points.len(),
                    sd.data.segments.len(),
                    sd.data.constraints.len()
                );
                (lbl, HistoryNodeCategory::Sketch)
            } else if let Some(pd) = plane_draft {
                let sz = 384 + pd.name.len() + pd.data.references.len() * 48;
                total_bytes += sz;
                entries.push(HistoryObjectEntry {
                    name: format!("Plane: {}", pd.name),
                    kind_label: "Datum Plane Draft".to_string(),
                    estimated_bytes: sz,
                    purged: false,
                    obj_created_order: None,
                    is_sketch_draft: false,
                    is_plane_draft: true,
                });
                (format!("Datum Plane '{}'", pd.name), HistoryNodeCategory::DatumPlane)
            } else {
                ("Draft Snapshot".to_string(), HistoryNodeCategory::Sketch)
            }
        }
        UndoRecord::Full(snap) => {
            let mut n_mesh = 0usize;
            let mut n_sketch = 0usize;
            let mut n_plane = 0usize;
            for co in &snap.objects {
                match &co.payload {
                    CapturedPayload::Mesh(_) | CapturedPayload::NurbsSurface(_) => n_mesh += 1,
                    CapturedPayload::Sketch(_) => n_sketch += 1,
                    CapturedPayload::Plane(_) => n_plane += 1,
                }
                let e = estimate_captured_object(co);
                total_bytes += e.estimated_bytes;
                entries.push(e);
            }
            if let Some(sd) = &snap.sketch_draft {
                let sz = estimate_sketch_bytes(&sd.data);
                total_bytes += sz;
                entries.push(HistoryObjectEntry {
                    name: format!("Draft: {}", sd.name),
                    kind_label: "Sketch Draft".to_string(),
                    estimated_bytes: sz,
                    purged: false,
                    obj_created_order: None,
                    is_sketch_draft: true,
                    is_plane_draft: false,
                });
            }
            if let Some(pd) = &snap.plane_draft {
                let sz = 384 + pd.name.len();
                total_bytes += sz;
                entries.push(HistoryObjectEntry {
                    name: format!("Draft: {}", pd.name),
                    kind_label: "Datum Plane Draft".to_string(),
                    estimated_bytes: sz,
                    purged: false,
                    obj_created_order: None,
                    is_sketch_draft: false,
                    is_plane_draft: true,
                });
            }
            let n_ref_img = snap.setup_images.len();
            for ri in &snap.setup_images {
                let sz = 192 + ri.obj.name.len();
                total_bytes += sz;
                entries.push(HistoryObjectEntry {
                    name: ri.obj.name.clone(),
                    kind_label: "Reference Image".to_string(),
                    estimated_bytes: sz,
                    purged: false,
                    obj_created_order: Some(ri.obj.created_order),
                    is_sketch_draft: false,
                    is_plane_draft: false,
                });
            }
            let n_imp_mesh = snap.setup_meshes.len();
            for im in &snap.setup_meshes {
                let sz = 192 + im.obj.name.len();
                total_bytes += sz;
                entries.push(HistoryObjectEntry {
                    name: im.obj.name.clone(),
                    kind_label: "Imported Mesh".to_string(),
                    estimated_bytes: sz,
                    purged: false,
                    obj_created_order: Some(im.obj.created_order),
                    is_sketch_draft: false,
                    is_plane_draft: false,
                });
            }
            let total_objs = snap.objects.len() + n_ref_img + n_imp_mesh;
            let lbl = if let Some(sd) = &snap.sketch_draft {
                format!("Scene ({total_objs}) + Sketch '{}'", sd.name)
            } else if let Some(pd) = &snap.plane_draft {
                format!("Scene ({total_objs}) + Plane '{}'", pd.name)
            } else if total_objs == 0 {
                "Empty Scene".to_string()
            } else {
                let mut parts: Vec<String> = Vec::new();
                if n_mesh > 0 {
                    parts.push(format!("{n_mesh}M"));
                }
                if n_sketch > 0 {
                    parts.push(format!("{n_sketch}S"));
                }
                if n_plane > 0 {
                    parts.push(format!("{n_plane}P"));
                }
                if n_ref_img > 0 {
                    parts.push(format!("{n_ref_img}I"));
                }
                if n_imp_mesh > 0 {
                    parts.push(format!("{n_imp_mesh}R"));
                }
                format!("Scene · {total_objs} obj ({})", parts.join(" "))
            };
            let cat = if is_root {
                HistoryNodeCategory::Root
            } else if snap.sketch_draft.is_some() {
                HistoryNodeCategory::Sketch
            } else if snap.plane_draft.is_some() {
                HistoryNodeCategory::DatumPlane
            } else {
                HistoryNodeCategory::Scene
            };
            (lbl, cat)
        }
    };
    let label = custom_label.map(|s| s.to_string()).unwrap_or(auto_label);
    let final_cat = if is_root {
        HistoryNodeCategory::Root
    } else {
        category
    };
    (total_bytes, entries, label, final_cat)
}

/// Non-destructive branching session history tree remembering every edit and alternate branch,
/// with live memory tracking and selective big-data purging.
#[derive(Resource, Default)]
pub struct SceneHistory {
    pub nodes: Vec<HistoryNode>,
    pub root_id: Option<u64>,
    pub current_id: Option<u64>,
    /// True right after Undo/Redo/Restore when live ECS state equals `current_id`'s payload.
    /// False while the user has made un-snapshotted live edits ahead of `current_id`.
    pub live_matches_current: bool,
    pub next_id: u64,
    pub seq_counter: u64,
    /// Queued restore request from the History Tree mind-map UI (processed in `handle_tool_hotkeys_and_clipboard`).
    pub pending_restore_node: Option<u64>,
    /// Queued manual checkpoint request from the History Tree mind-map UI.
    pub pending_checkpoint: bool,
    /// Cumulative bytes reclaimed by user purges during this session.
    pub total_bytes_reclaimed: usize,
    /// Monotonically incremented whenever Undo / Redo / History Node Restore replaces scene state
    /// so external workbenches (e.g. Surfacing) can invalidate stale handles/edit sessions.
    pub generation: u64,
    /// Live O(1) Arc-backed snapshot of Setup Mode Reference Images synced from ECS.
    pub live_setup_images: Vec<CapturedReferenceImage>,
    /// Live O(1) Arc-backed snapshot of Setup Mode Imported Meshes synced from ECS.
    pub live_setup_meshes: Vec<CapturedImportedMesh>,
    /// Queued Setup Mode state to reconcile on Undo / Redo / History Restore / `.shred` Load.
    pub pending_setup_restore: Option<(Vec<CapturedReferenceImage>, Vec<CapturedImportedMesh>)>,
    /// Queued pre-edit Setup Mode snapshot `(label, pre_images, pre_meshes)` to record into the History Tree.
    pub pending_setup_undo_snapshot:
        Option<(String, Vec<CapturedReferenceImage>, Vec<CapturedImportedMesh>)>,
    /// Queued request to delete currently selected Setup Mode entities (from Edit -> Delete / hotkey).
    pub pending_setup_delete_selected: bool,
    /// Queued specific Setup Mode entity IDs to delete (from context menu / inspector Delete).
    pub pending_setup_delete_entities: Vec<Entity>,
}

impl SceneHistory {
    /// Threshold (in bytes) above which an object or node is highlighted as a "big data" candidate for purging.
    pub const BIG_DATA_THRESHOLD_BYTES: usize = 8 * 1024;

    pub fn node(&self, id: u64) -> Option<&HistoryNode> {
        self.nodes.iter().find(|n| n.id == id)
    }

    pub fn node_mut(&mut self, id: u64) -> Option<&mut HistoryNode> {
        self.nodes.iter_mut().find(|n| n.id == id)
    }

    /// Exports the session History Tree metadata/graph for `.shred` persistence.
    pub fn to_serialized(&self) -> SerializedHistoryTree {
        let nodes = self
            .nodes
            .iter()
            .map(|n| SerializedHistoryNode {
                id: n.id,
                parent_id: n.parent_id,
                children: n.children.clone(),
                preferred_child: n.preferred_child,
                label: n.label.clone(),
                category: match n.category {
                    HistoryNodeCategory::Root => "Root",
                    HistoryNodeCategory::Scene => "Scene",
                    HistoryNodeCategory::Sketch => "Sketch",
                    HistoryNodeCategory::DatumPlane => "DatumPlane",
                    HistoryNodeCategory::Purged => "Purged",
                }
                .to_owned(),
                seq_index: n.seq_index,
                purged: n.purged,
                estimated_bytes: n.estimated_bytes,
                purged_names: n.purged_names.clone(),
            })
            .collect();
        SerializedHistoryTree {
            nodes,
            root_id: self.root_id,
            current_id: self.current_id,
            next_id: self.next_id,
            seq_counter: self.seq_counter,
            total_bytes_reclaimed: self.total_bytes_reclaimed,
        }
    }

    /// Restores persisted History Tree nodes from a `.shred` archive.
    pub fn restore_serialized(&mut self, tree: SerializedHistoryTree) {
        self.nodes = tree
            .nodes
            .into_iter()
            .map(|sn| HistoryNode {
                id: sn.id,
                parent_id: sn.parent_id,
                children: sn.children,
                preferred_child: sn.preferred_child,
                label: sn.label,
                category: match sn.category.as_str() {
                    "Root" => HistoryNodeCategory::Root,
                    "Sketch" => HistoryNodeCategory::Sketch,
                    "DatumPlane" => HistoryNodeCategory::DatumPlane,
                    "Purged" => HistoryNodeCategory::Purged,
                    _ => HistoryNodeCategory::Scene,
                },
                seq_index: sn.seq_index,
                payload: None,
                purged: sn.purged,
                estimated_bytes: sn.estimated_bytes,
                object_entries: Vec::new(),
                purged_names: sn.purged_names,
            })
            .collect();
        self.root_id = tree.root_id;
        self.current_id = tree.current_id;
        self.next_id = tree.next_id;
        self.seq_counter = tree.seq_counter;
        self.total_bytes_reclaimed = tree.total_bytes_reclaimed;
        self.live_matches_current = false;
        self.pending_restore_node = None;
        self.pending_checkpoint = false;
    }

    pub fn queue_setup_undo(
        &mut self,
        label: impl Into<String>,
        pre_images: Vec<CapturedReferenceImage>,
        pre_meshes: Vec<CapturedImportedMesh>,
    ) {
        self.pending_setup_undo_snapshot = Some((label.into(), pre_images, pre_meshes));
    }

    fn append_node(&mut self, parent_id: Option<u64>, mut rec: UndoRecord, custom_label: Option<&str>) -> u64 {
        if let UndoRecord::Full(ref mut snap) = rec
            && !snap.setup_captured
        {
            snap.setup_images = self.live_setup_images.clone();
            snap.setup_meshes = self.live_setup_meshes.clone();
            snap.setup_captured = true;
        }
        let id = self.next_id + 1;
        self.next_id = id;
        self.seq_counter += 1;
        let is_root = parent_id.is_none() && self.root_id.is_none();
        let (estimated_bytes, object_entries, label, category) =
            analyze_undo_record(&rec, is_root, custom_label);
        let node = HistoryNode {
            id,
            parent_id,
            children: Vec::new(),
            preferred_child: None,
            label,
            category,
            seq_index: self.seq_counter,
            payload: Some(rec),
            purged: false,
            estimated_bytes,
            object_entries,
            purged_names: Vec::new(),
        };
        if let Some(pid) = parent_id
            && let Some(parent) = self.node_mut(pid)
        {
            parent.children.push(id);
            parent.preferred_child = Some(id);
        } else if self.root_id.is_none() {
            self.root_id = Some(id);
        }
        self.nodes.push(node);
        id
    }

    /// Record the pre-edit snapshot right before a mutation.
    /// If we just undid/restored to `current_id` (`live_matches_current == true`), that node ALREADY
    /// holds the pre-edit state, so we avoid creating a duplicate and simply mark the live branch open!
    pub fn push_record(&mut self, rec: UndoRecord) {
        self.push_record_labeled(rec, None);
    }

    pub fn push_record_labeled(&mut self, rec: UndoRecord, label: Option<&str>) {
        if self.live_matches_current
            && let Some(cur_id) = self.current_id
            && self.node(cur_id).is_some_and(|n| !n.purged && n.payload.is_some())
        {
            // Keep `current_id` as the branch parent for the new edit without duplicating its snapshot.
            self.live_matches_current = false;
            return;
        }
        let parent = self.current_id;
        let new_id = self.append_node(parent, rec, label);
        self.current_id = Some(new_id);
        self.live_matches_current = false;
    }

    /// Explicitly append a checkpoint representing the current live state (e.g. from "Save Checkpoint").
    pub fn push_live_checkpoint(&mut self, rec: UndoRecord, label: Option<&str>) -> u64 {
        let parent = self.current_id;
        let new_id = self.append_node(parent, rec, label);
        self.current_id = Some(new_id);
        self.live_matches_current = true;
        new_id
    }

    pub fn push_undo(&mut self, snapshot: SceneSnapshot) {
        self.push_record(UndoRecord::Full(snapshot));
    }

    pub fn push_undo_labeled(&mut self, snapshot: SceneSnapshot, label: &str) {
        self.push_record_labeled(UndoRecord::Full(snapshot), Some(label));
    }

    pub fn push_draft_undo(
        &mut self,
        tool: &ActiveToolState,
        items: &Query<SceneSnapshotQueryItem<'_>>,
    ) {
        self.push_record(capture_draft_undo_record(tool, items));
    }

    pub fn can_undo(&self) -> bool {
        let Some(cur_id) = self.current_id else {
            return false;
        };
        let Some(cur) = self.node(cur_id) else {
            return false;
        };
        if !self.live_matches_current {
            !cur.purged && cur.payload.is_some()
        } else if let Some(pid) = cur.parent_id {
            self.node(pid).is_some_and(|p| !p.purged && p.payload.is_some())
        } else {
            false
        }
    }

    pub fn can_redo(&self) -> bool {
        if !self.live_matches_current {
            return false;
        }
        let Some(cur_id) = self.current_id else {
            return false;
        };
        let Some(cur) = self.node(cur_id) else {
            return false;
        };
        let next_id = cur
            .preferred_child
            .filter(|cid| cur.children.contains(cid))
            .or_else(|| cur.children.last().copied());
        next_id.is_some_and(|nid| self.node(nid).is_some_and(|n| !n.purged && n.payload.is_some()))
    }

    /// Step backward one level in the history tree.
    /// When leaving an unsaved live working state (`!live_matches_current`), snapshots `live_now`
    /// as a child tip so no work is ever destroyed when undoing!
    pub fn step_undo(&mut self, live_now: UndoRecord) -> Result<(u64, UndoRecord), &'static str> {
        let Some(cur_id) = self.current_id else {
            return Err("Nothing to undo");
        };
        if !self.live_matches_current {
            let can_restore_cur = self
                .node(cur_id)
                .is_some_and(|n| !n.purged && n.payload.is_some());
            if !can_restore_cur {
                return Err("Cannot undo — previous snapshot data was purged");
            }
            let tip_id = self.append_node(Some(cur_id), live_now, None);
            if let Some(cur_mut) = self.node_mut(cur_id) {
                cur_mut.preferred_child = Some(tip_id);
            }
            self.live_matches_current = true;
            self.generation = self.generation.wrapping_add(1);
            let rec = self
                .node(cur_id)
                .and_then(|n| n.payload.clone())
                .ok_or("Snapshot unavailable")?;
            return Ok((cur_id, rec));
        }
        let parent_id = self
            .node(cur_id)
            .and_then(|n| n.parent_id)
            .ok_or("Already at initial history root")?;
        let parent_rec = self
            .node(parent_id)
            .and_then(|p| if p.purged { None } else { p.payload.clone() })
            .ok_or("Cannot undo — parent snapshot data was purged")?;
        if let Some(p_mut) = self.node_mut(parent_id) {
            p_mut.preferred_child = Some(cur_id);
        }
        self.current_id = Some(parent_id);
        self.live_matches_current = true;
        self.generation = self.generation.wrapping_add(1);
        Ok((parent_id, parent_rec))
    }

    /// Step forward along the active branch in the history tree.
    pub fn step_redo(&mut self) -> Result<(u64, UndoRecord), &'static str> {
        if !self.live_matches_current {
            return Err("Already at latest working state");
        }
        let Some(cur_id) = self.current_id else {
            return Err("Nothing to redo");
        };
        let next_id = self
            .node(cur_id)
            .and_then(|c| {
                c.preferred_child
                    .filter(|cid| c.children.contains(cid))
                    .or_else(|| c.children.last().copied())
            })
            .ok_or("No child branch to redo")?;
        let rec = self
            .node(next_id)
            .and_then(|n| if n.purged { None } else { n.payload.clone() })
            .ok_or("Cannot redo — branch snapshot data was purged")?;
        self.current_id = Some(next_id);
        self.live_matches_current = true;
        self.generation = self.generation.wrapping_add(1);
        Ok((next_id, rec))
    }

    /// Jump directly to any unpurged node in any branch of the tree.
    /// Automatically preserves an unsaved live working state as a branch tip before jumping!
    pub fn restore_node(
        &mut self,
        target_id: u64,
        live_now: Option<UndoRecord>,
    ) -> Result<(String, UndoRecord), &'static str> {
        let target_ok = self
            .node(target_id)
            .is_some_and(|n| !n.purged && n.payload.is_some());
        if !target_ok {
            return Err("This history node's data was purged and cannot be restored");
        }
        if !self.live_matches_current
            && let (Some(cur_id), Some(live_rec)) = (self.current_id, live_now)
        {
            self.append_node(Some(cur_id), live_rec, None);
        }
        // Update preferred_child links along target's ancestry so Undo/Redo aligns cleanly.
        let mut cursor = target_id;
        while let Some(pid) = self.node(cursor).and_then(|n| n.parent_id) {
            if let Some(p_mut) = self.node_mut(pid) {
                p_mut.preferred_child = Some(cursor);
            }
            cursor = pid;
        }
        self.current_id = Some(target_id);
        self.live_matches_current = true;
        self.generation = self.generation.wrapping_add(1);
        let node = self.node(target_id).ok_or("History node not found")?;
        let label = node.label.clone();
        let rec = node.payload.clone().ok_or("History payload missing")?;
        Ok((label, rec))
    }

    /// Drop the entire stored snapshot payload for `node_id` to reclaim memory.
    /// The node stays in the tree as a lightweight `"Purged"` ghost so branch lineage remains intact.
    pub fn purge_node_data(&mut self, node_id: u64) -> usize {
        let Some(node) = self.node_mut(node_id) else {
            return 0;
        };
        if node.purged && node.payload.is_none() {
            return 0;
        }
        let freed = node.estimated_bytes;
        node.payload = None;
        node.purged = true;
        node.category = HistoryNodeCategory::Purged;
        node.estimated_bytes = 0;
        for entry in &mut node.object_entries {
            if !entry.purged {
                entry.purged = true;
                entry.estimated_bytes = 0;
                if !node.purged_names.contains(&entry.name) {
                    node.purged_names.push(entry.name.clone());
                }
            }
        }
        self.total_bytes_reclaimed += freed;
        freed
    }

    /// Delete one specific data object inside `node_id` so the snapshot frees its bytes and forgets it.
    pub fn purge_object_from_node(&mut self, node_id: u64, entry_idx: usize) -> usize {
        let Some(node) = self.node_mut(node_id) else {
            return 0;
        };
        let Some(entry) = node.object_entries.get(entry_idx).cloned() else {
            return 0;
        };
        if entry.purged {
            return 0;
        }
        let mut freed = entry.estimated_bytes;
        if let Some(ref mut payload) = node.payload {
            match payload {
                UndoRecord::Full(snap) => {
                    if let Some(order) = entry.obj_created_order {
                        snap.objects.retain(|o| o.obj.created_order != order);
                    } else if entry.is_sketch_draft {
                        snap.sketch_draft = None;
                    } else if entry.is_plane_draft {
                        snap.plane_draft = None;
                    }
                }
                UndoRecord::Draft {
                    sketch_draft,
                    plane_draft,
                    ..
                } => {
                    if entry.is_sketch_draft {
                        *sketch_draft = None;
                    } else if entry.is_plane_draft {
                        *plane_draft = None;
                    }
                }
            }
        }
        if let Some(e_mut) = node.object_entries.get_mut(entry_idx) {
            e_mut.purged = true;
            e_mut.estimated_bytes = 0;
        }
        if !node.purged_names.contains(&entry.name) {
            node.purged_names.push(entry.name.clone());
        }
        node.estimated_bytes = node.estimated_bytes.saturating_sub(freed);
        // If every object inside a Draft node was purged, drop the payload completely.
        if !node.object_entries.is_empty() && node.object_entries.iter().all(|e| e.purged) {
            freed += node.estimated_bytes;
            node.payload = None;
            node.purged = true;
            node.category = HistoryNodeCategory::Purged;
            node.estimated_bytes = 0;
        }
        self.total_bytes_reclaimed += freed;
        freed
    }

    /// Surgically forget a specific big data object (by `created_order`) across EVERY node in the
    /// entire history tree so all `Arc<Mesh>` / geometry references drop immediately and RAM is freed.
    pub fn purge_object_across_tree(&mut self, created_order: u64) -> (usize, usize) {
        let mut nodes_touched = 0usize;
        let mut bytes_freed = 0usize;
        let node_ids: Vec<u64> = self.nodes.iter().map(|n| n.id).collect();
        for nid in node_ids {
            let matching_idx = self.node(nid).and_then(|n| {
                n.object_entries
                    .iter()
                    .position(|e| !e.purged && e.obj_created_order == Some(created_order))
            });
            if let Some(eidx) = matching_idx {
                let freed = self.purge_object_from_node(nid, eidx);
                if freed > 0 {
                    nodes_touched += 1;
                    bytes_freed += freed;
                }
            }
        }
        (nodes_touched, bytes_freed)
    }

    /// Purge all non-current history nodes exceeding `min_bytes`.
    pub fn purge_all_heavy(&mut self, min_bytes: usize) -> (usize, usize) {
        let cur = self.current_id;
        let targets: Vec<u64> = self
            .nodes
            .iter()
            .filter(|n| Some(n.id) != cur && !n.purged && n.estimated_bytes >= min_bytes)
            .map(|n| n.id)
            .collect();
        let mut count = 0usize;
        let mut freed = 0usize;
        for nid in targets {
            let f = self.purge_node_data(nid);
            if f > 0 {
                count += 1;
                freed += f;
            }
        }
        (count, freed)
    }

    pub fn total_bytes(&self) -> usize {
        self.nodes.iter().map(|n| n.estimated_bytes).sum()
    }

    pub fn branch_count(&self) -> usize {
        if self.nodes.is_empty() {
            return 0;
        }
        // Number of leaf tips in the tree equals total distinct timelines/branches.
        self.nodes.iter().filter(|n| n.children.is_empty()).count().max(1)
    }

    pub fn active_lineage(&self) -> std::collections::HashSet<u64> {
        let mut set = std::collections::HashSet::new();
        let mut cursor = self.current_id;
        while let Some(id) = cursor {
            if !set.insert(id) {
                break;
            }
            cursor = self.node(id).and_then(|n| n.parent_id);
        }
        set
    }
}

#[derive(Clone, Debug)]
pub enum ClipboardContents {
    Objects(Vec<CapturedObject>),
    SketchSelection(SketchData),
}

#[derive(Resource, Default)]
pub struct SceneClipboard {
    pub contents: Option<ClipboardContents>,
}

/// Requests queued from the `.shred` project opener to spawn loaded lines, planes, surfaces, and history into ECS.
#[derive(Resource, Default)]
pub struct PendingProjectLoad {
    pub replace_scene: bool,
    pub lines: Vec<SerializedSketch>,
    pub planes: Vec<SerializedDatumPlane>,
    pub surfaces: Vec<SerializedSurface>,
    pub reference_images: Vec<CapturedReferenceImage>,
    pub imported_meshes: Vec<CapturedImportedMesh>,
    pub history: Option<SerializedHistoryTree>,
    pub solid_visibility: std::collections::BTreeMap<String, bool>,
}

/// Per-frame / per-revision cache of evaluated curves, NURBS knots, split marks, and snap edges
/// for the active `SketchDraftSession`, avoiding redundant curve re-evaluations across systems.
#[derive(Resource, Default)]
pub struct SketchEvalCache {
    pub cached_entity: Option<Entity>,
    pub cached_data: Option<SketchData>,
    pub px_bucket: i32,
    pub normal_key: [i32; 3],
    pub points: Vec<Vec3>,
    pub eval_with_construction: Vec<EvaluatedCurveEntry>,
    pub nurbs_knots: Vec<(u64, Vec<(f32, usize, Vec3)>)>,
    pub split_marks: Vec<(u64, usize, bool, Vec3, Vec3)>,
    pub sketch_snap_points: Vec<Vec3>,
    /// Point indices controlling each item in `sketch_snap_points` so dragged vertices don't snap to attached knots/marks.
    pub sketch_snap_point_deps: Vec<Vec<usize>>,
    pub sketch_seg_edges: Vec<[Vec3; 2]>,
    pub entry_dep_points: Vec<Vec<usize>>,
    /// Per-edge `(entry_dep_idx, exact_segment_pair_if_polyline)`.
    pub sketch_seg_deps: Vec<(usize, Option<[usize; 2]>)>,
    pub solver_diagnostics: SketchSolverDiagnostics,
}

impl SketchEvalCache {
    pub fn ensure(
        &mut self,
        entity: Option<Entity>,
        data: &SketchData,
        fallback_n: Vec3,
        world_per_px: f32,
    ) {
        let has_camera_dependent_seg = data.segments.iter().any(|s| {
            matches!(
                s.effective_kind(),
                CurvePrimitiveKind::Circle
                    | CurvePrimitiveKind::Ellipse
                    | CurvePrimitiveKind::ArcThreePoint
                    | CurvePrimitiveKind::CenterArc
                    | CurvePrimitiveKind::ArcTwoAndMidPoint
                    | CurvePrimitiveKind::Parabola
            ) && s.plane_normal.is_none()
        });
        let n_key = if data.support.frame().is_none() && has_camera_dependent_seg {
            [
                (fallback_n.x * 100.0).round() as i32,
                (fallback_n.y * 100.0).round() as i32,
                (fallback_n.z * 100.0).round() as i32,
            ]
        } else {
            [0, 0, 0]
        };
        let px_bucket = (world_per_px.max(1e-4).ln() * 6.0).round() as i32;
        if self.cached_entity == entity
            && self.px_bucket == px_bucket
            && self.normal_key == n_key
            && self.cached_data.as_ref() == Some(data)
        {
            return;
        }
        self.cached_entity = entity;
        self.px_bucket = px_bucket;
        self.normal_key = n_key;
        self.cached_data = Some(data.clone());
        self.solver_diagnostics = analyze_sketch_dof(data);
        self.points = data.vec3_points();
        self.eval_with_construction =
            data.evaluated_segments_with_options(fallback_n, world_per_px, true);
        self.nurbs_knots = data
            .segments
            .iter()
            .filter(|s| s.effective_kind() == CurvePrimitiveKind::BSplineNurbs)
            .map(|s| (s.id, evaluate_nurbs_knot_points(&self.points, s)))
            .collect();
        self.split_marks = data.evaluate_split_mark_positions(fallback_n, world_per_px);

        self.sketch_snap_points.clear();
        self.sketch_snap_point_deps.clear();
        for (pi, &wp) in self.points.iter().enumerate() {
            self.sketch_snap_points.push(wp);
            self.sketch_snap_point_deps.push(vec![pi]);
        }
        for (seg_id, knots) in &self.nurbs_knots {
            let dep_pts = data
                .segments
                .iter()
                .find(|s| s.id == *seg_id)
                .map(|s| s.point_indices.clone())
                .unwrap_or_default();
            for &(_, _, kp) in knots {
                self.sketch_snap_points.push(kp);
                self.sketch_snap_point_deps.push(dep_pts.clone());
            }
        }
        for &(_, pt_idx, _, _, marker_wp) in &self.split_marks {
            self.sketch_snap_points.push(marker_wp);
            self.sketch_snap_point_deps.push(vec![pt_idx]);
        }

        self.sketch_seg_edges.clear();
        self.entry_dep_points.clear();
        self.sketch_seg_deps.clear();
        for entry in &self.eval_with_construction {
            if entry.is_construction {
                continue;
            }
            let dep_idx = self.entry_dep_points.len();
            self.entry_dep_points.push(entry.point_indices.clone());
            let is_linear_1_to_1 = matches!(
                entry.kind,
                CurvePrimitiveKind::Line | CurvePrimitiveKind::Polyline
            ) && entry.polyline.len() == entry.point_indices.len();
            for (wi, w) in entry.polyline.windows(2).enumerate() {
                self.sketch_seg_edges.push([w[0], w[1]]);
                let pair = is_linear_1_to_1
                    .then(|| [entry.point_indices[wi], entry.point_indices[wi + 1]]);
                self.sketch_seg_deps.push((dep_idx, pair));
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct HandleDragState {
    pub target: HandleTarget,
    pub point_idx: usize,
    pub is_out: bool,
    pub anchor: Vec3,
    pub view_normal: Vec3,
    pub pre_snapshot: UndoRecord,
}

#[derive(Clone, Debug)]
pub enum DraggedKnotTarget {
    NurbsKnot { seg_id: u64, current_u: f32 },
    SplitMark { split_id: u64, point_idx: usize },
}

#[derive(Clone, Debug)]
pub struct KnotDragState {
    pub target: DraggedKnotTarget,
    pub anchor: Vec3,
    pub view_normal: Vec3,
    pub pre_snapshot: UndoRecord,
}

#[derive(Clone, Debug)]
pub struct ConstraintDimDragState {
    pub constraint_id: u64,
    pub base_mid: Vec3,
    pub offset_dir: Vec3,
    pub plane_normal: Vec3,
    pub pre_snapshot: UndoRecord,
}

#[derive(Clone, Debug)]
pub struct InlineConstraintEdit {
    pub constraint_id: u64,
    pub channel: ConstraintChannel,
    pub screen_pos: Pos2,
    pub buffer: String,
    pub select_all_on_focus: bool,
}

#[derive(Resource)]
pub struct ActiveToolState {
    pub workspace_mode: usize,
    pub mode: BottomToolMode,
    pub snap_masks: SnapMasks,
    pub snap_hover: Option<SnapHit>,
    pub pointer_on_bezier_handle: bool,
    pub sketch_draft: Option<SketchDraftSession>,
    pub plane_draft: Option<PlaneDraftSession>,
    pub modal: Option<ModalTransformState>,
    pub gizmo_hover: Option<GizmoAxis>,
    pub gizmo_drag: Option<GizmoDragState>,
    pub handle_drag: Option<HandleDragState>,
    pub knot_drag: Option<KnotDragState>,
    pub dim_drag: Option<ConstraintDimDragState>,
    pub inline_constraint_edit: Option<InlineConstraintEdit>,
    pub last_constraint_click: Option<(f64, u64, Pos2)>,
    pub box_select: Option<BoxSelectState>,
    pub confirm_sketch_requested: bool,
    pub cancel_sketch_requested: bool,
    pub confirm_plane_requested: bool,
    pub cancel_plane_requested: bool,
    pub pending_align_to_plane: Option<(Vec3, Vec3, Vec3, Vec3)>,
    pub saved_3d_camera_pose: Option<(Quat, Vec3, f32, bool)>,
    pub pending_restore_3d_camera: bool,
    pub pending_blend_requested: bool,
    pub edit_entity_requested: Option<Entity>,
    pub switch_mode_requested: Option<BottomToolMode>,
    pub force_new_sketch: bool,
    pub requested_sketch_subtool: Option<SketchSubtool>,
    pub status_toasts: Vec<(String, ShredderAccent)>,
    pub pending_ui_undo_diff: Vec<(Option<SketchData>, Option<DatumPlaneData>)>,
    pub ui_drag_checkpoint: Option<(Option<SketchData>, Option<DatumPlaneData>)>,
    pub pending_cad_actions: Vec<CadObjectAction>,
    pub collapse_panel_requested: bool,
    pub wrap_session: WrapProjectSession,
}

impl Default for ActiveToolState {
    fn default() -> Self {
        Self {
            workspace_mode: 1, // Observe Mode by default; auto-switches to Sketch Mode (2) on Edit
            mode: BottomToolMode::Select,
            snap_masks: SnapMasks::default(),
            snap_hover: None,
            pointer_on_bezier_handle: false,
            sketch_draft: None,
            plane_draft: None,
            modal: None,
            gizmo_hover: None,
            gizmo_drag: None,
            handle_drag: None,
            knot_drag: None,
            dim_drag: None,
            inline_constraint_edit: None,
            last_constraint_click: None,
            box_select: None,
            confirm_sketch_requested: false,
            cancel_sketch_requested: false,
            confirm_plane_requested: false,
            cancel_plane_requested: false,
            pending_align_to_plane: None,
            saved_3d_camera_pose: None,
            pending_restore_3d_camera: false,
            pending_blend_requested: false,
            edit_entity_requested: None,
            switch_mode_requested: None,
            force_new_sketch: false,
            requested_sketch_subtool: None,
            status_toasts: Vec::new(),
            pending_ui_undo_diff: Vec::new(),
            ui_drag_checkpoint: None,
            pending_cad_actions: Vec::new(),
            collapse_panel_requested: false,
            wrap_session: WrapProjectSession::default(),
        }
    }
}

impl ActiveToolState {
    pub fn push_toast(&mut self, msg: impl Into<String>, accent: ShredderAccent) {
        self.status_toasts.push((msg.into(), accent));
    }

    pub fn any_snap_enabled(&self) -> bool {
        self.snap_masks.any_active()
    }

    pub fn in_edit_workspace(&self) -> bool {
        self.workspace_mode == 2
    }

    pub fn editing_entity(&self) -> Option<Entity> {
        self.sketch_draft
            .as_ref()
            .and_then(|s| s.editing_entity)
            .or_else(|| self.plane_draft.as_ref().and_then(|p| p.editing_entity))
    }

    pub fn is_editing_entity(&self, entity: Entity) -> bool {
        self.sketch_draft
            .as_ref()
            .is_some_and(|s| s.editing_entity == Some(entity))
            || self
                .plane_draft
                .as_ref()
                .is_some_and(|p| p.editing_entity == Some(entity))
    }
}

#[derive(Component)]
pub struct DatumPlaneFillTag;

#[derive(Component, Clone, Copy, Debug)]
pub struct DatumPlaneFillLink(pub Entity);

/// Spawns a committed `CadObjectKind::Sketch` entity cleanly using shared overlay primitives.
#[allow(clippy::too_many_arguments)]
pub fn spawn_sketch_entity(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    std_materials: &mut Assets<StandardMaterial>,
    cad_materials: &mut Assets<CadSurfaceMaterial>,
    shared: &CadSharedPrimitives,
    scene_obj: CadSceneObject,
    sketch: SketchData,
    transform: Transform,
    env_texture: Handle<Image>,
) -> Entity {
    let topo = sketch.build_topology(Vec3::Z);
    let surface_mesh = topo
        .source_mesh
        .clone()
        .unwrap_or_else(crate::cad_sketch::build_empty_sketch_mesh);
    let surface_mesh_h = meshes.add(surface_mesh);
    let cad_mat_h = cad_materials.add(CadSurfaceMaterial {
        uniform: CadMatUniform::default(),
        env_texture,
    });
    let overlays = spawn_cad_overlays(commands, meshes, std_materials, shared, &topo, transform);

    let init_vis = if scene_obj.visible {
        Visibility::Visible
    } else {
        Visibility::Hidden
    };

    commands
        .spawn((
            CadGeometry,
            scene_obj,
            sketch,
            topo,
            overlays,
            Mesh3d(surface_mesh_h),
            MeshMaterial3d(cad_mat_h),
            transform,
            init_vis,
        ))
        .id()
}

/// Spawns a committed `CadObjectKind::Plane` entity + translucent double-sided glass fill entity.
#[allow(clippy::too_many_arguments)]
pub fn spawn_plane_entity(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    std_materials: &mut Assets<StandardMaterial>,
    cad_materials: &mut Assets<CadSurfaceMaterial>,
    shared: &CadSharedPrimitives,
    scene_obj: CadSceneObject,
    plane: DatumPlaneData,
    transform_override: Option<Transform>,
    env_texture: Handle<Image>,
) -> Entity {
    let mut plane = plane;
    if plane.uid == 0 {
        plane.uid = scene_obj.created_order.max(1);
    }
    let (origin, rot) = plane.effective_frame();
    let transform = transform_override.unwrap_or_else(|| Transform::from_translation(origin).with_rotation(rot));
    let topo = plane.build_topology();
    let quad_mesh = plane.build_local_quad_mesh();
    let surface_mesh_h = meshes.add(quad_mesh.clone());
    let cad_mat_h = cad_materials.add(CadSurfaceMaterial {
        uniform: CadMatUniform::default(),
        env_texture,
    });
    let overlays = spawn_cad_overlays(commands, meshes, std_materials, shared, &topo, transform);

    let fill_mat_h = std_materials.add(StandardMaterial {
        base_color: Color::srgba(0.5, 0.5, 0.5, 0.14),
        alpha_mode: AlphaMode::Blend,
        unlit: true,
        cull_mode: None,
        ..default()
    });
    let init_fill_vis = if scene_obj.visible {
        Visibility::Visible
    } else {
        Visibility::Hidden
    };
    let fill_entity = commands
        .spawn((
            DatumPlaneFillTag,
            Mesh3d(meshes.add(quad_mesh)),
            MeshMaterial3d(fill_mat_h),
            transform,
            init_fill_vis,
            NoFrustumCulling,
        ))
        .id();

    commands
        .spawn((
            CadGeometry,
            scene_obj,
            plane,
            topo,
            overlays,
            DatumPlaneFillLink(fill_entity),
            Mesh3d(surface_mesh_h),
            MeshMaterial3d(cad_mat_h),
            transform,
            Visibility::Hidden,
        ))
        .id()
}

pub fn despawn_cad_entity_and_links(
    commands: &mut Commands,
    entity: Entity,
    overlays: &CadObjectOverlays,
    fill_link: Option<&DatumPlaneFillLink>,
) {
    commands.entity(overlays.wireframe_edge_entity).despawn();
    commands.entity(overlays.boundary_edge_entity).despawn();
    for &b in &overlays.vertex_balls {
        commands.entity(b).despawn();
    }
    if let Some(link) = fill_link {
        commands.entity(link.0).despawn();
    }
    commands.entity(entity).despawn();
}

pub type SceneSnapshotQueryItem<'a> = (
    Entity,
    &'a CadSceneObject,
    &'a Transform,
    &'a CadTopology,
    &'a CadObjectOverlays,
    Option<&'a SketchData>,
    Option<&'a DatumPlaneData>,
    Option<&'a DatumPlaneFillLink>,
    Option<&'a crate::cad_surface::CadSurfaceData>,
);

type MutSceneQuery<'a> = (
    Entity,
    &'a mut CadSceneObject,
    &'a mut Transform,
    &'a CadTopology,
    &'a CadObjectOverlays,
    Option<&'a mut SketchData>,
    Option<&'a mut DatumPlaneData>,
    Option<&'a DatumPlaneFillLink>,
    Option<&'a crate::cad_surface::CadSurfaceData>,
);

fn capture_payload_from_components(
    topo: &CadTopology,
    sk: Option<&SketchData>,
    pl: Option<&DatumPlaneData>,
    surf: Option<&crate::cad_surface::CadSurfaceData>,
) -> CapturedPayload {
    if let Some(p) = pl {
        CapturedPayload::Plane(p.clone())
    } else if let Some(s) = sk {
        CapturedPayload::Sketch(s.clone())
    } else if let Some(sf) = surf {
        CapturedPayload::NurbsSurface(sf.clone())
    } else {
        CapturedPayload::Mesh(Arc::new(
            topo.source_mesh
                .clone()
                .unwrap_or_else(crate::cad_sketch::build_empty_sketch_mesh),
        ))
    }
}

pub fn capture_draft_undo_record(
    tool: &ActiveToolState,
    items: &Query<SceneSnapshotQueryItem<'_>>,
) -> UndoRecord {
    let editing_created_order = tool
        .editing_entity()
        .and_then(|e| items.get(e).ok().map(|(_, obj, _, _, _, _, _, _, _)| obj.created_order));
    UndoRecord::Draft {
        mode: tool.mode,
        sketch_draft: tool.sketch_draft.clone(),
        plane_draft: tool.plane_draft.clone(),
        editing_created_order,
    }
}

pub fn capture_scene_snapshot_from_query(
    items: &Query<SceneSnapshotQueryItem<'_>>,
    tool: &ActiveToolState,
) -> SceneSnapshot {
    let mut rows: Vec<(u64, CapturedObject)> = items
        .iter()
        .map(|(_, obj, tf, topo, _, sk, pl, _, surf)| {
            let payload = capture_payload_from_components(topo, sk, pl, surf);
            (
                obj.created_order,
                CapturedObject {
                    obj: obj.clone(),
                    transform: *tf,
                    payload,
                },
            )
        })
        .collect();
    rows.sort_by_key(|(ord, _)| *ord);
    let editing_created_order = tool
        .editing_entity()
        .and_then(|e| items.get(e).ok().map(|(_, obj, _, _, _, _, _, _, _)| obj.created_order));
    SceneSnapshot {
        objects: rows.into_iter().map(|(_, c)| c).collect(),
        setup_images: Vec::new(),
        setup_meshes: Vec::new(),
        setup_captured: false,
        mode: tool.mode,
        sketch_draft: tool.sketch_draft.clone(),
        plane_draft: tool.plane_draft.clone(),
        editing_created_order,
    }
}

#[allow(clippy::too_many_arguments)]
fn spawn_captured_object(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    std_materials: &mut Assets<StandardMaterial>,
    cad_materials: &mut Assets<CadSurfaceMaterial>,
    shared: &CadSharedPrimitives,
    env_texture: Handle<Image>,
    cap: CapturedObject,
) -> Entity {
    match cap.payload {
        CapturedPayload::Sketch(sketch) => spawn_sketch_entity(
            commands,
            meshes,
            std_materials,
            cad_materials,
            shared,
            cap.obj,
            sketch,
            cap.transform,
            env_texture,
        ),
        CapturedPayload::Plane(plane) => spawn_plane_entity(
            commands,
            meshes,
            std_materials,
            cad_materials,
            shared,
            cap.obj,
            plane,
            Some(cap.transform),
            env_texture,
        ),
        CapturedPayload::Mesh(mesh) => spawn_cad_object(
            commands,
            meshes,
            std_materials,
            cad_materials,
            shared,
            cap.obj,
            (*mesh).clone(),
            cap.transform,
            env_texture,
        ),
        CapturedPayload::NurbsSurface(surf) => crate::surface_tools::spawn_nurbs_surface_entity(
            commands,
            meshes,
            std_materials,
            cad_materials,
            shared,
            cap.obj,
            surf,
            cap.transform,
            env_texture,
        ),
    }
}

#[allow(clippy::too_many_arguments)]
pub fn restore_undo_record(
    record: UndoRecord,
    commands: &mut Commands,
    items: &Query<SceneSnapshotQueryItem<'_>>,
    meshes: &mut Assets<Mesh>,
    std_materials: &mut Assets<StandardMaterial>,
    cad_materials: &mut Assets<CadSurfaceMaterial>,
    shared: &CadSharedPrimitives,
    env_texture: Handle<Image>,
    tool: &mut ActiveToolState,
    cache_reset: &mut OverlaySyncCacheReset,
) -> Option<(Vec<CapturedReferenceImage>, Vec<CapturedImportedMesh>)> {
    match record {
        UndoRecord::Draft {
            mode,
            sketch_draft,
            plane_draft,
            editing_created_order,
        } => {
            let live_edit_e = editing_created_order.and_then(|ord| {
                items
                    .iter()
                    .find(|(_, obj, _, _, _, _, _, _, _)| obj.created_order == ord)
                    .map(|(e, _, _, _, _, _, _, _, _)| e)
            });
            tool.mode = mode;
            tool.sketch_draft = sketch_draft;
            if let (Some(e), Some(sk)) = (live_edit_e, tool.sketch_draft.as_mut()) {
                sk.editing_entity = Some(e);
            }
            tool.plane_draft = plane_draft;
            if let (Some(e), Some(pl)) = (live_edit_e, tool.plane_draft.as_mut()) {
                pl.editing_entity = Some(e);
            }
            tool.modal = None;
            tool.gizmo_drag = None;
            tool.handle_drag = None;
            tool.knot_drag = None;
            tool.box_select = None;
            tool.ui_drag_checkpoint = None;
            cache_reset.0 = true;
            None
        }
        UndoRecord::Full(mut snapshot) => {
            let setup_state = snapshot.setup_captured.then(|| {
                (
                    std::mem::take(&mut snapshot.setup_images),
                    std::mem::take(&mut snapshot.setup_meshes),
                )
            });
            restore_scene_snapshot(
                snapshot,
                commands,
                items,
                meshes,
                std_materials,
                cad_materials,
                shared,
                env_texture,
                tool,
                cache_reset,
            );
            setup_state
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn restore_scene_snapshot(
    snapshot: SceneSnapshot,
    commands: &mut Commands,
    items: &Query<SceneSnapshotQueryItem<'_>>,
    meshes: &mut Assets<Mesh>,
    std_materials: &mut Assets<StandardMaterial>,
    cad_materials: &mut Assets<CadSurfaceMaterial>,
    shared: &CadSharedPrimitives,
    env_texture: Handle<Image>,
    tool: &mut ActiveToolState,
    cache_reset: &mut OverlaySyncCacheReset,
) {
    let mut live_map: std::collections::HashMap<u64, Entity> = items
        .iter()
        .map(|(e, obj, _, _, _, _, _, _, _)| (obj.created_order, e))
        .collect();
    let mut remapped_edit_entity: Option<Entity> = None;
    for cap in snapshot.objects {
        let ord = cap.obj.created_order;
        let reused_e = live_map.get(&ord).copied().filter(|&e| {
            let Ok((_, live_obj, live_tf, _, _, live_sk, live_pl, _, live_surf)) = items.get(e) else {
                return false;
            };
            match &cap.payload {
                CapturedPayload::Mesh(_) => {
                    live_obj.kind == cap.obj.kind
                        && live_sk.is_none()
                        && live_pl.is_none()
                        && live_surf.is_none()
                }
                CapturedPayload::NurbsSurface(_) => false,
                CapturedPayload::Sketch(s) => live_sk == Some(s) && *live_tf == cap.transform,
                CapturedPayload::Plane(p) => live_pl == Some(p) && *live_tf == cap.transform,
            }
        });
        let final_e = if let Some(e) = reused_e {
            live_map.remove(&ord);
            commands.entity(e).insert((cap.obj, cap.transform));
            e
        } else {
            if let Some(old_e) = live_map.remove(&ord)
                && let Ok((_, _, _, _, overlays, _, _, link, _)) = items.get(old_e)
            {
                despawn_cad_entity_and_links(commands, old_e, overlays, link);
            }
            spawn_captured_object(
                commands,
                meshes,
                std_materials,
                cad_materials,
                shared,
                env_texture.clone(),
                cap,
            )
        };
        if snapshot.editing_created_order == Some(ord) {
            remapped_edit_entity = Some(final_e);
        }
    }
    for (_, e) in live_map {
        if let Ok((_, _, _, _, overlays, _, _, link, _)) = items.get(e) {
            despawn_cad_entity_and_links(commands, e, overlays, link);
        }
    }
    tool.mode = snapshot.mode;
    tool.sketch_draft = snapshot.sketch_draft;
    if let (Some(new_e), Some(sk)) = (remapped_edit_entity, tool.sketch_draft.as_mut())
        && sk.editing_entity.is_some()
    {
        sk.editing_entity = Some(new_e);
    }
    tool.plane_draft = snapshot.plane_draft;
    if let (Some(new_e), Some(pl)) = (remapped_edit_entity, tool.plane_draft.as_mut())
        && pl.editing_entity.is_some()
    {
        pl.editing_entity = Some(new_e);
    }
    tool.modal = None;
    tool.gizmo_drag = None;
    tool.handle_drag = None;
    tool.knot_drag = None;
    tool.dim_drag = None;
    tool.inline_constraint_edit = None;
    tool.last_constraint_click = None;
    tool.box_select = None;
    tool.ui_drag_checkpoint = None;
    cache_reset.0 = true;
}

/// Processes queued `.shred` project loads cleanly (spawning persisted Lines/Sketches & Datum Planes).
#[allow(clippy::too_many_arguments)]
pub fn handle_project_load_queue(
    mut commands: Commands,
    mut load_q: ResMut<PendingProjectLoad>,
    mut seq: ResMut<CadObjectSequence>,
    shared: Option<Res<CadSharedPrimitives>>,
    hdri: Option<Res<crate::hdri::GlobalHdriState>>,
    mut tool: ResMut<ActiveToolState>,
    mut history: ResMut<SceneHistory>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut std_materials: ResMut<Assets<StandardMaterial>>,
    mut cad_materials: ResMut<Assets<CadSurfaceMaterial>>,
    items: Query<SceneSnapshotQueryItem<'_>>,
    mut cache_reset: ResMut<OverlaySyncCacheReset>,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    if !load_q.replace_scene {
        return;
    }
    load_q.replace_scene = false;
    let Some(shared) = shared.as_ref() else {
        return;
    };
    let env_tex = hdri
        .as_ref()
        .map(|h| h.env_texture.clone())
        .unwrap_or_default();

    let snap = capture_scene_snapshot_from_query(&items, &tool);
    history.push_undo(snap);

    let solid_vis_map = std::mem::take(&mut load_q.solid_visibility);
    for (e, obj, _, _, overlays, _, _, link, _) in items.iter() {
        if matches!(
            obj.kind,
            CadObjectKind::Sketch | CadObjectKind::Plane | CadObjectKind::Surface
        ) {
            despawn_cad_entity_and_links(&mut commands, e, overlays, link);
        } else if let Some(&vis) = solid_vis_map.get(&obj.name) {
            if obj.visible != vis {
                let mut updated = obj.clone();
                updated.visible = vis;
                commands.entity(e).insert(updated);
            }
        }
    }

    let planes = std::mem::take(&mut load_q.planes);
    for sp in planes {
        let mut obj = CadSceneObject::new(sp.name, CadObjectKind::Plane, seq.next());
        obj.visible = sp.visible;
        obj.selectable = sp.selectable;
        obj.selected = sp.selected;
        obj.edge_color_override = sp.edge_color;
        obj.edge_width_override = sp.edge_width;
        spawn_plane_entity(
            &mut commands,
            &mut meshes,
            &mut std_materials,
            &mut cad_materials,
            shared,
            obj,
            sp.data,
            None,
            env_tex.clone(),
        );
    }

    let lines = std::mem::take(&mut load_q.lines);
    for sl in lines {
        let order = if sl.created_order > 0 {
            seq.ensure_above(sl.created_order);
            sl.created_order
        } else {
            seq.next()
        };
        let mut obj = CadSceneObject::new(sl.name, CadObjectKind::Sketch, order);
        obj.visible = sl.visible;
        obj.selectable = sl.selectable;
        obj.selected = sl.selected;
        obj.edge_color_override = sl.edge_color;
        obj.edge_width_override = sl.edge_width;
        obj.vertex_color_override = sl.vertex_color;
        obj.vertex_radius_override = sl.vertex_radius;
        spawn_sketch_entity(
            &mut commands,
            &mut meshes,
            &mut std_materials,
            &mut cad_materials,
            shared,
            obj,
            sl.data,
            Transform::IDENTITY,
            env_tex.clone(),
        );
    }

    let surfaces = std::mem::take(&mut load_q.surfaces);
    for ss in surfaces {
        let order = if ss.created_order > 0 {
            seq.ensure_above(ss.created_order);
            ss.created_order
        } else {
            seq.next()
        };
        let mut obj = CadSceneObject::new(ss.name, CadObjectKind::Surface, order);
        obj.visible = ss.visible;
        obj.selectable = ss.selectable;
        obj.selected = ss.selected;
        obj.material_override = ss.material_override.as_deref().map(material_from_key);
        obj.edge_color_override = ss.edge_color;
        obj.edge_width_override = ss.edge_width;
        crate::surface_tools::spawn_nurbs_surface_entity(
            &mut commands,
            &mut meshes,
            &mut std_materials,
            &mut cad_materials,
            shared,
            obj,
            ss.data,
            Transform::IDENTITY,
            env_tex.clone(),
        );
    }

    let mut loaded_ref_imgs = std::mem::take(&mut load_q.reference_images);
    for ri in &mut loaded_ref_imgs {
        if ri.obj.created_order > 0 {
            seq.ensure_above(ri.obj.created_order);
        } else {
            ri.obj.created_order = seq.next();
        }
    }
    let mut loaded_imp_meshes = std::mem::take(&mut load_q.imported_meshes);
    for im in &mut loaded_imp_meshes {
        if im.obj.created_order > 0 {
            seq.ensure_above(im.obj.created_order);
        } else {
            im.obj.created_order = seq.next();
        }
    }
    history.pending_setup_restore = Some((loaded_ref_imgs, loaded_imp_meshes));

    if let Some(hist) = load_q.history.take() {
        history.restore_serialized(hist);
    }

    tool.sketch_draft = None;
    tool.plane_draft = None;
    tool.mode = BottomToolMode::Select;
    cache_reset.0 = true;
    redraw.write(RequestRedraw);
}

/// Hides all scene Datum Planes cleanly (toggling their visibility eye off without deleting them).
fn hide_all_datum_planes(items: &mut Query<MutSceneQuery<'_>>) {
    for (_, mut obj, _, _, _, _, pl, _, _) in items.iter_mut() {
        if pl.is_some() && obj.visible {
            obj.visible = false;
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn plane_has_dependent_sketch(
    target: Entity,
    plane_uid: u64,
    plane_name: &str,
    items: &Query<MutSceneQuery<'_>>,
    tool: &ActiveToolState,
) -> bool {
    let matches_support = |support: &SketchPlaneSupport| {
        support.is_dependent()
            && ((plane_uid != 0 && support.plane_uid() == Some(plane_uid))
                || support.display_name() == format!("Plane · {plane_name}"))
    };
    items
        .iter()
        .any(|(e, _, _, _, _, sk_opt, _, _, _)| e != target && sk_opt.is_some_and(|sk| matches_support(&sk.support)))
        || tool
            .sketch_draft
            .as_ref()
            .is_some_and(|sd| matches_support(&sd.data.support))
}

fn commit_or_discard_sketch_draft(
    draft: SketchDraftSession,
    save: bool,
    commands: &mut Commands,
    tool: &mut ActiveToolState,
    history: &mut SceneHistory,
    seq: &mut CadObjectSequence,
    shared: &CadSharedPrimitives,
    env_tex: &Handle<Image>,
    meshes: &mut Assets<Mesh>,
    std_materials: &mut Assets<StandardMaterial>,
    cad_materials: &mut Assets<CadSurfaceMaterial>,
    items: &mut Query<MutSceneQuery<'_>>,
    cache_reset: &mut OverlaySyncCacheReset,
) {
    hide_all_datum_planes(items);
    if !save {
        if draft.data.is_empty()
            && let Some(edit_e) = draft.editing_entity
            && let Ok((_, _, _, _, overlays, _, _, link, _)) = items.get(edit_e)
        {
            despawn_cad_entity_and_links(commands, edit_e, overlays, link);
            cache_reset.0 = true;
        }
        return;
    }

    if draft.data.is_empty() {
        if let Some(edit_e) = draft.editing_entity
            && let Ok((_, _, _, _, overlays, _, _, link, _)) = items.get(edit_e)
        {
            let mut undo_snap = capture_scene_snapshot_from_query(&items.as_readonly(), tool);
            undo_snap.mode = BottomToolMode::Select;
            undo_snap.sketch_draft = None;
            history.push_undo(undo_snap);
            despawn_cad_entity_and_links(commands, edit_e, overlays, link);
            cache_reset.0 = true;
        }
        tool.push_toast("Empty sketch deleted", ShredderAccent::Blue);
        return;
    }

    let mut undo_snap = capture_scene_snapshot_from_query(&items.as_readonly(), tool);
    undo_snap.mode = BottomToolMode::Select;
    undo_snap.sketch_draft = None;
    history.push_undo(undo_snap);

    let existing_names: Vec<String> = items
        .iter()
        .map(|(_, o, _, _, _, _, _, _, _)| o.name.clone())
        .collect();
    let edit_old = draft.editing_entity.and_then(|edit_e| {
        items
            .get(edit_e)
            .ok()
            .map(|(_, old_obj, _, _, overlays, _, _, link, _)| {
                (edit_e, old_obj.clone(), overlays.clone(), link.copied())
            })
    });
    for (_, mut o, _, _, _, _, _, _, _) in items.iter_mut() {
        o.selected = false;
    }

    if let Some((edit_e, mut updated_obj, overlays, link)) = edit_old {
        updated_obj.name = draft.name;
        updated_obj.selected = true;
        despawn_cad_entity_and_links(commands, edit_e, &overlays, link.as_ref());
        spawn_sketch_entity(
            commands,
            meshes,
            std_materials,
            cad_materials,
            shared,
            updated_obj,
            draft.data,
            Transform::IDENTITY,
            env_tex.clone(),
        );
    } else {
        let final_name = if existing_names.iter().any(|n| n == &draft.name) {
            make_unique_copy_name(&draft.name, &existing_names)
        } else {
            draft.name
        };
        let mut new_obj = CadSceneObject::new(final_name, CadObjectKind::Sketch, seq.next());
        new_obj.selected = true;
        spawn_sketch_entity(
            commands,
            meshes,
            std_materials,
            cad_materials,
            shared,
            new_obj,
            draft.data,
            Transform::IDENTITY,
            env_tex.clone(),
        );
    }
    cache_reset.0 = true;
    tool.push_toast("Sketch saved", ShredderAccent::Green);
}

#[allow(clippy::too_many_arguments)]
fn commit_or_discard_plane_draft(
    draft: PlaneDraftSession,
    save: bool,
    commands: &mut Commands,
    tool: &mut ActiveToolState,
    history: &mut SceneHistory,
    seq: &mut CadObjectSequence,
    shared: &CadSharedPrimitives,
    env_tex: &Handle<Image>,
    meshes: &mut Assets<Mesh>,
    std_materials: &mut Assets<StandardMaterial>,
    cad_materials: &mut Assets<CadSurfaceMaterial>,
    items: &mut Query<MutSceneQuery<'_>>,
    cache_reset: &mut OverlaySyncCacheReset,
) {
    if !save {
        return;
    }
    let mut undo_snap = capture_scene_snapshot_from_query(&items.as_readonly(), tool);
    undo_snap.mode = BottomToolMode::Select;
    undo_snap.plane_draft = None;
    history.push_undo(undo_snap);

    let existing_names: Vec<String> = items
        .iter()
        .map(|(_, o, _, _, _, _, _, _, _)| o.name.clone())
        .collect();
    let edit_old = draft.editing_entity.and_then(|edit_e| {
        items
            .get(edit_e)
            .ok()
            .map(|(_, old_obj, _, _, overlays, _, _, link, _)| {
                (edit_e, old_obj.clone(), overlays.clone(), link.copied())
            })
    });
    for (_, mut o, _, _, _, _, _, _, _) in items.iter_mut() {
        o.selected = false;
    }

    if let Some((edit_e, mut updated_obj, overlays, link)) = edit_old {
        updated_obj.name = draft.name;
        updated_obj.selected = true;
        despawn_cad_entity_and_links(commands, edit_e, &overlays, link.as_ref());
        spawn_plane_entity(
            commands,
            meshes,
            std_materials,
            cad_materials,
            shared,
            updated_obj,
            draft.data,
            None,
            env_tex.clone(),
        );
    } else {
        let final_name = if existing_names.iter().any(|n| n == &draft.name) {
            make_unique_copy_name(&draft.name, &existing_names)
        } else {
            draft.name
        };
        let mut new_obj = CadSceneObject::new(final_name, CadObjectKind::Plane, seq.next());
        new_obj.selected = true;
        spawn_plane_entity(
            commands,
            meshes,
            std_materials,
            cad_materials,
            shared,
            new_obj,
            draft.data,
            None,
            env_tex.clone(),
        );
    }
    cache_reset.0 = true;
    tool.push_toast("Datum plane saved", ShredderAccent::Green);
}

/// Applies Bottom Bar tool switches, Edit requests, and Confirm / Cancel buttons on Sketch & Plane cards.
#[allow(clippy::too_many_arguments)]
pub fn handle_tool_mode_and_draft_requests(
    mut commands: Commands,
    mut tool: ResMut<ActiveToolState>,
    mut history: ResMut<SceneHistory>,
    mut seq: ResMut<CadObjectSequence>,
    mut display: ResMut<ViewportDisplayState>,
    shared: Option<Res<CadSharedPrimitives>>,
    hdri: Option<Res<crate::hdri::GlobalHdriState>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut std_materials: ResMut<Assets<StandardMaterial>>,
    mut cad_materials: ResMut<Assets<CadSurfaceMaterial>>,
    mut items: Query<MutSceneQuery<'_>>,
    mut cache_reset: ResMut<OverlaySyncCacheReset>,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    if !tool.pending_ui_undo_diff.is_empty() {
        let diffs = std::mem::take(&mut tool.pending_ui_undo_diff);
        let items_ro = items.as_readonly();
        for (prev_sk_opt, prev_pl_opt) in diffs {
            if let (Some(prev_sk), None) = (prev_sk_opt, prev_pl_opt.as_ref()) {
                let mut rec = capture_draft_undo_record(&tool, &items_ro);
                if let UndoRecord::Draft {
                    sketch_draft: Some(ref mut sk_snap),
                    ..
                } = rec
                {
                    sk_snap.data = prev_sk;
                }
                history.push_record(rec);
            } else {
                let mut snap = capture_scene_snapshot_from_query(&items_ro, &tool);
                if let Some(prev_pl) = prev_pl_opt
                    && let Some(pl_snap) = snap.plane_draft.as_mut()
                {
                    pl_snap.data = prev_pl;
                }
                history.push_undo(snap);
            }
        }
    }

    if tool.pending_blend_requested {
        tool.pending_blend_requested = false;
        let items_ro = items.as_readonly();
        let rec = capture_draft_undo_record(&tool, &items_ro);
        let fallback_n = tool
            .sketch_draft
            .as_ref()
            .and_then(|s| s.data.support.frame().map(|(_, _, _, n)| n))
            .unwrap_or(Vec3::Z);
        let res = execute_blend_with_scene_externals(&mut tool, &items_ro, fallback_n);
        match res {
            Ok(msg) => {
                history.push_record(rec);
                tool.push_toast(msg, ShredderAccent::Green);
                redraw.write(RequestRedraw);
            }
            Err(err) => {
                tool.push_toast(err, ShredderAccent::Blue);
            }
        }
    }

    let Some(shared) = shared.as_ref() else {
        return;
    };
    let env_tex = hdri
        .as_ref()
        .map(|h| h.env_texture.clone())
        .unwrap_or_default();

    // If workspace switched out of Sketch/Edit mode, save any active draft & return cleanly to Select.
    if !tool.in_edit_workspace()
        && tool.edit_entity_requested.is_none()
        && (tool.mode != BottomToolMode::Select
            || tool.sketch_draft.is_some()
            || tool.plane_draft.is_some())
    {
        if let Some(d) = tool.sketch_draft.take() {
            commit_or_discard_sketch_draft(
                d,
                true,
                &mut commands,
                &mut tool,
                &mut history,
                &mut seq,
                shared,
                &env_tex,
                &mut meshes,
                &mut std_materials,
                &mut cad_materials,
                &mut items,
                &mut cache_reset,
            );
        }
        if let Some(p) = tool.plane_draft.take() {
            commit_or_discard_plane_draft(
                p,
                true,
                &mut commands,
                &mut tool,
                &mut history,
                &mut seq,
                shared,
                &env_tex,
                &mut meshes,
                &mut std_materials,
                &mut cad_materials,
                &mut items,
                &mut cache_reset,
            );
        }
        tool.mode = BottomToolMode::Select;
        tool.modal = None;
        tool.gizmo_drag = None;
        tool.handle_drag = None;
        tool.knot_drag = None;
        tool.box_select = None;
        redraw.write(RequestRedraw);
    }

    if let Some(target_e) = tool.edit_entity_requested.take() {
        // Save any previously active draft cleanly before opening target_e.
        if let Some(d) = tool.sketch_draft.take() {
            commit_or_discard_sketch_draft(
                d,
                true,
                &mut commands,
                &mut tool,
                &mut history,
                &mut seq,
                shared,
                &env_tex,
                &mut meshes,
                &mut std_materials,
                &mut cad_materials,
                &mut items,
                &mut cache_reset,
            );
        }
        if let Some(p) = tool.plane_draft.take() {
            commit_or_discard_plane_draft(
                p,
                true,
                &mut commands,
                &mut tool,
                &mut history,
                &mut seq,
                shared,
                &env_tex,
                &mut meshes,
                &mut std_materials,
                &mut cad_materials,
                &mut items,
                &mut cache_reset,
            );
        }

        let target_info = items.get(target_e).ok().map(|(_, obj, _, _, _, sk, pl, _, _)| {
            (obj.name.clone(), sk.cloned(), pl.cloned())
        });
        if let Some((obj_name, sk_opt, pl_opt)) = target_info {
            if let Some(mut s) = sk_opt {
                s.sync_pinned_points(Vec3::Z);
                tool.workspace_mode = 2; // Auto-switch to Sketch Mode
                let init_subtool = tool.requested_sketch_subtool.take().unwrap_or(
                    if s.is_empty() {
                        SketchSubtool::Draw
                    } else {
                        SketchSubtool::Select
                    },
                );
                let auto_align_frame = matches!(s.support, SketchPlaneSupport::CustomPlane { .. })
                    .then(|| s.support.frame())
                    .flatten();
                tool.sketch_draft = Some(SketchDraftSession {
                    editing_entity: Some(target_e),
                    name: obj_name,
                    data: s,
                    subtool: init_subtool,
                    ..Default::default()
                });
                if let Some(frame) = auto_align_frame {
                    tool.pending_align_to_plane = Some(frame);
                }
                tool.mode = BottomToolMode::Sketch;
                tool.modal = None;
                tool.gizmo_drag = None;
                tool.handle_drag = None;
                tool.knot_drag = None;
                display.show_vertices = true;
                redraw.write(RequestRedraw);
            } else if let Some(p) = pl_opt {
                tool.workspace_mode = 2; // Auto-switch to Sketch Mode
                tool.plane_draft = Some(PlaneDraftSession {
                    editing_entity: Some(target_e),
                    name: obj_name,
                    data: p,
                    eyedropper_active: false,
                });
                tool.mode = BottomToolMode::Plane;
                tool.modal = None;
                tool.gizmo_drag = None;
                tool.handle_drag = None;
                tool.knot_drag = None;
                redraw.write(RequestRedraw);
            }
        }
    }

    if let Some(next_mode) = tool.switch_mode_requested.take() {
        tool.modal = None;
        tool.gizmo_drag = None;
        tool.handle_drag = None;
        tool.knot_drag = None;
        tool.box_select = None;

        // Auto-save any active draft when leaving its mode (empty drafts auto-delete!).
        if next_mode != BottomToolMode::Sketch
            && let Some(d) = tool.sketch_draft.take()
        {
            commit_or_discard_sketch_draft(
                d,
                true,
                &mut commands,
                &mut tool,
                &mut history,
                &mut seq,
                shared,
                &env_tex,
                &mut meshes,
                &mut std_materials,
                &mut cad_materials,
                &mut items,
                &mut cache_reset,
            );
        }
        if next_mode != BottomToolMode::Plane
            && let Some(p) = tool.plane_draft.take()
        {
            commit_or_discard_plane_draft(
                p,
                true,
                &mut commands,
                &mut tool,
                &mut history,
                &mut seq,
                shared,
                &env_tex,
                &mut meshes,
                &mut std_materials,
                &mut cad_materials,
                &mut items,
                &mut cache_reset,
            );
        }

        tool.mode = next_mode;
        match next_mode {
            BottomToolMode::Select => {}
            BottomToolMode::Sketch => {
                let desired_subtool = tool.requested_sketch_subtool.take();
                let force_new = std::mem::take(&mut tool.force_new_sketch);
                if tool.sketch_draft.is_none() {
                    if force_new {
                        for (_, mut o, _, _, _, sk, _, _, _) in items.iter_mut() {
                            if sk.is_some() && o.selected {
                                o.selected = false;
                            }
                        }
                    }
                    let existing_names: Vec<String> = items
                        .iter()
                        .map(|(_, o, _, _, _, _, _, _, _)| o.name.clone())
                        .collect();
                    let selected_sketch = if force_new {
                        None
                    } else {
                        items
                            .iter()
                            .find(|(_, o, _, _, _, sk, _, _, _)| o.selected && sk.is_some())
                            .map(|(e, o, _, _, _, sk, _, _, _)| (e, o.name.clone(), sk.unwrap().clone()))
                    };
                    if let Some((e, name, mut s)) = selected_sketch {
                        s.sync_pinned_points(Vec3::Z);
                        let sub = desired_subtool.unwrap_or(if s.is_empty() {
                            SketchSubtool::Draw
                        } else {
                            SketchSubtool::Select
                        });
                        let auto_align_frame = matches!(s.support, SketchPlaneSupport::CustomPlane { .. })
                            .then(|| s.support.frame())
                            .flatten();
                        tool.sketch_draft = Some(SketchDraftSession {
                            editing_entity: Some(e),
                            name,
                            data: s,
                            subtool: sub,
                            ..Default::default()
                        });
                        if let Some(frame) = auto_align_frame {
                            tool.pending_align_to_plane = Some(frame);
                        }
                    } else {
                        let selected_plane = items
                            .iter()
                            .find(|(_, o, _, _, _, _, pl, _, _)| o.selected && pl.is_some())
                            .map(|(_, o, _, _, _, _, pl, _, _)| {
                                let p = pl.unwrap();
                                let (origin, u, v, n) = p.world_axes();
                                SketchPlaneSupport::CustomPlane {
                                    plane_name: o.name.clone(),
                                    origin: origin.to_array(),
                                    u_axis: u.to_array(),
                                    v_axis: v.to_array(),
                                    normal: n.to_array(),
                                    plane_uid: (p.uid != 0).then_some(p.uid),
                                    dependent: true,
                                }
                            });
                        let base_name = if existing_names.iter().any(|n| n == "Sketch") {
                            make_unique_copy_name("Sketch", &existing_names)
                        } else {
                            "Sketch".to_owned()
                        };
                        let support = selected_plane.unwrap_or(SketchPlaneSupport::None3D);
                        let auto_align_frame = matches!(support, SketchPlaneSupport::CustomPlane { .. })
                            .then(|| support.frame())
                            .flatten();
                        tool.sketch_draft = Some(SketchDraftSession {
                            name: base_name,
                            data: SketchData {
                                support,
                                ..Default::default()
                            },
                            subtool: desired_subtool.unwrap_or(SketchSubtool::Draw),
                            ..Default::default()
                        });
                        if let Some(frame) = auto_align_frame {
                            tool.pending_align_to_plane = Some(frame);
                        }
                    }
                    display.show_vertices = true;
                } else if let (Some(sub), Some(sk)) = (desired_subtool, tool.sketch_draft.as_mut()) {
                    sk.subtool = sub;
                    if sub == SketchSubtool::Draw {
                        display.show_vertices = true;
                    }
                }
            }
            BottomToolMode::Plane => {
                if tool.plane_draft.is_none() {
                    let selected_plane = items
                        .iter()
                        .find(|(_, o, _, _, _, _, pl, _, _)| o.selected && pl.is_some())
                        .map(|(e, o, _, _, _, _, pl, _, _)| (e, o.name.clone(), pl.unwrap().clone()));
                    if let Some((e, name, p)) = selected_plane {
                        tool.plane_draft = Some(PlaneDraftSession {
                            editing_entity: Some(e),
                            name,
                            data: p,
                            eyedropper_active: false,
                        });
                    } else {
                        let existing_names: Vec<String> = items
                            .iter()
                            .map(|(_, o, _, _, _, _, _, _, _)| o.name.clone())
                            .collect();
                        let base_name = if existing_names.iter().any(|n| n == "Datum Plane") {
                            make_unique_copy_name("Datum Plane", &existing_names)
                        } else {
                            "Datum Plane".to_owned()
                        };
                        tool.plane_draft = Some(PlaneDraftSession::new(
                            base_name,
                            DatumPlaneData::default(),
                        ));
                    }
                }
            }
        }
        redraw.write(RequestRedraw);
    }

    if tool.cancel_sketch_requested {
        tool.cancel_sketch_requested = false;
        if let Some(d) = tool.sketch_draft.take() {
            // If user made something, save on exit/switch or discard if empty per consistent behavior;
            // explicit Cancel discards uncommitted edits unless user created something new?
            // Keeping explicit rule: save if points exist? Wait: user asked "Cancel and confirm works weirdly. so switching or doing anything, if something is made just save it, if empty delete"
            commit_or_discard_sketch_draft(
                d,
                false,
                &mut commands,
                &mut tool,
                &mut history,
                &mut seq,
                shared,
                &env_tex,
                &mut meshes,
                &mut std_materials,
                &mut cad_materials,
                &mut items,
                &mut cache_reset,
            );
        }
        tool.modal = None;
        tool.gizmo_drag = None;
        tool.handle_drag = None;
        tool.knot_drag = None;
        tool.mode = BottomToolMode::Select;
        redraw.write(RequestRedraw);
    }

    if tool.cancel_plane_requested {
        tool.cancel_plane_requested = false;
        tool.plane_draft = None;
        tool.modal = None;
        tool.gizmo_drag = None;
        tool.handle_drag = None;
        tool.knot_drag = None;
        tool.mode = BottomToolMode::Select;
        redraw.write(RequestRedraw);
    }

    if tool.confirm_sketch_requested {
        tool.confirm_sketch_requested = false;
        if let Some(draft) = tool.sketch_draft.take() {
            commit_or_discard_sketch_draft(
                draft,
                true,
                &mut commands,
                &mut tool,
                &mut history,
                &mut seq,
                shared,
                &env_tex,
                &mut meshes,
                &mut std_materials,
                &mut cad_materials,
                &mut items,
                &mut cache_reset,
            );
        }
        tool.mode = BottomToolMode::Select;
        redraw.write(RequestRedraw);
    }

    if tool.confirm_plane_requested {
        tool.confirm_plane_requested = false;
        if let Some(draft) = tool.plane_draft.take() {
            commit_or_discard_plane_draft(
                draft,
                true,
                &mut commands,
                &mut tool,
                &mut history,
                &mut seq,
                shared,
                &env_tex,
                &mut meshes,
                &mut std_materials,
                &mut cad_materials,
                &mut items,
                &mut cache_reset,
            );
        }
        tool.mode = BottomToolMode::Select;
        redraw.write(RequestRedraw);
    }
}

#[derive(bevy::ecs::system::SystemParam)]
pub struct HotkeySceneAssets<'w> {
    pub shared: Option<Res<'w, CadSharedPrimitives>>,
    pub hdri: Option<Res<'w, crate::hdri::GlobalHdriState>>,
    pub meshes: ResMut<'w, Assets<Mesh>>,
    pub std_materials: ResMut<'w, Assets<StandardMaterial>>,
    pub cad_materials: ResMut<'w, Assets<CadSurfaceMaterial>>,
}

/// Handles `Del`, `Ctrl+X/Y/Z/C/V/A`, `G/S/R + X/Y/Z`, and `Tab` seamlessly across Scene & Sketch modes.
#[allow(clippy::too_many_arguments)]
pub fn handle_tool_hotkeys_and_clipboard(
    mut commands: Commands,
    keys: Res<ButtonInput<KeyCode>>,
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
    cam_query: Query<(&Camera, &GlobalTransform), With<MainViewportCamera>>,
    mut contexts: EguiContexts,
    mut tool: ResMut<ActiveToolState>,
    mut history: ResMut<SceneHistory>,
    mut clipboard: ResMut<SceneClipboard>,
    mut queue: ResMut<CadObjectActionQueue>,
    mut seq: ResMut<CadObjectSequence>,
    mut assets: HotkeySceneAssets,
    mut items: Query<MutSceneQuery<'_>>,
    mut cache_reset: ResMut<OverlaySyncCacheReset>,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    let mut action_requests: Vec<CadObjectAction> = Vec::new();
    let mut keep_actions: Vec<CadObjectAction> = Vec::with_capacity(queue.pending.len());
    for act in std::mem::take(&mut queue.pending) {
        match act {
            CadObjectAction::DeleteSelected
            | CadObjectAction::SelectAll
            | CadObjectAction::CopySelected
            | CadObjectAction::CutSelected
            | CadObjectAction::Paste
            | CadObjectAction::Undo
            | CadObjectAction::Redo
            | CadObjectAction::Delete(_)
            | CadObjectAction::Duplicate(_)
            | CadObjectAction::SpawnPrimitive(_)
            | CadObjectAction::CreateMirrorSketch { .. }
            | CadObjectAction::CreateLinearArray { .. }
            | CadObjectAction::CreatePolarArray { .. } => action_requests.push(act),
            other => keep_actions.push(other),
        }
    }
    queue.pending = keep_actions;

    let egui_typing = contexts
        .ctx_mut()
        .map(|c| c.egui_wants_keyboard_input() || egui::Popup::is_any_open(c))
        .unwrap_or(false);

    let ctrl = keys.pressed(KeyCode::ControlLeft) || keys.pressed(KeyCode::ControlRight);
    let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
    let alt = keys.pressed(KeyCode::AltLeft) || keys.pressed(KeyCode::AltRight);

    if !egui_typing {
        if tool.modal.is_some() {
            if keys.just_pressed(KeyCode::Escape) {
                if let Some(m) = tool.modal.take()
                    && let Some(shared) = assets.shared.as_deref()
                {
                    let env_tex = assets
                        .hdri
                        .as_ref()
                        .map(|h| h.env_texture.clone())
                        .unwrap_or_default();
                    let snap = m.pre_snapshot;
                    let items_ro = items.as_readonly();
                    restore_undo_record(
                        snap,
                        &mut commands,
                        &items_ro,
                        &mut assets.meshes,
                        &mut assets.std_materials,
                        &mut assets.cad_materials,
                        shared,
                        env_tex,
                        &mut tool,
                        &mut cache_reset,
                    );
                    redraw.write(RequestRedraw);
                }
                return;
            }
            if keys.just_pressed(KeyCode::Enter) || keys.just_pressed(KeyCode::NumpadEnter) {
                if let Some(m) = tool.modal.take() {
                    history.push_record(m.pre_snapshot);
                    redraw.write(RequestRedraw);
                }
                return;
            }
            let toggle_axis = |cur: AxisConstraint, dir: AxisDir, shift_held: bool| {
                let target = if shift_held {
                    AxisConstraint::PlanePerp(dir)
                } else {
                    AxisConstraint::Axis(dir)
                };
                if cur == target { AxisConstraint::Free } else { target }
            };
            if let Some(ref mut m) = tool.modal {
                let mut changed_modal = false;
                if keys.just_pressed(KeyCode::KeyX) {
                    m.axis = toggle_axis(m.axis, AxisDir::X, shift);
                    changed_modal = true;
                } else if keys.just_pressed(KeyCode::KeyY) {
                    m.axis = toggle_axis(m.axis, AxisDir::Y, shift);
                    changed_modal = true;
                } else if keys.just_pressed(KeyCode::KeyZ) {
                    m.axis = toggle_axis(m.axis, AxisDir::Z, shift);
                    changed_modal = true;
                }
                if !ctrl && !alt {
                    let digit_pairs = [
                        (KeyCode::Digit0, '0'),
                        (KeyCode::Numpad0, '0'),
                        (KeyCode::Digit1, '1'),
                        (KeyCode::Numpad1, '1'),
                        (KeyCode::Digit2, '2'),
                        (KeyCode::Numpad2, '2'),
                        (KeyCode::Digit3, '3'),
                        (KeyCode::Numpad3, '3'),
                        (KeyCode::Digit4, '4'),
                        (KeyCode::Numpad4, '4'),
                        (KeyCode::Digit5, '5'),
                        (KeyCode::Numpad5, '5'),
                        (KeyCode::Digit6, '6'),
                        (KeyCode::Numpad6, '6'),
                        (KeyCode::Digit7, '7'),
                        (KeyCode::Numpad7, '7'),
                        (KeyCode::Digit8, '8'),
                        (KeyCode::Numpad8, '8'),
                        (KeyCode::Digit9, '9'),
                        (KeyCode::Numpad9, '9'),
                    ];
                    for (kc, ch) in digit_pairs {
                        if keys.just_pressed(kc) && m.typed_input.len() < 16 {
                            m.typed_input.push(ch);
                            changed_modal = true;
                        }
                    }
                    if (keys.just_pressed(KeyCode::Period)
                        || keys.just_pressed(KeyCode::NumpadDecimal))
                        && !m.typed_input.contains('.')
                    {
                        if m.typed_input.is_empty() || m.typed_input == "-" {
                            m.typed_input.push('0');
                        }
                        m.typed_input.push('.');
                        changed_modal = true;
                    }
                    if keys.just_pressed(KeyCode::Minus)
                        || keys.just_pressed(KeyCode::NumpadSubtract)
                    {
                        if m.typed_input.starts_with('-') {
                            m.typed_input.remove(0);
                        } else {
                            m.typed_input.insert(0, '-');
                        }
                        changed_modal = true;
                    }
                    if keys.just_pressed(KeyCode::Backspace) {
                        m.typed_input.pop();
                        changed_modal = true;
                    }
                }
                if changed_modal {
                    redraw.write(RequestRedraw);
                }
            }
            return;
        }

        if ctrl && !alt {
            if !shift && keys.just_pressed(KeyCode::KeyZ) {
                action_requests.push(CadObjectAction::Undo);
            } else if keys.just_pressed(KeyCode::KeyY) || (shift && keys.just_pressed(KeyCode::KeyZ))
            {
                action_requests.push(CadObjectAction::Redo);
            } else if !shift && keys.just_pressed(KeyCode::KeyX) {
                action_requests.push(CadObjectAction::CutSelected);
            } else if !shift && keys.just_pressed(KeyCode::KeyC) {
                action_requests.push(CadObjectAction::CopySelected);
            } else if !shift && keys.just_pressed(KeyCode::KeyV) {
                action_requests.push(CadObjectAction::Paste);
            } else if !shift && keys.just_pressed(KeyCode::KeyA) {
                action_requests.push(CadObjectAction::SelectAll);
            } else if !shift
                && keys.just_pressed(KeyCode::KeyG)
                && tool.mode == BottomToolMode::Sketch
                && tool.sketch_draft.is_some()
            {
                let items_ro = items.as_readonly();
                let undo_rec = capture_draft_undo_record(&tool, &items_ro);
                let res = tool
                    .sketch_draft
                    .as_mut()
                    .map(|sk| sk.group_selection());
                match res {
                    Some(Ok(msg)) => {
                        history.push_record(undo_rec);
                        tool.push_toast(msg, ShredderAccent::Green);
                        redraw.write(RequestRedraw);
                    }
                    Some(Err(err)) => {
                        tool.push_toast(err, ShredderAccent::Blue);
                    }
                    None => {}
                }
            }
        } else if !ctrl && !alt {
            if keys.just_pressed(KeyCode::Delete) {
                action_requests.push(CadObjectAction::DeleteSelected);
            }
            if keys.just_pressed(KeyCode::KeyJ)
                && tool.mode == BottomToolMode::Sketch
                && tool.sketch_draft.is_some()
            {
                let items_ro = items.as_readonly();
                let undo_rec = capture_draft_undo_record(&tool, &items_ro);
                let res = tool
                    .sketch_draft
                    .as_mut()
                    .map(|sk| sk.group_selection());
                match res {
                    Some(Ok(msg)) => {
                        history.push_record(undo_rec);
                        tool.push_toast(msg, ShredderAccent::Green);
                        redraw.write(RequestRedraw);
                    }
                    Some(Err(err)) => {
                        tool.push_toast(err, ShredderAccent::Blue);
                    }
                    None => {}
                }
            }
            let in_sketch_draw = tool.mode == BottomToolMode::Sketch
                && tool.modal.is_none()
                && tool.inline_constraint_edit.is_none()
                && tool
                    .sketch_draft
                    .as_ref()
                    .is_some_and(|s| s.subtool == SketchSubtool::Draw);

            // FreeCAD Sketcher Workbench constraint hotkeys (active in Sketch Select & Constraints mode; C/M also works everywhere except numeric draw input)
            let can_sketch_constraint_keys = tool.mode == BottomToolMode::Sketch
                && tool.modal.is_none()
                && tool.inline_constraint_edit.is_none()
                && !ctrl
                && !alt
                && tool.sketch_draft.is_some();
            let mut symmetry_consumed_s = false;
            if can_sketch_constraint_keys && !in_sketch_draw {
                let constraint_action: Option<fn(&mut SketchDraftSession) -> Result<String, &'static str>> =
                    if keys.just_pressed(KeyCode::KeyC) || keys.just_pressed(KeyCode::KeyM) {
                        Some(SketchDraftSession::apply_coincident_from_selection)
                    } else if keys.just_pressed(KeyCode::KeyO) {
                        Some(|sk| sk.apply_edge_fix_from_selection(None))
                    } else if keys.just_pressed(KeyCode::KeyH) {
                        Some(SketchDraftSession::apply_horizontal_from_selection)
                    } else if keys.just_pressed(KeyCode::KeyV) {
                        Some(SketchDraftSession::apply_vertical_from_selection)
                    } else if keys.just_pressed(KeyCode::KeyP) {
                        Some(SketchDraftSession::apply_parallel_from_selection)
                    } else if keys.just_pressed(KeyCode::KeyT) {
                        Some(SketchDraftSession::apply_tangent_from_selection)
                    } else if keys.just_pressed(KeyCode::KeyE) {
                        Some(SketchDraftSession::apply_equal_from_selection)
                    } else if keys.just_pressed(KeyCode::KeyL) {
                        Some(SketchDraftSession::create_fixed_from_selection)
                    } else if keys.just_pressed(KeyCode::KeyD) {
                        Some(|sk| sk.create_distance_from_selection(DistanceAxisFilter::Direct))
                    } else if keys.just_pressed(KeyCode::KeyA) {
                        Some(SketchDraftSession::create_angle_from_selection)
                    } else if keys.just_pressed(KeyCode::KeyS)
                        && tool
                            .sketch_draft
                            .as_ref()
                            .is_some_and(|sk| sk.can_apply_symmetry_from_selection())
                    {
                        symmetry_consumed_s = true;
                        Some(SketchDraftSession::apply_symmetry_from_selection)
                    } else {
                        None
                    };
                if let Some(action) = constraint_action {
                    let items_ro = items.as_readonly();
                    let undo_rec = capture_draft_undo_record(&tool, &items_ro);
                    let res = tool.sketch_draft.as_mut().map(action);
                    match res {
                        Some(Ok(msg)) => {
                            history.push_record(undo_rec);
                            tool.push_toast(msg, ShredderAccent::Green);
                            redraw.write(RequestRedraw);
                        }
                        Some(Err(err)) => {
                            tool.push_toast(err, ShredderAccent::Blue);
                        }
                        None => {}
                    }
                }
            } else if can_sketch_constraint_keys
                && (keys.just_pressed(KeyCode::KeyM) || keys.just_pressed(KeyCode::KeyC))
            {
                // Even while in Draw mode, M / C applies Coincident to selected points if any!
                let items_ro = items.as_readonly();
                let undo_rec = capture_draft_undo_record(&tool, &items_ro);
                let res = tool
                    .sketch_draft
                    .as_mut()
                    .map(SketchDraftSession::apply_coincident_from_selection);
                if let Some(Ok(msg)) = res {
                    history.push_record(undo_rec);
                    tool.push_toast(msg, ShredderAccent::Green);
                    redraw.write(RequestRedraw);
                }
            }

            if in_sketch_draw {
                let mut draw_toast: Option<(String, ShredderAccent)> = None;
                let mut changed_draw = false;
                if let Some(ref mut sk) = tool.sketch_draft {
                    // X / Y / Z toggle single-axis lock while sketching in 3D
                    let axis_req = if keys.just_pressed(KeyCode::KeyX) {
                        Some(AxisDir::X)
                    } else if keys.just_pressed(KeyCode::KeyY) {
                        Some(AxisDir::Y)
                    } else if keys.just_pressed(KeyCode::KeyZ) {
                        Some(AxisDir::Z)
                    } else {
                        None
                    };
                    if let Some(ax) = axis_req {
                        if sk.draw_axis_lock == Some(ax) {
                            sk.draw_axis_lock = None;
                            draw_toast = Some(("Axis Lock: Off".to_owned(), ShredderAccent::Blue));
                        } else {
                            sk.draw_axis_lock = Some(ax);
                            let acc = match ax {
                                AxisDir::X => ShredderAccent::Red,
                                AxisDir::Y => ShredderAccent::Green,
                                AxisDir::Z => ShredderAccent::Blue,
                            };
                            draw_toast = Some((format!("Axis Lock: {}", ax.label()), acc));
                        }
                        changed_draw = true;
                    }

                    // Direct numeric typing while drawing (Length, or Length,Angle, or Fillet/Chamfer value)
                    let digit_pairs = [
                        (KeyCode::Digit0, '0'),
                        (KeyCode::Numpad0, '0'),
                        (KeyCode::Digit1, '1'),
                        (KeyCode::Numpad1, '1'),
                        (KeyCode::Digit2, '2'),
                        (KeyCode::Numpad2, '2'),
                        (KeyCode::Digit3, '3'),
                        (KeyCode::Numpad3, '3'),
                        (KeyCode::Digit4, '4'),
                        (KeyCode::Numpad4, '4'),
                        (KeyCode::Digit5, '5'),
                        (KeyCode::Numpad5, '5'),
                        (KeyCode::Digit6, '6'),
                        (KeyCode::Numpad6, '6'),
                        (KeyCode::Digit7, '7'),
                        (KeyCode::Numpad7, '7'),
                        (KeyCode::Digit8, '8'),
                        (KeyCode::Numpad8, '8'),
                        (KeyCode::Digit9, '9'),
                        (KeyCode::Numpad9, '9'),
                    ];
                    for (kc, ch) in digit_pairs {
                        if keys.just_pressed(kc) && sk.draw_numeric_buf.len() < 20 {
                            sk.draw_numeric_buf.push(ch);
                            changed_draw = true;
                        }
                    }
                    if keys.just_pressed(KeyCode::Period) || keys.just_pressed(KeyCode::NumpadDecimal) {
                        let current_part = sk
                            .draw_numeric_buf
                            .rsplit_once(',')
                            .map(|(_, b)| b)
                            .unwrap_or(&sk.draw_numeric_buf);
                        if !current_part.contains('.') && sk.draw_numeric_buf.len() < 20 {
                            if current_part.trim().is_empty() || current_part.trim() == "-" {
                                sk.draw_numeric_buf.push('0');
                            }
                            sk.draw_numeric_buf.push('.');
                            changed_draw = true;
                        }
                    }
                    if keys.just_pressed(KeyCode::Comma)
                        && !sk.draw_numeric_buf.is_empty()
                        && !sk.draw_numeric_buf.contains(',')
                        && sk.draw_numeric_buf.len() < 18
                    {
                        sk.draw_numeric_buf.push(',');
                        changed_draw = true;
                    }
                    if keys.just_pressed(KeyCode::Minus) || keys.just_pressed(KeyCode::NumpadSubtract) {
                        if let Some((a, b)) = sk.draw_numeric_buf.split_once(',') {
                            let b_trim = b.trim();
                            let next_b = if let Some(stripped) = b_trim.strip_prefix('-') {
                                stripped.to_owned()
                            } else {
                                format!("-{b_trim}")
                            };
                            sk.draw_numeric_buf = format!("{a},{next_b}");
                        } else if sk.draw_numeric_buf.starts_with('-') {
                            sk.draw_numeric_buf.remove(0);
                        } else {
                            sk.draw_numeric_buf.insert(0, '-');
                        }
                        changed_draw = true;
                    }
                    if keys.just_pressed(KeyCode::Backspace) && !sk.draw_numeric_buf.is_empty() {
                        sk.draw_numeric_buf.pop();
                        changed_draw = true;
                    }
                }
                if let Some((msg, acc)) = draw_toast {
                    tool.push_toast(msg, acc);
                }
                if changed_draw {
                    redraw.write(RequestRedraw);
                }
            } else if keys.just_pressed(KeyCode::KeyX)
                && tool.mode == BottomToolMode::Sketch
                && tool.modal.is_none()
                && tool.sketch_draft.is_some()
            {
                let items_ro = items.as_readonly();
                let undo_rec = capture_draft_undo_record(&tool, &items_ro);
                if let Some(ref mut sk) = tool.sketch_draft
                    && let Some(msg) = sk.toggle_selected_construction()
                {
                    history.push_record(undo_rec);
                    tool.push_toast(msg, ShredderAccent::Blue);
                    redraw.write(RequestRedraw);
                }
            }
            // `N` key in Sketch Mode: Perpendicular constraint when 2 edges or 3-4 anchors selected; otherwise Align Normal to Workplane
            if keys.just_pressed(KeyCode::KeyN)
                && !ctrl
                && !alt
                && tool.mode == BottomToolMode::Sketch
            {
                let can_perp = !in_sketch_draw
                    && tool.modal.is_none()
                    && tool.inline_constraint_edit.is_none()
                    && tool
                        .sketch_draft
                        .as_ref()
                        .is_some_and(|s| s.can_apply_perpendicular_from_selection());
                if can_perp {
                    let items_ro = items.as_readonly();
                    let undo_rec = capture_draft_undo_record(&tool, &items_ro);
                    let res = tool
                        .sketch_draft
                        .as_mut()
                        .map(SketchDraftSession::apply_perpendicular_from_selection);
                    match res {
                        Some(Ok(msg)) => {
                            history.push_record(undo_rec);
                            tool.push_toast(msg, ShredderAccent::Green);
                            redraw.write(RequestRedraw);
                        }
                        Some(Err(err)) => {
                            tool.push_toast(err, ShredderAccent::Blue);
                        }
                        None => {}
                    }
                } else if let Some(frame) = tool
                    .sketch_draft
                    .as_ref()
                    .and_then(|s| s.data.support.frame())
                {
                    if tool.saved_3d_camera_pose.is_some() {
                        tool.pending_restore_3d_camera = true;
                        tool.push_toast("Restored 3D Orbit View", ShredderAccent::Blue);
                    } else {
                        tool.pending_align_to_plane = Some(frame);
                        tool.push_toast("Aligned View Normal to Plane", ShredderAccent::Blue);
                    }
                    redraw.write(RequestRedraw);
                }
            }
            if keys.just_pressed(KeyCode::Tab)
                && tool.mode == BottomToolMode::Sketch
                && tool.sketch_draft.is_some()
            {
                let mut tab_toast: Option<(String, ShredderAccent)> = None;
                if let Some(ref mut sk) = tool.sketch_draft {
                    if sk.subtool == SketchSubtool::Draw && sk.data.support.frame().is_none() {
                        // In Free 3D Draw mode, Tab cycles the dynamic 3D triad plane (XY -> YZ -> XZ)
                        sk.free_3d_plane = sk.free_3d_plane.next();
                        sk.draw_axis_lock = None;
                        let next_p = sk.free_3d_plane;
                        if let Some(ref mut st) = sk.draw_shape_stage {
                            let (_, _, n) = next_p.axes();
                            match st {
                                DrawShapeStage::CircleRadius1 { plane_normal, .. }
                                | DrawShapeStage::CircleRadius2 { plane_normal, .. }
                                | DrawShapeStage::PolygonRadius { plane_normal, .. }
                                | DrawShapeStage::Arc3PtEnd { plane_normal, .. }
                                | DrawShapeStage::Arc3PtBulge { plane_normal, .. }
                                | DrawShapeStage::TangentArcEnd { plane_normal, .. } => {
                                    *plane_normal = n;
                                }
                            }
                        }
                        tab_toast = Some((
                            format!("3D Sketch Plane: {}", next_p.label()),
                            next_p.accent(),
                        ));
                    } else {
                        sk.finish_draw_stroke();
                        let sub = match sk.subtool {
                            SketchSubtool::Draw => SketchSubtool::Select,
                            SketchSubtool::Select | SketchSubtool::Ruler | SketchSubtool::Text => {
                                SketchSubtool::Draw
                            }
                        };
                        sk.subtool = sub;
                    }
                }
                if let Some((msg, acc)) = tab_toast {
                    tool.push_toast(msg, acc);
                }
                redraw.write(RequestRedraw);
            }
            if (keys.just_pressed(KeyCode::Enter) || keys.just_pressed(KeyCode::NumpadEnter))
                && tool.mode == BottomToolMode::Sketch
                && tool.sketch_draft.is_some()
            {
                let is_ruler = tool
                    .sketch_draft
                    .as_ref()
                    .is_some_and(|sk| sk.subtool == SketchSubtool::Ruler);
                if is_ruler {
                    let items_ro = items.as_readonly();
                    let undo_rec = capture_draft_undo_record(&tool, &items_ro);
                    let res = tool
                        .sketch_draft
                        .as_mut()
                        .map(|sk| sk.create_constraint_from_selection());
                    if let Some(outcome) = res {
                        match outcome {
                            Ok(msg) => {
                                history.push_record(undo_rec);
                                tool.push_toast(msg, ShredderAccent::Green);
                            }
                            Err(err) => {
                                tool.push_toast(err, ShredderAccent::Blue);
                            }
                        }
                    }
                    redraw.write(RequestRedraw);
                } else {
                    let mut enter_toast: Option<(String, ShredderAccent)> = None;
                    let mut should_redraw = false;
                    if let Some(ref mut sk) = tool.sketch_draft {
                        if !sk.draw_numeric_buf.is_empty() && sk.subtool == SketchSubtool::Draw {
                            if let Some((val, _)) = sk.parse_draw_numeric_input() {
                                match sk.draw_tool {
                                    DrawToolKind::Fillet => {
                                        let r = val.abs().clamp(0.005, 500.0);
                                        sk.fillet_radius = r;
                                        sk.draw_numeric_buf.clear();
                                        enter_toast = Some((
                                            format!("Fillet Radius: {:.3}", r),
                                            ShredderAccent::Green,
                                        ));
                                    }
                                    DrawToolKind::Chamfer => {
                                        let d = val.abs().clamp(0.005, 500.0);
                                        sk.chamfer_distance = d;
                                        sk.draw_numeric_buf.clear();
                                        enter_toast = Some((
                                            format!("Chamfer Distance: {:.3}", d),
                                            ShredderAccent::Green,
                                        ));
                                    }
                                    _ => {
                                        sk.pending_numeric_commit = true;
                                    }
                                }
                            } else {
                                sk.draw_numeric_buf.clear();
                            }
                            should_redraw = true;
                        } else if matches!(
                            sk.draw_shape_stage,
                            Some(DrawShapeStage::CircleRadius2 { .. })
                        ) {
                            // Pressing Enter during Stage 2 with empty buffer immediately commits an equal-radius Circle!
                            sk.pending_numeric_commit = true;
                            should_redraw = true;
                        } else if sk.active_draw_group.is_some()
                            || sk.active_draw_start.is_some()
                            || sk.draw_shape_stage.is_some()
                        {
                            sk.finish_draw_stroke();
                            sk.clear_selection();
                            should_redraw = true;
                        }
                    }
                    if let Some((msg, acc)) = enter_toast {
                        tool.push_toast(msg, acc);
                    }
                    if should_redraw {
                        redraw.write(RequestRedraw);
                    }
                }
            }
            if keys.just_pressed(KeyCode::Escape) {
                if tool.inline_constraint_edit.is_some() {
                    tool.inline_constraint_edit = None;
                    redraw.write(RequestRedraw);
                    return;
                }
                let mut handled_esc = false;
                if let Some(ref mut s) = tool.sketch_draft {
                    if s.picking_constraint_driver.is_some() {
                        s.picking_constraint_driver = None;
                        handled_esc = true;
                    } else if s.eyedropper_active {
                        s.eyedropper_active = false;
                        handled_esc = true;
                    } else if !s.draw_numeric_buf.is_empty() {
                        s.draw_numeric_buf.clear();
                        s.pending_numeric_commit = false;
                        handled_esc = true;
                    } else if s.draw_axis_lock.is_some() {
                        s.draw_axis_lock = None;
                        handled_esc = true;
                    } else if s.active_draw_group.is_some()
                        || s.active_draw_start.is_some()
                        || s.draw_shape_stage.is_some()
                    {
                        s.finish_draw_stroke();
                        s.clear_selection();
                        handled_esc = true;
                    } else if s.subtool == SketchSubtool::Draw || s.subtool == SketchSubtool::Text {
                        s.subtool = SketchSubtool::Select;
                        handled_esc = true;
                    }
                    if handled_esc {
                        redraw.write(RequestRedraw);
                    }
                }
                if !handled_esc && tool.wrap_session.active {
                    tool.wrap_session.pending_cancel = true;
                    redraw.write(RequestRedraw);
                    handled_esc = true;
                }
                if !handled_esc
                    && let Some(ref mut p) = tool.plane_draft
                    && p.eyedropper_active
                {
                    p.eyedropper_active = false;
                    redraw.write(RequestRedraw);
                }
            }

            // Blender-style G (Grab), S (Scale — unless consumed by Symmetry), R (Rotate) initiation
            // (In Setup Mode, setup_tools.rs handles G/S/R directly for Reference Images & Imported Meshes.)
            let op_req = if tool.workspace_mode == crate::view_cube::WORKSPACE_MODE_SETUP {
                None
            } else if keys.just_pressed(KeyCode::KeyG) {
                Some(TransformOpKind::Grab)
            } else if keys.just_pressed(KeyCode::KeyS) && !symmetry_consumed_s {
                Some(TransformOpKind::Scale)
            } else if keys.just_pressed(KeyCode::KeyR) {
                Some(TransformOpKind::Rotate)
            } else {
                None
            };
            if let Some(op) = op_req
                && tool.gizmo_drag.is_none()
                && let Ok(win) = windows.single()
                && let Some(cursor_vec) = win.cursor_position()
                && let Ok((camera, cam_gtf)) = cam_query.single()
            {
                let cursor = pos2(cursor_vec.x, cursor_vec.y);
                let cam_fwd = cam_gtf.rotation() * Vec3::NEG_Z;
                if let Some((centroid, baseline)) =
                    compute_active_transform_baseline(&tool, &items.as_readonly())
                    && let Ok(ray) = camera.viewport_to_world(cam_gtf, cursor_vec)
                {
                    let items_ro = items.as_readonly();
                    let pre_snapshot = if matches!(
                        baseline,
                        ModalBaseline::SketchPoints { .. } | ModalBaseline::BezierHandle { .. }
                    ) {
                        capture_draft_undo_record(&tool, &items_ro)
                    } else {
                        UndoRecord::Full(capture_scene_snapshot_from_query(&items_ro, &tool))
                    };
                    let start_hit = ray_plane_intersection(ray.origin, *ray.direction, centroid, -cam_fwd)
                        .unwrap_or(centroid);
                    let center_2d = project_world_to_screen(camera, cam_gtf, centroid).unwrap_or(cursor);
                    let start_angle = (cursor.y - center_2d.y).atan2(cursor.x - center_2d.x);
                    tool.modal = Some(ModalTransformState {
                        kind: op,
                        axis: AxisConstraint::Free,
                        start_cursor: cursor,
                        centroid,
                        view_normal: cam_fwd,
                        start_ray_hit: start_hit,
                        start_angle_rad: start_angle,
                        typed_input: String::new(),
                        readout: op.label().to_owned(),
                        baseline,
                        pre_snapshot,
                    });
                    redraw.write(RequestRedraw);
                }
            }
        }
    }

    if action_requests.is_empty()
        && history.pending_restore_node.is_none()
        && !history.pending_checkpoint
        && history.pending_setup_undo_snapshot.is_none()
    {
        return;
    }
    let Some(shared) = assets.shared.as_deref() else {
        return;
    };
    let env_tex = assets
        .hdri
        .as_ref()
        .map(|h| h.env_texture.clone())
        .unwrap_or_default();

    if let Some((lbl, pre_imgs, pre_meshes)) = history.pending_setup_undo_snapshot.take() {
        let items_ro = items.as_readonly();
        let mut snap = capture_scene_snapshot_from_query(&items_ro, &tool);
        snap.setup_images = pre_imgs;
        snap.setup_meshes = pre_meshes;
        snap.setup_captured = true;
        history.push_record_labeled(UndoRecord::Full(snap), Some(&lbl));
        redraw.write(RequestRedraw);
    }

    if history.pending_checkpoint {
        history.pending_checkpoint = false;
        let items_ro = items.as_readonly();
        let snap = capture_scene_snapshot_from_query(&items_ro, &tool);
        let id = history.push_live_checkpoint(UndoRecord::Full(snap), Some("Manual Checkpoint"));
        tool.push_toast(
            format!("Saved History Checkpoint #{id}"),
            ShredderAccent::Green,
        );
        redraw.write(RequestRedraw);
    }

    if let Some(target_id) = history.pending_restore_node.take() {
        let items_ro = items.as_readonly();
        let live_now = if !history.live_matches_current {
            Some(UndoRecord::Full(capture_scene_snapshot_from_query(
                &items_ro, &tool,
            )))
        } else {
            None
        };
        match history.restore_node(target_id, live_now) {
            Ok((label, rec)) => {
                if let Some(setup_state) = restore_undo_record(
                    rec,
                    &mut commands,
                    &items_ro,
                    &mut assets.meshes,
                    &mut assets.std_materials,
                    &mut assets.cad_materials,
                    shared,
                    env_tex.clone(),
                    &mut tool,
                    &mut cache_reset,
                ) {
                    history.pending_setup_restore = Some(setup_state);
                }
                tool.push_toast(
                    format!("Restored #{target_id} · {label}"),
                    ShredderAccent::Blue,
                );
                redraw.write(RequestRedraw);
            }
            Err(msg) => {
                tool.push_toast(msg, ShredderAccent::Red);
            }
        }
    }

    for act in action_requests {
        match act {
            CadObjectAction::SelectAll => {
                if tool.mode == BottomToolMode::Sketch
                    && let Some(ref mut sk) = tool.sketch_draft
                {
                    sk.select_all_points();
                } else {
                    for (_, mut obj, _, _, _, _, _, _, _) in items.iter_mut() {
                        if obj.visible && obj.selectable {
                            obj.selected = true;
                        }
                    }
                }
                redraw.write(RequestRedraw);
            }
            CadObjectAction::CopySelected => {
                if tool.mode == BottomToolMode::Sketch
                    && let Some(ref sk) = tool.sketch_draft
                    && !sk.selected_points.is_empty()
                {
                    let count = sk.selected_points.len();
                    clipboard.contents = copy_sketch_selection(&sk.data, &sk.selected_points);
                    tool.push_toast(
                        format!("Copied {count} point(s)"),
                        ShredderAccent::Blue,
                    );
                } else {
                    let mut copied = Vec::new();
                    for (_, obj, tf, topo, _, sk, pl, _, surf) in items.iter() {
                        if obj.selected {
                            let payload = capture_payload_from_components(topo, sk, pl, surf);
                            copied.push(CapturedObject {
                                obj: obj.clone(),
                                transform: *tf,
                                payload,
                            });
                        }
                    }
                    if !copied.is_empty() {
                        let count = copied.len();
                        clipboard.contents = Some(ClipboardContents::Objects(copied));
                        tool.push_toast(
                            format!("Copied {count} object(s)"),
                            ShredderAccent::Blue,
                        );
                    }
                }
            }
            CadObjectAction::CutSelected => {
                if tool.mode == BottomToolMode::Sketch
                    && let Some(ref mut sk) = tool.sketch_draft
                {
                    if !sk.selected_points.is_empty() {
                        clipboard.contents =
                            copy_sketch_selection(&sk.data, &sk.selected_points);
                        let items_ro = items.as_readonly();
                        let rec = capture_draft_undo_record(&tool, &items_ro);
                        history.push_record(rec);
                        if let Some(ref mut sk2) = tool.sketch_draft {
                            sk2.delete_selected_points();
                        }
                        tool.push_toast("Cut sketch selection", ShredderAccent::Blue);
                        redraw.write(RequestRedraw);
                    }
                } else if tool.plane_draft.is_none() {
                    let selected_entities: Vec<Entity> = items
                        .iter()
                        .filter(|(_, o, _, _, _, _, _, _, _)| {
                            o.selected && !matches!(o.kind, CadObjectKind::Sketch | CadObjectKind::Plane)
                        })
                        .map(|(e, _, _, _, _, _, _, _, _)| e)
                        .collect();
                    if !selected_entities.is_empty() {
                        let mut copied = Vec::new();
                        for (_, obj, tf, topo, _, sk, pl, _, surf) in items.iter() {
                            if obj.selected
                                && !matches!(obj.kind, CadObjectKind::Sketch | CadObjectKind::Plane)
                            {
                                let payload = capture_payload_from_components(topo, sk, pl, surf);
                                copied.push(CapturedObject {
                                    obj: obj.clone(),
                                    transform: *tf,
                                    payload,
                                });
                            }
                        }
                        let items_ro = items.as_readonly();
                        let snap = capture_scene_snapshot_from_query(&items_ro, &tool);
                        history.push_undo(snap);
                        let count = copied.len();
                        clipboard.contents = Some(ClipboardContents::Objects(copied));
                        for e in selected_entities {
                            if let Ok((_, _, _, _, overlays, _, _, link, _)) = items.get(e) {
                                despawn_cad_entity_and_links(&mut commands, e, overlays, link);
                            }
                        }
                        tool.push_toast(format!("Cut {count} object(s)"), ShredderAccent::Blue);
                        redraw.write(RequestRedraw);
                    }
                }
            }
            CadObjectAction::Paste => {
                match clipboard.contents.clone() {
                    Some(ClipboardContents::SketchSelection(clip_data))
                        if tool.mode == BottomToolMode::Sketch && tool.sketch_draft.is_some() =>
                    {
                        let items_ro = items.as_readonly();
                        history.push_record(capture_draft_undo_record(&tool, &items_ro));
                        if let Some(ref mut sk) = tool.sketch_draft {
                            let new_sel = sk.data.paste_subgraph(&clip_data);
                            sk.clear_selection();
                            sk.selected_points = new_sel;
                            sk.last_active_point = sk.selected_points.last().copied();
                            if !sk.selected_points.is_empty() {
                                sk.selection_focus = SketchSelectionFocus::Points;
                            }
                        }
                        tool.push_toast("Pasted sketch geometry", ShredderAccent::Green);
                        redraw.write(RequestRedraw);
                    }
                    Some(ClipboardContents::Objects(objs))
                        if !objs.is_empty()
                            && tool.mode == BottomToolMode::Sketch
                            && tool.sketch_draft.is_some()
                            && objs
                                .iter()
                                .all(|c| matches!(c.payload, CapturedPayload::Sketch(_))) =>
                    {
                        let items_ro = items.as_readonly();
                        history.push_record(capture_draft_undo_record(&tool, &items_ro));
                        if let Some(ref mut sk) = tool.sketch_draft {
                            let mut all_sel = Vec::new();
                            for cap in &objs {
                                if let CapturedPayload::Sketch(src_sk) = &cap.payload {
                                    all_sel.extend(sk.data.paste_subgraph(src_sk));
                                }
                            }
                            sk.clear_selection();
                            sk.selected_points = all_sel;
                            sk.last_active_point = sk.selected_points.last().copied();
                            if !sk.selected_points.is_empty() {
                                sk.selection_focus = SketchSelectionFocus::Points;
                            }
                        }
                        tool.push_toast("Imported sketch geometry", ShredderAccent::Green);
                        redraw.write(RequestRedraw);
                    }
                    Some(ClipboardContents::Objects(objs)) if !objs.is_empty() => {
                        let items_ro = items.as_readonly();
                        history.push_undo(capture_scene_snapshot_from_query(&items_ro, &tool));
                        let mut existing_names: Vec<String> =
                            items.iter().map(|(_, o, _, _, _, _, _, _, _)| o.name.clone()).collect();
                        for (_, mut o, _, _, _, _, _, _, _) in items.iter_mut() {
                            o.selected = false;
                        }
                        let count = objs.len();
                        for mut cap in objs {
                            let new_name = make_unique_copy_name(&cap.obj.name, &existing_names);
                            existing_names.push(new_name.clone());
                            cap.obj = CadSceneObject {
                                name: new_name,
                                created_order: seq.next(),
                                selected: true,
                                ..cap.obj
                            };
                            // Preserve exact original world position when pasting sketches, planes, meshes, and surfaces
                            if let CapturedPayload::Plane(pl) = &cap.payload {
                                let (o, r) = pl.effective_frame();
                                cap.transform = Transform::from_translation(o).with_rotation(r);
                            }
                            spawn_captured_object(
                                &mut commands,
                                &mut assets.meshes,
                                &mut assets.std_materials,
                                &mut assets.cad_materials,
                                shared,
                                env_tex.clone(),
                                cap,
                            );
                        }
                        tool.push_toast(format!("Pasted {count} object(s)"), ShredderAccent::Green);
                        cache_reset.0 = true;
                        redraw.write(RequestRedraw);
                    }
                    _ => {}
                }
            }
            CadObjectAction::DeleteSelected => {
                if tool.mode == BottomToolMode::Sketch || tool.sketch_draft.is_some() {
                    let has_sel = tool.sketch_draft.as_ref().is_some_and(|s| {
                        s.selection_focus != SketchSelectionFocus::None
                            || !s.selected_points.is_empty()
                    });
                    if has_sel {
                        let items_ro = items.as_readonly();
                        let rec = capture_draft_undo_record(&tool, &items_ro);
                        if let Some(ref mut sk) = tool.sketch_draft
                            && let Some(msg) = sk.delete_active_selection()
                        {
                            history.push_record(rec);
                            tool.push_toast(msg, ShredderAccent::Blue);
                            redraw.write(RequestRedraw);
                        }
                    }
                } else if tool.plane_draft.is_none() {
                    let mut selected_entities: Vec<Entity> = Vec::new();
                    let mut blocked_planes: Vec<String> = Vec::new();
                    for (e, o, _, _, _, _, pl_opt, _, _) in items.iter() {
                        if !o.selected {
                            continue;
                        }
                        if let Some(pl) = pl_opt
                            && plane_has_dependent_sketch(e, pl.uid, &o.name, &items, &tool)
                        {
                            blocked_planes.push(o.name.clone());
                            continue;
                        }
                        selected_entities.push(e);
                    }
                    if !selected_entities.is_empty() {
                        let items_ro = items.as_readonly();
                        history.push_undo(capture_scene_snapshot_from_query(&items_ro, &tool));
                        let n = selected_entities.len();
                        for e in selected_entities {
                            if let Ok((_, _, _, _, overlays, _, _, link, _)) = items.get(e) {
                                despawn_cad_entity_and_links(&mut commands, e, overlays, link);
                            }
                        }
                        tool.push_toast(format!("Deleted {n} item(s)"), ShredderAccent::Blue);
                        redraw.write(RequestRedraw);
                    } else if let Some(pname) = blocked_planes.first() {
                        tool.push_toast(
                            format!("{pname} has dependent sketch(es) — set Independent first"),
                            ShredderAccent::Red,
                        );
                    } else {
                        history.pending_setup_delete_selected = true;
                    }
                }
            }
            CadObjectAction::Delete(target) => {
                if let Ok((_, o, _, _, overlays, _, pl_opt, link, _)) = items.get(target) {
                    if let Some(pl) = pl_opt
                        && plane_has_dependent_sketch(target, pl.uid, &o.name, &items, &tool)
                    {
                        tool.push_toast(
                            format!(
                                "{} has dependent sketch(es) — set Independent first",
                                o.name
                            ),
                            ShredderAccent::Red,
                        );
                        continue;
                    }
                    let name = o.name.clone();
                    let items_ro = items.as_readonly();
                    history.push_undo(capture_scene_snapshot_from_query(&items_ro, &tool));
                    despawn_cad_entity_and_links(&mut commands, target, overlays, link);
                    tool.push_toast(format!("Deleted {name}"), ShredderAccent::Blue);
                    redraw.write(RequestRedraw);
                } else {
                    history.pending_setup_delete_entities.push(target);
                }
            }
            CadObjectAction::Duplicate(source) => {
                let dup_source = items.get(source).ok().map(
                    |(_, src_obj, src_tf, src_topo, _, sk, pl, _, surf)| {
                        (
                            src_obj.clone(),
                            *src_tf,
                            src_topo.source_mesh.clone(),
                            src_topo.bounds_radius,
                            sk.cloned(),
                            pl.cloned(),
                            surf.cloned(),
                        )
                    },
                );
                if let Some((src_obj, src_tf, src_mesh, bounds_radius, sk, pl, surf)) = dup_source {
                    let items_ro = items.as_readonly();
                    history.push_undo(capture_scene_snapshot_from_query(&items_ro, &tool));
                    let existing_names: Vec<String> =
                        items.iter().map(|(_, o, _, _, _, _, _, _, _)| o.name.clone()).collect();
                    let new_name = make_unique_copy_name(&src_obj.name, &existing_names);
                    let mut dup = CadSceneObject::new(new_name, src_obj.kind, seq.next());
                    dup.selectable = src_obj.selectable;
                    dup.visible = src_obj.visible;
                    dup.selected = true;
                    dup.material_override = src_obj.material_override;
                    dup.view_mode_override = src_obj.view_mode_override;
                    dup.edge_color_override = src_obj.edge_color_override;
                    dup.edge_width_override = src_obj.edge_width_override;
                    dup.vertex_color_override = src_obj.vertex_color_override;
                    dup.vertex_radius_override = src_obj.vertex_radius_override;

                    let payload = if let Some(p) = pl {
                        let mut p2 = p;
                        p2.offset_local[2] += 1.0;
                        CapturedPayload::Plane(p2)
                    } else if let Some(s) = sk {
                        let mut s2 = s;
                        for pt in &mut s2.points {
                            pt[0] += 1.0;
                        }
                        CapturedPayload::Sketch(s2)
                    } else if let Some(sf) = surf {
                        CapturedPayload::NurbsSurface(sf)
                    } else {
                        CapturedPayload::Mesh(Arc::new(
                            src_mesh.unwrap_or_else(crate::cad_sketch::build_empty_sketch_mesh),
                        ))
                    };
                    let mut new_tf = src_tf;
                    if matches!(payload, CapturedPayload::Mesh(_) | CapturedPayload::NurbsSurface(_)) {
                        new_tf.translation.x += (bounds_radius * 1.45).max(2.2);
                    } else if let CapturedPayload::Plane(ref p) = payload {
                        let (o, r) = p.effective_frame();
                        new_tf = Transform::from_translation(o).with_rotation(r);
                    }

                    for (_, mut existing_obj, _, _, _, _, _, _, _) in items.iter_mut() {
                        existing_obj.selected = false;
                    }
                    spawn_captured_object(
                        &mut commands,
                        &mut assets.meshes,
                        &mut assets.std_materials,
                        &mut assets.cad_materials,
                        shared,
                        env_tex.clone(),
                        CapturedObject {
                            obj: dup,
                            transform: new_tf,
                            payload,
                        },
                    );
                    cache_reset.0 = true;
                    redraw.write(RequestRedraw);
                }
            }
            CadObjectAction::SpawnPrimitive(preset) => {
                let items_ro = items.as_readonly();
                history.push_undo(capture_scene_snapshot_from_query(&items_ro, &tool));
                let existing_names: Vec<String> = items
                    .iter()
                    .map(|(_, o, _, _, _, _, _, _, _)| o.name.clone())
                    .collect();
                let base_name = preset.default_name();
                let new_name = if existing_names.iter().any(|n| n == base_name) {
                    make_unique_copy_name(base_name, &existing_names)
                } else {
                    base_name.to_owned()
                };
                let existing_count = existing_names.len();
                let mut obj = CadSceneObject::new(new_name, preset.kind(), seq.next());
                obj.selected = true;

                for (_, mut existing_obj, _, _, _, _, _, _, _) in items.iter_mut() {
                    existing_obj.selected = false;
                }

                let offset_x = if existing_count == 0 {
                    0.0
                } else {
                    ((existing_count % 4) as f32 - 1.0) * 2.4
                };
                let offset_y = if existing_count == 0 {
                    0.0
                } else {
                    ((existing_count / 4) as f32) * 2.4
                };
                let transform = Transform::from_xyz(offset_x, offset_y, preset.default_z_offset());

                spawn_captured_object(
                    &mut commands,
                    &mut assets.meshes,
                    &mut assets.std_materials,
                    &mut assets.cad_materials,
                    shared,
                    env_tex.clone(),
                    CapturedObject {
                        obj,
                        transform,
                        payload: CapturedPayload::Mesh(Arc::new(preset.build_mesh())),
                    },
                );
                cache_reset.0 = true;
                redraw.write(RequestRedraw);
            }
            CadObjectAction::CreateMirrorSketch {
                source,
                plane,
                dependent,
            } => {
                let resolved_src = if let Some(src_e) = source {
                    items.get(src_e).ok().map(|(e, src_obj, src_tf, _, _, sk, _, _, _)| {
                        let live_sk = if let Some(ref draft) = tool.sketch_draft
                            && draft.editing_entity == Some(e)
                        {
                            Some(draft.data.clone())
                        } else {
                            sk.cloned()
                        };
                        (src_obj.clone(), *src_tf, live_sk)
                    })
                } else {
                    tool.sketch_draft.as_ref().map(|draft| {
                        let mut stub = CadSceneObject::new(
                            draft.name.clone(),
                            CadObjectKind::Sketch,
                            seq.next(),
                        );
                        stub.created_order = draft.editing_entity.map_or(0, |_| 1);
                        (stub, Transform::IDENTITY, Some(draft.data.clone()))
                    })
                };
                if let Some((src_obj, src_tf, Some(mut src_sk))) = resolved_src {
                    if src_tf != Transform::IDENTITY {
                        let m = src_tf.to_matrix();
                        for p in &mut src_sk.points {
                            *p = m.transform_point3(Vec3::from_array(*p)).to_array();
                        }
                    }
                    let items_ro = items.as_readonly();
                    history.push_undo(capture_scene_snapshot_from_query(&items_ro, &tool));
                    let existing_names: Vec<String> = items
                        .iter()
                        .map(|(_, o, _, _, _, _, _, _, _)| o.name.clone())
                        .collect();
                    let base_mirror_name =
                        format!("{} (Mirror {})", src_obj.name, plane.short_label());
                    let new_name = if existing_names.contains(&base_mirror_name) {
                        make_unique_copy_name(&base_mirror_name, &existing_names)
                    } else {
                        base_mirror_name
                    };
                    let mirrored_sk =
                        src_sk.mirrored_clone(&plane, src_obj.created_order, dependent);
                    let mut dup = CadSceneObject::new(new_name, CadObjectKind::Sketch, seq.next());
                    dup.selectable = src_obj.selectable;
                    dup.visible = src_obj.visible;
                    dup.selected = true;
                    dup.material_override = src_obj.material_override;
                    dup.view_mode_override = src_obj.view_mode_override;
                    dup.edge_color_override = src_obj.edge_color_override;
                    dup.edge_width_override = src_obj.edge_width_override;
                    dup.vertex_color_override = src_obj.vertex_color_override;
                    dup.vertex_radius_override = src_obj.vertex_radius_override;
                    for (_, mut existing_obj, _, _, _, _, _, _, _) in items.iter_mut() {
                        existing_obj.selected = false;
                    }
                    spawn_captured_object(
                        &mut commands,
                        &mut assets.meshes,
                        &mut assets.std_materials,
                        &mut assets.cad_materials,
                        shared,
                        env_tex.clone(),
                        CapturedObject {
                            obj: dup,
                            transform: Transform::IDENTITY,
                            payload: CapturedPayload::Sketch(mirrored_sk),
                        },
                    );
                    cache_reset.0 = true;
                    redraw.write(RequestRedraw);
                    tool.push_toast(
                        format!(
                            "Created {} mirror sketch ({})",
                            plane.short_label(),
                            if dependent { "Dependent" } else { "Independent" }
                        ),
                        ShredderAccent::Green,
                    );
                } else {
                    tool.push_toast("Select a Sketch to mirror", ShredderAccent::Blue);
                }
            }
            CadObjectAction::CreateLinearArray {
                source,
                count,
                step,
            } => {
                let total_count = count.clamp(2, 64);
                let resolved_src = if let Some(src_e) = source {
                    items.get(src_e).ok().map(|(e, src_obj, src_tf, _, _, sk, _, _, _)| {
                        let live_sk = if let Some(ref draft) = tool.sketch_draft
                            && draft.editing_entity == Some(e)
                        {
                            Some(draft.data.clone())
                        } else {
                            sk.cloned()
                        };
                        (src_obj.clone(), *src_tf, live_sk)
                    })
                } else {
                    tool.sketch_draft.as_ref().map(|draft| {
                        let stub = CadSceneObject::new(
                            draft.name.clone(),
                            CadObjectKind::Sketch,
                            seq.next(),
                        );
                        (stub, Transform::IDENTITY, Some(draft.data.clone()))
                    })
                };
                if let Some((src_obj, src_tf, Some(mut base_sk))) = resolved_src {
                    if src_tf != Transform::IDENTITY {
                        let m = src_tf.to_matrix();
                        for p in &mut base_sk.points {
                            *p = m.transform_point3(Vec3::from_array(*p)).to_array();
                        }
                    }
                    let items_ro = items.as_readonly();
                    history.push_undo(capture_scene_snapshot_from_query(&items_ro, &tool));
                    let mut existing_names: Vec<String> = items
                        .iter()
                        .map(|(_, o, _, _, _, _, _, _, _)| o.name.clone())
                        .collect();
                    for (_, mut existing_obj, _, _, _, _, _, _, _) in items.iter_mut() {
                        existing_obj.selected = false;
                    }
                    for k in 1..total_count {
                        let offset = step * (k as f32);
                        let mut copy_sk = base_sk.clone();
                        copy_sk.mirror_source = None;
                        for p in &mut copy_sk.points {
                            *p = (Vec3::from_array(*p) + offset).to_array();
                        }
                        if let SketchPlaneSupport::CustomPlane {
                            ref mut origin,
                            ref mut dependent,
                            ..
                        } = copy_sk.support
                        {
                            *origin = (Vec3::from_array(*origin) + offset).to_array();
                            *dependent = false;
                        }
                        let base_name = format!("{} (Linear #{})", src_obj.name, k + 1);
                        let new_name = if existing_names.contains(&base_name) {
                            make_unique_copy_name(&base_name, &existing_names)
                        } else {
                            base_name
                        };
                        existing_names.push(new_name.clone());
                        let mut dup = CadSceneObject::new(new_name, CadObjectKind::Sketch, seq.next());
                        dup.selectable = src_obj.selectable;
                        dup.visible = src_obj.visible;
                        dup.selected = true;
                        dup.material_override = src_obj.material_override;
                        dup.view_mode_override = src_obj.view_mode_override;
                        dup.edge_color_override = src_obj.edge_color_override;
                        dup.edge_width_override = src_obj.edge_width_override;
                        dup.vertex_color_override = src_obj.vertex_color_override;
                        dup.vertex_radius_override = src_obj.vertex_radius_override;
                        spawn_captured_object(
                            &mut commands,
                            &mut assets.meshes,
                            &mut assets.std_materials,
                            &mut assets.cad_materials,
                            shared,
                            env_tex.clone(),
                            CapturedObject {
                                obj: dup,
                                transform: Transform::IDENTITY,
                                payload: CapturedPayload::Sketch(copy_sk),
                            },
                        );
                    }
                    cache_reset.0 = true;
                    redraw.write(RequestRedraw);
                    tool.push_toast(
                        format!("Created Linear Array ({total_count} instances)"),
                        ShredderAccent::Green,
                    );
                } else {
                    tool.push_toast("Select a Sketch to create a Linear Array", ShredderAccent::Blue);
                }
            }
            CadObjectAction::CreatePolarArray {
                source,
                count,
                total_angle_deg,
                axis,
                center,
            } => {
                let total_count = count.clamp(2, 64);
                let axis_dir = axis.normalize_or_zero();
                let axis_dir = if axis_dir.length_squared() < 1e-6 {
                    Vec3::Z
                } else {
                    axis_dir
                };
                let resolved_src = if let Some(src_e) = source {
                    items.get(src_e).ok().map(|(e, src_obj, src_tf, _, _, sk, _, _, _)| {
                        let live_sk = if let Some(ref draft) = tool.sketch_draft
                            && draft.editing_entity == Some(e)
                        {
                            Some(draft.data.clone())
                        } else {
                            sk.cloned()
                        };
                        (src_obj.clone(), *src_tf, live_sk)
                    })
                } else {
                    tool.sketch_draft.as_ref().map(|draft| {
                        let stub = CadSceneObject::new(
                            draft.name.clone(),
                            CadObjectKind::Sketch,
                            seq.next(),
                        );
                        (stub, Transform::IDENTITY, Some(draft.data.clone()))
                    })
                };
                if let Some((src_obj, src_tf, Some(mut base_sk))) = resolved_src {
                    if src_tf != Transform::IDENTITY {
                        let m = src_tf.to_matrix();
                        for p in &mut base_sk.points {
                            *p = m.transform_point3(Vec3::from_array(*p)).to_array();
                        }
                    }
                    let items_ro = items.as_readonly();
                    history.push_undo(capture_scene_snapshot_from_query(&items_ro, &tool));
                    let mut existing_names: Vec<String> = items
                        .iter()
                        .map(|(_, o, _, _, _, _, _, _, _)| o.name.clone())
                        .collect();
                    for (_, mut existing_obj, _, _, _, _, _, _, _) in items.iter_mut() {
                        existing_obj.selected = false;
                    }
                    let full_circle = (total_angle_deg.abs() - 360.0).abs() < 0.05;
                    let step_rad = if full_circle {
                        total_angle_deg.to_radians() / (total_count as f32)
                    } else {
                        total_angle_deg.to_radians() / ((total_count - 1).max(1) as f32)
                    };
                    for k in 1..total_count {
                        let q = Quat::from_axis_angle(axis_dir, step_rad * (k as f32));
                        let rot_pt = |p: Vec3| center + q * (p - center);
                        let mut copy_sk = base_sk.clone();
                        copy_sk.mirror_source = None;
                        for p in &mut copy_sk.points {
                            *p = rot_pt(Vec3::from_array(*p)).to_array();
                        }
                        if let SketchPlaneSupport::CustomPlane {
                            ref mut origin,
                            ref mut u_axis,
                            ref mut v_axis,
                            ref mut normal,
                            ref mut dependent,
                            ..
                        } = copy_sk.support
                        {
                            *origin = rot_pt(Vec3::from_array(*origin)).to_array();
                            *u_axis = (q * Vec3::from_array(*u_axis)).normalize_or_zero().to_array();
                            *v_axis = (q * Vec3::from_array(*v_axis)).normalize_or_zero().to_array();
                            *normal = (q * Vec3::from_array(*normal)).normalize_or_zero().to_array();
                            *dependent = false;
                        }
                        let base_name = format!("{} (Polar #{})", src_obj.name, k + 1);
                        let new_name = if existing_names.contains(&base_name) {
                            make_unique_copy_name(&base_name, &existing_names)
                        } else {
                            base_name
                        };
                        existing_names.push(new_name.clone());
                        let mut dup = CadSceneObject::new(new_name, CadObjectKind::Sketch, seq.next());
                        dup.selectable = src_obj.selectable;
                        dup.visible = src_obj.visible;
                        dup.selected = true;
                        dup.material_override = src_obj.material_override;
                        dup.view_mode_override = src_obj.view_mode_override;
                        dup.edge_color_override = src_obj.edge_color_override;
                        dup.edge_width_override = src_obj.edge_width_override;
                        dup.vertex_color_override = src_obj.vertex_color_override;
                        dup.vertex_radius_override = src_obj.vertex_radius_override;
                        spawn_captured_object(
                            &mut commands,
                            &mut assets.meshes,
                            &mut assets.std_materials,
                            &mut assets.cad_materials,
                            shared,
                            env_tex.clone(),
                            CapturedObject {
                                obj: dup,
                                transform: Transform::IDENTITY,
                                payload: CapturedPayload::Sketch(copy_sk),
                            },
                        );
                    }
                    cache_reset.0 = true;
                    redraw.write(RequestRedraw);
                    tool.push_toast(
                        format!("Created Polar Array ({total_count} instances, {total_angle_deg:.0}°)"),
                        ShredderAccent::Green,
                    );
                } else {
                    tool.push_toast("Select a Sketch to create a Polar Array", ShredderAccent::Blue);
                }
            }
            CadObjectAction::Undo => {
                let items_ro = items.as_readonly();
                let live_rec = if history
                    .current_id
                    .and_then(|id| history.node(id))
                    .and_then(|n| n.payload.as_ref())
                    .is_some_and(|p| matches!(p, UndoRecord::Draft { .. }))
                {
                    capture_draft_undo_record(&tool, &items_ro)
                } else {
                    UndoRecord::Full(capture_scene_snapshot_from_query(&items_ro, &tool))
                };
                match history.step_undo(live_rec) {
                    Ok((nid, prev)) => {
                        if let Some(setup_state) = restore_undo_record(
                            prev,
                            &mut commands,
                            &items_ro,
                            &mut assets.meshes,
                            &mut assets.std_materials,
                            &mut assets.cad_materials,
                            shared,
                            env_tex.clone(),
                            &mut tool,
                            &mut cache_reset,
                        ) {
                            history.pending_setup_restore = Some(setup_state);
                        }
                        tool.push_toast(format!("Undo -> #{nid}"), ShredderAccent::Blue);
                        redraw.write(RequestRedraw);
                    }
                    Err(msg) => {
                        if history.nodes.len() > 0 {
                            tool.push_toast(msg, ShredderAccent::Blue);
                        }
                    }
                }
            }
            CadObjectAction::Redo => {
                let items_ro = items.as_readonly();
                match history.step_redo() {
                    Ok((nid, next)) => {
                        if let Some(setup_state) = restore_undo_record(
                            next,
                            &mut commands,
                            &items_ro,
                            &mut assets.meshes,
                            &mut assets.std_materials,
                            &mut assets.cad_materials,
                            shared,
                            env_tex.clone(),
                            &mut tool,
                            &mut cache_reset,
                        ) {
                            history.pending_setup_restore = Some(setup_state);
                        }
                        tool.push_toast(format!("Redo -> #{nid}"), ShredderAccent::Blue);
                        redraw.write(RequestRedraw);
                    }
                    Err(msg) => {
                        if history.nodes.len() > 0 {
                            tool.push_toast(msg, ShredderAccent::Blue);
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

fn copy_sketch_selection(data: &SketchData, selected: &[usize]) -> Option<ClipboardContents> {
    data.extract_selection_subgraph(selected)
        .map(ClipboardContents::SketchSelection)
}

/// Returns `(anchor_world, handle_offset, knob_world)` for the currently selected Bezier handle, if any.
pub fn selected_bezier_handle_world(sk: &SketchDraftSession) -> Option<(Vec3, Vec3, Vec3)> {
    let sh = sk.selected_handle?;
    let pts_w = sk.data.vec3_points();
    let &anchor = pts_w.get(sh.point_idx)?;
    match sh.target {
        HandleTarget::Segment(sid) => {
            let seg = sk.data.segments.iter().find(|s| s.id == sid)?;
            if !seg.effective_kind().is_spline_with_handles() || seg.point_indices.len() < 3 {
                return None;
            }
            let loc = seg.point_indices.iter().position(|&p| p == sh.point_idx)?;
            let resolved = resolved_handles_for_curve(
                &pts_w,
                &seg.point_indices,
                &seg.handles,
                seg.closed,
            );
            let &(h_in, h_out) = resolved.get(loc)?;
            let off = if sh.is_out { h_out } else { h_in };
            Some((anchor, off, anchor + off))
        }
        _ => None,
    }
}

fn compute_active_transform_baseline(
    tool: &ActiveToolState,
    items: &Query<SceneSnapshotQueryItem<'_>>,
) -> Option<(Vec3, ModalBaseline)> {
    if tool.mode == BottomToolMode::Sketch || tool.sketch_draft.is_some() {
        let sk = tool.sketch_draft.as_ref()?;
        if sk.selection_focus == SketchSelectionFocus::Handle
            && let Some(sh) = sk.selected_handle
            && let Some((anchor, initial_offset, knob_world)) = selected_bezier_handle_world(sk)
        {
            return Some((
                knob_world,
                ModalBaseline::BezierHandle {
                    target: sh.target,
                    point_idx: sh.point_idx,
                    is_out: sh.is_out,
                    anchor,
                    initial_offset,
                },
            ));
        }
        if !sk.selected_points.is_empty() {
            let mut pts = Vec::with_capacity(sk.selected_points.len());
            let mut sum = Vec3::ZERO;
            for &idx in &sk.selected_points {
                if let Some(arr) = sk.data.points.get(idx) {
                    let v = Vec3::from_array(*arr);
                    pts.push((idx, v));
                    sum += v;
                }
            }
            if !pts.is_empty() {
                let centroid = sum / pts.len() as f32;
                return Some((centroid, ModalBaseline::SketchPoints { initial_points: pts }));
            }
        }
        return None;
    }

    if tool.mode == BottomToolMode::Plane || tool.plane_draft.is_some() {
        let pl = tool.plane_draft.as_ref()?;
        let (o, _) = pl.data.effective_frame();
        return Some((
            o,
            ModalBaseline::PlaneDraft {
                initial_data: pl.data.clone(),
            },
        ));
    }

    // Outside active Sketch/Plane edit mode, lock Sketches & Datum Planes against accidental move/scale/rotate.
    let mut initial = Vec::new();
    let mut sum = Vec3::ZERO;
    for (e, obj, tf, topo, _, _sk, pl, _, _) in items.iter() {
        if obj.selected && !matches!(obj.kind, CadObjectKind::Sketch | CadObjectKind::Plane) {
            let center = tf.transform_point(topo.bounds_center);
            sum += center;
            initial.push((e, *tf, pl.cloned()));
        }
    }
    if initial.is_empty() {
        return None;
    }
    let centroid = sum / initial.len() as f32;
    Some((centroid, ModalBaseline::SceneObjects { initial }))
}

fn active_gizmo_origin(
    tool: &ActiveToolState,
    items: &Query<SceneSnapshotQueryItem<'_>>,
) -> Option<Vec3> {
    if tool.mode == BottomToolMode::Sketch || tool.sketch_draft.is_some() {
        let sk = tool.sketch_draft.as_ref()?;
        if sk.selection_focus == SketchSelectionFocus::Handle
            && let Some((_, _, knob)) = selected_bezier_handle_world(sk)
        {
            return Some(knob);
        }
        if !sk.selected_points.is_empty() {
            let mut sum = Vec3::ZERO;
            let mut count = 0usize;
            for &idx in &sk.selected_points {
                if let Some(arr) = sk.data.points.get(idx) {
                    sum += Vec3::from_array(*arr);
                    count += 1;
                }
            }
            return (count > 0).then(|| sum / count as f32);
        }
        return None;
    }
    if tool.mode == BottomToolMode::Plane || tool.plane_draft.is_some() {
        return tool.plane_draft.as_ref().map(|pl| pl.data.effective_frame().0);
    }
    let mut sum = Vec3::ZERO;
    let mut count = 0usize;
    for (_, obj, tf, topo, _, _, _, _, _) in items.iter() {
        if obj.selected && !matches!(obj.kind, CadObjectKind::Sketch | CadObjectKind::Plane) {
            let c = tf.transform_point(topo.bounds_center);
            sum += c;
            count += 1;
        }
    }
    (count > 0).then(|| sum / count as f32)
}

#[allow(clippy::too_many_arguments)]
fn apply_delta_to_baseline(
    baseline: &ModalBaseline,
    centroid: Vec3,
    translation: Vec3,
    rot_delta: Quat,
    scale_vec: Vec3,
    tool: &mut ActiveToolState,
    items: &mut Query<MutSceneQuery<'_>>,
    mut sketch_query_sync: Option<(&mut Assets<Mesh>, &mut Assets<StandardMaterial>)>,
    cam_fwd: Vec3,
    alt_free: bool,
) {
    match baseline {
        ModalBaseline::SketchPoints { initial_points } => {
            if let Some(ref mut sk) = tool.sketch_draft {
                let is_reset = translation.length_squared() < 1e-12
                    && (scale_vec - Vec3::ONE).length_squared() < 1e-12
                    && rot_delta.angle_between(Quat::IDENTITY) < 1e-6;
                let prev_pts = sk.data.points.clone();
                let mut moved_idxs = Vec::with_capacity(initial_points.len());
                let mut drag_targets = Vec::with_capacity(initial_points.len());
                for &(idx, p0) in initial_points {
                    let rel = p0 - centroid;
                    let scaled = rel * scale_vec;
                    let rotated = rot_delta * scaled;
                    let moved = sk.data.support.project_point(centroid + rotated + translation);
                    if sk.data.is_point_pinned(idx) {
                        sk.data.slide_pinned_point(idx, moved, -cam_fwd);
                    } else if sk.data.find_blend_endpoint_owner(idx).is_some() {
                        sk.data.slide_blend_endpoint(idx, moved, -cam_fwd);
                    } else if let Some(slot) = sk.data.points.get_mut(idx) {
                        *slot = moved.to_array();
                    }
                    moved_idxs.push(idx);
                    drag_targets.push((idx, moved));
                }
                if !is_reset {
                    sk.data.sync_conic_invariants(&moved_idxs, &prev_pts);
                    sk.data
                        .solve_constraints_drag(&drag_targets, sk.active_workplane);
                }
                sk.data.sync_pinned_points(-cam_fwd);
            }
        }
        ModalBaseline::BezierHandle {
            target,
            point_idx,
            is_out,
            anchor,
            initial_offset,
        } => {
            if let Some(ref mut sk) = tool.sketch_draft {
                let target_world = sk
                    .data
                    .support
                    .project_point(*anchor + *initial_offset + translation);
                let new_off = target_world - *anchor;
                sk.data
                    .apply_handle_drag(*target, *point_idx, *is_out, new_off, alt_free);
                sk.data.sync_pinned_points(-cam_fwd);
            }
        }
        ModalBaseline::PlaneDraft { initial_data } => {
            if let Some(ref mut pl) = tool.plane_draft {
                pl.data = initial_data.clone();
                let (_, base_q) = pl.data.base_frame();
                let local_delta = base_q.inverse() * translation;
                pl.data.offset_local = [
                    pl.data.offset_local[0] + local_delta.x,
                    pl.data.offset_local[1] + local_delta.y,
                    pl.data.offset_local[2] + local_delta.z,
                ];
                let (rx, ry, rz) = rot_delta.to_euler(EulerRot::XYZ);
                pl.data.rotation_deg = [
                    pl.data.rotation_deg[0] + rx.to_degrees(),
                    pl.data.rotation_deg[1] + ry.to_degrees(),
                    pl.data.rotation_deg[2] + rz.to_degrees(),
                ];
                let factor = (scale_vec.x + scale_vec.y) * 0.5;
                if (factor - 1.0).abs() > 1e-4 {
                    pl.data.size[0] = (pl.data.size[0] * factor).clamp(0.25, 200.0);
                    pl.data.size[1] = (pl.data.size[1] * factor).clamp(0.25, 200.0);
                }
            }
        }
        ModalBaseline::SceneObjects { initial } => {
            for &(entity, tf0, ref pl0) in initial {
                if let Ok((_, _, mut tf, _, _, _, pl_opt, _, _)) = items.get_mut(entity) {
                    if let (Some(base_pl), Some(mut pl)) = (pl0.as_ref(), pl_opt) {
                        *pl = base_pl.clone();
                        let (_, base_q) = pl.base_frame();
                        let local_delta = base_q.inverse() * translation;
                        pl.offset_local = [
                            pl.offset_local[0] + local_delta.x,
                            pl.offset_local[1] + local_delta.y,
                            pl.offset_local[2] + local_delta.z,
                        ];
                        let (rx, ry, rz) = rot_delta.to_euler(EulerRot::XYZ);
                        pl.rotation_deg = [
                            pl.rotation_deg[0] + rx.to_degrees(),
                            pl.rotation_deg[1] + ry.to_degrees(),
                            pl.rotation_deg[2] + rz.to_degrees(),
                        ];
                        let (new_o, new_r) = pl.effective_frame();
                        tf.translation = new_o;
                        tf.rotation = new_r;
                    } else {
                        let rel = tf0.translation - centroid;
                        let moved = centroid + rot_delta * (rel * scale_vec) + translation;
                        tf.translation = moved;
                        tf.rotation = (rot_delta * tf0.rotation).normalize();
                        tf.scale = (tf0.scale * scale_vec).clamp(Vec3::splat(0.01), Vec3::splat(1000.0));
                    }
                }
            }
            let _ = &mut sketch_query_sync;
        }
    }
}

/// Interactive priority snap, 3D gizmos, modal G/S/R transforms, marquee box select, & Sketch/Plane clicking.
#[allow(clippy::too_many_arguments)]
pub fn handle_cad_gizmo_box_sketch_plane_interaction(
    mouse_buttons: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    time: Res<Time>,
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
    cam_query: Query<(&Camera, &GlobalTransform), With<MainViewportCamera>>,
    cam_state: Res<ViewportCameraState>,
    display: Res<ViewportDisplayState>,
    gate: Res<ViewportInputGate>,
    drag_session: Res<ViewportDragSession>,
    mut tool: ResMut<ActiveToolState>,
    mut history: ResMut<SceneHistory>,
    mut cache_reset: ResMut<OverlaySyncCacheReset>,
    mut sketch_cache: ResMut<SketchEvalCache>,
    mut items: Query<MutSceneQuery<'_>>,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    let Ok(win) = windows.single() else {
        return;
    };
    let Some(cursor_vec) = win.cursor_position() else {
        return;
    };
    let cursor = pos2(cursor_vec.x, cursor_vec.y);
    let Ok((camera, cam_gtf)) = cam_query.single() else {
        return;
    };
    let Ok(ray) = camera.viewport_to_world(cam_gtf, cursor_vec) else {
        return;
    };
    let cam_pos = cam_gtf.translation();
    let cam_fwd = cam_gtf.rotation() * Vec3::NEG_Z;
    let win_h = win.height().max(120.0);
    let grid_params = (
        cam_state.active_grid_plane_mode(),
        visible_grid_step_for_scale(cam_state.active_grid_view_scale()),
    );

    let alt_now = keys.pressed(KeyCode::AltLeft) || keys.pressed(KeyCode::AltRight);
    let view_wp = cam_state.active_workplane();
    if let Some(ref mut sk) = tool.sketch_draft {
        sk.sync_active_workplane(view_wp);
        sk.last_grid_step = grid_params.1;
    }
    let cached_entity = tool.editing_entity();
    if tool.mode == BottomToolMode::Sketch
        && let Some(ref mut sk) = tool.sketch_draft
    {
        sk.last_view_normal = (-cam_fwd).try_normalize().unwrap_or(Vec3::Z);
        let fallback_n = sk
            .data
            .support
            .frame()
            .map(|(_, _, _, n)| n)
            .unwrap_or(-cam_fwd);
        let sketch_px_w = world_per_pixel_at(
            cam_state.pivot,
            cam_pos,
            cam_fwd,
            cam_state.orthographic,
            cam_state.distance,
            win_h,
        );
        sketch_cache.ensure(cached_entity, &sk.data, fallback_n, sketch_px_w);
    }

    // 1. Handle active Modal Transform (G / S / R) first
    if tool.modal.is_some() {
        if mouse_buttons.just_pressed(MouseButton::Right) {
            tool.snap_hover = None;
            if let Some(m) = tool.modal.take() {
                apply_delta_to_baseline(
                    &m.baseline,
                    m.centroid,
                    Vec3::ZERO,
                    Quat::IDENTITY,
                    Vec3::ONE,
                    &mut tool,
                    &mut items,
                    None,
                    cam_fwd,
                    false,
                );
                cache_reset.0 = true;
                redraw.write(RequestRedraw);
            }
            return;
        }
        if mouse_buttons.just_pressed(MouseButton::Left) {
            tool.snap_hover = None;
            if let Some(m) = tool.modal.take() {
                history.push_record(m.pre_snapshot);
                cache_reset.0 = true;
                redraw.write(RequestRedraw);
            }
            return;
        }

        if let Some(mut modal) = tool.modal.take() {
            let mut translation = Vec3::ZERO;
            let mut rot_delta = Quat::IDENTITY;
            let mut scale_vec = Vec3::ONE;

            let typed_val: Option<f32> = if modal.typed_input.is_empty() {
                None
            } else {
                modal.typed_input.parse::<f32>().ok()
            };
            let has_typed_raw = !modal.typed_input.is_empty();

            match modal.kind {
                TransformOpKind::Grab => {
                    let delta = if has_typed_raw {
                        tool.snap_hover = None;
                        let val = typed_val.unwrap_or(0.0);
                        match modal.axis {
                            AxisConstraint::Axis(dir) => dir.unit() * val,
                            AxisConstraint::PlanePerp(dir) => {
                                let n = dir.unit();
                                let cur_hit = ray_plane_intersection(
                                    ray.origin,
                                    *ray.direction,
                                    modal.centroid,
                                    n,
                                )
                                .unwrap_or(modal.start_ray_hit);
                                let raw_d = cur_hit - modal.start_ray_hit;
                                let flat = raw_d - n * raw_d.dot(n);
                                let dir_u = flat.try_normalize().unwrap_or_else(|| {
                                    if n.x.abs() < 0.9 { Vec3::X } else { Vec3::Y }
                                        .cross(n)
                                        .normalize()
                                });
                                dir_u * val
                            }
                            AxisConstraint::Free => {
                                let cur_hit = ray_plane_intersection(
                                    ray.origin,
                                    *ray.direction,
                                    modal.centroid,
                                    -modal.view_normal,
                                )
                                .unwrap_or(modal.start_ray_hit);
                                let dir_u = (cur_hit - modal.start_ray_hit)
                                    .try_normalize()
                                    .unwrap_or(Vec3::X);
                                dir_u * val
                            }
                        }
                    } else {
                        let ignore_idx: Vec<usize> = match modal.baseline {
                            ModalBaseline::SketchPoints { ref initial_points } => {
                                initial_points.iter().map(|(i, _)| *i).collect()
                            }
                            ModalBaseline::BezierHandle { point_idx, .. } => vec![point_idx],
                            _ => Vec::new(),
                        };
                        let snap_hit = if tool.any_snap_enabled()
                            && tool.mode == BottomToolMode::Sketch
                        {
                            let items_ro = items.as_readonly();
                            let raw_snap = compute_scene_snap(
                                cursor,
                                ray,
                                camera,
                                cam_gtf,
                                cam_fwd,
                                tool.snap_masks,
                                grid_params,
                                tool.sketch_draft.as_ref(),
                                Some(&sketch_cache),
                                &ignore_idx,
                                tool.editing_entity(),
                                &items_ro,
                                &display,
                                modal.centroid,
                            );
                            let eff_masks = effective_snap_masks_for_sketch(
                                tool.snap_masks,
                                tool.sketch_draft.as_ref(),
                            );
                            Some(stabilize_snap_with_hysteresis(
                                raw_snap,
                                tool.snap_hover,
                                eff_masks,
                                cursor,
                                camera,
                                cam_gtf,
                            ))
                        } else {
                            None
                        };
                        match modal.axis {
                            AxisConstraint::Free => {
                                if let Some(sh) = snap_hit
                                    && sh.kind != SnapKind::Plane
                                {
                                    tool.snap_hover = Some(sh);
                                    sh.world_pos - modal.centroid
                                } else {
                                    tool.snap_hover = None;
                                    let cur_hit = ray_plane_intersection(
                                        ray.origin,
                                        *ray.direction,
                                        modal.centroid,
                                        -modal.view_normal,
                                    )
                                    .unwrap_or(modal.start_ray_hit);
                                    cur_hit - modal.start_ray_hit
                                }
                            }
                            AxisConstraint::Axis(dir) => {
                                let u = dir.unit();
                                if let Some(sh) = snap_hit
                                    && matches!(
                                        sh.kind,
                                        SnapKind::Vertex
                                            | SnapKind::MeshVertex
                                            | SnapKind::Midpoint
                                            | SnapKind::Intersect
                                            | SnapKind::Grid
                                            | SnapKind::Edge
                                            | SnapKind::Axis(_)
                                    )
                                {
                                    tool.snap_hover = Some(sh);
                                    u * (sh.world_pos - modal.centroid).dot(u)
                                } else {
                                    tool.snap_hover = None;
                                    let (_, t0) = closest_params_lines(
                                        ray.origin,
                                        *ray.direction,
                                        modal.centroid,
                                        u,
                                    );
                                    let start_p = (modal.start_ray_hit - modal.centroid).dot(u);
                                    u * (t0 - start_p)
                                }
                            }
                            AxisConstraint::PlanePerp(dir) => {
                                tool.snap_hover = None;
                                let n = dir.unit();
                                let p0 = ray_plane_intersection(
                                    ray.origin,
                                    *ray.direction,
                                    modal.centroid,
                                    n,
                                )
                                .unwrap_or(modal.start_ray_hit);
                                let d = p0 - modal.start_ray_hit;
                                d - n * d.dot(n)
                            }
                        }
                    };
                    translation = delta;
                    modal.readout = if has_typed_raw {
                        format!("Move [{}] = {} (Enter/LMB)", modal.axis.label(), modal.typed_input)
                    } else {
                        format!(
                            "Move [{}] ({:.2}, {:.2}, {:.2})",
                            modal.axis.label(),
                            delta.x,
                            delta.y,
                            delta.z
                        )
                    };
                }
                TransformOpKind::Scale => {
                    let f = if let Some(val) = typed_val {
                        if val.abs() < 1e-4 {
                            1e-4
                        } else {
                            val.clamp(-1000.0, 1000.0)
                        }
                    } else if has_typed_raw {
                        1.0
                    } else {
                        let c2 = project_world_to_screen(camera, cam_gtf, modal.centroid)
                            .unwrap_or(modal.start_cursor);
                        let r0 = modal.start_cursor.distance(c2).max(24.0);
                        let r1 = cursor.distance(c2).max(2.0);
                        (r1 / r0).clamp(0.05, 20.0)
                    };
                    scale_vec = match modal.axis {
                        AxisConstraint::Free => Vec3::splat(f),
                        AxisConstraint::Axis(AxisDir::X) => Vec3::new(f, 1.0, 1.0),
                        AxisConstraint::Axis(AxisDir::Y) => Vec3::new(1.0, f, 1.0),
                        AxisConstraint::Axis(AxisDir::Z) => Vec3::new(1.0, 1.0, f),
                        AxisConstraint::PlanePerp(AxisDir::X) => Vec3::new(1.0, f, f),
                        AxisConstraint::PlanePerp(AxisDir::Y) => Vec3::new(f, 1.0, f),
                        AxisConstraint::PlanePerp(AxisDir::Z) => Vec3::new(f, f, 1.0),
                    };
                    modal.readout = if has_typed_raw {
                        format!("Scale [{}] x{} (Enter/LMB)", modal.axis.label(), modal.typed_input)
                    } else {
                        format!("Scale [{}] x{f:.2}", modal.axis.label())
                    };
                }
                TransformOpKind::Rotate => {
                    let d_angle = if has_typed_raw {
                        typed_val.unwrap_or(0.0).to_radians()
                    } else {
                        let c2 = project_world_to_screen(camera, cam_gtf, modal.centroid)
                            .unwrap_or(modal.start_cursor);
                        let cur_angle = (cursor.y - c2.y).atan2(cursor.x - c2.x);
                        cur_angle - modal.start_angle_rad
                    };
                    let rot_axis = match modal.axis {
                        AxisConstraint::Axis(dir) | AxisConstraint::PlanePerp(dir) => dir.unit(),
                        AxisConstraint::Free => -modal.view_normal,
                    };
                    rot_delta = Quat::from_axis_angle(rot_axis.normalize(), d_angle);
                    modal.readout = if has_typed_raw {
                        format!(
                            "Rotate [{}] {}° (Enter/LMB)",
                            modal.axis.label(),
                            modal.typed_input
                        )
                    } else {
                        format!(
                            "Rotate [{}] {:.1}°",
                            modal.axis.label(),
                            d_angle.to_degrees()
                        )
                    };
                }
            }

            apply_delta_to_baseline(
                &modal.baseline,
                modal.centroid,
                translation,
                rot_delta,
                scale_vec,
                &mut tool,
                &mut items,
                None,
                cam_fwd,
                alt_now,
            );
            tool.modal = Some(modal);
            redraw.write(RequestRedraw);
        }
        return;
    }

    // 1b. Handle active Bezier Handle Drag (with Vertex / Origin / Edge / Surface snap)
    if tool.handle_drag.is_some() {
        if !mouse_buttons.pressed(MouseButton::Left) {
            tool.snap_hover = None;
            if let Some(hd) = tool.handle_drag.take() {
                history.push_record(hd.pre_snapshot);
                cache_reset.0 = true;
                redraw.write(RequestRedraw);
            }
            return;
        }
        if let Some(hd) = tool.handle_drag.take() {
            let mut snap_world: Option<Vec3> = None;
            if tool.any_snap_enabled() {
                let items_ro = items.as_readonly();
                let snap = compute_scene_snap(
                    cursor,
                    ray,
                    camera,
                    cam_gtf,
                    cam_fwd,
                    tool.snap_masks,
                    grid_params,
                    tool.sketch_draft.as_ref(),
                    Some(&sketch_cache),
                    &[hd.point_idx],
                    tool.editing_entity(),
                    &items_ro,
                    &display,
                    hd.anchor,
                );
                if snap.kind != SnapKind::Plane {
                    tool.snap_hover = Some(snap);
                    snap_world = Some(snap.world_pos);
                } else {
                    tool.snap_hover = None;
                }
            } else {
                tool.snap_hover = None;
            }
            let hit = snap_world.unwrap_or_else(|| {
                ray_plane_intersection(ray.origin, *ray.direction, hd.anchor, -hd.view_normal)
                    .unwrap_or(hd.anchor)
            });
            let alt_free = alt_now
                || keys.pressed(KeyCode::ShiftLeft)
                || keys.pressed(KeyCode::ShiftRight);
            if let Some(ref mut sk) = tool.sketch_draft {
                let raw_world = sk.data.support.project_point(hit);
                let new_off = raw_world - hd.anchor;
                sk.data
                    .apply_handle_drag(hd.target, hd.point_idx, hd.is_out, new_off, alt_free);
                sk.data.sync_pinned_points(-hd.view_normal);
            }
            tool.handle_drag = Some(hd);
            redraw.write(RequestRedraw);
        }
        return;
    }

    // 1c. Handle active Knot Drag (NURBS interior knots + Split edge markers with Snap)
    if tool.knot_drag.is_some() {
        if !mouse_buttons.pressed(MouseButton::Left) {
            tool.snap_hover = None;
            if let Some(kd) = tool.knot_drag.take() {
                let pre_data = match &kd.pre_snapshot {
                    UndoRecord::Draft { sketch_draft, .. } => {
                        sketch_draft.as_ref().map(|s| &s.data)
                    }
                    UndoRecord::Full(snap) => snap.sketch_draft.as_ref().map(|s| &s.data),
                };
                if let Some(pre) = pre_data
                    && tool.sketch_draft.as_ref().is_some_and(|s| &s.data != pre)
                {
                    history.push_record(kd.pre_snapshot);
                }
                cache_reset.0 = true;
                redraw.write(RequestRedraw);
            }
            return;
        }
        if let Some(mut kd) = tool.knot_drag.take() {
            let mut snap_world: Option<Vec3> = None;
            if tool.any_snap_enabled() {
                let ignore_knot_pts: Vec<usize> = match kd.target {
                    DraggedKnotTarget::SplitMark { point_idx, .. } => vec![point_idx],
                    DraggedKnotTarget::NurbsKnot { .. } => Vec::new(),
                };
                let items_ro = items.as_readonly();
                let raw_snap = compute_scene_snap(
                    cursor,
                    ray,
                    camera,
                    cam_gtf,
                    cam_fwd,
                    tool.snap_masks,
                    grid_params,
                    tool.sketch_draft.as_ref(),
                    Some(&sketch_cache),
                    &ignore_knot_pts,
                    tool.editing_entity(),
                    &items_ro,
                    &display,
                    kd.anchor,
                );
                let eff_masks = effective_snap_masks_for_sketch(
                    tool.snap_masks,
                    tool.sketch_draft.as_ref(),
                );
                let snap = stabilize_snap_with_hysteresis(
                    raw_snap,
                    tool.snap_hover,
                    eff_masks,
                    cursor,
                    camera,
                    cam_gtf,
                );
                if snap.kind != SnapKind::Plane {
                    tool.snap_hover = Some(snap);
                    snap_world = Some(snap.world_pos);
                } else {
                    tool.snap_hover = None;
                }
            } else {
                tool.snap_hover = None;
            }
            let raw_hit = snap_world.unwrap_or_else(|| {
                tool.sketch_draft
                    .as_ref()
                    .and_then(|sk| sk.data.support.ray_intersect(ray.origin, *ray.direction))
                    .or_else(|| {
                        ray_plane_intersection(ray.origin, *ray.direction, kd.anchor, -kd.view_normal)
                    })
                    .unwrap_or(kd.anchor)
            });
            if let Some(ref mut sk) = tool.sketch_draft {
                let target_world = sk.data.support.project_point(raw_hit);
                match kd.target {
                    DraggedKnotTarget::SplitMark {
                        split_id,
                        point_idx,
                    } => {
                        sk.data.slide_split_mark(
                            split_id,
                            point_idx,
                            target_world,
                            -kd.view_normal,
                        );
                        sk.data.solve_constraints(&[point_idx]);
                        sk.data.sync_pinned_points(-kd.view_normal);
                    }
                    DraggedKnotTarget::NurbsKnot { seg_id, current_u } => {
                        if let Some(new_pt) =
                            sk.data
                                .pull_nurbs_knot_like_fit_point(seg_id, current_u, target_world)
                        {
                            kd.anchor = new_pt;
                        }
                        sk.data.solve_constraints(&[]);
                        sk.data.sync_pinned_points(-kd.view_normal);
                    }
                }
            }
            tool.knot_drag = Some(kd);
            redraw.write(RequestRedraw);
        }
        return;
    }

    // 1d. Handle active Distance Dimension Bar Drag (slide parallel bar up/down cleanly)
    if tool.dim_drag.is_some() {
        if !mouse_buttons.pressed(MouseButton::Left) {
            if let Some(dd) = tool.dim_drag.take() {
                let pre_data = match &dd.pre_snapshot {
                    UndoRecord::Draft { sketch_draft, .. } => {
                        sketch_draft.as_ref().map(|s| &s.data)
                    }
                    UndoRecord::Full(snap) => snap.sketch_draft.as_ref().map(|s| &s.data),
                };
                if let Some(pre) = pre_data
                    && tool.sketch_draft.as_ref().is_some_and(|s| &s.data != pre)
                {
                    history.push_record(dd.pre_snapshot);
                }
                redraw.write(RequestRedraw);
            }
            return;
        }
        if let Some(dd) = tool.dim_drag.take() {
            if let Some(hit) = ray_plane_intersection(
                ray.origin,
                *ray.direction,
                dd.base_mid,
                dd.plane_normal,
            ) && let Some(ref mut sk) = tool.sketch_draft
                && let Some(cn) = sk
                    .data
                    .constraints
                    .iter_mut()
                    .find(|c| c.id == dd.constraint_id)
            {
                let signed = (hit - dd.base_mid).dot(dd.offset_dir);
                cn.dim_offset = Some(signed.clamp(-1000.0, 1000.0));
                redraw.write(RequestRedraw);
            }
            tool.dim_drag = Some(dd);
        }
        return;
    }

    // 2. Handle active 3D Gizmo Drag
    if tool.gizmo_drag.is_some() {
        if !mouse_buttons.pressed(MouseButton::Left) {
            tool.snap_hover = None;
            if let Some(drag) = tool.gizmo_drag.take() {
                history.push_record(drag.pre_snapshot);
                cache_reset.0 = true;
                redraw.write(RequestRedraw);
            }
            return;
        }
        if let Some(drag) = tool.gizmo_drag.take() {
            let ignore_idx: Vec<usize> = match drag.baseline {
                ModalBaseline::SketchPoints { ref initial_points } => {
                    initial_points.iter().map(|(i, _)| *i).collect()
                }
                ModalBaseline::BezierHandle { point_idx, .. } => vec![point_idx],
                _ => Vec::new(),
            };
            let delta = match drag.axis.to_axis_dir() {
                Some(dir) => {
                    let u = dir.unit();
                    if tool.mode == BottomToolMode::Sketch && tool.any_snap_enabled() {
                        let raw_snap = compute_scene_snap(
                            cursor,
                            ray,
                            camera,
                            cam_gtf,
                            cam_fwd,
                            tool.snap_masks,
                            grid_params,
                            tool.sketch_draft.as_ref(),
                            Some(&sketch_cache),
                            &ignore_idx,
                            tool.editing_entity(),
                            &items.as_readonly(),
                            &display,
                            drag.gizmo_origin,
                        );
                        let eff_masks = effective_snap_masks_for_sketch(
                            tool.snap_masks,
                            tool.sketch_draft.as_ref(),
                        );
                        let snap = stabilize_snap_with_hysteresis(
                            raw_snap,
                            tool.snap_hover,
                            eff_masks,
                            cursor,
                            camera,
                            cam_gtf,
                        );
                        if matches!(
                            snap.kind,
                            SnapKind::Vertex
                                | SnapKind::MeshVertex
                                | SnapKind::Midpoint
                                | SnapKind::Intersect
                                | SnapKind::Grid
                                | SnapKind::Edge
                                | SnapKind::Axis(_)
                        ) {
                            tool.snap_hover = Some(snap);
                            u * (snap.world_pos - drag.gizmo_origin).dot(u)
                        } else {
                            tool.snap_hover = None;
                            let (_, t_now) =
                                closest_params_lines(ray.origin, *ray.direction, drag.gizmo_origin, u);
                            u * (t_now - drag.start_axis_param)
                        }
                    } else {
                        tool.snap_hover = None;
                        let (_, t_now) =
                            closest_params_lines(ray.origin, *ray.direction, drag.gizmo_origin, u);
                        u * (t_now - drag.start_axis_param)
                    }
                }
                None => {
                    // Center handle free drag: snap when Sketch & enabled, else move in support/view plane
                    if tool.mode == BottomToolMode::Sketch && tool.any_snap_enabled() {
                        let raw_snap = compute_scene_snap(
                            cursor,
                            ray,
                            camera,
                            cam_gtf,
                            cam_fwd,
                            tool.snap_masks,
                            grid_params,
                            tool.sketch_draft.as_ref(),
                            Some(&sketch_cache),
                            &ignore_idx,
                            tool.editing_entity(),
                            &items.as_readonly(),
                            &display,
                            drag.gizmo_origin,
                        );
                        let eff_masks = effective_snap_masks_for_sketch(
                            tool.snap_masks,
                            tool.sketch_draft.as_ref(),
                        );
                        let snap = stabilize_snap_with_hysteresis(
                            raw_snap,
                            tool.snap_hover,
                            eff_masks,
                            cursor,
                            camera,
                            cam_gtf,
                        );
                        tool.snap_hover = Some(snap);
                        snap.world_pos - drag.gizmo_origin
                    } else {
                        tool.snap_hover = None;
                        let hit = ray_plane_intersection(
                            ray.origin,
                            *ray.direction,
                            drag.gizmo_origin,
                            -drag.view_normal,
                        )
                        .unwrap_or(drag.start_plane_hit);
                        hit - drag.start_plane_hit
                    }
                }
            };

            apply_delta_to_baseline(
                &drag.baseline,
                drag.gizmo_origin,
                delta,
                Quat::IDENTITY,
                Vec3::ONE,
                &mut tool,
                &mut items,
                None,
                cam_fwd,
                alt_now,
            );
            tool.gizmo_drag = Some(drag);
            redraw.write(RequestRedraw);
        }
        return;
    }

    // 3. Handle active Box Select marquee drag
    if tool.box_select.is_some() {
        if mouse_buttons.pressed(MouseButton::Left) {
            if let Some(ref mut bs) = tool.box_select {
                if bs.current.distance(cursor) > 0.5 {
                    bs.current = cursor;
                    redraw.write(RequestRedraw);
                }
            }
            return;
        }
        if let Some(bs) = tool.box_select.take() {
            if bs.is_active_drag() {
                let rect = bs.rect();
                if tool.mode == BottomToolMode::Sketch
                    && let Some(ref mut sk) = tool.sketch_draft
                {
                    if !bs.additive {
                        sk.clear_selection();
                    }
                    for (idx, p) in sk.data.points.iter().enumerate() {
                        if let Some(sp) =
                            project_world_to_screen(camera, cam_gtf, Vec3::from_array(*p))
                            && rect.contains(sp)
                            && !sk.selected_points.contains(&idx)
                        {
                            sk.selected_points.push(idx);
                            sk.last_active_point = Some(idx);
                        }
                    }
                    if !sk.selected_points.is_empty() {
                        sk.selected_anchors = sk
                            .selected_points
                            .iter()
                            .map(|&i| ConstraintAnchor::Point(i))
                            .collect();
                        sk.selection_focus = SketchSelectionFocus::Points;
                    }
                } else {
                    for (_, mut obj, tf, topo, _, _, _, _, _) in items.iter_mut() {
                        if !obj.visible || !obj.selectable {
                            continue;
                        }
                        let m = tf.to_matrix();
                        let center_in = project_world_to_screen(
                            camera,
                            cam_gtf,
                            m.transform_point3(topo.bounds_center),
                        )
                        .is_some_and(|sp| rect.contains(sp));
                        let vert_in = !center_in
                            && topo.vertices.iter().any(|(vp, _)| {
                                project_world_to_screen(camera, cam_gtf, m.transform_point3(*vp))
                                    .is_some_and(|sp| rect.contains(sp))
                            });
                        if center_in || vert_in {
                            obj.selected = true;
                        } else if !bs.additive {
                            obj.selected = false;
                        }
                    }
                }
            } else if !bs.additive {
                if tool.mode == BottomToolMode::Sketch
                    && let Some(ref mut sk) = tool.sketch_draft
                {
                    sk.clear_selection();
                } else if tool.mode == BottomToolMode::Select {
                    for (_, mut obj, _, _, _, _, _, _, _) in items.iter_mut() {
                        obj.selected = false;
                    }
                }
            }
            redraw.write(RequestRedraw);
        }
        return;
    }

    if gate.pointer_over_ui
        || gate.is_dragging_view_cube
        || gate.context_menu_open
        || drag_session.kind.is_some()
    {
        return;
    }

    // Update live hover snap (for Sketch Draw or Eyedropper picking) & 3D Gizmo hover
    let need_snap = (tool.mode == BottomToolMode::Sketch
        && tool
            .sketch_draft
            .as_ref()
            .is_some_and(|s| s.subtool == SketchSubtool::Draw || s.eyedropper_active))
        || (tool.mode == BottomToolMode::Plane
            && tool
                .plane_draft
                .as_ref()
                .is_some_and(|p| p.eyedropper_active));

    let mut next_snap = if need_snap {
        let fallback_origin = tool
            .sketch_draft
            .as_ref()
            .and_then(|s| s.active_draw_anchor())
            .unwrap_or(cam_state.pivot);
        let snap = compute_scene_snap(
            cursor,
            ray,
            camera,
            cam_gtf,
            cam_fwd,
            tool.snap_masks,
            grid_params,
            tool.sketch_draft.as_ref(),
            Some(&sketch_cache),
            &[],
            tool.editing_entity(),
            &items.as_readonly(),
            &display,
            fallback_origin,
        );
        let eff_masks = effective_snap_masks_for_sketch(
            tool.snap_masks,
            tool.sketch_draft.as_ref(),
        );
        Some(stabilize_snap_with_hysteresis(
            snap,
            tool.snap_hover,
            eff_masks,
            cursor,
            camera,
            cam_gtf,
        ))
    } else {
        None
    };

    // Refine live snap with Free 3D dynamic triad plane (through last point),
    // X/Y/Z axis lock, subtle auto-ortho inference, direct numeric typing, and Fillet/Chamfer corner hover.
    if tool.mode == BottomToolMode::Sketch
        && let Some(ref mut sk) = tool.sketch_draft
    {
        sk.draw_ortho_inferred = None;
        sk.hovered_corner = None;
        sk.hovered_split_cut = None;
        sk.live_auto_constraint = None;
        if sk.subtool == SketchSubtool::Draw && !sk.eyedropper_active {
            if matches!(sk.draw_tool, DrawToolKind::Fillet | DrawToolKind::Chamfer) {
                sk.hovered_corner = pick_hovered_sketch_corner(sk, cursor, camera, cam_gtf);
            } else if sk.draw_tool == DrawToolKind::Split {
                sk.hovered_split_cut =
                    pick_hovered_split_cut(sk, cursor, camera, cam_gtf, -cam_fwd);
            } else if let Some(ref mut snap) = next_snap {
                let (plane_o, plane_u, plane_v, plane_n) = sk.effective_draw_plane();
                let on_plane = sk.data.support.frame().is_some();

                // Free 3D plane-through-last-point intersection when not snapped to geometry
                if !on_plane
                    && snap.kind == SnapKind::Plane
                    && ray.direction.dot(plane_n).abs() >= 0.08
                    && let Some(hit) = ray_plane_intersection(ray.origin, *ray.direction, plane_o, plane_n)
                {
                    let delta = hit - plane_o;
                    let clamped = if delta.length() > 500.0 {
                        plane_o + delta.normalize() * 500.0
                    } else {
                        hit
                    };
                    snap.world_pos = clamped;
                    snap.screen_pos =
                        project_world_to_screen(camera, cam_gtf, clamped).unwrap_or(cursor);
                }

                if sk.auto_constraints {
                    if snap.is_origin {
                        sk.live_auto_constraint = Some(AutoConstraintHint::CoincidentOrigin);
                    } else if snap.kind == SnapKind::Intersect {
                        sk.live_auto_constraint = Some(AutoConstraintHint::Intersection);
                    } else if snap.kind == SnapKind::Midpoint {
                        sk.live_auto_constraint = Some(AutoConstraintHint::Midpoint);
                    } else if snap.kind == SnapKind::Edge {
                        sk.live_auto_constraint = Some(AutoConstraintHint::PointOnEdge);
                    } else if snap.kind == SnapKind::Vertex {
                        let on_existing = sk
                            .data
                            .points
                            .iter()
                            .any(|arr| Vec3::from_array(*arr).distance_squared(snap.world_pos) < 1e-5);
                        if on_existing {
                            sk.live_auto_constraint = Some(AutoConstraintHint::CoincidentPoint);
                        }
                    }
                }

                if let Some(anchor) = sk.active_draw_anchor() {
                    // Explicit X / Y / Z single-axis lock (uses local U/V axes when attached to a Datum Plane!)
                    if let Some(ax) = sk.draw_axis_lock {
                        let u = sk.axis_dir_vector(ax);
                        let wp = if matches!(
                            snap.kind,
                            SnapKind::Vertex
                                | SnapKind::MeshVertex
                                | SnapKind::Midpoint
                                | SnapKind::Intersect
                                | SnapKind::Edge
                                | SnapKind::Surface
                        ) {
                            anchor + u * (snap.world_pos - anchor).dot(u)
                        } else if on_plane && ax != AxisDir::Z {
                            let hit = ray_plane_intersection(ray.origin, *ray.direction, plane_o, plane_n)
                                .unwrap_or(snap.world_pos);
                            anchor + u * (hit - anchor).dot(u).clamp(-500.0, 500.0)
                        } else {
                            let (_, t_ax) =
                                closest_params_lines(ray.origin, *ray.direction, anchor, u);
                            anchor + u * t_ax.clamp(-500.0, 500.0)
                        };
                        snap.world_pos = wp;
                        snap.screen_pos =
                            project_world_to_screen(camera, cam_gtf, wp).unwrap_or(cursor);
                        snap.kind = SnapKind::Axis(ax);
                        snap.source_pos = Some(anchor);
                        if sk.auto_constraints {
                            let u_ax = if on_plane {
                                AxisDir::X
                            } else {
                                sk.free_3d_plane.u_axis_dir()
                            };
                            let v_ax = if on_plane {
                                AxisDir::Y
                            } else {
                                sk.free_3d_plane.v_axis_dir()
                            };
                            if ax == u_ax {
                                sk.live_auto_constraint = Some(AutoConstraintHint::Horizontal);
                            } else if ax == v_ax {
                                sk.live_auto_constraint = Some(AutoConstraintHint::Vertical);
                            }
                        }
                    } else if matches!(snap.kind, SnapKind::Plane | SnapKind::Grid | SnapKind::Axis(_)) {
                        // FreeCAD-style Auto-Constraints & Auto-Ortho along plane local U/V and Perpendicular (works in Datum AND Free 3D!)
                        let d = snap.world_pos - anchor;
                        let len = d.length();
                        let soft_snap = snap.kind == SnapKind::Plane;
                        if len > 0.02 {
                            let du = d.dot(plane_u);
                            let dv = d.dot(plane_v);
                            let ortho_cos = if sk.auto_constraints {
                                0.9980 // ~3.6°
                            } else {
                                0.9985 // ~3.1°
                            };
                            if (du / len).abs() >= ortho_cos {
                                if soft_snap {
                                    let wp = anchor + plane_u * du;
                                    snap.world_pos = wp;
                                    snap.screen_pos =
                                        project_world_to_screen(camera, cam_gtf, wp).unwrap_or(cursor);
                                    snap.source_pos = Some(anchor);
                                }
                                sk.draw_ortho_inferred = Some(if !on_plane {
                                    sk.free_3d_plane.u_axis_dir()
                                } else {
                                    AxisDir::X
                                });
                                if sk.auto_constraints && !snap.is_origin {
                                    sk.live_auto_constraint = Some(AutoConstraintHint::Horizontal);
                                }
                            } else if (dv / len).abs() >= ortho_cos {
                                if soft_snap {
                                    let wp = anchor + plane_v * dv;
                                    snap.world_pos = wp;
                                    snap.screen_pos =
                                        project_world_to_screen(camera, cam_gtf, wp).unwrap_or(cursor);
                                    snap.source_pos = Some(anchor);
                                }
                                sk.draw_ortho_inferred = Some(if !on_plane {
                                    sk.free_3d_plane.v_axis_dir()
                                } else {
                                    AxisDir::Y
                                });
                                if sk.auto_constraints && !snap.is_origin {
                                    sk.live_auto_constraint = Some(AutoConstraintHint::Vertical);
                                }
                            } else if sk.auto_constraints
                                && sk.draw_tool == DrawToolKind::Polyline
                                && let Some((_, _, p_prev, p_cur)) = sk.active_polyline_prev_segment()
                                && let Some(prev_dir) = (p_cur - p_prev).try_normalize()
                            {
                                let cur_dir = d / len;
                                if cur_dir.dot(prev_dir).abs() <= 0.055 {
                                    let perp_dir = plane_n.cross(prev_dir).normalize_or_zero();
                                    if perp_dir.length_squared() > 0.5 {
                                        if soft_snap {
                                            let proj_len = d.dot(perp_dir);
                                            let wp = anchor + perp_dir * proj_len;
                                            snap.world_pos = wp;
                                            snap.screen_pos =
                                                project_world_to_screen(camera, cam_gtf, wp)
                                                    .unwrap_or(cursor);
                                            snap.source_pos = Some(anchor);
                                        }
                                        sk.live_auto_constraint =
                                            Some(AutoConstraintHint::Perpendicular);
                                    }
                                }
                            }
                        }
                    }

                    // Direct keyboard numeric override (Length or Length,Angle)
                    if let Some((num_len, ang_opt)) = sk.parse_draw_numeric_input() {
                        let dir = if let Some(ang_deg) = ang_opt {
                            let rad = ang_deg.to_radians();
                            (plane_u * rad.cos() + plane_v * rad.sin())
                                .try_normalize()
                                .unwrap_or(plane_u)
                        } else {
                            (snap.world_pos - anchor)
                                .try_normalize()
                                .unwrap_or_else(|| {
                                    sk.draw_axis_lock
                                        .map(|a| sk.axis_dir_vector(a))
                                        .unwrap_or(plane_u)
                                })
                        };
                        let wp = anchor + dir * num_len;
                        snap.world_pos = wp;
                        snap.screen_pos =
                            project_world_to_screen(camera, cam_gtf, wp).unwrap_or(cursor);
                    }
                }
            }
        }
    }

    let gizmo_origin_opt = (!gate.suppress_object_gizmo)
        .then(|| active_gizmo_origin(&tool, &items.as_readonly()))
        .flatten();
    let next_gizmo_hover = gizmo_origin_opt.and_then(|origin| {
        let px_w = world_per_pixel_at(
            origin,
            cam_pos,
            cam_fwd,
            cam_state.orthographic,
            cam_state.distance,
            win_h,
        );
        pick_gizmo_axis(cursor, origin, (px_w * 72.0).max(1e-4), camera, cam_gtf)
    });

    let hovered_bezier_handle = (tool.mode == BottomToolMode::Sketch)
        .then(|| {
            tool.sketch_draft.as_ref().and_then(|sk| {
                (sk.subtool == SketchSubtool::Select)
                    .then(|| hit_test_visible_bezier_handle(sk, cursor, camera, cam_gtf))
                    .flatten()
            })
        })
        .flatten();
    let hovered_knot = (tool.mode == BottomToolMode::Sketch && hovered_bezier_handle.is_none())
        .then(|| {
            tool.sketch_draft.as_ref().and_then(|sk| {
                (sk.subtool == SketchSubtool::Select)
                    .then(|| hit_test_visible_knot(sk, cursor, camera, cam_gtf, -cam_fwd, Some(&sketch_cache)))
                    .flatten()
            })
        })
        .flatten();
    tool.pointer_on_bezier_handle = hovered_bezier_handle.is_some() || hovered_knot.is_some();

    if next_gizmo_hover != tool.gizmo_hover {
        tool.gizmo_hover = next_gizmo_hover;
        redraw.write(RequestRedraw);
    }
    tool.snap_hover = next_snap;

    // 4. Fresh Left Click Handling (or keyboard Enter commit for direct numeric sketch input)
    let alt = keys.pressed(KeyCode::AltLeft) || keys.pressed(KeyCode::AltRight);
    let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
    if let Some(ref mut sk) = tool.sketch_draft {
        let preview = if let Some(DrawShapeStage::CircleRadius2 {
            center,
            p1,
            plane_normal,
        }) = sk.draw_shape_stage
        {
            Some(resolve_circle_p2_point(
                sk,
                center,
                p1,
                plane_normal,
                Some(ray),
                next_snap.as_ref(),
                shift,
            ))
        } else {
            None
        };
        sk.live_circle_p2_preview = preview;
    }
    let numeric_commit = tool
        .sketch_draft
        .as_mut()
        .map(|sk| std::mem::take(&mut sk.pending_numeric_commit))
        .unwrap_or(false);
    if !mouse_buttons.just_pressed(MouseButton::Left) && !numeric_commit {
        return;
    }
    tool.inline_constraint_edit = None;

    let gizmo_is_on_selected_handle = tool.mode == BottomToolMode::Sketch
        && tool.sketch_draft.as_ref().is_some_and(|sk| {
            sk.selection_focus == SketchSelectionFocus::Handle && sk.selected_handle.is_some()
        });
    let gizmo_axis_takes_priority = next_gizmo_hover.is_some_and(|axis| {
        gizmo_is_on_selected_handle
            && (axis != GizmoAxis::Center
                || hovered_bezier_handle.is_some_and(|(t, pi, io, _)| {
                    tool.sketch_draft
                        .as_ref()
                        .and_then(|sk| sk.selected_handle)
                        .is_some_and(|sh| sh.target == t && sh.point_idx == pi && sh.is_out == io)
                }))
    });

    if !numeric_commit
        && !gizmo_axis_takes_priority
        && let Some((target, point_idx, is_out, anchor)) = hovered_bezier_handle
    {
        let items_ro = items.as_readonly();
        let pre_snapshot = capture_draft_undo_record(&tool, &items_ro);
        if let Some(ref mut sk) = tool.sketch_draft {
            sk.select_handle(target, point_idx, is_out);
            if alt {
                if let HandleTarget::Segment(sid) = target {
                    sk.data
                        .set_segment_point_handle_mode(sid, point_idx, BezierHandleMode::Free);
                }
            }
        }
        tool.handle_drag = Some(HandleDragState {
            target,
            point_idx,
            is_out,
            anchor,
            view_normal: cam_fwd,
            pre_snapshot,
        });
        redraw.write(RequestRedraw);
        return;
    }

    if !numeric_commit
        && !alt
        && next_gizmo_hover.is_none_or(|a| a == GizmoAxis::Center)
        && let Some((knot_target, knot_anchor)) = hovered_knot
    {
        let items_ro = items.as_readonly();
        let pre_snapshot = capture_draft_undo_record(&tool, &items_ro);
        if let DraggedKnotTarget::SplitMark { point_idx, .. } = knot_target
            && let Some(ref mut sk) = tool.sketch_draft
        {
            sk.select_split_vertex(point_idx);
        }
        tool.knot_drag = Some(KnotDragState {
            target: knot_target,
            anchor: knot_anchor,
            view_normal: cam_fwd,
            pre_snapshot,
        });
        redraw.write(RequestRedraw);
        return;
    }

    if alt && !numeric_commit {
        return;
    }

    // 4a. Sketch Eyedropper -> attach sketch onto clicked Datum Plane or Surface!
    if tool.mode == BottomToolMode::Sketch
        && tool
            .sketch_draft
            .as_ref()
            .is_some_and(|s| s.eyedropper_active)
    {
        if let Some((support_picked, label)) =
            pick_plane_or_surface_support(ray, &items.as_readonly())
        {
            let items_ro = items.as_readonly();
            history.push_record(capture_draft_undo_record(&tool, &items_ro));
            let mut align_frame_picked: Option<(Vec3, Vec3, Vec3, Vec3)> = None;
            if let Some(ref mut sk) = tool.sketch_draft {
                sk.data.support = support_picked;
                sk.data.project_all_points();
                sk.eyedropper_active = false;
                align_frame_picked = sk.data.support.frame();
            }
            if let Some(frame) = align_frame_picked {
                tool.pending_align_to_plane = Some(frame);
            }
            tool.push_toast(format!("Stuck sketch to {label} · View Aligned"), ShredderAccent::Green);
            redraw.write(RequestRedraw);
        } else {
            tool.push_toast("Click a Datum Plane or Surface", ShredderAccent::Blue);
        }
        return;
    }

    // 4b. Plane Eyedropper -> pick Point / Edge / Face reference into DatumPlane!
    if tool.mode == BottomToolMode::Plane
        && tool
            .plane_draft
            .as_ref()
            .is_some_and(|p| p.eyedropper_active)
    {
        if let Some(picked_ref) =
            pick_plane_reference(cursor, ray, camera, cam_gtf, &items.as_readonly(), &display)
        {
            if let Some(ref mut pl) = tool.plane_draft {
                if pl.data.references.len() >= 3 {
                    pl.data.references.remove(0);
                }
                let kind_lbl = picked_ref.kind_badge();
                pl.data.references.push(picked_ref);
                pl.eyedropper_active = false;
                let auto_name = pl.data.resolved_mode().label().to_owned();
                tool.push_toast(
                    format!("Added {kind_lbl} reference -> {auto_name}"),
                    ShredderAccent::Green,
                );
            }
            redraw.write(RequestRedraw);
        }
        return;
    }

    // 4c. Start 3D Gizmo Axis Drag if clicked on a visible gizmo axis
    // (Skip X/Y/Z axis arrow hijack if user is directly clicking an unselected Sketch vertex in Select mode.)
    let direct_unselected_vert_hit = tool.mode == BottomToolMode::Sketch
        && tool.sketch_draft.as_ref().is_some_and(|sk| {
            sk.subtool == SketchSubtool::Select
                && sk.data.points.iter().enumerate().any(|(idx, arr)| {
                    !sk.selected_points.contains(&idx)
                        && project_world_to_screen(camera, cam_gtf, Vec3::from_array(*arr))
                            .is_some_and(|sp| sp.distance(cursor) <= 10.0)
                })
        });
    if !numeric_commit
        && let (Some(axis), Some(origin)) = (next_gizmo_hover, gizmo_origin_opt)
        && (!direct_unselected_vert_hit || axis == GizmoAxis::Center)
        && let Some((centroid, baseline)) =
            compute_active_transform_baseline(&tool, &items.as_readonly())
    {
        let items_ro = items.as_readonly();
        let pre_snapshot = if matches!(
            baseline,
            ModalBaseline::SketchPoints { .. } | ModalBaseline::BezierHandle { .. }
        ) {
            capture_draft_undo_record(&tool, &items_ro)
        } else {
            UndoRecord::Full(capture_scene_snapshot_from_query(&items_ro, &tool))
        };
        let start_axis_param = axis
            .to_axis_dir()
            .map(|d| closest_params_lines(ray.origin, *ray.direction, origin, d.unit()).1)
            .unwrap_or(0.0);
        let start_plane_hit =
            ray_plane_intersection(ray.origin, *ray.direction, origin, -cam_fwd).unwrap_or(origin);
        tool.gizmo_drag = Some(GizmoDragState {
            axis,
            gizmo_origin: centroid,
            view_normal: cam_fwd,
            start_axis_param,
            start_plane_hit,
            baseline,
            pre_snapshot,
        });
        redraw.write(RequestRedraw);
        return;
    }

    // 4d. Active Sketch Drawing or Vertex / Curve Selection / Handle Drag / Box Select
    if tool.mode == BottomToolMode::Sketch {
        let subtool = tool
            .sketch_draft
            .as_ref()
            .map(|s| s.subtool)
            .unwrap_or(SketchSubtool::Draw);
        match subtool {
            SketchSubtool::Draw => {
                let draw_tool = tool
                    .sketch_draft
                    .as_ref()
                    .map(|s| s.draw_tool)
                    .unwrap_or(DrawToolKind::Polyline);
                match draw_tool {
                    DrawToolKind::Points => {
                        let items_ro = items.as_readonly();
                        let undo_rec = capture_draft_undo_record(&tool, &items_ro);
                        let hit_pos = next_snap.map(|s| s.world_pos).unwrap_or(cam_state.pivot);
                        let px_w = world_per_pixel_at(
                            hit_pos,
                            cam_pos,
                            cam_fwd,
                            cam_state.orthographic,
                            cam_state.distance,
                            win_h,
                        );
                        history.push_record(undo_rec);
                        if let Some(ref mut sk) = tool.sketch_draft {
                            let auto_hint = sk.auto_constraints.then_some(sk.live_auto_constraint).flatten();
                            let fallback_n = sk
                                .data
                                .support
                                .frame()
                                .map(|(_, _, _, n)| n)
                                .unwrap_or(-cam_fwd);
                            sk.active_draw_group = None;
                            let idx = sk.data.add_point(hit_pos);
                            apply_draw_snap_auto_constraints(
                                sk,
                                idx,
                                next_snap,
                                auto_hint,
                                false,
                                None,
                                None,
                                fallback_n,
                                px_w,
                                grid_params,
                            );
                            sk.selected_points = vec![idx];
                            sk.selected_anchors = vec![ConstraintAnchor::Point(idx)];
                            sk.selected_edge_targets.clear();
                            sk.selected_group_ids.clear();
                            sk.selected_chain_ids.clear();
                            sk.selected_split_pieces.clear();
                            sk.selected_external_blends.clear();
                            sk.selected_handle = None;
                            sk.last_active_point = Some(idx);
                            sk.selection_focus = SketchSelectionFocus::Points;
                            sk.live_auto_constraint = None;
                        }
                    }
                    DrawToolKind::Polyline => {
                        let items_ro = items.as_readonly();
                        let undo_rec = capture_draft_undo_record(&tool, &items_ro);
                        let hit_pos = next_snap.map(|s| s.world_pos).unwrap_or(cam_state.pivot);
                        let px_w = world_per_pixel_at(
                            hit_pos,
                            cam_pos,
                            cam_fwd,
                            cam_state.orthographic,
                            cam_state.distance,
                            win_h,
                        );
                        history.push_record(undo_rec);
                        if let Some(ref mut sk) = tool.sketch_draft {
                            let prev_seg_info = sk.active_polyline_prev_segment();
                            let prev_end_idx = sk.active_draw_group.and_then(|gid| {
                                sk.data
                                    .segments
                                    .iter()
                                    .find(|s| s.id == gid)
                                    .and_then(|s| s.point_indices.last().copied())
                            });
                            let auto_hint = sk.auto_constraints.then_some(sk.live_auto_constraint).flatten();
                            let fallback_n = sk
                                .data
                                .support
                                .frame()
                                .map(|(_, _, _, n)| n)
                                .unwrap_or(-cam_fwd);
                            let idx = sk.data.add_point(hit_pos);
                            // Draw places vertices into a Point Group in Polyline mode by default!
                            let appended = sk.active_draw_group.is_some_and(|gid| {
                                sk.data.insert_open_point_into_segment(gid, idx, None)
                            });
                            if !appended {
                                let new_gid = sk
                                    .data
                                    .group_points(&[idx], Some(CurvePrimitiveKind::Polyline));
                                sk.active_draw_group = new_gid;
                            }
                            apply_draw_snap_auto_constraints(
                                sk,
                                idx,
                                next_snap,
                                auto_hint,
                                appended,
                                prev_end_idx,
                                prev_seg_info,
                                fallback_n,
                                px_w,
                                grid_params,
                            );
                            sk.selected_points = vec![idx];
                            sk.selected_anchors = vec![ConstraintAnchor::Point(idx)];
                            sk.selected_edge_targets.clear();
                            sk.selected_group_ids.clear();
                            sk.selected_chain_ids.clear();
                            sk.selected_split_pieces.clear();
                            sk.selected_external_blends.clear();
                            sk.selected_handle = None;
                            sk.last_active_point = Some(idx);
                            sk.selection_focus = SketchSelectionFocus::Points;
                            sk.draw_numeric_buf.clear();
                            sk.draw_axis_lock = None;
                            sk.draw_ortho_inferred = None;
                            sk.live_auto_constraint = None;
                        }
                    }
                    DrawToolKind::TangentArc => {
                        let stage = tool.sketch_draft.as_ref().and_then(|s| s.draw_shape_stage);
                        match stage {
                            None => {
                                // If continuing directly off an active polyline, sweep a smooth G1 Tangent Arc!
                                if let Some((start_idx, start_pos, tan)) = tool
                                    .sketch_draft
                                    .as_ref()
                                    .and_then(|sk| sk.active_draw_tangent())
                                {
                                    let end_pos =
                                        next_snap.map(|s| s.world_pos).unwrap_or(cam_state.pivot);
                                    if let Some((mid, rad)) = SketchData::compute_tangent_arc_midpoint(
                                        start_pos, tan, end_pos,
                                    ) {
                                        let items_ro = items.as_readonly();
                                        let undo_rec = capture_draft_undo_record(&tool, &items_ro);
                                        history.push_record(undo_rec);
                                        let mut arc_toast: Option<String> = None;
                                        if let Some(ref mut sk) = tool.sketch_draft {
                                            let pn =
                                                resolve_draw_stage_plane_normal(sk, &cam_state, cam_fwd);
                                            if let Some((aid, end_idx)) = sk.data.create_three_point_arc(
                                                start_pos,
                                                Some(start_idx),
                                                mid,
                                                end_pos,
                                                pn,
                                            ) {
                                                sk.active_draw_group = None;
                                                sk.select_group(aid, false);
                                                sk.last_active_point = Some(end_idx);
                                                sk.draw_numeric_buf.clear();
                                                sk.draw_axis_lock = None;
                                                if rad.is_finite() {
                                                    arc_toast = Some(format!("Tangent Arc (R = {:.3})", rad));
                                                }
                                            }
                                        }
                                        if let Some(msg) = arc_toast {
                                            tool.push_toast(msg, ShredderAccent::Green);
                                        }
                                    }
                                } else {
                                    let hit_pos =
                                        next_snap.map(|s| s.world_pos).unwrap_or(cam_state.pivot);
                                    if let Some(ref mut sk) = tool.sketch_draft {
                                        let start = sk.data.support.project_point(hit_pos);
                                        let pn =
                                            resolve_draw_stage_plane_normal(sk, &cam_state, cam_fwd);
                                        sk.draw_shape_stage = Some(DrawShapeStage::Arc3PtEnd {
                                            start,
                                            start_idx: None,
                                            plane_normal: pn,
                                        });
                                        sk.draw_numeric_buf.clear();
                                        sk.draw_axis_lock = None;
                                    }
                                }
                            }
                            Some(DrawShapeStage::TangentArcEnd {
                                start,
                                start_idx,
                                tangent,
                                plane_normal,
                            }) => {
                                let end_pos =
                                    next_snap.map(|s| s.world_pos).unwrap_or(cam_state.pivot);
                                if let Some((mid, rad)) =
                                    SketchData::compute_tangent_arc_midpoint(start, tangent, end_pos)
                                {
                                    let items_ro = items.as_readonly();
                                    let undo_rec = capture_draft_undo_record(&tool, &items_ro);
                                    history.push_record(undo_rec);
                                    let mut arc_toast: Option<String> = None;
                                    if let Some(ref mut sk) = tool.sketch_draft {
                                        if let Some((aid, end_idx)) = sk.data.create_three_point_arc(
                                            start,
                                            start_idx,
                                            mid,
                                            end_pos,
                                            plane_normal,
                                        ) {
                                            sk.draw_shape_stage = None;
                                            sk.active_draw_group = None;
                                            sk.select_group(aid, false);
                                            sk.last_active_point = Some(end_idx);
                                            sk.draw_numeric_buf.clear();
                                            sk.draw_axis_lock = None;
                                            if rad.is_finite() {
                                                arc_toast = Some(format!("Tangent Arc (R = {:.3})", rad));
                                            }
                                        }
                                    }
                                    if let Some(msg) = arc_toast {
                                        tool.push_toast(msg, ShredderAccent::Green);
                                    }
                                }
                            }
                            Some(DrawShapeStage::Arc3PtEnd {
                                start,
                                start_idx,
                                plane_normal,
                            }) => {
                                let end =
                                    next_snap.map(|s| s.world_pos).unwrap_or(cam_state.pivot);
                                if end.distance(start) >= 1e-4 {
                                    if let Some(ref mut sk) = tool.sketch_draft {
                                        sk.draw_shape_stage = Some(DrawShapeStage::Arc3PtBulge {
                                            start,
                                            start_idx,
                                            end,
                                            plane_normal,
                                        });
                                        sk.draw_numeric_buf.clear();
                                        sk.draw_axis_lock = None;
                                    }
                                } else {
                                    tool.push_toast(
                                        "Pick arc end away from start",
                                        ShredderAccent::Blue,
                                    );
                                }
                            }
                            Some(DrawShapeStage::Arc3PtBulge {
                                start,
                                start_idx,
                                end,
                                plane_normal,
                            }) => {
                                let mid =
                                    next_snap.map(|s| s.world_pos).unwrap_or(cam_state.pivot);
                                let items_ro = items.as_readonly();
                                let undo_rec = capture_draft_undo_record(&tool, &items_ro);
                                history.push_record(undo_rec);
                                if let Some(ref mut sk) = tool.sketch_draft {
                                    let eff_n = (mid - start)
                                        .cross(end - start)
                                        .try_normalize()
                                        .unwrap_or(plane_normal);
                                    if let Some((aid, end_idx)) = sk.data.create_three_point_arc(
                                        start,
                                        start_idx,
                                        mid,
                                        end,
                                        eff_n,
                                    ) {
                                        sk.draw_shape_stage = None;
                                        sk.select_group(aid, false);
                                        sk.last_active_point = Some(end_idx);
                                        sk.draw_numeric_buf.clear();
                                        sk.draw_axis_lock = None;
                                    }
                                }
                            }
                            _ => {
                                if let Some(ref mut sk) = tool.sketch_draft {
                                    sk.draw_shape_stage = None;
                                }
                            }
                        }
                    }
                    DrawToolKind::CircleEllipse => {
                        let stage = tool.sketch_draft.as_ref().and_then(|s| s.draw_shape_stage);
                        match stage {
                            None => {
                                // Click 1: Midpoint / Center (starting point, anywhere in 3D or on Datum Plane)
                                let hit_pos = next_snap.map(|s| s.world_pos).unwrap_or(cam_state.pivot);
                                if let Some(ref mut sk) = tool.sketch_draft {
                                    let center = sk.data.support.project_point(hit_pos);
                                    let pn = resolve_draw_stage_plane_normal(sk, &cam_state, cam_fwd);
                                    sk.draw_shape_stage = Some(DrawShapeStage::CircleRadius1 {
                                        center,
                                        plane_normal: pn,
                                    });
                                    sk.live_circle_p2_preview = None;
                                    sk.draw_numeric_buf.clear();
                                    sk.draw_axis_lock = None;
                                }
                            }
                            Some(DrawShapeStage::CircleRadius1 {
                                center,
                                plane_normal,
                            }) => {
                                // Click 2: Point 1 (P1) on perimeter defining Radius 1 (`center -> p1`)
                                let (p1_opt, typed_pair) = tool
                                    .sketch_draft
                                    .as_ref()
                                    .map(|sk| {
                                        let pt = resolve_draw_stage_point(
                                            sk,
                                            center,
                                            plane_normal,
                                            ray,
                                            next_snap.as_ref(),
                                        );
                                        (Some(pt), sk.parse_draw_numeric_input())
                                    })
                                    .unwrap_or((None, None));
                                if let Some(p1) = p1_opt {
                                    if p1.distance(center) >= 1e-4 {
                                        // Direct `R1, R2` typed entry commits immediately!
                                        if let Some((_, Some(r2_val))) = typed_pair
                                            && r2_val.abs() >= 1e-4
                                        {
                                            let items_ro = items.as_readonly();
                                            let undo_rec = capture_draft_undo_record(&tool, &items_ro);
                                            history.push_record(undo_rec);
                                            let mut created_toast: Option<(String, ShredderAccent)> = None;
                                            if let Some(ref mut sk) = tool.sketch_draft {
                                                let u = (p1 - center).normalize();
                                                let v = plane_normal.cross(u).try_normalize().unwrap_or_else(|| {
                                                    let alt = if u.y.abs() < 0.9 { Vec3::Y } else { Vec3::X };
                                                    alt.cross(u).normalize()
                                                });
                                                let p2 = center + v * r2_val.abs();
                                                if let Some((gid, pts_arr)) = sk
                                                    .data
                                                    .create_radius_pair_circle_ellipse(
                                                        center,
                                                        p1,
                                                        p2,
                                                        plane_normal,
                                                    )
                                                {
                                                    let r1 = p1.distance(center);
                                                    let is_c = (r1 - r2_val.abs()).abs() <= 1e-3 * r1.max(r2_val.abs()).max(1.0);
                                                    created_toast = Some((
                                                        if is_c {
                                                            format!("Created Circle (R {:.2})", r1)
                                                        } else {
                                                            format!("Created Ellipse (R1 {:.2} · R2 {:.2})", r1, r2_val.abs())
                                                        },
                                                        ShredderAccent::Green,
                                                    ));
                                                    sk.draw_shape_stage = None;
                                                    sk.live_circle_p2_preview = None;
                                                    sk.select_group(gid, false);
                                                    sk.last_active_point = Some(pts_arr[0]);
                                                    sk.draw_numeric_buf.clear();
                                                    sk.draw_axis_lock = None;
                                                }
                                            }
                                            if let Some((msg, acc)) = created_toast {
                                                tool.push_toast(msg, acc);
                                            }
                                        } else if let Some(ref mut sk) = tool.sketch_draft {
                                            sk.draw_shape_stage = Some(DrawShapeStage::CircleRadius2 {
                                                center,
                                                p1,
                                                plane_normal,
                                            });
                                            sk.draw_numeric_buf.clear();
                                            sk.draw_axis_lock = None;
                                        }
                                    } else {
                                        tool.push_toast(
                                            "Pick Point 1 away from the center",
                                            ShredderAccent::Blue,
                                        );
                                    }
                                }
                            }
                            Some(DrawShapeStage::CircleRadius2 {
                                center,
                                p1,
                                plane_normal,
                            }) => {
                                // Click 3 (or Enter for equal-radius Circle): Point 2 (P2) perpendicular to C -> P1
                                let force_equal = shift
                                    || (numeric_commit
                                        && tool
                                            .sketch_draft
                                            .as_ref()
                                            .is_some_and(|s| s.draw_numeric_buf.trim().is_empty()));
                                let p2_opt = tool.sketch_draft.as_ref().map(|sk| {
                                    resolve_circle_p2_point(
                                        sk,
                                        center,
                                        p1,
                                        plane_normal,
                                        Some(ray),
                                        next_snap.as_ref(),
                                        force_equal,
                                    )
                                });
                                if let Some((p2, is_eq)) = p2_opt {
                                    let items_ro = items.as_readonly();
                                    let undo_rec = capture_draft_undo_record(&tool, &items_ro);
                                    history.push_record(undo_rec);
                                    let mut created_toast: Option<(String, ShredderAccent)> = None;
                                    if let Some(ref mut sk) = tool.sketch_draft {
                                        if let Some((gid, pts_arr)) = sk
                                            .data
                                            .create_radius_pair_circle_ellipse(
                                                center,
                                                p1,
                                                p2,
                                                plane_normal,
                                            )
                                        {
                                            let r1 = p1.distance(center);
                                            let r2 = p2.distance(center);
                                            created_toast = Some((
                                                if is_eq || (r1 - r2).abs() <= 1e-3 * r1.max(r2).max(1.0) {
                                                    format!("Created Circle (R {:.2})", r1)
                                                } else {
                                                    format!("Created Ellipse (R1 {:.2} · R2 {:.2})", r1, r2)
                                                },
                                                ShredderAccent::Green,
                                            ));
                                            sk.draw_shape_stage = None;
                                            sk.live_circle_p2_preview = None;
                                            sk.select_group(gid, false);
                                            sk.last_active_point = Some(pts_arr[0]);
                                            sk.draw_numeric_buf.clear();
                                            sk.draw_axis_lock = None;
                                        }
                                    }
                                    if let Some((msg, acc)) = created_toast {
                                        tool.push_toast(msg, acc);
                                    }
                                }
                            }
                            _ => {
                                if let Some(ref mut sk) = tool.sketch_draft {
                                    sk.draw_shape_stage = None;
                                    sk.live_circle_p2_preview = None;
                                }
                            }
                        }
                    }
                    DrawToolKind::Polygon => {
                        let stage = tool.sketch_draft.as_ref().and_then(|s| s.draw_shape_stage);
                        match stage {
                            None => {
                                let hit_pos = next_snap.map(|s| s.world_pos).unwrap_or(cam_state.pivot);
                                if let Some(ref mut sk) = tool.sketch_draft {
                                    let center = sk.data.support.project_point(hit_pos);
                                    let pn = resolve_draw_stage_plane_normal(sk, &cam_state, cam_fwd);
                                    let sides = sk.polygon_sides.clamp(3, 64);
                                    sk.draw_shape_stage = Some(DrawShapeStage::PolygonRadius {
                                        center,
                                        plane_normal: pn,
                                        sides,
                                    });
                                }
                            }
                            Some(DrawShapeStage::PolygonRadius {
                                center,
                                plane_normal,
                                sides,
                            }) => {
                                let vert = tool.sketch_draft.as_ref().map(|sk| {
                                    resolve_draw_stage_point(
                                        sk,
                                        center,
                                        plane_normal,
                                        ray,
                                        next_snap.as_ref(),
                                    )
                                });
                                if let Some(v0) = vert {
                                    if v0.distance(center) >= 1e-4 {
                                        let items_ro = items.as_readonly();
                                        let undo_rec = capture_draft_undo_record(&tool, &items_ro);
                                        history.push_record(undo_rec);
                                        if let Some(ref mut sk) = tool.sketch_draft {
                                            let regular = sk.regular_polygon;
                                            let wp = sk.active_workplane;
                                            if let Some((gid, pts)) = sk
                                                .data
                                                .create_regular_polygon_with_options(
                                                    center,
                                                    v0,
                                                    sides,
                                                    plane_normal,
                                                    regular,
                                                    wp,
                                                )
                                            {
                                                sk.draw_shape_stage = None;
                                                sk.select_group(gid, false);
                                                sk.last_active_point = pts.first().copied();
                                                sk.draw_numeric_buf.clear();
                                                sk.draw_axis_lock = None;
                                            }
                                        }
                                    } else {
                                        tool.push_toast("Pick first vertex away from center", ShredderAccent::Blue);
                                    }
                                }
                            }
                            _ => {
                                if let Some(ref mut sk) = tool.sketch_draft {
                                    sk.draw_shape_stage = None;
                                }
                            }
                        }
                    }
                    DrawToolKind::Fillet => {
                        let hovered = tool
                            .sketch_draft
                            .as_ref()
                            .and_then(|sk| sk.hovered_corner.clone());
                        if let Some(cp) = hovered {
                            let items_ro = items.as_readonly();
                            let undo_rec = capture_draft_undo_record(&tool, &items_ro);
                            let res = tool.sketch_draft.as_mut().and_then(|sk| {
                                let r = sk.fillet_radius;
                                let applied =
                                    sk.data.apply_3d_corner_fillet(cp.segment_id, cp.corner_slot, r);
                                if let Some((arc_id, _)) = applied {
                                    sk.select_group(arc_id, false);
                                    sk.hovered_corner = None;
                                }
                                applied
                            });
                            if let Some((_, eff_r)) = res {
                                history.push_record(undo_rec);
                                tool.push_toast(
                                    format!("Fillet applied (R = {:.3})", eff_r),
                                    ShredderAccent::Green,
                                );
                            }
                        } else {
                            tool.push_toast(
                                "Hover a curviline corner to apply 3D Fillet",
                                ShredderAccent::Blue,
                            );
                        }
                    }
                    DrawToolKind::Chamfer => {
                        let hovered = tool
                            .sketch_draft
                            .as_ref()
                            .and_then(|sk| sk.hovered_corner.clone());
                        if let Some(cp) = hovered {
                            let items_ro = items.as_readonly();
                            let undo_rec = capture_draft_undo_record(&tool, &items_ro);
                            let res = tool.sketch_draft.as_mut().and_then(|sk| {
                                let d = sk.chamfer_distance;
                                let applied = sk.data.apply_3d_corner_chamfer(
                                    cp.segment_id,
                                    cp.corner_slot,
                                    d,
                                );
                                if applied.is_some() {
                                    sk.hovered_corner = None;
                                }
                                applied
                            });
                            if let Some((_, eff_d)) = res {
                                history.push_record(undo_rec);
                                tool.push_toast(
                                    format!("Chamfer applied (D = {:.3})", eff_d),
                                    ShredderAccent::Green,
                                );
                            }
                        } else {
                            tool.push_toast(
                                "Hover a curviline corner to apply 3D Chamfer",
                                ShredderAccent::Blue,
                            );
                        }
                    }
                    DrawToolKind::Split => {
                        let cut_opt = tool
                            .sketch_draft
                            .as_ref()
                            .and_then(|sk| sk.hovered_split_cut);
                        if let Some(cut) = cut_opt {
                            let items_ro = items.as_readonly();
                            let undo_rec = capture_draft_undo_record(&tool, &items_ro);
                            let res = tool.sketch_draft.as_mut().and_then(|sk| {
                                let pn = resolve_draw_stage_plane_normal(sk, &cam_state, cam_fwd);
                                let out = sk.data.split_curve_at_t(cut.host, cut.t, pn);
                                if let Some((sid, _)) = out {
                                    sk.select_split_piece(sid, 0, false);
                                    sk.draw_numeric_buf.clear();
                                    sk.hovered_split_cut = None;
                                }
                                out
                            });
                            if res.is_some() {
                                history.push_record(undo_rec);
                                tool.push_toast(
                                    format!(
                                        "Split cut at {:.1}% ({:.2})",
                                        cut.t * 100.0,
                                        cut.arc_pos
                                    ),
                                    ShredderAccent::Green,
                                );
                            }
                        } else {
                            tool.push_toast(
                                "Hover any curve or line to place a Split cut",
                                ShredderAccent::Blue,
                            );
                        }
                    }
                }
                redraw.write(RequestRedraw);
            }
            SketchSubtool::Ruler => {
                let hit_anchor = tool.sketch_draft.as_ref().and_then(|sk| {
                    let mut best: Option<(f32, ConstraintAnchor)> = None;
                    for (idx, arr) in sk.data.points.iter().enumerate() {
                        if let Some(sp) =
                            project_world_to_screen(camera, cam_gtf, Vec3::from_array(*arr))
                        {
                            let d = sp.distance(cursor);
                            if d <= 13.0 && best.is_none_or(|(bd, _)| d < bd) {
                                best = Some((d, ConstraintAnchor::Point(idx)));
                            }
                        }
                    }
                    let plane_origin_world = sk.data.support.frame().map(|(po, ..)| po);
                    if let Some(plane_o) = plane_origin_world
                        && let Some(sp) = project_world_to_screen(camera, cam_gtf, plane_o)
                    {
                        let d = sp.distance(cursor);
                        if d <= 14.0 && best.is_none_or(|(bd, _)| d < bd) {
                            best = Some((d, ConstraintAnchor::PlaneOrigin));
                        }
                    }
                    let check_world_origin = plane_origin_world
                        .is_none_or(|po| po.distance_squared(Vec3::ZERO) > 1e-4);
                    if check_world_origin
                        && let Some(sp) = project_world_to_screen(camera, cam_gtf, Vec3::ZERO)
                    {
                        let d = sp.distance(cursor);
                        if d <= 14.0 && best.is_none_or(|(bd, _)| d < bd) {
                            best = Some((d, ConstraintAnchor::WorldOrigin));
                        }
                    }
                    best.map(|(_, a)| a)
                });
                let picking_driver = tool
                    .sketch_draft
                    .as_ref()
                    .and_then(|sk| sk.picking_constraint_driver);
                if let Some(anchor) = hit_anchor
                    && picking_driver.is_none()
                {
                    if let Some(ref mut sk) = tool.sketch_draft {
                        sk.toggle_ruler_anchor_selection(anchor, shift);
                    }
                    redraw.write(RequestRedraw);
                } else {
                    let hit_cn = tool.sketch_draft.as_ref().and_then(|sk| {
                        hit_test_sketch_constraint_in_view(
                            &sk.data,
                            cursor,
                            camera,
                            cam_gtf,
                            -cam_fwd,
                            cam_state.orthographic,
                            cam_state.distance,
                            win_h,
                            sk.active_workplane,
                            sk.show_all_workplane_constraints,
                        )
                    });
                    if let Some(cid) = hit_cn {
                        if let Some((dst_id, dst_ch)) = picking_driver {
                            let items_ro = items.as_readonly();
                            let undo_rec = capture_draft_undo_record(&tool, &items_ro);
                            if let Some(ref mut sk) = tool.sketch_draft {
                                match sk.data.link_constraint_channel(dst_id, dst_ch, cid) {
                                    Ok(src_ch) => {
                                        history.push_record(undo_rec);
                                        sk.data.sync_pinned_points(-cam_fwd);
                                        sk.picking_constraint_driver = None;
                                        sk.select_constraint(dst_id);
                                        tool.push_toast(
                                            format!(
                                                "Linked {} to constraint ({})",
                                                dst_ch.short_label(),
                                                src_ch.short_label()
                                            ),
                                            ShredderAccent::Green,
                                        );
                                    }
                                    Err(err) => {
                                        sk.picking_constraint_driver = None;
                                        tool.push_toast(err, ShredderAccent::Blue);
                                    }
                                }
                            }
                        } else {
                            let ctrl = keys.pressed(KeyCode::ControlLeft)
                                || keys.pressed(KeyCode::ControlRight)
                                || keys.pressed(KeyCode::SuperLeft)
                                || keys.pressed(KeyCode::SuperRight);
                            let now_s = time.elapsed_secs_f64();
                            let is_dbl = !shift
                                && !ctrl
                                && tool.last_constraint_click.is_some_and(|(pt, pcid, ppos)| {
                                    pcid == cid && (now_s - pt) <= 0.45 && ppos.distance(cursor) <= 12.0
                                });
                            let cam_up = cam_gtf.rotation() * Vec3::Y;
                            let px_w = world_per_pixel_at(
                                cam_state.pivot,
                                cam_pos,
                                cam_fwd,
                                cam_state.orthographic,
                                cam_state.distance,
                                win_h,
                            );
                            if is_dbl {
                                tool.last_constraint_click = None;
                                tool.dim_drag = None;
                                let inline = tool.sketch_draft.as_mut().and_then(|sk| {
                                    sk.select_constraint(cid);
                                    let cn = sk.data.constraints.iter().find(|c| c.id == cid)?;
                                    open_inline_constraint_edit(
                                        cn,
                                        &sk.data,
                                        camera,
                                        cam_gtf,
                                        -cam_fwd,
                                        cam_state.orthographic,
                                        cam_state.distance,
                                        win_h,
                                    )
                                });
                                tool.inline_constraint_edit = inline;
                            } else {
                                tool.last_constraint_click = Some((now_s, cid, cursor));
                                let items_ro = items.as_readonly();
                                let pre_snap = if !shift && !ctrl {
                                    Some(capture_draft_undo_record(&tool, &items_ro))
                                } else {
                                    None
                                };
                                let mut start_dim_drag: Option<ConstraintDimDragState> = None;
                                if let Some(ref mut sk) = tool.sketch_draft {
                                    let ordered_ids: Vec<u64> =
                                        sk.data.constraints.iter().map(|c| c.id).collect();
                                    if shift || ctrl {
                                        sk.select_constraint_in_list(&ordered_ids, cid, shift, ctrl);
                                    } else {
                                        sk.select_constraint(cid);
                                        if let Some(cn) =
                                            sk.data.constraints.iter().find(|c| c.id == cid)
                                            && cn.kind == SketchConstraintKind::Distance
                                        {
                                            let pts = sk.data.vec3_points();
                                            if let (Some(pa), Some(pb), Some(pre)) = (
                                                sk.data.resolve_anchor_pos(cn.pt_a, &pts),
                                                sk.data.resolve_anchor_pos(cn.pt_b, &pts),
                                                pre_snap,
                                            ) && let Some(g) = compute_distance_dim_geometry(
                                                cn, &sk.data, pa, pb, -cam_fwd, cam_up, px_w,
                                            ) {
                                                let plane_n = sk
                                                    .data
                                                    .support
                                                    .frame()
                                                    .map(|(_, _, _, n)| n)
                                                    .unwrap_or(-cam_fwd);
                                                start_dim_drag = Some(ConstraintDimDragState {
                                                    constraint_id: cid,
                                                    base_mid: (g.base_a + g.base_b) * 0.5,
                                                    offset_dir: g.perp,
                                                    plane_normal: plane_n,
                                                    pre_snapshot: pre,
                                                });
                                            }
                                        }
                                    }
                                }
                                tool.dim_drag = start_dim_drag;
                            }
                        }
                        redraw.write(RequestRedraw);
                    } else if picking_driver.is_some() {
                        if let Some(ref mut sk) = tool.sketch_draft {
                            sk.picking_constraint_driver = None;
                        }
                        tool.push_toast("Canceled dimension dropper", ShredderAccent::Blue);
                        redraw.write(RequestRedraw);
                    } else {
                        // Also allow clicking or Shift-clicking edges & curves right inside Constraints (Ruler) mode!
                        let hit_edge = tool.sketch_draft.as_ref().and_then(|sk| {
                            let fallback_n = sk
                                .data
                                .support
                                .frame()
                                .map(|(_, _, _, n)| n)
                                .unwrap_or(-cam_fwd);
                            let px_w = world_per_pixel_at(
                                cam_state.pivot,
                                cam_pos,
                                cam_fwd,
                                cam_state.orthographic,
                                cam_state.distance,
                                win_h,
                            );
                            pick_sketch_edge_fix_target(
                                sk,
                                cursor,
                                ray,
                                camera,
                                cam_gtf,
                                fallback_n,
                                px_w,
                                grid_params,
                                true,
                                shift,
                            )
                        });
                        if let Some((edge_target, _)) = hit_edge {
                            if let Some(ref mut sk) = tool.sketch_draft {
                                sk.toggle_edge_target_selection(edge_target, shift);
                            }
                            redraw.write(RequestRedraw);
                        } else {
                            tool.box_select = Some(BoxSelectState {
                                start: cursor,
                                current: cursor,
                                additive: shift,
                            });
                        }
                    }
                }
            }
            SketchSubtool::Text => {
                // Click on the active sketch plane to reposition the Text origin interactively
                if let Some(ref mut sk) = tool.sketch_draft {
                    let (base_o, base_u, base_v, base_n) = sk
                        .data
                        .support
                        .frame()
                        .unwrap_or_else(|| {
                            let (u, v, n) = sk.free_3d_plane.axes();
                            (Vec3::ZERO, u, v, n)
                        });
                    if let Some(hit) = ray_plane_intersection(ray.origin, *ray.direction, base_o, base_n) {
                        let rel = hit - base_o;
                        sk.text_tool.offset_uv = [rel.dot(base_u), rel.dot(base_v)];
                        sk.text_tool.cached_sig = 0;
                        redraw.write(RequestRedraw);
                    }
                }
            }
            SketchSubtool::Select => {
                // 1) Check Sketch vertices & Datum/World Origin anchors within 13px
                let hit_anchor = tool.sketch_draft.as_ref().and_then(|sk| {
                    let mut best: Option<(f32, ConstraintAnchor)> = None;
                    for (idx, arr) in sk.data.points.iter().enumerate() {
                        if let Some(sp) =
                            project_world_to_screen(camera, cam_gtf, Vec3::from_array(*arr))
                        {
                            let d = sp.distance(cursor);
                            if d <= 13.0 && best.is_none_or(|(bd, _)| d < bd) {
                                best = Some((d, ConstraintAnchor::Point(idx)));
                            }
                        }
                    }
                    if best.is_none() {
                        let plane_origin_world = sk.data.support.frame().map(|(po, ..)| po);
                        if let Some(plane_o) = plane_origin_world
                            && let Some(sp) = project_world_to_screen(camera, cam_gtf, plane_o)
                        {
                            let d = sp.distance(cursor);
                            if d <= 13.0 && best.is_none_or(|(bd, _)| d < bd) {
                                best = Some((d, ConstraintAnchor::PlaneOrigin));
                            }
                        }
                        let check_world_origin = plane_origin_world
                            .is_none_or(|po| po.distance_squared(Vec3::ZERO) > 1e-4);
                        if check_world_origin
                            && let Some(sp) = project_world_to_screen(camera, cam_gtf, Vec3::ZERO)
                        {
                            let d = sp.distance(cursor);
                            if d <= 13.0 && best.is_none_or(|(bd, _)| d < bd) {
                                best = Some((d, ConstraintAnchor::WorldOrigin));
                            }
                        }
                    }
                    best.map(|(_, a)| a)
                });
                if let Some(anchor) = hit_anchor {
                    if let Some(ref mut sk) = tool.sketch_draft {
                        if !shift {
                            sk.selected_external_blends.clear();
                        }
                        match anchor {
                            ConstraintAnchor::Point(idx) => sk.toggle_point_selection(idx, shift),
                            ConstraintAnchor::PlaneOrigin | ConstraintAnchor::WorldOrigin => {
                                sk.toggle_ruler_anchor_selection(anchor, shift);
                            }
                        }
                    }
                    redraw.write(RequestRedraw);
                } else {
                    // 2) Clicking a curve, edge, local/global axis, or visible gridline records exact EdgeFixTarget!
                    let hit_edge_and_target = tool.sketch_draft.as_ref().and_then(|sk| {
                        let fallback_n = sk
                            .data
                            .support
                            .frame()
                            .map(|(_, _, _, n)| n)
                            .unwrap_or(-cam_fwd);
                        let px_w = world_per_pixel_at(
                            cam_state.pivot,
                            cam_pos,
                            cam_fwd,
                            cam_state.orthographic,
                            cam_state.distance,
                            win_h,
                        );
                        // In Select mode: bare click picks only sketch geometry/construction edges (NEVER random gridlines or axes!).
                        // Hold Shift to add a Local/Global Principal Axis to your constraint selection; gridlines are reserved for Ruler + Shift.
                        pick_sketch_edge_fix_target(
                            sk,
                            cursor,
                            ray,
                            camera,
                            cam_gtf,
                            fallback_n,
                            px_w,
                            grid_params,
                            shift,
                            false,
                        )
                    });
                    if let Some((edge_target, target_opt)) = hit_edge_and_target {
                        if let Some(ref mut sk) = tool.sketch_draft {
                            if let Some(target) = target_opt {
                                let additive_edge_pick = shift
                                    && (!sk.selected_anchors.is_empty()
                                        || !sk.selected_edge_targets.is_empty());
                                if !shift {
                                    sk.selected_external_blends.clear();
                                    sk.selected_edge_targets.clear();
                                    sk.selected_anchors.clear();
                                }
                                if additive_edge_pick {
                                    // Shift-clicking a point + edge, or multiple construction/curviline sub-edges:
                                    // preserve existing selection and toggle the exact clicked EdgeFixTarget!
                                    sk.toggle_edge_target_selection(edge_target, true);
                                } else {
                                    match target {
                                        HandleTarget::Segment(gid) => sk.select_group(gid, shift),
                                        HandleTarget::Chain(cid) => sk.select_chain(cid, shift),
                                        HandleTarget::SplitPiece {
                                            split_id,
                                            piece_idx,
                                        } => sk.select_split_piece(split_id, piece_idx, shift),
                                        HandleTarget::Trim(tid) => sk.select_trim(tid),
                                        HandleTarget::Blend(bid) => sk.select_blend(bid),
                                    }
                                    if !sk
                                        .selected_edge_targets
                                        .iter()
                                        .any(|t| t.approx_eq(edge_target))
                                    {
                                        sk.selected_edge_targets.push(edge_target);
                                    }
                                }
                            } else {
                                // Shift-clicked a Local Datum Axis or Global World Axis!
                                if !shift {
                                    sk.selected_external_blends.clear();
                                }
                                sk.toggle_edge_target_selection(edge_target, shift);
                            }
                        }
                        redraw.write(RequestRedraw);
                    } else if let Some(ext_pick) = pick_external_sketch_blend_target(
                        cursor,
                        camera,
                        cam_gtf,
                        -cam_fwd,
                        world_per_pixel_at(
                            cam_state.pivot,
                            cam_pos,
                            cam_fwd,
                            cam_state.orthographic,
                            cam_state.distance,
                            win_h,
                        ),
                        tool.editing_entity(),
                        &items.as_readonly(),
                    ) {
                        let pick_name = ext_pick.ext_ref.sketch_name.clone();
                        if let Some(ref mut sk) = tool.sketch_draft {
                            if !shift {
                                sk.selected_external_blends.clear();
                            }
                            if let Some(pos) = sk.selected_external_blends.iter().position(|p| {
                                p.sketch_entity == ext_pick.sketch_entity
                                    && p.ext_ref.target == ext_pick.ext_ref.target
                                    && (p.t_param - ext_pick.t_param).abs() < 0.05
                            }) {
                                sk.selected_external_blends.remove(pos);
                            } else {
                                if sk.selected_external_blends.len() >= 2 {
                                    sk.selected_external_blends.remove(0);
                                }
                                sk.selected_external_blends.push(ext_pick);
                            }
                            if !sk.selected_external_blends.is_empty()
                                && sk.selection_focus == SketchSelectionFocus::None
                            {
                                sk.selection_focus = SketchSelectionFocus::Points;
                            }
                        }
                        tool.push_toast(
                            format!("Picked blend ref on {pick_name} (Shift-click 2nd ref)"),
                            ShredderAccent::Blue,
                        );
                        redraw.write(RequestRedraw);
                    } else {
                        let dbl_cn = if !shift {
                            tool.sketch_draft.as_ref().and_then(|sk| {
                                hit_test_sketch_constraint_in_view(
                                    &sk.data,
                                    cursor,
                                    camera,
                                    cam_gtf,
                                    -cam_fwd,
                                    cam_state.orthographic,
                                    cam_state.distance,
                                    win_h,
                                    sk.active_workplane,
                                    sk.show_all_workplane_constraints,
                                )
                            })
                        } else {
                            None
                        };
                        let now_s = time.elapsed_secs_f64();
                        let opened_inline = if let Some(cid) = dbl_cn {
                            let is_dbl = tool.last_constraint_click.is_some_and(|(pt, pcid, ppos)| {
                                pcid == cid && (now_s - pt) <= 0.45 && ppos.distance(cursor) <= 12.0
                            });
                            if is_dbl {
                                tool.last_constraint_click = None;
                                if let Some(ref mut sk) = tool.sketch_draft
                                    && let Some(cn) =
                                        sk.data.constraints.iter().find(|c| c.id == cid).cloned()
                                {
                                    sk.select_constraint(cid);
                                    tool.inline_constraint_edit = open_inline_constraint_edit(
                                        &cn,
                                        &sk.data,
                                        camera,
                                        cam_gtf,
                                        -cam_fwd,
                                        cam_state.orthographic,
                                        cam_state.distance,
                                        win_h,
                                    );
                                    redraw.write(RequestRedraw);
                                }
                                tool.inline_constraint_edit.is_some()
                            } else {
                                tool.last_constraint_click = Some((now_s, cid, cursor));
                                false
                            }
                        } else {
                            false
                        };
                        if !opened_inline {
                            tool.box_select = Some(BoxSelectState {
                                start: cursor,
                                current: cursor,
                                additive: shift,
                            });
                        }
                    }
                }
            }
        }
        return;
    }

    // 4e. Normal Select mode: start Box Select marquee ONLY when click starts on empty background
    if tool.mode == BottomToolMode::Select {
        let mut hit_any = false;
        let gtf_list: Vec<(Entity, &CadSceneObject, Transform, &CadTopology)> = items
            .iter()
            .map(|(e, o, tf, topo, _, _, _, _, _)| (e, o, *tf, topo))
            .collect();
        for &(_, obj, tf, topo) in &gtf_list {
            if !obj.visible || !obj.selectable {
                continue;
            }
            let modes = effective_view_modes(obj, &display);
            let m = tf.to_matrix();
            let inv = m.inverse();
            let lo = inv.transform_point3(ray.origin);
            let ld = inv.transform_vector3(*ray.direction).normalize_or_zero();
            if modes.show_surfaces
                && topo
                    .triangles
                    .iter()
                    .any(|tri| ray_triangle_intersect(lo, ld, tri[0], tri[1], tri[2]).is_some())
            {
                hit_any = true;
                break;
            }
            if topo.boundary_edges.iter().any(|&(a, b, _)| {
                let (wa, wb) = (m.transform_point3(a), m.transform_point3(b));
                closest_edge_snap_2d(cursor, ray.origin, *ray.direction, camera, cam_gtf, wa, wb)
                    .is_some_and(|(d, _, _)| d <= 10.0)
            }) {
                hit_any = true;
                break;
            }
        }
        if !hit_any {
            tool.box_select = Some(BoxSelectState {
                start: cursor,
                current: cursor,
                additive: shift,
            });
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn compute_scene_snap(
    cursor: Pos2,
    ray: Ray3d,
    camera: &Camera,
    cam_gtf: &GlobalTransform,
    cam_fwd: Vec3,
    masks: SnapMasks,
    grid_params: (u8, f32),
    sketch_draft: Option<&SketchDraftSession>,
    sketch_cache: Option<&SketchEvalCache>,
    ignore_sketch_pts: &[usize],
    ignore_entity: Option<Entity>,
    items: &Query<SceneSnapshotQueryItem<'_>>,
    display: &ViewportDisplayState,
    fallback_origin: Vec3,
) -> SnapHit {
    let valid_cache = sketch_draft
        .and_then(|s| sketch_cache.filter(|c| c.cached_data.as_ref() == Some(&s.data)));
    let (owned_pts, owned_segs);
    let (sketch_pts, sketch_segs): (&[Vec3], &[[Vec3; 2]]) = if let Some(c) = valid_cache {
        if ignore_sketch_pts.is_empty() {
            (&c.sketch_snap_points, &c.sketch_seg_edges)
        } else {
            let n_base_pts = sketch_draft.map_or(0, |s| s.data.points.len());
            let mut pts_tmp = Vec::with_capacity(c.sketch_snap_points.len());
            for (idx, &p) in c.sketch_snap_points.iter().enumerate() {
                if idx < n_base_pts {
                    pts_tmp.push(p);
                } else if !c.sketch_snap_point_deps.get(idx).is_some_and(|deps| {
                    deps.iter().any(|pi| ignore_sketch_pts.contains(pi))
                }) {
                    pts_tmp.push(p);
                }
            }
            let mut segs_tmp = Vec::with_capacity(c.sketch_seg_edges.len());
            for (ei, &edge) in c.sketch_seg_edges.iter().enumerate() {
                let incident = c.sketch_seg_deps.get(ei).is_some_and(|&(dep_idx, pair)| {
                    if let Some([pa, pb]) = pair {
                        ignore_sketch_pts.contains(&pa) || ignore_sketch_pts.contains(&pb)
                    } else {
                        c.entry_dep_points
                            .get(dep_idx)
                            .is_some_and(|deps| deps.iter().any(|pi| ignore_sketch_pts.contains(pi)))
                    }
                });
                if !incident {
                    segs_tmp.push(edge);
                }
            }
            owned_pts = pts_tmp;
            owned_segs = segs_tmp;
            (&owned_pts, &owned_segs)
        }
    } else {
        let mut pts_tmp: Vec<Vec3> = sketch_draft
            .map(|s| s.data.vec3_points())
            .unwrap_or_default();
        if let Some(sk) = sketch_draft {
            // Expose NURBS interior knots & Split edge markers as snappable vertices (excluding dragged curves)
            for seg in &sk.data.segments {
                if seg.effective_kind() == CurvePrimitiveKind::BSplineNurbs
                    && (ignore_sketch_pts.is_empty()
                        || !seg
                            .point_indices
                            .iter()
                            .any(|pi| ignore_sketch_pts.contains(pi)))
                {
                    for (_, _, kp) in evaluate_nurbs_knot_points(&pts_tmp, seg) {
                        pts_tmp.push(kp);
                    }
                }
            }
            for (_, pt_idx, _, _, marker_wp) in sk.data.evaluate_split_mark_positions(-cam_fwd, 0.012) {
                if !ignore_sketch_pts.contains(&pt_idx) {
                    pts_tmp.push(marker_wp);
                }
            }
        }
        owned_pts = pts_tmp;
        owned_segs = sketch_draft
            .map(|s| {
                let mut edges = Vec::new();
                for entry in s.data.evaluated_segments_with_options(-cam_fwd, 0.012, false) {
                    let is_linear_1_to_1 = matches!(
                        entry.kind,
                        CurvePrimitiveKind::Line | CurvePrimitiveKind::Polyline
                    ) && entry.polyline.len() == entry.point_indices.len();
                    if !is_linear_1_to_1
                        && !ignore_sketch_pts.is_empty()
                        && entry
                            .point_indices
                            .iter()
                            .any(|pi| ignore_sketch_pts.contains(pi))
                    {
                        continue;
                    }
                    for (wi, w) in entry.polyline.windows(2).enumerate() {
                        if is_linear_1_to_1
                            && (ignore_sketch_pts.contains(&entry.point_indices[wi])
                                || ignore_sketch_pts.contains(&entry.point_indices[wi + 1]))
                        {
                            continue;
                        }
                        edges.push([w[0], w[1]]);
                    }
                }
                edges
            })
            .unwrap_or_default();
        (&owned_pts, &owned_segs)
    };

    let mut scene_verts = Vec::new();
    let mut scene_mesh_verts = Vec::new();
    let mut scene_edges = Vec::new();
    let mut scene_tris = Vec::new();

    for (e, obj, tf, topo, _, sk_opt, pl, _, _) in items.iter() {
        if !obj.visible || Some(e) == ignore_entity {
            continue;
        }
        let m = tf.to_matrix();
        let modes = effective_view_modes(obj, display);
        if let Some(p) = pl {
            scene_verts.push(p.effective_frame().0);
        }
        let is_sketch_or_plane =
            sk_opt.is_some() || pl.is_some() || matches!(obj.kind, CadObjectKind::Sketch | CadObjectKind::Plane);
        if is_sketch_or_plane {
            for &(vp, _) in &topo.vertices {
                scene_verts.push(m.transform_point3(vp));
            }
        } else if masks.mesh_vertex {
            for &(vp, _) in &topo.vertices {
                scene_mesh_verts.push(m.transform_point3(vp));
            }
        }
        for &(a, b, _) in &topo.boundary_edges {
            scene_edges.push((m.transform_point3(a), m.transform_point3(b)));
        }
        if modes.show_wireframe_edges {
            for &(a, b, _) in &topo.wireframe_edges {
                scene_edges.push((m.transform_point3(a), m.transform_point3(b)));
            }
        }
        if modes.show_surfaces && !topo.triangles.is_empty() {
            let world_c = m.transform_point3(topo.bounds_center);
            let max_scale = m
                .x_axis
                .truncate()
                .length()
                .max(m.y_axis.truncate().length())
                .max(m.z_axis.truncate().length());
            let world_r = topo.bounds_radius * max_scale + 0.05;
            let rel = world_c - ray.origin;
            let along = rel.dot(*ray.direction).max(0.0);
            if (rel - *ray.direction * along).length_squared() <= world_r * world_r {
                for tri in &topo.triangles {
                    scene_tris.push([
                        m.transform_point3(tri[0]),
                        m.transform_point3(tri[1]),
                        m.transform_point3(tri[2]),
                    ]);
                }
            }
        }
    }

    let support = sketch_draft
        .map(|s| s.data.support.clone())
        .unwrap_or(SketchPlaneSupport::None3D);
    let eff_masks = effective_snap_masks_for_sketch(masks, sketch_draft);

    resolve_priority_snap_full(
        cursor,
        ray,
        camera,
        cam_gtf,
        cam_fwd,
        eff_masks,
        grid_params,
        sketch_pts,
        ignore_sketch_pts,
        sketch_segs,
        &scene_verts,
        &scene_mesh_verts,
        &scene_edges,
        &scene_tris,
        &support,
        fallback_origin,
    )
}

/// Disables Datum Plane local grid snapping whenever the local grid is hidden (`plane_grid_visible == false`).
fn effective_snap_masks_for_sketch(
    mut masks: SnapMasks,
    sketch_draft: Option<&SketchDraftSession>,
) -> SnapMasks {
    if let Some(sk) = sketch_draft
        && matches!(sk.data.support, SketchPlaneSupport::CustomPlane { .. })
        && !sk.plane_grid_visible
    {
        masks.grid = false;
    }
    masks
}

fn pick_plane_or_surface_support(
    ray: Ray3d,
    items: &Query<SceneSnapshotQueryItem<'_>>,
) -> Option<(SketchPlaneSupport, String)> {
    let mut best: Option<(f32, SketchPlaneSupport, String)> = None;
    for (_, obj, tf, topo, _, _, pl, _, _) in items.iter() {
        if !obj.visible {
            continue;
        }
        if let Some(plane_data) = pl
            && let Some(t) = plane_data.ray_intersect_bounded(ray.origin, *ray.direction)
            && best.as_ref().is_none_or(|(bt, _, _)| t < *bt)
        {
            let (origin, u, v, n) = plane_data.world_axes();
            best = Some((
                t,
                SketchPlaneSupport::CustomPlane {
                    plane_name: obj.name.clone(),
                    origin: origin.to_array(),
                    u_axis: u.to_array(),
                    v_axis: v.to_array(),
                    normal: n.to_array(),
                    plane_uid: (plane_data.uid != 0).then_some(plane_data.uid),
                    dependent: true,
                },
                obj.name.clone(),
            ));
            continue;
        }
        let m = tf.to_matrix();
        let inv = m.inverse();
        let lo = inv.transform_point3(ray.origin);
        let ld_raw = inv.transform_vector3(*ray.direction);
        let ld = ld_raw.normalize_or_zero();
        for tri in &topo.triangles {
            if let Some(tl) = ray_triangle_intersect(lo, ld, tri[0], tri[1], tri[2]) {
                let hit_world = m.transform_point3(lo + ld * tl);
                let t = (hit_world - ray.origin).dot(*ray.direction);
                if t > 1e-4 && best.as_ref().is_none_or(|(bt, _, _)| t < *bt) {
                    let w0 = m.transform_point3(tri[0]);
                    let w1 = m.transform_point3(tri[1]);
                    let w2 = m.transform_point3(tri[2]);
                    let normal = (w1 - w0).cross(w2 - w0).normalize_or_zero();
                    let u = (w1 - w0).normalize_or_zero();
                    let v = normal.cross(u).normalize_or_zero();
                    best = Some((
                        t,
                        SketchPlaneSupport::CustomPlane {
                            plane_name: format!("{} Face", obj.name),
                            origin: hit_world.to_array(),
                            u_axis: u.to_array(),
                            v_axis: v.to_array(),
                            normal: normal.to_array(),
                            plane_uid: None,
                            dependent: false,
                        },
                        format!("{} Face", obj.name),
                    ));
                }
            }
        }
    }
    best.map(|(_, s, l)| (s, l))
}

fn pick_plane_reference(
    cursor: Pos2,
    ray: Ray3d,
    camera: &Camera,
    cam_gtf: &GlobalTransform,
    items: &Query<SceneSnapshotQueryItem<'_>>,
    display: &ViewportDisplayState,
) -> Option<PlaneReference> {
    // 1. Vertices (highest priority)
    let mut best_v: Option<(f32, Vec3, String)> = None;
    for (_, obj, tf, topo, _, _, _, _, _) in items.iter() {
        if !obj.visible {
            continue;
        }
        let m = tf.to_matrix();
        for (i, &(vp, _)) in topo.vertices.iter().enumerate() {
            let wp = m.transform_point3(vp);
            if let Some(sp) = project_world_to_screen(camera, cam_gtf, wp) {
                let d = sp.distance(cursor);
                if d <= 14.0 && best_v.as_ref().is_none_or(|(bd, _, _)| d < *bd) {
                    best_v = Some((d, wp, format!("{}:V{i}", obj.name)));
                }
            }
        }
    }
    if let Some((_, pos, label)) = best_v {
        return Some(PlaneReference::Point {
            label,
            pos: pos.to_array(),
        });
    }

    // 2. Edges
    let mut best_e: Option<(f32, Vec3, Vec3, String)> = None;
    for (_, obj, tf, topo, _, _, _, _, _) in items.iter() {
        if !obj.visible {
            continue;
        }
        let m = tf.to_matrix();
        let modes = effective_view_modes(obj, display);
        let mut check_edges = |edge_list: &[(Vec3, Vec3, Vec3)], prefix: &str| {
            for (i, &(a, b, _)) in edge_list.iter().enumerate() {
                let wa = m.transform_point3(a);
                let wb = m.transform_point3(b);
                if let Some((d, _, _)) =
                    closest_edge_snap_2d(cursor, ray.origin, *ray.direction, camera, cam_gtf, wa, wb)
                    && d <= 11.0
                    && best_e.as_ref().is_none_or(|(bd, _, _, _)| d < *bd)
                {
                    best_e = Some((d, wa, wb, format!("{}:{prefix}{i}", obj.name)));
                }
            }
        };
        check_edges(&topo.boundary_edges, "E");
        if modes.show_wireframe_edges {
            check_edges(&topo.wireframe_edges, "W");
        }
    }
    if let Some((_, a, b, label)) = best_e {
        return Some(PlaneReference::Edge {
            label,
            a: a.to_array(),
            b: b.to_array(),
        });
    }

    // 3. Surface / Plane
    let mut best_s: Option<(f32, Vec3, Vec3, String)> = None;
    for (_, obj, tf, topo, _, _, pl, _, _) in items.iter() {
        if !obj.visible {
            continue;
        }
        if let Some(p) = pl
            && let Some(t) = p.ray_intersect_bounded(ray.origin, *ray.direction)
            && best_s.as_ref().is_none_or(|(bt, _, _, _)| t < *bt)
        {
            let (orig, _, _, norm) = p.world_axes();
            best_s = Some((t, orig, norm, obj.name.clone()));
            continue;
        }
        let m = tf.to_matrix();
        let inv = m.inverse();
        let lo = inv.transform_point3(ray.origin);
        let ld = inv.transform_vector3(*ray.direction).normalize_or_zero();
        for tri in &topo.triangles {
            if let Some(tl) = ray_triangle_intersect(lo, ld, tri[0], tri[1], tri[2]) {
                let hit = m.transform_point3(lo + ld * tl);
                let t = (hit - ray.origin).dot(*ray.direction);
                if t > 1e-4 && best_s.as_ref().is_none_or(|(bt, _, _, _)| t < *bt) {
                    let w0 = m.transform_point3(tri[0]);
                    let w1 = m.transform_point3(tri[1]);
                    let w2 = m.transform_point3(tri[2]);
                    let norm = (w1 - w0).cross(w2 - w0).normalize_or_zero();
                    best_s = Some((t, hit, norm, format!("{}:Face", obj.name)));
                }
            }
        }
    }
    best_s.map(|(_, o, n, label)| PlaneReference::Surface {
        label,
        origin: o.to_array(),
        normal: n.to_array(),
    })
}

/// Collects visible Bezier handle pairs `(target, pt_idx, anchor, h_in_world, h_out_world)`
/// ONLY for clicked/selected fit points on `Fit Point Spline` groups.
fn collect_visible_spline_handles(
    sk: &SketchDraftSession,
    pts_w: &[Vec3],
) -> Vec<(HandleTarget, usize, Vec3, Vec3, Vec3)> {
    if !matches!(
        sk.selection_focus,
        SketchSelectionFocus::Points | SketchSelectionFocus::Handle
    ) || sk.selected_points.is_empty()
    {
        return Vec::new();
    }
    let mut out = Vec::new();

    for seg in &sk.data.segments {
        if !seg.effective_kind().is_spline_with_handles() || seg.point_indices.len() < 3 {
            continue;
        }
        let resolved =
            resolved_handles_for_curve(pts_w, &seg.point_indices, &seg.handles, seg.closed);
        for (loc_i, &pi) in seg.point_indices.iter().enumerate() {
            if !sk.selected_points.contains(&pi) {
                continue;
            }
            if let (Some(&anchor), Some(&(h_in, h_out))) = (pts_w.get(pi), resolved.get(loc_i)) {
                out.push((
                    HandleTarget::Segment(seg.id),
                    pi,
                    anchor,
                    anchor + h_in,
                    anchor + h_out,
                ));
            }
        }
    }
    out
}

fn hit_test_visible_bezier_handle(
    sk: &SketchDraftSession,
    cursor: Pos2,
    camera: &Camera,
    cam_gtf: &GlobalTransform,
) -> Option<(HandleTarget, usize, bool, Vec3)> {
    let pts_w = sk.data.vec3_points();
    let handles = collect_visible_spline_handles(sk, &pts_w);
    let mut best: Option<(f32, HandleTarget, usize, bool, Vec3)> = None;
    for (target, pi, anchor, h_in, h_out) in handles {
        for (is_out, knob) in [(false, h_in), (true, h_out)] {
            if let Some(sp) = project_world_to_screen(camera, cam_gtf, knob) {
                let d = sp.distance(cursor);
                if d <= 12.0 && best.is_none_or(|b| d < b.0) {
                    best = Some((d, target, pi, is_out, anchor));
                }
            }
        }
    }
    best.map(|(_, t, pi, io, anc)| (t, pi, io, anc))
}

fn hit_test_visible_knot(
    sk: &SketchDraftSession,
    cursor: Pos2,
    camera: &Camera,
    cam_gtf: &GlobalTransform,
    fallback_n: Vec3,
    sketch_cache: Option<&SketchEvalCache>,
) -> Option<(DraggedKnotTarget, Vec3)> {
    let valid_cache = sketch_cache.filter(|c| c.cached_data.as_ref() == Some(&sk.data));
    let owned_split_marks;
    let split_marks: &[(u64, usize, bool, Vec3, Vec3)] = if let Some(c) = valid_cache {
        &c.split_marks
    } else {
        owned_split_marks = sk.data.evaluate_split_mark_positions(fallback_n, 0.012);
        &owned_split_marks
    };
    let mut best: Option<(f32, DraggedKnotTarget, Vec3)> = None;

    // 1. Split edge knot markers (prioritized for dragging along the curve edge)
    for &(split_id, pt_idx, _is_perp, _pt_wp, marker_wp) in split_marks {
        if let Some(sp) = project_world_to_screen(camera, cam_gtf, marker_wp) {
            let d = sp.distance(cursor);
            // If contact split shares vertex position, leave direct vertex drag unless cursor sits clearly on edge marker
            let is_direct_vertex = !_is_perp
                && project_world_to_screen(camera, cam_gtf, _pt_wp)
                    .is_some_and(|vp| vp.distance(cursor) <= 9.0);
            if !is_direct_vertex && d <= 12.0 && best.as_ref().is_none_or(|b| d < b.0) {
                best = Some((
                    d,
                    DraggedKnotTarget::SplitMark {
                        split_id,
                        point_idx: pt_idx,
                    },
                    marker_wp,
                ));
            }
        }
    }

    // 2. Interior domain knots of Control Pt NURBS curves
    let owned_knots: Vec<(u64, Vec<(f32, usize, Vec3)>)>;
    let nurbs_knots: &[(u64, Vec<(f32, usize, Vec3)>)] = if let Some(c) = valid_cache {
        &c.nurbs_knots
    } else {
        let pts_w = sk.data.vec3_points();
        owned_knots = sk
            .data
            .segments
            .iter()
            .filter(|seg| seg.effective_kind() == CurvePrimitiveKind::BSplineNurbs)
            .map(|seg| (seg.id, evaluate_nurbs_knot_points(&pts_w, seg)))
            .collect();
        &owned_knots
    };
    for (seg_id, knots_v) in nurbs_knots {
        if knots_v.len() <= 2 {
            continue;
        }
        let u_min = knots_v.first().map(|k| k.0).unwrap_or(0.0);
        let u_max = knots_v.last().map(|k| k.0).unwrap_or(1.0);
        for &(u_val, _mult, kp) in knots_v {
            if (u_val - u_min).abs() <= 1e-4 || (u_val - u_max).abs() <= 1e-4 {
                continue;
            }
            if let Some(sp) = project_world_to_screen(camera, cam_gtf, kp) {
                let d = sp.distance(cursor);
                if d <= 11.0 && best.as_ref().is_none_or(|b| d < b.0) {
                    best = Some((
                        d,
                        DraggedKnotTarget::NurbsKnot {
                            seg_id: *seg_id,
                            current_u: u_val,
                        },
                        kp,
                    ));
                }
            }
        }
    }

    best.map(|(_, t, anc)| (t, anc))
}

/// Keeps `SketchDraftGizmoGroup` line width synced to the active edited entity's local/default edge width.
pub fn sync_draft_gizmo_config(
    tool: Res<ActiveToolState>,
    mut gizmo_store: ResMut<GizmoConfigStore>,
    items: Query<&CadSceneObject>,
) {
    let eff_w = tool
        .editing_entity()
        .and_then(|e| items.get(e).ok())
        .map_or(DEFAULT_EDGE_WIDTH_PX, |o| o.effective_edge_width());
    let (cfg, _) = gizmo_store.config_mut::<SketchDraftGizmoGroup>();
    if (cfg.line.width - eff_w).abs() > 1e-4 {
        cfg.line.width = eff_w;
    }
}

/// Draws active Sketch vertices/curves, Datum Plane wireframe previews, Snap reticle, & 3D Gizmos
/// using live primary theme color plus any local/global object overrides.
#[allow(clippy::too_many_arguments)]
pub fn draw_active_tool_overlays_and_gizmos(
    mut gizmos: Gizmos,
    mut draft_gizmos: Gizmos<SketchDraftGizmoGroup>,
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
    cam_query: Query<(&Camera, &GlobalTransform), With<MainViewportCamera>>,
    cam_state: Res<ViewportCameraState>,
    theme: Res<ShredderThemeState>,
    display: Res<ViewportDisplayState>,
    gate: Res<ViewportInputGate>,
    tool: Res<ActiveToolState>,
    mut sketch_cache: ResMut<SketchEvalCache>,
    items: Query<SceneSnapshotQueryItem<'_>>,
) {
    let Ok((_cam, cam_gtf)) = cam_query.single() else {
        return;
    };
    let win_h = windows.single().map(|w| w.height()).unwrap_or(800.0);
    let cam_pos = cam_gtf.translation();
    let cam_fwd = cam_gtf.rotation() * Vec3::NEG_Z;
    let cam_right = cam_gtf.rotation() * Vec3::X;
    let cam_up = cam_gtf.rotation() * Vec3::Y;

    let pal = ShredderPalette::for_theme_state(&theme);
    let primary_c = color32_to_srgba(pal.accent_primary, 1.0);
    let primary_hover_c = color32_to_srgba(pal.accent_primary_hover, 1.0);
    let default_vert_c = color32_to_srgba(
        if theme.light_mode {
            pal.accent_secondary
        } else {
            pal.text_primary
        },
        1.0,
    );
    let soft_wire_c = color32_to_srgba(lerp_color(pal.text_muted, pal.text_primary, 0.55), 0.72);

    let edit_obj: Option<&CadSceneObject> = tool
        .editing_entity()
        .and_then(|e| items.get(e).ok().map(|(_, obj, _, _, _, _, _, _, _)| obj));

    let active_edge_col = edit_obj
        .and_then(|o| o.edge_color_override)
        .map(|[r, g, b]| Color::srgb_u8(r, g, b))
        .unwrap_or(primary_c);
    let active_modes = edit_obj
        .map(|o| effective_view_modes(o, &display))
        .unwrap_or(crate::scene_objects::LocalViewModes {
            show_surfaces: display.show_surfaces,
            show_wireframe_edges: display.show_wireframe_edges,
            show_boundary_edges: display.show_boundary_edges,
            show_vertices: display.show_vertices,
        });

    // 1. Datum Plane live preview (wireframe outline, cross grid, normal vector)
    if tool.mode == BottomToolMode::Plane
        && let Some(ref pl) = tool.plane_draft
    {
        let (o, u, v, n) = pl.data.world_axes();
        let hx = pl.data.size[0].clamp(0.25, 200.0) * 0.5;
        let hy = pl.data.size[1].clamp(0.25, 200.0) * 0.5;
        let c0 = o - u * hx - v * hy;
        let c1 = o + u * hx - v * hy;
        let c2 = o + u * hx + v * hy;
        let c3 = o - u * hx + v * hy;
        let grid_col = active_edge_col.with_alpha(0.38);
        draft_gizmos.line(c0, c1, active_edge_col);
        draft_gizmos.line(c1, c2, active_edge_col);
        draft_gizmos.line(c2, c3, active_edge_col);
        draft_gizmos.line(c3, c0, active_edge_col);
        draft_gizmos.line(o - u * hx, o + u * hx, grid_col);
        draft_gizmos.line(o - v * hy, o + v * hy, grid_col);

        let px_w = world_per_pixel_at(
            o,
            cam_pos,
            cam_fwd,
            cam_state.orthographic,
            cam_state.distance,
            win_h,
        );
        draw_datum_plane_axes(&mut gizmos, o, u, v, cam_right, cam_up, px_w, primary_c);
        draw_gizmo_arrow(
            &mut gizmos,
            o,
            n,
            (px_w * 54.0).max(0.05),
            primary_hover_c,
            false,
        );
    }

    // 1b. Committed Datum Planes: local X, Y axes & centre point when visible in Sketch workspace
    if tool.in_edit_workspace() {
        for (e, obj, _, _, _, _, pl_opt, _, _) in &items {
            if !obj.visible || tool.is_editing_entity(e) {
                continue;
            }
            if let Some(pl_data) = pl_opt {
                let (o, u, v, _n) = pl_data.world_axes();
                let px_w = world_per_pixel_at(
                    o,
                    cam_pos,
                    cam_fwd,
                    cam_state.orthographic,
                    cam_state.distance,
                    win_h,
                );
                draw_datum_plane_axes(&mut gizmos, o, u, v, cam_right, cam_up, px_w, active_edge_col);
            }
        }
    }

    // 2. Active Sketch draft geometry (segments, chains, support frame, vertices, & clicked spline handles)
    if tool.mode == BottomToolMode::Sketch
        && let Some(ref sk) = tool.sketch_draft
    {
        if let Some((o, u, v, _)) = sk.data.support.frame() {
            let extent = 3.5_f32;
            let s0 = o - u * extent - v * extent;
            let s1 = o + u * extent - v * extent;
            let s2 = o + u * extent + v * extent;
            let s3 = o - u * extent + v * extent;
            let p_col = primary_c.with_alpha(0.42);
            gizmos.line(s0, s1, p_col);
            gizmos.line(s1, s2, p_col);
            gizmos.line(s2, s3, p_col);
            gizmos.line(s3, s0, p_col);
        }

        let constr_col = Color::srgba(0.28, 0.62, 0.98, 0.82);
        let fully_constrained_col = Color::srgb(0.18, 0.86, 0.44);
        let conflicting_col = Color::srgb(0.96, 0.28, 0.28);
        let sel_curve_col = Color::srgb(1.0, 0.72, 0.14);
        let sel_vert_col = Color::srgb(1.0, 0.56, 0.16);
        let draw_highlighted_segment =
            |giz: &mut Gizmos<'_, '_, SketchDraftGizmoGroup>,
             a: Vec3,
             b: Vec3,
             col: Color,
             px_w: f32| {
                let dir = (b - a).normalize_or_zero();
                let side = cam_fwd.cross(dir).normalize_or_zero();
                let off = side * (px_w * 1.15).max(1e-5);
                giz.line(a, b, col);
                if off.length_squared() > 0.0 {
                    giz.line(a + off, b + off, col.with_alpha(0.75));
                    giz.line(a - off, b - off, col.with_alpha(0.75));
                }
            };
        let base_vert_col = edit_obj
            .and_then(|o| o.vertex_color_override)
            .map(|[r, g, b]| Color::srgb_u8(r, g, b))
            .unwrap_or(default_vert_c);
        let base_vert_r = edit_obj.map_or(DEFAULT_VERTEX_RADIUS_PX, |o| o.effective_vertex_radius());

        let fallback_n = sk.data.support.frame().map(|(_, _, _, n)| n).unwrap_or(-cam_fwd);
        let sketch_px_w = world_per_pixel_at(
            cam_state.pivot,
            cam_pos,
            cam_fwd,
            cam_state.orthographic,
            cam_state.distance,
            win_h,
        );
        sketch_cache.ensure(tool.editing_entity(), &sk.data, fallback_n, sketch_px_w);
        let pts = &sketch_cache.points;
        let pt_statuses = &sketch_cache.solver_diagnostics.point_status;

        let draw_curves = active_modes.show_boundary_edges || sk.subtool == SketchSubtool::Draw;
        if draw_curves {
            for entry in &sketch_cache.eval_with_construction {
                let is_target_sel = match entry.target {
                    HandleTarget::Segment(gid) => {
                        sk.selected_group_ids.contains(&gid)
                            || sk.selected_edge_targets.iter().any(|t| {
                                matches!(t, EdgeFixTarget::CurveSegment(s) if *s == gid)
                            })
                            || sk
                                .data
                                .find_chain_of_segment(gid)
                                .is_some_and(|cid| sk.selected_chain_ids.contains(&cid))
                    }
                    HandleTarget::Chain(cid) => sk.selected_chain_ids.contains(&cid),
                    HandleTarget::SplitPiece {
                        split_id,
                        piece_idx,
                    } => {
                        sk.selection_focus == SketchSelectionFocus::Split(split_id)
                            || sk.selected_split_pieces.contains(&(split_id, piece_idx))
                            || sk.selected_edge_targets.iter().any(|t| {
                                matches!(
                                    t,
                                    EdgeFixTarget::SplitPiece {
                                        split_id: sid,
                                        piece_idx: pi
                                    } if *sid == split_id && *pi == piece_idx
                                )
                            })
                    }
                    HandleTarget::Trim(tid) => {
                        sk.selection_focus == SketchSelectionFocus::Trim(tid)
                    }
                    HandleTarget::Blend(bid) => {
                        sk.selection_focus == SketchSelectionFocus::Blend(bid)
                    }
                };
                // FreeCAD status color for non-construction geometry based on live solver diagnostics
                let status_curve_col = if entry.is_construction {
                    constr_col
                } else {
                    let dep_pts: Vec<usize> = match entry.target {
                        HandleTarget::Segment(gid) => sk
                            .data
                            .segments
                            .iter()
                            .find(|s| s.id == gid)
                            .map(|s| s.point_indices.clone())
                            .unwrap_or_default(),
                        HandleTarget::Chain(cid) => sk
                            .data
                            .chain_ordered_points(cid, pts)
                            .unwrap_or_default(),
                        HandleTarget::SplitPiece { split_id, .. } => sk
                            .data
                            .splits
                            .iter()
                            .find(|sp| sp.id == split_id)
                            .map(|sp| sp.split_points.clone())
                            .unwrap_or_default(),
                        _ => Vec::new(),
                    };
                    if dep_pts.is_empty() {
                        active_edge_col
                    } else if dep_pts
                        .iter()
                        .any(|&pi| pt_statuses.get(pi) == Some(&PointConstraintStatus::Conflicting))
                    {
                        conflicting_col
                    } else if dep_pts.iter().all(|&pi| {
                        pt_statuses.get(pi) == Some(&PointConstraintStatus::FullyConstrained)
                    }) {
                        fully_constrained_col
                    } else {
                        active_edge_col
                    }
                };
                if entry.is_construction {
                    let draw_col = if is_target_sel { sel_curve_col } else { constr_col };
                    let dot_step = (sketch_px_w * 18.0).max(1e-4);
                    let dot_len = (sketch_px_w * 6.5).max(1e-5);
                    let mut arc_pos = 0.0_f32;
                    for w in entry.polyline.windows(2) {
                        let ab = w[1] - w[0];
                        let seg_len = ab.length();
                        if seg_len <= 1e-6 {
                            continue;
                        }
                        let step = dot_step.max(seg_len * 0.005);
                        let len = dot_len.min(step * 0.52);
                        let dir = ab / seg_len;
                        let seg_end_arc = arc_pos + seg_len;
                        let first_k = (arc_pos / step).floor().max(0.0) as usize;
                        let mut s = first_k as f32 * step;
                        while s < seg_end_arc {
                            let local_start = (s - arc_pos).max(0.0);
                            let local_end = (s + len - arc_pos).min(seg_len);
                            if local_end > local_start + 1e-6 {
                                let p0 = w[0] + dir * local_start;
                                let p1 = w[0] + dir * local_end;
                                if is_target_sel {
                                    draw_highlighted_segment(
                                        &mut draft_gizmos,
                                        p0,
                                        p1,
                                        draw_col,
                                        sketch_px_w,
                                    );
                                } else {
                                    draft_gizmos.line(p0, p1, draw_col);
                                }
                            }
                            s += step;
                        }
                        arc_pos = seg_end_arc;
                    }
                } else {
                    let c = if is_target_sel {
                        sel_curve_col
                    } else {
                        status_curve_col
                    };
                    for w in entry.polyline.windows(2) {
                        if is_target_sel {
                            draw_highlighted_segment(
                                &mut draft_gizmos,
                                w[0],
                                w[1],
                                c,
                                sketch_px_w,
                            );
                        } else {
                            draft_gizmos.line(w[0], w[1], c);
                        }
                    }
                }
            }

            // Highlight individually picked straight/construction edges in `selected_edge_targets` (for Edge Fix / H / V / Parallel / Perp)
            let edge_pick_col = Color::srgb(0.24, 0.78, 0.96);
            for &target in &sk.selected_edge_targets {
                if let Some((ia, ib)) = sk.data.resolve_edge_fix_target_endpoints(target)
                    && let (Some(&pa), Some(&pb)) = (pts.get(ia), pts.get(ib))
                {
                    draw_highlighted_segment(&mut draft_gizmos, pa, pb, edge_pick_col, sketch_px_w);
                }
            }
        }

        // Dotted CAD construction lines connecting points inside ANY non-Curviline group
        // (Bezier, Control-Pt NURBS, Fit Point Spline, Arc, Circle/Ellipse, and even None point groups)
        // so group connectivity is always visible AND each segment can be clicked directly for constraints!
        for seg in &sk.data.segments {
            if seg.point_indices.len() < 2 {
                continue;
            }
            let ek = seg.effective_kind();
            if matches!(ek, CurvePrimitiveKind::Line | CurvePrimitiveKind::Polyline) {
                continue;
            }
            let grp_sel = sk.selected_group_ids.contains(&seg.id)
                || sk.selection_focus == SketchSelectionFocus::Group(seg.id);
            let base_c = if theme.is_dark() {
                if grp_sel {
                    Color::srgba(0.68, 0.78, 0.94, 0.68)
                } else {
                    Color::srgba(0.56, 0.64, 0.78, 0.44)
                }
            } else if grp_sel {
                Color::srgba(0.22, 0.36, 0.56, 0.68)
            } else {
                Color::srgba(0.32, 0.40, 0.52, 0.44)
            };
            let n = seg.point_indices.len();
            let edge_pairs: Vec<(usize, usize)> =
                if matches!(ek, CurvePrimitiveKind::Circle | CurvePrimitiveKind::Ellipse) && n == 3 {
                    vec![
                        (seg.point_indices[0], seg.point_indices[1]),
                        (seg.point_indices[0], seg.point_indices[2]),
                    ]
                } else {
                    let count = if seg.closed { n } else { n - 1 };
                    (0..count)
                        .map(|ei| (seg.point_indices[ei], seg.point_indices[(ei + 1) % n]))
                        .collect()
                };
            for (ei, (ia, ib)) in edge_pairs.into_iter().enumerate() {
                let (Some(&pa), Some(&pb)) = (pts.get(ia), pts.get(ib)) else {
                    continue;
                };
                let is_edge_sel = sk.selected_edge_targets.iter().any(|t| {
                    matches!(
                        t,
                        EdgeFixTarget::SegmentEdge { seg_id, edge_idx }
                            if *seg_id == seg.id && *edge_idx == ei
                    )
                });
                if !is_edge_sel {
                    draw_dotted_construction_line(&mut gizmos, pa, pb, base_c, sketch_px_w);
                }
            }
        }

        // Fixed NURBS knot markers drawn directly along Control Pt NURBS curves (draggable & snappable!)
        let knot_col = Color::srgb(0.95, 0.78, 0.22);
        for (seg_id, knots_v) in &sketch_cache.nurbs_knots {
            let seg_sel = sk.selected_group_ids.contains(seg_id)
                || sk.selection_focus == SketchSelectionFocus::Group(*seg_id);
            let k_col = if seg_sel {
                knot_col
            } else {
                knot_col.with_alpha(0.75)
            };
            for &(u_val, mult, kp) in knots_v {
                let is_dragged_knot = matches!(
                    tool.knot_drag.as_ref().map(|d| &d.target),
                    Some(DraggedKnotTarget::NurbsKnot { seg_id: d_sid, current_u })
                        if *d_sid == *seg_id && (*current_u - u_val).abs() < 1e-3
                );
                let px_w = world_per_pixel_at(
                    kp,
                    cam_pos,
                    cam_fwd,
                    cam_state.orthographic,
                    cam_state.distance,
                    win_h,
                );
                let size_px = if is_dragged_knot {
                    6.5
                } else if mult > 1 {
                    5.2
                } else {
                    4.2
                };
                let r = (px_w * size_px).max(1e-5);
                let draw_c = if is_dragged_knot {
                    sel_vert_col
                } else {
                    k_col
                };
                gizmos.line(kp - cam_right * r, kp + cam_up * r, draw_c);
                gizmos.line(kp + cam_up * r, kp + cam_right * r, draw_c);
                gizmos.line(kp + cam_right * r, kp - cam_up * r, draw_c);
                gizmos.line(kp - cam_up * r, kp - cam_right * r, draw_c);
            }
        }

        // Split perpendicular dashed guidelines (thin dashed, NOT dotted!) & draggable Split knot markers
        let split_mark_col = Color::srgb(0.28, 0.86, 0.96);
        for &(split_id, pt_idx, is_perp, pt_wp, marker_wp) in &sketch_cache.split_marks {
            if is_perp {
                let ab = marker_wp - pt_wp;
                let total_len = ab.length();
                if total_len > 1e-5 {
                    let dir = ab / total_len;
                    let dash_step = (sketch_px_w * 15.0).max(total_len * 0.025).max(1e-4);
                    let dash_len = (sketch_px_w * 9.0).min(dash_step * 0.65).max(1e-5);
                    let mut s = 0.0_f32;
                    let guide_col = active_edge_col.with_alpha(0.65);
                    while s < total_len {
                        let s1 = (s + dash_len).min(total_len);
                        gizmos.line(pt_wp + dir * s, pt_wp + dir * s1, guide_col);
                        s += dash_step;
                    }
                }
            }
            let is_dragged = matches!(
                tool.knot_drag.as_ref().map(|d| &d.target),
                Some(DraggedKnotTarget::SplitMark { split_id: sid, point_idx: pi })
                    if *sid == split_id && *pi == pt_idx
            );
            let m_col = if is_dragged { sel_vert_col } else { split_mark_col };
            let px_w = world_per_pixel_at(
                marker_wp,
                cam_pos,
                cam_fwd,
                cam_state.orthographic,
                cam_state.distance,
                win_h,
            );
            let r = (px_w * if is_dragged { 6.2 } else { 4.8 }).max(1e-5);
            gizmos.line(marker_wp - cam_right * r, marker_wp + cam_up * r, m_col);
            gizmos.line(marker_wp + cam_up * r, marker_wp + cam_right * r, m_col);
            gizmos.line(marker_wp + cam_right * r, marker_wp - cam_up * r, m_col);
            gizmos.line(marker_wp - cam_up * r, marker_wp - cam_right * r, m_col);
        }

        // When moving a point/handle/knot with the mouse, temporarily unhide ALL points (including control points)
        // of all other visible sketches so users can snap to them cleanly; hide immediately on release.
        let moving_with_mouse = tool.gizmo_drag.is_some()
            || tool.handle_drag.is_some()
            || tool.knot_drag.is_some()
            || tool.modal.is_some();
        if moving_with_mouse {
            let other_pt_col = Color::srgb(0.38, 0.86, 1.0).with_alpha(0.85);
            for (e, obj, tf, _, _, sk_opt, _, _, _) in &items {
                if !obj.visible || Some(e) == tool.editing_entity() {
                    continue;
                }
                if let Some(other_sk) = sk_opt {
                    let m = tf.to_matrix();
                    for &arr in &other_sk.points {
                        let wp = m.transform_point3(Vec3::from_array(arr));
                        let px_w = world_per_pixel_at(
                            wp,
                            cam_pos,
                            cam_fwd,
                            cam_state.orthographic,
                            cam_state.distance,
                            win_h,
                        );
                        let r = (px_w * 4.4).max(1e-5);
                        draw_screen_circle_3d(&mut gizmos, wp, cam_right, cam_up, r, other_pt_col);
                    }
                }
            }
        }

        // Softer Bezier handles displayed ONLY for clicked Spline fit points!
        let soft_handle_col = color32_to_srgba(
            lerp_color(pal.text_muted, pal.text_primary, 0.55),
            0.78,
        );
        let active_handle_col = sel_vert_col;
        let visible_handles = collect_visible_spline_handles(sk, pts);
        for (target, pi, anchor, h_in, h_out) in visible_handles {
            for (is_out, knob) in [(false, h_in), (true, h_out)] {
                let is_drag = tool.handle_drag.as_ref().is_some_and(|hd| {
                    hd.target == target && hd.point_idx == pi && hd.is_out == is_out
                });
                let is_sel_handle = sk.selection_focus == SketchSelectionFocus::Handle
                    && sk.selected_handle.is_some_and(|sh| {
                        sh.target == target && sh.point_idx == pi && sh.is_out == is_out
                    });
                let col = if is_drag || is_sel_handle {
                    active_handle_col
                } else {
                    soft_handle_col
                };
                gizmos.line(anchor, knob, col.with_alpha(0.65));
                let knob_r = (sketch_px_w * if is_sel_handle { 5.8 } else { 4.5 }).max(1e-5);
                draw_screen_circle_3d(&mut gizmos, knob, cam_right, cam_up, knob_r, col);
                if is_sel_handle {
                    draw_screen_circle_3d(
                        &mut gizmos,
                        knob,
                        cam_right,
                        cam_up,
                        knob_r * 1.45,
                        Color::srgb(1.0, 0.85, 0.25),
                    );
                }
            }
        }

        for (idx, &p) in pts.iter().enumerate() {
            let px_w = world_per_pixel_at(
                p,
                cam_pos,
                cam_fwd,
                cam_state.orthographic,
                cam_state.distance,
                win_h,
            );
            let is_sel = sk.selected_points.contains(&idx)
                || sk.selected_anchors.contains(&ConstraintAnchor::Point(idx));
            let is_pinned = sk.data.is_point_pinned(idx);
            let st = pt_statuses
                .get(idx)
                .copied()
                .unwrap_or(PointConstraintStatus::Free);
            let col = if is_sel {
                sel_vert_col
            } else if st == PointConstraintStatus::Conflicting {
                conflicting_col
            } else if st == PointConstraintStatus::FullyConstrained {
                fully_constrained_col
            } else if is_pinned {
                primary_c
            } else {
                base_vert_col
            };
            let r = (px_w * if is_sel { base_vert_r + 2.2 } else { base_vert_r }).max(1e-5);
            draw_screen_circle_3d(&mut gizmos, p, cam_right, cam_up, r, col);
            if is_pinned && !is_sel {
                draw_screen_circle_3d(
                    &mut gizmos,
                    p,
                    cam_right,
                    cam_up,
                    r * 1.35,
                    col.with_alpha(0.75),
                );
            }
            if is_sel {
                draw_screen_circle_3d(
                    &mut gizmos,
                    p,
                    cam_right,
                    cam_up,
                    r * 1.42,
                    Color::srgb(1.0, 0.85, 0.25),
                );
            }
        }

        // Parametric Dimension & Angle Constraint 3D arrows / arcs + Ruler origin markers
        if sk.subtool == SketchSubtool::Ruler {
            let draw_origin_ring = |giz: &mut Gizmos, pos: Vec3, anchor: ConstraintAnchor, col: Color| {
                let px_w = world_per_pixel_at(
                    pos,
                    cam_pos,
                    cam_fwd,
                    cam_state.orthographic,
                    cam_state.distance,
                    win_h,
                );
                let is_sel = sk.selected_anchors.contains(&anchor);
                let r = (px_w * if is_sel { 8.5 } else { 6.2 }).max(1e-5);
                let c = if is_sel { sel_vert_col } else { col };
                draw_screen_circle_3d(giz, pos, cam_right, cam_up, r, c);
                if is_sel {
                    draw_screen_circle_3d(giz, pos, cam_right, cam_up, r * 1.4, Color::srgb(1.0, 0.85, 0.25));
                }
                giz.line(pos - cam_right * (r * 0.6), pos + cam_right * (r * 0.6), c);
                giz.line(pos - cam_up * (r * 0.6), pos + cam_up * (r * 0.6), c);
            };
            draw_origin_ring(
                &mut gizmos,
                Vec3::ZERO,
                ConstraintAnchor::WorldOrigin,
                Color::srgb(1.0, 0.78, 0.14),
            );
            if let Some((plane_o, ..)) = sk.data.support.frame()
                && plane_o.distance_squared(Vec3::ZERO) > 1e-4
            {
                draw_origin_ring(
                    &mut gizmos,
                    plane_o,
                    ConstraintAnchor::PlaneOrigin,
                    Color::srgb(0.24, 0.88, 0.98),
                );
            }
        }
        for ext in &sk.selected_external_blends {
            let px_w = world_per_pixel_at(
                ext.world_anchor,
                cam_pos,
                cam_fwd,
                cam_state.orthographic,
                cam_state.distance,
                win_h,
            );
            let r = (px_w * 7.5).max(1e-5);
            draw_screen_circle_3d(&mut gizmos, ext.world_anchor, cam_right, cam_up, r, Color::srgb(0.24, 0.92, 0.64));
            draw_screen_circle_3d(&mut gizmos, ext.world_anchor, cam_right, cam_up, r * 1.38, Color::srgb(1.0, 0.85, 0.25));
        }

        // 2a-bis. FreeCAD Sketcher Workbench-style Prominent Local U/V Axes & Origin Crosshair (always visible on Datum/Work Plane)
        //         + Local (U, V) Gridlines (rendered and snappable ONLY when `plane_grid_visible` is toggled ON).
        if let Some((po, pu, pv, pn)) = sk.data.support.frame() {
            let is_custom = matches!(sk.data.support, SketchPlaneSupport::CustomPlane { .. });
            let px_w = world_per_pixel_at(
                po,
                cam_pos,
                cam_fwd,
                cam_state.orthographic,
                cam_state.distance,
                win_h,
            );
            // Unified adaptive local grid step matching `compute_scene_snap` and gridline picking
            let step = visible_grid_step_for_scale(cam_state.active_grid_view_scale()).max(1e-4);

            if is_custom && sk.plane_grid_visible {
                // Center local grid around camera pivot projected onto the Datum Plane
                let focus_proj = cam_state.pivot - pn * (cam_state.pivot - po).dot(pn);
                let fc_u = ((focus_proj - po).dot(pu) / step).round() as i32;
                let fc_v = ((focus_proj - po).dot(pv) / step).round() as i32;
                let half_cells = 16_i32;
                let span = half_cells as f32 * step;
                let minor_col = if theme.is_dark() {
                    Color::srgba(0.68, 0.78, 0.94, 0.14)
                } else {
                    Color::srgba(0.18, 0.28, 0.44, 0.14)
                };
                let major_col = if theme.is_dark() {
                    Color::srgba(0.76, 0.86, 1.0, 0.29)
                } else {
                    Color::srgba(0.14, 0.24, 0.42, 0.28)
                };
                let center_u = po + pu * (fc_u as f32 * step);
                let center_v = po + pv * (fc_v as f32 * step);
                let u_min = center_u - pu * span;
                let u_max = center_u + pu * span;
                let v_min = center_v - pv * span;
                let v_max = center_v + pv * span;

                for k in (fc_u - half_cells)..=(fc_u + half_cells) {
                    if k == 0 {
                        continue;
                    }
                    let c = if k % 5 == 0 { major_col } else { minor_col };
                    let off = pu * (k as f32 * step);
                    gizmos.line(v_min + off, v_max + off, c);
                }
                for k in (fc_v - half_cells)..=(fc_v + half_cells) {
                    if k == 0 {
                        continue;
                    }
                    let c = if k % 5 == 0 { major_col } else { minor_col };
                    let off = pv * (k as f32 * step);
                    gizmos.line(u_min + off, u_max + off, c);
                }
            }

            // Prominent Local U (Red) and Local V (Green) principal axes + Local Origin Crosshair
            let axis_span = (px_w * 260.0).max(step * 14.0);
            let u_col = Color::srgba(0.95, 0.30, 0.30, if is_custom { 0.88 } else { 0.55 });
            let v_col = Color::srgba(0.24, 0.84, 0.42, if is_custom { 0.88 } else { 0.55 });
            gizmos.line(po - pu * axis_span, po + pu * axis_span, u_col);
            gizmos.line(po - pv * axis_span, po + pv * axis_span, v_col);

            // Origin ring & tick arrows on +U and +V
            let orig_r = (px_w * 5.8).max(1e-4);
            let orig_sel = sk.selected_anchors.contains(&ConstraintAnchor::PlaneOrigin);
            let orig_col = if orig_sel {
                Color::srgba(0.22, 0.92, 1.0, 0.98)
            } else {
                Color::srgba(0.98, 0.82, 0.24, 0.92)
            };
            draw_screen_circle_3d(&mut gizmos, po, cam_right, cam_up, orig_r, orig_col);
            if orig_sel {
                draw_screen_circle_3d(&mut gizmos, po, cam_right, cam_up, orig_r * 1.55, orig_col);
            }
            let arrow_tip = (px_w * 36.0).max(step * 1.4);
            let ah = (px_w * 5.5).max(step * 0.18);
            gizmos.line(po + pu * arrow_tip, po + pu * (arrow_tip - ah) + pv * (ah * 0.5), u_col);
            gizmos.line(po + pu * arrow_tip, po + pu * (arrow_tip - ah) - pv * (ah * 0.5), u_col);
            gizmos.line(po + pv * arrow_tip, po + pv * (arrow_tip - ah) + pu * (ah * 0.5), v_col);
            gizmos.line(po + pv * arrow_tip, po + pv * (arrow_tip - ah) - pu * (ah * 0.5), v_col);
        }

        // Highlight World Origin if selected in 3D/Datum sketch mode
        if sk.selected_anchors.contains(&ConstraintAnchor::WorldOrigin) {
            let px_w = world_per_pixel_at(
                Vec3::ZERO,
                cam_pos,
                cam_fwd,
                cam_state.orthographic,
                cam_state.distance,
                win_h,
            );
            let r = (px_w * 6.5).max(1e-4);
            let c = Color::srgba(0.22, 0.92, 1.0, 0.98);
            draw_screen_circle_3d(&mut gizmos, Vec3::ZERO, cam_right, cam_up, r, c);
            draw_screen_circle_3d(&mut gizmos, Vec3::ZERO, cam_right, cam_up, r * 1.5, c);
        }

        // Subtle, eye-friendly dashed accent highlight for any explicitly selected Local/Global Axis or Gridline
        for &et in &sk.selected_edge_targets {
            if matches!(
                et,
                EdgeFixTarget::LocalDatumAxis(_)
                    | EdgeFixTarget::GlobalAxis(_)
                    | EdgeFixTarget::GridLine { .. }
            ) && let Some((line_o, line_d)) = sk.resolve_linear_edge_fix_target(et)
            {
                let anchor_pt = line_o + line_d * (cam_state.pivot - line_o).dot(line_d);
                let px_w = world_per_pixel_at(
                    anchor_pt,
                    cam_pos,
                    cam_fwd,
                    cam_state.orthographic,
                    cam_state.distance,
                    win_h,
                );
                let span = (px_w * 200.0).max(sk.last_grid_step * 10.0);
                let hi_col = if theme.is_dark() {
                    Color::srgba(0.36, 0.72, 0.96, 0.64)
                } else {
                    Color::srgba(0.14, 0.48, 0.84, 0.68)
                };
                let start = anchor_pt - line_d * span;
                let total = span * 2.0;
                let dash_step = (px_w * 14.0).max(total * 0.018).max(1e-4);
                let dash_len = (px_w * 7.5).min(dash_step * 0.58).max(1e-5);
                let mut s = 0.0_f32;
                while s < total {
                    let s1 = (s + dash_len).min(total);
                    gizmos.line(start + line_d * s, start + line_d * s1, hi_col);
                    s += dash_step;
                }
            }
        }

        // 2b. Pro 3D Sketching Triad, Active Plane Patch, Axis Lock / Auto-Ortho Guide Ray,
        //     Polyline Rubber-Band, Tangent Arc preview, and 3D Fillet / Chamfer corner preview.
        if sk.subtool == SketchSubtool::Draw {
            let draw_anchor = sk.active_draw_anchor();

            // Free 3D Sketch Triad & translucent 3x3 active plane mini-grid patch
            if sk.data.support.frame().is_none()
                && !matches!(
                    sk.draw_tool,
                    DrawToolKind::Fillet | DrawToolKind::Chamfer | DrawToolKind::Split
                )
            {
                let triad_o = draw_anchor.unwrap_or(Vec3::ZERO);
                let px_w = world_per_pixel_at(
                    triad_o,
                    cam_pos,
                    cam_fwd,
                    cam_state.orthographic,
                    cam_state.distance,
                    win_h,
                );
                let cell = (px_w * 16.0).max(0.04);
                let half = cell * 1.5;
                let (pu, pv, _) = sk.free_3d_plane.axes();
                let plane_col = sk.free_3d_plane.color();
                let border_col = plane_col.with_alpha(0.55);
                let grid_col = plane_col.with_alpha(0.24);
                let p00 = triad_o - pu * half - pv * half;
                let p10 = triad_o + pu * half - pv * half;
                let p11 = triad_o + pu * half + pv * half;
                let p01 = triad_o - pu * half + pv * half;
                gizmos.line(p00, p10, border_col);
                gizmos.line(p10, p11, border_col);
                gizmos.line(p11, p01, border_col);
                gizmos.line(p01, p00, border_col);
                for k in [-0.5_f32, 0.5_f32] {
                    let off = cell * k;
                    gizmos.line(triad_o + pu * off - pv * half, triad_o + pu * off + pv * half, grid_col);
                    gizmos.line(triad_o + pv * off - pu * half, triad_o + pv * off + pu * half, grid_col);
                }
                let stub_len = (px_w * 34.0).max(0.08);
                for ax in [AxisDir::X, AxisDir::Y, AxisDir::Z] {
                    let is_active = sk.draw_axis_lock == Some(ax)
                        || sk.draw_ortho_inferred == Some(ax);
                    let in_plane = ax == sk.free_3d_plane.u_axis_dir()
                        || ax == sk.free_3d_plane.v_axis_dir();
                    let len = if is_active {
                        stub_len * 1.32
                    } else if in_plane {
                        stub_len
                    } else {
                        stub_len * 0.68
                    };
                    let alpha = if is_active {
                        0.98
                    } else if in_plane {
                        0.82
                    } else {
                        0.42
                    };
                    let col = ax.color().with_alpha(alpha);
                    gizmos.line(triad_o, triad_o + ax.unit() * len, col);
                }
            }

            // Explicit X/Y/Z Axis Lock or Subtle Auto-Ortho Inference Guide Ray (respects Datum Plane local U/V!)
            if let (Some(anchor), Some(ax)) =
                (draw_anchor, sk.draw_axis_lock.or(sk.draw_ortho_inferred))
            {
                let px_w = world_per_pixel_at(
                    anchor,
                    cam_pos,
                    cam_fwd,
                    cam_state.orthographic,
                    cam_state.distance,
                    win_h,
                );
                let ray_half = (px_w * 420.0).max(4.0);
                let locked = sk.draw_axis_lock == Some(ax);
                let ray_col = ax.color().with_alpha(if locked { 0.85 } else { 0.45 });
                let dir = sk.axis_dir_vector(ax);
                gizmos.line(anchor - dir * ray_half, anchor + dir * ray_half, ray_col);
            }

            // Polyline Live Rubber-Band Segment Preview
            if sk.draw_tool == DrawToolKind::Polyline
                && sk.active_draw_group.is_some()
                && let (Some(anchor), Some(snap)) = (draw_anchor, tool.snap_hover)
                && snap.world_pos.distance_squared(anchor) > 1e-8
            {
                let line_col = sk
                    .draw_axis_lock
                    .or(sk.draw_ortho_inferred)
                    .map(|ax| ax.color())
                    .unwrap_or(primary_c.with_alpha(0.92));
                draw_highlighted_segment(
                    &mut draft_gizmos,
                    anchor,
                    snap.world_pos,
                    line_col,
                    sketch_px_w,
                );
            }

            // Chained Tangent Arc Live Preview (directly continuing off active polyline)
            if sk.draw_tool == DrawToolKind::TangentArc
                && sk.draw_shape_stage.is_none()
                && let Some((_, start, tan)) = sk.active_draw_tangent()
                && let Some(snap) = tool.snap_hover
            {
                let px_w = world_per_pixel_at(
                    start,
                    cam_pos,
                    cam_fwd,
                    cam_state.orthographic,
                    cam_state.distance,
                    win_h,
                );
                let tan_len = (px_w * 48.0).max(0.12);
                gizmos.line(
                    start,
                    start + tan * tan_len,
                    active_edge_col.with_alpha(0.65),
                );
                if let Some((mid, _)) =
                    SketchData::compute_tangent_arc_midpoint(start, tan, snap.world_pos)
                {
                    let arc_pts =
                        crate::cad_sketch::sample_three_point_arc(start, mid, snap.world_pos, 32);
                    for w in arc_pts.windows(2) {
                        draw_highlighted_segment(
                            &mut draft_gizmos,
                            w[0],
                            w[1],
                            primary_c.with_alpha(0.92),
                            sketch_px_w,
                        );
                    }
                }
            }

            // Interactive 3D Fillet / Chamfer Corner Hover Preview
            if matches!(sk.draw_tool, DrawToolKind::Fillet | DrawToolKind::Chamfer)
                && let Some(ref cp) = sk.hovered_corner
            {
                let px_w = world_per_pixel_at(
                    cp.corner_pos,
                    cam_pos,
                    cam_fwd,
                    cam_state.orthographic,
                    cam_state.distance,
                    win_h,
                );
                let trim_col = Color::srgb(0.96, 0.34, 0.36).with_alpha(0.65);
                let preview_col = Color::srgb(0.18, 0.90, 0.56);
                gizmos.line(cp.trim_a, cp.corner_pos, trim_col);
                gizmos.line(cp.corner_pos, cp.trim_b, trim_col);
                draw_screen_circle_3d(
                    &mut gizmos,
                    cp.corner_pos,
                    cam_right,
                    cam_up,
                    (px_w * 8.0).max(1e-5),
                    Color::srgb(1.0, 0.78, 0.16),
                );
                for end_pt in [cp.trim_a, cp.trim_b] {
                    draw_screen_circle_3d(
                        &mut gizmos,
                        end_pt,
                        cam_right,
                        cam_up,
                        (px_w * 4.6).max(1e-5),
                        preview_col,
                    );
                }
                for w in cp.arc_samples.windows(2) {
                    draw_highlighted_segment(
                        &mut draft_gizmos,
                        w[0],
                        w[1],
                        preview_col,
                        sketch_px_w,
                    );
                }
            }

            // Interactive Split Knife Live Cut Preview (glowing perpendicular cut line + target ring)
            if sk.draw_tool == DrawToolKind::Split
                && let Some(cut) = sk.hovered_split_cut
            {
                let px_w = world_per_pixel_at(
                    cut.world_pos,
                    cam_pos,
                    cam_fwd,
                    cam_state.orthographic,
                    cam_state.distance,
                    win_h,
                );
                let cut_col = if cut.snapped_mid {
                    Color::srgb(0.20, 0.94, 0.72)
                } else {
                    Color::srgb(0.98, 0.36, 0.78)
                };
                let plane_n = sk
                    .data
                    .support
                    .frame()
                    .map(|(_, _, _, n)| n)
                    .unwrap_or(-cam_fwd);
                let perp = plane_n
                    .cross(cut.tangent)
                    .try_normalize()
                    .unwrap_or(cam_up);
                let arm = (px_w * 15.0).max(1e-4);
                let ring_r = (px_w * 6.5).max(1e-4);
                gizmos.line(cut.world_pos - perp * arm, cut.world_pos + perp * arm, cut_col);
                draw_screen_circle_3d(&mut gizmos, cut.world_pos, cam_right, cam_up, ring_r, cut_col);
                draw_screen_circle_3d(
                    &mut gizmos,
                    cut.world_pos,
                    cam_right,
                    cam_up,
                    ring_r * 1.45,
                    Color::srgb(1.0, 0.85, 0.25),
                );
            }
        }

        // Highlight hovered Split piece from the Split controls panel in 3D viewport
        if let Some((h_sid, h_pi)) = sk.hovered_split_piece {
            let piece_poly = sk
                .data
                .evaluate_split_piece_polyline(h_sid, h_pi, fallback_n);
            let hi_col = Color::srgb(1.0, 0.84, 0.18);
            for w in piece_poly.windows(2) {
                draw_highlighted_segment(&mut draft_gizmos, w[0], w[1], hi_col, sketch_px_w * 1.35);
            }
        }

        // Crisp 90-degree right-angle corner indicator at the midpoint of every 3-point Circle/Ellipse
        for seg in &sk.data.segments {
            if matches!(seg.kind, CurvePrimitiveKind::Circle | CurvePrimitiveKind::Ellipse)
                && seg.point_indices.len() == 3
            {
                let (ic, i1, i2) = (seg.point_indices[0], seg.point_indices[1], seg.point_indices[2]);
                if let (Some(&pc), Some(&p1), Some(&p2)) = (
                    sk.data.points.get(ic),
                    sk.data.points.get(i1),
                    sk.data.points.get(i2),
                ) {
                    let c = Vec3::from_array(pc);
                    let u_v = Vec3::from_array(p1) - c;
                    let v_v = Vec3::from_array(p2) - c;
                    let r1 = u_v.length();
                    let r2 = v_v.length();
                    if r1 > 1e-4 && r2 > 1e-4 {
                        let u = u_v / r1;
                        let v = v_v / r2;
                        let px = world_per_pixel_at(
                            c,
                            cam_pos,
                            cam_fwd,
                            cam_state.orthographic,
                            cam_state.distance,
                            win_h,
                        );
                        let sq = (px * 10.0).min(r1.min(r2) * 0.35).max(1e-4);
                        let a = c + u * sq;
                        let b = c + v * sq;
                        let corner = a + v * sq;
                        let col = active_edge_col.with_alpha(0.65);
                        gizmos.line(a, corner, col);
                        gizmos.line(b, corner, col);
                    }
                }
            }
        }

        if let Some(ref stage) = sk.draw_shape_stage
            && let Some(snap) = tool.snap_hover
        {
            let prev_col = primary_c.with_alpha(0.88);
            let guide_col = active_edge_col.with_alpha(0.75);
            let draw_cross = |giz: &mut Gizmos, c: Vec3| {
                let px = world_per_pixel_at(
                    c,
                    cam_pos,
                    cam_fwd,
                    cam_state.orthographic,
                    cam_state.distance,
                    win_h,
                );
                let arm = (px * 7.0).max(1e-5);
                giz.line(c - cam_right * arm, c + cam_right * arm, guide_col);
                giz.line(c - cam_up * arm, c + cam_up * arm, guide_col);
            };
            match *stage {
                DrawShapeStage::CircleRadius1 {
                    center,
                    plane_normal,
                } => {
                    draw_cross(&mut gizmos, center);
                    let cur = sk.data.support.project_point(snap.world_pos);
                    let u_vec = cur - center;
                    let r1 = u_vec.length();
                    if r1 >= 1e-4 {
                        let u = u_vec / r1;
                        let v = plane_normal.cross(u).try_normalize().unwrap_or_else(|| {
                            let alt = if u.y.abs() < 0.9 { Vec3::Y } else { Vec3::X };
                            alt.cross(u).normalize()
                        });
                        let p2_auto = center + v * r1;
                        // Perpendicular L-polyline preview (P1 — C — P2)
                        gizmos.line(center, cur, guide_col);
                        gizmos.line(center, p2_auto, guide_col.with_alpha(0.55));
                        draw_cross(&mut gizmos, cur);
                        // 90° corner indicator at center
                        let px = world_per_pixel_at(
                            center,
                            cam_pos,
                            cam_fwd,
                            cam_state.orthographic,
                            cam_state.distance,
                            win_h,
                        );
                        let sq = (px * 10.0).min(r1 * 0.35).max(1e-4);
                        gizmos.line(center + u * sq, center + u * sq + v * sq, guide_col);
                        gizmos.line(center + v * sq, center + u * sq + v * sq, guide_col);
                        // Full live Circle preview passing through P1 and P2_auto
                        let steps = 56usize;
                        for i in 0..steps {
                            let t0 = std::f32::consts::TAU * (i as f32 / steps as f32);
                            let t1 = std::f32::consts::TAU * ((i + 1) as f32 / steps as f32);
                            let p0 = center + (u * t0.cos() + v * t0.sin()) * r1;
                            let p1_s = center + (u * t1.cos() + v * t1.sin()) * r1;
                            gizmos.line(p0, p1_s, prev_col);
                        }
                    }
                }
                DrawShapeStage::CircleRadius2 {
                    center,
                    p1,
                    plane_normal,
                } => {
                    draw_cross(&mut gizmos, center);
                    draw_cross(&mut gizmos, p1);
                    let u_vec = p1 - center;
                    let r1 = u_vec.length();
                    if r1 >= 1e-4 {
                        let u = u_vec / r1;
                        let (p2, snapped_eq) = sk.live_circle_p2_preview.unwrap_or_else(|| {
                            resolve_circle_p2_point(
                                sk,
                                center,
                                p1,
                                plane_normal,
                                None,
                                Some(&snap),
                                false,
                            )
                        });
                        let v_vec = p2 - center;
                        let r2 = v_vec.length().max(1e-4);
                        let v = (v_vec - u * v_vec.dot(u))
                            .try_normalize()
                            .unwrap_or_else(|| plane_normal.cross(u).normalize_or_zero());
                        let eq_col = Color::srgb(0.18, 0.88, 0.48);
                        let leg2_col = if snapped_eq { eq_col } else { guide_col };
                        // Perpendicular L-polyline (P1 — C — P2)
                        gizmos.line(center, p1, guide_col);
                        gizmos.line(center, p2, leg2_col);
                        draw_cross(&mut gizmos, p2);
                        // 90° corner indicator at center
                        let px = world_per_pixel_at(
                            center,
                            cam_pos,
                            cam_fwd,
                            cam_state.orthographic,
                            cam_state.distance,
                            win_h,
                        );
                        let sq = (px * 10.0).min(r1.min(r2) * 0.35).max(1e-4);
                        gizmos.line(center + u * sq, center + u * sq + v * sq, leg2_col);
                        gizmos.line(center + v * sq, center + u * sq + v * sq, leg2_col);
                        if snapped_eq {
                            let ring_r = (px * 7.5).max(1e-4);
                            draw_screen_circle_3d(&mut gizmos, p2, cam_right, cam_up, ring_r, eq_col);
                        }
                        // Live Circle / Ellipse passing through P1 and P2 centered at C
                        let curve_col = if snapped_eq { eq_col.with_alpha(0.92) } else { prev_col };
                        let steps = 56usize;
                        for i in 0..steps {
                            let t0 = std::f32::consts::TAU * (i as f32 / steps as f32);
                            let t1 = std::f32::consts::TAU * ((i + 1) as f32 / steps as f32);
                            let q0 = center + u * (r1 * t0.cos()) + v * (r2 * t0.sin());
                            let q1 = center + u * (r1 * t1.cos()) + v * (r2 * t1.sin());
                            gizmos.line(q0, q1, curve_col);
                        }
                    }
                }
                DrawShapeStage::PolygonRadius {
                    center,
                    plane_normal,
                    sides,
                } => {
                    draw_cross(&mut gizmos, center);
                    let cur = snap.world_pos - plane_normal * (snap.world_pos - center).dot(plane_normal);
                    let rv = cur - center;
                    let r = rv.length();
                    if r >= 1e-4 {
                        gizmos.line(center, cur, guide_col);
                        let u = rv / r;
                        let v = plane_normal.cross(u).normalize_or_zero();
                        let n = sides.clamp(3, 64);
                        if v.length_squared() > 1e-6 {
                            for i in 0..n {
                                let t0 = std::f32::consts::TAU * (i as f32 / n as f32);
                                let t1 = std::f32::consts::TAU * (((i + 1) % n) as f32 / n as f32);
                                let p0 = center + (u * t0.cos() + v * t0.sin()) * r;
                                let p1 = center + (u * t1.cos() + v * t1.sin()) * r;
                                gizmos.line(p0, p1, prev_col);
                            }
                        }
                    }
                }
                DrawShapeStage::Arc3PtEnd { start, .. } => {
                    draw_cross(&mut gizmos, start);
                    gizmos.line(start, snap.world_pos, guide_col);
                }
                DrawShapeStage::Arc3PtBulge { start, end, .. } => {
                    draw_cross(&mut gizmos, start);
                    draw_cross(&mut gizmos, end);
                    gizmos.line(start, end, guide_col.with_alpha(0.45));
                    let arc_pts =
                        crate::cad_sketch::sample_three_point_arc(start, snap.world_pos, end, 32);
                    for w in arc_pts.windows(2) {
                        gizmos.line(w[0], w[1], prev_col);
                    }
                }
                DrawShapeStage::TangentArcEnd {
                    start, tangent, ..
                } => {
                    draw_cross(&mut gizmos, start);
                    let px_w = world_per_pixel_at(
                        start,
                        cam_pos,
                        cam_fwd,
                        cam_state.orthographic,
                        cam_state.distance,
                        win_h,
                    );
                    let tan_len = (px_w * 48.0).max(0.12);
                    gizmos.line(start, start + tangent * tan_len, guide_col);
                    if let Some((mid, _)) =
                        SketchData::compute_tangent_arc_midpoint(start, tangent, snap.world_pos)
                    {
                        let arc_pts = crate::cad_sketch::sample_three_point_arc(
                            start,
                            mid,
                            snap.world_pos,
                            32,
                        );
                        for w in arc_pts.windows(2) {
                            gizmos.line(w[0], w[1], prev_col);
                        }
                    } else {
                        gizmos.line(start, snap.world_pos, guide_col);
                    }
                }
            }
        }

        draw_sketch_constraints_3d(
            &mut gizmos,
            &sk.data,
            pts,
            &sk.selected_constraint_ids,
            sk.selected_constraint_id,
            &sketch_cache.solver_diagnostics.conflicting_constraint_ids,
            fallback_n,
            cam_pos,
            cam_fwd,
            cam_state.orthographic,
            cam_state.distance,
            win_h,
            cam_right,
            cam_up,
            primary_c,
            sk.active_workplane,
            sk.show_all_workplane_constraints,
        );
    }

    // 3. Cursor Priority Snap reticle
    if let Some(snap) = tool.snap_hover {
        let px_w = world_per_pixel_at(
            snap.world_pos,
            cam_pos,
            cam_fwd,
            cam_state.orthographic,
            cam_state.distance,
            win_h,
        );
        let r = (px_w * 9.0).max(1e-5);
        let col = if snap.is_origin {
            Color::srgb(1.0, 0.84, 0.16)
        } else {
            match snap.kind {
                SnapKind::Vertex => Color::srgb(0.22, 0.92, 0.45),
                SnapKind::MeshVertex => Color::srgb(0.98, 0.72, 0.24),
                SnapKind::Midpoint => Color::srgb(0.24, 0.90, 0.98),
                SnapKind::Intersect => Color::srgb(0.95, 0.35, 0.95),
                SnapKind::Grid => Color::srgb(0.20, 0.90, 0.62),
                SnapKind::Edge => primary_c,
                SnapKind::Surface => Color::srgb(1.0, 0.65, 0.18),
                SnapKind::Axis(dir) => dir.color(),
                SnapKind::Plane => color32_to_srgba(pal.text_muted, 0.65),
            }
        };
        gizmos.line(snap.world_pos - cam_right * r, snap.world_pos + cam_up * r, col);
        gizmos.line(snap.world_pos + cam_up * r, snap.world_pos + cam_right * r, col);
        gizmos.line(snap.world_pos + cam_right * r, snap.world_pos - cam_up * r, col);
        gizmos.line(snap.world_pos - cam_up * r, snap.world_pos - cam_right * r, col);
        if let Some(src) = snap.source_pos {
            gizmos.line(src, snap.world_pos, col.with_alpha(0.55));
            let r2 = r * 0.65;
            gizmos.line(src - cam_right * r2, src + cam_right * r2, col.with_alpha(0.65));
            gizmos.line(src - cam_up * r2, src + cam_up * r2, col.with_alpha(0.65));
        }
    }

    // 4. 3D XYZ Translation Gizmo on active selection / Plane / Sketch points
    if !gate.suppress_object_gizmo
        && let Some(origin) = active_gizmo_origin(&tool, &items)
    {
        let px_w = world_per_pixel_at(
            origin,
            cam_pos,
            cam_fwd,
            cam_state.orthographic,
            cam_state.distance,
            win_h,
        );
        let axis_len = (px_w * 72.0).max(1e-4);
        for (ax, dir) in [
            (GizmoAxis::X, AxisDir::X),
            (GizmoAxis::Y, AxisDir::Y),
            (GizmoAxis::Z, AxisDir::Z),
        ] {
            let hi = tool.gizmo_hover == Some(ax)
                || tool.gizmo_drag.as_ref().is_some_and(|d| d.axis == ax);
            draw_gizmo_arrow(&mut gizmos, origin, dir.unit(), axis_len, dir.color(), hi);
        }
        let c_hi = tool.gizmo_hover == Some(GizmoAxis::Center)
            || tool.gizmo_drag.as_ref().is_some_and(|d| d.axis == GizmoAxis::Center);
        let c_col = if c_hi {
            Color::srgb(1.0, 0.88, 0.25)
        } else {
            default_vert_c
        };
        draw_screen_circle_3d(&mut gizmos, origin, cam_right, cam_up, px_w * 8.5, c_col);
    }

    // 5. Modal Transform (G/S/R) Axis Guide line
    if let Some(ref m) = tool.modal
        && let AxisConstraint::Axis(dir) = m.axis
    {
        let u = dir.unit();
        gizmos.line(m.centroid - u * 100.0, m.centroid + u * 100.0, dir.color());
    }

    // 6. Live Sketch Text 3D Vector Outline Preview
    if let Some(ref sk) = tool.sketch_draft
        && sk.subtool == SketchSubtool::Text
    {
        let text_col = Color::srgb(0.18, 0.78, 0.98);
        for poly in &sk.text_tool.preview_polylines {
            for w in poly.windows(2) {
                draft_gizmos.line(w[0], w[1], text_col);
            }
        }
        let (base_o, base_u, base_v, _) = sk.data.support.frame().unwrap_or_else(|| {
            let (u, v, n) = sk.free_3d_plane.axes();
            (Vec3::ZERO, u, v, n)
        });
        let text_origin =
            base_o + base_u * sk.text_tool.offset_uv[0] + base_v * sk.text_tool.offset_uv[1];
        let px_w = world_per_pixel_at(
            text_origin,
            cam_pos,
            cam_fwd,
            cam_state.orthographic,
            cam_state.distance,
            win_h,
        );
        let tick = (px_w * 10.0).max(0.03);
        draft_gizmos.line(
            text_origin - base_u * tick,
            text_origin + base_u * tick,
            Color::srgb(1.0, 0.78, 0.20),
        );
        draft_gizmos.line(
            text_origin - base_v * tick,
            text_origin + base_v * tick,
            Color::srgb(1.0, 0.78, 0.20),
        );
    }

    // 7. Live SolidWorks-Style Wrap-Project 3D Preview (Wrapped Datum Plane + Hosted Sketches)
    if tool.wrap_session.active {
        let grid_col = Color::srgba(0.24, 0.68, 0.98, 0.45);
        for poly in &tool.wrap_session.preview.plane_grid_curves {
            for w in poly.windows(2) {
                gizmos.line(w[0], w[1], grid_col);
            }
        }
        let curve_col = Color::srgb(0.14, 0.92, 0.58);
        for (pts, _, closed) in &tool.wrap_session.preview.sketch_curves {
            for w in pts.windows(2) {
                draft_gizmos.line(w[0], w[1], curve_col);
            }
            if *closed && pts.len() >= 2 {
                draft_gizmos.line(*pts.last().unwrap(), pts[0], curve_col);
            }
        }
        if let Some(anchor) = tool.wrap_session.preview.anchor_world {
            let px_w = world_per_pixel_at(
                anchor,
                cam_pos,
                cam_fwd,
                cam_state.orthographic,
                cam_state.distance,
                win_h,
            );
            draw_screen_circle_3d(
                &mut gizmos,
                anchor,
                cam_right,
                cam_up,
                (px_w * 8.0).max(0.02),
                Color::srgb(1.0, 0.80, 0.22),
            );
        }
    }
}

/// Syncs translucent glass fill quads belonging to committed `DatumPlane` entities using live theme / local edge color.
pub fn sync_datum_plane_fill_visuals(
    tool: Res<ActiveToolState>,
    theme: Res<ShredderThemeState>,
    planes: Query<(Entity, &CadSceneObject, &DatumPlaneData, &Transform, &DatumPlaneFillLink)>,
    display: Res<ViewportDisplayState>,
    mut fill_q: Query<
        (&MeshMaterial3d<StandardMaterial>, &mut Transform, &mut Visibility),
        (With<DatumPlaneFillTag>, Without<CadSceneObject>),
    >,
    mut std_materials: ResMut<Assets<StandardMaterial>>,
) {
    let pal = ShredderPalette::for_theme_state(&theme);
    let default_col = color32_to_srgba(pal.accent_primary, 1.0);
    for (e, obj, _pl, tf, link) in &planes {
        let Ok((mat_h, mut fill_tf, mut vis)) = fill_q.get_mut(link.0) else {
            continue;
        };
        let modes = effective_view_modes(obj, &display);
        let should_show = tool.in_edit_workspace()
            && obj.visible
            && modes.show_surfaces
            && !tool.is_editing_entity(e);
        let next_vis = if should_show {
            Visibility::Visible
        } else {
            Visibility::Hidden
        };
        if *vis != next_vis {
            *vis = next_vis;
        }
        if !should_show {
            continue;
        }
        if *fill_tf != *tf {
            *fill_tf = *tf;
        }
        if let Some(mut m) = std_materials.get_mut(&mat_h.0) {
            let base = obj
                .edge_color_override
                .map(|[r, g, b]| Color::srgb_u8(r, g, b))
                .unwrap_or(default_col);
            let next_col = base.with_alpha(if obj.selected { 0.24 } else { 0.13 });
            if m.base_color != next_col {
                m.base_color = next_col;
            }
        }
    }
}

/// Pure CAD priority snap resolution (`Vertices -> Intersect -> Edge -> Surface -> Axes -> Plane`,
/// or exclusive visible active-view `Grid` lines/intersections when `grid_snap` is `Some`).
#[allow(clippy::too_many_arguments)]
pub fn resolve_priority_snap(
    cursor: Pos2,
    ray: Ray3d,
    camera: &Camera,
    cam_gtf: &GlobalTransform,
    cam_fwd: Vec3,
    snap_enabled: bool,
    sketch_points: &[Vec3],
    ignore_sketch_pts: &[usize],
    sketch_segments: &[[Vec3; 2]],
    scene_vertices: &[Vec3],
    scene_edges: &[(Vec3, Vec3)],
    scene_triangles: &[[Vec3; 3]],
    support: &SketchPlaneSupport,
    fallback_plane_origin: Vec3,
) -> SnapHit {
    resolve_priority_snap_with_grid(
        cursor,
        ray,
        camera,
        cam_gtf,
        cam_fwd,
        snap_enabled,
        None,
        sketch_points,
        ignore_sketch_pts,
        sketch_segments,
        scene_vertices,
        scene_edges,
        scene_triangles,
        support,
        fallback_plane_origin,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn resolve_priority_snap_with_grid(
    cursor: Pos2,
    ray: Ray3d,
    camera: &Camera,
    cam_gtf: &GlobalTransform,
    cam_fwd: Vec3,
    snap_enabled: bool,
    grid_snap: Option<(u8, f32)>,
    sketch_points: &[Vec3],
    ignore_sketch_pts: &[usize],
    sketch_segments: &[[Vec3; 2]],
    scene_vertices: &[Vec3],
    scene_edges: &[(Vec3, Vec3)],
    scene_triangles: &[[Vec3; 3]],
    support: &SketchPlaneSupport,
    fallback_plane_origin: Vec3,
) -> SnapHit {
    let masks = if snap_enabled {
        SnapMasks {
            vertex: true,
            mesh_vertex: false,
            midpoint: true,
            intersect: true,
            edge: true,
            surface: true,
            grid: grid_snap.is_some(),
            axes: true,
        }
    } else {
        SnapMasks {
            vertex: false,
            mesh_vertex: false,
            midpoint: false,
            intersect: false,
            edge: false,
            surface: false,
            grid: grid_snap.is_some(),
            axes: false,
        }
    };
    resolve_priority_snap_full(
        cursor,
        ray,
        camera,
        cam_gtf,
        cam_fwd,
        masks,
        grid_snap.unwrap_or((0, 1.0)),
        sketch_points,
        ignore_sketch_pts,
        sketch_segments,
        scene_vertices,
        &[],
        scene_edges,
        scene_triangles,
        support,
        fallback_plane_origin,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn resolve_priority_snap_with_masks(
    cursor: Pos2,
    ray: Ray3d,
    camera: &Camera,
    cam_gtf: &GlobalTransform,
    cam_fwd: Vec3,
    masks: SnapMasks,
    grid_params: (u8, f32),
    sketch_points: &[Vec3],
    ignore_sketch_pts: &[usize],
    sketch_segments: &[[Vec3; 2]],
    scene_vertices: &[Vec3],
    scene_edges: &[(Vec3, Vec3)],
    scene_triangles: &[[Vec3; 3]],
    support: &SketchPlaneSupport,
    fallback_plane_origin: Vec3,
) -> SnapHit {
    resolve_priority_snap_full(
        cursor,
        ray,
        camera,
        cam_gtf,
        cam_fwd,
        masks,
        grid_params,
        sketch_points,
        ignore_sketch_pts,
        sketch_segments,
        scene_vertices,
        &[],
        scene_edges,
        scene_triangles,
        support,
        fallback_plane_origin,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn resolve_priority_snap_full(
    cursor: Pos2,
    ray: Ray3d,
    camera: &Camera,
    cam_gtf: &GlobalTransform,
    cam_fwd: Vec3,
    masks: SnapMasks,
    grid_params: (u8, f32),
    sketch_points: &[Vec3],
    ignore_sketch_pts: &[usize],
    sketch_segments: &[[Vec3; 2]],
    scene_vertices: &[Vec3],
    scene_mesh_vertices: &[Vec3],
    scene_edges: &[(Vec3, Vec3)],
    scene_triangles: &[[Vec3; 3]],
    support: &SketchPlaneSupport,
    fallback_plane_origin: Vec3,
) -> SnapHit {
    let ray_origin = ray.origin;
    let ray_dir = *ray.direction;

    let finalize_snap_src =
        |kind: SnapKind, wp: Vec3, sp: Pos2, is_origin: bool, src_override: Option<Vec3>| -> SnapHit {
            if *support != SketchPlaneSupport::None3D {
                let proj = support.project_point(wp);
                if (proj - wp).length_squared() > 1e-6 {
                    let p_sp = project_world_to_screen(camera, cam_gtf, proj).unwrap_or(sp);
                    return SnapHit {
                        kind,
                        world_pos: proj,
                        screen_pos: p_sp,
                        is_origin,
                        source_pos: src_override.or(Some(wp)),
                    };
                }
            }
            SnapHit {
                kind,
                world_pos: wp,
                screen_pos: sp,
                is_origin,
                source_pos: src_override,
            }
        };
    let finalize_snap = |kind: SnapKind, wp: Vec3, sp: Pos2, is_origin: bool| -> SnapHit {
        finalize_snap_src(kind, wp, sp, is_origin, None)
    };

    if masks.vertex {
        let vertex_thresh_px = 15.0_f32;
        let mut best_v: Option<(f32, Vec3, Pos2, bool)> = None;

        // Active Plane Local Origin takes top priority on Datum Planes, followed by World Origin (0,0,0)
        if let Some((plane_o, ..)) = support.frame()
            && let Some(sp) = project_world_to_screen(camera, cam_gtf, plane_o)
        {
            let d_px = sp.distance(cursor);
            if d_px <= vertex_thresh_px + 3.0 {
                best_v = Some((d_px * 0.85, plane_o, sp, true));
            }
        }
        if support.frame().is_none_or(|(po, ..)| po.distance_squared(Vec3::ZERO) <= 1e-5)
            && let Some(sp) = project_world_to_screen(camera, cam_gtf, Vec3::ZERO)
        {
            let d_px = sp.distance(cursor);
            if d_px <= vertex_thresh_px + 2.0
                && best_v.is_none_or(|(bd, _, _, _)| d_px * 0.92 < bd)
            {
                best_v = Some((d_px * 0.92, Vec3::ZERO, sp, true));
            }
        }

        for (idx, &vp) in sketch_points.iter().enumerate() {
            if ignore_sketch_pts.contains(&idx) {
                continue;
            }
            if let Some(sp) = project_world_to_screen(camera, cam_gtf, vp) {
                let d_px = sp.distance(cursor);
                if d_px <= vertex_thresh_px && best_v.is_none_or(|(bd, _, _, _)| d_px < bd) {
                    best_v = Some((d_px, vp, sp, false));
                }
            }
        }
        for &vp in scene_vertices {
            if let Some(sp) = project_world_to_screen(camera, cam_gtf, vp) {
                let d_px = sp.distance(cursor);
                if d_px <= vertex_thresh_px && best_v.is_none_or(|(bd, _, _, _)| d_px < bd) {
                    best_v = Some((d_px, vp, sp, false));
                }
            }
        }
        if let Some((_, wp, sp, is_orig)) = best_v {
            return finalize_snap(SnapKind::Vertex, wp, sp, is_orig);
        }
    }

    // Separate optional Mesh Vertex snap (surface & solid tessellation vertices)
    if masks.mesh_vertex && !scene_mesh_vertices.is_empty() {
        let mesh_v_thresh_px = 13.0_f32;
        let mut best_mv: Option<(f32, Vec3, Pos2)> = None;
        for &vp in scene_mesh_vertices {
            if let Some(sp) = project_world_to_screen(camera, cam_gtf, vp) {
                let d_px = sp.distance(cursor);
                if d_px <= mesh_v_thresh_px && best_mv.is_none_or(|(bd, _, _)| d_px < bd) {
                    best_mv = Some((d_px, vp, sp));
                }
            }
        }
        if let Some((_, wp, sp)) = best_mv {
            return finalize_snap(SnapKind::MeshVertex, wp, sp, false);
        }
    }

    // Curve & Line Intersection snap — works cleanly BOTH on Datum/Work Planes AND in Free 3D!
    if masks.intersect {
        let int_thresh_px = 16.0_f32;
        let near_pad_px = int_thresh_px + 12.0;
        let mut best_int: Option<(f32, Vec3, Pos2)> = None;
        let mut consider_int = |wp: Vec3| {
            if let Some(sp) = project_world_to_screen(camera, cam_gtf, wp) {
                let d_px = sp.distance(cursor);
                if d_px <= int_thresh_px && best_int.is_none_or(|(bd, _, _)| d_px < bd) {
                    best_int = Some((d_px, wp, sp));
                }
            }
        };
        let shares_endpoint = |a0: Vec3, a1: Vec3, b0: Vec3, b1: Vec3| -> bool {
            let eps_sq = 1e-6_f32;
            a0.distance_squared(b0) <= eps_sq
                || a0.distance_squared(b1) <= eps_sq
                || a1.distance_squared(b0) <= eps_sq
                || a1.distance_squared(b1) <= eps_sq
        };

        if let Some((plane_o, u_ax, v_ax, plane_n)) = support.frame() {
            let mut coplanar_scene_edges: Vec<(Vec3, Vec3)> = Vec::new();
            for &(a, b) in scene_edges {
                let da = (a - plane_o).dot(plane_n);
                let db = (b - plane_o).dot(plane_n);
                if da.abs() <= 1e-2 && db.abs() <= 1e-2 {
                    if edge_near_cursor_box(a, b, cursor, near_pad_px, camera, cam_gtf) {
                        coplanar_scene_edges.push((a, b));
                    }
                } else if (da <= 1e-4 && db >= -1e-4) || (da >= -1e-4 && db <= 1e-4) {
                    let denom = da - db;
                    if denom.abs() > 1e-5 {
                        let t = (da / denom).clamp(0.0, 1.0);
                        consider_int(a.lerp(b, t));
                    }
                }
            }

            // In-plane curve x curve & line x curve intersections (scale-invariant for fine curve tessellations!)
            let to_2d = |p: Vec3| -> (f32, f32) {
                let rel = p - plane_o;
                (rel.dot(u_ax), rel.dot(v_ax))
            };
            let all_plane_edges: Vec<(Vec3, Vec3)> = sketch_segments
                .iter()
                .map(|e| (e[0], e[1]))
                .filter(|&(a, b)| edge_near_cursor_box(a, b, cursor, near_pad_px, camera, cam_gtf))
                .chain(coplanar_scene_edges)
                .collect();
            for i in 0..all_plane_edges.len() {
                let (a0, a1) = all_plane_edges[i];
                let (ax0, ay0) = to_2d(a0);
                let (ax1, ay1) = to_2d(a1);
                let rax = ax1 - ax0;
                let ray_v = ay1 - ay0;
                let len_a = (rax * rax + ray_v * ray_v).sqrt();
                if len_a <= 1e-6 {
                    continue;
                }
                for &(b0, b1) in all_plane_edges.iter().skip(i + 1) {
                    if shares_endpoint(a0, a1, b0, b1) {
                        continue;
                    }
                    let (bx0, by0) = to_2d(b0);
                    let (bx1, by1) = to_2d(b1);
                    let sbx = bx1 - bx0;
                    let sby = by1 - by0;
                    let len_b = (sbx * sbx + sby * sby).sqrt();
                    if len_b <= 1e-6 {
                        continue;
                    }
                    let denom = rax * sby - ray_v * sbx;
                    // Scale-invariant collinearity guard so fine circle/arc/spline segments intersect reliably!
                    if denom.abs() <= len_a * len_b * 1e-4 {
                        continue;
                    }
                    let dx = bx0 - ax0;
                    let dy = by0 - ay0;
                    let t = (dx * sby - dy * sbx) / denom;
                    let u = (dx * ray_v - dy * rax) / denom;
                    if (-1e-3..=1.001).contains(&t) && (-1e-3..=1.001).contains(&u) {
                        let tc = t.clamp(0.0, 1.0);
                        let iu = ax0 + rax * tc;
                        let iv = ay0 + ray_v * tc;
                        consider_int(plane_o + u_ax * iu + v_ax * iv);
                    }
                }
            }
            // Also intersect in-plane sketch/scene edges with Local U/V Axes and (when visible/enabled) nearest local gridlines!
            let hit_uv = ray_plane_intersection(ray_origin, ray_dir, plane_o, plane_n)
                .map(|h| to_2d(h));
            let grid_step = grid_params.1.max(1e-5);
            let near_u_grid = if masks.grid {
                hit_uv.map(|(hu, _)| (hu / grid_step).round() * grid_step)
            } else {
                None
            };
            let near_v_grid = if masks.grid {
                hit_uv.map(|(_, hv)| (hv / grid_step).round() * grid_step)
            } else {
                None
            };
            for &(a0, a1) in &all_plane_edges {
                let (ax0, ay0) = to_2d(a0);
                let (ax1, ay1) = to_2d(a1);
                let dv = ay1 - ay0;
                let du = ax1 - ax0;
                // Intersect with Local U axis (v = 0) & nearest visible horizontal gridline (v = iv)
                if dv.abs() > 1e-5 {
                    let t_u_ax = (0.0 - ay0) / dv;
                    if (-1e-3..=1.001).contains(&t_u_ax) {
                        let iu = ax0 + du * t_u_ax.clamp(0.0, 1.0);
                        consider_int(plane_o + u_ax * iu);
                    }
                    if let Some(iv) = near_v_grid
                        && iv.abs() > grid_step * 0.25
                    {
                        let t_g = (iv - ay0) / dv;
                        if (-1e-3..=1.001).contains(&t_g) {
                            let iu = ax0 + du * t_g.clamp(0.0, 1.0);
                            consider_int(plane_o + u_ax * iu + v_ax * iv);
                        }
                    }
                }
                // Intersect with Local V axis (u = 0) & nearest visible vertical gridline (u = iu)
                if du.abs() > 1e-5 {
                    let t_v_ax = (0.0 - ax0) / du;
                    if (-1e-3..=1.001).contains(&t_v_ax) {
                        let iv = ay0 + dv * t_v_ax.clamp(0.0, 1.0);
                        consider_int(plane_o + v_ax * iv);
                    }
                    if let Some(iu) = near_u_grid
                        && iu.abs() > grid_step * 0.25
                    {
                        let t_g = (iu - ax0) / du;
                        if (-1e-3..=1.001).contains(&t_g) {
                            let iv = ay0 + dv * t_g.clamp(0.0, 1.0);
                            consider_int(plane_o + u_ax * iu + v_ax * iv);
                        }
                    }
                }
            }
        } else {
            // Free 3D mode: exact 3D line/curve segment-segment closest approach & true 3D intersection!
            let all_3d_edges: Vec<(Vec3, Vec3)> = sketch_segments
                .iter()
                .map(|e| (e[0], e[1]))
                .chain(scene_edges.iter().copied())
                .filter(|&(a, b)| edge_near_cursor_box(a, b, cursor, near_pad_px, camera, cam_gtf))
                .collect();
            for i in 0..all_3d_edges.len() {
                let (a0, a1) = all_3d_edges[i];
                let d1 = a1 - a0;
                let l1_sq = d1.length_squared();
                if l1_sq <= 1e-10 {
                    continue;
                }
                let l1 = l1_sq.sqrt();
                for &(b0, b1) in all_3d_edges.iter().skip(i + 1) {
                    if shares_endpoint(a0, a1, b0, b1) {
                        continue;
                    }
                    let d2 = b1 - b0;
                    let l2_sq = d2.length_squared();
                    if l2_sq <= 1e-10 {
                        continue;
                    }
                    let l2 = l2_sq.sqrt();
                    let w0 = a0 - b0;
                    let b = d1.dot(d2);
                    let denom = l1_sq * l2_sq - b * b;
                    // Reject near-parallel segments (scale-invariant)
                    if denom <= l1_sq * l2_sq * 1e-5 {
                        continue;
                    }
                    let d = d1.dot(w0);
                    let e = d2.dot(w0);
                    let t = (b * e - l2_sq * d) / denom;
                    let u = (l1_sq * e - b * d) / denom;
                    if (-1e-3..=1.001).contains(&t) && (-1e-3..=1.001).contains(&u) {
                        let pa = a0 + d1 * t.clamp(0.0, 1.0);
                        let pb = b0 + d2 * u.clamp(0.0, 1.0);
                        let avg_len = 0.5 * (l1 + l2);
                        let tol_3d = (0.015 * avg_len).clamp(2.5e-3, 0.03);
                        if pa.distance_squared(pb) <= tol_3d * tol_3d {
                            consider_int((pa + pb) * 0.5);
                        }
                    }
                }
                // Also intersect 3D edges with Global X, Y, Z principal axes!
                let dir1 = d1 / l1;
                for ax_v in [Vec3::X, Vec3::Y, Vec3::Z] {
                    if dir1.cross(ax_v).length() <= 1e-4 {
                        continue;
                    }
                    let (t_seg_dist, t_ax) = closest_params_lines(a0, dir1, Vec3::ZERO, ax_v);
                    let t_norm = t_seg_dist / l1;
                    if (-1e-3..=1.001).contains(&t_norm) {
                        let pa = a0 + d1 * t_norm.clamp(0.0, 1.0);
                        let pb = ax_v * t_ax;
                        let tol_3d = (0.015 * l1).clamp(2.5e-3, 0.03);
                        if pa.distance_squared(pb) <= tol_3d * tol_3d {
                            consider_int((pa + pb) * 0.5);
                        }
                    }
                }
            }
        }

        if let Some((_, wp, sp)) = best_int {
            return SnapHit {
                kind: SnapKind::Intersect,
                world_pos: wp,
                screen_pos: sp,
                is_origin: false,
                source_pos: None,
            };
        }
    }

    if masks.midpoint {
        let mid_thresh_px = 13.0_f32;
        let mut best_m: Option<(f32, Vec3, Pos2)> = None;
        for (a, b) in sketch_segments
            .iter()
            .map(|e| (e[0], e[1]))
            .chain(scene_edges.iter().copied())
        {
            if (a - b).length_squared() <= 1e-8 {
                continue;
            }
            let mid = (a + b) * 0.5;
            if let Some(sp) = project_world_to_screen(camera, cam_gtf, mid) {
                let d_px = sp.distance(cursor);
                if d_px <= mid_thresh_px && best_m.is_none_or(|(bd, _, _)| d_px < bd) {
                    best_m = Some((d_px, mid, sp));
                }
            }
        }
        if let Some((_, wp, sp)) = best_m {
            return finalize_snap(SnapKind::Midpoint, wp, sp, false);
        }
    }

    let mut grid_fallback: Option<(Vec3, Pos2)> = None;
    if masks.grid {
        let (grid_plane_mode, grid_step) = grid_params;
        let (grid_origin, u_ax, v_ax, grid_n) = if let Some((po, pu, pv, pn)) = support.frame() {
            (po, pu, pv, pn)
        } else {
            let (u, v, n) = match grid_plane_mode {
                1 => (Vec3::X, Vec3::Z, Vec3::Y),
                2 => (Vec3::Y, Vec3::Z, Vec3::X),
                _ => (Vec3::X, Vec3::Y, Vec3::Z),
            };
            (Vec3::ZERO, u, v, n)
        };
        let raw_hit = ray_plane_intersection(ray_origin, ray_dir, grid_origin, grid_n)
            .or_else(|| support.ray_intersect(ray_origin, ray_dir))
            .unwrap_or(fallback_plane_origin);
        let rel = raw_hit - grid_origin;
        let u = rel.dot(u_ax);
        let v = rel.dot(v_ax);
        let step = grid_step.max(1e-5);
        let iu = (u / step).round() * step;
        let iv = (v / step).round() * step;

        let inter_pt = grid_origin + u_ax * iu + v_ax * iv;
        let u_line_pt = grid_origin + u_ax * iu + v_ax * v;
        let v_line_pt = grid_origin + u_ax * u + v_ax * iv;

        let inter_d = project_world_to_screen(camera, cam_gtf, inter_pt)
            .map(|sp| sp.distance(cursor))
            .unwrap_or(f32::INFINITY);
        let u_line_d = project_world_to_screen(camera, cam_gtf, u_line_pt)
            .map(|sp| sp.distance(cursor))
            .unwrap_or(f32::INFINITY);
        let v_line_d = project_world_to_screen(camera, cam_gtf, v_line_pt)
            .map(|sp| sp.distance(cursor))
            .unwrap_or(f32::INFINITY);

        if inter_d <= 15.0 {
            let sp = project_world_to_screen(camera, cam_gtf, inter_pt).unwrap_or(cursor);
            return finalize_snap(SnapKind::Grid, inter_pt, sp, iu.abs() < 1e-5 && iv.abs() < 1e-5);
        } else if u_line_d <= 10.0 || v_line_d <= 10.0 {
            let snapped_raw = if u_line_d <= v_line_d {
                u_line_pt
            } else {
                v_line_pt
            };
            let sp = project_world_to_screen(camera, cam_gtf, snapped_raw).unwrap_or(cursor);
            return finalize_snap(SnapKind::Grid, snapped_raw, sp, false);
        } else {
            let sp = project_world_to_screen(camera, cam_gtf, inter_pt).unwrap_or(cursor);
            grid_fallback = Some((inter_pt, sp));
        }
    }

    if masks.edge {
        let edge_thresh_px = 11.0_f32;
        let mut best_e: Option<(f32, Vec3, Pos2)> = None;
        for seg in sketch_segments
            .iter()
            .map(|e| (e[0], e[1]))
            .chain(scene_edges.iter().copied())
        {
            let (a, b) = seg;
            if let Some(hit) = closest_edge_snap_2d(cursor, ray_origin, ray_dir, camera, cam_gtf, a, b)
                && hit.0 <= edge_thresh_px
                && best_e.is_none_or(|(bd, _, _)| hit.0 < bd)
            {
                best_e = Some(hit);
            }
        }
        if let Some((_, wp, sp)) = best_e {
            return finalize_snap(SnapKind::Edge, wp, sp, false);
        }
    }

    if masks.surface {
        let mut best_t = f32::INFINITY;
        for tri in scene_triangles {
            if let Some(t) = ray_triangle_intersect(ray_origin, ray_dir, tri[0], tri[1], tri[2])
                && t > 1e-4
                && t < best_t
            {
                best_t = t;
            }
        }
        if best_t.is_finite() {
            let wp = ray_origin + ray_dir * best_t;
            let sp = project_world_to_screen(camera, cam_gtf, wp).unwrap_or(cursor);
            return finalize_snap(SnapKind::Surface, wp, sp, false);
        }
    }

    // Last active snap priority before fallback Plane: Local Datum Plane U/V Axes or World X/Y/Z Axes
    if masks.axes {
        let axis_thresh_px = 11.0_f32;
        let mut best_a: Option<(f32, AxisDir, Vec3, Pos2, Option<Vec3>)> = None;

        if let Some((po, pu, pv, pn)) = support.frame() {
            // On a Datum Plane / Planar Workplane, snap strictly to local U (X) and V (Y) axes
            // passing through both the Datum Plane Origin `po` and `fallback_plane_origin` (active anchor)!
            let raw_hit = ray_plane_intersection(ray_origin, ray_dir, po, pn)
                .unwrap_or(fallback_plane_origin);
            let test_local = fallback_plane_origin.distance_squared(po) > 1e-6;
            let origins = [po, fallback_plane_origin];
            for (origin_idx, &ax_orig) in origins.iter().enumerate() {
                if origin_idx == 1 && !test_local {
                    continue;
                }
                let local_orig = po + pu * (ax_orig - po).dot(pu) + pv * (ax_orig - po).dot(pv);
                for (dir, axis_v) in [(AxisDir::X, pu), (AxisDir::Y, pv)] {
                    let t_ax = (raw_hit - local_orig).dot(axis_v).clamp(-500.0, 500.0);
                    let wp = local_orig + axis_v * t_ax;
                    if let Some(sp) = project_world_to_screen(camera, cam_gtf, wp) {
                        let d = sp.distance(cursor);
                        if d <= axis_thresh_px && best_a.is_none_or(|(bd, _, _, _, _)| d < bd) {
                            best_a = Some((
                                d,
                                dir,
                                wp,
                                sp,
                                (origin_idx == 1).then_some(local_orig),
                            ));
                        }
                    }
                }
            }
        } else {
            let test_local = fallback_plane_origin.length_squared() > 1e-6;
            for (dir, axis_v) in [(AxisDir::X, Vec3::X), (AxisDir::Y, Vec3::Y), (AxisDir::Z, Vec3::Z)] {
                for origin_idx in 0..2 {
                    if origin_idx == 1 && !test_local {
                        continue;
                    }
                    let axis_origin = if origin_idx == 0 {
                        Vec3::ZERO
                    } else {
                        fallback_plane_origin
                    };
                    let (t_ray, t_ax) = closest_params_lines(ray_origin, ray_dir, axis_origin, axis_v);
                    if t_ray > 0.05 {
                        let wp = axis_origin + axis_v * t_ax.clamp(-500.0, 500.0);
                        if let Some(sp) = project_world_to_screen(camera, cam_gtf, wp) {
                            let d = sp.distance(cursor);
                            if d <= axis_thresh_px && best_a.is_none_or(|(bd, _, _, _, _)| d < bd) {
                                best_a = Some((
                                    d,
                                    dir,
                                    wp,
                                    sp,
                                    (origin_idx == 1).then_some(fallback_plane_origin),
                                ));
                            }
                        }
                    }
                }
            }
        }
        if let Some((_, dir, wp, sp, src)) = best_a {
            return finalize_snap_src(SnapKind::Axis(dir), wp, sp, false, src);
        }
    }

    if let Some((inter_pt, sp)) = grid_fallback {
        return finalize_snap(SnapKind::Grid, inter_pt, sp, false);
    }

    let world_pos = support
        .ray_intersect(ray_origin, ray_dir)
        .or_else(|| ray_plane_intersection(ray_origin, ray_dir, fallback_plane_origin, -cam_fwd))
        .unwrap_or(fallback_plane_origin);
    let screen_pos = project_world_to_screen(camera, cam_gtf, world_pos).unwrap_or(cursor);
    SnapHit {
        kind: SnapKind::Plane,
        world_pos,
        screen_pos,
        is_origin: false,
        source_pos: None,
    }
}

fn snap_kind_enabled(kind: SnapKind, masks: SnapMasks) -> bool {
    match kind {
        SnapKind::Vertex => masks.vertex,
        SnapKind::MeshVertex => masks.mesh_vertex,
        SnapKind::Midpoint => masks.midpoint,
        SnapKind::Intersect => masks.intersect,
        SnapKind::Grid => masks.grid,
        SnapKind::Edge => masks.edge,
        SnapKind::Surface => masks.surface,
        SnapKind::Axis(_) => masks.axes,
        SnapKind::Plane => true,
    }
}

fn snap_priority_tier(kind: SnapKind) -> u8 {
    match kind {
        SnapKind::Vertex => 6,
        SnapKind::MeshVertex | SnapKind::Intersect => 5,
        SnapKind::Midpoint => 4,
        SnapKind::Grid => 3,
        SnapKind::Edge => 2,
        SnapKind::Axis(_) => 1,
        SnapKind::Surface | SnapKind::Plane => 0,
    }
}

/// Applies screen-space hysteresis to prevent snap fighting/vibration when multiple snap modes are active.
pub fn stabilize_snap_with_hysteresis(
    candidate: SnapHit,
    prev: Option<SnapHit>,
    masks: SnapMasks,
    cursor: Pos2,
    camera: &Camera,
    cam_gtf: &GlobalTransform,
) -> SnapHit {
    let Some(p) = prev else {
        return candidate;
    };
    if !snap_kind_enabled(p.kind, masks) || matches!(p.kind, SnapKind::Plane | SnapKind::Surface) {
        return candidate;
    }
    if (p.world_pos - candidate.world_pos).length_squared() <= 1e-8 {
        return candidate;
    }
    if matches!(
        (p.kind, candidate.kind),
        (SnapKind::Edge, SnapKind::Edge) | (SnapKind::Axis(_), SnapKind::Axis(_))
    ) {
        return candidate;
    }
    let Some(p_sp) = project_world_to_screen(camera, cam_gtf, p.world_pos) else {
        return candidate;
    };
    let prev_d = p_sp.distance(cursor);
    let cand_d = candidate.screen_pos.distance(cursor);
    if prev_d > 18.0 {
        return candidate;
    }
    if candidate.kind == SnapKind::Plane {
        return SnapHit {
            screen_pos: p_sp,
            ..p
        };
    }
    let p_tier = snap_priority_tier(p.kind);
    let c_tier = snap_priority_tier(candidate.kind);
    let upgrade = (c_tier > p_tier && cand_d <= 16.0)
        || (c_tier == p_tier && cand_d + 4.0 < prev_d)
        || (c_tier >= 4 && cand_d + 5.0 < prev_d);
    if upgrade {
        candidate
    } else {
        SnapHit {
            screen_pos: p_sp,
            ..p
        }
    }
}

pub fn closest_params_lines(o1: Vec3, d1: Vec3, o2: Vec3, d2: Vec3) -> (f32, f32) {
    let w0 = o1 - o2;
    let a = d1.dot(d1);
    let b = d1.dot(d2);
    let c = d2.dot(d2);
    let d = d1.dot(w0);
    let e = d2.dot(w0);
    let denom = a * c - b * b;
    if denom.abs() < 1e-6 {
        return (0.0, if c > 1e-6 { e / c } else { 0.0 });
    }
    let t1 = (b * e - c * d) / denom;
    let t2 = (a * e - b * d) / denom;
    (t1, t2)
}

pub fn ray_plane_intersection(
    ray_origin: Vec3,
    ray_dir: Vec3,
    plane_origin: Vec3,
    plane_normal: Vec3,
) -> Option<Vec3> {
    let n = plane_normal.normalize_or_zero();
    if n.length_squared() < 1e-6 {
        return None;
    }
    let denom = ray_dir.dot(n);
    if denom.abs() < 1e-5 {
        return None;
    }
    let t = (plane_origin - ray_origin).dot(n) / denom;
    (t > 1e-4).then(|| ray_origin + ray_dir * t)
}

pub fn project_world_to_screen(
    camera: &Camera,
    cam_gtf: &GlobalTransform,
    world: Vec3,
) -> Option<Pos2> {
    camera
        .world_to_viewport(cam_gtf, world)
        .ok()
        .map(|v| pos2(v.x, v.y))
}

fn edge_near_cursor_box(
    a: Vec3,
    b: Vec3,
    cursor: Pos2,
    pad_px: f32,
    camera: &Camera,
    cam_gtf: &GlobalTransform,
) -> bool {
    let Some(sa) = project_world_to_screen(camera, cam_gtf, a) else {
        return true;
    };
    let Some(sb) = project_world_to_screen(camera, cam_gtf, b) else {
        return true;
    };
    sa.x.max(sb.x) >= cursor.x - pad_px
        && sa.x.min(sb.x) <= cursor.x + pad_px
        && sa.y.max(sb.y) >= cursor.y - pad_px
        && sa.y.min(sb.y) <= cursor.y + pad_px
}

fn closest_edge_snap_2d(
    cursor: Pos2,
    ray_origin: Vec3,
    ray_dir: Vec3,
    camera: &Camera,
    cam_gtf: &GlobalTransform,
    a: Vec3,
    b: Vec3,
) -> Option<(f32, Vec3, Pos2)> {
    let sa = project_world_to_screen(camera, cam_gtf, a)?;
    let sb = project_world_to_screen(camera, cam_gtf, b)?;
    if sa.x.max(sb.x) < cursor.x - 13.0
        || sa.x.min(sb.x) > cursor.x + 13.0
        || sa.y.max(sb.y) < cursor.y - 13.0
        || sa.y.min(sb.y) > cursor.y + 13.0
    {
        return None;
    }
    let seg_2d = sb - sa;
    let len2_2d = seg_2d.length_sq();
    if len2_2d < 1e-4 {
        return None;
    }
    let t2d = ((cursor - sa).dot(seg_2d) / len2_2d).clamp(0.0, 1.0);
    let closest_sp = sa + seg_2d * t2d;
    let d_px = closest_sp.distance(cursor);
    if d_px > 12.0 {
        return None;
    }

    let ab = b - a;
    let ab_len = ab.length();
    if ab_len < 1e-6 {
        return None;
    }
    let ab_dir = ab / ab_len;
    let (_, t_seg) = closest_params_lines(ray_origin, ray_dir, a, ab_dir);
    let wp = a + ab_dir * t_seg.clamp(0.0, ab_len);
    let sp = project_world_to_screen(camera, cam_gtf, wp).unwrap_or(closest_sp);
    Some((d_px, wp, sp))
}

pub fn screen_distance_to_segment(cursor: Pos2, a: Pos2, b: Pos2) -> f32 {
    let ab = b - a;
    let len2 = ab.length_sq();
    if len2 < 1e-5 {
        return cursor.distance(a);
    }
    let t = ((cursor - a).dot(ab) / len2).clamp(0.0, 1.0);
    cursor.distance(a + ab * t)
}

pub fn pick_gizmo_axis(
    cursor: Pos2,
    origin: Vec3,
    axis_len_world: f32,
    camera: &Camera,
    cam_gtf: &GlobalTransform,
) -> Option<GizmoAxis> {
    let c2 = project_world_to_screen(camera, cam_gtf, origin)?;
    if cursor.distance(c2) <= 13.0 {
        return Some(GizmoAxis::Center);
    }
    let mut best: Option<(f32, GizmoAxis)> = None;
    for (ax, dir) in [
        (GizmoAxis::X, Vec3::X),
        (GizmoAxis::Y, Vec3::Y),
        (GizmoAxis::Z, Vec3::Z),
    ] {
        if let Some(tip2) = project_world_to_screen(camera, cam_gtf, origin + dir * axis_len_world)
        {
            let d = screen_distance_to_segment(cursor, c2, tip2);
            if d <= 11.0 && best.is_none_or(|(bd, _)| d < bd) {
                best = Some((d, ax));
            }
        }
    }
    best.map(|(_, ax)| ax)
}

pub fn draw_gizmo_arrow(
    gizmos: &mut Gizmos,
    origin: Vec3,
    dir: Vec3,
    len: f32,
    color: Color,
    highlighted: bool,
) {
    let tip = origin + dir * len;
    let draw_col = if highlighted {
        Color::srgb(1.0, 0.88, 0.25)
    } else {
        color
    };
    gizmos.line(origin, tip, draw_col);
    let head_len = len * 0.20;
    let head_r = len * 0.065;
    let q = rotation_from_normal_hint(dir, Vec3::X);
    let u = q * Vec3::X * head_r;
    let v = q * Vec3::Y * head_r;
    let base = tip - dir * head_len;
    for pt in [base + u, base - u, base + v, base - v] {
        gizmos.line(tip, pt, draw_col);
    }
    gizmos.line(base + u, base + v, draw_col);
    gizmos.line(base + v, base - u, draw_col);
    gizmos.line(base - u, base - v, draw_col);
    gizmos.line(base - v, base + u, draw_col);
}

pub fn draw_screen_circle_3d(
    gizmos: &mut Gizmos,
    center: Vec3,
    cam_right: Vec3,
    cam_up: Vec3,
    radius_world: f32,
    color: Color,
) {
    let segs = 10;
    for i in 0..segs {
        let a0 = (i as f32 / segs as f32) * std::f32::consts::TAU;
        let a1 = ((i + 1) as f32 / segs as f32) * std::f32::consts::TAU;
        let p0 = center + (cam_right * a0.cos() + cam_up * a0.sin()) * radius_world;
        let p1 = center + (cam_right * a1.cos() + cam_up * a1.sin()) * radius_world;
        gizmos.line(p0, p1, color);
    }
}

fn draw_datum_plane_axes(
    gizmos: &mut Gizmos,
    origin: Vec3,
    u: Vec3,
    v: Vec3,
    cam_right: Vec3,
    cam_up: Vec3,
    px_w: f32,
    centre_col: Color,
) {
    let ax_len = (px_w * 42.0).max(1e-4);
    draw_gizmo_arrow(gizmos, origin, u, ax_len, AxisDir::X.color(), false);
    draw_gizmo_arrow(gizmos, origin, v, ax_len, AxisDir::Y.color(), false);
    draw_screen_circle_3d(
        gizmos,
        origin,
        cam_right,
        cam_up,
        (px_w * 5.0).max(1e-5),
        centre_col,
    );
}

pub fn constraint_angle_arc_points(
    pa: Vec3,
    pb: Vec3,
    pc: Vec3,
    rot_n: Vec3,
    inverted: bool,
    world_per_px: f32,
) -> (Vec<Vec3>, Vec3, Vec3) {
    let ua = pa - pb;
    let uc = pc - pb;
    let lu = ua.length();
    let lc = uc.length();
    let u_p = (ua - rot_n * ua.dot(rot_n)).normalize_or_zero();
    let v_p = (uc - rot_n * uc.dot(rot_n)).normalize_or_zero();
    if u_p.length_squared() < 1e-6 || v_p.length_squared() < 1e-6 {
        return (Vec::new(), pb, rot_n);
    }
    let ccw_rad = rot_n
        .dot(u_p.cross(v_p))
        .atan2(u_p.dot(v_p))
        .rem_euclid(std::f32::consts::TAU);
    let sweep = if inverted {
        let rev = std::f32::consts::TAU - ccw_rad;
        if rev.abs() < 1e-4 { -std::f32::consts::TAU } else { -rev }
    } else {
        ccw_rad
    };
    let r = (lu.min(lc) * 0.42).clamp(
        (world_per_px * 26.0).max(1e-5),
        (world_per_px * 72.0).max(1e-4),
    );
    let segs = 28usize;
    let mut arc = Vec::with_capacity(segs + 1);
    for i in 0..=segs {
        let a = sweep * (i as f32 / segs as f32);
        arc.push(pb + (Quat::from_axis_angle(rot_n, a) * u_p) * r);
    }
    let mid = arc[segs / 2];
    (arc, mid, rot_n)
}

struct DistanceDimGeometry {
    base_a: Vec3,
    base_b: Vec3,
    ext_a: (Vec3, Vec3),
    ext_b: (Vec3, Vec3),
    bar_a: Vec3,
    bar_b: Vec3,
    dir: Vec3,
    perp: Vec3,
    label_anchor: Vec3,
}

fn compute_distance_dim_geometry(
    cn: &SketchConstraint,
    data: &SketchData,
    pa: Vec3,
    pb: Vec3,
    fallback_n: Vec3,
    cam_up: Vec3,
    px_w: f32,
) -> Option<DistanceDimGeometry> {
    let diff = pb - pa;
    if diff.length_squared() <= 1e-8 {
        return None;
    }
    let (ax_x, ax_y, ax_z) = data.constraint_local_axes();
    let offset_mag = cn.dim_offset.unwrap_or((px_w * 32.0).clamp(1e-5, 1.8));
    let tip_pad = (px_w * 5.5).max(1e-5);

    let (base_a, base_b, offset_dir) = if !cn.direct && cn.enable_x && !cn.enable_y && !cn.enable_z {
        let span = diff.dot(ax_x);
        if span.abs() <= 1e-5 {
            return None;
        }
        let b_pt = pa + ax_x * span;
        let prefer_z = data.support.frame().is_none() && fallback_n.dot(ax_y).abs() > 0.7;
        let ortho_ax = if prefer_z { ax_z } else { ax_y };
        let sign = if diff.dot(ortho_ax) < -1e-4 { -1.0 } else { 1.0 };
        (pa, b_pt, ortho_ax * sign)
    } else if !cn.direct && cn.enable_y && !cn.enable_x && !cn.enable_z {
        let span = diff.dot(ax_y);
        if span.abs() <= 1e-5 {
            return None;
        }
        let b_pt = pa + ax_y * span;
        let prefer_z = data.support.frame().is_none() && fallback_n.dot(ax_x).abs() > 0.7;
        let ortho_ax = if prefer_z { ax_z } else { ax_x };
        let sign = if diff.dot(ortho_ax) < -1e-4 { 1.0 } else { -1.0 };
        (pa, b_pt, ortho_ax * sign)
    } else if !cn.direct && cn.enable_z && !cn.enable_x && !cn.enable_y {
        let span = diff.dot(ax_z);
        if span.abs() <= 1e-5 {
            return None;
        }
        let prefer_y = data.support.frame().is_none() && fallback_n.dot(ax_x).abs() > 0.7;
        let ortho_ax = if prefer_y { ax_y } else { ax_x };
        let sign = if diff.dot(ortho_ax) < -1e-4 { -1.0 } else { 1.0 };
        (pa, pa + ax_z * span, ortho_ax * sign)
    } else {
        let d_dir = diff.normalize();
        let n_ref = data
            .support
            .frame()
            .map(|(_, _, _, n)| n)
            .unwrap_or(fallback_n);
        let mut p = n_ref.cross(d_dir).normalize_or_zero();
        if p.length_squared() <= 1e-4 {
            p = cam_up.cross(d_dir).normalize_or_zero();
        }
        if p.length_squared() <= 1e-4 {
            p = cam_up;
        }
        (pa, pb, p.normalize_or_zero())
    };

    let bar_vec = base_b - base_a;
    let bar_len = bar_vec.length();
    if bar_len <= 1e-5 {
        return None;
    }
    let dir = bar_vec / bar_len;
    let bar_a = base_a + offset_dir * offset_mag;
    let bar_b = base_b + offset_dir * offset_mag;
    let side_sign = if offset_mag < 0.0 { -1.0 } else { 1.0 };
    Some(DistanceDimGeometry {
        base_a,
        base_b,
        ext_a: (pa, bar_a + offset_dir * (side_sign * tip_pad)),
        ext_b: (pb, bar_b + offset_dir * (side_sign * tip_pad)),
        bar_a,
        bar_b,
        dir,
        perp: offset_dir,
        label_anchor: (bar_a + bar_b) * 0.5 + offset_dir * (side_sign * tip_pad * 0.5),
    })
}

pub fn constraint_world_label_anchor(
    cn: &SketchConstraint,
    data: &SketchData,
    pts: &[Vec3],
    fallback_n: Vec3,
    cam_right: Vec3,
    cam_up: Vec3,
    world_per_px: f32,
) -> Option<(Vec3, String)> {
    let pa = data.resolve_anchor_pos(cn.pt_a, pts)?;
    let pb = data.resolve_anchor_pos(cn.pt_b, pts).unwrap_or(pa);
    let prefix = if cn.is_reference { "(R) " } else { "" };
    match cn.kind {
        SketchConstraintKind::Distance => {
            let geom = compute_distance_dim_geometry(
                cn,
                data,
                pa,
                pb,
                fallback_n,
                cam_up,
                world_per_px,
            );
            let anchor = geom.as_ref().map(|g| g.label_anchor).unwrap_or_else(|| {
                (pa + pb) * 0.5 + (cam_right * 14.0 + cam_up * 20.0) * world_per_px
            });
            let text = if cn.direct {
                let conic_prefix = match data.is_diameter_pair(cn.pt_a, cn.pt_b) {
                    Some(true) => "Ø ",
                    Some(false) => "R ",
                    None => "",
                };
                let d_cur = pa.distance(pb);
                if d_cur <= 1e-4 && !cn.is_reference && cn.target_direct <= 1e-5 {
                    format!("{prefix}{conic_prefix}0.00")
                } else {
                    format!("{prefix}{conic_prefix}{d_cur:.2}")
                }
            } else {
                let d = pb - pa;
                let (ax_x, ax_y, ax_z) = data.constraint_local_axes();
                let is_datum = data.support.frame().is_some();
                let mut parts = Vec::new();
                if cn.enable_x {
                    parts.push(format!("{} {:.2}", if is_datum { "U" } else { "X" }, d.dot(ax_x)));
                }
                if cn.enable_y {
                    parts.push(format!("{} {:.2}", if is_datum { "V" } else { "Y" }, d.dot(ax_y)));
                }
                if cn.enable_z {
                    parts.push(format!("Z {:.2}", d.dot(ax_z)));
                }
                if parts.is_empty() {
                    format!("{prefix}--")
                } else {
                    format!("{prefix}{}", parts.join(" "))
                }
            };
            Some((anchor, text))
        }
        SketchConstraintKind::Angle => {
            let geom = compute_angle_dim_geometry(cn, data, pts, fallback_n, world_per_px)?;
            let deg = data.measured_angle_deg_for_pts(cn, pts, fallback_n);
            Some((geom.label_anchor, format!("{prefix}{:.1}°", deg)))
        }
        SketchConstraintKind::Fixed => {
            let label = format!("{prefix}Fix");
            Some((
                pa + (cam_right * 14.0 + cam_up * 20.0) * world_per_px,
                label,
            ))
        }
        SketchConstraintKind::Coincident => Some((
            (pa + pb) * 0.5 + (cam_right * 14.0 + cam_up * 16.0) * world_per_px,
            "⊙".to_owned(),
        )),
        SketchConstraintKind::PointOnObject => Some((
            pa + (cam_right * 15.0 - cam_up * 16.0) * world_per_px,
            "EF".to_owned(),
        )),
        SketchConstraintKind::Horizontal => Some((
            (pa + pb) * 0.5 + cam_up * (16.0 * world_per_px),
            "H".to_owned(),
        )),
        SketchConstraintKind::Vertical => Some((
            (pa + pb) * 0.5 + cam_right * (16.0 * world_per_px),
            "V".to_owned(),
        )),
        SketchConstraintKind::Parallel => {
            let mid_a = (pa + pb) * 0.5;
            let mid_b = cn
                .pt_c
                .and_then(|c| data.resolve_anchor_pos(c, pts))
                .zip(cn.pt_d.and_then(|d| data.resolve_anchor_pos(d, pts)))
                .map(|(pc, pd)| (pc + pd) * 0.5)
                .unwrap_or(mid_a);
            Some((
                (mid_a + mid_b) * 0.5 + cam_up * (14.0 * world_per_px),
                "//".to_owned(),
            ))
        }
        SketchConstraintKind::Perpendicular => {
            let pos = if cn.pt_b == cn.pt_c.unwrap_or(cn.pt_b) {
                pb + (cam_right * 14.0 + cam_up * 14.0) * world_per_px
            } else {
                let mid_a = (pa + pb) * 0.5;
                let mid_b = cn
                    .pt_c
                    .and_then(|c| data.resolve_anchor_pos(c, pts))
                    .zip(cn.pt_d.and_then(|d| data.resolve_anchor_pos(d, pts)))
                    .map(|(pc, pd)| (pc + pd) * 0.5)
                    .unwrap_or(mid_a);
                (mid_a + mid_b) * 0.5 + cam_up * (14.0 * world_per_px)
            };
            Some((pos, "⊥".to_owned()))
        }
        SketchConstraintKind::Tangent => {
            let ma = cn
                .edge_target
                .and_then(|t| data.edge_fix_target_midpoint(t, pts))
                .unwrap_or(pa);
            let mb = cn
                .edge_target_b
                .and_then(|t| data.edge_fix_target_midpoint(t, pts))
                .unwrap_or(pb);
            Some((
                (ma + mb) * 0.5 + cam_up * (14.0 * world_per_px),
                "T".to_owned(),
            ))
        }
        SketchConstraintKind::Symmetry => {
            let center = cn
                .pt_c
                .and_then(|c| data.resolve_anchor_pos(c, pts))
                .or_else(|| {
                    cn.edge_target
                        .and_then(|t| data.edge_fix_target_midpoint(t, pts))
                })
                .unwrap_or((pa + pb) * 0.5);
            Some((
                center + (cam_right * 14.0 + cam_up * 16.0) * world_per_px,
                "><".to_owned(),
            ))
        }
        SketchConstraintKind::Equal => {
            let mid_a = cn
                .edge_target
                .and_then(|t| data.edge_fix_target_midpoint(t, pts))
                .unwrap_or((pa + pb) * 0.5);
            let mid_b = cn
                .edge_target_b
                .and_then(|t| data.edge_fix_target_midpoint(t, pts))
                .or_else(|| {
                    cn.pt_c
                        .and_then(|c| data.resolve_anchor_pos(c, pts))
                        .zip(cn.pt_d.and_then(|d| data.resolve_anchor_pos(d, pts)))
                        .map(|(pc, pd)| (pc + pd) * 0.5)
                })
                .unwrap_or(mid_a);
            Some((
                (mid_a + mid_b) * 0.5 + cam_up * (14.0 * world_per_px),
                "=".to_owned(),
            ))
        }
    }
}

pub fn open_inline_constraint_edit(
    cn: &SketchConstraint,
    data: &SketchData,
    camera: &Camera,
    cam_gtf: &GlobalTransform,
    fallback_n: Vec3,
    ortho: bool,
    cam_dist: f32,
    win_h: f32,
) -> Option<InlineConstraintEdit> {
    if !matches!(
        cn.kind,
        SketchConstraintKind::Distance | SketchConstraintKind::Angle
    ) {
        return None;
    }
    let pts = data.vec3_points();
    let pa = data.resolve_anchor_pos(cn.pt_a, &pts)?;
    let pb = data.resolve_anchor_pos(cn.pt_b, &pts)?;
    let cam_pos = cam_gtf.translation();
    let cam_fwd = cam_gtf.rotation() * Vec3::NEG_Z;
    let cam_right = cam_gtf.rotation() * Vec3::X;
    let cam_up = cam_gtf.rotation() * Vec3::Y;
    let mid = (pa + pb) * 0.5;
    let px_w = world_per_pixel_at(mid, cam_pos, cam_fwd, ortho, cam_dist, win_h);
    let screen_pos = constraint_world_label_anchor(
        cn,
        data,
        &pts,
        fallback_n,
        cam_right,
        cam_up,
        px_w,
    )
    .and_then(|(wp, _)| project_world_to_screen(camera, cam_gtf, wp))
    .or_else(|| project_world_to_screen(camera, cam_gtf, mid))?;

    let (channel, buffer) = match cn.kind {
        SketchConstraintKind::Distance => {
            if cn.direct {
                let val = if cn.is_reference {
                    pa.distance(pb)
                } else {
                    cn.target_direct
                };
                (ConstraintChannel::Direct, format!("{val:.2}"))
            } else {
                let (ax_x, ax_y, ax_z) = data.constraint_local_axes();
                let d = pb - pa;
                if cn.enable_x && (!cn.enable_y || cn.target_x.abs() >= cn.target_y.abs()) {
                    let val = if cn.is_reference { d.dot(ax_x) } else { cn.target_x };
                    (ConstraintChannel::X, format!("{val:.2}"))
                } else if cn.enable_y {
                    let val = if cn.is_reference { d.dot(ax_y) } else { cn.target_y };
                    (ConstraintChannel::Y, format!("{val:.2}"))
                } else {
                    let val = if cn.is_reference { d.dot(ax_z) } else { cn.target_z };
                    (ConstraintChannel::Z, format!("{val:.2}"))
                }
            }
        }
        SketchConstraintKind::Angle => {
            let val = if cn.is_reference {
                cn.pt_c
                    .and_then(|c| data.resolve_anchor_pos(c, &pts))
                    .map(|pc| data.measured_angle_deg(cn, pa, pb, pc, fallback_n))
                    .unwrap_or(cn.target_angle_deg)
            } else {
                cn.target_angle_deg
            };
            (ConstraintChannel::Angle, format!("{val:.1}"))
        }
        _ => return None,
    };

    Some(InlineConstraintEdit {
        constraint_id: cn.id,
        channel,
        screen_pos,
        buffer,
        select_all_on_focus: true,
    })
}

#[allow(clippy::too_many_arguments)]
fn draw_sketch_constraints_3d(
    gizmos: &mut Gizmos,
    data: &SketchData,
    pts: &[Vec3],
    selected_ids: &[u64],
    selected_id: Option<u64>,
    conflicting_ids: &[u64],
    fallback_n: Vec3,
    cam_pos: Vec3,
    cam_fwd: Vec3,
    ortho: bool,
    cam_distance: f32,
    win_h: f32,
    cam_right: Vec3,
    cam_up: Vec3,
    _primary_c: Color,
    view_wp: WorkplaneKind,
    show_all: bool,
) {
    let in_planar_support = data.support.frame().is_some();
    for cn in &data.constraints {
        if !show_all && !cn.is_visible_in_workplane(view_wp, in_planar_support) {
            continue;
        }
        let Some(pa) = data.resolve_anchor_pos(cn.pt_a, pts) else {
            continue;
        };
        let pb = data.resolve_anchor_pos(cn.pt_b, pts).unwrap_or(pa);
        let mid_pt = (pa + pb) * 0.5;
        let px_w = world_per_pixel_at(mid_pt, cam_pos, cam_fwd, ortho, cam_distance, win_h);
        let tip_len = (px_w * 10.0).max(1e-5);
        let side_len = tip_len * 0.48;
        let is_sel = selected_id == Some(cn.id) || selected_ids.contains(&cn.id);
        let is_conflict = conflicting_ids.contains(&cn.id);
        let wp_rgb = cn.constraint_color_rgb(&data.support);
        let wp_col = Color::srgb(wp_rgb[0], wp_rgb[1], wp_rgb[2]);
        let col = if is_sel {
            Color::srgb(1.0, 0.72, 0.16)
        } else if is_conflict {
            Color::srgb(0.96, 0.24, 0.24)
        } else if cn.is_reference {
            wp_col.with_alpha(0.55)
        } else {
            wp_col
        };
        match cn.kind {
            SketchConstraintKind::Distance => {
                if let Some(g) =
                    compute_distance_dim_geometry(cn, data, pa, pb, fallback_n, cam_up, px_w)
                {
                    gizmos.line(g.ext_a.0, g.ext_a.1, col.with_alpha(0.45));
                    gizmos.line(g.ext_b.0, g.ext_b.1, col.with_alpha(0.45));
                    gizmos.line(g.bar_a, g.bar_b, col);
                    let tip_a = g.bar_a + g.dir * tip_len;
                    gizmos.line(g.bar_a, tip_a + g.perp * side_len, col);
                    gizmos.line(g.bar_a, tip_a - g.perp * side_len, col);
                    let tip_b = g.bar_b - g.dir * tip_len;
                    gizmos.line(g.bar_b, tip_b + g.perp * side_len, col);
                    gizmos.line(g.bar_b, tip_b - g.perp * side_len, col);
                } else {
                    let r = (px_w * 8.5).max(1e-5);
                    draw_screen_circle_3d(gizmos, pa, cam_right, cam_up, r, col);
                    draw_screen_circle_3d(
                        gizmos,
                        pa,
                        cam_right,
                        cam_up,
                        r * 1.45,
                        col.with_alpha(0.65),
                    );
                }
            }
            SketchConstraintKind::Angle => {
                let Some(g) = compute_angle_dim_geometry(cn, data, pts, fallback_n, px_w) else {
                    continue;
                };
                if let Some((ea, eb)) = g.ext_a {
                    gizmos.line(ea, eb, col.with_alpha(0.45));
                }
                if let Some((ec, ed)) = g.ext_b {
                    gizmos.line(ec, ed, col.with_alpha(0.45));
                }
                if g.arc.len() >= 2 {
                    for w in g.arc.windows(2) {
                        gizmos.line(w[0], w[1], col);
                    }
                    let tan0 = (g.arc[1] - g.arc[0]).normalize_or_zero();
                    let rad0 = g.rot_n.cross(tan0).normalize_or_zero();
                    gizmos.line(
                        g.arc[0],
                        g.arc[0] + tan0 * tip_len + rad0 * side_len,
                        col,
                    );
                    gizmos.line(
                        g.arc[0],
                        g.arc[0] + tan0 * tip_len - rad0 * side_len,
                        col,
                    );
                    let n = g.arc.len();
                    let tan1 = (g.arc[n - 2] - g.arc[n - 1]).normalize_or_zero();
                    let rad1 = g.rot_n.cross(tan1).normalize_or_zero();
                    gizmos.line(
                        g.arc[n - 1],
                        g.arc[n - 1] + tan1 * tip_len + rad1 * side_len,
                        col,
                    );
                    gizmos.line(
                        g.arc[n - 1],
                        g.arc[n - 1] + tan1 * tip_len - rad1 * side_len,
                        col,
                    );
                }
            }
            SketchConstraintKind::Fixed => {
                let r = (px_w * if is_sel { 9.5 } else { 7.8 }).max(1e-5);
                let b0 = pa - cam_right * (r * 0.72) - cam_up * (r * 0.72);
                let b1 = pa + cam_right * (r * 0.72) - cam_up * (r * 0.72);
                let b2 = pa + cam_right * (r * 0.72) + cam_up * (r * 0.25);
                let b3 = pa - cam_right * (r * 0.72) + cam_up * (r * 0.25);
                gizmos.line(b0, b1, col);
                gizmos.line(b1, b2, col);
                gizmos.line(b2, b3, col);
                gizmos.line(b3, b0, col);
                let top_center = pa + cam_up * (r * 0.45);
                let s0 = pa - cam_right * (r * 0.42) + cam_up * (r * 0.25);
                let s1 = pa - cam_right * (r * 0.42) + cam_up * (r * 0.88);
                let s2 = top_center + cam_up * (r * 0.55);
                let s3 = pa + cam_right * (r * 0.42) + cam_up * (r * 0.88);
                let s4 = pa + cam_right * (r * 0.42) + cam_up * (r * 0.25);
                gizmos.line(s0, s1, col);
                gizmos.line(s1, s2, col);
                gizmos.line(s2, s3, col);
                gizmos.line(s3, s4, col);
            }
            SketchConstraintKind::Coincident => {
                let r = (px_w * if is_sel { 9.5 } else { 7.4 }).max(1e-5);
                draw_screen_circle_3d(gizmos, pa, cam_right, cam_up, r, col);
                if pa.distance_squared(pb) > 1e-6 {
                    gizmos.line(pa, pb, col.with_alpha(0.7));
                }
            }
            SketchConstraintKind::PointOnObject => {
                let r = (px_w * if is_sel { 9.2 } else { 7.0 }).max(1e-5);
                // Diamond + inner ring marking bilateral sliding Edge Fix
                gizmos.line(pa - cam_right * r, pa + cam_up * r, col);
                gizmos.line(pa + cam_up * r, pa + cam_right * r, col);
                gizmos.line(pa + cam_right * r, pa - cam_up * r, col);
                gizmos.line(pa - cam_up * r, pa - cam_right * r, col);
                draw_screen_circle_3d(gizmos, pa, cam_right, cam_up, r * 0.55, col);
                // If selected, also show subtle guide to target midpoint / infinite gridline
                if is_sel
                    && let Some(target) = cn.edge_target
                    && let Some(tm) = data.edge_fix_target_midpoint(target, pts)
                {
                    gizmos.line(pa, tm, col.with_alpha(0.55));
                }
            }
            SketchConstraintKind::Horizontal | SketchConstraintKind::Vertical => {
                let (ax_x, ax_y, _) = data.constraint_local_axes();
                let axis = if cn.kind == SketchConstraintKind::Horizontal {
                    ax_x
                } else {
                    ax_y
                };
                let tick = (px_w * 9.0).max(1e-5);
                gizmos.line(mid_pt - axis * tick, mid_pt + axis * tick, col);
                if is_sel {
                    gizmos.line(pa, pb, col.with_alpha(0.65));
                }
            }
            SketchConstraintKind::Parallel => {
                let dir = (pb - pa).normalize_or_zero();
                let side = fallback_n.cross(dir).normalize_or_zero();
                let tick = (px_w * 7.5).max(1e-5);
                let gap = (px_w * 2.6).max(1e-5);
                for &m in &[
                    (pa + pb) * 0.5,
                    cn.pt_c
                        .and_then(|c| data.resolve_anchor_pos(c, pts))
                        .zip(cn.pt_d.and_then(|d| data.resolve_anchor_pos(d, pts)))
                        .map(|(pc, pd)| (pc + pd) * 0.5)
                        .unwrap_or((pa + pb) * 0.5),
                ] {
                    gizmos.line(m - dir * tick + side * gap, m + dir * tick + side * gap, col);
                    gizmos.line(m - dir * tick - side * gap, m + dir * tick - side * gap, col);
                }
            }
            SketchConstraintKind::Perpendicular => {
                if let (Some(pc), Some(pd)) = (
                    cn.pt_c.and_then(|c| data.resolve_anchor_pos(c, pts)),
                    cn.pt_d.and_then(|d| data.resolve_anchor_pos(d, pts)),
                ) {
                    let da = (pa - pb).normalize_or_zero();
                    let db = (pd - pc).normalize_or_zero();
                    let s = (px_w * 11.0).max(1e-5);
                    let corner = if cn.pt_b == cn.pt_c.unwrap_or(cn.pt_a) {
                        pb
                    } else {
                        ((pa + pb) * 0.5 + (pc + pd) * 0.5) * 0.5
                    };
                    if da.length_squared() > 0.5 && db.length_squared() > 0.5 {
                        let p1 = corner + da * s;
                        let p2 = corner + da * s + db * s;
                        let p3 = corner + db * s;
                        gizmos.line(p1, p2, col);
                        gizmos.line(p2, p3, col);
                    }
                }
            }
            SketchConstraintKind::Tangent => {
                let ma = cn
                    .edge_target
                    .and_then(|t| data.edge_fix_target_midpoint(t, pts))
                    .unwrap_or(pa);
                let mb = cn
                    .edge_target_b
                    .and_then(|t| data.edge_fix_target_midpoint(t, pts))
                    .unwrap_or(pb);
                let pos = (ma + mb) * 0.5;
                let r = (px_w * 7.5).max(1e-5);
                draw_screen_circle_3d(gizmos, pos, cam_right, cam_up, r, col);
                gizmos.line(pos - cam_right * (r * 1.4) + cam_up * r, pos + cam_right * (r * 1.4) + cam_up * r, col);
            }
            SketchConstraintKind::Symmetry => {
                let center = cn
                    .pt_c
                    .and_then(|c| data.resolve_anchor_pos(c, pts))
                    .or_else(|| {
                        cn.edge_target
                            .and_then(|t| data.edge_fix_target_midpoint(t, pts))
                    })
                    .unwrap_or((pa + pb) * 0.5);
                gizmos.line(pa, center, col.with_alpha(0.55));
                gizmos.line(pb, center, col.with_alpha(0.55));
                let r = (px_w * 6.0).max(1e-5);
                draw_screen_circle_3d(gizmos, center, cam_right, cam_up, r, col);
            }
            SketchConstraintKind::Equal => {
                let ma = cn
                    .edge_target
                    .and_then(|t| data.edge_fix_target_midpoint(t, pts))
                    .unwrap_or((pa + pb) * 0.5);
                let mb = cn
                    .edge_target_b
                    .and_then(|t| data.edge_fix_target_midpoint(t, pts))
                    .or_else(|| {
                        cn.pt_c
                            .and_then(|c| data.resolve_anchor_pos(c, pts))
                            .zip(cn.pt_d.and_then(|d| data.resolve_anchor_pos(d, pts)))
                            .map(|(pc, pd)| (pc + pd) * 0.5)
                    })
                    .unwrap_or(ma);
                let s = (px_w * 6.5).max(1e-5);
                let gap = (px_w * 2.4).max(1e-5);
                for m in [ma, mb] {
                    gizmos.line(m - cam_right * s + cam_up * gap, m + cam_right * s + cam_up * gap, col);
                    gizmos.line(m - cam_right * s - cam_up * gap, m + cam_right * s - cam_up * gap, col);
                }
            }
        }
    }
}

struct AngleDimGeometry {
    arc: Vec<Vec3>,
    label_anchor: Vec3,
    rot_n: Vec3,
    ext_a: Option<(Vec3, Vec3)>,
    ext_b: Option<(Vec3, Vec3)>,
}

fn compute_angle_dim_geometry(
    cn: &SketchConstraint,
    data: &SketchData,
    pts: &[Vec3],
    fallback_n: Vec3,
    px_w: f32,
) -> Option<AngleDimGeometry> {
    let pa = data.resolve_anchor_pos(cn.pt_a, pts)?;
    let pb = data.resolve_anchor_pos(cn.pt_b, pts)?;
    let pc = cn.pt_c.and_then(|c| data.resolve_anchor_pos(c, pts))?;
    let rot_n = data.angle_constraint_normal_for_pts(cn, pts, fallback_n);
    if let Some(pd_a) = cn.pt_d {
        let pd = data.resolve_anchor_pos(pd_a, pts)?;
        let u_raw = pb - pa;
        let v_raw = pd - pc;
        let u_p = (u_raw - rot_n * u_raw.dot(rot_n)).normalize_or_zero();
        let v_p = (v_raw - rot_n * v_raw.dot(rot_n)).normalize_or_zero();
        if u_p.length_squared() < 1e-6 || v_p.length_squared() < 1e-6 {
            return None;
        }
        let mid_seg1 = (pa + pb) * 0.5;
        let mid_seg2 = (pc + pd) * 0.5;
        let mid_all = (mid_seg1 + mid_seg2) * 0.5;
        let e1 = u_p;
        let e2 = rot_n.cross(e1).normalize_or_zero();
        let to2d = |p: Vec3| -> (f32, f32) {
            let d = p - pa;
            (d.dot(e1), d.dot(e2))
        };
        let a2 = to2d(pa);
        let b2 = to2d(pb);
        let c2 = to2d(pc);
        let d2 = to2d(pd);
        let du = (b2.0 - a2.0, b2.1 - a2.1);
        let dv = (d2.0 - c2.0, d2.1 - c2.1);
        let det = du.0 * dv.1 - du.1 * dv.0;
        let seg_scale = (u_raw.length() + v_raw.length()).max(0.5) * 4.0;
        let (apex, ext_a, ext_b) = if det.abs() > 1e-5 {
            let ac = (c2.0 - a2.0, c2.1 - a2.1);
            let s = (ac.0 * dv.1 - ac.1 * dv.0) / det;
            let cand_2d = (a2.0 + du.0 * s, a2.1 + du.1 * s);
            let depth = mid_all.dot(rot_n);
            let apex_plane = pa + e1 * cand_2d.0 + e2 * cand_2d.1;
            let cand_3d = apex_plane - rot_n * apex_plane.dot(rot_n) + rot_n * depth;
            if cand_3d.distance(mid_all) <= seg_scale {
                let near_a = if pa.distance_squared(cand_3d) <= pb.distance_squared(cand_3d) {
                    pa
                } else {
                    pb
                };
                let near_b = if pc.distance_squared(cand_3d) <= pd.distance_squared(cand_3d) {
                    pc
                } else {
                    pd
                };
                (
                    cand_3d,
                    (near_a.distance(cand_3d) > px_w * 4.0).then_some((near_a, cand_3d)),
                    (near_b.distance(cand_3d) > px_w * 4.0).then_some((near_b, cand_3d)),
                )
            } else {
                (mid_all, None, None)
            }
        } else {
            (mid_all, None, None)
        };

        let ccw_rad = rot_n
            .dot(u_p.cross(v_p))
            .atan2(u_p.dot(v_p))
            .rem_euclid(std::f32::consts::TAU);
        let r = (px_w * 36.0).max(1e-5);
        if ccw_rad.abs() < 0.03 || (std::f32::consts::TAU - ccw_rad).abs() < 0.03 {
            // Parallel (0 deg): draw two clean short tick bars and place pill clearly beside center.
            let perp = rot_n.cross(u_p).normalize_or_zero();
            let tick = vec![apex - u_p * (r * 0.4), apex + u_p * (r * 0.4)];
            return Some(AngleDimGeometry {
                arc: tick,
                label_anchor: apex + perp * (px_w * 18.0),
                rot_n,
                ext_a,
                ext_b,
            });
        }
        let sweep = if cn.inverted {
            let rev = std::f32::consts::TAU - ccw_rad;
            if rev.abs() < 1e-4 { -std::f32::consts::TAU } else { -rev }
        } else {
            ccw_rad
        };
        let segs = 28usize;
        let mut arc = Vec::with_capacity(segs + 1);
        for i in 0..=segs {
            let a = sweep * (i as f32 / segs as f32);
            arc.push(apex + (Quat::from_axis_angle(rot_n, a) * u_p) * r);
        }
        let mid = arc[segs / 2];
        Some(AngleDimGeometry {
            arc,
            label_anchor: mid,
            rot_n,
            ext_a,
            ext_b,
        })
    } else {
        let (arc, mid, rn) = constraint_angle_arc_points(pa, pb, pc, rot_n, cn.inverted, px_w);
        Some(AngleDimGeometry {
            arc,
            label_anchor: mid,
            rot_n: rn,
            ext_a: None,
            ext_b: None,
        })
    }
}

fn resolve_draw_stage_plane_normal(
    sk: &SketchDraftSession,
    cam_state: &ViewportCameraState,
    cam_fwd: Vec3,
) -> Vec3 {
    if let Some((_, _, _, n)) = sk.data.support.frame()
        && n.length_squared() > 1e-6
    {
        return n.normalize();
    }
    let wp = cam_state.active_workplane();
    if wp != WorkplaneKind::Free3D {
        return wp.normal();
    }
    let (_, _, free_n) = sk.free_3d_plane.axes();
    if free_n.length_squared() > 1e-6 {
        return free_n;
    }
    let f = (-cam_fwd).normalize_or_zero();
    if f.length_squared() > 1e-6 { f } else { Vec3::Z }
}

fn resolve_draw_stage_point(
    sk: &SketchDraftSession,
    center: Vec3,
    plane_normal: Vec3,
    ray: Ray3d,
    snap_opt: Option<&SnapHit>,
) -> Vec3 {
    if let Some(s) = snap_opt
        && (sk.parse_draw_numeric_input().is_some()
            || matches!(
                s.kind,
                SnapKind::Vertex
                    | SnapKind::MeshVertex
                    | SnapKind::Midpoint
                    | SnapKind::Intersect
                    | SnapKind::Grid
                    | SnapKind::Edge
                    | SnapKind::Axis(_)
            ))
    {
        return sk.data.support.project_point(s.world_pos);
    }
    if let Some(hit) = ray_plane_intersection(ray.origin, *ray.direction, center, plane_normal) {
        return sk.data.support.project_point(hit);
    }
    snap_opt
        .map(|s| sk.data.support.project_point(s.world_pos))
        .unwrap_or(center)
}

/// Resolves Point 2 (`P2`) of the 3-point perpendicular-radii Circle/Ellipse `[center, p1, p2]`:
/// - On a planar support (Datum Plane / XY / YZ / XZ): moves strictly along the perpendicular line
///   through `center` in the plane.
/// - In Free 3D: intersects the cursor ray with the 3D plane through `center` perpendicular to
///   `(p1 - center)` (or projects a 3D snap hit onto that perpendicular plane), allowing `P2` to
///   sweep freely to any 3D angle and radius!
/// - Snaps `R2 = R1` (exact Circle) when within 6% of `R1` or when `force_equal` (`Shift` / `Enter`).
fn resolve_circle_p2_point(
    sk: &SketchDraftSession,
    center: Vec3,
    p1: Vec3,
    plane_normal: Vec3,
    ray: Option<Ray3d>,
    snap_opt: Option<&SnapHit>,
    force_equal: bool,
) -> (Vec3, bool) {
    let u_vec = p1 - center;
    let r1 = u_vec.length().max(1e-4);
    let u = u_vec / r1;
    let v_fallback = plane_normal
        .cross(u)
        .try_normalize()
        .unwrap_or_else(|| {
            let alt = if u.y.abs() < 0.9 { Vec3::Y } else { Vec3::X };
            alt.cross(u).normalize()
        });

    let (v_dir, r2_raw) = if let Some((_, _, _, sn)) = sk.data.support.frame() {
        let sn_u = sn.normalize_or_zero();
        let v_base = sn_u.cross(u).try_normalize().unwrap_or(v_fallback);
        let raw_pt = if let Some(s) = snap_opt
            && matches!(
                s.kind,
                SnapKind::Vertex
                    | SnapKind::MeshVertex
                    | SnapKind::Midpoint
                    | SnapKind::Intersect
                    | SnapKind::Grid
                    | SnapKind::Edge
                    | SnapKind::Axis(_)
            ) {
            sk.data.support.project_point(s.world_pos)
        } else if let Some(r) = ray
            && let Some(hit) = ray_plane_intersection(r.origin, *r.direction, center, sn_u)
        {
            sk.data.support.project_point(hit)
        } else {
            snap_opt
                .map(|s| sk.data.support.project_point(s.world_pos))
                .unwrap_or(center + v_base * r1)
        };
        let signed = (raw_pt - center).dot(v_base);
        let dir = if signed < 0.0 { -v_base } else { v_base };
        (dir, signed.abs())
    } else {
        // Free 3D: allow P2 anywhere on the 3D plane perpendicular to `C -> P1`!
        let explicit_snap = snap_opt.filter(|s| {
            matches!(
                s.kind,
                SnapKind::Vertex
                    | SnapKind::MeshVertex
                    | SnapKind::Midpoint
                    | SnapKind::Intersect
                    | SnapKind::Grid
                    | SnapKind::Edge
                    | SnapKind::Axis(_)
            )
        });
        let v_perp = if let Some(s) = explicit_snap {
            let v_raw = s.world_pos - center;
            v_raw - u * v_raw.dot(u)
        } else if let Some(r) = ray {
            // Prefer intersecting the 3D plane orthogonal to `u` through `center`
            if r.direction.dot(u).abs() > 0.14
                && let Some(hit) = ray_plane_intersection(r.origin, *r.direction, center, u)
            {
                hit - center
            } else if let Some(hit) =
                ray_plane_intersection(r.origin, *r.direction, center, plane_normal)
            {
                let vr = hit - center;
                vr - u * vr.dot(u)
            } else {
                v_fallback * r1
            }
        } else if let Some(s) = snap_opt {
            let vr = s.world_pos - center;
            vr - u * vr.dot(u)
        } else {
            v_fallback * r1
        };
        if v_perp.length() > 1e-4 {
            (v_perp.normalize(), v_perp.length())
        } else {
            (v_fallback, r1)
        }
    };

    if let Some((typed_r2, _)) = sk.parse_draw_numeric_input()
        && typed_r2.abs() >= 1e-4
    {
        let r2 = typed_r2.abs();
        let is_eq = (r2 - r1).abs() <= 1e-3 * r1.max(r2).max(1.0);
        return (sk.data.support.project_point(center + v_dir * r2), is_eq);
    }

    let snapped_eq = force_equal || r2_raw < 1e-4 || (r2_raw - r1).abs() <= r1 * 0.06;
    let r2 = if snapped_eq { r1 } else { r2_raw.max(1e-3) };
    (sk.data.support.project_point(center + v_dir * r2), snapped_eq)
}

/// Finds the closest valid polyline/polygon corner under the cursor for interactive 3D Fillet / Chamfer.
fn pick_hovered_sketch_corner(
    sk: &SketchDraftSession,
    cursor: Pos2,
    camera: &Camera,
    cam_gtf: &GlobalTransform,
) -> Option<CornerPreview> {
    let is_fillet = sk.draw_tool == DrawToolKind::Fillet;
    let param = if is_fillet {
        sk.fillet_radius
    } else {
        sk.chamfer_distance
    };
    let mut best: Option<(f32, CornerPreview)> = None;
    for seg in &sk.data.segments {
        if !matches!(
            seg.effective_kind(),
            CurvePrimitiveKind::Polyline | CurvePrimitiveKind::Line
        ) {
            continue;
        }
        let n = seg.point_indices.len();
        if n < 3 {
            continue;
        }
        let slot_range = if seg.closed { 0..n } else { 1..(n - 1) };
        for slot in slot_range {
            let prev_slot = (slot + n - 1) % n;
            let next_slot = (slot + 1) % n;
            let (Some(&ia), Some(&ib), Some(&ic)) = (
                seg.point_indices.get(prev_slot),
                seg.point_indices.get(slot),
                seg.point_indices.get(next_slot),
            ) else {
                continue;
            };
            let (Some(&pa_arr), Some(&pb_arr), Some(&pc_arr)) = (
                sk.data.points.get(ia),
                sk.data.points.get(ib),
                sk.data.points.get(ic),
            ) else {
                continue;
            };
            let pb = Vec3::from_array(pb_arr);
            let Some(sp) = project_world_to_screen(camera, cam_gtf, pb) else {
                continue;
            };
            let d_px = sp.distance(cursor);
            if d_px > 20.0 {
                continue;
            }
            if best.as_ref().is_some_and(|(bd, _)| d_px >= *bd) {
                continue;
            }
            let pa = Vec3::from_array(pa_arr);
            let pc = Vec3::from_array(pc_arr);
            let Some((trim_a, trim_b, arc_mid, eff_val)) =
                SketchData::evaluate_3d_corner_trim(pa, pb, pc, param, is_fillet)
            else {
                continue;
            };
            let arc_samples = if let Some(mid) = arc_mid {
                crate::cad_sketch::sample_three_point_arc(trim_a, mid, trim_b, 20)
            } else {
                vec![trim_a, trim_b]
            };
            best = Some((
                d_px,
                CornerPreview {
                    segment_id: seg.id,
                    corner_slot: slot,
                    corner_pos: pb,
                    trim_a,
                    trim_b,
                    arc_mid,
                    arc_samples,
                    effective_value: eff_val,
                    is_fillet,
                },
            ));
        }
    }
    best.map(|(_, cp)| cp)
}

/// Picks the closest curve/line under the cursor for the interactive viewport Split Knife tool.
/// Automatically snaps to 50% Midpoint within 10px, or honors typed percentage (`sk.draw_numeric_buf`).
fn pick_hovered_split_cut(
    sk: &SketchDraftSession,
    cursor: Pos2,
    camera: &Camera,
    cam_gtf: &GlobalTransform,
    fallback_n: Vec3,
) -> Option<SplitCutPreview> {
    let thresh_px = 18.0_f32;
    let typed_pct = sk
        .parse_draw_numeric_input()
        .map(|(v, _)| if v > 1.0 { (v / 100.0).clamp(0.005, 0.995) } else { v.clamp(0.005, 0.995) });

    let mut candidates: Vec<EdgeTargetRef> = Vec::new();
    for ch in &sk.data.chains {
        candidates.push(EdgeTargetRef::Chain(ch.id));
    }
    let chained: std::collections::BTreeSet<u64> = sk
        .data
        .chains
        .iter()
        .flat_map(|c| c.segment_ids.iter().copied())
        .collect();
    for seg in &sk.data.segments {
        if !chained.contains(&seg.id) {
            candidates.push(EdgeTargetRef::Segment(seg.id));
        }
    }

    let mut best: Option<(f32, SplitCutPreview)> = None;
    for host in candidates {
        let poly = sk.data.evaluate_target_raw_polyline(host, fallback_n, 0.008);
        if poly.len() < 2 {
            continue;
        }
        let mut cum = Vec::with_capacity(poly.len());
        cum.push(0.0_f32);
        for w in poly.windows(2) {
            let prev = *cum.last().unwrap_or(&0.0);
            cum.push(prev + w[0].distance(w[1]));
        }
        let total_len = *cum.last().unwrap_or(&0.0);
        if total_len <= 1e-6 {
            continue;
        }
        let mut best_seg_d = f32::INFINITY;
        let mut best_t = 0.5_f32;
        let mut best_wp = poly[0];
        let mut best_tan = Vec3::X;
        let mut best_sp = cursor;

        for (i, w) in poly.windows(2).enumerate() {
            let Some(sa) = project_world_to_screen(camera, cam_gtf, w[0]) else {
                continue;
            };
            let Some(sb) = project_world_to_screen(camera, cam_gtf, w[1]) else {
                continue;
            };
            let ab = sb - sa;
            let ab_sq = ab.length_sq();
            let u = if ab_sq > 1e-6 {
                ((cursor - sa).dot(ab) / ab_sq).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let sp = sa + ab * u;
            let d_px = sp.distance(cursor);
            if d_px < best_seg_d {
                best_seg_d = d_px;
                let seg_len = w[0].distance(w[1]);
                best_t = ((cum[i] + seg_len * u) / total_len).clamp(0.005, 0.995);
                best_wp = w[0].lerp(w[1], u);
                best_tan = (w[1] - w[0]).try_normalize().unwrap_or(Vec3::X);
                best_sp = sp;
            }
        }

        if best_seg_d <= thresh_px && best.as_ref().is_none_or(|(bd, _)| best_seg_d < *bd) {
            let mut final_t = best_t;
            let mut snapped_mid = false;
            if let Some(tp) = typed_pct {
                final_t = tp;
            } else {
                let mid_wp = crate::cad_sketch::sample_polyline_at_t(&poly, 0.5);
                if let Some(mid_sp) = project_world_to_screen(camera, cam_gtf, mid_wp)
                    && mid_sp.distance(cursor) <= 10.0
                {
                    final_t = 0.5;
                    snapped_mid = true;
                }
            }
            let wp = if (final_t - best_t).abs() > 1e-4 {
                crate::cad_sketch::sample_polyline_at_t(&poly, final_t)
            } else {
                best_wp
            };
            let sp = project_world_to_screen(camera, cam_gtf, wp).unwrap_or(best_sp);
            best = Some((
                best_seg_d,
                SplitCutPreview {
                    host,
                    t: final_t,
                    world_pos: wp,
                    tangent: best_tan,
                    screen_pos: sp,
                    arc_pos: total_len * final_t,
                    total_len,
                    snapped_mid,
                },
            ));
        }
    }
    best.map(|(_, c)| c)
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
fn hit_test_sketch_constraint(
    data: &SketchData,
    cursor: Pos2,
    camera: &Camera,
    cam_gtf: &GlobalTransform,
    fallback_n: Vec3,
    ortho: bool,
    cam_distance: f32,
    win_h: f32,
) -> Option<u64> {
    hit_test_sketch_constraint_in_view(
        data,
        cursor,
        camera,
        cam_gtf,
        fallback_n,
        ortho,
        cam_distance,
        win_h,
        WorkplaneKind::Free3D,
        true,
    )
}

#[allow(clippy::too_many_arguments)]
fn hit_test_sketch_constraint_in_view(
    data: &SketchData,
    cursor: Pos2,
    camera: &Camera,
    cam_gtf: &GlobalTransform,
    fallback_n: Vec3,
    ortho: bool,
    cam_distance: f32,
    win_h: f32,
    view_wp: WorkplaneKind,
    show_all: bool,
) -> Option<u64> {
    if data.constraints.is_empty() {
        return None;
    }
    let cam_pos = cam_gtf.translation();
    let cam_fwd = cam_gtf.rotation() * Vec3::NEG_Z;
    let cam_right = cam_gtf.rotation() * Vec3::X;
    let cam_up = cam_gtf.rotation() * Vec3::Y;
    let pts = data.vec3_points();
    let in_planar_support = data.support.frame().is_some();
    let mut best: Option<(f32, u64)> = None;
    for cn in &data.constraints {
        if !show_all && !cn.is_visible_in_workplane(view_wp, in_planar_support) {
            continue;
        }
        let (Some(pa), Some(pb)) = (
            data.resolve_anchor_pos(cn.pt_a, &pts),
            data.resolve_anchor_pos(cn.pt_b, &pts),
        ) else {
            continue;
        };
        let px_w = world_per_pixel_at(
            (pa + pb) * 0.5,
            cam_pos,
            cam_fwd,
            ortho,
            cam_distance,
            win_h,
        );
        // Check floating value badge hit box directly so clicking the pill works for Dropper & double-click!
        if let Some((wp, lbl)) = constraint_world_label_anchor(
            cn,
            data,
            &pts,
            fallback_n,
            cam_right,
            cam_up,
            px_w,
        ) && let Some(sp) = project_world_to_screen(camera, cam_gtf, wp)
        {
            let w = (lbl.chars().count() as f32 * 6.8 + 14.0).max(32.0);
            let label_rect = bevy_egui::egui::Rect::from_center_size(sp, bevy_egui::egui::vec2(w, 22.0));
            if label_rect.contains(cursor) {
                let d = 2.0_f32;
                if best.is_none_or(|(bd, _)| d < bd) {
                    best = Some((d, cn.id));
                }
            }
        }
        match cn.kind {
            SketchConstraintKind::Distance => {
                if let Some(g) =
                    compute_distance_dim_geometry(cn, data, pa, pb, fallback_n, cam_up, px_w)
                {
                    for (seg_a, seg_b, max_d) in [
                        (g.bar_a, g.bar_b, 16.0_f32),
                        (g.ext_a.0, g.ext_a.1, 10.0_f32),
                        (g.ext_b.0, g.ext_b.1, 10.0_f32),
                    ] {
                        if let (Some(sa), Some(sb)) = (
                            project_world_to_screen(camera, cam_gtf, seg_a),
                            project_world_to_screen(camera, cam_gtf, seg_b),
                        ) {
                            let d = screen_distance_to_segment(cursor, sa, sb);
                            if d <= max_d && best.is_none_or(|(bd, _)| d < bd) {
                                best = Some((d, cn.id));
                            }
                        }
                    }
                } else if let Some(sp) = project_world_to_screen(camera, cam_gtf, pa) {
                    let d = sp.distance(cursor);
                    if d <= 16.0 && best.is_none_or(|(bd, _)| d < bd) {
                        best = Some((d, cn.id));
                    }
                }
            }
            SketchConstraintKind::Angle => {
                let Some(g) = compute_angle_dim_geometry(cn, data, &pts, fallback_n, px_w) else {
                    continue;
                };
                for w in g.arc.windows(2) {
                    if let (Some(sa), Some(sb)) = (
                        project_world_to_screen(camera, cam_gtf, w[0]),
                        project_world_to_screen(camera, cam_gtf, w[1]),
                    ) {
                        let d = screen_distance_to_segment(cursor, sa, sb);
                        if d <= 15.0 && best.is_none_or(|(bd, _)| d < bd) {
                            best = Some((d, cn.id));
                        }
                    }
                }
            }
            SketchConstraintKind::Fixed
            | SketchConstraintKind::Coincident
            | SketchConstraintKind::PointOnObject => {
                if let Some(sp) = project_world_to_screen(camera, cam_gtf, pa) {
                    let d = sp.distance(cursor);
                    if d <= 15.0 && best.is_none_or(|(bd, _)| d < bd) {
                        best = Some((d, cn.id));
                    }
                }
            }
            SketchConstraintKind::Horizontal
            | SketchConstraintKind::Vertical
            | SketchConstraintKind::Parallel
            | SketchConstraintKind::Perpendicular
            | SketchConstraintKind::Tangent
            | SketchConstraintKind::Symmetry
            | SketchConstraintKind::Equal => {
                let mid = (pa + pb) * 0.5;
                if let Some(sp) = project_world_to_screen(camera, cam_gtf, mid) {
                    let d = sp.distance(cursor);
                    if d <= 16.0 && best.is_none_or(|(bd, _)| d < bd) {
                        best = Some((d, cn.id));
                    }
                }
            }
        }
    }
    best.map(|(_, id)| id)
}

/// Draws a crisp screen-space dotted construction line connecting grouped vertices (Bezier/NURBS/FitPoint/None/Circle).
fn draw_dotted_construction_line(
    gizmos: &mut Gizmos,
    a: Vec3,
    b: Vec3,
    color: Color,
    px_w: f32,
) {
    let ab = b - a;
    let total = ab.length();
    if total <= 1e-5 {
        return;
    }
    let dir = ab / total;
    let dot_step = (px_w * 7.5).max(total / 120.0).max(1e-4);
    let dot_len = (px_w * 2.4).min(dot_step * 0.42).max(1e-5);
    let mut s = dot_step * 0.35;
    while s < total {
        let s1 = (s + dot_len).min(total);
        gizmos.line(a + dir * s, a + dir * s1, color);
        s += dot_step;
    }
}

/// Picks the closest sketch edge, construction segment (Bezier/NURBS/FitPoint/None/Circle), curve,
/// or (when explicitly enabled) Local/Global Axis or visible Gridline under the cursor.
#[allow(clippy::too_many_arguments)]
fn pick_sketch_edge_fix_target(
    sk: &SketchDraftSession,
    cursor: Pos2,
    ray: Ray3d,
    camera: &Camera,
    cam_gtf: &GlobalTransform,
    fallback_n: Vec3,
    px_w: f32,
    grid_params: (u8, f32),
    allow_axes: bool,
    allow_gridlines: bool,
) -> Option<(EdgeFixTarget, Option<HandleTarget>)> {
    let pts = sk.data.vec3_points();
    let mut best: Option<(f32, EdgeFixTarget, Option<HandleTarget>)> = None;

    // 1) Check exact straight & dotted construction edges across ALL groups (Curviline, None, Bezier, NURBS, FitPoint, Arc, Circle/Ellipse)
    for seg in &sk.data.segments {
        let n = seg.point_indices.len();
        if n < 2 {
            continue;
        }
        let ek = seg.effective_kind();
        let is_curviline = matches!(
            ek,
            CurvePrimitiveKind::Line | CurvePrimitiveKind::Polyline | CurvePrimitiveKind::None
        );
        let edge_pairs: Vec<(usize, usize)> =
            if matches!(ek, CurvePrimitiveKind::Circle | CurvePrimitiveKind::Ellipse) && n == 3 {
                vec![
                    (seg.point_indices[0], seg.point_indices[1]),
                    (seg.point_indices[0], seg.point_indices[2]),
                ]
            } else {
                let count = if seg.closed { n } else { n - 1 };
                (0..count)
                    .map(|ei| (seg.point_indices[ei], seg.point_indices[(ei + 1) % n]))
                    .collect()
            };
        let hit_thresh = if is_curviline { 11.0 } else { 9.5 };
        // Slight +1.2px preference for smooth evaluated curve when directly overlapping its construction segment
        let tie_bias = if is_curviline { 0.0 } else { 1.2 };
        for (ei, (ia, ib)) in edge_pairs.into_iter().enumerate() {
            let (Some(&pa), Some(&pb)) = (pts.get(ia), pts.get(ib)) else {
                continue;
            };
            if let (Some(sa), Some(sb)) = (
                project_world_to_screen(camera, cam_gtf, pa),
                project_world_to_screen(camera, cam_gtf, pb),
            ) {
                let d = screen_distance_to_segment(cursor, sa, sb);
                let score = d + tie_bias;
                if d <= hit_thresh && best.is_none_or(|(bd, _, _)| score < bd) {
                    best = Some((
                        score,
                        EdgeFixTarget::SegmentEdge {
                            seg_id: seg.id,
                            edge_idx: ei,
                        },
                        Some(HandleTarget::Segment(seg.id)),
                    ));
                }
            }
        }
    }

    // 2) Check curved segments, chains, and split pieces via evaluated polylines
    for entry in sk.data.evaluated_segments_with_options(fallback_n, px_w, true) {
        let edge_target = match entry.target {
            HandleTarget::Segment(gid) => {
                // Skip straight segments already handled with exact sub-edge index above
                if sk.data.segments.iter().any(|s| {
                    s.id == gid
                        && matches!(
                            s.effective_kind(),
                            CurvePrimitiveKind::Line
                                | CurvePrimitiveKind::Polyline
                                | CurvePrimitiveKind::None
                        )
                }) {
                    continue;
                }
                EdgeFixTarget::CurveSegment(gid)
            }
            HandleTarget::SplitPiece {
                split_id,
                piece_idx,
            } => EdgeFixTarget::SplitPiece {
                split_id,
                piece_idx,
            },
            HandleTarget::Chain(cid) => {
                let Some(first_sid) = sk
                    .data
                    .chains
                    .iter()
                    .find(|c| c.id == cid)
                    .and_then(|c| c.segment_ids.first().copied())
                else {
                    continue;
                };
                EdgeFixTarget::CurveSegment(first_sid)
            }
            _ => continue,
        };
        for w in entry.polyline.windows(2) {
            if let (Some(sa), Some(sb)) = (
                project_world_to_screen(camera, cam_gtf, w[0]),
                project_world_to_screen(camera, cam_gtf, w[1]),
            ) {
                let d = screen_distance_to_segment(cursor, sa, sb);
                if d <= 10.5 && best.is_none_or(|(bd, _, _)| d < bd) {
                    best = Some((d, edge_target, Some(entry.target)));
                }
            }
        }
    }

    // 3) Optional Reference Line Picking (strictly gated so bare Select clicks NEVER randomly hit gridlines or block box-select!)
    if (allow_axes || allow_gridlines) && best.is_none() {
        let (grid_plane_mode, grid_step_raw) = grid_params;
        let step = grid_step_raw.max(1e-4);
        let mut consider_ref_line = |d_px: f32, max_px: f32, bias: f32, target: EdgeFixTarget| {
            let score = d_px + bias;
            if d_px <= max_px && best.is_none_or(|(bd, _, _)| score < bd) {
                best = Some((score, target, None));
            }
        };

        if let Some((po, pu, pv, pn)) = sk.data.support.frame() {
            let is_custom = matches!(sk.data.support, SketchPlaneSupport::CustomPlane { .. });
            if let Some(hit) = ray_plane_intersection(ray.origin, *ray.direction, po, pn) {
                let rel = hit - po;
                let u = rel.dot(pu).clamp(-500.0, 500.0);
                let v = rel.dot(pv).clamp(-500.0, 500.0);

                if allow_axes {
                    // Local U Axis (v = 0)
                    if let Some(sp) = project_world_to_screen(camera, cam_gtf, po + pu * u) {
                        consider_ref_line(
                            sp.distance(cursor),
                            6.5,
                            0.0,
                            EdgeFixTarget::LocalDatumAxis(ConstraintAxisRef::X),
                        );
                    }
                    // Local V Axis (u = 0)
                    if let Some(sp) = project_world_to_screen(camera, cam_gtf, po + pv * v) {
                        consider_ref_line(
                            sp.distance(cursor),
                            6.5,
                            0.0,
                            EdgeFixTarget::LocalDatumAxis(ConstraintAxisRef::Y),
                        );
                    }
                }

                // Visible Local Datum Gridlines (ONLY when Datum Grid is ON and explicitly requested!)
                if allow_gridlines && is_custom && sk.plane_grid_visible {
                    let iu = (u / step).round() * step;
                    let iv = (v / step).round() * step;
                    if iv.abs() > step * 0.25
                        && let Some(sp) =
                            project_world_to_screen(camera, cam_gtf, po + pu * u + pv * iv)
                    {
                        consider_ref_line(
                            sp.distance(cursor),
                            6.0,
                            2.5,
                            EdgeFixTarget::GridLine {
                                is_local: true,
                                slide_axis: ConstraintAxisRef::X,
                                offset_a: iv,
                                offset_b: 0.0,
                            },
                        );
                    }
                    if iu.abs() > step * 0.25
                        && let Some(sp) =
                            project_world_to_screen(camera, cam_gtf, po + pu * iu + pv * v)
                    {
                        consider_ref_line(
                            sp.distance(cursor),
                            6.0,
                            2.5,
                            EdgeFixTarget::GridLine {
                                is_local: true,
                                slide_axis: ConstraintAxisRef::Y,
                                offset_a: iu,
                                offset_b: 0.0,
                            },
                        );
                    }
                }
            }
        } else {
            if allow_axes {
                // Free 3D Mode: Global World X, Y, Z principal axes
                for (ax_ref, ax_v) in [
                    (ConstraintAxisRef::X, Vec3::X),
                    (ConstraintAxisRef::Y, Vec3::Y),
                    (ConstraintAxisRef::Z, Vec3::Z),
                ] {
                    let (t_ray, t_ax) =
                        closest_params_lines(ray.origin, *ray.direction, Vec3::ZERO, ax_v);
                    if t_ray > 0.05 {
                        let wp = ax_v * t_ax.clamp(-500.0, 500.0);
                        if let Some(sp) = project_world_to_screen(camera, cam_gtf, wp) {
                            consider_ref_line(
                                sp.distance(cursor),
                                6.5,
                                0.0,
                                EdgeFixTarget::GlobalAxis(ax_ref),
                            );
                        }
                    }
                }
            }
            if allow_gridlines {
                // Visible Global World Gridlines on the active viewport grid plane (Ruler + Shift only!)
                let (u_ax, v_ax, grid_n) = match grid_plane_mode {
                    1 => (Vec3::X, Vec3::Z, Vec3::Y),
                    2 => (Vec3::Y, Vec3::Z, Vec3::X),
                    _ => (Vec3::X, Vec3::Y, Vec3::Z),
                };
                if let Some(hit) =
                    ray_plane_intersection(ray.origin, *ray.direction, Vec3::ZERO, grid_n)
                {
                    let u = hit.dot(u_ax).clamp(-500.0, 500.0);
                    let v = hit.dot(v_ax).clamp(-500.0, 500.0);
                    let iu = (u / step).round() * step;
                    let iv = (v / step).round() * step;

                    if iv.abs() > step * 0.25
                        && let Some(sp) =
                            project_world_to_screen(camera, cam_gtf, u_ax * u + v_ax * iv)
                    {
                        let target = match grid_plane_mode {
                            1 => EdgeFixTarget::GridLine {
                                is_local: false,
                                slide_axis: ConstraintAxisRef::X,
                                offset_a: 0.0,
                                offset_b: iv,
                            },
                            2 => EdgeFixTarget::GridLine {
                                is_local: false,
                                slide_axis: ConstraintAxisRef::Y,
                                offset_a: 0.0,
                                offset_b: iv,
                            },
                            _ => EdgeFixTarget::GridLine {
                                is_local: false,
                                slide_axis: ConstraintAxisRef::X,
                                offset_a: iv,
                                offset_b: 0.0,
                            },
                        };
                        consider_ref_line(sp.distance(cursor), 6.0, 2.5, target);
                    }
                    if iu.abs() > step * 0.25
                        && let Some(sp) =
                            project_world_to_screen(camera, cam_gtf, u_ax * iu + v_ax * v)
                    {
                        let target = match grid_plane_mode {
                            1 => EdgeFixTarget::GridLine {
                                is_local: false,
                                slide_axis: ConstraintAxisRef::Z,
                                offset_a: iu,
                                offset_b: 0.0,
                            },
                            2 => EdgeFixTarget::GridLine {
                                is_local: false,
                                slide_axis: ConstraintAxisRef::Z,
                                offset_a: 0.0,
                                offset_b: iu,
                            },
                            _ => EdgeFixTarget::GridLine {
                                is_local: false,
                                slide_axis: ConstraintAxisRef::Y,
                                offset_a: iu,
                                offset_b: 0.0,
                            },
                        };
                        consider_ref_line(sp.distance(cursor), 6.0, 2.5, target);
                    }
                }
            }
        }
    }

    best.map(|(_, et, ht)| (et, ht))
}

/// Finds up to `max_count` sketch `EdgeFixTarget`s (edges, curves, Local/Global Axes, and visible Gridlines)
/// passing within world tolerance of `pos`, excluding any edge/curve that owns `exclude_pt`.
#[allow(clippy::too_many_arguments)]
fn pick_sketch_edge_targets_near_point(
    data: &SketchData,
    pos: Vec3,
    fallback_n: Vec3,
    px_w: f32,
    exclude_pt: usize,
    max_count: usize,
    plane_grid_visible: bool,
    grid_params: (u8, f32),
) -> Vec<EdgeFixTarget> {
    let pts = data.vec3_points();
    let tol = (px_w * 8.0).max(0.025);
    let mut hits: Vec<(f32, EdgeFixTarget)> = Vec::new();

    for seg in &data.segments {
        if seg.point_indices.contains(&exclude_pt) {
            continue;
        }
        let ek = seg.effective_kind();
        let is_straight = matches!(
            ek,
            CurvePrimitiveKind::Line | CurvePrimitiveKind::Polyline | CurvePrimitiveKind::None
        );
        if is_straight && seg.point_indices.len() >= 2 {
            let n = seg.point_indices.len();
            let edge_count = if seg.closed { n } else { n - 1 };
            for ei in 0..edge_count {
                let ia = seg.point_indices[ei];
                let ib = seg.point_indices[(ei + 1) % n];
                let (Some(&pa), Some(&pb)) = (pts.get(ia), pts.get(ib)) else {
                    continue;
                };
                let ab = pb - pa;
                let len_sq = ab.length_squared();
                if len_sq < 1e-8 {
                    continue;
                }
                let t = ((pos - pa).dot(ab) / len_sq).clamp(0.0, 1.0);
                let proj = pa + ab * t;
                let d = pos.distance(proj);
                if d <= tol {
                    hits.push((
                        d,
                        EdgeFixTarget::SegmentEdge {
                            seg_id: seg.id,
                            edge_idx: ei,
                        },
                    ));
                }
            }
        } else if !is_straight && seg.point_indices.len() >= 2 {
            let poly = data.evaluate_target_raw_polyline(
                crate::cad_sketch::EdgeTargetRef::Segment(seg.id),
                fallback_n,
                px_w.min(0.015),
            );
            let mut min_d = f32::INFINITY;
            for w in poly.windows(2) {
                let ab = w[1] - w[0];
                let l2 = ab.length_squared();
                let t = if l2 > 1e-8 {
                    ((pos - w[0]).dot(ab) / l2).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                min_d = min_d.min(pos.distance(w[0] + ab * t));
            }
            if min_d <= tol {
                hits.push((min_d, EdgeFixTarget::CurveSegment(seg.id)));
            }
        }
    }

    // Also detect Local Datum Axes / visible Local Gridlines OR Global Axes / World Gridlines passing through `pos`
    let (grid_plane_mode, grid_step_raw) = grid_params;
    let step = grid_step_raw.max(1e-4);
    let ref_tol = (tol * 0.5).min(step * 0.12).max(1.5e-3);
    if let Some((po, pu, pv, pn)) = data.support.frame() {
        let rel = pos - po;
        if rel.dot(pn).abs() <= tol {
            let u = rel.dot(pu);
            let v = rel.dot(pv);
            if v.abs() <= ref_tol {
                hits.push((
                    v.abs() + 1e-4,
                    EdgeFixTarget::LocalDatumAxis(ConstraintAxisRef::X),
                ));
            } else if plane_grid_visible && matches!(data.support, SketchPlaneSupport::CustomPlane { .. }) {
                let iv = (v / step).round() * step;
                if (v - iv).abs() <= ref_tol && iv.abs() > step * 0.25 {
                    hits.push((
                        (v - iv).abs() + 2e-4,
                        EdgeFixTarget::GridLine {
                            is_local: true,
                            slide_axis: ConstraintAxisRef::X,
                            offset_a: iv,
                            offset_b: 0.0,
                        },
                    ));
                }
            }
            if u.abs() <= ref_tol {
                hits.push((
                    u.abs() + 1e-4,
                    EdgeFixTarget::LocalDatumAxis(ConstraintAxisRef::Y),
                ));
            } else if plane_grid_visible && matches!(data.support, SketchPlaneSupport::CustomPlane { .. }) {
                let iu = (u / step).round() * step;
                if (u - iu).abs() <= ref_tol && iu.abs() > step * 0.25 {
                    hits.push((
                        (u - iu).abs() + 2e-4,
                        EdgeFixTarget::GridLine {
                            is_local: true,
                            slide_axis: ConstraintAxisRef::Y,
                            offset_a: iu,
                            offset_b: 0.0,
                        },
                    ));
                }
            }
        }
    } else {
        for (ax_ref, ax_v) in [
            (ConstraintAxisRef::X, Vec3::X),
            (ConstraintAxisRef::Y, Vec3::Y),
            (ConstraintAxisRef::Z, Vec3::Z),
        ] {
            let d = (pos - ax_v * pos.dot(ax_v)).length();
            if d <= ref_tol {
                hits.push((d + 1e-4, EdgeFixTarget::GlobalAxis(ax_ref)));
            }
        }
        let (u_ax, v_ax, grid_n) = match grid_plane_mode {
            1 => (Vec3::X, Vec3::Z, Vec3::Y),
            2 => (Vec3::Y, Vec3::Z, Vec3::X),
            _ => (Vec3::X, Vec3::Y, Vec3::Z),
        };
        if pos.dot(grid_n).abs() <= ref_tol {
            let u = pos.dot(u_ax);
            let v = pos.dot(v_ax);
            let iu = (u / step).round() * step;
            let iv = (v / step).round() * step;
            if (v - iv).abs() <= ref_tol && iv.abs() > step * 0.25 {
                let t = match grid_plane_mode {
                    1 => EdgeFixTarget::GridLine {
                        is_local: false,
                        slide_axis: ConstraintAxisRef::X,
                        offset_a: 0.0,
                        offset_b: iv,
                    },
                    2 => EdgeFixTarget::GridLine {
                        is_local: false,
                        slide_axis: ConstraintAxisRef::Y,
                        offset_a: 0.0,
                        offset_b: iv,
                    },
                    _ => EdgeFixTarget::GridLine {
                        is_local: false,
                        slide_axis: ConstraintAxisRef::X,
                        offset_a: iv,
                        offset_b: 0.0,
                    },
                };
                hits.push(((v - iv).abs() + 2e-4, t));
            }
            if (u - iu).abs() <= ref_tol && iu.abs() > step * 0.25 {
                let t = match grid_plane_mode {
                    1 => EdgeFixTarget::GridLine {
                        is_local: false,
                        slide_axis: ConstraintAxisRef::Z,
                        offset_a: iu,
                        offset_b: 0.0,
                    },
                    2 => EdgeFixTarget::GridLine {
                        is_local: false,
                        slide_axis: ConstraintAxisRef::Z,
                        offset_a: 0.0,
                        offset_b: iu,
                    },
                    _ => EdgeFixTarget::GridLine {
                        is_local: false,
                        slide_axis: ConstraintAxisRef::Y,
                        offset_a: iu,
                        offset_b: 0.0,
                    },
                };
                hits.push(((u - iu).abs() + 2e-4, t));
            }
        }
    }

    hits.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut out = Vec::new();
    for (_, target) in hits {
        if !out.iter().any(|t: &EdgeFixTarget| t.approx_eq(target)) {
            out.push(target);
            if out.len() >= max_count {
                break;
            }
        }
    }
    out
}

/// Applies FreeCAD-style Auto-Constraints to a newly placed sketch vertex `idx` based on the live snap
/// and inferred geometric hint — works identically in BOTH Datum Planes and Free 3D!
#[allow(clippy::too_many_arguments)]
fn apply_draw_snap_auto_constraints(
    sk: &mut SketchDraftSession,
    idx: usize,
    snap_opt: Option<SnapHit>,
    auto_hint: Option<AutoConstraintHint>,
    appended: bool,
    prev_end_idx: Option<usize>,
    prev_seg_info: Option<(usize, usize, Vec3, Vec3)>,
    fallback_n: Vec3,
    px_w: f32,
    grid_params: (u8, f32),
) {
    if !sk.auto_constraints {
        return;
    }
    let wp = sk.effective_constraint_workplane();
    let on_plane = sk.data.support.frame().is_some();
    let pt_anchor = ConstraintAnchor::Point(idx);
    let mut created_any = false;

    if let Some(snap) = snap_opt {
        if snap.is_origin {
            let orig = if on_plane {
                ConstraintAnchor::PlaneOrigin
            } else {
                ConstraintAnchor::WorldOrigin
            };
            if sk.data.get_or_create_coincident_constraint(pt_anchor, orig).is_some() {
                created_any = true;
            }
        } else {
            match snap.kind {
                SnapKind::Vertex => {
                    // Snap to an existing sketch vertex -> persistent Coincident constraint!
                    let existing = sk.data.points.iter().enumerate().find_map(|(pi, arr)| {
                        if pi != idx
                            && Some(pi) != prev_end_idx
                            && Vec3::from_array(*arr).distance(snap.world_pos) < 1e-3
                        {
                            Some(pi)
                        } else {
                            None
                        }
                    });
                    if let Some(other_pi) = existing
                        && sk
                            .data
                            .get_or_create_coincident_constraint(
                                pt_anchor,
                                ConstraintAnchor::Point(other_pi),
                            )
                            .is_some()
                    {
                        created_any = true;
                    }
                }
                SnapKind::Intersect => {
                    let targets = pick_sketch_edge_targets_near_point(
                        &sk.data,
                        snap.world_pos,
                        fallback_n,
                        px_w,
                        idx,
                        2,
                        sk.plane_grid_visible,
                        grid_params,
                    );
                    for t in targets {
                        if sk
                            .data
                            .get_or_create_point_on_object_constraint(idx, t)
                            .is_some()
                        {
                            created_any = true;
                        }
                    }
                }
                SnapKind::Midpoint => {
                    let tol = (px_w * 8.0).max(0.025);
                    let pts = sk.data.vec3_points();
                    let mut found_pair: Option<(usize, usize)> = None;
                    for seg in &sk.data.segments {
                        if seg.point_indices.contains(&idx) {
                            continue;
                        }
                        if seg.point_indices.len() < 2 {
                            continue;
                        }
                        let n = seg.point_indices.len();
                        let ec = if seg.closed { n } else { n - 1 };
                        for ei in 0..ec {
                            let ia = seg.point_indices[ei];
                            let ib = seg.point_indices[(ei + 1) % n];
                            if let (Some(&pa), Some(&pb)) = (pts.get(ia), pts.get(ib))
                                && ((pa + pb) * 0.5).distance(snap.world_pos) <= tol
                            {
                                found_pair = Some((ia, ib));
                                break;
                            }
                        }
                        if found_pair.is_some() {
                            break;
                        }
                    }
                    if let Some((ia, ib)) = found_pair
                        && sk
                            .data
                            .get_or_create_symmetry_point_constraint(
                                ConstraintAnchor::Point(ia),
                                ConstraintAnchor::Point(ib),
                                pt_anchor,
                            )
                            .is_some()
                    {
                        created_any = true;
                    }
                }
                SnapKind::Edge => {
                    let targets = pick_sketch_edge_targets_near_point(
                        &sk.data,
                        snap.world_pos,
                        fallback_n,
                        px_w,
                        idx,
                        1,
                        sk.plane_grid_visible,
                        grid_params,
                    );
                    for t in targets {
                        if sk
                            .data
                            .get_or_create_point_on_object_constraint(idx, t)
                            .is_some()
                        {
                            created_any = true;
                        }
                    }
                }
                SnapKind::Axis(ax) if sk.draw_axis_lock.is_none() => {
                    if snap.source_pos.is_some() {
                        // Axis guide emitted from active draw anchor -> Horizontal/Vertical with previous vertex!
                        if appended
                            && let Some(prev_i) = prev_end_idx
                            && prev_i != idx
                        {
                            let a = ConstraintAnchor::Point(prev_i);
                            match ax {
                                AxisDir::X => {
                                    if sk.data.get_or_create_horizontal_constraint(a, pt_anchor, wp).is_some() {
                                        created_any = true;
                                    }
                                }
                                AxisDir::Y => {
                                    if sk.data.get_or_create_vertical_constraint(a, pt_anchor, wp).is_some() {
                                        created_any = true;
                                    }
                                }
                                AxisDir::Z => {}
                            }
                        }
                    } else {
                        // True principal Local Datum Axis or Global World Axis through Origin!
                        let axis_ref = match ax {
                            AxisDir::X => ConstraintAxisRef::X,
                            AxisDir::Y => ConstraintAxisRef::Y,
                            AxisDir::Z => ConstraintAxisRef::Z,
                        };
                        let target = if on_plane && ax != AxisDir::Z {
                            EdgeFixTarget::LocalDatumAxis(axis_ref)
                        } else {
                            EdgeFixTarget::GlobalAxis(axis_ref)
                        };
                        if sk
                            .data
                            .get_or_create_point_on_object_constraint(idx, target)
                            .is_some()
                        {
                            created_any = true;
                        }
                    }
                }
                SnapKind::Grid => {
                    // Attach Point-on-Object to the snapped visible Gridline(s) / principal Axis(es)
                    let step = grid_params.1.max(1e-4);
                    let gtol = (step * 0.05).clamp(1e-4, 0.01);
                    let mut grid_targets: Vec<EdgeFixTarget> = Vec::new();
                    if let Some((po, pu, pv, _)) = sk.data.support.frame() {
                        if sk.plane_grid_visible || !matches!(sk.data.support, SketchPlaneSupport::CustomPlane { .. }) {
                            let rel = snap.world_pos - po;
                            let u = rel.dot(pu);
                            let v = rel.dot(pv);
                            let iu = (u / step).round() * step;
                            let iv = (v / step).round() * step;
                            if (v - iv).abs() <= gtol {
                                grid_targets.push(if iv.abs() <= gtol {
                                    EdgeFixTarget::LocalDatumAxis(ConstraintAxisRef::X)
                                } else {
                                    EdgeFixTarget::GridLine {
                                        is_local: true,
                                        slide_axis: ConstraintAxisRef::X,
                                        offset_a: iv,
                                        offset_b: 0.0,
                                    }
                                });
                            }
                            if (u - iu).abs() <= gtol {
                                grid_targets.push(if iu.abs() <= gtol {
                                    EdgeFixTarget::LocalDatumAxis(ConstraintAxisRef::Y)
                                } else {
                                    EdgeFixTarget::GridLine {
                                        is_local: true,
                                        slide_axis: ConstraintAxisRef::Y,
                                        offset_a: iu,
                                        offset_b: 0.0,
                                    }
                                });
                            }
                        }
                    } else {
                        let (grid_plane_mode, _) = grid_params;
                        let (u_ax, v_ax) = match grid_plane_mode {
                            1 => (Vec3::X, Vec3::Z),
                            2 => (Vec3::Y, Vec3::Z),
                            _ => (Vec3::X, Vec3::Y),
                        };
                        let u = snap.world_pos.dot(u_ax);
                        let v = snap.world_pos.dot(v_ax);
                        let iu = (u / step).round() * step;
                        let iv = (v / step).round() * step;
                        if (v - iv).abs() <= gtol {
                            grid_targets.push(match grid_plane_mode {
                                1 if iv.abs() <= gtol => EdgeFixTarget::GlobalAxis(ConstraintAxisRef::X),
                                1 => EdgeFixTarget::GridLine {
                                    is_local: false,
                                    slide_axis: ConstraintAxisRef::X,
                                    offset_a: 0.0,
                                    offset_b: iv,
                                },
                                2 if iv.abs() <= gtol => EdgeFixTarget::GlobalAxis(ConstraintAxisRef::Y),
                                2 => EdgeFixTarget::GridLine {
                                    is_local: false,
                                    slide_axis: ConstraintAxisRef::Y,
                                    offset_a: 0.0,
                                    offset_b: iv,
                                },
                                _ if iv.abs() <= gtol => EdgeFixTarget::GlobalAxis(ConstraintAxisRef::X),
                                _ => EdgeFixTarget::GridLine {
                                    is_local: false,
                                    slide_axis: ConstraintAxisRef::X,
                                    offset_a: iv,
                                    offset_b: 0.0,
                                },
                            });
                        }
                        if (u - iu).abs() <= gtol {
                            grid_targets.push(match grid_plane_mode {
                                1 if iu.abs() <= gtol => EdgeFixTarget::GlobalAxis(ConstraintAxisRef::Z),
                                1 => EdgeFixTarget::GridLine {
                                    is_local: false,
                                    slide_axis: ConstraintAxisRef::Z,
                                    offset_a: iu,
                                    offset_b: 0.0,
                                },
                                2 if iu.abs() <= gtol => EdgeFixTarget::GlobalAxis(ConstraintAxisRef::Z),
                                2 => EdgeFixTarget::GridLine {
                                    is_local: false,
                                    slide_axis: ConstraintAxisRef::Z,
                                    offset_a: 0.0,
                                    offset_b: iu,
                                },
                                _ if iu.abs() <= gtol => EdgeFixTarget::GlobalAxis(ConstraintAxisRef::Y),
                                _ => EdgeFixTarget::GridLine {
                                    is_local: false,
                                    slide_axis: ConstraintAxisRef::Y,
                                    offset_a: iu,
                                    offset_b: 0.0,
                                },
                            });
                        }
                    }
                    for t in grid_targets {
                        if sk
                            .data
                            .get_or_create_point_on_object_constraint(idx, t)
                            .is_some()
                        {
                            created_any = true;
                        }
                    }
                }
                _ => {}
            }
        }
    }

    if let Some(hint) = auto_hint {
        match hint {
            AutoConstraintHint::Horizontal => {
                if appended
                    && let Some(prev_i) = prev_end_idx
                    && prev_i != idx
                    && sk
                        .data
                        .get_or_create_horizontal_constraint(
                            ConstraintAnchor::Point(prev_i),
                            pt_anchor,
                            wp,
                        )
                        .is_some()
                {
                    created_any = true;
                }
            }
            AutoConstraintHint::Vertical => {
                if appended
                    && let Some(prev_i) = prev_end_idx
                    && prev_i != idx
                    && sk
                        .data
                        .get_or_create_vertical_constraint(
                            ConstraintAnchor::Point(prev_i),
                            pt_anchor,
                            wp,
                        )
                        .is_some()
                {
                    created_any = true;
                }
            }
            AutoConstraintHint::Perpendicular => {
                if appended
                    && let Some((pp_i, p_i, _, _)) = prev_seg_info
                    && pp_i != idx
                    && p_i != idx
                    && sk
                        .data
                        .get_or_create_perpendicular_constraint(
                            ConstraintAnchor::Point(pp_i),
                            ConstraintAnchor::Point(p_i),
                            ConstraintAnchor::Point(p_i),
                            pt_anchor,
                            wp,
                        )
                        .is_some()
                {
                    created_any = true;
                }
            }
            _ => {}
        }
    }

    if created_any {
        sk.data.solve_constraints(&[]);
        sk.refresh_solver_diagnostics();
    }
}

fn build_external_edge_ref(
    obj: &CadSceneObject,
    tf: &Transform,
    other_sk: &SketchData,
    target: EdgeTargetRef,
    fallback_n: Vec3,
    px_w: f32,
) -> Option<ExternalEdgeRef> {
    let local_poly = other_sk.evaluate_target_raw_polyline(target, fallback_n, px_w.min(0.01));
    if local_poly.len() < 2 {
        return None;
    }
    let m = tf.to_matrix();
    let cached_polyline: Vec<[f32; 3]> = local_poly
        .into_iter()
        .map(|p| m.transform_point3(p).to_array())
        .collect();
    Some(ExternalEdgeRef {
        sketch_uid: obj.created_order,
        sketch_name: obj.name.clone(),
        target: Some(target),
        cached_polyline,
    })
}

fn find_external_edge_near_world_point(
    world_pt: Vec3,
    editing_e: Option<Entity>,
    items: &Query<SceneSnapshotQueryItem<'_>>,
    fallback_n: Vec3,
    max_dist: f32,
    exclude: Option<(Entity, EdgeTargetRef)>,
) -> Option<ExternalEdgePick> {
    let mut best: Option<(f32, ExternalEdgePick)> = None;
    for (e, obj, tf, _, _, sk_opt, _, _, _) in items.iter() {
        if !obj.visible || Some(e) == editing_e {
            continue;
        }
        let Some(other_sk) = sk_opt else {
            continue;
        };
        let m = tf.to_matrix();
        for tgt in other_sk.addressable_edges() {
            if exclude == Some((e, tgt)) {
                continue;
            }
            let local_poly = other_sk.evaluate_target_raw_polyline(tgt, fallback_n, 0.008);
            if local_poly.len() < 2 {
                continue;
            }
            let w_poly: Vec<Vec3> = local_poly.iter().map(|&p| m.transform_point3(p)).collect();
            let (mut t_best, pt_best) = crate::cad_sketch::closest_arc_t_on_polyline(&w_poly, world_pt);
            let d = pt_best.distance(world_pt);
            if t_best < 0.05 {
                t_best = 0.0;
            } else if t_best > 0.95 {
                t_best = 1.0;
            }
            if d <= max_dist && best.as_ref().is_none_or(|(bd, _)| d < *bd) {
                best = Some((
                    d,
                    ExternalEdgePick {
                        sketch_entity: e,
                        ext_ref: ExternalEdgeRef {
                            sketch_uid: obj.created_order,
                            sketch_name: obj.name.clone(),
                            target: Some(tgt),
                            cached_polyline: w_poly.into_iter().map(|p| p.to_array()).collect(),
                        },
                        t_param: t_best,
                        world_anchor: pt_best,
                    },
                ));
            }
        }
    }
    best.map(|(_, p)| p)
}

#[allow(clippy::too_many_arguments)]
fn pick_external_sketch_blend_target(
    cursor: Pos2,
    camera: &Camera,
    cam_gtf: &GlobalTransform,
    fallback_n: Vec3,
    px_w: f32,
    editing_e: Option<Entity>,
    items: &Query<SceneSnapshotQueryItem<'_>>,
) -> Option<ExternalEdgePick> {
    let mut best_pt: Option<(f32, Vec3, Entity, &CadSceneObject, &Transform, &SketchData)> = None;
    for (e, obj, tf, _, _, sk_opt, _, _, _) in items.iter() {
        if !obj.visible || Some(e) == editing_e {
            continue;
        }
        let Some(other_sk) = sk_opt else {
            continue;
        };
        let m = tf.to_matrix();
        for &arr in &other_sk.points {
            let wp = m.transform_point3(Vec3::from_array(arr));
            if let Some(sp) = project_world_to_screen(camera, cam_gtf, wp) {
                let d = sp.distance(cursor);
                if d <= 13.0 && best_pt.as_ref().is_none_or(|b| d < b.0) {
                    best_pt = Some((d, wp, e, obj, tf, other_sk));
                }
            }
        }
    }
    if let Some((_, wp, e, obj, tf, other_sk)) = best_pt {
        let m = tf.to_matrix();
        let mut best_edge: Option<(f32, EdgeTargetRef, f32, ExternalEdgeRef)> = None;
        for tgt in other_sk.addressable_edges() {
            let local_poly = other_sk.evaluate_target_raw_polyline(tgt, fallback_n, 0.008);
            if local_poly.len() < 2 {
                continue;
            }
            let w_poly: Vec<Vec3> = local_poly.iter().map(|&p| m.transform_point3(p)).collect();
            let (mut t, close_p) = crate::cad_sketch::closest_arc_t_on_polyline(&w_poly, wp);
            let dist = close_p.distance(wp);
            if t < 0.05 {
                t = 0.0;
            } else if t > 0.95 {
                t = 1.0;
            }
            if dist <= 0.2 && best_edge.as_ref().is_none_or(|b| dist < b.0) {
                best_edge = Some((
                    dist,
                    tgt,
                    t,
                    ExternalEdgeRef {
                        sketch_uid: obj.created_order,
                        sketch_name: obj.name.clone(),
                        target: Some(tgt),
                        cached_polyline: w_poly.into_iter().map(|p| p.to_array()).collect(),
                    },
                ));
            }
        }
        if let Some((_, _tgt, t, ext_ref)) = best_edge {
            return Some(ExternalEdgePick {
                sketch_entity: e,
                ext_ref,
                t_param: t,
                world_anchor: wp,
            });
        }
    }

    let mut best_curve: Option<(f32, ExternalEdgePick)> = None;
    for (e, obj, tf, _, _, sk_opt, _, _, _) in items.iter() {
        if !obj.visible || Some(e) == editing_e {
            continue;
        }
        let Some(other_sk) = sk_opt else {
            continue;
        };
        let m = tf.to_matrix();
        for tgt in other_sk.addressable_edges() {
            let local_poly = other_sk.evaluate_target_raw_polyline(tgt, fallback_n, px_w.max(0.008));
            if local_poly.len() < 2 {
                continue;
            }
            let w_poly: Vec<Vec3> = local_poly.iter().map(|&p| m.transform_point3(p)).collect();
            for w in w_poly.windows(2) {
                if let (Some(sa), Some(sb)) = (
                    project_world_to_screen(camera, cam_gtf, w[0]),
                    project_world_to_screen(camera, cam_gtf, w[1]),
                ) {
                    let d = screen_distance_to_segment(cursor, sa, sb);
                    if d <= 11.0 && best_curve.as_ref().is_none_or(|b| d < b.0) {
                        let mid = (w[0] + w[1]) * 0.5;
                        let (mut t, cp) = crate::cad_sketch::closest_arc_t_on_polyline(&w_poly, mid);
                        if t < 0.05 {
                            t = 0.0;
                        } else if t > 0.95 {
                            t = 1.0;
                        }
                        if let Some(ext_ref) =
                            build_external_edge_ref(obj, tf, other_sk, tgt, fallback_n, px_w)
                        {
                            best_curve = Some((
                                d,
                                ExternalEdgePick {
                                    sketch_entity: e,
                                    ext_ref,
                                    t_param: t,
                                    world_anchor: cp,
                                },
                            ));
                        }
                    }
                }
            }
        }
    }
    best_curve.map(|(_, p)| p)
}

fn execute_blend_with_scene_externals(
    tool: &mut ActiveToolState,
    items: &Query<SceneSnapshotQueryItem<'_>>,
    fallback_n: Vec3,
) -> Result<String, &'static str> {
    let editing_e = tool.editing_entity();
    let Some(ref mut sk) = tool.sketch_draft else {
        return Err("Open a sketch to create a Blend curve");
    };
    sk.finish_draw_stroke();

    // Case 1: 2 curves/endpoints selected on external sketches (blending between 2 separate sketches from a 3rd sketch)
    if sk.selected_external_blends.len() >= 2 {
        let a = sk.selected_external_blends[0].clone();
        let b = sk.selected_external_blends[1].clone();
        if let Some(bid) = sk.data.create_cross_blend(
            None,
            Some(a.ext_ref),
            a.t_param,
            None,
            Some(b.ext_ref),
            b.t_param,
            2,
            fallback_n,
        ) {
            sk.select_blend(bid);
            return Ok("Created G2 Cross-Sketch Blend Curve".to_owned());
        }
    }

    // Case 2: 1 external pick + 1 internal curve/endpoint (2nd sketch bridging another sketch)
    if sk.selected_external_blends.len() == 1 {
        let ext_a = sk.selected_external_blends[0].clone();
        let internal_edges = sk.selected_edge_refs();
        let (int_edge, int_t) = if let Some(&eb) = internal_edges.first() {
            let poly_b = sk.data.evaluate_target_raw_polyline(eb, fallback_n, 0.008);
            let tb = if poly_b.len() >= 2 {
                let d0 = poly_b[0].distance(ext_a.world_anchor);
                let d1 = poly_b.last().unwrap().distance(ext_a.world_anchor);
                if d0 <= d1 { 0.0 } else { 1.0 }
            } else {
                0.0
            };
            (Some(eb), tb)
        } else if let Some(&pi) = sk.selected_points.first() {
            let wp = Vec3::from_array(*sk.data.points.get(pi).ok_or("Missing point")?);
            let mut found = None;
            for tgt in sk.data.addressable_edges() {
                let poly = sk.data.evaluate_target_raw_polyline(tgt, fallback_n, 0.01);
                let (mut t, close_p) = crate::cad_sketch::closest_arc_t_on_polyline(&poly, wp);
                if close_p.distance(wp) <= 0.35 {
                    if t < 0.05 {
                        t = 0.0;
                    } else if t > 0.95 {
                        t = 1.0;
                    }
                    found = Some((tgt, t));
                    break;
                }
            }
            if let Some((tgt, t)) = found {
                (Some(tgt), t)
            } else {
                (None, 0.0)
            }
        } else {
            (None, 0.0)
        };
        if let Some(eb) = int_edge
            && let Some(bid) = sk.data.create_cross_blend(
                None,
                Some(ext_a.ext_ref),
                ext_a.t_param,
                Some(eb),
                None,
                int_t,
                2,
                fallback_n,
            )
        {
            sk.select_blend(bid);
            return Ok("Created G2 Cross-Sketch Blend Curve".to_owned());
        }
    }

    // Case 3: Standard internal blend (2 internal curves or 2 internal endpoints)
    if let Ok(msg) = sk.create_blend_from_selection(fallback_n) {
        return Ok(msg);
    }

    // Case 4: 2 vertices in current sketch snapped onto endpoints of two separate external sketches (or 1 internal + 1 external)
    if sk.selected_points.len() == 2 {
        let pa_idx = sk.selected_points[0];
        let pb_idx = sk.selected_points[1];
        let pa = Vec3::from_array(*sk.data.points.get(pa_idx).ok_or("Invalid point")?);
        let pb = Vec3::from_array(*sk.data.points.get(pb_idx).ok_or("Invalid point")?);

        let find_internal = |pi: usize| -> Option<(EdgeTargetRef, f32)> {
            let wp = Vec3::from_array(*sk.data.points.get(pi)?);
            for tgt in sk.data.addressable_edges() {
                let poly = sk.data.evaluate_target_raw_polyline(tgt, fallback_n, 0.01);
                let (mut t, cp) = crate::cad_sketch::closest_arc_t_on_polyline(&poly, wp);
                if cp.distance(wp) <= 0.35 {
                    if t < 0.05 {
                        t = 0.0;
                    } else if t > 0.95 {
                        t = 1.0;
                    }
                    return Some((tgt, t));
                }
            }
            None
        };

        let int_a = find_internal(pa_idx);
        let int_b = find_internal(pb_idx);
        let ext_a = if int_a.is_none() {
            find_external_edge_near_world_point(pa, editing_e, items, fallback_n, 0.35, None)
        } else {
            None
        };
        let excl_b = ext_a
            .as_ref()
            .and_then(|ex| ex.ext_ref.target.map(|t| (ex.sketch_entity, t)));
        let ext_b = if int_b.is_none() {
            find_external_edge_near_world_point(pb, editing_e, items, fallback_n, 0.35, excl_b)
        } else {
            None
        };

        let (ea, xa, ta) = if let Some((edge, t)) = int_a {
            (Some(edge), None, t)
        } else if let Some(ex) = ext_a {
            (None, Some(ex.ext_ref), ex.t_param)
        } else {
            return Err("Select 2 curves or endpoints (internal or external sketches) to Blend");
        };
        let (eb, xb, tb) = if let Some((edge, t)) = int_b {
            (Some(edge), None, t)
        } else if let Some(ex) = ext_b {
            (None, Some(ex.ext_ref), ex.t_param)
        } else {
            return Err("Select 2 curves or endpoints (internal or external sketches) to Blend");
        };
        if let Some(bid) = sk.data.create_cross_blend(ea, xa, ta, eb, xb, tb, 2, fallback_n) {
            sk.select_blend(bid);
            return Ok("Created G2 Cross-Sketch Blend Curve".to_owned());
        }
    }

    Err("Select 2 curves or 2 endpoints (in this or another sketch) to Blend")
}

/// Continuously keeps every `Dependent` Sketch synchronized with its parent `DatumPlaneData` frame
/// and refreshes any Cross-Sketch `Blend` cached polylines live when source sketches change.
pub fn sync_dependent_sketches_to_planes(
    mut tool: ResMut<ActiveToolState>,
    planes: Query<(Entity, &CadSceneObject, &DatumPlaneData), Without<SketchData>>,
    mut sketches: Query<
        (Entity, &CadSceneObject, &Transform, &mut CadTopology, &mut SketchData),
        Without<DatumPlaneData>,
    >,
    mut cache_reset: ResMut<OverlaySyncCacheReset>,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    let mut plane_frames: Vec<(u64, String, Vec3, Vec3, Vec3, Vec3)> = Vec::new();
    for (e, obj, pl) in &planes {
        if let Some(ref draft) = tool.plane_draft
            && draft.editing_entity == Some(e)
        {
            let uid = if draft.data.uid != 0 {
                draft.data.uid
            } else {
                pl.uid.max(obj.created_order)
            };
            let (o, u, v, n) = draft.data.world_axes();
            plane_frames.push((uid, draft.name.clone(), o, u, v, n));
        } else {
            let uid = pl.uid.max(obj.created_order);
            let (o, u, v, n) = pl.world_axes();
            plane_frames.push((uid, obj.name.clone(), o, u, v, n));
        }
    }
    if let Some(ref draft) = tool.plane_draft
        && draft.editing_entity.is_none()
        && draft.data.uid != 0
    {
        let (o, u, v, n) = draft.data.world_axes();
        plane_frames.push((draft.data.uid, draft.name.clone(), o, u, v, n));
    }

    let mut any_changed = false;
    if !plane_frames.is_empty() {
        let find_match = |sup: &SketchPlaneSupport| -> Option<&(u64, String, Vec3, Vec3, Vec3, Vec3)> {
            if !sup.is_dependent() {
                return None;
            }
            let target_uid = sup.plane_uid().filter(|&u| u != 0);
            if let Some(uid) = target_uid
                && let Some(hit) = plane_frames.iter().find(|f| f.0 == uid)
            {
                return Some(hit);
            }
            let sup_disp = sup.display_name();
            plane_frames
                .iter()
                .find(|f| format!("Plane · {}", f.1) == sup_disp)
        };

        for (e, _, _, mut topo, mut sk) in &mut sketches {
            if tool.is_editing_entity(e) {
                continue;
            }
            if let Some(&(uid, ref name, o, u, v, n)) = find_match(&sk.support)
                && sk.sync_to_plane_frame(name.clone(), uid, o, u, v, n)
            {
                *topo = sk.build_topology(n);
                any_changed = true;
            }
        }
        if let Some(ref mut sk_draft) = tool.sketch_draft
            && let Some(&(uid, ref name, o, u, v, n)) = find_match(&sk_draft.data.support)
            && sk_draft.data.sync_to_plane_frame(name.clone(), uid, o, u, v, n)
        {
            any_changed = true;
        }
    }

    // Live-sync cross-sketch blend endpoints if any sketch in scene uses ext_a / ext_b
    let has_cross_blends = tool.sketch_draft.as_ref().is_some_and(|s| {
        s.data
            .blends
            .iter()
            .any(|b| b.ext_a.is_some() || b.ext_b.is_some())
    }) || sketches.iter().any(|(_, _, _, _, s)| {
        s.blends
            .iter()
            .any(|b| b.ext_a.is_some() || b.ext_b.is_some())
    });
    if has_cross_blends {
        let mut src_polys: Vec<(u64, String, EdgeTargetRef, Vec<[f32; 3]>)> = Vec::new();
        for (e, obj, tf, _, sk) in &sketches {
            if tool.is_editing_entity(e) {
                continue;
            }
            let m = tf.to_matrix();
            let n = sk.support.frame().map(|(_, _, _, n)| n).unwrap_or(Vec3::Z);
            for tgt in sk.addressable_edges() {
                let poly = sk.evaluate_target_raw_polyline(tgt, n, 0.008);
                if poly.len() >= 2 {
                    let wp = poly
                        .into_iter()
                        .map(|p| m.transform_point3(p).to_array())
                        .collect();
                    src_polys.push((obj.created_order, obj.name.clone(), tgt, wp));
                }
            }
        }
        let refresh_ext = |ext: &mut ExternalEdgeRef| -> bool {
            let Some(tgt) = ext.target else {
                return false;
            };
            let hit = src_polys
                .iter()
                .find(|(uid, _, t, _)| *uid != 0 && *uid == ext.sketch_uid && *t == tgt)
                .or_else(|| {
                    src_polys
                        .iter()
                        .find(|(_, name, t, _)| name == &ext.sketch_name && *t == tgt)
                });
            if let Some((_, _, _, wp)) = hit
                && ext.cached_polyline != *wp
            {
                ext.cached_polyline = wp.clone();
                return true;
            }
            false
        };
        if let Some(ref mut sk_draft) = tool.sketch_draft {
            let mut draft_dirty = false;
            for bl in &mut sk_draft.data.blends {
                if let Some(ref mut ext) = bl.ext_a {
                    draft_dirty |= refresh_ext(ext);
                }
                if let Some(ref mut ext) = bl.ext_b {
                    draft_dirty |= refresh_ext(ext);
                }
            }
            if draft_dirty {
                let n = sk_draft
                    .data
                    .support
                    .frame()
                    .map(|(_, _, _, n)| n)
                    .unwrap_or(Vec3::Z);
                sk_draft.data.sync_pinned_points(n);
                any_changed = true;
            }
        }
        for (e, _, _, mut topo, mut sk) in &mut sketches {
            if tool.is_editing_entity(e) {
                continue;
            }
            let mut sk_dirty = false;
            for bl in &mut sk.blends {
                if let Some(ref mut ext) = bl.ext_a {
                    sk_dirty |= refresh_ext(ext);
                }
                if let Some(ref mut ext) = bl.ext_b {
                    sk_dirty |= refresh_ext(ext);
                }
            }
            if sk_dirty {
                let n = sk.support.frame().map(|(_, _, _, n)| n).unwrap_or(Vec3::Z);
                sk.sync_pinned_points(n);
                *topo = sk.build_topology(n);
                any_changed = true;
            }
        }
    }

    // Live-sync Dependent Mirrored Sketches whenever their source sketch changes
    let mut mirror_sources: Vec<(u64, SketchData, Transform)> = Vec::new();
    for (e, obj, tf, _, sk) in &sketches {
        if let Some(ref draft) = tool.sketch_draft
            && draft.editing_entity == Some(e)
        {
            mirror_sources.push((obj.created_order, draft.data.clone(), *tf));
        } else {
            mirror_sources.push((obj.created_order, sk.clone(), *tf));
        }
    }
    for (e, _, _, mut topo, mut sk) in &mut sketches {
        if tool.is_editing_entity(e) {
            continue;
        }
        let Some(ref mspec) = sk.mirror_source else {
            continue;
        };
        if !mspec.dependent || mspec.source_uid == 0 {
            continue;
        }
        if let Some((_, src_sk, src_tf)) = mirror_sources
            .iter()
            .find(|(uid, _, _)| *uid == mspec.source_uid)
        {
            let mut src_world = src_sk.clone();
            if *src_tf != Transform::IDENTITY {
                let m = src_tf.to_matrix();
                for p in &mut src_world.points {
                    *p = m.transform_point3(Vec3::from_array(*p)).to_array();
                }
            }
            let expected = src_world.mirrored_clone(&mspec.plane, mspec.source_uid, true);
            if *sk != expected {
                let n = expected
                    .support
                    .frame()
                    .map(|(_, _, _, n)| n)
                    .unwrap_or(Vec3::Z);
                *sk = expected;
                *topo = sk.build_topology(n);
                any_changed = true;
            }
        }
    }

    if any_changed {
        cache_reset.0 = true;
        redraw.write(RequestRedraw);
    }
}

#[derive(bevy::ecs::system::SystemParam)]
pub struct WrapViewportPickParams<'w, 's> {
    pub mouse: Res<'w, ButtonInput<MouseButton>>,
    pub windows: Query<'w, 's, &'static Window>,
    pub cam_q: Query<'w, 's, (&'static Camera, &'static GlobalTransform), With<MainViewportCamera>>,
    pub gate: Res<'w, ViewportInputGate>,
}

/// Computes a lightweight signature hash for `SketchTextSession` live preview invalidation.
fn sketch_text_signature(t: &SketchTextSession, frame_origin: Vec3, frame_u: Vec3, frame_v: Vec3) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    t.text.hash(&mut h);
    t.selected_font_idx.hash(&mut h);
    t.font_size.to_bits().hash(&mut h);
    t.letter_spacing.to_bits().hash(&mut h);
    t.line_height.to_bits().hash(&mut h);
    t.offset_uv[0].to_bits().hash(&mut h);
    t.offset_uv[1].to_bits().hash(&mut h);
    for c in [
        frame_origin.x,
        frame_origin.y,
        frame_origin.z,
        frame_u.x,
        frame_u.y,
        frame_u.z,
        frame_v.x,
        frame_v.y,
        frame_v.z,
    ] {
        c.to_bits().hash(&mut h);
    }
    h.finish()
}

/// Drives both Sketch Text (system fonts -> SVG -> native fit-point cubic Bezier curves)
/// and SolidWorks-style Wrap-Project (wraps an entire Datum Plane & its sketches onto a surface).
#[allow(clippy::too_many_arguments)]
pub fn handle_sketch_text_and_wrap_system(
    mut commands: Commands,
    mut tool: ResMut<ActiveToolState>,
    mut history: ResMut<SceneHistory>,
    mut seq: ResMut<CadObjectSequence>,
    shared: Option<Res<CadSharedPrimitives>>,
    hdri: Option<Res<crate::hdri::GlobalHdriState>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut std_materials: ResMut<Assets<StandardMaterial>>,
    mut cad_materials: ResMut<Assets<CadSurfaceMaterial>>,
    items: Query<SceneSnapshotQueryItem<'_>>,
    mut cache_reset: ResMut<OverlaySyncCacheReset>,
    mut redraw: MessageWriter<RequestRedraw>,
    pick: WrapViewportPickParams<'_, '_>,
) {
    // ── A. Sketch Text: lazy OS font discovery, live 3D SVG preview, & instant fit-point conversion ──
    let text_active = tool
        .sketch_draft
        .as_ref()
        .is_some_and(|sk| sk.subtool == SketchSubtool::Text);
    if text_active {
        let mut commit_toast: Option<(String, ShredderAccent)> = None;
        let mut need_undo_commit = false;
        if let Some(ref mut sk) = tool.sketch_draft {
            if !sk.text_tool.fonts_loaded {
                sk.text_tool.fonts = crate::cad_io::discover_system_fonts();
                sk.text_tool.fonts_loaded = true;
                sk.text_tool.cached_sig = 0;
            }
            let (base_o, base_u, base_v, _) = sk.data.support.frame().unwrap_or_else(|| {
                let (u, v, n) = sk.free_3d_plane.axes();
                (Vec3::ZERO, u, v, n)
            });
            let sig = sketch_text_signature(&sk.text_tool, base_o, base_u, base_v);
            if sig != sk.text_tool.cached_sig {
                let font_ref = sk.text_tool.fonts.get(sk.text_tool.selected_font_idx);
                let (svg, subpaths) = crate::cad_io::build_text_svg_and_subpaths(
                    &sk.text_tool.text,
                    font_ref,
                    sk.text_tool.font_size,
                    sk.text_tool.letter_spacing,
                    sk.text_tool.line_height,
                );
                let text_o = base_o
                    + base_u * sk.text_tool.offset_uv[0]
                    + base_v * sk.text_tool.offset_uv[1];
                sk.text_tool.preview_polylines =
                    crate::cad_io::sample_subpaths_preview_3d(&subpaths, text_o, base_u, base_v);
                sk.text_tool.last_svg = svg;
                sk.text_tool.last_subpath_count = subpaths.len();
                sk.text_tool.cached_sig = sig;
                redraw.write(RequestRedraw);
            }
            if sk.text_tool.pending_commit {
                sk.text_tool.pending_commit = false;
                need_undo_commit = true;
            }
        }
        if need_undo_commit {
            let undo_rec = capture_draft_undo_record(&tool, &items);
            if let Some(ref mut sk) = tool.sketch_draft {
                let font_ref = sk.text_tool.fonts.get(sk.text_tool.selected_font_idx);
                let (svg, subpaths) = crate::cad_io::build_text_svg_and_subpaths(
                    &sk.text_tool.text,
                    font_ref,
                    sk.text_tool.font_size,
                    sk.text_tool.letter_spacing,
                    sk.text_tool.line_height,
                );
                sk.text_tool.last_svg = svg;
                let (base_o, base_u, base_v, _) = sk.data.support.frame().unwrap_or_else(|| {
                    let (u, v, n) = sk.free_3d_plane.axes();
                    (Vec3::ZERO, u, v, n)
                });
                let text_o = base_o
                    + base_u * sk.text_tool.offset_uv[0]
                    + base_v * sk.text_tool.offset_uv[1];
                let before_segs = sk.data.segments.len();
                let added = crate::cad_io::append_bezier_subpaths_to_sketch(
                    &mut sk.data,
                    &subpaths,
                    text_o,
                    base_u,
                    base_v,
                    1.0,
                    false,
                );
                if added > 0 {
                    history.push_record(undo_rec);
                    sk.clear_selection();
                    let new_ids: Vec<u64> = sk
                        .data
                        .segments
                        .iter()
                        .skip(before_segs)
                        .map(|g| g.id)
                        .collect();
                    for gid in new_ids {
                        sk.select_group(gid, true);
                    }
                    sk.subtool = SketchSubtool::Select;
                    sk.panel_tab = SketchPanelTab::Geometry;
                    commit_toast = Some((
                        format!("Converted text via SVG → {added} fit-point curve(s)"),
                        ShredderAccent::Green,
                    ));
                } else {
                    commit_toast = Some((
                        "Enter visible text before converting to sketch".to_owned(),
                        ShredderAccent::Blue,
                    ));
                }
            }
            if let Some((msg, acc)) = commit_toast {
                tool.push_toast(msg, acc);
            }
            redraw.write(RequestRedraw);
        }
    }

    // ── B. SolidWorks-Style Wrap-Project (Datum Plane + Hosted Sketches onto Surface) ──
    if !tool.wrap_session.active {
        return;
    }

    // Auto-cancel if user switches out of Sketch Mode or enters a sketch/plane draft
    if !tool.in_edit_workspace() || tool.sketch_draft.is_some() || tool.plane_draft.is_some() {
        tool.wrap_session = WrapProjectSession::default();
        return;
    }

    if tool.wrap_session.pending_cancel {
        tool.wrap_session = WrapProjectSession::default();
        redraw.write(RequestRedraw);
        return;
    }

    // Auto-select first/selected Datum Plane and first/selected Surface if none chosen yet
    if tool.wrap_session.source_plane_entity.is_none() {
        let mut fallback: Option<(Entity, String)> = None;
        for (e, obj, _, _, _, _, pl_opt, _, _) in items.iter() {
            if pl_opt.is_some() && obj.visible {
                if obj.selected {
                    tool.wrap_session.source_plane_entity = Some(e);
                    tool.wrap_session.source_plane_name = obj.name.clone();
                    tool.wrap_session.preview_dirty = true;
                    break;
                }
                if fallback.is_none() {
                    fallback = Some((e, obj.name.clone()));
                }
            }
        }
        if tool.wrap_session.source_plane_entity.is_none()
            && let Some((e, name)) = fallback
        {
            tool.wrap_session.source_plane_entity = Some(e);
            tool.wrap_session.source_plane_name = name;
            tool.wrap_session.preview_dirty = true;
        }
    }
    if tool.wrap_session.target_surface_entity.is_none() {
        let mut fallback: Option<(Entity, String)> = None;
        for (e, obj, _, _, _, _, _, _, surf_opt) in items.iter() {
            if surf_opt.is_some() && obj.visible {
                if obj.selected {
                    tool.wrap_session.target_surface_entity = Some(e);
                    tool.wrap_session.target_surface_name = obj.name.clone();
                    tool.wrap_session.preview_dirty = true;
                    break;
                }
                if fallback.is_none() {
                    fallback = Some((e, obj.name.clone()));
                }
            }
        }
        if tool.wrap_session.target_surface_entity.is_none()
            && let Some((e, name)) = fallback
        {
            tool.wrap_session.target_surface_entity = Some(e);
            tool.wrap_session.target_surface_name = name;
            tool.wrap_session.preview_dirty = true;
        }
    }

    // Allow clicking any visible Surface in the 3D viewport to pick it as the Wrap target
    if pick.mouse.just_pressed(MouseButton::Left)
        && !pick.gate.pointer_over_ui
        && let Ok(win) = pick.windows.single()
        && let Some(cursor) = win.cursor_position()
        && let Ok((cam, cam_gtf)) = pick.cam_q.single()
        && let Ok(ray) = cam.viewport_to_world(cam_gtf, cursor)
    {
        let mut best_hit: Option<(f32, Entity, String)> = None;
        for (e, obj, tf, topo, _, _, _, _, surf_opt) in items.iter() {
            if !obj.visible || surf_opt.is_none() {
                continue;
            }
            let mat = tf.to_matrix();
            for tri in &topo.triangles {
                let a = mat.transform_point3(tri[0]);
                let b = mat.transform_point3(tri[1]);
                let c = mat.transform_point3(tri[2]);
                if let Some(t) = ray_triangle_intersect(ray.origin, *ray.direction, a, b, c)
                    && best_hit.as_ref().is_none_or(|(bt, _, _)| t < *bt)
                {
                    best_hit = Some((t, e, obj.name.clone()));
                }
            }
        }
        if let Some((_, surf_e, surf_name)) = best_hit {
            tool.wrap_session.target_surface_entity = Some(surf_e);
            tool.wrap_session.target_surface_name = surf_name.clone();
            tool.wrap_session.preview_dirty = true;
            tool.push_toast(format!("Wrap Target: {surf_name}"), ShredderAccent::Blue);
            redraw.write(RequestRedraw);
        }
    }

    // Recompute wrapped preview whenever dirty
    if tool.wrap_session.preview_dirty {
        tool.wrap_session.preview_dirty = false;
        let mut next_preview = crate::cad_io::WrappedDatumPreview::default();
        let mut hosted_count = 0usize;

        if let Some(plane_e) = tool.wrap_session.source_plane_entity
            && let Ok((_, p_obj, _, _, _, _, Some(plane_data), _, _)) = items.get(plane_e)
            && let Some(surf_e) = tool.wrap_session.target_surface_entity
            && let Ok((_, _, s_tf, _, _, _, _, _, Some(surf_data))) = items.get(surf_e)
        {
            let target_uid = plane_data.uid.max(p_obj.created_order);
            let plane_disp = format!("Plane · {}", p_obj.name);
            let (p_origin, _, _, p_n) = plane_data.world_axes();

            let mut hosted_sketches: Vec<&SketchData> = Vec::new();
            for (_, s_obj, _, _, _, sk_opt, _, _, _) in items.iter() {
                let Some(sk) = sk_opt else {
                    continue;
                };
                if !s_obj.visible {
                    continue;
                }
                let matches_uid = sk
                    .support
                    .plane_uid()
                    .is_some_and(|u| u != 0 && u == target_uid);
                let matches_name = sk.support.display_name() == plane_disp;
                let matches_coplanar = sk.support.frame().is_some_and(|(so, _, _, sn)| {
                    sn.dot(p_n).abs() > 0.995 && (so - p_origin).dot(p_n).abs() < 0.02
                });
                if matches_uid || matches_name || matches_coplanar {
                    hosted_sketches.push(sk);
                }
            }
            hosted_count = hosted_sketches.len();
            next_preview = crate::cad_io::compute_wrap_datum_plane_to_surface(
                plane_data,
                &hosted_sketches,
                surf_data,
                s_tf,
                tool.wrap_session.offset,
            );
        }
        tool.wrap_session.hosted_sketch_count = hosted_count;
        tool.wrap_session.preview = next_preview;
        redraw.write(RequestRedraw);
    }

    // Confirm Wrap-Project -> spawn native editable 3D Fit-Point Sketch
    if tool.wrap_session.pending_confirm {
        tool.wrap_session.pending_confirm = false;
        let Some(shared) = shared.as_ref() else {
            return;
        };
        let env_tex = hdri
            .as_ref()
            .map(|h| h.env_texture.clone())
            .unwrap_or_default();
        if let Some(wrapped_sk) =
            crate::cad_io::build_sketch_from_wrapped_datum(&tool.wrap_session.preview)
        {
            let undo_snap = capture_scene_snapshot_from_query(&items, &tool);
            history.push_undo(undo_snap);

            let existing_names: Vec<String> =
                items.iter().map(|(_, o, ..)| o.name.clone()).collect();
            let base_name = if tool.wrap_session.source_plane_name.is_empty() {
                "Wrapped Sketch".to_owned()
            } else {
                format!("{} · Wrapped", tool.wrap_session.source_plane_name)
            };
            let final_name = if existing_names.iter().any(|n| n == &base_name) {
                make_unique_copy_name(&base_name, &existing_names)
            } else {
                base_name
            };
            let mut new_obj = CadSceneObject::new(final_name.clone(), CadObjectKind::Sketch, seq.next());
            new_obj.selected = true;
            spawn_sketch_entity(
                &mut commands,
                &mut meshes,
                &mut std_materials,
                &mut cad_materials,
                shared,
                new_obj,
                wrapped_sk,
                Transform::IDENTITY,
                env_tex,
            );
            cache_reset.0 = true;
            tool.wrap_session = WrapProjectSession::default();
            tool.push_toast(format!("Wrapped Datum Plane → {final_name}"), ShredderAccent::Green);
            redraw.write(RequestRedraw);
        } else {
            tool.push_toast(
                "Select a Datum Plane with sketches and a target Surface to wrap",
                ShredderAccent::Blue,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn axis_ray_closest_param_matches_exact_shift() {
        let gizmo_origin = Vec3::ZERO;
        let axis_dir = Vec3::X;
        let ray0_o = Vec3::new(1.0, -5.0, 5.0);
        let ray0_d = Vec3::new(0.0, 1.0, -1.0).normalize();
        let ray1_o = Vec3::new(3.5, -5.0, 5.0);
        let ray1_d = ray0_d;

        let (_, t0) = closest_params_lines(ray0_o, ray0_d, gizmo_origin, axis_dir);
        let (_, t1) = closest_params_lines(ray1_o, ray1_d, gizmo_origin, axis_dir);
        assert!((t1 - t0 - 2.5).abs() < 1e-4);
    }

    #[test]
    fn sketch_draft_selection_delete_preserves_remaining_order() {
        let mut s = SketchDraftSession::default();
        let i0 = s.data.add_point(Vec3::ZERO);
        let i1 = s.data.add_point(Vec3::X);
        let i2 = s.data.add_point(Vec3::Y);
        s.data.convert_selection(&[i0, i1, i2], CurvePrimitiveKind::FitPointSpline, false);
        s.toggle_point_selection(i1, false);
        assert!(s.delete_selected_points());
        assert_eq!(s.data.points.len(), 2);
        assert!(s.selected_points.is_empty());
    }

    #[test]
    fn sketch_draft_flat_point_groups_delete_keeps_points_and_grid_snap_works_per_plane() {
        let mut s = SketchDraftSession::default();
        let p0 = s.data.add_point(Vec3::ZERO);
        let p1 = s.data.add_point(Vec3::X);
        let p2 = s.data.add_point(Vec3::new(1.0, 1.0, 0.0));
        s.toggle_point_selection(p2, false);
        s.toggle_point_selection(p0, true);
        s.toggle_point_selection(p1, true);
        assert!(s.group_selection().is_ok());
        assert_eq!(s.data.segments.len(), 1);
        assert_eq!(s.data.segments[0].point_indices, vec![p2, p0, p1]);
        assert_eq!(s.data.segments[0].effective_kind(), CurvePrimitiveKind::Polyline);

        // Non-destructive Delete of Group removes only group wrapper, keeping points intact!
        let g0 = s.data.segments[0].id;
        s.select_group(g0, false);
        assert!(s.delete_active_selection().is_some());
        assert_eq!(s.data.segments.len(), 0);
        assert_eq!(s.data.points.len(), 3);

        // Verify exclusive Snap to Grid aligns cleanly in orthographic Front (XZ, mode=1) view!
        let mut proj = Projection::Orthographic(OrthographicProjection::default_3d());
        proj.update(1000.0, 1000.0);
        let mut cam = Camera::default();
        cam.computed.clip_from_view = proj.get_clip_from_view();
        cam.computed.target_info = Some(bevy::camera::RenderTargetInfo {
            physical_size: UVec2::new(1000, 1000),
            scale_factor: 1.0,
        });
        let cam_tf = Transform::from_xyz(0.0, -5.0, 0.0).looking_at(Vec3::ZERO, Vec3::Z);
        let cam_gtf = GlobalTransform::from(cam_tf);
        let target_world = Vec3::new(1.04, 0.0, -0.98); // slightly near (1.0, 0.0, -1.0) grid intersection with step=1.0
        let sp = project_world_to_screen(&cam, &cam_gtf, target_world).unwrap();
        let ray = cam
            .viewport_to_world(&cam_gtf, bevy::prelude::Vec2::new(sp.x, sp.y))
            .unwrap();
        let g_hit = resolve_priority_snap_with_grid(
            sp,
            ray,
            &cam,
            &cam_gtf,
            cam_tf.forward().as_vec3(),
            false,
            Some((1, 1.0)),
            &[],
            &[],
            &[],
            &[],
            &[],
            &[],
            &SketchPlaneSupport::None3D,
            Vec3::ZERO,
        );
        assert_eq!(g_hit.kind, SnapKind::Grid);
        assert!((g_hit.world_pos - Vec3::new(1.0, 0.0, -1.0)).length() < 1e-3);
    }

    #[test]
    fn snap_to_axes_acts_as_last_priority_after_vertex_edge_and_surface() {
        let mut proj = Projection::Perspective(PerspectiveProjection::default());
        proj.update(1000.0, 1000.0);
        let mut cam = Camera::default();
        cam.computed.clip_from_view = proj.get_clip_from_view();
        cam.computed.target_info = Some(bevy::camera::RenderTargetInfo {
            physical_size: UVec2::new(1000, 1000),
            scale_factor: 1.0,
        });
        let cam_tf = Transform::from_xyz(0.0, 0.0, 5.0).looking_at(Vec3::ZERO, Vec3::Y);
        let cam_gtf = GlobalTransform::from(cam_tf);

        // Cursor pointing right onto positive X-axis at x = 2.0 (where no vertex/edge/surface exists!)
        let wp_x = Vec3::new(2.0, 0.0, 0.0);
        let sp_x = project_world_to_screen(&cam, &cam_gtf, wp_x).unwrap();
        let ray = cam
            .viewport_to_world(&cam_gtf, bevy::prelude::Vec2::new(sp_x.x, sp_x.y))
            .unwrap();
        let hit = resolve_priority_snap(
            sp_x,
            ray,
            &cam,
            &cam_gtf,
            cam_tf.forward().as_vec3(),
            true,
            &[],
            &[],
            &[],
            &[],
            &[],
            &[],
            &SketchPlaneSupport::None3D,
            Vec3::ZERO,
        );
        assert_eq!(hit.kind, SnapKind::Axis(AxisDir::X));
        assert!((hit.world_pos - wp_x).length() < 0.05);

        // A Surface triangle right under the same ray beats Axis (Surface > Axis)!
        let s_hit = resolve_priority_snap(
            sp_x,
            ray,
            &cam,
            &cam_gtf,
            cam_tf.forward().as_vec3(),
            true,
            &[],
            &[],
            &[],
            &[],
            &[],
            &[[
                Vec3::new(1.5, -1.0, 0.5),
                Vec3::new(2.5, -1.0, 0.5),
                Vec3::new(2.0, 1.0, 0.5),
            ]],
            &SketchPlaneSupport::None3D,
            Vec3::ZERO,
        );
        assert_eq!(s_hit.kind, SnapKind::Surface);

        // A Vertex near the same axis cursor beats Surface & Axis (Vertex > Surface > Axis)!
        let v_hit = resolve_priority_snap(
            sp_x,
            ray,
            &cam,
            &cam_gtf,
            cam_tf.forward().as_vec3(),
            true,
            &[wp_x],
            &[],
            &[],
            &[],
            &[],
            &[[
                Vec3::new(1.5, -1.0, 0.5),
                Vec3::new(2.5, -1.0, 0.5),
                Vec3::new(2.0, 1.0, 0.5),
            ]],
            &SketchPlaneSupport::None3D,
            Vec3::ZERO,
        );
        assert_eq!(v_hit.kind, SnapKind::Vertex);
    }

    #[test]
    fn plane_intersect_snap_hits_3d_piercing_edge_and_x_toggles_split_piece_dotted() {
        let mut proj = Projection::Perspective(PerspectiveProjection::default());
        proj.update(1000.0, 1000.0);
        let mut cam = Camera::default();
        cam.computed.clip_from_view = proj.get_clip_from_view();
        cam.computed.target_info = Some(bevy::camera::RenderTargetInfo {
            physical_size: UVec2::new(1000, 1000),
            scale_factor: 1.0,
        });
        let cam_tf = Transform::from_xyz(0.0, -3.0, 5.0).looking_at(Vec3::ZERO, Vec3::Y);
        let cam_gtf = GlobalTransform::from(cam_tf);

        // 3D slanted edge passing through XY plane at exact piercing point (1.0, 0.0, 0.0)
        let e0 = Vec3::new(0.0, 0.0, -2.0);
        let e1 = Vec3::new(2.0, 0.0, 2.0);
        let expected_int = Vec3::new(1.0, 0.0, 0.0);
        let sp_int = project_world_to_screen(&cam, &cam_gtf, expected_int).unwrap();
        let ray = cam
            .viewport_to_world(&cam_gtf, bevy::prelude::Vec2::new(sp_int.x, sp_int.y))
            .unwrap();
        let int_hit = resolve_priority_snap(
            sp_int,
            ray,
            &cam,
            &cam_gtf,
            cam_tf.forward().as_vec3(),
            true,
            &[],
            &[],
            &[],
            &[],
            &[(e0, e1)],
            &[],
            &SketchPlaneSupport::XY,
            Vec3::ZERO,
        );
        assert_eq!(int_hit.kind, SnapKind::Intersect);
        assert!((int_hit.world_pos - expected_int).length() < 1e-4);

        // Select edge + vertex -> Split -> X toggles split piece dotted (construction) -> X restores solid!
        let mut s = SketchDraftSession::default();
        let p0 = s.data.add_point(Vec3::ZERO);
        let p1 = s.data.add_point(Vec3::new(4.0, 0.0, 0.0));
        let g = s.data.group_points(&[p0, p1], None).unwrap();
        let v_cut = s.data.add_point(Vec3::new(2.0, 0.0, 0.0));
        s.select_group(g, false);
        s.toggle_point_selection(v_cut, true);
        assert!(s.create_split_from_selection(Vec3::Z).is_ok());
        let sid = s.data.splits[0].id;
        s.select_split_piece(sid, 0, false);
        assert!(s.toggle_selected_construction().is_some());
        assert!(s.data.splits[0].hidden_pieces.contains(&0));
        assert_eq!(s.data.evaluated_segments_with_options(Vec3::Z, 0.01, true).len(), 2);
        assert_eq!(s.data.evaluated_segments_with_options(Vec3::Z, 0.01, false).len(), 1);
        assert!(s.toggle_selected_construction().is_some());
        assert!(!s.data.splits[0].hidden_pieces.contains(&0));
    }

    #[test]
    fn selected_bezier_handle_updates_gizmo_origin_and_applies_symmetry() {
        let mut s = SketchDraftSession::default();
        let p0 = s.data.add_point(Vec3::ZERO);
        let p1 = s.data.add_point(Vec3::new(1.0, 1.0, 0.0));
        let p2 = s.data.add_point(Vec3::new(2.0, 0.0, 0.0));
        let gid = s
            .data
            .group_points(&[p0, p1, p2], Some(CurvePrimitiveKind::BezierHandles))
            .unwrap();
        s.select_handle(HandleTarget::Segment(gid), p1, true);
        let (anc0, off0, knob0) = selected_bezier_handle_world(&s).unwrap();
        assert!((anc0 - Vec3::new(1.0, 1.0, 0.0)).length() < 1e-5);
        assert!((knob0 - (anc0 + off0)).length() < 1e-5);

        let moved_off = Vec3::new(0.6, 0.25, 0.0);
        s.data
            .apply_handle_drag(HandleTarget::Segment(gid), p1, true, moved_off, false);
        let (_, off1, knob1) = selected_bezier_handle_world(&s).unwrap();
        assert!((off1 - moved_off).length() < 1e-4);
        assert!((knob1 - (anc0 + moved_off)).length() < 1e-4);

        // Check in-handle also updated smoothly in Aligned mode (opposite direction)
        let pts_w = s.data.vec3_points();
        let seg = &s.data.segments[0];
        let resolved = resolved_handles_for_curve(&pts_w, &seg.point_indices, &seg.handles, false);
        assert!(resolved[1].0.dot(resolved[1].1) < 0.0);
    }

    #[test]
    fn unified_blend_triggered_by_two_endpoints_or_two_edges_leaves_no_orphan_points() {
        let mut s = SketchDraftSession::default();
        let a0 = s.data.add_point(Vec3::ZERO);
        let a1 = s.data.add_point(Vec3::new(2.0, 0.0, 0.0));
        let b0 = s.data.add_point(Vec3::new(4.0, 2.0, 0.0));
        let b1 = s.data.add_point(Vec3::new(6.0, 2.0, 0.0));
        let ga = s.data.group_points(&[a0, a1], Some(CurvePrimitiveKind::Polyline)).unwrap();
        let gb = s.data.group_points(&[b0, b1], Some(CurvePrimitiveKind::Polyline)).unwrap();

        // Trigger 1: 2 endpoints (a1, b0) -> Blend owns 2 endpoint points (`pt_a`, `pt_b`) and cleans them on delete
        s.toggle_point_selection(a1, false);
        s.toggle_point_selection(b0, true);
        assert!(s.create_blend_from_selection(Vec3::Z).is_ok());
        assert_eq!(s.data.blends.len(), 1);
        assert_eq!(s.data.points.len(), 6);
        assert_eq!(s.data.blends[0].pt_a, Some(4));
        assert_eq!(s.data.blends[0].pt_b, Some(5));
        assert!((s.data.blends[0].t_a - 1.0).abs() < 1e-4);
        assert!((s.data.blends[0].t_b - 0.0).abs() < 1e-4);
        assert!(Vec3::from_array(s.data.points[4]).distance(Vec3::new(2.0, 0.0, 0.0)) < 1e-4);
        assert!(Vec3::from_array(s.data.points[5]).distance(Vec3::new(4.0, 2.0, 0.0)) < 1e-4);
        assert!(s.delete_active_selection().is_some());
        assert_eq!(s.data.blends.len(), 0);
        assert_eq!(s.data.points.len(), 4);
        assert_eq!(s.data.segments.len(), 2);

        // Trigger 2: 2 curves (ga, gb) -> Blend owns 2 endpoint points and slides seamlessly!
        s.select_group(ga, false);
        s.select_group(gb, true);
        assert!(s.create_blend_from_selection(Vec3::Z).is_ok());
        assert_eq!(s.data.blends.len(), 1);
        assert_eq!(s.data.points.len(), 6);
        assert!(s.data.slide_blend_endpoint(4, Vec3::new(1.0, 0.0, 0.0), Vec3::Z));
        assert!((s.data.blends[0].t_a - 0.5).abs() < 1e-3);
        assert!(Vec3::from_array(s.data.points[4]).distance(Vec3::new(1.0, 0.0, 0.0)) < 1e-3);
    }

    #[test]
    fn midpoint_snap_and_local_move_axis_tracking_work_cleanly() {
        let mut proj = Projection::Perspective(PerspectiveProjection::default());
        proj.update(1000.0, 1000.0);
        let mut cam = Camera::default();
        cam.computed.clip_from_view = proj.get_clip_from_view();
        cam.computed.target_info = Some(bevy::camera::RenderTargetInfo {
            physical_size: UVec2::new(1000, 1000),
            scale_factor: 1.0,
        });
        let cam_tf = Transform::from_xyz(2.0, 2.0, 8.0).looking_at(Vec3::new(2.0, 2.0, 0.0), Vec3::Y);
        let cam_gtf = GlobalTransform::from(cam_tf);

        // 1. Midpoint snap hits exact edge center between (0,0,0) and (4,0,0) -> (2,0,0)
        let mid_expected = Vec3::new(2.0, 0.0, 0.0);
        let sp_mid = project_world_to_screen(&cam, &cam_gtf, mid_expected).unwrap();
        let ray_mid = cam
            .viewport_to_world(&cam_gtf, bevy::prelude::Vec2::new(sp_mid.x, sp_mid.y))
            .unwrap();
        let m_hit = resolve_priority_snap_with_masks(
            sp_mid,
            ray_mid,
            &cam,
            &cam_gtf,
            cam_tf.forward().as_vec3(),
            SnapMasks::default(),
            (0, 1.0),
            &[],
            &[],
            &[[Vec3::ZERO, Vec3::new(4.0, 0.0, 0.0)]],
            &[],
            &[],
            &[],
            &SketchPlaneSupport::XY,
            Vec3::ZERO,
        );
        assert_eq!(m_hit.kind, SnapKind::Midpoint);
        assert!(m_hit.world_pos.distance(mid_expected) < 0.05);

        // 2. Local axis tracking while moving a point starting at (3.0, 2.0, 0.0) -> snaps onto X tracking axis!
        let start_pt = Vec3::new(3.0, 2.0, 0.0);
        let moved_along_x = Vec3::new(5.0, 2.0, 0.0);
        let sp_ax = project_world_to_screen(&cam, &cam_gtf, moved_along_x).unwrap();
        let ray_ax = cam
            .viewport_to_world(&cam_gtf, bevy::prelude::Vec2::new(sp_ax.x, sp_ax.y))
            .unwrap();
        let a_hit = resolve_priority_snap_with_masks(
            sp_ax,
            ray_ax,
            &cam,
            &cam_gtf,
            cam_tf.forward().as_vec3(),
            SnapMasks::default(),
            (0, 1.0),
            &[],
            &[],
            &[],
            &[],
            &[],
            &[],
            &SketchPlaneSupport::XY,
            start_pt,
        );
        assert_eq!(a_hit.kind, SnapKind::Axis(AxisDir::X));
        assert!(a_hit.world_pos.distance(moved_along_x) < 0.05);
        assert_eq!(a_hit.source_pos, Some(start_pt));
    }

    #[test]
    fn ruler_origin_anchors_dedup_merge_and_parallel_dim_offset_work_cleanly() {
        let mut s = SketchDraftSession::default();
        s.data.support = SketchPlaneSupport::XY;
        let p0 = s.data.add_point(Vec3::new(0.0, 0.0, 0.0));
        let p1 = s.data.add_point(Vec3::new(3.0, 0.0, 0.0));

        s.toggle_ruler_anchor_selection(ConstraintAnchor::WorldOrigin, false);
        s.toggle_ruler_anchor_selection(ConstraintAnchor::Point(p1), true);
        assert!(s.create_constraint_from_selection().is_ok());
        assert_eq!(s.data.constraints.len(), 1);
        // Repeating on same anchors must NOT create a duplicate constraint
        s.toggle_ruler_anchor_selection(ConstraintAnchor::Point(p1), false);
        s.toggle_ruler_anchor_selection(ConstraintAnchor::WorldOrigin, true);
        assert!(s.create_constraint_from_selection().is_ok());
        assert_eq!(s.data.constraints.len(), 1);

        // Parallel offset dimension geometry stays cleanly offset beside the line
        let geom = compute_distance_dim_geometry(
            &s.data.constraints[0],
            &s.data,
            Vec3::ZERO,
            Vec3::new(3.0, 0.0, 0.0),
            Vec3::Z,
            Vec3::Y,
            0.01,
        )
        .unwrap();
        assert!(geom.bar_a.y.abs() > 0.1, "Dimension bar must offset beside line");
        assert!((geom.bar_b.x - 3.0).abs() < 1e-4);

        // Draft undo record preserves and restores session cleanly without ECS overhead
        let mut hist = SceneHistory::default();
        let rec = UndoRecord::Draft {
            mode: BottomToolMode::Sketch,
            sketch_draft: Some(s.clone()),
            plane_draft: None,
            editing_created_order: None,
        };
        hist.push_record(rec);
        assert!(hist.can_undo());

        // Merge vertices via session method
        s.clear_selection();
        s.toggle_point_selection(p0, false);
        s.toggle_point_selection(p1, true);
        assert!(s.merge_selected_vertices().is_ok());
        assert_eq!(s.data.points.len(), 1);
    }

    #[test]
    fn explorer_constraints_list_hysteresis_and_dim_offset_work() {
        let mut s = SketchDraftSession::default();
        s.data.support = SketchPlaneSupport::XY;
        let p0 = s.data.add_point(Vec3::new(0.0, 0.0, 0.0));
        let p1 = s.data.add_point(Vec3::new(3.0, 0.0, 0.0));
        let p2 = s.data.add_point(Vec3::new(0.0, 4.0, 0.0));
        let c1 = s.data.create_fixed_constraint(p0).unwrap();
        let c2 = s
            .data
            .create_distance_constraint(ConstraintAnchor::Point(p0), ConstraintAnchor::Point(p1))
            .unwrap();
        let c3 = s
            .data
            .create_distance_constraint(ConstraintAnchor::Point(p0), ConstraintAnchor::Point(p2))
            .unwrap();
        let order = vec![c1, c2, c3];

        // Explorer Shift range & Ctrl toggle on SKETCH CONSTRAINTS list
        s.select_constraint_in_list(&order, c1, false, false);
        assert_eq!(s.selected_constraint_ids, vec![c1]);
        s.select_constraint_in_list(&order, c3, true, false);
        assert_eq!(s.selected_constraint_ids, vec![c1, c2, c3]);
        s.select_constraint_in_list(&order, c2, false, true);
        assert_eq!(s.selected_constraint_ids, vec![c1, c3]);

        // Draggable dim_offset places bar cleanly below line when negative
        if let Some(dcn) = s.data.constraints.iter_mut().find(|c| c.id == c2) {
            dcn.dim_offset = Some(-0.75);
        }
        let geom = compute_distance_dim_geometry(
            &s.data.constraints[1],
            &s.data,
            Vec3::ZERO,
            Vec3::new(3.0, 0.0, 0.0),
            Vec3::Z,
            Vec3::Y,
            0.01,
        )
        .unwrap();
        assert!((geom.bar_a.y + 0.75).abs() < 1e-4);

        // Fixed constraint label outputs compact "Lock"
        let pts = s.data.vec3_points();
        let (_, lock_lbl) = constraint_world_label_anchor(
            &s.data.constraints[0],
            &s.data,
            &pts,
            Vec3::Z,
            Vec3::X,
            Vec3::Y,
            0.01,
        )
        .unwrap();
        assert_eq!(lock_lbl, "Lock");

        // Snap hysteresis retains close vertex lock against edge jitter
        let mut proj = Projection::Perspective(PerspectiveProjection::default());
        proj.update(1000.0, 1000.0);
        let mut cam = Camera::default();
        cam.computed.clip_from_view = proj.get_clip_from_view();
        cam.computed.target_info = Some(bevy::camera::RenderTargetInfo {
            physical_size: UVec2::new(1000, 1000),
            scale_factor: 1.0,
        });
        let cam_gtf = GlobalTransform::from(
            Transform::from_xyz(0.0, 0.0, 5.0).looking_at(Vec3::ZERO, Vec3::Y),
        );
        let p_locked = Vec3::ZERO;
        let sp_lock = project_world_to_screen(&cam, &cam_gtf, p_locked).unwrap();
        let prev = SnapHit {
            kind: SnapKind::Vertex,
            world_pos: p_locked,
            screen_pos: sp_lock,
            is_origin: true,
            source_pos: None,
        };
        let jitter_edge = SnapHit {
            kind: SnapKind::Edge,
            world_pos: Vec3::new(0.04, 0.0, 0.0),
            screen_pos: Pos2::new(sp_lock.x + 3.0, sp_lock.y),
            is_origin: false,
            source_pos: None,
        };
        let out = stabilize_snap_with_hysteresis(
            jitter_edge,
            Some(prev),
            SnapMasks::default(),
            Pos2::new(sp_lock.x + 2.0, sp_lock.y),
            &cam,
            &cam_gtf,
        );
        assert_eq!(out.kind, SnapKind::Vertex);
        assert_eq!(out.world_pos, p_locked);
    }

    #[test]
    fn ruler_selection_requires_shift_for_multi_select() {
        let mut sk = SketchDraftSession::default();
        sk.data.support = SketchPlaneSupport::XY;
        let p0 = sk.data.add_point(Vec3::new(0.0, 0.0, 0.0));
        let p1 = sk.data.add_point(Vec3::new(2.0, 0.0, 0.0));
        let p2 = sk.data.add_point(Vec3::new(2.0, 3.0, 0.0));
        sk.subtool = SketchSubtool::Ruler;

        // Plain click replaces selection with 1 item at a time.
        sk.toggle_ruler_anchor_selection(ConstraintAnchor::Point(p0), false);
        assert_eq!(sk.effective_ruler_anchors(), vec![ConstraintAnchor::Point(p0)]);
        assert_eq!(sk.selected_points, vec![p0]);

        sk.toggle_ruler_anchor_selection(ConstraintAnchor::Point(p1), false);
        assert_eq!(sk.effective_ruler_anchors(), vec![ConstraintAnchor::Point(p1)]);
        assert_eq!(sk.selected_points, vec![p1]);

        // Shift-click accumulates up to 3 anchors for Distance (2) or Angle (3).
        sk.toggle_ruler_anchor_selection(ConstraintAnchor::Point(p2), true);
        assert_eq!(
            sk.effective_ruler_anchors(),
            vec![ConstraintAnchor::Point(p1), ConstraintAnchor::Point(p2)]
        );
        sk.toggle_ruler_anchor_selection(ConstraintAnchor::Point(p0), true);
        assert_eq!(
            sk.effective_ruler_anchors(),
            vec![
                ConstraintAnchor::Point(p1),
                ConstraintAnchor::Point(p2),
                ConstraintAnchor::Point(p0),
            ]
        );
    }

    #[test]
    fn orthographic_constraint_pill_hit_test_and_inline_open_work() {
        let mut data = SketchData {
            support: SketchPlaneSupport::XY,
            ..Default::default()
        };
        let p0 = data.add_point(Vec3::new(0.0, 0.0, 0.0));
        let p1 = data.add_point(Vec3::new(4.0, 0.0, 0.0));
        let p2 = data.add_point(Vec3::new(0.0, 0.0, 0.0));
        data.constraints.push(SketchConstraint {
            id: 42,
            kind: SketchConstraintKind::Distance,
            pt_a: ConstraintAnchor::Point(p0),
            pt_b: ConstraintAnchor::Point(p1),
            direct: true,
            target_direct: 4.0,
            ..Default::default()
        });
        data.constraints.push(SketchConstraint {
            id: 43,
            kind: SketchConstraintKind::Distance,
            pt_a: ConstraintAnchor::Point(p0),
            pt_b: ConstraintAnchor::Point(p2),
            direct: true,
            target_direct: 0.0,
            ..Default::default()
        });

        let mut proj = Projection::Orthographic(OrthographicProjection::default_3d());
        proj.update(1000.0, 1000.0);
        let mut cam = Camera::default();
        cam.computed.clip_from_view = proj.get_clip_from_view();
        cam.computed.target_info = Some(bevy::camera::RenderTargetInfo {
            physical_size: UVec2::new(1000, 1000),
            scale_factor: 1.0,
        });
        let cam_tf = Transform::from_xyz(0.0, 0.0, 10.0).looking_at(Vec3::ZERO, Vec3::Y);
        let cam_gtf = GlobalTransform::from(cam_tf);

        let pts = data.vec3_points();
        let cam_pos = cam_gtf.translation();
        let cam_fwd = *cam_gtf.forward();
        let cam_right = cam_gtf.rotation() * Vec3::X;
        let cam_up = cam_gtf.rotation() * Vec3::Y;
        let px_w = crate::viewport::world_per_pixel_at(
            Vec3::new(2.0, 0.0, 0.0),
            cam_pos,
            cam_fwd,
            true,
            10.0,
            1000.0,
        );
        let (lbl_w, lbl_text) = constraint_world_label_anchor(
            &data.constraints[0],
            &data,
            &pts,
            Vec3::Z,
            cam_right,
            cam_up,
            px_w,
        )
        .expect("label anchor");
        assert_eq!(lbl_text, "4.00");

        let (_, coinc_text) = constraint_world_label_anchor(
            &data.constraints[1],
            &data,
            &pts,
            Vec3::Z,
            cam_right,
            cam_up,
            px_w,
        )
        .expect("coincident label");
        assert_eq!(coinc_text, "0.00");

        let sp = project_world_to_screen(&cam, &cam_gtf, lbl_w).expect("projected pill");
        // Put only constraint 42 in a single-constraint test data to test exact ortho hit.
        let mut single = data.clone();
        single.constraints.truncate(1);
        let hit = hit_test_sketch_constraint(
            &single,
            sp,
            &cam,
            &cam_gtf,
            Vec3::Z,
            true,
            10.0,
            1000.0,
        );
        assert_eq!(hit, Some(42));

        let ed = open_inline_constraint_edit(
            &single.constraints[0],
            &single,
            &cam,
            &cam_gtf,
            Vec3::Z,
            true,
            10.0,
            1000.0,
        )
        .expect("inline editor opens");
        assert_eq!(ed.constraint_id, 42);
        assert_eq!(ed.channel, ConstraintChannel::Direct);
        assert_eq!(ed.buffer, "4.00");
        assert!(ed.select_all_on_focus);
    }

    #[test]
    fn ortho_workplane_visibility_filtering_and_4anchor_selection() {
        let mut cam = ViewportCameraState::default();
        assert_eq!(cam.active_workplane(), WorkplaneKind::Free3D);
        cam.orthographic = true;
        cam.orientation = crate::viewport::ViewPreset::Top.orientation();
        assert_eq!(cam.active_workplane(), WorkplaneKind::XY);
        cam.orientation = crate::viewport::ViewPreset::Right.orientation();
        assert_eq!(cam.active_workplane(), WorkplaneKind::YZ);
        cam.orientation = crate::viewport::ViewPreset::Front.orientation();
        assert_eq!(cam.active_workplane(), WorkplaneKind::XZ);

        let mut sk = SketchDraftSession::default();
        sk.subtool = SketchSubtool::Ruler;
        let p0 = sk.data.add_point(Vec3::ZERO);
        let p1 = sk.data.add_point(Vec3::new(3.0, 1.0, 2.0));
        let p2 = sk.data.add_point(Vec3::new(0.0, 4.0, 0.0));
        let p3 = sk.data.add_point(Vec3::new(5.0, 4.0, 0.0));

        // 1. Add X in Top (XY) -> blocked in Free3D perspective, succeeds in XY!
        assert!(sk.create_constraint_from_selection_in_workplane(WorkplaneKind::Free3D).is_err());
        sk.toggle_ruler_anchor_selection(ConstraintAnchor::Point(p0), false);
        sk.toggle_ruler_anchor_selection(ConstraintAnchor::Point(p1), true);
        sk.pending_distance_axis = AxisDir::X;
        assert!(sk.create_constraint_from_selection_in_workplane(WorkplaneKind::XY).is_ok());
        // Add Y in XY
        sk.pending_distance_axis = AxisDir::Y;
        assert!(sk.create_constraint_from_selection_in_workplane(WorkplaneKind::XY).is_ok());
        // Add Z in YZ
        sk.sync_active_workplane(WorkplaneKind::YZ);
        sk.pending_distance_axis = AxisDir::Z;
        assert!(sk.create_constraint_from_selection_in_workplane(WorkplaneKind::YZ).is_ok());

        let cn_x = &sk.data.constraints[0];
        let cn_y = &sk.data.constraints[1];
        let cn_z = &sk.data.constraints[2];
        assert!(cn_x.is_visible_in_workplane(WorkplaneKind::XY, false));
        assert!(cn_y.is_visible_in_workplane(WorkplaneKind::XY, false));
        assert!(!cn_z.is_visible_in_workplane(WorkplaneKind::XY, false));
        assert!(!cn_x.is_visible_in_workplane(WorkplaneKind::YZ, false));
        assert!(cn_y.is_visible_in_workplane(WorkplaneKind::YZ, false));
        assert!(cn_z.is_visible_in_workplane(WorkplaneKind::YZ, false));
        assert!(cn_x.is_visible_in_workplane(WorkplaneKind::Free3D, false));
        assert!(cn_z.is_visible_in_workplane(WorkplaneKind::Free3D, false));

        // 2. Shift-select 4 anchors -> creates 4-pt projected Angle in XY
        sk.toggle_ruler_anchor_selection(ConstraintAnchor::Point(p0), false);
        sk.toggle_ruler_anchor_selection(ConstraintAnchor::Point(p1), true);
        sk.toggle_ruler_anchor_selection(ConstraintAnchor::Point(p2), true);
        sk.toggle_ruler_anchor_selection(ConstraintAnchor::Point(p3), true);
        assert_eq!(sk.effective_ruler_anchors().len(), 4);
        assert!(sk.create_constraint_from_selection_in_workplane(WorkplaneKind::XY).is_ok());
        let ang4 = sk.data.constraints.last().unwrap();
        assert_eq!(ang4.kind, SketchConstraintKind::Angle);
        assert_eq!(ang4.pt_d, Some(ConstraintAnchor::Point(p3)));
        assert_eq!(ang4.workplane, WorkplaneKind::XY);
    }

    #[test]
    fn axis_colors_split_mark_grid_snap_and_conic_pill_labels() {
        assert_eq!(AxisDir::X.color(), Color::srgb(0.84, 0.20, 0.22));
        assert_eq!(AxisDir::Y.color(), Color::srgb(0.12, 0.68, 0.34));
        assert_eq!(AxisDir::Z.color(), Color::srgb(0.14, 0.48, 0.90));

        // 1. 3-point perpendicular-radii Circle/Ellipse radius labels format cleanly with R prefix
        let mut sk = SketchDraftSession::default();
        sk.data.support = SketchPlaneSupport::XY;
        let (_cid, [c, p1, p2]) = sk
            .data
            .create_radius_pair_circle_ellipse(
                Vec3::ZERO,
                Vec3::new(4.0, 0.0, 0.0),
                Vec3::new(0.0, 4.0, 0.0),
                Vec3::Z,
            )
            .unwrap();
        let (rad1_id, _) = sk
            .data
            .get_or_create_axis_distance_constraint(
                c,
                p1,
                DistanceAxisFilter::Direct,
                WorkplaneKind::XY,
            )
            .unwrap();
        let (rad2_id, _) = sk
            .data
            .get_or_create_axis_distance_constraint(
                c,
                p2,
                DistanceAxisFilter::Direct,
                WorkplaneKind::XY,
            )
            .unwrap();
        let pts = sk.data.vec3_points();
        let rad1_cn = sk.data.constraints.iter().find(|x| x.id == rad1_id).unwrap();
        let rad2_cn = sk.data.constraints.iter().find(|x| x.id == rad2_id).unwrap();
        let (_, rad1_lbl) = constraint_world_label_anchor(
            rad1_cn,
            &sk.data,
            &pts,
            Vec3::Z,
            Vec3::X,
            Vec3::Y,
            0.01,
        )
        .unwrap();
        let (_, rad2_lbl) = constraint_world_label_anchor(
            rad2_cn,
            &sk.data,
            &pts,
            Vec3::Z,
            Vec3::X,
            Vec3::Y,
            0.01,
        )
        .unwrap();
        assert_eq!(rad1_lbl, "R 4.00");
        assert_eq!(rad2_lbl, "R 4.00");

        // 2. Ignoring SplitMark vertex index lets resolve_priority_snap_with_masks snap cleanly to Grid
        let mut split_sk = SketchDraftSession::default();
        split_sk.data.support = SketchPlaneSupport::XY;
        let lp0 = split_sk.data.add_point(Vec3::ZERO);
        let lp1 = split_sk.data.add_point(Vec3::new(4.0, 0.0, 0.0));
        let line_id = split_sk
            .data
            .group_points(&[lp0, lp1], Some(CurvePrimitiveKind::Polyline))
            .unwrap();
        let p_split = split_sk.data.add_point(Vec3::new(1.98, 0.0, 0.0));
        split_sk
            .data
            .create_split(EdgeTargetRef::Segment(line_id), &[p_split], Vec3::Z);

        let mut ortho_proj = OrthographicProjection::default_3d();
        ortho_proj.scale = 0.01;
        let mut proj = Projection::Orthographic(ortho_proj);
        proj.update(1000.0, 1000.0);
        let mut cam = Camera::default();
        cam.computed.clip_from_view = proj.get_clip_from_view();
        let cam_gtf = GlobalTransform::from(Transform::from_xyz(0.0, 0.0, 10.0).looking_at(Vec3::ZERO, Vec3::Y));
        cam.computed.target_info = Some(bevy::camera::RenderTargetInfo {
            physical_size: UVec2::new(1000, 1000),
            scale_factor: 1.0,
        });
        let cursor = project_world_to_screen(&cam, &cam_gtf, Vec3::new(2.02, 0.01, 0.0)).unwrap();
        let ray = cam
            .viewport_to_world(&cam_gtf, Vec2::new(cursor.x, cursor.y))
            .unwrap();
        let mut masks = SnapMasks::default();
        masks.vertex = true;
        masks.grid = true;
        masks.intersect = false;
        masks.midpoint = false;
        masks.edge = false;
        let pts_w = split_sk.data.vec3_points();
        let hit = resolve_priority_snap_with_masks(
            cursor,
            ray,
            &cam,
            &cam_gtf,
            -Vec3::Z,
            masks,
            (0, 1.0),
            &pts_w,
            &[p_split],
            &[],
            &[],
            &[],
            &[],
            &split_sk.data.support,
            Vec3::ZERO,
        );
        assert_eq!(hit.kind, SnapKind::Grid);
        assert!(hit.world_pos.distance(Vec3::new(2.0, 0.0, 0.0)) < 1e-4);
    }
}
