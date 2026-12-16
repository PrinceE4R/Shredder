use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::Arc;

#[cfg(not(target_arch = "wasm32"))]
use bevy::math::CompassOctant;
use bevy::{app::AppExit, prelude::*};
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
use crate::cad_surface::{CadSurfaceData, SurfaceRecipe};
use crate::cad_io::{EmbeddedTextureData, ImportedMeshPayload};
use crate::cad_tools::{
    ActiveToolState, BottomToolMode, CapturedImportedMesh, CapturedReferenceImage,
    HistoryNodeCategory, PendingProjectLoad, SceneHistory, format_bytes_compact,
};
use crate::cad_tools_ui::{
    render_bottom_tool_bar, render_inline_constraint_editor, render_right_tool_card,
    render_viewport_tool_overlays,
};
use crate::hdri::{GlobalHdriState, HdriAction, HdriActionQueue, HdriPreviewTextures, HdriToastQueue};
use crate::project_file::{
    ProjectDialogChannel, ProjectDialogResult, SerializedDatumPlane, SerializedImportedMesh,
    SerializedReferenceImage, SerializedSketch, SerializedSurface, ShredderProjectArchive,
    ShredderProjectFile, content_hash_u32, load_project_archive, material_to_key,
    save_project_archive,
};
use crate::surface_tools::{SurfaceAction, SurfaceWorkbenchState};
use crate::surface_ui::{
    SelectedSurfaceUiView, render_step_export_modal, render_surface_gap_dialog,
    render_surface_right_inspector_section, render_surface_right_panel_footer,
    render_surface_viewport_gn_badges, surface_right_panel_footer_active,
};
use crate::svg::rasterize_svg_to_image;
use crate::ui::{
    ColorPickerOutcome, ExpandMode, GlobalColorPickerState, ShredderAccent, ShredderBadge,
    ShredderButton, ShredderCheckbox, ShredderColorPicker, ShredderDialog, ShredderMenuEntry,
    ShredderThemeState, ShredderToastQueue, active_palette, apply_theme_state, metrics,
    paint_frosted_modal_backdrop, palette, save_theme_settings, set_modal_blur_texture,
    show_global_color_picker_dialog, show_menu_popup, shredder_divider, text_font,
    theme::vertical_gradient_shape,
};
use crate::setup_tools::{
    ImportedMeshData, ReferenceImageData, SetupAction, SetupWorkbenchState,
    render_setup_right_card, render_shared_collapse_caret,
};
use crate::view_cube::{
    HdriToolbarContext, WORKSPACE_MODE_OBSERVE, WORKSPACE_MODE_SETUP, WORKSPACE_MODE_SKETCH,
    WORKSPACE_MODE_SURFACE, normalize_workspace_mode, render_viewport_toolbar,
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
            .add_systems(
                Update,
                (
                    handle_borderless_window_resize,
                    update_project_dirty_system,
                    handle_window_close_requests_system.after(update_project_dirty_system),
                ),
            );
    }
}

