use bevy::{app::AppExit, math::CompassOctant, prelude::*};
use bevy_egui::{
    EguiContexts, EguiTextureHandle, EguiUserTextures,
    egui::{
        self, Color32, CornerRadius, CursorIcon, Margin, Pos2, Rect, Sense, Shape, TextureId,
        epaint::RectShape, pos2, vec2,
    },
};
use egui_phosphor::fill as icons;

use crate::backdrop_blur::BlurBackdropTarget;
use crate::svg::rasterize_svg_to_image;
use crate::ui::{
    ExpandMode, ShredderAccent, ShredderButton, ShredderThemeState, active_palette,
    apply_theme_mode, metrics, theme::vertical_gradient_shape,
};
use crate::view_cube::render_view_cube_panel;
use crate::viewport::{ViewportCameraState, ViewportInputGate};

const LOGO_SVG: &str = include_str!("../assets/logos/ShredderLogo.svg");
const LOGO_TEXT_SVG: &str = include_str!("../assets/logos/ShredderLogoText.svg");

pub struct ShredderAppUiPlugin;

impl Plugin for ShredderAppUiPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<WindowChromeState>()
            .add_systems(Startup, setup_brand_textures)
            .add_systems(Update, handle_borderless_window_resize);
    }
}

#[derive(Resource, Default)]
pub struct WindowChromeState {
    pub maximized: bool,
}

#[derive(Resource)]
pub struct BrandTextures {
    pub logo_handle: Handle<Image>,
    pub logo_id: TextureId,
    pub logo_aspect: f32,
    pub text_handle: Handle<Image>,
    pub text_id: TextureId,
    pub text_aspect: f32,
}

fn setup_brand_textures(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    mut egui_user_textures: ResMut<EguiUserTextures>,
) {
    let (logo_img, logo_aspect) = rasterize_svg_to_image(LOGO_SVG, 192);
    let logo_handle = images.add(logo_img);
    let logo_id = egui_user_textures.add_image(EguiTextureHandle::Strong(logo_handle.clone()));

    let (text_img, text_aspect) = rasterize_svg_to_image(LOGO_TEXT_SVG, 128);
    let text_handle = images.add(text_img);
    let text_id = egui_user_textures.add_image(EguiTextureHandle::Strong(text_handle.clone()));

    commands.insert_resource(BrandTextures {
        logo_handle,
        logo_id,
        logo_aspect,
        text_handle,
        text_id,
        text_aspect,
    });
}

/// Enables native edge/corner drag-resizing on the borderless window.
fn handle_borderless_window_resize(
    mut window: Single<&mut Window>,
    chrome: Res<WindowChromeState>,
    mouse: Res<ButtonInput<MouseButton>>,
) {
    if chrome.maximized {
        return;
    }
    let Some(cursor) = window.cursor_position() else {
        return;
    };
    let w = window.width();
    let h = window.height();
    let border = 6.0;

    let left = cursor.x <= border;
    let right = cursor.x >= w - border;
    let top = cursor.y <= border;
    let bottom = cursor.y >= h - border;

    let octant = match (left, right, top, bottom) {
        (true, false, true, false) => Some(CompassOctant::NorthWest),
        (false, true, true, false) => Some(CompassOctant::NorthEast),
        (true, false, false, true) => Some(CompassOctant::SouthWest),
        (false, true, false, true) => Some(CompassOctant::SouthEast),
        (true, false, false, false) => Some(CompassOctant::West),
        (false, true, false, false) => Some(CompassOctant::East),
        (false, false, true, false) => Some(CompassOctant::North),
        (false, false, false, true) => Some(CompassOctant::South),
        _ => None,
    };

    if let Some(dir) = octant
        && mouse.just_pressed(MouseButton::Left)
    {
        window.start_drag_resize(dir);
    }
}

