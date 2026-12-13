use std::collections::HashMap;

use bevy::prelude::*;

use crate::cad_sketch::{
    ConstraintAnchor, ConstraintAxisRef, CurvePrimitiveKind, EdgeFixTarget, EdgeTargetRef,
    PointConstraintStatus, SketchConstraintKind, SketchData, SketchSolverDiagnostics,
    SketchSolverState, WorkplaneKind, normalize_angle_360, sample_polyline_at_t,
};

#[derive(Clone, Copy, Debug)]
enum ParamVar {
    PlaneUv {
        pt_idx: usize,
        slot: usize,
    },
    World3D {
        pt_idx: usize,
        slot: usize,
    },
    EdgePinArc {
        pt_idx: usize,
        host_len: f64,
        slot: usize,
    },
}

struct SolverProblem<'a> {
    sketch: &'a SketchData,
    base_pts: Vec<Vec3>,
    plane_frame: Option<(Vec3, Vec3, Vec3, Vec3)>,
    ax_x: Vec3,
    ax_y: Vec3,
    ax_z: Vec3,
    vars: Vec<ParamVar>,
    q0: Vec<f64>,
    q_min: Vec<f64>,
    q_max: Vec<f64>,
    has_ref_links: bool,
    fixed_vals: Vec<(f32, f32, f32, f32, f32)>,
    pin_order: Vec<usize>,
    perturb_dirs: HashMap<usize, Vec3>,
    drag_targets: Vec<(usize, Vec3)>,
    drag_workplane: WorkplaneKind,
    /// Intrinsic 3-point perpendicular-radii tuples `([center, p1, p2], base_normal)` for active Circle/Ellipse segments.
    active_conics: Vec<([usize; 3], Vec3)>,
}

pub fn solve_sketch_constraints_lm(sketch: &mut SketchData, anchored_pts: &[usize]) {
    solve_sketch_constraints_lm_inner(sketch, anchored_pts, &[], WorkplaneKind::Free3D);
}

/// Interactive drag solver using soft-pinning spring residuals on `drag_targets` (`w = 0.025`)
/// so hard constraints (`w = 1.0`) remain rigid while free degrees of freedom follow the cursor.
pub fn solve_sketch_constraints_lm_drag(
    sketch: &mut SketchData,
    drag_targets: &[(usize, Vec3)],
    drag_workplane: WorkplaneKind,
) {
    solve_sketch_constraints_lm_inner(sketch, &[], drag_targets, drag_workplane);
}

