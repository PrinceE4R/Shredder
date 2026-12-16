use std::{
    collections::BTreeMap,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{Mutex, mpsc},
};

use bevy::{prelude::*, window::RequestRedraw};
use flate2::{Compression, read::DeflateDecoder, write::DeflateEncoder};
use serde::{Deserialize, Serialize};

use crate::{
    cad_plane::DatumPlaneData,
    cad_sketch::SketchData,
    cad_surface::CadSurfaceData,
    hdri::{GlobalHdriState, HdriAction},
    materials::CadMaterialKind,
    ui::{ShredderThemeState, format_hex_rgb, palette, parse_hex_rgb},
    viewport::{ViewportCameraState, ViewportDisplayState},
};

pub const SHRED_FORMAT_TAG: &str = "shredder-project";
pub const SHRED_FORMAT_VERSION: u32 = 1;
pub const SHRED_MANIFEST_ENTRY: &str = "project.json";
pub const SHRED_MESHES_DIR: &str = "meshes/";
pub const SHRED_IMAGES_DIR: &str = "images/";

const ZIP_LOCAL_HEADER_SIG: u32 = 0x0403_4b50;
const ZIP_CENTRAL_HEADER_SIG: u32 = 0x0201_4b50;
const ZIP_EOCD_SIG: u32 = 0x0605_4b50;
const ZIP_FLAG_UTF8: u16 = 0x0800;
const ZIP_METHOD_STORE: u16 = 0;
const ZIP_METHOD_DEFLATE: u16 = 8;
const ZIP_DOS_DATE_DEFAULT: u16 = 0x0021; // 1980-01-01
const ZIP_MAX_ENTRY_BYTES: usize = 256 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectPreferences {
    pub light_mode: bool,
    pub accented_mode: bool,
    pub primary_color: String,
    pub global_material: String,
    pub hdri_active_id: String,
    pub hdri_full_viewport_env: bool,
    pub hdri_external_path: Option<String>,
    pub hdri_rotation_rad: f32,
    pub hdri_exposure: f32,
}

