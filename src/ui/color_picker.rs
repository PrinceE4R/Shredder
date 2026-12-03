use std::sync::Arc;

use bevy_egui::egui::{
    self, Color32, CornerRadius, CursorIcon, Pos2, Rect, Response, RichText, Sense, Shape, Stroke,
    StrokeKind,
    epaint::{Mesh, RectShape, TessellationOptions, Tessellator},
    pos2, vec2,
};
use egui_phosphor::fill as icons;

use super::button::ShredderButton;
use super::card::ShredderDialog;
use super::feedback::shredder_divider;
use super::selection::ShredderSegmentedControl;
use super::text_field::{ShredderNumberField, ShredderTextField};
use super::theme::{
    ShredderAccent, active_palette, color32_to_hsl, format_hex_rgb, hsl_to_color32, lerp_color,
    lerp_f32, metrics, parse_hex_rgb, text_font,
};

const PRESET_SWATCHES: [Color32; 8] = [
    Color32::from_rgb(0x00, 0x54, 0xA5), // Shredder Blue
    Color32::from_rgb(0x02, 0x84, 0xC7), // Cyan Blue
    Color32::from_rgb(0x4F, 0x46, 0xE5), // Indigo
    Color32::from_rgb(0x7C, 0x3A, 0xED), // Violet
    Color32::from_rgb(0xB0, 0x00, 0x95), // Shredder Magenta
    Color32::from_rgb(0xCC, 0x00, 0x00), // Crimson
    Color32::from_rgb(0xD9, 0x77, 0x06), // Amber Gold
    Color32::from_rgb(0x14, 0xA9, 0x50), // Emerald Green
];

#[derive(Clone, Copy, Debug)]
struct WorkingHsv {
    h: f32,
    s: f32,
    v: f32,
    last_rgb: Color32,
}

/// Reusable borderless global color picker widget following `UI_DESIGN_SPEC.txt`:
/// - 2D Saturation-Value gradient pad (`14px` corners)
/// - Full rainbow Hue pill slider (`24px` height, `BR = 100%`)
/// - Optional Alpha pill slider
/// - Curated quick swatch row
/// - Live preview swatch + `#RRGGBB` hex pill field + `RGB`/`HSL` numeric scrubbers
pub struct ShredderColorPicker<'a> {
    id_source: &'a str,
    color: &'a mut Color32,
    width: f32,
    show_alpha: bool,
    show_presets: bool,
}

impl<'a> ShredderColorPicker<'a> {
    pub fn new(id_source: &'a str, color: &'a mut Color32) -> Self {
        Self {
            id_source,
            color,
            width: 320.0,
            show_alpha: false,
            show_presets: true,
        }
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = width.max(240.0);
        self
    }

    pub fn show_alpha(mut self, show_alpha: bool) -> Self {
        self.show_alpha = show_alpha;
        self
    }

    pub fn show_presets(mut self, show_presets: bool) -> Self {
        self.show_presets = show_presets;
        self
    }