use crate::materials::{
    CadMaterialKind, MaterialPreviewTextures, paint_material_sphere_preview,
    render_material_picker_list,
};
use crate::scene_objects::{
    CadObjectAction, CadObjectActionQueue, CadObjectKind, CadPrimitivePreset, CadSceneObject,
    GlobalMaterialState, LocalViewModes,
};
use crate::ui::{
    ShredderNumberField, ShredderPillButton, ShredderSegmentedControl, ShredderSlider,
    ShredderSwitch, ShredderTextField, icon_font, lerp_color,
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UnsavedConfirmPurpose {
    CloseApp,
    OpenProjectDialog,
    OpenProjectPath(PathBuf),
    NewScene,
}

#[derive(Resource)]
pub struct WindowChromeState {
    pub maximized: bool,
    pub zen_mode: bool,
    pub left_panel_open: bool,
    pub right_panel_open: bool,
    pub left_panel_width: f32,
    pub right_panel_width: f32,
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
    pub top_search_focus_req: bool,
    pub dir_group_sketches_open: bool,
    pub dir_group_planes_open: bool,
    pub dir_group_solids_open: bool,
    pub dir_group_refs_open: bool,
    pub inspector_mat_expanded: bool,
    pub inspector_mat_search: String,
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
    pub context_menu_array_tab: usize,
    pub context_menu_linear_count: i32,
    pub context_menu_linear_step: [f32; 3],
    pub context_menu_polar_count: i32,
    pub context_menu_polar_angle_deg: f32,
    pub context_menu_polar_axis_idx: usize,
    pub context_menu_polar_center: [f32; 3],
    pub history_tree_open: bool,
    pub history_tree_opened_at: f64,
    pub history_pan: egui::Vec2,
    pub history_zoom: f32,
    pub history_selected_node: Option<u64>,
    pub history_search: String,
    pub top_bar_rect: Option<Rect>,
    pub top_bar_interactive_rects: Vec<Rect>,
    pub last_top_bar_click_time: f64,
    pub last_win11_rounded_state: Option<bool>,
    pub project_dirty: bool,
    pub close_confirm_open: bool,
    pub unsaved_purpose: Option<UnsavedConfirmPurpose>,
    pub pending_after_save: Option<UnsavedConfirmPurpose>,
    pub bypass_dirty_on_next_open: bool,
    pub last_clean_scene_sig: Option<u64>,
    pub toasts: ShredderToastQueue,
}

impl Default for WindowChromeState {
    fn default() -> Self {
        Self {
            maximized: false,
            zen_mode: false,
            left_panel_open: true,
            right_panel_open: true,
            left_panel_width: 264.0,
            right_panel_width: 284.0,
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
            top_search_focus_req: false,
            dir_group_sketches_open: true,
            dir_group_planes_open: true,
            dir_group_solids_open: true,
            dir_group_refs_open: true,
            inspector_mat_expanded: false,
            inspector_mat_search: String::new(),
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
            context_menu_array_tab: 0,
            context_menu_linear_count: 3,
            context_menu_linear_step: [1.5, 0.0, 0.0],
            context_menu_polar_count: 6,
            context_menu_polar_angle_deg: 360.0,
            context_menu_polar_axis_idx: 2,
            context_menu_polar_center: [0.0, 0.0, 0.0],
            history_tree_open: false,
            history_tree_opened_at: -10.0,
            history_pan: egui::Vec2::ZERO,
            history_zoom: 1.0,
            history_selected_node: None,
            history_search: String::new(),
            top_bar_rect: None,
            top_bar_interactive_rects: Vec::new(),
            last_top_bar_click_time: -10.0,
            last_win11_rounded_state: None,
            project_dirty: false,
            close_confirm_open: false,
            unsaved_purpose: None,
            pending_after_save: None,
            bypass_dirty_on_next_open: false,
            last_clean_scene_sig: None,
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

#[cfg(target_os = "windows")]
fn apply_windows11_corner_preference(window_title: &str, maximized: bool) -> bool {
    const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
    const DWMWCP_DONOTROUND: u32 = 1;
    const DWMWCP_ROUND: u32 = 2;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn FindWindowW(lp_class_name: *const u16, lp_window_name: *const u16) -> isize;
        fn GetActiveWindow() -> isize;
    }
    #[link(name = "dwmapi")]
    unsafe extern "system" {
        fn DwmSetWindowAttribute(
            hwnd: isize,
            dw_attribute: u32,
            pv_attribute: *const std::ffi::c_void,
            cb_attribute: u32,
        ) -> i32;
    }

    let wide: Vec<u16> = window_title
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: Win32 FFI calls with valid null-terminated UTF-16 string and stack-allocated u32.
    unsafe {
        let mut hwnd = FindWindowW(std::ptr::null(), wide.as_ptr());
        if hwnd == 0 {
            hwnd = GetActiveWindow();
        }
        if hwnd == 0 {
            return false;
        }
        let pref: u32 = if maximized {
            DWMWCP_DONOTROUND
        } else {
            DWMWCP_ROUND
        };
        let hr = DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&pref as *const u32).cast(),
            std::mem::size_of::<u32>() as u32,
        );
        hr == 0
    }
}

/// Enables reliable native edge/corner drag-resizing, Windows 11 top-bar window dragging
/// (triggered directly on fresh mouse-down so OS drag capture succeeds), double-click maximize,
/// and native Windows 11 rounded corners when windowed.
#[cfg(not(target_arch = "wasm32"))]
fn handle_borderless_window_resize(
    mut window: Single<&mut Window>,
    mut chrome: ResMut<WindowChromeState>,
    mouse: Res<ButtonInput<MouseButton>>,
    time: Res<Time>,
) {
    #[cfg(target_os = "windows")]
    if chrome.last_win11_rounded_state != Some(chrome.maximized) {
        if apply_windows11_corner_preference(&window.title, chrome.maximized) {
            chrome.last_win11_rounded_state = Some(chrome.maximized);
        }
    }

    let Some(cursor) = window.cursor_position() else {
        return;
    };

    if !mouse.just_pressed(MouseButton::Left) {
        return;
    }

    // 1. Border/corner resize when windowed
    if !chrome.maximized {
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

        if let Some(dir) = octant {
            window.start_drag_resize(dir);
            return;
        }
    }

    // 2. Top-bar window drag & double-click maximize/restore (works on logo, brand text, and all gaps between buttons)
    let click_pos = pos2(cursor.x, cursor.y);
    if let Some(bar_rect) = chrome.top_bar_rect
        && bar_rect.contains(click_pos)
        && !chrome
            .top_bar_interactive_rects
            .iter()
            .any(|r| r.contains(click_pos))
    {
        let now = time.elapsed_secs_f64();
        if now - chrome.last_top_bar_click_time <= 0.35 {
            chrome.last_top_bar_click_time = -10.0;
            chrome.maximized = !chrome.maximized;
            window.set_maximized(chrome.maximized);
        } else {
            chrome.last_top_bar_click_time = now;
            window.start_drag_move();
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn handle_borderless_window_resize() {}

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

#[cfg(target_os = "windows")]
fn restore_and_focus_native_window(window_title: &str) {
    const SW_RESTORE: i32 = 9;
    #[link(name = "user32")]
    unsafe extern "system" {
        fn FindWindowW(lp_class_name: *const u16, lp_window_name: *const u16) -> isize;
        fn IsIconic(hwnd: isize) -> i32;
        fn ShowWindow(hwnd: isize, n_cmd_show: i32) -> i32;
        fn SetForegroundWindow(hwnd: isize) -> i32;
    }
    let wide: Vec<u16> = window_title
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: Win32 FFI calls with valid null-terminated UTF-16 window title.
    unsafe {
        let hwnd = FindWindowW(std::ptr::null(), wide.as_ptr());
        if hwnd != 0 {
            if IsIconic(hwnd) != 0 {
                ShowWindow(hwnd, SW_RESTORE);
            }
            SetForegroundWindow(hwnd);
        }
    }
}

fn open_unsaved_confirm(chrome: &mut WindowChromeState, purpose: UnsavedConfirmPurpose) {
    chrome.unsaved_purpose = Some(purpose);
    chrome.close_confirm_open = true;
    chrome.pending_after_save = None;
}

fn hash_sketch_for_dirty<H: std::hash::Hasher>(sk: &SketchData, h: &mut H) {
    use std::hash::Hash;
    sk.points.len().hash(h);
    for p in &sk.points {
        p[0].to_bits().hash(h);
        p[1].to_bits().hash(h);
        p[2].to_bits().hash(h);
    }
    sk.segments.len().hash(h);
    for seg in &sk.segments {
        seg.id.hash(h);
        (seg.kind as u8).hash(h);
        seg.closed.hash(h);
        seg.is_construction.hash(h);
        seg.point_indices.hash(h);
    }
    sk.chains.len().hash(h);
    sk.splits.len().hash(h);
    sk.blends.len().hash(h);
    sk.constraints.len().hash(h);
}

#[derive(bevy::ecs::system::SystemParam)]
pub struct DirtyTrackParams<'w, 's> {
    chrome: ResMut<'w, WindowChromeState>,
    tool: Option<Res<'w, ActiveToolState>>,
    surface_wb: Option<Res<'w, SurfaceWorkbenchState>>,
    history: Option<Res<'w, SceneHistory>>,
    load_queue: Option<Res<'w, PendingProjectLoad>>,
    cad_objects: Query<
        'w,
        's,
        (
            Entity,
            &'static CadSceneObject,
            Option<&'static SketchData>,
            Option<&'static DatumPlaneData>,
            Option<&'static CadSurfaceData>,
        ),
    >,
    setup_imgs: Query<'w, 's, (Entity, &'static ReferenceImageData)>,
    setup_meshes: Query<'w, 's, (Entity, &'static ImportedMeshData), Without<ReferenceImageData>>,
}

/// Continuously tracks whether scene geometry, properties, Setup items, active drafts,
/// or history differ from the clean loaded/saved baseline. Runs in `Update` BEFORE
/// `handle_window_close_requests_system` so taskbar/OS closes never miss unsaved work.
fn update_project_dirty_system(mut p: DirtyTrackParams) {
    use std::hash::{Hash, Hasher};

    let load_pending = p
        .load_queue
        .as_ref()
        .is_some_and(|lq| lq.replace_scene)
        || p.history
            .as_ref()
            .is_some_and(|h| h.pending_setup_restore.is_some());
    if load_pending {
        return;
    }

    let mut h = std::collections::hash_map::DefaultHasher::new();
    let active_sk_draft = p.tool.as_deref().and_then(|t| t.sketch_draft.as_ref());
    let active_pl_draft = p.tool.as_deref().and_then(|t| t.plane_draft.as_ref());

    let mut obj_rows: Vec<(u64, Entity, &CadSceneObject, Option<&SketchData>, Option<&DatumPlaneData>, Option<&CadSurfaceData>)> =
        p.cad_objects
            .iter()
            .map(|(e, o, sk, pl, sd)| (o.created_order, e, o, sk, pl, sd))
            .collect();
    obj_rows.sort_by_key(|(ord, _, o, _, _, _)| (*ord, o.name.clone()));
    for (ord, e, o, sk, pl, sd) in obj_rows {
        ord.hash(&mut h);
        o.name.hash(&mut h);
        o.visible.hash(&mut h);
        o.selectable.hash(&mut h);
        o.material_override.map(|m| m as u8).hash(&mut h);
        o.edge_color_override.hash(&mut h);
        o.edge_width_override.map(f32::to_bits).hash(&mut h);
        o.vertex_color_override.hash(&mut h);
        o.vertex_radius_override.map(f32::to_bits).hash(&mut h);
        if let Some(d) = active_sk_draft.filter(|d| d.editing_entity == Some(e)) {
            hash_sketch_for_dirty(&d.data, &mut h);
        } else if let Some(s) = sk {
            hash_sketch_for_dirty(s, &mut h);
        }
        if let Some(pd) = active_pl_draft.filter(|pd| pd.editing_entity == Some(e)) {
            pd.data.uid.hash(&mut h);
            for v in pd.data.offset_local {
                v.to_bits().hash(&mut h);
            }
            for v in pd.data.rotation_deg {
                v.to_bits().hash(&mut h);
            }
            pd.data.flip_normal.hash(&mut h);
            pd.data.size[0].to_bits().hash(&mut h);
            pd.data.size[1].to_bits().hash(&mut h);
        } else if let Some(pl) = pl {
            pl.uid.hash(&mut h);
            for v in pl.offset_local {
                v.to_bits().hash(&mut h);
            }
            for v in pl.rotation_deg {
                v.to_bits().hash(&mut h);
            }
            pl.flip_normal.hash(&mut h);
            pl.size[0].to_bits().hash(&mut h);
            pl.size[1].to_bits().hash(&mut h);
        }
        if let Some(s) = sd {
            s.revision.hash(&mut h);
            s.auto_smooth.hash(&mut h);
            s.tessellation_quality.hash(&mut h);
        }
    }
    if let Some(d) = active_sk_draft.filter(|d| d.editing_entity.is_none() && !d.data.is_empty()) {
        hash_sketch_for_dirty(&d.data, &mut h);
    }
    if let Some(pd) = active_pl_draft.filter(|pd| pd.editing_entity.is_none()) {
        pd.data.uid.hash(&mut h);
        pd.data.size[0].to_bits().hash(&mut h);
        pd.data.size[1].to_bits().hash(&mut h);
    }
    if p.surface_wb.as_ref().is_some_and(|wb| wb.freedom_edit.is_some()) {
        1u8.hash(&mut h);
    }

    let mut setup_sig: Vec<(u64, [u32; 9])> = Vec::new();
    for (e, img) in p.setup_imgs.iter() {
        setup_sig.push((
            e.to_bits(),
            [
                img.width_m.to_bits(),
                img.height_m.to_bits(),
                img.opacity.to_bits(),
                img.position[0].to_bits(),
                img.position[1].to_bits(),
                img.position[2].to_bits(),
                img.rotation_deg[0].to_bits(),
                img.rotation_deg[1].to_bits(),
                img.scale.to_bits(),
            ],
        ));
    }
    for (e, im) in p.setup_meshes.iter() {
        setup_sig.push((
            e.to_bits(),
            [
                im.position[0].to_bits(),
                im.position[1].to_bits(),
                im.position[2].to_bits(),
                im.rotation_deg[0].to_bits(),
                im.rotation_deg[1].to_bits(),
                im.rotation_deg[2].to_bits(),
                im.scale[0].to_bits(),
                im.scale[1].to_bits(),
                im.scale[2].to_bits(),
            ],
        ));
    }
    setup_sig.sort_by_key(|r| r.0);
    setup_sig.hash(&mut h);

    if let Some(ref hist) = p.history {
        hist.seq_counter.hash(&mut h);
        hist.generation.hash(&mut h);
        hist.current_id.hash(&mut h);
        hist.live_matches_current.hash(&mut h);
    }

    let scene_sig = h.finish();
    match p.chrome.last_clean_scene_sig {
        None => {
            p.chrome.last_clean_scene_sig = Some(scene_sig);
        }
        Some(clean_sig) if clean_sig != scene_sig => {
            p.chrome.project_dirty = true;
        }
        _ => {}
    }
}

/// Intercepts OS window close requests (Windows taskbar "Close window", Linux taskbar/WM close,
/// macOS Dock Quit, and Alt+F4) even when unfocused or minimized, restoring the window to show
/// the Unsaved Changes dialog before exiting.
fn handle_window_close_requests_system(
    mut close_requests: MessageReader<bevy::window::WindowCloseRequested>,
    keys: Option<Res<ButtonInput<KeyCode>>>,
    mut window: Single<&mut Window>,
    mut chrome: ResMut<WindowChromeState>,
    mut app_exit: MessageWriter<AppExit>,
    mut redraw: MessageWriter<bevy::window::RequestRedraw>,
) {
    let mut close_requested = false;
    for _ in close_requests.read() {
        close_requested = true;
    }
    #[cfg(not(target_arch = "wasm32"))]
    if !close_requested
        && let Some(ref k) = keys
        && (k.pressed(KeyCode::AltLeft) || k.pressed(KeyCode::AltRight))
        && k.just_pressed(KeyCode::F4)
    {
        close_requested = true;
    }
    if !close_requested {
        return;
    }

    if chrome.project_dirty {
        open_unsaved_confirm(&mut chrome, UnsavedConfirmPurpose::CloseApp);
        window.set_minimized(false);
        window.visible = true;
        #[cfg(target_os = "windows")]
        restore_and_focus_native_window(&window.title);
        redraw.write(bevy::window::RequestRedraw);
    } else {
        app_exit.write(AppExit::Success);
    }
}

/// Triggers the canonical Edit (pencil icon) workflow for `entity` across Sketches, Datum Planes,
/// Surfaces, and Setup Images/Meshes. When `switch_workspace` is true (e.g. Scene Explorer click),
/// switches to that item's editor workspace; otherwise stays in the current workspace mode.
#[allow(clippy::too_many_arguments)]
fn trigger_pencil_edit_for_entity(
    entity: Entity,
    kind: CadObjectKind,
    is_parametric_surface: bool,
    switch_workspace: bool,
    chrome: &mut WindowChromeState,
    cad_actions: &mut CadObjectActionQueue,
    tool_opt: Option<&mut ActiveToolState>,
    surface_wb: Option<&mut SurfaceWorkbenchState>,
    setup_wb: Option<&mut SetupWorkbenchState>,
) {
    chrome.right_panel_open = true;
    if matches!(kind, CadObjectKind::Sketch | CadObjectKind::Plane) {
        if switch_workspace {
            chrome.workspace_mode = WORKSPACE_MODE_SKETCH;
        }
        if let Some(t) = tool_opt {
            if switch_workspace {
                t.workspace_mode = WORKSPACE_MODE_SKETCH;
            }
            t.edit_entity_requested = Some(entity);
        }
    } else if kind == CadObjectKind::Surface {
        cad_actions.push(CadObjectAction::SelectOnly(Some(entity)));
        if let Some(wb) = surface_wb {
            if !is_parametric_surface {
                wb.push_action(SurfaceAction::EnterFreedomEdit(entity));
            } else {
                wb.push_action(SurfaceAction::OpenSurfaceEditor(entity));
            }
        }
        if switch_workspace {
            chrome.workspace_mode = WORKSPACE_MODE_SURFACE;
            if let Some(t) = tool_opt {
                t.workspace_mode = WORKSPACE_MODE_SURFACE;
            }
        }
    } else if kind.is_setup_only() {
        cad_actions.push(CadObjectAction::SelectOnly(Some(entity)));
        if let Some(swb) = setup_wb {
            swb.push_action(SetupAction::SelectForEdit(entity));
        }
        if switch_workspace {
            chrome.workspace_mode = WORKSPACE_MODE_SETUP;
            if let Some(t) = tool_opt {
                t.workspace_mode = WORKSPACE_MODE_SETUP;
            }
        }
    }
}

#[derive(bevy::ecs::system::SystemParam)]
pub struct AppUiMiscParams<'w> {
    app_exit: MessageWriter<'w, AppExit>,
    project_dialogs: Option<ResMut<'w, ProjectDialogChannel>>,
    redraw: Option<MessageWriter<'w, bevy::window::RequestRedraw>>,
    keys: Option<Res<'w, ButtonInput<KeyCode>>>,
}

#[derive(bevy::ecs::system::SystemParam)]
pub struct CadToolsUiParams<'w, 's> {
    tool: Option<ResMut<'w, ActiveToolState>>,
    surface_wb: Option<ResMut<'w, SurfaceWorkbenchState>>,
    setup_wb: Option<ResMut<'w, SetupWorkbenchState>>,
    history: Option<ResMut<'w, SceneHistory>>,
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
            Option<&'static mut CadSurfaceData>,
        ),
    >,
    setup_imgs: Query<'w, 's, (Entity, &'static mut ReferenceImageData)>,
    setup_meshes: Query<'w, 's, (Entity, &'static mut ImportedMeshData), Without<ReferenceImageData>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ProjectFileAction {
    NewScene,
    NewSceneConfirmed,
    OpenDialog,
    OpenDialogConfirmed,
    Save,
    SaveAsDialog,
    ExportStep,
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
    set_modal_blur_texture(ctx, blur_tex);
    let margin = (vp_w.min(vp_h) * 0.014).clamp(8.0, 18.0);
    let top_h = (vp_h * 0.064).clamp(46.0, 58.0);
    let btn_h = (top_h * 0.62).clamp(30.0, 36.0);
    let btn_spacing = (btn_h * 1.56).max(48.0);
    let left_pad = margin + 6.0;
    let right_pad = margin + 4.0;

    let mut ui_rects: Vec<Rect> = Vec::with_capacity(6);

    // Global viewport chrome hotkeys: `Tab` edits selected entity (pencil icon shortcut) in Sketch / Surface / Setup,
    // `H` toggles Zen Focus Mode; `Ctrl+H` toggles History Tree; `?` toggles Shortcuts Help.
    let surface_modal_open = tool_params
        .surface_wb
        .as_ref()
        .is_some_and(|w| w.step_modal.open || w.gap_dialog.is_some());
    let modal_blocking = Popup::is_any_open(ctx)
        || chrome.close_confirm_open
        || chrome.show_controls_help
        || chrome.color_picker.open
        || chrome.history_tree_open
        || surface_modal_open;
    if !ctx.egui_wants_keyboard_input() && !modal_blocking {
        let tab_edit = misc_params.keys.as_ref().is_some_and(|keys| {
            let no_mods = !keys.pressed(KeyCode::ControlLeft)
                && !keys.pressed(KeyCode::ControlRight)
                && !keys.pressed(KeyCode::AltLeft)
                && !keys.pressed(KeyCode::AltRight)
                && !keys.pressed(KeyCode::SuperLeft)
                && !keys.pressed(KeyCode::SuperRight)
                && !keys.pressed(KeyCode::ShiftLeft)
                && !keys.pressed(KeyCode::ShiftRight);
            no_mods && keys.just_pressed(KeyCode::Tab)
        });
        let (toggle_zen, toggle_history, toggle_help) = ctx.input(|i| {
            let no_ctrl_alt = !i.modifiers.ctrl && !i.modifiers.command && !i.modifiers.alt;
            let ctrl_only = (i.modifiers.ctrl || i.modifiers.command) && !i.modifiers.alt && !i.modifiers.shift;
            let zen = no_ctrl_alt && !i.modifiers.shift && i.key_pressed(egui::Key::H);
            let hist = ctrl_only && i.key_pressed(egui::Key::H);
            let help = no_ctrl_alt
                && (i.key_pressed(egui::Key::Questionmark)
                    || (i.modifiers.shift && i.key_pressed(egui::Key::Slash)));
            (zen, hist, help)
        });
        if tab_edit {
            match chrome.workspace_mode {
                WORKSPACE_MODE_SKETCH => {
                    let sel_sk: Option<(Entity, CadObjectKind)> = tool_params
                        .cad_objects
                        .iter()
                        .find(|(_, o, _, _, _)| {
                            o.selected && matches!(o.kind, CadObjectKind::Sketch | CadObjectKind::Plane)
                        })
                        .map(|(e, o, _, _, _)| (e, o.kind));
                    let editing_active = tool_params
                        .tool
                        .as_ref()
                        .is_some_and(|t| t.sketch_draft.is_some() || t.plane_draft.is_some());
                    if let Some((ent, kind)) = sel_sk {
                        let already_this = tool_params
                            .tool
                            .as_ref()
                            .is_some_and(|t| t.is_editing_entity(ent));
                        if editing_active && already_this {
                            if let Some(ref mut t) = tool_params.tool {
                                t.switch_mode_requested = Some(BottomToolMode::Select);
                            }
                        } else {
                            trigger_pencil_edit_for_entity(
                                ent,
                                kind,
                                false,
                                false,
                                &mut chrome,
                                &mut cad_actions,
                                tool_params.tool.as_deref_mut(),
                                None,
                                None,
                            );
                        }
                    } else if editing_active {
                        if let Some(ref mut t) = tool_params.tool {
                            t.switch_mode_requested = Some(BottomToolMode::Select);
                        }
                    } else {
                        chrome.toasts.push(
                            ctx,
                            icons::PENCIL_SIMPLE,
                            "Select a Sketch or Datum Plane to edit",
                            ShredderAccent::Blue,
                        );
                    }
                }
                WORKSPACE_MODE_SURFACE => {
                    let sel_surf: Option<(Entity, bool)> = tool_params
                        .cad_objects
                        .iter()
                        .find(|(_, o, _, _, sd)| o.selected && sd.is_some())
                        .map(|(e, _, _, _, sd)| {
                            (e, sd.is_none_or(|s| s.recipe.is_parametric()))
                        });
                    let in_freedom = tool_params
                        .surface_wb
                        .as_ref()
                        .is_some_and(|wb| wb.freedom_edit.is_some());
                    let cur_editor = tool_params
                        .surface_wb
                        .as_ref()
                        .and_then(|wb| wb.editing_surface_entity);
                    if in_freedom {
                        if let Some(ref mut wb) = tool_params.surface_wb {
                            wb.push_action(SurfaceAction::ConfirmFreedomEdit);
                        }
                    } else if let Some((ent, is_param)) = sel_surf {
                        if cur_editor == Some(ent) {
                            if let Some(ref mut wb) = tool_params.surface_wb {
                                wb.push_action(SurfaceAction::CloseSurfaceEditor);
                            }
                        } else {
                            trigger_pencil_edit_for_entity(
                                ent,
                                CadObjectKind::Surface,
                                is_param,
                                false,
                                &mut chrome,
                                &mut cad_actions,
                                tool_params.tool.as_deref_mut(),
                                tool_params.surface_wb.as_deref_mut(),
                                None,
                            );
                        }
                    } else if cur_editor.is_some() {
                        if let Some(ref mut wb) = tool_params.surface_wb {
                            wb.push_action(SurfaceAction::CloseSurfaceEditor);
                        }
                    } else {
                        chrome.toasts.push(
                            ctx,
                            icons::PENCIL_SIMPLE,
                            "Select a Surface to edit",
                            ShredderAccent::Blue,
                        );
                    }
                }
                WORKSPACE_MODE_SETUP => {
                    let sel_setup: Option<(Entity, CadObjectKind)> = tool_params
                        .cad_objects
                        .iter()
                        .find(|(_, o, _, _, _)| o.selected && o.kind.is_setup_only())
                        .map(|(e, o, _, _, _)| (e, o.kind));
                    let active_setup_tool = tool_params
                        .setup_wb
                        .as_ref()
                        .map(|wb| wb.active_tool)
                        .unwrap_or(crate::setup_tools::SetupToolKind::Idle);
                    let cur_setup_sel = tool_params
                        .setup_wb
                        .as_ref()
                        .and_then(|wb| wb.selected_entity);
                    if active_setup_tool != crate::setup_tools::SetupToolKind::Idle {
                        if let Some((ent, kind)) = sel_setup
                            && cur_setup_sel != Some(ent)
                        {
                            trigger_pencil_edit_for_entity(
                                ent,
                                kind,
                                false,
                                false,
                                &mut chrome,
                                &mut cad_actions,
                                tool_params.tool.as_deref_mut(),
                                None,
                                tool_params.setup_wb.as_deref_mut(),
                            );
                        } else if let Some(ref mut swb) = tool_params.setup_wb {
                            if active_setup_tool == crate::setup_tools::SetupToolKind::CalibrateImage {
                                swb.push_action(SetupAction::CancelCalibration);
                            } else {
                                swb.push_action(SetupAction::ExitActiveSession);
                            }
                        }
                    } else if let Some((ent, kind)) = sel_setup {
                        trigger_pencil_edit_for_entity(
                            ent,
                            kind,
                            false,
                            false,
                            &mut chrome,
                            &mut cad_actions,
                            tool_params.tool.as_deref_mut(),
                            None,
                            tool_params.setup_wb.as_deref_mut(),
                        );
                    } else {
                        chrome.toasts.push(
                            ctx,
                            icons::PENCIL_SIMPLE,
                            "Select an Image or Mesh to edit",
                            ShredderAccent::Blue,
                        );
                    }
                }
                _ => {
                    chrome.toasts.push(
                        ctx,
                        icons::PENCIL_SIMPLE,
                        "Switch to Sketch, Surface, or Setup Mode to edit with Tab",
                        ShredderAccent::Blue,
                    );
                }
            }
            if let Some(ref mut redraw) = misc_params.redraw {
                redraw.write(bevy::window::RequestRedraw);
            }
        }
        if toggle_zen {
            chrome.zen_mode = !chrome.zen_mode;
            let (zen_icon, zen_msg) = if chrome.zen_mode {
                (icons::EYE_SLASH, "Zen Focus Mode on (H to restore)")
            } else {
                (icons::EYE, "Zen Focus Mode off")
            };
            chrome.toasts.push(ctx, zen_icon, zen_msg, ShredderAccent::Blue);
            if let Some(ref mut redraw) = misc_params.redraw {
                redraw.write(bevy::window::RequestRedraw);
            }
        }
        if toggle_history {
            let now = ctx.input(|i| i.time);
            if chrome.history_tree_open {
                if now - chrome.history_tree_opened_at > 0.30 {
                    chrome.history_tree_open = false;
                }
            } else {
                chrome.history_tree_open = true;
                chrome.history_tree_opened_at = now;
            }
            if let Some(ref mut redraw) = misc_params.redraw {
                redraw.write(bevy::window::RequestRedraw);
            }
        }
        if toggle_help {
            chrome.show_controls_help = !chrome.show_controls_help;
            if let Some(ref mut redraw) = misc_params.redraw {
                redraw.write(bevy::window::RequestRedraw);
            }
        }
    }

    // -------------------------------------------------------------------------
    // 1. TOP BAR (100% opaque, borderless, sharp corners)
    // -------------------------------------------------------------------------
    let top_rect = Rect::from_min_size(vp.min, vec2(vp_w, top_h));
    ui_rects.push(top_rect);

    let mut pending_file_action: Option<ProjectFileAction> = None;
    let mut top_interactive_rects: Vec<Rect> = Vec::with_capacity(14);

    egui::Area::new("shredder_top_bar".into())
        .order(egui::Order::Middle)
        .fixed_pos(top_rect.min)
        .show(ctx, |ui| {
            let rounding = if chrome.maximized || cfg!(target_arch = "wasm32") {
                CornerRadius::ZERO
            } else {
                CornerRadius {
                    nw: 8,
                    ne: 8,
                    sw: 0,
                    se: 0,
                }
            };
            ui.painter().add(vertical_gradient_shape(
                ctx,
                top_rect,
                rounding,
                pal.card_top,
                pal.card_bottom,
            ));

            let expand_half = btn_h * 0.625;
            #[cfg(not(target_arch = "wasm32"))]
            let right_btn_count = 6.0_f32;
            #[cfg(target_arch = "wasm32")]
            let right_btn_count = 3.0_f32;
            let controls_reserve = btn_h * right_btn_count
                + btn_spacing * (right_btn_count - 1.0)
                + right_pad
                + expand_half
                + 14.0;
            let mut left_cluster_end_x = top_rect.left() + left_pad;
            let mut theme_btn_resp: Option<egui::Response> = None;
            let mut zen_btn_resp: Option<egui::Response> = None;

            if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::F)) {
                chrome.zen_mode = false;
                chrome.left_panel_open = true;
                chrome.top_search_focus_req = true;
            }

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
                        + btn_h * 5.0
                        + btn_spacing * 4.0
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
                            tool_params.tool.as_deref_mut(),
                            &mut top_interactive_rects,
                        );
                    } else {
                        left_cluster_end_x = logo_end_x + 14.0;
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add_space(right_pad);
                        ui.spacing_mut().item_spacing.x = btn_spacing;

                        #[cfg(not(target_arch = "wasm32"))]
                        {
                            let close_resp = ShredderButton::new(icons::X_CIRCLE, "Close")
                                .accent(ShredderAccent::Red)
                                .height(btn_h)
                                .expand_mode(ExpandMode::FromCenter)
                                .clamp_right(true)
                                .show(ui);
                            top_interactive_rects.push(close_resp.rect);
                            if close_resp.clicked() {
                                if chrome.project_dirty {
                                    open_unsaved_confirm(&mut chrome, UnsavedConfirmPurpose::CloseApp);
                                } else {
                                    misc_params.app_exit.write(AppExit::Success);
                                }
                            }

                            let max_label =
                                if chrome.maximized { "Restore" } else { "Maximize" };
                            let max_resp = ShredderButton::new(icons::SQUARE, max_label)
                                .accent(ShredderAccent::Blue)
                                .height(btn_h)
                                .expand_mode(ExpandMode::FromCenter)
                                .show(ui);
                            top_interactive_rects.push(max_resp.rect);
                            if max_resp.clicked() {
                                chrome.maximized = !chrome.maximized;
                                window.set_maximized(chrome.maximized);
                            }

                            let min_resp = ShredderButton::new("—", "Minimize")
                                .accent(ShredderAccent::Blue)
                                .height(btn_h)
                                .expand_mode(ExpandMode::FromCenter)
                                .show(ui);
                            top_interactive_rects.push(min_resp.rect);
                            if min_resp.clicked() {
                                window.set_minimized(true);
                            }
                        }

                        let theme_popup_id = Id::new(("shredder_top_bar", "theme_popup"));
                        let theme_open = Popup::is_id_open(ctx, theme_popup_id);
                        let resp = ShredderButton::new(icons::PALETTE, "Theme")
                            .accent(ShredderAccent::Blue)
                            .height(btn_h)
                            .expand_mode(ExpandMode::FromCenter)
                            .selected(theme_open)
                            .clamp_right(cfg!(target_arch = "wasm32"))
                            .tooltip("Theme, Accent & Primary Color")
                            .show(ui);
                        top_interactive_rects.push(resp.rect);
                        theme_btn_resp = Some(resp);

                        let zen_popup_id = Id::new(("shredder_top_bar", "zen_popup"));
                        let zen_open = Popup::is_id_open(ctx, zen_popup_id);
                        let zen_active = chrome.zen_mode || disp_copy.hide_grid_and_axes;
                        let zen_icon = if zen_active {
                            icons::EYE_SLASH
                        } else {
                            icons::EYE
                        };
                        let zen_resp = ShredderButton::new(zen_icon, "Zen")
                            .accent(ShredderAccent::Blue)
                            .height(btn_h)
                            .expand_mode(ExpandMode::FromCenter)
                            .selected(zen_active || zen_open)
                            .tooltip("Zen Mode Options (Hide UI / Hide Grid & Axes)")
                            .show(ui);
                        top_interactive_rects.push(zen_resp.rect);
                        zen_btn_resp = Some(zen_resp);

                        let hist_resp = ShredderButton::new(icons::GIT_BRANCH, "History")
                            .accent(ShredderAccent::Blue)
                            .height(btn_h)
                            .expand_mode(ExpandMode::FromCenter)
                            .selected(chrome.history_tree_open)
                            .tooltip("Branching History Tree Mind-Map (Ctrl+H)")
                            .show(ui);
                        top_interactive_rects.push(hist_resp.rect);
                        if hist_resp.clicked() {
                            let now = ctx.input(|i| i.time);
                            if chrome.history_tree_open {
                                if now - chrome.history_tree_opened_at > 0.30 {
                                    chrome.history_tree_open = false;
                                }
                            } else {
                                chrome.history_tree_open = true;
                                chrome.history_tree_opened_at = now;
                            }
                        }

                    });
                },
            );

            if let Some(ref theme_resp) = theme_btn_resp {
                render_top_bar_theme_popup(ctx, theme_resp, top_rect.bottom(), &mut theme_copy);
            }
            if let Some(ref zen_resp) = zen_btn_resp {
                render_top_bar_zen_popup(
                    ctx,
                    zen_resp,
                    top_rect.bottom(),
                    &mut chrome.zen_mode,
                    &mut disp_copy.hide_grid_and_axes,
                );
            }

            let _ = left_cluster_end_x;
            #[cfg(not(target_arch = "wasm32"))]
            {
                let any_modal = Popup::is_any_open(ctx)
                    || chrome.history_tree_open
                    || chrome.show_controls_help
                    || chrome.close_confirm_open
                    || chrome.color_picker.open;
                if !any_modal {
                    let top_inset = if chrome.maximized { 0.0 } else { 6.0 };
                    chrome.top_bar_rect = Some(Rect::from_min_max(
                        Pos2::new(top_rect.left() + top_inset, top_rect.top() + top_inset),
                        Pos2::new(top_rect.right() - top_inset, top_rect.bottom()),
                    ));
                    chrome.top_bar_interactive_rects = top_interactive_rects;
                } else {
                    chrome.top_bar_rect = None;
                    chrome.top_bar_interactive_rects.clear();
                }
            }
            #[cfg(target_arch = "wasm32")]
            let _ = top_interactive_rects;
        });

    // -------------------------------------------------------------------------
    // 2. FULL-HEIGHT COLLAPSIBLE & RESIZABLE SIDE PANELS + OPEN-CORRIDOR TOOLBAR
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

    if let Some((picked_e, picked_pos)) = pick_state.right_clicked_entity.take() {
        chrome.context_menu_entity = Some(picked_e);
        chrome.context_menu_pos = picked_pos;
        chrome.context_menu_mat_expanded = false;
        chrome.context_menu_mat_search.clear();
        chrome.context_menu_mirror_expanded = false;
    }

    let panel_top = top_h + margin;
    let panel_bottom = vp.bottom() - margin;
    let can_show_side_bars = !chrome.zen_mode && vp_w >= 540.0 && panel_bottom - panel_top >= 140.0;
    if let Some(ref mut swb) = tool_params.setup_wb {
        swb.workspace_mode = chrome.workspace_mode;
    }
    let in_setup_ws = chrome.workspace_mode == WORKSPACE_MODE_SETUP;
    let in_surface_ws = chrome.workspace_mode == WORKSPACE_MODE_SURFACE;
    let in_edit_ws = !in_surface_ws
        && !in_setup_ws
        && tool_params
            .tool
            .as_ref()
            .is_some_and(|t| t.in_edit_workspace());

    let show_left_card = can_show_side_bars && chrome.left_panel_open;
    let show_right_card = can_show_side_bars && chrome.right_panel_open;

    // Clamp user-resized widths and preserve an open central 3D viewport corridor
    let min_panel_w = 210.0_f32;
    let max_panel_w = 420.0_f32;
    let mut left_w = chrome.left_panel_width.clamp(min_panel_w, max_panel_w);
    let mut right_w = chrome.right_panel_width.clamp(min_panel_w, max_panel_w);
    if show_left_card && show_right_card {
        let min_center_corridor = 300.0_f32;
        let max_combined = (vp_w - margin * 4.0 - min_center_corridor).max(min_panel_w * 2.0);
        if left_w + right_w > max_combined {
            let scale = max_combined / (left_w + right_w).max(1.0);
            left_w = (left_w * scale).max(min_panel_w);
            right_w = (right_w * scale).max(min_panel_w);
        }
    }

    let mut left_edge = vp.left() + margin;
    let mut right_edge = vp.right() - margin;
    let mut open_left = vp.left() + margin;
    let mut open_right = vp.right() - margin;
    let card_rounding = CornerRadius::from(metrics::CARD_RADIUS);

    // Floating Left ("Scene Objects") card — full height below top bar, collapsible & drag-resizable
    if show_left_card {
        let left_rect = Rect::from_min_max(
            pos2(vp.left() + margin, panel_top),
            pos2(vp.left() + margin + left_w, panel_bottom),
        );
        left_edge = left_rect.right();
        open_left = left_rect.right() + margin;
        ui_rects.push(left_rect);
        draw_frosted_bar(ctx, "shredder_left_bar", left_rect, card_rounding, blur_tex);

        let mut pairs: Vec<(
            Entity,
            Mut<'_, CadSceneObject>,
            Option<&SketchData>,
            Option<&DatumPlaneData>,
            Option<Mut<'_, CadSurfaceData>>,
        )> = tool_params.cad_objects.iter_mut().collect();
        let surf_parametric: HashMap<Entity, bool> = pairs
            .iter()
            .filter_map(|(e, _, _, _, sd)| sd.as_ref().map(|s| (*e, s.recipe.is_parametric())))
            .collect();
        let mut obj_slices: Vec<(Entity, &mut CadSceneObject)> =
            pairs.iter_mut().map(|(e, o, _, _, _)| (*e, &mut **o)).collect();

        render_scene_objects_directory_items(
            ctx,
            left_rect,
            &mut chrome,
            mat_copy,
            &mut obj_slices,
            &mut cad_actions,
            tool_params.tool.as_deref_mut(),
            tool_params.surface_wb.as_deref_mut(),
            tool_params.setup_wb.as_deref_mut(),
            &surf_parametric,
        );

        // Inner-edge horizontal drag-resize handle for Left Panel
        if let Some(delta_x) = render_panel_resize_handle(
            ctx,
            "shredder_left_panel_resize",
            left_rect.right(),
            panel_top + 20.0,
            panel_bottom - 20.0,
            &mut gate,
        ) {
            chrome.left_panel_width = (chrome.left_panel_width + delta_x).clamp(min_panel_w, max_panel_w);
        }
    } else if can_show_side_bars {
        let (tab_rect, clicked) = render_collapsed_panel_tab(
            ctx,
            "shredder_left_reopen_tab",
            pos2(vp.left() + margin, panel_top + 4.0),
            false,
            "Scene",
            icons::CARET_RIGHT,
            blur_tex,
            &mut gate,
        );
        ui_rects.push(tab_rect);
        open_left = tab_rect.right() + 8.0;
        if clicked {
            chrome.left_panel_open = true;
        }
    }

    // Floating Right card — Tool/Sketch panel in Edit Workspace, live Object/Scene Inspector in Observe Mode
    if show_right_card {
        let right_rect = Rect::from_min_max(
            pos2(vp.right() - margin - right_w, panel_top),
            pos2(vp.right() - margin, panel_bottom),
        );
        right_edge = right_rect.left();
        open_right = right_rect.left() - margin;
        ui_rects.push(right_rect);
        draw_frosted_bar(ctx, "shredder_right_bar", right_rect, card_rounding, blur_tex);

        if in_setup_ws {
            let setup_scene_items: Vec<(Entity, String, CadObjectKind, Vec3, usize)> = tool_params
                .cad_objects
                .iter()
                .map(|(e, o, sk_opt, _, _)| {
                    let (centroid, seg_count) = if let Some(sk) = sk_opt {
                        let c = if sk.points.is_empty() {
                            Vec3::ZERO
                        } else {
                            let mut sum = Vec3::ZERO;
                            for p in &sk.points {
                                sum += Vec3::from_array(*p);
                            }
                            sum / (sk.points.len() as f32)
                        };
                        (c, sk.segments.len())
                    } else {
                        (Vec3::ZERO, 0)
                    };
                    (e, o.name.clone(), o.kind, centroid, seg_count)
                })
                .collect();
            if let Some(ref mut setup_wb) = tool_params.setup_wb {
                render_setup_right_card(
                    ctx,
                    right_rect,
                    setup_wb,
                    &mut chrome.right_panel_open,
                    &mut tool_params.setup_imgs,
                    &mut tool_params.setup_meshes,
                    &setup_scene_items,
                );
            }
        } else if in_surface_ws {
            if let Some(ref mut wb) = tool_params.surface_wb {
                render_surface_right_card(
                    ctx,
                    right_rect,
                    wb,
                    chrome.workspace_mode,
                    &mut chrome.right_panel_open,
                    &mut tool_params.cad_objects,
                    tool_params.tool.as_deref_mut().map(|t| &mut t.snap_masks),
                );
            }
        } else if in_edit_ws {
            let need_planes = tool_params
                .tool
                .as_ref()
                .is_some_and(|t| t.mode == crate::cad_tools::BottomToolMode::Sketch);
            let need_wrap_lists = tool_params
                .tool
                .as_ref()
                .is_some_and(|t| t.wrap_session.active);
            let scene_planes: Vec<(String, DatumPlaneData, bool)> = if need_planes {
                tool_params
                    .cad_objects
                    .iter()
                    .filter_map(|(_, o, _, pl, _)| {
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
            let (wrap_planes, wrap_surfaces): (Vec<(Entity, String)>, Vec<(Entity, String)>) =
                if need_wrap_lists {
                    let mut wp = Vec::new();
                    let mut ws = Vec::new();
                    for (e, o, _, pl, sd) in tool_params.cad_objects.iter() {
                        if !o.visible {
                            continue;
                        }
                        if pl.is_some() {
                            wp.push((e, o.name.clone()));
                        }
                        if sd.is_some() {
                            ws.push((e, o.name.clone()));
                        }
                    }
                    (wp, ws)
                } else {
                    (Vec::new(), Vec::new())
                };

            if let Some(ref mut tool) = tool_params.tool {
                render_right_tool_card(
                    ctx,
                    right_rect,
                    tool,
                    &scene_planes,
                    &wrap_planes,
                    &wrap_surfaces,
                );
                if tool.collapse_panel_requested {
                    tool.collapse_panel_requested = false;
                    chrome.right_panel_open = false;
                }
                for act in tool.pending_cad_actions.drain(..) {
                    cad_actions.push(act);
                }
            }
        } else {
            render_observe_inspector_card(
                ctx,
                right_rect,
                &mut chrome,
                &disp_copy,
                mat_copy,
                mat_previews.as_deref(),
                hdri_params.state.as_deref(),
                &mut cam_copy,
                &mut tool_params.cad_objects,
                &mut cad_actions,
                tool_params.tool.as_deref_mut(),
                tool_params.surface_wb.as_deref_mut(),
            );
        }

        // Inner-edge horizontal drag-resize handle for Right Panel
        if let Some(delta_x) = render_panel_resize_handle(
            ctx,
            "shredder_right_panel_resize",
            right_rect.left(),
            panel_top + 20.0,
            panel_bottom - 20.0,
            &mut gate,
        ) {
            chrome.right_panel_width = (chrome.right_panel_width - delta_x).clamp(min_panel_w, max_panel_w);
        }
    } else if can_show_side_bars {
        let right_tab_label = if in_setup_ws {
            "Setup"
        } else if in_surface_ws {
            "Surface"
        } else if in_edit_ws {
            "Tools"
        } else {
            "Inspector"
        };
        let (tab_rect, clicked) = render_collapsed_panel_tab(
            ctx,
            "shredder_right_reopen_tab",
            pos2(vp.right() - margin, panel_top + 4.0),
            true,
            right_tab_label,
            icons::CARET_LEFT,
            blur_tex,
            &mut gate,
        );
        ui_rects.push(tab_rect);
        open_right = tab_rect.left() - 8.0;
        if clicked {
            chrome.right_panel_open = true;
        }
    }

    // Viewport toolbar strip anchored strictly inside the open central viewport corridor
    let cube_d = (vp_h * 0.105).clamp(80.0, 92.0);
    if !chrome.zen_mode {
        let chrome_ref = &mut *chrome;
        let mut pending_hdri_actions: Vec<HdriAction> = Vec::new();
        let corridor_w = (open_right - open_left).max(260.0);
        let [mode_rect, right_controls_rect] = render_viewport_toolbar(
            ctx,
            pos2(open_left, panel_top),
            corridor_w,
            4.0,
            4.0,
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
    } else if let Some(ref mut tool) = tool_params.tool {
        tool.workspace_mode = chrome.workspace_mode;
        ui_cache.last_synced_tool_ws = Some(chrome.workspace_mode);
    }

    // Bottom capsule bar appears ONLY while actively editing / drawing a Sketch (hidden in Zen Mode)
    let show_bottom_bar = !chrome.zen_mode
        && tool_params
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

    // Surface Mode circular floating G0/G1/G2 continuity badges (Confirm/Cancel lives in Right Panel footer)
    if !chrome.zen_mode
        && in_surface_ws
        && let Some(ref mut wb) = tool_params.surface_wb
    {
        render_surface_viewport_gn_badges(ctx, wb, chrome.workspace_mode);
    }

    if let Some(menu_rect) = render_object_context_menu(
        ctx,
        &mut chrome,
        &mut tool_params.cad_objects,
        &mut cad_actions,
        tool_params.tool.as_deref_mut(),
        tool_params.surface_wb.as_deref_mut(),
        tool_params.setup_wb.as_deref_mut(),
    ) {
        ui_rects.push(menu_rect);
        gate.context_menu_open = true;
    } else {
        gate.context_menu_open = false;
    }

    let surface_modal_open = tool_params
        .surface_wb
        .as_ref()
        .is_some_and(|wb| wb.gap_dialog.is_some() || wb.step_modal.open);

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
        || chrome.close_confirm_open
        || chrome.history_tree_open
        || surface_modal_open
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
    let mut exit_confirmed = false;
    render_close_without_saving_dialog(
        ctx,
        &mut chrome,
        &mut pending_file_action,
        misc_params.project_dialogs.as_deref_mut(),
        &mut exit_confirmed,
    );
    if exit_confirmed {
        misc_params.app_exit.write(AppExit::Success);
    }
    if let Some(history) = tool_params.history.as_deref_mut() {
        render_history_tree_modal(ctx, &mut chrome, history);
    }
    if let Some(ref mut wb) = tool_params.surface_wb {
        render_surface_gap_dialog(ctx, wb);
        if wb.step_modal.open {
            let mut sel_surf = 0usize;
            let mut vis_surf = 0usize;
            let mut sel_mesh = 0usize;
            let mut vis_mesh = 0usize;
            for (_, o, _, _, sd) in tool_params.cad_objects.iter() {
                if sd.is_some() {
                    if o.visible {
                        vis_surf += 1;
                    }
                    if o.selected {
                        sel_surf += 1;
                    }
                } else if o.kind == CadObjectKind::ImportedMesh {
                    if o.visible {
                        vis_mesh += 1;
                    }
                    if o.selected {
                        sel_mesh += 1;
                    }
                }
            }
            render_step_export_modal(
                ctx,
                wb,
                tool_params.setup_wb.as_deref_mut(),
                sel_surf,
                vis_surf,
                sel_mesh,
                vis_mesh,
            );
        }
    }

    match chrome.color_picker_target {
        ColorPickerTarget::None => {}
        ColorPickerTarget::ObjectEdge(target_e) => {
            if let Ok((_, mut obj, _, _, _)) = tool_params.cad_objects.get_mut(target_e) {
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
            if let Ok((_, mut obj, _, _, _)) = tool_params.cad_objects.get_mut(target_e) {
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
            } else if !i.modifiers.shift && i.key_pressed(egui::Key::E) {
                Some(ProjectFileAction::ExportStep)
            } else {
                None
            }
        });
    }

    if let Some(action) = pending_file_action {
        let mut pending_archive = if matches!(
            action,
            ProjectFileAction::Save | ProjectFileAction::SaveAsDialog
        ) {
            let collect_scene_payloads = || -> (
            Vec<SerializedSketch>,
            Vec<SerializedDatumPlane>,
            Vec<SerializedSurface>,
            BTreeMap<String, bool>,
        ) {
            let mut rows: Vec<(
                u64,
                Entity,
                CadSceneObject,
                Option<SketchData>,
                Option<DatumPlaneData>,
                Option<CadSurfaceData>,
            )> = tool_params
                .cad_objects
                .iter()
                .map(|(e, o, sk, pl, sd)| {
                    (
                        o.created_order,
                        e,
                        o.clone(),
                        sk.cloned(),
                        pl.cloned(),
                        sd.cloned(),
                    )
                })
                .collect();
            rows.sort_by_key(|(ord, _, _, _, _, _)| *ord);

            let mut lines = Vec::new();
            let mut planes = Vec::new();
            let mut surfaces = Vec::new();
            let mut solid_vis = BTreeMap::new();
            let active_sk = tool_params
                .tool
                .as_ref()
                .and_then(|t| t.sketch_draft.as_ref());
            let active_pl = tool_params
                .tool
                .as_ref()
                .and_then(|t| t.plane_draft.as_ref());

            for (_, e, obj, sk_opt, pl_opt, sd_opt) in rows {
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
                        created_order: obj.created_order,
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
                } else if let Some(sd) = sd_opt {
                    surfaces.push(SerializedSurface {
                        name: obj.name.clone(),
                        visible: obj.visible,
                        selectable: obj.selectable,
                        selected: obj.selected,
                        created_order: obj.created_order,
                        data: sd,
                        material_override: obj
                            .material_override
                            .map(|m| material_to_key(m).to_owned()),
                        edge_color: obj.edge_color_override,
                        edge_width: obj.edge_width_override,
                    });
                } else {
                    solid_vis.insert(obj.name.clone(), obj.visible);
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
                    created_order: 0,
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
            (lines, planes, surfaces, solid_vis)
        };

        let capture_archive = |chrome_ref: &WindowChromeState| {
            let (lines, planes, surfaces, solid_vis) = collect_scene_payloads();
            let history_tree = tool_params
                .history
                .as_ref()
                .map(|h| h.to_serialized());
            let mut assets: BTreeMap<String, Vec<u8>> = chrome_ref
                .project_assets
                .iter()
                .filter(|(k, _)| {
                    !k.starts_with("images/img_") && !k.starts_with("meshes/mesh_")
                })
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();

            let mut ref_images: Vec<SerializedReferenceImage> = Vec::new();
            let mut seen_img_orders: std::collections::HashSet<u64> = std::collections::HashSet::new();
            for (e, img) in tool_params.setup_imgs.iter() {
                let Ok((_, obj, _, _, _)) = tool_params.cad_objects.get(e) else {
                    continue;
                };
                if img.texture.png_bytes.is_empty() {
                    continue;
                }
                seen_img_orders.insert(obj.created_order);
                let crc = content_hash_u32(&img.texture.png_bytes);
                let asset_key = format!("images/img_{crc:08x}.png");
                assets
                    .entry(asset_key.clone())
                    .or_insert_with(|| img.texture.png_bytes.clone());
                ref_images.push(SerializedReferenceImage {
                    name: obj.name.clone(),
                    visible: obj.visible,
                    selectable: obj.selectable,
                    selected: obj.selected,
                    created_order: obj.created_order,
                    asset_key,
                    texture_name: img.texture.name.clone(),
                    pixel_width: img.pixel_width,
                    pixel_height: img.pixel_height,
                    width_m: img.width_m,
                    height_m: img.height_m,
                    lock_aspect: img.lock_aspect,
                    opacity: img.opacity,
                    position: img.position,
                    rotation_deg: img.rotation_deg,
                    scale: img.scale,
                });
            }
            if ref_images.is_empty()
                && let Some(ref hist) = tool_params.history
            {
                for cap in &hist.live_setup_images {
                    if cap.texture.png_bytes.is_empty()
                        || !seen_img_orders.insert(cap.obj.created_order)
                    {
                        continue;
                    }
                    let crc = content_hash_u32(&cap.texture.png_bytes);
                    let asset_key = format!("images/img_{crc:08x}.png");
                    assets
                        .entry(asset_key.clone())
                        .or_insert_with(|| cap.texture.png_bytes.clone());
                    ref_images.push(SerializedReferenceImage {
                        name: cap.obj.name.clone(),
                        visible: cap.obj.visible,
                        selectable: cap.obj.selectable,
                        selected: cap.obj.selected,
                        created_order: cap.obj.created_order,
                        asset_key,
                        texture_name: cap.texture.name.clone(),
                        pixel_width: cap.pixel_width,
                        pixel_height: cap.pixel_height,
                        width_m: cap.width_m,
                        height_m: cap.height_m,
                        lock_aspect: cap.lock_aspect,
                        opacity: cap.opacity,
                        position: cap.position,
                        rotation_deg: cap.rotation_deg,
                        scale: cap.scale,
                    });
                }
            }
            ref_images.sort_by_key(|r| r.created_order);

            let mut imp_meshes: Vec<SerializedImportedMesh> = Vec::new();
            let mut seen_mesh_orders: std::collections::HashSet<u64> = std::collections::HashSet::new();
            for (e, im) in tool_params.setup_meshes.iter() {
                let Ok((_, obj, _, _, _)) = tool_params.cad_objects.get(e) else {
                    continue;
                };
                let Ok(bytes) = serde_json::to_vec(&*im.payload) else {
                    continue;
                };
                seen_mesh_orders.insert(obj.created_order);
                let crc = content_hash_u32(&bytes);
                let asset_key = format!("meshes/mesh_{crc:08x}.json");
                assets.entry(asset_key.clone()).or_insert(bytes);
                imp_meshes.push(SerializedImportedMesh {
                    name: obj.name.clone(),
                    visible: obj.visible,
                    selectable: obj.selectable,
                    selected: obj.selected,
                    created_order: obj.created_order,
                    asset_key,
                    position: im.position,
                    rotation_deg: im.rotation_deg,
                    scale: im.scale,
                    uniform_scale: im.uniform_scale,
                });
            }
            if imp_meshes.is_empty()
                && let Some(ref hist) = tool_params.history
            {
                for cap in &hist.live_setup_meshes {
                    if !seen_mesh_orders.insert(cap.obj.created_order) {
                        continue;
                    }
                    let Ok(bytes) = serde_json::to_vec(&*cap.payload) else {
                        continue;
                    };
                    let crc = content_hash_u32(&bytes);
                    let asset_key = format!("meshes/mesh_{crc:08x}.json");
                    assets.entry(asset_key.clone()).or_insert(bytes);
                    imp_meshes.push(SerializedImportedMesh {
                        name: cap.obj.name.clone(),
                        visible: cap.obj.visible,
                        selectable: cap.obj.selectable,
                        selected: cap.obj.selected,
                        created_order: cap.obj.created_order,
                        asset_key,
                        position: cap.position,
                        rotation_deg: cap.rotation_deg,
                        scale: cap.scale,
                        uniform_scale: cap.uniform_scale,
                    });
                }
            }
            imp_meshes.sort_by_key(|m| m.created_order);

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
                )
                .with_surfaces_and_history(surfaces, history_tree)
                .with_setup_items(ref_images, imp_meshes)
                .with_solid_visibility(solid_vis),
                assets,
            }
        };
            Some(capture_archive(&chrome))
        } else {
            None
        };
        let mut trigger_new_scene = |chrome: &mut WindowChromeState| {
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
                lq.surfaces.clear();
                lq.reference_images.clear();
                lq.imported_meshes.clear();
                lq.solid_visibility.clear();
                lq.history = None;
                lq.replace_scene = true;
            }
            chrome.project_dirty = false;
            chrome.last_clean_scene_sig = None;
            chrome.toasts.push(
                ctx,
                icons::FILE,
                "New .shred workspace ready",
                ShredderAccent::Blue,
            );
        };
        let mut trigger_open_dialog = |chrome: &mut WindowChromeState| {
            if let Some(ref mut dlg) = misc_params.project_dialogs {
                let dir = chrome
                    .current_project_path
                    .as_ref()
                    .and_then(|p| p.parent().map(PathBuf::from));
                chrome.bypass_dirty_on_next_open = true;
                dlg.trigger_open(dir);
            }
        };
        match action {
            ProjectFileAction::NewScene => {
                if chrome.project_dirty {
                    open_unsaved_confirm(&mut chrome, UnsavedConfirmPurpose::NewScene);
                } else {
                    trigger_new_scene(&mut chrome);
                }
            }
            ProjectFileAction::NewSceneConfirmed => {
                trigger_new_scene(&mut chrome);
            }
            ProjectFileAction::OpenDialog => {
                if chrome.project_dirty {
                    open_unsaved_confirm(&mut chrome, UnsavedConfirmPurpose::OpenProjectDialog);
                } else {
                    trigger_open_dialog(&mut chrome);
                }
            }
            ProjectFileAction::OpenDialogConfirmed => {
                trigger_open_dialog(&mut chrome);
            }
            ProjectFileAction::Save => {
                let Some(archive) = pending_archive.take() else {
                    unreachable!("archive always captured for Save");
                };
                if let Some(path) = chrome.current_project_path.clone() {
                    match save_project_archive(&path, &archive) {
                        Ok(saved) => {
                            let name = saved
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("project.shred");
                            chrome.current_project_path = Some(saved.clone());
                            chrome.project_assets = archive.assets.clone();
                            chrome.project_dirty = false;
                            chrome.last_clean_scene_sig = None;
                            chrome.toasts.push(
                                ctx,
                                icons::FLOPPY_DISK,
                                format!("Saved {name}"),
                                ShredderAccent::Green,
                            );
                            if let Some(next_act) = chrome.pending_after_save.take() {
                                match next_act {
                                    UnsavedConfirmPurpose::CloseApp => {
                                        misc_params.app_exit.write(AppExit::Success);
                                    }
                                    UnsavedConfirmPurpose::OpenProjectDialog => {
                                        trigger_open_dialog(&mut chrome);
                                    }
                                    UnsavedConfirmPurpose::OpenProjectPath(p) => {
                                        if let Some(ref mut dlg) = misc_params.project_dialogs {
                                            chrome.bypass_dirty_on_next_open = true;
                                            dlg.queue_open_path(p);
                                        }
                                    }
                                    UnsavedConfirmPurpose::NewScene => {
                                        trigger_new_scene(&mut chrome);
                                    }
                                }
                            }
                        }
                        Err(e) => {
                            chrome.pending_after_save = None;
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
                if let Some(archive) = pending_archive.take()
                    && let Some(ref mut dlg) = misc_params.project_dialogs
                {
                    dlg.trigger_save_as(chrome.current_project_path.as_deref(), archive);
                }
            }
            ProjectFileAction::ExportStep => {
                if let Some(ref mut wb) = tool_params.surface_wb {
                    wb.push_action(SurfaceAction::OpenStepExportModal);
                }
            }
        }
    }

    if let (Some(dlg), Some(redraw)) = (
        misc_params.project_dialogs.as_mut(),
        misc_params.redraw.as_mut(),
    ) {
        let mut defer_open_path: Option<PathBuf> = None;
        for result in dlg.poll(redraw) {
            match result {
                ProjectDialogResult::OpenPicked(Some(path)) => {
                    let bypass = std::mem::take(&mut chrome.bypass_dirty_on_next_open);
                    if chrome.project_dirty && !bypass {
                        defer_open_path = Some(path);
                        continue;
                    }
                    match load_project_archive(&path) {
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
                        let mut tex_cache: HashMap<String, Arc<EmbeddedTextureData>> =
                            HashMap::new();
                        let mut loaded_ref_imgs: Vec<CapturedReferenceImage> = Vec::new();
                        for sri in &archive.project.reference_images {
                            let norm_key = sri
                                .asset_key
                                .replace('\\', "/")
                                .trim_start_matches('/')
                                .to_owned();
                            let tex_arc = if let Some(cached) = tex_cache.get(&norm_key) {
                                Arc::clone(cached)
                            } else if let Some(png_bytes) = archive
                                .assets
                                .get(&sri.asset_key)
                                .or_else(|| archive.assets.get(&norm_key))
                            {
                                let t = Arc::new(EmbeddedTextureData {
                                    name: sri.texture_name.clone(),
                                    width: sri.pixel_width,
                                    height: sri.pixel_height,
                                    png_bytes: png_bytes.clone(),
                                });
                                tex_cache.insert(norm_key, Arc::clone(&t));
                                t
                            } else {
                                continue;
                            };
                            let mut obj = CadSceneObject::new(
                                sri.name.clone(),
                                CadObjectKind::ReferenceImage,
                                sri.created_order,
                            );
                            obj.visible = sri.visible;
                            obj.selectable = sri.selectable;
                            obj.selected = sri.selected;
                            loaded_ref_imgs.push(CapturedReferenceImage {
                                obj,
                                texture: tex_arc,
                                pixel_width: sri.pixel_width,
                                pixel_height: sri.pixel_height,
                                width_m: sri.width_m,
                                height_m: sri.height_m,
                                lock_aspect: sri.lock_aspect,
                                opacity: sri.opacity,
                                position: sri.position,
                                rotation_deg: sri.rotation_deg,
                                scale: sri.scale,
                            });
                        }

                        let mut mesh_cache: HashMap<String, Arc<ImportedMeshPayload>> =
                            HashMap::new();
                        let mut loaded_imp_meshes: Vec<CapturedImportedMesh> = Vec::new();
                        for sim in &archive.project.imported_meshes {
                            let payload_arc = if let Some(cached) = mesh_cache.get(&sim.asset_key) {
                                Arc::clone(cached)
                            } else if let Some(json_bytes) = archive.assets.get(&sim.asset_key)
                                && let Ok(parsed) =
                                    serde_json::from_slice::<ImportedMeshPayload>(json_bytes)
                            {
                                let p = Arc::new(parsed);
                                mesh_cache.insert(sim.asset_key.clone(), Arc::clone(&p));
                                p
                            } else {
                                continue;
                            };
                            let mut obj = CadSceneObject::new(
                                sim.name.clone(),
                                CadObjectKind::ImportedMesh,
                                sim.created_order,
                            );
                            obj.visible = sim.visible;
                            obj.selectable = sim.selectable;
                            obj.selected = sim.selected;
                            loaded_imp_meshes.push(CapturedImportedMesh {
                                obj,
                                payload: payload_arc,
                                position: sim.position,
                                rotation_deg: sim.rotation_deg,
                                scale: sim.scale,
                                uniform_scale: sim.uniform_scale,
                            });
                        }

                        chrome.project_assets = archive.assets;
                        chrome.project_dirty = false;
                        chrome.last_clean_scene_sig = None;
                        if let Some(ref mut lq) = tool_params.load_queue {
                            lq.lines = archive.project.lines.clone();
                            lq.planes = archive.project.planes.clone();
                            lq.surfaces = archive.project.surfaces.clone();
                            lq.reference_images = loaded_ref_imgs;
                            lq.imported_meshes = loaded_imp_meshes;
                            lq.solid_visibility = archive.project.solid_visibility.clone();
                            lq.history = archive.project.history.clone();
                            lq.replace_scene = true;
                        }
                        ctx.request_repaint();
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
                        chrome.project_assets = archive.assets;
                        chrome.project_dirty = false;
                        chrome.last_clean_scene_sig = None;
                        chrome.toasts.push(
                            ctx,
                            icons::FLOPPY_DISK,
                            format!("Saved {name}"),
                            ShredderAccent::Green,
                        );
                        if let Some(next_act) = chrome.pending_after_save.take() {
                            match next_act {
                                UnsavedConfirmPurpose::CloseApp => {
                                    misc_params.app_exit.write(AppExit::Success);
                                }
                                UnsavedConfirmPurpose::OpenProjectDialog => {
                                    let dir = chrome
                                        .current_project_path
                                        .as_ref()
                                        .and_then(|p| p.parent().map(PathBuf::from));
                                    chrome.bypass_dirty_on_next_open = true;
                                    dlg.trigger_open(dir);
                                }
                                UnsavedConfirmPurpose::OpenProjectPath(p) => {
                                    chrome.bypass_dirty_on_next_open = true;
                                    dlg.queue_open_path(p);
                                }
                                UnsavedConfirmPurpose::NewScene => {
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
                                        lq.surfaces.clear();
                                        lq.reference_images.clear();
                                        lq.imported_meshes.clear();
                                        lq.solid_visibility.clear();
                                        lq.history = None;
                                        lq.replace_scene = true;
                                    }
                                    chrome.project_dirty = false;
                                    chrome.last_clean_scene_sig = None;
                                }
                            }
                        }
                    }
                    Err(e) => {
                        chrome.pending_after_save = None;
                        chrome.toasts.push(
                            ctx,
                            icons::FLOPPY_DISK,
                            format!("Save failed: {e}"),
                            ShredderAccent::Red,
                        );
                    }
                },
                ProjectDialogResult::OpenPicked(None) => {
                    chrome.bypass_dirty_on_next_open = false;
                }
                ProjectDialogResult::SavePicked { path: None, .. } => {
                    chrome.pending_after_save = None;
                }
            }
        }
        if let Some(p) = defer_open_path {
            open_unsaved_confirm(&mut chrome, UnsavedConfirmPurpose::OpenProjectPath(p));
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
    if let Some(ref mut swb) = tool_params.setup_wb {
        for (ic, msg, acc) in swb.pending_toasts.drain(..) {
            chrome.toasts.push(ctx, ic, msg, acc);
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
    tool_state: Option<&mut ActiveToolState>,
    interactive_rects: &mut Vec<Rect>,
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
    interactive_rects.push(file_resp.rect);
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
                *pending_file_action = Some(ProjectFileAction::ExportStep);
            }
            "exit" => {
                if chrome.project_dirty {
                    open_unsaved_confirm(chrome, UnsavedConfirmPurpose::CloseApp);
                } else {
                    app_exit.write(AppExit::Success);
                }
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
    interactive_rects.push(edit_resp.rect);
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

    let add_open = Popup::is_id_open(&ctx, Id::new(("shredder_top_menu", "add")));
    let add_resp = ShredderButton::new(icons::PLUS, "Add")
        .accent(ShredderAccent::Blue)
        .height(btn_h)
        .expand_mode(ExpandMode::FromCenter)
        .selected(add_open)
        .show(ui);
    interactive_rects.push(add_resp.rect);
    let add_entries = [
        ShredderMenuEntry::action("add_sketch", icons::PENCIL_SIMPLE, "New Sketch"),
        ShredderMenuEntry::action("add_plane", icons::SQUARE, "New Datum Plane"),
        ShredderMenuEntry::Divider,
        ShredderMenuEntry::action("add_cube", icons::CUBE, "Cube"),
        ShredderMenuEntry::action("add_cylinder", icons::CUBE, "Chamfered Cylinder"),
        ShredderMenuEntry::action("add_patch", icons::SQUARES_FOUR, "Class-A Curved Patch"),
        ShredderMenuEntry::action("add_torus", icons::SPIRAL, "Torus Knot"),
        ShredderMenuEntry::action("add_sphere", icons::CIRCLE, "Studio Sphere"),
    ];
    if let Some(action) = show_menu_popup(
        &ctx,
        &add_resp,
        "add",
        &add_entries,
        220.0,
        popup_gap(&add_resp),
    ) {
        match action {
            "add_sketch" => {
                chrome.zen_mode = false;
                chrome.right_panel_open = true;
                chrome.workspace_mode = WORKSPACE_MODE_SKETCH;
                if let Some(tool) = tool_state {
                    tool.workspace_mode = WORKSPACE_MODE_SKETCH;
                    tool.force_new_sketch = true;
                    tool.requested_sketch_subtool = Some(crate::cad_tools::SketchSubtool::Draw);
                    tool.switch_mode_requested = Some(crate::cad_tools::BottomToolMode::Sketch);
                }
            }
            "add_plane" => {
                chrome.zen_mode = false;
                chrome.right_panel_open = true;
                chrome.workspace_mode = WORKSPACE_MODE_SKETCH;
                if let Some(tool) = tool_state {
                    tool.workspace_mode = WORKSPACE_MODE_SKETCH;
                    tool.switch_mode_requested = Some(crate::cad_tools::BottomToolMode::Plane);
                }
            }
            "add_cube" => {
                cad_actions.push(CadObjectAction::SpawnPrimitive(CadPrimitivePreset::Cube));
            }
            "add_cylinder" => {
                cad_actions.push(CadObjectAction::SpawnPrimitive(
                    CadPrimitivePreset::ChamferedCylinder,
                ));
            }
            "add_patch" => {
                cad_actions.push(CadObjectAction::SpawnPrimitive(
                    CadPrimitivePreset::CurvedPatch,
                ));
            }
            "add_torus" => {
                cad_actions.push(CadObjectAction::SpawnPrimitive(
                    CadPrimitivePreset::TorusKnot,
                ));
            }
            "add_sphere" => {
                cad_actions.push(CadObjectAction::SpawnPrimitive(
                    CadPrimitivePreset::StudioSphere,
                ));
            }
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
    interactive_rects.push(view_resp.rect);
    let view_entries = [
        ShredderMenuEntry::action(
            "toggle_zen",
            if chrome.zen_mode { icons::EYE_SLASH } else { icons::EYE },
            "Zen Focus Mode",
        )
        .with_shortcut("H")
        .active(chrome.zen_mode),
        ShredderMenuEntry::action("toggle_left_panel", icons::SQUARES_FOUR, "Scene Objects Panel")
            .active(chrome.left_panel_open && !chrome.zen_mode),
        ShredderMenuEntry::action("toggle_right_panel", icons::INFO, "Inspector / Tool Panel")
            .active(chrome.right_panel_open && !chrome.zen_mode),
        ShredderMenuEntry::Divider,
        ShredderMenuEntry::action("toggle_proj", icons::CUBE, "Orthographic Mode")
            .active(cam_state.orthographic),
        ShredderMenuEntry::action("frame_cube", icons::FRAME_CORNERS, "Frame Cube")
            .with_shortcut("Home"),
        ShredderMenuEntry::Divider,
        ShredderMenuEntry::action("view_front", icons::CUBE_FOCUS, "Front View"),
        ShredderMenuEntry::action("view_right", icons::CUBE_FOCUS, "Right View"),
        ShredderMenuEntry::action("view_top", icons::CUBE_FOCUS, "Top View"),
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
        228.0,
        popup_gap(&view_resp),
    ) {
        match action {
            "toggle_zen" => chrome.zen_mode = !chrome.zen_mode,
            "toggle_left_panel" => {
                chrome.zen_mode = false;
                chrome.left_panel_open = !chrome.left_panel_open;
            }
            "toggle_right_panel" => {
                chrome.zen_mode = false;
                chrome.right_panel_open = !chrome.right_panel_open;
            }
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
    interactive_rects.push(help_resp.rect);
    let help_entries = [
        ShredderMenuEntry::action("nav_controls", icons::KEYBOARD, "Controls & Shortcuts")
            .with_shortcut("?"),
        ShredderMenuEntry::Divider,
        ShredderMenuEntry::action("about", icons::INFO, "About SHREDDER"),
    ];
    if let Some(action) = show_menu_popup(
        &ctx,
        &help_resp,
        "help",
        &help_entries,
        220.0,
        popup_gap(&help_resp),
    ) {
        match action {
            "nav_controls" => chrome.show_controls_help = true,
            "about" => {
                chrome.toasts.push(
                    &ctx,
                    icons::INFO,
                    "SHREDDER™ - v27.1",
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
        .width(468.0)
        .title("Controls & Shortcuts")
        .show(ctx, &mut open, |ui| {
            let sections: [(&str, &[(&str, &str)]); 3] = [
                (
                    "VIEWPORT NAVIGATION",
                    &[
                        ("Orbit Camera", "Middle Mouse / Alt + Left Drag"),
                        ("Pan View", "Shift + Middle Drag"),
                        ("Zoom", "Mouse Wheel / Ctrl + Middle Drag"),
                        ("Snap Views", "ViewCube / View Menu"),
                        ("Ortho / Perspective", "ViewCube / View Menu"),
                        ("Frame Scene", "Home"),
                        ("Edit Selected Object (Pencil)", "Tab  (Sketch / Surface / Setup)"),
                        ("Zen Focus Mode", "H  (Zen Box: Hide UI / Grid & Axes)"),
                        ("History Tree Mind-Map", "Ctrl+H"),
                        ("Controls & Shortcuts", "?"),
                    ],
                ),
                (
                    "SELECTION & TRANSFORMS",
                    &[
                        ("Box Select", "Left Drag in Select Mode (+Shift)"),
                        ("Transform Modal", "G (Grab) · S (Scale) · R (Rotate)"),
                        ("Axis / Plane Lock", "X / Y / Z  (+Shift Plane Lock)"),
                        ("Undo / Redo", "Ctrl+Z · Ctrl+Y"),
                        ("Edit / Clipboard", "Del · Ctrl+X / C / V / A"),
                    ],
                ),
                (
                    "PARAMETRIC SKETCHING",
                    &[
                        ("Open Point / End Draw", "Shift+LMB / Enter or Esc"),
                        ("Group / Chain", "J or Ctrl+G (+Shift Ungroup)"),
                        ("Merge Vertices", "M (2 vertices selected)"),
                        ("Free Bezier Handle", "Alt + Drag Handle"),
                    ],
                ),
            ];

            let max_scroll_h = (ctx.viewport_rect().height() * 0.56).clamp(240.0, 440.0);
            egui::ScrollArea::vertical()
                .id_salt("shredder_help_shortcuts_scroll")
                .max_height(max_scroll_h)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    for (sec_idx, (heading, rows)) in sections.iter().enumerate() {
                        if sec_idx > 0 {
                            ui.add_space(4.0);
                            shredder_divider(ui);
                            ui.add_space(4.0);
                        }
                        ui.label(
                            egui::RichText::new(*heading)
                                .font(text_font(11.5))
                                .strong()
                                .color(pal.text_muted),
                        );
                        ui.add_space(2.0);
                        for (action, keys) in *rows {
                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new(*action)
                                        .font(text_font(13.0))
                                        .color(pal.text_primary),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        ui.label(
                                            egui::RichText::new(*keys)
                                                .font(text_font(12.0))
                                                .color(pal.text_muted),
                                        );
                                    },
                                );
                            });
                        }
                    }
                });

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

/// Borderless frosted-blur modal dialog shown when closing, opening another file, or clearing an
/// unsaved workspace.
fn render_close_without_saving_dialog(
    ctx: &egui::Context,
    chrome: &mut WindowChromeState,
    pending_file_action: &mut Option<ProjectFileAction>,
    project_dialogs: Option<&mut ProjectDialogChannel>,
    exit_confirmed: &mut bool,
) {
    if !chrome.close_confirm_open {
        return;
    }
    let purpose = chrome
        .unsaved_purpose
        .clone()
        .unwrap_or(UnsavedConfirmPurpose::CloseApp);
    let pal = active_palette(ctx);
    let mut open = chrome.close_confirm_open;
    let mut close_dialog = false;
    let proj_label = chrome
        .current_project_path
        .as_ref()
        .and_then(|p| p.file_name().and_then(|n| n.to_str()))
        .unwrap_or("Untitled.shred")
        .to_owned();
    let (action_phrase, save_btn_label) = match &purpose {
        UnsavedConfirmPurpose::CloseApp => ("closing SHREDDER", "Save & Close"),
        UnsavedConfirmPurpose::OpenProjectDialog | UnsavedConfirmPurpose::OpenProjectPath(_) => {
            ("opening another file", "Save & Open")
        }
        UnsavedConfirmPurpose::NewScene => ("starting a new scene", "Save & New"),
    };

    ShredderDialog::new("shredder_unsaved_close_dialog")
        .width(440.0)
        .show(ctx, &mut open, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(icons::WARNING)
                        .font(icon_font(22.0))
                        .color(ShredderAccent::Red.color_in(&pal)),
                );
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new("Unsaved Changes")
                        .font(text_font(16.0))
                        .strong()
                        .color(pal.text_primary),
                );
            });
            ui.add_space(8.0);
            ui.label(
                egui::RichText::new(format!(
                    "Save changes to \"{proj_label}\" before {action_phrase}? Unsaved work will be permanently lost."
                ))
                .font(text_font(12.5))
                .color(pal.text_muted),
            );
            ui.add_space(16.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                if ShredderPillButton::new(save_btn_label)
                    .icon(icons::FLOPPY_DISK)
                    .accent(ShredderAccent::Green)
                    .height(34.0)
                    .show(ui)
                    .clicked()
                {
                    chrome.pending_after_save = Some(purpose.clone());
                    *pending_file_action = Some(ProjectFileAction::Save);
                    close_dialog = true;
                }
                if ShredderPillButton::new("Don't Save")
                    .icon(icons::TRASH)
                    .accent(ShredderAccent::Red)
                    .height(34.0)
                    .show(ui)
                    .clicked()
                {
                    chrome.pending_after_save = None;
                    match purpose.clone() {
                        UnsavedConfirmPurpose::CloseApp => {
                            chrome.project_dirty = false;
                            *exit_confirmed = true;
                        }
                        UnsavedConfirmPurpose::OpenProjectDialog => {
                            *pending_file_action = Some(ProjectFileAction::OpenDialogConfirmed);
                        }
                        UnsavedConfirmPurpose::OpenProjectPath(p) => {
                            if let Some(dlg) = project_dialogs {
                                chrome.bypass_dirty_on_next_open = true;
                                dlg.queue_open_path(p);
                            }
                        }
                        UnsavedConfirmPurpose::NewScene => {
                            *pending_file_action = Some(ProjectFileAction::NewSceneConfirmed);
                        }
                    }
                    close_dialog = true;
                }
                if ShredderPillButton::new("Cancel")
                    .icon(icons::X)
                    .accent(ShredderAccent::White)
                    .height(34.0)
                    .show(ui)
                    .clicked()
                {
                    chrome.pending_after_save = None;
                    close_dialog = true;
                }
            });
        });

    let keep_open = open && !close_dialog;
    chrome.close_confirm_open = keep_open;
    if !keep_open {
        chrome.unsaved_purpose = None;
    }
}

/// Recursive tidy-tree layout placing every node cleanly top-to-bottom at `(col_x, depth_y)` without overlap.
fn layout_history_subtree(
    history: &SceneHistory,
    node_id: u64,
    depth: usize,
    next_col: &mut f32,
    positions: &mut HashMap<u64, (f32, f32)>,
) -> f32 {
    let children: Vec<u64> = history
        .node(node_id)
        .map(|n| n.children.clone())
        .unwrap_or_default();
    if children.is_empty() {
        let col = *next_col;
        *next_col += 1.0;
        positions.insert(node_id, (col, depth as f32));
        return col;
    }
    let mut first_x = f32::INFINITY;
    let mut last_x = f32::NEG_INFINITY;
    for cid in children {
        let cx = layout_history_subtree(history, cid, depth + 1, next_col, positions);
        first_x = first_x.min(cx);
        last_x = last_x.max(cx);
    }
    let mid_x = if first_x.is_finite() && last_x.is_finite() {
        0.5 * (first_x + last_x)
    } else {
        let c = *next_col;
        *next_col += 1.0;
        c
    };
    positions.insert(node_id, (mid_x, depth as f32));
    mid_x
}

fn sample_cubic_bezier_2d(p0: Pos2, p1: Pos2, p2: Pos2, p3: Pos2, steps: usize) -> Vec<Pos2> {
    let mut pts = Vec::with_capacity(steps + 1);
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let u = 1.0 - t;
        let x = u * u * u * p0.x
            + 3.0 * u * u * t * p1.x
            + 3.0 * u * t * t * p2.x
            + t * t * t * p3.x;
        let y = u * u * u * p0.y
            + 3.0 * u * u * t * p1.y
            + 3.0 * u * t * t * p2.y
            + t * t * t * p3.y;
        pts.push(pos2(x, y));
    }
    pts
}

fn history_category_style(
    cat: HistoryNodeCategory,
    pal: &crate::ui::ShredderPalette,
) -> (&'static str, Color32, &'static str) {
    match cat {
        HistoryNodeCategory::Root => (icons::GIT_BRANCH, pal.accent_white, "Root"),
        HistoryNodeCategory::Scene => (icons::CUBE, pal.accent_primary, "Scene"),
        HistoryNodeCategory::Sketch => (icons::BEZIER_CURVE, pal.accent_green, "Sketch"),
        HistoryNodeCategory::DatumPlane => (icons::PARALLELOGRAM, Color32::from_rgb(245, 178, 66), "Plane"),
        HistoryNodeCategory::Purged => (icons::ERASER, pal.accent_red, "Purged"),
    }
}

fn render_history_tree_modal(
    ctx: &egui::Context,
    chrome: &mut WindowChromeState,
    history: &mut SceneHistory,
) {
    if !chrome.history_tree_open {
        return;
    }

    if !ctx.egui_wants_keyboard_input() && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        chrome.history_tree_open = false;
        return;
    }

    let pal = active_palette(ctx);
    let vp = ctx.viewport_rect();
    let modal_w = (vp.width() * 0.88).clamp(700.0, 1340.0).min(vp.width() - 24.0);
    let modal_h = (vp.height() * 0.84).clamp(460.0, 860.0).min(vp.height() - 24.0);
    let modal_rect = Rect::from_center_size(vp.center(), vec2(modal_w, modal_h));

    // Frosted blur backdrop on Order::Middle (matches ShredderDialog) so the dialog on
    // Order::Foreground can never be occluded by the backdrop on accidental double-clicks.
    let now = ctx.input(|i| i.time);
    egui::Area::new(Id::new("shredder_history_tree_backdrop"))
        .order(egui::Order::Middle)
        .fixed_pos(vp.min)
        .show(ctx, |ui| {
            let (rect, resp) = ui.allocate_exact_size(vp.size(), Sense::click());
            paint_frosted_modal_backdrop(ui, rect, &pal);
            if resp.clicked() && now - chrome.history_tree_opened_at > 0.30 {
                chrome.history_tree_open = false;
            }
        });

    let mut toast_msg: Option<(&'static str, String, ShredderAccent)> = None;
    let mut should_close = false;

    egui::Area::new(Id::new("shredder_history_tree_dialog"))
        .order(egui::Order::Foreground)
        .fixed_pos(modal_rect.min)
        .show(ctx, |ui| {
            ui.set_clip_rect(modal_rect);
            let card_rounding = CornerRadius::same(metrics::CARD_RADIUS as u8);
            // Soft outer elevation glow + borderless vertical gradient card
            ui.painter().rect_filled(
                modal_rect.expand(1.0),
                card_rounding,
                Color32::from_black_alpha(36),
            );
            ui.painter().add(vertical_gradient_shape(
                ctx,
                modal_rect,
                card_rounding,
                pal.card_top,
                pal.card_bottom,
            ));

            let inner = modal_rect.shrink2(vec2(16.0, 14.0));
            let header_h = 44.0;
            let header_rect = Rect::from_min_size(inner.min, vec2(inner.width(), header_h));

            // ---- HEADER BAR ----
            ui.scope_builder(egui::UiBuilder::new().max_rect(header_rect), |ui| {
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.label(
                        egui::RichText::new(icons::GIT_BRANCH)
                            .font(icon_font(18.0))
                            .color(pal.accent_primary),
                    );
                    ui.label(
                        egui::RichText::new("HISTORY TREE")
                            .font(text_font(14.5))
                            .strong()
                            .color(pal.text_primary),
                    );

                    let total_nodes = history.nodes.len();
                    let branches = history.branch_count();
                    let total_bytes = history.total_bytes();
                    let mem_col = if total_bytes >= 512 * 1024 {
                        pal.accent_red
                    } else if total_bytes >= 64 * 1024 {
                        Color32::from_rgb(245, 178, 66)
                    } else {
                        pal.accent_green
                    };

                    ui.label(
                        egui::RichText::new(format!("{total_nodes} nodes · {branches} branches"))
                            .font(text_font(11.5))
                            .color(pal.text_muted),
                    );
                    ui.label(
                        egui::RichText::new(format!("RAM {}", format_bytes_compact(total_bytes)))
                            .font(text_font(11.5))
                            .strong()
                            .color(mem_col),
                    );
                    if history.total_bytes_reclaimed > 0 {
                        ui.label(
                            egui::RichText::new(format!(
                                "Freed {}",
                                format_bytes_compact(history.total_bytes_reclaimed)
                            ))
                            .font(text_font(11.0))
                            .color(pal.accent_green),
                        );
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        if ShredderPillButton::new("×")
                            .accent(ShredderAccent::Red)
                            .height(28.0)
                            .show(ui)
                            .on_hover_text("Close History Tree (Esc)")
                            .clicked()
                        {
                            should_close = true;
                        }
                        if ShredderPillButton::new("Purge Heavy")
                            .accent(ShredderAccent::Red)
                            .height(28.0)
                            .show(ui)
                            .on_hover_text("Delete stored data from all non-current snapshots >= 8 KB to reclaim memory")
                            .clicked()
                        {
                            let (cnt, freed) =
                                history.purge_all_heavy(SceneHistory::BIG_DATA_THRESHOLD_BYTES);
                            if cnt > 0 {
                                toast_msg = Some((
                                    icons::TRASH,
                                    format!(
                                        "Purged {cnt} heavy node(s) · freed {}",
                                        format_bytes_compact(freed)
                                    ),
                                    ShredderAccent::Green,
                                ));
                            } else {
                                toast_msg = Some((
                                    icons::INFO,
                                    "No non-current heavy snapshots to purge".to_string(),
                                    ShredderAccent::Blue,
                                ));
                            }
                        }
                        if ShredderPillButton::new("Center")
                            .accent(ShredderAccent::Blue)
                            .height(28.0)
                            .show(ui)
                            .on_hover_text("Reset pan & zoom to center tree")
                            .clicked()
                        {
                            chrome.history_pan = egui::Vec2::ZERO;
                            chrome.history_zoom = 1.0;
                        }
                        if ShredderPillButton::new("+ Checkpoint")
                            .accent(ShredderAccent::Green)
                            .height(28.0)
                            .show(ui)
                            .on_hover_text("Save a full scene snapshot checkpoint right now")
                            .clicked()
                        {
                            history.pending_checkpoint = true;
                        }
                        ShredderTextField::new(&mut chrome.history_search)
                            .icon(icons::MAGNIFYING_GLASS)
                            .placeholder("Filter nodes...")
                            .width(164.0)
                            .height(28.0)
                            .show(ui);
                    });
                });
            });

            // Divider below header
            let div_y = header_rect.bottom() + 6.0;
            ui.painter().line_segment(
                [pos2(inner.left(), div_y), pos2(inner.right(), div_y)],
                egui::Stroke::new(1.0, pal.divider),
            );

            // ---- BODY SPLIT: MIND-MAP CANVAS (LEFT) + INSPECTOR (RIGHT) ----
            let body_top = div_y + 10.0;
            let body_rect = Rect::from_min_max(pos2(inner.left(), body_top), inner.max);
            let inspector_w = (body_rect.width() * 0.29).clamp(248.0, 326.0);
            let gap = 12.0;
            let canvas_rect = Rect::from_min_max(
                body_rect.min,
                pos2((body_rect.right() - inspector_w - gap).max(body_rect.left() + 260.0), body_rect.bottom()),
            );
            let inspector_rect = Rect::from_min_max(
                pos2(canvas_rect.right() + gap, body_rect.top()),
                body_rect.max,
            );

            // ---- COMPUTE TOP-TO-BOTTOM TREE LAYOUT ----
            let mut layout_coords: HashMap<u64, (f32, f32)> = HashMap::new();
            let mut next_col = 0.0f32;
            let roots: Vec<u64> = history
                .nodes
                .iter()
                .filter(|n| n.parent_id.is_none())
                .map(|n| n.id)
                .collect();
            for rid in roots {
                layout_history_subtree(history, rid, 0, &mut next_col, &mut layout_coords);
            }
            // Fallback for any disconnected node
            for n in &history.nodes {
                if !layout_coords.contains_key(&n.id) {
                    layout_coords.insert(n.id, (next_col, 0.0));
                    next_col += 1.0;
                }
            }
            let active_lineage = history.active_lineage();
            let search_lc = chrome.history_search.trim().to_lowercase();

            // ---- INTERACTIVE PAN & ZOOM MIND-MAP CANVAS (Borderless) ----
            let canvas_rounding = CornerRadius::same(14);
            ui.painter().rect_filled(canvas_rect, canvas_rounding, pal.canvas_bg);

            let canvas_resp = ui.interact(
                canvas_rect,
                Id::new("shredder_history_mindmap_canvas"),
                Sense::click_and_drag(),
            );
            if canvas_resp.dragged() {
                chrome.history_pan += canvas_resp.drag_delta();
            }
            let zoom_anchor = pos2(canvas_rect.center().x, canvas_rect.top() + 28.0);
            if canvas_resp.hovered() {
                let scroll_y = ctx.input(|i| i.smooth_scroll_delta.y);
                if scroll_y.abs() > 0.1 {
                    let old_zoom = chrome.history_zoom.clamp(0.45, 1.85);
                    let factor = (1.0 + scroll_y * 0.0018).clamp(0.82, 1.22);
                    let new_zoom = (old_zoom * factor).clamp(0.45, 1.85);
                    if let Some(ptr) = ctx.pointer_hover_pos() {
                        let local = ptr - zoom_anchor;
                        let world = (local - chrome.history_pan) / old_zoom;
                        chrome.history_pan = local - world * new_zoom;
                    }
                    chrome.history_zoom = new_zoom;
                }
            }
            let zoom = chrome.history_zoom.clamp(0.45, 1.85);
            let pan = chrome.history_pan;

            let painter = ui.painter().with_clip_rect(canvas_rect.shrink(1.0));

            // Tactile dot grid background
            let grid_step = (28.0 * zoom).clamp(12.0, 64.0);
            let off_x = pan.x.rem_euclid(grid_step);
            let off_y = pan.y.rem_euclid(grid_step);
            let dot_col = pal.text_muted.gamma_multiply(0.18);
            let mut gx = canvas_rect.left() + off_x;
            while gx < canvas_rect.right() {
                let mut gy = canvas_rect.top() + off_y;
                while gy < canvas_rect.bottom() {
                    painter.circle_filled(pos2(gx, gy), 1.2, dot_col);
                    gy += grid_step;
                }
                gx += grid_step;
            }

            let col_step = 236.0 * zoom;
            let row_step = 114.0 * zoom;
            let card_w = 208.0 * zoom;
            let card_h = 70.0 * zoom;
            let center_col = if layout_coords.is_empty() {
                0.0
            } else {
                let mut min_c = f32::INFINITY;
                let mut max_c = f32::NEG_INFINITY;
                for &(c, _) in layout_coords.values() {
                    min_c = min_c.min(c);
                    max_c = max_c.max(c);
                }
                0.5 * (min_c + max_c)
            };
            let graph_origin = pos2(
                zoom_anchor.x - card_w * 0.5 - center_col * col_step + pan.x,
                zoom_anchor.y + pan.y,
            );

            let node_rect_of = |id: u64| -> Option<Rect> {
                let &(col, row) = layout_coords.get(&id)?;
                let min = pos2(graph_origin.x + col * col_step, graph_origin.y + row * row_step);
                Some(Rect::from_min_size(min, vec2(card_w, card_h)))
            };

            if history.nodes.is_empty() {
                painter.text(
                    canvas_rect.center() - vec2(0.0, 14.0),
                    egui::Align2::CENTER_CENTER,
                    "History tree is empty — every edit and branch will appear here",
                    text_font(13.5),
                    pal.text_muted,
                );
                let btn_rect = Rect::from_center_size(
                    canvas_rect.center() + vec2(0.0, 22.0),
                    vec2(180.0, 32.0),
                );
                ui.scope_builder(egui::UiBuilder::new().max_rect(btn_rect), |ui| {
                    ui.centered_and_justified(|ui| {
                        if ShredderPillButton::new("Capture Current Scene")
                            .accent(ShredderAccent::Blue)
                            .height(30.0)
                            .show(ui)
                            .clicked()
                        {
                            history.pending_checkpoint = true;
                        }
                    });
                });
            } else {
                // 1. Draw smooth vertical cubic Bezier parent (bottom) -> child (top) connectors
                for n in &history.nodes {
                    let Some(parent_rect) = node_rect_of(n.id) else {
                        continue;
                    };
                    let p0 = pos2(parent_rect.center().x, parent_rect.bottom());
                    for &cid in &n.children {
                        let Some(child_rect) = node_rect_of(cid) else {
                            continue;
                        };
                        let p3 = pos2(child_rect.center().x, child_rect.top());
                        let dy = (p3.y - p0.y).abs().max(24.0) * 0.52;
                        let p1 = pos2(p0.x, p0.y + dy);
                        let p2 = pos2(p3.x, p3.y - dy);
                        let on_active = active_lineage.contains(&n.id) && active_lineage.contains(&cid);
                        let child_purged = history.node(cid).is_some_and(|c| c.purged);
                        let stroke = if on_active {
                            egui::Stroke::new((2.5 * zoom).max(1.4), pal.accent_primary)
                        } else if child_purged {
                            egui::Stroke::new((1.3 * zoom).max(1.0), pal.accent_red.gamma_multiply(0.45))
                        } else {
                            egui::Stroke::new((1.6 * zoom).max(1.0), pal.text_muted.gamma_multiply(0.55))
                        };
                        let curve = sample_cubic_bezier_2d(p0, p1, p2, p3, 16);
                        painter.add(Shape::line(curve, stroke));
                        painter.circle_filled(p0, (3.0 * zoom).clamp(2.0, 4.5), stroke.color);
                        painter.circle_filled(p3, (3.0 * zoom).clamp(2.0, 4.5), stroke.color);
                    }
                }

                // Optional dashed "Live Working State" pill directly below current_id
                if !history.live_matches_current
                    && let Some(cur_id) = history.current_id
                    && let Some(cur_rect) = node_rect_of(cur_id)
                {
                    let live_rect = Rect::from_min_size(
                        pos2(cur_rect.center().x - 62.0 * zoom, cur_rect.bottom() + 26.0 * zoom),
                        vec2(124.0 * zoom, 32.0 * zoom),
                    );
                    painter.line_segment(
                        [
                            pos2(cur_rect.center().x, cur_rect.bottom()),
                            pos2(live_rect.center().x, live_rect.top()),
                        ],
                        egui::Stroke::new((1.8 * zoom).max(1.0), pal.accent_green),
                    );
                    painter.rect_filled(
                        live_rect,
                        CornerRadius::same((8.0 * zoom).clamp(4.0, 12.0) as u8),
                        pal.accent_green.gamma_multiply(0.18),
                    );
                    painter.rect_stroke(
                        live_rect,
                        CornerRadius::same((8.0 * zoom).clamp(4.0, 12.0) as u8),
                        egui::Stroke::new(1.2, pal.accent_green),
                        egui::StrokeKind::Inside,
                    );
                    painter.text(
                        live_rect.center(),
                        egui::Align2::CENTER_CENTER,
                        "● Live Edits",
                        text_font((11.0 * zoom).clamp(8.5, 13.5)),
                        pal.accent_green,
                    );
                }

                // 2. Draw interactive node cards
                let mut req_restore: Option<u64> = None;
                let mut req_purge_node: Option<u64> = None;
                let node_snapshots: Vec<(u64, String, HistoryNodeCategory, bool, usize, usize, bool)> = history
                    .nodes
                    .iter()
                    .map(|n| {
                        (
                            n.id,
                            n.label.clone(),
                            n.category,
                            n.purged,
                            n.estimated_bytes,
                            n.object_entries.iter().filter(|e| !e.purged).count(),
                            n.payload.is_some(),
                        )
                    })
                    .collect();

                for (nid, label, cat, purged, est_bytes, active_objs, has_payload) in node_snapshots {
                    let Some(rect) = node_rect_of(nid) else {
                        continue;
                    };
                    if !rect.intersects(canvas_rect) {
                        continue;
                    }
                    let is_current = history.current_id == Some(nid);
                    let is_selected = chrome.history_selected_node == Some(nid);
                    let matches_search = search_lc.is_empty()
                        || label.to_lowercase().contains(&search_lc)
                        || format!("#{nid}").contains(&search_lc);
                    let alpha_mul = if matches_search { 1.0 } else { 0.32 };
                    let (cat_icon, cat_col, _) = history_category_style(cat, &pal);
                    let is_big = !purged && est_bytes >= SceneHistory::BIG_DATA_THRESHOLD_BYTES;

                    let card_resp = ui.interact(
                        rect.intersect(canvas_rect),
                        Id::new(("shredder_hist_node", nid)),
                        Sense::click(),
                    );
                    if card_resp.clicked() {
                        chrome.history_selected_node = Some(nid);
                    }
                    if card_resp.double_clicked() && !purged && has_payload {
                        req_restore = Some(nid);
                    }

                    let bg = if is_selected {
                        lerp_color(pal.surface_hover, pal.accent_primary, 0.14)
                    } else if card_resp.hovered() {
                        pal.surface_hover
                    } else if purged {
                        pal.surface_disabled
                    } else {
                        pal.surface
                    }
                    .gamma_multiply(alpha_mul);

                    let r_u8 = (10.0 * zoom).clamp(5.0, 14.0) as u8;
                    painter.rect_filled(rect, CornerRadius::same(r_u8), bg);
                    if is_current || is_selected {
                        let ring_col = if is_current {
                            pal.accent_primary
                        } else {
                            pal.accent_white
                        }
                        .gamma_multiply(alpha_mul);
                        painter.rect_stroke(
                            rect,
                            CornerRadius::same(r_u8),
                            egui::Stroke::new(1.5, ring_col),
                            egui::StrokeKind::Inside,
                        );
                    }

                    // Left accent stripe
                    let stripe = Rect::from_min_max(
                        pos2(rect.left() + 2.0, rect.top() + 6.0 * zoom),
                        pos2(rect.left() + 5.5 * zoom, rect.bottom() - 6.0 * zoom),
                    );
                    painter.rect_filled(stripe, CornerRadius::same(2), cat_col.gamma_multiply(alpha_mul));

                    // Top row text: icon + #id + memory badge
                    let pad_x = 12.0 * zoom;
                    let top_y = rect.top() + 14.0 * zoom;
                    painter.text(
                        pos2(rect.left() + pad_x, top_y),
                        egui::Align2::LEFT_CENTER,
                        cat_icon,
                        icon_font((12.5 * zoom).clamp(9.0, 15.0)),
                        cat_col.gamma_multiply(alpha_mul),
                    );
                    painter.text(
                        pos2(rect.left() + pad_x + 17.0 * zoom, top_y),
                        egui::Align2::LEFT_CENTER,
                        format!("#{nid}"),
                        text_font((11.0 * zoom).clamp(8.0, 13.0)),
                        pal.text_muted.gamma_multiply(alpha_mul),
                    );

                    let badge_txt = if purged {
                        "FORGOTTEN".to_string()
                    } else if is_current && history.live_matches_current {
                        "CURRENT".to_string()
                    } else {
                        format_bytes_compact(est_bytes)
                    };
                    let badge_col = if purged {
                        pal.accent_red
                    } else if is_current && history.live_matches_current {
                        pal.accent_green
                    } else if is_big {
                        Color32::from_rgb(245, 178, 66)
                    } else {
                        pal.text_muted
                    }
                    .gamma_multiply(alpha_mul);
                    painter.text(
                        pos2(rect.right() - 10.0 * zoom, top_y),
                        egui::Align2::RIGHT_CENTER,
                        badge_txt,
                        text_font((10.5 * zoom).clamp(8.0, 12.5)),
                        badge_col,
                    );

                    // Label line
                    let max_chars = (24.0 * zoom.clamp(0.75, 1.35)) as usize;
                    let short_lbl: String = if label.chars().count() > max_chars {
                        let mut s: String = label.chars().take(max_chars.saturating_sub(1)).collect();
                        s.push('…');
                        s
                    } else {
                        label.clone()
                    };
                    painter.text(
                        pos2(rect.left() + pad_x, rect.top() + 34.0 * zoom),
                        egui::Align2::LEFT_CENTER,
                        short_lbl,
                        text_font((11.8 * zoom).clamp(8.5, 14.0)),
                        if purged { pal.text_muted } else { pal.text_primary }.gamma_multiply(alpha_mul),
                    );

                    // Footer row: object count + quick Restore & Purge Trash action pills
                    let foot_y = rect.bottom() - 14.0 * zoom;
                    let foot_txt = if purged {
                        "Data purged to save space".to_string()
                    } else {
                        format!("{active_objs} obj · {}", format_bytes_compact(est_bytes))
                    };
                    painter.text(
                        pos2(rect.left() + pad_x, foot_y),
                        egui::Align2::LEFT_CENTER,
                        foot_txt,
                        text_font((9.8 * zoom).clamp(7.5, 11.5)),
                        pal.text_muted.gamma_multiply(alpha_mul),
                    );

                    if zoom >= 0.65 && !purged && has_payload {
                        let btn_sz = 18.0 * zoom.min(1.15);
                        let trash_rect = Rect::from_center_size(
                            pos2(rect.right() - 14.0 * zoom, foot_y),
                            vec2(btn_sz, btn_sz),
                        );
                        let restore_rect = Rect::from_center_size(
                            pos2(trash_rect.left() - 12.0 * zoom, foot_y),
                            vec2(btn_sz, btn_sz),
                        );
                        if canvas_rect.contains_rect(trash_rect) {
                            let tr = ui.interact(
                                trash_rect,
                                Id::new(("shredder_hist_purge_btn", nid)),
                                Sense::click(),
                            );
                            let tcol = if tr.hovered() || is_big {
                                pal.accent_red
                            } else {
                                pal.text_muted
                            };
                            if tr.hovered() {
                                painter.rect_filled(
                                    trash_rect,
                                    CornerRadius::same(4),
                                    pal.accent_red.gamma_multiply(0.18),
                                );
                            }
                            painter.text(
                                trash_rect.center(),
                                egui::Align2::CENTER_CENTER,
                                icons::TRASH,
                                icon_font((11.5 * zoom).clamp(9.0, 14.0)),
                                tcol,
                            );
                            if tr.on_hover_text("Delete snapshot data from tree to free memory").clicked() {
                                req_purge_node = Some(nid);
                            }
                        }
                        if canvas_rect.contains_rect(restore_rect) {
                            let rr = ui.interact(
                                restore_rect,
                                Id::new(("shredder_hist_restore_btn", nid)),
                                Sense::click(),
                            );
                            let rcol = if rr.hovered() {
                                pal.accent_primary
                            } else {
                                pal.text_primary
                            };
                            if rr.hovered() {
                                painter.rect_filled(
                                    restore_rect,
                                    CornerRadius::same(4),
                                    pal.accent_primary.gamma_multiply(0.18),
                                );
                            }
                            painter.text(
                                restore_rect.center(),
                                egui::Align2::CENTER_CENTER,
                                icons::ARROW_COUNTER_CLOCKWISE,
                                icon_font((11.5 * zoom).clamp(9.0, 14.0)),
                                rcol,
                            );
                            if rr.on_hover_text("Restore this history state").clicked() {
                                req_restore = Some(nid);
                            }
                        }
                    }
                }

                if let Some(nid) = req_restore {
                    history.pending_restore_node = Some(nid);
                    chrome.history_selected_node = Some(nid);
                }
                if let Some(nid) = req_purge_node {
                    let freed = history.purge_node_data(nid);
                    toast_msg = Some((
                        icons::TRASH,
                        format!(
                            "Purged #{nid} data · freed {} (project forgot this snapshot)",
                            format_bytes_compact(freed)
                        ),
                        ShredderAccent::Green,
                    ));
                }
            }

            // Bottom-left canvas zoom controls overlay
            let zoom_bar = Rect::from_min_size(
                pos2(canvas_rect.left() + 10.0, canvas_rect.bottom() - 34.0),
                vec2(178.0, 26.0),
            );
            ui.painter().rect_filled(
                zoom_bar,
                CornerRadius::same(8),
                pal.surface.gamma_multiply(0.92),
            );
            ui.scope_builder(egui::UiBuilder::new().max_rect(zoom_bar.shrink2(vec2(6.0, 2.0))), |ui| {
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if ShredderPillButton::new("-")
                        .accent(ShredderAccent::Blue)
                        .height(20.0)
                        .show(ui)
                        .clicked()
                    {
                        chrome.history_zoom = (chrome.history_zoom - 0.15).clamp(0.45, 1.85);
                    }
                    ui.label(
                        egui::RichText::new(format!("{:.0}%", chrome.history_zoom * 100.0))
                            .font(text_font(11.0))
                            .color(pal.text_primary),
                    );
                    if ShredderPillButton::new("+")
                        .accent(ShredderAccent::Blue)
                        .height(20.0)
                        .show(ui)
                        .clicked()
                    {
                        chrome.history_zoom = (chrome.history_zoom + 0.15).clamp(0.45, 1.85);
                    }
                    ui.label(
                        egui::RichText::new("Drag pan · Scroll zoom")
                            .font(text_font(9.5))
                            .color(pal.text_muted),
                    );
                });
            });

            // ---- RIGHT INSPECTOR PANEL (Borderless) ----
            ui.painter().rect_filled(inspector_rect, canvas_rounding, pal.surface);

            ui.scope_builder(
                egui::UiBuilder::new().max_rect(inspector_rect.shrink2(vec2(12.0, 12.0))),
                |ui| {
                    let sel_id = chrome.history_selected_node.or(history.current_id);
                    let Some(nid) = sel_id else {
                        ui.label(
                            egui::RichText::new("NODE INSPECTOR")
                                .font(text_font(11.0))
                                .strong()
                                .color(pal.text_muted),
                        );
                        ui.add_space(10.0);
                        ui.label(
                            egui::RichText::new("Select any node in the mind-map to inspect its stored objects, jump across branches, or purge big data objects to free space.")
                                .font(text_font(12.0))
                                .color(pal.text_muted),
                        );
                        return;
                    };

                    let Some(node_clone) = history.node(nid).cloned() else {
                        return;
                    };
                    let (c_icon, c_col, c_name) = history_category_style(node_clone.category, &pal);

                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(c_icon)
                                .font(icon_font(15.0))
                                .color(c_col),
                        );
                        ui.label(
                            egui::RichText::new(format!("NODE #{} · {}", node_clone.id, c_name.to_uppercase()))
                                .font(text_font(11.5))
                                .strong()
                                .color(pal.text_muted),
                        );
                    });
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new(&node_clone.label)
                            .font(text_font(13.5))
                            .strong()
                            .color(pal.text_primary),
                    );
                    ui.label(
                        egui::RichText::new(format!(
                            "Step {} · Size {} · {} branch(es)",
                            node_clone.seq_index,
                            format_bytes_compact(node_clone.estimated_bytes),
                            node_clone.children.len()
                        ))
                        .font(text_font(11.0))
                        .color(pal.text_muted),
                    );

                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let can_restore = !node_clone.purged && node_clone.payload.is_some();
                        ui.add_enabled_ui(can_restore, |ui| {
                            if ShredderPillButton::new("Restore State")
                                .accent(ShredderAccent::Blue)
                                .height(28.0)
                                .show(ui)
                                .clicked()
                            {
                                history.pending_restore_node = Some(node_clone.id);
                            }
                            if ShredderPillButton::new("Purge Node")
                                .accent(ShredderAccent::Red)
                                .height(28.0)
                                .show(ui)
                                .on_hover_text("Drop this node's entire snapshot to free memory")
                                .clicked()
                            {
                                let freed = history.purge_node_data(node_clone.id);
                                toast_msg = Some((
                                    icons::TRASH,
                                    format!(
                                        "Purged #{} · freed {}",
                                        node_clone.id,
                                        format_bytes_compact(freed)
                                    ),
                                    ShredderAccent::Green,
                                ));
                            }
                        });
                    });

                    // Branch navigation links
                    if node_clone.parent_id.is_some() || !node_clone.children.is_empty() {
                        ui.add_space(8.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                            if let Some(pid) = node_clone.parent_id {
                                let pid_lbl = format!("<- #{pid}");
                                if ShredderPillButton::new(&pid_lbl)
                                    .accent(ShredderAccent::Blue)
                                    .height(22.0)
                                    .show(ui)
                                    .clicked()
                                {
                                    chrome.history_selected_node = Some(pid);
                                }
                            }
                            for &cid in &node_clone.children {
                                let cid_lbl = format!("#{cid} ->");
                                if ShredderPillButton::new(&cid_lbl)
                                    .accent(ShredderAccent::Green)
                                    .height(22.0)
                                    .show(ui)
                                    .clicked()
                                {
                                    chrome.history_selected_node = Some(cid);
                                }
                            }
                        });
                    }

                    ui.add_space(8.0);
                    shredder_divider(ui);
                    ui.add_space(6.0);
                    ui.label(
                        egui::RichText::new("DATA OBJECTS IN SNAPSHOT")
                            .font(text_font(10.5))
                            .strong()
                            .color(pal.text_muted),
                    );
                    ui.label(
                        egui::RichText::new("Delete big data objects to free memory (the project forgets them).")
                            .font(text_font(10.0))
                            .color(pal.text_subtle),
                    );
                    ui.add_space(6.0);

                    let mut purge_single: Option<(u64, usize, String)> = None;
                    let mut purge_global: Option<(u64, String)> = None;

                    egui::ScrollArea::vertical()
                        .id_salt(("shredder_history_inspector_objs", node_clone.id))
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 6.0;
                            if node_clone.object_entries.is_empty() {
                                ui.label(
                                    egui::RichText::new("No scene objects in this snapshot.")
                                        .font(text_font(11.5))
                                        .color(pal.text_muted),
                                );
                            }
                            for (idx, entry) in node_clone.object_entries.iter().enumerate() {
                                let is_heavy = !entry.purged
                                    && entry.estimated_bytes >= SceneHistory::BIG_DATA_THRESHOLD_BYTES;
                                let row_bg = if entry.purged {
                                    pal.surface_disabled
                                } else if is_heavy {
                                    lerp_color(pal.canvas_bg, pal.accent_red, 0.08)
                                } else {
                                    pal.canvas_bg
                                };
                                egui::Frame::new()
                                    .fill(row_bg)
                                    .corner_radius(CornerRadius::same(8))
                                    .inner_margin(egui::Margin::symmetric(8, 6))
                                    .show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            ui.vertical(|ui| {
                                                let mut name_rt = egui::RichText::new(&entry.name)
                                                    .font(text_font(12.0))
                                                    .color(if entry.purged {
                                                        pal.text_muted
                                                    } else {
                                                        pal.text_primary
                                                    });
                                                if entry.purged {
                                                    name_rt = name_rt.strikethrough();
                                                }
                                                ui.label(name_rt);
                                                let sz_txt = if entry.purged {
                                                    format!("{} · Forgotten", entry.kind_label)
                                                } else {
                                                    format!(
                                                        "{} · {}",
                                                        entry.kind_label,
                                                        format_bytes_compact(entry.estimated_bytes)
                                                    )
                                                };
                                                let sz_col = if entry.purged {
                                                    pal.accent_red
                                                } else if is_heavy {
                                                    Color32::from_rgb(245, 178, 66)
                                                } else {
                                                    pal.text_muted
                                                };
                                                ui.label(
                                                    egui::RichText::new(sz_txt)
                                                        .font(text_font(10.0))
                                                        .color(sz_col),
                                                );
                                            });
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    if !entry.purged {
                                                        if ShredderPillButton::new(icons::TRASH)
                                                            .accent(ShredderAccent::Red)
                                                            .height(22.0)
                                                            .show(ui)
                                                            .on_hover_text("Delete this object's data from this node to free space")
                                                            .clicked()
                                                        {
                                                            purge_single = Some((
                                                                node_clone.id,
                                                                idx,
                                                                entry.name.clone(),
                                                            ));
                                                        }
                                                        if let Some(order) = entry.obj_created_order
                                                            && (is_heavy || entry.kind_label == "3D Mesh")
                                                            && ShredderPillButton::new("Forget All")
                                                                .accent(ShredderAccent::Red)
                                                                .height(22.0)
                                                                .show(ui)
                                                                .on_hover_text("Erase this heavy object from EVERY node in the History Tree to reclaim all RAM")
                                                                .clicked()
                                                        {
                                                            purge_global = Some((order, entry.name.clone()));
                                                        }
                                                    }
                                                },
                                            );
                                        });
                                    });
                            }
                        });

                    if let Some((nid_p, eidx, ename)) = purge_single {
                        let freed = history.purge_object_from_node(nid_p, eidx);
                        toast_msg = Some((
                            icons::TRASH,
                            format!(
                                "Forgot '{ename}' in #{nid_p} · freed {}",
                                format_bytes_compact(freed)
                            ),
                            ShredderAccent::Green,
                        ));
                    }
                    if let Some((order, ename)) = purge_global {
                        let (cnt, freed) = history.purge_object_across_tree(order);
                        toast_msg = Some((
                            icons::ERASER,
                            format!(
                                "Forgot '{ename}' across {cnt} node(s) · freed {}",
                                format_bytes_compact(freed)
                            ),
                            ShredderAccent::Green,
                        ));
                    }
                },
            );
        });

    if let Some((ic, msg, accent)) = toast_msg {
        chrome.toasts.push(ctx, ic, msg, accent);
    }
    if should_close {
        chrome.history_tree_open = false;
    }
}

