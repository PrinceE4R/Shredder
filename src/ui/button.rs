use bevy_egui::egui::{
    self, Color32, CursorIcon, Pos2, Rect, Response, Sense, Stroke, StrokeKind, pos2, vec2,
};

use super::theme::{
    ShredderAccent, active_palette, ease_out_cubic, icon_font, lerp_color, lerp_f32, metrics,
    text_font,
};

/// How [`ShredderButton`] reserves layout space when expanding on hover.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ExpandMode {
    /// Reserves the circular idle footprint and expands symmetrically from its center on hover.
    #[default]
    FromCenter,
    /// Reserves the full expanded width (`2.25 * height`) at all times.
    ReserveExpanded,
    /// Dynamically grows layout width as hover animates.
    Inline,
}

/// Highlighted face for orthographic view presets (`Front`, `Top`, `Side`) inside [`ShredderButton`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IsoFaceIcon {
    Front,
    Top,
    Side,
}

/// Morphing icon-pill button from the Shredder UI spec:
/// - Normal: circular (`width == height`, `BR = 100%`), `#303030` fill, centered Phosphor Filled icon.
/// - Active: keeps the compact circular idle footprint filled with accent color (`#0054A5`).
/// - Hover: expands to `width = 2.25 * height` (or wider if label demands), fills with accent color,
///   reveals bold label in the upper band, and enlarges the icon positioned with `2/3` visible
///   and `1/3` cleanly clipped along the bottom pill boundary.
pub struct ShredderButton<'a> {
    icon: &'a str,
    iso_face: Option<IsoFaceIcon>,
    label: &'a str,
    accent: ShredderAccent,
    height: f32,
    expand_mode: ExpandMode,
    always_expanded: bool,
    selected: bool,
    active: bool,
    enabled: bool,
    clamp_right: bool,
    tooltip: Option<&'a str>,
}

impl<'a> ShredderButton<'a> {
    pub fn new(icon: &'a str, label: &'a str) -> Self {
        Self {
            icon,
            iso_face: None,
            label,
            accent: ShredderAccent::Blue,
            height: metrics::BUTTON_HEIGHT,
            expand_mode: ExpandMode::FromCenter,
            always_expanded: false,
            selected: false,
            active: false,
            enabled: true,
            clamp_right: false,
            tooltip: None,
        }
    }

    pub fn iso_face(mut self, face: IsoFaceIcon) -> Self {
        self.iso_face = Some(face);
        self
    }

    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    pub fn accent(mut self, accent: ShredderAccent) -> Self {
        self.accent = accent;
        self
    }

    pub fn height(mut self, height: f32) -> Self {
        self.height = height.max(28.0);
        self
    }

    pub fn expand_mode(mut self, mode: ExpandMode) -> Self {
        self.expand_mode = mode;
        self
    }

