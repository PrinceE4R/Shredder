use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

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
use crate::cad_plane::DatumPlaneData;
use crate::cad_sketch::SketchData;
use crate::cad_tools::{ActiveToolState, PendingProjectLoad};
use crate::cad_tools_ui::{
    render_bottom_tool_bar, render_inline_constraint_editor, render_right_tool_card,
    render_viewport_tool_overlays,
};
use crate::hdri::{GlobalHdriState, HdriAction, HdriActionQueue, HdriPreviewTextures, HdriToastQueue};
use crate::project_file::{
    ProjectDialogChannel, ProjectDialogResult, SerializedDatumPlane, SerializedSketch,
    ShredderProjectArchive, ShredderProjectFile, load_project_archive, save_project_archive,
};
use crate::svg::rasterize_svg_to_image;
use crate::ui::{
    ColorPickerOutcome, ExpandMode, GlobalColorPickerState, ShredderAccent, ShredderBadge,
    ShredderButton, ShredderCheckbox, ShredderColorPicker, ShredderDialog, ShredderMenuEntry,
    ShredderThemeState,
    ShredderToastQueue, active_palette, apply_theme_state, metrics, palette, save_theme_settings,
    show_global_color_picker_dialog, show_menu_popup, shredder_divider, text_font,
    theme::vertical_gradient_shape,
};
use crate::view_cube::{
    HdriToolbarContext, WORKSPACE_MODE_OBSERVE, WORKSPACE_MODE_SKETCH, normalize_workspace_mode,
    render_viewport_toolbar,
};
use crate::viewport::{
    MainViewportCamera, ViewPreset, ViewportCameraState, ViewportDisplayState, ViewportInputGate,
};

const LOGO_SVG: &str = include_str!("../assets/logos/ShredderLogo.svg");
const LOGO_TEXT_SVG: &str = include_str!("../assets/logos/ShredderLogoText.svg");

pub struct ShredderAppUiPlugin;

impl Plugin for ShredderAppUiPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<WindowChromeState>()
            .init_resource::<ProjectDialogChannel>()
            .add_systems(Startup, setup_brand_textures)
            .add_systems(Update, handle_borderless_window_resize);
    }
}

use crate::materials::{
    CadMaterialKind, MaterialPreviewTextures, paint_material_sphere_preview,
    render_material_picker_list,
};
use crate::scene_objects::{
    CadObjectAction, CadObjectActionQueue, CadObjectKind, CadSceneObject, GlobalMaterialState,
    LocalViewModes,
};
use crate::ui::{
    ShredderPillButton, ShredderSlider, ShredderSwitch, ShredderTextField, icon_font, lerp_color,
};
use crate::viewport::ViewportObjectPickState;
use bevy_egui::egui::Stroke;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColorPickerTarget {
    #[default]
    None,
    ObjectEdge(Entity),
    ObjectVertex(Entity),
}

#[derive(Resource)]
pub struct WindowChromeState {
    pub maximized: bool,
    pub show_controls_help: bool,
    pub color_picker: GlobalColorPickerState,
    pub color_picker_target: ColorPickerTarget,
    pub color_picker_prev_override: Option<Option<[u8; 3]>>,
    pub workspace_mode: usize,
    pub current_project_path: Option<PathBuf>,
    pub project_assets: BTreeMap<String, Vec<u8>>,
    pub global_mat_search: String,
    pub global_hdri_search: String,
    pub directory_search: String,
    pub renaming_entity: Option<Entity>,
    pub rename_buf: String,
    pub rename_focus_requested: bool,
    pub name_scroll_x: HashMap<Entity, f32>,
    pub context_menu_entity: Option<Entity>,
    pub context_menu_pos: Pos2,
    pub context_menu_mat_search: String,
    pub context_menu_mat_expanded: bool,
    pub context_menu_mirror_expanded: bool,
    pub context_menu_mirror_plane_idx: usize,
    pub context_menu_mirror_dependent: bool,
    pub toasts: ShredderToastQueue,
}

impl Default for WindowChromeState {
    fn default() -> Self {
        Self {
            maximized: false,
            show_controls_help: false,
            color_picker: GlobalColorPickerState::default(),
            color_picker_target: ColorPickerTarget::None,
            color_picker_prev_override: None,
            workspace_mode: WORKSPACE_MODE_OBSERVE,
            current_project_path: None,
            project_assets: BTreeMap::new(),
            global_mat_search: String::new(),
            global_hdri_search: String::new(),
            directory_search: String::new(),
            renaming_entity: None,
            rename_buf: String::new(),
            rename_focus_requested: false,
            name_scroll_x: HashMap::new(),
            context_menu_entity: None,
            context_menu_pos: Pos2::ZERO,
            context_menu_mat_search: String::new(),
            context_menu_mat_expanded: false,
            context_menu_mirror_expanded: false,
            context_menu_mirror_plane_idx: 0,
            context_menu_mirror_dependent: true,
            toasts: ShredderToastQueue::default(),
        }
    }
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
#[derive(Default)]
pub struct UiFrameCache {
    last_theme: Option<ShredderThemeState>,
    last_synced_tool_ws: Option<usize>,
}

#[derive(bevy::ecs::system::SystemParam)]
pub struct UiTextureParams<'w> {
    brand: Option<Res<'w, BrandTextures>>,
    mat_previews: Option<Res<'w, MaterialPreviewTextures>>,
    blur_target: Option<Res<'w, BlurBackdropTarget>>,
}

#[derive(bevy::ecs::system::SystemParam)]
pub struct HdriUiParams<'w> {
    state: Option<Res<'w, GlobalHdriState>>,
    previews: Option<Res<'w, HdriPreviewTextures>>,
    actions: Option<ResMut<'w, HdriActionQueue>>,
    toasts: Option<ResMut<'w, HdriToastQueue>>,
}

#[derive(bevy::ecs::system::SystemParam)]
pub struct AppUiMiscParams<'w> {
    app_exit: MessageWriter<'w, AppExit>,
    project_dialogs: Option<ResMut<'w, ProjectDialogChannel>>,
    redraw: Option<MessageWriter<'w, bevy::window::RequestRedraw>>,
}

