use crate::canvas_core::{self, CanvasViewport, PaintEdge as CorePaintEdge};
use crate::model::{
    Edge, Graph, NODE_DIVIDER_HEIGHT, NODE_HEADER_HEIGHT, NODE_PORT_ROW_HEIGHT, NODE_WIDTH, Node,
    NodeKind, ValueType, node_height, port_color,
};
use crate::overlay::SharedOverlay;
use crate::runtime::{RuntimeHandle, stop as stop_runtime};
use crate::shell::SIDEBAR_WIDTH;
use gpui::{
    AnyElement, AppContext, Bounds, Context, Entity, FocusHandle, Focusable, InteractiveElement,
    IntoElement, KeyDownEvent, KeyUpEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    ParentElement, PathBuilder, Pixels, Render, Role, ScrollWheelEvent, Styled, Subscription,
    Window, canvas, div, point, prelude::FluentBuilder, px, rgb,
};
use gpuikit::a11y::{A11y, Announce};
use gpuikit::elements::button::button;
use gpuikit::elements::input::input;
use gpuikit::input::bindings::SelectAll;
use gpuikit::input::{InputState, InputStateEvent};
use std::collections::HashSet;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

const HEADER_HEIGHT: f32 = 52.0;
const MIN_ZOOM: f32 = 0.18;
const MAX_ZOOM: f32 = 2.4;
const PORT_HIT_RADIUS: f32 = 28.0;
const COMPACT_ZOOM_THRESHOLD: f32 = 0.55;
const COLOR_BG: u32 = 0x0C1016;
const COLOR_PANEL: u32 = 0x141A23;
const COLOR_CARD: u32 = 0x1A222E;
const COLOR_BORDER: u32 = 0x2C3747;
const COLOR_TEXT: u32 = 0xE6ECF5;
const COLOR_MUTED: u32 = 0x8C98AA;
const COLOR_ACCENT: u32 = 0x79B8FF;

type PaintEdge = CorePaintEdge;

#[derive(Clone)]
enum DragMode {
    Pan {
        last_x: f32,
        last_y: f32,
    },
    MoveSelection {
        nodes: Vec<(u64, f32, f32)>,
        start_x: f32,
        start_y: f32,
    },
    Marquee {
        start_x: f32,
        start_y: f32,
        current_x: f32,
        current_y: f32,
        additive: bool,
        base_selection: HashSet<u64>,
    },
    Slider {
        id: u64,
        field: NodeField,
        left: f32,
        width: f32,
        minimum: f32,
        maximum: f32,
    },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum NodeField {
    ProcessName,
    ModuleName,
    ReadAddress,
    ReadOffsets,
    ReadSize,
    WriteAddress,
    WriteOffsets,
    WriteValue,
    BoxX,
    BoxY,
    BoxWidth,
    BoxHeight,
    CrosshairSize,
    Comment,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ColorTarget {
    Box,
    Crosshair,
}

#[derive(Clone, Copy)]
struct ColorPickerState {
    node_id: u64,
    target: ColorTarget,
    left: f32,
    top: f32,
}

pub struct Editor {
    graph: Graph,
    overlay: Arc<SharedOverlay>,
    current_path: Option<PathBuf>,
    selected: Option<u64>,
    selected_nodes: HashSet<u64>,
    selected_edge: Option<usize>,
    pending_connection: Option<(u64, String)>,
    pan_x: f32,
    pan_y: f32,
    zoom: f32,
    pointer: (f32, f32),
    canvas_size: (f32, f32),
    drag: Option<DragMode>,
    space_held: bool,
    palette_open: bool,
    palette_anchor: (f32, f32),
    status: String,
    property_input: Entity<InputState>,
    color_input: Entity<InputState>,
    _property_subscription: Subscription,
    editing_field: Option<(u64, NodeField)>,
    color_picker: Option<ColorPickerState>,
    focus_handle: FocusHandle,
    pending_initial_fit: bool,
    runtime: Option<RuntimeHandle>,
}

impl Editor {
    pub fn focus_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
    }

    pub fn new(overlay: Arc<SharedOverlay>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let graph = Graph::demo();
        overlay.update_graph(&graph);
        let property_input = cx.new(|cx| InputState::new_singleline(cx));
        let property_subscription =
            cx.subscribe(&property_input, |this, _, event: &InputStateEvent, cx| {
                if matches!(event, InputStateEvent::TextChanged) {
                    this.apply_editing_field(cx);
                }
            });
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);
        let mut editor = Self {
            graph,
            overlay,
            current_path: None,
            selected: Some(1),
            selected_nodes: [1].into_iter().collect(),
            selected_edge: None,
            pending_connection: None,
            pan_x: 40.0,
            pan_y: 40.0,
            zoom: 0.9,
            pointer: (0.0, 0.0),
            canvas_size: (1440.0, 840.0),
            drag: None,
            space_held: false,
            palette_open: false,
            palette_anchor: (320.0, 180.0),
            status: "就绪".to_owned(),
            property_input,
            color_input: cx.new(|cx| InputState::new_singleline(cx)),
            _property_subscription: property_subscription,
            editing_field: None,
            color_picker: None,
            focus_handle,
            pending_initial_fit: true,
            runtime: None,
        };
        editor.sync_property_input(cx);
        editor
    }

    fn sync_property_input(&mut self, _cx: &mut Context<Self>) -> bool {
        self.editing_field.is_some()
    }

    fn apply_editing_field(&mut self, cx: &mut Context<Self>) {
        let Some((id, field)) = self.editing_field else {
            return;
        };
        let text = self.property_input.read(cx).content().to_owned();
        let Some(node) = self.graph.node_mut(id) else {
            return;
        };
        let valid = match (&mut node.kind, field) {
            (NodeKind::Process { name }, NodeField::ProcessName) => {
                *name = text.trim().to_owned();
                true
            }
            (NodeKind::Module { module }, NodeField::ModuleName) => {
                *module = text.trim().to_owned();
                true
            }
            (NodeKind::ReadMemory { address, .. }, NodeField::ReadAddress) => {
                if let Some(value) = parse_u64(&text) {
                    *address = value;
                    true
                } else {
                    false
                }
            }
            (NodeKind::ReadMemory { offsets, .. }, NodeField::ReadOffsets) => {
                *offsets = text.trim().to_owned();
                true
            }
            (NodeKind::ReadMemory { size, .. }, NodeField::ReadSize) => {
                if let Ok(value) = text.trim().parse::<u32>() {
                    *size = value.clamp(1, 4096);
                    true
                } else {
                    false
                }
            }
            (NodeKind::WriteMemory { address, .. }, NodeField::WriteAddress) => {
                if let Some(value) = parse_u64(&text) {
                    *address = value;
                    true
                } else {
                    false
                }
            }
            (NodeKind::WriteMemory { offsets, .. }, NodeField::WriteOffsets) => {
                *offsets = text.trim().to_owned();
                true
            }
            (NodeKind::WriteMemory { value, .. }, NodeField::WriteValue) => {
                *value = text.trim().to_owned();
                true
            }
            (NodeKind::BoxOverlay { x, .. }, NodeField::BoxX) => {
                set_f32_field(&text, 0.0, 100.0, x)
            }
            (NodeKind::BoxOverlay { y, .. }, NodeField::BoxY) => {
                set_f32_field(&text, 0.0, 100.0, y)
            }
            (NodeKind::BoxOverlay { width, .. }, NodeField::BoxWidth) => {
                set_f32_field(&text, 0.1, 100.0, width)
            }
            (NodeKind::BoxOverlay { height, .. }, NodeField::BoxHeight) => {
                set_f32_field(&text, 0.1, 100.0, height)
            }
            (NodeKind::Crosshair { size, .. }, NodeField::CrosshairSize) => {
                set_f32_field(&text, 2.0, 400.0, size)
            }
            (NodeKind::Comment { text: comment }, NodeField::Comment) => {
                *comment = text;
                true
            }
            _ => false,
        };
        if valid {
            self.overlay.update_graph(&self.graph);
            self.status = "参数已更新".to_owned();
        } else {
            self.status = "参数无效".to_owned();
        }
        cx.notify();
    }

    fn begin_field_edit(
        &mut self,
        id: u64,
        field: NodeField,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select_node(id, cx);
        self.editing_field = Some((id, field));
        let value = self.field_value(id, field);
        self.property_input.update(cx, |input, cx| {
            input.set_content_silent(value, cx);
        });
        let property_input = self.property_input.clone();
        window.on_next_frame(move |window, cx| {
            property_input.update(cx, |input, cx| {
                input.focus_handle(cx).focus(window, cx);
                input.select_all(&SelectAll, window, cx);
            });
        });
        cx.notify();
    }

    fn field_value(&self, id: u64, field: NodeField) -> String {
        let Some(node) = self.graph.node(id) else {
            return String::new();
        };
        match (&node.kind, field) {
            (NodeKind::Process { name }, NodeField::ProcessName) => name.clone(),
            (NodeKind::Module { module }, NodeField::ModuleName) => module.clone(),
            (NodeKind::ReadMemory { address, .. }, NodeField::ReadAddress) => {
                format!("0x{address:X}")
            }
            (NodeKind::ReadMemory { offsets, .. }, NodeField::ReadOffsets) => offsets.clone(),
            (NodeKind::ReadMemory { size, .. }, NodeField::ReadSize) => size.to_string(),
            (NodeKind::WriteMemory { address, .. }, NodeField::WriteAddress) => {
                format!("0x{address:X}")
            }
            (NodeKind::WriteMemory { offsets, .. }, NodeField::WriteOffsets) => offsets.clone(),
            (NodeKind::WriteMemory { value, .. }, NodeField::WriteValue) => value.clone(),
            (NodeKind::BoxOverlay { x, .. }, NodeField::BoxX) => format!("{x:.1}"),
            (NodeKind::BoxOverlay { y, .. }, NodeField::BoxY) => format!("{y:.1}"),
            (NodeKind::BoxOverlay { width, .. }, NodeField::BoxWidth) => format!("{width:.1}"),
            (NodeKind::BoxOverlay { height, .. }, NodeField::BoxHeight) => format!("{height:.1}"),
            (NodeKind::Crosshair { size, .. }, NodeField::CrosshairSize) => format!("{size:.0}"),
            (NodeKind::Comment { text }, NodeField::Comment) => text.clone(),
            _ => String::new(),
        }
    }

