//! SHREDDER Pure-Rust CAD, Vector, Font, STEP & Textured Mesh I/O + Surface Wrap Engine.
//!
//! Provides:
//! 1. **PNG / JPEG decoding** & **PNG encoding** (via `image`) for Reference Canvases & PBR textures.
//! 2. **SVG Path & Primitive Parser -> Fit-Point Bezier Sketch** (`CurvePrimitiveKind::BezierHandles`
//!    with exact preserved `in_offset` / `out_offset` handles).
//! 3. **Installed System Font Discovery & Text -> SVG -> Fit-Point Sketch** (using `ttf-parser`
//!    across Windows, macOS, and Linux font directories, with built-in vector fallback).
//! 4. **Textured Mesh Importer** for `.obj` (+ `.mtl` textures), `.gltf`, and `.glb` (embedded PBR).
//! 5. **Exploded STEP Importer** (ISO 10303-21 AP203/AP214 -> individual editable `CadSurfaceData`
//!    per topological face: B-Spline/NURBS, Plane, Cylinder, Cone, Sphere, Torus, Extrude, Revolve).
//! 6. **Multi-Format Textured Mesh Exporter** for `.obj` (+ `.mtl` + textures), binary `.stl`,
//!    `.glb` (embedded PNG PBR textures), and `.gltf` (+ `.bin` + full PNG PBR textures).
//! 7. **SolidWorks-style Datum Plane Wrap-Project Solver** smoothly wrapping an entire Datum Plane
//!    and all hosted sketches onto a curved surface with inward/outward normal `offset`.

use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
};

use bevy::{
    asset::RenderAssetUsages,
    mesh::{Indices, PrimitiveTopology},
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};
use serde::{Deserialize, Serialize};

use crate::{
    cad_plane::DatumPlaneData,
    cad_sketch::{
        BezierHandleMode, CurvePrimitiveKind, CurveSegment, PointBezierHandle, SketchData,
        SketchPlaneSupport,
    },
    cad_surface::{
        CadSurfaceData, ExactSurfaceEval, NurbsSurface, StepExportUnit, SurfaceRecipe,
        clamped_uniform_knots,
    },
    class_a_kernel::{DVec3, ExactNurbsCurve, TrimmedBoundaryEdge, VariationalBSplineSurface},
};

// ============================================================================
// 1. SHARED DATA TYPES (TEXTURES, MESHES, EXPORT FORMATS, FONTS)
// ============================================================================

/// Exportable 3D mesh file formats alongside STEP.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MeshExportFormat {
    #[default]
    Obj,
    Stl,
    Glb,
    Gltf,
}

impl MeshExportFormat {
    pub const ALL: [Self; 4] = [Self::Obj, Self::Stl, Self::Glb, Self::Gltf];

    pub const fn label(self) -> &'static str {
        match self {
            Self::Obj => "OBJ + MTL",
            Self::Stl => "STL (Binary)",
            Self::Glb => "GLB (Embedded)",
            Self::Gltf => "GLTF + Textures",
        }
    }

    pub const fn ext(self) -> &'static str {
        match self {
            Self::Obj => "obj",
            Self::Stl => "stl",
            Self::Glb => "glb",
            Self::Gltf => "gltf",
        }
    }
}

/// Embedded RGBA8 texture payload used by Reference Images, Imported Meshes, and Mesh Export.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EmbeddedTextureData {
    pub name: String,
    pub width: u32,
    pub height: u32,
    /// Compressed PNG bytes (compact for `.shred` archives & direct embedding in GLB/GLTF/OBJ).
    pub png_bytes: Vec<u8>,
}

impl EmbeddedTextureData {
    pub fn from_rgba(name: impl Into<String>, width: u32, height: u32, rgba: &[u8]) -> Option<Self> {
        let png_bytes = encode_rgba_to_png(width, height, rgba)?;
        Some(Self {
            name: name.into(),
            width,
            height,
            png_bytes,
        })
    }

    pub fn from_image_bytes(name: impl Into<String>, bytes: &[u8]) -> Option<Self> {
        let (w, h, rgba) = decode_image_rgba(bytes)?;
        Self::from_rgba(name, w, h, &rgba)
    }

    pub fn to_bevy_image(&self, is_srgb: bool) -> Option<Image> {
        let (w, h, rgba) = decode_image_rgba(&self.png_bytes)?;
        let fmt = if is_srgb {
            TextureFormat::Rgba8UnormSrgb
        } else {
            TextureFormat::Rgba8Unorm
        };
        Some(Image::new(
            Extent3d {
                width: w.max(1),
                height: h.max(1),
                depth_or_array_layers: 1,
            },
            TextureDimension::D2,
            rgba,
            fmt,
            RenderAssetUsages::MAIN_WORLD | RenderAssetUsages::RENDER_WORLD,
        ))
    }
}

/// Single primitive (mesh sub-part + PBR material) inside an imported or exported 3D mesh.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct MeshPrimitivePayload {
    pub name: String,
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    pub indices: Vec<u32>,
    pub base_color: [f32; 4],
    pub metallic: f32,
    pub roughness: f32,
    pub base_color_texture: Option<EmbeddedTextureData>,
    pub normal_texture: Option<EmbeddedTextureData>,
    pub metallic_roughness_texture: Option<EmbeddedTextureData>,
}

impl Default for MeshPrimitivePayload {
    fn default() -> Self {
        Self {
            name: "Part".to_owned(),
            positions: Vec::new(),
            normals: Vec::new(),
            uvs: Vec::new(),
            indices: Vec::new(),
            base_color: [0.82, 0.84, 0.88, 1.0],
            metallic: 0.08,
            roughness: 0.45,
            base_color_texture: None,
            normal_texture: None,
            metallic_roughness_texture: None,
        }
    }
}

impl MeshPrimitivePayload {
    pub fn to_bevy_mesh(&self) -> Mesh {
        let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, default());
        mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, self.positions.clone());
        let normals = if self.normals.len() == self.positions.len() {
            self.normals.clone()
        } else {
            compute_smooth_vertex_normals(&self.positions, &self.indices)
        };
        let uvs = if self.uvs.len() == self.positions.len() {
            self.uvs.clone()
        } else {
            vec![[0.0, 0.0]; self.positions.len()]
        };
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
        mesh.insert_indices(Indices::U32(self.indices.clone()));
        mesh
    }

    pub fn ensure_normals_and_uvs(&mut self) {
        if self.normals.len() != self.positions.len() {
            self.normals = compute_smooth_vertex_normals(&self.positions, &self.indices);
        }
        if self.uvs.len() != self.positions.len() {
            self.uvs = vec![[0.0, 0.0]; self.positions.len()];
        }
    }
}

/// Complete imported mesh payload (possibly multi-material/multi-primitive).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ImportedMeshPayload {
    pub source_format: String,
    pub primitives: Vec<MeshPrimitivePayload>,
}

/// Decodes PNG / JPEG / EXR / HDR bytes into `(width, height, rgba8)`.
pub fn decode_image_rgba(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let img = image::load_from_memory(bytes).ok()?;
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    if w == 0 || h == 0 {
        return None;
    }
    Some((w, h, rgba.into_raw()))
}

/// Encodes RGBA8 pixels to compact PNG bytes.
pub fn encode_rgba_to_png(width: u32, height: u32, rgba: &[u8]) -> Option<Vec<u8>> {
    if width == 0 || height == 0 || rgba.len() < (width as usize * height as usize * 4) {
        return None;
    }
    let img = image::RgbaImage::from_raw(width, height, rgba.to_vec())?;
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

pub fn compute_smooth_vertex_normals(positions: &[[f32; 3]], indices: &[u32]) -> Vec<[f32; 3]> {
    let mut accum = vec![Vec3::ZERO; positions.len()];
    for tri in indices.chunks_exact(3) {
        let (i0, i1, i2) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
        if i0 >= positions.len() || i1 >= positions.len() || i2 >= positions.len() {
            continue;
        }
        let a = Vec3::from_array(positions[i0]);
        let b = Vec3::from_array(positions[i1]);
        let c = Vec3::from_array(positions[i2]);
        let fnrm = (b - a).cross(c - a);
        if fnrm.length_squared() > 1e-12 {
            accum[i0] += fnrm;
            accum[i1] += fnrm;
            accum[i2] += fnrm;
        }
    }
    accum
        .into_iter()
        .map(|n| n.normalize_or(Vec3::Z).to_array())
        .collect()
}

// ============================================================================
// 2. SVG PARSER -> EXACT CUBIC BEZIER FIT-POINT SKETCH (`BezierHandles`)
// ============================================================================

/// A single 2D cubic Bezier segment `(p0, c1, c2, p3)`.
#[derive(Clone, Copy, Debug)]
pub struct CubicSeg2D {
    pub p0: [f32; 2],
    pub c1: [f32; 2],
    pub c2: [f32; 2],
    pub p3: [f32; 2],
}

/// A contiguous subpath of cubic Bezier segments.
#[derive(Clone, Debug)]
pub struct BezierSubpath2D {
    pub segments: Vec<CubicSeg2D>,
    pub closed: bool,
}

#[derive(Clone, Copy, Debug)]
struct Mat2D {
    a: f32,
    b: f32,
    c: f32,
    d: f32,
    e: f32,
    f: f32,
}

impl Default for Mat2D {
    fn default() -> Self {
        Self::identity()
    }
}

impl Mat2D {
    fn identity() -> Self {
        Self {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            e: 0.0,
            f: 0.0,
        }
    }

    fn mul(self, rhs: Self) -> Self {
        Self {
            a: self.a * rhs.a + self.c * rhs.b,
            b: self.b * rhs.a + self.d * rhs.b,
            c: self.a * rhs.c + self.c * rhs.d,
            d: self.b * rhs.c + self.d * rhs.d,
            e: self.a * rhs.e + self.c * rhs.f + self.e,
            f: self.b * rhs.e + self.d * rhs.f + self.f,
        }
    }

    fn apply(self, p: [f32; 2]) -> [f32; 2] {
        [
            self.a * p[0] + self.c * p[1] + self.e,
            self.b * p[0] + self.d * p[1] + self.f,
        ]
    }
}

fn parse_svg_transform(attr: &str) -> Mat2D {
    let mut m = Mat2D::identity();
    let s = attr.trim();
    let mut i = 0;
    let bytes = s.as_bytes();
    while i < bytes.len() {
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b',') {
            i += 1;
        }
        let name_start = i;
        while i < bytes.len() && bytes[i].is_ascii_alphabetic() {
            i += 1;
        }
        let name = s[name_start..i].to_ascii_lowercase();
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'(' {
            break;
        }
        i += 1;
        let args_start = i;
        while i < bytes.len() && bytes[i] != b')' {
            i += 1;
        }
        let args_str = &s[args_start..i.min(bytes.len())];
        if i < bytes.len() && bytes[i] == b')' {
            i += 1;
        }
        let nums = parse_svg_number_list(args_str);
        let step = match name.as_str() {
            "translate" if !nums.is_empty() => Mat2D {
                e: nums[0],
                f: nums.get(1).copied().unwrap_or(0.0),
                ..Mat2D::identity()
            },
            "scale" if !nums.is_empty() => {
                let sx = nums[0];
                let sy = nums.get(1).copied().unwrap_or(sx);
                Mat2D {
                    a: sx,
                    d: sy,
                    ..Mat2D::identity()
                }
            }
            "rotate" if !nums.is_empty() => {
                let rad = nums[0].to_radians();
                let (sin_a, cos_a) = rad.sin_cos();
                let rot = Mat2D {
                    a: cos_a,
                    b: sin_a,
                    c: -sin_a,
                    d: cos_a,
                    e: 0.0,
                    f: 0.0,
                };
                if nums.len() >= 3 {
                    let cx = nums[1];
                    let cy = nums[2];
                    Mat2D {
                        e: cx,
                        f: cy,
                        ..Mat2D::identity()
                    }
                    .mul(rot)
                    .mul(Mat2D {
                        e: -cx,
                        f: -cy,
                        ..Mat2D::identity()
                    })
                } else {
                    rot
                }
            }
            "matrix" if nums.len() >= 6 => Mat2D {
                a: nums[0],
                b: nums[1],
                c: nums[2],
                d: nums[3],
                e: nums[4],
                f: nums[5],
            },
            "skewx" if !nums.is_empty() => Mat2D {
                c: nums[0].to_radians().tan(),
                ..Mat2D::identity()
            },
            "skewy" if !nums.is_empty() => Mat2D {
                b: nums[0].to_radians().tan(),
                ..Mat2D::identity()
            },
            _ => Mat2D::identity(),
        };
        m = m.mul(step);
    }
    m
}

fn parse_svg_number_list(s: &str) -> Vec<f32> {
    let mut out = Vec::new();
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        while i < b.len()
            && !(b[i].is_ascii_digit() || b[i] == b'+' || b[i] == b'-' || b[i] == b'.')
        {
            i += 1;
        }
        if i >= b.len() {
            break;
        }
        let start = i;
        if b[i] == b'+' || b[i] == b'-' {
            i += 1;
        }
        let mut saw_dot = false;
        while i < b.len() {
            if b[i].is_ascii_digit() {
                i += 1;
            } else if b[i] == b'.' && !saw_dot {
                saw_dot = true;
                i += 1;
            } else {
                break;
            }
        }
        if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
            let exp_start = i;
            i += 1;
            if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
                i += 1;
            }
            let dig_start = i;
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
            }
            if i == dig_start {
                i = exp_start;
            }
        }
        if let Ok(v) = s[start..i].parse::<f32>()
            && v.is_finite()
        {
            out.push(v);
        } else if i == start {
            i += 1;
        }
    }
    out
}

/// Converts an SVG elliptical arc to 1..=4 exact cubic Bezier segments.
#[allow(clippy::too_many_arguments)]
fn svg_arc_to_cubics(
    p0: [f32; 2],
    mut rx: f32,
    mut ry: f32,
    x_rot_deg: f32,
    large_arc: bool,
    sweep: bool,
    p1: [f32; 2],
) -> Vec<CubicSeg2D> {
    let dx2 = (p0[0] - p1[0]) * 0.5;
    let dy2 = (p0[1] - p1[1]) * 0.5;
    if dx2 * dx2 + dy2 * dy2 < 1e-10 {
        return Vec::new();
    }
    rx = rx.abs();
    ry = ry.abs();
    if rx < 1e-5 || ry < 1e-5 {
        return vec![line_to_cubic(p0, p1)];
    }
    let phi = x_rot_deg.to_radians();
    let (sin_p, cos_p) = phi.sin_cos();
    let x1p = cos_p * dx2 + sin_p * dy2;
    let y1p = -sin_p * dx2 + cos_p * dy2;

    let lam = (x1p * x1p) / (rx * rx) + (y1p * y1p) / (ry * ry);
    if lam > 1.0 {
        let s = lam.sqrt();
        rx *= s;
        ry *= s;
    }

    let rx2 = rx * rx;
    let ry2 = ry * ry;
    let x1p2 = x1p * x1p;
    let y1p2 = y1p * y1p;
    let num = (rx2 * ry2 - rx2 * y1p2 - ry2 * x1p2).max(0.0);
    let den = (rx2 * y1p2 + ry2 * x1p2).max(1e-12);
    let sign = if large_arc == sweep { -1.0 } else { 1.0 };
    let coef = sign * (num / den).sqrt();
    let cxp = coef * (rx * y1p / ry);
    let cyp = coef * (-ry * x1p / rx);

    let cx = cos_p * cxp - sin_p * cyp + (p0[0] + p1[0]) * 0.5;
    let cy = sin_p * cxp + cos_p * cyp + (p0[1] + p1[1]) * 0.5;

    let vec_angle = |ux: f32, uy: f32, vx: f32, vy: f32| -> f32 {
        let dot = (ux * vx + uy * vy) / ((ux * ux + uy * uy).sqrt() * (vx * vx + vy * vy).sqrt()).max(1e-12);
        let ang = dot.clamp(-1.0, 1.0).acos();
        if ux * vy - uy * vx < 0.0 { -ang } else { ang }
    };

    let ux = (x1p - cxp) / rx;
    let uy = (y1p - cyp) / ry;
    let vx = (-x1p - cxp) / rx;
    let vy = (-y1p - cyp) / ry;
    let theta1 = vec_angle(1.0, 0.0, ux, uy);
    let mut dtheta = vec_angle(ux, uy, vx, vy);
    if !sweep && dtheta > 0.0 {
        dtheta -= std::f32::consts::TAU;
    } else if sweep && dtheta < 0.0 {
        dtheta += std::f32::consts::TAU;
    }

    let segs = ((dtheta.abs() / std::f32::consts::FRAC_PI_2).ceil() as usize).clamp(1, 8);
    let dt = dtheta / segs as f32;
    let alpha = (4.0 / 3.0) * (dt * 0.25).tan();

    let eval_pt = |th: f32| -> [f32; 2] {
        let (st, ct) = th.sin_cos();
        let ex = rx * ct;
        let ey = ry * st;
        [cx + cos_p * ex - sin_p * ey, cy + sin_p * ex + cos_p * ey]
    };
    let eval_tan = |th: f32| -> [f32; 2] {
        let (st, ct) = th.sin_cos();
        let ex = -rx * st;
        let ey = ry * ct;
        [cos_p * ex - sin_p * ey, sin_p * ex + cos_p * ey]
    };

    let mut out = Vec::with_capacity(segs);
    for k in 0..segs {
        let t0 = theta1 + k as f32 * dt;
        let t1 = t0 + dt;
        let a = if k == 0 { p0 } else { eval_pt(t0) };
        let b = if k + 1 == segs { p1 } else { eval_pt(t1) };
        let ta = eval_tan(t0);
        let tb = eval_tan(t1);
        out.push(CubicSeg2D {
            p0: a,
            c1: [a[0] + alpha * ta[0], a[1] + alpha * ta[1]],
            c2: [b[0] - alpha * tb[0], b[1] - alpha * tb[1]],
            p3: b,
        });
    }
    out
}

fn line_to_cubic(a: [f32; 2], b: [f32; 2]) -> CubicSeg2D {
    CubicSeg2D {
        p0: a,
        c1: [a[0] + (b[0] - a[0]) / 3.0, a[1] + (b[1] - a[1]) / 3.0],
        c2: [a[0] + (b[0] - a[0]) * (2.0 / 3.0), a[1] + (b[1] - a[1]) * (2.0 / 3.0)],
        p3: b,
    }
}

fn quad_to_cubic(p0: [f32; 2], q: [f32; 2], p2: [f32; 2]) -> CubicSeg2D {
    CubicSeg2D {
        p0,
        c1: [p0[0] + (2.0 / 3.0) * (q[0] - p0[0]), p0[1] + (2.0 / 3.0) * (q[1] - p0[1])],
        c2: [p2[0] + (2.0 / 3.0) * (q[0] - p2[0]), p2[1] + (2.0 / 3.0) * (q[1] - p2[1])],
        p3: p2,
    }
}

