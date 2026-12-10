use bevy_egui::egui::{
    self, Align2, Area, Color32, CornerRadius, Margin, Order, Pos2, Rect, Response, Sense, Stroke,
    StrokeKind, vec2,
};

use super::theme::{
    ShredderAccent, active_palette, icon_font, metrics, text_font, vertical_gradient_shape,
};

/// `2px` linear divider adhering to the `2px border width for linear objects` rule.
pub fn shredder_divider(ui: &mut egui::Ui) {
    let pal = active_palette(ui.ctx());
    let w = ui.available_width().max(40.0);
    let (rect, _) = ui.allocate_exact_size(vec2(w, 10.0), Sense::hover());
    let y = rect.center().y;
    ui.painter().line_segment(
        [Pos2::new(rect.left(), y), Pos2::new(rect.right(), y)],
        Stroke::new(metrics::BORDER_WIDTH, pal.divider),
    );
}

/// Compact capsule badge / status chip using Shredder colors and optional `2px` linear outline.
pub struct ShredderBadge<'a> {
    label: &'a str,
    icon: Option<&'a str>,
    accent: ShredderAccent,
    outlined: bool,
}

impl<'a> ShredderBadge<'a> {
    pub fn new(label: &'a str) -> Self {
        Self {
            label,
            icon: None,
            accent: ShredderAccent::Blue,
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

    pub fn outlined(mut self, outlined: bool) -> Self {
        self.outlined = outlined;
        self
    }

    pub fn show(self, ui: &mut egui::Ui) -> Response {
        let pal = active_palette(ui.ctx());
        let h = 24.0;
        let font_sz = 11.5;
        let fg = if self.outlined {
            pal.text_primary
        } else {
            self.accent.foreground_in(&pal)
        };
        let text_g = ui
            .painter()
            .layout_no_wrap(self.label.to_owned(), text_font(font_sz), fg);
        let icon_g = self
            .icon
            .map(|ic| ui.painter().layout_no_wrap(ic.to_owned(), icon_font(font_sz + 1.0), fg));
        let icon_w = icon_g.as_ref().map_or(0.0, |g| g.size().x + 6.0);
        let w = text_g.size().x + icon_w + 20.0;

        let (rect, response) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
        if ui.is_rect_visible(rect) {
            let rounding = metrics::pill_radius(h);
            let painter = ui.painter();
            let accent_col = self.accent.color_in(&pal);

            if self.outlined {
                painter.rect_filled(rect, rounding, pal.surface);
                painter.rect_stroke(
                    rect,
                    rounding,
                    Stroke::new(metrics::BORDER_WIDTH, accent_col),
                    StrokeKind::Inside,
                );
            } else {
                painter.rect_filled(rect, rounding, accent_col);
            }

            let mut x = rect.left() + 10.0;
            if let Some(ig) = icon_g {
                painter.galley(Pos2::new(x, rect.center().y - ig.size().y * 0.5), ig, fg);
                x += icon_w;
            }
            painter.galley(
                Pos2::new(x, rect.center().y - text_g.size().y * 0.5),
                text_g,
                fg,
            );
        }

        response
    }
}

/// Lightweight borderless toast notification styled with the card gradient.
#[derive(Clone, Debug)]
pub struct ToastItem {
    pub message: String,
    pub accent: ShredderAccent,
    pub icon: &'static str,
    pub expires_at: f64,
}

#[derive(Default)]
pub struct ShredderToastQueue {
    items: Vec<ToastItem>,
}

impl ShredderToastQueue {
    pub fn push(
        &mut self,
        ctx: &egui::Context,
        icon: &'static str,
        message: impl Into<String>,
        accent: ShredderAccent,
    ) {
        let now = ctx.input(|i| i.time);
        self.items.push(ToastItem {
            message: message.into(),
            accent,
            icon,
            expires_at: now + 2.6,
        });
        if self.items.len() > 4 {
            self.items.remove(0);
        }
    }

    pub fn show(&mut self, ctx: &egui::Context) {
        let pal = active_palette(ctx);
        let now = ctx.input(|i| i.time);
        self.items.retain(|t| t.expires_at > now);
        if self.items.is_empty() {
            return;
        }
        ctx.request_repaint();

        let top_h = (ctx.viewport_rect().height() * 0.064).clamp(46.0, 58.0);
        Area::new("shredder_toasts".into())
            .order(Order::Foreground)
            .anchor(Align2::CENTER_TOP, vec2(0.0, top_h + 12.0))
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                for toast in &self.items {
                    let rem = ((toast.expires_at - now) as f32).clamp(0.0, 0.35) / 0.35;
                    let alpha = (rem * 255.0).round() as u8;
                    let frame = egui::Frame::NONE.inner_margin(Margin::symmetric(16, 11));
                    let bg_idx = ui.painter().add(egui::Shape::Noop);
                    let resp = frame
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 10.0;
                                let (dot_rect, _) =
                                    ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
                                let dot_col = toast.accent.color_in(&pal);
                                ui.painter().circle_filled(
                                    dot_rect.center(),
                                    5.0,
                                    Color32::from_rgba_unmultiplied(
                                        dot_col.r(),
                                        dot_col.g(),
                                        dot_col.b(),
                                        alpha,
                                    ),
                                );
                                let fg = Color32::from_rgba_unmultiplied(
                                    pal.text_primary.r(),
                                    pal.text_primary.g(),
                                    pal.text_primary.b(),
                                    alpha,
                                );
                                ui.label(
                                    egui::RichText::new(toast.icon)
                                        .font(icon_font(16.0))
                                        .color(fg),
                                );
                                ui.label(
                                    egui::RichText::new(&toast.message)
                                        .font(text_font(13.5))
                                        .color(fg),
                                );
                            });
                        })
                        .response;

                    let rect: Rect = resp.rect;
                    let top = Color32::from_rgba_unmultiplied(
                        pal.card_top.r(),
                        pal.card_top.g(),
                        pal.card_top.b(),
                        alpha,
                    );
                    let bot = Color32::from_rgba_unmultiplied(
                        pal.card_bottom.r(),
                        pal.card_bottom.g(),
                        pal.card_bottom.b(),
                        alpha,
                    );
                    ui.painter().set(
                        bg_idx,
                        vertical_gradient_shape(
                            ui.ctx(),
                            rect,
                            CornerRadius::from(14.0),
                            top,
                            bot,
                        ),
                    );
                }
            });
    }
}
