use bevy_egui::egui::{
    self, Align, Color32, CursorIcon, Frame, Key, Layout, Margin, Pos2, Rect, Response, RichText,
    Sense, Shape, Stroke, StrokeKind, TextEdit, UiBuilder, vec2,
};

use super::theme::{active_palette, icon_font, lerp_color, metrics, text_font};

/// Capsule text input field matching `UI-Demo2.png`:
/// - `#303030` capsule pill (`BR = 100%`)
/// - Optional leading label (`"Type"`)
/// - Optional leading Phosphor Filled icon (`USER`, `MAGNIFYING_GLASS`, etc.)
/// - Optional trailing unit suffix (`"mm"`)
/// - `2px` `#B00095` (or accent secondary) border when active/focused.
pub struct ShredderTextField<'a> {
    text: &'a mut String,
    placeholder: &'a str,
    label: Option<&'a str>,
    icon: Option<&'a str>,
    unit: Option<&'a str>,
    width: Option<f32>,
    height: f32,
    enabled: bool,
    force_active_style: bool,
}

impl<'a> ShredderTextField<'a> {
    pub fn new(text: &'a mut String) -> Self {
        Self {
            text,
            placeholder: "",
            label: None,
            icon: None,
            unit: None,
            width: None,
            height: metrics::FIELD_HEIGHT,
            enabled: true,
            force_active_style: false,
        }
    }

    pub fn placeholder(mut self, placeholder: &'a str) -> Self {
        self.placeholder = placeholder;
        self
    }

    pub fn label(mut self, label: &'a str) -> Self {
        self.label = Some(label);
        self
    }