#[derive(bevy::ecs::system::SystemParam)]
pub struct CadToolsUiParams<'w, 's> {
    tool: Option<ResMut<'w, ActiveToolState>>,
    load_queue: Option<ResMut<'w, PendingProjectLoad>>,
    main_cam: Query<'w, 's, (&'static Camera, &'static GlobalTransform), With<MainViewportCamera>>,
    cad_objects: Query<
        'w,
        's,
        (
            Entity,
            &'static mut CadSceneObject,
            Option<&'static SketchData>,
            Option<&'static DatumPlaneData>,
        ),
    >,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ProjectFileAction {
    NewScene,
    OpenDialog,
    Save,
    SaveAsDialog,
}

#[allow(clippy::too_many_arguments)]
pub fn viewport_ui_system(
    mut contexts: EguiContexts,
    mut window: Single<&mut Window>,
    mut chrome: ResMut<WindowChromeState>,
    mut theme: ResMut<ShredderThemeState>,
    mut ui_cache: Local<UiFrameCache>,
    tex_params: UiTextureParams,
    mut hdri_params: HdriUiParams,
    mut misc_params: AppUiMiscParams,
    mut cam_state: ResMut<ViewportCameraState>,
    mut display_state: ResMut<ViewportDisplayState>,
    mut global_material: ResMut<GlobalMaterialState>,
    mut tool_params: CadToolsUiParams,
    mut cad_actions: ResMut<CadObjectActionQueue>,
    mut pick_state: ResMut<ViewportObjectPickState>,
    mut gate: ResMut<ViewportInputGate>,
) -> Result {
    let brand = tex_params.brand;
    let mat_previews = tex_params.mat_previews;
    let blur_target = tex_params.blur_target;
    let ctx = contexts.ctx_mut()?;
    gate.pointer_over_ui = false;
    let mut theme_copy = *theme;
    let mut cam_copy = *cam_state;
    let mut disp_copy = *display_state;
    let mut mat_copy = global_material.active;

    if ui_cache.last_theme != Some(theme_copy) {
        apply_theme_state(ctx, &theme_copy);
        ui_cache.last_theme = Some(theme_copy);
    }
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
    // 1. TOP BAR (100% opaque, borderless, sharp corners)
    // -------------------------------------------------------------------------
    let top_rect = Rect::from_min_size(vp.min, vec2(vp_w, top_h));
    ui_rects.push(top_rect);

    let mut pending_file_action: Option<ProjectFileAction> = None;

    egui::Area::new("shredder_top_bar".into())
        .order(egui::Order::Middle)
        .fixed_pos(top_rect.min)
        .show(ctx, |ui| {
            let rounding = CornerRadius::ZERO;
            ui.painter().add(vertical_gradient_shape(
                ctx,
                top_rect,
                rounding,
                pal.card_top,
                pal.card_bottom,
            ));

            let expand_half = btn_h * 0.625;
            let controls_reserve =
                btn_h * 4.0 + btn_spacing * 3.0 + right_pad + expand_half + 14.0;
            let mut left_cluster_end_x = top_rect.left() + left_pad;
            let mut theme_btn_resp: Option<egui::Response> = None;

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
                            &mut cam_copy,
                            &mut theme_copy,
                            &mut chrome,
                            &mut misc_params.app_exit,
                            &mut pending_file_action,
                            &mut cad_actions,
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
                            misc_params.app_exit.write(AppExit::Success);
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

                        let theme_popup_id = Id::new(("shredder_top_bar", "theme_popup"));
                        let theme_open = Popup::is_id_open(ctx, theme_popup_id);
                        let resp = ShredderButton::new(icons::PALETTE, "Theme")
                            .accent(ShredderAccent::Blue)
                            .height(btn_h)
                            .expand_mode(ExpandMode::FromCenter)
                            .selected(theme_open)
                            .tooltip("Theme, Accent & Primary Color")
                            .show(ui);
                        theme_btn_resp = Some(resp);
                    });
                },
            );

            if let Some(ref theme_resp) = theme_btn_resp {
                render_top_bar_theme_popup(ctx, theme_resp, top_rect.bottom(), &mut theme_copy);
            }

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
    if let Some(ref tool) = tool_params.tool
        && ui_cache
            .last_synced_tool_ws
            .is_some_and(|prev| prev != tool.workspace_mode)
    {
        chrome.workspace_mode = normalize_workspace_mode(tool.workspace_mode);
    } else {
        chrome.workspace_mode = normalize_workspace_mode(chrome.workspace_mode);
    }

    let cube_d = (vp_h * 0.098).clamp(72.0, 90.0);
    let strip_top = top_h + (margin * 0.85).max(8.0);
    let chrome_ref = &mut *chrome;
    let mut pending_hdri_actions: Vec<HdriAction> = Vec::new();
    let [mode_rect, right_controls_rect] = render_viewport_toolbar(
        ctx,
        pos2(vp.left(), strip_top),
        vp_w,
        left_pad,
        right_pad,
        cube_d,
        btn_h,
        btn_spacing,
        &mut chrome_ref.workspace_mode,
        &mut mat_copy,
        mat_previews.as_deref(),
        &mut chrome_ref.global_mat_search,
        HdriToolbarContext {
            state: hdri_params.state.as_deref(),
            previews: hdri_params.previews.as_deref(),
            actions: Some(&mut pending_hdri_actions),
            search: &mut chrome_ref.global_hdri_search,
        },
        &mut cam_copy,
        &mut disp_copy,
        &mut gate,
    );
    chrome_ref.workspace_mode = normalize_workspace_mode(chrome_ref.workspace_mode);
    if let Some(ref mut tool) = tool_params.tool {
        tool.workspace_mode = chrome_ref.workspace_mode;
        ui_cache.last_synced_tool_ws = Some(chrome_ref.workspace_mode);
    }
    if !pending_hdri_actions.is_empty()
        && let Some(ref mut q) = hdri_params.actions
    {
        q.pending.extend(pending_hdri_actions);
    }
    ui_rects.push(mode_rect);
    ui_rects.push(right_controls_rect);

    let strip_bottom = right_controls_rect.bottom().max(mode_rect.bottom());
    let dock_top = strip_bottom + margin;
    let dock_bottom = vp.bottom() - margin;
    let show_side_bars = vp_w >= 540.0 && dock_bottom - dock_top >= 110.0;
    let side_w = if show_side_bars {
        (vp_w * 0.21).clamp(232.0, 304.0)
    } else {
        0.0
    };

    if let Some((picked_e, picked_pos)) = pick_state.right_clicked_entity.take() {
        chrome.context_menu_entity = Some(picked_e);
        chrome.context_menu_pos = picked_pos;
        chrome.context_menu_mat_expanded = false;
        chrome.context_menu_mat_search.clear();
    }

    // Floating Left ("Scene Objects") & context Right card matching UI_DESIGN_SPEC.txt:
    // 22px rounded corners, borderless frosted gradient, uniform viewport margin inset.
    let mut left_edge = vp.left() + margin;
    let mut right_edge = vp.right() - margin;
    if show_side_bars {
        let card_rounding = CornerRadius::from(metrics::CARD_RADIUS);

        let left_rect = Rect::from_min_max(
            pos2(vp.left() + margin, dock_top),
            pos2(vp.left() + margin + side_w, dock_bottom),
        );
        left_edge = left_rect.right();
        ui_rects.push(left_rect);
        draw_frosted_bar(ctx, "shredder_left_bar", left_rect, card_rounding, blur_tex);

        let right_rect = Rect::from_min_max(
            pos2(vp.right() - margin - side_w, dock_top),
            pos2(vp.right() - margin, dock_bottom),
        );
        let in_edit_ws = tool_params
            .tool
            .as_ref()
            .is_some_and(|t| t.in_edit_workspace());
        if in_edit_ws {
            right_edge = right_rect.left();
            ui_rects.push(right_rect);
            draw_frosted_bar(ctx, "shredder_right_bar", right_rect, card_rounding, blur_tex);
        }

        let need_planes = in_edit_ws
            && tool_params
                .tool
                .as_ref()
                .is_some_and(|t| t.mode == crate::cad_tools::BottomToolMode::Sketch);
        let scene_planes: Vec<(String, DatumPlaneData, bool)> = if need_planes {
            tool_params
                .cad_objects
                .iter()
                .filter_map(|(_, o, _, pl)| {
                    pl.map(|p| {
                        let mut d = p.clone();
                        if d.uid == 0 {
                            d.uid = o.created_order.max(1);
                        }
                        (o.name.clone(), d, o.selected)
                    })
                })
                .collect()
        } else {
            Vec::new()
        };

        {
            let mut pairs: Vec<(
                Entity,
                Mut<'_, CadSceneObject>,
                Option<&SketchData>,
                Option<&DatumPlaneData>,
            )> = tool_params.cad_objects.iter_mut().collect();
            let mut obj_slices: Vec<(Entity, &mut CadSceneObject)> =
                pairs.iter_mut().map(|(e, o, _, _)| (*e, &mut **o)).collect();

            render_scene_objects_directory_items(
                ctx,
                left_rect,
                &mut chrome,
                mat_copy,
                &mut obj_slices,
                &mut cad_actions,
                tool_params.tool.as_deref_mut(),
            );
        }

        if in_edit_ws
            && let Some(ref mut tool) = tool_params.tool
        {
            render_right_tool_card(ctx, right_rect, tool, &scene_planes);
            for act in tool.pending_cad_actions.drain(..) {
                cad_actions.push(act);
            }
        }
    }

    // Bottom capsule bar appears ONLY while actively editing / drawing a Sketch
    let show_bottom_bar = tool_params
        .tool
        .as_ref()
        .is_some_and(|t| t.in_edit_workspace() && t.sketch_draft.is_some());
    let open_span = (right_edge - left_edge - margin * 2.0).max(120.0);
    let bottom_w = open_span.min((vp_w * 0.44).clamp(240.0, 560.0));
    let bottom_h = (vp_h * 0.068).clamp(40.0, 56.0);
    let mut bottom_top_y = None;
    if show_bottom_bar && vp_h - top_h > bottom_h + margin * 3.0 {
        let center_x = (left_edge + right_edge) * 0.5;
        let bottom_rect = Rect::from_min_max(
            pos2(center_x - bottom_w * 0.5, vp.bottom() - margin - bottom_h),
            pos2(center_x + bottom_w * 0.5, vp.bottom() - margin),
        );
        bottom_top_y = Some(bottom_rect.top());
        ui_rects.push(bottom_rect);
        draw_frosted_bar(
            ctx,
            "shredder_bottom_bar",
            bottom_rect,
            metrics::pill_radius(bottom_h),
            blur_tex,
        );
        if let Some(ref mut tool) = tool_params.tool {
            render_bottom_tool_bar(ctx, bottom_rect, tool);
        }
    }

    if let Some(ref mut tool) = tool_params.tool {
        let cam_proj = tool_params
            .main_cam
            .single()
            .ok()
            .map(|(c, g)| (c, g, cam_copy.orthographic, cam_copy.distance));
        render_viewport_tool_overlays(ctx, tool, bottom_top_y, cam_proj);
        if let Some(inline_rect) = render_inline_constraint_editor(ctx, tool, cam_proj) {
            ui_rects.push(inline_rect);
        }
    }

    if let Some(menu_rect) = render_object_context_menu(
        ctx,
        &mut chrome,
        &disp_copy,
        mat_copy,
        mat_previews.as_deref(),
        &mut tool_params.cad_objects,
        &mut cad_actions,
        tool_params.tool.as_deref_mut(),
    ) {
        ui_rects.push(menu_rect);
        gate.context_menu_open = true;
    } else {
        gate.context_menu_open = false;
    }

    // Update viewport navigation gate + border resize cursors
    let ptr = window
        .cursor_position()
        .map(|p| pos2(p.x, p.y))
        .or_else(|| ctx.pointer_hover_pos());
    gate.pointer_over_ui = gate.pointer_over_ui
        || ctx.is_pointer_over_egui()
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

    match chrome.color_picker_target {
        ColorPickerTarget::None => {}
        ColorPickerTarget::ObjectEdge(target_e) => {
            if let Ok((_, mut obj, _, _)) = tool_params.cad_objects.get_mut(target_e) {
                let default_edge_col = if theme_copy.light_mode {
                    pal.accent_primary
                } else {
                    pal.accent_primary_hover
                };
                let [r, g, b] = obj.edge_color_override.unwrap_or([
                    default_edge_col.r(),
                    default_edge_col.g(),
                    default_edge_col.b(),
                ]);
                let mut live = Color32::from_rgb(r, g, b);
                let title = format!("Edge Color · {}", obj.name);
                match show_global_color_picker_dialog(
                    ctx,
                    &mut chrome.color_picker,
                    &mut live,
                    default_edge_col,
                    &title,
                ) {
                    ColorPickerOutcome::Applied => {
                        obj.edge_color_override = Some([live.r(), live.g(), live.b()]);
                        chrome.color_picker_target = ColorPickerTarget::None;
                        chrome.color_picker_prev_override = None;
                    }
                    ColorPickerOutcome::Cancelled => {
                        if let Some(prev) = chrome.color_picker_prev_override.take() {
                            obj.edge_color_override = prev;
                        }
                        chrome.color_picker_target = ColorPickerTarget::None;
                    }
                    ColorPickerOutcome::None => {
                        if chrome.color_picker.open {
                            obj.edge_color_override = Some([live.r(), live.g(), live.b()]);
                        }
                    }
                }
            } else {
                chrome.color_picker.open = false;
                chrome.color_picker_target = ColorPickerTarget::None;
                chrome.color_picker_prev_override = None;
            }
        }
        ColorPickerTarget::ObjectVertex(target_e) => {
            if let Ok((_, mut obj, _, _)) = tool_params.cad_objects.get_mut(target_e) {
                let default_vert_col = if theme_copy.light_mode {
                    pal.accent_secondary
                } else {
                    pal.text_primary
                };
                let [r, g, b] = obj.vertex_color_override.unwrap_or([
                    default_vert_col.r(),
                    default_vert_col.g(),
                    default_vert_col.b(),
                ]);
                let mut live = Color32::from_rgb(r, g, b);
                let title = format!("Point Color · {}", obj.name);
                match show_global_color_picker_dialog(
                    ctx,
                    &mut chrome.color_picker,
                    &mut live,
                    default_vert_col,
                    &title,
                ) {
                    ColorPickerOutcome::Applied => {
                        obj.vertex_color_override = Some([live.r(), live.g(), live.b()]);
                        chrome.color_picker_target = ColorPickerTarget::None;
                        chrome.color_picker_prev_override = None;
                    }
                    ColorPickerOutcome::Cancelled => {
                        if let Some(prev) = chrome.color_picker_prev_override.take() {
                            obj.vertex_color_override = prev;
                        }
                        chrome.color_picker_target = ColorPickerTarget::None;
                    }
                    ColorPickerOutcome::None => {
                        if chrome.color_picker.open {
                            obj.vertex_color_override = Some([live.r(), live.g(), live.b()]);
                        }
                    }
                }
            } else {
                chrome.color_picker.open = false;
                chrome.color_picker_target = ColorPickerTarget::None;
                chrome.color_picker_prev_override = None;
            }
        }
    }
    if pending_file_action.is_none() && !ctx.egui_wants_keyboard_input() {
        pending_file_action = ctx.input(|i| {
            if !i.modifiers.command || i.modifiers.alt {
                return None;
            }
            if i.modifiers.shift && i.key_pressed(egui::Key::S) {
                Some(ProjectFileAction::SaveAsDialog)
            } else if !i.modifiers.shift && i.key_pressed(egui::Key::S) {
                Some(ProjectFileAction::Save)
            } else if !i.modifiers.shift && i.key_pressed(egui::Key::O) {
                Some(ProjectFileAction::OpenDialog)
            } else if !i.modifiers.shift && i.key_pressed(egui::Key::N) {
                Some(ProjectFileAction::NewScene)
            } else {
                None
            }
        });
    }

    if let Some(action) = pending_file_action {
        let collect_scene_lines_and_planes = || -> (Vec<SerializedSketch>, Vec<SerializedDatumPlane>) {
            let mut rows: Vec<(
                u64,
                Entity,
                CadSceneObject,
                Option<SketchData>,
                Option<DatumPlaneData>,
            )> = tool_params
                .cad_objects
                .iter()
                .map(|(e, o, sk, pl)| (o.created_order, e, o.clone(), sk.cloned(), pl.cloned()))
                .collect();
            rows.sort_by_key(|(ord, _, _, _, _)| *ord);

            let mut lines = Vec::new();
            let mut planes = Vec::new();
            let active_sk = tool_params
                .tool
                .as_ref()
                .and_then(|t| t.sketch_draft.as_ref());
            let active_pl = tool_params
                .tool
                .as_ref()
                .and_then(|t| t.plane_draft.as_ref());

            for (_, e, obj, sk_opt, pl_opt) in rows {
                if let Some(sk) = sk_opt {
                    let (name, data) = if let Some(d) = active_sk
                        && d.editing_entity == Some(e)
                    {
                        (d.name.clone(), d.data.clone())
                    } else {
                        (obj.name.clone(), sk)
                    };
                    lines.push(SerializedSketch {
                        name,
                        visible: obj.visible,
                        selectable: obj.selectable,
                        selected: obj.selected,
                        data,
                        edge_color: obj.edge_color_override,
                        edge_width: obj.edge_width_override,
                        vertex_color: obj.vertex_color_override,
                        vertex_radius: obj.vertex_radius_override,
                    });
                } else if let Some(pl) = pl_opt {
                    let (name, data) = if let Some(d) = active_pl
                        && d.editing_entity == Some(e)
                    {
                        (d.name.clone(), d.data.clone())
                    } else {
                        (obj.name.clone(), pl)
                    };
                    planes.push(SerializedDatumPlane {
                        name,
                        visible: obj.visible,
                        selectable: obj.selectable,
                        selected: obj.selected,
                        data,
                        edge_color: obj.edge_color_override,
                        edge_width: obj.edge_width_override,
                    });
                }
            }

            if let Some(d) = active_sk
                && d.editing_entity.is_none()
                && !d.data.points.is_empty()
            {
                lines.push(SerializedSketch {
                    name: d.name.clone(),
                    visible: true,
                    selectable: true,
                    selected: true,
                    data: d.data.clone(),
                    ..Default::default()
                });
            }
            if let Some(d) = active_pl
                && d.editing_entity.is_none()
            {
                planes.push(SerializedDatumPlane {
                    name: d.name.clone(),
                    visible: true,
                    selectable: true,
                    selected: true,
                    data: d.data.clone(),
                    ..Default::default()
                });
            }
            (lines, planes)
        };

        let capture_archive = |chrome_ref: &WindowChromeState| {
            let (lines, planes) = collect_scene_lines_and_planes();
            ShredderProjectArchive {
                project: ShredderProjectFile::capture(
                    &theme_copy,
                    mat_copy,
                    hdri_params.state.as_deref(),
                    chrome_ref.workspace_mode,
                    &cam_copy,
                    &disp_copy,
                    lines,
                    planes,
                ),
                assets: chrome_ref.project_assets.clone(),
            }
        };
        match action {
            ProjectFileAction::NewScene => {
                chrome.current_project_path = None;
                chrome.project_assets.clear();
                chrome.workspace_mode = WORKSPACE_MODE_OBSERVE;
                if let Some(ref mut tool) = tool_params.tool {
                    tool.workspace_mode = WORKSPACE_MODE_OBSERVE;
                }
                cam_copy = ViewportCameraState::default();
                disp_copy = ViewportDisplayState::default();
                mat_copy = CadMaterialKind::Default;
                cad_actions.push(CadObjectAction::ShowAll);
                if let Some(ref mut lq) = tool_params.load_queue {
                    lq.lines.clear();
                    lq.planes.clear();
                    lq.replace_scene = true;
                }
                chrome.toasts.push(
                    ctx,
                    icons::FILE,
                    "New .shred workspace ready",
                    ShredderAccent::Blue,
                );
            }
            ProjectFileAction::OpenDialog => {
                if let Some(ref mut dlg) = misc_params.project_dialogs {
                    let dir = chrome
                        .current_project_path
                        .as_ref()
                        .and_then(|p| p.parent().map(PathBuf::from));
                    dlg.trigger_open(dir);
                }
            }
            ProjectFileAction::Save => {
                let archive = capture_archive(&chrome);
                if let Some(path) = chrome.current_project_path.clone() {
                    match save_project_archive(&path, &archive) {
                        Ok(saved) => {
                            let name = saved
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("project.shred");
                            chrome.current_project_path = Some(saved.clone());
                            chrome.toasts.push(
                                ctx,
                                icons::FLOPPY_DISK,
                                format!("Saved {name}"),
                                ShredderAccent::Green,
                            );
                        }
                        Err(e) => {
                            chrome.toasts.push(
                                ctx,
                                icons::FLOPPY_DISK,
                                format!("Save failed: {e}"),
                                ShredderAccent::Red,
                            );
                        }
                    }
                } else if let Some(ref mut dlg) = misc_params.project_dialogs {
                    dlg.trigger_save_as(None, archive);
                }
            }
            ProjectFileAction::SaveAsDialog => {
                let archive = capture_archive(&chrome);
                if let Some(ref mut dlg) = misc_params.project_dialogs {
                    dlg.trigger_save_as(chrome.current_project_path.as_deref(), archive);
                }
            }
        }
    }

    if let (Some(dlg), Some(redraw)) = (
        misc_params.project_dialogs.as_mut(),
        misc_params.redraw.as_mut(),
    ) {
        for result in dlg.poll(redraw) {
            match result {
                ProjectDialogResult::OpenPicked(Some(path)) => match load_project_archive(&path) {
                    Ok(archive) => {
                        let chrome_ref = &mut *chrome;
                        let hdri_action = archive.project.apply_to(
                            &mut theme_copy,
                            &mut mat_copy,
                            &mut chrome_ref.workspace_mode,
                            &mut cam_copy,
                            &mut disp_copy,
                        );
                        if let Some(ref mut hq) = hdri_params.actions {
                            hq.pending.push(hdri_action);
                        }
                        let _ = save_theme_settings(&theme_copy);
                        apply_theme_state(ctx, &theme_copy);
                        chrome.current_project_path = Some(path.clone());
                        chrome.project_assets = archive.assets;
                        if let Some(ref mut lq) = tool_params.load_queue {
                            lq.lines = archive.project.lines.clone();
                            lq.planes = archive.project.planes.clone();
                            lq.replace_scene = true;
                        }
                        let name = path
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("project.shred");
                        chrome.toasts.push(
                            ctx,
                            icons::FOLDER_OPEN,
                            format!("Opened {name}"),
                            ShredderAccent::Green,
                        );
                    }
                    Err(e) => {
                        chrome.toasts.push(
                            ctx,
                            icons::FOLDER_OPEN,
                            format!("Open failed: {e}"),
                            ShredderAccent::Red,
                        );
                    }
                },
                ProjectDialogResult::SavePicked {
                    path: Some(path),
                    archive,
                } => match save_project_archive(&path, &archive) {
                    Ok(saved) => {
                        let name = saved
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("project.shred");
                        chrome.current_project_path = Some(saved.clone());
                        chrome.toasts.push(
                            ctx,
                            icons::FLOPPY_DISK,
                            format!("Saved {name}"),
                            ShredderAccent::Green,
                        );
                    }
                    Err(e) => {
                        chrome.toasts.push(
                            ctx,
                            icons::FLOPPY_DISK,
                            format!("Save failed: {e}"),
                            ShredderAccent::Red,
                        );
                    }
                },
                ProjectDialogResult::OpenPicked(None)
                | ProjectDialogResult::SavePicked { path: None, .. } => {}
            }
        }
    }

    if hdri_params
        .toasts
        .as_ref()
        .is_some_and(|t| !t.items.is_empty())
        && let Some(ref mut tq) = hdri_params.toasts
    {
        for (msg, acc) in tq.items.drain(..) {
            chrome.toasts.push(ctx, icons::IMAGE, msg, acc);
        }
    }
    if let Some(ref mut tool) = tool_params.tool {
        for (msg, acc) in tool.status_toasts.drain(..) {
            chrome.toasts.push(ctx, icons::INFO, msg, acc);
        }
    }
    chrome.toasts.show(ctx);

    if let Some(target_pos) = crate::ui::take_pending_cursor_warp(ctx) {
        window.set_cursor_position(Some(Vec2::new(target_pos.x, target_pos.y)));
    }

    if theme_copy != *theme {
        *theme = theme_copy;
    }
    if cam_copy != *cam_state {
        *cam_state = cam_copy;
    }
    if disp_copy != *display_state {
        *display_state = disp_copy;
    }
    if mat_copy != global_material.active {
        global_material.active = mat_copy;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn render_top_bar_menus(
    ui: &mut egui::Ui,
    top_bar_bottom: f32,
    btn_h: f32,
    btn_spacing: f32,
    cam_state: &mut ViewportCameraState,
    theme: &mut ShredderThemeState,
    chrome: &mut WindowChromeState,
    app_exit: &mut MessageWriter<AppExit>,
    pending_file_action: &mut Option<ProjectFileAction>,
    cad_actions: &mut CadObjectActionQueue,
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
        ShredderMenuEntry::action("save_as", icons::FLOPPY_DISK, "Save As...")
            .with_shortcut("Ctrl+Shift+S"),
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
        216.0,
        popup_gap(&file_resp),
    ) {
        match action {
            "new" => *pending_file_action = Some(ProjectFileAction::NewScene),
            "open" => *pending_file_action = Some(ProjectFileAction::OpenDialog),
            "save" => *pending_file_action = Some(ProjectFileAction::Save),
            "save_as" => *pending_file_action = Some(ProjectFileAction::SaveAsDialog),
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
        ShredderMenuEntry::action("cut", icons::SCISSORS, "Cut").with_shortcut("Ctrl+X"),
        ShredderMenuEntry::action("copy", icons::COPY, "Copy").with_shortcut("Ctrl+C"),
        ShredderMenuEntry::action("paste", icons::CLIPBOARD, "Paste").with_shortcut("Ctrl+V"),
        ShredderMenuEntry::action("select_all", icons::SELECTION, "Select All")
            .with_shortcut("Ctrl+A"),
        ShredderMenuEntry::action("delete", icons::TRASH, "Delete")
            .with_shortcut("Del")
            .danger(),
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
        216.0,
        popup_gap(&edit_resp),
    ) {
        match action {
            "undo" => cad_actions.push(CadObjectAction::Undo),
            "redo" => cad_actions.push(CadObjectAction::Redo),
            "cut" => cad_actions.push(CadObjectAction::CutSelected),
            "copy" => cad_actions.push(CadObjectAction::CopySelected),
            "paste" => cad_actions.push(CadObjectAction::Paste),
            "select_all" => cad_actions.push(CadObjectAction::SelectAll),
            "delete" => cad_actions.push(CadObjectAction::DeleteSelected),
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
                    "SHREDDER Surface CAD · v27.1",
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
                ("Box Select", "Left Drag in Select Mode (+Shift)"),
                ("Transform Modal", "G (Grab) · S (Scale) · R (Rotate)"),
                ("Axis / Plane Lock", "X / Y / Z  (+Shift Plane Lock)"),
                ("Draw / Select Toggle", "Tab (in Sketch mode)"),
                ("Open Point / End Draw", "Shift+LMB / Enter or Esc"),
                ("Group / Chain", "J or Ctrl+G (+Shift Ungroup)"),
                ("Merge Vertices", "M (2 vertices selected)"),
                ("Free Bezier Handle", "Alt + Drag Handle"),
                ("Edit / Clipboard", "Del · Ctrl+X / C / V / Z / Y / A"),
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

fn render_top_bar_theme_popup(
    ctx: &egui::Context,
    trigger_resp: &egui::Response,
    top_bar_bottom: f32,
    theme: &mut ShredderThemeState,
) {
    let pal = active_palette(ctx);
    let popup_id = Id::new(("shredder_top_bar", "theme_popup"));
    let gap = (top_bar_bottom - trigger_resp.rect.bottom()).max(0.0) + 8.0;
    let prev_theme = *theme;

    Popup::menu(trigger_resp)
        .id(popup_id)
        .align(egui::RectAlign::BOTTOM_END)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .gap(gap)
        .frame(egui::Frame::NONE)
        .show(|ui| {
            crate::ui::ShredderCard::new("topbar_theme_card")
                .padding(egui::Margin::same(22))
                .min_width(316.0)
                .max_width(316.0)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 10.0;
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new("PRIMARY COLOR")
                                .font(text_font(11.5))
                                .strong()
                                .color(pal.text_muted),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let is_custom = theme.primary_color != palette::ACCENT_BLUE;
                            if ShredderPillButton::new("Reset")
                                .accent(ShredderAccent::Blue)
                                .height(26.0)
                                .enabled(is_custom)
                                .show(ui)
                                .clicked()
                            {
                                theme.primary_color = palette::ACCENT_BLUE;
                            }
                        });
                    });

                    ShredderColorPicker::new("topbar_theme_primary", &mut theme.primary_color)
                        .width(ui.available_width())
                        .show_alpha(false)
                        .show_presets(true)
                        .show(ui);

                    ui.add_space(2.0);
                    shredder_divider(ui);
                    ui.add_space(2.0);

                    ui.label(
                        egui::RichText::new("APPEARANCE")
                            .font(text_font(11.5))
                            .strong()
                            .color(pal.text_muted),
                    );

                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new("Light Mode")
                                .font(text_font(13.5))
                                .color(pal.text_primary),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ShredderSwitch::new(&mut theme.light_mode)
                                .size(26.0)
                                .show(ui);
                        });
                    });

                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new("Accented UI")
                                .font(text_font(13.5))
                                .color(pal.text_primary),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ShredderSwitch::new(&mut theme.accented_mode)
                                .size(26.0)
                                .show(ui);
                        });
                    });
                });
        });

    if *theme != prev_theme {
        let _ = save_theme_settings(theme);
        apply_theme_state(ctx, theme);
    }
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

