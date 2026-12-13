use bevy_egui::egui::{
    self, Color32, CornerRadius, CursorIcon, Pos2, Rect, Response, Sense, Stroke, vec2,
};
use egui_phosphor::fill as icons;

use super::theme::{
    ShredderAccent, active_palette, icon_font, lerp_color, lerp_f32, metrics, text_font,
};

/// Checkbox matching `UI-Demo2.png`:
/// - Unchecked: `#303030` rounded square with `2px` white circle ring inside + bold label.
/// - Checked: secondary accent rounded square with check-circle inside + bold label.
pub struct ShredderCheckbox<'a> {
    checked: &'a mut bool,
    label: &'a str,
    enabled: bool,
    box_size: f32,
}

impl<'a> ShredderCheckbox<'a> {
    pub fn new(checked: &'a mut bool, label: &'a str) -> Self {
        Self {
            checked,
            label,
            enabled: true,
            box_size: metrics::CHECKBOX_BOX_SIZE,
        }
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn box_size(mut self, size: f32) -> Self {
        self.box_size = size.max(16.0);
        self
    }

    pub fn show(self, ui: &mut egui::Ui) -> Response {
        let pal = active_palette(ui.ctx());
        let font_sz = (self.box_size * 0.72).clamp(12.0, 16.0);
        let fg = if self.enabled {
            pal.text_primary
        } else {
            pal.disabled_fg
        };
        let label_galley =
            ui.painter()
                .layout_no_wrap(self.label.to_owned(), text_font(font_sz), fg);
        let gap = 10.0;
        let total_w = self.box_size + gap + label_galley.size().x;
        let total_h = self.box_size.max(label_galley.size().y);

        let (rect, mut response) = ui.allocate_exact_size(
            vec2(total_w, total_h),
            if self.enabled {
                Sense::click()
            } else {
                Sense::hover()
            },
        );

        if self.enabled && response.clicked() {
            *self.checked = !*self.checked;
            response.mark_changed();
        }

        if self.enabled && response.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }

        let t = ui
            .ctx()
            .animate_bool_with_time(response.id, *self.checked, metrics::ANIM_DURATION);

        if ui.is_rect_visible(rect) {
            let box_rect = Rect::from_min_size(
                Pos2::new(rect.left(), rect.center().y - self.box_size * 0.5),
                vec2(self.box_size, self.box_size),
            );
            let rounding = CornerRadius::from(metrics::CHECKBOX_RADIUS);

            let idle_bg = if !self.enabled {
                pal.surface_disabled
            } else if response.hovered() {
                pal.surface_hover
            } else {
                pal.surface
            };
            let checked_bg = if self.enabled {
                pal.accent_secondary
            } else {
                pal.surface_disabled
            };
            let bg = lerp_color(idle_bg, checked_bg, t);

            let painter = ui.painter();
            painter.rect_filled(box_rect, rounding, bg);

            let circle_r = self.box_size * 0.25;
            if t < 0.99 {
                let ring_col = Color32::from_rgba_unmultiplied(
                    fg.r(),
                    fg.g(),
                    fg.b(),
                    ((1.0 - t) * 255.0) as u8,
                );
                painter.circle_stroke(
                    box_rect.center(),
                    circle_r,
                    Stroke::new(metrics::BORDER_WIDTH, ring_col),
                );
            }

            if t > 0.05 {
                let icon_base = if self.enabled { pal.accent_fg } else { fg };
                let icon_col = Color32::from_rgba_unmultiplied(
                    icon_base.r(),
                    icon_base.g(),
                    icon_base.b(),
                    (t * 255.0) as u8,
                );
                let ic = painter.layout_no_wrap(
                    icons::CHECK_CIRCLE.to_owned(),
                    icon_font(self.box_size * 0.72),
                    icon_col,
                );
                let ink_center = if ic.mesh_bounds.is_positive() {
                    ic.mesh_bounds.center()
                } else {
                    ic.rect.center()
                };
                painter.galley(box_rect.center() - ink_center.to_vec2(), ic, icon_col);
            }

            let text_pos = Pos2::new(
                box_rect.right() + gap,
                rect.center().y - label_galley.size().y * 0.5,
            );
            painter.galley(text_pos, label_galley, fg);
        }

        response
    }
}

/// Capsule radio option group matching `UI-Demo2.png`:
/// - Unselected: `#303030` capsule pill with `2px` hollow circle + label.
/// - Selected: secondary accent capsule pill with solid dot + label.
pub struct ShredderRadioGroup<'a> {
    selected: &'a mut usize,
    options: &'a [&'a str],
    pill_height: f32,
    horizontal: bool,
    enabled: bool,
}