    pub fn icon(mut self, icon: &'a str) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn unit(mut self, unit: &'a str) -> Self {
        self.unit = Some(unit);
        self
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width.max(100.0));
        self
    }

    pub fn height(mut self, height: f32) -> Self {
        self.height = height.max(26.0);
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn force_active_style(mut self, active: bool) -> Self {
        self.force_active_style = active;
        self
    }

    pub fn show(self, ui: &mut egui::Ui) -> Response {
        let pal = active_palette(ui.ctx());
        let font_sz = (self.height * 0.41).clamp(11.5, 16.0);
        let label_galley = self.label.map(|lbl| {
            ui.painter()
                .layout_no_wrap(lbl.to_owned(), text_font(font_sz), pal.text_muted)
        });
        let label_gap = if label_galley.is_some() { 10.0 } else { 0.0 };
        let label_w = label_galley.as_ref().map_or(0.0, |g| g.size().x + label_gap);

        let total_w = self
            .width
            .map(|w| w + label_w)
            .unwrap_or_else(|| ui.available_width().max(160.0));
        let pill_w = (total_w - label_w).max(96.0);

        let (outer_rect, _) = ui.allocate_exact_size(vec2(total_w, self.height), Sense::hover());

        if let Some(galley) = label_galley {
            let pos = Pos2::new(
                outer_rect.left(),
                outer_rect.center().y - galley.size().y * 0.5,
            );
            ui.painter().galley(pos, galley, pal.text_muted);
        }

        let pill_rect = Rect::from_min_size(
            Pos2::new(outer_rect.left() + label_w, outer_rect.top()),
            vec2(pill_w, self.height),
        );
        let rounding = metrics::pill_radius(self.height);

        let bg_idx = ui.painter().add(Shape::Noop);

        let icon_galley = self.icon.map(|ic| {
            let ic_col = if self.enabled {
                pal.text_primary
            } else {
                pal.disabled_fg
            };
            ui.painter()
                .layout_no_wrap(ic.to_owned(), icon_font(font_sz + 2.0), ic_col)
        });

        let unit_galley = self.unit.map(|u| {
            ui.painter()
                .layout_no_wrap(u.to_owned(), text_font(font_sz * 0.92), pal.text_muted)
        });

        let left_pad = 15.0;
        let right_pad = 15.0;
        let icon_advance = icon_galley.as_ref().map_or(0.0, |g| g.size().x + 9.0);
        let unit_advance = unit_galley.as_ref().map_or(0.0, |g| g.size().x + 8.0);

        let edit_rect = Rect::from_min_max(
            Pos2::new(pill_rect.left() + left_pad + icon_advance, pill_rect.top() + 2.0),
            Pos2::new(
                (pill_rect.right() - right_pad - unit_advance)
                    .max(pill_rect.left() + left_pad + icon_advance + 20.0),
                pill_rect.bottom() - 2.0,
            ),
        );

        let text_color = if self.enabled {
            pal.text_primary
        } else {
            pal.disabled_fg
        };

        let hint = RichText::new(self.placeholder)
            .font(text_font(font_sz))
            .color(pal.text_muted);

        let edit_resp = ui
            .scope_builder(
                UiBuilder::new()
                    .max_rect(edit_rect)
                    .layout(Layout::left_to_right(Align::Center)),
                |ui| {
                    if !self.enabled {
                        ui.disable();
                    }
                    {
                        let v = ui.visuals_mut();
                        v.selection.bg_fill = pal.accent_primary;
                        v.selection.stroke = Stroke::new(1.5, pal.accent_primary);
                        v.text_cursor.stroke = Stroke::new(metrics::BORDER_WIDTH, pal.text_primary);
                    }
                    let te = TextEdit::singleline(self.text)
                        .font(text_font(font_sz))
                        .text_color(text_color)
                        .hint_text(hint)
                        .frame(Frame::NONE)
                        .margin(Margin::ZERO)
                        .desired_width(edit_rect.width());
                    ui.add(te)
                },
            )
            .inner;

        if self.enabled
            && !edit_resp.has_focus()
            && ui.rect_contains_pointer(pill_rect)
            && ui.ctx().input(|i| i.pointer.primary_clicked())
        {
            edit_resp.request_focus();
        }

        if self.enabled && ui.rect_contains_pointer(pill_rect) && !edit_resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::Text);
        }

        let focused = self.enabled && (edit_resp.has_focus() || self.force_active_style);
        let focus_t = ui.ctx().animate_bool_with_time(
            edit_resp.id.with("focus"),
            focused,
            metrics::ANIM_DURATION,
        );
        let hovered = self.enabled && ui.rect_contains_pointer(pill_rect);

        let bg_color = if !self.enabled {
            pal.surface_disabled
        } else if hovered && !focused {
            lerp_color(pal.surface, pal.surface_hover, 0.45)
        } else {
            pal.surface
        };

        ui.painter()
            .set(bg_idx, Shape::rect_filled(pill_rect, rounding, bg_color));

        if let Some(ig) = icon_galley {
            let ic_col = if self.enabled {
                pal.text_primary
            } else {
                pal.disabled_fg
            };
            let pos = Pos2::new(
                pill_rect.left() + left_pad,
                pill_rect.center().y - ig.size().y * 0.5,
            );
            ui.painter().galley(pos, ig, ic_col);
        }

        if let Some(ug) = unit_galley {
            let pos = Pos2::new(
                pill_rect.right() - right_pad - ug.size().x,
                pill_rect.center().y - ug.size().y * 0.5,
            );
            ui.painter().galley(pos, ug, pal.text_muted);
        }

        if focus_t > 0.01 {
            let border_col = lerp_color(Color32::TRANSPARENT, pal.accent_primary, focus_t);
            ui.painter().rect_stroke(
                pill_rect,
                rounding,
                Stroke::new(metrics::BORDER_WIDTH, border_col),
                StrokeKind::Inside,
            );
        }

        edit_resp
    }
}

/// Interactive CAD numeric pill field (`0 mm` style from the `EXTRUSION` dialog).
pub struct ShredderNumberField<'a> {
    value: &'a mut f32,
    unit: &'a str,
    min: f32,
    max: f32,
    speed: f32,
    decimals: usize,
    width: Option<f32>,
    height: f32,
    prefix: Option<&'a str>,
    enabled: bool,
}

impl<'a> ShredderNumberField<'a> {
    pub fn new(value: &'a mut f32) -> Self {
        Self {
            value,
            unit: "mm",
            min: f32::NEG_INFINITY,
            max: f32::INFINITY,
            speed: 0.25,
            decimals: 1,
            width: None,
            height: metrics::FIELD_HEIGHT,
            prefix: None,
            enabled: true,
        }
    }