const FLOATING_CARD_PAD: f32 = 22.0;

fn floating_card_inner_rect(card_rect: Rect) -> Rect {
    Rect::from_min_max(
        pos2(
            card_rect.left() + FLOATING_CARD_PAD,
            card_rect.top() + FLOATING_CARD_PAD,
        ),
        pos2(
            card_rect.right() - FLOATING_CARD_PAD,
            card_rect.bottom() - FLOATING_CARD_PAD,
        ),
    )
}

fn render_scene_objects_directory_items(
    ctx: &egui::Context,
    left_rect: Rect,
    chrome: &mut WindowChromeState,
    global_material: CadMaterialKind,
    items: &mut [(Entity, &mut CadSceneObject)],
    cad_actions: &mut CadObjectActionQueue,
    mut tool_opt: Option<&mut ActiveToolState>,
) -> Option<(Rect, Rect)> {
    let pal = active_palette(ctx);
    let inner = floating_card_inner_rect(left_rect);
    if inner.width() < 80.0 || inner.height() < 90.0 {
        return None;
    }

    items.sort_by_key(|(_, o)| o.created_order);
    let total_count = items.len();
    let search_query = chrome.directory_search.clone();
    let matched_indices: Vec<usize> = items
        .iter()
        .enumerate()
        .filter(|(_, (_, o))| o.matches_query(&search_query, global_material))
        .map(|(idx, _)| idx)
        .collect();
    let matched_count = matched_indices.len();

    let search_h = metrics::FIELD_HEIGHT;
    let search_rect = Rect::from_min_max(
        pos2(inner.left(), (inner.bottom() - search_h).max(inner.top() + 56.0)),
        inner.max,
    );
    let mut actual_search_rect = Rect::NOTHING;

    let area_resp = egui::Area::new(egui::Id::new("shredder_scene_objects_dir"))
        .order(egui::Order::Middle)
        .fixed_pos(left_rect.min)
        .constrain_to(left_rect)
        .show(ctx, |ui| {
            ui.set_min_size(left_rect.size());
            ui.set_max_size(left_rect.size());

            ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
                ui.set_min_size(inner.size());
                ui.set_max_size(inner.size());
                ui.spacing_mut().item_spacing.y = 6.0;

                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("Scene Objects")
                            .font(text_font(14.5))
                            .strong()
                            .color(pal.text_primary),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let count_str = if chrome.directory_search.trim().is_empty() {
                            format!("{total_count}")
                        } else {
                            format!("{matched_count}/{total_count}")
                        };
                        ShredderBadge::new(&count_str)
                            .accent(ShredderAccent::Blue)
                            .show(ui);
                    });
                });

                ui.add_space(2.0);
                shredder_divider(ui);
                ui.add_space(2.0);

                let list_top = ui.cursor().top();
                let list_bottom = (search_rect.top() - 12.0).max(list_top + 20.0);
                let list_rect = Rect::from_min_max(
                    pos2(inner.left(), list_top),
                    pos2(inner.right(), list_bottom),
                );

                ui.scope_builder(egui::UiBuilder::new().max_rect(list_rect), |ui| {
                    ui.set_clip_rect(list_rect);
                    egui::ScrollArea::vertical()
                        .id_salt("scene_dir_rows_scroll")
                        .max_height(list_rect.height())
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 6.0;
                            if matched_indices.is_empty() {
                                ui.add_space(10.0);
                                ui.label(
                                    egui::RichText::new(if total_count == 0 {
                                        "Scene is empty"
                                    } else {
                                        "No matching objects"
                                    })
                                    .font(text_font(12.5))
                                    .color(pal.text_muted),
                                );
                            }

                            for idx in matched_indices {
                                let (entity, ref mut obj) = items[idx];
                                let row_w = ui.available_width();
                                let row_h = 48.0;
                            let (row_rect, _) =
                                ui.allocate_exact_size(vec2(row_w, row_h), Sense::hover());

                            let icon_col_w = 24.0;
                            let btn_sz = 22.0;
                            let btn_gap = 4.0;
                            let show_edit_btn =
                                matches!(obj.kind, CadObjectKind::Sketch | CadObjectKind::Plane);
                            let right_btns_w = if show_edit_btn {
                                btn_sz * 3.0 + btn_gap * 2.0 + 6.0
                            } else {
                                btn_sz * 2.0 + btn_gap + 6.0
                            };

                            let edit_rect = show_edit_btn.then(|| {
                                Rect::from_center_size(
                                    pos2(
                                        row_rect.right()
                                            - 8.0
                                            - (btn_sz + btn_gap) * 2.0
                                            - btn_sz * 0.5,
                                        row_rect.center().y,
                                    ),
                                    vec2(btn_sz, btn_sz),
                                )
                            });
                            let sel_rect = Rect::from_center_size(
                                pos2(
                                    row_rect.right() - 8.0 - btn_sz - btn_gap - btn_sz * 0.5,
                                    row_rect.center().y,
                                ),
                                vec2(btn_sz, btn_sz),
                            );
                            let eye_rect = Rect::from_center_size(
                                pos2(row_rect.right() - 8.0 - btn_sz * 0.5, row_rect.center().y),
                                vec2(btn_sz, btn_sz),
                            );

                            let edit_resp = edit_rect.map(|er| {
                                ui.interact(er, egui::Id::new(("dir_edit", entity)), Sense::click())
                            });
                            let sel_resp = ui.interact(
                                sel_rect,
                                egui::Id::new(("dir_sel", entity)),
                                Sense::click(),
                            );
                            let eye_resp = ui.interact(
                                eye_rect,
                                egui::Id::new(("dir_eye", entity)),
                                Sense::click(),
                            );

                            let body_rect = Rect::from_min_max(
                                row_rect.min,
                                pos2(row_rect.right() - right_btns_w - 4.0, row_rect.bottom()),
                            );
                            let body_resp = ui.interact(
                                body_rect,
                                egui::Id::new(("dir_body", entity)),
                                Sense::click(),
                            );

                            let row_hovered = body_resp.hovered()
                                || sel_resp.hovered()
                                || eye_resp.hovered()
                                || edit_resp.as_ref().is_some_and(|r| r.hovered());
                            if row_hovered {
                                ctx.set_cursor_icon(CursorIcon::PointingHand);
                            }

                            let row_t = ui.ctx().animate_bool_with_time(
                                egui::Id::new(("dir_row_bg", entity)),
                                obj.selected || row_hovered,
                                0.14,
                            );
                            let base_bg = pal.surface.gamma_multiply(0.58);
                            let active_bg = if obj.selected {
                                lerp_color(pal.surface_hover, pal.accent_primary, 0.28)
                            } else {
                                pal.surface_hover
                            };
                            let bg = lerp_color(base_bg, active_bg, row_t);
                            ui.painter()
                                .rect_filled(row_rect, CornerRadius::from(metrics::ITEM_RADIUS), bg);

                            if obj.selected {
                                ui.painter().rect_filled(
                                    Rect::from_min_size(
                                        pos2(row_rect.left() + 2.0, row_rect.top() + 8.0),
                                        vec2(3.0, row_rect.height() - 16.0),
                                    ),
                                    CornerRadius::from(2.0),
                                    pal.accent_primary,
                                );
                            }

                            let kind_col = if !obj.visible {
                                pal.text_muted
                            } else if obj.selected {
                                pal.accent_primary
                            } else {
                                lerp_color(pal.text_muted, pal.text_primary, 0.65)
                            };
                            let kind_g = ui.painter().layout_no_wrap(
                                obj.kind.icon().to_owned(),
                                icon_font(15.5),
                                kind_col,
                            );
                            ui.painter().galley(
                                pos2(
                                    row_rect.left() + 9.0,
                                    row_rect.center().y - kind_g.size().y * 0.5,
                                ),
                                kind_g,
                                kind_col,
                            );

                            let text_left = row_rect.left() + icon_col_w + 8.0;
                            let text_right = (body_rect.right() - 2.0).max(text_left + 24.0);
                            let name_slot = Rect::from_min_max(
                                pos2(text_left, row_rect.top() + 5.0),
                                pos2(text_right, row_rect.top() + 25.0),
                            );
                            let meta_slot = Rect::from_min_max(
                                pos2(text_left, row_rect.top() + 25.0),
                                pos2(text_right, row_rect.bottom() - 4.0),
                            );

                            let is_renaming = chrome.renaming_entity == Some(entity);
                            if is_renaming {
                                let edit_id = egui::Id::new(("dir_rename_input", entity));
                                ui.scope_builder(egui::UiBuilder::new().max_rect(name_slot), |ui| {
                                    {
                                        let v = ui.visuals_mut();
                                        v.selection.bg_fill = pal.accent_primary;
                                        v.selection.stroke = Stroke::new(1.5, pal.accent_primary);
                                        v.text_cursor.stroke = Stroke::new(
                                            metrics::BORDER_WIDTH,
                                            pal.text_primary,
                                        );
                                    }
                                    let te = egui::TextEdit::singleline(&mut chrome.rename_buf)
                                        .id(edit_id)
                                        .font(text_font(13.0))
                                        .frame(egui::Frame::NONE)
                                        .desired_width(name_slot.width());
                                    let r = ui.add(te);
                                    if chrome.rename_focus_requested {
                                        r.request_focus();
                                        chrome.rename_focus_requested = false;
                                    }
                                    let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
                                    let esc = ui.input(|i| i.key_pressed(egui::Key::Escape));
                                    if esc {
                                        chrome.renaming_entity = None;
                                    } else if enter || r.lost_focus() {
                                        let trimmed = chrome.rename_buf.trim();
                                        if !trimmed.is_empty() {
                                            obj.name = trimmed.to_owned();
                                        }
                                        chrome.renaming_entity = None;
                                    }
                                });
                            } else {
                                let name_col = if obj.visible {
                                    pal.text_primary
                                } else {
                                    pal.text_muted
                                };
                                let name_g = ui.painter().layout_no_wrap(
                                    obj.name.clone(),
                                    text_font(13.0),
                                    name_col,
                                );
                                let overflow = (name_g.size().x - name_slot.width()).max(0.0);
                                let pan_x = chrome.name_scroll_x.entry(entity).or_insert(0.0);
                                if overflow <= 0.0 {
                                    *pan_x = 0.0;
                                } else {
                                    if row_hovered {
                                        let scroll_delta = ctx.input(|i| {
                                            let d = i.smooth_scroll_delta;
                                            if i.modifiers.shift {
                                                if d.x.abs() > 0.05 { -d.x } else { -d.y }
                                            } else if d.x.abs() > 0.05 {
                                                -d.x
                                            } else {
                                                0.0
                                            }
                                        });
                                        if scroll_delta.abs() > 0.05 {
                                            *pan_x += scroll_delta * 1.35;
                                        }
                                    }
                                    *pan_x = pan_x.clamp(0.0, overflow);
                                }

                                let text_pos = pos2(
                                    name_slot.left() - *pan_x,
                                    name_slot.center().y - name_g.size().y * 0.5,
                                );
                                ui.painter().with_clip_rect(name_slot).galley(
                                    text_pos,
                                    name_g,
                                    name_col,
                                );
                            }

                            let meta_col = pal.text_muted;
                            let meta_text = obj.created_label();
                            let meta_g = ui.painter().layout_no_wrap(
                                meta_text,
                                text_font(10.5),
                                meta_col,
                            );
                            ui.painter().with_clip_rect(meta_slot).galley(
                                pos2(
                                    meta_slot.left(),
                                    meta_slot.center().y - meta_g.size().y * 0.5,
                                ),
                                meta_g,
                                meta_col,
                            );

                            if let (Some(er), Some(eref)) = (edit_rect, &edit_resp) {
                                let is_cur_edit = tool_opt
                                    .as_ref()
                                    .is_some_and(|t| t.is_editing_entity(entity));
                                let edit_tint = if is_cur_edit || eref.hovered() {
                                    pal.accent_primary
                                } else {
                                    lerp_color(pal.text_muted, pal.text_primary, 0.62)
                                };
                                if eref.hovered() || is_cur_edit {
                                    ui.painter().rect_filled(
                                        er,
                                        CornerRadius::from(6.0),
                                        pal.surface_hover,
                                    );
                                }
                                let edit_g = ui.painter().layout_no_wrap(
                                    icons::PENCIL_SIMPLE.to_owned(),
                                    icon_font(13.5),
                                    edit_tint,
                                );
                                ui.painter().galley(
                                    er.center() - edit_g.size() * 0.5,
                                    edit_g,
                                    edit_tint,
                                );
                            }

                            let sel_icon = if obj.selectable {
                                icons::SELECTION
                            } else {
                                icons::LOCK
                            };
                            let lock_amber = if pal.text_primary.r() < 128 {
                                Color32::from_rgb(198, 115, 20)
                            } else {
                                Color32::from_rgb(235, 160, 72)
                            };
                            let sel_tint = if !obj.selectable {
                                lerp_color(pal.text_muted, lock_amber, 0.72)
                            } else if sel_resp.hovered() {
                                pal.accent_primary
                            } else {
                                lerp_color(pal.text_muted, pal.text_primary, 0.55)
                            };
                            if sel_resp.hovered() {
                                ui.painter().rect_filled(
                                    sel_rect,
                                    CornerRadius::from(6.0),
                                    pal.surface_hover,
                                );
                            }
                            let sel_g = ui.painter().layout_no_wrap(
                                sel_icon.to_owned(),
                                icon_font(13.5),
                                sel_tint,
                            );
                            ui.painter().galley(
                                sel_rect.center() - sel_g.size() * 0.5,
                                sel_g,
                                sel_tint,
                            );

                            let eye_icon = if obj.visible {
                                icons::EYE
                            } else {
                                icons::EYE_SLASH
                            };
                            let eye_tint = if !obj.visible {
                                pal.text_muted
                            } else if eye_resp.hovered() {
                                pal.accent_primary
                            } else {
                                lerp_color(pal.text_muted, pal.text_primary, 0.55)
                            };
                            if eye_resp.hovered() {
                                ui.painter().rect_filled(
                                    eye_rect,
                                    CornerRadius::from(6.0),
                                    pal.surface_hover,
                                );
                            }
                            let eye_g = ui.painter().layout_no_wrap(
                                eye_icon.to_owned(),
                                icon_font(13.5),
                                eye_tint,
                            );
                            ui.painter().galley(
                                eye_rect.center() - eye_g.size() * 0.5,
                                eye_g,
                                eye_tint,
                            );

                            if let Some(ref eref) = edit_resp {
                                if eref.clicked() {
                                    chrome.workspace_mode = WORKSPACE_MODE_SKETCH;
                                    if let Some(ref mut t) = tool_opt {
                                        t.workspace_mode = WORKSPACE_MODE_SKETCH;
                                        t.edit_entity_requested = Some(entity);
                                    }
                                }
                                let _ = eref.clone().on_hover_text(if obj.kind == CadObjectKind::Sketch {
                                    "Edit Sketch (switches to Sketch Mode)"
                                } else {
                                    "Edit Datum Plane (switches to Sketch Mode)"
                                });
                            }
                            if sel_resp.clicked() {
                                obj.selectable = !obj.selectable;
                            }
                            if eye_resp.clicked() {
                                obj.visible = !obj.visible;
                            }

                            let _ = sel_resp.on_hover_text(if obj.selectable {
                                "Selectable (Click to lock selection)"
                            } else {
                                "Locked (Click to allow viewport selection)"
                            });
                            let _ = eye_resp.on_hover_text(if obj.visible {
                                "Visible (Click to hide)"
                            } else {
                                "Hidden (Click to show)"
                            });

                            if body_resp.double_clicked() {
                                chrome.renaming_entity = Some(entity);
                                chrome.rename_buf = obj.name.clone();
                                chrome.rename_focus_requested = true;
                            } else if body_resp.clicked() {
                                let shift = ctx.input(|i| i.modifiers.shift);
                                if shift {
                                    cad_actions.push(CadObjectAction::ToggleSelect(entity));
                                } else {
                                    cad_actions.push(CadObjectAction::SelectOnly(Some(entity)));
                                }
                            }

                            if body_resp.secondary_clicked() {
                                chrome.context_menu_entity = Some(entity);
                                chrome.context_menu_pos = body_resp
                                    .interact_pointer_pos()
                                    .unwrap_or(row_rect.center());
                                chrome.context_menu_mat_expanded = false;
                                chrome.context_menu_mat_search.clear();
                            }
                        }
                    });
                });

                let search_resp = ui
                    .scope_builder(egui::UiBuilder::new().max_rect(search_rect), |ui| {
                        ShredderTextField::new(&mut chrome.directory_search)
                            .icon(icons::MAGNIFYING_GLASS)
                            .placeholder("Search objects...")
                            .width(search_rect.width())
                            .height(search_h)
                            .show(ui)
                    })
                    .inner;
                actual_search_rect = search_resp.rect;
            });
        });

    Some((area_resp.response.rect, actual_search_rect))
}

