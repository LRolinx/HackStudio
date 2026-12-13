use super::*;
use std::path::Path;

pub(crate) enum WorkspaceEvent {
    New,
    Open(PathBuf),
    ToggleLeft,
    Saved,
}
impl gpui::EventEmitter<WorkspaceEvent> for Editor {}

#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) struct WorkspaceFile {
    workspace_version: u32,
    #[serde(default)]
    note: String,
    graph: Graph,
}

impl WorkspaceFile {
    pub fn new(name: String) -> Self {
        let mut graph = Graph::new();
        graph.name = name;
        Self {
            workspace_version: 1,
            note: String::new(),
            graph,
        }
    }

    pub fn read(path: &Path) -> Result<Self, String> {
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if ext == "kmflow" {
            let mut graph = import_kmflow(path)?;
            graph.name = path
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            graph.validate()?;
            return Ok(Self {
                workspace_version: 1,
                note: String::new(),
                graph,
            });
        }
        let bytes = fs::read(path).map_err(|e| e.to_string())?;
        if ext == "hackspace" {
            let data: Self = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
            if data.workspace_version != 1 {
                return Err("工作区版本不支持".into());
            }
            data.graph.validate()?;
            Ok(data)
        } else {
            let graph: Graph = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
            graph.validate()?;
            Ok(Self {
                workspace_version: 1,
                note: String::new(),
                graph,
            })
        }
    }

    pub(super) fn split(self) -> (Graph, String) {
        (self.graph, self.note)
    }
}

impl Editor {
    pub(crate) fn workspace_name(&self) -> &str {
        &self.graph.name
    }
    pub(crate) fn set_workspace_name(&mut self, name: String, cx: &mut Context<Self>) {
        self.graph.name = name;
        cx.notify();
    }
    pub(crate) fn suspend_workspace(&mut self, cx: &mut Context<Self>) {
        self.stop_finder_sessions(cx);
        stop_runtime(&mut self.runtime);
        self.overlay.set_enabled(false);
        self.drag = None;
        self.space_held = false;
        self.pending_connection = None;
        self.palette_open = false;
        self.automation_choice = None;
        self.automation_previews
            .update(&self.graph, std::iter::empty(), cx);
        self.ai_job = None;
        self.ai_thinking = false;
        self.executed_nodes.clear();
        self.node_errors.clear();
        cx.notify();
    }
    pub(crate) fn activate_workspace(
        &mut self,
        left: bool,
        right: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.sidebar_visible = left;
        self.ai_panel_open = right;
        self.overlay.update_graph(&self.graph);
        self.focus_editor(window, cx);
        cx.notify();
    }
    pub(super) fn sidebar_width(&self) -> f32 {
        if self.sidebar_visible {
            SIDEBAR_WIDTH
        } else {
            0.0
        }
    }
    pub(super) fn canvas_position<P: HasPosition>(&self, event: &P) -> (f32, f32) {
        let position = event.position();
        (
            f32::from(position.x) - self.sidebar_width(),
            f32::from(position.y) - HEADER_HEIGHT,
        )
    }
    pub(super) fn new_graph(&mut self, cx: &mut Context<Self>) {
        cx.emit(WorkspaceEvent::New);
    }
    pub(super) fn open_graph(&self, window: &Window, cx: &mut Context<Self>) -> gpui::Task<()> {
        let dialog = rfd::AsyncFileDialog::new().set_parent(window).add_filter(
            "工作区及旧流程",
            &["hackspace", "hackflow", "kmflow", "json"],
        );
        cx.spawn(async move |this, cx| {
            let _guard = crate::ui_dialog::DialogGuard::new();
            if let Some(file) = dialog.pick_file().await {
                let _ = this.update(cx, |_, cx| {
                    cx.emit(WorkspaceEvent::Open(file.path().to_owned()))
                });
            }
        })
    }
    pub(crate) fn save_graph(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Task<bool> {
        if let Some(path) = self.current_path.clone().filter(|p| {
            p.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("hackspace"))
        }) {
            return gpui::Task::ready(self.write_workspace(path, cx));
        }
        let name = self
            .graph
            .name
            .replace(['\\', '/', ':', '*', '?', '"', '<', '>', '|'], "_");
        let dialog = rfd::AsyncFileDialog::new()
            .set_parent(window)
            .add_filter("HackStudio 工作区", &["hackspace"])
            .set_file_name(format!("{name}.hackspace"));
        cx.spawn(async move |this, cx| {
            let _guard = crate::ui_dialog::DialogGuard::new();
            let Some(file) = dialog.save_file().await else {
                return false;
            };
            this.update(cx, |this, cx| this.save_as(file.path().to_owned(), cx))
                .unwrap_or(false)
        })
    }
    fn save_as(&mut self, mut path: PathBuf, cx: &mut Context<Self>) -> bool {
        if !path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("hackspace"))
        {
            path.as_mut_os_string().push(".hackspace");
            if path.exists() {
                self.status = "工作区已存在，请更换名称".into();
                cx.notify();
                return false;
            }
        }
        if crate::app_state::AppState::load()
            .workspace_paths
            .iter()
            .any(|p| {
                p == &path
                    || (path.exists()
                        && path
                            .canonicalize()
                            .is_ok_and(|a| p.canonicalize().ok().as_ref() == Some(&a)))
            })
        {
            self.status = "该工作区已打开，请更换名称".into();
            cx.notify();
            return false;
        }
        self.write_workspace(path, cx)
    }
    fn write_workspace(&mut self, path: PathBuf, cx: &mut Context<Self>) -> bool {
        let data = WorkspaceFile {
            workspace_version: 1,
            note: self.note.clone(),
            graph: self.graph.clone(),
        };
        match serde_json::to_vec_pretty(&data)
            .map_err(|e| e.to_string())
            .and_then(|bytes| fs::write(&path, bytes).map_err(|e| e.to_string()))
        {
            Ok(()) => {
                self.saved_graph = Arc::new(data.graph);
                self.saved_note = data.note;
                self.current_path = Some(path);
                self.status = "工作区已保存".into();
                cx.emit(WorkspaceEvent::Saved);
                cx.notify();
                true
            }
            Err(e) => {
                self.status = format!("保存失败：{e}");
                cx.notify();
                false
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn workspace_round_trip_keeps_name_notes_and_graph() {
        let mut doc = WorkspaceFile::new("测试画布".into());
        doc.note = "第二轮".into();
        let bytes = serde_json::to_vec(&doc).unwrap();
        let loaded: WorkspaceFile = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(loaded.note, doc.note);
        assert_eq!(loaded.graph, doc.graph);
        assert!(serde_json::from_slice::<Graph>(&bytes).is_err());
    }
}
