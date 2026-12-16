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
    let cli_open_path: Option<PathBuf> = resolve_cli_shred_path();

    #[cfg(windows)]
    register_windows_shred_open_with();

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
        #[allow(unused_mut)]
        let mut primary_window = Window {
            title: "SHREDDER".to_owned(),
            decorations: false,
            present_mode: PresentMode::AutoVsync,
            resolution: WindowResolution::new(1440, 900),
            ..default()
        };
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            primary_window.name = Some("io.github.shredder_software.Shredder".to_owned());
        }

        app.add_plugins(DefaultPlugins.set(WindowPlugin {
            primary_window: Some(primary_window),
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
        .add_systems(
            PreUpdate,
            suppress_egui_tab_focus_system
                .after(bevy_egui::EguiPreUpdateSet::ProcessInput)
                .before(bevy_egui::EguiPreUpdateSet::BeginPass),
        )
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

/// Removes all `Tab` key events from egui input before `BeginPass` so `Tab` never traverses UI
/// focus across buttons/sliders/fields anywhere in the application and instead stays reserved for
/// the context-sensitive Edit shortcut (pencil icon) in Sketch, Surface, and Setup modes.
fn suppress_egui_tab_focus_system(mut egui_inputs: Query<&mut bevy_egui::EguiInput>) {
    for mut input in egui_inputs.iter_mut() {
        input.events.retain(|ev| {
            !matches!(
                ev,
                bevy_egui::egui::Event::Key {
                    key: bevy_egui::egui::Key::Tab,
                    ..
                }
            )
        });
    }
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

/// Resolves a `.shred` file path passed via Windows "Open with", file-association double-click,
/// or command line — supporting paths with spaces (quoted or split across unquoted args),
/// `file:///` URIs, `--open=<path>` flags, non-ASCII Unicode names, and UNC network shares.
#[cfg(not(target_arch = "wasm32"))]
fn resolve_cli_shred_path() -> Option<PathBuf> {
    let raw_args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    if raw_args.is_empty() {
        return None;
    }

    let try_candidate = |raw: &std::ffi::OsStr| -> Option<PathBuf> {
        let s = raw.to_string_lossy();
        let trimmed = s.trim().trim_matches('"').trim();
        if trimmed.is_empty() {
            return None;
        }
        let cleaned_str = if let Some(rest) = trimmed.strip_prefix("--open=") {
            rest.trim().trim_matches('"')
        } else if let Some(rest) = trimmed.strip_prefix("file:///") {
            let mut decoded = percent_decode_path(rest);
            if cfg!(windows) {
                decoded = decoded.replace('/', "\\");
            }
            return finalize_shred_path(PathBuf::from(decoded));
        } else if let Some(rest) = trimmed.strip_prefix("file://") {
            let mut decoded = percent_decode_path(rest);
            if cfg!(windows) {
                decoded = format!(r"\\{}", decoded.replace('/', "\\"));
            }
            return finalize_shred_path(PathBuf::from(decoded));
        } else {
            trimmed
        };
        if cleaned_str == trimmed {
            if let Some(found) = finalize_shred_path(PathBuf::from(raw)) {
                return Some(found);
            }
        }
        finalize_shred_path(PathBuf::from(cleaned_str))
    };

    // 1. Direct single-argument match (standard Windows `"%1"` Open-With invocation)
    for arg in &raw_args {
        if let Some(p) = try_candidate(arg) {
            return Some(p);
        }
    }

    // 2. Fallback for shells or broken registrations that invoke `shredder.exe %1` without quotes
    //    on paths containing spaces (reconstructs contiguous slices of argv).
    for start in 0..raw_args.len() {
        let mut joined = std::ffi::OsString::new();
        for end in start..raw_args.len() {
            if end > start {
                joined.push(" ");
            }
            joined.push(&raw_args[end]);
            if let Some(p) = try_candidate(&joined) {
                return Some(p);
            }
        }
    }

    None
}

#[cfg(not(target_arch = "wasm32"))]
fn finalize_shred_path(p: PathBuf) -> Option<PathBuf> {
    let is_shred = p
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("shred"));
    if !is_shred {
        return None;
    }
    let abs = if p.is_absolute() {
        p
    } else if let Ok(cwd) = std::env::current_dir() {
        cwd.join(p)
    } else {
        p
    };
    let resolved = std::fs::canonicalize(&abs).unwrap_or(abs);
    let cleaned = match resolved.to_str() {
        Some(s) if s.starts_with(r"\\?\UNC\") => {
            PathBuf::from(format!(r"\\{}", &s[r"\\?\UNC\".len()..]))
        }
        Some(s) if s.starts_with(r"\\?\") => PathBuf::from(&s[r"\\?\".len()..]),
        _ => resolved,
    };
    cleaned.is_file().then_some(cleaned)
}

#[cfg(not(target_arch = "wasm32"))]
fn percent_decode_path(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = |b: u8| -> Option<u8> {
                match b {
                    b'0'..=b'9' => Some(b - b'0'),
                    b'a'..=b'f' => Some(b - b'a' + 10),
                    b'A'..=b'F' => Some(b - b'A' + 10),
                    _ => None,
                }
            };
            if let (Some(hi), Some(lo)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Self-registers `.shred` per-user Windows Open-With entries (`HKCU\Software\Classes`) pointing
/// to the currently running `shredder.exe`, so Windows "Open with" works reliably even for
/// portable builds or after relocating the executable.
#[cfg(windows)]
fn register_windows_shred_open_with() {
    use std::ffi::c_void;

    const HKEY_CURRENT_USER: isize = 0x8000_0001u32 as isize;
    const KEY_SET_VALUE: u32 = 0x0002;
    const KEY_CREATE_SUB_KEY: u32 = 0x0004;
    const REG_SZ: u32 = 1;

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegCreateKeyExW(
            hkey: isize,
            lpsubkey: *const u16,
            reserved: u32,
            lpclass: *const u16,
            dwoptions: u32,
            samdesired: u32,
            lpsecurityattributes: *const c_void,
            phkresult: *mut isize,
            lpdwdisposition: *mut u32,
        ) -> i32;
        fn RegSetValueExW(
            hkey: isize,
            lpvaluename: *const u16,
            reserved: u32,
            dwtype: u32,
            lpdata: *const u8,
            cbdata: u32,
        ) -> i32;
        fn RegCloseKey(hkey: isize) -> i32;
    }

    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let exe_str = exe.to_string_lossy();
    let exe_clean = exe_str.strip_prefix(r"\\?\").unwrap_or(&exe_str);
    let open_cmd = format!("\"{exe_clean}\" \"%1\"");
    let icon_val = format!("\"{exe_clean}\",0");

    let to_wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };
    let write_sz = |subkey: &str, name: Option<&str>, value: &str| {
        let subkey_w = to_wide(subkey);
        let mut hkey: isize = 0;
        let rc = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                subkey_w.as_ptr(),
                0,
                std::ptr::null(),
                0,
                KEY_SET_VALUE | KEY_CREATE_SUB_KEY,
                std::ptr::null(),
                &mut hkey,
                std::ptr::null_mut(),
            )
        };
        if rc != 0 || hkey == 0 {
            return;
        }
        let val_w = to_wide(value);
        let name_w = name.map(to_wide);
        let name_ptr = name_w
            .as_ref()
            .map(|v| v.as_ptr())
            .unwrap_or(std::ptr::null());
        unsafe {
            let _ = RegSetValueExW(
                hkey,
                name_ptr,
                0,
                REG_SZ,
                val_w.as_ptr() as *const u8,
                (val_w.len() * std::mem::size_of::<u16>()) as u32,
            );
            let _ = RegCloseKey(hkey);
        }
    };

    write_sz(r"Software\Classes\.shred", None, "Shredder.ProjectFile");
    write_sz(
        r"Software\Classes\.shred",
        Some("Content Type"),
        "application/x-shredder",
    );
    write_sz(
        r"Software\Classes\.shred\OpenWithProgids",
        Some("Shredder.ProjectFile"),
        "",
    );
    write_sz(r"Software\Classes\.shred\OpenWithList\shredder.exe", None, "");
    write_sz(
        r"Software\Classes\Shredder.ProjectFile",
        None,
        "SHREDDER CAD Project",
    );
    write_sz(
        r"Software\Classes\Shredder.ProjectFile\DefaultIcon",
        None,
        &icon_val,
    );
    write_sz(
        r"Software\Classes\Shredder.ProjectFile\shell\open",
        None,
        "Open with SHREDDER",
    );
    write_sz(
        r"Software\Classes\Shredder.ProjectFile\shell\open\command",
        None,
        &open_cmd,
    );
    write_sz(
        r"Software\Classes\Applications\shredder.exe",
        Some("FriendlyAppName"),
        "SHREDDER",
    );
    write_sz(
        r"Software\Classes\Applications\shredder.exe\DefaultIcon",
        None,
        &icon_val,
    );
    write_sz(
        r"Software\Classes\Applications\shredder.exe\SupportedTypes",
        Some(".shred"),
        "",
    );
    write_sz(
        r"Software\Classes\Applications\shredder.exe\shell\open",
        None,
        "Open with SHREDDER",
    );
    write_sz(
        r"Software\Classes\Applications\shredder.exe\shell\open\command",
        None,
        &open_cmd,
    );
}