fn render_top_bar_zen_popup(
    ctx: &egui::Context,
    trigger_resp: &egui::Response,
    top_bar_bottom: f32,
    hide_ui: &mut bool,
    hide_grid_and_axes: &mut bool,
) {
    let pal = active_palette(ctx);
    let popup_id = Id::new(("shredder_top_bar", "zen_popup"));
    let gap = (top_bar_bottom - trigger_resp.rect.bottom()).max(0.0) + 8.0;

    Popup::menu(trigger_resp)
        .id(popup_id)
        .align(egui::RectAlign::BOTTOM_END)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .gap(gap)
        .frame(egui::Frame::NONE)
        .show(|ui| {
            crate::ui::ShredderCard::new("topbar_zen_card")
                .padding(egui::Margin::same(16))
                .min_width(232.0)
                .max_width(248.0)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 10.0;
                    ui.label(
                        egui::RichText::new("ZEN MODE")
                            .font(text_font(11.0))
                            .strong()
                            .color(pal.text_muted),
                    );
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new("Hide UI")
                                .font(text_font(13.0))
                                .color(pal.text_primary),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ShredderSwitch::new(hide_ui).size(24.0).show(ui);
                        });
                    });
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new("Hide Grid & Axes")
                                .font(text_font(13.0))
                                .color(pal.text_primary),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ShredderSwitch::new(hide_grid_and_axes).size(24.0).show(ui);
                        });
                    });
                });
        });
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

