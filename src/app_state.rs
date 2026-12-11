use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AppState {
    pub last_graph_path: Option<PathBuf>,
}

impl AppState {
    pub fn load() -> Self {
        std::fs::read(Self::path())
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    pub fn record_last_graph(path: &Path) -> Result<(), String> {
        let mut state = Self::load();
        state.last_graph_path = Some(path.to_path_buf());
        let path = Self::path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("创建配置目录失败：{error}"))?;
        }
        let bytes = serde_json::to_vec_pretty(&state)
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