fn solve_sketch_constraints_lm_inner(
    sketch: &mut SketchData,
    anchored_pts: &[usize],
    drag_targets: &[(usize, Vec3)],
    drag_workplane: WorkplaneKind,
) {
    if sketch.constraints.is_empty() || sketch.points.is_empty() {
        return;
    }

    let n_pts = sketch.points.len();
    let mut pts: Vec<Vec3> = sketch.vec3_points();
    let (ax_x, ax_y, ax_z) = sketch.constraint_local_axes();
    let plane_frame = sketch.support.frame();
    let fallback_n = plane_frame.map(|(_, _, _, n)| n).unwrap_or(ax_z);

    // 1. Apply hard `Fixed` coordinate locks strictly before extracting movable DOF.
    let mut fixed_pts = vec![false; n_pts];
    for cn in &sketch.constraints {
        if !cn.is_reference
            && cn.kind == SketchConstraintKind::Fixed
            && let ConstraintAnchor::Point(idx) = cn.pt_a
            && idx < n_pts
        {
            pts[idx] = sketch.support.project_point(Vec3::from_array(cn.fixed_pos));
            fixed_pts[idx] = true;
        }
    }

    // Collect vertices referenced by active constraints (including bilateral EdgeFixTarget hosts) + touched 3-point conics.
    let mut active_pts = vec![false; n_pts];
    let mut constrained_pts = vec![false; n_pts];
    for cn in &sketch.constraints {
        if cn.is_reference {
            continue;
        }
        if cn.kind == SketchConstraintKind::Fixed {
            if let ConstraintAnchor::Point(i) = cn.pt_a
                && i < n_pts
            {
                constrained_pts[i] = true;
            }
            continue;
        }
        for i in sketch.constraint_referenced_points(cn) {
            if i < n_pts {
                active_pts[i] = true;
                constrained_pts[i] = true;
            }
        }
    }
    let mut conic_tuples: Vec<([usize; 3], Vec3)> = Vec::new();
    for seg in &sketch.segments {
        if matches!(seg.kind, CurvePrimitiveKind::Circle | CurvePrimitiveKind::Ellipse)
            && seg.point_indices.len() == 3
        {
            let arr = [
                seg.point_indices[0],
                seg.point_indices[1],
                seg.point_indices[2],
            ];
            let all_valid = arr.iter().all(|&i| i < n_pts)
                && arr[0] != arr[1]
                && arr[0] != arr[2]
                && arr[1] != arr[2];
            if all_valid {
                let cn_vec = plane_frame
                    .map(|(_, _, _, n)| n)
                    .or_else(|| (pts[arr[1]] - pts[arr[0]]).cross(pts[arr[2]] - pts[arr[0]]).try_normalize())
                    .or_else(|| seg.plane_normal.map(Vec3::from_array).and_then(|v| v.try_normalize()))
                    .unwrap_or(fallback_n);
                conic_tuples.push((arr, cn_vec));
            }
        }
    }
    let mut active_conics: Vec<([usize; 3], Vec3)> = Vec::new();
    if !conic_tuples.is_empty() {
        let mut active_conic_flags = vec![false; conic_tuples.len()];
        loop {
            let mut changed = false;
            for (ci, &(arr, _)) in conic_tuples.iter().enumerate() {
                if active_conic_flags[ci] {
                    continue;
                }
                let touched = arr.iter().any(|&i| {
                    constrained_pts[i]
                        || active_pts[i]
                        || drag_targets.iter().any(|&(di, _)| di == i)
                });
                if touched {
                    active_conic_flags[ci] = true;
                    for &i in &arr {
                        if !active_pts[i] {
                            active_pts[i] = true;
                        }
                    }
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        for (ci, &entry) in conic_tuples.iter().enumerate() {
            if active_conic_flags[ci] {
                active_conics.push(entry);
            }
        }
    }

    let is_hard_locked = |i: usize, allow_anchored: bool| -> bool {
        fixed_pts[i]
            || sketch.find_blend_endpoint_owner(i).is_some()
            || (!allow_anchored && anchored_pts.contains(&i))
    };

    // Determine pin evaluation order so Segment pins resolve before Chain/SplitPiece pins.
    let mut pin_order: Vec<usize> = sketch
        .point_pins
        .keys()
        .copied()
        .filter(|&i| i < n_pts && !is_hard_locked(i, true))
        .collect();
    pin_order.sort_by_key(|i| match sketch.point_pins[i].target {
        EdgeTargetRef::Segment(_) => 0u8,
        EdgeTargetRef::Chain(_) => 1u8,
        EdgeTargetRef::SplitPiece { .. } => 2u8,
    });

    // Build initial host polylines for pinned Split/Trim points so arc-length parameterization is exact in mm.
    let mut host_polys_base: HashMap<EdgeTargetRef, Vec<Vec3>> = HashMap::new();
    for &pi in &pin_order {
        let tgt = sketch.point_pins[&pi].target;
        if !host_polys_base.contains_key(&tgt) {
            let poly = evaluate_target_poly_with_pts(sketch, tgt, &pts, fallback_n);
            host_polys_base.insert(tgt, poly);
        }
    }

    let mut vars = Vec::new();
    let mut q0 = Vec::new();
    let mut q_min = Vec::new();
    let mut q_max = Vec::new();

    for i in 0..n_pts {
        if !active_pts[i] || is_hard_locked(i, false) {
            continue;
        }
        push_point_dof(
            sketch,
            i,
            &pts,
            plane_frame,
            &host_polys_base,
            &mut vars,
            &mut q0,
            &mut q_min,
            &mut q_max,
        );
    }

    // If all endpoints of active constraints were anchored (e.g. both sides held or only pinned/anchored),
    // relax non-hard-locked anchored points only when NO active DOF exists anywhere.
    if vars.is_empty() {
        for i in 0..n_pts {
            if !active_pts[i] || is_hard_locked(i, true) {
                continue;
            }
            push_point_dof(
                sketch,
                i,
                &pts,
                plane_frame,
                &host_polys_base,
                &mut vars,
                &mut q0,
                &mut q_min,
                &mut q_max,
            );
        }
    }

    let n_dof = q0.len();
    let base_vals = sketch.evaluate_effective_constraint_values(&pts);
    let has_ref_links = sketch.constraints.iter().any(|c| {
        !c.is_reference
            && (c.ref_direct.is_some()
                || c.ref_x.is_some()
                || c.ref_y.is_some()
                || c.ref_z.is_some()
                || c.ref_angle.is_some())
    });

    if n_dof == 0 {
        sync_outputs_back(sketch, &pts, &base_vals);
        return;
    }

    // Deterministic breakaway direction for coincident points pushed to a nonzero target distance.
    let mut perturb_dirs = HashMap::new();
    for (ci, cn) in sketch.constraints.iter().enumerate() {
        if !cn.is_reference
            && cn.kind == SketchConstraintKind::Distance
            && cn.direct
            && base_vals[ci].0 > 1e-5
            && let (Some(pa), Some(pb)) = (
                sketch.resolve_anchor_pos(cn.pt_a, &pts),
                sketch.resolve_anchor_pos(cn.pt_b, &pts),
            )
            && (pb - pa).length_squared() <= 1e-10
        {
            let nudge = ax_x * 1e-4 + ax_y * 3e-5;
            perturb_dirs.insert(ci, nudge);
        }
    }

    let prob = SolverProblem {
        sketch,
        base_pts: pts.clone(),
        plane_frame,
        ax_x,
        ax_y,
        ax_z,
        vars,
        q0: q0.clone(),
        q_min,
        q_max,
        has_ref_links,
        fixed_vals: base_vals,
        pin_order,
        perturb_dirs,
        drag_targets: drag_targets.to_vec(),
        drag_workplane,
        active_conics,
    };

    let mut q = q0;
    let mut r = Vec::new();
    let mut solved_pts = pts.clone();
    let mut angle_refs: Vec<Option<f64>> = Vec::new();
    let mut cur_cost = evaluate_problem(&prob, &q, None, &mut solved_pts, &mut r, Some(&mut angle_refs));

    if !r.is_empty() {
        let mut lambda = 1e-4_f64;
        let max_iters = 36usize;
        let h_base = 1e-6_f64;

        for _ in 0..max_iters {
            let max_r = r.iter().fold(0.0_f64, |acc, &v| acc.max(v.abs()));
            if max_r < 1e-6 {
                break;
            }

            let m = r.len();
            // Evaluate finite-difference Jacobian J (column-major flattened: col j has m entries).
            let mut jac = vec![0.0_f64; m * n_dof];
            let mut r_pert = Vec::with_capacity(m);
            let mut pts_tmp = Vec::with_capacity(n_pts);
            let mut q_pert = q.clone();

            for j in 0..n_dof {
                let step = h_base * (1.0 + q[j].abs()).min(10.0);
                // Keep perturbation strictly within bounds so clamped edge pins get accurate 1-sided derivatives.
                let forward_ok = q[j] + step <= prob.q_max[j];
                let delta = if forward_ok { step } else { -step };
                q_pert[j] = q[j] + delta;
                evaluate_problem(&prob, &q_pert, Some(&angle_refs), &mut pts_tmp, &mut r_pert, None);
                q_pert[j] = q[j];

                let inv_d = 1.0 / delta;
                let col_off = j * m;
                for i in 0..m {
                    jac[col_off + i] = (r_pert[i] - r[i]) * inv_d;
                }
            }

            // Build normal equations A = J^T J + tiny pose prior, g = J^T r + prior * (q - q0).
            let mut jtj = vec![0.0_f64; n_dof * n_dof];
            let mut g = vec![0.0_f64; n_dof];
            let prior_w = 1e-7_f64;
            for j in 0..n_dof {
                let cj = &jac[j * m..(j + 1) * m];
                let mut dot_g = 0.0_f64;
                for i in 0..m {
                    dot_g += cj[i] * r[i];
                }
                g[j] = dot_g + prior_w * (q[j] - prob.q0[j]);
                for k in j..n_dof {
                    let ck = &jac[k * m..(k + 1) * m];
                    let mut sum = 0.0_f64;
                    for i in 0..m {
                        sum += cj[i] * ck[i];
                    }
                    jtj[j * n_dof + k] = sum;
                    jtj[k * n_dof + j] = sum;
                }
                jtj[j * n_dof + j] += prior_w;
            }

            // Levenberg-Marquardt trust-region retry loop.
            let mut accepted = false;
            let mut cand_q = vec![0.0_f64; n_dof];
            let mut cand_r = Vec::with_capacity(m);
            let mut cand_pts = Vec::with_capacity(n_pts);
            let mut cand_angles = Vec::new();
            let mut best_step_norm = 0.0_f64;

            for _ in 0..8 {
                let mut mat = jtj.clone();
                for j in 0..n_dof {
                    let scale = mat[j * n_dof + j].max(1.0);
                    mat[j * n_dof + j] += lambda * scale + 1e-9;
                }
                let neg_g: Vec<f64> = g.iter().map(|&v| -v).collect();
                let Some(delta_q) = solve_spd_cholesky(&mut mat, &neg_g, n_dof) else {
                    lambda *= 10.0;
                    continue;
                };

                let mut step_sq = 0.0_f64;
                for j in 0..n_dof {
                    let next = (q[j] + delta_q[j]).clamp(prob.q_min[j], prob.q_max[j]);
                    let d = next - q[j];
                    step_sq += d * d;
                    cand_q[j] = next;
                }
                best_step_norm = step_sq.sqrt();
                if best_step_norm < 1e-9 {
                    accepted = true;
                    break;
                }

                let next_cost = evaluate_problem(
                    &prob,
                    &cand_q,
                    None,
                    &mut cand_pts,
                    &mut cand_r,
                    Some(&mut cand_angles),
                );
                if next_cost < cur_cost + 1e-12 {
                    q.copy_from_slice(&cand_q);
                    r = cand_r;
                    solved_pts = cand_pts;
                    angle_refs = cand_angles;
                    cur_cost = next_cost;
                    lambda = (lambda * 0.25).max(1e-7);
                    accepted = true;
                    break;
                } else {
                    lambda = (lambda * 8.0).min(1e8);
                }
            }

            if !accepted || best_step_norm < 1e-8 {
                break;
            }
        }
    }

    // Re-evaluate final `pts` and effective driven values at the accepted parameter vector `q`,
    // then drop `prob` before mutating `sketch.point_pins` and syncing outputs.
    let mut final_r = Vec::new();
    evaluate_problem(&prob, &q, None, &mut solved_pts, &mut final_r, None);
    let final_vals = sketch.evaluate_effective_constraint_values(&solved_pts);
    let updated_pins: Vec<(usize, f32)> = prob
        .vars
        .iter()
        .filter_map(|v| match *v {
            ParamVar::EdgePinArc {
                pt_idx, host_len, slot, ..
            } => Some((pt_idx, ((q[slot] / host_len) as f32).clamp(0.005, 0.995))),
            _ => None,
        })
        .collect();
    for (pt_idx, new_t) in updated_pins {
        if let Some(pin) = sketch.point_pins.get_mut(&pt_idx) {
            pin.t = new_t;
        }
    }
    sync_outputs_back(sketch, &solved_pts, &final_vals);
    sketch.sync_conic_kinds_and_normals();
}

#[allow(clippy::too_many_arguments)]
fn push_point_dof(
    sketch: &SketchData,
    pt_idx: usize,
    pts: &[Vec3],
    plane_frame: Option<(Vec3, Vec3, Vec3, Vec3)>,
    host_polys_base: &HashMap<EdgeTargetRef, Vec<Vec3>>,
    vars: &mut Vec<ParamVar>,
    q0: &mut Vec<f64>,
    q_min: &mut Vec<f64>,
    q_max: &mut Vec<f64>,
) {
    if let Some(pin) = sketch.point_pins.get(&pt_idx) {
        let host_len = host_polys_base
            .get(&pin.target)
            .map(|p| polyline_arc_length(p).max(0.1))
            .unwrap_or(1.0) as f64;
        let slot = q0.len();
        let cur_s = (pin.t.clamp(0.005, 0.995) as f64) * host_len;
        q0.push(cur_s);
        q_min.push(0.005 * host_len);
        q_max.push(0.995 * host_len);
        vars.push(ParamVar::EdgePinArc {
            pt_idx,
            host_len,
            slot,
        });
        return;
    }

    let p = pts[pt_idx];
    if let Some((o, u, v, _)) = plane_frame {
        let rel = p - o;
        let slot = q0.len();
        q0.push(rel.dot(u) as f64);
        q0.push(rel.dot(v) as f64);
        q_min.push(-1e5);
        q_max.push(1e5);
        q_min.push(-1e5);
        q_max.push(1e5);
        vars.push(ParamVar::PlaneUv { pt_idx, slot });
    } else {
        let slot = q0.len();
        q0.push(p.x as f64);
        q0.push(p.y as f64);
        q0.push(p.z as f64);
        q_min.extend_from_slice(&[-1e5, -1e5, -1e5]);
        q_max.extend_from_slice(&[1e5, 1e5, 1e5]);
        vars.push(ParamVar::World3D { pt_idx, slot });
    }
}

fn evaluate_problem(
    prob: &SolverProblem<'_>,
    q: &[f64],
    ref_angle_errs: Option<&[Option<f64>]>,
    out_pts: &mut Vec<Vec3>,
    out_r: &mut Vec<f64>,
    mut out_angle_errs: Option<&mut Vec<Option<f64>>>,
) -> f64 {
    out_pts.clear();
    out_pts.extend_from_slice(&prob.base_pts);

    // 1. Update free Cartesian / planar points first so pinned vertices riding on those curves see updated geometry.
    for v in &prob.vars {
        match *v {
            ParamVar::PlaneUv { pt_idx, slot, .. } => {
                if let Some((o, u, v_ax, _)) = prob.plane_frame {
                    out_pts[pt_idx] = o + u * (q[slot] as f32) + v_ax * (q[slot + 1] as f32);
                }
            }
            ParamVar::World3D { pt_idx, slot } => {
                out_pts[pt_idx] = Vec3::new(q[slot] as f32, q[slot + 1] as f32, q[slot + 2] as f32);
            }
            ParamVar::EdgePinArc { .. } => {}
        }
    }

    // 2. Evaluate EdgePin vertices in topological host order using current `q` `t` and updated `out_pts`.
    let fallback_n = prob.plane_frame.map(|(_, _, _, n)| n).unwrap_or(prob.ax_z);
    if !prob.pin_order.is_empty() {
        let mut pin_t_override: HashMap<usize, f32> = HashMap::new();
        for v in &prob.vars {
            if let ParamVar::EdgePinArc {
                pt_idx,
                host_len,
                slot,
                ..
            } = *v
            {
                let t = ((q[slot] / host_len) as f32).clamp(0.005, 0.995);
                pin_t_override.insert(pt_idx, t);
            }
        }
        let mut poly_cache: HashMap<EdgeTargetRef, Vec<Vec3>> = HashMap::new();
        for &pi in &prob.pin_order {
            if let Some(pin) = prob.sketch.point_pins.get(&pi) {
                let t = pin_t_override.get(&pi).copied().unwrap_or(pin.t).clamp(0.005, 0.995);
                let poly = poly_cache.entry(pin.target).or_insert_with(|| {
                    evaluate_target_poly_with_pts(prob.sketch, pin.target, out_pts, fallback_n)
                });
                if poly.len() >= 2 {
                    let wp = sample_polyline_at_t(poly, t);
                    out_pts[pi] = prob.sketch.support.project_point(wp);
                }
            }
        }
    }

    let vals_owned;
    let vals: &[(f32, f32, f32, f32, f32)] = if prob.has_ref_links {
        vals_owned = prob.sketch.evaluate_effective_constraint_values(out_pts);
        &vals_owned
    } else {
        &prob.fixed_vals
    };

    out_r.clear();
    if let Some(ref mut ang_out) = out_angle_errs {
        ang_out.clear();
    }

    let resolve_anchor = |a: ConstraintAnchor| -> Option<[f64; 3]> {
        let p = match a {
            ConstraintAnchor::Point(i) => out_pts.get(i).copied()?,
            ConstraintAnchor::WorldOrigin => Vec3::ZERO,
            ConstraintAnchor::PlaneOrigin => {
                prob.plane_frame.map(|(o, ..)| o).unwrap_or(Vec3::ZERO)
            }
        };
        Some([p.x as f64, p.y as f64, p.z as f64])
    };
    let ax_x = [prob.ax_x.x as f64, prob.ax_x.y as f64, prob.ax_x.z as f64];
    let ax_y = [prob.ax_y.x as f64, prob.ax_y.y as f64, prob.ax_y.z as f64];
    let ax_z = [prob.ax_z.x as f64, prob.ax_z.y as f64, prob.ax_z.z as f64];

    for (ci, cn) in prob.sketch.constraints.iter().enumerate() {
        if cn.is_reference || cn.kind == SketchConstraintKind::Fixed {
            continue;
        }
        let (tgt_direct, tgt_x, tgt_y, tgt_z, tgt_angle) = vals[ci];

        match cn.kind {
            SketchConstraintKind::Fixed => {}
            SketchConstraintKind::Distance => {
                if cn.pt_a == cn.pt_b {
                    continue;
                }
                let (Some(pa), Some(mut pb)) = (resolve_anchor(cn.pt_a), resolve_anchor(cn.pt_b))
                else {
                    continue;
                };
                if let Some(&nudge) = prob.perturb_dirs.get(&ci) {
                    pb[0] += nudge.x as f64;
                    pb[1] += nudge.y as f64;
                    pb[2] += nudge.z as f64;
                }
                let d = [pb[0] - pa[0], pb[1] - pa[1], pb[2] - pa[2]];
                if cn.direct {
                    let tgt = (tgt_direct as f64).max(0.0);
                    if tgt <= 1e-5 {
                        out_r.push(dot3(d, ax_x));
                        out_r.push(dot3(d, ax_y));
                        if prob.plane_frame.is_none() {
                            out_r.push(dot3(d, ax_z));
                        }
                    } else {
                        let len = norm3(d);
                        out_r.push(len - tgt);
                    }
                } else {
                    if cn.enable_x {
                        out_r.push(dot3(d, ax_x) - tgt_x as f64);
                    }
                    if cn.enable_y {
                        out_r.push(dot3(d, ax_y) - tgt_y as f64);
                    }
                    if cn.enable_z {
                        out_r.push(dot3(d, ax_z) - tgt_z as f64);
                    }
                }
            }
            SketchConstraintKind::Coincident => {
                if cn.pt_a == cn.pt_b {
                    continue;
                }
                let (Some(pa), Some(pb)) = (resolve_anchor(cn.pt_a), resolve_anchor(cn.pt_b))
                else {
                    continue;
                };
                let d = sub3(pb, pa);
                let w = 1.6_f64;
                out_r.push(w * dot3(d, ax_x));
                out_r.push(w * dot3(d, ax_y));
                if prob.plane_frame.is_none() {
                    out_r.push(w * dot3(d, ax_z));
                }
            }
            SketchConstraintKind::PointOnObject => {
                let (Some(pa), Some(target)) = (resolve_anchor(cn.pt_a), cn.edge_target) else {
                    continue;
                };
                push_point_on_target_residuals(
                    prob.sketch,
                    prob.plane_frame,
                    ax_x,
                    ax_y,
                    ax_z,
                    pa,
                    target,
                    out_pts,
                    fallback_n,
                    1.5_f64,
                    out_r,
                );
            }
            SketchConstraintKind::Horizontal => {
                if cn.pt_a == cn.pt_b {
                    continue;
                }
                let (Some(pa), Some(pb)) = (resolve_anchor(cn.pt_a), resolve_anchor(cn.pt_b))
                else {
                    continue;
                };
                let d = sub3(pb, pa);
                let w = 1.4_f64;
                if prob.plane_frame.is_some() {
                    // Datum Plane local horizontal = along local U (ax_x), so zero delta along local V (ax_y).
                    out_r.push(w * dot3(d, ax_y));
                } else {
                    let perp = match cn.workplane {
                        WorkplaneKind::YZ | WorkplaneKind::XZ => [0.0, 0.0, 1.0],
                        WorkplaneKind::XY | WorkplaneKind::Free3D => [0.0, 1.0, 0.0],
                    };
                    out_r.push(w * dot3(d, perp));
                }
            }
            SketchConstraintKind::Vertical => {
                if cn.pt_a == cn.pt_b {
                    continue;
                }
                let (Some(pa), Some(pb)) = (resolve_anchor(cn.pt_a), resolve_anchor(cn.pt_b))
                else {
                    continue;
                };
                let d = sub3(pb, pa);
                let w = 1.4_f64;
                if prob.plane_frame.is_some() {
                    // Datum Plane local vertical = along local V (ax_y), so zero delta along local U (ax_x).
                    out_r.push(w * dot3(d, ax_x));
                } else {
                    let perp = match cn.workplane {
                        WorkplaneKind::YZ => [0.0, 1.0, 0.0],
                        WorkplaneKind::XY | WorkplaneKind::XZ | WorkplaneKind::Free3D => [1.0, 0.0, 0.0],
                    };
                    out_r.push(w * dot3(d, perp));
                }
            }
            SketchConstraintKind::Parallel => {
                let (Some(pa), Some(pb)) = (resolve_anchor(cn.pt_a), resolve_anchor(cn.pt_b))
                else {
                    continue;
                };
                let u = sub3(pb, pa);
                let lu = norm3(u).max(1e-5);
                let du = scale3(u, 1.0 / lu);
                let (dv, lv) = if let (Some(pc), Some(pd)) = (
                    cn.pt_c.and_then(resolve_anchor),
                    cn.pt_d.and_then(resolve_anchor),
                ) {
                    let v = sub3(pd, pc);
                    let lv = norm3(v).max(1e-5);
                    (scale3(v, 1.0 / lv), lv)
                } else if let Some(tgt) = cn.edge_target
                    && let Some((_, ldir)) = resolve_target_line_f64(
                        prob.sketch,
                        prob.plane_frame,
                        ax_x,
                        ax_y,
                        ax_z,
                        tgt,
                        out_pts,
                    )
                {
                    (ldir, lu)
                } else {
                    continue;
                };
                let cr = cross3(du, dv);
                let scale = 1.35 * 0.5 * (lu + lv);
                if prob.plane_frame.is_some() {
                    out_r.push(dot3(cr, ax_z) * scale);
                } else {
                    out_r.push(cr[0] * scale);
                    out_r.push(cr[1] * scale);
                    out_r.push(cr[2] * scale);
                }
            }
            SketchConstraintKind::Perpendicular => {
                let (Some(pa), Some(pb)) = (resolve_anchor(cn.pt_a), resolve_anchor(cn.pt_b))
                else {
                    continue;
                };
                let u = sub3(pb, pa);
                let lu = norm3(u).max(1e-5);
                let du = scale3(u, 1.0 / lu);
                let (dv, lv) = if let (Some(pc), Some(pd)) = (
                    cn.pt_c.and_then(resolve_anchor),
                    cn.pt_d.and_then(resolve_anchor),
                ) {
                    let v = sub3(pd, pc);
                    let lv = norm3(v).max(1e-5);
                    (scale3(v, 1.0 / lv), lv)
                } else if let Some(tgt) = cn.edge_target
                    && let Some((_, ldir)) = resolve_target_line_f64(
                        prob.sketch,
                        prob.plane_frame,
                        ax_x,
                        ax_y,
                        ax_z,
                        tgt,
                        out_pts,
                    )
                {
                    (ldir, lu)
                } else {
                    continue;
                };
                let scale = 1.35 * 0.5 * (lu + lv);
                out_r.push(dot3(du, dv) * scale);
            }
            SketchConstraintKind::Tangent => {
                let (Some(ta), Some(tb)) = (cn.edge_target, cn.edge_target_b) else {
                    continue;
                };
                let shared_pt = cn.pt_a.point_idx();
                push_tangent_residuals(
                    prob.sketch,
                    prob.plane_frame,
                    ax_x,
                    ax_y,
                    ax_z,
                    ta,
                    tb,
                    shared_pt,
                    &prob.base_pts,
                    out_pts,
                    fallback_n,
                    1.4_f64,
                    out_r,
                );
            }
            SketchConstraintKind::Symmetry => {
                let (Some(pa), Some(pb)) = (resolve_anchor(cn.pt_a), resolve_anchor(cn.pt_b))
                else {
                    continue;
                };
                let mid = [
                    0.5 * (pa[0] + pb[0]),
                    0.5 * (pa[1] + pb[1]),
                    0.5 * (pa[2] + pb[2]),
                ];
                let w = 1.45_f64;
                if let Some(axis_tgt) = cn.edge_target {
                    if let Some((l0, ldir)) = resolve_target_line_f64(
                        prob.sketch,
                        prob.plane_frame,
                        ax_x,
                        ax_y,
                        ax_z,
                        axis_tgt,
                        out_pts,
                    ) {
                        // 1. Midpoint lies on symmetry line/axis
                        let wm = sub3(mid, l0);
                        let perp_m = sub3(wm, scale3(ldir, dot3(wm, ldir)));
                        if prob.plane_frame.is_some() {
                            let pn = normalize3(cross3(ax_z, ldir));
                            out_r.push(w * dot3(wm, pn));
                        } else {
                            out_r.push(w * perp_m[0]);
                            out_r.push(w * perp_m[1]);
                            out_r.push(w * perp_m[2]);
                        }
                        // 2. Chord (pb - pa) is perpendicular to symmetry line/axis
                        let chord = sub3(pb, pa);
                        out_r.push(w * dot3(chord, ldir));
                    }
                } else if let Some(pc) = cn.pt_c.and_then(resolve_anchor) {
                    if let Some(pd) = cn.pt_d.and_then(resolve_anchor) {
                        let e = sub3(pd, pc);
                        let le = norm3(e);
                        if le > 1e-6 {
                            let ldir = scale3(e, 1.0 / le);
                            let wm = sub3(mid, pc);
                            if prob.plane_frame.is_some() {
                                let pn = normalize3(cross3(ax_z, ldir));
                                out_r.push(w * dot3(wm, pn));
                            } else {
                                let perp_m = sub3(wm, scale3(ldir, dot3(wm, ldir)));
                                out_r.push(w * perp_m[0]);
                                out_r.push(w * perp_m[1]);
                                out_r.push(w * perp_m[2]);
                            }
                            out_r.push(w * dot3(sub3(pb, pa), ldir));
                        }
                    } else {
                        // Midpoint symmetry around center `pc`: 0.5 * (pa + pb) == pc
                        let diff = sub3(mid, pc);
                        out_r.push(w * dot3(diff, ax_x));
                        out_r.push(w * dot3(diff, ax_y));
                        if prob.plane_frame.is_none() {
                            out_r.push(w * dot3(diff, ax_z));
                        }
                    }
                }
            }
            SketchConstraintKind::Equal => {
                let w = 1.35_f64;
                if let (Some(ta), Some(tb)) = (cn.edge_target, cn.edge_target_b) {
                    let ra = measure_target_size_f64(prob.sketch, ta, out_pts, fallback_n);
                    let rb = measure_target_size_f64(prob.sketch, tb, out_pts, fallback_n);
                    if let (Some(va), Some(vb)) = (ra, rb) {
                        out_r.push(w * (va - vb));
                    }
                } else if let (Some(pa), Some(pb), Some(pc), Some(pd)) = (
                    resolve_anchor(cn.pt_a),
                    resolve_anchor(cn.pt_b),
                    cn.pt_c.and_then(resolve_anchor),
                    cn.pt_d.and_then(resolve_anchor),
                ) {
                    let l1 = norm3(sub3(pb, pa));
                    let l2 = norm3(sub3(pd, pc));
                    out_r.push(w * (l1 - l2));
                }
            }
            SketchConstraintKind::Angle => {
                if cn.pt_a == cn.pt_b {
                    continue;
                }
                let (Some(pa), Some(pb)) = (resolve_anchor(cn.pt_a), resolve_anchor(cn.pt_b))
                else {
                    continue;
                };
                let Some(pc_a) = cn.pt_c else {
                    continue;
                };
                let (u_raw, v_raw) = if let Some(pd_a) = cn.pt_d {
                    if pc_a == pd_a {
                        continue;
                    }
                    let (Some(pc), Some(pd)) = (resolve_anchor(pc_a), resolve_anchor(pd_a)) else {
                        continue;
                    };
                    (
                        [pb[0] - pa[0], pb[1] - pa[1], pb[2] - pa[2]],
                        [pd[0] - pc[0], pd[1] - pc[1], pd[2] - pc[2]],
                    )
                } else {
                    if pc_a == cn.pt_a || pc_a == cn.pt_b {
                        continue;
                    }
                    let Some(pc) = resolve_anchor(pc_a) else {
                        continue;
                    };
                    (
                        [pa[0] - pb[0], pa[1] - pb[1], pa[2] - pb[2]],
                        [pc[0] - pb[0], pc[1] - pb[1], pc[2] - pb[2]],
                    )
                };
                let rot_n_v3 =
                    prob.sketch
                        .angle_constraint_normal_for_pts(cn, out_pts, prob.ax_z);
                let rot_n = normalize3([rot_n_v3.x as f64, rot_n_v3.y as f64, rot_n_v3.z as f64]);
                let u_p_vec = sub3(u_raw, scale3(rot_n, dot3(u_raw, rot_n)));
                let v_p_vec = sub3(v_raw, scale3(rot_n, dot3(v_raw, rot_n)));
                let lu = norm3(u_p_vec);
                let lv = norm3(v_p_vec);
                if lu <= 1e-6 || lv <= 1e-6 {
                    out_r.push(0.0);
                    if let Some(ref mut ang_out) = out_angle_errs {
                        while ang_out.len() < ci {
                            ang_out.push(None);
                        }
                        ang_out.push(None);
                    }
                    continue;
                }
                let u_p = scale3(u_p_vec, 1.0 / lu);
                let v_p = scale3(v_p_vec, 1.0 / lv);
                let tgt_rad = (normalize_angle_360(tgt_angle) as f64).to_radians();
                let signed_tgt = if cn.inverted { -tgt_rad } else { tgt_rad };
                let (s_th, c_th) = signed_tgt.sin_cos();
                let n_x_u = cross3(rot_n, u_p);
                let u_tgt = [
                    u_p[0] * c_th + n_x_u[0] * s_th,
                    u_p[1] * c_th + n_x_u[1] * s_th,
                    u_p[2] * c_th + n_x_u[2] * s_th,
                ];
                let w_tgt = cross3(rot_n, u_tgt);
                let mut err = dot3(w_tgt, v_p).atan2(dot3(u_tgt, v_p));
                let tau = std::f64::consts::TAU;
                let pi = std::f64::consts::PI;
                if let Some(prev_errs) = ref_angle_errs
                    && let Some(Some(prev_e)) = prev_errs.get(ci).copied()
                {
                    // Unwrap around base iterate so finite-difference never jumps across ±pi branch cut.
                    while err - prev_e > pi {
                        err -= tau;
                    }
                    while err - prev_e < -pi {
                        err += tau;
                    }
                }
                if let Some(ref mut ang_out) = out_angle_errs {
                    while ang_out.len() < ci {
                        ang_out.push(None);
                    }
                    ang_out.push(Some(err));
                }
                let arm_scale = (0.5 * (lu + lv)).max(0.25);
                out_r.push(err * arm_scale);
            }
        }
    }

    // Intrinsic 3-point perpendicular-radii Circle/Ellipse structural residuals:
    // `(P1 - C) ⊥ (P2 - C)` is always enforced structurally anywhere in 3D without needing explicit
    // angle constraints. Equal radii form a Circle; unequal radii form an Ellipse.
    for &(arr, conic_n) in &prob.active_conics {
        let [ic, i1, i2] = arr;
        let pc = [out_pts[ic].x as f64, out_pts[ic].y as f64, out_pts[ic].z as f64];
        let p1 = [out_pts[i1].x as f64, out_pts[i1].y as f64, out_pts[i1].z as f64];
        let p2 = [out_pts[i2].x as f64, out_pts[i2].y as f64, out_pts[i2].z as f64];
        let w_struct = 4.0_f64;

        let u = sub3(p1, pc);
        let v = sub3(p2, pc);
        let l1 = norm3(u);
        let l2 = norm3(v);
        let scale = l1.max(l2).max(0.1);
        out_r.push(w_struct * dot3(u, v) / scale);

        // Gentle center stability anchor when not dragging the center directly so radius
        // dimension edits scale smoothly around C without drifting.
        let center_dragged = prob.drag_targets.iter().any(|&(di, _)| di == ic);
        if !center_dragged {
            let bc = prob.base_pts[ic];
            let w_c = 0.06_f64;
            out_r.push(w_c * (pc[0] - bc.x as f64));
            out_r.push(w_c * (pc[1] - bc.y as f64));
            if prob.plane_frame.is_none() {
                out_r.push(w_c * (pc[2] - bc.z as f64));
            }
        }
        // Gentle orientation/plane stability when not dragging rim points directly in 3D
        let any_rim_dragged = prob
            .drag_targets
            .iter()
            .any(|&(di, _)| di == i1 || di == i2);
        if !any_rim_dragged {
            if prob.plane_frame.is_none() {
                let cn = [conic_n.x as f64, conic_n.y as f64, conic_n.z as f64];
                out_r.push(0.04 * dot3(u, cn));
                out_r.push(0.04 * dot3(v, cn));
            }
            let base_u = prob.base_pts[i1] - prob.base_pts[ic];
            if let Some(u0) = base_u.try_normalize()
                && let Some(v0) = conic_n.cross(u0).try_normalize()
            {
                let v0d = [v0.x as f64, v0.y as f64, v0.z as f64];
                out_r.push(0.025 * dot3(u, v0d) / l1.max(0.1));
            }
        }
    }

    if !prob.drag_targets.is_empty() {
        let vis = prob.drag_workplane.visible_world_axes();
        let w_vis = 0.025_f64;
        let w_depth = 0.12_f64;
        for &(pi, tgt) in &prob.drag_targets {
            if let Some(&cur) = out_pts.get(pi) {
                let wx = if vis[0] { w_vis } else { w_depth };
                let wy = if vis[1] { w_vis } else { w_depth };
                let wz = if vis[2] { w_vis } else { w_depth };
                out_r.push(wx * (cur.x as f64 - tgt.x as f64));
                out_r.push(wy * (cur.y as f64 - tgt.y as f64));
                out_r.push(wz * (cur.z as f64 - tgt.z as f64));
            }
        }
    }

    let mut cost = 0.0_f64;
    for &rv in out_r.iter() {
        cost += rv * rv;
    }
    0.5 * cost
}

fn evaluate_target_poly_with_pts(
    sketch: &SketchData,
    target: EdgeTargetRef,
    pts: &[Vec3],
    n: Vec3,
) -> Vec<Vec3> {
    let mut cache = HashMap::new();
    sketch.evaluate_target_raw_polyline_cached(target, pts, n, 0.008, &mut cache, 0)
}

fn polyline_arc_length(pts: &[Vec3]) -> f32 {
    pts.windows(2).map(|w| w[0].distance(w[1])).sum()
}

fn sync_outputs_back(sketch: &mut SketchData, pts: &[Vec3], vals: &[(f32, f32, f32, f32, f32)]) {
    for (i, slot) in sketch.points.iter_mut().enumerate() {
        if let Some(&p) = pts.get(i) {
            *slot = sketch.support.project_point(p).to_array();
        }
    }
    for (i, cn) in sketch.constraints.iter_mut().enumerate() {
        if cn.is_reference {
            continue;
        }
        let Some(&(vd, vx, vy, vz, va)) = vals.get(i) else {
            continue;
        };
        if cn.ref_direct.is_some() {
            cn.target_direct = vd;
        }
        if cn.ref_x.is_some() {
            cn.target_x = vx;
        }
        if cn.ref_y.is_some() {
            cn.target_y = vy;
        }
        if cn.ref_z.is_some() {
            cn.target_z = vz;
        }
        if cn.ref_angle.is_some() {
            cn.target_angle_deg = va;
        }
    }
}

fn solve_spd_cholesky(a: &mut [f64], b: &[f64], n: usize) -> Option<Vec<f64>> {
    // In-place Cholesky L L^T where lower triangle of `a` stores L.
    for i in 0..n {
        for j in 0..=i {
            let mut sum = a[i * n + j];
            for k in 0..j {
                sum -= a[i * n + k] * a[j * n + k];
            }
            if i == j {
                if sum <= 1e-18 || !sum.is_finite() {
                    return None;
                }
                a[i * n + j] = sum.sqrt();
            } else {
                a[i * n + j] = sum / a[j * n + j];
            }
        }
    }
    let mut y = vec![0.0_f64; n];
    for i in 0..n {
        let mut sum = b[i];
        for k in 0..i {
            sum -= a[i * n + k] * y[k];
        }
        y[i] = sum / a[i * n + i];
    }
    let mut x = vec![0.0_f64; n];
    for i in (0..n).rev() {
        let mut sum = y[i];
        for k in (i + 1)..n {
            sum -= a[k * n + i] * x[k];
        }
        x[i] = sum / a[i * n + i];
    }
    Some(x)
}

#[inline]
fn dot3(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

#[inline]
fn sub3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

#[inline]
fn scale3(a: [f64; 3], s: f64) -> [f64; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}

#[inline]
fn cross3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

#[inline]
fn norm3(a: [f64; 3]) -> f64 {
    dot3(a, a).sqrt()
}

#[inline]
fn normalize3(a: [f64; 3]) -> [f64; 3] {
    let l = norm3(a);
    if l > 1e-12 {
        scale3(a, 1.0 / l)
    } else {
        [0.0, 0.0, 1.0]
    }
}

#[inline]
fn add3(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

#[inline]
fn v3_to_f64(v: Vec3) -> [f64; 3] {
    [v.x as f64, v.y as f64, v.z as f64]
}

/// Computes exact 3D circumcenter `(center, radius, normal)` for a 3-point Arc `[p0, pm, p1]`.
fn circumcircle_3pt_f64(p0: [f64; 3], pm: [f64; 3], p1: [f64; 3]) -> Option<([f64; 3], f64, [f64; 3])> {
    let a = sub3(pm, p0);
    let b = sub3(p1, p0);
    let axb = cross3(a, b);
    let denom = 2.0 * dot3(axb, axb);
    if denom <= 1e-12 {
        return None;
    }
    let a2 = dot3(a, a);
    let b2 = dot3(b, b);
    let term1 = scale3(cross3(axb, a), b2);
    let term2 = scale3(cross3(b, axb), a2);
    let rel = scale3(add3(term1, term2), 1.0 / denom);
    let r = norm3(rel);
    if !r.is_finite() || r > 1e5 {
        return None;
    }
    Some((add3(p0, rel), r, normalize3(axb)))
}

/// Resolves an `EdgeFixTarget` to an infinite line `(origin, unit_dir)` when it is a straight edge, axis, or gridline.
fn resolve_target_line_f64(
    sketch: &SketchData,
    plane_frame: Option<(Vec3, Vec3, Vec3, Vec3)>,
    ax_x: [f64; 3],
    ax_y: [f64; 3],
    ax_z: [f64; 3],
    target: EdgeFixTarget,
    pts: &[Vec3],
) -> Option<([f64; 3], [f64; 3])> {
    let o_plane = plane_frame.map(|(o, ..)| v3_to_f64(o)).unwrap_or([0.0; 3]);
    match target {
        EdgeFixTarget::SegmentEdge { .. } | EdgeFixTarget::CurveSegment(_) => {
            let (ea, eb) = sketch.resolve_edge_fix_target_endpoints(target)?;
            let p0 = v3_to_f64(*pts.get(ea)?);
            let p1 = v3_to_f64(*pts.get(eb)?);
            let d = sub3(p1, p0);
            let len = norm3(d);
            (len > 1e-7).then(|| (p0, scale3(d, 1.0 / len)))
        }
        EdgeFixTarget::GlobalAxis(ax) => {
            let dir = match ax {
                ConstraintAxisRef::X => [1.0, 0.0, 0.0],
                ConstraintAxisRef::Y => [0.0, 1.0, 0.0],
                ConstraintAxisRef::Z => [0.0, 0.0, 1.0],
            };
            Some(([0.0; 3], dir))
        }
        EdgeFixTarget::LocalDatumAxis(ax) => {
            let dir = match ax {
                ConstraintAxisRef::X => ax_x,
                ConstraintAxisRef::Y => ax_y,
                ConstraintAxisRef::Z => ax_z,
            };
            Some((o_plane, normalize3(dir)))
        }
        EdgeFixTarget::GridLine {
            is_local,
            slide_axis,
            offset_a,
            offset_b,
        } => {
            let (o, ux, uy, uz) = if is_local {
                (o_plane, ax_x, ax_y, ax_z)
            } else {
                ([0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0])
            };
            let oa = offset_a as f64;
            let ob = offset_b as f64;
            match slide_axis {
                ConstraintAxisRef::X => Some((add3(o, add3(scale3(uy, oa), scale3(uz, ob))), ux)),
                ConstraintAxisRef::Y => Some((add3(o, add3(scale3(ux, oa), scale3(uz, ob))), uy)),
                ConstraintAxisRef::Z => Some((add3(o, add3(scale3(ux, oa), scale3(uy, ob))), uz)),
            }
        }
        EdgeFixTarget::SplitPiece { .. } => None,
    }
}

/// Resolves a conic / circular arc target into `(center, u_unit, r1, v_unit, r2, normal)`.
fn resolve_target_conic_f64(
    sketch: &SketchData,
    target: EdgeFixTarget,
    pts: &[Vec3],
    fallback_n: Vec3,
) -> Option<([f64; 3], [f64; 3], f64, [f64; 3], f64, [f64; 3])> {
    let EdgeFixTarget::CurveSegment(seg_id) = target else {
        return None;
    };
    let seg = sketch.segments.iter().find(|s| s.id == seg_id)?;
    match seg.kind {
        CurvePrimitiveKind::Circle | CurvePrimitiveKind::Ellipse if seg.point_indices.len() == 3 => {
            let c = v3_to_f64(*pts.get(seg.point_indices[0])?);
            let p1 = v3_to_f64(*pts.get(seg.point_indices[1])?);
            let p2 = v3_to_f64(*pts.get(seg.point_indices[2])?);
            let u_vec = sub3(p1, c);
            let r1 = norm3(u_vec);
            if r1 <= 1e-6 {
                return None;
            }
            let u = scale3(u_vec, 1.0 / r1);
            let v_raw = sub3(p2, c);
            let r2 = norm3(v_raw).max(1e-6);
            let v_orth = sub3(v_raw, scale3(u, dot3(v_raw, u)));
            let v = if norm3(v_orth) > 1e-6 {
                normalize3(v_orth)
            } else {
                normalize3(cross3(v3_to_f64(fallback_n), u))
            };
            let n = normalize3(cross3(u, v));
            Some((c, u, r1, v, r2, n))
        }
        CurvePrimitiveKind::ArcThreePoint | CurvePrimitiveKind::ArcTwoAndMidPoint
            if seg.point_indices.len() >= 3 => {
            let p0 = v3_to_f64(*pts.get(seg.point_indices[0])?);
            let pm = v3_to_f64(*pts.get(seg.point_indices[1])?);
            let p1 = v3_to_f64(*pts.get(seg.point_indices[2])?);
            let (c, r, n) = circumcircle_3pt_f64(p0, pm, p1)?;
            let u = normalize3(sub3(p0, c));
            let v = normalize3(cross3(n, u));
            Some((c, u, r, v, r, n))
        }
        _ => None,
    }
}

/// Closest point on a polyline `(closest_pos, unit_tangent)` in `f64` for smooth curve Edge Fix residuals.
fn closest_point_on_poly_f64(poly: &[Vec3], p: [f64; 3]) -> Option<([f64; 3], [f64; 3])> {
    if poly.len() < 2 {
        return None;
    }
    let mut best_d2 = f64::MAX;
    let mut best_q = v3_to_f64(poly[0]);
    let mut best_t = [1.0, 0.0, 0.0];
    for w in poly.windows(2) {
        let a = v3_to_f64(w[0]);
        let b = v3_to_f64(w[1]);
        let ab = sub3(b, a);
        let l2 = dot3(ab, ab);
        let t = if l2 > 1e-14 {
            (dot3(sub3(p, a), ab) / l2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let q = add3(a, scale3(ab, t));
        let d = sub3(p, q);
        let d2 = dot3(d, d);
        if d2 < best_d2 {
            best_d2 = d2;
            best_q = q;
            best_t = if l2 > 1e-14 {
                scale3(ab, 1.0 / l2.sqrt())
            } else {
                best_t
            };
        }
    }
    Some((best_q, best_t))
}

#[allow(clippy::too_many_arguments)]
fn push_point_on_target_residuals(
    sketch: &SketchData,
    plane_frame: Option<(Vec3, Vec3, Vec3, Vec3)>,
    ax_x: [f64; 3],
    ax_y: [f64; 3],
    ax_z: [f64; 3],
    pa: [f64; 3],
    target: EdgeFixTarget,
    out_pts: &[Vec3],
    fallback_n: Vec3,
    weight: f64,
    out_r: &mut Vec<f64>,
) {
    // 1. Exact analytic Circle / Ellipse / Arc3Pt residual
    if let Some((c, u, r1, v, r2, n)) = resolve_target_conic_f64(sketch, target, out_pts, fallback_n) {
        let d = sub3(pa, c);
        let du = dot3(d, u);
        let dv = dot3(d, v);
        let k = ((du / r1).powi(2) + (dv / r2).powi(2)).sqrt();
        let mean_r = 0.5 * (r1 + r2);
        out_r.push(weight * (k - 1.0) * mean_r);
        if plane_frame.is_none() {
            out_r.push(weight * dot3(d, n));
        }
        return;
    }

    // 2. Exact straight line / Global Axis / Local Datum Axis / GridLine residual
    if let Some((l0, ldir)) = resolve_target_line_f64(sketch, plane_frame, ax_x, ax_y, ax_z, target, out_pts) {
        let w = sub3(pa, l0);
        if plane_frame.is_some() {
            // Project line direction into datum plane (handles tilted GlobalAxis cleanly too)
            let d_in = sub3(ldir, scale3(ax_z, dot3(ldir, ax_z)));
            if norm3(d_in) > 1e-5 {
                let d_u = normalize3(d_in);
                let pn = normalize3(cross3(ax_z, d_u));
                out_r.push(weight * dot3(w, pn));
            } else {
                // Global axis perpendicular to datum plane -> point fixed to intersection of axis with plane
                out_r.push(weight * dot3(w, ax_x));
                out_r.push(weight * dot3(w, ax_y));
            }
        } else {
            // C-infinity smooth 3D perpendicular distance vector (rank 2, zero basis flips!)
            let perp = sub3(w, scale3(ldir, dot3(w, ldir)));
            out_r.push(weight * perp[0]);
            out_r.push(weight * perp[1]);
            out_r.push(weight * perp[2]);
        }
        return;
    }

    // 3. General curve (Bezier, BSpline, multi-point Polyline, SplitPiece) via live evaluated polyline
    let edge_ref = match target {
        EdgeFixTarget::CurveSegment(sid) => Some(EdgeTargetRef::Segment(sid)),
        EdgeFixTarget::SplitPiece {
            split_id,
            piece_idx,
        } => Some(EdgeTargetRef::SplitPiece {
            split_id,
            piece_idx,
        }),
        _ => None,
    };
    if let Some(er) = edge_ref {
        let mut cache = HashMap::new();
        let poly = sketch.evaluate_target_raw_polyline_cached(er, out_pts, fallback_n, 0.025, &mut cache, 0);
        if let Some((q, _)) = closest_point_on_poly_f64(&poly, pa) {
            let diff = sub3(pa, q);
            if plane_frame.is_some() {
                out_r.push(weight * dot3(diff, ax_x));
                out_r.push(weight * dot3(diff, ax_y));
            } else {
                out_r.push(weight * diff[0]);
                out_r.push(weight * diff[1]);
                out_r.push(weight * diff[2]);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn push_tangent_residuals(
    sketch: &SketchData,
    plane_frame: Option<(Vec3, Vec3, Vec3, Vec3)>,
    ax_x: [f64; 3],
    ax_y: [f64; 3],
    ax_z: [f64; 3],
    ta: EdgeFixTarget,
    tb: EdgeFixTarget,
    shared_pt: Option<usize>,
    base_pts: &[Vec3],
    out_pts: &[Vec3],
    fallback_n: Vec3,
    weight: f64,
    out_r: &mut Vec<f64>,
) {
    let conic_a = resolve_target_conic_f64(sketch, ta, out_pts, fallback_n);
    let conic_b = resolve_target_conic_f64(sketch, tb, out_pts, fallback_n);
    let line_a = resolve_target_line_f64(sketch, plane_frame, ax_x, ax_y, ax_z, ta, out_pts);
    let line_b = resolve_target_line_f64(sketch, plane_frame, ax_x, ax_y, ax_z, tb, out_pts);

    // Case 1: Line + Circle/Ellipse/Arc tangency
    let line_conic = match (line_a, conic_b, line_b, conic_a) {
        (Some(ln), Some(co), _, _) => Some((ln, co, tb)),
        (_, _, Some(ln), Some(co)) => Some((ln, co, ta)),
        _ => None,
    };
    if let Some(((l0, ldir), (c, u, r1, v, r2, cn), conic_tgt)) = line_conic {
        // Perpendicular unit vector `m` from line to conic center inside conic plane
        let w = sub3(c, l0);
        let perp_vec = sub3(w, scale3(ldir, dot3(w, ldir)));
        let dist = norm3(perp_vec);
        let m = if dist > 1e-6 {
            scale3(perp_vec, 1.0 / dist)
        } else {
            normalize3(cross3(cn, ldir))
        };
        // Exact support function of ellipse/circle in direction `m`: h(m) = sqrt((r1*(m·u))^2 + (r2*(m·v))^2)
        let h_m = ((r1 * dot3(m, u)).powi(2) + (r2 * dot3(m, v)).powi(2)).sqrt();
        out_r.push(weight * (dist - h_m));
        if plane_frame.is_none() {
            // Keep line direction coplanar with 3D circle/ellipse plane
            out_r.push(weight * dot3(ldir, cn) * 0.5 * (r1 + r2));
        }
        if let Some(sp) = shared_pt
            && let Some(&sp_v) = out_pts.get(sp)
        {
            push_point_on_target_residuals(
                sketch,
                plane_frame,
                ax_x,
                ax_y,
                ax_z,
                v3_to_f64(sp_v),
                conic_tgt,
                out_pts,
                fallback_n,
                weight,
                out_r,
            );
        }
        return;
    }

    // Case 2: Circle/Arc + Circle/Arc tangency
    if let (Some((c1, _, r1a, _, r1b, n1)), Some((c2, _, r2a, _, r2b, _))) = (conic_a, conic_b) {
        let r1 = 0.5 * (r1a + r1b);
        let r2 = 0.5 * (r2a + r2b);
        let d_cur = norm3(sub3(c2, c1));
        // Decide external vs internal tangency consistently from base_pts
        let ext_d = r1 + r2;
        let int_d = (r1 - r2).abs();
        let d_base = resolve_target_conic_f64(sketch, ta, base_pts, fallback_n)
            .zip(resolve_target_conic_f64(sketch, tb, base_pts, fallback_n))
            .map(|((bc1, ..), (bc2, ..))| norm3(sub3(bc2, bc1)))
            .unwrap_or(d_cur);
        let tgt_d = if (d_base - int_d).abs() < (d_base - ext_d).abs() && int_d > 1e-4 {
            int_d
        } else {
            ext_d
        };
        out_r.push(weight * (d_cur - tgt_d));
        if plane_frame.is_none() {
            out_r.push(weight * dot3(sub3(c2, c1), n1));
        }
        return;
    }

    // Case 3: General curve + curve / line + curve G1 tangency at shared or closest point
    let eval_tan = |tgt: EdgeFixTarget, ref_p: [f64; 3]| -> Option<([f64; 3], [f64; 3])> {
        if let Some((l0, ldir)) = resolve_target_line_f64(sketch, plane_frame, ax_x, ax_y, ax_z, tgt, out_pts) {
            let w = sub3(ref_p, l0);
            let q = add3(l0, scale3(ldir, dot3(w, ldir)));
            return Some((q, ldir));
        }
        let er = match tgt {
            EdgeFixTarget::CurveSegment(sid) => Some(EdgeTargetRef::Segment(sid)),
            EdgeFixTarget::SplitPiece {
                split_id,
                piece_idx,
            } => Some(EdgeTargetRef::SplitPiece {
                split_id,
                piece_idx,
            }),
            _ => None,
        }?;
        let mut cache = HashMap::new();
        let poly = sketch.evaluate_target_raw_polyline_cached(er, out_pts, fallback_n, 0.025, &mut cache, 0);
        closest_point_on_poly_f64(&poly, ref_p)
    };
    let ref_p = shared_pt
        .and_then(|i| out_pts.get(i).copied())
        .or_else(|| sketch.edge_fix_target_midpoint(ta, out_pts))
        .map(v3_to_f64)
        .unwrap_or([0.0; 3]);
    if let (Some((_, t1)), Some((_, t2))) = (eval_tan(ta, ref_p), eval_tan(tb, ref_p)) {
        let cr = cross3(t1, t2);
        if plane_frame.is_some() {
            out_r.push(weight * dot3(cr, ax_z));
        } else {
            out_r.push(weight * cr[0]);
            out_r.push(weight * cr[1]);
            out_r.push(weight * cr[2]);
        }
    }
}

fn measure_target_size_f64(
    sketch: &SketchData,
    target: EdgeFixTarget,
    pts: &[Vec3],
    fallback_n: Vec3,
) -> Option<f64> {
    if let Some((_, _, r1, _, r2, _)) = resolve_target_conic_f64(sketch, target, pts, fallback_n) {
        return Some(0.5 * (r1 + r2));
    }
    if let Some((ea, eb)) = sketch.resolve_edge_fix_target_endpoints(target) {
        let pa = v3_to_f64(*pts.get(ea)?);
        let pb = v3_to_f64(*pts.get(eb)?);
        return Some(norm3(sub3(pb, pa)));
    }
    None
}

/// Computes exact remaining Degrees of Freedom (DOF), per-vertex FreeCAD constraint status
/// (`Free`, `FullyConstrained`, `Conflicting`), and conflicting/redundant constraint IDs
/// via finite-difference Jacobian RREF (Reduced Row Echelon Form) analysis.
pub fn analyze_sketch_dof(sketch: &SketchData) -> SketchSolverDiagnostics {
    let n_pts = sketch.points.len();
    if n_pts == 0 {
        return SketchSolverDiagnostics::default();
    }

    let pts = sketch.vec3_points();
    let (ax_x, ax_y, ax_z) = sketch.constraint_local_axes();
    let plane_frame = sketch.support.frame();
    let fallback_n = plane_frame.map(|(_, _, _, n)| n).unwrap_or(ax_z);

    let mut fixed_pts = vec![false; n_pts];
    for cn in &sketch.constraints {
        if !cn.is_reference
            && cn.kind == SketchConstraintKind::Fixed
            && let ConstraintAnchor::Point(idx) = cn.pt_a
            && idx < n_pts
        {
            fixed_pts[idx] = true;
        }
    }

    let mut pin_order: Vec<usize> = sketch
        .point_pins
        .keys()
        .copied()
        .filter(|&i| i < n_pts && !fixed_pts[i] && sketch.find_blend_endpoint_owner(i).is_none())
        .collect();
    pin_order.sort_by_key(|i| match sketch.point_pins[i].target {
        EdgeTargetRef::Segment(_) => 0u8,
        EdgeTargetRef::Chain(_) => 1u8,
        EdgeTargetRef::SplitPiece { .. } => 2u8,
    });
    let mut host_polys_base: HashMap<EdgeTargetRef, Vec<Vec3>> = HashMap::new();
    for &pi in &pin_order {
        let tgt = sketch.point_pins[&pi].target;
        host_polys_base
            .entry(tgt)
            .or_insert_with(|| evaluate_target_poly_with_pts(sketch, tgt, &pts, fallback_n));
    }

    let mut vars = Vec::new();
    let mut q0 = Vec::new();
    let mut q_min = Vec::new();
    let mut q_max = Vec::new();
    let mut pt_var_ranges: Vec<(usize, usize)> = vec![(0, 0); n_pts];
    for i in 0..n_pts {
        let start = q0.len();
        if !fixed_pts[i] && sketch.find_blend_endpoint_owner(i).is_none() {
            push_point_dof(
                sketch,
                i,
                &pts,
                plane_frame,
                &host_polys_base,
                &mut vars,
                &mut q0,
                &mut q_min,
                &mut q_max,
            );
        }
        pt_var_ranges[i] = (start, q0.len());
    }

    let total_vars = q0.len();
    let mut point_status = vec![PointConstraintStatus::Free; n_pts];
    for i in 0..n_pts {
        if pt_var_ranges[i].0 == pt_var_ranges[i].1 {
            point_status[i] = PointConstraintStatus::FullyConstrained;
        }
    }

    // Collect structural 3-pt conics (always impose 1 hard perpendicularity equation)
    let mut active_conics: Vec<([usize; 3], Vec3)> = Vec::new();
    for seg in &sketch.segments {
        if matches!(seg.kind, CurvePrimitiveKind::Circle | CurvePrimitiveKind::Ellipse)
            && seg.point_indices.len() == 3
        {
            let arr = [
                seg.point_indices[0],
                seg.point_indices[1],
                seg.point_indices[2],
            ];
            if arr.iter().all(|&i| i < n_pts) && arr[0] != arr[1] && arr[0] != arr[2] && arr[1] != arr[2] {
                let cn_vec = plane_frame
                    .map(|(_, _, _, n)| n)
                    .or_else(|| (pts[arr[1]] - pts[arr[0]]).cross(pts[arr[2]] - pts[arr[0]]).try_normalize())
                    .unwrap_or(fallback_n);
                active_conics.push((arr, cn_vec));
            }
        }
    }

    if total_vars == 0 {
        return SketchSolverDiagnostics {
            dof: 0,
            total_vars: 0,
            constraint_rank: 0,
            state: SketchSolverState::FullyConstrained,
            point_status,
            conflicting_constraint_ids: Vec::new(),
            redundant_constraint_ids: Vec::new(),
        };
    }

    let fixed_vals = sketch.evaluate_effective_constraint_values(&pts);
    let has_ref_links = sketch.constraints.iter().any(|c| {
        !c.is_reference
            && (c.ref_direct.is_some()
                || c.ref_x.is_some()
                || c.ref_y.is_some()
                || c.ref_z.is_some()
                || c.ref_angle.is_some())
    });

    // Helper evaluating ONLY hard constraint residuals (no soft drag or soft conic stability springs)
    let eval_hard_residuals = |q_vec: &[f64],
                               angle_ref_opt: Option<&[Option<f64>]>,
                               out_pts: &mut Vec<Vec3>,
                               out_r: &mut Vec<f64>,
                               out_owners: &mut Vec<Option<u64>>,
                               mut out_ang: Option<&mut Vec<Option<f64>>>| {
        let prob_tmp = SolverProblem {
            sketch,
            base_pts: pts.clone(),
            plane_frame,
            ax_x,
            ax_y,
            ax_z,
            vars: vars.clone(),
            q0: q0.clone(),
            q_min: q_min.clone(),
            q_max: q_max.clone(),
            has_ref_links,
            fixed_vals: fixed_vals.clone(),
            pin_order: pin_order.clone(),
            perturb_dirs: HashMap::new(),
            drag_targets: Vec::new(),
            drag_workplane: WorkplaneKind::Free3D,
            active_conics: Vec::new(),
        };
        out_r.clear();
        out_owners.clear();
        // Evaluate with `active_conics = []` first so we get pure constraint rows cleanly,
        // and also track per-constraint row ranges by evaluating each constraint slice!
        // Fast path: run full `evaluate_problem` without conics for `out_pts` & full `out_r`,
        // then append pure structural conic perpendicularity rows (`dot(u, v) / scale`).
        let _ = evaluate_problem(
            &prob_tmp,
            q_vec,
            angle_ref_opt,
            out_pts,
            out_r,
            out_ang.as_deref_mut(),
        );
        // Append pure 1-equation perpendicularity per 3-pt conic (no soft center/plane anchors!)
        let base_m = out_r.len();
        out_owners.resize(base_m, None);
        for &(arr, _) in &active_conics {
            let [ic, i1, i2] = arr;
            let pc = v3_to_f64(out_pts[ic]);
            let p1 = v3_to_f64(out_pts[i1]);
            let p2 = v3_to_f64(out_pts[i2]);
            let u = sub3(p1, pc);
            let v = sub3(p2, pc);
            let scale = norm3(u).max(norm3(v)).max(0.1);
            out_r.push(dot3(u, v) / scale);
            out_owners.push(None);
        }
    };

    // Check individual constraint residuals for conflict detection
    let mut conflicting_constraint_ids = Vec::new();
    let mut out_pts_check = pts.clone();
    let mut r_single = Vec::new();
    let ax_xd = v3_to_f64(ax_x);
    let ax_yd = v3_to_f64(ax_y);
    let ax_zd = v3_to_f64(ax_z);
    let resolve_a = |a: ConstraintAnchor| -> Option<[f64; 3]> {
        let p = match a {
            ConstraintAnchor::Point(i) => pts.get(i).copied()?,
            ConstraintAnchor::WorldOrigin => Vec3::ZERO,
            ConstraintAnchor::PlaneOrigin => plane_frame.map(|(o, ..)| o).unwrap_or(Vec3::ZERO),
        };
        Some(v3_to_f64(p))
    };
    for (ci, cn) in sketch.constraints.iter().enumerate() {
        if cn.is_reference || cn.kind == SketchConstraintKind::Fixed {
            continue;
        }
        r_single.clear();
        let (tgt_direct, tgt_x, tgt_y, tgt_z, tgt_angle) = fixed_vals[ci];
        match cn.kind {
            SketchConstraintKind::Distance => {
                if let (Some(pa), Some(pb)) = (resolve_a(cn.pt_a), resolve_a(cn.pt_b)) {
                    let d = sub3(pb, pa);
                    if cn.direct {
                        r_single.push(norm3(d) - (tgt_direct as f64).max(0.0));
                    } else {
                        if cn.enable_x {
                            r_single.push(dot3(d, ax_xd) - tgt_x as f64);
                        }
                        if cn.enable_y {
                            r_single.push(dot3(d, ax_yd) - tgt_y as f64);
                        }
                        if cn.enable_z {
                            r_single.push(dot3(d, ax_zd) - tgt_z as f64);
                        }
                    }
                }
            }
            SketchConstraintKind::Coincident => {
                if let (Some(pa), Some(pb)) = (resolve_a(cn.pt_a), resolve_a(cn.pt_b)) {
                    r_single.push(norm3(sub3(pb, pa)));
                }
            }
            SketchConstraintKind::PointOnObject => {
                if let (Some(pa), Some(target)) = (resolve_a(cn.pt_a), cn.edge_target) {
                    push_point_on_target_residuals(
                        sketch,
                        plane_frame,
                        ax_xd,
                        ax_yd,
                        ax_zd,
                        pa,
                        target,
                        &pts,
                        fallback_n,
                        1.0,
                        &mut r_single,
                    );
                }
            }
            SketchConstraintKind::Horizontal => {
                if let (Some(pa), Some(pb)) = (resolve_a(cn.pt_a), resolve_a(cn.pt_b)) {
                    let d = sub3(pb, pa);
                    let perp = if plane_frame.is_some() {
                        ax_yd
                    } else {
                        match cn.workplane {
                            WorkplaneKind::YZ | WorkplaneKind::XZ => [0.0, 0.0, 1.0],
                            WorkplaneKind::XY | WorkplaneKind::Free3D => [0.0, 1.0, 0.0],
                        }
                    };
                    r_single.push(dot3(d, perp));
                }
            }
            SketchConstraintKind::Vertical => {
                if let (Some(pa), Some(pb)) = (resolve_a(cn.pt_a), resolve_a(cn.pt_b)) {
                    let d = sub3(pb, pa);
                    let perp = if plane_frame.is_some() {
                        ax_xd
                    } else {
                        match cn.workplane {
                            WorkplaneKind::YZ => [0.0, 1.0, 0.0],
                            WorkplaneKind::XY | WorkplaneKind::XZ | WorkplaneKind::Free3D => [1.0, 0.0, 0.0],
                        }
                    };
                    r_single.push(dot3(d, perp));
                }
            }
            SketchConstraintKind::Parallel => {
                if let (Some(pa), Some(pb), Some(pc), Some(pd)) = (
                    resolve_a(cn.pt_a),
                    resolve_a(cn.pt_b),
                    cn.pt_c.and_then(resolve_a),
                    cn.pt_d.and_then(resolve_a),
                ) {
                    let du = normalize3(sub3(pb, pa));
                    let dv = normalize3(sub3(pd, pc));
                    r_single.push(norm3(cross3(du, dv)));
                }
            }
            SketchConstraintKind::Perpendicular => {
                if let (Some(pa), Some(pb), Some(pc), Some(pd)) = (
                    resolve_a(cn.pt_a),
                    resolve_a(cn.pt_b),
                    cn.pt_c.and_then(resolve_a),
                    cn.pt_d.and_then(resolve_a),
                ) {
                    let du = normalize3(sub3(pb, pa));
                    let dv = normalize3(sub3(pd, pc));
                    r_single.push(dot3(du, dv));
                }
            }
            SketchConstraintKind::Tangent => {
                if let (Some(ta), Some(tb)) = (cn.edge_target, cn.edge_target_b) {
                    push_tangent_residuals(
                        sketch,
                        plane_frame,
                        ax_xd,
                        ax_yd,
                        ax_zd,
                        ta,
                        tb,
                        cn.pt_a.point_idx(),
                        &pts,
                        &pts,
                        fallback_n,
                        1.0,
                        &mut r_single,
                    );
                }
            }
            SketchConstraintKind::Symmetry => {
                if let (Some(pa), Some(pb)) = (resolve_a(cn.pt_a), resolve_a(cn.pt_b)) {
                    let mid = scale3(add3(pa, pb), 0.5);
                    if let Some(at) = cn.edge_target
                        && let Some((l0, ldir)) =
                            resolve_target_line_f64(sketch, plane_frame, ax_xd, ax_yd, ax_zd, at, &pts)
                    {
                        let wm = sub3(mid, l0);
                        let perp = sub3(wm, scale3(ldir, dot3(wm, ldir)));
                        r_single.push(norm3(perp));
                        r_single.push(dot3(sub3(pb, pa), ldir));
                    } else if let Some(pc) = cn.pt_c.and_then(resolve_a) {
                        r_single.push(norm3(sub3(mid, pc)));
                    }
                }
            }
            SketchConstraintKind::Equal => {
                if let (Some(ta), Some(tb)) = (cn.edge_target, cn.edge_target_b) {
                    if let (Some(va), Some(vb)) = (
                        measure_target_size_f64(sketch, ta, &pts, fallback_n),
                        measure_target_size_f64(sketch, tb, &pts, fallback_n),
                    ) {
                        r_single.push(va - vb);
                    }
                } else if let (Some(pa), Some(pb), Some(pc), Some(pd)) = (
                    resolve_a(cn.pt_a),
                    resolve_a(cn.pt_b),
                    cn.pt_c.and_then(resolve_a),
                    cn.pt_d.and_then(resolve_a),
                ) {
                    r_single.push(norm3(sub3(pb, pa)) - norm3(sub3(pd, pc)));
                }
            }
            SketchConstraintKind::Angle => {
                let cur_deg = sketch.measured_angle_deg_for_pts(cn, &pts, fallback_n);
                let mut diff = (cur_deg - normalize_angle_360(tgt_angle)).rem_euclid(360.0);
                if diff > 180.0 {
                    diff = 360.0 - diff;
                }
                r_single.push((diff as f64).to_radians());
            }
            SketchConstraintKind::Fixed => {}
        }
        let max_err = r_single.iter().fold(0.0_f64, |a, &v| a.max(v.abs()));
        if max_err > 2.5e-2 {
            conflicting_constraint_ids.push(cn.id);
            for pi in sketch.constraint_referenced_points(cn) {
                if pi < n_pts {
                    point_status[pi] = PointConstraintStatus::Conflicting;
                }
            }
        }
    }

    let mut r0 = Vec::new();
    let mut owners = Vec::new();
    let mut ang_refs = Vec::new();
    eval_hard_residuals(&q0, None, &mut out_pts_check, &mut r0, &mut owners, Some(&mut ang_refs));
    let m = r0.len();

    if m == 0 {
        let state = if !conflicting_constraint_ids.is_empty() {
            SketchSolverState::Conflicting
        } else {
            SketchSolverState::UnderConstrained
        };
        return SketchSolverDiagnostics {
            dof: total_vars,
            total_vars,
            constraint_rank: 0,
            state,
            point_status,
            conflicting_constraint_ids,
            redundant_constraint_ids: Vec::new(),
        };
    }

    // Fast fallback for giant sketches (> 240 vars or > 320 equations) to keep viewport 120 FPS
    if total_vars > 240 || m > 320 {
        let rank_est = m.min(total_vars);
        let dof = total_vars.saturating_sub(rank_est);
        let state = if !conflicting_constraint_ids.is_empty() {
            SketchSolverState::Conflicting
        } else if dof == 0 {
            SketchSolverState::FullyConstrained
        } else {
            SketchSolverState::UnderConstrained
        };
        return SketchSolverDiagnostics {
            dof,
            total_vars,
            constraint_rank: rank_est,
            state,
            point_status,
            conflicting_constraint_ids,
            redundant_constraint_ids: Vec::new(),
        };
    }

    // Build row-major Jacobian `mat[row * total_vars + col]`
    let mut mat = vec![0.0_f64; m * total_vars];
    let mut q_pert = q0.clone();
    let mut r_pert = Vec::with_capacity(m);
    let mut owners_tmp = Vec::with_capacity(m);
    let h_base = 1e-6_f64;
    for j in 0..total_vars {
        let step = h_base * (1.0 + q0[j].abs()).min(10.0);
        let delta = if q0[j] + step <= q_max[j] { step } else { -step };
        q_pert[j] = q0[j] + delta;
        eval_hard_residuals(
            &q_pert,
            Some(&ang_refs),
            &mut out_pts_check,
            &mut r_pert,
            &mut owners_tmp,
            None,
        );
        q_pert[j] = q0[j];
        let inv_d = 1.0 / delta;
        let rows = m.min(r_pert.len());
        for i in 0..rows {
            mat[i * total_vars + j] = (r_pert[i] - r0[i]) * inv_d;
        }
    }

    // Reduced Row Echelon Form (RREF) with partial pivoting for exact rank & per-variable nullspace check
    let mut pivot_row = 0usize;
    let mut pivot_cols: Vec<(usize, usize)> = Vec::new();
    let mut is_pivot_col = vec![false; total_vars];
    let eps = 1e-5_f64;
    for col in 0..total_vars {
        if pivot_row >= m {
            break;
        }
        let mut best_r = pivot_row;
        let mut best_v = mat[pivot_row * total_vars + col].abs();
        for r in (pivot_row + 1)..m {
            let v = mat[r * total_vars + col].abs();
            if v > best_v {
                best_v = v;
                best_r = r;
            }
        }
        if best_v <= eps {
            continue;
        }
        if best_r != pivot_row {
            for k in 0..total_vars {
                mat.swap(pivot_row * total_vars + k, best_r * total_vars + k);
            }
        }
        let piv = mat[pivot_row * total_vars + col];
        for k in col..total_vars {
            mat[pivot_row * total_vars + k] /= piv;
        }
        for r in 0..m {
            if r == pivot_row {
                continue;
            }
            let f = mat[r * total_vars + col];
            if f.abs() > 1e-12 {
                for k in col..total_vars {
                    mat[r * total_vars + k] -= f * mat[pivot_row * total_vars + k];
                }
            }
        }
        is_pivot_col[col] = true;
        pivot_cols.push((pivot_row, col));
        pivot_row += 1;
    }

    let rank = pivot_cols.len();
    let dof = total_vars.saturating_sub(rank);

    // Variable `col` has ZERO nullspace motion iff it is a pivot column whose RREF row has zero
    // coefficients on EVERY free (non-pivot) column!
    let mut var_locked = vec![false; total_vars];
    for &(r, pcol) in &pivot_cols {
        let mut depends_on_free = false;
        for c in 0..total_vars {
            if !is_pivot_col[c] && mat[r * total_vars + c].abs() > 1e-4 {
                depends_on_free = true;
                break;
            }
        }
        if !depends_on_free {
            var_locked[pcol] = true;
        }
    }

    for i in 0..n_pts {
        if point_status[i] == PointConstraintStatus::Conflicting {
            continue;
        }
        let (s, e) = pt_var_ranges[i];
        if s == e || (s..e).all(|v| var_locked[v]) {
            point_status[i] = PointConstraintStatus::FullyConstrained;
        }
    }

    // Note: in 3D, `PointOnObject` on a line pushes 3 components (rank 2) and `Parallel` pushes 3 (rank 2),
    // so only flag `OverConstrained` if in 2D Datum mode `m > rank` with explicit constraints!
    let has_redundant = plane_frame.is_some() && m > rank;
    let state = if !conflicting_constraint_ids.is_empty() {
        SketchSolverState::Conflicting
    } else if has_redundant {
        SketchSolverState::OverConstrained
    } else if dof == 0 {
        SketchSolverState::FullyConstrained
    } else {
        SketchSolverState::UnderConstrained
    };

    SketchSolverDiagnostics {
        dof,
        total_vars,
        constraint_rank: rank,
        state,
        point_status,
        conflicting_constraint_ids,
        redundant_constraint_ids: Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cad_sketch::{
        CurvePrimitiveKind, CurveSegment, SketchConstraint, SketchPlaneSupport,
    };

    #[test]
    fn lm_solver_solves_coupled_345_triangle_and_coincident_exact() {
        let mut sk = SketchData {
            support: SketchPlaneSupport::XY,
            ..Default::default()
        };
        let p0 = sk.add_point(Vec3::new(0.0, 0.0, 0.0));
        let p1 = sk.add_point(Vec3::new(1.5, 0.25, 0.0));
        let p2 = sk.add_point(Vec3::new(0.6, 3.2, 0.0));

        sk.constraints.push(SketchConstraint {
            id: 1,
            kind: SketchConstraintKind::Fixed,
            pt_a: ConstraintAnchor::Point(p0),
            fixed_pos: [0.0, 0.0, 0.0],
            ..Default::default()
        });
        sk.constraints.push(SketchConstraint {
            id: 2,
            kind: SketchConstraintKind::Distance,
            pt_a: ConstraintAnchor::Point(p0),
            pt_b: ConstraintAnchor::Point(p1),
            direct: true,
            target_direct: 3.0,
            ..Default::default()
        });
        sk.constraints.push(SketchConstraint {
            id: 3,
            kind: SketchConstraintKind::Distance,
            pt_a: ConstraintAnchor::Point(p0),
            pt_b: ConstraintAnchor::Point(p2),
            direct: true,
            target_direct: 4.0,
            ..Default::default()
        });
        sk.constraints.push(SketchConstraint {
            id: 4,
            kind: SketchConstraintKind::Angle,
            pt_a: ConstraintAnchor::Point(p1),
            pt_b: ConstraintAnchor::Point(p0),
            pt_c: Some(ConstraintAnchor::Point(p2)),
            target_angle_deg: 90.0,
            ..Default::default()
        });

        solve_sketch_constraints_lm(&mut sk, &[]);
        let pts = sk.vec3_points();
        assert!((pts[p0] - Vec3::ZERO).length() < 1e-4);
        assert!(
            ((pts[p1] - pts[p0]).length() - 3.0).abs() < 1e-3,
            "leg a len = {}",
            (pts[p1] - pts[p0]).length()
        );
        assert!(
            ((pts[p2] - pts[p0]).length() - 4.0).abs() < 1e-3,
            "leg b len = {}",
            (pts[p2] - pts[p0]).length()
        );
        assert!(
            ((pts[p1] - pts[p2]).length() - 5.0).abs() < 1e-3,
            "hypotenuse = {}",
            (pts[p1] - pts[p2]).length()
        );

        let p3 = sk.add_point(Vec3::new(7.0, 1.0, 0.0));
        let p4 = sk.add_point(Vec3::new(9.5, -2.5, 0.0));
        sk.constraints.push(SketchConstraint {
            id: 5,
            kind: SketchConstraintKind::Distance,
            pt_a: ConstraintAnchor::Point(p3),
            pt_b: ConstraintAnchor::Point(p4),
            direct: true,
            target_direct: 0.0,
            ..Default::default()
        });
        solve_sketch_constraints_lm(&mut sk, &[]);
        let pts2 = sk.vec3_points();
        assert!((pts2[p3] - pts2[p4]).length() < 1e-4);
    }

    #[test]
    fn lm_solver_slides_split_mark_edge_pin_under_distance_and_angle() {
        let mut sk = SketchData {
            support: SketchPlaneSupport::XY,
            ..Default::default()
        };
        let p0 = sk.add_point(Vec3::new(0.0, 0.0, 0.0));
        let p1 = sk.add_point(Vec3::new(10.0, 0.0, 0.0));
        let seg_id = 1_u64;
        sk.next_segment_id = 2;
        sk.segments.push(CurveSegment {
            id: seg_id,
            kind: CurvePrimitiveKind::Line,
            point_indices: vec![p0, p1],
            weights: vec![1.0, 1.0],
            ..Default::default()
        });

        let p_split = sk.add_point(Vec3::new(5.0, 0.0, 0.0));
        let split_id = sk
            .create_split(EdgeTargetRef::Segment(seg_id), &[p_split], Vec3::Z)
            .expect("create split");
        assert!(sk.point_pins.contains_key(&p_split));

        sk.constraints.push(SketchConstraint {
            id: 10,
            kind: SketchConstraintKind::Fixed,
            pt_a: ConstraintAnchor::Point(p0),
            fixed_pos: [0.0, 0.0, 0.0],
            ..Default::default()
        });
        sk.constraints.push(SketchConstraint {
            id: 11,
            kind: SketchConstraintKind::Fixed,
            pt_a: ConstraintAnchor::Point(p1),
            fixed_pos: [10.0, 0.0, 0.0],
            ..Default::default()
        });
        sk.constraints.push(SketchConstraint {
            id: 12,
            kind: SketchConstraintKind::Distance,
            pt_a: ConstraintAnchor::Point(p0),
            pt_b: ConstraintAnchor::Point(p_split),
            direct: true,
            target_direct: 2.5,
            ..Default::default()
        });

        solve_sketch_constraints_lm(&mut sk, &[]);
        let pts = sk.vec3_points();
        assert!(
            (pts[p_split] - Vec3::new(2.5, 0.0, 0.0)).length() < 1e-3,
            "split vertex after distance = {:?}",
            pts[p_split]
        );
        let pin = sk.point_pins.get(&p_split).expect("pin preserved");
        assert!((pin.t - 0.25).abs() < 1e-3, "pin.t = {}", pin.t);
        assert!(
            sk.splits
                .iter()
                .any(|sp| sp.id == split_id && sp.marks.len() == 1 && sp.split_points.contains(&p_split))
        );

        let p_arm = sk.add_point(Vec3::new(6.0, 4.0, 0.0));
        sk.constraints.retain(|c| c.id != 12);
        sk.constraints.push(SketchConstraint {
            id: 13,
            kind: SketchConstraintKind::Fixed,
            pt_a: ConstraintAnchor::Point(p_arm),
            fixed_pos: [6.0, 4.0, 0.0],
            ..Default::default()
        });
        sk.constraints.push(SketchConstraint {
            id: 14,
            kind: SketchConstraintKind::Angle,
            pt_a: ConstraintAnchor::Point(p_arm),
            pt_b: ConstraintAnchor::Point(p_split),
            pt_c: Some(ConstraintAnchor::Point(p1)),
            target_angle_deg: 270.0,
            ..Default::default()
        });

        solve_sketch_constraints_lm(&mut sk, &[]);
        let pts_ang = sk.vec3_points();
        assert!(
            (pts_ang[p_split] - Vec3::new(6.0, 0.0, 0.0)).length() < 1e-2,
            "split vertex after angle = {:?}",
            pts_ang[p_split]
        );
        let pin2 = sk
            .point_pins
            .get(&p_split)
            .expect("pin preserved after angle");
        assert!((pin2.t - 0.6).abs() < 1e-2, "pin2.t = {}", pin2.t);
        assert!(
            sk.splits
                .iter()
                .any(|sp| sp.id == split_id && sp.marks.len() == 1 && sp.split_points.contains(&p_split))
        );
    }

    #[test]
    fn ortho_single_axis_cross_view_4pt_angle_tangency_and_negated_symmetry() {
        use crate::cad_sketch::{ConstraintValueRef, DistanceAxisFilter, WorkplaneKind};

        // 1. Multi-view single-axis constraining (XY provides dX & dY, YZ provides dZ) + duplicate guard
        let mut sk = SketchData::default(); // None3D
        let p0 = sk.add_point(Vec3::ZERO);
        let p1 = sk.add_point(Vec3::new(1.0, 1.0, 1.0));
        sk.create_fixed_constraint(p0);
        let (cx, okx) = sk
            .get_or_create_axis_distance_constraint(p0, p1, DistanceAxisFilter::X, WorkplaneKind::XY)
            .unwrap();
        assert!(okx);
        let (cy, oky) = sk
            .get_or_create_axis_distance_constraint(p0, p1, DistanceAxisFilter::Y, WorkplaneKind::XY)
            .unwrap();
        assert!(oky);
        // Repeating Y in YZ view is blocked as duplicate on the same axis
        let (_, dup_y) = sk
            .get_or_create_axis_distance_constraint(p0, p1, DistanceAxisFilter::Y, WorkplaneKind::YZ)
            .unwrap();
        assert!(!dup_y);
        // Adding Z in YZ view succeeds
        let (cz, okz) = sk
            .get_or_create_axis_distance_constraint(p0, p1, DistanceAxisFilter::Z, WorkplaneKind::YZ)
            .unwrap();
        assert!(okz);

        sk.constraints.iter_mut().find(|c| c.id == cx).unwrap().target_x = 4.0;
        sk.constraints.iter_mut().find(|c| c.id == cy).unwrap().target_y = 3.0;
        sk.constraints.iter_mut().find(|c| c.id == cz).unwrap().target_z = 5.0;

        // Negated Dropper link for mirror symmetry: p2.x = -p1.x = -4.0
        let p2 = sk.add_point(Vec3::new(2.0, 0.0, 0.0));
        let (cm, _) = sk
            .get_or_create_axis_distance_constraint(p0, p2, DistanceAxisFilter::X, WorkplaneKind::XY)
            .unwrap();
        sk.constraints.iter_mut().find(|c| c.id == cm).unwrap().ref_x = Some(ConstraintValueRef {
            source_id: cx,
            source_channel: crate::cad_sketch::ConstraintChannel::X,
            negated: true,
        });

        solve_sketch_constraints_lm(&mut sk, &[]);
        let pts = sk.vec3_points();
        assert!(pts[p1].distance(Vec3::new(4.0, 3.0, 5.0)) < 1e-3, "p1={:?}", pts[p1]);
        assert!((pts[p2].x - (-4.0)).abs() < 1e-3, "p2.x={}", pts[p2].x);

        // 2. Circle-Line Tangency via 4-pt 90° Angle + 0° Parallel 4-pt Angle on XY workplane
        let mut st = SketchData::default();
        let center = st.add_point(Vec3::ZERO);
        let rim = st.add_point(Vec3::new(2.5, 2.0, 0.0));
        let la = st.add_point(Vec3::new(3.0, -2.0, 0.0));
        let lb = st.add_point(Vec3::new(3.0, 4.0, 0.0));
        st.create_fixed_constraint(center);
        st.create_fixed_constraint(la);
        st.create_fixed_constraint(lb);
        // Anchor rim on vertical line x=3 via dX(la, rim) = 0 and set radius perp (90 deg) via 4-pt angle
        let (dx_id, _) = st
            .get_or_create_axis_distance_constraint(la, rim, DistanceAxisFilter::X, WorkplaneKind::XY)
            .unwrap();
        st.constraints.iter_mut().find(|c| c.id == dx_id).unwrap().target_x = 0.0;
        let (ang_t, ok_t) = st
            .get_or_create_angle4_constraint(center, rim, la, lb, WorkplaneKind::XY)
            .unwrap();
        assert!(ok_t);
        st.constraints.iter_mut().find(|c| c.id == ang_t).unwrap().target_angle_deg = 90.0;

        solve_sketch_constraints_lm(&mut st, &[]);
        let t_pts = st.vec3_points();
        assert!(
            t_pts[rim].distance(Vec3::new(3.0, 0.0, 0.0)) < 1e-3,
            "tangent rim = {:?}",
            t_pts[rim]
        );

        // 0° Parallel 4-point angle between two separate segments in XY
        let q0 = st.add_point(Vec3::ZERO);
        let q1 = st.add_point(Vec3::new(2.0, 0.0, 0.0));
        let q2 = st.add_point(Vec3::new(1.0, 3.0, 0.0));
        let q3 = st.add_point(Vec3::new(2.0, 5.0, 0.0));
        st.create_fixed_constraint(q0);
        st.create_fixed_constraint(q1);
        st.create_fixed_constraint(q2);
        let d_len = st.create_distance_constraint(q2, q3).unwrap();
        if let Some(cn) = st.constraints.iter_mut().find(|c| c.id == d_len) {
            cn.direct = true;
            cn.target_direct = 4.0;
        }
        let (ang_par, _) = st
            .get_or_create_angle4_constraint(q0, q1, q2, q3, WorkplaneKind::XY)
            .unwrap();
        st.constraints.iter_mut().find(|c| c.id == ang_par).unwrap().target_angle_deg = 0.0;
        solve_sketch_constraints_lm(&mut st, &[]);
        let p_pts = st.vec3_points();
        assert!(
            p_pts[q3].distance(Vec3::new(5.0, 3.0, 0.0)) < 1e-2,
            "parallel end = {:?}",
            p_pts[q3]
        );
    }

    #[test]
    fn soft_pinning_drag_keeps_constrained_axes_rigid() {
        use crate::cad_sketch::{DistanceAxisFilter, WorkplaneKind};

        let mut sk = SketchData::default();
        let p0 = sk.add_point(Vec3::ZERO);
        let p1 = sk.add_point(Vec3::new(4.0, 1.0, 0.0));
        sk.create_fixed_constraint(p0);
        let (cx, _) = sk
            .get_or_create_axis_distance_constraint(p0, p1, DistanceAxisFilter::X, WorkplaneKind::XY)
            .unwrap();
        sk.constraints.iter_mut().find(|c| c.id == cx).unwrap().target_x = 4.0;

        // Pull p1 diagonally to (9.0, 6.0, 2.0) while viewing XY:
        // dX = 4.0 must stay rigid, Y tracks cursor ~6.0, depth Z stays ~0.0.
        sk.points[p1] = [9.0, 6.0, 0.0];
        solve_sketch_constraints_lm_drag(&mut sk, &[(p1, Vec3::new(9.0, 6.0, 0.0))], WorkplaneKind::XY);
        let p1_after = Vec3::from_array(sk.points[p1]);
        assert!((p1_after.x - 4.0).abs() < 1e-2, "dX broke under drag: x={}", p1_after.x);
        assert!((p1_after.y - 6.0).abs() < 0.05, "free Y didn't follow cursor: y={}", p1_after.y);
        assert!(p1_after.z.abs() < 1e-2, "depth drifted: z={}", p1_after.z);
    }

    #[test]
    fn lm_solver_radius_pair_circle_ellipse_regular_polygon_and_theta_phi() {
        // 1. 3-point perpendicular-radii conic keeps (P1-C) ⊥ (P2-C) and auto-switches Circle <-> Ellipse
        let mut sc = SketchData {
            support: crate::cad_sketch::SketchPlaneSupport::XY,
            ..Default::default()
        };
        let (cid, [c, p1, p2]) = sc
            .create_radius_pair_circle_ellipse(
                Vec3::ZERO,
                Vec3::new(2.0, 0.0, 0.0),
                Vec3::new(0.0, 2.0, 0.0),
                Vec3::Z,
            )
            .unwrap();
        sc.create_fixed_constraint(c);
        let (r1_id, _) = sc
            .get_or_create_axis_distance_constraint(
                c,
                p1,
                crate::cad_sketch::DistanceAxisFilter::Direct,
                WorkplaneKind::XY,
            )
            .unwrap();
        sc.constraints.iter_mut().find(|cn| cn.id == r1_id).unwrap().target_direct = 6.0;
        solve_sketch_constraints_lm(&mut sc, &[]);
        let pts = sc.vec3_points();
        let r1 = pts[p1].distance(pts[c]);
        let r2 = pts[p2].distance(pts[c]);
        assert!((r1 - 6.0).abs() < 1e-3, "R1={r1}");
        assert!((r2 - 2.0).abs() < 1e-2, "R2 stays independent, got {r2}");
        assert!((pts[p1] - pts[c]).dot(pts[p2] - pts[c]).abs() < 1e-2);
        let seg = sc.segments.iter().find(|s| s.id == cid).unwrap();
        assert_eq!(seg.kind, CurvePrimitiveKind::Ellipse, "Unequal radii auto-become Ellipse");

        // 2. Regular Square resizes ALL edges symmetrically when Driver Edge changes
        let mut sr = SketchData {
            support: crate::cad_sketch::SketchPlaneSupport::XY,
            ..Default::default()
        };
        let (_, sq_pts) = sr
            .create_regular_polygon_with_options(
                Vec3::ZERO,
                Vec3::new(1.0, 0.0, 0.0),
                4,
                Vec3::Z,
                true,
                WorkplaneKind::XY,
            )
            .unwrap();
        sr.create_fixed_constraint(sq_pts[0]);
        let driver = sr
            .constraints
            .iter_mut()
            .find(|cn| cn.kind == SketchConstraintKind::Distance)
            .unwrap();
        driver.target_direct = 5.0;
        solve_sketch_constraints_lm(&mut sr, &[]);
        let sq_w = sr.vec3_points();
        for i in 0..4 {
            let side = sq_w[sq_pts[i]].distance(sq_w[sq_pts[(i + 1) % 4]]);
            assert!((side - 5.0).abs() < 1e-2, "Square side {i}={side}");
        }
    }

    #[test]
    fn freecad_bilateral_edge_fix_multi_edge_intersection_local_hv_and_dof() {
        // 1. Bilateral Edge Fix on 2 crossing lines pins point to live intersection & dragging point moves both edges!
        let mut sk = SketchData {
            support: SketchPlaneSupport::XY,
            ..Default::default()
        };
        let a0 = sk.add_point(Vec3::new(0.0, 0.0, 0.0));
        let a1 = sk.add_point(Vec3::new(6.0, 0.0, 0.0));
        let b0 = sk.add_point(Vec3::new(2.0, -3.0, 0.0));
        let b1 = sk.add_point(Vec3::new(2.0, 3.0, 0.0));
        let p_mid = sk.add_point(Vec3::new(4.0, 2.0, 0.0));
        let seg_a = sk.group_points(&[a0, a1], Some(CurvePrimitiveKind::Line)).unwrap();
        let seg_b = sk.group_points(&[b0, b1], Some(CurvePrimitiveKind::Line)).unwrap();

        sk.create_fixed_constraint(a0);
        sk.create_fixed_constraint(a1);
        sk.create_fixed_constraint(b0);
        sk.create_fixed_constraint(b1);
        sk.get_or_create_point_on_object_constraint(
            p_mid,
            EdgeFixTarget::SegmentEdge {
                seg_id: seg_a,
                edge_idx: 0,
            },
        );
        sk.get_or_create_point_on_object_constraint(
            p_mid,
            EdgeFixTarget::SegmentEdge {
                seg_id: seg_b,
                edge_idx: 0,
            },
        );
        solve_sketch_constraints_lm(&mut sk, &[]);
        let pts = sk.vec3_points();
        assert!(
            pts[p_mid].distance(Vec3::new(2.0, 0.0, 0.0)) < 1e-2,
            "intersection = {:?}",
            pts[p_mid]
        );
        let diag = analyze_sketch_dof(&sk);
        assert_eq!(diag.dof, 0, "fully constrained intersection should have 0 DOF");
        assert_eq!(diag.state, SketchSolverState::FullyConstrained);

        // 2. Local Horizontal & Vertical on a 45°-tilted Custom Datum Plane
        let u_ax = Vec3::new(1.0, 1.0, 0.0).normalize();
        let v_ax = Vec3::new(-1.0, 1.0, 0.0).normalize();
        let mut sd = SketchData {
            support: SketchPlaneSupport::CustomPlane {
                plane_name: "Tilted".to_owned(),
                origin: [1.0, 2.0, 3.0],
                u_axis: u_ax.to_array(),
                v_axis: v_ax.to_array(),
                normal: Vec3::Z.to_array(),
                plane_uid: None,
                dependent: false,
            },
            ..Default::default()
        };
        let q0 = sd.add_point(Vec3::new(1.0, 2.0, 3.0));
        let q1 = sd.add_point(Vec3::new(1.0, 2.0, 3.0) + u_ax * 3.0 + v_ax * 1.2);
        sd.create_fixed_constraint(q0);
        sd.get_or_create_horizontal_constraint(q0, q1, WorkplaneKind::Free3D);
        solve_sketch_constraints_lm(&mut sd, &[]);
        let d_pts = sd.vec3_points();
        let rel = d_pts[q1] - d_pts[q0];
        assert!(
            rel.dot(v_ax).abs() < 1e-3,
            "Tilted datum Horizontal must zero local V delta, got {}",
            rel.dot(v_ax)
        );
    }
}
