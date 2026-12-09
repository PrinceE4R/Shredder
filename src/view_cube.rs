use std::sync::{Arc, OnceLock};

use bevy::prelude::*;
use bevy_egui::egui::{
    self, Align, Color32, CursorIcon, Layout, Pos2, Rect, Sense, Shape, Stroke, epaint::Mesh,
    pos2, vec2,
};
use egui_phosphor::fill as icons;

use crate::hdri::{
    GlobalHdriState, HdriAction, HdriPreviewTextures, paint_hdri_sphere_preview,
    render_hdri_picker_list,
};
use crate::materials::{
    CadMaterialKind, MaterialPreviewTextures, paint_material_sphere_preview,
    render_material_picker_list,
};
use crate::ui::{
    ExpandMode, IsoFaceIcon, ShredderAccent, ShredderButton, ShredderDropdown, active_palette,
    lerp_color, metrics, text_font,
};
use crate::viewport::{ViewPreset, ViewportCameraState, ViewportDisplayState, ViewportInputGate};

pub const WORKSPACE_MODE_SETUP: usize = 0;
pub const WORKSPACE_MODE_OBSERVE: usize = 1;
pub const WORKSPACE_MODE_SKETCH: usize = 2;

pub const WORKSPACE_MODES: [&str; 7] = [
    "Setup Mode",
    "Observe Mode",
    "Sketch Mode",
    "Surface Mode",
    "Organic Mode",
    "Export Mode",
    "Render Mode",
];

pub const WORKSPACE_MODE_ENABLED: [bool; 7] = [
    false, // Setup Mode
    true,  // Observe Mode
    true,  // Sketch Mode
    false, // Surface Mode
    false, // Organic Mode
    false, // Export Mode
    false, // Render Mode
];

pub fn normalize_workspace_mode(raw: usize) -> usize {
    if matches!(raw, WORKSPACE_MODE_OBSERVE | WORKSPACE_MODE_SKETCH) {
        raw
    } else {
        WORKSPACE_MODE_OBSERVE
    }
}

const CHAMFER_M: f32 = 0.72;
const CHAMFER_T: f32 = 0.44;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FacetKind {
    Main(ViewPreset),
    Edge,
    Corner,
}

#[derive(Clone, Debug)]
struct ViewCubeFacet {
    kind: FacetKind,
    normal: Vec3,
    view_dir: Vec3,
    vertices: Vec<Vec3>,
}

fn chamfer_facets() -> &'static [ViewCubeFacet] {
    static FACETS: OnceLock<Vec<ViewCubeFacet>> = OnceLock::new();
    FACETS.get_or_init(build_chamfer_facets).as_slice()
}

fn sort_ccw_around_normal(normal: Vec3, verts: &mut Vec<Vec3>) {
    let center: Vec3 = verts.iter().copied().sum::<Vec3>() / verts.len().max(1) as f32;
    let ref_up = if normal.y.abs() < 0.9 {
        Vec3::Y
    } else {
        Vec3::X
    };
    let tangent = ref_up.cross(normal).normalize();
    let bitangent = normal.cross(tangent).normalize();

    verts.sort_by(|a, b| {
        let da = *a - center;
        let db = *b - center;
        let ang_a = da.dot(bitangent).atan2(da.dot(tangent));
        let ang_b = db.dot(bitangent).atan2(db.dot(tangent));
        ang_a.total_cmp(&ang_b)
    });
}

fn build_chamfer_facets() -> Vec<ViewCubeFacet> {
    let mut facets = Vec::with_capacity(26);
    let m = CHAMFER_M;
    let t = CHAMFER_T;

    // 1. 6 main octagonal faces
    let mains = [
        (ViewPreset::Front, Vec3::NEG_Y),
        (ViewPreset::Back, Vec3::Y),
        (ViewPreset::Right, Vec3::X),
        (ViewPreset::Left, Vec3::NEG_X),
        (ViewPreset::Top, Vec3::Z),
        (ViewPreset::Bottom, Vec3::NEG_Z),
    ];
    for (preset, n) in mains {
        let (u, v) = if n.x.abs() > 0.5 {
            (Vec3::Y, Vec3::Z)
        } else if n.y.abs() > 0.5 {
            (Vec3::X, Vec3::Z)
        } else {
            (Vec3::X, Vec3::Y)
        };
        let mut verts = Vec::with_capacity(8);
        for su in [-1.0_f32, 1.0] {
            for sv in [-1.0_f32, 1.0] {
                verts.push(n + u * (su * m) + v * (sv * t));
                verts.push(n + u * (su * t) + v * (sv * m));
            }
        }
        sort_ccw_around_normal(n, &mut verts);
        facets.push(ViewCubeFacet {
            kind: FacetKind::Main(preset),
            normal: n,
            view_dir: n,
            vertices: verts,
        });
    }

    // 2. 12 45-degree edge bevel rectangles
    let axes = [Vec3::X, Vec3::Y, Vec3::Z];
    for i in 0..3 {
        for j in (i + 1)..3 {
            let k = 3 - i - j;
            let a = axes[i];
            let b = axes[j];
            let c = axes[k];
            for sa in [-1.0_f32, 1.0] {
                for sb in [-1.0_f32, 1.0] {
                    let dir = (a * sa + b * sb).normalize();
                    let mut verts = vec![
                        a * sa + b * (sb * m) + c * t,
                        a * sa + b * (sb * m) - c * t,
                        a * (sa * m) + b * sb - c * t,
                        a * (sa * m) + b * sb + c * t,
                    ];
                    sort_ccw_around_normal(dir, &mut verts);
                    facets.push(ViewCubeFacet {
                        kind: FacetKind::Edge,
                        normal: dir,
                        view_dir: dir,
                        vertices: verts,
                    });
                }
            }
        }
    }

    // 3. 8 45-degree corner bevel regular hexagons
    for sx in [-1.0_f32, 1.0] {
        for sy in [-1.0_f32, 1.0] {
            for sz in [-1.0_f32, 1.0] {
                let dir = Vec3::new(sx, sy, sz).normalize();
                let mut verts = vec![
                    Vec3::new(sx, sy * m, sz * t),
                    Vec3::new(sx, sy * t, sz * m),
                    Vec3::new(sx * m, sy, sz * t),
                    Vec3::new(sx * t, sy, sz * m),
                    Vec3::new(sx * m, sy * t, sz),
                    Vec3::new(sx * t, sy * m, sz),
                ];
                sort_ccw_around_normal(dir, &mut verts);
                facets.push(ViewCubeFacet {
                    kind: FacetKind::Corner,
                    normal: dir,
                    view_dir: dir,
                    vertices: verts,
                });
            }
        }
    }

    facets
}

