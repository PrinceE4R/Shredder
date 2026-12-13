#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(not(target_arch = "wasm32"))]
use std::{path::PathBuf, time::Duration};

#[cfg(target_arch = "wasm32")]
use bevy::asset::AssetMetaCheck;
use bevy::{
    prelude::*,
    window::{PresentMode, WindowResolution},
};
#[cfg(not(target_arch = "wasm32"))]
use bevy::winit::{UpdateMode, WinitSettings};
use bevy_egui::{EguiContexts, EguiPlugin, EguiPrimaryContextPass};

use shredder::app_ui::{ShredderAppUiPlugin, viewport_ui_system};
use shredder::backdrop_blur::BackdropBlurPlugin;
use shredder::ui::{ShredderPalette, apply_theme_state, load_theme_settings, setup_shredder_ui};
use shredder::viewport::ShredderViewportPlugin;

fn main() {
    #[cfg(not(target_arch = "wasm32"))]
    let cli_open_path: Option<PathBuf> = std::env::args_os().skip(1).find_map(|arg| {
        let raw = arg.to_string_lossy();
        let trimmed = raw.trim().trim_matches('"');
        if trimmed.is_empty() {
            return None;
        }
        let p = PathBuf::from(trimmed);
        let is_shred = p
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("shred"));
        if !is_shred {
            return None;
        }
        let resolved = std::fs::canonicalize(&p).unwrap_or(p);
        let cleaned = resolved
            .to_str()
            .and_then(|s| s.strip_prefix(r"\\?\"))
            .map(PathBuf::from)
            .unwrap_or(resolved);
        cleaned.is_file().then_some(cleaned)
    });

    #[cfg(not(target_arch = "wasm32"))]
    if let Ok(exe_path) = std::env::current_exe()
        && let Some(exe_dir) = exe_path.parent()
    {
        if exe_dir.join("assets").is_dir() {
            let _ = std::env::set_current_dir(exe_dir);
        } else if let Some(repo_root) = exe_dir.parent().and_then(|p| p.parent())
            && repo_root.join("assets").is_dir()
        {
            let _ = std::env::set_current_dir(repo_root);
        }
    }

    let saved_theme = load_theme_settings();
    let init_pal = ShredderPalette::for_theme_state(&saved_theme);
    let init_bg = Color::srgb(
        init_pal.canvas_bg.r() as f32 / 255.0,
        init_pal.canvas_bg.g() as f32 / 255.0,
        init_pal.canvas_bg.b() as f32 / 255.0,
    );

    let mut app = App::new();

    #[cfg(not(target_arch = "wasm32"))]
    {
        app.add_plugins(DefaultPlugins.set(WindowPlugin {
            primary_window: Some(Window {
                title: "SHREDDER".to_owned(),
                decorations: false,
                present_mode: PresentMode::AutoVsync,
                resolution: WindowResolution::new(1440, 900),
                ..default()
            }),
            close_when_requested: false,
            ..default()
        }))
        .insert_resource(WinitSettings {
            focused_mode: UpdateMode::reactive_low_power(Duration::from_secs(10)),
            unfocused_mode: UpdateMode::reactive_low_power(Duration::from_secs(60)),
        });
    }

    #[cfg(target_arch = "wasm32")]
    {
        app.add_plugins(
            DefaultPlugins
                .set(AssetPlugin {
                    meta_check: AssetMetaCheck::Never,
                    ..default()
                })
                .set(WindowPlugin {
                    primary_window: Some(Window {
                        title: "SHREDDER".to_owned(),
                        canvas: Some("#shredder-canvas".to_owned()),
                        fit_canvas_to_parent: true,
                        prevent_default_event_handling: true,
                        decorations: true,
                        present_mode: PresentMode::AutoVsync,
                        resolution: WindowResolution::new(1440, 900),
                        ..default()
                    }),
                    ..default()
                }),
        );
    }

    app.insert_resource(saved_theme)
        .add_plugins(EguiPlugin::default())
        .add_plugins(BackdropBlurPlugin)
        .add_plugins(ShredderViewportPlugin)
        .add_plugins(ShredderAppUiPlugin)
        .add_plugins(shredder::surface_tools::ShredderSurfacePlugin)
        .add_plugins(shredder::setup_tools::ShredderSetupPlugin)
        .insert_resource(ClearColor(init_bg))
        .add_systems(Startup, configure_egui_system)
        .add_systems(EguiPrimaryContextPass, viewport_ui_system);

    #[cfg(not(target_arch = "wasm32"))]
    {
        app.insert_resource(CliOpenProjectPath(cli_open_path))
            .add_systems(Startup, (set_window_icon, open_cli_project_system));
    }

    app.run();
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Resource)]
struct CliOpenProjectPath(Option<PathBuf>);

#[cfg(not(target_arch = "wasm32"))]
fn open_cli_project_system(
    mut cli_path: ResMut<CliOpenProjectPath>,
    dlg: Res<shredder::project_file::ProjectDialogChannel>,
    mut redraw: MessageWriter<bevy::window::RequestRedraw>,
) {
    if let Some(path) = cli_path.0.take() {
        dlg.queue_open_path(path);
        redraw.write(bevy::window::RequestRedraw);
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn set_window_icon(primary: Query<Entity, With<bevy::window::PrimaryWindow>>) {
    let Ok(entity) = primary.single() else {
        return;
    };
    let png_bytes = include_bytes!("../assets/logos/ShredderLogoGlitched.png");
    let Ok(img) = image::load_from_memory(png_bytes) else {
        return;
    };
    let rgba = img.into_rgba8();
    let (w, h) = rgba.dimensions();
    let Ok(icon) = winit::window::Icon::from_rgba(rgba.into_raw(), w, h) else {
        return;
    };
    bevy::winit::WINIT_WINDOWS.with_borrow(|winit_windows| {
        if let Some(window) = winit_windows.get_window(entity) {
            window.set_window_icon(Some(icon));
        }
    });
}

fn configure_egui_system(
    mut contexts: EguiContexts,
    saved_theme: Res<shredder::ui::ShredderThemeState>,
) -> Result {
    let ctx = contexts.ctx_mut()?;
    setup_shredder_ui(ctx);
    apply_theme_state(ctx, &saved_theme);
    Ok(())
}
