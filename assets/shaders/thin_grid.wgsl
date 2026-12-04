struct GridUniform {
    // xy = vignette focus on XY floor plane, z = vignette fade radius, w = camera view scale
    grid_params: vec4<f32>,
    // x = 1.0 in light mode / 0.0 in dark mode, y = minor alpha, z = major alpha, w = axis alpha
    color_params: vec4<f32>,
    // xyz = grid line sRGB tint
    grid_rgb: vec4<f32>,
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
    let p = world_position.xy;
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

    // Hairline X (red) and Y (green) world axes on the XY floor plane (Z-up)
    let x_axis = 1.0 - clamp(abs(p.y) / (fw.y * 1.15), 0.0, 1.0);
    let y_axis = 1.0 - clamp(abs(p.x) / (fw.x * 1.15), 0.0, 1.0);
    let axis_fade = 1.0 - smoothstep(fade_radius * 0.42, fade_radius * 1.15, dist);
    let axis_base_a = grid.color_params.w;

    if x_axis > 0.01 {
        let a = x_axis * axis_base_a * axis_fade;
        if a > alpha {
            color = mix(vec3<f32>(0.80, 0.16, 0.18), vec3<f32>(0.76, 0.18, 0.20), light_mode);
            alpha = a;
        }
    }
    if y_axis > 0.01 {
        let a = y_axis * axis_base_a * axis_fade;
        if a > alpha {
            color = mix(vec3<f32>(0.12, 0.68, 0.34), vec3<f32>(0.12, 0.50, 0.27), light_mode);
            alpha = a;
        }
    }

    if alpha <= 0.002 {
        discard;
    }
    return vec4<f32>(color, alpha);
}
