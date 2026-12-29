use crate::snap::{DockEdge, MAX_SNAP_MARGIN_PT};
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

pub const MIN_REFRESH_SECS: u64 = 15;
pub const MAX_REFRESH_SECS: u64 = 3600;
pub const MIN_OPACITY: f32 = 0.65;
pub const MAX_OPACITY: f32 = 1.0;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub always_on_top: bool,
    pub compact_mode: bool,
    pub refresh_interval_secs: u64,
    pub demo_mode: bool,
    pub auto_demo_on_cli_error: bool,
    pub opacity: f32,
    pub agy_path: Option<String>,
    pub window_pos: Option<[f32; 2]>,
    pub window_size: Option<[f32; 2]>,
    pub dock_edge: DockEdge,
    pub edge_snap_enabled: bool,
    pub snap_margin: f32,
    pub rail_collapsed: bool,
    pub auto_rail_on_dock: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            always_on_top: true,
            compact_mode: false,
            refresh_interval_secs: 60,
            demo_mode: false,
            auto_demo_on_cli_error: true,
            opacity: 0.94,
            agy_path: None,
            window_pos: None,
            window_size: None,
            dock_edge: DockEdge::None,
            edge_snap_enabled: true,
            snap_margin: 0.0,
            rail_collapsed: false,
            auto_rail_on_dock: true,
        }
    }
}

impl AppConfig {
    pub fn sanitize(&mut self) {
        self.refresh_interval_secs = self
            .refresh_interval_secs
            .clamp(MIN_REFRESH_SECS, MAX_REFRESH_SECS);
        self.opacity = self.opacity.clamp(MIN_OPACITY, MAX_OPACITY);
        self.snap_margin = self.snap_margin.clamp(0.0, MAX_SNAP_MARGIN_PT);
        if let Some(ref p) = self.agy_path
            && p.trim().is_empty()
        {
            self.agy_path = None;
        }
    }

    pub fn config_path() -> Option<PathBuf> {
        let proj = ProjectDirs::from("", "", "ag-usage-widget")?;
        Some(proj.config_dir().join("config.json"))
    }

    pub fn load() -> Self {
        let Some(path) = Self::config_path() else {
            return Self::default();
        };
        let Ok(raw) = fs::read_to_string(&path) else {
            return Self::default();
        };
        let mut cfg: Self = serde_json::from_str(&raw).unwrap_or_default();
        cfg.sanitize();
        cfg
    }

    pub fn save(&self) {
        let Some(path) = Self::config_path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let mut copy = self.clone();
        copy.sanitize();
        if let Ok(json) = serde_json::to_string_pretty(&copy) {
            let _ = fs::write(&path, json);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_sanitize_clamp_bounds() {
        let mut cfg = AppConfig::default();
        assert!(cfg.always_on_top);
        assert_eq!(cfg.refresh_interval_secs, 60);
        assert!(cfg.auto_demo_on_cli_error);
        assert_eq!(cfg.dock_edge, DockEdge::None);
        assert!(cfg.edge_snap_enabled);
        assert!((cfg.snap_margin - 0.0).abs() < 1e-6);
        assert!(!cfg.rail_collapsed);
        assert!(cfg.auto_rail_on_dock);

        cfg.refresh_interval_secs = 2;
        cfg.opacity = 0.2;
        cfg.snap_margin = 99.0;
        cfg.agy_path = Some("   ".to_string());
        cfg.sanitize();

        assert_eq!(cfg.refresh_interval_secs, MIN_REFRESH_SECS);
        assert!((cfg.opacity - MIN_OPACITY).abs() < 1e-6);
        assert!((cfg.snap_margin - MAX_SNAP_MARGIN_PT).abs() < 1e-6);
        assert!(cfg.agy_path.is_none());
    }

    #[test]
    fn json_roundtrip_preserves_values() {
        let original = AppConfig {
            always_on_top: false,
            compact_mode: true,
            refresh_interval_secs: 120,
            demo_mode: true,
            auto_demo_on_cli_error: false,
            opacity: 0.88,
            agy_path: Some("C:\\custom\\agy.exe".to_string()),
            window_pos: Some([100.0, 200.0]),
            window_size: Some([340.0, 420.0]),
            dock_edge: DockEdge::Right,
            edge_snap_enabled: false,
            snap_margin: 8.0,
            rail_collapsed: true,
            auto_rail_on_dock: false,
        };

        let json = serde_json::to_string(&original).unwrap();
        let decoded: AppConfig = serde_json::from_str(&json).unwrap();
        assert_eq!(original, decoded);
    }
}