pub struct HdriToolbarContext<'a> {
    pub state: Option<&'a GlobalHdriState>,
    pub previews: Option<&'a HdriPreviewTextures>,
    pub actions: Option<&'a mut Vec<HdriAction>>,
    pub search: &'a mut String,
}

/// Renders the viewport toolbar strip directly below the top bar:
/// - Left: Workspace mode selector (`Model Mode` dropdown) + Global Material button + HDRI button.
/// - Right: `3D Cube` vertically centered on the far right, with a 5x2 grid immediately to its
///   left:
///   - Top row: `Front`, `Top`, `Side`, `Flip`, `Anticlockwise`
///   - Bottom row: `Vertices`, `Boundary Edges`, `Wireframe Edges`, `Show Surfaces`, `Clockwise`
/// All morph buttons use `ExpandMode::FromCenter` and the top bar's button size/spacing so
/// icons unfold in place without moving neighbors.
/// Returns `[left_controls_rect, right_controls_rect]` for viewport pointer gating.
#[allow(clippy::too_many_arguments)]
pub fn render_viewport_toolbar(
    ctx: &egui::Context,
    top_left: Pos2,
    full_width: f32,
    left_pad: f32,
    right_pad: f32,
    cube_d: f32,
    btn_h: f32,
    btn_spacing: f32,
    workspace_mode: &mut usize,
    global_material: &mut CadMaterialKind,
    mat_previews: Option<&MaterialPreviewTextures>,
    mat_search: &mut String,
    hdri: HdriToolbarContext<'_>,
    cam_state: &mut ViewportCameraState,
    display: &mut ViewportDisplayState,
    gate: &mut ViewportInputGate,
) -> [Rect; 2] {
    let full_width = full_width.max(400.0);
    let actual_cube_d = cube_d.clamp(68.0, 92.0).min((full_width * 0.12).max(68.0));
    let row_gap = (btn_h * 0.42).clamp(12.0, 16.0);
    let two_rows_h = btn_h * 2.0 + row_gap;
    let band_h = actual_cube_d.max(two_rows_h);

    let mode_w = (full_width * 0.14).clamp(128.0, 156.0);
    let mat_btn_d = metrics::DROPDOWN_HEIGHT;
    let mat_gap = 10.0;
    let hdri_btn_d = metrics::DROPDOWN_HEIGHT;
    let hdri_gap = 10.0;
    let center_gap = 20.0;
    let avail_right = (full_width
        - left_pad
        - mode_w
        - mat_gap
        - mat_btn_d
        - hdri_gap
        - hdri_btn_d
        - center_gap
        - right_pad)
        .max(160.0);
    let eff_spacing = ((avail_right - 5.0 * btn_h - actual_cube_d) / 5.0).clamp(8.0, btn_spacing);
    let grid_w = 5.0 * btn_h + 4.0 * eff_spacing;
    let active_preset = cam_state.nearest_preset();

    let bar_rect = Rect::from_min_size(top_left, vec2(full_width, band_h));
    let mut left_controls_rect = Rect::NOTHING;
    let mut min_right_x = bar_rect.right() - right_pad;
    let mut max_right_x = bar_rect.right() - right_pad;
    let pal = active_palette(ctx);
    let mat_popup_id = egui::Id::new("viewport_global_material_popup");
    let hdri_popup_id = egui::Id::new("viewport_hdri_popup");

    let left_cluster_w = mode_w + mat_gap + mat_btn_d + hdri_gap + hdri_btn_d;
    let left_cluster_h = metrics::DROPDOWN_HEIGHT;
    let left_origin = pos2(
        bar_rect.left() + left_pad,
        bar_rect.center().y - left_cluster_h * 0.5,
    );

    let HdriToolbarContext {
        state: hdri_state,
        previews: hdri_previews,
        actions: mut hdri_actions,
        search: hdri_search,
    } = hdri;

    egui::Area::new("shredder_viewport_toolbar_left".into())
        .order(egui::Order::Middle)
        .fixed_pos(left_origin)
        .default_size(vec2(left_cluster_w, left_cluster_h))
        .show(ctx, |ui| {
            ui.allocate_ui_with_layout(
                vec2(left_cluster_w, left_cluster_h),
                Layout::left_to_right(Align::Center),
                |ui| {
                    let mode_resp = ShredderDropdown::new(
                        "viewport_workspace_mode",
                        workspace_mode,
                        &WORKSPACE_MODES,
                    )
                    .option_enabled(&WORKSPACE_MODE_ENABLED)
                    .width(mode_w)
                    .height(metrics::DROPDOWN_HEIGHT)
                    .show(ui);

                    ui.add_space(mat_gap);

                    let mat_is_open = egui::Popup::is_id_open(ui.ctx(), mat_popup_id);
                    let (mat_rect, mat_resp) =
                        ui.allocate_exact_size(vec2(mat_btn_d, mat_btn_d), Sense::click());
                    if mat_resp.hovered() {
                        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                    }
                    let mat_hover_t = ui.ctx().animate_bool_with_time(
                        mat_popup_id.with("hover_ring"),
                        mat_resp.hovered() || mat_is_open,
                        0.16,
                    );
                    let circle_bg = lerp_color(pal.surface, pal.surface_hover, mat_hover_t);
                    ui.painter()
                        .circle_filled(mat_rect.center(), mat_btn_d * 0.5, circle_bg);
                    if mat_hover_t > 0.01 {
                        ui.painter().circle_stroke(
                            mat_rect.center(),
                            mat_btn_d * 0.5 - 1.0,
                            Stroke::new(2.0, pal.accent_primary.gamma_multiply(mat_hover_t)),
                        );
                    }
                    paint_material_sphere_preview(
                        ui,
                        mat_rect.center(),
                        mat_btn_d * 0.38,
                        *global_material,
                        mat_previews,
                    );

                    let mat_resp = mat_resp
                        .on_hover_text(format!("Global Material: {}", global_material.name()));

                    let mat_menu_frame = egui::Frame::NONE
                        .fill(pal.surface)
                        .corner_radius(egui::CornerRadius::from(metrics::MENU_RADIUS))
                        .inner_margin(egui::Margin::same(8))
                        .stroke(Stroke::NONE);

                    let mat_popup_w = 258.0;
                    if let Some(pop_resp) = egui::Popup::menu(&mat_resp)
                        .id(mat_popup_id)
                        .align(egui::RectAlign::BOTTOM_START)
                        .gap(8.0)
                        .width(mat_popup_w)
                        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                        .frame(mat_menu_frame.clone())
                        .show(|ui| {
                            ui.label(
                                egui::RichText::new("GLOBAL MATERIAL")
                                    .font(text_font(11.0))
                                    .color(pal.text_muted),
                            );
                            ui.add_space(4.0);
                            if render_material_picker_list(
                                ui,
                                global_material,
                                mat_previews,
                                mat_search,
                                "global_mat_picker",
                                mat_popup_w - 16.0,
                                332.0,
                            ) {
                                ui.close();
                            }
                        })
                    {
                        if pop_resp.response.hovered() || ui.ctx().is_pointer_over_egui() {
                            gate.pointer_over_ui = true;
                        }
                    }

                    ui.add_space(hdri_gap);

                    // HDRI Environment selector circle right beside Global Material
                    let hdri_is_open = egui::Popup::is_id_open(ui.ctx(), hdri_popup_id);
                    let (hdri_rect, hdri_resp) =
                        ui.allocate_exact_size(vec2(hdri_btn_d, hdri_btn_d), Sense::click());
                    if hdri_resp.hovered() {
                        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                    }
                    let full_env_active = hdri_state
                        .is_some_and(|h| h.full_viewport_env);
                    let hdri_hover_t = ui.ctx().animate_bool_with_time(
                        hdri_popup_id.with("hover_ring"),
                        hdri_resp.hovered() || hdri_is_open,
                        0.16,
                    );
                    let hdri_circle_bg = lerp_color(pal.surface, pal.surface_hover, hdri_hover_t);
                    ui.painter().circle_filled(
                        hdri_rect.center(),
                        hdri_btn_d * 0.5,
                        hdri_circle_bg,
                    );
                    let ring_alpha = if hdri_hover_t > 0.01 {
                        hdri_hover_t
                    } else if full_env_active {
                        0.72
                    } else {
                        0.0
                    };
                    if ring_alpha > 0.01 {
                        ui.painter().circle_stroke(
                            hdri_rect.center(),
                            hdri_btn_d * 0.5 - 1.0,
                            Stroke::new(2.0, pal.accent_primary.gamma_multiply(ring_alpha)),
                        );
                    }
                    let (active_hdri_id, fallback_col, active_name) = match hdri_state {
                        Some(h) => (
                            h.active_id.as_str(),
                            h.active_fallback_color(),
                            h.active_display_name().to_owned(),
                        ),
                        None => (
                            "builtin:brown_photostudio_02_1k.exr",
                            Color32::from_rgb(138, 146, 158),
                            "Studio".to_owned(),
                        ),
                    };
                    paint_hdri_sphere_preview(
                        ui,
                        hdri_rect.center(),
                        hdri_btn_d * 0.38,
                        active_hdri_id,
                        fallback_col,
                        hdri_previews,
                    );

                    let mode_tag = if full_env_active {
                        "Full Viewport"
                    } else {
                        "Only Reflections"
                    };
                    let hdri_resp = hdri_resp.on_hover_text(format!(
                        "HDRI Environment: {active_name} ({mode_tag})"
                    ));

                    let hdri_popup_w = 276.0;
                    if let Some(h_state) = hdri_state
                        && let Some(pop_resp) = egui::Popup::menu(&hdri_resp)
                            .id(hdri_popup_id)
                            .align(egui::RectAlign::BOTTOM_START)
                            .gap(8.0)
                            .width(hdri_popup_w)
                            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                            .frame(mat_menu_frame)
                            .show(|ui| {
                                let mut fallback_vec = Vec::new();
                                let act_vec = hdri_actions.as_deref_mut().unwrap_or(&mut fallback_vec);
                                if !h_state.thumbs_requested {
                                    act_vec.push(HdriAction::EnsureThumbnails);
                                }
                                if render_hdri_picker_list(
                                    ui,
                                    h_state,
                                    act_vec,
                                    hdri_previews,
                                    hdri_search,
                                    hdri_popup_w - 16.0,
                                    270.0,
                                ) {
                                    ui.close();
                                }
                            })
                    {
                        if pop_resp.response.hovered() || ui.ctx().is_pointer_over_egui() {
                            gate.pointer_over_ui = true;
                        }
                    }

                    left_controls_rect = mode_resp.rect.union(mat_rect).union(hdri_rect);
                },
            );
        });

    let right_cluster_w = grid_w + eff_spacing + actual_cube_d;
    let right_origin_x = (bar_rect.right() - right_pad - right_cluster_w)
        .max(left_origin.x + left_cluster_w + center_gap);
    egui::Area::new("shredder_viewport_toolbar_right".into())
        .order(egui::Order::Middle)
        .fixed_pos(pos2(right_origin_x, bar_rect.top()))
        .default_size(vec2(right_cluster_w, band_h))
        .show(ctx, |ui| {
            ui.allocate_ui_with_layout(
                vec2(right_cluster_w, band_h),
                Layout::right_to_left(Align::Center),
                |ui| {
                    ui.spacing_mut().item_spacing.x = eff_spacing;

                    // Far right: Interactive 3D Cube spanning the 2-row band height
                    let (cube_rect, cube_resp) = ui.allocate_exact_size(
                        vec2(actual_cube_d, actual_cube_d),
                        Sense::click_and_drag(),
                    );
                    max_right_x = cube_rect.right();
                    draw_interactive_3d_cube(ui, cube_rect, &cube_resp, cam_state, gate);

                    // Left-of-cube 5x2 grid so Clockwise sits directly below Anticlockwise
                    ui.allocate_ui_with_layout(
                        vec2(grid_w, two_rows_h),
                        Layout::top_down(Align::Max),
                        |ui| {
                                ui.spacing_mut().item_spacing.y = 0.0;

                                // Top row (left -> right): Front | Top | Side | Flip | Anticlockwise
                                ui.allocate_ui_with_layout(
                                    vec2(grid_w, btn_h),
                                    Layout::right_to_left(Align::Center),
                                    |ui| {
                                        ui.spacing_mut().item_spacing.x = eff_spacing;

                                        if ShredderButton::new(
                                            icons::ARROW_COUNTER_CLOCKWISE,
                                            "Anticlockwise",
                                        )
                                        .accent(ShredderAccent::Blue)
                                        .height(btn_h)
                                        .expand_mode(ExpandMode::FromCenter)
                                        .tooltip("Rotate 90° Anticlockwise")
                                        .show(ui)
                                        .clicked()
                                        {
                                            cam_state.rotate_roll_90(false);
                                        }

                                        if ShredderButton::new(icons::SWAP, "Flip")
                                            .accent(ShredderAccent::Blue)
                                            .height(btn_h)
                                            .expand_mode(ExpandMode::FromCenter)
                                            .tooltip("Flip to Opposite View")
                                            .show(ui)
                                            .clicked()
                                        {
                                            cam_state.flip_opposite();
                                        }

                                        if ShredderButton::new(icons::CUBE, "Side")
                                            .iso_face(IsoFaceIcon::Side)
                                            .accent(ShredderAccent::Blue)
                                            .active(active_preset == Some(ViewPreset::Right))
                                            .height(btn_h)
                                            .expand_mode(ExpandMode::FromCenter)
                                            .tooltip("Side View (3)")
                                            .show(ui)
                                            .clicked()
                                        {
                                            cam_state.snap_to(ViewPreset::Right);
                                        }

                                        if ShredderButton::new(icons::CUBE, "Top")
                                            .iso_face(IsoFaceIcon::Top)
                                            .accent(ShredderAccent::Blue)
                                            .active(active_preset == Some(ViewPreset::Top))
                                            .height(btn_h)
                                            .expand_mode(ExpandMode::FromCenter)
                                            .tooltip("Top View (7)")
                                            .show(ui)
                                            .clicked()
                                        {
                                            cam_state.snap_to(ViewPreset::Top);
                                        }

                                        let front_resp = ShredderButton::new(icons::CUBE, "Front")
                                            .iso_face(IsoFaceIcon::Front)
                                            .accent(ShredderAccent::Blue)
                                            .active(active_preset == Some(ViewPreset::Front))
                                            .height(btn_h)
                                            .expand_mode(ExpandMode::FromCenter)
                                            .tooltip("Front View (1)")
                                            .show(ui);
                                        min_right_x = min_right_x.min(front_resp.rect.left());
                                        if front_resp.clicked() {
                                            cam_state.snap_to(ViewPreset::Front);
                                        }
                                    },
                                );

                                ui.add_space(row_gap);

                                // Bottom row (left -> right): Vertices | Boundary | Wireframe | Surfaces | Clockwise
                                ui.allocate_ui_with_layout(
                                    vec2(grid_w, btn_h),
                                    Layout::right_to_left(Align::Center),
                                    |ui| {
                                        ui.spacing_mut().item_spacing.x = eff_spacing;

                                        if ShredderButton::new(
                                            icons::ARROW_CLOCKWISE,
                                            "Clockwise",
                                        )
                                        .accent(ShredderAccent::Blue)
                                        .height(btn_h)
                                        .expand_mode(ExpandMode::FromCenter)
                                        .tooltip("Rotate 90° Clockwise")
                                        .show(ui)
                                        .clicked()
                                        {
                                            cam_state.rotate_roll_90(true);
                                        }

                                        if ShredderButton::new(icons::CIRCLE, "Show Surfaces")
                                            .accent(ShredderAccent::Blue)
                                            .active(display.show_surfaces)
                                            .height(btn_h)
                                            .expand_mode(ExpandMode::FromCenter)
                                            .tooltip("Toggle Surface Shading")
                                            .show(ui)
                                            .clicked()
                                        {
                                            display.show_surfaces = !display.show_surfaces;
                                        }

                                        if ShredderButton::new(
                                            icons::GLOBE_SIMPLE,
                                            "Wireframe Edges",
                                        )
                                        .accent(ShredderAccent::Blue)
                                        .active(display.show_wireframe_edges)
                                        .height(btn_h)
                                        .expand_mode(ExpandMode::FromCenter)
                                        .tooltip("Toggle Wireframe Edges")
                                        .show(ui)
                                        .clicked()
                                        {
                                            display.show_wireframe_edges =
                                                !display.show_wireframe_edges;
                                        }

                                        if ShredderButton::new(
                                            icons::CIRCLE_DASHED,
                                            "Boundary Edges",
                                        )
                                        .accent(ShredderAccent::Blue)
                                        .active(display.show_boundary_edges)
                                        .height(btn_h)
                                        .expand_mode(ExpandMode::FromCenter)
                                        .tooltip("Toggle Boundary Edges")
                                        .show(ui)
                                        .clicked()
                                        {
                                            display.show_boundary_edges =
                                                !display.show_boundary_edges;
                                        }

                                        let vert_resp = ShredderButton::new(
                                            icons::DOTS_NINE,
                                            "Vertices",
                                        )
                                        .accent(ShredderAccent::Blue)
                                        .active(display.show_vertices)
                                        .height(btn_h)
                                        .expand_mode(ExpandMode::FromCenter)
                                        .tooltip("Toggle Vertices")
                                        .show(ui);
                                        min_right_x = min_right_x.min(vert_resp.rect.left());
                                        if vert_resp.clicked() {
                                            display.show_vertices = !display.show_vertices;
                                        }
                                    },
                                );
                    },
                );
            });
        });

    let right_rect =
        Rect::from_min_max(pos2(min_right_x, bar_rect.top()), pos2(max_right_x, bar_rect.bottom()));
    [left_controls_rect, right_rect]
}

