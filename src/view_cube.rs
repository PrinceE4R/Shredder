use std::sync::{Arc, OnceLock};

use bevy::prelude::*;
use bevy_egui::egui::{
    self, Color32, CursorIcon, Pos2, Rect, Sense, Shape, Stroke, TextureId,
    epaint::{Mesh, RectShape},
    pos2, vec2,
};
use egui_phosphor::fill as icons;

use crate::ui::{
    active_palette, icon_font, lerp_color, metrics, text_font, theme::vertical_gradient_shape,
};
use crate::viewport::{ViewPreset, ViewportCameraState, ViewportInputGate};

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

/// Renders the frosted borderless circular View Cube card with Clockwise/Anticlockwise rotate,
/// Projection toggle (`Orthographic` / `Perspective`), Top/Front/Side buttons, and Flip control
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

            // 1. Top chord pill: Orthographic / Perspective toggle
            let proj_rect = Rect::from_center_size(
                pos2(c.x, c.y - 73.0 * s),
                vec2(122.0 * s, 26.0 * s),
            );
            let mode_txt = if cam_state.orthographic {
                "Orthographic"
            } else {
                "Perspective"
            };
            if compact_pill_button_at(
                ui,
                proj_rect,
                "vc_proj_toggle",
                mode_txt,
                cam_state.orthographic,
                11.8 * s,
            )
            .on_hover_text("Toggle Perspective / Orthographic (5)")
            .clicked()
            {
                cam_state.orthographic = !cam_state.orthographic;
            }

            // 2. Middle wide chord: [Rotate CCW] [Interactive 3D Chamfered Cube] [Rotate CW]
            let btn_s = (32.0 * s).clamp(26.0, 36.0);
            let ccw_rect =
                Rect::from_center_size(pos2(c.x - 76.0 * s, c.y - 16.0 * s), vec2(btn_s, btn_s));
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
                Rect::from_center_size(pos2(c.x + 76.0 * s, c.y - 16.0 * s), vec2(btn_s, btn_s));
            if compact_icon_button_at(ui, cw_rect, "vc_cw", icons::ARROW_CLOCKWISE, false)
                .on_hover_text("Rotate 90° Clockwise")
                .clicked()
            {
                cam_state.rotate_roll_90(true);
            }

            let cube_rect = Rect::from_center_size(
                pos2(c.x, c.y - 16.0 * s),
                vec2(102.0 * s, 92.0 * s),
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
            );

            // 3. Lower-middle chord: Top / Front / Side quick snap pills
            let pill_w = 53.0 * s;
            let pill_h = 26.0 * s;
            let gap = 6.5 * s;
            let row3_y = c.y + 40.0 * s;

            let top_rect = Rect::from_center_size(pos2(c.x - (pill_w + gap), row3_y), vec2(pill_w, pill_h));
            if compact_pill_button_at(
                ui,
                top_rect,
                "vc_top",
                "Top",
                active_preset == Some(ViewPreset::Top),
                11.6 * s,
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
                11.6 * s,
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
                11.6 * s,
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
                pos2(c.x, c.y + 70.0 * s),
                vec2(114.0 * s, 25.5 * s),
            );
            if compact_icon_pill_button_at(
                ui,
                flip_rect,
                "vc_flip",
                icons::SWAP,
                &flip_label,
                11.5 * s,
            )
            .on_hover_text("Flip Front/Back, Left/Right, Top/Bottom")
            .clicked()
            {
                cam_state.flip_opposite();
            }

            // 5. Bottom chord: compact X Y Z color legend using ShredderPalette accents
            let legend_y = c.y + 93.0 * s;
            let legend_step = 26.0 * s;
            axis_dot_at(
                ui,
                pos2(c.x - legend_step, legend_y),
                pal.accent_red,
                "X",
                pal.text_muted,
                11.0 * s,
            );
            axis_dot_at(
                ui,
                pos2(c.x, legend_y),
                pal.accent_green,
                "Y",
                pal.text_muted,
                11.0 * s,
            );
            axis_dot_at(
                ui,
                pos2(c.x + legend_step, legend_y),
                pal.accent_primary_hover,
                "Z",
                pal.text_muted,
                11.0 * s,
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
) {
    let pal = active_palette(ui.ctx());
    let inv_rot = cam_state.orientation.inverse();
    let half_extent = rect.height().min(rect.width()) * 0.315;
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

    // Milled seam grooves use card_bottom (#101010 in dark / #EEF1F5 in light) to preserve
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
            let font_sz = (half_extent * 0.29).clamp(7.8, 9.6);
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
    let active_t = ui
        .ctx()
        .animate_bool_with_time(id.with("active"), active, metrics::ANIM_DURATION);
    let hover_t = ui
        .ctx()
        .animate_bool_with_time(id.with("hover"), resp.hovered(), metrics::ANIM_DURATION);
    let inactive_bg = lerp_color(pal.surface, pal.surface_hover, hover_t);
    let active_bg = lerp_color(pal.accent_primary, pal.accent_primary_hover, hover_t);
    let bg = lerp_color(inactive_bg, active_bg, active_t);
    let idle_fg = lerp_color(pal.text_muted, pal.text_primary, hover_t);
    let fg = lerp_color(idle_fg, pal.accent_fg, active_t);
    ui.painter()
        .rect_filled(rect, metrics::pill_radius(rect.height()), bg);
    let g = ui.painter().layout_no_wrap(
        label.to_owned(),
        text_font(font_px.clamp(9.0, 12.2)),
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
    let f = font_px.clamp(9.0, 12.2);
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
            let d = (w * 0.172_f32).clamp(196.0, 232.0);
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

    #[test]
    fn view_cube_emits_no_out_of_bounds_shapes_across_rotations() {
        use bevy_egui::egui::epaint::{TessellationOptions, Tessellator};

        let ctx = egui::Context::default();
        setup_shredder_ui(&ctx);
        let mut cam = ViewportCameraState::default();
        let mut gate = ViewportInputGate::default();
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0))),
            ..Default::default()
        };

        let font_tex_size = [1024, 1024];
        for step in 0..180 {
            cam.orbit_delta(Vec2::new(7.3, 4.1 + (step % 13) as f32 * 0.45));
            let mut card_rect = Rect::NOTHING;
            let mut out = ctx.run_ui(raw.clone(), |ui| {
                card_rect = render_view_cube_panel(
                    ui.ctx(),
                    Pos2::new(1420.0, 72.0),
                    232.0,
                    None,
                    &mut cam,
                    &mut gate,
                );
            });

            let mut tess = Tessellator::new(1.0, TessellationOptions::default(), font_tex_size, Vec::new());
            let clipped_primitives = tess.tessellate_shapes(out.shapes);
            for prim in &clipped_primitives {
                if let bevy_egui::egui::epaint::Primitive::Mesh(mesh) = &prim.primitive {
                    for v in &mesh.vertices {
                        assert!(
                            card_rect.expand(4.0).contains(v.pos),
                            "tessellated vertex {:?} escaped view cube circle {card_rect:?} at step {step}",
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
}