/// Parses an SVG `d="..."` path string into exact 2D cubic Bezier subpaths.
pub fn parse_svg_path_d(d: &str) -> Vec<BezierSubpath2D> {
    let b = d.as_bytes();
    let mut i = 0;
    let mut cmd = b'M';
    let mut cur = [0.0_f32, 0.0];
    let mut start = [0.0_f32, 0.0];
    let mut last_cubic_ctrl: Option<[f32; 2]> = None;
    let mut last_quad_ctrl: Option<[f32; 2]> = None;

    let mut subpaths: Vec<BezierSubpath2D> = Vec::new();
    let mut active_segs: Vec<CubicSeg2D> = Vec::new();

    let flush = |segs: &mut Vec<CubicSeg2D>, closed: bool, out: &mut Vec<BezierSubpath2D>| {
        if !segs.is_empty() {
            out.push(BezierSubpath2D {
                segments: std::mem::take(segs),
                closed,
            });
        }
    };

    let skip_sep = |idx: &mut usize| {
        while *idx < b.len() && (b[*idx].is_ascii_whitespace() || b[*idx] == b',') {
            *idx += 1;
        }
    };

    let read_num = |idx: &mut usize| -> Option<f32> {
        skip_sep(idx);
        if *idx >= b.len() {
            return None;
        }
        let s0 = *idx;
        if b[*idx] == b'+' || b[*idx] == b'-' {
            *idx += 1;
        }
        let mut saw_dot = false;
        let mut saw_dig = false;
        while *idx < b.len() {
            if b[*idx].is_ascii_digit() {
                saw_dig = true;
                *idx += 1;
            } else if b[*idx] == b'.' && !saw_dot {
                saw_dot = true;
                *idx += 1;
            } else {
                break;
            }
        }
        if !saw_dig {
            *idx = s0;
            return None;
        }
        if *idx < b.len() && (b[*idx] == b'e' || b[*idx] == b'E') {
            let e0 = *idx;
            *idx += 1;
            if *idx < b.len() && (b[*idx] == b'+' || b[*idx] == b'-') {
                *idx += 1;
            }
            let d0 = *idx;
            while *idx < b.len() && b[*idx].is_ascii_digit() {
                *idx += 1;
            }
            if *idx == d0 {
                *idx = e0;
            }
        }
        d[s0..*idx].parse::<f32>().ok().filter(|v| v.is_finite())
    };

    let read_flag = |idx: &mut usize| -> Option<bool> {
        skip_sep(idx);
        if *idx >= b.len() {
            return None;
        }
        match b[*idx] {
            b'0' => {
                *idx += 1;
                Some(false)
            }
            b'1' => {
                *idx += 1;
                Some(true)
            }
            _ => None,
        }
    };

    while i < b.len() {
        skip_sep(&mut i);
        if i >= b.len() {
            break;
        }
        if b[i].is_ascii_alphabetic() {
            cmd = b[i];
            i += 1;
        }
        match cmd {
            b'M' | b'm' => {
                let Some(x) = read_num(&mut i) else { break };
                let Some(y) = read_num(&mut i) else { break };
                flush(&mut active_segs, false, &mut subpaths);
                cur = if cmd == b'm' {
                    [cur[0] + x, cur[1] + y]
                } else {
                    [x, y]
                };
                start = cur;
                last_cubic_ctrl = None;
                last_quad_ctrl = None;
                cmd = if cmd == b'm' { b'l' } else { b'L' };
            }
            b'L' | b'l' => {
                let Some(x) = read_num(&mut i) else { break };
                let Some(y) = read_num(&mut i) else { break };
                let next = if cmd == b'l' {
                    [cur[0] + x, cur[1] + y]
                } else {
                    [x, y]
                };
                if (next[0] - cur[0]).hypot(next[1] - cur[1]) > 1e-6 {
                    active_segs.push(line_to_cubic(cur, next));
                }
                cur = next;
                last_cubic_ctrl = None;
                last_quad_ctrl = None;
            }
            b'H' | b'h' => {
                let Some(x) = read_num(&mut i) else { break };
                let next = [if cmd == b'h' { cur[0] + x } else { x }, cur[1]];
                if (next[0] - cur[0]).abs() > 1e-6 {
                    active_segs.push(line_to_cubic(cur, next));
                }
                cur = next;
                last_cubic_ctrl = None;
                last_quad_ctrl = None;
            }
            b'V' | b'v' => {
                let Some(y) = read_num(&mut i) else { break };
                let next = [cur[0], if cmd == b'v' { cur[1] + y } else { y }];
                if (next[1] - cur[1]).abs() > 1e-6 {
                    active_segs.push(line_to_cubic(cur, next));
                }
                cur = next;
                last_cubic_ctrl = None;
                last_quad_ctrl = None;
            }
            b'C' | b'c' => {
                let (Some(x1), Some(y1), Some(x2), Some(y2), Some(x), Some(y)) = (
                    read_num(&mut i),
                    read_num(&mut i),
                    read_num(&mut i),
                    read_num(&mut i),
                    read_num(&mut i),
                    read_num(&mut i),
                ) else {
                    break;
                };
                let (c1, c2, next) = if cmd == b'c' {
                    (
                        [cur[0] + x1, cur[1] + y1],
                        [cur[0] + x2, cur[1] + y2],
                        [cur[0] + x, cur[1] + y],
                    )
                } else {
                    ([x1, y1], [x2, y2], [x, y])
                };
                active_segs.push(CubicSeg2D {
                    p0: cur,
                    c1,
                    c2,
                    p3: next,
                });
                cur = next;
                last_cubic_ctrl = Some(c2);
                last_quad_ctrl = None;
            }
            b'S' | b's' => {
                let (Some(x2), Some(y2), Some(x), Some(y)) = (
                    read_num(&mut i),
                    read_num(&mut i),
                    read_num(&mut i),
                    read_num(&mut i),
                ) else {
                    break;
                };
                let c1 = if let Some(prev) = last_cubic_ctrl {
                    [2.0 * cur[0] - prev[0], 2.0 * cur[1] - prev[1]]
                } else {
                    cur
                };
                let (c2, next) = if cmd == b's' {
                    ([cur[0] + x2, cur[1] + y2], [cur[0] + x, cur[1] + y])
                } else {
                    ([x2, y2], [x, y])
                };
                active_segs.push(CubicSeg2D {
                    p0: cur,
                    c1,
                    c2,
                    p3: next,
                });
                cur = next;
                last_cubic_ctrl = Some(c2);
                last_quad_ctrl = None;
            }
            b'Q' | b'q' => {
                let (Some(x1), Some(y1), Some(x), Some(y)) = (
                    read_num(&mut i),
                    read_num(&mut i),
                    read_num(&mut i),
                    read_num(&mut i),
                ) else {
                    break;
                };
                let (q, next) = if cmd == b'q' {
                    ([cur[0] + x1, cur[1] + y1], [cur[0] + x, cur[1] + y])
                } else {
                    ([x1, y1], [x, y])
                };
                active_segs.push(quad_to_cubic(cur, q, next));
                cur = next;
                last_quad_ctrl = Some(q);
                last_cubic_ctrl = None;
            }
            b'T' | b't' => {
                let (Some(x), Some(y)) = (read_num(&mut i), read_num(&mut i)) else {
                    break;
                };
                let q = if let Some(prev) = last_quad_ctrl {
                    [2.0 * cur[0] - prev[0], 2.0 * cur[1] - prev[1]]
                } else {
                    cur
                };
                let next = if cmd == b't' {
                    [cur[0] + x, cur[1] + y]
                } else {
                    [x, y]
                };
                active_segs.push(quad_to_cubic(cur, q, next));
                cur = next;
                last_quad_ctrl = Some(q);
                last_cubic_ctrl = None;
            }
            b'A' | b'a' => {
                let (
                    Some(rx),
                    Some(ry),
                    Some(rot),
                    Some(large_arc),
                    Some(sweep),
                    Some(x),
                    Some(y),
                ) = (
                    read_num(&mut i),
                    read_num(&mut i),
                    read_num(&mut i),
                    read_flag(&mut i),
                    read_flag(&mut i),
                    read_num(&mut i),
                    read_num(&mut i),
                ) else {
                    break;
                };
                let next = if cmd == b'a' {
                    [cur[0] + x, cur[1] + y]
                } else {
                    [x, y]
                };
                active_segs.extend(svg_arc_to_cubics(cur, rx, ry, rot, large_arc, sweep, next));
                cur = next;
                last_cubic_ctrl = None;
                last_quad_ctrl = None;
            }
            b'Z' | b'z' => {
                if (start[0] - cur[0]).hypot(start[1] - cur[1]) > 1e-5 {
                    active_segs.push(line_to_cubic(cur, start));
                }
                cur = start;
                flush(&mut active_segs, true, &mut subpaths);
                last_cubic_ctrl = None;
                last_quad_ctrl = None;
            }
            _ => {
                i += 1;
            }
        }
    }
    flush(&mut active_segs, false, &mut subpaths);
    subpaths
}

fn extract_xml_attr(tag: &str, attr_name: &str) -> Option<String> {
    let lower = tag.to_ascii_lowercase();
    let needle_eq = format!("{}=", attr_name.to_ascii_lowercase());
    let mut search_from = 0;
    while let Some(pos) = lower[search_from..].find(&needle_eq) {
        let abs = search_from + pos;
        let prev_ok = abs == 0
            || lower.as_bytes()[abs - 1].is_ascii_whitespace()
            || lower.as_bytes()[abs - 1] == b'<';
        if !prev_ok {
            search_from = abs + 1;
            continue;
        }
        let mut j = abs + needle_eq.len();
        let bytes = tag.as_bytes();
        while j < bytes.len() && bytes[j].is_ascii_whitespace() {
            j += 1;
        }
        if j >= bytes.len() {
            return None;
        }
        let quote = bytes[j];
        if quote == b'"' || quote == b'\'' {
            j += 1;
            let start = j;
            while j < bytes.len() && bytes[j] != quote {
                j += 1;
            }
            return Some(tag[start..j.min(bytes.len())].to_owned());
        }
        search_from = abs + 1;
    }
    None
}

fn parse_svg_len(val: Option<String>) -> Option<f32> {
    let s = val?;
    parse_svg_number_list(&s).into_iter().next()
}

/// Extracts all vector shapes from an SVG XML string as 2D cubic Bezier subpaths (Y-up).
pub fn parse_svg_to_bezier_subpaths(svg_text: &str) -> Vec<BezierSubpath2D> {
    let mut subpaths: Vec<BezierSubpath2D> = Vec::new();
    let mut transform_stack: Vec<Mat2D> = vec![Mat2D::identity()];

    let bytes = svg_text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let Some(lt) = svg_text[i..].find('<') else { break };
        i += lt;
        if svg_text[i..].starts_with("<!--") {
            if let Some(end) = svg_text[i..].find("-->") {
                i += end + 3;
                continue;
            }
            break;
        }
        let Some(gt) = svg_text[i..].find('>') else { break };
        let tag_body = &svg_text[i + 1..i + gt];
        i += gt + 1;

        let trimmed = tag_body.trim();
        if trimmed.is_empty() || trimmed.starts_with('?') || trimmed.starts_with('!') {
            continue;
        }
        if let Some(closing) = trimmed.strip_prefix('/') {
            let close_name = closing
                .split_whitespace()
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            if matches!(close_name.as_str(), "g" | "svg") && transform_stack.len() > 1 {
                transform_stack.pop();
            }
            continue;
        }
        let self_closing = trimmed.ends_with('/');
        let tag_clean = trimmed.trim_end_matches('/').trim();
        let tag_name = tag_clean
            .split(|c: char| c.is_ascii_whitespace() || c == '/')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();

        let parent_m = *transform_stack.last().unwrap_or(&Mat2D::identity());
        let local_m = extract_xml_attr(tag_clean, "transform")
            .map(|t| parse_svg_transform(&t))
            .unwrap_or_else(Mat2D::identity);
        let cur_m = parent_m.mul(local_m);

        if matches!(tag_name.as_str(), "g" | "svg") && !self_closing {
            transform_stack.push(cur_m);
        }

        let mut local_subs: Vec<BezierSubpath2D> = Vec::new();
        match tag_name.as_str() {
            "path" => {
                if let Some(d_attr) = extract_xml_attr(tag_clean, "d") {
                    local_subs = parse_svg_path_d(&d_attr);
                }
            }
            "rect" => {
                let x = parse_svg_len(extract_xml_attr(tag_clean, "x")).unwrap_or(0.0);
                let y = parse_svg_len(extract_xml_attr(tag_clean, "y")).unwrap_or(0.0);
                let w = parse_svg_len(extract_xml_attr(tag_clean, "width")).unwrap_or(0.0);
                let h = parse_svg_len(extract_xml_attr(tag_clean, "height")).unwrap_or(0.0);
                if w > 1e-5 && h > 1e-5 {
                    let p0 = [x, y];
                    let p1 = [x + w, y];
                    let p2 = [x + w, y + h];
                    let p3 = [x, y + h];
                    local_subs.push(BezierSubpath2D {
                        segments: vec![
                            line_to_cubic(p0, p1),
                            line_to_cubic(p1, p2),
                            line_to_cubic(p2, p3),
                            line_to_cubic(p3, p0),
                        ],
                        closed: true,
                    });
                }
            }
            "circle" | "ellipse" => {
                let cx = parse_svg_len(extract_xml_attr(tag_clean, "cx")).unwrap_or(0.0);
                let cy = parse_svg_len(extract_xml_attr(tag_clean, "cy")).unwrap_or(0.0);
                let (rx, ry) = if tag_name == "circle" {
                    let r = parse_svg_len(extract_xml_attr(tag_clean, "r")).unwrap_or(0.0);
                    (r, r)
                } else {
                    (
                        parse_svg_len(extract_xml_attr(tag_clean, "rx")).unwrap_or(0.0),
                        parse_svg_len(extract_xml_attr(tag_clean, "ry")).unwrap_or(0.0),
                    )
                };
                if rx > 1e-5 && ry > 1e-5 {
                    let k = 0.552_284_8_f32;
                    let kx = rx * k;
                    let ky = ry * k;
                    let e = [cx + rx, cy];
                    let s = [cx, cy + ry];
                    let w = [cx - rx, cy];
                    let n = [cx, cy - ry];
                    local_subs.push(BezierSubpath2D {
                        segments: vec![
                            CubicSeg2D {
                                p0: e,
                                c1: [cx + rx, cy + ky],
                                c2: [cx + kx, cy + ry],
                                p3: s,
                            },
                            CubicSeg2D {
                                p0: s,
                                c1: [cx - kx, cy + ry],
                                c2: [cx - rx, cy + ky],
                                p3: w,
                            },
                            CubicSeg2D {
                                p0: w,
                                c1: [cx - rx, cy - ky],
                                c2: [cx - kx, cy - ry],
                                p3: n,
                            },
                            CubicSeg2D {
                                p0: n,
                                c1: [cx + kx, cy - ry],
                                c2: [cx + rx, cy - ky],
                                p3: e,
                            },
                        ],
                        closed: true,
                    });
                }
            }
            "line" => {
                let x1 = parse_svg_len(extract_xml_attr(tag_clean, "x1")).unwrap_or(0.0);
                let y1 = parse_svg_len(extract_xml_attr(tag_clean, "y1")).unwrap_or(0.0);
                let x2 = parse_svg_len(extract_xml_attr(tag_clean, "x2")).unwrap_or(0.0);
                let y2 = parse_svg_len(extract_xml_attr(tag_clean, "y2")).unwrap_or(0.0);
                if (x2 - x1).hypot(y2 - y1) > 1e-5 {
                    local_subs.push(BezierSubpath2D {
                        segments: vec![line_to_cubic([x1, y1], [x2, y2])],
                        closed: false,
                    });
                }
            }
            "polyline" | "polygon" => {
                if let Some(pts_attr) = extract_xml_attr(tag_clean, "points") {
                    let nums = parse_svg_number_list(&pts_attr);
                    let pts: Vec<[f32; 2]> = nums.chunks_exact(2).map(|c| [c[0], c[1]]).collect();
                    if pts.len() >= 2 {
                        let closed = tag_name == "polygon";
                        let mut segs = Vec::new();
                        for w in pts.windows(2) {
                            segs.push(line_to_cubic(w[0], w[1]));
                        }
                        if closed && (pts[0][0] - pts[pts.len() - 1][0]).hypot(pts[0][1] - pts[pts.len() - 1][1]) > 1e-5 {
                            segs.push(line_to_cubic(*pts.last().unwrap(), pts[0]));
                        }
                        local_subs.push(BezierSubpath2D {
                            segments: segs,
                            closed,
                        });
                    }
                }
            }
            _ => {}
        }

        for mut sp in local_subs {
            for seg in &mut sp.segments {
                seg.p0 = cur_m.apply(seg.p0);
                seg.c1 = cur_m.apply(seg.c1);
                seg.c2 = cur_m.apply(seg.c2);
                seg.p3 = cur_m.apply(seg.p3);
            }
            subpaths.push(sp);
        }
    }

    // Flip SVG Y-down into CAD Y-up
    for sp in &mut subpaths {
        for seg in &mut sp.segments {
            seg.p0[1] = -seg.p0[1];
            seg.c1[1] = -seg.c1[1];
            seg.c2[1] = -seg.c2[1];
            seg.p3[1] = -seg.p3[1];
        }
    }
    subpaths
}

/// Appends parsed 2D cubic Bezier subpaths directly into a `SketchData` as native
/// `CurvePrimitiveKind::BezierHandles` fit-point curves with exact `in_offset`/`out_offset` handles.
/// Returns the number of curve groups appended.
pub fn append_bezier_subpaths_to_sketch(
    sketch: &mut SketchData,
    subpaths: &[BezierSubpath2D],
    origin: Vec3,
    u_axis: Vec3,
    v_axis: Vec3,
    scale: f32,
    center_to_origin: bool,
) -> usize {
    if subpaths.is_empty() {
        return 0;
    }
    let mut min_x = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for sp in subpaths {
        for seg in &sp.segments {
            for p in [seg.p0, seg.c1, seg.c2, seg.p3] {
                min_x = min_x.min(p[0]);
                max_x = max_x.max(p[0]);
                min_y = min_y.min(p[1]);
                max_y = max_y.max(p[1]);
            }
        }
    }
    if !min_x.is_finite() {
        return 0;
    }
    let cx = if center_to_origin { 0.5 * (min_x + max_x) } else { 0.0 };
    let cy = if center_to_origin { 0.5 * (min_y + max_y) } else { 0.0 };

    let to_world = |p: [f32; 2]| -> Vec3 {
        origin + u_axis * ((p[0] - cx) * scale) + v_axis * ((p[1] - cy) * scale)
    };

    let mut added_groups = 0usize;
    for sp in subpaths {
        if sp.segments.is_empty() {
            continue;
        }
        let n_seg = sp.segments.len();
        let closed = sp.closed && n_seg >= 2;
        let mut pt_indices: Vec<usize> = Vec::with_capacity(n_seg + 1);
        let mut handles: Vec<PointBezierHandle> = Vec::with_capacity(n_seg + 1);

        if closed {
            for k in 0..n_seg {
                let seg = sp.segments[k];
                let prev = sp.segments[(k + n_seg - 1) % n_seg];
                let p_w = to_world(seg.p0);
                let out_w = to_world(seg.c1) - p_w;
                let in_w = to_world(prev.c2) - p_w;
                let pidx = sketch.add_point(p_w);
                pt_indices.push(pidx);
                handles.push(PointBezierHandle {
                    point_idx: pidx,
                    mode: BezierHandleMode::Free,
                    in_offset: in_w.to_array(),
                    out_offset: out_w.to_array(),
                });
            }
        } else {
            // Open path: N+1 fit points
            for k in 0..=n_seg {
                let p_2d = if k < n_seg {
                    sp.segments[k].p0
                } else {
                    sp.segments[n_seg - 1].p3
                };
                let p_w = to_world(p_2d);
                let in_w = if k > 0 {
                    to_world(sp.segments[k - 1].c2) - p_w
                } else {
                    Vec3::ZERO
                };
                let out_w = if k < n_seg {
                    to_world(sp.segments[k].c1) - p_w
                } else {
                    Vec3::ZERO
                };
                let pidx = sketch.add_point(p_w);
                pt_indices.push(pidx);
                handles.push(PointBezierHandle {
                    point_idx: pidx,
                    mode: BezierHandleMode::Free,
                    in_offset: in_w.to_array(),
                    out_offset: out_w.to_array(),
                });
            }
        }

        if pt_indices.len() >= 2 {
            let id = sketch.alloc_id();
            let weights = vec![1.0; pt_indices.len()];
            sketch.segments.push(CurveSegment {
                id,
                kind: CurvePrimitiveKind::BezierHandles,
                point_indices: pt_indices,
                closed,
                is_construction: false,
                weights,
                bezier_degree: 3,
                nurbs_degree: 3,
                auto_degree: false,
                nurbs_knots: Vec::new(),
                handles,
                plane_normal: Some(u_axis.cross(v_axis).normalize_or(Vec3::Z).to_array()),
                expanded: false,
            });
            added_groups += 1;
        }
    }
    added_groups
}