#[allow(clippy::too_many_arguments)]
fn render_scene_objects_directory_items(
    ctx: &egui::Context,
    left_rect: Rect,
    chrome: &mut WindowChromeState,
    global_material: CadMaterialKind,
    items: &mut [(Entity, &mut CadSceneObject)],
    cad_actions: &mut CadObjectActionQueue,
    mut tool_opt: Option<&mut ActiveToolState>,
    mut surface_wb: Option<&mut SurfaceWorkbenchState>,
    mut setup_wb: Option<&mut SetupWorkbenchState>,
    surf_parametric: &HashMap<Entity, bool>,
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

    let mut list_bounds_rect = Rect::NOTHING;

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
                ui.spacing_mut().item_spacing.y = 5.0;

                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("Scene Objects")
                            .font(text_font(14.0))
                            .strong()
                            .color(pal.text_primary),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let (col_rect, col_resp) =
                            ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
                        if col_resp.hovered() {
                            ctx.set_cursor_icon(CursorIcon::PointingHand);
                            ui.painter().rect_filled(
                                col_rect,
                                CornerRadius::from(6.0),
                                pal.surface_hover,
                            );
                        }
                        let col_tint = if col_resp.hovered() {
                            pal.accent_primary
                        } else {
                            pal.text_muted
                        };
                        let col_g = ui.painter().layout_no_wrap(
                            icons::CARET_LEFT.to_owned(),
                            icon_font(13.0),
                            col_tint,
                        );
                        ui.painter().galley(
                            col_rect.center() - col_g.size() * 0.5,
                            col_g,
                            col_tint,
                        );
                        if col_resp.on_hover_text("Collapse Scene Objects").clicked() {
                            chrome.left_panel_open = false;
                        }

                        ui.add_space(4.0);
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

                // Search bar tucked directly below the "Scene Objects" header
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let has_query = !chrome.directory_search.is_empty();
                    let clear_btn_w = if has_query { 26.0 } else { 0.0 };
                    let field_w = (inner.width() - clear_btn_w).max(96.0);
                    let sr = ShredderTextField::new(&mut chrome.directory_search)
                        .icon(icons::MAGNIFYING_GLASS)
                        .placeholder("Search scene objects (Ctrl+F)...")
                        .width(field_w)
                        .height(27.0)
                        .show(ui);
                    if chrome.top_search_focus_req {
                        sr.request_focus();
                        chrome.top_search_focus_req = false;
                    }
                    if has_query {
                        let (cr, cresp) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
                        if cresp.hovered() {
                            ctx.set_cursor_icon(CursorIcon::PointingHand);
                            ui.painter().rect_filled(
                                cr,
                                CornerRadius::from(11.0),
                                pal.accent_red.gamma_multiply(0.22),
                            );
                        }
                        let fg = if cresp.hovered() {
                            pal.accent_red
                        } else {
                            pal.text_muted
                        };
                        let g = ui.painter().layout_no_wrap(icons::X.to_owned(), icon_font(12.0), fg);
                        ui.painter().galley(cr.center() - g.size() * 0.5, g, fg);
                        if cresp.on_hover_text("Clear search").clicked() {
                            chrome.directory_search.clear();
                        }
                    }
                });

                shredder_divider(ui);

                let list_top = ui.cursor().top() + 2.0;
                let list_rect = Rect::from_min_max(
                    pos2(inner.left(), list_top),
                    pos2(inner.right(), inner.bottom().max(list_top + 24.0)),
                );
                list_bounds_rect = list_rect;

                // Partition matched indices cleanly into Sketches, Datum Planes, 3D Objects, and References & Meshes
                let mut sketch_idxs: Vec<usize> = Vec::new();
                let mut plane_idxs: Vec<usize> = Vec::new();
                let mut solid_idxs: Vec<usize> = Vec::new();
                let mut ref_idxs: Vec<usize> = Vec::new();
                for &idx in &matched_indices {
                    match items[idx].1.kind {
                        CadObjectKind::Sketch => sketch_idxs.push(idx),
                        CadObjectKind::Plane => plane_idxs.push(idx),
                        CadObjectKind::ReferenceImage | CadObjectKind::ImportedMesh => {
                            ref_idxs.push(idx)
                        }
                        _ => solid_idxs.push(idx),
                    }
                }
                let active_group_count = [
                    !sketch_idxs.is_empty(),
                    !plane_idxs.is_empty(),
                    !solid_idxs.is_empty(),
                    !ref_idxs.is_empty(),
                ]
                .into_iter()
                .filter(|&v| v)
                .count();
                let use_groups = active_group_count > 1;

                ui.scope_builder(egui::UiBuilder::new().max_rect(list_rect), |ui| {
                    ui.set_clip_rect(list_rect);
                    egui::ScrollArea::vertical()
                        .id_salt("scene_dir_rows_scroll")
                        .max_height(list_rect.height())
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 4.0;
                            if matched_indices.is_empty() {
                                ui.add_space(10.0);
                                ui.label(
                                    egui::RichText::new(if total_count == 0 {
                                        "Scene is empty"
                                    } else {
                                        "No matching objects"
                                    })
                                    .font(text_font(12.0))
                                    .color(pal.text_muted),
                                );
                            }

                            let group_specs: [(&str, u8, &Vec<usize>); 4] = [
                                ("SKETCHES", 0, &sketch_idxs),
                                ("DATUM PLANES", 1, &plane_idxs),
                                ("3D OBJECTS", 2, &solid_idxs),
                                ("REFERENCES & MESHES", 3, &ref_idxs),
                            ];

                            for (grp_label, grp_id, grp_indices) in group_specs {
                                if grp_indices.is_empty() {
                                    continue;
                                }
                                let is_open = if !use_groups {
                                    true
                                } else {
                                    let open_flag = match grp_id {
                                        0 => &mut chrome.dir_group_sketches_open,
                                        1 => &mut chrome.dir_group_planes_open,
                                        3 => &mut chrome.dir_group_refs_open,
                                        _ => &mut chrome.dir_group_solids_open,
                                    };
                                    let hdr_resp = ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 5.0;
                                        let caret = if *open_flag {
                                            icons::CARET_DOWN
                                        } else {
                                            icons::CARET_RIGHT
                                        };
                                        let btn = ui.add(
                                            egui::Button::new(
                                                egui::RichText::new(format!(
                                                    "{caret}  {grp_label}  ({})",
                                                    grp_indices.len()
                                                ))
                                                .font(text_font(10.0))
                                                .strong()
                                                .color(pal.text_subtle),
                                            )
                                            .frame(false),
                                        );
                                        if btn.hovered() {
                                            ctx.set_cursor_icon(CursorIcon::PointingHand);
                                        }
                                        if btn.clicked() {
                                            *open_flag = !*open_flag;
                                        }
                                    });
                                    let _ = hdr_resp;
                                    *open_flag
                                };
                                if !is_open {
                                    continue;
                                }

                                for &idx in grp_indices {
                                    let (entity, ref mut obj) = items[idx];
                                    let row_w = ui.available_width();
                                    let row_h = 34.0;
                                    let (row_rect, _) =
                                        ui.allocate_exact_size(vec2(row_w, row_h), Sense::hover());

                                    let icon_col_w = 22.0;
                                    let btn_sz = 20.0;
                                    let btn_gap = 3.0;
                                    let show_edit_btn = matches!(
                                        obj.kind,
                                        CadObjectKind::Sketch
                                            | CadObjectKind::Plane
                                            | CadObjectKind::Surface
                                    ) || obj.kind.is_setup_only();
                                    let right_btns_w = if show_edit_btn {
                                        btn_sz * 3.0 + btn_gap * 2.0 + 4.0
                                    } else {
                                        btn_sz * 2.0 + btn_gap + 4.0
                                    };

                                    let edit_rect = show_edit_btn.then(|| {
                                        Rect::from_center_size(
                                            pos2(
                                                row_rect.right()
                                                    - 6.0
                                                    - (btn_sz + btn_gap) * 2.0
                                                    - btn_sz * 0.5,
                                                row_rect.center().y,
                                            ),
                                            vec2(btn_sz, btn_sz),
                                        )
                                    });
                                    let sel_rect = Rect::from_center_size(
                                        pos2(
                                            row_rect.right() - 6.0 - btn_sz - btn_gap - btn_sz * 0.5,
                                            row_rect.center().y,
                                        ),
                                        vec2(btn_sz, btn_sz),
                                    );
                                    let eye_rect = Rect::from_center_size(
                                        pos2(row_rect.right() - 6.0 - btn_sz * 0.5, row_rect.center().y),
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
                                    let base_bg = pal.surface.gamma_multiply(0.42);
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
                                                pos2(row_rect.left() + 2.0, row_rect.top() + 7.0),
                                                vec2(3.0, row_rect.height() - 14.0),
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
                                        icon_font(14.5),
                                        kind_col,
                                    );
                                    ui.painter().galley(
                                        pos2(
                                            row_rect.left() + 8.0,
                                            row_rect.center().y - kind_g.size().y * 0.5,
                                        ),
                                        kind_g,
                                        kind_col,
                                    );

                                    let text_left = row_rect.left() + icon_col_w + 6.0;
                                    let text_right = (body_rect.right() - 2.0).max(text_left + 24.0);
                                    let name_slot = Rect::from_min_max(
                                        pos2(text_left, row_rect.top() + 4.0),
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
                                                .font(text_font(12.5))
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
                                            text_font(12.5),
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

                                    // Hover-reveal action icons (stay visible when active/locked/hidden!)
                                    let is_cur_edit = tool_opt
                                        .as_ref()
                                        .is_some_and(|t| t.is_editing_entity(entity))
                                        || surface_wb.as_ref().is_some_and(|wb| {
                                            wb.editing_surface_entity == Some(entity)
                                                || wb.freedom_edit
                                                    .as_ref()
                                                    .is_some_and(|s| s.entity == entity)
                                        })
                                        || setup_wb.as_ref().is_some_and(|swb| {
                                            swb.active_tool != crate::setup_tools::SetupToolKind::Idle
                                                && swb.selected_entity == Some(entity)
                                        });
                                    if let (Some(er), Some(eref)) = (edit_rect, &edit_resp)
                                        && (row_hovered || is_cur_edit || obj.selected)
                                    {
                                        let edit_tint = if is_cur_edit || eref.hovered() {
                                            pal.accent_primary
                                        } else {
                                            lerp_color(pal.text_muted, pal.text_primary, 0.55)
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
                                            icon_font(12.5),
                                            edit_tint,
                                        );
                                        ui.painter().galley(
                                            er.center() - edit_g.size() * 0.5,
                                            edit_g,
                                            edit_tint,
                                        );
                                    }

                                    if row_hovered || !obj.selectable {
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
                                            lerp_color(pal.text_muted, pal.text_primary, 0.48)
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
                                            icon_font(12.5),
                                            sel_tint,
                                        );
                                        ui.painter().galley(
                                            sel_rect.center() - sel_g.size() * 0.5,
                                            sel_g,
                                            sel_tint,
                                        );
                                    }

                                    if row_hovered || !obj.visible {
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
                                            lerp_color(pal.text_muted, pal.text_primary, 0.48)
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
                                            icon_font(12.5),
                                            eye_tint,
                                        );
                                        ui.painter().galley(
                                            eye_rect.center() - eye_g.size() * 0.5,
                                            eye_g,
                                            eye_tint,
                                        );
                                    }

                                    if let Some(ref eref) = edit_resp {
                                        if eref.clicked() {
                                            let is_param = surf_parametric
                                                .get(&entity)
                                                .copied()
                                                .unwrap_or(true);
                                            trigger_pencil_edit_for_entity(
                                                entity,
                                                obj.kind,
                                                is_param,
                                                true,
                                                chrome,
                                                cad_actions,
                                                tool_opt.as_deref_mut(),
                                                surface_wb.as_deref_mut(),
                                                setup_wb.as_deref_mut(),
                                            );
                                        }
                                        let edit_tip = match obj.kind {
                                            CadObjectKind::Sketch => "Edit Sketch (Tab)",
                                            CadObjectKind::Plane => "Edit Datum Plane (Tab)",
                                            CadObjectKind::Surface => "Edit Surface (Tab)",
                                            CadObjectKind::ReferenceImage => "Edit Image (Tab)",
                                            CadObjectKind::ImportedMesh => "Edit Mesh (Tab)",
                                            _ => "Edit (Tab)",
                                        };
                                        let _ = eref.clone().on_hover_text(edit_tip);
                                    }
                                    if sel_resp.clicked() {
                                        obj.selectable = !obj.selectable;
                                    }
                                    if eye_resp.clicked() {
                                        obj.visible = !obj.visible;
                                    }

                                    let _ = sel_resp.on_hover_text(if obj.selectable {
                                        "Selectable (Click to lock)"
                                    } else {
                                        "Locked (Click to unlock)"
                                    });
                                    let _ = eye_resp.on_hover_text(if obj.visible {
                                        "Visible (Click to hide)"
                                    } else {
                                        "Hidden (Click to show)"
                                    });

                                    if body_resp.double_clicked() {
                                        // Double-click in Scene Explorer only renames; editing in Surface or Setup Mode
                                        // starts explicitly via Right-Click -> Edit in Surface/Setup Mode.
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
                            }
                        });
                });
            });
        });

    Some((area_resp.response.rect, list_bounds_rect))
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