    fn set_numeric_field(&mut self, id: u64, field: NodeField, value: f32) {
        let Some(node) = self.graph.node_mut(id) else {
            return;
        };
        match (&mut node.kind, field) {
            (NodeKind::ReadMemory { size, .. }, NodeField::ReadSize) => {
                *size = value.round().clamp(1.0, 4096.0) as u32;
            }
            (NodeKind::BoxOverlay { x, .. }, NodeField::BoxX) => {
                *x = value.clamp(0.0, 100.0);
            }
            (NodeKind::BoxOverlay { y, .. }, NodeField::BoxY) => {
                *y = value.clamp(0.0, 100.0);
            }
            (NodeKind::BoxOverlay { width, .. }, NodeField::BoxWidth) => {
                *width = value.clamp(0.1, 100.0);
            }
            (NodeKind::BoxOverlay { height, .. }, NodeField::BoxHeight) => {
                *height = value.clamp(0.1, 100.0);
            }
            (NodeKind::Crosshair { size, .. }, NodeField::CrosshairSize) => {
                *size = value.clamp(2.0, 400.0);
            }
            _ => {}
        }
    }

    fn select_node(&mut self, id: u64, cx: &mut Context<Self>) {
        self.selected = Some(id);
        self.selected_nodes.clear();
        self.selected_nodes.insert(id);
        self.selected_edge = None;
        self.palette_open = false;
        self.color_picker = None;
        self.editing_field = None;
        self.sync_property_input(cx);
        cx.notify();
    }

    fn delete_selected(&mut self, cx: &mut Context<Self>) {
        if let Some(edge_index) = self.selected_edge.take() {
            if edge_index < self.graph.edges.len() {
                self.graph.edges.remove(edge_index);
                self.status = "连线已删除".to_owned();
            }
            cx.notify();
            return;
        }
        if !self.selected_nodes.is_empty() {
            let selected = self.selected_nodes.clone();
            let mut removed = false;
            for id in selected {
                removed |= self.graph.remove_node(id);
            }
            if removed {
                self.selected_nodes.clear();
                self.selected = None;
                self.overlay.update_graph(&self.graph);
                self.status = "节点已删除".to_owned();
            }
            cx.notify();
            return;
        }
        let Some(id) = self.selected else {
            return;
        };
        if self.graph.remove_node(id) {
            self.selected = None;
            self.selected_nodes.clear();
            self.overlay.update_graph(&self.graph);
            self.status = "节点已删除".to_owned();
        }
        cx.notify();
    }

    fn add_node_at(&mut self, kind: NodeKind, position: (f32, f32), cx: &mut Context<Self>) {
        let world = (
            (position.0 - self.pan_x) / self.zoom - NODE_WIDTH / 2.0,
            (position.1 - self.pan_y) / self.zoom - 50.0,
        );
        let id = self.graph.add_node(kind, world.0, world.1);
        self.selected = Some(id);
        self.selected_nodes.clear();
        self.selected_nodes.insert(id);
        self.selected_edge = None;
        self.palette_open = false;
        self.overlay.update_graph(&self.graph);
        self.sync_property_input(cx);
        self.status = "节点已添加".to_owned();
        cx.notify();
    }

    fn add_node_from_palette(&mut self, kind: NodeKind, cx: &mut Context<Self>) {
        let anchor = self.palette_anchor;
        self.add_node_at(kind, anchor, cx);
    }

    fn complete_connection(&mut self, target: (u64, String), cx: &mut Context<Self>) {
        let Some((from, output)) = self.pending_connection.take() else {
            return;
        };
        if from == target.0 {
            self.status = "不能连接同一节点".to_owned();
            cx.notify();
            return;
        }
        let Some(output_port) = self.graph.node(from).and_then(|node| {
            node.kind
                .outputs()
                .into_iter()
                .find(|port| port.name == output)
        }) else {
            return;
        };
        let Some(input_port) = self.graph.node(target.0).and_then(|node| {
            node.kind
                .inputs()
                .into_iter()
                .find(|port| port.name == target.1)
        }) else {
            return;
        };
        if output_port.kind != input_port.kind {
            self.status = "端口类型不匹配".to_owned();
            cx.notify();
            return;
        }
        self.graph.edges.retain(|edge| {
            !(edge.from == from && edge.output == output)
                && !(edge.to == target.0 && edge.input == target.1)
        });
        self.graph.edges.push(Edge {
            from,
            output,
            to: target.0,
            input: target.1,
        });
        self.selected = Some(target.0);
        self.selected_edge = None;
        self.sync_property_input(cx);
        self.status = "连线已建立".to_owned();
        cx.notify();
    }

    fn connection_target(&self) -> Option<(u64, String)> {
        let (from, output) = self.pending_connection.as_ref()?;
        let output_kind = self
            .graph
            .node(*from)?
            .kind
            .outputs()
            .into_iter()
            .find(|port| port.name == output)?
            .kind;
        let mut best = None;
        let mut best_distance = PORT_HIT_RADIUS * PORT_HIT_RADIUS;
        for node in &self.graph.nodes {
            for (index, port) in node.kind.inputs().into_iter().enumerate() {
                if port.kind != output_kind {
                    continue;
                }
                let (x, y) = self.port_screen_position(node, index, false);
                let distance = (self.pointer.0 - x).powi(2) + (self.pointer.1 - y).powi(2);
                if distance < best_distance {
                    best_distance = distance;
                    best = Some((node.id, port.name.to_owned()));
                }
            }
        }
        best
    }

    fn port_screen_position(&self, node: &Node, index: usize, output: bool) -> (f32, f32) {
        let local_x = if output { NODE_WIDTH - 18.0 } else { 12.0 };
        let local_y =
            NODE_HEADER_HEIGHT + NODE_DIVIDER_HEIGHT + NODE_PORT_ROW_HEIGHT * (index as f32 + 0.5);
        (
            self.pan_x + (node.x + local_x) * self.zoom,
            self.pan_y + (node.y + local_y) * self.zoom,
        )
    }

    fn edge_at(&self, pointer: (f32, f32)) -> Option<usize> {
        self.graph
            .edges
            .iter()
            .enumerate()
            .filter_map(|(index, edge)| {
                let from = self.graph.node(edge.from)?;
                let to = self.graph.node(edge.to)?;
                let output_index = from
                    .kind
                    .outputs()
                    .iter()
                    .position(|port| port.name == edge.output)?;
                let input_index = to
                    .kind
                    .inputs()
                    .iter()
                    .position(|port| port.name == edge.input)?;
                let start = self.port_screen_position(from, output_index, true);
                let end = self.port_screen_position(to, input_index, false);
                let (control_a, control_b) = canvas_core::wire_controls(start, end);
                let distance =
                    cubic_wire_distance_squared(pointer, start, control_a, control_b, end);
                (distance <= 12.0_f32.powi(2)).then_some((index, distance))
            })
            .min_by(|left, right| left.1.total_cmp(&right.1))
            .map(|(index, _)| index)
    }

    fn fit_graph(&mut self, width: f32, height: f32) {
        let Some(first) = self.graph.nodes.first() else {
            return;
        };
        let mut min_x = first.x;
        let mut min_y = first.y;
        let mut max_x = first.x + NODE_WIDTH;
        let mut max_y = first.y + node_height(&first.kind);
        for node in self.graph.nodes.iter().skip(1) {
            min_x = min_x.min(node.x);
            min_y = min_y.min(node.y);
            max_x = max_x.max(node.x + NODE_WIDTH);
            max_y = max_y.max(node.y + node_height(&node.kind));
        }
        let graph_width = (max_x - min_x).max(1.0);
        let graph_height = (max_y - min_y).max(1.0);
        let margin = 70.0;
        self.zoom = ((width - margin * 2.0) / graph_width)
            .min((height - margin * 2.0) / graph_height)
            .clamp(MIN_ZOOM, 1.4);
        self.pan_x = (width - graph_width * self.zoom) / 2.0 - min_x * self.zoom;
        self.pan_y = (height - graph_height * self.zoom) / 2.0 - min_y * self.zoom;
    }

    fn zoom_to(&mut self, next_zoom: f32, anchor_x: f32, anchor_y: f32) {
        let next_zoom = next_zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        let (zoom, pan_x, pan_y) = CanvasViewport {
            pan_x: self.pan_x,
            pan_y: self.pan_y,
            zoom: self.zoom,
        }
        .zoom_at(next_zoom, anchor_x, anchor_y);
        self.zoom = zoom;
        self.pan_x = pan_x;
        self.pan_y = pan_y;
    }

    fn new_graph(&mut self, cx: &mut Context<Self>) {
        stop_runtime(&mut self.runtime);
        self.graph = Graph::new();
        self.current_path = None;
        self.selected = Some(1);
        self.selected_edge = None;
        self.pending_connection = None;
        self.overlay.update_graph(&self.graph);
        self.pending_initial_fit = true;
        self.sync_property_input(cx);
        self.status = "已新建流程".to_owned();
        cx.notify();
    }

    fn save_graph(&mut self, cx: &mut Context<Self>) {
        let path = if let Some(path) = self.current_path.clone() {
            Some(path)
        } else {
            rfd::FileDialog::new()
                .add_filter("Hack Canvas", &["hackflow", "json"])
                .set_file_name("hackflow.hackflow")
                .save_file()
        };
        let Some(path) = path else {
            return;
        };
        match serde_json::to_vec_pretty(&self.graph)
            .map_err(|error| error.to_string())
            .and_then(|bytes| fs::write(&path, bytes).map_err(|error| error.to_string()))
        {
            Ok(()) => {
                self.current_path = Some(path);
                self.status = "流程已保存".to_owned();
            }
            Err(error) => self.status = format!("保存失败：{error}"),
        }
        cx.notify();
    }

    fn open_graph(&mut self, cx: &mut Context<Self>) {
        stop_runtime(&mut self.runtime);
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Hack Canvas", &["hackflow", "json"])
            .pick_file()
        else {
            return;
        };
        let graph = fs::read(&path)
            .map_err(|error| error.to_string())
            .and_then(|bytes| {
                serde_json::from_slice::<Graph>(&bytes).map_err(|error| error.to_string())
            })
            .and_then(|graph| graph.validate().map(|_| graph));
        match graph {
            Ok(graph) => {
                self.graph = graph;
                self.current_path = Some(path);
                self.selected = self.graph.nodes.first().map(|node| node.id);
                self.selected_edge = None;
                self.pending_connection = None;
                self.overlay.update_graph(&self.graph);
                self.pending_initial_fit = true;
                self.sync_property_input(cx);
                self.status = "流程已打开".to_owned();
            }
            Err(error) => self.status = format!("打开失败：{error}"),
        }
        cx.notify();
    }