impl Default for ProjectPreferences {
    fn default() -> Self {
        Self {
            light_mode: false,
            accented_mode: false,
            primary_color: format_hex_rgb(palette::ACCENT_BLUE),
            global_material: material_to_key(CadMaterialKind::Default).to_owned(),
            hdri_active_id: String::new(),
            hdri_full_viewport_env: false,
            hdri_external_path: None,
            hdri_rotation_rad: 0.0,
            hdri_exposure: 1.0,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectWorkspace {
    pub workspace_mode: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectViewport {
    pub orthographic: bool,
    pub pivot: [f32; 3],
    pub target_pivot: [f32; 3],
    pub distance: f32,
    pub target_distance: f32,
    pub orientation: [f32; 4],
    pub target_orientation: [f32; 4],
    pub show_surfaces: bool,
    pub show_wireframe_edges: bool,
    pub show_boundary_edges: bool,
    pub show_vertices: bool,
}

impl Default for ProjectViewport {
    fn default() -> Self {
        let cam = ViewportCameraState::default();
        let disp = ViewportDisplayState::default();
        Self {
            orthographic: cam.orthographic,
            pivot: cam.pivot.to_array(),
            target_pivot: cam.target_pivot.to_array(),
            distance: cam.distance,
            target_distance: cam.target_distance,
            orientation: cam.orientation.to_array(),
            target_orientation: cam.target_orientation.to_array(),
            show_surfaces: disp.show_surfaces,
            show_wireframe_edges: disp.show_wireframe_edges,
            show_boundary_edges: disp.show_boundary_edges,
            show_vertices: disp.show_vertices,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SerializedSketch {
    pub name: String,
    pub visible: bool,
    pub selectable: bool,
    pub selected: bool,
    pub created_order: u64,
    pub data: SketchData,
    pub edge_color: Option<[u8; 3]>,
    pub edge_width: Option<f32>,
    pub vertex_color: Option<[u8; 3]>,
    pub vertex_radius: Option<f32>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SerializedDatumPlane {
    pub name: String,
    pub visible: bool,
    pub selectable: bool,
    pub selected: bool,
    pub data: DatumPlaneData,
    pub edge_color: Option<[u8; 3]>,
    pub edge_width: Option<f32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SerializedSurface {
    pub name: String,
    pub visible: bool,
    pub selectable: bool,
    pub selected: bool,
    pub created_order: u64,
    pub data: CadSurfaceData,
    pub material_override: Option<String>,
    pub edge_color: Option<[u8; 3]>,
    pub edge_width: Option<f32>,
}

impl Default for SerializedSurface {
    fn default() -> Self {
        Self {
            name: "Surface".to_owned(),
            visible: true,
            selectable: true,
            selected: false,
            created_order: 0,
            data: CadSurfaceData::new(
                crate::cad_surface::NurbsSurface::default_patch(2.0, 2.0),
                crate::cad_surface::SurfaceRecipe::FreedomNurbs {
                    boundary_lock: false,
                    tangent_ring_lock: false,
                    vertex_creases: Vec::new(),
                    edge_creases: Vec::new(),
                },
            ),
            material_override: None,
            edge_color: None,
            edge_width: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SerializedReferenceImage {
    pub name: String,
    pub visible: bool,
    pub selectable: bool,
    pub selected: bool,
    pub created_order: u64,
    pub asset_key: String,
    pub texture_name: String,
    pub pixel_width: u32,
    pub pixel_height: u32,
    pub width_m: f32,
    pub height_m: f32,
    pub lock_aspect: bool,
    pub opacity: f32,
    pub position: [f32; 3],
    pub rotation_deg: [f32; 3],
    pub scale: f32,
}

impl Default for SerializedReferenceImage {
    fn default() -> Self {
        Self {
            name: "Reference Image".to_owned(),
            visible: true,
            selectable: true,
            selected: false,
            created_order: 0,
            asset_key: String::new(),
            texture_name: String::new(),
            pixel_width: 1,
            pixel_height: 1,
            width_m: 4.0,
            height_m: 4.0,
            lock_aspect: true,
            opacity: 0.90,
            position: [0.0; 3],
            rotation_deg: [0.0; 3],
            scale: 1.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SerializedImportedMesh {
    pub name: String,
    pub visible: bool,
    pub selectable: bool,
    pub selected: bool,
    pub created_order: u64,
    pub asset_key: String,
    pub position: [f32; 3],
    pub rotation_deg: [f32; 3],
    pub scale: [f32; 3],
    pub uniform_scale: bool,
}

impl Default for SerializedImportedMesh {
    fn default() -> Self {
        Self {
            name: "Imported Mesh".to_owned(),
            visible: true,
            selectable: true,
            selected: false,
            created_order: 0,
            asset_key: String::new(),
            position: [0.0; 3],
            rotation_deg: [0.0; 3],
            scale: [1.0; 3],
            uniform_scale: true,
        }
    }
}

pub fn content_hash_u32(bytes: &[u8]) -> u32 {
    crc32fast::hash(bytes)
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SerializedHistoryNode {
    pub id: u64,
    pub parent_id: Option<u64>,
    pub children: Vec<u64>,
    pub preferred_child: Option<u64>,
    pub label: String,
    pub category: String,
    pub seq_index: u64,
    pub purged: bool,
    pub estimated_bytes: usize,
    pub purged_names: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SerializedHistoryTree {
    pub nodes: Vec<SerializedHistoryNode>,
    pub root_id: Option<u64>,
    pub current_id: Option<u64>,
    pub next_id: u64,
    pub seq_counter: u64,
    pub total_bytes_reclaimed: usize,
}

/// Versioned `.shred` project manifest (`project.json` inside the `.shred` ZIP archive).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ShredderProjectFile {
    pub format: String,
    pub version: u32,
    pub preferences: ProjectPreferences,
    pub workspace: ProjectWorkspace,
    pub viewport: ProjectViewport,
    pub lines: Vec<SerializedSketch>,
    pub planes: Vec<SerializedDatumPlane>,
    pub surfaces: Vec<SerializedSurface>,
    #[serde(default)]
    pub reference_images: Vec<SerializedReferenceImage>,
    #[serde(default)]
    pub imported_meshes: Vec<SerializedImportedMesh>,
    pub history: Option<SerializedHistoryTree>,
    #[serde(default)]
    pub solid_visibility: BTreeMap<String, bool>,
}

impl Default for ShredderProjectFile {
    fn default() -> Self {
        Self {
            format: SHRED_FORMAT_TAG.to_owned(),
            version: SHRED_FORMAT_VERSION,
            preferences: ProjectPreferences::default(),
            workspace: ProjectWorkspace::default(),
            viewport: ProjectViewport::default(),
            lines: Vec::new(),
            planes: Vec::new(),
            surfaces: Vec::new(),
            reference_images: Vec::new(),
            imported_meshes: Vec::new(),
            history: None,
            solid_visibility: BTreeMap::new(),
        }
    }
}

/// Full `.shred` ZIP package: `project.json` manifest plus arbitrary embedded assets (`meshes/`, `images/`, etc.).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ShredderProjectArchive {
    pub project: ShredderProjectFile,
    pub assets: BTreeMap<String, Vec<u8>>,
}

pub fn material_to_key(kind: CadMaterialKind) -> &'static str {
    match kind {
        CadMaterialKind::Default => "Default",
        CadMaterialKind::SculptClay => "SculptClay",
        CadMaterialKind::AluminiumSteel => "BrushedSteel",
        CadMaterialKind::BronzeGold => "BronzeGold",
        CadMaterialKind::RainbowMetalLight => "PrismSilver",
        CadMaterialKind::RainbowMetalDark => "PrismObsidian",
        CadMaterialKind::GreenPlastic => "EmeraldGloss",
        CadMaterialKind::DarkRubber => "MatteRubber",
        CadMaterialKind::RainbowGlass => "PrismGlass",
        CadMaterialKind::ZebraStripes => "ZebraIso",
        CadMaterialKind::CheckNormalMatcap => "NormalMap",
        CadMaterialKind::GaussianK => "GaussianK",
        CadMaterialKind::MeanH => "MeanH",
        CadMaterialKind::ReflectivePolycarbonate => "ReflectivePoly",
        CadMaterialKind::Hologram => "Hologram",
        CadMaterialKind::LiquidChrome => "LiquidChrome",
    }
}

pub fn material_from_key(raw: &str) -> CadMaterialKind {
    match raw.trim() {
        "SculptClay" => CadMaterialKind::SculptClay,
        "BrushedSteel" | "AluminiumSteel" => CadMaterialKind::AluminiumSteel,
        "BronzeGold" => CadMaterialKind::BronzeGold,
        "PrismSilver" | "RainbowMetalLight" => CadMaterialKind::RainbowMetalLight,
        "PrismObsidian" | "RainbowMetalDark" => CadMaterialKind::RainbowMetalDark,
        "EmeraldGloss" | "GreenPlastic" => CadMaterialKind::GreenPlastic,
        "MatteRubber" | "DarkRubber" => CadMaterialKind::DarkRubber,
        "PrismGlass" | "RainbowGlass" => CadMaterialKind::RainbowGlass,
        "ZebraIso" | "ZebraStripes" => CadMaterialKind::ZebraStripes,
        "NormalMap" | "CheckNormalMatcap" => CadMaterialKind::CheckNormalMatcap,
        "GaussianK" => CadMaterialKind::GaussianK,
        "MeanH" => CadMaterialKind::MeanH,
        "ReflectivePoly" | "ReflectivePolycarbonate" => CadMaterialKind::ReflectivePolycarbonate,
        "Hologram" => CadMaterialKind::Hologram,
        "LiquidChrome" => CadMaterialKind::LiquidChrome,
        _ => CadMaterialKind::Default,
    }
}

impl ShredderProjectFile {
    #[allow(clippy::too_many_arguments)]
    pub fn capture(
        theme: &ShredderThemeState,
        global_material: CadMaterialKind,
        hdri: Option<&GlobalHdriState>,
        workspace_mode: usize,
        cam: &ViewportCameraState,
        display: &ViewportDisplayState,
        lines: Vec<SerializedSketch>,
        planes: Vec<SerializedDatumPlane>,
    ) -> Self {
        let (hdri_active_id, hdri_full_viewport_env, hdri_external_path, hdri_rotation_rad, hdri_exposure) =
            match hdri {
                Some(h) => (
                    h.active_id.clone(),
                    h.full_viewport_env,
                    h.external_path
                        .as_ref()
                        .map(|p| p.to_string_lossy().into_owned()),
                    h.env_rotation_rad,
                    h.env_exposure,
                ),
                None => (String::new(), false, None, 0.0, 1.0),
            };

        Self {
            format: SHRED_FORMAT_TAG.to_owned(),
            version: SHRED_FORMAT_VERSION,
            preferences: ProjectPreferences {
                light_mode: theme.light_mode,
                accented_mode: theme.accented_mode,
                primary_color: format_hex_rgb(theme.primary_color),
                global_material: material_to_key(global_material).to_owned(),
                hdri_active_id,
                hdri_full_viewport_env,
                hdri_external_path,
                hdri_rotation_rad,
                hdri_exposure,
            },
            workspace: ProjectWorkspace {
                workspace_mode: crate::view_cube::normalize_workspace_mode(workspace_mode),
            },
            viewport: ProjectViewport {
                orthographic: cam.orthographic,
                pivot: cam.pivot.to_array(),
                target_pivot: cam.target_pivot.to_array(),
                distance: cam.distance,
                target_distance: cam.target_distance,
                orientation: cam.orientation.to_array(),
                target_orientation: cam.target_orientation.to_array(),
                show_surfaces: display.show_surfaces,
                show_wireframe_edges: display.show_wireframe_edges,
                show_boundary_edges: display.show_boundary_edges,
                show_vertices: display.show_vertices,
            },
            lines,
            planes,
            surfaces: Vec::new(),
            reference_images: Vec::new(),
            imported_meshes: Vec::new(),
            history: None,
            solid_visibility: BTreeMap::new(),
        }
    }

    pub fn with_surfaces_and_history(
        mut self,
        surfaces: Vec<SerializedSurface>,
        history: Option<SerializedHistoryTree>,
    ) -> Self {
        self.surfaces = surfaces;
        self.history = history;
        self
    }

    pub fn with_setup_items(
        mut self,
        reference_images: Vec<SerializedReferenceImage>,
        imported_meshes: Vec<SerializedImportedMesh>,
    ) -> Self {
        self.reference_images = reference_images;
        self.imported_meshes = imported_meshes;
        self
    }

    pub fn with_solid_visibility(
        mut self,
        solid_visibility: BTreeMap<String, bool>,
    ) -> Self {
        self.solid_visibility = solid_visibility;
        self
    }

    pub fn apply_to(
        &self,
        theme: &mut ShredderThemeState,
        global_material: &mut CadMaterialKind,
        workspace_mode: &mut usize,
        cam: &mut ViewportCameraState,
        display: &mut ViewportDisplayState,
    ) -> HdriAction {
        theme.light_mode = self.preferences.light_mode;
        theme.accented_mode = self.preferences.accented_mode;
        if let Some(c) = parse_hex_rgb(&self.preferences.primary_color) {
            theme.primary_color = c;
        }
        *global_material = material_from_key(&self.preferences.global_material);
        *workspace_mode = crate::view_cube::normalize_workspace_mode(self.workspace.workspace_mode);

        cam.orthographic = self.viewport.orthographic;
        if let Some(piv) = finite_vec3(self.viewport.pivot) {
            cam.pivot = piv;
        }
        if let Some(tp) = finite_vec3(self.viewport.target_pivot) {
            cam.target_pivot = tp;
        }
        if self.viewport.distance.is_finite() && self.viewport.distance > 0.0 {
            cam.distance = self.viewport.distance.clamp(1e-4, 1e6);
        }
        if self.viewport.target_distance.is_finite() && self.viewport.target_distance > 0.0 {
            cam.target_distance = self.viewport.target_distance.clamp(1e-4, 1e6);
        }
        if let Some(q) = finite_quat(self.viewport.orientation) {
            cam.orientation = q;
        }
        if let Some(tq) = finite_quat(self.viewport.target_orientation) {
            cam.target_orientation = tq;
        }

        display.show_surfaces = self.viewport.show_surfaces;
        display.show_wireframe_edges = self.viewport.show_wireframe_edges;
        display.show_boundary_edges = self.viewport.show_boundary_edges;
        display.show_vertices = self.viewport.show_vertices;

        let rot = if self.preferences.hdri_rotation_rad.is_finite() {
            self.preferences.hdri_rotation_rad
        } else {
            0.0
        };
        let exp = if self.preferences.hdri_exposure.is_finite() && self.preferences.hdri_exposure > 0.0
        {
            self.preferences.hdri_exposure
        } else {
            1.0
        };

        HdriAction::ApplyProjectSettings {
            active_id: self.preferences.hdri_active_id.clone(),
            full_viewport_env: self.preferences.hdri_full_viewport_env,
            external_path: self
                .preferences
                .hdri_external_path
                .as_ref()
                .filter(|s| !s.trim().is_empty())
                .map(PathBuf::from),
            rotation_rad: rot,
            exposure: exp,
        }
    }
}

fn finite_vec3(arr: [f32; 3]) -> Option<Vec3> {
    arr.iter()
        .all(|v| v.is_finite())
        .then(|| Vec3::from_array(arr))
}

fn finite_quat(arr: [f32; 4]) -> Option<Quat> {
    if !arr.iter().all(|v| v.is_finite()) {
        return None;
    }
    let q = Quat::from_array(arr);
    (q.length_squared() > 1e-6).then(|| q.normalize())
}

pub fn normalize_shred_path(path: &Path) -> PathBuf {
    let has_shred_ext = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("shred"));
    if has_shred_ext {
        path.to_path_buf()
    } else {
        path.with_extension("shred")
    }
}

pub fn save_project_file(path: &Path, project: &ShredderProjectFile) -> Result<PathBuf, String> {
    save_project_archive(
        path,
        &ShredderProjectArchive {
            project: project.clone(),
            assets: BTreeMap::new(),
        },
    )
}

#[cfg(not(target_arch = "wasm32"))]
pub fn save_project_archive(
    path: &Path,
    archive: &ShredderProjectArchive,
) -> Result<PathBuf, String> {
    let target = normalize_shred_path(path);
    if let Some(parent) = target.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent).map_err(|e| format!("Directory error: {e}"))?;
    }
    let bytes = encode_project_zip(archive)?;
    std::fs::write(&target, bytes).map_err(|e| format!("Write error: {e}"))?;
    Ok(target)
}

#[cfg(target_arch = "wasm32")]
pub fn save_project_archive(
    _path: &Path,
    _archive: &ShredderProjectArchive,
) -> Result<PathBuf, String> {
    Err("Direct disk saving is available in the desktop SHREDDER build".to_owned())
}

pub fn load_project_file(path: &Path) -> Result<ShredderProjectFile, String> {
    Ok(load_project_archive(path)?.project)
}

#[cfg(not(target_arch = "wasm32"))]
pub fn load_project_archive(path: &Path) -> Result<ShredderProjectArchive, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("Read error: {e}"))?;
    decode_project_zip(&bytes)
}

#[cfg(target_arch = "wasm32")]
pub fn load_project_archive(_path: &Path) -> Result<ShredderProjectArchive, String> {
    Err("Direct disk loading is available in the desktop SHREDDER build".to_owned())
}

pub fn parse_project_json(raw: &str) -> Result<ShredderProjectFile, String> {
    let parsed: ShredderProjectFile =
        serde_json::from_str(raw).map_err(|e| format!("Invalid .shred manifest: {e}"))?;
    if parsed.format != SHRED_FORMAT_TAG || parsed.version == 0 {
        return Err("Unrecognized .shred format header".to_owned());
    }
    Ok(parsed)
}

pub fn encode_project_zip(archive: &ShredderProjectArchive) -> Result<Vec<u8>, String> {
    let json = serde_json::to_vec_pretty(&archive.project)
        .map_err(|e| format!("Serialize error: {e}"))?;

    let mut entries: Vec<(String, Vec<u8>, bool)> = Vec::new();
    entries.push((SHRED_MANIFEST_ENTRY.to_owned(), json, false));
    // Pre-create standard asset folders inside the ZIP so tools and future saves share layout.
    entries.push((SHRED_MESHES_DIR.to_owned(), Vec::new(), true));
    entries.push((SHRED_IMAGES_DIR.to_owned(), Vec::new(), true));

    for (raw_name, data) in &archive.assets {
        let name = sanitize_zip_entry_name(raw_name)?;
        if name.is_empty()
            || name.ends_with('/')
            || name.eq_ignore_ascii_case(SHRED_MANIFEST_ENTRY)
        {
            continue;
        }
        entries.push((name, data.clone(), false));
    }

    write_zip_entries(&entries)
}

pub fn decode_project_zip(bytes: &[u8]) -> Result<ShredderProjectArchive, String> {
    let entries = read_zip_entries(bytes)?;
    let mut manifest_bytes: Option<Vec<u8>> = None;
    let mut assets = BTreeMap::new();

    for (name, data) in entries {
        if name.eq_ignore_ascii_case(SHRED_MANIFEST_ENTRY) {
            manifest_bytes = Some(data);
        } else {
            assets.insert(name, data);
        }
    }

    let manifest_raw = manifest_bytes
        .ok_or_else(|| format!("Invalid .shred archive: missing '{SHRED_MANIFEST_ENTRY}'"))?;
    let manifest_str = std::str::from_utf8(&manifest_raw)
        .map_err(|_| "Invalid .shred archive: manifest is not UTF-8".to_owned())?;
    let project = parse_project_json(manifest_str)?;

    Ok(ShredderProjectArchive { project, assets })
}

struct WrittenZipRecord {
    name: Vec<u8>,
    method: u16,
    crc32: u32,
    comp_size: u32,
    uncomp_size: u32,
    local_offset: u32,
    is_dir: bool,
}

fn write_zip_entries(entries: &[(String, Vec<u8>, bool)]) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(4096);
    let mut records = Vec::with_capacity(entries.len());

    for (name, raw_data, is_dir) in entries {
        let name_bytes = name.as_bytes();
        let name_len = u16::try_from(name_bytes.len())
            .map_err(|_| format!("ZIP entry name too long: {name}"))?;

        let lower_name = name.to_ascii_lowercase();
        let precompressed = lower_name.ends_with(".png")
            || lower_name.ends_with(".jpg")
            || lower_name.ends_with(".jpeg")
            || lower_name.ends_with(".webp")
            || lower_name.ends_with(".glb")
            || lower_name.ends_with(".zip");
        let (method, payload, uncomp_len) = if *is_dir || raw_data.is_empty() || precompressed {
            (ZIP_METHOD_STORE, raw_data.as_slice().to_vec(), raw_data.len())
        } else {
            let mut enc = DeflateEncoder::new(Vec::new(), Compression::fast());
            enc.write_all(raw_data)
                .map_err(|e| format!("Deflate error: {e}"))?;
            let compressed = enc.finish().map_err(|e| format!("Deflate finish error: {e}"))?;
            if compressed.len() < raw_data.len() {
                (ZIP_METHOD_DEFLATE, compressed, raw_data.len())
            } else {
                (ZIP_METHOD_STORE, raw_data.clone(), raw_data.len())
            }
        };

        let crc = crc32fast::hash(raw_data);
        let comp_size = u32::try_from(payload.len())
            .map_err(|_| format!("ZIP entry exceeds 4 GiB limit: {name}"))?;
        let uncomp_size = u32::try_from(uncomp_len)
            .map_err(|_| format!("ZIP entry exceeds 4 GiB limit: {name}"))?;
        let local_offset = u32::try_from(out.len())
            .map_err(|_| "ZIP archive exceeds 4 GiB limit".to_owned())?;

        out.extend_from_slice(&ZIP_LOCAL_HEADER_SIG.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes()); // version needed (2.0)
        out.extend_from_slice(&ZIP_FLAG_UTF8.to_le_bytes());
        out.extend_from_slice(&method.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // mod time
        out.extend_from_slice(&ZIP_DOS_DATE_DEFAULT.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&comp_size.to_le_bytes());
        out.extend_from_slice(&uncomp_size.to_le_bytes());
        out.extend_from_slice(&name_len.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra len
        out.extend_from_slice(name_bytes);
        out.extend_from_slice(&payload);

        records.push(WrittenZipRecord {
            name: name_bytes.to_vec(),
            method,
            crc32: crc,
            comp_size,
            uncomp_size,
            local_offset,
            is_dir: *is_dir,
        });
    }

    let cd_offset =
        u32::try_from(out.len()).map_err(|_| "ZIP archive exceeds 4 GiB limit".to_owned())?;
    let entry_count =
        u16::try_from(records.len()).map_err(|_| "Too many entries in .shred ZIP".to_owned())?;

    for rec in &records {
        let name_len = rec.name.len() as u16;
        let ext_attrs: u32 = if rec.is_dir { 0x10 } else { 0 };
        out.extend_from_slice(&ZIP_CENTRAL_HEADER_SIG.to_le_bytes());
        out.extend_from_slice(&0x0014u16.to_le_bytes()); // version made by (DOS + 2.0)
        out.extend_from_slice(&20u16.to_le_bytes()); // version needed
        out.extend_from_slice(&ZIP_FLAG_UTF8.to_le_bytes());
        out.extend_from_slice(&rec.method.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // mod time
        out.extend_from_slice(&ZIP_DOS_DATE_DEFAULT.to_le_bytes());
        out.extend_from_slice(&rec.crc32.to_le_bytes());
        out.extend_from_slice(&rec.comp_size.to_le_bytes());
        out.extend_from_slice(&rec.uncomp_size.to_le_bytes());
        out.extend_from_slice(&name_len.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra len
        out.extend_from_slice(&0u16.to_le_bytes()); // comment len
        out.extend_from_slice(&0u16.to_le_bytes()); // disk start
        out.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
        out.extend_from_slice(&ext_attrs.to_le_bytes());
        out.extend_from_slice(&rec.local_offset.to_le_bytes());
        out.extend_from_slice(&rec.name);
    }

    let cd_size = u32::try_from(out.len() - cd_offset as usize)
        .map_err(|_| "ZIP central directory exceeds 4 GiB limit".to_owned())?;

    out.extend_from_slice(&ZIP_EOCD_SIG.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // disk number
    out.extend_from_slice(&0u16.to_le_bytes()); // cd start disk
    out.extend_from_slice(&entry_count.to_le_bytes());
    out.extend_from_slice(&entry_count.to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // comment len

    Ok(out)
}

fn read_zip_entries(bytes: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    let eocd_pos = find_eocd_offset(bytes)?;
    let disk_entries = read_u16_le(bytes, eocd_pos + 8)?;
    let total_entries = read_u16_le(bytes, eocd_pos + 10)?;
    let cd_size = read_u32_le(bytes, eocd_pos + 12)? as usize;
    let cd_offset = read_u32_le(bytes, eocd_pos + 16)? as usize;

    if total_entries == u16::MAX || cd_size as u32 == u32::MAX || cd_offset as u32 == u32::MAX {
        return Err("ZIP64 .shred archives are not supported".to_owned());
    }
    if disk_entries != total_entries {
        return Err("Multi-disk .shred ZIP archives are not supported".to_owned());
    }
    if cd_offset.checked_add(cd_size).is_none_or(|end| end > eocd_pos) {
        return Err("Corrupt .shred ZIP central directory".to_owned());
    }

    let mut pos = cd_offset;
    let cd_end = cd_offset + cd_size;
    let mut out = Vec::with_capacity(total_entries as usize);

    for _ in 0..total_entries {
        if pos + 46 > cd_end || read_u32_le(bytes, pos)? != ZIP_CENTRAL_HEADER_SIG {
            return Err("Corrupt .shred ZIP directory entry".to_owned());
        }
        let flags = read_u16_le(bytes, pos + 8)?;
        if flags & 0x0001 != 0 {
            return Err("Encrypted .shred archives are not supported".to_owned());
        }
        let method = read_u16_le(bytes, pos + 10)?;
        let expected_crc = read_u32_le(bytes, pos + 16)?;
        let comp_size = read_u32_le(bytes, pos + 20)? as usize;
        let uncomp_size = read_u32_le(bytes, pos + 24)? as usize;
        let name_len = read_u16_le(bytes, pos + 28)? as usize;
        let extra_len = read_u16_le(bytes, pos + 30)? as usize;
        let comment_len = read_u16_le(bytes, pos + 32)? as usize;
        let local_offset = read_u32_le(bytes, pos + 42)? as usize;

        let name_start = pos + 46;
        let name_end = name_start + name_len;
        let next_pos = name_end + extra_len + comment_len;
        if next_pos > cd_end {
            return Err("Truncated .shred ZIP directory entry".to_owned());
        }

        let raw_name = std::str::from_utf8(&bytes[name_start..name_end])
            .map_err(|_| "Non-UTF-8 entry name in .shred ZIP".to_owned())?;
        let clean_name = sanitize_zip_entry_name(raw_name)?;
        pos = next_pos;

        if clean_name.ends_with('/') {
            continue;
        }
        if uncomp_size > ZIP_MAX_ENTRY_BYTES {
            return Err(format!("ZIP entry exceeds size limit: {clean_name}"));
        }

        if local_offset + 30 > cd_offset
            || read_u32_le(bytes, local_offset)? != ZIP_LOCAL_HEADER_SIG
        {
            return Err(format!("Invalid local ZIP header for '{clean_name}'"));
        }
        let local_name_len = read_u16_le(bytes, local_offset + 26)? as usize;
        let local_extra_len = read_u16_le(bytes, local_offset + 28)? as usize;
        let data_start = local_offset + 30 + local_name_len + local_extra_len;
        let data_end = data_start
            .checked_add(comp_size)
            .ok_or_else(|| "ZIP entry offset overflow".to_owned())?;
        if data_end > cd_offset {
            return Err(format!("Truncated ZIP payload for '{clean_name}'"));
        }

        let compressed = &bytes[data_start..data_end];
        let payload = match method {
            ZIP_METHOD_STORE => compressed.to_vec(),
            ZIP_METHOD_DEFLATE => {
                let mut decoder =
                    DeflateDecoder::new(compressed).take(ZIP_MAX_ENTRY_BYTES as u64 + 1);
                let mut buf = Vec::with_capacity(uncomp_size.min(1024 * 1024));
                decoder
                    .read_to_end(&mut buf)
                    .map_err(|e| format!("Corrupt deflated entry '{clean_name}': {e}"))?;
                if buf.len() > ZIP_MAX_ENTRY_BYTES {
                    return Err(format!("ZIP entry exceeds size limit: {clean_name}"));
                }
                buf
            }
            other => {
                return Err(format!(
                    "Unsupported ZIP compression method ({other}) for '{clean_name}'"
                ));
            }
        };

        if payload.len() != uncomp_size {
            return Err(format!("Size mismatch in .shred entry '{clean_name}'"));
        }
        if crc32fast::hash(&payload) != expected_crc {
            return Err(format!("CRC mismatch in .shred entry '{clean_name}'"));
        }
        out.push((clean_name, payload));
    }

    Ok(out)
}

fn find_eocd_offset(bytes: &[u8]) -> Result<usize, String> {
    if bytes.len() < 22 {
        return Err("Not a valid .shred ZIP archive".to_owned());
    }
    let min_pos = bytes.len().saturating_sub(22 + u16::MAX as usize);
    for pos in (min_pos..=bytes.len() - 22).rev() {
        if bytes[pos..pos + 4] == ZIP_EOCD_SIG.to_le_bytes() {
            let comment_len = read_u16_le(bytes, pos + 20)? as usize;
            if pos + 22 + comment_len == bytes.len() {
                return Ok(pos);
            }
        }
    }
    Err("Not a valid .shred ZIP archive (missing ZIP directory)".to_owned())
}

fn read_u16_le(bytes: &[u8], offset: usize) -> Result<u16, String> {
    let slice: [u8; 2] = bytes
        .get(offset..offset + 2)
        .and_then(|s| s.try_into().ok())
        .ok_or_else(|| "Unexpected EOF reading ZIP header".to_owned())?;
    Ok(u16::from_le_bytes(slice))
}

fn read_u32_le(bytes: &[u8], offset: usize) -> Result<u32, String> {
    let slice: [u8; 4] = bytes
        .get(offset..offset + 4)
        .and_then(|s| s.try_into().ok())
        .ok_or_else(|| "Unexpected EOF reading ZIP header".to_owned())?;
    Ok(u32::from_le_bytes(slice))
}

fn sanitize_zip_entry_name(raw: &str) -> Result<String, String> {
    let normalized = raw.replace('\\', "/");
    let trimmed = normalized.trim_start_matches('/');
    if trimmed.contains(':')
        || trimmed
            .split('/')
            .any(|seg| seg == ".." || seg == ".")
    {
        return Err(format!("Unsafe archive entry path: '{raw}'"));
    }
    Ok(trimmed.to_owned())
}

#[derive(Clone, Debug)]
pub enum ProjectDialogResult {
    OpenPicked(Option<PathBuf>),
    SavePicked {
        path: Option<PathBuf>,
        archive: ShredderProjectArchive,
    },
}

#[derive(Resource)]
pub struct ProjectDialogChannel {
    tx: mpsc::Sender<ProjectDialogResult>,
    rx: Mutex<mpsc::Receiver<ProjectDialogResult>>,
    pub pending_dialog: bool,
}

impl Default for ProjectDialogChannel {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            tx,
            rx: Mutex::new(rx),
            pending_dialog: false,
        }
    }
}

impl ProjectDialogChannel {
    pub fn queue_open_path(&self, path: PathBuf) {
        let _ = self.tx.send(ProjectDialogResult::OpenPicked(Some(path)));
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn trigger_open(&mut self, initial_dir: Option<PathBuf>) {
        if self.pending_dialog {
            return;
        }
        self.pending_dialog = true;
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let mut dlg = rfd::FileDialog::new()
                .set_title("Open SHREDDER Project (.shred)")
                .add_filter("SHREDDER Project", &["shred"]);
            if let Some(dir) = initial_dir
                && dir.is_dir()
            {
                dlg = dlg.set_directory(dir);
            }
            let _ = tx.send(ProjectDialogResult::OpenPicked(dlg.pick_file()));
        });
    }

    #[cfg(target_arch = "wasm32")]
    pub fn trigger_open(&mut self, _initial_dir: Option<PathBuf>) {
        let _ = self.tx.send(ProjectDialogResult::OpenPicked(None));
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn trigger_save_as(
        &mut self,
        initial_path: Option<&Path>,
        archive: ShredderProjectArchive,
    ) {
        if self.pending_dialog {
            return;
        }
        self.pending_dialog = true;
        let tx = self.tx.clone();
        let dir = initial_path.and_then(|p| p.parent().map(Path::to_path_buf));
        let default_name = initial_path
            .and_then(|p| p.file_name().and_then(|n| n.to_str()))
            .unwrap_or("untitled.shred")
            .to_owned();

        std::thread::spawn(move || {
            let mut dlg = rfd::FileDialog::new()
                .set_title("Save SHREDDER Project (.shred)")
                .add_filter("SHREDDER Project", &["shred"])
                .set_file_name(&default_name);
            if let Some(d) = dir
                && d.is_dir()
            {
                dlg = dlg.set_directory(d);
            }
            let _ = tx.send(ProjectDialogResult::SavePicked {
                path: dlg.save_file(),
                archive,
            });
        });
    }

    #[cfg(target_arch = "wasm32")]
    pub fn trigger_save_as(
        &mut self,
        _initial_path: Option<&Path>,
        archive: ShredderProjectArchive,
    ) {
        let _ = self.tx.send(ProjectDialogResult::SavePicked {
            path: None,
            archive,
        });
    }

    pub fn poll(&mut self, redraw: &mut MessageWriter<RequestRedraw>) -> Vec<ProjectDialogResult> {
        let mut results = Vec::new();
        if let Ok(rx) = self.rx.lock() {
            while let Ok(item) = rx.try_recv() {
                self.pending_dialog = false;
                results.push(item);
                redraw.write(RequestRedraw);
            }
        }
        if self.pending_dialog {
            redraw.write(RequestRedraw);
        }
        results
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy_egui::egui::Color32;

    #[test]
    fn shred_zip_round_trips_preferences_workspace_viewport_and_assets() {
        let tmp = std::env::temp_dir().join("shredder_project_zip_round_trip_test");
        let _ = std::fs::remove_dir_all(&tmp);
        let raw_path = tmp.join("demo_scene");

        let theme = ShredderThemeState {
            light_mode: true,
            accented_mode: true,
            primary_color: Color32::from_rgb(0x14, 0xA9, 0x50),
        };
        let mut cam = ViewportCameraState::default();
        cam.orthographic = false;
        cam.distance = 12.5;
        cam.target_distance = 12.5;
        cam.pivot = Vec3::new(1.0, -2.0, 0.5);
        cam.target_pivot = cam.pivot;
        let disp = ViewportDisplayState {
            show_surfaces: true,
            show_wireframe_edges: true,
            show_boundary_edges: false,
            show_vertices: true,
            hide_grid_and_axes: false,
        };
        let hdri = GlobalHdriState {
            entries: Vec::new(),
            default_id: "default".to_owned(),
            active_id: "studio.exr".to_owned(),
            full_viewport_env: true,
            external_path: Some(PathBuf::from("C:/assets/custom_studio.exr")),
            env_texture: Handle::default(),
            max_mip_level: 0.0,
            active_mean_luma: 0.5,
            env_rotation_rad: 1.25,
            env_exposure: 1.8,
            is_loading_active: false,
            is_picking_external: false,
            thumbs_requested: false,
            load_gen: 1,
        };

        use crate::cad_sketch::{CurvePrimitiveKind, SketchPlaneSupport};

        let mut test_sketch = SketchData {
            support: SketchPlaneSupport::XY,
            ..Default::default()
        };
        let p0 = test_sketch.add_point(Vec3::ZERO);
        let p1 = test_sketch.add_point(Vec3::new(1.5, 2.0, 0.0));
        let p2 = test_sketch.add_point(Vec3::new(3.0, 0.0, 0.0));
        test_sketch.convert_selection(&[p0, p1, p2], CurvePrimitiveKind::FitPointSpline, false);

        let lines = vec![SerializedSketch {
            name: "Profile Curve".into(),
            visible: true,
            selectable: true,
            selected: false,
            created_order: 1,
            data: test_sketch,
            edge_color: Some([20, 180, 255]),
            edge_width: Some(2.4),
            vertex_color: None,
            vertex_radius: None,
        }];
        let planes = vec![SerializedDatumPlane {
            name: "Datum Plane 1".into(),
            visible: true,
            selectable: true,
            selected: false,
            data: DatumPlaneData::default(),
            edge_color: None,
            edge_width: None,
        }];
        let surfaces = vec![SerializedSurface {
            name: "Surface 1".into(),
            created_order: 2,
            ..Default::default()
        }];
        let history = Some(SerializedHistoryTree {
            nodes: vec![SerializedHistoryNode {
                id: 1,
                label: "Initial Scene".into(),
                category: "Root".into(),
                seq_index: 1,
                ..Default::default()
            }],
            root_id: Some(1),
            current_id: Some(1),
            next_id: 1,
            seq_counter: 1,
            total_bytes_reclaimed: 0,
        });

        let captured = ShredderProjectFile::capture(
            &theme,
            CadMaterialKind::ReflectivePolycarbonate,
            Some(&hdri),
            2,
            &cam,
            &disp,
            lines.clone(),
            planes.clone(),
        )
        .with_surfaces_and_history(surfaces, history);
        let mut assets = BTreeMap::new();
        assets.insert("meshes/patch_01.bin".to_owned(), vec![1u8, 2, 3, 4, 250, 255]);
        assets.insert("images/thumb.png".to_owned(), vec![0x89, b'P', b'N', b'G', 0, 1, 2]);

        let saved_path = save_project_archive(
            &raw_path,
            &ShredderProjectArchive {
                project: captured.clone(),
                assets: assets.clone(),
            },
        )
        .expect("save .shred zip archive");
        assert_eq!(
            saved_path.extension().and_then(|s| s.to_str()),
            Some("shred")
        );

        let raw_bytes = std::fs::read(&saved_path).expect("read raw .shred zip bytes");
        assert!(
            raw_bytes.starts_with(b"PK\x03\x04"),
            ".shred file must start with PKZIP local header signature"
        );

        let loaded = load_project_archive(&saved_path).expect("load .shred zip archive");
        assert_eq!(loaded.project, captured);
        assert_eq!(loaded.assets, assets);

        let mut out_theme = ShredderThemeState::default();
        let mut out_mat = CadMaterialKind::Default;
        let mut out_ws = 0;
        let mut out_cam = ViewportCameraState::default();
        let mut out_disp = ViewportDisplayState::default();

        let hdri_action = loaded.project.apply_to(
            &mut out_theme,
            &mut out_mat,
            &mut out_ws,
            &mut out_cam,
            &mut out_disp,
        );

        assert_eq!(out_theme, theme);
        assert_eq!(out_mat, CadMaterialKind::ReflectivePolycarbonate);
        assert_eq!(
            material_from_key(material_to_key(CadMaterialKind::Hologram)),
            CadMaterialKind::Hologram
        );
        assert_eq!(out_ws, 2);
        assert!(!out_cam.orthographic);
        assert!((out_cam.distance - 12.5).abs() < 1e-4);
        assert_eq!(out_disp, disp);
        match hdri_action {
            HdriAction::ApplyProjectSettings {
                active_id,
                full_viewport_env,
                external_path,
                rotation_rad,
                exposure,
            } => {
                assert_eq!(active_id, "studio.exr");
                assert!(full_viewport_env);
                assert_eq!(
                    external_path,
                    Some(PathBuf::from("C:/assets/custom_studio.exr"))
                );
                assert!((rotation_rad - 1.25).abs() < 1e-4);
                assert!((exposure - 1.8).abs() < 1e-4);
            }
            _ => panic!("expected ApplyProjectSettings action"),
        }

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn rejects_corrupt_or_non_zip_shred_file() {
        assert!(decode_project_zip(b"not a zip archive at all").is_err());

        // Plain JSON (not wrapped in ZIP) must also be rejected when decoding `.shred` archive.
        assert!(decode_project_zip(br#"{"format":"shredder-project","version":1}"#).is_err());

        // Valid ZIP missing project.json must be rejected cleanly.
        let no_manifest =
            write_zip_entries(&[("meshes/empty.bin".to_owned(), vec![1, 2, 3], false)])
                .expect("build zip without manifest");
        assert!(decode_project_zip(&no_manifest).is_err());

        // Valid ZIP with bad format header in project.json must be rejected.
        let bad_manifest = write_zip_entries(&[(
            SHRED_MANIFEST_ENTRY.to_owned(),
            br#"{"format":"other-app","version":1}"#.to_vec(),
            false,
        )])
        .expect("build zip with wrong manifest");
        assert!(decode_project_zip(&bad_manifest).is_err());
    }
}
