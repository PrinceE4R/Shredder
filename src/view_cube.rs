use bevy::prelude::*;
use bevy_egui::egui::{
    self, Color32, CursorIcon, Pos2, Rect, Sense, Shape, Stroke, TextureId, epaint::RectShape,
    pos2, vec2,
};
use egui_phosphor::fill as icons;

use crate::ui::{
    active_palette, icon_font, lerp_color, metrics, text_font, theme::vertical_gradient_shape,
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

/// Renders the frosted borderless circular View Cube card with Clockwise/Anticlockwise rotate,
/// Projection toggle (`Orthogonal` / `Perspective`), Top/Front/Side buttons, and Flip control
/// arranged symmetrically to fit inside the circle.
/// Returns the bounding screen rect of the circular View Cube card.
pub fn render_view_cube_panel(
    ctx: &egui::Context,
    anchor_top_right: Pos2,
    diameter: f32,
    blur_tex: Option<TextureId>,
    cam_state: &mut ViewportCameraState,
    gate: &mut ViewportInputGate,
) -> Rect {
    let pal = active_palette(ctx);
    let diameter = diameter.max(180.0);
    let top_left = Pos2::new(anchor_top_right.x - diameter, anchor_top_right.y);
    let mut panel_rect = Rect::NOTHING;

    egui::Area::new("shredder_view_cube_area".into())
        .order(egui::Order::Middle)
        .fixed_pos(top_left)
        .show(ctx, |ui| {
            let (circle_rect, _) = ui.allocate_exact_size(vec2(diameter, diameter), Sense::hover());
            panel_rect = circle_rect;
            let rounding = metrics::pill_radius(diameter);

            if let Some(tex) = blur_tex {
                let vp = ctx.viewport_rect();
                let vw = vp.width().max(1.0);
                let vh = vp.height().max(1.0);
                let uv = Rect::from_min_max(
                    pos2(
                        ((circle_rect.left() - vp.left()) / vw).clamp(0.0, 1.0),
                        ((circle_rect.top() - vp.top()) / vh).clamp(0.0, 1.0),
                    ),
                    pos2(
                        ((circle_rect.right() - vp.left()) / vw).clamp(0.0, 1.0),
                        ((circle_rect.bottom() - vp.top()) / vh).clamp(0.0, 1.0),
                    ),
                );
                ui.painter().add(Shape::Rect(
                    RectShape::filled(circle_rect, rounding, Color32::WHITE).with_texture(tex, uv),
                ));
            }

            let alpha = (0.75_f32 * 255.0).round() as u8;
            let top_col = Color32::from_rgba_unmultiplied(
                pal.card_top.r(),
                pal.card_top.g(),
                pal.card_top.b(),
                alpha,
            );
            let bot_col = Color32::from_rgba_unmultiplied(
                pal.card_bottom.r(),
                pal.card_bottom.g(),
                pal.card_bottom.b(),
                alpha,
            );
            ui.painter()
                .add(vertical_gradient_shape(ctx, circle_rect, rounding, top_col, bot_col));

            let c = circle_rect.center();
            let s = diameter / 224.0;
            let active_preset = cam_state.nearest_preset();

            // 1. Top chord pill: Orthogonal / Perspective toggle
            let proj_rect = Rect::from_center_size(
                pos2(c.x, c.y - 73.0 * s),
                vec2(106.0 * s, 25.0 * s),
            );
            let mode_txt = if cam_state.orthographic {
                "Orthogonal"
            } else {
                "Perspective"
            };
            if compact_pill_button_at(
                ui,
                proj_rect,
                "vc_proj_toggle",
                mode_txt,
                cam_state.orthographic,
                11.5 * s,
            )
            .on_hover_text("Toggle Perspective / Orthogonal (5)")
            .clicked()
            {
                cam_state.orthographic = !cam_state.orthographic;
            }

            // 2. Middle wide chord: [Rotate CCW] [Interactive 3D Cube] [Rotate CW]
            let btn_s = (30.0 * s).clamp(24.0, 34.0);
            let ccw_rect =
                Rect::from_center_size(pos2(c.x - 74.0 * s, c.y - 17.0 * s), vec2(btn_s, btn_s));
            if compact_icon_button_at(
                ui,
                ccw_rect,
                "vc_ccw",
                icons::ARROW_COUNTER_CLOCKWISE,
                false,
            )
            .on_hover_text("Rotate 90° Anticlockwise")
            .clicked()
            {
                cam_state.rotate_roll_90(false);
            }

            let cw_rect =
                Rect::from_center_size(pos2(c.x + 74.0 * s, c.y - 17.0 * s), vec2(btn_s, btn_s));
            if compact_icon_button_at(ui, cw_rect, "vc_cw", icons::ARROW_CLOCKWISE, false)
                .on_hover_text("Rotate 90° Clockwise")
                .clicked()
            {
                cam_state.rotate_roll_90(true);
            }

            let cube_rect = Rect::from_center_size(
                pos2(c.x, c.y - 17.0 * s),
                vec2(104.0 * s, 94.0 * s),
            );
            let cube_resp = ui.interact(
                cube_rect,
                ui.make_persistent_id("vc_cube_drag"),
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

            // 3. Lower-middle chord: Top / Front / Side quick snap pills
            let pill_w = 50.0 * s;
            let pill_h = 25.0 * s;
            let gap = 6.0 * s;
            let row3_y = c.y + 40.0 * s;

            let top_rect = Rect::from_center_size(pos2(c.x - (pill_w + gap), row3_y), vec2(pill_w, pill_h));
            if compact_pill_button_at(
                ui,
                top_rect,
                "vc_top",
                "Top",
                active_preset == Some(ViewPreset::Top),
                11.5 * s,
            )
            .clicked()
            {
                cam_state.snap_to(ViewPreset::Top);
            }

            let front_rect = Rect::from_center_size(pos2(c.x, row3_y), vec2(pill_w, pill_h));
            if compact_pill_button_at(
                ui,
                front_rect,
                "vc_front",
                "Front",
                active_preset == Some(ViewPreset::Front),
                11.5 * s,
            )
            .clicked()
            {
                cam_state.snap_to(ViewPreset::Front);
            }

            let side_rect = Rect::from_center_size(pos2(c.x + (pill_w + gap), row3_y), vec2(pill_w, pill_h));
            if compact_pill_button_at(
                ui,
                side_rect,
                "vc_side",
                "Side",
                active_preset == Some(ViewPreset::Right),
                11.5 * s,
            )
            .clicked()
            {
                cam_state.snap_to(ViewPreset::Right);
            }

            // 4. Lower chord: Flip opposite face button
            let flip_label = match active_preset {
                Some(p) => format!("Flip -> {}", p.opposite().short_label()),
                None => "Flip Side".to_owned(),
            };
            let flip_rect = Rect::from_center_size(
                pos2(c.x, c.y + 69.0 * s),
                vec2(110.0 * s, 24.5 * s),
            );
            if compact_icon_pill_button_at(
                ui,
                flip_rect,
                "vc_flip",
                icons::SWAP,
                &flip_label,
                11.2 * s,
            )
            .on_hover_text("Flip Front/Back, Left/Right, Top/Bottom")
            .clicked()
            {
                cam_state.flip_opposite();
            }

            // 5. Bottom chord: compact X Y Z color legend
            let legend_y = c.y + 92.0 * s;
            let legend_step = 24.0 * s;
            axis_dot_at(
                ui,
                pos2(c.x - legend_step, legend_y),
                Color32::from_rgb(0xCC, 0x2E, 0x2E),
                "X",
                pal.text_muted,
                10.5 * s,
            );
            axis_dot_at(
                ui,
                pos2(c.x, legend_y),
                Color32::from_rgb(0x28, 0xB8, 0x62),
                "Y",
                pal.text_muted,
                10.5 * s,
            );
            axis_dot_at(
                ui,
                pos2(c.x + legend_step, legend_y),
                Color32::from_rgb(0x20, 0x78, 0xD8),
                "Z",
                pal.text_muted,
                10.5 * s,
            );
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
    let half_extent = rect.height().min(rect.width()) * 0.30;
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

        if face.facing > 0.30 {
            let label_alpha = ((face.facing - 0.30) / 0.32).clamp(0.0, 1.0);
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
            let font_sz = (half_extent * 0.32).clamp(8.5, 11.0);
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

fn compact_icon_button_at(
    ui: &mut egui::Ui,
    rect: Rect,
    salt: &str,
    icon: &str,
    active: bool,
) -> egui::Response {
    let pal = active_palette(ui.ctx());
    let id = ui.make_persistent_id(salt);
    let resp = ui.interact(rect, id, Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let t = ui
        .ctx()
        .animate_bool_with_time(id, active || resp.hovered(), metrics::ANIM_DURATION);
    let bg = lerp_color(pal.surface, pal.accent_primary, t);
    let fg = lerp_color(pal.text_primary, pal.accent_fg, t);
    let size = rect.height();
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

fn compact_pill_button_at(
    ui: &mut egui::Ui,
    rect: Rect,
    salt: &str,
    label: &str,
    active: bool,
    font_px: f32,
) -> egui::Response {
    let pal = active_palette(ui.ctx());
    let id = ui.make_persistent_id(salt);
    let resp = ui.interact(rect, id, Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let t = ui
        .ctx()
        .animate_bool_with_time(id, active || resp.hovered(), metrics::ANIM_DURATION);
    let bg = lerp_color(pal.surface, pal.accent_primary, t);
    let fg = lerp_color(pal.text_primary, pal.accent_fg, t);
    ui.painter()
        .rect_filled(rect, metrics::pill_radius(rect.height()), bg);
    let g = ui.painter().layout_no_wrap(
        label.to_owned(),
        text_font(font_px.clamp(8.5, 11.5)),
        fg,
    );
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

fn compact_icon_pill_button_at(
    ui: &mut egui::Ui,
    rect: Rect,
    salt: &str,
    icon: &str,
    label: &str,
    font_px: f32,
) -> egui::Response {
    let pal = active_palette(ui.ctx());
    let id = ui.make_persistent_id(salt);
    let resp = ui.interact(rect, id, Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let t = ui
        .ctx()
        .animate_bool_with_time(id, resp.hovered(), metrics::ANIM_DURATION);
    let bg = lerp_color(pal.surface, pal.accent_primary, t);
    let fg = lerp_color(pal.text_primary, pal.accent_fg, t);
    ui.painter()
        .rect_filled(rect, metrics::pill_radius(rect.height()), bg);
    let f = font_px.clamp(8.5, 11.5);
    let ig = ui
        .painter()
        .layout_no_wrap(icon.to_owned(), icon_font(f + 1.2), fg);
    let tg = ui
        .painter()
        .layout_no_wrap(label.to_owned(), text_font(f), fg);
    let ig_w = ig.size().x;
    let total_w = ig_w + 5.0 + tg.size().x;
    let sx = rect.center().x - total_w * 0.5;
    ui.painter().galley(
        Pos2::new(sx, rect.center().y - ig.size().y * 0.5),
        ig,
        fg,
    );
    ui.painter().galley(
        Pos2::new(sx + ig_w + 5.0, rect.center().y - tg.size().y * 0.5),
        tg,
        fg,
    );
    resp
}

fn axis_dot_at(
    ui: &mut egui::Ui,
    center: Pos2,
    color: Color32,
    name: &str,
    text_col: Color32,
    font_px: f32,
) {
    let g = ui
        .painter()
        .layout_no_wrap(name.to_owned(), text_font(font_px.clamp(8.0, 11.0)), text_col);
    let r = 3.0_f32;
    let total_w = r * 2.0 + 3.5 + g.size().x;
    let x0 = center.x - total_w * 0.5;
    ui.painter().circle_filled(pos2(x0 + r, center.y), r, color);
    ui.painter().galley(
        pos2(x0 + r * 2.0 + 3.5, center.y - g.size().y * 0.5),
        g,
        text_col,
    );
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
            let d = (w * 0.175_f32).clamp(200.0, 240.0);
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(w, h))),
                ..Default::default()
            };
            let mut out = ctx.run_ui(raw, |ui| {
                let r = render_view_cube_panel(
                    ui.ctx(),
                    Pos2::new(w - 16.0, 68.0),
                    d,
                    None,
                    &mut cam,
                    &mut gate,
                );
                assert!(r.is_positive());
                assert!((r.width() - r.height()).abs() < 0.5);
                assert!(r.right() <= w);
            });
            out.textures_delta.clear();
        }
    }
}