/// Imports an entire SVG file string into a fresh `SketchData` scaled to `target_max_extent_m` meters.
pub fn import_svg_to_fitpoint_sketch(
    svg_text: &str,
    target_max_extent_m: f32,
) -> Option<SketchData> {
    let subpaths = parse_svg_to_bezier_subpaths(svg_text);
    if subpaths.is_empty() {
        return None;
    }
    let mut min_x = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for sp in &subpaths {
        for seg in &sp.segments {
            for p in [seg.p0, seg.c1, seg.c2, seg.p3] {
                min_x = min_x.min(p[0]);
                max_x = max_x.max(p[0]);
                min_y = min_y.min(p[1]);
                max_y = max_y.max(p[1]);
            }
        }
    }
    let span = (max_x - min_x).max(max_y - min_y).max(1e-4);
    let scale = target_max_extent_m.max(0.05) / span;
    let mut sketch = SketchData {
        support: SketchPlaneSupport::XY,
        ..Default::default()
    };
    let count = append_bezier_subpaths_to_sketch(
        &mut sketch,
        &subpaths,
        Vec3::ZERO,
        Vec3::X,
        Vec3::Y,
        scale,
        true,
    );
    (count > 0).then_some(sketch)
}

// ============================================================================
// 3. COMPUTER-INSTALLED SYSTEM FONT DISCOVERY & TEXT -> SVG -> FIT-POINT SKETCH
// ============================================================================

/// Discovered font installed on the user's computer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SystemFontEntry {
    pub display_name: String,
    pub family: String,
    pub style: String,
    pub path: PathBuf,
    pub face_index: u32,
}

/// Scans standard Windows / macOS / Linux system font folders and returns sorted installed fonts.
pub fn discover_system_fonts() -> Vec<SystemFontEntry> {
    #[cfg(target_arch = "wasm32")]
    {
        return Vec::new();
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let mut dirs: Vec<PathBuf> = Vec::new();
        #[cfg(target_os = "windows")]
        {
            dirs.push(PathBuf::from(r"C:\Windows\Fonts"));
            if let Ok(local) = std::env::var("LOCALAPPDATA") {
                dirs.push(PathBuf::from(local).join("Microsoft").join("Windows").join("Fonts"));
            }
        }
        #[cfg(target_os = "macos")]
        {
            dirs.push(PathBuf::from("/System/Library/Fonts"));
            dirs.push(PathBuf::from("/Library/Fonts"));
            if let Ok(home) = std::env::var("HOME") {
                dirs.push(PathBuf::from(home).join("Library").join("Fonts"));
            }
        }
        #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
        {
            dirs.push(PathBuf::from("/usr/share/fonts"));
            dirs.push(PathBuf::from("/usr/local/share/fonts"));
            dirs.push(PathBuf::from("/run/host/fonts"));
            dirs.push(PathBuf::from("/run/host/user-fonts"));
            if let Ok(home) = std::env::var("HOME") {
                let h = PathBuf::from(home);
                dirs.push(h.join(".local").join("share").join("fonts"));
                dirs.push(h.join(".fonts"));
            }
        }

        let mut font_files: Vec<PathBuf> = Vec::new();
        let mut stack = dirs;
        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for ent in entries.flatten() {
                let p = ent.path();
                if p.is_dir() {
                    if stack.len() < 128 {
                        stack.push(p);
                    }
                } else if let Some(ext) = p.extension().and_then(|e| e.to_str()) {
                    let e = ext.to_ascii_lowercase();
                    if matches!(e.as_str(), "ttf" | "otf" | "ttc") {
                        font_files.push(p);
                    }
                }
            }
        }

        let mut seen: BTreeMap<String, SystemFontEntry> = BTreeMap::new();
        for path in font_files.into_iter().take(800) {
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            let n_faces = ttf_parser::fonts_in_collection(&bytes).unwrap_or(1).min(4);
            for face_index in 0..n_faces {
                let Ok(face) = ttf_parser::Face::parse(&bytes, face_index) else {
                    continue;
                };
                if face.number_of_glyphs() == 0 {
                    continue;
                }
                let mut family = String::new();
                let mut style = String::new();
                for name in face.names() {
                    if !name.is_unicode() {
                        continue;
                    }
                    let Some(txt) = name.to_string() else {
                        continue;
                    };
                    if name.name_id == ttf_parser::name_id::FAMILY && family.is_empty() {
                        family = txt;
                    } else if name.name_id == ttf_parser::name_id::SUBFAMILY && style.is_empty() {
                        style = txt;
                    }
                }
                if family.is_empty() {
                    family = path
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("Font")
                        .to_owned();
                }
                let display_name = if style.is_empty() || style.eq_ignore_ascii_case("Regular") {
                    family.clone()
                } else {
                    format!("{family} ({style})")
                };
                let key = display_name.to_ascii_lowercase();
                seen.entry(key).or_insert(SystemFontEntry {
                    display_name,
                    family,
                    style,
                    path: path.clone(),
                    face_index,
                });
            }
        }

        seen.into_values().collect()
    }
}

struct SvgGlyphOutlineBuilder {
    path_d: String,
    ox: f32,
    oy: f32,
    scale: f32,
}

impl ttf_parser::OutlineBuilder for SvgGlyphOutlineBuilder {
    fn move_to(&mut self, x: f32, y: f32) {
        let sx = self.ox + x * self.scale;
        let sy = -(self.oy + y * self.scale);
        self.path_d.push_str(&format!("M{sx:.4},{sy:.4} "));
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let sx = self.ox + x * self.scale;
        let sy = -(self.oy + y * self.scale);
        self.path_d.push_str(&format!("L{sx:.4},{sy:.4} "));
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let cx = self.ox + x1 * self.scale;
        let cy = -(self.oy + y1 * self.scale);
        let sx = self.ox + x * self.scale;
        let sy = -(self.oy + y * self.scale);
        self.path_d.push_str(&format!("Q{cx:.4},{cy:.4} {sx:.4},{sy:.4} "));
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let c1x = self.ox + x1 * self.scale;
        let c1y = -(self.oy + y1 * self.scale);
        let c2x = self.ox + x2 * self.scale;
        let c2y = -(self.oy + y2 * self.scale);
        let sx = self.ox + x * self.scale;
        let sy = -(self.oy + y * self.scale);
        self.path_d.push_str(&format!(
            "C{c1x:.4},{c1y:.4} {c2x:.4},{c2y:.4} {sx:.4},{sy:.4} "
        ));
    }

    fn close(&mut self) {
        self.path_d.push_str("Z ");
    }
}

/// Converts text + installed font + letter spacing + line height into a canonical SVG document
/// and exact 2D cubic Bezier subpaths (Y-up, in world units matching `font_size`).
pub fn build_text_svg_and_subpaths(
    text: &str,
    font: Option<&SystemFontEntry>,
    font_size: f32,
    letter_spacing: f32,
    line_height: f32,
) -> (String, Vec<BezierSubpath2D>) {
    let size = font_size.clamp(0.05, 50.0);
    let lh = line_height.clamp(0.5, 4.0);
    let ls = letter_spacing.clamp(-2.0, 5.0);

    #[cfg(not(target_arch = "wasm32"))]
    if let Some(entry) = font
        && let Ok(bytes) = std::fs::read(&entry.path)
        && let Ok(face) = ttf_parser::Face::parse(&bytes, entry.face_index)
    {
        let upem = (face.units_per_em() as f32).max(1.0);
        let scale = size / upem;
        let line_step = size * lh;

        let mut combined_d = String::new();
        for (line_idx, line) in text.lines().enumerate() {
            let mut pen_x = 0.0_f32;
            let pen_y = -(line_idx as f32) * line_step;
            for ch in line.chars() {
                if ch == ' ' {
                    let adv = face
                        .glyph_index(' ')
                        .and_then(|gid| face.glyph_hor_advance(gid))
                        .map(|a| a as f32 * scale)
                        .unwrap_or(size * 0.34);
                    pen_x += adv + ls * size * 0.1;
                    continue;
                }
                if let Some(gid) = face.glyph_index(ch) {
                    let mut builder = SvgGlyphOutlineBuilder {
                        path_d: String::new(),
                        ox: pen_x,
                        oy: pen_y,
                        scale,
                    };
                    let _ = face.outline_glyph(gid, &mut builder);
                    if !builder.path_d.is_empty() {
                        combined_d.push_str(&builder.path_d);
                    }
                    let adv = face
                        .glyph_hor_advance(gid)
                        .map(|a| a as f32 * scale)
                        .unwrap_or(size * 0.58);
                    pen_x += adv + ls * size * 0.1;
                } else {
                    pen_x += size * 0.55 + ls * size * 0.1;
                }
            }
        }
        if !combined_d.is_empty() {
            let svg = format!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\"><path d=\"{combined_d}\"/></svg>"
            );
            let subpaths = parse_svg_to_bezier_subpaths(&svg);
            return (svg, subpaths);
        }
    }

    // Fallback built-in vector font (works on WASM or if no font file is available)
    let mut combined_d = String::new();
    let line_step = size * lh;
    for (line_idx, line) in text.lines().enumerate() {
        let mut pen_x = 0.0_f32;
        let pen_y = -(line_idx as f32) * line_step;
        for ch in line.chars() {
            let w = size * 0.62;
            if ch != ' ' {
                let strokes = fallback_glyph_strokes(ch);
                for st in strokes {
                    if st.len() >= 2 {
                        let x0 = pen_x + st[0][0] * w;
                        let y0 = -(pen_y + st[0][1] * size);
                        combined_d.push_str(&format!("M{x0:.4},{y0:.4} "));
                        for pt in &st[1..] {
                            let x = pen_x + pt[0] * w;
                            let y = -(pen_y + pt[1] * size);
                            combined_d.push_str(&format!("L{x:.4},{y:.4} "));
                        }
                    }
                }
            }
            pen_x += w * 1.18 + ls * size * 0.1;
        }
    }
    let svg = format!("<svg xmlns=\"http://www.w3.org/2000/svg\"><path d=\"{combined_d}\"/></svg>");
    let subpaths = parse_svg_to_bezier_subpaths(&svg);
    (svg, subpaths)
}

/// Samples 2D cubic Bezier subpaths into lightweight 3D preview polylines on a sketch frame.
pub fn sample_subpaths_preview_3d(
    subpaths: &[BezierSubpath2D],
    origin: Vec3,
    u_axis: Vec3,
    v_axis: Vec3,
) -> Vec<Vec<Vec3>> {
    let mut out = Vec::with_capacity(subpaths.len());
    for sp in subpaths {
        let mut poly = Vec::new();
        for (si, seg) in sp.segments.iter().enumerate() {
            let steps = 8usize;
            for k in 0..=steps {
                if si > 0 && k == 0 {
                    continue;
                }
                let t = k as f32 / steps as f32;
                let mt = 1.0 - t;
                let x = mt * mt * mt * seg.p0[0]
                    + 3.0 * mt * mt * t * seg.c1[0]
                    + 3.0 * mt * t * t * seg.c2[0]
                    + t * t * t * seg.p3[0];
                let y = mt * mt * mt * seg.p0[1]
                    + 3.0 * mt * mt * t * seg.c1[1]
                    + 3.0 * mt * t * t * seg.c2[1]
                    + t * t * t * seg.p3[1];
                poly.push(origin + u_axis * x + v_axis * y);
            }
        }
        if poly.len() >= 2 {
            out.push(poly);
        }
    }
    out
}

fn fallback_glyph_strokes(ch: char) -> Vec<Vec<[f32; 2]>> {
    match ch.to_ascii_uppercase() {
        'A' => vec![vec![[0.0, 0.0], [0.5, 1.0], [1.0, 0.0]], vec![[0.2, 0.35], [0.8, 0.35]]],
        'B' => vec![vec![[0.0, 0.0], [0.0, 1.0], [0.75, 1.0], [0.9, 0.75], [0.7, 0.52], [0.0, 0.52]], vec![[0.7, 0.52], [0.95, 0.28], [0.75, 0.0], [0.0, 0.0]]],
        'C' => vec![vec![[0.95, 0.85], [0.6, 1.0], [0.2, 0.85], [0.05, 0.5], [0.2, 0.15], [0.6, 0.0], [0.95, 0.15]]],
        'D' => vec![vec![[0.0, 0.0], [0.0, 1.0], [0.65, 1.0], [0.95, 0.72], [0.95, 0.28], [0.65, 0.0], [0.0, 0.0]]],
        'E' => vec![vec![[0.95, 1.0], [0.0, 1.0], [0.0, 0.0], [0.95, 0.0]], vec![[0.0, 0.52], [0.75, 0.52]]],
        'F' => vec![vec![[0.95, 1.0], [0.0, 1.0], [0.0, 0.0]], vec![[0.0, 0.52], [0.75, 0.52]]],
        'G' => vec![vec![[0.95, 0.85], [0.6, 1.0], [0.15, 0.8], [0.05, 0.5], [0.18, 0.15], [0.6, 0.0], [0.95, 0.18], [0.95, 0.48], [0.55, 0.48]]],
        'H' => vec![vec![[0.0, 0.0], [0.0, 1.0]], vec![[0.95, 0.0], [0.95, 1.0]], vec![[0.0, 0.5], [0.95, 0.5]]],
        'I' => vec![vec![[0.5, 0.0], [0.5, 1.0]], vec![[0.2, 1.0], [0.8, 1.0]], vec![[0.2, 0.0], [0.8, 0.0]]],
        'L' => vec![vec![[0.05, 1.0], [0.05, 0.0], [0.95, 0.0]]],
        'M' => vec![vec![[0.0, 0.0], [0.0, 1.0], [0.5, 0.35], [1.0, 1.0], [1.0, 0.0]]],
        'N' => vec![vec![[0.0, 0.0], [0.0, 1.0], [0.95, 0.0], [0.95, 1.0]]],
        'O' | '0' => vec![vec![[0.5, 1.0], [0.9, 0.8], [0.95, 0.5], [0.9, 0.2], [0.5, 0.0], [0.1, 0.2], [0.05, 0.5], [0.1, 0.8], [0.5, 1.0]]],
        'P' => vec![vec![[0.0, 0.0], [0.0, 1.0], [0.72, 1.0], [0.95, 0.78], [0.72, 0.5], [0.0, 0.5]]],
        'R' => vec![vec![[0.0, 0.0], [0.0, 1.0], [0.72, 1.0], [0.95, 0.78], [0.72, 0.5], [0.0, 0.5]], vec![[0.55, 0.5], [0.95, 0.0]]],
        'S' => vec![vec![[0.9, 0.85], [0.55, 1.0], [0.15, 0.85], [0.15, 0.62], [0.85, 0.4], [0.88, 0.15], [0.5, 0.0], [0.1, 0.15]]],
        'T' => vec![vec![[0.0, 1.0], [1.0, 1.0]], vec![[0.5, 1.0], [0.5, 0.0]]],
        'U' => vec![vec![[0.05, 1.0], [0.05, 0.25], [0.35, 0.0], [0.65, 0.0], [0.95, 0.25], [0.95, 1.0]]],
        'V' => vec![vec![[0.0, 1.0], [0.5, 0.0], [1.0, 1.0]]],
        'W' => vec![vec![[0.0, 1.0], [0.25, 0.0], [0.5, 0.6], [0.75, 0.0], [1.0, 1.0]]],
        'X' => vec![vec![[0.0, 1.0], [1.0, 0.0]], vec![[0.0, 0.0], [1.0, 1.0]]],
        'Y' => vec![vec![[0.0, 1.0], [0.5, 0.5], [1.0, 1.0]], vec![[0.5, 0.5], [0.5, 0.0]]],
        'Z' => vec![vec![[0.0, 1.0], [1.0, 1.0], [0.0, 0.0], [1.0, 0.0]]],
        _ => vec![vec![[0.1, 0.0], [0.9, 0.0], [0.9, 1.0], [0.1, 1.0], [0.1, 0.0]]],
    }
}

// ============================================================================
// 4. TEXTURED MESH IMPORTER (OBJ+MTL, GLTF, GLB)
// ============================================================================

/// Imports a `.obj`, `.gltf`, `.glb`, or `.stl` file (including textures) into an `ImportedMeshPayload`.
pub fn import_mesh_from_path(path: &Path) -> Result<ImportedMeshPayload, String> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "obj" => import_obj_from_path(path),
        "glb" => {
            let bytes = std::fs::read(path).map_err(|e| format!("Failed to read GLB: {e}"))?;
            import_glb_bytes(&bytes)
        }
        "gltf" => import_gltf_from_path(path),
        "stl" => {
            let bytes = std::fs::read(path).map_err(|e| format!("Failed to read STL: {e}"))?;
            import_stl_bytes(&bytes)
        }
        _ => Err(format!(
            "Unsupported mesh format '.{ext}' (use OBJ, GLTF, GLB, or STL)"
        )),
    }
}

/// Imports an in-memory `.glb`, `.stl`, or `.obj` mesh payload (used for virtual/web drag-and-drop).
pub fn import_mesh_from_bytes(ext: &str, bytes: &[u8]) -> Result<ImportedMeshPayload, String> {
    match ext.to_ascii_lowercase().as_str() {
        "glb" => import_glb_bytes(bytes),
        "stl" => import_stl_bytes(bytes),
        "obj" => {
            let tmp = std::env::temp_dir().join(format!(
                "shredder_drop_{}.obj",
                std::process::id()
            ));
            std::fs::write(&tmp, bytes).map_err(|e| format!("Failed staging OBJ bytes: {e}"))?;
            let res = import_obj_from_path(&tmp);
            let _ = std::fs::remove_file(&tmp);
            res
        }
        "gltf" => {
            let tmp = std::env::temp_dir().join(format!(
                "shredder_drop_{}.gltf",
                std::process::id()
            ));
            std::fs::write(&tmp, bytes).map_err(|e| format!("Failed staging GLTF bytes: {e}"))?;
            let res = import_gltf_from_path(&tmp);
            let _ = std::fs::remove_file(&tmp);
            res
        }
        other => Err(format!("Unsupported mesh format '.{other}'")),
    }
}