/// Renders an invisible 6px inner-edge drag handle on a docked side panel with an accent hover hairline.
fn render_panel_resize_handle(
    ctx: &egui::Context,
    id_salt: &str,
    edge_x: f32,
    top_y: f32,
    bottom_y: f32,
    gate: &mut ViewportInputGate,
) -> Option<f32> {
    if bottom_y <= top_y + 20.0 {
        return None;
    }
    let pal = active_palette(ctx);
    let handle_w = 8.0_f32;
    let rect = Rect::from_min_max(
        pos2(edge_x - handle_w * 0.5, top_y),
        pos2(edge_x + handle_w * 0.5, bottom_y),
    );
    let mut delta_x: Option<f32> = None;

    egui::Area::new(Id::new(id_salt))
        .order(egui::Order::Middle)
        .fixed_pos(rect.min)
        .show(ctx, |ui| {
            let (alloc, resp) = ui.allocate_exact_size(rect.size(), Sense::drag());
            let active = resp.hovered() || resp.dragged();
            if active {
                ctx.set_cursor_icon(CursorIcon::ResizeHorizontal);
                gate.pointer_over_ui = true;
            }
            let t = ctx.animate_bool_with_time(Id::new((id_salt, "hl")), active, 0.12);
            if t > 0.02 {
                let line_rect = Rect::from_center_size(
                    alloc.center(),
                    vec2(2.0, (alloc.height() * 0.36).clamp(44.0, 140.0)),
                );
                ui.painter().rect_filled(
                    line_rect,
                    CornerRadius::from(1.0),
                    pal.accent_primary.gamma_multiply(0.85 * t),
                );
            }
            if resp.dragged() {
                let dx = resp.drag_delta().x;
                if dx.abs() > 0.01 {
                    delta_x = Some(dx);
                }
            }
        });

    delta_x
}