    pub fn show(self, ui: &mut egui::Ui) -> Response {
        let pal = active_palette(ui.ctx());
        let id = ui.make_persistent_id(("shredder_color_picker", self.id_source));
        let hsv_id = id.with("working_hsv");
        let mode_id = id.with("numeric_mode");
        let hex_id = id.with("hex_buf");

        let cur_opaque = Color32::from_rgb(self.color.r(), self.color.g(), self.color.b());
        let mut cur_alpha = self.color.a();

        let mut working = ui
            .ctx()
            .data(|d| d.get_temp::<WorkingHsv>(hsv_id))
            .unwrap_or_else(|| {
                let (h, s, v) = color32_to_hsv(cur_opaque);
                WorkingHsv {
                    h,
                    s,
                    v,
                    last_rgb: cur_opaque,
                }
            });
        if cur_opaque != working.last_rgb {
            let (h, s, v) = color32_to_hsv(cur_opaque);
            working.h = if s > 1e-3 { h } else { working.h };
            working.s = s;
            working.v = v;
            working.last_rgb = cur_opaque;
        }

        let mut changed = false;
        let outer = ui.vertical(|ui| {
            ui.set_width(self.width);
            ui.spacing_mut().item_spacing.y = 12.0;

            // 1. 2D Saturation-Value gradient pad
            let pad_h = 158.0;
            let (pad_rect, pad_resp) =
                ui.allocate_exact_size(vec2(self.width, pad_h), Sense::click_and_drag());
            if pad_resp.hovered() || pad_resp.dragged() {
                ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
            }
            if (pad_resp.dragged() || pad_resp.clicked())
                && let Some(pos) = pad_resp.interact_pointer_pos()
            {
                working.s = ((pos.x - pad_rect.left()) / pad_rect.width().max(1.0)).clamp(0.0, 1.0);
                working.v =
                    (1.0 - (pos.y - pad_rect.top()) / pad_rect.height().max(1.0)).clamp(0.0, 1.0);
                changed = true;
            }
            paint_sv_pad(ui, pad_rect, working.h);
            paint_sv_reticle(ui.painter(), pad_rect, working.s, working.v);

            // 2. Rainbow Hue capsule slider (`24px` pill track)
            let hue_h = metrics::SLIDER_HEIGHT;
            let (hue_rect, hue_resp) =
                ui.allocate_exact_size(vec2(self.width, hue_h), Sense::click_and_drag());
            if hue_resp.hovered() || hue_resp.dragged() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            if (hue_resp.dragged() || hue_resp.clicked())
                && let Some(pos) = hue_resp.interact_pointer_pos()
            {
                let pad_x = hue_h * 0.5;
                let span = (hue_rect.width() - pad_x * 2.0).max(1.0);
                working.h = ((pos.x - (hue_rect.left() + pad_x)) / span).clamp(0.0, 1.0);
                changed = true;
            }
            paint_hue_bar(ui, hue_rect, working.h, &hue_resp);

            // 3. Optional Alpha capsule slider
            if self.show_alpha {
                let (alpha_rect, alpha_resp) =
                    ui.allocate_exact_size(vec2(self.width, hue_h), Sense::click_and_drag());
                if alpha_resp.hovered() || alpha_resp.dragged() {
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                }
                if (alpha_resp.dragged() || alpha_resp.clicked())
                    && let Some(pos) = alpha_resp.interact_pointer_pos()
                {
                    let pad_x = hue_h * 0.5;
                    let span = (alpha_rect.width() - pad_x * 2.0).max(1.0);
                    let a_norm = ((pos.x - (alpha_rect.left() + pad_x)) / span).clamp(0.0, 1.0);
                    cur_alpha = (a_norm * 255.0).round() as u8;
                    changed = true;
                }
                let solid = hsv_to_color32(working.h, working.s, working.v);
                paint_alpha_bar(ui, alpha_rect, solid, cur_alpha as f32 / 255.0, &alpha_resp);
            }

            // 4. Quick preset swatch circles
            if self.show_presets {
                let count = PRESET_SWATCHES.len();
                let swatch_d = 24.0;
                let row_gap = ((self.width - swatch_d * count as f32) / (count.max(2) - 1) as f32)
                    .max(4.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = row_gap;
                    for (idx, swatch) in PRESET_SWATCHES.iter().enumerate() {
                        let (sr, sresp) =
                            ui.allocate_exact_size(vec2(swatch_d, swatch_d), Sense::click());
                        if sresp.hovered() {
                            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                        }
                        let is_selected = hsv_to_color32(working.h, working.s, working.v) == *swatch;
                        let ring_t = ui.ctx().animate_bool_with_time(
                            id.with(("swatch", idx)),
                            is_selected || sresp.hovered(),
                            metrics::ANIM_DURATION,
                        );
                        ui.painter().circle_filled(sr.center(), swatch_d * 0.5, *swatch);
                        if ring_t > 0.02 {
                            let ring_col = lerp_color(
                                Color32::TRANSPARENT,
                                pal.text_primary,
                                ring_t,
                            );
                            ui.painter().circle_stroke(
                                sr.center(),
                                swatch_d * 0.5 - 1.0,
                                Stroke::new(metrics::BORDER_WIDTH, ring_col),
                            );
                        }
                        if sresp.clicked() {
                            let (h, s, v) = color32_to_hsv(*swatch);
                            working.h = h;
                            working.s = s;
                            working.v = v;
                            changed = true;
                        }
                    }
                });
            }

            if changed {
                let rgb = hsv_to_color32(working.h, working.s, working.v);
                working.last_rgb = rgb;
                *self.color = if self.show_alpha {
                    Color32::from_rgba_unmultiplied(rgb.r(), rgb.g(), rgb.b(), cur_alpha)
                } else {
                    rgb
                };
            }

            // 5. Preview swatch pill + Hex input field
            let preview_rgb = hsv_to_color32(working.h, working.s, working.v);
            let mut hex_buf = ui
                .ctx()
                .data(|d| d.get_temp::<String>(hex_id))
                .unwrap_or_else(|| format_hex_rgb(preview_rgb));
            let expected_hex = format_hex_rgb(preview_rgb);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let prev_w = 54.0;
                let (pr, _) =
                    ui.allocate_exact_size(vec2(prev_w, metrics::FIELD_HEIGHT), Sense::hover());
                ui.painter().rect_filled(
                    pr,
                    metrics::pill_radius(metrics::FIELD_HEIGHT),
                    preview_rgb,
                );

                let hex_resp = ShredderTextField::new(&mut hex_buf)
                    .icon(icons::HASH)
                    .placeholder("0054A5")
                    .width((self.width - prev_w - 10.0).max(120.0))
                    .height(metrics::FIELD_HEIGHT)
                    .show(ui);

                if hex_resp.changed() {
                    if let Some(parsed) = parse_hex_rgb(&hex_buf) {
                        let (h, s, v) = color32_to_hsv(parsed);
                        working.h = h;
                        working.s = s;
                        working.v = v;
                        working.last_rgb = parsed;
                        *self.color = if self.show_alpha {
                            Color32::from_rgba_unmultiplied(
                                parsed.r(),
                                parsed.g(),
                                parsed.b(),
                                cur_alpha,
                            )
                        } else {
                            parsed
                        };
                        changed = true;
                    }
                } else if !hex_resp.has_focus() {
                    hex_buf = expected_hex;
                }
                ui.ctx().data_mut(|d| d.insert_temp(hex_id, hex_buf));
            });