    pub fn always_expanded(mut self, always: bool) -> Self {
        self.always_expanded = always;
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn tooltip(mut self, tooltip: &'a str) -> Self {
        self.tooltip = Some(tooltip);
        self
    }

    /// Prevents hover expansion from overflowing past the right edge of the viewport.
    pub fn clamp_right(mut self, clamp: bool) -> Self {
        self.clamp_right = clamp;
        self
    }

    pub fn show(self, ui: &mut egui::Ui) -> Response {
        let pal = active_palette(ui.ctx());
        let id = ui.next_auto_id().with(("shredder_btn", self.label));
        let h = self.height;

        let label_font = text_font((h * 0.27).clamp(10.5, 15.0));
        let label_galley =
            ui.painter()
                .layout_no_wrap(self.label.to_owned(), label_font, pal.text_primary);
        let min_width_for_label = label_galley.size().x + h * 0.72;
        let expanded_w = (h * metrics::BUTTON_EXPAND_RATIO).max(min_width_for_label);

        let prev_t = ui
            .ctx()
            .data_mut(|d| d.get_temp::<f32>(id.with("hover_t")).unwrap_or(0.0));
        let visual_w_prev = lerp_f32(h, expanded_w, ease_out_cubic(prev_t));

        let alloc_w = match self.expand_mode {
            ExpandMode::FromCenter => h,
            ExpandMode::ReserveExpanded => expanded_w,
            ExpandMode::Inline => visual_w_prev,
        };

        let (_space_id, alloc_rect) = ui.allocate_space(vec2(alloc_w, h));
        let idle_center = alloc_rect.center();
        let max_right = ui
            .clip_rect()
            .right()
            .min(ui.ctx().viewport_rect().right() - 8.0);

        let clamped_rect = |w: f32| -> Rect {
            let mut cx = idle_center.x;
            if self.clamp_right && cx + w * 0.5 > max_right {
                cx = max_right - w * 0.5;
            }
            Rect::from_center_size(Pos2::new(cx, idle_center.y), vec2(w, h))
        };

        let prev_visual_rect = clamped_rect(visual_w_prev);
        let hit_rect = if self.expand_mode == ExpandMode::Inline {
            alloc_rect
        } else {
            prev_visual_rect
        };

        let mut response = ui.interact(
            hit_rect,
            id,
            if self.enabled {
                Sense::click()
            } else {
                Sense::hover()
            },
        );

        let pointer_in_visual =
            self.enabled && ui.is_enabled() && ui.rect_contains_pointer(hit_rect);

        let is_active_hover = self.enabled
            && (self.always_expanded
                || self.selected
                || response.hovered()
                || response.has_focus()
                || pointer_in_visual);

        let t = ui
            .ctx()
            .animate_bool_with_time(id, is_active_hover, metrics::ANIM_DURATION);
        ui.ctx().data_mut(|d| d.insert_temp(id.with("hover_t"), t));

        let eased_t = ease_out_cubic(t);
        let cur_w = lerp_f32(h, expanded_w, eased_t);
        let visual_rect = clamped_rect(cur_w);
        let center = visual_rect.center();

        if self.enabled && (response.hovered() || pointer_in_visual) {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }

        if !ui.is_rect_visible(visual_rect) {
            return response;
        }

        let rounding = metrics::pill_radius(h);
        let accent_bg = self.accent.color_in(&pal);
        let hover_bg = if self.active && self.accent == ShredderAccent::Blue {
            pal.accent_primary_hover
        } else {
            accent_bg
        };
        let target_bg = if !self.enabled {
            pal.surface_disabled
        } else if response.is_pointer_button_down_on() {
            let press_mix = if self.accent == ShredderAccent::White {
                pal.surface
            } else {
                Color32::BLACK
            };
            lerp_color(hover_bg, press_mix, 0.16)
        } else {
            hover_bg
        };
        let idle_bg = if !self.enabled {
            pal.surface_disabled
        } else if self.active {
            accent_bg
        } else {
            pal.surface
        };
        let bg_color = lerp_color(idle_bg, target_bg, eased_t);

        let painter = ui.painter();
        painter.rect_filled(visual_rect, rounding, bg_color);

        let idle_fg = if self.active {
            self.accent.foreground_in(&pal)
        } else {
            pal.text_primary
        };
        let active_fg = if self.enabled {
            lerp_color(idle_fg, self.accent.foreground_in(&pal), eased_t)
        } else {
            pal.disabled_fg
        };

        let clipped = painter.with_clip_rect(visual_rect);

        // Label sits ~30.5% down from pill top for clean optical balance above the enlarged icon.
        if eased_t > 0.08 {
            let label_alpha = ((eased_t - 0.08) / 0.92).clamp(0.0, 1.0);
            let label_color = Color32::from_rgba_unmultiplied(
                active_fg.r(),
                active_fg.g(),
                active_fg.b(),
                (label_alpha * 255.0) as u8,
            );
            let label_y = visual_rect.top() + h * 0.305 - (1.0 - label_alpha) * 3.0;
            let label_galley = ui.painter().layout_no_wrap(
                self.label.to_owned(),
                text_font((h * 0.27).clamp(10.5, 15.0)),
                label_color,
            );
            let label_pos = Pos2::new(
                center.x - label_galley.size().x * 0.5,
                label_y - label_galley.size().y * 0.5,
            );
            clipped.galley(label_pos, label_galley, label_color);
        }

        let idle_icon_px = (h * 0.43).round();
        let hover_icon_px = (h * 0.64).round();
        let shift_t = eased_t.powf(1.25);
        let cur_icon_px = lerp_f32(idle_icon_px, hover_icon_px, shift_t);

        if let Some(face) = self.iso_face {
            let r = cur_icon_px * 0.48;
            let ink_h = r * 2.0;
            let target_ink_center_y =
                lerp_f32(center.y, visual_rect.bottom() - ink_h / 6.0, shift_t);
            paint_iso_face_icon(
                &clipped,
                Pos2::new(center.x, target_ink_center_y),
                r,
                face,
                active_fg,
            );
        } else {
            let glyph_font = if self
                .icon
                .chars()
                .next()
                .is_some_and(|c| ('\u{E000}'..='\u{F8FF}').contains(&c))
            {
                icon_font(cur_icon_px)
            } else {
                text_font((cur_icon_px * 0.95).round())
            };

            let icon_galley =
                ui.painter()
                    .layout_no_wrap(self.icon.to_owned(), glyph_font, active_fg);

            let ink_bounds = if icon_galley.mesh_bounds.is_positive() {
                icon_galley.mesh_bounds
            } else {
                icon_galley.rect
            };
            let ink_center = ink_bounds.center();
            let ink_h = ink_bounds.height().max(cur_icon_px * 0.7);

            let idle_ink_center_y = center.y;
            let hover_ink_center_y = visual_rect.bottom() - ink_h / 6.0;
            let target_ink_center_y = lerp_f32(idle_ink_center_y, hover_ink_center_y, shift_t);

            let galley_pos = Pos2::new(
                center.x - ink_center.x,
                target_ink_center_y - ink_center.y,
            );
            clipped.galley(galley_pos, icon_galley, active_fg);
        }

        if let Some(tip) = self.tooltip {
            response = response.on_hover_text(tip);
        }

        response
    }
}

fn paint_iso_face_icon(
    painter: &egui::Painter,
    center: Pos2,
    r: f32,
    face: IsoFaceIcon,
    fg: Color32,
) {
    let dx = r * 0.866;
    let dy = r * 0.50;
    let o = center;
    let t = Pos2::new(center.x, center.y - r);
    let ul = Pos2::new(center.x - dx, center.y - dy);
    let ur = Pos2::new(center.x + dx, center.y - dy);
    let ll = Pos2::new(center.x - dx, center.y + dy);
    let lr = Pos2::new(center.x + dx, center.y + dy);
    let b = Pos2::new(center.x, center.y + r);

    let active_poly = match face {
        IsoFaceIcon::Top => vec![t, ur, o, ul],
        IsoFaceIcon::Front => vec![ul, o, b, ll],
        IsoFaceIcon::Side => vec![o, ur, lr, b],
    };
    painter.add(egui::Shape::convex_polygon(
        active_poly,
        fg,
        Stroke::NONE,
    ));

    let edge_stroke = Stroke::new((r * 0.165).clamp(1.25, 2.0), fg);
    let outline = [t, ur, lr, b, ll, ul];
    for i in 0..outline.len() {
        painter.line_segment([outline[i], outline[(i + 1) % outline.len()]], edge_stroke);
    }
    for spoke in [ul, ur, b] {
        painter.line_segment([o, spoke], edge_stroke);
    }
}

/// Static rounded pill button (for text+icon toolbars or compact triggers without morph expansion).
pub struct ShredderPillButton<'a> {
    label: &'a str,
    icon: Option<&'a str>,
    accent: ShredderAccent,
    height: f32,
    min_width: Option<f32>,
    selected: bool,
    enabled: bool,
    outlined: bool,
}

