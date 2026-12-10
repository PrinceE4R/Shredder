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
        BezierHandleMode, CurvePrimitiveKind, CurveSegment, EdgeTargetRef, EvaluatedCurveEntry,
        HandleTarget, SketchData, SketchPlaneSupport, closest_arc_t_on_polyline,
        evaluate_nurbs_knot_points, resolved_handles_for_curve,
    },
    materials::{CadMatUniform, CadSurfaceMaterial},
    project_file::{SerializedDatumPlane, SerializedSketch},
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SketchSubtool {
    #[default]
    Draw,
    Select,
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
            Self::X => Color::srgb(0.92, 0.28, 0.28),
            Self::Y => Color::srgb(0.26, 0.80, 0.36),
            Self::Z => Color::srgb(0.24, 0.56, 0.96),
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
}

#[derive(Clone, Debug)]
pub struct SketchDraftSession {
    pub editing_entity: Option<Entity>,
    pub name: String,
    pub data: SketchData,
    pub selected_points: Vec<usize>,
    pub last_active_point: Option<usize>,
    pub selected_handle: Option<SelectedBezierHandle>,
    pub selected_group_ids: Vec<u64>,
    pub selected_chain_ids: Vec<u64>,
    pub selected_split_pieces: Vec<(u64, usize)>,
    pub selection_focus: SketchSelectionFocus,
    pub active_draw_group: Option<u64>,
    pub active_draw_chain: Option<u64>,
    pub active_draw_start: Option<usize>,
    pub subtool: SketchSubtool,
    pub eyedropper_active: bool,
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
            last_active_point: None,
            selected_handle: None,
            selected_group_ids: Vec::new(),
            selected_chain_ids: Vec::new(),
            selected_split_pieces: Vec::new(),
            selection_focus: SketchSelectionFocus::None,
            active_draw_group: None,
            active_draw_chain: None,
            active_draw_start: None,
            subtool: SketchSubtool::Draw,
            eyedropper_active: false,
        }
    }
}

impl SketchDraftSession {
    pub fn finish_draw_stroke(&mut self) {
        self.active_draw_group = None;
        self.active_draw_chain = None;
        self.active_draw_start = None;
    }

    pub fn clear_selection(&mut self) {
        self.selected_points.clear();
        self.last_active_point = None;
        self.selected_handle = None;
        self.selected_group_ids.clear();
        self.selected_chain_ids.clear();
        self.selected_split_pieces.clear();
        self.selection_focus = SketchSelectionFocus::None;
    }

