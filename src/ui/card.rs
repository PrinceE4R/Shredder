use bevy_egui::egui::{
    self, Align, Align2, Area, Color32, CornerRadius, Id, InnerResponse, Layout, Margin, Order,
    Rect, Sense, Shape, TextureId, Vec2, epaint::RectShape, pos2,
};

use super::theme::{ShredderPalette, active_palette, metrics, text_font, vertical_gradient_shape};

const MODAL_BLUR_TEX_KEY: &str = "shredder_global_modal_blur_tex";

/// Publishes the current frame's blurred viewport backdrop texture so modal dialogs
/// (`ShredderDialog`, History Tree, etc.) render a frosted blur backdrop instead of dark dimming.
pub fn set_modal_blur_texture(ctx: &egui::Context, tex: Option<TextureId>) {
    ctx.data_mut(|d| {
        let id = Id::new(MODAL_BLUR_TEX_KEY);
        if let Some(t) = tex {
            d.insert_temp(id, t);
        } else {
            d.remove_temp::<TextureId>(id);
        }
    });
}

/// Retrieves the current frame's blurred viewport backdrop texture, if available.
pub fn modal_blur_texture(ctx: &egui::Context) -> Option<TextureId> {
    ctx.data(|d| d.get_temp::<TextureId>(Id::new(MODAL_BLUR_TEX_KEY)))
}

/// Paints an airy frosted-blur backdrop over `rect` using the live blurred viewport texture
/// plus a very light translucent tint (never heavy dark dimming).
pub fn paint_frosted_modal_backdrop(ui: &egui::Ui, rect: Rect, pal: &ShredderPalette) {
    let vp = ui.ctx().viewport_rect();
    let is_light = pal.canvas_bg.r() > 128;
    if let Some(blur_tex) = modal_blur_texture(ui.ctx()) {
        let vw = vp.width().max(1.0);
        let vh = vp.height().max(1.0);
        let uv = Rect::from_min_max(
            pos2(
                ((rect.left() - vp.left()) / vw).clamp(0.0, 1.0),
                ((rect.top() - vp.top()) / vh).clamp(0.0, 1.0),
            ),
            pos2(
                ((rect.right() - vp.left()) / vw).clamp(0.0, 1.0),
                ((rect.bottom() - vp.top()) / vh).clamp(0.0, 1.0),
            ),
        );
        ui.painter().add(Shape::Rect(
            RectShape::filled(rect, CornerRadius::ZERO, Color32::WHITE).with_texture(blur_tex, uv),
        ));
        // Very light frosted tint veil for legibility without dark dimming
        let tint = if is_light {
            Color32::from_rgba_unmultiplied(245, 247, 252, 54)
        } else {
            Color32::from_rgba_unmultiplied(20, 22, 26, 46)
        };
        ui.painter().rect_filled(rect, CornerRadius::ZERO, tint);
    } else {
        let fallback_tint = if is_light {
            Color32::from_rgba_unmultiplied(238, 241, 246, 92)
        } else {
            Color32::from_rgba_unmultiplied(18, 20, 24, 72)
        };
        ui.painter()
            .rect_filled(rect, CornerRadius::ZERO, fallback_tint);
    }
}

/// Borderless gradient container panel (`#151515` -> `#101010`), optionally frosted with
/// a blurred backdrop texture and configurable opacity (`0.75` for viewport bars).
pub struct ShredderCard {
    id: Id,
    padding: Margin,
    corner_radius: CornerRadius,
    min_width: Option<f32>,
    max_width: Option<f32>,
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

    pub fn frosted(mut self, blur_texture: Option<TextureId>, opacity: f32) -> Self {
        self.blur_texture = blur_texture;
        self.opacity = opacity.clamp(0.0, 1.0);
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

        let frame = egui::Frame::NONE.inner_margin(self.padding);
        let mut inner_ret: Option<R> = None;

        let frame_resp = frame.show(ui, |ui| {
            ui.with_layout(Layout::top_down(Align::Min), |ui| {
                if let Some(min_w) = self.min_width {
                    ui.set_min_width((min_w - self.padding.sum().x).max(1.0));
                }
                if let Some(max_w) = self.max_width {
                    ui.set_max_width((max_w - self.padding.sum().x).max(1.0));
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
                    ui.add_space(10.0);
                }

                ui.push_id(self.id, |ui| {
                    inner_ret = Some(add_contents(ui));
                });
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

        InnerResponse::new(inner_ret, frame_resp.response)
    }
}

/// Borderless modal or floating dialogue box built on [`ShredderCard`].
pub struct ShredderDialog {
    id: Id,
    width: f32,
    title: Option<String>,
    centered_title: bool,
    modal: bool,
}

impl ShredderDialog {
    pub fn new(id_source: impl egui::AsId) -> Self {
        Self {
            id: Id::new(id_source),
            width: 420.0,
            title: None,
            centered_title: true,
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
                    paint_frosted_modal_backdrop(ui, rect, &pal);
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
