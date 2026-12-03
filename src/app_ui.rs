use bevy::{app::AppExit, math::CompassOctant, prelude::*};
use bevy_egui::{
    EguiContexts, EguiTextureHandle, EguiUserTextures,
    egui::{
        self, Color32, CornerRadius, CursorIcon, Id, Popup, Pos2, Rect, Sense, Shape, TextureId,
        epaint::RectShape, pos2, vec2,
    },
};
use egui_phosphor::fill as icons;

use crate::backdrop_blur::BlurBackdropTarget;
use crate::svg::rasterize_svg_to_image;
use crate::ui::{
    ColorPickerOutcome, ExpandMode, GlobalColorPickerState, ShredderAccent, ShredderButton,
    ShredderDialog, ShredderMenuEntry, ShredderThemeState, ShredderToastQueue, active_palette,
    apply_theme_state, metrics, palette, save_theme_settings, show_global_color_picker_dialog,
    show_menu_popup, text_font, theme::vertical_gradient_shape,
};
use crate::view_cube::render_viewport_toolbar;
use crate::viewport::{ViewPreset, ViewportCameraState, ViewportDisplayState, ViewportInputGate};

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
    pub show_controls_help: bool,
    pub color_picker: GlobalColorPickerState,
    pub workspace_mode: usize,
    pub toasts: ShredderToastQueue,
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