            // 6. RGB / HSL mode toggle + exact scrubbable numeric fields
            let mut mode_idx = ui.ctx().data(|d| d.get_temp::<usize>(mode_id).unwrap_or(0));
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Values")
                        .font(text_font(12.5))
                        .color(pal.text_muted),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ShredderSegmentedControl::new(&mut mode_idx, &["RGB", "HSL"])
                        .accent(ShredderAccent::Blue)
                        .height(30.0)
                        .show(ui);
                });
            });
            ui.ctx().data_mut(|d| d.insert_temp(mode_id, mode_idx));

            let field_w = ((self.width - 16.0) / 3.0).max(80.0);
            let cur_rgb = working.last_rgb;
            if mode_idx == 0 {
                let mut r_f = cur_rgb.r() as f32;
                let mut g_f = cur_rgb.g() as f32;
                let mut b_f = cur_rgb.b() as f32;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let r_resp = ShredderNumberField::new(&mut r_f)
                        .prefix("R")
                        .unit("")
                        .range(0.0, 255.0)
                        .speed(0.5)
                        .decimals(0)
                        .width(field_w)
                        .height(32.0)
                        .show(ui);
                    let g_resp = ShredderNumberField::new(&mut g_f)
                        .prefix("G")
                        .unit("")
                        .range(0.0, 255.0)
                        .speed(0.5)
                        .decimals(0)
                        .width(field_w)
                        .height(32.0)
                        .show(ui);
                    let b_resp = ShredderNumberField::new(&mut b_f)
                        .prefix("B")
                        .unit("")
                        .range(0.0, 255.0)
                        .speed(0.5)
                        .decimals(0)
                        .width(field_w)
                        .height(32.0)
                        .show(ui);
                    if r_resp.changed() || g_resp.changed() || b_resp.changed() {
                        let next = Color32::from_rgb(
                            r_f.round().clamp(0.0, 255.0) as u8,
                            g_f.round().clamp(0.0, 255.0) as u8,
                            b_f.round().clamp(0.0, 255.0) as u8,
                        );
                        let (h, s, v) = color32_to_hsv(next);
                        working.h = if s > 1e-3 { h } else { working.h };
                        working.s = s;
                        working.v = v;
                        working.last_rgb = next;
                        *self.color = if self.show_alpha {
                            Color32::from_rgba_unmultiplied(next.r(), next.g(), next.b(), cur_alpha)
                        } else {
                            next
                        };
                        changed = true;
                    }
                });
            } else {
                let (h0, s0, l0) = color32_to_hsl(cur_rgb);
                let mut h_deg = (h0 * 360.0).round();
                let mut s_pct = (s0 * 100.0).round();
                let mut l_pct = (l0 * 100.0).round();
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let h_resp = ShredderNumberField::new(&mut h_deg)
                        .prefix("H")
                        .unit("°")
                        .range(0.0, 360.0)
                        .speed(0.6)
                        .decimals(0)
                        .width(field_w)
                        .height(32.0)
                        .show(ui);
                    let s_resp = ShredderNumberField::new(&mut s_pct)
                        .prefix("S")
                        .unit("%")
                        .range(0.0, 100.0)
                        .speed(0.4)
                        .decimals(0)
                        .width(field_w)
                        .height(32.0)
                        .show(ui);
                    let l_resp = ShredderNumberField::new(&mut l_pct)
                        .prefix("L")
                        .unit("%")
                        .range(0.0, 100.0)
                        .speed(0.4)
                        .decimals(0)
                        .width(field_w)
                        .height(32.0)
                        .show(ui);
                    if h_resp.changed() || s_resp.changed() || l_resp.changed() {
                        let next = hsl_to_color32(h_deg / 360.0, s_pct / 100.0, l_pct / 100.0);
                        let (h, s, v) = color32_to_hsv(next);
                        working.h = if s > 1e-3 { h } else { h_deg / 360.0 };
                        working.s = s;
                        working.v = v;
                        working.last_rgb = next;
                        *self.color = if self.show_alpha {
                            Color32::from_rgba_unmultiplied(next.r(), next.g(), next.b(), cur_alpha)
                        } else {
                            next
                        };
                        changed = true;
                    }
                });
            }
        });

        ui.ctx().data_mut(|d| d.insert_temp(hsv_id, working));
        let mut resp = outer.response;
        if changed {
            resp.mark_changed();
        }
        resp
    }
}

