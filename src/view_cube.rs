use bevy::prelude::*;
use bevy_egui::egui::{
    self, Color32, CornerRadius, CursorIcon, Margin, Pos2, Rect, Sense, Shape, Stroke, TextureId,
    vec2,
};
use egui_phosphor::fill as icons;

use crate::ui::{
    ShredderCard, active_palette, icon_font, lerp_color, metrics, text_font,
};
use crate::viewport::{ViewPreset, ViewportCameraState, ViewportInputGate};

const CUBE_FACES: [(ViewPreset, Vec3, [Vec3; 4]); 6] = [
    (
        ViewPreset::Front,
        Vec3::NEG_Y,
        [
            Vec3::new(-1.0, -1.0, 1.0),
            Vec3::new(1.0, -1.0, 1.0),
            Vec3::new(1.0, -1.0, -1.0),
            Vec3::new(-1.0, -1.0, -1.0),
        ],
    ),
    (
        ViewPreset::Back,
        Vec3::Y,
        [
            Vec3::new(1.0, 1.0, 1.0),
            Vec3::new(-1.0, 1.0, 1.0),
            Vec3::new(-1.0, 1.0, -1.0),
            Vec3::new(1.0, 1.0, -1.0),
        ],
    ),
    (
        ViewPreset::Right,
        Vec3::X,
        [
            Vec3::new(1.0, -1.0, 1.0),
            Vec3::new(1.0, 1.0, 1.0),
            Vec3::new(1.0, 1.0, -1.0),
            Vec3::new(1.0, -1.0, -1.0),
        ],
    ),
    (
        ViewPreset::Left,
        Vec3::NEG_X,
        [
            Vec3::new(-1.0, 1.0, 1.0),
            Vec3::new(-1.0, -1.0, 1.0),
            Vec3::new(-1.0, -1.0, -1.0),
            Vec3::new(-1.0, 1.0, -1.0),
        ],
    ),
    (
        ViewPreset::Top,
        Vec3::Z,
        [
            Vec3::new(-1.0, 1.0, 1.0),
            Vec3::new(1.0, 1.0, 1.0),
            Vec3::new(1.0, -1.0, 1.0),
            Vec3::new(-1.0, -1.0, 1.0),
        ],
    ),
    (
        ViewPreset::Bottom,
        Vec3::NEG_Z,
        [
            Vec3::new(-1.0, -1.0, -1.0),
            Vec3::new(1.0, -1.0, -1.0),
            Vec3::new(1.0, 1.0, -1.0),
            Vec3::new(-1.0, 1.0, -1.0),
        ],
    ),
];