    fn toggle_runtime(&mut self, cx: &mut Context<Self>) {
        if let Some(runtime) = self.runtime.take() {
            let mut runtime = runtime;
            runtime.stop();
            self.status = "流程已停止".to_owned();
            self.overlay.update_graph(&self.graph);
            cx.notify();
            return;
        }
        if let Err(error) = self.graph.validate() {
            self.status = error;
            cx.notify();
            return;
        }
        self.runtime = Some(RuntimeHandle::start(
            self.graph.clone(),
            self.overlay.clone(),
        ));
        self.status = "流程运行中".to_owned();
        self.watch_runtime(cx);
        cx.notify();
    }

    fn watch_runtime(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            loop {
                executor.timer(std::time::Duration::from_millis(100)).await;
                let keep_watching = this
                    .update(cx, |this, cx| {
                        let Some(runtime) = this.runtime.as_ref() else {
                            return false;
                        };
                        if runtime.is_running() {
                            return true;
                        }
                        let status = runtime.status();
                        this.runtime = None;
                        this.status = status;
                        this.overlay.update_graph(&this.graph);
                        cx.notify();
                        false
                    })
                    .unwrap_or(false);
                if !keep_watching {
                    break;
                }
            }
        })
        .detach();
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.to_ascii_lowercase();
        let command = event.keystroke.modifiers.control || event.keystroke.modifiers.platform;
        if key == "space" {
            self.space_held = true;
            return;
        }
        if command && key == "s" {
            self.save_graph(cx);
            cx.stop_propagation();
            return;
        }
        if command && key == "o" {
            self.open_graph(cx);
            cx.stop_propagation();
            return;
        }
        if command && key == "0" {
            self.fit_graph(self.canvas_size.0, self.canvas_size.1);
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if key == "delete" || key == "backspace" {
            self.delete_selected(cx);
            cx.stop_propagation();
            return;
        }
        if key == "f" {
            self.fit_graph(self.canvas_size.0, self.canvas_size.1);
            cx.notify();
            return;
        }
        if key == "escape" {
            self.pending_connection = None;
            self.palette_open = false;
            self.color_picker = None;
            self.editing_field = None;
            self.drag = None;
            cx.notify();
            return;
        }
        if key == "enter" && self.editing_field.is_some() {
            self.editing_field = None;
            window.focus(&self.focus_handle, cx);
            cx.stop_propagation();
        }
    }

    fn render_canvas(&mut self, width: f32, height: f32, cx: &mut Context<Self>) -> AnyElement {
        self.canvas_size = (width, height);
        if self.pending_initial_fit && width > 200.0 {
            self.fit_graph(width, height);
            self.pending_initial_fit = false;
        }

        let nodes_by_id = self
            .graph
            .nodes
            .iter()
            .map(|node| (node.id, node))
            .collect::<std::collections::HashMap<_, _>>();
        let edges = prepare_edges(
            &self.graph,
            &nodes_by_id,
            self.selected_edge,
            self.pan_x,
            self.pan_y,
            self.zoom,
            width,
            height,
        );
        let pending_start = self.pending_connection.as_ref().and_then(|(id, output)| {
            let node = nodes_by_id.get(id)?;
            let index = node
                .kind
                .outputs()
                .iter()
                .position(|port| port.name == output)?;
            Some(self.port_screen_position(node, index, true))
        });
        let pending_end = self
            .connection_target()
            .and_then(|(id, input)| {
                let node = nodes_by_id.get(&id)?;
                let index = node
                    .kind
                    .inputs()
                    .iter()
                    .position(|port| port.name == input)?;
                Some(self.port_screen_position(node, index, false))
            })
            .unwrap_or(self.pointer);
        let pan_x = self.pan_x;
        let pan_y = self.pan_y;
        let zoom = self.zoom;
        let painter = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                paint_grid(bounds, pan_x, pan_y, zoom, window);
                paint_edges(bounds, &edges, window);
                if let Some(start) = pending_start {
                    paint_pending_wire(bounds, start, pending_end, window);
                }
            },
        )
        .size_full();

        let mut canvas_layer = div()
            .id("infinite-canvas")
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(rgb(COLOR_BG))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                let pointer = canvas_position(event);
                this.pointer = pointer;
                if let Some(drag) = this.drag.clone() {
                    match drag {
                        DragMode::Pan { last_x, last_y } => {
                            this.pan_x += pointer.0 - last_x;
                            this.pan_y += pointer.1 - last_y;
                            this.drag = Some(DragMode::Pan {
                                last_x: pointer.0,
                                last_y: pointer.1,
                            });
                        }
                        DragMode::MoveSelection {
                            nodes,
                            start_x,
                            start_y,
                        } => {
                            for (id, node_x, node_y) in nodes {
                                if let Some(node) = this.graph.node_mut(id) {
                                    node.x = node_x + (pointer.0 - start_x) / this.zoom;
                                    node.y = node_y + (pointer.1 - start_y) / this.zoom;
                                }
                            }
                        }
                        DragMode::Marquee {
                            start_x,
                            start_y,
                            additive,
                            base_selection,
                            ..
                        } => {
                            this.drag = Some(DragMode::Marquee {
                                start_x,
                                start_y,
                                current_x: pointer.0,
                                current_y: pointer.1,
                                additive,
                                base_selection,
                            });
                        }
                        DragMode::Slider {
                            id,
                            field,
                            left,
                            width,
                            minimum,
                            maximum,
                        } => {
                            let ratio = ((pointer.0 - left) / width).clamp(0.0, 1.0);
                            this.set_numeric_field(
                                id,
                                field,
                                minimum + ratio * (maximum - minimum),
                            );
                            this.overlay.update_graph(&this.graph);
                        }
                    }
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    let pointer = canvas_position(event);
                    this.pointer = pointer;
                    this.palette_open = false;
                    this.color_picker = None;
                    this.editing_field = None;
                    if this.space_held {
                        this.drag = Some(DragMode::Pan {
                            last_x: pointer.0,
                            last_y: pointer.1,
                        });
                    } else if let Some(index) = this.edge_at(pointer) {
                        this.selected_edge = Some(index);
                        this.selected = None;
                        this.selected_nodes.clear();
                        this.sync_property_input(cx);
                    } else {
                        let additive = event.modifiers.shift
                            || event.modifiers.control
                            || event.modifiers.platform;
                        if !additive {
                            this.selected = None;
                            this.selected_nodes.clear();
                        }
                        this.selected_edge = None;
                        this.pending_connection = None;
                        this.drag = Some(DragMode::Marquee {
                            start_x: pointer.0,
                            start_y: pointer.1,
                            current_x: pointer.0,
                            current_y: pointer.1,
                            additive,
                            base_selection: this.selected_nodes.clone(),
                        });
                        this.sync_property_input(cx);
                    }
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    let pointer = canvas_position(event);
                    this.pointer = pointer;
                    this.drag = Some(DragMode::Pan {
                        last_x: pointer.0,
                        last_y: pointer.1,
                    });
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    let pointer = canvas_position(event);
                    this.pointer = pointer;
                    this.palette_anchor = pointer;
                    this.palette_open = true;
                    cx.notify();
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if let Some(DragMode::Marquee {
                        start_x,
                        start_y,
                        current_x,
                        current_y,
                        additive,
                        base_selection,
                    }) = this.drag.take()
                    {
                        let left = start_x.min(current_x);
                        let right = start_x.max(current_x);
                        let top = start_y.min(current_y);
                        let bottom = start_y.max(current_y);
                        let mut selection = if additive {
                            base_selection
                        } else {
                            HashSet::new()
                        };
                        let mut active = None;
                        for node in &this.graph.nodes {
                            let node_left = this.pan_x + node.x * this.zoom;
                            let node_top = this.pan_y + node.y * this.zoom;
                            let node_right = node_left + NODE_WIDTH * this.zoom;
                            let node_bottom = node_top + node_height(&node.kind) * this.zoom;
                            let node_rect = (
                                node_left,
                                node_top,
                                node_right - node_left,
                                node_bottom - node_top,
                            );
                            let marquee_rect = (left, top, right - left, bottom - top);
                            if canvas_core::intersects(node_rect, marquee_rect) {
                                selection.insert(node.id);
                                active = Some(node.id);
                            }
                        }
                        this.selected_nodes = selection;
                        this.selected = active;
                    }
                    if let Some(target) = this.connection_target() {
                        this.complete_connection(target, cx);
                    } else if this.pending_connection.take().is_some() {
                        this.status = "连线已取消".to_owned();
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Middle,
                cx.listener(|this, _, _, cx| {
                    this.drag = None;
                    cx.notify();
                }),
            )
            .on_scroll_wheel(cx.listener(|this, event: &ScrollWheelEvent, _, cx| {
                let delta = event.delta.pixel_delta(px(18.0));
                if event.modifiers.shift {
                    this.pan_x += f32::from(delta.x);
                    this.pan_y += f32::from(delta.y);
                } else if delta.y != px(0.0) {
                    let pointer = canvas_position(event);
                    this.zoom_to(
                        this.zoom * 1.1_f32.powf(f32::from(delta.y) / 54.0),
                        pointer.0,
                        pointer.1,
                    );
                }
                cx.notify();
            }))
            .child(painter);

        let margin = 220.0;
        let mut visible_nodes = Vec::new();
        for node in &self.graph.nodes {
            let left = self.pan_x + node.x * self.zoom;
            let top = self.pan_y + node.y * self.zoom;
            let node_width = NODE_WIDTH * self.zoom;
            let node_height = node_height(&node.kind) * self.zoom;
            if left + node_width < -margin
                || left > width + margin
                || top + node_height < -margin
                || top > height + margin
            {
                continue;
            }
            visible_nodes.push((node, left, top, node_width, node_height));
        }
        for (node, left, top, node_width, node_height) in &visible_nodes {
            canvas_layer = canvas_layer.child(
                div()
                    .absolute()
                    .left(px(*left + 2.0))
                    .top(px(*top + 6.0))
                    .w(px(*node_width))
                    .h(px(*node_height))
                    .rounded(px(14.0))
                    .bg(rgb(0x05070B).opacity(0.42))
                    .into_any_element(),
            );
            if self.selected_nodes.contains(&node.id) {
                canvas_layer = canvas_layer.child(
                    div()
                        .absolute()
                        .left(px(*left - 3.5))
                        .top(px(*top - 3.5))
                        .w(px(*node_width + 7.0))
                        .h(px(*node_height + 7.0))
                        .rounded(px(15.0))
                        .border_2()
                        .border_color(rgb(COLOR_ACCENT).opacity(0.22))
                        .into_any_element(),
                );
            }
        }
        for (node, _, _, _, _) in visible_nodes {
            canvas_layer = canvas_layer.child(if self.zoom < COMPACT_ZOOM_THRESHOLD {
                self.render_node_compact(node, cx)
            } else {
                self.render_node(node, cx)
            });
        }
        if let Some(DragMode::Marquee {
            start_x,
            start_y,
            current_x,
            current_y,
            ..
        }) = &self.drag
        {
            canvas_layer = canvas_layer.child(
                div()
                    .absolute()
                    .left(px(start_x.min(*current_x)))
                    .top(px(start_y.min(*current_y)))
                    .w(px((current_x - start_x).abs().max(1.0)))
                    .h(px((current_y - start_y).abs().max(1.0)))
                    .border_1()
                    .border_color(rgb(COLOR_ACCENT))
                    .bg(rgb(COLOR_ACCENT).opacity(0.12)),
            );
        }

        if self.palette_open {
            canvas_layer = canvas_layer.child(self.render_palette(cx));
        }
        if self.color_picker.is_some() {
            canvas_layer = canvas_layer.child(self.render_color_picker(cx));
        }
        canvas_layer = canvas_layer.child(self.render_minimap(width, height));
        canvas_layer
            .child(
                div()
                    .absolute()
                    .left(px(14.0))
                    .bottom(px(10.0))
                    .flex()
                    .items_center()
                    .gap(px(10.0))
                    .text_size(px(11.0))
                    .text_color(rgb(COLOR_MUTED))
                    .child(format!(
                        "{:.0}%  ·  {} 节点  ·  {}",
                        self.zoom * 100.0,
                        self.graph.nodes.len(),
                        self.status
                    )),
            )
            .into_any_element()
    }

    fn render_node(&self, node: &Node, cx: &mut Context<Self>) -> AnyElement {
        let id = node.id;
        let zoom = self.zoom;
        let left = self.pan_x + node.x * zoom;
        let top = self.pan_y + node.y * zoom;
        let width = NODE_WIDTH * zoom;
        let height = node_height(&node.kind) * zoom;
        let selected = self.selected_nodes.contains(&id);
        let border = if selected {
            rgb(COLOR_ACCENT)
        } else {
            rgb(COLOR_BORDER)
        };
        let connection_target = self.connection_target();
        let pending_type = self
            .pending_connection
            .as_ref()
            .and_then(|(source, output)| {
                self.graph
                    .node(*source)
                    .and_then(|node| {
                        node.kind
                            .outputs()
                            .into_iter()
                            .find(|port| port.name == output)
                    })
                    .map(|port| port.kind)
            });
        let port_rows = node.kind.inputs().len().max(node.kind.outputs().len());
        let mut card = div()
            .id(format!("node-{id}"))
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(width))
            .h(px(height))
            .rounded(px(10.0))
            .border_1()
            .border_color(border)
            .bg(rgb(COLOR_CARD))
            .overflow_hidden()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    let pointer = canvas_position(event);
                    this.pointer = pointer;
                    if this.space_held {
                        this.drag = Some(DragMode::Pan {
                            last_x: pointer.0,
                            last_y: pointer.1,
                        });
                        cx.stop_propagation();
                        return;
                    }
                    let additive = event.modifiers.shift
                        || event.modifiers.control
                        || event.modifiers.platform;
                    if additive {
                        if !this.selected_nodes.insert(id) {
                            this.selected_nodes.remove(&id);
                        }
                        this.selected = Some(id);
                    } else if !this.selected_nodes.contains(&id) {
                        this.select_node(id, cx);
                    }
                    let nodes = this
                        .selected_nodes
                        .iter()
                        .filter_map(|selected_id| {
                            this.graph
                                .node(*selected_id)
                                .map(|node| (node.id, node.x, node.y))
                        })
                        .collect();
                    this.drag = Some(DragMode::MoveSelection {
                        nodes,
                        start_x: pointer.0,
                        start_y: pointer.1,
                    });
                    cx.stop_propagation();
                }),
            )
            .child(
                div()
                    .h(px(NODE_HEADER_HEIGHT * zoom))
                    .px(px(12.0 * zoom))
                    .flex()
                    .items_center()
                    .gap(px(9.0 * zoom))
                    .bg(rgb(COLOR_CARD))
                    .when(!matches!(node.kind, NodeKind::Start), |header| {
                        header.child(
                            div()
                                .id(format!("node-close-{id}"))
                                .w(px(13.0 * zoom))
                                .h(px(13.0 * zoom))
                                .rounded_full()
                                .bg(rgb(0xE37676))
                                .flex_none()
                                .cursor_pointer()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        this.selected = Some(id);
                                        this.delete_selected(cx);
                                        cx.stop_propagation();
                                    }),
                                ),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_size(px(13.0))
                            .text_color(rgb(COLOR_TEXT))
                            .child(node.kind.title()),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .h(px(NODE_DIVIDER_HEIGHT))
                    .bg(rgb(COLOR_BORDER)),
            )
            .child(
                div()
                    .w_full()
                    .h(px(NODE_PORT_ROW_HEIGHT * port_rows as f32 * zoom)),
            );
        card = card.child(self.render_node_detail(node, selected, cx));

        for (index, port) in node.kind.inputs().into_iter().enumerate() {
            let y = NODE_HEADER_HEIGHT
                + NODE_DIVIDER_HEIGHT
                + NODE_PORT_ROW_HEIGHT * (index as f32 + 0.5);
            let target = connection_target
                .as_ref()
                .is_some_and(|target| target.0 == id && target.1 == port.name);
            let compatible = pending_type == Some(port.kind);
            let incompatible = pending_type.is_some() && !compatible;
            let dot_size = (12.0 * zoom).clamp(8.0, 14.0);
            let hit_size = 32.0;
            let input_name = port.name.to_owned();
            card = card.child(
                div()
                    .id(format!("node-input-{id}-{}", port.name))
                    .absolute()
                    .left(px(12.0 * zoom - hit_size / 2.0))
                    .top(px(y * zoom - hit_size / 2.0))
                    .w(px(hit_size))
                    .h(px(hit_size))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .when(target, |port| {
                        port.border_1().border_color(rgb(COLOR_ACCENT))
                    })
                    .when(compatible && !target, |port| {
                        port.border_1().border_color(rgb(0xD7FFE7))
                    })
                    .when(incompatible, |port| port.opacity(0.3))
                    .cursor_pointer()
                    .child(
                        div()
                            .w(px(dot_size))
                            .h(px(dot_size))
                            .rounded_full()
                            .when(target || compatible, |dot| {
                                dot.border_2().border_color(rgb(COLOR_TEXT))
                            })
                            .bg(if target {
                                rgb(COLOR_ACCENT)
                            } else {
                                rgb(port_color(port.kind))
                            }),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|_, _, _, cx| cx.stop_propagation()),
                    )
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.complete_connection((id, input_name.clone()), cx);
                        }),
                    ),
            );
            card = card.child(
                div()
                    .absolute()
                    .left(px(20.0 * zoom))
                    .top(px((y - NODE_PORT_ROW_HEIGHT / 2.0) * zoom))
                    .h(px(NODE_PORT_ROW_HEIGHT * zoom))
                    .flex()
                    .items_center()
                    .text_size(px((9.0 * zoom).clamp(7.0, 9.0)))
                    .line_height(px(12.0 * zoom))
                    .whitespace_nowrap()
                    .text_color(rgb(port_color(port.kind)))
                    .child(port.label),
            );
        }

        for (index, port) in node.kind.outputs().into_iter().enumerate() {
            let y = NODE_HEADER_HEIGHT
                + NODE_DIVIDER_HEIGHT
                + NODE_PORT_ROW_HEIGHT * (index as f32 + 0.5);
            let output = port.name;
            let dot_size = (12.0 * zoom).clamp(8.0, 14.0);
            let outer_size = dot_size + 4.0;
            let is_pending = self
                .pending_connection
                .as_ref()
                .is_some_and(|(source, pending)| *source == id && pending == output);
            card =
                card.child(
                    div()
                        .id(format!("output-{id}-{output}"))
                        .absolute()
                        .left(px((NODE_WIDTH - 18.0) * zoom - outer_size / 2.0))
                        .top(px(y * zoom - outer_size / 2.0))
                        .w(px(outer_size))
                        .h(px(outer_size))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .bg(rgb(0x000000))
                        .cursor_pointer()
                        .child(div().w(px(dot_size)).h(px(dot_size)).rounded_full().bg(
                            if is_pending {
                                rgb(COLOR_ACCENT)
                            } else {
                                rgb(port_color(port.kind))
                            },
                        ))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                                this.pointer = canvas_position(event);
                                this.pending_connection = Some((id, output.to_owned()));
                                this.status = format!("连接 {}", port.label);
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        ),
                );
            card = card.child(
                div()
                    .absolute()
                    .right(px(24.0 * zoom))
                    .top(px((y - NODE_PORT_ROW_HEIGHT / 2.0) * zoom))
                    .h(px(NODE_PORT_ROW_HEIGHT * zoom))
                    .flex()
                    .items_center()
                    .text_size(px((9.0 * zoom).clamp(7.0, 9.0)))
                    .line_height(px(12.0 * zoom))
                    .whitespace_nowrap()
                    .text_color(rgb(port_color(port.kind)))
                    .child(port.label),
            );
        }

        card.into_any_element()
    }

    fn render_node_compact(&self, node: &Node, cx: &mut Context<Self>) -> AnyElement {
        let id = node.id;
        let zoom = self.zoom;
        let left = self.pan_x + node.x * zoom;
        let top = self.pan_y + node.y * zoom;
        let width = NODE_WIDTH * zoom;
        let height = node_height(&node.kind) * zoom;
        let selected = self.selected_nodes.contains(&id);
        let border = if selected {
            rgb(COLOR_ACCENT)
        } else {
            rgb(COLOR_BORDER)
        };
        let connection_target = self.connection_target();
        let pending_type = self
            .pending_connection
            .as_ref()
            .and_then(|(source, output)| {
                self.graph
                    .node(*source)
                    .and_then(|node| {
                        node.kind
                            .outputs()
                            .into_iter()
                            .find(|port| port.name == output)
                    })
                    .map(|port| port.kind)
            });
        let dot_size = (12.0 * zoom).clamp(8.0, 14.0);
        let mut card = div()
            .id(format!("compact-node-{id}"))
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(width))
            .h(px(height))
            .rounded(px((10.0 * zoom).max(4.0)))
            .border_1()
            .border_color(border)
            .bg(rgb(COLOR_CARD))
            .overflow_hidden()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    let pointer = canvas_position(event);
                    this.pointer = pointer;
                    if this.space_held {
                        this.drag = Some(DragMode::Pan {
                            last_x: pointer.0,
                            last_y: pointer.1,
                        });
                        cx.stop_propagation();
                        return;
                    }
                    let additive = event.modifiers.shift
                        || event.modifiers.control
                        || event.modifiers.platform;
                    if additive {
                        if !this.selected_nodes.insert(id) {
                            this.selected_nodes.remove(&id);
                        }
                        this.selected = Some(id);
                    } else if !this.selected_nodes.contains(&id) {
                        this.select_node(id, cx);
                    }
                    let nodes = this
                        .selected_nodes
                        .iter()
                        .filter_map(|selected_id| {
                            this.graph
                                .node(*selected_id)
                                .map(|node| (node.id, node.x, node.y))
                        })
                        .collect();
                    this.drag = Some(DragMode::MoveSelection {
                        nodes,
                        start_x: pointer.0,
                        start_y: pointer.1,
                    });
                    cx.stop_propagation();
                }),
            )
            .child(
                div()
                    .h(px((16.0 * zoom).max(6.0)))
                    .px(px((5.0 * zoom).max(2.0)))
                    .flex()
                    .items_center()
                    .gap(px((5.0 * zoom).max(2.0)))
                    .bg(rgb(node.kind.accent()))
                    .when(!matches!(node.kind, NodeKind::Start), |strip| {
                        strip.child(
                            div()
                                .w(px((7.0 * zoom).max(4.0)))
                                .h(px((7.0 * zoom).max(4.0)))
                                .rounded_full()
                                .bg(rgb(0xE37676))
                                .flex_none()
                                .cursor_pointer()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        this.selected = Some(id);
                                        this.delete_selected(cx);
                                        cx.stop_propagation();
                                    }),
                                ),
                        )
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .px(px((8.0 * zoom).max(3.0)))
                    .overflow_hidden()
                    .child(
                        div()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_size(px((12.0 * zoom).clamp(8.0, 12.0)))
                            .text_color(rgb(if selected { COLOR_TEXT } else { 0xD8E1EE }))
                            .child(node.kind.title()),
                    ),
            );

        for (index, port) in node.kind.inputs().into_iter().enumerate() {
            let y = NODE_HEADER_HEIGHT
                + NODE_DIVIDER_HEIGHT
                + NODE_PORT_ROW_HEIGHT * (index as f32 + 0.5);
            let target = connection_target
                .as_ref()
                .is_some_and(|target| target.0 == id && target.1 == port.name);
            let compatible = pending_type == Some(port.kind);
            let incompatible = pending_type.is_some() && !compatible;
            let input_name = port.name.to_owned();
            card = card.child(
                div()
                    .absolute()
                    .left(px(12.0 * zoom - dot_size / 2.0))
                    .top(px(y * zoom - dot_size / 2.0))
                    .w(px(dot_size))
                    .h(px(dot_size))
                    .rounded_full()
                    .when(target || compatible, |dot| {
                        dot.border_1().border_color(rgb(COLOR_TEXT))
                    })
                    .when(incompatible, |dot| dot.opacity(0.3))
                    .bg(if target {
                        rgb(COLOR_ACCENT)
                    } else {
                        rgb(port_color(port.kind))
                    })
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|_, _, _, cx| cx.stop_propagation()),
                    )
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.complete_connection((id, input_name.clone()), cx);
                        }),
                    ),
            );
        }

        for (index, port) in node.kind.outputs().into_iter().enumerate() {
            let y = NODE_HEADER_HEIGHT
                + NODE_DIVIDER_HEIGHT
                + NODE_PORT_ROW_HEIGHT * (index as f32 + 0.5);
            let output = port.name;
            let is_pending = self
                .pending_connection
                .as_ref()
                .is_some_and(|(source, pending)| *source == id && pending == output);
            card = card.child(
                div()
                    .absolute()
                    .left(px((NODE_WIDTH - 18.0) * zoom - (dot_size + 4.0) / 2.0))
                    .top(px(y * zoom - (dot_size + 4.0) / 2.0))
                    .w(px(dot_size + 4.0))
                    .h(px(dot_size + 4.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(rgb(0x000000))
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                            this.pointer = canvas_position(event);
                            this.pending_connection = Some((id, output.to_owned()));
                            this.status = format!("连接 {}", port.label);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .child(div().w(px(dot_size)).h(px(dot_size)).rounded_full().bg(
                        if is_pending {
                            rgb(COLOR_ACCENT)
                        } else {
                            rgb(port_color(port.kind))
                        },
                    )),
            );
        }

        card.into_any_element()
    }

    #[allow(dead_code)]
    fn render_node_detail_legacy(
        &self,
        node: &Node,
        active: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let zoom = self.zoom;
        let mut detail = div()
            .flex_1()
            .min_h(px(0.0))
            .flex()
            .flex_col()
            .gap(px(7.0 * zoom))
            .px(px(12.0 * zoom))
            .pt(px(9.0 * zoom))
            .pb(px(9.0 * zoom))
            .overflow_hidden();

        if active && node.kind.property_text().is_some() {
            return detail
                .child(
                    div()
                        .text_size(px(10.0))
                        .text_color(rgb(COLOR_MUTED))
                        .child(node.kind.property_hint()),
                )
                .child(
                    div()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|_, _, _, cx| cx.stop_propagation()),
                        )
                        .child(
                            input(&self.property_input, cx)
                                .w_full()
                                .h(px(34.0))
                                .px(px(8.0))
                                .rounded(px(6.0))
                                .border_1()
                                .border_color(rgb(COLOR_BORDER))
                                .bg(rgb(COLOR_BG))
                                .text_color(rgb(COLOR_TEXT)),
                        ),
                )
                .into_any_element();
        }

        match &node.kind {
            NodeKind::Start => {
                detail = detail.child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(COLOR_MUTED))
                        .child("流程入口"),
                );
            }
            NodeKind::Process { name } => {
                detail = detail.child(parameter_row("进程名", name, zoom)).child(
                    div()
                        .text_size(px(10.0))
                        .text_color(rgb(COLOR_MUTED))
                        .child("查找进程并输出句柄"),
                );
            }
            NodeKind::Module { module } => {
                detail = detail.child(parameter_row("模块名", module, zoom)).child(
                    div()
                        .text_size(px(10.0))
                        .text_color(rgb(COLOR_MUTED))
                        .child("读取模块基址"),
                );
            }
            NodeKind::ReadMemory {
                address,
                offsets,
                size,
                value_type,
            } => {
                detail = detail
                    .child(parameter_row("地址", &format!("0x{address:X}"), zoom))
                    .child(parameter_row("偏移", offsets, zoom))
                    .child(parameter_row(
                        "读取",
                        &format!("{size} B · {}", value_type.label()),
                        zoom,
                    ));
            }
            NodeKind::WriteMemory {
                address,
                offsets,
                value_type,
                value,
            } => {
                detail = detail
                    .child(parameter_row("地址", &format!("0x{address:X}"), zoom))
                    .child(parameter_row("偏移", offsets, zoom))
                    .child(parameter_row(
                        "写入",
                        &format!("{} = {value}", value_type.label()),
                        zoom,
                    ));
            }
            NodeKind::BoxOverlay {
                x,
                y,
                width,
                height,
                color,
            } => {
                detail = detail
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0 * zoom))
                            .child(
                                div()
                                    .w(px(14.0 * zoom))
                                    .h(px(14.0 * zoom))
                                    .rounded(px(3.0))
                                    .border_1()
                                    .border_color(rgb(COLOR_BORDER))
                                    .bg(rgb(color & 0xFF_FFFF)),
                            )
                            .child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(rgb(COLOR_MUTED))
                                    .child(format!("#{:06X}", color & 0xFF_FFFF)),
                            ),
                    )
                    .child(parameter_row("位置", &format!("{x:.0}%, {y:.0}%"), zoom))
                    .child(parameter_row(
                        "尺寸",
                        &format!("{width:.0}% × {height:.0}%"),
                        zoom,
                    ));
            }
            NodeKind::Crosshair { size, color } => {
                detail = detail
                    .child(parameter_row("尺寸", &format!("{size:.0} px"), zoom))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0 * zoom))
                            .child(
                                div()
                                    .w(px(14.0 * zoom))
                                    .h(px(14.0 * zoom))
                                    .rounded(px(3.0))
                                    .border_1()
                                    .border_color(rgb(COLOR_BORDER))
                                    .bg(rgb(color & 0xFF_FFFF)),
                            )
                            .child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(rgb(COLOR_MUTED))
                                    .child(format!("#{:06X}", color & 0xFF_FFFF)),
                            ),
                    );
            }
            NodeKind::Comment { text } => {
                detail = detail.child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(COLOR_MUTED))
                        .child(if text.trim().is_empty() {
                            "双击节点标题编辑注释".to_owned()
                        } else {
                            text.clone()
                        }),
                );
            }
        }

        detail.into_any_element()
    }

    fn render_node_detail(&self, node: &Node, _active: bool, cx: &mut Context<Self>) -> AnyElement {
        let zoom = self.zoom;
        let mut detail = div()
            .flex_1()
            .min_h(px(0.0))
            .flex()
            .flex_col()
            .gap(px(7.0 * zoom))
            .px(px(12.0 * zoom))
            .pt(px(9.0 * zoom))
            .pb(px(9.0 * zoom))
            .overflow_hidden();

        match &node.kind {
            NodeKind::Start => {
                detail = detail.child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(COLOR_MUTED))
                        .child("流程入口"),
                );
            }
            NodeKind::Process { name } => {
                detail = detail
                    .child(self.text_field_row(node.id, NodeField::ProcessName, "进程名", name, cx))
                    .child(
                        div()
                            .text_size(px(10.0))
                            .text_color(rgb(COLOR_MUTED))
                            .child("查找进程并输出句柄"),
                    );
            }
            NodeKind::Module { module } => {
                detail = detail
                    .child(self.text_field_row(
                        node.id,
                        NodeField::ModuleName,
                        "模块名",
                        module,
                        cx,
                    ))
                    .child(
                        div()
                            .text_size(px(10.0))
                            .text_color(rgb(COLOR_MUTED))
                            .child("读取模块基址"),
                    );
            }
            NodeKind::ReadMemory {
                address,
                offsets,
                size,
                value_type,
            } => {
                detail = detail
                    .child(self.text_field_row(
                        node.id,
                        NodeField::ReadAddress,
                        "地址",
                        &format!("0x{address:X}"),
                        cx,
                    ))
                    .child(self.text_field_row(
                        node.id,
                        NodeField::ReadOffsets,
                        "偏移",
                        offsets,
                        cx,
                    ))
                    .child(self.slider_field_row(
                        node,
                        NodeField::ReadSize,
                        "长度",
                        *size as f32,
                        1.0,
                        128.0,
                        &format!("{size} B"),
                        cx,
                    ))
                    .child(self.value_type_row(node.id, *value_type, cx));
            }
            NodeKind::WriteMemory {
                address,
                offsets,
                value_type,
                value,
            } => {
                detail = detail
                    .child(self.text_field_row(
                        node.id,
                        NodeField::WriteAddress,
                        "地址",
                        &format!("0x{address:X}"),
                        cx,
                    ))
                    .child(self.text_field_row(
                        node.id,
                        NodeField::WriteOffsets,
                        "偏移",
                        offsets,
                        cx,
                    ))
                    .child(self.value_type_row(node.id, *value_type, cx))
                    .child(self.text_field_row(
                        node.id,
                        NodeField::WriteValue,
                        "写入值",
                        value,
                        cx,
                    ));
            }
            NodeKind::BoxOverlay {
                x,
                y,
                width,
                height,
                color,
            } => {
                detail = detail
                    .child(self.slider_field_row(
                        node,
                        NodeField::BoxX,
                        "X",
                        *x,
                        0.0,
                        100.0,
                        &format!("{x:.0}%"),
                        cx,
                    ))
                    .child(self.slider_field_row(
                        node,
                        NodeField::BoxY,
                        "Y",
                        *y,
                        0.0,
                        100.0,
                        &format!("{y:.0}%"),
                        cx,
                    ))
                    .child(self.slider_field_row(
                        node,
                        NodeField::BoxWidth,
                        "宽",
                        *width,
                        0.1,
                        100.0,
                        &format!("{width:.0}%"),
                        cx,
                    ))
                    .child(self.slider_field_row(
                        node,
                        NodeField::BoxHeight,
                        "高",
                        *height,
                        0.1,
                        100.0,
                        &format!("{height:.0}%"),
                        cx,
                    ))
                    .child(self.color_field_row(node, *color, ColorTarget::Box, cx));
            }
            NodeKind::Crosshair { size, color } => {
                detail = detail
                    .child(self.slider_field_row(
                        node,
                        NodeField::CrosshairSize,
                        "尺寸",
                        *size,
                        2.0,
                        400.0,
                        &format!("{size:.0} px"),
                        cx,
                    ))
                    .child(self.color_field_row(node, *color, ColorTarget::Crosshair, cx));
            }
            NodeKind::Comment { text } => {
                detail = detail.child(self.text_field_row(
                    node.id,
                    NodeField::Comment,
                    "说明",
                    text,
                    cx,
                ));
            }
        }
        detail.into_any_element()
    }

    fn text_field_row(
        &self,
        id: u64,
        field: NodeField,
        label: &str,
        value: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let zoom = self.zoom;
        let editing = self.editing_field == Some((id, field));
        let value_element = if editing {
            div()
                .flex_1()
                .min_w(px(0.0))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|_, _, _, cx| cx.stop_propagation()),
                )
                .child(
                    input(&self.property_input, cx)
                        .w_full()
                        .h(px(22.0 * zoom))
                        .px(px(5.0 * zoom))
                        .rounded(px(4.0))
                        .border_1()
                        .border_color(rgb(COLOR_ACCENT))
                        .bg(rgb(COLOR_BG))
                        .text_size(px(10.0))
                        .text_color(rgb(COLOR_TEXT)),
                )
                .into_any_element()
        } else {
            div()
                .id(format!("field-{id}-{}", field as usize))
                .flex_1()
                .min_w(px(0.0))
                .overflow_hidden()
                .whitespace_nowrap()
                .px(px(6.0 * zoom))
                .py(px(3.0 * zoom))
                .rounded(px(4.0))
                .bg(rgb(COLOR_BG))
                .text_size(px(10.0))
                .text_color(rgb(0xD8E1EE))
                .cursor_text()
                .child(value.to_owned())
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        this.begin_field_edit(id, field, window, cx);
                        cx.stop_propagation();
                    }),
                )
                .into_any_element()
        };
        div()
            .flex()
            .items_center()
            .gap(px(6.0 * zoom))
            .child(
                div()
                    .flex_none()
                    .text_size(px(10.0))
                    .text_color(rgb(COLOR_MUTED))
                    .child(label.to_owned()),
            )
            .child(value_element)
            .into_any_element()
    }

    fn slider_field_row(
        &self,
        node: &Node,
        field: NodeField,
        label: &str,
        value: f32,
        minimum: f32,
        maximum: f32,
        value_text: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let zoom = self.zoom;
        let ratio = ((value - minimum) / (maximum - minimum)).clamp(0.0, 1.0);
        let track_left = self.pan_x + (node.x + 12.0) * zoom;
        let track_width = (NODE_WIDTH - 24.0) * zoom;
        let id = node.id;
        div()
            .flex()
            .flex_col()
            .gap(px(3.0 * zoom))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .items_center()
                    .text_size(px(10.0))
                    .text_color(rgb(COLOR_MUTED))
                    .child(label.to_owned())
                    .child({
                        let editing = self.editing_field == Some((id, field));
                        if editing {
                            div()
                                .w(px(66.0 * zoom))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|_, _, _, cx| cx.stop_propagation()),
                                )
                                .child(
                                    input(&self.property_input, cx)
                                        .w_full()
                                        .h(px(20.0 * zoom))
                                        .px(px(4.0 * zoom))
                                        .rounded(px(4.0))
                                        .border_1()
                                        .border_color(rgb(COLOR_ACCENT))
                                        .bg(rgb(COLOR_BG))
                                        .text_size(px(10.0))
                                        .text_color(rgb(COLOR_TEXT)),
                                )
                                .into_any_element()
                        } else {
                            div()
                                .min_w(px(52.0 * zoom))
                                .flex()
                                .justify_end()
                                .cursor_text()
                                .text_color(rgb(COLOR_TEXT))
                                .child(value_text.to_owned())
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, window, cx| {
                                        this.begin_field_edit(id, field, window, cx);
                                        cx.stop_propagation();
                                    }),
                                )
                                .into_any_element()
                        }
                    }),
            )
            .child(
                div()
                    .id(format!("slider-{id}-{}", field as usize))
                    .relative()
                    .w_full()
                    .h(px(12.0 * zoom))
                    .cursor_pointer()
                    .child(
                        div()
                            .absolute()
                            .left(px(5.0 * zoom))
                            .right(px(5.0 * zoom))
                            .top(px(4.0 * zoom))
                            .h(px(4.0 * zoom))
                            .rounded_full()
                            .bg(rgb(COLOR_BORDER))
                            .child(
                                div()
                                    .absolute()
                                    .left(px(0.0))
                                    .top(px(0.0))
                                    .w(px((track_width - 10.0 * zoom) * ratio))
                                    .h(px(4.0 * zoom))
                                    .rounded_full()
                                    .bg(rgb(COLOR_ACCENT)),
                            ),
                    )
                    .child(
                        div()
                            .absolute()
                            .left(px((track_width - 10.0 * zoom) * ratio))
                            .top(px(1.0 * zoom))
                            .w(px(10.0 * zoom))
                            .h(px(10.0 * zoom))
                            .rounded_full()
                            .border_1()
                            .border_color(rgb(COLOR_BG))
                            .bg(rgb(COLOR_TEXT)),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                            let pointer = canvas_position(event);
                            let ratio = ((pointer.0 - track_left) / track_width).clamp(0.0, 1.0);
                            this.select_node(id, cx);
                            this.set_numeric_field(
                                id,
                                field,
                                minimum + ratio * (maximum - minimum),
                            );
                            this.overlay.update_graph(&this.graph);
                            this.drag = Some(DragMode::Slider {
                                id,
                                field,
                                left: track_left,
                                width: track_width,
                                minimum,
                                maximum,
                            });
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    ),
            )
            .into_any_element()
    }

    fn value_type_row(&self, id: u64, value_type: ValueType, cx: &mut Context<Self>) -> AnyElement {
        let zoom = self.zoom;
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(6.0 * zoom))
            .child(
                div()
                    .text_size(px(10.0))
                    .text_color(rgb(COLOR_MUTED))
                    .child("类型"),
            )
            .child(
                div()
                    .id(format!("value-type-{id}"))
                    .announce(A11y::new(Role::Button).name("数据类型").focusable())
                    .px(px(7.0 * zoom))
                    .py(px(3.0 * zoom))
                    .rounded(px(4.0))
                    .bg(rgb(COLOR_BG))
                    .text_size(px(10.0))
                    .text_color(rgb(COLOR_ACCENT))
                    .cursor_pointer()
                    .child(format!("{}  ›", value_type.label()))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.cycle_value_type(id, cx);
                            cx.stop_propagation();
                        }),
                    ),
            )
            .into_any_element()
    }

    fn color_field_row(
        &self,
        node: &Node,
        color: u32,
        target: ColorTarget,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let zoom = self.zoom;
        let node_id = node.id;
        let left = self.pan_x + (node.x + NODE_WIDTH) * zoom + 10.0;
        let top = self.pan_y + (node.y + 70.0) * zoom;
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(6.0 * zoom))
            .child(
                div()
                    .text_size(px(10.0))
                    .text_color(rgb(COLOR_MUTED))
                    .child("颜色"),
            )
            .child(
                div()
                    .id(format!("color-{node_id}-{}", target as usize))
                    .announce(A11y::new(Role::Button).name("选择颜色").focusable())
                    .flex()
                    .items_center()
                    .gap(px(6.0 * zoom))
                    .px(px(7.0 * zoom))
                    .py(px(3.0 * zoom))
                    .rounded(px(4.0))
                    .bg(rgb(COLOR_BG))
                    .cursor_pointer()
                    .child(
                        div()
                            .w(px(14.0 * zoom))
                            .h(px(14.0 * zoom))
                            .rounded(px(3.0))
                            .border_1()
                            .border_color(rgb(COLOR_BORDER))
                            .bg(rgb(color & 0xFF_FFFF)),
                    )
                    .child(
                        div()
                            .text_size(px(10.0))
                            .text_color(rgb(COLOR_TEXT))
                            .child(format!("#{:06X}  ›", color & 0xFF_FFFF)),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            this.open_color_picker(
                                node_id,
                                target,
                                left.clamp(8.0, (this.canvas_size.0 - 230.0).max(8.0)),
                                top.clamp(8.0, (this.canvas_size.1 - 230.0).max(8.0)),
                                window,
                                cx,
                            );
                            cx.stop_propagation();
                        }),
                    ),
            )
            .into_any_element()
    }

    fn cycle_value_type(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(node) = self.graph.node_mut(id) else {
            return;
        };
        let next = match &mut node.kind {
            NodeKind::ReadMemory { value_type, .. } | NodeKind::WriteMemory { value_type, .. } => {
                *value_type = match *value_type {
                    ValueType::U8 => ValueType::U16,
                    ValueType::U16 => ValueType::U32,
                    ValueType::U32 => ValueType::U64,
                    ValueType::U64 => ValueType::F32,
                    ValueType::F32 => ValueType::F64,
                    ValueType::F64 => ValueType::Bytes,
                    ValueType::Bytes => ValueType::U8,
                };
                value_type.label()
            }
            _ => return,
        };
        self.status = format!("类型已切换为 {next}");
        cx.notify();
    }

    fn open_color_picker(
        &mut self,
        node_id: u64,
        target: ColorTarget,
        left: f32,
        top: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let color = self
            .graph
            .node(node_id)
            .and_then(|node| match (&node.kind, target) {
                (NodeKind::BoxOverlay { color, .. }, ColorTarget::Box)
                | (NodeKind::Crosshair { color, .. }, ColorTarget::Crosshair) => Some(*color),
                _ => None,
            })
            .unwrap_or(0xFFFFFF);
        self.editing_field = None;
        self.palette_open = false;
        self.color_picker = Some(ColorPickerState {
            node_id,
            target,
            left,
            top,
        });
        self.color_input.update(cx, |input, cx| {
            input.set_content_silent(format!("#{:06X}", color & 0xFF_FFFF), cx);
        });
        let color_input = self.color_input.clone();
        window.on_next_frame(move |window, cx| {
            color_input.update(cx, |input, cx| {
                input.focus_handle(cx).focus(window, cx);
                input.select_all(&SelectAll, window, cx);
            });
        });
        cx.notify();
    }

    fn set_color(&mut self, node_id: u64, target: ColorTarget, color: u32, cx: &mut Context<Self>) {
        let Some(node) = self.graph.node_mut(node_id) else {
            return;
        };
        match (&mut node.kind, target) {
            (NodeKind::BoxOverlay { color: current, .. }, ColorTarget::Box)
            | (NodeKind::Crosshair { color: current, .. }, ColorTarget::Crosshair) => {
                *current = color & 0xFF_FFFF;
            }
            _ => return,
        }
        self.overlay.update_graph(&self.graph);
        cx.notify();
    }

    fn render_color_picker(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(picker) = self.color_picker else {
            return div().into_any_element();
        };
        let palette = [
            0xFFFFFF, 0xE37676, 0x59C98E, 0x4C9AFF, 0xFFD34D, 0xF06CC8, 0x34D4E5, 0xFF8A3D,
        ];
        let panel = div()
            .absolute()
            .left(px(picker.left))
            .top(px(picker.top))
            .w(px(214.0))
            .p(px(10.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(rgb(COLOR_BORDER))
            .bg(rgb(COLOR_PANEL))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _, _, cx| cx.stop_propagation()),
            )
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(rgb(COLOR_TEXT))
                    .child("选择颜色"),
            )
            .child(div().flex().flex_wrap().gap(px(6.0)).children(
                palette.into_iter().enumerate().map(|(index, color)| {
                    div()
                        .id(format!("color-preset-{index}"))
                        .w(px(24.0))
                        .h(px(24.0))
                        .rounded(px(5.0))
                        .border_1()
                        .border_color(rgb(COLOR_BORDER))
                        .bg(rgb(color))
                        .cursor_pointer()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                this.set_color(picker.node_id, picker.target, color, cx);
                            }),
                        )
                }),
            ))
            .child(
                input(&self.color_input, cx)
                    .w_full()
                    .h(px(30.0))
                    .px(px(7.0))
                    .rounded(px(5.0))
                    .border_1()
                    .border_color(rgb(COLOR_BORDER))
                    .bg(rgb(COLOR_BG))
                    .text_color(rgb(COLOR_TEXT)),
            )
            .child(
                button("apply-color", "应用").on_click(cx.listener(|this, _, _, cx| {
                    if let Some(picker) = this.color_picker {
                        let text = this.color_input.read(cx).content().to_owned();
                        if let Some(color) = parse_color(&text) {
                            this.set_color(picker.node_id, picker.target, color, cx);
                        } else {
                            this.status = "颜色格式无效".to_owned();
                            cx.notify();
                        }
                    }
                })),
            );
        panel.into_any_element()
    }

    fn render_palette(&self, cx: &mut Context<Self>) -> AnyElement {
        let left = self
            .palette_anchor
            .0
            .clamp(12.0, (self.canvas_size.0 - 230.0).max(12.0));
        let top = self
            .palette_anchor
            .1
            .clamp(12.0, (self.canvas_size.1 - 390.0).max(12.0));
        let items = [
            (
                "添加进程",
                NodeKind::Process {
                    name: "cstrike_win64.exe".to_owned(),
                },
                "查找目标进程并输出句柄",
            ),
            (
                "添加模块",
                NodeKind::Module {
                    module: "server.dll".to_owned(),
                },
                "读取进程模块基址",
            ),
            (
                "读取内存链",
                NodeKind::ReadMemory {
                    address: 0,
                    offsets: "0x0".to_owned(),
                    size: 4,
                    value_type: ValueType::U32,
                },
                "按多层指针读取数据",
            ),
            (
                "写入内存链",
                NodeKind::WriteMemory {
                    address: 0,
                    offsets: "0x0".to_owned(),
                    value_type: ValueType::U32,
                    value: "0".to_owned(),
                },
                "按多层指针写入数据",
            ),
            (
                "绘制方框",
                NodeKind::BoxOverlay {
                    x: 40.0,
                    y: 25.0,
                    width: 20.0,
                    height: 50.0,
                    color: 0x78B5FF,
                },
                "在 GPU 叠加层绘制方框",
            ),
            (
                "绘制准星",
                NodeKind::Crosshair {
                    size: 18.0,
                    color: 0x59C98E,
                },
                "在屏幕中心绘制准星",
            ),
            (
                "添加注释",
                NodeKind::Comment {
                    text: "说明".to_owned(),
                },
                "画布说明，不参与运行",
            ),
        ];
        let mut panel = div()
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(218.0))
            .p(px(8.0))
            .flex()
            .flex_col()
            .gap(px(5.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(rgb(COLOR_BORDER))
            .bg(rgb(COLOR_PANEL))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _, _, cx| cx.stop_propagation()),
            );
        for (index, (label, kind, _description)) in items.into_iter().enumerate() {
            panel = panel.child(
                button(format!("palette-{index}"), label).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.add_node_from_palette(kind.clone(), cx);
                    },
                )),
            );
        }
        panel.into_any_element()
    }

    fn render_minimap(&self, width: f32, height: f32) -> AnyElement {
        if self.graph.nodes.is_empty() {
            return div().into_any_element();
        }
        let map_width = 184.0;
        let map_height = 112.0;
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for node in &self.graph.nodes {
            min_x = min_x.min(node.x);
            min_y = min_y.min(node.y);
            max_x = max_x.max(node.x + NODE_WIDTH);
            max_y = max_y.max(node.y + node_height(&node.kind));
        }
        let graph_width = (max_x - min_x).max(1.0);
        let graph_height = (max_y - min_y).max(1.0);
        let scale = (map_width / graph_width).min(map_height / graph_height);
        let mut panel = div()
            .absolute()
            .left(px((width - map_width - 14.0).max(8.0)))
            .bottom(px(14.0))
            .w(px(map_width))
            .h(px(map_height))
            .rounded(px(8.0))
            .border_1()
            .border_color(rgb(COLOR_BORDER))
            .bg(rgb(COLOR_PANEL).opacity(0.92));
        for node in &self.graph.nodes {
            panel = panel.child(
                div()
                    .absolute()
                    .left(px((node.x - min_x) * scale))
                    .top(px((node.y - min_y) * scale))
                    .w(px((NODE_WIDTH * scale).max(3.0)))
                    .h(px((node_height(&node.kind) * scale).max(2.0)))
                    .rounded(px(2.0))
                    .bg(rgb(node.kind.accent())),
            );
        }
        let view_left = (-self.pan_x / self.zoom - min_x) * scale;
        let view_top = (-self.pan_y / self.zoom - min_y) * scale;
        let view_width = (width / self.zoom * scale).min(map_width);
        let view_height = (height / self.zoom * scale).min(map_height);
        panel
            .child(
                div()
                    .absolute()
                    .left(px(view_left.clamp(0.0, map_width - 2.0)))
                    .top(px(view_top.clamp(0.0, map_height - 2.0)))
                    .w(px(view_width.max(2.0)))
                    .h(px(view_height.max(2.0)))
                    .border_1()
                    .border_color(rgb(COLOR_ACCENT)),
            )
            .into_any_element()
    }
}

