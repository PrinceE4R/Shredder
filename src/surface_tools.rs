//! Surface Workbench ECS State, Intelligent Edge Picking, Live Preview, Freedom NURBS Sculpting,
//! Curviline on Surface, Split Surface, Stitch & Heal, Parametric Dependency Sync, and STEP Export.

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{Arc, Mutex, mpsc},
};

use bevy::{
    camera::visibility::NoFrustumCulling,
    mesh::{Indices, Mesh},
    prelude::*,
    window::RequestRedraw,
};
use bevy_egui::{
    EguiContexts,
    egui::{Pos2, pos2},
};

use crate::{
    cad_plane::DatumPlaneData,
    cad_sketch::{CurvePrimitiveKind, MirrorPlaneSpec, SketchData, SketchPlaneSupport},
    class_a_kernel::DVec3,
    cad_surface::{
        BezierSurface, CadSurfaceData, ConnectivityStatus, ContinuityOrder, ExactSurfaceEval,
        GordonGridOptions, GordonLoftStyle, GordonNetworkMode, GordonParamMode, GordonSolveResult,
        GuidePointRef, HealedSeamRecord, NurbsSurface, SampledCurveWithFrame, SketchCurveTarget,
        StepExportScope, StepExportUnit, StretchFillStyle, SurfaceBoundarySide,
        SurfaceEdgeBinding, SurfaceEdgeSource, SurfaceRecipe, analyze_curve_connectivity,
        bezier_surface_to_cad_nurbs, build_datum_plane_sketch_from_3d_curves,
        build_independent_sketch_from_3d_curve, export_exact_surfaces_to_step_ap214,
        heal_small_curve_gaps, intersect_cad_surface_with_plane, solve_bezier_patch_surface,
        solve_blend_surface, solve_extrude_surface, solve_fill_surface,
        solve_grid_surface_with_options, solve_multisection_loft_surface, solve_revolve_surface,
        solve_stretch_surface, solve_super_surface, solve_sweep_surface,
        split_cad_surface_by_plane, split_cad_surface_by_surface, stitch_and_heal_cad_surfaces,
    },
    cad_tools::{
        ActiveToolState as CadToolState, CapturedObject, CapturedPayload, GizmoAxis, SceneHistory,
        SceneSnapshot, SnapHit, SnapKind, pick_gizmo_axis, project_world_to_screen,
        resolve_priority_snap_full, spawn_sketch_entity,
    },
    hdri::GlobalHdriState,
    materials::{CadMatUniform, CadMaterialKind, CadSurfaceMaterial},
    scene_objects::{CadObjectKind, CadObjectSequence, CadSceneObject},
    ui::ShredderAccent,
    view_cube::{WORKSPACE_MODE_OBSERVE, WORKSPACE_MODE_SURFACE},
    viewport::{
        CadGeometry, CadSharedPrimitives, CadTopology, MainViewportCamera, OverlaySyncCacheReset,
        SketchDraftGizmoGroup, ViewportCameraState, ViewportDisplayState, ViewportInputGate,
        make_unique_copy_name, ray_triangle_intersect, spawn_cad_overlays,
        visible_grid_step_for_scale, world_per_pixel_at,
    },
};

// ============================================================================
// 1. TOOL ENUMS, ACTIONS & WORKBENCH STATE
// ============================================================================

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SurfaceToolKind {
    #[default]
    Select,
    SuperSurface,
    Fill,
    Stretch,
    MultisectionLoft,
    Grid,
    Blend,
    Extrude,
    Revolve,
    Sweep,
    FreedomNurbs,
    BezierPatch,
    CurveOnSurface,
    CurveOnSurfaceDatum,
    SplitStitchHeal,
}

impl SurfaceToolKind {
    pub const ALL: [Self; 15] = [
        Self::Select,
        Self::SuperSurface,
        Self::Fill,
        Self::Stretch,
        Self::MultisectionLoft,
        Self::Grid,
        Self::Blend,
        Self::Extrude,
        Self::Revolve,
        Self::Sweep,
        Self::FreedomNurbs,
        Self::BezierPatch,
        Self::CurveOnSurface,
        Self::CurveOnSurfaceDatum,
        Self::SplitStitchHeal,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Select => "Select",
            Self::SuperSurface => "SuperSurface",
            Self::Fill => "Fill Surface",
            Self::Stretch => "Stretch",
            Self::MultisectionLoft => "Multisection Loft",
            Self::Grid => "Gordon Grid",
            Self::Blend => "Blend",
            Self::Extrude => "Extrude",
            Self::Revolve => "Revolve",
            Self::Sweep => "Sweep",
            Self::FreedomNurbs => "Freedom NURBS",
            Self::BezierPatch => "Freedom Bézier",
            Self::CurveOnSurface => "Curve on Surf",
            Self::CurveOnSurfaceDatum => "Curve using Datum",
            Self::SplitStitchHeal => "Split, Stitch & Heal",
        }
    }

    pub const fn short_label(self) -> &'static str {
        match self {
            Self::Select => "Select",
            Self::SuperSurface => "Super",
            Self::Fill => "Fill",
            Self::Stretch => "Stretch",
            Self::MultisectionLoft => "Multi Loft",
            Self::Grid => "Gordon",
            Self::Blend => "Blend",
            Self::Extrude => "Extrude",
            Self::Revolve => "Revolve",
            Self::Sweep => "Sweep",
            Self::FreedomNurbs => "Freedom",
            Self::BezierPatch => "Free Bézier",
            Self::CurveOnSurface => "On Surf",
            Self::CurveOnSurfaceDatum => "Using Datum",
            Self::SplitStitchHeal => "Split/Stitch",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SplitStitchSubMode {
    #[default]
    Split,
    StitchHeal,
}

impl SplitStitchSubMode {
    pub const ALL: [Self; 2] = [Self::Split, Self::StitchHeal];
    pub const LABELS: [&'static str; 2] = ["Split Surface", "Stitch & Heal"];
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SurfacePickSlot {
    #[default]
    Boundary,
    VCurve,
    GuideRail,
    GuidePoint,
}

/// Floating circular `G0/G1/G2` continuity badge projected into viewport screen space.
#[derive(Clone, Debug)]
pub struct ViewportContinuityBadge {
    pub edge_index: usize,
    pub world_pos: Vec3,
    pub screen_pos: Pos2,
    pub continuity: ContinuityOrder,
    pub tangent_sign: f32,
    pub label: String,
    pub for_selected_entity: Option<Entity>,
}

/// Small-gap confirmation dialog state ("Points are disconnected, do you want to consider them connected?").
#[derive(Clone, Debug)]
pub struct SurfaceGapDialogState {
    pub max_gap: f32,
    pub gap_pairs: Vec<(Vec3, Vec3)>,
    pub allow_confirm_build: bool,
}

/// Active Freedom NURBS `Ctrl+R` loop-cut preview.
#[derive(Clone, Debug)]
pub struct FreedomLoopCutPreview {
    pub surface_entity: Entity,
    pub is_u: bool,
    pub param: f32,
    pub curve_pts: Vec<Vec3>,
}

/// Active Freedom NURBS 3D XYZ Gizmo drag session on selected control points.
#[derive(Clone, Debug)]
pub struct FreedomCvGizmoDrag {
    pub axis: GizmoAxis,
    pub origin_world: Vec3,
    pub start_positions: Vec<((usize, usize), Vec3)>,
    pub drag_plane_normal: Vec3,
    pub start_hit: Vec3,
    pub start_axis_param: f32,
}

/// Explicit Freedom NURBS Control-Vertex edit session with snapshot rollback on Cancel.
/// Behaves like Polyline in Sketch Mode: full Snapping, Box Selection marquee, `G` modal Grab,
/// 3D XYZ Move Gizmo, and explicit `U0/U1/V0/V1` boundary edge-side selection for Extrude (`E`).
#[derive(Clone, Debug)]
pub struct FreedomEditSession {
    pub entity: Entity,
    pub original_nurbs: NurbsSurface,
    pub original_exact: Option<ExactSurfaceEval>,
    pub selected_cvs: Vec<(usize, usize)>,
    /// Selected control-cage segments `((i0, j0, i1, j1))` for edge creasing & loop selection.
    pub selected_cage_edges: Vec<(usize, usize, usize, usize)>,
    pub hovered_cage_edge: Option<(usize, usize, usize, usize)>,
    pub active_crease: f32,
    pub selected_extrude_side: Option<SurfaceBoundarySide>,
    pub hovered_boundary_side: Option<SurfaceBoundarySide>,
    pub gizmo_hover: Option<GizmoAxis>,
    pub gizmo_drag: Option<FreedomCvGizmoDrag>,
    pub box_select_start: Option<Pos2>,
    pub box_select_current: Option<Pos2>,
    pub grab_modal: Option<(Vec3, Vec<((usize, usize), Vec3)>)>,
    pub snap_section_open: bool,
}

impl FreedomEditSession {
    pub fn new(
        entity: Entity,
        original_nurbs: NurbsSurface,
        original_exact: Option<ExactSurfaceEval>,
    ) -> Self {
        Self {
            entity,
            original_nurbs,
            original_exact,
            selected_cvs: Vec::new(),
            selected_cage_edges: Vec::new(),
            hovered_cage_edge: None,
            active_crease: 0.0,
            selected_extrude_side: None,
            hovered_boundary_side: None,
            gizmo_hover: None,
            gizmo_drag: None,
            box_select_start: None,
            box_select_current: None,
            grab_modal: None,
            snap_section_open: true,
        }
    }
}

/// Direction lock for the Blender Loop-Cut-like sliding Curve-on-Surface tool.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IsoSlideDirection {
    #[default]
    Auto,
    U,
    V,
}

impl IsoSlideDirection {
    pub const ALL: [Self; 3] = [Self::Auto, Self::U, Self::V];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::U => "U-Iso",
            Self::V => "V-Iso",
        }
    }
}

/// Interactive Blender Loop-Cut-like sliding isoparm Curve-on-Surface session.
/// Hovering any visible surface previews a live sliding edge; dragging slides smoothly across the
/// surface; releasing the mouse immediately spawns an independent 3D Sketch entity!
#[derive(Clone, Debug, Default)]
pub struct CurveOnSurfaceSession {
    pub direction_mode: IsoSlideDirection,
    pub target_entity: Option<Entity>,
    pub target_name: String,
    pub active_is_u: bool,
    pub param: f32,
    pub cursor_uv: Vec2,
    pub sliding: bool,
    pub hover_pos: Option<Vec3>,
    pub hover_normal: Option<Vec3>,
    pub preview_pts: Vec<Vec3>,
    pub preview_normals: Vec<Vec3>,
    pub preview_closed: bool,
}

/// Curve on Surface using Datum Plane session: intersects a target Surface with a Datum Plane
/// passing through it and creates a normal Sketch stuck to that Datum Plane (which can be copied
/// out as a free 3D sketch just like any normal sketch).
#[derive(Clone, Debug, Default)]
pub struct DatumCurveOnSurfaceSession {
    pub target_surface: Option<Entity>,
    pub target_surface_name: String,
    pub target_plane: Option<Entity>,
    pub target_plane_name: String,
    pub preview_curves: Vec<Vec<Vec3>>,
}

/// Export As STEP (AP214) modal state.
#[derive(Clone, Debug)]
pub struct StepExportModalState {
    pub open: bool,
    pub scope: StepExportScope,
    pub unit: StepExportUnit,
}

impl Default for StepExportModalState {
    fn default() -> Self {
        Self {
            open: false,
            scope: StepExportScope::VisibleSurfaces,
            unit: StepExportUnit::Millimeters,
        }
    }
}

/// Surface Psycho-inspired Curvature Comb Plot visualization settings (viewable in Observe & Surface Modes).
#[derive(Clone, Copy, Debug)]
pub struct CurvatureCombSettings {
    pub enabled: bool,
    pub selected_only: bool,
    pub show_u: bool,
    pub show_v: bool,
    pub show_boundaries: bool,
    pub scale: f32,
    pub density: usize,
    pub samples: usize,
}

impl Default for CurvatureCombSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            selected_only: false,
            show_u: true,
            show_v: true,
            show_boundaries: true,
            scale: 0.35,
            density: 5,
            samples: 36,
        }
    }
}

/// Queued surface operations triggered from the right inspector, bottom confirm bar,
/// viewport badges, right-click Scene Objects menu, or File > Export menu.
#[derive(Clone, Debug)]
pub enum SurfaceAction {
    SetTool(SurfaceToolKind),
    ConfirmActiveTool,
    CancelActiveTool,
    ConfirmGapConsiderConnected,
    CancelGapDialog,
    CycleEdgeContinuity {
        edge_index: usize,
        selected_entity: Option<Entity>,
    },
    SetEdgeContinuity {
        edge_index: usize,
        continuity: ContinuityOrder,
        selected_entity: Option<Entity>,
    },
    FlipEdgeTangentSign {
        edge_index: usize,
        selected_entity: Option<Entity>,
    },
    FlipEdge(usize),
    RemoveEdge(usize),
    FlipVCurve(usize),
    RemoveVCurve(usize),
    AutoChainSketchLoop,
    RemoveGuideRail(usize),
    SetGuideRailInfluence {
        index: usize,
        influence: f32,
    },
    RemoveGuidePoint(usize),
    SpawnFreedomPatch,
    SpawnFreedomBezierPatch,
    BezierSetDegrees {
        entity: Option<Entity>,
        du: u8,
        dv: u8,
    },
    BezierDetachEdges(Option<Entity>),
    EnterFreedomEdit(Entity),
    ConfirmFreedomEdit,
    CancelFreedomEdit,
    FreedomSetCrease(f32),
    FreedomSelectIsoLine {
        is_u: bool,
        idx: usize,
    },
    FreedomInsertHardCrease {
        is_u: bool,
        param: f32,
    },
    MakeSurfaceEditable {
        entity: Entity,
        lock_boundary: bool,
    },
    MakeMirrorEditable {
        entity: Entity,
    },
    CreateMirrorSurface {
        source: Entity,
        plane: MirrorPlaneSpec,
    },
    CreateLinearArraySurface {
        source: Entity,
        count: usize,
        step: Vec3,
    },
    CreatePolarArraySurface {
        source: Entity,
        count: usize,
        total_angle_deg: f32,
        axis: Vec3,
        center: Vec3,
    },
    FreedomExtrudeSelected {
        side_override: Option<SurfaceBoundarySide>,
    },
    FreedomSelectBoundarySide(SurfaceBoundarySide),
    FreedomToggleLoopCut,
    FreedomElevateU,
    FreedomElevateV,
    OpenSurfaceEditor(Entity),
    CloseSurfaceEditor,
    SetDatumCurveSurface(Option<Entity>),
    SetDatumCurvePlane(Option<Entity>),
    ApplyRebuildSelected(Entity),
    UpdateSelectedRecipe {
        entity: Entity,
        recipe: SurfaceRecipe,
        label: &'static str,
    },
    OpenStepExportModal,
    ExecuteStepExport {
        scope: StepExportScope,
        unit: StepExportUnit,
    },
}

/// Tag component for the live auto-smooth surface preview mesh entity.
#[derive(Component)]
pub struct SurfacePreviewMeshTag;

/// Central Surface Workbench resource holding live tool picks, previews, Freedom NURBS edit session,
/// Extrude/Revolve/Sweep parameters, Split/Stitch selections, Curve-on-Surface stroke, and STEP export.
#[derive(Resource)]
pub struct SurfaceWorkbenchState {
    pub tool: SurfaceToolKind,
    pub pick_slot: SurfacePickSlot,
    pub picked_edges: Vec<SurfaceEdgeBinding>,
    /// Explicit V-curves (`S_g`) for Gordon Grid networks (separate from U-curves in `picked_edges`).
    pub picked_v_edges: Vec<SurfaceEdgeBinding>,
    /// `(edge_source, display_label, influence_0_to_1)`
    pub picked_guide_rails: Vec<(SurfaceEdgeSource, String, f32)>,
    pub picked_guide_points: Vec<GuidePointRef>,
    /// Shared configuration for active Blend / SuperSurface / Grid / Stretch / Loft preview
    pub align: bool,
    pub fairness: f32,
    pub flatness: f32,
    pub tension: f32,
    pub bulge: f32,
    /// OCCT `BRepFill_Filling` / `GeomPlate` parameters for `SuperSurface`
    pub fill_degree: u8,
    pub fill_nb_pts_on_cur: u8,
    pub fill_nb_iter: u8,
    pub fill_anisotropy: bool,
    /// Gordon Grid (`S = S_f + S_g - T`) options & decomposition preview
    pub gordon_network_mode: GordonNetworkMode,
    pub gordon_loft_style: GordonLoftStyle,
    pub gordon_param_mode: GordonParamMode,
    pub gordon_crown: f32,
    pub gordon_tension: f32,
    pub gordon_show_decomposition: bool,
    pub preview_gordon_decomp: Option<GordonSolveResult>,
    /// Rational Bézier Patch parameters & Image-2 display toggles (freeform independent U/V by default)
    pub bezier_attach_edges: bool,
    pub bezier_deg_u: u8,
    pub bezier_deg_v: u8,
    pub bezier_crown: f32,
    pub bezier_width: f32,
    pub bezier_depth: f32,
    pub bezier_eval_u: f32,
    pub bezier_eval_v: f32,
    pub bezier_show_cage: bool,
    pub bezier_show_de_casteljau: bool,
    /// FreeCAD 1:1 Stretch (Fill boundary 2 to 4) style
    pub stretch_style: StretchFillStyle,
    /// Multisection Loft parameters
    pub loft_closed: bool,
    pub loft_smooth: bool,
    /// Extrude parameters (dir_idx: 0=+Z, 1=+X, 2=+Y, 3=-Z)
    pub extrude_dir_idx: usize,
    pub extrude_distance: f32,
    pub extrude_draft_deg: f32,
    pub extrude_twist_deg: f32,
    pub extrude_crown: f32,
    /// Revolve parameters (axis_idx: 0=Z, 1=X, 2=Y)
    pub revolve_axis_idx: usize,
    pub revolve_angle_deg: f32,
    pub revolve_radial_tension: f32,
    /// Sweep parameters
    pub sweep_scale_end: f32,
    pub sweep_twist_deg: f32,
    pub auto_smooth: bool,
    pub tessellation_quality: u8,
    pub assume_connected_gaps: bool,
    pub preview_nurbs: Option<NurbsSurface>,
    pub preview_exact: Option<ExactSurfaceEval>,
    pub preview_dirty: bool,
    pub hovered_edge: Option<(SurfaceEdgeSource, Vec<Vec3>, String)>,
    pub hovered_edge_screen: Option<(Pos2, String)>,
    pub badges: Vec<ViewportContinuityBadge>,
    pub gap_dialog: Option<SurfaceGapDialogState>,
    /// Unified Split, Stitch & Heal tool sub-mode and selections
    pub split_stitch_mode: SplitStitchSubMode,
    /// Split Surface selections
    pub split_target: Option<Entity>,
    pub split_cutter: Option<Entity>,
    /// Stitch & Heal selections (supports BOTH 4-sided quad edges and SuperSurface/Fill/Split trim edges!)
    pub stitch_first: Option<(Entity, SurfaceEdgeSource, String)>,
    pub stitch_second: Option<(Entity, SurfaceEdgeSource, String)>,
    pub stitch_smooth_g1: bool,
    /// Explicitly opened right-panel surface editor (ONLY entered via right-click -> Edit in Surface Mode!)
    pub editing_surface_entity: Option<Entity>,
    /// Explicit Freedom NURBS CV edit session (CVs & CV gizmo are ONLY shown while Some)
    pub freedom_edit: Option<FreedomEditSession>,
    pub loop_cut: Option<FreedomLoopCutPreview>,
    /// Double-click tracker (kept for compatibility; clicking/double-clicking only selects surfaces)
    pub last_click_surface: Option<(Entity, f64)>,
    /// Curviline on Surface live stroke
    pub curve_on_surf: CurveOnSurfaceSession,
    /// Curve on Surface using Datum Plane session
    pub datum_curve_on_surf: DatumCurveOnSurfaceSession,
    /// Surface Psycho Curvature Comb Plot settings (Observe Mode + Surface Mode)
    pub comb: CurvatureCombSettings,
    /// Export As STEP dialog
    pub step_modal: StepExportModalState,
    /// Pending UI / context-menu actions
    pub pending_actions: Vec<SurfaceAction>,
    /// Cached parent checksums for reactive parametric updates
    pub last_sketch_hashes: HashMap<u64, u64>,
    pub last_surface_revisions: HashMap<u64, u64>,
    /// Tracks `SceneHistory::generation` to invalidate stale Freedom CV sessions on Undo/Redo
    pub last_history_generation: u64,
}

impl Default for SurfaceWorkbenchState {
    fn default() -> Self {
        Self {
            tool: SurfaceToolKind::Select,
            pick_slot: SurfacePickSlot::Boundary,
            picked_edges: Vec::new(),
            picked_v_edges: Vec::new(),
            picked_guide_rails: Vec::new(),
            picked_guide_points: Vec::new(),
            align: true,
            fairness: 0.65,
            flatness: 0.25,
            tension: 1.0,
            bulge: 1.0,
            fill_degree: 3,
            fill_nb_pts_on_cur: 24,
            fill_nb_iter: 3,
            fill_anisotropy: false,
            gordon_network_mode: GordonNetworkMode::Auto,
            gordon_loft_style: GordonLoftStyle::SmoothCubic,
            gordon_param_mode: GordonParamMode::Intersection,
            gordon_crown: 0.0,
            gordon_tension: 1.0,
            gordon_show_decomposition: false,
            preview_gordon_decomp: None,
            bezier_attach_edges: false,
            bezier_deg_u: 3,
            bezier_deg_v: 3,
            bezier_crown: 0.35,
            bezier_width: 2.2,
            bezier_depth: 2.2,
            bezier_eval_u: 0.55,
            bezier_eval_v: 0.45,
            bezier_show_cage: true,
            bezier_show_de_casteljau: true,
            stretch_style: StretchFillStyle::Stretch,
            loft_closed: false,
            loft_smooth: true,
            extrude_dir_idx: 0,
            extrude_distance: 1.5,
            extrude_draft_deg: 0.0,
            extrude_twist_deg: 0.0,
            extrude_crown: 0.0,
            revolve_axis_idx: 0,
            revolve_angle_deg: 360.0,
            revolve_radial_tension: 1.0,
            sweep_scale_end: 1.0,
            sweep_twist_deg: 0.0,
            auto_smooth: true,
            tessellation_quality: 2,
            assume_connected_gaps: false,
            preview_nurbs: None,
            preview_exact: None,
            preview_dirty: false,
            hovered_edge: None,
            hovered_edge_screen: None,
            badges: Vec::new(),
            gap_dialog: None,
            split_stitch_mode: SplitStitchSubMode::Split,
            split_target: None,
            split_cutter: None,
            stitch_first: None,
            stitch_second: None,
            stitch_smooth_g1: true,
            editing_surface_entity: None,
            freedom_edit: None,
            loop_cut: None,
            last_click_surface: None,
            curve_on_surf: CurveOnSurfaceSession::default(),
            datum_curve_on_surf: DatumCurveOnSurfaceSession::default(),
            comb: CurvatureCombSettings::default(),
            step_modal: StepExportModalState::default(),
            pending_actions: Vec::new(),
            last_sketch_hashes: HashMap::new(),
            last_surface_revisions: HashMap::new(),
            last_history_generation: 0,
        }
    }
}

impl SurfaceWorkbenchState {
    pub fn push_action(&mut self, action: SurfaceAction) {
        self.pending_actions.push(action);
    }

    pub fn clear_active_draft(&mut self) {
        self.picked_edges.clear();
        self.picked_v_edges.clear();
        self.picked_guide_rails.clear();
        self.picked_guide_points.clear();
        self.pick_slot = SurfacePickSlot::Boundary;
        self.assume_connected_gaps = false;
        self.preview_nurbs = None;
        self.preview_exact = None;
        self.preview_gordon_decomp = None;
        self.preview_dirty = true;
        self.gap_dialog = None;
        self.split_target = None;
        self.split_cutter = None;
        self.stitch_first = None;
        self.stitch_second = None;
        self.loop_cut = None;
        self.hovered_edge = None;
        self.hovered_edge_screen = None;
        self.curve_on_surf = CurveOnSurfaceSession::default();
        self.datum_curve_on_surf = DatumCurveOnSurfaceSession::default();
    }

    pub fn extrude_direction_vec(&self) -> [f32; 3] {
        match self.extrude_dir_idx {
            1 => [1.0, 0.0, 0.0],
            2 => [0.0, 1.0, 0.0],
            3 => [0.0, 0.0, -1.0],
            _ => [0.0, 0.0, 1.0],
        }
    }

    pub fn revolve_axis_vec(&self) -> [f32; 3] {
        match self.revolve_axis_idx {
            1 => [1.0, 0.0, 0.0],
            2 => [0.0, 1.0, 0.0],
            _ => [0.0, 0.0, 1.0],
        }
    }

    pub fn has_confirmable_operation(&self) -> bool {
        if self.freedom_edit.is_some() {
            return true;
        }
        match self.tool {
            SurfaceToolKind::Blend => self.picked_edges.len() >= 2,
            SurfaceToolKind::SuperSurface | SurfaceToolKind::Fill => {
                self.picked_edges.len() >= 2
                    || (self.picked_edges.len() == 1 && self.preview_nurbs.is_some())
            }
            SurfaceToolKind::BezierPatch => true,
            SurfaceToolKind::Stretch => {
                (2..=4).contains(&self.picked_edges.len())
                    || (self.picked_edges.len() == 1 && self.preview_nurbs.is_some())
            }
            SurfaceToolKind::MultisectionLoft => self.picked_edges.len() >= 2,
            SurfaceToolKind::Grid => {
                (self.picked_edges.len() >= 2 && self.picked_v_edges.len() >= 2)
                    || self.picked_edges.len() >= 2
                    || (self.picked_edges.len() == 1 && self.preview_nurbs.is_some())
            }
            SurfaceToolKind::Extrude => !self.picked_edges.is_empty(),
            SurfaceToolKind::Revolve => !self.picked_edges.is_empty(),
            SurfaceToolKind::Sweep => self.picked_edges.len() >= 2,
            SurfaceToolKind::CurveOnSurfaceDatum => {
                self.datum_curve_on_surf.target_surface.is_some()
                    && self.datum_curve_on_surf.target_plane.is_some()
                    && !self.datum_curve_on_surf.preview_curves.is_empty()
            }
            SurfaceToolKind::SplitStitchHeal => match self.split_stitch_mode {
                SplitStitchSubMode::Split => {
                    self.split_target.is_some() && self.split_cutter.is_some()
                }
                SplitStitchSubMode::StitchHeal => {
                    self.stitch_first.is_some() && self.stitch_second.is_some()
                }
            },
            _ => false,
        }
    }
}

// ============================================================================
// 2. STEP EXPORT FILE DIALOG CHANNEL (DESKTOP + WASM)
// ============================================================================

#[derive(Clone, Debug)]
pub struct StepSaveResult {
    pub path: Option<PathBuf>,
    pub content: String,
    pub surface_count: usize,
    pub unit_label: &'static str,
}

#[derive(Resource)]
pub struct StepExportDialogChannel {
    tx: mpsc::Sender<StepSaveResult>,
    rx: Mutex<mpsc::Receiver<StepSaveResult>>,
    pub pending: bool,
}

impl Default for StepExportDialogChannel {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            tx,
            rx: Mutex::new(rx),
            pending: false,
        }
    }
}

impl StepExportDialogChannel {
    #[cfg(not(target_arch = "wasm32"))]
    pub fn trigger_save(
        &mut self,
        default_name: String,
        content: String,
        surface_count: usize,
        unit_label: &'static str,
    ) {
        if self.pending {
            return;
        }
        self.pending = true;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let dlg = rfd::FileDialog::new()
                .set_title("Export Surfaces as STEP (AP214)")
                .add_filter("STEP AP214 CAD Surface", &["step", "stp"])
                .set_file_name(&default_name);
            let _ = tx.send(StepSaveResult {
                path: dlg.save_file(),
                content,
                surface_count,
                unit_label,
            });
        });
    }

    #[cfg(target_arch = "wasm32")]
    pub fn trigger_save(
        &mut self,
        _default_name: String,
        content: String,
        surface_count: usize,
        unit_label: &'static str,
    ) {
        let _ = self.tx.send(StepSaveResult {
            path: None,
            content,
            surface_count,
            unit_label,
        });
    }

    pub fn poll(&mut self, redraw: &mut MessageWriter<RequestRedraw>) -> Vec<StepSaveResult> {
        let mut out = Vec::new();
        if let Ok(rx) = self.rx.lock() {
            while let Ok(item) = rx.try_recv() {
                self.pending = false;
                out.push(item);
                redraw.write(RequestRedraw);
            }
        }
        if self.pending {
            redraw.write(RequestRedraw);
        }
        out
    }
}

// ============================================================================
// 3. SURFACE ENTITY SPAWNING & IN-PLACE MESH REBUILD
// ============================================================================

/// Spawns a committed `CadObjectKind::Surface` entity backed by a custom `CadSurfaceData` NURBS surface.
#[allow(clippy::too_many_arguments)]
pub fn spawn_nurbs_surface_entity(
    commands: &mut Commands,
    meshes: &mut Assets<Mesh>,
    std_materials: &mut Assets<StandardMaterial>,
    cad_materials: &mut Assets<CadSurfaceMaterial>,
    shared: &CadSharedPrimitives,
    scene_obj: CadSceneObject,
    surface_data: CadSurfaceData,
    transform: Transform,
    env_texture: Handle<Image>,
) -> Entity {
    let mesh = surface_data.build_render_mesh();
    let mut topo = CadTopology::from_mesh(&mesh);
    topo.source_mesh = Some(mesh.clone());

    let surface_mesh_h = meshes.add(mesh);
    let cad_mat_h = cad_materials.add(CadSurfaceMaterial {
        uniform: CadMatUniform::default(),
        env_texture,
    });
    let overlays = spawn_cad_overlays(commands, meshes, std_materials, shared, &topo, transform);

    let initial_vis = if scene_obj.visible {
        Visibility::Visible
    } else {
        Visibility::Hidden
    };

    commands
        .spawn((
            CadGeometry,
            scene_obj,
            surface_data,
            topo,
            overlays,
            Mesh3d(surface_mesh_h),
            MeshMaterial3d(cad_mat_h),
            transform,
            initial_vis,
            NoFrustumCulling,
        ))
        .id()
}

/// Rebuilds an existing NURBS surface entity's exact/adaptive auto-smooth `Mesh` and `CadTopology` in-place.
pub fn rebuild_surface_entity_mesh(
    surface_data: &CadSurfaceData,
    mesh_handle: &Handle<Mesh>,
    topo: &mut CadTopology,
    meshes: &mut Assets<Mesh>,
) {
    let new_mesh = surface_data.build_render_mesh();
    let mut new_topo = CadTopology::from_mesh(&new_mesh);
    new_topo.source_mesh = Some(new_mesh.clone());
    *topo = new_topo;
    if let Some(mut existing) = meshes.get_mut(mesh_handle) {
        *existing = new_mesh;
    }
}

// ============================================================================
// 4. INTELLIGENT EDGE RESOLUTION & SCENE PICKING (ITEM 0)
// ============================================================================

/// Splits a polyline or piecewise-linear polygon into its individual corner-to-corner straight edges.
/// Returns at least 2 edges only when the input genuinely represents a piecewise-linear polyline/polygon
/// (never splits smoothly sampled curved primitives like circles, arcs, ellipses, or splines).
pub fn extract_polyline_subedges(poly: &[Vec3], is_explicit_polyline: bool) -> Vec<[Vec3; 2]> {
    if poly.len() < 2 {
        return Vec::new();
    }
    let mut clean: Vec<Vec3> = Vec::with_capacity(poly.len());
    for &p in poly {
        if clean
            .last()
            .map_or(true, |&prev| prev.distance_squared(p) > 1e-10)
        {
            clean.push(p);
        }
    }
    if clean.len() < 2 {
        return Vec::new();
    }
    if clean.len() == 2 {
        return vec![[clean[0], clean[1]]];
    }

    let mut has_sharp_corner = false;
    let mut has_smooth_bend = false;
    let mut corners: Vec<Vec3> = vec![clean[0]];
    for i in 1..(clean.len() - 1) {
        let d0 = (clean[i] - clean[i - 1]).normalize_or_zero();
        let d1 = (clean[i + 1] - clean[i]).normalize_or_zero();
        let dot = d0.dot(d1);
        if dot < 0.99985 {
            corners.push(clean[i]);
        }
        if dot < 0.96 {
            has_sharp_corner = true;
        } else if dot < 0.99985 {
            has_smooth_bend = true;
        }
    }
    corners.push(*clean.last().unwrap());

    if !is_explicit_polyline && (has_smooth_bend || !has_sharp_corner) {
        return Vec::new();
    }
    if corners.len() >= 3 {
        corners.windows(2).map(|w| [w[0], w[1]]).collect()
    } else if is_explicit_polyline && clean.len() >= 3 {
        clean.windows(2).map(|w| [w[0], w[1]]).collect()
    } else {
        Vec::new()
    }
}

/// Lightweight read-only snapshot of visible sketches and surfaces for resolving `SurfaceEdgeSource`.
pub struct SceneEdgeLookup {
    pub sketches: HashMap<u64, (String, SketchData, Transform, bool)>,
    pub surfaces: HashMap<u64, (String, CadSurfaceData, Transform, bool)>,
}

