use super::*;

#[derive(Clone, Copy)]
pub(super) enum FileAction {
    Image,
    Save,
    App,
}

impl FileAction {
    pub(super) fn for_kind(kind: &Kind) -> Option<Self> {
        match kind {
            Kind::SaveImage { .. } => Some(Self::Save),
            Kind::LaunchApp { .. } => Some(Self::App),
            Kind::ImageInput { .. } | Kind::ImageEdit { .. } | Kind::FindImage { .. } => {
                Some(Self::Image)
            }
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ImageTarget {
    Existing(u64),
    Insert(u64),
}

impl ImageTarget {
    // 仅沿模板输入回溯，不能误改场景来源、覆盖屏幕输入或跳过中间滤镜。
    pub(super) fn resolve(graph: &Graph, mut id: u64) -> Option<Self> {
        let mut visited = HashSet::new();
        while visited.insert(id) {
            let NodeKind::KMAuto(kind) = &graph.node(id)?.kind else {
                return None;
            };
            match kind.as_ref() {
                Kind::ImageInput { .. } => return Some(Self::Existing(id)),
                Kind::ScreenView => return None,
                _ if !kind.input_ports().contains(&"image") => return None,
                _ => {}
            }
            if let Some(edge) = graph
                .edges
                .iter()
                .find(|e| e.to == id && e.input == "image")
            {
                id = edge.from;
            } else if matches!(**kind, Kind::FindImage { .. }) {
                return Some(Self::Existing(id));
            } else {
                return Some(Self::Insert(id));
            }
        }
        None
    }

    pub(super) fn apply(self, graph: &mut Graph, path: String) {
        match self {
            Self::Existing(id) => {
                if let Some(Node {
                    kind: NodeKind::KMAuto(kind),
                    ..
                }) = graph.node_mut(id)
                {
                    edit_path(kind, path);
                }
            }
            Self::Insert(id) => {
                let Some(target) = graph.node(id) else { return };
                let kind = NodeKind::KMAuto(Box::new(Kind::ImageInput { path }));
                let x = target.x - node_width(&kind) - 80.;
                let mut y = target.y;
                for _ in 0..graph.nodes.len() {
                    if !graph.nodes.iter().any(|node| {
                        !matches!(node.kind, NodeKind::Group { .. })
                            && x < node.x + node.width()
                            && x + node_width(&kind) > node.x
                            && y < node.y + node.height()
                            && y + node_height(&kind) > node.y
                    }) {
                        break;
                    }
                    y += node_height(&kind) + 24.;
                }
                let from = graph.add_node(kind, x, y);
                graph.edges.push(Edge {
                    from,
                    output: "image".into(),
                    to: id,
                    input: "image".into(),
                });
            }
        }
    }
}

impl Editor {
    pub(super) fn choose_automation_file(
        &self,
        id: u64,
        action: FileAction,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let dialog = rfd::AsyncFileDialog::new().set_parent(window);
        cx.spawn(async move |this, cx| {
            let _guard = crate::ui_dialog::DialogGuard::new();
            let file = match action {
                FileAction::Image => {
                    dialog
                        .add_filter("图片", &["png", "jpg", "jpeg", "bmp", "gif", "webp"])
                        .pick_file()
                        .await
                }
                FileAction::Save => {
                    dialog
                        .add_filter("PNG 图片", &["png"])
                        .set_file_name("capture.png")
                        .save_file()
                        .await
                }
                FileAction::App => {
                    dialog
                        .add_filter("程序", &["exe", "bat", "cmd", "lnk"])
                        .pick_file()
                        .await
                }
            };
            let Some(file) = file else { return };
            let _ = this.update(cx, |this, cx| {
                let path = file.path();
                if matches!(action, FileAction::Image) {
                    let Some(target) = ImageTarget::resolve(&this.graph, id) else {
                        return;
                    };
                    target.apply(&mut this.graph, path.to_string_lossy().into_owned());
                } else if let Some(Node {
                    kind: NodeKind::KMAuto(kind),
                    ..
                }) = this.graph.node_mut(id)
                {
                    match (action, kind.as_mut()) {
                        (FileAction::Save, Kind::SaveImage { path: dest }) => {
                            *dest = path.with_extension("png").to_string_lossy().into_owned()
                        }
                        (FileAction::App, Kind::LaunchApp { path: dest, .. }) => {
                            *dest = path.to_string_lossy().into_owned()
                        }
                        _ => return,
                    }
                } else {
                    return;
                }
                this.select_node(id, cx);
                this.overlay.update_graph(&this.graph);
                this.sync_runtime_graph();
                this.status = "路径已更新".to_owned();
                cx.notify();
            });
        })
        .detach();
    }

    pub(in crate::editor) fn place_automation_image(
        &mut self,
        path: PathBuf,
        paste: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let pointer = window.mouse_position();
        let (w, h) = self.canvas_size;
        let mut pos = (
            f32::from(pointer.x) - self.sidebar_width(),
            f32::from(pointer.y) - HEADER_HEIGHT,
        );
        if !(0.0..w).contains(&pos.0) || !(0.0..h).contains(&pos.1) {
            pos = (w / 2., h / 2.);
        }
        let id = if paste {
            self.selected.filter(|_| self.selected_nodes.len() == 1)
        } else {
            self.node_at_canvas_point(pos)
        };
        self.pending_connection = None;
        let path = path.to_string_lossy().into_owned();
        if let Some(id) = id
            && let Some(target) = ImageTarget::resolve(&self.graph, id)
        {
            target.apply(&mut self.graph, path);
            self.select_node(id, cx);
            self.overlay.update_graph(&self.graph);
            self.sync_runtime_graph();
            self.status = "图片已更新".into();
        } else {
            self.add_node_at(
                NodeKind::KMAuto(Box::new(Kind::ImageInput { path })),
                pos,
                cx,
            );
        }
        cx.notify();
    }
}
