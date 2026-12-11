#[cfg(not(target_os = "windows"))]
use std::time::{SystemTime, UNIX_EPOCH};

use bevy::prelude::*;
use egui_phosphor::fill as icons;

use crate::materials::CadMaterialKind;

pub const DEFAULT_EDGE_WIDTH_PX: f32 = 1.6;
pub const DEFAULT_VERTEX_RADIUS_PX: f32 = 4.6;

/// Semantic CAD object category controlling its directory icon and search metadata.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CadObjectKind {
    PackedSolid,
    Surface,
    Sketch,
    Plane,
}

impl CadObjectKind {
    pub fn icon(self) -> &'static str {
        match self {
            Self::PackedSolid => icons::CUBE,
            Self::Surface => icons::SQUARES_FOUR,
            Self::Sketch => icons::PENCIL_SIMPLE,
            Self::Plane => icons::SQUARE,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::PackedSolid => "Packed Solid",
            Self::Surface => "Surface",
            Self::Sketch => "Sketch",
            Self::Plane => "Datum Plane",
        }
    }
}

/// Per-object local override for CAD display modes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalViewModes {
    pub show_surfaces: bool,
    pub show_wireframe_edges: bool,
    pub show_boundary_edges: bool,
    pub show_vertices: bool,
}

/// Global CAD surface material selected from the viewport toolbar.
#[derive(Resource, Clone, Copy, Debug)]
pub struct GlobalMaterialState {
    pub active: CadMaterialKind,
}

impl Default for GlobalMaterialState {
    fn default() -> Self {
        Self {
            active: CadMaterialKind::Default,
        }
    }
}

/// Core metadata and per-object local rendering overrides for every CAD object in the scene.
#[derive(Component, Clone, Debug)]
pub struct CadSceneObject {
    pub name: String,
    pub kind: CadObjectKind,
    pub created_time_24h: String,
    pub created_date: String,
    pub created_date_short: String,
    pub created_order: u64,
    pub selectable: bool,
    pub visible: bool,
    pub selected: bool,
    pub material_override: Option<CadMaterialKind>,
    pub view_mode_override: Option<LocalViewModes>,
    pub edge_color_override: Option<[u8; 3]>,
    pub edge_width_override: Option<f32>,
    pub vertex_color_override: Option<[u8; 3]>,
    pub vertex_radius_override: Option<f32>,
}

impl CadSceneObject {
    pub fn new(name: impl Into<String>, kind: CadObjectKind, created_order: u64) -> Self {
        let (created_time_24h, created_date, created_date_short) = current_local_timestamp_24h();
        Self::with_timestamp(
            name,
            kind,
            created_order,
            created_time_24h,
            created_date,
            created_date_short,
        )
    }

    pub fn with_timestamp(
        name: impl Into<String>,
        kind: CadObjectKind,
        created_order: u64,
        created_time_24h: String,
        created_date: String,
        created_date_short: String,
    ) -> Self {
        Self {
            name: name.into(),
            kind,
            created_time_24h,
            created_date,
            created_date_short,
            created_order,
            selectable: true,
            visible: true,
            selected: false,
            material_override: None,
            view_mode_override: None,
            edge_color_override: None,
            edge_width_override: None,
            vertex_color_override: None,
            vertex_radius_override: None,
        }
    }

    pub fn effective_material(&self, global: CadMaterialKind) -> CadMaterialKind {
        self.material_override.unwrap_or(global)
    }

    pub fn effective_edge_width(&self) -> f32 {
        self.edge_width_override.unwrap_or(DEFAULT_EDGE_WIDTH_PX)
    }

    pub fn effective_vertex_radius(&self) -> f32 {
        self.vertex_radius_override
            .unwrap_or(DEFAULT_VERTEX_RADIUS_PX)
    }

    pub fn has_any_override(&self) -> bool {
        self.material_override.is_some()
            || self.view_mode_override.is_some()
            || self.edge_color_override.is_some()
            || self.edge_width_override.is_some()
            || self.vertex_color_override.is_some()
            || self.vertex_radius_override.is_some()
    }

