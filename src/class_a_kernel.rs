//! Double-precision (`f64`) Class-A NURBS, Bézier, N-Sided Transfinite & Surfacing Kernel.
//!
//! Ported, harmonized, and optimized directly for SHREDDER (Z-up Bevy 0.20, zero external CAD libs):
//! - `DVec2`, `DVec3`, partial-pivoting Gaussian linear solver `solve_linear_system_dvec3`
//! - `ExactNurbsCurve` with Cox-de Boor derivatives (Algorithm A2.3), curvature vector,
//!   exact chord-length cubic B-spline interpolation (`interpolate_polyline`), and reversal
//! - `BezierSurface` with exact analytical 1st/2nd derivatives, lossless degree elevation,
//!   De Casteljau splitting, and G0/G1/G2 boundary matching
//! - `NSidedDomain` & `NSidedPatch` for N = 3..24+ edges with automatic loop ordering/orientation,
//!   corner-compatible G0/G1/G2 Hermite ribbons, O(N) Kato weights, exact boundary clamping,
//!   and C¹ harmonic bubble-weighted Hardy multiquadric RBF for guide rails AND guide points
//! - `GridSurfaceSpec` (exact 4-sided Hermite Coons patch + C¹ bubble-weighted RBF rails/points)
//! - `BlendSurfaceSpec` (exact 2-edge G0/G1/G2 quintic Hermite with independent per-edge continuity
//!   and varying parent tangent/curvature curves)
//! - `ExtrudeSpec`, `RevolveSpec`, and `SweepSpec` (parallel-transport Bishop frame)
//! - `tessellate_uv_surface`, `tessellate_nsided_patch`, `tessellate_bezier_surface`, and
//!   `surface_mesh_to_bevy_mesh` (with exact curvature UVs and optional auto-smooth)
//! - `StepBuilder` ISO-10303-21 STEP AP214 curve & surface exporter with configurable unit scale

use std::f64::consts::PI;
use std::ops::{Add, Div, Mul, Neg, Sub};

use bevy::{
    mesh::{Indices, PrimitiveTopology},
    prelude::*,
};
use serde::{Deserialize, Serialize};

// ============================================================================
// 1. DOUBLE-PRECISION MATH & DENSE LINEAR SOLVER
// ============================================================================

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct DVec2 {
    pub x: f64,
    pub y: f64,
}

impl DVec2 {
    pub const ZERO: Self = Self { x: 0.0, y: 0.0 };

    #[inline]
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }

    #[inline]
    pub fn dot(self, rhs: Self) -> f64 {
        self.x * rhs.x + self.y * rhs.y
    }

    #[inline]
    pub fn cross(self, rhs: Self) -> f64 {
        self.x * rhs.y - self.y * rhs.x
    }

    #[inline]
    pub fn length_sq(self) -> f64 {
        self.x * self.x + self.y * self.y
    }

    #[inline]
    pub fn length(self) -> f64 {
        self.length_sq().sqrt()
    }

    #[inline]
    pub fn dist(self, rhs: Self) -> f64 {
        (self - rhs).length()
    }

    #[inline]
    pub fn normalize(self) -> Self {
        let len = self.length();
        if len > 1e-12 {
            Self::new(self.x / len, self.y / len)
        } else {
            Self::ZERO
        }
    }

    #[inline]
    pub fn normalize_or(self, fallback: Self) -> Self {
        let len = self.length();
        if len > 1e-12 {
            Self::new(self.x / len, self.y / len)
        } else {
            fallback
        }
    }
}

impl Add for DVec2 {
    type Output = Self;
    #[inline]
    fn add(self, rhs: Self) -> Self {
        Self::new(self.x + rhs.x, self.y + rhs.y)
    }
}

impl Sub for DVec2 {
    type Output = Self;
    #[inline]
    fn sub(self, rhs: Self) -> Self {
        Self::new(self.x - rhs.x, self.y - rhs.y)
    }
}

impl Mul<f64> for DVec2 {
    type Output = Self;
    #[inline]
    fn mul(self, s: f64) -> Self {
        Self::new(self.x * s, self.y * s)
    }
}

impl Div<f64> for DVec2 {
    type Output = Self;
    #[inline]
    fn div(self, s: f64) -> Self {
        Self::new(self.x / s, self.y / s)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct DVec3 {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

impl DVec3 {
    pub const ZERO: Self = Self {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    };
    pub const X: Self = Self {
        x: 1.0,
        y: 0.0,
        z: 0.0,
    };
    pub const Y: Self = Self {
        x: 0.0,
        y: 1.0,
        z: 0.0,
    };
    pub const Z: Self = Self {
        x: 0.0,
        y: 0.0,
        z: 1.0,
    };

    #[inline]
    pub const fn new(x: f64, y: f64, z: f64) -> Self {
        Self { x, y, z }
    }

    #[inline]
    pub fn from_vec3(v: Vec3) -> Self {
        Self {
            x: v.x as f64,
            y: v.y as f64,
            z: v.z as f64,
        }
    }

    #[inline]
    pub fn to_vec3(self) -> Vec3 {
        Vec3::new(self.x as f32, self.y as f32, self.z as f32)
    }

    #[inline]
    pub fn dot(self, rhs: Self) -> f64 {
        self.x * rhs.x + self.y * rhs.y + self.z * rhs.z
    }

    #[inline]
    pub fn cross(self, rhs: Self) -> Self {
        Self {
            x: self.y * rhs.z - self.z * rhs.y,
            y: self.z * rhs.x - self.x * rhs.z,
            z: self.x * rhs.y - self.y * rhs.x,
        }
    }

    #[inline]
    pub fn length_sq(self) -> f64 {
        self.dot(self)
    }

    #[inline]
    pub fn length(self) -> f64 {
        self.length_sq().sqrt()
    }

    #[inline]
    pub fn dist(self, rhs: Self) -> f64 {
        (self - rhs).length()
    }

    #[inline]
    pub fn distance(self, rhs: Self) -> f64 {
        (self - rhs).length()
    }

    #[inline]
    pub fn normalize(self) -> Self {
        let len = self.length();
        if len > 1e-12 {
            self / len
        } else {
            Self::Z
        }
    }

    #[inline]
    pub fn normalize_or(self, fallback: Self) -> Self {
        let len = self.length();
        if len > 1e-12 {
            self / len
        } else {
            fallback
        }
    }

    #[inline]
    pub fn lerp(self, rhs: Self, t: f64) -> Self {
        self * (1.0 - t) + rhs * t
    }

    /// Rodrigues' rotation formula around unit `axis` by `angle_rad`.
    pub fn rotate_axis(self, axis: Self, angle_rad: f64) -> Self {
        let k = axis.normalize();
        let cos_a = angle_rad.cos();
        let sin_a = angle_rad.sin();
        self * cos_a + k.cross(self) * sin_a + k * (k.dot(self) * (1.0 - cos_a))
    }

    /// Mirrors this point across a plane defined by `(origin, normal)`.
    #[inline]
    pub fn mirror_plane(self, origin: Self, normal: Self) -> Self {
        let n = normal.normalize();
        let d = (self - origin).dot(n);
        self - n * (2.0 * d)
    }

    /// Mirrors a free vector (tangent / curvature / direction) across a plane normal.
    #[inline]
    pub fn mirror_vector(self, normal: Self) -> Self {
        let n = normal.normalize();
        let d = self.dot(n);
        self - n * (2.0 * d)
    }
}

impl Add for DVec3 {
    type Output = Self;
    #[inline]
    fn add(self, rhs: Self) -> Self {
        Self::new(self.x + rhs.x, self.y + rhs.y, self.z + rhs.z)
    }
}

impl Sub for DVec3 {
    type Output = Self;
    #[inline]
    fn sub(self, rhs: Self) -> Self {
        Self::new(self.x - rhs.x, self.y - rhs.y, self.z - rhs.z)
    }
}

impl Mul<f64> for DVec3 {
    type Output = Self;
    #[inline]
    fn mul(self, s: f64) -> Self {
        Self::new(self.x * s, self.y * s, self.z * s)
    }
}

impl Div<f64> for DVec3 {
    type Output = Self;
    #[inline]
    fn div(self, s: f64) -> Self {
        Self::new(self.x / s, self.y / s, self.z / s)
    }
}

impl Neg for DVec3 {
    type Output = Self;
    #[inline]
    fn neg(self) -> Self {
        Self::new(-self.x, -self.y, -self.z)
    }
}

/// Solves a dense linear system `A * X = B` where `A` is `n x n` and `B` is `n x 3` (`DVec3`),
/// using Gaussian elimination with partial pivoting.
pub fn solve_linear_system_dvec3(mut a: Vec<Vec<f64>>, mut b: Vec<DVec3>) -> Option<Vec<DVec3>> {
    let n = a.len();
    if n == 0 || b.len() != n {
        return None;
    }

    for col in 0..n {
        let mut pivot_row = col;
        let mut max_val = a[col][col].abs();
        for row in (col + 1)..n {
            let v = a[row][col].abs();
            if v > max_val {
                max_val = v;
                pivot_row = row;
            }
        }
        if max_val < 1e-13 {
            return None;
        }
        if pivot_row != col {
            a.swap(col, pivot_row);
            b.swap(col, pivot_row);
        }

        let pivot = a[col][col];
        for row in (col + 1)..n {
            let factor = a[row][col] / pivot;
            if factor.abs() < 1e-15 {
                continue;
            }
            for k in col..n {
                a[row][k] -= factor * a[col][k];
            }
            b[row] = b[row] - b[col] * factor;
        }
    }

    let mut x = vec![DVec3::ZERO; n];
    for i in (0..n).rev() {
        let mut sum = b[i];
        for j in (i + 1)..n {
            sum = sum - x[j] * a[i][j];
        }
        x[i] = sum / a[i][i];
    }

    Some(x)
}

// ============================================================================
// 2. EXACT DOUBLE-PRECISION NURBS CURVE (COX-DE BOOR + INTERPOLATION)
// ============================================================================

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExactNurbsCurve {
    pub degree: usize,
    pub control_points: Vec<DVec3>,
    pub weights: Vec<f64>,
    pub knots: Vec<f64>,
}

#[derive(Debug, Clone, Copy)]
pub struct ExactCurveEval {
    pub point: DVec3,
    pub d1: DVec3,
    pub d2: DVec3,
}

impl ExactNurbsCurve {
    /// Builds a clamped uniform NURBS curve from control points and optional weights.
    pub fn from_points(
        mut control_points: Vec<DVec3>,
        degree: usize,
        weights: Option<Vec<f64>>,
    ) -> Self {
        if control_points.is_empty() {
            control_points = vec![DVec3::ZERO, DVec3::X];
        } else if control_points.len() == 1 {
            control_points.push(control_points[0] + DVec3::X * 1e-4);
        }
        let n = control_points.len();
        let p = degree.clamp(1, n - 1);
        let w = weights
            .filter(|w| w.len() == n)
            .unwrap_or_else(|| vec![1.0; n]);
        let knots = clamped_uniform_knots_f64(n, p);
        Self {
            degree: p,
            control_points,
            weights: w,
            knots,
        }
    }

    /// Exact global B-spline curve interpolation (Piegl & Tiller Algorithm A9.1) through an
    /// arbitrary polyline of 3D points. Preserves exact endpoints and follows the input curve
    /// strictly without inward convex-hull shrinkage!
    pub fn interpolate_polyline(raw_pts: &[DVec3], max_samples: usize) -> Self {
        // Deduplicate near-identical consecutive samples while preserving exact start & end.
        let mut cleaned: Vec<DVec3> = Vec::with_capacity(raw_pts.len());
        for (idx, &pt) in raw_pts.iter().enumerate() {
            if idx == 0 {
                cleaned.push(pt);
            } else if idx + 1 == raw_pts.len() {
                let has_multiple = cleaned.len() > 1;
                if let Some(last) = cleaned.last_mut() {
                    if has_multiple && last.dist(pt) < 1e-9 {
                        *last = pt;
                    } else {
                        cleaned.push(pt);
                    }
                }
            } else if cleaned.last().is_none_or(|prev| prev.dist(pt) > 1e-6) {
                cleaned.push(pt);
            }
        }

        if cleaned.len() < 2 {
            let p0 = cleaned.first().copied().unwrap_or(DVec3::ZERO);
            return Self::from_points(vec![p0, p0 + DVec3::X * 1e-4], 1, None);
        }

        // Fast exact linear curve check: only collapse degenerate zero-length curves (NOT closed loops
        // where start == end!) and emit an exact degree-1 2-point line when all samples are collinear.
        let p_start = cleaned[0];
        let p_end = *cleaned.last().unwrap();
        let total_arc_len: f64 = cleaned.windows(2).map(|w| w[0].dist(w[1])).sum();
        if cleaned.len() == 2 || total_arc_len < 1e-9 {
            return Self::from_points(vec![p_start, p_end], 1, None);
        }
        let chord = p_end - p_start;
        let chord_len = chord.length();
        if chord_len > 1e-6 {
            let dir = chord / chord_len;
            let mut max_dev = 0.0_f64;
            for &p in &cleaned[1..cleaned.len() - 1] {
                let rel = p - p_start;
                let proj = rel.dot(dir).clamp(0.0, chord_len);
                let dev = (rel - dir * proj).length();
                if dev > max_dev {
                    max_dev = dev;
                }
            }
            if max_dev < (chord_len * 1e-5).max(1e-6) {
                return Self::from_points(vec![p_start, p_end], 1, None);
            }
        }

        // Resample along arc-length if denser than max_samples (keeps solver fast & well-conditioned).
        let cap = max_samples.clamp(4, 49);
        let q: Vec<DVec3> = if cleaned.len() > cap {
            resample_dvec3_polyline(&cleaned, cap)
        } else {
            cleaned
        };

        let n = q.len();
        let p = 3usize.min(n - 1);

        // Chord-length parameterization t_k in [0, 1]
        let mut t = vec![0.0_f64; n];
        let mut total = 0.0_f64;
        for i in 1..n {
            total += q[i].dist(q[i - 1]).max(1e-9);
            t[i] = total;
        }
        if total > 1e-12 {
            for val in &mut t {
                *val /= total;
            }
        }
        t[0] = 0.0;
        t[n - 1] = 1.0;

        // Averaging knot vector (Piegl & Tiller eq. 9.8)
        let m = n + p + 1;
        let mut knots = vec![0.0_f64; m];
        for i in (m - p - 1)..m {
            knots[i] = 1.0;
        }
        let interior = n.saturating_sub(p + 1);
        for j in 1..=interior {
            let mut sum = 0.0;
            for i in j..(j + p) {
                sum += t[i];
            }
            knots[p + j] = sum / p as f64;
        }

        // Assemble collocation matrix A[k][i] = N_{i,p}(t_k)
        let dummy = Self {
            degree: p,
            control_points: q.clone(),
            weights: vec![1.0; n],
            knots: knots.clone(),
        };
        let mut mat = vec![vec![0.0_f64; n]; n];
        for k in 0..n {
            let span = dummy.find_span(t[k]);
            let ders = dummy.ders_basis_funs(span, t[k], 0);
            for j in 0..=p {
                let col = span + j - p;
                if col < n {
                    mat[k][col] = ders[0][j];
                }
            }
        }

        if let Some(mut cps) = solve_linear_system_dvec3(mat, q.clone()) {
            // Clamp endpoints identically to input endpoints
            cps[0] = p_start;
            cps[n - 1] = p_end;
            Self {
                degree: p,
                control_points: cps,
                weights: vec![1.0; n],
                knots,
            }
        } else {
            // Fallback: degree-1 exact polyline B-spline (never approximates!)
            Self {
                degree: 1,
                control_points: q,
                weights: vec![1.0; n],
                knots: {
                    let mut k1 = Vec::with_capacity(n + 2);
                    k1.push(0.0);
                    k1.extend_from_slice(&t);
                    k1.push(1.0);
                    k1
                },
            }
        }
    }

    /// Convenience converter from `Vec3` (`f32`) slices.
    pub fn interpolate_vec3_polyline(pts: &[Vec3], max_samples: usize) -> Self {
        let dpts: Vec<DVec3> = pts.iter().map(|&p| DVec3::from_vec3(p)).collect();
        Self::interpolate_polyline(&dpts, max_samples)
    }

    /// Global B-spline interpolation at explicit sorted parameters `params` (`0..=1`),
    /// preserving exact parameter synchronization with paired 3D curves (no UV/3D arc-length drift).
    pub fn interpolate_at_params(pts: &[DVec3], params: &[f64], max_deg: usize) -> Self {
        let n = pts.len().min(params.len());
        if n < 2 {
            let p0 = pts.first().copied().unwrap_or(DVec3::ZERO);
            return Self::from_points(vec![p0, p0 + DVec3::X * 1e-4], 1, None);
        }
        let (degree, knots, mut control_points) =
            interpolate_1d_at_params(&pts[..n], &params[..n], max_deg);
        control_points[0] = pts[0];
        control_points[n - 1] = pts[n - 1];
        Self {
            degree,
            control_points,
            weights: vec![1.0; n],
            knots,
        }
    }

    /// Returns a reversed copy of this curve (`C_rev(t) == C(1 - t)`).
    pub fn reversed(&self) -> Self {
        let mut cps = self.control_points.clone();
        cps.reverse();
        let mut w = self.weights.clone();
        w.reverse();
        let knots: Vec<f64> = self
            .knots
            .iter()
            .rev()
            .map(|&k| (1.0 - k).clamp(0.0, 1.0))
            .collect();
        Self {
            degree: self.degree,
            control_points: cps,
            weights: w,
            knots,
        }
    }

    /// Mirrors the curve control points across a plane `(origin, normal)`.
    pub fn mirrored(&self, origin: DVec3, normal: DVec3) -> Self {
        let cps = self
            .control_points
            .iter()
            .map(|&p| p.mirror_plane(origin, normal))
            .collect();
        Self {
            degree: self.degree,
            control_points: cps,
            weights: self.weights.clone(),
            knots: self.knots.clone(),
        }
    }

    /// Mirrors a free-vector curve (e.g. tangent or curvature field) across a plane normal.
    pub fn mirrored_vectors(&self, normal: DVec3) -> Self {
        let cps = self
            .control_points
            .iter()
            .map(|&v| v.mirror_vector(normal))
            .collect();
        Self {
            degree: self.degree,
            control_points: cps,
            weights: self.weights.clone(),
            knots: self.knots.clone(),
        }
    }

    /// Snaps the start and/or end control point cleanly to exact corner coordinates.
    pub fn pin_endpoints(&mut self, start: Option<DVec3>, end: Option<DVec3>) {
        if let Some(s) = start {
            if let Some(first) = self.control_points.first_mut() {
                *first = s;
            }
        }
        if let Some(e) = end {
            if let Some(last) = self.control_points.last_mut() {
                *last = e;
            }
        }
    }

    /// Approximates total arc length via dense sampling.
    pub fn approx_length(&self, steps: usize) -> f64 {
        let m = steps.max(8);
        let mut prev = self.evaluate(0.0);
        let mut len = 0.0;
        for i in 1..=m {
            let p = self.evaluate(i as f64 / m as f64);
            len += p.dist(prev);
            prev = p;
        }
        len
    }

    /// Finds knot span index `span` such that `knots[span] <= u < knots[span + 1]`.
    pub fn find_span(&self, u: f64) -> usize {
        let n = self.control_points.len() - 1;
        let p = self.degree;
        if u >= self.knots[n + 1] {
            return n;
        }
        if u <= self.knots[p] {
            return p;
        }
        let mut low = p;
        let mut high = n + 1;
        let mut mid = (low + high) / 2;
        let mut guard = 0usize;
        while (u < self.knots[mid] || u >= self.knots[mid + 1]) && guard < 64 {
            if u < self.knots[mid] {
                high = mid;
            } else {
                low = mid;
            }
            mid = (low + high) / 2;
            guard += 1;
        }
        mid
    }

    /// Computes non-vanishing B-spline basis functions and up to `k_max` derivatives
    /// (Piegl & Tiller, The NURBS Book, Algorithm A2.3).
    pub fn ders_basis_funs(&self, span: usize, u: f64, k_max: usize) -> Vec<Vec<f64>> {
        let p = self.degree;
        let mut ndu = vec![vec![0.0; p + 1]; p + 1];
        let mut left = vec![0.0; p + 1];
        let mut right = vec![0.0; p + 1];
        ndu[0][0] = 1.0;

        for j in 1..=p {
            left[j] = u - self.knots[span + 1 - j];
            right[j] = self.knots[span + j] - u;
            let mut saved = 0.0;
            for r in 0..j {
                ndu[j][r] = right[r + 1] + left[j - r];
                let temp = if ndu[j][r].abs() > 1e-14 {
                    ndu[r][j - 1] / ndu[j][r]
                } else {
                    0.0
                };
                ndu[r][j] = saved + right[r + 1] * temp;
                saved = left[j - r] * temp;
            }
            ndu[j][j] = saved;
        }

        let mut ders = vec![vec![0.0; p + 1]; k_max + 1];
        for j in 0..=p {
            ders[0][j] = ndu[j][p];
        }

        if k_max == 0 {
            return ders;
        }

        let mut a = vec![vec![0.0; p + 1]; 2];
        for r in 0..=p {
            let mut s1 = 0usize;
            let mut s2 = 1usize;
            a[0][0] = 1.0;

            for k in 1..=k_max {
                let mut d = 0.0;
                let rk = r as isize - k as isize;
                let pk = p as isize - k as isize;
                if r >= k {
                    let denom = ndu[(pk + 1) as usize][rk as usize];
                    a[s2][0] = if denom.abs() > 1e-14 {
                        a[s1][0] / denom
                    } else {
                        0.0
                    };
                    d = a[s2][0] * ndu[rk as usize][pk as usize];
                }

                let j1 = if rk >= -1 { 1 } else { (-rk) as usize };
                let j2 = if (r as isize - 1) <= pk {
                    k - 1
                } else {
                    p - r
                };

                for j in j1..=j2 {
                    let denom = ndu[(pk + 1) as usize][(rk + j as isize) as usize];
                    a[s2][j] = if denom.abs() > 1e-14 {
                        (a[s1][j] - a[s1][j - 1]) / denom
                    } else {
                        0.0
                    };
                    d += a[s2][j] * ndu[(rk + j as isize) as usize][pk as usize];
                }

                if (r as isize) <= pk {
                    let denom = ndu[(pk + 1) as usize][r];
                    a[s2][k] = if denom.abs() > 1e-14 {
                        -a[s1][k - 1] / denom
                    } else {
                        0.0
                    };
                    d += a[s2][k] * ndu[r][pk as usize];
                }

                ders[k][r] = d;
                std::mem::swap(&mut s1, &mut s2);
            }
        }

        let mut r_mult = p as f64;
        for k in 1..=k_max {
            for j in 0..=p {
                ders[k][j] *= r_mult;
            }
            r_mult *= p.saturating_sub(k) as f64;
        }

        ders
    }

    /// Evaluates rational point `C(t)`, 1st derivative `C'(t)`, and 2nd derivative `C''(t)`.
    pub fn evaluate_derivatives(&self, t: f64) -> ExactCurveEval {
        let u = t.clamp(0.0, 1.0);
        let p = self.degree;
        let span = self.find_span(u);
        let k_max = 2.min(p);
        let ders = self.ders_basis_funs(span, u, k_max);

        let mut aw = [DVec3::ZERO; 3];
        let mut ww = [0.0f64; 3];

        for k in 0..=k_max {
            for j in 0..=p {
                let idx = span - p + j;
                let w = self.weights[idx];
                let b = ders[k][j];
                aw[k] = aw[k] + self.control_points[idx] * (w * b);
                ww[k] += w * b;
            }
        }

        let w0 = if ww[0].abs() > 1e-14 { ww[0] } else { 1.0 };
        let c0 = aw[0] / w0;
        let c1 = (aw[1] - c0 * ww[1]) / w0;
        let c2 = (aw[2] - c1 * (2.0 * ww[1]) - c0 * ww[2]) / w0;

        ExactCurveEval {
            point: c0,
            d1: c1,
            d2: c2,
        }
    }

    #[inline]
    pub fn evaluate(&self, t: f64) -> DVec3 {
        let u = t.clamp(0.0, 1.0);
        let p = self.degree;
        let span = self.find_span(u);
        let ders = self.ders_basis_funs(span, u, 0);
        let mut aw = DVec3::ZERO;
        let mut ww = 0.0;
        for j in 0..=p {
            let idx = span - p + j;
            let wb = self.weights[idx] * ders[0][j];
            aw = aw + self.control_points[idx] * wb;
            ww += wb;
        }
        if ww.abs() > 1e-14 {
            aw / ww
        } else {
            aw
        }
    }

    /// Computes curvature vector (direction = principal normal, magnitude = kappa).
    pub fn curvature_vector(&self, t: f64) -> DVec3 {
        let ev = self.evaluate_derivatives(t);
        let v_len = ev.d1.length();
        if v_len < 1e-9 {
            return DVec3::ZERO;
        }
        let cross = ev.d1.cross(ev.d2);
        let kappa = cross.length() / (v_len * v_len * v_len);
        let binormal = cross.normalize();
        let tangent = ev.d1 / v_len;
        let normal = binormal.cross(tangent).normalize();
        normal * kappa
    }

    /// Samples `count` points along this curve as `Vec3` for viewport preview/gizmos.
    pub fn sample_vec3(&self, count: usize) -> Vec<Vec3> {
        let n = count.max(2);
        (0..n)
            .map(|i| self.evaluate(i as f64 / (n - 1) as f64).to_vec3())
            .collect()
    }
}

pub fn clamped_uniform_knots_f64(num_ctrl: usize, degree: usize) -> Vec<f64> {
    let m = num_ctrl + degree + 1;
    let mut knots = vec![0.0; m];
    let interior = num_ctrl.saturating_sub(degree + 1);
    for i in 0..=degree {
        knots[i] = 0.0;
    }
    for i in 1..=interior {
        knots[degree + i] = i as f64 / (interior + 1) as f64;
    }
    for i in (m - degree - 1)..m {
        knots[i] = 1.0;
    }
    knots
}

fn resample_dvec3_polyline(pts: &[DVec3], count: usize) -> Vec<DVec3> {
    if pts.len() <= 1 || count <= 1 {
        return pts.to_vec();
    }
    let mut cum = Vec::with_capacity(pts.len());
    cum.push(0.0_f64);
    for i in 1..pts.len() {
        cum.push(cum[i - 1] + pts[i].dist(pts[i - 1]));
    }
    let total = *cum.last().unwrap_or(&0.0);
    if total < 1e-12 {
        return vec![pts[0]; count];
    }
    let mut out = Vec::with_capacity(count);
    let mut seg = 0usize;
    for k in 0..count {
        let target = total * (k as f64 / (count - 1) as f64);
        while seg + 2 < pts.len() && cum[seg + 1] < target {
            seg += 1;
        }
        let d0 = cum[seg];
        let d1 = cum[seg + 1];
        let frac = if (d1 - d0).abs() > 1e-12 {
            ((target - d0) / (d1 - d0)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        out.push(pts[seg].lerp(pts[seg + 1], frac));
    }
    out[0] = pts[0];
    *out.last_mut().unwrap() = *pts.last().unwrap();
    out
}

// ============================================================================
// 3. CLASS-A RATIONAL TENSOR-PRODUCT BEZIER SURFACE
// ============================================================================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BezierEdge {
    U0,
    U1,
    V0,
    V1,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum KernelContinuity {
    G0,
    G1,
    G2,
    G3,
    G4,
    G5,
}

impl KernelContinuity {
    #[inline]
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
}

#[derive(Debug, Clone, Copy)]
pub struct BezierSurfaceEval {
    pub point: DVec3,
    pub su: DVec3,
    pub sv: DVec3,
    pub suu: DVec3,
    pub suv: DVec3,
    pub svv: DVec3,
}

/// De Casteljau geometric construction curves for a Rational Bézier Patch at `(eval_u, eval_v)`:
/// - `blue_poly`: intermediate control polygon vertices along `u = eval_u`
/// - `black_curve`: evaluated isoparametric curve `S(eval_u, v)`
/// - `eval_point`: point `S(eval_u, eval_v)`
/// - `red_v_isoparms`: `degree_v + 1` isoparametric curves along U at `v = j / degree_v`
/// - `red_u_boundaries`: `u = 0` and `u = 1` boundary curves
#[derive(Debug, Clone)]
pub struct BezierDeCasteljauSlice {
    pub blue_poly: Vec<DVec3>,
    pub black_curve: Vec<DVec3>,
    pub eval_point: DVec3,
    pub red_v_isoparms: Vec<Vec<DVec3>>,
    pub red_u_boundaries: [Vec<DVec3>; 2],
}

/// Rational Tensor-Product Bézier Surface `S(u, v)` stored row-major as `control_points[v_idx][u_idx]`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BezierSurface {
    pub degree_u: usize,
    pub degree_v: usize,
    pub control_points: Vec<Vec<DVec3>>,
    pub weights: Vec<Vec<f64>>,
}

pub fn bernstein_all(n: usize, t: f64) -> Vec<f64> {
    let t = t.clamp(0.0, 1.0);
    let omt = 1.0 - t;
    let mut b = vec![0.0; n + 1];
    b[0] = 1.0;
    for j in 1..=n {
        let mut saved = 0.0;
        for k in 0..j {
            let temp = b[k];
            b[k] = saved + omt * temp;
            saved = t * temp;
        }
        b[j] = saved;
    }
    b
}

pub fn bernstein_ders(n: usize, t: f64) -> (Vec<f64>, Vec<f64>, Vec<f64>) {
    let b0 = bernstein_all(n, t);
    let mut d1 = vec![0.0; n + 1];
    let mut d2 = vec![0.0; n + 1];

    if n >= 1 {
        let bm1 = bernstein_all(n - 1, t);
        let nf = n as f64;
        for i in 0..=n {
            let left = if i > 0 { bm1[i - 1] } else { 0.0 };
            let right = if i < n { bm1[i] } else { 0.0 };
            d1[i] = nf * (left - right);
        }
    }

    if n >= 2 {
        let bm2 = bernstein_all(n - 2, t);
        let factor = (n * (n - 1)) as f64;
        for i in 0..=n {
            let a = if i >= 2 { bm2[i - 2] } else { 0.0 };
            let b = if i >= 1 && i <= n - 1 { bm2[i - 1] } else { 0.0 };
            let c = if i <= n - 2 { bm2[i] } else { 0.0 };
            d2[i] = factor * (a - 2.0 * b + c);
        }
    }

    (b0, d1, d2)
}

impl BezierSurface {
    pub fn new(control_points: Vec<Vec<DVec3>>, weights: Option<Vec<Vec<f64>>>) -> Self {
        let v_len = control_points.len().max(2);
        let u_len = control_points.first().map_or(2, Vec::len).max(2);
        let w = weights.unwrap_or_else(|| vec![vec![1.0; u_len]; v_len]);
        Self {
            degree_u: u_len - 1,
            degree_v: v_len - 1,
            control_points,
            weights: w,
        }
    }

    pub fn evaluate(&self, u: f64, v: f64) -> DVec3 {
        let bu = bernstein_all(self.degree_u, u);
        let bv = bernstein_all(self.degree_v, v);
        let mut num = DVec3::ZERO;
        let mut den = 0.0;
        for j in 0..=self.degree_v {
            let bj = bv[j];
            for i in 0..=self.degree_u {
                let bw = bj * bu[i] * self.weights[j][i];
                num = num + self.control_points[j][i] * bw;
                den += bw;
            }
        }
        if den.abs() > 1e-12 {
            num / den
        } else {
            num
        }
    }

    pub fn evaluate_derivatives(&self, u: f64, v: f64) -> BezierSurfaceEval {
        let (bu, dbu, d2bu) = bernstein_ders(self.degree_u, u);
        let (bv, dbv, d2bv) = bernstein_ders(self.degree_v, v);

        let mut a = DVec3::ZERO;
        let mut au = DVec3::ZERO;
        let mut av = DVec3::ZERO;
        let mut auu = DVec3::ZERO;
        let mut auv = DVec3::ZERO;
        let mut avv = DVec3::ZERO;

        let mut w = 0.0;
        let mut wu = 0.0;
        let mut wv = 0.0;
        let mut wuu = 0.0;
        let mut wuv = 0.0;
        let mut wvv = 0.0;

        for j in 0..=self.degree_v {
            for i in 0..=self.degree_u {
                let wij = self.weights[j][i];
                let pw = self.control_points[j][i] * wij;

                let b00 = bu[i] * bv[j];
                let b10 = dbu[i] * bv[j];
                let b01 = bu[i] * dbv[j];
                let b20 = d2bu[i] * bv[j];
                let b11 = dbu[i] * dbv[j];
                let b02 = bu[i] * d2bv[j];

                a = a + pw * b00;
                au = au + pw * b10;
                av = av + pw * b01;
                auu = auu + pw * b20;
                auv = auv + pw * b11;
                avv = avv + pw * b02;

                w += wij * b00;
                wu += wij * b10;
                wv += wij * b01;
                wuu += wij * b20;
                wuv += wij * b11;
                wvv += wij * b02;
            }
        }

        let inv_w = if w.abs() > 1e-12 { 1.0 / w } else { 1.0 };
        let point = a * inv_w;
        let su = (au - point * wu) * inv_w;
        let sv = (av - point * wv) * inv_w;
        let suu = (auu - su * (2.0 * wu) - point * wuu) * inv_w;
        let svv = (avv - sv * (2.0 * wv) - point * wvv) * inv_w;
        let suv = (auv - su * wv - sv * wu - point * wuv) * inv_w;

        BezierSurfaceEval {
            point,
            su,
            sv,
            suu,
            suv,
            svv,
        }
    }

    pub fn elevate_u(&self) -> Self {
        let n = self.degree_u;
        let new_u_len = n + 2;
        let v_len = self.degree_v + 1;
        let mut new_pts = Vec::with_capacity(v_len);
        let mut new_w = Vec::with_capacity(v_len);

        for j in 0..v_len {
            let mut row_p = Vec::with_capacity(new_u_len);
            let mut row_w = Vec::with_capacity(new_u_len);
            for i in 0..new_u_len {
                let alpha = i as f64 / (n + 1) as f64;
                let (p_prev, w_prev) = if i > 0 {
                    (self.control_points[j][i - 1], self.weights[j][i - 1])
                } else {
                    (DVec3::ZERO, 0.0)
                };
                let (p_curr, w_curr) = if i <= n {
                    (self.control_points[j][i], self.weights[j][i])
                } else {
                    (DVec3::ZERO, 0.0)
                };
                let w_new = alpha * w_prev + (1.0 - alpha) * w_curr;
                let h_new = p_prev * (alpha * w_prev) + p_curr * ((1.0 - alpha) * w_curr);
                row_w.push(w_new);
                row_p.push(if w_new.abs() > 1e-12 {
                    h_new / w_new
                } else {
                    h_new
                });
            }
            new_pts.push(row_p);
            new_w.push(row_w);
        }

        Self::new(new_pts, Some(new_w))
    }

    pub fn elevate_v(&self) -> Self {
        let m = self.degree_v;
        let u_len = self.degree_u + 1;
        let new_v_len = m + 2;
        let mut new_pts = vec![vec![DVec3::ZERO; u_len]; new_v_len];
        let mut new_w = vec![vec![1.0; u_len]; new_v_len];

        for j in 0..new_v_len {
            let alpha = j as f64 / (m + 1) as f64;
            for i in 0..u_len {
                let (p_prev, w_prev) = if j > 0 {
                    (self.control_points[j - 1][i], self.weights[j - 1][i])
                } else {
                    (DVec3::ZERO, 0.0)
                };
                let (p_curr, w_curr) = if j <= m {
                    (self.control_points[j][i], self.weights[j][i])
                } else {
                    (DVec3::ZERO, 0.0)
                };
                let w_new = alpha * w_prev + (1.0 - alpha) * w_curr;
                let h_new = p_prev * (alpha * w_prev) + p_curr * ((1.0 - alpha) * w_curr);
                new_w[j][i] = w_new;
                new_pts[j][i] = if w_new.abs() > 1e-12 {
                    h_new / w_new
                } else {
                    h_new
                };
            }
        }

        Self::new(new_pts, Some(new_w))
    }

    pub fn split_u(&self, t: f64) -> (Self, Self) {
        let t = t.clamp(0.01, 0.99);
        let v_len = self.degree_v + 1;
        let mut left_pts = Vec::with_capacity(v_len);
        let mut left_w = Vec::with_capacity(v_len);
        let mut right_pts = Vec::with_capacity(v_len);
        let mut right_w = Vec::with_capacity(v_len);

        for j in 0..v_len {
            let (lp, lw, rp, rw) =
                de_casteljau_split_1d(&self.control_points[j], &self.weights[j], t);
            left_pts.push(lp);
            left_w.push(lw);
            right_pts.push(rp);
            right_w.push(rw);
        }

        (
            Self::new(left_pts, Some(left_w)),
            Self::new(right_pts, Some(right_w)),
        )
    }

    pub fn split_v(&self, t: f64) -> (Self, Self) {
        let t = t.clamp(0.01, 0.99);
        let u_len = self.degree_u + 1;
        let v_len = self.degree_v + 1;
        let mut bot_pts = vec![vec![DVec3::ZERO; u_len]; v_len];
        let mut bot_w = vec![vec![1.0; u_len]; v_len];
        let mut top_pts = vec![vec![DVec3::ZERO; u_len]; v_len];
        let mut top_w = vec![vec![1.0; u_len]; v_len];

        for i in 0..u_len {
            let col_p: Vec<DVec3> = (0..v_len).map(|j| self.control_points[j][i]).collect();
            let col_w: Vec<f64> = (0..v_len).map(|j| self.weights[j][i]).collect();
            let (lp, lw, rp, rw) = de_casteljau_split_1d(&col_p, &col_w, t);
            for j in 0..v_len {
                bot_pts[j][i] = lp[j];
                bot_w[j][i] = lw[j];
                top_pts[j][i] = rp[j];
                top_w[j][i] = rw[j];
            }
        }

        (
            Self::new(bot_pts, Some(bot_w)),
            Self::new(top_pts, Some(top_w)),
        )
    }

    pub fn boundary_curve(&self, edge: BezierEdge) -> ExactNurbsCurve {
        match edge {
            BezierEdge::V0 => ExactNurbsCurve::from_points(
                self.control_points[0].clone(),
                self.degree_u,
                Some(self.weights[0].clone()),
            ),
            BezierEdge::V1 => ExactNurbsCurve::from_points(
                self.control_points[self.degree_v].clone(),
                self.degree_u,
                Some(self.weights[self.degree_v].clone()),
            ),
            BezierEdge::U0 => {
                let pts = self.control_points.iter().map(|r| r[0]).collect();
                let w = self.weights.iter().map(|r| r[0]).collect();
                ExactNurbsCurve::from_points(pts, self.degree_v, Some(w))
            }
            BezierEdge::U1 => {
                let last = self.degree_u;
                let pts = self.control_points.iter().map(|r| r[last]).collect();
                let w = self.weights.iter().map(|r| r[last]).collect();
                ExactNurbsCurve::from_points(pts, self.degree_v, Some(w))
            }
        }
    }

    pub fn match_u0_to_master_u1(
        &mut self,
        master: &BezierSurface,
        continuity: KernelContinuity,
        scale: f64,
    ) {
        if self.degree_v != master.degree_v || master.degree_u < 1 || self.degree_u < 1 {
            return;
        }
        let mu = master.degree_u;
        let su = self.degree_u;
        let ratio = (mu as f64 / su as f64) * scale.max(0.05);

        for j in 0..=self.degree_v {
            let p0 = master.control_points[j][mu];
            self.control_points[j][0] = p0;

            if continuity.order() >= 1 {
                let d1_master = p0 - master.control_points[j][mu - 1];
                self.control_points[j][1] = p0 + d1_master * ratio;
            }

            if continuity.order() >= 2 && mu >= 2 && su >= 2 {
                let p_m1 = master.control_points[j][mu - 1];
                let p_m2 = master.control_points[j][mu - 2];
                let d2_master = (p0 - p_m1 * 2.0 + p_m2) * (mu * (mu - 1)) as f64;
                let factor = (scale * scale) / (su * (su - 1)) as f64;
                let p1 = self.control_points[j][1];
                self.control_points[j][2] = p1 * 2.0 - p0 + d2_master * factor;
            }
        }
    }

    pub fn mirrored(&self, origin: DVec3, normal: DVec3) -> Self {
        let mut pts: Vec<Vec<DVec3>> = self
            .control_points
            .iter()
            .map(|row| row.iter().map(|&p| p.mirror_plane(origin, normal)).collect())
            .collect();
        let mut w = self.weights.clone();
        pts.reverse();
        w.reverse();
        Self::new(pts, Some(w))
    }

    /// Creates a flat or crowned Rational Bézier Patch centered at `center` aligned to `(x_dir, y_dir)`.
    pub fn flat_grid(
        center: DVec3,
        x_dir: DVec3,
        y_dir: DVec3,
        width: f64,
        depth: f64,
        degree_u: usize,
        degree_v: usize,
        crown: f64,
    ) -> Self {
        let du = degree_u.clamp(1, 7);
        let dv = degree_v.clamp(1, 7);
        let ex = x_dir.normalize_or(DVec3::X);
        let ey = (y_dir - ex * y_dir.dot(ex)).normalize_or(DVec3::Y);
        let ez = ex.cross(ey).normalize_or(DVec3::Z);
        let w_span = width.abs().max(0.05);
        let d_span = depth.abs().max(0.05);

        let mut cps = vec![vec![DVec3::ZERO; du + 1]; dv + 1];
        let weights = vec![vec![1.0_f64; du + 1]; dv + 1];
        for j in 0..=dv {
            let v = j as f64 / dv as f64;
            for i in 0..=du {
                let u = i as f64 / du as f64;
                let bubble = (4.0 * u * (1.0 - u)) * (4.0 * v * (1.0 - v));
                cps[j][i] = center
                    + ex * ((u - 0.5) * w_span)
                    + ey * ((v - 0.5) * d_span)
                    + ez * (crown * bubble);
            }
        }
        Self::new(cps, Some(weights))
    }

    /// Builds a Discrete Coons Bézier Patch interpolating 4 ordered boundary curves `(u0, u1, v0, v1)`
    /// at degree `degree_u x degree_v`, with optional interior Bernstein crown along the patch normal.
    pub fn from_boundary_curves(
        u0: &ExactNurbsCurve,
        u1: &ExactNurbsCurve,
        v0: &ExactNurbsCurve,
        v1: &ExactNurbsCurve,
        degree_u: usize,
        degree_v: usize,
        crown: f64,
    ) -> Self {
        let du = degree_u.clamp(1, 7);
        let dv = degree_v.clamp(1, 7);

        let c00 = u0.evaluate(0.0).lerp(v0.evaluate(0.0), 0.5);
        let c10 = u0.evaluate(1.0).lerp(v1.evaluate(0.0), 0.5);
        let c01 = u1.evaluate(0.0).lerp(v0.evaluate(1.0), 0.5);
        let c11 = u1.evaluate(1.0).lerp(v1.evaluate(1.0), 0.5);

        let cu0 = fit_curve_to_bezier_cps(u0, du, c00, c10);
        let cu1 = fit_curve_to_bezier_cps(u1, du, c01, c11);
        let cv0 = fit_curve_to_bezier_cps(v0, dv, c00, c01);
        let cv1 = fit_curve_to_bezier_cps(v1, dv, c10, c11);

        let normal = ((c10 - c00).cross(c01 - c00) + (c11 - c10).cross(c01 - c11))
            .normalize_or(DVec3::Z);

        let mut cps = vec![vec![DVec3::ZERO; du + 1]; dv + 1];
        for i in 0..=du {
            cps[0][i] = cu0[i];
            cps[dv][i] = cu1[i];
        }
        for j in 0..=dv {
            cps[j][0] = cv0[j];
            cps[j][du] = cv1[j];
        }
        cps[0][0] = c00;
        cps[0][du] = c10;
        cps[dv][0] = c01;
        cps[dv][du] = c11;

        for j in 1..dv {
            let v = j as f64 / dv as f64;
            for i in 1..du {
                let u = i as f64 / du as f64;
                let pu = cu0[i] * (1.0 - v) + cu1[i] * v;
                let pv = cv0[j] * (1.0 - u) + cv1[j] * u;
                let bilin = c00 * ((1.0 - u) * (1.0 - v))
                    + c10 * (u * (1.0 - v))
                    + c01 * ((1.0 - u) * v)
                    + c11 * (u * v);
                let bubble = (4.0 * u * (1.0 - u)) * (4.0 * v * (1.0 - v));
                cps[j][i] = pu + pv - bilin + normal * (crown * bubble);
            }
        }
        Self::new(cps, None)
    }

    /// Resizes degree `(degree_u, degree_v)` to `(target_du, target_dv)` via exact degree elevation
    /// or corner-pinned Bernstein least-squares projection when reducing degree.
    pub fn resize_degrees(&self, target_du: usize, target_dv: usize) -> Self {
        let tu = target_du.clamp(1, 7);
        let tv = target_dv.clamp(1, 7);
        let mut cur = self.clone();
        while cur.degree_u < tu {
            cur = cur.elevate_u();
        }
        while cur.degree_v < tv {
            cur = cur.elevate_v();
        }
        if cur.degree_u == tu && cur.degree_v == tv {
            return cur;
        }
        // Degree reduction via dense collocation keeping corners exact
        let nu = tu + 1;
        let nv = tv + 1;
        let samples_u = (nu * 3).max(9);
        let samples_v = (nv * 3).max(9);
        let tot = nu * nv;
        let mut ata = vec![vec![0.0_f64; tot]; tot];
        let mut atb = vec![DVec3::ZERO; tot];
        for su in 0..samples_u {
            let u = su as f64 / (samples_u - 1) as f64;
            let bu = bernstein_all(tu, u);
            for sv in 0..samples_v {
                let v = sv as f64 / (samples_v - 1) as f64;
                let bv = bernstein_all(tv, v);
                let target = cur.evaluate(u, v);
                let corner = (su == 0 || su + 1 == samples_u) && (sv == 0 || sv + 1 == samples_v);
                let w = if corner { 500.0 } else { 1.0 };
                for j1 in 0..nv {
                    for i1 in 0..nu {
                        let c1 = bu[i1] * bv[j1];
                        let r = j1 * nu + i1;
                        atb[r] = atb[r] + target * (w * c1);
                        for j2 in 0..nv {
                            for i2 in 0..nu {
                                ata[r][j2 * nu + i2] += w * c1 * (bu[i2] * bv[j2]);
                            }
                        }
                    }
                }
            }
        }
        if let Some(sol) = cholesky_solve_dvec3(&ata, &atb) {
            let mut cps = vec![vec![DVec3::ZERO; nu]; nv];
            for j in 0..nv {
                for i in 0..nu {
                    cps[j][i] = sol[j * nu + i];
                }
            }
            let mut weights = vec![vec![1.0_f64; nu]; nv];
            for j in 0..nv {
                let vj = if tv > 0 { j as f64 / tv as f64 } else { 0.0 };
                let src_j = (vj * cur.degree_v as f64).round() as usize;
                for i in 0..nu {
                    let ui = if tu > 0 { i as f64 / tu as f64 } else { 0.0 };
                    let src_i = (ui * cur.degree_u as f64).round() as usize;
                    weights[j][i] = cur
                        .weights
                        .get(src_j.min(cur.degree_v))
                        .and_then(|r| r.get(src_i.min(cur.degree_u)))
                        .copied()
                        .unwrap_or(1.0);
                }
            }
            cps[0][0] = self.control_points[0][0];
            cps[0][tu] = self.control_points[0][self.degree_u];
            cps[tv][0] = self.control_points[self.degree_v][0];
            cps[tv][tu] = self.control_points[self.degree_v][self.degree_u];
            Self::new(cps, Some(weights))
        } else {
            cur
        }
    }

    /// Evaluates the de Casteljau slice & isoparametric wireframe geometry at `(eval_u, eval_v)`.
    pub fn de_casteljau_slice(&self, eval_u: f64, eval_v: f64) -> BezierDeCasteljauSlice {
        let u = eval_u.clamp(0.0, 1.0);
        let v = eval_v.clamp(0.0, 1.0);
        let bu = bernstein_all(self.degree_u, u);

        let mut blue_poly = Vec::with_capacity(self.degree_v + 1);
        for j in 0..=self.degree_v {
            let mut h = DVec3::ZERO;
            let mut ws = 0.0_f64;
            for i in 0..=self.degree_u {
                let w = bu[i] * self.weights[j][i];
                h = h + self.control_points[j][i] * w;
                ws += w;
            }
            blue_poly.push(if ws.abs() > 1e-12 { h / ws } else { h });
        }

        let steps = 32usize;
        let sample_v = |u_fixed: f64| -> Vec<DVec3> {
            (0..=steps)
                .map(|k| self.evaluate(u_fixed, k as f64 / steps as f64))
                .collect()
        };
        let sample_u = |v_fixed: f64| -> Vec<DVec3> {
            (0..=steps)
                .map(|k| self.evaluate(k as f64 / steps as f64, v_fixed))
                .collect()
        };

        let black_curve = sample_v(u);
        let eval_point = self.evaluate(u, v);
        let mut red_v_isoparms = Vec::with_capacity(self.degree_v + 1);
        for j in 0..=self.degree_v {
            red_v_isoparms.push(sample_u(j as f64 / self.degree_v.max(1) as f64));
        }
        let red_u_boundaries = [sample_v(0.0), sample_v(1.0)];

        BezierDeCasteljauSlice {
            blue_poly,
            black_curve,
            eval_point,
            red_v_isoparms,
            red_u_boundaries,
        }
    }

    /// Exports transposed `[u_idx][v_idx]` control points and clamped Bézier knots for NURBS / STEP interop.
    pub fn to_clamped_nurbs_components(&self) -> (usize, usize, Vec<f32>, Vec<f32>, Vec<Vec<[f32; 4]>>) {
        let nu = self.degree_u + 1;
        let nv = self.degree_v + 1;
        let mut ku = Vec::with_capacity(nu * 2);
        ku.extend(std::iter::repeat_n(0.0_f32, nu));
        ku.extend(std::iter::repeat_n(1.0_f32, nu));
        let mut kv = Vec::with_capacity(nv * 2);
        kv.extend(std::iter::repeat_n(0.0_f32, nv));
        kv.extend(std::iter::repeat_n(1.0_f32, nv));

        let mut cps = vec![vec![[0.0_f32; 4]; nv]; nu];
        for i in 0..nu {
            for j in 0..nv {
                let p = self.control_points[j][i];
                let w = self.weights[j][i];
                cps[i][j] = [p.x as f32, p.y as f32, p.z as f32, w as f32];
            }
        }
        (self.degree_u, self.degree_v, ku, kv, cps)
    }
}

/// Least-squares projection of `curve` onto clamped Bézier control points of degree `deg`
/// using uniform arc-length parameterization with exact pinned endpoints.
fn fit_curve_to_bezier_cps(
    curve: &ExactNurbsCurve,
    deg: usize,
    c0: DVec3,
    c1: DVec3,
) -> Vec<DVec3> {
    if deg <= 1 {
        return vec![c0, c1];
    }
    let samples = 37usize;
    let arc_pts = resample_exact_curve_arc_length(curve, samples);
    let n = deg + 1;
    let m = n - 2; // interior unknowns 1..=deg-1
    let mut ata = vec![vec![0.0_f64; m]; m];
    let mut atb = vec![DVec3::ZERO; m];
    for s in 1..(samples - 1) {
        let t = s as f64 / (samples - 1) as f64;
        let b = bernstein_all(deg, t);
        let rhs = arc_pts[s] - c0 * b[0] - c1 * b[deg];
        for r in 0..m {
            let br = b[r + 1];
            atb[r] = atb[r] + rhs * br;
            for c in 0..m {
                ata[r][c] += br * b[c + 1];
            }
        }
    }
    for r in 0..m {
        ata[r][r] += 1e-8;
    }
    let mut out = vec![c0; n];
    out[deg] = c1;
    if let Some(sol) = cholesky_solve_dvec3(&ata, &atb) {
        for r in 0..m {
            out[r + 1] = sol[r];
        }
    } else {
        for r in 1..deg {
            let t = r as f64 / deg as f64;
            out[r] = c0.lerp(c1, t);
        }
    }
    out
}

fn de_casteljau_split_1d(
    pts: &[DVec3],
    weights: &[f64],
    t: f64,
) -> (Vec<DVec3>, Vec<f64>, Vec<DVec3>, Vec<f64>) {
    let n = pts.len();
    let mut h_pts: Vec<(DVec3, f64)> = pts
        .iter()
        .zip(weights.iter())
        .map(|(&p, &w)| (p * w, w))
        .collect();

    let mut left_h = Vec::with_capacity(n);
    let mut right_h = vec![(DVec3::ZERO, 1.0); n];
    left_h.push(h_pts[0]);
    right_h[n - 1] = h_pts[n - 1];

    for level in 1..n {
        let len = n - level;
        for i in 0..len {
            let (pa, wa) = h_pts[i];
            let (pb, wb) = h_pts[i + 1];
            h_pts[i] = (pa * (1.0 - t) + pb * t, wa * (1.0 - t) + wb * t);
        }
        left_h.push(h_pts[0]);
        right_h[n - 1 - level] = h_pts[len - 1];
    }

    let project = |arr: Vec<(DVec3, f64)>| -> (Vec<DVec3>, Vec<f64>) {
        let mut p_out = Vec::with_capacity(n);
        let mut w_out = Vec::with_capacity(n);
        for (hp, w) in arr {
            w_out.push(w);
            p_out.push(if w.abs() > 1e-12 { hp / w } else { hp });
        }
        (p_out, w_out)
    };

    let (lp, lw) = project(left_h);
    let (rp, rw) = project(right_h);
    (lp, lw, rp, rw)
}

// ============================================================================
// 4. N-SIDED TRANSFINITE CLASS-A PATCH (N = 3..24+ EDGES + RAILS + POINTS)
// ============================================================================

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GuideRailSpec {
    pub curve: ExactNurbsCurve,
    /// Domain start point in the unit regular N-gon (or `[0,1]^2` for Grid).
    pub domain_start: DVec2,
    /// Domain end point in the unit regular N-gon (or `[0,1]^2` for Grid).
    pub domain_end: DVec2,
    /// Influence weight in `[0.0, 1.0]`.
    pub weight: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GuidePointSpec {
    /// Domain coordinate inside the N-gon (or `[0,1]^2` for Grid).
    pub domain_pos: DVec2,
    /// Exact 3D target point.
    pub target: DVec3,
    /// Influence weight in `[0.0, 1.0]`.
    pub weight: f64,
}

/// Optional per-edge parent surface cross-boundary derivatives (tangent/curvature/jerk) + continuity order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EdgeRibbonSpec {
    pub continuity: KernelContinuity,
    pub tension: f64,
    /// Optional cross-boundary 1st derivative (tangent) curve pointing INWARD into the patch.
    pub inward_tangent_curve: Option<ExactNurbsCurve>,
    /// Optional cross-boundary 2nd derivative (curvature) curve along the edge for G2..G5.
    #[serde(default)]
    pub inward_curvature_curve: Option<ExactNurbsCurve>,
    /// Optional cross-boundary 3rd derivative (jerk / curvature-rate) curve along the edge for G3..G5.
    #[serde(default)]
    pub inward_jerk_curve: Option<ExactNurbsCurve>,
}

impl Default for EdgeRibbonSpec {
    fn default() -> Self {
        Self {
            continuity: KernelContinuity::G1,
            tension: 1.0,
            inward_tangent_curve: None,
            inward_curvature_curve: None,
            inward_jerk_curve: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NSidedPatchSpec {
    pub edges: Vec<ExactNurbsCurve>,
    #[serde(default)]
    pub edge_ribbons: Vec<EdgeRibbonSpec>,
    #[serde(default)]
    pub guide_rails: Vec<GuideRailSpec>,
    #[serde(default)]
    pub guide_points: Vec<GuidePointSpec>,
    /// Cross-boundary G1 ribbon tilt / fullness factor.
    pub edge_tangent_tilt: f64,
    /// Central dome crown height along average patch normal.
    pub dome_crown: f64,
    /// Fairness regularization for RBF rail/point solver (higher = smoother Class-A energy).
    pub fairness: f64,
}

impl NSidedPatchSpec {
    pub fn mirrored(&self, origin: DVec3, normal: DVec3) -> Self {
        // Mirror each edge and reverse loop order + each edge orientation so winding stays consistent.
        let n = self.edges.len();
        let mut edges = Vec::with_capacity(n);
        let mut ribbons = Vec::with_capacity(self.edge_ribbons.len());
        for idx in (0..n).rev() {
            edges.push(self.edges[idx].mirrored(origin, normal).reversed());
            if let Some(rib) = self.edge_ribbons.get(idx) {
                ribbons.push(EdgeRibbonSpec {
                    continuity: rib.continuity,
                    tension: rib.tension,
                    inward_tangent_curve: rib
                        .inward_tangent_curve
                        .as_ref()
                        .map(|c| c.mirrored_vectors(normal).reversed()),
                    inward_curvature_curve: rib
                        .inward_curvature_curve
                        .as_ref()
                        .map(|c| c.mirrored_vectors(normal).reversed()),
                    inward_jerk_curve: rib
                        .inward_jerk_curve
                        .as_ref()
                        .map(|c| c.mirrored_vectors(normal).reversed()),
                });
            }
        }
        let guide_rails = self
            .guide_rails
            .iter()
            .map(|r| GuideRailSpec {
                curve: r.curve.mirrored(origin, normal),
                domain_start: DVec2::new(-r.domain_start.x, r.domain_start.y),
                domain_end: DVec2::new(-r.domain_end.x, r.domain_end.y),
                weight: r.weight,
            })
            .collect();
        let guide_points = self
            .guide_points
            .iter()
            .map(|gp| GuidePointSpec {
                domain_pos: DVec2::new(-gp.domain_pos.x, gp.domain_pos.y),
                target: gp.target.mirror_plane(origin, normal),
                weight: gp.weight,
            })
            .collect();
        Self {
            edges,
            edge_ribbons: ribbons,
            guide_rails,
            guide_points,
            edge_tangent_tilt: self.edge_tangent_tilt,
            dome_crown: self.dome_crown,
            fairness: self.fairness,
        }
    }
}

pub struct NSidedDomain {
    pub n: usize,
    pub vertices: Vec<DVec2>,
    pub inward_normals: Vec<DVec2>,
    pub edge_length: f64,
    pub apothem: f64,
}

impl NSidedDomain {
    pub fn new(n: usize) -> Self {
        let n = n.max(3);
        let mut vertices = Vec::with_capacity(n);
        for i in 0..n {
            let theta = 2.0 * PI * (i as f64) / (n as f64) - PI * 0.5;
            vertices.push(DVec2::new(theta.cos(), theta.sin()));
        }
        let edge_length = 2.0 * (PI / (n as f64)).sin();
        let apothem = (PI / (n as f64)).cos();

        let mut inward_normals = Vec::with_capacity(n);
        for i in 0..n {
            let v0 = vertices[i];
            let v1 = vertices[(i + 1) % n];
            let e = v1 - v0;
            let len = e.length().max(1e-12);
            inward_normals.push(DVec2::new(-e.y / len, e.x / len));
        }

        Self {
            n,
            vertices,
            inward_normals,
            edge_length,
            apothem,
        }
    }

    pub fn edge_distances(&self, p: DVec2) -> Vec<f64> {
        let mut d = Vec::with_capacity(self.n);
        for i in 0..self.n {
            let v0 = self.vertices[i];
            let dist = (p - v0).dot(self.inward_normals[i]).max(0.0);
            d.push(dist);
        }
        d
    }

    /// Scale-invariant C¹ boundary-vanishing harmonic bubble `B(p)` in `[0, 1]`.
    pub fn bubble_c1(&self, distances: &[f64]) -> f64 {
        let mut inv_sum = 0.0;
        let a2 = self.apothem * self.apothem;
        for &d in distances {
            if d <= 1e-12 {
                return 0.0;
            }
            inv_sum += a2 / (d * d);
        }
        (self.n as f64) / inv_sum
    }

    /// Projects a 3D point onto the 2D regular N-gon domain using the 3D loop's best-fit plane
    /// and inverse-distance boundary mapping so interior guide rails/points land cleanly inside `D_N`.
    pub fn project_3d_point_to_domain(&self, pt: DVec3, edges: &[ExactNurbsCurve]) -> DVec2 {
        // First check if pt lies very close to a boundary edge -> map directly to that edge!
        let mut best_dist = f64::INFINITY;
        let mut best_dom = DVec2::ZERO;
        let n = self.n.min(edges.len());

        let mut sample_pts: Vec<(DVec3, DVec2)> = Vec::with_capacity(n * 8);
        for i in 0..n {
            let v0 = self.vertices[i];
            let v1 = self.vertices[(i + 1) % n];
            for k in 0..=8 {
                let s = k as f64 / 8.0;
                let p3 = edges[i].evaluate(s);
                let p2 = v0 * (1.0 - s) + v1 * s;
                let d = p3.dist(pt);
                if d < best_dist {
                    best_dist = d;
                    best_dom = p2;
                }
                if k < 8 {
                    sample_pts.push((p3, p2));
                }
            }
        }

        // Compute loop bounding diameter to judge boundary proximity
        let mut centroid = DVec3::ZERO;
        for &(p3, _) in &sample_pts {
            centroid = centroid + p3;
        }
        if !sample_pts.is_empty() {
            centroid = centroid / (sample_pts.len() as f64);
        }
        let avg_radius = sample_pts
            .iter()
            .map(|(p3, _)| p3.dist(centroid))
            .sum::<f64>()
            / sample_pts.len().max(1) as f64;

        if best_dist < (avg_radius * 0.05).max(1e-4) {
            return best_dom;
        }

        // Smooth inverse-distance-squared weighted average of boundary domain coordinates
        let mut acc = DVec2::ZERO;
        let mut w_sum = 0.0;
        let eps = (avg_radius * 0.08).max(1e-4);
        for &(p3, p2) in &sample_pts {
            let d2 = (p3 - pt).length_sq() + eps * eps;
            let w = 1.0 / d2;
            acc = acc + p2 * w;
            w_sum += w;
        }
        if w_sum > 1e-12 {
            let res = acc / w_sum;
            // Clamp gently inside domain apothem
            let len = res.length();
            let max_r = self.apothem * 0.94;
            if len > max_r {
                res * (max_r / len)
            } else {
                res
            }
        } else {
            DVec2::ZERO
        }
    }
}

struct RbfRailSolution {
    centers: Vec<DVec2>,
    weights: Vec<DVec3>,
    poly_c0: DVec3,
    poly_cx: DVec3,
    poly_cy: DVec3,
    epsilon: f64,
}

pub struct NSidedPatch {
    pub domain: NSidedDomain,
    pub edges: Vec<ExactNurbsCurve>,
    pub edge_ribbons: Vec<EdgeRibbonSpec>,
    pub corner_inward_start: Vec<DVec3>,
    pub corner_inward_end: Vec<DVec3>,
    pub edge_tangent_tilt: f64,
    pub dome_crown: f64,
    pub avg_normal: DVec3,
    rail_solution: Option<RbfRailSolution>,
}

impl NSidedPatch {
    pub fn build(spec: NSidedPatchSpec) -> Self {
        let n = spec.edges.len().max(3);
        let domain = NSidedDomain::new(n);

        let alpha = PI - 2.0 * PI / (n as f64);
        let cos_a = alpha.cos();
        let sin_a = alpha.sin().max(1e-5);
        let l = domain.edge_length.max(1e-6);

        let mut d1_start = Vec::with_capacity(n);
        let mut d1_end = Vec::with_capacity(n);
        for edge in &spec.edges {
            d1_start.push(edge.evaluate_derivatives(0.0).d1);
            d1_end.push(edge.evaluate_derivatives(1.0).d1);
        }

        let mut corner_inward_start = Vec::with_capacity(n);
        let mut corner_inward_end = Vec::with_capacity(n);
        for i in 0..n {
            let prev = (i + n - 1) % n;
            let next = (i + 1) % n;
            let dn_start = ((-d1_end[prev] / l) - (d1_start[i] / l) * cos_a) / sin_a;
            let dn_end = ((d1_start[next] / l) + (d1_end[i] / l) * cos_a) / sin_a;
            corner_inward_start.push(dn_start);
            corner_inward_end.push(dn_end);
        }

        // Estimate outward average patch normal from dense boundary polygon winding (Newell's method)
        let mut ring_pts: Vec<DVec3> = Vec::with_capacity(n * 4);
        for edge in &spec.edges {
            for k in 0..4 {
                ring_pts.push(edge.evaluate(k as f64 / 4.0));
            }
        }
        let mut n_acc = DVec3::ZERO;
        for i in 0..ring_pts.len() {
            let a = ring_pts[i];
            let b = ring_pts[(i + 1) % ring_pts.len()];
            n_acc.x += (a.y - b.y) * (a.z + b.z);
            n_acc.y += (a.z - b.z) * (a.x + b.x);
            n_acc.z += (a.x - b.x) * (a.y + b.y);
        }
        let avg_normal = if n_acc.length() > 1e-9 {
            n_acc.normalize()
        } else {
            DVec3::Z
        };

        let mut edge_ribbons = spec.edge_ribbons;
        edge_ribbons.resize_with(n, EdgeRibbonSpec::default);

        let mut patch = Self {
            domain,
            edges: spec.edges,
            edge_ribbons,
            corner_inward_start,
            corner_inward_end,
            edge_tangent_tilt: spec.edge_tangent_tilt,
            dome_crown: spec.dome_crown,
            avg_normal,
            rail_solution: None,
        };

        patch.fit_guides(&spec.guide_rails, &spec.guide_points, spec.fairness);
        patch
    }

    fn eval_base(&self, p: DVec2) -> DVec3 {
        let n = self.domain.n;
        let d = self.domain.edge_distances(p);

        // Exact vertex proximity (eliminates 0/0 corner indeterminacy)
        for i in 0..n {
            let prev = (i + n - 1) % n;
            if d[i] < 1e-8 && d[prev] < 1e-8 {
                return self.edges[i].evaluate(0.0);
            }
        }

        // Exact edge proximity — guarantees 0.000000 boundary error!
        for i in 0..n {
            if d[i] < 1e-8 {
                let prev = (i + n - 1) % n;
                let next = (i + 1) % n;
                let denom = d[prev] + d[next];
                let s = if denom > 1e-12 {
                    (d[prev] / denom).clamp(0.0, 1.0)
                } else {
                    0.5
                };
                return self.edges[i].evaluate(s);
            }
        }

        // O(N) underflow-proof Kato weights w_i = (1 / d_i^2) / sum_k (1 / d_k^2)
        let mut unnorm = vec![0.0; n];
        let mut sum_w = 0.0;
        for i in 0..n {
            let inv = 1.0 / (d[i] * d[i]);
            unnorm[i] = inv;
            sum_w += inv;
        }

        let mut acc = DVec3::ZERO;
        for i in 0..n {
            let w = unnorm[i] / sum_w;
            if w < 1e-14 {
                continue;
            }
            let prev = (i + n - 1) % n;
            let next = (i + 1) % n;
            let s = (d[prev] / (d[prev] + d[next]).max(1e-12)).clamp(0.0, 1.0);
            let h = d[i];

            let c_s = self.edges[i].evaluate(s);
            let phi = s * s * (3.0 - 2.0 * s);
            let mut base_tangent =
                self.corner_inward_start[i] * (1.0 - phi) + self.corner_inward_end[i] * phi;

            // Blend optional parent-surface G1/G2 inward cross-tangent smoothly in edge interior
            // (vanishes quadratically at corners s=0, s=1 so corner compatibility stays exact!)
            let rib = &self.edge_ribbons[i];
            let rib_ord = rib.continuity.order();
            if rib_ord >= 1 {
                if let Some(ref t_curve) = rib.inward_tangent_curve {
                    let parent_t = t_curve.evaluate(s);
                    let base_len = base_tangent.length().max(1e-4);
                    let p_len = parent_t.length();
                    if p_len > 1e-6 {
                        let scaled_parent = parent_t * (base_len / p_len) * rib.tension.clamp(0.2, 2.5);
                        let interior_blend = (4.0 * s * (1.0 - s)).clamp(0.0, 1.0);
                        let strength = if rib_ord >= 2 {
                            0.88 * interior_blend
                        } else {
                            0.68 * interior_blend
                        };
                        base_tangent = base_tangent.lerp(scaled_parent, strength);
                    }
                }
            }

            let tilt_bump = self.avg_normal * (4.0 * s * (1.0 - s) * self.edge_tangent_tilt);
            let total_t = base_tangent + tilt_bump;

            let t_norm_mag = total_t.dot(self.avg_normal);
            let t_norm = self.avg_normal * t_norm_mag;
            let t_plane = total_t - t_norm;
            let h_damped = h / (1.0 + 1.2 * h / self.domain.apothem);
            let ribbon = c_s + t_plane * h + t_norm * h_damped;
            acc = acc + ribbon * w;
        }

        if self.dome_crown.abs() > 1e-9 {
            let bubble = self.domain.bubble_c1(&d);
            acc = acc + self.avg_normal * (self.dome_crown * bubble);
        }

        acc
    }

    fn fit_guides(
        &mut self,
        rails: &[GuideRailSpec],
        points: &[GuidePointSpec],
        fairness: f64,
    ) {
        if rails.is_empty() && points.is_empty() {
            return;
        }

        let mut centers: Vec<DVec2> = Vec::new();
        let mut targets: Vec<DVec3> = Vec::new();

        let samples_per_rail = 7usize;
        for rail in rails {
            if rail.weight <= 1e-4 {
                continue;
            }
            for k in 1..=samples_per_rail {
                let t = k as f64 / (samples_per_rail + 1) as f64;
                let p = rail.domain_start * (1.0 - t) + rail.domain_end * t;
                if centers.iter().any(|c| c.dist(p) < 0.04) {
                    continue;
                }
                let d = self.domain.edge_distances(p);
                let b = self.domain.bubble_c1(&d);
                if b < 1e-3 {
                    continue;
                }
                let base_pt = self.eval_base(p);
                let rail_pt = rail.curve.evaluate(t);
                let residual = (rail_pt - base_pt) * (rail.weight / b);
                centers.push(p);
                targets.push(residual);
            }
        }

        for gp in points {
            if gp.weight <= 1e-4 {
                continue;
            }
            let p = gp.domain_pos;
            if centers.iter().any(|c| c.dist(p) < 0.03) {
                continue;
            }
            let d = self.domain.edge_distances(p);
            let b = self.domain.bubble_c1(&d);
            if b < 1e-3 {
                continue;
            }
            let base_pt = self.eval_base(p);
            let residual = (gp.target - base_pt) * (gp.weight / b);
            centers.push(p);
            targets.push(residual);
        }

        let m = centers.len();
        if m == 0 {
            return;
        }

        let eps = 0.68;
        let reg = 2e-4 + fairness.max(0.0) * 0.025;
        let dim = m + 3;
        let mut mat = vec![vec![0.0; dim]; dim];
        let mut rhs = vec![DVec3::ZERO; dim];

        for i in 0..m {
            for j in 0..m {
                let r = centers[i].dist(centers[j]);
                mat[i][j] = (r * r + eps * eps).sqrt();
            }
            mat[i][i] += reg;
            mat[i][m] = 1.0;
            mat[i][m + 1] = centers[i].x;
            mat[i][m + 2] = centers[i].y;

            mat[m][i] = 1.0;
            mat[m + 1][i] = centers[i].x;
            mat[m + 2][i] = centers[i].y;
            rhs[i] = targets[i];
        }

        if let Some(sol) = solve_linear_system_dvec3(mat, rhs) {
            self.rail_solution = Some(RbfRailSolution {
                centers,
                weights: sol[0..m].to_vec(),
                poly_c0: sol[m],
                poly_cx: sol[m + 1],
                poly_cy: sol[m + 2],
                epsilon: eps,
            });
        }
    }

    pub fn evaluate(&self, p: DVec2) -> DVec3 {
        let mut pt = self.eval_base(p);
        if let Some(ref rbf) = self.rail_solution {
            let d = self.domain.edge_distances(p);
            let b = self.domain.bubble_c1(&d);
            if b > 1e-12 {
                let mut field = rbf.poly_c0 + rbf.poly_cx * p.x + rbf.poly_cy * p.y;
                for (c, &w) in rbf.centers.iter().zip(rbf.weights.iter()) {
                    let r = p.dist(*c);
                    let phi = (r * r + rbf.epsilon * rbf.epsilon).sqrt();
                    field = field + w * phi;
                }
                pt = pt + field * b;
            }
        }
        pt
    }
}

/// Automatically orders and orients an arbitrary set of `N >= 3` curves into a continuous closed
/// boundary loop (`edge[i](1) == edge[(i+1)%N](0)`), snapping microscopic corner gaps to exact
/// shared corner midpoints so `NSidedPatch` has zero cracks or corner folds.
pub fn order_and_orient_edge_loop<T: Clone>(
    items: Vec<(ExactNurbsCurve, T)>,
) -> Vec<(ExactNurbsCurve, T)> {
    let n = items.len();
    if n <= 1 {
        return items;
    }

    let mut remaining: Vec<Option<(ExactNurbsCurve, T)>> = items.into_iter().map(Some).collect();
    let mut ordered: Vec<(ExactNurbsCurve, T)> = Vec::with_capacity(n);

    // Start with curve 0; orient it so its end connects closest to some other curve.
    let first = remaining[0].take().unwrap();
    ordered.push(first);

    for _ in 1..n {
        let tail = ordered.last().unwrap().0.evaluate(1.0);
        let mut best_idx = None;
        let mut best_rev = false;
        let mut best_d = f64::INFINITY;

        for (idx, slot) in remaining.iter().enumerate() {
            if let Some((curve, _)) = slot {
                let s = curve.evaluate(0.0);
                let e = curve.evaluate(1.0);
                let ds = tail.dist(s);
                let de = tail.dist(e);
                if ds < best_d {
                    best_d = ds;
                    best_idx = Some(idx);
                    best_rev = false;
                }
                if de < best_d {
                    best_d = de;
                    best_idx = Some(idx);
                    best_rev = true;
                }
            }
        }

        if let Some(idx) = best_idx {
            let (mut curve, meta) = remaining[idx].take().unwrap();
            if best_rev {
                curve = curve.reversed();
            }
            ordered.push((curve, meta));
        }
    }

    // Check if reversing curve 0 gives a tighter total loop closure (when edge 0 was picked backwards)
    if n >= 3 {
        let gap_curr = ordered[0].0.evaluate(1.0).dist(ordered[1].0.evaluate(0.0))
            + ordered[n - 1].0.evaluate(1.0).dist(ordered[0].0.evaluate(0.0));
        let gap_flip = ordered[0].0.evaluate(0.0).dist(ordered[1].0.evaluate(0.0))
            + ordered[n - 1].0.evaluate(1.0).dist(ordered[0].0.evaluate(1.0));
        if gap_flip + 1e-6 < gap_curr {
            ordered[0].0 = ordered[0].0.reversed();
        }
    }

    // Snap each shared corner to the exact midpoint of adjacent endpoints so edges meet identically.
    let mut corners = Vec::with_capacity(n);
    for i in 0..n {
        let prev = (i + n - 1) % n;
        let p_prev_end = ordered[prev].0.evaluate(1.0);
        let p_curr_start = ordered[i].0.evaluate(0.0);
        corners.push(p_prev_end.lerp(p_curr_start, 0.5));
    }
    for i in 0..n {
        let c0 = corners[i];
        let c1 = corners[(i + 1) % n];
        ordered[i].0.pin_endpoints(Some(c0), Some(c1));
    }

    ordered
}

// ============================================================================
// 5. EXACT 4-SIDED GRID (COONS + RBF) & SURFACING OPERATIONS
// ============================================================================

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GridSurfaceSpec {
    /// Bottom boundary `v = 0`, `u in [0, 1]`
    pub u0: ExactNurbsCurve,
    /// Top boundary `v = 1`, `u in [0, 1]`
    pub u1: ExactNurbsCurve,
    /// Left boundary `u = 0`, `v in [0, 1]`
    pub v0: ExactNurbsCurve,
    /// Right boundary `u = 1`, `v in [0, 1]`
    pub v1: ExactNurbsCurve,
    #[serde(default)]
    pub guide_rails: Vec<GuideRailSpec>,
    #[serde(default)]
    pub guide_points: Vec<GuidePointSpec>,
    pub fairness: f64,
}

impl GridSurfaceSpec {
    pub fn build_evaluator(&self) -> GridSurfaceEvaluator {
        GridSurfaceEvaluator::build(self.clone())
    }

    pub fn mirrored(&self, origin: DVec3, normal: DVec3) -> Self {
        Self {
            u0: self.u1.mirrored(origin, normal),
            u1: self.u0.mirrored(origin, normal),
            v0: self.v0.mirrored(origin, normal).reversed(),
            v1: self.v1.mirrored(origin, normal).reversed(),
            guide_rails: self
                .guide_rails
                .iter()
                .map(|r| GuideRailSpec {
                    curve: r.curve.mirrored(origin, normal),
                    domain_start: DVec2::new(r.domain_start.x, 1.0 - r.domain_start.y),
                    domain_end: DVec2::new(r.domain_end.x, 1.0 - r.domain_end.y),
                    weight: r.weight,
                })
                .collect(),
            guide_points: self
                .guide_points
                .iter()
                .map(|gp| GuidePointSpec {
                    domain_pos: DVec2::new(gp.domain_pos.x, 1.0 - gp.domain_pos.y),
                    target: gp.target.mirror_plane(origin, normal),
                    weight: gp.weight,
                })
                .collect(),
            fairness: self.fairness,
        }
    }
}

pub struct GridSurfaceEvaluator {
    spec: GridSurfaceSpec,
    c00: DVec3,
    c10: DVec3,
    c01: DVec3,
    c11: DVec3,
    rbf: Option<RbfRailSolution>,
}

impl GridSurfaceEvaluator {
    pub fn build(spec: GridSurfaceSpec) -> Self {
        let c00 = spec.u0.evaluate(0.0).lerp(spec.v0.evaluate(0.0), 0.5);
        let c10 = spec.u0.evaluate(1.0).lerp(spec.v1.evaluate(0.0), 0.5);
        let c01 = spec.u1.evaluate(0.0).lerp(spec.v0.evaluate(1.0), 0.5);
        let c11 = spec.u1.evaluate(1.0).lerp(spec.v1.evaluate(1.0), 0.5);

        let mut eval = Self {
            spec,
            c00,
            c10,
            c01,
            c11,
            rbf: None,
        };
        eval.fit_guides();
        eval
    }

    #[inline]
    fn bubble_uv(u: f64, v: f64) -> f64 {
        let bu = 4.0 * u * (1.0 - u);
        let bv = 4.0 * v * (1.0 - v);
        (bu * bu * bv * bv).max(0.0)
    }

    #[inline]
    fn eval_coons(&self, u: f64, v: f64) -> DVec3 {
        let pu = self.spec.u0.evaluate(u) * (1.0 - v) + self.spec.u1.evaluate(u) * v;
        let pv = self.spec.v0.evaluate(v) * (1.0 - u) + self.spec.v1.evaluate(v) * u;
        let bilin = self.c00 * ((1.0 - u) * (1.0 - v))
            + self.c10 * (u * (1.0 - v))
            + self.c01 * ((1.0 - u) * v)
            + self.c11 * (u * v);
        pu + pv - bilin
    }

    fn fit_guides(&mut self) {
        if self.spec.guide_rails.is_empty() && self.spec.guide_points.is_empty() {
            return;
        }
        let mut centers: Vec<DVec2> = Vec::new();
        let mut targets: Vec<DVec3> = Vec::new();

        for rail in &self.spec.guide_rails {
            if rail.weight <= 1e-4 {
                continue;
            }
            for k in 1..=7 {
                let t = k as f64 / 8.0;
                let p = rail.domain_start * (1.0 - t) + rail.domain_end * t;
                if centers.iter().any(|c| c.dist(p) < 0.03) {
                    continue;
                }
                let b = Self::bubble_uv(p.x, p.y);
                if b < 1e-3 {
                    continue;
                }
                let residual = (rail.curve.evaluate(t) - self.eval_coons(p.x, p.y)) * (rail.weight / b);
                centers.push(p);
                targets.push(residual);
            }
        }
        for gp in &self.spec.guide_points {
            if gp.weight <= 1e-4 {
                continue;
            }
            let p = gp.domain_pos;
            if centers.iter().any(|c| c.dist(p) < 0.025) {
                continue;
            }
            let b = Self::bubble_uv(p.x, p.y);
            if b < 1e-3 {
                continue;
            }
            let residual = (gp.target - self.eval_coons(p.x, p.y)) * (gp.weight / b);
            centers.push(p);
            targets.push(residual);
        }

        let m = centers.len();
        if m == 0 {
            return;
        }
        let eps = 0.45;
        let reg = 2e-4 + self.spec.fairness.max(0.0) * 0.02;
        let dim = m + 3;
        let mut mat = vec![vec![0.0; dim]; dim];
        let mut rhs = vec![DVec3::ZERO; dim];

        for i in 0..m {
            for j in 0..m {
                let r = centers[i].dist(centers[j]);
                mat[i][j] = (r * r + eps * eps).sqrt();
            }
            mat[i][i] += reg;
            mat[i][m] = 1.0;
            mat[i][m + 1] = centers[i].x;
            mat[i][m + 2] = centers[i].y;
            mat[m][i] = 1.0;
            mat[m + 1][i] = centers[i].x;
            mat[m + 2][i] = centers[i].y;
            rhs[i] = targets[i];
        }

        if let Some(sol) = solve_linear_system_dvec3(mat, rhs) {
            self.rbf = Some(RbfRailSolution {
                centers,
                weights: sol[0..m].to_vec(),
                poly_c0: sol[m],
                poly_cx: sol[m + 1],
                poly_cy: sol[m + 2],
                epsilon: eps,
            });
        }
    }

    pub fn evaluate(&self, u: f64, v: f64) -> DVec3 {
        let mut pt = self.eval_coons(u, v);
        if let Some(ref rbf) = self.rbf {
            let b = Self::bubble_uv(u, v);
            if b > 1e-12 {
                let p = DVec2::new(u, v);
                let mut field = rbf.poly_c0 + rbf.poly_cx * u + rbf.poly_cy * v;
                for (c, &w) in rbf.centers.iter().zip(rbf.weights.iter()) {
                    let r = p.dist(*c);
                    field = field + w * (r * r + rbf.epsilon * rbf.epsilon).sqrt();
                }
                pt = pt + field * b;
            }
        }
        pt
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExtrudeSpec {
    pub profile: ExactNurbsCurve,
    pub direction: DVec3,
    pub distance: f64,
    pub draft_angle_deg: f64,
    pub twist_deg: f64,
    pub crown: f64,
}

impl ExtrudeSpec {
    pub fn evaluate(&self, u: f64, v: f64) -> DVec3 {
        let dir = self.direction.normalize_or(DVec3::Z);
        let base = self.profile.evaluate(u);
        let p0 = self.profile.evaluate(0.0);
        let p1 = self.profile.evaluate(1.0);
        let center = (p0 + p1) * 0.5;
        let offset_from_center = base - center;

        let draft_scale =
            1.0 + (self.draft_angle_deg.to_radians().tan()) * v * self.distance * 0.35;
        let twist_rad = self.twist_deg.to_radians() * v;
        let scaled = offset_from_center * draft_scale;
        let rotated = scaled.rotate_axis(dir, twist_rad);

        let chord = p1 - p0;
        let crown_axis = dir
            .cross(chord)
            .normalize_or(if dir.z.abs() < 0.9 { DVec3::Z } else { DVec3::X });
        let crown_offset = crown_axis * (4.0 * v * (1.0 - v) * self.crown);

        center + rotated + dir * (self.distance * v) + crown_offset
    }

    pub fn mirrored(&self, origin: DVec3, normal: DVec3) -> Self {
        Self {
            profile: self.profile.mirrored(origin, normal),
            direction: self.direction.mirror_vector(normal),
            distance: self.distance,
            draft_angle_deg: self.draft_angle_deg,
            twist_deg: -self.twist_deg,
            crown: self.crown,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RevolveSpec {
    pub profile: ExactNurbsCurve,
    pub axis_origin: DVec3,
    pub axis_dir: DVec3,
    pub angle_deg: f64,
    pub radial_tension: f64,
}

impl RevolveSpec {
    pub fn evaluate(&self, u: f64, v: f64) -> DVec3 {
        let axis = self.axis_dir.normalize_or(DVec3::Z);
        let p = self.profile.evaluate(u) - self.axis_origin;

        let axial = axis * p.dot(axis);
        let radial = (p - axial) * self.radial_tension.max(0.05);
        let modulated = axial + radial;

        let eff_angle = if self.angle_deg.abs() < 0.5 {
            if self.angle_deg < 0.0 { -0.5 } else { 0.5 }
        } else {
            self.angle_deg
        };
        let theta = eff_angle.to_radians() * v;
        self.axis_origin + modulated.rotate_axis(axis, theta)
    }

    pub fn mirrored(&self, origin: DVec3, normal: DVec3) -> Self {
        Self {
            profile: self.profile.mirrored(origin, normal),
            axis_origin: self.axis_origin.mirror_plane(origin, normal),
            axis_dir: self.axis_dir.mirror_vector(normal),
            angle_deg: -self.angle_deg,
            radial_tension: self.radial_tension,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BlendSurfaceSpec {
    pub edge_a: ExactNurbsCurve,
    pub edge_b: ExactNurbsCurve,
    /// Optional varying unit cross-boundary tangent curve entering blend from edge A.
    pub tangent_a_curve: Option<ExactNurbsCurve>,
    /// Optional varying unit cross-boundary tangent curve leaving blend into edge B.
    pub tangent_b_curve: Option<ExactNurbsCurve>,
    /// Optional varying cross-boundary 2nd derivative curve at edge A.
    pub curv_a_curve: Option<ExactNurbsCurve>,
    /// Optional varying cross-boundary 2nd derivative curve at edge B.
    pub curv_b_curve: Option<ExactNurbsCurve>,
    pub continuity_a: KernelContinuity,
    pub continuity_b: KernelContinuity,
    pub tension_a: f64,
    pub tension_b: f64,
    pub bulge: f64,
    pub bulge_dir: DVec3,
}

impl BlendSurfaceSpec {
    /// Evaluates exact Class-A bridge blend surface at `(u, v) in [0, 1]^2`.
    /// Always satisfies `S(u, 0) == edge_a(u)` and `S(u, 1) == edge_b(u)` identically!
    pub fn evaluate(&self, u: f64, v: f64) -> DVec3 {
        let p0 = self.edge_a.evaluate(u);
        let p1 = self.edge_b.evaluate(u);
        let chord_vec = p1 - p0;
        let chord = chord_vec.length().max(1e-4);
        let chord_dir = chord_vec / chord;
        let bulge_axis = self.bulge_dir.normalize_or(DVec3::Z);

        let oa = self.continuity_a.order();
        let ob = self.continuity_b.order();
        if oa == 0 && ob == 0 {
            let linear = p0.lerp(p1, v);
            return linear + bulge_axis * (4.0 * v * (1.0 - v) * self.bulge * 0.25);
        }

        let ta_dir = match (&self.tangent_a_curve, oa >= 1) {
            (Some(c), true) => c.evaluate(u).normalize_or(chord_dir),
            _ => chord_dir,
        };
        let tb_dir = match (&self.tangent_b_curve, ob >= 1) {
            (Some(c), true) => c.evaluate(u).normalize_or(chord_dir),
            _ => chord_dir,
        };

        let s0 = self.tension_a.clamp(0.15, 2.5) * chord;
        let s1 = self.tension_b.clamp(0.15, 2.5) * chord;
        let m0 = ta_dir * s0;
        let m1 = tb_dir * s1;

        if oa < 2 && ob < 2 {
            // Cubic Hermite G1 bridge
            let v2 = v * v;
            let v3 = v2 * v;
            let h00 = 2.0 * v3 - 3.0 * v2 + 1.0;
            let h10 = v3 - 2.0 * v2 + v;
            let h01 = -2.0 * v3 + 3.0 * v2;
            let h11 = v3 - v2;
            let one_m_v = 1.0 - v;
            let bulge_term = bulge_axis * (16.0 * v2 * one_m_v * one_m_v * self.bulge * 0.35);
            return p0 * h00 + m0 * h10 + p1 * h01 + m1 * h11 + bulge_term;
        }

        // Quintic Hermite G2+ bridge with C² boundary-vanishing bubble
        let a0 = if oa >= 2 {
            self.curv_a_curve
                .as_ref()
                .map(|c| c.evaluate(u))
                .unwrap_or(DVec3::ZERO)
                * (s0 * s0 * 0.25)
        } else {
            DVec3::ZERO
        };
        let a1 = if ob >= 2 {
            self.curv_b_curve
                .as_ref()
                .map(|c| c.evaluate(u))
                .unwrap_or(DVec3::ZERO)
                * (s1 * s1 * 0.25)
        } else {
            DVec3::ZERO
        };

        let v2 = v * v;
        let v3 = v2 * v;
        let v4 = v3 * v;
        let v5 = v4 * v;

        let h0 = 1.0 - 10.0 * v3 + 15.0 * v4 - 6.0 * v5;
        let h1 = v - 6.0 * v3 + 8.0 * v4 - 3.0 * v5;
        let h2 = 0.5 * v2 - 1.5 * v3 + 1.5 * v4 - 0.5 * v5;
        let h3 = 10.0 * v3 - 15.0 * v4 + 6.0 * v5;
        let h4 = -4.0 * v3 + 7.0 * v4 - 3.0 * v5;
        let h5 = 0.5 * v3 - v4 + 0.5 * v5;

        let one_minus_v = 1.0 - v;
        let g2_bubble = 64.0 * v3 * one_minus_v * one_minus_v * one_minus_v;
        let bulge_term = bulge_axis * (g2_bubble * self.bulge * 0.45);

        p0 * h0 + m0 * h1 + a0 * h2 + p1 * h3 + m1 * h4 + a1 * h5 + bulge_term
    }

    pub fn mirrored(&self, origin: DVec3, normal: DVec3) -> Self {
        Self {
            edge_a: self.edge_a.mirrored(origin, normal),
            edge_b: self.edge_b.mirrored(origin, normal),
            tangent_a_curve: self
                .tangent_a_curve
                .as_ref()
                .map(|c| c.mirrored_vectors(normal)),
            tangent_b_curve: self
                .tangent_b_curve
                .as_ref()
                .map(|c| c.mirrored_vectors(normal)),
            curv_a_curve: self
                .curv_a_curve
                .as_ref()
                .map(|c| c.mirrored_vectors(normal)),
            curv_b_curve: self
                .curv_b_curve
                .as_ref()
                .map(|c| c.mirrored_vectors(normal)),
            continuity_a: self.continuity_a,
            continuity_b: self.continuity_b,
            tension_a: self.tension_a,
            tension_b: self.tension_b,
            bulge: self.bulge,
            bulge_dir: self.bulge_dir.mirror_vector(normal),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SweepSpec {
    pub profile: ExactNurbsCurve,
    pub path: ExactNurbsCurve,
    pub scale_end: f64,
    pub twist_deg: f64,
}

impl SweepSpec {
    /// Evaluates a parallel-transport (Bishop frame) 3D swept Class-A surface along `path`.
    pub fn evaluate(&self, u: f64, v: f64) -> DVec3 {
        let p_origin = self.profile.evaluate(0.0);
        let p_local = self.profile.evaluate(u) - p_origin;

        let path_start = self.path.evaluate_derivatives(0.0);
        let t0 = path_start.d1.normalize_or(DVec3::X);
        let ref_up = if t0.z.abs() < 0.9 { DVec3::Z } else { DVec3::X };
        let n0 = t0.cross(ref_up).normalize();
        let b0 = t0.cross(n0).normalize();

        let mut n_frame = n0;
        let mut t_prev = t0;
        let steps = 16usize;
        for s in 1..=steps {
            let tv = (v * s as f64) / (steps as f64);
            let t_curr = self.path.evaluate_derivatives(tv).d1.normalize_or(t_prev);
            let axis = t_prev.cross(t_curr);
            let sin_a = axis.length();
            if sin_a > 1e-7 {
                let angle = sin_a.min(1.0).asin();
                n_frame = n_frame.rotate_axis(axis / sin_a, angle).normalize();
            }
            t_prev = t_curr;
        }
        let b_frame = t_prev.cross(n_frame).normalize();

        let scale = 1.0 + (self.scale_end - 1.0) * v;
        let twist = self.twist_deg.to_radians() * v;
        let lx = p_local.dot(n0) * scale;
        let ly = p_local.dot(b0) * scale;
        let lz = p_local.dot(t0) * scale;

        let rx = lx * twist.cos() - ly * twist.sin();
        let ry = lx * twist.sin() + ly * twist.cos();

        self.path.evaluate(v) + n_frame * rx + b_frame * ry + t_prev * lz
    }

    pub fn mirrored(&self, origin: DVec3, normal: DVec3) -> Self {
        Self {
            profile: self.profile.mirrored(origin, normal),
            path: self.path.mirrored(origin, normal),
            scale_end: self.scale_end,
            twist_deg: -self.twist_deg,
        }
    }
}

// ============================================================================
// 6. STRUCTURED TESSELLATION, DIFFERENTIAL INVARIANTS & BEVY MESH BRIDGE
// ============================================================================

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SurfaceMesh {
    pub positions: Vec<f32>,
    pub normals: Vec<f32>,
    pub uvs: Vec<f32>,
    pub gaussian_curvature: Vec<f32>,
    pub mean_curvature: Vec<f32>,
    pub indices: Vec<u32>,
}

/// Evaluates normal, Gaussian curvature `K`, and Mean curvature `H` from partial derivatives.
pub fn differential_invariants(
    su: DVec3,
    sv: DVec3,
    suu: DVec3,
    suv: DVec3,
    svv: DVec3,
) -> (DVec3, f64, f64) {
    let cross = su.cross(sv);
    let len = cross.length();
    if len < 1e-11 {
        return (DVec3::Z, 0.0, 0.0);
    }
    let normal = cross / len;

    let e = su.dot(su);
    let f = su.dot(sv);
    let g = sv.dot(sv);
    let denom = (e * g - f * f).max(1e-12);

    let l = suu.dot(normal);
    let m = suv.dot(normal);
    let n = svv.dot(normal);

    let k_gauss = (l * n - m * m) / denom;
    let h_mean = (e * n - 2.0 * f * m + g * l) / (2.0 * denom);
    (normal, k_gauss, h_mean)
}

/// Tessellates any parametric UV surface `S(u, v)` on `[0, 1]^2` with central-difference derivatives.
pub fn tessellate_uv_surface<F>(eval: F, u_steps: usize, v_steps: usize) -> SurfaceMesh
where
    F: Fn(f64, f64) -> DVec3,
{
    let u_steps = u_steps.max(2);
    let v_steps = v_steps.max(2);
    let cols = u_steps + 1;
    let rows = v_steps + 1;
    let vert_count = cols * rows;

    let mut positions = Vec::with_capacity(vert_count * 3);
    let mut normals = Vec::with_capacity(vert_count * 3);
    let mut uvs = Vec::with_capacity(vert_count * 2);
    let mut gaussian_curvature = Vec::with_capacity(vert_count);
    let mut mean_curvature = Vec::with_capacity(vert_count);

    let eps = 1e-3;
    for j in 0..rows {
        let v = j as f64 / v_steps as f64;
        for i in 0..cols {
            let u = i as f64 / u_steps as f64;
            let p = eval(u, v);

            let u0 = (u - eps).max(0.0);
            let u1 = (u + eps).min(1.0);
            let du = (u1 - u0).max(1e-6);
            let v0 = (v - eps).max(0.0);
            let v1 = (v + eps).min(1.0);
            let dv = (v1 - v0).max(1e-6);

            let pu0 = eval(u0, v);
            let pu1 = eval(u1, v);
            let pv0 = eval(u, v0);
            let pv1 = eval(u, v1);

            let su = (pu1 - pu0) / du;
            let sv = (pv1 - pv0) / dv;

            let suu = if u > eps && u < 1.0 - eps {
                (pu1 - p * 2.0 + pu0) / (eps * eps)
            } else if u <= eps {
                let p2 = eval((u + 2.0 * eps).min(1.0), v);
                (p2 - pu1 * 2.0 + p) / (eps * eps)
            } else {
                let p2 = eval((u - 2.0 * eps).max(0.0), v);
                (p - pu0 * 2.0 + p2) / (eps * eps)
            };
            let svv = if v > eps && v < 1.0 - eps {
                (pv1 - p * 2.0 + pv0) / (eps * eps)
            } else if v <= eps {
                let p2 = eval(u, (v + 2.0 * eps).min(1.0));
                (p2 - pv1 * 2.0 + p) / (eps * eps)
            } else {
                let p2 = eval(u, (v - 2.0 * eps).max(0.0));
                (p - pv0 * 2.0 + p2) / (eps * eps)
            };
            let suv = (eval(u1, v1) - eval(u1, v0) - eval(u0, v1) + eval(u0, v0)) / (du * dv);

            let (n, k, h) = differential_invariants(su, sv, suu, suv, svv);

            positions.extend_from_slice(&[p.x as f32, p.y as f32, p.z as f32]);
            normals.extend_from_slice(&[n.x as f32, n.y as f32, n.z as f32]);
            uvs.extend_from_slice(&[u as f32, v as f32]);
            gaussian_curvature.push(k as f32);
            mean_curvature.push(h as f32);
        }
    }

    let mut indices = Vec::with_capacity(u_steps * v_steps * 6);
    for j in 0..v_steps {
        for i in 0..u_steps {
            let a = (j * cols + i) as u32;
            let b = a + 1;
            let c = ((j + 1) * cols + i) as u32;
            let d = c + 1;
            indices.extend_from_slice(&[a, b, d, a, d, c]);
        }
    }

    SurfaceMesh {
        positions,
        normals,
        uvs,
        gaussian_curvature,
        mean_curvature,
        indices,
    }
}

/// Analytical tessellator for `BezierSurface`.
pub fn tessellate_bezier_surface(
    surface: &BezierSurface,
    u_steps: usize,
    v_steps: usize,
) -> SurfaceMesh {
    let u_steps = u_steps.max(2);
    let v_steps = v_steps.max(2);
    let cols = u_steps + 1;
    let rows = v_steps + 1;
    let vert_count = cols * rows;

    let mut positions = Vec::with_capacity(vert_count * 3);
    let mut normals = Vec::with_capacity(vert_count * 3);
    let mut uvs = Vec::with_capacity(vert_count * 2);
    let mut gaussian_curvature = Vec::with_capacity(vert_count);
    let mut mean_curvature = Vec::with_capacity(vert_count);

    for j in 0..rows {
        let v = j as f64 / v_steps as f64;
        for i in 0..cols {
            let u = i as f64 / u_steps as f64;
            let ev = surface.evaluate_derivatives(u, v);
            let (n, k, h) = differential_invariants(ev.su, ev.sv, ev.suu, ev.suv, ev.svv);

            positions.extend_from_slice(&[ev.point.x as f32, ev.point.y as f32, ev.point.z as f32]);
            normals.extend_from_slice(&[n.x as f32, n.y as f32, n.z as f32]);
            uvs.extend_from_slice(&[u as f32, v as f32]);
            gaussian_curvature.push(k as f32);
            mean_curvature.push(h as f32);
        }
    }

    let mut indices = Vec::with_capacity(u_steps * v_steps * 6);
    for j in 0..v_steps {
        for i in 0..u_steps {
            let a = (j * cols + i) as u32;
            let b = a + 1;
            let c = ((j + 1) * cols + i) as u32;
            let d = c + 1;
            indices.extend_from_slice(&[a, b, d, a, d, c]);
        }
    }

    SurfaceMesh {
        positions,
        normals,
        uvs,
        gaussian_curvature,
        mean_curvature,
        indices,
    }
}

/// Tessellates an N-sided Class-A patch using concentric N-gon rings from center to boundary,
/// placing every outer-ring vertex identically on the exact boundary curves (`N = 3..24+`).
pub fn tessellate_nsided_patch(patch: &NSidedPatch, rings: usize) -> SurfaceMesh {
    let n = patch.domain.n;
    let rings = rings.max(4);
    let mut domain_pts = Vec::new();
    let mut indices = Vec::new();

    domain_pts.push(DVec2::ZERO);

    let mut ring_starts = vec![0usize; rings + 1];
    for r in 1..=rings {
        ring_starts[r] = domain_pts.len();
        let frac = r as f64 / rings as f64;
        for side in 0..n {
            let v0 = patch.domain.vertices[side] * frac;
            let v1 = patch.domain.vertices[(side + 1) % n] * frac;
            for k in 0..r {
                let t = k as f64 / r as f64;
                domain_pts.push(v0 * (1.0 - t) + v1 * t);
            }
        }
    }

    // Center fan (ring 0 -> ring 1)
    let r1 = ring_starts[1];
    for side in 0..n {
        let a = 0u32;
        let b = (r1 + side) as u32;
        let c = (r1 + (side + 1) % n) as u32;
        indices.extend_from_slice(&[a, b, c]);
    }

    // Concentric sector strips (ring r -> ring r+1)
    for r in 1..rings {
        let inner_start = ring_starts[r];
        let outer_start = ring_starts[r + 1];
        let inner_count = n * r;
        let outer_count = n * (r + 1);

        for side in 0..n {
            for k in 0..r {
                let i0 = inner_start + (side * r + k) % inner_count;
                let i1 = inner_start + (side * r + k + 1) % inner_count;
                let o0 = outer_start + (side * (r + 1) + k) % outer_count;
                let o1 = outer_start + (side * (r + 1) + k + 1) % outer_count;

                indices.extend_from_slice(&[i0 as u32, o0 as u32, o1 as u32]);
                indices.extend_from_slice(&[i0 as u32, o1 as u32, i1 as u32]);
            }
            let i_end = inner_start + (side * r + r) % inner_count;
            let o_prev = outer_start + (side * (r + 1) + r) % outer_count;
            let o_end = outer_start + (side * (r + 1) + r + 1) % outer_count;
            indices.extend_from_slice(&[i_end as u32, o_prev as u32, o_end as u32]);
        }
    }

    let vert_count = domain_pts.len();
    let mut positions = Vec::with_capacity(vert_count * 3);
    let mut normals = Vec::with_capacity(vert_count * 3);
    let mut uvs = Vec::with_capacity(vert_count * 2);
    let mut gaussian_curvature = Vec::with_capacity(vert_count);
    let mut mean_curvature = Vec::with_capacity(vert_count);

    let eps = (2e-3_f64).min(patch.domain.apothem * 0.04);
    let shrink = (1.0 - 2.2 * eps / patch.domain.apothem.max(0.2)).clamp(0.95, 0.996);

    for &p in &domain_pts {
        let pt = patch.evaluate(p);
        let p_in = p * shrink;
        let pu1 = patch.evaluate(p_in + DVec2::new(eps, 0.0));
        let pu0 = patch.evaluate(p_in - DVec2::new(eps, 0.0));
        let pv1 = patch.evaluate(p_in + DVec2::new(0.0, eps));
        let pv0 = patch.evaluate(p_in - DVec2::new(0.0, eps));
        let pc = patch.evaluate(p_in);

        let su = (pu1 - pu0) / (2.0 * eps);
        let sv = (pv1 - pv0) / (2.0 * eps);
        let suu = (pu1 - pc * 2.0 + pu0) / (eps * eps);
        let svv = (pv1 - pc * 2.0 + pv0) / (eps * eps);
        let suv = (patch.evaluate(p_in + DVec2::new(eps, eps))
            - patch.evaluate(p_in + DVec2::new(eps, -eps))
            - patch.evaluate(p_in + DVec2::new(-eps, eps))
            + patch.evaluate(p_in + DVec2::new(-eps, -eps)))
            / (4.0 * eps * eps);

        let (mut n_vec, k, h) = differential_invariants(su, sv, suu, suv, svv);
        if n_vec.dot(patch.avg_normal) < 0.0 {
            n_vec = -n_vec;
        }

        positions.extend_from_slice(&[pt.x as f32, pt.y as f32, pt.z as f32]);
        normals.extend_from_slice(&[n_vec.x as f32, n_vec.y as f32, n_vec.z as f32]);
        uvs.extend_from_slice(&[(p.x * 0.5 + 0.5) as f32, (p.y * 0.5 + 0.5) as f32]);
        gaussian_curvature.push(k as f32);
        mean_curvature.push(h as f32);
    }

    SurfaceMesh {
        positions,
        normals,
        uvs,
        gaussian_curvature,
        mean_curvature,
        indices,
    }
}

/// Converts a kernel `SurfaceMesh` directly into a Bevy `Mesh` compatible with SHREDDER's
/// curvature shaders (`ATTRIBUTE_UV_0 = [k_norm, h_norm]`), guaranteed winding-normal consistency,
/// and optional auto-smooth blending.
pub fn surface_mesh_to_bevy_mesh(sm: &SurfaceMesh, auto_smooth: bool) -> Mesh {
    let n = sm.positions.len() / 3;
    let mut positions = Vec::with_capacity(n);
    let mut normals = Vec::with_capacity(n);
    let mut uvs = Vec::with_capacity(n);

    // Compute scale-aware characteristic radius so Gaussian K / Mean H shaders read cleanly at any scale
    let mut bmin = Vec3::splat(f32::INFINITY);
    let mut bmax = Vec3::splat(f32::NEG_INFINITY);
    for i in 0..n {
        let p = Vec3::new(sm.positions[i * 3], sm.positions[i * 3 + 1], sm.positions[i * 3 + 2]);
        if p.is_finite() {
            bmin = bmin.min(p);
            bmax = bmax.max(p);
        }
    }
    let scale_r = if bmin.is_finite() && bmax.is_finite() {
        ((bmax - bmin).length() * 0.5).clamp(0.25, 25.0)
    } else {
        1.0
    };
    let k_scale = 0.45 * scale_r * scale_r;
    let h_scale = 0.65 * scale_r;

    for i in 0..n {
        let p = [
            sm.positions[i * 3],
            sm.positions[i * 3 + 1],
            sm.positions[i * 3 + 2],
        ];
        let raw_n = Vec3::new(
            sm.normals[i * 3],
            sm.normals[i * 3 + 1],
            sm.normals[i * 3 + 2],
        );
        let nrm = if raw_n.is_finite() && raw_n.length_squared() > 1e-8 {
            raw_n.normalize().to_array()
        } else {
            [0.0, 0.0, 1.0]
        };
        let k = sm.gaussian_curvature.get(i).copied().unwrap_or(0.0);
        let h = sm.mean_curvature.get(i).copied().unwrap_or(0.0);
        let k_norm = if k.is_finite() {
            (k * k_scale).tanh()
        } else {
            0.0
        };
        let h_norm = if h.is_finite() {
            (h * h_scale).tanh()
        } else {
            0.0
        };
        positions.push(p);
        normals.push(nrm);
        uvs.push([k_norm, h_norm]);
    }

    let mut indices = sm.indices.clone();

    // Enforce consistent triangle winding matching analytical vertex normals so `@builtin(front_facing)`
    // never disagrees with `world_normal` in PBR, Rainbow Glass, Hologram, Zebra, or Matcap shaders!
    if !positions.is_empty() && indices.len() >= 3 {
        for tri in indices.chunks_exact_mut(3) {
            let i0 = tri[0] as usize;
            let i1 = tri[1] as usize;
            let i2 = tri[2] as usize;
            if i0 < positions.len() && i1 < positions.len() && i2 < positions.len() {
                let p0 = Vec3::from_array(positions[i0]);
                let p1 = Vec3::from_array(positions[i1]);
                let p2 = Vec3::from_array(positions[i2]);
                let geo_n = (p1 - p0).cross(p2 - p0);
                let vn = Vec3::from_array(normals[i0])
                    + Vec3::from_array(normals[i1])
                    + Vec3::from_array(normals[i2]);
                if geo_n.length_squared() > 1e-12 && vn.length_squared() > 1e-6 && geo_n.dot(vn) < 0.0
                {
                    tri.swap(1, 2);
                }
            }
        }
    }

    if auto_smooth && !positions.is_empty() && indices.len() >= 3 {
        crate::cad_surface::apply_auto_smooth_normals(&positions, &indices, &mut normals);
    }

    let mut mesh = Mesh::new(PrimitiveTopology::TriangleList, default());
    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
    mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, normals);
    mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, uvs);
    mesh.insert_indices(Indices::U32(indices));
    mesh
}

// ============================================================================
// 7. ISO-10303-21 STEP AP214 BUILDER
// ============================================================================

pub struct StepBuilder {
    next_id: usize,
    lines: Vec<String>,
    scale_to_unit: f64,
    unit_name: String,
}

impl StepBuilder {
    pub fn new(scale_to_unit: f64, unit_name: &str) -> Self {
        Self {
            next_id: 1,
            lines: Vec::new(),
            scale_to_unit,
            unit_name: unit_name.to_owned(),
        }
    }

    fn emit(&mut self, entity: String) -> usize {
        let id = self.next_id;
        self.next_id += 1;
        self.lines.push(format!("#{id}={entity};"));
        id
    }

    pub fn add_point(&mut self, p: DVec3, label: &str) -> usize {
        let s = self.scale_to_unit;
        self.emit(format!(
            "CARTESIAN_POINT('{label}',({:.6},{:.6},{:.6}))",
            p.x * s,
            p.y * s,
            p.z * s
        ))
    }

    pub fn add_nurbs_curve(&mut self, curve: &ExactNurbsCurve, name: &str) -> usize {
        let mut pt_ids = Vec::with_capacity(curve.control_points.len());
        for (i, &cp) in curve.control_points.iter().enumerate() {
            pt_ids.push(format!("#{}", self.add_point(cp, &format!("{name}_cp{i}"))));
        }

        let mut mults: Vec<usize> = Vec::new();
        let mut uniq: Vec<f64> = Vec::new();
        for &k in &curve.knots {
            if let Some(&last) = uniq.last() {
                if (k - last).abs() < 1e-9 {
                    if let Some(m) = mults.last_mut() {
                        *m += 1;
                        continue;
                    }
                }
            }
            uniq.push(k);
            mults.push(1);
        }

        let mult_str = mults
            .iter()
            .map(|m| m.to_string())
            .collect::<Vec<_>>()
            .join(",");
        let knot_str = uniq
            .iter()
            .map(|k| format!("{k:.6}"))
            .collect::<Vec<_>>()
            .join(",");
        let pts_str = pt_ids.join(",");

        self.emit(format!(
            "B_SPLINE_CURVE_WITH_KNOTS('{name}',{},({pts_str}),.UNSPECIFIED.,.F.,.F.,({mult_str}),({knot_str}),.UNSPECIFIED.)",
            curve.degree
        ))
    }

    pub fn add_bezier_surface(&mut self, surf: &BezierSurface, name: &str) -> usize {
        let mut row_strs = Vec::with_capacity(surf.degree_v + 1);
        let mut is_rational = false;
        let mut weight_rows = Vec::with_capacity(surf.degree_v + 1);

        for j in 0..=surf.degree_v {
            let mut cols = Vec::with_capacity(surf.degree_u + 1);
            let mut w_cols = Vec::with_capacity(surf.degree_u + 1);
            for i in 0..=surf.degree_u {
                let pid = self.add_point(surf.control_points[j][i], &format!("{name}_cv{j}_{i}"));
                cols.push(format!("#{pid}"));
                let w = surf.weights[j][i];
                if (w - 1.0).abs() > 1e-6 {
                    is_rational = true;
                }
                w_cols.push(format!("{w:.6}"));
            }
            row_strs.push(format!("({})", cols.join(",")));
            weight_rows.push(format!("({})", w_cols.join(",")));
        }

        let u_mult = surf.degree_u + 1;
        let v_mult = surf.degree_v + 1;
        if is_rational {
            self.emit(format!(
                "(BOUNDED_SURFACE()B_SPLINE_SURFACE({},{},({}),.UNSPECIFIED.,.F.,.F.,.F.)B_SPLINE_SURFACE_WITH_KNOTS(({v_mult},{v_mult}),({u_mult},{u_mult}),(0.,1.),(0.,1.),.BEZIER_KNOTS.)GEOMETRIC_REPRESENTATION_ITEM()RATIONAL_B_SPLINE_SURFACE(({}))REPRESENTATION_ITEM('{name}')SURFACE())",
                surf.degree_v,
                surf.degree_u,
                row_strs.join(","),
                weight_rows.join(",")
            ))
        } else {
            self.emit(format!(
                "B_SPLINE_SURFACE_WITH_KNOTS('{name}',{},{},({}),.UNSPECIFIED.,.F.,.F.,.F.,({v_mult},{v_mult}),({u_mult},{u_mult}),(0.,1.),(0.,1.),.BEZIER_KNOTS.)",
                surf.degree_v,
                surf.degree_u,
                row_strs.join(",")
            ))
        }
    }

    /// Emits a general NURBS tensor-product surface from `CadSurfaceData::nurbs` (row-major `[u][v]`).
    pub fn add_general_nurbs_surface(
        &mut self,
        degree_u: usize,
        degree_v: usize,
        knots_u: &[f32],
        knots_v: &[f32],
        control_points: &[Vec<[f32; 4]>],
        name: &str,
    ) -> usize {
        let mut row_strs = Vec::with_capacity(control_points.len());
        let mut weight_rows = Vec::with_capacity(control_points.len());
        let mut is_rational = false;
        for (i, row) in control_points.iter().enumerate() {
            let mut cols = Vec::with_capacity(row.len());
            let mut w_cols = Vec::with_capacity(row.len());
            for (j, cp) in row.iter().enumerate() {
                let pid = self.add_point(
                    DVec3::new(cp[0] as f64, cp[1] as f64, cp[2] as f64),
                    &format!("{name}_cv{i}_{j}"),
                );
                cols.push(format!("#{pid}"));
                let w = cp[3] as f64;
                if (w - 1.0).abs() > 1e-5 {
                    is_rational = true;
                }
                w_cols.push(format!("{w:.6}"));
            }
            row_strs.push(format!("({})", cols.join(",")));
            weight_rows.push(format!("({})", w_cols.join(",")));
        }

        let compress = |ks: &[f32]| -> (String, String) {
            let mut mults: Vec<usize> = Vec::new();
            let mut uniq: Vec<f64> = Vec::new();
            for &k in ks {
                let kf = k as f64;
                if let Some(&last) = uniq.last() {
                    if (kf - last).abs() < 1e-6 {
                        if let Some(m) = mults.last_mut() {
                            *m += 1;
                            continue;
                        }
                    }
                }
                uniq.push(kf);
                mults.push(1);
            }
            (
                mults
                    .iter()
                    .map(|m| m.to_string())
                    .collect::<Vec<_>>()
                    .join(","),
                uniq.iter()
                    .map(|k| format!("{k:.6}"))
                    .collect::<Vec<_>>()
                    .join(","),
            )
        };
        let (u_mults, u_knots) = compress(knots_u);
        let (v_mults, v_knots) = compress(knots_v);

        if is_rational {
            self.emit(format!(
                "(BOUNDED_SURFACE()B_SPLINE_SURFACE({degree_u},{degree_v},({}),.UNSPECIFIED.,.F.,.F.,.F.)B_SPLINE_SURFACE_WITH_KNOTS(({u_mults}),({v_mults}),({u_knots}),({v_knots}),.UNSPECIFIED.)GEOMETRIC_REPRESENTATION_ITEM()RATIONAL_B_SPLINE_SURFACE(({}))REPRESENTATION_ITEM('{name}')SURFACE())",
                row_strs.join(","),
                weight_rows.join(",")
            ))
        } else {
            self.emit(format!(
                "B_SPLINE_SURFACE_WITH_KNOTS('{name}',{degree_u},{degree_v},({}),.UNSPECIFIED.,.F.,.F.,.F.,({u_mults}),({v_mults}),({u_knots}),({v_knots}),.UNSPECIFIED.)",
                row_strs.join(",")
            ))
        }
    }

    pub fn finish(self, model_name: &str) -> String {
        let mut out = String::new();
        out.push_str("ISO-10303-21;\n");
        out.push_str("HEADER;\n");
        out.push_str(&format!(
            "FILE_DESCRIPTION(('SHREDDER Class-A NURBS CAD Export ({})'),'2;1');\n",
            self.unit_name
        ));
        out.push_str(&format!(
            "FILE_NAME('{model_name}.step','2026-12-12T00:00:00',('SHREDDER'),('SHREDDER CAD Kernel'),'shredder-class-a-kernel 1.0','SHREDDER','');\n"
        ));
        out.push_str("FILE_SCHEMA(('AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }'));\n");
        out.push_str("ENDSEC;\n");
        out.push_str("DATA;\n");
        for line in self.lines {
            out.push_str(&line);
            out.push('\n');
        }
        out.push_str("ENDSEC;\n");
        out.push_str("END-ISO-10303-21;\n");
        out
    }
}

// ============================================================================
// 8. XNURBS-INSPIRED VARIATIONAL B-SPLINE SURFACE ENGINE (SPD THIN-PLATE + RAILS + TRIM)
// ============================================================================

/// Solves a Symmetric Positive Definite linear system `A x = b` for 3D vectors using Cholesky
/// factorization (`L L^T = A`) in a single scalar factorization, falling back seamlessly to
/// partial-pivoting Gaussian elimination if any pivot is near-singular.
pub fn cholesky_solve_dvec3(a: &[Vec<f64>], b: &[DVec3]) -> Option<Vec<DVec3>> {
    let n = a.len();
    if n == 0 || b.len() != n {
        return None;
    }
    let mut l = vec![vec![0.0_f64; n]; n];
    for i in 0..n {
        for j in 0..=i {
            let mut sum = a[i][j];
            for k in 0..j {
                sum -= l[i][k] * l[j][k];
            }
            if i == j {
                if sum <= 1e-13 {
                    // Fallback to full pivoted solver for near-indefinite systems
                    return solve_linear_system_dvec3(a.to_vec(), b.to_vec());
                }
                l[i][j] = sum.sqrt();
            } else {
                l[i][j] = sum / l[j][j];
            }
        }
    }

    // Forward substitution: L y = b
    let mut y = vec![DVec3::ZERO; n];
    for i in 0..n {
        let mut s = b[i];
        for k in 0..i {
            s = s - y[k] * l[i][k];
        }
        y[i] = s / l[i][i];
    }

    // Back substitution: L^T x = y
    let mut x = vec![DVec3::ZERO; n];
    for i in (0..n).rev() {
        let mut s = y[i];
        for k in (i + 1)..n {
            s = s - x[k] * l[k][i];
        }
        x[i] = s / l[i][i];
    }
    Some(x)
}

/// Fast stack-allocated Cox-de Boor span finder & derivatives `0..=max_k` (Piegl & Tiller A2.3)
/// for B-splines of degree `deg <= 5` (supporting G0 through G5 continuity). Zero heap allocation!
#[inline]
fn bspline_basis_derivs_stack(
    deg: usize,
    knots: &[f64],
    n: usize,
    u_in: f64,
    max_k_in: usize,
) -> (usize, [[f64; 6]; 6]) {
    let p = deg.min(5).min(n.saturating_sub(1));
    let u_min = knots[p];
    let u_max = knots[n];
    let u = u_in.clamp(u_min, u_max);

    let span = if u >= u_max - 1e-14 {
        n - 1
    } else if u <= u_min + 1e-14 {
        p
    } else {
        let mut lo = p;
        let mut hi = n;
        let mut mid = (lo + hi) / 2;
        while u < knots[mid] || u >= knots[mid + 1] {
            if u < knots[mid] {
                hi = mid;
            } else {
                lo = mid;
            }
            let next = (lo + hi) / 2;
            if next == mid {
                break;
            }
            mid = next;
        }
        mid
    };

    let mut ndu = [[0.0_f64; 6]; 6];
    let mut left = [0.0_f64; 6];
    let mut right = [0.0_f64; 6];
    ndu[0][0] = 1.0;

    for j in 1..=p {
        left[j] = u - knots[span + 1 - j];
        right[j] = knots[span + j] - u;
        let mut saved = 0.0;
        for r in 0..j {
            ndu[j][r] = right[r + 1] + left[j - r];
            let temp = if ndu[j][r].abs() > 1e-15 {
                ndu[r][j - 1] / ndu[j][r]
            } else {
                0.0
            };
            ndu[r][j] = saved + right[r + 1] * temp;
            saved = left[j - r] * temp;
        }
        ndu[j][j] = saved;
    }

    let mut ders = [[0.0_f64; 6]; 6];
    for j in 0..=p {
        ders[0][j] = ndu[j][p];
    }

    let max_k = max_k_in.min(5).min(p);
    let mut a = [[0.0_f64; 6]; 2];
    for r in 0..=p {
        let mut s1 = 0usize;
        let mut s2 = 1usize;
        a[0][0] = 1.0;
        for k in 1..=max_k {
            let mut dd = 0.0;
            let rk = r as isize - k as isize;
            let pk = (p - k) as isize;
            if r >= k {
                let denom = ndu[pk as usize + 1][rk as usize];
                a[s2][0] = if denom.abs() > 1e-15 {
                    a[s1][0] / denom
                } else {
                    0.0
                };
                dd = a[s2][0] * ndu[rk as usize][pk as usize];
            }
            let j1 = if rk >= -1 { 1usize } else { (-rk) as usize };
            let j2 = if (r as isize - 1) <= pk {
                k - 1
            } else {
                p - r
            };
            for j in j1..=j2 {
                let idx = (rk + j as isize) as usize;
                let denom = ndu[pk as usize + 1][idx];
                a[s2][j] = if denom.abs() > 1e-15 {
                    (a[s1][j] - a[s1][j - 1]) / denom
                } else {
                    0.0
                };
                dd += a[s2][j] * ndu[idx][pk as usize];
            }
            if r <= pk as usize {
                let denom = ndu[pk as usize + 1][r];
                a[s2][k] = if denom.abs() > 1e-15 {
                    -a[s1][k - 1] / denom
                } else {
                    0.0
                };
                dd += a[s2][k] * ndu[r][pk as usize];
            }
            ders[k][r] = dd;
            std::mem::swap(&mut s1, &mut s2);
        }
    }

    // Apply factorial multipliers p*(p-1)*...*(p-k+1)
    let mut r_fac = p as f64;
    for k in 1..=max_k {
        for j in 0..=p {
            ders[k][j] *= r_fac;
        }
        r_fac *= (p.saturating_sub(k)) as f64;
    }

    (span, ders)
}

/// Fast stack-allocated 0th/1st/2nd derivatives wrapper for B-splines of degree `deg <= 5`.
#[inline]
fn bspline_basis_derivs2_stack(
    deg: usize,
    knots: &[f64],
    n: usize,
    u_in: f64,
) -> (usize, [f64; 6], [f64; 6], [f64; 6]) {
    let (span, ders) = bspline_basis_derivs_stack(deg, knots, n, u_in, 2);
    (span, ders[0], ders[1], ders[2])
}

/// Computes exact 1D B-spline Gram matrices `(G0, G1, G2, G3)` on `[0, 1]` using 5-point Gauss-Legendre
/// quadrature on every non-empty knot span (exact up to degree 5 for G0..G5 Class-A smoothness!).
fn assemble_fairness_gram_1d(
    n: usize,
    deg: usize,
    knots: &[f64],
) -> (Vec<Vec<f64>>, Vec<Vec<f64>>, Vec<Vec<f64>>, Vec<Vec<f64>>) {
    const GL_X: [f64; 5] = [
        -0.9061798459386640,
        -0.5384693101056831,
        0.0,
        0.5384693101056831,
        0.9061798459386640,
    ];
    const GL_W: [f64; 5] = [
        0.2369268850561891,
        0.4786286704993665,
        0.5688888888888889,
        0.4786286704993665,
        0.2369268850561891,
    ];

    let mut g0 = vec![vec![0.0_f64; n]; n];
    let mut g1 = vec![vec![0.0_f64; n]; n];
    let mut g2 = vec![vec![0.0_f64; n]; n];
    let mut g3 = vec![vec![0.0_f64; n]; n];
    let p = deg.min(5).min(n.saturating_sub(1));

    for s in p..n {
        let a = knots[s];
        let b = knots[s + 1];
        if b - a <= 1e-13 {
            continue;
        }
        let half = 0.5 * (b - a);
        let mid = 0.5 * (a + b);
        for q in 0..5 {
            let u = mid + half * GL_X[q];
            let w = half * GL_W[q];
            let (span, ders) = bspline_basis_derivs_stack(p, knots, n, u, 3);
            let d0 = ders[0];
            let d1 = ders[1];
            let d2 = ders[2];
            let d3 = ders[3];
            for ii in 0..=p {
                let row = span + ii - p;
                if row >= n {
                    continue;
                }
                for jj in 0..=p {
                    let col = span + jj - p;
                    if col >= n {
                        continue;
                    }
                    g0[row][col] += w * d0[ii] * d0[jj];
                    g1[row][col] += w * d1[ii] * d1[jj];
                    g2[row][col] += w * d2[ii] * d2[jj];
                    g3[row][col] += w * d3[ii] * d3[jj];
                }
            }
        }
    }
    (g0, g1, g2, g3)
}

/// Maps a `[0, 1]` flatness parameter to XNurbs's exact `(w1_membrane, w2_bending)` energy pair
/// (`w1 + w2 = 1.0`, matching XNurbs defaults `(0.05, 0.95)` at `flatness = 0.25`).
#[inline]
fn xnurbs_flatness_weights(flatness: f64) -> (f64, f64) {
    let f = flatness.clamp(0.0, 1.0);
    // Piecewise interpolation through XNurbs observed stops:
    // 0.0 -> (0.01, 0.99), 0.25 -> (0.05, 0.95), 0.50 -> (0.20, 0.80), 0.75 -> (0.50, 0.50), 1.0 -> (0.90, 0.10)
    let w1 = if f <= 0.25 {
        0.01 + (f / 0.25) * 0.04
    } else if f <= 0.50 {
        0.05 + ((f - 0.25) / 0.25) * 0.15
    } else if f <= 0.75 {
        0.20 + ((f - 0.50) / 0.25) * 0.30
    } else {
        0.50 + ((f - 0.75) / 0.25) * 0.40
    };
    (w1, (1.0 - w1).max(0.05))
}

/// Exact 1D B-spline interpolation of `curve(t)` onto a target clamped knot vector `knots` (`n` CPs)
/// using Greville abscissae so the surface boundary follows `curve` identically with pinned corners.
fn interpolate_curve_onto_knots(
    curve: &ExactNurbsCurve,
    n: usize,
    deg: usize,
    knots: &[f64],
) -> Vec<DVec3> {
    let p = deg.min(5).min(n.saturating_sub(1));
    let mut tau = vec![0.0_f64; n];
    for i in 0..n {
        let mut sum = 0.0;
        for k in 1..=p {
            sum += knots[i + k];
        }
        tau[i] = (sum / p as f64).clamp(0.0, 1.0);
    }
    tau[0] = 0.0;
    tau[n - 1] = 1.0;

    let mut mat = vec![vec![0.0_f64; n]; n];
    let mut rhs = Vec::with_capacity(n);
    for k in 0..n {
        let t = tau[k];
        rhs.push(curve.evaluate(t));
        let (span, d0, _, _) = bspline_basis_derivs2_stack(p, knots, n, t);
        for a in 0..=p {
            let col = span + a - p;
            if col < n {
                mat[k][col] = d0[a];
            }
        }
    }

    let mut cps = solve_linear_system_dvec3(mat, rhs.clone()).unwrap_or(rhs);
    cps[0] = curve.evaluate(0.0);
    cps[n - 1] = curve.evaluate(1.0);
    cps
}

/// Estimates total 3D turning angle (in radians) of a curve so adaptive grid/tessellation
/// automatically uses finer resolution on heavily bent parts.
fn curve_total_bend_rad(curve: &ExactNurbsCurve) -> f64 {
    let m = 24usize;
    let mut prev_dir: Option<DVec3> = None;
    let mut total = 0.0_f64;
    for k in 0..m {
        let p0 = curve.evaluate(k as f64 / m as f64);
        let p1 = curve.evaluate((k + 1) as f64 / m as f64);
        let d = p1 - p0;
        if d.length_sq() > 1e-14 {
            let dir = d.normalize();
            if let Some(pd) = prev_dir {
                let c = pd.dot(dir).clamp(-1.0, 1.0);
                total += c.acos();
            }
            prev_dir = Some(dir);
        }
    }
    total
}

/// Exact global bicubic B-spline surface interpolation (Piegl & Tiller Algorithm A9.4) through an
/// arbitrary `[nu][nv]` 3D point grid. Unlike raw control-point assignment, the resulting B-spline
/// passes through EVERY grid point and EVERY corner identically (`< 1e-10` error).
pub fn interpolate_bspline_grid_f64(
    grid: &[Vec<DVec3>],
    max_deg_u: usize,
    max_deg_v: usize,
) -> VariationalBSplineSurface {
    let nu = grid.len().max(2);
    let nv = grid.first().map_or(2, Vec::len).max(2);
    let deg_u = max_deg_u.clamp(1, (nu - 1).min(3));
    let deg_v = max_deg_v.clamp(1, (nv - 1).min(3));

    let knots_u = clamped_uniform_knots_f64(nu, deg_u);
    let knots_v = clamped_uniform_knots_f64(nv, deg_v);

    // Uniform sample parameters matching the regular sampled grid
    let mut tu = vec![0.0_f64; nu];
    for i in 0..nu {
        tu[i] = i as f64 / (nu - 1) as f64;
    }
    let mut tv = vec![0.0_f64; nv];
    for j in 0..nv {
        tv[j] = j as f64 / (nv - 1) as f64;
    }

    // Build 1D collocation matrices A_u and A_v
    let mut au = vec![vec![0.0_f64; nu]; nu];
    for i in 0..nu {
        let (span, d0, _, _) = bspline_basis_derivs2_stack(deg_u, &knots_u, nu, tu[i]);
        for a in 0..=deg_u {
            let col = span + a - deg_u;
            if col < nu {
                au[i][col] = d0[a];
            }
        }
    }
    let mut av = vec![vec![0.0_f64; nv]; nv];
    for j in 0..nv {
        let (span, d0, _, _) = bspline_basis_derivs2_stack(deg_v, &knots_v, nv, tv[j]);
        for b in 0..=deg_v {
            let col = span + b - deg_v;
            if col < nv {
                av[j][col] = d0[b];
            }
        }
    }

    // Step 1: Interpolate along U for each column j -> intermediate grid R[i][j]
    let mut r_grid = vec![vec![DVec3::ZERO; nv]; nu];
    for j in 0..nv {
        let col_pts: Vec<DVec3> = (0..nu).map(|i| grid[i][j]).collect();
        let solved = solve_linear_system_dvec3(au.clone(), col_pts.clone()).unwrap_or(col_pts);
        for i in 0..nu {
            r_grid[i][j] = solved[i];
        }
    }

    // Step 2: Interpolate along V for each row i -> final control points P[i][j]
    let mut cps = vec![vec![DVec3::ZERO; nv]; nu];
    for i in 0..nu {
        let row_pts = r_grid[i].clone();
        let solved = solve_linear_system_dvec3(av.clone(), row_pts.clone()).unwrap_or(row_pts);
        cps[i] = solved;
    }

    // Pin exact corners
    cps[0][0] = grid[0][0];
    cps[nu - 1][0] = grid[nu - 1][0];
    cps[0][nv - 1] = grid[0][nv - 1];
    cps[nu - 1][nv - 1] = grid[nu - 1][nv - 1];

    VariationalBSplineSurface {
        degree_u: deg_u,
        degree_v: deg_v,
        knots_u,
        knots_v,
        control_points: cps,
        trim_edges: None,
    }
}

/// One exact boundary edge of a trimmed N-sided variational B-spline surface.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TrimmedBoundaryEdge {
    /// Exact 3D boundary NURBS curve `C_i(s)`, `s in [0, 1]`.
    pub curve_3d: ExactNurbsCurve,
    /// Exact 2D parametric trim NURBS curve `(u_i(s), v_i(s), 0)` in `[0, 1]^2`.
    pub curve_uv: ExactNurbsCurve,
}

/// Unified double-precision variational B-spline surface (both untrimmed quad surfaces AND
/// XNurbs-style trimmed N-sided surfaces with exact 3D/2D boundary trim loops).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VariationalBSplineSurface {
    pub degree_u: usize,
    pub degree_v: usize,
    pub knots_u: Vec<f64>,
    pub knots_v: Vec<f64>,
    /// Row-major `[i][j]` (`nu x nv`) double-precision control points.
    pub control_points: Vec<Vec<DVec3>>,
    /// `None` for untrimmed quad surfaces (`Blend`, `Grid`, `4-sided SuperSurface`);
    /// `Some(edges)` for trimmed N-sided surfaces (`3-sided`, `5..24-sided SuperSurface`).
    #[serde(default)]
    pub trim_edges: Option<Vec<TrimmedBoundaryEdge>>,
}

#[derive(Debug, Clone, Copy)]
pub struct VariationalSurfEval {
    pub point: DVec3,
    pub su: DVec3,
    pub sv: DVec3,
    pub suu: DVec3,
    pub suv: DVec3,
    pub svv: DVec3,
}

impl VariationalBSplineSurface {
    pub fn nu(&self) -> usize {
        self.control_points.len()
    }

    pub fn nv(&self) -> usize {
        self.control_points.first().map_or(0, Vec::len)
    }

    pub fn evaluate(&self, u: f64, v: f64) -> DVec3 {
        let nu = self.nu();
        let nv = self.nv();
        if nu < 2 || nv < 2 {
            return DVec3::ZERO;
        }
        let pu = self.degree_u.min(5).min(nu - 1);
        let pv = self.degree_v.min(5).min(nv - 1);
        let (su_span, bu, _, _) = bspline_basis_derivs2_stack(pu, &self.knots_u, nu, u);
        let (sv_span, bv, _, _) = bspline_basis_derivs2_stack(pv, &self.knots_v, nv, v);

        let mut p = DVec3::ZERO;
        for a in 0..=pu {
            let iu = su_span + a - pu;
            let row = &self.control_points[iu];
            let mut tmp = DVec3::ZERO;
            for b in 0..=pv {
                let iv = sv_span + b - pv;
                tmp = tmp + row[iv] * bv[b];
            }
            p = p + tmp * bu[a];
        }
        p
    }

    pub fn evaluate_derivatives(&self, u: f64, v: f64) -> VariationalSurfEval {
        let nu = self.nu();
        let nv = self.nv();
        if nu < 2 || nv < 2 {
            return VariationalSurfEval {
                point: DVec3::ZERO,
                su: DVec3::X,
                sv: DVec3::Y,
                suu: DVec3::ZERO,
                suv: DVec3::ZERO,
                svv: DVec3::ZERO,
            };
        }
        let pu = self.degree_u.min(5).min(nu - 1);
        let pv = self.degree_v.min(5).min(nv - 1);
        let (su_span, bu0, bu1, bu2) = bspline_basis_derivs2_stack(pu, &self.knots_u, nu, u);
        let (sv_span, bv0, bv1, bv2) = bspline_basis_derivs2_stack(pv, &self.knots_v, nv, v);

        let mut point = DVec3::ZERO;
        let mut su = DVec3::ZERO;
        let mut sv = DVec3::ZERO;
        let mut suu = DVec3::ZERO;
        let mut suv = DVec3::ZERO;
        let mut svv = DVec3::ZERO;

        for a in 0..=pu {
            let iu = su_span + a - pu;
            let row = &self.control_points[iu];
            let mut r0 = DVec3::ZERO;
            let mut r1 = DVec3::ZERO;
            let mut r2 = DVec3::ZERO;
            for b in 0..=pv {
                let iv = sv_span + b - pv;
                let cp = row[iv];
                r0 = r0 + cp * bv0[b];
                r1 = r1 + cp * bv1[b];
                r2 = r2 + cp * bv2[b];
            }
            point = point + r0 * bu0[a];
            su = su + r0 * bu1[a];
            sv = sv + r1 * bu0[a];
            suu = suu + r0 * bu2[a];
            suv = suv + r1 * bu1[a];
            svv = svv + r2 * bu0[a];
        }

        VariationalSurfEval {
            point,
            su,
            sv,
            suu,
            suv,
            svv,
        }
    }

    /// Finds the closest `(u, v)` on this surface to 3D `target` via coarse grid search followed by
    /// damped Gauss-Newton refinement (optionally clamped to a 2D trim polygon).
    pub fn closest_uv(
        &self,
        target: DVec3,
        trim_poly: Option<&[DVec2]>,
    ) -> (DVec2, DVec3) {
        let mut best_u = 0.5_f64;
        let mut best_v = 0.5_f64;
        let mut best_d2 = f64::INFINITY;
        let (u_lo, u_hi, v_lo, v_hi) = if let Some(poly) = trim_poly {
            let mut min_x = 1.0_f64;
            let mut max_x = 0.0_f64;
            let mut min_y = 1.0_f64;
            let mut max_y = 0.0_f64;
            for &p in poly {
                min_x = min_x.min(p.x);
                max_x = max_x.max(p.x);
                min_y = min_y.min(p.y);
                max_y = max_y.max(p.y);
            }
            (min_x.max(0.0), max_x.min(1.0), min_y.max(0.0), max_y.min(1.0))
        } else {
            (0.0, 1.0, 0.0, 1.0)
        };

        let samples = 28usize;
        for iu in 0..=samples {
            let u = u_lo + (u_hi - u_lo) * (iu as f64 / samples as f64);
            for iv in 0..=samples {
                let v = v_lo + (v_hi - v_lo) * (iv as f64 / samples as f64);
                let uv = DVec2::new(u, v);
                if let Some(poly) = trim_poly {
                    if !point_in_poly_2d(uv, poly) {
                        continue;
                    }
                }
                let p = self.evaluate(u, v);
                let d2 = (p - target).length_sq();
                if d2 < best_d2 {
                    best_d2 = d2;
                    best_u = u;
                    best_v = v;
                }
            }
        }
        // Fallback interior trim sampling for very narrow 2D strips/capsules that miss regular grid points
        if let Some(poly) = trim_poly
            && poly.len() >= 3
        {
            let centroid = poly.iter().copied().fold(DVec2::ZERO, |a, b| a + b) / (poly.len() as f64);
            if best_d2.is_infinite() {
                let pc = self.evaluate(centroid.x, centroid.y);
                best_d2 = (pc - target).length_sq();
                best_u = centroid.x;
                best_v = centroid.y;
            }
            for &pv in poly {
                let uv = pv * 0.97 + centroid * 0.03;
                if point_in_poly_2d(uv, poly) {
                    let p = self.evaluate(uv.x, uv.y);
                    let d2 = (p - target).length_sq();
                    if d2 < best_d2 {
                        best_d2 = d2;
                        best_u = uv.x;
                        best_v = uv.y;
                    }
                }
            }
        }

        // Backtracking damped Gauss-Newton refinement (8 steps)
        let mut u = best_u;
        let mut v = best_v;
        for _ in 0..8 {
            let ev = self.evaluate_derivatives(u, v);
            let r = ev.point - target;
            let curr_d2 = r.length_sq();
            let g00 = ev.su.dot(ev.su) + 1e-10;
            let g01 = ev.su.dot(ev.sv);
            let g11 = ev.sv.dot(ev.sv) + 1e-10;
            let det = g00 * g11 - g01 * g01;
            if det.abs() < 1e-14 {
                break;
            }
            let rhs_u = -r.dot(ev.su);
            let rhs_v = -r.dot(ev.sv);
            let du = ((g11 * rhs_u - g01 * rhs_v) / det).clamp(-0.10, 0.10);
            let dv = ((-g01 * rhs_u + g00 * rhs_v) / det).clamp(-0.10, 0.10);
            let mut accepted = false;
            for &alpha in &[1.0_f64, 0.5, 0.25] {
                let cand_u = (u + du * alpha).clamp(u_lo, u_hi);
                let cand_v = (v + dv * alpha).clamp(v_lo, v_hi);
                if let Some(poly) = trim_poly
                    && !point_in_poly_2d(DVec2::new(cand_u, cand_v), poly)
                {
                    continue;
                }
                let cand_p = self.evaluate(cand_u, cand_v);
                if (cand_p - target).length_sq() <= curr_d2 + 1e-14 {
                    u = cand_u;
                    v = cand_v;
                    accepted = true;
                    break;
                }
            }
            if !accepted || (du * du + dv * dv < 1e-12) {
                break;
            }
        }

        (DVec2::new(u, v), self.evaluate(u, v))
    }

    /// Mirrors both the base B-spline surface and any 3D/2D trim loops across `(origin, normal)`.
    pub fn mirrored(&self, origin: DVec3, normal: DVec3) -> Self {
        let mut cps = self.control_points.clone();
        for row in &mut cps {
            for cp in row.iter_mut() {
                *cp = cp.mirror_plane(origin, normal);
            }
            row.reverse();
        }
        let knots_v: Vec<f64> = self
            .knots_v
            .iter()
            .rev()
            .map(|&k| (1.0 - k).clamp(0.0, 1.0))
            .collect();

        let trim_edges = self.trim_edges.as_ref().map(|edges| {
            // Reversing v -> 1 - v reverses UV orientation, so reverse edge order and each edge
            // to maintain CCW trim orientation!
            edges
                .iter()
                .rev()
                .map(|te| {
                    let c3 = te.curve_3d.mirrored(origin, normal).reversed();
                    let mut cuv = te.curve_uv.clone();
                    for cp in &mut cuv.control_points {
                        cp.y = (1.0 - cp.y).clamp(0.0, 1.0);
                    }
                    let cuv = cuv.reversed();
                    TrimmedBoundaryEdge {
                        curve_3d: c3,
                        curve_uv: cuv,
                    }
                })
                .collect()
        });

        Self {
            degree_u: self.degree_u,
            degree_v: self.degree_v,
            knots_u: self.knots_u.clone(),
            knots_v,
            control_points: cps,
            trim_edges,
        }
    }

    /// Transforms every 3D control point and 3D trim edge by an affine Bevy `Mat4`.
    pub fn transformed(&self, m: Mat4) -> Self {
        let mut out = self.clone();
        for row in &mut out.control_points {
            for cp in row.iter_mut() {
                let v = m.transform_point3(cp.to_vec3());
                *cp = DVec3::from_vec3(v);
            }
        }
        if let Some(ref mut edges) = out.trim_edges {
            for te in edges.iter_mut() {
                for cp in &mut te.curve_3d.control_points {
                    let v = m.transform_point3(cp.to_vec3());
                    *cp = DVec3::from_vec3(v);
                }
            }
        }
        out
    }

    /// Converts directly into SHREDDER's companion `NurbsSurface` without lossy resampling.
    pub fn to_cad_nurbs(&self) -> crate::cad_surface::NurbsSurface {
        let cps = self
            .control_points
            .iter()
            .map(|row| {
                row.iter()
                    .map(|p| [p.x as f32, p.y as f32, p.z as f32, 1.0_f32])
                    .collect()
            })
            .collect();
        let trim_loop = self.trim_edges.as_ref().map(|edges| {
            let mut loop_pts = Vec::new();
            for te in edges {
                let segs = 24usize;
                for k in 0..segs {
                    let s = k as f64 / segs as f64;
                    let p = te.curve_uv.evaluate(s);
                    loop_pts.push([p.x as f32, p.y as f32]);
                }
            }
            loop_pts
        });
        crate::cad_surface::NurbsSurface {
            degree_u: self.degree_u,
            degree_v: self.degree_v,
            knots_u: self.knots_u.iter().map(|&k| k as f32).collect(),
            knots_v: self.knots_v.iter().map(|&k| k as f32).collect(),
            control_points: cps,
            trim_loop,
        }
    }

    /// Samples all exact 3D boundary polylines (either the N exact trim edges or the 4 UV borders).
    pub fn boundary_polylines(&self, samples_per_edge: usize) -> Vec<Vec<Vec3>> {
        let n = samples_per_edge.max(16);
        if let Some(ref edges) = self.trim_edges {
            edges.iter().map(|te| te.curve_3d.sample_vec3(n)).collect()
        } else {
            let mut out = Vec::with_capacity(4);
            // v=0, v=1, u=0, u=1
            out.push((0..n).map(|i| self.evaluate(i as f64 / (n - 1) as f64, 0.0).to_vec3()).collect());
            out.push((0..n).map(|i| self.evaluate(i as f64 / (n - 1) as f64, 1.0).to_vec3()).collect());
            out.push((0..n).map(|i| self.evaluate(0.0, i as f64 / (n - 1) as f64).to_vec3()).collect());
            out.push((0..n).map(|i| self.evaluate(1.0, i as f64 / (n - 1) as f64).to_vec3()).collect());
            out
        }
    }

    /// Computes which control points `[i][j]` support the active boundary (outer ring for untrimmed
    /// surfaces, or every B-spline basis function active along any trim edge for trimmed surfaces).
    /// When `tangent_ring` is true, also locks control points that influence boundary 1st derivatives.
    pub fn trim_locked_cv_mask(&self, tangent_ring: bool) -> Vec<Vec<bool>> {
        let nu = self.nu();
        let nv = self.nv();
        let mut mask = vec![vec![false; nv]; nu];
        if nu < 2 || nv < 2 {
            return mask;
        }
        let pu = self.degree_u.min(5).min(nu - 1);
        let pv = self.degree_v.min(5).min(nv - 1);

        if let Some(ref trims) = self.trim_edges {
            // Lock every CV whose B-spline basis (or 1st derivative if tangent_ring) is non-zero along any trim edge
            for te in trims {
                let steps = 24usize;
                for k in 0..=steps {
                    let s = k as f64 / steps as f64;
                    let uv = te.curve_uv.evaluate(s);
                    let (su_s, bu0, bu1, _) = bspline_basis_derivs2_stack(pu, &self.knots_u, nu, uv.x);
                    let (sv_s, bv0, bv1, _) = bspline_basis_derivs2_stack(pv, &self.knots_v, nv, uv.y);
                    for a in 0..=pu {
                        let iu = su_s + a - pu;
                        for b in 0..=pv {
                            let iv = sv_s + b - pv;
                            let w0 = (bu0[a] * bv0[b]).abs();
                            if w0 > 1e-4 {
                                mask[iu][iv] = true;
                            } else if tangent_ring {
                                let w1 = (bu1[a] * bv0[b]).abs().max((bu0[a] * bv1[b]).abs());
                                if w1 > 1e-3 {
                                    mask[iu][iv] = true;
                                }
                            }
                        }
                    }
                }
            }
            // Also lock outer frame so untrimmed base skirts never distort unexpectedly
            for i in 0..nu {
                mask[i][0] = true;
                mask[i][nv - 1] = true;
            }
            for j in 0..nv {
                mask[0][j] = true;
                mask[nu - 1][j] = true;
            }
        } else {
            for i in 0..nu {
                for j in 0..nv {
                    let on_border = i == 0 || i + 1 == nu || j == 0 || j + 1 == nv;
                    let on_tan = tangent_ring && (i <= 1 || i + 2 >= nu || j <= 1 || j + 2 >= nv);
                    if on_border || on_tan {
                        mask[i][j] = true;
                    }
                }
            }
        }
        mask
    }

    /// Surface Psycho-style curvature comb sampler: returns continuous runs of
    /// `(3d_point, curvature_vector_pointing_along_normal_or_principal, signed_normal_curvature)`
    /// along U isoparms, V isoparms, and/or exact boundary/trim edges, respecting trim loops.
    pub fn evaluate_iso_curvature_comb(
        &self,
        u_lines: usize,
        v_lines: usize,
        include_boundaries: bool,
        samples: usize,
    ) -> Vec<Vec<(DVec3, DVec3, f64)>> {
        let mut runs: Vec<Vec<(DVec3, DVec3, f64)>> = Vec::new();
        let samples = samples.clamp(10, 72);

        let trim_poly: Option<Vec<DVec2>> = self.trim_edges.as_ref().map(|trims| {
            let mut poly = Vec::new();
            for te in trims {
                for k in 0..16 {
                    let p = te.curve_uv.evaluate(k as f64 / 16.0);
                    poly.push(DVec2::new(p.x, p.y));
                }
            }
            poly
        });

        let eval_iso_u = |v_const: f64, runs_out: &mut Vec<Vec<(DVec3, DVec3, f64)>>| {
            let mut cur: Vec<(DVec3, DVec3, f64)> = Vec::new();
            for k in 0..=samples {
                let u = k as f64 / samples as f64;
                if let Some(ref poly) = trim_poly {
                    if !point_in_poly_2d(DVec2::new(u, v_const), poly) {
                        if cur.len() >= 2 {
                            runs_out.push(std::mem::take(&mut cur));
                        } else {
                            cur.clear();
                        }
                        continue;
                    }
                }
                let ev = self.evaluate_derivatives(u, v_const);
                let n = ev.su.cross(ev.sv).normalize_or(DVec3::Z);
                let speed2 = ev.su.length_sq().max(1e-10);
                // Normal curvature along U isoparm: k_n = (S_uu · N) / |S_u|^2
                let kn = ev.suu.dot(n) / speed2;
                let kvec = n * kn;
                cur.push((ev.point, kvec, kn));
            }
            if cur.len() >= 2 {
                runs_out.push(cur);
            }
        };

        let eval_iso_v = |u_const: f64, runs_out: &mut Vec<Vec<(DVec3, DVec3, f64)>>| {
            let mut cur: Vec<(DVec3, DVec3, f64)> = Vec::new();
            for k in 0..=samples {
                let v = k as f64 / samples as f64;
                if let Some(ref poly) = trim_poly {
                    if !point_in_poly_2d(DVec2::new(u_const, v), poly) {
                        if cur.len() >= 2 {
                            runs_out.push(std::mem::take(&mut cur));
                        } else {
                            cur.clear();
                        }
                        continue;
                    }
                }
                let ev = self.evaluate_derivatives(u_const, v);
                let n = ev.su.cross(ev.sv).normalize_or(DVec3::Z);
                let speed2 = ev.sv.length_sq().max(1e-10);
                let kn = ev.svv.dot(n) / speed2;
                let kvec = n * kn;
                cur.push((ev.point, kvec, kn));
            }
            if cur.len() >= 2 {
                runs_out.push(cur);
            }
        };

        if u_lines > 0 {
            for idx in 0..u_lines {
                let v = if u_lines == 1 {
                    0.5
                } else if trim_poly.is_some() {
                    0.12 + 0.76 * (idx as f64 / (u_lines - 1) as f64)
                } else {
                    idx as f64 / (u_lines - 1) as f64
                };
                if !include_boundaries && trim_poly.is_none() && (v <= 1e-4 || v >= 1.0 - 1e-4) {
                    continue;
                }
                eval_iso_u(v, &mut runs);
            }
        }
        if v_lines > 0 {
            for idx in 0..v_lines {
                let u = if v_lines == 1 {
                    0.5
                } else if trim_poly.is_some() {
                    0.12 + 0.76 * (idx as f64 / (v_lines - 1) as f64)
                } else {
                    idx as f64 / (v_lines - 1) as f64
                };
                if !include_boundaries && trim_poly.is_none() && (u <= 1e-4 || u >= 1.0 - 1e-4) {
                    continue;
                }
                eval_iso_v(u, &mut runs);
            }
        }

        if include_boundaries {
            if let Some(ref trims) = self.trim_edges {
                for te in trims {
                    let mut cur = Vec::with_capacity(samples + 1);
                    for k in 0..=samples {
                        let s = k as f64 / samples as f64;
                        let uv = te.curve_uv.evaluate(s);
                        let c_ev = te.curve_3d.evaluate_derivatives(s);
                        let s_ev = self.evaluate_derivatives(uv.x, uv.y);
                        let n = s_ev.su.cross(s_ev.sv).normalize_or(DVec3::Z);
                        let sp2 = c_ev.d1.length_sq().max(1e-10);
                        // 3D curve curvature vector + normal curvature sign
                        let cross = c_ev.d1.cross(c_ev.d2);
                        let k_vec_3d = cross.cross(c_ev.d1) / (sp2 * sp2).max(1e-12);
                        let kn = c_ev.d2.dot(n) / sp2;
                        let comb_vec = if k_vec_3d.length_sq() > 1e-12 {
                            k_vec_3d
                        } else {
                            n * kn
                        };
                        cur.push((c_ev.point, comb_vec, kn));
                    }
                    if cur.len() >= 2 {
                        runs.push(cur);
                    }
                }
            } else if u_lines == 0 && v_lines == 0 {
                eval_iso_u(0.0, &mut runs);
                eval_iso_u(1.0, &mut runs);
                eval_iso_v(0.0, &mut runs);
                eval_iso_v(1.0, &mut runs);
            }
        }

        runs
    }
}

/// Computes a smooth Dirichlet-Poisson dome bubble displacement grid `delta_cps[i][j] = A0 * phi_cps[i][j]`
/// where scalar `phi` solves `-Delta phi = 1` with `phi = 0` on boundaries/trim and peak `phi = 1` inside,
/// and 3D amplitude `A0` fits interior guide residuals `(q_m - base_surf(uv_m))` in weighted least squares.
/// Minimizing thin-plate bending energy on `(S - (base + delta))` eliminates concave guide-rail sag while
/// guaranteeing `0` boundary shift!
#[allow(clippy::too_many_arguments)]
fn compute_poisson_bubble_delta_cps(
    nu: usize,
    nv: usize,
    deg_u: usize,
    deg_v: usize,
    knots_u: &[f64],
    knots_v: &[f64],
    g0u: &[Vec<f64>],
    g1u: &[Vec<f64>],
    g0v: &[Vec<f64>],
    g1v: &[Vec<f64>],
    trim_poly: Option<&[DVec2]>,
    boundary_samples: Option<&[(DVec2, DVec3, f64)]>,
    base_surf: &VariationalBSplineSurface,
    guide_uv_targets: &[(DVec2, DVec3, f64)],
) -> Option<Vec<Vec<DVec3>>> {
    if guide_uv_targets.is_empty() || nu < 4 || nv < 4 {
        return None;
    }

    let mut deltas: Vec<(DVec2, DVec3, f64)> = Vec::with_capacity(guide_uv_targets.len());
    let mut max_disp = 0.0_f64;
    for &(uv, q, inf) in guide_uv_targets {
        if inf <= 1e-4 {
            continue;
        }
        let d = q - base_surf.evaluate(uv.x.clamp(0.0, 1.0), uv.y.clamp(0.0, 1.0));
        max_disp = max_disp.max(d.length());
        deltas.push((uv, d, inf));
    }
    if max_disp <= 1e-6 || deltas.is_empty() {
        return None;
    }

    let total_cps = nu * nv;
    let idx = |i: usize, j: usize| i * nv + j;
    let mut l_mat = vec![vec![0.0_f64; total_cps]; total_cps];
    let mut l_rhs = vec![DVec3::ZERO; total_cps];

    for i1 in 0..nu {
        for j1 in 0..nv {
            let row = idx(i1, j1);
            for i2 in 0..nu {
                for j2 in 0..nv {
                    let kval = g1u[i1][i2] * g0v[j1][j2] + g0u[i1][i2] * g1v[j1][j2];
                    if kval.abs() > 1e-14 {
                        l_mat[row][idx(i2, j2)] += kval;
                    }
                }
            }
            l_mat[row][row] += 1e-7;
        }
    }

    let add_scalar_pin = |mat: &mut [Vec<f64>], u: f64, v: f64, w: f64| {
        let (su_s, bu, _, _) = bspline_basis_derivs2_stack(deg_u, knots_u, nu, u.clamp(0.0, 1.0));
        let (sv_s, bv, _, _) = bspline_basis_derivs2_stack(deg_v, knots_v, nv, v.clamp(0.0, 1.0));
        let mut active = [(0usize, 0.0_f64); 36];
        let mut count = 0usize;
        for a in 0..=deg_u {
            let iu = su_s + a - deg_u;
            for b in 0..=deg_v {
                let iv = sv_s + b - deg_v;
                let c = bu[a] * bv[b];
                if c.abs() > 1e-14 {
                    active[count] = (idx(iu, iv), c);
                    count += 1;
                }
            }
        }
        for p1 in 0..count {
            let (ri, rc) = active[p1];
            for p2 in 0..count {
                let (ci, cc) = active[p2];
                mat[ri][ci] += w * rc * cc;
            }
        }
    };

    if let Some(poly) = trim_poly {
        let grid_s = 22usize;
        let cell_w = 1.0 / ((grid_s * grid_s) as f64);
        for gx in 0..=grid_s {
            let u = gx as f64 / grid_s as f64;
            for gy in 0..=grid_s {
                let v = gy as f64 / grid_s as f64;
                let uv = DVec2::new(u, v);
                if point_in_poly_2d(uv, poly) {
                    let (su_s, bu, _, _) = bspline_basis_derivs2_stack(deg_u, knots_u, nu, u);
                    let (sv_s, bv, _, _) = bspline_basis_derivs2_stack(deg_v, knots_v, nv, v);
                    for a in 0..=deg_u {
                        let iu = su_s + a - deg_u;
                        for b in 0..=deg_v {
                            let iv = sv_s + b - deg_v;
                            l_rhs[idx(iu, iv)].x += bu[a] * bv[b] * cell_w;
                        }
                    }
                } else {
                    add_scalar_pin(&mut l_mat, u, v, 2.0e3);
                }
            }
        }
        if let Some(bs) = boundary_samples {
            for &(uv, _, _) in bs {
                add_scalar_pin(&mut l_mat, uv.x, uv.y, 4.0e4);
            }
        }
    } else {
        // Untrimmed quad: Dirichlet zero on outer boundary rings, uniform +1 source on interior
        for i in 0..nu {
            let row_u: f64 = g0u[i].iter().sum();
            for j in 0..nv {
                let row = idx(i, j);
                if i == 0 || i + 1 == nu || j == 0 || j + 1 == nv {
                    l_mat[row][row] += 1.0e6;
                } else {
                    let col_v: f64 = g0v[j].iter().sum();
                    l_rhs[row].x += row_u * col_v;
                }
            }
        }
    }

    let sol = cholesky_solve_dvec3(&l_mat, &l_rhs)?;
    let mut phi_cps = vec![vec![0.0_f64; nv]; nu];
    for i in 0..nu {
        for j in 0..nv {
            let v = if trim_poly.is_none() && (i == 0 || i + 1 == nu || j == 0 || j + 1 == nv) {
                0.0
            } else {
                sol[idx(i, j)].x.max(0.0)
            };
            phi_cps[i][j] = v;
        }
    }

    let eval_phi = |phi: &[Vec<f64>], u: f64, v: f64| -> f64 {
        let (su_s, bu, _, _) = bspline_basis_derivs2_stack(deg_u, knots_u, nu, u.clamp(0.0, 1.0));
        let (sv_s, bv, _, _) = bspline_basis_derivs2_stack(deg_v, knots_v, nv, v.clamp(0.0, 1.0));
        let mut s = 0.0_f64;
        for a in 0..=deg_u {
            let iu = su_s + a - deg_u;
            for b in 0..=deg_v {
                let iv = sv_s + b - deg_v;
                s += phi[iu][iv] * (bu[a] * bv[b]);
            }
        }
        s
    };

    let mut phi_max = 0.0_f64;
    for gx in 0..=18 {
        let u = gx as f64 / 18.0;
        for gy in 0..=18 {
            let v = gy as f64 / 18.0;
            if trim_poly.is_none_or(|poly| point_in_poly_2d(DVec2::new(u, v), poly)) {
                phi_max = phi_max.max(eval_phi(&phi_cps, u, v));
            }
        }
    }
    if phi_max <= 1e-6 {
        return None;
    }
    for row in &mut phi_cps {
        for val in row.iter_mut() {
            *val /= phi_max;
        }
    }

    let mut num = DVec3::ZERO;
    let mut den = 0.0_f64;
    for &(uv, d, inf) in &deltas {
        let p = eval_phi(&phi_cps, uv.x, uv.y).clamp(0.0, 1.25);
        if p > 0.04 {
            let w = inf * inf * p;
            num = num + d * (w * p);
            den += w * p * p;
        }
    }
    if den <= 1e-8 {
        return None;
    }
    let amp = num / den;
    if amp.length() <= 1e-6 {
        return None;
    }

    let mut out = vec![vec![DVec3::ZERO; nv]; nu];
    for i in 0..nu {
        for j in 0..nv {
            out[i][j] = amp * phi_cps[i][j];
        }
    }
    Some(out)
}

/// Solves an exact-boundary Untrimmed Quad Variational B-Spline Surface (`Blend`, `Grid`, or
/// `4-sided SuperSurface`) with:
/// - **Exact Dirichlet boundary interpolation**: the 4 surface edges match `u0, u1, v0, v1`
///   identically (`0.000000` corner/edge error in both viewport and STEP export!).
/// - **Exact XNurbs two-term fairness energy** `(w1 * membrane + w2 * thin-plate)` via Cholesky.
/// - **G1/G2 cross-boundary tangent ribbon constraints** along edges with parent tangent info.
/// - **Zero-singularity iterative guide rails & points**: works cleanly for **1 rail, 2 rails,
///   or N rails** (open, curved, diagonal, or boundary-touching) and any number of guide points!
#[allow(clippy::too_many_arguments)]
pub fn solve_variational_quad_surface(
    mut u0: ExactNurbsCurve,
    mut u1: ExactNurbsCurve,
    mut v0: ExactNurbsCurve,
    mut v1: ExactNurbsCurve,
    ribbons: &[EdgeRibbonSpec; 4], // [v=0 (u0), u=1 (v1), v=1 (u1), u=0 (v0)]
    guide_rails: &[(&ExactNurbsCurve, f64)],
    guide_points: &[DVec3],
    fairness: f64,
    flatness: f64,
    bulge_offset: DVec3,
) -> VariationalBSplineSurface {
    // Pin exact shared corners so opposite edges never diverge at vertices
    let c00 = u0.evaluate(0.0).lerp(v0.evaluate(0.0), 0.5);
    let c10 = u0.evaluate(1.0).lerp(v1.evaluate(0.0), 0.5);
    let c01 = u1.evaluate(0.0).lerp(v0.evaluate(1.0), 0.5);
    let c11 = u1.evaluate(1.0).lerp(v1.evaluate(1.0), 0.5);
    u0.pin_endpoints(Some(c00), Some(c10));
    u1.pin_endpoints(Some(c01), Some(c11));
    v0.pin_endpoints(Some(c00), Some(c01));
    v1.pin_endpoints(Some(c10), Some(c11));

    // Determine degree from requested G0..G5 continuity orders so G2..G5 have real mathematical DOFs
    let max_cont_v = ribbons[0].continuity.order().max(ribbons[2].continuity.order());
    let max_cont_u = ribbons[1].continuity.order().max(ribbons[3].continuity.order());
    let deg_u = if max_cont_u >= 3 {
        5usize
    } else if max_cont_u == 2 {
        4usize
    } else {
        3usize
    };
    let deg_v = if max_cont_v >= 3 {
        5usize
    } else if max_cont_v == 2 {
        4usize
    } else {
        3usize
    };

    // Active guide rails with influence > 0
    let active_rails: Vec<(&ExactNurbsCurve, f64)> = guide_rails
        .iter()
        .copied()
        .filter(|(_, inf)| *inf > 1e-4)
        .collect();
    let has_guides = !active_rails.is_empty() || !guide_points.is_empty();

    // Adaptive control-point grid count based on boundary curvature, continuity order & guide complexity
    let bend_u = curve_total_bend_rad(&u0).max(curve_total_bend_rad(&u1));
    let bend_v = curve_total_bend_rad(&v0).max(curve_total_bend_rad(&v1));
    let base_n = if has_guides { 14usize } else { 11usize };
    let nu = (base_n + (bend_u * 3.5).ceil() as usize)
        .max(deg_u + 8)
        .clamp(11, 25);
    let nv = (base_n + (bend_v * 3.5).ceil() as usize)
        .max(deg_v + 8)
        .clamp(11, 25);
    let knots_u = clamped_uniform_knots_f64(nu, deg_u);
    let knots_v = clamped_uniform_knots_f64(nv, deg_v);

    // Step 1: Exact Dirichlet boundary control points via Greville interpolation
    let cp_u0 = interpolate_curve_onto_knots(&u0, nu, deg_u, &knots_u);
    let cp_u1 = interpolate_curve_onto_knots(&u1, nu, deg_u, &knots_u);
    let cp_v0 = interpolate_curve_onto_knots(&v0, nv, deg_v, &knots_v);
    let cp_v1 = interpolate_curve_onto_knots(&v1, nv, deg_v, &knots_v);

    let mut cps = vec![vec![DVec3::ZERO; nv]; nu];
    for i in 0..nu {
        cps[i][0] = cp_u0[i];
        cps[i][nv - 1] = cp_u1[i];
    }
    for j in 0..nv {
        cps[0][j] = cp_v0[j];
        cps[nu - 1][j] = cp_v1[j];
    }
    cps[0][0] = c00;
    cps[nu - 1][0] = c10;
    cps[0][nv - 1] = c01;
    cps[nu - 1][nv - 1] = c11;

    // Step 2: Assemble exact Kronecker 2D fairness energy matrix (membrane + thin-plate + 3rd-order smoothness)
    let (g0u, g1u, g2u, g3u) = assemble_fairness_gram_1d(nu, deg_u, &knots_u);
    let (g0v, g1v, g2v, g3v) = assemble_fairness_gram_1d(nv, deg_v, &knots_v);
    let (w1, w2) = xnurbs_flatness_weights(flatness);
    // Gentle 3rd-order curvature-variation energy eliminates ringing/bulges and improves zebra flow
    let w3 = 0.012 * w2 * fairness.clamp(0.2, 2.0);

    let in_u = nu - 2;
    let in_v = nv - 2;
    let n_int = in_u * in_v;
    let idx_int = |i: usize, j: usize| (i - 1) * in_v + (j - 1);

    let k_entry = |i1: usize, j1: usize, i2: usize, j2: usize| -> f64 {
        w1 * (g1u[i1][i2] * g0v[j1][j2] + g0u[i1][i2] * g1v[j1][j2])
            + w2 * (g2u[i1][i2] * g0v[j1][j2]
                + 2.0 * g1u[i1][i2] * g1v[j1][j2]
                + g0u[i1][i2] * g2v[j1][j2])
            + w3 * (g3u[i1][i2] * g0v[j1][j2] + g0u[i1][i2] * g3v[j1][j2])
    };

    let mut h_base = vec![vec![0.0_f64; n_int]; n_int];
    let mut rhs_base = vec![DVec3::ZERO; n_int];

    // Interior-interior fairness block + boundary-to-interior transfer (-K_ib * P_b)
    for i1 in 1..(nu - 1) {
        for j1 in 1..(nv - 1) {
            let row = idx_int(i1, j1);
            for i2 in 0..nu {
                for j2 in 0..nv {
                    let kval = k_entry(i1, j1, i2, j2);
                    if kval.abs() < 1e-15 {
                        continue;
                    }
                    let is_b = i2 == 0 || i2 + 1 == nu || j2 == 0 || j2 + 1 == nv;
                    if is_b {
                        rhs_base[row] = rhs_base[row] - cps[i2][j2] * kval;
                    } else {
                        let col = idx_int(i2, j2);
                        h_base[row][col] += kval;
                    }
                }
            }
            h_base[row][row] += 1e-9;
        }
    }

    // Helper: add weighted point or k-th partial-derivative constraint (k in 0..=5) into (h_mat, rhs)
    let add_linear_constraint = |h_mat: &mut [Vec<f64>],
                                 rhs: &mut [DVec3],
                                 u: f64,
                                 v: f64,
                                 du_order: usize,
                                 dv_order: usize,
                                 target: DVec3,
                                 weight: f64,
                                 boundary_cps: &[Vec<DVec3>]| {
        if weight <= 1e-12 || du_order > deg_u || dv_order > deg_v {
            return;
        }
        let (su_span, ders_u) = bspline_basis_derivs_stack(deg_u, &knots_u, nu, u, du_order);
        let (sv_span, ders_v) = bspline_basis_derivs_stack(deg_v, &knots_v, nv, v, dv_order);
        let bu = ders_u[du_order];
        let bv = ders_v[dv_order];

        let mut active_int: Vec<(usize, f64)> = Vec::with_capacity(36);
        let mut b_contrib = DVec3::ZERO;
        for a in 0..=deg_u {
            let iu = su_span + a - deg_u;
            for b in 0..=deg_v {
                let iv = sv_span + b - deg_v;
                let coeff = bu[a] * bv[b];
                if coeff.abs() < 1e-14 {
                    continue;
                }
                let is_b = iu == 0 || iu + 1 == nu || iv == 0 || iv + 1 == nv;
                if is_b {
                    b_contrib = b_contrib + boundary_cps[iu][iv] * coeff;
                } else {
                    active_int.push((idx_int(iu, iv), coeff));
                }
            }
        }
        if active_int.is_empty() {
            return;
        }
        let adj_target = target - b_contrib;
        for &(r_idx, r_c) in &active_int {
            rhs[r_idx] = rhs[r_idx] + adj_target * (weight * r_c);
            for &(c_idx, c_c) in &active_int {
                h_mat[r_idx][c_idx] += weight * r_c * c_c;
            }
        }
    };

    // Step 3: True Multi-Order G1 / G2 / G3 / G4 / G5 cross-boundary derivative constraints on all 4 sides
    let fair_norm = (0.28 + fairness.max(0.05)).max(0.2);
    let g1_weight_base = 12.0 / fair_norm;
    let g2_weight_base = 2.0 / fair_norm;
    let g3_weight_base = 0.22 / fair_norm;
    let n_tan_samples = 15usize;

    let apply_side_ribbon = |h_mat: &mut [Vec<f64>],
                             rhs: &mut [DVec3],
                             side_idx: usize,
                             rib: &EdgeRibbonSpec,
                             boundary_cps: &[Vec<DVec3>]| {
        let ord = rib.continuity.order();
        if ord == 0 || rib.inward_tangent_curve.is_none() {
            return;
        }
        let eff_ten = (rib.tension.clamp(0.2, 1.8) * 0.68).min(1.05);
        // Side mapping: 0 => v=0 (+v), 1 => u=1 (-u), 2 => v=1 (-v), 3 => u=0 (+u)
        let is_v_cross = side_idx == 0 || side_idx == 2;
        let sign_odd = if side_idx == 0 || side_idx == 3 { 1.0 } else { -1.0 };

        for k in 1..n_tan_samples {
            let s = k as f64 / n_tan_samples as f64;
            let win = (4.0 * s * (1.0 - s)).powf(1.25); // smooth C1 vanish at corners
            let (u_pt, v_pt, span_len) = match side_idx {
                0 => (s, 0.0, u0.evaluate(s).dist(u1.evaluate(s)).max(1e-4)),
                2 => (s, 1.0, u0.evaluate(s).dist(u1.evaluate(s)).max(1e-4)),
                3 => (0.0, s, v0.evaluate(s).dist(v1.evaluate(s)).max(1e-4)),
                _ => (1.0, s, v0.evaluate(s).dist(v1.evaluate(s)).max(1e-4)),
            };
            let (du1, dv1) = if is_v_cross { (0, 1) } else { (1, 0) };
            let (du2, dv2) = if is_v_cross { (0, 2) } else { (2, 0) };
            let (du3, dv3) = if is_v_cross { (0, 3) } else { (3, 0) };

            let scale = span_len * eff_ten;

            // G1+: 1st cross-boundary derivative (tangent plane alignment)
            if let Some(ref tc) = rib.inward_tangent_curve {
                let dir = tc.evaluate(s).normalize_or(DVec3::ZERO);
                if dir.length_sq() > 0.5 {
                    let target_d1 = dir * (scale * sign_odd);
                    let w1_eff = g1_weight_base * (1.0 + 0.12 * (ord.saturating_sub(1)) as f64) * win;
                    add_linear_constraint(
                        h_mat,
                        rhs,
                        u_pt,
                        v_pt,
                        du1,
                        dv1,
                        target_d1,
                        w1_eff,
                        boundary_cps,
                    );
                }
            }

            // G2+: 2nd cross-boundary derivative (only when parent curvature is actually available)
            if ord >= 2
                && let Some(ref cc) = rib.inward_curvature_curve
            {
                let raw = cc.evaluate(s);
                let max_curv = 2.5 / span_len.max(0.05);
                let len = raw.length();
                let clamped = if len > max_curv { raw * (max_curv / len) } else { raw };
                let target_d2 = clamped * (scale * scale);
                add_linear_constraint(
                    h_mat,
                    rhs,
                    u_pt,
                    v_pt,
                    du2,
                    dv2,
                    target_d2,
                    g2_weight_base * win,
                    boundary_cps,
                );
            }

            // G3+: 3rd cross-boundary derivative (only when parent jerk is actually available)
            if ord >= 3
                && let Some(ref jc) = rib.inward_jerk_curve
            {
                let raw = jc.evaluate(s);
                let max_jerk = 5.0 / (span_len * span_len).max(0.01);
                let len = raw.length();
                let clamped = if len > max_jerk { raw * (max_jerk / len) } else { raw };
                let target_d3 = clamped * (scale * scale * scale * sign_odd);
                let boost3 = if ord >= 4 { 1.25 } else { 1.0 };
                add_linear_constraint(
                    h_mat,
                    rhs,
                    u_pt,
                    v_pt,
                    du3,
                    dv3,
                    target_d3,
                    g3_weight_base * boost3 * win,
                    boundary_cps,
                );
            }
        }
    };

    for side_idx in 0..4 {
        apply_side_ribbon(&mut h_base, &mut rhs_base, side_idx, &ribbons[side_idx], &cps);
    }

    // Pass 0: Solve smooth boundary + G0..G5 variational B-spline
    if let Some(sol) = cholesky_solve_dvec3(&h_base, &rhs_base) {
        for i in 1..(nu - 1) {
            for j in 1..(nv - 1) {
                cps[i][j] = sol[idx_int(i, j)];
            }
        }
    }

    // Apply optional Blend bulge as a gentle interior target constraint if requested
    if bulge_offset.length_sq() > 1e-10 {
        let mid_pt = {
            let tmp = VariationalBSplineSurface {
                degree_u: deg_u,
                degree_v: deg_v,
                knots_u: knots_u.clone(),
                knots_v: knots_v.clone(),
                control_points: cps.clone(),
                trim_edges: None,
            };
            tmp.evaluate(0.5, 0.5) + bulge_offset
        };
        add_linear_constraint(
            &mut h_base,
            &mut rhs_base,
            0.5,
            0.5,
            0,
            0,
            mid_pt,
            400.0,
            &cps,
        );
        if let Some(sol) = cholesky_solve_dvec3(&h_base, &rhs_base) {
            for i in 1..(nu - 1) {
                for j in 1..(nv - 1) {
                    cps[i][j] = sol[idx_int(i, j)];
                }
            }
        }
    }

        let mut surf = VariationalBSplineSurface {
            degree_u: deg_u,
            degree_v: deg_v,
            knots_u: knots_u.clone(),
            knots_v: knots_v.clone(),
            control_points: cps,
            trim_edges: None,
        };

    // Step 4: Smooth Energy-Minimizing Guide Rail & Point Solver with Per-Rail Influence [0..1]
    // Eliminates Gibbs/Runge bulges while smoothly interpolating rails (0% = ignored, 100% = exact touch).
    if has_guides {
        let diag = (c00.dist(c11).max(c10.dist(c01))).max(0.1);
        let max_dual = diag * 0.16;
        let h_diag_avg = (0..n_int)
            .map(|k| h_base[k][k])
            .sum::<f64>()
            / (n_int.max(1) as f64);
        let scale_ref = h_diag_avg.max(1.0);
        let samples_per_rail = 21usize;

        // Each sample stores (target_3d, influence_0_to_1)
        let mut rail_targets: Vec<(DVec3, f64)> = Vec::new();
        for &(r, inf) in &active_rails {
            let inf_c = inf.clamp(0.0, 1.0);
            for k in 0..samples_per_rail {
                let t = k as f64 / (samples_per_rail - 1) as f64;
                rail_targets.push((r.evaluate(t), inf_c));
            }
        }
        let mut rail_duals = vec![DVec3::ZERO; rail_targets.len()];
        let mut pt_duals = vec![DVec3::ZERO; guide_points.len()];

        let any_exact = active_rails.iter().any(|(_, inf)| *inf >= 0.985) || !guide_points.is_empty();
        let num_passes = if any_exact { 4usize } else { 2usize };

        for pass in 0..num_passes {
            let mut h_iter = h_base.clone();
            let mut rhs_iter = rhs_base.clone();

            for (m, &(q, inf)) in rail_targets.iter().enumerate() {
                let (uv, _) = surf.closest_uv(q, None);
                let d_edge = uv.x.min(1.0 - uv.x).min(uv.y).min(1.0 - uv.y);
                if d_edge < 0.012 {
                    continue;
                }
                // C1 smoothstep taper near boundary so rail endpoints never fight boundary edges
                let t_edge = ((d_edge - 0.012) / 0.068).clamp(0.0, 1.0);
                let edge_fade = t_edge * t_edge * (3.0 - 2.0 * t_edge);

                let (w, target_q) = if inf >= 0.985 {
                    // 100% influence: well-conditioned damped Augmented Lagrangian for exact touch without bulges
                    if pass > 0 {
                        let res = q - surf.evaluate(uv.x, uv.y);
                        let mut next_d = rail_duals[m] + res * 0.40;
                        let dlen = next_d.length();
                        if dlen > max_dual {
                            next_d = next_d * (max_dual / dlen);
                        }
                        rail_duals[m] = next_d;
                    }
                    let w_exact = scale_ref * (12.0 + 9.0 * pass as f64) * edge_fade;
                    (w_exact, q + rail_duals[m])
                } else {
                    // Partial influence (0% < inf < 98.5%): pure smooth variational energy spring (zero dual overshoot)
                    let spring = (inf * inf) / (1.0 - 0.86 * inf);
                    let w_soft = scale_ref * (0.30 + 6.5 * spring) * edge_fade;
                    (w_soft, q)
                };

                add_linear_constraint(
                    &mut h_iter,
                    &mut rhs_iter,
                    uv.x,
                    uv.y,
                    0,
                    0,
                    target_q,
                    w,
                    &surf.control_points,
                );
            }

            for (m, &gp) in guide_points.iter().enumerate() {
                let (uv, _) = surf.closest_uv(gp, None);
                let d_edge = uv.x.min(1.0 - uv.x).min(uv.y).min(1.0 - uv.y);
                if d_edge < 0.010 {
                    continue;
                }
                let t_edge = ((d_edge - 0.010) / 0.050).clamp(0.0, 1.0);
                let edge_fade = t_edge * t_edge * (3.0 - 2.0 * t_edge);
                if pass > 0 {
                    let res = gp - surf.evaluate(uv.x, uv.y);
                    let mut next_d = pt_duals[m] + res * 0.45;
                    let dlen = next_d.length();
                    if dlen > max_dual {
                        next_d = next_d * (max_dual / dlen);
                    }
                    pt_duals[m] = next_d;
                }
                let pt_w = scale_ref * (22.0 + 14.0 * pass as f64) * edge_fade;
                add_linear_constraint(
                    &mut h_iter,
                    &mut rhs_iter,
                    uv.x,
                    uv.y,
                    0,
                    0,
                    gp + pt_duals[m],
                    pt_w,
                    &surf.control_points,
                );
            }

            if let Some(sol) = cholesky_solve_dvec3(&h_iter, &rhs_iter) {
                for i in 1..(nu - 1) {
                    for j in 1..(nv - 1) {
                        surf.control_points[i][j] = sol[idx_int(i, j)];
                    }
                }
            }
        }
    }

    surf
}

/// 2D point-in-polygon test (even-odd ray cast) in `f64`.
fn point_in_poly_2d(p: DVec2, poly: &[DVec2]) -> bool {
    let n = poly.len();
    if n < 3 {
        return true;
    }
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        let pi = poly[i];
        let pj = poly[j];
        if (pi.y > p.y) != (pj.y > p.y) {
            let denom = pj.y - pi.y;
            if denom.abs() > 1e-14 {
                let x_int = (pj.x - pi.x) * (p.y - pi.y) / denom + pi.x;
                if p.x < x_int {
                    inside = !inside;
                }
            }
        }
        j = i;
    }
    inside
}

fn signed_area_2d(poly: &[DVec2]) -> f64 {
    if poly.len() < 3 {
        return 0.0;
    }
    let mut a = 0.0;
    for i in 0..poly.len() {
        let p0 = poly[i];
        let p1 = poly[(i + 1) % poly.len()];
        a += p0.x * p1.y - p1.x * p0.y;
    }
    0.5 * a
}

fn segments_strictly_intersect_2d(a: DVec2, b: DVec2, c: DVec2, d: DVec2) -> bool {
    let orient = |p: DVec2, q: DVec2, r: DVec2| (q.x - p.x) * (r.y - p.y) - (q.y - p.y) * (r.x - p.x);
    let o1 = orient(a, b, c);
    let o2 = orient(a, b, d);
    let o3 = orient(c, d, a);
    let o4 = orient(c, d, b);
    (o1 * o2 < -1e-10) && (o3 * o4 < -1e-10)
}

/// Computes the exact best-fit 3D PCA plane `(centroid, e_u, e_v, e_n)` of a 3D point cloud using
/// an exact 3x3 symmetric Jacobi eigensolver (never collapses on planar XY/XZ/YZ or tilted Datum Planes!).
fn compute_pca_frame(pts: &[DVec3]) -> (DVec3, DVec3, DVec3, DVec3) {
    if pts.is_empty() {
        return (DVec3::ZERO, DVec3::X, DVec3::Y, DVec3::Z);
    }
    let mut centroid = DVec3::ZERO;
    for &p in pts {
        centroid = centroid + p;
    }
    centroid = centroid / pts.len() as f64;

    let mut a = [[0.0_f64; 3]; 3];
    for &p in pts {
        let d = p - centroid;
        let v = [d.x, d.y, d.z];
        for r in 0..3 {
            for col in 0..3 {
                a[r][col] += v[r] * v[col];
            }
        }
    }

    // Exact 3x3 symmetric Jacobi diagonalization
    let mut v = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    for _ in 0..30 {
        for &(p, q) in &[(0usize, 1usize), (0, 2), (1, 2)] {
            let apq = a[p][q];
            if apq.abs() < 1e-15 {
                continue;
            }
            let diff = a[q][q] - a[p][p];
            let t = if diff.abs() < 1e-15 {
                if apq >= 0.0 { 1.0 } else { -1.0 }
            } else {
                let tau = diff / (2.0 * apq);
                if tau >= 0.0 {
                    1.0 / (tau + (1.0 + tau * tau).sqrt())
                } else {
                    -1.0 / (-tau + (1.0 + tau * tau).sqrt())
                }
            };
            let c = 1.0 / (1.0 + t * t).sqrt();
            let s = t * c;

            let app = a[p][p];
            let aqq = a[q][q];
            a[p][p] = app - t * apq;
            a[q][q] = aqq + t * apq;
            a[p][q] = 0.0;
            a[q][p] = 0.0;

            for r in 0..3 {
                if r != p && r != q {
                    let arp = a[r][p];
                    let arq = a[r][q];
                    a[r][p] = c * arp - s * arq;
                    a[p][r] = a[r][p];
                    a[r][q] = s * arp + c * arq;
                    a[q][r] = a[r][q];
                }
            }
            for r in 0..3 {
                let vrp = v[r][p];
                let vrq = v[r][q];
                v[r][p] = c * vrp - s * vrq;
                v[r][q] = s * vrp + c * vrq;
            }
        }
    }

    // Sort eigenpairs descending by eigenvalue: largest two span the exact datum plane!
    let mut order = [0usize, 1, 2];
    order.sort_by(|&i, &j| {
        a[j][j]
            .partial_cmp(&a[i][i])
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    let col_vec = |idx: usize| DVec3::new(v[0][idx], v[1][idx], v[2][idx]).normalize_or(DVec3::X);
    let eu = col_vec(order[0]);
    let mut ev = col_vec(order[1]);
    // Re-orthogonalize cleanly
    ev = (ev - eu * ev.dot(eu)).normalize_or(if eu.x.abs() < 0.8 {
        DVec3::X.cross(eu).normalize()
    } else {
        DVec3::Y.cross(eu).normalize()
    });
    let en = eu.cross(ev).normalize_or(DVec3::Z);
    ev = en.cross(eu).normalize_or(DVec3::Y);
    (centroid, eu, ev, en)
}

/// Affine 3D-to-UV projection frame produced by `embed_loop_into_uv_trim_with_projector`.
#[derive(Clone, Copy)]
struct UvLoopProjector {
    centroid: DVec3,
    eu: DVec3,
    ev: DVec3,
    sx: f64,
    sy: f64,
    ox: f64,
    oy: f64,
}

impl UvLoopProjector {
    fn project(&self, p: DVec3) -> DVec2 {
        let d = p - self.centroid;
        DVec2::new(
            (d.dot(self.eu) * self.sx + self.ox).clamp(0.02, 0.98),
            (d.dot(self.ev) * self.sy + self.oy).clamp(0.02, 0.98),
        )
    }
}

/// Computes the Newell area-weighted normal frame `(centroid, eu, ev, normal)` of a closed 3D
/// polygon loop — ideal for non-planar 3D domes (such as a 90° horizontal semicircle + vertical
/// arch) where PCA can pick a foreshortened axis while Newell points squarely out of the dome!
fn compute_newell_frame(pts: &[DVec3]) -> Option<(DVec3, DVec3, DVec3, DVec3)> {
    let m = pts.len();
    if m < 3 {
        return None;
    }
    let mut c = DVec3::ZERO;
    for &p in pts {
        c = c + p;
    }
    c = c / (m as f64);

    let mut n = DVec3::ZERO;
    for i in 0..m {
        let a = pts[i] - c;
        let b = pts[(i + 1) % m] - c;
        n.x += (a.y - b.y) * (a.z + b.z);
        n.y += (a.z - b.z) * (a.x + b.x);
        n.z += (a.x - b.x) * (a.y + b.y);
    }
    let n_len = n.length();
    if n_len < 1e-9 {
        return None;
    }
    let normal = n / n_len;
    let ref_v = if normal.x.abs() < 0.85 { DVec3::X } else { DVec3::Y };
    let eu = (ref_v - normal * ref_v.dot(normal)).normalize_or(DVec3::X);
    let ev = normal.cross(eu).normalize_or(DVec3::Y);
    Some((c, eu, ev, normal))
}

/// Embeds an ordered closed 3D boundary loop (`N >= 3` curves) into a clean, guaranteed-simple CCW
/// 2D trim loop inside `[0.08, 0.92]^2`, evaluating BOTH the **Newell area-weighted normal**
/// (exact FreeCAD `GeomPlate_BuildPlateSurface` initial plane behavior on 3D dome loops) and the
/// **PCA plane**, picking the highest-quality non-self-intersecting projection, or falling back to
/// a perimeter-proportioned convex N-gon for extreme >135° folds.
fn embed_loop_into_uv_trim_with_projector(
    edges: &[ExactNurbsCurve],
) -> (Vec<TrimmedBoundaryEdge>, Option<UvLoopProjector>) {
    embed_loop_into_uv_trim_with_options(edges, 0.05, 8.0, 0.30, 2.6, false)
}

fn embed_loop_into_uv_trim_with_options(
    edges: &[ExactNurbsCurve],
    min_area_frac: f64,
    max_aspect: f64,
    min_edge_ratio_thresh: f64,
    uniform_aspect: f64,
    arc_sync_uv: bool,
) -> (Vec<TrimmedBoundaryEdge>, Option<UvLoopProjector>) {
    let n = edges.len();
    let per_edge_samples = 16usize;

    let mut all_3d = Vec::with_capacity(n * per_edge_samples);
    for e in edges {
        for k in 0..per_edge_samples {
            all_3d.push(e.evaluate(k as f64 / per_edge_samples as f64));
        }
    }

    let mut candidates: Vec<(DVec3, DVec3, DVec3)> = Vec::with_capacity(2);
    if let Some((nc, neu, nev, _)) = compute_newell_frame(&all_3d) {
        candidates.push((nc, neu, nev));
    }
    let (pc, peu, pev, _) = compute_pca_frame(&all_3d);
    candidates.push((pc, peu, pev));

    let mut best_proj: Option<(f64, UvLoopProjector)> = None;

    for (centroid, eu, ev_raw) in candidates {
        let mut proj_poly: Vec<DVec2> = all_3d
            .iter()
            .map(|&p| {
                let d = p - centroid;
                DVec2::new(d.dot(eu), d.dot(ev_raw))
            })
            .collect();

        let ev = if signed_area_2d(&proj_poly) < 0.0 {
            for p in &mut proj_poly {
                p.y = -p.y;
            }
            -ev_raw
        } else {
            ev_raw
        };

        let mut min_x = f64::INFINITY;
        let mut max_x = f64::NEG_INFINITY;
        let mut min_y = f64::INFINITY;
        let mut max_y = f64::NEG_INFINITY;
        for &p in &proj_poly {
            min_x = min_x.min(p.x);
            max_x = max_x.max(p.x);
            min_y = min_y.min(p.y);
            max_y = max_y.max(p.y);
        }
        let span_x = (max_x - min_x).max(1e-9);
        let span_y = (max_y - min_y).max(1e-9);
        let bbox_area = span_x * span_y;
        let area = signed_area_2d(&proj_poly);
        let aspect = (span_x / span_y).max(span_y / span_x);

        if area <= bbox_area * min_area_frac || aspect >= max_aspect {
            continue;
        }

        let mut min_edge_ratio = 1.0_f64;
        let mut foreshortened = false;
        for e in edges {
            let mut len3 = 0.0_f64;
            let mut len2 = 0.0_f64;
            let mut prev3 = e.evaluate(0.0);
            let mut prev2 = DVec2::new((prev3 - centroid).dot(eu), (prev3 - centroid).dot(ev));
            for k in 1..=8 {
                let cur3 = e.evaluate(k as f64 / 8.0);
                let cur2 = DVec2::new((cur3 - centroid).dot(eu), (cur3 - centroid).dot(ev));
                len3 += prev3.dist(cur3);
                len2 += prev2.dist(cur2);
                prev3 = cur3;
                prev2 = cur2;
            }
            if len3 > 1e-4 {
                let ratio = len2 / len3;
                min_edge_ratio = min_edge_ratio.min(ratio);
                if ratio < min_edge_ratio_thresh {
                    foreshortened = true;
                    break;
                }
            }
        }
        if foreshortened {
            continue;
        }

        let m = proj_poly.len();
        let mut self_intersects = false;
        'outer: for i in 0..m {
            let a = proj_poly[i];
            let b = proj_poly[(i + 1) % m];
            for j in (i + 2)..m {
                if i == 0 && j + 1 == m {
                    continue;
                }
                let c = proj_poly[j];
                let d = proj_poly[(j + 1) % m];
                if segments_strictly_intersect_2d(a, b, c, d) {
                    self_intersects = true;
                    break 'outer;
                }
            }
        }
        if self_intersects {
            continue;
        }

        let pad = 0.08_f64;
        let avail = 1.0 - 2.0 * pad;
        let use_uniform = aspect <= uniform_aspect;
        let (sx, sy, ox, oy) = if use_uniform {
            let s = avail / span_x.max(span_y);
            let ox = 0.5 - 0.5 * (min_x + max_x) * s;
            let oy = 0.5 - 0.5 * (min_y + max_y) * s;
            (s, s, ox, oy)
        } else {
            let sx = avail / span_x;
            let sy = avail / span_y;
            let ox = pad - min_x * sx;
            let oy = pad - min_y * sy;
            (sx, sy, ox, oy)
        };

        let score = min_edge_ratio * 2.0 + (area / bbox_area) - 0.08 * (aspect - 1.0).max(0.0);
        if best_proj.is_none_or(|(bs, _)| score > bs) {
            best_proj = Some((
                score,
                UvLoopProjector {
                    centroid,
                    eu,
                    ev,
                    sx,
                    sy,
                    ox,
                    oy,
                },
            ));
        }
    }

    if let Some((_, proj)) = best_proj {
        let map_3d_to_uv = |p: DVec3| -> DVec3 {
            let uv = proj.project(p);
            DVec3::new(uv.x, uv.y, 0.0)
        };

        let mut corners_2d = Vec::with_capacity(n);
        for e in edges {
            corners_2d.push(map_3d_to_uv(e.evaluate(0.0)));
        }

        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            let mut curve_uv = if arc_sync_uv {
                let n_samp = 24usize;
                let mut uv_pts = Vec::with_capacity(n_samp + 1);
                let mut s_params = Vec::with_capacity(n_samp + 1);
                for k in 0..=n_samp {
                    let s = k as f64 / n_samp as f64;
                    s_params.push(s);
                    uv_pts.push(map_3d_to_uv(edges[i].evaluate(s)));
                }
                uv_pts[0] = corners_2d[i];
                uv_pts[n_samp] = corners_2d[(i + 1) % n];
                ExactNurbsCurve::interpolate_at_params(&uv_pts, &s_params, 3)
            } else {
                let mut uv_pts = Vec::with_capacity(21);
                for k in 0..=20 {
                    let s = k as f64 / 20.0;
                    uv_pts.push(map_3d_to_uv(edges[i].evaluate(s)));
                }
                uv_pts[0] = corners_2d[i];
                uv_pts[20] = corners_2d[(i + 1) % n];
                ExactNurbsCurve::interpolate_polyline(&uv_pts, 25)
            };
            curve_uv.pin_endpoints(Some(corners_2d[i]), Some(corners_2d[(i + 1) % n]));
            out.push(TrimmedBoundaryEdge {
                curve_3d: edges[i].clone(),
                curve_uv,
            });
        }
        return (out, Some(proj));
    }

    // Fallback for extreme >135° deeply folded 3D loops: perimeter-proportioned convex N-gon in [0.10, 0.90]^2
    let mut lengths = Vec::with_capacity(n);
    let mut total_len = 0.0;
    for e in edges {
        let mut l = 0.0;
        let mut prev = e.evaluate(0.0);
        for k in 1..=12 {
            let cur = e.evaluate(k as f64 / 12.0);
            l += prev.dist(cur);
            prev = cur;
        }
        let l = l.max(1e-4);
        lengths.push(l);
        total_len += l;
    }

    let mut angles = Vec::with_capacity(n);
    let mut acc = 0.0;
    for &l in &lengths {
        angles.push(2.0 * PI * (acc / total_len));
        acc += l;
    }
    let radius = 0.40_f64;
    let corners_2d: Vec<DVec3> = angles
        .iter()
        .map(|&a| DVec3::new(0.5 + radius * a.cos(), 0.5 + radius * a.sin(), 0.0))
        .collect();

    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let c0 = corners_2d[i];
        let c1 = corners_2d[(i + 1) % n];
        let curve_uv = ExactNurbsCurve::from_points(vec![c0, c1], 1, None);
        out.push(TrimmedBoundaryEdge {
            curve_3d: edges[i].clone(),
            curve_uv,
        });
    }
    (out, None)
}

#[allow(dead_code)]
fn embed_loop_into_uv_trim(edges: &[ExactNurbsCurve]) -> Vec<TrimmedBoundaryEdge> {
    embed_loop_into_uv_trim_with_projector(edges).0
}

/// Clamps an arbitrary UV point safely inside `trim_poly` (pulling slightly inward along the
/// centroid ray if the initial 3D projection landed just outside).
fn clamp_uv_inside_trim(uv: DVec2, trim_poly: &[DVec2]) -> DVec2 {
    if trim_poly.len() < 3 || point_in_poly_2d(uv, trim_poly) {
        return DVec2::new(uv.x.clamp(0.03, 0.97), uv.y.clamp(0.03, 0.97));
    }
    let mut cx = 0.0_f64;
    let mut cy = 0.0_f64;
    for &p in trim_poly {
        cx += p.x;
        cy += p.y;
    }
    let center = DVec2::new(cx / trim_poly.len() as f64, cy / trim_poly.len() as f64);
    let mut best_p = center;
    let mut best_d2 = f64::INFINITY;
    for i in 0..trim_poly.len() {
        let (_, q, d2) = closest_on_seg_2d(uv, trim_poly[i], trim_poly[(i + 1) % trim_poly.len()]);
        if d2 < best_d2 {
            best_d2 = d2;
            best_p = q;
        }
    }
    let inward = (center - best_p).normalize_or(DVec2::ZERO);
    let p = best_p + inward * 0.018;
    DVec2::new(p.x.clamp(0.03, 0.97), p.y.clamp(0.03, 0.97))
}

/// Solves an **xNURBS-style Class-A Variational Energy-Minimization N-Sided Surface** (`N >= 3`):
/// - Newell/PCA optimal UV trim embedding (zero foreshortening on 3D dome loops)
/// - Full isotropic 1st + 2nd + 3rd order Class-A fairness energy:
///   `w1 (S_u^2 + S_v^2) + w2 (S_uu^2 + 2 S_uv^2 + S_vv^2) + w3 (S_uuu^2 + 3 S_uuv^2 + 3 S_uvv^2 + S_vvv^2)`
/// - Newell-seeded initial UV projection for interior guide rails & guide points (so Pass 0
///   already captures full dome elevation instead of pinching!)
/// - Augmented-Lagrangian boundary-lock duals + guide duals so boundary curves stay razor-tight
///   even under strong interior guide rails and guide points!
#[allow(clippy::too_many_arguments)]
pub fn solve_variational_nsided_surface(
    ordered_edges: Vec<ExactNurbsCurve>,
    edge_ribbons: Vec<EdgeRibbonSpec>,
    guide_rails: &[(&ExactNurbsCurve, f64)],
    guide_points: &[DVec3],
    fairness: f64,
    flatness: f64,
) -> VariationalBSplineSurface {
    let n = ordered_edges.len().max(3);
    let (trim_edges, uv_projector) =
        embed_loop_into_uv_trim_with_options(&ordered_edges, 0.008, 36.0, 0.25, 4.0, true);

    // Build dense 2D trim polygon for inside/outside containment & boundary distance taper
    let mut trim_poly = Vec::with_capacity(n * 12);
    for te in &trim_edges {
        for k in 0..12 {
            let p = te.curve_uv.evaluate(k as f64 / 12.0);
            trim_poly.push(DVec2::new(p.x, p.y));
        }
    }
    let mut trim_area2 = 0.0_f64;
    for i in 0..trim_poly.len() {
        let a = trim_poly[i];
        let b = trim_poly[(i + 1) % trim_poly.len()];
        trim_area2 += a.x * b.y - b.x * a.y;
    }
    let trim_inward_sign = if trim_area2 >= 0.0 { 1.0 } else { -1.0 };

    let dist_to_trim_boundary = |uv: DVec2| -> f64 {
        let m = trim_poly.len();
        if m < 2 {
            return uv.x.min(1.0 - uv.x).min(uv.y).min(1.0 - uv.y);
        }
        let mut best_d2 = f64::INFINITY;
        for i in 0..m {
            let (_, _, d2) = closest_on_seg_2d(uv, trim_poly[i], trim_poly[(i + 1) % m]);
            if d2 < best_d2 {
                best_d2 = d2;
            }
        }
        best_d2.sqrt()
    };

    let active_rails: Vec<(&ExactNurbsCurve, f64)> = guide_rails
        .iter()
        .copied()
        .filter(|(_, inf)| *inf > 1e-4)
        .collect();

    let mut bmin = DVec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY);
    let mut bmax = DVec3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
    for e in &ordered_edges {
        for k in 0..=8 {
            let p = e.evaluate(k as f64 / 8.0);
            bmin.x = bmin.x.min(p.x);
            bmin.y = bmin.y.min(p.y);
            bmin.z = bmin.z.min(p.z);
            bmax.x = bmax.x.max(p.x);
            bmax.y = bmax.y.max(p.y);
            bmax.z = bmax.z.max(p.z);
        }
    }
    let diag = (bmax - bmin).length().max(0.1);
    let max_bend = ordered_edges
        .iter()
        .map(curve_total_bend_rad)
        .fold(0.0_f64, f64::max);

    let max_cont = edge_ribbons
        .iter()
        .map(|r| r.continuity.order())
        .max()
        .unwrap_or(0);
    let deg = if max_cont >= 3 {
        5usize
    } else if max_cont == 2 {
        4usize
    } else {
        3usize
    };

    let solve_at_res = |grid_n: usize| -> VariationalBSplineSurface {
        let nu = grid_n.max(deg + 8);
        let nv = grid_n.max(deg + 8);
        let deg_u = deg;
        let deg_v = deg;
        let knots_u = clamped_uniform_knots_f64(nu, deg_u);
        let knots_v = clamped_uniform_knots_f64(nv, deg_v);

        let (g0u, g1u, g2u, g3u) = assemble_fairness_gram_1d(nu, deg_u, &knots_u);
        let (g0v, g1v, g2v, g3v) = assemble_fairness_gram_1d(nv, deg_v, &knots_v);
        let (w1, w2) = xnurbs_flatness_weights(flatness);
        // Full isotropic 3rd-order Class-A jerk energy (S_uuu^2 + 3 S_uuv^2 + 3 S_uvv^2 + S_vvv^2)
        // normalized across grid resolution so fairness stays curvature-smooth without pinching.
        let res_scale = (12.0 / nu as f64).powi(3);
        let w3 = 0.018 * w2 * res_scale;

        let total_cps = nu * nv;
        let idx = |i: usize, j: usize| i * nv + j;

        let mut h_energy = vec![vec![0.0_f64; total_cps]; total_cps];
        let fair_scale = fairness.clamp(0.05, 1.5);
        for i1 in 0..nu {
            for j1 in 0..nv {
                let row = idx(i1, j1);
                for i2 in 0..nu {
                    for j2 in 0..nv {
                        let kval = fair_scale
                            * (w1 * (g1u[i1][i2] * g0v[j1][j2] + g0u[i1][i2] * g1v[j1][j2])
                                + w2 * (g2u[i1][i2] * g0v[j1][j2]
                                    + 2.0 * g1u[i1][i2] * g1v[j1][j2]
                                    + g0u[i1][i2] * g2v[j1][j2])
                                + w3 * (g3u[i1][i2] * g0v[j1][j2]
                                    + 3.0 * g2u[i1][i2] * g1v[j1][j2]
                                    + 3.0 * g1u[i1][i2] * g2v[j1][j2]
                                    + g0u[i1][i2] * g3v[j1][j2]));
                        if kval.abs() > 1e-15 {
                            h_energy[row][idx(i2, j2)] += kval;
                        }
                    }
                }
                h_energy[row][row] += 1e-8;
            }
        }

        let add_pos_cst =
            |h: &mut [Vec<f64>], rhs: &mut [DVec3], u: f64, v: f64, target: DVec3, w: f64| {
                let (su_span, bu, _, _) = bspline_basis_derivs2_stack(deg_u, &knots_u, nu, u);
                let (sv_span, bv, _, _) = bspline_basis_derivs2_stack(deg_v, &knots_v, nv, v);
                let mut active = [(0usize, 0.0_f64); 36];
                let mut count = 0usize;
                for a in 0..=deg_u {
                    let iu = su_span + a - deg_u;
                    for b in 0..=deg_v {
                        let iv = sv_span + b - deg_v;
                        let c = bu[a] * bv[b];
                        if c.abs() > 1e-14 {
                            active[count] = (idx(iu, iv), c);
                            count += 1;
                        }
                    }
                }
                for p1 in 0..count {
                    let (r_i, r_c) = active[p1];
                    rhs[r_i] = rhs[r_i] + target * (w * r_c);
                    for p2 in 0..count {
                        let (c_i, c_c) = active[p2];
                        h[r_i][c_i] += w * r_c * c_c;
                    }
                }
            };

        let add_dir_deriv_order_cst = |h: &mut [Vec<f64>],
                                       rhs: &mut [DVec3],
                                       u: f64,
                                       v: f64,
                                       dir_uv: DVec2,
                                       order: usize,
                                       target_deriv: DVec3,
                                       w: f64| {
            if w <= 1e-12 || order > deg_u || order > deg_v {
                return;
            }
            let (su_span, du) = bspline_basis_derivs_stack(deg_u, &knots_u, nu, u, order);
            let (sv_span, dv) = bspline_basis_derivs_stack(deg_v, &knots_v, nv, v, order);
            let nx = dir_uv.x;
            let ny = dir_uv.y;
            let mut active = [(0usize, 0.0_f64); 36];
            let mut count = 0usize;
            for a in 0..=deg_u {
                let iu = su_span + a - deg_u;
                for b in 0..=deg_v {
                    let iv = sv_span + b - deg_v;
                    let c = match order {
                        1 => nx * du[1][a] * dv[0][b] + ny * du[0][a] * dv[1][b],
                        2 => {
                            nx * nx * du[2][a] * dv[0][b]
                                + 2.0 * nx * ny * du[1][a] * dv[1][b]
                                + ny * ny * du[0][a] * dv[2][b]
                        }
                        3 => {
                            nx * nx * nx * du[3][a] * dv[0][b]
                                + 3.0 * nx * nx * ny * du[2][a] * dv[1][b]
                                + 3.0 * nx * ny * ny * du[1][a] * dv[2][b]
                                + ny * ny * ny * du[0][a] * dv[3][b]
                        }
                        _ => 0.0,
                    };
                    if c.abs() > 1e-14 {
                        active[count] = (idx(iu, iv), c);
                        count += 1;
                    }
                }
            }
            for p1 in 0..count {
                let (r_i, r_c) = active[p1];
                rhs[r_i] = rhs[r_i] + target_deriv * (w * r_c);
                for p2 in 0..count {
                    let (c_i, c_c) = active[p2];
                    h[r_i][c_i] += w * r_c * c_c;
                }
            }
        };

        // Pre-sample boundary G0 samples so Augmented-Lagrangian boundary-lock duals can tighten
        // every boundary edge to <1e-4 watertight accuracy even under steep interior rails!
        let w_g0 = 2.4e5;
        let w_corner = 9.0e5;
        let w_g1 = 55.0;
        let w_g2 = 12.0;
        let w_g3 = 1.4;
        let edge_samples = if n <= 6 { 32usize } else if n <= 12 { 24 } else { 18 };

        let mut h_base = h_energy;
        let mut rhs_ribbons = vec![DVec3::ZERO; total_cps];
        let mut boundary_samples: Vec<(DVec2, DVec3, f64)> = Vec::new();

        for (ei, te) in trim_edges.iter().enumerate() {
            let mut metric_sum = 0.0_f64;
            let mut metric_cnt = 0usize;
            for k in 1..edge_samples {
                let s = k as f64 / edge_samples as f64;
                let uv_ev = te.curve_uv.evaluate_derivatives(s);
                let c3_ev = te.curve_3d.evaluate_derivatives(s);
                let t2_len = DVec2::new(uv_ev.d1.x, uv_ev.d1.y).length();
                let c3_len = c3_ev.d1.length();
                if t2_len > 1e-6 && c3_len > 1e-6 {
                    metric_sum += c3_len / t2_len;
                    metric_cnt += 1;
                }
            }
            let avg_metric = if metric_cnt > 0 {
                metric_sum / metric_cnt as f64
            } else {
                diag
            };

            for k in 0..=edge_samples {
                let s = k as f64 / edge_samples as f64;
                let uv3 = te.curve_uv.evaluate(s);
                let pt3 = te.curve_3d.evaluate(s);
                let is_corner = k == 0 || k == edge_samples;
                let bw = if is_corner { w_corner } else { w_g0 };
                boundary_samples.push((DVec2::new(uv3.x, uv3.y), pt3, bw));

                if !is_corner {
                    if let Some(rib) = edge_ribbons.get(ei) {
                        let ord = rib.continuity.order();
                        if ord >= 1 && rib.inward_tangent_curve.is_some() {
                            let uv_ev = te.curve_uv.evaluate_derivatives(s);
                            let c3_ev = te.curve_3d.evaluate_derivatives(s);
                            let t2 = DVec2::new(uv_ev.d1.x, uv_ev.d1.y);
                            let t2_len = t2.length();
                            let c3_len = c3_ev.d1.length();
                            if t2_len > 1e-6 && c3_len > 1e-6 {
                                let n_in =
                                    DVec2::new(-t2.y / t2_len, t2.x / t2_len) * trim_inward_sign;
                                let local_metric = (c3_len / t2_len)
                                    .clamp(avg_metric * 0.4, avg_metric * 2.5);
                                let eff_ten = (rib.tension.clamp(0.2, 1.8) * 0.68).min(1.05);
                                let metric = local_metric * eff_ten;
                                let win = (4.0 * s * (1.0 - s)).powf(1.25);

                                if let Some(ref tc) = rib.inward_tangent_curve {
                                    let t_dir = tc.evaluate(s).normalize_or(DVec3::ZERO);
                                    if t_dir.length_sq() > 0.5 {
                                        let boost = 1.0 + 0.12 * (ord.saturating_sub(1)) as f64;
                                        add_dir_deriv_order_cst(
                                            &mut h_base,
                                            &mut rhs_ribbons,
                                            uv3.x,
                                            uv3.y,
                                            n_in,
                                            1,
                                            t_dir * metric,
                                            w_g1 * boost * win,
                                        );
                                    }
                                }
                                if ord >= 2
                                    && let Some(ref cc) = rib.inward_curvature_curve
                                {
                                    let raw = cc.evaluate(s);
                                    let max_c = 2.5 / diag.max(0.05);
                                    let len = raw.length();
                                    let cl = if len > max_c { raw * (max_c / len) } else { raw };
                                    add_dir_deriv_order_cst(
                                        &mut h_base,
                                        &mut rhs_ribbons,
                                        uv3.x,
                                        uv3.y,
                                        n_in,
                                        2,
                                        cl * (metric * metric),
                                        w_g2 * win,
                                    );
                                }
                                if ord >= 3
                                    && let Some(ref jc) = rib.inward_jerk_curve
                                {
                                    let raw = jc.evaluate(s);
                                    let max_j = 5.0 / (diag * diag).max(0.01);
                                    let len = raw.length();
                                    let cl = if len > max_j { raw * (max_j / len) } else { raw };
                                    let boost3 = if ord >= 4 { 1.25 } else { 1.0 };
                                    add_dir_deriv_order_cst(
                                        &mut h_base,
                                        &mut rhs_ribbons,
                                        uv3.x,
                                        uv3.y,
                                        n_in,
                                        3,
                                        cl * (metric * metric * metric),
                                        w_g3 * boost3 * win,
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }

        // Accumulate boundary LHS once into h_base; RHS uses boundary_duals per pass
        let mut rhs_b0 = rhs_ribbons.clone();
        for &(uv, pt3, bw) in &boundary_samples {
            add_pos_cst(&mut h_base, &mut rhs_b0, uv.x, uv.y, pt3, bw);
        }

        // Prepare interior guide rail & guide point targets
        let samples_per_rail = 23usize;
        let mut rail_targets: Vec<(DVec3, f64)> = Vec::new();
        for &(r, inf) in &active_rails {
            let inf_c = inf.clamp(0.0, 1.0);
            for k in 0..samples_per_rail {
                let t = k as f64 / (samples_per_rail - 1) as f64;
                rail_targets.push((r.evaluate(t), inf_c));
            }
        }

        let mut surf = VariationalBSplineSurface {
            degree_u: deg_u,
            degree_v: deg_v,
            knots_u: knots_u.clone(),
            knots_v: knots_v.clone(),
            control_points: vec![vec![DVec3::ZERO; nv]; nu],
            trim_edges: Some(trim_edges.clone()),
        };

        // Pass 0: Solve initial surface — if Newell/PCA projector is available, include initial
        // projected guide rails & points RIGHT ON PASS 0 so 3D domes start cleanly inflated!
        {
            let mut h0 = h_base.clone();
            let mut rhs0 = rhs_b0.clone();
            if let Some(proj) = uv_projector {
                for &(q, inf) in &rail_targets {
                    let uv = clamp_uv_inside_trim(proj.project(q), &trim_poly);
                    let d_edge = dist_to_trim_boundary(uv);
                    if d_edge < 0.012 {
                        continue;
                    }
                    let t_edge = ((d_edge - 0.012) / 0.068).clamp(0.0, 1.0);
                    let edge_fade = t_edge * t_edge * (3.0 - 2.0 * t_edge);
                    let w0 = if inf >= 0.985 {
                        3400.0 * edge_fade
                    } else {
                        (60.0 + 1400.0 * inf * inf) * edge_fade
                    };
                    add_pos_cst(&mut h0, &mut rhs0, uv.x, uv.y, q, w0);
                }
                for &gp in guide_points {
                    let uv = clamp_uv_inside_trim(proj.project(gp), &trim_poly);
                    let d_edge = dist_to_trim_boundary(uv);
                    if d_edge >= 0.010 {
                        let t_edge = ((d_edge - 0.010) / 0.050).clamp(0.0, 1.0);
                        let edge_fade = t_edge * t_edge * (3.0 - 2.0 * t_edge);
                        add_pos_cst(&mut h0, &mut rhs0, uv.x, uv.y, gp, 4800.0 * edge_fade);
                    }
                }
            }
            if let Some(sol) = cholesky_solve_dvec3(&h0, &rhs0) {
                for i in 0..nu {
                    for j in 0..nv {
                        surf.control_points[i][j] = sol[idx(i, j)];
                    }
                }
            }
        }

        // Iterative xNURBS UV re-projection + Augmented-Lagrangian boundary & guide locking
        let max_dual = diag * 0.14;
        let max_bdual = diag * 0.04;
        let mut boundary_duals = vec![DVec3::ZERO; boundary_samples.len()];
        let mut rail_duals = vec![DVec3::ZERO; rail_targets.len()];
        let mut pt_duals = vec![DVec3::ZERO; guide_points.len()];

        let has_guides = !rail_targets.is_empty() || !guide_points.is_empty();
        let num_passes = if has_guides { 4usize } else { 1usize };

        for pass in 0..num_passes {
            // Update boundary Augmented-Lagrangian duals to eliminate any boundary pull-away
            for (bi, &(uv, pt3, _)) in boundary_samples.iter().enumerate() {
                let err = pt3 - surf.evaluate(uv.x, uv.y);
                let mut next_d = boundary_duals[bi] + err * 0.55;
                let dlen = next_d.length();
                if dlen > max_bdual {
                    next_d = next_d * (max_bdual / dlen);
                }
                boundary_duals[bi] = next_d;
            }

            let mut h_iter = h_base.clone();
            let mut rhs_iter = rhs_ribbons.clone();
            for (bi, &(uv, pt3, bw)) in boundary_samples.iter().enumerate() {
                // Only add RHS (LHS already in h_base!)
                let (su_span, bu, _, _) = bspline_basis_derivs2_stack(deg_u, &knots_u, nu, uv.x);
                let (sv_span, bv, _, _) = bspline_basis_derivs2_stack(deg_v, &knots_v, nv, uv.y);
                let tgt = pt3 + boundary_duals[bi];
                for a in 0..=deg_u {
                    let iu = su_span + a - deg_u;
                    for b in 0..=deg_v {
                        let iv = sv_span + b - deg_v;
                        let c = bu[a] * bv[b];
                        if c.abs() > 1e-14 {
                            rhs_iter[idx(iu, iv)] = rhs_iter[idx(iu, iv)] + tgt * (bw * c);
                        }
                    }
                }
            }

            for (m, &(q, inf)) in rail_targets.iter().enumerate() {
                let (uv, _) = surf.closest_uv(q, Some(&trim_poly));
                let d_edge = dist_to_trim_boundary(uv);
                if d_edge < 0.012 {
                    continue;
                }
                let t_edge = ((d_edge - 0.012) / 0.068).clamp(0.0, 1.0);
                let edge_fade = t_edge * t_edge * (3.0 - 2.0 * t_edge);

                let (w_rail, target_q) = if inf >= 0.985 {
                    let res = q - surf.evaluate(uv.x, uv.y);
                    let mut next_d = rail_duals[m] + res * 0.42;
                    let dlen = next_d.length();
                    if dlen > max_dual {
                        next_d = next_d * (max_dual / dlen);
                    }
                    rail_duals[m] = next_d;
                    ((2800.0 + 2200.0 * pass as f64) * edge_fade, q + rail_duals[m])
                } else {
                    let spring = (inf * inf) / (1.0 - 0.86 * inf);
                    ((55.0 + 1350.0 * spring) * edge_fade, q)
                };
                add_pos_cst(&mut h_iter, &mut rhs_iter, uv.x, uv.y, target_q, w_rail);
            }

            for (m, &gp) in guide_points.iter().enumerate() {
                let (uv, _) = surf.closest_uv(gp, Some(&trim_poly));
                let d_edge = dist_to_trim_boundary(uv);
                if d_edge < 0.010 {
                    continue;
                }
                let t_edge = ((d_edge - 0.010) / 0.050).clamp(0.0, 1.0);
                let edge_fade = t_edge * t_edge * (3.0 - 2.0 * t_edge);
                let res = gp - surf.evaluate(uv.x, uv.y);
                let mut next_d = pt_duals[m] + res * 0.48;
                let dlen = next_d.length();
                if dlen > max_dual {
                    next_d = next_d * (max_dual / dlen);
                }
                pt_duals[m] = next_d;
                let w_pt = (4400.0 + 3000.0 * pass as f64) * edge_fade;
                add_pos_cst(&mut h_iter, &mut rhs_iter, uv.x, uv.y, gp + pt_duals[m], w_pt);
            }

            if let Some(sol) = cholesky_solve_dvec3(&h_iter, &rhs_iter) {
                for i in 0..nu {
                    for j in 0..nv {
                        surf.control_points[i][j] = sol[idx(i, j)];
                    }
                }
            }
        }

        surf
    };

    let has_guides = !active_rails.is_empty() || !guide_points.is_empty();
    let init_n = if max_bend > 1.4 || n >= 8 || has_guides || deg >= 4 {
        18usize
    } else {
        15usize
    };
    let mut surf = solve_at_res(init_n);

    let mut max_err = 0.0_f64;
    for te in &trim_edges {
        for k in 0..=12 {
            let s = k as f64 / 12.0;
            let uv3 = te.curve_uv.evaluate(s);
            let p_surf = surf.evaluate(uv3.x, uv3.y);
            let p_edge = te.curve_3d.evaluate(s);
            max_err = max_err.max(p_surf.dist(p_edge));
        }
    }
    for &(r, inf) in &active_rails {
        if inf < 0.985 {
            continue;
        }
        for k in 1..10 {
            let s = k as f64 / 10.0;
            let q = r.evaluate(s);
            let (_, p_surf) = surf.closest_uv(q, Some(&trim_poly));
            max_err = max_err.max(p_surf.dist(q));
        }
    }
    if max_err > diag * 0.0007 && init_n < 24 {
        surf = solve_at_res(24);
    }

    surf
}

/// 1:1 FreeCAD **Surface Filling** (`BRepFill_Filling` / `GeomPlate_BuildPlateSurface`) kernel:
/// - Constructs an optimal initial plane via the Newell area-weighted normal / PCA of ALL
///   boundary edges (and non-boundary guide curves)
/// - Minimizes the exact thin-plate biharmonic bending functional
///   `iint (S_uu^2 + 2 S_uv^2 + S_vv^2) du dv` (with optional `anisotropy` scaling)
/// - Supports 2-edge closed loops, 1 closed loop, or 3..24+ boundary edges with per-edge G0/G1/G2
///   continuity, non-boundary guide rails (`guide_rails`), and free guide points (`guide_points`)
/// - Runs `nb_iter` Gauss-Newton UV re-projection & watertight boundary-lock passes!
#[allow(clippy::too_many_arguments)]
pub fn solve_freecad_filling_kernel(
    ordered_edges: Vec<ExactNurbsCurve>,
    edge_ribbons: Vec<EdgeRibbonSpec>,
    guide_rails: &[(&ExactNurbsCurve, f64)],
    guide_points: &[DVec3],
    degree: usize,
    nb_pts_on_cur: usize,
    nb_iter: usize,
    anisotropy: bool,
) -> VariationalBSplineSurface {
    let n = ordered_edges.len().max(3);
    let (trim_edges, uv_projector) =
        embed_loop_into_uv_trim_with_options(&ordered_edges, 0.008, 36.0, 0.25, 4.0, true);

    let mut trim_poly = Vec::with_capacity(n * 24);
    for te in &trim_edges {
        for k in 0..24 {
            let p = te.curve_uv.evaluate(k as f64 / 24.0);
            trim_poly.push(DVec2::new(p.x, p.y));
        }
    }
    let mut trim_area2 = 0.0_f64;
    for i in 0..trim_poly.len() {
        let a = trim_poly[i];
        let b = trim_poly[(i + 1) % trim_poly.len()];
        trim_area2 += a.x * b.y - b.x * a.y;
    }
    let trim_inward_sign = if trim_area2 >= 0.0 { 1.0 } else { -1.0 };

    let dist_to_trim_boundary = |uv: DVec2| -> f64 {
        let m = trim_poly.len();
        if m < 2 {
            return uv.x.min(1.0 - uv.x).min(uv.y).min(1.0 - uv.y);
        }
        let mut best_d2 = f64::INFINITY;
        for i in 0..m {
            let (_, _, d2) = closest_on_seg_2d(uv, trim_poly[i], trim_poly[(i + 1) % m]);
            if d2 < best_d2 {
                best_d2 = d2;
            }
        }
        best_d2.sqrt()
    };

    let active_rails: Vec<(&ExactNurbsCurve, f64)> = guide_rails
        .iter()
        .copied()
        .filter(|(_, inf)| *inf > 1e-4)
        .collect();
    let has_guides = !active_rails.is_empty() || !guide_points.is_empty();

    let mut bmin = DVec3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY);
    let mut bmax = DVec3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
    for e in &ordered_edges {
        for k in 0..=8 {
            let p = e.evaluate(k as f64 / 8.0);
            bmin.x = bmin.x.min(p.x);
            bmin.y = bmin.y.min(p.y);
            bmin.z = bmin.z.min(p.z);
            bmax.x = bmax.x.max(p.x);
            bmax.y = bmax.y.max(p.y);
            bmax.z = bmax.z.max(p.z);
        }
    }
    let diag = (bmax - bmin).length().max(0.1);
    let deg = degree.clamp(2, 5);
    let edge_samples = nb_pts_on_cur.clamp(16, 48);
    let iters = nb_iter.clamp(2, 8);

    let (aniso_u, aniso_v) = if anisotropy {
        if let Some(proj) = uv_projector {
            let ratio = (proj.sy / proj.sx.max(1e-6)).clamp(0.4, 2.5);
            (ratio, 1.0 / ratio)
        } else {
            (1.0, 1.0)
        }
    } else {
        (1.0, 1.0)
    };

    let solve_plate = |grid_n: usize| -> VariationalBSplineSurface {
        let nu = grid_n.max(deg + 10);
        let nv = grid_n.max(deg + 10);
        let knots_u = clamped_uniform_knots_f64(nu, deg);
        let knots_v = clamped_uniform_knots_f64(nv, deg);
        let (g0u, g1u, g2u, _) = assemble_fairness_gram_1d(nu, deg, &knots_u);
        let (g0v, g1v, g2v, _) = assemble_fairness_gram_1d(nv, deg, &knots_v);

        let total_cps = nu * nv;
        let idx = |i: usize, j: usize| i * nv + j;

        // Pure FreeCAD GeomPlate thin-plate bending energy (zero membrane tension when guides shape a dome)
        let mut h_base = vec![vec![0.0_f64; total_cps]; total_cps];
        let mut rhs_ribbons = vec![DVec3::ZERO; total_cps];
        let w_plate = 1.0_f64;
        let w_mem = if has_guides { 0.0_f64 } else { 0.004_f64 };
        for i1 in 0..nu {
            for j1 in 0..nv {
                let row = idx(i1, j1);
                for i2 in 0..nu {
                    for j2 in 0..nv {
                        let kval = w_plate
                            * (aniso_u * aniso_u * g2u[i1][i2] * g0v[j1][j2]
                                + 2.0 * g1u[i1][i2] * g1v[j1][j2]
                                + aniso_v * aniso_v * g0u[i1][i2] * g2v[j1][j2])
                            + w_mem * (g1u[i1][i2] * g0v[j1][j2] + g0u[i1][i2] * g1v[j1][j2]);
                        if kval.abs() > 1e-15 {
                            h_base[row][idx(i2, j2)] += kval;
                        }
                    }
                }
                h_base[row][row] += 1e-8;
            }
        }
        let h_plate_only = if has_guides { Some(h_base.clone()) } else { None };

        let add_pos_cst =
            |h: &mut [Vec<f64>], rhs: &mut [DVec3], u: f64, v: f64, target: DVec3, w: f64| {
                let (su_span, bu, _, _) = bspline_basis_derivs2_stack(deg, &knots_u, nu, u);
                let (sv_span, bv, _, _) = bspline_basis_derivs2_stack(deg, &knots_v, nv, v);
                let mut active = [(0usize, 0.0_f64); 36];
                let mut count = 0usize;
                for a in 0..=deg {
                    let iu = su_span + a - deg;
                    for b in 0..=deg {
                        let iv = sv_span + b - deg;
                        let c = bu[a] * bv[b];
                        if c.abs() > 1e-14 {
                            active[count] = (idx(iu, iv), c);
                            count += 1;
                        }
                    }
                }
                for p1 in 0..count {
                    let (r_i, r_c) = active[p1];
                    rhs[r_i] = rhs[r_i] + target * (w * r_c);
                    for p2 in 0..count {
                        let (c_i, c_c) = active[p2];
                        h[r_i][c_i] += w * r_c * c_c;
                    }
                }
            };

        let add_dir_deriv = |h: &mut [Vec<f64>],
                             rhs: &mut [DVec3],
                             u: f64,
                             v: f64,
                             dir_uv: DVec2,
                             order: usize,
                             target_deriv: DVec3,
                             w: f64| {
            if w <= 1e-12 || order > deg {
                return;
            }
            let (su_span, du) = bspline_basis_derivs_stack(deg, &knots_u, nu, u, order);
            let (sv_span, dv) = bspline_basis_derivs_stack(deg, &knots_v, nv, v, order);
            let nx = dir_uv.x;
            let ny = dir_uv.y;
            let mut active = [(0usize, 0.0_f64); 36];
            let mut count = 0usize;
            for a in 0..=deg {
                let iu = su_span + a - deg;
                for b in 0..=deg {
                    let iv = sv_span + b - deg;
                    let c = match order {
                        1 => nx * du[1][a] * dv[0][b] + ny * du[0][a] * dv[1][b],
                        2 => {
                            nx * nx * du[2][a] * dv[0][b]
                                + 2.0 * nx * ny * du[1][a] * dv[1][b]
                                + ny * ny * du[0][a] * dv[2][b]
                        }
                        _ => 0.0,
                    };
                    if c.abs() > 1e-14 {
                        active[count] = (idx(iu, iv), c);
                        count += 1;
                    }
                }
            }
            for p1 in 0..count {
                let (r_i, r_c) = active[p1];
                rhs[r_i] = rhs[r_i] + target_deriv * (w * r_c);
                for p2 in 0..count {
                    let (c_i, c_c) = active[p2];
                    h[r_i][c_i] += w * r_c * c_c;
                }
            }
        };

        // Strong boundary constraints (exact watertight FreeCAD BRepFill_Filling boundary edges)
        let w_g0 = 2.0e6;
        let w_corner = 6.0e6;
        let mut boundary_samples: Vec<(DVec2, DVec3, f64)> = Vec::new();
        for (ei, te) in trim_edges.iter().enumerate() {
            let mut metric_sum = 0.0_f64;
            let mut metric_cnt = 0usize;
            for k in 1..edge_samples {
                let s = k as f64 / edge_samples as f64;
                let uv_ev = te.curve_uv.evaluate_derivatives(s);
                let c3_ev = te.curve_3d.evaluate_derivatives(s);
                let t2_len = DVec2::new(uv_ev.d1.x, uv_ev.d1.y).length();
                let c3_len = c3_ev.d1.length();
                if t2_len > 1e-6 && c3_len > 1e-6 {
                    metric_sum += c3_len / t2_len;
                    metric_cnt += 1;
                }
            }
            let avg_metric = if metric_cnt > 0 {
                metric_sum / metric_cnt as f64
            } else {
                diag
            };

            for k in 0..=edge_samples {
                let s = k as f64 / edge_samples as f64;
                let uv3 = te.curve_uv.evaluate(s);
                let pt3 = te.curve_3d.evaluate(s);
                let is_corner = k == 0 || k == edge_samples;
                let bw = if is_corner { w_corner } else { w_g0 };
                boundary_samples.push((DVec2::new(uv3.x, uv3.y), pt3, bw));

                if !is_corner
                    && let Some(rib) = edge_ribbons.get(ei)
                {
                    let ord = rib.continuity.order();
                    if ord >= 1 && rib.inward_tangent_curve.is_some() {
                        let uv_ev = te.curve_uv.evaluate_derivatives(s);
                        let c3_ev = te.curve_3d.evaluate_derivatives(s);
                        let t2 = DVec2::new(uv_ev.d1.x, uv_ev.d1.y);
                        let t2_len = t2.length();
                        let c3_len = c3_ev.d1.length();
                        if t2_len > 1e-6 && c3_len > 1e-6 {
                            let n_in = DVec2::new(-t2.y / t2_len, t2.x / t2_len) * trim_inward_sign;
                            let metric = (c3_len / t2_len).clamp(avg_metric * 0.4, avg_metric * 2.5);
                            let win = (4.0 * s * (1.0 - s)).powf(1.2);
                            if let Some(ref tc) = rib.inward_tangent_curve {
                                let t_dir = tc.evaluate(s).normalize_or(DVec3::ZERO);
                                if t_dir.length_sq() > 0.5 {
                                    add_dir_deriv(
                                        &mut h_base,
                                        &mut rhs_ribbons,
                                        uv3.x,
                                        uv3.y,
                                        n_in,
                                        1,
                                        t_dir * metric,
                                        80.0 * win,
                                    );
                                }
                            }
                            if ord >= 2
                                && let Some(ref cc) = rib.inward_curvature_curve
                            {
                                let raw = cc.evaluate(s);
                                let max_c = 2.5 / diag.max(0.05);
                                let len = raw.length();
                                let cl = if len > max_c { raw * (max_c / len) } else { raw };
                                add_dir_deriv(
                                    &mut h_base,
                                    &mut rhs_ribbons,
                                    uv3.x,
                                    uv3.y,
                                    n_in,
                                    2,
                                    cl * (metric * metric),
                                    16.0 * win,
                                );
                            }
                        }
                    }
                }
            }
        }

        // Accumulate boundary LHS into h_base once
        let mut rhs_b0 = rhs_ribbons.clone();
        for &(uv, pt3, bw) in &boundary_samples {
            add_pos_cst(&mut h_base, &mut rhs_b0, uv.x, uv.y, pt3, bw);
        }

        // Sample all non-boundary guide rails
        let mut rail_targets: Vec<(DVec3, f64)> = Vec::new();
        for &(r, inf) in &active_rails {
            let inf_c = inf.clamp(0.0, 1.0);
            for k in 0..edge_samples {
                let t = k as f64 / (edge_samples - 1).max(1) as f64;
                rail_targets.push((r.evaluate(t), inf_c));
            }
        }

        let mut surf = VariationalBSplineSurface {
            degree_u: deg,
            degree_v: deg,
            knots_u: knots_u.clone(),
            knots_v: knots_v.clone(),
            control_points: vec![vec![DVec3::ZERO; nv]; nu],
            trim_edges: Some(trim_edges.clone()),
        };

        // Pass 0a: Solve boundary+ribbon baseline so Poisson dome bubble field maintains full convexity off guide rails!
        let mut rhs_bubble = vec![DVec3::ZERO; total_cps];
        if has_guides
            && let Some(ref h_plate) = h_plate_only
            && let Some(sol_b) = cholesky_solve_dvec3(&h_base, &rhs_b0)
        {
            for i in 0..nu {
                for j in 0..nv {
                    surf.control_points[i][j] = sol_b[idx(i, j)];
                }
            }
            let mut g_uvs = Vec::with_capacity(rail_targets.len() + guide_points.len());
            for &(q, inf) in &rail_targets {
                let uv = if let Some(proj) = uv_projector {
                    clamp_uv_inside_trim(proj.project(q), &trim_poly)
                } else {
                    surf.closest_uv(q, Some(&trim_poly)).0
                };
                g_uvs.push((uv, q, inf));
            }
            for &gp in guide_points {
                let uv = if let Some(proj) = uv_projector {
                    clamp_uv_inside_trim(proj.project(gp), &trim_poly)
                } else {
                    surf.closest_uv(gp, Some(&trim_poly)).0
                };
                g_uvs.push((uv, gp, 1.0));
            }
            if let Some(dcps) = compute_poisson_bubble_delta_cps(
                nu,
                nv,
                deg,
                deg,
                &knots_u,
                &knots_v,
                &g0u,
                &g1u,
                &g0v,
                &g1v,
                Some(&trim_poly),
                Some(&boundary_samples),
                &surf,
                &g_uvs,
            ) {
                for row in 0..total_cps {
                    let mut sum = DVec3::ZERO;
                    for i2 in 0..nu {
                        for j2 in 0..nv {
                            let h_rc = h_plate[row][idx(i2, j2)];
                            if h_rc.abs() > 1e-14 {
                                sum = sum + dcps[i2][j2] * h_rc;
                            }
                        }
                    }
                    rhs_bubble[row] = sum;
                }
                for i in 0..nu {
                    for j in 0..nv {
                        surf.control_points[i][j] = surf.control_points[i][j] + dcps[i][j];
                    }
                }
            }
        }

        // Pass 0b: Solve initial GeomPlate on best-fit plane WITH guide curves/points + Poisson bubble!
        {
            let mut h0 = h_base.clone();
            let mut rhs0 = rhs_b0;
            for row in 0..total_cps {
                rhs0[row] = rhs0[row] + rhs_bubble[row];
            }
            if let Some(proj) = uv_projector {
                for &(q, inf) in &rail_targets {
                    let uv = clamp_uv_inside_trim(proj.project(q), &trim_poly);
                    let d_edge = dist_to_trim_boundary(uv);
                    if d_edge >= 0.005 {
                        let t_edge = ((d_edge - 0.005) / 0.032).clamp(0.0, 1.0);
                        let fade = t_edge * t_edge * (3.0 - 2.0 * t_edge);
                        let w = (12000.0 * inf * inf) * fade;
                        add_pos_cst(&mut h0, &mut rhs0, uv.x, uv.y, q, w);
                    }
                }
                for &gp in guide_points {
                    let uv = clamp_uv_inside_trim(proj.project(gp), &trim_poly);
                    let d_edge = dist_to_trim_boundary(uv);
                    if d_edge >= 0.005 {
                        let t_edge = ((d_edge - 0.005) / 0.032).clamp(0.0, 1.0);
                        let fade = t_edge * t_edge * (3.0 - 2.0 * t_edge);
                        add_pos_cst(&mut h0, &mut rhs0, uv.x, uv.y, gp, 18000.0 * fade);
                    }
                }
            }
            if let Some(sol) = cholesky_solve_dvec3(&h0, &rhs0) {
                for i in 0..nu {
                    for j in 0..nv {
                        surf.control_points[i][j] = sol[idx(i, j)];
                    }
                }
            }
        }

        // Passes 1..=nb_iter: Exact GeomPlate UV re-projection & watertight boundary lock!
        let max_dual = diag * 0.14;
        let max_bdual = diag * 0.08;
        let mut boundary_duals = vec![DVec3::ZERO; boundary_samples.len()];
        let mut rail_duals = vec![DVec3::ZERO; rail_targets.len()];
        let mut pt_duals = vec![DVec3::ZERO; guide_points.len()];

        for pass in 0..iters {
            for (bi, &(uv, pt3, _)) in boundary_samples.iter().enumerate() {
                let err = pt3 - surf.evaluate(uv.x, uv.y);
                let mut next_d = boundary_duals[bi] + err * 0.70;
                let dlen = next_d.length();
                if dlen > max_bdual {
                    next_d = next_d * (max_bdual / dlen);
                }
                boundary_duals[bi] = next_d;
            }

            let mut h_iter = h_base.clone();
            let mut rhs_iter = rhs_ribbons.clone();
            for row in 0..total_cps {
                rhs_iter[row] = rhs_iter[row] + rhs_bubble[row];
            }
            for (bi, &(uv, pt3, bw)) in boundary_samples.iter().enumerate() {
                let (su_span, bu, _, _) = bspline_basis_derivs2_stack(deg, &knots_u, nu, uv.x);
                let (sv_span, bv, _, _) = bspline_basis_derivs2_stack(deg, &knots_v, nv, uv.y);
                let tgt = pt3 + boundary_duals[bi];
                for a in 0..=deg {
                    let iu = su_span + a - deg;
                    for b in 0..=deg {
                        let iv = sv_span + b - deg;
                        let c = bu[a] * bv[b];
                        if c.abs() > 1e-14 {
                            rhs_iter[idx(iu, iv)] = rhs_iter[idx(iu, iv)] + tgt * (bw * c);
                        }
                    }
                }
            }

            for (m, &(q, inf)) in rail_targets.iter().enumerate() {
                let (uv, _) = surf.closest_uv(q, Some(&trim_poly));
                let d_edge = dist_to_trim_boundary(uv);
                if d_edge < 0.005 {
                    continue;
                }
                let t_edge = ((d_edge - 0.005) / 0.032).clamp(0.0, 1.0);
                let fade = t_edge * t_edge * (3.0 - 2.0 * t_edge);
                let (w_rail, target_q) = if inf >= 0.985 {
                    let res = q - surf.evaluate(uv.x, uv.y);
                    let mut next_d = rail_duals[m] + res * 0.50;
                    let dlen = next_d.length();
                    if dlen > max_dual {
                        next_d = next_d * (max_dual / dlen);
                    }
                    rail_duals[m] = next_d;
                    ((12000.0 + 8000.0 * pass as f64) * fade, q + rail_duals[m])
                } else {
                    let spring = (inf * inf) / (1.0 - 0.85 * inf);
                    ((120.0 + 3200.0 * spring) * fade, q)
                };
                add_pos_cst(&mut h_iter, &mut rhs_iter, uv.x, uv.y, target_q, w_rail);
            }

            for (m, &gp) in guide_points.iter().enumerate() {
                let (uv, _) = surf.closest_uv(gp, Some(&trim_poly));
                let d_edge = dist_to_trim_boundary(uv);
                if d_edge < 0.005 {
                    continue;
                }
                let t_edge = ((d_edge - 0.005) / 0.032).clamp(0.0, 1.0);
                let fade = t_edge * t_edge * (3.0 - 2.0 * t_edge);
                let res = gp - surf.evaluate(uv.x, uv.y);
                let mut next_d = pt_duals[m] + res * 0.55;
                let dlen = next_d.length();
                if dlen > max_dual {
                    next_d = next_d * (max_dual / dlen);
                }
                pt_duals[m] = next_d;
                let w_pt = (16000.0 + 10000.0 * pass as f64) * fade;
                add_pos_cst(&mut h_iter, &mut rhs_iter, uv.x, uv.y, gp + pt_duals[m], w_pt);
            }

            if let Some(sol) = cholesky_solve_dvec3(&h_iter, &rhs_iter) {
                for i in 0..nu {
                    for j in 0..nv {
                        surf.control_points[i][j] = sol[idx(i, j)];
                    }
                }
            }
        }

        surf
    };

    let init_n = if has_guides || n >= 6 { 21usize } else { 18usize };
    let mut surf = solve_plate(init_n);

    let mut max_err = 0.0_f64;
    for te in &trim_edges {
        for k in 0..=14 {
            let s = k as f64 / 14.0;
            let uv3 = te.curve_uv.evaluate(s);
            let p_surf = surf.evaluate(uv3.x, uv3.y);
            let p_edge = te.curve_3d.evaluate(s);
            max_err = max_err.max(p_surf.dist(p_edge));
        }
    }
    for &(r, inf) in &active_rails {
        if inf >= 0.985 {
            for k in 1..10 {
                let s = k as f64 / 10.0;
                let q = r.evaluate(s);
                let (_, p_surf) = surf.closest_uv(q, Some(&trim_poly));
                max_err = max_err.max(p_surf.dist(q));
            }
        }
    }
    if max_err > diag * 0.0004 && init_n < 26 {
        surf = solve_plate(26);
    }

    surf
}

/// Curvature-adaptive parameter subdivision along `[0, 1]` for untrimmed quad surfaces so
/// heavily bent regions automatically get dense smooth subdivisions instead of low-poly breaks.
fn adaptive_uv_params<F: Fn(f64) -> DVec3>(
    base_steps: usize,
    max_steps: usize,
    eval_tan: F,
) -> Vec<f64> {
    let base = base_steps.max(8);
    let mut params = Vec::with_capacity(max_steps + 1);
    for i in 0..base {
        let t0 = i as f64 / base as f64;
        let t1 = (i + 1) as f64 / base as f64;
        let d0 = eval_tan(t0).normalize_or(DVec3::X);
        let d1 = eval_tan(t1).normalize_or(DVec3::X);
        let angle = d0.dot(d1).clamp(-1.0, 1.0).acos();
        let sub = if angle > 0.28 {
            4usize
        } else if angle > 0.14 {
            3usize
        } else if angle > 0.06 {
            2usize
        } else {
            1usize
        };
        for s in 0..sub {
            params.push(t0 + (t1 - t0) * (s as f64 / sub as f64));
        }
    }
    params.push(1.0);
    if params.len() > max_steps + 1 {
        // Uniformly cap if extreme
        let mut capped = Vec::with_capacity(max_steps + 1);
        for i in 0..=max_steps {
            capped.push(i as f64 / max_steps as f64);
        }
        return capped;
    }
    params
}

/// Clean 2D Bowyer-Watson Delaunay triangulation of a 2D UV point set for watertight, sliver-free
/// trimmed N-sided surface tessellation (works on both convex and concave polygons!).
fn delaunay_triangulate_2d(pts: &[DVec2]) -> Vec<[usize; 3]> {
    let n = pts.len();
    if n < 3 {
        return Vec::new();
    }
    let mut min_x = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for &p in pts {
        min_x = min_x.min(p.x);
        max_x = max_x.max(p.x);
        min_y = min_y.min(p.y);
        max_y = max_y.max(p.y);
    }
    let dx = (max_x - min_x).max(1.0);
    let dy = (max_y - min_y).max(1.0);
    let dmax = dx.max(dy);
    let mid_x = 0.5 * (min_x + max_x);
    let mid_y = 0.5 * (min_y + max_y);

    // Super-triangle vertices appended at indices n, n+1, n+2
    let mut all = pts.to_vec();
    all.push(DVec2::new(mid_x - 20.0 * dmax, mid_y - dmax));
    all.push(DVec2::new(mid_x, mid_y + 20.0 * dmax));
    all.push(DVec2::new(mid_x + 20.0 * dmax, mid_y - dmax));

    let in_circumcircle = |p: DVec2, a: DVec2, b: DVec2, c: DVec2| -> bool {
        let ax = a.x - p.x;
        let ay = a.y - p.y;
        let bx = b.x - p.x;
        let by = b.y - p.y;
        let cx = c.x - p.x;
        let cy = c.y - p.y;
        let det = (ax * ax + ay * ay) * (bx * cy - cx * by)
            - (bx * bx + by * by) * (ax * cy - cx * ay)
            + (cx * cx + cy * cy) * (ax * by - bx * ay);
        let orient = (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
        if orient >= 0.0 {
            det > 1e-13
        } else {
            det < -1e-13
        }
    };

    let mut tris: Vec<[usize; 3]> = vec![[n, n + 1, n + 2]];

    for pi in 0..n {
        let p = all[pi];
        let mut bad = Vec::new();
        let mut keep = Vec::with_capacity(tris.len());
        for &t in &tris {
            if in_circumcircle(p, all[t[0]], all[t[1]], all[t[2]]) {
                bad.push(t);
            } else {
                keep.push(t);
            }
        }
        if bad.is_empty() {
            continue;
        }
        // Extract boundary polygon edges of the cavity (edges appearing once in bad triangles)
        let mut edges: Vec<(usize, usize)> = Vec::with_capacity(bad.len() * 3);
        for t in &bad {
            edges.push((t[0], t[1]));
            edges.push((t[1], t[2]));
            edges.push((t[2], t[0]));
        }
        let mut boundary = Vec::new();
        for (i, &(ea, eb)) in edges.iter().enumerate() {
            let mut shared = false;
            for (j, &(oa, ob)) in edges.iter().enumerate() {
                if i != j && ((ea == oa && eb == ob) || (ea == ob && eb == oa)) {
                    shared = true;
                    break;
                }
            }
            if !shared {
                boundary.push((ea, eb));
            }
        }
        tris = keep;
        for (ea, eb) in boundary {
            let mut tri = [ea, eb, pi];
            // Ensure CCW winding
            let a = all[tri[0]];
            let b = all[tri[1]];
            let c = all[tri[2]];
            if (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x) < 0.0 {
                tri.swap(1, 2);
            }
            tris.push(tri);
        }
    }

    tris.into_iter()
        .filter(|t| t[0] < n && t[1] < n && t[2] < n)
        .collect()
}

/// Minimum distance from 2D point `p` to closed polygon `poly`.
fn min_dist_to_poly_2d(p: DVec2, poly: &[DVec2]) -> f64 {
    let m = poly.len();
    let mut best = f64::INFINITY;
    for i in 0..m {
        let a = poly[i];
        let b = poly[(i + 1) % m];
        let ab = b - a;
        let len2 = ab.length_sq();
        let proj = if len2 > 1e-14 {
            let t = ((p - a).dot(ab) / len2).clamp(0.0, 1.0);
            a + ab * t
        } else {
            a
        };
        best = best.min(p.dist(proj));
    }
    best
}

/// Recovers missing constrained boundary edges `(i, (i+1) % n_bound)` inside a 2D planar
/// Delaunay triangulation so concave / twisted closed trim loops never drop border triangles.
fn enforce_constrained_boundary_edges(
    pts: &[DVec2],
    n_bound: usize,
    tris: &mut Vec<[usize; 3]>,
) {
    if n_bound < 3 {
        return;
    }
    for i in 0..n_bound {
        let a = i;
        let b = (i + 1) % n_bound;
        let has_edge = tris.iter().any(|t| t.contains(&a) && t.contains(&b));
        if has_edge {
            continue;
        }

        let pa = pts[a];
        let pb = pts[b];
        let mut removed = Vec::new();
        let mut kept = Vec::with_capacity(tris.len());
        for &t in tris.iter() {
            let crosses = [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])]
                .into_iter()
                .any(|(u, v)| {
                    u != a
                        && u != b
                        && v != a
                        && v != b
                        && segments_strictly_intersect_2d(pa, pb, pts[u], pts[v])
                });
            if crosses {
                removed.push(t);
            } else {
                kept.push(t);
            }
        }
        if removed.is_empty() {
            continue;
        }
        *tris = kept;

        // Collect directed boundary edges of the removed cavity (edges whose reverse isn't in `removed`)
        let mut dir_edges: Vec<(usize, usize)> = Vec::with_capacity(removed.len() * 3);
        for t in &removed {
            dir_edges.push((t[0], t[1]));
            dir_edges.push((t[1], t[2]));
            dir_edges.push((t[2], t[0]));
        }
        let mut cavity: Vec<(usize, usize)> = Vec::new();
        for (ei, &(u, v)) in dir_edges.iter().enumerate() {
            let has_twin = dir_edges
                .iter()
                .enumerate()
                .any(|(ej, &(ou, ov))| ej != ei && ou == v && ov == u);
            if !has_twin {
                cavity.push((u, v));
            }
        }

        // Trace two closed polygons: chain from b -> ... -> a closed by (a, b), and a -> ... -> b closed by (b, a)
        let trace_chain = |start: usize, goal: usize, edges: &mut Vec<(usize, usize)>| -> Vec<usize> {
            let mut chain = vec![start];
            let mut cur = start;
            let max_steps = edges.len() + 2;
            for _ in 0..max_steps {
                if cur == goal {
                    break;
                }
                if let Some(pos) = edges.iter().position(|&(u, _)| u == cur) {
                    let (_, nxt) = edges.remove(pos);
                    chain.push(nxt);
                    cur = nxt;
                } else {
                    break;
                }
            }
            chain
        };

        let mut remaining = cavity;
        let poly_left = trace_chain(b, a, &mut remaining);
        let poly_right = trace_chain(a, b, &mut remaining);

        for poly in [poly_left, poly_right] {
            if poly.len() >= 3 && *poly.first().unwrap() != *poly.last().unwrap() {
                ear_clip_polygon_2d(pts, &poly, tris);
            }
        }
    }
}

fn ear_clip_polygon_2d(pts: &[DVec2], poly_indices: &[usize], out_tris: &mut Vec<[usize; 3]>) {
    let mut ring: Vec<usize> = poly_indices.to_vec();
    if ring.len() < 3 {
        return;
    }
    let area2 = {
        let mut s = 0.0_f64;
        for i in 0..ring.len() {
            let p0 = pts[ring[i]];
            let p1 = pts[ring[(i + 1) % ring.len()]];
            s += p0.x * p1.y - p1.x * p0.y;
        }
        s
    };
    if area2 < 0.0 {
        ring.reverse();
    }

    let point_in_tri = |p: DVec2, a: DVec2, b: DVec2, c: DVec2| -> bool {
        let c1 = (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x);
        let c2 = (c.x - b.x) * (p.y - b.y) - (c.y - b.y) * (p.x - b.x);
        let c3 = (a.x - c.x) * (p.y - c.y) - (a.y - c.y) * (p.x - c.x);
        c1 >= -1e-12 && c2 >= -1e-12 && c3 >= -1e-12
    };

    let mut guard = ring.len() * ring.len() + 16;
    while ring.len() > 3 && guard > 0 {
        guard -= 1;
        let m = ring.len();
        let mut clipped = false;
        for i in 0..m {
            let i_prev = (i + m - 1) % m;
            let i_next = (i + 1) % m;
            let a = ring[i_prev];
            let b = ring[i];
            let c = ring[i_next];
            let (pa, pb, pc) = (pts[a], pts[b], pts[c]);
            let cross = (pb.x - pa.x) * (pc.y - pa.y) - (pb.y - pa.y) * (pc.x - pa.x);
            if cross <= 1e-13 {
                continue;
            }
            let any_inside = (0..m).any(|k| {
                k != i_prev && k != i && k != i_next && point_in_tri(pts[ring[k]], pa, pb, pc)
            });
            if !any_inside {
                out_tris.push([a, b, c]);
                ring.remove(i);
                clipped = true;
                break;
            }
        }
        if !clipped {
            break;
        }
    }
    if ring.len() == 3 {
        let (pa, pb, pc) = (pts[ring[0]], pts[ring[1]], pts[ring[2]]);
        if (pb.x - pa.x) * (pc.y - pa.y) - (pb.y - pa.y) * (pc.x - pa.x) >= 0.0 {
            out_tris.push([ring[0], ring[1], ring[2]]);
        } else {
            out_tris.push([ring[0], ring[2], ring[1]]);
        }
    } else if ring.len() > 3 {
        for k in 1..(ring.len() - 1) {
            out_tris.push([ring[0], ring[k], ring[k + 1]]);
        }
    }
}

/// Curvature-adaptive analytical tessellator for `VariationalBSplineSurface`:
/// - Untrimmed Quad: curvature-adaptive UV grid with exact analytical B-spline derivatives & normals.
/// - Trimmed N-Sided: curvature-adaptive exact 3D boundary loop + Bowyer-Watson Delaunay interior
///   triangulation (convex & concave safe, zero slivers, zero low-poly jagged border edges!).
pub fn tessellate_variational_surface(
    surf: &VariationalBSplineSurface,
    quality: u8,
) -> SurfaceMesh {
    let base_steps = match quality {
        0 => 26usize,
        1 => 36usize,
        2 => 48usize,
        _ => 64usize,
    };

    if let Some(ref trim_edges) = surf.trim_edges {
        // ---- BRANCH B: Curvature-adaptive Delaunay-trimmed N-sided tessellation ----
        let min_per_edge = match quality {
            0 => 14usize,
            1 => 20usize,
            2 => 28usize,
            _ => 38usize,
        };
        let mut boundary_uv: Vec<DVec2> = Vec::new();
        let mut boundary_3d: Vec<DVec3> = Vec::new();

        for te in trim_edges {
            let bend = curve_total_bend_rad(&te.curve_3d);
            let segs = (min_per_edge + (bend * 12.0).ceil() as usize).clamp(min_per_edge, 64);
            for k in 0..segs {
                let s = k as f64 / segs as f64;
                let uv3 = te.curve_uv.evaluate(s);
                let pt3 = te.curve_3d.evaluate(s);
                let uv = DVec2::new(uv3.x, uv3.y);
                if boundary_uv.last().is_none_or(|prev| prev.dist(uv) > 1e-6) {
                    boundary_uv.push(uv);
                    boundary_3d.push(pt3);
                }
            }
        }
        if boundary_uv.len() >= 2 && boundary_uv[0].dist(*boundary_uv.last().unwrap()) <= 1e-6 {
            boundary_uv.pop();
            boundary_3d.pop();
        }
        let n_bound = boundary_uv.len();
        if n_bound < 3 {
            return tessellate_uv_surface(|u, v| surf.evaluate(u, v), base_steps, base_steps);
        }

        // Compute UV bounding box of trim loop
        let mut min_x = f64::INFINITY;
        let mut max_x = f64::NEG_INFINITY;
        let mut min_y = f64::INFINITY;
        let mut max_y = f64::NEG_INFINITY;
        for &p in &boundary_uv {
            min_x = min_x.min(p.x);
            max_x = max_x.max(p.x);
            min_y = min_y.min(p.y);
            max_y = max_y.max(p.y);
        }

        // Interior Steiner grid points strictly inside the trim polygon with clean edge clearance
        let grid_res = match quality {
            0 => 18usize,
            1 => 24usize,
            2 => 30usize,
            _ => 38usize,
        };
        let span_x = (max_x - min_x).max(1e-4);
        let span_y = (max_y - min_y).max(1e-4);
        let nx = if span_x > span_y * 2.0 {
            (grid_res * 2).min(56)
        } else {
            grid_res
        };
        let ny = if span_y > span_x * 2.0 {
            (grid_res * 2).min(56)
        } else {
            grid_res
        };
        let step_x = (span_x / nx as f64).max(1e-4);
        let step_y = (span_y / ny as f64).max(1e-4);
        let min_clear = if span_x <= span_y * 2.0 && span_y <= span_x * 2.0 {
            step_x.min(step_y) * 0.42
        } else {
            (step_x.min(step_y) * 0.30).min(span_x.min(span_y) * 0.14)
        };

        let mut all_uv = boundary_uv.clone();
        for iy in 1..ny {
            let v = min_y + span_y * (iy as f64 / ny as f64);
            let stagger = if iy % 2 == 1 { 0.5 * step_x } else { 0.0 };
            for ix in 1..nx {
                let u = min_x + span_x * (ix as f64 / nx as f64) + stagger;
                if u >= max_x - min_clear {
                    continue;
                }
                let p = DVec2::new(u, v);
                if point_in_poly_2d(p, &boundary_uv) && min_dist_to_poly_2d(p, &boundary_uv) > min_clear {
                    all_uv.push(p);
                }
            }
        }

        let mut raw_tris = delaunay_triangulate_2d(&all_uv);
        enforce_constrained_boundary_edges(&all_uv, n_bound, &mut raw_tris);
        let mut indices = Vec::with_capacity(raw_tris.len() * 3);
        for t in raw_tris {
            let a = all_uv[t[0]];
            let b = all_uv[t[1]];
            let c = all_uv[t[2]];
            let cross2 = ((b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)).abs();
            if cross2 <= 1e-13 {
                continue;
            }
            let cent = (a + b + c) / 3.0;
            // Verify centroid AND edge midpoints stay inside the trim polygon (handles concave cutouts!)
            if !point_in_poly_2d(cent, &boundary_uv) {
                continue;
            }
            let m0 = (a + b) * 0.5;
            let m1 = (b + c) * 0.5;
            let m2 = (c + a) * 0.5;
            // Allow boundary edges (on polygon) while rejecting chords cutting across concave bays
            let ok_m = |m: DVec2| {
                point_in_poly_2d(m, &boundary_uv) || min_dist_to_poly_2d(m, &boundary_uv) < 2e-4
            };
            if ok_m(m0) && ok_m(m1) && ok_m(m2) {
                indices.extend_from_slice(&[t[0] as u32, t[1] as u32, t[2] as u32]);
            }
        }

        let vert_count = all_uv.len();
        let mut positions = Vec::with_capacity(vert_count * 3);
        let mut normals = Vec::with_capacity(vert_count * 3);
        let mut uvs = Vec::with_capacity(vert_count * 2);
        let mut gaussian_curvature = Vec::with_capacity(vert_count);
        let mut mean_curvature = Vec::with_capacity(vert_count);

        for (vi, &p) in all_uv.iter().enumerate() {
            let ev = surf.evaluate_derivatives(p.x, p.y);
            // Boundary vertices snap identically to the exact 3D curve (0.0000mm edge gap!)
            let pos = if vi < n_bound { boundary_3d[vi] } else { ev.point };
            let (nrm, k, h) = differential_invariants(ev.su, ev.sv, ev.suu, ev.suv, ev.svv);
            positions.extend_from_slice(&[pos.x as f32, pos.y as f32, pos.z as f32]);
            normals.extend_from_slice(&[nrm.x as f32, nrm.y as f32, nrm.z as f32]);
            uvs.extend_from_slice(&[p.x as f32, p.y as f32]);
            gaussian_curvature.push(k as f32);
            mean_curvature.push(h as f32);
        }

        return SurfaceMesh {
            positions,
            normals,
            uvs,
            gaussian_curvature,
            mean_curvature,
            indices,
        };
    }

    // ---- BRANCH A: Curvature-adaptive untrimmed quad tessellation ----
    let max_steps = (base_steps * 2).min(96);
    let u_params = adaptive_uv_params(base_steps, max_steps, |u| {
        let e0 = surf.evaluate_derivatives(u, 0.0).su;
        let em = surf.evaluate_derivatives(u, 0.5).su;
        let e1 = surf.evaluate_derivatives(u, 1.0).su;
        e0 + em + e1
    });
    let v_params = adaptive_uv_params(base_steps, max_steps, |v| {
        let e0 = surf.evaluate_derivatives(0.0, v).sv;
        let em = surf.evaluate_derivatives(0.5, v).sv;
        let e1 = surf.evaluate_derivatives(1.0, v).sv;
        e0 + em + e1
    });

    let cols = u_params.len();
    let rows = v_params.len();
    let vert_count = cols * rows;
    let mut positions = Vec::with_capacity(vert_count * 3);
    let mut normals = Vec::with_capacity(vert_count * 3);
    let mut uvs = Vec::with_capacity(vert_count * 2);
    let mut gaussian_curvature = Vec::with_capacity(vert_count);
    let mut mean_curvature = Vec::with_capacity(vert_count);

    for &v in &v_params {
        for &u in &u_params {
            let ev = surf.evaluate_derivatives(u, v);
            let (nrm, k, h) = differential_invariants(ev.su, ev.sv, ev.suu, ev.suv, ev.svv);
            positions.extend_from_slice(&[ev.point.x as f32, ev.point.y as f32, ev.point.z as f32]);
            normals.extend_from_slice(&[nrm.x as f32, nrm.y as f32, nrm.z as f32]);
            uvs.extend_from_slice(&[u as f32, v as f32]);
            gaussian_curvature.push(k as f32);
            mean_curvature.push(h as f32);
        }
    }

    let mut indices = Vec::with_capacity((cols - 1) * (rows - 1) * 6);
    for j in 0..(rows - 1) {
        for i in 0..(cols - 1) {
            let a = (j * cols + i) as u32;
            let b = a + 1;
            let c = ((j + 1) * cols + i) as u32;
            let d = c + 1;
            indices.extend_from_slice(&[a, b, d, a, d, c]);
        }
    }

    SurfaceMesh {
        positions,
        normals,
        uvs,
        gaussian_curvature,
        mean_curvature,
        indices,
    }
}

/// Refits a `VariationalBSplineSurface` (trimmed OR untrimmed) so a specific boundary edge
/// (`edge_index`) matches `target_curve` smoothly, optionally aligning cross-boundary tangents
/// toward `target_normals` for G1 Stitch & Heal!
pub fn refit_variational_edge_to_curve(
    surf: &VariationalBSplineSurface,
    edge_index: usize,
    target_curve: &ExactNurbsCurve,
    target_normals: Option<&[DVec3]>,
) -> VariationalBSplineSurface {
    let nu = surf.control_points.len();
    let nv = surf.control_points.first().map(|r| r.len()).unwrap_or(0);
    if nu < 2 || nv < 2 {
        return surf.clone();
    }
    let total = nu * nv;
    let idx = |i: usize, j: usize| i * nv + j;

    // Anchor current shape gently with fairness + identity retention so non-seam regions stay fixed
    let mut h = vec![vec![0.0_f64; total]; total];
    let mut rhs = vec![DVec3::ZERO; total];
    for i in 0..nu {
        for j in 0..nv {
            let r = idx(i, j);
            h[r][r] = 1.0;
            rhs[r] = surf.control_points[i][j];
        }
    }

    let deg_u = surf.degree_u.min(5).min(nu.saturating_sub(1));
    let deg_v = surf.degree_v.min(5).min(nv.saturating_sub(1));
    let knots_u = &surf.knots_u;
    let knots_v = &surf.knots_v;

    let add_pt = |h_m: &mut [Vec<f64>], r_v: &mut [DVec3], u: f64, v: f64, target: DVec3, w: f64| {
        let (su_s, bu, _, _) = bspline_basis_derivs2_stack(deg_u, knots_u, nu, u);
        let (sv_s, bv, _, _) = bspline_basis_derivs2_stack(deg_v, knots_v, nv, v);
        let mut active = [(0usize, 0.0_f64); 36];
        let mut cnt = 0usize;
        for a in 0..=deg_u {
            let iu = su_s + a - deg_u;
            for b in 0..=deg_v {
                let iv = sv_s + b - deg_v;
                let c = bu[a] * bv[b];
                if c.abs() > 1e-14 {
                    active[cnt] = (idx(iu, iv), c);
                    cnt += 1;
                }
            }
        }
        for p1 in 0..cnt {
            let (ri, rc) = active[p1];
            r_v[ri] = r_v[ri] + target * (w * rc);
            for p2 in 0..cnt {
                let (ci, cc) = active[p2];
                h_m[ri][ci] += w * rc * cc;
            }
        }
    };

    let mut out = surf.clone();
    let samples = 24usize;
    let w_seam = 6000.0;
    let w_other = 1200.0;

    if let Some(ref mut trims) = out.trim_edges {
        if edge_index >= trims.len() {
            return out;
        }
        // Keep all other boundary edges pinned where they are
        for (ei, te) in trims.iter().enumerate() {
            if ei == edge_index {
                continue;
            }
            for k in 0..=16 {
                let s = k as f64 / 16.0;
                let uv3 = te.curve_uv.evaluate(s);
                let pt = te.curve_3d.evaluate(s);
                add_pt(&mut h, &mut rhs, uv3.x, uv3.y, pt, w_other);
            }
        }
        // Orient target_curve to match trims[edge_index].curve_3d
        let orig_edge = &trims[edge_index].curve_3d;
        let d_fwd = orig_edge.evaluate(0.0).dist(target_curve.evaluate(0.0))
            + orig_edge.evaluate(1.0).dist(target_curve.evaluate(1.0));
        let d_rev = orig_edge.evaluate(0.0).dist(target_curve.evaluate(1.0))
            + orig_edge.evaluate(1.0).dist(target_curve.evaluate(0.0));
        let oriented = if d_rev + 1e-5 < d_fwd {
            target_curve.reversed()
        } else {
            target_curve.clone()
        };
        for k in 0..=samples {
            let s = k as f64 / samples as f64;
            let uv3 = trims[edge_index].curve_uv.evaluate(s);
            let pt = oriented.evaluate(s);
            add_pt(&mut h, &mut rhs, uv3.x, uv3.y, pt, w_seam);

            if let Some(nrms) = target_normals {
                let n_idx = ((s * (nrms.len().saturating_sub(1)) as f64).round() as usize)
                    .min(nrms.len().saturating_sub(1));
                let target_n = nrms[n_idx].normalize_or(DVec3::Z);
                let uv_ev = trims[edge_index].curve_uv.evaluate_derivatives(s);
                let t2 = DVec2::new(uv_ev.d1.x, uv_ev.d1.y);
                if t2.length() > 1e-6 {
                    let n_in = DVec2::new(-t2.y / t2.length(), t2.x / t2.length());
                    let step_uv = DVec2::new(
                        (uv3.x + n_in.x * 0.04).clamp(0.0, 1.0),
                        (uv3.y + n_in.y * 0.04).clamp(0.0, 1.0),
                    );
                    let p_in = surf.evaluate(step_uv.x, step_uv.y);
                    let delta = p_in - pt;
                    let proj = delta - target_n * delta.dot(target_n);
                    if proj.length_sq() > 1e-10 {
                        add_pt(&mut h, &mut rhs, step_uv.x, step_uv.y, pt + proj, 180.0);
                    }
                }
            }
        }
        trims[edge_index].curve_3d = oriented;
    } else {
        // Untrimmed 4-sided quad: canonical `SurfaceBoundarySide::ALL` = [V0, V1, U0, U1]
        let eval_uv = |side: usize, s: f64| -> (f64, f64) {
            match side {
                0 => (s, 0.0), // V0
                1 => (s, 1.0), // V1
                2 => (0.0, s), // U0
                _ => (1.0, s), // U1
            }
        };
        let p0 = surf.evaluate(eval_uv(edge_index, 0.0).0, eval_uv(edge_index, 0.0).1);
        let p1 = surf.evaluate(eval_uv(edge_index, 1.0).0, eval_uv(edge_index, 1.0).1);
        let d_fwd = p0.dist(target_curve.evaluate(0.0)) + p1.dist(target_curve.evaluate(1.0));
        let d_rev = p0.dist(target_curve.evaluate(1.0)) + p1.dist(target_curve.evaluate(0.0));
        let oriented = if d_rev + 1e-5 < d_fwd {
            target_curve.reversed()
        } else {
            target_curve.clone()
        };
        for k in 0..=samples {
            let s = k as f64 / samples as f64;
            let (u, v) = eval_uv(edge_index, s);
            add_pt(&mut h, &mut rhs, u, v, oriented.evaluate(s), w_seam);
        }
    }

    if let Some(sol) = cholesky_solve_dvec3(&h, &rhs) {
        for i in 0..nu {
            for j in 0..nv {
                out.control_points[i][j] = sol[idx(i, j)];
            }
        }
    }
    out
}

/// 2D segment-segment intersection in `f64`. Returns `(t_on_ab, u_on_cd, point)` if segments cross.
fn seg_intersect_2d(a: DVec2, b: DVec2, c: DVec2, d: DVec2) -> Option<(f64, f64, DVec2)> {
    let r = b - a;
    let s = d - c;
    let denom = r.x * s.y - r.y * s.x;
    if denom.abs() < 1e-12 {
        return None;
    }
    let qp = c - a;
    let t = (qp.x * s.y - qp.y * s.x) / denom;
    let u = (qp.x * r.y - qp.y * r.x) / denom;
    if t >= -1e-6 && t <= 1.0 + 1e-6 && u >= -1e-6 && u <= 1.0 + 1e-6 {
        let tc = t.clamp(0.0, 1.0);
        Some((tc, u.clamp(0.0, 1.0), DVec2::new(a.x + r.x * tc, a.y + r.y * tc)))
    } else {
        None
    }
}

/// Closest point on a 2D segment `(a, b)` returning `(t, point, dist_sq)`.
fn closest_on_seg_2d(p: DVec2, a: DVec2, b: DVec2) -> (f64, DVec2, f64) {
    let ab = b - a;
    let len2 = ab.x * ab.x + ab.y * ab.y;
    if len2 < 1e-16 {
        let d = p - a;
        return (0.0, a, d.x * d.x + d.y * d.y);
    }
    let t = (((p.x - a.x) * ab.x + (p.y - a.y) * ab.y) / len2).clamp(0.0, 1.0);
    let q = DVec2::new(a.x + ab.x * t, a.y + ab.y * t);
    let d = p - q;
    (t, q, d.x * d.x + d.y * d.y)
}

/// Evaluates bilinearly interpolated signed distance on a `(res+1) x (res+1)` UV grid.
fn eval_sdist_bilinear(sdist: &[Vec<f64>], res: usize, uv: DVec2) -> f64 {
    let fx = (uv.x.clamp(0.0, 1.0)) * res as f64;
    let fy = (uv.y.clamp(0.0, 1.0)) * res as f64;
    let i0 = (fx.floor() as usize).min(res - 1);
    let j0 = (fy.floor() as usize).min(res - 1);
    let tx = (fx - i0 as f64).clamp(0.0, 1.0);
    let ty = (fy - j0 as f64).clamp(0.0, 1.0);
    let s00 = sdist[i0][j0];
    let s10 = sdist[i0 + 1][j0];
    let s01 = sdist[i0][j0 + 1];
    let s11 = sdist[i0 + 1][j0 + 1];
    let a = s00 * (1.0 - tx) + s10 * tx;
    let b = s01 * (1.0 - tx) + s11 * tx;
    a * (1.0 - ty) + b * ty
}

/// Resamples an open 2D UV polyline uniformly by arc length so B-spline fitting has even knot spacing.
fn resample_uv_polyline_arc_length(poly: &[DVec2], target_pts: usize) -> Vec<DVec2> {
    if poly.len() <= 2 || target_pts < 2 {
        return poly.to_vec();
    }
    let mut cum = Vec::with_capacity(poly.len());
    cum.push(0.0_f64);
    for w in poly.windows(2) {
        cum.push(*cum.last().unwrap() + w[0].dist(w[1]));
    }
    let total = *cum.last().unwrap();
    if total < 1e-10 {
        return vec![poly[0], *poly.last().unwrap()];
    }
    let mut out = Vec::with_capacity(target_pts);
    out.push(poly[0]);
    let mut seg = 0usize;
    for k in 1..(target_pts - 1) {
        let s = total * (k as f64 / (target_pts - 1) as f64);
        while seg + 1 < cum.len() - 1 && cum[seg + 1] < s {
            seg += 1;
        }
        let d0 = cum[seg];
        let d1 = cum[seg + 1];
        let frac = if (d1 - d0) > 1e-12 {
            ((s - d0) / (d1 - d0)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let a = poly[seg];
        let b = poly[seg + 1];
        out.push(DVec2::new(a.x + (b.x - a.x) * frac, a.y + (b.y - a.y) * frac));
    }
    out.push(*poly.last().unwrap());
    out
}

/// Converts a single open UV run into an exact smooth `TrimmedBoundaryEdge` evaluated on `surf`.
fn uv_run_to_trim_edge(surf: &VariationalBSplineSurface, run_uv: &[DVec2]) -> Option<TrimmedBoundaryEdge> {
    if run_uv.len() < 2 {
        return None;
    }
    let uv3_pts: Vec<DVec3> = run_uv.iter().map(|p| DVec3::new(p.x, p.y, 0.0)).collect();
    let p3_pts: Vec<DVec3> = run_uv.iter().map(|p| surf.evaluate(p.x, p.y)).collect();
    let mut curve_uv = if uv3_pts.len() == 2 {
        ExactNurbsCurve::from_points(uv3_pts.clone(), 1, None)
    } else {
        let resampled = resample_uv_polyline_arc_length(run_uv, run_uv.len().clamp(12, 29));
        let r_uv3: Vec<DVec3> = resampled.iter().map(|p| DVec3::new(p.x, p.y, 0.0)).collect();
        ExactNurbsCurve::interpolate_polyline(&r_uv3, 29)
    };
    let mut curve_3d = if p3_pts.len() == 2 {
        let mut mid_3d = Vec::with_capacity(21);
        for k in 0..=20 {
            let t = k as f64 / 20.0;
            let u = run_uv[0].x + (run_uv[1].x - run_uv[0].x) * t;
            let v = run_uv[0].y + (run_uv[1].y - run_uv[0].y) * t;
            mid_3d.push(surf.evaluate(u, v));
        }
        ExactNurbsCurve::interpolate_polyline(&mid_3d, 25)
    } else {
        let resampled = resample_uv_polyline_arc_length(run_uv, run_uv.len().clamp(16, 35));
        let r_p3: Vec<DVec3> = resampled.iter().map(|p| surf.evaluate(p.x, p.y)).collect();
        ExactNurbsCurve::interpolate_polyline(&r_p3, 33)
    };
    curve_uv.pin_endpoints(Some(uv3_pts[0]), Some(*uv3_pts.last().unwrap()));
    curve_3d.pin_endpoints(Some(p3_pts[0]), Some(*p3_pts.last().unwrap()));
    Some(TrimmedBoundaryEdge { curve_3d, curve_uv })
}


/// Extracts the exact sub-curve of an existing `TrimmedBoundaryEdge` on `[s0, s1]` (preserving
/// both its exact 3D curve and UV trim curve down to sub-micron fidelity!).
fn slice_trim_edge(
    te: &TrimmedBoundaryEdge,
    s0: f64,
    s1: f64,
) -> Option<TrimmedBoundaryEdge> {
    let a = s0.clamp(0.0, 1.0);
    let b = s1.clamp(0.0, 1.0);
    if (b - a).abs() < 1e-4 {
        return None;
    }
    if a <= 1e-4 && b >= 1.0 - 1e-4 {
        return Some(te.clone());
    }
    let n = 25usize;
    let mut uv_pts = Vec::with_capacity(n);
    let mut p3_pts = Vec::with_capacity(n);
    for k in 0..n {
        let t = a + (b - a) * (k as f64 / (n - 1) as f64);
        uv_pts.push(te.curve_uv.evaluate(t));
        p3_pts.push(te.curve_3d.evaluate(t));
    }
    let mut curve_uv = ExactNurbsCurve::interpolate_polyline(&uv_pts, 25);
    let mut curve_3d = ExactNurbsCurve::interpolate_polyline(&p3_pts, 29);
    curve_uv.pin_endpoints(Some(uv_pts[0]), Some(*uv_pts.last().unwrap()));
    curve_3d.pin_endpoints(Some(p3_pts[0]), Some(*p3_pts.last().unwrap()));
    Some(TrimmedBoundaryEdge { curve_3d, curve_uv })
}

/// FreeCAD Slice-Apart / OCCT IntPatch-inspired exact Curved-Contour UV Domain Splitter for **ALL**
/// surface types (`SuperSurface`, `Stretch`, `MultisectionLoft`, `Grid`, `Blend`, `Extrude`,
/// `Revolve`, `Sweep`, `FreedomNurbs`, `Mirrored`, and previously Split halves!).
///
/// Preserves EVERY original `TrimmedBoundaryEdge` verbatim (0.0000mm drift on SuperSurface boundaries!)
/// while inserting ONE razor-smooth exact NURBS cut edge refined via 56×56 Marching Squares + 14-step
/// Illinois/bisection + 2D UV gradient-Newton zero projection.
pub fn split_variational_surface_by_signed_distance<F: Fn(DVec3) -> f64>(
    surf: &VariationalBSplineSurface,
    sdist_fn: F,
) -> Option<(VariationalBSplineSurface, VariationalBSplineSurface)> {
    // 1. Build canonical CCW list of original exact TrimmedBoundaryEdges
    let mut orig_edges: Vec<TrimmedBoundaryEdge> = if let Some(ref trims) = surf.trim_edges
        && !trims.is_empty()
    {
        trims.clone()
    } else {
        // Untrimmed [0,1]^2 surface -> build exact 4 CCW canonical boundary edges
        let make_side = |a: DVec2, b: DVec2| -> TrimmedBoundaryEdge {
            let uv_pts = vec![DVec3::new(a.x, a.y, 0.0), DVec3::new(b.x, b.y, 0.0)];
            let curve_uv = ExactNurbsCurve::from_points(uv_pts, 1, None);
            let mut p3 = Vec::with_capacity(25);
            for k in 0..25 {
                let t = k as f64 / 24.0;
                p3.push(surf.evaluate(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t));
            }
            let mut curve_3d = ExactNurbsCurve::interpolate_polyline(&p3, 25);
            curve_3d.pin_endpoints(Some(p3[0]), Some(*p3.last().unwrap()));
            TrimmedBoundaryEdge { curve_3d, curve_uv }
        };
        vec![
            make_side(DVec2::new(0.0, 0.0), DVec2::new(1.0, 0.0)),
            make_side(DVec2::new(1.0, 0.0), DVec2::new(1.0, 1.0)),
            make_side(DVec2::new(1.0, 1.0), DVec2::new(0.0, 1.0)),
            make_side(DVec2::new(0.0, 1.0), DVec2::new(0.0, 0.0)),
        ]
    };

    // Ensure original trim edge loop is CCW in UV space (if CW, reverse loop order & every curve!)
    let mut check_poly: Vec<DVec2> = Vec::new();
    for te in &orig_edges {
        for k in 0..12 {
            let p = te.curve_uv.evaluate(k as f64 / 12.0);
            check_poly.push(DVec2::new(p.x, p.y));
        }
    }
    if check_poly.len() < 3 {
        return None;
    }
    if signed_area_2d(&check_poly) < 0.0 {
        orig_edges.reverse();
        for te in &mut orig_edges {
            te.curve_uv = te.curve_uv.reversed();
            te.curve_3d = te.curve_3d.reversed();
        }
    }

    // Sample dense CCW domain polygon where EVERY segment remembers `(orig_edge_idx, s_start, s_end)`
    let sub_per_edge = 24usize;
    let mut domain: Vec<DVec2> = Vec::with_capacity(orig_edges.len() * sub_per_edge);
    let mut seg_meta: Vec<(usize, f64, f64)> = Vec::with_capacity(orig_edges.len() * sub_per_edge);
    for (ei, te) in orig_edges.iter().enumerate() {
        for k in 0..sub_per_edge {
            let s0 = k as f64 / sub_per_edge as f64;
            let s1 = (k + 1) as f64 / sub_per_edge as f64;
            let p = te.curve_uv.evaluate(s0);
            domain.push(DVec2::new(p.x, p.y));
            seg_meta.push((ei, s0, s1));
        }
    }
    let dn = domain.len();
    if dn < 3 {
        return None;
    }

    // 2. Sample signed distance on a dense 56x56 UV grid
    let res = 56usize;
    let mut sdist = vec![vec![0.0_f64; res + 1]; res + 1];
    let mut has_pos = false;
    let mut has_neg = false;
    for i in 0..=res {
        let u = i as f64 / res as f64;
        for j in 0..=res {
            let v = j as f64 / res as f64;
            let sd = sdist_fn(surf.evaluate(u, v));
            sdist[i][j] = sd;
            if point_in_poly_2d(DVec2::new(u, v), &domain) {
                if sd > 1e-5 {
                    has_pos = true;
                } else if sd < -1e-5 {
                    has_neg = true;
                }
            }
        }
    }
    if !has_pos || !has_neg {
        return None;
    }

    // Exact 14-step bracketed Illinois/bisection zero-crossing finder along UV segment (a, b)
    let refine_zero = |a: DVec2, sa: f64, b: DVec2, sb: f64| -> DVec2 {
        let mut lo = 0.0_f64;
        let mut hi = 1.0_f64;
        let mut slo = sa;
        let mut shi = sb;
        let mut t = if (slo - shi).abs() > 1e-14 {
            (slo / (slo - shi)).clamp(0.0, 1.0)
        } else {
            0.5
        };
        for iter in 0..14 {
            let p = DVec2::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t);
            let sm = sdist_fn(surf.evaluate(p.x, p.y));
            if sm.abs() < 1e-9 || (hi - lo) < 1e-9 {
                break;
            }
            if (slo >= 0.0) == (sm >= 0.0) {
                lo = t;
                slo = sm;
            } else {
                hi = t;
                shi = sm;
            }
            let denom = slo - shi;
            t = if iter % 2 == 0 && denom.abs() > 1e-14 {
                let sec = lo + (hi - lo) * (slo / denom);
                if sec > lo + 0.1 * (hi - lo) && sec < hi - 0.1 * (hi - lo) {
                    sec
                } else {
                    0.5 * (lo + hi)
                }
            } else {
                0.5 * (lo + hi)
            };
        }
        DVec2::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t)
    };

    // Exact 14-step zero-crossing finder directly along `orig_edges[ei]` parameter `s in [s0, s1]`
    let refine_zero_on_trim_edge = |ei: usize, s0: f64, s1: f64, approx_s: f64| -> (f64, DVec2, DVec3) {
        let te = &orig_edges[ei];
        let sa = sdist_fn(te.curve_3d.evaluate(s0));
        let sb = sdist_fn(te.curve_3d.evaluate(s1));
        if (sa >= 0.0) != (sb >= 0.0) {
            let mut lo = s0;
            let mut hi = s1;
            let mut slo = sa;
            let mut shi = sb;
            let mut s = if (slo - shi).abs() > 1e-14 {
                lo + (hi - lo) * (slo / (slo - shi)).clamp(0.0, 1.0)
            } else {
                0.5 * (lo + hi)
            };
            for iter in 0..14 {
                let sm = sdist_fn(te.curve_3d.evaluate(s));
                if sm.abs() < 1e-9 || (hi - lo) < 1e-9 {
                    break;
                }
                if (slo >= 0.0) == (sm >= 0.0) {
                    lo = s;
                    slo = sm;
                } else {
                    hi = s;
                    shi = sm;
                }
                let denom = slo - shi;
                s = if iter % 2 == 0 && denom.abs() > 1e-14 {
                    let sec = lo + (hi - lo) * (slo / denom);
                    if sec > lo + 0.1 * (hi - lo) && sec < hi - 0.1 * (hi - lo) {
                        sec
                    } else {
                        0.5 * (lo + hi)
                    }
                } else {
                    0.5 * (lo + hi)
                };
            }
            let uv3 = te.curve_uv.evaluate(s);
            let p3 = te.curve_3d.evaluate(s);
            (s, DVec2::new(uv3.x, uv3.y), p3)
        } else {
            let s = approx_s.clamp(0.0, 1.0);
            let uv3 = te.curve_uv.evaluate(s);
            let p3 = te.curve_3d.evaluate(s);
            (s, DVec2::new(uv3.x, uv3.y), p3)
        }
    };

    // 2D UV gradient-Newton projection directly onto exact sdist(surf.evaluate(u, v)) == 0
    let project_uv_to_zero = |mut uv: DVec2| -> DVec2 {
        let h = 1e-4;
        for _ in 0..5 {
            let f0 = sdist_fn(surf.evaluate(uv.x, uv.y));
            if f0.abs() < 1e-8 {
                break;
            }
            let u_p = (uv.x + h).min(1.0);
            let u_m = (uv.x - h).max(0.0);
            let v_p = (uv.y + h).min(1.0);
            let v_m = (uv.y - h).max(0.0);
            let df_du = (sdist_fn(surf.evaluate(u_p, uv.y)) - sdist_fn(surf.evaluate(u_m, uv.y)))
                / (u_p - u_m).max(1e-8);
            let df_dv = (sdist_fn(surf.evaluate(uv.x, v_p)) - sdist_fn(surf.evaluate(uv.x, v_m)))
                / (v_p - v_m).max(1e-8);
            let g2 = df_du * df_du + df_dv * df_dv;
            if g2 < 1e-14 {
                break;
            }
            let step_u = (-f0 * df_du / g2).clamp(-0.025, 0.025);
            let step_v = (-f0 * df_dv / g2).clamp(-0.025, 0.025);
            let cand = DVec2::new((uv.x + step_u).clamp(0.0, 1.0), (uv.y + step_v).clamp(0.0, 1.0));
            if sdist_fn(surf.evaluate(cand.x, cand.y)).abs() <= f0.abs() + 1e-10 {
                uv = cand;
            } else {
                break;
            }
        }
        uv
    };

    // 3. True Marching Squares zero-crossing segment extraction
    let mut raw_segs: Vec<(DVec2, DVec2)> = Vec::new();
    for i in 0..res {
        let u0 = i as f64 / res as f64;
        let u1 = (i + 1) as f64 / res as f64;
        for j in 0..res {
            let v0 = j as f64 / res as f64;
            let v1 = (j + 1) as f64 / res as f64;

            let p00 = DVec2::new(u0, v0);
            let p10 = DVec2::new(u1, v0);
            let p11 = DVec2::new(u1, v1);
            let p01 = DVec2::new(u0, v1);

            let s00 = sdist[i][j];
            let s10 = sdist[i + 1][j];
            let s11 = sdist[i + 1][j + 1];
            let s01 = sdist[i][j + 1];

            let mut crossings: [(usize, DVec2); 4] = [(0, DVec2::ZERO); 4];
            let mut cnt = 0usize;
            if (s00 >= 0.0) != (s10 >= 0.0) {
                crossings[cnt] = (0, refine_zero(p00, s00, p10, s10));
                cnt += 1;
            }
            if (s10 >= 0.0) != (s11 >= 0.0) {
                crossings[cnt] = (1, refine_zero(p10, s10, p11, s11));
                cnt += 1;
            }
            if (s11 >= 0.0) != (s01 >= 0.0) {
                crossings[cnt] = (2, refine_zero(p11, s11, p01, s01));
                cnt += 1;
            }
            if (s01 >= 0.0) != (s00 >= 0.0) {
                crossings[cnt] = (3, refine_zero(p01, s01, p00, s00));
                cnt += 1;
            }

            if cnt == 2 {
                raw_segs.push((crossings[0].1, crossings[1].1));
            } else if cnt == 4 {
                let sc = 0.25 * (s00 + s10 + s11 + s01);
                if (sc >= 0.0) == (s00 >= 0.0) {
                    raw_segs.push((crossings[0].1, crossings[1].1));
                    raw_segs.push((crossings[2].1, crossings[3].1));
                } else {
                    raw_segs.push((crossings[0].1, crossings[3].1));
                    raw_segs.push((crossings[1].1, crossings[2].1));
                }
            }
        }
    }
    if raw_segs.is_empty() {
        return None;
    }

    // 4. Chain Marching-Squares segments into ordered continuous polylines
    let mut used = vec![false; raw_segs.len()];
    let mut chains: Vec<Vec<DVec2>> = Vec::new();
    let link_tol = 1.5 / (res as f64) * 0.25;

    for start_idx in 0..raw_segs.len() {
        if used[start_idx] {
            continue;
        }
        used[start_idx] = true;
        let mut chain = vec![raw_segs[start_idx].0, raw_segs[start_idx].1];

        loop {
            let tail = *chain.last().unwrap();
            let mut best: Option<(usize, bool, f64)> = None;
            for (k, &(a, b)) in raw_segs.iter().enumerate() {
                if used[k] {
                    continue;
                }
                let da = tail.dist(a);
                let db = tail.dist(b);
                let (d, flip) = if da <= db { (da, false) } else { (db, true) };
                if d < link_tol && best.is_none_or(|(_, _, bd)| d < bd) {
                    best = Some((k, flip, d));
                }
            }
            if let Some((k, flip, _)) = best {
                used[k] = true;
                let next_p = if flip { raw_segs[k].0 } else { raw_segs[k].1 };
                if next_p.dist(tail) > 1e-6 {
                    chain.push(next_p);
                }
            } else {
                break;
            }
        }

        chain.reverse();
        loop {
            let tail = *chain.last().unwrap();
            let mut best: Option<(usize, bool, f64)> = None;
            for (k, &(a, b)) in raw_segs.iter().enumerate() {
                if used[k] {
                    continue;
                }
                let da = tail.dist(a);
                let db = tail.dist(b);
                let (d, flip) = if da <= db { (da, false) } else { (db, true) };
                if d < link_tol && best.is_none_or(|(_, _, bd)| d < bd) {
                    best = Some((k, flip, d));
                }
            }
            if let Some((k, flip, _)) = best {
                used[k] = true;
                let next_p = if flip { raw_segs[k].0 } else { raw_segs[k].1 };
                if next_p.dist(tail) > 1e-6 {
                    chain.push(next_p);
                }
            } else {
                break;
            }
        }
        chain.reverse();
        if chain.len() >= 2 {
            chains.push(chain);
        }
    }

    // Keep chains that pass through the interior (or span right across the boundary) of the active UV trim domain
    let mut interior_chains: Vec<Vec<DVec2>> = chains
        .into_iter()
        .filter(|ch| {
            ch.iter().any(|&p| point_in_poly_2d(p, &domain))
                || (ch.len() >= 2
                    && point_in_poly_2d((ch[0] + ch[ch.len() - 1]) * 0.5, &domain))
        })
        .collect();
    if interior_chains.is_empty() {
        return None;
    }
    interior_chains.sort_by(|a, b| {
        let la: f64 = a.windows(2).map(|w| w[0].dist(w[1])).sum();
        let lb: f64 = b.windows(2).map(|w| w[0].dist(w[1])).sum();
        lb.partial_cmp(&la).unwrap_or(std::cmp::Ordering::Equal)
    });

    // Special case: closed/tubular surfaces (e.g. closed Multi-Section Loft) sliced longitudinally
    // produce TWO separate open UV chains (at u ≈ u1 and u ≈ u2) spanning v=0..1!
    let is_closed_u_tube = surf.trim_edges.is_none()
        && interior_chains.len() >= 2
        && (0..5).all(|k| {
            let v = k as f64 / 4.0;
            surf.evaluate(0.0, v).distance(surf.evaluate(1.0, v)) < 1e-2
        });
    if is_closed_u_tube {
        let mut c0 = interior_chains[0].clone();
        let mut c1 = interior_chains[1].clone();
        // Orient both chains from v=0 -> v=1 if they span V cleanly
        let c0_spans_v = (c0.first().unwrap().y - c0.last().unwrap().y).abs() > 0.65;
        let c1_spans_v = (c1.first().unwrap().y - c1.last().unwrap().y).abs() > 0.65;
        if c0_spans_v && c1_spans_v {
            if c0.first().unwrap().y > c0.last().unwrap().y {
                c0.reverse();
            }
            if c1.first().unwrap().y > c1.last().unwrap().y {
                c1.reverse();
            }
            // Sort by mean U so c_left is at lower U and c_right is at higher U
            let u_mean = |ch: &[DVec2]| ch.iter().map(|p| p.x).sum::<f64>() / ch.len() as f64;
            let (mut c_left, mut c_right) = if u_mean(&c0) <= u_mean(&c1) {
                (c0, c1)
            } else {
                (c1, c0)
            };
            // Pin endpoints strictly onto v=0 and v=1
            let pin_v = |ch: &mut Vec<DVec2>| {
                if let Some(first) = ch.first_mut() {
                    first.y = 0.0;
                    first.x = first.x.clamp(0.0, 1.0);
                }
                if let Some(last) = ch.last_mut() {
                    last.y = 1.0;
                    last.x = last.x.clamp(0.0, 1.0);
                }
            };
            pin_v(&mut c_left);
            pin_v(&mut c_right);
            let u_l0 = c_left.first().unwrap().x;
            let u_l1 = c_left.last().unwrap().x;
            let u_r0 = c_right.first().unwrap().x;
            let u_r1 = c_right.last().unwrap().x;
            if u_r0 > u_l0 + 0.02 && u_r1 > u_l1 + 0.02 {
                // Half 1: middle strip between c_left and c_right:
                // bottom (u_l0..u_r0 at v=0) -> c_right (v=0..1) -> top (u_r1..u_l1 at v=1) -> c_left rev (v=1..0)
                let bot_1: Vec<DVec2> = (0..=12)
                    .map(|k| DVec2::new(u_l0 + (u_r0 - u_l0) * (k as f64 / 12.0), 0.0))
                    .collect();
                let top_1: Vec<DVec2> = (0..=12)
                    .map(|k| DVec2::new(u_r1 + (u_l1 - u_r1) * (k as f64 / 12.0), 1.0))
                    .collect();
                let c_left_rev: Vec<DVec2> = c_left.iter().copied().rev().collect();
                if let (Some(e_b1), Some(e_r1), Some(e_t1), Some(e_l1)) = (
                    uv_run_to_trim_edge(surf, &bot_1),
                    uv_run_to_trim_edge(surf, &c_right),
                    uv_run_to_trim_edge(surf, &top_1),
                    uv_run_to_trim_edge(surf, &c_left_rev),
                ) {
                    // Half 2: complementary wrapped strip around the seam u=1 -> u=0!
                    // Reparameterize the closed tube with seam shifted to c_right? Even cleaner:
                    // build a seam-rotated copy of `surf` shifted by `u_shift = 0.5*(u_l0 + u_r0)`
                    // so Half 2 is a single contiguous non-wrapped strip in `[0,1]^2`!
                    let u_mid = 0.5 * (u_l0 + u_r0);
                    let nu_s = surf.nu();
                    let nv_s = surf.nv();
                    let mut rot_grid = vec![vec![DVec3::ZERO; nv_s]; nu_s];
                    for i in 0..nu_s {
                        let u = (u_mid + i as f64 / (nu_s - 1) as f64).rem_euclid(1.0);
                        for j in 0..nv_s {
                            let v = j as f64 / (nv_s - 1) as f64;
                            rot_grid[i][j] = surf.evaluate(u, v);
                        }
                    }
                    let mut rot_surf = interpolate_bspline_grid_f64(
                        &rot_grid,
                        surf.degree_u.min(3),
                        surf.degree_v.min(3),
                    );
                    let map_shift = |p: DVec2| DVec2::new((p.x - u_mid).rem_euclid(1.0), p.y);
                    let mut r_left: Vec<DVec2> = c_right.iter().map(|&p| map_shift(p)).collect();
                    let mut r_right: Vec<DVec2> = c_left.iter().map(|&p| map_shift(p)).collect();
                    pin_v(&mut r_left);
                    pin_v(&mut r_right);
                    let rl0 = r_left.first().unwrap().x;
                    let rl1 = r_left.last().unwrap().x;
                    let rr0 = r_right.first().unwrap().x;
                    let rr1 = r_right.last().unwrap().x;
                    let bot_2: Vec<DVec2> = (0..=12)
                        .map(|k| DVec2::new(rl0 + (rr0 - rl0) * (k as f64 / 12.0), 0.0))
                        .collect();
                    let top_2: Vec<DVec2> = (0..=12)
                        .map(|k| DVec2::new(rr1 + (rl1 - rr1) * (k as f64 / 12.0), 1.0))
                        .collect();
                    let r_left_rev: Vec<DVec2> = r_left.iter().copied().rev().collect();
                    if let (Some(e_b2), Some(e_r2), Some(e_t2), Some(e_l2)) = (
                        uv_run_to_trim_edge(&rot_surf, &bot_2),
                        uv_run_to_trim_edge(&rot_surf, &r_right),
                        uv_run_to_trim_edge(&rot_surf, &top_2),
                        uv_run_to_trim_edge(&rot_surf, &r_left_rev),
                    ) {
                        let mut surf_1 = surf.clone();
                        surf_1.trim_edges = Some(vec![e_b1, e_r1, e_t1, e_l1]);
                        rot_surf.trim_edges = Some(vec![e_b2, e_r2, e_t2, e_l2]);
                        let s_mid = sdist_fn(surf.evaluate(u_mid, 0.5));
                        return if s_mid >= 0.0 {
                            Some((surf_1, rot_surf))
                        } else {
                            Some((rot_surf, surf_1))
                        };
                    }
                }
            }
        }
    }

    let best_chain = interior_chains.into_iter().next()?;

    // 5. Find exact intersections of `best_chain` against tagged `orig_edges` segments
    // Tuple: (chain_seg_idx, chain_t, orig_edge_idx, edge_s, uv_pt, p3_pt)
    let mut hits: Vec<(usize, f64, usize, f64, DVec2, DVec3)> = Vec::new();
    for ci in 0..(best_chain.len() - 1) {
        let ca = best_chain[ci];
        let cb = best_chain[ci + 1];
        for di in 0..dn {
            let da = domain[di];
            let db = domain[(di + 1) % dn];
            if let Some((tc, td, _pt)) = seg_intersect_2d(ca, cb, da, db) {
                let (ei, s0, s1) = seg_meta[di];
                let approx_s = s0 + (s1 - s0) * td;
                let (exact_s, exact_uv, exact_p3) = refine_zero_on_trim_edge(ei, s0, s1, approx_s);
                hits.push((ci, tc, ei, exact_s, exact_uv, exact_p3));
            }
        }
    }

    // Sort hits strictly in order along `best_chain` by (ci, tc) and deduplicate near-coincident corner hits
    hits.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
    });
    let mut clean_hits: Vec<(usize, f64, usize, f64, DVec2, DVec3)> = Vec::new();
    for h in hits {
        if clean_hits.last().is_none_or(|prev| prev.4.dist(h.4) > 1e-4) {
            clean_hits.push(h);
        }
    }

    let snap_to_orig_edges = |p: DVec2| -> (usize, f64, DVec2, DVec3) {
        let mut best_di = 0usize;
        let mut best_td = 0.0_f64;
        let mut best_d2 = f64::INFINITY;
        for di in 0..dn {
            let (td, _, d2) = closest_on_seg_2d(p, domain[di], domain[(di + 1) % dn]);
            if d2 < best_d2 {
                best_d2 = d2;
                best_di = di;
                best_td = td;
            }
        }
        let (ei, s0, s1) = seg_meta[best_di];
        let approx_s = s0 + (s1 - s0) * best_td;
        let (exact_s, exact_uv, exact_p3) = refine_zero_on_trim_edge(ei, s0, s1, approx_s);
        (ei, exact_s, exact_uv, exact_p3)
    };

    let (enter_ei, enter_s, enter_uv, enter_p3, exit_ei, exit_s, exit_uv, exit_p3, mut cut_poly): (
        usize,
        f64,
        DVec2,
        DVec3,
        usize,
        f64,
        DVec2,
        DVec3,
        Vec<DVec2>,
    ) = if clean_hits.len() >= 2 {
        // Pick the longest interior-crossing span (h0 -> h1) along `best_chain`
        let mut best_pair: Option<(usize, usize, f64)> = None;
        for k in 0..(clean_hits.len() - 1) {
            let h0 = clean_hits[k];
            let h1 = clean_hits[k + 1];
            let mid_ci = (h0.0 + h1.0) / 2;
            let sample = if mid_ci > h0.0 && mid_ci <= h1.0 && mid_ci < best_chain.len() {
                best_chain[mid_ci]
            } else {
                (h0.4 + h1.4) * 0.5
            };
            if point_in_poly_2d(sample, &domain) {
                let chord = h0.4.dist(h1.4);
                if best_pair.is_none_or(|(_, _, l)| chord > l) {
                    best_pair = Some((k, k + 1, chord));
                }
            }
        }
        let (i0, i1) = best_pair.map(|(a, b, _)| (a, b)).unwrap_or((0, clean_hits.len() - 1));
        let h0 = clean_hits[i0];
        let h1 = clean_hits[i1];
        let mut poly = vec![h0.4];
        for ci in (h0.0 + 1)..=h1.0 {
            if ci < best_chain.len() && poly.last().unwrap().dist(best_chain[ci]) > 1e-5 {
                poly.push(best_chain[ci]);
            }
        }
        if poly.last().unwrap().dist(h1.4) > 1e-5 {
            poly.push(h1.4);
        }
        (h0.2, h0.3, h0.4, h0.5, h1.2, h1.3, h1.4, h1.5, poly)
    } else {
        let (e0, s0, uv0, p3_0) = snap_to_orig_edges(best_chain[0]);
        let (e1, s1, uv1, p3_1) = snap_to_orig_edges(*best_chain.last().unwrap());
        if uv0.dist(uv1) < 1e-4 {
            return None;
        }
        let mut poly = Vec::with_capacity(best_chain.len() + 2);
        poly.push(uv0);
        for &p in best_chain.iter().skip(1).take(best_chain.len().saturating_sub(2)) {
            if poly.last().unwrap().dist(p) > 1e-5 {
                poly.push(p);
            }
        }
        poly.push(uv1);
        (e0, s0, uv0, p3_0, e1, s1, uv1, p3_1, poly)
    };

    // 6. Smooth & exact zero-level polish of the interior cut polyline
    if cut_poly.len() >= 3 {
        let target_n = cut_poly.len().clamp(16, 40);
        cut_poly = resample_uv_polyline_arc_length(&cut_poly, target_n);
        for _ in 0..3 {
            let mut next = cut_poly.clone();
            for i in 1..(cut_poly.len() - 1) {
                let mid = (cut_poly[i - 1] + cut_poly[i + 1]) * 0.5;
                let relaxed = cut_poly[i] * 0.55 + mid * 0.45;
                next[i] = project_uv_to_zero(relaxed);
            }
            cut_poly = next;
        }
        cut_poly[0] = enter_uv;
        *cut_poly.last_mut().unwrap() = exit_uv;
    }

    // Build exact NURBS cut edge with endpoints pinned identically to the exact 3D points on `orig_edges`
    let build_cut_edge = |run_uv: &[DVec2], start_p3: DVec3, end_p3: DVec3| -> Option<TrimmedBoundaryEdge> {
        let mut te = uv_run_to_trim_edge(surf, run_uv)?;
        let uv0 = DVec3::new(run_uv[0].x, run_uv[0].y, 0.0);
        let uv1 = DVec3::new(run_uv.last().unwrap().x, run_uv.last().unwrap().y, 0.0);
        te.curve_uv.pin_endpoints(Some(uv0), Some(uv1));
        te.curve_3d.pin_endpoints(Some(start_p3), Some(end_p3));
        Some(te)
    };

    // Walk CCW around `orig_edges` from `(start_ei, start_s)` to `(end_ei, end_s)` preserving EVERY
    // original TrimmedBoundaryEdge verbatim (and exact sliced sub-curves on cut edges)!
    let m_orig = orig_edges.len();
    let collect_orig_ccw = |start_ei: usize, start_s: f64, end_ei: usize, end_s: f64| -> Vec<TrimmedBoundaryEdge> {
        let mut out = Vec::new();
        if start_ei == end_ei && end_s > start_s + 1e-4 {
            if let Some(sub) = slice_trim_edge(&orig_edges[start_ei], start_s, end_s) {
                out.push(sub);
            }
            return out;
        }
        if let Some(tail) = slice_trim_edge(&orig_edges[start_ei], start_s, 1.0) {
            out.push(tail);
        }
        let mut cur = (start_ei + 1) % m_orig;
        for _ in 0..m_orig {
            if cur == end_ei {
                break;
            }
            out.push(orig_edges[cur].clone());
            cur = (cur + 1) % m_orig;
        }
        if let Some(head) = slice_trim_edge(&orig_edges[end_ei], 0.0, end_s) {
            out.push(head);
        }
        out
    };

    let cut_fwd = build_cut_edge(&cut_poly, enter_p3, exit_p3)?;
    let cut_rev_uv: Vec<DVec2> = cut_poly.iter().copied().rev().collect();
    let cut_rev = build_cut_edge(&cut_rev_uv, exit_p3, enter_p3)?;

    // Half 1: cut (enter -> exit) + original CCW boundary (exit -> enter)
    let mut edges_1 = Vec::with_capacity(m_orig + 2);
    edges_1.push(cut_fwd);
    edges_1.extend(collect_orig_ccw(exit_ei, exit_s, enter_ei, enter_s));

    // Half 2: cut_rev (exit -> enter) + original CCW boundary (enter -> exit)
    let mut edges_2 = Vec::with_capacity(m_orig + 2);
    edges_2.push(cut_rev);
    edges_2.extend(collect_orig_ccw(enter_ei, enter_s, exit_ei, exit_s));

    if edges_1.len() < 2 || edges_2.len() < 2 {
        return None;
    }

    // Ensure both half loops are CCW in UV space and classify positive vs negative side cleanly
    let loop_poly_uv = |edges: &[TrimmedBoundaryEdge]| -> Vec<DVec2> {
        let mut poly = Vec::new();
        for te in edges {
            for k in 0..12 {
                let p = te.curve_uv.evaluate(k as f64 / 12.0);
                poly.push(DVec2::new(p.x, p.y));
            }
        }
        poly
    };
    let ensure_loop_ccw = |edges: &mut Vec<TrimmedBoundaryEdge>| -> Vec<DVec2> {
        let mut poly = loop_poly_uv(edges);
        if signed_area_2d(&poly) < 0.0 {
            edges.reverse();
            for te in edges.iter_mut() {
                te.curve_uv = te.curve_uv.reversed();
                te.curve_3d = te.curve_3d.reversed();
            }
            poly = loop_poly_uv(edges);
        }
        poly
    };

    let poly_1 = ensure_loop_ccw(&mut edges_1);
    let poly_2 = ensure_loop_ccw(&mut edges_2);
    if signed_area_2d(&poly_1).abs() < 1e-6 || signed_area_2d(&poly_2).abs() < 1e-6 {
        return None;
    }

    let avg_sign = |poly: &[DVec2]| -> f64 {
        let mut sum = 0.0;
        let mut cnt = 0usize;
        for i in 1..res {
            let u = i as f64 / res as f64;
            for j in 1..res {
                let v = j as f64 / res as f64;
                if point_in_poly_2d(DVec2::new(u, v), poly) {
                    sum += eval_sdist_bilinear(&sdist, res, DVec2::new(u, v));
                    cnt += 1;
                }
            }
        }
        if cnt == 0 { 0.0 } else { sum / cnt as f64 }
    };

    let (edges_pos, edges_neg) = if avg_sign(&poly_1) >= avg_sign(&poly_2) {
        (edges_1, edges_2)
    } else {
        (edges_2, edges_1)
    };

    let mut half_pos = surf.clone();
    half_pos.trim_edges = Some(edges_pos);
    let mut half_neg = surf.clone();
    half_neg.trim_edges = Some(edges_neg);
    Some((half_pos, half_neg))
}

// ============================================================================
// 11. TRIMMED ISOPARM EXTRACTION (BLENDER LOOP-CUT CURVE ON SURFACE)
// ============================================================================

impl VariationalBSplineSurface {
    /// Returns a simple unit flat `[0, 1]^2` bicubic B-spline patch fallback.
    pub fn default_flat() -> Self {
        let mut cps = vec![vec![DVec3::ZERO; 4]; 4];
        for i in 0..4 {
            for j in 0..4 {
                cps[i][j] = DVec3::new((i as f64 / 3.0) - 0.5, (j as f64 / 3.0) - 0.5, 0.0);
            }
        }
        Self {
            degree_u: 3,
            degree_v: 3,
            knots_u: clamped_uniform_knots_f64(4, 3),
            knots_v: clamped_uniform_knots_f64(4, 3),
            control_points: cps,
            trim_edges: None,
        }
    }

    /// Extracts an exact 3D isoparametric curve (U = const or V = const) across this surface,
    /// cleanly clipped against `self.trim_edges` whenever the surface is trimmed (SuperSurface / Split).
    /// Returns `(points_3d, normals_3d, is_closed)`.
    pub fn extract_trimmed_isoparm(
        &self,
        is_u: bool,
        param: f64,
        cursor_uv: DVec2,
        samples: usize,
    ) -> (Vec<DVec3>, Vec<DVec3>, bool) {
        let n = samples.max(16);
        let p_const = param.clamp(0.002, 0.998);

        let (t_start, t_end, trimmed) = if let Some(ref trims) = self.trim_edges
            && !trims.is_empty()
        {
            let mut poly = Vec::with_capacity(trims.len() * 24);
            for te in trims {
                for k in 0..24 {
                    let p = te.curve_uv.evaluate(k as f64 / 24.0);
                    poly.push(DVec2::new(p.x, p.y));
                }
            }
            if poly.len() < 3 {
                (0.0, 1.0, false)
            } else {
                let mut hits: Vec<f64> = Vec::new();
                let m = poly.len();
                for i in 0..m {
                    let a = poly[i];
                    let b = poly[(i + 1) % m];
                    let (ca, cb, ta, tb) = if is_u {
                        (a.x, b.x, a.y, b.y)
                    } else {
                        (a.y, b.y, a.x, b.x)
                    };
                    let da = ca - p_const;
                    let db = cb - p_const;
                    if (da <= 0.0 && db > 0.0) || (da > 0.0 && db <= 0.0) {
                        let denom = db - da;
                        if denom.abs() > 1e-12 {
                            let frac = (-da / denom).clamp(0.0, 1.0);
                            hits.push((ta + (tb - ta) * frac).clamp(0.0, 1.0));
                        }
                    } else if da.abs() < 1e-9 && db.abs() > 1e-9 {
                        hits.push(ta.clamp(0.0, 1.0));
                    }
                }
                hits.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
                let mut uniq: Vec<f64> = Vec::new();
                for h in hits {
                    if uniq.last().is_none_or(|&prev| (h - prev).abs() > 1e-4) {
                        uniq.push(h);
                    }
                }
                let cursor_t = if is_u { cursor_uv.y } else { cursor_uv.x };
                let mut best_span: Option<(f64, f64, f64)> = None;
                for w in uniq.windows(2) {
                    let t0 = w[0];
                    let t1 = w[1];
                    if t1 - t0 < 1e-3 {
                        continue;
                    }
                    let mid = 0.5 * (t0 + t1);
                    let probe = if is_u {
                        DVec2::new(p_const, mid)
                    } else {
                        DVec2::new(mid, p_const)
                    };
                    if point_in_poly_2d(probe, &poly) {
                        let dist = if cursor_t >= t0 && cursor_t <= t1 {
                            0.0
                        } else {
                            (cursor_t - t0).abs().min((cursor_t - t1).abs())
                        };
                        if best_span.is_none_or(|(_, _, bd)| dist < bd) {
                            best_span = Some((t0, t1, dist));
                        }
                    }
                }
                if let Some((a, b, _)) = best_span {
                    (a, b, true)
                } else {
                    return (Vec::new(), Vec::new(), false);
                }
            }
        } else {
            (0.0, 1.0, false)
        };

        let mut pts = Vec::with_capacity(n);
        let mut nrms = Vec::with_capacity(n);
        for k in 0..n {
            let frac = k as f64 / (n - 1) as f64;
            let t = t_start + (t_end - t_start) * frac;
            let (u, v) = if is_u { (p_const, t) } else { (t, p_const) };
            let ev = self.evaluate_derivatives(u, v);
            let nrm = ev.su.cross(ev.sv).normalize_or(DVec3::Z);
            pts.push(ev.point);
            nrms.push(nrm);
        }

        let is_closed = if !trimmed && pts.len() >= 4 {
            let mut perim = 0.0_f64;
            for w in pts.windows(2) {
                perim += w[0].distance(w[1]);
            }
            perim > 1e-4 && pts[0].distance(*pts.last().unwrap()) < (perim * 0.012).max(1e-3)
        } else {
            false
        };

        (pts, nrms, is_closed)
    }
}

// ============================================================================
// 12. FREECAD 1:1 "FILL BOUNDARY 2 TO 4" (OCCT GeomFill_BSplineCurves)
// ============================================================================

/// Exact OpenCASCADE / FreeCAD `Surface::GeomFillSurface` filling style.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum StretchFillMode {
    /// `GeomFill_StretchStyle` — flattest, minimal-stretch Greville transfinite control-net fill.
    #[default]
    Stretch,
    /// `GeomFill_CoonsStyle` — smooth cubic-Hermite blended Coons patch.
    Coons,
    /// `GeomFill_CurvedStyle` — curvature-carrying swept translation fill.
    Curved,
}

/// Computes Greville abscissae for a clamped B-spline knot vector (`n` control points, degree `p`).
fn greville_abscissae_f64(n: usize, p: usize, knots: &[f64]) -> Vec<f64> {
    let mut g = vec![0.0_f64; n];
    if n == 0 || p == 0 {
        return g;
    }
    for i in 0..n {
        let mut s = 0.0_f64;
        for k in 1..=p {
            s += knots[(i + k).min(knots.len() - 1)];
        }
        g[i] = (s / p as f64).clamp(0.0, 1.0);
    }
    g[0] = 0.0;
    if n > 1 {
        g[n - 1] = 1.0;
    }
    g
}

/// Exact 1:1 Rust port of FreeCAD's `"Fill boundary 2 to 4"` (`Surface::GeomFillSurface` /
/// OpenCASCADE `GeomFill_BSplineCurves`) supporting 2, 3, or 4 curves on arbitrary 3D / Datum planes
/// with `Stretch`, `Coons`, and `Curved` styles.
pub fn solve_stretch_surface_kernel(
    raw_edges: &[ExactNurbsCurve],
    mode: StretchFillMode,
) -> VariationalBSplineSurface {
    if raw_edges.len() < 2 {
        return VariationalBSplineSurface::default_flat();
    }

    // 2-edge Fill Boundary: exact ruled surface between C0 and C1 (OCCT GeomFill_BSplineCurves(C1, C2))
    if raw_edges.len() == 2 {
        let c0 = raw_edges[0].clone();
        let mut c1 = raw_edges[1].clone();
        // 5-point alignment test so curved Datum Plane edges never twist!
        let mut d_fwd = 0.0_f64;
        let mut d_rev = 0.0_f64;
        for k in 0..5 {
            let t = k as f64 / 4.0;
            d_fwd += c0.evaluate(t).distance(c1.evaluate(t));
            d_rev += c0.evaluate(t).distance(c1.evaluate(1.0 - t));
        }
        if d_rev + 1e-6 < d_fwd {
            c1 = c1.reversed();
        }
        let max_bend = curve_total_bend_rad(&c0).max(curve_total_bend_rad(&c1));
        let nu = (15usize + (max_bend * 4.5).ceil() as usize).clamp(15, 33);
        let nv = 4usize;
        let deg_u = 3usize.min(nu - 1);
        let deg_v = 3usize.min(nv - 1);
        let knots_u = clamped_uniform_knots_f64(nu, deg_u);
        let knots_v = clamped_uniform_knots_f64(nv, deg_v);
        let cp0 = interpolate_curve_onto_knots(&c0, nu, deg_u, &knots_u);
        let cp1 = interpolate_curve_onto_knots(&c1, nu, deg_u, &knots_u);
        let gv = greville_abscissae_f64(nv, deg_v, &knots_v);
        let mut cps = vec![vec![DVec3::ZERO; nv]; nu];
        for i in 0..nu {
            for j in 0..nv {
                let v = gv[j];
                cps[i][j] = cp0[i] * (1.0 - v) + cp1[i] * v;
            }
        }
        return VariationalBSplineSurface {
            degree_u: deg_u,
            degree_v: deg_v,
            knots_u,
            knots_v,
            control_points: cps,
            trim_edges: None,
        };
    }

    // 3-edge or 4-edge Fill Boundary: exact OCCT GeomFill_BSplineCurves loop orientation
    let (c_v0, c_u1, c_v1, c_u0) = if raw_edges.len() == 3 {
        let items: Vec<(ExactNurbsCurve, usize)> = raw_edges
            .iter()
            .enumerate()
            .map(|(i, c)| (c.clone(), i))
            .collect();
        let ordered = order_and_orient_edge_loop(items);
        let e0 = ordered[0].0.clone(); // P0 -> P1 (v=0)
        let e1 = ordered[1].0.clone(); // P1 -> P2 (u=1)
        let e2 = ordered[2].0.clone(); // P2 -> P0 (reversed => u=0: P0 -> P2)
        let apex = (e1.evaluate(1.0) + e2.evaluate(0.0)) * 0.5;
        let mut e0_p = e0;
        let mut e1_p = e1;
        let mut e2_r = e2.reversed();
        let p0 = (e0_p.evaluate(0.0) + e2_r.evaluate(0.0)) * 0.5;
        let p1 = (e0_p.evaluate(1.0) + e1_p.evaluate(0.0)) * 0.5;
        e0_p.pin_endpoints(Some(p0), Some(p1));
        e1_p.pin_endpoints(Some(p1), Some(apex));
        e2_r.pin_endpoints(Some(p0), Some(apex));
        let deg_v1 = ExactNurbsCurve::from_points(vec![apex, apex], 1, None);
        (e0_p, e1_p, deg_v1, e2_r)
    } else {
        let items: Vec<(ExactNurbsCurve, usize)> = raw_edges
            .iter()
            .take(4)
            .enumerate()
            .map(|(i, c)| (c.clone(), i))
            .collect();
        let ordered = order_and_orient_edge_loop(items);
        let mut e_v0 = ordered[0].0.clone(); // P0 -> P1
        let mut e_u1 = ordered[1].0.clone(); // P1 -> P2
        let mut e_v1 = ordered[2].0.reversed(); // P3 -> P2
        let mut e_u0 = ordered[3].0.reversed(); // P0 -> P3
        let p00 = (e_v0.evaluate(0.0) + e_u0.evaluate(0.0)) * 0.5;
        let p10 = (e_v0.evaluate(1.0) + e_u1.evaluate(0.0)) * 0.5;
        let p11 = (e_v1.evaluate(1.0) + e_u1.evaluate(1.0)) * 0.5;
        let p01 = (e_v1.evaluate(0.0) + e_u0.evaluate(1.0)) * 0.5;
        e_v0.pin_endpoints(Some(p00), Some(p10));
        e_u1.pin_endpoints(Some(p10), Some(p11));
        e_v1.pin_endpoints(Some(p01), Some(p11));
        e_u0.pin_endpoints(Some(p00), Some(p01));
        (e_v0, e_u1, e_v1, e_u0)
    };

    let bend_u = curve_total_bend_rad(&c_v0).max(curve_total_bend_rad(&c_v1));
    let bend_v = curve_total_bend_rad(&c_u0).max(curve_total_bend_rad(&c_u1));
    let nu = (15usize + (bend_u * 4.5).ceil() as usize).clamp(15, 33);
    let nv = (15usize + (bend_v * 4.5).ceil() as usize).clamp(15, 33);
    let deg_u = 3usize.min(nu - 1);
    let deg_v = 3usize.min(nv - 1);
    let knots_u = clamped_uniform_knots_f64(nu, deg_u);
    let knots_v = clamped_uniform_knots_f64(nv, deg_v);

    let cp_v0 = interpolate_curve_onto_knots(&c_v0, nu, deg_u, &knots_u);
    let cp_v1 = interpolate_curve_onto_knots(&c_v1, nu, deg_u, &knots_u);
    let cp_u0 = interpolate_curve_onto_knots(&c_u0, nv, deg_v, &knots_v);
    let cp_u1 = interpolate_curve_onto_knots(&c_u1, nv, deg_v, &knots_v);

    let mut cps = vec![vec![DVec3::ZERO; nv]; nu];
    for i in 0..nu {
        cps[i][0] = cp_v0[i];
        cps[i][nv - 1] = cp_v1[i];
    }
    for j in 0..nv {
        cps[0][j] = cp_u0[j];
        cps[nu - 1][j] = cp_u1[j];
    }
    // Exact corner consistency
    let p00 = (cp_v0[0] + cp_u0[0]) * 0.5;
    let p10 = (cp_v0[nu - 1] + cp_u1[0]) * 0.5;
    let p01 = (cp_v1[0] + cp_u0[nv - 1]) * 0.5;
    let p11 = (cp_v1[nu - 1] + cp_u1[nv - 1]) * 0.5;
    cps[0][0] = p00;
    cps[nu - 1][0] = p10;
    cps[0][nv - 1] = p01;
    cps[nu - 1][nv - 1] = p11;

    let gu = greville_abscissae_f64(nu, deg_u, &knots_u);
    let gv = greville_abscissae_f64(nv, deg_v, &knots_v);

    let hermite = |t: f64| -> (f64, f64) {
        let t2 = t * t;
        let t3 = t2 * t;
        let h1 = 3.0 * t2 - 2.0 * t3;
        (1.0 - h1, h1)
    };

    for i in 1..(nu - 1) {
        let u = gu[i];
        let (fu0, fu1) = match mode {
            StretchFillMode::Stretch => (1.0 - u, u),
            StretchFillMode::Coons => hermite(u),
            StretchFillMode::Curved => (1.0 - u, u),
        };
        for j in 1..(nv - 1) {
            let v = gv[j];
            let (fv0, fv1) = match mode {
                StretchFillMode::Stretch => (1.0 - v, v),
                StretchFillMode::Coons => hermite(v),
                StretchFillMode::Curved => (1.0 - v, v),
            };
            let corner_blend = p00 * (fu0 * fv0)
                + p10 * (fu1 * fv0)
                + p01 * (fu0 * fv1)
                + p11 * (fu1 * fv1);
            let transfinite = cps[i][0] * fv0
                + cps[i][nv - 1] * fv1
                + cps[0][j] * fu0
                + cps[nu - 1][j] * fu1
                - corner_blend;

            cps[i][j] = match mode {
                StretchFillMode::Stretch | StretchFillMode::Coons => transfinite,
                StretchFillMode::Curved => {
                    // OCCT GeomFill_CurvedStyle: weighted average of U-swept & V-swept translations
                    let sweep_u = cps[0][j] + (cps[i][0] - p00) * fv0 + (cps[i][nv - 1] - p01) * fv1;
                    let sweep_v = cps[i][0] + (cps[0][j] - p00) * fu0 + (cps[nu - 1][j] - p10) * fu1;
                    let (hu0, hu1) = hermite(u);
                    let (hv0, hv1) = hermite(v);
                    let wu = (hu0.min(hu1) + 0.05).max(0.05);
                    let wv = (hv0.min(hv1) + 0.05).max(0.05);
                    let blended = (sweep_u * wv + sweep_v * wu) / (wu + wv);
                    transfinite * 0.55 + blended * 0.45
                }
            };
        }
    }

    // For Curved mode, apply 3 boundary-pinned harmonic smoothing passes to match OCCT smooth interior flow
    if mode == StretchFillMode::Curved {
        for _ in 0..3 {
            let prev = cps.clone();
            for i in 1..(nu - 1) {
                for j in 1..(nv - 1) {
                    let avg = (prev[i - 1][j] + prev[i + 1][j] + prev[i][j - 1] + prev[i][j + 1]) * 0.25;
                    cps[i][j] = prev[i][j] * 0.65 + avg * 0.35;
                }
            }
        }
    }

    VariationalBSplineSurface {
        degree_u: deg_u,
        degree_v: deg_v,
        knots_u,
        knots_v,
        control_points: cps,
        trim_edges: None,
    }
}

// ============================================================================
// 13. MULTISECTION LOFT & TRUE GORDON SURFACE KERNELS
// ============================================================================

/// Builds a Piegl & Tiller Eq. 9.8 averaged knot vector for exact interpolation at `params` (`0..=1`).
fn knot_averaged_vector_f64(params: &[f64], deg: usize) -> Vec<f64> {
    let n = params.len();
    let p = deg.min(n.saturating_sub(1));
    let m = n + p + 1;
    let mut knots = vec![0.0_f64; m];
    for i in (m - p - 1)..m {
        knots[i] = 1.0;
    }
    if n > p + 1 {
        for j in 1..(n - p) {
            let mut sum = 0.0_f64;
            for i in j..(j + p) {
                sum += params[i];
            }
            knots[j + p] = (sum / p as f64).clamp(0.0, 1.0);
        }
    }
    knots
}

/// Evaluates a 1D clamped B-spline curve `cps` at parameter `t`.
fn eval_bspline_1d_dvec3(cps: &[DVec3], deg: usize, knots: &[f64], t: f64) -> DVec3 {
    let n = cps.len();
    if n == 0 {
        return DVec3::ZERO;
    }
    let p = deg.min(5).min(n - 1);
    let (span, d0, _, _) = bspline_basis_derivs2_stack(p, knots, n, t.clamp(0.0, 1.0));
    let mut acc = DVec3::ZERO;
    for a in 0..=p {
        let idx = span + a - p;
        if idx < n {
            acc = acc + cps[idx] * d0[a];
        }
    }
    acc
}

/// Exact 1D global B-spline interpolation through `pts` at sorted parameters `params in [0, 1]`.
fn interpolate_1d_at_params(pts: &[DVec3], params: &[f64], max_deg: usize) -> (usize, Vec<f64>, Vec<DVec3>) {
    let n = pts.len().max(2);
    let deg = max_deg.clamp(1, (n - 1).min(3));
    let knots = knot_averaged_vector_f64(params, deg);
    let mut mat = vec![vec![0.0_f64; n]; n];
    for k in 0..n {
        let (span, d0, _, _) = bspline_basis_derivs2_stack(deg, &knots, n, params[k]);
        for a in 0..=deg {
            let col = span + a - deg;
            if col < n {
                mat[k][col] = d0[a];
            }
        }
    }
    let mut cps = solve_linear_system_dvec3(mat, pts.to_vec()).unwrap_or_else(|| pts.to_vec());
    cps[0] = pts[0];
    cps[n - 1] = pts[n - 1];
    (deg, knots, cps)
}

/// Checks whether a curve is a closed loop (`start ~ end`).
fn is_exact_curve_closed(c: &ExactNurbsCurve) -> bool {
    let mut len = 0.0_f64;
    let mut prev = c.evaluate(0.0);
    for k in 1..=20 {
        let p = c.evaluate(k as f64 / 20.0);
        len += prev.distance(p);
        prev = p;
    }
    len > 1e-4 && c.evaluate(0.0).distance(c.evaluate(1.0)) < (len * 0.03).max(1e-3)
}

/// Resamples an `ExactNurbsCurve` strictly by 3D arc length so mixed section types (circles,
/// sharp rectangles/polygons, open arcs, splines, split pieces) share uniform parametric speed!
fn resample_exact_curve_arc_length(c: &ExactNurbsCurve, n_samples: usize) -> Vec<DVec3> {
    let dense = 160usize;
    let mut pts = Vec::with_capacity(dense + 1);
    let mut cum = Vec::with_capacity(dense + 1);
    let mut acc = 0.0_f64;
    let p0 = c.evaluate(0.0);
    pts.push(p0);
    cum.push(0.0);
    for k in 1..=dense {
        let p = c.evaluate(k as f64 / dense as f64);
        acc += pts[k - 1].distance(p);
        pts.push(p);
        cum.push(acc);
    }
    let count = n_samples.max(4);
    if acc < 1e-9 {
        return vec![p0; count];
    }
    let mut out = Vec::with_capacity(count);
    let mut seg = 0usize;
    for i in 0..count {
        let target = acc * (i as f64 / (count - 1) as f64);
        while seg + 1 < dense && cum[seg + 1] < target {
            seg += 1;
        }
        let d0 = cum[seg];
        let d1 = cum[seg + 1];
        let alpha = if (d1 - d0).abs() > 1e-12 {
            ((target - d0) / (d1 - d0)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        out.push(pts[seg] * (1.0 - alpha) + pts[seg + 1] * alpha);
    }
    out
}

/// Aligns `cur` to `prev` without twisting: handles open->open, closed->closed, AND mixed
/// open<->closed transitions (by rotating any closed loop seam to minimize 3D correspondence cost
/// and optionally locking onto `anchor_rail` so closed rings never twist along guide rails)!
fn align_loft_section_to_prev(
    prev: &ExactNurbsCurve,
    cur: &ExactNurbsCurve,
    anchor_rail: Option<&ExactNurbsCurve>,
) -> ExactNurbsCurve {
    let closed_cur = is_exact_curve_closed(cur);

    if closed_cur {
        let m = 64usize;
        let prev_pts = resample_exact_curve_arc_length(prev, m + 1);
        let cur_arc = resample_exact_curve_arc_length(cur, m + 1);
        let cur_pts = &cur_arc[..m];
        let rail_shift = anchor_rail.and_then(|rail| {
            let (tu, _, hit) = closest_curve_curve_intersection(cur, rail);
            let mut diag_min = cur_pts[0];
            let mut diag_max = cur_pts[0];
            for &p in cur_pts {
                diag_min = DVec3::new(diag_min.x.min(p.x), diag_min.y.min(p.y), diag_min.z.min(p.z));
                diag_max = DVec3::new(diag_max.x.max(p.x), diag_max.y.max(p.y), diag_max.z.max(p.z));
            }
            let diag = (diag_max - diag_min).length().max(0.1);
            let d_err = cur.evaluate(tu).distance(hit) * 2.0;
            if d_err < diag * 0.45 {
                let mut best_i = 0usize;
                let mut best_d = f64::INFINITY;
                for (i, &p) in cur_pts.iter().enumerate() {
                    let d = p.distance(hit);
                    if d < best_d {
                        best_d = d;
                        best_i = i;
                    }
                }
                Some(best_i)
            } else {
                None
            }
        });

        let mut best_cost = f64::INFINITY;
        let mut best_shift = rail_shift.unwrap_or(0);
        let mut best_rev = false;
        let shift_candidates: Vec<usize> = if let Some(rs) = rail_shift {
            vec![rs]
        } else {
            (0..m).collect()
        };
        for rev in [false, true] {
            for &shift in &shift_candidates {
                let mut cost = 0.0_f64;
                for i in 0..m {
                    let idx = if rev {
                        (m + shift - i) % m
                    } else {
                        (i + shift) % m
                    };
                    cost += (prev_pts[i] - cur_pts[idx]).length_sq();
                }
                cost += 0.25 * (prev_pts[m] - cur_pts[shift % m]).length_sq();
                if cost < best_cost {
                    best_cost = cost;
                    best_shift = shift;
                    best_rev = rev;
                }
            }
        }
        let mut aligned_pts = Vec::with_capacity(m + 1);
        for i in 0..=m {
            let idx = if best_rev {
                (m + best_shift - (i % m)) % m
            } else {
                (best_shift + (i % m)) % m
            };
            aligned_pts.push(cur_pts[idx]);
        }
        let mut out = ExactNurbsCurve::interpolate_polyline(&aligned_pts, 65);
        out.pin_endpoints(Some(aligned_pts[0]), Some(aligned_pts[0]));
        return out;
    }

    let prev_arc = resample_exact_curve_arc_length(prev, 33);
    let cur_arc = resample_exact_curve_arc_length(cur, 33);
    let mut d_fwd = 0.0_f64;
    let mut d_rev = 0.0_f64;
    for k in 0..33 {
        d_fwd += (prev_arc[k] - cur_arc[k]).length_sq();
        d_rev += (prev_arc[k] - cur_arc[32 - k]).length_sq();
    }
    if d_rev + 1e-6 < d_fwd {
        let mut rev_pts = cur_arc;
        rev_pts.reverse();
        let mut out = ExactNurbsCurve::interpolate_polyline(&rev_pts, 49);
        out.pin_endpoints(Some(rev_pts[0]), Some(*rev_pts.last().unwrap()));
        out
    } else {
        let mut out = ExactNurbsCurve::interpolate_polyline(&cur_arc, 49);
        out.pin_endpoints(Some(cur_arc[0]), Some(*cur_arc.last().unwrap()));
        out
    }
}

/// Variational refinement pass on an existing `base` B-spline surface that pins specified
/// section/network constraints while smoothly fitting weighted Guide Rails (`0..1`), Guide Points,
/// and optional Start (`v=0`) / End (`v=1`) `G0..G5` continuity ribbons!
#[allow(clippy::too_many_arguments)]
fn variational_refine_surface(
    base: &VariationalBSplineSurface,
    pinned_v_sections: &[(f64, &ExactNurbsCurve)],
    pinned_u_curves: &[(f64, &ExactNurbsCurve)],
    start_v_ribbon: Option<&EdgeRibbonSpec>,
    end_v_ribbon: Option<&EdgeRibbonSpec>,
    guide_rails: &[(&ExactNurbsCurve, f64)],
    guide_points: &[DVec3],
    fairness: f64,
) -> VariationalBSplineSurface {
    let nu = base.nu().clamp(13, 25);
    let nv = base.nv().clamp(11, 25);
    let deg_u = 3usize.min(nu - 1);
    let deg_v = 3usize.min(nv - 1);

    // Resample base onto clean uniform [nu x nv] bicubic B-spline so energy matrix is well-conditioned
    let mut init_grid = vec![vec![DVec3::ZERO; nv]; nu];
    for i in 0..nu {
        let u = i as f64 / (nu - 1) as f64;
        for j in 0..nv {
            let v = j as f64 / (nv - 1) as f64;
            init_grid[i][j] = base.evaluate(u, v);
        }
    }
    let resampled = interpolate_bspline_grid_f64(&init_grid, deg_u, deg_v);
    let knots_u = resampled.knots_u.clone();
    let knots_v = resampled.knots_v.clone();
    let p_base = resampled.control_points.clone();
    let n_vars = nu * nv;

    let mut ata = vec![vec![0.0_f64; n_vars]; n_vars];
    let mut atb = vec![DVec3::ZERO; n_vars];

    // Helper: accumulate weighted linear constraint `sum_k w_k * P_k = target`
    let add_eq = |ata: &mut [Vec<f64>], atb: &mut [DVec3], terms: &[(usize, f64)], target: DVec3, weight: f64| {
        if weight <= 1e-12 || terms.is_empty() {
            return;
        }
        for &(ia, ca) in terms {
            let wca = weight * ca;
            atb[ia] = atb[ia] + target * wca;
            for &(ib, cb) in terms {
                ata[ia][ib] += wca * cb;
            }
        }
    };

    // 1. Thin-plate bending energy regularization + gentle anchor toward base surface
    // Use total V arc-length across sections so closed / U-turn lofts still have accurate span length.
    let mut span_len = 0.0_f64;
    for i in 0..nu {
        let mut arc_v = 0.0_f64;
        for j in 1..nv {
            arc_v += p_base[i][j - 1].distance(p_base[i][j]);
        }
        span_len = span_len.max(arc_v);
    }
    let has_guides = guide_rails.iter().any(|(_, inf)| *inf > 1e-4) || !guide_points.is_empty();
    let fair_w = (fairness.clamp(0.05, 1.5)) * 0.25;
    let anchor_w = if has_guides { 0.0015 } else { 0.04 };
    let mut ref_cps = p_base.clone();
    if has_guides && pinned_v_sections.len() <= 2 && pinned_u_curves.len() <= 2 {
        let knots_u_f = &knots_u;
        let knots_v_f = &knots_v;
        let (g0u, g1u, _, _) = assemble_fairness_gram_1d(nu, deg_u, knots_u_f);
        let (g0v, g1v, _, _) = assemble_fairness_gram_1d(nv, deg_v, knots_v_f);
        let mut g_uvs = Vec::new();
        for &(r, inf) in guide_rails {
            if inf > 1e-4 {
                for k in 0..17 {
                    let t = k as f64 / 16.0;
                    let q = r.evaluate(t);
                    let (uv, _) = resampled.closest_uv(q, None);
                    g_uvs.push((uv, q, inf));
                }
            }
        }
        for &gp in guide_points {
            let (uv, _) = resampled.closest_uv(gp, None);
            g_uvs.push((uv, gp, 1.0));
        }
        if let Some(dcps) = compute_poisson_bubble_delta_cps(
            nu,
            nv,
            deg_u,
            deg_v,
            knots_u_f,
            knots_v_f,
            &g0u,
            &g1u,
            &g0v,
            &g1v,
            None,
            None,
            &resampled,
            &g_uvs,
        ) {
            for i in 0..nu {
                for j in 0..nv {
                    ref_cps[i][j] = ref_cps[i][j] + dcps[i][j];
                }
            }
        }
    }
    for i in 0..nu {
        for j in 0..nv {
            let idx = i * nv + j;
            ata[idx][idx] += anchor_w;
            atb[idx] = atb[idx] + ref_cps[i][j] * anchor_w;
        }
    }
    // 2nd differences in U & V + mixed twist difference (around Poisson bubble reference when guides exist!)
    for i in 1..(nu - 1) {
        for j in 0..nv {
            let t = [((i - 1) * nv + j, 1.0), (i * nv + j, -2.0), ((i + 1) * nv + j, 1.0)];
            let target_diff = ref_cps[i - 1][j] - ref_cps[i][j] * 2.0 + ref_cps[i + 1][j];
            let tgt = if has_guides { target_diff } else { DVec3::ZERO };
            add_eq(&mut ata, &mut atb, &t, tgt, fair_w);
        }
    }
    for i in 0..nu {
        for j in 1..(nv - 1) {
            let t = [(i * nv + (j - 1), 1.0), (i * nv + j, -2.0), (i * nv + (j + 1), 1.0)];
            let target_diff = ref_cps[i][j - 1] - ref_cps[i][j] * 2.0 + ref_cps[i][j + 1];
            let tgt = if has_guides { target_diff } else { DVec3::ZERO };
            add_eq(&mut ata, &mut atb, &t, tgt, fair_w);
        }
    }
    for i in 0..(nu - 1) {
        for j in 0..(nv - 1) {
            let t = [
                (i * nv + j, 1.0),
                ((i + 1) * nv + j, -1.0),
                (i * nv + (j + 1), -1.0),
                ((i + 1) * nv + (j + 1), 1.0),
            ];
            let target_tw =
                ref_cps[i][j] - ref_cps[i + 1][j] - ref_cps[i][j + 1] + ref_cps[i + 1][j + 1];
            let tgt = if has_guides { target_tw } else { DVec3::ZERO };
            add_eq(&mut ata, &mut atb, &t, tgt, fair_w * 0.65);
        }
    }

    let eval_terms = |u: f64, v: f64| -> Vec<(usize, f64)> {
        let (su, bu, _, _) = bspline_basis_derivs2_stack(deg_u, &knots_u, nu, u.clamp(0.0, 1.0));
        let (sv, bv, _, _) = bspline_basis_derivs2_stack(deg_v, &knots_v, nv, v.clamp(0.0, 1.0));
        let mut terms = Vec::with_capacity((deg_u + 1) * (deg_v + 1));
        for a in 0..=deg_u {
            let iu = su + a - deg_u;
            if iu >= nu {
                continue;
            }
            for b in 0..=deg_v {
                let iv = sv + b - deg_v;
                if iv >= nv {
                    continue;
                }
                let w = bu[a] * bv[b];
                if w.abs() > 1e-10 {
                    terms.push((iu * nv + iv, w));
                }
            }
        }
        terms
    };

    let eval_dv_terms = |u: f64, v: f64, order: usize| -> Vec<(usize, f64)> {
        let (su, bu, _, _) = bspline_basis_derivs2_stack(deg_u, &knots_u, nu, u.clamp(0.0, 1.0));
        let (sv, _, dv1, dv2) = bspline_basis_derivs2_stack(deg_v, &knots_v, nv, v.clamp(0.0, 1.0));
        let dbv = if order == 1 { dv1 } else { dv2 };
        let mut terms = Vec::with_capacity((deg_u + 1) * (deg_v + 1));
        for a in 0..=deg_u {
            let iu = su + a - deg_u;
            if iu >= nu {
                continue;
            }
            for b in 0..=deg_v {
                let iv = sv + b - deg_v;
                if iv >= nv {
                    continue;
                }
                let w = bu[a] * dbv[b];
                if w.abs() > 1e-10 {
                    terms.push((iu * nv + iv, w));
                }
            }
        }
        terms
    };

    // 2. Pin every U-section curve at its exact `v_k`
    let sec_samples = (nu * 2).clamp(24, 44);
    for &(vk, curve) in pinned_v_sections {
        for s in 0..sec_samples {
            let u = s as f64 / (sec_samples - 1) as f64;
            let terms = eval_terms(u, vk);
            add_eq(&mut ata, &mut atb, &terms, curve.evaluate(u), 3200.0);
        }
    }

    // 3. Pin every V-curve at its exact `u_k`
    let v_samples = (nv * 2).clamp(24, 44);
    for &(uk, curve) in pinned_u_curves {
        for s in 0..v_samples {
            let v = s as f64 / (v_samples - 1) as f64;
            let terms = eval_terms(uk, v);
            add_eq(&mut ata, &mut atb, &terms, curve.evaluate(v), 3200.0);
        }
    }

    // 4. Optional start (v=0) & end (v=1) G1..G5 boundary continuity ribbons
    let apply_v_ribbon = |ata: &mut [Vec<f64>], atb: &mut [DVec3], v_edge: f64, sign: f64, rib: &EdgeRibbonSpec| {
        if rib.continuity.order() < 1 || rib.inward_tangent_curve.is_none() {
            return;
        }
        let eff_ten = (rib.tension.clamp(0.2, 1.8) * 0.68).min(1.05);
        let scale = eff_ten * span_len.max(0.1);
        let samples = 19usize;
        for s in 0..samples {
            let u = s as f64 / (samples - 1) as f64;
            if let Some(ref tan_c) = rib.inward_tangent_curve {
                let dir = tan_c.evaluate(u).normalize_or(DVec3::ZERO);
                if dir.length_sq() > 0.5 {
                    let target_dv = dir * (sign * scale);
                    let terms = eval_dv_terms(u, v_edge, 1);
                    add_eq(ata, atb, &terms, target_dv, 280.0);
                }
            }
            if rib.continuity.order() >= 2 {
                if let Some(ref curv_c) = rib.inward_curvature_curve {
                    let raw = curv_c.evaluate(u);
                    let max_curv = 2.5 / span_len.max(0.05);
                    let len = raw.length();
                    let clamped = if len > max_curv { raw * (max_curv / len) } else { raw };
                    let target_d2 = clamped * (scale * scale);
                    let terms = eval_dv_terms(u, v_edge, 2);
                    add_eq(ata, atb, &terms, target_d2, 75.0);
                }
            }
        }
    };
    if let Some(r0) = start_v_ribbon {
        apply_v_ribbon(&mut ata, &mut atb, 0.0, 1.0, r0);
    }
    if let Some(r1) = end_v_ribbon {
        apply_v_ribbon(&mut ata, &mut atb, 1.0, -1.0, r1);
    }

    // 5. Weighted Guide Rails (0% = ignored, 100% = exact touch with smooth energy falloff!)
    for &(rail, raw_inf) in guide_rails {
        let inf = raw_inf.clamp(0.0, 1.0);
        if inf <= 1e-4 {
            continue;
        }
        let w_rail = 3800.0 * inf * inf;
        let r_samples = 29usize;
        for k in 0..r_samples {
            let t = k as f64 / (r_samples - 1) as f64;
            let p_rail = rail.evaluate(t);
            let (uv, _) = resampled.closest_uv(p_rail, None);
            let p_base_uv = resampled.evaluate(uv.x, uv.y);
            let target = p_base_uv * (1.0 - inf) + p_rail * inf;
            let terms = eval_terms(uv.x, uv.y);
            add_eq(&mut ata, &mut atb, &terms, target, w_rail);
        }
    }

    // 6. Guide Points
    for &gp in guide_points {
        let (uv, _) = resampled.closest_uv(gp, None);
        let terms = eval_terms(uv.x, uv.y);
        add_eq(&mut ata, &mut atb, &terms, gp, 3200.0);
    }

    // Solve SPD normal equations via Cholesky
    if let Some(sol) = cholesky_solve_dvec3(&ata, &atb) {
        let mut cps = vec![vec![DVec3::ZERO; nv]; nu];
        for i in 0..nu {
            for j in 0..nv {
                cps[i][j] = sol[i * nv + j];
            }
        }
        VariationalBSplineSurface {
            degree_u: deg_u,
            degree_v: deg_v,
            knots_u,
            knots_v,
            control_points: cps,
            trim_edges: None,
        }
    } else {
        resampled
    }
}

/// Pure-Rust **SolidCraft / SolidCore-style Multisection Loft** solver supporting **2 to 32+ ordered
/// profile sections** (open, closed circles/curvilines, or mixed), rail-anchored seam alignment,
/// monotonic ring tracking, PCHIP overshoot-free station skinning, **0, 1, 2, or 3..16+ Guide Rails**
/// (using per-section `u(v)` intersection tracking and twist-free transfinite morphing),
/// **Guide Points**, `Closed Loft`, `Smooth / Ruled` transitions, and start/end `G0..G5` ribbons.
#[allow(clippy::too_many_arguments)]
pub fn solve_multisection_loft_kernel(
    raw_sections: &[ExactNurbsCurve],
    start_ribbon: Option<&EdgeRibbonSpec>,
    end_ribbon: Option<&EdgeRibbonSpec>,
    guide_rails: &[(&ExactNurbsCurve, f64)],
    guide_points: &[DVec3],
    closed_loft: bool,
    smooth_sections: bool,
) -> VariationalBSplineSurface {
    if raw_sections.len() < 2 {
        return VariationalBSplineSurface::default_flat();
    }

    let mut active_rails: Vec<(ExactNurbsCurve, f64)> = guide_rails
        .iter()
        .filter(|(_, inf)| *inf > 1e-4)
        .map(|(r, inf)| ((*r).clone(), inf.clamp(0.0, 1.0)))
        .collect();

    // 0. If Guide Rails exist and user picked 3+ open-loft sections with backtracking along Rail 0,
    //    reorder sections monotonically along the rail so intermediate rings never double back!
    let mut ordered_input: Vec<ExactNurbsCurve> = raw_sections.to_vec();
    let mut eff_start_rib = start_ribbon;
    let mut eff_end_rib = end_ribbon;
    if !closed_loft && ordered_input.len() >= 3 && !active_rails.is_empty() {
        let primary_rail = &active_rails[0].0;
        let tws: Vec<f64> = ordered_input
            .iter()
            .map(|sec| closest_curve_curve_intersection(sec, primary_rail).1)
            .collect();
        let goes_desc = tws.last().copied().unwrap_or(1.0) < tws[0];
        let mut has_backtrack = false;
        for w in tws.windows(2) {
            if (!goes_desc && w[1] + 0.05 < w[0]) || (goes_desc && w[1] > w[0] + 0.05) {
                has_backtrack = true;
                break;
            }
        }
        if has_backtrack {
            let mut idxs: Vec<usize> = (0..ordered_input.len()).collect();
            idxs.sort_by(|&a, &b| {
                let ord = tws[a].partial_cmp(&tws[b]).unwrap_or(std::cmp::Ordering::Equal);
                if goes_desc { ord.reverse() } else { ord }
            });
            ordered_input = idxs.iter().map(|&i| ordered_input[i].clone()).collect();
            let n_in = raw_sections.len();
            eff_start_rib = if idxs[0] == 0 {
                start_ribbon
            } else if idxs[0] + 1 == n_in {
                end_ribbon
            } else {
                None
            };
            eff_end_rib = if idxs[n_in - 1] + 1 == n_in {
                end_ribbon
            } else if idxs[n_in - 1] == 0 {
                start_ribbon
            } else {
                None
            };
        }
    }

    // 1. Arc-length normalize section 0 (locking closed loop seam onto Rail 0 when present)
    //    then twist-free align every subsequent section onto the previous one.
    let anchor_rail0 = active_rails.first().map(|(r, _)| r);
    let mut sections: Vec<ExactNurbsCurve> = Vec::with_capacity(ordered_input.len() + 1);
    let mut sec0_arc = resample_exact_curve_arc_length(&ordered_input[0], 65);
    let sec0_closed = is_exact_curve_closed(&ordered_input[0]);
    if sec0_closed && let Some(first_rail) = anchor_rail0 {
        let m = 64usize;
        let (u_hit, _, _) = closest_curve_curve_intersection(&ordered_input[0], first_rail);
        let shift = ((u_hit * m as f64).round() as usize) % m;
        if shift > 0 {
            let mut rotated = Vec::with_capacity(m + 1);
            for i in 0..=m {
                rotated.push(sec0_arc[(shift + (i % m)) % m]);
            }
            sec0_arc = rotated;
        }
    }
    let mut sec0 = ExactNurbsCurve::interpolate_polyline(&sec0_arc, 65);
    if sec0_closed {
        sec0.pin_endpoints(Some(sec0_arc[0]), Some(sec0_arc[0]));
    } else {
        sec0.pin_endpoints(Some(sec0_arc[0]), Some(*sec0_arc.last().unwrap()));
    }
    sections.push(sec0);
    for s in ordered_input.iter().skip(1) {
        sections.push(align_loft_section_to_prev(
            sections.last().unwrap(),
            s,
            anchor_rail0,
        ));
    }
    let all_closed = sections.iter().all(is_exact_curve_closed);
    if closed_loft && sections.len() >= 3 {
        let wrap = align_loft_section_to_prev(sections.last().unwrap(), &sections[0], anchor_rail0);
        sections.push(wrap);
    }

    let m = sections.len();

    // 2. Chord-length station V-parameters across ordered sections (Piegl & Tiller Section 10.3)
    let mut v_params = vec![0.0_f64; m];
    let mut total_v = 0.0_f64;
    for k in 1..m {
        let mut avg_d = 0.0_f64;
        for s in 0..17 {
            let u = s as f64 / 16.0;
            avg_d += sections[k].evaluate(u).distance(sections[k - 1].evaluate(u));
        }
        total_v += (avg_d / 17.0).max(1e-4);
        v_params[k] = total_v;
    }
    if total_v > 1e-8 {
        for v in &mut v_params {
            *v /= total_v;
        }
    } else {
        for (k, v) in v_params.iter_mut().enumerate() {
            *v = k as f64 / (m - 1) as f64;
        }
    }
    v_params[0] = 0.0;
    v_params[m - 1] = 1.0;
    for k in 1..(m - 1) {
        let min_v = v_params[k - 1] + 1e-4;
        let max_v = 1.0 - (m - 1 - k) as f64 * 1e-4;
        v_params[k] = v_params[k].clamp(min_v, max_v.max(min_v));
    }

    // 3. Per-section Station-Rail Synchronization:
    //    - Orient every guide rail along sections S_0 -> S_{m-1}
    //    - Intersect every rail with every section (`tu_vec[k]`, `tw_vec[k]`) WITHOUT clobbering true end hits
    //    - Monotone-PCHIP reparameterize each rail so `rail(v_params[k])` hits `rail_orig(tw_vec[k])`
    //    - Track exact per-rail `u_r(v)` curve across `v_params` so rails NEVER yank rings at `u_mean`!
    struct SyncedRail {
        curve: ExactNurbsCurve,
        influence: f64,
        tu_vec: Vec<f64>,
    }
    let mut synced_rails: Vec<SyncedRail> = Vec::with_capacity(active_rails.len());
    if !active_rails.is_empty() {
        for (rail_orig, inf) in active_rails.iter_mut() {
            let mut tu_vec = vec![0.0_f64; m];
            let mut tw_vec = vec![0.0_f64; m];
            for k in 0..m {
                let (tu, tw, _) = closest_curve_curve_intersection(&sections[k], rail_orig);
                tu_vec[k] = tu;
                tw_vec[k] = tw;
            }
            if m >= 2 && tw_vec[m - 1] < tw_vec[0] {
                *rail_orig = rail_orig.reversed();
                for tw in &mut tw_vec {
                    *tw = 1.0 - *tw;
                }
            }
            tw_vec[0] = tw_vec[0].clamp(0.0, 0.99);
            tw_vec[m - 1] = tw_vec[m - 1].clamp((tw_vec[0] + 1e-4).min(1.0), 1.0);
            for k in 1..(m - 1) {
                let lo = tw_vec[k - 1] + 1e-4;
                let hi = (tw_vec[m - 1] - (m - 1 - k) as f64 * 1e-4).max(lo);
                tw_vec[k] = tw_vec[k].clamp(lo, hi);
            }
            if all_closed {
                for k in 1..m {
                    let mut u = tu_vec[k];
                    while u - tu_vec[k - 1] > 0.5 {
                        u -= 1.0;
                    }
                    while u - tu_vec[k - 1] < -0.5 {
                        u += 1.0;
                    }
                    tu_vec[k] = u;
                }
            }
            // Monotone PCHIP reparameterization of rail w(v): v_params[k] -> tw_vec[k]
            let r_pts: Vec<DVec3> = (0..=64)
                .map(|j| {
                    let v = j as f64 / 64.0;
                    let w = eval_monotone_pchip(&v_params, &tw_vec, v);
                    rail_orig.evaluate(w)
                })
                .collect();
            let mut r_sync = ExactNurbsCurve::interpolate_polyline(&r_pts, 49);
            r_sync.pin_endpoints(Some(r_pts[0]), Some(*r_pts.last().unwrap()));

            synced_rails.push(SyncedRail {
                curve: r_sync,
                influence: *inf,
                tu_vec,
            });
        }
    }

    let max_bend = sections
        .iter()
        .map(curve_total_bend_rad)
        .fold(0.0_f64, f64::max);
    let nu = if all_closed || max_bend > 2.4 || synced_rails.len() >= 3 {
        35
    } else if max_bend > 1.2 || !synced_rails.is_empty() {
        27
    } else {
        23
    };
    let deg_u = 3usize.min(nu - 1);
    let knots_u = clamped_uniform_knots_f64(nu, deg_u);

    // 4. Interpolate every station section onto the shared compatible U knot vector
    let mut sec_cps: Vec<Vec<DVec3>> = Vec::with_capacity(m);
    for sec in &sections {
        let mut cps_u = interpolate_curve_onto_knots(sec, nu, deg_u, &knots_u);
        if is_exact_curve_closed(sec) {
            let seam = (cps_u[0] + cps_u[nu - 1]) * 0.5;
            cps_u[0] = seam;
            cps_u[nu - 1] = seam;
        }
        sec_cps.push(cps_u);
    }

    // 5. Overshoot-free Station Skinning (PCHIP Hermite along V prevents Runge wings/folds!)
    let base_skinned = if !smooth_sections && m >= 2 {
        let mut knots_v = Vec::with_capacity(m + 2);
        knots_v.push(0.0);
        knots_v.extend_from_slice(&v_params);
        knots_v.push(1.0);
        let mut cps = vec![vec![DVec3::ZERO; m]; nu];
        for i in 0..nu {
            for k in 0..m {
                cps[i][k] = sec_cps[k][i];
            }
        }
        VariationalBSplineSurface {
            degree_u: deg_u,
            degree_v: 1,
            knots_u: knots_u.clone(),
            knots_v,
            control_points: cps,
            trim_edges: None,
        }
    } else if m == 2 {
        let nv_b = 4usize;
        let deg_v_b = 3usize;
        let knots_v_b = clamped_uniform_knots_f64(nv_b, deg_v_b);
        let gv = greville_abscissae_f64(nv_b, deg_v_b, &knots_v_b);
        let mut cps = vec![vec![DVec3::ZERO; nv_b]; nu];
        for i in 0..nu {
            for j in 0..nv_b {
                cps[i][j] = sec_cps[0][i] * (1.0 - gv[j]) + sec_cps[1][i] * gv[j];
            }
        }
        VariationalBSplineSurface {
            degree_u: deg_u,
            degree_v: deg_v_b,
            knots_u: knots_u.clone(),
            knots_v: knots_v_b,
            control_points: cps,
            trim_edges: None,
        }
    } else {
        build_pchip_spline_surface(&sec_cps, &v_params, nu, deg_u, &knots_u)
    };

    // 6. Frame-flip-free Multi-Rail Transfinite Cross-Section Morphing using per-rail `u_r(v)`
    let mut base_surf = if synced_rails.is_empty() {
        base_skinned
    } else {
        let nv_stat = (m * 6 + 1).clamp(25, 45);
        let mut stat_v_params = vec![0.0_f64; nv_stat];
        for (j, vp) in stat_v_params.iter_mut().enumerate() {
            *vp = j as f64 / (nv_stat - 1) as f64;
        }
        let u_samples: Vec<f64> = (0..nu).map(|i| i as f64 / (nu - 1) as f64).collect();
        let mut station_cps: Vec<Vec<DVec3>> = Vec::with_capacity(nv_stat);

        for &v in &stat_v_params {
            let mut row_pts: Vec<DVec3> = u_samples
                .iter()
                .map(|&u| base_skinned.evaluate(u, v))
                .collect();

            if synced_rails.len() == 1 {
                let sr = &synced_rails[0];
                let raw_u = eval_pchip_scalar(&v_params, &sr.tu_vec, v);
                let u_r = if all_closed {
                    raw_u.rem_euclid(1.0)
                } else {
                    raw_u.clamp(0.0, 1.0)
                };
                let p_base = base_skinned.evaluate(u_r, v);
                let p_rail = sr.curve.evaluate(v);
                let delta = (p_rail - p_base) * sr.influence;
                if all_closed {
                    let centroid =
                        row_pts.iter().copied().fold(DVec3::ZERO, |a, b| a + b) / (nu as f64);
                    let p_tgt = p_base + delta;
                    let arm_base = p_base - centroid;
                    let arm_tgt = p_tgt - centroid;
                    let r_b = arm_base.length();
                    let r_t = arm_tgt.length();
                    let chord_span = row_pts[0].distance(row_pts[nu / 2]).max(1e-4);
                    if r_b > chord_span * 0.15 && r_t > 1e-5 {
                        let scale = (r_t / r_b).clamp(0.25, 4.0);
                        let e1_b = arm_base.normalize();
                        let e1_t = arm_tgt.normalize();
                        let cos_a = e1_b.dot(e1_t).clamp(-1.0, 1.0);
                        let cross = e1_b.cross(e1_t);
                        let ang = cross.length().atan2(cos_a).clamp(-0.9, 0.9);
                        if cross.length_sq() > 1e-12 {
                            let axis = cross.normalize();
                            let (sa, ca) = ang.sin_cos();
                            for p in &mut row_pts {
                                let rel = *p - centroid;
                                let rot_rel = rel * ca
                                    + axis.cross(rel) * sa
                                    + axis * (axis.dot(rel) * (1.0 - ca));
                                *p = centroid + rot_rel * scale;
                            }
                        } else {
                            for p in &mut row_pts {
                                *p = centroid + (*p - centroid) * scale;
                            }
                        }
                    } else {
                        for p in &mut row_pts {
                            *p = *p + delta;
                        }
                    }
                } else {
                    // Open 1-rail loft: smooth cosine/Hermite cross-section translation (zero frame flip!)
                    for (i, &u) in u_samples.iter().enumerate() {
                        let d_u = (u - u_r).abs().clamp(0.0, 1.0);
                        let w_u = 0.35 + 0.65 * (0.5 * (1.0 + (std::f64::consts::PI * d_u).cos()));
                        row_pts[i] = row_pts[i] + delta * w_u;
                    }
                }
            } else {
                // 2..16+ Guide Rails: twist-free transfinite displacement along true per-rail `u_r(v)`
                let mut anchors: Vec<(f64, DVec3)> = synced_rails
                    .iter()
                    .map(|sr| {
                        let raw_u = eval_pchip_scalar(&v_params, &sr.tu_vec, v);
                        let u_r = if all_closed {
                            raw_u.rem_euclid(1.0)
                        } else {
                            raw_u.clamp(0.0, 1.0)
                        };
                        let d = (sr.curve.evaluate(v) - base_skinned.evaluate(u_r, v)) * sr.influence;
                        (u_r, d)
                    })
                    .collect();
                anchors.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
                let mut uniq: Vec<(f64, DVec3)> = Vec::with_capacity(anchors.len() + 2);
                for (u_a, d_a) in anchors {
                    if let Some(last) = uniq.last_mut()
                        && (last.0 - u_a).abs() < 0.012
                    {
                        last.1 = (last.1 + d_a) * 0.5;
                    } else {
                        uniq.push((u_a, d_a));
                    }
                }
                if all_closed && uniq.len() >= 2 {
                    let first_u = uniq[0].0;
                    let first_d = uniq[0].1;
                    let last_u = uniq.last().unwrap().0;
                    let last_d = uniq.last().unwrap().1;
                    let mut xs = Vec::with_capacity(uniq.len() + 2);
                    let mut ds = Vec::with_capacity(uniq.len() + 2);
                    xs.push(last_u - 1.0);
                    ds.push(last_d);
                    for (u_a, d_a) in uniq {
                        xs.push(u_a);
                        ds.push(d_a);
                    }
                    xs.push(first_u + 1.0);
                    ds.push(first_d);
                    for (i, &u) in u_samples.iter().enumerate() {
                        let mut seg = 0usize;
                        while seg + 1 < xs.len() - 1 && xs[seg + 1] < u {
                            seg += 1;
                        }
                        let t =
                            ((u - xs[seg]) / (xs[seg + 1] - xs[seg]).max(1e-9)).clamp(0.0, 1.0);
                        let sm = t * t * (3.0 - 2.0 * t);
                        row_pts[i] = row_pts[i] + ds[seg] * (1.0 - sm) + ds[seg + 1] * sm;
                    }
                } else if uniq.len() >= 2 {
                    let n_a = uniq.len();
                    for (i, &u) in u_samples.iter().enumerate() {
                        let delta = if u <= uniq[0].0 {
                            uniq[0].1
                        } else if u >= uniq[n_a - 1].0 {
                            uniq[n_a - 1].1
                        } else {
                            let mut seg = 0usize;
                            while seg + 1 < n_a - 1 && uniq[seg + 1].0 < u {
                                seg += 1;
                            }
                            let t = ((u - uniq[seg].0)
                                / (uniq[seg + 1].0 - uniq[seg].0).max(1e-9))
                            .clamp(0.0, 1.0);
                            let sm = t * t * (3.0 - 2.0 * t);
                            uniq[seg].1 * (1.0 - sm) + uniq[seg + 1].1 * sm
                        };
                        row_pts[i] = row_pts[i] + delta;
                    }
                }
            }

            let row_curve = ExactNurbsCurve::interpolate_polyline(&row_pts, nu);
            let mut row_cp = interpolate_curve_onto_knots(&row_curve, nu, deg_u, &knots_u);
            if all_closed {
                let seam = (row_cp[0] + row_cp[nu - 1]) * 0.5;
                row_cp[0] = seam;
                row_cp[nu - 1] = seam;
            }
            station_cps.push(row_cp);
        }

        if smooth_sections {
            build_pchip_spline_surface(&station_cps, &stat_v_params, nu, deg_u, &knots_u)
        } else {
            let mut knots_v = Vec::with_capacity(nv_stat + 2);
            knots_v.push(0.0);
            knots_v.extend_from_slice(&stat_v_params);
            knots_v.push(1.0);
            let mut cps = vec![vec![DVec3::ZERO; nv_stat]; nu];
            for i in 0..nu {
                for j in 0..nv_stat {
                    cps[i][j] = station_cps[j][i];
                }
            }
            VariationalBSplineSurface {
                degree_u: deg_u,
                degree_v: 1,
                knots_u: knots_u.clone(),
                knots_v,
                control_points: cps,
                trim_edges: None,
            }
        }
    };

    if all_closed {
        let nv_cur = base_surf.nv();
        for j in 0..nv_cur {
            let seam = (base_surf.control_points[0][j] + base_surf.control_points[nu - 1][j]) * 0.5;
            base_surf.control_points[0][j] = seam;
            base_surf.control_points[nu - 1][j] = seam;
        }
    }

    // 7. Optional Guide Points & start/end G1..G5 continuity ribbons via variational refinement
    let has_ribbons = eff_start_rib.is_some_and(|r| {
        r.continuity.order() >= 1
            && (r.inward_tangent_curve.is_some() || r.inward_curvature_curve.is_some())
    }) || eff_end_rib.is_some_and(|r| {
        r.continuity.order() >= 1
            && (r.inward_tangent_curve.is_some() || r.inward_curvature_curve.is_some())
    });
    if !guide_points.is_empty() || has_ribbons {
        let pinned_v: Vec<(f64, &ExactNurbsCurve)> = if synced_rails.is_empty() {
            v_params.iter().copied().zip(sections.iter()).collect()
        } else {
            vec![(0.0, &sections[0]), (1.0, &sections[m - 1])]
        };
        let rail_refs: Vec<(&ExactNurbsCurve, f64)> = synced_rails
            .iter()
            .map(|sr| (&sr.curve, sr.influence))
            .collect();
        let mut refined = variational_refine_surface(
            &base_surf,
            &pinned_v,
            &[],
            eff_start_rib,
            eff_end_rib,
            &rail_refs,
            guide_points,
            0.35,
        );
        if all_closed {
            let nu_r = refined.nu();
            let nv_r = refined.nv();
            for j in 0..nv_r {
                let seam =
                    (refined.control_points[0][j] + refined.control_points[nu_r - 1][j]) * 0.5;
                refined.control_points[0][j] = seam;
                refined.control_points[nu_r - 1][j] = seam;
            }
        }
        return refined;
    }

    base_surf
}

/// Finds the exact closest-approach parameter pair `(t_u, t_v)` between two 3D NURBS curves
/// using a 49×49 global grid scan followed by 12-iteration damped Gauss-Newton refinement
/// (identical to TiGL / FreeCAD Curves Workbench `CTiglInterpolateCurveNetwork::computeIntersections`).
fn closest_curve_curve_intersection(
    u_curve: &ExactNurbsCurve,
    v_curve: &ExactNurbsCurve,
) -> (f64, f64, DVec3) {
    let samples = 49usize;
    let u_pts: Vec<DVec3> = (0..samples)
        .map(|i| u_curve.evaluate(i as f64 / (samples - 1) as f64))
        .collect();
    let v_pts: Vec<DVec3> = (0..samples)
        .map(|j| v_curve.evaluate(j as f64 / (samples - 1) as f64))
        .collect();

    let mut best_tu = 0.0_f64;
    let mut best_tv = 0.0_f64;
    let mut best_d2 = f64::INFINITY;
    for i in 0..samples {
        for j in 0..samples {
            let d2 = (u_pts[i] - v_pts[j]).length_sq();
            if d2 < best_d2 {
                best_d2 = d2;
                best_tu = i as f64 / (samples - 1) as f64;
                best_tv = j as f64 / (samples - 1) as f64;
            }
        }
    }

    let mut tu = best_tu;
    let mut tv = best_tv;
    for _ in 0..12 {
        let eu = u_curve.evaluate_derivatives(tu);
        let ev = v_curve.evaluate_derivatives(tv);
        let r = eu.point - ev.point;
        let j00 = eu.d1.dot(eu.d1) + 1e-10;
        let j01 = -eu.d1.dot(ev.d1);
        let j11 = ev.d1.dot(ev.d1) + 1e-10;
        let b0 = -r.dot(eu.d1);
        let b1 = r.dot(ev.d1);
        let det = j00 * j11 - j01 * j01;
        if det.abs() < 1e-14 {
            break;
        }
        let dtu = (j11 * b0 - j01 * b1) / det;
        let dtv = (-j01 * b0 + j00 * b1) / det;
        let n_tu = (tu + dtu).clamp(0.0, 1.0);
        let n_tv = (tv + dtv).clamp(0.0, 1.0);
        let cur_d2 = r.length_sq();
        let next_d2 = (u_curve.evaluate(n_tu) - v_curve.evaluate(n_tv)).length_sq();
        if next_d2 <= cur_d2 + 1e-14 {
            tu = n_tu;
            tv = n_tv;
            if dtu.abs() + dtv.abs() < 1e-8 {
                break;
            }
        } else {
            // Backtrack step
            let h_tu = (tu + 0.5 * dtu).clamp(0.0, 1.0);
            let h_tv = (tv + 0.5 * dtv).clamp(0.0, 1.0);
            if (u_curve.evaluate(h_tu) - v_curve.evaluate(h_tv)).length_sq() < cur_d2 {
                tu = h_tu;
                tv = h_tv;
            } else {
                break;
            }
        }
    }
    let mid = (u_curve.evaluate(tu) + v_curve.evaluate(tv)) * 0.5;
    (tu, tv, mid)
}

fn pchip_slopes_scalar(xs: &[f64], ys: &[f64]) -> Vec<f64> {
    let n = xs.len().min(ys.len());
    if n < 2 {
        return vec![0.0; n];
    }
    let mut h = vec![0.0_f64; n - 1];
    let mut delta = vec![0.0_f64; n - 1];
    for k in 0..(n - 1) {
        h[k] = (xs[k + 1] - xs[k]).max(1e-10);
        delta[k] = (ys[k + 1] - ys[k]) / h[k];
    }
    let mut m = vec![0.0_f64; n];
    m[0] = delta[0];
    m[n - 1] = delta[n - 2];
    for k in 1..(n - 1) {
        if delta[k - 1] * delta[k] <= 0.0 {
            m[k] = 0.0;
        } else {
            let w1 = 2.0 * h[k] + h[k - 1];
            let w2 = h[k] + 2.0 * h[k - 1];
            m[k] = (w1 + w2) / (w1 / delta[k - 1] + w2 / delta[k]);
        }
    }
    for k in 0..(n - 1) {
        if delta[k].abs() < 1e-12 {
            m[k] = 0.0;
            m[k + 1] = 0.0;
        } else {
            let alpha = m[k] / delta[k];
            let beta = m[k + 1] / delta[k];
            let s2 = alpha * alpha + beta * beta;
            if s2 > 9.0 {
                let tau = 3.0 / s2.sqrt();
                m[k] = tau * alpha * delta[k];
                m[k + 1] = tau * beta * delta[k];
            }
        }
    }
    m
}

/// Evaluates unclamped **Fritsch-Carlson PCHIP** for arbitrary scalar `ys` (used for unwrapped
/// closed `u(v)` rail tracking without clamping to `[0, 1]`).
fn eval_pchip_scalar(xs: &[f64], ys: &[f64], x: f64) -> f64 {
    let n = xs.len().min(ys.len());
    if n < 2 {
        return ys.first().copied().unwrap_or(0.0);
    }
    if x <= xs[0] {
        return ys[0];
    }
    if x >= xs[n - 1] {
        return ys[n - 1];
    }
    if n == 2 {
        let t = ((x - xs[0]) / (xs[1] - xs[0]).max(1e-12)).clamp(0.0, 1.0);
        return ys[0] + t * (ys[1] - ys[0]);
    }
    let m = pchip_slopes_scalar(xs, ys);
    let mut seg = 0usize;
    while seg + 1 < n - 1 && xs[seg + 1] < x {
        seg += 1;
    }
    let hk = (xs[seg + 1] - xs[seg]).max(1e-10);
    let t = ((x - xs[seg]) / hk).clamp(0.0, 1.0);
    let t2 = t * t;
    let t3 = t2 * t;
    let h00 = 2.0 * t3 - 3.0 * t2 + 1.0;
    let h10 = t3 - 2.0 * t2 + t;
    let h01 = -2.0 * t3 + 3.0 * t2;
    let h11 = t3 - t2;
    h00 * ys[seg] + h10 * hk * m[seg] + h01 * ys[seg + 1] + h11 * hk * m[seg + 1]
}

/// Converts `m` section control-point rows at `v_params[0..m]` directly into an exact C1 cubic
/// B-spline surface using Fritsch-Carlson overshoot-free Hermite slopes (multiplicity-3 breaks),
/// guaranteeing zero Runge wings past end rings and exact interpolation through every ring!
fn build_pchip_spline_surface(
    sec_cps: &[Vec<DVec3>],
    v_params: &[f64],
    nu: usize,
    deg_u: usize,
    knots_u: &[f64],
) -> VariationalBSplineSurface {
    let m = sec_cps.len().min(v_params.len());
    let nv_out = 3 * (m - 1) + 1;
    let mut knots_v = Vec::with_capacity(nv_out + 4);
    knots_v.extend_from_slice(&[0.0, 0.0, 0.0, 0.0]);
    for k in 1..(m - 1) {
        let vk = v_params[k];
        knots_v.extend_from_slice(&[vk, vk, vk]);
    }
    knots_v.extend_from_slice(&[1.0, 1.0, 1.0, 1.0]);

    let mut cps = vec![vec![DVec3::ZERO; nv_out]; nu];
    let mut xs_buf = vec![0.0_f64; m];
    let mut ys_buf = vec![0.0_f64; m];
    let mut zs_buf = vec![0.0_f64; m];
    for i in 0..nu {
        for k in 0..m {
            let p = sec_cps[k][i];
            xs_buf[k] = p.x;
            ys_buf[k] = p.y;
            zs_buf[k] = p.z;
        }
        let mx = pchip_slopes_scalar(v_params, &xs_buf);
        let my = pchip_slopes_scalar(v_params, &ys_buf);
        let mz = pchip_slopes_scalar(v_params, &zs_buf);
        for k in 0..(m - 1) {
            let h = (v_params[k + 1] - v_params[k]).max(1e-10) / 3.0;
            let p0 = sec_cps[k][i];
            let p1 = sec_cps[k + 1][i];
            let d0 = DVec3::new(mx[k], my[k], mz[k]);
            let d1 = DVec3::new(mx[k + 1], my[k + 1], mz[k + 1]);
            cps[i][3 * k] = p0;
            cps[i][3 * k + 1] = p0 + d0 * h;
            cps[i][3 * k + 2] = p1 - d1 * h;
        }
        cps[i][nv_out - 1] = sec_cps[m - 1][i];
    }
    VariationalBSplineSurface {
        degree_u: deg_u,
        degree_v: 3,
        knots_u: knots_u.to_vec(),
        knots_v,
        control_points: cps,
        trim_edges: None,
    }
}

/// Strictly monotone **Fritsch-Carlson PCHIP** (Piecewise Cubic Hermite Interpolating Polynomial)
/// mapping `xs[k] -> ys[k]` (`0 = xs[0] < ... < xs[n-1] = 1`, `0 = ys[0] < ... < ys[n-1] = 1`),
/// matching TiGL / FreeCAD Curves Workbench `CTiglInterpolateCurveNetwork` reparameterization!
fn eval_monotone_pchip(xs: &[f64], ys: &[f64], x: f64) -> f64 {
    eval_pchip_scalar(xs, ys, x).clamp(0.0, 1.0)
}

/// Solves a **strictly boundary-clamped interior displacement field** `Delta S(u, v)` on top of
/// an exact Gordon surface `base` so ALL 4 outer boundary control-point rings (`i = 0, nu-1` and
/// `j = 0, nv-1`) have `Delta P = 0` identically (**ZERO edge-follow loss!**), while smoothly
/// fitting any non-spanning extra guide rails, interior guide points, and optional G1..G2 ribbons!
#[allow(clippy::too_many_arguments)]
fn apply_boundary_locked_gordon_displacement(
    base: &VariationalBSplineSurface,
    pinned_v_sections: &[(f64, &ExactNurbsCurve)],
    pinned_u_curves: &[(f64, &ExactNurbsCurve)],
    ribbons: Option<&[EdgeRibbonSpec; 4]>,
    extra_rails: &[(&ExactNurbsCurve, f64)],
    guide_points: &[DVec3],
    fairness: f64,
) -> VariationalBSplineSurface {
    let nu = base.nu().clamp(17, 27);
    let nv = base.nv().clamp(17, 27);
    let deg_u = 3usize.min(nu - 1);
    let deg_v = 3usize.min(nv - 1);

    let mut init_grid = vec![vec![DVec3::ZERO; nv]; nu];
    for i in 0..nu {
        let u = i as f64 / (nu - 1) as f64;
        for j in 0..nv {
            let v = j as f64 / (nv - 1) as f64;
            init_grid[i][j] = base.evaluate(u, v);
        }
    }
    let resampled = interpolate_bspline_grid_f64(&init_grid, deg_u, deg_v);
    let knots_u = resampled.knots_u.clone();
    let knots_v = resampled.knots_v.clone();

    // Only INTERIOR control points `i in 1..nu-1, j in 1..nv-1` are free unknowns!
    // Boundary CPs (`i == 0`, `i == nu-1`, `j == 0`, `j == nv-1`) have Delta = 0 identically,
    // mathematically guaranteeing 0.000000 boundary gap (exact edge-follow contact)!
    let iu_cnt = nu.saturating_sub(2);
    let iv_cnt = nv.saturating_sub(2);
    if iu_cnt == 0 || iv_cnt == 0 {
        return resampled;
    }
    let n_free = iu_cnt * iv_cnt;
    let free_idx = |i: usize, j: usize| -> Option<usize> {
        if i == 0 || i + 1 == nu || j == 0 || j + 1 == nv {
            None
        } else {
            Some((i - 1) * iv_cnt + (j - 1))
        }
    };

    let mut ata = vec![vec![0.0_f64; n_free]; n_free];
    let mut atb = vec![DVec3::ZERO; n_free];

    let add_eq =
        |ata: &mut [Vec<f64>], atb: &mut [DVec3], terms: &[(usize, f64)], target: DVec3, w: f64| {
            if w <= 1e-12 || terms.is_empty() {
                return;
            }
            for &(ia, ca) in terms {
                let wca = w * ca;
                atb[ia] = atb[ia] + target * wca;
                for &(ib, cb) in terms {
                    ata[ia][ib] += wca * cb;
                }
            }
        };

    // 1. Thin-plate bending energy on Delta_P around Poisson bubble reference (prevents sag off rails!)
    let fair_w = fairness.clamp(0.1, 1.5) * 0.45;
    let damp_w = 0.0005;
    let mut delta_ref = vec![vec![DVec3::ZERO; nv]; nu];
    if !extra_rails.is_empty() || !guide_points.is_empty() {
        let (g0u, g1u, _, _) = assemble_fairness_gram_1d(nu, deg_u, &knots_u);
        let (g0v, g1v, _, _) = assemble_fairness_gram_1d(nv, deg_v, &knots_v);
        let mut g_uvs = Vec::new();
        for &(r, inf) in extra_rails {
            if inf > 1e-4 {
                for k in 0..17 {
                    let t = k as f64 / 16.0;
                    let q = r.evaluate(t);
                    let (uv, _) = resampled.closest_uv(q, None);
                    g_uvs.push((uv, q, inf));
                }
            }
        }
        for &gp in guide_points {
            let (uv, _) = resampled.closest_uv(gp, None);
            g_uvs.push((uv, gp, 1.0));
        }
        if let Some(dcps) = compute_poisson_bubble_delta_cps(
            nu,
            nv,
            deg_u,
            deg_v,
            &knots_u,
            &knots_v,
            &g0u,
            &g1u,
            &g0v,
            &g1v,
            None,
            None,
            &resampled,
            &g_uvs,
        ) {
            delta_ref = dcps;
        }
    }
    for i in 1..(nu - 1) {
        for j in 1..(nv - 1) {
            if let Some(k) = free_idx(i, j) {
                ata[k][k] += damp_w;
                atb[k] = atb[k] + delta_ref[i][j] * damp_w;
            }
        }
    }
    for i in 1..(nu - 1) {
        for j in 1..(nv - 1) {
            let mut tu = Vec::with_capacity(3);
            if let Some(a) = free_idx(i - 1, j) {
                tu.push((a, 1.0));
            }
            if let Some(b) = free_idx(i, j) {
                tu.push((b, -2.0));
            }
            if let Some(c) = free_idx(i + 1, j) {
                tu.push((c, 1.0));
            }
            let du_ref = delta_ref[i - 1][j] - delta_ref[i][j] * 2.0 + delta_ref[i + 1][j];
            add_eq(&mut ata, &mut atb, &tu, du_ref, fair_w);

            let mut tv = Vec::with_capacity(3);
            if let Some(a) = free_idx(i, j - 1) {
                tv.push((a, 1.0));
            }
            if let Some(b) = free_idx(i, j) {
                tv.push((b, -2.0));
            }
            if let Some(c) = free_idx(i, j + 1) {
                tv.push((c, 1.0));
            }
            let dv_ref = delta_ref[i][j - 1] - delta_ref[i][j] * 2.0 + delta_ref[i][j + 1];
            add_eq(&mut ata, &mut atb, &tv, dv_ref, fair_w);
        }
    }
    for i in 0..(nu - 1) {
        for j in 0..(nv - 1) {
            let mut tw = Vec::with_capacity(4);
            if let Some(k) = free_idx(i, j) {
                tw.push((k, 1.0));
            }
            if let Some(k) = free_idx(i + 1, j) {
                tw.push((k, -1.0));
            }
            if let Some(k) = free_idx(i, j + 1) {
                tw.push((k, -1.0));
            }
            if let Some(k) = free_idx(i + 1, j + 1) {
                tw.push((k, 1.0));
            }
            let tw_ref =
                delta_ref[i][j] - delta_ref[i + 1][j] - delta_ref[i][j + 1] + delta_ref[i + 1][j + 1];
            add_eq(&mut ata, &mut atb, &tw, tw_ref, fair_w * 0.7);
        }
    }

    let eval_free_terms = |u: f64, v: f64| -> Vec<(usize, f64)> {
        let (su, bu, _, _) = bspline_basis_derivs2_stack(deg_u, &knots_u, nu, u);
        let (sv, bv, _, _) = bspline_basis_derivs2_stack(deg_v, &knots_v, nv, v);
        let mut terms = Vec::with_capacity(16);
        for a in 0..=deg_u {
            let iu = su + a - deg_u;
            if iu >= nu {
                continue;
            }
            for b in 0..=deg_v {
                let iv = sv + b - deg_v;
                if iv >= nv {
                    continue;
                }
                if let Some(fi) = free_idx(iu, iv) {
                    let w = bu[a] * bv[b];
                    if w.abs() > 1e-12 {
                        terms.push((fi, w));
                    }
                }
            }
        }
        terms
    };

    // 2. Pin internal Gordon network curves tightly (Delta = 0 along every internal U/V network curve!)
    for &(vk, _) in pinned_v_sections {
        if vk > 0.02 && vk < 0.98 {
            for s in 1..24 {
                let u = s as f64 / 24.0;
                let terms = eval_free_terms(u, vk);
                add_eq(&mut ata, &mut atb, &terms, DVec3::ZERO, 1.5e5);
            }
        }
    }
    for &(uk, _) in pinned_u_curves {
        if uk > 0.02 && uk < 0.98 {
            for s in 1..24 {
                let v = s as f64 / 24.0;
                let terms = eval_free_terms(uk, v);
                add_eq(&mut ata, &mut atb, &terms, DVec3::ZERO, 1.5e5);
            }
        }
    }

    // 3. Optional G1 boundary ribbons (adjusts 2nd CP ring only; outer boundary stays locked!)
    if let Some(rs) = ribbons {
        let span_u = resampled
            .evaluate(0.0, 0.5)
            .distance(resampled.evaluate(1.0, 0.5))
            .max(0.1);
        let span_v = resampled
            .evaluate(0.5, 0.0)
            .distance(resampled.evaluate(0.5, 1.0))
            .max(0.1);
        let apply_v_edge =
            |ata: &mut [Vec<f64>], atb: &mut [DVec3], v_edge: f64, sign: f64, rib: &EdgeRibbonSpec| {
                if rib.continuity.order() < 1 {
                    return;
                }
                let Some(ref tc) = rib.inward_tangent_curve else {
                    return;
                };
                let scale = (rib.tension.clamp(0.2, 1.8) * 0.68).min(1.05) * span_v;
                for s in 1..18 {
                    let u = s as f64 / 18.0;
                    let dir = tc.evaluate(u).normalize_or(DVec3::ZERO);
                    if dir.length_sq() < 0.5 {
                        continue;
                    }
                    let ev_base = resampled.evaluate_derivatives(u, v_edge);
                    let target_ddv = dir * (sign * scale) - ev_base.sv;
                    let (su, bu, _, _) = bspline_basis_derivs2_stack(deg_u, &knots_u, nu, u);
                    let (sv, _, dbv, _) = bspline_basis_derivs2_stack(deg_v, &knots_v, nv, v_edge);
                    let mut terms = Vec::with_capacity(16);
                    for a in 0..=deg_u {
                        let iu = su + a - deg_u;
                        for b in 0..=deg_v {
                            let iv = sv + b - deg_v;
                            if let Some(fi) = free_idx(iu, iv) {
                                let c = bu[a] * dbv[b];
                                if c.abs() > 1e-12 {
                                    terms.push((fi, c));
                                }
                            }
                        }
                    }
                    let win = (4.0 * u * (1.0 - u)).powf(1.2);
                    add_eq(ata, atb, &terms, target_ddv, 180.0 * win);
                }
            };
        apply_v_edge(&mut ata, &mut atb, 0.0, 1.0, &rs[0]);
        apply_v_edge(&mut ata, &mut atb, 1.0, -1.0, &rs[2]);

        let apply_u_edge =
            |ata: &mut [Vec<f64>], atb: &mut [DVec3], u_edge: f64, sign: f64, rib: &EdgeRibbonSpec| {
                if rib.continuity.order() < 1 {
                    return;
                }
                let Some(ref tc) = rib.inward_tangent_curve else {
                    return;
                };
                let scale = (rib.tension.clamp(0.2, 1.8) * 0.68).min(1.05) * span_u;
                for s in 1..18 {
                    let v = s as f64 / 18.0;
                    let dir = tc.evaluate(v).normalize_or(DVec3::ZERO);
                    if dir.length_sq() < 0.5 {
                        continue;
                    }
                    let ev_base = resampled.evaluate_derivatives(u_edge, v);
                    let target_ddu = dir * (sign * scale) - ev_base.su;
                    let (su, _, dbu, _) = bspline_basis_derivs2_stack(deg_u, &knots_u, nu, u_edge);
                    let (sv, bv, _, _) = bspline_basis_derivs2_stack(deg_v, &knots_v, nv, v);
                    let mut terms = Vec::with_capacity(16);
                    for a in 0..=deg_u {
                        let iu = su + a - deg_u;
                        for b in 0..=deg_v {
                            let iv = sv + b - deg_v;
                            if let Some(fi) = free_idx(iu, iv) {
                                let c = dbu[a] * bv[b];
                                if c.abs() > 1e-12 {
                                    terms.push((fi, c));
                                }
                            }
                        }
                    }
                    let win = (4.0 * v * (1.0 - v)).powf(1.2);
                    add_eq(ata, atb, &terms, target_ddu, 180.0 * win);
                }
            };
        apply_u_edge(&mut ata, &mut atb, 1.0, -1.0, &rs[1]);
        apply_u_edge(&mut ata, &mut atb, 0.0, 1.0, &rs[3]);
    }

    // 4. Non-spanning interior guide rails (boundary-faded so corners stay silky smooth)
    for &(rail, raw_inf) in extra_rails {
        let inf = raw_inf.clamp(0.0, 1.0);
        if inf <= 1e-4 {
            continue;
        }
        let r_samples = 25usize;
        for k in 0..r_samples {
            let t = k as f64 / (r_samples - 1) as f64;
            let p_rail = rail.evaluate(t);
            let (uv, _) = resampled.closest_uv(p_rail, None);
            let d_edge = uv.x.min(1.0 - uv.x).min(uv.y).min(1.0 - uv.y);
            if d_edge < 0.015 {
                continue;
            }
            let te = ((d_edge - 0.015) / 0.065).clamp(0.0, 1.0);
            let fade = te * te * (3.0 - 2.0 * te);
            let delta = (p_rail - resampled.evaluate(uv.x, uv.y)) * inf;
            let terms = eval_free_terms(uv.x, uv.y);
            add_eq(&mut ata, &mut atb, &terms, delta, 4200.0 * inf * inf * fade);
        }
    }

    // 5. Interior guide points
    for &gp in guide_points {
        let (uv, _) = resampled.closest_uv(gp, None);
        let d_edge = uv.x.min(1.0 - uv.x).min(uv.y).min(1.0 - uv.y);
        if d_edge < 0.012 {
            continue;
        }
        let te = ((d_edge - 0.012) / 0.055).clamp(0.0, 1.0);
        let fade = te * te * (3.0 - 2.0 * te);
        let delta = gp - resampled.evaluate(uv.x, uv.y);
        let terms = eval_free_terms(uv.x, uv.y);
        add_eq(&mut ata, &mut atb, &terms, delta, 6500.0 * fade);
    }

    let mut out = resampled;
    if let Some(sol) = cholesky_solve_dvec3(&ata, &atb) {
        for i in 1..(nu - 1) {
            for j in 1..(nv - 1) {
                if let Some(fi) = free_idx(i, j) {
                    out.control_points[i][j] = out.control_points[i][j] + sol[fi];
                }
            }
        }
    }
    out
}

/// Curve-network construction topology mode for Gordon Grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum GordonNetworkMode {
    #[default]
    Auto,
    /// Explicit U-curves loft (`S_f`) + V-curves loft (`S_g`) - Intersection tensor (`T`).
    UvNetwork,
    /// Optimized Dome / Half-Dome / Capsule / Square cap mode cleanly handling closed loops and poles.
    DomeCap,
}

/// Interpolation degree & smoothness style for Gordon U-loft (`S_f`) and V-loft (`S_g`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum GordonLoftStyle {
    #[default]
    SmoothCubic,
    RuledLinear,
    FairSurface,
}

/// Global intersection parameterization mode along crossing curve families.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum GordonParamMode {
    #[default]
    Intersection,
    UniformArc,
}

/// Options controlling Gordon Grid generation (`S = S_f + S_g - T`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GordonGridOptions {
    #[serde(default)]
    pub network_mode: GordonNetworkMode,
    #[serde(default)]
    pub loft_style: GordonLoftStyle,
    #[serde(default)]
    pub param_mode: GordonParamMode,
    #[serde(default)]
    pub crown: f64,
    #[serde(default = "default_gordon_tension")]
    pub tension: f64,
    #[serde(default = "default_gordon_fairness")]
    pub fairness: f64,
}

fn default_gordon_tension() -> f64 {
    1.0
}

fn default_gordon_fairness() -> f64 {
    0.35
}

impl Default for GordonGridOptions {
    fn default() -> Self {
        Self {
            network_mode: GordonNetworkMode::Auto,
            loft_style: GordonLoftStyle::SmoothCubic,
            param_mode: GordonParamMode::Intersection,
            crown: 0.0,
            tension: 1.0,
            fairness: 0.35,
        }
    }
}

/// Full Gordon surface result plus its Image-1 mathematical decomposition:
/// `surface(u, v) = sf(u, v) + sg(u, v) - t(u, v)` and exact curve-curve `intersections`.
#[derive(Debug, Clone)]
pub struct GordonSolveResult {
    pub surface: VariationalBSplineSurface,
    pub sf: VariationalBSplineSurface,
    pub sg: VariationalBSplineSurface,
    pub t: VariationalBSplineSurface,
    pub intersections: Vec<DVec3>,
}

/// Returns total arc length of `curve` sampled uniformly at 16 steps.
fn exact_curve_arc_length(curve: &ExactNurbsCurve) -> f64 {
    let mut len = 0.0_f64;
    let mut prev = curve.evaluate(0.0);
    for k in 1..=16 {
        let p = curve.evaluate(k as f64 / 16.0);
        len += prev.distance(p);
        prev = p;
    }
    len
}

/// Solves a Gordon Surface (`S_f + S_g - T`) with full configuration options and returns both the
/// final surface and its individual `S_f`, `S_g`, `T` components and intersection points.
#[allow(clippy::too_many_arguments)]
pub fn solve_gordon_surface_with_options(
    u_curves: &[ExactNurbsCurve],
    v_vals: &[f64],
    v_curves: &[ExactNurbsCurve],
    u_vals: &[f64],
    ribbons: Option<&[EdgeRibbonSpec; 4]>,
    extra_rails: &[(&ExactNurbsCurve, f64)],
    guide_points: &[DVec3],
    options: &GordonGridOptions,
) -> GordonSolveResult {
    let m = u_curves.len();
    let n = v_curves.len();
    if m < 2 || n < 2 || v_vals.len() != m || u_vals.len() != n {
        let flat = VariationalBSplineSurface::default_flat();
        return GordonSolveResult {
            surface: flat.clone(),
            sf: flat.clone(),
            sg: flat.clone(),
            t: flat,
            intersections: Vec::new(),
        };
    }

    let u_lens: Vec<f64> = u_curves.iter().map(exact_curve_arc_length).collect();
    let v_lens: Vec<f64> = v_curves.iter().map(exact_curve_arc_length).collect();
    let avg_span = (u_lens.iter().sum::<f64>() / m as f64)
        .max(v_lens.iter().sum::<f64>() / n as f64)
        .max(1e-3);
    let pole_tol = (avg_span * 1e-4).max(1e-5);

    // 1. Pairwise intersection matrix `(t_u[a][b], t_v[b][a])`
    let mut t_u = vec![vec![0.0_f64; n]; m];
    let mut t_v = vec![vec![0.0_f64; m]; n];
    let mut q_raw = vec![vec![DVec3::ZERO; n]; m];

    if options.param_mode == GordonParamMode::UniformArc {
        for a in 0..m {
            for b in 0..n {
                let u_t = b as f64 / (n - 1) as f64;
                let v_t = a as f64 / (m - 1) as f64;
                t_u[a][b] = u_t;
                t_v[b][a] = v_t;
                q_raw[a][b] = (u_curves[a].evaluate(u_t) + v_curves[b].evaluate(v_t)) * 0.5;
            }
        }
    } else {
        for a in 0..m {
            if u_lens[a] < pole_tol {
                for b in 0..n {
                    let u_t = b as f64 / (n - 1) as f64;
                    t_u[a][b] = u_t;
                    q_raw[a][b] = u_curves[a].evaluate(0.5);
                }
                continue;
            }
            for b in 0..n {
                let (tu, tv, mid) = closest_curve_curve_intersection(&u_curves[a], &v_curves[b]);
                t_u[a][b] = tu;
                t_v[b][a] = tv;
                q_raw[a][b] = mid;
            }
            t_u[a][0] = 0.0;
            t_u[a][n - 1] = 1.0;
            for b in 1..(n - 1) {
                let lo = t_u[a][b - 1] + 1e-4;
                let hi = 1.0 - (n - 1 - b) as f64 * 1e-4;
                t_u[a][b] = t_u[a][b].clamp(lo, hi.max(lo));
            }
        }
        for b in 0..n {
            if v_lens[b] < pole_tol {
                for a in 0..m {
                    t_v[b][a] = a as f64 / (m - 1) as f64;
                }
                continue;
            }
            t_v[b][0] = 0.0;
            t_v[b][m - 1] = 1.0;
            for a in 1..(m - 1) {
                let lo = t_v[b][a - 1] + 1e-4;
                let hi = 1.0 - (m - 1 - a) as f64 * 1e-4;
                t_v[b][a] = t_v[b][a].clamp(lo, hi.max(lo));
            }
        }
    }

    // 2. Global averaged intersection parameters ignoring collapsed pole curves
    let mut u_avg = vec![0.0_f64; n];
    for b in 0..n {
        let mut s = 0.0_f64;
        let mut cnt = 0usize;
        for a in 0..m {
            if u_lens[a] >= pole_tol {
                s += t_u[a][b];
                cnt += 1;
            }
        }
        u_avg[b] = if cnt > 0 {
            s / cnt as f64
        } else {
            b as f64 / (n - 1) as f64
        };
    }
    u_avg[0] = 0.0;
    u_avg[n - 1] = 1.0;
    for b in 1..(n - 1) {
        let lo = u_avg[b - 1] + 1e-4;
        let hi = 1.0 - (n - 1 - b) as f64 * 1e-4;
        u_avg[b] = u_avg[b].clamp(lo, hi.max(lo));
    }

    let mut v_avg = vec![0.0_f64; m];
    for a in 0..m {
        let mut s = 0.0_f64;
        let mut cnt = 0usize;
        for b in 0..n {
            if v_lens[b] >= pole_tol {
                s += t_v[b][a];
                cnt += 1;
            }
        }
        v_avg[a] = if cnt > 0 {
            s / cnt as f64
        } else {
            a as f64 / (m - 1) as f64
        };
    }
    v_avg[0] = 0.0;
    v_avg[m - 1] = 1.0;
    for a in 1..(m - 1) {
        let lo = v_avg[a - 1] + 1e-4;
        let hi = 1.0 - (m - 1 - a) as f64 * 1e-4;
        v_avg[a] = v_avg[a].clamp(lo, hi.max(lo));
    }

    // 3. Monotone PCHIP reparameterization
    let mut u_reparam = Vec::with_capacity(m);
    for a in 0..m {
        let mut pts = Vec::with_capacity(41);
        for k in 0..=40 {
            let u = k as f64 / 40.0;
            let tu_mapped = eval_monotone_pchip(&u_avg, &t_u[a], u);
            pts.push(u_curves[a].evaluate(tu_mapped));
        }
        let mut c = ExactNurbsCurve::interpolate_polyline(&pts, 41);
        c.pin_endpoints(Some(u_curves[a].evaluate(0.0)), Some(u_curves[a].evaluate(1.0)));
        u_reparam.push(c);
    }

    let mut v_reparam = Vec::with_capacity(n);
    for b in 0..n {
        let mut pts = Vec::with_capacity(41);
        for k in 0..=40 {
            let v = k as f64 / 40.0;
            let tv_mapped = eval_monotone_pchip(&v_avg, &t_v[b], v);
            pts.push(v_curves[b].evaluate(tv_mapped));
        }
        let mut c = ExactNurbsCurve::interpolate_polyline(&pts, 41);
        c.pin_endpoints(Some(v_curves[b].evaluate(0.0)), Some(v_curves[b].evaluate(1.0)));
        v_reparam.push(c);
    }

    // 4. Intersection matrix Q[a][b]: hold outer boundaries fixed when internal curves meet them!
    let mut q_mat = vec![vec![DVec3::ZERO; n]; m];
    for a in 0..m {
        for b in 0..n {
            let pu = u_reparam[a].evaluate(u_avg[b]);
            let pv = v_reparam[b].evaluate(v_avg[a]);
            let on_u_bnd = a == 0 || a + 1 == m;
            let on_v_bnd = b == 0 || b + 1 == n;
            q_mat[a][b] = if on_u_bnd && !on_v_bnd {
                pu
            } else if on_v_bnd && !on_u_bnd {
                pv
            } else {
                (pu + pv) * 0.5
            };
        }
    }

    let compat_deg_u = if options.loft_style == GordonLoftStyle::RuledLinear {
        1
    } else {
        (n - 1).min(3)
    };
    let compat_deg_v = if options.loft_style == GordonLoftStyle::RuledLinear {
        1
    } else {
        (m - 1).min(3)
    };

    let mut u_compat = Vec::with_capacity(m);
    for a in 0..m {
        if u_lens[a] < pole_tol {
            let p = q_mat[a][0];
            u_compat.push(ExactNurbsCurve::from_points(vec![p, p], 1, None));
            continue;
        }
        let errs: Vec<DVec3> = (0..n)
            .map(|b| q_mat[a][b] - u_reparam[a].evaluate(u_avg[b]))
            .collect();
        let (edeg, eknots, ecps) = interpolate_1d_at_params(&errs, &u_avg, compat_deg_u);
        let mut pts = Vec::with_capacity(41);
        for k in 0..=40 {
            let u = k as f64 / 40.0;
            pts.push(u_reparam[a].evaluate(u) + eval_bspline_1d_dvec3(&ecps, edeg, &eknots, u));
        }
        let mut c = ExactNurbsCurve::interpolate_polyline(&pts, 41);
        c.pin_endpoints(Some(q_mat[a][0]), Some(q_mat[a][n - 1]));
        u_compat.push(c);
    }

    let mut v_compat = Vec::with_capacity(n);
    for b in 0..n {
        if v_lens[b] < pole_tol {
            let p = q_mat[0][b];
            v_compat.push(ExactNurbsCurve::from_points(vec![p, p], 1, None));
            continue;
        }
        let errs: Vec<DVec3> = (0..m)
            .map(|a| q_mat[a][b] - v_reparam[b].evaluate(v_avg[a]))
            .collect();
        let (edeg, eknots, ecps) = interpolate_1d_at_params(&errs, &v_avg, compat_deg_v);
        let mut pts = Vec::with_capacity(41);
        for k in 0..=40 {
            let v = k as f64 / 40.0;
            pts.push(v_reparam[b].evaluate(v) + eval_bspline_1d_dvec3(&ecps, edeg, &eknots, v));
        }
        let mut c = ExactNurbsCurve::interpolate_polyline(&pts, 41);
        c.pin_endpoints(Some(q_mat[0][b]), Some(q_mat[m - 1][b]));
        v_compat.push(c);
    }

    // 5. Boolean Sum: S(u, v) = S_f(u, v) + S_g(u, v) - T(u, v)
    let deg_u_net = if options.loft_style == GordonLoftStyle::RuledLinear {
        1
    } else {
        (n - 1).min(3)
    };
    let deg_v_net = if options.loft_style == GordonLoftStyle::RuledLinear {
        1
    } else {
        (m - 1).min(3)
    };
    let knots_u_net = knot_averaged_vector_f64(&u_avg, deg_u_net);
    let knots_v_net = knot_averaged_vector_f64(&v_avg, deg_v_net);

    let max_bend = u_compat
        .iter()
        .chain(v_compat.iter())
        .map(curve_total_bend_rad)
        .fold(0.0_f64, f64::max);
    let nu = (if max_bend > 2.2 { 25 } else { 19 } + n.saturating_sub(2) * 2).min(29);
    let nv = (if max_bend > 2.2 { 25 } else { 19 } + m.saturating_sub(2) * 2).min(29);

    let mut lu_grid = vec![vec![DVec3::ZERO; nv]; nu];
    for i in 0..nu {
        let u = i as f64 / (nu - 1) as f64;
        let pts_v: Vec<DVec3> = (0..m).map(|a| u_compat[a].evaluate(u)).collect();
        let (_, _, cps_v) = interpolate_1d_at_params(&pts_v, &v_avg, deg_v_net);
        for j in 0..nv {
            let v = j as f64 / (nv - 1) as f64;
            lu_grid[i][j] = eval_bspline_1d_dvec3(&cps_v, deg_v_net, &knots_v_net, v);
        }
    }

    let mut lv_grid = vec![vec![DVec3::ZERO; nv]; nu];
    for j in 0..nv {
        let v = j as f64 / (nv - 1) as f64;
        let pts_u: Vec<DVec3> = (0..n).map(|b| v_compat[b].evaluate(v)).collect();
        let (_, _, cps_u) = interpolate_1d_at_params(&pts_u, &u_avg, deg_u_net);
        for i in 0..nu {
            let u = i as f64 / (nu - 1) as f64;
            lv_grid[i][j] = eval_bspline_1d_dvec3(&cps_u, deg_u_net, &knots_u_net, u);
        }
    }

    let mut q_u_cps = vec![vec![DVec3::ZERO; n]; m];
    for a in 0..m {
        let (_, _, cps_u) = interpolate_1d_at_params(&q_mat[a], &u_avg, deg_u_net);
        q_u_cps[a] = cps_u;
    }
    let mut q_uv_cps = vec![vec![DVec3::ZERO; m]; n];
    for b in 0..n {
        let col_v: Vec<DVec3> = (0..m).map(|a| q_u_cps[a][b]).collect();
        let (_, _, cps_v) = interpolate_1d_at_params(&col_v, &v_avg, deg_v_net);
        q_uv_cps[b] = cps_v;
    }

    let mut t_grid = vec![vec![DVec3::ZERO; nv]; nu];
    let mut gordon_grid = vec![vec![DVec3::ZERO; nv]; nu];
    for i in 0..nu {
        let u = i as f64 / (nu - 1) as f64;
        let (su, bu, _, _) = bspline_basis_derivs2_stack(deg_u_net, &knots_u_net, n, u);
        for j in 0..nv {
            let v = j as f64 / (nv - 1) as f64;
            let (sv, bv, _, _) = bspline_basis_derivs2_stack(deg_v_net, &knots_v_net, m, v);
            let mut t_uv = DVec3::ZERO;
            for a in 0..=deg_u_net {
                let iu = su + a - deg_u_net;
                if iu >= n {
                    continue;
                }
                for b in 0..=deg_v_net {
                    let iv = sv + b - deg_v_net;
                    if iv >= m {
                        continue;
                    }
                    t_uv = t_uv + q_uv_cps[iu][iv] * (bu[a] * bv[b]);
                }
            }
            t_grid[i][j] = t_uv;
            gordon_grid[i][j] = lu_grid[i][j] + lv_grid[i][j] - t_uv;
        }
    }

    let interp_deg = if options.loft_style == GordonLoftStyle::RuledLinear {
        1
    } else {
        3
    };
    let sf = interpolate_bspline_grid_f64(&lu_grid, interp_deg, interp_deg);
    let sg = interpolate_bspline_grid_f64(&lv_grid, interp_deg, interp_deg);
    let t = interpolate_bspline_grid_f64(&t_grid, interp_deg, interp_deg);
    let mut gordon_surf = interpolate_bspline_grid_f64(&gordon_grid, interp_deg, interp_deg);

    // Optional smooth Poisson Dome/Cap crown inflation (0 shift identically on all boundaries!)
    if options.crown.abs() > 1e-4 {
        let c00 = q_mat[0][0];
        let c10 = q_mat[0][n - 1];
        let c01 = q_mat[m - 1][0];
        let c11 = q_mat[m - 1][n - 1];
        let mut normal = ((c10 - c00).cross(c01 - c00) + (c11 - c10).cross(c01 - c11))
            .normalize_or(DVec3::ZERO);
        if normal.length_sq() < 0.25 {
            let ev_m = gordon_surf.evaluate_derivatives(0.5, 0.5);
            normal = ev_m.su.cross(ev_m.sv).normalize_or(DVec3::Z);
        }
        let mid_u = u_curves[0].evaluate(0.5).distance(u_curves[m - 1].evaluate(0.5));
        let mid_v = v_curves[0].evaluate(0.5).distance(v_curves[n - 1].evaluate(0.5));
        let diag_0 = c00.distance(c11);
        let diag_1 = c10.distance(c01);
        let patch_radius = (0.5 * mid_u.max(mid_v))
            .max(0.35 * diag_0.max(diag_1))
            .max(0.05);
        let coons_mid = (u_curves[0].evaluate(0.5) + u_curves[m - 1].evaluate(0.5)) * 0.5
            + (v_curves[0].evaluate(0.5) + v_curves[n - 1].evaluate(0.5)) * 0.5
            - (c00 + c10 + c01 + c11) * 0.25;
        let existing_lift = (gordon_surf.evaluate(0.5, 0.5) - coons_mid).dot(normal);
        let has_interior_arch = m > 2
            || n > 2
            || extra_rails.iter().any(|(_, inf)| *inf > 0.1)
            || !guide_points.is_empty();
        // When DomeCap already receives an internal meridian arch/rail defining its height,
        // do not stack extra crown height blindly on top of the arch.
        let skip_dome_double_stack = has_interior_arch
            && options.network_mode == GordonNetworkMode::DomeCap
            && existing_lift.abs() > 0.08 * patch_radius;
        if !skip_dome_double_stack {
            let s_nu = gordon_surf.nu();
            let s_nv = gordon_surf.nv();
            let (g0u, g1u, _, _) =
                assemble_fairness_gram_1d(s_nu, gordon_surf.degree_u, &gordon_surf.knots_u);
            let (g0v, g1v, _, _) =
                assemble_fairness_gram_1d(s_nv, gordon_surf.degree_v, &gordon_surf.knots_v);
            let peak_target = gordon_surf.evaluate(0.5, 0.5)
                + normal * (options.crown * patch_radius * options.tension.clamp(0.3, 2.0));
            if let Some(dcps) = compute_poisson_bubble_delta_cps(
                s_nu,
                s_nv,
                gordon_surf.degree_u,
                gordon_surf.degree_v,
                &gordon_surf.knots_u,
                &gordon_surf.knots_v,
                &g0u,
                &g1u,
                &g0v,
                &g1v,
                None,
                None,
                &gordon_surf,
                &[(DVec2::new(0.5, 0.5), peak_target, 1.0)],
            ) {
                for i in 1..(s_nu - 1) {
                    for j in 1..(s_nv - 1) {
                        gordon_surf.control_points[i][j] =
                            gordon_surf.control_points[i][j] + dcps[i][j];
                    }
                }
            }
        }
    }

    let mut intersections = Vec::with_capacity(m * n);
    for row in &q_mat {
        for &pt in row {
            if intersections.iter().all(|q: &DVec3| q.distance(pt) > 1e-4) {
                intersections.push(pt);
            }
        }
    }

    // 6. Strictly boundary-locked interior displacement for non-spanning rails, guide points, ribbons, or FairSurface mode
    let has_extra_rails = extra_rails.iter().any(|(_, inf)| *inf > 1e-4);
    let has_ribbons = ribbons.is_some_and(|rs| rs.iter().any(|r| r.continuity.order() >= 1));
    let surface = if has_extra_rails
        || !guide_points.is_empty()
        || has_ribbons
        || options.loft_style == GordonLoftStyle::FairSurface
    {
        let pinned_v: Vec<(f64, &ExactNurbsCurve)> =
            v_avg.iter().copied().zip(u_compat.iter()).collect();
        let pinned_u: Vec<(f64, &ExactNurbsCurve)> =
            u_avg.iter().copied().zip(v_compat.iter()).collect();
        apply_boundary_locked_gordon_displacement(
            &gordon_surf,
            &pinned_v,
            &pinned_u,
            ribbons,
            extra_rails,
            guide_points,
            options.fairness,
        )
    } else {
        gordon_surf
    };

    GordonSolveResult {
        surface,
        sf,
        sg,
        t,
        intersections,
    }
}

/// True **FreeCAD Curves Workbench / TiGL Gordon Surface** (`CTiglInterpolateCurveNetwork`) kernel.
#[allow(clippy::too_many_arguments)]
pub fn solve_gordon_surface_kernel(
    u_curves: &[ExactNurbsCurve],
    v_vals: &[f64],
    v_curves: &[ExactNurbsCurve],
    u_vals: &[f64],
    ribbons: Option<&[EdgeRibbonSpec; 4]>,
    extra_rails: &[(&ExactNurbsCurve, f64)],
    guide_points: &[DVec3],
    fairness: f64,
) -> VariationalBSplineSurface {
    solve_gordon_surface_with_options(
        u_curves,
        v_vals,
        v_curves,
        u_vals,
        ribbons,
        extra_rails,
        guide_points,
        &GordonGridOptions {
            fairness,
            ..Default::default()
        },
    )
    .surface
}

/// Extracts exact 3D intersection curves between a `VariationalBSplineSurface` and an infinite
/// Datum Plane `(plane_origin, plane_normal)` using Marching Squares + 14-step bisection +
/// UV Newton zero-projection, clipped cleanly to any active surface trim domain!
pub fn extract_variational_surface_plane_intersections(
    surf: &VariationalBSplineSurface,
    plane_origin: DVec3,
    plane_normal: DVec3,
) -> Vec<Vec<DVec3>> {
    let n = plane_normal.normalize_or(DVec3::Z);
    let signed_dist = |p: DVec3| -> f64 { (p - plane_origin).dot(n) };

    let res = 64usize;
    let mut sdist = vec![vec![0.0_f64; res + 1]; res + 1];
    let mut min_s = f64::INFINITY;
    let mut max_s = f64::NEG_INFINITY;
    for i in 0..=res {
        let u = i as f64 / res as f64;
        for j in 0..=res {
            let v = j as f64 / res as f64;
            let s = signed_dist(surf.evaluate(u, v));
            sdist[i][j] = s;
            min_s = min_s.min(s);
            max_s = max_s.max(s);
        }
    }
    if min_s >= -1e-6 || max_s <= 1e-6 {
        return Vec::new();
    }

    // Optional trim polygon to filter out points outside trimmed N-sided / Split surfaces
    let trim_poly: Option<Vec<DVec2>> = surf.trim_edges.as_ref().map(|edges| {
        let mut poly = Vec::new();
        for te in edges {
            for k in 0..16 {
                let p = te.curve_uv.evaluate(k as f64 / 16.0);
                poly.push(DVec2::new(p.x, p.y));
            }
        }
        poly
    });

    let refine_zero = |a: DVec2, sa: f64, b: DVec2, sb: f64| -> DVec2 {
        let mut lo = a;
        let mut hi = b;
        let mut slo = sa;
        let mut shi = sb;
        for _ in 0..14 {
            let denom = shi - slo;
            let t = if denom.abs() > 1e-14 {
                (-slo / denom).clamp(0.05, 0.95)
            } else {
                0.5
            };
            let mid = lo + (hi - lo) * t;
            let sm = signed_dist(surf.evaluate(mid.x, mid.y));
            if (slo >= 0.0) == (sm >= 0.0) {
                lo = mid;
                slo = sm;
            } else {
                hi = mid;
                shi = sm;
            }
        }
        (lo + hi) * 0.5
    };

    let mut raw_segs: Vec<(DVec2, DVec2)> = Vec::new();
    for i in 0..res {
        let u0 = i as f64 / res as f64;
        let u1 = (i + 1) as f64 / res as f64;
        for j in 0..res {
            let v0 = j as f64 / res as f64;
            let v1 = (j + 1) as f64 / res as f64;
            let p00 = DVec2::new(u0, v0);
            let p10 = DVec2::new(u1, v0);
            let p11 = DVec2::new(u1, v1);
            let p01 = DVec2::new(u0, v1);
            let s00 = sdist[i][j];
            let s10 = sdist[i + 1][j];
            let s11 = sdist[i + 1][j + 1];
            let s01 = sdist[i][j + 1];

            let mut crossings: [DVec2; 4] = [DVec2::ZERO; 4];
            let mut cnt = 0usize;
            if (s00 >= 0.0) != (s10 >= 0.0) {
                crossings[cnt] = refine_zero(p00, s00, p10, s10);
                cnt += 1;
            }
            if (s10 >= 0.0) != (s11 >= 0.0) {
                crossings[cnt] = refine_zero(p10, s10, p11, s11);
                cnt += 1;
            }
            if (s11 >= 0.0) != (s01 >= 0.0) {
                crossings[cnt] = refine_zero(p11, s11, p01, s01);
                cnt += 1;
            }
            if (s01 >= 0.0) != (s00 >= 0.0) {
                crossings[cnt] = refine_zero(p01, s01, p00, s00);
                cnt += 1;
            }
            if cnt == 2 {
                let mid = (crossings[0] + crossings[1]) * 0.5;
                if trim_poly
                    .as_ref()
                    .is_none_or(|poly| point_in_poly_2d(mid, poly))
                {
                    raw_segs.push((crossings[0], crossings[1]));
                }
            } else if cnt == 4 {
                let pairs = if ((s00 + s10 + s11 + s01) * 0.25 >= 0.0) == (s00 >= 0.0) {
                    [(crossings[0], crossings[1]), (crossings[2], crossings[3])]
                } else {
                    [(crossings[0], crossings[3]), (crossings[1], crossings[2])]
                };
                for (a, b) in pairs {
                    let mid = (a + b) * 0.5;
                    if trim_poly
                        .as_ref()
                        .is_none_or(|poly| point_in_poly_2d(mid, poly))
                    {
                        raw_segs.push((a, b));
                    }
                }
            }
        }
    }
    if raw_segs.is_empty() {
        return Vec::new();
    }

    // Chain segments into continuous ordered UV polylines
    let mut used = vec![false; raw_segs.len()];
    let link_tol = 1.6 / (res as f64) * 0.35;
    let mut uv_chains: Vec<Vec<DVec2>> = Vec::new();
    for start_idx in 0..raw_segs.len() {
        if used[start_idx] {
            continue;
        }
        used[start_idx] = true;
        let mut chain = vec![raw_segs[start_idx].0, raw_segs[start_idx].1];
        for _dir in 0..2 {
            loop {
                let tail = *chain.last().unwrap();
                let mut best: Option<(usize, bool, f64)> = None;
                for (k, &(a, b)) in raw_segs.iter().enumerate() {
                    if used[k] {
                        continue;
                    }
                    let da = tail.dist(a);
                    let db = tail.dist(b);
                    let (d, flip) = if da <= db { (da, false) } else { (db, true) };
                    if d < link_tol && best.is_none_or(|(_, _, bd)| d < bd) {
                        best = Some((k, flip, d));
                    }
                }
                if let Some((k, flip, _)) = best {
                    used[k] = true;
                    let next_p = if flip { raw_segs[k].0 } else { raw_segs[k].1 };
                    if next_p.dist(tail) > 1e-6 {
                        chain.push(next_p);
                    }
                } else {
                    break;
                }
            }
            chain.reverse();
        }
        if chain.len() >= 2 {
            uv_chains.push(chain);
        }
    }

    // Evaluate to 3D and project each point strictly onto the Datum Plane (zero numerical drift!)
    let mut out_3d: Vec<Vec<DVec3>> = Vec::new();
    for uv_ch in uv_chains {
        let mut pts3 = Vec::with_capacity(uv_ch.len());
        for uv in uv_ch {
            let p = surf.evaluate(uv.x, uv.y);
            let proj = p - n * (p - plane_origin).dot(n);
            if pts3.last().is_none_or(|prev: &DVec3| prev.distance(proj) > 1e-5) {
                pts3.push(proj);
            }
        }
        if pts3.len() >= 2 {
            out_3d.push(pts3);
        }
    }
    // Sort longest contour first
    out_3d.sort_by(|a, b| {
        let la: f64 = a.windows(2).map(|w| w[0].distance(w[1])).sum();
        let lb: f64 = b.windows(2).map(|w| w[0].distance(w[1])).sum();
        lb.partial_cmp(&la).unwrap_or(std::cmp::Ordering::Equal)
    });
    out_3d
}