struct PropertyPickerHost<'a> {
    color_picker: &'a mut GlobalColorPickerState,
    color_picker_target: &'a mut ColorPickerTarget,
    color_picker_prev_override: &'a mut Option<Option<[u8; 3]>>,
    mat_expanded: &'a mut bool,
    mat_search: &'a mut String,
}

#[allow(clippy::too_many_arguments)]
fn render_object_property_sections(
    ui: &mut egui::Ui,
    id_prefix: &str,
    target_entity: Entity,
    obj: &mut CadSceneObject,
    display: &ViewportDisplayState,
    global_material: CadMaterialKind,
    mat_previews: Option<&MaterialPreviewTextures>,
    host: &mut PropertyPickerHost<'_>,
) {
    let ctx = ui.ctx().clone();
    let pal = active_palette(&ctx);

    // 1. Material Override (Default / Custom + 13-material selector)
    let mut mat_custom = obj.material_override.is_some();
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new("Material")
                .font(text_font(12.5))
                .strong()
                .color(pal.text_primary),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if default_custom_switch(
                ui,
                &pal,
                ui.make_persistent_id((id_prefix, "sw_mat")),
                &mut mat_custom,
            ) {
                if mat_custom {
                    obj.material_override = Some(global_material);
                    *host.mat_expanded = true;
                } else {
                    obj.material_override = None;
                    *host.mat_expanded = false;
                }
            }
        });
    });

    let eff_mat = obj.effective_material(global_material);
    let (mat_row_rect, mat_row_resp) = ui.allocate_exact_size(
        vec2(ui.available_width(), metrics::DROPDOWN_HEIGHT),
        Sense::click(),
    );
    if mat_row_resp.hovered() {
        ctx.set_cursor_icon(CursorIcon::PointingHand);
    }
    let m_bg = if mat_row_resp.hovered() || *host.mat_expanded {
        pal.surface_hover
    } else {
        pal.surface_pressed
    };
    ui.painter()
        .rect_filled(mat_row_rect, CornerRadius::from(metrics::ITEM_RADIUS), m_bg);
    paint_material_sphere_preview(
        ui,
        pos2(mat_row_rect.left() + 18.0, mat_row_rect.center().y),
        11.5,
        eff_mat,
        mat_previews,
    );
    let suffix = if mat_custom { "Local" } else { "Global" };
    let mat_label = format!("{} ({suffix})", eff_mat.name());
    let mg = ui
        .painter()
        .layout_no_wrap(mat_label, text_font(12.5), pal.text_primary);
    let m_clip = Rect::from_min_max(
        pos2(mat_row_rect.left() + 36.0, mat_row_rect.top()),
        pos2(mat_row_rect.right() - 26.0, mat_row_rect.bottom()),
    );
    ui.painter().with_clip_rect(m_clip).galley(
        pos2(
            mat_row_rect.left() + 36.0,
            mat_row_rect.center().y - mg.size().y * 0.5,
        ),
        mg,
        pal.text_primary,
    );
    let chev = if *host.mat_expanded {
        icons::CARET_UP
    } else {
        icons::CARET_DOWN
    };
    let cg = ui
        .painter()
        .layout_no_wrap(chev.to_owned(), icon_font(12.0), pal.text_muted);
    ui.painter().galley(
        pos2(
            mat_row_rect.right() - 18.0,
            mat_row_rect.center().y - cg.size().y * 0.5,
        ),
        cg,
        pal.text_muted,
    );
    if mat_row_resp.clicked() {
        *host.mat_expanded = !*host.mat_expanded;
    }

    if *host.mat_expanded {
        let mut picked_mat = eff_mat;
        if render_material_picker_list(
            ui,
            &mut picked_mat,
            mat_previews,
            host.mat_search,
            (id_prefix, "mat_list", target_entity),
            ui.available_width(),
            186.0,
        ) {
            obj.material_override = Some(picked_mat);
            *host.mat_expanded = false;
        }
    }

    // 2. View Modes Override (Default / Custom + 4 toggles)
    let mut vm_custom = obj.view_mode_override.is_some();
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new("View Modes")
                .font(text_font(12.5))
                .strong()
                .color(pal.text_primary),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if default_custom_switch(
                ui,
                &pal,
                ui.make_persistent_id((id_prefix, "sw_vm")),
                &mut vm_custom,
            ) {
                obj.view_mode_override = if vm_custom {
                    Some(LocalViewModes {
                        show_surfaces: display.show_surfaces,
                        show_wireframe_edges: display.show_wireframe_edges,
                        show_boundary_edges: display.show_boundary_edges,
                        show_vertices: display.show_vertices,
                    })
                } else {
                    None
                };
            }
        });
    });
    let mut vm = obj.view_mode_override.unwrap_or(LocalViewModes {
        show_surfaces: display.show_surfaces,
        show_wireframe_edges: display.show_wireframe_edges,
        show_boundary_edges: display.show_boundary_edges,
        show_vertices: display.show_vertices,
    });
    let mut vm_clicked = false;
    let vm_btn_h = 30.0;
    let vm_gap = ((ui.available_width() - 4.0 * vm_btn_h - 28.0) / 3.0).clamp(10.0, 44.0);
    let vm_lead = ((ui.available_width() - (4.0 * vm_btn_h + 3.0 * vm_gap)) * 0.5).max(0.0);
    ui.horizontal(|ui| {
        ui.add_space(vm_lead);
        ui.spacing_mut().item_spacing.x = vm_gap;
        if ShredderButton::new(icons::CUBE, "Surfaces")
            .accent(ShredderAccent::Blue)
            .active(vm.show_surfaces)
            .height(vm_btn_h)
            .expand_mode(ExpandMode::FromCenter)
            .tooltip("Local: Show Surfaces")
            .show(ui)
            .clicked()
        {
            vm.show_surfaces = !vm.show_surfaces;
            vm_clicked = true;
        }
        if ShredderButton::new(icons::GRID_FOUR, "Wireframe")
            .accent(ShredderAccent::Blue)
            .active(vm.show_wireframe_edges)
            .height(vm_btn_h)
            .expand_mode(ExpandMode::FromCenter)
            .tooltip("Local: Wireframe Edges")
            .show(ui)
            .clicked()
        {
            vm.show_wireframe_edges = !vm.show_wireframe_edges;
            vm_clicked = true;
        }
        if ShredderButton::new(icons::CIRCLE_DASHED, "Boundary")
            .accent(ShredderAccent::Blue)
            .active(vm.show_boundary_edges)
            .height(vm_btn_h)
            .expand_mode(ExpandMode::FromCenter)
            .tooltip("Local: Boundary Edges")
            .show(ui)
            .clicked()
        {
            vm.show_boundary_edges = !vm.show_boundary_edges;
            vm_clicked = true;
        }
        if ShredderButton::new(icons::DOTS_NINE, "Vertices")
            .accent(ShredderAccent::Blue)
            .active(vm.show_vertices)
            .height(vm_btn_h)
            .expand_mode(ExpandMode::FromCenter)
            .tooltip("Local: Vertices")
            .show(ui)
            .clicked()
        {
            vm.show_vertices = !vm.show_vertices;
            vm_clicked = true;
        }
    });
    if vm_clicked {
        obj.view_mode_override = Some(vm);
    }

    shredder_divider(ui);

    // 3. Edge Color (Default / Custom + Swatch ColorPicker)
    let mut edge_col_custom = obj.edge_color_override.is_some();
    let def_edge_c = pal.accent_primary;
    let eff_edge_c = obj
        .edge_color_override
        .map_or(def_edge_c, |[r, g, b]| Color32::from_rgb(r, g, b));
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new("Edge Color")
                .font(text_font(12.5))
                .color(pal.text_primary),
        );
        if render_color_swatch_button(
            ui,
            &pal,
            (id_prefix, "edge_sw", target_entity),
            eff_edge_c,
            edge_col_custom,
        )
        .on_hover_text("Pick custom edge color")
        .clicked()
        {
            *host.color_picker_prev_override = Some(obj.edge_color_override);
            *host.color_picker_target = ColorPickerTarget::ObjectEdge(target_entity);
            obj.edge_color_override = Some([eff_edge_c.r(), eff_edge_c.g(), eff_edge_c.b()]);
            host.color_picker.open_with(eff_edge_c);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if default_custom_switch(
                ui,
                &pal,
                ui.make_persistent_id((id_prefix, "sw_ecol")),
                &mut edge_col_custom,
            ) {
                obj.edge_color_override = if edge_col_custom {
                    Some([def_edge_c.r(), def_edge_c.g(), def_edge_c.b()])
                } else {
                    None
                };
            }
        });
    });

    // 4. Edge Width (Default / Custom switch + direct slider)
    let mut ew_custom = obj.edge_width_override.is_some();
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new("Edge Width")
                .font(text_font(12.5))
                .color(pal.text_primary),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if default_custom_switch(
                ui,
                &pal,
                ui.make_persistent_id((id_prefix, "sw_ew")),
                &mut ew_custom,
            ) {
                obj.edge_width_override = if ew_custom {
                    Some(obj.effective_edge_width())
                } else {
                    None
                };
            }
        });
    });
    let mut ew_val = obj.effective_edge_width();
    let prev_ew = ew_val;
    ShredderSlider::new(&mut ew_val, 0.6..=8.0)
        .width(ui.available_width())
        .show_value_readouts(true)
        .unit("px")
        .show(ui);
    if (ew_val - prev_ew).abs() > 1e-4 {
        obj.edge_width_override = Some(ew_val);
    }

    // 5. Point Color (Default / Custom + Swatch ColorPicker)
    let mut vert_col_custom = obj.vertex_color_override.is_some();
    let def_vert_c = pal.accent_secondary;
    let eff_vert_c = obj
        .vertex_color_override
        .map_or(def_vert_c, |[r, g, b]| Color32::from_rgb(r, g, b));
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new("Point Color")
                .font(text_font(12.5))
                .color(pal.text_primary),
        );
        if render_color_swatch_button(
            ui,
            &pal,
            (id_prefix, "vert_sw", target_entity),
            eff_vert_c,
            vert_col_custom,
        )
        .on_hover_text("Pick custom vertex point color")
        .clicked()
        {
            *host.color_picker_prev_override = Some(obj.vertex_color_override);
            *host.color_picker_target = ColorPickerTarget::ObjectVertex(target_entity);
            obj.vertex_color_override = Some([eff_vert_c.r(), eff_vert_c.g(), eff_vert_c.b()]);
            host.color_picker.open_with(eff_vert_c);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if default_custom_switch(
                ui,
                &pal,
                ui.make_persistent_id((id_prefix, "sw_vcol")),
                &mut vert_col_custom,
            ) {
                obj.vertex_color_override = if vert_col_custom {
                    Some([def_vert_c.r(), def_vert_c.g(), def_vert_c.b()])
                } else {
                    None
                };
            }
        });
    });

    // 6. Vertex Radius (Default / Custom switch + direct slider)
    let mut vr_custom = obj.vertex_radius_override.is_some();
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new("Vertex Radius")
                .font(text_font(12.5))
                .color(pal.text_primary),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if default_custom_switch(
                ui,
                &pal,
                ui.make_persistent_id((id_prefix, "sw_vr")),
                &mut vr_custom,
            ) {
                obj.vertex_radius_override = if vr_custom {
                    Some(obj.effective_vertex_radius())
                } else {
                    None
                };
            }
        });
    });
    let mut vr_val = obj.effective_vertex_radius();
    let prev_vr = vr_val;
    ShredderSlider::new(&mut vr_val, 1.5..=14.0)
        .width(ui.available_width())
        .show_value_readouts(true)
        .unit("px")
        .show(ui);
    if (vr_val - prev_vr).abs() > 1e-4 {
        obj.vertex_radius_override = Some(vr_val);
    }
}