/// Renders the opaque top bar, viewport toolbar strip, and frosted 75% / 50-blur side & bottom docks.
pub fn viewport_ui_system(
    mut contexts: EguiContexts,
    mut window: Single<&mut Window>,
    mut chrome: ResMut<WindowChromeState>,
    mut theme: ResMut<ShredderThemeState>,
    brand: Option<Res<BrandTextures>>,
    blur_target: Option<Res<BlurBackdropTarget>>,
    mut cam_state: ResMut<ViewportCameraState>,
    mut display_state: ResMut<ViewportDisplayState>,
    mut gate: ResMut<ViewportInputGate>,
    mut app_exit: MessageWriter<AppExit>,
) -> Result {
    let ctx = contexts.ctx_mut()?;
    apply_theme_state(ctx, &theme);
    let pal = active_palette(ctx);
    let vp = ctx.viewport_rect();
    let vp_w = vp.width().max(320.0);
    let vp_h = vp.height().max(240.0);

    let blur_tex = blur_target.as_ref().map(|b| b.egui_tex_id);
    let margin = (vp_w.min(vp_h) * 0.014).clamp(8.0, 18.0);
    let top_h = (vp_h * 0.064).clamp(46.0, 58.0);
    let btn_h = (top_h * 0.62).clamp(30.0, 36.0);
    let btn_spacing = (btn_h * 1.56).max(48.0);
    let left_pad = margin + 6.0;
    let right_pad = margin + 4.0;

    let mut ui_rects: Vec<Rect> = Vec::with_capacity(6);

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

            let expand_half = btn_h * 0.625;
            let controls_reserve =
                btn_h * 6.0 + btn_spacing * 5.0 + right_pad + expand_half + 14.0;
            let mut left_cluster_end_x = top_rect.left() + left_pad;

            ui.allocate_ui_with_layout(
                top_rect.size(),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.add_space(left_pad);
                    let mut logo_end_x = ui.cursor().left();
                    if let Some(ref b) = brand {
                        let logo_h = (top_h * 0.50).clamp(20.0, 29.0);
                        let logo_w = logo_h * b.logo_aspect;
                        let logo_resp = ui.add(
                            egui::Image::new((b.logo_id, vec2(logo_w, logo_h)))
                                .tint(pal.text_primary),
                        );
                        logo_end_x = logo_resp.rect.right();

                        let text_h = (top_h * 0.30).clamp(13.0, 18.0);
                        let text_w = text_h * b.text_aspect;
                        let left_space = vp_w - controls_reserve - left_pad - logo_w - 14.0;
                        if vp_w >= 640.0 && left_space >= text_w + 16.0 {
                            ui.add_space(10.0);
                            let text_resp = ui.add(
                                egui::Image::new((b.text_id, vec2(text_w, text_h)))
                                    .tint(pal.text_primary),
                            );
                            logo_end_x = text_resp.rect.right();
                        }
                    }

                    let menu_gap_from_logo = (btn_h * 0.80).max(24.0);
                    let menus_w = menu_gap_from_logo
                        + btn_h * 4.0
                        + btn_spacing * 3.0
                        + expand_half
                        + 14.0;
                    let avail_before_right = vp.right() - controls_reserve - logo_end_x;
                    if avail_before_right >= menus_w {
                        ui.add_space(menu_gap_from_logo);
                        left_cluster_end_x = render_top_bar_menus(
                            ui,
                            top_rect.bottom(),
                            btn_h,
                            btn_spacing,
                            &mut cam_state,
                            &mut theme,
                            &mut chrome,
                            &mut app_exit,
                        );
                    } else {
                        left_cluster_end_x = logo_end_x + 14.0;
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
                            let _ = save_theme_settings(&theme);
                        }

                        if ShredderButton::new(icons::PALETTE, "Accented")
                            .accent(ShredderAccent::Blue)
                            .active(theme.accented_mode)
                            .height(btn_h)
                            .expand_mode(ExpandMode::FromCenter)
                            .tooltip("Toggle Tonal Accented Theme")
                            .show(ui)
                            .clicked()
                        {
                            theme.accented_mode = !theme.accented_mode;
                            let _ = save_theme_settings(&theme);
                        }

                        if ShredderButton::new(icons::EYEDROPPER, "Color")
                            .accent(ShredderAccent::Blue)
                            .height(btn_h)
                            .expand_mode(ExpandMode::FromCenter)
                            .selected(chrome.color_picker.open)
                            .tooltip("Primary Theme Color")
                            .show(ui)
                            .clicked()
                        {
                            if chrome.color_picker.open {
                                theme.primary_color = chrome.color_picker.original_color;
                                chrome.color_picker.open = false;
                            } else {
                                chrome.color_picker.open_with(theme.primary_color);
                            }
                        }
                    });
                },
            );

            let drag_end_x = vp.right() - controls_reserve;
            if drag_end_x > left_cluster_end_x + 24.0 {
                let drag_rect = Rect::from_min_max(
                    Pos2::new(left_cluster_end_x, top_rect.top() + 6.0),
                    Pos2::new(drag_end_x, top_rect.bottom()),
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
            }
        });

    // -------------------------------------------------------------------------
    // 2. VIEWPORT TOOLBAR STRIP & DOCKED SIDE/BOTTOM BARS (75% / 50 blur)
    // -------------------------------------------------------------------------
    let cube_d = (vp_h * 0.098).clamp(72.0, 90.0);
    let strip_top = top_h + (margin * 0.85).max(8.0);
    let [mode_rect, right_controls_rect] = render_viewport_toolbar(
        ctx,
        pos2(vp.left(), strip_top),
        vp_w,
        left_pad,
        right_pad,
        cube_d,
        btn_h,
        btn_spacing,
        &mut chrome.workspace_mode,
        &mut cam_state,
        &mut display_state,
        &mut gate,
    );
    ui_rects.push(mode_rect);
    ui_rects.push(right_controls_rect);

    let strip_bottom = right_controls_rect.bottom().max(mode_rect.bottom());
    let dock_top = strip_bottom + margin;
    let dock_bottom = vp.bottom() - margin;
    let show_side_bars = vp_w >= 540.0 && dock_bottom - dock_top >= 110.0;
    let side_w = if show_side_bars {
        (vp_w * 0.175).clamp(144.0, 260.0)
    } else {
        0.0
    };

    // Left bar: docked flush against the left edge below the toolbar strip (60px right corners)
    let mut left_edge = vp.left() + margin;
    if show_side_bars {
        let left_rect = Rect::from_min_max(
            pos2(vp.left(), dock_top),
            pos2(vp.left() + side_w, dock_bottom),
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

    // Right bar: docked flush against the right edge aligned with the left bar (60px left corners)
    let mut right_edge = vp.right() - margin;
    if show_side_bars {
        let right_rect = Rect::from_min_max(
            pos2(vp.right() - side_w, dock_top),
            pos2(vp.right(), dock_bottom),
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
    gate.pointer_over_ui = ctx.is_pointer_over_egui()
        || Popup::is_any_open(ctx)
        || chrome.color_picker.open
        || chrome.show_controls_help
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

    render_navigation_help_dialog(ctx, &mut chrome);
    match show_global_color_picker_dialog(
        ctx,
        &mut chrome.color_picker,
        &mut theme.primary_color,
        palette::ACCENT_BLUE,
        "Primary Theme Color",
    ) {
        ColorPickerOutcome::Applied => {
            let _ = save_theme_settings(&theme);
            chrome.toasts.push(
                ctx,
                icons::EYEDROPPER,
                "Primary theme color saved",
                ShredderAccent::Green,
            );
        }
        ColorPickerOutcome::Cancelled | ColorPickerOutcome::None => {}
    }
    chrome.toasts.show(ctx);
    Ok(())
}

fn render_top_bar_menus(
    ui: &mut egui::Ui,
    top_bar_bottom: f32,
    btn_h: f32,
    btn_spacing: f32,
    cam_state: &mut ViewportCameraState,
    theme: &mut ShredderThemeState,
    chrome: &mut WindowChromeState,
    app_exit: &mut MessageWriter<AppExit>,
) -> f32 {
    let ctx = ui.ctx().clone();
    let prev_spacing = ui.spacing().item_spacing.x;
    ui.spacing_mut().item_spacing.x = btn_spacing;
    let popup_gap = |r: &egui::Response| (top_bar_bottom - r.rect.bottom()).max(0.0) + 8.0;

    let file_open = Popup::is_id_open(&ctx, Id::new(("shredder_top_menu", "file")));
    let file_resp = ShredderButton::new(icons::FILE, "File")
        .accent(ShredderAccent::Blue)
        .height(btn_h)
        .expand_mode(ExpandMode::FromCenter)
        .selected(file_open)
        .show(ui);
    let file_entries = [
        ShredderMenuEntry::action("new", icons::PLUS, "New Scene").with_shortcut("Ctrl+N"),
        ShredderMenuEntry::action("open", icons::FOLDER_OPEN, "Open...").with_shortcut("Ctrl+O"),
        ShredderMenuEntry::action("save", icons::FLOPPY_DISK, "Save").with_shortcut("Ctrl+S"),
        ShredderMenuEntry::action("export", icons::EXPORT, "Export...").with_shortcut("Ctrl+E"),
        ShredderMenuEntry::Divider,
        ShredderMenuEntry::action("exit", icons::X_CIRCLE, "Exit")
            .with_shortcut("Alt+F4")
            .danger(),
    ];
    if let Some(action) = show_menu_popup(
        &ctx,
        &file_resp,
        "file",
        &file_entries,
        208.0,
        popup_gap(&file_resp),
    ) {
        match action {
            "new" => {
                cam_state.frame_cube();
                chrome.toasts.push(&ctx, icons::FILE, "New workspace ready", ShredderAccent::Blue);
            }
            "open" => {
                chrome.toasts.push(&ctx, icons::FOLDER_OPEN, "Open dialog coming soon", ShredderAccent::Blue);
            }
            "save" => {
                chrome.toasts.push(&ctx, icons::FLOPPY_DISK, "Scene saved", ShredderAccent::Green);
            }
            "export" => {
                chrome.toasts.push(&ctx, icons::EXPORT, "Export pipeline coming soon", ShredderAccent::Blue);
            }
            "exit" => {
                app_exit.write(AppExit::Success);
            }
            _ => {}
        }
    }

    let edit_open = Popup::is_id_open(&ctx, Id::new(("shredder_top_menu", "edit")));
    let edit_resp = ShredderButton::new(icons::ERASER, "Edit")
        .accent(ShredderAccent::Blue)
        .height(btn_h)
        .expand_mode(ExpandMode::FromCenter)
        .selected(edit_open)
        .show(ui);
    let edit_entries = [
        ShredderMenuEntry::action("undo", icons::ARROW_COUNTER_CLOCKWISE, "Undo")
            .with_shortcut("Ctrl+Z"),
        ShredderMenuEntry::action("redo", icons::ARROW_CLOCKWISE, "Redo")
            .with_shortcut("Ctrl+Y"),
        ShredderMenuEntry::Divider,
        ShredderMenuEntry::action("reset_pivot", icons::FRAME_CORNERS, "Reset Camera Pivot")
            .with_shortcut("Home"),
        ShredderMenuEntry::action("center_origin", icons::CUBE_FOCUS, "Center Origin"),
    ];
    if let Some(action) = show_menu_popup(
        &ctx,
        &edit_resp,
        "edit",
        &edit_entries,
        208.0,
        popup_gap(&edit_resp),
    ) {
        match action {
            "undo" => {
                chrome.toasts.push(&ctx, icons::ARROW_COUNTER_CLOCKWISE, "Nothing to undo", ShredderAccent::Blue);
            }
            "redo" => {
                chrome.toasts.push(&ctx, icons::ARROW_CLOCKWISE, "Nothing to redo", ShredderAccent::Blue);
            }
            "reset_pivot" => cam_state.frame_cube(),
            "center_origin" => cam_state.target_pivot = Vec3::ZERO,
            _ => {}
        }
    }

    let view_open = Popup::is_id_open(&ctx, Id::new(("shredder_top_menu", "view")));
    let view_resp = ShredderButton::new(icons::EYE, "View")
        .accent(ShredderAccent::Blue)
        .height(btn_h)
        .expand_mode(ExpandMode::FromCenter)
        .selected(view_open)
        .show(ui);
    let view_entries = [
        ShredderMenuEntry::action("toggle_proj", icons::CUBE, "Orthographic Mode")
            .with_shortcut("5")
            .active(cam_state.orthographic),
        ShredderMenuEntry::action("frame_cube", icons::FRAME_CORNERS, "Frame Cube")
            .with_shortcut("Home"),
        ShredderMenuEntry::Divider,
        ShredderMenuEntry::action("view_front", icons::CUBE_FOCUS, "Front View")
            .with_shortcut("1"),
        ShredderMenuEntry::action("view_right", icons::CUBE_FOCUS, "Right View")
            .with_shortcut("3"),
        ShredderMenuEntry::action("view_top", icons::CUBE_FOCUS, "Top View")
            .with_shortcut("7"),
        ShredderMenuEntry::Divider,
        ShredderMenuEntry::action("roll_ccw", icons::ARROW_COUNTER_CLOCKWISE, "Rotate 90° CCW"),
        ShredderMenuEntry::action("roll_cw", icons::ARROW_CLOCKWISE, "Rotate 90° CW"),
        ShredderMenuEntry::action("flip_view", icons::EYE, "Flip Opposite Side"),
        ShredderMenuEntry::Divider,
        ShredderMenuEntry::action(
            "toggle_theme",
            if theme.light_mode { icons::MOON } else { icons::SUN },
            if theme.light_mode { "Switch to Dark Mode" } else { "Switch to Light Mode" },
        ),
        ShredderMenuEntry::action("toggle_accented", icons::PALETTE, "Accented Theme")
            .active(theme.accented_mode),
    ];
    if let Some(action) = show_menu_popup(
        &ctx,
        &view_resp,
        "view",
        &view_entries,
        208.0,
        popup_gap(&view_resp),
    ) {
        match action {
            "toggle_proj" => cam_state.orthographic = !cam_state.orthographic,
            "frame_cube" => cam_state.frame_cube(),
            "view_front" => cam_state.snap_to(ViewPreset::Front),
            "view_right" => cam_state.snap_to(ViewPreset::Right),
            "view_top" => cam_state.snap_to(ViewPreset::Top),
            "roll_ccw" => cam_state.rotate_roll_90(false),
            "roll_cw" => cam_state.rotate_roll_90(true),
            "flip_view" => cam_state.flip_opposite(),
            "toggle_theme" => {
                theme.light_mode = !theme.light_mode;
                let _ = save_theme_settings(theme);
            }
            "toggle_accented" => {
                theme.accented_mode = !theme.accented_mode;
                let _ = save_theme_settings(theme);
            }
            _ => {}
        }
    }

    let help_open = Popup::is_id_open(&ctx, Id::new(("shredder_top_menu", "help")));
    let help_resp = ShredderButton::new(icons::QUESTION, "Help")
        .accent(ShredderAccent::Blue)
        .height(btn_h)
        .expand_mode(ExpandMode::FromCenter)
        .selected(help_open)
        .show(ui);
    let help_entries = [
        ShredderMenuEntry::action("nav_controls", icons::KEYBOARD, "Navigation Controls"),
        ShredderMenuEntry::Divider,
        ShredderMenuEntry::action("about", icons::INFO, "About SHREDDER"),
    ];
    if let Some(action) = show_menu_popup(
        &ctx,
        &help_resp,
        "help",
        &help_entries,
        208.0,
        popup_gap(&help_resp),
    ) {
        match action {
            "nav_controls" => chrome.show_controls_help = true,
            "about" => {
                chrome.toasts.push(
                    &ctx,
                    icons::INFO,
                    "SHREDDER Surface CAD · v0.1",
                    ShredderAccent::Blue,
                );
            }
            _ => {}
        }
    }

    ui.spacing_mut().item_spacing.x = prev_spacing;
    help_resp.rect.center().x + btn_h * 1.125 + 14.0
}

fn render_navigation_help_dialog(ctx: &egui::Context, chrome: &mut WindowChromeState) {
    if !chrome.show_controls_help {
        return;
    }
    let pal = active_palette(ctx);
    let mut open = chrome.show_controls_help;
    let mut should_close = false;

    ShredderDialog::new("shredder_nav_help")
        .width(380.0)
        .title("Viewport Navigation")
        .show(ctx, &mut open, |ui| {
            let rows = [
                ("Orbit", "Middle Mouse / Alt + Left Drag"),
                ("Pan", "Shift + Middle Drag"),
                ("Zoom", "Mouse Wheel / Ctrl + Middle Drag"),
                ("Snap Views", "Numpad 1, 3, 7  (+Ctrl Opposite)"),
                ("Ortho / Persp", "Numpad 5"),
                ("Frame Cube", "Home"),
            ];
            for (action, keys) in rows {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(action)
                            .font(text_font(13.5))
                            .color(pal.text_primary),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            egui::RichText::new(keys)
                                .font(text_font(12.5))
                                .color(pal.text_muted),
                        );
                    });
                });
            }
            ui.add_space(16.0);
            ui.horizontal(|ui| {
                let pad = ((ui.available_width() - 42.0) * 0.5).max(0.0);
                ui.add_space(pad);
                if ShredderButton::new(icons::X_CIRCLE, "Close")
                    .accent(ShredderAccent::Blue)
                    .height(40.0)
                    .show(ui)
                    .clicked()
                {
                    should_close = true;
                }
            });
        });

    chrome.show_controls_help = open && !should_close;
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
