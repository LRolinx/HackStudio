use super::*;
use crate::kmauto::{
    model::{MatchMoveMode, MouseButton as KmButton, NodeKind as Kind},
    ui::Workspace,
};

pub(super) fn import_kmflow(path: &std::path::Path) -> Result<Graph, String> {
    let bytes = fs::read(path).map_err(|error| error.to_string())?;
    let legacy = serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
    Graph::from_kmauto(legacy)
}

pub(super) fn append_catalog(
    catalog: &mut Vec<(&'static str, &'static str, &'static str, NodeKind)>,
) {
    catalog.push((
        "自动化",
        "km-start",
        "自动化开始",
        NodeKind::KMAuto(Box::new(Kind::Start)),
    ));
    catalog.extend(Workspace::context_menu_choices().into_iter().filter_map(
        |(category, id, label, kind)| {
            if matches!(kind, Kind::Comment { .. }) {
                return None;
            }
            let category = if category == "流程" {
                "自动化"
            } else {
                category
            };
            Some((category, id, label, NodeKind::KMAuto(Box::new(kind))))
        },
    ));
}

pub(super) fn is_start(kind: &NodeKind) -> bool {
    matches!(kind, NodeKind::KMAuto(inner) if matches!(inner.as_ref(), Kind::Start))
}

pub(super) fn edit_property(kind: &mut Kind, text: String) -> bool {
    let before = kind.property_text();
    if before.as_deref() == Some(&text) {
        return true;
    }
    Workspace::edit_property(kind, text);
    kind.property_text() != before
}

pub(super) fn path(kind: &Kind) -> Option<&str> {
    match kind {
        Kind::ImageInput { path }
        | Kind::FindImage {
            template_path: path,
            ..
        } => Some(path),
        _ => None,
    }
}

pub(super) fn edit_path(kind: &mut Kind, text: String) -> bool {
    match kind {
        Kind::ImageInput { path }
        | Kind::FindImage {
            template_path: path,
            ..
        } => {
            *path = text.trim().to_owned();
            true
        }
        _ => false,
    }
}

fn cycle_option(kind: &mut Kind) {
    match kind {
        Kind::BooleanValue { value } => *value = !*value,
        Kind::MatchMoveSettings { mode, .. } => {
            *mode = match *mode {
                MatchMoveMode::Straight => MatchMoveMode::Curve,
                MatchMoveMode::Curve => MatchMoveMode::Straight,
            }
        }
        Kind::DragMouse { button, .. } => {
            *button = match *button {
                KmButton::Left => KmButton::Right,
                KmButton::Right => KmButton::Middle,
                KmButton::Middle => KmButton::Back,
                KmButton::Back => KmButton::Forward,
                KmButton::Forward => KmButton::Left,
            }
        }
        _ => {}
    }
}

impl Editor {
    fn open_automation_image(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(graph) = self.graph.kmauto_graph() else {
            return;
        };
        let workspace = cx.new(|cx| Workspace::new(window, cx));
        let result = workspace.update(cx, |workspace, cx| {
            workspace.begin_image_edit(graph, id, window, cx)
        });
        window.focus(&self.focus_handle, cx);
        if let Err(error) = result {
            self.status = error;
            cx.notify();
            return;
        }
        self.editing_field = None;
        self.drag = None;
        self.pending_connection = None;
        let subscription = cx.observe(&workspace, move |this, workspace, cx| {
            if let Some(result) = workspace.read(cx).image_edit_result(id) {
                if let Some(Node {
                    kind: NodeKind::KMAuto(kind),
                    ..
                }) = this.graph.node_mut(id)
                    && matches!(kind.as_ref(), Kind::ImageEdit { .. })
                    && **kind != result
                {
                    **kind = result;
                    this.sync_runtime_graph();
                    this.status = "图像编辑已应用".to_owned();
                }
                this.automation_image = None;
            }
            cx.notify();
        });
        self.automation_image = Some((workspace, subscription));
        cx.notify();
    }

    pub(super) fn automation_detail(
        &self,
        id: u64,
        kind: &Kind,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(6.0 * self.zoom))
            .min_w(px(0.0));
        if let Some(value) = kind.property_text() {
            body = body
                .child(
                    div()
                        .text_size(px(10.0))
                        .text_color(rgb(COLOR_MUTED))
                        .child(kind.property_hint()),
                )
                .child(self.text_field_row(id, NodeField::AutomationProperty, "参数", &value, cx));
        } else if path(kind).is_none() {
            body = body.child(
                div()
                    .text_size(px(11.0))
                    .text_color(rgb(COLOR_MUTED))
                    .child(kind.summary()),
            );
        }
        if let Some(path) = path(kind) {
            body = body
                .child(self.text_field_row(id, NodeField::AutomationPath, "图片", path, cx))
                .child(
                    button(format!("km-image-{id}"), "选择图片").on_click(cx.listener(
                        move |this, _, window, cx| {
                            let _dialog = crate::ui_dialog::DialogGuard::new();
                            if let Some(file) = rfd::FileDialog::new()
                                .set_parent(window)
                                .add_filter("图片", &["png", "jpg", "jpeg", "bmp", "webp"])
                                .pick_file()
                                && let Some(Node {
                                    kind: NodeKind::KMAuto(kind),
                                    ..
                                }) = this.graph.node_mut(id)
                            {
                                edit_path(kind, file.to_string_lossy().into_owned());
                                this.editing_field = None;
                                this.sync_runtime_graph();
                                cx.notify();
                            }
                        },
                    )),
                );
        }
        if matches!(kind, Kind::ImageEdit { .. }) {
            body = body.child(
                button(format!("km-edit-{id}"), "编辑图像").on_click(cx.listener(
                    move |this, _, window, cx| {
                        this.open_automation_image(id, window, cx);
                        cx.stop_propagation();
                    },
                )),
            );
        }
        let option = match kind {
            Kind::BooleanValue { value } => Some(if *value { "真" } else { "假" }),
            Kind::MatchMoveSettings { mode, .. } => Some(mode.label()),
            Kind::DragMouse { button, .. } => Some(button.label()),
            _ => None,
        };
        if let Some(label) = option {
            body = body.child(button(format!("km-mode-{id}"), label).on_click(cx.listener(
                move |this, _, _, cx| {
                    if let Some(Node {
                        kind: NodeKind::KMAuto(kind),
                        ..
                    }) = this.graph.node_mut(id)
                    {
                        cycle_option(kind);
                        this.sync_runtime_graph();
                        cx.notify();
                    }
                },
            )));
        }
        body.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn imported_workflow_can_add_normal_start_from_menu() {
        let catalog = Editor::node_menu_catalog();
        let mut graph = Graph::from_kmauto(crate::kmauto::model::Graph::new()).unwrap();
        let (_, _, _, start) = catalog.iter().find(|entry| entry.1 == "start").unwrap();
        graph.add_node(start.clone(), 0.0, 200.0);
        assert!(
            graph
                .nodes
                .iter()
                .any(|node| matches!(node.kind, NodeKind::Start))
        );
        assert!(graph.nodes.iter().any(|node| is_start(&node.kind)));
        graph.validate().unwrap();
    }

    #[test]
    fn automation_catalog_and_parameter_edits() {
        let mut catalog = Vec::new();
        append_catalog(&mut catalog);
        assert_eq!(catalog.iter().filter(|entry| is_start(&entry.3)).count(), 1);
        for (_, _, _, node) in &catalog {
            let _ = (node.inputs(), node.outputs());
            let data = serde_json::to_vec(node).unwrap();
            assert_eq!(serde_json::from_slice::<NodeKind>(&data).unwrap(), *node);
        }
        let mut kind = Kind::Wait { milliseconds: 100 };
        assert!(edit_property(&mut kind, "150".to_owned()));
        assert!(!edit_property(&mut kind, "abc".to_owned()));
        assert_eq!(kind, Kind::Wait { milliseconds: 150 });
        let mut image = Kind::FindImage {
            template_path: String::new(),
            threshold: 0.8,
        };
        assert!(edit_path(&mut image, "demo.png".to_owned()));
        assert_eq!(path(&image), Some("demo.png"));
        assert!(edit_property(&mut image, "0.95".to_owned()));
        assert_eq!(path(&image), Some("demo.png"));
    }
}