    pub fn unit(mut self, unit: &'a str) -> Self {
        self.unit = unit;
        self
    }

    pub fn range(mut self, min: f32, max: f32) -> Self {
        self.min = min;
        self.max = max;
        self
    }

    pub fn speed(mut self, speed: f32) -> Self {
        self.speed = speed.max(0.001);
        self
    }

    pub fn decimals(mut self, decimals: usize) -> Self {
        self.decimals = decimals.min(4);
        self
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width.max(52.0));
        self
    }

    pub fn height(mut self, height: f32) -> Self {
        self.height = height.max(26.0);
        self
    }

    pub fn prefix(mut self, prefix: &'a str) -> Self {
        self.prefix = Some(prefix);
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn show(self, ui: &mut egui::Ui) -> Response {
        let pal = active_palette(ui.ctx());
        let id = ui.next_auto_id().with("shredder_num_field");
        let editing_id = id.with("editing");
        let buf_id = id.with("buf");

        let mut is_editing = self.enabled
            && ui
                .ctx()
                .data_mut(|d| d.get_temp::<bool>(editing_id).unwrap_or(false));

        let width = self.width.unwrap_or_else(|| ui.available_width().max(52.0));
        let font_sz = (self.height * 0.41).clamp(11.5, 16.0);
        let rounding = metrics::pill_radius(self.height);

        if is_editing {
            let mut buf = ui.ctx().data_mut(|d| {
                d.get_temp::<String>(buf_id)
                    .unwrap_or_else(|| format_number(*self.value, self.decimals))
            });

            let (pill_rect, _) = ui.allocate_exact_size(vec2(width, self.height), Sense::hover());
            ui.painter().rect_filled(pill_rect, rounding, pal.surface);

            let unit_galley = (!self.unit.is_empty()).then(|| {
                ui.painter().layout_no_wrap(
                    self.unit.to_owned(),
                    text_font(font_sz * 0.92),
                    pal.text_muted,
                )
            });
            let unit_w = unit_galley.as_ref().map_or(0.0, |g| g.size().x + 8.0);
            let edit_rect = Rect::from_min_max(
                Pos2::new(pill_rect.left() + 16.0, pill_rect.top() + 2.0),
                Pos2::new(
                    (pill_rect.right() - 16.0 - unit_w).max(pill_rect.left() + 36.0),
                    pill_rect.bottom() - 2.0,
                ),
            );

            let mut resp = ui
                .scope_builder(
                    UiBuilder::new()
                        .max_rect(edit_rect)
                        .layout(Layout::left_to_right(Align::Center)),
                    |ui| {
                        {
                            let v = ui.visuals_mut();
                            v.selection.bg_fill = pal.accent_primary;
                            v.selection.stroke = Stroke::new(1.5, pal.accent_primary);
                            v.text_cursor.stroke =
                                Stroke::new(metrics::BORDER_WIDTH, pal.text_primary);
                        }
                        let te = TextEdit::singleline(&mut buf)
                            .font(text_font(font_sz))
                            .text_color(pal.text_primary)
                            .frame(Frame::NONE)
                            .margin(Margin::ZERO)
                            .desired_width(edit_rect.width());
                        ui.add(te)
                    },
                )
                .inner;

            if !resp.has_focus() && !resp.lost_focus() {
                resp.request_focus();
            }

            if let Some(ug) = unit_galley {
                let pos = Pos2::new(
                    pill_rect.right() - 16.0 - ug.size().x,
                    pill_rect.center().y - ug.size().y * 0.5,
                );
                ui.painter().galley(pos, ug, pal.text_muted);
            }

            ui.painter().rect_stroke(
                pill_rect,
                rounding,
                Stroke::new(metrics::BORDER_WIDTH, pal.accent_primary),
                StrokeKind::Inside,
            );

            let pressed_enter = ui.ctx().input(|i| i.key_pressed(Key::Enter));
            let pressed_esc = ui.ctx().input(|i| i.key_pressed(Key::Escape));

            if pressed_esc {
                is_editing = false;
            } else if pressed_enter || resp.lost_focus() {
                if let Ok(parsed) = buf.trim().parse::<f32>() {
                    let clamped = parsed.clamp(self.min, self.max);
                    if (clamped - *self.value).abs() > f32::EPSILON {
                        *self.value = clamped;
                        resp.mark_changed();
                    }
                }
                is_editing = false;
            }

            ui.ctx().data_mut(|d| {
                d.insert_temp(editing_id, is_editing);
                d.insert_temp(buf_id, buf);
            });
            return resp;
        }

        let (rect, mut response) = ui.allocate_exact_size(
            vec2(width, self.height),
            if self.enabled {
                Sense::click_and_drag()
            } else {
                Sense::hover()
            },
        );

        if self.enabled {
            let drag_accum_id = id.with("drag_accum");
            let jump_id = id.with("wrap_jump");
            if response.hovered() || response.dragged() {
                ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
            }

            if response.dragged() {
                let vp = ui.ctx().viewport_rect();
                let raw_dx = response.drag_delta().x;
                let mut pending = ui
                    .ctx()
                    .data(|d| d.get_temp::<PendingScrubWrapJump>(jump_id));
                let dx = compensate_wrapped_drag_delta(raw_dx, vp.width(), &mut pending);

                let mut accum = ui
                    .ctx()
                    .data_mut(|d| d.get_temp::<f32>(drag_accum_id))
                    .unwrap_or(*self.value);
                if dx.abs() > 0.0 {
                    let fine = ui.ctx().input(|i| i.modifiers.shift);
                    let scale = if fine { 0.1 } else { 1.0 };
                    accum = (accum + dx * self.speed * scale).clamp(self.min, self.max);
                    let next = if self.decimals == 0 {
                        accum.round().clamp(self.min, self.max)
                    } else {
                        accum
                    };
                    if (next - *self.value).abs() > f32::EPSILON {
                        *self.value = next;
                        response.mark_changed();
                    }
                }
                ui.ctx().data_mut(|d| d.insert_temp(drag_accum_id, accum));

                if pending.is_none()
                    && let Some(ptr) = ui.ctx().input(|i| i.pointer.latest_pos())
                    && let Some(target_x) =
                        compute_horizontal_wrap_target(ptr.x, dx, vp.left(), vp.right())
                {
                    let target_pos = Pos2::new(target_x, ptr.y.clamp(vp.top() + 8.0, vp.bottom() - 8.0));
                    ui.ctx()
                        .data_mut(|d| d.insert_temp(pending_cursor_warp_id(), target_pos));
                    pending = Some(PendingScrubWrapJump {
                        expected_jump_dx: target_x - ptr.x,
                        ttl: 5,
                    });
                }

                ui.ctx().data_mut(|d| {
                    if let Some(p) = pending {
                        d.insert_temp(jump_id, p);
                    } else {
                        d.remove::<PendingScrubWrapJump>(jump_id);
                    }
                });
            } else {
                ui.ctx().data_mut(|d| {
                    d.remove::<f32>(drag_accum_id);
                    d.remove::<PendingScrubWrapJump>(jump_id);
                });
                if response.clicked() {
                    ui.ctx().data_mut(|d| {
                        d.insert_temp(editing_id, true);
                        d.insert_temp(buf_id, format_number(*self.value, self.decimals));
                    });
                }
            }
        }

        if ui.is_rect_visible(rect) {
            let bg = if !self.enabled {
                pal.surface_disabled
            } else if response.hovered() || response.dragged() {
                pal.surface_hover
            } else {
                pal.surface
            };

            let painter = ui.painter();
            painter.rect_filled(rect, rounding, bg);

            if response.dragged() {
                painter.rect_stroke(
                    rect,
                    rounding,
                    Stroke::new(metrics::BORDER_WIDTH, pal.accent_primary),
                    StrokeKind::Inside,
                );
            }

            let fg = if self.enabled {
                pal.text_primary
            } else {
                pal.disabled_fg
            };

            let formatted = if self.unit.is_empty() {
                format_number(*self.value, self.decimals)
            } else {
                format!("{} {}", format_number(*self.value, self.decimals), self.unit)
            };

            let mut x = rect.left() + 16.0;
            if let Some(prefix) = self.prefix {
                let pg =
                    painter.layout_no_wrap(prefix.to_owned(), text_font(font_sz * 0.90), pal.text_muted);
                let p_pos = Pos2::new(x, rect.center().y - pg.size().y * 0.5);
                x += pg.size().x + 8.0;
                painter.galley(p_pos, pg, pal.text_muted);
            }

            let vg = painter.layout_no_wrap(formatted, text_font(font_sz), fg);
            let v_pos = Pos2::new(x, rect.center().y - vg.size().y * 0.5);
            painter.galley(v_pos, vg, fg);
        }

        response
    }
}

