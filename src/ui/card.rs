use bevy_egui::egui::{
    self, Align, Align2, Area, Color32, CornerRadius, Id, InnerResponse, Layout, Margin, Order,
    Pos2, Rect, Sense, Shape, TextureId, Vec2, epaint::RectShape, pos2, vec2,
};

use super::theme::{active_palette, metrics, text_font, vertical_gradient_shape};

/// Borderless gradient container panel (`#151515` -> `#101010`), optionally frosted with
/// a blurred backdrop texture and configurable opacity (`0.75` for viewport bars).
pub struct ShredderCard {
    id: Id,
    padding: Margin,
    corner_radius: CornerRadius,
    min_width: Option<f32>,
    max_width: Option<f32>,
    show_handle_pill: bool,
    collapsible: bool,
    title: Option<String>,
    centered_title: bool,
    blur_texture: Option<TextureId>,
    opacity: f32,
}

impl ShredderCard {
    pub fn new(id_source: impl egui::AsId) -> Self {
        Self {
            id: Id::new(id_source),
            padding: Margin::same(22),
            corner_radius: CornerRadius::from(metrics::CARD_RADIUS),
            min_width: None,
            max_width: None,
            show_handle_pill: false,
            collapsible: false,
            title: None,
            centered_title: false,
            blur_texture: None,
            opacity: 1.0,
        }
    }

    pub fn padding(mut self, padding: impl Into<Margin>) -> Self {
        self.padding = padding.into();
        self
    }

    pub fn corner_radius(mut self, radius: impl Into<CornerRadius>) -> Self {
        self.corner_radius = radius.into();
        self
    }

    pub fn min_width(mut self, width: f32) -> Self {
        self.min_width = Some(width);
        self
    }

    pub fn max_width(mut self, width: f32) -> Self {
        self.max_width = Some(width);
        self
    }

    /// Enables frosted glass backdrop (`75%` opacity over the live blurred 3D viewport).
    pub fn frosted(mut self, blur_texture: Option<TextureId>, opacity: f32) -> Self {
        self.blur_texture = blur_texture;
        self.opacity = opacity.clamp(0.0, 1.0);
        self
    }

    /// Shows the small horizontal pill in the top-right corner (`UI-Demo2` dialog bar).
    pub fn with_handle_pill(mut self, show: bool) -> Self {
        self.show_handle_pill = show;
        self
    }

    /// Enables clicking the top-right pill to collapse/expand the card body.
    pub fn collapsible(mut self, collapsible: bool) -> Self {
        self.collapsible = collapsible;
        if collapsible {
            self.show_handle_pill = true;
        }
        self
    }

    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn centered_title(mut self, centered: bool) -> Self {
        self.centered_title = centered;
        self
    }