impl Render for Editor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport = window.viewport_size();
        let width = (f32::from(viewport.width) - SIDEBAR_WIDTH).max(1.0);
        let height = (f32::from(viewport.height) - HEADER_HEIGHT).max(1.0);
        let overlay_label = if self.overlay.enabled() {
            "叠加层 开"
        } else {
            "叠加层 关"
        };
        if self
            .runtime
            .as_ref()
            .is_some_and(|runtime| !runtime.is_running())
        {
            if let Some(runtime) = self.runtime.take() {
                self.status = runtime.status();
                self.overlay.update_graph(&self.graph);
            }
        }
        let runtime_label = if self.runtime.is_some() {
            "停止"
        } else {
            "运行"
        };

        div()
            .flex()
            .flex_col()
            .size_full()
            .track_focus(&self.focus_handle)
            .bg(rgb(COLOR_BG))
            .text_color(rgb(COLOR_TEXT))
            .child(
                div()
                    .h(px(HEADER_HEIGHT))
                    .w_full()
                    .px(px(16.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(rgb(COLOR_BORDER))
                    .bg(rgb(COLOR_PANEL))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .w(px(9.0))
                                    .h(px(9.0))
                                    .rounded_full()
                                    .bg(rgb(COLOR_ACCENT)),
                            )
                            .child(div().text_size(px(16.0)).child("Hack Canvas"))
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(rgb(COLOR_MUTED))
                                    .child("原生 GPU 流程"),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(7.0))
                            .child(
                                button("new-flow", "新建")
                                    .on_click(cx.listener(|this, _, _, cx| this.new_graph(cx))),
                            )
                            .child(
                                button("open-flow", "打开")
                                    .on_click(cx.listener(|this, _, _, cx| this.open_graph(cx))),
                            )
                            .child(
                                button("save-flow", "保存")
                                    .on_click(cx.listener(|this, _, _, cx| this.save_graph(cx))),
                            )
                            .child(button("fit-flow", "适应").on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.fit_graph(this.canvas_size.0, this.canvas_size.1);
                                    cx.notify();
                                },
                            )))
                            .child(button("add-node", "添加").on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.palette_anchor = (this.canvas_size.0 / 2.0, 110.0);
                                    this.palette_open = !this.palette_open;
                                    cx.notify();
                                },
                            )))
                            .child(
                                button("toggle-overlay", overlay_label).on_click(cx.listener(
                                    |this, _, _, cx| {
                                        let enabled = this.overlay.toggle();
                                        this.status = if enabled {
                                            "叠加层已开启".to_owned()
                                        } else {
                                            "叠加层已关闭".to_owned()
                                        };
                                        cx.notify();
                                    },
                                )),
                            )
                            .child(
                                button("toggle-runtime", runtime_label).on_click(
                                    cx.listener(|this, _, _, cx| this.toggle_runtime(cx)),
                                ),
                            ),
                    ),
            )
            .child(self.render_canvas(width, height, cx))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                this.handle_key_down(event, window, cx);
            }))
            .on_key_up(cx.listener(|this, event: &KeyUpEvent, _, _| {
                if event.keystroke.key == "space" {
                    this.space_held = false;
                }
            }))
    }
}