fn format_number(v: f32, decimals: usize) -> String {
    if (v - v.round()).abs() < 0.005 {
        format!("{:.0}", v)
    } else {
        format!("{:.*}", decimals, v)
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct PendingScrubWrapJump {
    pub expected_jump_dx: f32,
    pub ttl: u8,
}

fn pending_cursor_warp_id() -> egui::Id {
    egui::Id::new("shredder_pending_cursor_warp")
}

/// Consumes any cursor-warp target requested by `ShredderNumberField` scrubbing.
pub fn take_pending_cursor_warp(ctx: &egui::Context) -> Option<Pos2> {
    let id = pending_cursor_warp_id();
    let pos = ctx.data(|d| d.get_temp::<Pos2>(id));
    if pos.is_some() {
        ctx.data_mut(|d| d.remove::<Pos2>(id));
    }
    pos
}

/// Returns the wrapped cursor X coordinate if the pointer reaches the left/right viewport edge
/// while scrubbing in that outward direction (Blender-style infinite drag).
pub(crate) fn compute_horizontal_wrap_target(
    ptr_x: f32,
    dx: f32,
    vp_left: f32,
    vp_right: f32,
) -> Option<f32> {
    let width = vp_right - vp_left;
    if width < 80.0 {
        return None;
    }
    let edge = 8.0_f32;
    let inset = 16.0_f32;
    if ptr_x >= vp_right - edge && dx >= 0.0 {
        Some(vp_left + inset)
    } else if ptr_x <= vp_left + edge && dx <= 0.0 {
        Some(vp_right - inset)
    } else {
        None
    }
}

/// Removes the synthetic OS cursor-warp jump delta when the wrap event arrives.
pub(crate) fn compensate_wrapped_drag_delta(
    raw_dx: f32,
    vp_width: f32,
    pending: &mut Option<PendingScrubWrapJump>,
) -> f32 {
    if let Some(p) = *pending {
        let jump_thresh = (vp_width * 0.35).max(40.0);
        if raw_dx.abs() >= jump_thresh && raw_dx.signum() == p.expected_jump_dx.signum() {
            *pending = None;
            return raw_dx - p.expected_jump_dx;
        }
        if p.ttl > 1 {
            *pending = Some(PendingScrubWrapJump { ttl: p.ttl - 1, ..p });
        } else {
            *pending = None;
        }
    }
    raw_dx
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn horizontal_cursor_wrap_and_jump_compensation_work() {
        // Right edge moving right -> wraps to left inset (16px)
        assert_eq!(
            compute_horizontal_wrap_target(1915.0, 4.0, 0.0, 1920.0),
            Some(16.0)
        );
        // Right edge moving left -> does not wrap back prematurely
        assert_eq!(
            compute_horizontal_wrap_target(1915.0, -3.0, 0.0, 1920.0),
            None
        );
        // Left edge moving left -> wraps to right inset
        assert_eq!(
            compute_horizontal_wrap_target(4.0, -2.0, 0.0, 1920.0),
            Some(1904.0)
        );

        // Synthetic jump arriving 1 frame late cancels out while preserving user's +3px delta
        let mut pending = Some(PendingScrubWrapJump {
            expected_jump_dx: 16.0 - 1915.0,
            ttl: 5,
        });
        assert_eq!(compensate_wrapped_drag_delta(2.5, 1920.0, &mut pending), 2.5);
        assert!(pending.is_some());
        let real_dx = compensate_wrapped_drag_delta((16.0 - 1915.0) + 3.0, 1920.0, &mut pending);
        assert!((real_dx - 3.0).abs() < 1e-4);
        assert!(pending.is_none());
    }
}