/// Renders the opaque top bar, frosted 75% / 50-blur side & bottom docks, and top View Cube.
pub fn viewport_ui_system(
    mut contexts: EguiContexts,
    mut window: Single<&mut Window>,
    mut chrome: ResMut<WindowChromeState>,
    mut theme: ResMut<ShredderThemeState>,
    brand: Option<Res<BrandTextures>>,
    blur_target: Option<Res<BlurBackdropTarget>>,
    mut cam_state: ResMut<ViewportCameraState>,
    mut gate: ResMut<ViewportInputGate>,
    mut app_exit: MessageWriter<AppExit>,
) -> Result {
    let ctx = contexts.ctx_mut()?;
    apply_theme_mode(ctx, theme.light_mode);
    let pal = active_palette(ctx);
    let vp = ctx.viewport_rect();
    let vp_w = vp.width().max(320.0);
    let vp_h = vp.height().max(240.0);

    let blur_tex = blur_target.as_ref().map(|b| b.egui_tex_id);
    let margin = (vp_w.min(vp_h) * 0.014).clamp(8.0, 18.0);
    let top_h = (vp_h * 0.064).clamp(46.0, 58.0);

    let mut ui_rects: Vec<Rect> = Vec::with_capacity(5);

    // -------------------------------------------------------------------------
    // 1. TOP BAR (100% opaque, borderless, rounded bottom corners)
    // -------------------------------------------------------------------------
    let top_rect = Rect::from_min_size(vp.min, vec2(vp_w, top_h));
    ui_rects.push(top_rect);

    egui::Area::new("shredder_top_bar".into())
        .order(egui::Order::Middle)
        .fixed_pos(top_rect.min)
        .show(ctx, |ui| {
            let rounding = CornerRadius {
                nw: 0,
                ne: 0,
                sw: 60,
                se: 60,
            };
            ui.painter().add(vertical_gradient_shape(
                ctx,
                top_rect,
                rounding,
                pal.card_top,
                pal.card_bottom,
            ));

            let btn_h = (top_h * 0.66).clamp(30.0, 38.0);
            let btn_spacing = (btn_h * 1.24).max(36.0);
            let right_pad = margin + 4.0;
            let controls_reserve = btn_h * 4.0 + btn_spacing * 3.0 + right_pad + 36.0;
            let drag_w = (vp_w - controls_reserve).max(40.0);
            let drag_rect = Rect::from_min_size(
                Pos2::new(top_rect.left() + 6.0, top_rect.top() + 6.0),
                vec2(drag_w, top_h - 6.0),
            );
            let drag_resp = ui.interact(
                drag_rect,
                egui::Id::new("top_bar_window_drag"),
                Sense::click_and_drag(),
            );
            if drag_resp.drag_started() {
                window.start_drag_move();
            }
            if drag_resp.double_clicked() {
                chrome.maximized = !chrome.maximized;
                window.set_maximized(chrome.maximized);
            }

            ui.allocate_ui_with_layout(
                top_rect.size(),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.add_space(margin + 6.0);
                    if let Some(ref b) = brand {
                        let logo_h = (top_h * 0.50).clamp(20.0, 29.0);
                        let logo_w = logo_h * b.logo_aspect;
                        ui.add(
                            egui::Image::new((b.logo_id, vec2(logo_w, logo_h)))
                                .tint(pal.text_primary),
                        );

                        let text_h = (top_h * 0.30).clamp(13.0, 18.0);
                        let text_w = text_h * b.text_aspect;
                        let left_space = vp_w - controls_reserve - (margin + 6.0) - logo_w - 14.0;
                        if vp_w >= 640.0 && left_space >= text_w + 16.0 {
                            ui.add_space(10.0);
                            ui.add(
                                egui::Image::new((b.text_id, vec2(text_w, text_h)))
                                    .tint(pal.text_primary),
                            );
                        }
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add_space(right_pad);
                        ui.spacing_mut().item_spacing.x = btn_spacing;

                        if ShredderButton::new(icons::X_CIRCLE, "Close")
                            .accent(ShredderAccent::Red)
                            .height(btn_h)
                            .expand_mode(ExpandMode::FromCenter)
                            .clamp_right(true)
                            .show(ui)
                            .clicked()
                        {
                            app_exit.write(AppExit::Success);
                        }

                        let max_label = if chrome.maximized { "Restore" } else { "Maximize" };
                        if ShredderButton::new(icons::SQUARE, max_label)
                            .accent(ShredderAccent::Blue)
                            .height(btn_h)
                            .expand_mode(ExpandMode::FromCenter)
                            .show(ui)
                            .clicked()
                        {
                            chrome.maximized = !chrome.maximized;
                            window.set_maximized(chrome.maximized);
                        }

                        if ShredderButton::new("—", "Minimize")
                            .accent(ShredderAccent::Blue)
                            .height(btn_h)
                            .expand_mode(ExpandMode::FromCenter)
                            .show(ui)
                            .clicked()
                        {
                            window.set_minimized(true);
                        }

                        let (theme_icon, theme_label) = if theme.light_mode {
                            (icons::MOON, "Dark")
                        } else {
                            (icons::SUN, "Light")
                        };
                        if ShredderButton::new(theme_icon, theme_label)
                            .accent(ShredderAccent::Blue)
                            .height(btn_h)
                            .expand_mode(ExpandMode::FromCenter)
                            .show(ui)
                            .clicked()
                        {
                            theme.light_mode = !theme.light_mode;
                        }
                    });
                },
            );
        });

    // -------------------------------------------------------------------------
    // 2. DOCKED SIDE BARS, CIRCULAR VIEW CUBE & FLOATING BOTTOM BAR (75% / 50 blur)
    // -------------------------------------------------------------------------
    let show_side_bars = vp_w >= 540.0;
    let side_w = if show_side_bars {
        (vp_w * 0.175).clamp(144.0, 260.0)
    } else {
        0.0
    };

    // Left bar: docked flush against the left edge (flat left corners, 60px right corners)
    let mut left_edge = vp.left() + margin;
    if show_side_bars {
        let left_rect = Rect::from_min_max(
            pos2(vp.left(), top_h + margin),
            pos2(vp.left() + side_w, vp.bottom() - margin),
        );
        left_edge = left_rect.right();
        let hit_left = Rect::from_min_max(
            pos2(left_rect.left() + 6.0, left_rect.top()),
            pos2(left_rect.right(), left_rect.bottom()),
        );
        ui_rects.push(hit_left);
        draw_frosted_bar(
            ctx,
            "shredder_left_bar",
            left_rect,
            CornerRadius {
                nw: 0,
                ne: 60,
                sw: 0,
                se: 60,
            },
            blur_tex,
        );
    }

    // Circular View Cube card above the right bar
    let vc_d = (vp_w * 0.175).clamp(200.0, 240.0);
    let vc_right = if show_side_bars && side_w > vc_d + margin {
        vp.right() - (side_w - vc_d) * 0.5
    } else {
        vp.right() - margin
    };
    let vc_rect = render_view_cube_panel(
        ctx,
        pos2(vc_right, top_h + margin),
        vc_d,
        blur_tex,
        &mut cam_state,
        &mut gate,
    );

    // Right bar: docked flush against the right edge below the View Cube circle (60px left corners)
    let mut right_edge = vp.right() - margin;
    if show_side_bars {
        let right_top = vc_rect.bottom() + margin;
        let right_bottom = vp.bottom() - margin;
        if right_bottom - right_top >= 110.0 {
            let right_rect = Rect::from_min_max(
                pos2(vp.right() - side_w, right_top),
                pos2(vp.right(), right_bottom),
            );
            right_edge = right_rect.left();
            let hit_right = Rect::from_min_max(
                pos2(right_rect.left(), right_rect.top()),
                pos2(right_rect.right() - 6.0, right_rect.bottom()),
            );
            ui_rects.push(hit_right);
            draw_frosted_bar(
                ctx,
                "shredder_right_bar",
                right_rect,
                CornerRadius {
                    nw: 60,
                    ne: 0,
                    sw: 60,
                    se: 0,
                },
                blur_tex,
            );
        }
    }

    // Bottom capsule bar centered safely in the open span between Left and Right bars
    let open_span = (right_edge - left_edge - margin * 2.0).max(120.0);
    let bottom_w = open_span.min((vp_w * 0.44).clamp(180.0, 560.0));
    let bottom_h = (vp_h * 0.068).clamp(40.0, 56.0);
    if vp_h - top_h > bottom_h + margin * 3.0 {
        let center_x = (left_edge + right_edge) * 0.5;
        let bottom_rect = Rect::from_min_max(
            pos2(center_x - bottom_w * 0.5, vp.bottom() - margin - bottom_h),
            pos2(center_x + bottom_w * 0.5, vp.bottom() - margin),
        );
        ui_rects.push(bottom_rect);
        draw_frosted_bar(
            ctx,
            "shredder_bottom_bar",
            bottom_rect,
            metrics::pill_radius(bottom_h),
            blur_tex,
        );
    }

    // Update viewport navigation gate + border resize cursors
    let ptr = ctx.pointer_hover_pos();
    let vc_r = vc_rect.width() * 0.5;
    let over_vc_circle = ptr.is_some_and(|p| (p - vc_rect.center()).length_sq() <= vc_r * vc_r);
    gate.pointer_over_ui = ctx.is_pointer_over_egui()
        || over_vc_circle
        || ptr.is_some_and(|p| ui_rects.iter().any(|r| r.contains(p)));

    if !chrome.maximized
        && let Some(p) = ptr
    {
        let edge = 6.0;
        let l = p.x <= vp.left() + edge;
        let r = p.x >= vp.right() - edge;
        let t = p.y <= vp.top() + edge;
        let b = p.y >= vp.bottom() - edge;
        let cursor = match (l, r, t, b) {
            (true, false, true, false) | (false, true, false, true) => {
                Some(CursorIcon::ResizeNwSe)
            }
            (false, true, true, false) | (true, false, false, true) => {
                Some(CursorIcon::ResizeNeSw)
            }
            (true, false, false, false) | (false, true, false, false) => {
                Some(CursorIcon::ResizeHorizontal)
            }
            (false, false, true, false) | (false, false, false, true) => {
                Some(CursorIcon::ResizeVertical)
            }
            _ => None,
        };
        if let Some(c) = cursor {
            ctx.set_cursor_icon(c);
        }
    }

    let _ = Margin::ZERO;
    Ok(())
}