    pub fn show<R>(
        self,
        ui: &mut egui::Ui,
        add_contents: impl FnOnce(&mut egui::Ui) -> R,
    ) -> InnerResponse<Option<R>> {
        let pal = active_palette(ui.ctx());
        let blur_idx = ui.painter().add(Shape::Noop);
        let bg_idx = ui.painter().add(Shape::Noop);

        let collapse_id = self.id.with("collapsed");
        let mut collapsed = if self.collapsible {
            ui.ctx()
                .data_mut(|d| d.get_temp::<bool>(collapse_id).unwrap_or(false))
        } else {
            false
        };

        let frame = egui::Frame::NONE.inner_margin(self.padding);
        let mut inner_ret: Option<R> = None;

        let mut frame_resp = frame.show(ui, |ui| {
            ui.with_layout(Layout::top_down(Align::Min), |ui| {
                if let Some(min_w) = self.min_width {
                    ui.set_min_width((min_w - self.padding.sum().x).max(1.0));
                }
                if let Some(max_w) = self.max_width {
                    ui.set_max_width((max_w - self.padding.sum().x).max(1.0));
                }

                if self.show_handle_pill || self.title.is_some() {
                    if self.show_handle_pill && self.title.is_none() {
                        ui.add_space(4.0);
                    }

                    if let Some(ref title) = self.title {
                        let layout = if self.centered_title {
                            Layout::top_down(Align::Center)
                        } else {
                            Layout::top_down(Align::Min)
                        };
                        ui.with_layout(layout, |ui| {
                            ui.label(
                                egui::RichText::new(title)
                                    .font(text_font(19.0))
                                    .color(pal.text_primary),
                            );
                        });
                        if !collapsed {
                            ui.add_space(10.0);
                        }
                    }
                }

                if !collapsed {
                    ui.push_id(self.id, |ui| {
                        inner_ret = Some(add_contents(ui));
                    });
                }
            });
        });

        let mut card_rect = frame_resp.response.rect;
        if let Some(min_w) = self.min_width
            && card_rect.width() < min_w
        {
            card_rect.max.x = card_rect.min.x + min_w;
        }

        let rounding = self.corner_radius;
        if let Some(blur_tex) = self.blur_texture {
            let vp = ui.ctx().viewport_rect();
            let vw = vp.width().max(1.0);
            let vh = vp.height().max(1.0);
            let uv = Rect::from_min_max(
                pos2(
                    ((card_rect.left() - vp.left()) / vw).clamp(0.0, 1.0),
                    ((card_rect.top() - vp.top()) / vh).clamp(0.0, 1.0),
                ),
                pos2(
                    ((card_rect.right() - vp.left()) / vw).clamp(0.0, 1.0),
                    ((card_rect.bottom() - vp.top()) / vh).clamp(0.0, 1.0),
                ),
            );
            ui.painter().set(
                blur_idx,
                Shape::Rect(RectShape::filled(card_rect, rounding, Color32::WHITE).with_texture(blur_tex, uv)),
            );
        }

        let alpha = (self.opacity * 255.0).round() as u8;
        let top_col = Color32::from_rgba_unmultiplied(pal.card_top.r(), pal.card_top.g(), pal.card_top.b(), alpha);
        let bot_col = Color32::from_rgba_unmultiplied(pal.card_bottom.r(), pal.card_bottom.g(), pal.card_bottom.b(), alpha);
        ui.painter().set(
            bg_idx,
            vertical_gradient_shape(ui.ctx(), card_rect, rounding, top_col, bot_col),
        );

        if self.show_handle_pill {
            let pill_size = vec2(26.0, 4.0);
            let pill_center = Pos2::new(card_rect.right() - 26.0, card_rect.top() + 16.0);
            let pill_rect = Rect::from_center_size(pill_center, pill_size);
            let hit_rect = pill_rect.expand2(vec2(8.0, 8.0));

            let pill_resp = ui.interact(
                hit_rect,
                self.id.with("handle_pill"),
                if self.collapsible {
                    Sense::click()
                } else {
                    Sense::hover()
                },
            );

            if self.collapsible && pill_resp.clicked() {
                collapsed = !collapsed;
                ui.ctx().data_mut(|d| d.insert_temp(collapse_id, collapsed));
            }

            let pill_color = if pill_resp.hovered() && self.collapsible {
                pal.accent_primary
            } else if collapsed {
                pal.text_muted
            } else {
                pal.text_primary
            };

            ui.painter().rect_filled(
                pill_rect,
                metrics::pill_radius(pill_size.y),
                pill_color,
            );
            frame_resp.response |= pill_resp;
        }

        InnerResponse::new(inner_ret, frame_resp.response)
    }
}

/// Borderless modal or floating dialogue box built on [`ShredderCard`].
pub struct ShredderDialog {
    id: Id,
    width: f32,
    title: Option<String>,
    centered_title: bool,
    show_handle_pill: bool,
    modal: bool,
}

impl ShredderDialog {
    pub fn new(id_source: impl egui::AsId) -> Self {
        Self {
            id: Id::new(id_source),
            width: 420.0,
            title: None,
            centered_title: true,
            show_handle_pill: true,
            modal: true,
        }
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn centered_title(mut self, centered: bool) -> Self {
        self.centered_title = centered;
        self
    }

    pub fn with_handle_pill(mut self, show: bool) -> Self {
        self.show_handle_pill = show;
        self
    }

    pub fn modal(mut self, modal: bool) -> Self {
        self.modal = modal;
        self
    }

    /// Shows the dialog centered on screen when `open` is true.
    pub fn show(
        self,
        ctx: &egui::Context,
        open: &mut bool,
        add_contents: impl FnOnce(&mut egui::Ui),
    ) {
        if !*open {
            return;
        }

        let pal = active_palette(ctx);
        let mut dismissed = false;

        if self.modal {
            let screen = ctx.viewport_rect();
            let backdrop_resp = Area::new(self.id.with("backdrop"))
                .order(Order::Middle)
                .fixed_pos(screen.min)
                .show(ctx, |ui| {
                    let (rect, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
                    ui.painter().rect_filled(rect, 0.0, pal.modal_backdrop);
                    resp
                })
                .inner;

            if backdrop_resp.clicked() || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                dismissed = true;
            }
        }

        Area::new(self.id.with("dialog"))
            .order(Order::Foreground)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                let mut card = ShredderCard::new(self.id.with("card"))
                    .min_width(self.width)
                    .max_width(self.width)
                    .padding(Margin::symmetric(28, 26))
                    .with_handle_pill(self.show_handle_pill)
                    .centered_title(self.centered_title);

                if let Some(title) = self.title {
                    card = card.title(title);
                }

                card.show(ui, |ui| {
                    add_contents(ui);
                });
            });

        if dismissed {
            *open = false;
        }
    }
}
