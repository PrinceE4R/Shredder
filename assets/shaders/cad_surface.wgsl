struct CadMatUniform {
    cam_pos_ortho: vec4<f32>,
    cam_fwd_kind: vec4<f32>,
    cam_right_sel: vec4<f32>,
    cam_up_pad: vec4<f32>,
    env_params: vec4<f32>,
    time_params: vec4<f32>,
};

@group(3) @binding(0) var<uniform> mat: CadMatUniform;
@group(3) @binding(1) var env_tex: texture_2d<f32>;
@group(3) @binding(2) var env_samp: sampler;

struct FragIn {
    @location(0) world_position: vec4<f32>,
    @location(1) world_normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
};

const PI: f32 = 3.14159265;
const TAU: f32 = 6.28318531;

fn aces_filmic(x: vec3<f32>) -> vec3<f32> {
    let a = 2.51;
    let b = 0.03;
    let c = 2.43;
    let d = 0.59;
    let e = 0.14;
    return clamp((x * (a * x + b)) / (x * (c * x + d) + e), vec3<f32>(0.0), vec3<f32>(1.0));
}

fn linear_to_srgb_rgb(c: vec3<f32>) -> vec3<f32> {
    return pow(clamp(c, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(1.0 / 2.2));
}

fn dir_to_equirect_uv(dir_in: vec3<f32>) -> vec2<f32> {
    let dir = normalize(dir_in);
    let rot = mat.env_params.y;
    let phi = atan2(dir.x, dir.y) + rot;
    let u = phi / TAU + 0.5;
    let v = acos(clamp(dir.z, -1.0, 1.0)) / PI;
    return vec2<f32>(u, v);
}

fn sample_hdri_srgb(dir: vec3<f32>, lod: f32) -> vec3<f32> {
    let uv = dir_to_equirect_uv(dir);
    let clamped_lod = clamp(lod, 0.0, max(mat.cam_up_pad.w, 1.0));
    let hdr_lin = textureSampleLevel(env_tex, env_samp, uv, clamped_lod).rgb;
    let exposure = max(mat.env_params.z, 0.05);
    return linear_to_srgb_rgb(aces_filmic(hdr_lin * exposure));
}

fn rainbow_spectral(t: f32) -> vec3<f32> {
    let x = fract(t) * 6.2831853;
    return clamp(vec3<f32>(
        0.5 + 0.5 * cos(x),
        0.5 + 0.5 * cos(x - 2.0943951),
        0.5 + 0.5 * cos(x - 4.1887902)
    ), vec3<f32>(0.0), vec3<f32>(1.0));
}

fn srgb_to_linear_rgb(c: vec3<f32>) -> vec3<f32> {
    return pow(clamp(c, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(2.2));
}

fn studio_lighting(n: vec3<f32>, v: vec3<f32>, spec_pow: f32, spec_strength: f32) -> vec2<f32> {
    let l1 = normalize(vec3<f32>(6.0, -5.0, 8.0));
    let l2 = normalize(vec3<f32>(-7.0, 6.0, 4.0));
    let l3 = normalize(vec3<f32>(2.0, 3.0, -7.0));

    let d1 = max(dot(n, l1), 0.0) * 0.72;
    let d2 = max(dot(n, l2), 0.0) * 0.28;
    let d3 = max(dot(n, l3), 0.0) * 0.16;
    let diff = clamp(0.24 + d1 + d2 + d3, 0.0, 1.35);

    let h1 = normalize(l1 + v);
    let h2 = normalize(l2 + v);
    let s1 = pow(max(dot(n, h1), 0.0), spec_pow) * spec_strength;
    let s2 = pow(max(dot(n, h2), 0.0), spec_pow * 0.65) * spec_strength * 0.35;
    return vec2<f32>(diff, s1 + s2);
}

fn heatmap_jet(t_in: f32) -> vec3<f32> {
    // Smooth CAD curvature heatmap (-1 blue -> 0 green -> +1 red/yellow)
    let u = clamp(t_in * 0.5 + 0.5, 0.0, 1.0);
    let c0 = vec3<f32>(0.08, 0.28, 0.92);
    let c1 = vec3<f32>(0.10, 0.78, 0.88);
    let c2 = vec3<f32>(0.18, 0.80, 0.34);
    let c3 = vec3<f32>(0.96, 0.78, 0.14);
    let c4 = vec3<f32>(0.92, 0.16, 0.14);
    if u < 0.25 {
        return mix(c0, c1, u * 4.0);
    } else if u < 0.50 {
        return mix(c1, c2, (u - 0.25) * 4.0);
    } else if u < 0.75 {
        return mix(c2, c3, (u - 0.50) * 4.0);
    }
    return mix(c3, c4, (u - 0.75) * 4.0);
}

@fragment
fn fragment(in: FragIn, @builtin(front_facing) is_front: bool) -> @location(0) vec4<f32> {
    var n = normalize(in.world_normal);
    if !is_front {
        n = -n;
    }
    var v = normalize(-mat.cam_fwd_kind.xyz);
    var v_refl = v;
    if mat.cam_pos_ortho.w < 0.5 {
        v = normalize(mat.cam_pos_ortho.xyz - in.world_position.xyz);
        v_refl = v;
    } else {
        // Gentle orthographic view-ray spread so HDRI reflections sweep across flat faces too
        let cam_dist = max(length(mat.cam_pos_ortho.xyz), 2.0);
        let spread = 0.28 / cam_dist;
        let lat = mat.cam_right_sel.xyz * dot(in.world_position.xyz, mat.cam_right_sel.xyz)
                + mat.cam_up_pad.xyz * dot(in.world_position.xyz, mat.cam_up_pad.xyz);
        v_refl = normalize(v - lat * spread);
    }

    let nv = normalize(vec3<f32>(
        dot(n, mat.cam_right_sel.xyz),
        dot(n, mat.cam_up_pad.xyz),
        max(dot(n, -mat.cam_fwd_kind.xyz), 0.0),
    ));
    let ndotv = max(dot(n, v), 0.0);
    let fresnel = pow(1.0 - ndotv, 2.8);
    let kind = i32(round(mat.cam_fwd_kind.w));
    let has_env = mat.env_params.w > 0.5;
    let env_strength = mat.env_params.x;
    let refl_dir = normalize(reflect(-v_refl, n));
    let max_mip = max(mat.cam_up_pad.w, 1.0);

    var srgb = vec3<f32>(0.60, 0.61, 0.63);
    var alpha = 1.0;

    if kind == 0 {
        // Default neutral studio CAD grey
        let ls = studio_lighting(n, v, 24.0, 0.14);
        srgb = vec3<f32>(0.58, 0.59, 0.61) * ls.x + vec3<f32>(ls.y);
        if has_env {
            let env_amb = sample_hdri_srgb(n, max_mip * 0.72);
            srgb = mix(srgb, srgb * (0.65 + 0.55 * env_amb), 0.25 * env_strength);
        }
    } else if kind == 1 {
        // Sculpt Clay: matte reddish terracotta clay
        let ls = studio_lighting(n, v, 14.0, 0.09);
        let rim = pow(1.0 - ndotv, 2.5) * 0.16;
        srgb = vec3<f32>(0.68, 0.33, 0.23) * ls.x + vec3<f32>(0.92, 0.64, 0.52) * (ls.y + rim);
    } else if kind == 2 {
        // Brushed Steel
        let ls = studio_lighting(n, v, 56.0, 0.55);
        let env_factor = 0.5 + 0.5 * clamp(refl_dir.z * 0.7 + refl_dir.x * 0.3, -1.0, 1.0);
        let proc_metal = mix(vec3<f32>(0.42, 0.45, 0.50), vec3<f32>(0.88, 0.91, 0.95), env_factor);
        var metal_col = proc_metal * (0.55 + 0.55 * ls.x);
        if has_env {
            let hdri_spec = sample_hdri_srgb(refl_dir, 2.3);
            let hdri_tint = mix(proc_metal, hdri_spec * vec3<f32>(0.90, 0.93, 0.98), 0.42 * env_strength);
            metal_col = mix(metal_col, hdri_tint, 0.52);
        }
        srgb = metal_col + vec3<f32>(0.94, 0.96, 1.0) * ls.y + fresnel * 0.18;
    } else if kind == 3 {
        // Bronze Gold
        let ls = studio_lighting(n, v, 44.0, 0.62);
        let env_factor = 0.5 + 0.5 * clamp(refl_dir.z * 0.75 + refl_dir.y * 0.25, -1.0, 1.0);
        let proc_bronze = mix(vec3<f32>(0.42, 0.26, 0.10), vec3<f32>(0.90, 0.68, 0.28), env_factor);
        var bronze_col = proc_bronze * (0.52 + 0.56 * ls.x);
        if has_env {
            let hdri_spec = sample_hdri_srgb(refl_dir, 2.6);
            bronze_col = mix(bronze_col, hdri_spec * vec3<f32>(0.95, 0.74, 0.36), 0.38 * env_strength);
        }
        srgb = bronze_col + vec3<f32>(1.0, 0.86, 0.48) * ls.y + vec3<f32>(0.95, 0.76, 0.32) * fresnel * 0.18;
    } else if kind == 4 {
        // Prism Silver (Iridescent Silver)
        let ls = studio_lighting(n, v, 58.0, 0.58);
        let irid = rainbow_spectral(ndotv * 1.15 + nv.x * 0.18 + nv.y * 0.12);
        let silver = vec3<f32>(0.76, 0.78, 0.82) * ls.x;
        srgb = mix(silver, irid * (0.65 + 0.45 * ls.x), 0.36 + 0.52 * fresnel) + vec3<f32>(ls.y);
        if has_env {
            let hdri_spec = sample_hdri_srgb(refl_dir, 1.8);
            srgb = mix(srgb, srgb * 0.65 + hdri_spec * 0.45, 0.32 * env_strength);
        }
    } else if kind == 5 {
        // Prism Obsidian (Iridescent Dark Silver)
        let ls = studio_lighting(n, v, 64.0, 0.55);
        let irid = rainbow_spectral(ndotv * 1.25 + nv.y * 0.22 - nv.x * 0.14);
        let dark_metal = vec3<f32>(0.15, 0.17, 0.20) * (0.45 + 0.65 * ls.x);
        srgb = mix(dark_metal, irid * 0.88, 0.34 + 0.62 * fresnel) + vec3<f32>(ls.y);
        if has_env {
            let hdri_spec = sample_hdri_srgb(refl_dir, 1.8);
            srgb += hdri_spec * (0.14 + 0.22 * fresnel) * env_strength;
        }
    } else if kind == 6 {
        // Emerald Gloss
        let ls = studio_lighting(n, v, 68.0, 0.52);
        srgb = vec3<f32>(0.09, 0.62, 0.28) * ls.x + vec3<f32>(0.96, 1.0, 0.96) * ls.y + fresnel * 0.14;
        if has_env {
            let hdri_spec = sample_hdri_srgb(refl_dir, 1.6);
            srgb += hdri_spec * (0.08 + 0.24 * fresnel) * env_strength;
        }
    } else if kind == 7 {
        // Matte Rubber
        let ls = studio_lighting(n, v, 10.0, 0.05);
        srgb = vec3<f32>(0.11, 0.115, 0.125) * ls.x + vec3<f32>(0.24, 0.25, 0.26) * (ls.y + fresnel * 0.06);
    } else if kind == 8 {
        // Prism Glass
        let ls = studio_lighting(n, v, 96.0, 0.95);
        let phase = ndotv * 1.55 + nv.x * 0.28 - nv.y * 0.24;
        let disp = vec3<f32>(
            0.5 + 0.5 * cos(phase * 6.28318),
            0.5 + 0.5 * cos(phase * 6.28318 - 2.094),
            0.5 + 0.5 * cos(phase * 6.28318 - 4.188),
        );
        let glass_tint = mix(vec3<f32>(0.76, 0.90, 0.98), disp, 0.48 + 0.45 * fresnel);
        srgb = glass_tint * (0.42 + 0.40 * ls.x) + vec3<f32>(ls.y) + disp * fresnel * 0.45;
        if has_env {
            let hdri_spec = sample_hdri_srgb(refl_dir, 0.9);
            srgb += hdri_spec * (0.18 + 0.42 * fresnel) * env_strength;
        }
        alpha = clamp(0.24 + 0.56 * fresnel + ls.y * 0.45, 0.20, 0.92);
    } else if kind == 9 {
        // Zebra Iso
        let r_dir = normalize(reflect(-v, n));
        let proj = dot(r_dir, mat.cam_right_sel.xyz) * 0.35 + dot(r_dir, mat.cam_up_pad.xyz) * 0.92;
        let stripe_wave = sin(proj * 34.0);
        let zebra = smoothstep(-0.12, 0.12, stripe_wave);
        let ls = studio_lighting(n, v, 20.0, 0.10);
        srgb = mix(vec3<f32>(0.06, 0.06, 0.07), vec3<f32>(0.95, 0.96, 0.98), zebra) * (0.68 + 0.32 * ls.x);
    } else if kind == 10 {
        // Normal Map
        let v_right = max(dot(n, mat.cam_right_sel.xyz), -1.0);
        let v_up = max(dot(n, mat.cam_up_pad.xyz), -1.0);
        let v_front = max(dot(n, -mat.cam_fwd_kind.xyz), 0.0);
        srgb = vec3<f32>(
            0.5 + 0.5 * v_right,
            0.5 + 0.5 * v_up,
            0.5 + 0.5 * v_front,
        );
    } else if kind == 11 {
        // Gaussian K
        let k_norm = clamp(in.uv.x, -1.0, 1.0);
        let ls = studio_lighting(n, v, 24.0, 0.14);
        srgb = heatmap_jet(k_norm) * (0.62 + 0.42 * ls.x) + vec3<f32>(ls.y * 0.5);
    } else if kind == 12 {
        // Mean H
        let h_norm = clamp(in.uv.y, -1.0, 1.0);
        let u = clamp(h_norm * 0.5 + 0.5, 0.0, 1.0);
        let mean_col = mix(
            vec3<f32>(0.08, 0.58, 0.96),
            mix(vec3<f32>(0.24, 0.82, 0.48), vec3<f32>(0.96, 0.22, 0.52), clamp((u - 0.5) * 2.0, 0.0, 1.0)),
            clamp(u * 2.0, 0.0, 1.0),
        );
        let ls = studio_lighting(n, v, 24.0, 0.14);
        srgb = mean_col * (0.62 + 0.42 * ls.x) + vec3<f32>(ls.y * 0.5);
    } else if kind == 13 {
        // Reflective Polycarbonate: highly metallic smoked silver-slate polymer with faint crisp HDRI reflections
        let ls = studio_lighting(n, v, 86.0, 0.62);
        let metallic_base = vec3<f32>(0.18, 0.195, 0.22) * (0.45 + 0.50 * ls.x);
        let clearcoat_fresnel = pow(1.0 - ndotv, 2.2);
        if has_env {
            let env_mirror = sample_hdri_srgb(refl_dir, 1.35);
            let env_soft = sample_hdri_srgb(refl_dir, 3.8);
            let env_irrad = sample_hdri_srgb(n, max_mip * 0.72);
            let faint_refl = mix(env_soft, env_mirror, 0.76);
            let refl_weight = clamp(0.46 + 0.40 * clearcoat_fresnel, 0.0, 0.88) * env_strength;
            let tinted_poly = mix(metallic_base * (0.55 + 0.55 * env_irrad), faint_refl * vec3<f32>(0.88, 0.92, 0.97), refl_weight);
            srgb = tinted_poly + vec3<f32>(0.94, 0.97, 1.0) * (ls.y * 0.78) + vec3<f32>(clearcoat_fresnel * 0.08);
        } else {
            let env_b = 0.5 + 0.5 * clamp(refl_dir.z * 0.7 + refl_dir.x * 0.3, -1.0, 1.0);
            let proc_env = mix(vec3<f32>(0.16, 0.18, 0.22), vec3<f32>(0.58, 0.64, 0.72), env_b);
            srgb = mix(metallic_base, proc_env, 0.52 + 0.34 * clearcoat_fresnel) + vec3<f32>(ls.y * 0.78);
        }
    } else {
        // Hologram (kind == 14): slowly animating volumetric scan beam, 3D projection lattice, & chromatic Fresnel rim
        let t = mat.time_params.x;
        let ls = studio_lighting(n, v, 84.0, 0.62);
        let holo_fres = pow(1.0 - ndotv, 1.85);

        let sweep_phase = fract(in.world_position.z * 0.42 - t * 0.24);
        let scan_beam = smoothstep(0.0, 0.10, sweep_phase) * (1.0 - smoothstep(0.10, 0.42, sweep_phase));
        let ripple = 0.5 + 0.5 * sin(in.world_position.z * 5.2 + dot(in.world_position.xy, vec2<f32>(2.4, -1.9)) - t * 1.35);
        let fine_scan = 0.78 + 0.22 * smoothstep(-0.22, 0.22, sin(in.world_position.z * 44.0 - t * 3.1));

        let cell = abs(fract(in.world_position.xyz * 4.0) - vec3<f32>(0.5));
        let grid_line = smoothstep(0.43, 0.495, max(max(cell.x, cell.y), cell.z));

        let irid = rainbow_spectral(ndotv * 0.42 + t * 0.06 + nv.x * 0.16 - nv.y * 0.14);
        let rim_base = mix(
            vec3<f32>(0.22, 0.96, 1.0),
            vec3<f32>(0.76, 0.30, 1.0),
            clamp(0.25 + 0.55 * sin(t * 0.7 + nv.y * 3.2), 0.0, 1.0),
        );
        let rim_col = mix(rim_base, irid, 0.26);
        let core_col = select(vec3<f32>(0.18, 0.24, 0.86), vec3<f32>(0.04, 0.58, 0.92), is_front);
        let shimmer = 0.94 + 0.06 * sin(t * 6.4 + sin(t * 2.3) * 1.8);

        var holo = mix(
            core_col * (0.45 + 0.45 * ls.x),
            rim_col * 1.15,
            clamp(0.18 + 0.85 * holo_fres, 0.0, 1.0),
        );
        holo = holo * fine_scan * mix(0.86, 1.12, ripple) * shimmer;
        holo += grid_line * rim_col * (0.14 + 0.44 * holo_fres + 0.36 * scan_beam);
        holo += scan_beam * mix(vec3<f32>(0.42, 0.96, 1.0), irid, 0.32) * (0.28 + 0.45 * holo_fres);
        holo += vec3<f32>(0.78, 0.98, 1.0) * (ls.y * 0.85);

        if has_env {
            let hdri_spec = sample_hdri_srgb(refl_dir, 1.5);
            holo += hdri_spec * vec3<f32>(0.36, 0.88, 1.0) * (0.12 + 0.26 * holo_fres) * env_strength;
        }
        srgb = clamp(holo, vec3<f32>(0.0), vec3<f32>(1.0));
        let face_base_a = select(0.10, 0.16, is_front);
        alpha = clamp(
            face_base_a + 0.60 * holo_fres + scan_beam * 0.24 + grid_line * 0.16 + ls.y * 0.28,
            0.12,
            0.92,
        );
    }

    return vec4<f32>(srgb_to_linear_rgb(srgb), alpha);
}
