struct BlurParams {
    // xy = UV sample step, z = pass mode (0 = downsample, 1 = separable 9-tap Gaussian),
    // w = 1.0 when Pass 0 needs manual sRGB -> linear decode.
    step_and_mode: vec4<f32>,
};

@group(0) @binding(0) var src_tex: texture_2d<f32>;
@group(0) @binding(1) var src_sampler: sampler;
@group(0) @binding(2) var<uniform> params: BlurParams;

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let cutoff = c < vec3<f32>(0.04045);
    let lower = c / 12.92;
    let higher = pow((c + 0.055) / 1.055, vec3<f32>(2.4));
    return select(higher, lower, cutoff);
}

fn fetch(uv: vec2<f32>) -> vec4<f32> {
    let clamped = clamp(uv, vec2<f32>(0.001), vec2<f32>(0.999));
    var col = textureSampleLevel(src_tex, src_sampler, clamped, 0.0);
    if params.step_and_mode.w > 0.5 {
        col = vec4<f32>(srgb_to_linear(col.rgb), col.a);
    }
    return col;
}

@fragment
fn fs_main(@location(0) uv: vec2<f32>) -> @location(0) vec4<f32> {
    let step = params.step_and_mode.xy;

    if params.step_and_mode.z < 0.5 {
        // 4-tap bilinear box downsample
        let d = step;
        var sum = fetch(uv + vec2<f32>(-d.x, -d.y));
        sum += fetch(uv + vec2<f32>( d.x, -d.y));
        sum += fetch(uv + vec2<f32>(-d.x,  d.y));
        sum += fetch(uv + vec2<f32>( d.x,  d.y));
        return sum * 0.25;
    }

    // 9-tap separable Gaussian via 5 bilinear samples
    let off1 = step * 1.3846154;
    let off2 = step * 3.2307692;

    var col = fetch(uv) * 0.22702703;
    col += (fetch(uv + off1) + fetch(uv - off1)) * 0.31621622;
    col += (fetch(uv + off2) + fetch(uv - off2)) * 0.07027027;
    return col;
}
