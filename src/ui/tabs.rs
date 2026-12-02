use bevy_egui::egui::{self, CursorIcon, Pos2, Response, Sense, vec2};

use super::theme::{ShredderAccent, active_palette, icon_font, lerp_color, metrics, text_font};

/// Descriptor for a single tab inside [`ShredderTabBar`].
#[derive(Clone, Copy, Debug)]
pub struct ShredderTab<'a> {
    pub label: &'a str,
    pub icon: Option<&'a str>,
}

impl<'a> ShredderTab<'a> {
    pub const fn new(label: &'a str) -> Self {
        Self { label, icon: None }
    }

    pub const fn with_icon(icon: &'a str, label: &'a str) -> Self {
        Self {
            label,
            icon: Some(icon),
        }
    }
}

/// Wrapping capsule tab strip built in Shredder's borderless `#303030` + accent aesthetic.
pub struct ShredderTabBar<'a> {
    selected: &'a mut usize,
    tabs: &'a [ShredderTab<'a>],
    accent: ShredderAccent,
    height: f32,
}

impl<'a> ShredderTabBar<'a> {
    pub fn new(selected: &'a mut usize, tabs: &'a [ShredderTab<'a>]) -> Self {
        Self {
            selected,
            tabs,
            accent: ShredderAccent::Blue,
            height: 34.0,
        }
    }

    pub fn accent(mut self, accent: ShredderAccent) -> Self {
        self.accent = accent;
        self
    }

    pub fn height(mut self, height: f32) -> Self {
        self.height = height.max(26.0);
        self
    }

    pub fn show(self, ui: &mut egui::Ui) -> Response {
        let pal = active_palette(ui.ctx());
        let base_id = ui.next_auto_id().with("shredder_tab_bar");
        let font_sz = (self.height * 0.39).clamp(11.5, 15.0);
        let rounding = metrics::pill_radius(self.height);
        let mut changed = false;

        let inner = ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);

            for (idx, tab) in self.tabs.iter().enumerate() {
                let text_g = ui.painter().layout_no_wrap(
                    tab.label.to_owned(),
                    text_font(font_sz),
                    pal.text_primary,
                );
                let icon_g = tab.icon.map(|ic| {
                    ui.painter().layout_no_wrap(
                        ic.to_owned(),
                        icon_font(font_sz + 1.5),
                        pal.text_primary,
                    )
                });
                let icon_adv = icon_g.as_ref().map_or(0.0, |g| g.size().x + 7.0);
                let tab_w = (text_g.size().x + icon_adv + 28.0).max(self.height * 1.8);

                let (rect, resp) = ui.allocate_exact_size(vec2(tab_w, self.height), Sense::click());
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                }
                if resp.clicked() && *self.selected != idx {
                    *self.selected = idx;
                    changed = true;
                }

                let is_active = *self.selected == idx;
                let active_t = ui.ctx().animate_bool_with_time(
                    base_id.with(("tab", idx)),
                    is_active,
                    metrics::ANIM_DURATION,
                );

                if ui.is_rect_visible(rect) {
                    let idle_bg = if resp.hovered() {
                        pal.surface_hover
                    } else {
                        pal.surface
                    };
                    let accent_col = self.accent.color_in(&pal);
                    let bg = lerp_color(idle_bg, accent_col, active_t);

                    ui.painter().rect_filled(rect, rounding, bg);

                    let fg = if is_active {
                        self.accent.foreground_in(&pal)
                    } else if resp.hovered() {
                        pal.text_primary
                    } else {
                        pal.text_muted
                    };

                    let content_w = text_g.size().x + icon_adv;
                    let mut x = rect.center().x - content_w * 0.5;
                    if let Some(ig) = icon_g {
                        ui.painter().galley(
                            Pos2::new(x, rect.center().y - ig.size().y * 0.5),
                            ig,
                            fg,
                        );
                        x += icon_adv;
                    }
                    ui.painter().galley(
                        Pos2::new(x, rect.center().y - text_g.size().y * 0.5),
                        text_g,
                        fg,
                    );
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
