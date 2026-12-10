use bevy::{
    mesh::{Indices, PrimitiveTopology},
    prelude::*,
};
use serde::{Deserialize, Serialize};

use crate::viewport::CadTopology;

/// FreeCAD-inspired attachment mode for all-in-one datum plane creation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DatumPlaneAttachMode {
    #[default]
    Auto,
    OriginXY,
    OriginYZ,
    OriginXZ,
    ThroughPoint,
    NormalToEdge,
    ThroughLineAndPoint,
    ThreePoints,
    TangentToSurface,
    ByTwoEdges,
}

impl DatumPlaneAttachMode {
    pub const ALL: &'static [Self] = &[
        Self::Auto,
        Self::OriginXY,
        Self::OriginYZ,
        Self::OriginXZ,
        Self::ThroughPoint,
        Self::NormalToEdge,
        Self::ThroughLineAndPoint,
        Self::ThreePoints,
        Self::ByTwoEdges,
        Self::TangentToSurface,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto (Smart)",
            Self::OriginXY => "Origin XY",
            Self::OriginYZ => "Origin YZ",
            Self::OriginXZ => "Origin XZ",
            Self::ThroughPoint => "Through Point",
            Self::NormalToEdge => "Normal to Edge",
            Self::ThroughLineAndPoint => "Point + Edge",
            Self::ThreePoints => "Three Points",
            Self::ByTwoEdges => "Two Edges",
            Self::TangentToSurface => "Coplanar / Face",
        }
    }

    pub fn dropdown_labels() -> &'static [&'static str] {
        &[
            "Auto (Smart)",
            "Origin XY",
            "Origin YZ",
            "Origin XZ",
            "Through Point",
            "Normal to Edge",
            "Point + Edge",
            "Three Points",
            "Two Edges",
            "Coplanar / Face",
        ]
    }
}

/// Geometric reference picked from the 3D scene for datum plane attachment.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum PlaneReference {
    Point { label: String, pos: [f32; 3] },
    Edge { label: String, a: [f32; 3], b: [f32; 3] },
    Surface { label: String, origin: [f32; 3], normal: [f32; 3] },
}

impl PlaneReference {
    pub fn label(&self) -> &str {
        match self {
            Self::Point { label, .. }
            | Self::Edge { label, .. }
            | Self::Surface { label, .. } => label,
        }
    }

    pub fn kind_badge(&self) -> &'static str {
        match self {
            Self::Point { .. } => "Pt",
            Self::Edge { .. } => "Edge",
            Self::Surface { .. } => "Face",
        }
    }
}

/// CAD Datum Plane component attached cleanly to scene entities and serialized into `.shred`.
#[derive(Component, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DatumPlaneData {
    #[serde(default)]
    pub uid: u64,
    pub mode: DatumPlaneAttachMode,
    pub references: Vec<PlaneReference>,
    pub offset_local: [f32; 3],
    pub rotation_deg: [f32; 3],
    pub flip_normal: bool,
    pub size: [f32; 2],
}

impl Default for DatumPlaneData {
    fn default() -> Self {
        Self {
            uid: 0,
            mode: DatumPlaneAttachMode::Auto,
            references: Vec::new(),
            offset_local: [0.0, 0.0, 0.0],
            rotation_deg: [0.0, 0.0, 0.0],
            flip_normal: false,
            size: [6.0, 6.0],
        }
    }
}

impl DatumPlaneData {
    pub fn resolved_mode(&self) -> DatumPlaneAttachMode {
        if self.mode != DatumPlaneAttachMode::Auto {
            return self.mode;
        }
        infer_auto_attach_mode(&self.references)
    }

