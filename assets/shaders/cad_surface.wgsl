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

// High-contrast studio cyclorama with softboxes so metals, clearcoats & glass look sharp even without an HDRI
fn studio_env_procedural(dir_in: vec3<f32>, roughness: f32) -> vec3<f32> {
    let d = normalize(dir_in);
    let up = d.z;
    let horizon = smoothstep(-0.35, 0.45, up);
    let floor_col = vec3<f32>(0.055, 0.060, 0.072);
    let mid_col = vec3<f32>(0.18, 0.20, 0.24);
    let zenith_col = vec3<f32>(0.42, 0.47, 0.56);
    var col = mix(floor_col, mid_col, smoothstep(-0.55, 0.05, up));
    col = mix(col, zenith_col, horizon);

    let blur = mix(0.06, 0.48, roughness * roughness);

    // Primary overhead studio softbox (slightly warm)
    let sb1_dir = normalize(vec3<f32>(0.42, -0.36, 0.83));
    let sb1 = smoothstep(0.84 - blur, 0.97, dot(d, sb1_dir));
    col += vec3<f32>(1.45, 1.40, 1.32) * sb1 * (1.0 - 0.55 * roughness);

    // Cool left strip light
    let sb2_dir = normalize(vec3<f32>(-0.78, 0.42, 0.46));
    let sb2 = smoothstep(0.76 - blur, 0.95, dot(d, sb2_dir));
    col += vec3<f32>(0.68, 0.82, 1.08) * sb2 * (1.0 - 0.45 * roughness);

    // Horizon specular strip band for crisp metallic curvature reading
    let band = exp(-pow((up - 0.14) / (0.09 + roughness * 0.35), 2.0));
    col += vec3<f32>(0.32, 0.35, 0.40) * band * (1.0 - 0.5 * roughness);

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

// Physically-inspired GGX microfacet BRDF helpers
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

// Physical thin-film interference spectrum (phase shift across R/G/B wavelengths)
fn thin_film_iridescence(cos_theta: f32, film_phase: f32) -> vec3<f32> {
    let opd = film_phase * sqrt(max(1.0 - 0.56 * (1.0 - cos_theta * cos_theta), 0.05));
    let phase = opd * TAU;
    let r = 0.5 + 0.5 * cos(phase * 1.00);
    let g = 0.5 + 0.5 * cos(phase * 1.18 + 2.0943951);
    let b = 0.5 + 0.5 * cos(phase * 1.42 + 4.1887902);
    return clamp(vec3<f32>(r, g, b), vec3<f32>(0.02), vec3<f32>(1.0));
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
    let c2 = vec3<f32>(0.85, 0.98, 1.18);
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
    let c0 = vec3<f32>(0.05, 0.14, 0.68);
    let c1 = vec3<f32>(0.04, 0.66, 0.82);
    let c2 = vec3<f32>(0.12, 0.74, 0.30);
    let c3 = vec3<f32>(0.96, 0.76, 0.10);
    let c4 = vec3<f32>(0.88, 0.12, 0.14);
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
        let cam_dist = max(length(mat.cam_pos_ortho.xyz), 2.0);
        let spread = 0.26 / cam_dist;
        let lat = mat.cam_right_sel.xyz * dot(in.world_position.xyz, mat.cam_right_sel.xyz)
                + mat.cam_up_pad.xyz * dot(in.world_position.xyz, mat.cam_up_pad.xyz);
        v_refl = normalize(v - lat * spread);
    }

    // Compute screen-space derivatives in uniform control flow (100% WebGPU/Naga compliant)
    let r_view = normalize(reflect(-v, n));
    let zebra_coord = (dot(r_view, mat.cam_right_sel.xyz) * 0.35 + dot(r_view, mat.cam_up_pad.xyz) * 0.92) * 10.5;
    let zebra_fw = max(fwidth(zebra_coord), 0.002);
    let k_fw = max(fwidth(in.uv.x * 6.0), 0.002);
    let h_fw = max(fwidth(in.uv.y * 6.0), 0.002);
    let holo_grid_fw = max(fwidth(in.world_position.xyz * 4.0), vec3<f32>(0.002));
    let brush_coord = dot(in.world_position.xyz, vec3<f32>(0.8, 0.6, 0.25)) * 120.0;
    let brush_fw = max(fwidth(brush_coord), 0.01);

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

    var lin_col = vec3<f32>(0.32, 0.33, 0.35);
    var alpha = 1.0;
    var apply_tonemap = true;

    if kind == 0 {
        // 0: Default Studio CAD Matte-Satin Grey (clean industrial design shading)
        let albedo = vec3<f32>(0.34, 0.355, 0.38);
        lin_col = eval_pbr_studio(n, v, v_refl, t_dir, b_dir, albedo, 0.0, 0.56, 0.56, vec3<f32>(0.038), 0.0, 0.2, 0.65);
    } else if kind == 1 {
        // 1: Sculpt Clay (terracotta with warm subsurface terminator scatter & velvety clay rim)
        let albedo = vec3<f32>(0.42, 0.115, 0.062);
        var clay = eval_pbr_studio(n, v, v_refl, t_dir, b_dir, albedo, 0.0, 0.68, 0.68, vec3<f32>(0.032), 0.0, 0.2, 0.42);
        let l1 = normalize(vec3<f32>(5.5, -4.8, 7.8));
        let wrap = clamp((dot(n, l1) + 0.45) / 1.45, 0.0, 1.0);
        let sss_band = wrap * (1.0 - max(dot(n, l1), 0.0));
        let rim = pow(1.0 - ndotv, 3.0) * 0.14;
        clay += vec3<f32>(0.48, 0.13, 0.05) * sss_band * 0.42 + vec3<f32>(0.55, 0.25, 0.16) * rim;
        lin_col = clay;
    } else if kind == 2 {
        // 2: Brushed Steel (true anisotropic GGX brushed stainless with micro-grain modulation)
        let micro_fade = clamp(1.0 - brush_fw * 0.35, 0.0, 1.0);
        let grain = sin(brush_coord) * 0.5 + sin(brush_coord * 2.37 + 1.4) * 0.3;
        let rough_x = clamp(0.24 + grain * 0.035 * micro_fade, 0.14, 0.42);
        let rough_y = clamp(0.46 + grain * 0.04 * micro_fade, 0.30, 0.62);
        let f0_steel = vec3<f32>(0.77, 0.80, 0.84) * (1.0 + grain * 0.025 * micro_fade);
        lin_col = eval_pbr_studio(n, v, v_refl, t_dir, b_dir, f0_steel, 1.0, rough_x, rough_y, f0_steel, 0.0, 0.1, 1.05);
    } else if kind == 3 {
        // 3: Bronze Gold (physical satin architectural gold/bronze conductor with anisotropic sheen)
        let micro_fade = clamp(1.0 - brush_fw * 0.35, 0.0, 1.0);
        let grain = sin(brush_coord * 0.85) * 0.5;
        let rough_x = clamp(0.26 + grain * 0.03 * micro_fade, 0.16, 0.42);
        let rough_y = clamp(0.42 + grain * 0.035 * micro_fade, 0.28, 0.58);
        let f0_gold = vec3<f32>(0.94, 0.68, 0.28);
        lin_col = eval_pbr_studio(n, v, v_refl, t_dir, b_dir, f0_gold, 1.0, rough_x, rough_y, f0_gold, 0.0, 0.1, 1.05);
    } else if kind == 4 {
        // 4: Prism Silver (thin-film iridescent titanium/PVD over bright polished silver)
        let irid = thin_film_iridescence(ndotv, 1.65 + nv.x * 0.22 + nv.y * 0.16);
        let fres = pow(1.0 - ndotv, 2.2);
        let f0_prism = mix(vec3<f32>(0.82, 0.84, 0.88), irid, 0.32 + 0.56 * fres);
        lin_col = eval_pbr_studio(n, v, v_refl, t_dir, b_dir, f0_prism, 0.96, 0.20, 0.20, f0_prism, 0.45, 0.08, 1.12);
    } else if kind == 5 {
        // 5: Prism Obsidian (deep carbon-black metal with intense thin-film grazing iridescence)
        let irid = thin_film_iridescence(ndotv, 1.95 + nv.y * 0.26 - nv.x * 0.18);
        let fres = pow(1.0 - ndotv, 2.0);
        let base_obs = vec3<f32>(0.032, 0.036, 0.045);
        let f0_obs = mix(vec3<f32>(0.18, 0.20, 0.26), irid * 0.95, 0.28 + 0.68 * fres);
        lin_col = eval_pbr_studio(n, v, v_refl, t_dir, b_dir, mix(base_obs, irid * 0.55, fres * 0.65), 0.92, 0.19, 0.19, f0_obs, 0.55, 0.07, 1.08);
    } else if kind == 6 {
        // 6: Emerald Gloss (deep emerald polymer with sharp IOR 1.52 dielectric clearcoat)
        let emerald = vec3<f32>(0.012, 0.26, 0.075);
        var col = eval_pbr_studio(n, v, v_refl, t_dir, b_dir, emerald, 0.0, 0.36, 0.36, vec3<f32>(0.042), 1.0, 0.065, 0.85);
        // Subtle subsurface emerald internal depth lift
        col += vec3<f32>(0.01, 0.14, 0.045) * (1.0 - ndotv) * 0.28;
        lin_col = col;
    } else if kind == 7 {
        // 7: Matte Rubber (high-roughness vulcanized elastomer with velvet grazing sheen)
        let rubber = vec3<f32>(0.022, 0.024, 0.027);
        var col = eval_pbr_studio(n, v, v_refl, t_dir, b_dir, rubber, 0.0, 0.86, 0.86, vec3<f32>(0.028), 0.0, 0.4, 0.32);
        let sheen = pow(1.0 - ndotv, 3.6) * 0.09;
        col += vec3<f32>(0.18, 0.19, 0.21) * sheen;
        lin_col = col;
    } else if kind == 8 {
        // 8: Prism Glass (chromatic Snell R/G/B refraction + optical Fresnel reflection + caustics)
        let f_glass = fresnel_schlick(ndotv, vec3<f32>(0.045));
        let r_r = refract(-v_refl, n, 1.0 / 1.48);
        let r_g = refract(-v_refl, n, 1.0 / 1.52);
        let r_b = refract(-v_refl, n, 1.0 / 1.56);
        let env_r = sample_env_linear(select(refl_dir, r_r, length(r_r) > 0.01), 0.06).r;
        let env_g = sample_env_linear(select(refl_dir, r_g, length(r_g) > 0.01), 0.06).g;
        let env_b = sample_env_linear(select(refl_dir, r_b, length(r_b) > 0.01), 0.06).b;
        let refr_col = vec3<f32>(env_r, env_g, env_b);
        let irid = thin_film_iridescence(ndotv, 1.45 + nv.x * 0.24 - nv.y * 0.20);
        let env_refl = sample_env_linear(refl_dir, 0.04);

        let l1 = normalize(vec3<f32>(5.5, -4.8, 7.8));
        let h1 = normalize(l1 + v);
        let spec_caustic = distribution_ggx(max(dot(n, h1), 0.0), 0.06) * 0.12;
        let edge_abs = mix(vec3<f32>(0.88, 0.96, 1.0), vec3<f32>(0.52, 0.78, 0.94), pow(1.0 - ndotv, 1.6));
        let disp_tint = mix(refr_col * edge_abs, irid * 0.95, 0.24 + 0.42 * pow(1.0 - ndotv, 2.0));

        lin_col = mix(disp_tint, env_refl * 1.25, clamp(f_glass.x * 1.35 + 0.10, 0.0, 0.95))
            + vec3<f32>(1.0, 0.99, 0.97) * spec_caustic;
        alpha = clamp(0.20 + 0.68 * pow(1.0 - ndotv, 2.2) + clamp(spec_caustic * 0.45, 0.0, 0.35), 0.18, 0.94);
    } else if kind == 9 {
        // 9: Zebra Iso (Class-A derivative-antialiased reflection lines for G0/G1/G2 inspection)
        let frac_z = fract(zebra_coord);
        let w = clamp(zebra_fw * 1.15, 0.005, 0.48);
        let edge1 = smoothstep(0.5 - w, 0.5 + w, frac_z);
        let edge2 = smoothstep(1.0 - w, 1.0, frac_z) + (1.0 - smoothstep(0.0, w, frac_z));
        let zebra = clamp(edge1 - edge2 * 0.5, 0.0, 1.0);
        let soft_shade = 0.78 + 0.22 * max(dot(n, normalize(vec3<f32>(3.0, -3.0, 6.0))), 0.0);
        let srgb_z = mix(vec3<f32>(0.045, 0.048, 0.055), vec3<f32>(0.96, 0.97, 0.99), zebra) * soft_shade;
        lin_col = srgb_to_linear_rgb(srgb_z);
        apply_tonemap = false;
    } else if kind == 10 {
        // 10: Normal Map (calibrated view-space normal inspection matcap)
        let v_right = clamp(dot(n, mat.cam_right_sel.xyz), -1.0, 1.0);
        let v_up = clamp(dot(n, mat.cam_up_pad.xyz), -1.0, 1.0);
        let v_front = max(dot(n, -mat.cam_fwd_kind.xyz), 0.0);
        let srgb_n = vec3<f32>(0.5 + 0.5 * v_right, 0.5 + 0.5 * v_up, 0.5 + 0.5 * v_front);
        lin_col = srgb_to_linear_rgb(srgb_n);
        apply_tonemap = false;
    } else if kind == 11 {
        // 11: Gaussian K (scientific curvature heatmap with derivative-antialiased iso-contours)
        let k_norm = clamp(in.uv.x, -1.0, 1.0);
        let base_lin = srgb_to_linear_rgb(heatmap_scientific_k(k_norm));
        let iso = abs(fract(in.uv.x * 6.0 + 0.5) - 0.5);
        let contour = 1.0 - smoothstep(0.0, k_fw * 1.4, iso);
        let shaded = eval_pbr_studio(n, v, v_refl, t_dir, b_dir, base_lin, 0.0, 0.52, 0.52, vec3<f32>(0.03), 0.0, 0.2, 0.45);
        lin_col = mix(shaded, shaded * 0.52, contour * 0.45);
    } else if kind == 12 {
        // 12: Mean H (scientific mean-curvature diverging colormap + iso-contours)
        let h_norm = clamp(in.uv.y, -1.0, 1.0);
        let u = clamp(h_norm * 0.5 + 0.5, 0.0, 1.0);
        let mean_srgb = mix(
            vec3<f32>(0.06, 0.52, 0.94),
            mix(vec3<f32>(0.16, 0.80, 0.48), vec3<f32>(0.94, 0.18, 0.48), clamp((u - 0.5) * 2.0, 0.0, 1.0)),
            clamp(u * 2.0, 0.0, 1.0),
        );
        let base_lin = srgb_to_linear_rgb(mean_srgb);
        let iso = abs(fract(in.uv.y * 6.0 + 0.5) - 0.5);
        let contour = 1.0 - smoothstep(0.0, h_fw * 1.4, iso);
        let shaded = eval_pbr_studio(n, v, v_refl, t_dir, b_dir, base_lin, 0.0, 0.52, 0.52, vec3<f32>(0.03), 0.0, 0.2, 0.45);
        lin_col = mix(shaded, shaded * 0.52, contour * 0.45);
    } else if kind == 13 {
        // 13: Reflective Polycarbonate (smoked metallic slate core + IOR 1.58 optical mirror clearcoat)
        let poly_core = vec3<f32>(0.045, 0.052, 0.066);
        let f0_poly = vec3<f32>(0.22, 0.25, 0.30);
        lin_col = eval_pbr_studio(n, v, v_refl, t_dir, b_dir, poly_core, 0.58, 0.24, 0.24, f0_poly, 1.0, 0.045, 1.25);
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

        let irid = thin_film_iridescence(ndotv, 1.25 + t * 0.08 + nv.x * 0.14);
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
