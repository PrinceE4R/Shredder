use std::f32::consts::{FRAC_PI_2, PI};

use bevy::{
    camera::{ScalingMode, visibility::NoFrustumCulling},
    input::mouse::{MouseMotion, MouseWheel},
    pbr::{MaterialPipeline, MaterialPipelineKey},
    prelude::*,
    render::render_resource::{
        AsBindGroup, RenderPipelineDescriptor, ShaderType, SpecializedMeshPipelineError,
    },
    shader::ShaderRef,
    window::RequestRedraw,
};
use bevy_egui::{EguiContexts, EguiStartupSet};

use crate::ui::ShredderThemeState;

const THIN_GRID_WGSL: &str = include_str!("../assets/shaders/thin_grid.wgsl");
const THIN_GRID_SHADER_HANDLE: Handle<Shader> =
    bevy::asset::uuid_handle!("9f2e1d5c-3b4a-4e8f-9a1b-7c8d9e0f1a2b");

pub const MIN_ZOOM_DISTANCE: f32 = 1e-4;
pub const MAX_ZOOM_DISTANCE: f32 = 1e6;

pub struct ShredderViewportPlugin;

impl Plugin for ShredderViewportPlugin {
    fn build(&self, app: &mut App) {
        let _ = app.world_mut().resource_mut::<Assets<Shader>>().insert(
            &THIN_GRID_SHADER_HANDLE,
            Shader::from_wgsl(THIN_GRID_WGSL, "shredder/thin_grid.wgsl"),
        );

        app.add_plugins(MaterialPlugin::<ThinGridMaterial>::default())
            .init_resource::<ViewportCameraState>()
            .init_resource::<ViewportInputGate>()
            .add_systems(
                PreStartup,
                setup_viewport_scene.before(EguiStartupSet::InitContexts),
            )
            .add_systems(
                Update,
                (
                    handle_viewport_navigation,
                    animate_viewport_camera,
                    sync_infinite_grid_and_theme,
                    draw_z_axis_gizmo,
                )
                    .chain(),
            );
    }
}

#[derive(Clone, Copy, Debug, ShaderType)]
pub struct GridUniform {
    /// `(focus_x, focus_y, fade_radius, view_scale)`
    pub grid_params: Vec4,
    /// `(light_mode, minor_alpha, major_alpha, axis_alpha)`
    pub color_params: Vec4,
}

impl Default for GridUniform {
    fn default() -> Self {
        Self {
            grid_params: Vec4::new(0.0, 0.0, 33.6, 5.8),
            color_params: Vec4::new(0.0, 0.048, 0.11, 0.65),
        }
    }
}

#[derive(Asset, TypePath, AsBindGroup, Debug, Clone, Default)]
pub struct ThinGridMaterial {
    #[uniform(0)]
    pub uniform: GridUniform,
}

#[derive(Component)]
struct InfiniteGridPlane;

impl Material for ThinGridMaterial {
    fn fragment_shader() -> ShaderRef {
        ShaderRef::Handle(THIN_GRID_SHADER_HANDLE)
    }

    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Blend
    }

    fn specialize(
        _pipeline: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &bevy::mesh::MeshVertexBufferLayoutRef,
        _key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        descriptor.primitive.cull_mode = None;
        Ok(())
    }
}

/// Canonical CAD views in Blender Z-up convention (`+X` right, `+Y` depth, `+Z` up).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewPreset {
    Front,
    Back,
    Right,
    Left,
    Top,
    Bottom,
}

impl ViewPreset {
    pub fn orientation(self) -> Quat {
        let front = Quat::from_rotation_x(FRAC_PI_2);
        match self {
            Self::Front => front,
            Self::Back => (Quat::from_rotation_z(PI) * front).normalize(),
            Self::Right => (Quat::from_rotation_z(FRAC_PI_2) * front).normalize(),
            Self::Left => (Quat::from_rotation_z(-FRAC_PI_2) * front).normalize(),
            Self::Top => Quat::IDENTITY,
            Self::Bottom => Quat::from_rotation_x(PI),
        }
    }

    pub fn opposite(self) -> Self {
        match self {
            Self::Front => Self::Back,
            Self::Back => Self::Front,
            Self::Right => Self::Left,
            Self::Left => Self::Right,
            Self::Top => Self::Bottom,
            Self::Bottom => Self::Top,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Front => "FRONT",
            Self::Back => "BACK",
            Self::Right => "RIGHT",
            Self::Left => "LEFT",
            Self::Top => "TOP",
            Self::Bottom => "BOTTOM",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Front => "FRONT",
            Self::Back => "BACK",
            Self::Right => "RIGHT",
            Self::Left => "LEFT",
            Self::Top => "TOP",
            Self::Bottom => "BOT",
        }
    }
}

