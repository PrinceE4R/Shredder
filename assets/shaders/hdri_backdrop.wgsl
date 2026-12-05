struct HdriBackdropUniform {
    // xyz = cam_right, w = aspect ratio (width / height)
    right_aspect: vec4<f32>,
    // xyz = cam_up, w = tan(half_fov)
    up_tan_fov: vec4<f32>,
    // xyz = cam_forward, w = exposure
    fwd_exposure: vec4<f32>,
    // x = physical viewport width, y = physical viewport height, z = azimuth rotation rad, w = max mip
    screen_params: vec4<f32>,
};

@group(3) @binding(0) var<uniform> bd: HdriBackdropUniform;
@group(3) @binding(1) var env_tex: texture_2d<f32>;
@group(3) @binding(2) var env_samp: sampler;

struct FragIn {
    @builtin(position) frag_coord: vec4<f32>,
    @location(0) world_position: vec4<f32>,
    @location(1) world_normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
};

const PI: f32 = 3.14159265;
const TAU: f32 = 6.28318531;

@fragment
fn fragment(in: FragIn) -> @location(0) vec4<f32> {
    let w = max(bd.screen_params.x, 1.0);
    let h = max(bd.screen_params.y, 1.0);
    let ndc_x = (in.frag_coord.x / w) * 2.0 - 1.0;
    let ndc_y = 1.0 - (in.frag_coord.y / h) * 2.0;

    let dir = normalize(
        bd.fwd_exposure.xyz
        + bd.right_aspect.xyz * (ndc_x * bd.right_aspect.w * bd.up_tan_fov.w)
        + bd.up_tan_fov.xyz * (ndc_y * bd.up_tan_fov.w)
    );

    let rot = bd.screen_params.z;
    let phi = atan2(dir.x, dir.y) + rot;
    let u = phi / TAU + 0.5;
    let v = acos(clamp(dir.z, -1.0, 1.0)) / PI;

    let lod = clamp(0.25, 0.0, max(bd.screen_params.w, 1.0));
    let hdr_lin = textureSampleLevel(env_tex, env_samp, vec2<f32>(u, v), lod).rgb;
    let exposure = max(bd.fwd_exposure.w, 0.05);
    let scaled = hdr_lin * exposure;
    // Soft knee compress extreme solar hotspots so sky transitions cleanly into Bevy tonemapping
    let rolled = scaled / (vec3<f32>(1.0) + max(scaled - vec3<f32>(3.0), vec3<f32>(0.0)) * 0.20);
    return vec4<f32>(rolled, 1.0);
}