fn default_custom_switch(
    ui: &mut egui::Ui,
    pal: &crate::ui::ShredderPalette,
    id: egui::Id,
    is_custom: &mut bool,
) -> bool {
    let _ = id;
    let prev_gap = ui.spacing().item_spacing.x;
    ui.spacing_mut().item_spacing.x = 6.0;
    ui.add_space(6.0);
    let def_col = if *is_custom {
        pal.text_muted
    } else {
        pal.text_primary
    };
    let cust_col = if *is_custom {
        pal.accent_primary
    } else {
        pal.text_muted
    };
    // Called inside a right_to_left row: adding Custom -> Switch -> Default renders
    // cleanly left-to-right as "Default  [switch]  Custom" aligned flush right.
    ui.label(
        egui::RichText::new("Custom")
            .font(text_font(10.5))
            .color(cust_col),
    );
    let changed = ShredderSwitch::new(is_custom)
        .size(20.0)
        .show(ui)
        .changed();
    ui.label(
        egui::RichText::new("Default")
            .font(text_font(10.5))
            .color(def_col),
    );
    ui.spacing_mut().item_spacing.x = prev_gap;
    changed
}

fn render_color_swatch_button(
    ui: &mut egui::Ui,
    pal: &crate::ui::ShredderPalette,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    color: Color32,
    is_custom: bool,
) -> egui::Response {
    let sz = 22.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(sz, sz), Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let t = ui.ctx().animate_bool_with_time(
        egui::Id::new(id_salt),
        resp.hovered() || is_custom,
        0.14,
    );
    ui.painter().circle_filled(rect.center(), sz * 0.44, color);
    if t > 0.02 {
        ui.painter().circle_stroke(
            rect.center(),
            sz * 0.48,
            Stroke::new(1.8, pal.accent_primary.gamma_multiply(t)),
        );
    }
    resp
}