/// Persistent open/revert state for [`show_global_color_picker_dialog`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GlobalColorPickerState {
    pub open: bool,
    pub original_color: Color32,
}

impl Default for GlobalColorPickerState {
    fn default() -> Self {
        Self {
            open: false,
            original_color: super::theme::palette::ACCENT_BLUE,
        }
    }
}

impl GlobalColorPickerState {
    pub fn open_with(&mut self, current: Color32) {
        self.original_color = current;
        self.open = true;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorPickerOutcome {
    None,
    Applied,
    Cancelled,
}

/// Reusable borderless global color picker modal dialog built on [`ShredderDialog`].
/// Supports live preview on `color`, resetting to `default_color`, cancelling back to
/// `state.original_color` (using the primary accent color on Cancel), or confirming Apply.
pub fn show_global_color_picker_dialog(
    ctx: &egui::Context,
    state: &mut GlobalColorPickerState,
    color: &mut Color32,
    default_color: Color32,
    title: &str,
) -> ColorPickerOutcome {
    if !state.open {
        return ColorPickerOutcome::None;
    }

    let pal = active_palette(ctx);
    let mut dialog_open = state.open;
    let mut outcome = ColorPickerOutcome::None;

    ShredderDialog::new("shredder_global_color_picker")
        .width(376.0)
        .title(title)
        .show(ctx, &mut dialog_open, |ui| {
            // Current vs Preview comparison capsule
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let half_w = ((320.0_f32 - 10.0) * 0.5).max(80.0);
                let pill_h = 26.0;
                for (label, col) in [("Current", state.original_color), ("New", *color)] {
                    let (r, _) = ui.allocate_exact_size(vec2(half_w, pill_h), Sense::hover());
                    ui.painter()
                        .rect_filled(r, metrics::pill_radius(pill_h), col);
                    let fg = if col.r() as f32 * 0.299 + col.g() as f32 * 0.587 + col.b() as f32 * 0.114 > 145.0 {
                        Color32::from_rgb(0x0E, 0x0E, 0x0E)
                    } else {
                        Color32::WHITE
                    };
                    let g = ui.painter().layout_no_wrap(label.to_owned(), text_font(11.5), fg);
                    ui.painter().galley(
                        Pos2::new(r.center().x - g.size().x * 0.5, r.center().y - g.size().y * 0.5),
                        g,
                        fg,
                    );
                }
            });

            ui.add_space(10.0);
            ShredderColorPicker::new("global_theme_picker", color)
                .width(320.0)
                .show_alpha(false)
                .show(ui);

            ui.add_space(6.0);
            shredder_divider(ui);
            ui.add_space(6.0);

            // Bottom action strip: Default | Cancel (primary color) | Apply
            let btn_h = 40.0_f32;
            let btn_gap = (btn_h * 1.48).max(48.0);
            let total_w = 320.0_f32;
            let inner_w = btn_h * 3.0 + btn_gap * 2.0;
            let side_pad = ((total_w - inner_w) * 0.5).max(0.0);
            ui.horizontal(|ui| {
                ui.add_space(side_pad);
                ui.spacing_mut().item_spacing.x = btn_gap;

                if ShredderButton::new(icons::ARROW_COUNTER_CLOCKWISE, "Default")
                    .accent(ShredderAccent::Blue)
                    .height(btn_h)
                    .tooltip("Reset to Default Primary Color")
                    .show(ui)
                    .clicked()
                {
                    *color = default_color;
                }

                if ShredderButton::new(icons::X_CIRCLE, "Cancel")
                    .accent(ShredderAccent::Blue)
                    .height(btn_h)
                    .tooltip("Revert Changes")
                    .show(ui)
                    .clicked()
                {
                    outcome = ColorPickerOutcome::Cancelled;
                }

                if ShredderButton::new(icons::CHECK_CIRCLE, "Apply")
                    .accent(ShredderAccent::Green)
                    .height(btn_h)
                    .tooltip("Apply & Save Theme Color")
                    .show(ui)
                    .clicked()
                {
                    outcome = ColorPickerOutcome::Applied;
                }
            });
            let _ = pal;
        });

