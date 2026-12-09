use bevy_egui::egui::{
    self, Color32, CornerRadius, CursorIcon, Frame, Id, Margin, Popup, Pos2, Rect, RectAlign,
    Response, Sense, Stroke, vec2,
};
use egui_phosphor::fill as icons;

use super::feedback::shredder_divider;
use super::theme::{
    ShredderAccent, active_palette, icon_font, lerp_color, metrics, text_font,
};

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
    enabled_options: Option<&'a [bool]>,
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
            enabled_options: None,
        }
    }

    pub fn option_enabled(mut self, mask: &'a [bool]) -> Self {
        self.enabled_options = Some(mask);
        self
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
                lerp_color(pal.text_primary, pal.accent_fg, hover_t)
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
                        let item_enabled = self
                            .enabled_options
                            .and_then(|m| m.get(idx).copied())
                            .unwrap_or(true);
                        let is_selected = *self.selected == idx;
                        let item_w = ui.available_width().max(self.width - 16.0);
                        let (item_rect, item_resp) = ui.allocate_exact_size(
                            vec2(item_w, self.height),
                            if item_enabled {
                                Sense::click()
                            } else {
                                Sense::hover()
                            },
                        );

                        if item_enabled && item_resp.hovered() {
                            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                        }

                        let highlight = item_enabled && (is_selected || item_resp.hovered());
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

                        let base_fg = if item_enabled {
                            pal.text_primary
                        } else {
                            pal.disabled_fg
                        };
                        let item_fg = lerp_color(base_fg, pal.accent_fg, row_t);
                        let label_galley = ui.painter().layout_no_wrap(
                            (*option).to_owned(),
                            text_font(font_sz),
                            item_fg,
                        );
                        let pos = Pos2::new(
                            item_rect.left() + 12.0,
                            item_rect.center().y - label_galley.size().y * 0.5,
                        );
                        ui.painter().galley(pos, label_galley, item_fg);

                        if item_enabled && item_resp.clicked() {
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

/// Single selectable row or separator inside a top-bar menu popup adhering to `UI_DESIGN_SPEC.txt`.
#[derive(Clone, Copy, Debug)]
pub enum ShredderMenuEntry<'a> {
    Action {
        id: &'a str,
        icon: &'a str,
        label: &'a str,
        shortcut: Option<&'a str>,
        active: bool,
        accent: ShredderAccent,
    },
    Divider,
}

impl<'a> ShredderMenuEntry<'a> {
    pub const fn action(id: &'a str, icon: &'a str, label: &'a str) -> Self {
        Self::Action {
            id,
            icon,
            label,
            shortcut: None,
            active: false,
            accent: ShredderAccent::Blue,
        }
    }

    pub const fn with_shortcut(mut self, shortcut: &'a str) -> Self {
        if let Self::Action {
            shortcut: ref mut s,
            ..
        } = self
        {
            *s = Some(shortcut);
        }
        self
    }

    pub const fn active(mut self, is_active: bool) -> Self {
        if let Self::Action {
            active: ref mut a, ..
        } = self
        {
            *a = is_active;
        }
        self
    }

    pub const fn danger(mut self) -> Self {
        if let Self::Action {
            accent: ref mut acc,
            ..
        } = self
        {
            *acc = ShredderAccent::Red;
        }
        self
    }
}

const MENU_FRAME_PAD: f32 = 8.0;
const MENU_ICON_CENTER_X: f32 = 20.0;
const MENU_LABEL_START_X: f32 = 38.0;
const MENU_RIGHT_PAD: f32 = 12.0;
const MENU_SHORTCUT_GAP: f32 = 28.0;

/// Computes the minimum popup width so the widest label + shortcut row never overlaps.
pub fn measure_menu_popup_width(
    ctx: &egui::Context,
    entries: &[ShredderMenuEntry<'_>],
    row_h: f32,
    min_width: f32,
) -> f32 {
    let pal = active_palette(ctx);
    let font_sz = (row_h * 0.40).clamp(11.5, 15.0);
    let sc_font_sz = (font_sz - 2.0).max(10.0);

    let max_item_w = ctx.fonts_mut(|fonts| {
        entries
            .iter()
            .filter_map(|entry| match *entry {
                ShredderMenuEntry::Action {
                    label, shortcut, ..
                } => {
                    let label_w = fonts
                        .layout_no_wrap(label.to_owned(), text_font(font_sz), pal.text_primary)
                        .size()
                        .x;
                    let sc_w = shortcut.map_or(0.0, |sc| {
                        MENU_SHORTCUT_GAP
                            + fonts
                                .layout_no_wrap(
                                    sc.to_owned(),
                                    text_font(sc_font_sz),
                                    pal.text_muted,
                                )
                                .size()
                                .x
                    });
                    Some((MENU_LABEL_START_X + label_w + sc_w + MENU_RIGHT_PAD).ceil())
                }
                ShredderMenuEntry::Divider => None,
            })
            .fold(0.0_f32, f32::max)
    });

    min_width.max(196.0).max(max_item_w + MENU_FRAME_PAD * 2.0)
}

/// Renders a borderless `14px`-radius menu popup anchored below `trigger_resp` (`gap` below
/// the trigger rect, `8px` inner padding, `34px` rows with `8px` corners, `4px` row gap).
/// Auto-widens beyond `min_width` if any row label + shortcut requires more space.
/// Returns the clicked action `id`, if any.
pub fn show_menu_popup<'a>(
    ctx: &egui::Context,
    trigger_resp: &Response,
    popup_salt: &str,
    entries: &[ShredderMenuEntry<'a>],
    min_width: f32,
    gap: f32,
) -> Option<&'a str> {
    let pal = active_palette(ctx);
    let popup_id = Id::new(("shredder_top_menu", popup_salt));
    let mut clicked_id: Option<&'a str> = None;

    let menu_frame = Frame::NONE
        .fill(pal.surface)
        .corner_radius(CornerRadius::from(metrics::MENU_RADIUS))
        .inner_margin(Margin::same(MENU_FRAME_PAD as i8))
        .stroke(Stroke::NONE);

    let row_h = metrics::DROPDOWN_HEIGHT;
    let font_sz = (row_h * 0.40).clamp(11.5, 15.0);
    let sc_font_sz = (font_sz - 2.0).max(10.0);
    let width = if Popup::is_id_open(ctx, popup_id) || trigger_resp.clicked() {
        measure_menu_popup_width(ctx, entries, row_h, min_width)
    } else {
        min_width.max(196.0)
    };

    Popup::menu(trigger_resp)
        .id(popup_id)
        .align(RectAlign::BOTTOM_START)
        .gap(gap.max(4.0))
        .width(width)
        .frame(menu_frame)
        .show(|ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            for (idx, entry) in entries.iter().enumerate() {
                match *entry {
                    ShredderMenuEntry::Divider => {
                        shredder_divider(ui);
                    }
                    ShredderMenuEntry::Action {
                        id,
                        icon,
                        label,
                        shortcut,
                        active,
                        accent,
                    } => {
                        let item_w = ui.available_width().max(width - MENU_FRAME_PAD * 2.0);
                        let (item_rect, item_resp) =
                            ui.allocate_exact_size(vec2(item_w, row_h), Sense::click());

                        if item_resp.hovered() {
                            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                        }

                        let row_t = ui.ctx().animate_bool_with_time(
                            popup_id.with(("menu_row", idx)),
                            item_resp.hovered(),
                            0.10,
                        );
                        let active_bg = accent.color_in(&pal);
                        let row_bg = lerp_color(Color32::TRANSPARENT, active_bg, row_t);
                        ui.painter().rect_filled(
                            item_rect,
                            CornerRadius::from(metrics::ITEM_RADIUS),
                            row_bg,
                        );

                        let fg = lerp_color(pal.text_primary, accent.foreground_in(&pal), row_t);
                        let icon_glyph = if active { icons::CHECK } else { icon };
                        let icon_col = if active && !item_resp.hovered() {
                            pal.accent_primary_hover
                        } else {
                            fg
                        };
                        let icon_galley = ui.painter().layout_no_wrap(
                            icon_glyph.to_owned(),
                            icon_font(font_sz + 1.5),
                            icon_col,
                        );
                        ui.painter().galley(
                            Pos2::new(
                                item_rect.left() + MENU_ICON_CENTER_X - icon_galley.size().x * 0.5,
                                item_rect.center().y - icon_galley.size().y * 0.5,
                            ),
                            icon_galley,
                            icon_col,
                        );

                        let label_galley = ui.painter().layout_no_wrap(
                            label.to_owned(),
                            text_font(font_sz),
                            fg,
                        );
                        ui.painter().galley(
                            Pos2::new(
                                item_rect.left() + MENU_LABEL_START_X,
                                item_rect.center().y - label_galley.size().y * 0.5,
                            ),
                            label_galley,
                            fg,
                        );

                        if let Some(sc) = shortcut {
                            let sc_col =
                                lerp_color(pal.text_muted, accent.foreground_in(&pal), row_t);
                            let sc_galley = ui.painter().layout_no_wrap(
                                sc.to_owned(),
                                text_font(sc_font_sz),
                                sc_col,
                            );
                            ui.painter().galley(
                                Pos2::new(
                                    item_rect.right() - MENU_RIGHT_PAD - sc_galley.size().x,
                                    item_rect.center().y - sc_galley.size().y * 0.5,
                                ),
                                sc_galley,
                                sc_col,
                            );
                        }

                        if item_resp.clicked() {
                            clicked_id = Some(id);
                            ui.close();
                        }
                    }
                }
            }
        });

    clicked_id
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::setup_shredder_ui;

    #[test]
    fn menu_popup_opens_and_draws_borderless_on_trigger_click() {
        let ctx = egui::Context::default();
        setup_shredder_ui(&ctx);

        let entries = [
            ShredderMenuEntry::action("new", icons::FILE, "New").with_shortcut("Ctrl+N"),
            ShredderMenuEntry::Divider,
            ShredderMenuEntry::action("exit", icons::X_CIRCLE, "Exit").danger(),
        ];

        let mut btn_center = Pos2::ZERO;
        let raw0 = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(600.0, 400.0))),
            ..Default::default()
        };
        let mut out0 = ctx.run_ui(raw0, |ui| {
            let r = ui.button("File");
            btn_center = r.rect.center();
            let _ = show_menu_popup(ui.ctx(), &r, "file_menu", &entries, 210.0, 8.0);
        });
        out0.textures_delta.clear();

        let raw1 = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(600.0, 400.0))),
            events: vec![
                egui::Event::PointerMoved(btn_center),
                egui::Event::PointerButton {
                    pos: btn_center,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: Default::default(),
                },
                egui::Event::PointerButton {
                    pos: btn_center,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: Default::default(),
                },
            ],
            ..Default::default()
        };
        let mut out1 = ctx.run_ui(raw1, |ui| {
            let r = ui.button("File");
            let _ = show_menu_popup(ui.ctx(), &r, "file_menu", &entries, 210.0, 8.0);
        });
        assert!(Popup::is_id_open(&ctx, Id::new(("shredder_top_menu", "file_menu"))));
        out1.textures_delta.clear();
    }

    #[test]
    fn menu_popup_widens_to_prevent_label_shortcut_overlap() {
        let ctx = egui::Context::default();
        setup_shredder_ui(&ctx);

        let entries = [ShredderMenuEntry::action(
            "reset_pivot",
            icons::FRAME_CORNERS,
            "Reset Camera Pivot",
        )
        .with_shortcut("Home")];

        let mut measured = 0.0;
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            measured = measure_menu_popup_width(
                ui.ctx(),
                &entries,
                metrics::DROPDOWN_HEIGHT,
                210.0,
            );
        });
        out.textures_delta.clear();
        assert!(
            measured > 230.0,
            "expected menu to expand beyond base min_width, got {measured}"
        );
    }
}
