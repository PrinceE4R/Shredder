use std::collections::HashMap;

use bevy::prelude::*;

use crate::cad_sketch::{
    ConstraintAnchor, CurvePrimitiveKind, EdgeTargetRef, SketchConstraintKind, SketchData,
    WorkplaneKind, normalize_angle_360, sample_polyline_at_t,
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
    /// Intrinsic crossing-diameter tuples `(c, a1, a2, b1, b2, equal_circle)` for active 5-pt conics.
    active_conics: Vec<([usize; 5], bool)>,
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

    // Collect vertices referenced by active constraints + touched Double-Diameter conics.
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
        if cn.pt_a == cn.pt_b {
            continue;
        }
        for a_opt in [Some(cn.pt_a), Some(cn.pt_b), cn.pt_c, cn.pt_d] {
            if let Some(ConstraintAnchor::Point(i)) = a_opt
                && i < n_pts
            {
                active_pts[i] = true;
                constrained_pts[i] = true;
            }
        }
    }
    let mut conic_tuples: Vec<([usize; 5], bool)> = Vec::new();
    for seg in &sketch.segments {
        if matches!(seg.kind, CurvePrimitiveKind::Circle | CurvePrimitiveKind::Ellipse)
            && seg.point_indices.len() == 5
        {
            let arr = [
                seg.point_indices[0],
                seg.point_indices[1],
                seg.point_indices[2],
                seg.point_indices[3],
                seg.point_indices[4],
            ];
            let all_valid = arr.iter().all(|&i| i < n_pts)
                && (0..5).all(|i| ((i + 1)..5).all(|j| arr[i] != arr[j]));
            if all_valid {
                conic_tuples.push((arr, seg.kind == CurvePrimitiveKind::Circle));
            }
        }
    }
    let mut active_conics: Vec<([usize; 5], bool)> = Vec::new();
    if !conic_tuples.is_empty() {
        let mut active_conic_flags = vec![false; conic_tuples.len()];
        loop {
            let mut changed = false;
            for (ci, &(arr, _)) in conic_tuples.iter().enumerate() {
                if active_conic_flags[ci] {
                    continue;
                }
                let touched = arr
                    .iter()
                    .any(|&i| constrained_pts[i] || active_pts[i]);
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
        if cn.is_reference || cn.kind == SketchConstraintKind::Fixed || cn.pt_a == cn.pt_b {
            continue;
        }
        let (Some(mut pa), Some(mut pb)) = (resolve_anchor(cn.pt_a), resolve_anchor(cn.pt_b)) else {
            continue;
        };
        if let Some(&nudge) = prob.perturb_dirs.get(&ci) {
            pb[0] += nudge.x as f64;
            pb[1] += nudge.y as f64;
            pb[2] += nudge.z as f64;
        }
        let _ = &mut pa;
        let (tgt_direct, tgt_x, tgt_y, tgt_z, tgt_angle) = vals[ci];

        match cn.kind {
            SketchConstraintKind::Fixed => {}
            SketchConstraintKind::Distance => {
                let d = [pb[0] - pa[0], pb[1] - pa[1], pb[2] - pa[2]];
                if cn.direct {
                    let tgt = (tgt_direct as f64).max(0.0);
                    if tgt <= 1e-5 {
                        // Coincident snap (d -> 0): 2 linear equations on plane, 3 in 3D -> nonsingular at zero.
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
            SketchConstraintKind::Angle => {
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

    // Intrinsic Double-Diameter conic structural residuals:
    // Center matches midpoints of both diameters, diameters intersect orthogonally,
    // and Circles enforce equal diameter lengths cleanly without cluttering Constraints UI.
    for &(arr, is_circle) in &prob.active_conics {
        let [ic, ia1, ia2, ib1, ib2] = arr;
        let pc = [out_pts[ic].x as f64, out_pts[ic].y as f64, out_pts[ic].z as f64];
        let pa1 = [out_pts[ia1].x as f64, out_pts[ia1].y as f64, out_pts[ia1].z as f64];
        let pa2 = [out_pts[ia2].x as f64, out_pts[ia2].y as f64, out_pts[ia2].z as f64];
        let pb1 = [out_pts[ib1].x as f64, out_pts[ib1].y as f64, out_pts[ib1].z as f64];
        let pb2 = [out_pts[ib2].x as f64, out_pts[ib2].y as f64, out_pts[ib2].z as f64];

        let mid_a = [
            0.5 * (pa1[0] + pa2[0]) - pc[0],
            0.5 * (pa1[1] + pa2[1]) - pc[1],
            0.5 * (pa1[2] + pa2[2]) - pc[2],
        ];
        out_r.push(dot3(mid_a, ax_x));
        out_r.push(dot3(mid_a, ax_y));
        if prob.plane_frame.is_none() {
            out_r.push(dot3(mid_a, ax_z));
        }

        let mid_b = [
            0.5 * (pb1[0] + pb2[0]) - pc[0],
            0.5 * (pb1[1] + pb2[1]) - pc[1],
            0.5 * (pb1[2] + pb2[2]) - pc[2],
        ];
        out_r.push(dot3(mid_b, ax_x));
        out_r.push(dot3(mid_b, ax_y));
        if prob.plane_frame.is_none() {
            out_r.push(dot3(mid_b, ax_z));
        }

        let d1 = sub3(pa2, pa1);
        let d2 = sub3(pb2, pb1);
        let l1 = norm3(d1);
        let l2 = norm3(d2);
        let scale = l1.max(l2).max(0.1);
        out_r.push(dot3(d1, d2) / scale);
        if is_circle {
            out_r.push(l1 - l2);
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
    fn lm_solver_double_diameter_circle_regular_polygon_and_theta_phi() {
        // 1. Double-Diameter Equal Circle resizes BOTH perpendicular diameters when Ø1 changes
        let mut sc = SketchData {
            support: crate::cad_sketch::SketchPlaneSupport::XY,
            ..Default::default()
        };
        let (_, [c, a1, a2, b1, b2]) = sc
            .create_double_diameter_circle_ellipse(
                Vec3::new(-2.0, 0.0, 0.0),
                Vec3::new(2.0, 0.0, 0.0),
                Vec3::new(0.0, 2.0, 0.0),
                true,
                Vec3::Z,
                WorkplaneKind::XY,
            )
            .unwrap();
        sc.create_fixed_constraint(c);
        let (d1_id, _) = sc
            .get_or_create_axis_distance_constraint(
                a1,
                a2,
                crate::cad_sketch::DistanceAxisFilter::Direct,
                WorkplaneKind::XY,
            )
            .unwrap();
        sc.constraints.iter_mut().find(|cn| cn.id == d1_id).unwrap().target_direct = 12.0;
        solve_sketch_constraints_lm(&mut sc, &[]);
        let pts = sc.vec3_points();
        let l1 = pts[a2].distance(pts[a1]);
        let l2 = pts[b2].distance(pts[b1]);
        assert!((l1 - 12.0).abs() < 1e-3, "Ø1={l1}");
        assert!((l2 - 12.0).abs() < 1e-3, "Circle Ø2 must equal Ø1, got {l2}");
        assert!(((pts[a1] + pts[a2]) * 0.5).distance(pts[c]) < 1e-3);
        assert!(((pts[b1] + pts[b2]) * 0.5).distance(pts[c]) < 1e-3);
        assert!((pts[a2] - pts[a1]).dot(pts[b2] - pts[b1]).abs() < 1e-2);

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
}