/// Parses binary or ASCII STL bytes into a single-primitive `ImportedMeshPayload`.
pub fn import_stl_bytes(bytes: &[u8]) -> Result<ImportedMeshPayload, String> {
    if bytes.len() < 84 {
        return import_stl_ascii(bytes);
    }
    let tri_count = u32::from_le_bytes([bytes[80], bytes[81], bytes[82], bytes[83]]) as usize;
    let expected_bin_len = 84usize.saturating_add(tri_count.saturating_mul(50));
    if tri_count > 0 && expected_bin_len == bytes.len() {
        let mut positions = Vec::with_capacity(tri_count * 3);
        let mut normals = Vec::with_capacity(tri_count * 3);
        let mut indices = Vec::with_capacity(tri_count * 3);
        for t in 0..tri_count {
            let off = 84 + t * 50;
            let read_vec = |o: usize| -> [f32; 3] {
                [
                    f32::from_le_bytes([bytes[o], bytes[o + 1], bytes[o + 2], bytes[o + 3]]),
                    f32::from_le_bytes([bytes[o + 4], bytes[o + 5], bytes[o + 6], bytes[o + 7]]),
                    f32::from_le_bytes([bytes[o + 8], bytes[o + 9], bytes[o + 10], bytes[o + 11]]),
                ]
            };
            let mut n = Vec3::from_array(read_vec(off));
            let v0 = read_vec(off + 12);
            let v1 = read_vec(off + 24);
            let v2 = read_vec(off + 36);
            if !n.is_finite() || n.length_squared() < 1e-10 {
                n = (Vec3::from_array(v1) - Vec3::from_array(v0))
                    .cross(Vec3::from_array(v2) - Vec3::from_array(v0))
                    .normalize_or(Vec3::Z);
            } else {
                n = n.normalize();
            }
            let base = positions.len() as u32;
            positions.push(v0);
            positions.push(v1);
            positions.push(v2);
            normals.push(n.to_array());
            normals.push(n.to_array());
            normals.push(n.to_array());
            indices.push(base);
            indices.push(base + 1);
            indices.push(base + 2);
        }
        let mut prim = MeshPrimitivePayload {
            name: "STL Mesh".to_owned(),
            positions,
            normals,
            uvs: Vec::new(),
            indices,
            ..Default::default()
        };
        prim.ensure_normals_and_uvs();
        return Ok(ImportedMeshPayload {
            source_format: "stl".to_owned(),
            primitives: vec![prim],
        });
    }
    import_stl_ascii(bytes)
}

fn import_stl_ascii(bytes: &[u8]) -> Result<ImportedMeshPayload, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "Invalid STL file".to_owned())?;
    let mut positions = Vec::new();
    let mut normals = Vec::new();
    let mut indices = Vec::new();
    let mut cur_verts: Vec<[f32; 3]> = Vec::with_capacity(3);
    for raw in text.lines() {
        let line = raw.trim();
        if let Some(rest) = line.strip_prefix("vertex") {
            let nums: Vec<f32> = rest
                .split_whitespace()
                .filter_map(|t| t.parse::<f32>().ok())
                .collect();
            if nums.len() >= 3 {
                cur_verts.push([nums[0], nums[1], nums[2]]);
                if cur_verts.len() == 3 {
                    let v0 = cur_verts[0];
                    let v1 = cur_verts[1];
                    let v2 = cur_verts[2];
                    let n = (Vec3::from_array(v1) - Vec3::from_array(v0))
                        .cross(Vec3::from_array(v2) - Vec3::from_array(v0))
                        .normalize_or(Vec3::Z)
                        .to_array();
                    let base = positions.len() as u32;
                    positions.extend_from_slice(&[v0, v1, v2]);
                    normals.extend_from_slice(&[n, n, n]);
                    indices.extend_from_slice(&[base, base + 1, base + 2]);
                    cur_verts.clear();
                }
            }
        }
    }
    if positions.is_empty() {
        return Err("STL file contained no triangles".to_owned());
    }
    let mut prim = MeshPrimitivePayload {
        name: "STL Mesh".to_owned(),
        positions,
        normals,
        uvs: Vec::new(),
        indices,
        ..Default::default()
    };
    prim.ensure_normals_and_uvs();
    Ok(ImportedMeshPayload {
        source_format: "stl".to_owned(),
        primitives: vec![prim],
    })
}

#[derive(Clone, Debug)]
struct MtlMaterial {
    base_color: [f32; 4],
    metallic: f32,
    roughness: f32,
    map_kd: Option<String>,
    map_bump: Option<String>,
    map_mr: Option<String>,
}

impl Default for MtlMaterial {
    fn default() -> Self {
        Self {
            base_color: [0.82, 0.84, 0.88, 1.0],
            metallic: 0.08,
            roughness: 0.45,
            map_kd: None,
            map_bump: None,
            map_mr: None,
        }
    }
}

fn parse_mtl_file(path: &Path) -> HashMap<String, MtlMaterial> {
    let mut mats = HashMap::new();
    let Ok(txt) = std::fs::read_to_string(path) else {
        return mats;
    };
    let mut cur_name: Option<String> = None;
    for raw in txt.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(tag) = parts.next() else { continue };
        match tag {
            "newmtl" => {
                let name = parts.collect::<Vec<_>>().join(" ");
                if !name.is_empty() {
                    mats.entry(name.clone()).or_insert_with(MtlMaterial::default);
                    cur_name = Some(name);
                }
            }
            "Kd" => {
                if let Some(ref name) = cur_name
                    && let Some(m) = mats.get_mut(name)
                {
                    let vals: Vec<f32> = parts.filter_map(|p| p.parse().ok()).collect();
                    if vals.len() >= 3 {
                        m.base_color[0] = vals[0].clamp(0.0, 1.0);
                        m.base_color[1] = vals[1].clamp(0.0, 1.0);
                        m.base_color[2] = vals[2].clamp(0.0, 1.0);
                    }
                }
            }
            "d" => {
                if let Some(ref name) = cur_name
                    && let Some(m) = mats.get_mut(name)
                    && let Some(v) = parts.next().and_then(|p| p.parse::<f32>().ok())
                {
                    m.base_color[3] = v.clamp(0.05, 1.0);
                }
            }
            "Pm" => {
                if let Some(ref name) = cur_name
                    && let Some(m) = mats.get_mut(name)
                    && let Some(v) = parts.next().and_then(|p| p.parse::<f32>().ok())
                {
                    m.metallic = v.clamp(0.0, 1.0);
                }
            }
            "Pr" => {
                if let Some(ref name) = cur_name
                    && let Some(m) = mats.get_mut(name)
                    && let Some(v) = parts.next().and_then(|p| p.parse::<f32>().ok())
                {
                    m.roughness = v.clamp(0.04, 1.0);
                }
            }
            "map_Kd" => {
                if let Some(ref name) = cur_name
                    && let Some(m) = mats.get_mut(name)
                {
                    let tex_path = extract_mtl_map_filename(line);
                    if !tex_path.is_empty() {
                        m.map_kd = Some(tex_path);
                    }
                }
            }
            "map_Bump" | "bump" | "norm" => {
                if let Some(ref name) = cur_name
                    && let Some(m) = mats.get_mut(name)
                {
                    let tex_path = extract_mtl_map_filename(line);
                    if !tex_path.is_empty() {
                        m.map_bump = Some(tex_path);
                    }
                }
            }
            "map_Pr" | "map_Pm" | "map_Ks" => {
                if let Some(ref name) = cur_name
                    && let Some(m) = mats.get_mut(name)
                {
                    let tex_path = extract_mtl_map_filename(line);
                    if !tex_path.is_empty() {
                        m.map_mr = Some(tex_path);
                    }
                }
            }
            _ => {}
        }
    }
    mats
}

fn extract_mtl_map_filename(line: &str) -> String {
    let tokens: Vec<&str> = line.split_whitespace().collect();
    // Skip command + optional flags like `-bm 1.0`
    let mut idx = 1;
    while idx < tokens.len() {
        if tokens[idx].starts_with('-') {
            idx += 2;
        } else {
            return tokens[idx..].join(" ");
        }
    }
    String::new()
}

fn load_texture_near(base_dir: &Path, rel: &str) -> Option<EmbeddedTextureData> {
    let candidate = base_dir.join(rel.replace('\\', "/"));
    let bytes = std::fs::read(&candidate)
        .or_else(|_| std::fs::read(Path::new(rel)))
        .ok()?;
    let name = candidate
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("texture");
    EmbeddedTextureData::from_image_bytes(name, &bytes)
}

fn import_obj_from_path(path: &Path) -> Result<ImportedMeshPayload, String> {
    let txt = std::fs::read_to_string(path).map_err(|e| format!("Failed to read OBJ: {e}"))?;
    let base_dir = path.parent().unwrap_or_else(|| Path::new("."));

    let mut pos_pool: Vec<[f32; 3]> = Vec::new();
    let mut nrm_pool: Vec<[f32; 3]> = Vec::new();
    let mut uv_pool: Vec<[f32; 2]> = Vec::new();
    let mut mtls: HashMap<String, MtlMaterial> = HashMap::new();

    let mut groups: BTreeMap<String, MeshPrimitivePayload> = BTreeMap::new();
    let mut active_mtl = "Default".to_owned();

    let resolve_idx = |raw: i32, len: usize| -> Option<usize> {
        if raw > 0 {
            let idx = (raw - 1) as usize;
            (idx < len).then_some(idx)
        } else if raw < 0 {
            let back = (-raw) as usize;
            (back <= len).then(|| len - back)
        } else {
            None
        }
    };

    for raw in txt.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(tag) = parts.next() else { continue };
        match tag {
            "mtllib" => {
                let mtl_rel = parts.collect::<Vec<_>>().join(" ");
                let mtl_path = base_dir.join(mtl_rel);
                mtls.extend(parse_mtl_file(&mtl_path));
            }
            "usemtl" => {
                let name = parts.collect::<Vec<_>>().join(" ");
                if !name.is_empty() {
                    active_mtl = name;
                }
            }
            "v" => {
                let vals: Vec<f32> = parts.filter_map(|p| p.parse().ok()).collect();
                if vals.len() >= 3 {
                    // Convert standard Y-up OBJ into SHREDDER Z-up (X, -Z, Y)
                    pos_pool.push([vals[0], -vals[2], vals[1]]);
                }
            }
            "vn" => {
                let vals: Vec<f32> = parts.filter_map(|p| p.parse().ok()).collect();
                if vals.len() >= 3 {
                    let n = Vec3::new(vals[0], -vals[2], vals[1]).normalize_or(Vec3::Z);
                    nrm_pool.push(n.to_array());
                }
            }
            "vt" => {
                let vals: Vec<f32> = parts.filter_map(|p| p.parse().ok()).collect();
                if vals.len() >= 2 {
                    uv_pool.push([vals[0], 1.0 - vals[1]]);
                }
            }
            "f" => {
                let face_tokens: Vec<&str> = parts.collect();
                if face_tokens.len() < 3 {
                    continue;
                }
                let prim = groups
                    .entry(active_mtl.clone())
                    .or_insert_with(|| MeshPrimitivePayload {
                        name: active_mtl.clone(),
                        ..Default::default()
                    });
                let mut vert_ids = Vec::with_capacity(face_tokens.len());
                for tok in face_tokens {
                    let comps: Vec<&str> = tok.split('/').collect();
                    let Some(pi) = comps
                        .first()
                        .and_then(|s| s.parse::<i32>().ok())
                        .and_then(|i| resolve_idx(i, pos_pool.len()))
                    else {
                        continue;
                    };
                    let ui = comps
                        .get(1)
                        .and_then(|s| s.parse::<i32>().ok())
                        .and_then(|i| resolve_idx(i, uv_pool.len()));
                    let ni = comps
                        .get(2)
                        .and_then(|s| s.parse::<i32>().ok())
                        .and_then(|i| resolve_idx(i, nrm_pool.len()));

                    let vid = prim.positions.len() as u32;
                    prim.positions.push(pos_pool[pi]);
                    prim.uvs.push(ui.map(|u| uv_pool[u]).unwrap_or([0.0, 0.0]));
                    if let Some(n) = ni {
                        prim.normals.push(nrm_pool[n]);
                    }
                    vert_ids.push(vid);
                }
                for k in 1..vert_ids.len().saturating_sub(1) {
                    prim.indices
                        .extend_from_slice(&[vert_ids[0], vert_ids[k], vert_ids[k + 1]]);
                }
            }
            _ => {}
        }
    }

    let mut primitives = Vec::new();
    for (mtl_name, mut prim) in groups {
        if prim.positions.is_empty() || prim.indices.is_empty() {
            continue;
        }
        prim.ensure_normals_and_uvs();
        if let Some(mat) = mtls.get(&mtl_name) {
            prim.base_color = mat.base_color;
            prim.metallic = mat.metallic;
            prim.roughness = mat.roughness;
            if let Some(ref f) = mat.map_kd {
                prim.base_color_texture = load_texture_near(base_dir, f);
            }
            if let Some(ref f) = mat.map_bump {
                prim.normal_texture = load_texture_near(base_dir, f);
            }
            if let Some(ref f) = mat.map_mr {
                prim.metallic_roughness_texture = load_texture_near(base_dir, f);
            }
        }
        primitives.push(prim);
    }

    if primitives.is_empty() {
        return Err("OBJ file contained no valid triangles".to_owned());
    }
    Ok(ImportedMeshPayload {
        source_format: "OBJ".to_owned(),
        primitives,
    })
}

fn decode_base64(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buf = 0u32;
    let mut bits = 0u8;
    for b in input.bytes() {
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' | b'\n' | b'\r' | b' ' | b'\t' => continue,
            _ => return None,
        };
        buf = (buf << 6) | (val as u32);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    Some(out)
}