    if outcome == ColorPickerOutcome::None && !dialog_open {
        // Closed via Escape or backdrop click: cancel cleanly without leaving unconfirmed preview.
        outcome = ColorPickerOutcome::Cancelled;
    }

    match outcome {
        ColorPickerOutcome::Applied => {
            state.open = false;
        }
        ColorPickerOutcome::Cancelled => {
            *color = state.original_color;
            state.open = false;
        }
        ColorPickerOutcome::None => {}
    }

    outcome
}

fn tessellate_colored_rect(
    ui: &egui::Ui,
    rect: Rect,
    rounding: CornerRadius,
    color_at: impl Fn(f32, f32) -> Color32,
) {
    let mut tess = Tessellator::new(
        ui.ctx().pixels_per_point(),
        TessellationOptions::default(),
        [1, 1],
        Vec::new(),
    );
    let mut mesh = Mesh::default();
    tess.tessellate_rect(&RectShape::filled(rect, rounding, Color32::WHITE), &mut mesh);
    let w = rect.width().max(1.0);
    let h = rect.height().max(1.0);
    for v in &mut mesh.vertices {
        let u = ((v.pos.x - rect.left()) / w).clamp(0.0, 1.0);
        let vv = ((v.pos.y - rect.top()) / h).clamp(0.0, 1.0);
        let c = color_at(u, vv);
        let alpha = ((c.a() as f32 / 255.0) * v.color.a() as f32).round() as u8;
        v.color = Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), alpha);
    }
    ui.painter().add(Shape::mesh(Arc::new(mesh)));
}

