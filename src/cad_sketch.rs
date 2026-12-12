use std::collections::{BTreeMap, BTreeSet, HashMap};

use bevy::{
    mesh::{Indices, PrimitiveTopology},
    prelude::*,
};
use serde::{
    Deserialize, Deserializer, Serialize,
    de::{self, MapAccess, Visitor},
};

use crate::viewport::CadTopology;

/// Curve shape options exposed per Curve Group.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CurvePrimitiveKind {
    /// Loose point group without edges (`1+` pts).
    None,
    /// Two-point straight line segment (`2` pts, 0-deg linear).
    #[default]
    Line,
    /// Multi-point rational Bezier curve with configurable Degree `n` & per-point Weights (`2+` pts).
    BezierNurbs,
    /// Control-point NURBS curve with configurable Degree `n`, Knot vector & Weights (`2+` pts).
    BSplineNurbs,
    /// Fit-point Cubic Bezier Spline passing through all points with Auto / Aligned / Free handles (`2+` pts).
    #[serde(alias = "Spline")]
    BezierHandles,

    // Legacy compatibility variants preserved for older saved `.shred` archives & existing tests
    Polyline,
    #[serde(alias = "Arc")]
    ArcThreePoint,
    CenterArc,
    Circle,
    FitPointSpline,
    ArcTwoAndMidPoint,
    Parabola,
    Ellipse,
}

impl CurvePrimitiveKind {
    pub const GROUP_DROPDOWN_KINDS: &'static [Self] = &[
        Self::None,
        Self::Polyline,
        Self::BezierNurbs,
        Self::BSplineNurbs,
        Self::BezierHandles,
    ];

    pub const GROUP_DROPDOWN_LABELS: &'static [&'static str] = &[
        "None",
        "Polyline",
        "Rational Bezier",
        "Control Pt NURBS",
        "Fit Point Spline",
    ];

    pub fn max_points(self) -> Option<usize> {
        match self {
            Self::Line => Some(2),
            Self::ArcThreePoint | Self::CenterArc => Some(3),
            Self::Circle | Self::Ellipse => Some(5),
            _ => Option::None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Line => "Polyline",
            Self::Polyline => "Polyline",
            Self::BezierNurbs => "Rational Bezier",
            Self::BSplineNurbs => "Control Pt NURBS",
            Self::BezierHandles => "Fit Point Spline",
            Self::ArcThreePoint => "3-Point Arc",
            Self::CenterArc => "Center Arc",
            Self::Circle => "Circle",
            Self::FitPointSpline => "Fit Spline",
            Self::ArcTwoAndMidPoint => "2-Pt + Mid Arc",
            Self::Parabola => "Parabola",
            Self::Ellipse => "Ellipse",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Line | Self::Polyline => "Polyline",
            Self::BezierNurbs => "Rat Bezier",
            Self::BSplineNurbs => "NURBS",
            Self::BezierHandles => "Fit Spline",
            Self::ArcThreePoint => "3-Pt Arc",
            Self::CenterArc => "Center Arc",
            Self::Circle => "Circle",
            Self::FitPointSpline => "Fit Spline",
            Self::ArcTwoAndMidPoint => "2-Pt Arc",
            Self::Parabola => "Parabola",
            Self::Ellipse => "Ellipse",
        }
    }

    /// Normalizes legacy aliases onto canonical CAD Curve Group types while preserving Circle & Ellipse.
    pub fn normalized_for_group(self, _point_count: usize) -> Self {
        match self {
            Self::Line | Self::Polyline => Self::Polyline,
            Self::FitPointSpline => Self::BezierHandles,
            Self::ArcThreePoint | Self::CenterArc | Self::ArcTwoAndMidPoint | Self::Parabola => {
                Self::BezierNurbs
            }
            Self::Circle => Self::Circle,
            Self::Ellipse => Self::Ellipse,
            other => other,
        }
    }

    pub fn group_dropdown_index(self, point_count: usize) -> usize {
        let norm = self.normalized_for_group(point_count);
        Self::GROUP_DROPDOWN_KINDS
            .iter()
            .position(|&k| k == norm)
            .unwrap_or(0)
    }

    /// Point-count availability rules:
    /// - 1 pt : `None`, `Polyline`
    /// - 2+pts: `None`, `Polyline`, `Rational Bezier`, `Control Pt NURBS`, `Fit Point Spline`, plus `Circle`/`Ellipse` (2..=5)
    pub fn is_valid_for_count(self, point_count: usize) -> bool {
        match self {
            Self::None | Self::Polyline => point_count >= 1,
            Self::BezierNurbs | Self::BSplineNurbs | Self::BezierHandles => point_count >= 2,
            Self::Line => point_count == 2,
            Self::Circle | Self::Ellipse => (2..=5).contains(&point_count),
            Self::ArcThreePoint | Self::CenterArc => point_count == 3,
            Self::FitPointSpline | Self::ArcTwoAndMidPoint | Self::Parabola => {
                point_count >= 3
            }
        }
    }

    pub fn group_dropdown_enabled(point_count: usize) -> Vec<bool> {
        Self::GROUP_DROPDOWN_KINDS
            .iter()
            .map(|&k| k.is_valid_for_count(point_count))
            .collect()
    }

    pub fn supports_closed(self) -> bool {
        matches!(
            self,
            Self::Polyline
                | Self::BezierNurbs
                | Self::BSplineNurbs
                | Self::BezierHandles
                | Self::FitPointSpline
        )
    }

    pub fn is_spline_with_handles(self) -> bool {
        matches!(self, Self::BezierHandles)
    }

    pub fn min_points(self) -> usize {
        match self {
            Self::None => 1,
            Self::Polyline
            | Self::Line
            | Self::BezierNurbs
            | Self::BSplineNurbs
            | Self::BezierHandles
            | Self::Circle => 2,
            _ => 3,
        }
    }
}

/// Optional planar constraint / attachment target for a Sketch (`None (3D)`, base planes, or Datum Plane).
fn default_true_flag() -> bool {
    true
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum SketchPlaneSupport {
    #[default]
    None3D,
    XY,
    YZ,
    XZ,
    CustomPlane {
        plane_name: String,
        origin: [f32; 3],
        u_axis: [f32; 3],
        v_axis: [f32; 3],
        normal: [f32; 3],
        #[serde(default)]
        plane_uid: Option<u64>,
        #[serde(default = "default_true_flag")]
        dependent: bool,
    },
}

impl SketchPlaneSupport {
    pub fn dropdown_labels() -> &'static [&'static str] {
        &["None (3D)", "XY", "YZ", "XZ", "Plane"]
    }

    pub fn dropdown_index(&self) -> usize {
        match self {
            Self::None3D => 0,
            Self::XY => 1,
            Self::YZ => 2,
            Self::XZ => 3,
            Self::CustomPlane { .. } => 4,
        }
    }

    pub fn display_name(&self) -> String {
        match self {
            Self::None3D => "None (3D)".to_owned(),
            Self::XY => "XY Plane".to_owned(),
            Self::YZ => "YZ Plane".to_owned(),
            Self::XZ => "XZ Plane".to_owned(),
            Self::CustomPlane { plane_name, .. } => format!("Plane · {plane_name}"),
        }
    }

    pub fn plane_uid(&self) -> Option<u64> {
        match self {
            Self::CustomPlane { plane_uid, .. } => *plane_uid,
            _ => Option::None,
        }
    }

    pub fn is_dependent(&self) -> bool {
        match self {
            Self::CustomPlane { dependent, .. } => *dependent,
            _ => false,
        }
    }

    pub fn set_dependent(&mut self, value: bool) {
        if let Self::CustomPlane { dependent, .. } = self {
            *dependent = value;
        }
    }

    pub fn frame(&self) -> Option<(Vec3, Vec3, Vec3, Vec3)> {
        match self {
            Self::None3D => Option::None,
            Self::XY => Some((Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z)),
            Self::YZ => Some((Vec3::ZERO, Vec3::Y, Vec3::Z, Vec3::X)),
            Self::XZ => Some((Vec3::ZERO, Vec3::X, Vec3::Z, Vec3::Y)),
            Self::CustomPlane {
                origin,
                u_axis,
                v_axis,
                normal,
                ..
            } => {
                let n = Vec3::from_array(*normal).normalize_or_zero();
                let u = Vec3::from_array(*u_axis).normalize_or_zero();
                let v = Vec3::from_array(*v_axis).normalize_or_zero();
                if n.length_squared() < 1e-6 {
                    Some((Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z))
                } else {
                    Some((Vec3::from_array(*origin), u, v, n))
                }
            }
        }
    }

    pub fn project_point(&self, world_pt: Vec3) -> Vec3 {
        if let Some((orig, _, _, n)) = self.frame() {
            world_pt - n * (world_pt - orig).dot(n)
        } else {
            world_pt
        }
    }

    pub fn ray_intersect(&self, ray_origin: Vec3, ray_dir: Vec3) -> Option<Vec3> {
        let (orig, _, _, n) = self.frame()?;
        let denom = ray_dir.dot(n);
        if denom.abs() < 1e-5 {
            return Option::None;
        }
        let t = (orig - ray_origin).dot(n) / denom;
        (t > 1e-4).then(|| ray_origin + ray_dir * t)
    }
}

/// Bezier handle tangency mode per fit point on a `Fit Point Spline`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BezierHandleMode {
    #[default]
    Auto,
    Aligned,
    Free,
}

impl BezierHandleMode {
    pub const ALL: &'static [Self] = &[Self::Auto, Self::Aligned, Self::Free];

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Aligned => "Aligned",
            Self::Free => "Free",
        }
    }
}

/// Stored Bezier handle state keyed by vertex index (`point_idx`), preserved across reorders & switches.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PointBezierHandle {
    pub point_idx: usize,
    pub mode: BezierHandleMode,
    pub in_offset: [f32; 3],
    pub out_offset: [f32; 3],
}

/// Curve Group (Level 1) referencing ordered vertices in [`SketchData::points`].
/// Remembers all shape-specific parameters (`bezier_degree`, `nurbs_degree`, `nurbs_knots`, `handles`)
/// even when temporarily switched to another shape!
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CurveSegment {
    pub id: u64,
    pub kind: CurvePrimitiveKind,
    pub point_indices: Vec<usize>,
    pub closed: bool,
    pub is_construction: bool,
    pub weights: Vec<f32>,
    /// Degree for Control Point Rational Bezier (`1..=12`, persisted across shape switches).
    pub bezier_degree: usize,
    /// Degree for Control Point NURBS (`1..=12`, persisted across shape switches).
    pub nurbs_degree: usize,
    /// When true, uses the maximum valid curve degree for current control point count (`pt_count - 1`).
    #[serde(default)]
    pub auto_degree: bool,
    /// Custom knot vector for NURBS (empty = auto clamped/periodic uniform; persisted across switches).
    pub nurbs_knots: Vec<f32>,
    /// Persistent per-point Fit Spline handle modes & offsets keyed by `point_idx`.
    pub handles: Vec<PointBezierHandle>,
    /// Captured 3D workplane normal for non-planar-locked circles/ellipses/arcs (prevents camera billboarding).
    #[serde(default)]
    pub plane_normal: Option<[f32; 3]>,
    #[serde(default)]
    pub expanded: bool,
}

impl Default for CurveSegment {
    fn default() -> Self {
        Self {
            id: 0,
            kind: CurvePrimitiveKind::Line,
            point_indices: Vec::new(),
            closed: false,
            is_construction: false,
            weights: Vec::new(),
            bezier_degree: 3,
            nurbs_degree: 3,
            auto_degree: false,
            nurbs_knots: Vec::new(),
            handles: Vec::new(),
            plane_normal: Option::None,
            expanded: false,
        }
    }
}

impl CurveSegment {
    pub fn effective_kind(&self) -> CurvePrimitiveKind {
        self.kind.normalized_for_group(self.point_indices.len())
    }

    pub fn effective_bezier_degree(&self) -> usize {
        if self.auto_degree {
            self.point_indices.len().saturating_sub(1).clamp(1, 12)
        } else {
            self.bezier_degree.clamp(1, 12)
        }
    }

    pub fn effective_nurbs_degree(&self) -> usize {
        let max_p = self.point_indices.len().saturating_sub(1).max(1);
        if self.auto_degree {
            max_p
        } else {
            self.nurbs_degree.clamp(1, max_p)
        }
    }

    pub fn active_nurbs_knots(&self) -> Vec<f32> {
        let p = self.effective_nurbs_degree();
        let n_ctrl = if self.closed && self.point_indices.len() >= 3 {
            self.point_indices.len() + p
        } else {
            self.point_indices.len()
        };
        let expected = n_ctrl + p + 1;
        if self.nurbs_knots.len() == expected && is_monotonic_non_decreasing(&self.nurbs_knots) {
            self.nurbs_knots.clone()
        } else if self.closed && self.point_indices.len() >= 3 {
            periodic_uniform_knots(n_ctrl, p)
        } else {
            clamped_uniform_knots(n_ctrl, p)
        }
    }

    /// Populates custom `nurbs_knots` from the active vector if not already customized, and returns mutable slice.
    pub fn ensure_custom_nurbs_knots(&mut self) -> &mut Vec<f32> {
        let cur = self.active_nurbs_knots();
        if self.nurbs_knots.len() != cur.len() || !is_monotonic_non_decreasing(&self.nurbs_knots) {
            self.nurbs_knots = cur;
        }
        &mut self.nurbs_knots
    }

    /// Slides interior NURBS knot entries matching `old_u` to `new_u`, keeping the knot vector monotonic.
    pub fn move_nurbs_knot_at_u(&mut self, old_u: f32, new_u: f32) -> Option<f32> {
        let p = self.effective_nurbs_degree();
        self.ensure_custom_nurbs_knots();
        let len = self.nurbs_knots.len();
        if len <= 2 * p + 2 {
            return Option::None;
        }
        let u_min = self.nurbs_knots[p];
        let u_max = self.nurbs_knots[len - p - 1];
        if (old_u - u_min).abs() <= 1e-4 || (old_u - u_max).abs() <= 1e-4 {
            return Option::None;
        }
        let first_idx = self.nurbs_knots[p + 1..len - p - 1]
            .iter()
            .position(|&k| (k - old_u).abs() <= 1e-4)
            .map(|i| i + p + 1)?;
        let mut last_idx = first_idx;
        while last_idx + 1 < len - p - 1 && (self.nurbs_knots[last_idx + 1] - old_u).abs() <= 1e-4
        {
            last_idx += 1;
        }
        let lo_bound = (self.nurbs_knots[first_idx - 1] + 0.002).max(u_min + 0.002);
        let hi_bound = (self.nurbs_knots[last_idx + 1] - 0.002).min(u_max - 0.002);
        if lo_bound >= hi_bound {
            return Option::None;
        }
        let clamped_u = new_u.clamp(lo_bound, hi_bound);
        for slot in &mut self.nurbs_knots[first_idx..=last_idx] {
            *slot = clamped_u;
        }
        Some(clamped_u)
    }

    pub fn handle_mode_for(&self, pt_idx: usize) -> BezierHandleMode {
        self.handles
            .iter()
            .find(|h| h.point_idx == pt_idx)
            .map(|h| h.mode)
            .unwrap_or(BezierHandleMode::Auto)
    }

    pub fn handle_entry_mut(&mut self, pt_idx: usize) -> &mut PointBezierHandle {
        if let Some(pos) = self.handles.iter().position(|h| h.point_idx == pt_idx) {
            &mut self.handles[pos]
        } else {
            self.handles.push(PointBezierHandle {
                point_idx: pt_idx,
                mode: BezierHandleMode::Auto,
                in_offset: [0.0; 3],
                out_offset: [0.0; 3],
            });
            self.handles.last_mut().expect("just pushed handle")
        }
    }
}

/// Identifies any addressable curve edge inside a sketch (Curve Group, Chain, or Split Piece).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum EdgeTargetRef {
    Segment(u64),
    Chain(u64),
    SplitPiece { split_id: u64, piece_idx: usize },
}

impl EdgeTargetRef {
    pub fn label(self) -> String {
        match self {
            Self::Segment(id) => format!("Group #{id}"),
            Self::Chain(id) => format!("Chain #{id}"),
            Self::SplitPiece { split_id, piece_idx } => {
                format!("Split #{split_id}.{}", piece_idx + 1)
            }
        }
    }
}

/// Edge constraint keeping a grouped Trim/Split/Blend point permanently glued & slide-only along `target`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct EdgePin {
    pub target: EdgeTargetRef,
    /// Normalized arc-length parameter `[0.0, 1.0]` along the host curve.
    pub t: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ChainMode {
    #[default]
    Chain,
    Spline,
}

impl ChainMode {
    pub const ALL: &'static [Self] = &[Self::Chain, Self::Spline];
    pub const LABELS: &'static [&'static str] = &["Chain", "Spline"];

    pub fn label(self) -> &'static str {
        match self {
            Self::Chain => "Chain",
            Self::Spline => "Spline",
        }
    }
}

/// Group-of-Groups: **Chain** (joins mixed edges cleanly; auto-blends gaps when disconnected).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SketchChain {
    pub id: u64,
    /// Ordered member edges (legacy `segment_ids` migrated automatically when empty).
    pub segment_ids: Vec<u64>,
    pub member_refs: Vec<EdgeTargetRef>,
    pub mode: ChainMode,
    pub closed: bool,
    pub is_construction: bool,
    pub expanded: bool,
    /// Continuity order (`G^n`) used when auto-blending disconnected segments in `ChainMode::Chain`.
    pub blend_continuity: usize,
    /// Tangent lead distance (`m`) used when auto-blending disconnected segments.
    pub blend_distance: f32,
    pub auto_blend_gaps: bool,
    pub spline_handles: Vec<PointBezierHandle>,
}

impl SketchChain {
    pub fn effective_members(&self) -> Vec<EdgeTargetRef> {
        if !self.member_refs.is_empty() {
            self.member_refs.clone()
        } else {
            self.segment_ids
                .iter()
                .map(|&id| EdgeTargetRef::Segment(id))
                .collect()
        }
    }

    pub fn handle_mode_for(&self, pt_idx: usize) -> BezierHandleMode {
        self.spline_handles
            .iter()
            .find(|h| h.point_idx == pt_idx)
            .map(|h| h.mode)
            .unwrap_or(BezierHandleMode::Auto)
    }

    pub fn handle_entry_mut(&mut self, pt_idx: usize) -> &mut PointBezierHandle {
        if let Some(pos) = self.spline_handles.iter().position(|h| h.point_idx == pt_idx) {
            &mut self.spline_handles[pos]
        } else {
            self.spline_handles.push(PointBezierHandle {
                point_idx: pt_idx,
                mode: BezierHandleMode::Auto,
                in_offset: [0.0; 3],
                out_offset: [0.0; 3],
            });
            self.spline_handles.last_mut().expect("just pushed chain handle")
        }
    }
}

/// One cut mark on a split curve, supporting repeated multi-pass splitting.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SplitMark {
    pub point_idx: usize,
    /// Normalized parameter `t in (0.005, 0.995)` along the host curve.
    pub t: f32,
    /// True for off-edge / control points: draws thin dashed perpendicular guideline to edge and keeps point free.
    pub is_perpendicular: bool,
    /// True once user manually slides the split knot marker along the curve edge.
    pub manual_t: bool,
}

/// Top-level **Split** (splits a host Point Group curve across one or more marks into reusable sub-pieces).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SketchSplit {
    pub id: u64,
    pub host: Option<EdgeTargetRef>,
    pub marks: Vec<SplitMark>,
    /// Legacy fallback for old `.shred` archives; synced from `marks`.
    #[serde(default)]
    pub split_points: Vec<usize>,
    pub hidden_pieces: BTreeSet<usize>,
    pub expanded: bool,
}

impl SketchSplit {
    pub fn effective_marks(&self, point_pins: &BTreeMap<usize, EdgePin>, points: &[[f32; 3]], host_poly: &[Vec3]) -> Vec<SplitMark> {
        if !self.marks.is_empty() {
            return self.marks.clone();
        }
        self.split_points
            .iter()
            .filter_map(|&pi| {
                let raw_t = if let Some(pin) = point_pins.get(&pi) {
                    pin.t
                } else if let Some(&arr) = points.get(pi) {
                    closest_arc_t_on_polyline(host_poly, Vec3::from_array(arr)).0
                } else {
                    return Option::None;
                };
                Some(SplitMark {
                    point_idx: pi,
                    t: raw_t.clamp(0.005, 0.995),
                    is_perpendicular: !point_pins.contains_key(&pi),
                    manual_t: false,
                })
            })
            .collect()
    }
}

/// Legacy compatibility struct (ignored by UI/creation; kept only so old `.shred` files deserialize cleanly).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SketchTrim {
    pub id: u64,
    pub host: Option<EdgeTargetRef>,
    pub pt_a: usize,
    pub pt_b: usize,
    pub keep_inside: bool,
    pub expanded: bool,
}

/// Snapshot & live link to a curve edge residing in another Sketch (enables cross-sketch Blend curves).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExternalEdgeRef {
    pub sketch_uid: u64,
    pub sketch_name: String,
    pub target: Option<EdgeTargetRef>,
    pub cached_polyline: Vec<[f32; 3]>,
}

/// **Blend Curve** (`G^n` continuous bridge curve holding pure curve references + `0..1` endpoint parameters).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SketchBlend {
    pub id: u64,
    pub edge_a: Option<EdgeTargetRef>,
    pub edge_b: Option<EdgeTargetRef>,
    /// Optional external sketch edge reference on Side A (when bridging another sketch).
    #[serde(default)]
    pub ext_a: Option<ExternalEdgeRef>,
    /// Optional external sketch edge reference on Side B (when bridging another sketch).
    #[serde(default)]
    pub ext_b: Option<ExternalEdgeRef>,
    /// Normalized position `0.0..=1.0` (`0%..100%`) along `edge_a` (Endpoint 1 -> Endpoint 2).
    #[serde(alias = "param_a")]
    pub t_a: f32,
    /// Normalized position `0.0..=1.0` (`0%..100%`) along `edge_b` (Endpoint 1 -> Endpoint 2).
    #[serde(alias = "param_b")]
    pub t_b: f32,
    /// Sketch vertex index owning Blend Side A endpoint (always synced to `t_a` on Side A host).
    #[serde(default)]
    pub pt_a: Option<usize>,
    /// Sketch vertex index owning Blend Side B endpoint (always synced to `t_b` on Side B host).
    #[serde(default)]
    pub pt_b: Option<usize>,
    /// Geometric continuity order on Side A (`G^0 .. G^6`).
    #[serde(alias = "continuity_n")]
    pub continuity_a: usize,
    /// Geometric continuity order on Side B (`G^0 .. G^6`).
    pub continuity_b: usize,
    /// Signed tangent arm length on Side A (negative values produce an inverse blend).
    #[serde(alias = "blend_distance")]
    pub length_a: f32,
    /// Signed tangent arm length on Side B (negative values produce an inverse blend).
    pub length_b: f32,
    pub flip_a: bool,
    pub flip_b: bool,
    pub is_construction: bool,
    pub expanded: bool,
}

impl Default for SketchBlend {
    fn default() -> Self {
        Self {
            id: 0,
            edge_a: Option::None,
            edge_b: Option::None,
            ext_a: Option::None,
            ext_b: Option::None,
            t_a: 1.0,
            t_b: 0.0,
            pt_a: Option::None,
            pt_b: Option::None,
            continuity_a: 2,
            continuity_b: 2,
            length_a: 0.45,
            length_b: 0.45,
            flip_a: false,
            flip_b: false,
            is_construction: false,
            expanded: false,
        }
    }
}

/// Anchor point referenced by parametric constraints (`Point(idx)` in active sketch, World Origin, or active Plane Local Origin).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub enum ConstraintAnchor {
    Point(usize),
    WorldOrigin,
    PlaneOrigin,
}

impl Default for ConstraintAnchor {
    fn default() -> Self {
        Self::Point(0)
    }
}

impl From<usize> for ConstraintAnchor {
    fn from(idx: usize) -> Self {
        Self::Point(idx)
    }
}

impl ConstraintAnchor {
    pub fn point_idx(self) -> Option<usize> {
        match self {
            Self::Point(i) => Some(i),
            Self::WorldOrigin | Self::PlaneOrigin => Option::None,
        }
    }

    pub fn is_origin(self) -> bool {
        matches!(self, Self::WorldOrigin | Self::PlaneOrigin)
    }

    pub fn short_label(self) -> String {
        match self {
            Self::Point(i) => format!("Pt {}", i + 1),
            Self::WorldOrigin => "Origin".to_owned(),
            Self::PlaneOrigin => "Local Origin".to_owned(),
        }
    }

    pub fn remap_after_remove(self, remap: &[Option<usize>]) -> Option<Self> {
        match self {
            Self::Point(i) => remap.get(i).copied().flatten().map(Self::Point),
            Self::WorldOrigin | Self::PlaneOrigin => Some(self),
        }
    }

    pub fn remap_after_merge(self, keep_idx: usize, drop_idx: usize) -> Self {
        match self {
            Self::Point(i) if i == drop_idx => Self::Point(keep_idx),
            other => other,
        }
    }
}

impl<'de> Deserialize<'de> for ConstraintAnchor {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct AnchorVisitor;
        impl<'de> Visitor<'de> for AnchorVisitor {
            type Value = ConstraintAnchor;

            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a point index, 'WorldOrigin', 'PlaneOrigin', or { Point: index }")
            }

            fn visit_u64<E: de::Error>(self, v: u64) -> Result<Self::Value, E> {
                Ok(ConstraintAnchor::Point(v as usize))
            }

            fn visit_i64<E: de::Error>(self, v: i64) -> Result<Self::Value, E> {
                Ok(ConstraintAnchor::Point(v.max(0) as usize))
            }

            fn visit_str<E: de::Error>(self, v: &str) -> Result<Self::Value, E> {
                match v {
                    "WorldOrigin" => Ok(ConstraintAnchor::WorldOrigin),
                    "PlaneOrigin" => Ok(ConstraintAnchor::PlaneOrigin),
                    _ => Err(E::unknown_variant(v, &["Point", "WorldOrigin", "PlaneOrigin"])),
                }
            }

            fn visit_map<M: MapAccess<'de>>(self, mut map: M) -> Result<Self::Value, M::Error> {
                let mut out = Option::None;
                while let Some(key) = map.next_key::<String>()? {
                    if key == "Point" {
                        let idx: usize = map.next_value()?;
                        out = Some(ConstraintAnchor::Point(idx));
                    } else {
                        let _: de::IgnoredAny = map.next_value()?;
                    }
                }
                out.ok_or_else(|| de::Error::missing_field("Point"))
            }
        }
        deserializer.deserialize_any(AnchorVisitor)
    }
}

/// Reference workplane context for orthographic constraints & view filtering.
/// Matches canonical CAD orthographic axes:
/// - `XY` (Top/Bottom): Normal = `+Z` (Blue)
/// - `YZ` (Right/Left): Normal = `+X` (Red)
/// - `XZ` (Front/Back): Normal = `+Y` (Green)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum WorkplaneKind {
    #[default]
    Free3D,
    XY,
    YZ,
    XZ,
}

impl WorkplaneKind {
    pub fn normal(self) -> Vec3 {
        match self {
            Self::Free3D | Self::XY => Vec3::Z,
            Self::YZ => Vec3::X,
            Self::XZ => Vec3::Y,
        }
    }

    pub fn from_support(support: &SketchPlaneSupport) -> Self {
        match support {
            SketchPlaneSupport::XY => Self::XY,
            SketchPlaneSupport::YZ => Self::YZ,
            SketchPlaneSupport::XZ => Self::XZ,
            SketchPlaneSupport::None3D | SketchPlaneSupport::CustomPlane { .. } => Self::Free3D,
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Free3D => "3D",
            Self::XY => "XY",
            Self::YZ => "YZ",
            Self::XZ => "XZ",
        }
    }

    pub fn view_pair_label(self) -> &'static str {
        match self {
            Self::Free3D => "3D View",
            Self::XY => "XY (Top/Bottom)",
            Self::YZ => "YZ (Right/Left)",
            Self::XZ => "XZ (Front/Back)",
        }
    }

    /// Returns which world axes `(X, Y, Z)` are parallel / visible in this workplane.
    pub fn visible_world_axes(self) -> [bool; 3] {
        match self {
            Self::Free3D => [true, true, true],
            Self::XY => [true, true, false],
            Self::YZ => [false, true, true],
            Self::XZ => [true, false, true],
        }
    }

    /// sRGB color matching the main viewport axis colors (Blue=XY/Z, Red=YZ/X, Green=XZ/Y, Cyan=3D).
    pub fn color_rgb(self) -> [f32; 3] {
        match self {
            Self::XY => [0.14, 0.48, 0.90],
            Self::YZ => [0.84, 0.20, 0.22],
            Self::XZ => [0.12, 0.68, 0.34],
            Self::Free3D => [0.24, 0.88, 0.98],
        }
    }
}

/// Selects a single distance mode/axis channel for orthographic constraining.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DistanceAxisFilter {
    Direct,
    X,
    Y,
    Z,
}

/// Scalar channel of a parametric constraint (for instancing/referencing via Dropper).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ConstraintChannel {
    #[default]
    Direct,
    X,
    Y,
    Z,
    Angle,
}

impl ConstraintChannel {
    pub fn short_label(self) -> &'static str {
        match self {
            Self::Direct => "Dist",
            Self::X => "X",
            Self::Y => "Y",
            Self::Z => "Z",
            Self::Angle => "Ang",
        }
    }
}

/// Reference linking one constraint scalar value to another constraint's live or target value
/// (optionally negated `= -d` for mirror symmetry).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ConstraintValueRef {
    pub source_id: u64,
    pub source_channel: ConstraintChannel,
    #[serde(default)]
    pub negated: bool,
}

/// Normalizes any angle in degrees cleanly into `[0.0, 360.0)` (`360 -> 0`, `670 -> 310`, `-30 -> 330`).
pub fn normalize_angle_360(deg: f32) -> f32 {
    if !deg.is_finite() {
        return 0.0;
    }
    let mut a = deg.rem_euclid(360.0);
    if (a - 360.0).abs() < 1e-4 || a.abs() < 1e-4 {
        a = 0.0;
    }
    a
}

/// Axis channel used by Global/Local Axis & Gridline `EdgeFixTarget` constraints.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ConstraintAxisRef {
    X,
    Y,
    Z,
}

impl ConstraintAxisRef {
    pub fn short_label(self, is_local: bool) -> &'static str {
        if is_local {
            match self {
                Self::X => "Local X (U)",
                Self::Y => "Local Y (V)",
                Self::Z => "Local N",
            }
        } else {
            match self {
                Self::X => "World X",
                Self::Y => "World Y",
                Self::Z => "World Z",
            }
        }
    }
}

/// Target object referenced by bilateral `PointOnObject` (Edge Fix), `Tangent`, `Symmetry`, or `Equal` constraints.
/// Supports straight edges, curves (Circle/Ellipse/Arc/Bezier/Spline), Split pieces,
/// Global Axes, Local Datum Axes, and Global or Local Datum Gridlines.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum EdgeFixTarget {
    /// A specific straight sub-edge (`point_indices[edge_idx] -> point_indices[next]`) of a polyline/polygon/line.
    SegmentEdge {
        seg_id: u64,
        edge_idx: usize,
    },
    /// An entire curve segment (Circle, Ellipse, Arc, Bezier, BSpline, Line, or Polyline).
    CurveSegment(u64),
    /// A specific sub-piece of a Split curve.
    SplitPiece {
        split_id: u64,
        piece_idx: usize,
    },
    /// Infinite Global World Axis passing through `(0, 0, 0)` along `X`, `Y`, or `Z`.
    GlobalAxis(ConstraintAxisRef),
    /// Infinite Local Datum Plane Axis passing through Datum Origin along `Local X (U)` or `Local Y (V)`.
    LocalDatumAxis(ConstraintAxisRef),
    /// A Global or Local Datum Gridline (`slide_axis` is the free sliding direction; `offset_a`/`offset_b` fix the perpendicular gridline coordinates).
    GridLine {
        is_local: bool,
        slide_axis: ConstraintAxisRef,
        offset_a: f32,
        #[serde(default)]
        offset_b: f32,
    },
}

impl EdgeFixTarget {
    pub fn approx_eq(self, other: Self) -> bool {
        match (self, other) {
            (
                Self::SegmentEdge {
                    seg_id: s1,
                    edge_idx: e1,
                },
                Self::SegmentEdge {
                    seg_id: s2,
                    edge_idx: e2,
                },
            ) => s1 == s2 && e1 == e2,
            (Self::CurveSegment(a), Self::CurveSegment(b)) => a == b,
            (
                Self::SplitPiece {
                    split_id: s1,
                    piece_idx: p1,
                },
                Self::SplitPiece {
                    split_id: s2,
                    piece_idx: p2,
                },
            ) => s1 == s2 && p1 == p2,
            (Self::GlobalAxis(a), Self::GlobalAxis(b)) => a == b,
            (Self::LocalDatumAxis(a), Self::LocalDatumAxis(b)) => a == b,
            (
                Self::GridLine {
                    is_local: l1,
                    slide_axis: a1,
                    offset_a: oa1,
                    offset_b: ob1,
                },
                Self::GridLine {
                    is_local: l2,
                    slide_axis: a2,
                    offset_a: oa2,
                    offset_b: ob2,
                },
            ) => l1 == l2 && a1 == a2 && (oa1 - oa2).abs() < 1e-4 && (ob1 - ob2).abs() < 1e-4,
            _ => false,
        }
    }
}

/// High-level FreeCAD Sketcher solver status.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SketchSolverState {
    #[default]
    UnderConstrained,
    FullyConstrained,
    OverConstrained,
    Conflicting,
}

/// Per-vertex constraint satisfaction / DOF status for FreeCAD-style viewport coloring.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PointConstraintStatus {
    #[default]
    Free,
    FullyConstrained,
    Conflicting,
}

/// Live DOF and conflict diagnostics produced by the Levenberg-Marquardt solver.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SketchSolverDiagnostics {
    pub dof: usize,
    pub total_vars: usize,
    pub constraint_rank: usize,
    pub state: SketchSolverState,
    pub point_status: Vec<PointConstraintStatus>,
    pub conflicting_constraint_ids: Vec<u64>,
    pub redundant_constraint_ids: Vec<u64>,
}

/// Parametric geometric constraint kind inside a Sketch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SketchConstraintKind {
    #[default]
    Distance,
    Angle,
    Fixed,
    /// Point-to-point or point-to-origin parametric Coincident (`P_a == P_b`, absorbs Merge `M`).
    Coincident,
    /// Bilateral Edge Fix / Point-on-Object: `pt_a` slides over `edge_target` (edge, curve, global/local axis, or gridline)
    /// while off-axis dragging moves the host geometry; multiple `PointOnObject` constraints lock live intersections.
    PointOnObject,
    /// Local Horizontal alignment (`(P_b - P_a) · V_local == 0` on Datum Plane or active 3D triad plane).
    Horizontal,
    /// Local Vertical alignment (`(P_b - P_a) · U_local == 0` on Datum Plane or active 3D triad plane).
    Vertical,
    /// Parallelism between segment `(pt_a -> pt_b)` and `(pt_c -> pt_d)`.
    Parallel,
    /// Perpendicularity between segment `(pt_a -> pt_b)` and `(pt_c -> pt_d)`.
    Perpendicular,
    /// Smooth geometric tangency between line+curve, curve+curve, or circle+circle (`edge_target` & `edge_target_b`).
    Tangent,
    /// Midpoint symmetry (`pt_a`, `pt_b` symmetric around center `pt_c`) or mirror symmetry across `edge_target` / `pt_c..pt_d`.
    Symmetry,
    /// Equal length between two segments `(pt_a..pt_b)` & `(pt_c..pt_d)` or equal radius between two circles/arcs (`edge_target` & `edge_target_b`).
    Equal,
}

impl SketchConstraintKind {
    pub fn is_geometric(self) -> bool {
        !matches!(self, Self::Distance | Self::Angle | Self::Fixed)
    }

    pub fn glyph(self) -> &'static str {
        match self {
            Self::Distance => "D",
            Self::Angle => "∠",
            Self::Fixed => "Fix",
            Self::Coincident => "⊙",
            Self::PointOnObject => "EF",
            Self::Horizontal => "H",
            Self::Vertical => "V",
            Self::Parallel => "//",
            Self::Perpendicular => "⊥",
            Self::Tangent => "T",
            Self::Symmetry => "><",
            Self::Equal => "=",
        }
    }

    pub fn short_name(self) -> &'static str {
        match self {
            Self::Distance => "Distance",
            Self::Angle => "Angle",
            Self::Fixed => "Lock",
            Self::Coincident => "Coincident",
            Self::PointOnObject => "Edge Fix",
            Self::Horizontal => "Horizontal",
            Self::Vertical => "Vertical",
            Self::Parallel => "Parallel",
            Self::Perpendicular => "Perpendicular",
            Self::Tangent => "Tangent",
            Self::Symmetry => "Symmetry",
            Self::Equal => "Equal",
        }
    }
}

/// Unified parametric sketch constraint covering:
/// - **Distance / Radii / Local X-Y-Z delta** (`pt_a` <-> `pt_b`)
/// - **Angle (`0..360°`, conjugate invert)** (`pt_a` -> corner `pt_b` -> `pt_c`, or 4-pt)
/// - **Fixed Position Lock** (`pt_a` pinned to `fixed_pos`)
/// - **FreeCAD Geometric Constraints**: `Coincident`, `PointOnObject` (Edge Fix), `Horizontal`, `Vertical`,
///   `Parallel`, `Perpendicular`, `Tangent`, `Symmetry`, `Equal`
/// - **Scalar instancing / referencing** via Dropper (`ref_direct`, `ref_x`, `ref_y`, `ref_z`, `ref_angle`)
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SketchConstraint {
    pub id: u64,
    pub kind: SketchConstraintKind,
    pub pt_a: ConstraintAnchor,
    pub pt_b: ConstraintAnchor,
    pub pt_c: Option<ConstraintAnchor>,
    /// Optional 4th anchor (`pt_c -> pt_d`) for 4-point Angle, Parallel, Perpendicular, Symmetry, or Equal.
    #[serde(default)]
    pub pt_d: Option<ConstraintAnchor>,
    /// Primary object target for `PointOnObject` (Edge Fix), `Tangent`, `Symmetry` (mirror line/axis), or `Equal` (circle/arc).
    #[serde(default)]
    pub edge_target: Option<EdgeFixTarget>,
    /// Secondary object target for `Tangent` or `Equal` between two curves/edges.
    #[serde(default)]
    pub edge_target_b: Option<EdgeFixTarget>,
    /// Bound orthographic reference workplane (`XY` Blue, `YZ` Red, `XZ` Green, or `Free3D`).
    #[serde(default)]
    pub workplane: WorkplaneKind,
    /// True = constrain Euclidean distance `target_direct`; False = constrain enabled X/Y/Z axis deltas (local plane axes when attached to a plane).
    pub direct: bool,
    pub enable_x: bool,
    pub enable_y: bool,
    pub enable_z: bool,
    pub target_x: f32,
    pub target_y: f32,
    pub target_z: f32,
    pub target_direct: f32,
    pub target_angle_deg: f32,
    /// When true on Angle constraints, measures CW (opposite sweep direction) instead of CCW around reference normal.
    #[serde(default)]
    pub inverted: bool,
    /// Reference plane normal captured at creation for deterministic 3D `0..360°` orientation.
    #[serde(default)]
    pub ref_normal: Option<[f32; 3]>,
    /// Locked 3D coordinate when `kind == SketchConstraintKind::Fixed`.
    #[serde(default)]
    pub fixed_pos: [f32; 3],
    /// Optional perpendicular offset distance for Distance dimension bar (`None` = automatic).
    #[serde(default)]
    pub dim_offset: Option<f32>,
    /// Optional driver reference links per channel (`Dropper` instancing).
    #[serde(default)]
    pub ref_direct: Option<ConstraintValueRef>,
    #[serde(default)]
    pub ref_x: Option<ConstraintValueRef>,
    #[serde(default)]
    pub ref_y: Option<ConstraintValueRef>,
    #[serde(default)]
    pub ref_z: Option<ConstraintValueRef>,
    #[serde(default)]
    pub ref_angle: Option<ConstraintValueRef>,
    /// When true, displays 3D dimension/angle readout cleanly without solving/constraining vertices.
    pub is_reference: bool,
    #[serde(default)]
    pub expanded: bool,
}

impl Default for SketchConstraint {
    fn default() -> Self {
        Self {
            id: 0,
            kind: SketchConstraintKind::Distance,
            pt_a: ConstraintAnchor::Point(0),
            pt_b: ConstraintAnchor::Point(0),
            pt_c: Option::None,
            pt_d: Option::None,
            edge_target: Option::None,
            edge_target_b: Option::None,
            workplane: WorkplaneKind::Free3D,
            direct: true,
            enable_x: true,
            enable_y: true,
            enable_z: false,
            target_x: 0.0,
            target_y: 0.0,
            target_z: 0.0,
            target_direct: 1.0,
            target_angle_deg: 90.0,
            inverted: false,
            ref_normal: Option::None,
            fixed_pos: [0.0; 3],
            dim_offset: Option::None,
            ref_direct: Option::None,
            ref_x: Option::None,
            ref_y: Option::None,
            ref_z: Option::None,
            ref_angle: Option::None,
            is_reference: false,
            expanded: false,
        }
    }
}

impl SketchConstraint {
    /// Returns true if this constraint is visible & interactive inside `view_wp`.
    /// Free 3D (`Free3D`), Datum Planes, and all geometric constraints stay visible across views.
    pub fn is_visible_in_workplane(&self, view_wp: WorkplaneKind, in_planar_support: bool) -> bool {
        if view_wp == WorkplaneKind::Free3D || in_planar_support {
            return true;
        }
        match self.kind {
            SketchConstraintKind::Fixed
            | SketchConstraintKind::Coincident
            | SketchConstraintKind::PointOnObject
            | SketchConstraintKind::Horizontal
            | SketchConstraintKind::Vertical
            | SketchConstraintKind::Parallel
            | SketchConstraintKind::Perpendicular
            | SketchConstraintKind::Tangent
            | SketchConstraintKind::Symmetry
            | SketchConstraintKind::Equal => true,
            SketchConstraintKind::Distance => {
                if self.direct {
                    self.workplane == WorkplaneKind::Free3D || self.workplane == view_wp
                } else {
                    let vis = view_wp.visible_world_axes();
                    (self.enable_x && vis[0])
                        || (self.enable_y && vis[1])
                        || (self.enable_z && vis[2])
                }
            }
            SketchConstraintKind::Angle => {
                self.workplane == WorkplaneKind::Free3D || self.workplane == view_wp
            }
        }
    }

    /// Returns the color-coded workplane associated with this constraint.
    pub fn effective_workplane(&self, support: &SketchPlaneSupport) -> WorkplaneKind {
        if self.workplane != WorkplaneKind::Free3D {
            return self.workplane;
        }
        let s_wp = WorkplaneKind::from_support(support);
        if s_wp != WorkplaneKind::Free3D {
            return s_wp;
        }
        if self.kind == SketchConstraintKind::Distance && !self.direct {
            match (self.enable_x, self.enable_y, self.enable_z) {
                (true, _, false) if self.enable_y => return WorkplaneKind::XY,
                (false, true, true) => return WorkplaneKind::YZ,
                (true, false, true) => return WorkplaneKind::XZ,
                _ => {}
            }
        }
        WorkplaneKind::Free3D
    }

    /// sRGB constraint color: distinct FreeCAD-inspired colors for geometric glyphs,
    /// matching main viewport X/Y/Z axis colors for single-axis Distances.
    pub fn constraint_color_rgb(&self, support: &SketchPlaneSupport) -> [f32; 3] {
        match self.kind {
            SketchConstraintKind::Horizontal => return [0.91, 0.28, 0.28],
            SketchConstraintKind::Vertical => return [0.22, 0.78, 0.42],
            SketchConstraintKind::Coincident => return [0.96, 0.65, 0.14],
            SketchConstraintKind::PointOnObject => return [0.16, 0.80, 0.92],
            SketchConstraintKind::Parallel => return [0.36, 0.66, 0.98],
            SketchConstraintKind::Perpendicular => return [0.88, 0.36, 0.80],
            SketchConstraintKind::Tangent => return [0.98, 0.48, 0.22],
            SketchConstraintKind::Symmetry => return [0.68, 0.44, 0.96],
            SketchConstraintKind::Equal => return [0.94, 0.78, 0.20],
            SketchConstraintKind::Fixed => return [0.46, 0.64, 0.94],
            SketchConstraintKind::Distance if !self.direct => {
                match (self.enable_x, self.enable_y, self.enable_z) {
                    (true, false, false) => return [0.84, 0.20, 0.22],
                    (false, true, false) => return [0.12, 0.68, 0.34],
                    (false, false, true) => return [0.14, 0.48, 0.90],
                    _ => {}
                }
            }
            _ => {}
        }
        self.effective_workplane(support).color_rgb()
    }

    pub fn ref_for_channel(&self, ch: ConstraintChannel) -> Option<ConstraintValueRef> {
        match ch {
            ConstraintChannel::Direct => self.ref_direct,
            ConstraintChannel::X => self.ref_x,
            ConstraintChannel::Y => self.ref_y,
            ConstraintChannel::Z => self.ref_z,
            ConstraintChannel::Angle => self.ref_angle,
        }
    }

    pub fn set_ref_for_channel(&mut self, ch: ConstraintChannel, r: Option<ConstraintValueRef>) {
        match ch {
            ConstraintChannel::Direct => self.ref_direct = r,
            ConstraintChannel::X => self.ref_x = r,
            ConstraintChannel::Y => self.ref_y = r,
            ConstraintChannel::Z => self.ref_z = r,
            ConstraintChannel::Angle => self.ref_angle = r,
        }
    }

    pub fn target_for_channel(&self, ch: ConstraintChannel) -> f32 {
        match ch {
            ConstraintChannel::Direct => self.target_direct,
            ConstraintChannel::X => self.target_x,
            ConstraintChannel::Y => self.target_y,
            ConstraintChannel::Z => self.target_z,
            ConstraintChannel::Angle => self.target_angle_deg,
        }
    }
}

/// Reflection symmetry plane specification for Mirrored Sketches.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum MirrorPlaneSpec {
    XY,
    YZ,
    XZ,
    CustomPlane {
        plane_name: String,
        origin: [f32; 3],
        normal: [f32; 3],
        #[serde(default)]
        plane_uid: Option<u64>,
    },
}

impl MirrorPlaneSpec {
    pub fn origin_normal(&self) -> (Vec3, Vec3) {
        match self {
            Self::XY => (Vec3::ZERO, Vec3::Z),
            Self::YZ => (Vec3::ZERO, Vec3::X),
            Self::XZ => (Vec3::ZERO, Vec3::Y),
            Self::CustomPlane { origin, normal, .. } => (
                Vec3::from_array(*origin),
                Vec3::from_array(*normal)
                    .try_normalize()
                    .unwrap_or(Vec3::Z),
            ),
        }
    }

    pub fn mirror_point(&self, p: Vec3) -> Vec3 {
        let (o, n) = self.origin_normal();
        p - 2.0 * (p - o).dot(n) * n
    }

    pub fn mirror_vector(&self, v: Vec3) -> Vec3 {
        let (_, n) = self.origin_normal();
        v - 2.0 * v.dot(n) * n
    }

    pub fn short_label(&self) -> String {
        match self {
            Self::XY => "XY".to_owned(),
            Self::YZ => "YZ".to_owned(),
            Self::XZ => "XZ".to_owned(),
            Self::CustomPlane { plane_name, .. } => plane_name.clone(),
        }
    }
}

/// Parametric mirror relationship when a Sketch mirrors another source Sketch.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SketchMirrorSpec {
    #[serde(default)]
    pub source_uid: u64,
    pub plane: MirrorPlaneSpec,
    #[serde(default = "default_true_flag")]
    pub dependent: bool,
}

/// Corner join behavior when offsetting or thickening sketch curves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum OffsetCornerStyle {
    #[default]
    Sharp,
    Arc,
}

/// Top-level Sketch data: planar support, vertex pool, pinned edge constraints,
/// Curve Groups (Level 1), Group-of-Groups operators (`Chain`, `Split`, `Trim`, `Blend`),
/// and Parametric Constraints (`Distance`, `Angle`).
#[derive(Component, Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SketchData {
    pub support: SketchPlaneSupport,
    pub points: Vec<[f32; 3]>,
    pub point_weights: Vec<f32>,
    /// Edge constraints locking grouped Split / Trim / Blend vertices slide-only along host curves.
    pub point_pins: BTreeMap<usize, EdgePin>,
    pub segments: Vec<CurveSegment>,
    pub chains: Vec<SketchChain>,
    pub splits: Vec<SketchSplit>,
    pub trims: Vec<SketchTrim>,
    pub blends: Vec<SketchBlend>,
    pub constraints: Vec<SketchConstraint>,
    pub next_segment_id: u64,
    #[serde(default)]
    pub mirror_source: Option<SketchMirrorSpec>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandleTarget {
    Segment(u64),
    Chain(u64),
    SplitPiece { split_id: u64, piece_idx: usize },
    Trim(u64),
    Blend(u64),
}

#[derive(Clone, Debug)]
pub struct EvaluatedCurveEntry {
    pub target: HandleTarget,
    pub kind: CurvePrimitiveKind,
    pub is_construction: bool,
    pub point_indices: Vec<usize>,
    pub polyline: Vec<Vec3>,
}

impl SketchData {
    pub fn alloc_id(&mut self) -> u64 {
        let max_seg = self.segments.iter().map(|s| s.id + 1).max().unwrap_or(0);
        let max_ch = self.chains.iter().map(|c| c.id + 1).max().unwrap_or(0);
        let max_sp = self.splits.iter().map(|s| s.id + 1).max().unwrap_or(0);
        let max_tr = self.trims.iter().map(|t| t.id + 1).max().unwrap_or(0);
        let max_bl = self.blends.iter().map(|b| b.id + 1).max().unwrap_or(0);
        let max_cn = self.constraints.iter().map(|c| c.id + 1).max().unwrap_or(0);
        let id = self
            .next_segment_id
            .max(max_seg)
            .max(max_ch)
            .max(max_sp)
            .max(max_tr)
            .max(max_bl)
            .max(max_cn);
        self.next_segment_id = id + 1;
        id
    }

    pub fn is_empty(&self) -> bool {
        self.points.is_empty() && self.blends.is_empty() && self.segments.is_empty()
    }

    pub fn vec3_points(&self) -> Vec<Vec3> {
        self.points.iter().map(|p| Vec3::from_array(*p)).collect()
    }

    pub fn point_weight(&self, idx: usize) -> f32 {
        self.point_weights.get(idx).copied().unwrap_or(1.0)
    }

    pub fn set_point_weight(&mut self, idx: usize, weight: f32) {
        if idx >= self.points.len() {
            return;
        }
        let w = weight.clamp(0.05, 50.0);
        if self.point_weights.len() < self.points.len() {
            self.point_weights.resize(self.points.len(), 1.0);
        }
        self.point_weights[idx] = w;
        for seg in &mut self.segments {
            if seg.weights.len() != seg.point_indices.len() {
                seg.weights = seg
                    .point_indices
                    .iter()
                    .map(|&pi| self.point_weights.get(pi).copied().unwrap_or(1.0))
                    .collect();
            }
            for (pos, &pi) in seg.point_indices.iter().enumerate() {
                if pi == idx {
                    seg.weights[pos] = w;
                }
            }
        }
    }

    pub fn add_point(&mut self, world_pt: Vec3) -> usize {
        let p = self.support.project_point(world_pt);
        let idx = self.points.len();
        self.points.push(p.to_array());
        if self.point_weights.len() < idx {
            self.point_weights.resize(idx, 1.0);
        }
        self.point_weights.push(1.0);
        idx
    }

    pub fn project_selected_points(&mut self, selected: &[usize]) {
        for &idx in selected {
            if !self.point_pins.contains_key(&idx)
                && let Some(slot) = self.points.get_mut(idx)
            {
                let projected = self.support.project_point(Vec3::from_array(*slot));
                *slot = projected.to_array();
            }
        }
    }

    pub fn project_all_points(&mut self) {
        for (idx, slot) in self.points.iter_mut().enumerate() {
            if !self.point_pins.contains_key(&idx) {
                let projected = self.support.project_point(Vec3::from_array(*slot));
                *slot = projected.to_array();
            }
        }
    }

    pub fn is_point_pinned(&self, idx: usize) -> bool {
        self.point_pins.contains_key(&idx)
    }

    /// Evaluates the raw un-trimmed/un-split geometry of an addressable curve target.
    pub fn evaluate_target_raw_polyline(
        &self,
        target: EdgeTargetRef,
        fallback_normal: Vec3,
        world_per_px: f32,
    ) -> Vec<Vec3> {
        let pts = self.vec3_points();
        let n = self
            .support
            .frame()
            .map(|(_, _, _, norm)| norm)
            .unwrap_or(fallback_normal);
        let mut cache = HashMap::new();
        self.evaluate_target_raw_polyline_cached(target, &pts, n, world_per_px, &mut cache, 0)
    }

    pub(crate) fn evaluate_target_raw_polyline_cached(
        &self,
        target: EdgeTargetRef,
        pts: &[Vec3],
        n: Vec3,
        world_per_px: f32,
        cache: &mut HashMap<EdgeTargetRef, Vec<Vec3>>,
        depth: usize,
    ) -> Vec<Vec3> {
        if let Some(cached) = cache.get(&target) {
            return cached.clone();
        }
        if depth > 16 {
            return Vec::new();
        }
        let out = match target {
            EdgeTargetRef::Segment(sid) => self
                .segments
                .iter()
                .find(|s| s.id == sid)
                .map(|s| evaluate_curve_segment_adaptive(pts, s, n, world_per_px))
                .unwrap_or_default(),
            EdgeTargetRef::Chain(cid) => {
                if let Some(ch) = self.chains.iter().find(|c| c.id == cid) {
                    if ch.mode == ChainMode::Spline {
                        if let Some(ordered_pts) = self.chain_ordered_points(ch.id, pts)
                            && ordered_pts.len() >= 2
                        {
                            let weights = ordered_pts.iter().map(|&pi| self.point_weight(pi)).collect();
                            let synthetic = CurveSegment {
                                id: ch.id,
                                kind: if ordered_pts.len() == 2 {
                                    CurvePrimitiveKind::Line
                                } else {
                                    CurvePrimitiveKind::BezierHandles
                                },
                                point_indices: ordered_pts,
                                closed: ch.closed,
                                is_construction: ch.is_construction,
                                weights,
                                handles: ch.spline_handles.clone(),
                                ..Default::default()
                            };
                            evaluate_curve_segment_adaptive(pts, &synthetic, n, world_per_px)
                        } else {
                            Vec::new()
                        }
                    } else {
                        self.evaluate_joined_chain_polyline_cached(
                            ch,
                            pts,
                            n,
                            world_per_px,
                            cache,
                            depth + 1,
                        )
                    }
                } else {
                    Vec::new()
                }
            }
            EdgeTargetRef::SplitPiece { split_id, piece_idx } => {
                if let Some(sp) = self.splits.iter().find(|s| s.id == split_id)
                    && let Some(host) = sp.host
                {
                    let host_poly = self.evaluate_target_raw_polyline_cached(
                        host,
                        pts,
                        n,
                        world_per_px,
                        cache,
                        depth + 1,
                    );
                    let spans = self.split_intervals_for(sp, &host_poly);
                    spans
                        .get(piece_idx)
                        .map(|&(t0, t1)| slice_polyline_arc(&host_poly, t0, t1))
                        .unwrap_or_default()
                } else {
                    Vec::new()
                }
            }
        };
        cache.insert(target, out.clone());
        out
    }

    fn target_uses_point(&self, target: EdgeTargetRef, pt_idx: usize) -> bool {
        match target {
            EdgeTargetRef::Segment(sid) => self
                .segments
                .iter()
                .find(|s| s.id == sid)
                .is_some_and(|s| s.point_indices.contains(&pt_idx)),
            EdgeTargetRef::Chain(cid) => self
                .chains
                .iter()
                .find(|c| c.id == cid)
                .is_some_and(|c| {
                    c.effective_members()
                        .iter()
                        .any(|&m| self.target_uses_point(m, pt_idx))
                }),
            EdgeTargetRef::SplitPiece { split_id, .. } => self
                .splits
                .iter()
                .find(|s| s.id == split_id)
                .is_some_and(|s| s.host.is_some_and(|h| self.target_uses_point(h, pt_idx))),
        }
    }

    pub fn is_target_closed(&self, target: EdgeTargetRef) -> bool {
        match self.canonical_split_host(target) {
            EdgeTargetRef::Segment(sid) => self
                .segments
                .iter()
                .find(|s| s.id == sid)
                .is_some_and(|s| {
                    s.closed
                        || matches!(
                            s.kind,
                            CurvePrimitiveKind::Circle | CurvePrimitiveKind::Ellipse
                        )
                }),
            EdgeTargetRef::Chain(cid) => self
                .chains
                .iter()
                .find(|c| c.id == cid)
                .is_some_and(|c| c.closed),
            EdgeTargetRef::SplitPiece { .. } => false,
        }
    }

    pub fn split_piece_count(&self, sp: &SketchSplit) -> usize {
        let mark_count = sp.marks.len().max(sp.split_points.len());
        let closed = sp.host.is_some_and(|h| self.is_target_closed(h));
        if closed && mark_count >= 1 {
            mark_count
        } else {
            mark_count + 1
        }
    }

    pub fn split_intervals_for(&self, sp: &SketchSplit, host_poly: &[Vec3]) -> Vec<(f32, f32)> {
        let closed = sp.host.is_some_and(|h| self.is_target_closed(h));
        let mut ts: Vec<f32> = sp
            .effective_marks(&self.point_pins, &self.points, host_poly)
            .into_iter()
            .map(|m| {
                if closed {
                    let r = m.t.rem_euclid(1.0);
                    if r > 0.999 { 0.0 } else { r }
                } else {
                    m.t.clamp(0.002, 0.998)
                }
            })
            .collect();
        ts.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        ts.dedup_by(|a, b| (*a - *b).abs() < 1e-4);
        if closed && !ts.is_empty() {
            let mut out = Vec::with_capacity(ts.len());
            for i in 0..ts.len() {
                let a = ts[i];
                let b = if i + 1 < ts.len() {
                    ts[i + 1]
                } else {
                    ts[0] + 1.0
                };
                out.push((a, b));
            }
            return out;
        }
        let mut out = Vec::with_capacity(ts.len() + 1);
        let mut prev = 0.0_f32;
        for t in ts {
            out.push((prev, t));
            prev = t;
        }
        out.push((prev, 1.0));
        out
    }

    fn remap_hidden_pieces_for(
        closed: bool,
        old_ts: &[f32],
        old_hidden: &BTreeSet<usize>,
        new_ts: &[f32],
    ) -> BTreeSet<usize> {
        if old_hidden.is_empty() {
            return BTreeSet::new();
        }
        let intervals_from_ts = |ts: &[f32]| -> Vec<(f32, f32)> {
            if closed && !ts.is_empty() {
                return (0..ts.len())
                    .map(|i| {
                        let a = ts[i];
                        let b = if i + 1 < ts.len() { ts[i + 1] } else { ts[0] + 1.0 };
                        (a, b)
                    })
                    .collect();
            }
            let mut out = Vec::with_capacity(ts.len() + 1);
            let mut prev = 0.0_f32;
            for &t in ts {
                out.push((prev, t));
                prev = t;
            }
            out.push((prev, 1.0));
            out
        };
        let old_ivs = intervals_from_ts(old_ts);
        let new_ivs = intervals_from_ts(new_ts);
        let mut next_hidden = BTreeSet::new();
        for (new_idx, &(a, b)) in new_ivs.iter().enumerate() {
            let mid = (a + b) * 0.5;
            let mid_wrap = mid.rem_euclid(1.0);
            if let Some(old_idx) = old_ivs.iter().position(|&(oa, ob)| {
                (mid >= oa - 1e-5 && mid <= ob + 1e-5)
                    || (closed && (mid_wrap >= oa - 1e-5 && mid_wrap <= ob + 1e-5 || (mid_wrap + 1.0 >= oa - 1e-5 && mid_wrap + 1.0 <= ob + 1e-5)))
            }) && old_hidden.contains(&old_idx)
            {
                next_hidden.insert(new_idx);
            }
        }
        next_hidden
    }

    fn evaluate_joined_chain_polyline_cached(
        &self,
        ch: &SketchChain,
        pts: &[Vec3],
        fallback_normal: Vec3,
        world_per_px: f32,
        cache: &mut HashMap<EdgeTargetRef, Vec<Vec3>>,
        depth: usize,
    ) -> Vec<Vec3> {
        let mut combined = Vec::new();
        let members = ch.effective_members();
        let mut member_polys: Vec<Vec<Vec3>> = members
            .iter()
            .filter_map(|&m| {
                let p = self.evaluate_target_raw_polyline_cached(
                    m,
                    pts,
                    fallback_normal,
                    world_per_px,
                    cache,
                    depth + 1,
                );
                (p.len() >= 2).then_some(p)
            })
            .collect();
        if member_polys.is_empty() {
            return combined;
        }
        for (i, poly) in member_polys.drain(..).enumerate() {
            if i == 0 {
                combined.extend(poly);
            } else {
                let gap_start = *combined.last().unwrap();
                let gap_end = poly[0];
                if gap_start.distance(gap_end) > 1e-3 {
                    if ch.auto_blend_gaps {
                        let prev_tail = &combined[combined.len().saturating_sub(8)..];
                        let next_head = &poly[..poly.len().min(8)];
                        let bridge = evaluate_gn_blend(
                            prev_tail,
                            1.0,
                            next_head,
                            0.0,
                            ch.blend_continuity,
                            ch.blend_continuity,
                            ch.blend_distance.max(0.05),
                            ch.blend_distance.max(0.05),
                            false,
                            true,
                            fallback_normal,
                            world_per_px,
                        );
                        combined.extend(bridge.into_iter().skip(1));
                    }
                    combined.extend(poly);
                } else {
                    combined.extend(poly.into_iter().skip(1));
                }
            }
        }
        if ch.closed && combined.len() >= 3 && combined[0].distance(*combined.last().unwrap()) > 1e-3 {
            let gap_start = *combined.last().unwrap();
            let gap_end = combined[0];
            if gap_start.distance(gap_end) > 1e-3 {
                combined.push(gap_end);
            }
        }
        combined
    }

    /// Recomputes world positions of all Edge-Pinned vertices and non-manual perpendicular split marks.
    pub fn sync_pinned_points(&mut self, fallback_normal: Vec3) {
        let mut ordered_pins: Vec<(usize, EdgePin)> = self.point_pins.iter().map(|(&k, &v)| (k, v)).collect();
        ordered_pins.sort_by_key(|&(_, pin)| match pin.target {
            EdgeTargetRef::Segment(_) => 0,
            EdgeTargetRef::Chain(_) => 1,
            EdgeTargetRef::SplitPiece { .. } => 2,
        });
        for (pt_idx, pin) in ordered_pins {
            if pt_idx >= self.points.len() {
                continue;
            }
            let poly = self.evaluate_target_raw_polyline(pin.target, fallback_normal, 0.008);
            if poly.len() >= 2 {
                let wp = sample_polyline_at_t(&poly, pin.t);
                self.points[pt_idx] = self.support.project_point(wp).to_array();
            }
        }

        // Sync blend endpoint vertices (`pt_a`, `pt_b`) cleanly onto their host edges & parameters.
        self.ensure_blend_endpoint_points_internal(fallback_normal);
        let pts = self.vec3_points();
        let bl_count = self.blends.len();
        for b_i in 0..bl_count {
            let bl = self.blends[b_i].clone();
            if let Some(ia) = bl.pt_a
                && ia < self.points.len()
                && let Some(poly_a) = self.evaluate_blend_side_polyline(
                    bl.edge_a,
                    bl.ext_a.as_ref(),
                    &pts,
                    fallback_normal,
                    0.008,
                )
            {
                let wp = sample_polyline_at_t(&poly_a, bl.t_a.clamp(0.0, 1.0));
                self.points[ia] = self.support.project_point(wp).to_array();
            }
            if let Some(ib) = bl.pt_b
                && ib < self.points.len()
                && let Some(poly_b) = self.evaluate_blend_side_polyline(
                    bl.edge_b,
                    bl.ext_b.as_ref(),
                    &pts,
                    fallback_normal,
                    0.008,
                )
            {
                let wp = sample_polyline_at_t(&poly_b, bl.t_b.clamp(0.0, 1.0));
                self.points[ib] = self.support.project_point(wp).to_array();
            }
        }

        // Sync split marks (pin t for contact splits, or perpendicular curve projection for off-edge / control pts)
        let sp_count = self.splits.len();
        for s_i in 0..sp_count {
            let Some(host) = self.splits[s_i].host else {
                continue;
            };
            let poly = self.evaluate_target_raw_polyline(host, fallback_normal, 0.008);
            if poly.len() < 2 {
                continue;
            }
            let cur_marks = self.splits[s_i].effective_marks(&self.point_pins, &self.points, &poly);
            let old_ts: Vec<f32> = cur_marks.iter().map(|m| m.t).collect();
            let old_hidden = self.splits[s_i].hidden_pieces.clone();
            let closed = self.is_target_closed(host);

            let mut updated_marks = cur_marks;
            for m in &mut updated_marks {
                if !m.is_perpendicular {
                    if let Some(pin) = self.point_pins.get(&m.point_idx) {
                        m.t = if closed {
                            let r = pin.t.rem_euclid(1.0);
                            if r > 0.999 { 0.0 } else { r }
                        } else {
                            pin.t.clamp(0.005, 0.995)
                        };
                    } else if let Some(&arr) = self.points.get(m.point_idx) {
                        let (raw_t, _) = closest_arc_t_on_polyline(&poly, Vec3::from_array(arr));
                        m.t = if closed {
                            let r = raw_t.rem_euclid(1.0);
                            if r > 0.999 { 0.0 } else { r }
                        } else {
                            raw_t.clamp(0.005, 0.995)
                        };
                    }
                } else if !m.manual_t && let Some(&arr) = self.points.get(m.point_idx) {
                    let (raw_t, _) = closest_arc_t_on_polyline(&poly, Vec3::from_array(arr));
                    m.t = if closed {
                        let r = raw_t.rem_euclid(1.0);
                        if r > 0.999 { 0.0 } else { r }
                    } else {
                        raw_t.clamp(0.005, 0.995)
                    };
                }
            }
            updated_marks.sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap_or(std::cmp::Ordering::Equal));
            let new_ts: Vec<f32> = updated_marks.iter().map(|m| m.t).collect();
            self.splits[s_i].hidden_pieces =
                Self::remap_hidden_pieces_for(closed, &old_ts, &old_hidden, &new_ts);
            self.splits[s_i].split_points = updated_marks.iter().map(|m| m.point_idx).collect();
            self.splits[s_i].marks = updated_marks;
        }
    }

    /// Slides a Split knot mark along its host curve toward `world_cursor`.
    pub fn slide_split_mark(
        &mut self,
        split_id: u64,
        mark_pt_idx: usize,
        world_cursor: Vec3,
        fallback_normal: Vec3,
    ) -> bool {
        let Some(sp_pos) = self.splits.iter().position(|s| s.id == split_id) else {
            return false;
        };
        let Some(host) = self.splits[sp_pos].host else {
            return false;
        };
        let closed = self.is_target_closed(host);
        let poly = self.evaluate_target_raw_polyline(host, fallback_normal, 0.006);
        if poly.len() < 2 {
            return false;
        }
        let cur_marks = self.splits[sp_pos].effective_marks(&self.point_pins, &self.points, &poly);
        let old_ts: Vec<f32> = cur_marks.iter().map(|m| m.t).collect();
        let old_hidden = self.splits[sp_pos].hidden_pieces.clone();

        let (raw_t, snapped_pos) = closest_arc_t_on_polyline(&poly, world_cursor);
        let tc = if closed {
            let r = raw_t.rem_euclid(1.0);
            if r > 0.999 { 0.0 } else { r }
        } else {
            raw_t.clamp(0.005, 0.995)
        };
        let mut next_marks = cur_marks;
        let Some(mark) = next_marks.iter_mut().find(|m| m.point_idx == mark_pt_idx) else {
            return false;
        };
        mark.t = tc;
        mark.manual_t = true;
        let is_host_ctrl = self.target_uses_point(host, mark_pt_idx);
        if !mark.is_perpendicular {
            if let Some(pin) = self.point_pins.get_mut(&mark_pt_idx) {
                pin.t = tc;
            }
            if !is_host_ctrl && let Some(slot) = self.points.get_mut(mark_pt_idx) {
                *slot = self.support.project_point(snapped_pos).to_array();
            }
        }
        next_marks.sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap_or(std::cmp::Ordering::Equal));
        let new_ts: Vec<f32> = next_marks.iter().map(|m| m.t).collect();
        self.splits[sp_pos].hidden_pieces =
            Self::remap_hidden_pieces_for(closed, &old_ts, &old_hidden, &new_ts);
        self.splits[sp_pos].split_points = next_marks.iter().map(|m| m.point_idx).collect();
        self.splits[sp_pos].marks = next_marks;
        true
    }

    /// Sets an exact normalized arc-length parameter `t` (`0.005..=0.995`, or `0..1` for closed curves)
    /// on a Split mark, repositioning its pinned point smoothly on the host curve.
    pub fn set_split_mark_t(
        &mut self,
        split_id: u64,
        mark_pt_idx: usize,
        new_t: f32,
        fallback_normal: Vec3,
    ) -> bool {
        let Some(sp_pos) = self.splits.iter().position(|s| s.id == split_id) else {
            return false;
        };
        let Some(host) = self.splits[sp_pos].host else {
            return false;
        };
        let closed = self.is_target_closed(host);
        let poly = self.evaluate_target_raw_polyline(host, fallback_normal, 0.006);
        if poly.len() < 2 {
            return false;
        }
        let tc = if closed {
            let r = new_t.rem_euclid(1.0);
            if r > 0.999 { 0.0 } else { r }
        } else {
            new_t.clamp(0.005, 0.995)
        };
        let snapped_pos = sample_polyline_at_t(&poly, tc);
        let cur_marks = self.splits[sp_pos].effective_marks(&self.point_pins, &self.points, &poly);
        let old_ts: Vec<f32> = cur_marks.iter().map(|m| m.t).collect();
        let old_hidden = self.splits[sp_pos].hidden_pieces.clone();

        let mut next_marks = cur_marks;
        let Some(mark) = next_marks.iter_mut().find(|m| m.point_idx == mark_pt_idx) else {
            return false;
        };
        mark.t = tc;
        mark.manual_t = true;
        let is_host_ctrl = self.target_uses_point(host, mark_pt_idx);
        if !mark.is_perpendicular {
            if let Some(pin) = self.point_pins.get_mut(&mark_pt_idx) {
                pin.t = tc;
            }
            if !is_host_ctrl
                && let Some(slot) = self.points.get_mut(mark_pt_idx)
            {
                *slot = self.support.project_point(snapped_pos).to_array();
            }
        }
        next_marks.sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap_or(std::cmp::Ordering::Equal));
        let new_ts: Vec<f32> = next_marks.iter().map(|m| m.t).collect();
        self.splits[sp_pos].hidden_pieces =
            Self::remap_hidden_pieces_for(closed, &old_ts, &old_hidden, &new_ts);
        self.splits[sp_pos].split_points = next_marks.iter().map(|m| m.point_idx).collect();
        self.splits[sp_pos].marks = next_marks;
        true
    }

    /// Cuts `host` at exact normalized arc-length parameter `t`, allocating a pinned point on the curve
    /// and appending a new `SplitMark` (or creating a new `SketchSplit`).
    pub fn split_curve_at_t(
        &mut self,
        host: EdgeTargetRef,
        t: f32,
        fallback_normal: Vec3,
    ) -> Option<(u64, usize)> {
        let canonical = self.canonical_split_host(host);
        let closed = self.is_target_closed(canonical);
        let poly = self.evaluate_target_raw_polyline(canonical, fallback_normal, 0.006);
        if poly.len() < 2 {
            return Option::None;
        }
        let tc = if closed {
            t.rem_euclid(1.0)
        } else {
            t.clamp(0.005, 0.995)
        };
        let pos = sample_polyline_at_t(&poly, tc);
        let pt_idx = self.add_point(pos);
        let sid = self.create_split(canonical, &[pt_idx], fallback_normal)?;
        let _ = self.set_split_mark_t(sid, pt_idx, tc, fallback_normal);
        Some((sid, pt_idx))
    }

    /// Splits `host` into `count` equal arc-length pieces (`count >= 2`), replacing any previous marks on `host`.
    pub fn split_curve_equal_n(
        &mut self,
        host: EdgeTargetRef,
        count: usize,
        fallback_normal: Vec3,
    ) -> Option<u64> {
        let n = count.clamp(2, 16);
        let canonical = self.canonical_split_host(host);
        let closed = self.is_target_closed(canonical);
        let poly = self.evaluate_target_raw_polyline(canonical, fallback_normal, 0.006);
        if poly.len() < 2 {
            return Option::None;
        }
        if let Some(existing_sid) = self
            .splits
            .iter()
            .find(|s| s.host == Some(canonical))
            .map(|s| s.id)
        {
            let _ = self.ungroup_split(existing_sid);
        }
        let mut cut_pts = Vec::with_capacity(n);
        let mark_ts: Vec<f32> = if closed {
            (0..n).map(|k| k as f32 / n as f32).collect()
        } else {
            (1..n).map(|k| k as f32 / n as f32).collect()
        };
        for &tc in &mark_ts {
            let pos = sample_polyline_at_t(&poly, tc);
            let pi = self.add_point(pos);
            cut_pts.push((pi, tc));
        }
        let pt_indices: Vec<usize> = cut_pts.iter().map(|&(pi, _)| pi).collect();
        let sid = self.create_split(canonical, &pt_indices, fallback_normal)?;
        for (pi, tc) in cut_pts {
            let _ = self.set_split_mark_t(sid, pi, tc, fallback_normal);
        }
        Some(sid)
    }

    /// Computes `(total_curve_len, per_piece_lengths)` for `split_id`.
    pub fn split_piece_lengths(&self, split_id: u64, fallback_normal: Vec3) -> (f32, Vec<f32>) {
        let Some(sp) = self.splits.iter().find(|s| s.id == split_id) else {
            return (0.0, Vec::new());
        };
        let Some(host) = sp.host else {
            return (0.0, Vec::new());
        };
        let poly = self.evaluate_target_raw_polyline(host, fallback_normal, 0.008);
        let total = polyline_length(&poly);
        let intervals = self.split_intervals_for(sp, &poly);
        let piece_lens = intervals
            .into_iter()
            .map(|(t0, t1)| {
                let frac = if t1 >= t0 {
                    (t1 - t0).clamp(0.0, 1.0)
                } else {
                    (1.0 - t0 + t1).clamp(0.0, 1.0)
                };
                total * frac
            })
            .collect();
        (total, piece_lens)
    }

    /// Returns the evaluated 3D polyline for a single piece `piece_idx` of `split_id` (used for hover highlight).
    pub fn evaluate_split_piece_polyline(
        &self,
        split_id: u64,
        piece_idx: usize,
        fallback_normal: Vec3,
    ) -> Vec<Vec3> {
        let Some(sp) = self.splits.iter().find(|s| s.id == split_id) else {
            return Vec::new();
        };
        let Some(host) = sp.host else {
            return Vec::new();
        };
        let poly = self.evaluate_target_raw_polyline(host, fallback_normal, 0.008);
        let intervals = self.split_intervals_for(sp, &poly);
        let Some(&(t0, t1)) = intervals.get(piece_idx) else {
            return Vec::new();
        };
        slice_polyline_arc(&poly, t0, t1)
    }

    /// Evaluates `(split_id, point_idx, is_perpendicular, pt_world, marker_on_edge_world)` for all Split marks.
    pub fn evaluate_split_mark_positions(
        &self,
        fallback_normal: Vec3,
        world_per_px: f32,
    ) -> Vec<(u64, usize, bool, Vec3, Vec3)> {
        if self.splits.is_empty() {
            return Vec::new();
        }
        let mut host_cache: std::collections::HashMap<EdgeTargetRef, Vec<Vec3>> =
            std::collections::HashMap::with_capacity(self.splits.len());
        let mut out = Vec::new();
        for sp in &self.splits {
            let Some(host) = sp.host else {
                continue;
            };
            let poly = host_cache
                .entry(host)
                .or_insert_with(|| self.evaluate_target_raw_polyline(host, fallback_normal, world_per_px));
            if poly.len() < 2 {
                continue;
            }
            for m in sp.effective_marks(&self.point_pins, &self.points, poly) {
                let marker_world = sample_polyline_at_t(poly, m.t);
                let pt_world = self
                    .points
                    .get(m.point_idx)
                    .map(|p| Vec3::from_array(*p))
                    .unwrap_or(marker_world);
                out.push((sp.id, m.point_idx, m.is_perpendicular, pt_world, marker_world));
            }
        }
        out
    }

    /// Slides an Edge-Pinned vertex strictly along its host curve toward `world_cursor`.
    pub fn slide_pinned_point(
        &mut self,
        pt_idx: usize,
        world_cursor: Vec3,
        fallback_normal: Vec3,
    ) -> bool {
        let Some(pin) = self.point_pins.get(&pt_idx).copied() else {
            return false;
        };
        let poly = self.evaluate_target_raw_polyline(pin.target, fallback_normal, 0.006);
        if poly.len() < 2 {
            return false;
        }
        let (best_t, snapped_pos) = closest_arc_t_on_polyline(&poly, world_cursor);
        if let Some(slot) = self.point_pins.get_mut(&pt_idx) {
            slot.t = best_t.clamp(0.0, 1.0);
        }
        if let Some(p) = self.points.get_mut(pt_idx) {
            *p = self.support.project_point(snapped_pos).to_array();
        }
        true
    }

    pub fn curve_member_point_set(&self) -> BTreeSet<usize> {
        let mut used: BTreeSet<usize> = self
            .segments
            .iter()
            .flat_map(|s| s.point_indices.iter().copied())
            .collect();
        used.extend(self.point_pins.keys().copied());
        for bl in &self.blends {
            if let Some(a) = bl.pt_a {
                used.insert(a);
            }
            if let Some(b) = bl.pt_b {
                used.insert(b);
            }
        }
        used
    }

    /// Returns `Some((blend_id, is_side_b))` if `pt_idx` is an endpoint vertex owned by a Blend curve.
    pub fn find_blend_endpoint_owner(&self, pt_idx: usize) -> Option<(u64, bool)> {
        self.blends.iter().find_map(|b| {
            if b.pt_a == Some(pt_idx) {
                Some((b.id, false))
            } else if b.pt_b == Some(pt_idx) {
                Some((b.id, true))
            } else {
                Option::None
            }
        })
    }

    /// Returns the normalized `[0, 1]` host parameter of a blend endpoint point, if owned by a Blend.
    pub fn blend_endpoint_t(&self, pt_idx: usize) -> Option<f32> {
        let (bid, is_b) = self.find_blend_endpoint_owner(pt_idx)?;
        let bl = self.blends.iter().find(|b| b.id == bid)?;
        Some(if is_b { bl.t_b } else { bl.t_a })
    }

    /// Updates a Blend endpoint point by sliding `t_a` or `t_b` along its host curve toward `world_cursor`.
    pub fn slide_blend_endpoint(
        &mut self,
        pt_idx: usize,
        world_cursor: Vec3,
        fallback_normal: Vec3,
    ) -> bool {
        let Some((bid, is_b)) = self.find_blend_endpoint_owner(pt_idx) else {
            return false;
        };
        let pts = self.vec3_points();
        let Some(b_pos) = self.blends.iter().position(|b| b.id == bid) else {
            return false;
        };
        let (edge, ext) = if is_b {
            (self.blends[b_pos].edge_b, self.blends[b_pos].ext_b.clone())
        } else {
            (self.blends[b_pos].edge_a, self.blends[b_pos].ext_a.clone())
        };
        let Some(poly) =
            self.evaluate_blend_side_polyline(edge, ext.as_ref(), &pts, fallback_normal, 0.008)
        else {
            return false;
        };
        let (best_t, snapped_pos) = closest_arc_t_on_polyline(&poly, world_cursor);
        let tc = best_t.clamp(0.0, 1.0);
        if is_b {
            self.blends[b_pos].t_b = tc;
        } else {
            self.blends[b_pos].t_a = tc;
        }
        if let Some(slot) = self.points.get_mut(pt_idx) {
            *slot = self.support.project_point(snapped_pos).to_array();
        }
        true
    }

    fn evaluate_blend_side_polyline(
        &self,
        edge: Option<EdgeTargetRef>,
        ext: Option<&ExternalEdgeRef>,
        pts: &[Vec3],
        fallback_normal: Vec3,
        world_per_px: f32,
    ) -> Option<Vec<Vec3>> {
        let poly: Vec<Vec3> = if let Some(ext_ref) = ext
            && ext_ref.cached_polyline.len() >= 2
        {
            ext_ref
                .cached_polyline
                .iter()
                .map(|a| Vec3::from_array(*a))
                .collect()
        } else if let Some(tgt) = edge {
            let mut raw_cache = HashMap::new();
            let plane_n = self
                .support
                .frame()
                .map(|(_, _, _, n)| n)
                .unwrap_or(fallback_normal);
            self.evaluate_target_raw_polyline_cached(tgt, pts, plane_n, world_per_px, &mut raw_cache, 0)
        } else {
            return Option::None;
        };
        (poly.len() >= 2).then_some(poly)
    }

    fn ensure_blend_endpoint_points_internal(&mut self, fallback_normal: Vec3) {
        let len = self.blends.len();
        for b_i in 0..len {
            let need_a = self.blends[b_i].pt_a.is_none_or(|i| i >= self.points.len());
            let need_b = self.blends[b_i].pt_b.is_none_or(|i| i >= self.points.len());
            if !need_a && !need_b {
                continue;
            }
            let pts = self.vec3_points();
            let bl = self.blends[b_i].clone();
            if need_a
                && let Some(poly_a) = self.evaluate_blend_side_polyline(
                    bl.edge_a,
                    bl.ext_a.as_ref(),
                    &pts,
                    fallback_normal,
                    0.008,
                )
            {
                let wp = sample_polyline_at_t(&poly_a, bl.t_a.clamp(0.0, 1.0));
                let idx = self.add_point(self.support.project_point(wp));
                self.blends[b_i].pt_a = Some(idx);
            }
            if need_b
                && let Some(poly_b) = self.evaluate_blend_side_polyline(
                    bl.edge_b,
                    bl.ext_b.as_ref(),
                    &pts,
                    fallback_normal,
                    0.008,
                )
            {
                let wp = sample_polyline_at_t(&poly_b, bl.t_b.clamp(0.0, 1.0));
                let idx = self.add_point(self.support.project_point(wp));
                self.blends[b_i].pt_b = Some(idx);
            }
        }
    }

    pub fn open_point_indices(&self) -> Vec<usize> {
        let used = self.curve_member_point_set();
        (0..self.points.len())
            .filter(|idx| !used.contains(idx))
            .collect()
    }

    pub fn chained_segment_ids(&self) -> BTreeSet<u64> {
        let mut out = BTreeSet::new();
        for ch in &self.chains {
            for r in ch.effective_members() {
                if let EdgeTargetRef::Segment(sid) = r {
                    out.insert(sid);
                }
            }
        }
        out
    }

    pub fn split_hosted_segments(&self) -> BTreeSet<u64> {
        self.splits
            .iter()
            .filter_map(|s| match s.host {
                Some(EdgeTargetRef::Segment(sid)) => Some(sid),
                _ => Option::None,
            })
            .collect()
    }

    pub fn find_chain_of_segment(&self, seg_id: u64) -> Option<u64> {
        self.chains
            .iter()
            .find(|c| {
                c.effective_members()
                    .contains(&EdgeTargetRef::Segment(seg_id))
            })
            .map(|c| c.id)
    }

    /// Inserts an open OR shared point `pt_idx` into Curve Group `seg_id` at `slot`
    /// without removing `pt_idx` from any other group (enabling `x2` shared instancing).
    pub fn insert_open_point_into_segment(
        &mut self,
        seg_id: u64,
        pt_idx: usize,
        slot: Option<usize>,
    ) -> bool {
        if pt_idx >= self.points.len() {
            return false;
        }
        let w = self.point_weight(pt_idx);
        let Some(seg) = self.segments.iter_mut().find(|s| s.id == seg_id) else {
            return false;
        };
        if seg.point_indices.contains(&pt_idx) {
            return false;
        }
        let cur_len = seg.point_indices.len();
        let insert_at = slot.unwrap_or(cur_len).min(cur_len);
        seg.point_indices.insert(insert_at, pt_idx);
        if seg.weights.len() == cur_len {
            seg.weights.insert(insert_at, w);
        } else {
            seg.weights.push(w);
        }

        if seg.kind != CurvePrimitiveKind::Line
            && let Some(max_pts) = seg.kind.max_points()
        {
            while seg.point_indices.len() > max_pts {
                if insert_at >= seg.point_indices.len() - 1 {
                    seg.point_indices.remove(0);
                    if !seg.weights.is_empty() {
                        seg.weights.remove(0);
                    }
                } else {
                    seg.point_indices.pop();
                    seg.weights.pop();
                }
            }
        }
        true
    }

    /// Replaces `target_local` point inside `seg_id` with `replacement_pt_idx`,
    /// ejecting the replaced point cleanly back to Open / its other groups.
    pub fn replace_point_in_segment(
        &mut self,
        seg_id: u64,
        target_local: usize,
        replacement_pt_idx: usize,
    ) -> bool {
        if replacement_pt_idx >= self.points.len() {
            return false;
        }
        let w = self.point_weight(replacement_pt_idx);
        let Some(seg) = self.segments.iter_mut().find(|s| s.id == seg_id) else {
            return false;
        };
        if target_local >= seg.point_indices.len() {
            return false;
        }
        if seg.point_indices[target_local] == replacement_pt_idx
            || seg.point_indices.contains(&replacement_pt_idx)
        {
            return false;
        }
        seg.point_indices[target_local] = replacement_pt_idx;
        if seg.weights.len() == seg.point_indices.len() {
            seg.weights[target_local] = w;
        }
        true
    }

    /// Removes `local_idx` from `seg_id` ONLY (preserving the point entity and any references
    /// in other groups so dragging an `x2` point out of Group A never creates duplicate Open Points).
    pub fn remove_point_from_segment(&mut self, seg_id: u64, local_idx: usize) -> bool {
        let Some(seg_pos) = self.segments.iter().position(|s| s.id == seg_id) else {
            return false;
        };
        if local_idx >= self.segments[seg_pos].point_indices.len() {
            return false;
        }
        let removed_pt = self.segments[seg_pos].point_indices.remove(local_idx);
        if local_idx < self.segments[seg_pos].weights.len() {
            self.segments[seg_pos].weights.remove(local_idx);
        }
        self.segments[seg_pos].handles.retain(|h| h.point_idx != removed_pt);
        if self.segments[seg_pos].point_indices.len() < 3 {
            self.segments[seg_pos].closed = false;
        }
        if self.segments[seg_pos].point_indices.is_empty() {
            self.segments.remove(seg_pos);
            self.release_pins_for_target(EdgeTargetRef::Segment(seg_id));
        }
        true
    }

    /// Appends a drawn point `b` onto an active Line Segment or Chain (`Line Segment` stays strictly 2 pts;
    /// clicking a 3rd point chains a new 2-pt Line Segment seamlessly!).
    pub fn append_draw_point(
        &mut self,
        active_seg_id: Option<u64>,
        active_chain_id: Option<u64>,
        a: usize,
        b: usize,
    ) -> (Option<u64>, Option<u64>) {
        if a == b || a >= self.points.len() || b >= self.points.len() {
            return (active_seg_id, active_chain_id);
        }
        let wa = self.point_weight(a);
        let wb = self.point_weight(b);

        if active_seg_id.is_none() {
            let id = self.alloc_id();
            self.segments.push(CurveSegment {
                id,
                kind: CurvePrimitiveKind::Line,
                point_indices: vec![a, b],
                weights: vec![wa, wb],
                ..Default::default()
            });
            return (Some(id), active_chain_id);
        }

        // Previous segment already has 2 points [prev, a] -> spawn new 2-pt Line Segment [a, b] and join into Chain!
        let prev_sid = active_seg_id.unwrap();
        let new_sid = self.alloc_id();
        self.segments.push(CurveSegment {
            id: new_sid,
            kind: CurvePrimitiveKind::Line,
            point_indices: vec![a, b],
            weights: vec![wa, wb],
            ..Default::default()
        });

        let chain_id = if let Some(cid) = active_chain_id
            && let Some(ch) = self.chains.iter_mut().find(|c| c.id == cid)
        {
            ch.segment_ids.push(new_sid);
            ch.member_refs.push(EdgeTargetRef::Segment(new_sid));
            Some(cid)
        } else {
            self.group_items_into_chain(&[prev_sid, new_sid], &[], &[])
        };
        (Some(new_sid), chain_id)
    }

    pub fn add_line_chain_edge(&mut self, a: usize, b: usize) {
        let prev_sid = self
            .segments
            .last()
            .filter(|s| {
                s.kind == CurvePrimitiveKind::Line
                    && !s.is_construction
                    && s.point_indices.last().copied() == Some(a)
            })
            .map(|s| s.id);
        let prev_cid = prev_sid.and_then(|sid| self.find_chain_of_segment(sid));
        let _ = self.append_draw_point(prev_sid, prev_cid, a, b);
    }

    /// Counts how many Curve Groups reference `pt_idx` (> 1 means shared / parametric).
    pub fn point_reference_count(&self, pt_idx: usize) -> usize {
        self.segments
            .iter()
            .filter(|s| s.point_indices.contains(&pt_idx))
            .count()
    }

    /// Collapses ordered `ordered_pts` into a new Curve Group (`None` 1 pt, `Polyline` 2+ pts).
    pub fn group_points(
        &mut self,
        ordered_pts: &[usize],
        preferred_kind: Option<CurvePrimitiveKind>,
    ) -> Option<u64> {
        let mut clean: Vec<usize> = Vec::with_capacity(ordered_pts.len());
        for &pi in ordered_pts {
            if pi < self.points.len() && !clean.contains(&pi) {
                clean.push(pi);
            }
        }
        if clean.is_empty() {
            return Option::None;
        }
        let default_kind = match clean.len() {
            1 => CurvePrimitiveKind::None,
            _ => CurvePrimitiveKind::Polyline,
        };
        let kind = preferred_kind
            .filter(|k| k.is_valid_for_count(clean.len()))
            .unwrap_or(default_kind);
        let weights: Vec<f32> = clean.iter().map(|&pi| self.point_weight(pi)).collect();
        let id = self.alloc_id();
        self.segments.push(CurveSegment {
            id,
            kind,
            point_indices: clean,
            weights,
            expanded: true,
            ..Default::default()
        });
        Some(id)
    }

    /// Creates a **Chain** joining Curve Groups, Split Pieces, or unpacking existing Chains cleanly.
    pub fn group_items_into_chain(
        &mut self,
        group_ids: &[u64],
        split_pieces: &[(u64, usize)],
        chain_ids: &[u64],
    ) -> Option<u64> {
        let mut refs: Vec<EdgeTargetRef> = Vec::new();
        for &cid in chain_ids {
            if let Some(ch) = self.chains.iter().find(|c| c.id == cid) {
                for r in ch.effective_members() {
                    if !refs.contains(&r) {
                        refs.push(r);
                    }
                }
            }
        }
        for &sid in group_ids {
            if self.segments.iter().any(|s| s.id == sid) {
                let r = EdgeTargetRef::Segment(sid);
                if !refs.contains(&r) {
                    refs.push(r);
                }
            }
        }
        for &(split_id, piece_idx) in split_pieces {
            if self.splits.iter().any(|s| s.id == split_id) {
                let r = EdgeTargetRef::SplitPiece {
                    split_id,
                    piece_idx,
                };
                if !refs.contains(&r) {
                    refs.push(r);
                }
            }
        }
        if refs.len() < 2 {
            return Option::None;
        }

        let moved_set: BTreeSet<EdgeTargetRef> = refs.iter().copied().collect();
        for ch in &mut self.chains {
            ch.member_refs.retain(|r| !moved_set.contains(r));
            ch.segment_ids
                .retain(|id| !moved_set.contains(&EdgeTargetRef::Segment(*id)));
        }
        self.prune_degenerate_chains();

        let seg_ids: Vec<u64> = refs
            .iter()
            .filter_map(|r| match r {
                EdgeTargetRef::Segment(id) => Some(*id),
                _ => Option::None,
            })
            .collect();
        let id = self.alloc_id();
        self.chains.push(SketchChain {
            id,
            segment_ids: seg_ids,
            member_refs: refs,
            mode: ChainMode::Chain,
            closed: false,
            is_construction: false,
            expanded: true,
            blend_continuity: 2,
            blend_distance: 0.45,
            auto_blend_gaps: true,
            spline_handles: Vec::new(),
        });
        Some(id)
    }

    /// Resolves any `SplitPiece` or `Segment` reference to its canonical curve target (`Segment(gid)`).
    pub fn canonical_split_host(&self, host: EdgeTargetRef) -> EdgeTargetRef {
        match host {
            EdgeTargetRef::SplitPiece { split_id, .. } => self
                .splits
                .iter()
                .find(|s| s.id == split_id)
                .and_then(|s| s.host)
                .unwrap_or(host),
            other => other,
        }
    }

    /// Multi-pass **Mark Split**: creates a new Split or appends more split marks to an existing
    /// Split on `host`. Contact vertices snap & pin onto the curve; off-edge / control points
    /// leave the vertex free and create a perpendicular dashed guideline + edge split marker.
    pub fn create_split(&mut self, host: EdgeTargetRef, split_pts: &[usize], fallback_normal: Vec3) -> Option<u64> {
        let canonical = self.canonical_split_host(host);
        let closed = self.is_target_closed(canonical);
        let poly = self.evaluate_target_raw_polyline(canonical, fallback_normal, 0.008);
        if poly.len() < 2 || split_pts.is_empty() {
            return Option::None;
        }

        let existing_idx = self.splits.iter().position(|s| s.host == Some(canonical));
        let (old_ts, old_hidden, mut next_marks) = if let Some(idx) = existing_idx {
            let sp = &self.splits[idx];
            let marks = sp.effective_marks(&self.point_pins, &self.points, &poly);
            let ts: Vec<f32> = marks.iter().map(|m| m.t).collect();
            (ts, sp.hidden_pieces.clone(), marks)
        } else {
            (Vec::new(), BTreeSet::new(), Vec::new())
        };

        let mut any_added = false;
        for &pi in split_pts {
            if pi >= self.points.len() {
                continue;
            }
            let pos = Vec3::from_array(self.points[pi]);
            let (raw_t, closest_pt) = closest_arc_t_on_polyline(&poly, pos);
            let tc = if closed {
                let r = raw_t.rem_euclid(1.0);
                if r > 0.999 { 0.0 } else { r }
            } else {
                raw_t.clamp(0.005, 0.995)
            };
            let is_ctrl = self.target_uses_point(canonical, pi);
            let dist = pos.distance(closest_pt);
            // Perimeter points already lying on closed curves (Circle/Ellipse quadrants, Polygon corners)
            // split cleanly along the boundary without false off-curve projection or circular self-pins.
            let on_closed_perimeter = closed && dist <= 0.08;
            let is_perpendicular = if on_closed_perimeter {
                false
            } else {
                is_ctrl || dist > 0.08
            };

            if !is_perpendicular && !is_ctrl {
                self.point_pins.insert(
                    pi,
                    EdgePin {
                        target: canonical,
                        t: tc,
                    },
                );
                self.points[pi] = self.support.project_point(closest_pt).to_array();
            }

            if let Some(existing) = next_marks.iter_mut().find(|m| m.point_idx == pi) {
                existing.t = tc;
                existing.is_perpendicular = is_perpendicular;
                existing.manual_t = false;
            } else {
                next_marks.push(SplitMark {
                    point_idx: pi,
                    t: tc,
                    is_perpendicular,
                    manual_t: false,
                });
            }
            any_added = true;
        }
        if !any_added || next_marks.is_empty() {
            return Option::None;
        }

        next_marks.sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap_or(std::cmp::Ordering::Equal));
        next_marks.dedup_by(|a, b| a.point_idx == b.point_idx || (a.t - b.t).abs() < 1e-4);
        let new_ts: Vec<f32> = next_marks.iter().map(|m| m.t).collect();
        let next_hidden = Self::remap_hidden_pieces_for(closed, &old_ts, &old_hidden, &new_ts);
        let sp_pts: Vec<usize> = next_marks.iter().map(|m| m.point_idx).collect();

        if let Some(idx) = existing_idx {
            let sp = &mut self.splits[idx];
            sp.marks = next_marks;
            sp.split_points = sp_pts;
            sp.hidden_pieces = next_hidden;
            sp.expanded = true;
            Some(sp.id)
        } else {
            let id = self.alloc_id();
            self.splits.push(SketchSplit {
                id,
                host: Some(canonical),
                marks: next_marks,
                split_points: sp_pts,
                hidden_pieces: next_hidden,
                expanded: true,
            });
            Some(id)
        }
    }

    /// Removes split marks associated with any vertex in `pts`, restoring unsplit pieces cleanly.
    pub fn remove_split_marks_for_points(&mut self, pts: &[usize], fallback_normal: Vec3) -> usize {
        if pts.is_empty() {
            return 0;
        }
        let target_set: BTreeSet<usize> = pts.iter().copied().collect();
        let mut removed_count = 0usize;
        let mut released_pts = Vec::new();
        let mut idx = 0usize;
        while idx < self.splits.len() {
            let host_opt = self.splits[idx].host;
            let poly = host_opt
                .map(|h| self.evaluate_target_raw_polyline(h, fallback_normal, 0.008))
                .unwrap_or_default();
            let cur_marks = self.splits[idx].effective_marks(&self.point_pins, &self.points, &poly);
            let old_ts: Vec<f32> = cur_marks.iter().map(|m| m.t).collect();
            let old_hidden = self.splits[idx].hidden_pieces.clone();

            let mut kept_marks = Vec::with_capacity(cur_marks.len());
            for m in cur_marks {
                if target_set.contains(&m.point_idx) {
                    removed_count += 1;
                    released_pts.push(m.point_idx);
                } else {
                    kept_marks.push(m);
                }
            }
            if kept_marks.is_empty() {
                self.splits.remove(idx);
            } else {
                let closed = self.splits[idx].host.is_some_and(|h| self.is_target_closed(h));
                let new_ts: Vec<f32> = kept_marks.iter().map(|m| m.t).collect();
                self.splits[idx].hidden_pieces =
                    Self::remap_hidden_pieces_for(closed, &old_ts, &old_hidden, &new_ts);
                self.splits[idx].split_points = kept_marks.iter().map(|m| m.point_idx).collect();
                self.splits[idx].marks = kept_marks;
                idx += 1;
            }
        }
        for pi in released_pts {
            self.cleanup_unused_pin(pi);
        }
        removed_count
    }

    /// Creates a **Unified Blend (`G^n`)** storing PURE curve references (`edge_a, edge_b, t_a, t_b`) ONLY —
    /// no synthetic points or vertex pins are added or left behind on deletion!
    pub fn create_blend(
        &mut self,
        edge_a: EdgeTargetRef,
        pt_a: usize,
        edge_b: EdgeTargetRef,
        pt_b: usize,
        continuity_n: usize,
        fallback_normal: Vec3,
    ) -> Option<u64> {
        if pt_a >= self.points.len() || pt_b >= self.points.len() {
            return Option::None;
        }
        let poly_a = self.evaluate_target_raw_polyline(edge_a, fallback_normal, 0.008);
        let poly_b = self.evaluate_target_raw_polyline(edge_b, fallback_normal, 0.008);
        if poly_a.len() < 2 || poly_b.len() < 2 {
            return Option::None;
        }
        let pa = Vec3::from_array(self.points[pt_a]);
        let pb = Vec3::from_array(self.points[pt_b]);
        let mut ta = closest_arc_t_on_polyline(&poly_a, pa).0.clamp(0.0, 1.0);
        let mut tb = closest_arc_t_on_polyline(&poly_b, pb).0.clamp(0.0, 1.0);
        if ta < 0.04 {
            ta = 0.0;
        } else if ta > 0.96 {
            ta = 1.0;
        }
        if tb < 0.04 {
            tb = 0.0;
        } else if tb > 0.96 {
            tb = 1.0;
        }
        self.create_blend_with_params(edge_a, ta, edge_b, tb, continuity_n, fallback_normal)
    }

    pub fn create_blend_with_params(
        &mut self,
        edge_a: EdgeTargetRef,
        t_a: f32,
        edge_b: EdgeTargetRef,
        t_b: f32,
        continuity_n: usize,
        fallback_normal: Vec3,
    ) -> Option<u64> {
        if edge_a == edge_b {
            return Option::None;
        }
        let poly_a = self.evaluate_target_raw_polyline(edge_a, fallback_normal, 0.008);
        let poly_b = self.evaluate_target_raw_polyline(edge_b, fallback_normal, 0.008);
        if poly_a.len() < 2 || poly_b.len() < 2 {
            return Option::None;
        }
        let ta = t_a.clamp(0.0, 1.0);
        let tb = t_b.clamp(0.0, 1.0);
        let pa = sample_polyline_at_t(&poly_a, ta);
        let pb = sample_polyline_at_t(&poly_b, tb);
        let chord = pa.distance(pb).max(0.2);
        let default_dist = (chord * 0.35).clamp(0.08, 12.0);
        let idx_a = self.add_point(self.support.project_point(pa));
        let idx_b = self.add_point(self.support.project_point(pb));
        let id = self.alloc_id();
        self.blends.push(SketchBlend {
            id,
            edge_a: Some(edge_a),
            edge_b: Some(edge_b),
            ext_a: Option::None,
            ext_b: Option::None,
            t_a: ta,
            t_b: tb,
            pt_a: Some(idx_a),
            pt_b: Some(idx_b),
            continuity_a: continuity_n,
            continuity_b: continuity_n,
            length_a: default_dist,
            length_b: default_dist,
            flip_a: false,
            flip_b: false,
            is_construction: false,
            expanded: true,
        });
        Some(id)
    }

    /// Creates a **Unified Blend** directly from two selected curves by picking the closest endpoints
    /// (for open curves) or the closest perimeter sample toward the partner curve (for closed loops/circles).
    pub fn create_blend_between_edges(
        &mut self,
        edge_a: EdgeTargetRef,
        edge_b: EdgeTargetRef,
        continuity_n: usize,
        fallback_normal: Vec3,
    ) -> Option<u64> {
        if edge_a == edge_b {
            return Option::None;
        }
        let poly_a = self.evaluate_target_raw_polyline(edge_a, fallback_normal, 0.008);
        let poly_b = self.evaluate_target_raw_polyline(edge_b, fallback_normal, 0.008);
        if poly_a.len() < 2 || poly_b.len() < 2 {
            return Option::None;
        }
        let closed_a = self.is_target_closed(edge_a);
        let closed_b = self.is_target_closed(edge_b);
        let samples_for = |poly: &[Vec3], closed: bool| -> Vec<(f32, Vec3)> {
            if !closed {
                return vec![(0.0_f32, poly[0]), (1.0_f32, *poly.last().unwrap())];
            }
            let step = (poly.len() / 16).max(1);
            let mut v = Vec::new();
            let mut cum = arc_lengths_of(poly);
            let total = cum.pop().unwrap_or(1.0).max(1e-6);
            let full_cum = arc_lengths_of(poly);
            for i in (0..poly.len()).step_by(step) {
                v.push(((full_cum[i] / total).clamp(0.0, 0.999), poly[i]));
            }
            v
        };
        let cands_a = samples_for(&poly_a, closed_a);
        let cands_b = samples_for(&poly_b, closed_b);
        let mut best = (f32::INFINITY, 0.0_f32, 0.0_f32);
        for &(ta, pa) in &cands_a {
            for &(tb, pb) in &cands_b {
                let d = pa.distance(pb);
                if d < best.0 {
                    best = (d, ta, tb);
                }
            }
        }
        self.create_blend_with_params(edge_a, best.1, edge_b, best.2, continuity_n, fallback_normal)
    }

    /// Creates a **Cross-Sketch G^n Blend** bridging any combination of internal edges and external sketch curves.
    #[allow(clippy::too_many_arguments)]
    pub fn create_cross_blend(
        &mut self,
        edge_a: Option<EdgeTargetRef>,
        ext_a: Option<ExternalEdgeRef>,
        t_a: f32,
        edge_b: Option<EdgeTargetRef>,
        ext_b: Option<ExternalEdgeRef>,
        t_b: f32,
        continuity_n: usize,
        fallback_normal: Vec3,
    ) -> Option<u64> {
        if let (Some(ia), Some(ib)) = (edge_a, edge_b)
            && ext_a.is_none()
            && ext_b.is_none()
        {
            return self.create_blend_with_params(ia, t_a, ib, t_b, continuity_n, fallback_normal);
        }
        if let (Some(ea), Some(eb)) = (&ext_a, &ext_b)
            && ea.sketch_uid != 0
            && ea.sketch_uid == eb.sketch_uid
            && ea.target == eb.target
        {
            return Option::None;
        }
        let poly_a: Vec<Vec3> = if let Some(ref ext) = ext_a {
            ext.cached_polyline.iter().map(|a| Vec3::from_array(*a)).collect()
        } else if let Some(ia) = edge_a {
            self.evaluate_target_raw_polyline(ia, fallback_normal, 0.008)
        } else {
            return Option::None;
        };
        let poly_b: Vec<Vec3> = if let Some(ref ext) = ext_b {
            ext.cached_polyline.iter().map(|a| Vec3::from_array(*a)).collect()
        } else if let Some(ib) = edge_b {
            self.evaluate_target_raw_polyline(ib, fallback_normal, 0.008)
        } else {
            return Option::None;
        };
        if poly_a.len() < 2 || poly_b.len() < 2 {
            return Option::None;
        }
        let ta = t_a.clamp(0.0, 1.0);
        let tb = t_b.clamp(0.0, 1.0);
        let pa = sample_polyline_at_t(&poly_a, ta);
        let pb = sample_polyline_at_t(&poly_b, tb);
        let chord = pa.distance(pb).max(0.2);
        let default_dist = (chord * 0.35).clamp(0.08, 12.0);
        let idx_a = self.add_point(self.support.project_point(pa));
        let idx_b = self.add_point(self.support.project_point(pb));
        let id = self.alloc_id();
        self.blends.push(SketchBlend {
            id,
            edge_a,
            edge_b,
            ext_a,
            ext_b,
            t_a: ta,
            t_b: tb,
            pt_a: Some(idx_a),
            pt_b: Some(idx_b),
            continuity_a: continuity_n,
            continuity_b: continuity_n,
            length_a: default_dist,
            length_b: default_dist,
            flip_a: false,
            flip_b: false,
            is_construction: false,
            expanded: true,
        });
        Some(id)
    }

    /// Finds a common host curve (`EdgeTargetRef`) when 1+ selected points lie close to an edge (or already pinned).
    pub fn find_common_edge_for_points(
        &self,
        pts_indices: &[usize],
        fallback_normal: Vec3,
        max_dist: f32,
    ) -> Option<EdgeTargetRef> {
        if pts_indices.is_empty() {
            return Option::None;
        }
        // Check explicit pins first
        if let Some(first_pin) = self.point_pins.get(&pts_indices[0])
            && pts_indices
                .iter()
                .all(|pi| self.point_pins.get(pi).is_some_and(|p| p.target == first_pin.target))
        {
            return Some(first_pin.target);
        }
        let pts_w = self.vec3_points();
        let mut best: Option<(f32, EdgeTargetRef)> = Option::None;
        for target in self.addressable_edges() {
            let poly = self.evaluate_target_raw_polyline(target, fallback_normal, 0.012);
            if poly.len() < 2 {
                continue;
            }
            let mut worst_d = 0.0_f32;
            let mut valid = true;
            for &pi in pts_indices {
                let Some(&wp) = pts_w.get(pi) else {
                    valid = false;
                    break;
                };
                let d = closest_point_distance_to_polyline(&poly, wp);
                if d > max_dist {
                    valid = false;
                    break;
                }
                worst_d = worst_d.max(d);
            }
            if valid && best.is_none_or(|(bd, _)| worst_d < bd) {
                best = Some((worst_d, target));
            }
        }
        best.map(|(_, tgt)| tgt)
    }

    /// Finds `(edge_a, edge_b)` for two points `(pt_a, pt_b)` lying on distinct edges (e.g. for `Blend`).
    pub fn find_two_edges_for_points(
        &self,
        pt_a: usize,
        pt_b: usize,
        fallback_normal: Vec3,
        max_dist: f32,
    ) -> Option<(EdgeTargetRef, EdgeTargetRef)> {
        let valid_edges = self.addressable_edges();
        let find_one = |pi: usize, exclude: Option<EdgeTargetRef>| -> Option<EdgeTargetRef> {
            if let Some(pin) = self.point_pins.get(&pi)
                && exclude != Some(pin.target)
                && valid_edges.contains(&pin.target)
            {
                return Some(pin.target);
            }
            let wp = Vec3::from_array(*self.points.get(pi)?);
            let mut best: Option<(f32, EdgeTargetRef)> = Option::None;
            for &tgt in &valid_edges {
                if exclude == Some(tgt) {
                    continue;
                }
                let poly = self.evaluate_target_raw_polyline(tgt, fallback_normal, 0.012);
                if poly.len() >= 2 {
                    let d = closest_point_distance_to_polyline(&poly, wp);
                    if d <= max_dist && best.is_none_or(|(bd, _)| d < bd) {
                        best = Some((d, tgt));
                    }
                }
            }
            best.map(|(_, tgt)| tgt)
        };
        let ea = find_one(pt_a, Option::None)?;
        let eb = find_one(pt_b, Some(ea))?;
        Some((ea, eb))
    }

    pub fn addressable_edges(&self) -> Vec<EdgeTargetRef> {
        let mut out = Vec::new();
        let chained = self.chained_segment_ids();
        let split_segs = self.split_hosted_segments();
        for ch in &self.chains {
            out.push(EdgeTargetRef::Chain(ch.id));
        }
        for sp in &self.splits {
            let count = self.split_piece_count(sp);
            for piece_idx in 0..count {
                if !sp.hidden_pieces.contains(&piece_idx) {
                    out.push(EdgeTargetRef::SplitPiece {
                        split_id: sp.id,
                        piece_idx,
                    });
                }
            }
        }
        for seg in &self.segments {
            if !chained.contains(&seg.id)
                && !split_segs.contains(&seg.id)
                && seg.kind != CurvePrimitiveKind::None
                && !seg.is_construction
            {
                out.push(EdgeTargetRef::Segment(seg.id));
            }
        }
        out
    }

    pub fn ungroup_chain(&mut self, chain_id: u64) -> bool {
        let before = self.chains.len();
        self.chains.retain(|c| c.id != chain_id);
        let removed = self.chains.len() != before;
        if removed {
            self.release_pins_for_target(EdgeTargetRef::Chain(chain_id));
        }
        removed
    }

    pub fn ungroup_split(&mut self, split_id: u64) -> bool {
        let before = self.splits.len();
        let mut removed_pts = Vec::new();
        self.splits.retain(|s| {
            if s.id == split_id {
                for m in &s.marks {
                    removed_pts.push(m.point_idx);
                }
                for &pi in &s.split_points {
                    removed_pts.push(pi);
                }
                false
            } else {
                true
            }
        });
        for pi in removed_pts {
            self.cleanup_unused_pin(pi);
        }
        self.splits.len() != before
    }

    pub fn ungroup_trim(&mut self, trim_id: u64) -> bool {
        let mut pts = Vec::new();
        let before = self.trims.len();
        self.trims.retain(|t| {
            if t.id == trim_id {
                pts.push(t.pt_a);
                pts.push(t.pt_b);
                false
            } else {
                true
            }
        });
        for pi in pts {
            self.cleanup_unused_pin(pi);
        }
        self.trims.len() != before
    }

    /// Deletes ONLY the Blend object and cleans up any endpoint vertices exclusive to that Blend
    /// (preserving shared points reused by any group, split, trim, constraint, or another blend).
    pub fn ungroup_blend(&mut self, blend_id: u64) -> bool {
        let Some(pos) = self.blends.iter().position(|b| b.id == blend_id) else {
            return false;
        };
        let removed = self.blends.remove(pos);
        let mut victims = Vec::new();
        for pt_opt in [removed.pt_a, removed.pt_b] {
            if let Some(pi) = pt_opt
                && pi < self.points.len()
                && !self.is_point_referenced_outside_deleted_blend(pi)
                && !victims.contains(&pi)
            {
                victims.push(pi);
            }
        }
        if !victims.is_empty() {
            self.remove_points(&victims);
        }
        true
    }

    fn is_point_referenced_outside_deleted_blend(&self, pt_idx: usize) -> bool {
        self.segments.iter().any(|s| s.point_indices.contains(&pt_idx))
            || self.point_pins.contains_key(&pt_idx)
            || self.blends.iter().any(|b| b.pt_a == Some(pt_idx) || b.pt_b == Some(pt_idx))
            || self.splits.iter().any(|sp| {
                sp.marks.iter().any(|m| m.point_idx == pt_idx) || sp.split_points.contains(&pt_idx)
            })
            || self.trims.iter().any(|t| t.pt_a == pt_idx || t.pt_b == pt_idx)
            || self.constraints.iter().any(|c| {
                c.pt_a == ConstraintAnchor::Point(pt_idx)
                    || c.pt_b == ConstraintAnchor::Point(pt_idx)
                    || c.pt_c == Some(ConstraintAnchor::Point(pt_idx))
            })
    }

    fn release_pins_for_target(&mut self, target: EdgeTargetRef) {
        self.point_pins.retain(|_, pin| pin.target != target);
        let removed_split_ids: BTreeSet<u64> = self
            .splits
            .iter()
            .filter(|s| s.host == Some(target))
            .map(|s| s.id)
            .collect();
        self.splits.retain(|s| s.host != Some(target));
        self.trims.retain(|t| t.host != Some(target));
        let is_dead_edge = |edge: Option<EdgeTargetRef>| -> bool {
            match edge {
                Some(t) if t == target => true,
                Some(EdgeTargetRef::SplitPiece { split_id, .. }) => {
                    removed_split_ids.contains(&split_id)
                }
                _ => false,
            }
        };
        self.blends
            .retain(|b| !is_dead_edge(b.edge_a) && !is_dead_edge(b.edge_b));
    }

    fn cleanup_unused_pin(&mut self, pt_idx: usize) {
        let still_used = self.splits.iter().any(|s| {
            s.marks.iter().any(|m| !m.is_perpendicular && m.point_idx == pt_idx)
                || (s.marks.is_empty() && s.split_points.contains(&pt_idx))
        }) || self.trims.iter().any(|t| t.pt_a == pt_idx || t.pt_b == pt_idx);
        if !still_used {
            self.point_pins.remove(&pt_idx);
        }
    }

    pub fn convert_selection(
        &mut self,
        selected: &[usize],
        kind: CurvePrimitiveKind,
        closed: bool,
    ) -> bool {
        let mut clean: Vec<usize> = Vec::with_capacity(selected.len());
        for &i in selected {
            if i < self.points.len() && !clean.contains(&i) {
                clean.push(i);
            }
        }
        if !kind.is_valid_for_count(clean.len()) && clean.len() < kind.min_points() {
            return false;
        }
        let eff_closed = closed && kind.supports_closed();

        if !matches!(kind, CurvePrimitiveKind::Line | CurvePrimitiveKind::None) {
            let sel_set: BTreeSet<usize> = clean.iter().copied().collect();
            let mut next_segments = Vec::with_capacity(self.segments.len() + 2);
            let mut created_construction_pairs: BTreeSet<(usize, usize)> = BTreeSet::new();
            let drained_segs = std::mem::take(&mut self.segments);

            for seg in drained_segs {
                if !matches!(seg.kind, CurvePrimitiveKind::Line | CurvePrimitiveKind::Polyline)
                    || seg.is_construction
                {
                    next_segments.push(seg);
                    continue;
                }
                let mut edges: Vec<(usize, usize)> =
                    seg.point_indices.windows(2).map(|w| (w[0], w[1])).collect();
                if seg.closed && seg.point_indices.len() >= 3 {
                    edges.push((
                        seg.point_indices[seg.point_indices.len() - 1],
                        seg.point_indices[0],
                    ));
                }
                let mut normal_run: Vec<usize> = Vec::new();
                let flush_run = |run: &mut Vec<usize>, out: &mut Vec<CurveSegment>, next_id: &mut u64| {
                    if run.len() >= 2 {
                        let id = *next_id;
                        *next_id += 1;
                        let w = vec![1.0_f32; run.len()];
                        out.push(CurveSegment {
                            id,
                            kind: if run.len() == 2 {
                                CurvePrimitiveKind::Line
                            } else {
                                CurvePrimitiveKind::BSplineNurbs
                            },
                            point_indices: std::mem::take(run),
                            weights: w,
                            ..Default::default()
                        });
                    } else {
                        run.clear();
                    }
                };
                for (a, b) in edges {
                    let both_in = sel_set.contains(&a) && sel_set.contains(&b);
                    if both_in {
                        flush_run(&mut normal_run, &mut next_segments, &mut self.next_segment_id);
                        let key = (a.min(b), a.max(b));
                        if created_construction_pairs.insert(key) {
                            let id = self.next_segment_id;
                            self.next_segment_id += 1;
                            let wa = self.point_weights.get(a).copied().unwrap_or(1.0);
                            let wb = self.point_weights.get(b).copied().unwrap_or(1.0);
                            next_segments.push(CurveSegment {
                                id,
                                kind: CurvePrimitiveKind::Line,
                                point_indices: vec![a, b],
                                is_construction: true,
                                weights: vec![wa, wb],
                                ..Default::default()
                            });
                        }
                    } else {
                        if normal_run.last().copied() != Some(a) {
                            flush_run(&mut normal_run, &mut next_segments, &mut self.next_segment_id);
                            normal_run.push(a);
                        }
                        normal_run.push(b);
                    }
                }
                flush_run(&mut normal_run, &mut next_segments, &mut self.next_segment_id);
            }
            self.segments = next_segments;
            self.prune_degenerate_chains();

            if created_construction_pairs.is_empty() && clean.len() >= 2 {
                for w in clean.windows(2) {
                    let id = self.alloc_id();
                    let wa = self.point_weight(w[0]);
                    let wb = self.point_weight(w[1]);
                    self.segments.push(CurveSegment {
                        id,
                        kind: CurvePrimitiveKind::Line,
                        point_indices: vec![w[0], w[1]],
                        is_construction: true,
                        weights: vec![wa, wb],
                        ..Default::default()
                    });
                }
            }
        }

        let weights: Vec<f32> = clean.iter().map(|&i| self.point_weight(i)).collect();
        let handles = if kind == CurvePrimitiveKind::BezierHandles {
            clean
                .iter()
                .map(|&pi| PointBezierHandle {
                    point_idx: pi,
                    mode: BezierHandleMode::Auto,
                    in_offset: [0.0; 3],
                    out_offset: [0.0; 3],
                })
                .collect()
        } else {
            Vec::new()
        };
        let id = self.alloc_id();
        let captured_n = self.support.frame().map(|(_, _, _, n)| n.normalize_or_zero().to_array());
        self.segments.push(CurveSegment {
            id,
            kind,
            point_indices: clean,
            closed: eff_closed,
            weights,
            handles,
            plane_normal: captured_n,
            expanded: true,
            ..Default::default()
        });
        true
    }

    /// Creates a 3D-anchored Circle segment (`Center`, `RimPoint`) locked to `plane_normal`
    /// so orbiting the camera never rotates/billboards the circle.
    pub fn create_circle_segment(
        &mut self,
        center_world: Vec3,
        rim_world: Vec3,
        plane_normal: Vec3,
    ) -> Option<(u64, usize, usize)> {
        let p0 = self.add_point(center_world);
        let p1 = self.add_point(rim_world);
        let n = if let Some((_, _, _, sn)) = self.support.frame() {
            sn.normalize_or_zero()
        } else if plane_normal.length_squared() > 1e-6 {
            plane_normal.normalize()
        } else {
            Vec3::Z
        };
        let id = self.alloc_id();
        self.segments.push(CurveSegment {
            id,
            kind: CurvePrimitiveKind::Circle,
            point_indices: vec![p0, p1],
            closed: false,
            weights: vec![1.0, 1.0],
            plane_normal: Some(n.to_array()),
            expanded: true,
            ..Default::default()
        });
        Some((id, p0, p1))
    }

    /// Creates a 3D-anchored Ellipse segment (`Center`, `MajorPoint`, `MinorPoint`) locked to `plane_normal`
    /// and automatically constrains `MinorPoint` 90 deg perpendicular to `MajorPoint` around `Center`.
    pub fn create_ellipse_segment(
        &mut self,
        center_world: Vec3,
        major_world: Vec3,
        minor_world: Vec3,
        plane_normal: Vec3,
        workplane: WorkplaneKind,
    ) -> Option<(u64, usize, usize, usize)> {
        let n = if let Some((_, _, _, sn)) = self.support.frame() {
            sn.normalize_or_zero()
        } else if plane_normal.length_squared() > 1e-6 {
            plane_normal.normalize()
        } else {
            Vec3::Z
        };
        let u_raw = major_world - center_world;
        let u = (u_raw - n * u_raw.dot(n)).normalize_or_zero();
        let v_perp = if u.length_squared() > 1e-6 {
            n.cross(u).normalize_or_zero()
        } else {
            Vec3::ZERO
        };
        let minor_clean = if v_perp.length_squared() > 1e-6 {
            let signed_b = (minor_world - center_world).dot(v_perp);
            let b_mag = signed_b.abs().max(1e-3);
            let sign = if signed_b >= 0.0 { 1.0 } else { -1.0 };
            center_world + v_perp * (b_mag * sign)
        } else {
            minor_world
        };
        let p0 = self.add_point(center_world);
        let p1 = self.add_point(major_world);
        let p2 = self.add_point(minor_clean);
        let id = self.alloc_id();
        self.segments.push(CurveSegment {
            id,
            kind: CurvePrimitiveKind::Ellipse,
            point_indices: vec![p0, p1, p2],
            closed: false,
            weights: vec![1.0, 1.0, 1.0],
            plane_normal: Some(n.to_array()),
            expanded: true,
            ..Default::default()
        });
        let eff_wp = if workplane != WorkplaneKind::Free3D {
            workplane
        } else {
            WorkplaneKind::from_support(&self.support)
        };
        if let Some((cid, true)) = self.get_or_create_angle_constraint_on(p1, p0, p2, eff_wp)
            && let Some(cn) = self.constraints.iter_mut().find(|c| c.id == cid)
        {
            cn.ref_normal = Some(n.to_array());
            if (cn.target_angle_deg - 90.0).abs() <= 45.0 || (cn.target_angle_deg - 270.0).abs() <= 45.0 {
                cn.target_angle_deg = if (cn.target_angle_deg - 270.0).abs() < (cn.target_angle_deg - 90.0).abs() {
                    270.0
                } else {
                    90.0
                };
            }
        }
        Some((id, p0, p1, p2))
    }

    /// Creates a 3-point Circle / Ellipse `[center, p1, p2]` passing directly through `p1` and `p2`
    /// with center at `center`. `(p1 - center)` and `(p2 - center)` always form a perpendicular
    /// 3D L-polyline `[p1, center, p2]` (no constraints required). Equal radii automatically create a
    /// `Circle`; unequal radii automatically create an `Ellipse`.
    pub fn create_radius_pair_circle_ellipse(
        &mut self,
        center: Vec3,
        p1: Vec3,
        p2: Vec3,
        plane_normal_hint: Vec3,
    ) -> Option<(u64, [usize; 3])> {
        let c_w = self.support.project_point(center);
        let p1_w = self.support.project_point(p1);
        let u_vec = p1_w - c_w;
        let r1 = u_vec.length();
        if r1 < 1e-4 {
            return Option::None;
        }
        let u = u_vec / r1;

        let support_n = self.support.frame().map(|(_, _, _, sn)| sn.normalize_or_zero());
        let p2_raw = self.support.project_point(p2);
        let v_raw = p2_raw - c_w;
        let v_perp = v_raw - u * v_raw.dot(u);

        let (v_dir, r2, n) = if let Some(sn) = support_n.filter(|v| v.length_squared() > 1e-6) {
            let v_base = sn.cross(u).try_normalize().unwrap_or_else(|| {
                let alt = if u.y.abs() < 0.9 { Vec3::Y } else { Vec3::X };
                alt.cross(u).normalize()
            });
            let signed = v_raw.dot(v_base);
            if signed.abs() >= 1e-4 {
                let dir = if signed >= 0.0 { v_base } else { -v_base };
                (dir, signed.abs(), sn)
            } else {
                (v_base, r1, sn)
            }
        } else if v_perp.length() >= 1e-4 {
            let dir = v_perp.normalize();
            let dist = v_perp.length();
            let normal = u
                .cross(dir)
                .try_normalize()
                .unwrap_or_else(|| plane_normal_hint.try_normalize().unwrap_or(Vec3::Z));
            (dir, dist, normal)
        } else {
            let normal = plane_normal_hint
                .try_normalize()
                .unwrap_or_else(|| {
                    let alt = if u.y.abs() < 0.9 { Vec3::Y } else { Vec3::X };
                    u.cross(alt).normalize()
                });
            let dir = normal.cross(u).try_normalize().unwrap_or_else(|| {
                let alt = if u.y.abs() < 0.9 { Vec3::Y } else { Vec3::X };
                alt.cross(u).normalize()
            });
            (dir, r1, normal)
        };

        let is_circle = (r1 - r2).abs() <= 1e-3 * r1.max(r2).max(1.0);
        let eff_r2 = if is_circle { r1 } else { r2 };
        let p2_w = self.support.project_point(c_w + v_dir * eff_r2);

        let pt_c = self.add_point(c_w);
        let pt_p1 = self.add_point(p1_w);
        let pt_p2 = self.add_point(p2_w);

        let id = self.alloc_id();
        self.segments.push(CurveSegment {
            id,
            kind: if is_circle {
                CurvePrimitiveKind::Circle
            } else {
                CurvePrimitiveKind::Ellipse
            },
            point_indices: vec![pt_c, pt_p1, pt_p2],
            closed: false,
            weights: vec![1.0; 3],
            plane_normal: Some(n.to_array()),
            expanded: true,
            ..Default::default()
        });
        // Add the intrinsic perpendicular radii polyline `P1 — Center — P2` (construction guide).
        let poly_id = self.alloc_id();
        self.segments.push(CurveSegment {
            id: poly_id,
            kind: CurvePrimitiveKind::Polyline,
            point_indices: vec![pt_p1, pt_c, pt_p2],
            is_construction: true,
            weights: vec![1.0; 3],
            plane_normal: Some(n.to_array()),
            expanded: false,
            ..Default::default()
        });
        Some((id, [pt_c, pt_p1, pt_p2]))
    }

    /// Re-syncs `kind` (`Circle` when `R1 == R2`, `Ellipse` otherwise) and `plane_normal` on every
    /// 3-point perpendicular-radii conic `[center, p1, p2]`.
    pub fn sync_conic_kinds_and_normals(&mut self) {
        let support_n = self.support.frame().map(|(_, _, _, n)| n.normalize_or_zero());
        for seg in &mut self.segments {
            if !matches!(seg.kind, CurvePrimitiveKind::Circle | CurvePrimitiveKind::Ellipse)
                || seg.point_indices.len() != 3
            {
                continue;
            }
            let (ic, i1, i2) = (seg.point_indices[0], seg.point_indices[1], seg.point_indices[2]);
            if ic >= self.points.len() || i1 >= self.points.len() || i2 >= self.points.len() {
                continue;
            }
            let c = Vec3::from_array(self.points[ic]);
            let p1 = Vec3::from_array(self.points[i1]);
            let p2 = Vec3::from_array(self.points[i2]);
            let u = p1 - c;
            let v = p2 - c;
            let r1 = u.length();
            let r2 = v.length();
            if r1 > 1e-4 && r2 > 1e-4 {
                seg.kind = if (r1 - r2).abs() <= 1e-3 * r1.max(r2).max(1.0) {
                    CurvePrimitiveKind::Circle
                } else {
                    CurvePrimitiveKind::Ellipse
                };
                if let Some(sn) = support_n.filter(|v| v.length_squared() > 1e-6) {
                    seg.plane_normal = Some(sn.to_array());
                } else if let Some(cn) = u.cross(v).try_normalize() {
                    seg.plane_normal = Some(cn.to_array());
                }
            }
        }
    }

    /// Structurally maintains perpendicularity `(P1 - C) ⊥ (P2 - C)` for every 3-point
    /// Circle/Ellipse `[center, p1, p2]` whenever any vertex is dragged in 3D or on a Datum Plane —
    /// no explicit angle constraint required. Automatically updates Circle vs Ellipse kind based on
    /// whether `|P1 - C| == |P2 - C|`.
    pub fn sync_conic_invariants(&mut self, moved_indices: &[usize], prev_points: &[[f32; 3]]) {
        if moved_indices.is_empty() {
            return;
        }
        let support_n = self.support.frame().map(|(_, _, _, n)| n.normalize_or_zero());
        let conics: Vec<(usize, [usize; 3], Option<[f32; 3]>)> = self
            .segments
            .iter()
            .enumerate()
            .filter_map(|(sidx, seg)| {
                if matches!(seg.kind, CurvePrimitiveKind::Circle | CurvePrimitiveKind::Ellipse)
                    && seg.point_indices.len() == 3
                {
                    let arr = [
                        seg.point_indices[0],
                        seg.point_indices[1],
                        seg.point_indices[2],
                    ];
                    if arr.iter().all(|&i| i < self.points.len() && i < prev_points.len()) {
                        return Some((sidx, arr, seg.plane_normal));
                    }
                }
                Option::None
            })
            .collect();

        for (sidx, [ic, i1, i2], seg_n_arr) in conics {
            let m_c = moved_indices.contains(&ic);
            let m_1 = moved_indices.contains(&i1);
            let m_2 = moved_indices.contains(&i2);
            if !(m_c || m_1 || m_2) {
                continue;
            }
            let old_c = Vec3::from_array(prev_points[ic]);
            let old_p1 = Vec3::from_array(prev_points[i1]);
            let old_p2 = Vec3::from_array(prev_points[i2]);

            let new_c = Vec3::from_array(self.points[ic]);
            let new_p1 = Vec3::from_array(self.points[i1]);
            let new_p2 = Vec3::from_array(self.points[i2]);

            let old_n = support_n
                .filter(|v| v.length_squared() > 1e-6)
                .or_else(|| (old_p1 - old_c).cross(old_p2 - old_c).try_normalize())
                .or_else(|| seg_n_arr.map(Vec3::from_array).and_then(|v| v.try_normalize()))
                .unwrap_or(Vec3::Z);

            // 1. Center moved alone -> rigidly translate P1 and P2 with C (preserving radii & 90 deg)
            if m_c && !m_1 && !m_2 {
                let delta = new_c - old_c;
                self.points[i1] = self.support.project_point(old_p1 + delta).to_array();
                self.points[i2] = self.support.project_point(old_p2 + delta).to_array();
                continue;
            }

            // 2. P1 dragged (free in 3D or on Datum Plane) -> swing P2 perpendicular to (P1 - C), keeping R2!
            if m_1 && !m_2 {
                let c = if m_c { new_c } else { old_c };
                let u_vec = new_p1 - c;
                let r1 = u_vec.length().max(1e-4);
                let u = u_vec / r1;
                let old_v = old_p2 - old_c;
                let r2 = old_v.length().max(1e-4);

                let v_dir = if let Some(sn) = support_n.filter(|v| v.length_squared() > 1e-6) {
                    let vb = sn.cross(u).try_normalize().unwrap_or(Vec3::Y);
                    if old_v.dot(vb) < 0.0 { -vb } else { vb }
                } else {
                    let v_perp = old_v - u * old_v.dot(u);
                    if let Some(vp) = v_perp.try_normalize() {
                        vp
                    } else {
                        old_n.cross(u).try_normalize().unwrap_or_else(|| {
                            let alt = if u.y.abs() < 0.9 { Vec3::Y } else { Vec3::X };
                            alt.cross(u).normalize()
                        })
                    }
                };
                let final_p2 = self.support.project_point(c + v_dir * r2);
                self.points[i2] = final_p2.to_array();
                if let Some(seg) = self.segments.get_mut(sidx) {
                    seg.kind = if (r1 - r2).abs() <= 1e-3 * r1.max(r2).max(1.0) {
                        CurvePrimitiveKind::Circle
                    } else {
                        CurvePrimitiveKind::Ellipse
                    };
                    if let Some(nn) = u.cross(v_dir).try_normalize() {
                        seg.plane_normal = Some(nn.to_array());
                    }
                }
                continue;
            }

            // 3. P2 dragged (free in 3D or on Datum Plane) -> swing P1 perpendicular to (P2 - C), keeping R1!
            if m_2 && !m_1 {
                let c = if m_c { new_c } else { old_c };
                let v_vec = new_p2 - c;
                let r2 = v_vec.length().max(1e-4);
                let v = v_vec / r2;
                let old_u = old_p1 - old_c;
                let r1 = old_u.length().max(1e-4);

                let u_dir = if let Some(sn) = support_n.filter(|v| v.length_squared() > 1e-6) {
                    let ub = v.cross(sn).try_normalize().unwrap_or(Vec3::X);
                    if old_u.dot(ub) < 0.0 { -ub } else { ub }
                } else {
                    let u_perp = old_u - v * old_u.dot(v);
                    if let Some(up) = u_perp.try_normalize() {
                        up
                    } else {
                        v.cross(old_n).try_normalize().unwrap_or_else(|| {
                            let alt = if v.y.abs() < 0.9 { Vec3::Y } else { Vec3::X };
                            alt.cross(v).normalize()
                        })
                    }
                };
                let final_p1 = self.support.project_point(c + u_dir * r1);
                self.points[i1] = final_p1.to_array();
                if let Some(seg) = self.segments.get_mut(sidx) {
                    seg.kind = if (r1 - r2).abs() <= 1e-3 * r1.max(r2).max(1.0) {
                        CurvePrimitiveKind::Circle
                    } else {
                        CurvePrimitiveKind::Ellipse
                    };
                    if let Some(nn) = u_dir.cross(v).try_normalize() {
                        seg.plane_normal = Some(nn.to_array());
                    }
                }
                continue;
            }

            // 4. Both P1 & P2 moved together (e.g. transform/scale/rotate) -> keep perpendicular around C
            let c = new_c;
            let u_vec = new_p1 - c;
            let r1 = u_vec.length().max(1e-4);
            let u = u_vec / r1;
            let v_vec = new_p2 - c;
            let r2 = v_vec.length().max(1e-4);
            let v_perp = v_vec - u * v_vec.dot(u);
            let v_dir = v_perp.try_normalize().unwrap_or_else(|| {
                old_n.cross(u).try_normalize().unwrap_or_else(|| {
                    let alt = if u.y.abs() < 0.9 { Vec3::Y } else { Vec3::X };
                    alt.cross(u).normalize()
                })
            });
            self.points[i2] = self.support.project_point(c + v_dir * r2).to_array();
            if let Some(seg) = self.segments.get_mut(sidx) {
                seg.kind = if (r1 - r2).abs() <= 1e-3 * r1.max(r2).max(1.0) {
                    CurvePrimitiveKind::Circle
                } else {
                    CurvePrimitiveKind::Ellipse
                };
                if let Some(nn) = u.cross(v_dir).try_normalize() {
                    seg.plane_normal = Some(nn.to_array());
                }
            }
        }
    }

    /// Returns 1-click Radius dimension pairs (`R1`, `R2`) for a selected Circle / Ellipse.
    pub fn conic_diameter_radius_pairs(&self, seg_id: u64) -> Vec<(String, bool, usize, usize)> {
        let Some(seg) = self.segments.iter().find(|s| s.id == seg_id) else {
            return Vec::new();
        };
        if !matches!(
            seg.kind,
            CurvePrimitiveKind::Circle | CurvePrimitiveKind::Ellipse
        ) {
            return Vec::new();
        }
        let p = &seg.point_indices;
        match p.len() {
            2 => vec![("R (Radius)".to_owned(), false, p[0], p[1])],
            3 => vec![
                ("R1 (Radius 1)".to_owned(), false, p[0], p[1]),
                ("R2 (Radius 2)".to_owned(), false, p[0], p[2]),
            ],
            _ => Vec::new(),
        }
    }

    /// Returns `Some(false)` for a conic Radius pair (`R` prefix). No diameter pairs are emitted
    /// under the 3-point perpendicular-radii Circle/Ellipse model.
    pub fn is_diameter_pair(&self, a: ConstraintAnchor, b: ConstraintAnchor) -> Option<bool> {
        let (ConstraintAnchor::Point(ia), ConstraintAnchor::Point(ib)) = (a, b) else {
            return Option::None;
        };
        let same_pair = |x: usize, y: usize| (ia == x && ib == y) || (ia == y && ib == x);
        for seg in &self.segments {
            if !matches!(
                seg.kind,
                CurvePrimitiveKind::Circle | CurvePrimitiveKind::Ellipse
            ) {
                continue;
            }
            let p = &seg.point_indices;
            match p.len() {
                2 if same_pair(p[0], p[1]) => return Some(false),
                3 if same_pair(p[0], p[1]) || same_pair(p[0], p[2]) => return Some(false),
                _ => {}
            }
        }
        Option::None
    }

    /// Creates a regular closed N-gon (`3..=64` vertices) around `center_world` with first vertex at
    /// `first_vertex_world` on `plane_normal`, returning `(seg_id, created_point_indices)` as a standard
    /// closed `Polyline` Point Group.
    pub fn create_regular_polygon(
        &mut self,
        center_world: Vec3,
        first_vertex_world: Vec3,
        sides: usize,
        plane_normal: Vec3,
    ) -> Option<(u64, Vec<usize>)> {
        self.create_regular_polygon_with_options(
            center_world,
            first_vertex_world,
            sides,
            plane_normal,
            false,
            WorkplaneKind::Free3D,
        )
    }

    /// Creates a closed N-gon (`3..=64`) and optionally applies exact minimal equal-side & interior-angle
    /// regular polygon constraints (`N - 1` equal sides + `N - 2` interior angles).
    pub fn create_regular_polygon_with_options(
        &mut self,
        center_world: Vec3,
        first_vertex_world: Vec3,
        sides: usize,
        plane_normal: Vec3,
        apply_regular_constraints: bool,
        workplane: WorkplaneKind,
    ) -> Option<(u64, Vec<usize>)> {
        let count = sides.clamp(3, 64);
        let n = if let Some((_, _, _, sn)) = self.support.frame() {
            sn.normalize_or_zero()
        } else if plane_normal.length_squared() > 1e-6 {
            plane_normal.normalize()
        } else {
            Vec3::Z
        };
        let radial = first_vertex_world - center_world;
        let in_plane = radial - n * radial.dot(n);
        let radius = in_plane.length();
        if radius < 1e-5 {
            return Option::None;
        }
        let u = in_plane / radius;
        let v = n.cross(u).normalize_or_zero();
        if v.length_squared() < 1e-6 {
            return Option::None;
        }
        let mut pts = Vec::with_capacity(count);
        for k in 0..count {
            let th = std::f32::consts::TAU * (k as f32 / count as f32);
            let wp = center_world + (u * th.cos() + v * th.sin()) * radius;
            pts.push(self.add_point(wp));
        }
        let id = self.alloc_id();
        self.segments.push(CurveSegment {
            id,
            kind: CurvePrimitiveKind::Polyline,
            point_indices: pts.clone(),
            closed: true,
            weights: vec![1.0; count],
            plane_normal: Some(n.to_array()),
            expanded: true,
            ..Default::default()
        });
        if apply_regular_constraints && count >= 3 {
            let eff_wp = if workplane != WorkplaneKind::Free3D {
                workplane
            } else {
                WorkplaneKind::from_support(&self.support)
            };
            let interior_deg = 180.0 * (count as f32 - 2.0) / (count as f32);
            // Side 0 length drives Sides 1..(N-2) via Dropper reference link (`N - 1` edge constraints)
            let driver_id = self
                .get_or_create_axis_distance_constraint(
                    pts[0],
                    pts[1],
                    DistanceAxisFilter::Direct,
                    eff_wp,
                )
                .map(|(cid, _)| cid);
            for i in 1..(count - 1) {
                if let Some((eid, _)) = self.get_or_create_axis_distance_constraint(
                    pts[i],
                    pts[i + 1],
                    DistanceAxisFilter::Direct,
                    eff_wp,
                ) && let Some(d_id) = driver_id
                    && let Some(cn) = self.constraints.iter_mut().find(|c| c.id == eid)
                {
                    cn.ref_direct = Some(ConstraintValueRef {
                        source_id: d_id,
                        source_channel: ConstraintChannel::Direct,
                        negated: false,
                    });
                }
            }
            // Interior angles at vertices 1..(N-1) (`N - 2` constraints total = `2N - 3` exact rigid DoFs)
            for k in 1..(count - 1) {
                let prev = pts[k - 1];
                let curr = pts[k];
                let next = pts[k + 1];
                if let Some((aid, true)) =
                    self.get_or_create_angle_constraint_on(next, curr, prev, eff_wp)
                    && let Some(cn) = self.constraints.iter_mut().find(|c| c.id == aid)
                {
                    cn.ref_normal = Some(n.to_array());
                    cn.target_angle_deg = interior_deg;
                }
            }
        }
        Some((id, pts))
    }

    /// Computes `(arc_midpoint, radius)` for a G1-smooth circular arc starting at `start`
    /// tangent to unit `tangent` and ending at `end` in full 3D space.
    pub fn compute_tangent_arc_midpoint(
        start: Vec3,
        tangent: Vec3,
        end: Vec3,
    ) -> Option<(Vec3, f32)> {
        let t_hat = tangent.try_normalize()?;
        let chord = end - start;
        let chord_len = chord.length();
        if chord_len < 1e-4 {
            return Option::None;
        }
        let d_par = chord.dot(t_hat);
        let c_perp = chord - t_hat * d_par;
        let h = c_perp.length();
        if h < 1e-5 {
            // Collinear fallback
            return Some(((start + end) * 0.5, f32::INFINITY));
        }
        let n_perp = c_perp / h;
        let alpha = h.atan2(d_par); // half-sweep angle in (0, PI)
        let radius = (chord_len * chord_len) / (2.0 * h);
        let center = start + n_perp * radius;
        let mid = center + (-n_perp * alpha.cos() + t_hat * alpha.sin()) * radius;
        Some((mid, radius))
    }

    /// Creates a true circular 3-point arc segment (`ArcThreePoint`) through `start -> mid -> end`,
    /// optionally reusing `start_idx` so it chains seamlessly onto an existing vertex.
    pub fn create_three_point_arc(
        &mut self,
        start: Vec3,
        start_idx: Option<usize>,
        mid: Vec3,
        end: Vec3,
        plane_normal: Vec3,
    ) -> Option<(u64, usize)> {
        if start.distance(end) < 1e-4 {
            return Option::None;
        }
        let p0 = start_idx
            .filter(|&i| i < self.points.len())
            .unwrap_or_else(|| self.add_point(start));
        let p1 = self.add_point(mid);
        let p2 = self.add_point(end);
        let n = plane_normal.try_normalize().unwrap_or(Vec3::Z);
        let id = self.alloc_id();
        self.segments.push(CurveSegment {
            id,
            kind: CurvePrimitiveKind::ArcThreePoint,
            point_indices: vec![p0, p1, p2],
            closed: false,
            weights: vec![1.0, 1.0, 1.0],
            plane_normal: Some(n.to_array()),
            expanded: true,
            ..Default::default()
        });
        Some((id, p2))
    }

    /// Evaluates exact 3D corner trim points `(trim_a, trim_b, arc_mid_opt, effective_val)`
    /// for filleting (`is_fillet = true`, `param = radius`) or chamfering (`is_fillet = false`, `param = distance`)
    /// a corner `(a -> corner -> c)` in its true 3D plane.
    pub fn evaluate_3d_corner_trim(
        a: Vec3,
        corner: Vec3,
        c: Vec3,
        param: f32,
        is_fillet: bool,
    ) -> Option<(Vec3, Vec3, Option<Vec3>, f32)> {
        if param <= 1e-4 {
            return Option::None;
        }
        let va = a - corner;
        let vb = c - corner;
        let la = va.length();
        let lb = vb.length();
        if la < 1e-4 || lb < 1e-4 {
            return Option::None;
        }
        let ua = va / la;
        let ub = vb / lb;
        let cos_phi = ua.dot(ub).clamp(-0.9999, 0.9999);
        let phi = cos_phi.acos();
        if !(0.05..=(std::f32::consts::PI - 0.05)).contains(&phi) {
            return Option::None;
        }
        let max_trim = la.min(lb) * 0.48;
        if max_trim < 1e-4 {
            return Option::None;
        }
        if !is_fillet {
            let t = param.min(max_trim);
            let trim_a = corner + ua * t;
            let trim_b = corner + ub * t;
            return Some((trim_a, trim_b, Option::None, t));
        }
        let half_phi = phi * 0.5;
        let tan_half = half_phi.tan();
        let sin_half = half_phi.sin();
        if tan_half < 1e-4 || sin_half < 1e-4 {
            return Option::None;
        }
        let t = (param / tan_half).min(max_trim);
        let eff_r = t * tan_half;
        let trim_a = corner + ua * t;
        let trim_b = corner + ub * t;
        let bisector = (ua + ub).try_normalize()?;
        let dist_center = eff_r / sin_half;
        let arc_mid = corner + bisector * (dist_center - eff_r);
        Some((trim_a, trim_b, Some(arc_mid), eff_r))
    }

    /// Applies an exact 3D symmetric Chamfer to `corner_slot` of polyline segment `segment_id`.
    /// Returns `(segment_id, effective_chamfer_distance)`.
    pub fn apply_3d_corner_chamfer(
        &mut self,
        segment_id: u64,
        corner_slot: usize,
        distance: f32,
    ) -> Option<(u64, f32)> {
        let seg_pos = self.segments.iter().position(|s| s.id == segment_id)?;
        let (closed, pts_idx) = {
            let s = &self.segments[seg_pos];
            if !matches!(s.effective_kind(), CurvePrimitiveKind::Polyline | CurvePrimitiveKind::Line)
                || s.point_indices.len() < 3
            {
                return Option::None;
            }
            (s.closed, s.point_indices.clone())
        };
        let n = pts_idx.len();
        let (prev_i, curr_i, next_i) = if closed {
            if corner_slot >= n {
                return Option::None;
            }
            (pts_idx[(corner_slot + n - 1) % n], pts_idx[corner_slot], pts_idx[(corner_slot + 1) % n])
        } else {
            if corner_slot == 0 || corner_slot + 1 >= n {
                return Option::None;
            }
            (pts_idx[corner_slot - 1], pts_idx[corner_slot], pts_idx[corner_slot + 1])
        };
        let pa = Vec3::from_array(*self.points.get(prev_i)?);
        let pb = Vec3::from_array(*self.points.get(curr_i)?);
        let pc = Vec3::from_array(*self.points.get(next_i)?);
        let (trim_a, trim_b, _, eff_d) =
            Self::evaluate_3d_corner_trim(pa, pb, pc, distance, false)?;
        let idx_ta = self.add_point(trim_a);
        let idx_tb = self.add_point(trim_b);

        if let Some(seg) = self.segments.get_mut(seg_pos) {
            seg.kind = CurvePrimitiveKind::Polyline;
            seg.point_indices.splice(corner_slot..=corner_slot, [idx_ta, idx_tb]);
            let w_old = seg.weights.get(corner_slot).copied().unwrap_or(1.0);
            if corner_slot < seg.weights.len() {
                seg.weights.splice(corner_slot..=corner_slot, [w_old, w_old]);
            } else {
                seg.weights = vec![1.0; seg.point_indices.len()];
            }
        }
        Some((segment_id, eff_d))
    }

    /// Applies an exact 3D Fillet to `corner_slot` of polyline segment `segment_id`,
    /// trimming both legs and inserting a true tangent `ArcThreePoint` segment.
    /// Returns `(arc_segment_id, effective_radius)`.
    pub fn apply_3d_corner_fillet(
        &mut self,
        segment_id: u64,
        corner_slot: usize,
        radius: f32,
    ) -> Option<(u64, f32)> {
        let seg_pos = self.segments.iter().position(|s| s.id == segment_id)?;
        let (closed, is_construction, plane_normal, pts_idx) = {
            let s = &self.segments[seg_pos];
            if !matches!(s.effective_kind(), CurvePrimitiveKind::Polyline | CurvePrimitiveKind::Line)
                || s.point_indices.len() < 3
            {
                return Option::None;
            }
            (s.closed, s.is_construction, s.plane_normal, s.point_indices.clone())
        };
        let n = pts_idx.len();
        let (prev_i, curr_i, next_i) = if closed {
            if corner_slot >= n {
                return Option::None;
            }
            (pts_idx[(corner_slot + n - 1) % n], pts_idx[corner_slot], pts_idx[(corner_slot + 1) % n])
        } else {
            if corner_slot == 0 || corner_slot + 1 >= n {
                return Option::None;
            }
            (pts_idx[corner_slot - 1], pts_idx[corner_slot], pts_idx[corner_slot + 1])
        };
        let pa = Vec3::from_array(*self.points.get(prev_i)?);
        let pb = Vec3::from_array(*self.points.get(curr_i)?);
        let pc = Vec3::from_array(*self.points.get(next_i)?);
        let (trim_a, trim_b, arc_mid_opt, eff_r) =
            Self::evaluate_3d_corner_trim(pa, pb, pc, radius, true)?;
        let arc_mid = arc_mid_opt?;
        let corner_n = (pa - pb)
            .cross(pc - pb)
            .try_normalize()
            .or_else(|| plane_normal.map(Vec3::from_array))
            .unwrap_or(Vec3::Z);

        let idx_ta = self.add_point(trim_a);
        let idx_mid = self.add_point(arc_mid);
        let idx_tb = self.add_point(trim_b);

        if closed {
            // Unwrap closed polygon into one open polyline from trim_b around to trim_a
            let mut unwrapped = Vec::with_capacity(n + 1);
            unwrapped.push(idx_tb);
            for step in 1..n {
                unwrapped.push(pts_idx[(corner_slot + step) % n]);
            }
            unwrapped.push(idx_ta);
            if let Some(seg) = self.segments.get_mut(seg_pos) {
                seg.kind = CurvePrimitiveKind::Polyline;
                seg.closed = false;
                seg.weights = vec![1.0; unwrapped.len()];
                seg.point_indices = unwrapped;
            }
        } else {
            let mut prefix: Vec<usize> = pts_idx[..corner_slot].to_vec();
            prefix.push(idx_ta);
            let mut suffix: Vec<usize> = Vec::with_capacity(n - corner_slot);
            suffix.push(idx_tb);
            suffix.extend_from_slice(&pts_idx[(corner_slot + 1)..]);

            if let Some(seg) = self.segments.get_mut(seg_pos) {
                seg.kind = CurvePrimitiveKind::Polyline;
                seg.closed = false;
                seg.weights = vec![1.0; prefix.len()];
                seg.point_indices = prefix;
            }
            if suffix.len() >= 2 {
                let suf_id = self.alloc_id();
                let suf_w = vec![1.0; suffix.len()];
                self.segments.push(CurveSegment {
                    id: suf_id,
                    kind: CurvePrimitiveKind::Polyline,
                    point_indices: suffix,
                    closed: false,
                    is_construction,
                    weights: suf_w,
                    plane_normal,
                    expanded: true,
                    ..Default::default()
                });
            }
        }

        let arc_id = self.alloc_id();
        self.segments.push(CurveSegment {
            id: arc_id,
            kind: CurvePrimitiveKind::ArcThreePoint,
            point_indices: vec![idx_ta, idx_mid, idx_tb],
            closed: false,
            is_construction,
            weights: vec![1.0, 1.0, 1.0],
            plane_normal: Some(corner_n.to_array()),
            expanded: true,
            ..Default::default()
        });
        Some((arc_id, eff_r))
    }

    /// Creates a mirrored clone of this Sketch across `plane`, optionally linked parametrically via `mirror_source`.
    pub fn mirrored_clone(
        &self,
        plane: &MirrorPlaneSpec,
        source_uid: u64,
        dependent: bool,
    ) -> Self {
        let mut out = self.clone();
        out.support = match &self.support {
            SketchPlaneSupport::None3D => SketchPlaneSupport::None3D,
            SketchPlaneSupport::XY => SketchPlaneSupport::XY,
            SketchPlaneSupport::YZ => SketchPlaneSupport::YZ,
            SketchPlaneSupport::XZ => SketchPlaneSupport::XZ,
            SketchPlaneSupport::CustomPlane {
                plane_name,
                origin,
                u_axis,
                v_axis,
                normal,
                plane_uid,
                dependent: sup_dep,
            } => SketchPlaneSupport::CustomPlane {
                plane_name: plane_name.clone(),
                origin: plane.mirror_point(Vec3::from_array(*origin)).to_array(),
                u_axis: plane.mirror_vector(Vec3::from_array(*u_axis)).to_array(),
                v_axis: plane.mirror_vector(Vec3::from_array(*v_axis)).to_array(),
                normal: plane.mirror_vector(Vec3::from_array(*normal)).to_array(),
                plane_uid: *plane_uid,
                dependent: *sup_dep,
            },
        };
        for pt in &mut out.points {
            *pt = plane.mirror_point(Vec3::from_array(*pt)).to_array();
        }
        for seg in &mut out.segments {
            if let Some(pn) = seg.plane_normal {
                seg.plane_normal = Some(plane.mirror_vector(Vec3::from_array(pn)).to_array());
            }
            for h in &mut seg.handles {
                h.in_offset = plane.mirror_vector(Vec3::from_array(h.in_offset)).to_array();
                h.out_offset = plane.mirror_vector(Vec3::from_array(h.out_offset)).to_array();
            }
        }
        for ch in &mut out.chains {
            for h in &mut ch.spline_handles {
                h.in_offset = plane.mirror_vector(Vec3::from_array(h.in_offset)).to_array();
                h.out_offset = plane.mirror_vector(Vec3::from_array(h.out_offset)).to_array();
            }
        }
        for cn in &mut out.constraints {
            cn.fixed_pos = plane.mirror_point(Vec3::from_array(cn.fixed_pos)).to_array();
            if let Some(rn) = cn.ref_normal {
                // Reverse plane normal on mirror so CCW angle orientation flips identically with reflection
                cn.ref_normal = Some((-plane.mirror_vector(Vec3::from_array(rn))).to_array());
            }
            if !cn.direct && cn.kind == SketchConstraintKind::Distance {
                let delta = plane.mirror_vector(Vec3::new(cn.target_x, cn.target_y, cn.target_z));
                cn.target_x = delta.x;
                cn.target_y = delta.y;
                cn.target_z = delta.z;
            }
        }
        for bl in &mut out.blends {
            if let Some(ref mut ext) = bl.ext_a {
                for p in &mut ext.cached_polyline {
                    *p = plane.mirror_point(Vec3::from_array(*p)).to_array();
                }
            }
            if let Some(ref mut ext) = bl.ext_b {
                for p in &mut ext.cached_polyline {
                    *p = plane.mirror_point(Vec3::from_array(*p)).to_array();
                }
            }
        }
        out.mirror_source = Some(SketchMirrorSpec {
            source_uid,
            plane: plane.clone(),
            dependent,
        });
        out
    }

    /// Offsets or thickens selected curve targets (or all non-construction curves if `targets` is empty).
    /// Circles automatically use their own diameter-defined plane; planar/3D curves use support frame or `fallback_normal`.
    pub fn offset_curve_targets(
        &mut self,
        targets: &[EdgeTargetRef],
        distance: f32,
        style: OffsetCornerStyle,
        thickness_both_sides: bool,
        fallback_normal: Vec3,
    ) -> Vec<u64> {
        if distance.abs() < 1e-4 && !thickness_both_sides {
            return Vec::new();
        }
        let target_list: Vec<EdgeTargetRef> = if targets.is_empty() {
            self.addressable_edges()
        } else {
            targets.to_vec()
        };
        let mut created_ids = Vec::new();

        for tgt in target_list {
            let support_n = self.support.frame().map(|(_, _, _, n)| n.normalize_or_zero());
            let mut conic_center_radii: Option<(Vec3, Vec3, Vec3, Vec3, bool, f32, f32)> =
                Option::None;
            let mut curve_normal = support_n.unwrap_or_else(|| fallback_normal.normalize_or_zero());

            if let EdgeTargetRef::Segment(sid) = tgt
                && let Some(seg) = self.segments.iter().find(|s| s.id == sid)
            {
                let pts_w = self.vec3_points();
                if matches!(
                    seg.kind,
                    CurvePrimitiveKind::Circle | CurvePrimitiveKind::Ellipse
                ) {
                    if seg.point_indices.len() == 3 {
                        let c = pts_w[seg.point_indices[0]];
                        let p1 = pts_w[seg.point_indices[1]];
                        let p2 = pts_w[seg.point_indices[2]];
                        let u_vec = p1 - c;
                        let v_vec = p2 - c;
                        let r1 = u_vec.length();
                        let r2 = v_vec.length();
                        if let Some(cn) = u_vec.cross(v_vec).try_normalize() {
                            curve_normal = cn;
                        } else if let Some(pn) = seg.plane_normal.map(Vec3::from_array)
                            && pn.length_squared() > 1e-6
                        {
                            curve_normal = pn.normalize();
                        }
                        if r1 > 1e-4 && r2 > 1e-4 {
                            let u = u_vec / r1;
                            let v = (v_vec - u * v_vec.dot(u))
                                .try_normalize()
                                .unwrap_or_else(|| curve_normal.cross(u).normalize_or_zero());
                            conic_center_radii = Some((c, u, v, curve_normal, true, r1, r2));
                        }
                    } else if seg.point_indices.len() == 2 && seg.kind == CurvePrimitiveKind::Circle
                    {
                        let c = pts_w[seg.point_indices[0]];
                        let rim = pts_w[seg.point_indices[1]];
                        let rv = rim - c;
                        let ra = rv.length();
                        if let Some(pn) = seg.plane_normal.map(Vec3::from_array)
                            && pn.length_squared() > 1e-6
                        {
                            curve_normal = pn.normalize();
                        }
                        if ra > 1e-4 {
                            let u = rv / ra;
                            let v = curve_normal.cross(u).normalize_or_zero();
                            conic_center_radii = Some((c, u, v, curve_normal, true, ra, ra));
                        }
                    }
                } else if let Some(pn) = seg.plane_normal.map(Vec3::from_array)
                    && pn.length_squared() > 1e-6
                    && support_n.is_none()
                {
                    curve_normal = pn.normalize();
                }
            }
            if curve_normal.length_squared() < 1e-6 {
                curve_normal = Vec3::Z;
            }

            // Concentric exact Circle / Ellipse offset
            if let Some((c, u, v, n, true, r1, r2)) = conic_center_radii {
                let offsets: Vec<f32> = if thickness_both_sides {
                    let ad = distance.abs().max(0.05);
                    vec![ad, -ad]
                } else {
                    vec![distance]
                };
                for off_d in offsets {
                    let nr1 = r1 + off_d;
                    let nr2 = r2 + off_d;
                    if nr1 > 1e-3 && nr2 > 1e-3 {
                        let p1 = c + u * nr1;
                        let p2 = c + v * nr2;
                        if let Some((cid, _)) = self.create_radius_pair_circle_ellipse(c, p1, p2, n)
                        {
                            created_ids.push(cid);
                        }
                    }
                }
                continue;
            }

            let poly = self.evaluate_target_raw_polyline(tgt, curve_normal, 0.01);
            if poly.len() < 2 {
                continue;
            }
            let closed = self.is_target_closed(tgt)
                || poly
                    .first()
                    .zip(poly.last())
                    .is_some_and(|(a, b)| a.distance_squared(*b) < 1e-6);

            if thickness_both_sides {
                let ad = distance.abs().max(0.05);
                if closed {
                    for sd in [ad, -ad] {
                        let off = offset_polyline_in_plane(&poly, true, curve_normal, sd, style);
                        if off.len() >= 3
                            && let Some(sid) =
                                self.add_polyline_curve(&off, true, Some(curve_normal))
                        {
                            created_ids.push(sid);
                        }
                    }
                } else {
                    let pos = offset_polyline_in_plane(&poly, false, curve_normal, ad, style);
                    let neg = offset_polyline_in_plane(&poly, false, curve_normal, -ad, style);
                    if pos.len() >= 2 && neg.len() >= 2 {
                        let mut loop_pts = pos.clone();
                        if style == OffsetCornerStyle::Arc {
                            let c_end = *poly.last().unwrap();
                            let t_end = (c_end - poly[poly.len() - 2]).normalize_or_zero();
                            append_cap_arc(
                                &mut loop_pts,
                                c_end,
                                *pos.last().unwrap(),
                                *neg.last().unwrap(),
                                curve_normal,
                                Some(t_end),
                            );
                        }
                        for p in neg.into_iter().rev() {
                            if loop_pts.last().is_none_or(|q| q.distance_squared(p) > 1e-8) {
                                loop_pts.push(p);
                            }
                        }
                        if style == OffsetCornerStyle::Arc {
                            let c_start = poly[0];
                            let t_start = (poly[0] - poly[1]).normalize_or_zero();
                            let n_start = loop_pts.last().copied().unwrap();
                            let p_start = pos[0];
                            append_cap_arc(
                                &mut loop_pts,
                                c_start,
                                n_start,
                                p_start,
                                curve_normal,
                                Some(t_start),
                            );
                        }
                        if loop_pts.len() >= 3
                            && let Some(sid) =
                                self.add_polyline_curve(&loop_pts, true, Some(curve_normal))
                        {
                            created_ids.push(sid);
                        }
                    }
                }
            } else {
                let off = offset_polyline_in_plane(&poly, closed, curve_normal, distance, style);
                let min_len = if closed { 3 } else { 2 };
                if off.len() >= min_len
                    && let Some(sid) = self.add_polyline_curve(&off, closed, Some(curve_normal))
                {
                    created_ids.push(sid);
                }
            }
        }
        created_ids
    }

    fn add_polyline_curve(
        &mut self,
        pts_in: &[Vec3],
        closed: bool,
        plane_normal: Option<Vec3>,
    ) -> Option<u64> {
        let mut pts = Vec::with_capacity(pts_in.len());
        for &p in pts_in {
            if pts.last().is_none_or(|q: &Vec3| q.distance_squared(p) > 1e-8) {
                pts.push(p);
            }
        }
        if closed
            && pts.len() >= 2
            && pts[0].distance_squared(*pts.last().unwrap()) < 1e-8
        {
            pts.pop();
        }
        let min_pts = if closed { 3 } else { 2 };
        if pts.len() < min_pts {
            return Option::None;
        }
        let mut indices = Vec::with_capacity(pts.len());
        for p in pts {
            let proj = self.support.project_point(p);
            indices.push(self.add_point(proj));
        }
        let w = vec![1.0; indices.len()];
        let id = self.alloc_id();
        self.segments.push(CurveSegment {
            id,
            kind: CurvePrimitiveKind::Polyline,
            point_indices: indices,
            closed,
            weights: w,
            plane_normal: plane_normal.map(|n| n.to_array()),
            expanded: true,
            ..Default::default()
        });
        Some(id)
    }

    /// Captures an explicit plane normal on a segment (used when switching a 3D group to Circle/Ellipse).
    pub fn ensure_segment_plane_normal(&mut self, seg_id: u64, fallback_n: Vec3) {
        let support_n = self.support.frame().map(|(_, _, _, n)| n.normalize_or_zero());
        let Some(seg) = self.segments.iter_mut().find(|s| s.id == seg_id) else {
            return;
        };
        if let Some(sn) = support_n {
            seg.plane_normal = Some(sn.to_array());
            return;
        }
        if seg.plane_normal.is_some_and(|a| Vec3::from_array(a).length_squared() > 1e-6) {
            return;
        }
        let mut n = fallback_n.normalize_or_zero();
        if seg.point_indices.len() >= 3
            && let (Some(p0), Some(p1), Some(p2)) = (
                self.points.get(seg.point_indices[0]).map(|a| Vec3::from_array(*a)),
                self.points.get(seg.point_indices[1]).map(|a| Vec3::from_array(*a)),
                self.points.get(seg.point_indices[2]).map(|a| Vec3::from_array(*a)),
            )
        {
            let cr = (p1 - p0).cross(p2 - p0);
            if cr.length_squared() > 1e-6 {
                n = cr.normalize();
            }
        }
        if n.length_squared() < 1e-6 {
            n = Vec3::Z;
        }
        seg.plane_normal = Some(n.to_array());
    }

    pub fn change_segment_kind(&mut self, seg_id: u64, new_kind: CurvePrimitiveKind) -> bool {
        let support_n = self.support.frame().map(|(_, _, _, n)| n.normalize_or_zero());
        let Some(seg) = self.segments.iter_mut().find(|s| s.id == seg_id) else {
            return false;
        };
        if !new_kind.is_valid_for_count(seg.point_indices.len()) {
            return false;
        }
        seg.kind = new_kind;
        if !new_kind.supports_closed() {
            seg.closed = false;
        }
        if matches!(
            new_kind,
            CurvePrimitiveKind::Circle
                | CurvePrimitiveKind::Ellipse
                | CurvePrimitiveKind::ArcThreePoint
                | CurvePrimitiveKind::CenterArc
                | CurvePrimitiveKind::ArcTwoAndMidPoint
                | CurvePrimitiveKind::Parabola
        ) {
            if let Some(sn) = support_n {
                seg.plane_normal = Some(sn.to_array());
            } else if seg.plane_normal.is_none() {
                seg.plane_normal = Some(Vec3::Z.to_array());
            }
        }
        true
    }

    pub fn delete_segment(&mut self, seg_id: u64) -> bool {
        let before = self.segments.len();
        self.segments.retain(|s| s.id != seg_id);
        let removed = self.segments.len() != before;
        if removed {
            for ch in &mut self.chains {
                ch.segment_ids.retain(|&id| id != seg_id);
                ch.member_refs
                    .retain(|r| *r != EdgeTargetRef::Segment(seg_id));
            }
            self.release_pins_for_target(EdgeTargetRef::Segment(seg_id));
            self.prune_degenerate_chains();
        }
        removed
    }

    pub fn reorder_point_in_segment(
        &mut self,
        seg_id: u64,
        from_local: usize,
        to_local: usize,
    ) -> bool {
        let Some(seg) = self.segments.iter_mut().find(|s| s.id == seg_id) else {
            return false;
        };
        let len = seg.point_indices.len();
        if from_local >= len || to_local >= len || from_local == to_local {
            return false;
        }
        let item = seg.point_indices.remove(from_local);
        seg.point_indices.insert(to_local, item);
        if seg.weights.len() == len {
            let w = seg.weights.remove(from_local);
            seg.weights.insert(to_local, w);
        }
        true
    }

    pub fn reorder_segment_in_chain(
        &mut self,
        chain_id: u64,
        from_local: usize,
        to_local: usize,
    ) -> bool {
        let Some(ch) = self.chains.iter_mut().find(|c| c.id == chain_id) else {
            return false;
        };
        if ch.member_refs.is_empty() && !ch.segment_ids.is_empty() {
            ch.member_refs = ch
                .segment_ids
                .iter()
                .map(|&id| EdgeTargetRef::Segment(id))
                .collect();
        }
        let len = ch.member_refs.len();
        if from_local >= len || to_local >= len || from_local == to_local {
            return false;
        }
        let item = ch.member_refs.remove(from_local);
        ch.member_refs.insert(to_local, item);
        ch.segment_ids = ch
            .member_refs
            .iter()
            .filter_map(|r| match r {
                EdgeTargetRef::Segment(id) => Some(*id),
                _ => Option::None,
            })
            .collect();
        true
    }

    pub fn toggle_segment_closed(&mut self, seg_id: u64) -> bool {
        let Some(seg) = self.segments.iter_mut().find(|s| s.id == seg_id) else {
            return false;
        };
        if !seg.effective_kind().supports_closed() || seg.point_indices.len() < 3 {
            return false;
        }
        seg.closed = !seg.closed;
        true
    }

    pub fn toggle_segment_construction(&mut self, seg_id: u64) -> bool {
        if let Some(seg) = self.segments.iter_mut().find(|s| s.id == seg_id) {
            seg.is_construction = !seg.is_construction;
            true
        } else {
            false
        }
    }

    pub fn toggle_chain_closed(&mut self, chain_id: u64) -> bool {
        if let Some(ch) = self.chains.iter_mut().find(|c| c.id == chain_id) {
            ch.closed = !ch.closed;
            true
        } else {
            false
        }
    }

    pub fn set_segment_point_handle_mode(
        &mut self,
        seg_id: u64,
        pt_idx: usize,
        new_mode: BezierHandleMode,
    ) -> bool {
        let pts = self.vec3_points();
        let Some(seg) = self.segments.iter_mut().find(|s| s.id == seg_id) else {
            return false;
        };
        if !seg.point_indices.contains(&pt_idx) {
            return false;
        }
        let resolved =
            resolved_handles_for_curve(&pts, &seg.point_indices, &seg.handles, seg.closed);
        let local_pos = seg
            .point_indices
            .iter()
            .position(|&p| p == pt_idx)
            .unwrap_or(0);
        let (cur_in, cur_out) = resolved
            .get(local_pos)
            .copied()
            .unwrap_or((Vec3::ZERO, Vec3::ZERO));
        apply_handle_mode_transition(seg.handle_entry_mut(pt_idx), cur_in, cur_out, new_mode);
        true
    }

    pub fn set_chain_point_handle_mode(
        &mut self,
        chain_id: u64,
        pt_idx: usize,
        new_mode: BezierHandleMode,
    ) -> bool {
        let pts = self.vec3_points();
        let Some(chain_pts) = self.chain_ordered_points(chain_id, &pts) else {
            return false;
        };
        if !chain_pts.contains(&pt_idx) {
            return false;
        }
        let Some(ch) = self.chains.iter_mut().find(|c| c.id == chain_id) else {
            return false;
        };
        let resolved = resolved_handles_for_curve(&pts, &chain_pts, &ch.spline_handles, ch.closed);
        let local_pos = chain_pts.iter().position(|&p| p == pt_idx).unwrap_or(0);
        let (cur_in, cur_out) = resolved
            .get(local_pos)
            .copied()
            .unwrap_or((Vec3::ZERO, Vec3::ZERO));
        apply_handle_mode_transition(ch.handle_entry_mut(pt_idx), cur_in, cur_out, new_mode);
        true
    }

    pub fn apply_handle_drag(
        &mut self,
        target: HandleTarget,
        pt_idx: usize,
        is_out: bool,
        new_offset: Vec3,
        alt_free: bool,
    ) {
        let pts = self.vec3_points();
        match target {
            HandleTarget::Segment(seg_id) => {
                let Some(seg) = self.segments.iter_mut().find(|s| s.id == seg_id) else {
                    return;
                };
                let resolved =
                    resolved_handles_for_curve(&pts, &seg.point_indices, &seg.handles, seg.closed);
                let local_pos = seg
                    .point_indices
                    .iter()
                    .position(|&p| p == pt_idx)
                    .unwrap_or(0);
                let (cur_in, cur_out) = resolved
                    .get(local_pos)
                    .copied()
                    .unwrap_or((Vec3::ZERO, Vec3::ZERO));
                let entry = seg.handle_entry_mut(pt_idx);
                update_handle_entry_on_drag(entry, cur_in, cur_out, is_out, new_offset, alt_free);
            }
            HandleTarget::Chain(chain_id) => {
                let Some(chain_pts) = self.chain_ordered_points(chain_id, &pts) else {
                    return;
                };
                let Some(ch) = self.chains.iter_mut().find(|c| c.id == chain_id) else {
                    return;
                };
                let resolved =
                    resolved_handles_for_curve(&pts, &chain_pts, &ch.spline_handles, ch.closed);
                let local_pos = chain_pts.iter().position(|&p| p == pt_idx).unwrap_or(0);
                let (cur_in, cur_out) = resolved
                    .get(local_pos)
                    .copied()
                    .unwrap_or((Vec3::ZERO, Vec3::ZERO));
                let entry = ch.handle_entry_mut(pt_idx);
                update_handle_entry_on_drag(entry, cur_in, cur_out, is_out, new_offset, alt_free);
            }
            _ => {}
        }
    }

    pub fn chain_ordered_points(&self, chain_id: u64, pts: &[Vec3]) -> Option<Vec<usize>> {
        let ch = self.chains.iter().find(|c| c.id == chain_id)?;
        let mut out: Vec<usize> = Vec::new();
        for member in ch.effective_members() {
            if let EdgeTargetRef::Segment(sid) = member
                && let Some(seg) = self.segments.iter().find(|s| s.id == sid)
            {
                for &pi in &seg.point_indices {
                    if let Some(&last_pi) = out.last() {
                        if last_pi == pi {
                            continue;
                        }
                        if let (Some(&a), Some(&b)) = (pts.get(last_pi), pts.get(pi))
                            && (a - b).length_squared() < 1e-8
                        {
                            continue;
                        }
                    }
                    if !out.contains(&pi) {
                        out.push(pi);
                    }
                }
            }
        }
        Some(out)
    }

    fn prune_degenerate_chains(&mut self) {
        let valid_segs: BTreeSet<u64> = self.segments.iter().map(|s| s.id).collect();
        let valid_splits: BTreeSet<u64> = self.splits.iter().map(|s| s.id).collect();
        for ch in &mut self.chains {
            ch.segment_ids.retain(|id| valid_segs.contains(id));
            ch.member_refs.retain(|r| match r {
                EdgeTargetRef::Segment(id) => valid_segs.contains(id),
                EdgeTargetRef::SplitPiece { split_id, .. } => valid_splits.contains(split_id),
                EdgeTargetRef::Chain(id) => *id != ch.id,
            });
        }
        self.chains.retain(|ch| ch.effective_members().len() >= 2);
    }

    pub fn remove_points(&mut self, remove_indices: &[usize]) {
        if remove_indices.is_empty() {
            return;
        }
        let remove_set: BTreeSet<usize> = remove_indices
            .iter()
            .copied()
            .filter(|&i| i < self.points.len())
            .collect();
        if remove_set.is_empty() {
            return;
        }

        let mut remap: Vec<Option<usize>> = Vec::with_capacity(self.points.len());
        let mut new_points = Vec::with_capacity(self.points.len().saturating_sub(remove_set.len()));
        let mut new_weights = Vec::with_capacity(new_points.capacity());
        for (old_i, pt) in self.points.iter().enumerate() {
            if remove_set.contains(&old_i) {
                remap.push(Option::None);
            } else {
                let new_i = new_points.len();
                new_points.push(*pt);
                new_weights.push(self.point_weights.get(old_i).copied().unwrap_or(1.0));
                remap.push(Some(new_i));
            }
        }
        self.points = new_points;
        self.point_weights = new_weights;

        let old_pins = std::mem::take(&mut self.point_pins);
        for (old_i, pin) in old_pins {
            if let Some(Some(ni)) = remap.get(old_i) {
                self.point_pins.insert(*ni, pin);
            }
        }

        let mut new_segs = Vec::with_capacity(self.segments.len());
        for mut seg in self.segments.drain(..) {
            let mut next_idx = Vec::with_capacity(seg.point_indices.len());
            let mut next_w = Vec::with_capacity(seg.point_indices.len());
            for (pos, &old_i) in seg.point_indices.iter().enumerate() {
                if let Some(Some(ni)) = remap.get(old_i) {
                    next_idx.push(*ni);
                    next_w.push(seg.weights.get(pos).copied().unwrap_or(1.0));
                }
            }
            seg.handles = seg
                .handles
                .into_iter()
                .filter_map(|mut h| {
                    remap.get(h.point_idx).copied().flatten().map(|ni| {
                        h.point_idx = ni;
                        h
                    })
                })
                .collect();

            if !next_idx.is_empty() {
                let norm_k = seg.kind.normalized_for_group(next_idx.len());
                if next_idx.len() == 1
                    && !matches!(seg.kind, CurvePrimitiveKind::Polyline | CurvePrimitiveKind::None)
                {
                    if seg.is_construction && matches!(seg.kind, CurvePrimitiveKind::Line) {
                        continue;
                    }
                    seg.kind = CurvePrimitiveKind::Polyline;
                    seg.closed = false;
                } else if !norm_k.is_valid_for_count(next_idx.len()) {
                    seg.kind = CurvePrimitiveKind::Polyline;
                    if next_idx.len() < 3 {
                        seg.closed = false;
                    }
                } else {
                    seg.kind = norm_k;
                }
                seg.point_indices = next_idx;
                seg.weights = next_w;
                new_segs.push(seg);
            }
        }
        self.segments = new_segs;

        self.splits.retain_mut(|sp| {
            sp.marks.retain_mut(|m| {
                if let Some(Some(ni)) = remap.get(m.point_idx).copied() {
                    m.point_idx = ni;
                    true
                } else {
                    false
                }
            });
            sp.split_points = sp
                .split_points
                .iter()
                .filter_map(|&old| remap.get(old).copied().flatten())
                .collect();
            !sp.marks.is_empty() || !sp.split_points.is_empty()
        });
        self.trims.retain_mut(|tr| {
            let (Some(Some(na)), Some(Some(nb))) =
                (remap.get(tr.pt_a).copied(), remap.get(tr.pt_b).copied())
            else {
                return false;
            };
            tr.pt_a = na;
            tr.pt_b = nb;
            true
        });
        let valid_segs: BTreeSet<u64> = self.segments.iter().map(|s| s.id).collect();
        let valid_chains: BTreeSet<u64> = self.chains.iter().map(|c| c.id).collect();
        let valid_splits: BTreeSet<u64> = self.splits.iter().map(|s| s.id).collect();
        let target_still_valid = |tgt: EdgeFixTarget, segs: &[CurveSegment], splits: &BTreeSet<u64>| -> bool {
            match tgt {
                EdgeFixTarget::SegmentEdge { seg_id, edge_idx } => segs.iter().any(|s| {
                    s.id == seg_id
                        && s.point_indices.len() >= 2
                        && edge_idx < if s.closed { s.point_indices.len() } else { s.point_indices.len() - 1 }
                }),
                EdgeFixTarget::CurveSegment(seg_id) => segs.iter().any(|s| s.id == seg_id && s.point_indices.len() >= 2),
                EdgeFixTarget::SplitPiece { split_id, .. } => splits.contains(&split_id),
                EdgeFixTarget::GlobalAxis(_)
                | EdgeFixTarget::LocalDatumAxis(_)
                | EdgeFixTarget::GridLine { .. } => true,
            }
        };
        let segs_snapshot = &self.segments;
        self.constraints.retain_mut(|cn| {
            let remap_anchor_opt = |opt: Option<ConstraintAnchor>| -> Option<Option<ConstraintAnchor>> {
                match opt {
                    Some(a) => a.remap_after_remove(&remap).map(Some),
                    Option::None => Some(Option::None),
                }
            };
            match cn.kind {
                SketchConstraintKind::PointOnObject => {
                    let Some(na) = cn.pt_a.remap_after_remove(&remap) else {
                        return false;
                    };
                    cn.pt_a = na;
                    cn.pt_b = na;
                    cn.edge_target
                        .is_some_and(|t| target_still_valid(t, segs_snapshot, &valid_splits))
                }
                SketchConstraintKind::Tangent => {
                    if let Some(a_rem) = cn.pt_a.remap_after_remove(&remap) {
                        cn.pt_a = a_rem;
                        cn.pt_b = a_rem;
                    } else {
                        cn.pt_a = ConstraintAnchor::WorldOrigin;
                        cn.pt_b = ConstraintAnchor::WorldOrigin;
                    }
                    cn.edge_target
                        .is_some_and(|t| target_still_valid(t, segs_snapshot, &valid_splits))
                        && cn.edge_target_b
                            .is_some_and(|t| target_still_valid(t, segs_snapshot, &valid_splits))
                }
                SketchConstraintKind::Equal if cn.edge_target.is_some() && cn.edge_target_b.is_some() => {
                    cn.edge_target
                        .is_some_and(|t| target_still_valid(t, segs_snapshot, &valid_splits))
                        && cn.edge_target_b
                            .is_some_and(|t| target_still_valid(t, segs_snapshot, &valid_splits))
                }
                _ => {
                    let (Some(na), Some(nb)) = (
                        cn.pt_a.remap_after_remove(&remap),
                        cn.pt_b.remap_after_remove(&remap),
                    ) else {
                        return false;
                    };
                    cn.pt_a = na;
                    cn.pt_b = nb;
                    match cn.kind {
                        SketchConstraintKind::Distance
                        | SketchConstraintKind::Coincident
                        | SketchConstraintKind::Horizontal
                        | SketchConstraintKind::Vertical => na != nb,
                        SketchConstraintKind::Fixed => {
                            cn.pt_b = na;
                            true
                        }
                        SketchConstraintKind::Angle => {
                            let Some(nc) = cn.pt_c.and_then(|c| c.remap_after_remove(&remap)) else {
                                return false;
                            };
                            cn.pt_c = Some(nc);
                            if let Some(old_d) = cn.pt_d {
                                let Some(nd) = old_d.remap_after_remove(&remap) else {
                                    return false;
                                };
                                cn.pt_d = Some(nd);
                                na != nb && nc != nd
                            } else {
                                na != nb && nb != nc && na != nc
                            }
                        }
                        SketchConstraintKind::Parallel
                        | SketchConstraintKind::Perpendicular
                        | SketchConstraintKind::Equal => {
                            let (Some(Some(nc)), Some(Some(nd))) =
                                (remap_anchor_opt(cn.pt_c), remap_anchor_opt(cn.pt_d))
                            else {
                                return false;
                            };
                            cn.pt_c = Some(nc);
                            cn.pt_d = Some(nd);
                            na != nb && nc != nd
                        }
                        SketchConstraintKind::Symmetry => {
                            if let Some(tgt) = cn.edge_target {
                                na != nb && target_still_valid(tgt, segs_snapshot, &valid_splits)
                            } else if let Some(nc) = cn.pt_c.and_then(|c| c.remap_after_remove(&remap)) {
                                cn.pt_c = Some(nc);
                                if let Some(old_d) = cn.pt_d {
                                    let Some(nd) = old_d.remap_after_remove(&remap) else {
                                        return false;
                                    };
                                    cn.pt_d = Some(nd);
                                    na != nb && nc != nd
                                } else {
                                    na != nb && na != nc && nb != nc
                                }
                            } else {
                                false
                            }
                        }
                        SketchConstraintKind::PointOnObject | SketchConstraintKind::Tangent => true,
                    }
                }
            }
        });
        self.blends.retain_mut(|bl| {
            let side_ok = |edge: Option<EdgeTargetRef>, ext: Option<&ExternalEdgeRef>| {
                if ext.is_some_and(|e| e.cached_polyline.len() >= 2) {
                    return true;
                }
                match edge {
                    Some(EdgeTargetRef::Segment(id)) => valid_segs.contains(&id),
                    Some(EdgeTargetRef::Chain(id)) => valid_chains.contains(&id),
                    Some(EdgeTargetRef::SplitPiece { split_id, .. }) => {
                        valid_splits.contains(&split_id)
                    }
                    Option::None => false,
                }
            };
            if !side_ok(bl.edge_a, bl.ext_a.as_ref()) || !side_ok(bl.edge_b, bl.ext_b.as_ref()) {
                return false;
            }
            if let Some(old_a) = bl.pt_a {
                let Some(new_a) = remap.get(old_a).copied().flatten() else {
                    return false;
                };
                bl.pt_a = Some(new_a);
            }
            if let Some(old_b) = bl.pt_b {
                let Some(new_b) = remap.get(old_b).copied().flatten() else {
                    return false;
                };
                bl.pt_b = Some(new_b);
            }
            true
        });

        for ch in &mut self.chains {
            ch.spline_handles = ch
                .spline_handles
                .iter()
                .filter_map(|h| {
                    remap.get(h.point_idx).copied().flatten().map(|ni| {
                        let mut nh = *h;
                        nh.point_idx = ni;
                        nh
                    })
                })
                .collect();
        }
        self.prune_degenerate_chains();
    }

    /// Transforms points & custom handles when a Dependent sketch tracks an updated parent Datum Plane frame.
    pub fn sync_to_plane_frame(
        &mut self,
        plane_name: String,
        plane_uid: u64,
        new_o: Vec3,
        new_u: Vec3,
        new_v: Vec3,
        new_n: Vec3,
    ) -> bool {
        let Some((old_o, old_u, old_v, old_n)) = self.support.frame() else {
            return false;
        };
        let uid_opt = (plane_uid != 0).then_some(plane_uid);
        let unchanged = (old_o - new_o).length_squared() < 1e-9
            && (old_u - new_u).length_squared() < 1e-9
            && (old_v - new_v).length_squared() < 1e-9
            && (old_n - new_n).length_squared() < 1e-9
            && self.support.display_name() == format!("Plane · {plane_name}")
            && self.support.plane_uid() == uid_opt;
        if unchanged {
            return false;
        }

        let xform_vec = |v: Vec3| -> Vec3 {
            let cu = v.dot(old_u);
            let cv = v.dot(old_v);
            let cn = v.dot(old_n);
            new_u * cu + new_v * cv + new_n * cn
        };
        for p in &mut self.points {
            let rel = Vec3::from_array(*p) - old_o;
            *p = (new_o + xform_vec(rel)).to_array();
        }
        for seg in &mut self.segments {
            for h in &mut seg.handles {
                h.in_offset = xform_vec(Vec3::from_array(h.in_offset)).to_array();
                h.out_offset = xform_vec(Vec3::from_array(h.out_offset)).to_array();
            }
            if let Some(n_arr) = seg.plane_normal {
                let tn = xform_vec(Vec3::from_array(n_arr)).normalize_or_zero();
                seg.plane_normal = Some(if tn.length_squared() > 1e-6 { tn } else { new_n }.to_array());
            }
        }
        for ch in &mut self.chains {
            for h in &mut ch.spline_handles {
                h.in_offset = xform_vec(Vec3::from_array(h.in_offset)).to_array();
                h.out_offset = xform_vec(Vec3::from_array(h.out_offset)).to_array();
            }
        }
        let dep = self.support.is_dependent();
        self.support = SketchPlaneSupport::CustomPlane {
            plane_name,
            origin: new_o.to_array(),
            u_axis: new_u.to_array(),
            v_axis: new_v.to_array(),
            normal: new_n.to_array(),
            plane_uid: uid_opt.or_else(|| self.support.plane_uid()),
            dependent: dep,
        };
        self.sync_pinned_points(new_n);
        true
    }

    /// Merges two vertices (`keep_idx` survives; `drop_idx` is deleted and every curve/split/trim/constraint
    /// reference is cleanly rewired onto `keep_idx`), enabling parametric coincident closures.
    pub fn merge_vertices(&mut self, keep_idx: usize, drop_idx: usize) -> bool {
        if keep_idx >= self.points.len()
            || drop_idx >= self.points.len()
            || keep_idx == drop_idx
        {
            return false;
        }

        // Guard against collapsing two vertices of the same conic onto each other, and
        // rigidly translate unshared conic rim points when merging its center to an external vertex.
        let keep_p = Vec3::from_array(self.points[keep_idx]);
        let drop_p = Vec3::from_array(self.points[drop_idx]);
        let delta = keep_p - drop_p;
        if delta.length_squared() > 1e-10 {
            let mut move_indices = Vec::new();
            for seg in &self.segments {
                if matches!(
                    seg.kind,
                    CurvePrimitiveKind::Circle | CurvePrimitiveKind::Ellipse
                ) && seg.point_indices.first().copied() == Some(drop_idx)
                    && !seg.point_indices.contains(&keep_idx)
                {
                    for &pi in &seg.point_indices[1..] {
                        let used_externally = self.segments.iter().any(|other| {
                            other.id != seg.id
                                && !other.is_construction
                                && other.point_indices.contains(&pi)
                        }) || self.constraints.iter().any(|cn| {
                            cn.kind == SketchConstraintKind::Fixed
                                && cn.pt_a == ConstraintAnchor::Point(pi)
                        });
                        if !used_externally && !move_indices.contains(&pi) {
                            move_indices.push(pi);
                        }
                    }
                }
            }
            for pi in move_indices {
                if let Some(p) = self.points.get_mut(pi) {
                    *p = self
                        .support
                        .project_point(Vec3::from_array(*p) + delta)
                        .to_array();
                }
            }
        }

        if !self.point_pins.contains_key(&keep_idx)
            && let Some(pin) = self.point_pins.get(&drop_idx).copied()
        {
            self.point_pins.insert(keep_idx, pin);
        }
        self.point_pins.remove(&drop_idx);

        for seg in &mut self.segments {
            let is_conic = matches!(
                seg.kind,
                CurvePrimitiveKind::Circle | CurvePrimitiveKind::Ellipse
            );
            let mut next_idx = Vec::with_capacity(seg.point_indices.len());
            let mut next_w = Vec::with_capacity(seg.point_indices.len());
            for (pos, &pi) in seg.point_indices.iter().enumerate() {
                let mapped = if pi == drop_idx { keep_idx } else { pi };
                if is_conic {
                    if next_idx.contains(&mapped) {
                        continue;
                    }
                } else if next_idx.last().copied() == Some(mapped) {
                    continue;
                }
                next_idx.push(mapped);
                next_w.push(seg.weights.get(pos).copied().unwrap_or(1.0));
            }
            seg.point_indices = next_idx;
            seg.weights = next_w;

            let has_keep_h = seg.handles.iter().any(|h| h.point_idx == keep_idx);
            if has_keep_h {
                seg.handles.retain(|h| h.point_idx != drop_idx);
            } else {
                for h in &mut seg.handles {
                    if h.point_idx == drop_idx {
                        h.point_idx = keep_idx;
                    }
                }
            }
        }
        for ch in &mut self.chains {
            let has_keep_h = ch.spline_handles.iter().any(|h| h.point_idx == keep_idx);
            if has_keep_h {
                ch.spline_handles.retain(|h| h.point_idx != drop_idx);
            } else {
                for h in &mut ch.spline_handles {
                    if h.point_idx == drop_idx {
                        h.point_idx = keep_idx;
                    }
                }
            }
        }
        for sp in &mut self.splits {
            let mut seen = BTreeSet::new();
            sp.marks.retain_mut(|m| {
                if m.point_idx == drop_idx {
                    m.point_idx = keep_idx;
                }
                seen.insert(m.point_idx)
            });
            let mut seen_pts = BTreeSet::new();
            sp.split_points.retain_mut(|pi| {
                if *pi == drop_idx {
                    *pi = keep_idx;
                }
                seen_pts.insert(*pi)
            });
        }
        self.trims.retain_mut(|tr| {
            if tr.pt_a == drop_idx {
                tr.pt_a = keep_idx;
            }
            if tr.pt_b == drop_idx {
                tr.pt_b = keep_idx;
            }
            tr.pt_a != tr.pt_b
        });
        self.constraints.retain_mut(|cn| {
            cn.pt_a = cn.pt_a.remap_after_merge(keep_idx, drop_idx);
            cn.pt_b = cn.pt_b.remap_after_merge(keep_idx, drop_idx);
            if let Some(c) = cn.pt_c {
                cn.pt_c = Some(c.remap_after_merge(keep_idx, drop_idx));
            }
            if let Some(d) = cn.pt_d {
                cn.pt_d = Some(d.remap_after_merge(keep_idx, drop_idx));
            }
            match cn.kind {
                SketchConstraintKind::Distance
                | SketchConstraintKind::Coincident
                | SketchConstraintKind::Horizontal
                | SketchConstraintKind::Vertical => cn.pt_a != cn.pt_b,
                SketchConstraintKind::Fixed
                | SketchConstraintKind::PointOnObject
                | SketchConstraintKind::Tangent => true,
                SketchConstraintKind::Angle => cn.pt_c.is_some_and(|c| {
                    if let Some(d) = cn.pt_d {
                        cn.pt_a != cn.pt_b && c != d
                    } else {
                        cn.pt_a != cn.pt_b && cn.pt_b != c && cn.pt_a != c
                    }
                }),
                SketchConstraintKind::Parallel | SketchConstraintKind::Perpendicular => {
                    cn.pt_c.zip(cn.pt_d).is_some_and(|(c, d)| cn.pt_a != cn.pt_b && c != d)
                }
                SketchConstraintKind::Equal => {
                    (cn.edge_target.is_some() && cn.edge_target_b.is_some())
                        || cn.pt_c.zip(cn.pt_d).is_some_and(|(c, d)| cn.pt_a != cn.pt_b && c != d)
                }
                SketchConstraintKind::Symmetry => {
                    cn.pt_a != cn.pt_b
                        && (cn.edge_target.is_some()
                            || cn.pt_c.is_some_and(|c| {
                                if let Some(d) = cn.pt_d {
                                    c != d
                                } else {
                                    cn.pt_a != c && cn.pt_b != c
                                }
                            }))
                }
            }
        });
        for bl in &mut self.blends {
            if bl.pt_a == Some(drop_idx) {
                bl.pt_a = Some(keep_idx);
            }
            if bl.pt_b == Some(drop_idx) {
                bl.pt_b = Some(keep_idx);
            }
        }

        self.remove_points(&[drop_idx]);
        true
    }

    /// Returns `(x_axis, y_axis, z_axis)` used by local Distance & Angle constraints (plane-local `(u, v, n)` when on a plane, else world XYZ).
    pub fn constraint_local_axes(&self) -> (Vec3, Vec3, Vec3) {
        if let Some((_, u, v, n)) = self.support.frame() {
            (u.normalize_or_zero(), v.normalize_or_zero(), n.normalize_or_zero())
        } else {
            (Vec3::X, Vec3::Y, Vec3::Z)
        }
    }

    /// Resolves any `ConstraintAnchor` (`Point`, `WorldOrigin`, or `PlaneOrigin`) into 3D coordinates.
    pub fn resolve_anchor_pos(&self, anchor: ConstraintAnchor, pts: &[Vec3]) -> Option<Vec3> {
        match anchor {
            ConstraintAnchor::Point(idx) => pts.get(idx).copied(),
            ConstraintAnchor::WorldOrigin => Some(Vec3::ZERO),
            ConstraintAnchor::PlaneOrigin => {
                Some(self.support.frame().map(|(o, ..)| o).unwrap_or(Vec3::ZERO))
            }
        }
    }

    pub fn is_valid_anchor(&self, anchor: ConstraintAnchor) -> bool {
        match anchor {
            ConstraintAnchor::Point(i) => i < self.points.len(),
            ConstraintAnchor::WorldOrigin => true,
            ConstraintAnchor::PlaneOrigin => self.support.frame().is_some(),
        }
    }

    /// Resolves the two oriented ray vectors `(u, v)` of an Angle constraint:
    /// - 3-point corner (`pt_d == None`): `u = pa - pb`, `v = pc - pb`
    /// - 4-point segment-pair (`pt_d == Some(pd)`): `u = pb - pa`, `v = pd - pc`
    pub fn angle_ray_vectors(&self, cn: &SketchConstraint, pts: &[Vec3]) -> Option<(Vec3, Vec3)> {
        let pa = self.resolve_anchor_pos(cn.pt_a, pts)?;
        let pb = self.resolve_anchor_pos(cn.pt_b, pts)?;
        let pc = cn.pt_c.and_then(|c| self.resolve_anchor_pos(c, pts))?;
        if let Some(pd_a) = cn.pt_d {
            let pd = self.resolve_anchor_pos(pd_a, pts)?;
            Some((pb - pa, pd - pc))
        } else {
            Some((pa - pb, pc - pb))
        }
    }

    /// Resolves the deterministic reference normal for an Angle constraint.
    pub fn angle_constraint_normal(
        &self,
        cn: &SketchConstraint,
        pa: Vec3,
        pb: Vec3,
        pc: Vec3,
        fallback_n: Vec3,
    ) -> Vec3 {
        if let Some((_, _, _, n)) = self.support.frame()
            && n.length_squared() > 1e-6
        {
            return n.normalize();
        }
        if cn.workplane != WorkplaneKind::Free3D {
            return cn.workplane.normal();
        }
        if let Some(arr) = cn.ref_normal {
            let rn = Vec3::from_array(arr);
            if rn.length_squared() > 1e-6 {
                return rn.normalize();
            }
        }
        let cross = (pa - pb).cross(pc - pb);
        if cross.length_squared() > 1e-8 {
            cross.normalize()
        } else if fallback_n.length_squared() > 1e-6 {
            fallback_n.normalize()
        } else {
            Vec3::Z
        }
    }

    /// Resolves the reference normal for a 3-point or 4-point Angle constraint.
    pub fn angle_constraint_normal_for_pts(
        &self,
        cn: &SketchConstraint,
        pts: &[Vec3],
        fallback_n: Vec3,
    ) -> Vec3 {
        if let Some((_, _, _, n)) = self.support.frame()
            && n.length_squared() > 1e-6
        {
            return n.normalize();
        }
        if cn.workplane != WorkplaneKind::Free3D {
            return cn.workplane.normal();
        }
        if let Some(arr) = cn.ref_normal {
            let rn = Vec3::from_array(arr);
            if rn.length_squared() > 1e-6 {
                return rn.normalize();
            }
        }
        if let Some((u, v)) = self.angle_ray_vectors(cn, pts) {
            let cr = u.cross(v);
            if cr.length_squared() > 1e-8 {
                return cr.normalize();
            }
        }
        if fallback_n.length_squared() > 1e-6 {
            fallback_n.normalize()
        } else {
            Vec3::Z
        }
    }

    /// Computes `[0, 360)` oriented degree angle for a 3-point or 4-point `Angle` constraint.
    pub fn measured_angle_deg_for_pts(
        &self,
        cn: &SketchConstraint,
        pts: &[Vec3],
        fallback_n: Vec3,
    ) -> f32 {
        let Some((u, v)) = self.angle_ray_vectors(cn, pts) else {
            return normalize_angle_360(cn.target_angle_deg);
        };
        let rot_n = self.angle_constraint_normal_for_pts(cn, pts, fallback_n);
        let u_p = (u - rot_n * u.dot(rot_n)).normalize_or_zero();
        let v_p = (v - rot_n * v.dot(rot_n)).normalize_or_zero();
        if u_p.length_squared() <= 1e-6 || v_p.length_squared() <= 1e-6 {
            return normalize_angle_360(cn.target_angle_deg);
        }
        let ccw_rad = rot_n
            .dot(u_p.cross(v_p))
            .atan2(u_p.dot(v_p))
            .rem_euclid(std::f32::consts::TAU);
        let deg_ccw = ccw_rad.to_degrees();
        let deg = if cn.inverted { 360.0 - deg_ccw } else { deg_ccw };
        normalize_angle_360(deg)
    }

    /// Computes `[0, 360)` oriented degree angle for `cn` respecting `cn.inverted` sweep direction.
    pub fn measured_angle_deg(
        &self,
        cn: &SketchConstraint,
        pa: Vec3,
        pb: Vec3,
        pc: Vec3,
        fallback_n: Vec3,
    ) -> f32 {
        let (u, v) = if cn.pt_d.is_some()
            && let Some(pd) = cn.pt_d.and_then(|d| {
                let pts = self.vec3_points();
                self.resolve_anchor_pos(d, &pts)
            })
        {
            (pb - pa, pd - pc)
        } else {
            (pa - pb, pc - pb)
        };
        let rot_n = self.angle_constraint_normal(cn, pa, pb, pc, fallback_n);
        let u_p = (u - rot_n * u.dot(rot_n)).normalize_or_zero();
        let v_p = (v - rot_n * v.dot(rot_n)).normalize_or_zero();
        if u_p.length_squared() <= 1e-6 || v_p.length_squared() <= 1e-6 {
            return normalize_angle_360(cn.target_angle_deg);
        }
        let ccw_rad = rot_n
            .dot(u_p.cross(v_p))
            .atan2(u_p.dot(v_p))
            .rem_euclid(std::f32::consts::TAU);
        let deg_ccw = ccw_rad.to_degrees();
        let deg = if cn.inverted { 360.0 - deg_ccw } else { deg_ccw };
        normalize_angle_360(deg)
    }

    /// Prevents duplicate Distance constraints on the exact same unordered anchor pair `{a, b}`
    /// sharing the same mode or axis (`X`, `Y`, `Z`, or `Direct`).
    pub fn find_existing_distance_constraint_on_axis(
        &self,
        a: ConstraintAnchor,
        b: ConstraintAnchor,
        axis: DistanceAxisFilter,
    ) -> Option<u64> {
        self.constraints.iter().find_map(|c| {
            if c.kind != SketchConstraintKind::Distance
                || !((c.pt_a == a && c.pt_b == b) || (c.pt_a == b && c.pt_b == a))
            {
                return Option::None;
            }
            let conflict = match axis {
                DistanceAxisFilter::Direct => c.direct,
                DistanceAxisFilter::X => !c.direct && c.enable_x,
                DistanceAxisFilter::Y => !c.direct && c.enable_y,
                DistanceAxisFilter::Z => !c.direct && c.enable_z,
            };
            conflict.then_some(c.id)
        })
    }

    /// Prevents duplicate Distance constraints on the exact same unordered anchor pair `{a, b}` (legacy helper).
    pub fn find_existing_distance_constraint(
        &self,
        a: ConstraintAnchor,
        b: ConstraintAnchor,
    ) -> Option<u64> {
        self.constraints.iter().find_map(|c| {
            (c.kind == SketchConstraintKind::Distance
                && ((c.pt_a == a && c.pt_b == b) || (c.pt_a == b && c.pt_b == a)))
            .then_some(c.id)
        })
    }

    /// Checks if a 3-point Angle exists on the exact same corner, ray pair `{a, c}`, AND workplane.
    pub fn find_existing_angle_constraint_on(
        &self,
        a: ConstraintAnchor,
        corner: ConstraintAnchor,
        c: ConstraintAnchor,
        workplane: WorkplaneKind,
    ) -> Option<u64> {
        self.constraints.iter().find_map(|cn| {
            (cn.kind == SketchConstraintKind::Angle
                && cn.pt_d.is_none()
                && cn.workplane == workplane
                && cn.pt_b == corner
                && cn.pt_c.is_some_and(|rc| {
                    (cn.pt_a == a && rc == c) || (cn.pt_a == c && rc == a)
                }))
            .then_some(cn.id)
        })
    }

    /// Prevents duplicate Angle constraints on the exact same corner & unordered ray pair `{a, c}` (on Free3D).
    pub fn find_existing_angle_constraint(
        &self,
        a: ConstraintAnchor,
        corner: ConstraintAnchor,
        c: ConstraintAnchor,
    ) -> Option<u64> {
        self.find_existing_angle_constraint_on(a, corner, c, WorkplaneKind::Free3D)
    }

    /// Prevents duplicate 4-point Angle constraints on `{P1..P2}` & `{P3..P4}` within the same `workplane`.
    pub fn find_existing_angle4_constraint(
        &self,
        p1: ConstraintAnchor,
        p2: ConstraintAnchor,
        p3: ConstraintAnchor,
        p4: ConstraintAnchor,
        workplane: WorkplaneKind,
    ) -> Option<u64> {
        let same_seg = |a1, a2, b1, b2| (a1 == b1 && a2 == b2) || (a1 == b2 && a2 == b1);
        self.constraints.iter().find_map(|cn| {
            if cn.kind != SketchConstraintKind::Angle || cn.workplane != workplane {
                return Option::None;
            }
            let (Some(rc), Some(rd)) = (cn.pt_c, cn.pt_d) else {
                return Option::None;
            };
            let match_segs = (same_seg(cn.pt_a, cn.pt_b, p1, p2) && same_seg(rc, rd, p3, p4))
                || (same_seg(cn.pt_a, cn.pt_b, p3, p4) && same_seg(rc, rd, p1, p2));
            match_segs.then_some(cn.id)
        })
    }

    /// Prevents duplicate Fixed position-lock constraints on the same anchor.
    pub fn find_existing_fixed_constraint(&self, a: ConstraintAnchor) -> Option<u64> {
        self.constraints
            .iter()
            .find_map(|c| (c.kind == SketchConstraintKind::Fixed && c.pt_a == a).then_some(c.id))
    }

    /// Returns true if `pt_idx` has an active Position-Lock (`Fixed`) constraint.
    pub fn is_point_locked(&self, pt_idx: usize) -> bool {
        self.constraints.iter().any(|c| {
            !c.is_reference
                && c.kind == SketchConstraintKind::Fixed
                && c.pt_a == ConstraintAnchor::Point(pt_idx)
        })
    }

    /// Creates a new Position-Lock (`Fixed`) constraint locking `pt_idx` at its current position.
    pub fn create_fixed_constraint(&mut self, pt_idx: usize) -> Option<u64> {
        let (id, created) = self.get_or_create_fixed_constraint(pt_idx)?;
        created.then_some(id)
    }

    /// Returns `(id, true)` if created, or `(existing_id, false)` if already position-locked.
    pub fn get_or_create_fixed_constraint(&mut self, pt_idx: usize) -> Option<(u64, bool)> {
        let p = *self.points.get(pt_idx)?;
        let anchor = ConstraintAnchor::Point(pt_idx);
        if let Some(existing) = self.find_existing_fixed_constraint(anchor) {
            return Some((existing, false));
        }
        let id = self.alloc_id();
        self.constraints.push(SketchConstraint {
            id,
            kind: SketchConstraintKind::Fixed,
            pt_a: anchor,
            pt_b: anchor,
            fixed_pos: p,
            ..Default::default()
        });
        Some((id, true))
    }

    /// Resolves straight-line endpoints `(p0, p1)` if `target` is a straight segment edge or 2-pt line.
    pub fn resolve_edge_fix_target_endpoints(&self, target: EdgeFixTarget) -> Option<(usize, usize)> {
        match target {
            EdgeFixTarget::SegmentEdge { seg_id, edge_idx } => {
                let seg = self.segments.iter().find(|s| s.id == seg_id)?;
                let n = seg.point_indices.len();
                if n < 2 {
                    return Option::None;
                }
                let a = seg.point_indices.get(edge_idx).copied()?;
                let b = if edge_idx + 1 < n {
                    seg.point_indices[edge_idx + 1]
                } else if seg.closed {
                    seg.point_indices[0]
                } else {
                    return Option::None;
                };
                (a != b).then_some((a, b))
            }
            EdgeFixTarget::CurveSegment(seg_id) => {
                let seg = self.segments.iter().find(|s| s.id == seg_id)?;
                if matches!(seg.kind, CurvePrimitiveKind::Line | CurvePrimitiveKind::Polyline)
                    && seg.point_indices.len() == 2
                    && seg.point_indices[0] != seg.point_indices[1]
                {
                    Some((seg.point_indices[0], seg.point_indices[1]))
                } else {
                    Option::None
                }
            }
            _ => Option::None,
        }
    }

    /// Returns all sketch vertex indices participating in an `EdgeFixTarget` (so bilateral LM solving
    /// moves the host edge/curve whenever a point fixed to it is dragged off-axis!).
    pub fn resolve_edge_fix_target_points(&self, target: EdgeFixTarget) -> Vec<usize> {
        let mut out = Vec::new();
        let mut push_uniq = |i: usize| {
            if i < self.points.len() && !out.contains(&i) {
                out.push(i);
            }
        };
        match target {
            EdgeFixTarget::SegmentEdge { seg_id, edge_idx } => {
                if let Some((a, b)) = self.resolve_edge_fix_target_endpoints(EdgeFixTarget::SegmentEdge {
                    seg_id,
                    edge_idx,
                }) {
                    push_uniq(a);
                    push_uniq(b);
                }
            }
            EdgeFixTarget::CurveSegment(seg_id) => {
                if let Some(seg) = self.segments.iter().find(|s| s.id == seg_id) {
                    for &pi in &seg.point_indices {
                        push_uniq(pi);
                    }
                }
            }
            EdgeFixTarget::SplitPiece { split_id, .. } => {
                if let Some(sp) = self.splits.iter().find(|s| s.id == split_id) {
                    if let Some(EdgeTargetRef::Segment(sid)) = sp.host
                        && let Some(seg) = self.segments.iter().find(|s| s.id == sid)
                    {
                        for &pi in &seg.point_indices {
                            push_uniq(pi);
                        }
                    }
                    for m in &sp.marks {
                        push_uniq(m.point_idx);
                    }
                }
            }
            EdgeFixTarget::GlobalAxis(_)
            | EdgeFixTarget::LocalDatumAxis(_)
            | EdgeFixTarget::GridLine { .. } => {}
        }
        out
    }

    /// Returns every sketch vertex index referenced by `cn` (both anchor points and bilateral `EdgeFixTarget` vertices).
    pub fn constraint_referenced_points(&self, cn: &SketchConstraint) -> Vec<usize> {
        let mut out = Vec::new();
        let mut push_uniq = |i: usize| {
            if i < self.points.len() && !out.contains(&i) {
                out.push(i);
            }
        };
        for a_opt in [Some(cn.pt_a), Some(cn.pt_b), cn.pt_c, cn.pt_d] {
            if let Some(ConstraintAnchor::Point(i)) = a_opt {
                push_uniq(i);
            }
        }
        if let Some(t) = cn.edge_target {
            for i in self.resolve_edge_fix_target_points(t) {
                push_uniq(i);
            }
        }
        if let Some(tb) = cn.edge_target_b {
            for i in self.resolve_edge_fix_target_points(tb) {
                push_uniq(i);
            }
        }
        out
    }

    pub fn is_valid_edge_fix_target(&self, target: EdgeFixTarget) -> bool {
        match target {
            EdgeFixTarget::SegmentEdge { seg_id, edge_idx } => self
                .resolve_edge_fix_target_endpoints(EdgeFixTarget::SegmentEdge { seg_id, edge_idx })
                .is_some(),
            EdgeFixTarget::CurveSegment(seg_id) => self
                .segments
                .iter()
                .any(|s| s.id == seg_id && s.point_indices.len() >= 2),
            EdgeFixTarget::SplitPiece { split_id, .. } => {
                self.splits.iter().any(|s| s.id == split_id)
            }
            EdgeFixTarget::GlobalAxis(_) => true,
            EdgeFixTarget::LocalDatumAxis(_) => self.support.frame().is_some(),
            EdgeFixTarget::GridLine { is_local, .. } => !is_local || self.support.frame().is_some(),
        }
    }

    pub fn edge_fix_target_label(&self, target: EdgeFixTarget) -> String {
        match target {
            EdgeFixTarget::SegmentEdge { seg_id, edge_idx } => {
                if let Some((a, b)) = self.resolve_edge_fix_target_endpoints(target) {
                    format!("Edge P{}-P{}", a + 1, b + 1)
                } else {
                    format!("Seg #{seg_id}[{edge_idx}]")
                }
            }
            EdgeFixTarget::CurveSegment(seg_id) => {
                if let Some(seg) = self.segments.iter().find(|s| s.id == seg_id) {
                    let kind_s = match seg.kind {
                        CurvePrimitiveKind::Circle => "Circle",
                        CurvePrimitiveKind::Ellipse => "Ellipse",
                        CurvePrimitiveKind::ArcThreePoint
                        | CurvePrimitiveKind::CenterArc
                        | CurvePrimitiveKind::ArcTwoAndMidPoint => "Arc",
                        CurvePrimitiveKind::BezierNurbs | CurvePrimitiveKind::BezierHandles => {
                            "Bezier"
                        }
                        CurvePrimitiveKind::BSplineNurbs | CurvePrimitiveKind::FitPointSpline => {
                            "Spline"
                        }
                        CurvePrimitiveKind::Parabola => "Parabola",
                        CurvePrimitiveKind::Line => "Line",
                        CurvePrimitiveKind::Polyline | CurvePrimitiveKind::None => "Polyline",
                    };
                    format!("{kind_s} #{seg_id}")
                } else {
                    format!("Curve #{seg_id}")
                }
            }
            EdgeFixTarget::SplitPiece {
                split_id,
                piece_idx,
            } => format!("Split #{split_id}.{}", piece_idx + 1),
            EdgeFixTarget::GlobalAxis(ax) => ax.short_label(false).to_owned(),
            EdgeFixTarget::LocalDatumAxis(ax) => ax.short_label(true).to_owned(),
            EdgeFixTarget::GridLine {
                is_local,
                slide_axis,
                offset_a,
                ..
            } => {
                let prefix = if is_local { "Local Grid" } else { "Grid" };
                let fixed_lbl = match (is_local, slide_axis) {
                    (true, ConstraintAxisRef::X) => "V",
                    (true, ConstraintAxisRef::Y) => "U",
                    (false, ConstraintAxisRef::X) => "Y",
                    (false, ConstraintAxisRef::Y) => "X",
                    _ => "Z",
                };
                format!("{prefix} {fixed_lbl}={offset_a:.2}")
            }
        }
    }

    pub fn edge_fix_target_midpoint(&self, target: EdgeFixTarget, pts: &[Vec3]) -> Option<Vec3> {
        let (ax_x, ax_y, ax_z) = self.constraint_local_axes();
        let origin = self.support.frame().map(|(o, ..)| o).unwrap_or(Vec3::ZERO);
        match target {
            EdgeFixTarget::SegmentEdge { seg_id, edge_idx } => {
                let (a, b) = self.resolve_edge_fix_target_endpoints(EdgeFixTarget::SegmentEdge {
                    seg_id,
                    edge_idx,
                })?;
                Some((*pts.get(a)? + *pts.get(b)?) * 0.5)
            }
            EdgeFixTarget::CurveSegment(seg_id) => {
                let seg = self.segments.iter().find(|s| s.id == seg_id)?;
                if matches!(seg.kind, CurvePrimitiveKind::Circle | CurvePrimitiveKind::Ellipse)
                    && seg.point_indices.len() >= 2
                {
                    let c = *pts.get(seg.point_indices[0])?;
                    let p1 = *pts.get(seg.point_indices[1])?;
                    return Some(p1 + (p1 - c).normalize_or_zero() * 0.01);
                }
                let poly = self.evaluate_target_raw_polyline(
                    EdgeTargetRef::Segment(seg.id),
                    ax_z,
                    0.02,
                );
                if poly.len() >= 2 {
                    Some(sample_polyline_at_t(&poly, 0.5))
                } else {
                    seg.point_indices.first().and_then(|&i| pts.get(i).copied())
                }
            }
            EdgeFixTarget::SplitPiece {
                split_id,
                piece_idx,
            } => {
                let mut cache = HashMap::new();
                let poly = self.evaluate_target_raw_polyline_cached(
                    EdgeTargetRef::SplitPiece {
                        split_id,
                        piece_idx,
                    },
                    pts,
                    ax_z,
                    0.02,
                    &mut cache,
                    0,
                );
                (poly.len() >= 2).then(|| sample_polyline_at_t(&poly, 0.5))
            }
            EdgeFixTarget::GlobalAxis(ax) => Some(match ax {
                ConstraintAxisRef::X => Vec3::X * 0.6,
                ConstraintAxisRef::Y => Vec3::Y * 0.6,
                ConstraintAxisRef::Z => Vec3::Z * 0.6,
            }),
            EdgeFixTarget::LocalDatumAxis(ax) => Some(match ax {
                ConstraintAxisRef::X => origin + ax_x * 0.6,
                ConstraintAxisRef::Y => origin + ax_y * 0.6,
                ConstraintAxisRef::Z => origin + ax_z * 0.6,
            }),
            EdgeFixTarget::GridLine {
                is_local,
                slide_axis,
                offset_a,
                offset_b,
            } => {
                let (o, ux, uy, uz) = if is_local {
                    (origin, ax_x, ax_y, ax_z)
                } else {
                    (Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z)
                };
                Some(match slide_axis {
                    ConstraintAxisRef::X => o + uy * offset_a + uz * offset_b,
                    ConstraintAxisRef::Y => o + ux * offset_a + uz * offset_b,
                    ConstraintAxisRef::Z => o + ux * offset_a + uy * offset_b,
                })
            }
        }
    }

    /// Creates a parametric Coincident constraint (`P_a == P_b`, FreeCAD `C` / replaces Merge `M`).
    pub fn get_or_create_coincident_constraint(
        &mut self,
        pt_a: impl Into<ConstraintAnchor>,
        pt_b: impl Into<ConstraintAnchor>,
    ) -> Option<(u64, bool)> {
        let a = pt_a.into();
        let b = pt_b.into();
        if a == b || !self.is_valid_anchor(a) || !self.is_valid_anchor(b) {
            return Option::None;
        }
        if a.is_origin() && b.is_origin() {
            return Option::None;
        }
        if let Some(eid) = self.constraints.iter().find_map(|c| {
            (c.kind == SketchConstraintKind::Coincident
                && ((c.pt_a == a && c.pt_b == b) || (c.pt_a == b && c.pt_b == a)))
            .then_some(c.id)
        }) {
            return Some((eid, false));
        }
        let id = self.alloc_id();
        self.constraints.push(SketchConstraint {
            id,
            kind: SketchConstraintKind::Coincident,
            pt_a: a,
            pt_b: b,
            workplane: WorkplaneKind::from_support(&self.support),
            ..Default::default()
        });
        Some((id, true))
    }

    /// Creates a bilateral Edge Fix (`PointOnObject`) constraint sliding `pt_idx` on `target`
    /// (supports multiple separate targets on the same point for live intersections!).
    pub fn get_or_create_point_on_object_constraint(
        &mut self,
        pt_idx: usize,
        target: EdgeFixTarget,
    ) -> Option<(u64, bool)> {
        if pt_idx >= self.points.len() || !self.is_valid_edge_fix_target(target) {
            return Option::None;
        }
        // Prevent fixing a vertex onto an edge that strictly owns that exact vertex as an endpoint
        if let Some((ea, eb)) = self.resolve_edge_fix_target_endpoints(target)
            && (pt_idx == ea || pt_idx == eb)
        {
            return Option::None;
        }
        let anchor = ConstraintAnchor::Point(pt_idx);
        if let Some(eid) = self.constraints.iter().find_map(|c| {
            (c.kind == SketchConstraintKind::PointOnObject
                && c.pt_a == anchor
                && c.edge_target.is_some_and(|t| t.approx_eq(target)))
            .then_some(c.id)
        }) {
            return Some((eid, false));
        }
        let id = self.alloc_id();
        self.constraints.push(SketchConstraint {
            id,
            kind: SketchConstraintKind::PointOnObject,
            pt_a: anchor,
            pt_b: anchor,
            edge_target: Some(target),
            workplane: WorkplaneKind::from_support(&self.support),
            ..Default::default()
        });
        Some((id, true))
    }

    /// Creates a local Horizontal alignment constraint (`(P_b - P_a) · V_local == 0`).
    pub fn get_or_create_horizontal_constraint(
        &mut self,
        pt_a: impl Into<ConstraintAnchor>,
        pt_b: impl Into<ConstraintAnchor>,
        workplane: WorkplaneKind,
    ) -> Option<(u64, bool)> {
        let a = pt_a.into();
        let b = pt_b.into();
        if a == b || !self.is_valid_anchor(a) || !self.is_valid_anchor(b) {
            return Option::None;
        }
        let eff_wp = if self.support.frame().is_some() {
            WorkplaneKind::from_support(&self.support)
        } else {
            workplane
        };
        if let Some(eid) = self.constraints.iter().find_map(|c| {
            (c.kind == SketchConstraintKind::Horizontal
                && ((c.pt_a == a && c.pt_b == b) || (c.pt_a == b && c.pt_b == a))
                && c.workplane == eff_wp)
            .then_some(c.id)
        }) {
            return Some((eid, false));
        }
        let id = self.alloc_id();
        self.constraints.push(SketchConstraint {
            id,
            kind: SketchConstraintKind::Horizontal,
            pt_a: a,
            pt_b: b,
            workplane: eff_wp,
            ..Default::default()
        });
        Some((id, true))
    }

    /// Creates a local Vertical alignment constraint (`(P_b - P_a) · U_local == 0`).
    pub fn get_or_create_vertical_constraint(
        &mut self,
        pt_a: impl Into<ConstraintAnchor>,
        pt_b: impl Into<ConstraintAnchor>,
        workplane: WorkplaneKind,
    ) -> Option<(u64, bool)> {
        let a = pt_a.into();
        let b = pt_b.into();
        if a == b || !self.is_valid_anchor(a) || !self.is_valid_anchor(b) {
            return Option::None;
        }
        let eff_wp = if self.support.frame().is_some() {
            WorkplaneKind::from_support(&self.support)
        } else {
            workplane
        };
        if let Some(eid) = self.constraints.iter().find_map(|c| {
            (c.kind == SketchConstraintKind::Vertical
                && ((c.pt_a == a && c.pt_b == b) || (c.pt_a == b && c.pt_b == a))
                && c.workplane == eff_wp)
            .then_some(c.id)
        }) {
            return Some((eid, false));
        }
        let id = self.alloc_id();
        self.constraints.push(SketchConstraint {
            id,
            kind: SketchConstraintKind::Vertical,
            pt_a: a,
            pt_b: b,
            workplane: eff_wp,
            ..Default::default()
        });
        Some((id, true))
    }

    /// Creates a Parallel constraint between segment `(a -> b)` and segment `(c -> d)`.
    pub fn get_or_create_parallel_constraint(
        &mut self,
        a: ConstraintAnchor,
        b: ConstraintAnchor,
        c: ConstraintAnchor,
        d: ConstraintAnchor,
        workplane: WorkplaneKind,
    ) -> Option<(u64, bool)> {
        if a == b || c == d || !self.is_valid_anchor(a) || !self.is_valid_anchor(b) || !self.is_valid_anchor(c) || !self.is_valid_anchor(d) {
            return Option::None;
        }
        let same_seg = |p1, p2, q1, q2| (p1 == q1 && p2 == q2) || (p1 == q2 && p2 == q1);
        if same_seg(a, b, c, d) {
            return Option::None;
        }
        if let Some(eid) = self.constraints.iter().find_map(|cn| {
            let (Some(cc), Some(cd)) = (cn.pt_c, cn.pt_d) else {
                return Option::None;
            };
            (cn.kind == SketchConstraintKind::Parallel
                && ((same_seg(cn.pt_a, cn.pt_b, a, b) && same_seg(cc, cd, c, d))
                    || (same_seg(cn.pt_a, cn.pt_b, c, d) && same_seg(cc, cd, a, b))))
            .then_some(cn.id)
        }) {
            return Some((eid, false));
        }
        let id = self.alloc_id();
        self.constraints.push(SketchConstraint {
            id,
            kind: SketchConstraintKind::Parallel,
            pt_a: a,
            pt_b: b,
            pt_c: Some(c),
            pt_d: Some(d),
            workplane: if self.support.frame().is_some() {
                WorkplaneKind::from_support(&self.support)
            } else {
                workplane
            },
            ..Default::default()
        });
        Some((id, true))
    }

    /// Creates a Perpendicular (`⊥`) constraint between segment `(a -> b)` and segment `(c -> d)`.
    pub fn get_or_create_perpendicular_constraint(
        &mut self,
        a: ConstraintAnchor,
        b: ConstraintAnchor,
        c: ConstraintAnchor,
        d: ConstraintAnchor,
        workplane: WorkplaneKind,
    ) -> Option<(u64, bool)> {
        if a == b || c == d || !self.is_valid_anchor(a) || !self.is_valid_anchor(b) || !self.is_valid_anchor(c) || !self.is_valid_anchor(d) {
            return Option::None;
        }
        let same_seg = |p1, p2, q1, q2| (p1 == q1 && p2 == q2) || (p1 == q2 && p2 == q1);
        if same_seg(a, b, c, d) {
            return Option::None;
        }
        if let Some(eid) = self.constraints.iter().find_map(|cn| {
            let (Some(cc), Some(cd)) = (cn.pt_c, cn.pt_d) else {
                return Option::None;
            };
            (cn.kind == SketchConstraintKind::Perpendicular
                && ((same_seg(cn.pt_a, cn.pt_b, a, b) && same_seg(cc, cd, c, d))
                    || (same_seg(cn.pt_a, cn.pt_b, c, d) && same_seg(cc, cd, a, b))))
            .then_some(cn.id)
        }) {
            return Some((eid, false));
        }
        let id = self.alloc_id();
        self.constraints.push(SketchConstraint {
            id,
            kind: SketchConstraintKind::Perpendicular,
            pt_a: a,
            pt_b: b,
            pt_c: Some(c),
            pt_d: Some(d),
            workplane: if self.support.frame().is_some() {
                WorkplaneKind::from_support(&self.support)
            } else {
                workplane
            },
            ..Default::default()
        });
        Some((id, true))
    }

    /// Creates a Parallel (`//`) constraint aligning segment `(a -> b)` parallel to a linear `EdgeFixTarget`
    /// (Local Datum Axis, Global World Axis, Gridline, or straight edge).
    pub fn get_or_create_parallel_to_target_constraint(
        &mut self,
        a: ConstraintAnchor,
        b: ConstraintAnchor,
        target: EdgeFixTarget,
        workplane: WorkplaneKind,
    ) -> Option<(u64, bool)> {
        if a == b || !self.is_valid_anchor(a) || !self.is_valid_anchor(b) || !self.is_valid_edge_fix_target(target) {
            return Option::None;
        }
        let same_seg = |p1, p2, q1, q2| (p1 == q1 && p2 == q2) || (p1 == q2 && p2 == q1);
        if let Some(eid) = self.constraints.iter().find_map(|cn| {
            (cn.kind == SketchConstraintKind::Parallel
                && same_seg(cn.pt_a, cn.pt_b, a, b)
                && cn.edge_target.is_some_and(|t| t.approx_eq(target)))
            .then_some(cn.id)
        }) {
            return Some((eid, false));
        }
        let id = self.alloc_id();
        self.constraints.push(SketchConstraint {
            id,
            kind: SketchConstraintKind::Parallel,
            pt_a: a,
            pt_b: b,
            edge_target: Some(target),
            workplane: if self.support.frame().is_some() {
                WorkplaneKind::from_support(&self.support)
            } else {
                workplane
            },
            ..Default::default()
        });
        Some((id, true))
    }

    /// Creates a Perpendicular (`⊥`) constraint aligning segment `(a -> b)` at 90° to a linear `EdgeFixTarget`
    /// (Local Datum Axis, Global World Axis, Gridline, or straight edge).
    pub fn get_or_create_perpendicular_to_target_constraint(
        &mut self,
        a: ConstraintAnchor,
        b: ConstraintAnchor,
        target: EdgeFixTarget,
        workplane: WorkplaneKind,
    ) -> Option<(u64, bool)> {
        if a == b || !self.is_valid_anchor(a) || !self.is_valid_anchor(b) || !self.is_valid_edge_fix_target(target) {
            return Option::None;
        }
        let same_seg = |p1, p2, q1, q2| (p1 == q1 && p2 == q2) || (p1 == q2 && p2 == q1);
        if let Some(eid) = self.constraints.iter().find_map(|cn| {
            (cn.kind == SketchConstraintKind::Perpendicular
                && same_seg(cn.pt_a, cn.pt_b, a, b)
                && cn.edge_target.is_some_and(|t| t.approx_eq(target)))
            .then_some(cn.id)
        }) {
            return Some((eid, false));
        }
        let id = self.alloc_id();
        self.constraints.push(SketchConstraint {
            id,
            kind: SketchConstraintKind::Perpendicular,
            pt_a: a,
            pt_b: b,
            edge_target: Some(target),
            workplane: if self.support.frame().is_some() {
                WorkplaneKind::from_support(&self.support)
            } else {
                workplane
            },
            ..Default::default()
        });
        Some((id, true))
    }

    /// Creates a Tangent (`T`) constraint between two curve/edge targets (Line + Circle/Ellipse/Arc, Circle + Circle/Arc, or two curves).
    pub fn get_or_create_tangent_constraint(
        &mut self,
        target_a: EdgeFixTarget,
        target_b: EdgeFixTarget,
        shared_pt: Option<usize>,
    ) -> Option<(u64, bool)> {
        if target_a.approx_eq(target_b)
            || !self.is_valid_edge_fix_target(target_a)
            || !self.is_valid_edge_fix_target(target_b)
        {
            return Option::None;
        }
        if let Some(eid) = self.constraints.iter().find_map(|cn| {
            let (Some(ta), Some(tb)) = (cn.edge_target, cn.edge_target_b) else {
                return Option::None;
            };
            (cn.kind == SketchConstraintKind::Tangent
                && ((ta.approx_eq(target_a) && tb.approx_eq(target_b))
                    || (ta.approx_eq(target_b) && tb.approx_eq(target_a))))
            .then_some(cn.id)
        }) {
            return Some((eid, false));
        }
        let anchor = shared_pt
            .filter(|&i| i < self.points.len())
            .map(ConstraintAnchor::Point)
            .unwrap_or(ConstraintAnchor::WorldOrigin);
        let id = self.alloc_id();
        self.constraints.push(SketchConstraint {
            id,
            kind: SketchConstraintKind::Tangent,
            pt_a: anchor,
            pt_b: anchor,
            edge_target: Some(target_a),
            edge_target_b: Some(target_b),
            workplane: WorkplaneKind::from_support(&self.support),
            ..Default::default()
        });
        Some((id, true))
    }

    /// Creates a Midpoint Symmetry constraint (`center == (a + b) / 2`).
    pub fn get_or_create_symmetry_point_constraint(
        &mut self,
        a: ConstraintAnchor,
        b: ConstraintAnchor,
        center: ConstraintAnchor,
    ) -> Option<(u64, bool)> {
        if a == b || a == center || b == center
            || !self.is_valid_anchor(a)
            || !self.is_valid_anchor(b)
            || !self.is_valid_anchor(center)
        {
            return Option::None;
        }
        if let Some(eid) = self.constraints.iter().find_map(|cn| {
            (cn.kind == SketchConstraintKind::Symmetry
                && cn.edge_target.is_none()
                && cn.pt_d.is_none()
                && cn.pt_c == Some(center)
                && ((cn.pt_a == a && cn.pt_b == b) || (cn.pt_a == b && cn.pt_b == a)))
            .then_some(cn.id)
        }) {
            return Some((eid, false));
        }
        let id = self.alloc_id();
        self.constraints.push(SketchConstraint {
            id,
            kind: SketchConstraintKind::Symmetry,
            pt_a: a,
            pt_b: b,
            pt_c: Some(center),
            pt_d: Option::None,
            edge_target: Option::None,
            workplane: WorkplaneKind::from_support(&self.support),
            ..Default::default()
        });
        Some((id, true))
    }

    /// Creates a Line / Axis Mirror Symmetry constraint (`a` and `b` symmetric across `axis_target`).
    pub fn get_or_create_symmetry_line_constraint(
        &mut self,
        a: ConstraintAnchor,
        b: ConstraintAnchor,
        axis_target: EdgeFixTarget,
    ) -> Option<(u64, bool)> {
        if a == b || !self.is_valid_anchor(a) || !self.is_valid_anchor(b) || !self.is_valid_edge_fix_target(axis_target) {
            return Option::None;
        }
        if let Some(eid) = self.constraints.iter().find_map(|cn| {
            (cn.kind == SketchConstraintKind::Symmetry
                && cn.edge_target.is_some_and(|t| t.approx_eq(axis_target))
                && ((cn.pt_a == a && cn.pt_b == b) || (cn.pt_a == b && cn.pt_b == a)))
            .then_some(cn.id)
        }) {
            return Some((eid, false));
        }
        let id = self.alloc_id();
        self.constraints.push(SketchConstraint {
            id,
            kind: SketchConstraintKind::Symmetry,
            pt_a: a,
            pt_b: b,
            pt_c: Option::None,
            pt_d: Option::None,
            edge_target: Some(axis_target),
            workplane: WorkplaneKind::from_support(&self.support),
            ..Default::default()
        });
        Some((id, true))
    }

    /// Creates an Equal Length constraint (`|b - a| == |d - c|`).
    pub fn get_or_create_equal_segments_constraint(
        &mut self,
        a: ConstraintAnchor,
        b: ConstraintAnchor,
        c: ConstraintAnchor,
        d: ConstraintAnchor,
    ) -> Option<(u64, bool)> {
        if a == b || c == d || !self.is_valid_anchor(a) || !self.is_valid_anchor(b) || !self.is_valid_anchor(c) || !self.is_valid_anchor(d) {
            return Option::None;
        }
        let same_seg = |p1, p2, q1, q2| (p1 == q1 && p2 == q2) || (p1 == q2 && p2 == q1);
        if same_seg(a, b, c, d) {
            return Option::None;
        }
        if let Some(eid) = self.constraints.iter().find_map(|cn| {
            let (Some(cc), Some(cd)) = (cn.pt_c, cn.pt_d) else {
                return Option::None;
            };
            (cn.kind == SketchConstraintKind::Equal
                && cn.edge_target.is_none()
                && ((same_seg(cn.pt_a, cn.pt_b, a, b) && same_seg(cc, cd, c, d))
                    || (same_seg(cn.pt_a, cn.pt_b, c, d) && same_seg(cc, cd, a, b))))
            .then_some(cn.id)
        }) {
            return Some((eid, false));
        }
        let id = self.alloc_id();
        self.constraints.push(SketchConstraint {
            id,
            kind: SketchConstraintKind::Equal,
            pt_a: a,
            pt_b: b,
            pt_c: Some(c),
            pt_d: Some(d),
            workplane: WorkplaneKind::from_support(&self.support),
            ..Default::default()
        });
        Some((id, true))
    }

    /// Creates an Equal Radius constraint between two Circle / Arc curves (`target_a` & `target_b`).
    pub fn get_or_create_equal_curves_constraint(
        &mut self,
        target_a: EdgeFixTarget,
        target_b: EdgeFixTarget,
    ) -> Option<(u64, bool)> {
        if target_a.approx_eq(target_b)
            || !self.is_valid_edge_fix_target(target_a)
            || !self.is_valid_edge_fix_target(target_b)
        {
            return Option::None;
        }
        if let Some(eid) = self.constraints.iter().find_map(|cn| {
            let (Some(ta), Some(tb)) = (cn.edge_target, cn.edge_target_b) else {
                return Option::None;
            };
            (cn.kind == SketchConstraintKind::Equal
                && ((ta.approx_eq(target_a) && tb.approx_eq(target_b))
                    || (ta.approx_eq(target_b) && tb.approx_eq(target_a))))
            .then_some(cn.id)
        }) {
            return Some((eid, false));
        }
        let id = self.alloc_id();
        self.constraints.push(SketchConstraint {
            id,
            kind: SketchConstraintKind::Equal,
            pt_a: ConstraintAnchor::WorldOrigin,
            pt_b: ConstraintAnchor::WorldOrigin,
            edge_target: Some(target_a),
            edge_target_b: Some(target_b),
            workplane: WorkplaneKind::from_support(&self.support),
            ..Default::default()
        });
        Some((id, true))
    }

    /// Creates a new Distance constraint (using local X/Y on planes and direct distance in 3D).
    /// Returns `None` if invalid or a Distance constraint already exists for these exact anchors.
    pub fn create_distance_constraint(
        &mut self,
        pt_a: impl Into<ConstraintAnchor>,
        pt_b: impl Into<ConstraintAnchor>,
    ) -> Option<u64> {
        let (id, created) = self.get_or_create_distance_constraint(pt_a, pt_b)?;
        created.then_some(id)
    }

    /// Returns `(id, true)` if created, or `(existing_id, false)` if already exists on `{pt_a, pt_b}`.
    pub fn get_or_create_distance_constraint(
        &mut self,
        pt_a: impl Into<ConstraintAnchor>,
        pt_b: impl Into<ConstraintAnchor>,
    ) -> Option<(u64, bool)> {
        let a = pt_a.into();
        let b = pt_b.into();
        if a == b || !self.is_valid_anchor(a) || !self.is_valid_anchor(b) {
            return Option::None;
        }
        if let Some(existing_id) = self.find_existing_distance_constraint(a, b) {
            return Some((existing_id, false));
        }
        let pts = self.vec3_points();
        let pa = self.resolve_anchor_pos(a, &pts)?;
        let pb = self.resolve_anchor_pos(b, &pts)?;
        let d = pb - pa;
        let in_plane = self.support.frame().is_some();
        let (ax_x, ax_y, ax_z) = self.constraint_local_axes();
        let wp = WorkplaneKind::from_support(&self.support);
        let id = self.alloc_id();
        self.constraints.push(SketchConstraint {
            id,
            kind: SketchConstraintKind::Distance,
            pt_a: a,
            pt_b: b,
            pt_c: Option::None,
            pt_d: Option::None,
            workplane: wp,
            direct: !in_plane,
            enable_x: true,
            enable_y: true,
            enable_z: !in_plane,
            target_x: d.dot(ax_x),
            target_y: d.dot(ax_y),
            target_z: d.dot(ax_z),
            target_direct: d.length().max(0.0),
            ..Default::default()
        });
        Some((id, true))
    }

    /// Creates a Single-Axis orthographic Distance constraint (one axis at a time, colored by `workplane`)
    /// or explicit `Direct` distance on `{pt_a, pt_b}`, checking per-axis over-constraint duplicates.
    pub fn get_or_create_axis_distance_constraint(
        &mut self,
        pt_a: impl Into<ConstraintAnchor>,
        pt_b: impl Into<ConstraintAnchor>,
        axis: DistanceAxisFilter,
        workplane: WorkplaneKind,
    ) -> Option<(u64, bool)> {
        let a = pt_a.into();
        let b = pt_b.into();
        if a == b || !self.is_valid_anchor(a) || !self.is_valid_anchor(b) {
            return Option::None;
        }
        if let Some(existing_id) = self.find_existing_distance_constraint_on_axis(a, b, axis) {
            return Some((existing_id, false));
        }
        let pts = self.vec3_points();
        let pa = self.resolve_anchor_pos(a, &pts)?;
        let pb = self.resolve_anchor_pos(b, &pts)?;
        let d = pb - pa;
        let (ax_x, ax_y, ax_z) = self.constraint_local_axes();
        let eff_wp = if workplane != WorkplaneKind::Free3D {
            workplane
        } else {
            WorkplaneKind::from_support(&self.support)
        };
        let id = self.alloc_id();
        self.constraints.push(SketchConstraint {
            id,
            kind: SketchConstraintKind::Distance,
            pt_a: a,
            pt_b: b,
            pt_c: Option::None,
            pt_d: Option::None,
            workplane: eff_wp,
            direct: axis == DistanceAxisFilter::Direct,
            enable_x: axis == DistanceAxisFilter::X,
            enable_y: axis == DistanceAxisFilter::Y,
            enable_z: axis == DistanceAxisFilter::Z,
            target_x: d.dot(ax_x),
            target_y: d.dot(ax_y),
            target_z: d.dot(ax_z),
            target_direct: d.length().max(0.0),
            ..Default::default()
        });
        Some((id, true))
    }

    /// Creates a new `0..360°` Angle constraint around `pt_b`.
    /// Returns `None` if invalid or an Angle constraint already exists for this corner & ray pair.
    pub fn create_angle_constraint(
        &mut self,
        pt_a: impl Into<ConstraintAnchor>,
        pt_b: impl Into<ConstraintAnchor>,
        pt_c: impl Into<ConstraintAnchor>,
    ) -> Option<u64> {
        let (id, created) = self.get_or_create_angle_constraint(pt_a, pt_b, pt_c)?;
        created.then_some(id)
    }

    /// Returns `(id, true)` if created, or `(existing_id, false)` if already exists on `{pt_a, pt_b, pt_c}`.
    pub fn get_or_create_angle_constraint(
        &mut self,
        pt_a: impl Into<ConstraintAnchor>,
        pt_b: impl Into<ConstraintAnchor>,
        pt_c: impl Into<ConstraintAnchor>,
    ) -> Option<(u64, bool)> {
        self.get_or_create_angle_constraint_on(pt_a, pt_b, pt_c, WorkplaneKind::Free3D)
    }

    /// Creates a 3-point Angle constraint projected onto `workplane` (when planar/orthographic).
    pub fn get_or_create_angle_constraint_on(
        &mut self,
        pt_a: impl Into<ConstraintAnchor>,
        pt_b: impl Into<ConstraintAnchor>,
        pt_c: impl Into<ConstraintAnchor>,
        workplane: WorkplaneKind,
    ) -> Option<(u64, bool)> {
        let a = pt_a.into();
        let b = pt_b.into();
        let c = pt_c.into();
        if !self.is_valid_anchor(a)
            || !self.is_valid_anchor(b)
            || !self.is_valid_anchor(c)
            || a == b
            || b == c
            || a == c
        {
            return Option::None;
        }
        let eff_wp = if workplane != WorkplaneKind::Free3D {
            workplane
        } else {
            WorkplaneKind::from_support(&self.support)
        };
        if let Some(existing_id) = self.find_existing_angle_constraint_on(a, b, c, eff_wp) {
            return Some((existing_id, false));
        }
        let pts = self.vec3_points();
        let stub = SketchConstraint {
            workplane: eff_wp,
            ..Default::default()
        };
        let pa = self.resolve_anchor_pos(a, &pts)?;
        let pb = self.resolve_anchor_pos(b, &pts)?;
        let pc = self.resolve_anchor_pos(c, &pts)?;
        let rot_n = self.angle_constraint_normal(&stub, pa, pb, pc, Vec3::Z);
        let u = (pa - pb - rot_n * (pa - pb).dot(rot_n)).normalize_or_zero();
        let v = (pc - pb - rot_n * (pc - pb).dot(rot_n)).normalize_or_zero();
        let deg = if u.length_squared() > 1e-6 && v.length_squared() > 1e-6 {
            let ccw = rot_n
                .dot(u.cross(v))
                .atan2(u.dot(v))
                .rem_euclid(std::f32::consts::TAU);
            normalize_angle_360(ccw.to_degrees())
        } else {
            90.0
        };
        let id = self.alloc_id();
        self.constraints.push(SketchConstraint {
            id,
            kind: SketchConstraintKind::Angle,
            pt_a: a,
            pt_b: b,
            pt_c: Some(c),
            pt_d: Option::None,
            workplane: eff_wp,
            target_angle_deg: deg,
            ref_normal: Some(rot_n.to_array()),
            ..Default::default()
        });
        Some((id, true))
    }

    /// Creates a 4-point projected Angle constraint between vectors `(P1 -> P2)` and `(P3 -> P4)`
    /// bound to `workplane` (`XY`, `YZ`, `XZ`, or 3D/Datum frame). Supports Parallel (`0°`/`180°`),
    /// Perpendicular (`90°`), and Circle-Line / Circle-Circle Tangency (`90°` / `0°`).
    pub fn get_or_create_angle4_constraint(
        &mut self,
        p1: impl Into<ConstraintAnchor>,
        p2: impl Into<ConstraintAnchor>,
        p3: impl Into<ConstraintAnchor>,
        p4: impl Into<ConstraintAnchor>,
        workplane: WorkplaneKind,
    ) -> Option<(u64, bool)> {
        let a = p1.into();
        let b = p2.into();
        let c = p3.into();
        let d = p4.into();
        if !self.is_valid_anchor(a)
            || !self.is_valid_anchor(b)
            || !self.is_valid_anchor(c)
            || !self.is_valid_anchor(d)
            || a == b
            || c == d
        {
            return Option::None;
        }
        let eff_wp = if workplane != WorkplaneKind::Free3D {
            workplane
        } else {
            WorkplaneKind::from_support(&self.support)
        };
        if let Some(existing_id) = self.find_existing_angle4_constraint(a, b, c, d, eff_wp) {
            return Some((existing_id, false));
        }
        let pts = self.vec3_points();
        let stub = SketchConstraint {
            kind: SketchConstraintKind::Angle,
            pt_a: a,
            pt_b: b,
            pt_c: Some(c),
            pt_d: Some(d),
            workplane: eff_wp,
            ..Default::default()
        };
        let rot_n = self.angle_constraint_normal_for_pts(&stub, &pts, Vec3::Z);
        let deg = self.measured_angle_deg_for_pts(&stub, &pts, rot_n);
        let id = self.alloc_id();
        self.constraints.push(SketchConstraint {
            id,
            kind: SketchConstraintKind::Angle,
            pt_a: a,
            pt_b: b,
            pt_c: Some(c),
            pt_d: Some(d),
            workplane: eff_wp,
            target_angle_deg: deg,
            ref_normal: Some(rot_n.to_array()),
            ..Default::default()
        });
        Some((id, true))
    }

    /// Flips an Angle constraint to its conjugate `(360° - θ)` sweeping in the opposite direction.
    pub fn invert_angle_constraint(&mut self, constraint_id: u64) -> bool {
        let Some(cn) = self.constraints.iter_mut().find(|c| c.id == constraint_id) else {
            return false;
        };
        if cn.kind != SketchConstraintKind::Angle {
            return false;
        }
        cn.target_angle_deg = normalize_angle_360(360.0 - cn.target_angle_deg);
        cn.inverted = !cn.inverted;
        true
    }

    /// Returns true if linking `dst_id -> src_id` would create a self-referential dependency cycle.
    pub fn would_create_constraint_cycle(&self, dst_id: u64, src_id: u64) -> bool {
        if dst_id == src_id {
            return true;
        }
        let mut stack = vec![src_id];
        let mut visited = BTreeSet::new();
        while let Some(cur) = stack.pop() {
            if cur == dst_id {
                return true;
            }
            if !visited.insert(cur) {
                continue;
            }
            if let Some(cn) = self.constraints.iter().find(|c| c.id == cur) {
                for r in [cn.ref_direct, cn.ref_x, cn.ref_y, cn.ref_z, cn.ref_angle]
                    .into_iter()
                    .flatten()
                {
                    stack.push(r.source_id);
                }
            }
        }
        false
    }

    /// Links `dst_id`'s `dst_channel` scalar value to `src_id` (inferring the cleanest source channel).
    pub fn link_constraint_channel(
        &mut self,
        dst_id: u64,
        dst_channel: ConstraintChannel,
        src_id: u64,
    ) -> Result<ConstraintChannel, &'static str> {
        if self.would_create_constraint_cycle(dst_id, src_id) {
            return Err("Cannot link a constraint to itself or form a cycle");
        }
        let src = self
            .constraints
            .iter()
            .find(|c| c.id == src_id)
            .cloned()
            .ok_or("Referenced constraint not found")?;
        let src_channel = match (dst_channel, src.kind) {
            (ConstraintChannel::Angle, SketchConstraintKind::Angle) => ConstraintChannel::Angle,
            (_, SketchConstraintKind::Angle) => ConstraintChannel::Angle,
            (_, SketchConstraintKind::Fixed)
            | (_, SketchConstraintKind::Coincident)
            | (_, SketchConstraintKind::PointOnObject)
            | (_, SketchConstraintKind::Horizontal)
            | (_, SketchConstraintKind::Vertical)
            | (_, SketchConstraintKind::Parallel)
            | (_, SketchConstraintKind::Perpendicular)
            | (_, SketchConstraintKind::Tangent)
            | (_, SketchConstraintKind::Symmetry)
            | (_, SketchConstraintKind::Equal) => {
                return Err("Geometric constraints cannot be used as a scalar value driver");
            }
            (ConstraintChannel::Angle, SketchConstraintKind::Distance) => {
                if src.direct {
                    ConstraintChannel::Direct
                } else if src.enable_x && (!src.enable_y || src.target_x.abs() >= src.target_y.abs()) {
                    ConstraintChannel::X
                } else {
                    ConstraintChannel::Y
                }
            }
            (ch, SketchConstraintKind::Distance) => {
                if src.direct {
                    ConstraintChannel::Direct
                } else {
                    match ch {
                        ConstraintChannel::X if src.enable_x => {
                            if src.target_x.abs() > 1e-4 || !src.enable_y {
                                ConstraintChannel::X
                            } else {
                                ConstraintChannel::Y
                            }
                        }
                        ConstraintChannel::Y if src.enable_y => {
                            if src.target_y.abs() > 1e-4 || !src.enable_x {
                                ConstraintChannel::Y
                            } else {
                                ConstraintChannel::X
                            }
                        }
                        ConstraintChannel::Z if src.enable_z => ConstraintChannel::Z,
                        _ if src.enable_x && !src.enable_y && !src.enable_z => ConstraintChannel::X,
                        _ if src.enable_y && !src.enable_x && !src.enable_z => ConstraintChannel::Y,
                        _ if src.enable_z && !src.enable_x && !src.enable_y => ConstraintChannel::Z,
                        _ if src.target_x.abs() >= src.target_y.abs() && src.enable_x => {
                            ConstraintChannel::X
                        }
                        _ if src.enable_y => ConstraintChannel::Y,
                        _ => ConstraintChannel::Direct,
                    }
                }
            }
        };
        if let Some(dst) = self.constraints.iter_mut().find(|c| c.id == dst_id) {
            dst.set_ref_for_channel(
                dst_channel,
                Some(ConstraintValueRef {
                    source_id: src_id,
                    source_channel: src_channel,
                    negated: false,
                }),
            );
        }
        self.solve_constraints(&[]);
        Ok(src_channel)
    }

    pub(crate) fn evaluate_effective_constraint_values(
        &self,
        pts: &[Vec3],
    ) -> Vec<(f32, f32, f32, f32, f32)> {
        let (ax_x, ax_y, ax_z) = self.constraint_local_axes();
        let n = self.constraints.len();
        let mut id_to_idx = HashMap::with_capacity(n);
        let mut vals = Vec::with_capacity(n);

        for (i, cn) in self.constraints.iter().enumerate() {
            id_to_idx.insert(cn.id, i);
            let mut v = (
                cn.target_direct,
                cn.target_x,
                cn.target_y,
                cn.target_z,
                normalize_angle_360(cn.target_angle_deg),
            );
            if cn.is_reference
                && let (Some(pa), Some(pb)) = (
                    self.resolve_anchor_pos(cn.pt_a, pts),
                    self.resolve_anchor_pos(cn.pt_b, pts),
                )
            {
                match cn.kind {
                    SketchConstraintKind::Distance => {
                        let d = pb - pa;
                        v.0 = d.length().max(0.0);
                        v.1 = d.dot(ax_x);
                        v.2 = d.dot(ax_y);
                        v.3 = d.dot(ax_z);
                    }
                    SketchConstraintKind::Angle => {
                        v.4 = self.measured_angle_deg_for_pts(cn, pts, ax_z);
                    }
                    _ => {}
                }
            }
            vals.push(v);
        }

        let pick_ch = |t: (f32, f32, f32, f32, f32), r: ConstraintValueRef| -> f32 {
            let raw = match r.source_channel {
                ConstraintChannel::Direct => t.0,
                ConstraintChannel::X => t.1,
                ConstraintChannel::Y => t.2,
                ConstraintChannel::Z => t.3,
                ConstraintChannel::Angle => t.4,
            };
            if r.negated { -raw } else { raw }
        };

        for _ in 0..n {
            let mut any = false;
            for i in 0..n {
                let cn = &self.constraints[i];
                if cn.is_reference {
                    continue;
                }
                if let Some(r) = cn.ref_direct
                    && let Some(&si) = id_to_idx.get(&r.source_id)
                {
                    let nv = pick_ch(vals[si], r).abs().max(0.0);
                    if (vals[i].0 - nv).abs() > 1e-6 {
                        vals[i].0 = nv;
                        any = true;
                    }
                }
                if let Some(r) = cn.ref_x
                    && let Some(&si) = id_to_idx.get(&r.source_id)
                {
                    let nv = pick_ch(vals[si], r);
                    if (vals[i].1 - nv).abs() > 1e-6 {
                        vals[i].1 = nv;
                        any = true;
                    }
                }
                if let Some(r) = cn.ref_y
                    && let Some(&si) = id_to_idx.get(&r.source_id)
                {
                    let nv = pick_ch(vals[si], r);
                    if (vals[i].2 - nv).abs() > 1e-6 {
                        vals[i].2 = nv;
                        any = true;
                    }
                }
                if let Some(r) = cn.ref_z
                    && let Some(&si) = id_to_idx.get(&r.source_id)
                {
                    let nv = pick_ch(vals[si], r);
                    if (vals[i].3 - nv).abs() > 1e-6 {
                        vals[i].3 = nv;
                        any = true;
                    }
                }
                if let Some(r) = cn.ref_angle
                    && let Some(&si) = id_to_idx.get(&r.source_id)
                {
                    let nv = normalize_angle_360(pick_ch(vals[si], r));
                    if (vals[i].4 - nv).abs() > 1e-6 {
                        vals[i].4 = nv;
                        any = true;
                    }
                }
            }
            if !any {
                break;
            }
        }
        vals
    }

    pub fn solve_constraints(&mut self, anchored_pts: &[usize]) {
        if self.constraints.is_empty() || self.points.is_empty() {
            return;
        }
        crate::constraint_solver::solve_sketch_constraints_lm(self, anchored_pts);
        let fallback_n = self.support.frame().map(|(_, _, _, n)| n).unwrap_or(Vec3::Z);
        self.sync_pinned_points(fallback_n);
    }

    /// Interactive drag solver with soft-pinning on active cursor targets (`w_drag` spring)
    /// so constrained axes/angles hold rigid while unconstrained DOFs follow the cursor smoothly.
    pub fn solve_constraints_drag(
        &mut self,
        drag_targets: &[(usize, Vec3)],
        drag_workplane: WorkplaneKind,
    ) {
        if self.constraints.is_empty() || self.points.is_empty() {
            return;
        }
        crate::constraint_solver::solve_sketch_constraints_lm_drag(self, drag_targets, drag_workplane);
        let fallback_n = self.support.frame().map(|(_, _, _, n)| n).unwrap_or(Vec3::Z);
        self.sync_pinned_points(fallback_n);
    }

    /// Extracts a self-contained copy of selected points and every segment, handle, weight,
    /// chain, split, blend, pin, and constraint belonging to them (for cross-sketch Ctrl+C).
    pub fn extract_selection_subgraph(&self, selected: &[usize]) -> Option<SketchData> {
        let mut pt_map: BTreeMap<usize, usize> = BTreeMap::new();
        let mut sub = SketchData {
            support: self.support.clone(),
            next_segment_id: 1,
            ..Default::default()
        };
        for &old_i in selected {
            if let Some(&pos) = self.points.get(old_i)
                && !pt_map.contains_key(&old_i)
            {
                let new_i = sub.points.len();
                pt_map.insert(old_i, new_i);
                sub.points.push(pos);
                sub.point_weights.push(self.point_weight(old_i));
            }
        }
        if pt_map.is_empty() {
            return Option::None;
        }

        let mut seg_map: BTreeMap<u64, u64> = BTreeMap::new();
        for seg in &self.segments {
            if seg.point_indices.iter().all(|i| pt_map.contains_key(i)) {
                let mut copy = seg.clone();
                let new_id = sub.alloc_id();
                seg_map.insert(seg.id, new_id);
                copy.id = new_id;
                copy.point_indices = seg.point_indices.iter().map(|i| pt_map[i]).collect();
                copy.handles = seg
                    .handles
                    .iter()
                    .filter_map(|h| {
                        pt_map.get(&h.point_idx).map(|&ni| PointBezierHandle {
                            point_idx: ni,
                            ..*h
                        })
                    })
                    .collect();
                sub.segments.push(copy);
            }
        }

        let mut split_map: BTreeMap<u64, u64> = BTreeMap::new();
        let map_edge_opt = |edge: Option<EdgeTargetRef>, seg_m: &BTreeMap<u64, u64>| match edge {
            Some(EdgeTargetRef::Segment(id)) => seg_m.get(&id).copied().map(EdgeTargetRef::Segment),
            _ => Option::None,
        };
        for sp in &self.splits {
            let Some(new_host) = map_edge_opt(sp.host, &seg_map) else {
                continue;
            };
            let marks: Vec<SplitMark> = sp
                .marks
                .iter()
                .filter_map(|m| {
                    pt_map.get(&m.point_idx).map(|&ni| SplitMark {
                        point_idx: ni,
                        ..*m
                    })
                })
                .collect();
            let split_points: Vec<usize> = sp
                .split_points
                .iter()
                .filter_map(|i| pt_map.get(i).copied())
                .collect();
            if marks.is_empty() && split_points.is_empty() {
                continue;
            }
            let new_sid = sub.alloc_id();
            split_map.insert(sp.id, new_sid);
            sub.splits.push(SketchSplit {
                id: new_sid,
                host: Some(new_host),
                marks,
                split_points,
                hidden_pieces: sp.hidden_pieces.clone(),
                expanded: sp.expanded,
            });
        }

        let map_edge_full = |edge: EdgeTargetRef| -> Option<EdgeTargetRef> {
            match edge {
                EdgeTargetRef::Segment(id) => seg_map.get(&id).copied().map(EdgeTargetRef::Segment),
                EdgeTargetRef::SplitPiece { split_id, piece_idx } => split_map
                    .get(&split_id)
                    .copied()
                    .map(|sid| EdgeTargetRef::SplitPiece {
                        split_id: sid,
                        piece_idx,
                    }),
                EdgeTargetRef::Chain(_) => Option::None,
            }
        };

        let mut chain_map: BTreeMap<u64, u64> = BTreeMap::new();
        for ch in &self.chains {
            let members = ch.effective_members();
            let mapped_members: Option<Vec<EdgeTargetRef>> =
                members.into_iter().map(map_edge_full).collect();
            let Some(m_refs) = mapped_members else {
                continue;
            };
            if m_refs.len() < 2 {
                continue;
            }
            let new_cid = sub.alloc_id();
            chain_map.insert(ch.id, new_cid);
            sub.chains.push(SketchChain {
                id: new_cid,
                segment_ids: m_refs
                    .iter()
                    .filter_map(|r| match r {
                        EdgeTargetRef::Segment(id) => Some(*id),
                        _ => Option::None,
                    })
                    .collect(),
                member_refs: m_refs,
                spline_handles: ch
                    .spline_handles
                    .iter()
                    .filter_map(|h| {
                        pt_map.get(&h.point_idx).map(|&ni| PointBezierHandle {
                            point_idx: ni,
                            ..*h
                        })
                    })
                    .collect(),
                ..ch.clone()
            });
        }

        for (&old_pi, pin) in &self.point_pins {
            if let Some(&new_pi) = pt_map.get(&old_pi)
                && let Some(new_tgt) = map_edge_full(pin.target).or_else(|| match pin.target {
                    EdgeTargetRef::Chain(cid) => chain_map.get(&cid).copied().map(EdgeTargetRef::Chain),
                    _ => Option::None,
                })
            {
                sub.point_pins.insert(
                    new_pi,
                    EdgePin {
                        target: new_tgt,
                        t: pin.t,
                    },
                );
            }
        }

        let map_edge_any = |edge: EdgeTargetRef| -> Option<EdgeTargetRef> {
            map_edge_full(edge).or_else(|| match edge {
                EdgeTargetRef::Chain(cid) => chain_map.get(&cid).copied().map(EdgeTargetRef::Chain),
                _ => Option::None,
            })
        };

        for bl in &self.blends {
            let side_a = if let Some(ref ext) = bl.ext_a {
                Some((bl.edge_a.and_then(map_edge_any), Some(ext.clone())))
            } else {
                bl.edge_a.and_then(map_edge_any).map(|e| (Some(e), Option::None))
            };
            let side_b = if let Some(ref ext) = bl.ext_b {
                Some((bl.edge_b.and_then(map_edge_any), Some(ext.clone())))
            } else {
                bl.edge_b.and_then(map_edge_any).map(|e| (Some(e), Option::None))
            };
            let (Some((ea, xa)), Some((eb, xb))) = (side_a, side_b) else {
                continue;
            };
            let mut bcopy = bl.clone();
            bcopy.id = sub.alloc_id();
            bcopy.edge_a = ea;
            bcopy.ext_a = xa;
            bcopy.edge_b = eb;
            bcopy.ext_b = xb;
            bcopy.pt_a = bl.pt_a.and_then(|i| pt_map.get(&i).copied());
            bcopy.pt_b = bl.pt_b.and_then(|i| pt_map.get(&i).copied());
            sub.blends.push(bcopy);
        }

        let map_anchor = |a: ConstraintAnchor| -> Option<ConstraintAnchor> {
            match a {
                ConstraintAnchor::Point(i) => pt_map.get(&i).copied().map(ConstraintAnchor::Point),
                ConstraintAnchor::WorldOrigin | ConstraintAnchor::PlaneOrigin => Some(a),
            }
        };
        let mut cn_map: BTreeMap<u64, u64> = BTreeMap::new();
        for cn in &self.constraints {
            let (Some(a), Some(b)) = (map_anchor(cn.pt_a), map_anchor(cn.pt_b)) else {
                continue;
            };
            let c_opt = match cn.pt_c {
                Some(old_c) => match map_anchor(old_c) {
                    Some(nc) => Some(nc),
                    Option::None => continue,
                },
                Option::None => Option::None,
            };
            let d_opt = match cn.pt_d {
                Some(old_d) => match map_anchor(old_d) {
                    Some(nd) => Some(nd),
                    Option::None => continue,
                },
                Option::None => Option::None,
            };
            let new_id = sub.alloc_id();
            cn_map.insert(cn.id, new_id);
            let mut copy = cn.clone();
            copy.id = new_id;
            copy.pt_a = a;
            copy.pt_b = b;
            copy.pt_c = c_opt;
            copy.pt_d = d_opt;
            sub.constraints.push(copy);
        }
        for cn in &mut sub.constraints {
            let remap_ref = |r: &mut Option<ConstraintValueRef>| {
                if let Some(rv) = r {
                    if let Some(&mapped_src) = cn_map.get(&rv.source_id) {
                        rv.source_id = mapped_src;
                    } else {
                        *r = Option::None;
                    }
                }
            };
            remap_ref(&mut cn.ref_direct);
            remap_ref(&mut cn.ref_x);
            remap_ref(&mut cn.ref_y);
            remap_ref(&mut cn.ref_z);
            remap_ref(&mut cn.ref_angle);
        }

        Some(sub)
    }

    /// Pastes a copied subgraph at exact coordinates (adapting Plane <-> 3D support & local axes seamlessly).
    pub fn paste_subgraph(&mut self, clip: &SketchData) -> Vec<usize> {
        if clip.points.is_empty() {
            return Vec::new();
        }
        let base_idx = self.points.len();
        let src_frame = clip.support.frame();
        let dst_frame = self.support.frame();
        let (src_u, src_v, src_n) = src_frame
            .map(|(_, u, v, n)| (u, v, n))
            .unwrap_or((Vec3::X, Vec3::Y, Vec3::Z));
        let (dst_u, dst_v, dst_n) = dst_frame
            .map(|(_, u, v, n)| (u, v, n))
            .unwrap_or((Vec3::X, Vec3::Y, Vec3::Z));

        let mut pasted_pts = Vec::with_capacity(clip.points.len());
        for (i, &arr) in clip.points.iter().enumerate() {
            let world_p = Vec3::from_array(arr);
            let target_p = self.support.project_point(world_p);
            let idx = self.points.len();
            self.points.push(target_p.to_array());
            self.point_weights.push(clip.point_weight(i));
            pasted_pts.push(idx);
        }

        let adapt_offset = |off: [f32; 3]| -> [f32; 3] {
            let v = Vec3::from_array(off);
            if dst_frame.is_some() {
                (v - dst_n * v.dot(dst_n)).to_array()
            } else {
                off
            }
        };

        let mut seg_map: BTreeMap<u64, u64> = BTreeMap::new();
        for seg in &clip.segments {
            let new_id = self.alloc_id();
            seg_map.insert(seg.id, new_id);
            let mut copy = seg.clone();
            copy.id = new_id;
            copy.point_indices = seg.point_indices.iter().map(|i| i + base_idx).collect();
            copy.handles = seg
                .handles
                .iter()
                .map(|h| PointBezierHandle {
                    point_idx: h.point_idx + base_idx,
                    mode: h.mode,
                    in_offset: adapt_offset(h.in_offset),
                    out_offset: adapt_offset(h.out_offset),
                })
                .collect();
            self.segments.push(copy);
        }

        let mut split_map: BTreeMap<u64, u64> = BTreeMap::new();
        for sp in &clip.splits {
            let Some(EdgeTargetRef::Segment(old_host)) = sp.host else {
                continue;
            };
            let Some(&new_host) = seg_map.get(&old_host) else {
                continue;
            };
            let new_sid = self.alloc_id();
            split_map.insert(sp.id, new_sid);
            self.splits.push(SketchSplit {
                id: new_sid,
                host: Some(EdgeTargetRef::Segment(new_host)),
                marks: sp
                    .marks
                    .iter()
                    .map(|m| SplitMark {
                        point_idx: m.point_idx + base_idx,
                        ..*m
                    })
                    .collect(),
                split_points: sp.split_points.iter().map(|i| i + base_idx).collect(),
                hidden_pieces: sp.hidden_pieces.clone(),
                expanded: sp.expanded,
            });
        }

        let map_edge_no_chain = |edge: EdgeTargetRef| -> Option<EdgeTargetRef> {
            match edge {
                EdgeTargetRef::Segment(id) => seg_map.get(&id).copied().map(EdgeTargetRef::Segment),
                EdgeTargetRef::SplitPiece { split_id, piece_idx } => split_map
                    .get(&split_id)
                    .copied()
                    .map(|sid| EdgeTargetRef::SplitPiece {
                        split_id: sid,
                        piece_idx,
                    }),
                EdgeTargetRef::Chain(_) => Option::None,
            }
        };

        let mut chain_map: BTreeMap<u64, u64> = BTreeMap::new();
        for ch in &clip.chains {
            let mapped: Option<Vec<EdgeTargetRef>> =
                ch.effective_members().into_iter().map(map_edge_no_chain).collect();
            let Some(m_refs) = mapped else {
                continue;
            };
            let new_cid = self.alloc_id();
            chain_map.insert(ch.id, new_cid);
            self.chains.push(SketchChain {
                id: new_cid,
                segment_ids: m_refs
                    .iter()
                    .filter_map(|r| match r {
                        EdgeTargetRef::Segment(id) => Some(*id),
                        _ => Option::None,
                    })
                    .collect(),
                member_refs: m_refs,
                spline_handles: ch
                    .spline_handles
                    .iter()
                    .map(|h| PointBezierHandle {
                        point_idx: h.point_idx + base_idx,
                        mode: h.mode,
                        in_offset: adapt_offset(h.in_offset),
                        out_offset: adapt_offset(h.out_offset),
                    })
                    .collect(),
                ..ch.clone()
            });
        }

        let map_edge_any = |edge: EdgeTargetRef| -> Option<EdgeTargetRef> {
            map_edge_no_chain(edge).or_else(|| match edge {
                EdgeTargetRef::Chain(cid) => chain_map.get(&cid).copied().map(EdgeTargetRef::Chain),
                _ => Option::None,
            })
        };

        for (&old_pi, pin) in &clip.point_pins {
            if let Some(new_tgt) = map_edge_any(pin.target) {
                self.point_pins.insert(
                    old_pi + base_idx,
                    EdgePin {
                        target: new_tgt,
                        t: pin.t,
                    },
                );
            }
        }

        for bl in &clip.blends {
            let ea = bl.edge_a.and_then(map_edge_any);
            let eb = bl.edge_b.and_then(map_edge_any);
            if (ea.is_none() && bl.ext_a.is_none()) || (eb.is_none() && bl.ext_b.is_none()) {
                continue;
            }
            let new_bid = self.alloc_id();
            self.blends.push(SketchBlend {
                id: new_bid,
                edge_a: ea,
                edge_b: eb,
                pt_a: bl.pt_a.map(|i| i + base_idx),
                pt_b: bl.pt_b.map(|i| i + base_idx),
                ..bl.clone()
            });
        }

        let adapt_anchor = |a: ConstraintAnchor| -> Option<ConstraintAnchor> {
            match a {
                ConstraintAnchor::Point(i) => Some(ConstraintAnchor::Point(i + base_idx)),
                ConstraintAnchor::WorldOrigin => Some(ConstraintAnchor::WorldOrigin),
                ConstraintAnchor::PlaneOrigin => {
                    if dst_frame.is_some() {
                        Some(ConstraintAnchor::PlaneOrigin)
                    } else if src_frame.is_some_and(|(o, ..)| o.length_squared() < 1e-6) {
                        Some(ConstraintAnchor::WorldOrigin)
                    } else {
                        Option::None
                    }
                }
            }
        };

        let mut cn_map: BTreeMap<u64, u64> = BTreeMap::new();
        let paste_start_cn = self.constraints.len();
        for cn in &clip.constraints {
            let (Some(a), Some(b)) = (adapt_anchor(cn.pt_a), adapt_anchor(cn.pt_b)) else {
                continue;
            };
            let c_opt = match cn.pt_c {
                Some(oc) => match adapt_anchor(oc) {
                    Some(nc) => Some(nc),
                    Option::None => continue,
                },
                Option::None => Option::None,
            };
            let d_opt = match cn.pt_d {
                Some(od) => match adapt_anchor(od) {
                    Some(nd) => Some(nd),
                    Option::None => continue,
                },
                Option::None => Option::None,
            };
            let remap_edge_fix = |t: EdgeFixTarget| -> Option<EdgeFixTarget> {
                match t {
                    EdgeFixTarget::SegmentEdge { seg_id, edge_idx } => {
                        match map_edge_any(EdgeTargetRef::Segment(seg_id))? {
                            EdgeTargetRef::Segment(nsid) => Some(EdgeFixTarget::SegmentEdge {
                                seg_id: nsid,
                                edge_idx,
                            }),
                            _ => Option::None,
                        }
                    }
                    EdgeFixTarget::CurveSegment(seg_id) => {
                        match map_edge_any(EdgeTargetRef::Segment(seg_id))? {
                            EdgeTargetRef::Segment(nsid) => Some(EdgeFixTarget::CurveSegment(nsid)),
                            _ => Option::None,
                        }
                    }
                    EdgeFixTarget::SplitPiece {
                        split_id,
                        piece_idx,
                    } => match map_edge_any(EdgeTargetRef::SplitPiece {
                        split_id,
                        piece_idx,
                    })? {
                        EdgeTargetRef::SplitPiece {
                            split_id: nsp,
                            piece_idx: np,
                        } => Some(EdgeFixTarget::SplitPiece {
                            split_id: nsp,
                            piece_idx: np,
                        }),
                        _ => Option::None,
                    },
                    EdgeFixTarget::GlobalAxis(ax) => Some(EdgeFixTarget::GlobalAxis(ax)),
                    EdgeFixTarget::LocalDatumAxis(ax) => {
                        dst_frame.is_some().then_some(EdgeFixTarget::LocalDatumAxis(ax))
                    }
                    EdgeFixTarget::GridLine {
                        is_local,
                        slide_axis,
                        offset_a,
                        offset_b,
                    } => {
                        if !is_local || dst_frame.is_some() {
                            Some(EdgeFixTarget::GridLine {
                                is_local,
                                slide_axis,
                                offset_a,
                                offset_b,
                            })
                        } else {
                            Option::None
                        }
                    }
                }
            };
            let new_et = match cn.edge_target {
                Some(t) => match remap_edge_fix(t) {
                    Some(nt) => Some(nt),
                    Option::None => continue,
                },
                Option::None => Option::None,
            };
            let new_et_b = match cn.edge_target_b {
                Some(t) => match remap_edge_fix(t) {
                    Some(nt) => Some(nt),
                    Option::None => continue,
                },
                Option::None => Option::None,
            };
            let new_cid = self.alloc_id();
            cn_map.insert(cn.id, new_cid);
            let mut copy = cn.clone();
            copy.id = new_cid;
            copy.pt_a = a;
            copy.pt_b = b;
            copy.pt_c = c_opt;
            copy.pt_d = d_opt;
            copy.edge_target = new_et;
            copy.edge_target_b = new_et_b;
            if copy.kind == SketchConstraintKind::Fixed {
                copy.fixed_pos = self
                    .support
                    .project_point(Vec3::from_array(copy.fixed_pos))
                    .to_array();
            } else if copy.kind == SketchConstraintKind::Distance && dst_frame.is_none() && src_frame.is_some() && !copy.direct {
                // Convert plane-local delta cleanly into 3D world space (removing plane dependency).
                let world_d = src_u * copy.target_x + src_v * copy.target_y + src_n * copy.target_z;
                copy.target_x = world_d.x;
                copy.target_y = world_d.y;
                copy.target_z = world_d.z;
                if src_u.distance_squared(Vec3::X) > 1e-4 || src_v.distance_squared(Vec3::Y) > 1e-4 {
                    copy.direct = true;
                    copy.target_direct = world_d.length().max(0.0);
                }
            } else if copy.kind == SketchConstraintKind::Distance && dst_frame.is_some() && !copy.direct {
                let world_d = src_u * copy.target_x + src_v * copy.target_y + src_n * copy.target_z;
                copy.target_x = world_d.dot(dst_u);
                copy.target_y = world_d.dot(dst_v);
                copy.target_z = world_d.dot(dst_n);
            }
            if dst_frame.is_some() {
                copy.ref_normal = Some(dst_n.to_array());
            }
            self.constraints.push(copy);
        }
        for cn in &mut self.constraints[paste_start_cn..] {
            let remap_ref = |r: &mut Option<ConstraintValueRef>| {
                if let Some(rv) = r {
                    if let Some(&m) = cn_map.get(&rv.source_id) {
                        rv.source_id = m;
                    } else {
                        *r = Option::None;
                    }
                }
            };
            remap_ref(&mut cn.ref_direct);
            remap_ref(&mut cn.ref_x);
            remap_ref(&mut cn.ref_y);
            remap_ref(&mut cn.ref_z);
            remap_ref(&mut cn.ref_angle);
        }

        self.sync_pinned_points(dst_n);
        pasted_pts
    }

    /// Pulls a NURBS interior/exterior knot point on the curve at parameter `u_val` toward `target_world`,
    /// moving the influencing control points proportionally to their rational B-spline basis weights like a Fit Point.
    pub fn pull_nurbs_knot_like_fit_point(
        &mut self,
        seg_id: u64,
        u_val: f32,
        target_world: Vec3,
    ) -> Option<Vec3> {
        let seg = self.segments.iter().find(|s| s.id == seg_id)?.clone();
        if seg.effective_kind() != CurvePrimitiveKind::BSplineNurbs {
            return Option::None;
        }
        let raw_len = seg.point_indices.len();
        if raw_len < 2 {
            return Option::None;
        }
        let ctrl: Vec<Vec3> = seg
            .point_indices
            .iter()
            .filter_map(|&i| self.points.get(i).map(|a| Vec3::from_array(*a)))
            .collect();
        if ctrl.len() != raw_len {
            return Option::None;
        }
        let b = prepare_nurbs_basis_data(
            &ctrl,
            &seg.weights,
            seg.effective_nurbs_degree(),
            &seg.nurbs_knots,
            seg.closed,
        )?;
        let (c_old, p, span, basis, w_sum) = eval_prepared_nurbs_basis(&b, u_val);
        let projected_target = self.support.project_point(target_world);
        let delta = projected_target - c_old;
        if delta.length_squared() <= 1e-10 {
            return Some(c_old);
        }

        let mut pt_weights: BTreeMap<usize, f32> = BTreeMap::new();
        for r in 0..=p {
            let idx = span + r - p;
            if let Some(cp) = b.hom.get(idx) {
                let raw_pos = idx % raw_len;
                let global_pt = seg.point_indices[raw_pos];
                if !self.is_point_pinned(global_pt) {
                    let rw = (cp.w * basis[r]) / w_sum;
                    *pt_weights.entry(global_pt).or_insert(0.0) += rw;
                }
            }
        }
        let sum_sq: f32 = pt_weights.values().map(|&w| w * w).sum();
        if sum_sq <= 1e-6 {
            return Some(c_old);
        }
        for (pt_idx, rw) in pt_weights {
            if let Some(slot) = self.points.get_mut(pt_idx) {
                let shift = delta * (rw / sum_sq);
                *slot = self
                    .support
                    .project_point(Vec3::from_array(*slot) + shift)
                    .to_array();
            }
        }
        Some(projected_target)
    }

    pub fn toggle_close_on_selection(&mut self, selected: &[usize]) -> bool {
        let sel: BTreeSet<usize> = selected.iter().copied().collect();
        let mut changed = false;
        for seg in &mut self.segments {
            if seg.effective_kind().supports_closed()
                && seg.point_indices.iter().any(|idx| sel.contains(idx))
                && seg.point_indices.len() >= 3
            {
                seg.closed = !seg.closed;
                changed = true;
            }
        }
        changed
    }

    pub fn evaluated_segments(&self, fallback_normal: Vec3) -> Vec<Vec<Vec3>> {
        self.evaluated_segments_with_options(fallback_normal, 0.012, true)
            .into_iter()
            .map(|e| e.polyline)
            .collect()
    }

    /// Evaluates every active Curve Group, Chain, Split, Trim (with fake-cut dotted spans!),
    /// and G^n Blend curve into world polylines.
    pub fn evaluated_segments_with_options(
        &self,
        fallback_normal: Vec3,
        world_per_px: f32,
        include_construction: bool,
    ) -> Vec<EvaluatedCurveEntry> {
        let pts = self.vec3_points();
        let plane_normal = self
            .support
            .frame()
            .map(|(_, _, _, n)| n)
            .unwrap_or(fallback_normal);

        let chained_refs: BTreeSet<EdgeTargetRef> = self
            .chains
            .iter()
            .flat_map(|c| c.effective_members().into_iter())
            .collect();
        let split_hosts: BTreeSet<EdgeTargetRef> =
            self.splits.iter().filter_map(|s| s.host).collect();

        let mut base_entries: Vec<(Option<EdgeTargetRef>, EvaluatedCurveEntry)> = Vec::new();
        let mut raw_cache: HashMap<EdgeTargetRef, Vec<Vec3>> = HashMap::new();
        let need_raw_cache = !self.blends.is_empty() || !self.splits.is_empty() || !self.chains.is_empty();

        // 1. Standalone Curve Groups not consumed inside Chains or Splits
        for seg in &self.segments {
            let tgt = EdgeTargetRef::Segment(seg.id);
            if chained_refs.contains(&tgt) || split_hosts.contains(&tgt) {
                continue;
            }
            if seg.kind == CurvePrimitiveKind::None {
                continue;
            }
            if !include_construction && seg.is_construction {
                continue;
            }
            let poly = evaluate_curve_segment_adaptive(&pts, seg, plane_normal, world_per_px);
            if poly.len() >= 2 {
                if need_raw_cache {
                    raw_cache.insert(tgt, poly.clone());
                }
                base_entries.push((
                    Some(tgt),
                    EvaluatedCurveEntry {
                        target: HandleTarget::Segment(seg.id),
                        kind: seg.effective_kind(),
                        is_construction: seg.is_construction,
                        point_indices: seg.point_indices.clone(),
                        polyline: poly,
                    },
                ));
            }
        }

        // 2. Splits (if not consumed inside a Chain as whole pieces)
        for sp in &self.splits {
            let Some(host) = sp.host else {
                continue;
            };
            let host_poly = self.evaluate_target_raw_polyline_cached(
                host,
                &pts,
                plane_normal,
                world_per_px,
                &mut raw_cache,
                0,
            );
            if host_poly.len() < 2 {
                continue;
            }
            let spans = self.split_intervals_for(sp, &host_poly);
            for (piece_idx, (t0, t1)) in spans.into_iter().enumerate() {
                let piece_ref = EdgeTargetRef::SplitPiece {
                    split_id: sp.id,
                    piece_idx,
                };
                if chained_refs.contains(&piece_ref) {
                    continue;
                }
                let hidden = sp.hidden_pieces.contains(&piece_idx);
                if hidden && !include_construction {
                    continue;
                }
                let poly = slice_polyline_arc(&host_poly, t0, t1);
                if poly.len() >= 2 {
                    if !self.blends.is_empty() {
                        raw_cache.insert(piece_ref, poly.clone());
                    }
                    base_entries.push((
                        Some(piece_ref),
                        EvaluatedCurveEntry {
                            target: HandleTarget::SplitPiece {
                                split_id: sp.id,
                                piece_idx,
                            },
                            kind: CurvePrimitiveKind::BSplineNurbs,
                            is_construction: hidden,
                            point_indices: sp.split_points.clone(),
                            polyline: poly,
                        },
                    ));
                }
            }
        }

        // 3. Chains (if not themselves split downstream by a Split)
        for ch in &self.chains {
            let tgt = EdgeTargetRef::Chain(ch.id);
            if split_hosts.contains(&tgt) {
                continue;
            }
            if !include_construction && ch.is_construction {
                continue;
            }
            if ch.mode == ChainMode::Spline {
                if let Some(ordered_pts) = self.chain_ordered_points(ch.id, &pts)
                    && ordered_pts.len() >= 2
                {
                    let weights = ordered_pts.iter().map(|&pi| self.point_weight(pi)).collect();
                    let synthetic = CurveSegment {
                        id: ch.id,
                        kind: if ordered_pts.len() == 2 {
                            CurvePrimitiveKind::Line
                        } else {
                            CurvePrimitiveKind::BezierHandles
                        },
                        point_indices: ordered_pts.clone(),
                        closed: ch.closed,
                        is_construction: ch.is_construction,
                        weights,
                        handles: ch.spline_handles.clone(),
                        ..Default::default()
                    };
                    let poly = evaluate_curve_segment_adaptive(
                        &pts,
                        &synthetic,
                        plane_normal,
                        world_per_px,
                    );
                    if poly.len() >= 2 {
                        if !self.blends.is_empty() {
                            raw_cache.insert(tgt, poly.clone());
                        }
                        base_entries.push((
                            Some(tgt),
                            EvaluatedCurveEntry {
                                target: HandleTarget::Chain(ch.id),
                                kind: synthetic.kind,
                                is_construction: ch.is_construction,
                                point_indices: ordered_pts,
                                polyline: poly,
                            },
                        ));
                    }
                }
            } else {
                let joined = self.evaluate_joined_chain_polyline_cached(
                    ch,
                    &pts,
                    plane_normal,
                    world_per_px,
                    &mut raw_cache,
                    0,
                );
                if joined.len() >= 2 {
                    if !self.blends.is_empty() {
                        raw_cache.insert(tgt, joined.clone());
                    }
                    base_entries.push((
                        Some(tgt),
                        EvaluatedCurveEntry {
                            target: HandleTarget::Chain(ch.id),
                            kind: CurvePrimitiveKind::BSplineNurbs,
                            is_construction: ch.is_construction,
                            point_indices: ch.segment_ids.iter().filter_map(|&sid| {
                                self.segments.iter().find(|s| s.id == sid).map(|s| s.point_indices.clone())
                            }).flatten().collect(),
                            polyline: joined,
                        },
                    ));
                }
            }
        }

        // 4. Blends (G^n continuous bridge curves across internal OR external sketch edges)
        for bl in &self.blends {
            if !include_construction && bl.is_construction {
                continue;
            }
            let poly_a: Vec<Vec3> = if let Some(ref ext) = bl.ext_a
                && ext.cached_polyline.len() >= 2
            {
                ext.cached_polyline
                    .iter()
                    .map(|a| Vec3::from_array(*a))
                    .collect()
            } else if let Some(ea) = bl.edge_a {
                self.evaluate_target_raw_polyline_cached(
                    ea,
                    &pts,
                    plane_normal,
                    world_per_px,
                    &mut raw_cache,
                    0,
                )
            } else {
                continue;
            };
            let poly_b: Vec<Vec3> = if let Some(ref ext) = bl.ext_b
                && ext.cached_polyline.len() >= 2
            {
                ext.cached_polyline
                    .iter()
                    .map(|a| Vec3::from_array(*a))
                    .collect()
            } else if let Some(eb) = bl.edge_b {
                self.evaluate_target_raw_polyline_cached(
                    eb,
                    &pts,
                    plane_normal,
                    world_per_px,
                    &mut raw_cache,
                    0,
                )
            } else {
                continue;
            };
            if poly_a.len() < 2 || poly_b.len() < 2 {
                continue;
            }
            let blend_poly = evaluate_gn_blend(
                &poly_a,
                bl.t_a.clamp(0.0, 1.0),
                &poly_b,
                bl.t_b.clamp(0.0, 1.0),
                bl.continuity_a,
                bl.continuity_b,
                bl.length_a,
                bl.length_b,
                bl.flip_a,
                bl.flip_b,
                plane_normal,
                world_per_px,
            );
            if blend_poly.len() >= 2 {
                let mut blend_pts = Vec::with_capacity(2);
                if let Some(ia) = bl.pt_a.filter(|&i| i < pts.len()) {
                    blend_pts.push(ia);
                }
                if let Some(ib) = bl.pt_b.filter(|&i| i < pts.len())
                    && !blend_pts.contains(&ib)
                {
                    blend_pts.push(ib);
                }
                base_entries.push((
                    Option::None,
                    EvaluatedCurveEntry {
                        target: HandleTarget::Blend(bl.id),
                        kind: CurvePrimitiveKind::BezierNurbs,
                        is_construction: bl.is_construction,
                        point_indices: blend_pts,
                        polyline: blend_poly,
                    },
                ));
            }
        }

        // 5. Apply non-destructive **Trims / Disappear Edges** cleanly over matching entries!
        let mut final_out = Vec::with_capacity(base_entries.len() + self.trims.len() * 2);
        for (tgt_opt, entry) in base_entries {
            let matching_trims: Vec<&SketchTrim> = tgt_opt
                .map(|tgt| {
                    self.trims
                        .iter()
                        .filter(|t| t.host == Some(tgt))
                        .collect()
                })
                .unwrap_or_default();
            if matching_trims.is_empty() {
                final_out.push(entry);
                continue;
            }

            // Collect trimmed (dotted/disappeared) parameter intervals `[lo, hi]`
            let mut dotted_spans: Vec<(f32, f32, u64)> = Vec::new();
            for tr in matching_trims {
                let ta = self.point_pins.get(&tr.pt_a).map(|p| p.t).unwrap_or(0.25);
                let tb = self.point_pins.get(&tr.pt_b).map(|p| p.t).unwrap_or(0.75);
                let (lo, hi) = (ta.min(tb), ta.max(tb));
                if tr.keep_inside {
                    if lo > 1e-4 {
                        dotted_spans.push((0.0, lo, tr.id));
                    }
                    if hi < 1.0 - 1e-4 {
                        dotted_spans.push((hi, 1.0, tr.id));
                    }
                } else if (hi - lo) > 1e-4 {
                    dotted_spans.push((lo, hi, tr.id));
                }
            }
            dotted_spans.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));

            let mut cursor = 0.0_f32;
            for (lo, hi, trim_id) in dotted_spans {
                let s0 = lo.max(cursor);
                if s0 - cursor > 1e-4 {
                    let solid = slice_polyline_arc(&entry.polyline, cursor, s0);
                    if solid.len() >= 2 {
                        final_out.push(EvaluatedCurveEntry {
                            polyline: solid,
                            ..entry.clone()
                        });
                    }
                }
                if hi - s0 > 1e-4 {
                    if include_construction {
                        let dotted = slice_polyline_arc(&entry.polyline, s0, hi);
                        if dotted.len() >= 2 {
                            final_out.push(EvaluatedCurveEntry {
                                target: HandleTarget::Trim(trim_id),
                                kind: entry.kind,
                                is_construction: true,
                                point_indices: entry.point_indices.clone(),
                                polyline: dotted,
                            });
                        }
                    }
                    cursor = hi;
                }
            }
            if 1.0 - cursor > 1e-4 && !entry.is_construction {
                let solid = slice_polyline_arc(&entry.polyline, cursor, 1.0);
                if solid.len() >= 2 {
                    final_out.push(EvaluatedCurveEntry {
                        polyline: solid,
                        ..entry.clone()
                    });
                }
            }
        }

        final_out
    }

    pub fn build_topology(&self, fallback_normal: Vec3) -> CadTopology {
        self.build_topology_with_options(fallback_normal, 0.012, false)
    }

    pub fn build_topology_with_options(
        &self,
        fallback_normal: Vec3,
        world_per_px: f32,
        include_construction: bool,
    ) -> CadTopology {
        let pts = self.vec3_points();
        let plane_normal = self
            .support
            .frame()
            .map(|(_, _, _, n)| n)
            .unwrap_or(fallback_normal);

        let mut boundary_edges = Vec::new();
        for entry in
            self.evaluated_segments_with_options(plane_normal, world_per_px, include_construction)
        {
            for w in entry.polyline.windows(2) {
                if (w[1] - w[0]).length_squared() > 1e-10 {
                    boundary_edges.push((w[0], w[1], plane_normal));
                }
            }
        }

        let mut wireframe_edges = Vec::new();
        for seg in &self.segments {
            if !include_construction && seg.is_construction {
                continue;
            }
            if !matches!(seg.effective_kind(), CurvePrimitiveKind::None | CurvePrimitiveKind::Line) {
                let ctrl: Vec<Vec3> = seg
                    .point_indices
                    .iter()
                    .filter_map(|&i| pts.get(i).copied())
                    .collect();
                for w in ctrl.windows(2) {
                    wireframe_edges.push((w[0], w[1], plane_normal));
                }
            }
        }

        let vertices: Vec<(Vec3, Vec3)> = pts.iter().map(|&p| (p, plane_normal)).collect();
        let (bounds_center, bounds_radius) = if pts.is_empty() {
            (Vec3::ZERO, 1.0)
        } else {
            let min_b = pts.iter().copied().fold(Vec3::splat(f32::INFINITY), Vec3::min);
            let max_b = pts
                .iter()
                .copied()
                .fold(Vec3::splat(f32::NEG_INFINITY), Vec3::max);
            let center = (min_b + max_b) * 0.5;
            let rad = pts
                .iter()
                .map(|&p| (p - center).length())
                .fold(0.0_f32, f32::max)
                .max(0.25);
            (center, rad)
        };

        CadTopology {
            vertices,
            wireframe_edges,
            boundary_edges,
            triangles: Vec::new(),
            bounds_center,
            bounds_radius,
            vert_curvature: vec![[0.0, 0.0]; pts.len()],
            source_mesh: Some(build_empty_sketch_mesh()),
        }
    }
}

pub fn format_knots_list(knots: &[f32]) -> String {
    knots
        .iter()
        .map(|k| {
            let s = format!("{k:.3}");
            s.trim_end_matches('0').trim_end_matches('.').to_owned()
        })
        .collect::<Vec<_>>()
        .join(", ")
}

pub fn parse_knots_str(input: &str) -> Option<Vec<f32>> {
    let mut vals = Vec::new();
    for part in input.split(|c: char| c == ',' || c.is_whitespace()) {
        let t = part.trim();
        if t.is_empty() {
            continue;
        }
        let v: f32 = t.parse().ok()?;
        if !v.is_finite() {
            return Option::None;
        }
        vals.push(v);
    }
    if vals.len() >= 4 && is_monotonic_non_decreasing(&vals) {
        Some(vals)
    } else {
        Option::None
    }
}

pub fn is_monotonic_non_decreasing(v: &[f32]) -> bool {
    v.windows(2).all(|w| w[1] + 1e-6 >= w[0]) && v.last().is_some_and(|l| *l > v[0] + 1e-6)
}

pub fn clamped_uniform_knots(n_ctrl: usize, degree: usize) -> Vec<f32> {
    let n = n_ctrl.saturating_sub(1);
    let m = n + degree + 1;
    let interior_spans = (n + 1).saturating_sub(degree).max(1) as f32;
    let mut knots = vec![0.0_f32; m + 1];
    for (j, k) in knots.iter_mut().enumerate() {
        if j <= degree {
            *k = 0.0;
        } else if j >= m - degree {
            *k = 1.0;
        } else {
            *k = (j - degree) as f32 / interior_spans;
        }
    }
    knots
}

pub fn periodic_uniform_knots(n_ctrl: usize, degree: usize) -> Vec<f32> {
    let m = n_ctrl + degree + 1;
    (0..m).map(|j| j as f32 / (m - 1).max(1) as f32).collect()
}

fn apply_handle_mode_transition(
    entry: &mut PointBezierHandle,
    cur_in: Vec3,
    cur_out: Vec3,
    new_mode: BezierHandleMode,
) {
    match new_mode {
        BezierHandleMode::Auto => entry.mode = BezierHandleMode::Auto,
        BezierHandleMode::Aligned => {
            if entry.mode == BezierHandleMode::Auto {
                entry.in_offset = cur_in.to_array();
                entry.out_offset = cur_out.to_array();
            } else {
                let v_in = Vec3::from_array(entry.in_offset);
                let v_out = Vec3::from_array(entry.out_offset);
                let dir = (v_out - v_in).normalize_or_zero();
                if dir.length_squared() > 1e-6 {
                    entry.in_offset = (-dir * v_in.length()).to_array();
                    entry.out_offset = (dir * v_out.length()).to_array();
                }
            }
            entry.mode = BezierHandleMode::Aligned;
        }
        BezierHandleMode::Free => {
            if entry.mode == BezierHandleMode::Auto {
                entry.in_offset = cur_in.to_array();
                entry.out_offset = cur_out.to_array();
            }
            entry.mode = BezierHandleMode::Free;
        }
    }
}

fn update_handle_entry_on_drag(
    entry: &mut PointBezierHandle,
    cur_in: Vec3,
    cur_out: Vec3,
    is_out: bool,
    new_offset: Vec3,
    alt_free: bool,
) {
    if entry.mode == BezierHandleMode::Auto {
        entry.in_offset = cur_in.to_array();
        entry.out_offset = cur_out.to_array();
        entry.mode = if alt_free {
            BezierHandleMode::Free
        } else {
            BezierHandleMode::Aligned
        };
    } else if alt_free {
        entry.mode = BezierHandleMode::Free;
    }

    if is_out {
        entry.out_offset = new_offset.to_array();
        if entry.mode == BezierHandleMode::Aligned {
            let old_in_len = Vec3::from_array(entry.in_offset).length();
            let target_len = if old_in_len > 1e-4 {
                old_in_len
            } else {
                new_offset.length()
            };
            let dir = new_offset.normalize_or_zero();
            if dir.length_squared() > 1e-6 {
                entry.in_offset = (-dir * target_len).to_array();
            }
        }
    } else {
        entry.in_offset = new_offset.to_array();
        if entry.mode == BezierHandleMode::Aligned {
            let old_out_len = Vec3::from_array(entry.out_offset).length();
            let target_len = if old_out_len > 1e-4 {
                old_out_len
            } else {
                new_offset.length()
            };
            let dir = new_offset.normalize_or_zero();
            if dir.length_squared() > 1e-6 {
                entry.out_offset = (-dir * target_len).to_array();
            }
        }
    }
}

pub fn build_empty_sketch_mesh() -> Mesh {
    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, default());
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, Vec::<[f32; 3]>::new());
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, Vec::<[f32; 3]>::new());
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, Vec::<[f32; 2]>::new());
    mesh.insert_indices(Indices::U32(Vec::new()));
    mesh
}

pub fn auto_bezier_handles(ctrl: &[Vec3], closed: bool) -> Vec<(Vec3, Vec3)> {
    let n = ctrl.len();
    if n == 0 {
        return Vec::new();
    }
    if n == 1 {
        return vec![(Vec3::ZERO, Vec3::ZERO)];
    }

    let mut out = vec![(Vec3::ZERO, Vec3::ZERO); n];
    for i in 0..n {
        if !closed && (i == 0 || i == n - 1) {
            continue;
        }
        let prev = ctrl[(i + n - 1) % n];
        let next = ctrl[(i + 1) % n];
        let d_in = (ctrl[i] - prev).length();
        let d_out = (next - ctrl[i]).length();
        let mut dir = (next - prev).normalize_or_zero();
        if dir.length_squared() < 1e-6 {
            dir = (next - ctrl[i]).normalize_or_zero();
        }
        out[i] = (-dir * (d_in / 3.0), dir * (d_out / 3.0));
    }

    if !closed && n >= 2 {
        let p0 = ctrl[0];
        let p1 = ctrl[1];
        let p1_in_world = p1 + out[1].0;
        let d0 = (p1 - p0).length();
        let dir0 = if n >= 3 {
            (p1_in_world - p0).normalize_or_zero()
        } else {
            (p1 - p0).normalize_or_zero()
        };
        let dir0 = if dir0.length_squared() > 1e-6 {
            dir0
        } else {
            (p1 - p0).normalize_or_zero()
        };
        out[0] = (-dir0 * (d0 / 3.0), dir0 * (d0 / 3.0));

        let pn = ctrl[n - 1];
        let pm = ctrl[n - 2];
        let pm_out_world = pm + out[n - 2].1;
        let dn = (pn - pm).length();
        let dirn = if n >= 3 {
            (pn - pm_out_world).normalize_or_zero()
        } else {
            (pn - pm).normalize_or_zero()
        };
        let dirn = if dirn.length_squared() > 1e-6 {
            dirn
        } else {
            (pn - pm).normalize_or_zero()
        };
        out[n - 1] = (-dirn * (dn / 3.0), dirn * (dn / 3.0));
    }
    out
}

pub fn resolved_handles_for_curve(
    all_points: &[Vec3],
    point_indices: &[usize],
    stored: &[PointBezierHandle],
    closed: bool,
) -> Vec<(Vec3, Vec3)> {
    let ctrl: Vec<Vec3> = point_indices
        .iter()
        .filter_map(|&pi| all_points.get(pi).copied())
        .collect();
    let auto = auto_bezier_handles(&ctrl, closed);
    let mut map: BTreeMap<usize, PointBezierHandle> = BTreeMap::new();
    for &h in stored {
        map.insert(h.point_idx, h);
    }

    point_indices
        .iter()
        .enumerate()
        .filter_map(|(loc_i, &pi)| {
            let _ = all_points.get(pi)?;
            let auto_pair = auto.get(loc_i).copied().unwrap_or((Vec3::ZERO, Vec3::ZERO));
            if let Some(h) = map.get(&pi)
                && h.mode != BezierHandleMode::Auto
            {
                Some((
                    Vec3::from_array(h.in_offset),
                    Vec3::from_array(h.out_offset),
                ))
            } else {
                Some(auto_pair)
            }
        })
        .collect()
}

pub fn evaluate_curve_segment(
    all_points: &[Vec3],
    seg: &CurveSegment,
    plane_normal_hint: Vec3,
) -> Vec<Vec3> {
    evaluate_curve_segment_adaptive(all_points, seg, plane_normal_hint, 0.012)
}

pub fn evaluate_curve_segment_adaptive(
    all_points: &[Vec3],
    seg: &CurveSegment,
    plane_normal_hint: Vec3,
    world_per_px: f32,
) -> Vec<Vec3> {
    if seg.kind == CurvePrimitiveKind::None {
        return Vec::new();
    }
    let ctrl: Vec<Vec3> = seg
        .point_indices
        .iter()
        .filter_map(|&i| all_points.get(i).copied())
        .collect();
    if ctrl.len() < 2 {
        return Vec::new();
    }

    let seg_normal_locked = seg
        .plane_normal
        .map(Vec3::from_array)
        .filter(|v| v.length_squared() > 1e-6)
        .map(Vec3::normalize);
    let seg_normal = seg_normal_locked.unwrap_or(plane_normal_hint);

    let mut out = match seg.kind {
        CurvePrimitiveKind::None => return Vec::new(),
        CurvePrimitiveKind::Line | CurvePrimitiveKind::Polyline => {
            let mut v = ctrl.clone();
            if seg.closed && ctrl.len() >= 3 {
                v.push(ctrl[0]);
            }
            return v;
        }
        CurvePrimitiveKind::FitPointSpline => evaluate_fit_spline(&ctrl, seg.closed, world_per_px),
        CurvePrimitiveKind::BezierHandles => evaluate_bezier_handles(
            all_points,
            &seg.point_indices,
            &ctrl,
            &seg.handles,
            &seg.weights,
            seg.closed,
            world_per_px,
        ),
        CurvePrimitiveKind::BezierNurbs => evaluate_rational_bezier_degree(
            &ctrl,
            &seg.weights,
            seg.effective_bezier_degree(),
            seg.closed,
            world_per_px,
        ),
        CurvePrimitiveKind::BSplineNurbs => evaluate_nurbs_bspline_custom(
            &ctrl,
            &seg.weights,
            seg.effective_nurbs_degree(),
            &seg.nurbs_knots,
            seg.closed,
            world_per_px,
        ),
        CurvePrimitiveKind::ArcThreePoint => {
            evaluate_circular_arc(&ctrl, seg_normal, world_per_px)
        }
        CurvePrimitiveKind::CenterArc => {
            evaluate_center_arc(&ctrl, seg_normal, world_per_px)
        }
        CurvePrimitiveKind::ArcTwoAndMidPoint => {
            if ctrl.len() >= 3 {
                let reordered = [ctrl[0], ctrl[2], ctrl[1]];
                evaluate_circular_arc(&reordered, seg_normal, world_per_px)
            } else {
                evaluate_circular_arc(&ctrl, seg_normal, world_per_px)
            }
        }
        CurvePrimitiveKind::Parabola => evaluate_parabola(&ctrl, seg_normal, world_per_px),
        CurvePrimitiveKind::Circle => {
            evaluate_conic_3pt_radii(&ctrl, true, seg_normal, seg_normal_locked.is_some(), world_per_px)
        }
        CurvePrimitiveKind::Ellipse => {
            evaluate_conic_3pt_radii(&ctrl, false, seg_normal, seg_normal_locked.is_some(), world_per_px)
        }
    };

    if seg.closed
        && seg.kind.supports_closed()
        && out.len() >= 2
        && out
            .first()
            .zip(out.last())
            .is_some_and(|(a, b)| (*a - *b).length_squared() > 1e-8)
    {
        out.push(out[0]);
    }
    out
}

fn adaptive_steps_for_length(
    world_len: f32,
    world_per_px: f32,
    min_steps: usize,
    max_steps: usize,
) -> usize {
    let hi = max_steps.max(1);
    let lo = min_steps.min(hi);
    let target_chord = (world_per_px * 2.2).max(1e-4);
    ((world_len / target_chord).ceil() as usize).clamp(lo, hi)
}

fn polyline_length(pts: &[Vec3]) -> f32 {
    pts.windows(2).map(|w| (w[1] - w[0]).length()).sum()
}

/// Cumulative arc-length array matching `pts.len()`.
fn arc_lengths_of(pts: &[Vec3]) -> Vec<f32> {
    let mut cum = Vec::with_capacity(pts.len());
    let mut acc = 0.0_f32;
    for (i, &p) in pts.iter().enumerate() {
        if i > 0 {
            acc += (p - pts[i - 1]).length();
        }
        cum.push(acc);
    }
    cum
}

/// Samples a polyline at normalized arc-length `t in [0.0, 1.0]`.
pub fn sample_polyline_at_t(pts: &[Vec3], t: f32) -> Vec3 {
    if pts.is_empty() {
        return Vec3::ZERO;
    }
    if pts.len() == 1 {
        return pts[0];
    }
    let cum = arc_lengths_of(pts);
    let total = *cum.last().unwrap_or(&0.0);
    if total < 1e-7 {
        return pts[0];
    }
    let target_s = t.clamp(0.0, 1.0) * total;
    for i in 1..pts.len() {
        if cum[i] >= target_s || i == pts.len() - 1 {
            let span = (cum[i] - cum[i - 1]).max(1e-7);
            let alpha = ((target_s - cum[i - 1]) / span).clamp(0.0, 1.0);
            return pts[i - 1].lerp(pts[i], alpha);
        }
    }
    *pts.last().unwrap()
}

/// Computes normalized arc-length `t in [0.0, 1.0]` & snapped position closest to `query`.
pub fn closest_arc_t_on_polyline(pts: &[Vec3], query: Vec3) -> (f32, Vec3) {
    if pts.is_empty() {
        return (0.0, query);
    }
    if pts.len() == 1 {
        return (0.0, pts[0]);
    }
    let cum = arc_lengths_of(pts);
    let total = *cum.last().unwrap_or(&0.0);
    if total < 1e-7 {
        return (0.0, pts[0]);
    }
    let mut best_d2 = f32::INFINITY;
    let mut best_t = 0.0_f32;
    let mut best_p = pts[0];
    for i in 1..pts.len() {
        let a = pts[i - 1];
        let b = pts[i];
        let ab = b - a;
        let len2 = ab.length_squared();
        let alpha = if len2 > 1e-9 {
            ((query - a).dot(ab) / len2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let cp = a + ab * alpha;
        let d2 = cp.distance_squared(query);
        if d2 < best_d2 {
            best_d2 = d2;
            let s = cum[i - 1] + (cum[i] - cum[i - 1]) * alpha;
            best_t = (s / total).clamp(0.0, 1.0);
            best_p = cp;
        }
    }
    (best_t, best_p)
}

pub fn closest_point_distance_to_polyline(pts: &[Vec3], query: Vec3) -> f32 {
    closest_arc_t_on_polyline(pts, query).1.distance(query)
}

/// Slices a polyline accurately between normalized arc-length `[t0, t1]`.
pub fn slice_polyline_arc(pts: &[Vec3], t0: f32, t1: f32) -> Vec<Vec3> {
    if pts.len() < 2 || t1 <= t0 + 1e-5 {
        return Vec::new();
    }
    if t1 > 1.0 + 1e-5 {
        let end_wrap = (t1 - 1.0).clamp(0.0, 1.0);
        let mut part_a = slice_polyline_arc_open(pts, t0.clamp(0.0, 1.0), 1.0);
        let part_b = slice_polyline_arc_open(pts, 0.0, end_wrap);
        if part_a.is_empty() {
            return part_b;
        }
        for p in part_b {
            if part_a.last().is_none_or(|q| q.distance_squared(p) > 1e-10) {
                part_a.push(p);
            }
        }
        return part_a;
    }
    slice_polyline_arc_open(pts, t0, t1)
}

fn slice_polyline_arc_open(pts: &[Vec3], t0: f32, t1: f32) -> Vec<Vec3> {
    if pts.len() < 2 || t1 <= t0 + 1e-5 {
        return Vec::new();
    }
    let t0c = t0.clamp(0.0, 1.0);
    let t1c = t1.clamp(0.0, 1.0);
    let cum = arc_lengths_of(pts);
    let total = *cum.last().unwrap_or(&0.0);
    if total < 1e-7 {
        return Vec::new();
    }
    let s0 = t0c * total;
    let s1 = t1c * total;
    let mut out = Vec::new();
    out.push(sample_polyline_at_t(pts, t0c));
    for (i, &p) in pts.iter().enumerate() {
        let s = cum[i];
        if s > s0 + 1e-5 && s < s1 - 1e-5 {
            out.push(p);
        }
    }
    let end_p = sample_polyline_at_t(pts, t1c);
    if out.last().is_none_or(|p| p.distance_squared(end_p) > 1e-10) {
        out.push(end_p);
    }
    out
}

/// Computes local Taylor arc-length derivatives `r[0..=max_order]` (`C(s0), C'(s0), ..., C^(k)(s0)`)
/// along `poly` at `t` moving in `forward = +1.0` or `-1.0` direction via local weighted least-squares fit.
fn estimate_curve_jets(poly: &[Vec3], t: f32, forward_sign: f32, max_order: usize) -> Vec<Vec3> {
    let p0 = sample_polyline_at_t(poly, t);
    let total = polyline_length(poly);
    let k_fit = max_order.min(5);
    let mut jets = vec![Vec3::ZERO; max_order + 1];
    jets[0] = p0;
    if total < 1e-5 || poly.len() < 2 || max_order == 0 {
        if jets.len() > 1 {
            jets[1] = Vec3::X * forward_sign;
        }
        return jets;
    }

    let is_closed_poly = poly
        .first()
        .zip(poly.last())
        .is_some_and(|(a, b)| a.distance_squared(*b) < 1e-5);
    let dt_half = 0.08_f32.min(0.45);
    let tc = t.clamp(0.0, 1.0);
    let s0 = tc * total;
    let h_s = (total * 0.14).max(total * dt_half).max(1e-3);

    // Collect local `(u_i = s_offset, pt_i)` samples relative to `s0`, wrapping cleanly on closed loops
    let mut samples: Vec<(f32, Vec3)> = Vec::with_capacity(25);
    let (span_lo, span_hi) = if is_closed_poly {
        (-h_s, h_s)
    } else {
        ((s0 - h_s).max(0.0) - s0, (s0 + h_s).min(total) - s0)
    };
    let count = 25usize;
    for i in 0..count {
        let a = i as f32 / (count - 1) as f32;
        let s_rel = span_lo + (span_hi - span_lo) * a;
        let ti = if is_closed_poly {
            ((s0 + s_rel).rem_euclid(total) / total).clamp(0.0, 1.0)
        } else {
            ((s0 + s_rel) / total).clamp(0.0, 1.0)
        };
        let u = s_rel * forward_sign;
        samples.push((u, sample_polyline_at_t(poly, ti)));
    }

    let deg = k_fit.min(samples.len().saturating_sub(1)).max(1);
    let dim = deg + 1;
    let u_scale = h_s.max(1e-4);

    // Normal equations `A * c = rhs` per X/Y/Z axis in normalized coordinate `w = u / u_scale`
    let mut ata = vec![vec![0.0_f64; dim]; dim];
    let mut atb = vec![[0.0_f64; 3]; dim];
    for &(u, pt) in &samples {
        let w = (u / u_scale) as f64;
        let rel_p = pt - p0;
        let mut pows = vec![1.0_f64; dim * 2];
        for p in 1..pows.len() {
            pows[p] = pows[p - 1] * w;
        }
        for r in 0..dim {
            for c in 0..dim {
                ata[r][c] += pows[r + c];
            }
            atb[r][0] += pows[r] * rel_p.x as f64;
            atb[r][1] += pows[r] * rel_p.y as f64;
            atb[r][2] += pows[r] * rel_p.z as f64;
        }
    }

    // Solve `ata * coeff = atb` cleanly with Gaussian elimination + partial pivoting
    let mut coeffs = vec![[0.0_f64; 3]; dim];
    let mut aug = vec![vec![0.0_f64; dim + 3]; dim];
    for r in 0..dim {
        for c in 0..dim {
            aug[r][c] = ata[r][c];
        }
        aug[r][dim] = atb[r][0];
        aug[r][dim + 1] = atb[r][1];
        aug[r][dim + 2] = atb[r][2];
    }
    for col in 0..dim {
        let mut piv = col;
        for r in (col + 1)..dim {
            if aug[r][col].abs() > aug[piv][col].abs() {
                piv = r;
            }
        }
        aug.swap(col, piv);
        let diag = aug[col][col];
        if diag.abs() < 1e-12 {
            continue;
        }
        for c in col..(dim + 3) {
            aug[col][c] /= diag;
        }
        for r in 0..dim {
            if r != col {
                let f = aug[r][col];
                for c in col..(dim + 3) {
                    aug[r][c] -= f * aug[col][c];
                }
            }
        }
    }
    for r in 0..dim {
        coeffs[r] = [aug[r][dim], aug[r][dim + 1], aug[r][dim + 2]];
    }

    let mut fact = 1.0_f64;
    let mut scale_pow = 1.0_f64;
    for k in 1..=deg {
        fact *= k as f64;
        scale_pow *= u_scale as f64;
        let factor = fact / scale_pow;
        jets[k] = Vec3::new(
            (coeffs[k][0] * factor) as f32,
            (coeffs[k][1] * factor) as f32,
            (coeffs[k][2] * factor) as f32,
        );
    }
    if jets[1].length_squared() > 1e-8 {
        jets[1] = jets[1].normalize();
    } else {
        let dir = (poly[poly.len() - 1] - poly[0]).normalize_or_zero() * forward_sign;
        jets[1] = if dir.length_squared() > 1e-6 { dir } else { Vec3::X };
    }
    jets
}

fn build_hermite_side_ctrl(
    anchor: Vec3,
    jets: &[Vec3],
    order: usize,
    deg: usize,
    arm_len: f32,
    chord: f32,
) -> Vec<Vec3> {
    let mut ctrl = vec![anchor; order + 1];
    if order == 0 {
        return ctrl;
    }
    let alpha = (deg as f32) * arm_len;
    let mut fwd = vec![Vec3::ZERO; order + 1];
    fwd[0] = anchor;
    let mut falling_deg = 1.0_f64;
    let mut alpha_pow = 1.0_f64;
    for k in 1..=order {
        falling_deg *= (deg + 1 - k) as f64;
        alpha_pow *= alpha as f64;
        let factor = (alpha_pow / falling_deg) as f32;
        let jv = jets.get(k).copied().unwrap_or(Vec3::ZERO);
        let mut dk = jv * factor;
        let max_step = chord.max(arm_len) * 2.2;
        if dk.length() > max_step {
            dk = dk.normalize() * max_step;
        }
        fwd[k] = dk;

        let mut acc = Vec3::ZERO;
        let mut binom = 1.0_f64;
        for j in 0..=k {
            if j > 0 {
                binom = binom * (k + 1 - j) as f64 / j as f64;
            }
            acc += fwd[j] * binom as f32;
        }
        ctrl[k] = acc;
    }
    ctrl
}

/// Evaluates an exact asymmetric **`G^n` Blend Curve** of degree `D = na + nb + 1` between
/// `(poly_a, t_a)` and `(poly_b, t_b)` supporting different continuity orders (`continuity_a`, `continuity_b`)
/// and independent signed tangent lengths (`length_a`, `length_b`, negative = inverse blend).
#[allow(clippy::too_many_arguments)]
pub fn evaluate_gn_blend(
    poly_a: &[Vec3],
    t_a: f32,
    poly_b: &[Vec3],
    t_b: f32,
    continuity_a: usize,
    continuity_b: usize,
    length_a: f32,
    length_b: f32,
    flip_a: bool,
    flip_b: bool,
    normal_hint: Vec3,
    world_per_px: f32,
) -> Vec<Vec3> {
    let p_a = sample_polyline_at_t(poly_a, t_a);
    let p_b = sample_polyline_at_t(poly_b, t_b);
    let _ = normal_hint;
    let chord = p_a.distance(p_b);
    let na = continuity_a.min(6);
    let nb = continuity_b.min(6);
    if (na == 0 && nb == 0) || chord < 1e-6 {
        return vec![p_a, p_b];
    }

    let deg = na + nb + 1;
    let base_a = if t_a >= 0.5 { 1.0_f32 } else { -1.0_f32 };
    let base_b = if t_b >= 0.5 { 1.0_f32 } else { -1.0_f32 };
    let sign_a = if flip_a ^ (length_a < 0.0) { -base_a } else { base_a };
    let sign_b = if flip_b ^ (length_b < 0.0) { -base_b } else { base_b };

    let arm_a = length_a.abs().clamp(0.01, (chord * 3.5).max(25.0));
    let arm_b = length_b.abs().clamp(0.01, (chord * 3.5).max(25.0));

    let jets_a = estimate_curve_jets(poly_a, t_a, sign_a, na.max(1));
    let jets_b = estimate_curve_jets(poly_b, t_b, sign_b, nb.max(1));

    let ctrl_left = build_hermite_side_ctrl(p_a, &jets_a, na, deg, arm_a, chord);
    let ctrl_right = build_hermite_side_ctrl(p_b, &jets_b, nb, deg, arm_b, chord);

    let mut bez_ctrl = Vec::with_capacity(deg + 1);
    bez_ctrl.extend_from_slice(&ctrl_left);
    for pt in ctrl_right.into_iter().rev() {
        bez_ctrl.push(pt);
    }

    let approx_len = polyline_length(&bez_ctrl);
    let steps = adaptive_steps_for_length(approx_len, world_per_px, 24, 220);
    let mut out = Vec::with_capacity(steps + 1);
    let mut work = Vec::with_capacity(bez_ctrl.len());
    for s in 0..=steps {
        let t = s as f32 / steps as f32;
        work.clear();
        work.extend_from_slice(&bez_ctrl);
        for k in 1..work.len() {
            for i in 0..(work.len() - k) {
                work[i] = work[i].lerp(work[i + 1], t);
            }
        }
        out.push(work[0]);
    }
    out
}

fn evaluate_bezier_handles(
    all_points: &[Vec3],
    point_indices: &[usize],
    ctrl: &[Vec3],
    stored_handles: &[PointBezierHandle],
    weights: &[f32],
    closed: bool,
    world_per_px: f32,
) -> Vec<Vec3> {
    let handles = resolved_handles_for_curve(all_points, point_indices, stored_handles, closed);
    let n = ctrl.len();
    if n < 2 || handles.len() != n {
        return ctrl.to_vec();
    }
    let span_count = if closed && n >= 3 { n } else { n - 1 };
    let mut out = Vec::new();
    for s in 0..span_count {
        let i0 = s;
        let i1 = (s + 1) % n;
        let p0 = ctrl[i0];
        let p3 = ctrl[i1];
        let p1 = p0 + handles[i0].1;
        let p2 = p3 + handles[i1].0;
        let w0 = weights.get(i0).copied().unwrap_or(1.0).max(0.05);
        let w3 = weights.get(i1).copied().unwrap_or(1.0).max(0.05);
        let approx_len = (p1 - p0).length() + (p2 - p1).length() + (p3 - p2).length();
        let steps = adaptive_steps_for_length(approx_len, world_per_px, 12, 96);
        let start_k = if s == 0 { 0 } else { 1 };
        for k in start_k..=steps {
            let t = k as f32 / steps as f32;
            let mt = 1.0 - t;
            let b0 = mt * mt * mt;
            let b1 = 3.0 * mt * mt * t;
            let b2 = 3.0 * mt * t * t;
            let b3 = t * t * t;
            if (w0 - 1.0).abs() < 1e-4 && (w3 - 1.0).abs() < 1e-4 {
                out.push(p0 * b0 + p1 * b1 + p2 * b2 + p3 * b3);
            } else {
                let denom = (b0 * w0 + b1 + b2 + b3 * w3).max(1e-6);
                out.push((p0 * (b0 * w0) + p1 * b1 + p2 * b2 + p3 * (b3 * w3)) / denom);
            }
        }
    }
    out
}

/// Evaluates Control Point Rational Bezier with configurable Degree `n`:
/// - Elevates degree in homogeneous 4D space when `target_deg > span.len() - 1`
/// - Evaluates piecewise degree-`n` rational spans cleanly when `ctrl.len() > target_deg + 1`
/// - When `closed == true`, closes the curve cleanly as a continuous periodic rational loop.
fn evaluate_rational_bezier_degree(
    ctrl: &[Vec3],
    weights: &[f32],
    target_deg: usize,
    closed: bool,
    world_per_px: f32,
) -> Vec<Vec3> {
    if closed && ctrl.len() >= 3 {
        let deg = target_deg.clamp(1, 12);
        if deg == 1 {
            let mut loop_pts = ctrl.to_vec();
            loop_pts.push(ctrl[0]);
            return loop_pts;
        }
        let close_deg = deg.min(ctrl.len().saturating_sub(1).max(2));
        return evaluate_nurbs_bspline_custom(ctrl, weights, close_deg, &[], true, world_per_px);
    }

    let hom: Vec<Vec4> = ctrl
        .iter()
        .enumerate()
        .map(|(i, &p)| {
            let w = weights.get(i).copied().unwrap_or(1.0).max(0.05);
            Vec4::new(p.x * w, p.y * w, p.z * w, w)
        })
        .collect();
    if hom.len() < 2 {
        return ctrl.to_vec();
    }

    let deg = target_deg.clamp(1, 12);
    let eval_single_span = |mut span: Vec<Vec4>, world_px: f32, skip_first: bool| -> Vec<Vec3> {
        // Homogeneous degree elevation preserves the exact rational geometry while hitting requested degree `deg`.
        while span.len() - 1 < deg && span.len() <= 16 {
            let k = span.len() - 1;
            let mut next = Vec::with_capacity(k + 2);
            next.push(span[0]);
            for i in 1..=k {
                let alpha = i as f32 / (k + 1) as f32;
                next.push(span[i - 1] * alpha + span[i] * (1.0 - alpha));
            }
            next.push(span[k]);
            span = next;
        }

        let span_pts: Vec<Vec3> = span
            .iter()
            .map(|h| {
                let w = h.w.abs().max(1e-6);
                Vec3::new(h.x / w, h.y / w, h.z / w)
            })
            .collect();
        let approx_len = polyline_length(&span_pts);
        let steps = adaptive_steps_for_length(approx_len, world_px, (span.len() * 12).max(20), 220);
        let mut pts_out = Vec::with_capacity(steps + 1);
        let mut work = Vec::with_capacity(span.len());
        let start_s = if skip_first { 1 } else { 0 };
        for s in start_s..=steps {
            let t = s as f32 / steps as f32;
            work.clear();
            work.extend_from_slice(&span);
            for k in 1..work.len() {
                for i in 0..(work.len() - k) {
                    work[i] = work[i].lerp(work[i + 1], t);
                }
            }
            let h = work[0];
            let w = h.w.abs().max(1e-6);
            pts_out.push(Vec3::new(h.x / w, h.y / w, h.z / w));
        }
        pts_out
    };

    if hom.len() - 1 <= deg {
        return eval_single_span(hom, world_per_px, false);
    }

    let mut out = Vec::new();
    let mut start = 0usize;
    while start + 1 < hom.len() {
        let end = (start + deg).min(hom.len() - 1);
        let piece = eval_single_span(hom[start..=end].to_vec(), world_per_px, start > 0);
        out.extend(piece);
        start = end;
    }
    out
}

struct PreparedNurbsBasis {
    hom: Vec<Vec4>,
    degree: usize,
    knots: Vec<f32>,
    u_min: f32,
    u_max: f32,
    append_wrap_end: bool,
}

fn prepare_nurbs_basis_data(
    ctrl: &[Vec3],
    weights: &[f32],
    target_deg: usize,
    custom_knots: &[f32],
    closed: bool,
) -> Option<PreparedNurbsBasis> {
    if ctrl.len() < 2 {
        return Option::None;
    }
    let mut hom: Vec<Vec4> = ctrl
        .iter()
        .enumerate()
        .map(|(i, &p)| {
            let w = weights.get(i).copied().unwrap_or(1.0).max(0.05);
            Vec4::new(p.x * w, p.y * w, p.z * w, w)
        })
        .collect();

    let degree = target_deg.clamp(1, ctrl.len() - 1);
    let has_valid_custom = custom_knots.len() == hom.len() + degree + 1
        && is_monotonic_non_decreasing(custom_knots);
    let has_valid_closed_custom = closed
        && ctrl.len() >= 3
        && custom_knots.len() == hom.len() + degree + degree + 1
        && is_monotonic_non_decreasing(custom_knots);

    let (knots, u_min, u_max, append_wrap_end) = if closed && ctrl.len() >= 3 {
        if has_valid_closed_custom {
            for i in 0..degree {
                hom.push(hom[i]);
            }
            (
                custom_knots.to_vec(),
                custom_knots[degree],
                custom_knots[hom.len()],
                true,
            )
        } else if has_valid_custom {
            let p0 = hom[0];
            hom.push(p0);
            let k = clamped_uniform_knots(hom.len(), degree);
            let min_u = k[0];
            let max_u = *k.last().unwrap_or(&1.0);
            (k, min_u, max_u, false)
        } else {
            for i in 0..degree {
                hom.push(hom[i]);
            }
            let k = periodic_uniform_knots(hom.len(), degree);
            (k.clone(), k[degree], k[hom.len()], true)
        }
    } else if has_valid_custom {
        (
            custom_knots.to_vec(),
            custom_knots[degree],
            custom_knots[hom.len()],
            false,
        )
    } else {
        let k = clamped_uniform_knots(hom.len(), degree);
        (k.clone(), k[degree], k[hom.len()], false)
    };

    Some(PreparedNurbsBasis {
        hom,
        degree,
        knots,
        u_min,
        u_max,
        append_wrap_end,
    })
}

fn find_nurbs_knot_span(n: usize, p: usize, u: f32, knots: &[f32]) -> usize {
    if u >= knots[n + 1] {
        return n;
    }
    if u <= knots[p] {
        let mut s = p;
        while s < n && knots[s + 1] <= u {
            s += 1;
        }
        return s;
    }
    let mut low = p;
    let mut high = n + 1;
    let mut mid = (low + high) / 2;
    for _ in 0..64 {
        if u >= knots[mid] && u < knots[mid + 1] {
            return mid;
        }
        if u < knots[mid] {
            high = mid;
        } else {
            low = mid;
        }
        let next_mid = (low + high) / 2;
        if next_mid == mid {
            break;
        }
        mid = next_mid;
    }
    mid.clamp(p, n)
}

fn eval_prepared_nurbs_basis(b: &PreparedNurbsBasis, u: f32) -> (Vec3, usize, usize, [f32; 32], f32) {
    let n_ctrl = b.hom.len();
    let mut basis = [0.0_f32; 32];
    if n_ctrl == 0 {
        return (Vec3::ZERO, 0, 0, basis, 1.0);
    }
    if !b.append_wrap_end && (u - b.u_max).abs() <= 1e-5 {
        let last = b.hom[n_ctrl - 1];
        let w = last.w.abs().max(1e-6);
        basis[0] = 1.0;
        return (Vec3::new(last.x / w, last.y / w, last.z / w), 0, n_ctrl - 1, basis, last.w.max(1e-6));
    }
    let span_w = (b.u_max - b.u_min).max(1.0);
    let u_eval = if (u - b.u_max).abs() <= 1e-5 {
        b.u_max - 1e-5 * span_w
    } else {
        u.clamp(b.u_min, b.u_max)
    };

    let p = b.degree.min(30);
    let span = find_nurbs_knot_span(n_ctrl - 1, p, u_eval, &b.knots);
    let mut left = [0.0_f32; 32];
    let mut right = [0.0_f32; 32];
    basis[0] = 1.0;

    for j in 1..=p {
        left[j] = u_eval - b.knots[span + 1 - j];
        right[j] = b.knots[span + j] - u_eval;
        let mut saved = 0.0_f32;
        for r in 0..j {
            let denom = right[r + 1] + left[j - r];
            let temp = if denom.abs() > 1e-7 {
                basis[r] / denom
            } else {
                0.0
            };
            basis[r] = saved + right[r + 1] * temp;
            saved = left[j - r] * temp;
        }
        basis[j] = saved;
    }

    let mut accum = Vec4::ZERO;
    for r in 0..=p {
        let idx = span + r - p;
        if let Some(&cp) = b.hom.get(idx) {
            accum += cp * basis[r];
        }
    }
    let w = accum.w.abs().max(1e-6);
    (Vec3::new(accum.x / w, accum.y / w, accum.z / w), p, span, basis, w)
}

fn eval_prepared_nurbs_at_u(b: &PreparedNurbsBasis, u: f32) -> Vec3 {
    eval_prepared_nurbs_basis(b, u).0
}

/// Evaluates fixed 3D knot points **`(u_k, multiplicity, C(u_k))`** sitting directly ON a `Control Pt NURBS` curve.
pub fn evaluate_nurbs_knot_points(all_points: &[Vec3], seg: &CurveSegment) -> Vec<(f32, usize, Vec3)> {
    if seg.effective_kind() != CurvePrimitiveKind::BSplineNurbs {
        return Vec::new();
    }
    let ctrl: Vec<Vec3> = seg
        .point_indices
        .iter()
        .filter_map(|&i| all_points.get(i).copied())
        .collect();
    let Some(b) = prepare_nurbs_basis_data(
        &ctrl,
        &seg.weights,
        seg.effective_nurbs_degree(),
        &seg.nurbs_knots,
        seg.closed,
    ) else {
        return Vec::new();
    };
    let mut grouped: Vec<(f32, usize)> = Vec::new();
    for &u in &b.knots[b.degree..=b.hom.len()] {
        if u + 1e-5 < b.u_min || u - 1e-5 > b.u_max {
            continue;
        }
        if let Some(last) = grouped.last_mut()
            && (u - last.0).abs() <= 1e-4
        {
            last.1 += 1;
        } else {
            grouped.push((u, 1));
        }
    }
    grouped
        .into_iter()
        .map(|(u, mult)| (u, mult, eval_prepared_nurbs_at_u(&b, u)))
        .collect()
}

/// Evaluates Control Point NURBS with configurable Degree `n`, Custom/Auto Knot vector, and Weights.
fn evaluate_nurbs_bspline_custom(
    ctrl: &[Vec3],
    weights: &[f32],
    target_deg: usize,
    custom_knots: &[f32],
    closed: bool,
    world_per_px: f32,
) -> Vec<Vec3> {
    let Some(b) = prepare_nurbs_basis_data(ctrl, weights, target_deg, custom_knots, closed) else {
        return ctrl.to_vec();
    };
    let approx_len = polyline_length(ctrl);
    let steps = adaptive_steps_for_length(approx_len, world_per_px, (b.hom.len() * 16).max(32), 256);
    let mut out = Vec::with_capacity(steps + 2);
    for s in 0..=steps {
        let t = s as f32 / steps as f32;
        let u = b.u_min + (b.u_max - b.u_min) * t;
        out.push(eval_prepared_nurbs_at_u(&b, u));
    }
    if b.append_wrap_end && out.len() >= 2 {
        out.push(out[0]);
    }
    out
}

fn evaluate_center_arc(ctrl: &[Vec3], normal_hint: Vec3, world_per_px: f32) -> Vec<Vec3> {
    if ctrl.len() < 3 {
        return ctrl.to_vec();
    }
    let center = ctrl[0];
    let p_start = ctrl[1];
    let p_end_ref = ctrl[2];
    let r_vec = p_start - center;
    let r = r_vec.length();
    if r < 1e-6 {
        return ctrl.to_vec();
    }
    let u = r_vec / r;
    let d_end = p_end_ref - center;
    let cross_n = r_vec.cross(d_end).normalize_or_zero();
    let n = if normal_hint.length_squared() > 1e-6 {
        normal_hint.normalize()
    } else if cross_n.length_squared() > 1e-6 {
        cross_n
    } else {
        Vec3::Z
    };
    let mut v = n.cross(u).normalize_or_zero();
    if v.length_squared() < 1e-6 {
        v = Vec3::Y.cross(u).normalize_or_zero();
    }
    v = v.normalize();
    let x2 = d_end.dot(u);
    let y2 = d_end.dot(v);
    let mut sweep = y2.atan2(x2);
    if sweep < 0.0 {
        sweep += std::f32::consts::TAU;
    }
    let steps = adaptive_steps_for_length(r * sweep, world_per_px, 24, 224);
    (0..=steps)
        .map(|k| {
            let th = sweep * (k as f32 / steps as f32);
            center + (u * th.cos() + v * th.sin()) * r
        })
        .collect()
}

fn evaluate_circular_arc(ctrl: &[Vec3], normal_hint: Vec3, world_per_px: f32) -> Vec<Vec3> {
    if ctrl.len() < 3 {
        return ctrl.to_vec();
    }
    let len = (ctrl[1] - ctrl[0]).length() + (ctrl[2] - ctrl[1]).length();
    let steps = adaptive_steps_for_length(len * 1.3, world_per_px, 28, 224);
    let _ = normal_hint;
    sample_three_point_arc(ctrl[0], ctrl[1], ctrl[2], steps)
}

fn offset_polyline_in_plane(
    poly: &[Vec3],
    closed: bool,
    normal: Vec3,
    d: f32,
    style: OffsetCornerStyle,
) -> Vec<Vec3> {
    if poly.len() < 2 || d.abs() < 1e-5 {
        return poly.to_vec();
    }
    let n = normal.try_normalize().unwrap_or(Vec3::Z);
    let mut clean: Vec<Vec3> = Vec::with_capacity(poly.len());
    for &p in poly {
        if clean.last().is_none_or(|q| q.distance_squared(p) > 1e-8) {
            clean.push(p);
        }
    }
    if closed
        && clean.len() >= 2
        && clean[0].distance_squared(*clean.last().unwrap()) < 1e-8
    {
        clean.pop();
    }
    if clean.len() < 2 {
        return Vec::new();
    }

    let edge_count = if closed { clean.len() } else { clean.len() - 1 };
    let mut tangents = Vec::with_capacity(edge_count);
    let mut normals = Vec::with_capacity(edge_count);
    for i in 0..edge_count {
        let a = clean[i];
        let b = clean[(i + 1) % clean.len()];
        let dir = b - a;
        let flat = dir - n * dir.dot(n);
        if let Some(t) = flat.try_normalize() {
            let m = t.cross(n).try_normalize().unwrap_or(Vec3::Y);
            tangents.push(Some(t));
            normals.push(Some(m));
        } else {
            tangents.push(Option::None);
            normals.push(Option::None);
        }
    }

    let mut out = Vec::with_capacity(clean.len() * 2);

    if closed {
        for i in 0..edge_count {
            let prev_e = (i + edge_count - 1) % edge_count;
            if let (Some(t0), Some(m0), Some(t1), Some(m1)) =
                (tangents[prev_e], normals[prev_e], tangents[i], normals[i])
            {
                emit_offset_corner(&mut out, clean[i], t0, m0, t1, m1, n, d, style);
            }
        }
    } else {
        if let Some(m0) = normals.iter().flatten().next().copied() {
            out.push(clean[0] + m0 * d);
        }
        for i in 1..(clean.len() - 1) {
            if let (Some(t0), Some(m0), Some(t1), Some(m1)) =
                (tangents[i - 1], normals[i - 1], tangents[i], normals[i])
            {
                emit_offset_corner(&mut out, clean[i], t0, m0, t1, m1, n, d, style);
            }
        }
        if let Some(ml) = normals.iter().rev().flatten().next().copied() {
            out.push(*clean.last().unwrap() + ml * d);
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn emit_offset_corner(
    out: &mut Vec<Vec3>,
    v: Vec3,
    t0: Vec3,
    m0: Vec3,
    t1: Vec3,
    m1: Vec3,
    n: Vec3,
    d: f32,
    style: OffsetCornerStyle,
) {
    let turn = n.dot(t0.cross(t1));
    let outer = d * turn > 1e-4;
    if style == OffsetCornerStyle::Arc && outer {
        let p_a = v + m0 * d;
        let p_b = v + m1 * d;
        out.push(p_a);
        append_cap_arc(out, v, p_a, p_b, n, Option::None);
        out.push(p_b);
        return;
    }
    let denom = t0.cross(t1).dot(n);
    if denom.abs() < 1e-4 {
        out.push(v + ((m0 + m1).try_normalize().unwrap_or(m0)) * d);
        return;
    }
    let p_a = v + m0 * d;
    let p_b = v + m1 * d;
    let rhs = p_b - p_a;
    let s = rhs.cross(t1).dot(n) / denom;
    let inter = p_a + t0 * s;
    if inter.distance(v) <= d.abs() * 6.0 {
        out.push(inter);
    } else {
        out.push(p_a);
        out.push(p_b);
    }
}

fn append_cap_arc(
    out: &mut Vec<Vec3>,
    center: Vec3,
    start: Vec3,
    end: Vec3,
    normal: Vec3,
    prefer_dir: Option<Vec3>,
) {
    let n = normal.try_normalize().unwrap_or(Vec3::Z);
    let r0 = start - center;
    let r1 = end - center;
    let rad = r0.length();
    if rad < 1e-5 {
        return;
    }
    let u = r0 / rad;
    let v = n.cross(u).try_normalize().unwrap_or(Vec3::Y);
    let mut ang = n
        .dot(u.cross(r1.normalize_or_zero()))
        .atan2(u.dot(r1.normalize_or_zero()));
    if let Some(pref) = prefer_dir {
        let mid_a = ang * 0.5;
        let mid_pt_dir = u * mid_a.cos() + v * mid_a.sin();
        if mid_pt_dir.dot(pref) < 0.0 {
            ang = if ang >= 0.0 {
                ang - std::f32::consts::TAU
            } else {
                ang + std::f32::consts::TAU
            };
        }
    }
    let steps = ((ang.abs() / (std::f32::consts::PI / 16.0)).ceil() as usize).clamp(4, 24);
    for k in 1..steps {
        let a = ang * (k as f32 / steps as f32);
        let p = center + (u * a.cos() + v * a.sin()) * rad;
        if out.last().is_none_or(|q| q.distance_squared(p) > 1e-8) {
            out.push(p);
        }
    }
}

/// Evaluates the 3-point perpendicular-radii Circle/Ellipse `[center, p1, p2]` passing directly
/// through both `p1` (at `θ = 0`) and `p2` (at `θ = π/2`) centered at `center`.
/// Also preserves graceful fallback rendering for legacy 2-point or 4/5-point saved `.shred` conics.
fn evaluate_conic_3pt_radii(
    ctrl: &[Vec3],
    is_circle: bool,
    normal_hint: Vec3,
    lock_normal: bool,
    world_per_px: f32,
) -> Vec<Vec3> {
    if ctrl.len() == 3 {
        let center = ctrl[0];
        let p1 = ctrl[1];
        let p2 = ctrl[2];
        let u_vec = p1 - center;
        let r1 = u_vec.length();
        if r1 < 1e-6 {
            return ctrl.to_vec();
        }
        let u = u_vec / r1;
        let v_raw = p2 - center;
        let v_perp = v_raw - u * v_raw.dot(u);
        let v = v_perp.try_normalize().unwrap_or_else(|| {
            let n = if normal_hint.length_squared() > 1e-6 {
                normal_hint.normalize()
            } else {
                Vec3::Z
            };
            n.cross(u).try_normalize().unwrap_or_else(|| {
                let alt = if u.y.abs() < 0.9 { Vec3::Y } else { Vec3::X };
                alt.cross(u).normalize()
            })
        });
        let r2 = v_raw.length().max(1e-4);
        let steps = adaptive_steps_for_length(
            std::f32::consts::TAU * (r1 + r2) * 0.5,
            world_per_px,
            32,
            256,
        );
        return (0..=steps)
            .map(|k| {
                let th = std::f32::consts::TAU * (k as f32 / steps as f32);
                center + u * (r1 * th.cos()) + v * (r2 * th.sin())
            })
            .collect();
    }
    if ctrl.len() >= 4 {
        let (center, a1, a2, b1, b2) = if ctrl.len() >= 5 {
            (ctrl[0], ctrl[1], ctrl[2], ctrl[3], ctrl[4])
        } else {
            ((ctrl[0] + ctrl[1]) * 0.5, ctrl[0], ctrl[1], ctrl[2], ctrl[3])
        };
        let d1_half = (a2 - a1) * 0.5;
        let d2_half = (b2 - b1) * 0.5;
        let a = d1_half.length().max(1e-4);
        let u = d1_half / a;
        let n = if lock_normal && normal_hint.length_squared() > 1e-6 {
            normal_hint.normalize()
        } else {
            d1_half
                .cross(d2_half)
                .try_normalize()
                .unwrap_or_else(|| normal_hint.try_normalize().unwrap_or(Vec3::Z))
        };
        let v = n.cross(u).try_normalize().unwrap_or_else(|| {
            let alt = if u.y.abs() < 0.9 { Vec3::Y } else { Vec3::X };
            alt.cross(u).normalize()
        });
        let b = if is_circle { a } else { d2_half.length().max(1e-4) };
        let steps =
            adaptive_steps_for_length(std::f32::consts::TAU * (a + b) * 0.5, world_per_px, 32, 256);
        return (0..=steps)
            .map(|k| {
                let th = std::f32::consts::TAU * (k as f32 / steps as f32);
                center + u * (a * th.cos()) + v * (b * th.sin())
            })
            .collect();
    }
    if is_circle {
        evaluate_circle(ctrl, normal_hint, world_per_px)
    } else {
        evaluate_ellipse(ctrl, normal_hint, lock_normal, world_per_px)
    }
}

fn evaluate_circle(ctrl: &[Vec3], normal_hint: Vec3, world_per_px: f32) -> Vec<Vec3> {
    let n_fallback = if normal_hint.length_squared() > 1e-6 {
        normal_hint.normalize()
    } else {
        Vec3::Z
    };
    let center = ctrl[0];
    let rim = ctrl[1];
    let rad_v = rim - center;
    let r = rad_v.length();
    if r < 1e-6 {
        return ctrl.to_vec();
    }
    let u = rad_v / r;
    let v = n_fallback
        .cross(u)
        .try_normalize()
        .unwrap_or_else(|| {
            let alt = if u.y.abs() < 0.9 { Vec3::Y } else { Vec3::X };
            alt.cross(u).normalize()
        });
    let steps = adaptive_steps_for_length(std::f32::consts::TAU * r, world_per_px, 32, 256);
    (0..=steps)
        .map(|k| {
            let th = std::f32::consts::TAU * (k as f32 / steps as f32);
            center + (u * th.cos() + v * th.sin()) * r
        })
        .collect()
}

fn evaluate_ellipse(
    ctrl: &[Vec3],
    normal_hint: Vec3,
    lock_normal: bool,
    world_per_px: f32,
) -> Vec<Vec3> {
    if ctrl.len() < 3 {
        return evaluate_circle(ctrl, normal_hint, world_per_px);
    }
    let center = ctrl[0];
    let u_vec = ctrl[1] - center;
    let a = u_vec.length().max(1e-3);
    let u = u_vec / a;
    let n = if lock_normal && normal_hint.length_squared() > 1e-6 {
        normal_hint.normalize()
    } else {
        u_vec
            .cross(ctrl[2] - center)
            .normalize_or_zero()
            .try_normalize()
            .unwrap_or(normal_hint)
    };
    let v = n.cross(u).try_normalize().unwrap_or_else(|| {
        let alt = if u.y.abs() < 0.9 { Vec3::Y } else { Vec3::X };
        alt.cross(u).normalize()
    });
    let b = (ctrl[2] - center).dot(v).abs().max(1e-3);
    let steps =
        adaptive_steps_for_length(std::f32::consts::TAU * (a + b) * 0.5, world_per_px, 32, 256);
    (0..=steps)
        .map(|k| {
            let th = std::f32::consts::TAU * (k as f32 / steps as f32);
            center + u * (a * th.cos()) + v * (b * th.sin())
        })
        .collect()
}

pub fn sample_three_point_arc(p0: Vec3, p1: Vec3, p2: Vec3, steps: usize) -> Vec<Vec3> {
    let a = p1 - p0;
    let b = p2 - p0;
    let n = a.cross(b);
    let denom = 2.0 * n.length_squared();
    if denom < 1e-8 {
        return vec![p0, p1, p2];
    }
    let center = p0 + (b * a.length_squared() - a * b.length_squared()).cross(n) / denom;
    let unit_n = n.normalize();
    let r = (p0 - center).length();
    if r < 1e-6 {
        return vec![p0, p1, p2];
    }
    let u = (p0 - center) / r;
    let v = unit_n.cross(u).normalize();
    let angle = |pt: Vec3| -> f32 {
        let d = (pt - center) / r;
        let mut ang = d.dot(v).atan2(d.dot(u));
        if ang < 0.0 {
            ang += std::f32::consts::TAU;
        }
        ang
    };
    let a1 = angle(p1);
    let a2 = angle(p2);
    let sweep = if a1 <= a2 { a2 } else { a2 - std::f32::consts::TAU };
    (0..=steps)
        .map(|k| {
            let th = sweep * (k as f32 / steps as f32);
            center + (u * th.cos() + v * th.sin()) * r
        })
        .collect()
}

fn evaluate_fit_spline(ctrl: &[Vec3], closed: bool, world_per_px: f32) -> Vec<Vec3> {
    if ctrl.len() == 2 {
        return vec![ctrl[0], ctrl[1]];
    }
    let n = ctrl.len();
    let seg_count = if closed { n } else { n - 1 };
    let mut out = Vec::new();
    let get_pt = |idx: isize| -> Vec3 {
        if closed {
            ctrl[idx.rem_euclid(n as isize) as usize]
        } else if idx < 0 {
            ctrl[0] + (ctrl[0] - ctrl[1])
        } else if idx >= n as isize {
            ctrl[n - 1] + (ctrl[n - 1] - ctrl[n - 2])
        } else {
            ctrl[idx as usize]
        }
    };
    for s in 0..seg_count {
        let i = s as isize;
        let (p0, p1, p2, p3) = (get_pt(i - 1), get_pt(i), get_pt(i + 1), get_pt(i + 2));
        let dt = |a: Vec3, b: Vec3| (a - b).length().powf(0.5).max(1e-3);
        let t0 = 0.0_f32;
        let t1 = t0 + dt(p0, p1);
        let t2 = t1 + dt(p1, p2);
        let t3 = t2 + dt(p2, p3);
        let samples = adaptive_steps_for_length((p2 - p1).length() * 1.2, world_per_px, 16, 96);
        for k in (if s == 0 { 0 } else { 1 })..=samples {
            let u = t1 + (t2 - t1) * (k as f32 / samples as f32);
            let a1 = p0.lerp(p1, (u - t0) / (t1 - t0));
            let a2 = p1.lerp(p2, (u - t1) / (t2 - t1));
            let a3 = p2.lerp(p3, (u - t2) / (t3 - t2));
            let b1 = a1.lerp(a2, (u - t0) / (t2 - t0));
            let b2 = a2.lerp(a3, (u - t1) / (t3 - t1));
            out.push(b1.lerp(b2, (u - t1) / (t2 - t1)));
        }
    }
    out
}

fn evaluate_parabola(ctrl: &[Vec3], _normal_hint: Vec3, world_per_px: f32) -> Vec<Vec3> {
    let p0 = ctrl[0];
    let p_mid = ctrl[ctrl.len() / 2];
    let p2 = ctrl[ctrl.len() - 1];
    let q1 = p_mid * 2.0 - (p0 + p2) * 0.5;
    evaluate_rational_bezier_degree(&[p0, q1, p2], &[1.0, 1.0, 1.0], 2, false, world_per_px)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variable_degree_rational_bezier_and_custom_knots_nurbs_produce_exact_quarter_circle() {
        let mut s = SketchData::default();
        s.support = SketchPlaneSupport::XY;
        // Exact degree-2 Rational Bezier 90° unit circle arc: (1,0), (1,1) weight sqrt(2)/2, (0,1)
        let p0 = s.add_point(Vec3::new(1.0, 0.0, 0.0));
        let p1 = s.add_point(Vec3::new(1.0, 1.0, 0.0));
        let p2 = s.add_point(Vec3::new(0.0, 1.0, 0.0));
        s.set_point_weight(p1, std::f32::consts::FRAC_1_SQRT_2);

        let g = s.group_points(&[p0, p1, p2], Some(CurvePrimitiveKind::BezierNurbs)).unwrap();
        s.segments[0].bezier_degree = 2;
        s.segments[0].nurbs_degree = 2;
        s.segments[0].nurbs_knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];

        let eval_bez = s.evaluated_segments_with_options(Vec3::Z, 0.005, false);
        assert_eq!(eval_bez.len(), 1);
        for pt in &eval_bez[0].polyline {
            assert!(
                (pt.length() - 1.0).abs() < 1e-3,
                "rational bezier circle radius error at {pt:?}: r={}",
                pt.length()
            );
        }

        // Degree elevation (deg 2 -> deg 5) preserves exact circle radius!
        s.segments[0].bezier_degree = 5;
        let eval_elev = s.evaluated_segments_with_options(Vec3::Z, 0.005, false);
        for pt in &eval_elev[0].polyline {
            assert!((pt.length() - 1.0).abs() < 1e-3);
        }

        // Switch to Fit Spline then back to Rational Bezier -> degree=5 remembered!
        assert!(s.change_segment_kind(g, CurvePrimitiveKind::BezierHandles));
        assert!(s.change_segment_kind(g, CurvePrimitiveKind::BezierNurbs));
        assert_eq!(s.segments[0].bezier_degree, 5);

        // NURBS with custom knots also produces exact unit circle!
        assert!(s.change_segment_kind(g, CurvePrimitiveKind::BSplineNurbs));
        let eval_nurbs = s.evaluated_segments_with_options(Vec3::Z, 0.005, false);
        for pt in &eval_nurbs[0].polyline {
            assert!((pt.length() - 1.0).abs() < 1e-3);
        }
    }

    #[test]
    fn insert_open_point_into_fixed_group_replaces_tail_and_preserves_insertion_slot() {
        let mut s = SketchData::default();
        let a = s.add_point(Vec3::ZERO);
        let b = s.add_point(Vec3::X * 2.0);
        let c = s.add_point(Vec3::new(1.0, 2.0, 0.0));
        let x = s.add_point(Vec3::new(1.0, 1.0, 0.0));
        // 3-pt fixed Arc group: hovering X between A & B (slot 1) becomes [A, X, B] and evicts C!
        let gid = s.group_points(&[a, b, c], Some(CurvePrimitiveKind::ArcThreePoint)).unwrap();
        assert!(s.insert_open_point_into_segment(gid, x, Some(1)));
        assert_eq!(s.segments[0].point_indices, vec![a, x, b]);
        assert_eq!(s.open_point_indices(), vec![c]);

        // Polyline grows freely when inserting X between A & B, and a single point can be shared across 2 groups!
        let pid = s.group_points(&[c, b], Some(CurvePrimitiveKind::Polyline)).unwrap();
        assert_eq!(s.point_reference_count(b), 2);
        assert!(s.insert_open_point_into_segment(pid, a, Some(1)));
        assert_eq!(s.segments[1].point_indices, vec![c, a, b]);
        assert!(s.delete_segment(pid));
        assert_eq!(s.point_reference_count(b), 1);
    }

    #[test]
    fn asymmetric_signed_blend_reverses_direction_when_length_is_negative() {
        let edge_a = vec![Vec3::new(0.0, 0.0, 0.0), Vec3::new(2.0, 0.0, 0.0)];
        let edge_b = vec![Vec3::new(4.0, 2.0, 0.0), Vec3::new(6.0, 2.0, 0.0)];
        let pos_poly = evaluate_gn_blend(
            &edge_a,
            1.0,
            &edge_b,
            0.0,
            2,
            0,
            1.2,
            0.5,
            false,
            false,
            Vec3::Z,
            0.01,
        );
        let neg_poly = evaluate_gn_blend(
            &edge_a,
            1.0,
            &edge_b,
            0.0,
            2,
            0,
            -1.2,
            0.5,
            false,
            false,
            Vec3::Z,
            0.01,
        );
        let tan_pos = pos_poly[1] - pos_poly[0];
        let tan_neg = neg_poly[1] - neg_poly[0];
        assert!(tan_pos.x > 0.0);
        assert!(tan_neg.x < 0.0);
    }

    #[test]
    fn auto_degree_and_nurbs_knot_points_stay_exact_on_curve() {
        let mut s = SketchData::default();
        s.support = SketchPlaneSupport::XY;
        let p0 = s.add_point(Vec3::new(0.0, 0.0, 0.0));
        let p1 = s.add_point(Vec3::new(1.0, 2.0, 0.0));
        let p2 = s.add_point(Vec3::new(2.5, 2.0, 0.0));
        let p3 = s.add_point(Vec3::new(4.0, 0.0, 0.0));
        let p4 = s.add_point(Vec3::new(5.5, 1.5, 0.0));
        let g = s
            .group_points(&[p0, p1, p2, p3, p4], Some(CurvePrimitiveKind::BSplineNurbs))
            .unwrap();
        s.segments[0].nurbs_degree = 2;
        s.segments[0].auto_degree = true;
        assert_eq!(s.segments[0].effective_nurbs_degree(), 4);

        s.segments[0].auto_degree = false;
        let pts_w = s.vec3_points();
        let knot_pts = evaluate_nurbs_knot_points(&pts_w, &s.segments[0]);
        // Degree 2 on 5 pts -> uniform knots [0,0,0, 1/3, 2/3, 1,1,1] => 4 unique domain knots (0, 1/3, 2/3, 1)
        assert_eq!(knot_pts.len(), 4);
        let curve = s.evaluated_segments_with_options(Vec3::Z, 0.005, false);
        assert_eq!(curve.len(), 1);
        for (_, _, kp) in &knot_pts {
            let d = closest_point_distance_to_polyline(&curve[0].polyline, *kp);
            assert!(d < 0.02, "knot point {kp:?} should lie cleanly on NURBS curve (d={d})");
        }
        let _ = g;
    }

    #[test]
    fn closed_rational_bezier_and_knot_drag_work_cleanly() {
        let mut s = SketchData::default();
        s.support = SketchPlaneSupport::XY;
        let p0 = s.add_point(Vec3::new(0.0, 0.0, 0.0));
        let p1 = s.add_point(Vec3::new(2.0, 0.0, 0.0));
        let p2 = s.add_point(Vec3::new(2.0, 2.0, 0.0));
        let p3 = s.add_point(Vec3::new(0.0, 2.0, 0.0));
        let gid = s
            .group_points(&[p0, p1, p2, p3], Some(CurvePrimitiveKind::BezierNurbs))
            .unwrap();
        assert!(s.toggle_segment_closed(gid));
        let closed_curve = s.evaluated_segments_with_options(Vec3::Z, 0.01, false);
        assert_eq!(closed_curve.len(), 1);
        let poly = &closed_curve[0].polyline;
        assert!(poly.len() > 20);
        assert!(
            poly.first().unwrap().distance(*poly.last().unwrap()) < 1e-4,
            "Closed rational bezier start & end must meet identically"
        );

        // Switch to NURBS and drag interior knot smoothly without breaking monotonicity
        assert!(s.change_segment_kind(gid, CurvePrimitiveKind::BSplineNurbs));
        let _ = s.toggle_segment_closed(gid);
        s.segments[0].nurbs_degree = 2;
        let pts_w = s.vec3_points();
        let k0 = evaluate_nurbs_knot_points(&pts_w, &s.segments[0]);
        let old_u = k0[1].0;
        let moved_u = s.segments[0].move_nurbs_knot_at_u(old_u, 0.25).unwrap();
        assert!((moved_u - 0.25).abs() < 1e-4);
        let k1 = evaluate_nurbs_knot_points(&pts_w, &s.segments[0]);
        assert!(k1[1].2.distance(k0[1].2) > 0.05);
    }

    #[test]
    fn multipass_split_perpendicular_guideline_and_pure_blend_work_cleanly() {
        let mut s = SketchData::default();
        s.support = SketchPlaneSupport::XY;
        // Edge 1: straight line (0,0)->(4,0) and control point off-edge (2,2)
        let a0 = s.add_point(Vec3::new(0.0, 0.0, 0.0));
        let a1 = s.add_point(Vec3::new(4.0, 0.0, 0.0));
        let g_a = s.group_points(&[a0, a1], Some(CurvePrimitiveKind::Polyline)).unwrap();

        // Multi-pass Split #1: contact vertex at (1,0), then pass #2 off-edge vertex at (3, 1.5)!
        let c1 = s.add_point(Vec3::new(1.0, 0.0, 0.0));
        let off_pt = s.add_point(Vec3::new(3.0, 1.5, 0.0));
        let sp_id = s.create_split(EdgeTargetRef::Segment(g_a), &[c1], Vec3::Z).unwrap();
        let sp_id2 = s
            .create_split(EdgeTargetRef::SplitPiece { split_id: sp_id, piece_idx: 1 }, &[off_pt], Vec3::Z)
            .unwrap();
        assert_eq!(sp_id, sp_id2);
        assert_eq!(s.splits.len(), 1);
        assert_eq!(s.splits[0].marks.len(), 2);
        // Contact vertex pinned & on curve; off-edge vertex stays free at y=1.5 with perpendicular mark!
        assert!((s.points[off_pt][1] - 1.5).abs() < 1e-5);
        assert!(s.splits[0].marks.iter().any(|m| m.point_idx == off_pt && m.is_perpendicular));

        // Remove Mark from c1 leaves off_pt mark intact (2 pieces instead of 3)
        assert_eq!(s.remove_split_marks_for_points(&[c1], Vec3::Z), 1);
        assert_eq!(s.splits[0].marks.len(), 1);

        // Blend owns 2 dedicated endpoint points (`pt_a`, `pt_b`) and cleans unused ones on delete!
        let b0 = s.add_point(Vec3::new(5.0, 2.0, 0.0));
        let b1 = s.add_point(Vec3::new(8.0, 2.0, 0.0));
        let g_b = s.group_points(&[b0, b1], Some(CurvePrimitiveKind::Polyline)).unwrap();
        let pts_before_blend = s.points.len();
        let bl_id = s
            .create_blend_between_edges(
                EdgeTargetRef::SplitPiece { split_id: sp_id, piece_idx: 0 },
                EdgeTargetRef::Segment(g_b),
                2,
                Vec3::Z,
            )
            .unwrap();
        assert_eq!(s.points.len(), pts_before_blend + 2);
        let out = s.evaluated_segments_with_options(Vec3::Z, 0.01, false);
        let bl_entry = out
            .iter()
            .find(|e| e.target == HandleTarget::Blend(bl_id))
            .unwrap();
        assert_eq!(bl_entry.point_indices.len(), 2);
        assert!(s.ungroup_blend(bl_id));
        assert_eq!(s.points.len(), pts_before_blend);
        assert!(s.ungroup_split(sp_id));
    }

    #[test]
    fn group_drag_drop_x2_insert_replace_and_remove_preserve_points() {
        let mut s = SketchData::default();
        let a0 = s.add_point(Vec3::ZERO);
        let a1 = s.add_point(Vec3::X);
        let b0 = s.add_point(Vec3::Y);
        let b1 = s.add_point(Vec3::new(1.0, 1.0, 0.0));
        let ga = s.group_points(&[a0, a1], Some(CurvePrimitiveKind::Polyline)).unwrap();
        let gb = s.group_points(&[b0, b1], Some(CurvePrimitiveKind::Polyline)).unwrap();

        // Drag a0 from Group A between b0 and b1 in Group B -> keeps in A, inserts in B with x2 badge!
        assert!(s.insert_open_point_into_segment(gb, a0, Some(1)));
        assert_eq!(s.point_reference_count(a0), 2);
        assert_eq!(s.segments[0].point_indices, vec![a0, a1]);
        assert_eq!(s.segments[1].point_indices, vec![b0, a0, b1]);

        // Drag a1 ONTO b0 in Group B -> replaces/ejects b0 to Open Point and shares a1 (x2)!
        assert!(s.replace_point_in_segment(gb, 0, a1));
        assert_eq!(s.point_reference_count(a1), 2);
        assert_eq!(s.open_point_indices(), vec![b0]);
        assert_eq!(s.segments[1].point_indices, vec![a1, a0, b1]);

        // Drag shared x2 point a0 OUT of Group A -> removes from A ONLY (no duplicate Open Point since still in B)!
        assert!(s.remove_point_from_segment(ga, 0));
        assert_eq!(s.point_reference_count(a0), 1);
        assert_eq!(s.open_point_indices(), vec![b0]);
        assert_eq!(s.segments[0].point_indices, vec![a1]);
        assert_eq!(s.segments[1].point_indices, vec![a1, a0, b1]);
    }

    #[test]
    fn high_degree_nurbs_evaluates_fast_and_smoothly() {
        let mut s = SketchData::default();
        s.support = SketchPlaneSupport::XY;
        let pts: Vec<usize> = (0..18)
            .map(|i| {
                let t = i as f32 * 0.45;
                s.add_point(Vec3::new(t, (t * 0.8).sin() * 2.0, 0.0))
            })
            .collect();
        let _gid = s.group_points(&pts, Some(CurvePrimitiveKind::BSplineNurbs)).unwrap();
        s.segments[0].auto_degree = false;
        s.segments[0].nurbs_degree = 12;

        let start = std::time::Instant::now();
        let entries = s.evaluated_segments_with_options(Vec3::Z, 0.005, true);
        let elapsed = start.elapsed();

        assert_eq!(entries.len(), 1);
        assert!(entries[0].polyline.len() >= 16);
        assert!(
            elapsed.as_millis() < 50,
            "O(p^2) NURBS evaluation took {:?}, expected well under 50ms",
            elapsed
        );
    }

    #[test]
    fn constraint_solver_distance_xyz_direct_angle_reference_and_merge_vertices() {
        let mut s = SketchData::default();
        s.support = SketchPlaneSupport::XY;
        let p0 = s.add_point(Vec3::ZERO);
        let p1 = s.add_point(Vec3::new(2.0, 1.0, 0.0));
        let p2 = s.add_point(Vec3::new(0.0, 2.0, 0.0));

        // 1. Direct Distance constraint (explicitly enable direct mode for 2D plane test)
        let d_id = s.create_distance_constraint(p0, p1).unwrap();
        s.constraints[0].direct = true;
        s.constraints[0].target_direct = 5.0;
        s.solve_constraints(&[p0]);
        let dist = Vec3::from_array(s.points[p0]).distance(Vec3::from_array(s.points[p1]));
        assert!((dist - 5.0).abs() < 1e-3, "Direct distance should converge to 5.0, got {dist}");

        // 2. Reference flag ignores solving while changing target
        s.constraints[0].is_reference = true;
        s.constraints[0].target_direct = 9.0;
        s.solve_constraints(&[p0]);
        let ref_dist = Vec3::from_array(s.points[p0]).distance(Vec3::from_array(s.points[p1]));
        assert!((ref_dist - 5.0).abs() < 1e-3, "Reference constraint must NOT deform geometry");

        // 3. Separate X / Y constraints
        s.constraints[0].is_reference = false;
        s.constraints[0].direct = false;
        s.constraints[0].enable_x = true;
        s.constraints[0].enable_y = true;
        s.constraints[0].target_x = 3.5;
        s.constraints[0].target_y = -1.25;
        s.solve_constraints(&[p0]);
        assert!((s.points[p1][0] - 3.5).abs() < 1e-3);
        assert!((s.points[p1][1] + 1.25).abs() < 1e-3);

        // 4. Angle constraint around corner p0 (p1 -> p0 -> p2) = 60 deg
        let a_id = s.create_angle_constraint(p1, p0, p2).unwrap();
        let a_cn = s.constraints.iter_mut().find(|c| c.id == a_id).unwrap();
        a_cn.target_angle_deg = 60.0;
        s.constraints.retain(|c| c.id == a_id);
        let _ = d_id;
        s.solve_constraints(&[p0, p1]);
        let u = (Vec3::from_array(s.points[p1]) - Vec3::from_array(s.points[p0])).normalize();
        let v = (Vec3::from_array(s.points[p2]) - Vec3::from_array(s.points[p0])).normalize();
        let deg = u.dot(v).clamp(-1.0, 1.0).acos().to_degrees();
        assert!((deg - 60.0).abs() < 0.5, "Expected 60.0 deg angle, got {deg}");

        // 5. Merge Vertices joins endpoint back onto start vertex parametrically
        let mut s2 = SketchData::default();
        s2.support = SketchPlaneSupport::XY;
        let q0 = s2.add_point(Vec3::ZERO);
        let q1 = s2.add_point(Vec3::new(2.0, 0.0, 0.0));
        let q2 = s2.add_point(Vec3::new(2.0, 2.0, 0.0));
        let q3 = s2.add_point(Vec3::new(0.05, 0.05, 0.0));
        let gid = s2.group_points(&[q0, q1, q2, q3], Some(CurvePrimitiveKind::Polyline)).unwrap();
        assert!(s2.merge_vertices(q0, q3));
        assert_eq!(s2.points.len(), 3);
        let seg = s2.segments.iter().find(|sg| sg.id == gid).unwrap();
        assert_eq!(seg.point_indices, vec![0, 1, 2, 0]);
    }

    #[test]
    fn nurbs_knot_pull_moves_curve_point_like_fit_point_and_dependent_sync_works() {
        let mut s = SketchData::default();
        s.support = SketchPlaneSupport::XY;
        let p0 = s.add_point(Vec3::new(0.0, 0.0, 0.0));
        let p1 = s.add_point(Vec3::new(1.0, 2.0, 0.0));
        let p2 = s.add_point(Vec3::new(3.0, 2.0, 0.0));
        let p3 = s.add_point(Vec3::new(4.0, 0.0, 0.0));
        let p4 = s.add_point(Vec3::new(5.0, 1.0, 0.0));
        let gid = s.group_points(&[p0, p1, p2, p3, p4], Some(CurvePrimitiveKind::BSplineNurbs)).unwrap();
        s.segments[0].auto_degree = false;
        s.segments[0].nurbs_degree = 2;
        let pts_w = s.vec3_points();
        let knots = evaluate_nurbs_knot_points(&pts_w, &s.segments[0]);
        let (u_mid, _, c_old) = knots[1];
        let target = c_old + Vec3::new(0.0, 1.25, 0.0);
        let pulled = s.pull_nurbs_knot_like_fit_point(gid, u_mid, target).unwrap();
        assert!(pulled.distance(target) < 1e-4);
        let knots_after = evaluate_nurbs_knot_points(&s.vec3_points(), &s.segments[0]);
        assert!(knots_after[1].2.distance(target) < 1e-3);

        // Dependent Sketch follows moved custom Datum Plane frame; Independent stays put
        s.support = SketchPlaneSupport::CustomPlane {
            plane_name: "Datum Plane".into(),
            origin: [0.0, 0.0, 0.0],
            u_axis: [1.0, 0.0, 0.0],
            v_axis: [0.0, 1.0, 0.0],
            normal: [0.0, 0.0, 1.0],
            plane_uid: Some(42),
            dependent: true,
        };
        let p0_before = Vec3::from_array(s.points[0]);
        assert!(s.sync_to_plane_frame(
            "Datum Plane".into(),
            42,
            Vec3::new(0.0, 0.0, 5.0),
            Vec3::X,
            Vec3::Y,
            Vec3::Z,
        ));
        assert!((Vec3::from_array(s.points[0]) - (p0_before + Vec3::Z * 5.0)).length() < 1e-4);
    }

    #[test]
    fn origin_anchors_local_plane_axes_angle_360_invert_dedup_symmetry_and_subgraph_copy_paste() {
        // 1. Angle 0..360 principle normalization + 360 -> 0 + 670 -> 310
        assert!((normalize_angle_360(360.0) - 0.0).abs() < 1e-4);
        assert!((normalize_angle_360(670.0) - 310.0).abs() < 1e-4);
        assert!((normalize_angle_360(-30.0) - 330.0).abs() < 1e-4);

        // 2. Local X/Y default on tilted CustomPlane + WorldOrigin & PlaneOrigin anchors + dedup
        let plane_o = Vec3::new(1.0, 2.0, 3.0);
        let plane_u = Vec3::X;
        let plane_v = Vec3::new(0.0, 0.0, 1.0); // vertical XZ plane
        let plane_n = Vec3::new(0.0, -1.0, 0.0);
        let mut s = SketchData {
            support: SketchPlaneSupport::CustomPlane {
                plane_name: "P1".into(),
                origin: plane_o.to_array(),
                u_axis: plane_u.to_array(),
                v_axis: plane_v.to_array(),
                normal: plane_n.to_array(),
                plane_uid: Some(7),
                dependent: true,
            },
            ..Default::default()
        };
        let p0 = s.add_point(plane_o + plane_u * 2.0 + plane_v * 1.0);
        let d_id = s
            .create_distance_constraint(ConstraintAnchor::PlaneOrigin, p0)
            .unwrap();
        let d_cn = s.constraints.iter().find(|c| c.id == d_id).unwrap();
        assert!(!d_cn.direct, "In-plane distance should default to local X/Y, not radii");
        assert!((d_cn.target_x - 2.0).abs() < 1e-3);
        assert!((d_cn.target_y - 1.0).abs() < 1e-3);
        // Prevent duplicate dimension on exact same anchors
        assert!(s.create_distance_constraint(p0, ConstraintAnchor::PlaneOrigin).is_none());

        // Change local X/Y relative to PlaneOrigin -> point p0 moves cleanly along plane axes!
        let d_mut = s.constraints.iter_mut().find(|c| c.id == d_id).unwrap();
        d_mut.target_x = 5.0;
        d_mut.target_y = 4.0;
        s.solve_constraints(&[]);
        assert!(Vec3::from_array(s.points[p0]).distance(plane_o + plane_u * 5.0 + plane_v * 4.0) < 1e-3);

        // 3. Symmetry via linked Distance driver + 90 deg perp & 180 deg collinear + Conjugate Invert
        let mut s3 = SketchData {
            support: SketchPlaneSupport::XY,
            ..Default::default()
        };
        let a0 = s3.add_point(Vec3::new(0.0, 0.0, 0.0));
        let a1 = s3.add_point(Vec3::new(3.0, 0.0, 0.0));
        let a2 = s3.add_point(Vec3::new(7.0, 2.0, 0.0));
        let d1 = s3.create_distance_constraint(a0, a1).unwrap();
        let d2 = s3.create_distance_constraint(a1, a2).unwrap();
        let ang = s3.create_angle_constraint(a0, a1, a2).unwrap();
        // Prevent duplicate angle constraint
        assert!(s3.create_angle_constraint(a2, a1, a0).is_none());

        s3.link_constraint_channel(d2, ConstraintChannel::Direct, d1).unwrap();
        if let Some(c2) = s3.constraints.iter_mut().find(|c| c.id == d2) {
            c2.direct = true;
        }
        if let Some(c1) = s3.constraints.iter_mut().find(|c| c.id == d1) {
            c1.direct = true;
            c1.target_direct = 3.0;
        }
        if let Some(ac) = s3.constraints.iter_mut().find(|c| c.id == ang) {
            ac.target_angle_deg = 180.0;
        }
        s3.solve_constraints(&[a0, a1]);
        assert!(Vec3::from_array(s3.points[a2]).distance(Vec3::new(6.0, 0.0, 0.0)) < 0.05);

        // Conjugate invert flips 60 -> 300 in opposite sweep direction cleanly
        let mut s_ang = SketchData {
            support: SketchPlaneSupport::XY,
            ..Default::default()
        };
        let o0 = s_ang.add_point(Vec3::new(1.0, 0.0, 0.0));
        let o1 = s_ang.add_point(Vec3::new(0.5, 0.8660254, 0.0));
        let a_orig = s_ang
            .create_angle_constraint(o0, ConstraintAnchor::WorldOrigin, o1)
            .unwrap();
        assert!((s_ang.constraints[0].target_angle_deg - 60.0).abs() < 0.5);
        assert!(s_ang.invert_angle_constraint(a_orig));
        assert!(s_ang.constraints[0].inverted);
        assert!((s_ang.constraints[0].target_angle_deg - 300.0).abs() < 0.5);

        // 4. Cross-sketch Blend evaluates cleanly + Subgraph Ctrl+C/Ctrl+V exact coords & Plane <-> 3D!
        let ext = ExternalEdgeRef {
            sketch_uid: 101,
            sketch_name: "Sketch1".into(),
            target: Some(EdgeTargetRef::Segment(1)),
            cached_polyline: vec![[0.0, 0.0, 0.0], [2.0, 0.0, 0.0]],
        };
        let ext2 = ExternalEdgeRef {
            sketch_uid: 102,
            sketch_name: "Sketch2".into(),
            target: Some(EdgeTargetRef::Segment(2)),
            cached_polyline: vec![[5.0, 2.0, 0.0], [7.0, 2.0, 0.0]],
        };
        let cb = s3
            .create_cross_blend(None, Some(ext), 1.0, None, Some(ext2), 0.0, 2, Vec3::Z)
            .unwrap();
        let eval_cb = s3.evaluated_segments_with_options(Vec3::Z, 0.01, false);
        assert!(eval_cb.iter().any(|e| e.target == HandleTarget::Blend(cb)));

        // Copy dependent planar sketch subgraph -> paste into 3D sketch preserves exact coords & no plane stick
        let clip = s.extract_selection_subgraph(&[p0]).unwrap();
        let mut dst_3d = SketchData::default();
        let pasted = dst_3d.paste_subgraph(&clip);
        assert_eq!(pasted.len(), 1);
        assert_eq!(dst_3d.support, SketchPlaneSupport::None3D);
        assert!(Vec3::from_array(dst_3d.points[0]).distance(Vec3::from_array(s.points[p0])) < 1e-4);

        // Paste 3D free point into XY plane -> projects cleanly onto Z=0 plane!
        let mut src_3d = SketchData::default();
        let fp = src_3d.add_point(Vec3::new(4.0, 5.0, 9.0));
        let clip_3d = src_3d.extract_selection_subgraph(&[fp]).unwrap();
        let mut dst_xy = SketchData {
            support: SketchPlaneSupport::XY,
            ..Default::default()
        };
        dst_xy.paste_subgraph(&clip_3d);
        assert!(Vec3::from_array(dst_xy.points[0]).distance(Vec3::new(4.0, 5.0, 0.0)) < 1e-4);
    }

    #[test]
    fn fixed_lock_coincident_zero_dist_and_blend_only_non_empty_work() {
        // 1. Empty sketch vs cross-sketch-blend-only sketch is_empty() check
        let mut blend_only = SketchData::default();
        assert!(blend_only.is_empty());
        let ext_a = ExternalEdgeRef {
            sketch_uid: 1,
            sketch_name: "A".into(),
            target: Some(EdgeTargetRef::Segment(1)),
            cached_polyline: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0]],
        };
        let ext_b = ExternalEdgeRef {
            sketch_uid: 2,
            sketch_name: "B".into(),
            target: Some(EdgeTargetRef::Segment(2)),
            cached_polyline: vec![[3.0, 0.0, 0.0], [4.0, 0.0, 0.0]],
        };
        assert!(
            blend_only
                .create_cross_blend(None, Some(ext_a), 1.0, None, Some(ext_b), 0.0, 1, Vec3::Z)
                .is_some()
        );
        assert_eq!(blend_only.points.len(), 2);
        assert_eq!(blend_only.blends[0].pt_a, Some(0));
        assert_eq!(blend_only.blends[0].pt_b, Some(1));
        assert!(Vec3::from_array(blend_only.points[0]).distance(Vec3::new(1.0, 0.0, 0.0)) < 1e-4);
        assert!(Vec3::from_array(blend_only.points[1]).distance(Vec3::new(3.0, 0.0, 0.0)) < 1e-4);
        assert!(
            !blend_only.is_empty(),
            "Cross-sketch blend-only sketch must NOT be considered empty on Confirm"
        );
        assert!(blend_only.ungroup_blend(blend_only.blends[0].id));
        assert!(blend_only.is_empty());

        // 2. Fixed position-lock resists Distance pulls & dedups cleanly
        let mut sk = SketchData {
            support: SketchPlaneSupport::XY,
            ..Default::default()
        };
        let p0 = sk.add_point(Vec3::new(2.0, 3.0, 0.0));
        let p1 = sk.add_point(Vec3::new(5.0, 3.0, 0.0));
        let lock_id = sk.create_fixed_constraint(p0).unwrap();
        assert!(sk.create_fixed_constraint(p0).is_none());
        let did = sk.create_distance_constraint(p0, p1).unwrap();
        if let Some(dcn) = sk.constraints.iter_mut().find(|c| c.id == did) {
            dcn.direct = true;
            dcn.target_direct = 10.0;
        }
        sk.solve_constraints(&[]);
        assert!(Vec3::from_array(sk.points[p0]).distance(Vec3::new(2.0, 3.0, 0.0)) < 1e-4);
        assert!(Vec3::from_array(sk.points[p1]).distance(Vec3::new(12.0, 3.0, 0.0)) < 1e-2);

        // Edit Fixed target coordinate -> moves p0 cleanly
        if let Some(lcn) = sk.constraints.iter_mut().find(|c| c.id == lock_id) {
            lcn.fixed_pos = [4.0, 1.0, 0.0];
        }
        sk.solve_constraints(&[]);
        assert!(Vec3::from_array(sk.points[p0]).distance(Vec3::new(4.0, 1.0, 0.0)) < 1e-4);

        // 3. Direct distance == 0.0 acts as exact parametric coincident snap
        let mut sc = SketchData {
            support: SketchPlaneSupport::XY,
            ..Default::default()
        };
        let q = sc.add_point(Vec3::new(3.5, -2.0, 0.0));
        let d0 = sc
            .create_distance_constraint(ConstraintAnchor::WorldOrigin, q)
            .unwrap();
        if let Some(cn) = sc.constraints.iter_mut().find(|c| c.id == d0) {
            cn.direct = true;
            cn.target_direct = 0.0;
        }
        sc.solve_constraints(&[]);
        assert!(Vec3::from_array(sc.points[q]).length() < 1e-5);
    }

    #[test]
    fn anchored_circle_ellipse_never_billboard_and_polygon_creates_closed_polyline() {
        // 1. 3D sketch circle captured with XY normal (+Z) never billboards toward camera hint
        let mut s = SketchData::default(); // None3D
        let (_, _, _) = s
            .create_circle_segment(Vec3::ZERO, Vec3::new(3.0, 0.0, 0.0), Vec3::Z)
            .expect("circle created");
        let eval_top = s.evaluated_segments_with_options(Vec3::Z, 0.01, false);
        let eval_oblique = s.evaluated_segments_with_options(Vec3::new(1.0, 1.0, 0.5).normalize(), 0.01, false);
        assert_eq!(eval_top[0].polyline.len(), eval_oblique[0].polyline.len());
        for pt in &eval_oblique[0].polyline {
            assert!(pt.z.abs() < 1e-4, "Circle must stay anchored in XY, got z={}", pt.z);
            assert!((pt.length() - 3.0).abs() < 1e-3);
        }

        // 2. 3D Ellipse anchors Minor perpendicular to Major around Center and resists camera tilt
        let mut se = SketchData::default();
        let (eid, c, maj, min_pt) = se
            .create_ellipse_segment(
                Vec3::ZERO,
                Vec3::new(4.0, 0.0, 0.0),
                Vec3::new(1.0, 2.0, 0.0), // off-perpendicular raw click -> projected perpendicular to +X!
                Vec3::Z,
                WorkplaneKind::XY,
            )
            .expect("ellipse created");
        assert!(se.points[min_pt][0].abs() < 1e-4);
        assert!((se.points[min_pt][1] - 2.0).abs() < 1e-4);
        assert!(se.constraints.iter().any(|cn| cn.kind == SketchConstraintKind::Angle && cn.pt_b == ConstraintAnchor::Point(c)));
        let _ = (eid, maj);
        let eval_el = se.evaluated_segments_with_options(Vec3::new(0.4, 0.8, 0.4).normalize(), 0.01, false);
        for pt in &eval_el[0].polyline {
            assert!(pt.z.abs() < 1e-4, "Ellipse must stay anchored on creation plane");
        }

        // 3. Regular Hexagon (N=6) creates 6 real closed Polyline points
        let mut sp = SketchData::default();
        let (pid, p_idxs) = sp
            .create_regular_polygon(Vec3::ZERO, Vec3::new(2.0, 0.0, 0.0), 6, Vec3::Z)
            .expect("hexagon created");
        assert_eq!(p_idxs.len(), 6);
        let seg = sp.segments.iter().find(|sg| sg.id == pid).unwrap();
        assert_eq!(seg.kind, CurvePrimitiveKind::Polyline);
        assert!(seg.closed);
        for i in 0..6 {
            let a = Vec3::from_array(sp.points[p_idxs[i]]);
            let b = Vec3::from_array(sp.points[p_idxs[(i + 1) % 6]]);
            assert!((a.distance(b) - 2.0).abs() < 1e-4);
        }
    }

    #[test]
    fn radius_pair_circle_ellipse_merge_theta_phi_closed_split_mirror_and_offset() {
        // 1. 3-point perpendicular-radii Circle & Ellipse + M (Merge) preserves conic kind!
        let mut s = SketchData::default();
        let (cid, [cc, p1, p2]) = s
            .create_radius_pair_circle_ellipse(
                Vec3::ZERO,
                Vec3::new(3.0, 0.0, 0.0),
                Vec3::new(0.0, 3.0, 0.0),
                Vec3::Z,
            )
            .expect("3-point circle");
        assert_eq!(s.is_diameter_pair(ConstraintAnchor::Point(cc), ConstraintAnchor::Point(p1)), Some(false));
        assert_eq!(s.is_diameter_pair(ConstraintAnchor::Point(cc), ConstraintAnchor::Point(p2)), Some(false));
        assert!(Vec3::from_array(s.points[p2]).distance(Vec3::new(0.0, 3.0, 0.0)) < 1e-4);

        let p_ext = s.add_point(Vec3::new(6.0, 0.0, 0.0));
        assert!(s.merge_vertices(p_ext, p1));
        let seg_after = s.segments.iter().find(|sg| sg.id == cid).unwrap();
        assert_eq!(seg_after.kind, CurvePrimitiveKind::Circle, "Merge must preserve Circle kind");
        assert_eq!(seg_after.point_indices.len(), 3);

        // 2. Theta + Phi separate 3-point Angles on same corner & distinct projection planes
        let mut sa = SketchData::default();
        let pa = sa.add_point(Vec3::new(2.0, 0.0, 0.0));
        let pb = sa.add_point(Vec3::ZERO);
        let pc = sa.add_point(Vec3::new(1.0, 2.0, 3.0));
        let (_, cr1) = sa.get_or_create_angle_constraint_on(pa, pb, pc, WorkplaneKind::XY).unwrap();
        let (_, cr2) = sa.get_or_create_angle_constraint_on(pa, pb, pc, WorkplaneKind::XZ).unwrap();
        let (_, cr_dup) = sa.get_or_create_angle_constraint_on(pa, pb, pc, WorkplaneKind::XY).unwrap();
        assert!(cr1 && cr2, "Should allow separate Theta (XY) and Phi (XZ) on same 3 vertices");
        assert!(!cr_dup, "Duplicate angle on identical plane must still dedup");

        // 3. Closed Circle split at 2 perimeter points -> 2 continuous pieces + Blend off split piece
        let mut sc = SketchData::default();
        let (circ_id, [_, cp1, cp2]) = sc
            .create_radius_pair_circle_ellipse(
                Vec3::ZERO,
                Vec3::new(2.0, 0.0, 0.0),
                Vec3::new(0.0, 2.0, 0.0),
                Vec3::Z,
            )
            .unwrap();
        let sp_id = sc.create_split(EdgeTargetRef::Segment(circ_id), &[cp1, cp2], Vec3::Z).unwrap();
        let sp = sc.splits.iter().find(|x| x.id == sp_id).unwrap();
        assert_eq!(sc.split_piece_count(sp), 2);
        let evals = sc.evaluated_segments_with_options(Vec3::Z, 0.02, false);
        assert_eq!(evals.len(), 2, "2 perimeter marks on closed circle -> exactly 2 arc pieces");
        assert!(sc.find_two_edges_for_points(cp1, cp2, Vec3::Z, 0.25).is_some());

        // 4. Regular square constraints + Offset Arc/Sharp + Thickness + Mirror Sketch
        let mut reg = SketchData { support: SketchPlaneSupport::XY, ..Default::default() };
        let (sq_id, _) = reg
            .create_regular_polygon_with_options(
                Vec3::ZERO,
                Vec3::new(2.0, 0.0, 0.0),
                4,
                Vec3::Z,
                true,
                WorkplaneKind::XY,
            )
            .unwrap();
        let dist_cns = reg.constraints.iter().filter(|c| c.kind == SketchConstraintKind::Distance).count();
        let ang_cns = reg.constraints.iter().filter(|c| c.kind == SketchConstraintKind::Angle).count();
        assert_eq!(dist_cns, 3);
        assert_eq!(ang_cns, 2);

        let arc_off = reg.offset_curve_targets(&[EdgeTargetRef::Segment(sq_id)], 1.0, OffsetCornerStyle::Arc, false, Vec3::Z);
        let sharp_off = reg.offset_curve_targets(&[EdgeTargetRef::Segment(sq_id)], 1.0, OffsetCornerStyle::Sharp, false, Vec3::Z);
        assert_eq!(arc_off.len(), 1);
        assert_eq!(sharp_off.len(), 1);
        let arc_pts = reg.segments.iter().find(|s| s.id == arc_off[0]).unwrap().point_indices.len();
        let sharp_pts = reg.segments.iter().find(|s| s.id == sharp_off[0]).unwrap().point_indices.len();
        assert!(arc_pts > sharp_pts, "Arc offset corners generate smooth fillet vertices vs sharp miters");

        let mir = reg.mirrored_clone(&MirrorPlaneSpec::YZ, 7, true);
        assert!(mir.mirror_source.as_ref().is_some_and(|m| m.dependent && m.source_uid == 7));
        assert!((mir.points[0][0] + reg.points[0][0]).abs() < 1e-4);

        // 5. X/Y/Z workplane colors match exact viewport axis palette
        assert_eq!(WorkplaneKind::YZ.color_rgb(), [0.84, 0.20, 0.22]);
        assert_eq!(WorkplaneKind::XZ.color_rgb(), [0.12, 0.68, 0.34]);
        assert_eq!(WorkplaneKind::XY.color_rgb(), [0.14, 0.48, 0.90]);
    }
}