fn encode_base64(data: &[u8]) -> String {
    const LUT: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((data.len() + 2) / 3 * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(LUT[((triple >> 18) & 0x3F) as usize] as char);
        out.push(LUT[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(LUT[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(LUT[(triple & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn import_glb_bytes(bytes: &[u8]) -> Result<ImportedMeshPayload, String> {
    if bytes.len() < 20 || &bytes[0..4] != b"glTF" {
        return Err("Invalid GLB magic header".to_owned());
    }
    let mut offset = 12usize;
    let mut json_bytes: Option<&[u8]> = None;
    let mut bin_bytes: Option<&[u8]> = None;
    while offset + 8 <= bytes.len() {
        let chunk_len = u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap()) as usize;
        let chunk_type = &bytes[offset + 4..offset + 8];
        let data_start = offset + 8;
        let data_end = (data_start + chunk_len).min(bytes.len());
        if chunk_type == b"JSON" {
            json_bytes = Some(&bytes[data_start..data_end]);
        } else if chunk_type == b"BIN\0" {
            bin_bytes = Some(&bytes[data_start..data_end]);
        }
        offset = data_end;
    }
    let json_slice = json_bytes.ok_or_else(|| "GLB missing JSON chunk".to_owned())?;
    let json_str = std::str::from_utf8(json_slice).map_err(|_| "GLB JSON is not UTF-8".to_owned())?;
    let doc: serde_json::Value =
        serde_json::from_str(json_str).map_err(|e| format!("GLB JSON parse error: {e}"))?;
    parse_gltf_document(&doc, bin_bytes.map(|b| b.to_vec()), None, "GLB")
}

fn import_gltf_from_path(path: &Path) -> Result<ImportedMeshPayload, String> {
    let txt = std::fs::read_to_string(path).map_err(|e| format!("Failed to read GLTF: {e}"))?;
    let doc: serde_json::Value =
        serde_json::from_str(&txt).map_err(|e| format!("GLTF JSON parse error: {e}"))?;
    let base_dir = path.parent().unwrap_or_else(|| Path::new("."));
    parse_gltf_document(&doc, None, Some(base_dir), "GLTF")
}

fn parse_gltf_document(
    doc: &serde_json::Value,
    embedded_bin: Option<Vec<u8>>,
    base_dir: Option<&Path>,
    fmt_label: &str,
) -> Result<ImportedMeshPayload, String> {
    // 1. Load all buffers
    let mut buffers: Vec<Vec<u8>> = Vec::new();
    if let Some(arr) = doc.get("buffers").and_then(|v| v.as_array()) {
        for (idx, b) in arr.iter().enumerate() {
            if let Some(uri) = b.get("uri").and_then(|v| v.as_str()) {
                if let Some(comma) = uri.find(',')
                    && uri.starts_with("data:")
                {
                    buffers.push(decode_base64(&uri[comma + 1..]).unwrap_or_default());
                } else if let Some(dir) = base_dir {
                    buffers.push(std::fs::read(dir.join(uri)).unwrap_or_default());
                } else {
                    buffers.push(Vec::new());
                }
            } else if idx == 0 {
                buffers.push(embedded_bin.clone().unwrap_or_default());
            } else {
                buffers.push(Vec::new());
            }
        }
    } else if let Some(b) = embedded_bin {
        buffers.push(b);
    }

    let buffer_views = doc
        .get("bufferViews")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let accessors = doc
        .get("accessors")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    let slice_bv = |bv_idx: usize| -> Option<(&[u8], usize)> {
        let bv = buffer_views.get(bv_idx)?;
        let bi = bv.get("buffer")?.as_u64()? as usize;
        let off = bv.get("byteOffset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        let len = bv.get("byteLength")?.as_u64()? as usize;
        let stride = bv.get("byteStride").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        let buf = buffers.get(bi)?;
        if off + len > buf.len() {
            return None;
        }
        Some((&buf[off..off + len], stride))
    };

    let read_vec3 = |acc_idx: usize| -> Vec<[f32; 3]> {
        let Some(acc) = accessors.get(acc_idx) else { return Vec::new() };
        let Some(bv_idx) = acc.get("bufferView").and_then(|v| v.as_u64()).map(|v| v as usize) else {
            return Vec::new();
        };
        let count = acc.get("count").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        let acc_off = acc.get("byteOffset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        let Some((slice, stride)) = slice_bv(bv_idx) else { return Vec::new() };
        let step = if stride >= 12 { stride } else { 12 };
        let mut out = Vec::with_capacity(count);
        for k in 0..count {
            let p = acc_off + k * step;
            if p + 12 > slice.len() {
                break;
            }
            let x = f32::from_le_bytes(slice[p..p + 4].try_into().unwrap());
            let y = f32::from_le_bytes(slice[p + 4..p + 8].try_into().unwrap());
            let z = f32::from_le_bytes(slice[p + 8..p + 12].try_into().unwrap());
            out.push([x, y, z]);
        }
        out
    };

    let read_vec2 = |acc_idx: usize| -> Vec<[f32; 2]> {
        let Some(acc) = accessors.get(acc_idx) else { return Vec::new() };
        let Some(bv_idx) = acc.get("bufferView").and_then(|v| v.as_u64()).map(|v| v as usize) else {
            return Vec::new();
        };
        let count = acc.get("count").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        let acc_off = acc.get("byteOffset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        let Some((slice, stride)) = slice_bv(bv_idx) else { return Vec::new() };
        let step = if stride >= 8 { stride } else { 8 };
        let mut out = Vec::with_capacity(count);
        for k in 0..count {
            let p = acc_off + k * step;
            if p + 8 > slice.len() {
                break;
            }
            let u = f32::from_le_bytes(slice[p..p + 4].try_into().unwrap());
            let v = f32::from_le_bytes(slice[p + 4..p + 8].try_into().unwrap());
            out.push([u, v]);
        }
        out
    };

    let read_indices = |acc_idx: usize| -> Vec<u32> {
        let Some(acc) = accessors.get(acc_idx) else { return Vec::new() };
        let Some(bv_idx) = acc.get("bufferView").and_then(|v| v.as_u64()).map(|v| v as usize) else {
            return Vec::new();
        };
        let count = acc.get("count").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        let acc_off = acc.get("byteOffset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
        let comp = acc.get("componentType").and_then(|v| v.as_u64()).unwrap_or(5123);
        let Some((slice, _)) = slice_bv(bv_idx) else { return Vec::new() };
        let mut out = Vec::with_capacity(count);
        for k in 0..count {
            match comp {
                5121 => {
                    let p = acc_off + k;
                    if p < slice.len() {
                        out.push(slice[p] as u32);
                    }
                }
                5123 => {
                    let p = acc_off + k * 2;
                    if p + 2 <= slice.len() {
                        out.push(u16::from_le_bytes(slice[p..p + 2].try_into().unwrap()) as u32);
                    }
                }
                5125 => {
                    let p = acc_off + k * 4;
                    if p + 4 <= slice.len() {
                        out.push(u32::from_le_bytes(slice[p..p + 4].try_into().unwrap()));
                    }
                }
                _ => break,
            }
        }
        out
    };

    // 2. Decode images referenced by textures
    let mut loaded_images: Vec<Option<EmbeddedTextureData>> = Vec::new();
    if let Some(imgs) = doc.get("images").and_then(|v| v.as_array()) {
        for (i, img) in imgs.iter().enumerate() {
            let name = img
                .get("name")
                .and_then(|v| v.as_str())
                .map(|s| s.to_owned())
                .unwrap_or_else(|| format!("tex_{i}"));
            let raw_opt: Option<Vec<u8>> = if let Some(bv_idx) = img.get("bufferView").and_then(|v| v.as_u64()) {
                slice_bv(bv_idx as usize).map(|(s, _)| s.to_vec())
            } else if let Some(uri) = img.get("uri").and_then(|v| v.as_str()) {
                if let Some(comma) = uri.find(',')
                    && uri.starts_with("data:")
                {
                    decode_base64(&uri[comma + 1..])
                } else if let Some(dir) = base_dir {
                    std::fs::read(dir.join(uri)).ok()
                } else {
                    None
                }
            } else {
                None
            };
            loaded_images.push(
                raw_opt.and_then(|b| EmbeddedTextureData::from_image_bytes(name, &b)),
            );
        }
    }

    let textures = doc
        .get("textures")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let resolve_tex = |tex_idx: usize| -> Option<EmbeddedTextureData> {
        let src = textures
            .get(tex_idx)?
            .get("source")?
            .as_u64()? as usize;
        loaded_images.get(src)?.clone()
    };

    let materials = doc
        .get("materials")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    // 3. Build node world transforms (converted from glTF Y-up into SHREDDER Z-up)
    let nodes = doc
        .get("nodes")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    let local_mat = |node: &serde_json::Value| -> Mat4 {
        if let Some(m) = node.get("matrix").and_then(|v| v.as_array())
            && m.len() == 16
        {
            let mut cols = [0.0_f32; 16];
            for (k, v) in m.iter().enumerate() {
                cols[k] = v.as_f64().unwrap_or(0.0) as f32;
            }
            return Mat4::from_cols_array(&cols);
        }
        let t = node
            .get("translation")
            .and_then(|v| v.as_array())
            .filter(|a| a.len() == 3)
            .map(|a| {
                Vec3::new(
                    a[0].as_f64().unwrap_or(0.0) as f32,
                    a[1].as_f64().unwrap_or(0.0) as f32,
                    a[2].as_f64().unwrap_or(0.0) as f32,
                )
            })
            .unwrap_or(Vec3::ZERO);
        let r = node
            .get("rotation")
            .and_then(|v| v.as_array())
            .filter(|a| a.len() == 4)
            .map(|a| {
                Quat::from_xyzw(
                    a[0].as_f64().unwrap_or(0.0) as f32,
                    a[1].as_f64().unwrap_or(0.0) as f32,
                    a[2].as_f64().unwrap_or(0.0) as f32,
                    a[3].as_f64().unwrap_or(1.0) as f32,
                )
                .normalize()
            })
            .unwrap_or(Quat::IDENTITY);
        let s = node
            .get("scale")
            .and_then(|v| v.as_array())
            .filter(|a| a.len() == 3)
            .map(|a| {
                Vec3::new(
                    a[0].as_f64().unwrap_or(1.0) as f32,
                    a[1].as_f64().unwrap_or(1.0) as f32,
                    a[2].as_f64().unwrap_or(1.0) as f32,
                )
            })
            .unwrap_or(Vec3::ONE);
        Mat4::from_scale_rotation_translation(s, r, t)
    };

    let mut parent_of = vec![None::<usize>; nodes.len()];
    for (ni, n) in nodes.iter().enumerate() {
        if let Some(ch) = n.get("children").and_then(|v| v.as_array()) {
            for c in ch {
                if let Some(ci) = c.as_u64().map(|v| v as usize)
                    && ci < nodes.len()
                {
                    parent_of[ci] = Some(ni);
                }
            }
        }
    }
    let world_mat_of = |mut idx: usize| -> Mat4 {
        let mut chain = Vec::new();
        let mut guard = 0;
        while guard < 64 {
            chain.push(local_mat(&nodes[idx]));
            if let Some(p) = parent_of[idx] {
                idx = p;
                guard += 1;
            } else {
                break;
            }
        }
        chain.into_iter().rev().fold(Mat4::IDENTITY, |acc, m| acc * m)
    };

    let y_up_to_z_up = Mat4::from_rotation_x(std::f32::consts::FRAC_PI_2);

    let meshes = doc
        .get("meshes")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    let mut mesh_instances: Vec<(usize, Mat4)> = Vec::new();
    for (ni, n) in nodes.iter().enumerate() {
        if let Some(mi) = n.get("mesh").and_then(|v| v.as_u64()) {
            mesh_instances.push((mi as usize, y_up_to_z_up * world_mat_of(ni)));
        }
    }
    if mesh_instances.is_empty() {
        for mi in 0..meshes.len() {
            mesh_instances.push((mi, y_up_to_z_up));
        }
    }

    let mut primitives = Vec::new();
    for (mi, xform) in mesh_instances {
        let Some(mesh) = meshes.get(mi) else { continue };
        let mesh_name = mesh
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("Mesh")
            .to_owned();
        let Some(prims) = mesh.get("primitives").and_then(|v| v.as_array()) else {
            continue;
        };
        let norm_mat = Mat3::from_mat4(xform).inverse().transpose();

        for (pi, pr) in prims.iter().enumerate() {
            let Some(attrs) = pr.get("attributes") else { continue };
            let Some(pos_acc) = attrs.get("POSITION").and_then(|v| v.as_u64()) else {
                continue;
            };
            let raw_pos = read_vec3(pos_acc as usize);
            if raw_pos.is_empty() {
                continue;
            }
            let positions: Vec<[f32; 3]> = raw_pos
                .iter()
                .map(|p| xform.transform_point3(Vec3::from_array(*p)).to_array())
                .collect();
            let raw_nrm = attrs
                .get("NORMAL")
                .and_then(|v| v.as_u64())
                .map(|a| read_vec3(a as usize))
                .unwrap_or_default();
            let normals: Vec<[f32; 3]> = if raw_nrm.len() == positions.len() {
                raw_nrm
                    .iter()
                    .map(|n| (norm_mat * Vec3::from_array(*n)).normalize_or(Vec3::Z).to_array())
                    .collect()
            } else {
                Vec::new()
            };
            let uvs = attrs
                .get("TEXCOORD_0")
                .and_then(|v| v.as_u64())
                .map(|a| read_vec2(a as usize))
                .unwrap_or_default();
            let indices = if let Some(ia) = pr.get("indices").and_then(|v| v.as_u64()) {
                read_indices(ia as usize)
            } else {
                (0..positions.len() as u32).collect()
            };
            if indices.len() < 3 {
                continue;
            }

            let mut payload = MeshPrimitivePayload {
                name: if prims.len() == 1 {
                    mesh_name.clone()
                } else {
                    format!("{mesh_name}_{pi}")
                },
                positions,
                normals,
                uvs,
                indices,
                ..Default::default()
            };
            payload.ensure_normals_and_uvs();

            if let Some(mat_idx) = pr.get("material").and_then(|v| v.as_u64())
                && let Some(mat) = materials.get(mat_idx as usize)
            {
                if let Some(pbr) = mat.get("pbrMetallicRoughness") {
                    if let Some(col) = pbr.get("baseColorFactor").and_then(|v| v.as_array())
                        && col.len() >= 4
                    {
                        payload.base_color = [
                            col[0].as_f64().unwrap_or(1.0) as f32,
                            col[1].as_f64().unwrap_or(1.0) as f32,
                            col[2].as_f64().unwrap_or(1.0) as f32,
                            col[3].as_f64().unwrap_or(1.0) as f32,
                        ];
                    }
                    if let Some(m) = pbr.get("metallicFactor").and_then(|v| v.as_f64()) {
                        payload.metallic = m as f32;
                    }
                    if let Some(r) = pbr.get("roughnessFactor").and_then(|v| v.as_f64()) {
                        payload.roughness = r as f32;
                    }
                    if let Some(ti) = pbr
                        .get("baseColorTexture")
                        .and_then(|t| t.get("index"))
                        .and_then(|v| v.as_u64())
                    {
                        payload.base_color_texture = resolve_tex(ti as usize);
                    }
                    if let Some(ti) = pbr
                        .get("metallicRoughnessTexture")
                        .and_then(|t| t.get("index"))
                        .and_then(|v| v.as_u64())
                    {
                        payload.metallic_roughness_texture = resolve_tex(ti as usize);
                    }
                }
                if let Some(ti) = mat
                    .get("normalTexture")
                    .and_then(|t| t.get("index"))
                    .and_then(|v| v.as_u64())
                {
                    payload.normal_texture = resolve_tex(ti as usize);
                }
            }

            primitives.push(payload);
        }
    }

    if primitives.is_empty() {
        return Err(format!("{fmt_label} contained no valid mesh primitives"));
    }
    Ok(ImportedMeshPayload {
        source_format: fmt_label.to_owned(),
        primitives,
    })
}

// ============================================================================
// 5. MULTI-FORMAT TEXTURED MESH EXPORTER (OBJ+MTL, STL, GLB, GLTF+TEXTURES)
// ============================================================================

/// Exports a list of mesh primitives (with PBR colors & textures) to OBJ, STL, GLB, or GLTF.
pub fn export_mesh_primitives_to_path(
    path: &Path,
    format: MeshExportFormat,
    unit: StepExportUnit,
    primitives: &[MeshPrimitivePayload],
) -> Result<String, String> {
    if primitives.is_empty() {
        return Err("No mesh or surface geometry selected to export".to_owned());
    }
    let scale = match unit {
        StepExportUnit::Millimeters => 1000.0_f32,
        StepExportUnit::Centimeters => 100.0_f32,
        StepExportUnit::Meters => 1.0_f32,
    };

    match format {
        MeshExportFormat::Obj => export_obj_with_mtl(path, scale, primitives),
        MeshExportFormat::Stl => export_binary_stl(path, scale, primitives),
        MeshExportFormat::Glb => export_gltf_or_glb(path, scale, primitives, true),
        MeshExportFormat::Gltf => export_gltf_or_glb(path, scale, primitives, false),
    }
}

fn sanitize_filename_token(s: &str) -> String {
    let clean: String = s
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    if clean.is_empty() {
        "mat".to_owned()
    } else {
        clean
    }
}

fn export_obj_with_mtl(
    path: &Path,
    scale: f32,
    primitives: &[MeshPrimitivePayload],
) -> Result<String, String> {
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("shredder_export");
    let mtl_filename = format!("{stem}.mtl");
    let mtl_path = dir.join(&mtl_filename);

    let mut obj = String::with_capacity(primitives.len() * 4096);
    obj.push_str("# SHREDDER CAD Mesh Export (OBJ + MTL)\n");
    obj.push_str(&format!("mtllib {mtl_filename}\n"));

    let mut mtl = String::with_capacity(primitives.len() * 256);
    mtl.push_str("# SHREDDER CAD Materials\n");

    let mut v_off = 1usize;
    let mut tex_written = 0usize;

    for (pi, prim) in primitives.iter().enumerate() {
        let mut p = prim.clone();
        p.ensure_normals_and_uvs();
        let mat_name = format!("{}_{}", sanitize_filename_token(&p.name), pi);

        mtl.push_str(&format!("\nnewmtl {mat_name}\n"));
        mtl.push_str(&format!(
            "Kd {:.5} {:.5} {:.5}\n",
            p.base_color[0], p.base_color[1], p.base_color[2]
        ));
        mtl.push_str(&format!("d {:.5}\n", p.base_color[3]));
        mtl.push_str(&format!("Pm {:.5}\n", p.metallic));
        mtl.push_str(&format!("Pr {:.5}\n", p.roughness));

        if let Some(ref tex) = p.base_color_texture {
            let fname = format!("{stem}_{mat_name}_albedo.png");
            std::fs::write(dir.join(&fname), &tex.png_bytes)
                .map_err(|e| format!("Failed writing texture {fname}: {e}"))?;
            mtl.push_str(&format!("map_Kd {fname}\n"));
            tex_written += 1;
        }
        if let Some(ref tex) = p.normal_texture {
            let fname = format!("{stem}_{mat_name}_normal.png");
            std::fs::write(dir.join(&fname), &tex.png_bytes)
                .map_err(|e| format!("Failed writing texture {fname}: {e}"))?;
            mtl.push_str(&format!("map_Bump {fname}\n"));
            tex_written += 1;
        }
        if let Some(ref tex) = p.metallic_roughness_texture {
            let fname = format!("{stem}_{mat_name}_mr.png");
            std::fs::write(dir.join(&fname), &tex.png_bytes)
                .map_err(|e| format!("Failed writing texture {fname}: {e}"))?;
            mtl.push_str(&format!("map_Pr {fname}\n"));
            tex_written += 1;
        }

        obj.push_str(&format!("\no {mat_name}\nusemtl {mat_name}\n"));
        for pos in &p.positions {
            // Convert SHREDDER Z-up back to standard OBJ Y-up (X, Z, -Y)
            obj.push_str(&format!(
                "v {:.6} {:.6} {:.6}\n",
                pos[0] * scale,
                pos[2] * scale,
                -pos[1] * scale
            ));
        }
        for uv in &p.uvs {
            obj.push_str(&format!("vt {:.6} {:.6}\n", uv[0], 1.0 - uv[1]));
        }
        for n in &p.normals {
            obj.push_str(&format!("vn {:.6} {:.6} {:.6}\n", n[0], n[2], -n[1]));
        }
        for tri in p.indices.chunks_exact(3) {
            let a = v_off + tri[0] as usize;
            let b = v_off + tri[1] as usize;
            let c = v_off + tri[2] as usize;
            obj.push_str(&format!("f {a}/{a}/{a} {b}/{b}/{b} {c}/{c}/{c}\n"));
        }
        v_off += p.positions.len();
    }

    std::fs::write(&mtl_path, mtl).map_err(|e| format!("Failed to write MTL: {e}"))?;
    std::fs::write(path, obj).map_err(|e| format!("Failed to write OBJ: {e}"))?;
    Ok(format!(
        "Exported OBJ + MTL ({} part(s), {} texture(s))",
        primitives.len(),
        tex_written
    ))
}

fn export_binary_stl(
    path: &Path,
    scale: f32,
    primitives: &[MeshPrimitivePayload],
) -> Result<String, String> {
    let total_tris: usize = primitives.iter().map(|p| p.indices.len() / 3).sum();
    let mut buf = Vec::with_capacity(84 + total_tris * 50);
    let mut header = [0u8; 80];
    let title = b"SHREDDER CAD Binary STL Export";
    header[..title.len()].copy_from_slice(title);
    buf.extend_from_slice(&header);
    buf.extend_from_slice(&(total_tris as u32).to_le_bytes());

    for prim in primitives {
        for tri in prim.indices.chunks_exact(3) {
            let (i0, i1, i2) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
            if i0 >= prim.positions.len()
                || i1 >= prim.positions.len()
                || i2 >= prim.positions.len()
            {
                continue;
            }
            let a = Vec3::from_array(prim.positions[i0]) * scale;
            let b = Vec3::from_array(prim.positions[i1]) * scale;
            let c = Vec3::from_array(prim.positions[i2]) * scale;
            let n = (b - a).cross(c - a).normalize_or(Vec3::Z);
            for v in [n, a, b, c] {
                buf.extend_from_slice(&v.x.to_le_bytes());
                buf.extend_from_slice(&v.y.to_le_bytes());
                buf.extend_from_slice(&v.z.to_le_bytes());
            }
            buf.extend_from_slice(&0u16.to_le_bytes());
        }
    }

    std::fs::write(path, buf).map_err(|e| format!("Failed to write STL: {e}"))?;
    Ok(format!("Exported Binary STL ({total_tris} triangles)"))
}

fn export_gltf_or_glb(
    path: &Path,
    scale: f32,
    primitives: &[MeshPrimitivePayload],
    as_glb: bool,
) -> Result<String, String> {
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("shredder_export");

    let mut bin: Vec<u8> = Vec::new();
    let mut buffer_views: Vec<serde_json::Value> = Vec::new();
    let mut accessors: Vec<serde_json::Value> = Vec::new();
    let mut images_json: Vec<serde_json::Value> = Vec::new();
    let mut textures_json: Vec<serde_json::Value> = Vec::new();
    let mut materials_json: Vec<serde_json::Value> = Vec::new();
    let mut mesh_prims_json: Vec<serde_json::Value> = Vec::new();
    let mut tex_count = 0usize;

    let align4 = |b: &mut Vec<u8>| {
        while b.len() % 4 != 0 {
            b.push(0);
        }
    };

    let add_texture = |tex: &EmbeddedTextureData,
                       suffix: &str,
                       bin: &mut Vec<u8>,
                       buffer_views: &mut Vec<serde_json::Value>,
                       images_json: &mut Vec<serde_json::Value>,
                       textures_json: &mut Vec<serde_json::Value>,
                       tex_count: &mut usize|
     -> Result<usize, String> {
        let img_idx = images_json.len();
        if as_glb {
            align4(bin);
            let off = bin.len();
            bin.extend_from_slice(&tex.png_bytes);
            let len = tex.png_bytes.len();
            align4(bin);
            let bv_idx = buffer_views.len();
            buffer_views.push(serde_json::json!({
                "buffer": 0,
                "byteOffset": off,
                "byteLength": len
            }));
            images_json.push(serde_json::json!({
                "bufferView": bv_idx,
                "mimeType": "image/png",
                "name": tex.name
            }));
        } else {
            let fname = format!("{stem}_{suffix}_{img_idx}.png");
            std::fs::write(dir.join(&fname), &tex.png_bytes)
                .map_err(|e| format!("Failed writing GLTF texture {fname}: {e}"))?;
            images_json.push(serde_json::json!({
                "uri": fname,
                "mimeType": "image/png",
                "name": tex.name
            }));
        }
        let tex_idx = textures_json.len();
        textures_json.push(serde_json::json!({
            "sampler": 0,
            "source": img_idx
        }));
        *tex_count += 1;
        Ok(tex_idx)
    };

    for (pi, raw_prim) in primitives.iter().enumerate() {
        let mut p = raw_prim.clone();
        p.ensure_normals_and_uvs();
        if p.positions.is_empty() || p.indices.is_empty() {
            continue;
        }

        // Convert Z-up SHREDDER coordinates to standard glTF Y-up (X, Z, -Y)
        let mut min_p = [f32::INFINITY; 3];
        let mut max_p = [f32::NEG_INFINITY; 3];
        align4(&mut bin);
        let pos_off = bin.len();
        for v in &p.positions {
            let g = [v[0] * scale, v[2] * scale, -v[1] * scale];
            for k in 0..3 {
                min_p[k] = min_p[k].min(g[k]);
                max_p[k] = max_p[k].max(g[k]);
                bin.extend_from_slice(&g[k].to_le_bytes());
            }
        }
        let pos_len = bin.len() - pos_off;
        let pos_bv = buffer_views.len();
        buffer_views.push(serde_json::json!({
            "buffer": 0, "byteOffset": pos_off, "byteLength": pos_len, "target": 34962
        }));
        let pos_acc = accessors.len();
        accessors.push(serde_json::json!({
            "bufferView": pos_bv, "componentType": 5126, "count": p.positions.len(),
            "type": "VEC3", "min": min_p, "max": max_p
        }));

        align4(&mut bin);
        let nrm_off = bin.len();
        for n in &p.normals {
            let g = Vec3::new(n[0], n[2], -n[1]).normalize_or(Vec3::Y);
            for k in [g.x, g.y, g.z] {
                bin.extend_from_slice(&k.to_le_bytes());
            }
        }
        let nrm_len = bin.len() - nrm_off;
        let nrm_bv = buffer_views.len();
        buffer_views.push(serde_json::json!({
            "buffer": 0, "byteOffset": nrm_off, "byteLength": nrm_len, "target": 34962
        }));
        let nrm_acc = accessors.len();
        accessors.push(serde_json::json!({
            "bufferView": nrm_bv, "componentType": 5126, "count": p.normals.len(), "type": "VEC3"
        }));

        align4(&mut bin);
        let uv_off = bin.len();
        for uv in &p.uvs {
            bin.extend_from_slice(&uv[0].to_le_bytes());
            bin.extend_from_slice(&uv[1].to_le_bytes());
        }
        let uv_len = bin.len() - uv_off;
        let uv_bv = buffer_views.len();
        buffer_views.push(serde_json::json!({
            "buffer": 0, "byteOffset": uv_off, "byteLength": uv_len, "target": 34962
        }));
        let uv_acc = accessors.len();
        accessors.push(serde_json::json!({
            "bufferView": uv_bv, "componentType": 5126, "count": p.uvs.len(), "type": "VEC2"
        }));

        align4(&mut bin);
        let idx_off = bin.len();
        for &idx in &p.indices {
            bin.extend_from_slice(&idx.to_le_bytes());
        }
        let idx_len = bin.len() - idx_off;
        let idx_bv = buffer_views.len();
        buffer_views.push(serde_json::json!({
            "buffer": 0, "byteOffset": idx_off, "byteLength": idx_len, "target": 34963
        }));
        let idx_acc = accessors.len();
        accessors.push(serde_json::json!({
            "bufferView": idx_bv, "componentType": 5125, "count": p.indices.len(), "type": "SCALAR"
        }));

        let mut pbr_obj = serde_json::json!({
            "baseColorFactor": p.base_color,
            "metallicFactor": p.metallic,
            "roughnessFactor": p.roughness
        });
        if let Some(ref tex) = p.base_color_texture {
            let ti = add_texture(
                tex,
                "albedo",
                &mut bin,
                &mut buffer_views,
                &mut images_json,
                &mut textures_json,
                &mut tex_count,
            )?;
            pbr_obj["baseColorTexture"] = serde_json::json!({ "index": ti });
        }
        if let Some(ref tex) = p.metallic_roughness_texture {
            let ti = add_texture(
                tex,
                "mr",
                &mut bin,
                &mut buffer_views,
                &mut images_json,
                &mut textures_json,
                &mut tex_count,
            )?;
            pbr_obj["metallicRoughnessTexture"] = serde_json::json!({ "index": ti });
        }
        let mut mat_obj = serde_json::json!({
            "name": format!("{}_{}", p.name, pi),
            "pbrMetallicRoughness": pbr_obj,
            "doubleSided": true
        });
        if p.base_color[3] < 0.99 {
            mat_obj["alphaMode"] = serde_json::json!("BLEND");
        }
        if let Some(ref tex) = p.normal_texture {
            let ti = add_texture(
                tex,
                "normal",
                &mut bin,
                &mut buffer_views,
                &mut images_json,
                &mut textures_json,
                &mut tex_count,
            )?;
            mat_obj["normalTexture"] = serde_json::json!({ "index": ti });
        }
        let mat_idx = materials_json.len();
        materials_json.push(mat_obj);

        mesh_prims_json.push(serde_json::json!({
            "attributes": {
                "POSITION": pos_acc,
                "NORMAL": nrm_acc,
                "TEXCOORD_0": uv_acc
            },
            "indices": idx_acc,
            "material": mat_idx
        }));
    }

    align4(&mut bin);
    let bin_filename = format!("{stem}.bin");
    let buffer_entry = if as_glb {
        serde_json::json!({ "byteLength": bin.len() })
    } else {
        serde_json::json!({ "uri": bin_filename, "byteLength": bin.len() })
    };

    let mut root = serde_json::json!({
        "asset": { "version": "2.0", "generator": "SHREDDER CAD" },
        "scene": 0,
        "scenes": [{ "nodes": [0] }],
        "nodes": [{ "mesh": 0, "name": stem }],
        "meshes": [{ "name": stem, "primitives": mesh_prims_json }],
        "buffers": [buffer_entry],
        "bufferViews": buffer_views,
        "accessors": accessors,
        "materials": materials_json
    });
    if !images_json.is_empty() {
        root["samplers"] = serde_json::json!([{
            "magFilter": 9729,
            "minFilter": 9987,
            "wrapS": 10497,
            "wrapT": 10497
        }]);
        root["images"] = serde_json::Value::Array(images_json);
        root["textures"] = serde_json::Value::Array(textures_json);
    }

    if as_glb {
        let mut json_bytes = serde_json::to_vec(&root).map_err(|e| format!("GLB JSON err: {e}"))?;
        while json_bytes.len() % 4 != 0 {
            json_bytes.push(b' ');
        }
        let total_len = 12 + 8 + json_bytes.len() + 8 + bin.len();
        let mut glb = Vec::with_capacity(total_len);
        glb.extend_from_slice(b"glTF");
        glb.extend_from_slice(&2u32.to_le_bytes());
        glb.extend_from_slice(&(total_len as u32).to_le_bytes());
        glb.extend_from_slice(&(json_bytes.len() as u32).to_le_bytes());
        glb.extend_from_slice(b"JSON");
        glb.extend_from_slice(&json_bytes);
        glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
        glb.extend_from_slice(b"BIN\0");
        glb.extend_from_slice(&bin);
        std::fs::write(path, glb).map_err(|e| format!("Failed to write GLB: {e}"))?;
        Ok(format!(
            "Exported GLB ({} part(s), {} embedded texture(s))",
            primitives.len(),
            tex_count
        ))
    } else {
        std::fs::write(dir.join(&bin_filename), &bin)
            .map_err(|e| format!("Failed to write GLTF .bin: {e}"))?;
        let pretty =
            serde_json::to_string_pretty(&root).map_err(|e| format!("GLTF JSON err: {e}"))?;
        std::fs::write(path, pretty).map_err(|e| format!("Failed to write GLTF: {e}"))?;
        let _ = encode_base64; // keep utility referenced cleanly
        Ok(format!(
            "Exported GLTF + BIN ({} part(s), {} texture(s))",
            primitives.len(),
            tex_count
        ))
    }
}

// ============================================================================
// 6. STEP AP203 / AP214 IMPORTER -> EXPLODED EDITABLE SURFACES
// ============================================================================

#[derive(Clone, Debug)]
struct StepEntity {
    kind: String,
    args: String,
}

fn strip_step_comments(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let b = input.as_bytes();
    let mut i = 0;
    let mut in_str = false;
    while i < b.len() {
        if b[i] == b'\'' {
            in_str = !in_str;
            out.push('\'');
            i += 1;
        } else if !in_str && i + 1 < b.len() && b[i] == b'/' && b[i + 1] == b'*' {
            i += 2;
            while i + 1 < b.len() && !(b[i] == b'*' && b[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(b.len());
        } else {
            out.push(b[i] as char);
            i += 1;
        }
    }
    out
}

fn split_step_args(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut in_str = false;
    let mut start = 0usize;
    let bytes = s.as_bytes();
    for (i, &c) in bytes.iter().enumerate() {
        if c == b'\'' {
            in_str = !in_str;
        } else if !in_str {
            if c == b'(' {
                depth += 1;
            } else if c == b')' {
                depth -= 1;
            } else if c == b',' && depth == 0 {
                out.push(s[start..i].trim().to_owned());
                start = i + 1;
            }
        }
    }
    let tail = s[start..].trim();
    if !tail.is_empty() {
        out.push(tail.to_owned());
    }
    out
}

fn unwrap_parens(s: &str) -> &str {
    let t = s.trim();
    if t.starts_with('(') && t.ends_with(')') && t.len() >= 2 {
        &t[1..t.len() - 1]
    } else {
        t
    }
}

fn parse_step_ref(s: &str) -> Option<u64> {
    s.trim().strip_prefix('#')?.parse::<u64>().ok()
}

fn parse_step_f64(s: &str) -> Option<f64> {
    s.trim().parse::<f64>().ok().filter(|v| v.is_finite())
}

fn parse_step_usize(s: &str) -> Option<usize> {
    s.trim().parse::<usize>().ok()
}

fn parse_step_string(s: &str) -> String {
    let t = s.trim();
    if t.starts_with('\'') && t.ends_with('\'') && t.len() >= 2 {
        t[1..t.len() - 1].replace("''", "'")
    } else {
        t.to_owned()
    }
}

/// Parses an ISO 10303-21 STEP file (`.step` / `.stp`) and explodes every topological face /
/// surface into an independent editable `CadSurfaceData` entity.
pub fn import_step_exploded_surfaces(step_text: &str) -> Result<Vec<(String, CadSurfaceData)>, String> {
    let cleaned = strip_step_comments(step_text);
    let data_start = cleaned.find("DATA;").map(|p| p + 5).unwrap_or(0);
    let data_slice = &cleaned[data_start..];

    let mut entities: BTreeMap<u64, StepEntity> = BTreeMap::new();
    let mut cur_stmt = String::new();
    let mut in_str = false;
    for ch in data_slice.chars() {
        if ch == '\'' {
            in_str = !in_str;
            cur_stmt.push(ch);
        } else if !in_str && ch == ';' {
            let stmt = cur_stmt.trim();
            if let Some(rest) = stmt.strip_prefix('#')
                && let Some(eq) = rest.find('=')
                && let Ok(id) = rest[..eq].trim().parse::<u64>()
            {
                let rhs = rest[eq + 1..].trim();
                if rhs.starts_with('(') && rhs.ends_with(')') {
                    // Complex STEP entity (e.g. RATIONAL_B_SPLINE_SURFACE + B_SPLINE_SURFACE_WITH_KNOTS)
                    entities.insert(
                        id,
                        StepEntity {
                            kind: "COMPLEX".to_owned(),
                            args: rhs[1..rhs.len() - 1].trim().to_owned(),
                        },
                    );
                } else if let Some(lp) = rhs.find('(')
                    && rhs.ends_with(')')
                {
                    let kind = rhs[..lp].trim().to_ascii_uppercase();
                    let args = rhs[lp + 1..rhs.len() - 1].trim().to_owned();
                    entities.insert(id, StepEntity { kind, args });
                }
            }
            cur_stmt.clear();
        } else if ch != '\r' && ch != '\n' {
            cur_stmt.push(ch);
        }
    }

    // Detect unit scale to meters
    let mut unit_scale = 0.001_f64; // ISO STEP default is mm
    for ent in entities.values() {
        let up = ent.args.to_ascii_uppercase();
        if ent.kind == "SI_UNIT" || (ent.kind == "COMPLEX" && up.contains("SI_UNIT")) {
            if up.contains(".METRE.") {
                if up.contains(".MILLI.") {
                    unit_scale = 0.001;
                } else if up.contains(".CENTI.") {
                    unit_scale = 0.01;
                } else if up.contains("$,.METRE.") || up.contains("$, .METRE.") {
                    unit_scale = 1.0;
                }
            }
        } else if ent.kind == "CONVERSION_BASED_UNIT" && up.contains("INCH") {
            unit_scale = 0.0254;
        }
    }

    let get_pt = |id: u64| -> Option<DVec3> {
        let ent = entities.get(&id)?;
        if ent.kind == "VERTEX_POINT" {
            let a = split_step_args(&ent.args);
            let pid = parse_step_ref(a.get(1)?)?;
            let pent = entities.get(&pid)?;
            let pa = split_step_args(&pent.args);
            let coords = split_step_args(unwrap_parens(pa.get(1)?));
            let x = parse_step_f64(coords.first()?)? * unit_scale;
            let y = parse_step_f64(coords.get(1)?)? * unit_scale;
            let z = coords.get(2).and_then(|s| parse_step_f64(s)).unwrap_or(0.0) * unit_scale;
            return Some(DVec3::new(x, y, z));
        }
        if ent.kind != "CARTESIAN_POINT" {
            return None;
        }
        let a = split_step_args(&ent.args);
        let coords = split_step_args(unwrap_parens(a.get(1)?));
        let x = parse_step_f64(coords.first()?)? * unit_scale;
        let y = parse_step_f64(coords.get(1)?)? * unit_scale;
        let z = coords.get(2).and_then(|s| parse_step_f64(s)).unwrap_or(0.0) * unit_scale;
        Some(DVec3::new(x, y, z))
    };

    let get_dir = |id: u64| -> Option<DVec3> {
        let ent = entities.get(&id)?;
        if ent.kind != "DIRECTION" {
            return None;
        }
        let a = split_step_args(&ent.args);
        let coords = split_step_args(unwrap_parens(a.get(1)?));
        let x = parse_step_f64(coords.first()?)?;
        let y = parse_step_f64(coords.get(1)?)?;
        let z = coords.get(2).and_then(|s| parse_step_f64(s)).unwrap_or(0.0);
        Some(DVec3::new(x, y, z).normalize())
    };

    let get_axis2 = |id: u64| -> Option<(DVec3, DVec3, DVec3, DVec3)> {
        let ent = entities.get(&id)?;
        if ent.kind != "AXIS2_PLACEMENT_3D" {
            return None;
        }
        let a = split_step_args(&ent.args);
        let origin = parse_step_ref(a.get(1)?).and_then(&get_pt)?;
        let z_dir = a
            .get(2)
            .and_then(|s| parse_step_ref(s))
            .and_then(&get_dir)
            .unwrap_or(DVec3::new(0.0, 0.0, 1.0));
        let x_hint = a
            .get(3)
            .and_then(|s| parse_step_ref(s))
            .and_then(&get_dir)
            .unwrap_or_else(|| {
                if z_dir.z.abs() < 0.9 {
                    DVec3::new(0.0, 0.0, 1.0)
                } else {
                    DVec3::new(1.0, 0.0, 0.0)
                }
            });
        let x_dir = (x_hint - z_dir * x_hint.dot(z_dir)).normalize();
        let y_dir = z_dir.cross(x_dir).normalize();
        Some((origin, x_dir, y_dir, z_dir))
    };

    // Helper: extract ordered 3D boundary loop points for a FACE_OUTER_BOUND / FACE_BOUND
    let extract_face_loops = |bound_refs: &[u64]| -> Vec<Vec<DVec3>> {
        let mut loops = Vec::new();
        for &bid in bound_refs {
            let Some(bent) = entities.get(&bid) else { continue };
            let ba = split_step_args(&bent.args);
            let Some(loop_id) = ba.get(1).and_then(|s| parse_step_ref(s)) else { continue };
            let Some(lent) = entities.get(&loop_id) else { continue };
            let la = split_step_args(&lent.args);
            let oe_list = split_step_args(unwrap_parens(la.get(1).map(|s| s.as_str()).unwrap_or("")));
            let mut poly: Vec<DVec3> = Vec::new();
            for oe_tok in oe_list {
                let Some(oe_id) = parse_step_ref(&oe_tok) else { continue };
                let Some(oent) = entities.get(&oe_id) else { continue };
                let oa = split_step_args(&oent.args);
                let Some(ec_id) = oa.get(3).and_then(|s| parse_step_ref(s)) else { continue };
                let orient = oa.get(4).map(|s| s.contains(".T.")).unwrap_or(true);
                let Some(ecent) = entities.get(&ec_id) else { continue };
                let ea = split_step_args(&ecent.args);
                let p_start = ea.get(1).and_then(|s| parse_step_ref(s)).and_then(&get_pt);
                let p_end = ea.get(2).and_then(|s| parse_step_ref(s)).and_then(&get_pt);
                let geom_id = ea.get(3).and_then(|s| parse_step_ref(s));

                let mut edge_pts: Vec<DVec3> = Vec::new();
                if let Some(gid) = geom_id
                    && let Some(gent) = entities.get(&gid)
                {
                    if gent.kind == "CIRCLE"
                        && let (Some(ps), Some(pe)) = (p_start, p_end)
                    {
                        let ga = split_step_args(&gent.args);
                        if let (Some(ax), Some(rad)) = (
                            ga.get(1).and_then(|s| parse_step_ref(s)).and_then(&get_axis2),
                            ga.get(2).and_then(|s| parse_step_f64(s)).map(|r| r * unit_scale),
                        ) {
                            let (c, x, y, _) = ax;
                            let a0 = (ps - c).dot(y).atan2((ps - c).dot(x));
                            let mut a1 = (pe - c).dot(y).atan2((pe - c).dot(x));
                            let full = (ps - pe).length() < 1e-5;
                            let da = if full {
                                std::f64::consts::TAU
                            } else {
                                while a1 <= a0 {
                                    a1 += std::f64::consts::TAU;
                                }
                                a1 - a0
                            };
                            let steps = ((da.abs() / 0.25).ceil() as usize).clamp(6, 36);
                            for k in 0..=steps {
                                let th = a0 + da * (k as f64 / steps as f64);
                                edge_pts.push(c + x * (rad * th.cos()) + y * (rad * th.sin()));
                            }
                        }
                    } else if gent.kind.contains("B_SPLINE_CURVE") {
                        let ga = split_step_args(&gent.args);
                        let cp_list = split_step_args(unwrap_parens(ga.get(2).map(|s| s.as_str()).unwrap_or("")));
                        let cps: Vec<DVec3> = cp_list
                            .iter()
                            .filter_map(|t| parse_step_ref(t).and_then(&get_pt))
                            .collect();
                        if cps.len() >= 2 {
                            edge_pts = cps;
                        }
                    }
                }
                if edge_pts.is_empty()
                    && let (Some(ps), Some(pe)) = (p_start, p_end)
                {
                    edge_pts = vec![ps, pe];
                }
                if !orient {
                    edge_pts.reverse();
                }
                for pt in edge_pts {
                    if poly.last().is_none_or(|prev| (*prev - pt).length() > 1e-6) {
                        poly.push(pt);
                    }
                }
            }
            if poly.len() >= 3 {
                loops.push(poly);
            }
        }
        loops
    };

    // Parse a B_SPLINE_SURFACE_WITH_KNOTS or COMPLEX rational B-spline surface into CadSurfaceData
    let parse_bspline_surface = |surf_ent: &StepEntity| -> Option<CadSurfaceData> {
        let (deg_u, deg_v, cp_rows_str, u_mult_str, v_mult_str, u_knot_str, v_knot_str, weights_opt) =
            if surf_ent.kind == "B_SPLINE_SURFACE_WITH_KNOTS" {
                let a = split_step_args(&surf_ent.args);
                (
                    parse_step_usize(a.get(1)?)?,
                    parse_step_usize(a.get(2)?)?,
                    a.get(3)?.clone(),
                    a.get(8)?.clone(),
                    a.get(9)?.clone(),
                    a.get(10)?.clone(),
                    a.get(11)?.clone(),
                    None::<String>,
                )
            } else if surf_ent.kind == "COMPLEX"
                && surf_ent.args.to_ascii_uppercase().contains("B_SPLINE_SURFACE")
            {
                let up = surf_ent.args.to_ascii_uppercase();
                let extract_sub = |name: &str| -> Option<String> {
                    let pos = up.find(name)?;
                    let after = &surf_ent.args[pos + name.len()..];
                    let lp = after.find('(')?;
                    let mut depth = 0i32;
                    for (idx, ch) in after[lp..].char_indices() {
                        if ch == '(' {
                            depth += 1;
                        } else if ch == ')' {
                            depth -= 1;
                            if depth == 0 {
                                return Some(after[lp + 1..lp + idx].to_owned());
                            }
                        }
                    }
                    None
                };
                let bss = extract_sub("B_SPLINE_SURFACE(")
                    .or_else(|| extract_sub("B_SPLINE_SURFACE "))?;
                let bss_args = split_step_args(&bss);
                let knots_sub = extract_sub("B_SPLINE_SURFACE_WITH_KNOTS")?;
                let ka = split_step_args(&knots_sub);
                let weights_sub = extract_sub("RATIONAL_B_SPLINE_SURFACE");
                (
                    parse_step_usize(bss_args.first()?)?,
                    parse_step_usize(bss_args.get(1)?)?,
                    bss_args.get(2)?.clone(),
                    ka.first()?.clone(),
                    ka.get(1)?.clone(),
                    ka.get(2)?.clone(),
                    ka.get(3)?.clone(),
                    weights_sub,
                )
            } else {
                return None;
            };

        let row_strs = split_step_args(unwrap_parens(&cp_rows_str));
        let nu = row_strs.len();
        if nu < 2 {
            return None;
        }
        let mut grid: Vec<Vec<Vec3>> = Vec::with_capacity(nu);
        let mut nv = 0usize;
        for rs in &row_strs {
            let cols = split_step_args(unwrap_parens(rs));
            let row_pts: Vec<Vec3> = cols
                .iter()
                .filter_map(|t| parse_step_ref(t).and_then(&get_pt))
                .map(|p| Vec3::new(p.x as f32, p.y as f32, p.z as f32))
                .collect();
            if nv == 0 {
                nv = row_pts.len();
            }
            if row_pts.len() != nv || nv < 2 {
                return None;
            }
            grid.push(row_pts);
        }

        let mut weights = vec![vec![1.0_f32; nv]; nu];
        if let Some(w_str) = weights_opt {
            let w_rows = split_step_args(unwrap_parens(unwrap_parens(&w_str)));
            if w_rows.len() == nu {
                for (iu, wr) in w_rows.iter().enumerate() {
                    let w_cols = split_step_args(unwrap_parens(wr));
                    if w_cols.len() == nv {
                        for (iv, wt) in w_cols.iter().enumerate() {
                            if let Some(wv) = parse_step_f64(wt) {
                                weights[iu][iv] = (wv as f32).max(1e-4);
                            }
                        }
                    }
                }
            }
        }

        let expand_knots = |m_str: &str, k_str: &str, n_ctrl: usize, deg: usize| -> Vec<f32> {
            let mults: Vec<usize> = split_step_args(unwrap_parens(m_str))
                .iter()
                .filter_map(|s| parse_step_usize(s))
                .collect();
            let vals: Vec<f64> = split_step_args(unwrap_parens(k_str))
                .iter()
                .filter_map(|s| parse_step_f64(s))
                .collect();
            let mut knots = Vec::new();
            for (&m, &v) in mults.iter().zip(vals.iter()) {
                for _ in 0..m {
                    knots.push(v);
                }
            }
            if knots.len() != n_ctrl + deg + 1 || knots.len() < 4 {
                return clamped_uniform_knots(n_ctrl, deg);
            }
            let kmin = knots[0];
            let kmax = *knots.last().unwrap();
            let span = (kmax - kmin).max(1e-9);
            knots.into_iter().map(|k| ((k - kmin) / span) as f32).collect()
        };

        let du = deg_u.min(nu - 1).max(1);
        let dv = deg_v.min(nv - 1).max(1);
        let knots_u = expand_knots(&u_mult_str, &u_knot_str, nu, du);
        let knots_v = expand_knots(&v_mult_str, &v_knot_str, nv, dv);
        let control_points: Vec<Vec<[f32; 4]>> = grid
            .iter()
            .zip(weights.iter())
            .map(|(row, wrow)| {
                row.iter()
                    .zip(wrow.iter())
                    .map(|(p, &w)| [p.x, p.y, p.z, w])
                    .collect()
            })
            .collect();
        let nurbs = NurbsSurface {
            degree_u: du,
            degree_v: dv,
            control_points,
            knots_u,
            knots_v,
            trim_loop: None,
        };
        Some(CadSurfaceData::new(nurbs, SurfaceRecipe::default()))
    };

    let build_analytic_face = |surf_ent: &StepEntity, loops: &[Vec<DVec3>]| -> Option<CadSurfaceData> {
        let a = split_step_args(&surf_ent.args);
        let loop_pts: Vec<DVec3> = loops.iter().flat_map(|l| l.iter().copied()).collect();
        match surf_ent.kind.as_str() {
            "PLANE" => {
                let (orig, u, v, _n) = parse_step_ref(a.get(1)?).and_then(&get_axis2)?;
                let mut umin = -0.5_f64;
                let mut umax = 0.5_f64;
                let mut vmin = -0.5_f64;
                let mut vmax = 0.5_f64;
                if !loop_pts.is_empty() {
                    umin = f64::INFINITY;
                    umax = f64::NEG_INFINITY;
                    vmin = f64::INFINITY;
                    vmax = f64::NEG_INFINITY;
                    for &p in &loop_pts {
                        let d = p - orig;
                        let pu = d.dot(u);
                        let pv = d.dot(v);
                        umin = umin.min(pu);
                        umax = umax.max(pu);
                        vmin = vmin.min(pv);
                        vmax = vmax.max(pv);
                    }
                    if (umax - umin) < 1e-6 || (vmax - vmin) < 1e-6 {
                        return None;
                    }
                }
                let p00 = orig + u * umin + v * vmin;
                let p10 = orig + u * umax + v * vmin;
                let p01 = orig + u * umin + v * vmax;
                let p11 = orig + u * umax + v * vmax;
                let to_v3 = |p: DVec3| Vec3::new(p.x as f32, p.y as f32, p.z as f32);
                let mut cp_nurbs = vec![vec![Vec3::ZERO; 4]; 4];
                for iu in 0..4 {
                    let su = iu as f64 / 3.0;
                    for iv in 0..4 {
                        let sv = iv as f64 / 3.0;
                        let pt = p00 * ((1.0 - su) * (1.0 - sv))
                            + p10 * (su * (1.0 - sv))
                            + p01 * ((1.0 - su) * sv)
                            + p11 * (su * sv);
                        cp_nurbs[iu][iv] = to_v3(pt);
                    }
                }
                let mut nurbs = NurbsSurface::from_point_grid(cp_nurbs.clone(), 3, 3);
                // If we have a non-rectangular outer loop, attach exact trimmed variational eval!
                if let Some(outer) = loops.first()
                    && outer.len() >= 3
                {
                    let du_span = (umax - umin).max(1e-6);
                    let dv_span = (vmax - vmin).max(1e-6);
                    let trim_uv: Vec<[f64; 2]> = outer
                        .iter()
                        .map(|&p| {
                            let d = p - orig;
                            [
                                ((d.dot(u) - umin) / du_span).clamp(0.0, 1.0),
                                ((d.dot(v) - vmin) / dv_span).clamp(0.0, 1.0),
                            ]
                        })
                        .collect();
                    nurbs.trim_loop = Some(
                        trim_uv
                            .iter()
                            .map(|uv| [uv[0] as f32, uv[1] as f32])
                            .collect(),
                    );
                    let cp_d: Vec<Vec<DVec3>> = cp_nurbs
                        .iter()
                        .map(|row| row.iter().map(|p| DVec3::new(p.x as f64, p.y as f64, p.z as f64)).collect())
                        .collect();
                    let mut trim_edges = Vec::with_capacity(outer.len());
                    for idx in 0..outer.len() {
                        let next = (idx + 1) % outer.len();
                        let uv0 = trim_uv[idx];
                        let uv1 = trim_uv[next];
                        trim_edges.push(TrimmedBoundaryEdge {
                            curve_3d: ExactNurbsCurve::from_points(
                                vec![outer[idx], outer[next]],
                                1,
                                None,
                            ),
                            curve_uv: ExactNurbsCurve::from_points(
                                vec![
                                    DVec3::new(uv0[0], uv0[1], 0.0),
                                    DVec3::new(uv1[0], uv1[1], 0.0),
                                ],
                                1,
                                None,
                            ),
                        });
                    }
                    let var = VariationalBSplineSurface {
                        degree_u: 3,
                        degree_v: 3,
                        knots_u: clamped_uniform_knots(4, 3)
                            .into_iter()
                            .map(|k| k as f64)
                            .collect(),
                        knots_v: clamped_uniform_knots(4, 3)
                            .into_iter()
                            .map(|k| k as f64)
                            .collect(),
                        control_points: cp_d,
                        trim_edges: Some(trim_edges),
                    };
                    return Some(CadSurfaceData::new_exact(
                        nurbs,
                        Some(ExactSurfaceEval::Variational(var)),
                        SurfaceRecipe::default(),
                    ));
                }
                Some(CadSurfaceData::new(nurbs, SurfaceRecipe::default()))
            }
            "CYLINDRICAL_SURFACE" => {
                let (orig, x, y, z) = parse_step_ref(a.get(1)?).and_then(&get_axis2)?;
                let r = parse_step_f64(a.get(2)?)? * unit_scale;
                let (mut tmin, mut tmax, mut zmin, mut zmax) = (0.0, std::f64::consts::TAU, -0.5, 0.5);
                if !loop_pts.is_empty() {
                    zmin = f64::INFINITY;
                    zmax = f64::NEG_INFINITY;
                    let mut angs = Vec::with_capacity(loop_pts.len());
                    for &p in &loop_pts {
                        let d = p - orig;
                        let pz = d.dot(z);
                        zmin = zmin.min(pz);
                        zmax = zmax.max(pz);
                        angs.push(d.dot(y).atan2(d.dot(x)));
                    }
                    let (a0, a1) = unwrap_angular_span(&angs);
                    tmin = a0;
                    tmax = a1;
                }
                let nu = 10usize;
                let nv = 4usize;
                let mut cps = vec![vec![Vec3::ZERO; nv]; nu];
                for iu in 0..nu {
                    let th = tmin + (tmax - tmin) * (iu as f64 / (nu - 1) as f64);
                    let dir = x * th.cos() + y * th.sin();
                    for iv in 0..nv {
                        let zv = zmin + (zmax - zmin) * (iv as f64 / (nv - 1) as f64);
                        let p = orig + dir * r + z * zv;
                        cps[iu][iv] = Vec3::new(p.x as f32, p.y as f32, p.z as f32);
                    }
                }
                Some(CadSurfaceData::new(
                    NurbsSurface::from_point_grid(cps, 3, 3),
                    SurfaceRecipe::default(),
                ))
            }
            "CONICAL_SURFACE" => {
                let (orig, x, y, z) = parse_step_ref(a.get(1)?).and_then(&get_axis2)?;
                let r0 = parse_step_f64(a.get(2)?)? * unit_scale;
                let semi_ang = parse_step_f64(a.get(3)?)?;
                let (mut tmin, mut tmax, mut zmin, mut zmax) = (0.0, std::f64::consts::TAU, 0.0, 1.0);
                if !loop_pts.is_empty() {
                    zmin = f64::INFINITY;
                    zmax = f64::NEG_INFINITY;
                    let mut angs = Vec::new();
                    for &p in &loop_pts {
                        let d = p - orig;
                        zmin = zmin.min(d.dot(z));
                        zmax = zmax.max(d.dot(z));
                        angs.push(d.dot(y).atan2(d.dot(x)));
                    }
                    let (a0, a1) = unwrap_angular_span(&angs);
                    tmin = a0;
                    tmax = a1;
                }
                let nu = 10usize;
                let nv = 4usize;
                let mut cps = vec![vec![Vec3::ZERO; nv]; nu];
                for iu in 0..nu {
                    let th = tmin + (tmax - tmin) * (iu as f64 / (nu - 1) as f64);
                    let dir = x * th.cos() + y * th.sin();
                    for iv in 0..nv {
                        let zv = zmin + (zmax - zmin) * (iv as f64 / (nv - 1) as f64);
                        let rv = (r0 + zv * semi_ang.tan()).max(1e-5);
                        let p = orig + dir * rv + z * zv;
                        cps[iu][iv] = Vec3::new(p.x as f32, p.y as f32, p.z as f32);
                    }
                }
                Some(CadSurfaceData::new(
                    NurbsSurface::from_point_grid(cps, 3, 3),
                    SurfaceRecipe::default(),
                ))
            }
            "SPHERICAL_SURFACE" => {
                let (orig, x, y, z) = parse_step_ref(a.get(1)?).and_then(&get_axis2)?;
                let r = parse_step_f64(a.get(2)?)? * unit_scale;
                let (mut u0, mut u1, mut v0, mut v1) = (
                    0.0,
                    std::f64::consts::TAU,
                    -std::f64::consts::FRAC_PI_2,
                    std::f64::consts::FRAC_PI_2,
                );
                if !loop_pts.is_empty() {
                    let mut angs = Vec::new();
                    v0 = f64::INFINITY;
                    v1 = f64::NEG_INFINITY;
                    for &p in &loop_pts {
                        let d = (p - orig).normalize();
                        angs.push(d.dot(y).atan2(d.dot(x)));
                        let lat = d.dot(z).clamp(-1.0, 1.0).asin();
                        v0 = v0.min(lat);
                        v1 = v1.max(lat);
                    }
                    let (a0, a1) = unwrap_angular_span(&angs);
                    u0 = a0;
                    u1 = a1;
                }
                let nu = 10usize;
                let nv = 8usize;
                let mut cps = vec![vec![Vec3::ZERO; nv]; nu];
                for iu in 0..nu {
                    let th = u0 + (u1 - u0) * (iu as f64 / (nu - 1) as f64);
                    for iv in 0..nv {
                        let ph = v0 + (v1 - v0) * (iv as f64 / (nv - 1) as f64);
                        let p = orig
                            + (x * th.cos() + y * th.sin()) * (r * ph.cos())
                            + z * (r * ph.sin());
                        cps[iu][iv] = Vec3::new(p.x as f32, p.y as f32, p.z as f32);
                    }
                }
                Some(CadSurfaceData::new(
                    NurbsSurface::from_point_grid(cps, 3, 3),
                    SurfaceRecipe::default(),
                ))
            }
            "TOROIDAL_SURFACE" => {
                let (orig, x, y, z) = parse_step_ref(a.get(1)?).and_then(&get_axis2)?;
                let maj = parse_step_f64(a.get(2)?)? * unit_scale;
                let min = parse_step_f64(a.get(3)?)? * unit_scale;
                let nu = 12usize;
                let nv = 10usize;
                let mut cps = vec![vec![Vec3::ZERO; nv]; nu];
                for iu in 0..nu {
                    let u = std::f64::consts::TAU * (iu as f64 / (nu - 1) as f64);
                    let rdir = x * u.cos() + y * u.sin();
                    for iv in 0..nv {
                        let v = std::f64::consts::TAU * (iv as f64 / (nv - 1) as f64);
                        let p = orig + rdir * (maj + min * v.cos()) + z * (min * v.sin());
                        cps[iu][iv] = Vec3::new(p.x as f32, p.y as f32, p.z as f32);
                    }
                }
                Some(CadSurfaceData::new(
                    NurbsSurface::from_point_grid(cps, 3, 3),
                    SurfaceRecipe::default(),
                ))
            }
            _ => None,
        }
    };

    let mut exploded: Vec<(String, CadSurfaceData)> = Vec::new();
    let mut visited_surface_ids: std::collections::BTreeSet<u64> = std::collections::BTreeSet::new();

    // Pass 1: Explode every ADVANCED_FACE
    for (&fid, ent) in &entities {
        if ent.kind != "ADVANCED_FACE" {
            continue;
        }
        let a = split_step_args(&ent.args);
        let label_raw = a.first().map(|s| parse_step_string(s)).unwrap_or_default();
        let bound_refs: Vec<u64> = split_step_args(unwrap_parens(a.get(1).map(|s| s.as_str()).unwrap_or("")))
            .iter()
            .filter_map(|t| parse_step_ref(t))
            .collect();
        let Some(surf_id) = a.get(2).and_then(|s| parse_step_ref(s)) else {
            continue;
        };
        let Some(surf_ent) = entities.get(&surf_id) else {
            continue;
        };
        visited_surface_ids.insert(surf_id);
        let loops = extract_face_loops(&bound_refs);
        let surf_opt = parse_bspline_surface(surf_ent)
            .or_else(|| build_analytic_face(surf_ent, &loops));
        if let Some(sd) = surf_opt {
            let name = if label_raw.is_empty() || label_raw == "NONE" {
                format!("STEP Face #{}", exploded.len() + 1)
            } else {
                format!("{label_raw} #{fid}")
            };
            exploded.push((name, sd));
        }
    }

    // Pass 2: Pick up standalone B-Spline surfaces not referenced by an ADVANCED_FACE
    for (&sid, ent) in &entities {
        if visited_surface_ids.contains(&sid) {
            continue;
        }
        if (ent.kind == "B_SPLINE_SURFACE_WITH_KNOTS"
            || (ent.kind == "COMPLEX" && ent.args.to_ascii_uppercase().contains("B_SPLINE_SURFACE")))
            && let Some(sd) = parse_bspline_surface(ent)
        {
            exploded.push((format!("STEP Surface #{}", exploded.len() + 1), sd));
        }
    }

    if exploded.is_empty() {
        return Err("No supported surfaces found in STEP file".to_owned());
    }
    Ok(exploded)
}

fn unwrap_angular_span(angs: &[f64]) -> (f64, f64) {
    if angs.is_empty() {
        return (0.0, std::f64::consts::TAU);
    }
    let mut sorted: Vec<f64> = angs
        .iter()
        .map(|a| a.rem_euclid(std::f64::consts::TAU))
        .collect();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mut max_gap = 0.0_f64;
    let mut gap_idx = 0usize;
    for i in 0..sorted.len() {
        let next = if i + 1 < sorted.len() {
            sorted[i + 1]
        } else {
            sorted[0] + std::f64::consts::TAU
        };
        let gap = next - sorted[i];
        if gap > max_gap {
            max_gap = gap;
            gap_idx = i;
        }
    }
    if max_gap < 0.35 {
        return (0.0, std::f64::consts::TAU);
    }
    let start = sorted[(gap_idx + 1) % sorted.len()];
    let mut end = sorted[gap_idx];
    if end <= start {
        end += std::f64::consts::TAU;
    }
    (start, end)
}

// ============================================================================
// 7. SOLIDWORKS-STYLE DATUM PLANE WRAP-PROJECT ONTO SURFACE (+ NORMAL OFFSET)
// ============================================================================

/// Result of smoothly wrapping an entire Datum Plane and its hosted sketches onto a surface.
#[derive(Clone, Debug, Default)]
pub struct WrappedDatumPreview {
    /// Wrapped preview curves of the Datum Plane border + grid lines.
    pub plane_grid_curves: Vec<Vec<Vec3>>,
    /// Wrapped preview curves of every hosted sketch curve.
    pub sketch_curves: Vec<(Vec<Vec3>, Vec<Vec3>, bool)>,
    /// Indices of sharp corner vertices in each corresponding `sketch_curves` polyline.
    pub sketch_sharp_corners: Vec<Vec<usize>>,
    /// Surface anchor point where the Datum Plane center touches the target surface.
    pub anchor_world: Option<Vec3>,
}

/// Evaluates a smooth SolidWorks-style Wrap-Project of an entire Datum Plane + all hosted sketches
/// onto `target_surface`, displacing every point smoothly by `normal_offset` along the surface normal.
pub fn compute_wrap_datum_plane_to_surface(
    plane: &DatumPlaneData,
    hosted_sketches: &[&SketchData],
    target_surface: &CadSurfaceData,
    target_tf: &Transform,
    normal_offset: f32,
) -> WrappedDatumPreview {
    let mut out = WrappedDatumPreview::default();
    let (p_origin, p_u, p_v, p_n) = plane.world_axes();

    // 1. Anchor Datum Plane center to target surface (closest point & local surface tangent frame)
    let (_anchor_uv, anchor_pos, anchor_n_raw, _) =
        target_surface.closest_uv_world(p_origin, target_tf);
    let anchor_n = if anchor_n_raw.dot(p_n) < 0.0 {
        -anchor_n_raw
    } else {
        anchor_n_raw
    };
    out.anchor_world = Some(anchor_pos + anchor_n * normal_offset);

    // Build orthonormal tangent basis on the surface aligned with Datum Plane (U, V)
    let surf_u0 = (p_u - anchor_n * p_u.dot(anchor_n)).normalize_or(p_u);
    let surf_v0 = anchor_n.cross(surf_u0).normalize_or(p_v);

    // Smooth Wrap-Project function:
    // Marches smoothly from anchor_pos along geodesic tangent steps across the target surface so
    // arc-lengths on the Datum Plane wrap faithfully around curved flanks without planar skew,
    // then applies exact normal_offset (+ outward / - inward).
    let wrap_point = |world_on_plane: Vec3| -> (Vec3, Vec3) {
        let rel = world_on_plane - p_origin;
        let du = rel.dot(p_u);
        let dv = rel.dot(p_v);
        let dist = (du * du + dv * dv).sqrt();
        if dist < 1e-5 {
            return (anchor_pos + anchor_n * normal_offset, anchor_n);
        }

        let steps = ((dist / 0.14).ceil() as usize).clamp(4, 36);
        let step_len = dist / steps as f32;
        let dir_u = du / dist;
        let dir_v = dv / dist;

        let mut cur_p = anchor_pos;
        let mut cur_n = anchor_n;
        let mut cur_t = (surf_u0 * dir_u + surf_v0 * dir_v).normalize_or(surf_u0);

        for _ in 0..steps {
            let probe = cur_p + cur_t * step_len;
            let (_, next_p, next_n_raw, _) = target_surface.closest_uv_world(probe, target_tf);
            let next_n = if next_n_raw.dot(cur_n) < 0.0 {
                -next_n_raw
            } else {
                next_n_raw
            };
            let moved = next_p - cur_p;
            if moved.length_squared() > 1e-8 {
                let tang = (moved - next_n * moved.dot(next_n)).normalize_or(cur_t);
                // Parallel transport tangent onto new tangent plane
                cur_t = (cur_t - next_n * cur_t.dot(next_n)).normalize_or(tang);
            } else {
                cur_t = (cur_t - next_n * cur_t.dot(next_n)).normalize_or(cur_t);
            }
            cur_p = next_p;
            cur_n = next_n;
        }
        (cur_p + cur_n * normal_offset, cur_n)
    };

    // 2. Wrap Datum Plane boundary & subtle 3x3 grid lines for crystal-clear visual feedback
    let hw = (plane.size[0] * 0.5).max(0.1);
    let hh = (plane.size[1] * 0.5).max(0.1);
    for row in 0..=4 {
        let fv = -1.0 + 2.0 * (row as f32 / 4.0);
        let mut line = Vec::with_capacity(21);
        for k in 0..=20 {
            let fu = -1.0 + 2.0 * (k as f32 / 20.0);
            let wp = p_origin + p_u * (fu * hw) + p_v * (fv * hh);
            line.push(wrap_point(wp).0);
        }
        out.plane_grid_curves.push(line);
    }
    for col in 0..=4 {
        let fu = -1.0 + 2.0 * (col as f32 / 4.0);
        let mut line = Vec::with_capacity(21);
        for k in 0..=20 {
            let fv = -1.0 + 2.0 * (k as f32 / 20.0);
            let wp = p_origin + p_u * (fu * hw) + p_v * (fv * hh);
            line.push(wrap_point(wp).0);
        }
        out.plane_grid_curves.push(line);
    }

    // 3. Wrap every evaluated curve of every sketch hosted on this Datum Plane,
    //    preserving exact sharp corner vertices and subdividing long straight edges so
    //    sharp-edged sketches stay crisp while conforming smoothly to curved surfaces.
    for sk in hosted_sketches {
        let entries = sk.evaluated_segments_with_options(p_n, 0.012, false);
        for entry in entries {
            if entry.is_construction || entry.polyline.len() < 2 {
                continue;
            }
            let closed = entry.polyline.len() >= 3
                && entry
                    .polyline
                    .first()
                    .zip(entry.polyline.last())
                    .is_some_and(|(a, b)| a.distance(*b) < 1e-3);

            // Clean consecutive duplicate vertices on the source Datum Plane
            let raw_end = if closed {
                entry.polyline.len() - 1
            } else {
                entry.polyline.len()
            };
            let mut clean: Vec<Vec3> = Vec::with_capacity(raw_end);
            for &pt in &entry.polyline[..raw_end] {
                if clean.last().is_none_or(|prev| prev.distance(pt) > 1e-5) {
                    clean.push(pt);
                }
            }
            if clean.len() < 2 {
                continue;
            }

            // Detect sharp corners on the flat Datum Plane before surface wrapping (~23 deg)
            let m = clean.len();
            let mut is_corner = vec![false; m];
            for i in 0..m {
                if !closed && (i == 0 || i + 1 == m) {
                    is_corner[i] = true;
                    continue;
                }
                let prev = clean[(i + m - 1) % m];
                let curr = clean[i];
                let next = clean[(i + 1) % m];
                let d_in = (curr - prev).normalize_or_zero();
                let d_out = (next - curr).normalize_or_zero();
                if d_in.length_squared() > 0.5 && d_out.length_squared() > 0.5 && d_in.dot(d_out) < 0.92 {
                    is_corner[i] = true;
                }
            }

            // Subdivide long straight edges so sharp polygons conform to curved surfaces
            let mut dense: Vec<Vec3> = Vec::with_capacity(m * 2);
            let mut sharp_indices: Vec<usize> = Vec::new();
            let seg_count = if closed { m } else { m - 1 };
            for i in 0..seg_count {
                let a = clean[i];
                let b = clean[(i + 1) % m];
                if is_corner[i] {
                    sharp_indices.push(dense.len());
                }
                dense.push(a);
                let len = a.distance(b);
                let subs = ((len / 0.14).ceil() as usize).clamp(1, 24);
                for s in 1..subs {
                    let t = s as f32 / subs as f32;
                    dense.push(a.lerp(b, t));
                }
            }
            if !closed {
                sharp_indices.push(dense.len());
                dense.push(clean[m - 1]);
            } else if let Some(&first) = dense.first() {
                dense.push(first);
            }

            let mut w_pts = Vec::with_capacity(dense.len());
            let mut w_nrms = Vec::with_capacity(dense.len());
            for &pt in &dense {
                let (wp, wn) = wrap_point(pt);
                w_pts.push(wp);
                w_nrms.push(wn);
            }
            if w_pts.len() >= 2 {
                out.sketch_curves.push((w_pts, w_nrms, closed));
                out.sketch_sharp_corners.push(sharp_indices);
            }
        }
    }

    out
}

/// Converts a `WrappedDatumPreview` into a single clean 3D Fit-Point Bezier `SketchData`
/// containing all smoothly wrapped curves while keeping sharp corners razor-sharp
/// (plus wrapped Datum Plane border if sketches are empty).
pub fn build_sketch_from_wrapped_datum(preview: &WrappedDatumPreview) -> Option<SketchData> {
    let mut sketch = SketchData {
        support: SketchPlaneSupport::None3D,
        ..Default::default()
    };

    let mut append_curve = |pts: &[Vec3], closed: bool, sharp_corners: &[usize]| {
        if pts.len() < 2 {
            return;
        }
        let last_idx = if closed && pts.len() >= 3 && pts[0].distance(*pts.last().unwrap()) < 1e-3 {
            pts.len() - 1
        } else {
            pts.len()
        };
        if last_idx < 2 {
            return;
        }

        // Collect sorted unique sharp corner anchors within [0..last_idx]
        let mut anchors: Vec<usize> = sharp_corners
            .iter()
            .copied()
            .filter(|&idx| idx < last_idx)
            .collect();
        anchors.sort_unstable();
        anchors.dedup();

        // Helper: measure max perpendicular deviation of a span from its straight chord
        let span_max_dev = |span_indices: &[usize]| -> f32 {
            if span_indices.len() <= 2 {
                return 0.0;
            }
            let a = pts[span_indices[0]];
            let b = pts[*span_indices.last().unwrap()];
            let ab = b - a;
            let ab_len2 = ab.length_squared();
            let mut max_d = 0.0_f32;
            for &idx in &span_indices[1..span_indices.len() - 1] {
                let p = pts[idx];
                let d = if ab_len2 > 1e-10 {
                    let t = ((p - a).dot(ab) / ab_len2).clamp(0.0, 1.0);
                    p.distance(a + ab * t)
                } else {
                    p.distance(a)
                };
                if d > max_d {
                    max_d = d;
                }
            }
            max_d
        };

        let mut fit_pts: Vec<Vec3> = Vec::new();
        let mut fit_is_corner: Vec<bool> = Vec::new();

        let has_sharp = if closed {
            anchors.len() >= 2
        } else {
            anchors.iter().any(|&a| a > 0 && a + 1 < last_idx)
                || (anchors.contains(&0) && anchors.contains(&(last_idx - 1)) && anchors.len() == 2)
        };

        if has_sharp {
            // Walk span-by-span between consecutive sharp corners so every corner is preserved
            // exactly and straight spans stay minimal straight segments.
            let span_pairs: Vec<Vec<usize>> = if closed {
                let mut pairs = Vec::with_capacity(anchors.len());
                for ci in 0..anchors.len() {
                    let s = anchors[ci];
                    let e = anchors[(ci + 1) % anchors.len()];
                    let mut idxs = Vec::new();
                    let mut cur = s;
                    loop {
                        idxs.push(cur);
                        if cur == e && idxs.len() > 1 {
                            break;
                        }
                        cur = (cur + 1) % last_idx;
                        if idxs.len() > last_idx + 1 {
                            break;
                        }
                    }
                    pairs.push(idxs);
                }
                pairs
            } else {
                let mut stops = anchors.clone();
                if stops.first().copied() != Some(0) {
                    stops.insert(0, 0);
                }
                if stops.last().copied() != Some(last_idx - 1) {
                    stops.push(last_idx - 1);
                }
                stops
                    .windows(2)
                    .map(|w| (w[0]..=w[1]).collect::<Vec<usize>>())
                    .collect()
            };

            for (si, span) in span_pairs.iter().enumerate() {
                if span.len() < 2 {
                    continue;
                }
                let start_pt = pts[span[0]];
                let end_pt = pts[*span.last().unwrap()];
                let chord = start_pt.distance(end_pt);
                let is_straight = span_max_dev(span) < (chord * 0.002).max(1.5e-3);

                if si == 0 {
                    fit_pts.push(start_pt);
                    fit_is_corner.push(true);
                }
                if !is_straight && span.len() > 2 {
                    let stride = (span.len() / 8).max(1);
                    let mut k = stride;
                    while k + 1 < span.len() {
                        let p = pts[span[k]];
                        if fit_pts.last().is_none_or(|prev| prev.distance(p) > 1e-4)
                            && p.distance(end_pt) > 1e-4
                        {
                            fit_pts.push(p);
                            fit_is_corner.push(false);
                        }
                        k += stride;
                    }
                }
                let is_closing_back = closed && si + 1 == span_pairs.len();
                if !is_closing_back
                    && fit_pts.last().is_none_or(|prev| prev.distance(end_pt) > 1e-4)
                {
                    fit_pts.push(end_pt);
                    fit_is_corner.push(true);
                }
            }
        } else {
            // Smooth curve with no sharp corners: compact adaptive knot sampling
            let stride = (last_idx / 16).max(1);
            let mut k = 0usize;
            while k < last_idx {
                if fit_pts.last().is_none_or(|prev| prev.distance(pts[k]) > 1e-4) {
                    fit_pts.push(pts[k]);
                    fit_is_corner.push(false);
                }
                k += stride;
            }
            if !closed
                && fit_pts
                    .last()
                    .is_none_or(|prev| prev.distance(pts[last_idx - 1]) > 1e-4)
            {
                fit_pts.push(pts[last_idx - 1]);
                fit_is_corner.push(false);
            }
        }

        if fit_pts.len() < 2 {
            return;
        }
        let n = fit_pts.len();
        let mut pt_indices = Vec::with_capacity(n);
        let mut handles = Vec::with_capacity(n);
        for i in 0..n {
            let p = fit_pts[i];
            let has_prev = i > 0 || closed;
            let has_next = i + 1 < n || closed;
            let prev_idx = if i > 0 { i - 1 } else { n - 1 };
            let next_idx = if i + 1 < n { i + 1 } else { 0 };
            let prev = if has_prev { fit_pts[prev_idx] } else { p };
            let next = if has_next { fit_pts[next_idx] } else { p };

            let d_in = (p - prev).normalize_or_zero();
            let d_out = (next - p).normalize_or_zero();
            let sharp_3d = has_prev
                && has_next
                && d_in.length_squared() > 0.5
                && d_out.length_squared() > 0.5
                && d_in.dot(d_out) < 0.90;
            let is_corner_pt = fit_is_corner.get(i).copied().unwrap_or(false) || sharp_3d;

            let pidx = sketch.add_point(p);
            pt_indices.push(pidx);

            if is_corner_pt {
                // Keep sharp corners crisp! Straight corner-to-corner spans use zero handles;
                // curved spans entering/leaving a corner use one-sided tangents that never round the corner.
                let prev_is_corner = has_prev && fit_is_corner.get(prev_idx).copied().unwrap_or(false);
                let next_is_corner = has_next && fit_is_corner.get(next_idx).copied().unwrap_or(false);
                let in_off = if !has_prev || prev_is_corner {
                    Vec3::ZERO
                } else {
                    (prev - p) * (1.0 / 3.0)
                };
                let out_off = if !has_next || next_is_corner {
                    Vec3::ZERO
                } else {
                    (next - p) * (1.0 / 3.0)
                };
                handles.push(PointBezierHandle {
                    point_idx: pidx,
                    mode: BezierHandleMode::Free,
                    in_offset: in_off.to_array(),
                    out_offset: out_off.to_array(),
                });
            } else {
                let tang = (next - prev) * (1.0 / 6.0);
                handles.push(PointBezierHandle {
                    point_idx: pidx,
                    mode: BezierHandleMode::Auto,
                    in_offset: (-tang).to_array(),
                    out_offset: tang.to_array(),
                });
            }
        }
        let id = sketch.alloc_id();
        sketch.segments.push(CurveSegment {
            id,
            kind: CurvePrimitiveKind::BezierHandles,
            point_indices: pt_indices.clone(),
            closed: closed && pt_indices.len() >= 3,
            is_construction: false,
            weights: vec![1.0; pt_indices.len()],
            bezier_degree: 3,
            nurbs_degree: 3,
            auto_degree: false,
            nurbs_knots: Vec::new(),
            handles,
            plane_normal: None,
            expanded: false,
        });
    };

    if !preview.sketch_curves.is_empty() {
        for (idx, (pts, _, closed)) in preview.sketch_curves.iter().enumerate() {
            let corners = preview
                .sketch_sharp_corners
                .get(idx)
                .map(|v| v.as_slice())
                .unwrap_or(&[]);
            append_curve(pts, *closed, corners);
        }
    } else if preview.plane_grid_curves.len() >= 10 {
        // If the Datum Plane had no sketches yet, wrap its outer border so user still gets a curve!
        let top = &preview.plane_grid_curves[4];
        let bot = &preview.plane_grid_curves[0];
        let left = &preview.plane_grid_curves[5];
        let right = &preview.plane_grid_curves[9];
        append_curve(top, false, &[]);
        append_curve(bot, false, &[]);
        append_curve(left, false, &[]);
        append_curve(right, false, &[]);
    }

    (!sketch.segments.is_empty()).then_some(sketch)
}