/// Tracks whether the pointer is over an opaque/frosted UI bar or View Cube so navigation
/// never fights UI interactions.
#[derive(Resource, Default)]
pub struct ViewportInputGate {
    pub pointer_over_ui: bool,
    pub is_dragging_view_cube: bool,
}

/// Z-up Blender-style camera rig driving the 3D viewport camera smoothly.
#[derive(Resource)]
pub struct ViewportCameraState {
    pub pivot: Vec3,
    pub target_pivot: Vec3,
    pub distance: f32,
    pub target_distance: f32,
    pub orientation: Quat,
    pub target_orientation: Quat,
    pub orthographic: bool,
}

impl Default for ViewportCameraState {
    fn default() -> Self {
        let initial = (Quat::from_rotation_z(0.68) * Quat::from_rotation_x(1.06)).normalize();
        Self {
            pivot: Vec3::ZERO,
            target_pivot: Vec3::ZERO,
            distance: 5.8,
            target_distance: 5.8,
            orientation: initial,
            target_orientation: initial,
            orthographic: true,
        }
    }
}

impl ViewportCameraState {
    pub fn snap_to(&mut self, preset: ViewPreset) {
        self.target_orientation = preset.orientation();
    }

    /// Rotates the current camera view clockwise or anticlockwise by 90 degrees around the view axis.
    pub fn rotate_roll_90(&mut self, clockwise: bool) {
        let angle = if clockwise { FRAC_PI_2 } else { -FRAC_PI_2 };
        self.target_orientation =
            (self.target_orientation * Quat::from_rotation_z(angle)).normalize();
    }

    /// Flips directly to the opposite side (`Front<->Back`, `Left<->Right`, `Top<->Bottom`).
    pub fn flip_opposite(&mut self) {
        self.target_orientation = (self.target_orientation * Quat::from_rotation_y(PI)).normalize();
    }

    pub fn orbit_delta(&mut self, delta: Vec2) {
        let sens = 0.0065;
        let up_z = (self.target_orientation * Vec3::Y).z;
        let yaw_sign = if up_z >= -0.001 { 1.0 } else { -1.0 };

        let yaw = Quat::from_axis_angle(Vec3::Z, -delta.x * sens * yaw_sign);
        let pitch = Quat::from_axis_angle(Vec3::X, -delta.y * sens);
        self.target_orientation = (yaw * self.target_orientation * pitch).normalize();
        self.orientation = self.target_orientation;
    }

    pub fn pan_delta(&mut self, delta: Vec2) {
        let pan_sens = self.distance * 0.00135;
        let right = self.orientation * Vec3::X;
        let up = self.orientation * Vec3::Y;
        let shift = (-right * delta.x + up * delta.y) * pan_sens;
        self.target_pivot += shift;
        self.pivot = self.target_pivot;
    }

    pub fn zoom_delta(&mut self, lines: f32) {
        let factor = 0.89_f32.powf(lines.clamp(-24.0, 24.0));
        self.target_distance = (self.target_distance * factor).clamp(MIN_ZOOM_DISTANCE, MAX_ZOOM_DISTANCE);
    }

    pub fn frame_cube(&mut self) {
        self.target_pivot = Vec3::ZERO;
        self.target_distance = 5.8;
    }

    pub fn nearest_preset(&self) -> Option<ViewPreset> {
        let presets = [
            ViewPreset::Front,
            ViewPreset::Back,
            ViewPreset::Right,
            ViewPreset::Left,
            ViewPreset::Top,
            ViewPreset::Bottom,
        ];
        let view_fwd = self.orientation * Vec3::NEG_Z;
        presets.into_iter().find(|p| {
            let pf = p.orientation() * Vec3::NEG_Z;
            view_fwd.dot(pf) > 0.985
        })
    }
}

#[derive(Component)]
pub struct MainViewportCamera;