fn draw_frosted_bar(
    ctx: &egui::Context,
    id: &str,
    rect: Rect,
    rounding: CornerRadius,
    blur_tex: Option<TextureId>,
) {
    let pal = active_palette(ctx);
    egui::Area::new(egui::Id::new(id))
        .order(egui::Order::Background)
        .fixed_pos(rect.min)
        .show(ctx, |ui| {
            let (allocated, _) = ui.allocate_exact_size(rect.size(), Sense::hover());
            if let Some(tex) = blur_tex {
                let vp = ctx.viewport_rect();
                let vw = vp.width().max(1.0);
                let vh = vp.height().max(1.0);
                let uv = Rect::from_min_max(
                    pos2(
                        ((allocated.left() - vp.left()) / vw).clamp(0.0, 1.0),
                        ((allocated.top() - vp.top()) / vh).clamp(0.0, 1.0),
                    ),
                    pos2(
                        ((allocated.right() - vp.left()) / vw).clamp(0.0, 1.0),
                        ((allocated.bottom() - vp.top()) / vh).clamp(0.0, 1.0),
                    ),
                );
                ui.painter().add(Shape::Rect(
                    RectShape::filled(allocated, rounding, Color32::WHITE).with_texture(tex, uv),
                ));
            }

            let alpha = (0.75_f32 * 255.0).round() as u8;
            let top = Color32::from_rgba_unmultiplied(pal.card_top.r(), pal.card_top.g(), pal.card_top.b(), alpha);
            let bot = Color32::from_rgba_unmultiplied(pal.card_bottom.r(), pal.card_bottom.g(), pal.card_bottom.b(), alpha);
            ui.painter()
                .add(vertical_gradient_shape(ctx, allocated, rounding, top, bot));
        });
}