impl SceneEdgeLookup {
    /// Resolves any `SurfaceEdgeSource` to its sampled 3D curve + optional cross-boundary frame.
    /// Automatically ignores hidden objects & dotted construction lines!
    pub fn resolve_edge(&self, src: &SurfaceEdgeSource, flip: bool) -> Option<SampledCurveWithFrame> {
        let mut curve = match src {
            SurfaceEdgeSource::SketchCurve {
                sketch_order,
                target,
            } => {
                let (_, sk, tf, visible) = self.sketches.get(sketch_order)?;
                if !visible {
                    return None;
                }
                let fallback_n = sk.support.frame().map(|(_, _, _, n)| n).unwrap_or(Vec3::Z);
                let entries = sk.evaluated_segments_with_options(fallback_n, 0.008, false);
                let want = target.to_handle();
                let wanted_piece = match *target {
                    SketchCurveTarget::SpanPiece { piece_idx, .. }
                    | SketchCurveTarget::SpanSubEdge { piece_idx, .. } => Some(piece_idx),
                    _ => None,
                };
                let matching: Vec<(CurvePrimitiveKind, Vec<Vec3>)> = entries
                    .into_iter()
                    .filter(|e| e.target == want && !e.is_construction)
                    .map(|e| (e.kind, e.polyline))
                    .collect();
                let (entry_kind, mut local_poly) = if !matching.is_empty() {
                    let idx = wanted_piece.unwrap_or(0).min(matching.len() - 1);
                    matching[idx].clone()
                } else {
                    // Direct fallback for SplitPiece / nested split curves or targets not in top-level list
                    let raw_ref = match *target {
                        SketchCurveTarget::Segment(id)
                        | SketchCurveTarget::SegmentEdge { seg_id: id, .. }
                        | SketchCurveTarget::SpanPiece {
                            host_id: id,
                            is_chain: false,
                            ..
                        }
                        | SketchCurveTarget::SpanSubEdge {
                            host_id: id,
                            is_chain: false,
                            ..
                        } => Some(crate::cad_sketch::EdgeTargetRef::Segment(id)),
                        SketchCurveTarget::SplitPiece {
                            split_id,
                            piece_idx,
                        }
                        | SketchCurveTarget::SplitSubEdge {
                            split_id,
                            piece_idx,
                            ..
                        } => Some(crate::cad_sketch::EdgeTargetRef::SplitPiece {
                            split_id,
                            piece_idx,
                        }),
                        SketchCurveTarget::Chain(id)
                        | SketchCurveTarget::ChainEdge { chain_id: id, .. }
                        | SketchCurveTarget::SpanPiece {
                            host_id: id,
                            is_chain: true,
                            ..
                        }
                        | SketchCurveTarget::SpanSubEdge {
                            host_id: id,
                            is_chain: true,
                            ..
                        } => Some(crate::cad_sketch::EdgeTargetRef::Chain(id)),
                        SketchCurveTarget::Trim(_) | SketchCurveTarget::Blend(_) => None,
                    };
                    let poly = raw_ref
                        .map(|r| sk.evaluate_target_raw_polyline(r, fallback_n, 0.008))
                        .unwrap_or_default();
                    if poly.len() < 2 {
                        return None;
                    }
                    let fallback_kind = if matches!(*target, SketchCurveTarget::SegmentEdge { .. })
                    {
                        CurvePrimitiveKind::Polyline
                    } else {
                        CurvePrimitiveKind::BSplineNurbs
                    };
                    (fallback_kind, poly)
                };
                if let Some(edge_idx) = target.sub_edge_idx() {
                    let is_explicit =
                        matches!(entry_kind, CurvePrimitiveKind::Polyline | CurvePrimitiveKind::Line);
                    let sub = extract_polyline_subedges(&local_poly, is_explicit);
                    if let Some(pair) = sub.get(edge_idx).or_else(|| sub.last()) {
                        local_poly = vec![pair[0], pair[1]];
                    }
                }
                let m = tf.to_matrix();
                let pts: Vec<Vec3> = local_poly
                    .into_iter()
                    .map(|p| m.transform_point3(p))
                    .collect();
                if pts.len() < 2 {
                    return None;
                }
                SampledCurveWithFrame::from_points(pts)
            }
            SurfaceEdgeSource::SurfaceBoundary {
                surface_order,
                side,
            } => {
                let (_, surf, tf, visible) = self.surfaces.get(surface_order)?;
                if !visible {
                    return None;
                }
                let mut f = surf.sample_boundary_with_frame(*side, 24);
                transform_sampled_frame(&mut f, tf);
                f
            }
            SurfaceEdgeSource::SurfaceTrimEdge {
                surface_order,
                edge_index,
            } => {
                let (_, surf, tf, visible) = self.surfaces.get(surface_order)?;
                if !visible {
                    return None;
                }
                let mut f = surf.sample_edge_with_frame(*edge_index, 24);
                transform_sampled_frame(&mut f, tf);
                f
            }
        };
        if flip {
            curve = curve.reversed();
        }
        Some(curve)
    }

    pub fn resolve_guide_point(&self, gp: &GuidePointRef) -> Vec3 {
        if let (Some(so), Some(pi)) = (gp.sketch_order, gp.point_idx)
            && let Some((_, sk, tf, visible)) = self.sketches.get(&so)
            && *visible
            && let Some(&raw) = sk.points.get(pi)
        {
            return tf.to_matrix().transform_point3(Vec3::from_array(raw));
        }
        Vec3::from_array(gp.position)
    }
}

/// Evaluates a parametric `SurfaceRecipe` against the current scene lookup, returning both
/// the NURBS representation and the exact double-precision Class-A kernel evaluator.
pub fn evaluate_surface_recipe(
    recipe: &SurfaceRecipe,
    lookup: &SceneEdgeLookup,
    heal_gaps: bool,
) -> Option<(NurbsSurface, Option<ExactSurfaceEval>)> {
    match recipe {
        SurfaceRecipe::Blend {
            edge_a,
            edge_b,
            align,
            tension,
            bulge,
        } => {
            let ca = lookup.resolve_edge(&edge_a.source, edge_a.flip)?;
            let cb = lookup.resolve_edge(&edge_b.source, edge_b.flip)?;
            Some(solve_blend_surface(
                &ca,
                &cb,
                edge_a.continuity,
                edge_b.continuity,
                *tension,
                *bulge,
                *align,
                [edge_a.tangent_sign, edge_b.tangent_sign],
            ))
        }
        SurfaceRecipe::SuperSurface {
            edges,
            guide_rails,
            guide_rail_influences,
            guide_points,
            align,
            fairness,
            flatness,
        } => {
            if edges.is_empty() {
                return None;
            }
            let mut curves = Vec::with_capacity(edges.len());
            let mut conts = Vec::with_capacity(edges.len());
            let mut signs = Vec::with_capacity(edges.len());
            for e in edges {
                curves.push(lookup.resolve_edge(&e.source, e.flip)?);
                conts.push(e.continuity);
                signs.push(e.tangent_sign);
            }
            if curves.len() == 1 && !curves[0].is_closed_loop() {
                return None;
            }
            if heal_gaps && curves.len() >= 2 {
                heal_small_curve_gaps(&mut curves);
            }
            let mut rails = Vec::with_capacity(guide_rails.len());
            let mut rail_infs = Vec::with_capacity(guide_rails.len());
            for (idx, r) in guide_rails.iter().enumerate() {
                if let Some(c) = lookup.resolve_edge(r, false) {
                    rails.push(c);
                    rail_infs.push(guide_rail_influences.get(idx).copied().unwrap_or(1.0).clamp(0.0, 1.0));
                }
            }
            let pts: Vec<Vec3> = guide_points
                .iter()
                .map(|gp| lookup.resolve_guide_point(gp))
                .collect();
            Some(solve_super_surface(
                &curves,
                &conts,
                &signs,
                &rails,
                &rail_infs,
                &pts,
                *align,
                *fairness,
                *flatness,
            ))
        }
        SurfaceRecipe::Fill {
            edges,
            guide_rails,
            guide_rail_influences,
            guide_points,
            degree,
            nb_pts_on_cur,
            nb_iter,
            anisotropy,
            align,
        } => {
            if edges.is_empty() {
                return None;
            }
            let mut curves = Vec::with_capacity(edges.len());
            let mut conts = Vec::with_capacity(edges.len());
            let mut signs = Vec::with_capacity(edges.len());
            for e in edges {
                curves.push(lookup.resolve_edge(&e.source, e.flip)?);
                conts.push(e.continuity);
                signs.push(e.tangent_sign);
            }
            if curves.len() == 1 && !curves[0].is_closed_loop() {
                return None;
            }
            if heal_gaps && curves.len() >= 2 {
                heal_small_curve_gaps(&mut curves);
            }
            let mut rails = Vec::with_capacity(guide_rails.len());
            let mut rail_infs = Vec::with_capacity(guide_rails.len());
            for (idx, r) in guide_rails.iter().enumerate() {
                if let Some(c) = lookup.resolve_edge(r, false) {
                    rails.push(c);
                    rail_infs.push(guide_rail_influences.get(idx).copied().unwrap_or(1.0).clamp(0.0, 1.0));
                }
            }
            let pts: Vec<Vec3> = guide_points
                .iter()
                .map(|gp| lookup.resolve_guide_point(gp))
                .collect();
            Some(solve_fill_surface(
                &curves,
                &conts,
                &signs,
                &rails,
                &rail_infs,
                &pts,
                *degree,
                *nb_pts_on_cur,
                *nb_iter,
                *anisotropy,
                *align,
            ))
        }
        SurfaceRecipe::Grid {
            edges,
            v_edges,
            guide_rails,
            guide_rail_influences,
            guide_points,
            align,
            network_mode,
            loft_style,
            param_mode,
            crown,
            tension,
            fairness,
        } => {
            if edges.is_empty() && v_edges.is_empty() {
                return None;
            }
            let mut u_curves = Vec::with_capacity(edges.len());
            let mut conts = Vec::with_capacity(edges.len());
            let mut signs = Vec::with_capacity(edges.len());
            for e in edges {
                u_curves.push(lookup.resolve_edge(&e.source, e.flip)?);
                conts.push(e.continuity);
                signs.push(e.tangent_sign);
            }
            let mut v_curves = Vec::with_capacity(v_edges.len());
            for ve in v_edges {
                v_curves.push(lookup.resolve_edge(&ve.source, ve.flip)?);
            }
            if u_curves.len() == 1 && v_curves.is_empty() && !u_curves[0].is_closed_loop() {
                return None;
            }
            if heal_gaps && u_curves.len() <= 4 && v_curves.is_empty() {
                heal_small_curve_gaps(&mut u_curves);
            }
            let mut rails = Vec::with_capacity(guide_rails.len());
            let mut rail_infs = Vec::with_capacity(guide_rails.len());
            for (idx, r) in guide_rails.iter().enumerate() {
                if let Some(c) = lookup.resolve_edge(r, false) {
                    rails.push(c);
                    rail_infs.push(guide_rail_influences.get(idx).copied().unwrap_or(1.0).clamp(0.0, 1.0));
                }
            }
            let pts: Vec<Vec3> = guide_points
                .iter()
                .map(|gp| lookup.resolve_guide_point(gp))
                .collect();
            let opts = GordonGridOptions {
                network_mode: *network_mode,
                loft_style: *loft_style,
                param_mode: *param_mode,
                crown: *crown as f64,
                tension: *tension as f64,
                fairness: *fairness as f64,
            };
            let (nurbs, exact, _) = solve_grid_surface_with_options(
                &u_curves,
                &v_curves,
                &conts,
                &signs,
                &rails,
                &rail_infs,
                &pts,
                *align,
                &opts,
            );
            Some((nurbs, exact))
        }
        SurfaceRecipe::BezierPatch {
            edges,
            attach_boundary_edges,
            degree_u,
            degree_v,
            crown,
            width,
            depth,
            custom_surface,
            vertex_creases,
            edge_creases,
            ..
        } => {
            let mut curves = Vec::with_capacity(edges.len());
            if *attach_boundary_edges {
                for e in edges {
                    if let Some(c) = lookup.resolve_edge(&e.source, e.flip) {
                        curves.push(c);
                    }
                }
                if heal_gaps && curves.len() >= 2 {
                    heal_small_curve_gaps(&mut curves);
                }
            }
            let (mut nurbs, mut exact) = solve_bezier_patch_surface(
                &curves,
                *attach_boundary_edges,
                *degree_u,
                *degree_v,
                *crown,
                *width,
                *depth,
                (Vec3::ZERO, Vec3::X, Vec3::Y),
                custom_surface.as_ref(),
            );
            if !vertex_creases.is_empty() || !edge_creases.is_empty() {
                CadSurfaceData::apply_crease_weights_to_nurbs(
                    &mut nurbs,
                    vertex_creases,
                    edge_creases,
                );
                if let Some(ExactSurfaceEval::Bezier(ref mut bz)) = exact {
                    for i in 0..=bz.degree_u {
                        for j in 0..=bz.degree_v {
                            bz.weights[j][i] = (nurbs.control_points[i][j][3] as f64).max(0.05);
                        }
                    }
                }
            }
            Some((nurbs, exact))
        }
        SurfaceRecipe::Stretch {
            edges, fill_style, ..
        } => {
            if edges.is_empty() {
                return None;
            }
            let mut curves = Vec::with_capacity(edges.len().min(4));
            for e in edges.iter().take(4) {
                curves.push(lookup.resolve_edge(&e.source, e.flip)?);
            }
            if curves.len() == 1 && !curves[0].is_closed_loop() {
                return None;
            }
            if heal_gaps && curves.len() >= 3 {
                heal_small_curve_gaps(&mut curves);
            }
            Some(solve_stretch_surface(&curves, *fill_style))
        }
        SurfaceRecipe::MultisectionLoft {
            sections,
            guide_rails,
            guide_rail_influences,
            guide_points,
            closed_loft,
            smooth_sections,
            align,
        } => {
            if sections.len() < 2 {
                return None;
            }
            let mut raw_items: Vec<(Option<u64>, ContinuityOrder, f32, SampledCurveWithFrame)> =
                Vec::with_capacity(sections.len());
            for e in sections {
                let c = lookup.resolve_edge(&e.source, e.flip)?;
                let sk_owner = match e.source {
                    SurfaceEdgeSource::SketchCurve { sketch_order, .. } => Some(sketch_order),
                    _ => None,
                };
                raw_items.push((sk_owner, e.continuity, e.tangent_sign, c));
            }
            // Auto-chain consecutive touching edges from the SAME sketch into composite section
            // loops (e.g. a 4-edge rectangle or multi-segment spline loop) while keeping separate
            // sketches or disjoint curves as distinct loft sections!
            let (curves, conts, signs) = merge_connected_loft_sections(&raw_items);
            if curves.len() < 2 {
                return None;
            }
            let mut rails = Vec::with_capacity(guide_rails.len());
            let mut rail_infs = Vec::with_capacity(guide_rails.len());
            for (idx, r) in guide_rails.iter().enumerate() {
                if let Some(c) = lookup.resolve_edge(r, false) {
                    rails.push(c);
                    rail_infs.push(guide_rail_influences.get(idx).copied().unwrap_or(1.0).clamp(0.0, 1.0));
                }
            }
            let pts: Vec<Vec3> = guide_points
                .iter()
                .map(|gp| lookup.resolve_guide_point(gp))
                .collect();
            Some(solve_multisection_loft_surface(
                &curves,
                &conts,
                &signs,
                &rails,
                &rail_infs,
                &pts,
                *closed_loft,
                *smooth_sections,
                *align,
            ))
        }
        SurfaceRecipe::Extrude {
            profile,
            direction,
            distance,
            draft_deg,
            twist_deg,
            crown,
        } => {
            let prof = lookup.resolve_edge(&profile.source, profile.flip)?;
            Some(solve_extrude_surface(
                &prof,
                Vec3::from_array(*direction),
                *distance,
                *draft_deg,
                *twist_deg,
                *crown,
            ))
        }
        SurfaceRecipe::Revolve {
            profile,
            axis_origin,
            axis_dir,
            angle_deg,
            radial_tension,
        } => {
            let prof = lookup.resolve_edge(&profile.source, profile.flip)?;
            Some(solve_revolve_surface(
                &prof,
                Vec3::from_array(*axis_origin),
                Vec3::from_array(*axis_dir),
                *angle_deg,
                *radial_tension,
            ))
        }
        SurfaceRecipe::Sweep {
            profile,
            path,
            scale_end,
            twist_deg,
        } => {
            let prof = lookup.resolve_edge(&profile.source, profile.flip)?;
            let pth = lookup.resolve_edge(&path.source, path.flip)?;
            Some(solve_sweep_surface(&prof, &pth, *scale_end, *twist_deg))
        }
        SurfaceRecipe::Mirrored {
            source_surface_order,
            plane,
        } => {
            let (_, src, _, _) = lookup.surfaces.get(source_surface_order)?;
            Some(src.mirrored_geometry(plane))
        }
        SurfaceRecipe::SplitHalf {
            parent_surface_order,
            cutter_surface_order,
            cutter_plane_origin,
            cutter_plane_normal,
            keep_positive,
        } => {
            let (_, parent, parent_tf, _) = lookup.surfaces.get(parent_surface_order)?;
            let halves = if let Some(cid) = cutter_surface_order
                && let Some((_, cutter, cutter_tf, _)) = lookup.surfaces.get(cid)
            {
                split_cad_surface_by_surface(parent, parent_tf, cutter, cutter_tf)
            } else {
                split_cad_surface_by_plane(
                    parent,
                    parent_tf,
                    Vec3::from_array(*cutter_plane_origin),
                    Vec3::from_array(*cutter_plane_normal),
                )
            }?;
            let chosen = if *keep_positive { halves.0 } else { halves.1 };
            let nurbs = chosen.to_cad_nurbs();
            Some((nurbs, Some(ExactSurfaceEval::Variational(chosen))))
        }
        SurfaceRecipe::FreedomNurbs { .. } | SurfaceRecipe::Stitched { .. } => None,
    }
}

fn transform_sampled_frame(f: &mut SampledCurveWithFrame, tf: &Transform) {
    if *tf == Transform::IDENTITY {
        return;
    }
    let m = tf.to_matrix();
    for p in &mut f.points {
        *p = m.transform_point3(*p);
    }
    if let Some(ref mut cts) = f.cross_tangents {
        for v in cts {
            *v = m.transform_vector3(*v);
        }
    }
    if let Some(ref mut ccs) = f.cross_curvatures {
        for v in ccs {
            *v = m.transform_vector3(*v);
        }
    }
    if let Some(ref mut cjs) = f.cross_jerks {
        for v in cjs {
            *v = m.transform_vector3(*v);
        }
    }
    if let Some(ref mut ns) = f.surface_normals {
        for n in ns {
            *n = m.transform_vector3(*n).normalize_or(Vec3::Z);
        }
    }
}

fn sketch_target_suffix(target: SketchCurveTarget) -> String {
    match target {
        SketchCurveTarget::Segment(id) => format!("Curve #{id}"),
        SketchCurveTarget::SplitPiece {
            split_id,
            piece_idx,
        } => format!("Split #{split_id}.{}", piece_idx + 1),
        SketchCurveTarget::Chain(id) => format!("Chain #{id}"),
        SketchCurveTarget::Trim(id) => format!("Trim #{id}"),
        SketchCurveTarget::Blend(id) => format!("Blend #{id}"),
        SketchCurveTarget::SpanPiece {
            host_id, piece_idx, ..
        } => format!("Span #{host_id}.{}", piece_idx + 1),
        SketchCurveTarget::SegmentEdge { seg_id, edge_idx } => {
            format!("Edge #{seg_id}.{}", edge_idx + 1)
        }
        SketchCurveTarget::ChainEdge { chain_id, edge_idx } => {
            format!("Chain #{chain_id}.{}", edge_idx + 1)
        }
        SketchCurveTarget::SplitSubEdge {
            split_id,
            piece_idx,
            edge_idx,
        } => format!("Split #{split_id}.{}.{}", piece_idx + 1, edge_idx + 1),
        SketchCurveTarget::SpanSubEdge {
            host_id,
            piece_idx,
            edge_idx,
            ..
        } => format!("Span #{host_id}.{}.{}", piece_idx + 1, edge_idx + 1),
    }
}

/// Intelligent screen-space picker for sketch curves (split-part & single-polyline sub-edge sensitive,
/// ignores hidden & dotted construction items) AND ALL visible surface edges (including every trim edge
/// of a SuperSurface or Split half, with pick priority over coincident underlying sketch curves!).
fn pick_visible_surface_edge(
    cursor_px: Pos2,
    cam: &Camera,
    cam_gtf: &GlobalTransform,
    lookup: &SceneEdgeLookup,
    surface_only: bool,
    split_polylines: bool,
) -> Option<(SurfaceEdgeSource, Vec<Vec3>, String)> {
    let mut best_dist = 14.0_f32;
    let mut best: Option<(SurfaceEdgeSource, Vec<Vec3>, String)> = None;

    // 1. Visible, non-construction sketch curves, split sub-pieces, and individual polyline/polygon edges
    if !surface_only {
        for (&order, (name, sk, tf, visible)) in &lookup.sketches {
            if !visible {
                continue;
            }
            let fallback_n = sk.support.frame().map(|(_, _, _, n)| n).unwrap_or(Vec3::Z);
            let entries = sk.evaluated_segments_with_options(fallback_n, 0.01, false);
            let mut target_totals: HashMap<SketchCurveTarget, usize> = HashMap::new();
            for entry in &entries {
                if !entry.is_construction && entry.polyline.len() >= 2 {
                    *target_totals
                        .entry(SketchCurveTarget::from_handle(entry.target))
                        .or_insert(0) += 1;
                }
            }
            let mut target_seen: HashMap<SketchCurveTarget, usize> = HashMap::new();
            let m = tf.to_matrix();
            for entry in entries {
                if entry.is_construction || entry.polyline.len() < 2 {
                    continue;
                }
                let base_target = SketchCurveTarget::from_handle(entry.target);
                let piece_idx = *target_seen.entry(base_target).or_insert(0);
                target_seen.insert(base_target, piece_idx + 1);
                let total_for_target = target_totals.get(&base_target).copied().unwrap_or(1);

                let is_explicit_poly = matches!(
                    entry.kind,
                    CurvePrimitiveKind::Polyline | CurvePrimitiveKind::Line
                );
                let subedges = if split_polylines
                    && entry.polyline.len() >= 3
                    && matches!(
                        entry.target,
                        crate::cad_sketch::HandleTarget::Segment(_)
                            | crate::cad_sketch::HandleTarget::Chain(_)
                            | crate::cad_sketch::HandleTarget::SplitPiece { .. }
                    ) {
                    extract_polyline_subedges(&entry.polyline, is_explicit_poly)
                } else {
                    Vec::new()
                };

                if subedges.len() >= 2 {
                    for (edge_idx, [la, lb]) in subedges.into_iter().enumerate() {
                        let world_seg = vec![m.transform_point3(la), m.transform_point3(lb)];
                        let d = min_screen_dist_polyline(cursor_px, cam, cam_gtf, &world_seg);
                        if d < best_dist {
                            best_dist = d;
                            let target = match entry.target {
                                crate::cad_sketch::HandleTarget::Segment(id) => {
                                    if total_for_target > 1 {
                                        SketchCurveTarget::SpanSubEdge {
                                            host_id: id,
                                            is_chain: false,
                                            piece_idx,
                                            edge_idx,
                                        }
                                    } else {
                                        SketchCurveTarget::SegmentEdge {
                                            seg_id: id,
                                            edge_idx,
                                        }
                                    }
                                }
                                crate::cad_sketch::HandleTarget::Chain(id) => {
                                    if total_for_target > 1 {
                                        SketchCurveTarget::SpanSubEdge {
                                            host_id: id,
                                            is_chain: true,
                                            piece_idx,
                                            edge_idx,
                                        }
                                    } else {
                                        SketchCurveTarget::ChainEdge {
                                            chain_id: id,
                                            edge_idx,
                                        }
                                    }
                                }
                                crate::cad_sketch::HandleTarget::SplitPiece {
                                    split_id,
                                    piece_idx: sp_piece,
                                } => SketchCurveTarget::SplitSubEdge {
                                    split_id,
                                    piece_idx: sp_piece,
                                    edge_idx,
                                },
                                other => SketchCurveTarget::from_handle(other),
                            };
                            let suffix = sketch_target_suffix(target);
                            best = Some((
                                SurfaceEdgeSource::SketchCurve {
                                    sketch_order: order,
                                    target,
                                },
                                world_seg,
                                format!("{name} · {suffix}"),
                            ));
                        }
                    }
                    continue;
                }

                let world_poly: Vec<Vec3> = entry
                    .polyline
                    .iter()
                    .map(|&p| m.transform_point3(p))
                    .collect();
                let d = min_screen_dist_polyline(cursor_px, cam, cam_gtf, &world_poly);
                if d < best_dist {
                    best_dist = d;
                    let target = if total_for_target > 1 {
                        match entry.target {
                            crate::cad_sketch::HandleTarget::Segment(id) => {
                                SketchCurveTarget::SpanPiece {
                                    host_id: id,
                                    is_chain: false,
                                    piece_idx,
                                }
                            }
                            crate::cad_sketch::HandleTarget::Chain(id) => {
                                SketchCurveTarget::SpanPiece {
                                    host_id: id,
                                    is_chain: true,
                                    piece_idx,
                                }
                            }
                            other => SketchCurveTarget::from_handle(other),
                        }
                    } else {
                        SketchCurveTarget::from_handle(entry.target)
                    };
                    let suffix = sketch_target_suffix(target);
                    best = Some((
                        SurfaceEdgeSource::SketchCurve {
                            sketch_order: order,
                            target,
                        },
                        world_poly,
                        format!("{name} · {suffix}"),
                    ));
                }
            }
        }
    }

    // 2. Visible surface edges (ALL 0..N trim edges of SuperSurfaces / Split halves + 4-sided boundaries)
    //    Give coincident surface edges a gentle 1.5 px priority bonus over overlapping sketch curves
    //    without stealing clicks from nearby split curves.
    let mut best_surf_dist = best_dist + 1.5;
    for (&order, (name, surf, tf, visible)) in &lookup.surfaces {
        if !visible {
            continue;
        }
        let m = tf.to_matrix();
        let is_trimmed = surf.is_trimmed_variational();
        let edge_count = surf.boundary_edge_count();
        for edge_idx in 0..edge_count {
            let f = surf.sample_edge_with_frame(edge_idx, 24);
            let world_poly: Vec<Vec3> = f.points.into_iter().map(|p| m.transform_point3(p)).collect();
            if world_poly.len() < 2 {
                continue;
            }
            let d = min_screen_dist_polyline(cursor_px, cam, cam_gtf, &world_poly);
            if d < 14.0 && d < best_surf_dist {
                best_surf_dist = d;
                let src = if is_trimmed {
                    SurfaceEdgeSource::SurfaceTrimEdge {
                        surface_order: order,
                        edge_index: edge_idx,
                    }
                } else {
                    let side = SurfaceBoundarySide::ALL
                        .get(edge_idx)
                        .copied()
                        .unwrap_or(SurfaceBoundarySide::V0);
                    SurfaceEdgeSource::SurfaceBoundary {
                        surface_order: order,
                        side,
                    }
                };
                best = Some((src, world_poly, format!("{name} · {}", surf.edge_label(edge_idx))));
            }
        }
    }

    best
}

fn pick_visible_sketch_point(
    cursor_px: Pos2,
    cam: &Camera,
    cam_gtf: &GlobalTransform,
    lookup: &SceneEdgeLookup,
) -> Option<GuidePointRef> {
    let mut best_d = 14.0_f32;
    let mut best = None;
    for (&order, (_, sk, tf, visible)) in &lookup.sketches {
        if !visible {
            continue;
        }
        let m = tf.to_matrix();
        for (idx, &raw) in sk.points.iter().enumerate() {
            let wp = m.transform_point3(Vec3::from_array(raw));
            if let Some(sp) = project_world_to_screen(cam, cam_gtf, wp) {
                let d = sp.distance(cursor_px);
                if d < best_d {
                    best_d = d;
                    best = Some(GuidePointRef {
                        sketch_order: Some(order),
                        point_idx: Some(idx),
                        position: wp.to_array(),
                        weight: 1.0,
                    });
                }
            }
        }
    }
    best
}

fn min_screen_dist_polyline(
    cursor: Pos2,
    cam: &Camera,
    cam_gtf: &GlobalTransform,
    poly: &[Vec3],
) -> f32 {
    let mut best = f32::INFINITY;
    let mut prev: Option<Pos2> = None;
    for &p in poly {
        let cur = project_world_to_screen(cam, cam_gtf, p);
        if let (Some(a), Some(b)) = (prev, cur) {
            let d = point_to_segment_2d(cursor, a, b);
            if d < best {
                best = d;
            }
        }
        prev = cur;
    }
    best
}

fn point_to_segment_2d(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    let ab = b - a;
    let len2 = ab.length_sq();
    if len2 < 1e-6 {
        return p.distance(a);
    }
    let t = ((p - a).dot(ab) / len2).clamp(0.0, 1.0);
    p.distance(a + ab * t)
}

fn hash_sketch_quick(sk: &SketchData, tf: &Transform) -> u64 {
    let mut h: u64 = 14695981039346656037;
    let mut mix = |v: u64| {
        h ^= v;
        h = h.wrapping_mul(1099511628211);
    };
    for v in tf.translation.to_array() {
        mix(v.to_bits() as u64);
    }
    for v in tf.rotation.to_array() {
        mix(v.to_bits() as u64);
    }
    for v in tf.scale.to_array() {
        mix(v.to_bits() as u64);
    }
    if let Some((o, u, v, n)) = sk.support.frame() {
        for vec in [o, u, v, n] {
            for c in vec.to_array() {
                mix(c.to_bits() as u64);
            }
        }
    }
    mix(sk.points.len() as u64);
    for p in &sk.points {
        mix(p[0].to_bits() as u64);
        mix(p[1].to_bits() as u64);
        mix(p[2].to_bits() as u64);
    }
    mix(sk.segments.len() as u64);
    for s in &sk.segments {
        mix(s.id);
        mix(s.point_indices.len() as u64);
        mix(s.closed as u64);
        mix(s.is_construction as u64);
    }
    mix(sk.splits.len() as u64);
    mix(sk.trims.len() as u64);
    mix(sk.blends.len() as u64);
    h
}

// ============================================================================
// 5. MAIN BEVY SURFACE WORKBENCH SYSTEMS & PLUGIN
// ============================================================================

pub struct ShredderSurfacePlugin;

impl Plugin for ShredderSurfacePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<SurfaceWorkbenchState>()
            .init_resource::<StepExportDialogChannel>()
            .add_systems(
                Update,
                (
                    process_surface_actions_system,
                    surface_viewport_interaction_system,
                    sync_parametric_surfaces_and_mirrors_system,
                    sync_surface_preview_mesh_system,
                    poll_step_export_dialog_system,
                    draw_surface_workbench_gizmos_system,
                )
                    .chain(),
            );
    }
}

fn build_scene_edge_lookup<F1: bevy::ecs::query::QueryFilter, F2: bevy::ecs::query::QueryFilter>(
    sketches: &Query<(Entity, &CadSceneObject, &Transform, &SketchData), F1>,
    surfaces: &Query<(Entity, &CadSceneObject, &Transform, &CadSurfaceData), F2>,
) -> SceneEdgeLookup {
    let mut sk_map = HashMap::new();
    for (_, obj, tf, sk) in sketches.iter() {
        sk_map.insert(
            obj.created_order,
            (obj.name.clone(), sk.clone(), *tf, obj.visible),
        );
    }
    let mut surf_map = HashMap::new();
    for (_, obj, tf, sd) in surfaces.iter() {
        surf_map.insert(
            obj.created_order,
            (obj.name.clone(), sd.clone(), *tf, obj.visible),
        );
    }
    SceneEdgeLookup {
        sketches: sk_map,
        surfaces: surf_map,
    }
}

fn active_recipe_from_workbench(wb: &SurfaceWorkbenchState) -> Option<SurfaceRecipe> {
    match wb.tool {
        SurfaceToolKind::Blend if wb.picked_edges.len() >= 2 => Some(SurfaceRecipe::Blend {
            edge_a: wb.picked_edges[0].clone(),
            edge_b: wb.picked_edges[1].clone(),
            align: wb.align,
            tension: wb.tension,
            bulge: wb.bulge,
        }),
        SurfaceToolKind::SuperSurface if !wb.picked_edges.is_empty() => {
            Some(SurfaceRecipe::SuperSurface {
                edges: wb.picked_edges.clone(),
                guide_rails: wb.picked_guide_rails.iter().map(|(s, _, _)| s.clone()).collect(),
                guide_rail_influences: wb.picked_guide_rails.iter().map(|(_, _, inf)| *inf).collect(),
                guide_points: wb.picked_guide_points.clone(),
                align: wb.align,
                fairness: wb.fairness,
                flatness: wb.flatness,
            })
        }
        SurfaceToolKind::Fill if !wb.picked_edges.is_empty() => {
            Some(SurfaceRecipe::Fill {
                edges: wb.picked_edges.clone(),
                guide_rails: wb.picked_guide_rails.iter().map(|(s, _, _)| s.clone()).collect(),
                guide_rail_influences: wb.picked_guide_rails.iter().map(|(_, _, inf)| *inf).collect(),
                guide_points: wb.picked_guide_points.clone(),
                degree: wb.fill_degree,
                nb_pts_on_cur: wb.fill_nb_pts_on_cur,
                nb_iter: wb.fill_nb_iter,
                anisotropy: wb.fill_anisotropy,
                align: wb.align,
            })
        }
        SurfaceToolKind::BezierPatch => Some(SurfaceRecipe::BezierPatch {
            edges: if wb.bezier_attach_edges {
                wb.picked_edges.iter().take(4).cloned().collect()
            } else {
                Vec::new()
            },
            attach_boundary_edges: wb.bezier_attach_edges,
            degree_u: wb.bezier_deg_u,
            degree_v: wb.bezier_deg_v,
            crown: wb.bezier_crown,
            width: wb.bezier_width,
            depth: wb.bezier_depth,
            eval_u: wb.bezier_eval_u,
            eval_v: wb.bezier_eval_v,
            show_control_cage: wb.bezier_show_cage,
            show_de_casteljau: wb.bezier_show_de_casteljau,
            vertex_creases: Vec::new(),
            edge_creases: Vec::new(),
            custom_surface: None,
        }),
        SurfaceToolKind::Stretch if (1..=4).contains(&wb.picked_edges.len()) => {
            Some(SurfaceRecipe::Stretch {
                edges: wb.picked_edges.iter().take(4).cloned().collect(),
                fill_style: wb.stretch_style,
                align: wb.align,
            })
        }
        SurfaceToolKind::MultisectionLoft if wb.picked_edges.len() >= 2 => {
            Some(SurfaceRecipe::MultisectionLoft {
                sections: wb.picked_edges.clone(),
                guide_rails: wb.picked_guide_rails.iter().map(|(s, _, _)| s.clone()).collect(),
                guide_rail_influences: wb.picked_guide_rails.iter().map(|(_, _, inf)| *inf).collect(),
                guide_points: wb.picked_guide_points.clone(),
                closed_loft: wb.loft_closed,
                smooth_sections: wb.loft_smooth,
                align: wb.align,
            })
        }
        SurfaceToolKind::Grid
            if !wb.picked_edges.is_empty() || !wb.picked_v_edges.is_empty() =>
        {
            Some(SurfaceRecipe::Grid {
                edges: wb.picked_edges.clone(),
                v_edges: wb.picked_v_edges.clone(),
                guide_rails: wb.picked_guide_rails.iter().map(|(s, _, _)| s.clone()).collect(),
                guide_rail_influences: wb.picked_guide_rails.iter().map(|(_, _, inf)| *inf).collect(),
                guide_points: wb.picked_guide_points.clone(),
                align: wb.align,
                network_mode: wb.gordon_network_mode,
                loft_style: wb.gordon_loft_style,
                param_mode: wb.gordon_param_mode,
                crown: wb.gordon_crown,
                tension: wb.gordon_tension,
                fairness: wb.fairness,
            })
        }
        SurfaceToolKind::Extrude if !wb.picked_edges.is_empty() => Some(SurfaceRecipe::Extrude {
            profile: wb.picked_edges[0].clone(),
            direction: wb.extrude_direction_vec(),
            distance: wb.extrude_distance,
            draft_deg: wb.extrude_draft_deg,
            twist_deg: wb.extrude_twist_deg,
            crown: wb.extrude_crown,
        }),
        SurfaceToolKind::Revolve if !wb.picked_edges.is_empty() => Some(SurfaceRecipe::Revolve {
            profile: wb.picked_edges[0].clone(),
            axis_origin: [0.0, 0.0, 0.0],
            axis_dir: wb.revolve_axis_vec(),
            angle_deg: wb.revolve_angle_deg,
            radial_tension: wb.revolve_radial_tension,
        }),
        SurfaceToolKind::Sweep if wb.picked_edges.len() >= 2 => Some(SurfaceRecipe::Sweep {
            profile: wb.picked_edges[0].clone(),
            path: wb.picked_edges[1].clone(),
            scale_end: wb.sweep_scale_end,
            twist_deg: wb.sweep_twist_deg,
        }),
        _ => None,
    }
}

