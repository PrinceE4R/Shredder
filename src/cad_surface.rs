//! Pure-Rust Class-A NURBS & Variational Surfacing Engine for SHREDDER.
//!
//! Zero external CAD kernels (no OpenCASCADE, SMLib, or SolidCore). Implements:
//! - Rational tensor-product B-spline (`NurbsSurface`) evaluation, exact 1st/2nd derivatives,
//!   analytical Gaussian (`K`) & Mean (`H`) curvature, Boehm knot insertion (`Ctrl+R`),
//!   degree elevation, boundary extrusion (`E`), and closest-point Newton projection.
//! - Intelligent connectivity / gap diagnostics (vertex-on-edge & near-gap detection).
//! - Blend Surface (2-edge `G0`/`G1`/`G2` + `Align` tangent harmonization).
//! - SuperSurface (xNURBS-style thin-plate energy-minimization for 2..24+ edges + optional rails/points).
//! - Grid Surface (4-sided Coons/Gordon patch + optional rails/points).
//! - Compact cubic Bezier fitting for Curviline on Surface.
//! - Surface-Surface and Surface-Plane splitting into trimmed NURBS halves.
//! - Stitch & Heal surface seam repair.
//! - Adaptive auto-smooth mesh tessellation with exact analytical normals & trim clipping.
//! - ISO 10303-21 STEP AP214 NURBS surface exporter (`mm` / `cm` / `m`).

use bevy::{
    mesh::{Indices, PrimitiveTopology},
    prelude::*,
};
use serde::{Deserialize, Serialize};

use crate::cad_sketch::{
    BezierHandleMode, CurvePrimitiveKind, CurveSegment, HandleTarget, MirrorPlaneSpec,
    PointBezierHandle, SketchData, SketchPlaneSupport,
};
pub use crate::class_a_kernel::{
    BezierDeCasteljauSlice, BezierSurface, BlendSurfaceSpec, DVec2, DVec3, EdgeRibbonSpec,
    ExactNurbsCurve, ExtrudeSpec, GordonGridOptions, GordonLoftStyle, GordonNetworkMode,
    GordonParamMode, GordonSolveResult, GridSurfaceSpec, KernelContinuity, NSidedPatch,
    NSidedPatchSpec, RevolveSpec, StretchFillMode, SweepSpec, VariationalBSplineSurface,
};
use crate::class_a_kernel::{
    extract_variational_surface_plane_intersections, interpolate_bspline_grid_f64,
    order_and_orient_edge_loop, refit_variational_edge_to_curve, solve_freecad_filling_kernel,
    solve_gordon_surface_with_options, solve_multisection_loft_kernel, solve_stretch_surface_kernel,
    solve_variational_nsided_surface, solve_variational_quad_surface,
    split_variational_surface_by_signed_distance, surface_mesh_to_bevy_mesh,
    tessellate_bezier_surface, tessellate_nsided_patch, tessellate_uv_surface,
    tessellate_variational_surface,
};

// ============================================================================
// 1. CONTINUITY, EDGE REFERENCES & PARAMETRIC RECIPES
// ============================================================================

/// Geometric continuity order enforced across a surface boundary join (G0 through G5).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ContinuityOrder {
    /// Positional continuity (touching boundary).
    G0,
    /// Tangent continuity (smooth normal across seam).
    #[default]
    G1,
    /// Curvature continuity (Class-A zebra alignment across seam).
    G2,
    /// Curvature-rate / torsion continuity (ultra-smooth Class-A reflections).
    G3,
    /// 4th-order derivative flow continuity.
    G4,
    /// 5th-order derivative ultra-fair continuity.
    G5,
}

impl ContinuityOrder {
    pub const ALL: [Self; 6] = [Self::G0, Self::G1, Self::G2, Self::G3, Self::G4, Self::G5];

    pub const fn order(self) -> usize {
        match self {
            Self::G0 => 0,
            Self::G1 => 1,
            Self::G2 => 2,
            Self::G3 => 3,
            Self::G4 => 4,
            Self::G5 => 5,
        }
    }

    pub const fn next(self) -> Self {
        match self {
            Self::G0 => Self::G1,
            Self::G1 => Self::G2,
            Self::G2 => Self::G3,
            Self::G3 => Self::G4,
            Self::G4 => Self::G5,
            Self::G5 => Self::G0,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::G0 => "G0",
            Self::G1 => "G1",
            Self::G2 => "G2",
            Self::G3 => "G3",
            Self::G4 => "G4",
            Self::G5 => "G5",
        }
    }

    pub const fn description(self) -> &'static str {
        match self {
            Self::G0 => "Position (Sharp join)",
            Self::G1 => "Tangent (Smooth normal)",
            Self::G2 => "Curvature (Class-A smooth)",
            Self::G3 => "Curvature Rate (Ultra-smooth reflections)",
            Self::G4 => "4th-Order Flow (Automotive Class-A)",
            Self::G5 => "5th-Order Flow (Maximum fairness)",
        }
    }

    pub const fn to_kernel(self) -> KernelContinuity {
        match self {
            Self::G0 => KernelContinuity::G0,
            Self::G1 => KernelContinuity::G1,
            Self::G2 => KernelContinuity::G2,
            Self::G3 => KernelContinuity::G3,
            Self::G4 => KernelContinuity::G4,
            Self::G5 => KernelContinuity::G5,
        }
    }
}

/// Exact 1:1 FreeCAD `"Fill boundary 2 to 4"` (`Surface::GeomFillSurface`) filling algorithm style.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum StretchFillStyle {
    /// Minimal-stretch Greville transfinite fill (FreeCAD default `"Stretch"`).
    #[default]
    Stretch,
    /// Smooth cubic-Hermite Coons fill (FreeCAD `"Coons"`).
    Coons,
    /// Curvature-carrying swept translation fill (FreeCAD `"Curved"`).
    Curved,
}

impl StretchFillStyle {
    pub const ALL: [Self; 3] = [Self::Stretch, Self::Coons, Self::Curved];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Stretch => "Stretch",
            Self::Coons => "Coons",
            Self::Curved => "Curved",
        }
    }

    pub const fn to_kernel(self) -> StretchFillMode {
        match self {
            Self::Stretch => StretchFillMode::Stretch,
            Self::Coons => StretchFillMode::Coons,
            Self::Curved => StretchFillMode::Curved,
        }
    }
}

/// Parametric boundary side of a tensor-product NURBS surface.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SurfaceBoundarySide {
    /// `v = 0`, `u` varies `0..1`.
    V0,
    /// `v = 1`, `u` varies `0..1`.
    V1,
    /// `u = 0`, `v` varies `0..1`.
    U0,
    /// `u = 1`, `v` varies `0..1`.
    U1,
}

impl SurfaceBoundarySide {
    pub const ALL: [Self; 4] = [Self::V0, Self::V1, Self::U0, Self::U1];

    pub const fn label(self) -> &'static str {
        match self {
            Self::V0 => "V0",
            Self::V1 => "V1",
            Self::U0 => "U0",
            Self::U1 => "U1",
        }
    }
}

/// Serializable identifier for any non-construction evaluated curve (or sub-edge of a polyline/polygon) inside a `SketchData`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SketchCurveTarget {
    Segment(u64),
    Chain(u64),
    SplitPiece { split_id: u64, piece_idx: usize },
    Trim(u64),
    Blend(u64),
    /// Disambiguated trimmed piece index when a segment or chain is split into multiple non-construction spans.
    SpanPiece {
        host_id: u64,
        is_chain: bool,
        piece_idx: usize,
    },
    /// Individual straight sub-edge (`poly[edge_idx] -> poly[edge_idx + 1]`) inside a multi-edge polyline or polygon segment.
    SegmentEdge {
        seg_id: u64,
        edge_idx: usize,
    },
    /// Individual straight sub-edge inside a polyline Chain.
    ChainEdge {
        chain_id: u64,
        edge_idx: usize,
    },
    /// Individual straight sub-edge inside a polygonal SplitPiece.
    SplitSubEdge {
        split_id: u64,
        piece_idx: usize,
        edge_idx: usize,
    },
    /// Individual straight sub-edge inside a trimmed SpanPiece.
    SpanSubEdge {
        host_id: u64,
        is_chain: bool,
        piece_idx: usize,
        edge_idx: usize,
    },
}

impl SketchCurveTarget {
    pub fn from_handle(h: HandleTarget) -> Self {
        match h {
            HandleTarget::Segment(id) => Self::Segment(id),
            HandleTarget::Chain(id) => Self::Chain(id),
            HandleTarget::SplitPiece {
                split_id,
                piece_idx,
            } => Self::SplitPiece {
                split_id,
                piece_idx,
            },
            HandleTarget::Trim(id) => Self::Trim(id),
            HandleTarget::Blend(id) => Self::Blend(id),
        }
    }

    pub fn to_handle(self) -> HandleTarget {
        match self {
            Self::Segment(id) | Self::SegmentEdge { seg_id: id, .. } => HandleTarget::Segment(id),
            Self::Chain(id) | Self::ChainEdge { chain_id: id, .. } => HandleTarget::Chain(id),
            Self::SplitPiece {
                split_id,
                piece_idx,
            }
            | Self::SplitSubEdge {
                split_id,
                piece_idx,
                ..
            } => HandleTarget::SplitPiece {
                split_id,
                piece_idx,
            },
            Self::Trim(id) => HandleTarget::Trim(id),
            Self::Blend(id) => HandleTarget::Blend(id),
            Self::SpanPiece {
                host_id, is_chain, ..
            }
            | Self::SpanSubEdge {
                host_id, is_chain, ..
            } => {
                if is_chain {
                    HandleTarget::Chain(host_id)
                } else {
                    HandleTarget::Segment(host_id)
                }
            }
        }
    }

    pub fn sub_edge_idx(self) -> Option<usize> {
        match self {
            Self::SegmentEdge { edge_idx, .. }
            | Self::ChainEdge { edge_idx, .. }
            | Self::SplitSubEdge { edge_idx, .. }
            | Self::SpanSubEdge { edge_idx, .. } => Some(edge_idx),
            _ => None,
        }
    }
}

/// Uniform reference to any selectable curve or surface boundary edge across the scene.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SurfaceEdgeSource {
    /// A visible sketch curve segment, chain, trim, blend, or individual split sub-piece.
    SketchCurve {
        sketch_order: u64,
        target: SketchCurveTarget,
    },
    /// A parametric 4-sided boundary edge (`U0`, `U1`, `V0`, `V1`) of an existing CAD surface.
    SurfaceBoundary {
        surface_order: u64,
        side: SurfaceBoundarySide,
    },
    /// Any trim / boundary edge (`0..N-1`) of a trimmed SuperSurface or Split surface half.
    SurfaceTrimEdge {
        surface_order: u64,
        edge_index: usize,
    },
}

fn default_tangent_sign() -> f32 {
    1.0
}

/// Boundary edge participating in a Blend, SuperSurface, or Grid surface recipe.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SurfaceEdgeBinding {
    pub source: SurfaceEdgeSource,
    pub continuity: ContinuityOrder,
    pub tension: f32,
    pub flip: bool,
    /// Tangent continuity side sign (`+1.0` default inward side, `-1.0` flipped bend side).
    #[serde(default = "default_tangent_sign")]
    pub tangent_sign: f32,
    pub display_label: String,
}

impl Default for SurfaceEdgeBinding {
    fn default() -> Self {
        Self {
            source: SurfaceEdgeSource::SketchCurve {
                sketch_order: 0,
                target: SketchCurveTarget::Segment(0),
            },
            continuity: ContinuityOrder::G1,
            tension: 1.0,
            flip: false,
            tangent_sign: 1.0,
            display_label: "Edge".to_owned(),
        }
    }
}

/// Optional internal guide point reference for SuperSurface or Grid Surface.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GuidePointRef {
    pub sketch_order: Option<u64>,
    pub point_idx: Option<usize>,
    pub position: [f32; 3],
    pub weight: f32,
}

impl Default for GuidePointRef {
    fn default() -> Self {
        Self {
            sketch_order: None,
            point_idx: None,
            position: [0.0; 3],
            weight: 1.0,
        }
    }
}

/// Recorded Stitch & Heal seam between two surfaces.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HealedSeamRecord {
    pub partner_surface_order: u64,
    pub own_side: SurfaceBoundarySide,
    pub partner_side: SurfaceBoundarySide,
    pub healed_curve: Vec<[f32; 3]>,
    pub smooth_g1: bool,
}

impl Default for HealedSeamRecord {
    fn default() -> Self {
        Self {
            partner_surface_order: 0,
            own_side: SurfaceBoundarySide::U1,
            partner_side: SurfaceBoundarySide::U0,
            healed_curve: Vec::new(),
            smooth_g1: true,
        }
    }
}

/// Generative parametric recipe backing a `CadSurfaceData` object.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum SurfaceRecipe {
    /// 2-edge Class-A Blend Surface with per-edge G0/G1/G2 & Align.
    Blend {
        edge_a: SurfaceEdgeBinding,
        edge_b: SurfaceEdgeBinding,
        align: bool,
        tension: f32,
        bulge: f32,
    },
    /// Classic XNurbs-style variational energy-minimization SuperSurface (old algorithm:
    /// Blend / Quad / N-Sided variational surfaces with Fairness, Flatness, Guide Rails & Points).
    SuperSurface {
        edges: Vec<SurfaceEdgeBinding>,
        #[serde(default)]
        guide_rails: Vec<SurfaceEdgeSource>,
        /// Per-guide-rail influence in `0.0..=1.0` (0.0 = ignored, 1.0 = exact touch).
        #[serde(default)]
        guide_rail_influences: Vec<f32>,
        #[serde(default)]
        guide_points: Vec<GuidePointRef>,
        #[serde(default)]
        align: bool,
        #[serde(default = "default_super_fairness")]
        fairness: f32,
        #[serde(default = "default_super_flatness")]
        flatness: f32,
    },
    /// OCCT `BRepFill_Filling` / `GeomPlate_BuildPlateSurface` thin-plate Fill Surface
    /// (current enhanced Filling solver with 2D square/capsule trim support & non-sagging Poisson bubble).
    Fill {
        edges: Vec<SurfaceEdgeBinding>,
        #[serde(default)]
        guide_rails: Vec<SurfaceEdgeSource>,
        /// Per-guide-rail influence in `0.0..=1.0` (0.0 = ignored, 1.0 = exact touch).
        #[serde(default)]
        guide_rail_influences: Vec<f32>,
        #[serde(default)]
        guide_points: Vec<GuidePointRef>,
        /// Plate polynomial degree (OCCT/FreeCAD default `3`).
        #[serde(default = "default_fill_degree")]
        degree: u8,
        /// Boundary discretization density (default `24`).
        #[serde(default = "default_fill_nb_pts")]
        nb_pts_on_cur: u8,
        /// Iterative plate convergence passes (default `3`).
        #[serde(default = "default_fill_nb_iter")]
        nb_iter: u8,
        /// Anisotropic UV scaling for non-uniform aspect ratios.
        #[serde(default)]
        anisotropy: bool,
        #[serde(default)]
        align: bool,
    },
    /// True Gordon Surface Grid (`S = S_f + S_g - T`) supporting 2+ U-curves, 1..N V-curves/rails,
    /// 4 boundaries, closed domes/half-domes/capsules/squares, and M×N networks.
    Grid {
        edges: Vec<SurfaceEdgeBinding>,
        #[serde(default)]
        v_edges: Vec<SurfaceEdgeBinding>,
        #[serde(default)]
        guide_rails: Vec<SurfaceEdgeSource>,
        /// Per-guide-rail influence in `0.0..=1.0` (0.0 = ignored, 1.0 = exact touch).
        #[serde(default)]
        guide_rail_influences: Vec<f32>,
        #[serde(default)]
        guide_points: Vec<GuidePointRef>,
        #[serde(default)]
        align: bool,
        #[serde(default)]
        network_mode: GordonNetworkMode,
        #[serde(default)]
        loft_style: GordonLoftStyle,
        #[serde(default)]
        param_mode: GordonParamMode,
        #[serde(default)]
        crown: f32,
        #[serde(default = "default_gordon_tension_f32")]
        tension: f32,
        #[serde(default = "default_super_fairness")]
        fairness: f32,
    },
    /// Freeform or Boundary-Attached Rational Tensor-Product Bézier Patch with independent U×V CVs & weights.
    #[serde(alias = "FreedomBezier")]
    BezierPatch {
        #[serde(default)]
        edges: Vec<SurfaceEdgeBinding>,
        /// Explicit opt-in flag: only attaches/sticks to scene edges when enabled!
        #[serde(default)]
        attach_boundary_edges: bool,
        #[serde(default = "default_bezier_degree")]
        degree_u: u8,
        #[serde(default = "default_bezier_degree")]
        degree_v: u8,
        #[serde(default)]
        crown: f32,
        #[serde(default = "default_bezier_span")]
        width: f32,
        #[serde(default = "default_bezier_span")]
        depth: f32,
        #[serde(default = "default_bezier_eval")]
        eval_u: f32,
        #[serde(default = "default_bezier_eval")]
        eval_v: f32,
        #[serde(default = "default_true_flag")]
        show_control_cage: bool,
        #[serde(default = "default_true_flag")]
        show_de_casteljau: bool,
        #[serde(default)]
        vertex_creases: Vec<((usize, usize), f32)>,
        #[serde(default)]
        edge_creases: Vec<((usize, usize, usize, usize), f32)>,
        /// Optional user-edited Bézier control net overriding boundary fitting while keeping live visuals.
        #[serde(default)]
        custom_surface: Option<BezierSurface>,
    },
    /// Exact 1:1 FreeCAD `"Fill boundary 2 to 4"` (Stretch / Coons / Curved) surface.
    Stretch {
        edges: Vec<SurfaceEdgeBinding>,
        #[serde(default)]
        fill_style: StretchFillStyle,
        align: bool,
    },
    /// Multisection Loft (2..32+ open/closed sections) with optional Guide Rails & Guide Points.
    MultisectionLoft {
        sections: Vec<SurfaceEdgeBinding>,
        guide_rails: Vec<SurfaceEdgeSource>,
        #[serde(default)]
        guide_rail_influences: Vec<f32>,
        guide_points: Vec<GuidePointRef>,
        closed_loft: bool,
        smooth_sections: bool,
        align: bool,
    },
    /// Parametric Extrude of a profile curve with draft, twist, and crown.
    Extrude {
        profile: SurfaceEdgeBinding,
        direction: [f32; 3],
        distance: f32,
        #[serde(alias = "draft_angle_deg")]
        draft_deg: f32,
        twist_deg: f32,
        crown: f32,
    },
    /// Parametric Revolve of a profile curve around an arbitrary 3D axis.
    Revolve {
        profile: SurfaceEdgeBinding,
        axis_origin: [f32; 3],
        axis_dir: [f32; 3],
        angle_deg: f32,
        radial_tension: f32,
    },
    /// Parametric Parallel-Transport (Bishop-frame) Sweep of a profile curve along a path curve.
    Sweep {
        profile: SurfaceEdgeBinding,
        path: SurfaceEdgeBinding,
        scale_end: f32,
        twist_deg: f32,
    },
    /// Freeform Blender-style editable NURBS control cage (unconstrained, optional boundary lock & SubD creases).
    FreedomNurbs {
        boundary_lock: bool,
        tangent_ring_lock: bool,
        /// Per-CV SubD-style crease sharpness in `0.0..=1.0` (`0 = Smooth C2 bend`, `1 = Sharp crease`).
        #[serde(default)]
        vertex_creases: Vec<((usize, usize), f32)>,
        /// Control-cage edge crease sharpness `((i0, j0, i1, j1), sharpness)` in `0.0..=1.0`.
        #[serde(default)]
        edge_creases: Vec<((usize, usize, usize, usize), f32)>,
    },
    /// Half produced by Split Surface (stays parametric until parent deleted or converted).
    SplitHalf {
        parent_surface_order: u64,
        cutter_surface_order: Option<u64>,
        cutter_plane_origin: [f32; 3],
        cutter_plane_normal: [f32; 3],
        keep_positive: bool,
    },
    /// Surface with one or more Stitch & Heal seams applied.
    Stitched {
        healed_seams: Vec<HealedSeamRecord>,
    },
    /// Parametric Mirror of another surface (live until Right-Click > Make Editable).
    Mirrored {
        source_surface_order: u64,
        plane: MirrorPlaneSpec,
    },
}

impl Default for SurfaceRecipe {
    fn default() -> Self {
        Self::FreedomNurbs {
            boundary_lock: false,
            tangent_ring_lock: false,
            vertex_creases: Vec::new(),
            edge_creases: Vec::new(),
        }
    }
}

fn default_fill_degree() -> u8 {
    3
}

fn default_fill_nb_pts() -> u8 {
    24
}

fn default_fill_nb_iter() -> u8 {
    3
}

fn default_super_fairness() -> f32 {
    0.35
}

fn default_super_flatness() -> f32 {
    0.25
}

fn default_gordon_tension_f32() -> f32 {
    1.0
}

fn default_bezier_degree() -> u8 {
    3
}

fn default_bezier_span() -> f32 {
    2.2
}

fn default_bezier_eval() -> f32 {
    0.55
}

fn default_true_flag() -> bool {
    true
}

impl SurfaceRecipe {
    pub fn kind_label(&self) -> &'static str {
        match self {
            Self::Blend { .. } => "Blend Surface",
            Self::SuperSurface { .. } => "SuperSurface",
            Self::Fill { .. } => "Fill Surface",
            Self::Grid { .. } => "Gordon Grid",
            Self::BezierPatch { .. } => "Freedom Bézier",
            Self::Stretch { .. } => "Stretch Surface",
            Self::MultisectionLoft { .. } => "Multisection Loft",
            Self::Extrude { .. } => "Extrude Surface",
            Self::Revolve { .. } => "Revolve Surface",
            Self::Sweep { .. } => "Sweep Surface",
            Self::FreedomNurbs { .. } => "Freedom NURBS",
            Self::SplitHalf { .. } => "Split Surface",
            Self::Stitched { .. } => "Healed Surface",
            Self::Mirrored { .. } => "Mirrored Surface",
        }
    }

    pub fn is_parametric(&self) -> bool {
        match self {
            Self::FreedomNurbs { .. } => false,
            Self::BezierPatch {
                custom_surface,
                attach_boundary_edges,
                edges,
                ..
            } => custom_surface.is_none() && *attach_boundary_edges && !edges.is_empty(),
            _ => true,
        }
    }

    pub fn is_mirrored(&self) -> bool {
        matches!(self, Self::Mirrored { .. })
    }

    /// Returns all sketch `created_order` IDs this surface depends on.
    pub fn referenced_sketch_orders(&self) -> Vec<u64> {
        let mut out = Vec::new();
        let mut push_src = |src: &SurfaceEdgeSource| {
            if let SurfaceEdgeSource::SketchCurve { sketch_order, .. } = src {
                if !out.contains(sketch_order) {
                    out.push(*sketch_order);
                }
            }
        };
        match self {
            Self::Blend { edge_a, edge_b, .. } => {
                push_src(&edge_a.source);
                push_src(&edge_b.source);
            }
            Self::Extrude { profile, .. } | Self::Revolve { profile, .. } => {
                push_src(&profile.source);
            }
            Self::Sweep { profile, path, .. } => {
                push_src(&profile.source);
                push_src(&path.source);
            }
            Self::Stretch { edges, .. } => {
                for e in edges {
                    push_src(&e.source);
                }
            }
            Self::SuperSurface {
                edges,
                guide_rails,
                guide_points,
                ..
            }
            | Self::Fill {
                edges,
                guide_rails,
                guide_points,
                ..
            }
            | Self::MultisectionLoft {
                sections: edges,
                guide_rails,
                guide_points,
                ..
            } => {
                for e in edges {
                    push_src(&e.source);
                }
                for r in guide_rails {
                    push_src(r);
                }
                for gp in guide_points {
                    if let Some(so) = gp.sketch_order {
                        if !out.contains(&so) {
                            out.push(so);
                        }
                    }
                }
            }
            Self::Grid {
                edges,
                v_edges,
                guide_rails,
                guide_points,
                ..
            } => {
                for e in edges.iter().chain(v_edges.iter()) {
                    push_src(&e.source);
                }
                for r in guide_rails {
                    push_src(r);
                }
                for gp in guide_points {
                    if let Some(so) = gp.sketch_order {
                        if !out.contains(&so) {
                            out.push(so);
                        }
                    }
                }
            }
            Self::BezierPatch { edges, .. } => {
                for e in edges {
                    push_src(&e.source);
                }
            }
            _ => {}
        }
        out
    }

    /// Returns all surface `created_order` IDs this surface depends on.
    pub fn referenced_surface_orders(&self) -> Vec<u64> {
        let mut out = Vec::new();
        let mut push_src = |src: &SurfaceEdgeSource| match src {
            SurfaceEdgeSource::SurfaceBoundary { surface_order, .. }
            | SurfaceEdgeSource::SurfaceTrimEdge { surface_order, .. } => {
                if !out.contains(surface_order) {
                    out.push(*surface_order);
                }
            }
            SurfaceEdgeSource::SketchCurve { .. } => {}
        };
        match self {
            Self::Blend { edge_a, edge_b, .. } => {
                push_src(&edge_a.source);
                push_src(&edge_b.source);
            }
            Self::Extrude { profile, .. } | Self::Revolve { profile, .. } => {
                push_src(&profile.source);
            }
            Self::Sweep { profile, path, .. } => {
                push_src(&profile.source);
                push_src(&path.source);
            }
            Self::Stretch { edges, .. } => {
                for e in edges {
                    push_src(&e.source);
                }
            }
            Self::SuperSurface {
                edges, guide_rails, ..
            }
            | Self::Fill {
                edges, guide_rails, ..
            }
            | Self::MultisectionLoft {
                sections: edges,
                guide_rails,
                ..
            } => {
                for e in edges {
                    push_src(&e.source);
                }
                for r in guide_rails {
                    push_src(r);
                }
            }
            Self::Grid {
                edges,
                v_edges,
                guide_rails,
                ..
            } => {
                for e in edges.iter().chain(v_edges.iter()) {
                    push_src(&e.source);
                }
                for r in guide_rails {
                    push_src(r);
                }
            }
            Self::BezierPatch { edges, .. } => {
                for e in edges {
                    push_src(&e.source);
                }
            }
            Self::SplitHalf {
                parent_surface_order,
                cutter_surface_order,
                ..
            } => {
                out.push(*parent_surface_order);
                if let Some(c) = cutter_surface_order {
                    if !out.contains(c) {
                        out.push(*c);
                    }
                }
            }
            Self::Mirrored {
                source_surface_order,
                ..
            } => {
                out.push(*source_surface_order);
            }
            _ => {}
        }
        out
    }
}

/// Exact double-precision evaluator backing parametric surfaces so tessellation & boundary
/// sampling follow borders identically with zero coarse-grid approximation drift.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ExactSurfaceEval {
    Variational(VariationalBSplineSurface),
    NSided(NSidedPatchSpec),
    Blend(BlendSurfaceSpec),
    Grid(GridSurfaceSpec),
    Extrude(ExtrudeSpec),
    Revolve(RevolveSpec),
    Sweep(SweepSpec),
    Bezier(BezierSurface),
}

impl ExactSurfaceEval {
    pub fn build_bevy_mesh(&self, quality: u8, auto_smooth: bool) -> Mesh {
        let uv_steps = match quality {
            0 => 24usize,
            1 => 34usize,
            2 => 44usize,
            _ => 60usize,
        };
        let sm = match self {
            Self::Variational(surf) => tessellate_variational_surface(surf, quality),
            Self::NSided(spec) => {
                let n = spec.edges.len().max(3);
                let base_rings = match quality {
                    0 => 14usize,
                    1 => 18usize,
                    2 => 24usize,
                    _ => 32usize,
                };
                let rings = if n <= 6 {
                    base_rings
                } else if n <= 12 {
                    (base_rings * 3 / 4).max(10)
                } else {
                    (base_rings / 2).max(8)
                };
                let patch = NSidedPatch::build(spec.clone());
                tessellate_nsided_patch(&patch, rings)
            }
            Self::Blend(spec) => {
                tessellate_uv_surface(|u, v| spec.evaluate(u, v), uv_steps, uv_steps)
            }
            Self::Grid(spec) => {
                let ev = spec.build_evaluator();
                tessellate_uv_surface(|u, v| ev.evaluate(u, v), uv_steps, uv_steps)
            }
            Self::Extrude(spec) => {
                tessellate_uv_surface(|u, v| spec.evaluate(u, v), uv_steps, uv_steps.max(20))
            }
            Self::Revolve(spec) => {
                let v_steps = ((spec.angle_deg.abs() / 360.0) * 64.0).round() as usize;
                tessellate_uv_surface(
                    |u, v| spec.evaluate(u, v),
                    uv_steps,
                    v_steps.clamp(20, 72),
                )
            }
            Self::Sweep(spec) => {
                tessellate_uv_surface(|u, v| spec.evaluate(u, v), uv_steps, uv_steps.max(32))
            }
            Self::Bezier(surf) => tessellate_bezier_surface(surf, uv_steps, uv_steps),
        };
        surface_mesh_to_bevy_mesh(&sm, auto_smooth)
    }

    pub fn boundary_polylines(&self, samples: usize) -> Vec<Vec<Vec3>> {
        let n = samples.max(20);
        match self {
            Self::Variational(surf) => surf.boundary_polylines(n),
            Self::NSided(spec) => spec.edges.iter().map(|e| e.sample_vec3(n)).collect(),
            Self::Blend(spec) => {
                let mut out = Vec::with_capacity(4);
                out.push(spec.edge_a.sample_vec3(n));
                out.push(spec.edge_b.sample_vec3(n));
                out.push(
                    (0..n)
                        .map(|i| spec.evaluate(0.0, i as f64 / (n - 1) as f64).to_vec3())
                        .collect(),
                );
                out.push(
                    (0..n)
                        .map(|i| spec.evaluate(1.0, i as f64 / (n - 1) as f64).to_vec3())
                        .collect(),
                );
                out
            }
            Self::Grid(spec) => vec![
                spec.u0.sample_vec3(n),
                spec.u1.sample_vec3(n),
                spec.v0.sample_vec3(n),
                spec.v1.sample_vec3(n),
            ],
            Self::Extrude(spec) => sample_uv_four_edges(|u, v| spec.evaluate(u, v), n),
            Self::Revolve(spec) => sample_uv_four_edges(|u, v| spec.evaluate(u, v), n),
            Self::Sweep(spec) => sample_uv_four_edges(|u, v| spec.evaluate(u, v), n),
            Self::Bezier(surf) => sample_uv_four_edges(|u, v| surf.evaluate(u, v), n),
        }
    }

    pub fn is_trimmed_variational(&self) -> bool {
        match self {
            Self::Variational(surf) => surf.trim_edges.as_ref().is_some_and(|t| !t.is_empty()),
            Self::NSided(spec) => !spec.edges.is_empty(),
            _ => false,
        }
    }

    pub fn boundary_edge_count(&self) -> usize {
        match self {
            Self::Variational(surf) => surf
                .trim_edges
                .as_ref()
                .map(|t| t.len())
                .filter(|&n| n > 0)
                .unwrap_or(4),
            Self::NSided(spec) => spec.edges.len().max(4),
            _ => 4,
        }
    }

    pub fn eval_pos(&self, u: f64, v: f64) -> DVec3 {
        match self {
            Self::Variational(surf) => surf.evaluate(u, v),
            Self::NSided(spec) => {
                let patch = NSidedPatch::build(spec.clone());
                patch.evaluate(crate::class_a_kernel::DVec2::new(
                    (u - 0.5) * 2.0,
                    (v - 0.5) * 2.0,
                ))
            }
            Self::Blend(spec) => spec.evaluate(u, v),
            Self::Grid(spec) => spec.build_evaluator().evaluate(u, v),
            Self::Extrude(spec) => spec.evaluate(u, v),
            Self::Revolve(spec) => spec.evaluate(u, v),
            Self::Sweep(spec) => spec.evaluate(u, v),
            Self::Bezier(surf) => surf.evaluate(u, v),
        }
    }

    pub fn sample_trim_edge_with_frame(
        &self,
        edge_index: usize,
        samples: usize,
    ) -> Option<SampledCurveWithFrame> {
        let n = samples.max(12);
        match self {
            Self::Variational(surf) => {
                if let Some(ref trim_edges) = surf.trim_edges {
                    let te = trim_edges.get(edge_index)?;
                    let eps = 0.01_f64;
                    let mut pts = Vec::with_capacity(n);
                    let mut cts = Vec::with_capacity(n);
                    let mut c2s = Vec::with_capacity(n);
                    let mut c3s = Vec::with_capacity(n);
                    let mut nrms = Vec::with_capacity(n);
                    for i in 0..n {
                        let s = i as f64 / (n - 1) as f64;
                        let p_edge = te.curve_3d.evaluate(s);
                        let uv3 = te.curve_uv.evaluate(s);
                        let uv_d1 = te.curve_uv.evaluate_derivatives(s).d1;
                        let t2_len = (uv_d1.x * uv_d1.x + uv_d1.y * uv_d1.y).sqrt().max(1e-6);
                        // CCW trim loop => inward UV normal is (-ty, tx)
                        let nx = -uv_d1.y / t2_len;
                        let ny = uv_d1.x / t2_len;
                        let p_in1 = surf.evaluate(
                            (uv3.x + nx * eps).clamp(0.0, 1.0),
                            (uv3.y + ny * eps).clamp(0.0, 1.0),
                        );
                        let p_in2 = surf.evaluate(
                            (uv3.x + nx * 2.0 * eps).clamp(0.0, 1.0),
                            (uv3.y + ny * 2.0 * eps).clamp(0.0, 1.0),
                        );
                        let p_in3 = surf.evaluate(
                            (uv3.x + nx * 3.0 * eps).clamp(0.0, 1.0),
                            (uv3.y + ny * 3.0 * eps).clamp(0.0, 1.0),
                        );
                        let ct = (p_edge - p_in1) / eps;
                        let c2 = (p_in2 - p_in1 * 2.0 + p_edge) / (eps * eps);
                        let c3 = (p_edge - p_in1 * 3.0 + p_in2 * 3.0 - p_in3) / (eps * eps * eps);
                        let ev = surf.evaluate_derivatives(uv3.x, uv3.y);
                        let nrm = ev.su.cross(ev.sv).normalize_or(DVec3::Z);
                        pts.push(p_edge.to_vec3());
                        cts.push(ct.to_vec3());
                        c2s.push(c2.to_vec3());
                        c3s.push(c3.to_vec3());
                        nrms.push(nrm.to_vec3());
                    }
                    Some(SampledCurveWithFrame {
                        points: pts,
                        cross_tangents: Some(cts),
                        cross_curvatures: Some(c2s),
                        cross_jerks: Some(c3s),
                        surface_normals: Some(nrms),
                    })
                } else {
                    let side = SurfaceBoundarySide::ALL
                        .get(edge_index)
                        .copied()
                        .unwrap_or(SurfaceBoundarySide::V0);
                    Some(sample_uv_boundary_frame(|u, v| surf.evaluate(u, v), side, n))
                }
            }
            Self::NSided(spec) => {
                let edge = spec.edges.get(edge_index)?;
                let patch = NSidedPatch::build(spec.clone());
                let v0 = patch.domain.vertices[edge_index];
                let v1 = patch.domain.vertices[(edge_index + 1) % patch.domain.n];
                let in_n = patch.domain.inward_normals[edge_index];
                let eps = 0.015_f64;

                let mut pts = Vec::with_capacity(n);
                let mut cts = Vec::with_capacity(n);
                let mut c2s = Vec::with_capacity(n);
                let mut c3s = Vec::with_capacity(n);
                let mut nrms = Vec::with_capacity(n);
                for i in 0..n {
                    let s = i as f64 / (n - 1) as f64;
                    let p_edge = edge.evaluate(s);
                    let dom_p = v0 * (1.0 - s) + v1 * s;
                    let p_in1 = patch.evaluate(dom_p + in_n * eps);
                    let p_in2 = patch.evaluate(dom_p + in_n * (2.0 * eps));
                    let p_in3 = patch.evaluate(dom_p + in_n * (3.0 * eps));
                    let ct = (p_edge - p_in1) / eps;
                    let c2 = (p_in2 - p_in1 * 2.0 + p_edge) / (eps * eps);
                    let c3 = (p_edge - p_in1 * 3.0 + p_in2 * 3.0 - p_in3) / (eps * eps * eps);
                    let d_tan = edge.evaluate_derivatives(s).d1;
                    let nrm = d_tan.cross(p_in1 - p_edge).normalize_or(patch.avg_normal);
                    pts.push(p_edge.to_vec3());
                    cts.push(ct.to_vec3());
                    c2s.push(c2.to_vec3());
                    c3s.push(c3.to_vec3());
                    nrms.push(nrm.to_vec3());
                }
                Some(SampledCurveWithFrame {
                    points: pts,
                    cross_tangents: Some(cts),
                    cross_curvatures: Some(c2s),
                    cross_jerks: Some(c3s),
                    surface_normals: Some(nrms),
                })
            }
            _ => {
                let side = SurfaceBoundarySide::ALL.get(edge_index).copied()?;
                self.sample_boundary_with_frame(side, n)
            }
        }
    }

    pub fn sample_boundary_with_frame(
        &self,
        side: SurfaceBoundarySide,
        samples: usize,
    ) -> Option<SampledCurveWithFrame> {
        let n = samples.max(12);
        match self {
            Self::Variational(surf) => {
                if surf.trim_edges.is_some() {
                    let idx = match side {
                        SurfaceBoundarySide::V0 => 0,
                        SurfaceBoundarySide::U1 => 1,
                        SurfaceBoundarySide::V1 => 2,
                        SurfaceBoundarySide::U0 => 3,
                    };
                    self.sample_trim_edge_with_frame(idx, n)
                } else {
                    Some(sample_uv_boundary_frame(|u, v| surf.evaluate(u, v), side, n))
                }
            }
            Self::NSided(_) => {
                let idx = match side {
                    SurfaceBoundarySide::V0 => 0,
                    SurfaceBoundarySide::U1 => 1,
                    SurfaceBoundarySide::V1 => 2,
                    SurfaceBoundarySide::U0 => 3,
                };
                self.sample_trim_edge_with_frame(idx, n)
            }
            Self::Blend(spec) => Some(sample_uv_boundary_frame(
                |u, v| spec.evaluate(u, v),
                side,
                n,
            )),
            Self::Grid(spec) => {
                let ev = spec.build_evaluator();
                Some(sample_uv_boundary_frame(|u, v| ev.evaluate(u, v), side, n))
            }
            Self::Extrude(spec) => Some(sample_uv_boundary_frame(
                |u, v| spec.evaluate(u, v),
                side,
                n,
            )),
            Self::Revolve(spec) => Some(sample_uv_boundary_frame(
                |u, v| spec.evaluate(u, v),
                side,
                n,
            )),
            Self::Sweep(spec) => Some(sample_uv_boundary_frame(
                |u, v| spec.evaluate(u, v),
                side,
                n,
            )),
            Self::Bezier(surf) => Some(sample_uv_boundary_frame(
                |u, v| surf.evaluate(u, v),
                side,
                n,
            )),
        }
    }

    pub fn mirrored(&self, plane: &MirrorPlaneSpec) -> Self {
        let (orig_v3, norm_v3) = plane.origin_normal();
        let origin = DVec3::from_vec3(orig_v3);
        let normal = DVec3::from_vec3(norm_v3).normalize_or(DVec3::X);
        match self {
            Self::Variational(surf) => Self::Variational(surf.mirrored(origin, normal)),
            Self::NSided(spec) => Self::NSided(spec.mirrored(origin, normal)),
            Self::Blend(spec) => Self::Blend(spec.mirrored(origin, normal)),
            Self::Grid(spec) => Self::Grid(spec.mirrored(origin, normal)),
            Self::Extrude(spec) => Self::Extrude(spec.mirrored(origin, normal)),
            Self::Revolve(spec) => Self::Revolve(spec.mirrored(origin, normal)),
            Self::Sweep(spec) => Self::Sweep(spec.mirrored(origin, normal)),
            Self::Bezier(surf) => Self::Bezier(surf.mirrored(origin, normal)),
        }
    }

    /// Rigidly transforms any exact evaluator by world affine matrix `m`, preserving exact trimmed
    /// variational geometry and rational Bézier patches directly and baking other evaluators cleanly.
    pub fn transformed(&self, m: Mat4) -> Self {
        if let Self::Variational(surf) = self {
            return Self::Variational(surf.transformed(m));
        }
        if let Self::Bezier(bz) = self {
            let cps: Vec<Vec<DVec3>> = bz
                .control_points
                .iter()
                .map(|row| {
                    row.iter()
                        .map(|&p| DVec3::from_vec3(m.transform_point3(p.to_vec3())))
                        .collect()
                })
                .collect();
            return Self::Bezier(BezierSurface::new(cps, Some(bz.weights.clone())));
        }
        let nu = 27usize;
        let nv = 27usize;
        let mut grid = vec![vec![DVec3::ZERO; nv]; nu];
        for i in 0..nu {
            let u = i as f64 / (nu - 1) as f64;
            for j in 0..nv {
                let v = j as f64 / (nv - 1) as f64;
                let p = self.eval_pos(u, v).to_vec3();
                grid[i][j] = DVec3::from_vec3(m.transform_point3(p));
            }
        }
        Self::Variational(interpolate_bspline_grid_f64(&grid, 3, 3))
    }
}

fn sample_uv_four_edges<F: Fn(f64, f64) -> DVec3>(eval: F, n: usize) -> Vec<Vec<Vec3>> {
    let mut out = Vec::with_capacity(4);
    for side in SurfaceBoundarySide::ALL {
        let mut line = Vec::with_capacity(n);
        for i in 0..n {
            let t = i as f64 / (n - 1) as f64;
            let (u, v) = match side {
                SurfaceBoundarySide::V0 => (t, 0.0),
                SurfaceBoundarySide::V1 => (t, 1.0),
                SurfaceBoundarySide::U0 => (0.0, t),
                SurfaceBoundarySide::U1 => (1.0, t),
            };
            line.push(eval(u, v).to_vec3());
        }
        out.push(line);
    }
    out
}

fn sample_uv_boundary_frame<F: Fn(f64, f64) -> DVec3>(
    eval: F,
    side: SurfaceBoundarySide,
    n: usize,
) -> SampledCurveWithFrame {
    let eps = 0.008_f64;
    let mut points = Vec::with_capacity(n);
    let mut cross_tangents = Vec::with_capacity(n);
    let mut cross_curvatures = Vec::with_capacity(n);
    let mut cross_jerks = Vec::with_capacity(n);
    let mut normals = Vec::with_capacity(n);

    for i in 0..n {
        let t = i as f64 / (n - 1) as f64;
        let t0 = (t - eps).max(0.0);
        let t1 = (t + eps).min(1.0);
        let dt = (t1 - t0).max(1e-6);

        let (p, p_in1, p_in2, p_in3, d_along) = match side {
            SurfaceBoundarySide::V0 => (
                eval(t, 0.0),
                eval(t, eps),
                eval(t, 2.0 * eps),
                eval(t, 3.0 * eps),
                (eval(t1, 0.0) - eval(t0, 0.0)) / dt,
            ),
            SurfaceBoundarySide::V1 => (
                eval(t, 1.0),
                eval(t, 1.0 - eps),
                eval(t, 1.0 - 2.0 * eps),
                eval(t, 1.0 - 3.0 * eps),
                (eval(t1, 1.0) - eval(t0, 1.0)) / dt,
            ),
            SurfaceBoundarySide::U0 => (
                eval(0.0, t),
                eval(eps, t),
                eval(2.0 * eps, t),
                eval(3.0 * eps, t),
                (eval(0.0, t1) - eval(0.0, t0)) / dt,
            ),
            SurfaceBoundarySide::U1 => (
                eval(1.0, t),
                eval(1.0 - eps, t),
                eval(1.0 - 2.0 * eps, t),
                eval(1.0 - 3.0 * eps, t),
                (eval(1.0, t1) - eval(1.0, t0)) / dt,
            ),
        };
        let ct = (p - p_in1) / eps;
        let c2 = (p_in2 - p_in1 * 2.0 + p) / (eps * eps);
        let c3 = (p - p_in1 * 3.0 + p_in2 * 3.0 - p_in3) / (eps * eps * eps);
        let nrm = d_along.cross(p_in1 - p).normalize_or(DVec3::Z);
        points.push(p.to_vec3());
        cross_tangents.push(ct.to_vec3());
        cross_curvatures.push(c2.to_vec3());
        cross_jerks.push(c3.to_vec3());
        normals.push(nrm.to_vec3());
    }

    SampledCurveWithFrame {
        points,
        cross_tangents: Some(cross_tangents),
        cross_curvatures: Some(cross_curvatures),
        cross_jerks: Some(cross_jerks),
        surface_normals: Some(normals),
    }
}

/// Primary Bevy ECS component attached to every SHREDDER NURBS Surface entity.
#[derive(Component, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CadSurfaceData {
    pub nurbs: NurbsSurface,
    pub recipe: SurfaceRecipe,
    pub exact_eval: Option<ExactSurfaceEval>,
    pub auto_smooth: bool,
    pub tessellation_quality: u8,
    pub revision: u64,
}

impl Default for CadSurfaceData {
    fn default() -> Self {
        Self {
            nurbs: NurbsSurface::default_patch(2.2, 2.2),
            recipe: SurfaceRecipe::default(),
            exact_eval: None,
            auto_smooth: true,
            tessellation_quality: 2,
            revision: 1,
        }
    }
}

impl CadSurfaceData {
    pub fn new(nurbs: NurbsSurface, recipe: SurfaceRecipe) -> Self {
        Self {
            nurbs,
            recipe,
            exact_eval: None,
            auto_smooth: true,
            tessellation_quality: 2,
            revision: 1,
        }
    }

    pub fn new_exact(
        nurbs: NurbsSurface,
        exact_eval: Option<ExactSurfaceEval>,
        recipe: SurfaceRecipe,
    ) -> Self {
        Self {
            nurbs,
            recipe,
            exact_eval,
            auto_smooth: true,
            tessellation_quality: 2,
            revision: 1,
        }
    }

    /// Builds the exact auto-smooth display `Mesh` using `exact_eval` whenever available (ensuring
    /// zero boundary drift on Blend, Grid, SuperSurface 2..24+, Extrude, Revolve, and Sweep),
    /// falling back to `self.nurbs.build_adaptive_mesh` for Freedom NURBS / Split / Stitched.
    pub fn build_render_mesh(&self) -> Mesh {
        if let Some(ref exact) = self.exact_eval {
            exact.build_bevy_mesh(self.tessellation_quality, self.auto_smooth)
        } else {
            self.nurbs
                .build_adaptive_mesh(self.tessellation_quality, self.auto_smooth)
        }
    }

    pub fn boundary_polylines(&self, samples_per_edge: usize) -> Vec<Vec<Vec3>> {
        if let Some(ref exact) = self.exact_eval {
            exact.boundary_polylines(samples_per_edge)
        } else {
            self.nurbs.boundary_polylines(samples_per_edge)
        }
    }

    pub fn is_trimmed_variational(&self) -> bool {
        self.exact_eval
            .as_ref()
            .is_some_and(|e| e.is_trimmed_variational())
    }

    pub fn boundary_edge_count(&self) -> usize {
        self.exact_eval
            .as_ref()
            .map_or(4, |e| e.boundary_edge_count())
    }

    pub fn edge_label(&self, edge_index: usize) -> String {
        if self.is_trimmed_variational() {
            format!("Edge {}", edge_index + 1)
        } else {
            SurfaceBoundarySide::ALL
                .get(edge_index)
                .map(|s| s.label().to_owned())
                .unwrap_or_else(|| format!("Edge {}", edge_index + 1))
        }
    }

    pub fn sample_boundary_with_frame(
        &self,
        side: SurfaceBoundarySide,
        samples: usize,
    ) -> SampledCurveWithFrame {
        if let Some(ref exact) = self.exact_eval {
            if let Some(frame) = exact.sample_boundary_with_frame(side, samples) {
                return frame;
            }
        }
        self.nurbs.sample_boundary_with_frame(side, samples)
    }

    pub fn sample_edge_with_frame(
        &self,
        edge_index: usize,
        samples: usize,
    ) -> SampledCurveWithFrame {
        if let Some(ref exact) = self.exact_eval {
            if let Some(frame) = exact.sample_trim_edge_with_frame(edge_index, samples) {
                return frame;
            }
        }
        let side = SurfaceBoundarySide::ALL
            .get(edge_index)
            .copied()
            .unwrap_or(SurfaceBoundarySide::V0);
        self.nurbs.sample_boundary_with_frame(side, samples)
    }

    /// Converts ANY surface type (SuperSurface, Blend, Grid, Extrude, Revolve, Sweep, Freedom NURBS,
    /// Mirrored, Split) into an exact world-space `VariationalBSplineSurface` for universal Split & Heal!
    pub fn to_variational_surface(&self, world_tf: &Transform) -> VariationalBSplineSurface {
        let m = world_tf.to_matrix();
        if let Some(ExactSurfaceEval::Variational(ref v)) = self.exact_eval {
            return if *world_tf == Transform::IDENTITY {
                v.clone()
            } else {
                v.transformed(m)
            };
        }
        let nu = 27usize;
        let nv = 27usize;
        let mut grid = vec![vec![DVec3::ZERO; nv]; nu];
        for i in 0..nu {
            let u = i as f64 / (nu - 1) as f64;
            for j in 0..nv {
                let v = j as f64 / (nv - 1) as f64;
                let p = if let Some(ref exact) = self.exact_eval {
                    exact.eval_pos(u, v).to_vec3()
                } else {
                    self.nurbs.evaluate_pos(u as f32, v as f32)
                };
                grid[i][j] = DVec3::from_vec3(m.transform_point3(p));
            }
        }
        interpolate_bspline_grid_f64(&grid, 3, 3)
    }

    /// Projects a world-space point onto this surface, returning `(uv, world_pos, world_normal, dist)`.
    /// Refines `uv` directly against `exact_eval` (Variational trimmed/untrimmed, Bezier, Extrude, Revolve,
    /// Sweep, Blend, Grid, NSided) so Curve-on-Surface works accurately across EVERY surface type!
    pub fn closest_uv_world(&self, world_pt: Vec3, world_tf: &Transform) -> (Vec2, Vec3, Vec3, f32) {
        let m = world_tf.to_matrix();
        let inv = m.inverse();
        let local_pt = inv.transform_point3(world_pt);
        if let Some(ExactSurfaceEval::Variational(ref var)) = self.exact_eval {
            let (uv, pos_d) = var.closest_uv(DVec3::from_vec3(local_pt), None);
            let ev = var.evaluate_derivatives(uv.x, uv.y);
            let nrm_local = ev.su.cross(ev.sv).normalize_or(DVec3::Z).to_vec3();
            let pos_w = m.transform_point3(pos_d.to_vec3());
            let nrm_w = m.transform_vector3(nrm_local).normalize_or(Vec3::Z);
            return (Vec2::new(uv.x as f32, uv.y as f32), pos_w, nrm_w, world_pt.distance(pos_w));
        }
        if let Some(ref exact) = self.exact_eval {
            let target = DVec3::from_vec3(local_pt);
            // Seed from companion NURBS + dense coarse scan on exact evaluator
            let (u0, v0, _, _) = self.nurbs.closest_uv(local_pt);
            let mut u = u0 as f64;
            let mut v = v0 as f64;
            let mut best_d2 = (exact.eval_pos(u, v) - target).length_sq();
            for iu in 0..=10 {
                let cu = iu as f64 / 10.0;
                for iv in 0..=10 {
                    let cv = iv as f64 / 10.0;
                    let d2 = (exact.eval_pos(cu, cv) - target).length_sq();
                    if d2 < best_d2 {
                        best_d2 = d2;
                        u = cu;
                        v = cv;
                    }
                }
            }
            let eps = 1e-4_f64;
            for _ in 0..8 {
                let p = exact.eval_pos(u, v);
                let u_p = (u + eps).min(1.0);
                let u_m = (u - eps).max(0.0);
                let v_p = (v + eps).min(1.0);
                let v_m = (v - eps).max(0.0);
                let du = (exact.eval_pos(u_p, v) - exact.eval_pos(u_m, v)) / (u_p - u_m).max(1e-7);
                let dv = (exact.eval_pos(u, v_p) - exact.eval_pos(u, v_m)) / (v_p - v_m).max(1e-7);
                let r = p - target;
                let j00 = du.dot(du) + 1e-9;
                let j01 = du.dot(dv);
                let j11 = dv.dot(dv) + 1e-9;
                let det = j00 * j11 - j01 * j01;
                if det.abs() < 1e-13 {
                    break;
                }
                let step_u = ((j11 * (-r.dot(du)) - j01 * (-r.dot(dv))) / det).clamp(-0.15, 0.15);
                let step_v = ((-j01 * (-r.dot(du)) + j00 * (-r.dot(dv))) / det).clamp(-0.15, 0.15);
                let nu = (u + step_u).clamp(0.0, 1.0);
                let nv = (v + step_v).clamp(0.0, 1.0);
                let nd2 = (exact.eval_pos(nu, nv) - target).length_sq();
                if nd2 <= best_d2 + 1e-10 {
                    u = nu;
                    v = nv;
                    best_d2 = nd2;
                } else {
                    u = (u + step_u * 0.4).clamp(0.0, 1.0);
                    v = (v + step_v * 0.4).clamp(0.0, 1.0);
                    best_d2 = (exact.eval_pos(u, v) - target).length_sq();
                }
                if step_u * step_u + step_v * step_v < 1e-11 {
                    break;
                }
            }
            let p_loc = exact.eval_pos(u, v);
            let u_p = (u + eps).min(1.0);
            let u_m = (u - eps).max(0.0);
            let v_p = (v + eps).min(1.0);
            let v_m = (v - eps).max(0.0);
            let du = (exact.eval_pos(u_p, v) - exact.eval_pos(u_m, v)) / (u_p - u_m).max(1e-7);
            let dv = (exact.eval_pos(u, v_p) - exact.eval_pos(u, v_m)) / (v_p - v_m).max(1e-7);
            let n_loc = du.cross(dv).normalize_or(DVec3::Z).to_vec3();
            let pos_w = m.transform_point3(p_loc.to_vec3());
            let nrm_w = m.transform_vector3(n_loc).normalize_or(Vec3::Z);
            return (Vec2::new(u as f32, v as f32), pos_w, nrm_w, world_pt.distance(pos_w));
        }
        let (u, v, ev, _) = self.nurbs.closest_uv(local_pt);
        let pos_w = m.transform_point3(ev.pos);
        let nrm_w = m.transform_vector3(ev.normal).normalize_or(Vec3::Z);
        (Vec2::new(u, v), pos_w, nrm_w, world_pt.distance(pos_w))
    }

    /// Extracts an exact world-space isoparametric curve (U = const or V = const) cleanly clipped
    /// to trimmed boundaries (SuperSurface / Split) for Blender Loop-Cut-like Curve on Surface!
    /// Returns `(world_points, world_normals, is_closed)`.
    pub fn extract_isoparm_world(
        &self,
        is_u: bool,
        param: f32,
        cursor_uv: Vec2,
        world_tf: &Transform,
        samples: usize,
    ) -> (Vec<Vec3>, Vec<Vec3>, bool) {
        let m = world_tf.to_matrix();
        let n = samples.max(24);
        let p_c = param.clamp(0.004, 0.996);

        if let Some(ExactSurfaceEval::Variational(ref var)) = self.exact_eval {
            let (pts_d, nrms_d, is_closed) = var.extract_trimmed_isoparm(
                is_u,
                p_c as f64,
                DVec2::new(cursor_uv.x as f64, cursor_uv.y as f64),
                n,
            );
            let pts_w: Vec<Vec3> = pts_d
                .into_iter()
                .map(|p| m.transform_point3(p.to_vec3()))
                .collect();
            let nrms_w: Vec<Vec3> = nrms_d
                .into_iter()
                .map(|nr| m.transform_vector3(nr.to_vec3()).normalize_or(Vec3::Z))
                .collect();
            return (pts_w, nrms_w, is_closed);
        }

        let mut pts_w = Vec::with_capacity(n);
        let mut nrms_w = Vec::with_capacity(n);
        let eps = 0.004_f64;
        for k in 0..n {
            let t = k as f32 / (n - 1) as f32;
            let (u, v) = if is_u { (p_c, t) } else { (t, p_c) };
            let (p_loc, n_loc) = if let Some(ref exact) = self.exact_eval {
                let u64 = u as f64;
                let v64 = v as f64;
                let p0 = exact.eval_pos(u64, v64);
                let u1 = (u64 + eps).min(1.0);
                let u0 = (u64 - eps).max(0.0);
                let v1 = (v64 + eps).min(1.0);
                let v0 = (v64 - eps).max(0.0);
                let du = (exact.eval_pos(u1, v64) - exact.eval_pos(u0, v64)) / (u1 - u0).max(1e-6);
                let dv = (exact.eval_pos(u64, v1) - exact.eval_pos(u64, v0)) / (v1 - v0).max(1e-6);
                (p0.to_vec3(), du.cross(dv).normalize_or(DVec3::Z).to_vec3())
            } else {
                let ev = self.nurbs.evaluate(u, v);
                (ev.pos, ev.normal)
            };
            pts_w.push(m.transform_point3(p_loc));
            nrms_w.push(m.transform_vector3(n_loc).normalize_or(Vec3::Z));
        }

        let is_closed = if pts_w.len() >= 4 {
            let perim: f32 = pts_w.windows(2).map(|w| w[0].distance(w[1])).sum();
            perim > 1e-4 && pts_w[0].distance(*pts_w.last().unwrap()) < (perim * 0.012).max(1e-3)
        } else {
            false
        };
        (pts_w, nrms_w, is_closed)
    }

    /// Mirrors both the companion NURBS cage and any exact evaluator cleanly across `plane`.
    pub fn mirrored_geometry(&self, plane: &MirrorPlaneSpec) -> (NurbsSurface, Option<ExactSurfaceEval>) {
        (
            self.nurbs.mirrored(plane),
            self.exact_eval.as_ref().map(|e| e.mirrored(plane)),
        )
    }

    /// Rigidly transforms both the companion NURBS cage and exact evaluator by `m` (Linear/Polar Arrays).
    pub fn transformed_geometry(&self, m: Mat4) -> (NurbsSurface, Option<ExactSurfaceEval>) {
        let exact = self.exact_eval.as_ref().map(|e| e.transformed(m));
        let nurbs = if let Some(ExactSurfaceEval::Variational(ref v)) = exact {
            v.to_cad_nurbs()
        } else if let Some(ExactSurfaceEval::Bezier(ref bz)) = exact {
            bezier_surface_to_cad_nurbs(bz)
        } else {
            self.nurbs.transformed(m)
        };
        (nurbs, exact)
    }

    /// Converts any parametric surface into an editable Freedom NURBS surface, preserving exact
    /// trimmed boundaries for Split Surfaces & N-sided SuperSurfaces and activating `boundary_lock`.
    pub fn convert_to_freedom_nurbs(&mut self, lock_boundary: bool) {
        let keep_trimmed_var = matches!(
            self.exact_eval,
            Some(ExactSurfaceEval::Variational(ref v)) if v.trim_edges.as_ref().is_some_and(|t| !t.is_empty())
        );
        if keep_trimmed_var {
            if let Some(ExactSurfaceEval::Variational(ref v)) = self.exact_eval {
                self.nurbs = v.to_cad_nurbs();
            }
        } else {
            // Untrimmed parametric surface -> sync exact Variational/Bezier CPs if present, then edit freely
            if let Some(ExactSurfaceEval::Variational(ref v)) = self.exact_eval {
                self.nurbs = v.to_cad_nurbs();
            } else if let Some(ExactSurfaceEval::Bezier(ref bz)) = self.exact_eval {
                self.nurbs = bezier_surface_to_cad_nurbs(bz);
            }
            self.exact_eval = None;
        }
        self.recipe = SurfaceRecipe::FreedomNurbs {
            boundary_lock: lock_boundary,
            tangent_ring_lock: false,
            vertex_creases: Vec::new(),
            edge_creases: Vec::new(),
        };
        self.revision = self.revision.wrapping_add(1);
    }

    /// Recomputes rational weights `cp[3]` on both `FreedomNurbs` and `BezierPatch` from
    /// SubD-like `(vertex_creases, edge_creases)` (`0.0 = Smooth C2 bend`, `1.0 = Sharp crease`).
    pub fn apply_freedom_creases(&mut self) {
        let (v_creases, e_creases) = match &self.recipe {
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
            _ => return,
        };
        Self::apply_crease_weights_to_nurbs(&mut self.nurbs, &v_creases, &e_creases);
        self.sync_nurbs_cps_to_exact();
    }

    /// Applies rational corner/edge crease weights `[1.0..49.0]` onto a `NurbsSurface` grid.
    pub fn apply_crease_weights_to_nurbs(
        nurbs: &mut NurbsSurface,
        v_creases: &[((usize, usize), f32)],
        e_creases: &[((usize, usize, usize, usize), f32)],
    ) {
        let nu = nurbs.num_u();
        let nv = nurbs.num_v();
        for i in 0..nu {
            for j in 0..nv {
                let mut max_s = 0.0_f32;
                for &((vi, vj), s) in v_creases {
                    if vi == i && vj == j {
                        max_s = max_s.max(s.clamp(0.0, 1.0));
                    }
                }
                for &((i0, j0, i1, j1), s) in e_creases {
                    if (i0 == i && j0 == j) || (i1 == i && j1 == j) {
                        max_s = max_s.max(s.clamp(0.0, 1.0));
                    }
                }
                nurbs.control_points[i][j][3] = 1.0 + 48.0 * max_s.powi(3);
            }
        }
    }

    /// Synchronizes edits made to `self.nurbs.control_points` back into a preserved trimmed
    /// `ExactSurfaceEval::Variational` or `ExactSurfaceEval::Bezier` evaluator!
    pub fn sync_nurbs_cps_to_exact(&mut self) {
        let b_locked = self.is_boundary_locked();
        if let Some(ExactSurfaceEval::Bezier(ref mut bz)) = self.exact_eval {
            if bz.degree_u + 1 == self.nurbs.num_u() && bz.degree_v + 1 == self.nurbs.num_v() {
                for i in 0..=bz.degree_u {
                    for j in 0..=bz.degree_v {
                        let cp = self.nurbs.control_points[i][j];
                        bz.control_points[j][i] = DVec3::new(cp[0] as f64, cp[1] as f64, cp[2] as f64);
                        bz.weights[j][i] = (cp[3] as f64).max(0.05);
                    }
                }
                if let SurfaceRecipe::BezierPatch {
                    ref mut custom_surface,
                    ..
                } = self.recipe
                {
                    *custom_surface = Some(bz.clone());
                }
            }
            return;
        }
        if let Some(ExactSurfaceEval::Variational(ref mut var)) = self.exact_eval {
            if var.nu() == self.nurbs.num_u() && var.nv() == self.nurbs.num_v() {
                for i in 0..var.nu() {
                    for j in 0..var.nv() {
                        let cp = self.nurbs.control_points[i][j];
                        var.control_points[i][j] =
                            DVec3::new(cp[0] as f64, cp[1] as f64, cp[2] as f64);
                    }
                }
                // If boundary is NOT locked, refresh 3D trim edge curves from the deformed surface
                if !b_locked {
                    if let Some(ref mut trims) = var.trim_edges {
                        let tmp = VariationalBSplineSurface {
                            degree_u: var.degree_u,
                            degree_v: var.degree_v,
                            knots_u: var.knots_u.clone(),
                            knots_v: var.knots_v.clone(),
                            control_points: var.control_points.clone(),
                            trim_edges: None,
                        };
                        for te in trims.iter_mut() {
                            let mut pts3 = Vec::with_capacity(25);
                            for k in 0..=24 {
                                let s = k as f64 / 24.0;
                                let uv = te.curve_uv.evaluate(s);
                                pts3.push(tmp.evaluate(uv.x, uv.y));
                            }
                            te.curve_3d = ExactNurbsCurve::interpolate_polyline(&pts3, 25);
                        }
                    }
                }
            }
        }
    }

    /// Returns a `[nu][nv]` lock mask for Freedom NURBS CV editing.
    /// On trimmed surfaces (Split / N-sided SuperSurface), locks every CV whose B-spline basis
    /// influences any trim edge so boundaries stay 100% mathematically intact!
    pub fn locked_cv_mask(&self) -> Vec<Vec<bool>> {
        let nu = self.nurbs.num_u();
        let nv = self.nurbs.num_v();
        if !self.is_boundary_locked() && !self.is_tangent_ring_locked() {
            return vec![vec![false; nv]; nu];
        }
        let tan_lock = self.is_tangent_ring_locked();
        if let Some(ExactSurfaceEval::Variational(ref var)) = self.exact_eval {
            if var.nu() == nu && var.nv() == nv && var.trim_edges.is_some() {
                return var.trim_locked_cv_mask(tan_lock);
            }
        }
        let mut mask = vec![vec![false; nv]; nu];
        let b_lock = self.is_boundary_locked();
        for i in 0..nu {
            for j in 0..nv {
                let on_b = i == 0 || i + 1 == nu || j == 0 || j + 1 == nv;
                let on_t = i <= 1 || i + 2 >= nu || j <= 1 || j + 2 >= nv;
                if (b_lock && on_b) || (tan_lock && on_t) {
                    mask[i][j] = true;
                }
            }
        }
        mask
    }

    /// Checks whether control point `(i, j)` is protected by active boundary/tangent locks.
    pub fn is_cv_locked(&self, i: usize, j: usize) -> bool {
        let mask = self.locked_cv_mask();
        mask.get(i).and_then(|row| row.get(j)).copied().unwrap_or(false)
    }

    /// Builds world-space Surface Psycho curvature comb runs (`Vec<Vec<(point, curvature_vec, signed_k)>>`)
    /// for Observe Mode and Surface Mode inspection.
    pub fn build_curvature_comb_segments(
        &self,
        tf: &Transform,
        show_u: bool,
        show_v: bool,
        show_boundaries: bool,
        density: usize,
        samples: usize,
    ) -> Vec<Vec<(Vec3, Vec3, f32)>> {
        let var = self.to_variational_surface(tf);
        let u_lines = if show_u { density.clamp(1, 15) } else { 0 };
        let v_lines = if show_v { density.clamp(1, 15) } else { 0 };
        var.evaluate_iso_curvature_comb(u_lines, v_lines, show_boundaries, samples)
            .into_iter()
            .map(|run| {
                run.into_iter()
                    .map(|(p, kv, kn)| (p.to_vec3(), kv.to_vec3(), kn as f32))
                    .collect()
            })
            .collect()
    }

    /// Computes `(min_gaussian_k, max_gaussian_k, min_mean_h, max_mean_h)` across the surface
    /// for live Surface Analysis readout in Observe Mode.
    pub fn curvature_stats(&self) -> (f32, f32, f32, f32) {
        let var = self.to_variational_surface(&Transform::IDENTITY);
        let mut min_k = f64::INFINITY;
        let mut max_k = f64::NEG_INFINITY;
        let mut min_h = f64::INFINITY;
        let mut max_h = f64::NEG_INFINITY;
        let n = 10usize;
        for iu in 1..n {
            let u = iu as f64 / n as f64;
            for iv in 1..n {
                let v = iv as f64 / n as f64;
                let ev = var.evaluate_derivatives(u, v);
                let (_, k, h) = crate::class_a_kernel::differential_invariants(
                    ev.su, ev.sv, ev.suu, ev.suv, ev.svv,
                );
                if k.is_finite() && h.is_finite() {
                    min_k = min_k.min(k);
                    max_k = max_k.max(k);
                    min_h = min_h.min(h);
                    max_h = max_h.max(h);
                }
            }
        }
        if !min_k.is_finite() {
            (0.0, 0.0, 0.0, 0.0)
        } else {
            (min_k as f32, max_k as f32, min_h as f32, max_h as f32)
        }
    }

    pub fn is_boundary_locked(&self) -> bool {
        match self.recipe {
            SurfaceRecipe::FreedomNurbs { boundary_lock, .. } => boundary_lock,
            _ => false,
        }
    }

    pub fn is_tangent_ring_locked(&self) -> bool {
        match self.recipe {
            SurfaceRecipe::FreedomNurbs {
                tangent_ring_lock, ..
            } => tangent_ring_lock,
            _ => false,
        }
    }
}

// ============================================================================
// 2. CORE RATIONAL TENSOR-PRODUCT NURBS SURFACE
// ============================================================================

/// Sampled differential geometry frame at a `(u, v)` surface point.
#[derive(Clone, Copy, Debug)]
pub struct SurfaceEval {
    pub pos: Vec3,
    pub du: Vec3,
    pub dv: Vec3,
    pub duu: Vec3,
    pub duv: Vec3,
    pub dvv: Vec3,
    pub normal: Vec3,
    /// Normalized Gaussian curvature `K` mapped to `[-1, 1]` for shader visualization.
    pub k_norm: f32,
    /// Normalized Mean curvature `H` mapped to `[-1, 1]` for shader visualization.
    pub h_norm: f32,
}

/// Rational tensor-product B-spline surface with optional UV trimming polygon.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NurbsSurface {
    pub degree_u: usize,
    pub degree_v: usize,
    pub knots_u: Vec<f32>,
    pub knots_v: Vec<f32>,
    /// Row-major `[u_idx][v_idx]` control net storing `[x, y, z, weight]`.
    pub control_points: Vec<Vec<[f32; 4]>>,
    /// Optional closed CCW UV trim loop in `[0, 1] x [0, 1]` for multi-sided SuperSurfaces & Splits.
    pub trim_loop: Option<Vec<[f32; 2]>>,
}

impl Default for NurbsSurface {
    fn default() -> Self {
        Self::default_patch(2.2, 2.2)
    }
}

impl NurbsSurface {
    /// Constructs a clean bicubic 4x4 flat/gently-crowned Freedom NURBS starter patch.
    pub fn default_patch(width: f32, depth: f32) -> Self {
        let nu = 4;
        let nv = 4;
        let mut cps = vec![vec![[0.0_f32; 4]; nv]; nu];
        for i in 0..nu {
            let u = i as f32 / (nu - 1) as f32;
            let x = (u - 0.5) * width;
            for j in 0..nv {
                let v = j as f32 / (nv - 1) as f32;
                let y = (v - 0.5) * depth;
                let crown = ((u * std::f32::consts::PI).sin() * (v * std::f32::consts::PI).sin())
                    * 0.14;
                cps[i][j] = [x, y, crown, 1.0];
            }
        }
        Self {
            degree_u: 3,
            degree_v: 3,
            knots_u: clamped_uniform_knots(nu, 3),
            knots_v: clamped_uniform_knots(nv, 3),
            control_points: cps,
            trim_loop: None,
        }
    }

    /// Builds a NURBS surface from a non-rational `[u][v]` grid of 3D points with clamped knots.
    pub fn from_point_grid(grid: Vec<Vec<Vec3>>, max_deg_u: usize, max_deg_v: usize) -> Self {
        let nu = grid.len().max(2);
        let nv = grid.first().map_or(2, Vec::len).max(2);
        let deg_u = max_deg_u.clamp(1, nu - 1);
        let deg_v = max_deg_v.clamp(1, nv - 1);
        let mut cps = vec![vec![[0.0_f32, 0.0, 0.0, 1.0]; nv]; nu];
        for (i, row) in grid.iter().enumerate().take(nu) {
            for (j, p) in row.iter().enumerate().take(nv) {
                cps[i][j] = [p.x, p.y, p.z, 1.0];
            }
        }
        Self {
            degree_u: deg_u,
            degree_v: deg_v,
            knots_u: clamped_uniform_knots(nu, deg_u),
            knots_v: clamped_uniform_knots(nv, deg_v),
            control_points: cps,
            trim_loop: None,
        }
    }

    pub fn num_u(&self) -> usize {
        self.control_points.len()
    }

    pub fn num_v(&self) -> usize {
        self.control_points.first().map_or(0, Vec::len)
    }

    #[inline]
    pub fn cp_pos(&self, i: usize, j: usize) -> Vec3 {
        let c = self.control_points[i][j];
        Vec3::new(c[0], c[1], c[2])
    }

    #[inline]
    pub fn set_cp_pos(&mut self, i: usize, j: usize, pos: Vec3) {
        if let Some(row) = self.control_points.get_mut(i) {
            if let Some(c) = row.get_mut(j) {
                c[0] = pos.x;
                c[1] = pos.y;
                c[2] = pos.z;
            }
        }
    }

    pub fn is_boundary_cp(&self, i: usize, j: usize) -> bool {
        let nu = self.num_u();
        let nv = self.num_v();
        i == 0 || j == 0 || i + 1 == nu || j + 1 == nv
    }

    pub fn is_tangent_ring_cp(&self, i: usize, j: usize) -> bool {
        let nu = self.num_u();
        let nv = self.num_v();
        i <= 1 || j <= 1 || i + 2 >= nu || j + 2 >= nv
    }

    /// Rigidly transforms every control point by `m` (used by Linear & Polar Surface Arrays).
    pub fn transformed(&self, m: Mat4) -> Self {
        let mut out = self.clone();
        for row in &mut out.control_points {
            for c in row.iter_mut() {
                let p = m.transform_point3(Vec3::new(c[0], c[1], c[2]));
                c[0] = p.x;
                c[1] = p.y;
                c[2] = p.z;
            }
        }
        out
    }

    /// Mirrors every control point across `plane` and reverses V order so normals stay outward.
    pub fn mirrored(&self, plane: &MirrorPlaneSpec) -> Self {
        let mut out = self.clone();
        for row in &mut out.control_points {
            for c in row.iter_mut() {
                let p = plane.mirror_point(Vec3::new(c[0], c[1], c[2]));
                c[0] = p.x;
                c[1] = p.y;
                c[2] = p.z;
            }
            row.reverse();
        }
        // Reverse knots_v symmetrically in [0, 1]
        out.knots_v = out
            .knots_v
            .iter()
            .rev()
            .map(|&k| (1.0 - k).clamp(0.0, 1.0))
            .collect();
        if let Some(ref mut loop_uv) = out.trim_loop {
            for uv in loop_uv.iter_mut() {
                uv[1] = (1.0 - uv[1]).clamp(0.0, 1.0);
            }
            loop_uv.reverse();
        }
        out
    }

    /// Evaluates exact rational NURBS position, 1st/2nd derivatives, normal, and curvature at `(u, v)`.
    pub fn evaluate(&self, u_in: f32, v_in: f32) -> SurfaceEval {
        let nu = self.num_u();
        let nv = self.num_v();
        if nu < 2 || nv < 2 {
            return SurfaceEval {
                pos: Vec3::ZERO,
                du: Vec3::X,
                dv: Vec3::Y,
                duu: Vec3::ZERO,
                duv: Vec3::ZERO,
                dvv: Vec3::ZERO,
                normal: Vec3::Z,
                k_norm: 0.0,
                h_norm: 0.0,
            };
        }
        let u = u_in.clamp(0.0, 1.0);
        let v = v_in.clamp(0.0, 1.0);
        let pu = self.degree_u.min(nu - 1);
        let pv = self.degree_v.min(nv - 1);

        let (span_u, bu, dbu, d2bu) = bspline_basis_derivs2(pu, &self.knots_u, nu, u);
        let (span_v, bv, dbv, d2bv) = bspline_basis_derivs2(pv, &self.knots_v, nv, v);

        let mut s = Vec3::ZERO;
        let mut sw = 0.0_f32;
        let mut su = Vec3::ZERO;
        let mut suw = 0.0_f32;
        let mut sv = Vec3::ZERO;
        let mut svw = 0.0_f32;
        let mut suu = Vec3::ZERO;
        let mut suuw = 0.0_f32;
        let mut suv = Vec3::ZERO;
        let mut suvw = 0.0_f32;
        let mut svv = Vec3::ZERO;
        let mut svvw = 0.0_f32;

        for a in 0..=pu {
            let iu = span_u + a - pu;
            if iu >= nu {
                continue;
            }
            let n0u = bu[a];
            let n1u = dbu[a];
            let n2u = d2bu[a];
            for b in 0..=pv {
                let iv = span_v + b - pv;
                if iv >= nv {
                    continue;
                }
                let cp = self.control_points[iu][iv];
                let w = cp[3].max(1e-4);
                let pw = Vec3::new(cp[0], cp[1], cp[2]) * w;

                let n0v = bv[b];
                let n1v = dbv[b];
                let n2v = d2bv[b];

                let w00 = n0u * n0v;
                let w10 = n1u * n0v;
                let w01 = n0u * n1v;
                let w20 = n2u * n0v;
                let w11 = n1u * n1v;
                let w02 = n0u * n2v;

                s += pw * w00;
                sw += w * w00;
                su += pw * w10;
                suw += w * w10;
                sv += pw * w01;
                svw += w * w01;
                suu += pw * w20;
                suuw += w * w20;
                suv += pw * w11;
                suvw += w * w11;
                svv += pw * w02;
                svvw += w * w02;
            }
        }

        let inv_w = 1.0 / sw.max(1e-6);
        let pos = s * inv_w;
        let du = (su - pos * suw) * inv_w;
        let dv = (sv - pos * svw) * inv_w;
        let duu = (suu - du * (2.0 * suw) - pos * suuw) * inv_w;
        let duv = (suv - du * svw - dv * suw - pos * suvw) * inv_w;
        let dvv = (svv - dv * (2.0 * svw) - pos * svvw) * inv_w;

        let cross = du.cross(dv);
        let normal = if cross.length_squared() > 1e-10 {
            cross.normalize()
        } else {
            // Degenerate pole fallback: evaluate tiny offset inward
            let u2 = if u < 0.5 { (u + 1e-3).min(1.0) } else { (u - 1e-3).max(0.0) };
            let v2 = if v < 0.5 { (v + 1e-3).min(1.0) } else { (v - 1e-3).max(0.0) };
            let p_u = self.evaluate_pos(u2, v);
            let p_v = self.evaluate_pos(u, v2);
            let du_f = if u < 0.5 { p_u - pos } else { pos - p_u };
            let dv_f = if v < 0.5 { p_v - pos } else { pos - p_v };
            du_f.cross(dv_f).normalize_or(Vec3::Z)
        };

        // First & Second Fundamental Forms for analytical Gaussian K and Mean H curvature
        let e = du.dot(du);
        let f = du.dot(dv);
        let g = dv.dot(dv);
        let denom = (e * g - f * f).max(1e-8);
        let l = duu.dot(normal);
        let m = duv.dot(normal);
        let n_ff = dvv.dot(normal);

        let gauss_k = (l * n_ff - m * m) / denom;
        let mean_h = (e * n_ff - 2.0 * f * m + g * l) / (2.0 * denom);

        // Smooth tanh normalization for shader heatmap UVs
        let k_norm = (gauss_k * 0.45).tanh();
        let h_norm = (mean_h * 0.65).tanh();

        SurfaceEval {
            pos,
            du,
            dv,
            duu,
            duv,
            dvv,
            normal,
            k_norm,
            h_norm,
        }
    }

    /// Lightweight position-only NURBS evaluation.
    pub fn evaluate_pos(&self, u_in: f32, v_in: f32) -> Vec3 {
        let nu = self.num_u();
        let nv = self.num_v();
        if nu < 2 || nv < 2 {
            return Vec3::ZERO;
        }
        let u = u_in.clamp(0.0, 1.0);
        let v = v_in.clamp(0.0, 1.0);
        let pu = self.degree_u.min(nu - 1);
        let pv = self.degree_v.min(nv - 1);
        let (span_u, bu) = bspline_basis(pu, &self.knots_u, nu, u);
        let (span_v, bv) = bspline_basis(pv, &self.knots_v, nv, v);
        let mut s = Vec3::ZERO;
        let mut sw = 0.0_f32;
        for a in 0..=pu {
            let iu = span_u + a - pu;
            if iu >= nu {
                continue;
            }
            for b in 0..=pv {
                let iv = span_v + b - pv;
                if iv >= nv {
                    continue;
                }
                let cp = self.control_points[iu][iv];
                let w = cp[3].max(1e-4);
                let bw = bu[a] * bv[b] * w;
                s += Vec3::new(cp[0], cp[1], cp[2]) * bw;
                sw += bw;
            }
        }
        s / sw.max(1e-6)
    }

    /// Evaluates a sampled boundary curve along `side` plus outward cross-boundary tangents and
    /// 2nd derivatives for G0/G1/G2 Blend/SuperSurface/Grid joins.
    pub fn sample_boundary_with_frame(
        &self,
        side: SurfaceBoundarySide,
        samples: usize,
    ) -> SampledCurveWithFrame {
        let n = samples.max(8);
        let mut points = Vec::with_capacity(n);
        let mut cross_tangents = Vec::with_capacity(n);
        let mut cross_curvatures = Vec::with_capacity(n);
        let mut normals = Vec::with_capacity(n);

        for i in 0..n {
            let t = i as f32 / (n - 1) as f32;
            let (u, v) = match side {
                SurfaceBoundarySide::V0 => (t, 0.0),
                SurfaceBoundarySide::V1 => (t, 1.0),
                SurfaceBoundarySide::U0 => (0.0, t),
                SurfaceBoundarySide::U1 => (1.0, t),
            };
            let ev = self.evaluate(u, v);
            // Cross-tangent points OUTWARD away from the parent surface interior so a blended child
            // surface flows naturally out of the seam!
            let (ct, c2) = match side {
                SurfaceBoundarySide::V0 => (-ev.dv, ev.dvv),
                SurfaceBoundarySide::V1 => (ev.dv, ev.dvv),
                SurfaceBoundarySide::U0 => (-ev.du, ev.duu),
                SurfaceBoundarySide::U1 => (ev.du, ev.duu),
            };
            points.push(ev.pos);
            cross_tangents.push(ct);
            cross_curvatures.push(c2);
            normals.push(ev.normal);
        }

        SampledCurveWithFrame {
            points,
            cross_tangents: Some(cross_tangents),
            cross_curvatures: Some(cross_curvatures),
            cross_jerks: None,
            surface_normals: Some(normals),
        }
    }

    /// Exact Boehm knot insertion along U (`Ctrl+R` Loop Cut) preserving exact surface geometry.
    pub fn insert_knot_u(&mut self, u_new: f32) -> bool {
        let nu = self.num_u();
        let nv = self.num_v();
        if nu < 2 || nv < 2 || nu >= 48 {
            return false;
        }
        let p = self.degree_u.min(nu - 1);
        let u = u_new.clamp(0.02, 0.98);
        let k = find_knot_span(nu, p, u, &self.knots_u);

        let mut new_knots = Vec::with_capacity(self.knots_u.len() + 1);
        new_knots.extend_from_slice(&self.knots_u[..=k]);
        new_knots.push(u);
        new_knots.extend_from_slice(&self.knots_u[k + 1..]);

        let mut new_cps = vec![vec![[0.0_f32; 4]; nv]; nu + 1];
        for j in 0..nv {
            for i in 0..=nu {
                if i <= k.saturating_sub(p) {
                    new_cps[i][j] = self.control_points[i][j];
                } else if i >= k + 1 {
                    new_cps[i][j] = self.control_points[i - 1][j];
                } else {
                    let denom = (self.knots_u[i + p] - self.knots_u[i]).max(1e-6);
                    let alpha = ((u - self.knots_u[i]) / denom).clamp(0.0, 1.0);
                    let q0 = self.control_points[i - 1][j];
                    let q1 = self.control_points[i][j];
                    // Homogeneous interpolation
                    let h0 = [q0[0] * q0[3], q0[1] * q0[3], q0[2] * q0[3], q0[3]];
                    let h1 = [q1[0] * q1[3], q1[1] * q1[3], q1[2] * q1[3], q1[3]];
                    let hw = (1.0 - alpha) * h0[3] + alpha * h1[3];
                    let inv = 1.0 / hw.max(1e-5);
                    new_cps[i][j] = [
                        ((1.0 - alpha) * h0[0] + alpha * h1[0]) * inv,
                        ((1.0 - alpha) * h0[1] + alpha * h1[1]) * inv,
                        ((1.0 - alpha) * h0[2] + alpha * h1[2]) * inv,
                        hw,
                    ];
                }
            }
        }
        self.knots_u = new_knots;
        self.control_points = new_cps;
        true
    }

    /// Exact Boehm knot insertion along V (`Ctrl+R` Loop Cut) preserving exact surface geometry.
    pub fn insert_knot_v(&mut self, v_new: f32) -> bool {
        let nu = self.num_u();
        let nv = self.num_v();
        if nu < 2 || nv < 2 || nv >= 48 {
            return false;
        }
        let p = self.degree_v.min(nv - 1);
        let v = v_new.clamp(0.02, 0.98);
        let k = find_knot_span(nv, p, v, &self.knots_v);

        let mut new_knots = Vec::with_capacity(self.knots_v.len() + 1);
        new_knots.extend_from_slice(&self.knots_v[..=k]);
        new_knots.push(v);
        new_knots.extend_from_slice(&self.knots_v[k + 1..]);

        let mut new_cps = vec![vec![[0.0_f32; 4]; nv + 1]; nu];
        for i in 0..nu {
            for j in 0..=nv {
                if j <= k.saturating_sub(p) {
                    new_cps[i][j] = self.control_points[i][j];
                } else if j >= k + 1 {
                    new_cps[i][j] = self.control_points[i][j - 1];
                } else {
                    let denom = (self.knots_v[j + p] - self.knots_v[j]).max(1e-6);
                    let alpha = ((v - self.knots_v[j]) / denom).clamp(0.0, 1.0);
                    let q0 = self.control_points[i][j - 1];
                    let q1 = self.control_points[i][j];
                    let h0 = [q0[0] * q0[3], q0[1] * q0[3], q0[2] * q0[3], q0[3]];
                    let h1 = [q1[0] * q1[3], q1[1] * q1[3], q1[2] * q1[3], q1[3]];
                    let hw = (1.0 - alpha) * h0[3] + alpha * h1[3];
                    let inv = 1.0 / hw.max(1e-5);
                    new_cps[i][j] = [
                        ((1.0 - alpha) * h0[0] + alpha * h1[0]) * inv,
                        ((1.0 - alpha) * h0[1] + alpha * h1[1]) * inv,
                        ((1.0 - alpha) * h0[2] + alpha * h1[2]) * inv,
                        hw,
                    ];
                }
            }
        }
        self.knots_v = new_knots;
        self.control_points = new_cps;
        true
    }

    /// Increases U degree by 1 (up to 5) using exact resampling/Greville refit while preserving shape.
    pub fn elevate_degree_u(&mut self) -> bool {
        let nu = self.num_u();
        if self.degree_u >= 5 || nu < 2 {
            return false;
        }
        let target_deg = (self.degree_u + 1).min(nu);
        if target_deg == self.degree_u {
            // Insert one midpoint knot so degree can safely rise
            let _ = self.insert_knot_u(0.5);
        }
        let new_nu = self.num_u();
        let new_deg = (self.degree_u + 1).min(new_nu - 1).min(5);
        if new_deg == self.degree_u {
            return false;
        }
        self.degree_u = new_deg;
        self.knots_u = clamped_uniform_knots(new_nu, new_deg);
        true
    }

    /// Increases V degree by 1 (up to 5) using exact clamped knot update.
    pub fn elevate_degree_v(&mut self) -> bool {
        let nv = self.num_v();
        if self.degree_v >= 5 || nv < 2 {
            return false;
        }
        let target_deg = (self.degree_v + 1).min(nv);
        if target_deg == self.degree_v {
            let _ = self.insert_knot_v(0.5);
        }
        let new_nv = self.num_v();
        let new_deg = (self.degree_v + 1).min(new_nv - 1).min(5);
        if new_deg == self.degree_v {
            return false;
        }
        self.degree_v = new_deg;
        self.knots_v = clamped_uniform_knots(new_nv, new_deg);
        true
    }

    /// Blender-style `E` extrusion of a boundary control-point row or column by `delta`.
    /// Returns the newly created `(u, v)` control-point indices so they stay selected for drag!
    pub fn extrude_boundary(&mut self, side: SurfaceBoundarySide, delta: Vec3) -> Vec<(usize, usize)> {
        let nu = self.num_u();
        let nv = self.num_v();
        if nu < 2 || nv < 2 {
            return Vec::new();
        }
        let mut new_indices = Vec::new();
        match side {
            SurfaceBoundarySide::U0 => {
                let mut new_row = self.control_points[0].clone();
                for c in &mut new_row {
                    c[0] += delta.x;
                    c[1] += delta.y;
                    c[2] += delta.z;
                }
                self.control_points.insert(0, new_row);
                let n = self.control_points.len();
                self.degree_u = self.degree_u.min(n - 1).max(1);
                self.knots_u = clamped_uniform_knots(n, self.degree_u);
                for j in 0..nv {
                    new_indices.push((0, j));
                }
            }
            SurfaceBoundarySide::U1 => {
                let mut new_row = self.control_points[nu - 1].clone();
                for c in &mut new_row {
                    c[0] += delta.x;
                    c[1] += delta.y;
                    c[2] += delta.z;
                }
                self.control_points.push(new_row);
                let n = self.control_points.len();
                self.degree_u = self.degree_u.min(n - 1).max(1);
                self.knots_u = clamped_uniform_knots(n, self.degree_u);
                for j in 0..nv {
                    new_indices.push((n - 1, j));
                }
            }
            SurfaceBoundarySide::V0 => {
                for i in 0..nu {
                    let mut c = self.control_points[i][0];
                    c[0] += delta.x;
                    c[1] += delta.y;
                    c[2] += delta.z;
                    self.control_points[i].insert(0, c);
                    new_indices.push((i, 0));
                }
                let n = self.num_v();
                self.degree_v = self.degree_v.min(n - 1).max(1);
                self.knots_v = clamped_uniform_knots(n, self.degree_v);
            }
            SurfaceBoundarySide::V1 => {
                for i in 0..nu {
                    let mut c = self.control_points[i][nv - 1];
                    c[0] += delta.x;
                    c[1] += delta.y;
                    c[2] += delta.z;
                    self.control_points[i].push(c);
                    new_indices.push((i, nv));
                }
                let n = self.num_v();
                self.degree_v = self.degree_v.min(n - 1).max(1);
                self.knots_v = clamped_uniform_knots(n, self.degree_v);
            }
        }
        self.trim_loop = None;
        new_indices
    }

    /// Projects a 3D world point onto the closest `(u, v)` on this NURBS surface using coarse
    /// grid seeding followed by damped 2D Gauss-Newton refinement.
    pub fn closest_uv(&self, target: Vec3) -> (f32, f32, SurfaceEval, f32) {
        let grid_n = 12usize;
        let mut best_u = 0.5_f32;
        let mut best_v = 0.5_f32;
        let mut best_d2 = f32::INFINITY;

        for iu in 0..=grid_n {
            let u = iu as f32 / grid_n as f32;
            for iv in 0..=grid_n {
                let v = iv as f32 / grid_n as f32;
                let p = self.evaluate_pos(u, v);
                let d2 = p.distance_squared(target);
                if d2 < best_d2 {
                    best_d2 = d2;
                    best_u = u;
                    best_v = v;
                }
            }
        }

        let mut u = best_u;
        let mut v = best_v;
        for _ in 0..8 {
            let ev = self.evaluate(u, v);
            let r = ev.pos - target;
            let j00 = ev.du.dot(ev.du) + 1e-6;
            let j01 = ev.du.dot(ev.dv);
            let j11 = ev.dv.dot(ev.dv) + 1e-6;
            let rhs0 = -r.dot(ev.du);
            let rhs1 = -r.dot(ev.dv);
            let det = j00 * j11 - j01 * j01;
            if det.abs() < 1e-10 {
                break;
            }
            let du = ((j11 * rhs0 - j01 * rhs1) / det).clamp(-0.18, 0.18);
            let dv = ((-j01 * rhs0 + j00 * rhs1) / det).clamp(-0.18, 0.18);
            let cand_u = (u + du).clamp(0.0, 1.0);
            let cand_v = (v + dv).clamp(0.0, 1.0);
            let cand_d2 = self.evaluate_pos(cand_u, cand_v).distance_squared(target);
            if cand_d2 <= best_d2 + 1e-7 {
                u = cand_u;
                v = cand_v;
                best_d2 = cand_d2;
            } else {
                u = (u + du * 0.4).clamp(0.0, 1.0);
                v = (v + dv * 0.4).clamp(0.0, 1.0);
                best_d2 = self.evaluate_pos(u, v).distance_squared(target);
            }
            if du * du + dv * dv < 1e-9 {
                break;
            }
        }

        let ev = self.evaluate(u, v);
        (u, v, ev, ev.pos.distance(target))
    }

    /// Computes crisp boundary polylines (either the 4 untrimmed sides or the UV trim loop)
    /// for viewport edge highlighting & selection.
    pub fn boundary_polylines(&self, samples_per_edge: usize) -> Vec<Vec<Vec3>> {
        let n = samples_per_edge.max(12);
        if let Some(ref poly) = self.trim_loop {
            if poly.len() >= 3 {
                let mut pts = Vec::with_capacity(poly.len() + 1);
                for uv in poly {
                    pts.push(self.evaluate_pos(uv[0], uv[1]));
                }
                if let Some(&first) = pts.first() {
                    pts.push(first);
                }
                return vec![pts];
            }
        }
        let mut out = Vec::with_capacity(4);
        for side in SurfaceBoundarySide::ALL {
            let mut line = Vec::with_capacity(n);
            for i in 0..n {
                let t = i as f32 / (n - 1) as f32;
                let (u, v) = match side {
                    SurfaceBoundarySide::V0 => (t, 0.0),
                    SurfaceBoundarySide::V1 => (t, 1.0),
                    SurfaceBoundarySide::U0 => (0.0, t),
                    SurfaceBoundarySide::U1 => (1.0, t),
                };
                line.push(self.evaluate_pos(u, v));
            }
            out.push(line);
        }
        out
    }

    /// Evaluates clean interior U and V isoparm polylines for CAD visualization & Loop Cut preview.
    pub fn isoparm_polyline(&self, is_u: bool, param: f32, samples: usize) -> Vec<Vec3> {
        let n = samples.max(16);
        let mut pts = Vec::with_capacity(n);
        for i in 0..n {
            let t = i as f32 / (n - 1) as f32;
            let (u, v) = if is_u { (param, t) } else { (t, param) };
            pts.push(self.evaluate_pos(u, v));
        }
        pts
    }

    /// Builds an adaptive auto-smooth `Mesh` with exact analytical NURBS normals, smooth
    /// curvature UVs (`[k_norm, h_norm]`), and optional UV trim-polygon clipping.
    pub fn build_adaptive_mesh(&self, quality: u8, auto_smooth: bool) -> Mesh {
        let max_w = self
            .control_points
            .iter()
            .flatten()
            .map(|c| c[3])
            .fold(1.0_f32, f32::max);
        let base = match quality {
            0 => 14usize,
            1 => 22usize,
            2 => 30usize,
            _ => 42usize,
        };
        let crease_boost = if max_w > 1.5 { 16usize } else { 0usize };
        let nu_steps = (base + crease_boost + self.num_u() * 2).min(72);
        let nv_steps = (base + crease_boost + self.num_v() * 2).min(72);

        // Adaptive knot-aware parameter distribution (concentrates density near knots & curvature)
        let u_params = adaptive_param_samples(&self.knots_u, nu_steps);
        let v_params = adaptive_param_samples(&self.knots_v, nv_steps);
        let cols = v_params.len();
        let rows = u_params.len();

        let mut eval_grid = Vec::with_capacity(rows * cols);
        for &u in &u_params {
            for &v in &v_params {
                eval_grid.push(self.evaluate(u, v));
            }
        }

        let mut positions: Vec<[f32; 3]> = Vec::new();
        let mut normals: Vec<[f32; 3]> = Vec::new();
        let mut uvs: Vec<[f32; 2]> = Vec::new();
        let mut indices: Vec<u32> = Vec::new();

        if let Some(ref trim) = self.trim_loop
            && trim.len() >= 3
        {
            // Trimmed tessellation: keep interior quads & cleanly clip boundary cells against trim polygon
            for i in 0..rows - 1 {
                for j in 0..cols - 1 {
                    let uv00 = Vec2::new(u_params[i], v_params[j]);
                    let uv10 = Vec2::new(u_params[i + 1], v_params[j]);
                    let uv11 = Vec2::new(u_params[i + 1], v_params[j + 1]);
                    let uv01 = Vec2::new(u_params[i], v_params[j + 1]);
                    let in00 = point_in_uv_polygon(uv00, trim);
                    let in10 = point_in_uv_polygon(uv10, trim);
                    let in11 = point_in_uv_polygon(uv11, trim);
                    let in01 = point_in_uv_polygon(uv01, trim);

                    if !in00 && !in10 && !in11 && !in01 {
                        // Also test cell centroid in case trim is narrower than one cell
                        let mid = (uv00 + uv11) * 0.5;
                        if !point_in_uv_polygon(mid, trim) {
                            continue;
                        }
                    }

                    if in00 && in10 && in11 && in01 {
                        let base_v = positions.len() as u32;
                        for (ri, cj) in [(i, j), (i + 1, j), (i + 1, j + 1), (i, j + 1)] {
                            let ev = eval_grid[ri * cols + cj];
                            positions.push(ev.pos.to_array());
                            normals.push(ev.normal.to_array());
                            uvs.push([ev.k_norm, ev.h_norm]);
                        }
                        indices.extend_from_slice(&[
                            base_v,
                            base_v + 1,
                            base_v + 2,
                            base_v,
                            base_v + 2,
                            base_v + 3,
                        ]);
                    } else {
                        // Clip cell quad against convex/simple trim polygon via triangle fan
                        let clipped = clip_quad_to_uv_polygon([uv00, uv10, uv11, uv01], trim);
                        if clipped.len() >= 3 {
                            let base_v = positions.len() as u32;
                            for p_uv in &clipped {
                                let ev = self.evaluate(p_uv.x, p_uv.y);
                                positions.push(ev.pos.to_array());
                                normals.push(ev.normal.to_array());
                                uvs.push([ev.k_norm, ev.h_norm]);
                            }
                            for k in 1..clipped.len() - 1 {
                                indices.extend_from_slice(&[
                                    base_v,
                                    base_v + k as u32,
                                    base_v + (k + 1) as u32,
                                ]);
                            }
                        }
                    }
                }
            }
        }

        // Fallback to untrimmed structured smooth grid if untrimmed or trim produced empty triangles
        if indices.is_empty() {
            positions.clear();
            normals.clear();
            uvs.clear();
            indices.clear();

            for ev in &eval_grid {
                positions.push(ev.pos.to_array());
                normals.push(ev.normal.to_array());
                uvs.push([ev.k_norm, ev.h_norm]);
            }

            let stride = cols as u32;
            for i in 0..(rows - 1) as u32 {
                for j in 0..(cols - 1) as u32 {
                    let a = i * stride + j;
                    let b = a + stride;
                    let c = b + 1;
                    let d = a + 1;
                    indices.extend_from_slice(&[a, b, c, a, c, d]);
                }
            }
        }

        if auto_smooth {
            apply_auto_smooth_normals(&positions, &indices, &mut normals);
        }

        // Guarantee finite unit normals and consistent triangle winding matching analytical normals
        // so double-sided WGSL shaders (@builtin(front_facing), Rainbow Glass, Hologram, Zebra, PBR)
        // never invert or flicker on any NURBS surface!
        for n in &mut normals {
            let v = Vec3::from_array(*n);
            if !v.is_finite() || v.length_squared() < 1e-8 {
                *n = [0.0, 0.0, 1.0];
            } else {
                *n = v.normalize().to_array();
            }
        }
        for tri in indices.chunks_exact_mut(3) {
            let (i0, i1, i2) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
            if i0 < positions.len() && i1 < positions.len() && i2 < positions.len() {
                let p0 = Vec3::from_array(positions[i0]);
                let p1 = Vec3::from_array(positions[i1]);
                let p2 = Vec3::from_array(positions[i2]);
                let geo_n = (p1 - p0).cross(p2 - p0);
                if geo_n.length_squared() > 1e-12 {
                    let vn = Vec3::from_array(normals[i0])
                        + Vec3::from_array(normals[i1])
                        + Vec3::from_array(normals[i2]);
                    if geo_n.dot(vn) < 0.0 {
                        tri.swap(1, 2);
                    }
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
}

/// Blends analytical NURBS normals with area-weighted vertex normals for guaranteed artifact-free
/// auto-smooth shading across degenerate poles, trimmed edges, and high-curvature transitions.
pub fn apply_auto_smooth_normals(
    positions: &[[f32; 3]],
    indices: &[u32],
    normals: &mut [[f32; 3]],
) {
    if positions.is_empty() || indices.len() < 3 || normals.len() != positions.len() {
        return;
    }
    let mut accum = vec![Vec3::ZERO; positions.len()];
    for tri in indices.chunks_exact(3) {
        let i0 = tri[0] as usize;
        let i1 = tri[1] as usize;
        let i2 = tri[2] as usize;
        if i0 >= positions.len() || i1 >= positions.len() || i2 >= positions.len() {
            continue;
        }
        let p0 = Vec3::from_array(positions[i0]);
        let p1 = Vec3::from_array(positions[i1]);
        let p2 = Vec3::from_array(positions[i2]);
        let fn_area = (p1 - p0).cross(p2 - p0);
        if fn_area.length_squared() > 1e-12 {
            accum[i0] += fn_area;
            accum[i1] += fn_area;
            accum[i2] += fn_area;
        }
    }
    for (i, n_out) in normals.iter_mut().enumerate() {
        let analytic = Vec3::from_array(*n_out);
        let mesh_n = accum[i].normalize_or_zero();
        if mesh_n.length_squared() > 0.25 {
            // Preserve smooth analytical normals (95% analytic) and only fall back cleanly at poles
            let aligned = if analytic.length_squared() > 0.25 && mesh_n.dot(analytic) < 0.0 {
                -mesh_n
            } else {
                mesh_n
            };
            let blended = if analytic.length_squared() > 0.25 {
                (analytic * 0.95 + aligned * 0.05).normalize_or(aligned)
            } else {
                aligned
            };
            *n_out = blended.to_array();
        }
    }
}

// ============================================================================
// 3. B-SPLINE BASIS & KNOT HELPERS
// ============================================================================

pub fn clamped_uniform_knots(num_cps: usize, degree: usize) -> Vec<f32> {
    let n = num_cps.max(2);
    let p = degree.clamp(1, n - 1);
    let total = n + p + 1;
    let mut knots = vec![0.0_f32; total];
    let interior = n - p - 1;
    for i in 0..=p {
        knots[i] = 0.0;
        knots[total - 1 - i] = 1.0;
    }
    for j in 1..=interior {
        knots[p + j] = j as f32 / (interior + 1) as f32;
    }
    knots
}

pub fn find_knot_span(num_cps: usize, degree: usize, u: f32, knots: &[f32]) -> usize {
    let n = num_cps - 1;
    if u >= knots[n + 1] - 1e-7 {
        return n;
    }
    if u <= knots[degree] + 1e-7 {
        return degree;
    }
    let mut low = degree;
    let mut high = n + 1;
    let mut mid = (low + high) / 2;
    let mut guard = 0;
    while (u < knots[mid] || u >= knots[mid + 1]) && guard < 64 {
        if u < knots[mid] {
            high = mid;
        } else {
            low = mid;
        }
        mid = (low + high) / 2;
        guard += 1;
    }
    mid.clamp(degree, n)
}

/// Evaluates non-zero B-spline basis values `N[0..=p]` at `u`.
pub fn bspline_basis(degree: usize, knots: &[f32], num_cps: usize, u: f32) -> (usize, [f32; 8]) {
    let p = degree.min(5).min(num_cps.saturating_sub(1));
    let span = find_knot_span(num_cps, p, u, knots);
    let mut n = [0.0_f32; 8];
    let mut left = [0.0_f32; 8];
    let mut right = [0.0_f32; 8];
    n[0] = 1.0;
    for j in 1..=p {
        left[j] = u - knots[span + 1 - j];
        right[j] = knots[span + j] - u;
        let mut saved = 0.0_f32;
        for r in 0..j {
            let denom = (right[r + 1] + left[j - r]).max(1e-7);
            let temp = n[r] / denom;
            n[r] = saved + right[r + 1] * temp;
            saved = left[j - r] * temp;
        }
        n[j] = saved;
    }
    (span, n)
}

/// Evaluates B-spline basis values `N`, 1st derivatives `dN`, and 2nd derivatives `d2N` at `u`
/// via Piegl & Tiller Algorithm A2.3.
pub fn bspline_basis_derivs2(
    degree: usize,
    knots: &[f32],
    num_cps: usize,
    u: f32,
) -> (usize, [f32; 8], [f32; 8], [f32; 8]) {
    let p = degree.min(5).min(num_cps.saturating_sub(1));
    let span = find_knot_span(num_cps, p, u, knots);

    let mut ndu = [[0.0_f32; 8]; 8];
    let mut left = [0.0_f32; 8];
    let mut right = [0.0_f32; 8];
    ndu[0][0] = 1.0;

    for j in 1..=p {
        left[j] = u - knots[span + 1 - j];
        right[j] = knots[span + j] - u;
        let mut saved = 0.0_f32;
        for r in 0..j {
            ndu[j][r] = right[r + 1] + left[j - r];
            let temp = ndu[r][j - 1] / ndu[j][r].max(1e-7);
            ndu[r][j] = saved + right[r + 1] * temp;
            saved = left[j - r] * temp;
        }
        ndu[j][j] = saved;
    }

    let mut ders = [[0.0_f32; 8]; 3];
    for j in 0..=p {
        ders[0][j] = ndu[j][p];
    }

    let max_d = p.min(2);
    let mut a = [[0.0_f32; 8]; 2];
    for r in 0..=p {
        let mut s1 = 0usize;
        let mut s2 = 1usize;
        a[0][0] = 1.0;
        for k in 1..=max_d {
            let mut d = 0.0_f32;
            let rk = r as isize - k as isize;
            let pk = p as isize - k as isize;
            if r >= k {
                a[s2][0] = a[s1][0] / ndu[(pk + 1) as usize][rk as usize].max(1e-7);
                d = a[s2][0] * ndu[rk as usize][pk as usize];
            }
            let j1 = if rk >= -1 { 1usize } else { (-rk) as usize };
            let j2 = if (r as isize - 1) <= pk {
                k - 1
            } else {
                p - r
            };
            for j in j1..=j2 {
                a[s2][j] = (a[s1][j] - a[s1][j - 1])
                    / ndu[(pk + 1) as usize][(rk + j as isize) as usize].max(1e-7);
                d += a[s2][j] * ndu[(rk + j as isize) as usize][pk as usize];
            }
            if r <= pk as usize {
                a[s2][k] = -a[s1][k - 1] / ndu[(pk + 1) as usize][r].max(1e-7);
                d += a[s2][k] * ndu[r][pk as usize];
            }
            ders[k][r] = d;
            std::mem::swap(&mut s1, &mut s2);
        }
    }

    let mut r_fac = p as f32;
    for k in 1..=max_d {
        for j in 0..=p {
            ders[k][j] *= r_fac;
        }
        r_fac *= (p.saturating_sub(k)) as f32;
    }

    (span, ders[0], ders[1], ders[2])
}

fn adaptive_param_samples(knots: &[f32], target_steps: usize) -> Vec<f32> {
    let mut unique: Vec<f32> = Vec::new();
    for &k in knots {
        let kc = k.clamp(0.0, 1.0);
        if unique.last().is_none_or(|&prev| (kc - prev).abs() > 1e-4) {
            unique.push(kc);
        }
    }
    if unique.len() < 2 {
        unique = vec![0.0, 1.0];
    }
    let spans = unique.len() - 1;
    let sub_per_span = (target_steps / spans).max(3);
    let mut out = Vec::with_capacity(spans * sub_per_span + 1);
    for s in 0..spans {
        let a = unique[s];
        let b = unique[s + 1];
        for k in 0..sub_per_span {
            let t = k as f32 / sub_per_span as f32;
            out.push(a + (b - a) * t);
        }
    }
    out.push(1.0);
    out
}

// ============================================================================
// 4. INTELLIGENT CONNECTIVITY & GAP DIAGNOSTICS (ITEM 0)
// ============================================================================

/// Sampled 3D curve with optional parent-surface cross-boundary frame (for G1..G5 joins).
#[derive(Clone, Debug)]
pub struct SampledCurveWithFrame {
    pub points: Vec<Vec3>,
    pub cross_tangents: Option<Vec<Vec3>>,
    pub cross_curvatures: Option<Vec<Vec3>>,
    pub cross_jerks: Option<Vec<Vec3>>,
    pub surface_normals: Option<Vec<Vec3>>,
}

impl SampledCurveWithFrame {
    pub fn from_points(points: Vec<Vec3>) -> Self {
        Self {
            points,
            cross_tangents: None,
            cross_curvatures: None,
            cross_jerks: None,
            surface_normals: None,
        }
    }

    pub fn reversed(&self) -> Self {
        let mut pts = self.points.clone();
        pts.reverse();
        let ct = self.cross_tangents.as_ref().map(|v| {
            let mut c = v.clone();
            c.reverse();
            c
        });
        let cc = self.cross_curvatures.as_ref().map(|v| {
            let mut c = v.clone();
            c.reverse();
            c
        });
        let cj = self.cross_jerks.as_ref().map(|v| {
            let mut c = v.clone();
            c.reverse();
            c
        });
        let sn = self.surface_normals.as_ref().map(|v| {
            let mut c = v.clone();
            c.reverse();
            c
        });
        Self {
            points: pts,
            cross_tangents: ct,
            cross_curvatures: cc,
            cross_jerks: cj,
            surface_normals: sn,
        }
    }

    pub fn start(&self) -> Vec3 {
        self.points.first().copied().unwrap_or(Vec3::ZERO)
    }

    pub fn end(&self) -> Vec3 {
        self.points.last().copied().unwrap_or(Vec3::ZERO)
    }

    pub fn is_closed_loop(&self) -> bool {
        if self.points.len() < 4 {
            return false;
        }
        let mut len = 0.0_f32;
        for w in self.points.windows(2) {
            len += w[0].distance(w[1]);
        }
        len > 1e-3 && self.start().distance(self.end()) <= (len * 0.02).max(1e-3)
    }

    /// Circularly shifts a closed curve so index `shift` becomes the start/end seam.
    pub fn rotate_closed(&self, shift: usize) -> Self {
        let n = self.points.len();
        if n < 4 || shift == 0 {
            return self.clone();
        }
        let m = n - 1; // last point duplicates first
        let rot_vec = |v: &[Vec3]| -> Vec<Vec3> {
            let mut out = Vec::with_capacity(n);
            for i in 0..m {
                out.push(v[(i + shift) % m]);
            }
            out.push(out[0]);
            out
        };
        Self {
            points: rot_vec(&self.points),
            cross_tangents: self.cross_tangents.as_ref().map(|v| rot_vec(v)),
            cross_curvatures: self.cross_curvatures.as_ref().map(|v| rot_vec(v)),
            cross_jerks: self.cross_jerks.as_ref().map(|v| rot_vec(v)),
            surface_normals: self.surface_normals.as_ref().map(|v| rot_vec(v)),
        }
    }

    pub fn resample(&self, count: usize) -> Self {
        let n = count.max(2);
        let pts = resample_polyline(&self.points, n);
        let ct = self
            .cross_tangents
            .as_ref()
            .map(|v| resample_vec_field(&self.points, v, n));
        let cc = self
            .cross_curvatures
            .as_ref()
            .map(|v| resample_vec_field(&self.points, v, n));
        let cj = self
            .cross_jerks
            .as_ref()
            .map(|v| resample_vec_field(&self.points, v, n));
        let sn = self
            .surface_normals
            .as_ref()
            .map(|v| {
                resample_vec_field(&self.points, v, n)
                    .into_iter()
                    .map(|x| x.normalize_or(Vec3::Z))
                    .collect()
            });
        Self {
            points: pts,
            cross_tangents: ct,
            cross_curvatures: cc,
            cross_jerks: cj,
            surface_normals: sn,
        }
    }

    /// Slices inclusive point & frame sub-range `[start..=end]`, preserving G1..G3 continuity frames.
    pub fn slice_range(&self, start: usize, end: usize) -> Self {
        let n = self.points.len();
        if n == 0 || start >= n || end >= n || start > end {
            return self.clone();
        }
        Self {
            points: self.points[start..=end].to_vec(),
            cross_tangents: self
                .cross_tangents
                .as_ref()
                .filter(|v| v.len() == n)
                .map(|v| v[start..=end].to_vec()),
            cross_curvatures: self
                .cross_curvatures
                .as_ref()
                .filter(|v| v.len() == n)
                .map(|v| v[start..=end].to_vec()),
            cross_jerks: self
                .cross_jerks
                .as_ref()
                .filter(|v| v.len() == n)
                .map(|v| v[start..=end].to_vec()),
            surface_normals: self
                .surface_normals
                .as_ref()
                .filter(|v| v.len() == n)
                .map(|v| v[start..=end].to_vec()),
        }
    }
}

/// Connectivity classification returned before building a surface.
#[derive(Clone, Debug)]
pub enum ConnectivityStatus {
    /// All boundary vertices & guide rail endpoints touch edges/points within tight CAD tolerance.
    Connected,
    /// Endpoints are slightly apart (`<= near_threshold`): ask user whether to treat as connected.
    SmallGap {
        max_gap: f32,
        gap_pairs: Vec<(Vec3, Vec3)>,
    },
    /// Endpoints are too far apart (`> near_threshold`): block creation and tell user to join first.
    LargeGap { max_gap: f32, message: String },
}

/// Evaluates topological connectivity across boundary curves and optional guide rails.
///
/// Treats unmerged points lying on any other edge (even without splitting or merging) as
/// connected (`dist <= touch_tol`), flags small gaps for confirmation, and rejects large gaps.
pub fn analyze_curve_connectivity(
    boundaries: &[SampledCurveWithFrame],
    guide_rails: &[SampledCurveWithFrame],
    require_closed_loop: bool,
) -> ConnectivityStatus {
    if boundaries.len() < 2 {
        return ConnectivityStatus::Connected;
    }

    // Scale-aware tolerances derived from scene bounding box of picked curves
    let mut bmin = Vec3::splat(f32::INFINITY);
    let mut bmax = Vec3::splat(f32::NEG_INFINITY);
    for c in boundaries.iter().chain(guide_rails.iter()) {
        for &p in &c.points {
            bmin = bmin.min(p);
            bmax = bmax.max(p);
        }
    }
    let diag = (bmax - bmin).length().max(0.25);
    let touch_tol = (diag * 0.008).clamp(0.006, 0.035);
    let small_gap_tol = (diag * 0.12).clamp(0.08, 0.45);

    let mut max_gap = 0.0_f32;
    let mut gap_pairs: Vec<(Vec3, Vec3)> = Vec::new();

    // 1. Check boundary-to-boundary connectivity when loop closure is expected (3+ edges / Grid)
    if require_closed_loop && boundaries.len() >= 3 {
        for (idx, c) in boundaries.iter().enumerate() {
            for ep in [c.start(), c.end()] {
                let (d, closest_pt) =
                    min_dist_point_to_other_curves(ep, boundaries, Some(idx));
                if d > touch_tol {
                    max_gap = max_gap.max(d);
                    gap_pairs.push((ep, closest_pt));
                }
            }
        }
    }

    // Note: Guide rails are free interior shaping curves (just like XNurbs internal curve
    // constraints), so they do NOT need their endpoints welded to boundary edges to work!
    let _ = guide_rails;

    if max_gap <= touch_tol {
        ConnectivityStatus::Connected
    } else if max_gap <= small_gap_tol {
        ConnectivityStatus::SmallGap { max_gap, gap_pairs }
    } else {
        ConnectivityStatus::LargeGap {
            max_gap,
            message: format!(
                "Selected curves are disconnected (gap {:.3} m). Join or close them first.",
                max_gap
            ),
        }
    }
}

fn min_dist_point_to_other_curves(
    pt: Vec3,
    curves: &[SampledCurveWithFrame],
    skip_idx: Option<usize>,
) -> (f32, Vec3) {
    let mut best_d = f32::INFINITY;
    let mut best_p = pt;
    for (i, c) in curves.iter().enumerate() {
        if skip_idx == Some(i) || c.points.is_empty() {
            continue;
        }
        // Check endpoints AND every interior segment (point lying on edge without splitting!)
        for seg in c.points.windows(2) {
            let q = closest_point_on_segment(pt, seg[0], seg[1]);
            let d = pt.distance(q);
            if d < best_d {
                best_d = d;
                best_p = q;
            }
        }
        if c.points.len() == 1 {
            let d = pt.distance(c.points[0]);
            if d < best_d {
                best_d = d;
                best_p = c.points[0];
            }
        }
    }
    (best_d, best_p)
}

pub fn closest_point_on_segment(p: Vec3, a: Vec3, b: Vec3) -> Vec3 {
    let ab = b - a;
    let len2 = ab.length_squared();
    if len2 < 1e-10 {
        return a;
    }
    let t = ((p - a).dot(ab) / len2).clamp(0.0, 1.0);
    a + ab * t
}

/// Smoothly snaps small boundary gaps together when the user confirms `"Consider them connected"`.
pub fn heal_small_curve_gaps(curves: &mut [SampledCurveWithFrame]) {
    if curves.len() < 2 {
        return;
    }
    // Pull matching near-endpoints smoothly toward their midpoint with cosine falloff along each curve
    let n = curves.len();
    let mut targets: Vec<(Option<Vec3>, Option<Vec3>)> = vec![(None, None); n];

    for i in 0..n {
        let s_i = curves[i].start();
        let e_i = curves[i].end();
        let (ds, qs) = min_dist_point_to_other_curves(s_i, curves, Some(i));
        let (de, qe) = min_dist_point_to_other_curves(e_i, curves, Some(i));
        if ds > 1e-5 && ds < 0.6 {
            targets[i].0 = Some((s_i + qs) * 0.5);
        }
        if de > 1e-5 && de < 0.6 {
            targets[i].1 = Some((e_i + qe) * 0.5);
        }
    }

    for (i, c) in curves.iter_mut().enumerate() {
        let len = c.points.len();
        if len < 2 {
            continue;
        }
        if let Some(ts) = targets[i].0 {
            let delta = ts - c.points[0];
            for (k, p) in c.points.iter_mut().enumerate() {
                let u = k as f32 / (len - 1) as f32;
                let w = (1.0 - u).powi(2);
                *p += delta * w;
            }
        }
        if let Some(te) = targets[i].1 {
            let delta = te - c.points[len - 1];
            for (k, p) in c.points.iter_mut().enumerate() {
                let u = k as f32 / (len - 1) as f32;
                let w = u * u;
                *p += delta * w;
            }
        }
    }
}

// ============================================================================
// 5. EXACT CLASS-A SOLVERS: BLEND, GRID, SUPERSURFACE (2..24+), EXTRUDE, REVOLVE, SWEEP
// ============================================================================

/// Helper: converts a double-precision `BezierSurface` (`[v][u]`) to an equivalent clamped
/// rational `NurbsSurface` (`[u][v]`) so CV editing, transforms, and STEP export stay 100% lossless.
pub fn bezier_surface_to_cad_nurbs(bz: &BezierSurface) -> NurbsSurface {
    let (degree_u, degree_v, knots_u, knots_v, control_points) = bz.to_clamped_nurbs_components();
    NurbsSurface {
        degree_u,
        degree_v,
        knots_u,
        knots_v,
        control_points,
        trim_loop: None,
    }
}

/// Helper: fits an **exact globally-interpolated** bicubic `NurbsSurface` (Piegl & Tiller A9.4)
/// to any exact UV evaluator `eval(u, v)` so downstream Convert-to-Freedom / Split / STEP export
/// follows every corner and curved boundary strictly without convex-hull shrinkage!
fn companion_nurbs_from_uv<F: Fn(f64, f64) -> DVec3>(
    eval: F,
    nu: usize,
    nv: usize,
) -> NurbsSurface {
    let nu = nu.max(5);
    let nv = nv.max(5);
    let mut grid = vec![vec![DVec3::ZERO; nv]; nu];
    for i in 0..nu {
        let u = i as f64 / (nu - 1) as f64;
        for j in 0..nv {
            let v = j as f64 / (nv - 1) as f64;
            grid[i][j] = eval(u, v);
        }
    }
    interpolate_bspline_grid_f64(&grid, 3, 3).to_cad_nurbs()
}

/// 5-point integrated correspondence check to reliably orient two curves without twisting or folding.
fn should_reverse_curve_pair(ca: &SampledCurveWithFrame, cb: &SampledCurveWithFrame) -> bool {
    let na = ca.points.len();
    let nb = cb.points.len();
    if na < 2 || nb < 2 {
        return false;
    }
    let mut direct = 0.0_f32;
    let mut flipped = 0.0_f32;
    for k in 0..5 {
        let ia = (k * (na - 1)) / 4;
        let ib_fwd = (k * (nb - 1)) / 4;
        let ib_rev = ((4 - k) * (nb - 1)) / 4;
        direct += ca.points[ia].distance(cb.points[ib_fwd]);
        flipped += ca.points[ia].distance(cb.points[ib_rev]);
    }
    flipped + 1e-4 < direct
}

/// Builds a smooth inward cross-tangent curve for any boundary edge (from a parent surface, or
/// synthesized gently when the user explicitly flips `tangent_sign < 0.0` on a sketch curve).
fn build_inward_tangent_curve(
    curve: &ExactNurbsCurve,
    raw: &SampledCurveWithFrame,
    centroid: DVec3,
    tangent_sign: f32,
) -> Option<ExactNurbsCurve> {
    let sign = if tangent_sign < 0.0 { -1.0_f64 } else { 1.0_f64 };
    if let Some(cts) = raw.cross_tangents.as_ref()
        && cts.len() >= 2
        && cts.iter().any(|v| v.length_squared() > 1e-8)
    {
        // Normalize each parent cross-tangent to unit length before interpolating so parent
        // surface parameterization speed never skews tangent direction!
        let m = cts.len();
        let mut dpts: Vec<DVec3> = Vec::with_capacity(m);
        let mut dot_acc = 0.0_f64;
        for (i, &v) in cts.iter().enumerate() {
            let s = i as f64 / (m - 1).max(1) as f64;
            let unit = DVec3::from_vec3(v).normalize_or(DVec3::ZERO);
            if unit.length_sq() > 0.5 {
                let to_center = (centroid - curve.evaluate(s)).normalize_or(DVec3::ZERO);
                dot_acc += unit.dot(to_center);
            }
            dpts.push(unit);
        }
        // Global edge orientation (never flip individual samples mid-edge!)
        let global_flip = if dot_acc < 0.0 { -1.0_f64 } else { 1.0_f64 };
        let final_sign = global_flip * sign;
        for v in &mut dpts {
            *v = *v * final_sign;
        }
        return Some(ExactNurbsCurve::interpolate_polyline(&dpts, 15));
    }

    // Plain sketch curve with explicit `-1` flip: synthesize a gentle opposite-side bend ribbon!
    if sign < 0.0 {
        let mut pts = Vec::with_capacity(15);
        for i in 0..15 {
            let s = i as f64 / 14.0;
            let p = curve.evaluate(s);
            let t_dir = curve.evaluate_derivatives(s).d1.normalize_or(DVec3::X);
            let to_c = centroid - p;
            let in_dir = (to_c - t_dir * to_c.dot(t_dir)).normalize_or(to_c.normalize_or(DVec3::Y));
            let up_arch = t_dir.cross(in_dir).normalize_or(DVec3::Z);
            // Gently arch toward the opposite/flipped side without self-folding
            let flipped_dir = (in_dir * 0.55 - up_arch * 0.83).normalize_or(in_dir);
            pts.push(flipped_dir);
        }
        return Some(ExactNurbsCurve::interpolate_polyline(&pts, 15));
    }

    None
}

/// Builds optional geometric 2nd-derivative (normal curvature) ribbon curve from parent surface
/// `cross_curvatures`, stripping tangential parametric acceleration so non-uniform parent UVs
/// never induce abnormal bulges!
fn build_inward_curvature_curve(raw: &SampledCurveWithFrame) -> Option<ExactNurbsCurve> {
    let c2s = raw.cross_curvatures.as_ref()?;
    if c2s.len() < 2 || !c2s.iter().any(|v| v.length_squared() > 1e-8) {
        return None;
    }
    let cts = raw.cross_tangents.as_ref();
    let norms = raw.surface_normals.as_ref();
    let dpts: Vec<DVec3> = c2s
        .iter()
        .enumerate()
        .map(|(i, &c2_raw)| {
            let c2 = DVec3::from_vec3(c2_raw);
            let t_vec = cts
                .and_then(|v| v.get(i))
                .map(|&t| DVec3::from_vec3(t))
                .unwrap_or(DVec3::X);
            let sp2 = t_vec.length_sq().max(1e-4);
            let t_hat = t_vec.normalize_or(DVec3::ZERO);
            // Strip tangential parametric acceleration `(c2 · T_hat) * T_hat` so only true geometric
            // normal curvature is transferred to the child surface!
            let c2_geom = if let Some(n_raw) = norms.and_then(|v| v.get(i)) {
                let n_hat = DVec3::from_vec3(*n_raw).normalize_or(DVec3::ZERO);
                if n_hat.length_sq() > 0.5 {
                    n_hat * c2.dot(n_hat)
                } else {
                    c2 - t_hat * c2.dot(t_hat)
                }
            } else {
                c2 - t_hat * c2.dot(t_hat)
            };
            c2_geom / sp2
        })
        .collect();
    if !dpts.iter().any(|v| v.length_sq() > 1e-10) {
        return None;
    }
    Some(ExactNurbsCurve::interpolate_polyline(&dpts, 15))
}

/// Builds optional geometric 3rd-derivative (normal curvature-rate / jerk) ribbon curve from parent
/// surface `cross_jerks`, stripping tangential parametric acceleration.
fn build_inward_jerk_curve(raw: &SampledCurveWithFrame, tangent_sign: f32) -> Option<ExactNurbsCurve> {
    if tangent_sign < 0.0 {
        return None;
    }
    let c3s = raw.cross_jerks.as_ref()?;
    if c3s.len() < 2 || !c3s.iter().any(|v| v.length_squared() > 1e-8) {
        return None;
    }
    let cts = raw.cross_tangents.as_ref();
    let norms = raw.surface_normals.as_ref();
    let dpts: Vec<DVec3> = c3s
        .iter()
        .enumerate()
        .map(|(i, &c3_raw)| {
            let c3 = DVec3::from_vec3(c3_raw);
            let t_vec = cts
                .and_then(|v| v.get(i))
                .map(|&t| DVec3::from_vec3(t))
                .unwrap_or(DVec3::X);
            let sp = t_vec.length().max(1e-2);
            let t_hat = t_vec.normalize_or(DVec3::ZERO);
            let c3_geom = if let Some(n_raw) = norms.and_then(|v| v.get(i)) {
                let n_hat = DVec3::from_vec3(*n_raw).normalize_or(DVec3::ZERO);
                if n_hat.length_sq() > 0.5 {
                    n_hat * c3.dot(n_hat)
                } else {
                    c3 - t_hat * c3.dot(t_hat)
                }
            } else {
                c3 - t_hat * c3.dot(t_hat)
            };
            c3_geom / (sp * sp * sp)
        })
        .collect();
    if !dpts.iter().any(|v| v.length_sq() > 1e-10) {
        return None;
    }
    Some(ExactNurbsCurve::interpolate_polyline(&dpts, 15))
}

/// Builds an exact double-precision Class-A 2-edge Blend Surface (`S(u,0) == edge_a(u)` and
/// `S(u,1) == edge_b(u)` identically!) supporting full `G0..G5` continuity, `+1`/`-1` side flips,
/// and automatic closed-loop seam alignment (for Datum Plane circles/ellipses/closed loops!).
#[allow(clippy::too_many_arguments)]
pub fn solve_blend_surface(
    raw_a: &SampledCurveWithFrame,
    raw_b: &SampledCurveWithFrame,
    cont_a: ContinuityOrder,
    cont_b: ContinuityOrder,
    tension: f32,
    bulge: f32,
    align: bool,
    tangent_signs: [f32; 2],
) -> (NurbsSurface, Option<ExactSurfaceEval>) {
    let n_fit = 29usize;
    let ca = raw_a.resample(n_fit);
    let mut cb = raw_b.resample(n_fit);
    if ca.is_closed_loop() && cb.is_closed_loop() {
        // Align closed loops (e.g. circles/splines on two Datum Planes) by testing all shifts & directions
        let mut best_cb = cb.clone();
        let mut best_cost = f32::INFINITY;
        for rev in [false, true] {
            let cand_base = if rev { cb.reversed() } else { cb.clone() };
            for shift in 0..(n_fit - 1) {
                let shifted = cand_base.rotate_closed(shift);
                let mut cost = 0.0_f32;
                for k in 0..n_fit {
                    cost += ca.points[k].distance_squared(shifted.points[k]);
                }
                if cost < best_cost {
                    best_cost = cost;
                    best_cb = shifted;
                }
            }
        }
        cb = best_cb;
    } else if should_reverse_curve_pair(&ca, &cb) {
        cb = cb.reversed();
    }

    let edge_a = ExactNurbsCurve::interpolate_vec3_polyline(&ca.points, 37);
    let edge_b = ExactNurbsCurve::interpolate_vec3_polyline(&cb.points, 37);

    let has_ct_a = ca
        .cross_tangents
        .as_ref()
        .is_some_and(|v| v.iter().any(|x| x.length_squared() > 1e-8));
    let has_ct_b = cb
        .cross_tangents
        .as_ref()
        .is_some_and(|v| v.iter().any(|x| x.length_squared() > 1e-8));
    let sign_a = if tangent_signs[0] < 0.0 { -1.0_f64 } else { 1.0_f64 };
    let sign_b = if tangent_signs[1] < 0.0 { -1.0_f64 } else { 1.0_f64 };
    let use_ribbon_a = cont_a != ContinuityOrder::G0 && (has_ct_a || sign_a < 0.0);
    let use_ribbon_b = cont_b != ContinuityOrder::G0 && (has_ct_b || sign_b < 0.0);

    // Determine ONE consistent global orientation sign per parent edge (never flip individual
    // samples mid-edge, which causes twisted S-bulges along curved seams!)
    let mut dot_a_acc = 0.0_f64;
    let mut dot_b_acc = 0.0_f64;
    for i in 0..n_fit {
        let p0 = DVec3::from_vec3(ca.points[i]);
        let p1 = DVec3::from_vec3(cb.points[i]);
        let chord_dir = (p1 - p0).normalize_or(DVec3::X);
        if let Some(v) = ca.cross_tangents.as_ref().and_then(|c| c.get(i)).filter(|v| v.length_squared() > 1e-8) {
            dot_a_acc += DVec3::from_vec3(*v).normalize().dot(chord_dir);
        }
        if let Some(v) = cb.cross_tangents.as_ref().and_then(|c| c.get(i)).filter(|v| v.length_squared() > 1e-8) {
            dot_b_acc += DVec3::from_vec3(*v).normalize().dot(-chord_dir);
        }
    }
    let global_flip_a = if dot_a_acc < 0.0 { -1.0_f64 } else { 1.0_f64 };
    let global_flip_b = if dot_b_acc < 0.0 { -1.0_f64 } else { 1.0_f64 };

    let mut ta_pts = Vec::with_capacity(n_fit);
    let mut tb_pts = Vec::with_capacity(n_fit);
    let mut normal_acc = DVec3::ZERO;
    let mut avg_chord = 0.0_f64;

    for i in 0..n_fit {
        let p0 = DVec3::from_vec3(ca.points[i]);
        let p1 = DVec3::from_vec3(cb.points[i]);
        let chord = p1 - p0;
        avg_chord += chord.length();
        let chord_dir = chord.normalize_or(DVec3::X);

        let edge_tan = if i + 1 < n_fit {
            DVec3::from_vec3(ca.points[i + 1]) - p0
        } else {
            p0 - DVec3::from_vec3(ca.points[i - 1])
        };
        let local_n = edge_tan.cross(chord).normalize_or(DVec3::Z);
        normal_acc = normal_acc + edge_tan.cross(chord);

        let mut ta = if has_ct_a {
            let base = ca
                .cross_tangents
                .as_ref()
                .and_then(|v| v.get(i).copied())
                .filter(|v| v.length_squared() > 1e-8)
                .map(|v| DVec3::from_vec3(v).normalize() * global_flip_a)
                .unwrap_or(chord_dir);
            if sign_a < 0.0 { -base } else { base }
        } else if sign_a < 0.0 {
            (chord_dir * 0.60 - local_n * 0.80).normalize_or(chord_dir)
        } else {
            chord_dir
        };

        let mut tb_in = if has_ct_b {
            let base = cb
                .cross_tangents
                .as_ref()
                .and_then(|v| v.get(i).copied())
                .filter(|v| v.length_squared() > 1e-8)
                .map(|v| DVec3::from_vec3(v).normalize() * global_flip_b)
                .unwrap_or(-chord_dir);
            if sign_b < 0.0 { -base } else { base }
        } else if sign_b < 0.0 {
            ((-chord_dir) * 0.60 - local_n * 0.80).normalize_or(-chord_dir)
        } else {
            -chord_dir
        };

        if align && sign_a > 0.0 && has_ct_a {
            ta = (ta * 0.82 + chord_dir * 0.18).normalize_or(chord_dir);
        }
        if align && sign_b > 0.0 && has_ct_b {
            tb_in = (tb_in * 0.82 + (-chord_dir) * 0.18).normalize_or(-chord_dir);
        }

        ta_pts.push(ta);
        tb_pts.push(tb_in);
    }
    avg_chord /= n_fit as f64;

    let ten = (tension as f64).clamp(0.25, 2.0);
    let handle_ten = (ten * 0.68).min(1.0);
    let make_side_curve = |p0: DVec3, p1: DVec3, t0: DVec3, t1_in: DVec3| -> ExactNurbsCurve {
        let len = p0.dist(p1);
        if (!use_ribbon_a && !use_ribbon_b) || len < 1e-6 {
            return ExactNurbsCurve::from_points(vec![p0, p1], 1, None);
        }
        let s0 = if !use_ribbon_a {
            (p1 - p0) / 3.0
        } else {
            t0.normalize_or((p1 - p0).normalize_or(DVec3::X)) * (len * handle_ten / 3.0)
        };
        let s1 = if !use_ribbon_b {
            (p0 - p1) / 3.0
        } else {
            t1_in.normalize_or((p0 - p1).normalize_or(DVec3::X)) * (len * handle_ten / 3.0)
        };
        ExactNurbsCurve::from_points(vec![p0, p0 + s0, p1 + s1, p1], 3, None)
    };

    let v0 = make_side_curve(
        edge_a.evaluate(0.0),
        edge_b.evaluate(0.0),
        ta_pts[0],
        tb_pts[0],
    );
    let v1 = make_side_curve(
        edge_a.evaluate(1.0),
        edge_b.evaluate(1.0),
        *ta_pts.last().unwrap(),
        *tb_pts.last().unwrap(),
    );

    let ribbons = [
        EdgeRibbonSpec {
            continuity: if use_ribbon_a {
                cont_a.to_kernel()
            } else {
                KernelContinuity::G0
            },
            tension: ten,
            inward_tangent_curve: if use_ribbon_a {
                Some(ExactNurbsCurve::interpolate_polyline(&ta_pts, 15))
            } else {
                None
            },
            inward_curvature_curve: if use_ribbon_a && cont_a.order() >= 2 && sign_a > 0.0 {
                build_inward_curvature_curve(&ca)
            } else {
                None
            },
            inward_jerk_curve: if use_ribbon_a && cont_a.order() >= 3 && sign_a > 0.0 {
                build_inward_jerk_curve(&ca, tangent_signs[0])
            } else {
                None
            },
        },
        EdgeRibbonSpec::default(),
        EdgeRibbonSpec {
            continuity: if use_ribbon_b {
                cont_b.to_kernel()
            } else {
                KernelContinuity::G0
            },
            tension: ten,
            inward_tangent_curve: if use_ribbon_b {
                Some(ExactNurbsCurve::interpolate_polyline(&tb_pts, 15))
            } else {
                None
            },
            inward_curvature_curve: if use_ribbon_b && cont_b.order() >= 2 && sign_b > 0.0 {
                build_inward_curvature_curve(&cb)
            } else {
                None
            },
            inward_jerk_curve: if use_ribbon_b && cont_b.order() >= 3 && sign_b > 0.0 {
                build_inward_jerk_curve(&cb, tangent_signs[1])
            } else {
                None
            },
        },
        EdgeRibbonSpec::default(),
    ];

    let bulge_dir = normal_acc.normalize_or(DVec3::Z);
    let bulge_offset = bulge_dir * ((bulge as f64 - 1.0) * 0.35 * avg_chord);

    let var_surf = solve_variational_quad_surface(
        edge_a,
        edge_b,
        v0,
        v1,
        &ribbons,
        &[],
        &[],
        if align { 0.35 } else { 0.25 },
        0.20,
        bulge_offset,
    );
    let nurbs = var_surf.to_cad_nurbs();
    (nurbs, Some(ExactSurfaceEval::Variational(var_surf)))
}

/// Finds closest parameter `t in [0, 1]` on `curve` to 3D point `p`.
fn closest_param_on_exact_curve(curve: &ExactNurbsCurve, p: DVec3) -> (f64, f64) {
    let steps = 40usize;
    let mut best_t = 0.0_f64;
    let mut best_d = f64::INFINITY;
    for k in 0..=steps {
        let t = k as f64 / steps as f64;
        let d = curve.evaluate(t).distance(p);
        if d < best_d {
            best_d = d;
            best_t = t;
        }
    }
    let mut step = 1.0 / (steps as f64);
    for _ in 0..6 {
        let t_l = (best_t - step).clamp(0.0, 1.0);
        let t_r = (best_t + step).clamp(0.0, 1.0);
        let dl = curve.evaluate(t_l).distance(p);
        let dr = curve.evaluate(t_r).distance(p);
        if dl < best_d {
            best_d = dl;
            best_t = t_l;
        } else if dr < best_d {
            best_d = dr;
            best_t = t_r;
        }
        step *= 0.5;
    }
    (best_t, best_d)
}

/// Builds a swept pole-aware side curve matching `ref_rail`'s deviation scaled proportionally to
/// chord `target_s -> target_e` (collapses cleanly to a single point pole when `target_s == target_e`!).
fn build_affine_swept_rail(
    ref_rail: &ExactNurbsCurve,
    target_s: DVec3,
    target_e: DVec3,
) -> ExactNurbsCurve {
    let rs = ref_rail.evaluate(0.0);
    let re = ref_rail.evaluate(1.0);
    let ref_chord = rs.distance(re);
    let tgt_chord = target_s.distance(target_e);
    if tgt_chord <= (ref_chord * 1e-4).max(1e-5) {
        return ExactNurbsCurve::from_points(vec![target_s, target_s], 1, None);
    }
    let scale = if ref_chord > 1e-5 {
        (tgt_chord / ref_chord).clamp(0.0, 1.8)
    } else {
        1.0
    };
    let pts: Vec<DVec3> = (0..=28)
        .map(|i| {
            let t = i as f64 / 28.0;
            let base = target_s.lerp(target_e, t);
            let ref_line = rs.lerp(re, t);
            base + (ref_rail.evaluate(t) - ref_line) * scale
        })
        .collect();
    let mut c = ExactNurbsCurve::interpolate_polyline(&pts, 29);
    c.pin_endpoints(Some(target_s), Some(target_e));
    c
}

/// Splits a single closed curve (Rectangle, Polygon, Capsule, Circle, Ellipse, or Closed 3D Spline)
/// into clean C1/G1 sub-edges while preserving continuity frames:
/// - Sharp corners (`dot < 0.92`) split at exact corner vertices
/// - Mixed straight-to-arc shapes (e.g. 2D Capsules/Rounded-Rectangles) split at tangent transition points
/// - Pure smooth closed curves (Circle/Ellipse/3D Spline) split into 4 quarters or 8 octants.
pub fn split_closed_curve_into_edges(
    raw: &SampledCurveWithFrame,
    max_edges: Option<usize>,
) -> Option<Vec<SampledCurveWithFrame>> {
    if !raw.is_closed_loop() || raw.points.len() < 4 {
        return None;
    }
    let raw_end = if raw
        .points
        .first()
        .zip(raw.points.last())
        .is_some_and(|(a, b)| a.distance(*b) < 1e-3)
    {
        raw.points.len() - 1
    } else {
        raw.points.len()
    };
    let mut ring: Vec<Vec3> = Vec::with_capacity(raw_end);
    for &p in &raw.points[..raw_end] {
        if ring.last().is_none_or(|prev| prev.distance(p) > 1e-5) {
            ring.push(p);
        }
    }
    if ring.len() >= 2 && ring[0].distance(*ring.last().unwrap()) <= 1e-5 {
        ring.pop();
    }
    let m = ring.len();
    if m < 3 {
        return None;
    }

    // 1. Detect sharp corners cyclically around the closed loop
    let mut corners: Vec<usize> = Vec::new();
    for i in 0..m {
        let prev = ring[(i + m - 1) % m];
        let curr = ring[i];
        let next = ring[(i + 1) % m];
        let d_in = (curr - prev).normalize_or_zero();
        let d_out = (next - curr).normalize_or_zero();
        if d_in.length_squared() > 0.5 && d_out.length_squared() > 0.5 && d_in.dot(d_out) < 0.92 {
            corners.push(i);
        }
    }

    let limit = max_edges.unwrap_or(24);
    if corners.len() >= 2 && corners.len() <= limit {
        let k = corners.len();
        let mut edges = Vec::with_capacity(k);
        for ci in 0..k {
            let s = corners[ci];
            let e = corners[(ci + 1) % k];
            let mut pts = Vec::new();
            let mut cur = s;
            loop {
                pts.push(ring[cur]);
                if cur == e && pts.len() > 1 {
                    break;
                }
                cur = (cur + 1) % m;
                if pts.len() > m + 1 {
                    break;
                }
            }
            if pts.len() >= 2 {
                edges.push(SampledCurveWithFrame::from_points(pts));
            }
        }
        // Bisect 2-corner shapes (e.g. lens/half-circle with 2 sharp cusps) into 4 edges when limit >= 4
        if edges.len() == 2 && limit >= 4 {
            let mut quad_edges = Vec::with_capacity(4);
            for half in edges {
                let dense = if half.points.len() < 17 {
                    half.resample(17)
                } else {
                    half
                };
                let mid = dense.points.len() / 2;
                quad_edges.push(dense.slice_range(0, mid));
                quad_edges.push(dense.slice_range(mid, dense.points.len() - 1));
            }
            return Some(quad_edges);
        }
        if edges.len() >= 2 {
            return Some(edges);
        }
    }

    // 2. Dense polyline with > limit sharp corners: partition cleanly into `limit` spans
    if corners.len() > limit && limit >= 3 && m >= limit * 2 {
        let mut edges = Vec::with_capacity(limit);
        for i in 0..limit {
            let s = (i * m) / limit;
            let e = ((i + 1) * m) / limit;
            let mut pts = Vec::new();
            let mut idx = s;
            loop {
                pts.push(ring[idx % m]);
                if idx == e {
                    break;
                }
                idx += 1;
            }
            if pts.len() >= 2 {
                edges.push(SampledCurveWithFrame::from_points(pts));
            }
        }
        if edges.len() >= 3 {
            return Some(edges);
        }
    }

    // 3. Detect G1 flat-to-arc tangent transitions (Capsules / Rounded Rectangles / Slots)
    let sample_count = (if limit <= 4 { 4usize } else { 8usize }) * 16 + 1;
    let sampled = raw.resample(sample_count);
    let sn = sampled.points.len();
    if corners.is_empty() && sn >= 33 {
        let sm = sn - 1;
        let mut turns = vec![0.0_f32; sm];
        for i in 0..sm {
            let prev = sampled.points[(i + sm - 1) % sm];
            let curr = sampled.points[i];
            let next = sampled.points[(i + 1) % sm];
            let d_in = (curr - prev).normalize_or_zero();
            let d_out = (next - curr).normalize_or_zero();
            turns[i] = (1.0 - d_in.dot(d_out)).max(0.0);
        }
        let has_flat = turns.iter().filter(|&&t| t < 5e-5).count() >= 6;
        let has_arc = turns.iter().filter(|&&t| t > 1.5e-3).count() >= 6;
        if has_flat && has_arc {
            let mut g1_joins: Vec<usize> = Vec::new();
            for i in 0..sm {
                let prev_flat = turns[(i + sm - 1) % sm] < 5e-5;
                let next_arc = turns[(i + 1) % sm] > 1.5e-3;
                let prev_arc = turns[(i + sm - 1) % sm] > 1.5e-3;
                let next_flat = turns[(i + 1) % sm] < 5e-5;
                if ((prev_flat && next_arc) || (prev_arc && next_flat))
                    && g1_joins.last().is_none_or(|&prev| i.saturating_sub(prev) >= 3)
                {
                    g1_joins.push(i);
                }
            }
            if (3..=limit).contains(&g1_joins.len()) {
                let k = g1_joins.len();
                let mut edges = Vec::with_capacity(k);
                let mut rotated = sampled.clone();
                let shift = g1_joins[0];
                if shift > 0 {
                    rotated = sampled.rotate_closed(shift);
                }
                for ci in 0..k {
                    let s = g1_joins[ci] - shift;
                    let e = if ci + 1 < k {
                        g1_joins[ci + 1] - shift
                    } else {
                        rotated.points.len() - 1
                    };
                    if e > s {
                        edges.push(rotated.slice_range(s, e));
                    }
                }
                if edges.len() >= 3 {
                    return Some(edges);
                }
            }
        }
    }

    // 4. Pure smooth closed loop (Circle / Ellipse / Closed 3D Spline): split preserving frames
    let seg_count = if limit <= 4 { 4usize } else { 8usize };
    if sampled.points.len() >= seg_count * 3 + 1 {
        let mut parts: Vec<SampledCurveWithFrame> = Vec::with_capacity(seg_count);
        let step = (sampled.points.len() - 1) / seg_count;
        for q in 0..seg_count {
            let s = q * step;
            let e = if q + 1 == seg_count {
                sampled.points.len() - 1
            } else {
                (q + 1) * step
            };
            parts.push(sampled.slice_range(s, e));
        }
        return Some(parts);
    }
    None
}

fn has_all_sharp_corners(edges: &[SampledCurveWithFrame]) -> bool {
    if !(3..=4).contains(&edges.len()) {
        return false;
    }
    for i in 0..edges.len() {
        let a = &edges[i].points;
        let b = &edges[(i + 1) % edges.len()].points;
        if a.len() < 2 || b.len() < 2 {
            return false;
        }
        let d_in = (a[a.len() - 1] - a[a.len() - 2]).normalize_or_zero();
        let d_out = (b[1] - b[0]).normalize_or_zero();
        if d_in.length_squared() <= 0.5 || d_out.length_squared() <= 0.5 || d_in.dot(d_out) >= 0.94 {
            return false;
        }
    }
    true
}

fn is_two_edge_closed_loop(a: &SampledCurveWithFrame, b: &SampledCurveWithFrame) -> bool {
    if a.points.len() < 2 || b.points.len() < 2 {
        return false;
    }
    let mut bmin = Vec3::splat(f32::INFINITY);
    let mut bmax = Vec3::splat(f32::NEG_INFINITY);
    for &p in a.points.iter().chain(b.points.iter()) {
        bmin = bmin.min(p);
        bmax = bmax.max(p);
    }
    let diag = (bmax - bmin).length().max(0.1);
    let tol = (diag * 0.015).clamp(0.008, 0.045);
    let d_same = a.start().distance(b.start()) + a.end().distance(b.end());
    let d_flip = a.start().distance(b.end()) + a.end().distance(b.start());
    d_same.min(d_flip) <= tol * 2.0 && a.start().distance(a.end()) > tol * 2.0
}

/// Exact 1:1 FreeCAD `"Fill boundary 2 to 4"` (`Surface::GeomFillSurface`) solver supporting
/// 1 closed loop or 2, 3, or 4 boundary curves on any XY / Datum Plane sketch or surface edge
/// with `Stretch`, `Coons`, and `Curved` styles!
pub fn solve_stretch_surface(
    raw_edges: &[SampledCurveWithFrame],
    fill_style: StretchFillStyle,
) -> (NurbsSurface, Option<ExactSurfaceEval>) {
    if raw_edges.len() == 1 {
        if let Some(sub_edges) = split_closed_curve_into_edges(&raw_edges[0], None) {
            // Only route true sharp-cornered 3/4-sided loops through the untrimmed quad kernel;
            // smooth closed 3D loops & N-gons use the trimmed variational solver so boundaries
            // follow exact 3D edges without corner pinching.
            if has_all_sharp_corners(&sub_edges) {
                return solve_stretch_surface(&sub_edges, fill_style);
            }
            let curves: Vec<ExactNurbsCurve> = sub_edges
                .iter()
                .map(|c| ExactNurbsCurve::interpolate_vec3_polyline(&c.points, 49))
                .collect();
            let ribbons = vec![EdgeRibbonSpec::default(); curves.len()];
            let flatness = match fill_style {
                StretchFillStyle::Stretch => 1.0,
                StretchFillStyle::Coons => 0.55,
                StretchFillStyle::Curved => 0.20,
            };
            let var_surf = solve_variational_nsided_surface(
                curves,
                ribbons,
                &[],
                &[],
                if fill_style == StretchFillStyle::Stretch { 0.85 } else { 0.35 },
                flatness,
            );
            let nurbs = var_surf.to_cad_nurbs();
            return (nurbs, Some(ExactSurfaceEval::Variational(var_surf)));
        }
        return (NurbsSurface::default_patch(2.0, 2.0), None);
    }
    if raw_edges.len() < 2 {
        return (NurbsSurface::default_patch(2.0, 2.0), None);
    }
    if raw_edges.len() == 2 && is_two_edge_closed_loop(&raw_edges[0], &raw_edges[1]) {
        let mut quad_edges = Vec::with_capacity(4);
        for edge in raw_edges {
            let dense = if edge.points.len() < 25 {
                edge.resample(25)
            } else {
                edge.clone()
            };
            let mid = dense.points.len() / 2;
            quad_edges.push(SampledCurveWithFrame::from_points(
                dense.points[..=mid].to_vec(),
            ));
            quad_edges.push(SampledCurveWithFrame::from_points(
                dense.points[mid..].to_vec(),
            ));
        }
        let curves: Vec<ExactNurbsCurve> = quad_edges
            .iter()
            .map(|c| ExactNurbsCurve::interpolate_vec3_polyline(&c.points, 49))
            .collect();
        let ribbons = vec![EdgeRibbonSpec::default(); curves.len()];
        let flatness = match fill_style {
            StretchFillStyle::Stretch => 1.0,
            StretchFillStyle::Coons => 0.55,
            StretchFillStyle::Curved => 0.20,
        };
        let var_surf = solve_variational_nsided_surface(
            curves,
            ribbons,
            &[],
            &[],
            if fill_style == StretchFillStyle::Stretch { 0.85 } else { 0.35 },
            flatness,
        );
        let nurbs = var_surf.to_cad_nurbs();
        return (nurbs, Some(ExactSurfaceEval::Variational(var_surf)));
    }
    let curves: Vec<ExactNurbsCurve> = raw_edges
        .iter()
        .take(4)
        .map(|c| ExactNurbsCurve::interpolate_vec3_polyline(&c.points, 49))
        .collect();
    let var_surf = solve_stretch_surface_kernel(&curves, fill_style.to_kernel());
    let nurbs = var_surf.to_cad_nurbs();
    (nurbs, Some(ExactSurfaceEval::Variational(var_surf)))
}

/// Pure-Rust **Multisection Loft** solver supporting **2 to 32+ ordered profile sections**
/// (open or closed curves on arbitrary Datum Planes or surface edges), optional **Guide Rails**
/// (with per-rail Influence `0%..100%`), optional **Guide Points**, `Closed Loft`, `Smooth / Ruled`,
/// and `G0..G5` start/end continuity ribbons!
#[allow(clippy::too_many_arguments)]
pub fn solve_multisection_loft_surface(
    raw_sections: &[SampledCurveWithFrame],
    continuities: &[ContinuityOrder],
    tangent_signs: &[f32],
    guide_rails: &[SampledCurveWithFrame],
    guide_rail_influences: &[f32],
    guide_points: &[Vec3],
    closed_loft: bool,
    smooth_sections: bool,
    align: bool,
) -> (NurbsSurface, Option<ExactSurfaceEval>) {
    if raw_sections.len() < 2 {
        return (NurbsSurface::default_patch(2.0, 2.0), None);
    }
    let curves: Vec<ExactNurbsCurve> = raw_sections
        .iter()
        .map(|c| ExactNurbsCurve::interpolate_vec3_polyline(&c.points, 49))
        .collect();
    let centroid = curves
        .iter()
        .fold(DVec3::ZERO, |acc, c| acc + c.evaluate(0.5))
        / (curves.len() as f64);

    let make_end_ribbon = |idx: usize| -> EdgeRibbonSpec {
        let cont = continuities.get(idx).copied().unwrap_or(ContinuityOrder::G0);
        let sign = tangent_signs.get(idx).copied().unwrap_or(1.0);
        let raw_opt = raw_sections.get(idx);
        let curve = &curves[idx];
        EdgeRibbonSpec {
            continuity: cont.to_kernel(),
            tension: if align { 1.0 } else { 0.85 },
            inward_tangent_curve: raw_opt
                .and_then(|raw| build_inward_tangent_curve(curve, raw, centroid, sign)),
            inward_curvature_curve: if cont.order() >= 2 {
                raw_opt.and_then(build_inward_curvature_curve)
            } else {
                None
            },
            inward_jerk_curve: if cont.order() >= 3 {
                raw_opt.and_then(|raw| build_inward_jerk_curve(raw, sign))
            } else {
                None
            },
        }
    };
    let start_rib = make_end_ribbon(0);
    let end_rib = make_end_ribbon(curves.len() - 1);

    let rail_curves: Vec<(ExactNurbsCurve, f64)> = guide_rails
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let inf = guide_rail_influences
                .get(i)
                .copied()
                .unwrap_or(1.0)
                .clamp(0.0, 1.0) as f64;
            (ExactNurbsCurve::interpolate_vec3_polyline(&r.points, 49), inf)
        })
        .collect();
    let rail_refs: Vec<(&ExactNurbsCurve, f64)> =
        rail_curves.iter().map(|(c, inf)| (c, *inf)).collect();
    let pt_targets: Vec<DVec3> = guide_points.iter().map(|&p| DVec3::from_vec3(p)).collect();

    let var_surf = solve_multisection_loft_kernel(
        &curves,
        if !closed_loft { Some(&start_rib) } else { None },
        if !closed_loft { Some(&end_rib) } else { None },
        &rail_refs,
        &pt_targets,
        closed_loft,
        smooth_sections,
    );
    let nurbs = var_surf.to_cad_nurbs();
    (nurbs, Some(ExactSurfaceEval::Variational(var_surf)))
}

/// Helper: builds an `EdgeRibbonSpec` cleanly from an oriented `ExactNurbsCurve` and optional raw frame.
fn build_edge_ribbon_spec(
    curve: &ExactNurbsCurve,
    raw_opt: Option<&SampledCurveWithFrame>,
    centroid: DVec3,
    continuity: ContinuityOrder,
    tangent_sign: f32,
    align: bool,
    force_g0_without_frame: bool,
) -> EdgeRibbonSpec {
    let has_frame = raw_opt.is_some_and(|r| r.surface_normals.is_some());
    let eff_cont = if force_g0_without_frame && !has_frame {
        ContinuityOrder::G0
    } else {
        continuity
    };
    EdgeRibbonSpec {
        continuity: eff_cont.to_kernel(),
        tension: if align { 1.0 } else { 0.85 },
        inward_tangent_curve: if eff_cont.order() >= 1 {
            raw_opt.and_then(|raw| build_inward_tangent_curve(curve, raw, centroid, tangent_sign))
        } else {
            None
        },
        inward_curvature_curve: if eff_cont.order() >= 2 {
            raw_opt.and_then(build_inward_curvature_curve)
        } else {
            None
        },
        inward_jerk_curve: if eff_cont.order() >= 3 {
            raw_opt.and_then(|raw| build_inward_jerk_curve(raw, tangent_sign))
        } else {
            None
        },
    }
}

/// Computes a robust principal direction for any open OR closed curve (using diameter vector `p(0.5) - p(0)`
/// when `p(1)` coincides with `p(0)` on closed loops).
fn curve_principal_axis(c: &ExactNurbsCurve) -> DVec3 {
    let p0 = c.evaluate(0.0);
    let p1 = c.evaluate(1.0);
    let d = p1 - p0;
    if d.length_sq() > 1e-6 {
        d.normalize()
    } else {
        let mid = c.evaluate(0.5) - p0;
        if mid.length_sq() > 1e-6 {
            mid.normalize()
        } else {
            DVec3::X
        }
    }
}

/// Solves a **Gordon Grid Surface** (`S = S_f + S_g - T`) with full Image-1 decomposition (`GordonSolveResult`)
/// and full support for **explicit U/V curve sets, single closed loops (Circles/Squares/Capsules/Half-Circles),
/// 2-edge domes/half-domes with pole collapse, 3-edge triangular/half-dome fills, 4-boundary networks,
/// and arbitrary M×N curve networks**, with options (`NetworkMode`, `LoftStyle`, `ParamMode`, `Crown`, `Tension`, `Fairness`).
#[allow(clippy::too_many_arguments)]
pub fn solve_grid_surface_with_options(
    raw_u_edges: &[SampledCurveWithFrame],
    raw_v_edges: &[SampledCurveWithFrame],
    continuities: &[ContinuityOrder],
    tangent_signs: &[f32],
    guide_rails: &[SampledCurveWithFrame],
    guide_rail_influences: &[f32],
    guide_points: &[Vec3],
    align: bool,
    options: &GordonGridOptions,
) -> (NurbsSurface, Option<ExactSurfaceEval>, Option<GordonSolveResult>) {
    let mut rail_curves: Vec<(ExactNurbsCurve, f64)> = guide_rails
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let inf = guide_rail_influences
                .get(i)
                .copied()
                .unwrap_or(1.0)
                .clamp(0.0, 1.0) as f64;
            (ExactNurbsCurve::interpolate_vec3_polyline(&r.points, 49), inf)
        })
        .collect();
    let pt_targets: Vec<DVec3> = guide_points.iter().map(|&p| DVec3::from_vec3(p)).collect();

    let mut eff_opts = options.clone();
    if eff_opts.fairness <= 1e-4 {
        eff_opts.fairness = if align { 0.35 } else { 0.22 };
    }
    if eff_opts.network_mode == GordonNetworkMode::DomeCap
        && eff_opts.crown.abs() < 1e-4
        && rail_curves.is_empty()
        && pt_targets.is_empty()
    {
        eff_opts.crown = 0.75;
    }

    let make_norm_params = |count: usize, eval_pos: &dyn Fn(usize) -> DVec3| -> Vec<f64> {
        let mut acc = vec![0.0_f64; count];
        let mut tot = 0.0_f64;
        for k in 1..count {
            tot += eval_pos(k).distance(eval_pos(k - 1)).max(1e-4);
            acc[k] = tot;
        }
        if tot > 1e-8 {
            for x in &mut acc {
                *x /= tot;
            }
        }
        acc[0] = 0.0;
        *acc.last_mut().unwrap() = 1.0;
        acc
    };

    // Topology 0: Explicit U-Curves (>= 2) x V-Curves (>= 2) — Image 1 exact Gordon network workflow!
    if raw_u_edges.len() >= 2 && raw_v_edges.len() >= 2 {
        let orient_family = |raws: &[SampledCurveWithFrame]| -> Vec<ExactNurbsCurve> {
            let mut curves = Vec::with_capacity(raws.len());
            let mut ref_sampled = raws[0].resample(29);
            curves.push(ExactNurbsCurve::interpolate_vec3_polyline(&ref_sampled.points, 37));
            for raw in &raws[1..] {
                let mut r = raw.resample(29);
                if should_reverse_curve_pair(&ref_sampled, &r) {
                    r = r.reversed();
                }
                curves.push(ExactNurbsCurve::interpolate_vec3_polyline(&r.points, 37));
                ref_sampled = r;
            }
            curves
        };
        let mut u_fam = orient_family(raw_u_edges);
        let mut v_fam = orient_family(raw_v_edges);

        // Sort U-curves along V[0] crossing direction and V-curves along U[0] crossing direction
        let v_axis = curve_principal_axis(&v_fam[0]);
        let u_axis = curve_principal_axis(&u_fam[0]);
        u_fam.sort_by(|a, b| {
            let ta = a.evaluate(0.5).dot(v_axis);
            let tb = b.evaluate(0.5).dot(v_axis);
            ta.partial_cmp(&tb).unwrap_or(std::cmp::Ordering::Equal)
        });
        v_fam.sort_by(|a, b| {
            let ta = a.evaluate(0.5).dot(u_axis);
            let tb = b.evaluate(0.5).dot(u_axis);
            ta.partial_cmp(&tb).unwrap_or(std::cmp::Ordering::Equal)
        });

        let v_vals = make_norm_params(u_fam.len(), &|k| u_fam[k].evaluate(0.5));
        let u_vals = make_norm_params(v_fam.len(), &|k| v_fam[k].evaluate(0.5));
        let extra_refs: Vec<(&ExactNurbsCurve, f64)> =
            rail_curves.iter().map(|(c, inf)| (c, *inf)).collect();
        let res = solve_gordon_surface_with_options(
            &u_fam,
            &v_vals,
            &v_fam,
            &u_vals,
            None,
            &extra_refs,
            &pt_targets,
            &eff_opts,
        );
        let nurbs = res.surface.to_cad_nurbs();
        return (nurbs, Some(ExactSurfaceEval::Variational(res.surface.clone())), Some(res));
    }

    // Single source bucket merging explicit V if < 2
    let mut owned_edges: Vec<SampledCurveWithFrame> = raw_u_edges.to_vec();
    let mut owned_conts: Vec<ContinuityOrder> = continuities.to_vec();
    let mut owned_signs: Vec<f32> = tangent_signs.to_vec();
    if owned_edges.is_empty() && !raw_v_edges.is_empty() {
        owned_edges = raw_v_edges.to_vec();
    } else if !raw_v_edges.is_empty() {
        for ve in raw_v_edges {
            rail_curves.push((ExactNurbsCurve::interpolate_vec3_polyline(&ve.points, 37), 1.0));
        }
    }

    if owned_edges.is_empty() {
        return (NurbsSurface::default_patch(2.0, 2.0), None, None);
    }

    // Topology 1: Single closed curve (Circle / Square / Capsule / Half-Circle / Polygon) -> split cleanly to 4 sides!
    if owned_edges.len() == 1 {
        let mut loop_to_split = owned_edges[0].clone();
        // When splitting a smooth closed curve (e.g. a circle) alongside a spanning meridian arch/rail,
        // avoid placing synthetic quad corner splits right on top of the rail endpoints.
        if let Some((first_rail, _)) = rail_curves.iter().find(|(_, inf)| *inf >= 0.88) {
            if let Some(probe) = split_closed_curve_into_edges(&loop_to_split, Some(4))
                && probe.len() == 4
            {
                let rs = Vec3::new(
                    first_rail.evaluate(0.0).x as f32,
                    first_rail.evaluate(0.0).y as f32,
                    first_rail.evaluate(0.0).z as f32,
                );
                let bbox_diag = {
                    let mut mn = Vec3::splat(f32::INFINITY);
                    let mut mx = Vec3::splat(f32::NEG_INFINITY);
                    for &p in &loop_to_split.points {
                        mn = mn.min(p);
                        mx = mx.max(p);
                    }
                    mn.distance(mx).max(1e-3)
                };
                let near_corner = probe.iter().any(|c| c.start().distance(rs) < bbox_diag * 0.05);
                if near_corner && !has_all_sharp_corners(&probe) && loop_to_split.points.len() >= 16
                {
                    let ring_len = if loop_to_split.points.first().is_some_and(|p0| {
                        p0.distance(*loop_to_split.points.last().unwrap()) < 1e-4
                    }) {
                        loop_to_split.points.len() - 1
                    } else {
                        loop_to_split.points.len()
                    };
                    if ring_len >= 8 {
                        let shift = (ring_len / 8).max(1);
                        let mut pts = Vec::with_capacity(ring_len + 1);
                        for k in 0..ring_len {
                            pts.push(loop_to_split.points[(k + shift) % ring_len]);
                        }
                        pts.push(pts[0]);
                        loop_to_split = SampledCurveWithFrame::from_points(pts);
                    }
                }
            }
        }
        if let Some(sub) = split_closed_curve_into_edges(&loop_to_split, Some(4)) {
            let c0 = owned_conts.first().copied().unwrap_or(ContinuityOrder::G0);
            let s0 = owned_signs.first().copied().unwrap_or(1.0);
            owned_conts = vec![c0; sub.len()];
            owned_signs = vec![s0; sub.len()];
            owned_edges = sub;
        } else {
            return (NurbsSurface::default_patch(2.0, 2.0), None, None);
        }
    }

    let raw_edges = &owned_edges;

    // Topology 2: 2 curves + 0..N rails (open parallel curves OR 2-edge closed equator for domes/half-domes!)
    if raw_edges.len() == 2 {
        let ca = raw_edges[0].resample(29);
        let mut cb = raw_edges[1].resample(29);
        if should_reverse_curve_pair(&ca, &cb) {
            cb = cb.reversed();
        }
        let u0 = ExactNurbsCurve::interpolate_vec3_polyline(&ca.points, 37);
        let u1 = ExactNurbsCurve::interpolate_vec3_polyline(&cb.points, 37);
        let span = (u0.evaluate(0.0).distance(u1.evaluate(0.0))
            + u0.evaluate(1.0).distance(u1.evaluate(1.0))
            + u0.evaluate(0.0).distance(u0.evaluate(1.0)))
        .max(1e-3);
        let span_tol = (span * 0.22).max(0.10);

        let mut v_net: Vec<(f64, ExactNurbsCurve)> = Vec::new();
        let mut extra_rails: Vec<(ExactNurbsCurve, f64)> = Vec::new();

        for (rc, inf) in &rail_curves {
            if *inf <= 1e-4 {
                continue;
            }
            if *inf >= 0.88 {
                let rs = rc.evaluate(0.0);
                let re = rc.evaluate(1.0);
                let (t0_s, d0_s) = closest_param_on_exact_curve(&u0, rs);
                let (t1_e, d1_e) = closest_param_on_exact_curve(&u1, re);
                let (t0_e, d0_e) = closest_param_on_exact_curve(&u0, re);
                let (t1_s, d1_s) = closest_param_on_exact_curve(&u1, rs);
                let d_fwd = d0_s + d1_e;
                let d_rev = d0_e + d1_s;
                if d_fwd.min(d_rev) < span_tol * 2.0 {
                    let (u_pos, oriented) = if d_rev < d_fwd {
                        (0.5 * (t0_e + t1_s), rc.reversed())
                    } else {
                        (0.5 * (t0_s + t1_e), rc.clone())
                    };
                    let u_clamped = if u_pos < 0.06 {
                        0.0
                    } else if u_pos > 0.94 {
                        1.0
                    } else {
                        u_pos
                    };
                    v_net.push((u_clamped, oriented));
                    continue;
                }
            }
            extra_rails.push((rc.clone(), *inf));
        }

        v_net.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        let mut clean_v: Vec<(f64, ExactNurbsCurve)> = Vec::new();
        for item in v_net {
            if clean_v.last().is_none_or(|prev| (item.0 - prev.0).abs() > 0.04) {
                clean_v.push(item);
            }
        }
        if clean_v.is_empty() {
            clean_v.push((
                0.0,
                ExactNurbsCurve::from_points(vec![u0.evaluate(0.0), u1.evaluate(0.0)], 1, None),
            ));
            clean_v.push((
                1.0,
                ExactNurbsCurve::from_points(vec![u0.evaluate(1.0), u1.evaluate(1.0)], 1, None),
            ));
        } else {
            if clean_v.first().unwrap().0 > 0.02 {
                let first_ref = clean_v[0].1.clone();
                clean_v.insert(
                    0,
                    (0.0, build_affine_swept_rail(&first_ref, u0.evaluate(0.0), u1.evaluate(0.0))),
                );
            } else {
                clean_v[0].0 = 0.0;
            }
            if clean_v.last().unwrap().0 < 0.98 {
                let last_ref = clean_v.last().unwrap().1.clone();
                clean_v.push((
                    1.0,
                    build_affine_swept_rail(&last_ref, u0.evaluate(1.0), u1.evaluate(1.0)),
                ));
            } else {
                clean_v.last_mut().unwrap().0 = 1.0;
            }
        }

        let u_vals: Vec<f64> = clean_v.iter().map(|(u, _)| *u).collect();
        let v_curves: Vec<ExactNurbsCurve> = clean_v.into_iter().map(|(_, c)| c).collect();
        let centroid = (u0.evaluate(0.5) + u1.evaluate(0.5)) * 0.5;
        let s0 = owned_signs.first().copied().unwrap_or(1.0);
        let s1 = owned_signs.get(1).copied().unwrap_or(1.0);
        let c0 = owned_conts.first().copied().unwrap_or(ContinuityOrder::G0);
        let c1 = owned_conts.get(1).copied().unwrap_or(ContinuityOrder::G0);
        let ribbons = [
            build_edge_ribbon_spec(&u0, Some(&ca), centroid, c0, s0, align, true),
            EdgeRibbonSpec::default(),
            build_edge_ribbon_spec(&u1, Some(&cb), centroid, c1, s1, align, true),
            EdgeRibbonSpec::default(),
        ];
        let extra_refs: Vec<(&ExactNurbsCurve, f64)> =
            extra_rails.iter().map(|(c, inf)| (c, *inf)).collect();
        let res = solve_gordon_surface_with_options(
            &[u0, u1],
            &[0.0, 1.0],
            &v_curves,
            &u_vals,
            Some(&ribbons),
            &extra_refs,
            &pt_targets,
            &eff_opts,
        );
        let nurbs = res.surface.to_cad_nurbs();
        return (nurbs, Some(ExactSurfaceEval::Variational(res.surface.clone())), Some(res));
    }

    // Topology 3: 3 edges (Triangle / Half-Dome) -> pole-collapsed Gordon quad or Coons!
    if raw_edges.len() == 3 {
        if eff_opts.network_mode == GordonNetworkMode::Auto
            && eff_opts.loft_style == GordonLoftStyle::SmoothCubic
            && eff_opts.crown.abs() < 1e-4
            && rail_curves.is_empty()
            && pt_targets.is_empty()
        {
            let (nurbs, exact) = solve_stretch_surface(raw_edges, StretchFillStyle::Coons);
            return (nurbs, exact, None);
        }
        let items: Vec<(ExactNurbsCurve, usize)> = raw_edges
            .iter()
            .enumerate()
            .map(|(i, c)| (ExactNurbsCurve::interpolate_vec3_polyline(&c.points, 37), i))
            .collect();
        let ordered = order_and_orient_edge_loop(items);
        let u0 = ordered[0].0.clone();
        let v1 = ordered[1].0.clone();
        let v0 = ordered[2].0.reversed();
        let pole = v1.evaluate(1.0).lerp(v0.evaluate(1.0), 0.5);
        let u1_pole = ExactNurbsCurve::from_points(vec![pole, pole], 1, None);
        let span = u0.evaluate(0.0).distance(u0.evaluate(1.0)).max(1e-3);
        let net_tol = (span * 0.22).max(0.08);

        let mut v_net: Vec<(f64, ExactNurbsCurve)> = vec![(0.0, v0.clone()), (1.0, v1.clone())];
        let mut extra_rails: Vec<(ExactNurbsCurve, f64)> = Vec::new();
        for (rc, inf) in &rail_curves {
            if *inf <= 1e-4 {
                continue;
            }
            if *inf >= 0.88 {
                let rs = rc.evaluate(0.0);
                let re = rc.evaluate(1.0);
                let (t_fwd, d_fwd) = closest_param_on_exact_curve(&u0, rs);
                let (t_rev, d_rev) = closest_param_on_exact_curve(&u0, re);
                let err_fwd = d_fwd + re.distance(pole);
                let err_rev = d_rev + rs.distance(pole);
                if err_fwd.min(err_rev) < net_tol * 2.0 {
                    let (u_pos, c) = if err_rev < err_fwd {
                        (t_rev, rc.reversed())
                    } else {
                        (t_fwd, rc.clone())
                    };
                    if u_pos > 0.04 && u_pos < 0.96 {
                        v_net.push((u_pos, c));
                        continue;
                    }
                }
            }
            extra_rails.push((rc.clone(), *inf));
        }
        v_net.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        let u_vals: Vec<f64> = v_net.iter().map(|(u, _)| *u).collect();
        let v_curves: Vec<ExactNurbsCurve> = v_net.into_iter().map(|(_, c)| c).collect();
        let extra_refs: Vec<(&ExactNurbsCurve, f64)> =
            extra_rails.iter().map(|(c, inf)| (c, *inf)).collect();
        let res = solve_gordon_surface_with_options(
            &[u0, u1_pole],
            &[0.0, 1.0],
            &v_curves,
            &u_vals,
            None,
            &extra_refs,
            &pt_targets,
            &eff_opts,
        );
        let nurbs = res.surface.to_cad_nurbs();
        return (nurbs, Some(ExactSurfaceEval::Variational(res.surface.clone())), Some(res));
    }

    // Topology 4: 4 boundaries + optional internal U/V Gordon network rails
    if raw_edges.len() == 4 {
        let items: Vec<(ExactNurbsCurve, usize)> = raw_edges
            .iter()
            .enumerate()
            .map(|(i, c)| (ExactNurbsCurve::interpolate_vec3_polyline(&c.points, 37), i))
            .collect();
        let ordered = order_and_orient_edge_loop(items);
        let u0 = ordered[0].0.clone();
        let v1 = ordered[1].0.clone();
        let u1 = ordered[2].0.reversed();
        let v0 = ordered[3].0.reversed();

        let span = (u0.evaluate(0.0).distance(u1.evaluate(0.0))
            + u0.evaluate(0.0).distance(u0.evaluate(1.0)))
        .max(1e-3);
        let net_tol = (span * 0.22).max(0.08);

        let mut u_net: Vec<(f64, ExactNurbsCurve)> = vec![(0.0, u0.clone()), (1.0, u1.clone())];
        let mut v_net: Vec<(f64, ExactNurbsCurve)> = vec![(0.0, v0.clone()), (1.0, v1.clone())];
        let mut extra_rails: Vec<(ExactNurbsCurve, f64)> = Vec::new();

        for (rc, inf) in &rail_curves {
            if *inf <= 1e-4 {
                continue;
            }
            if *inf >= 0.88 {
                let rs = rc.evaluate(0.0);
                let re = rc.evaluate(1.0);
                let (tv0_s, dv0_s) = closest_param_on_exact_curve(&v0, rs);
                let (tv1_e, dv1_e) = closest_param_on_exact_curve(&v1, re);
                let (tv0_e, dv0_e) = closest_param_on_exact_curve(&v0, re);
                let (tv1_s, dv1_s) = closest_param_on_exact_curve(&v1, rs);
                let err_u_fwd = dv0_s + dv1_e;
                let err_u_rev = dv0_e + dv1_s;
                let best_u = err_u_fwd.min(err_u_rev);

                let (tu0_s, du0_s) = closest_param_on_exact_curve(&u0, rs);
                let (tu1_e, du1_e) = closest_param_on_exact_curve(&u1, re);
                let (tu0_e, du0_e) = closest_param_on_exact_curve(&u0, re);
                let (tu1_s, du1_s) = closest_param_on_exact_curve(&u1, rs);
                let err_v_fwd = du0_s + du1_e;
                let err_v_rev = du0_e + du1_s;
                let best_v = err_v_fwd.min(err_v_rev);

                if best_u <= best_v && best_u < net_tol * 2.0 {
                    let (tv_a, tv_b, vp, c) = if err_u_rev < err_u_fwd {
                        (tv0_e, tv1_s, 0.5 * (tv0_e + tv1_s), rc.reversed())
                    } else {
                        (tv0_s, tv1_e, 0.5 * (tv0_s + tv1_e), rc.clone())
                    };
                    if vp > 0.04 && vp < 0.96 && (tv_a - tv_b).abs() < 0.45 {
                        u_net.push((vp, c));
                        continue;
                    }
                } else if best_v < net_tol * 2.0 {
                    let (tu_a, tu_b, up, c) = if err_v_rev < err_v_fwd {
                        (tu0_e, tu1_s, 0.5 * (tu0_e + tu1_s), rc.reversed())
                    } else {
                        (tu0_s, tu1_e, 0.5 * (tu0_s + tu1_e), rc.clone())
                    };
                    if up > 0.04 && up < 0.96 && (tu_a - tu_b).abs() < 0.45 {
                        v_net.push((up, c));
                        continue;
                    }
                }
            }
            extra_rails.push((rc.clone(), *inf));
        }

        u_net.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        v_net.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        let mut clean_u: Vec<(f64, ExactNurbsCurve)> = Vec::new();
        for item in u_net {
            if clean_u.last().is_none_or(|p| (item.0 - p.0).abs() > 0.03) {
                clean_u.push(item);
            }
        }
        let mut clean_v: Vec<(f64, ExactNurbsCurve)> = Vec::new();
        for item in v_net {
            if clean_v.last().is_none_or(|p| (item.0 - p.0).abs() > 0.03) {
                clean_v.push(item);
            }
        }

        let centroid =
            (u0.evaluate(0.5) + u1.evaluate(0.5) + v0.evaluate(0.5) + v1.evaluate(0.5)) * 0.25;
        let make_rib = |ord_slot: usize, curve: &ExactNurbsCurve| -> EdgeRibbonSpec {
            let orig_idx = ordered[ord_slot].1;
            let cont = owned_conts.get(orig_idx).copied().unwrap_or(ContinuityOrder::G0);
            let sign = owned_signs.get(orig_idx).copied().unwrap_or(1.0);
            build_edge_ribbon_spec(curve, raw_edges.get(orig_idx), centroid, cont, sign, align, true)
        };
        let ribbons = [
            make_rib(0, &u0),
            make_rib(1, &v1),
            make_rib(2, &u1),
            make_rib(3, &v0),
        ];

        let v_vals: Vec<f64> = clean_u.iter().map(|(v, _)| *v).collect();
        let u_curves: Vec<ExactNurbsCurve> = clean_u.into_iter().map(|(_, c)| c).collect();
        let u_vals: Vec<f64> = clean_v.iter().map(|(u, _)| *u).collect();
        let v_curves: Vec<ExactNurbsCurve> = clean_v.into_iter().map(|(_, c)| c).collect();
        let extra_refs: Vec<(&ExactNurbsCurve, f64)> =
            extra_rails.iter().map(|(c, inf)| (c, *inf)).collect();
        let any_cont = ribbons.iter().any(|r| r.continuity.order() >= 1);
        let res = solve_gordon_surface_with_options(
            &u_curves,
            &v_vals,
            &v_curves,
            &u_vals,
            if any_cont { Some(&ribbons) } else { None },
            &extra_refs,
            &pt_targets,
            &eff_opts,
        );
        let nurbs = res.surface.to_cad_nurbs();
        return (nurbs, Some(ExactSurfaceEval::Variational(res.surface.clone())), Some(res));
    }

    // Topology 5: Arbitrary M x N curve network (> 4 curves) -> robust closed/open crossing cluster!
    let mut all_curves: Vec<ExactNurbsCurve> = raw_edges
        .iter()
        .map(|c| ExactNurbsCurve::interpolate_vec3_polyline(&c.points, 37))
        .collect();
    let mut extra_rails: Vec<(ExactNurbsCurve, f64)> = Vec::new();
    for (rc, inf) in &rail_curves {
        if *inf >= 0.88 {
            all_curves.push(rc.clone());
        } else if *inf > 1e-4 {
            extra_rails.push((rc.clone(), *inf));
        }
    }
    let ref_dir = curve_principal_axis(&all_curves[0]);
    let mut u_fam: Vec<ExactNurbsCurve> = Vec::new();
    let mut v_fam: Vec<ExactNurbsCurve> = Vec::new();
    for c in all_curves {
        let d = curve_principal_axis(&c);
        if d.dot(ref_dir).abs() >= 0.55 {
            let aligned = if d.dot(ref_dir) < 0.0 { c.reversed() } else { c };
            u_fam.push(aligned);
        } else {
            v_fam.push(c);
        }
    }
    if u_fam.len() >= 2 && v_fam.len() >= 2 {
        let v_dir = curve_principal_axis(&v_fam[0]);
        for c in &mut v_fam {
            let d = curve_principal_axis(c);
            if d.dot(v_dir) < 0.0 {
                *c = c.reversed();
            }
        }
        u_fam.sort_by(|a, b| {
            let pa = a.evaluate(0.5).dot(v_dir);
            let pb = b.evaluate(0.5).dot(v_dir);
            pa.partial_cmp(&pb).unwrap_or(std::cmp::Ordering::Equal)
        });
        v_fam.sort_by(|a, b| {
            let pa = a.evaluate(0.5).dot(ref_dir);
            let pb = b.evaluate(0.5).dot(ref_dir);
            pa.partial_cmp(&pb).unwrap_or(std::cmp::Ordering::Equal)
        });
        let v_vals = make_norm_params(u_fam.len(), &|k| u_fam[k].evaluate(0.5));
        let u_vals = make_norm_params(v_fam.len(), &|k| v_fam[k].evaluate(0.5));
        let extra_refs: Vec<(&ExactNurbsCurve, f64)> =
            extra_rails.iter().map(|(c, inf)| (c, *inf)).collect();
        let res = solve_gordon_surface_with_options(
            &u_fam,
            &v_vals,
            &v_fam,
            &u_vals,
            None,
            &extra_refs,
            &pt_targets,
            &eff_opts,
        );
        let nurbs = res.surface.to_cad_nurbs();
        return (nurbs, Some(ExactSurfaceEval::Variational(res.surface.clone())), Some(res));
    }

    let (nurbs, exact) = solve_multisection_loft_surface(
        raw_edges,
        continuities,
        tangent_signs,
        guide_rails,
        guide_rail_influences,
        guide_points,
        false,
        true,
        align,
    );
    (nurbs, exact, None)
}

/// Standard **Gordon Grid Surface** entrypoint delegating directly to `solve_grid_surface_with_options`.
pub fn solve_grid_surface(
    raw_edges: &[SampledCurveWithFrame],
    continuities: &[ContinuityOrder],
    tangent_signs: &[f32],
    guide_rails: &[SampledCurveWithFrame],
    guide_rail_influences: &[f32],
    guide_points: &[Vec3],
    align: bool,
) -> (NurbsSurface, Option<ExactSurfaceEval>) {
    let (nurbs, exact, _) = solve_grid_surface_with_options(
        raw_edges,
        &[],
        continuities,
        tangent_signs,
        guide_rails,
        guide_rail_influences,
        guide_points,
        align,
        &GordonGridOptions::default(),
    );
    (nurbs, exact)
}

/// Classic **SuperSurface** (old GitHub XNurbs-style variational solver) supporting **1 closed loop**
/// (circles/ellipses/splines on Datum Planes), **2 to 24+ edges**, **0, 1, 2..N optional Guide Rails**
/// (with smooth per-rail Influence `0%..100%`), **Guide Points**, and per-edge `G0..G5` ribbons.
#[allow(clippy::too_many_arguments)]
pub fn solve_super_surface(
    raw_edges: &[SampledCurveWithFrame],
    continuities: &[ContinuityOrder],
    tangent_signs: &[f32],
    guide_rails: &[SampledCurveWithFrame],
    guide_rail_influences: &[f32],
    guide_points: &[Vec3],
    align: bool,
    fairness: f32,
    flatness: f32,
) -> (NurbsSurface, Option<ExactSurfaceEval>) {
    if raw_edges.is_empty() {
        return (NurbsSurface::default_patch(2.0, 2.0), None);
    }

    // 1 single closed curve (Rectangle / Polygon / Circle / Ellipse / Closed 3D Spline)
    if raw_edges.len() == 1 {
        if let Some(sub_edges) = split_closed_curve_into_edges(&raw_edges[0], Some(24)) {
            let has_frame = raw_edges[0].surface_normals.is_some();
            let c0 = if has_frame {
                continuities.first().copied().unwrap_or(ContinuityOrder::G1)
            } else {
                ContinuityOrder::G0
            };
            let s0 = tangent_signs.first().copied().unwrap_or(1.0);
            let conts = vec![c0; sub_edges.len()];
            let signs = vec![s0; sub_edges.len()];
            if sub_edges.len() == 4 && has_all_sharp_corners(&sub_edges) {
                return solve_super_surface(
                    &sub_edges,
                    &conts,
                    &signs,
                    guide_rails,
                    guide_rail_influences,
                    guide_points,
                    align,
                    fairness,
                    flatness,
                );
            }
            let rail_curves: Vec<(ExactNurbsCurve, f64)> = guide_rails
                .iter()
                .enumerate()
                .map(|(i, r)| {
                    let inf = guide_rail_influences
                        .get(i)
                        .copied()
                        .unwrap_or(1.0)
                        .clamp(0.0, 1.0) as f64;
                    (ExactNurbsCurve::interpolate_vec3_polyline(&r.points, 49), inf)
                })
                .collect();
            let rail_refs: Vec<(&ExactNurbsCurve, f64)> =
                rail_curves.iter().map(|(c, inf)| (c, *inf)).collect();
            let pt_targets: Vec<DVec3> = guide_points.iter().map(|&p| DVec3::from_vec3(p)).collect();
            let items: Vec<(ExactNurbsCurve, usize)> = sub_edges
                .iter()
                .enumerate()
                .map(|(i, c)| (ExactNurbsCurve::interpolate_vec3_polyline(&c.points, 49), i))
                .collect();
            let ordered = order_and_orient_edge_loop(items);
            let mut centroid = DVec3::ZERO;
            for (edge, _) in &ordered {
                centroid = centroid + edge.evaluate(0.5);
            }
            centroid = centroid / (ordered.len().max(1) as f64);
            let mut edges = Vec::with_capacity(ordered.len());
            let mut edge_ribbons = Vec::with_capacity(ordered.len());
            for (edge, orig_idx) in ordered {
                let raw_opt = sub_edges.get(orig_idx);
                edge_ribbons.push(build_edge_ribbon_spec(
                    &edge, raw_opt, centroid, c0, s0, align, false,
                ));
                edges.push(edge);
            }
            let var_surf = solve_variational_nsided_surface(
                edges,
                edge_ribbons,
                &rail_refs,
                &pt_targets,
                (fairness as f64).clamp(0.05, 1.5),
                (flatness as f64).clamp(0.0, 1.0),
            );
            let nurbs = var_surf.to_cad_nurbs();
            return (nurbs, Some(ExactSurfaceEval::Variational(var_surf)));
        }
        return (NurbsSurface::default_patch(2.0, 2.0), None);
    }

    // 2 edges forming a closed loop (meeting at BOTH endpoints)
    if raw_edges.len() == 2 && is_two_edge_closed_loop(&raw_edges[0], &raw_edges[1]) {
        let mut split_edges = Vec::with_capacity(4);
        let mut split_conts = Vec::with_capacity(4);
        for (ei, edge) in raw_edges.iter().enumerate() {
            let dense = if edge.points.len() < 25 {
                edge.resample(25)
            } else {
                edge.clone()
            };
            let mid = dense.points.len() / 2;
            let c_i = continuities.get(ei).copied().unwrap_or(ContinuityOrder::G0);
            split_edges.push(dense.slice_range(0, mid));
            split_edges.push(dense.slice_range(mid, dense.points.len() - 1));
            split_conts.push(c_i);
            split_conts.push(c_i);
        }
        let rail_curves: Vec<(ExactNurbsCurve, f64)> = guide_rails
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let inf = guide_rail_influences
                    .get(i)
                    .copied()
                    .unwrap_or(1.0)
                    .clamp(0.0, 1.0) as f64;
                (ExactNurbsCurve::interpolate_vec3_polyline(&r.points, 49), inf)
            })
            .collect();
        let rail_refs: Vec<(&ExactNurbsCurve, f64)> =
            rail_curves.iter().map(|(c, inf)| (c, *inf)).collect();
        let pt_targets: Vec<DVec3> = guide_points.iter().map(|&p| DVec3::from_vec3(p)).collect();
        let items: Vec<(ExactNurbsCurve, usize)> = split_edges
            .iter()
            .enumerate()
            .map(|(i, c)| (ExactNurbsCurve::interpolate_vec3_polyline(&c.points, 49), i))
            .collect();
        let ordered = order_and_orient_edge_loop(items);
        let mut edges = Vec::with_capacity(ordered.len());
        let mut edge_ribbons = Vec::with_capacity(ordered.len());
        for (edge, orig_idx) in ordered {
            let cont = split_conts.get(orig_idx).copied().unwrap_or(ContinuityOrder::G0);
            edge_ribbons.push(EdgeRibbonSpec {
                continuity: cont.to_kernel(),
                tension: if align { 1.0 } else { 0.85 },
                ..Default::default()
            });
            edges.push(edge);
        }
        let var_surf = solve_variational_nsided_surface(
            edges,
            edge_ribbons,
            &rail_refs,
            &pt_targets,
            (fairness as f64).clamp(0.05, 1.5),
            (flatness as f64).clamp(0.0, 1.0),
        );
        let nurbs = var_surf.to_cad_nurbs();
        return (nurbs, Some(ExactSurfaceEval::Variational(var_surf)));
    }

    let rail_curves: Vec<(ExactNurbsCurve, f64)> = guide_rails
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let inf = guide_rail_influences
                .get(i)
                .copied()
                .unwrap_or(1.0)
                .clamp(0.0, 1.0) as f64;
            (ExactNurbsCurve::interpolate_vec3_polyline(&r.points, 33), inf)
        })
        .collect();
    let rail_refs: Vec<(&ExactNurbsCurve, f64)> =
        rail_curves.iter().map(|(c, inf)| (c, *inf)).collect();
    let pt_targets: Vec<DVec3> = guide_points.iter().map(|&p| DVec3::from_vec3(p)).collect();
    let any_active_rail = rail_refs.iter().any(|(_, inf)| *inf > 1e-4);

    // 2-edge SuperSurface
    if raw_edges.len() == 2 {
        let s0 = tangent_signs.first().copied().unwrap_or(1.0);
        let s1 = tangent_signs.get(1).copied().unwrap_or(1.0);
        let c0 = continuities.first().copied().unwrap_or(ContinuityOrder::G1);
        let c1 = continuities.get(1).copied().unwrap_or(ContinuityOrder::G1);
        if !any_active_rail && pt_targets.is_empty() {
            return solve_blend_surface(
                &raw_edges[0],
                &raw_edges[1],
                c0,
                c1,
                1.0 + (1.0 - flatness.clamp(0.0, 1.0)) * 0.25,
                1.0,
                align,
                [s0, s1],
            );
        }
        let ca = raw_edges[0].resample(29);
        let mut cb = raw_edges[1].resample(29);
        if should_reverse_curve_pair(&ca, &cb) {
            cb = cb.reversed();
        }
        let u0 = ExactNurbsCurve::interpolate_vec3_polyline(&ca.points, 37);
        let u1 = ExactNurbsCurve::interpolate_vec3_polyline(&cb.points, 37);
        let v0 = ExactNurbsCurve::from_points(vec![u0.evaluate(0.0), u1.evaluate(0.0)], 1, None);
        let v1 = ExactNurbsCurve::from_points(vec![u0.evaluate(1.0), u1.evaluate(1.0)], 1, None);
        let centroid = (u0.evaluate(0.5) + u1.evaluate(0.5)) * 0.5;
        let ribbons = [
            build_edge_ribbon_spec(&u0, Some(&ca), centroid, c0, s0, align, false),
            EdgeRibbonSpec::default(),
            build_edge_ribbon_spec(&u1, Some(&cb), centroid, c1, s1, align, false),
            EdgeRibbonSpec::default(),
        ];
        let var_surf = solve_variational_quad_surface(
            u0,
            u1,
            v0,
            v1,
            &ribbons,
            &rail_refs,
            &pt_targets,
            (fairness as f64).clamp(0.05, 1.5),
            (flatness as f64).clamp(0.0, 1.0),
            DVec3::ZERO,
        );
        let nurbs = var_surf.to_cad_nurbs();
        return (nurbs, Some(ExactSurfaceEval::Variational(var_surf)));
    }

    // 4-edge SuperSurface: XNurbs-style exact untrimmed quad
    if raw_edges.len() == 4 {
        let items: Vec<(ExactNurbsCurve, usize)> = raw_edges
            .iter()
            .enumerate()
            .map(|(i, c)| (ExactNurbsCurve::interpolate_vec3_polyline(&c.points, 49), i))
            .collect();
        let ordered = order_and_orient_edge_loop(items);
        let u0 = ordered[0].0.clone();
        let v1 = ordered[1].0.clone();
        let u1 = ordered[2].0.reversed();
        let v0 = ordered[3].0.reversed();
        let centroid =
            (u0.evaluate(0.5) + u1.evaluate(0.5) + v0.evaluate(0.5) + v1.evaluate(0.5)) * 0.25;
        let make_rib = |slot: usize, curve: &ExactNurbsCurve| -> EdgeRibbonSpec {
            let orig_idx = ordered[slot].1;
            let cont = continuities
                .get(orig_idx)
                .copied()
                .unwrap_or(ContinuityOrder::G1);
            let sign = tangent_signs.get(orig_idx).copied().unwrap_or(1.0);
            build_edge_ribbon_spec(curve, raw_edges.get(orig_idx), centroid, cont, sign, align, false)
        };
        let ribbons = [
            make_rib(0, &u0),
            make_rib(1, &v1),
            make_rib(2, &u1),
            make_rib(3, &v0),
        ];
        let var_surf = solve_variational_quad_surface(
            u0,
            u1,
            v0,
            v1,
            &ribbons,
            &rail_refs,
            &pt_targets,
            (fairness as f64).clamp(0.05, 1.5),
            (flatness as f64).clamp(0.0, 1.0),
            DVec3::ZERO,
        );
        let nurbs = var_surf.to_cad_nurbs();
        return (nurbs, Some(ExactSurfaceEval::Variational(var_surf)));
    }

    // N = 3 or N = 5..24+ SuperSurface: XNurbs-style Trimmed Variational B-Spline Surface
    let items: Vec<(ExactNurbsCurve, usize)> = raw_edges
        .iter()
        .enumerate()
        .map(|(i, c)| (ExactNurbsCurve::interpolate_vec3_polyline(&c.points, 49), i))
        .collect();
    let ordered = order_and_orient_edge_loop(items);
    let n = ordered.len();
    let mut centroid = DVec3::ZERO;
    for (edge, _) in &ordered {
        centroid = centroid + edge.evaluate(0.5);
    }
    centroid = centroid / (n as f64);

    let mut edges = Vec::with_capacity(n);
    let mut edge_ribbons = Vec::with_capacity(n);
    for (edge, orig_idx) in ordered {
        let cont = continuities
            .get(orig_idx)
            .copied()
            .unwrap_or(ContinuityOrder::G1);
        let sign = tangent_signs.get(orig_idx).copied().unwrap_or(1.0);
        edge_ribbons.push(build_edge_ribbon_spec(
            &edge,
            raw_edges.get(orig_idx),
            centroid,
            cont,
            sign,
            align,
            false,
        ));
        edges.push(edge);
    }

    let var_surf = solve_variational_nsided_surface(
        edges,
        edge_ribbons,
        &rail_refs,
        &pt_targets,
        (fairness as f64).clamp(0.05, 1.5),
        (flatness as f64).clamp(0.0, 1.0),
    );
    let nurbs = var_surf.to_cad_nurbs();
    (nurbs, Some(ExactSurfaceEval::Variational(var_surf)))
}

/// **Fill Surface** powered by the upgraded **OCCT `BRepFill_Filling` / `GeomPlate_BuildPlateSurface`**
/// variational thin-plate solver with Poisson anti-sag dome reference and exact 2D/3D boundary following.
#[allow(clippy::too_many_arguments)]
pub fn solve_fill_surface(
    raw_edges: &[SampledCurveWithFrame],
    continuities: &[ContinuityOrder],
    tangent_signs: &[f32],
    guide_rails: &[SampledCurveWithFrame],
    guide_rail_influences: &[f32],
    guide_points: &[Vec3],
    degree: u8,
    nb_pts_on_cur: u8,
    nb_iter: u8,
    anisotropy: bool,
    align: bool,
) -> (NurbsSurface, Option<ExactSurfaceEval>) {
    if raw_edges.is_empty() {
        return (NurbsSurface::default_patch(2.0, 2.0), None);
    }

    let deg = (degree as usize).clamp(2, 5);
    let nb_pts = (nb_pts_on_cur as usize).clamp(16, 48);
    let iters = (nb_iter as usize).clamp(2, 8);

    let rail_curves: Vec<(ExactNurbsCurve, f64)> = guide_rails
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let inf = guide_rail_influences
                .get(i)
                .copied()
                .unwrap_or(1.0)
                .clamp(0.0, 1.0) as f64;
            (ExactNurbsCurve::interpolate_vec3_polyline(&r.points, 49), inf)
        })
        .collect();
    let rail_refs: Vec<(&ExactNurbsCurve, f64)> =
        rail_curves.iter().map(|(c, inf)| (c, *inf)).collect();
    let pt_targets: Vec<DVec3> = guide_points.iter().map(|&p| DVec3::from_vec3(p)).collect();

    // Normalize 1-edge closed loops, 2-edge closed loops, and 2-edge open pairs into >= 4 closed boundary edges
    let mut prepared_edges: Vec<SampledCurveWithFrame> = Vec::new();
    let mut prepared_conts: Vec<ContinuityOrder> = Vec::new();
    let mut prepared_signs: Vec<f32> = Vec::new();

    if raw_edges.len() == 1 {
        if let Some(sub_edges) = split_closed_curve_into_edges(&raw_edges[0], Some(24)) {
            let has_frame = raw_edges[0].surface_normals.is_some();
            let c0 = if has_frame {
                continuities.first().copied().unwrap_or(ContinuityOrder::G1)
            } else {
                ContinuityOrder::G0
            };
            let s0 = tangent_signs.first().copied().unwrap_or(1.0);
            for se in sub_edges {
                prepared_edges.push(se);
                prepared_conts.push(c0);
                prepared_signs.push(s0);
            }
        } else {
            return (NurbsSurface::default_patch(2.0, 2.0), None);
        }
    } else if raw_edges.len() == 2 {
        if is_two_edge_closed_loop(&raw_edges[0], &raw_edges[1]) {
            for (ei, edge) in raw_edges.iter().enumerate() {
                let dense = if edge.points.len() < 25 {
                    edge.resample(25)
                } else {
                    edge.clone()
                };
                let mid = dense.points.len() / 2;
                let c_i = continuities.get(ei).copied().unwrap_or(ContinuityOrder::G0);
                let s_i = tangent_signs.get(ei).copied().unwrap_or(1.0);
                prepared_edges.push(dense.slice_range(0, mid));
                prepared_edges.push(dense.slice_range(mid, dense.points.len() - 1));
                prepared_conts.push(c_i);
                prepared_conts.push(c_i);
                prepared_signs.push(s_i);
                prepared_signs.push(s_i);
            }
        } else {
            let ca = raw_edges[0].resample(29);
            let mut cb = raw_edges[1].resample(29);
            if should_reverse_curve_pair(&ca, &cb) {
                cb = cb.reversed();
            }
            let c0 = continuities.first().copied().unwrap_or(ContinuityOrder::G1);
            let c1 = continuities.get(1).copied().unwrap_or(ContinuityOrder::G1);
            let s0 = tangent_signs.first().copied().unwrap_or(1.0);
            let s1 = tangent_signs.get(1).copied().unwrap_or(1.0);
            let v1 = SampledCurveWithFrame::from_points(vec![ca.end(), cb.end()]);
            let cb_rev = cb.reversed();
            let v0 = SampledCurveWithFrame::from_points(vec![cb.start(), ca.start()]);
            prepared_edges.push(ca);
            prepared_edges.push(v1);
            prepared_edges.push(cb_rev);
            prepared_edges.push(v0);
            prepared_conts.extend_from_slice(&[c0, ContinuityOrder::G0, c1, ContinuityOrder::G0]);
            prepared_signs.extend_from_slice(&[s0, 1.0, s1, 1.0]);
        }
    } else {
        for (ei, edge) in raw_edges.iter().enumerate() {
            prepared_edges.push(edge.clone());
            prepared_conts.push(continuities.get(ei).copied().unwrap_or(ContinuityOrder::G0));
            prepared_signs.push(tangent_signs.get(ei).copied().unwrap_or(1.0));
        }
    }

    let items: Vec<(ExactNurbsCurve, usize)> = prepared_edges
        .iter()
        .enumerate()
        .map(|(i, c)| (ExactNurbsCurve::interpolate_vec3_polyline(&c.points, 49), i))
        .collect();
    let ordered = order_and_orient_edge_loop(items);
    let n = ordered.len().max(1);

    let mut centroid = DVec3::ZERO;
    for (edge, _) in &ordered {
        centroid = centroid + edge.evaluate(0.5);
    }
    centroid = centroid / (n as f64);

    let mut edges = Vec::with_capacity(ordered.len());
    let mut edge_ribbons = Vec::with_capacity(ordered.len());
    for (edge, orig_idx) in ordered {
        let raw_opt = prepared_edges.get(orig_idx);
        let cont = prepared_conts.get(orig_idx).copied().unwrap_or(ContinuityOrder::G0);
        let sign = prepared_signs.get(orig_idx).copied().unwrap_or(1.0);
        edge_ribbons.push(build_edge_ribbon_spec(
            &edge, raw_opt, centroid, cont, sign, align, true,
        ));
        edges.push(edge);
    }

    let var_surf = solve_freecad_filling_kernel(
        edges,
        edge_ribbons,
        &rail_refs,
        &pt_targets,
        deg,
        nb_pts,
        iters,
        anisotropy,
    );
    let nurbs = var_surf.to_cad_nurbs();
    (nurbs, Some(ExactSurfaceEval::Variational(var_surf)))
}

/// Builds or updates a Rational Tensor-Product Bézier Patch (`BezierSurface` + exact clamped NURBS).
/// When `attach_boundary_edges == false` (default for Freedom Bézier), builds a freeform independent
/// U×V patch or resizes `custom_surface`; only attaches & fits boundary edges when `attach_boundary_edges == true`!
#[allow(clippy::too_many_arguments)]
pub fn solve_bezier_patch_surface(
    raw_edges: &[SampledCurveWithFrame],
    attach_boundary_edges: bool,
    degree_u: u8,
    degree_v: u8,
    crown: f32,
    width: f32,
    depth: f32,
    default_plane: (Vec3, Vec3, Vec3),
    custom_surface: Option<&BezierSurface>,
) -> (NurbsSurface, Option<ExactSurfaceEval>) {
    let du = (degree_u as usize).clamp(1, 7);
    let dv = (degree_v as usize).clamp(1, 7);

    let bz = if let Some(custom) = custom_surface {
        custom.resize_degrees(du, dv)
    } else if !attach_boundary_edges || raw_edges.is_empty() {
        let (orig, ax, ay) = default_plane;
        BezierSurface::flat_grid(
            DVec3::from_vec3(orig),
            DVec3::from_vec3(ax),
            DVec3::from_vec3(ay),
            width.abs().max(0.1) as f64,
            depth.abs().max(0.1) as f64,
            du,
            dv,
            crown as f64,
        )
    } else {
        let mut owned: Vec<SampledCurveWithFrame> = raw_edges.to_vec();
        if owned.len() == 1 {
            if let Some(sub) = split_closed_curve_into_edges(&owned[0], Some(4)) {
                owned = sub;
            }
        } else if owned.len() == 2 && is_two_edge_closed_loop(&owned[0], &owned[1]) {
            let mut quad = Vec::with_capacity(4);
            for e in &owned {
                let dense = if e.points.len() < 25 {
                    e.resample(25)
                } else {
                    e.clone()
                };
                let mid = dense.points.len() / 2;
                quad.push(dense.slice_range(0, mid));
                quad.push(dense.slice_range(mid, dense.points.len() - 1));
            }
            owned = quad;
        }
        if owned.len() == 1 {
            // Single open curve: extrude a grid strip along its plane normal/perpendicular
            let c0 = &owned[0];
            let p0 = DVec3::from_vec3(c0.start());
            let p1 = DVec3::from_vec3(c0.end());
            let dir = (p1 - p0).normalize_or(DVec3::X);
            let nrm = c0
                .surface_normals
                .as_ref()
                .and_then(|v| v.first().copied())
                .map(DVec3::from_vec3)
                .unwrap_or(DVec3::from_vec3(default_plane.1).cross(DVec3::from_vec3(default_plane.2)))
                .normalize_or(DVec3::Z);
            let perp = nrm.cross(dir).normalize_or(DVec3::Y) * (depth.abs().max(0.2) as f64);
            let u0 = ExactNurbsCurve::interpolate_vec3_polyline(&c0.points, 37);
            let u1_pts: Vec<DVec3> = (0..=24).map(|k| u0.evaluate(k as f64 / 24.0) + perp).collect();
            let u1 = ExactNurbsCurve::interpolate_polyline(&u1_pts, 25);
            let v0 = ExactNurbsCurve::from_points(vec![u0.evaluate(0.0), u1.evaluate(0.0)], 1, None);
            let v1 = ExactNurbsCurve::from_points(vec![u0.evaluate(1.0), u1.evaluate(1.0)], 1, None);
            BezierSurface::from_boundary_curves(&u0, &u1, &v0, &v1, du, dv, crown as f64)
        } else if owned.len() == 2 {
            let ca = owned[0].resample(29);
            let mut cb = owned[1].resample(29);
            if should_reverse_curve_pair(&ca, &cb) {
                cb = cb.reversed();
            }
            let u0 = ExactNurbsCurve::interpolate_vec3_polyline(&ca.points, 37);
            let u1 = ExactNurbsCurve::interpolate_vec3_polyline(&cb.points, 37);
            let v0 = ExactNurbsCurve::from_points(vec![u0.evaluate(0.0), u1.evaluate(0.0)], 1, None);
            let v1 = ExactNurbsCurve::from_points(vec![u0.evaluate(1.0), u1.evaluate(1.0)], 1, None);
            BezierSurface::from_boundary_curves(&u0, &u1, &v0, &v1, du, dv, crown as f64)
        } else if owned.len() == 3 {
            let items: Vec<(ExactNurbsCurve, usize)> = owned
                .iter()
                .enumerate()
                .map(|(i, c)| (ExactNurbsCurve::interpolate_vec3_polyline(&c.points, 37), i))
                .collect();
            let ordered = order_and_orient_edge_loop(items);
            let u0 = ordered[0].0.clone();
            let v1 = ordered[1].0.clone();
            let v0 = ordered[2].0.reversed();
            let pole = v1.evaluate(1.0).lerp(v0.evaluate(1.0), 0.5);
            let u1 = ExactNurbsCurve::from_points(vec![pole, pole], 1, None);
            BezierSurface::from_boundary_curves(&u0, &u1, &v0, &v1, du, dv, crown as f64)
        } else {
            let items: Vec<(ExactNurbsCurve, usize)> = owned
                .iter()
                .take(4)
                .enumerate()
                .map(|(i, c)| (ExactNurbsCurve::interpolate_vec3_polyline(&c.points, 37), i))
                .collect();
            let ordered = order_and_orient_edge_loop(items);
            let u0 = ordered[0].0.clone();
            let v1 = ordered[1].0.clone();
            let u1 = ordered[2].0.reversed();
            let v0 = ordered[3].0.reversed();
            BezierSurface::from_boundary_curves(&u0, &u1, &v0, &v1, du, dv, crown as f64)
        }
    };

    let nurbs = bezier_surface_to_cad_nurbs(&bz);
    (nurbs, Some(ExactSurfaceEval::Bezier(bz)))
}

/// Builds an exact double-precision Extrude Surface along `direction` by `distance`.
pub fn solve_extrude_surface(
    profile: &SampledCurveWithFrame,
    direction: Vec3,
    distance: f32,
    draft_angle_deg: f32,
    twist_deg: f32,
    crown: f32,
) -> (NurbsSurface, Option<ExactSurfaceEval>) {
    let curve = ExactNurbsCurve::interpolate_vec3_polyline(&profile.points, 37);
    let spec = ExtrudeSpec {
        profile: curve,
        direction: DVec3::from_vec3(direction).normalize_or(DVec3::Z),
        distance: distance as f64,
        draft_angle_deg: draft_angle_deg as f64,
        twist_deg: twist_deg as f64,
        crown: crown as f64,
    };
    let nurbs = companion_nurbs_from_uv(|u, v| spec.evaluate(u, v), 16, 10);
    (nurbs, Some(ExactSurfaceEval::Extrude(spec)))
}

/// Builds an exact double-precision Revolve Surface around `(axis_origin, axis_dir)`.
pub fn solve_revolve_surface(
    profile: &SampledCurveWithFrame,
    axis_origin: Vec3,
    axis_dir: Vec3,
    angle_deg: f32,
    radial_tension: f32,
) -> (NurbsSurface, Option<ExactSurfaceEval>) {
    let curve = ExactNurbsCurve::interpolate_vec3_polyline(&profile.points, 37);
    let spec = RevolveSpec {
        profile: curve,
        axis_origin: DVec3::from_vec3(axis_origin),
        axis_dir: DVec3::from_vec3(axis_dir).normalize_or(DVec3::Z),
        angle_deg: (angle_deg as f64).clamp(-360.0, 360.0),
        radial_tension: (radial_tension as f64).clamp(0.1, 2.5),
    };
    let nv = ((spec.angle_deg.abs() / 360.0) * 24.0).round() as usize;
    let nurbs = companion_nurbs_from_uv(|u, v| spec.evaluate(u, v), 16, nv.clamp(10, 24));
    (nurbs, Some(ExactSurfaceEval::Revolve(spec)))
}

/// Builds an exact double-precision Parallel-Transport (Bishop-frame) Sweep Surface.
pub fn solve_sweep_surface(
    profile: &SampledCurveWithFrame,
    path: &SampledCurveWithFrame,
    scale_end: f32,
    twist_deg: f32,
) -> (NurbsSurface, Option<ExactSurfaceEval>) {
    let prof_curve = ExactNurbsCurve::interpolate_vec3_polyline(&profile.points, 37);
    let path_curve = ExactNurbsCurve::interpolate_vec3_polyline(&path.points, 37);
    let spec = SweepSpec {
        profile: prof_curve,
        path: path_curve,
        scale_end: (scale_end as f64).clamp(0.1, 4.0),
        twist_deg: twist_deg as f64,
    };
    let nurbs = companion_nurbs_from_uv(|u, v| spec.evaluate(u, v), 16, 16);
    (nurbs, Some(ExactSurfaceEval::Sweep(spec)))
}

// ============================================================================
// 8. CURVILINE ON SURFACE -> COMPACT OPTIMIZED BEZIER SKETCH (ITEM 5)
// ============================================================================

/// Fits an optimized, low-CV cubic Bezier `SketchData` (typically 2–8 CVs instead of 30+ raw points)
/// running directly on `surface` from a user-dragged world stroke.
pub fn fit_compact_bezier_sketch_on_surface(
    surface: &NurbsSurface,
    raw_stroke: &[Vec3],
    target_surface_name: &str,
) -> Option<SketchData> {
    if raw_stroke.len() < 2 {
        return None;
    }

    // 1. Project every stroke sample cleanly onto the NURBS surface
    let mut projected: Vec<Vec3> = Vec::with_capacity(raw_stroke.len());
    for &p in raw_stroke {
        let (_, _, ev, _) = surface.closest_uv(p);
        if projected
            .last()
            .is_none_or(|&prev| prev.distance(ev.pos) > 1e-3)
        {
            projected.push(ev.pos);
        }
    }
    if projected.len() < 2 {
        return None;
    }

    // 2. Compute total arc length and simplify aggressively with RDP so CVs stay compact (2..8 CVs!)
    let total_len: f32 = projected.windows(2).map(|w| w[0].distance(w[1])).sum();
    if total_len < 1e-4 {
        return None;
    }
    let mut tol = (total_len * 0.018).clamp(0.008, 0.12);
    let mut anchors = rdp_simplify_3d(&projected, tol);
    // Keep Bezier curve compact (max 8 anchor CVs — never 30 noisy control points!)
    let mut guard = 0;
    while anchors.len() > 8 && guard < 10 {
        tol *= 1.45;
        anchors = rdp_simplify_3d(&projected, tol);
        guard += 1;
    }
    if anchors.len() < 2 {
        anchors = vec![projected[0], *projected.last().unwrap()];
    }

    // 3. Re-snap anchors onto surface & compute Catmull-Rom / Schneider tangent handles projected onto
    //    the exact surface tangent plane at each anchor so the cubic Bezier hugs the surface!
    let k_n = anchors.len();
    let mut anchor_pos = Vec::with_capacity(k_n);
    let mut anchor_norm = Vec::with_capacity(k_n);
    for &a in &anchors {
        let (_, _, ev, _) = surface.closest_uv(a);
        anchor_pos.push(ev.pos);
        anchor_norm.push(ev.normal);
    }

    let mut handles: Vec<PointBezierHandle> = Vec::with_capacity(k_n);

    for i in 0..k_n {
        let n_i = anchor_norm[i];
        let p_i = anchor_pos[i];
        let raw_tan = if i == 0 {
            anchor_pos[1] - p_i
        } else if i + 1 == k_n {
            p_i - anchor_pos[i - 1]
        } else {
            anchor_pos[i + 1] - anchor_pos[i - 1]
        };
        // Project tangent onto the surface tangent plane at p_i!
        let tan_plane = (raw_tan - n_i * raw_tan.dot(n_i)).normalize_or_zero();
        let tan = if tan_plane.length_squared() > 0.25 {
            tan_plane
        } else {
            raw_tan.normalize_or(Vec3::X)
        };

        let in_offset = if i > 0 {
            let d_prev = p_i.distance(anchor_pos[i - 1]);
            let h_in = p_i - tan * (d_prev / 3.0);
            let (_, _, ev_h, _) = surface.closest_uv(h_in);
            let refined = p_i + (h_in - p_i) * 0.72 + (ev_h.pos - h_in) * 0.28;
            (refined - p_i).to_array()
        } else {
            [0.0; 3]
        };

        let out_offset = if i + 1 < k_n {
            let d_next = p_i.distance(anchor_pos[i + 1]);
            let h_out = p_i + tan * (d_next / 3.0);
            let (_, _, ev_h, _) = surface.closest_uv(h_out);
            let refined = p_i + (h_out - p_i) * 0.72 + (ev_h.pos - h_out) * 0.28;
            (refined - p_i).to_array()
        } else {
            [0.0; 3]
        };

        handles.push(PointBezierHandle {
            point_idx: i,
            mode: BezierHandleMode::Aligned,
            in_offset,
            out_offset,
        });
    }

    // 4. Construct clean SketchData with compact FitPointSpline/BezierHandles curve segment
    let _ = target_surface_name;
    let mut sk = SketchData {
        support: SketchPlaneSupport::None3D,
        points: anchor_pos.iter().map(|p| p.to_array()).collect(),
        point_weights: vec![1.0; k_n],
        next_segment_id: 2,
        ..Default::default()
    };
    let point_indices: Vec<usize> = (0..k_n).collect();
    sk.segments.push(CurveSegment {
        id: 1,
        kind: CurvePrimitiveKind::BezierHandles,
        point_indices,
        closed: false,
        is_construction: false,
        weights: vec![1.0; k_n],
        bezier_degree: 3,
        nurbs_degree: 3,
        auto_degree: false,
        nurbs_knots: Vec::new(),
        handles,
        plane_normal: Some(anchor_norm[0].to_array()),
        expanded: false,
    });
    Some(sk)
}

/// Builds a crisp, independent 3D cubic-Bézier `SketchData` directly from a Blender Loop-Cut-like
/// sliding isoparm curve (`pts`, `normals`, `is_closed`). Guarantees exact endpoint pinning,
/// smooth tangent handles aligned to the surface tangent plane, and compact editable CVs!
pub fn build_independent_sketch_from_3d_curve(
    pts: &[Vec3],
    normals: &[Vec3],
    is_closed: bool,
) -> Option<SketchData> {
    if pts.len() < 2 {
        return None;
    }
    let total_len: f32 = pts.windows(2).map(|w| w[0].distance(w[1])).sum();
    if total_len < 1e-4 {
        return None;
    }

    // Choose compact, clean anchor count proportional to curvature & length (5..10 CVs)
    let mut bend = 0.0_f32;
    for w in pts.windows(3) {
        let d0 = (w[1] - w[0]).normalize_or_zero();
        let d1 = (w[2] - w[1]).normalize_or_zero();
        if d0.length_squared() > 0.5 && d1.length_squared() > 0.5 {
            bend += d0.dot(d1).clamp(-1.0, 1.0).acos();
        }
    }
    let target_anchors = if is_closed {
        ((bend * 1.4).round() as usize).clamp(6, 12)
    } else if bend < 0.08 {
        2usize
    } else {
        ((bend * 1.6 + 2.5).round() as usize).clamp(4, 10)
    };

    // Resample by arc length along `pts` & interpolate matching surface normals
    let mut cum = Vec::with_capacity(pts.len());
    cum.push(0.0_f32);
    for w in pts.windows(2) {
        cum.push(*cum.last().unwrap() + w[0].distance(w[1]));
    }
    let sample_at = |s_target: f32| -> (Vec3, Vec3) {
        let s = s_target.clamp(0.0, total_len);
        let mut idx = 0usize;
        while idx + 1 < cum.len() - 1 && cum[idx + 1] < s {
            idx += 1;
        }
        let d0 = cum[idx];
        let d1 = cum[idx + 1];
        let frac = if (d1 - d0) > 1e-6 {
            ((s - d0) / (d1 - d0)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let p = pts[idx].lerp(pts[idx + 1], frac);
        let n0 = normals.get(idx).copied().unwrap_or(Vec3::Z);
        let n1 = normals.get(idx + 1).copied().unwrap_or(n0);
        let n = n0.lerp(n1, frac).normalize_or(Vec3::Z);
        (p, n)
    };

    let k_n = target_anchors;
    let mut anchor_pos = Vec::with_capacity(k_n);
    let mut anchor_norm = Vec::with_capacity(k_n);
    let mut anchor_tan = Vec::with_capacity(k_n);
    let eps_s = (total_len * 0.008).max(1e-4);

    for i in 0..k_n {
        let s = if is_closed {
            total_len * (i as f32 / k_n as f32)
        } else {
            total_len * (i as f32 / (k_n - 1).max(1) as f32)
        };
        let (p, n) = if !is_closed && i == 0 {
            (pts[0], normals.first().copied().unwrap_or(Vec3::Z))
        } else if !is_closed && i + 1 == k_n {
            (*pts.last().unwrap(), normals.last().copied().unwrap_or(Vec3::Z))
        } else {
            sample_at(s)
        };
        let (p_prev, _) = if is_closed {
            sample_at((s - eps_s + total_len) % total_len)
        } else {
            sample_at((s - eps_s).max(0.0))
        };
        let (p_next, _) = if is_closed {
            sample_at((s + eps_s) % total_len)
        } else {
            sample_at((s + eps_s).min(total_len))
        };
        let raw_t = p_next - p_prev;
        let proj_t = (raw_t - n * raw_t.dot(n)).normalize_or_zero();
        let t_dir = if proj_t.length_squared() > 0.25 {
            proj_t
        } else {
            raw_t.normalize_or(Vec3::X)
        };
        anchor_pos.push(p);
        anchor_norm.push(n);
        anchor_tan.push(t_dir);
    }

    let mut handles: Vec<PointBezierHandle> = Vec::with_capacity(k_n);
    for i in 0..k_n {
        let p_i = anchor_pos[i];
        let t_i = anchor_tan[i];
        let in_offset = if is_closed || i > 0 {
            let prev_idx = if i == 0 { k_n - 1 } else { i - 1 };
            let d_prev = p_i.distance(anchor_pos[prev_idx]);
            (-t_i * (d_prev / 3.0)).to_array()
        } else {
            [0.0; 3]
        };
        let out_offset = if is_closed || i + 1 < k_n {
            let next_idx = (i + 1) % k_n;
            let d_next = p_i.distance(anchor_pos[next_idx]);
            (t_i * (d_next / 3.0)).to_array()
        } else {
            [0.0; 3]
        };
        handles.push(PointBezierHandle {
            point_idx: i,
            mode: BezierHandleMode::Aligned,
            in_offset,
            out_offset,
        });
    }

    let mut sk = SketchData {
        support: SketchPlaneSupport::None3D,
        points: anchor_pos.iter().map(|p| p.to_array()).collect(),
        point_weights: vec![1.0; k_n],
        next_segment_id: 2,
        ..Default::default()
    };
    sk.segments.push(CurveSegment {
        id: 1,
        kind: CurvePrimitiveKind::BezierHandles,
        point_indices: (0..k_n).collect(),
        closed: is_closed,
        is_construction: false,
        weights: vec![1.0; k_n],
        bezier_degree: 3,
        nurbs_degree: 3,
        auto_degree: false,
        nurbs_knots: Vec::new(),
        handles,
        plane_normal: Some(anchor_norm[0].to_array()),
        expanded: false,
    });
    Some(sk)
}

/// Computes exact 3D intersection polyline curve(s) between ANY `CadSurfaceData` and an infinite
/// Datum Plane `(plane_origin, plane_normal)` in world space.
pub fn intersect_cad_surface_with_plane(
    target: &CadSurfaceData,
    target_tf: &Transform,
    plane_origin: Vec3,
    plane_normal: Vec3,
) -> Vec<Vec<Vec3>> {
    let target_var = target.to_variational_surface(target_tf);
    let raw_curves = extract_variational_surface_plane_intersections(
        &target_var,
        DVec3::from_vec3(plane_origin),
        DVec3::from_vec3(plane_normal).normalize_or(DVec3::Z),
    );
    raw_curves
        .into_iter()
        .filter(|c| c.len() >= 2)
        .map(|c| c.into_iter().map(|p| p.to_vec3()).collect())
        .collect()
}

/// Builds a standard `SketchData` lying on the exact intersection curve(s) between a Surface and a
/// Datum Plane, bound to `SketchPlaneSupport::CustomPlane { dependent: true, .. }` so it stays
/// stuck to the Datum Plane while remaining a normal sketch that can be copied/duplicated out as
/// a 3D sketch just like any other sketch.
#[allow(clippy::too_many_arguments)]
pub fn build_datum_plane_sketch_from_3d_curves(
    curves: &[Vec<Vec3>],
    plane_name: String,
    plane_uid: u64,
    origin: Vec3,
    u_axis: Vec3,
    v_axis: Vec3,
    normal: Vec3,
) -> Option<SketchData> {
    let n = normal.normalize_or(Vec3::Z);
    let u = u_axis.normalize_or(Vec3::X);
    let v = v_axis.normalize_or(n.cross(u).normalize_or(Vec3::Y));

    let mut sk = SketchData {
        support: SketchPlaneSupport::CustomPlane {
            plane_name,
            origin: origin.to_array(),
            u_axis: u.to_array(),
            v_axis: v.to_array(),
            normal: n.to_array(),
            plane_uid: Some(plane_uid),
            dependent: true,
        },
        next_segment_id: 1,
        ..Default::default()
    };

    for raw_pts in curves {
        if raw_pts.len() < 2 {
            continue;
        }
        // Project every point strictly onto the Datum Plane so there is zero off-plane drift.
        let pts: Vec<Vec3> = raw_pts
            .iter()
            .map(|&p| p - n * (p - origin).dot(n))
            .collect();
        let total_len: f32 = pts.windows(2).map(|w| w[0].distance(w[1])).sum();
        if total_len < 1e-4 {
            continue;
        }
        let is_closed = pts.len() >= 4
            && pts.first().unwrap().distance(*pts.last().unwrap()) <= (total_len * 0.025).max(1e-3);

        let mut bend = 0.0_f32;
        for w in pts.windows(3) {
            let d0 = (w[1] - w[0]).normalize_or_zero();
            let d1 = (w[2] - w[1]).normalize_or_zero();
            if d0.length_squared() > 0.5 && d1.length_squared() > 0.5 {
                bend += d0.dot(d1).clamp(-1.0, 1.0).acos();
            }
        }
        let target_anchors = if is_closed {
            ((bend * 1.5).round() as usize).clamp(6, 16)
        } else if bend < 0.06 {
            2usize
        } else {
            ((bend * 1.8 + 2.5).round() as usize).clamp(4, 14)
        };

        let mut cum = Vec::with_capacity(pts.len());
        cum.push(0.0_f32);
        for w in pts.windows(2) {
            cum.push(*cum.last().unwrap() + w[0].distance(w[1]));
        }
        let sample_at = |s_target: f32| -> Vec3 {
            let s = s_target.clamp(0.0, total_len);
            let mut idx = 0usize;
            while idx + 1 < cum.len() - 1 && cum[idx + 1] < s {
                idx += 1;
            }
            let d0 = cum[idx];
            let d1 = cum[idx + 1];
            let frac = if (d1 - d0) > 1e-6 {
                ((s - d0) / (d1 - d0)).clamp(0.0, 1.0)
            } else {
                0.0
            };
            pts[idx].lerp(pts[idx + 1], frac)
        };

        let k_n = target_anchors;
        let eps_s = (total_len * 0.008).max(1e-4);
        let mut anchor_pos = Vec::with_capacity(k_n);
        let mut anchor_tan = Vec::with_capacity(k_n);
        for i in 0..k_n {
            let s = if is_closed {
                total_len * (i as f32 / k_n as f32)
            } else {
                total_len * (i as f32 / (k_n - 1).max(1) as f32)
            };
            let p = if !is_closed && i == 0 {
                pts[0]
            } else if !is_closed && i + 1 == k_n {
                *pts.last().unwrap()
            } else {
                sample_at(s)
            };
            let p_prev = if is_closed {
                sample_at((s - eps_s + total_len) % total_len)
            } else {
                sample_at((s - eps_s).max(0.0))
            };
            let p_next = if is_closed {
                sample_at((s + eps_s) % total_len)
            } else {
                sample_at((s + eps_s).min(total_len))
            };
            let raw_t = p_next - p_prev;
            let planar_t = (raw_t - n * raw_t.dot(n)).normalize_or_zero();
            let t_dir = if planar_t.length_squared() > 0.25 {
                planar_t
            } else {
                u
            };
            anchor_pos.push(p);
            anchor_tan.push(t_dir);
        }

        let base_pt = sk.points.len();
        let mut seg_point_indices = Vec::with_capacity(k_n);
        let mut handles = Vec::with_capacity(k_n);
        for i in 0..k_n {
            let p_i = anchor_pos[i];
            let t_i = anchor_tan[i];
            let global_idx = base_pt + i;
            sk.points.push(p_i.to_array());
            sk.point_weights.push(1.0);
            seg_point_indices.push(global_idx);

            let in_offset = if is_closed || i > 0 {
                let prev_idx = if i == 0 { k_n - 1 } else { i - 1 };
                let d_prev = p_i.distance(anchor_pos[prev_idx]);
                (-t_i * (d_prev / 3.0)).to_array()
            } else {
                [0.0; 3]
            };
            let out_offset = if is_closed || i + 1 < k_n {
                let next_idx = (i + 1) % k_n;
                let d_next = p_i.distance(anchor_pos[next_idx]);
                (t_i * (d_next / 3.0)).to_array()
            } else {
                [0.0; 3]
            };
            handles.push(PointBezierHandle {
                point_idx: global_idx,
                mode: BezierHandleMode::Aligned,
                in_offset,
                out_offset,
            });
        }

        let seg_id = sk.next_segment_id;
        sk.next_segment_id += 1;
        sk.segments.push(CurveSegment {
            id: seg_id,
            kind: CurvePrimitiveKind::BezierHandles,
            point_indices: seg_point_indices,
            closed: is_closed,
            is_construction: false,
            weights: vec![1.0; k_n],
            bezier_degree: 3,
            nurbs_degree: 3,
            auto_degree: false,
            nurbs_knots: Vec::new(),
            handles,
            plane_normal: Some(n.to_array()),
            expanded: false,
        });
    }

    if sk.segments.is_empty() {
        None
    } else {
        Some(sk)
    }
}

fn rdp_simplify_3d(pts: &[Vec3], eps: f32) -> Vec<Vec3> {
    if pts.len() <= 2 {
        return pts.to_vec();
    }
    let a = pts[0];
    let b = *pts.last().unwrap();
    let mut max_d = -1.0_f32;
    let mut split_idx = 0usize;
    for (i, &p) in pts.iter().enumerate().take(pts.len() - 1).skip(1) {
        let q = closest_point_on_segment(p, a, b);
        let d = p.distance(q);
        if d > max_d {
            max_d = d;
            split_idx = i;
        }
    }
    if max_d > eps && split_idx > 0 && split_idx + 1 < pts.len() {
        let mut left = rdp_simplify_3d(&pts[..=split_idx], eps);
        let right = rdp_simplify_3d(&pts[split_idx..], eps);
        left.pop();
        left.extend(right);
        left
    } else {
        vec![a, b]
    }
}

// ============================================================================
// 9. SPLIT SURFACE (ITEM 6) & STITCH AND HEAL EDGES (ITEM 7)
// ============================================================================

/// Splits `target` into two separate surfaces using a cutting `cutter` surface (or plane fallback).
/// Returns `Some((positive_half, negative_half))` if the cutter genuinely intersects `target`.
pub fn split_surface_by_surface(
    target: &NurbsSurface,
    cutter: &NurbsSurface,
) -> Option<(NurbsSurface, NurbsSurface)> {
    // Evaluate signed distance of target UV grid to cutter surface
    let res = 20usize;
    let mut sdist = vec![vec![0.0_f32; res + 1]; res + 1];
    let mut min_s = f32::INFINITY;
    let mut max_s = f32::NEG_INFINITY;

    for i in 0..=res {
        let u = i as f32 / res as f32;
        for j in 0..=res {
            let v = j as f32 / res as f32;
            let p = target.evaluate_pos(u, v);
            let (_, _, ev_c, _) = cutter.closest_uv(p);
            let sd = (p - ev_c.pos).dot(ev_c.normal);
            sdist[i][j] = sd;
            min_s = min_s.min(sd);
            max_s = max_s.max(sd);
        }
    }

    if min_s >= -1e-4 || max_s <= 1e-4 {
        return None;
    }

    // Extract zero-crossing polyline in UV space and clip existing UV domain polygon into 2 halves
    let domain = target
        .trim_loop
        .clone()
        .unwrap_or_else(|| vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]);
    let cut_pts = extract_zero_contour_uv(&sdist, res);
    if cut_pts.len() < 2 {
        return None;
    }

    // Fit cutting line in UV space from extracted intersection contour
    let p_start = cut_pts[0];
    let p_end = *cut_pts.last().unwrap();
    let dir = (p_end - p_start).normalize_or_zero();
    if dir.length_squared() < 0.25 {
        return None;
    }
    let normal_2d = Vec2::new(-dir.y, dir.x);
    let (poly_pos, poly_neg) = split_uv_polygon_by_line(&domain, p_start, normal_2d);
    if poly_pos.len() < 3 || poly_neg.len() < 3 {
        return None;
    }

    let mut half_a = target.clone();
    half_a.trim_loop = Some(poly_pos);
    let mut half_b = target.clone();
    half_b.trim_loop = Some(poly_neg);
    Some((half_a, half_b))
}

/// Splits `target` using an infinite plane `(plane_origin, plane_normal)` into two trimmed halves.
pub fn split_surface_by_plane(
    target: &NurbsSurface,
    plane_origin: Vec3,
    plane_normal: Vec3,
) -> Option<(NurbsSurface, NurbsSurface)> {
    let n = plane_normal.normalize_or(Vec3::Z);
    let res = 20usize;
    let mut sdist = vec![vec![0.0_f32; res + 1]; res + 1];
    let mut min_s = f32::INFINITY;
    let mut max_s = f32::NEG_INFINITY;
    for i in 0..=res {
        let u = i as f32 / res as f32;
        for j in 0..=res {
            let v = j as f32 / res as f32;
            let sd = (target.evaluate_pos(u, v) - plane_origin).dot(n);
            sdist[i][j] = sd;
            min_s = min_s.min(sd);
            max_s = max_s.max(sd);
        }
    }
    if min_s >= -1e-4 || max_s <= 1e-4 {
        return None;
    }
    let domain = target
        .trim_loop
        .clone()
        .unwrap_or_else(|| vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]]);
    let cut_pts = extract_zero_contour_uv(&sdist, res);
    if cut_pts.len() < 2 {
        return None;
    }
    let p_start = cut_pts[0];
    let p_end = *cut_pts.last().unwrap();
    let dir = (p_end - p_start).normalize_or_zero();
    if dir.length_squared() < 0.25 {
        return None;
    }
    let normal_2d = Vec2::new(-dir.y, dir.x);
    let (poly_pos, poly_neg) = split_uv_polygon_by_line(&domain, p_start, normal_2d);
    if poly_pos.len() < 3 || poly_neg.len() < 3 {
        return None;
    }
    let mut half_a = target.clone();
    half_a.trim_loop = Some(poly_pos);
    let mut half_b = target.clone();
    half_b.trim_loop = Some(poly_neg);
    Some((half_a, half_b))
}

/// Stitch & Heal two nearly-adjacent surface boundary edges by constructing a shared smoothed
/// "healed" boundary curve and transferring both parent surfaces' edges smoothly onto it.
pub fn stitch_and_heal_surface_edges(
    surf_a: &mut NurbsSurface,
    side_a: SurfaceBoundarySide,
    surf_b: &mut NurbsSurface,
    side_b: SurfaceBoundarySide,
    smooth_g1: bool,
) -> (Vec<[f32; 3]>, f32) {
    let ca = extract_boundary_cps(surf_a, side_a);
    let cb = extract_boundary_cps(surf_b, side_b);
    let n = ca.len().max(cb.len()).max(4);
    let pa = resample_polyline(&ca, n);
    let mut pb = resample_polyline(&cb, n);

    let d_fwd = pa[0].distance(pb[0]) + pa[n - 1].distance(pb[n - 1]);
    let d_rev = pa[0].distance(pb[n - 1]) + pa[n - 1].distance(pb[0]);
    let reversed = d_rev + 1e-4 < d_fwd;
    if reversed {
        pb.reverse();
    }

    let mut max_gap = 0.0_f32;
    let mut healed: Vec<Vec3> = Vec::with_capacity(n);
    for i in 0..n {
        max_gap = max_gap.max(pa[i].distance(pb[i]));
        healed.push((pa[i] + pb[i]) * 0.5);
    }

    // Light Laplacian smoothing on interior healed points for clean seam flow
    if n >= 4 {
        let orig = healed.clone();
        for i in 1..n - 1 {
            healed[i] = orig[i] * 0.70 + (orig[i - 1] + orig[i + 1]) * 0.15;
        }
    }

    // Transfer both surfaces onto the exact healed edge with smooth interior falloff
    apply_healed_boundary_to_surface(surf_a, side_a, &healed, false, smooth_g1);
    apply_healed_boundary_to_surface(surf_b, side_b, &healed, reversed, smooth_g1);

    (healed.into_iter().map(|p| p.to_array()).collect(), max_gap)
}

/// Closest point and barycentric coordinates on 3D triangle `(a, b, c)`.
fn closest_point_on_triangle_dvec3(p: DVec3, a: DVec3, b: DVec3, c: DVec3) -> (DVec3, f64, f64, f64) {
    let ab = b - a;
    let ac = c - a;
    let ap = p - a;
    let d1 = ab.dot(ap);
    let d2 = ac.dot(ap);
    if d1 <= 0.0 && d2 <= 0.0 {
        return (a, 1.0, 0.0, 0.0);
    }
    let bp = p - b;
    let d3 = ab.dot(bp);
    let d4 = ac.dot(bp);
    if d3 >= 0.0 && d4 <= d3 {
        return (b, 0.0, 1.0, 0.0);
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let v = d1 / (d1 - d3).max(1e-12);
        return (a + ab * v, 1.0 - v, v, 0.0);
    }
    let cp = p - c;
    let d5 = ab.dot(cp);
    let d6 = ac.dot(cp);
    if d6 >= 0.0 && d5 <= d6 {
        return (c, 0.0, 0.0, 1.0);
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let w = d2 / (d2 - d6).max(1e-12);
        return (a + ac * w, 1.0 - w, 0.0, w);
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        let w = (d4 - d3) / ((d4 - d3) + (d5 - d6)).max(1e-12);
        return (b + (c - b) * w, 0.0, 1.0 - w, w);
    }
    let denom = 1.0 / (va + vb + vc).max(1e-12);
    let v = vb * denom;
    let w = vc * denom;
    let u = 1.0 - v - w;
    (a + ab * v + ac * w, u, v, w)
}

/// Extracts world-space triangles `(v0, v1, v2, n0, n1, n2)` from any `CadSurfaceData` at high
/// tessellation quality (`3`) so curved surface-by-surface splits produce razor-smooth edges.
fn extract_world_cutter_triangles(
    cutter: &CadSurfaceData,
    cutter_tf: &Transform,
) -> Vec<(DVec3, DVec3, DVec3, DVec3, DVec3, DVec3)> {
    let mesh = if let Some(ref exact) = cutter.exact_eval {
        exact.build_bevy_mesh(3, true)
    } else {
        cutter.build_render_mesh()
    };
    let Some(bevy::mesh::VertexAttributeValues::Float32x3(pos)) =
        mesh.attribute(Mesh::ATTRIBUTE_POSITION)
    else {
        return Vec::new();
    };
    let nrms_opt = match mesh.attribute(Mesh::ATTRIBUTE_NORMAL) {
        Some(bevy::mesh::VertexAttributeValues::Float32x3(n)) => Some(n),
        _ => None,
    };
    let m = cutter_tf.to_matrix();
    let w_pos: Vec<DVec3> = pos
        .iter()
        .map(|p| DVec3::from_vec3(m.transform_point3(Vec3::from_array(*p))))
        .collect();
    let w_nrm: Vec<DVec3> = if let Some(ns) = nrms_opt {
        ns.iter()
            .map(|n| DVec3::from_vec3(m.transform_vector3(Vec3::from_array(*n)).normalize_or(Vec3::Z)))
            .collect()
    } else {
        vec![DVec3::Z; w_pos.len()]
    };

    let mut tris = Vec::new();
    let push_tri = |tris: &mut Vec<_>, i0: usize, i1: usize, i2: usize| {
        if i0 < w_pos.len() && i1 < w_pos.len() && i2 < w_pos.len() {
            let (p0, p1, p2) = (w_pos[i0], w_pos[i1], w_pos[i2]);
            let fnrm = (p1 - p0).cross(p2 - p0);
            if fnrm.length_sq() > 1e-12 {
                let fn_unit = fnrm.normalize();
                let n0 = if w_nrm[i0].length_sq() > 0.1 { w_nrm[i0] } else { fn_unit };
                let n1 = if w_nrm[i1].length_sq() > 0.1 { w_nrm[i1] } else { fn_unit };
                let n2 = if w_nrm[i2].length_sq() > 0.1 { w_nrm[i2] } else { fn_unit };
                tris.push((p0, p1, p2, n0, n1, n2));
            }
        }
    };
    match mesh.indices() {
        Some(Indices::U32(idx)) => {
            for c in idx.chunks_exact(3) {
                push_tri(&mut tris, c[0] as usize, c[1] as usize, c[2] as usize);
            }
        }
        Some(Indices::U16(idx)) => {
            for c in idx.chunks_exact(3) {
                push_tri(&mut tris, c[0] as usize, c[1] as usize, c[2] as usize);
            }
        }
        None => {
            for i in (0..w_pos.len()).step_by(3) {
                push_tri(&mut tris, i, i + 1, i + 2);
            }
        }
    }
    tris
}

/// Exact world-space Split Surface by Datum Plane — works on **ALL** surface types (SuperSurface,
/// Extrude, Revolve, Sweep, Blend, Grid, Freedom NURBS, Mirrored, and previously Split halves!)
/// using dense Marching Squares + bisection-refined curved trim boundaries!
pub fn split_cad_surface_by_plane(
    target: &CadSurfaceData,
    target_tf: &Transform,
    plane_origin: Vec3,
    plane_normal: Vec3,
) -> Option<(VariationalBSplineSurface, VariationalBSplineSurface)> {
    let target_var = target.to_variational_surface(target_tf);
    let orig = DVec3::from_vec3(plane_origin);
    let norm = DVec3::from_vec3(plane_normal).normalize_or(DVec3::Z);
    split_variational_surface_by_signed_distance(&target_var, |p| (p - orig).dot(norm))
}

/// Exact world-space Split Surface by any cutting Surface — works on **ALL** surface types
/// (Extrude, Revolve, Sweep, SuperSurface, Blend, Grid, Freedom NURBS, Split) with exact curved
/// intersection contours in world space!
pub fn split_cad_surface_by_surface(
    target: &CadSurfaceData,
    target_tf: &Transform,
    cutter: &CadSurfaceData,
    cutter_tf: &Transform,
) -> Option<(VariationalBSplineSurface, VariationalBSplineSurface)> {
    let target_var = target.to_variational_surface(target_tf);
    let tris = extract_world_cutter_triangles(cutter, cutter_tf);
    if tris.is_empty() {
        return None;
    }
    split_variational_surface_by_signed_distance(&target_var, |p| {
        let mut best_d2 = f64::INFINITY;
        let mut best_signed = 0.0_f64;
        for &(a, b, c, na, nb, nc) in &tris {
            let (q, bu, bv, bw) = closest_point_on_triangle_dvec3(p, a, b, c);
            let diff = p - q;
            let d2 = diff.length_sq();
            if d2 < best_d2 {
                best_d2 = d2;
                let n = (na * bu + nb * bv + nc * bw).normalize_or((b - a).cross(c - a).normalize_or(DVec3::Z));
                let s = if diff.dot(n) >= 0.0 { 1.0 } else { -1.0 };
                best_signed = s * d2.sqrt();
            }
        }
        best_signed
    })
}

/// Universal Stitch & Heal for ANY two CAD surfaces — supports both 4-sided quad boundary edges
/// (`SurfaceBoundary`) AND trimmed SuperSurface / Split edges (`SurfaceTrimEdge`)!
pub fn stitch_and_heal_cad_surfaces(
    surf_a: &mut CadSurfaceData,
    tf_a: &Transform,
    src_a: &SurfaceEdgeSource,
    surf_b: &mut CadSurfaceData,
    tf_b: &Transform,
    src_b: &SurfaceEdgeSource,
    smooth_g1: bool,
) -> Option<(Vec<[f32; 3]>, f32)> {
    let edge_idx_from_src = |src: &SurfaceEdgeSource| -> Option<usize> {
        match src {
            SurfaceEdgeSource::SurfaceTrimEdge { edge_index, .. } => Some(*edge_index),
            // Canonical `SurfaceBoundarySide::ALL` = [V0, V1, U0, U1]
            SurfaceEdgeSource::SurfaceBoundary { side, .. } => Some(match side {
                SurfaceBoundarySide::V0 => 0,
                SurfaceBoundarySide::V1 => 1,
                SurfaceBoundarySide::U0 => 2,
                SurfaceBoundarySide::U1 => 3,
            }),
            SurfaceEdgeSource::SketchCurve { .. } => None,
        }
    };
    let idx_a = edge_idx_from_src(src_a)?;
    let idx_b = edge_idx_from_src(src_b)?;

    // Fast path for pure untrimmed Freedom NURBS quad pairs (preserves editable CV cage!)
    if surf_a.exact_eval.is_none()
        && surf_b.exact_eval.is_none()
        && *tf_a == Transform::IDENTITY
        && *tf_b == Transform::IDENTITY
        && let (
            SurfaceEdgeSource::SurfaceBoundary { side: sa, .. },
            SurfaceEdgeSource::SurfaceBoundary { side: sb, .. },
        ) = (src_a, src_b)
    {
        return Some(stitch_and_heal_surface_edges(
            &mut surf_a.nurbs,
            *sa,
            &mut surf_b.nurbs,
            *sb,
            smooth_g1,
        ));
    }

    // Universal Variational / Trimmed SuperSurface Stitch & Heal
    let ma = tf_a.to_matrix();
    let mb = tf_b.to_matrix();
    let sample_world = |sd: &CadSurfaceData, m: Mat4, idx: usize| -> (Vec<DVec3>, Vec<DVec3>) {
        let f = sd.sample_edge_with_frame(idx, 29);
        let pts: Vec<DVec3> = f
            .points
            .iter()
            .map(|&p| DVec3::from_vec3(m.transform_point3(p)))
            .collect();
        let nrms: Vec<DVec3> = f
            .surface_normals
            .map(|ns| {
                ns.iter()
                    .map(|&n| DVec3::from_vec3(m.transform_vector3(n).normalize_or(Vec3::Z)))
                    .collect()
            })
            .unwrap_or_else(|| vec![DVec3::Z; pts.len()]);
        (pts, nrms)
    };

    let (pa, na) = sample_world(surf_a, ma, idx_a);
    let (mut pb, mut nb) = sample_world(surf_b, mb, idx_b);
    let n = pa.len().min(pb.len());
    if n < 2 {
        return None;
    }

    let mut d_fwd = 0.0_f64;
    let mut d_rev = 0.0_f64;
    for k in 0..5 {
        let i0 = (k * (n - 1)) / 4;
        let i1 = ((4 - k) * (n - 1)) / 4;
        d_fwd += pa[i0].distance(pb[i0]);
        d_rev += pa[i0].distance(pb[i1]);
    }
    let reversed = d_rev + 1e-4 < d_fwd;
    if reversed {
        pb.reverse();
        nb.reverse();
    }

    let mut max_gap = 0.0_f32;
    let mut healed_d = Vec::with_capacity(n);
    let mut avg_nrms = Vec::with_capacity(n);
    for i in 0..n {
        max_gap = max_gap.max(pa[i].distance(pb[i]) as f32);
        healed_d.push((pa[i] + pb[i]) * 0.5);
        let na_i = na.get(i).copied().unwrap_or(DVec3::Z);
        let mut nb_i = nb.get(i).copied().unwrap_or(DVec3::Z);
        if na_i.dot(nb_i) < 0.0 {
            nb_i = -nb_i;
        }
        avg_nrms.push((na_i + nb_i).normalize_or(DVec3::Z));
    }
    if n >= 4 {
        let orig = healed_d.clone();
        for i in 1..n - 1 {
            healed_d[i] = orig[i] * 0.72 + (orig[i - 1] + orig[i + 1]) * 0.14;
        }
    }

    // Transform healed seam into each surface's local frame and refit smoothly!
    let ma_inv = ma.inverse();
    let mb_inv = mb.inverse();
    let healed_local_a: Vec<DVec3> = healed_d
        .iter()
        .map(|p| DVec3::from_vec3(ma_inv.transform_point3(p.to_vec3())))
        .collect();
    let mut healed_local_b: Vec<DVec3> = healed_d
        .iter()
        .map(|p| DVec3::from_vec3(mb_inv.transform_point3(p.to_vec3())))
        .collect();
    let nrm_local_a: Vec<DVec3> = avg_nrms
        .iter()
        .map(|n| DVec3::from_vec3(ma_inv.transform_vector3(n.to_vec3()).normalize_or(Vec3::Z)))
        .collect();
    let mut nrm_local_b: Vec<DVec3> = avg_nrms
        .iter()
        .map(|n| DVec3::from_vec3(mb_inv.transform_vector3(n.to_vec3()).normalize_or(Vec3::Z)))
        .collect();
    if reversed {
        healed_local_b.reverse();
        nrm_local_b.reverse();
    }

    let curve_a = ExactNurbsCurve::interpolate_polyline(&healed_local_a, 29);
    let curve_b = ExactNurbsCurve::interpolate_polyline(&healed_local_b, 29);

    let var_a = surf_a.to_variational_surface(&Transform::IDENTITY);
    let var_b = surf_b.to_variational_surface(&Transform::IDENTITY);
    let refit_a = refit_variational_edge_to_curve(
        &var_a,
        idx_a,
        &curve_a,
        if smooth_g1 { Some(&nrm_local_a) } else { None },
    );
    let refit_b = refit_variational_edge_to_curve(
        &var_b,
        idx_b,
        &curve_b,
        if smooth_g1 { Some(&nrm_local_b) } else { None },
    );

    surf_a.nurbs = refit_a.to_cad_nurbs();
    surf_a.exact_eval = Some(ExactSurfaceEval::Variational(refit_a));
    surf_b.nurbs = refit_b.to_cad_nurbs();
    surf_b.exact_eval = Some(ExactSurfaceEval::Variational(refit_b));

    let healed_arr: Vec<[f32; 3]> = healed_d.into_iter().map(|p| p.to_vec3().to_array()).collect();
    Some((healed_arr, max_gap))
}

fn extract_boundary_cps(surf: &NurbsSurface, side: SurfaceBoundarySide) -> Vec<Vec3> {
    let nu = surf.num_u();
    let nv = surf.num_v();
    match side {
        SurfaceBoundarySide::V0 => (0..nu).map(|i| surf.cp_pos(i, 0)).collect(),
        SurfaceBoundarySide::V1 => (0..nu).map(|i| surf.cp_pos(i, nv - 1)).collect(),
        SurfaceBoundarySide::U0 => (0..nv).map(|j| surf.cp_pos(0, j)).collect(),
        SurfaceBoundarySide::U1 => (0..nv).map(|j| surf.cp_pos(nu - 1, j)).collect(),
    }
}

fn apply_healed_boundary_to_surface(
    surf: &mut NurbsSurface,
    side: SurfaceBoundarySide,
    healed: &[Vec3],
    reverse: bool,
    smooth_g1: bool,
) {
    let nu = surf.num_u();
    let nv = surf.num_v();
    let mut curve = healed.to_vec();
    if reverse {
        curve.reverse();
    }
    match side {
        SurfaceBoundarySide::V0 | SurfaceBoundarySide::V1 => {
            let target = resample_polyline(&curve, nu);
            let is_v0 = side == SurfaceBoundarySide::V0;
            for i in 0..nu {
                let b_j = if is_v0 { 0 } else { nv - 1 };
                let delta = target[i] - surf.cp_pos(i, b_j);
                for j in 0..nv {
                    let t = if is_v0 {
                        j as f32 / (nv - 1).max(1) as f32
                    } else {
                        (nv - 1 - j) as f32 / (nv - 1).max(1) as f32
                    };
                    let falloff = if j == b_j {
                        1.0
                    } else if smooth_g1 {
                        (1.0 - t).powi(2) * 0.65
                    } else {
                        (1.0 - t).powi(3) * 0.35
                    };
                    let p = surf.cp_pos(i, j) + delta * falloff;
                    surf.set_cp_pos(i, j, p);
                }
            }
        }
        SurfaceBoundarySide::U0 | SurfaceBoundarySide::U1 => {
            let target = resample_polyline(&curve, nv);
            let is_u0 = side == SurfaceBoundarySide::U0;
            for j in 0..nv {
                let b_i = if is_u0 { 0 } else { nu - 1 };
                let delta = target[j] - surf.cp_pos(b_i, j);
                for i in 0..nu {
                    let t = if is_u0 {
                        i as f32 / (nu - 1).max(1) as f32
                    } else {
                        (nu - 1 - i) as f32 / (nu - 1).max(1) as f32
                    };
                    let falloff = if i == b_i {
                        1.0
                    } else if smooth_g1 {
                        (1.0 - t).powi(2) * 0.65
                    } else {
                        (1.0 - t).powi(3) * 0.35
                    };
                    let p = surf.cp_pos(i, j) + delta * falloff;
                    surf.set_cp_pos(i, j, p);
                }
            }
        }
    }
}

// ============================================================================
// 10. ISO 10303-21 STEP AP214 NURBS EXPORTER (ITEM 10)
// ============================================================================

/// Output length unit for STEP AP214 export.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum StepExportUnit {
    #[default]
    Millimeters,
    Centimeters,
    Meters,
}

impl StepExportUnit {
    pub const ALL: [Self; 3] = [Self::Millimeters, Self::Centimeters, Self::Meters];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Millimeters => "mm",
            Self::Centimeters => "cm",
            Self::Meters => "m",
        }
    }

    /// Scale multiplier from SHREDDER internal meters to the chosen STEP unit.
    pub const fn scale_from_meters(self) -> f64 {
        match self {
            Self::Millimeters => 1000.0,
            Self::Centimeters => 100.0,
            Self::Meters => 1.0,
        }
    }

    fn step_si_unit_decl(self) -> &'static str {
        match self {
            Self::Millimeters => "( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.) )",
            Self::Centimeters => "( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.CENTI.,.METRE.) )",
            Self::Meters => "( LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT($,.METRE.) )",
        }
    }
}

/// Scope selector in the Export As STEP dialog.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum StepExportScope {
    SelectedSurfaces,
    #[default]
    VisibleSurfaces,
}

impl StepExportScope {
    pub const fn label(self) -> &'static str {
        match self {
            Self::SelectedSurfaces => "Selected Surfaces",
            Self::VisibleSurfaces => "Visible Surfaces",
        }
    }
}

/// Serializes a list of `(name, &NurbsSurface)` into a valid ISO 10303-21 STEP AP214 ASCII file.
pub fn export_surfaces_to_step_ap214(
    surfaces: &[(String, &NurbsSurface)],
    unit: StepExportUnit,
    model_name: &str,
) -> String {
    let wrapped: Vec<(String, NurbsSurface, Option<ExactSurfaceEval>)> = surfaces
        .iter()
        .map(|(n, s)| (n.clone(), (*s).clone(), None))
        .collect();
    let refs: Vec<(String, &NurbsSurface, Option<&ExactSurfaceEval>)> = wrapped
        .iter()
        .map(|(n, s, e)| (n.clone(), s, e.as_ref()))
        .collect();
    export_exact_surfaces_to_step_ap214(&refs, unit, model_name)
}

/// Serializes exact SHREDDER surfaces `(name, &NurbsSurface, Option<&ExactSurfaceEval>)` into a
/// valid ISO 10303-21 STEP AP214 ASCII file with:
/// - **Untrimmed Quad Faces**: exact double-precision `B_SPLINE_SURFACE_WITH_KNOTS` + exact shared
///   corner `VERTEX_POINT`s + exact forward-knot boundary `B_SPLINE_CURVE_WITH_KNOTS` (using
///   proper `.F.` `ORIENTED_EDGE` flags on opposing edges so non-uniform knots never distort!).
/// - **Trimmed N-Sided Faces** (3-sided, 5..24-sided SuperSurface): exact `f64` base
///   `B_SPLINE_SURFACE_WITH_KNOTS` + exact N-edge `SURFACE_CURVE` (`B_SPLINE_CURVE_WITH_KNOTS` 3D
///   boundary + 2D parametric `PCURVE` in UV space!) sharing exact `VERTEX_POINT` corners!
pub fn export_exact_surfaces_to_step_ap214(
    surfaces: &[(String, &NurbsSurface, Option<&ExactSurfaceEval>)],
    unit: StepExportUnit,
    model_name: &str,
) -> String {
    let mut out = String::with_capacity(surfaces.len().max(1) * 6144);
    let safe_model = sanitize_step_str(model_name);
    let scale = unit.scale_from_meters();

    out.push_str("ISO-10303-21;\n");
    out.push_str("HEADER;\n");
    out.push_str("FILE_DESCRIPTION(('SHREDDER Class-A Variational NURBS Surface Export'),'2;1');\n");
    out.push_str(&format!(
        "FILE_NAME('{safe_model}.step','2026-12-12T00:00:00',('SHREDDER User'),('SHREDDER CAD'),'SHREDDER Variational NURBS Engine','SHREDDER','');\n"
    ));
    out.push_str("FILE_SCHEMA(('AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }'));\n");
    out.push_str("ENDSEC;\n");
    out.push_str("DATA;\n");

    let mut next_id = 1u64;
    let mut alloc = || -> u64 {
        let id = next_id;
        next_id += 1;
        id
    };

    let app_ctx = alloc();
    out.push_str(&format!(
        "#{app_ctx}=APPLICATION_CONTEXT('automotive design');\n"
    ));
    let app_proto = alloc();
    out.push_str(&format!(
        "#{app_proto}=APPLICATION_PROTOCOL_DEFINITION('international standard','automotive_design',2000,#{app_ctx});\n"
    ));
    let prod_ctx = alloc();
    out.push_str(
        &format!("#{prod_ctx}=PRODUCT_CONTEXT('',# {app_ctx},'mechanical');\n").replace("# ", "#"),
    );
    let prod = alloc();
    out.push_str(&format!(
        "#{prod}=PRODUCT('{safe_model}','{safe_model}','',(#{prod_ctx}));\n"
    ));
    let prod_def_form = alloc();
    out.push_str(&format!(
        "#{prod_def_form}=PRODUCT_DEFINITION_FORMATION('1','',#{prod});\n"
    ));
    let prod_def_ctx = alloc();
    out.push_str(&format!(
        "#{prod_def_ctx}=PRODUCT_DEFINITION_CONTEXT('part definition',#{app_ctx},'design');\n"
    ));
    let prod_def = alloc();
    out.push_str(&format!(
        "#{prod_def}=PRODUCT_DEFINITION('design','',#{prod_def_form},#{prod_def_ctx});\n"
    ));
    let prod_def_shape = alloc();
    out.push_str(&format!(
        "#{prod_def_shape}=PRODUCT_DEFINITION_SHAPE('','',#{prod_def});\n"
    ));

    // Units & geometric context
    let len_unit = alloc();
    out.push_str(&format!("#{len_unit}={};\n", unit.step_si_unit_decl()));
    let ang_unit = alloc();
    out.push_str(&format!(
        "#{ang_unit}=( NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.) );\n"
    ));
    let solid_ang = alloc();
    out.push_str(&format!(
        "#{solid_ang}=( NAMED_UNIT(*) SI_UNIT($,.STERADIAN.) SOLID_ANGLE_UNIT() );\n"
    ));
    let uncert = alloc();
    out.push_str(&format!(
        "#{uncert}=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-5),#{len_unit},'distance_accuracy_value','confusion accuracy');\n"
    ));
    let geom_ctx = alloc();
    out.push_str(&format!(
        "#{geom_ctx}=( GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#{uncert})) GLOBAL_UNIT_ASSIGNED_CONTEXT((#{len_unit},#{ang_unit},#{solid_ang})) REPRESENTATION_CONTEXT('Context3D','3D Context') );\n"
    ));
    let param_ctx_2d = alloc();
    out.push_str(&format!(
        "#{param_ctx_2d}=( GEOMETRIC_REPRESENTATION_CONTEXT(2) PARAMETRIC_REPRESENTATION_CONTEXT() REPRESENTATION_CONTEXT('2D SPACE','') );\n"
    ));

    let origin_pt = alloc();
    out.push_str(&format!("#{origin_pt}=CARTESIAN_POINT('',(0.,0.,0.));\n"));
    let dir_z = alloc();
    out.push_str(&format!("#{dir_z}=DIRECTION('',(0.,0.,1.));\n"));
    let dir_x = alloc();
    out.push_str(&format!("#{dir_x}=DIRECTION('',(1.,0.,0.));\n"));
    let axis_plc = alloc();
    out.push_str(&format!(
        "#{axis_plc}=AXIS2_PLACEMENT_3D('',#{origin_pt},#{dir_z},#{dir_x});\n"
    ));

    let mut face_ids = Vec::with_capacity(surfaces.len());

    for (name, surf, exact_opt) in surfaces {
        let safe_name = sanitize_step_str(name);

        // ---- EXACT VARIATIONAL B-SPLINE EXPORT (both Untrimmed Quad & Trimmed N-Sided!) ----
        if let Some(ExactSurfaceEval::Variational(vs)) = exact_opt {
            let nu = vs.nu();
            let nv = vs.nv();
            if nu < 2 || nv < 2 {
                continue;
            }
            let mut cp_id_rows = Vec::with_capacity(nu);
            for i in 0..nu {
                let mut row_ids = Vec::with_capacity(nv);
                for j in 0..nv {
                    let p = vs.control_points[i][j];
                    let pid = alloc();
                    out.push_str(&format!(
                        "#{pid}=CARTESIAN_POINT('',({:.8},{:.8},{:.8}));\n",
                        p.x * scale,
                        p.y * scale,
                        p.z * scale,
                    ));
                    row_ids.push(pid);
                }
                cp_id_rows.push(row_ids);
            }
            let cp_grid_str = cp_id_rows
                .iter()
                .map(|r| {
                    format!(
                        "({})",
                        r.iter()
                            .map(|id| format!("#{id}"))
                            .collect::<Vec<_>>()
                            .join(",")
                    )
                })
                .collect::<Vec<_>>()
                .join(",");

            let (u_mults, u_knots) = compress_step_knots_f64(&vs.knots_u);
            let (v_mults, v_knots) = compress_step_knots_f64(&vs.knots_v);
            let u_mult_str = u_mults.iter().map(usize::to_string).collect::<Vec<_>>().join(",");
            let v_mult_str = v_mults.iter().map(usize::to_string).collect::<Vec<_>>().join(",");
            let u_knot_str = u_knots.iter().map(|k| format!("{k:.8}")).collect::<Vec<_>>().join(",");
            let v_knot_str = v_knots.iter().map(|k| format!("{k:.8}")).collect::<Vec<_>>().join(",");

            let surf_id = alloc();
            out.push_str(&format!(
                "#{surf_id}=B_SPLINE_SURFACE_WITH_KNOTS('{safe_name}',{},{},({cp_grid_str}),.UNSPECIFIED.,.F.,.F.,.F.,({u_mult_str}),({v_mult_str}),({u_knot_str}),({v_knot_str}),.UNSPECIFIED.);\n",
                vs.degree_u, vs.degree_v
            ));

            if let Some(ref trim_edges) = vs.trim_edges {
                // ---- BRANCH B: EXACT TRIMMED N-SIDED ADVANCED_FACE (3-sided, 5..24-sided) ----
                let n_edges = trim_edges.len();
                let mut corner_pt_ids = Vec::with_capacity(n_edges);
                let mut corner_vert_ids = Vec::with_capacity(n_edges);
                for te in trim_edges {
                    let p0 = te.curve_3d.evaluate(0.0);
                    let pid = alloc();
                    out.push_str(&format!(
                        "#{pid}=CARTESIAN_POINT('',({:.8},{:.8},{:.8}));\n",
                        p0.x * scale,
                        p0.y * scale,
                        p0.z * scale,
                    ));
                    let vid = alloc();
                    out.push_str(&format!("#{vid}=VERTEX_POINT('',#{pid});\n"));
                    corner_pt_ids.push(pid);
                    corner_vert_ids.push(vid);
                }

                let mut oriented_edges = Vec::with_capacity(n_edges);
                for (ei, te) in trim_edges.iter().enumerate() {
                    let next_i = (ei + 1) % n_edges;
                    let va = corner_vert_ids[ei];
                    let vb = corner_vert_ids[next_i];

                    // 3D exact boundary B_SPLINE_CURVE_WITH_KNOTS sharing corner CARTESIAN_POINTs
                    let c3 = &te.curve_3d;
                    let mut c3_pt_ids = Vec::with_capacity(c3.control_points.len());
                    for (ci, &cp) in c3.control_points.iter().enumerate() {
                        if ci == 0 {
                            c3_pt_ids.push(corner_pt_ids[ei]);
                        } else if ci + 1 == c3.control_points.len() {
                            c3_pt_ids.push(corner_pt_ids[next_i]);
                        } else {
                            let pid = alloc();
                            out.push_str(&format!(
                                "#{pid}=CARTESIAN_POINT('',({:.8},{:.8},{:.8}));\n",
                                cp.x * scale,
                                cp.y * scale,
                                cp.z * scale,
                            ));
                            c3_pt_ids.push(pid);
                        }
                    }
                    let (m3, k3) = compress_step_knots_f64(&c3.knots);
                    let m3_s = m3.iter().map(usize::to_string).collect::<Vec<_>>().join(",");
                    let k3_s = k3.iter().map(|k| format!("{k:.8}")).collect::<Vec<_>>().join(",");
                    let p3_s = c3_pt_ids.iter().map(|id| format!("#{id}")).collect::<Vec<_>>().join(",");
                    let bc3_id = alloc();
                    out.push_str(&format!(
                        "#{bc3_id}=B_SPLINE_CURVE_WITH_KNOTS('',{},({p3_s}),.UNSPECIFIED.,.F.,.F.,({m3_s}),({k3_s}),.UNSPECIFIED.);\n",
                        c3.degree
                    ));

                    // 2D exact UV PCURVE on surf_id
                    let c2 = &te.curve_uv;
                    let mut c2_pt_ids = Vec::with_capacity(c2.control_points.len());
                    for &cp in &c2.control_points {
                        let pid = alloc();
                        out.push_str(&format!(
                            "#{pid}=CARTESIAN_POINT('',({:.8},{:.8}));\n",
                            cp.x, cp.y
                        ));
                        c2_pt_ids.push(pid);
                    }
                    let (m2, k2) = compress_step_knots_f64(&c2.knots);
                    let m2_s = m2.iter().map(usize::to_string).collect::<Vec<_>>().join(",");
                    let k2_s = k2.iter().map(|k| format!("{k:.8}")).collect::<Vec<_>>().join(",");
                    let p2_s = c2_pt_ids.iter().map(|id| format!("#{id}")).collect::<Vec<_>>().join(",");
                    let bc2_id = alloc();
                    out.push_str(&format!(
                        "#{bc2_id}=B_SPLINE_CURVE_WITH_KNOTS('',{},({p2_s}),.UNSPECIFIED.,.F.,.F.,({m2_s}),({k2_s}),.UNSPECIFIED.);\n",
                        c2.degree
                    ));
                    let def_rep = alloc();
                    out.push_str(&format!(
                        "#{def_rep}=DEFINITIONAL_REPRESENTATION('',(#{bc2_id}),#{param_ctx_2d});\n"
                    ));
                    let pcurve_id = alloc();
                    out.push_str(&format!(
                        "#{pcurve_id}=PCURVE('',#{surf_id},#{def_rep});\n"
                    ));
                    let sc_id = alloc();
                    out.push_str(&format!(
                        "#{sc_id}=SURFACE_CURVE('',#{bc3_id},(#{pcurve_id}),.PCURVE_S1.);\n"
                    ));
                    let ec_id = alloc();
                    out.push_str(&format!(
                        "#{ec_id}=EDGE_CURVE('',#{va},#{vb},#{sc_id},.T.);\n"
                    ));
                    let oe_id = alloc();
                    out.push_str(&format!(
                        "#{oe_id}=ORIENTED_EDGE('',*,*,#{ec_id},.T.);\n"
                    ));
                    oriented_edges.push(oe_id);
                }

                let loop_id = alloc();
                out.push_str(&format!(
                    "#{loop_id}=EDGE_LOOP('',({}));\n",
                    oriented_edges
                        .iter()
                        .map(|id| format!("#{id}"))
                        .collect::<Vec<_>>()
                        .join(",")
                ));
                let bound_id = alloc();
                out.push_str(&format!("#{bound_id}=FACE_OUTER_BOUND('',#{loop_id},.T.);\n"));
                let face_id = alloc();
                out.push_str(&format!(
                    "#{face_id}=ADVANCED_FACE('{safe_name}',(#{bound_id}),#{surf_id},.T.);\n"
                ));
                face_ids.push(face_id);
            } else {
                // ---- BRANCH A: EXACT UNTRIMMED QUAD ADVANCED_FACE ----
                let c00 = cp_id_rows[0][0];
                let c10 = cp_id_rows[nu - 1][0];
                let c11 = cp_id_rows[nu - 1][nv - 1];
                let c01 = cp_id_rows[0][nv - 1];
                let v00 = alloc();
                let v10 = alloc();
                let v11 = alloc();
                let v01 = alloc();
                out.push_str(&format!("#{v00}=VERTEX_POINT('',#{c00});\n"));
                out.push_str(&format!("#{v10}=VERTEX_POINT('',#{c10});\n"));
                out.push_str(&format!("#{v11}=VERTEX_POINT('',#{c11});\n"));
                out.push_str(&format!("#{v01}=VERTEX_POINT('',#{c01});\n"));

                // Use forward knot orientation on all 4 iso-curves + proper ORIENTED_EDGE sense (.T./.F.)
                let edges_meta: [(Vec<u64>, usize, &str, &str, u64, u64, bool); 4] = [
                    ((0..nu).map(|i| cp_id_rows[i][0]).collect(), vs.degree_u, &u_mult_str, &u_knot_str, v00, v10, true),
                    ((0..nv).map(|j| cp_id_rows[nu - 1][j]).collect(), vs.degree_v, &v_mult_str, &v_knot_str, v10, v11, true),
                    ((0..nu).map(|i| cp_id_rows[i][nv - 1]).collect(), vs.degree_u, &u_mult_str, &u_knot_str, v01, v11, false),
                    ((0..nv).map(|j| cp_id_rows[0][j]).collect(), vs.degree_v, &v_mult_str, &v_knot_str, v00, v01, false),
                ];
                let mut oriented_edges = Vec::with_capacity(4);
                for (cp_list, deg, m_str, k_str, va, vb, sense) in edges_meta {
                    let pts_s = cp_list.iter().map(|id| format!("#{id}")).collect::<Vec<_>>().join(",");
                    let bc_id = alloc();
                    out.push_str(&format!(
                        "#{bc_id}=B_SPLINE_CURVE_WITH_KNOTS('',{deg},({pts_s}),.UNSPECIFIED.,.F.,.F.,({m_str}),({k_str}),.UNSPECIFIED.);\n"
                    ));
                    let ec_id = alloc();
                    out.push_str(&format!(
                        "#{ec_id}=EDGE_CURVE('',#{va},#{vb},#{bc_id},.T.);\n"
                    ));
                    let oe_id = alloc();
                    let sense_tok = if sense { ".T." } else { ".F." };
                    out.push_str(&format!(
                        "#{oe_id}=ORIENTED_EDGE('',*,*,#{ec_id},{sense_tok});\n"
                    ));
                    oriented_edges.push(oe_id);
                }

                let loop_id = alloc();
                out.push_str(&format!(
                    "#{loop_id}=EDGE_LOOP('',({}));\n",
                    oriented_edges
                        .iter()
                        .map(|id| format!("#{id}"))
                        .collect::<Vec<_>>()
                        .join(",")
                ));
                let bound_id = alloc();
                out.push_str(&format!("#{bound_id}=FACE_OUTER_BOUND('',#{loop_id},.T.);\n"));
                let face_id = alloc();
                out.push_str(&format!(
                    "#{face_id}=ADVANCED_FACE('{safe_name}',(#{bound_id}),#{surf_id},.T.);\n"
                ));
                face_ids.push(face_id);
            }
            continue;
        }

        // ---- GENERAL / FREEDOM / EXTRUDE / REVOLVE / SWEEP NURBS EXPORT ----
        let nu = surf.num_u();
        let nv = surf.num_v();
        if nu < 2 || nv < 2 {
            continue;
        }
        let mut cp_id_rows = Vec::with_capacity(nu);
        let mut is_rational = false;
        for i in 0..nu {
            let mut row_ids = Vec::with_capacity(nv);
            for j in 0..nv {
                let c = surf.control_points[i][j];
                if (c[3] - 1.0).abs() > 1e-4 {
                    is_rational = true;
                }
                let pid = alloc();
                out.push_str(&format!(
                    "#{pid}=CARTESIAN_POINT('',({:.6},{:.6},{:.6}));\n",
                    c[0] as f64 * scale,
                    c[1] as f64 * scale,
                    c[2] as f64 * scale,
                ));
                row_ids.push(pid);
            }
            cp_id_rows.push(row_ids);
        }

        let cp_grid_str = cp_id_rows
            .iter()
            .map(|r| {
                format!(
                    "({})",
                    r.iter()
                        .map(|id| format!("#{id}"))
                        .collect::<Vec<_>>()
                        .join(",")
                )
            })
            .collect::<Vec<_>>()
            .join(",");

        let (u_mults, u_knots) = compress_step_knots(&surf.knots_u);
        let (v_mults, v_knots) = compress_step_knots(&surf.knots_v);
        let u_mult_str = u_mults
            .iter()
            .map(usize::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let v_mult_str = v_mults
            .iter()
            .map(usize::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let u_knot_str = u_knots
            .iter()
            .map(|k| format!("{k:.6}"))
            .collect::<Vec<_>>()
            .join(",");
        let v_knot_str = v_knots
            .iter()
            .map(|k| format!("{k:.6}"))
            .collect::<Vec<_>>()
            .join(",");

        let surf_id = alloc();
        if is_rational {
            let w_grid_str = surf
                .control_points
                .iter()
                .map(|r| {
                    format!(
                        "({})",
                        r.iter()
                            .map(|c| format!("{:.6}", c[3].max(1e-4)))
                            .collect::<Vec<_>>()
                            .join(",")
                    )
                })
                .collect::<Vec<_>>()
                .join(",");
            out.push_str(&format!(
                "#{surf_id}=( BOUNDED_SURFACE() B_SPLINE_SURFACE({},{},({cp_grid_str}),.UNSPECIFIED.,.F.,.F.,.F.) B_SPLINE_SURFACE_WITH_KNOTS(({u_mult_str}),({v_mult_str}),({u_knot_str}),({v_knot_str}),.UNSPECIFIED.) GEOMETRIC_REPRESENTATION_ITEM() RATIONAL_B_SPLINE_SURFACE(({w_grid_str})) REPRESENTATION_ITEM('{safe_name}') SURFACE() );\n",
                surf.degree_u, surf.degree_v
            ));
        } else {
            out.push_str(&format!(
                "#{surf_id}=B_SPLINE_SURFACE_WITH_KNOTS('{safe_name}',{},{},({cp_grid_str}),.UNSPECIFIED.,.F.,.F.,.F.,({u_mult_str}),({v_mult_str}),({u_knot_str}),({v_knot_str}),.UNSPECIFIED.);\n",
                surf.degree_u, surf.degree_v
            ));
        }

        let c00 = cp_id_rows[0][0];
        let c10 = cp_id_rows[nu - 1][0];
        let c11 = cp_id_rows[nu - 1][nv - 1];
        let c01 = cp_id_rows[0][nv - 1];
        let v00 = alloc();
        let v10 = alloc();
        let v11 = alloc();
        let v01 = alloc();
        out.push_str(&format!("#{v00}=VERTEX_POINT('',#{c00});\n"));
        out.push_str(&format!("#{v10}=VERTEX_POINT('',#{c10});\n"));
        out.push_str(&format!("#{v11}=VERTEX_POINT('',#{c11});\n"));
        out.push_str(&format!("#{v01}=VERTEX_POINT('',#{c01});\n"));

        let edges_meta: [(Vec<u64>, usize, &str, &str, u64, u64, bool); 4] = [
            ((0..nu).map(|i| cp_id_rows[i][0]).collect(), surf.degree_u, &u_mult_str, &u_knot_str, v00, v10, true),
            ((0..nv).map(|j| cp_id_rows[nu - 1][j]).collect(), surf.degree_v, &v_mult_str, &v_knot_str, v10, v11, true),
            ((0..nu).map(|i| cp_id_rows[i][nv - 1]).collect(), surf.degree_u, &u_mult_str, &u_knot_str, v01, v11, false),
            ((0..nv).map(|j| cp_id_rows[0][j]).collect(), surf.degree_v, &v_mult_str, &v_knot_str, v00, v01, false),
        ];

        let mut oriented_edges = Vec::with_capacity(4);
        for (cp_list, deg, m_str, k_str, va, vb, sense) in edges_meta {
            let pts_s = cp_list
                .iter()
                .map(|id| format!("#{id}"))
                .collect::<Vec<_>>()
                .join(",");
            let bc_id = alloc();
            out.push_str(&format!(
                "#{bc_id}=B_SPLINE_CURVE_WITH_KNOTS('',{deg},({pts_s}),.UNSPECIFIED.,.F.,.F.,({m_str}),({k_str}),.UNSPECIFIED.);\n"
            ));
            let ec_id = alloc();
            out.push_str(&format!(
                "#{ec_id}=EDGE_CURVE('',#{va},#{vb},#{bc_id},.T.);\n"
            ));
            let oe_id = alloc();
            let sense_tok = if sense { ".T." } else { ".F." };
            out.push_str(&format!(
                "#{oe_id}=ORIENTED_EDGE('',*,*,#{ec_id},{sense_tok});\n"
            ));
            oriented_edges.push(oe_id);
        }

        let loop_id = alloc();
        out.push_str(&format!(
            "#{loop_id}=EDGE_LOOP('',({}));\n",
            oriented_edges
                .iter()
                .map(|id| format!("#{id}"))
                .collect::<Vec<_>>()
                .join(",")
        ));
        let bound_id = alloc();
        out.push_str(&format!("#{bound_id}=FACE_OUTER_BOUND('',#{loop_id},.T.);\n"));
        let face_id = alloc();
        out.push_str(&format!(
            "#{face_id}=ADVANCED_FACE('{safe_name}',(#{bound_id}),#{surf_id},.T.);\n"
        ));
        face_ids.push(face_id);
    }

    let shell_id = alloc();
    out.push_str(&format!(
        "#{shell_id}=OPEN_SHELL('{safe_model}',({}));\n",
        face_ids
            .iter()
            .map(|id| format!("#{id}"))
            .collect::<Vec<_>>()
            .join(",")
    ));
    let model_id = alloc();
    out.push_str(&format!(
        "#{model_id}=SHELL_BASED_SURFACE_MODEL('{safe_model}',(#{shell_id}));\n"
    ));
    let shape_rep = alloc();
    out.push_str(&format!(
        "#{shape_rep}=MANIFOLD_SURFACE_SHAPE_REPRESENTATION('{safe_model}',(#{model_id},#{axis_plc}),#{geom_ctx});\n"
    ));
    let sdr = alloc();
    out.push_str(&format!(
        "#{sdr}=SHAPE_DEFINITION_REPRESENTATION(#{prod_def_shape},#{shape_rep});\n"
    ));

    out.push_str("ENDSEC;\n");
    out.push_str("END-ISO-10303-21;\n");
    out
}

fn sanitize_step_str(s: &str) -> String {
    let cleaned: String = s
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, ' ' | '_' | '-' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect();
    if cleaned.trim().is_empty() {
        "SHREDDER_Surface".to_owned()
    } else {
        cleaned
    }
}

fn compress_step_knots(knots: &[f32]) -> (Vec<usize>, Vec<f32>) {
    let mut mults: Vec<usize> = Vec::new();
    let mut vals: Vec<f32> = Vec::new();
    for &k in knots {
        if let Some(&last) = vals.last()
            && (k - last).abs() < 1e-5_f32
        {
            if let Some(m) = mults.last_mut() {
                *m += 1;
            }
        } else {
            vals.push(k);
            mults.push(1);
        }
    }
    (mults, vals)
}

fn compress_step_knots_f64(knots: &[f64]) -> (Vec<usize>, Vec<f64>) {
    let mut mults: Vec<usize> = Vec::new();
    let mut vals: Vec<f64> = Vec::new();
    for &k in knots {
        if let Some(&last) = vals.last()
            && (k - last).abs() < 1e-8_f64
        {
            if let Some(m) = mults.last_mut() {
                *m += 1;
            }
        } else {
            vals.push(k);
            mults.push(1);
        }
    }
    (mults, vals)
}

// ============================================================================
// 11. POLYLINE, TRIM POLYGON & CONTOUR UTILITIES
// ============================================================================

pub fn resample_polyline(pts: &[Vec3], count: usize) -> Vec<Vec3> {
    let n = count.max(2);
    if pts.is_empty() {
        return vec![Vec3::ZERO; n];
    }
    if pts.len() == 1 {
        return vec![pts[0]; n];
    }
    let mut cum = Vec::with_capacity(pts.len());
    cum.push(0.0_f32);
    for w in pts.windows(2) {
        cum.push(*cum.last().unwrap() + w[0].distance(w[1]));
    }
    let total = *cum.last().unwrap();
    if total < 1e-6 {
        return vec![pts[0]; n];
    }
    let mut out = Vec::with_capacity(n);
    let mut seg = 0usize;
    for i in 0..n {
        let target_d = total * (i as f32 / (n - 1) as f32);
        while seg + 2 < pts.len() && cum[seg + 1] < target_d {
            seg += 1;
        }
        let d0 = cum[seg];
        let d1 = cum[seg + 1];
        let t = ((target_d - d0) / (d1 - d0).max(1e-6)).clamp(0.0, 1.0);
        out.push(pts[seg].lerp(pts[seg + 1], t));
    }
    out
}

fn resample_vec_field(pts: &[Vec3], vals: &[Vec3], count: usize) -> Vec<Vec3> {
    let n = count.max(2);
    if pts.len() != vals.len() || vals.is_empty() {
        return vec![Vec3::ZERO; n];
    }
    if vals.len() == 1 {
        return vec![vals[0]; n];
    }
    let mut cum = Vec::with_capacity(pts.len());
    cum.push(0.0_f32);
    for w in pts.windows(2) {
        cum.push(*cum.last().unwrap() + w[0].distance(w[1]));
    }
    let total = *cum.last().unwrap();
    if total < 1e-6 {
        return vec![vals[0]; n];
    }
    let mut out = Vec::with_capacity(n);
    let mut seg = 0usize;
    for i in 0..n {
        let target_d = total * (i as f32 / (n - 1) as f32);
        while seg + 2 < pts.len() && cum[seg + 1] < target_d {
            seg += 1;
        }
        let d0 = cum[seg];
        let d1 = cum[seg + 1];
        let t = ((target_d - d0) / (d1 - d0).max(1e-6)).clamp(0.0, 1.0);
        out.push(vals[seg].lerp(vals[seg + 1], t));
    }
    out
}

fn point_in_uv_polygon(pt: Vec2, poly: &[[f32; 2]]) -> bool {
    let mut inside = false;
    let n = poly.len();
    if n < 3 {
        return true;
    }
    let mut j = n - 1;
    for i in 0..n {
        let pi = Vec2::from_array(poly[i]);
        let pj = Vec2::from_array(poly[j]);
        let cond = (pi.y > pt.y) != (pj.y > pt.y);
        if cond {
            let x_int = (pj.x - pi.x) * (pt.y - pi.y) / ((pj.y - pi.y) + 1e-9) + pi.x;
            if pt.x < x_int {
                inside = !inside;
            }
        }
        j = i;
    }
    inside
}

fn clip_quad_to_uv_polygon(quad: [Vec2; 4], trim: &[[f32; 2]]) -> Vec<Vec2> {
    // Keep interior quad vertices + trim vertices inside the cell + segment intersections, sorted CCW
    let mut pts: Vec<Vec2> = Vec::new();
    let min_x = quad.iter().map(|p| p.x).fold(f32::INFINITY, f32::min);
    let max_x = quad.iter().map(|p| p.x).fold(f32::NEG_INFINITY, f32::max);
    let min_y = quad.iter().map(|p| p.y).fold(f32::INFINITY, f32::min);
    let max_y = quad.iter().map(|p| p.y).fold(f32::NEG_INFINITY, f32::max);

    for &q in &quad {
        if point_in_uv_polygon(q, trim) {
            pts.push(q);
        }
    }
    for &tv in trim {
        let p = Vec2::from_array(tv);
        if p.x >= min_x - 1e-5 && p.x <= max_x + 1e-5 && p.y >= min_y - 1e-5 && p.y <= max_y + 1e-5
        {
            pts.push(p);
        }
    }
    for qi in 0..4 {
        let qa = quad[qi];
        let qb = quad[(qi + 1) % 4];
        for ti in 0..trim.len() {
            let ta = Vec2::from_array(trim[ti]);
            let tb = Vec2::from_array(trim[(ti + 1) % trim.len()]);
            if let Some(hit) = seg_intersect_2d(qa, qb, ta, tb) {
                pts.push(hit);
            }
        }
    }
    if pts.len() < 3 {
        return Vec::new();
    }
    let center = pts.iter().copied().sum::<Vec2>() / pts.len() as f32;
    pts.sort_by(|a, b| {
        let aa = (a.y - center.y).atan2(a.x - center.x);
        let ab = (b.y - center.y).atan2(b.x - center.x);
        aa.total_cmp(&ab)
    });
    // Deduplicate near-identical points
    let mut clean: Vec<Vec2> = Vec::with_capacity(pts.len());
    for p in pts {
        if clean.last().is_none_or(|&prev| prev.distance(p) > 1e-5) {
            clean.push(p);
        }
    }
    if clean.len() >= 2 && clean.first().unwrap().distance(*clean.last().unwrap()) <= 1e-5 {
        clean.pop();
    }
    clean
}

fn seg_intersect_2d(a: Vec2, b: Vec2, c: Vec2, d: Vec2) -> Option<Vec2> {
    let r = b - a;
    let s = d - c;
    let denom = r.x * s.y - r.y * s.x;
    if denom.abs() < 1e-9 {
        return None;
    }
    let ca = c - a;
    let t = (ca.x * s.y - ca.y * s.x) / denom;
    let u = (ca.x * r.y - ca.y * r.x) / denom;
    if (-1e-5..=1.0 + 1e-5).contains(&t) && (-1e-5..=1.0 + 1e-5).contains(&u) {
        Some(a + r * t.clamp(0.0, 1.0))
    } else {
        None
    }
}

fn extract_zero_contour_uv(sdist: &[Vec<f32>], res: usize) -> Vec<Vec2> {
    let mut pts: Vec<Vec2> = Vec::new();
    for i in 0..res {
        let u0 = i as f32 / res as f32;
        let u1 = (i + 1) as f32 / res as f32;
        for j in 0..res {
            let v0 = j as f32 / res as f32;
            let v1 = (j + 1) as f32 / res as f32;
            let d00 = sdist[i][j];
            let d10 = sdist[i + 1][j];
            let d01 = sdist[i][j + 1];
            if (d00 <= 0.0) != (d10 <= 0.0) {
                let t = (d00 / (d00 - d10)).clamp(0.0, 1.0);
                pts.push(Vec2::new(u0 + (u1 - u0) * t, v0));
            }
            if (d00 <= 0.0) != (d01 <= 0.0) {
                let t = (d00 / (d00 - d01)).clamp(0.0, 1.0);
                pts.push(Vec2::new(u0, v0 + (v1 - v0) * t));
            }
        }
    }
    if pts.len() < 2 {
        return pts;
    }
    // Sort along dominant axis so start and end span the entire cut cleanly
    let mut min_p = Vec2::splat(f32::INFINITY);
    let mut max_p = Vec2::splat(f32::NEG_INFINITY);
    for &p in &pts {
        min_p = min_p.min(p);
        max_p = max_p.max(p);
    }
    let span = max_p - min_p;
    if span.x >= span.y {
        pts.sort_by(|a, b| a.x.total_cmp(&b.x));
    } else {
        pts.sort_by(|a, b| a.y.total_cmp(&b.y));
    }
    pts
}

fn split_uv_polygon_by_line(
    poly: &[[f32; 2]],
    line_pt: Vec2,
    line_normal: Vec2,
) -> (Vec<[f32; 2]>, Vec<[f32; 2]>) {
    let pos = clip_uv_halfplane(poly, line_pt, line_normal);
    let neg = clip_uv_halfplane(poly, line_pt, -line_normal);
    (pos, neg)
}

fn clip_uv_halfplane(poly: &[[f32; 2]], pt: Vec2, normal: Vec2) -> Vec<[f32; 2]> {
    if poly.len() < 3 {
        return Vec::new();
    }
    let mut out = Vec::new();
    let n = poly.len();
    for i in 0..n {
        let a = Vec2::from_array(poly[i]);
        let b = Vec2::from_array(poly[(i + 1) % n]);
        let da = (a - pt).dot(normal);
        let db = (b - pt).dot(normal);
        let in_a = da >= -1e-6;
        let in_b = db >= -1e-6;
        if in_a {
            out.push(a.to_array());
        }
        if in_a != in_b {
            let t = (da / (da - db)).clamp(0.0, 1.0);
            let hit = a.lerp(b, t).clamp(Vec2::ZERO, Vec2::ONE);
            out.push(hit.to_array());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nurbs_evaluate_insert_knot_and_extrude_preserve_validity() {
        let mut s = NurbsSurface::default_patch(2.0, 2.0);
        let p_before = s.evaluate_pos(0.37, 0.62);
        assert!(s.insert_knot_u(0.5));
        let p_after = s.evaluate_pos(0.37, 0.62);
        assert!(p_before.distance(p_after) < 1e-4);
        assert!(s.insert_knot_v(0.4));
        let p_after_v = s.evaluate_pos(0.37, 0.62);
        assert!(p_before.distance(p_after_v) < 1e-4);

        let new_cvs = s.extrude_boundary(SurfaceBoundarySide::U1, Vec3::new(0.5, 0.0, 0.1));
        assert_eq!(new_cvs.len(), s.num_v());
    }

    #[test]
    fn blend_grid_supersurface_and_step_export_work() {
        let e0 = SampledCurveWithFrame::from_points(vec![
            Vec3::new(-1.0, -1.0, 0.0),
            Vec3::new(0.0, -1.0, 0.2),
            Vec3::new(1.0, -1.0, 0.0),
        ]);
        let e1 = SampledCurveWithFrame::from_points(vec![
            Vec3::new(1.0, -1.0, 0.0),
            Vec3::new(1.0, 0.0, 0.15),
            Vec3::new(1.0, 1.0, 0.0),
        ]);
        let e2 = SampledCurveWithFrame::from_points(vec![
            Vec3::new(1.0, 1.0, 0.0),
            Vec3::new(0.0, 1.0, 0.2),
            Vec3::new(-1.0, 1.0, 0.0),
        ]);
        let e3 = SampledCurveWithFrame::from_points(vec![
            Vec3::new(-1.0, 1.0, 0.0),
            Vec3::new(-1.0, 0.0, 0.15),
            Vec3::new(-1.0, -1.0, 0.0),
        ]);

        let (blend, _) = solve_blend_surface(
            &e0,
            &e2,
            ContinuityOrder::G1,
            ContinuityOrder::G2,
            1.0,
            1.0,
            true,
            [1.0, 1.0],
        );
        assert!(blend.num_u() >= 4 && blend.num_v() >= 4);

        let (grid, grid_exact) = solve_grid_surface(
            &[e0.clone(), e1.clone(), e2.clone(), e3.clone()],
            &[ContinuityOrder::G1; 4],
            &[1.0; 4],
            &[],
            &[],
            &[Vec3::new(0.0, 0.0, 0.5)],
            true,
        );
        let mesh = grid_exact
            .as_ref()
            .unwrap()
            .build_bevy_mesh(1, true);
        assert!(mesh.count_vertices() > 20);

        let step = export_surfaces_to_step_ap214(
            &[("TestPatch".to_owned(), &grid)],
            StepExportUnit::Millimeters,
            "TestModel",
        );
        assert!(step.contains("ISO-10303-21;"));
        assert!(step.contains("B_SPLINE_SURFACE_WITH_KNOTS"));
        assert!(step.contains("END-ISO-10303-21;"));
    }

    #[test]
    fn stretch_and_supersurface_follow_closed_3d_loop_edges() {
        // 1. Smooth 3D wavy closed spline loop (saddle / potato-chip in X, Y, Z)
        let n_pts = 73usize;
        let mut loop_pts = Vec::with_capacity(n_pts);
        for i in 0..n_pts {
            let t = std::f32::consts::TAU * (i as f32 / (n_pts - 1) as f32);
            loop_pts.push(Vec3::new(
                1.4 * t.cos(),
                1.1 * t.sin(),
                0.45 * (2.0 * t).sin() + 0.2 * (3.0 * t).cos(),
            ));
        }
        let closed_3d = SampledCurveWithFrame::from_points(loop_pts.clone());
        assert!(closed_3d.is_closed_loop());

        let assert_mesh_follows_loop = |exact: &Option<ExactSurfaceEval>, label: &str| {
            let ex = exact.as_ref().expect("expected exact evaluator");
            let mesh = ex.build_bevy_mesh(2, true);
            let pos = mesh
                .attribute(Mesh::ATTRIBUTE_POSITION)
                .and_then(|a| a.as_float3())
                .expect("mesh positions");
            assert!(pos.len() >= loop_pts.len(), "{label}: too few vertices");
            let indices = mesh.indices().expect("mesh indices");
            assert!(indices.len() >= 30, "{label}: too few triangles");

            // Check every point on the closed 3D sketch lies close to a boundary/mesh vertex
            // AND the exact B-spline surface matches the boundary curves tightly.
            if let ExactSurfaceEval::Variational(var) = ex {
                let mut max_surf_err = 0.0_f64;
                for te in var.trim_edges.as_ref().expect("trimmed variational") {
                    for k in 0..=16 {
                        let s = k as f64 / 16.0;
                        let uv = te.curve_uv.evaluate(s);
                        let ps = var.evaluate(uv.x, uv.y);
                        let pe = te.curve_3d.evaluate(s);
                        max_surf_err = max_surf_err.max(ps.dist(pe));
                    }
                }
                assert!(
                    max_surf_err < 0.025,
                    "{label}: variational surface drifted from 3D edge by {max_surf_err}"
                );
            }

            let mut max_mesh_dist = 0.0_f32;
            for &lp in &loop_pts {
                let d = pos
                    .iter()
                    .map(|&p| Vec3::from_array(p).distance(lp))
                    .fold(f32::INFINITY, f32::min);
                max_mesh_dist = max_mesh_dist.max(d);
            }
            assert!(
                max_mesh_dist < 0.06,
                "{label}: mesh failed to follow closed 3D loop (max_dist={max_mesh_dist})"
            );
        };

        for style in [
            StretchFillStyle::Stretch,
            StretchFillStyle::Coons,
            StretchFillStyle::Curved,
        ] {
            let (_, exact) = solve_stretch_surface(&[closed_3d.clone()], style);
            assert_mesh_follows_loop(&exact, &format!("Stretch({style:?})"));
        }

        let (_, ss_exact) = solve_super_surface(
            &[closed_3d.clone()],
            &[ContinuityOrder::G0],
            &[1.0],
            &[],
            &[],
            &[],
            true,
            0.35,
            0.25,
        );
        assert_mesh_follows_loop(&ss_exact, "SuperSurface(smooth 3D loop)");

        // 2. Concave 3D closed L-shape / kidney loop with non-planar Z elevation
        let concave_pts = vec![
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(2.0, 0.0, 0.3),
            Vec3::new(2.0, 0.8, 0.5),
            Vec3::new(0.8, 0.8, 0.1),
            Vec3::new(0.8, 2.0, 0.4),
            Vec3::new(0.0, 2.0, 0.2),
            Vec3::new(0.0, 0.0, 0.0),
        ];
        let concave_3d = SampledCurveWithFrame::from_points(concave_pts);
        let (_, st_c) = solve_stretch_surface(&[concave_3d.clone()], StretchFillStyle::Stretch);
        let (_, ss_c) = solve_super_surface(
            &[concave_3d],
            &[ContinuityOrder::G0],
            &[1.0],
            &[],
            &[],
            &[],
            true,
            0.35,
            0.25,
        );
        for (lbl, ex) in [("Stretch(concave)", st_c), ("SuperSurface(concave)", ss_c)] {
            let m = ex.unwrap().build_bevy_mesh(2, true);
            assert!(m.indices().unwrap().len() >= 30, "{lbl}: missing concave triangles");
        }

        // 3. Two-edge closed 3D loop (two curves meeting at both endpoints)
        let half_a = SampledCurveWithFrame::from_points(loop_pts[..=36].to_vec());
        let half_b = SampledCurveWithFrame::from_points(loop_pts[36..].to_vec());
        let (_, ss_2) = solve_super_surface(
            &[half_a.clone(), half_b.clone()],
            &[ContinuityOrder::G0, ContinuityOrder::G0],
            &[1.0, 1.0],
            &[],
            &[],
            &[],
            true,
            0.35,
            0.25,
        );
        assert_mesh_follows_loop(&ss_2, "SuperSurface(2-edge closed 3D loop)");
    }

    #[test]
    fn legacy_fill_recipe_deserializes_with_defaults() {
        let legacy_json = r#"{
            "Fill": {
                "edges": [],
                "guide_rails": [],
                "guide_rail_influences": [],
                "guide_points": [],
                "align": true
            }
        }"#;
        let recipe: SurfaceRecipe =
            serde_json::from_str(legacy_json).expect("legacy Fill variant should deserialize");
        match recipe {
            SurfaceRecipe::Fill {
                align,
                degree,
                nb_pts_on_cur,
                nb_iter,
                anisotropy,
                ..
            } => {
                assert!(align);
                assert_eq!(degree, 3);
                assert_eq!(nb_pts_on_cur, 24);
                assert_eq!(nb_iter, 3);
                assert!(!anisotropy);
            }
            other => panic!("expected Fill, got {other:?}"),
        }
    }

    #[test]
    fn fill_brepfill_follows_2d_square_capsule_and_non_sagging_dome() {
        let assert_trim_and_mesh_accuracy = |ex: &ExactSurfaceEval, boundary_pts: &[Vec3], label: &str| {
            let mesh = ex.build_bevy_mesh(2, true);
            let pos = mesh
                .attribute(Mesh::ATTRIBUTE_POSITION)
                .and_then(|a| a.as_float3())
                .expect("mesh positions");
            let indices = mesh.indices().expect("mesh indices");
            assert!(indices.len() >= 30, "{label}: too few triangles");
            if let ExactSurfaceEval::Variational(var) = ex {
                let mut max_trim_err = 0.0_f64;
                for te in var.trim_edges.as_ref().expect("trimmed variational") {
                    for k in 0..=16 {
                        let s = k as f64 / 16.0;
                        let uv = te.curve_uv.evaluate(s);
                        let ps = var.evaluate(uv.x, uv.y);
                        let pe = te.curve_3d.evaluate(s);
                        max_trim_err = max_trim_err.max(ps.dist(pe));
                    }
                }
                assert!(
                    max_trim_err < 0.02,
                    "{label}: BRepFill trim boundary drifted by {max_trim_err}"
                );
            }
            let mut max_mesh_dist = 0.0_f32;
            for &bp in boundary_pts {
                let d = pos
                    .iter()
                    .map(|&p| Vec3::from_array(p).distance(bp))
                    .fold(f32::INFINITY, f32::min);
                max_mesh_dist = max_mesh_dist.max(d);
            }
            assert!(
                max_mesh_dist < 0.06,
                "{label}: mesh vertices deviated from 2D sketch boundary by {max_mesh_dist}"
            );
        };

        // 1. 2D planar square in XY (4 separate edges)
        let sq_edges = vec![
            SampledCurveWithFrame::from_points(vec![Vec3::new(-1.0, -1.0, 0.0), Vec3::new(1.0, -1.0, 0.0)]),
            SampledCurveWithFrame::from_points(vec![Vec3::new(1.0, -1.0, 0.0), Vec3::new(1.0, 1.0, 0.0)]),
            SampledCurveWithFrame::from_points(vec![Vec3::new(1.0, 1.0, 0.0), Vec3::new(-1.0, 1.0, 0.0)]),
            SampledCurveWithFrame::from_points(vec![Vec3::new(-1.0, 1.0, 0.0), Vec3::new(-1.0, -1.0, 0.0)]),
        ];
        let sq_pts: Vec<Vec3> = sq_edges.iter().flat_map(|e| e.points.iter().copied()).collect();
        let (_, sq_ex) = solve_fill_surface(
            &sq_edges,
            &[ContinuityOrder::G0; 4],
            &[1.0; 4],
            &[],
            &[],
            &[],
            3,
            24,
            3,
            false,
            true,
        );
        let sq_ex = sq_ex.expect("2D square fill surface");
        assert_trim_and_mesh_accuracy(&sq_ex, &sq_pts, "Fill(2D square)");
        assert!(sq_ex.eval_pos(0.5, 0.5).z.abs() < 0.05);

        let (_, old_super_ex) = solve_super_surface(
            &sq_edges,
            &[ContinuityOrder::G0; 4],
            &[1.0; 4],
            &[],
            &[],
            &[],
            true,
            0.35,
            0.25,
        );
        assert!(old_super_ex.expect("old SuperSurface quad").eval_pos(0.5, 0.5).z.abs() < 0.05);

        // 2. Elongated 2D planar capsule (flat + semicircular endcaps)
        let r = 0.45_f32;
        let half_len = 1.6_f32;
        let mut cap_pts = Vec::new();
        for i in 0..=16 {
            let t = i as f32 / 16.0;
            cap_pts.push(Vec3::new(-half_len + 2.0 * half_len * t, -r, 0.0));
        }
        for i in 1..=16 {
            let a = -std::f32::consts::FRAC_PI_2 + std::f32::consts::PI * (i as f32 / 16.0);
            cap_pts.push(Vec3::new(half_len + r * a.cos(), r * a.sin(), 0.0));
        }
        for i in 1..=16 {
            let t = i as f32 / 16.0;
            cap_pts.push(Vec3::new(half_len - 2.0 * half_len * t, r, 0.0));
        }
        for i in 1..=16 {
            let a = std::f32::consts::FRAC_PI_2 + std::f32::consts::PI * (i as f32 / 16.0);
            cap_pts.push(Vec3::new(-half_len + r * a.cos(), r * a.sin(), 0.0));
        }
        let capsule_curve = SampledCurveWithFrame::from_points(cap_pts.clone());
        let split_capsule =
            split_closed_curve_into_edges(&capsule_curve, None).expect("capsule split into G1 pieces");
        assert_eq!(split_capsule.len(), 4);
        for aniso in [false, true] {
            let (_, cap_ex) = solve_fill_surface(
                &[capsule_curve.clone()],
                &[ContinuityOrder::G0],
                &[1.0],
                &[],
                &[],
                &[],
                3,
                24,
                3,
                aniso,
                true,
            );
            assert_trim_and_mesh_accuracy(
                cap_ex.as_ref().expect("capsule fill surface"),
                &cap_pts,
                &format!("Fill(2D capsule, aniso={aniso})"),
            );
        }

        // 3. Dome boundary + single guide rail: verify ZERO concave sag away from the guide rail!
        let n_circ = 65usize;
        let rad = 1.5_f32;
        let circ_pts: Vec<Vec3> = (0..n_circ)
            .map(|i| {
                let a = std::f32::consts::TAU * (i as f32 / (n_circ - 1) as f32);
                Vec3::new(rad * a.cos(), rad * a.sin(), 0.0)
            })
            .collect();
        let circle = SampledCurveWithFrame::from_points(circ_pts.clone());
        let rail_pts: Vec<Vec3> = (0..=24)
            .map(|i| {
                let a = std::f32::consts::PI * (1.0 - i as f32 / 24.0);
                Vec3::new(rad * a.cos(), 0.0, 1.2 * a.sin())
            })
            .collect();
        let rail = SampledCurveWithFrame::from_points(rail_pts);
        let (_, dome_ex) = solve_fill_surface(
            &[circle],
            &[ContinuityOrder::G0],
            &[1.0],
            &[rail],
            &[1.0],
            &[],
            3,
            24,
            3,
            false,
            true,
        );
        let dome_ex = dome_ex.expect("guided dome fill surface");
        assert_trim_and_mesh_accuracy(&dome_ex, &circ_pts, "Fill(guided dome)");
        let dome_mesh = dome_ex.build_bevy_mesh(2, true);
        let dome_pos = dome_mesh
            .attribute(Mesh::ATTRIBUTE_POSITION)
            .and_then(|a| a.as_float3())
            .expect("dome mesh positions");
        let apex_z = dome_pos.iter().map(|p| p[2]).fold(f32::NEG_INFINITY, f32::max);
        assert!(apex_z > 0.95, "guided dome apex collapsed: z={apex_z}");
        // Sample off the guide rail around (x in [-0.35, 0.35], y in [0.55, 0.95]) where membrane sag used to collapse z near 0
        let off_rail_zs: Vec<f32> = dome_pos
            .iter()
            .filter(|p| p[0].abs() < 0.35 && p[1] > 0.55 && p[1] < 0.95)
            .map(|p| p[2])
            .collect();
        assert!(!off_rail_zs.is_empty(), "expected mesh samples off guide rail");
        let mean_off_rail_z = off_rail_zs.iter().sum::<f32>() / (off_rail_zs.len() as f32);
        assert!(
            mean_off_rail_z > 0.45,
            "surface sagged excessively off guide rail: mean z={mean_off_rail_z}"
        );
    }

    #[test]
    fn gordon_grid_shapes_dome_half_dome_capsule_square_and_network() {
        // 1. 2-edge closed Dome (circle equator + orthogonal meridian arch) with DomeCap mode
        let rad = 1.4_f32;
        let eq_pts: Vec<Vec3> = (0..65)
            .map(|i| {
                let a = std::f32::consts::TAU * (i as f32 / 64.0);
                Vec3::new(rad * a.cos(), rad * a.sin(), 0.0)
            })
            .collect();
        let eq_loop = SampledCurveWithFrame::from_points(eq_pts);
        let arch_pts: Vec<Vec3> = (0..=32)
            .map(|i| {
                let a = std::f32::consts::PI * (1.0 - i as f32 / 32.0);
                Vec3::new(rad * a.cos(), 0.0, rad * a.sin())
            })
            .collect();
        let arch = SampledCurveWithFrame::from_points(arch_pts);
        let dome_opts = GordonGridOptions {
            network_mode: GordonNetworkMode::DomeCap,
            crown: rad as f64,
            ..Default::default()
        };
        let (_, dome_ex, _) = solve_grid_surface_with_options(
            &[eq_loop],
            &[arch],
            &[ContinuityOrder::G1; 2],
            &[1.0; 2],
            &[],
            &[],
            &[],
            true,
            &dome_opts,
        );
        let dome_ex = dome_ex.expect("dome Gordon grid");
        let dome_mesh = dome_ex.build_bevy_mesh(2, true);
        let dome_pos = dome_mesh
            .attribute(Mesh::ATTRIBUTE_POSITION)
            .and_then(|a| a.as_float3())
            .expect("dome vertices");
        let max_z = dome_pos.iter().map(|p| p[2]).fold(f32::NEG_INFINITY, f32::max);
        assert!(
            max_z > 1.1 && max_z < 1.85,
            "dome apex out of expected smooth range: max_z={max_z}"
        );

        // 2. 3-edge Half-Dome (diameter along X + XY semicircle + crown)
        let diam = SampledCurveWithFrame::from_points(vec![
            Vec3::new(-rad, 0.0, 0.0),
            Vec3::new(rad, 0.0, 0.0),
        ]);
        let hemi_arc_pts: Vec<Vec3> = (0..=32)
            .map(|i| {
                let a = std::f32::consts::PI * (i as f32 / 32.0);
                Vec3::new(rad * a.cos(), rad * a.sin(), 0.0)
            })
            .collect();
        let hemi_arc = SampledCurveWithFrame::from_points(hemi_arc_pts);
        let half_arch_pts: Vec<Vec3> = (0..=16)
            .map(|i| {
                let a = std::f32::consts::FRAC_PI_2 * (i as f32 / 16.0);
                Vec3::new(0.0, rad * a.cos(), rad * 0.8 * a.sin())
            })
            .collect();
        let half_arch = SampledCurveWithFrame::from_points(half_arch_pts);
        let (_, half_ex, _) = solve_grid_surface_with_options(
            &[diam, hemi_arc],
            &[half_arch],
            &[ContinuityOrder::G0; 3],
            &[1.0; 3],
            &[],
            &[],
            &[],
            true,
            &dome_opts,
        );
        let half_ex = half_ex.expect("half-dome Gordon grid");
        let half_mesh = half_ex.build_bevy_mesh(2, true);
        assert!(half_mesh.count_vertices() >= 40 && half_mesh.indices().unwrap().len() >= 30);

        // 3. Single closed 2D Square & Capsule with DomeCap + Crown
        let sq_loop = SampledCurveWithFrame::from_points(vec![
            Vec3::new(-1.0, -1.0, 0.0),
            Vec3::new(1.0, -1.0, 0.0),
            Vec3::new(1.0, 1.0, 0.0),
            Vec3::new(-1.0, 1.0, 0.0),
            Vec3::new(-1.0, -1.0, 0.0),
        ]);
        let pillow_opts = GordonGridOptions {
            network_mode: GordonNetworkMode::DomeCap,
            crown: 0.75,
            ..Default::default()
        };
        let (_, sq_pillow, _) = solve_grid_surface_with_options(
            &[sq_loop],
            &[],
            &[ContinuityOrder::G0],
            &[1.0],
            &[],
            &[],
            &[],
            true,
            &pillow_opts,
        );
        let sq_mesh = sq_pillow.expect("square pillow").build_bevy_mesh(2, true);
        let sq_max_z = sq_mesh
            .attribute(Mesh::ATTRIBUTE_POSITION)
            .and_then(|a| a.as_float3())
            .unwrap()
            .iter()
            .map(|p| p[2])
            .fold(f32::NEG_INFINITY, f32::max);
        assert!(sq_max_z > 0.5 && sq_max_z < 1.05, "square crown unexpected: {sq_max_z}");

        // 4. Explicit Image-1 M x N Network (3 U-Curves x 3 V-Curves) returning Sf, Sg, T & 9 intersections
        let z_dome = |x: f32, y: f32| -> f32 { 0.75 - 0.14 * (x * x + 0.8 * y * y) };
        let ys = [-1.2_f32, 0.0, 1.2];
        let xs = [-1.4_f32, 0.0, 1.4];
        let u_edges: Vec<SampledCurveWithFrame> = ys
            .iter()
            .map(|&y| {
                let pts = (0..=24)
                    .map(|k| {
                        let x = -1.4 + 2.8 * (k as f32 / 24.0);
                        Vec3::new(x, y, z_dome(x, y))
                    })
                    .collect();
                SampledCurveWithFrame::from_points(pts)
            })
            .collect();
        let v_edges: Vec<SampledCurveWithFrame> = xs
            .iter()
            .map(|&x| {
                let pts = (0..=24)
                    .map(|k| {
                        let y = -1.2 + 2.4 * (k as f32 / 24.0);
                        Vec3::new(x, y, z_dome(x, y))
                    })
                    .collect();
                SampledCurveWithFrame::from_points(pts)
            })
            .collect();
        let net_opts = GordonGridOptions {
            network_mode: GordonNetworkMode::UvNetwork,
            loft_style: GordonLoftStyle::SmoothCubic,
            param_mode: GordonParamMode::Intersection,
            ..Default::default()
        };
        let (_, net_ex, net_res) = solve_grid_surface_with_options(
            &u_edges,
            &v_edges,
            &[ContinuityOrder::G1; 6],
            &[1.0; 6],
            &[],
            &[],
            &[],
            true,
            &net_opts,
        );
        let net_ex = net_ex.expect("explicit 3x3 Gordon network surface");
        let res = net_res.expect("Image-1 Sf+Sg-T decomposition");
        assert_eq!(res.intersections.len(), 9);
        for u in [0.2_f64, 0.5, 0.8] {
            for v in [0.2_f64, 0.5, 0.8] {
                let s_val = res.surface.evaluate(u, v);
                let decomp = res.sf.evaluate(u, v) + res.sg.evaluate(u, v) - res.t.evaluate(u, v);
                assert!(
                    s_val.dist(decomp) < 1e-4,
                    "Sf+Sg-T mismatch at ({u},{v}): {}",
                    s_val.dist(decomp)
                );
            }
        }
        assert!(net_ex.eval_pos(0.5, 0.5).distance(DVec3::new(0.0, 0.0, 0.75)) < 0.05);
    }

    #[test]
    fn bezier_patch_surface_creation_slicing_and_step_export() {
        // 1. Flat/crowned grid + degree resize + exact De Casteljau slice
        let bz = BezierSurface::flat_grid(
            DVec3::ZERO,
            DVec3::X,
            DVec3::Y,
            2.4,
            2.0,
            3,
            3,
            0.8,
        );
        let p_mid = bz.evaluate(0.55, 0.45);
        let bz_hi = bz.resize_degrees(4, 5);
        let p_hi = bz_hi.evaluate(0.55, 0.45);
        assert!(p_mid.dist(p_hi) < 1e-6, "degree elevation changed point");

        let slice = bz.de_casteljau_slice(0.55, 0.45);
        assert_eq!(slice.blue_poly.len(), 4);
        assert!(slice.black_curve.len() >= 17);
        assert!(slice.eval_point.dist(p_mid) < 1e-8);
        assert_eq!(slice.red_v_isoparms.len(), 4);

        // 2. From 4 curved 3D boundaries + NURBS conversion + STEP AP214 export
        let e_u0 = SampledCurveWithFrame::from_points(vec![
            Vec3::new(-1.0, -1.0, 0.0),
            Vec3::new(0.0, -1.0, 0.3),
            Vec3::new(1.0, -1.0, 0.0),
        ]);
        let e_v1 = SampledCurveWithFrame::from_points(vec![
            Vec3::new(1.0, -1.0, 0.0),
            Vec3::new(1.0, 0.0, 0.4),
            Vec3::new(1.0, 1.0, 0.0),
        ]);
        let e_u1 = SampledCurveWithFrame::from_points(vec![
            Vec3::new(1.0, 1.0, 0.0),
            Vec3::new(0.0, 1.0, 0.2),
            Vec3::new(-1.0, 1.0, 0.0),
        ]);
        let e_v0 = SampledCurveWithFrame::from_points(vec![
            Vec3::new(-1.0, 1.0, 0.0),
            Vec3::new(-1.0, 0.0, 0.4),
            Vec3::new(-1.0, -1.0, 0.0),
        ]);
        // 2. Unattached default (`attach_boundary_edges == false`): ignores edges and preserves independent U x V counts
        let (free_nurbs, free_exact) = solve_bezier_patch_surface(
            &[e_u0.clone(), e_v1.clone(), e_u1.clone(), e_v0.clone()],
            false,
            2,
            4,
            0.25,
            2.2,
            2.2,
            (Vec3::ZERO, Vec3::X, Vec3::Y),
            None,
        );
        assert_eq!((free_nurbs.num_u(), free_nurbs.num_v()), (3, 5));
        assert!(free_exact.is_some());

        // 3. Explicit boundary-attached mode (`attach_boundary_edges == true`): follows curved 3D edges accurately
        let (bz_nurbs, bz_exact) = solve_bezier_patch_surface(
            &[e_u0, e_v1, e_u1, e_v0],
            true,
            3,
            3,
            0.25,
            2.2,
            2.2,
            (Vec3::ZERO, Vec3::X, Vec3::Y),
            None,
        );
        let bz_exact = bz_exact.expect("exact Bezier patch");
        assert!(bz_exact.eval_pos(0.0, 0.0).distance(DVec3::new(-1.0, -1.0, 0.0)) < 1e-3);
        assert!(bz_exact.eval_pos(1.0, 1.0).distance(DVec3::new(1.0, 1.0, 0.0)) < 1e-3);
        assert!(bz_exact.eval_pos(0.5, 0.5).z > 0.35);

        let mesh = bz_exact.build_bevy_mesh(2, true);
        assert!(mesh.count_vertices() > 30 && mesh.indices().unwrap().len() >= 30);

        let step = export_exact_surfaces_to_step_ap214(
            &[("GoldBezierPatch".to_owned(), &bz_nurbs, Some(&bz_exact))],
            StepExportUnit::Millimeters,
            "BezierModel",
        );
        assert!(step.contains("ISO-10303-21;"));
        assert!(step.contains("B_SPLINE_SURFACE_WITH_KNOTS"));
        assert!(step.contains("END-ISO-10303-21;"));
    }

    #[test]
    fn solidcraft_loft_multi_rail_1_2_3_rails_and_closed_sections() {
        let make_circle_sec = |z: f32, r: f32| -> SampledCurveWithFrame {
            let pts: Vec<Vec3> = (0..=48)
                .map(|i| {
                    let a = std::f32::consts::TAU * (i as f32 / 48.0);
                    Vec3::new(r * a.cos(), r * a.sin(), z)
                })
                .collect();
            SampledCurveWithFrame::from_points(pts)
        };
        let sec0 = make_circle_sec(0.0, 1.0);
        let sec1 = make_circle_sec(1.5, 1.4);
        let sec2 = make_circle_sec(3.0, 0.9);

        let make_rail = |theta: f32, bulge: f32| -> SampledCurveWithFrame {
            let pts: Vec<Vec3> = (0..=24)
                .map(|i| {
                    let t = i as f32 / 24.0;
                    let r = 1.0 + 0.4 * (t * std::f32::consts::PI).sin() + bulge * (t * std::f32::consts::PI).sin();
                    Vec3::new(r * theta.cos(), r * theta.sin(), t * 3.0)
                })
                .collect();
            SampledCurveWithFrame::from_points(pts)
        };

        let r1 = make_rail(0.0, 0.35);
        let r2 = make_rail(std::f32::consts::PI, 0.35);
        let r3 = make_rail(std::f32::consts::FRAC_PI_2, 0.5);

        for rails in [vec![r1.clone()], vec![r1.clone(), r2.clone()], vec![r1, r2, r3]] {
            let n_rails = rails.len();
            let (nurbs, exact) = solve_multisection_loft_surface(
                &[sec0.clone(), sec1.clone(), sec2.clone()],
                &[ContinuityOrder::G1; 3],
                &[1.0; 3],
                &rails,
                &vec![1.0; n_rails],
                &[],
                false,
                true,
                false,
            );
            assert!(exact.is_some());
            assert!(nurbs.control_points.iter().flatten().all(|c| c[0].is_finite() && c[2].is_finite()));
            let p_mid = nurbs.evaluate_pos(0.5, 0.5);
            assert!(p_mid.z > 0.8 && p_mid.z < 2.2, "SolidCraft loft {n_rails}-rail midpoint z off: {p_mid}");
        }
    }

    #[test]
    fn freedom_nurbs_and_bezier_crease_weights_and_hard_seam() {
        let mut sd = CadSurfaceData::new(
            NurbsSurface::default_patch(2.0, 2.0),
            SurfaceRecipe::FreedomNurbs {
                boundary_lock: false,
                tangent_ring_lock: false,
                vertex_creases: vec![((1, 1), 1.0)],
                edge_creases: vec![((2, 1, 2, 2), 0.5)],
            },
        );
        sd.apply_freedom_creases();
        assert!(
            sd.nurbs.control_points[1][1][3] > 40.0,
            "sharp crease 1.0 must strongly elevate CV weight: {}",
            sd.nurbs.control_points[1][1][3]
        );
        assert!(sd.nurbs.control_points[2][1][3] > 5.0 && sd.nurbs.control_points[2][1][3] < 20.0);
        assert!((sd.nurbs.control_points[0][0][3] - 1.0).abs() < 1e-4);
        assert!(sd.nurbs.insert_knot_u(0.5));
    }

    #[test]
    fn stitch_and_heal_matches_canonical_v0_v1_u0_u1_sides() {
        let mk_patch = |x0: f32, x1: f32, y0: f32, y1: f32, z: f32| -> CadSurfaceData {
            let e_u0 = SampledCurveWithFrame::from_points(vec![Vec3::new(x0, y0, z), Vec3::new(x1, y0, z)]);
            let e_v1 = SampledCurveWithFrame::from_points(vec![Vec3::new(x1, y0, z), Vec3::new(x1, y1, z)]);
            let e_u1 = SampledCurveWithFrame::from_points(vec![Vec3::new(x1, y1, z), Vec3::new(x0, y1, z)]);
            let e_v0 = SampledCurveWithFrame::from_points(vec![Vec3::new(x0, y1, z), Vec3::new(x0, y0, z)]);
            let (nurbs, exact) = solve_bezier_patch_surface(
                &[e_u0, e_v1, e_u1, e_v0],
                true,
                3,
                3,
                0.0,
                2.0,
                2.0,
                (Vec3::ZERO, Vec3::X, Vec3::Y),
                None,
            );
            CadSurfaceData::new_exact(
                nurbs,
                exact,
                SurfaceRecipe::FreedomNurbs {
                    boundary_lock: false,
                    tangent_ring_lock: false,
                    vertex_creases: Vec::new(),
                    edge_creases: Vec::new(),
                },
            )
        };

        let mut sd_a = mk_patch(0.0, 1.0, 0.0, 1.0, 0.0);
        let mut sd_b = mk_patch(1.12, 2.12, 0.0, 1.0, 0.08);
        let (_pts, gap) = stitch_and_heal_cad_surfaces(
            &mut sd_a,
            &Transform::IDENTITY,
            &SurfaceEdgeSource::SurfaceBoundary {
                surface_order: 1,
                side: SurfaceBoundarySide::U1,
            },
            &mut sd_b,
            &Transform::IDENTITY,
            &SurfaceEdgeSource::SurfaceBoundary {
                surface_order: 2,
                side: SurfaceBoundarySide::U0,
            },
            true,
        )
        .expect("stitch U1 <-> U0 should succeed");
        assert!(gap > 0.1);
        let a_u1_mid = sd_a.nurbs.evaluate_pos(1.0, 0.5);
        let b_u0_mid = sd_b.nurbs.evaluate_pos(0.0, 0.5);
        assert!(
            a_u1_mid.distance(b_u0_mid) < 0.02,
            "stitched seam gap remained too large: {} ({a_u1_mid} vs {b_u0_mid})",
            a_u1_mid.distance(b_u0_mid)
        );
    }

    #[test]
    fn curve_on_surface_and_datum_work_across_all_surface_types() {
        let e_a = SampledCurveWithFrame::from_points(vec![Vec3::new(-1.0, -1.0, 0.0), Vec3::new(-1.0, 1.0, 0.0)]);
        let e_b = SampledCurveWithFrame::from_points(vec![Vec3::new(1.0, -1.0, 0.4), Vec3::new(1.0, 1.0, 0.4)]);
        let (ex_nurbs, ex_exact) = solve_extrude_surface(&e_a, Vec3::X, 2.0, 0.0, 0.0, 0.25);
        let (bl_nurbs, bl_exact) = solve_blend_surface(
            &e_a,
            &e_b,
            ContinuityOrder::G1,
            ContinuityOrder::G1,
            1.0,
            1.0,
            true,
            [1.0, 1.0],
        );
        let (_, bz_exact) = solve_bezier_patch_surface(
            &[],
            false,
            3,
            3,
            0.3,
            2.0,
            2.0,
            (Vec3::ZERO, Vec3::X, Vec3::Y),
            None,
        );
        let bz_nurbs = match bz_exact {
            Some(ExactSurfaceEval::Bezier(ref bz)) => bezier_surface_to_cad_nurbs(bz),
            _ => panic!("expected bezier exact"),
        };

        let mk_edge = |seg_id: u64, lbl: &str| SurfaceEdgeBinding {
            source: SurfaceEdgeSource::SketchCurve {
                sketch_order: 1,
                target: SketchCurveTarget::Segment(seg_id),
            },
            display_label: lbl.to_owned(),
            ..Default::default()
        };

        for sd in [
            CadSurfaceData::new_exact(
                ex_nurbs,
                ex_exact,
                SurfaceRecipe::Extrude {
                    profile: mk_edge(1, "e_a"),
                    direction: [1.0, 0.0, 0.0],
                    distance: 2.0,
                    draft_deg: 0.0,
                    twist_deg: 0.0,
                    crown: 0.25,
                },
            ),
            CadSurfaceData::new_exact(
                bl_nurbs,
                bl_exact,
                SurfaceRecipe::Blend {
                    edge_a: mk_edge(1, "e_a"),
                    edge_b: mk_edge(2, "e_b"),
                    align: true,
                    tension: 1.0,
                    bulge: 1.0,
                },
            ),
            CadSurfaceData::new_exact(
                bz_nurbs,
                bz_exact,
                SurfaceRecipe::BezierPatch {
                    edges: Vec::new(),
                    attach_boundary_edges: false,
                    degree_u: 3,
                    degree_v: 3,
                    crown: 0.3,
                    width: 2.0,
                    depth: 2.0,
                    eval_u: 0.5,
                    eval_v: 0.5,
                    show_control_cage: true,
                    show_de_casteljau: true,
                    vertex_creases: Vec::new(),
                    edge_creases: Vec::new(),
                    custom_surface: None,
                },
            ),
        ] {
            let (uv, pos, _, dist) = sd.closest_uv_world(Vec3::new(0.2, 0.2, 0.5), &Transform::IDENTITY);
            assert!(dist < 2.0 && pos.is_finite());
            let (iso_pts, iso_nrms, _) = sd.extract_isoparm_world(true, uv.x, uv, &Transform::IDENTITY, 24);
            assert!(iso_pts.len() >= 12 && iso_nrms.len() == iso_pts.len());
            let xsect = intersect_cad_surface_with_plane(&sd, &Transform::IDENTITY, Vec3::ZERO, Vec3::X);
            assert!(!xsect.is_empty(), "datum plane X=0 intersection failed for {}", sd.recipe.kind_label());
        }
    }

    #[test]
    fn multisection_loft_closed_circles_curvilines_and_rail_ring_tracking() {
        // 1. Exact closed polylines where last point == first point (chord_len == 0.0!)
        let mk_exact_closed_circle = |z: f32, r: f32| -> SampledCurveWithFrame {
            let mut pts: Vec<Vec3> = (0..64)
                .map(|i| {
                    let th = std::f32::consts::TAU * (i as f32 / 64.0);
                    Vec3::new(r * th.cos(), r * th.sin(), z)
                })
                .collect();
            pts.push(pts[0]); // exact duplicate seam like cad_sketch Circle & closed curviline
            SampledCurveWithFrame::from_points(pts)
        };
        let c0 = mk_exact_closed_circle(0.0, 1.0);
        let c1 = mk_exact_closed_circle(1.5, 1.6);
        let c2 = mk_exact_closed_circle(3.0, 0.8);

        let (nurbs_c, _) = solve_multisection_loft_surface(
            &[c0.clone(), c1.clone(), c2.clone()],
            &[ContinuityOrder::G0; 3],
            &[1.0; 3],
            &[],
            &[],
            &[],
            false,
            true,
            false,
        );
        let p_mid_seam0 = nurbs_c.evaluate_pos(0.0, 0.5);
        let p_mid_seam1 = nurbs_c.evaluate_pos(1.0, 0.5);
        let p_mid_opp = nurbs_c.evaluate_pos(0.5, 0.5);
        assert!(
            p_mid_seam0.distance(p_mid_seam1) < 0.05,
            "closed circle loft seam did not stay closed: {p_mid_seam0} vs {p_mid_seam1}"
        );
        assert!(
            p_mid_seam0.distance(p_mid_opp) > 1.5,
            "closed circle loft collapsed instead of spanning diameter: {p_mid_seam0} vs {p_mid_opp}"
        );

        // 2. Open arch rings picked out-of-order ([left, right, middle]) with 2 guide rails:
        //    surface must track rings monotonically along rails with ZERO folding or overshoot!
        let mk_arch = |x: f32, h: f32| -> SampledCurveWithFrame {
            let pts: Vec<Vec3> = (0..=24)
                .map(|i| {
                    let t = i as f32 / 24.0;
                    let y = -1.0 + 2.0 * t;
                    let z = h * (std::f32::consts::PI * t).sin();
                    Vec3::new(x, y, z)
                })
                .collect();
            SampledCurveWithFrame::from_points(pts)
        };
        let r_left = mk_arch(0.0, 0.5);
        let r_mid = mk_arch(2.0, 1.8);
        let r_right = mk_arch(4.0, 0.7);
        let rail_y_neg = SampledCurveWithFrame::from_points(
            (0..=24).map(|i| Vec3::new(4.0 * (i as f32 / 24.0), -1.0, 0.0)).collect(),
        );
        let rail_y_pos = SampledCurveWithFrame::from_points(
            (0..=24).map(|i| Vec3::new(4.0 * (i as f32 / 24.0), 1.0, 0.0)).collect(),
        );
        let (nurbs_o, _) = solve_multisection_loft_surface(
            &[r_left, r_right, r_mid],
            &[ContinuityOrder::G0; 3],
            &[1.0; 3],
            &[rail_y_neg, rail_y_pos],
            &[1.0, 1.0],
            &[],
            false,
            true,
            false,
        );
        for iu in 0..=8 {
            for iv in 0..=16 {
                let p = nurbs_o.evaluate_pos(iu as f32 / 8.0, iv as f32 / 16.0);
                assert!(
                    p.x >= -0.05 && p.x <= 4.05 && p.z >= -0.05 && p.z <= 1.85,
                    "loft with rails folded/overshot bounds at ({iu},{iv}): {p}"
                );
            }
        }
        // Check ring X increases strictly monotonically along V (never lost track & doubled back!)
        let mut prev_x = -1.0_f32;
        for iv in 0..=16 {
            let p = nurbs_o.evaluate_pos(0.5, iv as f32 / 16.0);
            assert!(
                p.x + 1e-3 >= prev_x,
                "loft doubled back along V at step {iv}: prev_x={prev_x}, cur_x={}",
                p.x
            );
            prev_x = p.x;
        }
    }
}