    pub fn toggle_point_selection(&mut self, idx: usize, additive: bool) {
        if idx >= self.data.points.len() {
            return;
        }
        self.selected_handle = None;
        if !additive {
            self.selected_points.clear();
            self.selected_group_ids.clear();
            self.selected_chain_ids.clear();
            self.selected_split_pieces.clear();
            self.selected_points.push(idx);
            self.last_active_point = Some(idx);
        } else if let Some(pos) = self.selected_points.iter().position(|&p| p == idx) {
            self.selected_points.remove(pos);
            self.last_active_point = self.selected_points.last().copied();
        } else {
            self.selected_points.push(idx);
            self.last_active_point = Some(idx);
        }
        self.selection_focus = if self.selected_points.is_empty() {
            SketchSelectionFocus::None
        } else {
            SketchSelectionFocus::Points
        };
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
        self.last_active_point = self.selected_points.last().copied();
        self.selected_handle = None;
        self.selected_group_ids.clear();
        self.selected_chain_ids.clear();
        self.selected_split_pieces.clear();
        self.selection_focus = if self.selected_points.is_empty() {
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
    pub readout: String,
    pub baseline: ModalBaseline,
    pub pre_snapshot: SceneSnapshot,
}

#[derive(Clone, Debug)]
pub struct GizmoDragState {
    pub axis: GizmoAxis,
    pub gizmo_origin: Vec3,
    pub view_normal: Vec3,
    pub start_axis_param: f32,
    pub start_plane_hit: Vec3,
    pub baseline: ModalBaseline,
    pub pre_snapshot: SceneSnapshot,
}

#[derive(Clone, Debug)]
pub enum CapturedPayload {
    Mesh(Mesh),
    Sketch(SketchData),
    Plane(DatumPlaneData),
}

#[derive(Clone, Debug)]
pub struct CapturedObject {
    pub obj: CadSceneObject,
    pub transform: Transform,
    pub payload: CapturedPayload,
}

#[derive(Clone, Debug, Default)]
pub struct SceneSnapshot {
    pub objects: Vec<CapturedObject>,
    pub mode: BottomToolMode,
    pub sketch_draft: Option<SketchDraftSession>,
    pub plane_draft: Option<PlaneDraftSession>,
    pub editing_created_order: Option<u64>,
}

#[derive(Resource, Default)]
pub struct SceneHistory {
    pub undo_stack: Vec<SceneSnapshot>,
    pub redo_stack: Vec<SceneSnapshot>,
}

impl SceneHistory {
    pub const MAX_ENTRIES: usize = 64;

    pub fn push_undo(&mut self, snapshot: SceneSnapshot) {
        self.redo_stack.clear();
        self.undo_stack.push(snapshot);
        if self.undo_stack.len() > Self::MAX_ENTRIES {
            self.undo_stack.remove(0);
        }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }
}

#[derive(Clone, Debug)]
pub enum ClipboardContents {
    Objects(Vec<CapturedObject>),
    SketchSelection {
        points: Vec<Vec3>,
        segments: Vec<CurveSegment>,
    },
}

#[derive(Resource, Default)]
pub struct SceneClipboard {
    pub contents: Option<ClipboardContents>,
}

/// Requests queued from the `.shred` project opener to spawn loaded lines & planes into ECS.
#[derive(Resource, Default)]
pub struct PendingProjectLoad {
    pub replace_scene: bool,
    pub lines: Vec<SerializedSketch>,
    pub planes: Vec<SerializedDatumPlane>,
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
    pub sketch_seg_edges: Vec<[Vec3; 2]>,
}

impl SketchEvalCache {
    pub fn ensure(
        &mut self,
        entity: Option<Entity>,
        data: &SketchData,
        fallback_n: Vec3,
        world_per_px: f32,
    ) {
        let n_key = if data.support.frame().is_none() {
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
        self.sketch_snap_points.extend_from_slice(&self.points);
        for (_, knots) in &self.nurbs_knots {
            for &(_, _, kp) in knots {
                self.sketch_snap_points.push(kp);
            }
        }
        for &(_, _, _, _, marker_wp) in &self.split_marks {
            self.sketch_snap_points.push(marker_wp);
        }

        self.sketch_seg_edges.clear();
        for entry in &self.eval_with_construction {
            if entry.is_construction {
                continue;
            }
            for w in entry.polyline.windows(2) {
                self.sketch_seg_edges.push([w[0], w[1]]);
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
    pub pre_snapshot: SceneSnapshot,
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
    pub pre_snapshot: SceneSnapshot,
}

#[derive(Resource)]
pub struct ActiveToolState {
    pub workspace_mode: usize,
    pub mode: BottomToolMode,
    pub snap_enabled: bool,
    pub snap_to_grid: bool,
    pub snap_hover: Option<SnapHit>,
    pub pointer_on_bezier_handle: bool,
    pub sketch_draft: Option<SketchDraftSession>,
    pub plane_draft: Option<PlaneDraftSession>,
    pub modal: Option<ModalTransformState>,
    pub gizmo_hover: Option<GizmoAxis>,
    pub gizmo_drag: Option<GizmoDragState>,
    pub handle_drag: Option<HandleDragState>,
    pub knot_drag: Option<KnotDragState>,
    pub box_select: Option<BoxSelectState>,
    pub confirm_sketch_requested: bool,
    pub cancel_sketch_requested: bool,
    pub confirm_plane_requested: bool,
    pub cancel_plane_requested: bool,
    pub edit_entity_requested: Option<Entity>,
    pub switch_mode_requested: Option<BottomToolMode>,
    pub requested_sketch_subtool: Option<SketchSubtool>,
    pub status_toasts: Vec<(String, ShredderAccent)>,
    pub pending_ui_undo_diff: Vec<(Option<SketchData>, Option<DatumPlaneData>)>,
    pub ui_drag_checkpoint: Option<(Option<SketchData>, Option<DatumPlaneData>)>,
}

impl Default for ActiveToolState {
    fn default() -> Self {
        Self {
            workspace_mode: 1, // Observe Mode by default; auto-switches to Sketch Mode (2) on Edit
            mode: BottomToolMode::Select,
            snap_enabled: true,
            snap_to_grid: false,
            snap_hover: None,
            pointer_on_bezier_handle: false,
            sketch_draft: None,
            plane_draft: None,
            modal: None,
            gizmo_hover: None,
            gizmo_drag: None,
            handle_drag: None,
            knot_drag: None,
            box_select: None,
            confirm_sketch_requested: false,
            cancel_sketch_requested: false,
            confirm_plane_requested: false,
            cancel_plane_requested: false,
            edit_entity_requested: None,
            switch_mode_requested: None,
            requested_sketch_subtool: None,
            status_toasts: Vec::new(),
            pending_ui_undo_diff: Vec::new(),
            ui_drag_checkpoint: None,
        }
    }
}

impl ActiveToolState {
    pub fn push_toast(&mut self, msg: impl Into<String>, accent: ShredderAccent) {
        self.status_toasts.push((msg.into(), accent));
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
            Visibility::Visible,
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
    let fill_entity = commands
        .spawn((
            DatumPlaneFillTag,
            Mesh3d(meshes.add(quad_mesh)),
            MeshMaterial3d(fill_mat_h),
            transform,
            Visibility::Visible,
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

type SceneSnapshotQueryItem<'a> = (
    Entity,
    &'a CadSceneObject,
    &'a Transform,
    &'a CadTopology,
    &'a CadObjectOverlays,
    Option<&'a SketchData>,
    Option<&'a DatumPlaneData>,
    Option<&'a DatumPlaneFillLink>,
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
);

fn capture_payload_from_components(
    topo: &CadTopology,
    sk: Option<&SketchData>,
    pl: Option<&DatumPlaneData>,
) -> CapturedPayload {
    if let Some(p) = pl {
        CapturedPayload::Plane(p.clone())
    } else if let Some(s) = sk {
        CapturedPayload::Sketch(s.clone())
    } else {
        CapturedPayload::Mesh(
            topo.source_mesh
                .clone()
                .unwrap_or_else(crate::cad_sketch::build_empty_sketch_mesh),
        )
    }
}

pub fn capture_scene_snapshot_from_query(
    items: &Query<SceneSnapshotQueryItem<'_>>,
    tool: &ActiveToolState,
) -> SceneSnapshot {
    let mut rows: Vec<(u64, CapturedObject)> = items
        .iter()
        .map(|(_, obj, tf, topo, _, sk, pl, _)| {
            let payload = capture_payload_from_components(topo, sk, pl);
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
        .and_then(|e| items.get(e).ok().map(|(_, obj, _, _, _, _, _, _)| obj.created_order));
    SceneSnapshot {
        objects: rows.into_iter().map(|(_, c)| c).collect(),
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
            mesh,
            cap.transform,
            env_texture,
        ),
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
    for (e, _, _, _, overlays, _, _, link) in items.iter() {
        despawn_cad_entity_and_links(commands, e, overlays, link);
    }
    let mut remapped_edit_entity: Option<Entity> = None;
    for cap in snapshot.objects {
        let ord = cap.obj.created_order;
        let spawned = spawn_captured_object(
            commands,
            meshes,
            std_materials,
            cad_materials,
            shared,
            env_texture.clone(),
            cap,
        );
        if snapshot.editing_created_order == Some(ord) {
            remapped_edit_entity = Some(spawned);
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

    for (e, obj, _, _, overlays, _, _, link) in items.iter() {
        if matches!(obj.kind, CadObjectKind::Sketch | CadObjectKind::Plane) {
            despawn_cad_entity_and_links(&mut commands, e, overlays, link);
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
        let mut obj = CadSceneObject::new(sl.name, CadObjectKind::Sketch, seq.next());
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

    tool.sketch_draft = None;
    tool.plane_draft = None;
    tool.mode = BottomToolMode::Select;
    cache_reset.0 = true;
    redraw.write(RequestRedraw);
}

/// Hides all scene Datum Planes cleanly (toggling their visibility eye off without deleting them).
fn hide_all_datum_planes(items: &mut Query<MutSceneQuery<'_>>) {
    for (_, mut obj, _, _, _, _, pl, _) in items.iter_mut() {
        if pl.is_some() && obj.visible {
            obj.visible = false;
        }
    }
}

#[allow(clippy::too_many_arguments)]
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
        if draft.data.points.is_empty()
            && let Some(edit_e) = draft.editing_entity
            && let Ok((_, _, _, _, overlays, _, _, link)) = items.get(edit_e)
        {
            despawn_cad_entity_and_links(commands, edit_e, overlays, link);
            cache_reset.0 = true;
        }
        return;
    }

    if draft.data.points.is_empty() {
        if let Some(edit_e) = draft.editing_entity
            && let Ok((_, _, _, _, overlays, _, _, link)) = items.get(edit_e)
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
        .map(|(_, o, _, _, _, _, _, _)| o.name.clone())
        .collect();
    let edit_old = draft.editing_entity.and_then(|edit_e| {
        items
            .get(edit_e)
            .ok()
            .map(|(_, old_obj, _, _, overlays, _, _, link)| {
                (edit_e, old_obj.clone(), overlays.clone(), link.copied())
            })
    });
    for (_, mut o, _, _, _, _, _, _) in items.iter_mut() {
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
        .map(|(_, o, _, _, _, _, _, _)| o.name.clone())
        .collect();
    let edit_old = draft.editing_entity.and_then(|edit_e| {
        items
            .get(edit_e)
            .ok()
            .map(|(_, old_obj, _, _, overlays, _, _, link)| {
                (edit_e, old_obj.clone(), overlays.clone(), link.copied())
            })
    });
    for (_, mut o, _, _, _, _, _, _) in items.iter_mut() {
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
            let mut snap = capture_scene_snapshot_from_query(&items_ro, &tool);
            if let (Some(prev_sk), Some(sk_snap)) = (prev_sk_opt, snap.sketch_draft.as_mut()) {
                sk_snap.data = prev_sk;
            }
            if let (Some(prev_pl), Some(pl_snap)) = (prev_pl_opt, snap.plane_draft.as_mut()) {
                pl_snap.data = prev_pl;
            }
            history.push_undo(snap);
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

        let target_info = items.get(target_e).ok().map(|(_, obj, _, _, _, sk, pl, _)| {
            (obj.name.clone(), sk.cloned(), pl.cloned())
        });
        if let Some((obj_name, sk_opt, pl_opt)) = target_info {
            if let Some(s) = sk_opt {
                tool.workspace_mode = 2; // Auto-switch to Sketch Mode
                let init_subtool = tool.requested_sketch_subtool.take().unwrap_or(
                    if s.points.is_empty() {
                        SketchSubtool::Draw
                    } else {
                        SketchSubtool::Select
                    },
                );
                tool.sketch_draft = Some(SketchDraftSession {
                    editing_entity: Some(target_e),
                    name: obj_name,
                    last_active_point: None,
                    data: s,
                    selected_points: Vec::new(),
                    selected_handle: None,
                    selected_group_ids: Vec::new(),
                    selected_chain_ids: Vec::new(),
                    selected_split_pieces: Vec::new(),
                    selection_focus: SketchSelectionFocus::None,
                    active_draw_group: None,
                    active_draw_chain: None,
                    active_draw_start: None,
                    subtool: init_subtool,
                    eyedropper_active: false,
                });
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
                if tool.sketch_draft.is_none() {
                    let existing_names: Vec<String> = items
                        .iter()
                        .map(|(_, o, _, _, _, _, _, _)| o.name.clone())
                        .collect();
                    let selected_sketch = items
                        .iter()
                        .find(|(_, o, _, _, _, sk, _, _)| o.selected && sk.is_some())
                        .map(|(e, o, _, _, _, sk, _, _)| (e, o.name.clone(), sk.unwrap().clone()));
                    if let Some((e, name, s)) = selected_sketch {
                        let sub = desired_subtool.unwrap_or(if s.points.is_empty() {
                            SketchSubtool::Draw
                        } else {
                            SketchSubtool::Select
                        });
                        tool.sketch_draft = Some(SketchDraftSession {
                            editing_entity: Some(e),
                            name,
                            last_active_point: None,
                            data: s,
                            selected_points: Vec::new(),
                            selected_handle: None,
                            selected_group_ids: Vec::new(),
                            selected_chain_ids: Vec::new(),
                            selected_split_pieces: Vec::new(),
                            selection_focus: SketchSelectionFocus::None,
                            active_draw_group: None,
                            active_draw_chain: None,
                            active_draw_start: None,
                            subtool: sub,
                            eyedropper_active: false,
                        });
                    } else {
                        let selected_plane = items
                            .iter()
                            .find(|(_, o, _, _, _, _, pl, _)| o.selected && pl.is_some())
                            .map(|(_, o, _, _, _, _, pl, _)| {
                                let (origin, u, v, n) = pl.unwrap().world_axes();
                                SketchPlaneSupport::CustomPlane {
                                    plane_name: o.name.clone(),
                                    origin: origin.to_array(),
                                    u_axis: u.to_array(),
                                    v_axis: v.to_array(),
                                    normal: n.to_array(),
                                }
                            });
                        let base_name = if existing_names.iter().any(|n| n == "Sketch") {
                            make_unique_copy_name("Sketch", &existing_names)
                        } else {
                            "Sketch".to_owned()
                        };
                        tool.sketch_draft = Some(SketchDraftSession {
                            name: base_name,
                            data: SketchData {
                                support: selected_plane.unwrap_or(SketchPlaneSupport::None3D),
                                ..Default::default()
                            },
                            subtool: desired_subtool.unwrap_or(SketchSubtool::Draw),
                            ..Default::default()
                        });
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
                        .find(|(_, o, _, _, _, _, pl, _)| o.selected && pl.is_some())
                        .map(|(e, o, _, _, _, _, pl, _)| (e, o.name.clone(), pl.unwrap().clone()));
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
                            .map(|(_, o, _, _, _, _, _, _)| o.name.clone())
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
            | CadObjectAction::Duplicate(_) => action_requests.push(act),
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
                    restore_scene_snapshot(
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
                    history.push_undo(m.pre_snapshot);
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
                if keys.just_pressed(KeyCode::KeyX) {
                    m.axis = toggle_axis(m.axis, AxisDir::X, shift);
                    redraw.write(RequestRedraw);
                } else if keys.just_pressed(KeyCode::KeyY) {
                    m.axis = toggle_axis(m.axis, AxisDir::Y, shift);
                    redraw.write(RequestRedraw);
                } else if keys.just_pressed(KeyCode::KeyZ) {
                    m.axis = toggle_axis(m.axis, AxisDir::Z, shift);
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
                let undo_snap = capture_scene_snapshot_from_query(&items_ro, &tool);
                let res = tool
                    .sketch_draft
                    .as_mut()
                    .map(|sk| sk.group_selection());
                match res {
                    Some(Ok(msg)) => {
                        history.push_undo(undo_snap);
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
                let undo_snap = capture_scene_snapshot_from_query(&items_ro, &tool);
                let res = tool
                    .sketch_draft
                    .as_mut()
                    .map(|sk| sk.group_selection());
                match res {
                    Some(Ok(msg)) => {
                        history.push_undo(undo_snap);
                        tool.push_toast(msg, ShredderAccent::Green);
                        redraw.write(RequestRedraw);
                    }
                    Some(Err(err)) => {
                        tool.push_toast(err, ShredderAccent::Blue);
                    }
                    None => {}
                }
            }
            if keys.just_pressed(KeyCode::KeyX)
                && tool.mode == BottomToolMode::Sketch
                && tool.modal.is_none()
                && tool.sketch_draft.is_some()
            {
                let items_ro = items.as_readonly();
                let undo_snap = capture_scene_snapshot_from_query(&items_ro, &tool);
                if let Some(ref mut sk) = tool.sketch_draft
                    && let Some(msg) = sk.toggle_selected_construction()
                {
                    history.push_undo(undo_snap);
                    tool.push_toast(msg, ShredderAccent::Blue);
                    redraw.write(RequestRedraw);
                }
            }
            if keys.just_pressed(KeyCode::Tab)
                && tool.mode == BottomToolMode::Sketch
                && let Some(ref mut sk) = tool.sketch_draft
            {
                sk.finish_draw_stroke();
                sk.subtool = match sk.subtool {
                    SketchSubtool::Draw => SketchSubtool::Select,
                    SketchSubtool::Select => SketchSubtool::Draw,
                };
                redraw.write(RequestRedraw);
            }
            if (keys.just_pressed(KeyCode::Enter) || keys.just_pressed(KeyCode::NumpadEnter))
                && tool.mode == BottomToolMode::Sketch
                && let Some(ref mut sk) = tool.sketch_draft
                && (sk.active_draw_group.is_some() || sk.active_draw_start.is_some())
            {
                sk.finish_draw_stroke();
                sk.clear_selection();
                redraw.write(RequestRedraw);
            }
            if keys.just_pressed(KeyCode::Escape) {
                let mut handled_esc = false;
                if let Some(ref mut s) = tool.sketch_draft {
                    if s.eyedropper_active {
                        s.eyedropper_active = false;
                        handled_esc = true;
                    } else if s.active_draw_group.is_some() || s.active_draw_start.is_some() {
                        s.finish_draw_stroke();
                        s.clear_selection();
                        handled_esc = true;
                    } else if s.subtool == SketchSubtool::Draw {
                        s.subtool = SketchSubtool::Select;
                        handled_esc = true;
                    }
                    if handled_esc {
                        redraw.write(RequestRedraw);
                    }
                }
                if !handled_esc
                    && let Some(ref mut p) = tool.plane_draft
                    && p.eyedropper_active
                {
                    p.eyedropper_active = false;
                    redraw.write(RequestRedraw);
                }
            }

            // Blender-style G (Grab), S (Scale), R (Rotate) initiation
            let op_req = if keys.just_pressed(KeyCode::KeyG) {
                Some(TransformOpKind::Grab)
            } else if keys.just_pressed(KeyCode::KeyS) {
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
                    let pre_snapshot = capture_scene_snapshot_from_query(&items_ro, &tool);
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
                        readout: op.label().to_owned(),
                        baseline,
                        pre_snapshot,
                    });
                    redraw.write(RequestRedraw);
                }
            }
        }
    }

    if action_requests.is_empty() {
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

    for act in action_requests {
        match act {
            CadObjectAction::SelectAll => {
                if tool.mode == BottomToolMode::Sketch
                    && let Some(ref mut sk) = tool.sketch_draft
                {
                    sk.select_all_points();
                } else {
                    for (_, mut obj, _, _, _, _, _, _) in items.iter_mut() {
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
                    for (_, obj, tf, topo, _, sk, pl, _) in items.iter() {
                        if obj.selected {
                            let payload = capture_payload_from_components(topo, sk, pl);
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
                    && !sk.selected_points.is_empty()
                {
                    clipboard.contents = copy_sketch_selection(&sk.data, &sk.selected_points);
                    let items_ro = items.as_readonly();
                    let snap = capture_scene_snapshot_from_query(&items_ro, &tool);
                    history.push_undo(snap);
                    if let Some(ref mut sk2) = tool.sketch_draft {
                        sk2.delete_selected_points();
                    }
                    tool.push_toast("Cut sketch points", ShredderAccent::Blue);
                    redraw.write(RequestRedraw);
                } else {
                    let selected_entities: Vec<Entity> = items
                        .iter()
                        .filter(|(_, o, _, _, _, _, _, _)| o.selected)
                        .map(|(e, _, _, _, _, _, _, _)| e)
                        .collect();
                    if !selected_entities.is_empty() {
                        let mut copied = Vec::new();
                        for (_, obj, tf, topo, _, sk, pl, _) in items.iter() {
                            if obj.selected {
                                let payload = capture_payload_from_components(topo, sk, pl);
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
                            if let Ok((_, _, _, _, overlays, _, _, link)) = items.get(e) {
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
                    Some(ClipboardContents::SketchSelection { points, segments })
                        if tool.mode == BottomToolMode::Sketch && tool.sketch_draft.is_some() =>
                    {
                        let items_ro = items.as_readonly();
                        history.push_undo(capture_scene_snapshot_from_query(&items_ro, &tool));
                        if let Some(ref mut sk) = tool.sketch_draft {
                            let base_idx = sk.data.points.len();
                            let mut new_sel = Vec::with_capacity(points.len());
                            for p in points {
                                let idx = sk.data.add_point(p + Vec3::new(0.4, 0.4, 0.0));
                                new_sel.push(idx);
                            }
                            for mut seg in segments {
                                seg.id = sk.data.next_segment_id;
                                sk.data.next_segment_id += 1;
                                for idx in &mut seg.point_indices {
                                    *idx += base_idx;
                                }
                                sk.data.segments.push(seg);
                            }
                            sk.selected_points = new_sel;
                            sk.last_active_point = sk.selected_points.last().copied();
                        }
                        tool.push_toast("Pasted sketch points", ShredderAccent::Green);
                        redraw.write(RequestRedraw);
                    }
                    Some(ClipboardContents::Objects(objs)) if !objs.is_empty() => {
                        let items_ro = items.as_readonly();
                        history.push_undo(capture_scene_snapshot_from_query(&items_ro, &tool));
                        let mut existing_names: Vec<String> =
                            items.iter().map(|(_, o, _, _, _, _, _, _)| o.name.clone()).collect();
                        for (_, mut o, _, _, _, _, _, _) in items.iter_mut() {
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
                            match &mut cap.payload {
                                CapturedPayload::Sketch(sk) => {
                                    for p in &mut sk.points {
                                        p[0] += 0.8;
                                        p[1] += 0.4;
                                    }
                                }
                                CapturedPayload::Plane(pl) => {
                                    pl.offset_local[2] += 0.8;
                                    let (o, r) = pl.effective_frame();
                                    cap.transform = Transform::from_translation(o).with_rotation(r);
                                }
                                CapturedPayload::Mesh(_) => {
                                    cap.transform.translation += Vec3::new(1.2, 0.0, 0.0);
                                }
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
                if tool.mode == BottomToolMode::Sketch
                    && tool.sketch_draft.as_ref().is_some_and(|s| {
                        s.selection_focus != SketchSelectionFocus::None
                            || !s.selected_points.is_empty()
                    })
                {
                    let items_ro = items.as_readonly();
                    let snap = capture_scene_snapshot_from_query(&items_ro, &tool);
                    if let Some(ref mut sk) = tool.sketch_draft
                        && let Some(msg) = sk.delete_active_selection()
                    {
                        history.push_undo(snap);
                        tool.push_toast(msg, ShredderAccent::Blue);
                        redraw.write(RequestRedraw);
                    }
                } else {
                    let selected_entities: Vec<Entity> = items
                        .iter()
                        .filter(|(_, o, _, _, _, _, _, _)| o.selected)
                        .map(|(e, _, _, _, _, _, _, _)| e)
                        .collect();
                    if !selected_entities.is_empty() {
                        let items_ro = items.as_readonly();
                        history.push_undo(capture_scene_snapshot_from_query(&items_ro, &tool));
                        let n = selected_entities.len();
                        for e in selected_entities {
                            if let Ok((_, _, _, _, overlays, _, _, link)) = items.get(e) {
                                despawn_cad_entity_and_links(&mut commands, e, overlays, link);
                            }
                        }
                        tool.push_toast(format!("Deleted {n} item(s)"), ShredderAccent::Blue);
                        redraw.write(RequestRedraw);
                    }
                }
            }
            CadObjectAction::Delete(target) => {
                if let Ok((_, o, _, _, overlays, _, _, link)) = items.get(target) {
                    let name = o.name.clone();
                    let items_ro = items.as_readonly();
                    history.push_undo(capture_scene_snapshot_from_query(&items_ro, &tool));
                    despawn_cad_entity_and_links(&mut commands, target, overlays, link);
                    tool.push_toast(format!("Deleted {name}"), ShredderAccent::Blue);
                    redraw.write(RequestRedraw);
                }
            }
            CadObjectAction::Duplicate(source) => {
                let dup_source = items.get(source).ok().map(
                    |(_, src_obj, src_tf, src_topo, _, sk, pl, _)| {
                        (
                            src_obj.clone(),
                            *src_tf,
                            src_topo.source_mesh.clone(),
                            src_topo.bounds_radius,
                            sk.cloned(),
                            pl.cloned(),
                        )
                    },
                );
                if let Some((src_obj, src_tf, src_mesh, bounds_radius, sk, pl)) = dup_source {
                    let items_ro = items.as_readonly();
                    history.push_undo(capture_scene_snapshot_from_query(&items_ro, &tool));
                    let existing_names: Vec<String> =
                        items.iter().map(|(_, o, _, _, _, _, _, _)| o.name.clone()).collect();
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
                    } else {
                        CapturedPayload::Mesh(
                            src_mesh.unwrap_or_else(crate::cad_sketch::build_empty_sketch_mesh),
                        )
                    };
                    let mut new_tf = src_tf;
                    if matches!(payload, CapturedPayload::Mesh(_)) {
                        new_tf.translation.x += (bounds_radius * 1.45).max(2.2);
                    } else if let CapturedPayload::Plane(ref p) = payload {
                        let (o, r) = p.effective_frame();
                        new_tf = Transform::from_translation(o).with_rotation(r);
                    }

                    for (_, mut existing_obj, _, _, _, _, _, _) in items.iter_mut() {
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
            CadObjectAction::Undo => {
                if let Some(prev) = history.undo_stack.pop() {
                    let items_ro = items.as_readonly();
                    let cur = capture_scene_snapshot_from_query(&items_ro, &tool);
                    history.redo_stack.push(cur);
                    restore_scene_snapshot(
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
                    );
                    tool.push_toast("Undo", ShredderAccent::Blue);
                    redraw.write(RequestRedraw);
                }
            }
            CadObjectAction::Redo => {
                if let Some(next) = history.redo_stack.pop() {
                    let items_ro = items.as_readonly();
                    let cur = capture_scene_snapshot_from_query(&items_ro, &tool);
                    history.undo_stack.push(cur);
                    restore_scene_snapshot(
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
                    );
                    tool.push_toast("Redo", ShredderAccent::Blue);
                    redraw.write(RequestRedraw);
                }
            }
            _ => {}
        }
    }
}

fn copy_sketch_selection(data: &SketchData, selected: &[usize]) -> Option<ClipboardContents> {
    let mut map = std::collections::BTreeMap::new();
    let mut pts = Vec::new();
    for &old_i in selected {
        if let Some(p) = data.points.get(old_i)
            && !map.contains_key(&old_i)
        {
            map.insert(old_i, pts.len());
            pts.push(Vec3::from_array(*p));
        }
    }
    if pts.is_empty() {
        return None;
    }
    let mut segs = Vec::new();
    for seg in &data.segments {
        if seg.point_indices.iter().all(|i| map.contains_key(i)) {
            let mut copy = seg.clone();
            copy.point_indices = seg.point_indices.iter().map(|i| map[i]).collect();
            segs.push(copy);
        }
    }
    Some(ClipboardContents::SketchSelection {
        points: pts,
        segments: segs,
    })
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
    if tool.mode == BottomToolMode::Sketch
        && let Some(ref sk) = tool.sketch_draft
    {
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
            if pts.is_empty() {
                return None;
            }
            let centroid = sum / pts.len() as f32;
            return Some((centroid, ModalBaseline::SketchPoints { initial_points: pts }));
        }
    }

    if tool.mode == BottomToolMode::Plane
        && let Some(ref pl) = tool.plane_draft
    {
        let (o, _) = pl.data.effective_frame();
        return Some((
            o,
            ModalBaseline::PlaneDraft {
                initial_data: pl.data.clone(),
            },
        ));
    }

    let mut initial = Vec::new();
    let mut sum = Vec3::ZERO;
    for (e, obj, tf, topo, _, sk, pl, _) in items.iter() {
        if obj.selected {
            let center = if let Some(s) = sk {
                tf.transform_point(s.build_topology(Vec3::Z).bounds_center)
            } else if pl.is_some() {
                tf.translation
            } else {
                tf.transform_point(topo.bounds_center)
            };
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
    if tool.mode == BottomToolMode::Sketch
        && let Some(ref sk) = tool.sketch_draft
    {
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
    }
    if tool.mode == BottomToolMode::Plane
        && let Some(ref pl) = tool.plane_draft
    {
        return Some(pl.data.effective_frame().0);
    }
    let mut sum = Vec3::ZERO;
    let mut count = 0usize;
    for (_, obj, tf, topo, _, sk, pl, _) in items.iter() {
        if obj.selected {
            let c = if let Some(s) = sk {
                tf.transform_point(s.build_topology(Vec3::Z).bounds_center)
            } else if pl.is_some() {
                tf.translation
            } else {
                tf.transform_point(topo.bounds_center)
            };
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
                for &(idx, p0) in initial_points {
                    let rel = p0 - centroid;
                    let scaled = rel * scale_vec;
                    let rotated = rot_delta * scaled;
                    let moved = sk.data.support.project_point(centroid + rotated + translation);
                    if sk.data.is_point_pinned(idx) {
                        sk.data.slide_pinned_point(idx, moved, -cam_fwd);
                    } else if let Some(slot) = sk.data.points.get_mut(idx) {
                        *slot = moved.to_array();
                    }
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
                if let Ok((_, _, mut tf, _, _, _, pl_opt, _)) = items.get_mut(entity) {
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
    let grid_snap = tool.snap_to_grid.then(|| {
        (
            cam_state.active_grid_plane_mode(),
            visible_grid_step_for_scale(cam_state.active_grid_view_scale()),
        )
    });

    let alt_now = keys.pressed(KeyCode::AltLeft) || keys.pressed(KeyCode::AltRight);
    if tool.mode == BottomToolMode::Sketch
        && let Some(ref sk) = tool.sketch_draft
    {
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
        sketch_cache.ensure(tool.editing_entity(), &sk.data, fallback_n, sketch_px_w);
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
                history.push_undo(m.pre_snapshot);
                cache_reset.0 = true;
                redraw.write(RequestRedraw);
            }
            return;
        }

        if let Some(mut modal) = tool.modal.take() {
            let mut translation = Vec3::ZERO;
            let mut rot_delta = Quat::IDENTITY;
            let mut scale_vec = Vec3::ONE;

            match modal.kind {
                TransformOpKind::Grab => {
                    let ignore_idx: Vec<usize> = match modal.baseline {
                        ModalBaseline::SketchPoints { ref initial_points } => {
                            initial_points.iter().map(|(i, _)| *i).collect()
                        }
                        ModalBaseline::BezierHandle { point_idx, .. } => vec![point_idx],
                        _ => Vec::new(),
                    };
                    let snap_hit = if (tool.snap_enabled || tool.snap_to_grid)
                        && tool.mode == BottomToolMode::Sketch
                    {
                        let items_ro = items.as_readonly();
                        Some(compute_scene_snap(
                            cursor,
                            ray,
                            camera,
                            cam_gtf,
                            cam_fwd,
                            tool.snap_enabled,
                            grid_snap,
                            tool.sketch_draft.as_ref(),
                            Some(&sketch_cache),
                            &ignore_idx,
                            tool.editing_entity(),
                            &items_ro,
                            &display,
                            modal.centroid,
                        ))
                    } else {
                        None
                    };
                    let delta = match modal.axis {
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
                    };
                    translation = delta;
                    modal.readout = format!(
                        "Move [{}] ({:.2}, {:.2}, {:.2})",
                        modal.axis.label(),
                        delta.x,
                        delta.y,
                        delta.z
                    );
                }
                TransformOpKind::Scale => {
                    let c2 = project_world_to_screen(camera, cam_gtf, modal.centroid)
                        .unwrap_or(modal.start_cursor);
                    let r0 = modal.start_cursor.distance(c2).max(24.0);
                    let r1 = cursor.distance(c2).max(2.0);
                    let f = (r1 / r0).clamp(0.05, 20.0);
                    scale_vec = match modal.axis {
                        AxisConstraint::Free => Vec3::splat(f),
                        AxisConstraint::Axis(AxisDir::X) => Vec3::new(f, 1.0, 1.0),
                        AxisConstraint::Axis(AxisDir::Y) => Vec3::new(1.0, f, 1.0),
                        AxisConstraint::Axis(AxisDir::Z) => Vec3::new(1.0, 1.0, f),
                        AxisConstraint::PlanePerp(AxisDir::X) => Vec3::new(1.0, f, f),
                        AxisConstraint::PlanePerp(AxisDir::Y) => Vec3::new(f, 1.0, f),
                        AxisConstraint::PlanePerp(AxisDir::Z) => Vec3::new(f, f, 1.0),
                    };
                    modal.readout = format!("Scale [{}] x{f:.2}", modal.axis.label());
                }
                TransformOpKind::Rotate => {
                    let c2 = project_world_to_screen(camera, cam_gtf, modal.centroid)
                        .unwrap_or(modal.start_cursor);
                    let cur_angle = (cursor.y - c2.y).atan2(cursor.x - c2.x);
                    let d_angle = cur_angle - modal.start_angle_rad;
                    let rot_axis = match modal.axis {
                        AxisConstraint::Axis(dir) | AxisConstraint::PlanePerp(dir) => dir.unit(),
                        AxisConstraint::Free => -modal.view_normal,
                    };
                    rot_delta = Quat::from_axis_angle(rot_axis.normalize(), d_angle);
                    modal.readout = format!(
                        "Rotate [{}] {:.1}°",
                        modal.axis.label(),
                        d_angle.to_degrees()
                    );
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
                history.push_undo(hd.pre_snapshot);
                cache_reset.0 = true;
                redraw.write(RequestRedraw);
            }
            return;
        }
        if let Some(hd) = tool.handle_drag.take() {
            let mut snap_world: Option<Vec3> = None;
            if tool.snap_enabled || tool.snap_to_grid {
                let items_ro = items.as_readonly();
                let snap = compute_scene_snap(
                    cursor,
                    ray,
                    camera,
                    cam_gtf,
                    cam_fwd,
                    tool.snap_enabled,
                    grid_snap,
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
                if let Some(pre_data) = kd.pre_snapshot.sketch_draft.as_ref().map(|s| &s.data)
                    && tool.sketch_draft.as_ref().is_some_and(|s| &s.data != pre_data)
                {
                    history.push_undo(kd.pre_snapshot);
                }
                cache_reset.0 = true;
                redraw.write(RequestRedraw);
            }
            return;
        }
        if let Some(mut kd) = tool.knot_drag.take() {
            let mut snap_world: Option<Vec3> = None;
            if tool.snap_enabled || tool.snap_to_grid {
                let items_ro = items.as_readonly();
                let snap = compute_scene_snap(
                    cursor,
                    ray,
                    camera,
                    cam_gtf,
                    cam_fwd,
                    tool.snap_enabled,
                    grid_snap,
                    tool.sketch_draft.as_ref(),
                    Some(&sketch_cache),
                    &[],
                    tool.editing_entity(),
                    &items_ro,
                    &display,
                    kd.anchor,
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
                        sk.data.sync_pinned_points(-kd.view_normal);
                    }
                    DraggedKnotTarget::NurbsKnot { seg_id, current_u } => {
                        let pts_w = sk.data.vec3_points();
                        let poly = sk.data.evaluate_target_raw_polyline(
                            EdgeTargetRef::Segment(seg_id),
                            -kd.view_normal,
                            0.006,
                        );
                        if poly.len() >= 2
                            && let Some(seg) =
                                sk.data.segments.iter_mut().find(|s| s.id == seg_id)
                        {
                            let (arc_t, _) = closest_arc_t_on_polyline(&poly, target_world);
                            seg.ensure_custom_nurbs_knots();
                            let k = seg.active_nurbs_knots();
                            let p = seg.effective_nurbs_degree();
                            if k.len() > 2 * p + 1 {
                                let u_min = k[p];
                                let u_max = k[k.len() - p - 1];
                                let next_u = u_min + (u_max - u_min) * arc_t;
                                if let Some(clamped) = seg.move_nurbs_knot_at_u(current_u, next_u) {
                                    kd.target = DraggedKnotTarget::NurbsKnot {
                                        seg_id,
                                        current_u: clamped,
                                    };
                                }
                            }
                        }
                        let _ = pts_w;
                        sk.data.sync_pinned_points(-kd.view_normal);
                    }
                }
            }
            tool.knot_drag = Some(kd);
            redraw.write(RequestRedraw);
        }
        return;
    }

    // 2. Handle active 3D Gizmo Drag
    if tool.gizmo_drag.is_some() {
        if !mouse_buttons.pressed(MouseButton::Left) {
            tool.snap_hover = None;
            if let Some(drag) = tool.gizmo_drag.take() {
                history.push_undo(drag.pre_snapshot);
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
                    if tool.mode == BottomToolMode::Sketch && (tool.snap_enabled || tool.snap_to_grid) {
                        let snap = compute_scene_snap(
                            cursor,
                            ray,
                            camera,
                            cam_gtf,
                            cam_fwd,
                            tool.snap_enabled,
                            grid_snap,
                            tool.sketch_draft.as_ref(),
                            Some(&sketch_cache),
                            &ignore_idx,
                            tool.editing_entity(),
                            &items.as_readonly(),
                            &display,
                            drag.gizmo_origin,
                        );
                        if matches!(
                            snap.kind,
                            SnapKind::Vertex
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
                    if tool.mode == BottomToolMode::Sketch && (tool.snap_enabled || tool.snap_to_grid) {
                        let snap = compute_scene_snap(
                            cursor,
                            ray,
                            camera,
                            cam_gtf,
                            cam_fwd,
                            tool.snap_enabled,
                            grid_snap,
                            tool.sketch_draft.as_ref(),
                            Some(&sketch_cache),
                            &ignore_idx,
                            tool.editing_entity(),
                            &items.as_readonly(),
                            &display,
                            drag.gizmo_origin,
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
                        sk.selection_focus = SketchSelectionFocus::Points;
                    }
                } else {
                    for (_, mut obj, tf, topo, _, _, _, _) in items.iter_mut() {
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
                    for (_, mut obj, _, _, _, _, _, _) in items.iter_mut() {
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

    let next_snap = if need_snap {
        let fallback_origin = tool
            .sketch_draft
            .as_ref()
            .and_then(|s| s.last_active_point.and_then(|i| s.data.points.get(i)))
            .map(|p| Vec3::from_array(*p))
            .unwrap_or(cam_state.pivot);
        Some(compute_scene_snap(
            cursor,
            ray,
            camera,
            cam_gtf,
            cam_fwd,
            tool.snap_enabled,
            grid_snap,
            tool.sketch_draft.as_ref(),
            Some(&sketch_cache),
            &[],
            tool.editing_entity(),
            &items.as_readonly(),
            &display,
            fallback_origin,
        ))
    } else {
        None
    };

    let gizmo_origin_opt = active_gizmo_origin(&tool, &items.as_readonly());
    let next_gizmo_hover = gizmo_origin_opt.and_then(|origin| {
        let px_w = world_per_pixel_at(
            origin,
            cam_pos,
            cam_fwd,
            cam_state.orthographic,
            cam_state.distance,
            win_h,
        );
        pick_gizmo_axis(cursor, origin, (px_w * 72.0).max(0.05), camera, cam_gtf)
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

    // 4. Fresh Left Click Handling (Bezier Handle with Alt support -> Knot Drag -> Eyedropper -> Gizmo -> Sketch / Select)
    let alt = keys.pressed(KeyCode::AltLeft) || keys.pressed(KeyCode::AltRight);
    let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
    if !mouse_buttons.just_pressed(MouseButton::Left) {
        return;
    }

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

    if !gizmo_axis_takes_priority
        && let Some((target, point_idx, is_out, anchor)) = hovered_bezier_handle
    {
        let items_ro = items.as_readonly();
        let pre_snapshot = capture_scene_snapshot_from_query(&items_ro, &tool);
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

    if !alt
        && next_gizmo_hover.is_none_or(|a| a == GizmoAxis::Center)
        && let Some((knot_target, knot_anchor)) = hovered_knot
    {
        let items_ro = items.as_readonly();
        let pre_snapshot = capture_scene_snapshot_from_query(&items_ro, &tool);
        tool.knot_drag = Some(KnotDragState {
            target: knot_target,
            anchor: knot_anchor,
            view_normal: cam_fwd,
            pre_snapshot,
        });
        redraw.write(RequestRedraw);
        return;
    }

    if alt {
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
            history.push_undo(capture_scene_snapshot_from_query(&items_ro, &tool));
            if let Some(ref mut sk) = tool.sketch_draft {
                sk.data.support = support_picked;
                sk.data.project_all_points();
                sk.eyedropper_active = false;
            }
            tool.push_toast(format!("Stuck sketch to {label}"), ShredderAccent::Green);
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
    if let (Some(axis), Some(origin)) = (next_gizmo_hover, gizmo_origin_opt)
        && (!direct_unselected_vert_hit || axis == GizmoAxis::Center)
        && let Some((centroid, baseline)) =
            compute_active_transform_baseline(&tool, &items.as_readonly())
    {
        let items_ro = items.as_readonly();
        let pre_snapshot = capture_scene_snapshot_from_query(&items_ro, &tool);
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
                let items_ro = items.as_readonly();
                let undo_snap = capture_scene_snapshot_from_query(&items_ro, &tool);
                let hit_pos = next_snap.map(|s| s.world_pos).unwrap_or(cam_state.pivot);
                history.push_undo(undo_snap);
                if let Some(ref mut sk) = tool.sketch_draft {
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
                    sk.selected_points = vec![idx];
                    sk.selected_group_ids.clear();
                    sk.selected_chain_ids.clear();
                    sk.selected_split_pieces.clear();
                    sk.selected_handle = None;
                    sk.last_active_point = Some(idx);
                    sk.selection_focus = SketchSelectionFocus::Points;
                }
                redraw.write(RequestRedraw);
            }
            SketchSubtool::Select => {
                // 1) Check Sketch vertices within 13px
                let hit_pt = tool.sketch_draft.as_ref().and_then(|sk| {
                    let mut best: Option<(f32, usize)> = None;
                    for (idx, arr) in sk.data.points.iter().enumerate() {
                        if let Some(sp) =
                            project_world_to_screen(camera, cam_gtf, Vec3::from_array(*arr))
                        {
                            let d = sp.distance(cursor);
                            if d <= 13.0 && best.is_none_or(|(bd, _)| d < bd) {
                                best = Some((d, idx));
                            }
                        }
                    }
                    best.map(|(_, i)| i)
                });
                if let Some(idx) = hit_pt {
                    if let Some(ref mut sk) = tool.sketch_draft {
                        sk.toggle_point_selection(idx, shift);
                    }
                    redraw.write(RequestRedraw);
                } else {
                    // 2) Clicking a curve selects its Curve Group (or merged Spline Chain)!
                    let hit_target = tool.sketch_draft.as_ref().and_then(|sk| {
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
                        let mut best: Option<(f32, HandleTarget)> = None;
                        for entry in sk.data.evaluated_segments_with_options(fallback_n, px_w, true) {
                            for w in entry.polyline.windows(2) {
                                if let (Some(sa), Some(sb)) = (
                                    project_world_to_screen(camera, cam_gtf, w[0]),
                                    project_world_to_screen(camera, cam_gtf, w[1]),
                                ) {
                                    let d = screen_distance_to_segment(cursor, sa, sb);
                                    if d <= 11.0 && best.is_none_or(|(bd, _)| d < bd) {
                                        best = Some((d, entry.target));
                                    }
                                }
                            }
                        }
                        best.map(|(_, tgt)| tgt)
                    });
                    if let Some(target) = hit_target {
                        if let Some(ref mut sk) = tool.sketch_draft {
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
        return;
    }

    // 4e. Normal Select mode: start Box Select marquee ONLY when click starts on empty background
    if tool.mode == BottomToolMode::Select {
        let mut hit_any = false;
        let gtf_list: Vec<(Entity, &CadSceneObject, Transform, &CadTopology)> = items
            .iter()
            .map(|(e, o, tf, topo, _, _, _, _)| (e, o, *tf, topo))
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
    snap_enabled: bool,
    grid_snap: Option<(u8, f32)>,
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
        (&c.sketch_snap_points, &c.sketch_seg_edges)
    } else {
        let mut pts_tmp: Vec<Vec3> = sketch_draft
            .map(|s| s.data.vec3_points())
            .unwrap_or_default();
        if let Some(sk) = sketch_draft {
            // Expose NURBS interior knots & Split edge markers as snappable vertices
            for seg in &sk.data.segments {
                if seg.effective_kind() == CurvePrimitiveKind::BSplineNurbs {
                    for (_, _, kp) in evaluate_nurbs_knot_points(&pts_tmp, seg) {
                        pts_tmp.push(kp);
                    }
                }
            }
            for (_, _, _, _, marker_wp) in sk.data.evaluate_split_mark_positions(-cam_fwd, 0.012) {
                pts_tmp.push(marker_wp);
            }
        }
        owned_pts = pts_tmp;
        owned_segs = sketch_draft
            .map(|s| {
                let mut edges = Vec::new();
                for poly in s.data.evaluated_segments(-cam_fwd) {
                    for w in poly.windows(2) {
                        edges.push([w[0], w[1]]);
                    }
                }
                edges
            })
            .unwrap_or_default();
        (&owned_pts, &owned_segs)
    };

    let mut scene_verts = Vec::new();
    let mut scene_edges = Vec::new();
    let mut scene_tris = Vec::new();

    for (e, obj, tf, topo, _, _, pl, _) in items.iter() {
        if !obj.visible || Some(e) == ignore_entity {
            continue;
        }
        let m = tf.to_matrix();
        let modes = effective_view_modes(obj, display);
        if let Some(p) = pl {
            scene_verts.push(p.effective_frame().0);
        }
        for &(vp, _) in &topo.vertices {
            scene_verts.push(m.transform_point3(vp));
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

    resolve_priority_snap_with_grid(
        cursor,
        ray,
        camera,
        cam_gtf,
        cam_fwd,
        snap_enabled,
        grid_snap,
        sketch_pts,
        ignore_sketch_pts,
        sketch_segs,
        &scene_verts,
        &scene_edges,
        &scene_tris,
        &support,
        fallback_origin,
    )
}

fn pick_plane_or_surface_support(
    ray: Ray3d,
    items: &Query<SceneSnapshotQueryItem<'_>>,
) -> Option<(SketchPlaneSupport, String)> {
    let mut best: Option<(f32, SketchPlaneSupport, String)> = None;
    for (_, obj, tf, topo, _, _, pl, _) in items.iter() {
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
    for (_, obj, tf, topo, _, _, _, _) in items.iter() {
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
    for (_, obj, tf, topo, _, _, _, _) in items.iter() {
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
    for (_, obj, tf, topo, _, _, pl, _) in items.iter() {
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
        .and_then(|e| items.get(e).ok().map(|(_, obj, _, _, _, _, _, _)| obj));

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
        draw_gizmo_arrow(
            &mut gizmos,
            o,
            n,
            (px_w * 54.0).max(0.05),
            primary_hover_c,
            false,
        );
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

        let constr_col = active_edge_col.with_alpha(0.42);
        let sel_curve_col = color32_to_srgba(lerp_color(pal.accent_primary, pal.text_primary, 0.35), 1.0);
        let sel_vert_col = Color::srgb(1.0, 0.56, 0.16);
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

        let draw_curves = active_modes.show_boundary_edges || sk.subtool == SketchSubtool::Draw;
        if draw_curves {
            for entry in &sketch_cache.eval_with_construction {
                let is_target_sel = match entry.target {
                    HandleTarget::Segment(gid) => {
                        sk.selected_group_ids.contains(&gid)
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
                    }
                    HandleTarget::Trim(tid) => {
                        sk.selection_focus == SketchSelectionFocus::Trim(tid)
                    }
                    HandleTarget::Blend(bid) => {
                        sk.selection_focus == SketchSelectionFocus::Blend(bid)
                    }
                };
                if entry.is_construction {
                    let draw_col = if is_target_sel { sel_curve_col } else { constr_col };
                    let dot_step = (sketch_px_w * 18.0).max(0.055);
                    let dot_len = (sketch_px_w * 2.5).max(0.008);
                    let mut arc_pos = 0.0_f32;
                    for w in entry.polyline.windows(2) {
                        let ab = w[1] - w[0];
                        let seg_len = ab.length();
                        if seg_len <= 1e-6 {
                            continue;
                        }
                        let dir = ab / seg_len;
                        let seg_end_arc = arc_pos + seg_len;
                        let first_k = (arc_pos / dot_step).floor().max(0.0) as usize;
                        let mut s = first_k as f32 * dot_step;
                        while s < seg_end_arc {
                            let local_start = (s - arc_pos).max(0.0);
                            let local_end = (s + dot_len - arc_pos).min(seg_len);
                            if local_end > local_start + 1e-6 {
                                draft_gizmos.line(
                                    w[0] + dir * local_start,
                                    w[0] + dir * local_end,
                                    draw_col,
                                );
                            }
                            s += dot_step;
                        }
                        arc_pos = seg_end_arc;
                    }
                } else {
                    let c = if is_target_sel { sel_curve_col } else { active_edge_col };
                    for w in entry.polyline.windows(2) {
                        draft_gizmos.line(w[0], w[1], c);
                    }
                }
            }
        }

        // Control cage wireframe when global/local Wireframe toggle is enabled
        if active_modes.show_wireframe_edges {
            for seg in &sk.data.segments {
                let ek = seg.effective_kind();
                if !matches!(
                    ek,
                    CurvePrimitiveKind::None
                        | CurvePrimitiveKind::Line
                        | CurvePrimitiveKind::Polyline
                ) {
                    let ctrl: Vec<Vec3> = seg
                        .point_indices
                        .iter()
                        .filter_map(|&i| pts.get(i).copied())
                        .collect();
                    for w in ctrl.windows(2) {
                        gizmos.line(w[0], w[1], soft_wire_c);
                    }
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
                let r = (px_w * size_px).max(0.008);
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
                    let dash_len = (sketch_px_w * 9.0).max(0.025);
                    let dash_step = (sketch_px_w * 15.0).max(0.045);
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
            let r = (px_w * if is_dragged { 6.2 } else { 4.8 }).max(0.008);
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
            for (e, obj, tf, _, _, sk_opt, _, _) in &items {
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
                        let r = (px_w * 4.4).max(0.009);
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
                let knob_r = (sketch_px_w * if is_sel_handle { 5.8 } else { 4.5 }).max(0.008);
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
            let is_sel = sk.selected_points.contains(&idx);
            let is_pinned = sk.data.is_point_pinned(idx);
            let col = if is_sel {
                sel_vert_col
            } else if is_pinned {
                primary_c
            } else {
                base_vert_col
            };
            let r = (px_w * if is_sel { base_vert_r + 2.2 } else { base_vert_r }).max(0.01);
            draw_screen_circle_3d(&mut gizmos, p, cam_right, cam_up, r, col);
            if is_pinned && !is_sel {
                draw_screen_circle_3d(
                    &mut gizmos,
                    p,
                    cam_right,
                    cam_up,
                    r * 1.35,
                    primary_c.with_alpha(0.75),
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
        let r = (px_w * 9.0).max(0.012);
        let col = if snap.is_origin {
            Color::srgb(1.0, 0.84, 0.16)
        } else {
            match snap.kind {
                SnapKind::Vertex => Color::srgb(0.22, 0.92, 0.45),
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
    if let Some(origin) = active_gizmo_origin(&tool, &items) {
        let px_w = world_per_pixel_at(
            origin,
            cam_pos,
            cam_fwd,
            cam_state.orthographic,
            cam_state.distance,
            win_h,
        );
        let axis_len = (px_w * 72.0).max(0.05);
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
    let ray_origin = ray.origin;
    let ray_dir = *ray.direction;

    let finalize_snap = |kind: SnapKind, wp: Vec3, sp: Pos2, is_origin: bool| -> SnapHit {
        if *support != SketchPlaneSupport::None3D {
            let proj = support.project_point(wp);
            if (proj - wp).length_squared() > 1e-6 {
                let p_sp = project_world_to_screen(camera, cam_gtf, proj).unwrap_or(sp);
                return SnapHit {
                    kind,
                    world_pos: proj,
                    screen_pos: p_sp,
                    is_origin,
                    source_pos: Some(wp),
                };
            }
        }
        SnapHit {
            kind,
            world_pos: wp,
            screen_pos: sp,
            is_origin,
            source_pos: None,
        }
    };

    if let Some((grid_plane_mode, grid_step)) = grid_snap {
        let (u_ax, v_ax, grid_n) = match grid_plane_mode {
            1 => (Vec3::X, Vec3::Z, Vec3::Y),
            2 => (Vec3::Y, Vec3::Z, Vec3::X),
            _ => (Vec3::X, Vec3::Y, Vec3::Z),
        };
        let raw_hit = ray_plane_intersection(ray_origin, ray_dir, Vec3::ZERO, grid_n)
            .or_else(|| support.ray_intersect(ray_origin, ray_dir))
            .unwrap_or(fallback_plane_origin);
        let u = raw_hit.dot(u_ax);
        let v = raw_hit.dot(v_ax);
        let step = grid_step.max(1e-5);
        let iu = (u / step).round() * step;
        let iv = (v / step).round() * step;

        let inter_pt = u_ax * iu + v_ax * iv;
        let u_line_pt = u_ax * iu + v_ax * v;
        let v_line_pt = u_ax * u + v_ax * iv;

        let inter_d = project_world_to_screen(camera, cam_gtf, inter_pt)
            .map(|sp| sp.distance(cursor))
            .unwrap_or(f32::INFINITY);
        let u_line_d = project_world_to_screen(camera, cam_gtf, u_line_pt)
            .map(|sp| sp.distance(cursor))
            .unwrap_or(f32::INFINITY);
        let v_line_d = project_world_to_screen(camera, cam_gtf, v_line_pt)
            .map(|sp| sp.distance(cursor))
            .unwrap_or(f32::INFINITY);

        let snapped_raw = if inter_d <= 15.0 {
            inter_pt
        } else if u_line_d <= 10.0 || v_line_d <= 10.0 {
            if u_line_d <= v_line_d {
                u_line_pt
            } else {
                v_line_pt
            }
        } else {
            inter_pt
        };
        let sp = project_world_to_screen(camera, cam_gtf, snapped_raw).unwrap_or(cursor);
        return finalize_snap(SnapKind::Grid, snapped_raw, sp, false);
    }

    if snap_enabled {
        let vertex_thresh_px = 15.0_f32;
        let mut best_v: Option<(f32, Vec3, Pos2, bool)> = None;

        // World Origin (0,0,0) gets vertex-tier priority
        if let Some(sp) = project_world_to_screen(camera, cam_gtf, Vec3::ZERO) {
            let d_px = sp.distance(cursor);
            if d_px <= vertex_thresh_px + 2.0 {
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

        // Plane / Curve Intersection snap when sketch is stuck to a plane:
        // 1) True 3D edge piercing points with the support plane (solving edge-projection offset!)
        // 2) In-plane 2D edge crossings between sketch edges and coplanar scene edges.
        if let Some((plane_o, u_ax, v_ax, plane_n)) = support.frame() {
            let int_thresh_px = 15.0_f32;
            let mut best_int: Option<(f32, Vec3, Pos2)> = None;
            let mut consider_int = |wp: Vec3| {
                if let Some(sp) = project_world_to_screen(camera, cam_gtf, wp) {
                    let d_px = sp.distance(cursor);
                    if d_px <= int_thresh_px && best_int.is_none_or(|(bd, _, _)| d_px < bd) {
                        best_int = Some((d_px, wp, sp));
                    }
                }
            };

            let near_pad_px = int_thresh_px + 4.0;
            let mut coplanar_scene_edges: Vec<(Vec3, Vec3)> = Vec::new();
            for &(a, b) in scene_edges {
                let da = (a - plane_o).dot(plane_n);
                let db = (b - plane_o).dot(plane_n);
                if da.abs() <= 1e-4 && db.abs() <= 1e-4 {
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

            // In-plane edge x edge intersections (spatially culled near cursor AABB)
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
                for &(b0, b1) in all_plane_edges.iter().skip(i + 1) {
                    let (bx0, by0) = to_2d(b0);
                    let (bx1, by1) = to_2d(b1);
                    let sbx = bx1 - bx0;
                    let sby = by1 - by0;
                    let denom = rax * sby - ray_v * sbx;
                    if denom.abs() <= 1e-5 {
                        continue;
                    }
                    let dx = bx0 - ax0;
                    let dy = by0 - ay0;
                    let t = (dx * sby - dy * sbx) / denom;
                    let u = (dx * ray_v - dy * rax) / denom;
                    if t > 0.005 && t < 0.995 && u > 0.005 && u < 0.995 {
                        consider_int(a0.lerp(a1, t));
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

        // Last active snap priority before fallback Plane: World Axes (X, Y, or Z)
        let axis_thresh_px = 10.0_f32;
        let plane_n = support.frame().map(|(_, _, _, n)| n);
        let mut best_a: Option<(f32, AxisDir, Vec3, Pos2)> = None;
        for (dir, axis_v) in [(AxisDir::X, Vec3::X), (AxisDir::Y, Vec3::Y), (AxisDir::Z, Vec3::Z)]
        {
            if let Some(n) = plane_n
                && axis_v.dot(n).abs() > 0.999
            {
                continue;
            }
            let (t_ray, t_ax) = closest_params_lines(ray_origin, ray_dir, Vec3::ZERO, axis_v);
            if t_ray > 0.05 {
                let wp = axis_v * t_ax.clamp(-500.0, 500.0);
                if let Some(sp) = project_world_to_screen(camera, cam_gtf, wp) {
                    let d = sp.distance(cursor);
                    if d <= axis_thresh_px && best_a.is_none_or(|(bd, _, _, _)| d < bd) {
                        best_a = Some((d, dir, wp, sp));
                    }
                }
            }
        }
        if let Some((_, dir, wp, sp)) = best_a {
            return finalize_snap(SnapKind::Axis(dir), wp, sp, false);
        }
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

        // Trigger 1: 2 endpoints (a1, b0) -> pure reference Blend (t_a=1.0, t_b=0.0)
        s.toggle_point_selection(a1, false);
        s.toggle_point_selection(b0, true);
        assert!(s.create_blend_from_selection(Vec3::Z).is_ok());
        assert_eq!(s.data.blends.len(), 1);
        assert_eq!(s.data.points.len(), 4);
        assert!((s.data.blends[0].t_a - 1.0).abs() < 1e-4);
        assert!((s.data.blends[0].t_b - 0.0).abs() < 1e-4);
        assert!(s.delete_active_selection().is_some());
        assert_eq!(s.data.blends.len(), 0);
        assert_eq!(s.data.points.len(), 4);
        assert_eq!(s.data.segments.len(), 2);

        // Trigger 2: 2 curves (ga, gb) -> identical pure reference Blend!
        s.select_group(ga, false);
        s.select_group(gb, true);
        assert!(s.create_blend_from_selection(Vec3::Z).is_ok());
        assert_eq!(s.data.blends.len(), 1);
        assert_eq!(s.data.points.len(), 4);
    }
}