    /// Computes base `(origin, rotation)` from `references` + resolved attachment mode,
    /// before user offsets / local Euler tilts / normal flip.
    pub fn base_frame(&self) -> (Vec3, Quat) {
        let mode = self.resolved_mode();
        let mut pts: Vec<Vec3> = Vec::new();
        let mut edges: Vec<(Vec3, Vec3)> = Vec::new();
        let mut surfs: Vec<(Vec3, Vec3)> = Vec::new();

        for r in &self.references {
            match r {
                PlaneReference::Point { pos, .. } => pts.push(Vec3::from_array(*pos)),
                PlaneReference::Edge { a, b, .. } => edges.push((Vec3::from_array(*a), Vec3::from_array(*b))),
                PlaneReference::Surface { origin, normal, .. } => {
                    surfs.push((Vec3::from_array(*origin), Vec3::from_array(*normal)))
                }
            }
        }

        match mode {
            DatumPlaneAttachMode::OriginXY | DatumPlaneAttachMode::Auto => (Vec3::ZERO, Quat::IDENTITY),
            DatumPlaneAttachMode::OriginYZ => (Vec3::ZERO, rotation_from_normal_hint(Vec3::X, Vec3::Y)),
            DatumPlaneAttachMode::OriginXZ => (Vec3::ZERO, rotation_from_normal_hint(Vec3::NEG_Y, Vec3::X)),
            DatumPlaneAttachMode::ThroughPoint => {
                let p = pts.first().copied().unwrap_or(Vec3::ZERO);
                (p, Quat::IDENTITY)
            }
            DatumPlaneAttachMode::NormalToEdge => {
                if let Some(&(a, b)) = edges.first() {
                    let dir = (b - a).normalize_or_zero();
                    let n = if dir.length_squared() > 1e-6 { dir } else { Vec3::Z };
                    let origin = pts.first().copied().unwrap_or((a + b) * 0.5);
                    (origin, rotation_from_normal_hint(n, Vec3::Z))
                } else if pts.len() >= 2 {
                    let dir = (pts[1] - pts[0]).normalize_or_zero();
                    let n = if dir.length_squared() > 1e-6 { dir } else { Vec3::Z };
                    (pts[0], rotation_from_normal_hint(n, Vec3::Z))
                } else {
                    (Vec3::ZERO, Quat::IDENTITY)
                }
            }
            DatumPlaneAttachMode::ThroughLineAndPoint => {
                if let (Some(&p), Some(&(a, b))) = (pts.first(), edges.first()) {
                    let n = (a - p).cross(b - p).normalize_or_zero();
                    if n.length_squared() > 1e-6 {
                        let u = (b - a).normalize_or_zero();
                        (p, rotation_from_u_and_normal(u, n))
                    } else {
                        let dir = (b - a).normalize_or_zero();
                        ((a + b) * 0.5, rotation_from_normal_hint(dir, Vec3::Z))
                    }
                } else {
                    (Vec3::ZERO, Quat::IDENTITY)
                }
            }
            DatumPlaneAttachMode::ThreePoints => {
                if pts.len() >= 3 {
                    plane_from_three_points(pts[0], pts[1], pts[2])
                } else if let Some(&(a, b)) = edges.first()
                    && let Some(&p) = pts.first()
                {
                    plane_from_three_points(a, b, p)
                } else {
                    (Vec3::ZERO, Quat::IDENTITY)
                }
            }
            DatumPlaneAttachMode::ByTwoEdges => {
                if edges.len() >= 2 {
                    let (a0, b0) = edges[0];
                    let (a1, b1) = edges[1];
                    let d0 = (b0 - a0).normalize_or_zero();
                    let d1 = (b1 - a1).normalize_or_zero();
                    let n = d0.cross(d1).normalize_or_zero();
                    if n.length_squared() > 1e-6 {
                        (a0, rotation_from_u_and_normal(d0, n))
                    } else {
                        ((a0 + b0) * 0.5, rotation_from_normal_hint(Vec3::Z, d0))
                    }
                } else {
                    (Vec3::ZERO, Quat::IDENTITY)
                }
            }
            DatumPlaneAttachMode::TangentToSurface => {
                if let Some(&(orig, norm)) = surfs.first() {
                    let n = norm.normalize_or_zero();
                    let safe_n = if n.length_squared() > 1e-6 { n } else { Vec3::Z };
                    (orig, rotation_from_normal_hint(safe_n, Vec3::X))
                } else {
                    (Vec3::ZERO, Quat::IDENTITY)
                }
            }
        }
    }

    /// Final world-space `(origin, rotation)` applying local XYZ offset, Roll/Pitch/Yaw, and Flip.
    pub fn effective_frame(&self) -> (Vec3, Quat) {
        let (base_o, base_q) = self.base_frame();
        let off = Vec3::from_array(self.offset_local);
        let origin = base_o + base_q * off;

        let rx = self.rotation_deg[0].to_radians();
        let ry = self.rotation_deg[1].to_radians();
        let rz = self.rotation_deg[2].to_radians();
        let local_rot = Quat::from_euler(EulerRot::XYZ, rx, ry, rz);
        let mut rot = (base_q * local_rot).normalize();
        if self.flip_normal {
            rot = (rot * Quat::from_rotation_x(std::f32::consts::PI)).normalize();
        }
        (origin, rot)
    }

    pub fn world_axes(&self) -> (Vec3, Vec3, Vec3, Vec3) {
        let (origin, rot) = self.effective_frame();
        (
            origin,
            (rot * Vec3::X).normalize(),
            (rot * Vec3::Y).normalize(),
            (rot * Vec3::Z).normalize(),
        )
    }

