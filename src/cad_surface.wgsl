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

fn srgb_to_linear_rgb(c: vec3<f32>) -> vec3<f32> {
    return pow(clamp(c, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(2.2));
}

fn dir_to_equirect_uv(dir_in: vec3<f32>) -> vec2<f32> {
    let dir = normalize(dir_in);
    let rot = mat.env_params.y;
    let phi = atan2(dir.x, dir.y) + rot;
    let u = phi / TAU + 0.5;
    let v = acos(clamp(dir.z, -1.0, 1.0)) / PI;
    return vec2<f32>(u, v);
}

fn sample_hdri_linear(dir: vec3<f32>, lod: f32) -> vec3<f32> {
    let uv = dir_to_equirect_uv(dir);
    let clamped_lod = clamp(lod, 0.0, max(mat.cam_up_pad.w, 1.0));
    let hdr_lin = textureSampleLevel(env_tex, env_samp, uv, clamped_lod).rgb;
    let exposure = max(mat.env_params.z, 0.05);
    return max(hdr_lin * exposure, vec3<f32>(0.0));
}

// High-contrast studio cyclorama with softboxes so metals, clearcoats & glass read cleanly even without an HDRI
fn studio_env_procedural(dir_in: vec3<f32>, roughness: f32) -> vec3<f32> {
    let d = normalize(dir_in);
    let up = d.z;
    let horizon = smoothstep(-0.32, 0.48, up);
    let floor_col = vec3<f32>(0.065, 0.070, 0.084);
    let mid_col = vec3<f32>(0.21, 0.23, 0.27);
    let zenith_col = vec3<f32>(0.48, 0.53, 0.62);
    var col = mix(floor_col, mid_col, smoothstep(-0.52, 0.06, up));
    col = mix(col, zenith_col, horizon);

    let blur = mix(0.05, 0.46, roughness * roughness);

    // Primary overhead studio softbox (slightly warm)
    let sb1_dir = normalize(vec3<f32>(0.42, -0.36, 0.83));
    let sb1 = smoothstep(0.84 - blur, 0.97, dot(d, sb1_dir));
    col += vec3<f32>(1.55, 1.50, 1.42) * sb1 * (1.0 - 0.52 * roughness);

    // Cool left strip light
    let sb2_dir = normalize(vec3<f32>(-0.78, 0.42, 0.46));
    let sb2 = smoothstep(0.76 - blur, 0.95, dot(d, sb2_dir));
    col += vec3<f32>(0.74, 0.88, 1.12) * sb2 * (1.0 - 0.42 * roughness);

    // Crisp horizon reflection band for metallic curvature readability
    let band = exp(-pow((up - 0.14) / (0.085 + roughness * 0.34), 2.0));
    col += vec3<f32>(0.36, 0.39, 0.45) * band * (1.0 - 0.48 * roughness);

    return col;
}

fn sample_env_linear(dir: vec3<f32>, roughness: f32) -> vec3<f32> {
    let proc_env = studio_env_procedural(dir, roughness);
    if mat.env_params.w > 0.5 {
        let max_mip = max(mat.cam_up_pad.w, 1.0);
        let lod = clamp(roughness * roughness * max_mip * 0.92, 0.0, max_mip);
        let hdri = sample_hdri_linear(dir, lod);
        let blend = clamp(mat.env_params.x, 0.0, 1.25);
        return mix(proc_env * 0.45, hdri, clamp(blend, 0.0, 1.0));
    }
    return proc_env;
}

// GGX microfacet BRDF helpers
fn distribution_ggx(ndoth: f32, roughness: f32) -> f32 {
    let a = max(roughness * roughness, 0.002);
    let a2 = a * a;
    let denom = ndoth * ndoth * (a2 - 1.0) + 1.0;
    return a2 / max(PI * denom * denom, 1e-5);
}

fn distribution_ggx_aniso(ndoth: f32, tdoth: f32, bdoth: f32, ax: f32, ay: f32) -> f32 {
    let ax2 = max(ax * ax, 0.0004);
    let ay2 = max(ay * ay, 0.0004);
    let term = (tdoth * tdoth) / ax2 + (bdoth * bdoth) / ay2 + ndoth * ndoth;
    return 1.0 / max(PI * ax * ay * term * term, 1e-5);
}

fn geometry_schlick_ggx(ndotv: f32, roughness: f32) -> f32 {
    let r = roughness + 1.0;
    let k = (r * r) / 8.0;
    return ndotv / max(ndotv * (1.0 - k) + k, 1e-5);
}

fn geometry_smith(ndotv: f32, ndotl: f32, roughness: f32) -> f32 {
    return geometry_schlick_ggx(ndotv, roughness) * geometry_schlick_ggx(ndotl, roughness);
}

fn fresnel_schlick(cos_theta: f32, f0: vec3<f32>) -> vec3<f32> {
    let p = pow(clamp(1.0 - cos_theta, 0.0, 1.0), 5.0);
    return f0 + (vec3<f32>(1.0) - f0) * p;
}

fn fresnel_schlick_roughness(cos_theta: f32, f0: vec3<f32>, roughness: f32) -> vec3<f32> {
    let p = pow(clamp(1.0 - cos_theta, 0.0, 1.0), 5.0);
    let max_f = max(vec3<f32>(1.0 - roughness), f0);
    return f0 + (max_f - f0) * p;
}

// Vivid full-spectrum iridescent rainbow curve (clean multi-hue sweep across view & curvature)
fn iridescent_rainbow(phase_in: f32) -> vec3<f32> {
    let p = phase_in * TAU;
    let raw = vec3<f32>(
        0.5 + 0.5 * cos(p),
        0.5 + 0.5 * cos(p + 2.0943951),
        0.5 + 0.5 * cos(p + 4.1887902),
    );
    return pow(clamp(raw, vec3<f32>(0.02), vec3<f32>(1.0)), vec3<f32>(1.15));
}

fn make_orthonormal_basis(n: vec3<f32>) -> mat2x3<f32> {
    let ref_v = select(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 0.0, 1.0), abs(n.z) < 0.92);
    let t = normalize(cross(ref_v, n));
    let b = normalize(cross(n, t));
    return mat2x3<f32>(t, b);
}

