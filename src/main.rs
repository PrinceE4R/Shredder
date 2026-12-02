use bevy::{prelude::*, window::WindowResolution};
use bevy_egui::{EguiContexts, EguiPlugin, EguiPrimaryContextPass};

use shredder::app_ui::{ShredderAppUiPlugin, viewport_ui_system};
use shredder::backdrop_blur::BackdropBlurPlugin;
use shredder::ui::setup_shredder_ui;
use shredder::viewport::ShredderViewportPlugin;

fn main() {
    App::new()
        .add_plugins(DefaultPlugins.set(WindowPlugin {
            primary_window: Some(Window {
                title: "SHREDDER".to_owned(),
                decorations: false,
                resolution: WindowResolution::new(1440, 900),
                ..default()
            }),
            ..default()
        }))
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