#[allow(clippy::too_many_arguments)]
fn render_object_context_menu(
    ctx: &egui::Context,
    chrome: &mut WindowChromeState,
    display: &ViewportDisplayState,
    global_material: CadMaterialKind,
    mat_previews: Option<&MaterialPreviewTextures>,
    cad_objects: &mut Query<(
        Entity,
        &mut CadSceneObject,
        Option<&SketchData>,
        Option<&DatumPlaneData>,
    )>,
    cad_actions: &mut CadObjectActionQueue,
    mut tool_opt: Option<&mut ActiveToolState>,
) -> Option<Rect> {
    let target_entity = chrome.context_menu_entity?;
    let ctx_planes: Vec<(String, DatumPlaneData)> = cad_objects
        .iter()
        .filter_map(|(_, o, _, pl)| {
            pl.map(|p| {
                let mut d = p.clone();
                if d.uid == 0 {
                    d.uid = o.created_order.max(1);
                }
                (o.name.clone(), d)
            })
        })
        .collect();
    let Ok((_, mut obj, _, _)) = cad_objects.get_mut(target_entity) else {
        chrome.context_menu_entity = None;
        return None;
    };

    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        if chrome.context_menu_mat_expanded {
            chrome.context_menu_mat_expanded = false;
        } else {
            chrome.context_menu_entity = None;
            return None;
        }
    }

    let pal = active_palette(ctx);
    let vp = ctx.viewport_rect();
    let menu_w = 348.0;
    let max_h = (vp.height() - 48.0).clamp(240.0, 590.0);
    let est_h = if chrome.context_menu_mat_expanded {
        max_h
    } else {
        480.0_f32.min(max_h)
    };
    let pos = pos2(
        chrome
            .context_menu_pos
            .x
            .clamp(vp.left() + 12.0, (vp.right() - menu_w - 12.0).max(vp.left() + 12.0)),
        chrome
            .context_menu_pos
            .y
            .clamp(vp.top() + 12.0, (vp.bottom() - est_h - 12.0).max(vp.top() + 12.0)),
    );

    let frame = egui::Frame::NONE
        .fill(pal.surface)
        .corner_radius(CornerRadius::from(metrics::MENU_RADIUS))
        .inner_margin(egui::Margin::same(12))
        .stroke(Stroke::NONE);

    let mut close_menu = false;
    let menu_resp = egui::Area::new(egui::Id::new("cad_object_context_menu"))
        .order(egui::Order::Foreground)
        .fixed_pos(pos)
        .show(ctx, |ui| {
            frame.show(ui, |ui| {
                let inner_w = menu_w - 24.0;
                ui.set_min_width(inner_w);
                ui.set_max_width(inner_w);

                egui::ScrollArea::vertical()
                    .id_salt(("ctx_menu_scroll", target_entity))
                    .max_height(max_h - 24.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        let content_frame = egui::Frame::NONE.inner_margin(egui::Margin {
                            left: 0,
                            right: 12,
                            top: 0,
                            bottom: 2,
                        });
                        content_frame.show(ui, |ui| {
                            let row_content_w = (inner_w - 12.0).max(240.0);
                            ui.set_min_width(row_content_w);
                            ui.set_max_width(row_content_w);
                            ui.spacing_mut().item_spacing.y = 7.0;

                        // Header: Object kind icon, name, meta, Reset Overrides
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(obj.kind.icon())
                                    .font(icon_font(16.0))
                                    .color(pal.accent_primary),
                            );
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 0.0;
                                ui.label(
                                    egui::RichText::new(obj.name.clone())
                                        .font(text_font(14.0))
                                        .strong()
                                        .color(pal.text_primary),
                                );
                                ui.label(
                                    egui::RichText::new(format!(
                                        "{} · {}",
                                        obj.kind.label(),
                                        obj.created_label()
                                    ))
                                    .font(text_font(10.5))
                                    .color(pal.text_muted),
                                );
                            });
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.add_space(6.0);
                                    if obj.has_any_override()
                                        && ShredderPillButton::new("Reset")
                                            .icon(icons::ARROW_COUNTER_CLOCKWISE)
                                            .accent(ShredderAccent::Blue)
                                            .height(26.0)
                                            .show(ui)
                                            .clicked()
                                    {
                                        obj.reset_overrides();
                                    }
                                },
                            );
                        });

                        crate::ui::shredder_divider(ui);

                        // Selectable & Visibility toggles
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new("Visible")
                                    .font(text_font(12.5))
                                    .color(pal.text_primary),
                            );
                            ShredderSwitch::new(&mut obj.visible)
                                .size(22.0)
                                .show(ui);
                            ui.add_space(12.0);
                            ui.label(
                                egui::RichText::new("Selectable")
                                    .font(text_font(12.5))
                                    .color(pal.text_primary),
                            );
                            ShredderSwitch::new(&mut obj.selectable)
                                .size(22.0)
                                .show(ui);
                        });

                        // CAD Quick Actions: two clean non-overlapping pill rows
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                            if matches!(obj.kind, CadObjectKind::Sketch | CadObjectKind::Plane)
                                && ShredderPillButton::new(if obj.kind == CadObjectKind::Sketch {
                                    "Edit Sketch"
                                } else {
                                    "Edit Plane"
                                })
                                .icon(if obj.kind == CadObjectKind::Sketch {
                                    icons::BEZIER_CURVE
                                } else {
                                    icons::PARALLELOGRAM
                                })
                                .accent(ShredderAccent::Green)
                                .height(28.0)
                                .show(ui)
                                .clicked()
                            {
                                chrome.workspace_mode = WORKSPACE_MODE_SKETCH;
                                if let Some(ref mut t) = tool_opt {
                                    t.workspace_mode = WORKSPACE_MODE_SKETCH;
                                    t.edit_entity_requested = Some(target_entity);
                                }
                                close_menu = true;
                            }
                            if ShredderPillButton::new("Frame")
                                .icon(icons::MAGNIFYING_GLASS_PLUS)
                                .accent(ShredderAccent::Blue)
                                .height(28.0)
                                .show(ui)
                                .clicked()
                            {
                                cad_actions.push(CadObjectAction::Frame(target_entity));
                            }
                            if ShredderPillButton::new("Duplicate")
                                .icon(icons::COPY)
                                .accent(ShredderAccent::Blue)
                                .height(28.0)
                                .show(ui)
                                .clicked()
                            {
                                cad_actions.push(CadObjectAction::Duplicate(target_entity));
                                close_menu = true;
                            }
                            if ShredderPillButton::new("Rename")
                                .icon(icons::PENCIL_SIMPLE)
                                .accent(ShredderAccent::Blue)
                                .height(28.0)
                                .show(ui)
                                .clicked()
                            {
                                chrome.renaming_entity = Some(target_entity);
                                chrome.rename_buf = obj.name.clone();
                                chrome.rename_focus_requested = true;
                                close_menu = true;
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            if ShredderPillButton::new("Isolate")
                                .icon(icons::FUNNEL)
                                .accent(ShredderAccent::Blue)
                                .height(28.0)
                                .show(ui)
                                .clicked()
                            {
                                cad_actions.push(CadObjectAction::Isolate(target_entity));
                            }
                            if ShredderPillButton::new("Show All")
                                .icon(icons::EYE)
                                .accent(ShredderAccent::Blue)
                                .height(28.0)
                                .show(ui)
                                .clicked()
                            {
                                cad_actions.push(CadObjectAction::ShowAll);
                            }
                            if ShredderPillButton::new("Delete")
                                .icon(icons::TRASH)
                                .accent(ShredderAccent::Red)
                                .height(28.0)
                                .show(ui)
                                .clicked()
                            {
                                cad_actions.push(CadObjectAction::Delete(target_entity));
                                close_menu = true;
                            }
                        });

                        if obj.kind == CadObjectKind::Sketch {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                if ShredderPillButton::new("Mirror Sketch...")
                                    .icon(icons::PARALLELOGRAM)
                                    .accent(ShredderAccent::Blue)
                                    .selected(chrome.context_menu_mirror_expanded)
                                    .height(26.0)
                                    .show(ui)
                                    .clicked()
                                {
                                    chrome.context_menu_mirror_expanded =
                                        !chrome.context_menu_mirror_expanded;
                                }
                            });
                            if chrome.context_menu_mirror_expanded {
                                egui::Frame::NONE
                                    .fill(pal.card_bottom)
                                    .corner_radius(CornerRadius::from(10.0))
                                    .inner_margin(egui::Margin::same(8))
                                    .show(ui, |ui| {
                                        let inner_w = (row_content_w - 16.0).max(160.0);
                                        ui.set_min_width(inner_w);
                                        ui.spacing_mut().item_spacing.y = 6.0;
                                        let mut plane_specs: Vec<(String, crate::cad_sketch::MirrorPlaneSpec)> = vec![
                                            ("XY Plane".to_owned(), crate::cad_sketch::MirrorPlaneSpec::XY),
                                            ("YZ Plane".to_owned(), crate::cad_sketch::MirrorPlaneSpec::YZ),
                                            ("XZ Plane".to_owned(), crate::cad_sketch::MirrorPlaneSpec::XZ),
                                        ];
                                        for (pname, pdata) in &ctx_planes {
                                            let (o, _, _, n) = pdata.world_axes();
                                            plane_specs.push((
                                                format!("Plane · {pname}"),
                                                crate::cad_sketch::MirrorPlaneSpec::CustomPlane {
                                                    plane_name: pname.clone(),
                                                    origin: o.to_array(),
                                                    normal: n.to_array(),
                                                    plane_uid: (pdata.uid != 0).then_some(pdata.uid),
                                                },
                                            ));
                                        }
                                        let max_pi = plane_specs.len().saturating_sub(1);
                                        if chrome.context_menu_mirror_plane_idx > max_pi {
                                            chrome.context_menu_mirror_plane_idx = 0;
                                        }
                                        ui.horizontal_wrapped(|ui| {
                                            ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                                            for (idx, (lbl, _)) in plane_specs.iter().enumerate() {
                                                if ShredderPillButton::new(lbl)
                                                    .accent(ShredderAccent::Blue)
                                                    .selected(chrome.context_menu_mirror_plane_idx == idx)
                                                    .height(24.0)
                                                    .show(ui)
                                                    .clicked()
                                                {
                                                    chrome.context_menu_mirror_plane_idx = idx;
                                                }
                                            }
                                        });
                                        ui.horizontal(|ui| {
                                            ShredderCheckbox::new(
                                                &mut chrome.context_menu_mirror_dependent,
                                                "Dependent",
                                            )
                                            .box_size(16.0)
                                            .show(ui);
                                            if ShredderPillButton::new("Create Mirror")
                                                .icon(icons::CHECK)
                                                .accent(ShredderAccent::Green)
                                                .height(24.0)
                                                .show(ui)
                                                .clicked()
                                            {
                                                let (_, spec) = plane_specs
                                                    [chrome.context_menu_mirror_plane_idx]
                                                    .clone();
                                                cad_actions.push(
                                                    CadObjectAction::CreateMirrorSketch {
                                                        source: Some(target_entity),
                                                        plane: spec,
                                                        dependent: chrome.context_menu_mirror_dependent,
                                                    },
                                                );
                                                chrome.context_menu_mirror_expanded = false;
                                                close_menu = true;
                                            }
                                        });
                                    });
                            }
                        }

                        crate::ui::shredder_divider(ui);

                        let mut host = PropertyPickerHost {
                            color_picker: &mut chrome.color_picker,
                            color_picker_target: &mut chrome.color_picker_target,
                            color_picker_prev_override: &mut chrome.color_picker_prev_override,
                            mat_expanded: &mut chrome.context_menu_mat_expanded,
                            mat_search: &mut chrome.context_menu_mat_search,
                        };
                        render_object_property_sections(
                            ui,
                            "ctx",
                            target_entity,
                            &mut obj,
                            display,
                            global_material,
                            mat_previews,
                            &mut host,
                        );
                        });
                    });
            });
        });

    let menu_rect = menu_resp.response.rect;
    let clicked_outside = !chrome.color_picker.open
        && ctx.input(|i| {
            let ptr = i.pointer.interact_pos();
            (i.pointer.primary_pressed()
                || i.pointer.button_pressed(egui::PointerButton::Middle))
                && ptr.is_some_and(|p| !menu_rect.contains(p))
        });

    if close_menu || clicked_outside {
        chrome.context_menu_entity = None;
    }

    Some(menu_rect)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene_objects::CadObjectKind;
    use crate::ui::setup_shredder_ui;

    #[test]
    fn scene_directory_search_stays_strictly_inside_left_card() {
        let ctx = egui::Context::default();
        setup_shredder_ui(&ctx);
        let mut chrome = WindowChromeState::default();
        let mut actions = CadObjectActionQueue::default();

        for (vw, vh, count) in [(1440.0_f32, 900.0_f32, 1), (800.0, 600.0, 25), (1920.0, 1080.0, 0)] {
            let margin = (vh * 0.015).clamp(10.0, 16.0);
            let side_w = (vw * 0.21).clamp(232.0, 304.0);
            let left_rect =
                Rect::from_min_max(pos2(margin, 140.0), pos2(margin + side_w, vh - margin));
            let mut objs: Vec<CadSceneObject> = (0..count)
                .map(|i| {
                    CadSceneObject::with_timestamp(
                        format!("Object_{i}_Long_Name_For_Overflow_Check"),
                        CadObjectKind::PackedSolid,
                        i as u64,
                        "11:39:40".into(),
                        "04/12/26".into(),
                        "4/12/26".into(),
                    )
                })
                .collect();
            let mut slices: Vec<(Entity, &mut CadSceneObject)> = objs
                .iter_mut()
                .enumerate()
                .map(|(i, o)| (Entity::from_bits(100 + i as u64), o))
                .collect();

            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(vw, vh))),
                    ..Default::default()
                },
                |ui| {
                    let res = render_scene_objects_directory_items(
                        ui.ctx(),
                        left_rect,
                        &mut chrome,
                        CadMaterialKind::Default,
                        &mut slices,
                        &mut actions,
                        None,
                    );
                    let (area_rect, search_rect) = res.expect("directory rendered");
                    assert!(
                        search_rect.left() >= left_rect.left() + 20.0
                            && search_rect.right() <= left_rect.right() - 20.0
                            && search_rect.top() >= left_rect.top() + 50.0
                            && search_rect.bottom() <= left_rect.bottom() - 20.0,
                        "search_rect {search_rect:?} lacked margins inside left_rect {left_rect:?}"
                    );
                    assert!(
                        area_rect.bottom() <= left_rect.bottom(),
                        "area_rect {area_rect:?} overflowed left_rect {left_rect:?}"
                    );
                },
            );
            out.textures_delta.clear();
        }
    }

    #[test]
    fn navigation_help_dialog_renders_without_handle_pill() {
        let ctx = egui::Context::default();
        setup_shredder_ui(&ctx);
        let mut chrome = WindowChromeState::default();
        chrome.show_controls_help = true;

        let mut out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1440.0, 900.0))),
                ..Default::default()
            },
            |ui| {
                render_navigation_help_dialog(ui.ctx(), &mut chrome);
            },
        );
        // No 26x4 handle pill should be emitted inside any dialog shape.
        for clipped in &out.shapes {
            if let Shape::Rect(rs) = &clipped.shape {
                let sz = rs.rect.size();
                assert!(
                    !((sz.x - 26.0).abs() < 0.2 && (sz.y - 4.0).abs() < 0.2),
                    "unexpected collapse pill shape found in help dialog: {:?}",
                    rs.rect
                );
            }
        }
        out.textures_delta.clear();
    }
}