    pub fn project_point(&self, world_pt: Vec3) -> Vec3 {
        let (o, _, _, n) = self.world_axes();
        world_pt - n * (world_pt - o).dot(n)
    }

    pub fn ray_intersect_bounded(&self, ray_origin: Vec3, ray_dir: Vec3) -> Option<f32> {
        let (o, u, v, n) = self.world_axes();
        let denom = ray_dir.dot(n);
        if denom.abs() < 1e-5 {
            return None;
        }
        let t = (o - ray_origin).dot(n) / denom;
        if t <= 1e-4 {
            return None;
        }
        let hit = ray_origin + ray_dir * t;
        let rel = hit - o;
        let hx = self.size[0].max(0.2) * 0.5;
        let hy = self.size[1].max(0.2) * 0.5;
        (rel.dot(u).abs() <= hx && rel.dot(v).abs() <= hy).then_some(t)
    }

    pub fn ray_intersect_infinite(&self, ray_origin: Vec3, ray_dir: Vec3) -> Option<Vec3> {
        let (o, _, _, n) = self.world_axes();
        let denom = ray_dir.dot(n);
        if denom.abs() < 1e-5 {
            return None;
        }
        let t = (o - ray_origin).dot(n) / denom;
        (t > 1e-4).then(|| ray_origin + ray_dir * t)
    }

    /// Builds a double-sided local-space quad `Mesh` matching `size` centered at origin on XY.
    pub fn build_local_quad_mesh(&self) -> Mesh {
        let hx = self.size[0].clamp(0.25, 200.0) * 0.5;
        let hy = self.size[1].clamp(0.25, 200.0) * 0.5;
        let positions = vec![
            [-hx, -hy, 0.0],
            [hx, -hy, 0.0],
            [hx, hy, 0.0],
            [-hx, hy, 0.0],
        ];
        let normals = vec![[0.0, 0.0, 1.0]; 4];
        let uvs = vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        let indices = Indices::U32(vec![0, 1, 2, 0, 2, 3]);

        let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, default());
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
        mesh.insert_indices(indices);
        mesh
    }

    pub fn build_topology(&self) -> CadTopology {
        let hx = self.size[0].clamp(0.25, 200.0) * 0.5;
        let hy = self.size[1].clamp(0.25, 200.0) * 0.5;
        let p0 = Vec3::new(-hx, -hy, 0.0);
        let p1 = Vec3::new(hx, -hy, 0.0);
        let p2 = Vec3::new(hx, hy, 0.0);
        let p3 = Vec3::new(-hx, hy, 0.0);
        let n = Vec3::Z;
        let boundary_edges = vec![
            (p0, p1, n),
            (p1, p2, n),
            (p2, p3, n),
            (p3, p0, n),
        ];
        // Clean axis crosshairs instead of a diagonal mesh seam.
        let wireframe_edges = vec![
            (Vec3::new(-hx, 0.0, 0.0), Vec3::new(hx, 0.0, 0.0), n),
            (Vec3::new(0.0, -hy, 0.0), Vec3::new(0.0, hy, 0.0), n),
        ];
        CadTopology {
            vertices: vec![(p0, n), (p1, n), (p2, n), (p3, n), (Vec3::ZERO, n)],
            wireframe_edges,
            boundary_edges,
            triangles: vec![[p0, p1, p2], [p0, p2, p3]],
            bounds_center: Vec3::ZERO,
            bounds_radius: (hx * hx + hy * hy).sqrt().max(0.5),
            vert_curvature: vec![[0.0, 0.0]; 5],
            source_mesh: Some(self.build_local_quad_mesh()),
        }
    }
}

pub fn infer_auto_attach_mode(refs: &[PlaneReference]) -> DatumPlaneAttachMode {
    let pts = refs
        .iter()
        .filter(|r| matches!(r, PlaneReference::Point { .. }))
        .count();
    let edges = refs
        .iter()
        .filter(|r| matches!(r, PlaneReference::Edge { .. }))
        .count();
    let surfs = refs
        .iter()
        .filter(|r| matches!(r, PlaneReference::Surface { .. }))
        .count();

    if surfs >= 1 && pts == 0 && edges == 0 {
        DatumPlaneAttachMode::TangentToSurface
    } else if pts >= 3 || (pts >= 1 && edges >= 1 && refs.len() >= 3) {
        DatumPlaneAttachMode::ThreePoints
    } else if pts >= 1 && edges >= 1 {
        DatumPlaneAttachMode::ThroughLineAndPoint
    } else if edges >= 2 {
        DatumPlaneAttachMode::ByTwoEdges
    } else if edges == 1 {
        DatumPlaneAttachMode::NormalToEdge
    } else if pts >= 2 {
        DatumPlaneAttachMode::NormalToEdge
    } else if pts == 1 {
        DatumPlaneAttachMode::ThroughPoint
    } else {
        DatumPlaneAttachMode::OriginXY
    }
}