/// Renders the frosted borderless View Cube gizmo + Clockwise/Anticlockwise rotate + Top/Front/Side + Flip controls.
/// Returns the bounding screen rect of the View Cube card for input isolation and layout coordination.
pub fn render_view_cube_panel(
    ctx: &egui::Context,
    anchor_top_right: Pos2,
    panel_width: f32,
    blur_tex: Option<TextureId>,
    cam_state: &mut ViewportCameraState,
    gate: &mut ViewportInputGate,
) -> Rect {
    let pal = active_palette(ctx);
    let mut panel_rect = Rect::NOTHING;

    egui::Area::new("shredder_view_cube_area".into())
        .order(egui::Order::Middle)
        .fixed_pos(Pos2::new(anchor_top_right.x - panel_width, anchor_top_right.y))
        .show(ctx, |ui| {
            let resp = ShredderCard::new("view_cube_card")
                .min_width(panel_width)
                .max_width(panel_width)
                .padding(Margin::symmetric(12, 12))
                .corner_radius(CornerRadius::from(metrics::CARD_RADIUS))
                .frosted(blur_tex, 0.75)
                .show(ui, |ui| {
                    let inner_w = (panel_width - 24.0).max(120.0);
                    let active_preset = cam_state.nearest_preset();

                    // Row 1: Rotate Anticlockwise | Active View / Persp toggle | Rotate Clockwise
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let btn_s = 26.0;

                        if compact_icon_button(
                            ui,
                            "vc_ccw",
                            icons::ARROW_COUNTER_CLOCKWISE,
                            btn_s,
                            false,
                        )
                        .on_hover_text("Rotate 90° Anticlockwise")
                        .clicked()
                        {
                            cam_state.rotate_roll_90(false);
                        }

                        let badge_w = (inner_w - btn_s * 2.0 - 12.0).max(86.0);
                        let mode_txt = if cam_state.orthographic {
                            "Orthogonal"
                        } else {
                            "Perspective"
                        };
                        if compact_pill_button(
                            ui,
                            "vc_proj_toggle",
                            mode_txt,
                            vec2(badge_w, btn_s),
                            cam_state.orthographic,
                        )
                        .on_hover_text("Toggle Perspective / Orthogonal (5)")
                        .clicked()
                        {
                            cam_state.orthographic = !cam_state.orthographic;
                        }

                        if compact_icon_button(ui, "vc_cw", icons::ARROW_CLOCKWISE, btn_s, false)
                            .on_hover_text("Rotate 90° Clockwise")
                            .clicked()
                        {
                            cam_state.rotate_roll_90(true);
                        }
                    });

                    ui.add_space(8.0);

                    // Row 2: Interactive 3D-projected View Cube
                    let cube_box_h = (inner_w * 0.56).clamp(74.0, 102.0);
                    let (cube_rect, cube_resp) = ui.allocate_exact_size(
                        vec2(inner_w, cube_box_h),
                        Sense::click_and_drag(),
                    );

                    draw_interactive_3d_cube(
                        ui,
                        cube_rect,
                        &cube_resp,
                        cam_state,
                        gate,
                        active_preset,
                    );

                    ui.add_space(8.0);

                    // Row 3: Top / Front / Side quick buttons
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 5.0;
                        let pill_w = ((inner_w - 10.0) / 3.0).max(34.0);
                        let pill_h = 24.0;

                        if compact_pill_button(
                            ui,
                            "vc_top",
                            "Top",
                            vec2(pill_w, pill_h),
                            active_preset == Some(ViewPreset::Top),
                        )
                        .clicked()
                        {
                            cam_state.snap_to(ViewPreset::Top);
                        }
                        if compact_pill_button(
                            ui,
                            "vc_front",
                            "Front",
                            vec2(pill_w, pill_h),
                            active_preset == Some(ViewPreset::Front),
                        )
                        .clicked()
                        {
                            cam_state.snap_to(ViewPreset::Front);
                        }
                        if compact_pill_button(
                            ui,
                            "vc_side",
                            "Side",
                            vec2(pill_w, pill_h),
                            active_preset == Some(ViewPreset::Right),
                        )
                        .clicked()
                        {
                            cam_state.snap_to(ViewPreset::Right);
                        }
                    });

                    ui.add_space(6.0);

                    // Row 4: Flip opposite face button (Front<->Back, Left<->Right, Top<->Bottom)
                    let flip_label = match active_preset {
                        Some(p) => format!("Flip -> {}", p.opposite().short_label()),
                        None => "Flip Side".to_owned(),
                    };
                    if compact_icon_pill_button(
                        ui,
                        "vc_flip",
                        icons::SWAP,
                        &flip_label,
                        vec2(inner_w, 26.0),
                    )
                    .on_hover_text("Flip Front/Back, Left/Right, Top/Bottom")
                    .clicked()
                    {
                        cam_state.flip_opposite();
                    }

                    // Small XYZ color axis legend
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        let pad = ((inner_w - 94.0) * 0.5).max(0.0);
                        ui.add_space(pad);
                        ui.spacing_mut().item_spacing.x = 12.0;
                        axis_dot(ui, Color32::from_rgb(0xCC, 0x2E, 0x2E), "X", pal.text_muted);
                        axis_dot(ui, Color32::from_rgb(0x28, 0xB8, 0x62), "Y", pal.text_muted);
                        axis_dot(ui, Color32::from_rgb(0x20, 0x78, 0xD8), "Z", pal.text_muted);
                    });
                });

            panel_rect = resp.response.rect;
        });

    panel_rect
}