fn paint_sv_pad(ui: &egui::Ui, rect: Rect, hue: f32) {
    let rounding = CornerRadius::from(metrics::MENU_RADIUS);
    tessellate_colored_rect(ui, rect, rounding, |u, vv| {
        hsv_to_color32(hue, u, 1.0 - vv)
    });
}

fn paint_sv_reticle(painter: &egui::Painter, rect: Rect, sat: f32, val: f32) {
    let pos = pos2(
        rect.left() + sat.clamp(0.0, 1.0) * rect.width(),
        rect.top() + (1.0 - val.clamp(0.0, 1.0)) * rect.height(),
    );
    painter.circle_stroke(pos, 7.5, Stroke::new(2.0, Color32::BLACK));
    painter.circle_stroke(pos, 6.0, Stroke::new(2.0, Color32::WHITE));
}

fn paint_hue_bar(ui: &egui::Ui, rect: Rect, hue: f32, resp: &Response) {
    let h = rect.height();
    let rounding = metrics::pill_radius(h);
    let mut tess = Tessellator::new(
        ui.ctx().pixels_per_point(),
        TessellationOptions::default(),
        [1, 1],
        Vec::new(),
    );
    // Split horizontally into 6 exact rainbow segments across `rect` so vertex interpolation
    // traces all 6 primary/secondary hue peaks (`R -> Y -> G -> C -> B -> M -> R`) seamlessly.
    let seg_w = rect.width() / 6.0;
    let w = rect.width().max(1.0);
    for seg in 0..6 {
        let seg_rect = Rect::from_min_max(
            pos2(rect.left() + seg as f32 * seg_w, rect.top()),
            pos2(rect.left() + (seg + 1) as f32 * seg_w, rect.bottom()),
        );
        let cr = CornerRadius {
            nw: if seg == 0 { rounding.nw } else { 0 },
            sw: if seg == 0 { rounding.sw } else { 0 },
            ne: if seg == 5 { rounding.ne } else { 0 },
            se: if seg == 5 { rounding.se } else { 0 },
        };
        let mut mesh = Mesh::default();
        tess.tessellate_rect(&RectShape::filled(seg_rect, cr, Color32::WHITE), &mut mesh);
        for v in &mut mesh.vertices {
            let u = ((v.pos.x - rect.left()) / w).clamp(0.0, 1.0);
            let c = hsv_to_color32(u, 1.0, 1.0);
            let alpha = ((c.a() as f32 / 255.0) * v.color.a() as f32).round() as u8;
            v.color = Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), alpha);
        }
        ui.painter().add(Shape::mesh(Arc::new(mesh)));
    }

    paint_pill_thumb(
        ui,
        rect,
        hue.clamp(0.0, 1.0),
        hsv_to_color32(hue, 1.0, 1.0),
        resp,
    );
}

fn paint_alpha_bar(
    ui: &egui::Ui,
    rect: Rect,
    solid_rgb: Color32,
    alpha_norm: f32,
    resp: &Response,
) {
    let h = rect.height();
    let rounding = metrics::pill_radius(h);
    let pal = active_palette(ui.ctx());
    ui.painter().rect_filled(rect, rounding, pal.surface_hover);
    tessellate_colored_rect(ui, rect, rounding, |u, _| {
        Color32::from_rgba_unmultiplied(
            solid_rgb.r(),
            solid_rgb.g(),
            solid_rgb.b(),
            (u * 255.0).round() as u8,
        )
    });
    paint_pill_thumb(ui, rect, alpha_norm.clamp(0.0, 1.0), solid_rgb, resp);
}