fn plane_from_three_points(p0: Vec3, p1: Vec3, p2: Vec3) -> (Vec3, Quat) {
    let e1 = p1 - p0;
    let e2 = p2 - p0;
    let n = e1.cross(e2).normalize_or_zero();
    let origin = (p0 + p1 + p2) / 3.0;
    if n.length_squared() > 1e-6 {
        let u = e1.normalize_or_zero();
        (origin, rotation_from_u_and_normal(u, n))
    } else {
        let dir = e1.normalize_or_zero();
        (origin, rotation_from_normal_hint(dir, Vec3::Z))
    }
}

pub fn rotation_from_normal_hint(normal: Vec3, u_hint: Vec3) -> Quat {
    let z = if normal.length_squared() > 1e-8 {
        normal.normalize()
    } else {
        Vec3::Z
    };
    let candidate = if u_hint.length_squared() > 1e-8 {
        u_hint.normalize()
    } else {
        Vec3::X
    };
    let alt = if z.abs().dot(candidate) < 0.92 {
        candidate
    } else if z.abs().dot(Vec3::X) < 0.92 {
        Vec3::X
    } else {
        Vec3::Y
    };
    let x = alt.cross(z).normalize();
    let y = z.cross(x).normalize();
    Quat::from_mat3(&Mat3::from_cols(x, y, z)).normalize()
}

pub fn rotation_from_u_and_normal(u: Vec3, normal: Vec3) -> Quat {
    let z = if normal.length_squared() > 1e-8 {
        normal.normalize()
    } else {
        Vec3::Z
    };
    let proj_u = u - z * u.dot(z);
    if proj_u.length_squared() <= 1e-8 {
        return rotation_from_normal_hint(z, Vec3::X);
    }
    let x = proj_u.normalize();
    let y = z.cross(x).normalize();
    Quat::from_mat3(&Mat3::from_cols(x, y, z)).normalize()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_attach_infers_freecad_modes_and_frames() {
        let mut p = DatumPlaneData::default();
        assert_eq!(p.resolved_mode(), DatumPlaneAttachMode::OriginXY);

        p.references = vec![PlaneReference::Point {
            label: "V0".into(),
            pos: [2.0, -1.0, 3.0],
        }];
        assert_eq!(p.resolved_mode(), DatumPlaneAttachMode::ThroughPoint);
        let (o, _) = p.effective_frame();
        assert!((o - Vec3::new(2.0, -1.0, 3.0)).length() < 1e-5);

        p.references = vec![
            PlaneReference::Point {
                label: "P0".into(),
                pos: [0.0, 0.0, 2.0],
            },
            PlaneReference::Point {
                label: "P1".into(),
                pos: [4.0, 0.0, 2.0],
            },
            PlaneReference::Point {
                label: "P2".into(),
                pos: [0.0, 3.0, 2.0],
            },
        ];
        assert_eq!(p.resolved_mode(), DatumPlaneAttachMode::ThreePoints);
        let (o3, _, _, n3) = p.world_axes();
        assert!((o3.z - 2.0).abs() < 1e-4);
        assert!(n3.dot(Vec3::Z).abs() > 0.999);

        // Local offset along Z and normal flip behave cleanly
        p.offset_local = [0.0, 0.0, 1.5];
        p.flip_normal = true;
        let (o_off, _, _, n_flip) = p.world_axes();
        assert!((o_off.z - 3.5).abs() < 1e-4);
        assert!(n_flip.dot(n3) < -0.999);
    }

    #[test]
    fn ray_intersection_hits_bounded_datum_plane() {
        let p = DatumPlaneData {
            size: [4.0, 4.0],
            offset_local: [0.0, 0.0, 2.0],
            ..Default::default()
        };
        let t = p
            .ray_intersect_bounded(Vec3::new(1.0, 1.0, 6.0), Vec3::NEG_Z)
            .expect("ray should hit bounded plane");
        assert!((t - 4.0).abs() < 1e-4);
        assert!(p
            .ray_intersect_bounded(Vec3::new(10.0, 10.0, 6.0), Vec3::NEG_Z)
            .is_none());
    }
}