    pub fn reset_overrides(&mut self) {
        self.material_override = None;
        self.view_mode_override = None;
        self.edge_color_override = None;
        self.edge_width_override = None;
        self.vertex_color_override = None;
        self.vertex_radius_override = None;
    }

    pub fn created_label(&self) -> String {
        format!("{}-{}", self.created_time_24h, self.created_date)
    }

    /// Multi-token case-insensitive search across name, object kind, exact 24h time, date,
    /// effective material, and state attributes (`visible`/`hidden`, `selectable`/`locked`, etc.).
    pub fn matches_query(&self, query: &str, global_material: CadMaterialKind) -> bool {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return true;
        }
        let mat = self.effective_material(global_material);
        let vis_word = if self.visible { "visible shown" } else { "hidden" };
        let sel_word = if self.selectable {
            "selectable unlocked"
        } else {
            "unselectable locked"
        };
        let active_word = if self.selected { "selected active" } else { "" };
        let override_word = if self.has_any_override() {
            "custom override"
        } else {
            "default"
        };

        let extra_words = format!("{active_word} {override_word}");
        let haystack = format!(
            "{} {} {} {} {} {}-{} {}-{} {} {} {} {} {}",
            self.name,
            self.kind.label(),
            self.created_time_24h,
            self.created_date,
            self.created_date_short,
            self.created_time_24h,
            self.created_date,
            self.created_time_24h,
            self.created_date_short,
            mat.name(),
            mat.search_keywords(),
            vis_word,
            sel_word,
            extra_words
        )
        .to_lowercase();

        trimmed
            .split_whitespace()
            .all(|token| haystack.contains(&token.to_lowercase()))
    }
}

/// Companion overlay entity links owned by each `CadSceneObject`.
#[derive(Component, Clone, Debug)]
pub struct CadObjectOverlays {
    pub wireframe_edge_entity: Entity,
    pub boundary_edge_entity: Entity,
    pub vertex_balls: Vec<Entity>,
}

/// CAD scene actions queued from the object directory, right-click menu, toolbar, or keyboard.
#[derive(Clone, Debug)]
pub enum CadObjectAction {
    Frame(Entity),
    Duplicate(Entity),
    CreateMirrorSketch {
        source: Option<Entity>,
        plane: crate::cad_sketch::MirrorPlaneSpec,
        dependent: bool,
    },
    Delete(Entity),
    DeleteSelected,
    SelectAll,
    CopySelected,
    CutSelected,
    Paste,
    Undo,
    Redo,
    Isolate(Entity),
    ShowAll,
    SelectOnly(Option<Entity>),
    ToggleSelect(Entity),
    ResetOverrides(Entity),
}

#[derive(Resource, Default)]
pub struct CadObjectActionQueue {
    pub pending: Vec<CadObjectAction>,
}

impl CadObjectActionQueue {
    pub fn push(&mut self, action: CadObjectAction) {
        self.pending.push(action);
    }
}

/// Monotonic creation index counter for deterministic ordering of `CadSceneObject` rows.
#[derive(Resource, Default)]
pub struct CadObjectSequence {
    next_id: u64,
}

impl CadObjectSequence {
    pub fn next(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }
}

/// Formats `(HH:MM:SS, DD/MM/YY, D/M/YY)` from calendar parts.
pub fn format_timestamp_24h(
    year: u16,
    month: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
) -> (String, String, String) {
    let time_24h = format!("{hour:02}:{minute:02}:{second:02}");
    let yy = year % 100;
    let date_padded = format!("{day:02}/{month:02}/{yy:02}");
    let date_short = format!("{day}/{month}/{yy:02}");
    (time_24h, date_padded, date_short)
}

#[cfg(target_os = "windows")]
#[repr(C)]
#[derive(Default)]
struct WinSystemTime {
    w_year: u16,
    w_month: u16,
    w_day_of_week: u16,
    w_day: u16,
    w_hour: u16,
    w_minute: u16,
    w_second: u16,
    w_milliseconds: u16,
}

#[cfg(target_os = "windows")]
unsafe extern "system" {
    fn GetLocalTime(lp_system_time: *mut WinSystemTime);
}