/// Renders a slim frosted floating reopen pill at the left or right viewport edge when a panel is collapsed.
#[allow(clippy::too_many_arguments)]
fn render_collapsed_panel_tab(
    ctx: &egui::Context,
    id_salt: &str,
    anchor: Pos2,
    align_right: bool,
    label: &str,
    icon: &str,
    blur_tex: Option<TextureId>,
    gate: &mut ViewportInputGate,
) -> (Rect, bool) {
    let pal = active_palette(ctx);
    let tab_h = metrics::DROPDOWN_HEIGHT;
    let label_w = ctx.fonts_mut(|f| {
        f.layout_no_wrap(label.to_owned(), text_font(12.0), pal.text_primary)
            .size()
            .x
    });
    let tab_w = (label_w + 38.0).clamp(76.0, 124.0);
    let min_x = if align_right { anchor.x - tab_w } else { anchor.x };
    let rect = Rect::from_min_size(pos2(min_x, anchor.y), vec2(tab_w, tab_h));
    let rounding = metrics::pill_radius(tab_h);

    draw_frosted_bar(ctx, &format!("{id_salt}_bg"), rect, rounding, blur_tex);

    let mut clicked = false;
    let resp = egui::Area::new(Id::new(id_salt))
        .order(egui::Order::Middle)
        .fixed_pos(rect.min)
        .show(ctx, |ui| {
            let (alloc, resp) = ui.allocate_exact_size(rect.size(), Sense::click());
            if resp.hovered() {
                ctx.set_cursor_icon(CursorIcon::PointingHand);
                gate.pointer_over_ui = true;
            }
            let t = ctx.animate_bool_with_time(Id::new((id_salt, "hov")), resp.hovered(), 0.12);
            if t > 0.01 {
                ui.painter()
                    .rect_filled(alloc, rounding, pal.accent_primary.gamma_multiply(t));
            }
            let fg = lerp_color(pal.text_primary, pal.accent_fg, t);
            let ic_g = ui
                .painter()
                .layout_no_wrap(icon.to_owned(), icon_font(13.0), fg);
            let tx_g = ui
                .painter()
                .layout_no_wrap(label.to_owned(), text_font(12.0), fg);
            let gap = 5.0;
            let total = ic_g.size().x + gap + tx_g.size().x;
            let start_x = alloc.center().x - total * 0.5;
            if align_right {
                ui.painter().galley(
                    pos2(start_x, alloc.center().y - ic_g.size().y * 0.5),
                    ic_g.clone(),
                    fg,
                );
                ui.painter().galley(
                    pos2(start_x + ic_g.size().x + gap, alloc.center().y - tx_g.size().y * 0.5),
                    tx_g,
                    fg,
                );
            } else {
                ui.painter().galley(
                    pos2(start_x, alloc.center().y - tx_g.size().y * 0.5),
                    tx_g.clone(),
                    fg,
                );
                ui.painter().galley(
                    pos2(start_x + tx_g.size().x + gap, alloc.center().y - ic_g.size().y * 0.5),
                    ic_g,
                    fg,
                );
            }
            if resp.on_hover_text(format!("Expand {label} Panel")).clicked() {
                clicked = true;
            }
            alloc
        });

    (resp.inner, clicked)
}