fn paint_pill_thumb(ui: &egui::Ui, rect: Rect, t_pos: f32, fill: Color32, resp: &Response) {
    let h = rect.height();
    let pad = metrics::SLIDER_PADDING;
    let active_t = ui.ctx().animate_bool_with_time(
        resp.id.with("thumb"),
        resp.hovered() || resp.dragged(),
        metrics::ANIM_DURATION,
    );
    let scale = lerp_f32(1.0, 1.08, active_t);
    let thumb_h = (h - pad * 2.0) * scale;
    let thumb_w = thumb_h * 1.45;
    let center_min = rect.left() + h * 0.5;
    let center_max = rect.right() - h * 0.5;
    let cx = lerp_f32(center_min, center_max.max(center_min), t_pos);
    let thumb_rect = Rect::from_center_size(pos2(cx, rect.center().y), vec2(thumb_w, thumb_h));

    ui.painter()
        .rect_filled(thumb_rect, metrics::pill_radius(thumb_h), fill);
    ui.painter().rect_stroke(
        thumb_rect,
        metrics::pill_radius(thumb_h),
        Stroke::new(metrics::BORDER_WIDTH, Color32::WHITE),
        StrokeKind::Outside,
    );
}

pub fn hsv_to_color32(h: f32, s: f32, v: f32) -> Color32 {
    let h = h.rem_euclid(1.0);
    let s = s.clamp(0.0, 1.0);
    let v = v.clamp(0.0, 1.0);
    let i = (h * 6.0).floor() as i32;
    let f = h * 6.0 - i as f32;
    let p = v * (1.0 - s);
    let q = v * (1.0 - f * s);
    let t = v * (1.0 - (1.0 - f) * s);
    let (r, g, b) = match i.rem_euclid(6) {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    };
    Color32::from_rgb(
        (r * 255.0).round() as u8,
        (g * 255.0).round() as u8,
        (b * 255.0).round() as u8,
    )
}

pub fn color32_to_hsv(c: Color32) -> (f32, f32, f32) {
    let r = c.r() as f32 / 255.0;
    let g = c.g() as f32 / 255.0;
    let b = c.b() as f32 / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let s = if max <= 1e-5 { 0.0 } else { d / max };
    let v = max;
    let h = if d <= 1e-5 {
        0.0
    } else if (max - r).abs() <= 1e-5 {
        ((g - b) / d).rem_euclid(6.0) / 6.0
    } else if (max - g).abs() <= 1e-5 {
        ((b - r) / d + 2.0) / 6.0
    } else {
        ((r - g) / d + 4.0) / 6.0
    };
    (h, s, v)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::setup_shredder_ui;

    #[test]
    fn hsv_round_trip_preserves_colors() {
        for sample in PRESET_SWATCHES {
            let (h, s, v) = color32_to_hsv(sample);
            let round = hsv_to_color32(h, s, v);
            assert!(
                (sample.r() as i16 - round.r() as i16).abs() <= 1
                    && (sample.g() as i16 - round.g() as i16).abs() <= 1
                    && (sample.b() as i16 - round.b() as i16).abs() <= 1,
                "HSV round trip drifted for {sample:?}: got {round:?}"
            );
        }
    }

    #[test]
    fn global_color_picker_dialog_opens_and_cancels_cleanly() {
        let ctx = egui::Context::default();
        setup_shredder_ui(&ctx);

        let orig = Color32::from_rgb(0x00, 0x54, 0xA5);
        let mut live = Color32::from_rgb(0x14, 0xA9, 0x50);
        let mut picker_state = GlobalColorPickerState::default();
        picker_state.open_with(orig);

        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0))),
            events: vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }],
            ..Default::default()
        };

        let mut outcome = ColorPickerOutcome::None;
        let mut out = ctx.run_ui(raw, |ui| {
            outcome = show_global_color_picker_dialog(
                ui.ctx(),
                &mut picker_state,
                &mut live,
                orig,
                "Primary Theme Color",
            );
        });
        out.textures_delta.clear();
        assert_eq!(outcome, ColorPickerOutcome::Cancelled);
        assert!(!picker_state.open);
        assert_eq!(live, orig);
    }
}
