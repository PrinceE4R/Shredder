use std::collections::{BTreeMap, BTreeSet, HashMap};

use bevy::{
    mesh::{Indices, PrimitiveTopology},
    prelude::*,
};
use serde::{Deserialize, Serialize};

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
            Self::Line | Self::Circle => Some(2),
            Self::ArcThreePoint | Self::CenterArc => Some(3),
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

    /// Normalizes legacy kinds onto the 5 clean CAD Curve Group types.
    pub fn normalized_for_group(self, _point_count: usize) -> Self {
        match self {
            Self::Line | Self::Polyline => Self::Polyline,
            Self::FitPointSpline => Self::BezierHandles,
            Self::ArcThreePoint | Self::CenterArc | Self::ArcTwoAndMidPoint | Self::Parabola => {
                Self::BezierNurbs
            }
            Self::Circle | Self::Ellipse => Self::BSplineNurbs,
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
    /// - 2+pts: `None`, `Polyline`, `Rational Bezier`, `Control Pt NURBS`, `Fit Point Spline`
    pub fn is_valid_for_count(self, point_count: usize) -> bool {
        match self {
            Self::None | Self::Polyline => point_count >= 1,
            Self::BezierNurbs | Self::BSplineNurbs | Self::BezierHandles => point_count >= 2,
            Self::Line | Self::Circle => point_count == 2,
            Self::ArcThreePoint | Self::CenterArc => point_count == 3,
            Self::FitPointSpline | Self::ArcTwoAndMidPoint | Self::Parabola | Self::Ellipse => {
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

/// **Blend Curve** (`G^n` continuous bridge curve holding pure curve references + `0..1` endpoint parameters).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SketchBlend {
    pub id: u64,
    pub edge_a: Option<EdgeTargetRef>,
    pub edge_b: Option<EdgeTargetRef>,
    /// Normalized position `0.0..=1.0` (`0%..100%`) along `edge_a` (Endpoint 1 -> Endpoint 2).
    #[serde(alias = "param_a")]
    pub t_a: f32,
    /// Normalized position `0.0..=1.0` (`0%..100%`) along `edge_b` (Endpoint 1 -> Endpoint 2).
    #[serde(alias = "param_b")]
    pub t_b: f32,
    /// Legacy compatibility fields kept only for loading older `.shred` saves (`Option` ignored on new blends).
    #[serde(default)]
    pub pt_a: Option<usize>,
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

/// Top-level Sketch data: planar support, vertex pool, pinned edge constraints,
/// Curve Groups (Level 1), and Group-of-Groups operators (`Chain`, `Split`, `Trim`, `Blend`).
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
    pub next_segment_id: u64,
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
        let id = self
            .next_segment_id
            .max(max_seg)
            .max(max_ch)
            .max(max_sp)
            .max(max_tr)
            .max(max_bl);
        self.next_segment_id = id + 1;
        id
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

    fn evaluate_target_raw_polyline_cached(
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

    pub fn split_intervals_for(&self, sp: &SketchSplit, host_poly: &[Vec3]) -> Vec<(f32, f32)> {
        let mut ts: Vec<f32> = sp
            .effective_marks(&self.point_pins, &self.points, host_poly)
            .into_iter()
            .map(|m| m.t.clamp(0.002, 0.998))
            .collect();
        ts.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        ts.dedup_by(|a, b| (*a - *b).abs() < 1e-4);
        let mut out = Vec::with_capacity(ts.len() + 1);
        let mut prev = 0.0_f32;
        for t in ts {
            out.push((prev, t));
            prev = t;
        }
        out.push((prev, 1.0));
        out
    }

    fn remap_hidden_pieces(
        old_ts: &[f32],
        old_hidden: &BTreeSet<usize>,
        new_ts: &[f32],
    ) -> BTreeSet<usize> {
        if old_hidden.is_empty() {
            return BTreeSet::new();
        }
        let intervals_from_ts = |ts: &[f32]| -> Vec<(f32, f32)> {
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
            if let Some(old_idx) = old_ivs
                .iter()
                .position(|&(oa, ob)| mid >= oa - 1e-5 && mid <= ob + 1e-5)
                && old_hidden.contains(&old_idx)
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

            let mut updated_marks = cur_marks;
            for m in &mut updated_marks {
                if !m.is_perpendicular {
                    if let Some(pin) = self.point_pins.get(&m.point_idx) {
                        m.t = pin.t.clamp(0.005, 0.995);
                    }
                } else if !m.manual_t && let Some(&arr) = self.points.get(m.point_idx) {
                    let (raw_t, _) = closest_arc_t_on_polyline(&poly, Vec3::from_array(arr));
                    m.t = raw_t.clamp(0.005, 0.995);
                }
            }
            updated_marks.sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap_or(std::cmp::Ordering::Equal));
            let new_ts: Vec<f32> = updated_marks.iter().map(|m| m.t).collect();
            self.splits[s_i].hidden_pieces =
                Self::remap_hidden_pieces(&old_ts, &old_hidden, &new_ts);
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
        let poly = self.evaluate_target_raw_polyline(host, fallback_normal, 0.006);
        if poly.len() < 2 {
            return false;
        }
        let cur_marks = self.splits[sp_pos].effective_marks(&self.point_pins, &self.points, &poly);
        let old_ts: Vec<f32> = cur_marks.iter().map(|m| m.t).collect();
        let old_hidden = self.splits[sp_pos].hidden_pieces.clone();

        let (raw_t, snapped_pos) = closest_arc_t_on_polyline(&poly, world_cursor);
        let tc = raw_t.clamp(0.005, 0.995);
        let mut next_marks = cur_marks;
        let Some(mark) = next_marks.iter_mut().find(|m| m.point_idx == mark_pt_idx) else {
            return false;
        };
        mark.t = tc;
        mark.manual_t = true;
        if !mark.is_perpendicular {
            if let Some(pin) = self.point_pins.get_mut(&mark_pt_idx) {
                pin.t = tc;
            }
            if let Some(slot) = self.points.get_mut(mark_pt_idx) {
                *slot = self.support.project_point(snapped_pos).to_array();
            }
        }
        next_marks.sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap_or(std::cmp::Ordering::Equal));
        let new_ts: Vec<f32> = next_marks.iter().map(|m| m.t).collect();
        self.splits[sp_pos].hidden_pieces =
            Self::remap_hidden_pieces(&old_ts, &old_hidden, &new_ts);
        self.splits[sp_pos].split_points = next_marks.iter().map(|m| m.point_idx).collect();
        self.splits[sp_pos].marks = next_marks;
        true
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
        used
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
            let tc = raw_t.clamp(0.005, 0.995);
            let is_ctrl = self.target_uses_point(canonical, pi);
            let dist = pos.distance(closest_pt);
            let is_perpendicular = is_ctrl || dist > 0.08;

            if !is_perpendicular {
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
        let next_hidden = Self::remap_hidden_pieces(&old_ts, &old_hidden, &new_ts);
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
                let new_ts: Vec<f32> = kept_marks.iter().map(|m| m.t).collect();
                self.splits[idx].hidden_pieces =
                    Self::remap_hidden_pieces(&old_ts, &old_hidden, &new_ts);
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
        let id = self.alloc_id();
        self.blends.push(SketchBlend {
            id,
            edge_a: Some(edge_a),
            edge_b: Some(edge_b),
            t_a: ta,
            t_b: tb,
            pt_a: Option::None,
            pt_b: Option::None,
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

    /// Creates a **Unified Blend** directly from two selected curves by picking the closest endpoints (`0.0` or `1.0`).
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
        let cands_a = [(0.0_f32, poly_a[0]), (1.0_f32, *poly_a.last().unwrap())];
        let cands_b = [(0.0_f32, poly_b[0]), (1.0_f32, *poly_b.last().unwrap())];
        let mut best = (f32::INFINITY, 1.0_f32, 0.0_f32);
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
        let find_one = |pi: usize, exclude: Option<EdgeTargetRef>| -> Option<EdgeTargetRef> {
            if let Some(pin) = self.point_pins.get(&pi)
                && exclude != Some(pin.target)
            {
                return Some(pin.target);
            }
            let wp = Vec3::from_array(*self.points.get(pi)?);
            let mut best: Option<(f32, EdgeTargetRef)> = Option::None;
            for tgt in self.addressable_edges() {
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
            let count = sp.split_points.len() + 1;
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

    /// Deletes ONLY the Blend object without touching points or source Point Groups.
    pub fn ungroup_blend(&mut self, blend_id: u64) -> bool {
        let before = self.blends.len();
        self.blends.retain(|b| b.id != blend_id);
        self.blends.len() != before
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
        self.segments.push(CurveSegment {
            id,
            kind,
            point_indices: clean,
            closed: eff_closed,
            weights,
            handles,
            expanded: true,
            ..Default::default()
        });
        true
    }

    pub fn change_segment_kind(&mut self, seg_id: u64, new_kind: CurvePrimitiveKind) -> bool {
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
                if next_idx.len() == 1 && !matches!(seg.kind, CurvePrimitiveKind::Polyline | CurvePrimitiveKind::None) {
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
        let valid_splits: BTreeSet<u64> = self.splits.iter().map(|s| s.id).collect();
        self.blends.retain(|bl| {
            let ok = |edge: Option<EdgeTargetRef>| match edge {
                Some(EdgeTargetRef::Segment(id)) => valid_segs.contains(&id),
                Some(EdgeTargetRef::SplitPiece { split_id, .. }) => {
                    valid_splits.contains(&split_id)
                }
                _ => false,
            };
            ok(bl.edge_a) && ok(bl.edge_b)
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

        // 4. Blends (G^n continuous bridge curves holding pure curve references + t_a/t_b)
        for bl in &self.blends {
            if !include_construction && bl.is_construction {
                continue;
            }
            let (Some(ea), Some(eb)) = (bl.edge_a, bl.edge_b) else {
                continue;
            };
            let poly_a = self.evaluate_target_raw_polyline_cached(
                ea,
                &pts,
                plane_normal,
                world_per_px,
                &mut raw_cache,
                0,
            );
            let poly_b = self.evaluate_target_raw_polyline_cached(
                eb,
                &pts,
                plane_normal,
                world_per_px,
                &mut raw_cache,
                0,
            );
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
                base_entries.push((
                    Option::None,
                    EvaluatedCurveEntry {
                        target: HandleTarget::Blend(bl.id),
                        kind: CurvePrimitiveKind::BezierNurbs,
                        is_construction: bl.is_construction,
                        point_indices: Vec::new(),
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
            evaluate_circular_arc(&ctrl, plane_normal_hint, world_per_px)
        }
        CurvePrimitiveKind::CenterArc => {
            evaluate_center_arc(&ctrl, plane_normal_hint, world_per_px)
        }
        CurvePrimitiveKind::ArcTwoAndMidPoint => {
            if ctrl.len() >= 3 {
                let reordered = [ctrl[0], ctrl[2], ctrl[1]];
                evaluate_circular_arc(&reordered, plane_normal_hint, world_per_px)
            } else {
                evaluate_circular_arc(&ctrl, plane_normal_hint, world_per_px)
            }
        }
        CurvePrimitiveKind::Parabola => evaluate_parabola(&ctrl, plane_normal_hint, world_per_px),
        CurvePrimitiveKind::Circle => evaluate_circle(&ctrl, plane_normal_hint, world_per_px),
        CurvePrimitiveKind::Ellipse => evaluate_ellipse(&ctrl, plane_normal_hint, world_per_px),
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

    // Smooth tangent direction using direct local window fallback if very short polyline
    let dt_half = 0.08_f32.min(0.45);
    let tc = t.clamp(0.0, 1.0);
    let s0 = tc * total;
    let h_s = (total * 0.14).max(total * dt_half).max(1e-3);

    // Collect local `(u_i = s_offset, pt_i)` samples relative to `s0`
    let mut samples: Vec<(f32, Vec3)> = Vec::with_capacity(25);
    let span_lo = (s0 - h_s).max(0.0) - s0;
    let span_hi = (s0 + h_s).min(total) - s0;
    let count = 25usize;
    for i in 0..count {
        let a = i as f32 / (count - 1) as f32;
        let s_rel = span_lo + (span_hi - span_lo) * a;
        let ti = ((s0 + s_rel) / total).clamp(0.0, 1.0);
        // Orient parameter coordinate along `forward_sign`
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

fn eval_prepared_nurbs_at_u(b: &PreparedNurbsBasis, u: f32) -> Vec3 {
    let n_ctrl = b.hom.len();
    if n_ctrl == 0 {
        return Vec3::ZERO;
    }
    if !b.append_wrap_end && (u - b.u_max).abs() <= 1e-5 {
        let last = b.hom[n_ctrl - 1];
        let w = last.w.abs().max(1e-6);
        return Vec3::new(last.x / w, last.y / w, last.z / w);
    }
    let span_w = (b.u_max - b.u_min).max(1.0);
    let u_eval = if (u - b.u_max).abs() <= 1e-5 {
        b.u_max - 1e-5 * span_w
    } else {
        u.clamp(b.u_min, b.u_max)
    };

    let p = b.degree.min(30);
    let span = find_nurbs_knot_span(n_ctrl - 1, p, u_eval, &b.knots);
    let mut basis = [0.0_f32; 32];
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
    Vec3::new(accum.x / w, accum.y / w, accum.z / w)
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
        .normalize_or_zero()
        .try_normalize()
        .unwrap_or_else(|| Vec3::Y.cross(u).normalize());
    let steps = adaptive_steps_for_length(std::f32::consts::TAU * r, world_per_px, 32, 256);
    (0..=steps)
        .map(|k| {
            let th = std::f32::consts::TAU * (k as f32 / steps as f32);
            center + (u * th.cos() + v * th.sin()) * r
        })
        .collect()
}

fn evaluate_ellipse(ctrl: &[Vec3], normal_hint: Vec3, world_per_px: f32) -> Vec<Vec3> {
    if ctrl.len() < 3 {
        return evaluate_circle(ctrl, normal_hint, world_per_px);
    }
    let center = ctrl[0];
    let u_vec = ctrl[1] - center;
    let a = u_vec.length().max(1e-3);
    let u = u_vec / a;
    let n = u_vec
        .cross(ctrl[2] - center)
        .normalize_or_zero()
        .try_normalize()
        .unwrap_or(normal_hint);
    let v = n.cross(u).normalize_or_zero();
    let b = (ctrl[2] - center).dot(v).abs().max(1e-3);
    let steps = adaptive_steps_for_length(std::f32::consts::TAU * (a + b) * 0.5, world_per_px, 32, 256);
    (0..=steps)
        .map(|k| {
            let th = std::f32::consts::TAU * (k as f32 / steps as f32);
            center + u * (a * th.cos()) + v * (b * th.sin())
        })
        .collect()
}

fn sample_three_point_arc(p0: Vec3, p1: Vec3, p2: Vec3, steps: usize) -> Vec<Vec3> {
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

        // Unified Blend holds pure references only; deleting Blend leaves ZERO orphan points!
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
        assert_eq!(s.points.len(), pts_before_blend);
        let out = s.evaluated_segments_with_options(Vec3::Z, 0.01, false);
        assert!(out.iter().any(|e| e.target == HandleTarget::Blend(bl_id)));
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
}