/// Renders the live Right-Side Inspector card in Observe Mode:
/// - Selected object: Identity, Visible/Selectable toggles, Quick Actions, and full Material/Display/Edge/Vertex overrides.
/// - No selection: Clean Scene Overview (object counts, global Material & HDRI readout, quick actions).
/// Renders the Surface Mode Right Inspector card inside the frosted floating right panel.
#[allow(clippy::too_many_arguments)]
fn render_surface_right_card(
    ctx: &egui::Context,
    right_rect: Rect,
    wb: &mut SurfaceWorkbenchState,
    workspace_mode: usize,
    right_panel_open: &mut bool,
    cad_objects: &mut Query<(
        Entity,
        &mut CadSceneObject,
        Option<&SketchData>,
        Option<&DatumPlaneData>,
        Option<&mut CadSurfaceData>,
    )>,
    mut snap_masks: Option<&mut crate::cad_tools::SnapMasks>,
) {
    let pal = active_palette(ctx);
    let inner = floating_card_inner_rect(right_rect);
    if inner.width() < 100.0 || inner.height() < 100.0 {
        return;
    }

    // Surface editing in the right panel ONLY opens when explicitly requested via
    // Right-Click -> "Edit in Surface Mode" (or Freedom CV edit) — clicking or double-clicking
    // an existing surface in Surface Mode merely selects it!
    let editing_surf_entity: Option<Entity> = wb
        .editing_surface_entity
        .filter(|&e| cad_objects.get(e).is_ok_and(|(_, _, _, _, sd)| sd.is_some()));
    if wb.editing_surface_entity.is_some() && editing_surf_entity.is_none() {
        wb.editing_surface_entity = None;
    }

    let (datum_surfaces, datum_planes): (Vec<(Entity, String)>, Vec<(Entity, String)>) =
        if wb.tool == crate::surface_tools::SurfaceToolKind::CurveOnSurfaceDatum {
            let mut surfs = Vec::new();
            let mut planes = Vec::new();
            for (e, o, _, pl, sd) in cad_objects.iter() {
                if !o.visible {
                    continue;
                }
                if sd.is_some() {
                    surfs.push((e, o.name.clone()));
                } else if pl.is_some() {
                    planes.push((e, o.name.clone()));
                }
            }
            (surfs, planes)
        } else {
            (Vec::new(), Vec::new())
        };

    let mut rebuild_entity: Option<Entity> = None;

    egui::Area::new(Id::new("shredder_surface_right_card"))
        .order(egui::Order::Middle)
        .fixed_pos(right_rect.min)
        .constrain_to(right_rect)
        .show(ctx, |ui| {
            ui.set_min_size(right_rect.size());
            ui.set_max_size(right_rect.size());
            ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
                ui.set_min_size(inner.size());
                ui.set_max_size(inner.size());
                ui.spacing_mut().item_spacing.y = 6.0;

                // Header row matching Sketch Mode & Setup Mode (15px bold dynamic title + shared 22x22 collapse caret)
                let surf_header_title = if wb.freedom_edit.is_some() {
                    "Freedom NURBS"
                } else if wb.tool != crate::surface_tools::SurfaceToolKind::Select {
                    wb.tool.label()
                } else if editing_surf_entity.is_some() {
                    "Edit Surface"
                } else {
                    "Create Surface"
                };
                ui.horizontal(|ui| {
                    ui.set_width(inner.width());
                    ui.label(
                        egui::RichText::new(surf_header_title)
                            .font(text_font(15.0))
                            .strong()
                            .color(pal.text_primary),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if render_shared_collapse_caret(ui, "Collapse Panel") {
                            *right_panel_open = false;
                        }
                    });
                });
                shredder_divider(ui);

                let footer_active = surface_right_panel_footer_active(wb, workspace_mode);
                let editing_selected_surf = !footer_active && editing_surf_entity.is_some();
                let footer_reserve = if footer_active {
                    88.0
                } else if editing_selected_surf {
                    58.0
                } else {
                    0.0
                };
                let scroll_max_h = (ui.available_height() - footer_reserve).max(90.0);

                egui::ScrollArea::vertical()
                    .id_salt("shredder_surface_inspector_scroll")
                    .auto_shrink([false, false])
                    .max_height(scroll_max_h)
                    .show(ui, |ui| {
                        if let Some(sel_e) = editing_surf_entity
                            && let Ok((e, obj, _, _, Some(mut surf_data))) =
                                cad_objects.get_mut(sel_e)
                        {
                            let mut modified = false;
                            let name_copy = obj.name.clone();
                            render_surface_right_inspector_section(
                                ui,
                                wb,
                                workspace_mode,
                                Some(SelectedSurfaceUiView {
                                    entity: e,
                                    name: &name_copy,
                                    data: &mut surf_data,
                                    modified: &mut modified,
                                }),
                                snap_masks.as_deref_mut(),
                                (&datum_surfaces, &datum_planes),
                            );
                            if modified {
                                rebuild_entity = Some(e);
                            }
                        } else {
                            render_surface_right_inspector_section(
                                ui,
                                wb,
                                workspace_mode,
                                None,
                                snap_masks.as_deref_mut(),
                                (&datum_surfaces, &datum_planes),
                            );
                        }
                    });

                if footer_active {
                    render_surface_right_panel_footer(ui, wb, workspace_mode);
                } else if editing_selected_surf {
                    shredder_divider(ui);
                    ui.add_space(4.0);
                    let (footer_rect, _) = ui.allocate_exact_size(
                        vec2(ui.available_width(), 44.0),
                        egui::Sense::hover(),
                    );
                    let (done_clicked, _) = crate::ui::render_right_panel_confirm_cancel_footer(
                        ui,
                        footer_rect,
                        true,
                        "Done",
                        "Finish editing surface & return to Create Surface",
                        true,
                        false,
                        "Cancel",
                        "",
                    );
                    if done_clicked {
                        wb.push_action(SurfaceAction::CloseSurfaceEditor);
                    }
                }
            });
        });

    if let Some(ent) = rebuild_entity {
        wb.push_action(SurfaceAction::ApplyRebuildSelected(ent));
    }
}

#[allow(clippy::too_many_arguments)]
fn render_observe_inspector_card(
    ctx: &egui::Context,
    right_rect: Rect,
    chrome: &mut WindowChromeState,
    display: &ViewportDisplayState,
    global_material: CadMaterialKind,
    mat_previews: Option<&MaterialPreviewTextures>,
    hdri_state: Option<&GlobalHdriState>,
    cam_state: &mut ViewportCameraState,
    cad_objects: &mut Query<(
        Entity,
        &mut CadSceneObject,
        Option<&SketchData>,
        Option<&DatumPlaneData>,
        Option<&mut CadSurfaceData>,
    )>,
    cad_actions: &mut CadObjectActionQueue,
    mut tool_opt: Option<&mut ActiveToolState>,
    mut surface_wb: Option<&mut SurfaceWorkbenchState>,
) {
    let pal = active_palette(ctx);
    let inner = floating_card_inner_rect(right_rect);
    if inner.width() < 100.0 || inner.height() < 100.0 {
        return;
    }

    let mut total_count = 0usize;
    let mut solid_count = 0usize;
    let mut sketch_count = 0usize;
    let mut plane_count = 0usize;
    let mut selected_count = 0usize;
    let mut primary_selected: Option<Entity> = None;

    for (e, obj, _, _, _) in cad_objects.iter() {
        total_count += 1;
        match obj.kind {
            CadObjectKind::Sketch => sketch_count += 1,
            CadObjectKind::Plane => plane_count += 1,
            _ => solid_count += 1,
        }
        if obj.selected {
            selected_count += 1;
            if primary_selected.is_none() {
                primary_selected = Some(e);
            }
        }
    }

    egui::Area::new(Id::new("shredder_observe_inspector_card"))
        .order(egui::Order::Middle)
        .fixed_pos(right_rect.min)
        .constrain_to(right_rect)
        .show(ctx, |ui| {
            ui.set_min_size(right_rect.size());
            ui.set_max_size(right_rect.size());

            ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
                ui.set_min_size(inner.size());
                ui.set_max_size(inner.size());
                ui.spacing_mut().item_spacing.y = 7.0;

                if let Some(target_e) = primary_selected
                    && let Ok((_, mut obj, _, _, surf_opt)) = cad_objects.get_mut(target_e)
                {
                    let surf_curv_stats = surf_opt.as_deref().map(|sd| sd.curvature_stats());
                    // Selected Object Header
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(obj.kind.icon())
                                .font(icon_font(16.0))
                                .color(pal.accent_primary),
                        );
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 0.0;
                            let header_name = if selected_count > 1 {
                                format!("{} (+{})", obj.name, selected_count - 1)
                            } else {
                                obj.name.clone()
                            };
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(header_name)
                                        .font(text_font(13.5))
                                        .strong()
                                        .color(pal.text_primary),
                                )
                                .truncate(),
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
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let (col_rect, col_resp) =
                                ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
                            if col_resp.hovered() {
                                ctx.set_cursor_icon(CursorIcon::PointingHand);
                                ui.painter().rect_filled(
                                    col_rect,
                                    CornerRadius::from(6.0),
                                    pal.surface_hover,
                                );
                            }
                            let col_tint = if col_resp.hovered() {
                                pal.accent_primary
                            } else {
                                pal.text_muted
                            };
                            let col_g = ui.painter().layout_no_wrap(
                                icons::CARET_RIGHT.to_owned(),
                                icon_font(13.0),
                                col_tint,
                            );
                            ui.painter().galley(
                                col_rect.center() - col_g.size() * 0.5,
                                col_g,
                                col_tint,
                            );
                            if col_resp.on_hover_text("Collapse Inspector").clicked() {
                                chrome.right_panel_open = false;
                            }

                            if obj.has_any_override() {
                                ui.add_space(4.0);
                                if ShredderPillButton::new("Reset")
                                    .icon(icons::ARROW_COUNTER_CLOCKWISE)
                                    .accent(ShredderAccent::Blue)
                                    .height(24.0)
                                    .show(ui)
                                    .on_hover_text("Reset all local appearance overrides")
                                    .clicked()
                                {
                                    obj.reset_overrides();
                                }
                            }
                        });
                    });

                    shredder_divider(ui);

                    let scroll_h = (inner.bottom() - ui.cursor().top()).max(60.0);
                    egui::ScrollArea::vertical()
                        .id_salt(("observe_inspector_scroll", target_e))
                        .max_height(scroll_h)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            let content_w = (ui.available_width() - 6.0).max(140.0);
                            ui.set_max_width(content_w);
                            ui.spacing_mut().item_spacing.y = 8.0;

                            // Visibility & Selectable switches
                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new("Visible")
                                        .font(text_font(12.0))
                                        .color(pal.text_primary),
                                );
                                ShredderSwitch::new(&mut obj.visible)
                                    .size(22.0)
                                    .show(ui);
                                ui.add_space(10.0);
                                ui.label(
                                    egui::RichText::new("Selectable")
                                        .font(text_font(12.0))
                                        .color(pal.text_primary),
                                );
                                ShredderSwitch::new(&mut obj.selectable)
                                    .size(22.0)
                                    .show(ui);
                            });

                            // Quick Action Pills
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
                                    .height(26.0)
                                    .show(ui)
                                    .clicked()
                                {
                                    chrome.workspace_mode = WORKSPACE_MODE_SKETCH;
                                    if let Some(ref mut t) = tool_opt {
                                        t.workspace_mode = WORKSPACE_MODE_SKETCH;
                                        t.edit_entity_requested = Some(target_e);
                                    }
                                }
                                if ShredderPillButton::new("Frame")
                                    .icon(icons::MAGNIFYING_GLASS_PLUS)
                                    .accent(ShredderAccent::Blue)
                                    .height(26.0)
                                    .show(ui)
                                    .clicked()
                                {
                                    cad_actions.push(CadObjectAction::Frame(target_e));
                                }
                                if ShredderPillButton::new("Duplicate")
                                    .icon(icons::COPY)
                                    .accent(ShredderAccent::Blue)
                                    .height(26.0)
                                    .show(ui)
                                    .clicked()
                                {
                                    cad_actions.push(CadObjectAction::Duplicate(target_e));
                                }
                                if ShredderPillButton::new("Rename")
                                    .icon(icons::PENCIL_SIMPLE)
                                    .accent(ShredderAccent::Blue)
                                    .height(26.0)
                                    .show(ui)
                                    .clicked()
                                {
                                    chrome.left_panel_open = true;
                                    chrome.renaming_entity = Some(target_e);
                                    chrome.rename_buf = obj.name.clone();
                                    chrome.rename_focus_requested = true;
                                }
                                if ShredderPillButton::new("Isolate")
                                    .icon(icons::FUNNEL)
                                    .accent(ShredderAccent::Blue)
                                    .height(26.0)
                                    .show(ui)
                                    .clicked()
                                {
                                    cad_actions.push(CadObjectAction::Isolate(target_e));
                                }
                                if ShredderPillButton::new("Delete")
                                    .icon(icons::TRASH)
                                    .accent(ShredderAccent::Red)
                                    .height(26.0)
                                    .show(ui)
                                    .clicked()
                                {
                                    cad_actions.push(CadObjectAction::Delete(target_e));
                                }
                            });

                            shredder_divider(ui);

                            let mut host = PropertyPickerHost {
                                color_picker: &mut chrome.color_picker,
                                color_picker_target: &mut chrome.color_picker_target,
                                color_picker_prev_override: &mut chrome.color_picker_prev_override,
                                mat_expanded: &mut chrome.inspector_mat_expanded,
                                mat_search: &mut chrome.inspector_mat_search,
                            };
                            render_object_property_sections(
                                ui,
                                "insp",
                                target_e,
                                &mut obj,
                                display,
                                global_material,
                                mat_previews,
                                &mut host,
                            );

                            if let Some(ref mut wb) = surface_wb {
                                shredder_divider(ui);
                                render_observe_curvature_comb_section(
                                    ui,
                                    &pal,
                                    wb,
                                    surf_curv_stats,
                                );
                            }
                        });
                } else {
                    // Empty Selection: Scene Overview & Quick Creation
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new("Inspector")
                                .font(text_font(14.5))
                                .strong()
                                .color(pal.text_primary),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let (col_rect, col_resp) =
                                ui.allocate_exact_size(vec2(22.0, 22.0), Sense::click());
                            if col_resp.hovered() {
                                ctx.set_cursor_icon(CursorIcon::PointingHand);
                                ui.painter().rect_filled(
                                    col_rect,
                                    CornerRadius::from(6.0),
                                    pal.surface_hover,
                                );
                            }
                            let col_tint = if col_resp.hovered() {
                                pal.accent_primary
                            } else {
                                pal.text_muted
                            };
                            let col_g = ui.painter().layout_no_wrap(
                                icons::CARET_RIGHT.to_owned(),
                                icon_font(13.0),
                                col_tint,
                            );
                            ui.painter().galley(
                                col_rect.center() - col_g.size() * 0.5,
                                col_g,
                                col_tint,
                            );
                            if col_resp.on_hover_text("Collapse Inspector").clicked() {
                                chrome.right_panel_open = false;
                            }
                        });
                    });

                    shredder_divider(ui);

                    let overview_scroll_h = (inner.bottom() - ui.cursor().top()).max(60.0);
                    egui::ScrollArea::vertical()
                        .id_salt("observe_overview_scroll")
                        .max_height(overview_scroll_h)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            let content_w = (ui.available_width() - 6.0).max(140.0);
                            ui.set_max_width(content_w);
                            ui.spacing_mut().item_spacing.y = 7.0;

                            ui.label(
                                egui::RichText::new("SCENE OVERVIEW")
                                    .font(text_font(11.0))
                                    .strong()
                                    .color(pal.text_muted),
                            );
                            for (label, count) in [
                                ("Total Objects", total_count),
                                ("Solids & Surfaces", solid_count),
                                ("Parametric Sketches", sketch_count),
                                ("Datum Planes", plane_count),
                            ] {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        egui::RichText::new(label)
                                            .font(text_font(12.5))
                                            .color(pal.text_primary),
                                    );
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.label(
                                                egui::RichText::new(format!("{count}"))
                                                    .font(text_font(12.5))
                                                    .color(pal.text_muted),
                                            );
                                        },
                                    );
                                });
                            }

                            if let Some(ref mut wb) = surface_wb {
                                shredder_divider(ui);
                                render_observe_curvature_comb_section(ui, &pal, wb, None);
                            }

                            shredder_divider(ui);

                            ui.label(
                                egui::RichText::new("GLOBAL LOOKDEV")
                                    .font(text_font(11.0))
                                    .strong()
                                    .color(pal.text_muted),
                            );
                            ui.horizontal(|ui| {
                                let (sp_rect, _) =
                                    ui.allocate_exact_size(vec2(20.0, 20.0), Sense::hover());
                                paint_material_sphere_preview(
                                    ui,
                                    sp_rect.center(),
                                    9.0,
                                    global_material,
                                    mat_previews,
                                );
                                ui.label(
                                    egui::RichText::new(global_material.name())
                                        .font(text_font(12.5))
                                        .color(pal.text_primary),
                                );
                            });
                            if let Some(h) = hdri_state {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        egui::RichText::new("HDRI")
                                            .font(text_font(12.0))
                                            .color(pal.text_muted),
                                    );
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.label(
                                                egui::RichText::new(h.active_display_name())
                                                    .font(text_font(12.0))
                                                    .color(pal.text_primary),
                                            );
                                        },
                                    );
                                });
                            }

                            shredder_divider(ui);

                            ui.label(
                                egui::RichText::new("QUICK ACTIONS")
                                    .font(text_font(11.0))
                                    .strong()
                                    .color(pal.text_muted),
                            );
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                                if ShredderPillButton::new("New Sketch")
                                    .icon(icons::BEZIER_CURVE)
                                    .accent(ShredderAccent::Green)
                                    .height(28.0)
                                    .show(ui)
                                    .clicked()
                                {
                                    chrome.workspace_mode = WORKSPACE_MODE_SKETCH;
                                    if let Some(ref mut t) = tool_opt {
                                        t.workspace_mode = WORKSPACE_MODE_SKETCH;
                                        t.force_new_sketch = true;
                                        t.requested_sketch_subtool =
                                            Some(crate::cad_tools::SketchSubtool::Draw);
                                        t.switch_mode_requested =
                                            Some(crate::cad_tools::BottomToolMode::Sketch);
                                    }
                                }
                                if ShredderPillButton::new("Datum Plane")
                                    .icon(icons::PARALLELOGRAM)
                                    .accent(ShredderAccent::Blue)
                                    .height(28.0)
                                    .show(ui)
                                    .clicked()
                                {
                                    chrome.workspace_mode = WORKSPACE_MODE_SKETCH;
                                    if let Some(ref mut t) = tool_opt {
                                        t.workspace_mode = WORKSPACE_MODE_SKETCH;
                                        t.switch_mode_requested =
                                            Some(crate::cad_tools::BottomToolMode::Plane);
                                    }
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
                                if ShredderPillButton::new("Frame Scene")
                                    .icon(icons::FRAME_CORNERS)
                                    .accent(ShredderAccent::Blue)
                                    .height(28.0)
                                    .show(ui)
                                    .clicked()
                                {
                                    cam_state.frame_cube();
                                }
                            });

                            ui.add_space(6.0);
                            ui.label(
                                egui::RichText::new(
                                    "Select an object in the viewport or Scene Objects list to inspect material, display, curvature, edge, and vertex overrides.",
                                )
                                .font(text_font(11.5))
                                .color(pal.text_muted),
                            );
                        });
                }
            });
        });
}

fn render_observe_curvature_comb_section(
    ui: &mut egui::Ui,
    pal: &crate::ui::ShredderPalette,
    wb: &mut SurfaceWorkbenchState,
    selected_surface_stats: Option<(f32, f32, f32, f32)>,
) {
    ui.label(
        egui::RichText::new("SURFACE ANALYSIS · COMB PLOT")
            .font(text_font(10.5))
            .strong()
            .color(pal.text_muted),
    );
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new("Curvature Comb")
                .font(text_font(12.0))
                .color(pal.text_primary),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ShredderSwitch::new(&mut wb.comb.enabled)
                .size(22.0)
                .show(ui);
        });
    });

    if wb.comb.enabled {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(5.0, 5.0);
            if ShredderPillButton::new("Selected Only")
                .accent(ShredderAccent::Blue)
                .height(22.0)
                .selected(wb.comb.selected_only)
                .show(ui)
                .clicked()
            {
                wb.comb.selected_only = !wb.comb.selected_only;
            }
            if ShredderPillButton::new("U Iso")
                .accent(ShredderAccent::Blue)
                .height(22.0)
                .selected(wb.comb.show_u)
                .show(ui)
                .clicked()
            {
                wb.comb.show_u = !wb.comb.show_u;
            }
            if ShredderPillButton::new("V Iso")
                .accent(ShredderAccent::Magenta)
                .height(22.0)
                .selected(wb.comb.show_v)
                .show(ui)
                .clicked()
            {
                wb.comb.show_v = !wb.comb.show_v;
            }
            if ShredderPillButton::new("Bounds")
                .accent(ShredderAccent::Green)
                .height(22.0)
                .selected(wb.comb.show_boundaries)
                .show(ui)
                .clicked()
            {
                wb.comb.show_boundaries = !wb.comb.show_boundaries;
            }
        });

        ShredderNumberField::new(&mut wb.comb.scale)
            .prefix("Scale")
            .unit("x")
            .range(0.02, 3.0)
            .speed(0.01)
            .decimals(2)
            .height(26.0)
            .show(ui);

        let mut dens_f = wb.comb.density as f32;
        if ShredderNumberField::new(&mut dens_f)
            .prefix("Density")
            .unit("")
            .range(1.0, 16.0)
            .speed(0.2)
            .decimals(0)
            .height(26.0)
            .show(ui)
            .changed()
        {
            wb.comb.density = dens_f.round().clamp(1.0, 16.0) as usize;
        }

        let mut samp_f = wb.comb.samples as f32;
        if ShredderNumberField::new(&mut samp_f)
            .prefix("Samples")
            .unit("")
            .range(12.0, 72.0)
            .speed(0.5)
            .decimals(0)
            .height(26.0)
            .show(ui)
            .changed()
        {
            wb.comb.samples = samp_f.round().clamp(12.0, 72.0) as usize;
        }
    }

    if let Some((min_k, max_k, min_h, max_h)) = selected_surface_stats {
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("Gaussian K")
                    .font(text_font(10.5))
                    .color(pal.text_muted),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    egui::RichText::new(format!("{min_k:+.3} .. {max_k:+.3}"))
                        .font(text_font(10.5))
                        .color(pal.text_primary),
                );
            });
        });
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("Mean H")
                    .font(text_font(10.5))
                    .color(pal.text_muted),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    egui::RichText::new(format!("{min_h:+.3} .. {max_h:+.3}"))
                        .font(text_font(10.5))
                        .color(pal.text_primary),
                );
            });
        });
    }
}

fn ctx_menu_action_row(
    ui: &mut egui::Ui,
    pal: &crate::ui::ShredderPalette,
    id_salt: impl std::hash::Hash + std::fmt::Debug,
    icon: &str,
    label: &str,
    accent: ShredderAccent,
) -> egui::Response {
    let row_h = 30.0_f32;
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, row_h), Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let t = ui.ctx().animate_bool_with_time(
        Id::new(("ctx_act_row", id_salt)),
        resp.hovered(),
        0.10,
    );
    let hover_bg = accent.color_in(pal);
    let bg = lerp_color(Color32::TRANSPARENT, hover_bg, t);
    ui.painter()
        .rect_filled(rect, CornerRadius::from(metrics::ITEM_RADIUS), bg);

    let idle_fg = match accent {
        ShredderAccent::Red => pal.accent_red,
        ShredderAccent::Green => pal.accent_green,
        _ => pal.text_primary,
    };
    let fg = lerp_color(idle_fg, accent.foreground_in(pal), t);
    let ic_g = ui
        .painter()
        .layout_no_wrap(icon.to_owned(), icon_font(14.5), fg);
    ui.painter().galley(
        pos2(rect.left() + 10.0, rect.center().y - ic_g.size().y * 0.5),
        ic_g,
        fg,
    );
    let tx_g = ui
        .painter()
        .layout_no_wrap(label.to_owned(), text_font(12.5), fg);
    ui.painter().galley(
        pos2(rect.left() + 34.0, rect.center().y - tx_g.size().y * 0.5),
        tx_g,
        fg,
    );
    resp
}