fn draw_interactive_3d_cube(
    ui: &mut egui::Ui,
    rect: Rect,
    resp: &egui::Response,
    cam_state: &mut ViewportCameraState,
    gate: &mut ViewportInputGate,
) {
    let pal = active_palette(ui.ctx());
    let inv_rot = cam_state.orientation.inverse();
    let half_extent = rect.height().min(rect.width()) * 0.365;
    let center = rect.center();

    let project = |p: Vec3| -> Pos2 {
        let v = inv_rot * p;
        // Subtle foreshortening for intuitive 3D depth without harsh distortion
        let persp = 1.0 / (1.0 - v.z * 0.14);
        Pos2::new(
            center.x + v.x * half_extent * persp,
            center.y - v.y * half_extent * persp,
        )
    };

    struct ProjectedFacet {
        facet_id: usize,
        kind: FacetKind,
        view_dir: Vec3,
        poly: Vec<Pos2>,
        center_2d: Pos2,
        depth_z: f32,
        facing: f32,
    }

    let mut visible: Vec<ProjectedFacet> = chamfer_facets()
        .iter()
        .enumerate()
        .filter_map(|(facet_id, facet)| {
            let n_view = inv_rot * facet.normal;
            if n_view.z <= 0.04 {
                return None;
            }
            let poly: Vec<Pos2> = facet.vertices.iter().map(|&p| project(p)).collect();
            let avg_z = facet
                .vertices
                .iter()
                .map(|&v| (inv_rot * v).z)
                .sum::<f32>()
                / facet.vertices.len() as f32;
            let c2 = Pos2::new(
                poly.iter().map(|p| p.x).sum::<f32>() / poly.len() as f32,
                poly.iter().map(|p| p.y).sum::<f32>() / poly.len() as f32,
            );
            Some(ProjectedFacet {
                facet_id,
                kind: facet.kind,
                view_dir: facet.view_dir,
                poly,
                center_2d: c2,
                depth_z: avg_z,
                facing: n_view.z,
            })
        })
        .collect();

    visible.sort_by(|a, b| a.depth_z.total_cmp(&b.depth_z));

    let pointer_pos = ui.ctx().pointer_hover_pos();
    let mut hovered_idx: Option<usize> = None;
    if resp.hovered()
        && !resp.dragged()
        && let Some(ptr) = pointer_pos
    {
        for (idx, facet) in visible.iter().enumerate().rev() {
            if point_in_convex_poly(ptr, &facet.poly) {
                hovered_idx = Some(idx);
                break;
            }
        }
    }

    if resp.dragged() {
        if !gate.is_dragging_view_cube {
            gate.is_dragging_view_cube = true;
            cam_state.begin_orbit_stroke();
        }
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        let d = resp.drag_delta();
        if d.length_sq() > 0.0 {
            cam_state.orbit_delta(Vec2::new(d.x, d.y) * 1.35);
        }
    } else {
        gate.is_dragging_view_cube = false;
        if hovered_idx.is_some() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        } else if resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::Grab);
        }
    }

    if resp.clicked()
        && let Some(idx) = hovered_idx
    {
        let facet = &visible[idx];
        match facet.kind {
            FacetKind::Main(preset) => cam_state.snap_to(preset),
            FacetKind::Edge | FacetKind::Corner => cam_state.snap_to_dir(facet.view_dir),
        }
    }

    // Milled seam grooves use card_bottom (#101010 in dark / #BBC1C9 in light) to preserve
    // Shredder's borderless plate separation without harsh black wireframes.
    let seam_stroke = Stroke::new(1.35, pal.card_bottom);
    let base_id = ui.make_persistent_id("vc_cube_facets");

    let painter = ui.painter();
    for (idx, facet) in visible.iter().enumerate() {
        let is_hovered = hovered_idx == Some(idx);
        let is_active = cam_state.is_aligned_to_dir(facet.view_dir);
        let hover_t = ui.ctx().animate_bool_with_time(
            base_id.with(("hover", facet.facet_id)),
            is_hovered,
            metrics::ANIM_DURATION,
        );
        let active_t = ui.ctx().animate_bool_with_time(
            base_id.with(("active", facet.facet_id)),
            is_active,
            metrics::ANIM_DURATION,
        );

        let shade = (0.15 + 0.65 * facet.facing).clamp(0.0, 1.0);
        let base_fill = match facet.kind {
            FacetKind::Main(_) => lerp_color(pal.surface, pal.surface_hover, shade),
            FacetKind::Edge => lerp_color(pal.surface_pressed, pal.surface, shade),
            FacetKind::Corner => lerp_color(pal.card_top, pal.surface_disabled, shade),
        };
        let with_active = lerp_color(base_fill, pal.surface_hover, active_t);
        let fill = lerp_color(with_active, pal.accent_primary, hover_t);

        // Build direct triangle-fan Mesh instead of Shape::convex_polygon so epaint's path
        // feathering never computes 1 / sin(angle) miter spikes on grazing-angle bevel slivers.
        let n_verts = facet.poly.len();
        if n_verts >= 3 {
            let mut mesh = Mesh::default();
            for &pt in &facet.poly {
                mesh.colored_vertex(pt, fill);
            }
            for i in 1..(n_verts as u32 - 1) {
                mesh.add_triangle(0, i, i + 1);
            }
            painter.add(Shape::mesh(Arc::new(mesh)));
        }
        for i in 0..n_verts {
            let a = facet.poly[i];
            let b = facet.poly[(i + 1) % n_verts];
            if a.distance_sq(b) >= 0.25 {
                painter.line_segment([a, b], seam_stroke);
            }
        }

        if let FacetKind::Main(preset) = facet.kind
            && facet.facing > 0.32
        {
            let label_alpha = ((facet.facing - 0.32) / 0.30).clamp(0.0, 1.0);
            let idle_text = lerp_color(pal.text_muted, pal.text_primary, label_alpha.max(active_t));
            let label_base = lerp_color(idle_text, pal.accent_fg, hover_t);
            let fg = Color32::from_rgba_unmultiplied(
                label_base.r(),
                label_base.g(),
                label_base.b(),
                (label_alpha * 255.0).round() as u8,
            );
            let font_sz = (half_extent * 0.29).clamp(7.4, 9.6);
            let galley =
                painter.layout_no_wrap(preset.short_label().to_owned(), text_font(font_sz), fg);
            painter.galley(
                Pos2::new(
                    facet.center_2d.x - galley.size().x * 0.5,
                    facet.center_2d.y - galley.size().y * 0.5,
                ),
                galley,
                fg,
            );
        }
    }
}