fn parameter_row(label: &str, value: &str, zoom: f32) -> AnyElement {
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(6.0 * zoom))
        .child(
            div()
                .flex_none()
                .text_size(px(10.0))
                .text_color(rgb(COLOR_MUTED))
                .child(label.to_owned()),
        )
        .child(
            div()
                .min_w(px(0.0))
                .flex_1()
                .overflow_hidden()
                .whitespace_nowrap()
                .px(px(6.0 * zoom))
                .py(px(3.0 * zoom))
                .rounded(px(4.0))
                .bg(rgb(COLOR_BG))
                .text_size(px(10.0))
                .text_color(rgb(0xD8E1EE))
                .child(value.to_owned()),
        )
        .into_any_element()
}

fn prepare_edges(
    graph: &Graph,
    nodes_by_id: &std::collections::HashMap<u64, &Node>,
    selected_edge: Option<usize>,
    pan_x: f32,
    pan_y: f32,
    zoom: f32,
    canvas_width: f32,
    canvas_height: f32,
) -> Vec<PaintEdge> {
    graph
        .edges
        .iter()
        .enumerate()
        .filter_map(|(index, edge)| {
            let from = nodes_by_id.get(&edge.from).copied()?;
            let to = nodes_by_id.get(&edge.to).copied()?;
            let output_index = from
                .kind
                .outputs()
                .iter()
                .position(|port| port.name == edge.output)?;
            let output = from.kind.outputs()[output_index];
            let input_index = to
                .kind
                .inputs()
                .iter()
                .position(|port| port.name == edge.input)?;
            let input = to.kind.inputs()[input_index];
            let y_from = NODE_HEADER_HEIGHT
                + NODE_DIVIDER_HEIGHT
                + NODE_PORT_ROW_HEIGHT * (output_index as f32 + 0.5);
            let y_to = NODE_HEADER_HEIGHT
                + NODE_DIVIDER_HEIGHT
                + NODE_PORT_ROW_HEIGHT * (input_index as f32 + 0.5);
            let viewport = CanvasViewport { pan_x, pan_y, zoom };
            let start = viewport.port_position(from.x, from.y, NODE_WIDTH, y_from, true);
            let end = viewport.port_position(to.x, to.y, NODE_WIDTH, y_to, false);
            let (control_a, control_b) = canvas_core::wire_controls(start, end);
            let min_x = start.0.min(end.0).min(control_a.0).min(control_b.0);
            let max_x = start.0.max(end.0).max(control_a.0).max(control_b.0);
            let min_y = start.1.min(end.1);
            let max_y = start.1.max(end.1);
            if max_x < -10.0
                || min_x > canvas_width + 10.0
                || max_y < -10.0
                || min_y > canvas_height + 10.0
            {
                return None;
            }
            Some(PaintEdge {
                start,
                control_a,
                control_b,
                end,
                start_color: port_color(output.kind),
                end_color: port_color(input.kind),
                selected: selected_edge == Some(index),
                hovered: false,
            })
        })
        .collect()
}