impl<'a> ShredderPillButton<'a> {
    pub fn new(label: &'a str) -> Self {
        Self {
            label,
            icon: None,
            accent: ShredderAccent::Blue,
            height: 34.0,
            min_width: None,
            selected: false,
            enabled: true,
            outlined: false,
        }
    }

    pub fn icon(mut self, icon: &'a str) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn accent(mut self, accent: ShredderAccent) -> Self {
        self.accent = accent;
        self
    }

    pub fn height(mut self, height: f32) -> Self {
        self.height = height.max(24.0);
        self
    }

    pub fn min_width(mut self, width: f32) -> Self {
        self.min_width = Some(width.max(0.0));
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Uses a `2px` linear border stroke when idle instead of filled surface.
    pub fn outlined(mut self, outlined: bool) -> Self {
        self.outlined = outlined;
        self
    }

    pub fn show(self, ui: &mut egui::Ui) -> Response {
        let pal = active_palette(ui.ctx());
        let id = ui.next_auto_id().with(("shredder_pill_btn", self.label));
        let font_sz = (self.height * 0.40).clamp(11.0, 16.0);
        let text_galley =
            ui.painter()
                .layout_no_wrap(self.label.to_owned(), text_font(font_sz), pal.text_primary);
        let icon_galley = self.icon.map(|ic| {
            ui.painter()
                .layout_no_wrap(ic.to_owned(), icon_font(font_sz + 2.0), pal.text_primary)
        });

        let icon_w = icon_galley.as_ref().map_or(0.0, |g| g.size().x + 8.0);
        let width = (text_galley.size().x + icon_w + 28.0)
            .max(self.height * 1.6)
            .max(self.min_width.unwrap_or(0.0));

        let (rect, response) = ui.allocate_exact_size(
            vec2(width, self.height),
            if self.enabled {
                Sense::click()
            } else {
                Sense::hover()
            },
        );

        if self.enabled && response.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }

        let t = ui.ctx().animate_bool_with_time(
            id,
            self.enabled && (self.selected || response.hovered()),
            metrics::ANIM_DURATION,
        );

        if ui.is_rect_visible(rect) {
            let rounding = metrics::pill_radius(self.height);
            let accent_col = self.accent.color_in(&pal);
            let idle_bg = if !self.enabled {
                pal.surface_disabled
            } else if self.outlined {
                Color32::TRANSPARENT
            } else {
                pal.surface
            };
            let active_bg = if !self.enabled {
                pal.surface_disabled
            } else if response.is_pointer_button_down_on() {
                lerp_color(accent_col, Color32::BLACK, 0.16)
            } else {
                accent_col
            };

            let fill = lerp_color(idle_bg, active_bg, t);
            ui.painter().rect_filled(rect, rounding, fill);

            if self.outlined {
                let border_col = if !self.enabled {
                    pal.surface_disabled
                } else {
                    lerp_color(pal.surface_hover, accent_col, t)
                };
                ui.painter().rect_stroke(
                    rect,
                    rounding,
                    Stroke::new(metrics::BORDER_WIDTH, border_col),
                    StrokeKind::Inside,
                );
            }

            let fg = if self.enabled {
                lerp_color(pal.text_primary, self.accent.foreground_in(&pal), t)
            } else {
                pal.disabled_fg
            };

            let content_w = text_galley.size().x + icon_w;
            let mut x = rect.center().x - content_w * 0.5;
            if let Some(ig) = icon_galley {
                let pos = Pos2::new(x, rect.center().y - ig.size().y * 0.5);
                ui.painter().galley(pos, ig, fg);
                x += icon_w;
            }
            let text_pos = Pos2::new(x, rect.center().y - text_galley.size().y * 0.5);
            ui.painter().galley(text_pos, text_galley, fg);
        }

        response
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::setup_shredder_ui;

    #[test]
    fn morph_button_expands_from_circle_to_225x_on_hover() {
        let ctx = egui::Context::default();
        setup_shredder_ui(&ctx);

        let h = 44.0_f32;
        let mut center = Pos2::ZERO;

        let make_input = |time: f64, pointer: Option<Pos2>| egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 200.0))),
            time: Some(time),
            events: pointer
                .map(|p| vec![egui::Event::PointerMoved(p)])
                .unwrap_or_default(),
            ..Default::default()
        };

        let mut out_idle = ctx.run_ui(make_input(0.0, None), |ui| {
            let r = ShredderButton::new(egui_phosphor::fill::SHIELD, "Guard")
                .height(h)
                .show(ui);
            center = r.rect.center();
            assert!((r.rect.width() - h).abs() < 0.5);
        });
        out_idle.textures_delta.clear();

        let mut out_hover1 = ctx.run_ui(make_input(0.02, Some(center)), |ui| {
            ShredderButton::new(egui_phosphor::fill::SHIELD, "Guard")
                .height(h)
                .show(ui);
        });
        out_hover1.textures_delta.clear();

        let mut out_hover2 = ctx.run_ui(make_input(0.30, Some(center)), |ui| {
            ShredderButton::new(egui_phosphor::fill::SHIELD, "Guard")
                .height(h)
                .show(ui);
        });
        out_hover2.textures_delta.clear();

        let mut expanded_w = 0.0;
        let mut out_hover3 = ctx.run_ui(make_input(0.32, Some(center)), |ui| {
            let r = ShredderButton::new(egui_phosphor::fill::SHIELD, "Guard")
                .height(h)
                .show(ui);
            expanded_w = r.rect.width();
        });
        out_hover3.textures_delta.clear();

        assert!(
            (expanded_w - h * 2.25).abs() < 0.5,
            "expected expanded width {}, got {}",
            h * 2.25,
            expanded_w
        );
    }

    #[test]
    fn clamp_right_keeps_close_button_inside_viewport_when_hovered() {
        let ctx = egui::Context::default();
        setup_shredder_ui(&ctx);

        let h = 36.0_f32;
        let screen_w = 400.0_f32;
        let mut center = Pos2::ZERO;

        let make_input = |time: f64, pointer: Option<Pos2>| egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(screen_w, 120.0))),
            time: Some(time),
            events: pointer
                .map(|p| vec![egui::Event::PointerMoved(p)])
                .unwrap_or_default(),
            ..Default::default()
        };

        let mut out_idle = ctx.run_ui(make_input(0.0, None), |ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(12.0);
                let r = ShredderButton::new(egui_phosphor::fill::X_CIRCLE, "Close")
                    .height(h)
                    .clamp_right(true)
                    .show(ui);
                center = r.rect.center();
            });
        });
        out_idle.textures_delta.clear();

        let mut hovered_right = 0.0_f32;
        for step in [0.05, 0.25, 0.35] {
            let mut out = ctx.run_ui(make_input(step, Some(center)), |ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_space(12.0);
                    let r = ShredderButton::new(egui_phosphor::fill::X_CIRCLE, "Close")
                        .height(h)
                        .clamp_right(true)
                        .show(ui);
                    hovered_right = r.rect.right();
                });
            });
            out.textures_delta.clear();
        }

        assert!(
            hovered_right <= screen_w - 7.5,
            "hovered Close button overflowed screen right={screen_w}: right={hovered_right}"
        );
    }

    #[test]
    fn active_inline_button_stays_circular_until_hovered() {
        let ctx = egui::Context::default();
        setup_shredder_ui(&ctx);
        let h = 36.0_f32;
        let mut idle_w = 0.0_f32;
        let mut center = Pos2::ZERO;

        let mut out0 = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 120.0))),
                time: Some(0.0),
                ..Default::default()
            },
            |ui| {
                let r = ShredderButton::new(egui_phosphor::fill::CUBE, "Front")
                    .iso_face(IsoFaceIcon::Front)
                    .active(true)
                    .height(h)
                    .expand_mode(ExpandMode::Inline)
                    .show(ui);
                idle_w = r.rect.width();
                center = r.rect.center();
            },
        );
        out0.textures_delta.clear();
        assert!((idle_w - h).abs() < 0.5, "active button must stay circular when unhovered: {idle_w}");

        let mut expanded_w = 0.0_f32;
        for step in [0.05, 0.25, 0.35] {
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 120.0))),
                    time: Some(step),
                    events: vec![egui::Event::PointerMoved(center)],
                    ..Default::default()
                },
                |ui| {
                    let r = ShredderButton::new(egui_phosphor::fill::CUBE, "Front")
                        .iso_face(IsoFaceIcon::Front)
                        .active(true)
                        .height(h)
                        .expand_mode(ExpandMode::Inline)
                        .show(ui);
                    expanded_w = r.rect.width();
                },
            );
            out.textures_delta.clear();
        }
        assert!(expanded_w >= h * 2.20, "active inline button must expand on hover: {expanded_w}");
    }
}

