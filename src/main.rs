use std::time::Duration;

use bevy::{
    prelude::*,
    window::{PresentMode, WindowResolution},
    winit::{UpdateMode, WinitSettings},
};
use bevy_egui::{EguiContexts, EguiPlugin, EguiPrimaryContextPass};

use shredder::app_ui::{ShredderAppUiPlugin, viewport_ui_system};
use shredder::backdrop_blur::BackdropBlurPlugin;
use shredder::ui::{ShredderThemeState, setup_shredder_ui};
use shredder::viewport::ShredderViewportPlugin;

fn main() {
    App::new()
        .add_plugins(DefaultPlugins.set(WindowPlugin {
            primary_window: Some(Window {
                title: "SHREDDER".to_owned(),
                decorations: false,
                present_mode: PresentMode::AutoVsync,
                resolution: WindowResolution::new(1440, 900),
                ..default()
            }),
            ..default()
        }))
        .insert_resource(WinitSettings {
            focused_mode: UpdateMode::reactive_low_power(Duration::from_secs(10)),
            unfocused_mode: UpdateMode::reactive_low_power(Duration::from_secs(60)),
        })
        .init_resource::<ShredderThemeState>()
        .add_plugins(EguiPlugin::default())
        .add_plugins(BackdropBlurPlugin)
        .add_plugins(ShredderViewportPlugin)
        .add_plugins(ShredderAppUiPlugin)
        .insert_resource(ClearColor(Color::BLACK))
        .add_systems(Startup, configure_egui_system)
        .add_systems(EguiPrimaryContextPass, viewport_ui_system)
        .run();
}

fn configure_egui_system(mut contexts: EguiContexts) -> Result {
    let ctx = contexts.ctx_mut()?;
    setup_shredder_ui(ctx);
    Ok(())
}