impl<'a> ShredderRadioGroup<'a> {
    pub fn new(selected: &'a mut usize, options: &'a [&'a str]) -> Self {
        Self {
            selected,
            options,
            pill_height: metrics::RADIO_HEIGHT,
            horizontal: false,
            enabled: true,
        }
    }

    pub fn pill_height(mut self, height: f32) -> Self {
        self.pill_height = height.max(22.0);
        self
    }

    pub fn horizontal(mut self, horizontal: bool) -> Self {
        self.horizontal = horizontal;
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn show(mut self, ui: &mut egui::Ui) -> Response {
        let mut changed = false;
        let inner = if self.horizontal {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                for (idx, label) in self.options.iter().enumerate() {
                    if self.draw_pill(ui, idx, label).changed() {
                        changed = true;
                    }
                }
            })
        } else {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                for (idx, label) in self.options.iter().enumerate() {
                    if self.draw_pill(ui, idx, label).changed() {
                        changed = true;
                    }
                }
            })
        };

        let mut resp = inner.response;
        if changed {
            resp.mark_changed();
        }
        resp
    }

    fn draw_pill(&mut self, ui: &mut egui::Ui, idx: usize, label: &str) -> Response {
        let pal = active_palette(ui.ctx());
        let h = self.pill_height;
        let font_sz = (h * 0.48).clamp(11.5, 15.0);
        let fg = if self.enabled {
            pal.text_primary
        } else {
            pal.disabled_fg
        };
        let label_galley = ui
            .painter()
            .layout_no_wrap(label.to_owned(), text_font(font_sz), fg);

        let left_pad = 10.0;
        let circle_d = h * 0.44;
        let gap = 9.0;
        let right_pad = 14.0;
        let pill_w = (left_pad + circle_d + gap + label_galley.size().x + right_pad).max(h * 1.9);

        let (rect, mut response) = ui.allocate_exact_size(
            vec2(pill_w, h),
            if self.enabled {
                Sense::click()
            } else {
                Sense::hover()
            },
        );

        let is_selected = *self.selected == idx;
        if self.enabled && response.clicked() && !is_selected {
            *self.selected = idx;
            response.mark_changed();
        }

        if self.enabled && response.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }

        let sel_t = ui.ctx().animate_bool_with_time(
            response.id.with("sel"),
            *self.selected == idx,
            metrics::ANIM_DURATION,
        );

        if ui.is_rect_visible(rect) {
            let rounding = metrics::pill_radius(h);
            let idle_bg = if !self.enabled {
                pal.surface_disabled
            } else if response.hovered() {
                pal.surface_hover
            } else {
                pal.surface
            };
            let active_bg = if self.enabled {
                pal.accent_secondary
            } else {
                pal.surface_disabled
            };
            let bg = lerp_color(idle_bg, active_bg, sel_t);

            let painter = ui.painter();
            painter.rect_filled(rect, rounding, bg);

            let circle_center = Pos2::new(rect.left() + left_pad + circle_d * 0.5, rect.center().y);
            let ring_r = circle_d * 0.5;
            if sel_t < 0.99 {
                let stroke_col = Color32::from_rgba_unmultiplied(
                    fg.r(),
                    fg.g(),
                    fg.b(),
                    ((1.0 - sel_t) * 255.0) as u8,
                );
                painter.circle_stroke(
                    circle_center,
                    ring_r,
                    Stroke::new(metrics::BORDER_WIDTH, stroke_col),
                );
            }
            let pill_fg = if self.enabled {
                lerp_color(fg, pal.accent_fg, sel_t)
            } else {
                fg
            };
            if sel_t > 0.02 {
                let dot_r = ring_r * lerp_f32(0.2, 0.92, sel_t);
                let dot_col = Color32::from_rgba_unmultiplied(
                    pill_fg.r(),
                    pill_fg.g(),
                    pill_fg.b(),
                    (sel_t * 255.0) as u8,
                );
                painter.circle_filled(circle_center, dot_r, dot_col);
            }

            let text_pos = Pos2::new(
                circle_center.x + ring_r + gap,
                rect.center().y - label_galley.size().y * 0.5,
            );
            painter.galley(text_pos, label_galley, pill_fg);
        }

        response
    }
}

/// Complementary segmented mode selector in Shredder's capsule + accent pill aesthetic.
pub struct ShredderSegmentedControl<'a> {
    selected: &'a mut usize,
    options: &'a [&'a str],
    accent: ShredderAccent,
    height: f32,
    width: Option<f32>,
}