fn eval_single_light(
    n: vec3<f32>,
    v: vec3<f32>,
    t: vec3<f32>,
    b: vec3<f32>,
    l: vec3<f32>,
    radiance: vec3<f32>,
    albedo: vec3<f32>,
    metallic: f32,
    roughness: f32,
    aniso_y: f32,
    f0: vec3<f32>,
    clearcoat: f32,
    cc_rough: f32,
) -> vec3<f32> {
    let ndotl = max(dot(n, l), 0.0);
    if ndotl <= 0.0001 {
        return vec3<f32>(0.0);
    }
    let ndotv = max(dot(n, v), 0.001);
    let h = normalize(l + v);
    let ndoth = max(dot(n, h), 0.0);
    let hdotv = max(dot(h, v), 0.0);

    let f = fresnel_schlick(hdotv, f0);
    let g = geometry_smith(ndotv, ndotl, roughness);
    var d: f32;
    if abs(aniso_y - roughness) > 0.01 {
        let ax = max(roughness * roughness, 0.02);
        let ay = max(aniso_y * aniso_y, 0.02);
        d = distribution_ggx_aniso(ndoth, dot(t, h), dot(b, h), ax, ay);
    } else {
        d = distribution_ggx(ndoth, roughness);
    }

    let spec = (d * g * f) / max(4.0 * ndotv * ndotl, 0.001);
    let kd = (vec3<f32>(1.0) - f) * (1.0 - metallic);
    var out_c = (kd * albedo / PI + spec) * radiance * ndotl;

    if clearcoat > 0.001 {
        let f_cc = fresnel_schlick(hdotv, vec3<f32>(0.04));
        let d_cc = distribution_ggx(ndoth, cc_rough);
        let g_cc = geometry_smith(ndotv, ndotl, cc_rough);
        let spec_cc = (d_cc * g_cc * f_cc) / max(4.0 * ndotv * ndotl, 0.001);
        out_c += spec_cc * radiance * ndotl * clearcoat;
    }
    return out_c;
}

