#[cfg(not(target_arch = "wasm32"))]
use std::time::Duration;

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
        .add_systems(EguiPrimaryContextPass, viewport_ui_system)
        .run();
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