/// Captures exact local wall-clock creation time (24h) and date.
pub fn current_local_timestamp_24h() -> (String, String, String) {
    #[cfg(target_os = "windows")]
    {
        let mut st = WinSystemTime::default();
        // SAFETY: `GetLocalTime` writes a initialized `SYSTEMTIME` struct in kernel32.
        unsafe {
            GetLocalTime(&mut st);
        }
        format_timestamp_24h(
            st.w_year,
            st.w_month,
            st.w_day,
            st.w_hour,
            st.w_minute,
            st.w_second,
        )
    }
    #[cfg(not(target_os = "windows"))]
    {
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let days = (secs / 86_400) as i64;
        let rem = secs % 86_400;
        let hour = (rem / 3_600) as u16;
        let minute = ((rem % 3_600) / 60) as u16;
        let second = (rem % 60) as u16;
        let (year, month, day) = civil_from_days(days);
        format_timestamp_24h(year as u16, month, day, hour, minute, second)
    }
}

#[cfg(not(target_os = "windows"))]
fn civil_from_days(z: i64) -> (i64, u16, u16) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u16;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u16;
    let year = y + i64::from(m <= 2);
    (year, m, d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_24_hour_clock_and_dates_accurately() {
        let (t, padded, short) = format_timestamp_24h(2026, 4, 9, 17, 5, 42);
        assert_eq!(t, "17:05:42");
        assert_eq!(padded, "09/04/26");
        assert_eq!(short, "9/4/26");
    }

    #[test]
    fn search_matches_across_name_type_time_date_material_and_flags() {
        let mut obj = CadSceneObject::with_timestamp(
            "Wing Surface A",
            CadObjectKind::Surface,
            0,
            "18:42:07".to_owned(),
            "04/12/26".to_owned(),
            "4/12/26".to_owned(),
        );
        obj.material_override = Some(CadMaterialKind::SculptClay);
        obj.visible = false;
        obj.selectable = false;

        assert!(obj.matches_query("", CadMaterialKind::Default));
        assert!(obj.matches_query("wing", CadMaterialKind::Default));
        assert!(obj.matches_query("surface 18:42", CadMaterialKind::Default));
        assert!(obj.matches_query("4/12/26", CadMaterialKind::Default));
        assert!(obj.matches_query("04/12/26", CadMaterialKind::Default));
        assert!(obj.matches_query("sculpt clay", CadMaterialKind::Default));
        assert!(obj.matches_query("hidden locked custom", CadMaterialKind::Default));
        assert!(!obj.matches_query("zebra", CadMaterialKind::Default));
        assert!(!obj.matches_query("cube", CadMaterialKind::Default));
    }

    #[test]
    fn overrides_and_reset_behave_predictably() {
        let mut obj = CadSceneObject::with_timestamp(
            "Cube",
            CadObjectKind::PackedSolid,
            0,
            "10:27:00".to_owned(),
            "04/12/26".to_owned(),
            "4/12/26".to_owned(),
        );
        assert!(!obj.has_any_override());
        assert_eq!(
            obj.effective_material(CadMaterialKind::BronzeGold),
            CadMaterialKind::BronzeGold
        );
        assert_eq!(obj.effective_edge_width(), DEFAULT_EDGE_WIDTH_PX);
        assert_eq!(obj.effective_vertex_radius(), DEFAULT_VERTEX_RADIUS_PX);

        obj.material_override = Some(CadMaterialKind::ZebraStripes);
        obj.edge_width_override = Some(3.25);
        obj.vertex_radius_override = Some(8.0);
        obj.edge_color_override = Some([255, 80, 0]);
        assert!(obj.has_any_override());
        assert_eq!(
            obj.effective_material(CadMaterialKind::BronzeGold),
            CadMaterialKind::ZebraStripes
        );
        assert_eq!(obj.effective_edge_width(), 3.25);
        assert_eq!(obj.effective_vertex_radius(), 8.0);

        obj.reset_overrides();
        assert!(!obj.has_any_override());
        assert_eq!(obj.effective_edge_width(), DEFAULT_EDGE_WIDTH_PX);
    }
}
