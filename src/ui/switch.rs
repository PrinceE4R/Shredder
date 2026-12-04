use bevy_egui::egui::{self, CornerRadius, CursorIcon, Pos2, Rect, Response, Sense, vec2};

use super::theme::{active_palette, lerp_color, lerp_f32, metrics, text_font};

/// Squircle rocker toggle switch matching `UI-Demo2.png`:
/// - `OFF`: `#303030` squircle with white horizontal pill thumb at bottom.
/// - `ON`: `#0054A5` squircle with white horizontal pill thumb at top.
/// - `DISABLED`: `#2A2A2A` squircle with `#909090` muted thumb.
pub struct ShredderSwitch<'a> {
    value: &'a mut bool,
    label: Option<&'a str>,
    enabled: bool,
    size: f32,
}

impl<'a> ShredderSwitch<'a> {
    pub fn new(value: &'a mut bool) -> Self {
        Self {
            value,
            label: None,
            enabled: true,
            size: metrics::SWITCH_SIZE,
        }
    }

    pub fn label(mut self, label: &'a str) -> Self {
        self.label = Some(label);
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn size(mut self, size: f32) -> Self {
        self.size = size.max(22.0);
        self
    }

    pub fn show(self, ui: &mut egui::Ui) -> Response {
        let pal = active_palette(ui.ctx());
        let fg = if self.enabled {
            pal.text_primary
        } else {
            pal.disabled_fg
        };
        let label_galley = self
            .label
            .map(|text| ui.painter().layout_no_wrap(text.to_owned(), text_font(14.0), fg));

        let gap = if label_galley.is_some() { 10.0 } else { 0.0 };
        let total_w = self.size + gap + label_galley.as_ref().map_or(0.0, |g| g.size().x);
        let total_h = self
            .size
            .max(label_galley.as_ref().map_or(0.0, |g| g.size().y));

        let (rect, mut response) = ui.allocate_exact_size(
            vec2(total_w, total_h),
            if self.enabled {
                Sense::click()
            } else {
                Sense::hover()
            },
        );

        if self.enabled && response.clicked() {
            *self.value = !*self.value;
            response.mark_changed();
        }

        if self.enabled && response.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }

        let t = ui
            .ctx()
            .animate_bool_with_time(response.id, *self.value, metrics::ANIM_DURATION);

        if ui.is_rect_visible(rect) {
            let switch_rect = Rect::from_min_size(
                Pos2::new(rect.left(), rect.center().y - self.size * 0.5),
                vec2(self.size, self.size),
            );
            let rounding = CornerRadius::from((self.size * 0.30).round());

            let bg = if !self.enabled {
                pal.surface_disabled
            } else {
                let off_col = if response.hovered() {
                    pal.surface_hover
                } else {
                    pal.surface
                };
                let on_col = if response.hovered() {
                    pal.accent_primary_hover
                } else {
                    pal.accent_primary
                };
                lerp_color(off_col, on_col, t)
            };

            let painter = ui.painter();
            painter.rect_filled(switch_rect, rounding, bg);

            let thumb_w = self.size * 0.56;
            let thumb_h = (self.size * 0.22).max(5.0);
            let y_offset = self.size * 0.20;
            let thumb_cy = lerp_f32(
                switch_rect.center().y + y_offset,
                switch_rect.center().y - y_offset,
                t,
            );
            let thumb_rect = Rect::from_center_size(
                Pos2::new(switch_rect.center().x, thumb_cy),
                vec2(thumb_w, thumb_h),
            );

            let thumb_color = if self.enabled {
                lerp_color(pal.text_primary, pal.accent_fg, t)
            } else {
                pal.disabled_fg
            };
            painter.rect_filled(thumb_rect, metrics::pill_radius(thumb_h), thumb_color);

            if let Some(galley) = label_galley {
                let text_pos = Pos2::new(
                    switch_rect.right() + gap,
                    rect.center().y - galley.size().y * 0.5,
                );
                painter.galley(text_pos, galley, fg);
            }
        }

        response
    }
}