fn eval_pbr_studio(
    n: vec3<f32>,
    v: vec3<f32>,
    v_refl: vec3<f32>,
    t: vec3<f32>,
    b: vec3<f32>,
    albedo: vec3<f32>,
    metallic: f32,
    roughness: f32,
    aniso_y: f32,
    f0_override: vec3<f32>,
    clearcoat: f32,
    cc_rough: f32,
    ibl_spec_scale: f32,
) -> vec3<f32> {
    let f0 = mix(f0_override, albedo, metallic);
    let ndotv = max(dot(n, v), 0.001);
    let refl_dir = normalize(reflect(-v_refl, n));

    // Three-point calibrated CAD studio softbox rig
    let l1 = normalize(vec3<f32>(5.5, -4.8, 7.8));
    let l2 = normalize(vec3<f32>(-6.8, 5.4, 3.8));
    let l3 = normalize(vec3<f32>(1.8, 3.6, -6.5));

    let c1 = vec3<f32>(2.35, 2.28, 2.18);
    let c2 = vec3<f32>(0.88, 1.00, 1.20);
    let c3 = vec3<f32>(0.55, 0.60, 0.72);

    var lo = eval_single_light(n, v, t, b, l1, c1, albedo, metallic, roughness, aniso_y, f0, clearcoat, cc_rough);
    lo += eval_single_light(n, v, t, b, l2, c2, albedo, metallic, roughness, aniso_y, f0, clearcoat, cc_rough);
    lo += eval_single_light(n, v, t, b, l3, c3, albedo, metallic, roughness, aniso_y, f0, clearcoat, cc_rough);

    // IBL diffuse irradiance + roughness-mapped specular reflection
    let f_ibl = fresnel_schlick_roughness(ndotv, f0, roughness);
    let kd_ibl = (vec3<f32>(1.0) - f_ibl) * (1.0 - metallic);
    let irradiance = sample_env_linear(n, 0.92);
    let diffuse_ibl = irradiance * albedo * kd_ibl * 0.78;

    let env_spec = sample_env_linear(refl_dir, roughness);
    let spec_brdf_approx = f_ibl * mix(0.95, 0.42, roughness);
    var spec_ibl = env_spec * spec_brdf_approx * ibl_spec_scale;

    if clearcoat > 0.001 {
        let cc_f = fresnel_schlick_roughness(ndotv, vec3<f32>(0.045), cc_rough);
        let cc_env = sample_env_linear(refl_dir, cc_rough);
        spec_ibl += cc_env * cc_f * clearcoat * 1.15;
    }

    return lo + diffuse_ibl + spec_ibl;
}

fn heatmap_scientific_k(t_in: f32) -> vec3<f32> {
    let u = clamp(t_in * 0.5 + 0.5, 0.0, 1.0);
    let c0 = vec3<f32>(0.06, 0.16, 0.78);
    let c1 = vec3<f32>(0.02, 0.72, 0.88);
    let c2 = vec3<f32>(0.10, 0.80, 0.30);
    let c3 = vec3<f32>(0.98, 0.80, 0.08);
    let c4 = vec3<f32>(0.92, 0.12, 0.14);
    if u < 0.25 {
        return mix(c0, c1, u * 4.0);
    } else if u < 0.50 {
        return mix(c1, c2, (u - 0.25) * 4.0);
    } else if u < 0.75 {
        return mix(c2, c3, (u - 0.50) * 4.0);
    }
    return mix(c3, c4, (u - 0.75) * 4.0);
}