#[derive(bevy::ecs::system::SystemParam)]
struct SurfaceActionAssets<'w> {
    seq: ResMut<'w, CadObjectSequence>,
    meshes: ResMut<'w, Assets<Mesh>>,
    std_materials: ResMut<'w, Assets<StandardMaterial>>,
    cad_materials: ResMut<'w, Assets<CadSurfaceMaterial>>,
    shared: Res<'w, CadSharedPrimitives>,
    hdri: Option<Res<'w, GlobalHdriState>>,
    step_channel: ResMut<'w, StepExportDialogChannel>,
    display: ResMut<'w, ViewportDisplayState>,
    cache_reset: ResMut<'w, OverlaySyncCacheReset>,
}

/// Captures a complete `SceneSnapshot` (including all NURBS surfaces, sketches, datum planes,
/// and solid meshes) from `process_surface_actions_system`'s unified query so `Ctrl+Z` / `Ctrl+Y`
/// works seamlessly across every surfacing operation.
#[allow(clippy::type_complexity)]
fn capture_snapshot_from_all_objs(
    q: &Query<(
        Entity,
        &mut CadSceneObject,
        &Transform,
        Option<&mut SketchData>,
        Option<&mut CadSurfaceData>,
        Option<&Mesh3d>,
        Option<&mut CadTopology>,
        Option<&DatumPlaneData>,
    )>,
    tool: &CadToolState,
) -> SceneSnapshot {
    let mut rows: Vec<(u64, CapturedObject)> = q
        .iter()
        .map(|(_, obj, tf, sk, sd, _, topo, pl)| {
            let payload = if let Some(p) = pl {
                CapturedPayload::Plane(p.clone())
            } else if let Some(s) = sk {
                CapturedPayload::Sketch(s.clone())
            } else if let Some(sf) = sd {
                CapturedPayload::NurbsSurface(sf.clone())
            } else {
                CapturedPayload::Mesh(Arc::new(
                    topo.and_then(|t| t.source_mesh.clone())
                        .unwrap_or_else(crate::cad_sketch::build_empty_sketch_mesh),
                ))
            };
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
        .and_then(|e| q.get(e).ok().map(|(_, obj, _, _, _, _, _, _)| obj.created_order));
    SceneSnapshot {
        objects: rows.into_iter().map(|(_, c)| c).collect(),
        mode: tool.mode,
        sketch_draft: tool.sketch_draft.clone(),
        plane_draft: tool.plane_draft.clone(),
        editing_created_order,
        ..Default::default()
    }
}

/// Processes all queued `SurfaceAction` commands (toolbar buttons, inspector buttons, Gn badges,
/// context-menu Mirror / Make Editable, Split, Stitch, and STEP export).
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn process_surface_actions_system(
    mut commands: Commands,
    mut wb: ResMut<SurfaceWorkbenchState>,
    mut tool: ResMut<CadToolState>,
    mut history: ResMut<SceneHistory>,
    action_assets: SurfaceActionAssets,
    mut redraw: MessageWriter<RequestRedraw>,
    mut all_objs: Query<(
        Entity,
        &mut CadSceneObject,
        &Transform,
        Option<&mut SketchData>,
        Option<&mut CadSurfaceData>,
        Option<&Mesh3d>,
        Option<&mut CadTopology>,
        Option<&DatumPlaneData>,
    )>,
) {
    // Synchronize with Undo / Redo / History Tree restores immediately!
    if history.generation != wb.last_history_generation {
        wb.last_history_generation = history.generation;
        wb.freedom_edit = None;
        wb.editing_surface_entity = None;
        wb.loop_cut = None;
        wb.gap_dialog = None;
        wb.datum_curve_on_surf = DatumCurveOnSurfaceSession::default();
        wb.preview_dirty = true;
        wb.last_sketch_hashes.clear();
        wb.last_surface_revisions.clear();
        redraw.write(RequestRedraw);
    }

    if wb.pending_actions.is_empty() {
        return;
    }
    let SurfaceActionAssets {
        mut seq,
        mut meshes,
        mut std_materials,
        mut cad_materials,
        shared,
        hdri,
        mut step_channel,
        mut display,
        mut cache_reset,
    } = action_assets;

    let actions: Vec<SurfaceAction> = wb.pending_actions.drain(..).collect();
    let env_tex = hdri
        .as_ref()
        .map(|h| h.env_texture.clone())
        .unwrap_or_default();

    // Build quick lookup snapshot with an independent borrow lifetime per call
    fn build_lookup_from_all(
        q: &Query<(
            Entity,
            &mut CadSceneObject,
            &Transform,
            Option<&mut SketchData>,
            Option<&mut CadSurfaceData>,
            Option<&Mesh3d>,
            Option<&mut CadTopology>,
            Option<&DatumPlaneData>,
        )>,
    ) -> SceneEdgeLookup {
        let mut sketches = HashMap::new();
        let mut surfaces = HashMap::new();
        for (_, obj, tf, sk, sd, _, _, _) in q.iter() {
            if let Some(s) = sk {
                sketches.insert(obj.created_order, (obj.name.clone(), s.clone(), *tf, obj.visible));
            }
            if let Some(d) = sd {
                surfaces.insert(obj.created_order, (obj.name.clone(), d.clone(), *tf, obj.visible));
            }
        }
        SceneEdgeLookup { sketches, surfaces }
    }

    for action in actions {
        match action {
            SurfaceAction::SetTool(new_tool) => {
                // Switching away from Freedom NURBS / Freedom Bézier commits any open CV edit session gracefully
                if !matches!(
                    new_tool,
                    SurfaceToolKind::FreedomNurbs | SurfaceToolKind::BezierPatch
                ) && wb.freedom_edit.is_some()
                {
                    wb.freedom_edit = None;
                    wb.loop_cut = None;
                }
                if new_tool != SurfaceToolKind::Select {
                    wb.editing_surface_entity = None;
                }
                wb.clear_active_draft();
                wb.tool = new_tool;
                wb.preview_dirty = true;
                redraw.write(RequestRedraw);
            }
            SurfaceAction::OpenSurfaceEditor(ent) => {
                if let Ok((_, mut obj, _, _, Some(_), _, _, _)) = all_objs.get_mut(ent) {
                    obj.selected = true;
                }
                for (e, mut o, _, _, _, _, _, _) in all_objs.iter_mut() {
                    if e != ent {
                        o.selected = false;
                    }
                }
                wb.clear_active_draft();
                wb.freedom_edit = None;
                wb.tool = SurfaceToolKind::Select;
                wb.editing_surface_entity = Some(ent);
                redraw.write(RequestRedraw);
            }
            SurfaceAction::CloseSurfaceEditor => {
                wb.editing_surface_entity = None;
                wb.freedom_edit = None;
                wb.loop_cut = None;
                wb.tool = SurfaceToolKind::Select;
                redraw.write(RequestRedraw);
            }
            SurfaceAction::SetDatumCurveSurface(surf_opt) => {
                wb.datum_curve_on_surf.target_surface = surf_opt;
                wb.datum_curve_on_surf.target_surface_name = surf_opt
                    .and_then(|e| all_objs.get(e).ok().map(|(_, o, _, _, _, _, _, _)| o.name.clone()))
                    .unwrap_or_default();
                recompute_datum_curve_preview_all(&mut wb.datum_curve_on_surf, &all_objs);
                redraw.write(RequestRedraw);
            }
            SurfaceAction::SetDatumCurvePlane(plane_opt) => {
                wb.datum_curve_on_surf.target_plane = plane_opt;
                wb.datum_curve_on_surf.target_plane_name = plane_opt
                    .and_then(|e| all_objs.get(e).ok().map(|(_, o, _, _, _, _, _, _)| o.name.clone()))
                    .unwrap_or_default();
                recompute_datum_curve_preview_all(&mut wb.datum_curve_on_surf, &all_objs);
                redraw.write(RequestRedraw);
            }
            SurfaceAction::CancelActiveTool => {
                if wb.freedom_edit.is_some() {
                    wb.pending_actions.push(SurfaceAction::CancelFreedomEdit);
                } else {
                    wb.clear_active_draft();
                    wb.tool = SurfaceToolKind::Select;
                }
                redraw.write(RequestRedraw);
            }
            SurfaceAction::CancelGapDialog => {
                wb.gap_dialog = None;
                redraw.write(RequestRedraw);
            }
            SurfaceAction::ConfirmGapConsiderConnected => {
                wb.gap_dialog = None;
                wb.assume_connected_gaps = true;
                wb.preview_dirty = true;
                wb.pending_actions.push(SurfaceAction::ConfirmActiveTool);
                redraw.write(RequestRedraw);
            }
            SurfaceAction::CycleEdgeContinuity {
                edge_index,
                selected_entity,
            } => {
                if let Some(ent) = selected_entity {
                    let snap = capture_snapshot_from_all_objs(&all_objs, &tool);
                    history.push_undo_labeled(snap, "Surface Edge Continuity");
                    if let Ok((_, _, _, _, Some(mut sd), Some(mesh3d), Some(mut topo), _)) =
                        all_objs.get_mut(ent)
                    {
                        match &mut sd.recipe {
                            SurfaceRecipe::Blend { edge_a, edge_b, .. } => {
                                if edge_index == 0 {
                                    edge_a.continuity = edge_a.continuity.next();
                                } else if edge_index == 1 {
                                    edge_b.continuity = edge_b.continuity.next();
                                }
                            }
                            SurfaceRecipe::SuperSurface { edges, .. }
                            | SurfaceRecipe::Fill { edges, .. }
                            | SurfaceRecipe::Grid { edges, .. }
                            | SurfaceRecipe::MultisectionLoft { sections: edges, .. } => {
                                if let Some(eb) = edges.get_mut(edge_index) {
                                    eb.continuity = eb.continuity.next();
                                }
                            }
                            _ => {}
                        }
                        let _ = (mesh3d, &mut topo);
                        sd.revision = sd.revision.wrapping_add(1);
                    }
                    wb.pending_actions.push(SurfaceAction::ApplyRebuildSelected(ent));
                } else if let Some(eb) = wb.picked_edges.get_mut(edge_index) {
                    eb.continuity = eb.continuity.next();
                    wb.preview_dirty = true;
                }
                redraw.write(RequestRedraw);
            }
            SurfaceAction::SetEdgeContinuity {
                edge_index,
                continuity,
                selected_entity,
            } => {
                if let Some(ent) = selected_entity {
                    let snap = capture_snapshot_from_all_objs(&all_objs, &tool);
                    history.push_undo_labeled(snap, "Set Edge Continuity");
                    if let Ok((_, _, _, _, Some(mut sd), _, _, _)) = all_objs.get_mut(ent) {
                        match &mut sd.recipe {
                            SurfaceRecipe::Blend { edge_a, edge_b, .. } => {
                                if edge_index == 0 {
                                    edge_a.continuity = continuity;
                                } else if edge_index == 1 {
                                    edge_b.continuity = continuity;
                                }
                            }
                            SurfaceRecipe::SuperSurface { edges, .. }
                            | SurfaceRecipe::Fill { edges, .. }
                            | SurfaceRecipe::Grid { edges, .. }
                            | SurfaceRecipe::MultisectionLoft { sections: edges, .. } => {
                                if let Some(eb) = edges.get_mut(edge_index) {
                                    eb.continuity = continuity;
                                }
                            }
                            _ => {}
                        }
                        sd.revision = sd.revision.wrapping_add(1);
                    }
                    wb.pending_actions.push(SurfaceAction::ApplyRebuildSelected(ent));
                } else if let Some(eb) = wb.picked_edges.get_mut(edge_index) {
                    eb.continuity = continuity;
                    wb.preview_dirty = true;
                }
                redraw.write(RequestRedraw);
            }
            SurfaceAction::FlipEdgeTangentSign {
                edge_index,
                selected_entity,
            } => {
                if let Some(ent) = selected_entity {
                    let snap = capture_snapshot_from_all_objs(&all_objs, &tool);
                    history.push_undo_labeled(snap, "Flip Surface Tangent");
                    if let Ok((_, _, _, _, Some(mut sd), _, _, _)) = all_objs.get_mut(ent) {
                        match &mut sd.recipe {
                            SurfaceRecipe::Blend { edge_a, edge_b, .. } => {
                                if edge_index == 0 {
                                    edge_a.tangent_sign =
                                        if edge_a.tangent_sign < 0.0 { 1.0 } else { -1.0 };
                                } else if edge_index == 1 {
                                    edge_b.tangent_sign =
                                        if edge_b.tangent_sign < 0.0 { 1.0 } else { -1.0 };
                                }
                            }
                            SurfaceRecipe::SuperSurface { edges, .. }
                            | SurfaceRecipe::Fill { edges, .. }
                            | SurfaceRecipe::Grid { edges, .. }
                            | SurfaceRecipe::MultisectionLoft { sections: edges, .. } => {
                                if let Some(eb) = edges.get_mut(edge_index) {
                                    eb.tangent_sign =
                                        if eb.tangent_sign < 0.0 { 1.0 } else { -1.0 };
                                }
                            }
                            _ => {}
                        }
                        sd.revision = sd.revision.wrapping_add(1);
                    }
                    wb.pending_actions.push(SurfaceAction::ApplyRebuildSelected(ent));
                } else if let Some(eb) = wb.picked_edges.get_mut(edge_index) {
                    eb.tangent_sign = if eb.tangent_sign < 0.0 { 1.0 } else { -1.0 };
                    wb.preview_dirty = true;
                }
                redraw.write(RequestRedraw);
            }
            SurfaceAction::FlipEdge(idx) => {
                if let Some(eb) = wb.picked_edges.get_mut(idx) {
                    eb.flip = !eb.flip;
                    wb.preview_dirty = true;
                    redraw.write(RequestRedraw);
                }
            }
            SurfaceAction::RemoveEdge(idx) => {
                if idx < wb.picked_edges.len() {
                    wb.picked_edges.remove(idx);
                    wb.preview_dirty = true;
                    redraw.write(RequestRedraw);
                }
            }
            SurfaceAction::FlipVCurve(idx) => {
                if let Some(eb) = wb.picked_v_edges.get_mut(idx) {
                    eb.flip = !eb.flip;
                    wb.preview_dirty = true;
                    redraw.write(RequestRedraw);
                }
            }
            SurfaceAction::RemoveVCurve(idx) => {
                if idx < wb.picked_v_edges.len() {
                    wb.picked_v_edges.remove(idx);
                    wb.preview_dirty = true;
                    redraw.write(RequestRedraw);
                }
            }
            SurfaceAction::AutoChainSketchLoop => {
                let seed_sk_opt = wb.picked_edges.last().and_then(|eb| match eb.source {
                    SurfaceEdgeSource::SketchCurve { sketch_order, .. } => Some((sketch_order, eb.source.clone())),
                    _ => None,
                });
                if let Some((sk_order, _)) = seed_sk_opt {
                    let lookup = build_lookup_from_all(&all_objs);
                    if let Some((sk_name, sk, tf, visible)) = lookup.sketches.get(&sk_order)
                        && *visible
                    {
                        let fallback_n = sk.support.frame().map(|(_, _, _, n)| n).unwrap_or(Vec3::Z);
                        let entries = sk.evaluated_segments_with_options(fallback_n, 0.008, false);
                        let mut totals: HashMap<SketchCurveTarget, usize> = HashMap::new();
                        for e in &entries {
                            if !e.is_construction && e.polyline.len() >= 2 {
                                *totals
                                    .entry(SketchCurveTarget::from_handle(e.target))
                                    .or_insert(0) += 1;
                            }
                        }
                        let mut seen: HashMap<SketchCurveTarget, usize> = HashMap::new();
                        let m = tf.to_matrix();
                        let mut candidates: Vec<(SurfaceEdgeSource, String, Vec<Vec3>)> = Vec::new();
                        for e in entries {
                            if e.is_construction || e.polyline.len() < 2 {
                                continue;
                            }
                            let base_tgt = SketchCurveTarget::from_handle(e.target);
                            let piece_idx = *seen.entry(base_tgt).or_insert(0);
                            seen.insert(base_tgt, piece_idx + 1);
                            let total = totals.get(&base_tgt).copied().unwrap_or(1);

                            let is_explicit = matches!(
                                e.kind,
                                CurvePrimitiveKind::Polyline | CurvePrimitiveKind::Line
                            );
                            let prefer_subedges = matches!(
                                wb.tool,
                                SurfaceToolKind::Blend
                                    | SurfaceToolKind::SuperSurface
                                    | SurfaceToolKind::Fill
                                    | SurfaceToolKind::Grid
                                    | SurfaceToolKind::Stretch
                                    | SurfaceToolKind::BezierPatch
                            );
                            let sub = if prefer_subedges
                                && e.polyline.len() >= 3
                                && matches!(
                                    e.target,
                                    crate::cad_sketch::HandleTarget::Segment(_)
                                        | crate::cad_sketch::HandleTarget::Chain(_)
                                        | crate::cad_sketch::HandleTarget::SplitPiece { .. }
                                ) {
                                extract_polyline_subedges(&e.polyline, is_explicit)
                            } else {
                                Vec::new()
                            };

                            if sub.len() >= 2 {
                                for (edge_idx, [la, lb]) in sub.into_iter().enumerate() {
                                    let tgt = match e.target {
                                        crate::cad_sketch::HandleTarget::Segment(id) => {
                                            if total > 1 {
                                                SketchCurveTarget::SpanSubEdge {
                                                    host_id: id,
                                                    is_chain: false,
                                                    piece_idx,
                                                    edge_idx,
                                                }
                                            } else {
                                                SketchCurveTarget::SegmentEdge {
                                                    seg_id: id,
                                                    edge_idx,
                                                }
                                            }
                                        }
                                        crate::cad_sketch::HandleTarget::Chain(id) => {
                                            if total > 1 {
                                                SketchCurveTarget::SpanSubEdge {
                                                    host_id: id,
                                                    is_chain: true,
                                                    piece_idx,
                                                    edge_idx,
                                                }
                                            } else {
                                                SketchCurveTarget::ChainEdge {
                                                    chain_id: id,
                                                    edge_idx,
                                                }
                                            }
                                        }
                                        crate::cad_sketch::HandleTarget::SplitPiece {
                                            split_id,
                                            piece_idx: sp_piece,
                                        } => SketchCurveTarget::SplitSubEdge {
                                            split_id,
                                            piece_idx: sp_piece,
                                            edge_idx,
                                        },
                                        o => SketchCurveTarget::from_handle(o),
                                    };
                                    let lbl = format!("{sk_name} · {}", sketch_target_suffix(tgt));
                                    let pts = vec![m.transform_point3(la), m.transform_point3(lb)];
                                    candidates.push((
                                        SurfaceEdgeSource::SketchCurve {
                                            sketch_order: sk_order,
                                            target: tgt,
                                        },
                                        lbl,
                                        pts,
                                    ));
                                }
                                continue;
                            }

                            let tgt = if total > 1 {
                                match e.target {
                                    crate::cad_sketch::HandleTarget::Segment(id) => SketchCurveTarget::SpanPiece {
                                        host_id: id,
                                        is_chain: false,
                                        piece_idx,
                                    },
                                    crate::cad_sketch::HandleTarget::Chain(id) => SketchCurveTarget::SpanPiece {
                                        host_id: id,
                                        is_chain: true,
                                        piece_idx,
                                    },
                                    o => SketchCurveTarget::from_handle(o),
                                }
                            } else {
                                SketchCurveTarget::from_handle(e.target)
                            };
                            let lbl = format!("{sk_name} · #{}", candidates.len() + 1);
                            let pts: Vec<Vec3> = e.polyline.into_iter().map(|p| m.transform_point3(p)).collect();
                            candidates.push((
                                SurfaceEdgeSource::SketchCurve {
                                    sketch_order: sk_order,
                                    target: tgt,
                                },
                                lbl,
                                pts,
                            ));
                        }
                        let tol = 0.03_f32;
                        let mut added = 0usize;
                        loop {
                            let Some(last_eb) = wb.picked_edges.last() else { break };
                            let Some(last_c) = lookup.resolve_edge(&last_eb.source, last_eb.flip) else { break };
                            let tail = last_c.end();
                            let head = lookup
                                .resolve_edge(&wb.picked_edges[0].source, wb.picked_edges[0].flip)
                                .map(|c| c.start())
                                .unwrap_or(tail);
                            if wb.picked_edges.len() >= 3 && tail.distance(head) <= tol {
                                break;
                            }
                            let mut next_pick: Option<(SurfaceEdgeSource, String, bool)> = None;
                            for (src, lbl, pts) in &candidates {
                                if wb.picked_edges.iter().any(|p| p.source == *src) {
                                    continue;
                                }
                                let s = pts[0];
                                let e = *pts.last().unwrap();
                                if tail.distance(s) <= tol {
                                    next_pick = Some((src.clone(), lbl.clone(), false));
                                    break;
                                } else if tail.distance(e) <= tol {
                                    next_pick = Some((src.clone(), lbl.clone(), true));
                                    break;
                                }
                            }
                            let Some((src, lbl, flip)) = next_pick else { break };
                            wb.picked_edges.push(SurfaceEdgeBinding {
                                source: src,
                                continuity: ContinuityOrder::G0,
                                tension: 1.0,
                                flip,
                                tangent_sign: 1.0,
                                display_label: lbl,
                            });
                            added += 1;
                            if wb.picked_edges.len() >= 24 {
                                break;
                            }
                        }
                        if added > 0 {
                            wb.preview_dirty = true;
                            tool.push_toast(
                                format!("Auto-chained {added} touching curve(s) in {sk_name}"),
                                ShredderAccent::Green,
                            );
                        } else {
                            tool.push_toast(
                                "No additional touching open edges found in sketch",
                                ShredderAccent::Blue,
                            );
                        }
                    }
                }
                redraw.write(RequestRedraw);
            }
            SurfaceAction::RemoveGuideRail(idx) => {
                if idx < wb.picked_guide_rails.len() {
                    wb.picked_guide_rails.remove(idx);
                    wb.preview_dirty = true;
                    redraw.write(RequestRedraw);
                }
            }
            SurfaceAction::SetGuideRailInfluence { index, influence } => {
                if let Some((_, _, inf)) = wb.picked_guide_rails.get_mut(index) {
                    let clamped = influence.clamp(0.0, 1.0);
                    if (*inf - clamped).abs() > 1e-4 {
                        *inf = clamped;
                        wb.preview_dirty = true;
                        redraw.write(RequestRedraw);
                    }
                }
            }
            SurfaceAction::RemoveGuidePoint(idx) => {
                if idx < wb.picked_guide_points.len() {
                    wb.picked_guide_points.remove(idx);
                    wb.preview_dirty = true;
                    redraw.write(RequestRedraw);
                }
            }
            SurfaceAction::SpawnFreedomPatch => {
                let snap = capture_snapshot_from_all_objs(&all_objs, &tool);
                history.push_undo_labeled(snap, "Create Freedom NURBS");
                let existing_names: Vec<String> =
                    all_objs.iter().map(|(_, o, _, _, _, _, _, _)| o.name.clone()).collect();
                let name = make_unique_copy_name("Freedom NURBS", &existing_names);
                for (_, mut o, _, _, _, _, _, _) in all_objs.iter_mut() {
                    o.selected = false;
                }
                let mut scene_obj = CadSceneObject::new(name, CadObjectKind::Surface, seq.next());
                scene_obj.selected = true;
                let init_nurbs = NurbsSurface::default_patch(2.4, 2.4);
                let sd = CadSurfaceData::new(
                    init_nurbs.clone(),
                    SurfaceRecipe::FreedomNurbs {
                        boundary_lock: false,
                        tangent_ring_lock: false,
                        vertex_creases: Vec::new(),
                        edge_creases: Vec::new(),
                    },
                );
                let ent = spawn_nurbs_surface_entity(
                    &mut commands,
                    &mut meshes,
                    &mut std_materials,
                    &mut cad_materials,
                    &shared,
                    scene_obj,
                    sd,
                    Transform::IDENTITY,
                    env_tex.clone(),
                );
                wb.tool = SurfaceToolKind::FreedomNurbs;
                wb.editing_surface_entity = Some(ent);
                wb.freedom_edit = Some(FreedomEditSession::new(ent, init_nurbs, None));
                display.show_vertices = false;
                cache_reset.0 = true;
                tool.push_toast(
                    "Created Freedom NURBS · Drag CVs/cage edges, Crease slider for Sharp/Smooth bend, G Move w/ Snapping",
                    ShredderAccent::Green,
                );
                redraw.write(RequestRedraw);
            }
            SurfaceAction::SpawnFreedomBezierPatch => {
                let snap = capture_snapshot_from_all_objs(&all_objs, &tool);
                history.push_undo_labeled(snap, "Create Freedom Bézier");
                let existing_names: Vec<String> =
                    all_objs.iter().map(|(_, o, _, _, _, _, _, _)| o.name.clone()).collect();
                let name = make_unique_copy_name("Freedom Bézier", &existing_names);
                for (_, mut o, _, _, _, _, _, _) in all_objs.iter_mut() {
                    o.selected = false;
                }
                let du = wb.bezier_deg_u.clamp(1, 7);
                let dv = wb.bezier_deg_v.clamp(1, 7);
                let bz = BezierSurface::flat_grid(
                    DVec3::ZERO,
                    DVec3::X,
                    DVec3::Y,
                    wb.bezier_width.abs().max(0.1) as f64,
                    wb.bezier_depth.abs().max(0.1) as f64,
                    du as usize,
                    dv as usize,
                    wb.bezier_crown as f64,
                );
                let init_nurbs = bezier_surface_to_cad_nurbs(&bz);
                let init_exact = Some(ExactSurfaceEval::Bezier(bz.clone()));
                let mut scene_obj = CadSceneObject::new(name, CadObjectKind::Surface, seq.next());
                scene_obj.selected = true;
                scene_obj.material_override = Some(CadMaterialKind::BronzeGold);
                let mut sd = CadSurfaceData::new_exact(
                    init_nurbs.clone(),
                    init_exact.clone(),
                    SurfaceRecipe::BezierPatch {
                        edges: Vec::new(),
                        attach_boundary_edges: false,
                        degree_u: du,
                        degree_v: dv,
                        crown: wb.bezier_crown,
                        width: wb.bezier_width,
                        depth: wb.bezier_depth,
                        eval_u: wb.bezier_eval_u,
                        eval_v: wb.bezier_eval_v,
                        show_control_cage: wb.bezier_show_cage,
                        show_de_casteljau: wb.bezier_show_de_casteljau,
                        vertex_creases: Vec::new(),
                        edge_creases: Vec::new(),
                        custom_surface: Some(bz),
                    },
                );
                sd.auto_smooth = wb.auto_smooth;
                sd.tessellation_quality = wb.tessellation_quality;
                let ent = spawn_nurbs_surface_entity(
                    &mut commands,
                    &mut meshes,
                    &mut std_materials,
                    &mut cad_materials,
                    &shared,
                    scene_obj,
                    sd,
                    Transform::IDENTITY,
                    env_tex.clone(),
                );
                wb.clear_active_draft();
                wb.tool = SurfaceToolKind::BezierPatch;
                wb.editing_surface_entity = Some(ent);
                wb.freedom_edit = Some(FreedomEditSession::new(ent, init_nurbs, init_exact));
                display.show_vertices = false;
                cache_reset.0 = true;
                tool.push_toast(
                    "Created Freedom Bézier · Adjust U/V CVs independently, drag CVs/cage edges w/ Snapping",
                    ShredderAccent::Green,
                );
                redraw.write(RequestRedraw);
            }
            SurfaceAction::BezierSetDegrees { entity, du, dv } => {
                let du = du.clamp(1, 7);
                let dv = dv.clamp(1, 7);
                wb.bezier_deg_u = du;
                wb.bezier_deg_v = dv;
                wb.preview_dirty = true;
                let target_ent = entity
                    .or_else(|| wb.freedom_edit.as_ref().map(|s| s.entity))
                    .or(wb.editing_surface_entity);
                if let Some(ent) = target_ent {
                    let cur_bz_opt = all_objs.get(ent).ok().and_then(|(_, _, _, _, sd_opt, _, _, _)| {
                        let sd = sd_opt?;
                        if !matches!(sd.recipe, SurfaceRecipe::BezierPatch { .. }) {
                            return None;
                        }
                        if let Some(ExactSurfaceEval::Bezier(ref bz)) = sd.exact_eval {
                            Some(bz.clone())
                        } else if let SurfaceRecipe::BezierPatch {
                            custom_surface: Some(ref bz),
                            ..
                        } = sd.recipe
                        {
                            Some(bz.clone())
                        } else {
                            None
                        }
                    });
                    if let Some(cur_bz) = cur_bz_opt
                        && (cur_bz.degree_u != du as usize || cur_bz.degree_v != dv as usize)
                    {
                        let snap = capture_snapshot_from_all_objs(&all_objs, &tool);
                        history.push_undo_labeled(snap, "Resize Freedom Bézier U/V CVs");
                        let new_bz = cur_bz.resize_degrees(du as usize, dv as usize);
                        let new_nurbs = bezier_surface_to_cad_nurbs(&new_bz);
                        let nu = new_nurbs.num_u();
                        let nv = new_nurbs.num_v();
                        if let Ok((_, _, _, _, Some(mut sd), Some(mesh3d), Some(mut topo), _)) =
                            all_objs.get_mut(ent)
                        {
                            sd.nurbs = new_nurbs;
                            sd.exact_eval = Some(ExactSurfaceEval::Bezier(new_bz.clone()));
                            if let SurfaceRecipe::BezierPatch {
                                ref mut degree_u,
                                ref mut degree_v,
                                ref mut custom_surface,
                                ref mut vertex_creases,
                                ref mut edge_creases,
                                ..
                            } = sd.recipe
                            {
                                *degree_u = du;
                                *degree_v = dv;
                                *custom_surface = Some(new_bz);
                                vertex_creases.retain(|&((i, j), _)| i < nu && j < nv);
                                edge_creases.retain(|&((i0, j0, i1, j1), _)| {
                                    i0 < nu && i1 < nu && j0 < nv && j1 < nv
                                });
                            }
                            sd.apply_freedom_creases();
                            sd.revision = sd.revision.wrapping_add(1);
                            rebuild_surface_entity_mesh(&sd, &mesh3d.0, &mut topo, &mut meshes);
                            cache_reset.0 = true;
                        }
                        if let Some(ref mut session) = wb.freedom_edit
                            && session.entity == ent
                        {
                            session.selected_cvs.retain(|&(i, j)| i < nu && j < nv);
                            session
                                .selected_cage_edges
                                .retain(|&(i0, j0, i1, j1)| i0 < nu && i1 < nu && j0 < nv && j1 < nv);
                        }
                    }
                }
                redraw.write(RequestRedraw);
            }
            SurfaceAction::BezierDetachEdges(entity_opt) => {
                if let Some(ent) = entity_opt {
                    let snap = capture_snapshot_from_all_objs(&all_objs, &tool);
                    history.push_undo_labeled(snap, "Detach Bézier Boundary Edges");
                    if let Ok((_, _, _, _, Some(mut sd), Some(mesh3d), Some(mut topo), _)) =
                        all_objs.get_mut(ent)
                    {
                        let bz_keep = match sd.exact_eval {
                            Some(ExactSurfaceEval::Bezier(ref bz)) => Some(bz.clone()),
                            _ => None,
                        };
                        if let SurfaceRecipe::BezierPatch {
                            ref mut edges,
                            ref mut attach_boundary_edges,
                            ref mut custom_surface,
                            ..
                        } = sd.recipe
                        {
                            edges.clear();
                            *attach_boundary_edges = false;
                            if custom_surface.is_none() {
                                *custom_surface = bz_keep;
                            }
                        }
                        sd.revision = sd.revision.wrapping_add(1);
                        rebuild_surface_entity_mesh(&sd, &mesh3d.0, &mut topo, &mut meshes);
                        cache_reset.0 = true;
                    }
                    tool.push_toast("Detached boundary edges — all U/V CVs now freeform", ShredderAccent::Green);
                } else {
                    wb.bezier_attach_edges = false;
                    wb.picked_edges.clear();
                    wb.preview_dirty = true;
                }
                redraw.write(RequestRedraw);
            }
            SurfaceAction::EnterFreedomEdit(ent) => {
                let is_bezier_patch = all_objs
                    .get(ent)
                    .ok()
                    .and_then(|(_, _, _, _, sd, _, _, _)| {
                        sd.map(|s| matches!(s.recipe, SurfaceRecipe::BezierPatch { .. }))
                    })
                    .unwrap_or(false);
                let is_parametric = all_objs
                    .get(ent)
                    .ok()
                    .and_then(|(_, _, _, _, sd, _, _, _)| sd.map(|s| s.recipe.is_parametric()))
                    .unwrap_or(false);
                if is_parametric && !is_bezier_patch {
                    // Always preserve the original parametric surface and create an editable COPY!
                    wb.pending_actions.push(SurfaceAction::MakeSurfaceEditable {
                        entity: ent,
                        lock_boundary: true,
                    });
                } else if let Ok((_, mut obj, _, _, Some(sd), _, _, _)) = all_objs.get_mut(ent) {
                    let orig_nurbs = sd.nurbs.clone();
                    let orig_exact = sd.exact_eval.clone();
                    obj.selected = true;
                    let nm = obj.name.clone();
                    wb.clear_active_draft();
                    wb.tool = if is_bezier_patch {
                        SurfaceToolKind::BezierPatch
                    } else {
                        SurfaceToolKind::FreedomNurbs
                    };
                    wb.editing_surface_entity = Some(ent);
                    wb.freedom_edit = Some(FreedomEditSession::new(ent, orig_nurbs, orig_exact));
                    tool.push_toast(
                        format!(
                            "Editing {} '{}' · Drag CVs/cage edges, G Move w/ Snapping",
                            if is_bezier_patch { "Freedom Bézier" } else { "CVs of" },
                            nm
                        ),
                        ShredderAccent::Blue,
                    );
                }
                redraw.write(RequestRedraw);
            }
            SurfaceAction::ConfirmFreedomEdit => {
                if wb.freedom_edit.take().is_some() {
                    wb.loop_cut = None;
                    wb.tool = SurfaceToolKind::Select;
                    cache_reset.0 = true;
                    tool.push_toast("Committed Freedom NURBS CV edits", ShredderAccent::Green);
                }
                redraw.write(RequestRedraw);
            }
            SurfaceAction::CancelFreedomEdit => {
                if let Some(session) = wb.freedom_edit.take() {
                    if let Ok((_, _, _, _, Some(mut sd), Some(mesh3d), Some(mut topo), _)) =
                        all_objs.get_mut(session.entity)
                    {
                        sd.nurbs = session.original_nurbs;
                        sd.exact_eval = session.original_exact.clone();
                        if let SurfaceRecipe::BezierPatch {
                            ref mut custom_surface,
                            ..
                        } = sd.recipe
                        {
                            *custom_surface = match session.original_exact {
                                Some(ExactSurfaceEval::Bezier(bz)) => Some(bz),
                                _ => None,
                            };
                        }
                        sd.revision = sd.revision.wrapping_add(1);
                        rebuild_surface_entity_mesh(&sd, &mesh3d.0, &mut topo, &mut meshes);
                    }
                    wb.loop_cut = None;
                    wb.tool = SurfaceToolKind::Select;
                    cache_reset.0 = true;
                    tool.push_toast("Cancelled Freedom NURBS CV edits", ShredderAccent::Blue);
                }
                redraw.write(RequestRedraw);
            }
            SurfaceAction::ConfirmActiveTool => {
                if wb.freedom_edit.is_some() {
                    wb.pending_actions.push(SurfaceAction::ConfirmFreedomEdit);
                    redraw.write(RequestRedraw);
                    continue;
                }
                match wb.tool {
                    SurfaceToolKind::Blend
                    | SurfaceToolKind::SuperSurface
                    | SurfaceToolKind::Fill
                    | SurfaceToolKind::BezierPatch
                    | SurfaceToolKind::Stretch
                    | SurfaceToolKind::MultisectionLoft
                    | SurfaceToolKind::Grid
                    | SurfaceToolKind::Extrude
                    | SurfaceToolKind::Revolve
                    | SurfaceToolKind::Sweep => {
                        let lookup = build_lookup_from_all(&all_objs);
                        if let Some(recipe) = active_recipe_from_workbench(&wb) {
                            // Run intelligent connectivity check on closed boundary patches (never on Loft sections!)
                            let needs_conn_check = matches!(
                                wb.tool,
                                SurfaceToolKind::Blend
                                    | SurfaceToolKind::SuperSurface
                                    | SurfaceToolKind::Fill
                                    | SurfaceToolKind::Stretch
                            ) || (wb.tool == SurfaceToolKind::Grid
                                && wb.picked_v_edges.is_empty()
                                && wb.picked_edges.len() == 4);
                            if needs_conn_check && !wb.assume_connected_gaps {
                                let mut curves = Vec::new();
                                let mut rails = Vec::new();
                                match &recipe {
                                    SurfaceRecipe::Blend { edge_a, edge_b, .. } => {
                                        if let Some(a) = lookup.resolve_edge(&edge_a.source, edge_a.flip) {
                                            curves.push(a);
                                        }
                                        if let Some(b) = lookup.resolve_edge(&edge_b.source, edge_b.flip) {
                                            curves.push(b);
                                        }
                                    }
                                    SurfaceRecipe::Stretch { edges, .. } => {
                                        for e in edges {
                                            if let Some(c) = lookup.resolve_edge(&e.source, e.flip) {
                                                curves.push(c);
                                            }
                                        }
                                    }
                                    SurfaceRecipe::SuperSurface {
                                        edges, guide_rails, ..
                                    }
                                    | SurfaceRecipe::Fill {
                                        edges, guide_rails, ..
                                    }
                                    | SurfaceRecipe::Grid {
                                        edges, guide_rails, ..
                                    } => {
                                        for e in edges {
                                            if let Some(c) = lookup.resolve_edge(&e.source, e.flip) {
                                                curves.push(c);
                                            }
                                        }
                                        for r in guide_rails {
                                            if let Some(c) = lookup.resolve_edge(r, false) {
                                                rails.push(c);
                                            }
                                        }
                                    }
                                    _ => {}
                                }
                                let req_closed = !matches!(wb.tool, SurfaceToolKind::Blend)
                                    && curves.len() >= 3;
                                match analyze_curve_connectivity(&curves, &rails, req_closed) {
                                    ConnectivityStatus::Connected => {}
                                    ConnectivityStatus::SmallGap { max_gap, gap_pairs } => {
                                        wb.gap_dialog = Some(SurfaceGapDialogState {
                                            max_gap,
                                            gap_pairs,
                                            allow_confirm_build: true,
                                        });
                                        redraw.write(RequestRedraw);
                                        continue;
                                    }
                                    ConnectivityStatus::LargeGap { message, .. } => {
                                        tool.push_toast(message, ShredderAccent::Red);
                                        redraw.write(RequestRedraw);
                                        continue;
                                    }
                                }
                            }

                            if let Some((nurbs, exact_eval)) =
                                evaluate_surface_recipe(&recipe, &lookup, wb.assume_connected_gaps)
                            {
                                let snap = capture_snapshot_from_all_objs(&all_objs, &tool);
                                let base_name = recipe.kind_label();
                                history.push_undo_labeled(snap, &format!("Create {base_name}"));
                                let existing_names: Vec<String> = all_objs
                                    .iter()
                                    .map(|(_, o, _, _, _, _, _, _)| o.name.clone())
                                    .collect();
                                let name = make_unique_copy_name(base_name, &existing_names);
                                for (_, mut o, _, _, _, _, _, _) in all_objs.iter_mut() {
                                    o.selected = false;
                                }
                                let mut scene_obj =
                                    CadSceneObject::new(name.clone(), CadObjectKind::Surface, seq.next());
                                scene_obj.selected = true;
                                if matches!(recipe, SurfaceRecipe::BezierPatch { .. }) {
                                    scene_obj.material_override = Some(CadMaterialKind::BronzeGold);
                                }
                                let mut sd = CadSurfaceData::new_exact(nurbs, exact_eval, recipe);
                                sd.auto_smooth = wb.auto_smooth;
                                sd.tessellation_quality = wb.tessellation_quality;
                                spawn_nurbs_surface_entity(
                                    &mut commands,
                                    &mut meshes,
                                    &mut std_materials,
                                    &mut cad_materials,
                                    &shared,
                                    scene_obj,
                                    sd,
                                    Transform::IDENTITY,
                                    env_tex.clone(),
                                );
                                wb.clear_active_draft();
                                display.show_vertices = false;
                                cache_reset.0 = true;
                                tool.push_toast(
                                    format!("Created {name} (exact parametric)"),
                                    ShredderAccent::Green,
                                );
                            } else {
                                tool.push_toast(
                                    "Could not resolve selected edges for surface",
                                    ShredderAccent::Red,
                                );
                            }
                        }
                    }
                    SurfaceToolKind::SplitStitchHeal
                        if wb.split_stitch_mode == SplitStitchSubMode::Split =>
                    {
                        if let (Some(target_e), Some(cutter_e)) = (wb.split_target, wb.split_cutter) {
                            let target_info = all_objs.get(target_e).ok().and_then(
                                |(_, o, tf, _, sd, _, _, _)| {
                                    sd.cloned().map(|s| (o.clone(), *tf, s))
                                },
                            );
                            let target_mid_normal = target_info
                                .as_ref()
                                .map(|(_, t_tf, t_sd)| {
                                    (t_tf.rotation * t_sd.nurbs.evaluate(0.5, 0.5).normal)
                                        .normalize_or(Vec3::Z)
                                })
                                .unwrap_or(Vec3::Z);
                            let cutter_surf = all_objs.get(cutter_e).ok().and_then(
                                |(_, o, tf, _, sd, _, _, _)| {
                                    sd.cloned().map(|s| (o.created_order, *tf, s))
                                },
                            );
                            let cutter_plane = all_objs.get(cutter_e).ok().and_then(
                                |(_, _, _, _, _, _, _, dp)| {
                                    dp.map(|p| {
                                        let (orig, rot) = p.effective_frame();
                                        (orig, rot * Vec3::Z)
                                    })
                                },
                            );
                            let cutter_sketch_planes: Vec<(Vec3, Vec3)> = all_objs
                                .get(cutter_e)
                                .ok()
                                .and_then(|(_, _, tf, sk_opt, _, _, _, _)| {
                                    sk_opt.map(|sk| {
                                        let m = tf.to_matrix();
                                        let mut candidates = Vec::new();
                                        let support_frame = sk.support.frame();
                                        let (orig_l, _, _, norm_l) = support_frame
                                            .unwrap_or((Vec3::ZERO, Vec3::X, Vec3::Y, target_mid_normal));
                                        let entries = sk.evaluated_segments_with_options(norm_l, 0.008, false);
                                        let mut all_pts: Vec<Vec3> = Vec::new();
                                        for e in &entries {
                                            if !e.is_construction {
                                                for &p in &e.polyline {
                                                    all_pts.push(m.transform_point3(p));
                                                }
                                            }
                                        }
                                        let world_n = if support_frame.is_some() {
                                            tf.rotation * norm_l.normalize_or(Vec3::Z)
                                        } else {
                                            target_mid_normal
                                        };
                                        // 1. Extruded plane through curve chord perpendicular to sketch/surface normal
                                        if all_pts.len() >= 2 {
                                            let p0 = all_pts[0];
                                            let p1 = all_pts[all_pts.len() - 1];
                                            let chord = p1 - p0;
                                            let cut_n = chord.cross(world_n).normalize_or_zero();
                                            if cut_n.length_squared() > 0.5 {
                                                candidates.push(((p0 + p1) * 0.5, cut_n));
                                            }
                                        }
                                        // 2. Sketch support plane itself (for curves drawn on an intersecting Datum Plane)
                                        if support_frame.is_some() && world_n.length_squared() > 0.5 {
                                            let orig_w = if let Some(&first_p) = all_pts.first() {
                                                first_p
                                            } else {
                                                m.transform_point3(orig_l)
                                            };
                                            candidates.push((orig_w, world_n));
                                        }
                                        candidates
                                    })
                                })
                                .unwrap_or_default();
                            if let Some((t_obj, t_tf, t_sd)) = target_info {
                                let split_res = if let Some((cid, c_tf, c_sd)) = cutter_surf {
                                    split_cad_surface_by_surface(&t_sd, &t_tf, &c_sd, &c_tf)
                                        .map(|h| (h, Some(cid), Vec3::ZERO, Vec3::Z))
                                } else if let Some((orig, norm)) = cutter_plane {
                                    split_cad_surface_by_plane(&t_sd, &t_tf, orig, norm)
                                        .map(|h| (h, None, orig, norm))
                                } else {
                                    cutter_sketch_planes.into_iter().find_map(|(orig, norm)| {
                                        split_cad_surface_by_plane(&t_sd, &t_tf, orig, norm)
                                            .map(|h| (h, None, orig, norm))
                                    })
                                };
                                if let Some(((var_a, var_b), cutter_order, orig, norm)) = split_res
                                {
                                    let snap = capture_snapshot_from_all_objs(&all_objs, &tool);
                                    history.push_undo_labeled(snap, "Split Surface");
                                    let existing_names: Vec<String> = all_objs
                                        .iter()
                                        .map(|(_, o, _, _, _, _, _, _)| o.name.clone())
                                        .collect();
                                    // Hide original target so the two clean split halves replace it
                                    if let Ok((_, mut orig_obj, _, _, _, _, _, _)) =
                                        all_objs.get_mut(target_e)
                                    {
                                        orig_obj.visible = false;
                                        orig_obj.selected = false;
                                    }
                                    let name_a = make_unique_copy_name(
                                        &format!("{} (Part A)", t_obj.name),
                                        &existing_names,
                                    );
                                    let mut names2 = existing_names;
                                    names2.push(name_a.clone());
                                    let name_b = make_unique_copy_name(
                                        &format!("{} (Part B)", t_obj.name),
                                        &names2,
                                    );
                                    for (nm, var_h, keep_pos) in [
                                        (name_a, var_a, true),
                                        (name_b, var_b, false),
                                    ] {
                                        let mut so = CadSceneObject::new(
                                            nm,
                                            CadObjectKind::Surface,
                                            seq.next(),
                                        );
                                        so.material_override = t_obj.material_override;
                                        so.selected = keep_pos;
                                        let nurbs_h = var_h.to_cad_nurbs();
                                        let mut sd = CadSurfaceData::new_exact(
                                            nurbs_h,
                                            Some(ExactSurfaceEval::Variational(var_h)),
                                            SurfaceRecipe::SplitHalf {
                                                parent_surface_order: t_obj.created_order,
                                                cutter_surface_order: cutter_order,
                                                cutter_plane_origin: orig.to_array(),
                                                cutter_plane_normal: norm.to_array(),
                                                keep_positive: keep_pos,
                                            },
                                        );
                                        sd.auto_smooth = t_sd.auto_smooth;
                                        sd.tessellation_quality = t_sd.tessellation_quality;
                                        spawn_nurbs_surface_entity(
                                            &mut commands,
                                            &mut meshes,
                                            &mut std_materials,
                                            &mut cad_materials,
                                            &shared,
                                            so,
                                            sd,
                                            Transform::IDENTITY,
                                            env_tex.clone(),
                                        );
                                    }
                                    wb.clear_active_draft();
                                    display.show_vertices = false;
                                    cache_reset.0 = true;
                                    tool.push_toast(
                                        "Split surface cleanly along exact intersection curve",
                                        ShredderAccent::Green,
                                    );
                                } else {
                                    tool.push_toast(
                                        "Cutter does not intersect the target surface",
                                        ShredderAccent::Red,
                                    );
                                }
                            }
                        }
                    }
                    SurfaceToolKind::SplitStitchHeal => {
                        if let (Some((ea, src_a, _)), Some((eb, src_b, _))) =
                            (wb.stitch_first.clone(), wb.stitch_second.clone())
                        {
                            if ea == eb {
                                tool.push_toast(
                                    "Pick edges on two different surfaces to Stitch & Heal",
                                    ShredderAccent::Red,
                                );
                            } else {
                                let info_a = all_objs.get(ea).ok().and_then(|item| {
                                    item.4.map(|sd| (item.1.created_order, *item.2, sd.clone()))
                                });
                                let info_b = all_objs.get(eb).ok().and_then(|item| {
                                    item.4.map(|sd| (item.1.created_order, *item.2, sd.clone()))
                                });
                                if let (
                                    Some((order_a, tf_a, mut sd_a_work)),
                                    Some((order_b, tf_b, mut sd_b_work)),
                                ) = (info_a, info_b)
                                {
                                    if let Some((healed_pts, gap)) = stitch_and_heal_cad_surfaces(
                                        &mut sd_a_work,
                                        &tf_a,
                                        &src_a,
                                        &mut sd_b_work,
                                        &tf_b,
                                        &src_b,
                                        wb.stitch_smooth_g1,
                                    ) {
                                        let snap = capture_snapshot_from_all_objs(&all_objs, &tool);
                                        history.push_undo_labeled(snap, "Stitch & Heal Surfaces");
                                        let fallback_side = |src: &SurfaceEdgeSource| match src {
                                            SurfaceEdgeSource::SurfaceBoundary { side, .. } => *side,
                                            SurfaceEdgeSource::SurfaceTrimEdge { edge_index, .. } => {
                                                SurfaceBoundarySide::ALL[*edge_index % 4]
                                            }
                                            _ => SurfaceBoundarySide::V0,
                                        };
                                        let side_a = fallback_side(&src_a);
                                        let side_b = fallback_side(&src_b);
                                        if let Ok((
                                            _,
                                            _,
                                            _,
                                            _,
                                            Some(mut sd_a),
                                            Some(mesh_a),
                                            Some(mut topo_a),
                                            _,
                                        )) = all_objs.get_mut(ea)
                                        {
                                            sd_a.nurbs = sd_a_work.nurbs;
                                            sd_a.exact_eval = sd_a_work.exact_eval;
                                            sd_a.recipe = SurfaceRecipe::Stitched {
                                                healed_seams: vec![HealedSeamRecord {
                                                    partner_surface_order: order_b,
                                                    own_side: side_a,
                                                    partner_side: side_b,
                                                    healed_curve: healed_pts.clone(),
                                                    smooth_g1: wb.stitch_smooth_g1,
                                                }],
                                            };
                                            sd_a.revision = sd_a.revision.wrapping_add(1);
                                            rebuild_surface_entity_mesh(
                                                &sd_a,
                                                &mesh_a.0,
                                                &mut topo_a,
                                                &mut meshes,
                                            );
                                        }
                                        if let Ok((
                                            _,
                                            _,
                                            _,
                                            _,
                                            Some(mut sd_b),
                                            Some(mesh_b),
                                            Some(mut topo_b),
                                            _,
                                        )) = all_objs.get_mut(eb)
                                        {
                                            sd_b.nurbs = sd_b_work.nurbs;
                                            sd_b.exact_eval = sd_b_work.exact_eval;
                                            sd_b.recipe = SurfaceRecipe::Stitched {
                                                healed_seams: vec![HealedSeamRecord {
                                                    partner_surface_order: order_a,
                                                    own_side: side_b,
                                                    partner_side: side_a,
                                                    healed_curve: healed_pts,
                                                    smooth_g1: wb.stitch_smooth_g1,
                                                }],
                                            };
                                            sd_b.revision = sd_b.revision.wrapping_add(1);
                                            rebuild_surface_entity_mesh(
                                                &sd_b,
                                                &mesh_b.0,
                                                &mut topo_b,
                                                &mut meshes,
                                            );
                                        }
                                        wb.clear_active_draft();
                                        cache_reset.0 = true;
                                        tool.push_toast(
                                            format!(
                                                "Stitched & healed seam (closed {:.4} m gap)",
                                                gap
                                            ),
                                            ShredderAccent::Green,
                                        );
                                    } else {
                                        tool.push_toast(
                                            "Could not stitch selected edges",
                                            ShredderAccent::Red,
                                        );
                                    }
                                }
                            }
                        }
                    }
                    SurfaceToolKind::CurveOnSurfaceDatum => {
                        if let (Some(surf_e), Some(plane_e)) = (
                            wb.datum_curve_on_surf.target_surface,
                            wb.datum_curve_on_surf.target_plane,
                        ) {
                            let surf_info = all_objs.get(surf_e).ok().and_then(
                                |(_, o, tf, _, sd, _, _, _)| {
                                    sd.cloned().map(|s| (o.name.clone(), *tf, s))
                                },
                            );
                            let plane_info = all_objs.get(plane_e).ok().and_then(
                                |(_, o, _, _, _, _, _, dp)| {
                                    dp.map(|p| {
                                        let (orig, rot) = p.effective_frame();
                                        (
                                            o.name.clone(),
                                            o.created_order,
                                            orig,
                                            rot * Vec3::X,
                                            rot * Vec3::Y,
                                            rot * Vec3::Z,
                                        )
                                    })
                                },
                            );
                            if let (
                                Some((surf_name, surf_tf, surf_sd)),
                                Some((plane_name, plane_uid, orig, u_ax, v_ax, norm)),
                            ) = (surf_info, plane_info)
                            {
                                let curves = intersect_cad_surface_with_plane(
                                    &surf_sd, &surf_tf, orig, norm,
                                );
                                if let Some(fitted_sk) = build_datum_plane_sketch_from_3d_curves(
                                    &curves,
                                    plane_name.clone(),
                                    plane_uid,
                                    orig,
                                    u_ax,
                                    v_ax,
                                    norm,
                                ) {
                                    let snap = capture_snapshot_from_all_objs(&all_objs, &tool);
                                    history.push_undo_labeled(snap, "Curve on Surface (Datum Plane)");
                                    let existing_names: Vec<String> = all_objs
                                        .iter()
                                        .map(|(_, o, _, _, _, _, _, _)| o.name.clone())
                                        .collect();
                                    let sk_name = make_unique_copy_name(
                                        &format!("{surf_name} on {plane_name}"),
                                        &existing_names,
                                    );
                                    for (_, mut o, _, _, _, _, _, _) in all_objs.iter_mut() {
                                        o.selected = false;
                                    }
                                    let mut scene_obj = CadSceneObject::new(
                                        sk_name.clone(),
                                        CadObjectKind::Sketch,
                                        seq.next(),
                                    );
                                    scene_obj.selected = true;
                                    let contour_cnt = fitted_sk.segments.len();
                                    spawn_sketch_entity(
                                        &mut commands,
                                        &mut meshes,
                                        &mut std_materials,
                                        &mut cad_materials,
                                        &shared,
                                        scene_obj,
                                        fitted_sk,
                                        Transform::IDENTITY,
                                        env_tex.clone(),
                                    );
                                    wb.clear_active_draft();
                                    cache_reset.0 = true;
                                    tool.push_toast(
                                        format!(
                                            "Created '{sk_name}' ({contour_cnt} curve(s) stuck to {plane_name} · can be copied out as 3D)"
                                        ),
                                        ShredderAccent::Green,
                                    );
                                } else {
                                    tool.push_toast(
                                        "Datum Plane does not intersect the selected surface",
                                        ShredderAccent::Red,
                                    );
                                }
                            }
                        }
                    }
                    _ => {}
                }
                redraw.write(RequestRedraw);
            }
            SurfaceAction::MakeSurfaceEditable {
                entity,
                lock_boundary,
            } => {
                let src_info = all_objs.get(entity).ok().and_then(|(_, o, tf, _, sd, _, _, _)| {
                    sd.cloned().map(|s| (o.clone(), *tf, s))
                });
                if let Some((src_obj, src_tf, mut editable_sd)) = src_info {
                    let snap = capture_snapshot_from_all_objs(&all_objs, &tool);
                    history.push_undo_labeled(snap, "Create Editable Freedom NURBS Copy");

                    if editable_sd.recipe.is_parametric() {
                        // Always create a NEW independent editable COPY so the parametric surface stays intact!
                        editable_sd.convert_to_freedom_nurbs(lock_boundary);
                        let existing_names: Vec<String> = all_objs
                            .iter()
                            .map(|(_, o, _, _, _, _, _, _)| o.name.clone())
                            .collect();
                        let base = format!("{} (Editable)", src_obj.name);
                        let new_name = if existing_names.contains(&base) {
                            make_unique_copy_name(&base, &existing_names)
                        } else {
                            base
                        };
                        for (_, mut o, _, _, _, _, _, _) in all_objs.iter_mut() {
                            o.selected = false;
                        }
                        let mut copy_obj =
                            CadSceneObject::new(new_name.clone(), CadObjectKind::Surface, seq.next());
                        copy_obj.material_override = src_obj.material_override;
                        copy_obj.selected = true;
                        let orig_nurbs = editable_sd.nurbs.clone();
                        let orig_exact = editable_sd.exact_eval.clone();
                        let copy_ent = spawn_nurbs_surface_entity(
                            &mut commands,
                            &mut meshes,
                            &mut std_materials,
                            &mut cad_materials,
                            &shared,
                            copy_obj,
                            editable_sd,
                            src_tf,
                            env_tex.clone(),
                        );
                        wb.clear_active_draft();
                        wb.tool = SurfaceToolKind::FreedomNurbs;
                        wb.editing_surface_entity = Some(copy_ent);
                        wb.freedom_edit =
                            Some(FreedomEditSession::new(copy_ent, orig_nurbs, orig_exact));
                        display.show_vertices = false;
                        cache_reset.0 = true;
                        tool.push_toast(
                            format!(
                                "Created editable copy '{}'{} (original parametric surface kept intact)",
                                new_name,
                                if lock_boundary {
                                    " · Boundary Lock ON"
                                } else {
                                    ""
                                }
                            ),
                            ShredderAccent::Green,
                        );
                    } else if let Ok((_, mut obj, _, _, Some(mut sd), _, _, _)) =
                        all_objs.get_mut(entity)
                    {
                        sd.convert_to_freedom_nurbs(lock_boundary);
                        let orig_nurbs = sd.nurbs.clone();
                        let orig_exact = sd.exact_eval.clone();
                        obj.selected = true;
                        let nm = obj.name.clone();
                        wb.clear_active_draft();
                        wb.tool = SurfaceToolKind::FreedomNurbs;
                        wb.editing_surface_entity = Some(entity);
                        wb.freedom_edit =
                            Some(FreedomEditSession::new(entity, orig_nurbs, orig_exact));
                        tool.push_toast(
                            format!(
                                "Editing '{}' as Freedom NURBS{}",
                                nm,
                                if lock_boundary {
                                    " (Boundary Lock ON)"
                                } else {
                                    ""
                                }
                            ),
                            ShredderAccent::Green,
                        );
                    }
                }
                redraw.write(RequestRedraw);
            }
            SurfaceAction::MakeMirrorEditable { entity } => {
                let snap = capture_snapshot_from_all_objs(&all_objs, &tool);
                history.push_undo_labeled(snap, "Make Mirror Editable");
                if let Ok((_, obj, _, sk, sd, _, _, _)) = all_objs.get_mut(entity) {
                    if let Some(mut s) = sk {
                        s.mirror_source = None;
                        tool.push_toast(
                            format!("Detached mirrored sketch '{}' — now editable", obj.name),
                            ShredderAccent::Green,
                        );
                    } else if let Some(mut d) = sd {
                        d.convert_to_freedom_nurbs(true);
                        tool.push_toast(
                            format!(
                                "Detached mirrored surface '{}' — now Freedom NURBS",
                                obj.name
                            ),
                            ShredderAccent::Green,
                        );
                    }
                }
                redraw.write(RequestRedraw);
            }
            SurfaceAction::CreateMirrorSurface { source, plane } => {
                let src_info = all_objs.get(source).ok().and_then(|(_, o, tf, _, sd, _, _, _)| {
                    sd.cloned().map(|s| (o.clone(), *tf, s))
                });
                if let Some((src_obj, src_tf, src_sd)) = src_info {
                    let snap = capture_snapshot_from_all_objs(&all_objs, &tool);
                    history.push_undo_labeled(snap, "Mirror Surface");
                    let existing_names: Vec<String> = all_objs
                        .iter()
                        .map(|(_, o, _, _, _, _, _, _)| o.name.clone())
                        .collect();
                    let base = format!("{} (Mirror {})", src_obj.name, plane.short_label());
                    let new_name = if existing_names.contains(&base) {
                        make_unique_copy_name(&base, &existing_names)
                    } else {
                        base
                    };
                    for (_, mut o, _, _, _, _, _, _) in all_objs.iter_mut() {
                        o.selected = false;
                    }
                    let mut dup = CadSceneObject::new(new_name.clone(), CadObjectKind::Surface, seq.next());
                    dup.material_override = src_obj.material_override;
                    dup.selected = true;
                    let (mirrored_nurbs, mirrored_exact) = src_sd.mirrored_geometry(&plane);
                    let mut mirrored_sd = CadSurfaceData::new_exact(
                        mirrored_nurbs,
                        mirrored_exact,
                        SurfaceRecipe::Mirrored {
                            source_surface_order: src_obj.created_order,
                            plane: plane.clone(),
                        },
                    );
                    mirrored_sd.auto_smooth = src_sd.auto_smooth;
                    mirrored_sd.tessellation_quality = src_sd.tessellation_quality;
                    spawn_nurbs_surface_entity(
                        &mut commands,
                        &mut meshes,
                        &mut std_materials,
                        &mut cad_materials,
                        &shared,
                        dup,
                        mirrored_sd,
                        src_tf,
                        env_tex.clone(),
                    );
                    display.show_vertices = false;
                    cache_reset.0 = true;
                    tool.push_toast(
                        format!(
                            "Created parametric {} mirror surface (Right-click -> Make Editable to detach)",
                            plane.short_label()
                        ),
                        ShredderAccent::Green,
                    );
                }
                redraw.write(RequestRedraw);
            }
            SurfaceAction::CreateLinearArraySurface {
                source,
                count,
                step,
            } => {
                let count = count.clamp(2, 48);
                let src_info = all_objs.get(source).ok().and_then(|(_, o, tf, _, sd, _, _, _)| {
                    sd.cloned().map(|s| (o.clone(), *tf, s))
                });
                if let Some((src_obj, src_tf, src_sd)) = src_info {
                    let snap = capture_snapshot_from_all_objs(&all_objs, &tool);
                    history.push_undo_labeled(snap, "Linear Array Surface");
                    let mut existing_names: Vec<String> = all_objs
                        .iter()
                        .map(|(_, o, _, _, _, _, _, _)| o.name.clone())
                        .collect();
                    for (_, mut o, _, _, _, _, _, _) in all_objs.iter_mut() {
                        o.selected = false;
                    }
                    let base_m = src_tf.to_matrix();
                    for k in 1..count {
                        let mat = Mat4::from_translation(step * k as f32) * base_m;
                        let (nurbs, exact) = src_sd.transformed_geometry(mat);
                        let base = format!("{} (Array {})", src_obj.name, k + 1);
                        let new_name = if existing_names.contains(&base) {
                            make_unique_copy_name(&base, &existing_names)
                        } else {
                            base
                        };
                        existing_names.push(new_name.clone());
                        let mut dup =
                            CadSceneObject::new(new_name, CadObjectKind::Surface, seq.next());
                        dup.material_override = src_obj.material_override;
                        dup.selected = k + 1 == count;
                        let mut arr_sd = CadSurfaceData::new_exact(
                            nurbs,
                            exact,
                            SurfaceRecipe::FreedomNurbs {
                                boundary_lock: false,
                                tangent_ring_lock: false,
                                vertex_creases: Vec::new(),
                                edge_creases: Vec::new(),
                            },
                        );
                        arr_sd.auto_smooth = src_sd.auto_smooth;
                        arr_sd.tessellation_quality = src_sd.tessellation_quality;
                        spawn_nurbs_surface_entity(
                            &mut commands,
                            &mut meshes,
                            &mut std_materials,
                            &mut cad_materials,
                            &shared,
                            dup,
                            arr_sd,
                            Transform::IDENTITY,
                            env_tex.clone(),
                        );
                    }
                    display.show_vertices = false;
                    cache_reset.0 = true;
                    tool.push_toast(
                        format!(
                            "Created linear array of {} instances ({})",
                            count, src_obj.name
                        ),
                        ShredderAccent::Green,
                    );
                }
                redraw.write(RequestRedraw);
            }
            SurfaceAction::CreatePolarArraySurface {
                source,
                count,
                total_angle_deg,
                axis,
                center,
            } => {
                let count = count.clamp(2, 64);
                let axis_unit = axis.normalize_or(Vec3::Z);
                let angle_step_rad = if (total_angle_deg.abs() - 360.0).abs() < 1e-3 {
                    (total_angle_deg / count as f32).to_radians()
                } else {
                    (total_angle_deg / (count - 1).max(1) as f32).to_radians()
                };
                let src_info = all_objs.get(source).ok().and_then(|(_, o, tf, _, sd, _, _, _)| {
                    sd.cloned().map(|s| (o.clone(), *tf, s))
                });
                if let Some((src_obj, src_tf, src_sd)) = src_info {
                    let snap = capture_snapshot_from_all_objs(&all_objs, &tool);
                    history.push_undo_labeled(snap, "Polar Array Surface");
                    let mut existing_names: Vec<String> = all_objs
                        .iter()
                        .map(|(_, o, _, _, _, _, _, _)| o.name.clone())
                        .collect();
                    for (_, mut o, _, _, _, _, _, _) in all_objs.iter_mut() {
                        o.selected = false;
                    }
                    let base_m = src_tf.to_matrix();
                    for k in 1..count {
                        let rot = Mat4::from_axis_angle(axis_unit, angle_step_rad * k as f32);
                        let mat = Mat4::from_translation(center)
                            * rot
                            * Mat4::from_translation(-center)
                            * base_m;
                        let (nurbs, exact) = src_sd.transformed_geometry(mat);
                        let base = format!("{} (Polar {})", src_obj.name, k + 1);
                        let new_name = if existing_names.contains(&base) {
                            make_unique_copy_name(&base, &existing_names)
                        } else {
                            base
                        };
                        existing_names.push(new_name.clone());
                        let mut dup =
                            CadSceneObject::new(new_name, CadObjectKind::Surface, seq.next());
                        dup.material_override = src_obj.material_override;
                        dup.selected = k + 1 == count;
                        let mut arr_sd = CadSurfaceData::new_exact(
                            nurbs,
                            exact,
                            SurfaceRecipe::FreedomNurbs {
                                boundary_lock: false,
                                tangent_ring_lock: false,
                                vertex_creases: Vec::new(),
                                edge_creases: Vec::new(),
                            },
                        );
                        arr_sd.auto_smooth = src_sd.auto_smooth;
                        arr_sd.tessellation_quality = src_sd.tessellation_quality;
                        spawn_nurbs_surface_entity(
                            &mut commands,
                            &mut meshes,
                            &mut std_materials,
                            &mut cad_materials,
                            &shared,
                            dup,
                            arr_sd,
                            Transform::IDENTITY,
                            env_tex.clone(),
                        );
                    }
                    display.show_vertices = false;
                    cache_reset.0 = true;
                    tool.push_toast(
                        format!(
                            "Created polar array of {} instances ({:.0}°)",
                            count, total_angle_deg
                        ),
                        ShredderAccent::Green,
                    );
                }
                redraw.write(RequestRedraw);
            }
            SurfaceAction::FreedomSelectBoundarySide(side) => {
                if let Some(ref mut session) = wb.freedom_edit
                    && let Ok((_, _, _, _, Some(sd), _, _, _)) = all_objs.get(session.entity)
                {
                    let nu = sd.nurbs.num_u();
                    let nv = sd.nurbs.num_v();
                    let lock_mask = sd.locked_cv_mask();
                    let mut cvs = Vec::new();
                    match side {
                        SurfaceBoundarySide::U0 => {
                            for j in 0..nv {
                                if !lock_mask.first().and_then(|r| r.get(j)).copied().unwrap_or(false) {
                                    cvs.push((0, j));
                                }
                            }
                        }
                        SurfaceBoundarySide::U1 => {
                            let i = nu.saturating_sub(1);
                            for j in 0..nv {
                                if !lock_mask.get(i).and_then(|r| r.get(j)).copied().unwrap_or(false) {
                                    cvs.push((i, j));
                                }
                            }
                        }
                        SurfaceBoundarySide::V0 => {
                            for i in 0..nu {
                                if !lock_mask.get(i).and_then(|r| r.first()).copied().unwrap_or(false) {
                                    cvs.push((i, 0));
                                }
                            }
                        }
                        SurfaceBoundarySide::V1 => {
                            let j = nv.saturating_sub(1);
                            for i in 0..nu {
                                if !lock_mask.get(i).and_then(|r| r.get(j)).copied().unwrap_or(false) {
                                    cvs.push((i, j));
                                }
                            }
                        }
                    }
                    session.selected_extrude_side = Some(side);
                    session.selected_cvs = cvs;
                    tool.push_toast(
                        format!(
                            "Selected {} boundary edge — press E or click Extrude to extend",
                            side.label()
                        ),
                        ShredderAccent::Blue,
                    );
                }
                redraw.write(RequestRedraw);
            }
            SurfaceAction::FreedomExtrudeSelected { side_override } => {
                if wb.freedom_edit.is_some() {
                    let snap = capture_snapshot_from_all_objs(&all_objs, &tool);
                    history.push_undo_labeled(snap, "Freedom NURBS Extrude");
                }
                if let Some(ref mut session) = wb.freedom_edit
                    && let Ok((_, _, _, _, Some(mut sd), Some(mesh3d), Some(mut topo), _)) =
                        all_objs.get_mut(session.entity)
                {
                    let nu = sd.nurbs.num_u();
                    let nv = sd.nurbs.num_v();
                    let inferred_side = side_override
                        .or(session.selected_extrude_side)
                        .or_else(|| {
                            if session.selected_cvs.iter().any(|&(i, _)| i + 1 == nu) {
                                Some(SurfaceBoundarySide::U1)
                            } else if session.selected_cvs.iter().any(|&(i, _)| i == 0) {
                                Some(SurfaceBoundarySide::U0)
                            } else if session.selected_cvs.iter().any(|&(_, j)| j + 1 == nv) {
                                Some(SurfaceBoundarySide::V1)
                            } else if session.selected_cvs.iter().any(|&(_, j)| j == 0) {
                                Some(SurfaceBoundarySide::V0)
                            } else {
                                Some(SurfaceBoundarySide::U1)
                            }
                        });
                    if let Some(side) = inferred_side {
                        let ev = match side {
                            SurfaceBoundarySide::U1 => sd.nurbs.evaluate(1.0, 0.5),
                            SurfaceBoundarySide::U0 => sd.nurbs.evaluate(0.0, 0.5),
                            SurfaceBoundarySide::V1 => sd.nurbs.evaluate(0.5, 1.0),
                            SurfaceBoundarySide::V0 => sd.nurbs.evaluate(0.5, 0.0),
                        };
                        let ext_dir = match side {
                            SurfaceBoundarySide::U1 => ev.du.normalize_or(Vec3::X),
                            SurfaceBoundarySide::U0 => -ev.du.normalize_or(Vec3::X),
                            SurfaceBoundarySide::V1 => ev.dv.normalize_or(Vec3::Y),
                            SurfaceBoundarySide::V0 => -ev.dv.normalize_or(Vec3::Y),
                        };
                        let new_sel = sd.nurbs.extrude_boundary(side, ext_dir * 0.55);
                        sd.exact_eval = None;
                        sd.revision = sd.revision.wrapping_add(1);
                        rebuild_surface_entity_mesh(&sd, &mesh3d.0, &mut topo, &mut meshes);
                        session.selected_extrude_side = Some(side);
                        session.selected_cvs = new_sel;
                        cache_reset.0 = true;
                        tool.push_toast(
                            format!("Extruded {} boundary edge", side.label()),
                            ShredderAccent::Green,
                        );
                    }
                }
                redraw.write(RequestRedraw);
            }
            SurfaceAction::FreedomToggleLoopCut => {
                if wb.loop_cut.is_some() {
                    wb.loop_cut = None;
                } else if let Some(ref session) = wb.freedom_edit
                    && let Ok((_, _, _, _, Some(sd), _, _, _)) = all_objs.get(session.entity)
                {
                    let pts = sd.nurbs.isoparm_polyline(true, 0.5, 28);
                    wb.loop_cut = Some(FreedomLoopCutPreview {
                        surface_entity: session.entity,
                        is_u: true,
                        param: 0.5,
                        curve_pts: pts,
                    });
                    tool.push_toast(
                        "Loop Cut active: move cursor over surface (X or Right-Click switches U/V, Click inserts)",
                        ShredderAccent::Blue,
                    );
                }
                redraw.write(RequestRedraw);
            }
            SurfaceAction::FreedomSetCrease(sharpness) => {
                let s = sharpness.clamp(0.0, 1.0);
                if let Some(ref mut session) = wb.freedom_edit
                    && (!session.selected_cage_edges.is_empty() || !session.selected_cvs.is_empty())
                    && let Ok((_, _, _, _, Some(mut sd), Some(mesh3d), Some(mut topo), _)) =
                        all_objs.get_mut(session.entity)
                {
                    let sel_edges: Vec<(usize, usize, usize, usize)> = session
                        .selected_cage_edges
                        .iter()
                        .map(|&(i0, j0, i1, j1)| canonical_cage_edge((i0, j0), (i1, j1)))
                        .collect();
                    let sel_cvs = session.selected_cvs.clone();
                    match &mut sd.recipe {
                        SurfaceRecipe::FreedomNurbs {
                            vertex_creases,
                            edge_creases,
                            ..
                        }
                        | SurfaceRecipe::BezierPatch {
                            vertex_creases,
                            edge_creases,
                            ..
                        } => {
                            if !sel_edges.is_empty() {
                                for edge in sel_edges {
                                    edge_creases.retain(|&(e, _)| e != edge);
                                    if s > 0.001 {
                                        edge_creases.push((edge, s));
                                    }
                                }
                            } else {
                                for v in sel_cvs {
                                    vertex_creases.retain(|&(cv, _)| cv != v);
                                    if s > 0.001 {
                                        vertex_creases.push((v, s));
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                    sd.apply_freedom_creases();
                    sd.revision = sd.revision.wrapping_add(1);
                    rebuild_surface_entity_mesh(&sd, &mesh3d.0, &mut topo, &mut meshes);
                    session.active_crease = s;
                    cache_reset.0 = true;
                }
                redraw.write(RequestRedraw);
            }
            SurfaceAction::FreedomSelectIsoLine { is_u, idx } => {
                if let Some(ref mut session) = wb.freedom_edit
                    && let Ok((_, _, _, _, Some(sd), _, _, _)) = all_objs.get(session.entity)
                {
                    let nu = sd.nurbs.num_u();
                    let nv = sd.nurbs.num_v();
                    let lock_mask = sd.locked_cv_mask();
                    let mut cvs = Vec::new();
                    let mut edges = Vec::new();
                    if is_u && idx < nu {
                        for j in 0..nv {
                            if !lock_mask.get(idx).and_then(|r| r.get(j)).copied().unwrap_or(false)
                            {
                                cvs.push((idx, j));
                            }
                            if j + 1 < nv {
                                edges.push(canonical_cage_edge((idx, j), (idx, j + 1)));
                            }
                        }
                    } else if !is_u && idx < nv {
                        for i in 0..nu {
                            if !lock_mask.get(i).and_then(|r| r.get(idx)).copied().unwrap_or(false)
                            {
                                cvs.push((i, idx));
                            }
                            if i + 1 < nu {
                                edges.push(canonical_cage_edge((i, idx), (i + 1, idx)));
                            }
                        }
                    }
                    let existing_crease = match &sd.recipe {
                        SurfaceRecipe::FreedomNurbs { edge_creases, .. }
                        | SurfaceRecipe::BezierPatch { edge_creases, .. } => edges
                            .iter()
                            .filter_map(|e| edge_creases.iter().find(|&&(ek, _)| ek == *e).map(|&(_, s)| s))
                            .fold(0.0_f32, f32::max),
                        _ => 0.0,
                    };
                    session.selected_cvs = cvs;
                    session.selected_cage_edges = edges;
                    session.active_crease = existing_crease;
                }
                redraw.write(RequestRedraw);
            }
            SurfaceAction::FreedomInsertHardCrease { is_u, param } => {
                if let Some(ref mut session) = wb.freedom_edit {
                    let snap = capture_snapshot_from_all_objs(&all_objs, &tool);
                    history.push_undo_labeled(snap, "Insert Hard Crease Seam");
                    if let Ok((_, _, _, _, Some(mut sd), Some(mesh3d), Some(mut topo), _)) =
                        all_objs.get_mut(session.entity)
                    {
                        let p = param.clamp(0.08, 0.92);
                        let is_bezier = matches!(sd.recipe, SurfaceRecipe::BezierPatch { .. });
                        if is_bezier {
                            let nu = sd.nurbs.num_u();
                            let nv = sd.nurbs.num_v();
                            let idx = if is_u {
                                ((p * (nu.saturating_sub(1)) as f32).round() as usize)
                                    .clamp(0, nu.saturating_sub(1))
                            } else {
                                ((p * (nv.saturating_sub(1)) as f32).round() as usize)
                                    .clamp(0, nv.saturating_sub(1))
                            };
                            if let SurfaceRecipe::BezierPatch {
                                ref mut edge_creases,
                                ..
                            } = sd.recipe
                            {
                                let count = if is_u { nv.saturating_sub(1) } else { nu.saturating_sub(1) };
                                for k in 0..count {
                                    let e = if is_u {
                                        canonical_cage_edge((idx, k), (idx, k + 1))
                                    } else {
                                        canonical_cage_edge((k, idx), (k + 1, idx))
                                    };
                                    edge_creases.retain(|&(ek, _)| ek != e);
                                    edge_creases.push((e, 1.0));
                                }
                            }
                            sd.apply_freedom_creases();
                        } else {
                            let deg = if is_u {
                                sd.nurbs.degree_u.max(1)
                            } else {
                                sd.nurbs.degree_v.max(1)
                            };
                            for _ in 0..deg {
                                if is_u {
                                    sd.nurbs.insert_knot_u(p);
                                } else {
                                    sd.nurbs.insert_knot_v(p);
                                }
                            }
                            sd.exact_eval = None;
                        }
                        sd.revision = sd.revision.wrapping_add(1);
                        rebuild_surface_entity_mesh(&sd, &mesh3d.0, &mut topo, &mut meshes);
                        cache_reset.0 = true;
                        tool.push_toast(
                            format!(
                                "Inserted {} Sharp Crease seam at {:.2}",
                                if is_u { "U" } else { "V" },
                                p
                            ),
                            ShredderAccent::Green,
                        );
                    }
                }
                redraw.write(RequestRedraw);
            }
            SurfaceAction::FreedomElevateU => {
                if wb.freedom_edit.is_some() {
                    let snap = capture_snapshot_from_all_objs(&all_objs, &tool);
                    history.push_undo_labeled(snap, "Elevate Surface U Degree");
                }
                if let Some(ref session) = wb.freedom_edit
                    && let Ok((_, _, _, _, Some(mut sd), Some(mesh3d), Some(mut topo), _)) =
                        all_objs.get_mut(session.entity)
                {
                    if sd.nurbs.elevate_degree_u() {
                        sd.exact_eval = None;
                        sd.revision = sd.revision.wrapping_add(1);
                        rebuild_surface_entity_mesh(&sd, &mesh3d.0, &mut topo, &mut meshes);
                        cache_reset.0 = true;
                        tool.push_toast(
                            format!("Elevated U degree to {}", sd.nurbs.degree_u),
                            ShredderAccent::Green,
                        );
                    }
                }
                redraw.write(RequestRedraw);
            }
            SurfaceAction::FreedomElevateV => {
                if wb.freedom_edit.is_some() {
                    let snap = capture_snapshot_from_all_objs(&all_objs, &tool);
                    history.push_undo_labeled(snap, "Elevate Surface V Degree");
                }
                if let Some(ref session) = wb.freedom_edit
                    && let Ok((_, _, _, _, Some(mut sd), Some(mesh3d), Some(mut topo), _)) =
                        all_objs.get_mut(session.entity)
                {
                    if sd.nurbs.elevate_degree_v() {
                        sd.exact_eval = None;
                        sd.revision = sd.revision.wrapping_add(1);
                        rebuild_surface_entity_mesh(&sd, &mesh3d.0, &mut topo, &mut meshes);
                        cache_reset.0 = true;
                        tool.push_toast(
                            format!("Elevated V degree to {}", sd.nurbs.degree_v),
                            ShredderAccent::Green,
                        );
                    }
                }
                redraw.write(RequestRedraw);
            }
            SurfaceAction::ApplyRebuildSelected(ent) => {
                let lookup = build_lookup_from_all(&all_objs);
                if let Ok((_, _, _, _, Some(mut sd), Some(mesh3d), Some(mut topo), _)) =
                    all_objs.get_mut(ent)
                {
                    if let Some((new_nurbs, new_exact)) =
                        evaluate_surface_recipe(&sd.recipe, &lookup, true)
                    {
                        sd.nurbs = new_nurbs;
                        sd.exact_eval = new_exact;
                    }
                    sd.revision = sd.revision.wrapping_add(1);
                    rebuild_surface_entity_mesh(&sd, &mesh3d.0, &mut topo, &mut meshes);
                    cache_reset.0 = true;
                }
                redraw.write(RequestRedraw);
            }
            SurfaceAction::UpdateSelectedRecipe {
                entity,
                recipe,
                label,
            } => {
                let snap = capture_snapshot_from_all_objs(&all_objs, &tool);
                history.push_undo_labeled(snap, label);
                let lookup = build_lookup_from_all(&all_objs);
                if let Ok((_, _, _, _, Some(mut sd), Some(mesh3d), Some(mut topo), _)) =
                    all_objs.get_mut(entity)
                {
                    sd.recipe = recipe;
                    if let Some((new_nurbs, new_exact)) =
                        evaluate_surface_recipe(&sd.recipe, &lookup, true)
                    {
                        sd.nurbs = new_nurbs;
                        sd.exact_eval = new_exact;
                    }
                    sd.revision = sd.revision.wrapping_add(1);
                    rebuild_surface_entity_mesh(&sd, &mesh3d.0, &mut topo, &mut meshes);
                    cache_reset.0 = true;
                }
                redraw.write(RequestRedraw);
            }
            SurfaceAction::OpenStepExportModal => {
                wb.step_modal.open = true;
                redraw.write(RequestRedraw);
            }
            SurfaceAction::ExecuteStepExport { scope, unit } => {
                let mut export_list: Vec<(String, NurbsSurface, Option<ExactSurfaceEval>)> =
                    Vec::new();
                for (_, obj, tf, _, sd, _, _, _) in all_objs.iter() {
                    let Some(surf_data) = sd else { continue };
                    let include = match scope {
                        StepExportScope::SelectedSurfaces => obj.selected,
                        StepExportScope::VisibleSurfaces => obj.visible,
                    };
                    if !include {
                        continue;
                    }
                    let mut nurbs = surf_data.nurbs.clone();
                    let mut exact_eval = surf_data.exact_eval.clone();
                    if *tf != Transform::IDENTITY {
                        let m = tf.to_matrix();
                        for row in &mut nurbs.control_points {
                            for c in row.iter_mut() {
                                let p = m.transform_point3(Vec3::new(c[0], c[1], c[2]));
                                c[0] = p.x;
                                c[1] = p.y;
                                c[2] = p.z;
                            }
                        }
                        if let Some(ExactSurfaceEval::Variational(vs)) = exact_eval {
                            exact_eval = Some(ExactSurfaceEval::Variational(vs.transformed(m)));
                        }
                    }
                    export_list.push((obj.name.clone(), nurbs, exact_eval));
                }
                if export_list.is_empty() {
                    tool.push_toast(
                        format!("No {} available to export", scope.label().to_lowercase()),
                        ShredderAccent::Red,
                    );
                } else {
                    let refs: Vec<(String, &NurbsSurface, Option<&ExactSurfaceEval>)> = export_list
                        .iter()
                        .map(|(n, s, e)| (n.clone(), s, e.as_ref()))
                        .collect();
                    let step_ascii =
                        export_exact_surfaces_to_step_ap214(&refs, unit, "SHREDDER_Surfaces");
                    let file_name = format!(
                        "shredder_surfaces_{}.step",
                        unit.label()
                    );
                    step_channel.trigger_save(file_name, step_ascii, refs.len(), unit.label());
                    wb.step_modal.open = false;
                }
                redraw.write(RequestRedraw);
            }
        }
    }
}

#[derive(bevy::ecs::system::SystemParam)]
struct SurfaceSpawnAssets<'w, 's> {
    meshes: ResMut<'w, Assets<Mesh>>,
    std_materials: ResMut<'w, Assets<StandardMaterial>>,
    cad_materials: ResMut<'w, Assets<CadSurfaceMaterial>>,
    shared: Res<'w, CadSharedPrimitives>,
    hdri: Option<Res<'w, GlobalHdriState>>,
    seq: ResMut<'w, CadObjectSequence>,
    history: ResMut<'w, SceneHistory>,
    solids_q: Query<
        'w,
        's,
        (Entity, &'static CadSceneObject, &'static Transform, &'static CadTopology),
        (Without<SketchData>, Without<CadSurfaceData>, Without<DatumPlaneData>),
    >,
}

#[allow(clippy::type_complexity)]
fn capture_snapshot_from_split_queries(
    sketches_q: &Query<
        (Entity, &CadSceneObject, &Transform, &SketchData),
        (Without<CadSurfaceData>, Without<DatumPlaneData>),
    >,
    surfaces_q: &Query<
        (
            Entity,
            &mut CadSceneObject,
            &Transform,
            &mut CadSurfaceData,
            &Mesh3d,
            &mut CadTopology,
        ),
        (Without<SketchData>, Without<DatumPlaneData>),
    >,
    planes_q: &Query<
        (Entity, &CadSceneObject, &Transform, &DatumPlaneData),
        (Without<CadSurfaceData>, Without<SketchData>),
    >,
    solids_q: &Query<
        (Entity, &CadSceneObject, &Transform, &CadTopology),
        (Without<SketchData>, Without<CadSurfaceData>, Without<DatumPlaneData>),
    >,
    tool: &CadToolState,
) -> SceneSnapshot {
    let mut rows: Vec<(u64, CapturedObject)> = Vec::new();
    for (_, obj, tf, sk) in sketches_q.iter() {
        rows.push((
            obj.created_order,
            CapturedObject {
                obj: obj.clone(),
                transform: *tf,
                payload: CapturedPayload::Sketch(sk.clone()),
            },
        ));
    }
    for (_, obj, tf, sd, _, _) in surfaces_q.iter() {
        rows.push((
            obj.created_order,
            CapturedObject {
                obj: obj.clone(),
                transform: *tf,
                payload: CapturedPayload::NurbsSurface(sd.clone()),
            },
        ));
    }
    for (_, obj, tf, pl) in planes_q.iter() {
        rows.push((
            obj.created_order,
            CapturedObject {
                obj: obj.clone(),
                transform: *tf,
                payload: CapturedPayload::Plane(pl.clone()),
            },
        ));
    }
    for (_, obj, tf, topo) in solids_q.iter() {
        rows.push((
            obj.created_order,
            CapturedObject {
                obj: obj.clone(),
                transform: *tf,
                payload: CapturedPayload::Mesh(Arc::new(
                    topo.source_mesh
                        .clone()
                        .unwrap_or_else(crate::cad_sketch::build_empty_sketch_mesh),
                )),
            },
        ));
    }
    rows.sort_by_key(|(ord, _)| *ord);
    SceneSnapshot {
        objects: rows.into_iter().map(|(_, c)| c).collect(),
        mode: tool.mode,
        sketch_draft: tool.sketch_draft.clone(),
        plane_draft: tool.plane_draft.clone(),
        editing_created_order: None,
        ..Default::default()
    }
}

#[derive(bevy::ecs::system::SystemParam)]
struct SurfaceViewportInput<'w, 's> {
    gate: ResMut<'w, ViewportInputGate>,
    mouse: Res<'w, ButtonInput<MouseButton>>,
    keys: Res<'w, ButtonInput<KeyCode>>,
    time: Res<'w, Time>,
    cam_state: Res<'w, ViewportCameraState>,
    windows: Query<'w, 's, &'static Window>,
    cam_q: Query<'w, 's, (&'static Camera, &'static GlobalTransform), With<MainViewportCamera>>,
}

/// Closest parameter `s` along world line `origin + axis_dir * s` to a 3D camera ray.
fn ray_closest_axis_param(ray: &Ray3d, origin: Vec3, axis_dir: Vec3) -> f32 {
    let d1 = ray.direction.as_vec3().normalize_or(Vec3::NEG_Z);
    let d2 = axis_dir.normalize_or(Vec3::X);
    let r = ray.origin - origin;
    let b = d1.dot(d2);
    let denom = 1.0 - b * b;
    if denom.abs() < 1e-4 {
        return 0.0;
    }
    let c = d1.dot(r);
    let f = d2.dot(r);
    (f - b * c) / denom
}

fn cv_gizmo_axis_vec(axis: GizmoAxis) -> Option<Vec3> {
    match axis {
        GizmoAxis::X => Some(Vec3::X),
        GizmoAxis::Y => Some(Vec3::Y),
        GizmoAxis::Z => Some(Vec3::Z),
        GizmoAxis::Center => None,
    }
}

/// Auto-chains consecutive touching edges from the SAME sketch into composite loft section loops
/// (e.g., 4 edges of a rectangle or multi-segment open/closed spline loop) so Multisection Loft
/// continues cleanly through 2+ open or closed loops of different types!
fn merge_connected_loft_sections(
    raw: &[(Option<u64>, ContinuityOrder, f32, SampledCurveWithFrame)],
) -> (Vec<SampledCurveWithFrame>, Vec<ContinuityOrder>, Vec<f32>) {
    if raw.len() <= 2 {
        let curves = raw.iter().map(|r| r.3.clone()).collect();
        let conts = raw.iter().map(|r| r.1).collect();
        let signs = raw.iter().map(|r| r.2).collect();
        return (curves, conts, signs);
    }

    let mut groups: Vec<(Option<u64>, ContinuityOrder, f32, Vec<Vec3>)> = Vec::new();
    let merge_tol = 2.5e-2_f32;

    for (owner, cont, sign, curve) in raw {
        if curve.points.len() < 2 {
            continue;
        }
        let mut merged = false;
        if let Some(sk_id) = *owner
            && let Some(last) = groups.last_mut()
            && last.0 == Some(sk_id)
            && last.3.len() >= 2
        {
            let l_first = last.3[0];
            let l_last = *last.3.last().unwrap();
            let c_first = curve.points[0];
            let c_last = *curve.points.last().unwrap();

            // Do not merge if the previous group is already a closed loop
            if l_first.distance(l_last) > merge_tol {
                if l_last.distance(c_first) <= merge_tol {
                    last.3.extend_from_slice(&curve.points[1..]);
                    merged = true;
                } else if l_last.distance(c_last) <= merge_tol {
                    for &p in curve.points.iter().rev().skip(1) {
                        last.3.push(p);
                    }
                    merged = true;
                } else if l_first.distance(c_last) <= merge_tol {
                    let mut combined = curve.points.clone();
                    combined.extend_from_slice(&last.3[1..]);
                    last.3 = combined;
                    merged = true;
                } else if l_first.distance(c_first) <= merge_tol {
                    let mut combined: Vec<Vec3> = curve.points.iter().copied().rev().collect();
                    combined.extend_from_slice(&last.3[1..]);
                    last.3 = combined;
                    merged = true;
                }
            }
        }
        if !merged {
            groups.push((*owner, *cont, *sign, curve.points.clone()));
        }
    }

    // If grouping collapsed everything into 1 single section (e.g. user lofted 2 edges of same
    // sketch directly), keep the unmerged raw curves so 2-edge open lofts still succeed!
    if groups.len() < 2 {
        let curves = raw.iter().map(|r| r.3.clone()).collect();
        let conts = raw.iter().map(|r| r.1).collect();
        let signs = raw.iter().map(|r| r.2).collect();
        return (curves, conts, signs);
    }

    let mut out_curves = Vec::with_capacity(groups.len());
    let mut out_conts = Vec::with_capacity(groups.len());
    let mut out_signs = Vec::with_capacity(groups.len());
    for (_, cont, sign, pts) in groups {
        out_curves.push(SampledCurveWithFrame::from_points(pts));
        out_conts.push(cont);
        out_signs.push(sign);
    }
    (out_curves, out_conts, out_signs)
}

#[allow(clippy::type_complexity)]
fn recompute_datum_curve_preview_all(
    session: &mut DatumCurveOnSurfaceSession,
    all_objs: &Query<(
        Entity,
        &mut CadSceneObject,
        &Transform,
        Option<&mut SketchData>,
        Option<&mut CadSurfaceData>,
        Option<&Mesh3d>,
        Option<&mut CadTopology>,
        Option<&DatumPlaneData>,
    )>,
) {
    session.preview_curves.clear();
    let (Some(surf_e), Some(plane_e)) = (session.target_surface, session.target_plane) else {
        return;
    };
    let Ok((_, _, surf_tf, _, Some(surf_sd), _, _, _)) = all_objs.get(surf_e) else {
        return;
    };
    let Ok((_, _, _, _, _, _, _, Some(dp))) = all_objs.get(plane_e) else {
        return;
    };
    let (orig, rot) = dp.effective_frame();
    let norm = rot * Vec3::Z;
    session.preview_curves = intersect_cad_surface_with_plane(&surf_sd, surf_tf, orig, norm);
}

fn freedom_boundary_polyline(
    nurbs: &NurbsSurface,
    side: SurfaceBoundarySide,
    samples: usize,
) -> Vec<Vec3> {
    match side {
        SurfaceBoundarySide::U0 => nurbs.isoparm_polyline(true, 0.0, samples),
        SurfaceBoundarySide::U1 => nurbs.isoparm_polyline(true, 1.0, samples),
        SurfaceBoundarySide::V0 => nurbs.isoparm_polyline(false, 0.0, samples),
        SurfaceBoundarySide::V1 => nurbs.isoparm_polyline(false, 1.0, samples),
    }
}

fn dist_pt_to_seg_2d(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    let ab = b - a;
    let len2 = ab.length_sq();
    if len2 < 1e-6 {
        return p.distance(a);
    }
    let t = ((p - a).dot(ab) / len2).clamp(0.0, 1.0);
    p.distance(a + ab * t)
}

fn canonical_cage_edge(a: (usize, usize), b: (usize, usize)) -> (usize, usize, usize, usize) {
    if a <= b {
        (a.0, a.1, b.0, b.1)
    } else {
        (b.0, b.1, a.0, a.1)
    }
}

fn pick_freedom_cage_edge(
    cursor: Pos2,
    nurbs: &NurbsSurface,
    tf: &Transform,
    cam: &Camera,
    cam_gtf: &GlobalTransform,
    threshold_px: f32,
) -> Option<(usize, usize, usize, usize)> {
    let m = tf.to_matrix();
    let nu = nurbs.num_u();
    let nv = nurbs.num_v();
    let mut best_d = threshold_px;
    let mut best_edge: Option<(usize, usize, usize, usize)> = None;
    for i in 0..nu {
        for j in 0..nv {
            let Some(a) = project_world_to_screen(cam, cam_gtf, m.transform_point3(nurbs.cp_pos(i, j)))
            else {
                continue;
            };
            if i + 1 < nu
                && let Some(b) =
                    project_world_to_screen(cam, cam_gtf, m.transform_point3(nurbs.cp_pos(i + 1, j)))
            {
                let d = dist_pt_to_seg_2d(cursor, a, b);
                if d < best_d {
                    best_d = d;
                    best_edge = Some(canonical_cage_edge((i, j), (i + 1, j)));
                }
            }
            if j + 1 < nv
                && let Some(b) =
                    project_world_to_screen(cam, cam_gtf, m.transform_point3(nurbs.cp_pos(i, j + 1)))
            {
                let d = dist_pt_to_seg_2d(cursor, a, b);
                if d < best_d {
                    best_d = d;
                    best_edge = Some(canonical_cage_edge((i, j), (i, j + 1)));
                }
            }
        }
    }
    best_edge
}

fn pick_freedom_boundary_side(
    cursor: Pos2,
    nurbs: &NurbsSurface,
    tf: &Transform,
    cam: &Camera,
    cam_gtf: &GlobalTransform,
    threshold_px: f32,
) -> Option<SurfaceBoundarySide> {
    let m = tf.to_matrix();
    let mut best_d = threshold_px;
    let mut best_side: Option<SurfaceBoundarySide> = None;
    for side in SurfaceBoundarySide::ALL {
        let poly = freedom_boundary_polyline(nurbs, side, 24);
        let mut prev_sp: Option<Pos2> = None;
        for pt in poly {
            let wp = m.transform_point3(pt);
            let cur_sp = project_world_to_screen(cam, cam_gtf, wp);
            if let (Some(a), Some(b)) = (prev_sp, cur_sp) {
                let d = dist_pt_to_seg_2d(cursor, a, b);
                if d < best_d {
                    best_d = d;
                    best_side = Some(side);
                }
            }
            prev_sp = cur_sp;
        }
    }
    best_side
}

/// Evaluates the exact Sketch-Mode Polyline snapping engine (`resolve_priority_snap_full`)
/// for Freedom NURBS CV sculpting against all visible sketches, surfaces, solids, grid, and axes.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn compute_freedom_snap_hit(
    cursor: Pos2,
    ray: Ray3d,
    cam: &Camera,
    cam_gtf: &GlobalTransform,
    cam_fwd: Vec3,
    cam_state: &ViewportCameraState,
    masks: crate::cad_tools::SnapMasks,
    active_entity: Entity,
    moving_cvs: &[(usize, usize)],
    fallback_origin: Vec3,
    sketches_q: &Query<
        (Entity, &CadSceneObject, &Transform, &SketchData),
        (Without<CadSurfaceData>, Without<DatumPlaneData>),
    >,
    surfaces_q: &Query<
        (
            Entity,
            &mut CadSceneObject,
            &Transform,
            &mut CadSurfaceData,
            &Mesh3d,
            &mut CadTopology,
        ),
        (Without<SketchData>, Without<DatumPlaneData>),
    >,
    solids_q: &Query<
        (Entity, &CadSceneObject, &Transform, &CadTopology),
        (Without<SketchData>, Without<CadSurfaceData>, Without<DatumPlaneData>),
    >,
) -> SnapHit {
    let mut sketch_pts: Vec<Vec3> = Vec::new();
    let mut scene_verts: Vec<Vec3> = Vec::new();
    let mut scene_mesh_verts: Vec<Vec3> = Vec::new();
    let mut scene_edges: Vec<(Vec3, Vec3)> = Vec::new();
    let mut scene_tris: Vec<[Vec3; 3]> = Vec::new();

    // Unselected CVs of the active NURBS surface act as snap vertices
    if let Ok((_, _, tf, sd, _, _)) = surfaces_q.get(active_entity) {
        let m = tf.to_matrix();
        for i in 0..sd.nurbs.num_u() {
            for j in 0..sd.nurbs.num_v() {
                if !moving_cvs.contains(&(i, j)) {
                    sketch_pts.push(m.transform_point3(sd.nurbs.cp_pos(i, j)));
                }
            }
        }
    }

    // Visible sketch vertices & edges
    for (_, obj, tf, sk) in sketches_q.iter() {
        if !obj.visible {
            continue;
        }
        let m = tf.to_matrix();
        for &p in &sk.points {
            scene_verts.push(m.transform_point3(Vec3::from_array(p)));
        }
        let norm_l = sk.support.frame().map(|f| f.3).unwrap_or(Vec3::Z);
        for seg in sk.evaluated_segments_with_options(norm_l, 0.015, false) {
            if seg.is_construction {
                continue;
            }
            for w in seg.polyline.windows(2) {
                scene_edges.push((m.transform_point3(w[0]), m.transform_point3(w[1])));
            }
        }
    }

    // Other visible surfaces (boundary vertices/edges + triangles for Surface snap)
    for (ent, obj, tf, sd, _, topo) in surfaces_q.iter() {
        if !obj.visible || ent == active_entity {
            continue;
        }
        let m = tf.to_matrix();
        for poly in sd.boundary_polylines(20) {
            if let Some(&p0) = poly.first() {
                scene_verts.push(m.transform_point3(p0));
            }
            if let Some(&p1) = poly.last() {
                scene_verts.push(m.transform_point3(p1));
            }
            for w in poly.windows(2) {
                scene_edges.push((m.transform_point3(w[0]), m.transform_point3(w[1])));
            }
        }
        if masks.surface || masks.mesh_vertex {
            if let Some(mesh) = topo.source_mesh.as_ref()
                && let Some(pos_attr) = mesh.attribute(Mesh::ATTRIBUTE_POSITION).and_then(|a| a.as_float3())
            {
                if masks.mesh_vertex {
                    for p in pos_attr.iter().step_by((pos_attr.len() / 600).max(1)) {
                        scene_mesh_verts.push(m.transform_point3(Vec3::from_array(*p)));
                    }
                }
                if masks.surface && let Some(Indices::U32(inds)) = mesh.indices() {
                    for tri in inds.chunks_exact(3) {
                        scene_tris.push([
                            m.transform_point3(Vec3::from_array(pos_attr[tri[0] as usize])),
                            m.transform_point3(Vec3::from_array(pos_attr[tri[1] as usize])),
                            m.transform_point3(Vec3::from_array(pos_attr[tri[2] as usize])),
                        ]);
                    }
                }
            }
        }
    }

    // Visible solid/imported meshes
    if masks.surface || masks.mesh_vertex {
        for (_, obj, tf, topo) in solids_q.iter() {
            if !obj.visible {
                continue;
            }
            let m = tf.to_matrix();
            if let Some(mesh) = topo.source_mesh.as_ref()
                && let Some(pos_attr) = mesh.attribute(Mesh::ATTRIBUTE_POSITION).and_then(|a| a.as_float3())
            {
                if masks.mesh_vertex {
                    for p in pos_attr.iter().step_by((pos_attr.len() / 800).max(1)) {
                        scene_mesh_verts.push(m.transform_point3(Vec3::from_array(*p)));
                    }
                }
                if masks.surface && let Some(Indices::U32(inds)) = mesh.indices() {
                    for tri in inds.chunks_exact(3) {
                        scene_tris.push([
                            m.transform_point3(Vec3::from_array(pos_attr[tri[0] as usize])),
                            m.transform_point3(Vec3::from_array(pos_attr[tri[1] as usize])),
                            m.transform_point3(Vec3::from_array(pos_attr[tri[2] as usize])),
                        ]);
                    }
                }
            }
        }
    }

    let grid_params = (
        cam_state.active_grid_plane_mode(),
        visible_grid_step_for_scale(cam_state.active_grid_view_scale()),
    );
    resolve_priority_snap_full(
        cursor,
        ray,
        cam,
        cam_gtf,
        cam_fwd,
        masks,
        grid_params,
        &sketch_pts,
        &[],
        &[],
        &scene_verts,
        &scene_mesh_verts,
        &scene_edges,
        &scene_tris,
        &SketchPlaneSupport::None3D,
        fallback_origin,
    )
}

/// Interactive viewport handler for Surface Mode:
/// - Suppresses whole-object picking when picking split/boundary edges or editing Freedom CVs
/// - Suppresses whole-object transform gizmo during Freedom NURBS CV edit mode
/// - Dedicated 3D XYZ Move Gizmo on selected Freedom NURBS control vertices
/// - Double-click Freedom NURBS surface to enter CV edit mode
/// - Intelligent edge/guide picking (Blend, SuperSurface, Grid, Extrude, Revolve, Sweep, Split, Stitch)
/// - Curviline on Surface cursor drag -> compact cubic Bezier sketch
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn surface_viewport_interaction_system(
    mut commands: Commands,
    mut contexts: EguiContexts,
    mut wb: ResMut<SurfaceWorkbenchState>,
    mut tool: ResMut<CadToolState>,
    spawn_assets: SurfaceSpawnAssets,
    vp_input: SurfaceViewportInput,
    sketches_q: Query<
        (Entity, &CadSceneObject, &Transform, &SketchData),
        (Without<CadSurfaceData>, Without<DatumPlaneData>),
    >,
    mut surfaces_q: Query<
        (
            Entity,
            &mut CadSceneObject,
            &Transform,
            &mut CadSurfaceData,
            &Mesh3d,
            &mut CadTopology,
        ),
        (Without<SketchData>, Without<DatumPlaneData>),
    >,
    planes_q: Query<
        (Entity, &CadSceneObject, &Transform, &DatumPlaneData),
        (Without<CadSurfaceData>, Without<SketchData>),
    >,
    mut cache_reset: ResMut<OverlaySyncCacheReset>,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    let SurfaceSpawnAssets {
        mut meshes,
        mut std_materials,
        mut cad_materials,
        shared,
        hdri,
        mut seq,
        mut history,
        solids_q,
    } = spawn_assets;
    let SurfaceViewportInput {
        mut gate,
        mouse,
        keys,
        time: _time,
        cam_state,
        windows,
        cam_q,
    } = vp_input;

    // Only run Surface Mode viewport interaction when Surface Mode is active
    if tool.workspace_mode != WORKSPACE_MODE_SURFACE {
        gate.suppress_object_picking = false;
        gate.suppress_object_gizmo = false;
        wb.badges.clear();
        wb.hovered_edge = None;
        wb.hovered_edge_screen = None;
        return;
    }

    // Keep ViewportInputGate synchronized so whole-sketch selection never hijacks split-edge picking
    // and whole-surface transform gizmo never interferes with Freedom NURBS CV Move Gizmos!
    let in_freedom_edit = wb.freedom_edit.is_some();
    gate.suppress_object_gizmo = in_freedom_edit;
    gate.suppress_object_picking = in_freedom_edit
        || !(matches!(
            wb.tool,
            SurfaceToolKind::Select | SurfaceToolKind::FreedomNurbs
        ) || (wb.tool == SurfaceToolKind::BezierPatch && !wb.bezier_attach_edges));

    let Ok(win) = windows.single() else { return };
    let Ok((cam, cam_gtf)) = cam_q.single() else { return };
    let egui_wants = contexts
        .ctx_mut()
        .is_ok_and(|ctx| ctx.is_pointer_over_egui() || ctx.egui_wants_keyboard_input());
    let cursor_opt = win.cursor_position().map(|p| pos2(p.x, p.y));

    // Read-only lookup snapshot for edge picking & badge projection
    let mut sk_map = HashMap::new();
    for (_, obj, tf, sk) in sketches_q.iter() {
        sk_map.insert(
            obj.created_order,
            (obj.name.clone(), sk.clone(), *tf, obj.visible),
        );
    }
    let mut surf_map = HashMap::new();
    for (_, obj, tf, sd, _, _) in surfaces_q.iter() {
        surf_map.insert(
            obj.created_order,
            (obj.name.clone(), sd.clone(), *tf, obj.visible),
        );
    }
    let lookup = SceneEdgeLookup {
        sketches: sk_map,
        surfaces: surf_map,
    };

    // Update projected circular G0..G5 badges for either active draft OR currently selected parametric surface
    wb.badges.clear();
    let show_draft_badges = matches!(
        wb.tool,
        SurfaceToolKind::Blend
            | SurfaceToolKind::SuperSurface
            | SurfaceToolKind::Fill
            | SurfaceToolKind::Grid
            | SurfaceToolKind::MultisectionLoft
    ) && !wb.picked_edges.is_empty();
    if show_draft_badges {
        let mut new_badges = Vec::new();
        for (idx, eb) in wb.picked_edges.iter().enumerate() {
            if wb.tool == SurfaceToolKind::MultisectionLoft
                && idx > 0
                && idx + 1 < wb.picked_edges.len()
            {
                continue;
            }
            if let Some(c) = lookup.resolve_edge(&eb.source, eb.flip)
                && !c.points.is_empty()
            {
                let mid = c.points[c.points.len() / 2];
                if let Some(sp) = project_world_to_screen(cam, cam_gtf, mid) {
                    new_badges.push(ViewportContinuityBadge {
                        edge_index: idx,
                        world_pos: mid,
                        screen_pos: sp,
                        continuity: eb.continuity,
                        tangent_sign: eb.tangent_sign,
                        label: eb.display_label.clone(),
                        for_selected_entity: None,
                    });
                }
            }
        }
        wb.badges.extend(new_badges);
    } else if !in_freedom_edit {
        // Show Gn badges ONLY on the explicitly opened surface editor entity!
        if let Some(edit_ent) = wb.editing_surface_entity
            && let Ok((ent, obj, _, sd, _, _)) = surfaces_q.get(edit_ent)
            && obj.visible
        {
            let bindings: Vec<(usize, SurfaceEdgeBinding)> = match &sd.recipe {
                SurfaceRecipe::Blend { edge_a, edge_b, .. } => {
                    vec![(0, edge_a.clone()), (1, edge_b.clone())]
                }
                SurfaceRecipe::SuperSurface { edges, .. }
                | SurfaceRecipe::Fill { edges, .. }
                | SurfaceRecipe::Grid { edges, .. } => {
                    edges.iter().cloned().enumerate().collect()
                }
                SurfaceRecipe::MultisectionLoft {
                    sections,
                    closed_loft,
                    ..
                } if !closed_loft && sections.len() >= 2 => vec![
                    (0, sections[0].clone()),
                    (sections.len() - 1, sections[sections.len() - 1].clone()),
                ],
                _ => Vec::new(),
            };
            for (idx, eb) in bindings {
                if let Some(c) = lookup.resolve_edge(&eb.source, eb.flip)
                    && !c.points.is_empty()
                {
                    let mid = c.points[c.points.len() / 2];
                    if let Some(sp) = project_world_to_screen(cam, cam_gtf, mid) {
                        wb.badges.push(ViewportContinuityBadge {
                            edge_index: idx,
                            world_pos: mid,
                            screen_pos: sp,
                            continuity: eb.continuity,
                            tangent_sign: eb.tangent_sign,
                            label: eb.display_label.clone(),
                            for_selected_entity: Some(ent),
                        });
                    }
                }
            }
        }
    }

    if egui_wants || gate.pointer_over_ui || wb.gap_dialog.is_some() || wb.step_modal.open {
        wb.hovered_edge_screen = None;
        return;
    }

    // Keyboard shortcuts in Surface Mode
    let ctrl = keys.pressed(KeyCode::ControlLeft) || keys.pressed(KeyCode::ControlRight);
    let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);

    if keys.just_pressed(KeyCode::Escape) {
        if wb.tool == SurfaceToolKind::CurveOnSurface && wb.curve_on_surf.sliding {
            wb.curve_on_surf.sliding = false;
        } else if let Some(ref mut session) = wb.freedom_edit
            && let Some((_, orig_positions)) = session.grab_modal.take()
        {
            if let Ok((_, _, _, mut sd, mesh3d, mut topo)) = surfaces_q.get_mut(session.entity) {
                for ((i, j), p) in orig_positions {
                    sd.nurbs.set_cp_pos(i, j, p);
                }
                sd.sync_nurbs_cps_to_exact();
                sd.revision = sd.revision.wrapping_add(1);
                rebuild_surface_entity_mesh(&sd, &mesh3d.0, &mut topo, &mut meshes);
                cache_reset.0 = true;
            }
            tool.snap_hover = None;
        } else if wb.loop_cut.is_some() {
            wb.loop_cut = None;
        } else if wb.freedom_edit.is_some() {
            tool.snap_hover = None;
            wb.push_action(SurfaceAction::CancelFreedomEdit);
        } else {
            wb.clear_active_draft();
            wb.tool = SurfaceToolKind::Select;
        }
        redraw.write(RequestRedraw);
        return;
    }
    if keys.just_pressed(KeyCode::Enter) {
        if let Some(ref mut session) = wb.freedom_edit
            && session.grab_modal.is_some()
        {
            session.grab_modal = None;
            tool.snap_hover = None;
            redraw.write(RequestRedraw);
            return;
        }
        if wb.has_confirmable_operation() {
            wb.push_action(SurfaceAction::ConfirmActiveTool);
            redraw.write(RequestRedraw);
            return;
        }
    }

    // Freedom NURBS CV Edit shortcuts: Ctrl+R Loop Cut, E Extrude, G Grab Move (like Polyline in Sketch Mode!)
    if wb.freedom_edit.is_some() {
        if ctrl && keys.just_pressed(KeyCode::KeyR) {
            wb.push_action(SurfaceAction::FreedomToggleLoopCut);
            redraw.write(RequestRedraw);
            return;
        }
        if !ctrl && keys.just_pressed(KeyCode::KeyE) && wb.loop_cut.is_none() {
            wb.push_action(SurfaceAction::FreedomExtrudeSelected {
                side_override: None,
            });
            redraw.write(RequestRedraw);
            return;
        }
        if !ctrl && keys.just_pressed(KeyCode::KeyG) && wb.loop_cut.is_none() {
            let start_grab = if let Some(ref session) = wb.freedom_edit
                && session.grab_modal.is_none()
                && !session.selected_cvs.is_empty()
                && let Ok((_, _, tf, sd, _, _)) = surfaces_q.get(session.entity)
            {
                let lock_mask = sd.locked_cv_mask();
                let m = tf.to_matrix();
                let mut sum = Vec3::ZERO;
                let mut starts = Vec::new();
                for &(i, j) in &session.selected_cvs {
                    if i < sd.nurbs.num_u()
                        && j < sd.nurbs.num_v()
                        && !lock_mask.get(i).and_then(|r| r.get(j)).copied().unwrap_or(false)
                    {
                        let p = sd.nurbs.cp_pos(i, j);
                        sum += m.transform_point3(p);
                        starts.push(((i, j), p));
                    }
                }
                if !starts.is_empty() {
                    Some((sum / starts.len() as f32, starts))
                } else {
                    None
                }
            } else {
                None
            };
            if let Some((centroid_w, starts)) = start_grab {
                let pre_snap = capture_snapshot_from_split_queries(
                    &sketches_q,
                    &surfaces_q,
                    &planes_q,
                    &solids_q,
                    &tool,
                );
                history.push_undo_labeled(pre_snap, "Grab Move Surface CVs");
                if let Some(ref mut session) = wb.freedom_edit {
                    session.grab_modal = Some((centroid_w, starts));
                }
                redraw.write(RequestRedraw);
                return;
            }
        }
        if (keys.just_pressed(KeyCode::KeyX) || keys.just_pressed(KeyCode::KeyU) || keys.just_pressed(KeyCode::KeyV))
            && let Some(ref mut lc) = wb.loop_cut
        {
            lc.is_u = if keys.just_pressed(KeyCode::KeyU) {
                true
            } else if keys.just_pressed(KeyCode::KeyV) {
                false
            } else {
                !lc.is_u
            };
            if let Ok((_, _, _, sd, _, _)) = surfaces_q.get(lc.surface_entity) {
                lc.curve_pts = sd.nurbs.isoparm_polyline(lc.is_u, lc.param, 28);
            }
            redraw.write(RequestRedraw);
            return;
        }
    }

    let Some(cursor) = cursor_opt else { return };
    let ray_opt = cam.viewport_to_world(cam_gtf, Vec2::new(cursor.x, cursor.y)).ok();
    let cam_pos = cam_gtf.translation();
    let cam_fwd = cam_gtf.rotation() * Vec3::NEG_Z;
    let win_h = win.height().max(120.0);

    // -------------------------------------------------------------------------
    // EXPLICIT FREEDOM NURBS CV EDIT SESSION (Polyline-style: Snapping + Box Select
    // + Boundary Edge-Side Extrude Selection + G Modal Grab + 3D XYZ Move Gizmo)
    // -------------------------------------------------------------------------
    if wb.freedom_edit.is_some() {
        wb.hovered_edge = None;
        wb.hovered_edge_screen = None;
        let ent = wb.freedom_edit.as_ref().unwrap().entity;

        // 1. Interactive Ctrl+R Loop Cut preview & confirm on click
        if let Some(ref mut lc) = wb.loop_cut {
            tool.snap_hover = None;
            if let (Some(ray), Ok((_, _, tf, sd, _, topo))) = (ray_opt, surfaces_q.get(ent))
                && let Some((_, hit)) = raycast_surface_mesh(&ray, topo, tf)
            {
                let local_hit = tf.to_matrix().inverse().transform_point3(hit);
                let (u, v, _, _) = sd.nurbs.closest_uv(local_hit);
                let p = if lc.is_u { u } else { v }.clamp(0.05, 0.95);
                lc.param = p;
                lc.curve_pts = sd.nurbs.isoparm_polyline(lc.is_u, p, 28);
                redraw.write(RequestRedraw);
            }
            if mouse.just_pressed(MouseButton::Left) {
                let lc_is_u = lc.is_u;
                let lc_param = lc.param;
                let pre_snap = capture_snapshot_from_split_queries(
                    &sketches_q,
                    &surfaces_q,
                    &planes_q,
                    &solids_q,
                    &tool,
                );
                if let Ok((_, _, _, mut sd, mesh3d, mut topo)) = surfaces_q.get_mut(ent) {
                    let ok = if lc_is_u {
                        sd.nurbs.insert_knot_u(lc_param)
                    } else {
                        sd.nurbs.insert_knot_v(lc_param)
                    };
                    if ok {
                        history.push_undo_labeled(pre_snap, "Freedom NURBS Loop Cut");
                        sd.exact_eval = None;
                        sd.revision = sd.revision.wrapping_add(1);
                        rebuild_surface_entity_mesh(&sd, &mesh3d.0, &mut topo, &mut meshes);
                        cache_reset.0 = true;
                        tool.push_toast(
                            format!(
                                "Inserted {} Loop Cut at {:.2} ({}x{} CVs)",
                                if lc_is_u { "U" } else { "V" },
                                lc_param,
                                sd.nurbs.num_u(),
                                sd.nurbs.num_v()
                            ),
                            ShredderAccent::Green,
                        );
                    }
                }
                wb.loop_cut = None;
                redraw.write(RequestRedraw);
            }
            return;
        }

        // 1b. Active `G` Modal Grab-Move with full Sketch-Mode Polyline Snapping!
        let active_grab = wb
            .freedom_edit
            .as_ref()
            .and_then(|s| s.grab_modal.clone());
        if let Some((origin_w, start_positions)) = active_grab {
            if mouse.just_pressed(MouseButton::Right) {
                if let Ok((_, _, _, mut sd, mesh3d, mut topo)) = surfaces_q.get_mut(ent) {
                    for ((i, j), p) in start_positions {
                        sd.nurbs.set_cp_pos(i, j, p);
                    }
                    sd.sync_nurbs_cps_to_exact();
                    sd.revision = sd.revision.wrapping_add(1);
                    rebuild_surface_entity_mesh(&sd, &mesh3d.0, &mut topo, &mut meshes);
                    cache_reset.0 = true;
                }
                if let Some(ref mut s) = wb.freedom_edit {
                    s.grab_modal = None;
                }
                tool.snap_hover = None;
                redraw.write(RequestRedraw);
                return;
            }
            if mouse.just_pressed(MouseButton::Left) {
                if let Some(ref mut s) = wb.freedom_edit {
                    s.grab_modal = None;
                }
                tool.snap_hover = None;
                redraw.write(RequestRedraw);
                return;
            }
            if let Some(ray) = ray_opt {
                let moving_ids: Vec<(usize, usize)> =
                    start_positions.iter().map(|&(ij, _)| ij).collect();
                let snap_hit = compute_freedom_snap_hit(
                    cursor,
                    ray,
                    cam,
                    cam_gtf,
                    cam_fwd,
                    &cam_state,
                    tool.snap_masks,
                    ent,
                    &moving_ids,
                    origin_w,
                    &sketches_q,
                    &surfaces_q,
                    &solids_q,
                );
                let target_world = if snap_hit.kind != SnapKind::Plane {
                    tool.snap_hover = Some(snap_hit);
                    snap_hit.world_pos
                } else {
                    tool.snap_hover = None;
                    let mut p = snap_hit.world_pos;
                    if shift {
                        let d = p - origin_w;
                        p = origin_w
                            + Vec3::new(
                                (d.x / 0.25).round() * 0.25,
                                (d.y / 0.25).round() * 0.25,
                                (d.z / 0.25).round() * 0.25,
                            );
                    }
                    p
                };
                let delta_world = target_world - origin_w;
                if let Ok((_, _, tf, mut sd, mesh3d, mut topo)) = surfaces_q.get_mut(ent) {
                    let delta_local = tf.to_matrix().inverse().transform_vector3(delta_world);
                    let lock_mask = sd.locked_cv_mask();
                    let mut moved_any = false;
                    for &((i, j), start_p) in &start_positions {
                        if lock_mask.get(i).and_then(|r| r.get(j)).copied().unwrap_or(false) {
                            continue;
                        }
                        sd.nurbs.set_cp_pos(i, j, start_p + delta_local);
                        moved_any = true;
                    }
                    if moved_any {
                        sd.sync_nurbs_cps_to_exact();
                        sd.revision = sd.revision.wrapping_add(1);
                        rebuild_surface_entity_mesh(&sd, &mesh3d.0, &mut topo, &mut meshes);
                        cache_reset.0 = true;
                        redraw.write(RequestRedraw);
                    }
                }
            }
            return;
        }

        // 2. Active 3D XYZ Gizmo Drag on selected CVs (with full Polyline Snapping!)
        let active_drag = wb
            .freedom_edit
            .as_ref()
            .and_then(|s| s.gizmo_drag.clone());
        if let Some(drag) = active_drag {
            if mouse.pressed(MouseButton::Left) {
                if let Some(ray) = ray_opt {
                    let moving_ids: Vec<(usize, usize)> =
                        drag.start_positions.iter().map(|&(ij, _)| ij).collect();
                    let snap_opt = if tool.snap_masks.any_active() {
                        let sh = compute_freedom_snap_hit(
                            cursor,
                            ray,
                            cam,
                            cam_gtf,
                            cam_fwd,
                            &cam_state,
                            tool.snap_masks,
                            ent,
                            &moving_ids,
                            drag.origin_world,
                            &sketches_q,
                            &surfaces_q,
                            &solids_q,
                        );
                        if sh.kind != SnapKind::Plane {
                            tool.snap_hover = Some(sh);
                            Some(sh)
                        } else {
                            tool.snap_hover = None;
                            None
                        }
                    } else {
                        tool.snap_hover = None;
                        None
                    };

                    if let Ok((_, _, tf, mut sd, mesh3d, mut topo)) = surfaces_q.get_mut(ent) {
                        let delta_world_opt = if let Some(axis_dir) = cv_gizmo_axis_vec(drag.axis) {
                            let mut dist = if let Some(sh) = snap_opt {
                                (sh.world_pos - drag.origin_world).dot(axis_dir)
                            } else {
                                let s_now = ray_closest_axis_param(&ray, drag.origin_world, axis_dir);
                                s_now - drag.start_axis_param
                            };
                            if shift && snap_opt.is_none() {
                                dist = (dist / 0.25).round() * 0.25;
                            }
                            Some(axis_dir * dist)
                        } else if let Some(sh) = snap_opt {
                            Some(sh.world_pos - drag.origin_world)
                        } else {
                            let denom = ray.direction.dot(drag.drag_plane_normal);
                            if denom.abs() > 1e-4 {
                                let t = (drag.origin_world - ray.origin)
                                    .dot(drag.drag_plane_normal)
                                    / denom;
                                if t > 0.0 {
                                    let mut d = (ray.origin + ray.direction * t) - drag.start_hit;
                                    if shift {
                                        d = Vec3::new(
                                            (d.x / 0.25).round() * 0.25,
                                            (d.y / 0.25).round() * 0.25,
                                            (d.z / 0.25).round() * 0.25,
                                        );
                                    }
                                    Some(d)
                                } else {
                                    None
                                }
                            } else {
                                None
                            }
                        };

                        if let Some(delta_world) = delta_world_opt {
                            let delta_local = tf.to_matrix().inverse().transform_vector3(delta_world);
                            let lock_mask = sd.locked_cv_mask();
                            let mut moved_any = false;
                            for &((i, j), start_p) in &drag.start_positions {
                                if lock_mask.get(i).and_then(|r| r.get(j)).copied().unwrap_or(false) {
                                    continue;
                                }
                                sd.nurbs.set_cp_pos(i, j, start_p + delta_local);
                                moved_any = true;
                            }
                            if moved_any {
                                // Sync directly into preserved trimmed Variational surface (keeps split/N-sided boundary intact!)
                                sd.sync_nurbs_cps_to_exact();
                                sd.revision = sd.revision.wrapping_add(1);
                                rebuild_surface_entity_mesh(&sd, &mesh3d.0, &mut topo, &mut meshes);
                                cache_reset.0 = true;
                                redraw.write(RequestRedraw);
                            }
                        }
                    }
                }
            } else {
                if let Some(ref mut s) = wb.freedom_edit {
                    s.gizmo_drag = None;
                }
                tool.snap_hover = None;
                redraw.write(RequestRedraw);
            }
            return;
        }

        // 2b. Active Box Selection Marquee Drag (just like Polyline in Sketch Mode!)
        let active_box = wb
            .freedom_edit
            .as_ref()
            .and_then(|s| s.box_select_start);
        if let Some(start_px) = active_box {
            if mouse.pressed(MouseButton::Left) {
                if let Some(ref mut s) = wb.freedom_edit {
                    s.box_select_current = Some(cursor);
                }
                redraw.write(RequestRedraw);
            } else {
                let end_px = cursor;
                let dragged = start_px.distance(end_px) > 5.0;
                if let Ok((_, _, tf, sd, _, _)) = surfaces_q.get(ent)
                    && let Some(ref mut session) = wb.freedom_edit
                {
                    session.box_select_start = None;
                    session.box_select_current = None;
                    if dragged {
                        let min_x = start_px.x.min(end_px.x);
                        let max_x = start_px.x.max(end_px.x);
                        let min_y = start_px.y.min(end_px.y);
                        let max_y = start_px.y.max(end_px.y);
                        let m = tf.to_matrix();
                        let lock_mask = sd.locked_cv_mask();
                        if !shift {
                            session.selected_cvs.clear();
                            session.selected_extrude_side = None;
                        }
                        for i in 0..sd.nurbs.num_u() {
                            for j in 0..sd.nurbs.num_v() {
                                if lock_mask.get(i).and_then(|r| r.get(j)).copied().unwrap_or(false) {
                                    continue;
                                }
                                let wp = m.transform_point3(sd.nurbs.cp_pos(i, j));
                                if let Some(sp) = project_world_to_screen(cam, cam_gtf, wp)
                                    && sp.x >= min_x
                                    && sp.x <= max_x
                                    && sp.y >= min_y
                                    && sp.y <= max_y
                                    && !session.selected_cvs.contains(&(i, j))
                                {
                                    session.selected_cvs.push((i, j));
                                }
                            }
                        }
                    } else if !shift {
                        session.selected_cvs.clear();
                        session.selected_extrude_side = None;
                        session.gizmo_hover = None;
                    }
                }
                redraw.write(RequestRedraw);
            }
            return;
        }

        // 3. Compute CV Gizmo centroid, hover axis, and hovered U0/U1/V0/V1 boundary edge
        tool.snap_hover = None;
        let mut gizmo_origin_world: Option<Vec3> = None;
        if let Ok((_, _, tf, sd, _, _)) = surfaces_q.get(ent)
            && let Some(ref mut session) = wb.freedom_edit
        {
            let m = tf.to_matrix();
            let lock_mask = sd.locked_cv_mask();
            if !session.selected_cvs.is_empty() {
                let mut sum = Vec3::ZERO;
                let mut cnt = 0.0_f32;
                for &(i, j) in &session.selected_cvs {
                    if i < sd.nurbs.num_u()
                        && j < sd.nurbs.num_v()
                        && !lock_mask.get(i).and_then(|r| r.get(j)).copied().unwrap_or(false)
                    {
                        sum += m.transform_point3(sd.nurbs.cp_pos(i, j));
                        cnt += 1.0;
                    }
                }
                if cnt > 0.0 {
                    let origin = sum / cnt;
                    gizmo_origin_world = Some(origin);
                    let px_w = world_per_pixel_at(
                        origin,
                        cam_pos,
                        cam_fwd,
                        cam_state.orthographic,
                        cam_state.distance,
                        win_h,
                    );
                    let next_hov = pick_gizmo_axis(
                        cursor,
                        origin,
                        (px_w * 64.0).max(1e-4),
                        cam,
                        cam_gtf,
                    );
                    if next_hov != session.gizmo_hover {
                        session.gizmo_hover = next_hov;
                        redraw.write(RequestRedraw);
                    }
                } else if session.gizmo_hover.is_some() {
                    session.gizmo_hover = None;
                }
            } else if session.gizmo_hover.is_some() {
                session.gizmo_hover = None;
            }

            let next_edge_hov = if session.gizmo_hover.is_none() {
                pick_freedom_boundary_side(cursor, &sd.nurbs, tf, cam, cam_gtf, 10.0)
            } else {
                None
            };
            if next_edge_hov != session.hovered_boundary_side {
                session.hovered_boundary_side = next_edge_hov;
                redraw.write(RequestRedraw);
            }
            let next_cage_hov = if session.gizmo_hover.is_none() {
                pick_freedom_cage_edge(cursor, &sd.nurbs, tf, cam, cam_gtf, 9.0)
            } else {
                None
            };
            if next_cage_hov != session.hovered_cage_edge {
                session.hovered_cage_edge = next_cage_hov;
                redraw.write(RequestRedraw);
            }
        }

        // 4. Left Click: start 3D XYZ Gizmo drag -> else pick CV -> else pick Cage Edge (for Crease/Edit) -> else Boundary Edge Side -> else Box Selection!
        if mouse.just_pressed(MouseButton::Left) {
            let gizmo_start_info = if let Some(ref session) = wb.freedom_edit
                && let (Some(axis), Some(origin_w), Some(ray)) =
                    (session.gizmo_hover, gizmo_origin_world, ray_opt)
                && let Ok((_, _, _, sd, _, _)) = surfaces_q.get(ent)
            {
                let lock_mask = sd.locked_cv_mask();
                let start_positions: Vec<((usize, usize), Vec3)> = session
                    .selected_cvs
                    .iter()
                    .filter(|&&(i, j)| {
                        i < sd.nurbs.num_u()
                            && j < sd.nurbs.num_v()
                            && !lock_mask.get(i).and_then(|r| r.get(j)).copied().unwrap_or(false)
                    })
                    .map(|&(i, j)| ((i, j), sd.nurbs.cp_pos(i, j)))
                    .collect();
                if start_positions.is_empty() {
                    None
                } else {
                    Some((axis, origin_w, ray, start_positions))
                }
            } else {
                None
            };

            if let Some((axis, origin_w, ray, start_positions)) = gizmo_start_info {
                let pre_snap = capture_snapshot_from_split_queries(
                    &sketches_q,
                    &surfaces_q,
                    &planes_q,
                    &solids_q,
                    &tool,
                );
                history.push_undo_labeled(pre_snap, "Move Surface CVs");
                let start_axis_param = cv_gizmo_axis_vec(axis)
                    .map(|dir| ray_closest_axis_param(&ray, origin_w, dir))
                    .unwrap_or(0.0);
                let plane_n = (-cam_fwd).normalize_or(Vec3::Z);
                let denom = ray.direction.dot(plane_n);
                let start_hit = if denom.abs() > 1e-4 {
                    let t = (origin_w - ray.origin).dot(plane_n) / denom;
                    ray.origin + ray.direction * t.max(0.0)
                } else {
                    origin_w
                };
                if let Some(ref mut session) = wb.freedom_edit {
                    session.gizmo_drag = Some(FreedomCvGizmoDrag {
                        axis,
                        origin_world: origin_w,
                        start_positions,
                        drag_plane_normal: plane_n,
                        start_hit,
                        start_axis_param,
                    });
                }
                redraw.write(RequestRedraw);
                return;
            }

            if let Ok((_, _, tf, sd, _, _)) = surfaces_q.get(ent)
                && let Some(ref mut session) = wb.freedom_edit
            {
                // First try picking nearest Control Vertex within 11 px
                let m = tf.to_matrix();
                let mut best_d = 11.0_f32;
                let mut hit_cv: Option<(usize, usize)> = None;
                for i in 0..sd.nurbs.num_u() {
                    for j in 0..sd.nurbs.num_v() {
                        let wp = m.transform_point3(sd.nurbs.cp_pos(i, j));
                        if let Some(sp) = project_world_to_screen(cam, cam_gtf, wp) {
                            let d = sp.distance(cursor);
                            if d < best_d {
                                best_d = d;
                                hit_cv = Some((i, j));
                            }
                        }
                    }
                }
                if let Some(ij) = hit_cv {
                    let v_crease = match &sd.recipe {
                        SurfaceRecipe::FreedomNurbs { vertex_creases, .. }
                        | SurfaceRecipe::BezierPatch { vertex_creases, .. } => vertex_creases
                            .iter()
                            .find(|&&(cv, _)| cv == ij)
                            .map(|&(_, s)| s)
                            .unwrap_or(0.0),
                        _ => 0.0,
                    };
                    if sd.is_cv_locked(ij.0, ij.1) {
                        tool.push_toast(
                            "Boundary CV is locked — disable Boundary Lock in inspector to move",
                            ShredderAccent::Blue,
                        );
                    } else if shift {
                        if let Some(pos) = session.selected_cvs.iter().position(|&c| c == ij) {
                            session.selected_cvs.remove(pos);
                        } else {
                            session.selected_cvs.push(ij);
                        }
                        session.active_crease = v_crease;
                    } else {
                        session.selected_cvs = vec![ij];
                        session.selected_cage_edges.clear();
                        session.selected_extrude_side = None;
                        session.active_crease = v_crease;
                    }
                    redraw.write(RequestRedraw);
                } else if let Some(cage_edge) = session.hovered_cage_edge {
                    let e_crease = match &sd.recipe {
                        SurfaceRecipe::FreedomNurbs { edge_creases, .. }
                        | SurfaceRecipe::BezierPatch { edge_creases, .. } => edge_creases
                            .iter()
                            .find(|&&(ek, _)| ek == cage_edge)
                            .map(|&(_, s)| s)
                            .unwrap_or(0.0),
                        _ => 0.0,
                    };
                    let (p0, p1) = ((cage_edge.0, cage_edge.1), (cage_edge.2, cage_edge.3));
                    if shift {
                        if let Some(pos) = session.selected_cage_edges.iter().position(|&e| e == cage_edge)
                        {
                            session.selected_cage_edges.remove(pos);
                        } else {
                            session.selected_cage_edges.push(cage_edge);
                        }
                        for p in [p0, p1] {
                            if !sd.is_cv_locked(p.0, p.1) && !session.selected_cvs.contains(&p) {
                                session.selected_cvs.push(p);
                            }
                        }
                    } else {
                        session.selected_cage_edges = vec![cage_edge];
                        session.selected_cvs = [p0, p1]
                            .into_iter()
                            .filter(|&(i, j)| !sd.is_cv_locked(i, j))
                            .collect();
                        session.selected_extrude_side = session.hovered_boundary_side;
                    }
                    session.active_crease = e_crease;
                    redraw.write(RequestRedraw);
                } else if let Some(side) = session.hovered_boundary_side {
                    // Clicked directly on a U0/U1/V0/V1 boundary edge -> select that side for Extrude (E)!
                    wb.push_action(SurfaceAction::FreedomSelectBoundarySide(side));
                    redraw.write(RequestRedraw);
                } else {
                    // Empty space click/drag -> Box Selection Marquee!
                    session.box_select_start = Some(cursor);
                    session.box_select_current = Some(cursor);
                    redraw.write(RequestRedraw);
                }
            }
        }
        return;
    }

    match wb.tool {
        SurfaceToolKind::Blend
        | SurfaceToolKind::SuperSurface
        | SurfaceToolKind::Fill
        | SurfaceToolKind::BezierPatch
        | SurfaceToolKind::Stretch
        | SurfaceToolKind::MultisectionLoft
        | SurfaceToolKind::Grid
        | SurfaceToolKind::Extrude
        | SurfaceToolKind::Revolve
        | SurfaceToolKind::Sweep => {
            if wb.tool == SurfaceToolKind::BezierPatch && !wb.bezier_attach_edges {
                wb.hovered_edge = None;
                wb.hovered_edge_screen = None;
                wb.last_click_surface = None;
                return;
            }
            let split_polylines = wb.pick_slot != SurfacePickSlot::GuideRail
                && matches!(
                    wb.tool,
                    SurfaceToolKind::Blend
                        | SurfaceToolKind::SuperSurface
                        | SurfaceToolKind::Fill
                        | SurfaceToolKind::Grid
                        | SurfaceToolKind::Stretch
                        | SurfaceToolKind::BezierPatch
                );
            wb.hovered_edge =
                pick_visible_surface_edge(cursor, cam, cam_gtf, &lookup, false, split_polylines);
            wb.hovered_edge_screen = wb
                .hovered_edge
                .as_ref()
                .map(|(_, _, lbl)| (cursor, lbl.clone()));
            if wb.hovered_edge.is_some() {
                redraw.write(RequestRedraw);
            }
            if mouse.just_pressed(MouseButton::Left) {
                let effective_slot = if wb.tool == SurfaceToolKind::Grid {
                    wb.pick_slot
                } else if matches!(
                    wb.tool,
                    SurfaceToolKind::SuperSurface
                        | SurfaceToolKind::Fill
                        | SurfaceToolKind::MultisectionLoft
                ) {
                    if wb.pick_slot == SurfacePickSlot::VCurve {
                        SurfacePickSlot::Boundary
                    } else {
                        wb.pick_slot
                    }
                } else {
                    SurfacePickSlot::Boundary
                };
                match effective_slot {
                    SurfacePickSlot::Boundary => {
                        if let Some((src, _, label)) = wb.hovered_edge.clone() {
                            if let Some(pos) = wb.picked_edges.iter().position(|e| e.source == src) {
                                wb.picked_edges.remove(pos);
                            } else {
                                // Standalone sketches (including Datum Plane sketches) default to G0
                                // so there is zero phantom bending; surface edges default to smooth G1!
                                let default_cont = match src {
                                    SurfaceEdgeSource::SketchCurve { .. } => ContinuityOrder::G0,
                                    SurfaceEdgeSource::SurfaceBoundary { .. }
                                    | SurfaceEdgeSource::SurfaceTrimEdge { .. } => {
                                        ContinuityOrder::G1
                                    }
                                };
                                let max_edges = match wb.tool {
                                    SurfaceToolKind::Extrude | SurfaceToolKind::Revolve => 1,
                                    SurfaceToolKind::Blend | SurfaceToolKind::Sweep => 2,
                                    SurfaceToolKind::Stretch | SurfaceToolKind::BezierPatch => 4,
                                    SurfaceToolKind::MultisectionLoft => 32,
                                    SurfaceToolKind::Grid => 24,
                                    _ => 24,
                                };
                                if wb.picked_edges.len() < max_edges {
                                    wb.picked_edges.push(SurfaceEdgeBinding {
                                        source: src,
                                        continuity: default_cont,
                                        tension: 1.0,
                                        flip: false,
                                        tangent_sign: 1.0,
                                        display_label: label,
                                    });
                                } else if max_edges == 1 {
                                    // Clicking a new edge in Extrude/Revolve replaces the active profile cleanly
                                    wb.picked_edges[0] = SurfaceEdgeBinding {
                                        source: src,
                                        continuity: default_cont,
                                        tension: 1.0,
                                        flip: false,
                                        tangent_sign: 1.0,
                                        display_label: label,
                                    };
                                } else {
                                    tool.push_toast(
                                        format!(
                                            "{} accepts up to {max_edges} edges",
                                            wb.tool.label()
                                        ),
                                        ShredderAccent::Blue,
                                    );
                                }
                            }
                            wb.assume_connected_gaps = false;
                            wb.preview_dirty = true;
                            redraw.write(RequestRedraw);
                        }
                    }
                    SurfacePickSlot::VCurve => {
                        if let Some((src, _, label)) = wb.hovered_edge.clone() {
                            if let Some(pos) = wb.picked_v_edges.iter().position(|e| e.source == src) {
                                wb.picked_v_edges.remove(pos);
                            } else if wb.picked_v_edges.len() < 24 {
                                wb.picked_v_edges.push(SurfaceEdgeBinding {
                                    source: src,
                                    continuity: ContinuityOrder::G0,
                                    tension: 1.0,
                                    flip: false,
                                    tangent_sign: 1.0,
                                    display_label: label,
                                });
                            }
                            wb.preview_dirty = true;
                            redraw.write(RequestRedraw);
                        }
                    }
                    SurfacePickSlot::GuideRail => {
                        if let Some((src, _, label)) = wb.hovered_edge.clone() {
                            if let Some(pos) =
                                wb.picked_guide_rails.iter().position(|(s, _, _)| *s == src)
                            {
                                wb.picked_guide_rails.remove(pos);
                            } else {
                                wb.picked_guide_rails.push((src, label, 1.0));
                            }
                            wb.preview_dirty = true;
                            redraw.write(RequestRedraw);
                        }
                    }
                    SurfacePickSlot::GuidePoint => {
                        if let Some(gp) = pick_visible_sketch_point(cursor, cam, cam_gtf, &lookup) {
                            wb.picked_guide_points.push(gp);
                            wb.preview_dirty = true;
                            redraw.write(RequestRedraw);
                        }
                    }
                }
            }
        }
        SurfaceToolKind::CurveOnSurface => {
            wb.hovered_edge = None;
            wb.hovered_edge_screen = None;
            let Some(ray) = ray_opt else { return };

            // Quick direction flip via U/V keys or Right-Click (Blender Loop-Cut style!)
            if keys.just_pressed(KeyCode::KeyU) {
                wb.curve_on_surf.direction_mode = IsoSlideDirection::U;
                wb.curve_on_surf.active_is_u = true;
                redraw.write(RequestRedraw);
            } else if keys.just_pressed(KeyCode::KeyV) {
                wb.curve_on_surf.direction_mode = IsoSlideDirection::V;
                wb.curve_on_surf.active_is_u = false;
                redraw.write(RequestRedraw);
            } else if mouse.just_pressed(MouseButton::Right) {
                let next_is_u = !wb.curve_on_surf.active_is_u;
                wb.curve_on_surf.active_is_u = next_is_u;
                wb.curve_on_surf.direction_mode = if next_is_u {
                    IsoSlideDirection::U
                } else {
                    IsoSlideDirection::V
                };
                redraw.write(RequestRedraw);
            }

            if wb.curve_on_surf.sliding {
                // Active Blender Loop-Cut slide locked onto `target_entity`!
                if mouse.pressed(MouseButton::Left) {
                    if let Some(target_e) = wb.curve_on_surf.target_entity
                        && let Ok((_, _, tf, sd, _, topo)) = surfaces_q.get(target_e)
                    {
                        let hit_world_opt = raycast_surface_mesh(&ray, topo, tf)
                            .map(|(_, p)| p)
                            .or_else(|| {
                                // Smooth plane fallback if cursor momentarily drifts outside silhouette
                                let p0 = wb.curve_on_surf.hover_pos?;
                                let n0 = wb.curve_on_surf.hover_normal.unwrap_or(Vec3::Z);
                                let denom = ray.direction.dot(n0);
                                if denom.abs() > 1e-4 {
                                    let t = (p0 - ray.origin).dot(n0) / denom;
                                    (t > 0.0).then(|| ray.origin + ray.direction * t)
                                } else {
                                    None
                                }
                            });
                        if let Some(hit_w) = hit_world_opt {
                            let (uv, pos, norm, _) = sd.closest_uv_world(hit_w, tf);
                            let is_u = wb.curve_on_surf.active_is_u;
                            let mut param = if is_u { uv.x } else { uv.y }.clamp(0.008, 0.992);
                            if shift {
                                param = ((param / 0.05).round() * 0.05).clamp(0.05, 0.95);
                            }
                            let (pts, nrms, closed) =
                                sd.extract_isoparm_world(is_u, param, uv, tf, 56);
                            if pts.len() >= 2 {
                                wb.curve_on_surf.param = param;
                                wb.curve_on_surf.cursor_uv = uv;
                                wb.curve_on_surf.hover_pos = Some(pos);
                                wb.curve_on_surf.hover_normal = Some(norm);
                                wb.curve_on_surf.preview_pts = pts;
                                wb.curve_on_surf.preview_normals = nrms;
                                wb.curve_on_surf.preview_closed = closed;
                                redraw.write(RequestRedraw);
                            }
                        }
                    }
                } else {
                    // Mouse released ("when I leave") -> IMMEDIATELY spawn independent 3D Sketch!
                    wb.curve_on_surf.sliding = false;
                    if wb.curve_on_surf.preview_pts.len() >= 2 {
                        if let Some(fitted_sketch) = build_independent_sketch_from_3d_curve(
                            &wb.curve_on_surf.preview_pts,
                            &wb.curve_on_surf.preview_normals,
                            wb.curve_on_surf.preview_closed,
                        ) {
                            let pre_snap = capture_snapshot_from_split_queries(
                                &sketches_q,
                                &surfaces_q,
                                &planes_q,
                                &solids_q,
                                &tool,
                            );
                            history.push_undo_labeled(pre_snap, "Curve on Surface");
                            let cv_count = fitted_sketch.points.len();
                            let existing_names: Vec<String> = sketches_q
                                .iter()
                                .map(|(_, o, _, _)| o.name.clone())
                                .collect();
                            let axis_tag = if wb.curve_on_surf.active_is_u { "U" } else { "V" };
                            let sk_name = make_unique_copy_name(
                                &format!("{} Iso {}", wb.curve_on_surf.target_name, axis_tag),
                                &existing_names,
                            );
                            let env_tex = hdri
                                .as_ref()
                                .map(|h| h.env_texture.clone())
                                .unwrap_or_default();
                            let scene_obj = CadSceneObject::new(
                                sk_name.clone(),
                                CadObjectKind::Sketch,
                                seq.next(),
                            );
                            spawn_sketch_entity(
                                &mut commands,
                                &mut meshes,
                                &mut std_materials,
                                &mut cad_materials,
                                &shared,
                                scene_obj,
                                fitted_sketch,
                                Transform::IDENTITY,
                                env_tex,
                            );
                            cache_reset.0 = true;
                            tool.push_toast(
                                format!(
                                    "Created independent sketch '{sk_name}' ({axis_tag}={:.2}, {cv_count} CVs)",
                                    wb.curve_on_surf.param
                                ),
                                ShredderAccent::Green,
                            );
                        }
                    }
                    redraw.write(RequestRedraw);
                }
            } else {
                // Live hover preview over ANY visible surface (Blender Ctrl+R style!)
                let mut best_hit: Option<(f32, Entity, String, Vec2, Vec3, Vec3)> = None;
                for (ent, obj, tf, sd, _, topo) in surfaces_q.iter() {
                    if !obj.visible {
                        continue;
                    }
                    if let Some((t, hit_p)) = raycast_surface_mesh(&ray, topo, tf)
                        && best_hit.as_ref().is_none_or(|b| t < b.0)
                    {
                        let (uv, pos, norm, _) = sd.closest_uv_world(hit_p, tf);
                        best_hit = Some((t, ent, obj.name.clone(), uv, pos, norm));
                    }
                }
                if let Some((_, ent, name, uv, pos, norm)) = best_hit {
                    let is_u = match wb.curve_on_surf.direction_mode {
                        IsoSlideDirection::U => true,
                        IsoSlideDirection::V => false,
                        IsoSlideDirection::Auto => {
                            let du_edge = uv.x.min(1.0 - uv.x);
                            let dv_edge = uv.y.min(1.0 - uv.y);
                            dv_edge <= du_edge
                        }
                    };
                    let mut param = if is_u { uv.x } else { uv.y }.clamp(0.008, 0.992);
                    if shift {
                        param = ((param / 0.05).round() * 0.05).clamp(0.05, 0.95);
                    }
                    if let Ok((_, _, tf, sd, _, _)) = surfaces_q.get(ent) {
                        let (pts, nrms, closed) =
                            sd.extract_isoparm_world(is_u, param, uv, tf, 56);
                        wb.curve_on_surf.target_entity = Some(ent);
                        wb.curve_on_surf.target_name = name;
                        wb.curve_on_surf.active_is_u = is_u;
                        wb.curve_on_surf.param = param;
                        wb.curve_on_surf.cursor_uv = uv;
                        wb.curve_on_surf.hover_pos = Some(pos);
                        wb.curve_on_surf.hover_normal = Some(norm);
                        wb.curve_on_surf.preview_pts = pts;
                        wb.curve_on_surf.preview_normals = nrms;
                        wb.curve_on_surf.preview_closed = closed;
                        if mouse.just_pressed(MouseButton::Left)
                            && wb.curve_on_surf.preview_pts.len() >= 2
                        {
                            wb.curve_on_surf.sliding = true;
                        }
                    }
                    redraw.write(RequestRedraw);
                } else if wb.curve_on_surf.hover_pos.is_some()
                    || !wb.curve_on_surf.preview_pts.is_empty()
                {
                    wb.curve_on_surf.hover_pos = None;
                    wb.curve_on_surf.hover_normal = None;
                    wb.curve_on_surf.preview_pts.clear();
                    wb.curve_on_surf.preview_normals.clear();
                    redraw.write(RequestRedraw);
                }
            }
        }
        SurfaceToolKind::SplitStitchHeal => match wb.split_stitch_mode {
            SplitStitchSubMode::Split => {
                if wb.split_target.is_some() {
                    let hovered =
                        pick_visible_surface_edge(cursor, cam, cam_gtf, &lookup, false, false)
                            .filter(|(src, _, _)| {
                                matches!(src, SurfaceEdgeSource::SketchCurve { .. })
                            });
                    wb.hovered_edge = hovered;
                    wb.hovered_edge_screen = wb
                        .hovered_edge
                        .as_ref()
                        .map(|(_, _, lbl)| (cursor, lbl.clone()));
                    if wb.hovered_edge.is_some() {
                        redraw.write(RequestRedraw);
                    }
                } else {
                    wb.hovered_edge = None;
                    wb.hovered_edge_screen = None;
                }
                if mouse.just_pressed(MouseButton::Left)
                    && let Some(ray) = ray_opt
                {
                    if wb.split_target.is_some()
                        && let Some((SurfaceEdgeSource::SketchCurve { sketch_order, .. }, _, lbl)) =
                            wb.hovered_edge.clone()
                        && let Some((sk_ent, _, _, _)) = sketches_q
                            .iter()
                            .find(|(_, o, _, _)| o.created_order == sketch_order)
                    {
                        wb.split_cutter = Some(sk_ent);
                        tool.push_toast(
                            format!("Cutter: {lbl} — press Enter or Confirm to split"),
                            ShredderAccent::Green,
                        );
                        redraw.write(RequestRedraw);
                    } else {
                        let mut best_e: Option<(f32, Entity, String)> = None;
                        for (ent, obj, tf, _, _, topo) in surfaces_q.iter() {
                            if !obj.visible {
                                continue;
                            }
                            if let Some((t, _)) = raycast_surface_mesh(&ray, topo, tf)
                                && best_e.as_ref().is_none_or(|b| t < b.0)
                            {
                                best_e = Some((t, ent, obj.name.clone()));
                            }
                        }
                        if wb.split_target.is_some() {
                            for (ent, obj, _, dp) in planes_q.iter() {
                                if !obj.visible {
                                    continue;
                                }
                                let (orig, rot) = dp.effective_frame();
                                let n = rot * Vec3::Z;
                                let denom = ray.direction.dot(n);
                                if denom.abs() > 1e-4 {
                                    let t = (orig - ray.origin).dot(n) / denom;
                                    if t > 0.0 && best_e.as_ref().is_none_or(|b| t < b.0) {
                                        best_e = Some((t, ent, obj.name.clone()));
                                    }
                                }
                            }
                        }
                        if let Some((_, ent, nm)) = best_e {
                            if wb.split_target.is_none() {
                                wb.split_target = Some(ent);
                                tool.push_toast(
                                    format!("Split target: {nm} — now click cutting surface, plane, or split curve"),
                                    ShredderAccent::Blue,
                                );
                            } else if wb.split_target != Some(ent) {
                                wb.split_cutter = Some(ent);
                                tool.push_toast(
                                    format!("Cutter: {nm} — press Enter or Confirm to split"),
                                    ShredderAccent::Green,
                                );
                            }
                            redraw.write(RequestRedraw);
                        }
                    }
                }
            }
            SplitStitchSubMode::StitchHeal => {
                wb.hovered_edge =
                    pick_visible_surface_edge(cursor, cam, cam_gtf, &lookup, true, false);
                wb.hovered_edge_screen = wb
                    .hovered_edge
                    .as_ref()
                    .map(|(_, _, lbl)| (cursor, lbl.clone()));
                if wb.hovered_edge.is_some() {
                    redraw.write(RequestRedraw);
                }
                if mouse.just_pressed(MouseButton::Left)
                    && let Some((src, _, label)) = wb.hovered_edge.clone()
                {
                    let order_opt = match src {
                        SurfaceEdgeSource::SurfaceBoundary { surface_order, .. }
                        | SurfaceEdgeSource::SurfaceTrimEdge { surface_order, .. } => {
                            Some(surface_order)
                        }
                        SurfaceEdgeSource::SketchCurve { .. } => None,
                    };
                    if let Some(surface_order) = order_opt
                        && let Some((ent, _, _, _, _, _)) = surfaces_q
                            .iter()
                            .find(|(_, o, _, _, _, _)| o.created_order == surface_order)
                    {
                        if wb.stitch_first.is_none() {
                            wb.stitch_first = Some((ent, src, label.clone()));
                            tool.push_toast(
                                format!("Edge 1: {label} — click nearby edge on 2nd surface"),
                                ShredderAccent::Blue,
                            );
                        } else {
                            wb.stitch_second = Some((ent, src, label.clone()));
                            tool.push_toast(
                                format!("Edge 2: {label} — press Enter or Confirm to Stitch & Heal"),
                                ShredderAccent::Green,
                            );
                        }
                        redraw.write(RequestRedraw);
                    }
                }
            }
        }
        SurfaceToolKind::CurveOnSurfaceDatum => {
            wb.hovered_edge = None;
            wb.hovered_edge_screen = None;
            if mouse.just_pressed(MouseButton::Left)
                && let Some(ray) = ray_opt
            {
                let mut best_surf: Option<(f32, Entity, String)> = None;
                for (ent, obj, tf, _, _, topo) in surfaces_q.iter() {
                    if !obj.visible {
                        continue;
                    }
                    if let Some((t, _)) = raycast_surface_mesh(&ray, topo, tf)
                        && best_surf.as_ref().is_none_or(|b| t < b.0)
                    {
                        best_surf = Some((t, ent, obj.name.clone()));
                    }
                }
                let mut best_plane: Option<(f32, Entity, String)> = None;
                for (ent, obj, _, dp) in planes_q.iter() {
                    if !obj.visible {
                        continue;
                    }
                    let (orig, rot) = dp.effective_frame();
                    let n = rot * Vec3::Z;
                    let denom = ray.direction.dot(n);
                    if denom.abs() > 1e-4 {
                        let t = (orig - ray.origin).dot(n) / denom;
                        if t > 0.0 {
                            let hit_p = ray.origin + ray.direction * t;
                            let local = rot.inverse() * (hit_p - orig);
                            let hw = (dp.size[0] * 0.5 * 1.15).max(0.5);
                            let hh = (dp.size[1] * 0.5 * 1.15).max(0.5);
                            if local.x.abs() <= hw
                                && local.y.abs() <= hh
                                && best_plane.as_ref().is_none_or(|b| t < b.0)
                            {
                                best_plane = Some((t, ent, obj.name.clone()));
                            }
                        }
                    }
                }

                // Prefer picking whichever slot is still empty; otherwise pick the closer hit!
                let pick_plane = match (&best_surf, &best_plane) {
                    (None, Some(_)) => true,
                    (Some(_), None) => false,
                    (Some((ts, _, _)), Some((tp, _, _))) => {
                        if wb.datum_curve_on_surf.target_surface.is_some()
                            && wb.datum_curve_on_surf.target_plane.is_none()
                        {
                            true
                        } else if wb.datum_curve_on_surf.target_surface.is_none()
                            && wb.datum_curve_on_surf.target_plane.is_some()
                        {
                            false
                        } else {
                            tp < ts
                        }
                    }
                    (None, None) => false,
                };

                let mut changed = false;
                if pick_plane {
                    if let Some((_, ent, nm)) = best_plane {
                        wb.datum_curve_on_surf.target_plane = Some(ent);
                        wb.datum_curve_on_surf.target_plane_name = nm.clone();
                        changed = true;
                        if wb.datum_curve_on_surf.target_surface.is_none() {
                            tool.push_toast(
                                format!("Datum Plane: {nm} — now click a Surface intersecting it"),
                                ShredderAccent::Blue,
                            );
                        }
                    }
                } else if let Some((_, ent, nm)) = best_surf {
                    wb.datum_curve_on_surf.target_surface = Some(ent);
                    wb.datum_curve_on_surf.target_surface_name = nm.clone();
                    changed = true;
                    if wb.datum_curve_on_surf.target_plane.is_none() {
                        tool.push_toast(
                            format!("Surface: {nm} — now click a Datum Plane passing through it"),
                            ShredderAccent::Blue,
                        );
                    }
                }

                if changed {
                    wb.datum_curve_on_surf.preview_curves.clear();
                    if let (Some(se), Some(pe)) = (
                        wb.datum_curve_on_surf.target_surface,
                        wb.datum_curve_on_surf.target_plane,
                    ) && let (Ok((_, _, stf, ssd, _, _)), Ok((_, _, _, dp))) =
                        (surfaces_q.get(se), planes_q.get(pe))
                    {
                        let (orig, rot) = dp.effective_frame();
                        let curves =
                            intersect_cad_surface_with_plane(&ssd, stf, orig, rot * Vec3::Z);
                        let n_curves = curves.len();
                        wb.datum_curve_on_surf.preview_curves = curves;
                        if n_curves > 0 {
                            tool.push_toast(
                                format!(
                                    "Found {n_curves} intersection curve(s) — press Enter or Confirm to create Sketch on Datum Plane"
                                ),
                                ShredderAccent::Green,
                            );
                        } else {
                            tool.push_toast(
                                "Datum Plane does not intersect the selected surface",
                                ShredderAccent::Red,
                            );
                        }
                    }
                    redraw.write(RequestRedraw);
                }
            }
        }
        SurfaceToolKind::Select | SurfaceToolKind::FreedomNurbs => {
            // Clicking or double-clicking any surface in Surface Mode ONLY selects it — editing
            // is ONLY entered explicitly via right-click -> "Edit in Surface Mode"!
            wb.hovered_edge = None;
            wb.hovered_edge_screen = None;
            wb.last_click_surface = None;
        }
    }
}

fn raycast_surface_mesh(
    ray: &Ray3d,
    topo: &CadTopology,
    tf: &Transform,
) -> Option<(f32, Vec3)> {
    let mesh = topo.source_mesh.as_ref()?;
    let pos_attr = mesh.attribute(Mesh::ATTRIBUTE_POSITION)?.as_float3()?;
    let m = tf.to_matrix();
    let mut best_t = f32::INFINITY;
    let mut best_p = Vec3::ZERO;
    if let Some(Indices::U32(inds)) = mesh.indices() {
        for tri in inds.chunks_exact(3) {
            let a = m.transform_point3(Vec3::from_array(pos_attr[tri[0] as usize]));
            let b = m.transform_point3(Vec3::from_array(pos_attr[tri[1] as usize]));
            let c = m.transform_point3(Vec3::from_array(pos_attr[tri[2] as usize]));
            if let Some(t) = ray_triangle_intersect(ray.origin, ray.direction.as_vec3(), a, b, c)
                && t > 1e-4
                && t < best_t
            {
                best_t = t;
                best_p = ray.origin + ray.direction.as_vec3() * t;
            }
        }
    }
    (best_t < f32::INFINITY).then_some((best_t, best_p))
}

/// Parametric dependency engine:
/// 1. Auto-rebuilds parametric surfaces whenever parent sketches or parent surfaces change.
/// 2. Auto-updates parametric mirrored sketches whenever their parent sketch changes.
/// 3. If a parent sketch or surface is deleted, safely converts dependent child surfaces & mirrored
///    sketches into independent editable objects instead of breaking!
#[allow(clippy::type_complexity)]
fn sync_parametric_surfaces_and_mirrors_system(
    mut wb: ResMut<SurfaceWorkbenchState>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut cache_reset: ResMut<OverlaySyncCacheReset>,
    mut redraw: MessageWriter<RequestRedraw>,
    mut sketches_q: Query<
        (
            Entity,
            &CadSceneObject,
            &Transform,
            &mut SketchData,
            &Mesh3d,
            &mut CadTopology,
        ),
        Without<CadSurfaceData>,
    >,
    mut surfaces_q: Query<
        (
            Entity,
            &CadSceneObject,
            &Transform,
            &mut CadSurfaceData,
            &Mesh3d,
            &mut CadTopology,
        ),
        Without<SketchData>,
    >,
) {
    // 1. Track changed/existing sketches
    let mut current_sk_hashes: HashMap<u64, u64> = HashMap::new();
    let mut changed_sketches: HashSet<u64> = HashSet::new();
    let mut sketch_snapshots: HashMap<u64, (String, SketchData, Transform, bool)> = HashMap::new();

    for (_, obj, tf, sk, _, _) in sketches_q.iter() {
        let h = hash_sketch_quick(&sk, tf);
        current_sk_hashes.insert(obj.created_order, h);
        if wb.last_sketch_hashes.get(&obj.created_order).copied() != Some(h) {
            changed_sketches.insert(obj.created_order);
        }
        sketch_snapshots.insert(
            obj.created_order,
            (obj.name.clone(), sk.clone(), *tf, obj.visible),
        );
    }

    // 2. Sync parametric mirrored sketches (and auto-detach if parent sketch deleted!)
    for (_, obj, _, mut sk, mesh3d, mut topo) in sketches_q.iter_mut() {
        let Some(ms) = sk.mirror_source.clone() else {
            continue;
        };
        if !ms.dependent {
            continue;
        }
        if let Some((_, parent_sk, _, _)) = sketch_snapshots.get(&ms.source_uid) {
            if changed_sketches.contains(&ms.source_uid) {
                let updated = parent_sk.mirrored_clone(&ms.plane, ms.source_uid, true);
                *sk = updated;
                let new_topo = sk.build_topology(Vec3::Z);
                if let Some(m) = new_topo.source_mesh.clone()
                    && let Some(mut existing) = meshes.get_mut(&mesh3d.0)
                {
                    *existing = m;
                }
                *topo = new_topo;
                changed_sketches.insert(obj.created_order);
                cache_reset.0 = true;
                redraw.write(RequestRedraw);
            }
        } else {
            // Parent sketch was deleted -> safely detach into independent sketch!
            sk.mirror_source = None;
        }
    }

    // 3. Track changed/existing surfaces
    let mut current_surf_revs: HashMap<u64, u64> = HashMap::new();
    let mut changed_surfaces: HashSet<u64> = HashSet::new();
    let mut surface_snapshots: HashMap<u64, (String, CadSurfaceData, Transform, bool)> =
        HashMap::new();

    for (_, obj, tf, sd, _, _) in surfaces_q.iter() {
        current_surf_revs.insert(obj.created_order, sd.revision);
        if wb.last_surface_revisions.get(&obj.created_order).copied() != Some(sd.revision) {
            changed_surfaces.insert(obj.created_order);
        }
        surface_snapshots.insert(
            obj.created_order,
            (obj.name.clone(), sd.clone(), *tf, obj.visible),
        );
    }

    let lookup = SceneEdgeLookup {
        sketches: sketch_snapshots,
        surfaces: surface_snapshots,
    };

    // 4. Sync parametric surfaces & auto-convert to independent Freedom NURBS if parent deleted!
    for (_, obj, _, mut sd, mesh3d, mut topo) in surfaces_q.iter_mut() {
        if !sd.recipe.is_parametric() {
            continue;
        }
        let req_sketches = sd.recipe.referenced_sketch_orders();
        let req_surfaces = sd.recipe.referenced_surface_orders();

        let missing_parent = req_sketches
            .iter()
            .any(|id| !lookup.sketches.contains_key(id))
            || req_surfaces
                .iter()
                .any(|id| !lookup.surfaces.contains_key(id));

        if missing_parent {
            // Parent was deleted -> safely bake into independent Freedom NURBS (never breaks!)
            sd.convert_to_freedom_nurbs(true);
            continue;
        }

        let needs_update = req_sketches.iter().any(|id| changed_sketches.contains(id))
            || req_surfaces.iter().any(|id| changed_surfaces.contains(id));

        if needs_update
            && let Some((rebuilt, rebuilt_exact)) =
                evaluate_surface_recipe(&sd.recipe, &lookup, true)
        {
            sd.nurbs = rebuilt;
            sd.exact_eval = rebuilt_exact;
            sd.revision = sd.revision.wrapping_add(1);
            rebuild_surface_entity_mesh(&sd, &mesh3d.0, &mut topo, &mut meshes);
            current_surf_revs.insert(obj.created_order, sd.revision);
            cache_reset.0 = true;
            redraw.write(RequestRedraw);
        }
    }

    wb.last_sketch_hashes = current_sk_hashes;
    wb.last_surface_revisions = current_surf_revs;
}

/// Keeps the live adaptive auto-smooth preview mesh synchronized while picking edges/rails/points.
#[allow(clippy::too_many_arguments)]
fn sync_surface_preview_mesh_system(
    mut commands: Commands,
    mut wb: ResMut<SurfaceWorkbenchState>,
    tool: Res<CadToolState>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut cad_materials: ResMut<Assets<CadSurfaceMaterial>>,
    hdri: Option<Res<GlobalHdriState>>,
    sketches_q: Query<
        (Entity, &CadSceneObject, &Transform, &SketchData),
        (Without<CadSurfaceData>, Without<SurfacePreviewMeshTag>),
    >,
    surfaces_q: Query<
        (Entity, &CadSceneObject, &Transform, &CadSurfaceData),
        (Without<SketchData>, Without<SurfacePreviewMeshTag>),
    >,
    mut preview_q: Query<
        (Entity, &Mesh3d, &mut Visibility, &MeshMaterial3d<CadSurfaceMaterial>),
        (With<SurfacePreviewMeshTag>, Without<CadSceneObject>),
    >,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    if tool.workspace_mode != WORKSPACE_MODE_SURFACE {
        for (_, _, mut vis, _) in preview_q.iter_mut() {
            *vis = Visibility::Hidden;
        }
        return;
    }

    if !wb.preview_dirty {
        return;
    }
    wb.preview_dirty = false;

    let lookup = build_scene_edge_lookup(&sketches_q, &surfaces_q);
    let recipe_opt = active_recipe_from_workbench(&wb);
    let mut gordon_decomp_out = None;
    let preview_pair = match recipe_opt {
        Some(SurfaceRecipe::Grid {
            ref edges,
            ref v_edges,
            ref guide_rails,
            ref guide_rail_influences,
            ref guide_points,
            align,
            network_mode,
            loft_style,
            param_mode,
            crown,
            tension,
            fairness,
        }) if wb.gordon_show_decomposition => {
            let mut u_c = Vec::new();
            let mut conts = Vec::new();
            let mut signs = Vec::new();
            let mut ok = true;
            for e in edges {
                if let Some(c) = lookup.resolve_edge(&e.source, e.flip) {
                    u_c.push(c);
                    conts.push(e.continuity);
                    signs.push(e.tangent_sign);
                } else {
                    ok = false;
                    break;
                }
            }
            let mut v_c = Vec::new();
            for ve in v_edges {
                if let Some(c) = lookup.resolve_edge(&ve.source, ve.flip) {
                    v_c.push(c);
                } else {
                    ok = false;
                    break;
                }
            }
            if ok && (!u_c.is_empty() || !v_c.is_empty()) {
                let mut rails = Vec::new();
                let mut rail_infs = Vec::new();
                for (idx, r) in guide_rails.iter().enumerate() {
                    if let Some(c) = lookup.resolve_edge(r, false) {
                        rails.push(c);
                        rail_infs.push(guide_rail_influences.get(idx).copied().unwrap_or(1.0).clamp(0.0, 1.0));
                    }
                }
                let pts: Vec<Vec3> = guide_points.iter().map(|gp| lookup.resolve_guide_point(gp)).collect();
                let opts = GordonGridOptions {
                    network_mode,
                    loft_style,
                    param_mode,
                    crown: crown as f64,
                    tension: tension as f64,
                    fairness: fairness as f64,
                };
                let (nurbs, exact, decomp) = solve_grid_surface_with_options(
                    &u_c,
                    &v_c,
                    &conts,
                    &signs,
                    &rails,
                    &rail_infs,
                    &pts,
                    align,
                    &opts,
                );
                gordon_decomp_out = decomp;
                Some((nurbs, exact))
            } else {
                None
            }
        }
        Some(ref r) => evaluate_surface_recipe(r, &lookup, true),
        None => None,
    };
    wb.preview_gordon_decomp = gordon_decomp_out;

    let preview_mat_kind = if wb.tool == SurfaceToolKind::BezierPatch {
        3.0_f32 // Golden yellow BronzeGold look matching Image 2
    } else {
        0.0_f32
    };

    if let Some((nurbs, exact_eval)) = preview_pair {
        let preview_mesh = if let Some(ref exact) = exact_eval {
            exact.build_bevy_mesh(wb.tessellation_quality, wb.auto_smooth)
        } else {
            nurbs.build_adaptive_mesh(wb.tessellation_quality, wb.auto_smooth)
        };
        wb.preview_nurbs = Some(nurbs);
        wb.preview_exact = exact_eval;
        if let Some((_, mesh3d, mut vis, mat_h)) = preview_q.iter_mut().next() {
            if let Some(mut existing) = meshes.get_mut(&mesh3d.0) {
                *existing = preview_mesh;
            }
            if let Some(mut mat) = cad_materials.get_mut(&mat_h.0) {
                mat.uniform.cam_fwd_kind.w = preview_mat_kind;
            }
            *vis = Visibility::Visible;
        } else {
            let env_tex = hdri
                .as_ref()
                .map(|h| h.env_texture.clone())
                .unwrap_or_default();
            let mesh_h = meshes.add(preview_mesh);
            let mut uni = CadMatUniform::default();
            uni.cam_fwd_kind.w = preview_mat_kind;
            let mat_h = cad_materials.add(CadSurfaceMaterial {
                uniform: uni,
                env_texture: env_tex,
            });
            commands.spawn((
                SurfacePreviewMeshTag,
                Mesh3d(mesh_h),
                MeshMaterial3d(mat_h),
                Transform::IDENTITY,
                Visibility::Visible,
                NoFrustumCulling,
            ));
        }
        redraw.write(RequestRedraw);
    } else {
        wb.preview_nurbs = None;
        wb.preview_exact = None;
        for (_, _, mut vis, _) in preview_q.iter_mut() {
            *vis = Visibility::Hidden;
        }
    }
}

/// Polls STEP AP214 save dialog results and writes the `.step` file cleanly.
fn poll_step_export_dialog_system(
    mut channel: ResMut<StepExportDialogChannel>,
    mut tool: ResMut<CadToolState>,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    for res in channel.poll(&mut redraw) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            if let Some(mut path) = res.path {
                if path.extension().is_none() {
                    path.set_extension("step");
                }
                match std::fs::write(&path, res.content.as_bytes()) {
                    Ok(()) => {
                        let fname = path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("export.step");
                        tool.push_toast(
                            format!(
                                "Exported {} surface(s) to {} (STEP AP214, {})",
                                res.surface_count, fname, res.unit_label
                            ),
                            ShredderAccent::Green,
                        );
                    }
                    Err(e) => {
                        tool.push_toast(format!("STEP export failed: {e}"), ShredderAccent::Red);
                    }
                }
            }
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = &res.content;
            tool.push_toast(
                format!(
                    "Prepared STEP AP214 export ({} surfaces, {})",
                    res.surface_count, res.unit_label
                ),
                ShredderAccent::Green,
            );
        }
    }
}

fn draw_cv_gizmo_arrow(
    gizmos: &mut Gizmos<SketchDraftGizmoGroup>,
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
    let head_len = len * 0.22;
    let head_r = len * 0.07;
    let ref_v = if dir.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
    let u = dir.cross(ref_v).normalize_or(Vec3::X) * head_r;
    let v = dir.cross(u).normalize_or(Vec3::Y) * head_r;
    let base = tip - dir * head_len;
    for pt in [base + u, base - u, base + v, base - v] {
        gizmos.line(tip, pt, draw_col);
    }
    gizmos.line(base + u, base + v, draw_col);
    gizmos.line(base + v, base - u, draw_col);
    gizmos.line(base - u, base - v, draw_col);
    gizmos.line(base - v, base + u, draw_col);
}

fn draw_cv_screen_circle(
    gizmos: &mut Gizmos<SketchDraftGizmoGroup>,
    center: Vec3,
    cam_right: Vec3,
    cam_up: Vec3,
    radius_world: f32,
    color: Color,
) {
    let segs = 12;
    for i in 0..segs {
        let a0 = (i as f32 / segs as f32) * std::f32::consts::TAU;
        let a1 = ((i + 1) as f32 / segs as f32) * std::f32::consts::TAU;
        let p0 = center + (cam_right * a0.cos() + cam_up * a0.sin()) * radius_world;
        let p1 = center + (cam_right * a1.cos() + cam_up * a1.sin()) * radius_world;
        gizmos.line(p0, p1, color);
    }
}

/// Renders crisp 3D viewport gizmos for Surface Mode:
/// - Exact boundary isoparms on previews
/// - Crisp multi-strand hover & picked split/edge highlights + endpoint dots
/// - Small-gap bridge markers
/// - Freedom NURBS compact control cage, small CVs, 3D XYZ CV Move Gizmo, and `Ctrl+R` Loop Cut
///   (ONLY visible while `wb.freedom_edit.is_some()`!)
/// - Live Curviline-on-Surface stroke ribbon
#[allow(clippy::too_many_arguments)]
fn draw_surface_workbench_gizmos_system(
    mut gizmos: Gizmos<SketchDraftGizmoGroup>,
    wb: Res<SurfaceWorkbenchState>,
    tool: Res<CadToolState>,
    cam_state: Res<ViewportCameraState>,
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
    cam_q: Query<(&Camera, &GlobalTransform), With<MainViewportCamera>>,
    sketches_q: Query<(Entity, &CadSceneObject, &Transform, &SketchData)>,
    surfaces_q: Query<(Entity, &CadSceneObject, &Transform, &CadSurfaceData)>,
) {
    // 0. Surface Psycho-inspired Curvature Comb Plot — visible in BOTH Observe Mode AND Surface Mode!
    if wb.comb.enabled
        && matches!(tool.workspace_mode, WORKSPACE_MODE_OBSERVE | WORKSPACE_MODE_SURFACE)
    {
        let samples = wb.comb.samples.clamp(12, 72);
        let scale = wb.comb.scale.clamp(0.01, 4.0);
        for (_, obj, tf, sd) in surfaces_q.iter() {
            if !obj.visible || (wb.comb.selected_only && !obj.selected) {
                continue;
            }
            let combs = sd.build_curvature_comb_segments(
                tf,
                wb.comb.show_u,
                wb.comb.show_v,
                wb.comb.show_boundaries,
                wb.comb.density,
                samples,
            );
            for strand in combs {
                if strand.is_empty() {
                    continue;
                }
                let mut prev_tip: Option<(Vec3, Color)> = None;
                for (base, k_vec, kappa) in strand {
                    let tip = base + k_vec * scale;
                    let mag = (kappa.abs() * 0.45).clamp(0.0, 1.0);
                    let tooth_col = if kappa >= 0.0 {
                        // Convex: Cyan -> Magenta-Red at peak curvature
                        Color::srgba(
                            0.14 + 0.84 * mag,
                            0.82 - 0.56 * mag,
                            0.96 - 0.16 * mag,
                            0.85,
                        )
                    } else {
                        // Concave: Emerald -> Amber-Gold at peak curvature
                        Color::srgba(
                            0.16 + 0.82 * mag,
                            0.88 - 0.24 * mag,
                            0.52 - 0.36 * mag,
                            0.85,
                        )
                    };
                    gizmos.line(base, tip, tooth_col.with_alpha(0.62));
                    if let Some((pt, _)) = prev_tip {
                        gizmos.line(pt, tip, tooth_col);
                    }
                    prev_tip = Some((tip, tooth_col));
                }
            }
        }
    }

    if tool.workspace_mode != WORKSPACE_MODE_SURFACE {
        return;
    }

    let lookup = build_scene_edge_lookup(&sketches_q, &surfaces_q);
    let marker_r = (cam_state.distance * 0.0085).clamp(0.010, 0.055);
    let cv_r = (cam_state.distance * 0.0042).clamp(0.006, 0.026);
    let win_h = windows.single().map(|w| w.height().max(120.0)).unwrap_or(800.0);
    let cam_info = cam_q.single().ok();
    let cam_right = cam_info
        .map(|(_, g)| g.rotation() * Vec3::X)
        .unwrap_or(Vec3::X);
    let cam_up = cam_info
        .map(|(_, g)| g.rotation() * Vec3::Y)
        .unwrap_or(Vec3::Y);
    let cam_pos = cam_info.map(|(_, g)| g.translation()).unwrap_or(Vec3::Z * 5.0);
    let cam_fwd = cam_info
        .map(|(_, g)| g.rotation() * Vec3::NEG_Z)
        .unwrap_or(Vec3::NEG_Z);

    // 1. Exact boundary isoparms on active live preview
    if wb.preview_exact.is_some() || wb.preview_nurbs.is_some() {
        let iso_col = Color::srgba(0.18, 0.64, 0.98, 0.88);
        let boundaries = if let Some(ref exact) = wb.preview_exact {
            exact.boundary_polylines(36)
        } else if let Some(ref preview) = wb.preview_nurbs {
            preview.boundary_polylines(32)
        } else {
            Vec::new()
        };
        for poly in boundaries {
            for w in poly.windows(2) {
                gizmos.line(w[0], w[1], iso_col);
            }
        }
        // Subtle midpoint isoparms for 4-sided NURBS previews
        if let Some(ref preview) = wb.preview_nurbs
            && !matches!(wb.preview_exact, Some(ExactSurfaceEval::NSided(_)))
        {
            let mid_col = Color::srgba(0.55, 0.82, 1.0, 0.30);
            for is_u in [true, false] {
                let line = preview.isoparm_polyline(is_u, 0.5, 24);
                for w in line.windows(2) {
                    gizmos.line(w[0], w[1], mid_col);
                }
            }
        }
    }

    // 2. Crisp hovered split/edge highlight (multi-strand bold glow + endpoint dots!)
    if let Some((_, ref poly, _)) = wb.hovered_edge
        && poly.len() >= 2
    {
        let col = Color::srgba(0.32, 0.90, 1.0, 0.96);
        let halo = Color::srgba(0.32, 0.90, 1.0, 0.45);
        let eps = (cam_state.distance * 0.0018).clamp(0.002, 0.015);
        for w in poly.windows(2) {
            gizmos.line(w[0], w[1], col);
            gizmos.line(w[0] + cam_right * eps, w[1] + cam_right * eps, halo);
            gizmos.line(w[0] - cam_right * eps, w[1] - cam_right * eps, halo);
            gizmos.line(w[0] + cam_up * eps, w[1] + cam_up * eps, halo);
        }
        if let (Some(&p0), Some(&p1)) = (poly.first(), poly.last()) {
            gizmos.sphere(Isometry3d::from_translation(p0), cv_r * 1.15, col);
            gizmos.sphere(Isometry3d::from_translation(p1), cv_r * 1.15, col);
        }
    }

    // 3. Picked boundary / profile / path edges (bold + endpoint dots, color-coded by G0/G1/G2)
    for eb in &wb.picked_edges {
        if let Some(c) = lookup.resolve_edge(&eb.source, eb.flip)
            && c.points.len() >= 2
        {
            let col = match wb.tool {
                SurfaceToolKind::Extrude | SurfaceToolKind::Revolve | SurfaceToolKind::Sweep => {
                    Color::srgb(0.14, 0.86, 0.54)
                }
                _ => match eb.continuity {
                    ContinuityOrder::G0 => Color::srgb(0.45, 0.78, 0.98),
                    ContinuityOrder::G1 => Color::srgb(0.08, 0.56, 0.98),
                    ContinuityOrder::G2 => Color::srgb(0.92, 0.20, 0.78),
                    ContinuityOrder::G3 => Color::srgb(0.64, 0.28, 0.98),
                    ContinuityOrder::G4 => Color::srgb(0.98, 0.64, 0.14),
                    ContinuityOrder::G5 => Color::srgb(0.14, 0.90, 0.64),
                },
            };
            let eps = (cam_state.distance * 0.0016).clamp(0.0018, 0.012);
            for w in c.points.windows(2) {
                gizmos.line(w[0], w[1], col);
                gizmos.line(w[0] + cam_up * eps, w[1] + cam_up * eps, col.with_alpha(0.65));
            }
            if let (Some(&p0), Some(&p1)) = (c.points.first(), c.points.last()) {
                gizmos.sphere(Isometry3d::from_translation(p0), cv_r * 1.1, col);
                gizmos.sphere(Isometry3d::from_translation(p1), cv_r * 1.1, col);
            }
        }
    }

    // 4. Explicit Gordon V-Curves (Royal Blue), Guide Rails (Green), & Guide Points (Gold)
    for eb in &wb.picked_v_edges {
        if let Some(c) = lookup.resolve_edge(&eb.source, eb.flip)
            && c.points.len() >= 2
        {
            let col = Color::srgb(0.18, 0.44, 0.98);
            let eps = (cam_state.distance * 0.0016).clamp(0.0018, 0.012);
            for w in c.points.windows(2) {
                gizmos.line(w[0], w[1], col);
                gizmos.line(w[0] + cam_up * eps, w[1] + cam_up * eps, col.with_alpha(0.65));
            }
            if let (Some(&p0), Some(&p1)) = (c.points.first(), c.points.last()) {
                gizmos.sphere(Isometry3d::from_translation(p0), cv_r * 1.15, col);
                gizmos.sphere(Isometry3d::from_translation(p1), cv_r * 1.15, col);
            }
        }
    }
    for (src, _, influence) in &wb.picked_guide_rails {
        if let Some(c) = lookup.resolve_edge(src, false) {
            let alpha = 0.22 + 0.78 * influence.clamp(0.0, 1.0);
            let col = Color::srgba(0.14, 0.84, 0.44, alpha);
            for w in c.points.windows(2) {
                gizmos.line(w[0], w[1], col);
            }
        }
    }
    for gp in &wb.picked_guide_points {
        let p = lookup.resolve_guide_point(gp);
        gizmos.sphere(Isometry3d::from_translation(p), marker_r * 0.95, Color::srgb(0.98, 0.74, 0.14));
    }

    // 4b. Image-1 Gordon Grid Decomposition Wireframes: S_f (green), S_g (blue), T (red), & Q (red spheres)
    if wb.tool == SurfaceToolKind::Grid
        && wb.gordon_show_decomposition
        && let Some(ref decomp) = wb.preview_gordon_decomp
    {
        let mut draw_wire = |surf: &crate::cad_surface::VariationalBSplineSurface, col: Color| {
            let lines_u = 6usize;
            let lines_v = 8usize;
            let segs = 24usize;
            for iu in 0..=lines_u {
                let u = iu as f64 / lines_u as f64;
                for s in 0..segs {
                    let v0 = s as f64 / segs as f64;
                    let v1 = (s + 1) as f64 / segs as f64;
                    gizmos.line(surf.evaluate(u, v0).to_vec3(), surf.evaluate(u, v1).to_vec3(), col);
                }
            }
            for iv in 0..=lines_v {
                let v = iv as f64 / lines_v as f64;
                for s in 0..segs {
                    let u0 = s as f64 / segs as f64;
                    let u1 = (s + 1) as f64 / segs as f64;
                    gizmos.line(surf.evaluate(u0, v).to_vec3(), surf.evaluate(u1, v).to_vec3(), col);
                }
            }
        };
        draw_wire(&decomp.sf, Color::srgba(0.06, 0.72, 0.18, 0.82));
        draw_wire(&decomp.sg, Color::srgba(0.14, 0.36, 0.96, 0.82));
        draw_wire(&decomp.t, Color::srgba(0.95, 0.30, 0.30, 0.70));
        let dot_col = Color::srgb(0.96, 0.12, 0.12);
        for pt in &decomp.intersections {
            gizmos.sphere(Isometry3d::from_translation(pt.to_vec3()), cv_r * 1.45, dot_col);
        }
    }

    // 4c. Image-2 Rational Bézier Patch Control Cage (Green), Isoparms (Red), & de Casteljau Slice (Blue + Black)
    let draw_bezier_overlay = |gizmos: &mut Gizmos<SketchDraftGizmoGroup>,
                               bz: &BezierSurface,
                               world_mat: Mat4,
                               eval_u: f32,
                               eval_v: f32,
                               show_cage: bool,
                               show_dc: bool,
                               draw_spheres: bool| {
        let slice = bz.de_casteljau_slice(eval_u as f64, eval_v as f64);
        let lift = -cam_fwd * ((cam_state.distance * 0.0010).clamp(0.001, 0.008));
        let bold_eps = (cam_state.distance * 0.0014).clamp(0.0015, 0.010);

        // Red surface isoparms (matching Image 2 red ribs on yellow patch)
        let red_col = Color::srgb(0.86, 0.08, 0.08);
        for iso in slice.red_v_isoparms.iter().chain(slice.red_u_boundaries.iter()) {
            for w in iso.windows(2) {
                let a = world_mat.transform_point3(w[0].to_vec3()) + lift;
                let b = world_mat.transform_point3(w[1].to_vec3()) + lift;
                gizmos.line(a, b, red_col);
                gizmos.line(a + cam_up * (bold_eps * 0.6), b + cam_up * (bold_eps * 0.6), red_col);
            }
        }

        // Green control polygon cage & spheres
        if show_cage {
            let green_col = Color::srgb(0.06, 0.56, 0.14);
            let du = bz.degree_u;
            let dv = bz.degree_v;
            for j in 0..=dv {
                for i in 0..=du {
                    let p = world_mat.transform_point3(bz.control_points[j][i].to_vec3());
                    if i < du {
                        let pn = world_mat.transform_point3(bz.control_points[j][i + 1].to_vec3());
                        gizmos.line(p, pn, green_col);
                        gizmos.line(p + cam_up * (bold_eps * 0.5), pn + cam_up * (bold_eps * 0.5), green_col);
                    }
                    if j < dv {
                        let pn = world_mat.transform_point3(bz.control_points[j + 1][i].to_vec3());
                        gizmos.line(p, pn, green_col.with_alpha(0.38));
                    }
                    if draw_spheres {
                        gizmos.sphere(Isometry3d::from_translation(p), cv_r * 1.25, green_col);
                    }
                }
            }
        }

        // Blue de Casteljau control polygon & black evaluation curve
        if show_dc {
            let blue_col = Color::srgb(0.10, 0.25, 0.96);
            for w in slice.blue_poly.windows(2) {
                let a = world_mat.transform_point3(w[0].to_vec3());
                let b = world_mat.transform_point3(w[1].to_vec3());
                gizmos.line(a, b, blue_col);
                gizmos.line(a + cam_right * (bold_eps * 0.6), b + cam_right * (bold_eps * 0.6), blue_col);
            }
            for &bp in &slice.blue_poly {
                gizmos.sphere(
                    Isometry3d::from_translation(world_mat.transform_point3(bp.to_vec3())),
                    cv_r * 1.35,
                    blue_col,
                );
            }
            let black_col = Color::srgb(0.05, 0.05, 0.08);
            for w in slice.black_curve.windows(2) {
                let a = world_mat.transform_point3(w[0].to_vec3()) + lift * 1.2;
                let b = world_mat.transform_point3(w[1].to_vec3()) + lift * 1.2;
                gizmos.line(a, b, black_col);
                gizmos.line(a + cam_right * (bold_eps * 0.5), b + cam_right * (bold_eps * 0.5), black_col);
            }
            let ep = world_mat.transform_point3(slice.eval_point.to_vec3()) + lift * 1.3;
            gizmos.sphere(Isometry3d::from_translation(ep), cv_r * 1.2, black_col);
        }
    };

    if wb.tool == SurfaceToolKind::BezierPatch
        && let Some(ExactSurfaceEval::Bezier(ref bz)) = wb.preview_exact
    {
        draw_bezier_overlay(
            &mut gizmos,
            bz,
            Mat4::IDENTITY,
            wb.bezier_eval_u,
            wb.bezier_eval_v,
            wb.bezier_show_cage,
            wb.bezier_show_de_casteljau,
            true,
        );
    }

    let editing_ent_id = wb.freedom_edit.as_ref().map(|s| s.entity);
    for (ent, obj, tf, sd) in surfaces_q.iter() {
        if !obj.visible {
            continue;
        }
        if let SurfaceRecipe::BezierPatch {
            eval_u,
            eval_v,
            show_control_cage,
            show_de_casteljau,
            ..
        } = sd.recipe
            && let Some(ExactSurfaceEval::Bezier(ref bz)) = sd.exact_eval
            && (obj.selected || wb.editing_surface_entity == Some(ent) || editing_ent_id == Some(ent))
        {
            let draw_spheres = editing_ent_id != Some(ent);
            draw_bezier_overlay(
                &mut gizmos,
                bz,
                tf.to_matrix(),
                eval_u,
                eval_v,
                show_control_cage,
                show_de_casteljau,
                draw_spheres,
            );
        }
    }

    // 5. Gap visualization if Connectivity dialog is open
    if let Some(ref gd) = wb.gap_dialog {
        for &(a, b) in &gd.gap_pairs {
            gizmos.line(a, b, Color::srgb(0.98, 0.32, 0.24));
            gizmos.sphere(Isometry3d::from_translation(a), marker_r * 0.9, Color::srgb(0.98, 0.32, 0.24));
            gizmos.sphere(Isometry3d::from_translation(b), marker_r * 0.9, Color::srgb(0.98, 0.32, 0.24));
        }
    }

    // 6. Freedom NURBS Control Cage, Sleek Small CVs, 3D XYZ Move Gizmo & Ctrl+R Loop Cut
    //    (ONLY visible when explicitly editing CVs via `wb.freedom_edit`!)
    if let Some(ref session) = wb.freedom_edit
        && let Ok((_, _, tf, sd)) = surfaces_q.get(session.entity)
    {
        let m = tf.to_matrix();
        let nu = sd.nurbs.num_u();
        let nv = sd.nurbs.num_v();
        let cage_col = Color::srgba(0.62, 0.68, 0.78, 0.48);
        let lock_mask = sd.locked_cv_mask();

        let mut sel_sum = Vec3::ZERO;
        let mut sel_cnt = 0.0_f32;

        let eps = (cam_state.distance * 0.0014).clamp(0.0015, 0.011);
        let (v_creases, e_creases): (
            Vec<((usize, usize), f32)>,
            Vec<((usize, usize, usize, usize), f32)>,
        ) = match &sd.recipe {
            SurfaceRecipe::FreedomNurbs {
                vertex_creases,
                edge_creases,
                ..
            }
            | SurfaceRecipe::BezierPatch {
                vertex_creases,
                edge_creases,
                ..
            } => (vertex_creases.clone(), edge_creases.clone()),
            _ => (Vec::new(), Vec::new()),
        };

        for i in 0..nu {
            for j in 0..nv {
                let p = m.transform_point3(sd.nurbs.cp_pos(i, j));
                let draw_cage_edge = |gizmos: &mut Gizmos<SketchDraftGizmoGroup>,
                                      a: Vec3,
                                      b: Vec3,
                                      i0: usize,
                                      j0: usize,
                                      i1: usize,
                                      j1: usize| {
                    let canon = canonical_cage_edge((i0, j0), (i1, j1));
                    let crease_s = e_creases
                        .iter()
                        .find(|&&(ek, _)| ek == canon)
                        .map(|&(_, s)| s.clamp(0.0, 1.0))
                        .unwrap_or(0.0);
                    let is_sel_e = session.selected_cage_edges.contains(&canon);
                    let is_hov_e = session.hovered_cage_edge == Some(canon);
                    if is_sel_e {
                        let c = Color::srgb(0.24, 0.90, 1.0);
                        gizmos.line(a, b, c);
                        gizmos.line(a + cam_right * eps, b + cam_right * eps, c.with_alpha(0.75));
                        gizmos.line(a + cam_up * eps, b + cam_up * eps, c.with_alpha(0.75));
                    } else if crease_s > 0.01 {
                        let c = Color::srgb(1.0, 0.56 - 0.42 * crease_s, 0.14);
                        gizmos.line(a, b, c);
                        gizmos.line(a + cam_up * eps, b + cam_up * eps, c.with_alpha(0.75));
                    } else if is_hov_e {
                        gizmos.line(a, b, Color::srgba(0.45, 0.88, 1.0, 0.92));
                    } else {
                        gizmos.line(a, b, cage_col);
                    }
                };
                if i + 1 < nu {
                    let pn = m.transform_point3(sd.nurbs.cp_pos(i + 1, j));
                    draw_cage_edge(&mut gizmos, p, pn, i, j, i + 1, j);
                }
                if j + 1 < nv {
                    let pn = m.transform_point3(sd.nurbs.cp_pos(i, j + 1));
                    draw_cage_edge(&mut gizmos, p, pn, i, j, i, j + 1);
                }
                let is_locked = lock_mask.get(i).and_then(|r| r.get(j)).copied().unwrap_or(false);
                let is_sel = !is_locked && session.selected_cvs.contains(&(i, j));
                let v_crease = v_creases
                    .iter()
                    .find(|&&(cv, _)| cv == (i, j))
                    .map(|&(_, s)| s.clamp(0.0, 1.0))
                    .unwrap_or(0.0);
                if is_sel {
                    sel_sum += p;
                    sel_cnt += 1.0;
                }
                let col = if is_sel {
                    Color::srgb(0.98, 0.24, 0.80)
                } else if is_locked {
                    Color::srgb(0.92, 0.58, 0.16)
                } else if v_crease > 0.01 {
                    Color::srgb(1.0, 0.58 - 0.42 * v_crease, 0.12)
                } else {
                    Color::srgb(0.92, 0.95, 1.0)
                };
                let r = if is_sel {
                    cv_r * 1.35
                } else if is_locked {
                    cv_r * 0.85
                } else if v_crease > 0.01 {
                    cv_r * 1.15
                } else {
                    cv_r
                };
                gizmos.sphere(Isometry3d::from_translation(p), r, col);
            }
        }

        // Draw dedicated 3D XYZ Move Gizmo directly on the selected CV(s)!
        if sel_cnt > 0.0 {
            let origin = sel_sum / sel_cnt;
            let px_w = world_per_pixel_at(
                origin,
                cam_pos,
                cam_fwd,
                cam_state.orthographic,
                cam_state.distance,
                win_h,
            );
            let axis_len = (px_w * 64.0).max(1e-4);
            for (ax, dir, col) in [
                (GizmoAxis::X, Vec3::X, Color::srgb(0.94, 0.26, 0.30)),
                (GizmoAxis::Y, Vec3::Y, Color::srgb(0.22, 0.84, 0.42)),
                (GizmoAxis::Z, Vec3::Z, Color::srgb(0.18, 0.56, 0.98)),
            ] {
                let hi = session.gizmo_hover == Some(ax)
                    || session.gizmo_drag.as_ref().is_some_and(|d| d.axis == ax);
                draw_cv_gizmo_arrow(&mut gizmos, origin, dir, axis_len, col, hi);
            }
            let c_hi = session.gizmo_hover == Some(GizmoAxis::Center)
                || session
                    .gizmo_drag
                    .as_ref()
                    .is_some_and(|d| d.axis == GizmoAxis::Center);
            let c_col = if c_hi {
                Color::srgb(1.0, 0.88, 0.25)
            } else {
                Color::srgb(0.96, 0.96, 0.98)
            };
            draw_cv_screen_circle(&mut gizmos, origin, cam_right, cam_up, px_w * 8.0, c_col);
        }

        // Highlight selectable U0/U1/V0/V1 boundary edges so the user can clearly see & pick which edge side to Extrude!
        for side in SurfaceBoundarySide::ALL {
            let is_selected_side = session.selected_extrude_side == Some(side);
            let is_hovered_side = session.hovered_boundary_side == Some(side);
            if is_selected_side || is_hovered_side {
                let poly = freedom_boundary_polyline(&sd.nurbs, side, 28);
                let col = if is_selected_side {
                    Color::srgb(1.0, 0.72, 0.14)
                } else {
                    Color::srgb(0.24, 0.90, 1.0)
                };
                let eps = (cam_state.distance * 0.0018).clamp(0.002, 0.014);
                for w in poly.windows(2) {
                    let a = m.transform_point3(w[0]);
                    let b = m.transform_point3(w[1]);
                    gizmos.line(a, b, col);
                    gizmos.line(a + cam_right * eps, b + cam_right * eps, col.with_alpha(0.65));
                    gizmos.line(a + cam_up * eps, b + cam_up * eps, col.with_alpha(0.65));
                }
            }
        }

        if let Some(ref lc) = wb.loop_cut {
            let cut_col = Color::srgb(0.95, 0.14, 0.78);
            for w in lc.curve_pts.windows(2) {
                gizmos.line(m.transform_point3(w[0]), m.transform_point3(w[1]), cut_col);
            }
        }
    }

    // 7b. Curve on Surface using Datum Plane glowing intersection preview
    if wb.tool == SurfaceToolKind::CurveOnSurfaceDatum
        && !wb.datum_curve_on_surf.preview_curves.is_empty()
    {
        let main_col = Color::srgb(0.18, 0.94, 0.72);
        let halo_col = Color::srgba(0.98, 0.24, 0.80, 0.65);
        let halo_eps = (cam_state.distance * 0.0016).clamp(0.0018, 0.012);
        for curve in &wb.datum_curve_on_surf.preview_curves {
            if curve.len() < 2 {
                continue;
            }
            for w in curve.windows(2) {
                gizmos.line(w[0], w[1], main_col);
                gizmos.line(w[0] + cam_right * halo_eps, w[1] + cam_right * halo_eps, halo_col);
                gizmos.line(w[0] + cam_up * halo_eps, w[1] + cam_up * halo_eps, halo_col);
            }
            if let (Some(&p0), Some(&p1)) = (curve.first(), curve.last()) {
                gizmos.sphere(Isometry3d::from_translation(p0), cv_r * 1.25, main_col);
                gizmos.sphere(Isometry3d::from_translation(p1), cv_r * 1.25, main_col);
            }
        }
    }

    // 7. Blender Loop-Cut-like sliding Curve on Surface glowing preview edge & slide bead
    if wb.tool == SurfaceToolKind::CurveOnSurface {
        let lift = (cam_state.distance * 0.0012).clamp(0.0015, 0.012);
        let halo_eps = (cam_state.distance * 0.0014).clamp(0.0016, 0.010);
        let is_sliding = wb.curve_on_surf.sliding;
        let main_col = if is_sliding {
            Color::srgb(1.0, 0.78, 0.14)
        } else {
            Color::srgb(0.98, 0.22, 0.76)
        };
        let halo_col = main_col.with_alpha(0.45);
        let pts = &wb.curve_on_surf.preview_pts;
        let nrms = &wb.curve_on_surf.preview_normals;
        if pts.len() >= 2 {
            for k in 0..(pts.len() - 1) {
                let n0 = nrms.get(k).copied().unwrap_or(Vec3::Z);
                let n1 = nrms.get(k + 1).copied().unwrap_or(n0);
                let a = pts[k] + n0 * lift;
                let b = pts[k + 1] + n1 * lift;
                let a_neg = pts[k] - n0 * lift;
                let b_neg = pts[k + 1] - n1 * lift;
                gizmos.line(a, b, main_col);
                gizmos.line(a_neg, b_neg, main_col.with_alpha(0.70));
                gizmos.line(a + cam_right * halo_eps, b + cam_right * halo_eps, halo_col);
                gizmos.line(a - cam_right * halo_eps, b - cam_right * halo_eps, halo_col);
                gizmos.line(a + cam_up * halo_eps, b + cam_up * halo_eps, halo_col);
            }
            if !wb.curve_on_surf.preview_closed {
                if let (Some(&p0), Some(&p1)) = (pts.first(), pts.last()) {
                    gizmos.sphere(Isometry3d::from_translation(p0), cv_r * 1.15, main_col);
                    gizmos.sphere(Isometry3d::from_translation(p1), cv_r * 1.15, main_col);
                }
            }
        }
        if let Some(hp) = wb.curve_on_surf.hover_pos {
            let hn = wb.curve_on_surf.hover_normal.unwrap_or(Vec3::Z);
            gizmos.sphere(
                Isometry3d::from_translation(hp + hn * lift),
                cv_r * (if is_sliding { 1.45 } else { 1.15 }),
                if is_sliding {
                    Color::srgb(0.18, 0.94, 0.56)
                } else {
                    main_col
                },
            );
        }
    }

    // 8. Stitch & Heal picked edges (quad & SuperSurface trim edges)
    if wb.tool == SurfaceToolKind::SplitStitchHeal
        && wb.split_stitch_mode == SplitStitchSubMode::StitchHeal
    {
        for pick in [wb.stitch_first.as_ref(), wb.stitch_second.as_ref()]
            .into_iter()
            .flatten()
        {
            if let Some(c) = lookup.resolve_edge(&pick.1, false) {
                for w in c.points.windows(2) {
                    gizmos.line(w[0], w[1], Color::srgb(0.14, 0.85, 0.52));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cad_sketch::{CurvePrimitiveKind, CurveSegment};

    #[test]
    fn blend_single_polyline_subedge_picking_and_resolve() {
        let mut sk = SketchData::default();
        let rad = 1.5_f32;
        for i in 0..6 {
            let a = std::f32::consts::TAU * (i as f32 / 6.0);
            sk.add_point(Vec3::new(rad * a.cos(), rad * a.sin(), 0.0));
        }
        let seg_id = 1_u64;
        sk.segments.push(CurveSegment {
            id: seg_id,
            kind: CurvePrimitiveKind::Polyline,
            point_indices: (0..6).collect(),
            closed: true,
            is_construction: false,
            weights: vec![1.0; 6],
            bezier_degree: 1,
            nurbs_degree: 1,
            auto_degree: true,
            nurbs_knots: Vec::new(),
            handles: Default::default(),
            plane_normal: Some([0.0, 0.0, 1.0]),
            expanded: false,
        });
        let poly = sk.evaluate_target_raw_polyline(
            crate::cad_sketch::EdgeTargetRef::Segment(seg_id),
            Vec3::Z,
            0.008,
        );
        let sub = extract_polyline_subedges(&poly, true);
        assert_eq!(sub.len(), 6, "hexagon must split into 6 individual straight edges");

        let mut sk_map = HashMap::new();
        sk_map.insert(1_u64, ("HexSketch".to_owned(), sk, Transform::IDENTITY, true));
        let lookup = SceneEdgeLookup {
            sketches: sk_map,
            surfaces: HashMap::new(),
        };

        let e0 = lookup
            .resolve_edge(
                &SurfaceEdgeSource::SketchCurve {
                    sketch_order: 1,
                    target: SketchCurveTarget::SegmentEdge { seg_id, edge_idx: 0 },
                },
                false,
            )
            .expect("edge 0 resolves");
        let e3 = lookup
            .resolve_edge(
                &SurfaceEdgeSource::SketchCurve {
                    sketch_order: 1,
                    target: SketchCurveTarget::SegmentEdge { seg_id, edge_idx: 3 },
                },
                false,
            )
            .expect("edge 3 resolves");

        let mid0 = (e0.start() + e0.end()) * 0.5;
        let mid3 = (e3.start() + e3.end()) * 0.5;
        assert!(
            mid0.distance(mid3) > 2.2,
            "resolved opposite polygon edges collided instead of separating: {}",
            mid0.distance(mid3)
        );

        let (blend_nurbs, blend_ex) = solve_blend_surface(
            &e0,
            &e3,
            ContinuityOrder::G1,
            ContinuityOrder::G1,
            1.0,
            1.0,
            true,
            [1.0, 1.0],
        );
        assert!(blend_ex.is_some());
        let center = blend_nurbs.evaluate_pos(0.5, 0.5);
        assert!(center.length() < 0.35, "blend between opposite hexagon edges off-center: {center}");
    }
}
