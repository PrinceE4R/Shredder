use std::ops::RangeInclusive;

use bevy_egui::egui::{self, CursorIcon, Key, Pos2, Rect, Response, Sense, vec2};

use super::theme::{active_palette, lerp_f32, metrics, text_font};

/// Capsule slider matching `UI-Demo2.png`:
/// - Primary accent full pill track (`BR = 100%`)
/// - Crisp foreground capsule thumb with `10px` total vertical/edge inset (`5px` per side)
/// - Optional left & right value/timestamp readouts above the track.
pub struct ShredderSlider<'a> {
    value: &'a mut f32,
    range: RangeInclusive<f32>,
    width: Option<f32>,
    height: f32,
    left_label: Option<String>,
    right_label: Option<String>,
    show_range_readout: bool,
    unit: Option<&'a str>,
    enabled: bool,
}

impl<'a> ShredderSlider<'a> {
    pub fn new(value: &'a mut f32, range: RangeInclusive<f32>) -> Self {
        Self {
            value,
            range,
            width: None,
            height: metrics::SLIDER_HEIGHT,
            left_label: None,
            right_label: None,
            show_range_readout: false,
            unit: None,
            enabled: true,
        }
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width.max(80.0));
        self
    }

    pub fn height(mut self, height: f32) -> Self {
        self.height = height.max(18.0);
        self
    }

    pub fn readouts(mut self, left: impl Into<String>, right: impl Into<String>) -> Self {
        self.left_label = Some(left.into());
        self.right_label = Some(right.into());
        self
    }

    pub fn show_value_readouts(mut self, show: bool) -> Self {
        self.show_range_readout = show;
        self
    }

    pub fn unit(mut self, unit: &'a str) -> Self {
        self.unit = Some(unit);
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn show(self, ui: &mut egui::Ui) -> Response {
        let pal = active_palette(ui.ctx());
        let min = *self.range.start();
        let max = *self.range.end();
        let span = (max - min).abs().max(f32::EPSILON);

        let left_str = self.left_label.or_else(|| {
            self.show_range_readout.then(|| match self.unit {
                Some(u) => format!("{:.1} {}", *self.value, u),
                None => format!("{:.1}", *self.value),
            })
        });
        let right_str = self.right_label.or_else(|| {
            self.show_range_readout.then(|| match self.unit {
                Some(u) => format!("{:.1} {}", max, u),
                None => format!("{:.1}", max),
            })
        });

        let has_header = left_str.is_some() || right_str.is_some();
        let header_h = if has_header { 22.0 } else { 0.0 };
        let width = self.width.unwrap_or_else(|| ui.available_width().max(140.0));

        let (outer_rect, mut response) = ui.allocate_exact_size(
            vec2(width, header_h + self.height),
            if self.enabled {
                Sense::click_and_drag()
            } else {
                Sense::hover()
            },
        );

        let track_rect = Rect::from_min_max(
            Pos2::new(outer_rect.left(), outer_rect.top() + header_h),
            outer_rect.max,
        );

        let padding = metrics::SLIDER_PADDING.min(self.height * 0.25);
        let thumb_h = (self.height - padding * 2.0).max(6.0);
        let thumb_w = (thumb_h * 2.05).min(width * 0.28);
        let travel_left = track_rect.left() + padding + thumb_w * 0.5;
        let travel_right = (track_rect.right() - padding - thumb_w * 0.5).max(travel_left);

        if self.enabled {
            if response.hovered() || response.dragged() {
                ui.ctx().set_cursor_icon(if response.dragged() {
                    CursorIcon::Grabbing
                } else {
                    CursorIcon::PointingHand
                });
            }

            if (response.clicked() || response.dragged())
                && let Some(pointer_pos) = response.interact_pointer_pos()
            {
                let norm = ((pointer_pos.x - travel_left) / (travel_right - travel_left).max(1.0))
                    .clamp(0.0, 1.0);
                let new_val = min + norm * (max - min);
                if (new_val - *self.value).abs() > f32::EPSILON {
                    *self.value = new_val;
                    response.mark_changed();
                }
            }

            if response.has_focus() {
                let step = (max - min) * 0.02;
                let left = ui.ctx().input(|i| i.key_pressed(Key::ArrowLeft));
                let right = ui.ctx().input(|i| i.key_pressed(Key::ArrowRight));
                if left || right {
                    let dir = if right { 1.0 } else { -1.0 };
                    *self.value = (*self.value + dir * step).clamp(min.min(max), min.max(max));
                    response.mark_changed();
                }
            }
        }

        let norm = ((*self.value - min) / span).clamp(0.0, 1.0);
        let smooth_hover = ui.ctx().animate_bool_with_time(
            response.id.with("hover"),
            self.enabled && (response.hovered() || response.dragged()),
            0.12,
        );

        if ui.is_rect_visible(outer_rect) {
            let painter = ui.painter();

            if let Some(text) = left_str {
                let col = if self.enabled {
                    pal.text_primary
                } else {
                    pal.disabled_fg
                };
                let galley = painter.layout_no_wrap(text, text_font(13.5), col);
                let pos = Pos2::new(track_rect.left() + 8.0, outer_rect.top() + 1.0);
                painter.galley(pos, galley, col);
            }

            if let Some(text) = right_str {
                let col = if self.enabled {
                    pal.text_primary
                } else {
                    pal.disabled_fg
                };
                let galley = painter.layout_no_wrap(text, text_font(13.5), col);
                let pos = Pos2::new(
                    track_rect.right() - galley.size().x - 8.0,
                    outer_rect.top() + 1.0,
                );
                painter.galley(pos, galley, col);
            }

            let track_color = if !self.enabled {
                pal.surface_disabled
            } else if response.hovered() || response.dragged() {
                pal.accent_primary_hover
            } else {
                pal.accent_primary
            };

            let track_rounding = metrics::pill_radius(self.height);
            painter.rect_filled(track_rect, track_rounding, track_color);

            let thumb_cx = lerp_f32(travel_left, travel_right, norm);
            let scale = lerp_f32(1.0, 1.08, smooth_hover);
            let drawn_thumb_size = vec2(thumb_w * scale, thumb_h * scale);
            let thumb_rect = Rect::from_center_size(
                Pos2::new(thumb_cx, track_rect.center().y),
                drawn_thumb_size,
            );
            let thumb_color = if self.enabled {
                pal.accent_fg
            } else {
                pal.disabled_fg
            };
            painter.rect_filled(
                thumb_rect,
                metrics::pill_radius(drawn_thumb_size.y),
                thumb_color,
            );
        }

        response
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::setup_shredder_ui;

    #[test]
    fn mouse_wheel_scroll_over_hovered_slider_never_alters_value() {
        let ctx = egui::Context::default();
        setup_shredder_ui(&ctx);
        let mut val = 4.25_f32;
        let mut slider_center = Pos2::ZERO;

        let mut out1 = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 200.0))),
                ..Default::default()
            },
            |ui| {
                let resp = ShredderSlider::new(&mut val, 0.0..=10.0)
                    .width(240.0)
                    .show(ui);
                slider_center = resp.rect.center();
            },
        );
        out1.textures_delta.clear();

        let mut out2 = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 200.0))),
                events: vec![
                    egui::Event::PointerMoved(slider_center),
                    egui::Event::MouseWheel {
                        unit: egui::MouseWheelUnit::Point,
                        delta: vec2(0.0, 120.0),
                        phase: egui::TouchPhase::Move,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                ..Default::default()
            },
            |ui| {
                ShredderSlider::new(&mut val, 0.0..=10.0)
                    .width(240.0)
                    .show(ui);
            },
        );
        out2.textures_delta.clear();

        assert!(
            (val - 4.25).abs() < 1e-6,
            "scrolling over hovered slider changed value to {val}"
        );
    }
}