fn draw_interactive_3d_cube(
    ui: &mut egui::Ui,
    rect: Rect,
    resp: &egui::Response,
    cam_state: &mut ViewportCameraState,
    gate: &mut ViewportInputGate,
    active_preset: Option<ViewPreset>,
) {
    let pal = active_palette(ui.ctx());
    let inv_rot = cam_state.orientation.inverse();
    let half_extent = rect.height().min(rect.width()) * 0.255;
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

    struct ProjectedFace {
        preset: ViewPreset,
        quad: [Pos2; 4],
        center_2d: Pos2,
        depth_z: f32,
        facing: f32,
    }

    let mut visible: Vec<ProjectedFace> = CUBE_FACES
        .iter()
        .filter_map(|&(preset, normal, corners)| {
            let n_view = inv_rot * normal;
            if n_view.z <= 0.02 {
                return None;
            }
            let quad = [
                project(corners[0]),
                project(corners[1]),
                project(corners[2]),
                project(corners[3]),
            ];
            let avg_z = corners.iter().map(|&c| (inv_rot * c).z).sum::<f32>() * 0.25;
            let c2 = Pos2::new(
                quad.iter().map(|p| p.x).sum::<f32>() * 0.25,
                quad.iter().map(|p| p.y).sum::<f32>() * 0.25,
            );
            Some(ProjectedFace {
                preset,
                quad,
                center_2d: c2,
                depth_z: avg_z,
                facing: n_view.z,
            })
        })
        .collect();

    visible.sort_by(|a, b| a.depth_z.total_cmp(&b.depth_z));

    let pointer_pos = ui.ctx().pointer_hover_pos();
    let mut hovered_face: Option<ViewPreset> = None;
    if resp.hovered()
        && !resp.dragged()
        && let Some(ptr) = pointer_pos
    {
        for face in visible.iter().rev() {
            if point_in_quad(ptr, &face.quad) {
                hovered_face = Some(face.preset);
                break;
            }
        }
    }

    if resp.dragged() {
        gate.is_dragging_view_cube = true;
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        let d = resp.drag_delta();
        if d.length_sq() > 0.0 {
            cam_state.orbit_delta(Vec2::new(d.x, d.y) * 1.4);
        }
    } else {
        gate.is_dragging_view_cube = false;
        if hovered_face.is_some() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        } else if resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::Grab);
        }
    }

    if resp.clicked()
        && let Some(face) = hovered_face
    {
        cam_state.snap_to(face);
    }

    let painter = ui.painter();
    for face in &visible {
        let is_hovered = hovered_face == Some(face.preset);
        let is_active = active_preset == Some(face.preset);

        let shade = (0.35 + 0.65 * face.facing).clamp(0.0, 1.0);
        let base_col = lerp_color(pal.surface_pressed, pal.surface_hover, shade);
        let fill = if is_hovered {
            pal.accent_primary_hover
        } else if is_active {
            pal.accent_primary
        } else {
            base_col
        };

        painter.add(Shape::convex_polygon(
            face.quad.to_vec(),
            fill,
            Stroke::NONE,
        ));

        if face.facing > 0.24 {
            let label_alpha = ((face.facing - 0.24) / 0.35).clamp(0.0, 1.0);
            let label_base = if is_hovered || is_active {
                pal.accent_fg
            } else {
                pal.text_primary
            };
            let fg = Color32::from_rgba_unmultiplied(
                label_base.r(),
                label_base.g(),
                label_base.b(),
                (label_alpha * 255.0).round() as u8,
            );
            let font_sz = (half_extent * 0.36).clamp(8.5, 11.5);
            let galley =
                painter.layout_no_wrap(face.preset.short_label().to_owned(), text_font(font_sz), fg);
            painter.galley(
                Pos2::new(
                    face.center_2d.x - galley.size().x * 0.5,
                    face.center_2d.y - galley.size().y * 0.5,
                ),
                galley,
                fg,
            );
        }
    }
}

fn point_in_quad(p: Pos2, quad: &[Pos2; 4]) -> bool {
    let mut pos = 0;
    let mut neg = 0;
    for i in 0..4 {
        let a = quad[i];
        let b = quad[(i + 1) % 4];
        let cross = (b.x - a.x) * (p.y - a.y) - (b.y - a.y) * (p.x - a.x);
        if cross >= 0.0 {
            pos += 1;
        }
        if cross <= 0.0 {
            neg += 1;
        }
    }
    pos == 4 || neg == 4
}

