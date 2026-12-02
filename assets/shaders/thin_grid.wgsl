@fragment
fn fragment(@location(0) world_position: vec4<f32>) -> @location(0) vec4<f32> {
    let p = world_position.xy;
    let dist = length(p);

    // Gentle distance fade so the grid never overwhelms the viewport
    let fade = 1.0 - smoothstep(10.0, 34.0, dist);
    if fade <= 0.002 {
        discard;
    }

    let fw = max(fwidth(p), vec2<f32>(0.0001));

    // Hairline 1m minor grid
    let minor_uv = abs(fract(p - 0.5) - 0.5) / fw;
    let minor_line = 1.0 - clamp(min(minor_uv.x, minor_uv.y), 0.0, 1.0);

    // Subtle 5m major grid
    let major_p = p / 5.0;
    let major_fw = fw / 5.0;
    let major_uv = abs(fract(major_p - 0.5) - 0.5) / major_fw;
    let major_line = 1.0 - clamp(min(major_uv.x, major_uv.y), 0.0, 1.0);

    // X (red) and Y (green) world axes on the XY floor plane (Z-up)
    let x_axis = 1.0 - clamp(abs(p.y) / (fw.y * 1.15), 0.0, 1.0);
    let y_axis = 1.0 - clamp(abs(p.x) / (fw.x * 1.15), 0.0, 1.0);

    var color = vec3<f32>(0.36, 0.36, 0.38);
    var alpha = max(minor_line * 0.045, major_line * 0.10) * fade;

    let axis_fade = 1.0 - smoothstep(14.0, 42.0, dist);
    if x_axis > 0.01 {
        let a = x_axis * 0.65 * axis_fade;
        if a > alpha {
            color = vec3<f32>(0.80, 0.16, 0.18);
            alpha = a;
        }
    }
    if y_axis > 0.01 {
        let a = y_axis * 0.65 * axis_fade;
        if a > alpha {
            color = vec3<f32>(0.12, 0.68, 0.34);
            alpha = a;
        }
    }

    if alpha <= 0.002 {
        discard;
    }
    return vec4<f32>(color, alpha);
}