fn setup_viewport_scene(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut std_materials: ResMut<Assets<StandardMaterial>>,
    mut grid_materials: ResMut<Assets<ThinGridMaterial>>,
    mut gizmo_store: ResMut<GizmoConfigStore>,
) {

    // Subtle thin Z-axis line configuration
    let (config, _) = gizmo_store.config_mut::<DefaultGizmoConfigGroup>();
    config.line.width = 1.25;

    // Soft studio ambient light
    commands.insert_resource(GlobalAmbientLight {
        color: Color::WHITE,
        brightness: 260.0,
        affects_lightmapped_meshes: false,
    });

    // Key light (upper front-right in Z-up)
    commands.spawn((
        DirectionalLight {
            color: Color::srgb(0.98, 0.98, 1.0),
            illuminance: 4200.0,
            shadow_maps_enabled: false,
            ..default()
        },
        Transform::from_xyz(6.0, -5.0, 8.0).looking_at(Vec3::ZERO, Vec3::Z),
    ));

    // Cool fill light (back-left)
    commands.spawn((
        DirectionalLight {
            color: Color::srgb(0.76, 0.84, 0.96),
            illuminance: 1650.0,
            shadow_maps_enabled: false,
            ..default()
        },
        Transform::from_xyz(-7.0, 6.0, 4.0).looking_at(Vec3::ZERO, Vec3::Z),
    ));

    // Gentle bottom bounce light so underside stays readable when flipped
    commands.spawn((
        DirectionalLight {
            color: Color::srgb(0.75, 0.77, 0.82),
            illuminance: 950.0,
            shadow_maps_enabled: false,
            ..default()
        },
        Transform::from_xyz(2.0, 3.0, -7.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));

    // Only the cube in the viewport (neutral CAD grey)
    commands.spawn((
        Mesh3d(meshes.add(Cuboid::new(1.8, 1.8, 1.8))),
        MeshMaterial3d(std_materials.add(StandardMaterial {
            base_color: Color::srgb(0.60, 0.61, 0.63),
            perceptual_roughness: 0.72,
            metallic: 0.04,
            reflectance: 0.25,
            ..default()
        })),
        Transform::IDENTITY,
    ));

    // Infinite dynamically-resizing XY ground grid + X/Y axes (Z-up: rotate XZ plane into XY plane)
    commands.spawn((
        InfiniteGridPlane,
        NoFrustumCulling,
        Mesh3d(meshes.add(Plane3d::default().mesh().size(1.0, 1.0))),
        MeshMaterial3d(grid_materials.add(ThinGridMaterial::default())),
        Transform::from_rotation(Quat::from_rotation_x(FRAC_PI_2)).with_scale(Vec3::new(88.0, 1.0, 88.0)),
    ));

    // Main 3D camera (also carries PrimaryEguiContext automatically), defaulting to Orthogonal
    let state = ViewportCameraState::default();
    let cam_pos = state.pivot + (state.orientation * Vec3::Z) * state.distance;
    commands.spawn((
        MainViewportCamera,
        Camera3d::default(),
        Projection::Orthographic(ortho_for_distance(state.distance)),
        Camera {
            clear_color: ClearColorConfig::Custom(Color::BLACK),
            ..default()
        },
        Transform::from_translation(cam_pos).with_rotation(state.orientation),
    ));
}

fn ortho_for_distance(distance: f32) -> OrthographicProjection {
    let span = (distance * 25.0).max(50.0);
    OrthographicProjection {
        scaling_mode: ScalingMode::FixedVertical {
            viewport_height: (distance * 0.85).max(1e-4),
        },
        near: -span,
        far: span,
        ..OrthographicProjection::default_3d()
    }
}

fn perspective_for_distance(distance: f32) -> PerspectiveProjection {
    PerspectiveProjection {
        near: (distance * 0.01).clamp(1e-5, 2.0),
        far: (distance * 150.0).max(200.0),
        ..default()
    }
}

fn handle_viewport_navigation(
    mouse_buttons: Res<ButtonInput<MouseButton>>,
    keys: Res<ButtonInput<KeyCode>>,
    mut motion_msgs: MessageReader<MouseMotion>,
    mut wheel_msgs: MessageReader<MouseWheel>,
    mut cam_state: ResMut<ViewportCameraState>,
    gate: Res<ViewportInputGate>,
    mut contexts: EguiContexts,
) {
    let mut motion = Vec2::ZERO;
    for msg in motion_msgs.read() {
        motion += msg.delta;
    }

    let mut scroll_y = 0.0_f32;
    for msg in wheel_msgs.read() {
        scroll_y += msg.y;
    }

    let egui_wants_kbd = contexts
        .ctx_mut()
        .map(|ctx| ctx.egui_wants_keyboard_input())
        .unwrap_or(false);

    if !egui_wants_kbd {
        let ctrl = keys.pressed(KeyCode::ControlLeft) || keys.pressed(KeyCode::ControlRight);
        if keys.just_pressed(KeyCode::Numpad1) || keys.just_pressed(KeyCode::Digit1) {
            cam_state.snap_to(if ctrl {
                ViewPreset::Back
            } else {
                ViewPreset::Front
            });
        }
        if keys.just_pressed(KeyCode::Numpad3) || keys.just_pressed(KeyCode::Digit3) {
            cam_state.snap_to(if ctrl {
                ViewPreset::Left
            } else {
                ViewPreset::Right
            });
        }
        if keys.just_pressed(KeyCode::Numpad7) || keys.just_pressed(KeyCode::Digit7) {
            cam_state.snap_to(if ctrl {
                ViewPreset::Bottom
            } else {
                ViewPreset::Top
            });
        }
        if keys.just_pressed(KeyCode::Numpad5) || keys.just_pressed(KeyCode::Digit5) {
            cam_state.orthographic = !cam_state.orthographic;
        }
        if keys.just_pressed(KeyCode::Home) || keys.just_pressed(KeyCode::NumpadDecimal) {
            cam_state.frame_cube();
        }
    }

    if gate.pointer_over_ui || gate.is_dragging_view_cube {
        return;
    }

    let shift = keys.pressed(KeyCode::ShiftLeft) || keys.pressed(KeyCode::ShiftRight);
    let ctrl = keys.pressed(KeyCode::ControlLeft) || keys.pressed(KeyCode::ControlRight);
    let alt = keys.pressed(KeyCode::AltLeft) || keys.pressed(KeyCode::AltRight);

    let orbit_drag = mouse_buttons.pressed(MouseButton::Middle)
        || (alt && mouse_buttons.pressed(MouseButton::Left));

    if orbit_drag && motion.length_squared() > 0.0 {
        if shift {
            cam_state.pan_delta(motion);
        } else if ctrl {
            cam_state.zoom_delta(-motion.y * 0.06);
        } else {
            cam_state.orbit_delta(motion);
        }
    }

    if scroll_y.abs() > 0.001 {
        cam_state.zoom_delta(scroll_y);
    }
}

fn animate_viewport_camera(
    time: Res<Time>,
    mut startup_frames: Local<u8>,
    mut cam_state: ResMut<ViewportCameraState>,
    mut cam_query: Query<(&mut Transform, &mut Projection), With<MainViewportCamera>>,
    mut redraw: MessageWriter<RequestRedraw>,
) {
    if *startup_frames < 12 {
        *startup_frames += 1;
        redraw.write(RequestRedraw);
    }

    let dt = time.delta_secs().clamp(1e-4, 0.05);
    let t = 1.0 - (-14.0 * dt).exp();

    cam_state.orientation = cam_state
        .orientation
        .slerp(cam_state.target_orientation, t)
        .normalize();
    cam_state.pivot = cam_state.pivot.lerp(cam_state.target_pivot, t);
    cam_state.distance += (cam_state.target_distance - cam_state.distance) * t;

    let orient_diff = 1.0 - cam_state.orientation.dot(cam_state.target_orientation).abs();
    let pivot_diff = cam_state.pivot.distance_squared(cam_state.target_pivot);
    let dist_diff = (cam_state.distance - cam_state.target_distance).abs()
        / cam_state.distance.max(1e-6);
    let animating = orient_diff > 1e-6
        || pivot_diff > 1e-8 * cam_state.distance.max(1.0)
        || dist_diff > 2e-4;

    if animating {
        redraw.write(RequestRedraw);
    } else {
        cam_state.orientation = cam_state.target_orientation;
        cam_state.pivot = cam_state.target_pivot;
        cam_state.distance = cam_state.target_distance;
    }

    let Ok((mut transform, mut proj)) = cam_query.single_mut() else {
        return;
    };

    let cam_pos = cam_state.pivot + (cam_state.orientation * Vec3::Z) * cam_state.distance;
    transform.translation = cam_pos;
    transform.rotation = cam_state.orientation;

    let want_ortho = cam_state.orthographic;
    if want_ortho {
        *proj = Projection::Orthographic(ortho_for_distance(cam_state.distance));
    } else {
        *proj = Projection::Perspective(perspective_for_distance(cam_state.distance));
    }
}

fn sync_infinite_grid_and_theme(
    cam_state: Res<ViewportCameraState>,
    theme: Res<ShredderThemeState>,
    mut clear_color: ResMut<ClearColor>,
    mut cameras: Query<&mut Camera, With<MainViewportCamera>>,
    mut grid_query: Query<(&mut Transform, &MeshMaterial3d<ThinGridMaterial>), With<InfiniteGridPlane>>,
    mut grid_materials: ResMut<Assets<ThinGridMaterial>>,
) {
    if theme.is_changed() {
        let bg = if theme.light_mode {
            Color::srgb(0xE8 as f32 / 255.0, 0xEC as f32 / 255.0, 0xF0 as f32 / 255.0)
        } else {
            Color::BLACK
        };
        clear_color.0 = bg;
        if let Ok(mut cam) = cameras.single_mut() {
            cam.clear_color = ClearColorConfig::Custom(bg);
        }
    }

    let view_scale = (cam_state.distance + cam_state.pivot.z.abs() * 0.25).max(MIN_ZOOM_DISTANCE);
    let fade_radius = (view_scale * 5.8).max(0.002);
    let plane_size = fade_radius * 2.5;
    let focus_x = cam_state.pivot.x;
    let focus_y = cam_state.pivot.y;
    let next_grid_params = Vec4::new(focus_x, focus_y, fade_radius, view_scale);
    let next_color_params = if theme.light_mode {
        Vec4::new(1.0, 0.075, 0.16, 0.78)
    } else {
        Vec4::new(0.0, 0.048, 0.11, 0.65)
    };

    for (mut tf, mat_handle) in &mut grid_query {
        let next_pos = Vec3::new(focus_x, focus_y, 0.0);
        let next_scale = Vec3::new(plane_size, 1.0, plane_size);
        if tf.translation != next_pos {
            tf.translation = next_pos;
        }
        if tf.scale != next_scale {
            tf.scale = next_scale;
        }
        if let Some(cur) = grid_materials.get(&mat_handle.0)
            && cur.uniform.grid_params == next_grid_params
            && cur.uniform.color_params == next_color_params
        {
            continue;
        }
        if let Some(mut mat) = grid_materials.get_mut(&mat_handle.0) {
            mat.uniform.grid_params = next_grid_params;
            mat.uniform.color_params = next_color_params;
        }
    }
}

fn draw_z_axis_gizmo(
    mut gizmos: Gizmos,
    cam_state: Res<ViewportCameraState>,
    theme: Res<ShredderThemeState>,
) {
    let view_scale = (cam_state.distance + cam_state.pivot.z.abs() * 0.25).max(MIN_ZOOM_DISTANCE);
    let z_half = (view_scale * 4.5).max(0.002);
    let z_center = cam_state.pivot.z;

    let (blue_strong, blue_fade) = if theme.light_mode {
        (
            Color::srgba(0.10, 0.42, 0.85, 0.78),
            Color::srgba(0.10, 0.42, 0.85, 0.0),
        )
    } else {
        (
            Color::srgba(0.14, 0.48, 0.90, 0.65),
            Color::srgba(0.14, 0.48, 0.90, 0.0),
        )
    };
    gizmos.line_gradient(
        Vec3::new(0.0, 0.0, z_center),
        Vec3::new(0.0, 0.0, z_center + z_half),
        blue_strong,
        blue_fade,
    );
    gizmos.line_gradient(
        Vec3::new(0.0, 0.0, z_center),
        Vec3::new(0.0, 0.0, z_center - z_half),
        blue_strong,
        blue_fade,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn view_cube_flip_matches_opposite_presets() {
        for (a, b) in [
            (ViewPreset::Front, ViewPreset::Back),
            (ViewPreset::Right, ViewPreset::Left),
            (ViewPreset::Top, ViewPreset::Bottom),
        ] {
            let mut cam = ViewportCameraState::default();
            cam.snap_to(a);
            cam.flip_opposite();
            let fwd_flipped = cam.target_orientation * Vec3::NEG_Z;
            let fwd_expected = b.orientation() * Vec3::NEG_Z;
            assert!(
                fwd_flipped.dot(fwd_expected) > 0.999,
                "{a:?} flip forward {fwd_flipped:?} != {b:?} forward {fwd_expected:?}"
            );
        }
    }

    #[test]
    fn roll_cw_and_ccw_are_inverses() {
        let mut cam = ViewportCameraState::default();
        let initial = cam.target_orientation;
        cam.rotate_roll_90(true);
        assert!(cam.target_orientation.dot(initial).abs() < 0.95);
        cam.rotate_roll_90(false);
        assert!(cam.target_orientation.dot(initial).abs() > 0.9999);
    }

    #[test]
    fn default_camera_is_orthogonal_with_wide_infinite_zoom() {
        let mut cam = ViewportCameraState::default();
        assert!(cam.orthographic);
        for _ in 0..80 {
            cam.zoom_delta(1.5);
        }
        assert!(cam.target_distance < 0.01);
        assert!(cam.target_distance >= MIN_ZOOM_DISTANCE);

        for _ in 0..160 {
            cam.zoom_delta(-1.5);
        }
        assert!(cam.target_distance > 10_000.0);
        assert!(cam.target_distance <= MAX_ZOOM_DISTANCE);
    }
}