fn paint_grid(bounds: Bounds<Pixels>, pan_x: f32, pan_y: f32, zoom: f32, window: &mut Window) {
    canvas_core::paint_grid(bounds, pan_x, pan_y, zoom, window);
}

fn paint_edges(bounds: Bounds<Pixels>, edges: &[PaintEdge], window: &mut Window) {
    canvas_core::paint_edges(bounds, edges, window);
}

fn paint_pending_wire(
    bounds: Bounds<Pixels>,
    start: (f32, f32),
    end: (f32, f32),
    window: &mut Window,
) {
    canvas_core::paint_connection_preview(
        bounds,
        Some(start),
        end,
        rgb(COLOR_ACCENT),
        rgb(COLOR_ACCENT),
        window,
    );
}

#[allow(dead_code)]
fn paint_cubic(
    bounds: Bounds<Pixels>,
    start: (f32, f32),
    control_a: (f32, f32),
    control_b: (f32, f32),
    end: (f32, f32),
    color: gpui::Rgba,
    width: f32,
    window: &mut Window,
) {
    let origin_x = f32::from(bounds.origin.x);
    let origin_y = f32::from(bounds.origin.y);
    let mut path = PathBuilder::stroke(px(width));
    path.move_to(point(px(origin_x + start.0), px(origin_y + start.1)));
    path.cubic_bezier_to(
        point(px(origin_x + end.0), px(origin_y + end.1)),
        point(px(origin_x + control_a.0), px(origin_y + control_a.1)),
        point(px(origin_x + control_b.0), px(origin_y + control_b.1)),
    );
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

fn cubic_wire_distance_squared(
    point: (f32, f32),
    start: (f32, f32),
    control_a: (f32, f32),
    control_b: (f32, f32),
    end: (f32, f32),
) -> f32 {
    canvas_core::cubic_wire_distance_squared(point, start, control_a, control_b, end)
}

#[allow(dead_code)]
fn point_segment_distance_squared(point: (f32, f32), start: (f32, f32), end: (f32, f32)) -> f32 {
    canvas_core::point_segment_distance_squared(point, start, end)
}

fn parse_u64(text: &str) -> Option<u64> {
    let text = text.trim();
    if let Some(hex) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        u64::from_str_radix(hex, 16).ok()
    } else {
        text.parse().ok()
    }
}

