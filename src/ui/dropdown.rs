use bevy_egui::egui::{
    self, Color32, CornerRadius, CursorIcon, Frame, Margin, Popup, Pos2, Rect, RectAlign,
    Response, Sense, Stroke, vec2,
};
use egui_phosphor::fill as icons;

use super::theme::{active_palette, icon_font, lerp_color, metrics, text_font};

/// Placement of the dropdown option menu relative to its trigger button.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DropdownPlacement {
    #[default]
    Below,
    /// Places popup menu to the right (matching the `SHOWN` callout in `UI-Demo2.png`).
    Right,
}

/// Borderless interactive dropdown menu matching `UI-Demo2.png`:
/// - Trigger: `#303030` rounded squircle (`9px` radius), fills `#0054A5` on hover, swaps icon to caret when open.
/// - Popup: `#303030` borderless rounded container (`14px` radius), `#0054A5` item highlight on hover/selection.
pub struct ShredderDropdown<'a> {
    id_source: &'a str,
    selected: &'a mut usize,
    options: &'a [&'a str],
    prefix: Option<&'a str>,
    width: f32,
    height: f32,
    placement: DropdownPlacement,
    enabled: bool,
}

impl<'a> ShredderDropdown<'a> {
    pub fn new(id_source: &'a str, selected: &'a mut usize, options: &'a [&'a str]) -> Self {
        Self {
            id_source,
            selected,
            options,
            prefix: None,
            width: 140.0,
            height: metrics::DROPDOWN_HEIGHT,
            placement: DropdownPlacement::Below,
            enabled: true,
        }
    }

    pub fn label_override(mut self, label: &'a str) -> Self {
        self.prefix = Some(label);
        self
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = width.max(96.0);
        self
    }

    pub fn height(mut self, height: f32) -> Self {
        self.height = height.max(26.0);
        self
    }

    pub fn placement(mut self, placement: DropdownPlacement) -> Self {
        self.placement = placement;
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn show(self, ui: &mut egui::Ui) -> Response {
        let pal = active_palette(ui.ctx());
        let popup_id = ui.make_persistent_id(("shredder_dropdown", self.id_source));
        let is_open = self.enabled && Popup::is_id_open(ui.ctx(), popup_id);

        let font_sz = (self.height * 0.41).clamp(11.5, 16.0);
        let display_text = self
            .prefix
            .or_else(|| self.options.get(*self.selected).copied())
            .unwrap_or("Options");

        let (rect, mut response) = ui.allocate_exact_size(
            vec2(self.width, self.height),
            if self.enabled {
                Sense::click()
            } else {
                Sense::hover()
            },
        );

        if self.enabled && response.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }

        let hover_t = ui.ctx().animate_bool_with_time(
            response.id.with("hover"),
            self.enabled && response.hovered(),
            metrics::ANIM_DURATION,
        );

        if ui.is_rect_visible(rect) {
            let rounding = CornerRadius::from(metrics::SQUIRCLE_RADIUS);
            let bg = if !self.enabled {
                pal.surface_disabled
            } else {
                lerp_color(pal.surface, pal.accent_primary, hover_t)
            };

            let painter = ui.painter();
            painter.rect_filled(rect, rounding, bg);

            let fg = if self.enabled {
                pal.text_primary
            } else {
                pal.disabled_fg
            };

            let icon_glyph = if is_open {
                match self.placement {
                    DropdownPlacement::Right => icons::CARET_LEFT,
                    DropdownPlacement::Below => icons::CARET_UP,
                }
            } else {
                icons::EQUALS
            };

            let icon_galley =
                painter.layout_no_wrap(icon_glyph.to_owned(), icon_font(font_sz + 1.0), fg);
            let max_text_w = (rect.width() - icon_galley.size().x - 32.0).max(20.0);
            let text_galley =
                painter.layout_no_wrap(display_text.to_owned(), text_font(font_sz), fg);

            let text_pos = Pos2::new(rect.left() + 14.0, rect.center().y - text_galley.size().y * 0.5);
            let text_clip = Rect::from_min_max(
                rect.min,
                Pos2::new(rect.left() + 14.0 + max_text_w, rect.bottom()),
            );
            painter.with_clip_rect(text_clip).galley(text_pos, text_galley, fg);

            let icon_pos = Pos2::new(
                rect.right() - 12.0 - icon_galley.size().x,
                rect.center().y - icon_galley.size().y * 0.5,
            );
            painter.galley(icon_pos, icon_galley, fg);
        }

        if self.enabled && !self.options.is_empty() {
            let align = match self.placement {
                DropdownPlacement::Below => RectAlign::BOTTOM_START,
                DropdownPlacement::Right => RectAlign::RIGHT_START,
            };

            let menu_frame = Frame::NONE
                .fill(pal.surface)
                .corner_radius(CornerRadius::from(metrics::MENU_RADIUS))
                .inner_margin(Margin::same(8))
                .stroke(Stroke::NONE);

            Popup::menu(&response)
                .id(popup_id)
                .align(align)
                .gap(8.0)
                .width(self.width.max(128.0))
                .frame(menu_frame)
                .show(|ui| {
                    ui.spacing_mut().item_spacing.y = 4.0;
                    for (idx, option) in self.options.iter().enumerate() {
                        let is_selected = *self.selected == idx;
                        let item_w = ui.available_width().max(self.width - 16.0);
                        let (item_rect, item_resp) =
                            ui.allocate_exact_size(vec2(item_w, self.height), Sense::click());

                        if item_resp.hovered() {
                            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                        }

                        let highlight = is_selected || item_resp.hovered();
                        let row_t = ui.ctx().animate_bool_with_time(
                            popup_id.with(("row", idx)),
                            highlight,
                            0.10,
                        );
                        let row_bg = lerp_color(Color32::TRANSPARENT, pal.accent_primary, row_t);
                        ui.painter().rect_filled(
                            item_rect,
                            CornerRadius::from(metrics::ITEM_RADIUS),
                            row_bg,
                        );

                        let label_galley = ui.painter().layout_no_wrap(
                            (*option).to_owned(),
                            text_font(font_sz),
                            pal.text_primary,
                        );
                        let pos = Pos2::new(
                            item_rect.left() + 12.0,
                            item_rect.center().y - label_galley.size().y * 0.5,
                        );
                        ui.painter().galley(pos, label_galley, pal.text_primary);

                        if item_resp.clicked() {
                            if *self.selected != idx {
                                *self.selected = idx;
                                response.mark_changed();
                            }
                            ui.close();
                        }
                    }
                });
        }

        response
    }
}