#[allow(clippy::too_many_arguments)]
fn render_object_context_menu(
    ctx: &egui::Context,
    chrome: &mut WindowChromeState,
    cad_objects: &mut Query<(
        Entity,
        &mut CadSceneObject,
        Option<&SketchData>,
        Option<&DatumPlaneData>,
        Option<&mut CadSurfaceData>,
    )>,
    cad_actions: &mut CadObjectActionQueue,
    mut tool_opt: Option<&mut ActiveToolState>,
    mut surface_wb: Option<&mut SurfaceWorkbenchState>,
    mut setup_wb: Option<&mut SetupWorkbenchState>,
) -> Option<Rect> {
    let target_entity = chrome.context_menu_entity?;
    let ctx_planes: Vec<(String, DatumPlaneData)> = cad_objects
        .iter()
        .filter_map(|(_, o, _, pl, _)| {
            pl.map(|p| {
                let mut d = p.clone();
                if d.uid == 0 {
                    d.uid = o.created_order.max(1);
                }
                (o.name.clone(), d)
            })
        })
        .collect();
    let Ok((_, mut obj, sk_opt, _, sd_opt)) = cad_objects.get_mut(target_entity) else {
        chrome.context_menu_entity = None;
        return None;
    };
    let is_dependent_sketch_mirror = sk_opt
        .and_then(|s| s.mirror_source.as_ref())
        .is_some_and(|m| m.dependent);
    let is_parametric_surface = sd_opt.as_ref().is_some_and(|s| s.recipe.is_parametric());
    let is_dependent_surface_mirror = sd_opt
        .as_ref()
        .is_some_and(|s| matches!(s.recipe, SurfaceRecipe::Mirrored { .. }));

    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        if chrome.context_menu_mirror_expanded {
            chrome.context_menu_mirror_expanded = false;
        } else {
            chrome.context_menu_entity = None;
            return None;
        }
    }

    let pal = active_palette(ctx);
    let vp = ctx.viewport_rect();
    let menu_w = 264.0_f32;
    let max_h = (vp.height() - 48.0).clamp(240.0, 520.0);
    let est_h = if chrome.context_menu_mirror_expanded {
        440.0_f32.min(max_h)
    } else {
        360.0_f32.min(max_h)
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
        .inner_margin(egui::Margin::same(10))
        .stroke(Stroke::NONE);

    let mut close_menu = false;
    let menu_resp = egui::Area::new(egui::Id::new("cad_object_context_menu"))
        .order(egui::Order::Foreground)
        .fixed_pos(pos)
        .show(ctx, |ui| {
            frame.show(ui, |ui| {
                let inner_w = menu_w - 20.0;
                ui.set_min_width(inner_w);
                ui.set_max_width(inner_w);
                ui.spacing_mut().item_spacing.y = 4.0;

                // 1. Header: Object identity
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(obj.kind.icon())
                            .font(icon_font(15.5))
                            .color(pal.accent_primary),
                    );
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(obj.name.clone())
                                    .font(text_font(13.0))
                                    .strong()
                                    .color(pal.text_primary),
                            )
                            .truncate(),
                        );
                        ui.label(
                            egui::RichText::new(format!(
                                "{} · {}",
                                obj.kind.label(),
                                obj.created_label()
                            ))
                            .font(text_font(10.0))
                            .color(pal.text_muted),
                        );
                    });
                });

                // Inline Visible / Selectable toggles
                ui.add_space(2.0);
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new("Visible")
                            .font(text_font(11.5))
                            .color(pal.text_muted),
                    );
                    ShredderSwitch::new(&mut obj.visible).size(20.0).show(ui);
                    ui.add_space(10.0);
                    ui.label(
                        egui::RichText::new("Selectable")
                            .font(text_font(11.5))
                            .color(pal.text_muted),
                    );
                    ShredderSwitch::new(&mut obj.selectable)
                        .size(20.0)
                        .show(ui);
                });

                ui.add_space(2.0);
                shredder_divider(ui);
                ui.add_space(2.0);

                // 2. Primary CAD Actions
                if matches!(obj.kind, CadObjectKind::Sketch | CadObjectKind::Plane) {
                    let edit_lbl = if obj.kind == CadObjectKind::Sketch {
                        "Edit Sketch"
                    } else {
                        "Edit Datum Plane"
                    };
                    let edit_ic = if obj.kind == CadObjectKind::Sketch {
                        icons::BEZIER_CURVE
                    } else {
                        icons::PARALLELOGRAM
                    };
                    if ctx_menu_action_row(
                        ui,
                        &pal,
                        "edit",
                        edit_ic,
                        edit_lbl,
                        ShredderAccent::Green,
                    )
                    .clicked()
                    {
                        chrome.right_panel_open = true;
                        chrome.workspace_mode = WORKSPACE_MODE_SKETCH;
                        if let Some(ref mut t) = tool_opt {
                            t.workspace_mode = WORKSPACE_MODE_SKETCH;
                            t.edit_entity_requested = Some(target_entity);
                        }
                        close_menu = true;
                    }
                }

                if ctx_menu_action_row(
                    ui,
                    &pal,
                    "frame",
                    icons::MAGNIFYING_GLASS_PLUS,
                    "Frame Object",
                    ShredderAccent::Blue,
                )
                .clicked()
                {
                    cad_actions.push(CadObjectAction::Frame(target_entity));
                    close_menu = true;
                }

                if ctx_menu_action_row(
                    ui,
                    &pal,
                    "duplicate",
                    icons::COPY,
                    "Duplicate",
                    ShredderAccent::Blue,
                )
                .clicked()
                {
                    cad_actions.push(CadObjectAction::Duplicate(target_entity));
                    close_menu = true;
                }

                if ctx_menu_action_row(
                    ui,
                    &pal,
                    "rename",
                    icons::PENCIL_SIMPLE,
                    "Rename",
                    ShredderAccent::Blue,
                )
                .clicked()
                {
                    chrome.left_panel_open = true;
                    chrome.renaming_entity = Some(target_entity);
                    chrome.rename_buf = obj.name.clone();
                    chrome.rename_focus_requested = true;
                    close_menu = true;
                }

                if obj.kind == CadObjectKind::Surface {
                    if ctx_menu_action_row(
                        ui,
                        &pal,
                        "edit_surface",
                        icons::WAVES,
                        "Edit in Surface Mode",
                        ShredderAccent::Green,
                    )
                    .clicked()
                    {
                        cad_actions.push(CadObjectAction::SelectOnly(Some(target_entity)));
                        if let Some(ref mut wb) = surface_wb {
                            wb.push_action(SurfaceAction::OpenSurfaceEditor(target_entity));
                        }
                        chrome.right_panel_open = true;
                        chrome.workspace_mode = WORKSPACE_MODE_SURFACE;
                        if let Some(ref mut t) = tool_opt {
                            t.workspace_mode = WORKSPACE_MODE_SURFACE;
                        }
                        close_menu = true;
                    }
                    if !is_parametric_surface
                        && ctx_menu_action_row(
                            ui,
                            &pal,
                            "edit_freedom_cvs",
                            icons::POLYGON,
                            "Edit CVs (Freedom NURBS)",
                            ShredderAccent::Magenta,
                        )
                        .clicked()
                    {
                        cad_actions.push(CadObjectAction::SelectOnly(Some(target_entity)));
                        if let Some(ref mut wb) = surface_wb {
                            wb.push_action(SurfaceAction::EnterFreedomEdit(target_entity));
                        }
                        chrome.right_panel_open = true;
                        chrome.workspace_mode = WORKSPACE_MODE_SURFACE;
                        if let Some(ref mut t) = tool_opt {
                            t.workspace_mode = WORKSPACE_MODE_SURFACE;
                        }
                        close_menu = true;
                    }
                    if is_parametric_surface
                        && ctx_menu_action_row(
                            ui,
                            &pal,
                            "make_surface_editable",
                            icons::BEZIER_CURVE,
                            "Make Editable (Freedom NURBS)",
                            ShredderAccent::Green,
                        )
                        .clicked()
                    {
                        if let Some(ref mut wb) = surface_wb {
                            wb.push_action(SurfaceAction::MakeSurfaceEditable {
                                entity: target_entity,
                                lock_boundary: true,
                            });
                        }
                        chrome.workspace_mode = WORKSPACE_MODE_SURFACE;
                        if let Some(ref mut t) = tool_opt {
                            t.workspace_mode = WORKSPACE_MODE_SURFACE;
                        }
                        close_menu = true;
                    }
                    if is_dependent_surface_mirror
                        && ctx_menu_action_row(
                            ui,
                            &pal,
                            "make_surface_mirror_editable",
                            icons::LINK_BREAK,
                            "Make Editable (Unlink Mirror)",
                            ShredderAccent::Blue,
                        )
                        .clicked()
                    {
                        if let Some(ref mut wb) = surface_wb {
                            wb.push_action(SurfaceAction::MakeMirrorEditable {
                                entity: target_entity,
                            });
                        }
                        close_menu = true;
                    }
                }

                if obj.kind.is_setup_only() {
                    if ctx_menu_action_row(
                        ui,
                        &pal,
                        "edit_setup_object",
                        icons::PENCIL_SIMPLE,
                        "Edit in Setup Mode",
                        ShredderAccent::Green,
                    )
                    .clicked()
                    {
                        cad_actions.push(CadObjectAction::SelectOnly(Some(target_entity)));
                        if let Some(ref mut swb) = setup_wb {
                            swb.push_action(SetupAction::SelectForEdit(target_entity));
                        }
                        chrome.right_panel_open = true;
                        chrome.workspace_mode = WORKSPACE_MODE_SETUP;
                        if let Some(ref mut t) = tool_opt {
                            t.workspace_mode = WORKSPACE_MODE_SETUP;
                        }
                        close_menu = true;
                    }
                }

                if obj.kind == CadObjectKind::Sketch && is_dependent_sketch_mirror {
                    if ctx_menu_action_row(
                        ui,
                        &pal,
                        "make_sketch_mirror_editable",
                        icons::LINK_BREAK,
                        "Make Editable",
                        ShredderAccent::Green,
                    )
                    .clicked()
                    {
                        if let Some(ref mut wb) = surface_wb {
                            wb.push_action(SurfaceAction::MakeMirrorEditable {
                                entity: target_entity,
                            });
                        }
                        close_menu = true;
                    }
                }

                if matches!(obj.kind, CadObjectKind::Sketch | CadObjectKind::Surface) {
                    let is_surf = obj.kind == CadObjectKind::Surface;
                    let mirror_lbl = if chrome.context_menu_mirror_expanded {
                        "Array & Mirror  ▲"
                    } else {
                        "Array & Mirror..."
                    };
                    if ctx_menu_action_row(
                        ui,
                        &pal,
                        "mirror",
                        icons::SQUARES_FOUR,
                        mirror_lbl,
                        ShredderAccent::Blue,
                    )
                    .clicked()
                    {
                        chrome.context_menu_mirror_expanded = !chrome.context_menu_mirror_expanded;
                    }
                    if chrome.context_menu_mirror_expanded {
                        egui::Frame::NONE
                            .fill(pal.card_bottom)
                            .corner_radius(CornerRadius::from(10.0))
                            .inner_margin(egui::Margin::same(8))
                            .show(ui, |ui| {
                                let panel_w = (inner_w - 16.0).max(176.0);
                                ui.set_min_width(panel_w);
                                ui.spacing_mut().item_spacing.y = 6.0;

                                ShredderSegmentedControl::new(
                                    &mut chrome.context_menu_array_tab,
                                    &["Mirror", "Linear", "Polar"],
                                )
                                .width(panel_w)
                                .height(26.0)
                                .show(ui);

                                match chrome.context_menu_array_tab {
                                    0 => {
                                        let mut plane_specs: Vec<(String, crate::cad_sketch::MirrorPlaneSpec)> = vec![
                                            ("XY".to_owned(), crate::cad_sketch::MirrorPlaneSpec::XY),
                                            ("YZ".to_owned(), crate::cad_sketch::MirrorPlaneSpec::YZ),
                                            ("XZ".to_owned(), crate::cad_sketch::MirrorPlaneSpec::XZ),
                                        ];
                                        for (pname, pdata) in &ctx_planes {
                                            let (o, _, _, n) = pdata.world_axes();
                                            plane_specs.push((
                                                pname.clone(),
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
                                            if !is_surf {
                                                ShredderCheckbox::new(
                                                    &mut chrome.context_menu_mirror_dependent,
                                                    "Parametric",
                                                )
                                                .box_size(16.0)
                                                .show(ui);
                                            } else {
                                                ui.label(
                                                    egui::RichText::new("Parametric Mirror")
                                                        .font(text_font(11.0))
                                                        .color(pal.text_muted),
                                                );
                                            }
                                            if ShredderPillButton::new("Create")
                                                .icon(icons::CHECK)
                                                .accent(ShredderAccent::Green)
                                                .height(24.0)
                                                .show(ui)
                                                .clicked()
                                            {
                                                let (_, spec) = plane_specs
                                                    [chrome.context_menu_mirror_plane_idx]
                                                    .clone();
                                                if is_surf {
                                                    if let Some(ref mut wb) = surface_wb {
                                                        wb.push_action(SurfaceAction::CreateMirrorSurface {
                                                            source: target_entity,
                                                            plane: spec,
                                                        });
                                                    }
                                                } else {
                                                    cad_actions.push(CadObjectAction::CreateMirrorSketch {
                                                        source: Some(target_entity),
                                                        plane: spec,
                                                        dependent: chrome.context_menu_mirror_dependent,
                                                    });
                                                }
                                                chrome.context_menu_mirror_expanded = false;
                                                close_menu = true;
                                            }
                                        });
                                    }
                                    1 => {
                                        let third_w = ((panel_w - 8.0) / 3.0).floor().max(48.0);
                                        let mut lin_cnt = chrome.context_menu_linear_count as f32;
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 6.0;
                                            ui.label(
                                                egui::RichText::new("Count")
                                                    .font(text_font(10.5))
                                                    .color(pal.text_muted),
                                            );
                                            if ShredderNumberField::new(&mut lin_cnt)
                                                .unit("")
                                                .range(2.0, 64.0)
                                                .speed(0.12)
                                                .decimals(0)
                                                .width(64.0)
                                                .height(24.0)
                                                .show(ui)
                                                .changed()
                                            {
                                                chrome.context_menu_linear_count =
                                                    (lin_cnt.round() as i32).clamp(2, 64);
                                            }
                                        });
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 4.0;
                                            ShredderNumberField::new(&mut chrome.context_menu_linear_step[0])
                                                .prefix("X ")
                                                .unit("m")
                                                .speed(0.05)
                                                .decimals(2)
                                                .width(third_w)
                                                .height(24.0)
                                                .show(ui);
                                            ShredderNumberField::new(&mut chrome.context_menu_linear_step[1])
                                                .prefix("Y ")
                                                .unit("m")
                                                .speed(0.05)
                                                .decimals(2)
                                                .width(third_w)
                                                .height(24.0)
                                                .show(ui);
                                            ShredderNumberField::new(&mut chrome.context_menu_linear_step[2])
                                                .prefix("Z ")
                                                .unit("m")
                                                .speed(0.05)
                                                .decimals(2)
                                                .width(third_w)
                                                .height(24.0)
                                                .show(ui);
                                        });
                                        if ShredderPillButton::new("Create Linear Array")
                                            .icon(icons::SQUARES_FOUR)
                                            .accent(ShredderAccent::Green)
                                            .height(26.0)
                                            .show(ui)
                                            .clicked()
                                        {
                                            let cnt = chrome.context_menu_linear_count.clamp(2, 64) as usize;
                                            let step = Vec3::from_array(chrome.context_menu_linear_step);
                                            if is_surf {
                                                if let Some(ref mut wb) = surface_wb {
                                                    wb.push_action(SurfaceAction::CreateLinearArraySurface {
                                                        source: target_entity,
                                                        count: cnt,
                                                        step,
                                                    });
                                                }
                                            } else {
                                                cad_actions.push(CadObjectAction::CreateLinearArray {
                                                    source: Some(target_entity),
                                                    count: cnt,
                                                    step,
                                                });
                                            }
                                            chrome.context_menu_mirror_expanded = false;
                                            close_menu = true;
                                        }
                                    }
                                    _ => {
                                        let half_w = ((panel_w - 6.0) * 0.5).floor().max(70.0);
                                        let third_w = ((panel_w - 8.0) / 3.0).floor().max(48.0);
                                        let mut pol_cnt = chrome.context_menu_polar_count as f32;
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 6.0;
                                            if ShredderNumberField::new(&mut pol_cnt)
                                                .prefix("N ")
                                                .unit("")
                                                .range(2.0, 64.0)
                                                .speed(0.12)
                                                .decimals(0)
                                                .width(half_w)
                                                .height(24.0)
                                                .show(ui)
                                                .changed()
                                            {
                                                chrome.context_menu_polar_count =
                                                    (pol_cnt.round() as i32).clamp(2, 64);
                                            }
                                            ShredderNumberField::new(&mut chrome.context_menu_polar_angle_deg)
                                                .unit("°")
                                                .range(-360.0, 360.0)
                                                .speed(1.0)
                                                .decimals(1)
                                                .width(half_w)
                                                .height(24.0)
                                                .show(ui);
                                        });
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 4.0;
                                            ui.label(
                                                egui::RichText::new("Axis")
                                                    .font(text_font(10.5))
                                                    .color(pal.text_muted),
                                            );
                                            for (ax_idx, ax_lbl) in ["X", "Y", "Z"].iter().enumerate() {
                                                if ShredderPillButton::new(ax_lbl)
                                                    .accent(ShredderAccent::Blue)
                                                    .selected(chrome.context_menu_polar_axis_idx == ax_idx)
                                                    .height(22.0)
                                                    .show(ui)
                                                    .clicked()
                                                {
                                                    chrome.context_menu_polar_axis_idx = ax_idx;
                                                }
                                            }
                                        });
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 4.0;
                                            ShredderNumberField::new(&mut chrome.context_menu_polar_center[0])
                                                .prefix("Cx ")
                                                .speed(0.05)
                                                .decimals(2)
                                                .width(third_w)
                                                .height(24.0)
                                                .show(ui);
                                            ShredderNumberField::new(&mut chrome.context_menu_polar_center[1])
                                                .prefix("Cy ")
                                                .speed(0.05)
                                                .decimals(2)
                                                .width(third_w)
                                                .height(24.0)
                                                .show(ui);
                                            ShredderNumberField::new(&mut chrome.context_menu_polar_center[2])
                                                .prefix("Cz ")
                                                .speed(0.05)
                                                .decimals(2)
                                                .width(third_w)
                                                .height(24.0)
                                                .show(ui);
                                        });
                                        if ShredderPillButton::new("Create Polar Array")
                                            .icon(icons::SPIRAL)
                                            .accent(ShredderAccent::Green)
                                            .height(26.0)
                                            .show(ui)
                                            .clicked()
                                        {
                                            let cnt = chrome.context_menu_polar_count.clamp(2, 64) as usize;
                                            let axis = match chrome.context_menu_polar_axis_idx {
                                                0 => Vec3::X,
                                                1 => Vec3::Y,
                                                _ => Vec3::Z,
                                            };
                                            let center = Vec3::from_array(chrome.context_menu_polar_center);
                                            if is_surf {
                                                if let Some(ref mut wb) = surface_wb {
                                                    wb.push_action(SurfaceAction::CreatePolarArraySurface {
                                                        source: target_entity,
                                                        count: cnt,
                                                        total_angle_deg: chrome.context_menu_polar_angle_deg,
                                                        axis,
                                                        center,
                                                    });
                                                }
                                            } else {
                                                cad_actions.push(CadObjectAction::CreatePolarArray {
                                                    source: Some(target_entity),
                                                    count: cnt,
                                                    total_angle_deg: chrome.context_menu_polar_angle_deg,
                                                    axis,
                                                    center,
                                                });
                                            }
                                            chrome.context_menu_mirror_expanded = false;
                                            close_menu = true;
                                        }
                                    }
                                }
                            });
                    }
                }

                ui.add_space(2.0);
                shredder_divider(ui);
                ui.add_space(2.0);

                // 3. Visibility
                if ctx_menu_action_row(
                    ui,
                    &pal,
                    "isolate",
                    icons::FUNNEL,
                    "Isolate Object",
                    ShredderAccent::Blue,
                )
                .clicked()
                {
                    cad_actions.push(CadObjectAction::Isolate(target_entity));
                    close_menu = true;
                }
                if ctx_menu_action_row(
                    ui,
                    &pal,
                    "show_all",
                    icons::EYE,
                    "Show All Objects",
                    ShredderAccent::Blue,
                )
                .clicked()
                {
                    cad_actions.push(CadObjectAction::ShowAll);
                    close_menu = true;
                }

                ui.add_space(2.0);
                shredder_divider(ui);
                ui.add_space(2.0);

                // 4. Inspector & Appearance
                if ctx_menu_action_row(
                    ui,
                    &pal,
                    "inspect",
                    icons::PALETTE,
                    "Inspect Properties",
                    ShredderAccent::Blue,
                )
                .clicked()
                {
                    cad_actions.push(CadObjectAction::SelectOnly(Some(target_entity)));
                    chrome.zen_mode = false;
                    chrome.right_panel_open = true;
                    chrome.workspace_mode = WORKSPACE_MODE_OBSERVE;
                    if let Some(ref mut t) = tool_opt {
                        t.workspace_mode = WORKSPACE_MODE_OBSERVE;
                    }
                    close_menu = true;
                }
                if obj.has_any_override()
                    && ctx_menu_action_row(
                        ui,
                        &pal,
                        "reset_ov",
                        icons::ARROW_COUNTER_CLOCKWISE,
                        "Reset Overrides",
                        ShredderAccent::Blue,
                    )
                    .clicked()
                {
                    obj.reset_overrides();
                    close_menu = true;
                }

                ui.add_space(2.0);
                shredder_divider(ui);
                ui.add_space(2.0);

                // 5. Danger
                if ctx_menu_action_row(
                    ui,
                    &pal,
                    "delete",
                    icons::TRASH,
                    "Delete Object",
                    ShredderAccent::Red,
                )
                .clicked()
                {
                    cad_actions.push(CadObjectAction::Delete(target_entity));
                    close_menu = true;
                }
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
                    let empty_param_map: HashMap<Entity, bool> = HashMap::new();
                    let res = render_scene_objects_directory_items(
                        ui.ctx(),
                        left_rect,
                        &mut chrome,
                        CadMaterialKind::Default,
                        &mut slices,
                        &mut actions,
                        None,
                        None,
                        None,
                        &empty_param_map,
                    );
                    let (area_rect, list_rect) = res.expect("directory rendered");
                    assert!(
                        list_rect.left() >= left_rect.left() + 18.0
                            && list_rect.right() <= left_rect.right() - 18.0
                            && list_rect.top() >= left_rect.top() + 36.0
                            && list_rect.bottom() <= left_rect.bottom() - 18.0,
                        "list_rect {list_rect:?} lacked margins inside left_rect {left_rect:?}"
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

    #[test]
    fn unsaved_changes_dialog_triggers_for_open_and_close() {
        let ctx = egui::Context::default();
        setup_shredder_ui(&ctx);
        for purpose in [
            UnsavedConfirmPurpose::OpenProjectDialog,
            UnsavedConfirmPurpose::CloseApp,
            UnsavedConfirmPurpose::NewScene,
        ] {
            let mut chrome = WindowChromeState::default();
            chrome.project_dirty = true;
            open_unsaved_confirm(&mut chrome, purpose.clone());
            assert!(chrome.close_confirm_open);
            assert_eq!(chrome.unsaved_purpose.as_ref(), Some(&purpose));

            let mut pending: Option<ProjectFileAction> = None;
            let mut exit_confirmed = false;
            let mut out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 800.0))),
                    ..Default::default()
                },
                |ui| {
                    render_close_without_saving_dialog(
                        ui.ctx(),
                        &mut chrome,
                        &mut pending,
                        None,
                        &mut exit_confirmed,
                    );
                },
            );
            assert!(!exit_confirmed);
            assert!(!out.shapes.is_empty());
            out.textures_delta.clear();
        }
    }
}
