use super::*;

// One in-memory clipboard shared by all editor entities. Leave OS text alone.
struct NodeClipboard {
    sequence: u32,
    nodes: Vec<Node>,
    edges: Vec<Edge>,
}
impl gpui::Global for NodeClipboard {}

impl NodeClipboard {
    fn capture(graph: &Graph, selection: &HashSet<u64>) -> Self {
        let mut ids = selection.clone();
        for group in graph.nodes.iter().filter(|n| selection.contains(&n.id)) {
            if let NodeKind::Group { width, height, .. } = group.kind {
                for node in &graph.nodes {
                    let x = node.x + node.width() * 0.5;
                    let y = node.y + node.height() * 0.5;
                    if (group.x..=group.x + width).contains(&x)
                        && (group.y..=group.y + height).contains(&y)
                    {
                        ids.insert(node.id);
                    }
                }
            }
        }
        Self {
            sequence: unsafe {
                windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber()
            },
            nodes: graph
                .nodes
                .iter()
                .filter(|n| ids.contains(&n.id))
                .cloned()
                .collect(),
            edges: graph
                .edges
                .iter()
                .filter(|e| ids.contains(&e.from) && ids.contains(&e.to))
                .cloned()
                .collect(),
        }
    }

    fn paste(&self, graph: &mut Graph, anchor: (f32, f32)) -> Vec<u64> {
        let mut normal = graph
            .nodes
            .iter()
            .any(|n| matches!(n.kind, NodeKind::Start));
        let mut automatic = graph.nodes.iter().any(|n| automation::is_start(&n.kind));
        let nodes = self
            .nodes
            .iter()
            .filter(|n| {
                if matches!(n.kind, NodeKind::Start) {
                    return !std::mem::replace(&mut normal, true);
                }
                if automation::is_start(&n.kind) {
                    return !std::mem::replace(&mut automatic, true);
                }
                true
            })
            .collect::<Vec<_>>();
        let Some(first) = nodes.first() else {
            return vec![];
        };
        let left = nodes.iter().map(|n| n.x).fold(first.x, f32::min);
        let top = nodes.iter().map(|n| n.y).fold(first.y, f32::min);
        let mut dx = anchor.0 - left;
        let mut dy = anchor.1 - top;
        // Offset repeated pastes at the same pointer location.
        for _ in 0..graph.nodes.len() {
            if !graph
                .nodes
                .iter()
                .any(|n| (n.x - (first.x + dx)).abs() < 1. && (n.y - (first.y + dy)).abs() < 1.)
            {
                break;
            }
            dx += 24.;
            dy += 24.;
        }
        let mut remap = HashMap::new();
        let mut added = Vec::with_capacity(nodes.len());
        for node in nodes {
            let id = graph.add_node(node.kind.clone(), node.x + dx, node.y + dy);
            if let Some(copy) = graph.nodes.last_mut() {
                copy.automation_size = node.automation_size;
            }
            remap.insert(node.id, id);
            added.push(id);
        }
        graph.edges.extend(self.edges.iter().filter_map(|edge| {
            Some(Edge {
                from: *remap.get(&edge.from)?,
                to: *remap.get(&edge.to)?,
                ..edge.clone()
            })
        }));
        added
    }
}

impl Editor {
    pub(super) fn copy_nodes(&mut self, cx: &mut Context<Self>) {
        let data = NodeClipboard::capture(&self.graph, &self.selected_nodes);
        if data.nodes.is_empty() {
            self.status = "请先选择节点".into();
        } else {
            self.status = format!(
                "已复制 {} 个节点、{} 条连线",
                data.nodes.len(),
                data.edges.len()
            );
            cx.set_global(data);
        }
        cx.notify();
    }
    pub(super) fn paste_nodes(&mut self, window: &Window, cx: &mut Context<Self>) {
        // 在应用内复制节点后，系统剪贴板里遗留的旧图片不能抢占粘贴。
        let sequence =
            unsafe { windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber() };
        if cx
            .try_global::<NodeClipboard>()
            .is_none_or(|data| data.sequence != sequence)
            && let Some(item) = cx.read_from_clipboard()
        {
            match crate::kmauto::ui::clipboard_image_path(item) {
                Ok(Some(path)) => {
                    self.place_automation_image(path, true, window, cx);
                    return;
                }
                Err(error) => {
                    self.status = error;
                    cx.notify();
                    return;
                }
                Ok(None) => {}
            }
        }
        let Some(data) = cx.try_global::<NodeClipboard>() else {
            return;
        };
        let mouse = window.mouse_position();
        let x = f32::from(mouse.x) - self.sidebar_width();
        let y = f32::from(mouse.y) - HEADER_HEIGHT;
        let (w, h) = self.canvas_size;
        let (x, y) = if (0.0..w).contains(&x) && (0.0..h).contains(&y) {
            (x, y)
        } else {
            (w * 0.5, h * 0.5)
        };
        let anchor = ((x - self.pan_x) / self.zoom, (y - self.pan_y) / self.zoom);
        let added = data.paste(&mut self.graph, anchor);
        if added.is_empty() {
            self.status = "工作区已有对应的开始节点".into();
        } else {
            self.selected = added.first().copied();
            self.status = format!("已粘贴 {} 个节点", added.len());
            self.selected_nodes = added.into_iter().collect();
            self.pending_connection = None;
            self.selected_edge = None;
            self.editing_field = None;
            self.drag = None;
            self.overlay.update_graph(&self.graph);
            self.sync_runtime_graph();
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paste_in_same_and_other_workspace_remaps_only_internal_edges() {
        let mut graph = Graph::new();
        let a = graph.add_node(NodeKind::FlowDispatch { outputs: 2 }, 40., 50.);
        let b = graph.add_node(NodeKind::FlowDispatch { outputs: 2 }, 340., 70.);
        for (from, to) in [(1, a), (a, b)] {
            let output = graph.node(from).unwrap().kind.outputs()[0].name.to_string();
            graph.edges.push(Edge {
                from,
                to,
                output,
                input: "flow".into(),
            });
        }
        let data = NodeClipboard::capture(&graph, &HashSet::from([a, b]));
        assert_eq!(data.edges.len(), 1);
        let mut other = Graph::new();
        other.add_node(
            NodeKind::Comment {
                text: "existing".into(),
            },
            5.,
            5.,
        );
        for dst in [&mut graph, &mut other] {
            let ids = data.paste(dst, (100., 200.));
            let edge = dst.edges.last().unwrap();
            assert_eq!((edge.from, edge.to), (ids[0], ids[1]));
            assert_eq!(dst.node(ids[1]).unwrap().x, 400.);
            assert_eq!(dst.node(ids[1]).unwrap().y, 220.);
            let more = data.paste(dst, (100., 200.));
            assert_ne!(dst.node(more[0]).unwrap().x, 100.);
            dst.validate().unwrap();
        }
    }
    #[test]
    fn paste_group_includes_members_and_avoids_duplicate_start() {
        let mut graph = Graph::new();
        let group = graph.add_node(
            NodeKind::Group {
                width: 1200.,
                height: 800.,
                title: "test".into(),
                color: 0,
            },
            0.,
            0.,
        );
        graph.add_node(
            NodeKind::Comment {
                text: "inside".into(),
            },
            320.,
            300.,
        );
        graph.add_node(
            NodeKind::Comment {
                text: "outside".into(),
            },
            1600.,
            300.,
        );
        let data = NodeClipboard::capture(&graph, &HashSet::from([group]));
        assert_eq!(data.nodes.len(), 3);
        assert_eq!(data.paste(&mut graph, (300., 50.)).len(), 2);
    }
}