fn set_f32_field(text: &str, minimum: f32, maximum: f32, target: &mut f32) -> bool {
    let Ok(value) = text.trim().parse::<f32>() else {
        return false;
    };
    if !value.is_finite() {
        return false;
    }
    *target = value.clamp(minimum, maximum);
    true
}

fn parse_color(text: &str) -> Option<u32> {
    u32::from_str_radix(text.trim().trim_start_matches('#'), 16)
        .ok()
        .filter(|color| *color <= 0xFF_FFFF)
}

fn canvas_position<P: HasPosition>(event: &P) -> (f32, f32) {
    let position = event.position();
    (
        f32::from(position.x) - SIDEBAR_WIDTH,
        f32::from(position.y) - HEADER_HEIGHT,
    )
}

trait HasPosition {
    fn position(&self) -> gpui::Point<Pixels>;
}

impl HasPosition for MouseDownEvent {
    fn position(&self) -> gpui::Point<Pixels> {
        self.position
    }
}

impl HasPosition for MouseMoveEvent {
    fn position(&self) -> gpui::Point<Pixels> {
        self.position
    }
}

impl HasPosition for ScrollWheelEvent {
    fn position(&self) -> gpui::Point<Pixels> {
        self.position
    }
}

#[cfg(test)]
mod tests {
    use super::{parse_color, set_f32_field};

    #[test]
    fn color_parser_accepts_hex_and_rejects_out_of_range() {
        assert_eq!(parse_color("#59C98E"), Some(0x59C98E));
        assert_eq!(parse_color("ffffff"), Some(0xFFFFFF));
        assert_eq!(parse_color("#1000000"), None);
    }

    #[test]
    fn numeric_field_clamps_values() {
        let mut value = 0.0;
        assert!(set_f32_field("150", 0.0, 100.0, &mut value));
        assert_eq!(value, 100.0);
        assert!(!set_f32_field("nan", 0.0, 100.0, &mut value));
    }
}