fn studio_env_liquid_chrome(r: vec3<f32>, light_mode: f32) -> vec3<f32> {
    let y = r.y;
    let az = atan2(r.z, r.x);

    let dark_base = mix(
        vec3<f32>(0.03, 0.035, 0.045),
        vec3<f32>(0.14, 0.16, 0.20),
        smoothstep(-0.4, 0.6, y),
    );
    let light_base = mix(
        vec3<f32>(0.24, 0.27, 0.32),
        vec3<f32>(0.66, 0.70, 0.76),
        smoothstep(-0.35, 0.55, y),
    );
    let base = mix(dark_base, light_base, light_mode);

    let strip1 = smoothstep(0.55, 0.92, dot(r, normalize(vec3<f32>(0.35, 0.88, 0.30))));
    let strip2 = smoothstep(0.68, 0.96, dot(r, normalize(vec3<f32>(-0.65, 0.52, -0.50))));
    let horizon = exp(-abs(y) * 9.0) * (0.55 + 0.45 * sin(az * 2.0));

    return base
        + vec3<f32>(1.0, 1.0, 1.02) * strip1 * 1.25
        + vec3<f32>(0.75, 0.85, 1.0) * strip2 * 0.72
        + vec3<f32>(0.32, 0.36, 0.42) * horizon;
}

fn heatmap_scientific_h(t_in: f32) -> vec3<f32> {
    let u = clamp(t_in * 0.5 + 0.5, 0.0, 1.0);
    let c_neg = vec3<f32>(0.06, 0.46, 0.96);
    let c_mid = vec3<f32>(0.14, 0.82, 0.48);
    let c_pos = vec3<f32>(0.96, 0.16, 0.44);
    if u < 0.5 {
        return mix(c_neg, c_mid, u * 2.0);
    }
    return mix(c_mid, c_pos, (u - 0.5) * 2.0);
}

