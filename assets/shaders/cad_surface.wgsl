struct CadMatUniform {
    cam_pos_ortho: vec4<f32>,
    cam_fwd_kind: vec4<f32>,
    cam_right_sel: vec4<f32>,
    cam_up_pad: vec4<f32>,
};

@group(3) @binding(0) var<uniform> mat: CadMatUniform;

struct FragIn {
    @location(0) world_position: vec4<f32>,
    @location(1) world_normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
};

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
    if mat.cam_pos_ortho.w < 0.5 {
        v = normalize(mat.cam_pos_ortho.xyz - in.world_position.xyz);
    }

    let nv = normalize(vec3<f32>(
        dot(n, mat.cam_right_sel.xyz),
        dot(n, mat.cam_up_pad.xyz),
        max(dot(n, -mat.cam_fwd_kind.xyz), 0.0),
    ));
    let ndotv = max(dot(n, v), 0.0);
    let fresnel = pow(1.0 - ndotv, 2.8);
    let kind = i32(round(mat.cam_fwd_kind.w));

    var srgb = vec3<f32>(0.60, 0.61, 0.63);
    var alpha = 1.0;

    if kind == 0 {
        // Default neutral studio CAD grey
        let ls = studio_lighting(n, v, 24.0, 0.14);
        srgb = vec3<f32>(0.58, 0.59, 0.61) * ls.x + vec3<f32>(ls.y);
    } else if kind == 1 {
        // Sculpt Clay: matte reddish terracotta clay
        let ls = studio_lighting(n, v, 14.0, 0.09);
        let rim = pow(1.0 - ndotv, 2.5) * 0.16;
        srgb = vec3<f32>(0.68, 0.33, 0.23) * ls.x + vec3<f32>(0.92, 0.64, 0.52) * (ls.y + rim);
    } else if kind == 2 {
        // Solid metallic / Aluminium Steel
        let ls = studio_lighting(n, v, 56.0, 0.55);
        let r = reflect(-v, n);
        let env = 0.5 + 0.5 * clamp(r.z * 0.7 + r.x * 0.3, -1.0, 1.0);
        let metal_base = mix(vec3<f32>(0.42, 0.45, 0.50), vec3<f32>(0.88, 0.91, 0.95), env);
        srgb = metal_base * (0.55 + 0.55 * ls.x) + vec3<f32>(0.94, 0.96, 1.0) * ls.y + fresnel * 0.18;
    } else if kind == 3 {
        // Bronze-Gold
        let ls = studio_lighting(n, v, 44.0, 0.62);
        let r = reflect(-v, n);
        let env = 0.5 + 0.5 * clamp(r.z * 0.75 + r.y * 0.25, -1.0, 1.0);
        let bronze = mix(vec3<f32>(0.42, 0.26, 0.10), vec3<f32>(0.90, 0.68, 0.28), env);
        srgb = bronze * (0.52 + 0.56 * ls.x) + vec3<f32>(1.0, 0.86, 0.48) * ls.y + vec3<f32>(0.95, 0.76, 0.32) * fresnel * 0.18;
    } else if kind == 4 {
        // Rainbow Metal Light (Iridescent SilverMetal)
        let ls = studio_lighting(n, v, 58.0, 0.58);
        let irid = rainbow_spectral(ndotv * 1.15 + nv.x * 0.18 + nv.y * 0.12);
        let silver = vec3<f32>(0.76, 0.78, 0.82) * ls.x;
        srgb = mix(silver, irid * (0.65 + 0.45 * ls.x), 0.36 + 0.52 * fresnel) + vec3<f32>(ls.y);
    } else if kind == 5 {
        // Rainbow Metal Dark (Iridescent DarkSilverMetal)
        let ls = studio_lighting(n, v, 64.0, 0.55);
        let irid = rainbow_spectral(ndotv * 1.25 + nv.y * 0.22 - nv.x * 0.14);
        let dark_metal = vec3<f32>(0.15, 0.17, 0.20) * (0.45 + 0.65 * ls.x);
        srgb = mix(dark_metal, irid * 0.88, 0.34 + 0.62 * fresnel) + vec3<f32>(ls.y);
    } else if kind == 6 {
        // Green plastic
        let ls = studio_lighting(n, v, 68.0, 0.52);
        srgb = vec3<f32>(0.09, 0.62, 0.28) * ls.x + vec3<f32>(0.96, 1.0, 0.96) * ls.y + fresnel * 0.14;
    } else if kind == 7 {
        // Dark Rubber
        let ls = studio_lighting(n, v, 10.0, 0.05);
        srgb = vec3<f32>(0.11, 0.115, 0.125) * ls.x + vec3<f32>(0.24, 0.25, 0.26) * (ls.y + fresnel * 0.06);
    } else if kind == 8 {
        // Rainbow Glass (chromatic dispersion at grazing angles + clearcoat glint)
        let ls = studio_lighting(n, v, 96.0, 0.95);
        let phase = ndotv * 1.55 + nv.x * 0.28 - nv.y * 0.24;
        let disp = vec3<f32>(
            0.5 + 0.5 * cos(phase * 6.28318),
            0.5 + 0.5 * cos(phase * 6.28318 - 2.094),
            0.5 + 0.5 * cos(phase * 6.28318 - 4.188),
        );
        let glass_tint = mix(vec3<f32>(0.76, 0.90, 0.98), disp, 0.48 + 0.45 * fresnel);
        srgb = glass_tint * (0.42 + 0.40 * ls.x) + vec3<f32>(ls.y) + disp * fresnel * 0.45;
        alpha = clamp(0.24 + 0.56 * fresnel + ls.y * 0.45, 0.20, 0.92);
    } else if kind == 9 {
        // Zebra Stripes / Surface Analyser
        let r_dir = normalize(reflect(-v, n));
        let proj = dot(r_dir, mat.cam_right_sel.xyz) * 0.35 + dot(r_dir, mat.cam_up_pad.xyz) * 0.92;
        let stripe_wave = sin(proj * 34.0);
        let zebra = smoothstep(-0.12, 0.12, stripe_wave);
        let ls = studio_lighting(n, v, 20.0, 0.10);
        srgb = mix(vec3<f32>(0.06, 0.06, 0.07), vec3<f32>(0.95, 0.96, 0.98), zebra) * (0.68 + 0.32 * ls.x);
    } else if kind == 10 {
        // Blender Check Normal Matcap
        let v_right = max(dot(n, mat.cam_right_sel.xyz), -1.0);
        let v_up = max(dot(n, mat.cam_up_pad.xyz), -1.0);
        let v_front = max(dot(n, -mat.cam_fwd_kind.xyz), 0.0);
        srgb = vec3<f32>(
            0.5 + 0.5 * v_right,
            0.5 + 0.5 * v_up,
            0.5 + 0.5 * v_front,
        );
    } else if kind == 11 {
        // Gaussian Curvature K (UV.x stores normalized signed K in [-1, 1])
        let k_norm = clamp(in.uv.x, -1.0, 1.0);
        let ls = studio_lighting(n, v, 24.0, 0.14);
        srgb = heatmap_jet(k_norm) * (0.62 + 0.42 * ls.x) + vec3<f32>(ls.y * 0.5);
    } else {
        // Mean Curvature H (UV.y stores normalized signed H in [-1, 1])
        let h_norm = clamp(in.uv.y, -1.0, 1.0);
        let u = clamp(h_norm * 0.5 + 0.5, 0.0, 1.0);
        let mean_col = mix(
            vec3<f32>(0.08, 0.58, 0.96),
            mix(vec3<f32>(0.24, 0.82, 0.48), vec3<f32>(0.96, 0.22, 0.52), clamp((u - 0.5) * 2.0, 0.0, 1.0)),
            clamp(u * 2.0, 0.0, 1.0),
        );
        let ls = studio_lighting(n, v, 24.0, 0.14);
        srgb = mean_col * (0.62 + 0.42 * ls.x) + vec3<f32>(ls.y * 0.5);
    }

    return vec4<f32>(srgb_to_linear_rgb(srgb), alpha);
}