fn compact_icon_button(
    ui: &mut egui::Ui,
    salt: &str,
    icon: &str,
    size: f32,
    active: bool,
) -> egui::Response {
    let pal = active_palette(ui.ctx());
    let id = ui.make_persistent_id(salt);
    let (rect, resp) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let t = ui
        .ctx()
        .animate_bool_with_time(id, active || resp.hovered(), metrics::ANIM_DURATION);
    let bg = lerp_color(pal.surface, pal.accent_primary, t);
    let fg = lerp_color(pal.text_primary, pal.accent_fg, t);
    ui.painter().rect_filled(rect, metrics::pill_radius(size), bg);
    let g = ui
        .painter()
        .layout_no_wrap(icon.to_owned(), icon_font(size * 0.54), fg);
    ui.painter().galley(
        Pos2::new(
            rect.center().x - g.size().x * 0.5,
            rect.center().y - g.size().y * 0.5,
        ),
        g,
        fg,
    );
    resp
}

fn compact_pill_button(
    ui: &mut egui::Ui,
    salt: &str,
    label: &str,
    size: egui::Vec2,
    active: bool,
) -> egui::Response {
    let pal = active_palette(ui.ctx());
    let id = ui.make_persistent_id(salt);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let t = ui
        .ctx()
        .animate_bool_with_time(id, active || resp.hovered(), metrics::ANIM_DURATION);
    let bg = lerp_color(pal.surface, pal.accent_primary, t);
    let fg = lerp_color(pal.text_primary, pal.accent_fg, t);
    let font_sz = if size.x < 92.0 { 10.2 } else { 11.0 };
    ui.painter()
        .rect_filled(rect, metrics::pill_radius(size.y), bg);
    let g = ui
        .painter()
        .layout_no_wrap(label.to_owned(), text_font(font_sz), fg);
    ui.painter().galley(
        Pos2::new(
            rect.center().x - g.size().x * 0.5,
            rect.center().y - g.size().y * 0.5,
        ),
        g,
        fg,
    );
    resp
}

fn compact_icon_pill_button(
    ui: &mut egui::Ui,
    salt: &str,
    icon: &str,
    label: &str,
    size: egui::Vec2,
) -> egui::Response {
    let pal = active_palette(ui.ctx());
    let id = ui.make_persistent_id(salt);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let t = ui
        .ctx()
        .animate_bool_with_time(id, resp.hovered(), metrics::ANIM_DURATION);
    let bg = lerp_color(pal.surface, pal.accent_primary, t);
    let fg = lerp_color(pal.text_primary, pal.accent_fg, t);
    ui.painter()
        .rect_filled(rect, metrics::pill_radius(size.y), bg);
    let ig = ui
        .painter()
        .layout_no_wrap(icon.to_owned(), icon_font(12.5), fg);
    let tg = ui
        .painter()
        .layout_no_wrap(label.to_owned(), text_font(11.0), fg);
    let ig_w = ig.size().x;
    let total_w = ig_w + 6.0 + tg.size().x;
    let sx = rect.center().x - total_w * 0.5;
    ui.painter().galley(
        Pos2::new(sx, rect.center().y - ig.size().y * 0.5),
        ig,
        fg,
    );
    ui.painter().galley(
        Pos2::new(sx + ig_w + 6.0, rect.center().y - tg.size().y * 0.5),
        tg,
        fg,
    );
    resp
}

fn axis_dot(ui: &mut egui::Ui, color: Color32, name: &str, text_col: Color32) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let (r, _) = ui.allocate_exact_size(vec2(8.0, 14.0), Sense::hover());
        ui.painter().circle_filled(r.center(), 3.5, color);
        ui.label(egui::RichText::new(name).font(text_font(10.5)).color(text_col));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::setup_shredder_ui;

    #[test]
    fn view_cube_renders_cleanly_at_multiple_screen_sizes() {
        let ctx = egui::Context::default();
        setup_shredder_ui(&ctx);
        let mut cam = ViewportCameraState::default();
        let mut gate = ViewportInputGate::default();

        for (w, h) in [(1920.0, 1080.0), (1440.0, 900.0), (800.0, 600.0)] {
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(w, h))),
                ..Default::default()
            };
            let mut out = ctx.run_ui(raw, |ui| {
                let r = render_view_cube_panel(
                    ui.ctx(),
                    Pos2::new(w - 16.0, 68.0),
                    188.0,
                    None,
                    &mut cam,
                    &mut gate,
                );
                assert!(r.is_positive());
                assert!(r.right() <= w);
            });
            out.textures_delta.clear();
        }
    }
}