impl<'a> ShredderSegmentedControl<'a> {
    pub fn new(selected: &'a mut usize, options: &'a [&'a str]) -> Self {
        Self {
            selected,
            options,
            accent: ShredderAccent::Blue,
            height: 32.0,
            width: None,
        }
    }

    pub fn accent(mut self, accent: ShredderAccent) -> Self {
        self.accent = accent;
        self
    }

    pub fn height(mut self, height: f32) -> Self {
        self.height = height.max(24.0);
        self
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width.max(40.0));
        self
    }

    pub fn show(self, ui: &mut egui::Ui) -> Response {
        let pal = active_palette(ui.ctx());
        let id = ui.next_auto_id().with("shredder_segmented");
        let count = self.options.len().max(1);
        let font_sz = (self.height * 0.40).clamp(11.0, 15.0);

        let mut max_lbl_w = 44.0_f32;
        for opt in self.options {
            let g =
                ui.painter()
                    .layout_no_wrap((*opt).to_owned(), text_font(font_sz), pal.text_primary);
            max_lbl_w = max_lbl_w.max(g.size().x + 24.0);
        }

        let inset = 3.0;
        let (total_w, seg_w) = if let Some(w) = self.width {
            let tw = w.max(inset * 2.0 + count as f32 * 24.0);
            (tw, (tw - inset * 2.0) / count as f32)
        } else {
            let sw = max_lbl_w;
            (sw * count as f32 + inset * 2.0, sw)
        };

        let (outer_rect, mut response) =
            ui.allocate_exact_size(vec2(total_w, self.height), Sense::hover());

        ui.painter()
            .rect_filled(outer_rect, metrics::pill_radius(self.height), pal.surface);

        let anim_idx = ui.ctx().animate_value_with_time(
            id.with("indicator"),
            (*self.selected).min(count - 1) as f32,
            metrics::ANIM_DURATION,
        );

        let inner_h = self.height - inset * 2.0;
        let indicator_x = outer_rect.left() + inset + anim_idx * seg_w;
        let indicator_rect = Rect::from_min_size(
            Pos2::new(indicator_x, outer_rect.top() + inset),
            vec2(seg_w, inner_h),
        );
        ui.painter().rect_filled(
            indicator_rect,
            metrics::pill_radius(inner_h),
            self.accent.color_in(&pal),
        );

        for (idx, opt) in self.options.iter().enumerate() {
            let seg_rect = Rect::from_min_size(
                Pos2::new(
                    outer_rect.left() + inset + idx as f32 * seg_w,
                    outer_rect.top() + inset,
                ),
                vec2(seg_w, inner_h),
            );
            let seg_resp = ui.interact(seg_rect, id.with(("seg", idx)), Sense::click());
            if seg_resp.hovered() {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }
            if seg_resp.clicked() && *self.selected != idx {
                *self.selected = idx;
                response.mark_changed();
            }

            let text_col = if *self.selected == idx {
                self.accent.foreground_in(&pal)
            } else if seg_resp.hovered() {
                pal.text_primary
            } else {
                pal.text_muted
            };
            let g = ui
                .painter()
                .layout_no_wrap((*opt).to_owned(), text_font(font_sz), text_col);
            let pos = Pos2::new(
                seg_rect.center().x - g.size().x * 0.5,
                seg_rect.center().y - g.size().y * 0.5,
            );
            ui.painter().galley(pos, g, text_col);
        }

        response
    }
}

/// Borderless topology/item list box matching the `"Selected"` panel in the `EXTRUSION` dialog.
pub struct ShredderSelectionBox<'a> {
    label: Option<&'a str>,
    items: &'a mut Vec<String>,
    active_index: &'a mut Option<usize>,
    width: Option<f32>,
    min_height: f32,
    removable: bool,
}

impl<'a> ShredderSelectionBox<'a> {
    pub fn new(items: &'a mut Vec<String>, active_index: &'a mut Option<usize>) -> Self {
        Self {
            label: None,
            items,
            active_index,
            width: None,
            min_height: 112.0,
            removable: true,
        }
    }

    pub fn label(mut self, label: &'a str) -> Self {
        self.label = Some(label);
        self
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = Some(width.max(140.0));
        self
    }

    pub fn min_height(mut self, height: f32) -> Self {
        self.min_height = height.max(60.0);
        self
    }

    pub fn removable(mut self, removable: bool) -> Self {
        self.removable = removable;
        self
    }

