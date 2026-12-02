use bevy_egui::egui::{self, Pos2, Rect, Response, Sense, vec2};

use super::theme::{active_palette, ease_in_out_sine, lerp_color, lerp_f32, metrics};

/// Sleek horizontal progress/activity bar (`UI-Demo2.png`):
/// - Less height than the slider (`14px` default)
/// - `60% BR` (`0.30 * height`)
/// - Surface track with primary accent fill.
pub struct ShredderHorizontalLoader {
    progress: Option<f32>,
    width: Option<f32>,
    height: f32,
}

impl ShredderHorizontalLoader {
    pub fn determinate(progress: f32) -> Self {
        Self {
            progress: Some(progress.clamp(0.0, 1.0)),
            width: None,
            height: metrics::LOADER_HEIGHT,
        }
    }

    pub fn indeterminate() -> Self {
        Self {
            progress: None,
            width: None,
            height: metrics::LOADER_HEIGHT,
        }
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width.max(48.0));
        self
    }

    pub fn height(mut self, height: f32) -> Self {
        self.height = height.max(6.0);
        self
    }

    pub fn show(self, ui: &mut egui::Ui) -> Response {
        let pal = active_palette(ui.ctx());
        let width = self.width.unwrap_or_else(|| ui.available_width().max(80.0));
        let (rect, response) = ui.allocate_exact_size(vec2(width, self.height), Sense::hover());

        if !ui.is_rect_visible(rect) {
            return response;
        }

        let rounding = metrics::loader_radius(self.height);
        let painter = ui.painter();
        painter.rect_filled(rect, rounding, pal.surface);

        let fill_rect = match self.progress {
            Some(p) => {
                let p = p.clamp(0.0, 1.0);
                if p <= 0.0 {
                    None
                } else {
                    let fill_w = (rect.width() * p).max(self.height);
                    let max_x = (rect.left() + fill_w).min(rect.right());
                    Some(Rect::from_min_max(rect.min, Pos2::new(max_x, rect.bottom())))
                }
            }
            None => {
                ui.ctx().request_repaint();
                let time = ui.ctx().input(|i| i.time) as f32;
                let cycle = (time * 0.75).fract();
                let seg_w = rect.width() * 0.30;
                let left = lerp_f32(
                    rect.left() - seg_w * 0.4,
                    rect.right() - seg_w * 0.6,
                    ease_in_out_sine(cycle),
                );
                let clamped_l = left.max(rect.left());
                let clamped_r = (left + seg_w).min(rect.right());
                (clamped_r > clamped_l).then(|| {
                    Rect::from_min_max(
                        Pos2::new(clamped_l, rect.top()),
                        Pos2::new(clamped_r, rect.bottom()),
                    )
                })
            }
        };

        if let Some(fill) = fill_rect {
            painter
                .with_clip_rect(rect)
                .rect_filled(fill, rounding, pal.accent_primary);
        }

        response
    }
}

/// Circular pulse loader (`UI-Demo2.png`) smoothly cycling color between primary accent and primary foreground.
pub struct ShredderPulseLoader {
    diameter: f32,
    period_secs: f32,
    active: bool,
}

impl ShredderPulseLoader {
    pub fn new() -> Self {
        Self {
            diameter: 42.0,
            period_secs: 1.4,
            active: true,
        }
    }

    pub fn diameter(mut self, diameter: f32) -> Self {
        self.diameter = diameter.max(12.0);
        self
    }

    pub fn period_secs(mut self, period: f32) -> Self {
        self.period_secs = period.max(0.2);
        self
    }

    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    pub fn show(self, ui: &mut egui::Ui) -> Response {
        let pal = active_palette(ui.ctx());
        let (rect, response) =
            ui.allocate_exact_size(vec2(self.diameter, self.diameter), Sense::hover());

        if !ui.is_rect_visible(rect) {
            return response;
        }

        let phase = if self.active {
            ui.ctx().request_repaint();
            let t = ui.ctx().input(|i| i.time) as f32;
            0.5 * (1.0 - (std::f32::consts::TAU * t / self.period_secs).cos())
        } else {
            0.0
        };

        let color = lerp_color(pal.accent_primary, pal.text_primary, phase);
        let radius = self.diameter * 0.5 * lerp_f32(0.92, 1.0, phase);
        ui.painter().circle_filled(rect.center(), radius, color);

        response
    }
}

impl Default for ShredderPulseLoader {
    fn default() -> Self {
        Self::new()
    }
}