@fragment
fn fragment(in: FragIn, @builtin(front_facing) is_front: bool) -> @location(0) vec4<f32> {
    var v = normalize(-mat.cam_fwd_kind.xyz);
    var v_refl = v;
    if mat.cam_pos_ortho.w < 0.5 {
        let to_cam = mat.cam_pos_ortho.xyz - in.world_position.xyz;
        let to_cam_len = length(to_cam);
        v = select(vec3<f32>(0.0, 0.0, 1.0), to_cam / to_cam_len, to_cam_len > 1e-5);
        v_refl = v;
    } else {
        let cam_dist = max(length(mat.cam_pos_ortho.xyz), 2.0);
        let spread = 0.26 / cam_dist;
        let lat = mat.cam_right_sel.xyz * dot(in.world_position.xyz, mat.cam_right_sel.xyz)
                + mat.cam_up_pad.xyz * dot(in.world_position.xyz, mat.cam_up_pad.xyz);
        v_refl = normalize(v - lat * spread);
    }

    let n_len = length(in.world_normal);
    var n = select(v, in.world_normal / n_len, n_len > 1e-5);
    if !is_front {
        n = -n;
    }
    // Guarantee double-sided open, mirrored, or Delaunay-trimmed surfaces never invert away from the camera
    if dot(n, v) < -0.15 {
        n = -n;
    }

    // Compute screen-space derivatives in uniform control flow (100% WebGPU/Naga compliant)
    let r_view = normalize(reflect(-v, n));
    let zebra_coord = (dot(r_view, mat.cam_right_sel.xyz) * 0.35 + dot(r_view, mat.cam_up_pad.xyz) * 0.92) * 10.0;
    let zebra_fw = max(fwidth(zebra_coord), 0.002);
    let k_fw = max(fwidth(in.uv.x * 6.0), 0.002);
    let h_fw = max(fwidth(in.uv.y * 6.0), 0.002);
    let holo_grid_fw = max(fwidth(in.world_position.xyz * 4.0), vec3<f32>(0.002));

    let nv = normalize(vec3<f32>(
        dot(n, mat.cam_right_sel.xyz),
        dot(n, mat.cam_up_pad.xyz),
        max(dot(n, -mat.cam_fwd_kind.xyz), 0.0),
    ));
    let ndotv = max(dot(n, v), 0.001);
    let basis = make_orthonormal_basis(n);
    let t_dir = basis[0];
    let b_dir = basis[1];
    let refl_dir = normalize(reflect(-v_refl, n));
    let kind = i32(round(mat.cam_fwd_kind.w));

    var lin_col = vec3<f32>(0.36, 0.38, 0.41);
    var alpha = 1.0;
    var apply_tonemap = true;

    if kind == 0 {
        // 0: Default (clean neutral studio CAD grey)
        let albedo = vec3<f32>(0.40, 0.42, 0.45);
        lin_col = eval_pbr_studio(n, v, v_refl, t_dir, b_dir, albedo, 0.0, 0.48, 0.48, vec3<f32>(0.04), 0.0, 0.2, 0.62);
    } else if kind == 1 {
        // 1: Sculpt Clay (classic warm ZBrush/Blender terracotta sculpt clay)
        let albedo = vec3<f32>(0.56, 0.145, 0.075);
        var clay = eval_pbr_studio(n, v, v_refl, t_dir, b_dir, albedo, 0.0, 0.62, 0.62, vec3<f32>(0.035), 0.0, 0.2, 0.40);
        let l1 = normalize(vec3<f32>(5.5, -4.8, 7.8));
        let wrap = clamp((dot(n, l1) + 0.45) / 1.45, 0.0, 1.0);
        let sss_band = wrap * (1.0 - max(dot(n, l1), 0.0));
        let rim = pow(1.0 - ndotv, 2.8) * 0.16;
        clay += vec3<f32>(0.58, 0.16, 0.06) * sss_band * 0.46 + vec3<f32>(0.62, 0.26, 0.15) * rim;
        lin_col = clay;
    } else if kind == 2 {
        // 2: Solid Metallic / Aluminium Steel (clean machined silver-aluminium steel)
        let f0_steel = vec3<f32>(0.85, 0.88, 0.92);
        lin_col = eval_pbr_studio(n, v, v_refl, t_dir, b_dir, f0_steel, 1.0, 0.20, 0.26, f0_steel, 0.0, 0.1, 1.15);
    } else if kind == 3 {
        // 3: Bronze-Gold (rich warm architectural bronze-gold metal)
        let f0_gold = vec3<f32>(0.96, 0.72, 0.29);
        lin_col = eval_pbr_studio(n, v, v_refl, t_dir, b_dir, f0_gold, 1.0, 0.21, 0.27, f0_gold, 0.0, 0.1, 1.12);
    } else if kind == 4 {
        // 4: Rainbow Metal Light (Iridescent SilverMetal — gleaming silver chrome with vivid rainbow sweep)
        let phase = (1.0 - ndotv) * 1.15 + nv.x * 0.28 + nv.y * 0.22 + 0.08;
        let irid = iridescent_rainbow(phase);
        let irid_mix = 0.26 + 0.56 * smoothstep(0.05, 0.85, 1.0 - ndotv);
        let silver = vec3<f32>(0.88, 0.90, 0.94);
        let f0_prism = mix(silver, mix(silver, irid * 1.22, 0.78), irid_mix);
        var col = eval_pbr_studio(n, v, v_refl, t_dir, b_dir, f0_prism, 1.0, 0.16, 0.16, f0_prism, 0.45, 0.06, 1.20);
        // Preserve vibrant pastel-prism luster through ACES tonemapping
        col += irid * (0.07 + 0.24 * pow(1.0 - ndotv, 1.55));
        lin_col = col;
    } else if kind == 5 {
        // 5: Rainbow Metal Dark (Iridescent DarkSilverMetal — sleek dark silver/gunmetal with vivid oil-slick rainbow)
        let phase = (1.0 - ndotv) * 1.25 - nv.x * 0.26 + nv.y * 0.28 + 0.42;
        let irid = iridescent_rainbow(phase);
        let irid_strength = 0.24 + 0.68 * smoothstep(0.06, 0.86, 1.0 - ndotv);
        let dark_silver = vec3<f32>(0.15, 0.17, 0.21);
        let base_dark = mix(dark_silver, irid * 0.62, irid_strength * 0.72);
        let f0_dark = mix(vec3<f32>(0.24, 0.27, 0.33), irid * 1.12, irid_strength);
        var col = eval_pbr_studio(n, v, v_refl, t_dir, b_dir, base_dark, 0.96, 0.17, 0.17, f0_dark, 0.58, 0.06, 1.14);
        col += irid * (0.045 + 0.24 * pow(1.0 - ndotv, 1.65));
        lin_col = col;
    } else if kind == 6 {
        // 6: Green Plastic (vibrant glossy CAD green polymer with sharp white clearcoat)
        let green_alb = vec3<f32>(0.028, 0.40, 0.11);
        var col = eval_pbr_studio(n, v, v_refl, t_dir, b_dir, green_alb, 0.0, 0.30, 0.30, vec3<f32>(0.044), 0.95, 0.055, 0.85);
        col += vec3<f32>(0.015, 0.14, 0.04) * (1.0 - ndotv) * 0.22;
        lin_col = col;
    } else if kind == 7 {
        // 7: Dark Rubber (readable charcoal-graphite vulcanized rubber with soft matte sheen)
        let rubber = vec3<f32>(0.052, 0.055, 0.062);
        var col = eval_pbr_studio(n, v, v_refl, t_dir, b_dir, rubber, 0.0, 0.78, 0.78, vec3<f32>(0.028), 0.0, 0.4, 0.34);
        let sheen = pow(1.0 - ndotv, 3.2) * 0.12;
        col += vec3<f32>(0.20, 0.21, 0.24) * sheen;
        lin_col = col;
    } else if kind == 8 {
        // 8: Rainbow Glass (crystal-clear optical glass with chromatic dispersion ONLY at prism/grazing angles)
        let f_glass = fresnel_schlick(ndotv, vec3<f32>(0.04));
        let r_r = refract(-v_refl, n, 1.0 / 1.44);
        let r_g = refract(-v_refl, n, 1.0 / 1.52);
        let r_b = refract(-v_refl, n, 1.0 / 1.62);
        let env_r = sample_env_linear(select(refl_dir, r_r, length(r_r) > 0.01), 0.04).r;
        let env_g = sample_env_linear(select(refl_dir, r_g, length(r_g) > 0.01), 0.04).g;
        let env_b = sample_env_linear(select(refl_dir, r_b, length(r_b) > 0.01), 0.04).b;
        let refr_col = vec3<f32>(env_r, env_g, env_b);
        let env_refl = sample_env_linear(refl_dir, 0.025);

        // Dispersion spectrum shows at oblique/grazing prism angles, keeping center crystal clear
        let disp_phase = (1.0 - ndotv) * 1.85 + nv.x * 0.45 - nv.y * 0.35;
        let disp_spec = iridescent_rainbow(disp_phase);
        let prism_angle = smoothstep(0.30, 0.78, 1.0 - ndotv);
        let caustic_band = 0.45 + 0.55 * abs(sin((nv.x * 1.5 + nv.y * 1.2) * PI));
        let prism_mask = prism_angle * caustic_band;

        // Razor-sharp white optical reflections from key & fill softboxes
        let l1 = normalize(vec3<f32>(5.5, -4.8, 7.8));
        let l2 = normalize(vec3<f32>(-6.8, 5.4, 3.8));
        let h1 = normalize(l1 + v);
        let h2 = normalize(l2 + v);
        let spec1 = distribution_ggx(max(dot(n, h1), 0.0), 0.038) * 0.095;
        let spec2 = distribution_ggx(max(dot(n, h2), 0.0), 0.060) * 0.045;

        let clear_body = refr_col * vec3<f32>(0.94, 0.985, 1.0);
        let glass_mix = mix(clear_body, env_refl * 1.22, clamp(f_glass.x * 1.45 + 0.06, 0.0, 0.92));
        lin_col = glass_mix
            + disp_spec * prism_mask * 0.88
            + vec3<f32>(1.0, 0.995, 0.985) * (spec1 + spec2);
        alpha = clamp(
            0.11 + 0.62 * pow(1.0 - ndotv, 2.3) + prism_mask * 0.18 + clamp((spec1 + spec2) * 0.55, 0.0, 0.50),
            0.10,
            0.92,
        );
    } else if kind == 9 {
        // 9: Zebra Stripes / Surface Analyser (seamless derivative-AA reflection stripes)
        let s = sin(zebra_coord * TAU);
        let aa = max(zebra_fw * TAU * 0.65, 0.015);
        let zebra = smoothstep(-aa, aa, s);
        let soft_shade = 0.84 + 0.16 * max(dot(n, normalize(vec3<f32>(3.0, -3.0, 6.0))), 0.0);
        let srgb_z = mix(vec3<f32>(0.035, 0.038, 0.044), vec3<f32>(0.97, 0.98, 1.0), zebra) * soft_shade;
        lin_col = srgb_to_linear_rgb(srgb_z);
        apply_tonemap = false;
    } else if kind == 10 {
        // 10: Check Normal Matcap (Blender check_normal+y view-space normal matcap)
        let v_right = clamp(dot(n, mat.cam_right_sel.xyz), -1.0, 1.0);
        let v_up = clamp(dot(n, mat.cam_up_pad.xyz), -1.0, 1.0);
        let v_front = clamp(dot(n, -mat.cam_fwd_kind.xyz), 0.0, 1.0);
        let srgb_n = vec3<f32>(0.5 + 0.5 * v_right, 0.5 + 0.5 * v_up, 0.5 + 0.5 * v_front);
        lin_col = srgb_to_linear_rgb(srgb_n);
        apply_tonemap = false;
    } else if kind == 11 {
        // 11: Gaussian K (pure scientific curvature heatmap with AA iso-contours, no ACES hue shift)
        let k_norm = clamp(in.uv.x, -1.0, 1.0);
        let base_srgb = heatmap_scientific_k(k_norm);
        let iso = abs(fract(in.uv.x * 6.0 + 0.5) - 0.5);
        let contour = 1.0 - smoothstep(0.0, k_fw * 1.35, iso);
        let l1 = normalize(vec3<f32>(5.5, -4.8, 7.8));
        let l2 = normalize(vec3<f32>(-6.8, 5.4, 3.8));
        let diff = 0.62 + 0.30 * max(dot(n, l1), 0.0) + 0.10 * max(dot(n, l2), 0.0);
        let spec = pow(max(dot(n, normalize(l1 + v)), 0.0), 36.0) * 0.14;
        let shaded_srgb = clamp(base_srgb * diff + vec3<f32>(spec), vec3<f32>(0.0), vec3<f32>(1.0));
        lin_col = srgb_to_linear_rgb(mix(shaded_srgb, shaded_srgb * 0.45, contour * 0.42));
        apply_tonemap = false;
    } else if kind == 12 {
        // 12: Mean H (pure scientific mean-curvature diverging colormap + AA iso-contours)
        let h_norm = clamp(in.uv.y, -1.0, 1.0);
        let base_srgb = heatmap_scientific_h(h_norm);
        let iso = abs(fract(in.uv.y * 6.0 + 0.5) - 0.5);
        let contour = 1.0 - smoothstep(0.0, h_fw * 1.35, iso);
        let l1 = normalize(vec3<f32>(5.5, -4.8, 7.8));
        let l2 = normalize(vec3<f32>(-6.8, 5.4, 3.8));
        let diff = 0.62 + 0.30 * max(dot(n, l1), 0.0) + 0.10 * max(dot(n, l2), 0.0);
        let spec = pow(max(dot(n, normalize(l1 + v)), 0.0), 36.0) * 0.14;
        let shaded_srgb = clamp(base_srgb * diff + vec3<f32>(spec), vec3<f32>(0.0), vec3<f32>(1.0));
        lin_col = srgb_to_linear_rgb(mix(shaded_srgb, shaded_srgb * 0.45, contour * 0.42));
        apply_tonemap = false;
    } else if kind == 13 {
        // 13: Reflective Polycarbonate (smoked metallic slate core + IOR 1.58 optical mirror clearcoat)
        let poly_core = vec3<f32>(0.055, 0.062, 0.078);
        let f0_poly = vec3<f32>(0.24, 0.27, 0.32);
        lin_col = eval_pbr_studio(n, v, v_refl, t_dir, b_dir, poly_core, 0.58, 0.22, 0.22, f0_poly, 1.0, 0.045, 1.25);
    } else if kind == 15 {
        // 15: Liquid Chrome (studio HDRI reflection synthesis with cobalt & magenta grazing rim dispersion)
        let light_mode = clamp(mat.time_params.w, 0.0, 1.0);
        // Convert Z-up world vectors to Y-up studio environment space
        let n_yup = normalize(vec3<f32>(n.x, n.z, -n.y));
        let r_yup = normalize(vec3<f32>(refl_dir.x, refl_dir.z, -refl_dir.y));

        let fresnel = pow(1.0 - max(dot(n, v), 0.0), 3.2);
        let ndotl = max(dot(n_yup, normalize(vec3<f32>(0.45, 0.82, 0.38))), 0.0);

        let env = studio_env_liquid_chrome(r_yup, light_mode);
        let disp = mix(
            vec3<f32>(0.0, 0.42, 0.95),
            vec3<f32>(0.86, 0.08, 0.72),
            0.5 + 0.5 * sin(r_yup.x * 4.2 + r_yup.z * 3.1),
        );
        var col = env * (0.92 + 0.15 * ndotl) + disp * fresnel * 0.52;
        col = col / (col + vec3<f32>(0.35)) * 1.28;
        lin_col = srgb_to_linear_rgb(clamp(col, vec3<f32>(0.0), vec3<f32>(1.0)));
        apply_tonemap = false;
    } else {
        // 14: Hologram (anti-aliased 3D lattice, volumetric scan sweep, chromatic Fresnel rim)
        let t = mat.time_params.x;
        let holo_fres = pow(1.0 - ndotv, 1.85);

        let sweep_phase = fract(in.world_position.z * 0.42 - t * 0.24);
        let scan_beam = smoothstep(0.0, 0.09, sweep_phase) * (1.0 - smoothstep(0.09, 0.38, sweep_phase));
        let ripple = 0.5 + 0.5 * sin(in.world_position.z * 5.2 + dot(in.world_position.xy, vec2<f32>(2.4, -1.9)) - t * 1.35);
        let fine_scan = 0.76 + 0.24 * smoothstep(-0.22, 0.22, sin(in.world_position.z * 48.0 - t * 3.1));

        let g_dist = abs(fract(in.world_position.xyz * 4.0 + 0.5) - vec3<f32>(0.5));
        let g_edge = vec3<f32>(1.0) - smoothstep(vec3<f32>(0.0), holo_grid_fw * 1.35, g_dist);
        let grid_line = max(max(g_edge.x, g_edge.y), g_edge.z);

        let irid = iridescent_rainbow((1.0 - ndotv) * 0.85 + t * 0.12 + nv.x * 0.14);
        let rim_base = mix(
            vec3<f32>(0.10, 0.88, 1.0),
            vec3<f32>(0.68, 0.20, 1.0),
            clamp(0.28 + 0.52 * sin(t * 0.7 + nv.y * 3.2), 0.0, 1.0),
        );
        let rim_col = mix(rim_base, irid, 0.28);
        let core_col = select(vec3<f32>(0.06, 0.10, 0.58), vec3<f32>(0.015, 0.32, 0.68), is_front);
        let shimmer = 0.94 + 0.06 * sin(t * 6.4 + sin(t * 2.3) * 1.8);

        let env_refl = sample_env_linear(refl_dir, 0.14);
        var holo = mix(core_col, rim_col * 1.35, clamp(0.16 + 0.86 * holo_fres, 0.0, 1.0));
        holo = holo * fine_scan * mix(0.86, 1.14, ripple) * shimmer;
        holo += grid_line * rim_col * (0.16 + 0.48 * holo_fres + 0.36 * scan_beam);
        holo += scan_beam * mix(vec3<f32>(0.25, 0.92, 1.0), irid, 0.32) * (0.34 + 0.48 * holo_fres);
        holo += env_refl * vec3<f32>(0.24, 0.78, 1.0) * (0.14 + 0.32 * holo_fres);

        lin_col = holo;
        let face_base_a = select(0.10, 0.15, is_front);
        alpha = clamp(
            face_base_a + 0.62 * holo_fres + scan_beam * 0.24 + grid_line * 0.18,
            0.12,
            0.94,
        );
    }

    if apply_tonemap {
        let mapped = aces_filmic(max(lin_col, vec3<f32>(0.0)));
        return vec4<f32>(mapped, alpha);
    }
    return vec4<f32>(clamp(lin_col, vec3<f32>(0.0), vec3<f32>(1.0)), alpha);
}
