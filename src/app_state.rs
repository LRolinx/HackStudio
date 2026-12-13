use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AppState {
    pub last_graph_path: Option<PathBuf>,
    pub workspace_paths: Vec<PathBuf>,
    pub pointer_type: crate::base_scan::rescan::DataType,
}

impl AppState {
    pub fn load() -> Self {
        std::fs::read(Self::path())
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn record_workspaces(paths: Vec<PathBuf>, active: Option<PathBuf>) -> Result<(), String> {
        let mut state = Self::load();
        state.last_graph_path = active;
        state.workspace_paths = paths;
        state.save()
    }

    pub fn record_pointer_type(kind: crate::base_scan::rescan::DataType) -> Result<(), String> {
        let mut state = Self::load();
        state.pointer_type = kind;
        state.save()
    }

    fn save(&self) -> Result<(), String> {
        let path = Self::path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("创建配置目录失败：{error}"))?;
        }
        let bytes = serde_json::to_vec_pretty(self)
            .map_err(|error| format!("序列化应用状态失败：{error}"))?;
        std::fs::write(path, bytes).map_err(|error| format!("保存应用状态失败：{error}"))
    }

    fn path() -> PathBuf {
        std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")))
            .join("HackStudio")
            .join("app-state.json")
    }
}