    pub fn show(self, ui: &mut egui::Ui) -> Response {
        let pal = active_palette(ui.ctx());
        let mut changed = false;

        let inner = ui.vertical(|ui| {
            if let Some(lbl) = self.label {
                ui.label(
                    egui::RichText::new(lbl)
                        .font(text_font(13.5))
                        .color(pal.text_muted),
                );
                ui.add_space(4.0);
            }

            let box_w = self.width.unwrap_or_else(|| ui.available_width().max(160.0));
            let row_h = 30.0;
            let content_h = (self.items.len() as f32 * (row_h + 4.0) + 20.0).max(self.min_height);
            let (box_rect, _) = ui.allocate_exact_size(vec2(box_w, content_h), Sense::hover());

            let painter = ui.painter();
            painter.rect_filled(box_rect, CornerRadius::from(16.0), pal.surface);

            if self.items.is_empty() {
                let empty_g = painter.layout_no_wrap(
                    "No entities selected".to_owned(),
                    text_font(13.0),
                    pal.text_subtle,
                );
                let pos = Pos2::new(box_rect.left() + 16.0, box_rect.top() + 16.0);
                painter.galley(pos, empty_g, pal.text_subtle);
            } else {
                let mut remove_idx: Option<usize> = None;
                let base_id = ui.next_auto_id().with("sel_box");

                for (idx, item) in self.items.iter().enumerate() {
                    let row_rect = Rect::from_min_size(
                        Pos2::new(
                            box_rect.left() + 10.0,
                            box_rect.top() + 10.0 + idx as f32 * (row_h + 4.0),
                        ),
                        vec2(box_w - 20.0, row_h),
                    );

                    let is_active = *self.active_index == Some(idx);
                    let row_resp =
                        ui.interact(row_rect, base_id.with(("row", idx)), Sense::click());
                    if row_resp.hovered() {
                        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                    }

                    let row_bg = if is_active {
                        pal.accent_primary
                    } else if row_resp.hovered() {
                        pal.surface_hover
                    } else {
                        Color32::TRANSPARENT
                    };

                    if row_bg != Color32::TRANSPARENT {
                        ui.painter().rect_filled(
                            row_rect,
                            CornerRadius::from(metrics::ITEM_RADIUS),
                            row_bg,
                        );
                    }

                    let item_fg = if is_active {
                        pal.accent_fg
                    } else {
                        pal.text_primary
                    };
                    let g = ui
                        .painter()
                        .layout_no_wrap(item.clone(), text_font(13.5), item_fg);
                    let text_pos = Pos2::new(
                        row_rect.left() + 10.0,
                        row_rect.center().y - g.size().y * 0.5,
                    );
                    ui.painter().galley(text_pos, g, item_fg);

                    if self.removable {
                        let rm_rect = Rect::from_center_size(
                            Pos2::new(row_rect.right() - 14.0, row_rect.center().y),
                            vec2(20.0, 20.0),
                        );
                        let rm_resp =
                            ui.interact(rm_rect, base_id.with(("rm", idx)), Sense::click());
                        if rm_resp.hovered() {
                            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                        }
                        if is_active || row_resp.hovered() || rm_resp.hovered() {
                            let rm_col = if rm_resp.hovered() {
                                pal.accent_red
                            } else if is_active {
                                pal.accent_fg
                            } else {
                                pal.text_muted
                            };
                            let xg = ui.painter().layout_no_wrap(
                                icons::X.to_owned(),
                                icon_font(12.0),
                                rm_col,
                            );
                            ui.painter().galley(
                                Pos2::new(
                                    rm_rect.center().x - xg.size().x * 0.5,
                                    rm_rect.center().y - xg.size().y * 0.5,
                                ),
                                xg,
                                rm_col,
                            );
                        }
                        if rm_resp.clicked() {
                            remove_idx = Some(idx);
                        } else if row_resp.clicked() {
                            *self.active_index = if is_active { None } else { Some(idx) };
                            changed = true;
                        }
                    } else if row_resp.clicked() {
                        *self.active_index = if is_active { None } else { Some(idx) };
                        changed = true;
                    }
                }

                if let Some(rm) = remove_idx {
                    self.items.remove(rm);
                    *self.active_index = match *self.active_index {
                        Some(a) if a == rm => None,
                        Some(a) if a > rm => Some(a - 1),
                        other => other,
                    };
                    changed = true;
                }
            }
        });

        let mut resp = inner.response;
        if changed {
            resp.mark_changed();
        }
        resp
    }
}
