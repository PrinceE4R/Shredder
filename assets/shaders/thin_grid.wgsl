struct GridUniform {
    // xy = vignette focus on active grid plane (XY / XZ / YZ), z = vignette fade radius, w = camera view scale
    grid_params: vec4<f32>,
    // x = 1.0 in light mode / 0.0 in dark mode, y = minor alpha, z = major alpha, w = axis alpha
    color_params: vec4<f32>,
    // xyz = grid line sRGB tint
    grid_rgb: vec4<f32>,
    // x = plane mode (0 = XY ground, 1 = XZ Front/Back, 2 = YZ Left/Right)
    plane_params: vec4<f32>,
};

@group(3) @binding(0) var<uniform> grid: GridUniform;

fn grid_line_factor(p: vec2<f32>, fw: vec2<f32>, step_size: f32) -> f32 {
    let q = p / step_size;
    let q_fw = max(fw / step_size, vec2<f32>(1e-6));
    let uv = abs(fract(q - 0.5) - 0.5) / q_fw;
    let line = 1.0 - clamp(min(uv.x, uv.y), 0.0, 1.0);
    let nyquist = 1.0 - smoothstep(0.28, 0.58, max(q_fw.x, q_fw.y));
    return line * nyquist;
}

@fragment
fn fragment(@location(0) world_position: vec4<f32>) -> @location(0) vec4<f32> {
    let plane_mode = u32(grid.plane_params.x + 0.5);
    var p = world_position.xy;
    if plane_mode == 1u {
        p = world_position.xz;
    } else if plane_mode == 2u {
        p = world_position.yz;
    }
    let focus = grid.grid_params.xy;
    let fade_radius = max(grid.grid_params.z, 0.0002);
    let view_scale = max(grid.grid_params.w, 1e-5);
    let dist = length(p - focus);

    // Preserve the signature radial vignette fadeout at every zoom scale
    let fade = 1.0 - smoothstep(fade_radius * 0.30, fade_radius, dist);
    if fade <= 0.002 {
        discard;
    }

    let fw = max(fwidth(p), vec2<f32>(1e-7));

    // Continuous logarithmic base-10 LOD grid for smooth infinite zooming
    let log_s = log2(max(view_scale * 0.18, 1e-5)) / log2(10.0);
    let level = floor(log_s);
    let frac_l = log_s - level;

    let step0 = pow(10.0, level);
    let step1 = step0 * 10.0;
    let step2 = step0 * 100.0;

    let l0 = grid_line_factor(p, fw, step0);
    let l1 = grid_line_factor(p, fw, step1);
    let l2 = grid_line_factor(p, fw, step2);

    let minor_a = grid.color_params.y;
    let major_a = grid.color_params.z;

    let a0 = l0 * mix(minor_a, 0.0, smoothstep(0.15, 0.95, frac_l));
    let a1 = l1 * mix(major_a, minor_a, frac_l);
    let a2 = l2 * mix(0.0, major_a, smoothstep(0.05, 0.85, frac_l));

    let light_mode = grid.color_params.x;
    var color = grid.grid_rgb.xyz;
    var alpha = max(a0, max(a1, a2)) * fade;

    // Hairline world axes oriented cleanly to the active grid plane:
    // mode 0 (XY): u=X(red), v=Y(green)
    // mode 1 (XZ): u=X(red), v=Z(blue)
    // mode 2 (YZ): u=Y(green), v=Z(blue)
    let u_axis = 1.0 - clamp(abs(p.y) / (fw.y * 1.15), 0.0, 1.0);
    let v_axis = 1.0 - clamp(abs(p.x) / (fw.x * 1.15), 0.0, 1.0);
    let axis_fade = 1.0 - smoothstep(fade_radius * 0.42, fade_radius * 1.15, dist);
    let axis_base_a = grid.color_params.w;

    let col_x = mix(vec3<f32>(0.80, 0.16, 0.18), vec3<f32>(0.76, 0.18, 0.20), light_mode);
    let col_y = mix(vec3<f32>(0.12, 0.68, 0.34), vec3<f32>(0.12, 0.50, 0.27), light_mode);
    let col_z = mix(vec3<f32>(0.14, 0.48, 0.90), vec3<f32>(0.14, 0.44, 0.80), light_mode);

    var u_col = col_x;
    var v_col = col_y;
    if plane_mode == 1u {
        u_col = col_x;
        v_col = col_z;
    } else if plane_mode == 2u {
        u_col = col_y;
        v_col = col_z;
    }

    if u_axis > 0.01 {
        let a = u_axis * axis_base_a * axis_fade;
        if a > alpha {
            color = u_col;
            alpha = a;
        }
    }
    if v_axis > 0.01 {
        let a = v_axis * axis_base_a * axis_fade;
        if a > alpha {
            color = v_col;
            alpha = a;
        }
    }

    if alpha <= 0.002 {
        discard;
    }
    return vec4<f32>(color, alpha);
}