/// Unified Right-Panel Confirm / Cancel footer shared across Sketch, Surface, and Setup modes.
/// Uses identical fixed symmetric centers and 36px circular expanding `ShredderButton`s so
/// Confirm and Cancel have the exact same style in every mode and never shift on hover.
#[allow(clippy::too_many_arguments)]
pub fn render_right_panel_confirm_cancel_footer(
    ui: &mut egui::Ui,
    footer_rect: Rect,
    show_confirm: bool,
    confirm_label: &str,
    confirm_tooltip: &str,
    confirm_enabled: bool,
    show_cancel: bool,
    cancel_label: &str,
    cancel_tooltip: &str,
) -> (bool, bool) {
    let mut confirmed = false;
    let mut cancelled = false;
    ui.scope_builder(egui::UiBuilder::new().max_rect(footer_rect), |ui| {
        ui.set_clip_rect(footer_rect);
        let btn_h = 36.0;
        let cy = footer_rect.center().y;
        let half_span = (footer_rect.width() * 0.25).clamp(44.0, 56.0);
        let (confirm_cx, cancel_cx) = if show_confirm && show_cancel {
            (footer_rect.center().x - half_span, footer_rect.center().x + half_span)
        } else {
            (footer_rect.center().x, footer_rect.center().x)
        };

        if show_confirm {
            let confirm_slot = Rect::from_center_size(pos2(confirm_cx, cy), vec2(btn_h, btn_h));
            ui.scope_builder(egui::UiBuilder::new().max_rect(confirm_slot), |ui| {
                if ShredderButton::new(egui_phosphor::fill::CHECK, confirm_label)
                    .accent(ShredderAccent::Green)
                    .expand_mode(ExpandMode::FromCenter)
                    .height(btn_h)
                    .enabled(confirm_enabled)
                    .tooltip(confirm_tooltip)
                    .show(ui)
                    .clicked()
                {
                    confirmed = true;
                }
            });
        }

        if show_cancel {
            let cancel_slot = Rect::from_center_size(pos2(cancel_cx, cy), vec2(btn_h, btn_h));
            ui.scope_builder(egui::UiBuilder::new().max_rect(cancel_slot), |ui| {
                if ShredderButton::new(egui_phosphor::fill::X, cancel_label)
                    .accent(ShredderAccent::Red)
                    .expand_mode(ExpandMode::FromCenter)
                    .height(btn_h)
                    .tooltip(cancel_tooltip)
                    .show(ui)
                    .clicked()
                {
                    cancelled = true;
                }
            });
        }
    });
    (confirmed, cancelled)
}