fn point_in_convex_poly(p: Pos2, poly: &[Pos2]) -> bool {
    if poly.len() < 3 {
        return false;
    }
    let mut pos = 0;
    let mut neg = 0;
    for i in 0..poly.len() {
        let a = poly[i];
        let b = poly[(i + 1) % poly.len()];
        let cross = (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x);
        if cross >= 0.0 {
            pos += 1;
        }
        if cross <= 0.0 {
            neg += 1;
        }
    }
    pos == poly.len() || neg == poly.len()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::setup_shredder_ui;

    #[test]
    fn viewport_toolbar_renders_cleanly_at_multiple_screen_sizes() {
        let ctx = egui::Context::default();
        setup_shredder_ui(&ctx);
        let mut mode = 0usize;
        let mut mat_kind = CadMaterialKind::Default;
        let mut mat_search = String::new();
        let mut hdri_search = String::new();
        let mut cam = ViewportCameraState::default();
        let mut display = ViewportDisplayState::default();
        let mut gate = ViewportInputGate::default();

        for (w, h) in [(1920.0_f32, 1080.0_f32), (1440.0, 900.0), (800.0, 600.0)] {
            let top_h = (h * 0.064_f32).clamp(46.0, 58.0);
            let margin = (w.min(h) * 0.014_f32).clamp(8.0, 18.0);
            let btn_h = (top_h * 0.62).clamp(30.0, 36.0);
            let btn_spacing = (btn_h * 1.56).max(48.0);
            let cube_d = (h * 0.095_f32).clamp(70.0, 86.0);
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(w, h))),
                ..Default::default()
            };
            let mut out = ctx.run_ui(raw, |ui| {
                let [mode_r, right_r] = render_viewport_toolbar(
                    ui.ctx(),
                    Pos2::new(0.0, 66.0),
                    w,
                    margin + 6.0,
                    margin + 4.0,
                    cube_d,
                    btn_h,
                    btn_spacing,
                    &mut mode,
                    &mut mat_kind,
                    None,
                    &mut mat_search,
                    HdriToolbarContext {
                        state: None,
                        previews: None,
                        actions: None,
                        search: &mut hdri_search,
                    },
                    &mut cam,
                    &mut display,
                    &mut gate,
                );
                assert!(mode_r.is_positive());
                assert!(right_r.is_positive());
                assert!(mode_r.right() < right_r.left());
                assert!(right_r.right() <= w);
            });
            out.textures_delta.clear();
        }
    }

    #[test]
    fn toolbar_hover_does_not_shift_adjacent_controls() {
        let ctx = egui::Context::default();
        setup_shredder_ui(&ctx);
        let mut mode = 0usize;
        let mut mat_kind = CadMaterialKind::Default;
        let mut mat_search = String::new();
        let mut hdri_search = String::new();
        let mut cam = ViewportCameraState::default();
        let mut display = ViewportDisplayState::default();
        let mut gate = ViewportInputGate::default();

        let run_frame = |t: f64,
                         ptr: Option<Pos2>,
                         cam: &mut ViewportCameraState,
                         display: &mut ViewportDisplayState,
                         mode: &mut usize,
                         mat_kind: &mut CadMaterialKind,
                         mat_search: &mut String,
                         hdri_search: &mut String,
                         gate: &mut ViewportInputGate| {
            let mut rects = [Rect::NOTHING; 2];
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0))),
                    time: Some(t),
                    events: ptr
                        .map(|p| vec![egui::Event::PointerMoved(p)])
                        .unwrap_or_default(),
                    ..Default::default()
                },
                |ui| {
                    rects = render_viewport_toolbar(
                        ui.ctx(),
                        Pos2::new(0.0, 66.0),
                        1440.0,
                        18.6,
                        16.6,
                        85.5,
                        35.7,
                        55.7,
                        mode,
                        mat_kind,
                        None,
                        mat_search,
                        HdriToolbarContext {
                            state: None,
                            previews: None,
                            actions: None,
                            search: hdri_search,
                        },
                        cam,
                        display,
                        gate,
                    );
                },
            );
            out.textures_delta.clear();
            rects
        };

        let idle_rects = run_frame(
            0.0,
            None,
            &mut cam,
            &mut display,
            &mut mode,
            &mut mat_kind,
            &mut mat_search,
            &mut hdri_search,
            &mut gate,
        );
        assert!(
            idle_rects[1].width() < 600.0,
            "5x2 two-row layout should stay compact on the right: width={}",
            idle_rects[1].width()
        );
        // Top row "Side" button sits at column 2 from the left of the 4-col grid
        let side_hover_pt = Pos2::new(
            idle_rects[1].left() + 2.0 * (35.7 + 55.7) + 35.7 * 0.5,
            66.0 + 35.7 * 0.5,
        );
        let hover_rects = run_frame(
            0.25,
            Some(side_hover_pt),
            &mut cam,
            &mut display,
            &mut mode,
            &mut mat_kind,
            &mut mat_search,
            &mut hdri_search,
            &mut gate,
        );
        assert!((idle_rects[0].left() - hover_rects[0].left()).abs() < 0.1);
        assert!((idle_rects[1].left() - hover_rects[1].left()).abs() < 0.1);
        assert!((idle_rects[1].right() - hover_rects[1].right()).abs() < 0.5);
    }

    #[test]
    fn view_cube_emits_no_out_of_bounds_shapes_across_rotations() {
        use bevy_egui::egui::epaint::{TessellationOptions, Tessellator};

        let ctx = egui::Context::default();
        setup_shredder_ui(&ctx);
        let mut mode = 0usize;
        let mut mat_kind = CadMaterialKind::Default;
        let mut mat_search = String::new();
        let mut hdri_search = String::new();
        let mut cam = ViewportCameraState::default();
        let mut display = ViewportDisplayState::default();
        let mut gate = ViewportInputGate::default();
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0))),
            ..Default::default()
        };

        let font_tex_size = [1024, 1024];
        for step in 0..180 {
            cam.orbit_delta(Vec2::new(7.3, 4.1 + (step % 13) as f32 * 0.45));
            let mut right_rect = Rect::NOTHING;
            let mut out = ctx.run_ui(raw.clone(), |ui| {
                let [_, r] = render_viewport_toolbar(
                    ui.ctx(),
                    Pos2::new(0.0, 66.0),
                    1440.0,
                    18.6,
                    16.6,
                    85.5,
                    35.7,
                    55.7,
                    &mut mode,
                    &mut mat_kind,
                    None,
                    &mut mat_search,
                    HdriToolbarContext {
                        state: None,
                        previews: None,
                        actions: None,
                        search: &mut hdri_search,
                    },
                    &mut cam,
                    &mut display,
                    &mut gate,
                );
                right_rect = r;
            });

            let mut tess = Tessellator::new(1.0, TessellationOptions::default(), font_tex_size, Vec::new());
            let clipped_primitives = tess.tessellate_shapes(out.shapes);
            for prim in &clipped_primitives {
                if let bevy_egui::egui::epaint::Primitive::Mesh(mesh) = &prim.primitive {
                    for v in &mesh.vertices {
                        assert!(
                            v.pos.y >= right_rect.top() - 4.0 && v.pos.y <= right_rect.bottom() + 4.0,
                            "tessellated vertex {:?} escaped toolbar vertical bounds {right_rect:?} at step {step}",
                            v.pos
                        );
                    }
                }
            }
            out.textures_delta.clear();
        }
    }

    #[test]
    fn chamfer_cube_has_26_planar_facets_and_45_degree_edge_views() {
        let facets = chamfer_facets();
        assert_eq!(facets.len(), 26);

        let mains = facets.iter().filter(|f| matches!(f.kind, FacetKind::Main(_))).count();
        let edges = facets.iter().filter(|f| matches!(f.kind, FacetKind::Edge)).count();
        let corners = facets.iter().filter(|f| matches!(f.kind, FacetKind::Corner)).count();
        assert_eq!((mains, edges, corners), (6, 12, 8));

        for f in facets {
            let expected_verts = match f.kind {
                FacetKind::Main(_) => 8,
                FacetKind::Edge => 4,
                FacetKind::Corner => 6,
            };
            assert_eq!(f.vertices.len(), expected_verts);
            let plane_d = f.vertices[0].dot(f.normal);
            for &v in &f.vertices {
                assert!((v.dot(f.normal) - plane_d).abs() < 1e-4);
            }
            if matches!(f.kind, FacetKind::Edge) {
                let q = crate::viewport::orientation_for_view_dir(f.view_dir);
                let fwd = q * Vec3::NEG_Z;
                assert!(fwd.dot(-f.view_dir.normalize()) > 0.999);
            }
        }
    }

    #[test]
    fn viewport_toolbar_leaves_center_gap_free_for_3d_navigation() {
        let ctx = egui::Context::default();
        setup_shredder_ui(&ctx);
        let mut mode = 0usize;
        let mut mat_kind = CadMaterialKind::Default;
        let mut mat_search = String::new();
        let mut hdri_search = String::new();
        let mut cam = ViewportCameraState::default();
        let mut display = ViewportDisplayState::default();
        let mut gate = ViewportInputGate::default();

        // Warm up frame so egui records area bounds
        let mut left_r = Rect::NOTHING;
        let mut right_r = Rect::NOTHING;
        let mut out0 = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0))),
                ..Default::default()
            },
            |ui| {
                let [l, r] = render_viewport_toolbar(
                    ui.ctx(),
                    Pos2::new(0.0, 66.0),
                    1440.0,
                    18.0,
                    16.0,
                    85.0,
                    35.0,
                    55.0,
                    &mut mode,
                    &mut mat_kind,
                    None,
                    &mut mat_search,
                    HdriToolbarContext {
                        state: None,
                        previews: None,
                        actions: None,
                        search: &mut hdri_search,
                    },
                    &mut cam,
                    &mut display,
                    &mut gate,
                );
                left_r = l;
                right_r = r;
            },
        );
        out0.textures_delta.clear();

        let gap_center = pos2((left_r.right() + right_r.left()) * 0.5, right_r.center().y);
        let mut gap_over_ui = true;
        let mut out1 = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0))),
                events: vec![egui::Event::PointerMoved(gap_center)],
                ..Default::default()
            },
            |ui| {
                let _ = render_viewport_toolbar(
                    ui.ctx(),
                    Pos2::new(0.0, 66.0),
                    1440.0,
                    18.0,
                    16.0,
                    85.0,
                    35.0,
                    55.0,
                    &mut mode,
                    &mut mat_kind,
                    None,
                    &mut mat_search,
                    HdriToolbarContext {
                        state: None,
                        previews: None,
                        actions: None,
                        search: &mut hdri_search,
                    },
                    &mut cam,
                    &mut display,
                    &mut gate,
                );
                gap_over_ui = ui.ctx().is_pointer_over_egui();
            },
        );
        out1.textures_delta.clear();
        assert!(
            !gap_over_ui,
            "open gap at {gap_center:?} between left {left_r:?} and right {right_r:?} should not trigger pointer_over_egui"
        );
    }
}
