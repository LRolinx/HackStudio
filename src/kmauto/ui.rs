use crate::canvas_core::{self, CanvasViewport};
use crate::kmauto::execution::{
    self, CONTROL_PAUSED, CONTROL_RUNNING, CONTROL_STOPPED, CvMatchResult, RunProgress,
    SharedProgress,
};
use crate::kmauto::model::{
    CompareOperator, Edge, FlipMode, Graph, ImageConvolveKernel, ImageShape, ImageShapeKind,
    ImageStroke, MatchMoveMode, MorphMode, MouseButton, Node, NodeKind, ScrollDirection,
};
use crate::kmauto::vision::ImagePreprocess;
use gpui::{
    AnyElement, AppContext, Application, Bounds, ClipboardEntry, ClipboardItem, Context, Entity,
    ExternalPaths, FocusHandle, Focusable, InteractiveElement, IntoElement, KeyDownEvent,
    KeyUpEvent, MouseButton as UiMouseButton, MouseDownEvent, MouseMoveEvent, ParentElement,
    PathBuilder, Pixels, Render, RenderImage, ScrollWheelEvent, StatefulInteractiveElement, Styled,
    StyledImage, Subscription, Window, WindowBounds, WindowOptions, canvas, div, fill, img, point,
    prelude::FluentBuilder, px, rgb, size,
};
use gpuikit::elements::button::button;
use gpuikit::elements::input::input;
use gpuikit::input::bindings::{Down, Enter, Escape, SelectAll, Up};
use gpuikit::input::{InputState, InputStateEvent};
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::Path;
use std::path::PathBuf;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU8, Ordering},
};
use std::thread;
use std::time::{Duration, Instant};

const HEADER_HEIGHT: f32 = 52.0;
const EMBEDDED_SIDEBAR_WIDTH: f32 = 172.0;
const NODE_WIDTH: f32 = 260.0;
const NODE_TITLE_HEIGHT: f32 = 40.0;
const NODE_DIVIDER_HEIGHT: f32 = 1.0;
const NODE_PORT_ROW_HEIGHT: f32 = 24.0;
const NODE_OUTER_WIDTH: f32 = NODE_WIDTH;
const INPUT_PORT_HIT_SIZE: f32 = 32.0;
const SLIDER_HANDLE_WIDTH: f32 = 10.0;
const CLEARANCE_SEARCH_STEP: f32 = 12.0;
const SCROLL_ZOOM_PIXELS_PER_STEP: f32 = 54.0;
const SCROLL_ZOOM_STEP_FACTOR: f32 = 1.1;
const SELECTION_DRAG_THRESHOLD: f32 = 4.0;
const RELATIVE_MOVE_RANGE: f32 = 5_000.0;
const HISTORY_LIMIT: usize = 50;
/// 撤销/重做历史的总内存预算（按节点+连线+笔画点数量估算）。
const HISTORY_MEMORY_UNITS: usize = 120_000;
const MINIMAP_WIDTH: f32 = 192.0;
const MINIMAP_HEIGHT: f32 = 124.0;
const MINIMAP_INSET: f32 = 8.0;
const MIN_NODE_WIDTH: f32 = 220.0;
const MAX_NODE_WIDTH: f32 = 720.0;
const MIN_NODE_HEIGHT: f32 = 120.0;
const MAX_NODE_HEIGHT: f32 = 1_200.0;
/// 画布缩放到该比例以下时切换为精简节点渲染，显著降低大工作流的布局开销。
const COMPACT_ZOOM_THRESHOLD: f32 = 0.55;
const RENDER_MARGIN_MIN: f32 = 140.0;
const RENDER_MARGIN_MAX: f32 = 340.0;
const PORT_SNAP_RADIUS: f32 = 26.0;
const SCREEN_PREVIEW_INTERVAL: Duration = Duration::from_millis(33);
const SCREEN_PREVIEW_FILE_INTERVAL: Duration = Duration::from_secs(1);
const SCREEN_PREVIEW_MAX_DIMENSION: u32 = 960;
type CanvasWorldBounds = (f32, f32, f32, f32);
type ContextMenuChoice = (&'static str, &'static str, &'static str, NodeKind);

#[derive(Clone)]
struct LiveScenePreviewRequest {
    cache_key: u64,
    operations: Vec<ImagePreprocess>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChoicePickerKind {
    MouseButton,
    Key,
}

#[derive(Clone)]
pub(crate) struct ChoiceOption {
    pub(crate) value: String,
    pub(crate) label: String,
    pub(crate) search: String,
}

struct ChoicePickerState {
    node_id: u64,
    kind: ChoicePickerKind,
    position: (f32, f32),
    selected: usize,
}

#[derive(Clone, Copy)]
struct CanvasPlacementView {
    bounds: CanvasWorldBounds,
    width: f32,
    height: f32,
}

const COLOR_BG: u32 = 0x101319;
const COLOR_PANEL: u32 = 0x171C25;
const COLOR_CARD: u32 = 0x1D2430;
const COLOR_BORDER: u32 = 0x303949;
const COLOR_TEXT: u32 = 0xE5EAF2;
const COLOR_MUTED: u32 = 0x919AAA;
const COLOR_ACCENT: u32 = 0x88B5FF;
const COLOR_FLOW: u32 = 0x4C9AFF;
const COLOR_IMAGE: u32 = 0xF06CC8;
const COLOR_MOVEMENT: u32 = 0xFF8A3D;
const COLOR_BOOLEAN: u32 = 0x4FD17A;
const COLOR_FALSE: u32 = 0xFF5C6C;
const COLOR_BODY: u32 = 0xA970FF;
const COLOR_DONE: u32 = 0xFFD34D;
const COLOR_CV: u32 = 0x34D4E5;
const COLOR_NEUTRAL: u32 = 0x9AA7BD;
const PORT_OUTLINE_WIDTH: f32 = 2.0;

fn workspace_viewport(window: &Window) -> gpui::Size<Pixels> {
    let viewport = window.viewport_size();
    gpui::size(
        px((f32::from(viewport.width) - EMBEDDED_SIDEBAR_WIDTH).max(1.0)),
        viewport.height,
    )
}

fn port_dot_size(zoom: f32) -> f32 {
    (12.0 * zoom).clamp(8.0, 14.0)
}

fn data_port_color(data_type: &str) -> u32 {
    match data_type {
        "image" => COLOR_IMAGE,
        "movement" => COLOR_MOVEMENT,
        "boolean" => COLOR_BOOLEAN,
        "flow" => COLOR_FLOW,
        _ => COLOR_NEUTRAL,
    }
}

fn input_port_color(kind: &NodeKind, port: &str) -> u32 {
    kind.input_port_type(port)
        .map(data_port_color)
        .unwrap_or(COLOR_NEUTRAL)
}

pub(crate) fn output_port_color(port: &str) -> u32 {
    match port {
        "image" => COLOR_IMAGE,
        "movement" => COLOR_MOVEMENT,
        "boolean" | "true" | "found" => COLOR_BOOLEAN,
        "false" | "not_found" => COLOR_FALSE,
        "body" => COLOR_BODY,
        "done" => COLOR_DONE,
        _ => COLOR_FLOW,
    }
}

#[derive(Clone)]
enum DragMode {
    MoveSelection {
        nodes: Vec<(u64, f32, f32)>,
        start_x: f32,
        start_y: f32,
        checkpointed: bool,
    },
    Marquee {
        start_x: f32,
        start_y: f32,
        current_x: f32,
        current_y: f32,
        moved: bool,
        additive: bool,
        base_selection: HashSet<u64>,
    },
    Pan {
        last_x: f32,
        last_y: f32,
    },
    MinimapPan {
        layout: MiniMapLayout,
        center_offset_x: f32,
        center_offset_y: f32,
    },
    ContextGesture {
        start_x: f32,
        start_y: f32,
        last_x: f32,
        last_y: f32,
        moved: bool,
    },
    #[allow(dead_code)]
    ImagePaint {
        id: u64,
        origin_x: f32,
        origin_y: f32,
        width: f32,
        height: f32,
    },
    Slider {
        id: u64,
        field: SliderField,
        before: Option<WorkflowSnapshot>,
    },
    NodeResize {
        id: u64,
        start_x: f32,
        start_y: f32,
        start_width: f32,
        start_height: f32,
        before: Option<WorkflowSnapshot>,
    },
}

#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SliderField {
    WaitMilliseconds,
    MouseX,
    MouseY,
    MouseDeltaX,
    MouseDeltaY,
    MoveMilliseconds,
    ScrollAmount,
    MatchThreshold,
    ImageLevel,
    ImageRadius,
    ImageContrast,
    MoveMatchMilliseconds,
    RepeatCount,
    ImageCropLeft,
    ImageCropTop,
    ImageCropRight,
    ImageCropBottom,
    ImageBrushSize,
    CompareLeft,
    CompareRight,
    RandomMinDelay,
    RandomMaxDelay,
    DragMilliseconds,
    ResizeWidth,
    ResizeHeight,
    ImageFilterRadius,
    ImageSharpenAmount,
    ImageBrightness,
    AdaptiveBlock,
    AdaptiveC,
}

impl SliderField {
    fn key(self) -> &'static str {
        match self {
            Self::WaitMilliseconds => "wait",
            Self::MouseX => "x",
            Self::MouseY => "y",
            Self::MouseDeltaX => "dx",
            Self::MouseDeltaY => "dy",
            Self::MoveMilliseconds => "duration",
            Self::ScrollAmount => "scroll",
            Self::MatchThreshold => "threshold",
            Self::ImageLevel => "image-level",
            Self::ImageRadius => "image-radius",
            Self::ImageContrast => "image-contrast",
            Self::MoveMatchMilliseconds => "match-move-duration",
            Self::RepeatCount => "repeat",
            Self::ImageCropLeft => "crop-left",
            Self::ImageCropTop => "crop-top",
            Self::ImageCropRight => "crop-right",
            Self::ImageCropBottom => "crop-bottom",
            Self::ImageBrushSize => "brush-size",
            Self::CompareLeft => "compare-left",
            Self::CompareRight => "compare-right",
            Self::RandomMinDelay => "random-min",
            Self::RandomMaxDelay => "random-max",
            Self::DragMilliseconds => "drag-duration",
            Self::ResizeWidth => "resize-width",
            Self::ResizeHeight => "resize-height",
            Self::ImageFilterRadius => "image-filter-radius",
            Self::ImageSharpenAmount => "image-sharpen",
            Self::ImageBrightness => "image-brightness",
            Self::AdaptiveBlock => "adaptive-block",
            Self::AdaptiveC => "adaptive-c",
        }
    }
}

#[derive(Clone)]
struct WorkflowSnapshot {
    document_id: u64,
    graph: Graph,
    path: Option<PathBuf>,
    saved_graph: Arc<Graph>,
    selected: Option<u64>,
    selected_nodes: HashSet<u64>,
    selected_edge: Option<EdgeSelection>,
}

type EdgeSelection = (u64, String, u64, String);

#[derive(Clone, Default)]
struct WorkflowClipboard {
    nodes: Vec<Node>,
    edges: Vec<Edge>,
}

#[derive(Clone, Copy)]
struct MiniMapLayout {
    outer_left: f32,
    outer_top: f32,
    map_left: f32,
    map_top: f32,
    map_width: f32,
    map_height: f32,
    min_world_x: f32,
    min_world_y: f32,
    max_world_x: f32,
    max_world_y: f32,
    scale: f32,
    zoom: f32,
    pan_x: f32,
    pan_y: f32,
    canvas_width: f32,
    canvas_height: f32,
}

impl MiniMapLayout {
    fn new(
        graph: &Graph,
        pan_x: f32,
        pan_y: f32,
        zoom: f32,
        canvas_width: f32,
        canvas_height: f32,
    ) -> Option<Self> {
        if graph.nodes.is_empty() {
            return None;
        }
        let world_padding = 80.0;
        // 单次遍历计算世界包围盒（原先遍历 4 次，节点多时每帧都有额外开销）。
        let mut min_node_x = f32::INFINITY;
        let mut min_node_y = f32::INFINITY;
        let mut max_node_x = f32::NEG_INFINITY;
        let mut max_node_y = f32::NEG_INFINITY;
        for node in &graph.nodes {
            min_node_x = min_node_x.min(node.x);
            min_node_y = min_node_y.min(node.y);
            max_node_x = max_node_x.max(node.x + node_width(node));
            max_node_y = max_node_y.max(node.y + node_render_height(node));
        }
        let min_world_x = min_node_x - world_padding;
        let min_world_y = min_node_y - world_padding;
        let max_world_x = max_node_x + world_padding;
        let max_world_y = max_node_y + world_padding;
        let outer_left = (canvas_width - MINIMAP_WIDTH - 12.0).max(8.0);
        let outer_top = 12.0;
        let map_width = MINIMAP_WIDTH - MINIMAP_INSET * 2.0;
        let map_height = MINIMAP_HEIGHT - MINIMAP_INSET * 2.0;
        let world_width = (max_world_x - min_world_x).max(1.0);
        let world_height = (max_world_y - min_world_y).max(1.0);
        let scale = (map_width / world_width).min(map_height / world_height);
        let fitted_width = world_width * scale;
        let fitted_height = world_height * scale;
        Some(Self {
            outer_left,
            outer_top,
            map_left: (map_width - fitted_width) / 2.0,
            map_top: (map_height - fitted_height) / 2.0,
            map_width: fitted_width,
            map_height: fitted_height,
            min_world_x,
            min_world_y,
            max_world_x,
            max_world_y,
            scale,
            zoom,
            pan_x,
            pan_y,
            canvas_width,
            canvas_height,
        })
    }

    fn map_point(self, world_x: f32, world_y: f32) -> (f32, f32) {
        (
            self.map_left + (world_x - self.min_world_x) * self.scale,
            self.map_top + (world_y - self.min_world_y) * self.scale,
        )
    }

    fn world_point(self, canvas_x: f32, canvas_y: f32) -> (f32, f32) {
        let map_x = (canvas_x - self.outer_left - MINIMAP_INSET)
            .clamp(self.map_left, self.map_left + self.map_width);
        let map_y = (canvas_y - self.outer_top - MINIMAP_INSET)
            .clamp(self.map_top, self.map_top + self.map_height);
        (
            ((map_x - self.map_left) / self.scale + self.min_world_x)
                .clamp(self.min_world_x, self.max_world_x),
            ((map_y - self.map_top) / self.scale + self.min_world_y)
                .clamp(self.min_world_y, self.max_world_y),
        )
    }

    fn view_rect(self) -> (f32, f32, f32, f32) {
        let view_world_left = -self.pan_x / self.zoom;
        let view_world_top = -self.pan_y / self.zoom;
        let width = (self.canvas_width / self.zoom * self.scale).min(self.map_width);
        let height = (self.canvas_height / self.zoom * self.scale).min(self.map_height);
        let (raw_left, raw_top) = self.map_point(view_world_left, view_world_top);
        let max_left = (self.map_left + self.map_width - width).max(self.map_left);
        let max_top = (self.map_top + self.map_height - height).max(self.map_top);
        let left = raw_left.clamp(self.map_left, max_left);
        let top = raw_top.clamp(self.map_top, max_top);
        (left, top, width, height)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ImageEditorTool {
    Brush,
    Eraser,
    Rectangle,
    Ellipse,
    Line,
    Arrow,
    Pan,
}

impl ImageEditorTool {
    fn label(self) -> &'static str {
        match self {
            Self::Brush => "画笔",
            Self::Eraser => "橡皮",
            Self::Rectangle => "矩形",
            Self::Ellipse => "椭圆",
            Self::Line => "直线",
            Self::Arrow => "箭头",
            Self::Pan => "平移",
        }
    }

    fn is_shape(self) -> bool {
        matches!(
            self,
            Self::Rectangle | Self::Ellipse | Self::Line | Self::Arrow
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ImageEditorHandle {
    Move,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    Left,
    Right,
    Top,
    Bottom,
}

#[derive(Clone, Debug)]
struct ImageEditDraft {
    crop: (u16, u16, u16, u16),
    brush_size: u8,
    paint_color: u32,
    strokes: Vec<ImageStroke>,
    shapes: Vec<ImageShape>,
}

impl Default for ImageEditDraft {
    fn default() -> Self {
        Self {
            crop: (0, 0, 1000, 1000),
            brush_size: 8,
            paint_color: 0xFF_FFFF,
            strokes: Vec::new(),
            shapes: Vec::new(),
        }
    }
}

impl ImageEditDraft {
    fn from_kind(kind: &NodeKind) -> Self {
        let NodeKind::ImageEdit {
            crop_left,
            crop_top,
            crop_right,
            crop_bottom,
            brush_size,
            paint_color,
            strokes,
            shapes,
        } = kind
        else {
            return Self::default();
        };
        Self {
            crop: (*crop_left, *crop_top, *crop_right, *crop_bottom),
            brush_size: *brush_size,
            paint_color: *paint_color,
            strokes: strokes.clone(),
            shapes: shapes.clone(),
        }
    }

    fn write_to(&self, kind: &mut NodeKind) {
        if let NodeKind::ImageEdit {
            crop_left,
            crop_top,
            crop_right,
            crop_bottom,
            brush_size,
            paint_color,
            strokes,
            shapes,
        } = kind
        {
            *crop_left = self.crop.0;
            *crop_top = self.crop.1;
            *crop_right = self.crop.2;
            *crop_bottom = self.crop.3;
            *brush_size = self.brush_size;
            *paint_color = self.paint_color;
            *strokes = self.strokes.clone();
            *shapes = self.shapes.clone();
        }
    }

    fn undo_cost(&self) -> usize {
        self.strokes
            .iter()
            .map(|stroke| stroke.points.len())
            .sum::<usize>()
            + self.shapes.len() * 4
    }
}

#[derive(Clone, Debug)]
enum ImageEditorDrag {
    Paint {
        last: (u16, u16),
    },
    Shape {
        start: (u16, u16),
        current: (u16, u16),
    },
    Pan {
        last: (f32, f32),
    },
    Crop {
        handle: ImageEditorHandle,
        start_crop: (u16, u16, u16, u16),
        start_point: (u16, u16),
    },
}

#[derive(Clone, Copy)]
struct ImageEditorLayout {
    panel: (f32, f32, f32, f32),
    area: (f32, f32, f32, f32),
    image: (f32, f32, f32, f32),
}

#[derive(Clone)]
struct ImageEditorState {
    node_id: u64,
    before: WorkflowSnapshot,
    source_path: Option<PathBuf>,
    image_size: (u32, u32),
    draft: ImageEditDraft,
    tool: ImageEditorTool,
    thickness: u8,
    filled: bool,
    zoom: f32,
    pan: (f32, f32),
    undo: Vec<ImageEditDraft>,
    redo: Vec<ImageEditDraft>,
    drag: Option<ImageEditorDrag>,
    show_source: bool,
    cursor: Option<(u16, u16)>,
}

pub struct Workspace {
    image_origin: (f32, f32),
    document_id: u64,
    next_document_id: u64,
    graph: Graph,
    saved_graph: Arc<Graph>,
    undo_stack: Vec<WorkflowSnapshot>,
    redo_stack: Vec<WorkflowSnapshot>,
    undo_cost_units: usize,
    redo_cost_units: usize,
    current_path: Option<PathBuf>,
    selected: Option<u64>,
    selected_nodes: HashSet<u64>,
    selected_edge: Option<EdgeSelection>,
    clipboard: Option<WorkflowClipboard>,
    pending_connection: Option<(u64, String)>,
    context_menu: Option<(f32, f32)>,
    context_menu_category: Option<&'static str>,
    context_menu_selection: usize,
    context_menu_category_index: usize,
    recent_menu_ids: Vec<&'static str>,
    graph_revision: u64,
    dirty_cache: Cell<Option<(u64, bool)>>,
    close_confirm_open: bool,
    canvas_viewport: (f32, f32),
    cv_results_revision: u64,
    last_hover_pointer: (f32, f32),
    canvas_pointer: (f32, f32),
    space_held: bool,
    drag_mode: Option<DragMode>,
    pan_x: f32,
    pan_y: f32,
    zoom: f32,
    property_input: Entity<InputState>,
    slider_value_input: Entity<InputState>,
    editing_slider: Option<(u64, SliderField, WorkflowSnapshot)>,
    choice_picker: Option<ChoicePickerState>,
    mouse_capture_node: Option<u64>,
    menu_search_input: Entity<InputState>,
    _property_subscription: Subscription,
    _slider_value_subscription: Subscription,
    _menu_search_subscription: Subscription,
    run_control: Option<Arc<AtomicU8>>,
    progress: SharedProgress,
    focus_handle: FocusHandle,
    cv_results: HashMap<u64, CvMatchResult>,
    image_preview_cache: Arc<Mutex<HashMap<u64, (u64, PathBuf)>>>,
    preview_meta_cache: Mutex<HashMap<String, (u64, u64, Instant)>>,
    screen_preview_path: Option<PathBuf>,
    screen_preview_paths: Vec<PathBuf>,
    screen_preview_image: Option<Arc<RenderImage>>,
    live_scene_previews: HashMap<u64, Arc<RenderImage>>,
    retired_screen_images: Vec<Arc<RenderImage>>,
    screen_capture_active: bool,
    show_help: bool,
    show_minimap: bool,
    image_editor: Option<ImageEditorState>,
    hovered_edge: Option<EdgeSelection>,
    pending_initial_fit: bool,
    initial_fit_deadline: Instant,
    last_fit_viewport: (f32, f32),
    is_running: bool,
    is_paused: bool,
    active_node: Option<u64>,
    status: String,
    progress_error: bool,
}

impl Workspace {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus_handle = cx.focus_handle();
        window.focus(&focus_handle, cx);
        let graph = Graph::example();
        let property_input = cx.new(|cx| InputState::new_singleline(cx));
        let slider_value_input = cx.new(|cx| InputState::new_singleline(cx));
        let menu_search_input = cx.new(|cx| InputState::new_singleline(cx));
        let input_for_subscription = property_input.clone();
        let subscription = cx.subscribe(
            &property_input,
            move |this, _, event: &InputStateEvent, cx| {
                if matches!(event, InputStateEvent::TextChanged) {
                    let value = input_for_subscription.read(cx).content().to_owned();
                    this.apply_property_text(value, cx);
                }
            },
        );
        let menu_search_subscription = cx.subscribe(
            &menu_search_input,
            move |this, _, event: &InputStateEvent, cx| {
                if matches!(event, InputStateEvent::TextChanged) {
                    this.context_menu_selection = 0;
                    if let Some(picker) = this.choice_picker.as_mut() {
                        picker.selected = 0;
                    }
                    cx.notify();
                }
            },
        );
        let slider_input_subscription = cx.subscribe(
            &slider_value_input,
            move |this, _, event: &InputStateEvent, cx| match event {
                InputStateEvent::TextChanged => cx.notify(),
                InputStateEvent::Blur => this.finish_slider_edit(cx),
                _ => {}
            },
        );
        let mut workspace = Self {
            image_origin: (EMBEDDED_SIDEBAR_WIDTH, HEADER_HEIGHT),
            document_id: 1,
            next_document_id: 2,
            graph: graph.clone(),
            saved_graph: Arc::new(graph),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            undo_cost_units: 0,
            redo_cost_units: 0,
            current_path: None,
            selected: Some(3),
            selected_nodes: [3].into_iter().collect(),
            selected_edge: None,
            clipboard: None,
            pending_connection: None,
            context_menu: None,
            context_menu_category: None,
            context_menu_selection: 0,
            context_menu_category_index: 0,
            recent_menu_ids: Vec::new(),
            graph_revision: 0,
            dirty_cache: Cell::new(None),
            close_confirm_open: false,
            canvas_viewport: (1280.0, 720.0),
            cv_results_revision: 0,
            last_hover_pointer: (f32::NEG_INFINITY, f32::NEG_INFINITY),
            canvas_pointer: (0.0, 0.0),
            space_held: false,
            drag_mode: None,
            pan_x: 12.0,
            pan_y: 18.0,
            zoom: 0.82,
            property_input,
            slider_value_input,
            editing_slider: None,
            choice_picker: None,
            mouse_capture_node: None,
            menu_search_input,
            _property_subscription: subscription,
            _slider_value_subscription: slider_input_subscription,
            _menu_search_subscription: menu_search_subscription,
            run_control: None,
            progress: Arc::new(Mutex::new(RunProgress::default())),
            focus_handle,
            cv_results: HashMap::new(),
            image_preview_cache: Arc::new(Mutex::new(HashMap::new())),
            preview_meta_cache: Mutex::new(HashMap::new()),
            screen_preview_path: None,
            screen_preview_paths: Vec::new(),
            screen_preview_image: None,
            live_scene_previews: HashMap::new(),
            retired_screen_images: Vec::new(),
            screen_capture_active: false,
            show_help: false,
            show_minimap: true,
            image_editor: None,
            hovered_edge: None,
            pending_initial_fit: true,
            initial_fit_deadline: Instant::now() + Duration::from_millis(500),
            last_fit_viewport: (0.0, 0.0),
            is_running: false,
            is_paused: false,
            active_node: None,
            status: "就绪".to_owned(),
            progress_error: false,
        };
        let viewport = workspace_viewport(window);
        let canvas_width = f32::from(viewport.width);
        let canvas_height = (f32::from(viewport.height) - HEADER_HEIGHT).max(0.0);
        workspace.canvas_pointer = (canvas_width / 2.0, canvas_height / 2.0);
        workspace.fit_graph_to_view(canvas_width, f32::from(viewport.height));
        workspace.sync_property_input(cx);
        workspace
    }

    fn checkpoint_graph(&mut self) {
        self.push_undo_snapshot(self.snapshot());
        self.mark_graph_changed();
    }

    fn clear_preview_caches(&mut self) {
        if let Ok(mut cache) = self.image_preview_cache.lock() {
            for (_, (_, path)) in cache.drain() {
                let _ = fs::remove_file(path);
            }
        }
        if let Ok(mut meta_cache) = self.preview_meta_cache.lock() {
            meta_cache.clear();
        }
        if let Some(path) = self.screen_preview_path.take() {
            let _ = fs::remove_file(path);
        }
        for path in self.screen_preview_paths.drain(..) {
            let _ = fs::remove_file(path);
        }
        self.screen_preview_image = None;
        self.live_scene_previews.clear();
        self.retired_screen_images.clear();
    }

    fn mark_graph_changed(&mut self) {
        self.graph_revision = self.graph_revision.wrapping_add(1);
        self.dirty_cache.set(None);
    }

    fn snapshot(&self) -> WorkflowSnapshot {
        WorkflowSnapshot {
            document_id: self.document_id,
            graph: self.graph.clone(),
            path: self.current_path.clone(),
            saved_graph: self.saved_graph.clone(),
            selected: self.selected,
            selected_nodes: self.selected_nodes.clone(),
            selected_edge: self.selected_edge.clone(),
        }
    }

    fn start_document(&mut self, graph: Graph, path: Option<PathBuf>) {
        self.document_id = self.next_document_id;
        self.next_document_id = self.next_document_id.wrapping_add(1).max(1);
        self.saved_graph = Arc::new(graph.clone());
        self.graph = graph;
        self.current_path = path;
        self.cv_results.clear();
        self.cv_results_revision = 0;
        self.choice_picker = None;
        self.mouse_capture_node = None;
        self.selected_edge = None;
        self.clear_preview_caches();
        self.mark_graph_changed();
    }

    fn mark_current_document_saved(&mut self) {
        let saved_graph = Arc::new(self.graph.clone());
        self.saved_graph = saved_graph.clone();
        for snapshot in self.undo_stack.iter_mut().chain(self.redo_stack.iter_mut()) {
            if snapshot.document_id == self.document_id {
                snapshot.path = self.current_path.clone();
                snapshot.saved_graph = saved_graph.clone();
            }
        }
        self.mark_graph_changed();
    }

    pub(crate) fn has_unsaved_changes(&self) -> bool {
        if let Some((revision, dirty)) = self.dirty_cache.get()
            && revision == self.graph_revision
        {
            return dirty;
        }
        // 仅在图上发生变更后重新做一次深比较，避免每帧比较整张图。
        let dirty = self.graph != *self.saved_graph;
        self.dirty_cache.set(Some((self.graph_revision, dirty)));
        dirty
    }

    fn push_undo_snapshot(&mut self, snapshot: WorkflowSnapshot) {
        self.undo_cost_units = self
            .undo_cost_units
            .saturating_add(snapshot_cost(&snapshot.graph));
        self.undo_stack.push(snapshot);
        while self.undo_stack.len() > HISTORY_LIMIT
            || (self.undo_cost_units > HISTORY_MEMORY_UNITS && self.undo_stack.len() > 1)
        {
            let removed = self.undo_stack.remove(0);
            self.undo_cost_units = self
                .undo_cost_units
                .saturating_sub(snapshot_cost(&removed.graph));
        }
        self.redo_stack.clear();
        self.redo_cost_units = 0;
    }

    fn push_redo_snapshot(&mut self, snapshot: WorkflowSnapshot) {
        self.redo_cost_units = self
            .redo_cost_units
            .saturating_add(snapshot_cost(&snapshot.graph));
        self.redo_stack.push(snapshot);
        while self.redo_stack.len() > HISTORY_LIMIT
            || (self.redo_cost_units > HISTORY_MEMORY_UNITS && self.redo_stack.len() > 1)
        {
            let removed = self.redo_stack.remove(0);
            self.redo_cost_units = self
                .redo_cost_units
                .saturating_sub(snapshot_cost(&removed.graph));
        }
    }

    fn restore_snapshot(
        &mut self,
        snapshot: WorkflowSnapshot,
        message: &'static str,
        cx: &mut Context<Self>,
    ) {
        self.document_id = snapshot.document_id;
        self.graph = snapshot.graph;
        self.current_path = snapshot.path;
        self.saved_graph = snapshot.saved_graph;
        self.cv_results.clear();
        self.selected_nodes = snapshot.selected_nodes;
        self.selected_nodes
            .retain(|id| self.graph.node(*id).is_some());
        self.selected_edge = snapshot.selected_edge.filter(|(from, output, to, input)| {
            self.graph.edges.iter().any(|edge| {
                edge.from == *from
                    && edge.output == *output
                    && edge.to == *to
                    && edge.input == *input
            })
        });
        self.selected = if self.selected_edge.is_some() {
            None
        } else {
            snapshot
                .selected
                .filter(|id| self.selected_nodes.contains(id))
                .or_else(|| {
                    self.graph
                        .nodes
                        .iter()
                        .rev()
                        .find(|node| self.selected_nodes.contains(&node.id))
                        .map(|node| node.id)
                })
                .or_else(|| self.graph.nodes.first().map(|node| node.id))
        };
        if let Some(id) = self.selected {
            self.selected_nodes.insert(id);
        }
        self.pending_connection = None;
        self.context_menu = None;
        self.drag_mode = None;
        self.image_editor = None;
        self.clear_preview_caches();
        self.mark_graph_changed();
        self.sync_property_input(cx);
        self.status = message.to_owned();
        self.progress_error = false;
        cx.notify();
    }

    fn undo_graph(&mut self, cx: &mut Context<Self>) {
        let Some(previous) = self.undo_stack.pop() else {
            self.status = "没有可撤销操作".to_owned();
            cx.notify();
            return;
        };
        self.undo_cost_units = self
            .undo_cost_units
            .saturating_sub(snapshot_cost(&previous.graph));
        self.push_redo_snapshot(self.snapshot());
        self.restore_snapshot(previous, "已撤销", cx);
    }

    fn redo_graph(&mut self, cx: &mut Context<Self>) {
        let Some(next) = self.redo_stack.pop() else {
            self.status = "没有可重做操作".to_owned();
            cx.notify();
            return;
        };
        self.redo_cost_units = self
            .redo_cost_units
            .saturating_sub(snapshot_cost(&next.graph));
        let snapshot = self.snapshot();
        self.undo_cost_units = self
            .undo_cost_units
            .saturating_add(snapshot_cost(&snapshot.graph));
        self.undo_stack.push(snapshot);
        while self.undo_stack.len() > HISTORY_LIMIT
            || (self.undo_cost_units > HISTORY_MEMORY_UNITS && self.undo_stack.len() > 1)
        {
            let removed = self.undo_stack.remove(0);
            self.undo_cost_units = self
                .undo_cost_units
                .saturating_sub(snapshot_cost(&removed.graph));
        }
        self.restore_snapshot(next, "已重做", cx);
    }

    fn add_node_at(
        &mut self,
        kind: NodeKind,
        position: (f32, f32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pending_connection = self.pending_connection.clone();
        let viewport = workspace_viewport(window);
        let view = self.canvas_placement_view(
            f32::from(viewport.width),
            (f32::from(viewport.height) - HEADER_HEIGHT).max(1.0),
        );
        let proposed_position = (
            (position.0 - self.pan_x) / self.zoom,
            (position.1 - self.pan_y) / self.zoom,
        );
        let (x, y) = self.find_clear_node_position_in_view(&kind, proposed_position, view);
        let next_id = self
            .graph
            .nodes
            .iter()
            .map(|node| node.id)
            .max()
            .unwrap_or(0)
            + 1;
        self.checkpoint_graph();
        self.graph.next_id = self.graph.next_id.max(next_id);
        let id = self.graph.next_id;
        self.graph.nodes.push(Node {
            id,
            kind,
            x,
            y,
            width: 0.0,
            height: 0.0,
        });
        self.graph.next_id += 1;
        let connected = if let Some((from, output)) = pending_connection {
            if let Some(input) = self.graph.compatible_input(from, &output, id) {
                self.graph
                    .edges
                    .retain(|edge| !(edge.from == from && edge.output == output));
                self.graph.edges.push(Edge {
                    from,
                    output,
                    to: id,
                    input: input.to_owned(),
                });
                true
            } else {
                false
            }
        } else {
            false
        };
        self.selected = Some(id);
        self.selected_edge = None;
        self.selected_nodes.clear();
        self.selected_nodes.insert(id);
        self.pending_connection = None;
        self.context_menu = None;
        window.focus(&self.focus_handle, cx);
        self.sync_property_input(cx);
        self.status = if connected {
            "节点已添加并连接".to_owned()
        } else {
            "节点已添加".to_owned()
        };
        cx.notify();
    }

    fn find_clear_node_position_in_view(
        &self,
        kind: &NodeKind,
        proposed: (f32, f32),
        view: CanvasPlacementView,
    ) -> (f32, f32) {
        let position_bounds = (
            proposed.0,
            proposed.1,
            proposed.0 + NODE_OUTER_WIDTH,
            proposed.1 + node_height(kind),
        );
        if let Some(grid_bounds) = grid_offset_bounds(position_bounds, view.bounds) {
            if let Some(offset) = find_nearest_clear_offset_in_bounds(grid_bounds, |(dx, dy)| {
                let position = (proposed.0 + dx, proposed.1 + dy);
                self.node_position_is_clear(kind, position)
                    && self.node_position_is_unobscured(kind, position, view)
            }) {
                return (proposed.0 + offset.0, proposed.1 + offset.1);
            }
            if let Some(offset) = find_nearest_clear_offset_in_bounds(grid_bounds, |(dx, dy)| {
                self.node_position_is_unobscured(kind, (proposed.0 + dx, proposed.1 + dy), view)
            }) {
                return (proposed.0 + offset.0, proposed.1 + offset.1);
            }
        }

        let offset = find_nearest_clear_offset(|(dx, dy)| {
            let position = (proposed.0 + dx, proposed.1 + dy);
            self.node_position_is_clear(kind, position)
                && self.node_position_is_unobscured(kind, position, view)
        });
        (proposed.0 + offset.0, proposed.1 + offset.1)
    }

    fn find_clear_group_offset_at(
        &self,
        nodes: &[Node],
        center: (f32, f32),
        view: CanvasPlacementView,
    ) -> (f32, f32) {
        let gap = 28.0;
        let left = nodes
            .iter()
            .map(|node| node.x)
            .fold(f32::INFINITY, f32::min);
        let top = nodes
            .iter()
            .map(|node| node.y)
            .fold(f32::INFINITY, f32::min);
        let right = nodes
            .iter()
            .map(|node| node.x + node_width(node))
            .fold(f32::NEG_INFINITY, f32::max);
        let bottom = nodes
            .iter()
            .map(|node| node.y + node_render_height(node))
            .fold(f32::NEG_INFINITY, f32::max);
        let offset = (
            center.0 - (left + right) / 2.0,
            center.1 - (top + bottom) / 2.0,
        );
        let position_bounds = (
            left + offset.0,
            top + offset.1,
            right + offset.0,
            bottom + offset.1,
        );
        if let Some(grid_bounds) = grid_offset_bounds(position_bounds, view.bounds)
            && let Some(adjustment) =
                find_nearest_clear_offset_in_bounds(grid_bounds, |(dx, dy)| {
                    let candidate = (offset.0 + dx, offset.1 + dy);
                    self.group_position_is_clear(nodes, candidate, gap)
                        && self.group_position_is_unobscured(nodes, candidate, view)
                })
        {
            return (offset.0 + adjustment.0, offset.1 + adjustment.1);
        }

        let adjustment = find_nearest_clear_offset(|(dx, dy)| {
            let candidate = (offset.0 + dx, offset.1 + dy);
            self.group_position_is_clear(nodes, candidate, gap)
                && self.group_position_is_unobscured(nodes, candidate, view)
        });
        (offset.0 + adjustment.0, offset.1 + adjustment.1)
    }

    fn group_position_is_clear(&self, nodes: &[Node], offset: (f32, f32), gap: f32) -> bool {
        nodes.iter().all(|source| {
            let position = (source.x + offset.0, source.y + offset.1);
            let width = node_width(source);
            let height = node_render_height(source);
            self.graph.nodes.iter().all(|existing| {
                position.0 + width + gap <= existing.x
                    || existing.x + node_width(existing) + gap <= position.0
                    || position.1 + height + gap <= existing.y
                    || existing.y + node_render_height(existing) + gap <= position.1
            })
        })
    }

    fn group_position_is_unobscured(
        &self,
        nodes: &[Node],
        offset: (f32, f32),
        view: CanvasPlacementView,
    ) -> bool {
        nodes.iter().all(|node| {
            self.node_position_is_unobscured(
                &node.kind,
                (node.x + offset.0, node.y + offset.1),
                view,
            )
        })
    }

    fn node_position_is_unobscured(
        &self,
        kind: &NodeKind,
        position: (f32, f32),
        view: CanvasPlacementView,
    ) -> bool {
        let rect = (
            self.pan_x + position.0 * self.zoom,
            self.pan_y + position.1 * self.zoom,
            self.pan_x + (position.0 + NODE_OUTER_WIDTH) * self.zoom,
            self.pan_y + (position.1 + node_height(kind)) * self.zoom,
        );
        let minimap_left = (view.width - MINIMAP_WIDTH - 12.0).max(8.0);
        let overlays = [
            (
                minimap_left,
                18.0,
                minimap_left + MINIMAP_WIDTH,
                12.0 + MINIMAP_HEIGHT,
            ),
            (12.0, view.height - 56.0, 190.0, view.height),
            (
                view.width - 260.0,
                view.height - 38.0,
                view.width,
                view.height,
            ),
        ];
        !overlays
            .into_iter()
            .any(|overlay| rects_intersect(rect, overlay))
            && !self.context_menu.is_some_and(|(left, top)| {
                rects_intersect(rect, (left, top, left + 236.0, top + 660.0))
            })
    }

    fn canvas_center_world(&self, canvas_width: f32, canvas_height: f32) -> (f32, f32) {
        CanvasViewport {
            pan_x: self.pan_x,
            pan_y: self.pan_y,
            zoom: self.zoom,
        }
        .screen_to_world(canvas_width / 2.0, canvas_height / 2.0)
    }

    fn canvas_world_bounds(&self, canvas_width: f32, canvas_height: f32) -> CanvasWorldBounds {
        let margin = 16.0 / self.zoom;
        (
            (margin - self.pan_x) / self.zoom,
            (margin - self.pan_y) / self.zoom,
            (canvas_width - margin - self.pan_x) / self.zoom,
            (canvas_height - margin - self.pan_y) / self.zoom,
        )
    }

    fn canvas_placement_view(&self, width: f32, height: f32) -> CanvasPlacementView {
        CanvasPlacementView {
            bounds: self.canvas_world_bounds(width, height),
            width,
            height,
        }
    }

    fn current_paste_anchor(&self, canvas_width: f32, canvas_height: f32) -> (f32, f32) {
        let (pointer_x, pointer_y) = self.canvas_pointer;
        let minimap_left = (canvas_width - MINIMAP_WIDTH - 12.0).max(8.0);
        let over_minimap = pointer_x >= minimap_left
            && pointer_x <= minimap_left + MINIMAP_WIDTH
            && pointer_y >= 12.0
            && pointer_y <= 12.0 + MINIMAP_HEIGHT;
        let over_zoom_controls = pointer_x <= 190.0 && pointer_y >= canvas_height - 56.0;
        let over_status = pointer_x >= canvas_width - 260.0 && pointer_y >= canvas_height - 38.0;
        let over_context_menu = self.context_menu.is_some_and(|(left, top)| {
            pointer_x >= left
                && pointer_x <= left + 236.0
                && pointer_y >= top
                && pointer_y <= top + 660.0
        });
        let anchor = if over_minimap || over_zoom_controls || over_status || over_context_menu {
            self.canvas_center_world(canvas_width, canvas_height)
        } else {
            (
                (pointer_x - self.pan_x) / self.zoom,
                (pointer_y - self.pan_y) / self.zoom,
            )
        };
        anchor
    }

    fn node_position_is_clear(&self, kind: &NodeKind, position: (f32, f32)) -> bool {
        let gap = 28.0;
        let height = node_height(kind);
        self.graph.nodes.iter().all(|node| {
            position.0 + NODE_OUTER_WIDTH + gap <= node.x
                || node.x + node_width(node) + gap <= position.0
                || position.1 + height + gap <= node.y
                || node.y + node_render_height(node) + gap <= position.1
        })
    }

    fn new_graph(&mut self, window: &Window, cx: &mut Context<Self>) {
        let viewport = workspace_viewport(window);
        let width = f32::from(viewport.width);
        let height = f32::from(viewport.height);
        if !self.has_unsaved_changes() {
            self.start_new_graph(width, height, cx);
            return;
        }
        let confirm_dialog = rfd::AsyncMessageDialog::new()
            .set_parent(window)
            .set_level(rfd::MessageLevel::Warning)
            .set_title("未保存的更改")
            .set_description("当前工作流已修改。保存后继续新建工作流吗？")
            .set_buttons(rfd::MessageButtons::YesNoCancel);
        let save_dialog = workflow_save_dialog(window);
        cx.spawn(async move |this, cx| match confirm_dialog.show().await {
            rfd::MessageDialogResult::No => {
                let _ = this.update(cx, |this, cx| this.start_new_graph(width, height, cx));
            }
            rfd::MessageDialogResult::Yes => {
                let Ok((graph_snapshot, current_path)) = this.update(cx, |this, _| {
                    (this.graph.clone(), this.current_path.clone())
                }) else {
                    return;
                };
                match save_graph_snapshot(graph_snapshot.clone(), current_path, save_dialog).await {
                    Ok(Some(path)) => {
                        let saved = this
                            .update(cx, |this, cx| {
                                this.record_graph_saved(path, &graph_snapshot, cx)
                            })
                            .unwrap_or(false);
                        if saved {
                            let _ =
                                this.update(cx, |this, cx| this.start_new_graph(width, height, cx));
                        }
                    }
                    Ok(None) => {}
                    Err(error) => {
                        let _ = this.update(cx, |this, cx| {
                            this.status = format!("保存失败：{error}");
                            this.progress_error = true;
                            cx.notify();
                        });
                    }
                }
            }
            rfd::MessageDialogResult::Cancel
            | rfd::MessageDialogResult::Ok
            | rfd::MessageDialogResult::Custom(_) => {}
        })
        .detach();
    }

    fn start_new_graph(&mut self, width: f32, height: f32, cx: &mut Context<Self>) {
        self.checkpoint_graph();
        self.start_document(Graph::new(), None);
        self.selected = Some(1);
        self.pending_connection = None;
        self.context_menu = None;
        self.current_path = None;
        self.fit_graph_to_view(width, height);
        self.selected_nodes.clear();
        self.selected_nodes.insert(1);
        self.sync_property_input(cx);
        self.status = "已新建工作流".to_owned();
        self.progress_error = false;
        cx.notify();
    }

    fn select_node(&mut self, id: u64, cx: &mut Context<Self>) {
        self.selected = Some(id);
        self.selected_edge = None;
        self.selected_nodes.clear();
        self.selected_nodes.insert(id);
        self.refresh_selection_status(false);
        self.sync_property_input(cx);
        cx.notify();
    }

    fn selected_node_ids(&self) -> Vec<u64> {
        self.graph
            .nodes
            .iter()
            .filter(|node| self.selected_nodes.contains(&node.id))
            .map(|node| node.id)
            .collect()
    }

    fn has_deletable_selection(&self) -> bool {
        self.selected_nodes.iter().any(|id| {
            self.graph
                .node(*id)
                .is_some_and(|node| !matches!(&node.kind, NodeKind::Start))
        })
    }

    fn toggle_node_selection(&mut self, id: u64, cx: &mut Context<Self>) {
        self.selected_edge = None;
        if self.selected_nodes.remove(&id) {
            if self.selected == Some(id) {
                self.selected = self
                    .graph
                    .nodes
                    .iter()
                    .rev()
                    .find(|node| self.selected_nodes.contains(&node.id))
                    .map(|node| node.id);
            }
        } else {
            self.selected_nodes.insert(id);
            self.selected = Some(id);
        }
        self.refresh_selection_status(false);
        self.sync_property_input(cx);
        cx.notify();
    }

    fn refresh_selection_status(&mut self, force: bool) {
        if !force && self.status != "就绪" && !self.status.starts_with("已选择") {
            return;
        }
        self.status = if self.selected_nodes.is_empty() {
            if self.selected_edge.is_some() {
                "已选择 1 条连线".to_owned()
            } else {
                "就绪".to_owned()
            }
        } else {
            format!("已选择 {} 个节点", self.selected_nodes.len())
        };
    }

    fn select_all_nodes(&mut self, cx: &mut Context<Self>) {
        self.selected_edge = None;
        self.selected_nodes = self.graph.nodes.iter().map(|node| node.id).collect();
        if !self
            .selected
            .is_some_and(|id| self.selected_nodes.contains(&id))
        {
            self.selected = self.graph.nodes.last().map(|node| node.id);
        }
        self.sync_property_input(cx);
        self.refresh_selection_status(true);
        cx.notify();
    }

    fn sync_property_input(&mut self, cx: &mut Context<Self>) {
        let value = self
            .selected
            .and_then(|id| self.graph.node(id))
            .and_then(|node| node.kind.property_text())
            .unwrap_or_default();
        self.property_input.update(cx, |input, cx| {
            input.set_content_silent(value, cx);
        });
    }

    fn apply_property_text(&mut self, value: String, cx: &mut Context<Self>) {
        let Some(id) = self.selected else {
            return;
        };
        let previous = self.snapshot();
        let previous_value = previous
            .graph
            .node(id)
            .and_then(|node| node.kind.property_text());
        let Some(node) = self.graph.node_mut(id) else {
            return;
        };
        Self::edit_property(&mut node.kind, value);
        let next_value = self
            .graph
            .node(id)
            .and_then(|node| node.kind.property_text());
        if previous_value != next_value {
            self.push_undo_snapshot(previous);
            self.mark_graph_changed();
        }
        cx.notify();
    }

    pub(crate) fn edit_property(kind: &mut NodeKind, value: String) {
        match kind {
            NodeKind::Wait { milliseconds } => {
                if let Ok(value) = value.trim().parse() {
                    *milliseconds = value;
                }
            }
            NodeKind::MoveMouse { x, y } => {
                let mut parts = value.split(',').map(str::trim);
                if let (Some(px), Some(py), None) = (parts.next(), parts.next(), parts.next()) {
                    if let (Ok(next_x), Ok(next_y)) = (px.parse(), py.parse()) {
                        *x = next_x;
                        *y = next_y;
                    }
                }
            }
            NodeKind::MoveMouseRelative { delta_x, delta_y } => {
                let mut parts = value.split(',').map(str::trim);
                if let (Some(px), Some(py), None) = (parts.next(), parts.next(), parts.next())
                    && let (Ok(next_x), Ok(next_y)) = (px.parse(), py.parse())
                {
                    *delta_x = next_x;
                    *delta_y = next_y;
                }
            }
            NodeKind::MoveMouseSmooth { x, y, milliseconds } => {
                let mut parts = value.split(',').map(str::trim);
                if let (Some(px), Some(py), Some(duration), None) =
                    (parts.next(), parts.next(), parts.next(), parts.next())
                    && let (Ok(next_x), Ok(next_y), Ok(next_duration)) =
                        (px.parse(), py.parse(), duration.parse::<u64>())
                {
                    *x = next_x;
                    *y = next_y;
                    *milliseconds = next_duration.clamp(1, 30_000);
                }
            }
            NodeKind::MoveMouseBezier { x, y, milliseconds } => {
                let mut parts = value.split(',').map(str::trim);
                if let (Some(px), Some(py), Some(duration), None) =
                    (parts.next(), parts.next(), parts.next(), parts.next())
                    && let (Ok(next_x), Ok(next_y), Ok(next_duration)) =
                        (px.parse(), py.parse(), duration.parse::<u64>())
                {
                    *x = next_x;
                    *y = next_y;
                    *milliseconds = next_duration.clamp(1, 30_000);
                }
            }
            NodeKind::RandomWait { min_ms, max_ms } => {
                let mut parts = value.split(',').map(str::trim);
                if let (Some(min_text), Some(max_text), None) =
                    (parts.next(), parts.next(), parts.next())
                    && let (Ok(next_min), Ok(next_max)) =
                        (min_text.parse::<u64>(), max_text.parse::<u64>())
                {
                    *min_ms = next_min.min(30_000);
                    *max_ms = next_max.clamp(*min_ms, 30_000);
                }
            }
            NodeKind::DragMouse {
                x, y, milliseconds, ..
            } => {
                let mut parts = value.split(',').map(str::trim);
                if let (Some(px), Some(py), Some(duration), None) =
                    (parts.next(), parts.next(), parts.next(), parts.next())
                    && let (Ok(next_x), Ok(next_y), Ok(next_duration)) =
                        (px.parse(), py.parse(), duration.parse::<u64>())
                {
                    *x = next_x;
                    *y = next_y;
                    *milliseconds = next_duration.clamp(1, 30_000);
                }
            }
            NodeKind::Click { button }
            | NodeKind::ClickMatch { button }
            | NodeKind::MouseDown { button }
            | NodeKind::MouseUp { button }
            | NodeKind::IfMouseButtonDown { button } => {
                if let Some(next_button) = MouseButton::parse(&value) {
                    *button = next_button;
                }
            }
            NodeKind::PressKey { key }
            | NodeKind::KeyDown { key }
            | NodeKind::KeyUp { key }
            | NodeKind::IfKeyDown { key } => {
                if !value.trim().is_empty() && execution::parse_key(&value).is_some() {
                    *key = value.trim().to_owned();
                }
            }
            NodeKind::Hotkey { keys } => {
                let parts = value.split(',').map(str::trim).collect::<Vec<_>>();
                if parts.len() >= 2 && parts.iter().all(|key| execution::parse_key(key).is_some()) {
                    *keys = parts.join(", ");
                }
            }
            NodeKind::TypeText { text } => *text = value,
            NodeKind::Scroll { direction, amount } => {
                let mut parts = value.split(',').map(str::trim);
                if let (Some(direction_text), Some(amount_text), None) =
                    (parts.next(), parts.next(), parts.next())
                    && let (Some(next_direction), Ok(next_amount)) = (
                        ScrollDirection::parse(direction_text),
                        amount_text.parse::<u32>(),
                    )
                {
                    *direction = next_direction;
                    *amount = next_amount.clamp(1, 100);
                }
            }
            NodeKind::FindImage { threshold, .. } => {
                if let Ok(next_threshold) = value.trim().parse::<f32>()
                    && next_threshold.is_finite()
                {
                    *threshold = next_threshold.clamp(0.0, 1.0);
                }
            }
            NodeKind::ImageThreshold { level } | NodeKind::ImageEdges { threshold: level } => {
                if let Ok(next_level) = value.trim().parse::<u8>() {
                    *level = next_level;
                }
            }
            NodeKind::ImageBlur { radius } => {
                if let Ok(next_radius) = value.trim().parse::<u8>() {
                    *radius = next_radius.clamp(1, 8);
                }
            }
            NodeKind::ImageContrast { amount } => {
                if let Ok(next_amount) = value.trim().parse::<i16>() {
                    *amount = next_amount.clamp(-100, 100);
                }
            }
            NodeKind::ImageResize { width, height } => {
                let mut parts = value.split(',').map(str::trim);
                if let (Some(width_text), Some(height_text), None) =
                    (parts.next(), parts.next(), parts.next())
                    && let (Ok(next_width), Ok(next_height)) =
                        (width_text.parse::<u32>(), height_text.parse::<u32>())
                {
                    *width = next_width.clamp(1, 4_096);
                    *height = next_height.clamp(1, 4_096);
                }
            }
            NodeKind::ImageFlip { mode } => {
                if let Some(next_mode) = FlipMode::parse(&value) {
                    *mode = next_mode;
                }
            }
            NodeKind::ImageRotate { degrees } => {
                if let Ok(next_degrees) = value.trim().parse::<u16>()
                    && matches!(next_degrees, 90 | 180 | 270)
                {
                    *degrees = next_degrees;
                }
            }
            NodeKind::ImageMedianBlur { radius }
            | NodeKind::ImageDilate { radius }
            | NodeKind::ImageErode { radius } => {
                if let Ok(next_radius) = value.trim().parse::<u8>() {
                    *radius = next_radius.clamp(1, 7);
                }
            }
            NodeKind::ImageSharpen { amount } => {
                if let Ok(next_amount) = value.trim().parse::<u8>() {
                    *amount = next_amount.clamp(1, 100);
                }
            }
            NodeKind::ImageBrightness { delta } => {
                if let Ok(next_delta) = value.trim().parse::<i16>() {
                    *delta = next_delta.clamp(-100, 100);
                }
            }
            NodeKind::ImageConvolve { kernel } => {
                // 原样写入，由 model::validate 检查是否为 9 个有效系数。
                *kernel = value.trim().to_owned();
            }
            NodeKind::ImageAdaptiveThreshold { block_size, c } => {
                let mut parts = value.split(',').map(str::trim);
                if let (Some(block_text), Some(c_text), None) =
                    (parts.next(), parts.next(), parts.next())
                    && let (Ok(next_block), Ok(next_c)) =
                        (block_text.parse::<u8>(), c_text.parse::<i16>())
                {
                    *block_size = next_block.clamp(3, 51) | 1;
                    *c = next_c.clamp(-50, 50);
                }
            }
            NodeKind::ImageMorphology { mode, radius } => {
                let mut parts = value.split(',').map(str::trim);
                if let (Some(mode_text), Some(radius_text), None) =
                    (parts.next(), parts.next(), parts.next())
                    && let Some(next_mode) = MorphMode::parse(mode_text)
                    && let Ok(next_radius) = radius_text.parse::<u8>()
                {
                    *mode = next_mode;
                    *radius = next_radius.clamp(1, 7);
                }
            }
            NodeKind::MatchMoveSettings { milliseconds, .. } => {
                if let Ok(next_milliseconds) = value.trim().parse::<u64>() {
                    *milliseconds = next_milliseconds.clamp(1, 30_000);
                }
            }
            NodeKind::Repeat { count } => {
                if let Ok(value) = value.trim().parse::<u32>() {
                    *count = value.clamp(1, 1000);
                }
            }
            NodeKind::RepeatWhile { max_iterations } => {
                if let Ok(value) = value.trim().parse::<u32>() {
                    *max_iterations = value.clamp(1, 1_000);
                }
            }
            NodeKind::CheckPixelColor {
                x,
                y,
                color,
                tolerance,
            } => {
                let mut parts = value.split(',').map(str::trim);
                if let (Some(px), Some(py), Some(color_text), Some(tolerance_text), None) = (
                    parts.next(),
                    parts.next(),
                    parts.next(),
                    parts.next(),
                    parts.next(),
                ) && let (Ok(next_x), Ok(next_y)) = (px.parse::<i32>(), py.parse::<i32>())
                    && let Some(next_color) = parse_hex_color(color_text)
                    && let Ok(next_tolerance) = tolerance_text.parse::<u8>()
                {
                    *x = next_x;
                    *y = next_y;
                    *color = next_color;
                    *tolerance = next_tolerance;
                }
            }
            NodeKind::CompareValues {
                left,
                right,
                operator,
            } => {
                let parts = value.split_whitespace().collect::<Vec<_>>();
                if parts.len() == 3
                    && let (Ok(next_left), Ok(next_right), Some(next_operator)) = (
                        parts[0].parse::<i32>(),
                        parts[2].parse::<i32>(),
                        CompareOperator::parse(parts[1]),
                    )
                {
                    *left = next_left.clamp(-1_000, 1_000);
                    *right = next_right.clamp(-1_000, 1_000);
                    *operator = next_operator;
                }
            }
            NodeKind::LaunchApp { path, args } => {
                let trimmed = value.trim();
                if trimmed.is_empty() {
                    *path = String::new();
                    *args = String::new();
                } else if let Some((next_path, next_args)) = trimmed.split_once('|') {
                    *path = next_path.trim().to_owned();
                    *args = next_args.trim().to_owned();
                } else {
                    *path = trimmed.to_owned();
                    *args = String::new();
                }
            }
            NodeKind::SaveImage { path } => {
                *path = value.trim().to_owned();
            }
            NodeKind::Comment { text } => {
                *text = value;
            }
            NodeKind::Start
            | NodeKind::ImageInput { .. }
            | NodeKind::ImageGrayscale
            | NodeKind::ImageInvert
            | NodeKind::ImageEqualize
            | NodeKind::BooleanValue { .. }
            | NodeKind::LogicNot
            | NodeKind::LogicAnd
            | NodeKind::LogicOr
            | NodeKind::IfBoolean
            | NodeKind::ScreenView
            | NodeKind::ImageEdit { .. }
            | NodeKind::MoveToMatch
            | NodeKind::Stop => return,
        }
    }

    fn begin_slider_edit(
        &mut self,
        id: u64,
        field: SliderField,
        value: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.editing_slider.is_some() {
            self.finish_slider_edit(cx);
        }
        self.select_node(id, cx);
        self.editing_slider = Some((id, field, self.snapshot()));
        self.slider_value_input.update(cx, |input, cx| {
            input.set_content_silent(value, cx);
        });
        let slider_value_input = self.slider_value_input.clone();
        window.on_next_frame(move |window, cx| {
            slider_value_input.update(cx, |input, cx| {
                input.focus_handle(cx).focus(window, cx);
                input.select_all(&SelectAll, window, cx);
            });
        });
        cx.notify();
    }

    fn finish_slider_edit(&mut self, cx: &mut Context<Self>) {
        let Some((id, field, before)) = self.editing_slider.take() else {
            return;
        };
        let value = self.slider_value_input.read(cx).content().to_owned();
        if !self.set_slider_value_from_text(id, field, &value) {
            self.status = "参数必须是有效数值".to_owned();
        } else {
            self.sync_property_input(cx);
            if before.graph != self.graph {
                self.push_undo_snapshot(before);
            }
        }
        cx.notify();
    }

    fn finish_slider_edit_and_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing_slider.is_some() {
            self.finish_slider_edit(cx);
        }
        // 任何画布/节点点击都把键盘焦点交还画布根视图，保证 Delete、方向键等快捷键始终可用。
        window.focus(&self.focus_handle, cx);
        // 点击节点/端口等元素时也应关闭右键菜单（子元素会阻止事件冒泡到画布）。
        if self.context_menu.take().is_some() {
            if self.pending_connection.take().is_some() {
                self.status = "连线已取消".to_owned();
            }
            self.menu_search_input.update(cx, |input, cx| {
                input.set_content_silent("", cx);
            });
            cx.notify();
        }
    }

    fn cancel_slider_edit(&mut self, cx: &mut Context<Self>) {
        if let Some((_, _, before)) = self.editing_slider.take() {
            self.restore_snapshot(before, "参数编辑已取消", cx);
        }
    }

    fn set_slider_value_from_text(&mut self, id: u64, field: SliderField, text: &str) -> bool {
        let Some(node) = self.graph.node_mut(id) else {
            return false;
        };
        let value = text.trim();
        match (&mut node.kind, field) {
            (NodeKind::Wait { milliseconds }, SliderField::WaitMilliseconds) => {
                let Ok(value) = value.parse::<u64>() else {
                    return false;
                };
                *milliseconds = value.min(30_000);
            }
            (NodeKind::MoveMouse { x, .. }, SliderField::MouseX)
            | (NodeKind::MoveMouseSmooth { x, .. }, SliderField::MouseX)
            | (NodeKind::MoveMouseBezier { x, .. }, SliderField::MouseX)
            | (NodeKind::DragMouse { x, .. }, SliderField::MouseX) => {
                let Ok(value) = value.parse::<i32>() else {
                    return false;
                };
                *x = value;
            }
            (NodeKind::MoveMouse { y, .. }, SliderField::MouseY)
            | (NodeKind::MoveMouseSmooth { y, .. }, SliderField::MouseY)
            | (NodeKind::MoveMouseBezier { y, .. }, SliderField::MouseY)
            | (NodeKind::DragMouse { y, .. }, SliderField::MouseY) => {
                let Ok(value) = value.parse::<i32>() else {
                    return false;
                };
                *y = value;
            }
            (NodeKind::MoveMouseRelative { delta_x, .. }, SliderField::MouseDeltaX) => {
                let Ok(value) = value.parse::<i32>() else {
                    return false;
                };
                *delta_x = value.clamp(-(RELATIVE_MOVE_RANGE as i32), RELATIVE_MOVE_RANGE as i32);
            }
            (NodeKind::MoveMouseRelative { delta_y, .. }, SliderField::MouseDeltaY) => {
                let Ok(value) = value.parse::<i32>() else {
                    return false;
                };
                *delta_y = value.clamp(-(RELATIVE_MOVE_RANGE as i32), RELATIVE_MOVE_RANGE as i32);
            }
            (
                NodeKind::MoveMouseSmooth { milliseconds, .. }
                | NodeKind::MoveMouseBezier { milliseconds, .. },
                SliderField::MoveMilliseconds,
            ) => {
                let Ok(value) = value.parse::<u64>() else {
                    return false;
                };
                *milliseconds = value.clamp(1, 30_000);
            }
            (NodeKind::Scroll { amount, .. }, SliderField::ScrollAmount) => {
                let Ok(value) = value.parse::<u32>() else {
                    return false;
                };
                *amount = value.clamp(1, 100);
            }
            (NodeKind::FindImage { threshold, .. }, SliderField::MatchThreshold) => {
                let Ok(value) = value.parse::<f32>() else {
                    return false;
                };
                if !value.is_finite() {
                    return false;
                }
                *threshold = value.clamp(0.0, 1.0);
            }
            (
                NodeKind::ImageThreshold { level } | NodeKind::ImageEdges { threshold: level },
                SliderField::ImageLevel,
            ) => {
                let Ok(value) = value.parse::<u8>() else {
                    return false;
                };
                *level = value;
            }
            (NodeKind::ImageBlur { radius }, SliderField::ImageRadius) => {
                let Ok(value) = value.parse::<u8>() else {
                    return false;
                };
                *radius = value.clamp(1, 8);
            }
            (NodeKind::ImageContrast { amount }, SliderField::ImageContrast) => {
                let Ok(value) = value.parse::<i16>() else {
                    return false;
                };
                *amount = value.clamp(-100, 100);
            }
            (NodeKind::ImageResize { width, .. }, SliderField::ResizeWidth) => {
                let Ok(value) = value.parse::<u32>() else {
                    return false;
                };
                *width = value.clamp(1, 4_096);
            }
            (NodeKind::ImageResize { height, .. }, SliderField::ResizeHeight) => {
                let Ok(value) = value.parse::<u32>() else {
                    return false;
                };
                *height = value.clamp(1, 4_096);
            }
            (
                NodeKind::ImageMedianBlur { radius }
                | NodeKind::ImageDilate { radius }
                | NodeKind::ImageErode { radius },
                SliderField::ImageFilterRadius,
            ) => {
                let Ok(value) = value.parse::<u8>() else {
                    return false;
                };
                *radius = value.clamp(1, 7);
            }
            (NodeKind::ImageSharpen { amount }, SliderField::ImageSharpenAmount) => {
                let Ok(value) = value.parse::<u8>() else {
                    return false;
                };
                *amount = value.clamp(1, 100);
            }
            (NodeKind::ImageBrightness { delta }, SliderField::ImageBrightness) => {
                let Ok(value) = value.parse::<i16>() else {
                    return false;
                };
                *delta = value.clamp(-100, 100);
            }
            (NodeKind::ImageAdaptiveThreshold { block_size, .. }, SliderField::AdaptiveBlock) => {
                let Ok(value) = value.parse::<u8>() else {
                    return false;
                };
                *block_size = value.clamp(3, 51) | 1;
            }
            (NodeKind::ImageAdaptiveThreshold { c, .. }, SliderField::AdaptiveC) => {
                let Ok(value) = value.parse::<i16>() else {
                    return false;
                };
                *c = value.clamp(-50, 50);
            }
            (
                NodeKind::MatchMoveSettings { milliseconds, .. },
                SliderField::MoveMatchMilliseconds,
            ) => {
                let Ok(value) = value.parse::<u64>() else {
                    return false;
                };
                *milliseconds = value.clamp(1, 30_000);
            }
            (NodeKind::Repeat { count }, SliderField::RepeatCount)
            | (
                NodeKind::RepeatWhile {
                    max_iterations: count,
                },
                SliderField::RepeatCount,
            ) => {
                let Ok(value) = value.parse::<u32>() else {
                    return false;
                };
                *count = value.clamp(1, 1_000);
            }
            (NodeKind::RandomWait { min_ms, max_ms }, SliderField::RandomMinDelay) => {
                let Ok(value) = value.parse::<u64>() else {
                    return false;
                };
                *min_ms = value.min(*max_ms).min(30_000);
            }
            (NodeKind::RandomWait { min_ms, max_ms }, SliderField::RandomMaxDelay) => {
                let Ok(value) = value.parse::<u64>() else {
                    return false;
                };
                *max_ms = value.clamp(*min_ms, 30_000);
            }
            (NodeKind::DragMouse { milliseconds, .. }, SliderField::DragMilliseconds) => {
                let Ok(value) = value.parse::<u64>() else {
                    return false;
                };
                *milliseconds = value.clamp(1, 30_000);
            }
            (
                NodeKind::ImageEdit {
                    crop_left,
                    crop_right,
                    ..
                },
                SliderField::ImageCropLeft,
            ) => {
                let Ok(value) = value.parse::<u16>() else {
                    return false;
                };
                if value >= *crop_right {
                    return false;
                }
                *crop_left = value.min(999);
            }
            (
                NodeKind::ImageEdit {
                    crop_top,
                    crop_bottom,
                    ..
                },
                SliderField::ImageCropTop,
            ) => {
                let Ok(value) = value.parse::<u16>() else {
                    return false;
                };
                if value >= *crop_bottom {
                    return false;
                }
                *crop_top = value.min(999);
            }
            (
                NodeKind::ImageEdit {
                    crop_right,
                    crop_left,
                    ..
                },
                SliderField::ImageCropRight,
            ) => {
                let Ok(value) = value.parse::<u16>() else {
                    return false;
                };
                if value <= *crop_left {
                    return false;
                }
                *crop_right = value.min(1000);
            }
            (
                NodeKind::ImageEdit {
                    crop_bottom,
                    crop_top,
                    ..
                },
                SliderField::ImageCropBottom,
            ) => {
                let Ok(value) = value.parse::<u16>() else {
                    return false;
                };
                if value <= *crop_top {
                    return false;
                }
                *crop_bottom = value.min(1000);
            }
            (NodeKind::ImageEdit { brush_size, .. }, SliderField::ImageBrushSize) => {
                let Ok(value) = value.parse::<u8>() else {
                    return false;
                };
                *brush_size = value.clamp(1, 64);
            }
            (NodeKind::CompareValues { left, .. }, SliderField::CompareLeft) => {
                let Ok(value) = value.parse::<i32>() else {
                    return false;
                };
                *left = value.clamp(-1000, 1000);
            }
            (NodeKind::CompareValues { right, .. }, SliderField::CompareRight) => {
                let Ok(value) = value.parse::<i32>() else {
                    return false;
                };
                *right = value.clamp(-1000, 1000);
            }
            _ => return false,
        }
        self.mark_graph_changed();
        true
    }

    fn update_slider_from_x(
        &mut self,
        id: u64,
        field: SliderField,
        canvas_x: f32,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(node) = self.graph.node(id) else {
            return false;
        };
        let track_left =
            self.pan_x + node.x * self.zoom + (12.0 + SLIDER_HANDLE_WIDTH / 2.0) * self.zoom;
        let track_width = (node_content_width(node) - 24.0 - SLIDER_HANDLE_WIDTH) * self.zoom;
        let ratio = ((canvas_x - track_left) / track_width).clamp(0.0, 1.0);
        let (minimum, maximum) = match field {
            SliderField::WaitMilliseconds => (0.0, 30_000.0),
            SliderField::MouseX => (0.0, 7_680.0),
            SliderField::MouseY => (0.0, 4_320.0),
            SliderField::MouseDeltaX | SliderField::MouseDeltaY => {
                (-RELATIVE_MOVE_RANGE, RELATIVE_MOVE_RANGE)
            }
            SliderField::MoveMilliseconds => (1.0, 30_000.0),
            SliderField::ScrollAmount => (1.0, 100.0),
            SliderField::MatchThreshold => (0.0, 100.0),
            SliderField::ImageLevel => (0.0, 255.0),
            SliderField::ImageRadius => (1.0, 8.0),
            SliderField::ImageContrast => (-100.0, 100.0),
            SliderField::MoveMatchMilliseconds => (1.0, 30_000.0),
            SliderField::RepeatCount => (1.0, 1_000.0),
            SliderField::RandomMinDelay => (
                0.0,
                match &node.kind {
                    NodeKind::RandomWait { max_ms, .. } => *max_ms as f32,
                    _ => return false,
                },
            ),
            SliderField::RandomMaxDelay => (
                match &node.kind {
                    NodeKind::RandomWait { min_ms, .. } => *min_ms as f32,
                    _ => return false,
                },
                30_000.0,
            ),
            SliderField::DragMilliseconds => (1.0, 30_000.0),
            SliderField::ImageCropLeft => (
                0.0,
                match &node.kind {
                    NodeKind::ImageEdit { crop_right, .. } => f32::from(*crop_right - 1),
                    _ => return false,
                },
            ),
            SliderField::ImageCropTop => (
                0.0,
                match &node.kind {
                    NodeKind::ImageEdit { crop_bottom, .. } => f32::from(*crop_bottom - 1),
                    _ => return false,
                },
            ),
            SliderField::ImageCropRight => (
                match &node.kind {
                    NodeKind::ImageEdit { crop_left, .. } => f32::from(*crop_left + 1),
                    _ => return false,
                },
                1000.0,
            ),
            SliderField::ImageCropBottom => (
                match &node.kind {
                    NodeKind::ImageEdit { crop_top, .. } => f32::from(*crop_top + 1),
                    _ => return false,
                },
                1000.0,
            ),
            SliderField::ImageBrushSize => (1.0, 64.0),
            SliderField::CompareLeft | SliderField::CompareRight => (-1000.0, 1000.0),
            SliderField::ResizeWidth | SliderField::ResizeHeight => (1.0, 4_096.0),
            SliderField::ImageFilterRadius => (1.0, 7.0),
            SliderField::ImageSharpenAmount => (1.0, 100.0),
            SliderField::ImageBrightness => (-100.0, 100.0),
            SliderField::AdaptiveBlock => (3.0, 51.0),
            SliderField::AdaptiveC => (-50.0, 50.0),
        };
        let value = (minimum + ratio * (maximum - minimum)).round();
        let current_value = match (&node.kind, field) {
            (NodeKind::Wait { milliseconds }, SliderField::WaitMilliseconds) => {
                *milliseconds as f32
            }
            (NodeKind::MoveMouse { x, .. }, SliderField::MouseX)
            | (NodeKind::MoveMouseSmooth { x, .. }, SliderField::MouseX)
            | (NodeKind::MoveMouseBezier { x, .. }, SliderField::MouseX)
            | (NodeKind::DragMouse { x, .. }, SliderField::MouseX) => *x as f32,
            (NodeKind::MoveMouse { y, .. }, SliderField::MouseY)
            | (NodeKind::MoveMouseSmooth { y, .. }, SliderField::MouseY)
            | (NodeKind::MoveMouseBezier { y, .. }, SliderField::MouseY)
            | (NodeKind::DragMouse { y, .. }, SliderField::MouseY) => *y as f32,
            (NodeKind::MoveMouseRelative { delta_x, .. }, SliderField::MouseDeltaX) => {
                *delta_x as f32
            }
            (NodeKind::MoveMouseRelative { delta_y, .. }, SliderField::MouseDeltaY) => {
                *delta_y as f32
            }
            (
                NodeKind::MoveMouseSmooth { milliseconds, .. }
                | NodeKind::MoveMouseBezier { milliseconds, .. },
                SliderField::MoveMilliseconds,
            ) => *milliseconds as f32,
            (NodeKind::Scroll { amount, .. }, SliderField::ScrollAmount) => *amount as f32,
            (NodeKind::FindImage { threshold, .. }, SliderField::MatchThreshold) => {
                *threshold * 100.0
            }
            (NodeKind::ImageThreshold { level }, SliderField::ImageLevel)
            | (NodeKind::ImageEdges { threshold: level }, SliderField::ImageLevel) => *level as f32,
            (NodeKind::ImageBlur { radius }, SliderField::ImageRadius) => *radius as f32,
            (NodeKind::ImageContrast { amount }, SliderField::ImageContrast) => *amount as f32,
            (
                NodeKind::MatchMoveSettings { milliseconds, .. },
                SliderField::MoveMatchMilliseconds,
            ) => *milliseconds as f32,
            (NodeKind::Repeat { count }, SliderField::RepeatCount)
            | (
                NodeKind::RepeatWhile {
                    max_iterations: count,
                },
                SliderField::RepeatCount,
            ) => *count as f32,
            (NodeKind::RandomWait { min_ms, .. }, SliderField::RandomMinDelay) => *min_ms as f32,
            (NodeKind::RandomWait { max_ms, .. }, SliderField::RandomMaxDelay) => *max_ms as f32,
            (NodeKind::DragMouse { milliseconds, .. }, SliderField::DragMilliseconds) => {
                *milliseconds as f32
            }
            (NodeKind::ImageEdit { crop_left, .. }, SliderField::ImageCropLeft) => {
                f32::from(*crop_left)
            }
            (NodeKind::ImageEdit { crop_top, .. }, SliderField::ImageCropTop) => {
                f32::from(*crop_top)
            }
            (NodeKind::ImageEdit { crop_right, .. }, SliderField::ImageCropRight) => {
                f32::from(*crop_right)
            }
            (NodeKind::ImageEdit { crop_bottom, .. }, SliderField::ImageCropBottom) => {
                f32::from(*crop_bottom)
            }
            (NodeKind::ImageEdit { brush_size, .. }, SliderField::ImageBrushSize) => {
                f32::from(*brush_size)
            }
            (NodeKind::ImageResize { width, .. }, SliderField::ResizeWidth) => *width as f32,
            (NodeKind::ImageResize { height, .. }, SliderField::ResizeHeight) => *height as f32,
            (
                NodeKind::ImageMedianBlur { radius }
                | NodeKind::ImageDilate { radius }
                | NodeKind::ImageErode { radius },
                SliderField::ImageFilterRadius,
            ) => *radius as f32,
            (NodeKind::ImageSharpen { amount }, SliderField::ImageSharpenAmount) => *amount as f32,
            (NodeKind::ImageBrightness { delta }, SliderField::ImageBrightness) => *delta as f32,
            (NodeKind::ImageAdaptiveThreshold { block_size, .. }, SliderField::AdaptiveBlock) => {
                f32::from(*block_size)
            }
            (NodeKind::ImageAdaptiveThreshold { c, .. }, SliderField::AdaptiveC) => *c as f32,
            (NodeKind::CompareValues { left, .. }, SliderField::CompareLeft) => *left as f32,
            (NodeKind::CompareValues { right, .. }, SliderField::CompareRight) => *right as f32,
            _ => return false,
        };
        if current_value == value {
            return false;
        }
        let Some(node) = self.graph.node_mut(id) else {
            return false;
        };
        match (&mut node.kind, field) {
            (NodeKind::Wait { milliseconds }, SliderField::WaitMilliseconds) => {
                *milliseconds = value as u64;
            }
            (
                NodeKind::MoveMouse { x, .. } | NodeKind::DragMouse { x, .. },
                SliderField::MouseX,
            ) => *x = value as i32,
            (
                NodeKind::MoveMouse { y, .. } | NodeKind::DragMouse { y, .. },
                SliderField::MouseY,
            ) => *y = value as i32,
            (NodeKind::MoveMouseRelative { delta_x, .. }, SliderField::MouseDeltaX) => {
                *delta_x = value as i32;
            }
            (NodeKind::MoveMouseRelative { delta_y, .. }, SliderField::MouseDeltaY) => {
                *delta_y = value as i32;
            }
            (
                NodeKind::MoveMouseSmooth { x, .. } | NodeKind::MoveMouseBezier { x, .. },
                SliderField::MouseX,
            ) => *x = value as i32,
            (
                NodeKind::MoveMouseSmooth { y, .. } | NodeKind::MoveMouseBezier { y, .. },
                SliderField::MouseY,
            ) => *y = value as i32,
            (
                NodeKind::MoveMouseSmooth { milliseconds, .. }
                | NodeKind::MoveMouseBezier { milliseconds, .. },
                SliderField::MoveMilliseconds,
            ) => *milliseconds = value as u64,
            (NodeKind::Scroll { amount, .. }, SliderField::ScrollAmount) => {
                *amount = value as u32;
            }
            (NodeKind::FindImage { threshold, .. }, SliderField::MatchThreshold) => {
                *threshold = value / 100.0;
            }
            (NodeKind::ImageThreshold { level }, SliderField::ImageLevel)
            | (NodeKind::ImageEdges { threshold: level }, SliderField::ImageLevel) => {
                *level = value as u8;
            }
            (NodeKind::ImageBlur { radius }, SliderField::ImageRadius) => *radius = value as u8,
            (NodeKind::ImageContrast { amount }, SliderField::ImageContrast) => {
                *amount = value as i16;
            }
            (
                NodeKind::MatchMoveSettings { milliseconds, .. },
                SliderField::MoveMatchMilliseconds,
            ) => *milliseconds = value as u64,
            (NodeKind::Repeat { count }, SliderField::RepeatCount)
            | (
                NodeKind::RepeatWhile {
                    max_iterations: count,
                },
                SliderField::RepeatCount,
            ) => *count = value as u32,
            (NodeKind::RandomWait { min_ms, .. }, SliderField::RandomMinDelay) => {
                *min_ms = value as u64
            }
            (NodeKind::RandomWait { max_ms, .. }, SliderField::RandomMaxDelay) => {
                *max_ms = value as u64
            }
            (NodeKind::DragMouse { milliseconds, .. }, SliderField::DragMilliseconds) => {
                *milliseconds = value as u64
            }
            (NodeKind::ImageEdit { crop_left, .. }, SliderField::ImageCropLeft) => {
                *crop_left = value as u16
            }
            (NodeKind::ImageEdit { crop_top, .. }, SliderField::ImageCropTop) => {
                *crop_top = value as u16
            }
            (NodeKind::ImageEdit { crop_right, .. }, SliderField::ImageCropRight) => {
                *crop_right = value as u16
            }
            (NodeKind::ImageEdit { crop_bottom, .. }, SliderField::ImageCropBottom) => {
                *crop_bottom = value as u16
            }
            (NodeKind::ImageEdit { brush_size, .. }, SliderField::ImageBrushSize) => {
                *brush_size = value as u8
            }
            (NodeKind::ImageResize { width, .. }, SliderField::ResizeWidth) => {
                *width = value as u32
            }
            (NodeKind::ImageResize { height, .. }, SliderField::ResizeHeight) => {
                *height = value as u32
            }
            (
                NodeKind::ImageMedianBlur { radius }
                | NodeKind::ImageDilate { radius }
                | NodeKind::ImageErode { radius },
                SliderField::ImageFilterRadius,
            ) => *radius = value as u8,
            (NodeKind::ImageSharpen { amount }, SliderField::ImageSharpenAmount) => {
                *amount = value as u8
            }
            (NodeKind::ImageBrightness { delta }, SliderField::ImageBrightness) => {
                *delta = value as i16
            }
            (NodeKind::ImageAdaptiveThreshold { block_size, .. }, SliderField::AdaptiveBlock) => {
                *block_size = (value as u8).clamp(3, 51) | 1
            }
            (NodeKind::ImageAdaptiveThreshold { c, .. }, SliderField::AdaptiveC) => {
                *c = value as i16
            }
            (NodeKind::CompareValues { left, .. }, SliderField::CompareLeft) => {
                *left = value as i32
            }
            (NodeKind::CompareValues { right, .. }, SliderField::CompareRight) => {
                *right = value as i32
            }
            _ => return false,
        }
        if self.selected == Some(id)
            && matches!(
                field,
                SliderField::ScrollAmount
                    | SliderField::RandomMinDelay
                    | SliderField::RandomMaxDelay
                    | SliderField::DragMilliseconds
                    | SliderField::CompareLeft
                    | SliderField::CompareRight
                    | SliderField::ResizeWidth
                    | SliderField::ResizeHeight
                    | SliderField::ImageFilterRadius
                    | SliderField::ImageSharpenAmount
                    | SliderField::ImageBrightness
                    | SliderField::AdaptiveBlock
                    | SliderField::AdaptiveC
            )
        {
            self.sync_property_input(cx);
        }
        self.mark_graph_changed();
        cx.notify();
        true
    }

    fn cycle_scroll_direction(&mut self, id: u64, cx: &mut Context<Self>) {
        if !self
            .graph
            .node(id)
            .is_some_and(|node| matches!(&node.kind, NodeKind::Scroll { .. }))
        {
            return;
        }
        self.checkpoint_graph();
        let Some(node) = self.graph.node_mut(id) else {
            return;
        };
        let NodeKind::Scroll { direction, .. } = &mut node.kind else {
            return;
        };
        *direction = match direction {
            ScrollDirection::Up => ScrollDirection::Down,
            ScrollDirection::Down => ScrollDirection::Left,
            ScrollDirection::Left => ScrollDirection::Right,
            ScrollDirection::Right => ScrollDirection::Up,
        };
        if self.selected == Some(id) {
            self.sync_property_input(cx);
        }
        cx.notify();
    }

    fn cycle_match_move_mode(&mut self, id: u64, cx: &mut Context<Self>) {
        if !self
            .graph
            .node(id)
            .is_some_and(|node| matches!(&node.kind, NodeKind::MatchMoveSettings { .. }))
        {
            return;
        }
        self.checkpoint_graph();
        let Some(Node {
            kind: NodeKind::MatchMoveSettings { mode, .. },
            ..
        }) = self.graph.node_mut(id)
        else {
            return;
        };
        *mode = match mode {
            MatchMoveMode::Straight => MatchMoveMode::Curve,
            MatchMoveMode::Curve => MatchMoveMode::Straight,
        };
        cx.notify();
    }

    fn start_move_position_capture(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.mouse_capture_node.is_some()
            || !self.graph.node(id).is_some_and(|node| {
                matches!(
                    node.kind,
                    NodeKind::MoveMouseSmooth { .. } | NodeKind::MoveMouseBezier { .. }
                )
            })
        {
            return;
        }
        self.mouse_capture_node = Some(id);
        self.status = "请移动鼠标并在目标位置按下任意鼠标键（30 秒内）".to_owned();
        self.progress_error = false;
        cx.notify();
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let capture = executor
                .spawn(async { execution::wait_for_next_mouse_press(Duration::from_secs(30)) });
            let result = capture.await;
            let _ = this.update(cx, |this, cx| {
                if this.mouse_capture_node != Some(id) {
                    return;
                }
                this.mouse_capture_node = None;
                match result {
                    Ok((x, y)) => {
                        let matches_target = this.graph.node(id).is_some_and(|node| {
                            matches!(
                                node.kind,
                                NodeKind::MoveMouseSmooth { .. } | NodeKind::MoveMouseBezier { .. }
                            )
                        });
                        if !matches_target {
                            return;
                        }
                        this.checkpoint_graph();
                        if let Some(node) = this.graph.node_mut(id) {
                            match &mut node.kind {
                                NodeKind::MoveMouseSmooth {
                                    x: node_x,
                                    y: node_y,
                                    ..
                                }
                                | NodeKind::MoveMouseBezier {
                                    x: node_x,
                                    y: node_y,
                                    ..
                                } => {
                                    *node_x = x;
                                    *node_y = y;
                                }
                                _ => {}
                            }
                        }
                        this.sync_property_input(cx);
                        this.status = format!("已记录鼠标位置：{x}, {y}");
                        this.progress_error = false;
                    }
                    Err(error) => {
                        this.status = error;
                        this.progress_error = true;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn cycle_compare_operator(&mut self, id: u64, cx: &mut Context<Self>) {
        if !self
            .graph
            .node(id)
            .is_some_and(|node| matches!(node.kind, NodeKind::CompareValues { .. }))
        {
            return;
        }
        self.checkpoint_graph();
        let Some(node) = self.graph.node_mut(id) else {
            return;
        };
        let NodeKind::CompareValues { operator, .. } = &mut node.kind else {
            return;
        };
        *operator = operator.next();
        if self.selected == Some(id) {
            self.sync_property_input(cx);
        }
        cx.notify();
    }

    fn cycle_boolean_value(&mut self, id: u64, cx: &mut Context<Self>) {
        if !self
            .graph
            .node(id)
            .is_some_and(|node| matches!(node.kind, NodeKind::BooleanValue { .. }))
        {
            return;
        }
        self.checkpoint_graph();
        let Some(node) = self.graph.node_mut(id) else {
            return;
        };
        let NodeKind::BooleanValue { value } = &mut node.kind else {
            return;
        };
        *value = !*value;
        cx.notify();
    }

    fn cycle_flip_mode(&mut self, id: u64, cx: &mut Context<Self>) {
        if !self
            .graph
            .node(id)
            .is_some_and(|node| matches!(node.kind, NodeKind::ImageFlip { .. }))
        {
            return;
        }
        self.checkpoint_graph();
        let Some(node) = self.graph.node_mut(id) else {
            return;
        };
        let NodeKind::ImageFlip { mode } = &mut node.kind else {
            return;
        };
        *mode = mode.next();
        if self.selected == Some(id) {
            self.sync_property_input(cx);
        }
        cx.notify();
    }

    fn cycle_rotate_degrees(&mut self, id: u64, cx: &mut Context<Self>) {
        if !self
            .graph
            .node(id)
            .is_some_and(|node| matches!(node.kind, NodeKind::ImageRotate { .. }))
        {
            return;
        }
        self.checkpoint_graph();
        let Some(node) = self.graph.node_mut(id) else {
            return;
        };
        let NodeKind::ImageRotate { degrees } = &mut node.kind else {
            return;
        };
        *degrees = match *degrees {
            90 => 180,
            180 => 270,
            _ => 90,
        };
        if self.selected == Some(id) {
            self.sync_property_input(cx);
        }
        cx.notify();
    }

    fn cycle_morph_mode(&mut self, id: u64, cx: &mut Context<Self>) {
        if !self
            .graph
            .node(id)
            .is_some_and(|node| matches!(&node.kind, NodeKind::ImageMorphology { .. }))
        {
            return;
        }
        self.checkpoint_graph();
        let Some(node) = self.graph.node_mut(id) else {
            return;
        };
        let NodeKind::ImageMorphology { mode, .. } = &mut node.kind else {
            return;
        };
        *mode = mode.next();
        self.mark_graph_changed();
        cx.notify();
    }

    fn reset_convolve_kernel(&mut self, id: u64, cx: &mut Context<Self>) {
        if !self
            .graph
            .node(id)
            .is_some_and(|node| matches!(node.kind, NodeKind::ImageConvolve { .. }))
        {
            return;
        }
        self.checkpoint_graph();
        if let Some(node) = self.graph.node_mut(id)
            && let NodeKind::ImageConvolve { kernel } = &mut node.kind
        {
            *kernel = ImageConvolveKernel::default_kernel();
        }
        if self.selected == Some(id) {
            self.sync_property_input(cx);
        }
        cx.notify();
    }

    fn choose_app_path(&mut self, id: u64, window: &Window, cx: &mut Context<Self>) {
        if !self
            .graph
            .node(id)
            .is_some_and(|node| matches!(node.kind, NodeKind::LaunchApp { .. }))
        {
            return;
        }
        let dialog = rfd::AsyncFileDialog::new()
            .set_parent(window)
            .add_filter("程序", &["exe", "bat", "cmd", "lnk"])
            .set_title("选择要打开的程序");
        cx.spawn(async move |this, cx| {
            let Some(file) = dialog.pick_file().await else {
                return;
            };
            let path = file.path().to_path_buf();
            let _ = this.update(cx, |this, cx| this.set_app_path(id, path, cx));
        })
        .detach();
    }

    fn set_app_path(&mut self, id: u64, path: PathBuf, cx: &mut Context<Self>) {
        let next_path = path.to_string_lossy().into_owned();
        let current = match self.graph.node(id) {
            Some(Node {
                kind: NodeKind::LaunchApp { path, .. },
                ..
            }) => path.clone(),
            _ => return,
        };
        if current == next_path {
            return;
        }
        self.checkpoint_graph();
        if let Some(node) = self.graph.node_mut(id)
            && let NodeKind::LaunchApp { path, .. } = &mut node.kind
        {
            *path = next_path;
        }
        if self.selected == Some(id) {
            self.sync_property_input(cx);
        }
        self.status = format!("已选择程序：{}", file_name(&path));
        self.progress_error = false;
        cx.notify();
    }

    fn choose_save_path(&mut self, id: u64, window: &Window, cx: &mut Context<Self>) {
        if !self
            .graph
            .node(id)
            .is_some_and(|node| matches!(node.kind, NodeKind::SaveImage { .. }))
        {
            return;
        }
        let dialog = rfd::AsyncFileDialog::new()
            .set_parent(window)
            .add_filter("PNG 图片", &["png"])
            .set_file_name("capture.png")
            .set_title("选择保存位置");
        cx.spawn(async move |this, cx| {
            let Some(file) = dialog.save_file().await else {
                return;
            };
            let path = file.path().to_path_buf();
            let _ = this.update(cx, |this, cx| this.set_save_path(id, path, cx));
        })
        .detach();
    }

    fn set_save_path(&mut self, id: u64, mut path: PathBuf, cx: &mut Context<Self>) {
        if path.extension().is_none() {
            path.set_extension("png");
        }
        let next_path = path.to_string_lossy().into_owned();
        let current = match self.graph.node(id) {
            Some(Node {
                kind: NodeKind::SaveImage { path },
                ..
            }) => path.clone(),
            _ => return,
        };
        if current == next_path {
            return;
        }
        self.checkpoint_graph();
        if let Some(node) = self.graph.node_mut(id)
            && let NodeKind::SaveImage { path } = &mut node.kind
        {
            *path = next_path;
        }
        if self.selected == Some(id) {
            self.sync_property_input(cx);
        }
        self.status = format!("已选择保存位置：{}", file_name(&path));
        self.progress_error = false;
        cx.notify();
    }

    fn open_image_for_edit(&mut self, id: u64, window: &Window, cx: &mut Context<Self>) {
        if !self
            .graph
            .node(id)
            .is_some_and(|node| matches!(node.kind, NodeKind::ImageEdit { .. }))
        {
            return;
        }
        let dialog = rfd::AsyncFileDialog::new()
            .set_parent(window)
            .add_filter("图片", &["png", "jpg", "jpeg", "bmp"])
            .set_title("选择图像");
        cx.spawn(async move |this, cx| {
            let Some(file) = dialog.pick_file().await else {
                return;
            };
            let path = file.path().to_path_buf();
            let _ = this.update(cx, |this, cx| this.insert_image_input_for(id, path, cx));
        })
        .detach();
    }

    fn insert_image_input_for(&mut self, target_id: u64, path: PathBuf, cx: &mut Context<Self>) {
        let (target_x, target_y) = match self.graph.node(target_id) {
            Some(node) if matches!(node.kind, NodeKind::ImageEdit { .. }) => (node.x, node.y),
            _ => return,
        };
        let next_id = self
            .graph
            .nodes
            .iter()
            .map(|node| node.id)
            .max()
            .unwrap_or(0)
            + 1;
        self.checkpoint_graph();
        self.graph.next_id = self.graph.next_id.max(next_id);
        let id = self.graph.next_id;
        self.graph.next_id += 1;
        self.graph.nodes.push(Node {
            id,
            kind: NodeKind::ImageInput {
                path: path.to_string_lossy().into_owned(),
            },
            x: target_x - NODE_OUTER_WIDTH - 110.0,
            y: target_y,
            width: 0.0,
            height: 0.0,
        });
        self.graph.edges.push(Edge {
            from: id,
            output: "image".to_owned(),
            to: target_id,
            input: "image".to_owned(),
        });
        self.selected_nodes.clear();
        self.selected_nodes.insert(id);
        self.selected = Some(id);
        self.status = format!("已添加图像输入：{}", file_name(&path));
        self.progress_error = false;
        self.sync_property_input(cx);
        cx.notify();
    }

    fn begin_property_edit(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if !self
            .graph
            .node(id)
            .is_some_and(|node| node.kind.property_text().is_some())
        {
            return;
        }
        self.select_node(id, cx);
        let focus_handle = self.property_input.focus_handle(cx);
        window.focus(&focus_handle, cx);
        self.property_input.update(cx, |input, cx| {
            input.select_all(&SelectAll, window, cx);
        });
    }

    fn property_editor(&self, node: &Node, zoom: f32, cx: &mut Context<Self>) -> AnyElement {
        div()
            .px(px(12.0 * zoom))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                div()
                    .text_size(px(10.0))
                    .text_color(rgb(COLOR_MUTED))
                    .child(node.kind.property_hint()),
            )
            .child(
                div()
                    .on_mouse_down(
                        UiMouseButton::Left,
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
            .into_any_element()
    }

    #[allow(dead_code)]
    fn image_edit_preview(&self, node: &Node, zoom: f32, cx: &mut Context<Self>) -> AnyElement {
        const PREVIEW_TOP: f32 = 4.0 + 40.0 + 9.0;
        let id = node.id;
        let (brush_size, paint_color, strokes) = match &node.kind {
            NodeKind::ImageEdit {
                brush_size,
                paint_color,
                strokes,
                ..
            } => (*brush_size, *paint_color, strokes.clone()),
            _ => (1, 0xFF_FFFF, Vec::new()),
        };
        let strip_width = (node_content_width(node) - 24.0) * zoom;
        let box_width = strip_width;
        let box_height = 150.0 * zoom;
        let origin_x = self.pan_x + node.x * zoom + 12.0 * zoom;
        let origin_y = self.pan_y + node.y * zoom + PREVIEW_TOP * zoom;
        let stroke_width = (f32::from(brush_size) * zoom).max(1.0);
        let stroke_color = paint_color & 0xFF_FFFF;
        let base_preview = self.image_edit_base_preview(node);
        let pixel_scale = base_preview
            .as_ref()
            .and_then(|path| image::image_dimensions(path).ok())
            .map(|(width, _)| strip_width / (width.max(1) as f32))
            .unwrap_or(zoom);
        let preview_shapes = match &node.kind {
            NodeKind::ImageEdit { shapes, .. } => shapes.clone(),
            _ => Vec::new(),
        };
        let painter = canvas(
            |_, _, _| (),
            move |bounds: Bounds<Pixels>, (), window, _| {
                let paint_origin_x = f32::from(bounds.origin.x);
                let paint_origin_y = f32::from(bounds.origin.y);
                let paint_width = f32::from(bounds.size.width).max(1.0);
                let paint_height = f32::from(bounds.size.height).max(1.0);
                let to_position = move |pixel: (u16, u16)| {
                    (
                        paint_origin_x + f32::from(pixel.0) / 1_000.0 * paint_width,
                        paint_origin_y + f32::from(pixel.1) / 1_000.0 * paint_height,
                    )
                };
                for stroke in &strokes {
                    let Some(first) = stroke.points.first().copied() else {
                        continue;
                    };
                    let (first_x, first_y) = to_position(first);
                    let mut path = PathBuilder::stroke(px(stroke_width));
                    path.move_to(point(px(first_x), px(first_y)));
                    if stroke.points.len() <= 1 {
                        path.line_to(point(px(first_x + stroke_width.max(1.0)), px(first_y)));
                    }
                    for pair in stroke.points.windows(2) {
                        let (next_x, next_y) = to_position(pair[1]);
                        path.line_to(point(px(next_x), px(next_y)));
                    }
                    if let Ok(path) = path.build() {
                        window.paint_path(
                            path,
                            if stroke.erase {
                                rgb(0xE37676).opacity(0.6)
                            } else {
                                rgb(stroke_color)
                            },
                        );
                    }
                }
                for shape in &preview_shapes {
                    paint_editor_shape(
                        window,
                        shape,
                        (paint_origin_x, paint_origin_y),
                        (paint_width, paint_height),
                        pixel_scale,
                    );
                }
            },
        )
        .size_full();
        let preview_layer = preview_image_layer(base_preview, id, "连接图像输入或实时屏幕视图");
        div()
            .id(format!("image-edit-preview-{id}"))
            .relative()
            .mx(px(12.0 * zoom))
            .w(px(box_width))
            .h(px(box_height))
            .overflow_hidden()
            .rounded(px(6.0))
            .border_1()
            .border_color(rgb(COLOR_BORDER))
            .bg(rgb(COLOR_BG))
            .cursor_crosshair()
            .child(
                div()
                    .absolute()
                    .left(px(0.0))
                    .top(px(0.0))
                    .w(px(box_width))
                    .h(px(box_height))
                    .child(preview_layer),
            )
            .child(
                div()
                    .absolute()
                    .left(px(0.0))
                    .top(px(0.0))
                    .w(px(box_width))
                    .h(px(box_height))
                    .child(painter),
            )
            .on_mouse_down(
                UiMouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.finish_slider_edit_and_focus(window, cx);
                    this.select_node(id, cx);
                    if event.click_count >= 2 {
                        this.open_image_editor(id, window, cx);
                        cx.stop_propagation();
                        return;
                    }
                    let (x, y) = canvas_position(event);
                    this.canvas_pointer = (x, y);
                    if this.space_held {
                        this.drag_mode = Some(DragMode::Pan {
                            last_x: x,
                            last_y: y,
                        });
                        cx.stop_propagation();
                        return;
                    }
                    let normalized_x =
                        ((x - origin_x) / box_width * 1_000.0).clamp(0.0, 1_000.0) as u16;
                    let normalized_y =
                        ((y - origin_y) / box_height * 1_000.0).clamp(0.0, 1_000.0) as u16;
                    this.checkpoint_graph();
                    if let Some(node) = this.graph.node_mut(id)
                        && let NodeKind::ImageEdit { strokes, .. } = &mut node.kind
                    {
                        strokes.push(ImageStroke {
                            points: vec![(normalized_x, normalized_y)],
                            erase: false,
                        });
                    }
                    this.drag_mode = Some(DragMode::ImagePaint {
                        id,
                        origin_x,
                        origin_y,
                        width: box_width,
                        height: box_height,
                    });
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .into_any_element()
    }

    fn begin_connection(&mut self, id: u64, output: &str, cx: &mut Context<Self>) {
        self.pending_connection = Some((id, output.to_owned()));
        self.selected = Some(id);
        self.selected_edge = None;
        self.selected_nodes.clear();
        self.selected_nodes.insert(id);
        self.sync_property_input(cx);
        self.status = format!("拖到输入端口并松开（{}）", output_label(output));
        cx.notify();
    }

    fn complete_connection(&mut self, target: u64, input: &str, cx: &mut Context<Self>) {
        let Some((from, output)) = self.pending_connection.take() else {
            self.select_node(target, cx);
            return;
        };
        if from == target {
            self.status = "不能连接到同一节点".to_owned();
            cx.notify();
            return;
        }
        let Some(source_type) = self
            .graph
            .node(from)
            .and_then(|node| node.kind.output_port_type(&output))
        else {
            return;
        };
        if self
            .graph
            .node(target)
            .and_then(|node| node.kind.input_port_type(input))
            != Some(source_type)
        {
            self.status = "输入端口类型不匹配".to_owned();
            cx.notify();
            return;
        }
        if self.graph.edges.iter().any(|edge| {
            edge.from == from && edge.output == output && edge.to == target && edge.input == input
        }) {
            self.status = "连线已存在".to_owned();
            cx.notify();
            return;
        }
        if input == "image" {
            let mut current = Some(from);
            let mut visited = HashSet::new();
            while let Some(id) = current {
                if id == target {
                    self.status = "图像预处理连线不能形成循环".to_owned();
                    cx.notify();
                    return;
                }
                if !visited.insert(id) {
                    break;
                }
                current = self.graph.input_source(id, "image");
            }
        }
        self.checkpoint_graph();
        self.graph
            .edges
            .retain(|edge| !(edge.from == from && edge.output == output));
        if input != "flow" {
            self.graph
                .edges
                .retain(|edge| !(edge.to == target && edge.input == input));
        }
        self.graph.edges.push(Edge {
            from,
            output,
            to: target,
            input: input.to_owned(),
        });
        self.selected = Some(target);
        self.selected_edge = None;
        self.selected_nodes.clear();
        self.selected_nodes.insert(target);
        self.sync_property_input(cx);
        self.status = "连线已更新".to_owned();
        cx.notify();
    }

    fn connection_target_at(&self, pointer: (f32, f32)) -> Option<(u64, String)> {
        let (from, output) = self.pending_connection.as_ref()?;
        let output_type = self.graph.node(*from)?.kind.output_port_type(output)?;
        let radius_squared = PORT_SNAP_RADIUS.powi(2);
        self.graph
            .nodes
            .iter()
            .filter(|node| node.id != *from)
            .flat_map(|node| {
                let positions = input_port_positions(node);
                node.kind
                    .input_ports()
                    .iter()
                    .enumerate()
                    .filter_map(move |(index, input)| {
                        (node.kind.input_port_type(input) == Some(output_type)).then_some((
                            node,
                            positions[index],
                            *input,
                        ))
                    })
            })
            .filter_map(|(node, position, input)| {
                let port_x = self.pan_x + (node.x + position.0) * self.zoom;
                let port_y = self.pan_y + (node.y + position.1) * self.zoom;
                let dx = pointer.0 - port_x;
                let dy = pointer.1 - port_y;
                let distance_squared = dx * dx + dy * dy;
                (distance_squared <= radius_squared)
                    .then_some(((node.id, input.to_owned()), distance_squared))
            })
            .min_by(|left, right| left.1.total_cmp(&right.1))
            .map(|(target, _)| target)
            .or_else(|| {
                // 拖到节点主体（不必精确命中端口）也可完成连接，优先选择尚未占用的输入。
                let over = |node: &Node| {
                    let left = self.pan_x + node.x * self.zoom;
                    let top = self.pan_y + node.y * self.zoom;
                    pointer.0 >= left
                        && pointer.0 <= left + node_width(node) * self.zoom
                        && pointer.1 >= top
                        && pointer.1 <= top + node_render_height(node) * self.zoom
                };
                let compatible = |node: &Node| {
                    node.kind
                        .input_ports()
                        .iter()
                        .filter(|input| node.kind.input_port_type(input) == Some(output_type))
                        .copied()
                        .collect::<Vec<_>>()
                };
                let candidates = self
                    .graph
                    .nodes
                    .iter()
                    .filter(|node| node.id != *from && over(node))
                    .collect::<Vec<_>>();
                candidates
                    .iter()
                    .find_map(|node| {
                        compatible(node)
                            .into_iter()
                            .find(|input| self.graph.input_source(node.id, input).is_none())
                            .map(|input| (node.id, input.to_owned()))
                    })
                    .or_else(|| {
                        candidates.into_iter().find_map(|node| {
                            compatible(node)
                                .into_iter()
                                .next()
                                .map(|input| (node.id, input.to_owned()))
                        })
                    })
            })
    }

    fn edge_at(&self, pointer: (f32, f32)) -> Option<EdgeSelection> {
        self.graph
            .edges
            .iter()
            .filter_map(|edge| {
                let from = self.graph.node(edge.from)?;
                let to = self.graph.node(edge.to)?;
                let port_index = from
                    .kind
                    .output_ports()
                    .iter()
                    .position(|port| *port == edge.output)?;
                let from_position = output_port_positions(from)[port_index];
                let start = (
                    self.pan_x + (from.x + from_position.0) * self.zoom,
                    self.pan_y + (from.y + from_position.1) * self.zoom,
                );
                let input_index = to
                    .kind
                    .input_ports()
                    .iter()
                    .position(|port| *port == edge.input)?;
                let to_position = input_port_positions(to)[input_index];
                let end = (
                    self.pan_x + (to.x + to_position.0) * self.zoom,
                    self.pan_y + (to.y + to_position.1) * self.zoom,
                );
                let (control_a, control_b) = canvas_core::wire_controls(start, end);
                let distance_squared =
                    cubic_wire_distance_squared(pointer, start, control_a, control_b, end);
                (distance_squared <= 11.0_f32.powi(2)).then_some((
                    (edge.from, edge.output.clone(), edge.to, edge.input.clone()),
                    distance_squared,
                ))
            })
            .min_by(|left, right| left.1.total_cmp(&right.1))
            .map(|(edge, _)| edge)
    }

    fn select_edge_at(&mut self, pointer: (f32, f32), cx: &mut Context<Self>) -> bool {
        let Some(selected) = self.edge_at(pointer) else {
            return false;
        };
        self.selected = None;
        self.selected_nodes.clear();
        self.selected_edge = Some(selected);
        self.refresh_selection_status(true);
        self.sync_property_input(cx);
        cx.notify();
        true
    }

    fn disconnect_selected(&mut self, cx: &mut Context<Self>) {
        if let Some((from, output, to, input)) = self.selected_edge.clone() {
            if self.graph.edges.iter().any(|edge| {
                edge.from == from && edge.output == output && edge.to == to && edge.input == input
            }) {
                self.checkpoint_graph();
                self.graph.edges.retain(|edge| {
                    !(edge.from == from
                        && edge.output == output
                        && edge.to == to
                        && edge.input == input)
                });
                self.selected_edge = None;
                self.status = "已断开所选连线".to_owned();
                cx.notify();
            }
            return;
        }
        let ids = self.selected_node_ids();
        if ids.is_empty() {
            return;
        }
        let ids = ids.into_iter().collect::<HashSet<_>>();
        let has_edges = self
            .graph
            .edges
            .iter()
            .any(|edge| ids.contains(&edge.from) || ids.contains(&edge.to));
        if !has_edges {
            return;
        }
        self.checkpoint_graph();
        self.graph
            .edges
            .retain(|edge| !ids.contains(&edge.from) && !ids.contains(&edge.to));
        self.status = if ids.len() == 1 {
            "已断开此节点的全部连线".to_owned()
        } else {
            format!("已断开所选 {} 个节点的连线", ids.len())
        };
        cx.notify();
    }

    fn delete_selected(&mut self, cx: &mut Context<Self>) {
        if self.selected_edge.is_some() {
            self.disconnect_selected(cx);
            return;
        }
        let deletable = self
            .selected_node_ids()
            .into_iter()
            .filter(|id| {
                self.graph
                    .node(*id)
                    .is_some_and(|node| !matches!(&node.kind, NodeKind::Start))
            })
            .collect::<HashSet<_>>();
        if deletable.is_empty() {
            return;
        }
        self.checkpoint_graph();
        self.graph
            .nodes
            .retain(|node| !deletable.contains(&node.id));
        self.graph
            .edges
            .retain(|edge| !deletable.contains(&edge.from) && !deletable.contains(&edge.to));
        self.cv_results.retain(|id, _| !deletable.contains(id));
        self.selected_nodes
            .retain(|id| self.graph.node(*id).is_some());
        if !self
            .selected
            .is_some_and(|id| self.selected_nodes.contains(&id))
        {
            self.selected = self
                .graph
                .nodes
                .iter()
                .rev()
                .find(|node| self.selected_nodes.contains(&node.id))
                .map(|node| node.id);
        }
        self.pending_connection = None;
        self.sync_property_input(cx);
        self.status = if deletable.len() == 1 {
            "节点已删除".to_owned()
        } else {
            format!("已删除 {} 个节点", deletable.len())
        };
        cx.notify();
    }

    fn delete_node(&mut self, id: u64, cx: &mut Context<Self>) {
        if self
            .graph
            .node(id)
            .is_none_or(|node| matches!(node.kind, NodeKind::Start))
        {
            return;
        }
        self.checkpoint_graph();
        self.graph.nodes.retain(|node| node.id != id);
        self.graph
            .edges
            .retain(|edge| edge.from != id && edge.to != id);
        self.cv_results.remove(&id);
        self.selected_nodes.remove(&id);
        if self.selected == Some(id) {
            self.selected = self.graph.nodes.last().map(|node| node.id);
        }
        self.choice_picker = None;
        self.mouse_capture_node = None;
        self.pending_connection = None;
        self.sync_property_input(cx);
        self.status = "节点已删除".to_owned();
        self.progress_error = false;
        cx.notify();
    }

    fn selected_clipboard(&self) -> WorkflowClipboard {
        let sources = self
            .graph
            .nodes
            .iter()
            .filter(|node| {
                self.selected_nodes.contains(&node.id) && !matches!(&node.kind, NodeKind::Start)
            })
            .cloned()
            .collect::<Vec<_>>();
        let source_ids = sources.iter().map(|node| node.id).collect::<HashSet<_>>();
        let edges = self
            .graph
            .edges
            .iter()
            .filter(|edge| source_ids.contains(&edge.from) && source_ids.contains(&edge.to))
            .cloned()
            .collect();
        WorkflowClipboard {
            nodes: sources,
            edges,
        }
    }

    fn copy_selected(&mut self, cx: &mut Context<Self>) {
        let clipboard = self.selected_clipboard();
        if clipboard.nodes.is_empty() {
            if !self.selected_nodes.is_empty() {
                self.status = "开始节点不能复制".to_owned();
                cx.notify();
            }
            return;
        }
        self.status =
            workflow_clipboard_status("复制", clipboard.nodes.len(), clipboard.edges.len());
        self.clipboard = Some(clipboard);
        cx.notify();
    }

    fn cut_selected(&mut self, cx: &mut Context<Self>) {
        let clipboard = self.selected_clipboard();
        if clipboard.nodes.is_empty() {
            if !self.selected_nodes.is_empty() {
                self.status = "开始节点不能剪切".to_owned();
                cx.notify();
            }
            return;
        }
        let node_count = clipboard.nodes.len();
        let edge_count = clipboard.edges.len();
        self.clipboard = Some(clipboard);
        self.delete_selected(cx);
        self.status = workflow_clipboard_status("剪切", node_count, edge_count);
        cx.notify();
    }

    fn paste_clipboard(
        &mut self,
        anchor: (f32, f32),
        view: CanvasPlacementView,
        cx: &mut Context<Self>,
    ) {
        let Some(clipboard) = self.clipboard.clone() else {
            self.status = "没有可粘贴的节点".to_owned();
            cx.notify();
            return;
        };
        self.paste_clipboard_data(clipboard, anchor, view, cx);
    }

    fn duplicate_selected_at(
        &mut self,
        anchor: (f32, f32),
        view: CanvasPlacementView,
        cx: &mut Context<Self>,
    ) {
        let clipboard = self.selected_clipboard();
        if clipboard.nodes.is_empty() {
            if !self.selected_nodes.is_empty() {
                self.status = "开始节点不能复制".to_owned();
                cx.notify();
            }
            return;
        }
        self.clipboard = Some(clipboard.clone());
        self.paste_clipboard_data(clipboard, anchor, view, cx);
    }

    fn paste_clipboard_data(
        &mut self,
        clipboard: WorkflowClipboard,
        anchor: (f32, f32),
        view: CanvasPlacementView,
        cx: &mut Context<Self>,
    ) {
        let sources = clipboard.nodes;
        let internal_edges = clipboard.edges;
        if sources.is_empty() {
            return;
        }

        let node_count = sources.len();
        let edge_count = internal_edges.len();
        self.checkpoint_graph();
        let group_offset =
            (sources.len() > 1).then(|| self.find_clear_group_offset_at(&sources, anchor, view));
        let next_id = self
            .graph
            .nodes
            .iter()
            .map(|node| node.id)
            .max()
            .unwrap_or(0)
            .saturating_add(1);
        self.graph.next_id = self.graph.next_id.max(next_id);
        let mut duplicates = HashSet::new();
        let mut duplicate_ids = HashMap::with_capacity(sources.len());
        let mut active = None;
        for source in sources {
            let (x, y) = if let Some(offset) = group_offset {
                (source.x + offset.0, source.y + offset.1)
            } else {
                let proposed_position = (
                    anchor.0 - node_width(&source) / 2.0,
                    anchor.1 - node_render_height(&source) / 2.0,
                );
                self.find_clear_node_position_in_view(&source.kind, proposed_position, view)
            };
            let id = self.graph.next_id;
            self.graph.next_id = self.graph.next_id.saturating_add(1);
            duplicate_ids.insert(source.id, id);
            self.graph.nodes.push(Node {
                id,
                kind: source.kind,
                x,
                y,
                width: source.width,
                height: source.height,
            });
            duplicates.insert(id);
            active = Some(id);
        }
        for edge in &internal_edges {
            if let (Some(from), Some(to)) = (
                duplicate_ids.get(&edge.from).copied(),
                duplicate_ids.get(&edge.to).copied(),
            ) {
                self.graph.edges.push(Edge {
                    from,
                    output: edge.output.clone(),
                    to,
                    input: edge.input.clone(),
                });
            }
        }
        self.selected = active;
        self.selected_nodes = duplicates;
        self.sync_property_input(cx);
        self.status = workflow_clipboard_status("粘贴", node_count, edge_count);
        cx.notify();
    }

    fn zoom_to(&mut self, next_zoom: f32, anchor_x: f32, anchor_y: f32) {
        let next_zoom = next_zoom.clamp(0.2, 2.4);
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

    fn fit_graph_to_view(&mut self, viewport_width: f32, viewport_height: f32) {
        self.fit_nodes_to_view(None, viewport_width, viewport_height);
    }

    fn fit_selection_to_view(&mut self, viewport_width: f32, viewport_height: f32) -> bool {
        if self.selected_nodes.is_empty() {
            return false;
        }
        let selected_nodes = self.selected_nodes.clone();
        self.fit_nodes_to_view(Some(&selected_nodes), viewport_width, viewport_height);
        true
    }

    fn fit_nodes_to_view(
        &mut self,
        selection: Option<&HashSet<u64>>,
        viewport_width: f32,
        viewport_height: f32,
    ) {
        let nodes = self
            .graph
            .nodes
            .iter()
            .filter(|node| selection.is_none_or(|ids| ids.contains(&node.id)))
            .collect::<Vec<_>>();
        let Some(first) = nodes.first() else {
            return;
        };
        let canvas_width = viewport_width.max(1.0);
        let canvas_height = (viewport_height - HEADER_HEIGHT).max(1.0);
        let (mut min_x, mut min_y, mut max_x, mut max_y) = (
            first.x,
            first.y,
            first.x + node_width(first),
            first.y + node_render_height(first),
        );
        for node in nodes.into_iter().skip(1) {
            min_x = min_x.min(node.x);
            min_y = min_y.min(node.y);
            max_x = max_x.max(node.x + node_width(node));
            max_y = max_y.max(node.y + node_render_height(node));
        }
        let graph_width = (max_x - min_x).max(NODE_OUTER_WIDTH);
        let graph_height = (max_y - min_y).max(130.0);
        let margin = 64.0;

        self.zoom = ((canvas_width - margin * 2.0) / graph_width)
            .min((canvas_height - margin * 2.0) / graph_height)
            .clamp(0.2, 1.9);
        self.pan_x = (canvas_width - graph_width * self.zoom) / 2.0 - min_x * self.zoom;
        self.pan_y = (canvas_height - graph_height * self.zoom) / 2.0 - min_y * self.zoom;
    }

    fn run(&mut self, cx: &mut Context<Self>) {
        if self.is_running {
            if let Some(control) = &self.run_control {
                if self.is_paused {
                    control.store(CONTROL_RUNNING, Ordering::Relaxed);
                    self.is_paused = false;
                    self.status = "继续运行".to_owned();
                } else {
                    control.store(CONTROL_PAUSED, Ordering::Relaxed);
                    self.is_paused = true;
                    self.status = "已暂停".to_owned();
                }
            }
            cx.notify();
            return;
        }

        self.cv_results.clear();
        if let Err(error) = self.graph.validate() {
            self.status = error;
            self.progress_error = true;
            cx.notify();
            return;
        }
        let control = Arc::new(AtomicU8::new(CONTROL_RUNNING));
        let progress = Arc::new(Mutex::new(RunProgress {
            message: "正在启动".to_owned(),
            finished: false,
            failed: false,
            active_node: None,
            cv_results: HashMap::new(),
            cv_revision: 0,
        }));
        self.run_control = Some(control.clone());
        self.progress = progress.clone();
        self.is_running = true;
        self.is_paused = false;
        self.active_node = None;
        self.status = "正在启动".to_owned();
        self.progress_error = false;

        let graph = self.graph.clone();
        let worker_control = control;
        let worker_progress = progress.clone();
        thread::spawn(move || {
            let result = execution::run_graph(graph, worker_control, worker_progress.clone());
            execution::finish_progress(&worker_progress, &result);
        });

        let executor = cx.background_executor().clone();
        // 只在识图结果变化时才克隆 cv_results，避免 100ms 轮询反复复制整个结果表。
        let mut cv_revision_seen = self.cv_results_revision;
        cx.spawn(async move |this, cx| {
            loop {
                executor.timer(Duration::from_millis(100)).await;
                if crate::ui_dialog::is_open() {
                    continue;
                }
                let (message, finished, failed, active_node, cv_results, cv_revision) =
                    match progress.lock() {
                        Ok(state) => {
                            let cv_results = if state.cv_revision == cv_revision_seen {
                                None
                            } else {
                                Some(state.cv_results.clone())
                            };
                            (
                                state.message.clone(),
                                state.finished,
                                state.failed,
                                state.active_node,
                                cv_results,
                                state.cv_revision,
                            )
                        }
                        Err(_) => (String::new(), true, true, None, None, cv_revision_seen),
                    };
                cv_revision_seen = cv_revision;
                let _ = this.update(cx, |this, cx| {
                    this.status = message;
                    this.progress_error = failed;
                    if let Some(cv_results) = cv_results {
                        this.cv_results = cv_results;
                        this.cv_results_revision = cv_revision;
                    }
                    this.active_node = active_node;
                    if finished {
                        this.is_running = false;
                        this.is_paused = false;
                        this.active_node = None;
                        this.run_control = None;
                    }
                    cx.notify();
                });
                if finished {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        if let Some(control) = &self.run_control {
            control.store(CONTROL_STOPPED, Ordering::Relaxed);
        }
        self.is_paused = false;
        self.status = "正在停止".to_owned();
        cx.notify();
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        let modifiers = event.keystroke.modifiers;
        let input_focused = self
            .property_input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window);
        let menu_search_focused = self
            .menu_search_input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window);
        let slider_value_focused = self
            .slider_value_input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window);
        if slider_value_focused && !modifiers.modified() {
            match key {
                "enter" => {
                    self.finish_slider_edit(cx);
                    window.focus(&self.focus_handle, cx);
                    return;
                }
                "escape" => {
                    self.cancel_slider_edit(cx);
                    window.focus(&self.focus_handle, cx);
                    return;
                }
                _ => {}
            }
        }
        let text_input_focused = input_focused || menu_search_focused || slider_value_focused;
        if self.image_editor.is_some() {
            if !event.is_held {
                self.handle_image_editor_key(event, window, cx);
            }
            cx.stop_propagation();
            return;
        }
        let plain_modifiers =
            !modifiers.control && !modifiers.alt && !modifiers.platform && !modifiers.function;
        if event.is_held {
            // 长按方向键连续微调选中节点，不重复写入撤销记录。
            if !text_input_focused
                && plain_modifiers
                && self.context_menu.is_none()
                && self.pending_connection.is_none()
                && self.drag_mode.is_none()
                && !self.selected_nodes.is_empty()
                && matches!(key, "left" | "right" | "up" | "down")
            {
                self.nudge_selected_nodes(key, modifiers.shift, false, cx);
                cx.stop_propagation();
            }
            return;
        }

        if key == "space" && !text_input_focused && plain_modifiers {
            self.space_held = true;
        }
        let secondary =
            (modifiers.control || modifiers.platform) && !modifiers.alt && !modifiers.function;
        let mut handled = false;

        if key == "escape"
            && !modifiers.modified()
            && (self.context_menu.is_some()
                || self.pending_connection.is_some()
                || self.drag_mode.is_some()
                || self.show_help)
        {
            if self.pending_connection.take().is_some() {
                self.status = "连线已取消".to_owned();
            }
            self.context_menu = None;
            self.drag_mode = None;
            self.show_help = false;
            window.focus(&self.focus_handle, cx);
            cx.notify();
            handled = true;
        } else if secondary {
            match key {
                "a" if !text_input_focused && !modifiers.shift => {
                    self.select_all_nodes(cx);
                    handled = true;
                }
                "s" if !modifiers.shift => {
                    self.save_graph(window, cx);
                    handled = true;
                }
                "o" if !modifiers.shift => {
                    self.open_graph(window, cx);
                    handled = true;
                }
                "z" if !text_input_focused => {
                    if modifiers.shift {
                        self.redo_graph(cx);
                    } else {
                        self.undo_graph(cx);
                    }
                    handled = true;
                }
                "y" if !text_input_focused && !modifiers.shift => {
                    self.redo_graph(cx);
                    handled = true;
                }
                "d" if !text_input_focused && !modifiers.shift => {
                    let viewport = workspace_viewport(window);
                    let canvas_width = f32::from(viewport.width);
                    let canvas_height = (f32::from(viewport.height) - HEADER_HEIGHT).max(0.0);
                    let anchor = self.current_paste_anchor(canvas_width, canvas_height);
                    let view = self.canvas_placement_view(canvas_width, canvas_height);
                    self.duplicate_selected_at(anchor, view, cx);
                    handled = true;
                }
                "c" if !text_input_focused && !modifiers.shift => {
                    self.copy_selected(cx);
                    handled = true;
                }
                "x" if !text_input_focused && !modifiers.shift => {
                    self.cut_selected(cx);
                    handled = true;
                }
                "e" if !text_input_focused && !modifiers.shift => {
                    if let Some(id) = self.selected
                        && self
                            .graph
                            .node(id)
                            .is_some_and(|node| matches!(node.kind, NodeKind::ImageEdit { .. }))
                    {
                        self.open_image_editor(id, window, cx);
                        handled = true;
                    }
                }
                "v" if !text_input_focused && !modifiers.shift => {
                    // 剪贴板中有图片时优先粘贴到图像节点，否则按节点剪贴板处理。
                    let clipboard_image = cx
                        .read_from_clipboard()
                        .and_then(|item| clipboard_image_path(item).ok().flatten());
                    if let Some(path) = clipboard_image {
                        let image_target = self.selected.filter(|id| {
                            self.graph.node(*id).is_some_and(|node| {
                                matches!(
                                    node.kind,
                                    NodeKind::ImageInput { .. } | NodeKind::FindImage { .. }
                                )
                            })
                        });
                        if let Some(id) = image_target {
                            self.set_image_path(id, path, cx);
                        } else {
                            let position = self.canvas_pointer;
                            self.add_node_at(
                                NodeKind::ImageInput {
                                    path: path.to_string_lossy().into_owned(),
                                },
                                position,
                                window,
                                cx,
                            );
                        }
                        handled = true;
                    } else {
                        let viewport = workspace_viewport(window);
                        let canvas_width = f32::from(viewport.width);
                        let canvas_height = (f32::from(viewport.height) - HEADER_HEIGHT).max(0.0);
                        let anchor = self.current_paste_anchor(canvas_width, canvas_height);
                        let view = self.canvas_placement_view(canvas_width, canvas_height);
                        self.paste_clipboard(anchor, view, cx);
                        handled = true;
                    }
                }
                "0" if !text_input_focused && !modifiers.shift => {
                    let viewport = workspace_viewport(window);
                    self.fit_graph_to_view(f32::from(viewport.width), f32::from(viewport.height));
                    self.status = "已适配全部节点".to_owned();
                    cx.notify();
                    handled = true;
                }
                "=" | "+" if !text_input_focused && !modifiers.shift => {
                    self.zoom_from_view_center(1.15, window);
                    handled = true;
                }
                "-" if !text_input_focused && !modifiers.shift => {
                    self.zoom_from_view_center(1.0 / 1.15, window);
                    handled = true;
                }
                _ => {}
            }
        } else if !text_input_focused && plain_modifiers {
            match key {
                "f" if !self.selected_nodes.is_empty() => {
                    let viewport = workspace_viewport(window);
                    self.fit_selection_to_view(
                        f32::from(viewport.width),
                        f32::from(viewport.height),
                    );
                    self.status = format!("已聚焦 {} 个节点", self.selected_nodes.len());
                    cx.notify();
                    handled = true;
                }
                "home" => {
                    let viewport = workspace_viewport(window);
                    self.fit_graph_to_view(f32::from(viewport.width), f32::from(viewport.height));
                    self.status = "已适配全部节点".to_owned();
                    cx.notify();
                    handled = true;
                }
                "left" | "right" | "up" | "down" if !self.selected_nodes.is_empty() => {
                    self.nudge_selected_nodes(key, modifiers.shift, true, cx);
                    handled = true;
                }
                "tab" => {
                    self.cycle_selected_node(modifiers.shift, cx);
                    handled = true;
                }
                "enter"
                    if self.context_menu.is_none()
                        && self.pending_connection.is_none()
                        && self
                            .selected
                            .and_then(|id| self.graph.node(id))
                            .is_some_and(|node| node.kind.property_text().is_some()) =>
                {
                    if let Some(id) = self.selected {
                        self.begin_property_edit(id, window, cx);
                        handled = true;
                    }
                }
                "h" | "?" => {
                    self.show_help = !self.show_help;
                    self.status = if self.show_help {
                        "快捷操作面板".to_owned()
                    } else {
                        "就绪".to_owned()
                    };
                    cx.notify();
                    handled = true;
                }
                "/" if modifiers.shift => {
                    self.show_help = !self.show_help;
                    cx.notify();
                    handled = true;
                }
                "m" => {
                    self.show_minimap = !self.show_minimap;
                    self.status = if self.show_minimap {
                        "已显示缩略图".to_owned()
                    } else {
                        "已隐藏缩略图".to_owned()
                    };
                    cx.notify();
                    handled = true;
                }
                "delete" | "backspace"
                    if self.has_deletable_selection() || self.selected_edge.is_some() =>
                {
                    self.delete_selected(cx);
                    handled = true;
                }
                _ => {}
            }
        }

        if handled {
            cx.stop_propagation();
        }
    }

    fn nudge_selected_nodes(
        &mut self,
        key: &str,
        large: bool,
        checkpoint: bool,
        cx: &mut Context<Self>,
    ) {
        let step = if large { 16.0 } else { 4.0 };
        let (dx, dy) = match key {
            "left" => (-step, 0.0),
            "right" => (step, 0.0),
            "up" => (0.0, -step),
            "down" => (0.0, step),
            _ => return,
        };
        let ids = self.selected_node_ids();
        if ids.is_empty() {
            return;
        }
        if checkpoint {
            self.checkpoint_graph();
        }
        for id in &ids {
            if let Some(node) = self.graph.node_mut(*id) {
                node.x += dx;
                node.y += dy;
            }
        }
        self.status = format!("已微调 {} 个节点 · {} px", ids.len(), step as i32);
        cx.notify();
    }

    fn cycle_selected_node(&mut self, reverse: bool, cx: &mut Context<Self>) {
        let count = self.graph.nodes.len();
        if count == 0 {
            return;
        }
        let current = self
            .selected
            .and_then(|id| self.graph.nodes.iter().position(|node| node.id == id));
        let next = match (current, reverse) {
            (Some(index), false) => (index + 1) % count,
            (Some(index), true) => (index + count - 1) % count,
            (None, false) => 0,
            (None, true) => count - 1,
        };
        let id = self.graph.nodes[next].id;
        let title = self.graph.nodes[next].kind.title();
        self.select_node(id, cx);
        self.status = format!("已选择：{title}");
        cx.notify();
    }

    fn zoom_from_view_center(&mut self, factor: f32, window: &Window) {
        let viewport = workspace_viewport(window);
        let center_x = f32::from(viewport.width) / 2.0;
        let center_y = (f32::from(viewport.height) - HEADER_HEIGHT).max(0.0) / 2.0;
        self.zoom_to(self.zoom * factor, center_x, center_y);
    }

    fn confirm_unsaved_changes(&mut self, window: &Window, cx: &mut Context<Self>) -> bool {
        if !self.has_unsaved_changes() {
            return true;
        }
        if self.close_confirm_open {
            return false;
        }
        self.close_confirm_open = true;

        let window_handle = window.window_handle();
        let confirm_dialog = rfd::AsyncMessageDialog::new()
            .set_parent(window)
            .set_level(rfd::MessageLevel::Warning)
            .set_title("未保存的更改")
            .set_description("当前工作流已修改。\n是：保存并继续；否：放弃更改；取消：返回编辑。")
            .set_buttons(rfd::MessageButtons::YesNoCancel);
        let save_dialog = workflow_save_dialog(window);
        cx.spawn(async move |this, cx| match confirm_dialog.show().await {
            rfd::MessageDialogResult::No => {
                let _ = window_handle.update(cx, |_, window, _| window.remove_window());
            }
            rfd::MessageDialogResult::Yes => {
                let Ok((graph_snapshot, current_path)) = this.update(cx, |this, _| {
                    (this.graph.clone(), this.current_path.clone())
                }) else {
                    return;
                };
                match save_graph_snapshot(graph_snapshot.clone(), current_path, save_dialog).await {
                    Ok(Some(path)) => {
                        let saved = this
                            .update(cx, |this, cx| {
                                this.record_graph_saved(path, &graph_snapshot, cx)
                            })
                            .unwrap_or(false);
                        if saved {
                            let _ = window_handle.update(cx, |_, window, _| window.remove_window());
                        } else {
                            let _ = this.update(cx, |this, cx| {
                                this.close_confirm_open = false;
                                cx.notify();
                            });
                        }
                    }
                    Ok(None) => {
                        let _ = this.update(cx, |this, cx| {
                            this.close_confirm_open = false;
                            cx.notify();
                        });
                    }
                    Err(error) => {
                        let _ = this.update(cx, |this, cx| {
                            this.close_confirm_open = false;
                            this.status = format!("保存失败：{error}");
                            this.progress_error = true;
                            cx.notify();
                        });
                    }
                }
            }
            rfd::MessageDialogResult::Cancel
            | rfd::MessageDialogResult::Ok
            | rfd::MessageDialogResult::Custom(_) => {
                let _ = this.update(cx, |this, cx| {
                    this.close_confirm_open = false;
                    cx.notify();
                });
            }
        })
        .detach();
        false
    }

    fn save_graph(&mut self, window: &Window, cx: &mut Context<Self>) {
        if let Some(path) = self.current_path.clone() {
            self.write_graph_to_path(path, cx);
            return;
        }
        let graph_snapshot = self.graph.clone();
        let dialog = workflow_save_dialog(window);
        cx.spawn(async move |this, cx| {
            match save_graph_snapshot(graph_snapshot.clone(), None, dialog).await {
                Ok(Some(path)) => {
                    let _ = this.update(cx, |this, cx| {
                        this.record_graph_saved(path, &graph_snapshot, cx);
                    });
                }
                Ok(None) => {}
                Err(error) => {
                    let _ = this.update(cx, |this, cx| {
                        this.status = format!("保存失败：{error}");
                        this.progress_error = true;
                        cx.notify();
                    });
                }
            }
        })
        .detach();
    }

    fn write_graph_to_path(&mut self, path: PathBuf, cx: &mut Context<Self>) -> bool {
        let graph_snapshot = self.graph.clone();
        let path = ensure_extension(path);
        match write_graph_snapshot(&graph_snapshot, &path) {
            Ok(()) => self.record_graph_saved(path, &graph_snapshot, cx),
            Err(error) => {
                self.status = format!("保存失败：{error}");
                self.progress_error = true;
                cx.notify();
                false
            }
        }
    }

    fn record_graph_saved(
        &mut self,
        path: PathBuf,
        graph_snapshot: &Graph,
        cx: &mut Context<Self>,
    ) -> bool {
        self.current_path = Some(path.clone());
        if self.graph != *graph_snapshot {
            self.status = format!("已保存：{}（仍有未保存更改）", file_name(&path));
            self.progress_error = false;
            cx.notify();
            return false;
        }
        self.mark_current_document_saved();
        self.status = format!("已保存：{}", file_name(&path));
        self.progress_error = false;
        cx.notify();
        true
    }

    fn open_graph(&mut self, window: &Window, cx: &mut Context<Self>) {
        let open_dialog = rfd::AsyncFileDialog::new()
            .set_parent(window)
            .add_filter("KMAuto 工作流", &["kmflow"])
            .set_title("打开工作流");
        let save_dialog = workflow_save_dialog(window);
        let confirm_dialog = rfd::AsyncMessageDialog::new()
            .set_parent(window)
            .set_level(rfd::MessageLevel::Warning)
            .set_title("未保存的更改")
            .set_description("当前工作流已修改。保存后继续打开吗？")
            .set_buttons(rfd::MessageButtons::YesNoCancel);
        let viewport = workspace_viewport(window);
        let width = f32::from(viewport.width);
        let height = f32::from(viewport.height);
        cx.spawn(async move |this, cx| {
            let Some(file) = open_dialog.pick_file().await else {
                return;
            };
            let path = file.path().to_path_buf();
            let result = fs::read(&path)
                .map_err(|error| error.to_string())
                .and_then(|bytes| {
                    serde_json::from_slice::<Graph>(&bytes).map_err(|error| error.to_string())
                })
                .and_then(|graph| graph.validate().map(|()| graph));
            let graph = match result {
                Ok(graph) => graph,
                Err(error) => {
                    let _ = this.update(cx, |this, cx| {
                        this.status = format!("打开失败：{error}");
                        this.progress_error = true;
                        cx.notify();
                    });
                    return;
                }
            };

            let Ok((has_unsaved_changes, graph_snapshot, current_path)) =
                this.update(cx, |this, _| {
                    (
                        this.has_unsaved_changes(),
                        this.graph.clone(),
                        this.current_path.clone(),
                    )
                })
            else {
                return;
            };
            if has_unsaved_changes {
                match confirm_dialog.show().await {
                    rfd::MessageDialogResult::No => {}
                    rfd::MessageDialogResult::Yes => {
                        match save_graph_snapshot(graph_snapshot.clone(), current_path, save_dialog)
                            .await
                        {
                            Ok(Some(saved_path)) => {
                                let saved = this
                                    .update(cx, |this, cx| {
                                        this.record_graph_saved(saved_path, &graph_snapshot, cx)
                                    })
                                    .unwrap_or(false);
                                if !saved {
                                    return;
                                }
                            }
                            Ok(None) => return,
                            Err(error) => {
                                let _ = this.update(cx, |this, cx| {
                                    this.status = format!("保存失败：{error}");
                                    this.progress_error = true;
                                    cx.notify();
                                });
                                return;
                            }
                        }
                    }
                    rfd::MessageDialogResult::Cancel
                    | rfd::MessageDialogResult::Ok
                    | rfd::MessageDialogResult::Custom(_) => return,
                }
            }
            let _ = this.update(cx, move |this, cx| {
                this.install_open_graph(graph, path, width, height, cx);
            });
        })
        .detach();
    }

    fn install_open_graph(
        &mut self,
        graph: Graph,
        path: PathBuf,
        width: f32,
        height: f32,
        cx: &mut Context<Self>,
    ) {
        self.checkpoint_graph();
        self.start_document(graph, Some(path.clone()));
        self.selected = None;
        self.selected_nodes.clear();
        self.fit_graph_to_view(width, height);
        self.pending_connection = None;
        self.context_menu = None;
        self.status = format!("已打开：{}", file_name(&path));
        self.progress_error = false;
        self.sync_property_input(cx);
        cx.notify();
    }

    fn connected_image_path(&self, target_id: u64) -> Option<&str> {
        let mut current = self.graph.input_source(target_id, "image");
        let mut visited = HashSet::new();
        while let Some(source_id) = current {
            if !visited.insert(source_id) {
                return None;
            }
            let source = self.graph.node(source_id)?;
            match &source.kind {
                NodeKind::ImageInput { path } => return Some(path),
                kind if is_image_preprocessing_node(kind) => {
                    current = self.graph.input_source(source_id, "image");
                }
                _ => return None,
            }
        }
        None
    }

    fn image_preview_path(&self, target: &Node, fallback_path: Option<&str>) -> Option<PathBuf> {
        let mut operations = Vec::new();
        match &target.kind {
            NodeKind::ImageInput { path } => {
                return (!path.trim().is_empty()).then(|| PathBuf::from(path));
            }
            NodeKind::ScreenView => return self.screen_preview_path.clone(),
            NodeKind::FindImage { .. } | NodeKind::SaveImage { .. } => {}
            kind => operations.push(image_preprocess_operation(kind)?),
        }

        let mut current = self.graph.input_source(target.id, "image");
        let mut visited = HashSet::new();
        let mut connected_image_path = None;
        while let Some(source_id) = current {
            if !visited.insert(source_id) {
                return None;
            }
            let source = self.graph.node(source_id)?;
            match &source.kind {
                NodeKind::ImageInput { path } => {
                    connected_image_path = Some(path.clone());
                    break;
                }
                NodeKind::ScreenView => {
                    connected_image_path = self
                        .screen_preview_path
                        .as_ref()
                        .map(|path| path.to_string_lossy().into_owned());
                    break;
                }
                kind => {
                    operations.push(image_preprocess_operation(kind)?);
                    current = self.graph.input_source(source_id, "image");
                }
            }
        }
        operations.reverse();
        let source_path = connected_image_path.as_deref().or(fallback_path)?;
        self.preprocessed_preview_path(target.id, source_path, &operations)
    }

    fn preprocessed_preview_path(
        &self,
        node_id: u64,
        source_path: &str,
        operations: &[crate::kmauto::vision::ImagePreprocess],
    ) -> Option<PathBuf> {
        if source_path.trim().is_empty() {
            return None;
        }
        if operations.is_empty() {
            return Some(PathBuf::from(source_path));
        }

        let metadata = {
            // 源文件元数据最多每秒检查一次，避免每帧对每个图像节点做两次文件系统调用。
            let now = Instant::now();
            let mut meta_cache = self.preview_meta_cache.lock().ok();
            let cached = meta_cache.as_ref().and_then(|cache| {
                cache
                    .get(source_path)
                    .and_then(|(length, modified, checked)| {
                        (now.duration_since(*checked) < Duration::from_millis(1000))
                            .then_some((*length, *modified))
                    })
            });
            if let Some(cached) = cached {
                cached
            } else {
                let metadata = fs::metadata(Path::new(source_path)).ok();
                let length = metadata
                    .as_ref()
                    .map(|metadata| metadata.len())
                    .unwrap_or(0);
                let modified = metadata
                    .and_then(|metadata| metadata.modified().ok())
                    .and_then(|modified| modified.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|duration| duration.as_nanos() as u64)
                    .unwrap_or(0);
                if let Some(cache) = meta_cache.as_mut() {
                    if cache.len() > 512 {
                        cache.clear();
                    }
                    cache.insert(source_path.to_owned(), (length, modified, now));
                }
                (length, modified)
            }
        };
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        source_path.hash(&mut hasher);
        metadata.0.hash(&mut hasher);
        metadata.1.hash(&mut hasher);
        operations.hash(&mut hasher);
        let signature = hasher.finish();
        let mut preview_cache = self.image_preview_cache.lock().ok()?;
        if let Some((cached_signature, cached_path)) = preview_cache.get(&node_id)
            && *cached_signature == signature
        {
            return Some(cached_path.clone());
        }
        let preview_path = std::env::temp_dir()
            .join("kmauto-image-previews")
            .join(format!("{}-{signature:016x}.png", node_id));
        if !preview_path.exists() {
            let parent = preview_path.parent()?;
            fs::create_dir_all(parent).ok()?;
            crate::kmauto::vision::write_preprocessed_preview(
                source_path,
                operations,
                &preview_path,
            )
            .ok()?;
        }
        if let Some((_, old_path)) =
            preview_cache.insert(node_id, (signature, preview_path.clone()))
            && old_path != preview_path
        {
            let _ = fs::remove_file(old_path);
        }
        Some(preview_path)
    }

    /// CV 识图「画面输入」端口（"scene"）的预览：沿 scene 端口向上游遍历图像处理链，
    /// 返回预处理后的画面路径。与同一节点的 "image" 模板链预览使用不同的缓存键，
    /// 避免两段链的预览互相覆盖（见 [`scene_preview_cache_key`]）。
    fn scene_preview_path(&self, node: &Node) -> Option<PathBuf> {
        let mut operations = Vec::new();
        let mut current = self.graph.input_source(node.id, "scene");
        let mut visited = HashSet::new();
        let mut source_path = None;
        while let Some(source_id) = current {
            if !visited.insert(source_id) {
                return None;
            }
            let source = self.graph.node(source_id)?;
            match &source.kind {
                NodeKind::ImageInput { path } => {
                    if path.trim().is_empty() {
                        return None;
                    }
                    source_path = Some(path.clone());
                    break;
                }
                NodeKind::ScreenView => {
                    source_path = self
                        .screen_preview_path
                        .as_ref()
                        .map(|path| path.to_string_lossy().into_owned());
                    break;
                }
                NodeKind::FindImage { .. } | NodeKind::SaveImage { .. } => return None,
                kind => {
                    operations.push(image_preprocess_operation(kind)?);
                    current = self.graph.input_source(source_id, "image");
                }
            }
        }
        operations.reverse();
        let source_path = source_path?;
        self.preprocessed_preview_path(scene_preview_cache_key(node.id), &source_path, &operations)
    }

    fn scene_uses_live_screen(&self, node: &Node) -> bool {
        self.graph
            .input_source(node.id, "scene")
            .and_then(|source_id| self.graph.node(source_id))
            .is_some_and(|source| matches!(source.kind, NodeKind::ScreenView))
    }

    fn scene_screen_operations(&self, target_id: u64) -> Option<Vec<ImagePreprocess>> {
        let mut operations = Vec::new();
        let mut current = self.graph.input_source(target_id, "scene");
        let mut visited = HashSet::new();
        while let Some(source_id) = current {
            if !visited.insert(source_id) {
                return None;
            }
            let source = self.graph.node(source_id)?;
            match &source.kind {
                NodeKind::ScreenView => {
                    operations.reverse();
                    return Some(operations);
                }
                NodeKind::ImageInput { .. }
                | NodeKind::FindImage { .. }
                | NodeKind::SaveImage { .. } => {
                    return None;
                }
                kind => {
                    operations.push(image_preprocess_operation(kind)?);
                    current = self.graph.input_source(source_id, "image");
                }
            }
        }
        None
    }

    fn live_scene_preview_requests(&self) -> Vec<LiveScenePreviewRequest> {
        if self.image_editor.is_some() {
            return Vec::new();
        }
        let (canvas_width, canvas_height) = self.canvas_viewport;
        self.graph
            .nodes
            .iter()
            .filter(|node| matches!(node.kind, NodeKind::FindImage { .. }))
            .filter_map(|node| {
                let rect = node_screen_rect(node, self.pan_x, self.pan_y, self.zoom);
                let visible = rect.0 + rect.2 >= -120.0
                    && rect.0 <= canvas_width + 120.0
                    && rect.1 + rect.3 >= -120.0
                    && rect.1 <= canvas_height + 120.0;
                if !visible {
                    return None;
                }
                let operations = self.scene_screen_operations(node.id)?;
                (!operations.is_empty()).then_some(LiveScenePreviewRequest {
                    cache_key: scene_preview_cache_key(node.id),
                    operations,
                })
            })
            .collect()
    }

    /// 图像编辑节点的底图：只应用上游预处理，不包含本节点的手绘层，
    /// 手绘笔画由 `image_edit_preview` 的矢量覆盖层实时绘制。
    fn image_edit_base_preview(&self, node: &Node) -> Option<PathBuf> {
        let mut operations = Vec::new();
        let mut current = self.graph.input_source(node.id, "image");
        let mut visited = HashSet::new();
        let mut source_path = None;
        while let Some(source_id) = current {
            if !visited.insert(source_id) {
                return None;
            }
            let source = self.graph.node(source_id)?;
            match &source.kind {
                NodeKind::ImageInput { path } => {
                    source_path = Some(path.clone());
                    break;
                }
                NodeKind::ScreenView => {
                    source_path = self
                        .screen_preview_path
                        .as_ref()
                        .map(|path| path.to_string_lossy().into_owned());
                    break;
                }
                kind => {
                    operations.push(image_preprocess_operation(kind)?);
                    current = self.graph.input_source(source_id, "image");
                }
            }
        }
        operations.reverse();
        let source_path = source_path?;
        self.preprocessed_preview_path(node.id, &source_path, &operations)
    }

    fn image_chain_has_screen_view(&self, target_id: u64) -> bool {
        let mut current = self.graph.input_source(target_id, "image");
        let mut visited = HashSet::new();
        while let Some(source_id) = current {
            if !visited.insert(source_id) {
                return false;
            }
            let Some(source) = self.graph.node(source_id) else {
                return false;
            };
            match &source.kind {
                NodeKind::ScreenView => return true,
                NodeKind::ImageInput { .. } => return false,
                _ => current = self.graph.input_source(source_id, "image"),
            }
        }
        false
    }

    fn connected_image_source_id(&self, target_id: u64) -> Option<u64> {
        let mut current = self.graph.input_source(target_id, "image");
        let mut visited = HashSet::new();
        while let Some(source_id) = current {
            if !visited.insert(source_id) {
                return None;
            }
            let source = self.graph.node(source_id)?;
            match &source.kind {
                NodeKind::ImageInput { .. } => return Some(source_id),
                kind if is_image_preprocessing_node(kind) => {
                    current = self.graph.input_source(source_id, "image");
                }
                _ => return None,
            }
        }
        None
    }

    fn choose_image(&mut self, id: u64, window: &Window, cx: &mut Context<Self>) {
        let dialog = rfd::AsyncFileDialog::new()
            .set_parent(window)
            .add_filter("图片", &["png", "jpg", "jpeg", "bmp"])
            .set_title("选择图像");
        cx.spawn(async move |this, cx| {
            let Some(file) = dialog.pick_file().await else {
                return;
            };
            let path = file.path().to_path_buf();
            let _ = this.update(cx, |this, cx| this.set_image_path(id, path, cx));
        })
        .detach();
    }

    fn drop_image_on_canvas(
        &mut self,
        paths: &ExternalPaths,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(path) = first_supported_image(paths.paths()) else {
            return;
        };
        let mouse = window.mouse_position();
        let position = (f32::from(mouse.x), f32::from(mouse.y) - HEADER_HEIGHT);
        let world = (
            (position.0 - self.pan_x) / self.zoom,
            (position.1 - self.pan_y) / self.zoom,
        );
        let over_node = self.graph.nodes.iter().any(|node| {
            world.0 >= node.x
                && world.0 <= node.x + node_width(node)
                && world.1 >= node.y
                && world.1 <= node.y + node_render_height(node)
        });
        if over_node {
            return;
        }
        self.pending_connection = None;
        self.add_node_at(
            NodeKind::ImageInput {
                path: path.to_string_lossy().into_owned(),
            },
            position,
            window,
            cx,
        );
    }

    fn has_screen_view(&self) -> bool {
        self.graph
            .nodes
            .iter()
            .any(|node| matches!(node.kind, NodeKind::ScreenView))
    }

    fn scene_chain_has_screen_view(&self, target_id: u64) -> bool {
        let mut current = self.graph.input_source(target_id, "scene");
        let mut visited = HashSet::new();
        while let Some(source_id) = current {
            if !visited.insert(source_id) {
                return false;
            }
            let Some(source) = self.graph.node(source_id) else {
                return false;
            };
            match &source.kind {
                NodeKind::ScreenView => return true,
                NodeKind::ImageInput { .. }
                | NodeKind::FindImage { .. }
                | NodeKind::SaveImage { .. } => {
                    return false;
                }
                _ => current = self.graph.input_source(source_id, "image"),
            }
        }
        false
    }

    fn screen_capture_needed_visible(&self) -> bool {
        if self.image_editor.is_some() {
            return false;
        }
        let (canvas_width, canvas_height) = self.canvas_viewport;
        self.graph.nodes.iter().any(|node| {
            let rect = node_screen_rect(node, self.pan_x, self.pan_y, self.zoom);
            let visible = rect.0 + rect.2 >= -120.0
                && rect.0 <= canvas_width + 120.0
                && rect.1 + rect.3 >= -120.0
                && rect.1 <= canvas_height + 120.0;
            visible
                && (matches!(node.kind, NodeKind::ScreenView)
                    || self.image_chain_has_screen_view(node.id)
                    || self.scene_chain_has_screen_view(node.id))
        })
    }

    fn ensure_screen_capture(&mut self, cx: &mut Context<Self>) {
        if self.screen_capture_active || !self.has_screen_view() {
            return;
        }
        self.screen_capture_active = true;
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let mut last_saved = None;
            loop {
                let (exists, visible, interacting, scene_requests) = this
                    .update(cx, |this, cx| {
                        for image in this.retired_screen_images.drain(..) {
                            cx.drop_image(image, None);
                        }
                        let interacting = this.drag_mode.is_some();
                        (
                            this.has_screen_view(),
                            !interacting && this.screen_capture_needed_visible(),
                            interacting,
                            this.live_scene_preview_requests(),
                        )
                    })
                    .unwrap_or_default();
                if !exists {
                    let _ = this.update(cx, |this, cx| {
                        this.screen_capture_active = false;
                        if let Some(image) = this.screen_preview_image.take() {
                            cx.drop_image(image, None);
                        }
                        for image in this.live_scene_previews.drain() {
                            cx.drop_image(image.1, None);
                        }
                        for image in this.retired_screen_images.drain(..) {
                            cx.drop_image(image, None);
                        }
                    });
                    break;
                }
                if !visible {
                    executor
                        .timer(if interacting {
                            Duration::from_millis(50)
                        } else {
                            Duration::from_millis(250)
                        })
                        .await;
                    continue;
                }

                let started = Instant::now();
                let save_file = last_saved
                    .is_none_or(|last: Instant| last.elapsed() >= SCREEN_PREVIEW_FILE_INTERVAL);
                let capture = executor.spawn(async move {
                    let screenshot = crate::kmauto::vision::capture_first_screen()?;
                    let path = if save_file {
                        Some(crate::kmauto::vision::save_screen_preview_frame(
                            &screenshot,
                        )?)
                    } else {
                        None
                    };
                    let scene_previews = scene_requests
                        .into_iter()
                        .filter_map(|request| {
                            crate::kmauto::vision::preprocessed_screen_preview_render_image(
                                &screenshot,
                                SCREEN_PREVIEW_MAX_DIMENSION,
                                &request.operations,
                            )
                            .ok()
                            .map(|image| (request.cache_key, image))
                        })
                        .collect();
                    let image = crate::kmauto::vision::screen_preview_render_image(
                        screenshot,
                        SCREEN_PREVIEW_MAX_DIMENSION,
                    )?;
                    Ok::<_, String>((image, path, scene_previews))
                });
                let Ok((image, path, scene_previews)) = capture.await else {
                    let remaining = SCREEN_PREVIEW_INTERVAL.saturating_sub(started.elapsed());
                    executor
                        .timer(if remaining.is_zero() {
                            Duration::from_millis(16)
                        } else {
                            remaining
                        })
                        .await;
                    continue;
                };
                if path.is_some() {
                    last_saved = Some(Instant::now());
                }
                let _ = this.update(cx, |this, cx| {
                    for retired in this.retired_screen_images.drain(..) {
                        cx.drop_image(retired, None);
                    }
                    if let Some(retired) = this.screen_preview_image.replace(image) {
                        this.retired_screen_images.push(retired);
                    }
                    let old_scene_previews =
                        std::mem::replace(&mut this.live_scene_previews, scene_previews);
                    this.retired_screen_images
                        .extend(old_scene_previews.into_values());
                    if let Some(path) = path {
                        this.screen_preview_path = Some(path.clone());
                        this.screen_preview_paths.push(path);
                        while this.screen_preview_paths.len() > 3 {
                            let stale = this.screen_preview_paths.remove(0);
                            let _ = fs::remove_file(stale);
                        }
                    }
                    cx.notify();
                });
                let remaining = SCREEN_PREVIEW_INTERVAL.saturating_sub(started.elapsed());
                executor
                    .timer(if remaining.is_zero() {
                        Duration::from_millis(16)
                    } else {
                        remaining
                    })
                    .await;
            }
        })
        .detach();
    }

    fn set_image_path(&mut self, id: u64, path: PathBuf, cx: &mut Context<Self>) {
        if !self.graph.node(id).is_some_and(|node| {
            matches!(
                node.kind,
                NodeKind::FindImage { .. } | NodeKind::ImageInput { .. }
            )
        }) {
            return;
        }
        self.checkpoint_graph();
        if let Some(node) = self.graph.node_mut(id) {
            match &mut node.kind {
                NodeKind::FindImage { template_path, .. } => {
                    *template_path = path.to_string_lossy().into_owned();
                }
                NodeKind::ImageInput { path: image_path } => {
                    *image_path = path.to_string_lossy().into_owned();
                }
                _ => return,
            }
            self.cv_results.clear();
            self.sync_property_input(cx);
            self.status = format!("已选择图像：{}", file_name(&path));
            self.progress_error = false;
            cx.notify();
        }
    }

    fn value_slider(
        &self,
        id: u64,
        field: SliderField,
        label: &'static str,
        value_text: String,
        ratio: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let ratio = ratio.clamp(0.0, 1.0);
        let zoom = self.zoom;
        let handle_width = SLIDER_HANDLE_WIDTH * zoom;
        let rail_width = (self
            .graph
            .node(id)
            .map(node_content_width)
            .unwrap_or(NODE_WIDTH)
            - 24.0
            - SLIDER_HANDLE_WIDTH)
            * zoom;
        let fill_width = rail_width * ratio;
        let handle_left = fill_width;
        let field_key = field.key();
        let editing = self
            .editing_slider
            .as_ref()
            .is_some_and(|(editing_id, editing_field, _)| {
                *editing_id == id && *editing_field == field
            });
        let value_display = if editing {
            div()
                .on_mouse_down(
                    UiMouseButton::Left,
                    cx.listener(|_, _, _, cx| cx.stop_propagation()),
                )
                .child(
                    input(&self.slider_value_input, cx)
                        .id(format!("node-slider-value-{id}-{field_key}"))
                        .w(px(62.0 * zoom))
                        .h(px(19.0 * zoom))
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
            let edit_value = value_text.clone();
            div()
                .id(format!("node-slider-value-{id}-{field_key}"))
                .min_w(px(48.0 * zoom))
                .flex()
                .justify_end()
                .cursor_text()
                .text_color(rgb(COLOR_TEXT))
                .child(value_text)
                .on_mouse_down(
                    UiMouseButton::Left,
                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        let (x, y) = canvas_position(event);
                        if this.space_held {
                            this.drag_mode = Some(DragMode::Pan {
                                last_x: x,
                                last_y: y,
                            });
                        } else {
                            this.begin_slider_edit(id, field, edit_value.clone(), window, cx);
                        }
                        cx.stop_propagation();
                    }),
                )
                .into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .gap(px(3.0))
            .px(px(12.0 * zoom))
            .child(
                div()
                    .flex()
                    .justify_between()
                    .text_size(px(10.0))
                    .text_color(rgb(COLOR_MUTED))
                    .child(label)
                    .child(value_display),
            )
            .child(
                div()
                    .id(format!("node-slider-{id}-{field_key}"))
                    .relative()
                    .w_full()
                    .h(px(12.0 * zoom))
                    .cursor_pointer()
                    .child(
                        div()
                            .absolute()
                            .left(px(handle_width / 2.0))
                            .right(px(handle_width / 2.0))
                            .top(px(4.0 * zoom))
                            .h(px(4.0 * zoom))
                            .rounded_full()
                            .bg(rgb(COLOR_BORDER))
                            .child(
                                div()
                                    .absolute()
                                    .left(px(0.0))
                                    .top(px(0.0))
                                    .w(px(fill_width))
                                    .h(px(4.0 * zoom))
                                    .rounded_full()
                                    .bg(rgb(COLOR_ACCENT)),
                            ),
                    )
                    .child(
                        div()
                            .absolute()
                            .left(px(handle_left))
                            .top(px(1.0 * zoom))
                            .w(px(handle_width))
                            .h(px(handle_width))
                            .rounded_full()
                            .border_1()
                            .border_color(rgb(COLOR_BG))
                            .bg(rgb(COLOR_TEXT)),
                    )
                    .on_mouse_down(
                        UiMouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            this.finish_slider_edit_and_focus(window, cx);
                            let (x, y) = canvas_position(event);
                            if this.space_held {
                                this.drag_mode = Some(DragMode::Pan {
                                    last_x: x,
                                    last_y: y,
                                });
                                cx.stop_propagation();
                                return;
                            }
                            this.select_node(id, cx);
                            let previous = this.snapshot();
                            let before = if this.update_slider_from_x(id, field, x, cx) {
                                this.push_undo_snapshot(previous);
                                None
                            } else {
                                Some(previous)
                            };
                            this.drag_mode = Some(DragMode::Slider { id, field, before });
                            cx.stop_propagation();
                        }),
                    ),
            )
    }

    pub(crate) fn context_menu_choices() -> Vec<ContextMenuChoice> {
        vec![
            (
                "流程",
                "menu-wait",
                "等待",
                NodeKind::Wait { milliseconds: 300 },
            ),
            ("流程", "menu-stop", "结束", NodeKind::Stop),
            (
                "流程",
                "menu-random-wait",
                "随机等待",
                NodeKind::RandomWait {
                    min_ms: 200,
                    max_ms: 800,
                },
            ),
            (
                "流程",
                "menu-comment",
                "注释",
                NodeKind::Comment {
                    text: String::new(),
                },
            ),
            (
                "鼠标",
                "menu-move",
                "移动鼠标",
                NodeKind::MoveMouse { x: 500, y: 300 },
            ),
            (
                "鼠标",
                "menu-move-relative",
                "相对移动",
                NodeKind::MoveMouseRelative {
                    delta_x: 100,
                    delta_y: 0,
                },
            ),
            (
                "鼠标",
                "menu-smooth-move",
                "顺滑移动",
                NodeKind::MoveMouseSmooth {
                    x: 500,
                    y: 300,
                    milliseconds: 500,
                },
            ),
            (
                "鼠标",
                "menu-bezier-move",
                "曲线移动",
                NodeKind::MoveMouseBezier {
                    x: 500,
                    y: 300,
                    milliseconds: 500,
                },
            ),
            (
                "鼠标",
                "menu-click",
                "鼠标点击",
                NodeKind::Click {
                    button: MouseButton::Left,
                },
            ),
            (
                "鼠标",
                "menu-mouse-down",
                "鼠标按下",
                NodeKind::MouseDown {
                    button: MouseButton::Left,
                },
            ),
            (
                "鼠标",
                "menu-mouse-up",
                "鼠标松开",
                NodeKind::MouseUp {
                    button: MouseButton::Left,
                },
            ),
            (
                "鼠标",
                "menu-scroll",
                "滚轮",
                NodeKind::Scroll {
                    direction: ScrollDirection::Down,
                    amount: 3,
                },
            ),
            (
                "鼠标",
                "menu-drag",
                "鼠标拖拽",
                NodeKind::DragMouse {
                    x: 500,
                    y: 300,
                    button: MouseButton::Left,
                    milliseconds: 600,
                },
            ),
            (
                "键盘",
                "menu-key",
                "敲击按键",
                NodeKind::PressKey {
                    key: "A".to_owned(),
                },
            ),
            (
                "键盘",
                "menu-key-down",
                "按键按下",
                NodeKind::KeyDown {
                    key: "A".to_owned(),
                },
            ),
            (
                "键盘",
                "menu-key-up",
                "按键松开",
                NodeKind::KeyUp {
                    key: "A".to_owned(),
                },
            ),
            (
                "键盘",
                "menu-hotkey",
                "按键组合",
                NodeKind::Hotkey {
                    keys: "CTRL, C".to_owned(),
                },
            ),
            (
                "键盘",
                "menu-text",
                "输入文本",
                NodeKind::TypeText {
                    text: String::new(),
                },
            ),
            ("流程", "menu-repeat", "重复", NodeKind::Repeat { count: 3 }),
            (
                "键盘",
                "menu-key-branch",
                "按键判断",
                NodeKind::IfKeyDown {
                    key: "A".to_owned(),
                },
            ),
            (
                "流程",
                "menu-repeat-while",
                "条件循环",
                NodeKind::RepeatWhile {
                    max_iterations: 100,
                },
            ),
            (
                "鼠标",
                "menu-mouse-button-branch",
                "鼠标键判断",
                NodeKind::IfMouseButtonDown {
                    button: MouseButton::Left,
                },
            ),
            (
                "逻辑",
                "menu-boolean-value",
                "布尔值",
                NodeKind::BooleanValue { value: true },
            ),
            ("逻辑", "menu-logic-not", "逻辑非", NodeKind::LogicNot),
            ("逻辑", "menu-logic-and", "逻辑与", NodeKind::LogicAnd),
            ("逻辑", "menu-logic-or", "逻辑或", NodeKind::LogicOr),
            (
                "逻辑",
                "menu-boolean-branch",
                "逻辑判断",
                NodeKind::IfBoolean,
            ),
            (
                "逻辑",
                "menu-compare",
                "数值比较",
                NodeKind::CompareValues {
                    left: 100,
                    right: 50,
                    operator: CompareOperator::GreaterOrEqual,
                },
            ),
            (
                "逻辑",
                "menu-check-pixel",
                "像素颜色判断",
                NodeKind::CheckPixelColor {
                    x: 0,
                    y: 0,
                    color: 0xFF_FFFF,
                    tolerance: 24,
                },
            ),
            (
                "CV 识图",
                "menu-find-image",
                "CV 识图",
                NodeKind::FindImage {
                    template_path: String::new(),
                    threshold: 0.85,
                },
            ),
            (
                "图像",
                "menu-image-input",
                "图像输入",
                NodeKind::ImageInput {
                    path: String::new(),
                },
            ),
            (
                "图像",
                "menu-image-gray",
                "转灰度",
                NodeKind::ImageGrayscale,
            ),
            (
                "图像",
                "menu-image-threshold",
                "二值阈值",
                NodeKind::ImageThreshold { level: 128 },
            ),
            (
                "图像",
                "menu-image-blur",
                "高斯模糊",
                NodeKind::ImageBlur { radius: 2 },
            ),
            (
                "图像",
                "menu-image-edges",
                "边缘提取",
                NodeKind::ImageEdges { threshold: 64 },
            ),
            (
                "图像",
                "menu-image-contrast",
                "对比度",
                NodeKind::ImageContrast { amount: 20 },
            ),
            (
                "图像",
                "menu-image-resize",
                "缩放图像",
                NodeKind::ImageResize {
                    width: 640,
                    height: 480,
                },
            ),
            (
                "图像",
                "menu-image-flip",
                "翻转图像",
                NodeKind::ImageFlip {
                    mode: FlipMode::Horizontal,
                },
            ),
            (
                "图像",
                "menu-image-rotate",
                "旋转图像",
                NodeKind::ImageRotate { degrees: 90 },
            ),
            ("图像", "menu-image-invert", "反色", NodeKind::ImageInvert),
            (
                "图像",
                "menu-image-median",
                "中值滤波",
                NodeKind::ImageMedianBlur { radius: 2 },
            ),
            (
                "图像",
                "menu-image-dilate",
                "膨胀",
                NodeKind::ImageDilate { radius: 1 },
            ),
            (
                "图像",
                "menu-image-erode",
                "腐蚀",
                NodeKind::ImageErode { radius: 1 },
            ),
            (
                "图像",
                "menu-image-sharpen",
                "锐化",
                NodeKind::ImageSharpen { amount: 30 },
            ),
            (
                "图像",
                "menu-image-equalize",
                "直方图均衡",
                NodeKind::ImageEqualize,
            ),
            (
                "图像",
                "menu-image-brightness",
                "亮度调整",
                NodeKind::ImageBrightness { delta: 10 },
            ),
            (
                "图像",
                "menu-image-convolve",
                "自定义卷积",
                NodeKind::ImageConvolve {
                    kernel: ImageConvolveKernel::default_kernel(),
                },
            ),
            (
                "图像",
                "menu-image-adaptive-threshold",
                "自适应阈值",
                NodeKind::ImageAdaptiveThreshold {
                    block_size: 15,
                    c: 5,
                },
            ),
            (
                "图像",
                "menu-image-morphology",
                "形态学开闭",
                NodeKind::ImageMorphology {
                    mode: MorphMode::Open,
                    radius: 1,
                },
            ),
            (
                "图像",
                "menu-screen-view",
                "实时屏幕视图",
                NodeKind::ScreenView,
            ),
            (
                "图像",
                "menu-image-edit",
                "图像编辑",
                NodeKind::ImageEdit {
                    crop_left: 0,
                    crop_top: 0,
                    crop_right: 1000,
                    crop_bottom: 1000,
                    brush_size: 8,
                    paint_color: 0xFF_FFFF,
                    strokes: Vec::new(),
                    shapes: Vec::new(),
                },
            ),
            (
                "图像",
                "menu-save-image",
                "保存图像",
                NodeKind::SaveImage {
                    path: String::new(),
                },
            ),
            (
                "CV 识图",
                "menu-move-to-match",
                "移动到匹配位置",
                NodeKind::MoveToMatch,
            ),
            (
                "CV 识图",
                "menu-match-move-settings",
                "匹配移动设置",
                NodeKind::MatchMoveSettings {
                    mode: MatchMoveMode::Straight,
                    milliseconds: 600,
                },
            ),
            (
                "CV 识图",
                "menu-click-match",
                "点击匹配区域",
                NodeKind::ClickMatch {
                    button: MouseButton::Left,
                },
            ),
            (
                "系统",
                "menu-launch-app",
                "打开程序",
                NodeKind::LaunchApp {
                    path: String::new(),
                    args: String::new(),
                },
            ),
        ]
    }

    fn filtered_context_menu_choices(&self, cx: &mut Context<Self>) -> Vec<ContextMenuChoice> {
        let query = self
            .menu_search_input
            .read(cx)
            .content()
            .trim()
            .to_lowercase();
        let order = Self::menu_category_order();
        let mut choices = Self::context_menu_choices();
        choices.sort_by_key(|choice| {
            order
                .iter()
                .position(|category| *category == choice.0)
                .unwrap_or(usize::MAX)
        });
        choices
            .into_iter()
            .filter(|(category, _, label, _)| {
                query.is_empty()
                    || label.to_lowercase().contains(&query)
                    || category.to_lowercase().contains(&query)
            })
            .collect()
    }

    /// 菜单一级分类（含“最近使用”的展示顺序）。
    fn context_menu_categories() -> Vec<&'static str> {
        Self::menu_category_order().to_vec()
    }

    /// 最近使用伪分类名。
    const MENU_RECENT_CATEGORY: &'static str = "最近使用";

    /// 一级菜单展示的分类：最近使用 + 所有节点分类。
    fn menu_display_categories() -> Vec<&'static str> {
        let mut categories = vec![Self::MENU_RECENT_CATEGORY];
        categories.extend(Self::menu_category_order().iter().copied());
        categories
    }

    fn current_menu_category(&self) -> &'static str {
        let categories = Self::menu_display_categories();
        let index = self.context_menu_category_index.min(categories.len() - 1);
        categories[index]
    }

    /// 某个一级分类下的节点；最近使用按记录顺序返回。
    fn menu_choices_for_category(&self, category: &'static str) -> Vec<ContextMenuChoice> {
        let choices = Self::context_menu_choices();
        if category == Self::MENU_RECENT_CATEGORY {
            let mut result = Vec::new();
            for id in self.recent_menu_ids.iter().take(Self::MENU_RECENT_LIMIT) {
                if let Some(choice) = choices.iter().find(|choice| choice.1 == *id) {
                    result.push(choice.clone());
                }
            }
            return result;
        }
        choices
            .into_iter()
            .filter(|choice| choice.0 == category)
            .collect()
    }

    /// 当前可见（经过搜索过滤或当前二级分类）的节点列表。
    /// `context_menu_selection` 就是该列表的下标；impl Render 的 Enter 处理依赖这一约定。
    fn visible_context_menu_choices(&self, cx: &mut Context<Self>) -> Vec<ContextMenuChoice> {
        let query_is_empty = self.menu_search_input.read(cx).content().trim().is_empty();
        if query_is_empty {
            self.menu_choices_for_category(self.current_menu_category())
        } else {
            self.filtered_context_menu_choices(cx)
        }
    }

    fn set_context_menu_category(&mut self, index: usize, cx: &mut Context<Self>) {
        let count = Self::menu_display_categories().len();
        let index = index.min(count.saturating_sub(1));
        if self.context_menu_category_index != index || self.context_menu_selection != 0 {
            self.context_menu_category_index = index;
            self.context_menu_selection = 0;
            cx.notify();
        }
    }

    fn move_context_menu_selection(
        &mut self,
        delta: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let search_focused = self
            .menu_search_input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window);
        if self.context_menu.is_none() || !search_focused {
            return;
        }
        let count = self.visible_context_menu_choices(cx).len();
        if count == 0 {
            self.context_menu_selection = 0;
        } else {
            let current = self.context_menu_selection % count;
            self.context_menu_selection = if delta < 0 {
                if current == 0 { count - 1 } else { current - 1 }
            } else {
                (current + 1) % count
            };
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn open_context_menu(
        &mut self,
        position: (f32, f32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.context_menu = Some(position);
        // 二级菜单由鼠标悬停展开；哨兵让旧 Enter 分支直接添加当前高亮项。
        self.context_menu_category = Some(Self::MENU_SINGLE_PANE_MARKER);
        self.context_menu_selection = 0;
        self.context_menu_category_index = if self.recent_menu_ids.is_empty() {
            1
        } else {
            0
        };
        self.menu_search_input.update(cx, |input, cx| {
            input.set_content_silent("", cx);
        });
        let search_input = self.menu_search_input.clone();
        window.on_next_frame(move |window, cx| {
            search_input.update(cx, |input, cx| input.focus_handle(cx).focus(window, cx));
        });
    }

    pub(crate) fn choice_picker_options(kind: ChoicePickerKind) -> Vec<ChoiceOption> {
        match kind {
            ChoicePickerKind::MouseButton => vec![
                ChoiceOption {
                    value: "left".to_owned(),
                    label: "左键".to_owned(),
                    search: "left 左键 主键".to_owned(),
                },
                ChoiceOption {
                    value: "right".to_owned(),
                    label: "右键".to_owned(),
                    search: "right 右键 辅助键".to_owned(),
                },
                ChoiceOption {
                    value: "middle".to_owned(),
                    label: "中键".to_owned(),
                    search: "middle 中键 滚轮键".to_owned(),
                },
                ChoiceOption {
                    value: "back".to_owned(),
                    label: "后退键".to_owned(),
                    search: "back 后退 侧键".to_owned(),
                },
                ChoiceOption {
                    value: "forward".to_owned(),
                    label: "前进键".to_owned(),
                    search: "forward 前进 侧键".to_owned(),
                },
            ],
            ChoicePickerKind::Key => {
                let mut options = Vec::with_capacity(140);
                let mut add = |value: String, label: String, search: String| {
                    options.push(ChoiceOption {
                        value,
                        label,
                        search,
                    });
                };
                for letter in b'A'..=b'Z' {
                    let value = (letter as char).to_string();
                    add(value.clone(), value.clone(), format!("{value} letter 字母"));
                }
                for digit in b'0'..=b'9' {
                    let value = (digit as char).to_string();
                    add(value.clone(), value.clone(), format!("{value} number 数字"));
                }
                for number in 1..=24 {
                    let value = format!("F{number}");
                    add(
                        value.clone(),
                        value.clone(),
                        format!("{value} function 功能键"),
                    );
                }
                for number in 0..=9 {
                    let value = format!("NUMPAD{number}");
                    add(
                        value.clone(),
                        format!("小键盘 {number}"),
                        format!("{value} numpad 小键盘 数字"),
                    );
                }
                for (value, label, search) in [
                    ("ENTER", "回车", "enter return 回车"),
                    ("SPACE", "空格", "space 空格"),
                    ("TAB", "Tab", "tab 制表"),
                    ("ESC", "Esc", "escape esc 退出"),
                    ("BACKSPACE", "退格", "backspace 退格"),
                    ("DELETE", "Delete", "delete del 删除"),
                    ("SHIFT", "Shift", "shift 上档"),
                    ("CTRL", "Ctrl", "ctrl control 控制键"),
                    ("ALT", "Alt", "alt 换挡"),
                    ("UP", "方向上", "up arrow 上"),
                    ("DOWN", "方向下", "down arrow 下"),
                    ("LEFT", "方向左", "left arrow 左"),
                    ("RIGHT", "方向右", "right arrow 右"),
                    ("HOME", "Home", "home 行首"),
                    ("END", "End", "end 行尾"),
                    ("PAGEUP", "Page Up", "pageup page up 上翻页"),
                    ("PAGEDOWN", "Page Down", "pagedown page down 下翻页"),
                    ("INSERT", "Insert", "insert ins 插入"),
                    ("PRINTSCREEN", "Print Screen", "printscreen snapshot 截屏"),
                    ("PAUSE", "Pause", "pause 暂停"),
                    ("CAPSLOCK", "Caps Lock", "capslock 大写锁定"),
                    ("NUMLOCK", "Num Lock", "numlock 小键盘锁定"),
                    ("SCROLLLOCK", "Scroll Lock", "scrolllock 滚动锁定"),
                    ("ADD", "小键盘 +", "add numpad 加"),
                    ("SUBTRACT", "小键盘 -", "subtract numpad 减"),
                    ("MULTIPLY", "小键盘 *", "multiply numpad 乘"),
                    ("DIVIDE", "小键盘 /", "divide numpad 除"),
                    ("DECIMAL", "小键盘 .", "decimal numpad 小数点"),
                ] {
                    add(value.to_owned(), label.to_owned(), search.to_owned());
                }
                options
            }
        }
    }

    fn filtered_choice_picker_options(&self, cx: &mut Context<Self>) -> Vec<ChoiceOption> {
        let Some(picker) = self.choice_picker.as_ref() else {
            return Vec::new();
        };
        let query = self
            .menu_search_input
            .read(cx)
            .content()
            .trim()
            .to_lowercase();
        Self::choice_picker_options(picker.kind)
            .into_iter()
            .filter(|option| {
                query.is_empty()
                    || option.label.to_lowercase().contains(&query)
                    || option.value.to_lowercase().contains(&query)
                    || option.search.to_lowercase().contains(&query)
            })
            .collect()
    }

    fn open_choice_picker(
        &mut self,
        node_id: u64,
        kind: ChoicePickerKind,
        position: (f32, f32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = match self.graph.node(node_id).map(|node| &node.kind) {
            Some(NodeKind::Click { button })
            | Some(NodeKind::ClickMatch { button })
            | Some(NodeKind::MouseDown { button })
            | Some(NodeKind::MouseUp { button })
            | Some(NodeKind::DragMouse { button, .. })
            | Some(NodeKind::IfMouseButtonDown { button }) => match button {
                MouseButton::Left => "left",
                MouseButton::Right => "right",
                MouseButton::Middle => "middle",
                MouseButton::Back => "back",
                MouseButton::Forward => "forward",
            }
            .to_owned(),
            Some(NodeKind::PressKey { key })
            | Some(NodeKind::KeyDown { key })
            | Some(NodeKind::KeyUp { key })
            | Some(NodeKind::IfKeyDown { key }) => key.clone(),
            _ => String::new(),
        };
        let options = Self::choice_picker_options(kind);
        let selected = options
            .iter()
            .position(|option| option.value.eq_ignore_ascii_case(&current))
            .unwrap_or(0);
        self.context_menu = None;
        self.choice_picker = Some(ChoicePickerState {
            node_id,
            kind,
            position,
            selected,
        });
        self.menu_search_input.update(cx, |input, cx| {
            input.set_content_silent("", cx);
        });
        let search_input = self.menu_search_input.clone();
        window.on_next_frame(move |window, cx| {
            search_input.update(cx, |input, cx| input.focus_handle(cx).focus(window, cx));
        });
        self.status = match kind {
            ChoicePickerKind::MouseButton => "选择鼠标按键，可输入搜索".to_owned(),
            ChoicePickerKind::Key => "选择键盘按键，可输入搜索".to_owned(),
        };
        cx.notify();
    }

    fn move_choice_picker_selection(
        &mut self,
        delta: isize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focused = self
            .menu_search_input
            .read(cx)
            .focus_handle(cx)
            .is_focused(window);
        if self.choice_picker.is_none() || !focused {
            return;
        }
        let count = self.filtered_choice_picker_options(cx).len();
        if let Some(picker) = self.choice_picker.as_mut() {
            picker.selected = if count == 0 {
                0
            } else if delta < 0 {
                (picker.selected + count - 1) % count
            } else {
                (picker.selected + 1) % count
            };
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn apply_choice_picker_selection(&mut self, cx: &mut Context<Self>) {
        let Some(picker) = self.choice_picker.as_ref() else {
            return;
        };
        let node_id = picker.node_id;
        let kind = picker.kind;
        let options = self.filtered_choice_picker_options(cx);
        let Some(option) = options.get(picker.selected).cloned() else {
            return;
        };
        if self.graph.node(node_id).is_none() {
            self.choice_picker = None;
            return;
        }
        self.checkpoint_graph();
        let Some(node) = self.graph.node_mut(node_id) else {
            return;
        };
        let changed = match (kind, &mut node.kind) {
            (
                ChoicePickerKind::MouseButton,
                NodeKind::Click { button }
                | NodeKind::ClickMatch { button }
                | NodeKind::MouseDown { button }
                | NodeKind::MouseUp { button }
                | NodeKind::DragMouse { button, .. }
                | NodeKind::IfMouseButtonDown { button },
            ) => {
                if let Some(next) = MouseButton::parse(&option.value) {
                    *button = next;
                    true
                } else {
                    false
                }
            }
            (
                ChoicePickerKind::Key,
                NodeKind::PressKey { key }
                | NodeKind::KeyDown { key }
                | NodeKind::KeyUp { key }
                | NodeKind::IfKeyDown { key },
            ) => {
                if execution::parse_key(&option.value).is_some() {
                    *key = option.value.clone();
                    true
                } else {
                    false
                }
            }
            _ => false,
        };
        if !changed {
            return;
        }
        self.choice_picker = None;
        self.menu_search_input.update(cx, |input, cx| {
            input.set_content_silent("", cx);
        });
        self.status = format!("已选择：{}", option.label);
        self.progress_error = false;
        self.sync_property_input(cx);
        cx.notify();
    }

    fn close_choice_picker(&mut self, cx: &mut Context<Self>) {
        if self.choice_picker.take().is_some() {
            self.menu_search_input.update(cx, |input, cx| {
                input.set_content_silent("", cx);
            });
            self.status = "已关闭选择列表".to_owned();
            cx.notify();
        }
    }

    fn render_context_menu(
        &self,
        position: (f32, f32),
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let query = self
            .menu_search_input
            .read(cx)
            .content()
            .trim()
            .to_lowercase();
        let query_is_empty = query.is_empty();
        let visible = self.visible_context_menu_choices(cx);
        let total = visible.len();
        let selected = self.context_menu_selection.min(total.saturating_sub(1));
        let selected_label = visible.get(selected).map(|choice| choice.2).unwrap_or("—");
        let categories = Self::menu_display_categories();
        let active_index = self.context_menu_category_index.min(categories.len() - 1);
        let active_category = categories[active_index];
        let catalog = Self::context_menu_choices();

        // 一级分类列：悬停即展开右侧二级菜单，一级/二级同时可见。
        let mut category_rows = div()
            .id("context-menu-categories")
            .w_full()
            .flex()
            .flex_col()
            .gap(px(2.0));
        for (index, category) in categories.iter().enumerate() {
            let category = *category;
            let count = if category == Self::MENU_RECENT_CATEGORY {
                self.recent_menu_ids.len().min(Self::MENU_RECENT_LIMIT)
            } else {
                catalog.iter().filter(|choice| choice.0 == category).count()
            };
            let active = index == active_index;
            let color = Self::menu_category_color(category);
            category_rows = category_rows.child(
                div()
                    .id(format!("context-menu-category-{index}"))
                    .w_full()
                    .h(px(28.0))
                    .px(px(7.0))
                    .flex()
                    .items_center()
                    .gap(px(7.0))
                    .rounded(px(5.0))
                    .border_1()
                    .border_color(rgb(if active { COLOR_ACCENT } else { COLOR_PANEL }))
                    .when(active, |row| row.bg(rgb(COLOR_ACCENT).opacity(0.16)))
                    .hover(|row| row.bg(rgb(COLOR_CARD)))
                    .cursor_pointer()
                    .child(
                        div()
                            .flex_none()
                            .w(px(8.0))
                            .h(px(8.0))
                            .rounded_full()
                            .bg(rgb(color)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(11.0))
                            .text_color(rgb(if active { COLOR_TEXT } else { 0xC5CEDA }))
                            .child(category),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(9.0))
                            .text_color(rgb(COLOR_MUTED))
                            .child(format!("{count}")),
                    )
                    .on_mouse_move(cx.listener(move |this, _, _, cx| {
                        this.set_context_menu_category(index, cx);
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.menu_search_input.update(cx, |input, cx| {
                            input.set_content_silent("", cx);
                        });
                        this.set_context_menu_category(index, cx);
                        cx.notify();
                    })),
            );
        }

        // 二级菜单列：当前分类下一眼可见全部节点（或搜索结果）。
        let mut submenu = div().flex().flex_col().gap(px(2.0));
        if query_is_empty {
            submenu = submenu.child(
                div()
                    .w_full()
                    .px(px(6.0))
                    .pb(px(2.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(10.0))
                            .text_color(rgb(COLOR_TEXT))
                            .child(active_category),
                    )
                    .child(
                        div()
                            .text_size(px(9.0))
                            .text_color(rgb(COLOR_MUTED))
                            .child(format!("{total} 项")),
                    ),
            );
            if active_category == Self::MENU_RECENT_CATEGORY && total == 0 {
                submenu = submenu.child(
                    div()
                        .px(px(6.0))
                        .py(px(12.0))
                        .text_size(px(10.0))
                        .text_color(rgb(COLOR_MUTED))
                        .child("最近还没有添加过节点"),
                );
            }
            for (index, (category, id, label, kind)) in visible.into_iter().enumerate() {
                submenu = submenu.child(Self::menu_choice_row(
                    format!("context-menu-node-{id}"),
                    id,
                    label,
                    kind,
                    category,
                    position,
                    index == selected,
                    false,
                    index,
                    cx,
                ));
            }
        } else {
            submenu = submenu.child(
                div()
                    .w_full()
                    .px(px(6.0))
                    .pb(px(2.0))
                    .text_size(px(9.0))
                    .text_color(rgb(COLOR_MUTED))
                    .child(format!("匹配到 {total} 个节点")),
            );
            for (index, (category, id, label, kind)) in visible.into_iter().enumerate() {
                submenu = submenu.child(Self::menu_choice_row(
                    format!("context-menu-filtered-{id}"),
                    id,
                    label,
                    kind,
                    category,
                    position,
                    index == selected,
                    true,
                    index,
                    cx,
                ));
            }
            if total == 0 {
                submenu = submenu.child(
                    div()
                        .px(px(6.0))
                        .py(px(14.0))
                        .text_size(px(10.0))
                        .text_color(rgb(COLOR_MUTED))
                        .child("没有匹配节点"),
                );
            }
        }

        div()
            .id("canvas-context-menu")
            .absolute()
            .left(px(position.0))
            .top(px(position.1))
            .w(px(568.0))
            .max_h(px(610.0))
            .flex()
            .flex_col()
            .gap(px(5.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(rgb(COLOR_BORDER))
            .bg(rgb(COLOR_PANEL))
            .p(px(8.0))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(10.0))
                            .text_color(rgb(COLOR_MUTED))
                            .child("添加节点 · 悬停分类展开二级菜单"),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(10.0))
                            .whitespace_nowrap()
                            .text_color(rgb(if total > 0 { COLOR_ACCENT } else { COLOR_MUTED }))
                            .child(selected_label),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(9.0))
                            .text_color(rgb(COLOR_MUTED))
                            .child(format!("{total}")),
                    ),
            )
            .child(
                input(&self.menu_search_input, cx)
                    .placeholder("搜索节点或分类，如：点击 / 图像")
                    .w_full()
                    .h(px(32.0))
                    .px(px(8.0))
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(rgb(COLOR_BORDER))
                    .bg(rgb(COLOR_BG))
                    .text_color(rgb(COLOR_TEXT)),
            )
            .child(
                div()
                    .w_full()
                    .max_h(px(440.0))
                    .flex()
                    .gap(px(6.0))
                    .child(
                        div()
                            .id("context-menu-category-scroll")
                            .flex_none()
                            .w(px(156.0))
                            .max_h(px(440.0))
                            .overflow_y_scroll()
                            .child(category_rows),
                    )
                    .child(div().flex_none().w(px(1.0)).bg(rgb(COLOR_BORDER)))
                    .child(
                        div()
                            .id("context-menu-submenu-scroll")
                            .flex_1()
                            .max_h(px(440.0))
                            .overflow_y_scroll()
                            .child(submenu),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .mt(px(2.0))
                    .pt(px(5.0))
                    .border_t_1()
                    .border_color(rgb(COLOR_BORDER))
                    .flex()
                    .flex_col()
                    .gap(px(1.0))
                    .child(
                        div()
                            .text_size(px(9.0))
                            .text_color(rgb(COLOR_MUTED))
                            .child("悬停分类展开 · ↑↓ 选择 · Enter 添加"),
                    )
                    .child(
                        div()
                            .text_size(px(9.0))
                            .text_color(rgb(COLOR_MUTED))
                            .child("Esc 关闭 · 输入可搜索"),
                    ),
            )
            .on_mouse_down(
                UiMouseButton::Left,
                cx.listener(|_, _, _, cx| cx.stop_propagation()),
            )
    }

    fn render_choice_picker(
        &self,
        picker: &ChoicePickerState,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let options = self.filtered_choice_picker_options(cx);
        let selected = picker.selected.min(options.len().saturating_sub(1));
        let title = match picker.kind {
            ChoicePickerKind::MouseButton => "选择鼠标按键",
            ChoicePickerKind::Key => "选择键盘按键",
        };
        let placeholder = match picker.kind {
            ChoicePickerKind::MouseButton => "搜索左键、右键、侧键…",
            ChoicePickerKind::Key => "搜索字母、数字、F1、回车、方向键…",
        };
        let selected_label = options
            .get(selected)
            .map(|option| option.label.as_str())
            .unwrap_or("无匹配项");

        let mut rows = div()
            .id("choice-picker-rows")
            .w_full()
            .max_h(px(310.0))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(2.0));
        for (index, option) in options.iter().cloned().enumerate() {
            let active = index == selected;
            let value = option.value.clone();
            rows = rows.child(
                div()
                    .id(format!("choice-picker-row-{}-{index}", option.value))
                    .w_full()
                    .h(px(30.0))
                    .px(px(8.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .rounded(px(5.0))
                    .border_1()
                    .border_color(rgb(if active { COLOR_ACCENT } else { COLOR_PANEL }))
                    .when(active, |row| row.bg(rgb(COLOR_ACCENT).opacity(0.16)))
                    .hover(|row| row.bg(rgb(COLOR_CARD)))
                    .cursor_pointer()
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(11.0))
                            .text_color(rgb(COLOR_TEXT))
                            .child(option.label.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(9.0))
                            .text_color(rgb(COLOR_MUTED))
                            .child(value),
                    )
                    .on_mouse_move(cx.listener(move |this, _, _, cx| {
                        if let Some(picker) = this.choice_picker.as_mut()
                            && picker.selected != index
                        {
                            picker.selected = index;
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        if let Some(picker) = this.choice_picker.as_mut() {
                            picker.selected = index;
                        }
                        this.apply_choice_picker_selection(cx);
                    })),
            );
        }
        if options.is_empty() {
            rows = rows.child(
                div()
                    .px(px(8.0))
                    .py(px(16.0))
                    .text_size(px(10.0))
                    .text_color(rgb(COLOR_MUTED))
                    .child("没有匹配项"),
            );
        }

        div()
            .id("choice-picker")
            .absolute()
            .left(px(picker.position.0))
            .top(px(picker.position.1))
            .w(px(330.0))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .rounded(px(10.0))
            .border_1()
            .border_color(rgb(COLOR_BORDER))
            .bg(rgb(COLOR_PANEL))
            .p(px(8.0))
            .on_mouse_down(
                UiMouseButton::Left,
                cx.listener(|_, _, _, cx| cx.stop_propagation()),
            )
            .on_scroll_wheel(cx.listener(|_, _, _, cx| cx.stop_propagation()))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(COLOR_TEXT))
                            .child(title),
                    )
                    .child(
                        div()
                            .text_size(px(9.0))
                            .text_color(rgb(COLOR_MUTED))
                            .child(selected_label.to_owned()),
                    ),
            )
            .child(
                input(&self.menu_search_input, cx)
                    .placeholder(placeholder)
                    .w_full()
                    .h(px(32.0))
                    .px(px(8.0))
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(rgb(COLOR_BORDER))
                    .bg(rgb(COLOR_BG))
                    .text_color(rgb(COLOR_TEXT)),
            )
            .child(rows)
            .child(
                div()
                    .w_full()
                    .pt(px(4.0))
                    .border_t_1()
                    .border_color(rgb(COLOR_BORDER))
                    .text_size(px(9.0))
                    .text_color(rgb(COLOR_MUTED))
                    .child("↑↓ 选择 · Enter 确认 · Esc 取消 · 输入可搜索"),
            )
            .into_any_element()
    }

    // ---------------------------------------------------------------------
    // 多级悬停右键菜单辅助函数（紧随 render_context_menu，勿在文件末尾追加）。
    // ---------------------------------------------------------------------

    /// 多级菜单的二级菜单由鼠标悬停展开；哨兵让旧 Enter 分支直接添加当前高亮项。
    const MENU_SINGLE_PANE_MARKER: &'static str = "__menu-single-pane__";
    const MENU_RECENT_LIMIT: usize = 8;

    /// 一级分类的展示顺序（二级菜单按悬停展开）。
    fn menu_category_order() -> &'static [&'static str] {
        &["流程", "鼠标", "键盘", "逻辑", "图像", "CV 识图", "系统"]
    }

    pub(crate) fn menu_category_color(category: &str) -> u32 {
        match category {
            "流程" => COLOR_FLOW,
            "鼠标" => COLOR_MOVEMENT,
            "键盘" => COLOR_BODY,
            "逻辑" => COLOR_BOOLEAN,
            "图像" => COLOR_IMAGE,
            "CV 识图" => COLOR_CV,
            "系统" => COLOR_DONE,
            "最近使用" => COLOR_NEUTRAL,
            _ => COLOR_NEUTRAL,
        }
    }

    /// 记录最近使用的节点：重复使用会置顶，最多保留 8 条。
    fn record_recent_menu(&mut self, id: &'static str) {
        self.recent_menu_ids.retain(|existing| *existing != id);
        self.recent_menu_ids.insert(0, id);
        self.recent_menu_ids.truncate(Self::MENU_RECENT_LIMIT);
    }

    /// 菜单项点击：记录最近使用、清空搜索并添加节点（add_node_at 会关闭菜单并聚焦画布）。
    fn add_node_from_menu(
        &mut self,
        id: &'static str,
        kind: NodeKind,
        position: (f32, f32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.record_recent_menu(id);
        self.menu_search_input.update(cx, |input, cx| {
            input.set_content_silent("", cx);
        });
        self.add_node_at(kind, position, window, cx);
    }

    /// 二级菜单单行节点按钮：节点色点 + 名称（可选分类副标题），
    /// 选中时高亮 + 强调色描边；鼠标移入同步键盘高亮。
    fn menu_choice_row(
        element_id: String,
        id: &'static str,
        label: &'static str,
        kind: NodeKind,
        category: &'static str,
        position: (f32, f32),
        selected: bool,
        show_category: bool,
        index: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let accent = Self::menu_category_color(category);
        div()
            .id(element_id)
            .w_full()
            .h(px(28.0))
            .px(px(7.0))
            .flex()
            .items_center()
            .gap(px(6.0))
            .rounded(px(5.0))
            .border_1()
            .border_color(rgb(if selected { COLOR_ACCENT } else { COLOR_PANEL }))
            .when(selected, |row| row.bg(rgb(COLOR_ACCENT).opacity(0.16)))
            .hover(|row| row.bg(rgb(COLOR_CARD)))
            .cursor_pointer()
            .child(
                div()
                    .flex_none()
                    .w(px(7.0))
                    .h(px(7.0))
                    .rounded_full()
                    .bg(rgb(accent)),
            )
            .child(
                div()
                    .flex_1()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(px(11.0))
                    .text_color(rgb(COLOR_TEXT))
                    .child(label),
            )
            .when(show_category, |row| {
                row.child(
                    div()
                        .flex_none()
                        .text_size(px(9.0))
                        .text_color(rgb(COLOR_MUTED))
                        .child(category),
                )
            })
            .on_mouse_move(cx.listener(move |this, _, _, cx| {
                if this.context_menu_selection != index {
                    this.context_menu_selection = index;
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.add_node_from_menu(id, kind.clone(), position, window, cx);
            }))
    }

    fn render_node(
        &self,
        node: &Node,
        connection_target: Option<(u64, String)>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let id = node.id;
        let selected = self.selected_nodes.contains(&id);
        let active = self.selected == Some(id);
        let executing = self.is_running && self.active_node == Some(id);
        let zoom = self.zoom;
        let left = self.pan_x + node.x * zoom;
        let top = self.pan_y + node.y * zoom;
        let width = node_width(node) * zoom;
        let height = node_render_height(node) * zoom;
        let choice_position = (
            (left + width + 10.0).min((self.canvas_viewport.0 - 340.0).max(6.0)),
            (top + 38.0).min((self.canvas_viewport.1 - 390.0).max(6.0)),
        );
        let border_color = if executing {
            rgb(0x59C98E)
        } else if selected {
            rgb(COLOR_ACCENT)
        } else {
            rgb(COLOR_BORDER)
        };
        let header = node.kind.title();
        let summary = node.kind.summary();
        let show_summary = match &node.kind {
            NodeKind::Wait { .. }
            | NodeKind::RandomWait { .. }
            | NodeKind::DragMouse { .. }
            | NodeKind::MoveMouse { .. }
            | NodeKind::MoveMouseRelative { .. }
            | NodeKind::MoveMouseSmooth { .. }
            | NodeKind::MoveMouseBezier { .. }
            | NodeKind::Scroll { .. }
            | NodeKind::FindImage { .. }
            | NodeKind::ImageInput { .. }
            | NodeKind::Repeat { .. }
            | NodeKind::RepeatWhile { .. }
            | NodeKind::BooleanValue { .. }
            | NodeKind::LogicNot
            | NodeKind::LogicAnd
            | NodeKind::LogicOr
            | NodeKind::IfBoolean
            | NodeKind::CompareValues { .. }
            | NodeKind::IfMouseButtonDown { .. }
            | NodeKind::ScreenView
            | NodeKind::ImageEdit { .. }
            | NodeKind::ImageInvert
            | NodeKind::ImageEqualize
            | NodeKind::Comment { .. } => false,
            _ => !active || node.kind.property_text().is_none(),
        };

        let mut controls = div()
            .flex_1()
            .min_h(px(0.0))
            .flex()
            .flex_col()
            .overflow_hidden()
            .gap(px(7.0 * zoom))
            .pt(px(9.0 * zoom))
            .pb(px(9.0 * zoom));
        if is_image_preprocessing_node(&node.kind)
            && !matches!(node.kind, NodeKind::ImageEdit { .. })
        {
            let preview = self.image_preview_path(node, None);
            controls = controls.child(image_preview_box(preview, id, zoom, "连接图像输入以预览"));
        }
        match &node.kind {
            NodeKind::Wait { milliseconds } => {
                controls = controls.child(self.value_slider(
                    id,
                    SliderField::WaitMilliseconds,
                    "等待 · 毫秒",
                    milliseconds.to_string(),
                    *milliseconds as f32 / 30_000.0,
                    cx,
                ));
            }
            NodeKind::MoveMouse { x, y } => {
                controls = controls
                    .child(self.value_slider(
                        id,
                        SliderField::MouseX,
                        "X 坐标",
                        x.to_string(),
                        *x as f32 / 7_680.0,
                        cx,
                    ))
                    .child(self.value_slider(
                        id,
                        SliderField::MouseY,
                        "Y 坐标",
                        y.to_string(),
                        *y as f32 / 4_320.0,
                        cx,
                    ));
            }
            NodeKind::MoveMouseRelative { delta_x, delta_y } => {
                controls = controls
                    .child(self.value_slider(
                        id,
                        SliderField::MouseDeltaX,
                        "水平偏移",
                        delta_x.to_string(),
                        (*delta_x as f32 + RELATIVE_MOVE_RANGE) / (RELATIVE_MOVE_RANGE * 2.0),
                        cx,
                    ))
                    .child(self.value_slider(
                        id,
                        SliderField::MouseDeltaY,
                        "垂直偏移",
                        delta_y.to_string(),
                        (*delta_y as f32 + RELATIVE_MOVE_RANGE) / (RELATIVE_MOVE_RANGE * 2.0),
                        cx,
                    ));
            }
            NodeKind::MoveMouseSmooth { x, y, milliseconds }
            | NodeKind::MoveMouseBezier { x, y, milliseconds } => {
                controls = controls
                    .child(self.value_slider(
                        id,
                        SliderField::MouseX,
                        "X 坐标",
                        x.to_string(),
                        *x as f32 / 7_680.0,
                        cx,
                    ))
                    .child(self.value_slider(
                        id,
                        SliderField::MouseY,
                        "Y 坐标",
                        y.to_string(),
                        *y as f32 / 4_320.0,
                        cx,
                    ))
                    .child(self.value_slider(
                        id,
                        SliderField::MoveMilliseconds,
                        "时长 · 毫秒",
                        milliseconds.to_string(),
                        *milliseconds as f32 / 30_000.0,
                        cx,
                    ))
                    .child(
                        div().px(px(12.0 * zoom)).child(
                            button(
                                format!("capture-move-position-{id}"),
                                if self.mouse_capture_node == Some(id) {
                                    "等待下一次鼠标按下…"
                                } else {
                                    "拾取坐标"
                                },
                            )
                            .disabled(self.mouse_capture_node.is_some())
                            .on_click(cx.listener(
                                move |this, _, _, cx| this.start_move_position_capture(id, cx),
                            )),
                        ),
                    );
            }
            NodeKind::Scroll { direction, amount } => {
                controls = controls
                    .child(
                        div().px(px(12.0 * zoom)).child(
                            button(
                                format!("scroll-direction-{id}"),
                                &format!("方向 · {}", direction.label()),
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| this.cycle_scroll_direction(id, cx),
                            )),
                        ),
                    )
                    .child(self.value_slider(
                        id,
                        SliderField::ScrollAmount,
                        "滚动格数",
                        amount.to_string(),
                        *amount as f32 / 100.0,
                        cx,
                    ));
            }
            NodeKind::ImageInput { path } => {
                let image_label = std::path::Path::new(path)
                    .file_name()
                    .and_then(|name| name.to_str())
                    .filter(|name| !name.is_empty())
                    .unwrap_or("未选择图像");
                controls = controls
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(6.0))
                            .px(px(12.0 * zoom))
                            .child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(rgb(COLOR_MUTED))
                                    .child(image_label.to_owned()),
                            )
                            .child(button(format!("choose-image-{id}"), "选择图片").on_click(
                                cx.listener(move |this, _, window, cx| {
                                    this.choose_image(id, window, cx)
                                }),
                            )),
                    )
                    .child(image_preview_box(
                        (!path.trim().is_empty()).then(|| PathBuf::from(path.clone())),
                        id,
                        zoom,
                        "未选择图像",
                    ));
            }
            NodeKind::FindImage {
                template_path,
                threshold,
            } => {
                let connected_path = self.connected_image_path(id);
                let has_image_input = connected_path.is_some();
                let image_path = connected_path.unwrap_or(template_path);
                let template_label = std::path::Path::new(image_path)
                    .file_name()
                    .and_then(|name| name.to_str())
                    .filter(|name| !name.is_empty())
                    .unwrap_or("未选择模板");
                let preview = self.image_preview_path(node, Some(template_path));
                // “画面输入”端口（scene）的第二路预览：与模板链预览共用节点但使用
                // 独立缓存键，避免两条链的预览互相覆盖。
                let scene_connected = self.graph.input_source(id, "scene").is_some();
                let scene_preview_id = scene_preview_cache_key(id);
                let scene_live = self.scene_uses_live_screen(node);
                let scene_live_image = self.live_scene_previews.get(&scene_preview_id).cloned();
                let scene_preview = if scene_live || scene_live_image.is_some() {
                    None
                } else {
                    self.scene_preview_path(node)
                };
                let result_label = match self.cv_results.get(&id) {
                    Some(result) if result.matched => {
                        let (x, y) = result.position.unwrap_or_default();
                        let score = result.score.unwrap_or_default() * 100.0;
                        format!("上次找到 · {score:.0}% · {x}, {y}")
                    }
                    Some(result) if result.score.is_some() => {
                        let (x, y) = result.position.unwrap_or_default();
                        let score = result.score.unwrap_or_default() * 100.0;
                        format!("上次低于阈值 · {score:.0}% · {x}, {y}")
                    }
                    Some(_) => "上次未找到".to_owned(),
                    None => "尚无结果".to_owned(),
                };
                let result_color = match self.cv_results.get(&id) {
                    Some(result) if result.matched => rgb(0x59C98E),
                    Some(result) if result.score.is_some() => rgb(0xE4AA58),
                    Some(_) => rgb(0xE37676),
                    None => rgb(COLOR_MUTED),
                };
                let mut image_header = div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(6.0))
                    .px(px(12.0 * zoom))
                    .child(
                        div()
                            .text_size(px(10.0))
                            .text_color(rgb(COLOR_MUTED))
                            .child(if has_image_input {
                                format!("输入 · {template_label}")
                            } else {
                                template_label.to_owned()
                            }),
                    );
                if !has_image_input {
                    image_header = image_header.child(
                        button(format!("choose-template-{id}"), "选择图片").on_click(cx.listener(
                            move |this, _, window, cx| this.choose_image(id, window, cx),
                        )),
                    );
                }
                let scene_preview_element = if scene_live {
                    screen_preview_box_with_height(
                        self.screen_preview_image.clone(),
                        scene_preview_id,
                        zoom,
                        "等待屏幕截取",
                        80.0,
                    )
                } else if let Some(image) = scene_live_image {
                    screen_preview_box_with_height(
                        Some(image),
                        scene_preview_id,
                        zoom,
                        "等待屏幕截取",
                        80.0,
                    )
                } else {
                    image_preview_box_with_height(
                        scene_preview,
                        scene_preview_id,
                        zoom,
                        if scene_connected {
                            "画面输入链暂无可用预览"
                        } else {
                            "未连接画面输入 · 使用实时屏幕截图"
                        },
                        80.0,
                    )
                };
                controls = controls
                    .child(image_header)
                    .child(image_preview_box(preview, id, zoom, "未选择图像"))
                    .child(
                        div()
                            .px(px(12.0 * zoom))
                            .text_size(px(10.0))
                            .text_color(result_color)
                            .child(result_label),
                    )
                    .child(self.value_slider(
                        id,
                        SliderField::MatchThreshold,
                        "相似度",
                        format!("{threshold:.2}"),
                        *threshold,
                        cx,
                    ))
                    .child(
                        div()
                            .px(px(12.0 * zoom))
                            .text_size(px(9.0))
                            .text_color(rgb(COLOR_MUTED))
                            .child(
                                "画面输入（可选）：连接\"实时屏幕视图\"或图像输入，\
                                 每次执行都会重新处理该画面链",
                            ),
                    )
                    .child(scene_preview_element)
                    .child(
                        div()
                            .px(px(12.0 * zoom))
                            .text_size(px(9.0))
                            .text_color(rgb(COLOR_MUTED))
                            .child(if scene_connected {
                                "已连接画面输入：每次识图都会抓取当前画面并应用预处理"
                            } else {
                                "未连接时识图会实时截取第一块屏幕"
                            }),
                    );
            }
            NodeKind::ImageGrayscale => {}
            NodeKind::ImageThreshold { level } => {
                controls = controls.child(self.value_slider(
                    id,
                    SliderField::ImageLevel,
                    "二值阈值",
                    level.to_string(),
                    *level as f32 / 255.0,
                    cx,
                ));
            }
            NodeKind::ImageBlur { radius } => {
                controls = controls.child(self.value_slider(
                    id,
                    SliderField::ImageRadius,
                    "模糊半径 · px",
                    radius.to_string(),
                    (*radius as f32 - 1.0) / 7.0,
                    cx,
                ));
            }
            NodeKind::ImageEdges { threshold } => {
                controls = controls.child(self.value_slider(
                    id,
                    SliderField::ImageLevel,
                    "边缘阈值",
                    threshold.to_string(),
                    *threshold as f32 / 255.0,
                    cx,
                ));
            }
            NodeKind::ImageContrast { amount } => {
                controls = controls.child(self.value_slider(
                    id,
                    SliderField::ImageContrast,
                    "对比度",
                    amount.to_string(),
                    (*amount as f32 + 100.0) / 200.0,
                    cx,
                ));
            }
            NodeKind::ImageResize { width, height } => {
                controls = controls
                    .child(self.value_slider(
                        id,
                        SliderField::ResizeWidth,
                        "宽度 · px",
                        width.to_string(),
                        (*width as f32 - 1.0) / 4_095.0,
                        cx,
                    ))
                    .child(self.value_slider(
                        id,
                        SliderField::ResizeHeight,
                        "高度 · px",
                        height.to_string(),
                        (*height as f32 - 1.0) / 4_095.0,
                        cx,
                    ));
            }
            NodeKind::ImageFlip { mode } => {
                controls = controls.child(
                    div().px(px(12.0 * zoom)).child(
                        button(
                            format!("image-flip-mode-{id}"),
                            &format!("翻转 · {}", mode.label()),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| this.cycle_flip_mode(id, cx))),
                    ),
                );
            }
            NodeKind::ImageRotate { degrees } => {
                controls = controls.child(
                    div().px(px(12.0 * zoom)).child(
                        button(
                            format!("image-rotate-degrees-{id}"),
                            &format!("旋转 · {degrees}°"),
                        )
                        .on_click(
                            cx.listener(move |this, _, _, cx| this.cycle_rotate_degrees(id, cx)),
                        ),
                    ),
                );
            }
            NodeKind::ImageInvert => {
                controls = controls.child(
                    div()
                        .px(px(12.0 * zoom))
                        .text_size(px(11.0))
                        .text_color(rgb(COLOR_MUTED))
                        .child("反转像素灰度（负片效果）"),
                );
            }
            NodeKind::ImageEqualize => {
                controls = controls.child(
                    div()
                        .px(px(12.0 * zoom))
                        .text_size(px(11.0))
                        .text_color(rgb(COLOR_MUTED))
                        .child("自动拉伸直方图，增强整体对比"),
                );
            }
            NodeKind::ImageMedianBlur { radius }
            | NodeKind::ImageDilate { radius }
            | NodeKind::ImageErode { radius } => {
                controls = controls.child(self.value_slider(
                    id,
                    SliderField::ImageFilterRadius,
                    "滤波半径 · px",
                    radius.to_string(),
                    (*radius as f32 - 1.0) / 6.0,
                    cx,
                ));
            }
            NodeKind::ImageSharpen { amount } => {
                controls = controls.child(self.value_slider(
                    id,
                    SliderField::ImageSharpenAmount,
                    "锐化强度",
                    amount.to_string(),
                    (*amount as f32 - 1.0) / 99.0,
                    cx,
                ));
            }
            NodeKind::ImageBrightness { delta } => {
                controls = controls.child(self.value_slider(
                    id,
                    SliderField::ImageBrightness,
                    "亮度增量",
                    format!("{delta:+}"),
                    (*delta as f32 + 100.0) / 200.0,
                    cx,
                ));
            }
            NodeKind::ImageConvolve { .. } => {
                if active {
                    controls = controls.child(self.property_editor(node, zoom, cx));
                }
                controls = controls
                    .child(
                        div()
                            .px(px(12.0 * zoom))
                            .text_size(px(9.0))
                            .text_color(rgb(COLOR_MUTED))
                            .child("9 个逗号分隔系数，行优先（3×3）；无效核会阻止运行"),
                    )
                    .child(div().px(px(12.0 * zoom)).child(
                        button(format!("convolve-reset-{id}"), "重置为锐化核").on_click(
                            cx.listener(move |this, _, _, cx| this.reset_convolve_kernel(id, cx)),
                        ),
                    ));
            }
            NodeKind::ImageAdaptiveThreshold { block_size, c } => {
                controls = controls
                    .child(self.value_slider(
                        id,
                        SliderField::AdaptiveBlock,
                        "块大小 · 奇数",
                        block_size.to_string(),
                        (*block_size as f32 - 3.0) / 48.0,
                        cx,
                    ))
                    .child(self.value_slider(
                        id,
                        SliderField::AdaptiveC,
                        "偏移 C",
                        format!("{c:+}"),
                        (*c as f32 + 50.0) / 100.0,
                        cx,
                    ));
            }
            NodeKind::ImageMorphology { mode, radius } => {
                controls = controls
                    .child(
                        div().px(px(12.0 * zoom)).child(
                            button(
                                format!("image-morph-mode-{id}"),
                                &format!("形态 · {}", mode.label()),
                            )
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.cycle_morph_mode(id, cx)),
                            ),
                        ),
                    )
                    .child(self.value_slider(
                        id,
                        SliderField::ImageFilterRadius,
                        "半径 · px",
                        radius.to_string(),
                        (*radius as f32 - 1.0) / 6.0,
                        cx,
                    ));
            }
            NodeKind::MatchMoveSettings { mode, milliseconds } => {
                controls =
                    controls
                        .child(
                            div().px(px(12.0 * zoom)).child(
                                button(
                                    format!("match-move-mode-{id}"),
                                    &format!("轨迹 · {}", mode.label()),
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| this.cycle_match_move_mode(id, cx),
                                )),
                            ),
                        )
                        .child(self.value_slider(
                            id,
                            SliderField::MoveMatchMilliseconds,
                            "移动时长 · 毫秒",
                            milliseconds.to_string(),
                            *milliseconds as f32 / 30_000.0,
                            cx,
                        ));
            }
            NodeKind::Repeat { count } => {
                controls = controls.child(self.value_slider(
                    id,
                    SliderField::RepeatCount,
                    "重复次数",
                    count.to_string(),
                    *count as f32 / 1_000.0,
                    cx,
                ));
            }
            NodeKind::RepeatWhile { max_iterations } => {
                controls = controls
                    .child(
                        div()
                            .px(px(12.0 * zoom))
                            .text_size(px(10.0))
                            .text_color(rgb(COLOR_MUTED))
                            .child("条件为真时重复执行主体"),
                    )
                    .child(self.value_slider(
                        id,
                        SliderField::RepeatCount,
                        "最大循环次数",
                        max_iterations.to_string(),
                        *max_iterations as f32 / 1_000.0,
                        cx,
                    ));
            }
            NodeKind::RandomWait { min_ms, max_ms } => {
                controls = controls
                    .child(
                        div()
                            .px(px(12.0 * zoom))
                            .text_size(px(10.0))
                            .text_color(rgb(COLOR_MUTED))
                            .child("在区间内随机等待"),
                    )
                    .child(self.value_slider(
                        id,
                        SliderField::RandomMinDelay,
                        "最小 · 毫秒",
                        min_ms.to_string(),
                        *min_ms as f32 / 30_000.0,
                        cx,
                    ))
                    .child(self.value_slider(
                        id,
                        SliderField::RandomMaxDelay,
                        "最大 · 毫秒",
                        max_ms.to_string(),
                        *max_ms as f32 / 30_000.0,
                        cx,
                    ));
            }
            NodeKind::DragMouse {
                x,
                y,
                milliseconds,
                button: mouse_button,
            } => {
                controls = controls
                    .child(
                        div().px(px(12.0 * zoom)).child(
                            button(
                                format!("drag-mouse-button-{id}"),
                                &format!("按键 · {}键 · 点击搜索", mouse_button.label()),
                            )
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.open_choice_picker(
                                        id,
                                        ChoicePickerKind::MouseButton,
                                        choice_position,
                                        window,
                                        cx,
                                    )
                                },
                            )),
                        ),
                    )
                    .child(self.value_slider(
                        id,
                        SliderField::MouseX,
                        "X 坐标",
                        x.to_string(),
                        *x as f32 / 7_680.0,
                        cx,
                    ))
                    .child(self.value_slider(
                        id,
                        SliderField::MouseY,
                        "Y 坐标",
                        y.to_string(),
                        *y as f32 / 4_320.0,
                        cx,
                    ))
                    .child(self.value_slider(
                        id,
                        SliderField::DragMilliseconds,
                        "拖拽时长 · 毫秒",
                        milliseconds.to_string(),
                        *milliseconds as f32 / 30_000.0,
                        cx,
                    ));
            }
            NodeKind::BooleanValue { value } => {
                let value_label = if *value { "真" } else { "假" };
                controls = controls
                    .child(
                        div().px(px(12.0 * zoom)).child(
                            button(
                                format!("boolean-value-{id}"),
                                &format!("值 · {value_label}"),
                            )
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.cycle_boolean_value(id, cx)),
                            ),
                        ),
                    )
                    .child(
                        div()
                            .px(px(12.0 * zoom))
                            .text_size(px(10.0))
                            .text_color(rgb(COLOR_MUTED))
                            .child("输出布尔常量"),
                    );
            }
            NodeKind::IfMouseButtonDown {
                button: mouse_button,
            } => {
                controls = controls
                    .child(
                        div().px(px(12.0 * zoom)).child(
                            button(
                                format!("mouse-button-branch-{id}"),
                                &format!("判断 · {}键 · 点击搜索", mouse_button.label()),
                            )
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.open_choice_picker(
                                        id,
                                        ChoicePickerKind::MouseButton,
                                        choice_position,
                                        window,
                                        cx,
                                    )
                                },
                            )),
                        ),
                    )
                    .child(
                        div()
                            .px(px(12.0 * zoom))
                            .text_size(px(10.0))
                            .text_color(rgb(COLOR_MUTED))
                            .child("为真走“是”，否则走“否”"),
                    );
            }
            NodeKind::CompareValues {
                left,
                right,
                operator,
            } => {
                controls = controls
                    .child(
                        div().px(px(12.0 * zoom)).child(
                            button(
                                format!("compare-operator-{id}"),
                                &format!("运算符 · {} {}", operator.symbol(), operator.label()),
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| this.cycle_compare_operator(id, cx),
                            )),
                        ),
                    )
                    .child(self.value_slider(
                        id,
                        SliderField::CompareLeft,
                        "左值",
                        left.to_string(),
                        (*left as f32 + 1_000.0) / 2_000.0,
                        cx,
                    ))
                    .child(self.value_slider(
                        id,
                        SliderField::CompareRight,
                        "右值",
                        right.to_string(),
                        (*right as f32 + 1_000.0) / 2_000.0,
                        cx,
                    ));
            }
            NodeKind::CheckPixelColor {
                color, tolerance, ..
            } => {
                controls = controls.child(
                    div()
                        .px(px(12.0 * zoom))
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .w(px(14.0 * zoom))
                                .h(px(14.0 * zoom))
                                .rounded(px(3.0))
                                .border_1()
                                .border_color(rgb(COLOR_BORDER))
                                .bg(rgb(*color & 0xFF_FFFF)),
                        )
                        .child(
                            div()
                                .text_size(px(10.0))
                                .text_color(rgb(COLOR_MUTED))
                                .child(format!("#{:06X} · 容差 {tolerance}", *color & 0xFF_FFFF)),
                        ),
                );
                if active {
                    controls = controls.child(self.property_editor(node, zoom, cx));
                }
            }
            NodeKind::LogicNot | NodeKind::LogicAnd | NodeKind::LogicOr | NodeKind::IfBoolean => {
                let description = match &node.kind {
                    NodeKind::LogicNot => "反转布尔输入",
                    NodeKind::LogicAnd => "两个输入都为真时输出真",
                    NodeKind::LogicOr => "任一输入为真时输出真",
                    _ => "条件为真走“是”，否则走“否”",
                };
                controls = controls.child(
                    div()
                        .px(px(12.0 * zoom))
                        .text_size(px(11.0))
                        .text_color(rgb(COLOR_MUTED))
                        .child(description),
                );
            }
            NodeKind::ScreenView => {
                controls = controls
                    .child(screen_preview_box_with_height(
                        self.screen_preview_image.clone(),
                        id,
                        zoom,
                        "等待屏幕截取",
                        190.0,
                    ))
                    .child(
                        div()
                            .px(px(12.0 * zoom))
                            .text_size(px(10.0))
                            .text_color(rgb(COLOR_MUTED))
                            .child("实时截取第一块屏幕 · 拖动时暂停刷新"),
                    );
            }
            NodeKind::ImageEdit { .. } => {
                controls = controls.child(image_preview_box_with_height(
                    self.image_preview_path(node, None),
                    id,
                    zoom,
                    "连接图像输入以预览",
                    150.0,
                ));
                let source_id = self.connected_image_source_id(id);
                let mut actions = div()
                    .px(px(12.0 * zoom))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        button(format!("image-edit-editor-{id}"), "编辑器").on_click(cx.listener(
                            move |this, _, window, cx| this.open_image_editor(id, window, cx),
                        )),
                    );
                if let Some(source_id) = source_id {
                    actions = actions.child(
                        button(format!("image-edit-replace-{id}"), "换图").on_click(cx.listener(
                            move |this, _, window, cx| this.choose_image(source_id, window, cx),
                        )),
                    );
                } else {
                    actions = actions.child(
                        button(format!("image-edit-open-{id}"), "打开图片").on_click(cx.listener(
                            move |this, _, window, cx| this.open_image_for_edit(id, window, cx),
                        )),
                    );
                }
                controls = controls.child(actions);
            }
            NodeKind::SaveImage { path } => {
                let preview = self.image_preview_path(node, None);
                let path_label = std::path::Path::new(path)
                    .file_name()
                    .and_then(|name| name.to_str())
                    .filter(|name| !name.is_empty())
                    .unwrap_or("未选择保存路径");
                if active {
                    controls = controls.child(self.property_editor(node, zoom, cx));
                }
                let preview_height = if active { 90.0 } else { 140.0 };
                controls = controls
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(6.0))
                            .px(px(12.0 * zoom))
                            .child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(rgb(COLOR_MUTED))
                                    .child(path_label.to_owned()),
                            )
                            .child(
                                button(format!("save-image-path-{id}"), "选择保存位置").on_click(
                                    cx.listener(move |this, _, window, cx| {
                                        this.choose_save_path(id, window, cx)
                                    }),
                                ),
                            ),
                    )
                    .child(image_preview_box_with_height(
                        preview,
                        id,
                        zoom,
                        "连接图像输入以预览",
                        preview_height,
                    ));
            }
            NodeKind::LaunchApp { path, .. } => {
                let app_label = std::path::Path::new(path)
                    .file_name()
                    .and_then(|name| name.to_str())
                    .filter(|name| !name.is_empty())
                    .unwrap_or("未选择程序");
                if active {
                    controls = controls.child(self.property_editor(node, zoom, cx));
                }
                controls = controls.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(6.0))
                        .px(px(12.0 * zoom))
                        .child(
                            div()
                                .text_size(px(10.0))
                                .text_color(rgb(COLOR_MUTED))
                                .child(app_label.to_owned()),
                        )
                        .child(
                            button(format!("launch-app-path-{id}"), "选择程序").on_click(
                                cx.listener(move |this, _, window, cx| {
                                    this.choose_app_path(id, window, cx)
                                }),
                            ),
                        ),
                );
            }
            NodeKind::Comment { text } => {
                if active {
                    controls = controls.child(self.property_editor(node, zoom, cx));
                } else {
                    let body = if text.trim().is_empty() {
                        "双击节点标题编辑注释".to_owned()
                    } else {
                        let preview: String = text.chars().take(240).collect();
                        if preview.chars().count() < text.chars().count() {
                            format!("{preview}…")
                        } else {
                            preview
                        }
                    };
                    controls = controls.child(
                        div()
                            .px(px(12.0 * zoom))
                            .text_size(px(11.0))
                            .text_color(rgb(COLOR_MUTED))
                            .child(body),
                    );
                }
            }
            NodeKind::Click {
                button: mouse_button,
            }
            | NodeKind::ClickMatch {
                button: mouse_button,
            }
            | NodeKind::MouseDown {
                button: mouse_button,
            }
            | NodeKind::MouseUp {
                button: mouse_button,
            } => {
                if active {
                    controls = controls.child(
                        div().px(px(12.0 * zoom)).child(
                            button(
                                format!("mouse-choice-{id}"),
                                &format!("{}键 · 点击搜索", mouse_button.label()),
                            )
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.open_choice_picker(
                                        id,
                                        ChoicePickerKind::MouseButton,
                                        choice_position,
                                        window,
                                        cx,
                                    )
                                },
                            )),
                        ),
                    );
                }
            }
            NodeKind::PressKey { key }
            | NodeKind::KeyDown { key }
            | NodeKind::KeyUp { key }
            | NodeKind::IfKeyDown { key } => {
                if active {
                    controls = controls.child(
                        div().px(px(12.0 * zoom)).child(
                            button(
                                format!("key-choice-{id}"),
                                &format!("按键 · {key} · 点击搜索"),
                            )
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.open_choice_picker(
                                        id,
                                        ChoicePickerKind::Key,
                                        choice_position,
                                        window,
                                        cx,
                                    )
                                },
                            )),
                        ),
                    );
                }
            }
            _ => {
                if active && node.kind.property_text().is_some() {
                    controls = controls.child(self.property_editor(node, zoom, cx));
                }
            }
        }

        let card = div()
            .id(format!("node-card-{id}"))
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(width))
            .h(px(height))
            .flex()
            .flex_col()
            .rounded(px(10.0))
            .border_1()
            .border_color(border_color)
            .when(executing, |card| card.border_2())
            .bg(rgb(COLOR_CARD))
            .on_mouse_down(
                UiMouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.finish_slider_edit_and_focus(window, cx);
                    this.canvas_pointer = canvas_position(event);
                    if this.space_held {
                        let (x, y) = this.canvas_pointer;
                        this.drag_mode = Some(DragMode::Pan {
                            last_x: x,
                            last_y: y,
                        });
                    } else {
                        this.select_node(id, cx);
                    }
                    cx.stop_propagation();
                }),
            )
            .child(
                div()
                    .id(format!("node-drag-strip-{id}"))
                    .w_full()
                    .h(px(0.0))
                    .px(px(8.0 * zoom))
                    .flex()
                    .items_center()
                    .gap(px(7.0 * zoom))
                    .overflow_hidden()
                    .bg(rgb(COLOR_CARD))
                    .cursor_pointer()
                    .when(!matches!(node.kind, NodeKind::Start), |strip| {
                        strip.child(
                            div()
                                .id(format!("node-close-{id}"))
                                .w(px(13.0 * zoom))
                                .h(px(13.0 * zoom))
                                .rounded_full()
                                .bg(rgb(0xE37676))
                                .flex_none()
                                .cursor_pointer()
                                .on_mouse_down(
                                    UiMouseButton::Left,
                                    cx.listener(|_, _, _, cx| cx.stop_propagation()),
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.delete_node(id, cx);
                                })),
                        )
                    })
                    .on_mouse_down(
                        UiMouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            this.finish_slider_edit_and_focus(window, cx);
                            let (x, y) = canvas_position(event);
                            this.canvas_pointer = (x, y);
                            if this.space_held {
                                this.drag_mode = Some(DragMode::Pan {
                                    last_x: x,
                                    last_y: y,
                                });
                                cx.stop_propagation();
                                return;
                            }
                            this.selected_edge = None;
                            let additive = event.modifiers.shift
                                || event.modifiers.control
                                || event.modifiers.platform;
                            if additive {
                                this.toggle_node_selection(id, cx);
                                if !this.selected_nodes.contains(&id) {
                                    this.drag_mode = None;
                                    cx.stop_propagation();
                                    return;
                                }
                            } else if !this.selected_nodes.contains(&id) {
                                this.select_node(id, cx);
                            }
                            let nodes = this
                                .selected_node_ids()
                                .into_iter()
                                .filter_map(|selected_id| {
                                    this.graph
                                        .node(selected_id)
                                        .map(|node| (selected_id, node.x, node.y))
                                })
                                .collect::<Vec<_>>();
                            this.drag_mode = Some(DragMode::MoveSelection {
                                nodes,
                                start_x: x,
                                start_y: y,
                                checkpointed: false,
                            });
                            cx.stop_propagation();
                        }),
                    ),
            )
            .child(
                div()
                    .h(px(40.0 * zoom))
                    .px(px(12.0 * zoom))
                    .flex()
                    .items_center()
                    .gap(px(9.0 * zoom))
                    .when(!matches!(node.kind, NodeKind::Start), |header_row| {
                        header_row.child(
                            div()
                                .id(format!("node-close-{id}"))
                                .w(px(13.0 * zoom))
                                .h(px(13.0 * zoom))
                                .rounded_full()
                                .bg(rgb(0xE37676))
                                .flex_none()
                                .cursor_pointer()
                                .on_mouse_down(
                                    UiMouseButton::Left,
                                    cx.listener(|_, _, _, cx| cx.stop_propagation()),
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.delete_node(id, cx);
                                })),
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
                            .child(header),
                    )
                    .on_mouse_down(
                        UiMouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            if event.click_count >= 2 {
                                this.finish_slider_edit_and_focus(window, cx);
                                this.begin_property_edit(id, window, cx);
                                cx.stop_propagation();
                                return;
                            }
                            this.finish_slider_edit_and_focus(window, cx);
                            let (x, y) = canvas_position(event);
                            this.canvas_pointer = (x, y);
                            if this.space_held {
                                this.drag_mode = Some(DragMode::Pan {
                                    last_x: x,
                                    last_y: y,
                                });
                                cx.stop_propagation();
                                return;
                            }
                            this.selected_edge = None;
                            let additive = event.modifiers.shift
                                || event.modifiers.control
                                || event.modifiers.platform;
                            let already_selected = this.selected_nodes.contains(&id);
                            if additive {
                                this.toggle_node_selection(id, cx);
                                if !this.selected_nodes.contains(&id) {
                                    this.drag_mode = None;
                                    cx.stop_propagation();
                                    return;
                                }
                            } else if !already_selected {
                                this.select_node(id, cx);
                            } else {
                                this.selected = Some(id);
                                this.sync_property_input(cx);
                                cx.notify();
                            }
                            let nodes = this
                                .selected_node_ids()
                                .into_iter()
                                .filter_map(|selected_id| {
                                    this.graph
                                        .node(selected_id)
                                        .map(|node| (selected_id, node.x, node.y))
                                })
                                .collect::<Vec<_>>();
                            this.drag_mode = Some(DragMode::MoveSelection {
                                nodes,
                                start_x: x,
                                start_y: y,
                                checkpointed: false,
                            });
                            cx.stop_propagation();
                        }),
                    ),
            );
        let mut card = card;
        card = card.child(
            div()
                .w_full()
                .h(px(NODE_DIVIDER_HEIGHT))
                .bg(rgb(COLOR_BORDER)),
        );
        let port_rows = node_port_row_count(&node.kind);
        if port_rows > 0 {
            card = card.child(
                div()
                    .w_full()
                    .h(px(NODE_PORT_ROW_HEIGHT * port_rows as f32 * zoom)),
            );
        }
        if show_summary {
            card = card.child(
                div()
                    .px(px(12.0 * zoom))
                    .pr(px(42.0 * zoom))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_size(px(11.0))
                    .text_color(rgb(COLOR_MUTED))
                    .child(summary),
            );
        }
        card = card.child(controls);

        if !matches!(node.kind, NodeKind::Start) {
            let start_width = node_content_width(node);
            let start_height = node_render_height(node);
            card = card.child(
                div()
                    .id(format!("node-resize-{id}"))
                    .absolute()
                    .right(px(3.0))
                    .bottom(px(3.0))
                    .w(px(14.0 * zoom))
                    .h(px(14.0 * zoom))
                    .rounded(px(4.0))
                    .border_1()
                    .border_color(rgb(COLOR_BORDER))
                    .bg(rgb(COLOR_PANEL).opacity(0.92))
                    .cursor_pointer()
                    .on_mouse_down(
                        UiMouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            this.finish_slider_edit_and_focus(window, cx);
                            let (x, y) = canvas_position(event);
                            this.drag_mode = Some(DragMode::NodeResize {
                                id,
                                start_x: x,
                                start_y: y,
                                start_width,
                                start_height,
                                before: Some(this.snapshot()),
                            });
                            cx.stop_propagation();
                        }),
                    ),
            );
        }

        let mut card = card;
        let pending_source_type = self
            .pending_connection
            .as_ref()
            .and_then(|(source, output)| {
                self.graph
                    .node(*source)
                    .and_then(|node| node.kind.output_port_type(output))
            });
        let input_positions = input_port_positions(node);
        for (index, input) in node.kind.input_ports().iter().enumerate() {
            let input = (*input).to_owned();
            let input_is_target = connection_target
                .as_ref()
                .is_some_and(|(target, target_input)| *target == id && target_input == &input);
            let input_compatible = pending_source_type
                .is_some_and(|source_type| node.kind.input_port_type(&input) == Some(source_type));
            let input_incompatible = pending_source_type.is_some() && !input_compatible;
            let input_color = rgb(input_port_color(&node.kind, &input));
            let dot_size = port_dot_size(zoom);
            let target = id;
            let connection_input = input.clone();
            let (port_x, port_y) = input_positions[index];
            let port = div()
                .id(format!("node-input-{id}-{input}"))
                .absolute()
                .left(px(port_x * zoom - INPUT_PORT_HIT_SIZE / 2.0))
                .top(px(port_y * zoom - INPUT_PORT_HIT_SIZE / 2.0))
                .w(px(INPUT_PORT_HIT_SIZE))
                .h(px(INPUT_PORT_HIT_SIZE))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .when(input_is_target, |port| {
                    port.border_1().border_color(rgb(COLOR_ACCENT))
                })
                .when(input_compatible && !input_is_target, |port| {
                    port.border_1().border_color(rgb(0xD7FFE7))
                })
                .when(input_incompatible, |port| port.opacity(0.3))
                .cursor_pointer()
                .child(
                    div()
                        .w(px(dot_size))
                        .h(px(dot_size))
                        .rounded_full()
                        .when(input_is_target || input_compatible, |dot| {
                            dot.border_2().border_color(rgb(COLOR_TEXT))
                        })
                        .bg(if input_is_target {
                            rgb(COLOR_ACCENT)
                        } else {
                            input_color
                        }),
                )
                .on_mouse_down(
                    UiMouseButton::Left,
                    cx.listener(|this, _, window, cx| {
                        this.finish_slider_edit_and_focus(window, cx);
                        cx.stop_propagation();
                    }),
                )
                .on_mouse_up(
                    UiMouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        this.complete_connection(target, &connection_input, cx)
                    }),
                );
            card = card.child(port);
            card = card.child(
                div()
                    .absolute()
                    .left(px((port_x + 8.0) * zoom))
                    .top(px((port_y - NODE_PORT_ROW_HEIGHT / 2.0) * zoom))
                    .h(px(NODE_PORT_ROW_HEIGHT * zoom))
                    .flex()
                    .items_center()
                    .text_size(px(9.0 * zoom))
                    .line_height(px(12.0 * zoom))
                    .whitespace_nowrap()
                    .text_color(input_color)
                    .child(input_label(&input)),
            );
        }

        let output_positions = output_port_positions(node);
        let output_dot_size = port_dot_size(zoom);
        let output_outer_size = output_dot_size + PORT_OUTLINE_WIDTH * 2.0;
        for (index, output) in node.kind.output_ports().iter().enumerate() {
            let output = (*output).to_owned();
            let (port_x, port_y) = output_positions[index];
            let is_pending = self
                .pending_connection
                .as_ref()
                .is_some_and(|(source, pending)| *source == id && pending == &output);
            let port_color = rgb(output_port_color(&output));
            let source = id;
            let label = output_label(&output);
            card = card.child(
                div()
                    .id(format!("node-output-{id}-{output}"))
                    .absolute()
                    .left(px(port_x * zoom - output_outer_size / 2.0))
                    .top(px(port_y * zoom - output_outer_size / 2.0))
                    .w(px(output_outer_size))
                    .h(px(output_outer_size))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(rgb(0x000000))
                    .cursor_pointer()
                    .child(
                        div()
                            .w(px(output_dot_size))
                            .h(px(output_dot_size))
                            .rounded_full()
                            .bg(if is_pending {
                                rgb(COLOR_ACCENT)
                            } else {
                                port_color
                            }),
                    )
                    .on_mouse_down(
                        UiMouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            this.finish_slider_edit_and_focus(window, cx);
                            let (x, y) = canvas_position(event);
                            this.canvas_pointer = (x, y);
                            if this.space_held {
                                this.drag_mode = Some(DragMode::Pan {
                                    last_x: x,
                                    last_y: y,
                                });
                            } else {
                                this.begin_connection(source, &output, cx);
                            }
                            cx.stop_propagation();
                        }),
                    ),
            );
            card = card.child(
                div()
                    .absolute()
                    .right(px(24.0 * zoom))
                    .top(px((port_y - NODE_PORT_ROW_HEIGHT / 2.0) * zoom))
                    .h(px(NODE_PORT_ROW_HEIGHT * zoom))
                    .flex()
                    .items_center()
                    .text_size(px(9.0 * zoom))
                    .line_height(px(12.0 * zoom))
                    .whitespace_nowrap()
                    .text_color(port_color)
                    .child(label),
            );
        }
        card
    }

    fn render_canvas(
        &self,
        canvas_width: f32,
        canvas_height: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let pan_x = self.pan_x;
        let pan_y = self.pan_y;
        let zoom = self.zoom;
        let nodes_by_id = self
            .graph
            .nodes
            .iter()
            .map(|node| (node.id, node))
            .collect::<HashMap<_, _>>();
        let edge_segments = prepare_canvas_edges(
            &self.graph.edges,
            &nodes_by_id,
            self.selected_edge.as_ref(),
            self.hovered_edge.as_ref(),
            pan_x,
            pan_y,
            zoom,
            canvas_width,
            canvas_height,
        );
        let pending_wire_start =
            self.pending_connection
                .as_ref()
                .and_then(|(source_id, output)| {
                    let source = nodes_by_id.get(source_id).copied()?;
                    let port_index = source
                        .kind
                        .output_ports()
                        .iter()
                        .position(|port| *port == output)?;
                    let position = output_port_positions(source)[port_index];
                    Some((
                        pan_x + (source.x + position.0) * zoom,
                        pan_y + (source.y + position.1) * zoom,
                    ))
                });
        let canvas_pointer = self.canvas_pointer;
        let connection_target = self.connection_target_at(canvas_pointer);
        let pending_wire_end = connection_target
            .as_ref()
            .and_then(|(id, input)| {
                let target = nodes_by_id.get(id).copied()?;
                let index = target
                    .kind
                    .input_ports()
                    .iter()
                    .position(|port| *port == input)?;
                let position = input_port_positions(target)[index];
                Some((
                    pan_x + (target.x + position.0) * zoom,
                    pan_y + (target.y + position.1) * zoom,
                ))
            })
            .unwrap_or(canvas_pointer);
        let pending_wire_colors = self
            .pending_connection
            .as_ref()
            .map(|(_, output)| {
                let start_color = output_port_color(output);
                let end_color = connection_target
                    .as_ref()
                    .and_then(|(id, input)| {
                        nodes_by_id
                            .get(id)
                            .map(|node| input_port_color(&node.kind, input))
                    })
                    .unwrap_or(start_color);
                (rgb(start_color), rgb(end_color))
            })
            .unwrap_or((rgb(COLOR_FLOW), rgb(COLOR_FLOW)));
        let painter = canvas(
            |_, _, _| (),
            move |bounds: Bounds<Pixels>, (), window, _| {
                paint_grid(bounds, pan_x, pan_y, zoom, window);
                paint_edges(bounds, &edge_segments, window);
                paint_connection_preview(
                    bounds,
                    pending_wire_start,
                    pending_wire_end,
                    pending_wire_colors,
                    window,
                );
            },
        )
        .size_full();
        let wire_layer = div()
            .id("canvas-background")
            .absolute()
            .size_full()
            .child(painter)
            .on_mouse_down(
                UiMouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    let (x, y) = canvas_position(event);
                    this.canvas_pointer = (x, y);
                    if event.click_count >= 2 && !this.space_held {
                        // 双击连线：断开该连线；双击空白：快速打开节点菜单。
                        if this.pending_connection.is_none() && this.select_edge_at((x, y), cx) {
                            this.disconnect_selected(cx);
                            this.status = "已断开连线".to_owned();
                            cx.stop_propagation();
                            cx.notify();
                            return;
                        }
                        let viewport = workspace_viewport(window);
                        let canvas_height = f32::from(viewport.height) - HEADER_HEIGHT;
                        let menu_x = x.clamp(6.0, (f32::from(viewport.width) - 576.0).max(6.0));
                        let menu_y = y.clamp(6.0, (canvas_height - 610.0).max(6.0));
                        this.open_context_menu((menu_x, menu_y), window, cx);
                        this.status = "选择节点".to_owned();
                        cx.stop_propagation();
                        cx.notify();
                        return;
                    }
                    if this.space_held {
                        this.drag_mode = Some(DragMode::Pan {
                            last_x: x,
                            last_y: y,
                        });
                    } else {
                        let additive = event.modifiers.shift
                            || event.modifiers.control
                            || event.modifiers.platform;
                        if !additive
                            && this.pending_connection.is_none()
                            && this.select_edge_at((x, y), cx)
                        {
                            this.drag_mode = None;
                            cx.stop_propagation();
                            return;
                        }
                        this.selected_edge = None;
                        this.drag_mode = Some(DragMode::Marquee {
                            start_x: x,
                            start_y: y,
                            current_x: x,
                            current_y: y,
                            moved: false,
                            additive,
                            base_selection: this.selected_nodes.clone(),
                        });
                    }
                    if this.pending_connection.is_some() {
                        this.pending_connection = None;
                        this.status = "连线已取消".to_owned();
                        cx.notify();
                    }
                }),
            );

        let compact_mode = zoom < COMPACT_ZOOM_THRESHOLD;
        let render_margin = canvas_render_margin(zoom);
        let mut visible_nodes: Vec<(&Node, (f32, f32, f32, f32))> =
            Vec::with_capacity(self.graph.nodes.len().min(512));
        for node in &self.graph.nodes {
            let rect = node_screen_rect(node, pan_x, pan_y, zoom);
            if rect.0 + rect.2 >= -render_margin
                && rect.0 <= canvas_width + render_margin
                && rect.1 + rect.3 >= -render_margin
                && rect.1 <= canvas_height + render_margin
            {
                visible_nodes.push((node, rect));
            }
        }
        let visible_count = visible_nodes.len();
        // 执行中的节点用随时间呼吸的光圈提示当前步骤（运行期间每 100ms 刷新一次）。
        let pulse = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| (elapsed.as_millis() % 1100) as f32 / 1100.0)
            .unwrap_or(0.0);
        let running_glow =
            rgb(0x59C98E).opacity(0.24 + 0.22 * (pulse * std::f32::consts::TAU).sin().abs());
        let selection_glow = rgb(COLOR_ACCENT).opacity(0.22);
        let mut node_elements: Vec<gpui::AnyElement> =
            Vec::with_capacity(visible_nodes.len() * 2 + 8);
        // 节点投影与选中/执行光圈：全部绘制在节点卡片下层，增加层次感。
        for (node, (left, top, width, height)) in &visible_nodes {
            node_elements.push(
                div()
                    .absolute()
                    .left(px(left + 2.0))
                    .top(px(top + 6.0))
                    .w(px(*width))
                    .h(px(*height))
                    .rounded(px(14.0))
                    .bg(rgb(0x05070B).opacity(0.42))
                    .into_any_element(),
            );
            let glow = if self.is_running && self.active_node == Some(node.id) {
                Some(running_glow)
            } else if self.selected_nodes.contains(&node.id) {
                Some(selection_glow)
            } else {
                None
            };
            if let Some(glow) = glow {
                node_elements.push(
                    div()
                        .absolute()
                        .left(px(left - 3.5))
                        .top(px(top - 3.5))
                        .w(px(width + 7.0))
                        .h(px(height + 7.0))
                        .rounded(px(15.0))
                        .border_2()
                        .border_color(glow)
                        .into_any_element(),
                );
            }
        }
        if compact_mode {
            for (node, rect) in &visible_nodes {
                node_elements.push(
                    self.render_node_compact(node, *rect, connection_target.clone(), cx)
                        .into_any_element(),
                );
            }
        } else {
            for (node, _) in &visible_nodes {
                node_elements.push(
                    self.render_node(node, connection_target.clone(), cx)
                        .into_any_element(),
                );
            }
        }
        let selection_marquee = if let Some(DragMode::Marquee {
            start_x,
            start_y,
            current_x,
            current_y,
            moved: true,
            ..
        }) = &self.drag_mode
        {
            div()
                .absolute()
                .left(px(start_x.min(*current_x)))
                .top(px(start_y.min(*current_y)))
                .w(px((current_x - start_x).abs().max(1.0)))
                .h(px((current_y - start_y).abs().max(1.0)))
                .border_1()
                .border_color(rgb(COLOR_ACCENT))
                .bg(rgb(COLOR_ACCENT).opacity(0.12))
                .into_any_element()
        } else {
            div().into_any_element()
        };
        let status_color = if self.progress_error {
            rgb(0xE37676)
        } else {
            rgb(COLOR_MUTED)
        };
        let status = self.status.clone();
        let zoom_label = format!("{:.0}%", self.zoom * 100.0);
        let connection_hint = self.pending_connection.as_ref().map(|(_, output)| {
            if self.context_menu.is_some() {
                format!("选择节点以完成连线 · {}", output_label(output))
            } else {
                format!("拖到输入端口并松开 · {}", output_label(output))
            }
        });
        let zoom_out = cx.listener(|this, _, window, cx| {
            let viewport = workspace_viewport(window);
            let center_x = f32::from(viewport.width) / 2.0;
            let center_y = (f32::from(viewport.height) - HEADER_HEIGHT).max(0.0) / 2.0;
            this.zoom_to(this.zoom / 1.12, center_x, center_y);
            cx.notify();
        });
        let zoom_in = cx.listener(|this, _, window, cx| {
            let viewport = workspace_viewport(window);
            let center_x = f32::from(viewport.width) / 2.0;
            let center_y = (f32::from(viewport.height) - HEADER_HEIGHT).max(0.0) / 2.0;
            this.zoom_to(this.zoom * 1.12, center_x, center_y);
            cx.notify();
        });
        let fit = cx.listener(|this, _, window, cx| {
            let viewport = workspace_viewport(window);
            this.fit_graph_to_view(f32::from(viewport.width), f32::from(viewport.height));
            cx.notify();
        });
        let reset_zoom = cx.listener(|this, _, window, cx| {
            let viewport = workspace_viewport(window);
            let center_x = f32::from(viewport.width) / 2.0;
            let center_y = (f32::from(viewport.height) - HEADER_HEIGHT).max(0.0) / 2.0;
            this.zoom_to(1.0, center_x, center_y);
            cx.notify();
        });
        let toggle_minimap = cx.listener(|this, _, _, cx| {
            this.show_minimap = !this.show_minimap;
            this.status = if this.show_minimap {
                "已显示缩略图".to_owned()
            } else {
                "已隐藏缩略图".to_owned()
            };
            cx.notify();
        });
        let toggle_help = cx.listener(|this, _, _, cx| {
            this.show_help = !this.show_help;
            cx.notify();
        });
        let total_nodes = self.graph.nodes.len();
        let visible_label = format!("{visible_count}/{total_nodes}");
        let context_menu_element = if let Some(position) = self.context_menu {
            self.render_context_menu(position, cx).into_any_element()
        } else {
            div().into_any_element()
        };
        let choice_picker_element = if let Some(picker) = self.choice_picker.as_ref() {
            self.render_choice_picker(picker, cx)
        } else {
            div().into_any_element()
        };
        let help_element = if self.show_help {
            self.render_help_overlay(canvas_width, cx)
                .into_any_element()
        } else {
            div().into_any_element()
        };
        let image_editor_element = if self.image_editor.is_some() {
            self.render_image_editor(canvas_width, canvas_height, cx)
        } else {
            div().into_any_element()
        };
        // 新建/空工作流时在画布中央显示上手提示。
        let empty_hint = if self.graph.nodes.len() <= 1 && !self.is_running && !self.show_help {
            div()
                .absolute()
                .left(px((canvas_width / 2.0 - 190.0).max(8.0)))
                .top(px((canvas_height / 2.0 - 26.0).max(8.0)))
                .w(px(380.0))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(5.0))
                .child(
                    div()
                        .text_size(px(13.0))
                        .text_color(rgb(0x8FA2BD))
                        .child("双击空白处或右键打开节点菜单"),
                )
                .child(
                    div()
                        .text_size(px(10.0))
                        .text_color(rgb(0x5F6B7E))
                        .child("拖拽节点 · 空格+拖动平移 · 滚轮缩放 · ? 查看快捷键"),
                )
                .into_any_element()
        } else {
            div().into_any_element()
        };
        let minimap_layout = if self.show_minimap {
            MiniMapLayout::new(
                &self.graph,
                self.pan_x,
                self.pan_y,
                self.zoom,
                canvas_width,
                canvas_height,
            )
        } else {
            None
        };
        let minimap_element = if let Some(layout) = minimap_layout {
            // 缩略图连线：使用节点索引避免每条边 O(N) 查找；超大工作流时省略连线保持流畅。
            let minimap_edges = if self.graph.edges.len() <= 700 {
                self.graph
                    .edges
                    .iter()
                    .filter_map(|edge| {
                        let from = nodes_by_id.get(&edge.from).copied()?;
                        let to = nodes_by_id.get(&edge.to).copied()?;
                        let port_index = from
                            .kind
                            .output_ports()
                            .iter()
                            .position(|port| *port == edge.output)?;
                        let input_index = to
                            .kind
                            .input_ports()
                            .iter()
                            .position(|port| *port == edge.input)?;
                        let from_position = output_port_positions(from)[port_index];
                        let to_position = input_port_positions(to)[input_index];
                        let start =
                            layout.map_point(from.x + from_position.0, from.y + from_position.1);
                        let end = layout.map_point(to.x + to_position.0, to.y + to_position.1);
                        Some((
                            start,
                            end,
                            output_port_color(&edge.output),
                            input_port_color(&to.kind, &edge.input),
                        ))
                    })
                    .collect::<Vec<_>>()
            } else {
                Vec::new()
            };
            let edge_painter = canvas(
                |_, _, _| (),
                move |bounds: Bounds<Pixels>, (), window, _| {
                    for (start, end, start_color, end_color) in &minimap_edges {
                        paint_line_gradient(
                            bounds,
                            *start,
                            *end,
                            rgb(*start_color).opacity(0.8),
                            rgb(*end_color).opacity(0.8),
                            6,
                            window,
                        );
                    }
                },
            )
            .size_full();
            let active_node = self.active_node;
            let minimap_selected = self.selected_nodes.clone();
            // 超大工作流缩略图抽样绘制，避免每帧创建上千个元素。
            let minimap_step = (self.graph.nodes.len() / 1200).max(1);
            let node_rectangles = self.graph.nodes.iter().step_by(minimap_step).map(|node| {
                let (left, top) = layout.map_point(node.x, node.y);
                let selected = minimap_selected.contains(&node.id);
                div()
                    .absolute()
                    .left(px(left))
                    .top(px(top))
                    .w(px((node_width(node) * layout.scale).max(3.0)))
                    .h(px((node_render_height(node) * layout.scale).max(3.0)))
                    .rounded(px(1.5))
                    .bg(rgb(if active_node == Some(node.id) {
                        0x59C98E
                    } else {
                        node.kind.accent()
                    }))
                    .when(active_node == Some(node.id), |node| {
                        node.border_1().border_color(rgb(0xD7FFE7))
                    })
                    .when(selected && active_node != Some(node.id), |node| {
                        node.border_1().border_color(rgb(COLOR_TEXT))
                    })
                    .into_any_element()
            });
            let (view_left, view_top, view_width, view_height) = layout.view_rect();
            let viewport = div()
                .absolute()
                .left(px(view_left))
                .top(px(view_top))
                .w(px(view_width))
                .h(px(view_height))
                .rounded(px(2.0))
                .border_1()
                .border_color(rgb(COLOR_ACCENT))
                .bg(rgb(COLOR_ACCENT).opacity(0.12));
            let center_x = (canvas_width / 2.0 - self.pan_x) / self.zoom;
            let center_y = (canvas_height / 2.0 - self.pan_y) / self.zoom;
            div()
                .id("canvas-minimap")
                .absolute()
                .left(px(layout.outer_left))
                .top(px(layout.outer_top))
                .w(px(MINIMAP_WIDTH))
                .h(px(MINIMAP_HEIGHT))
                .rounded(px(8.0))
                .border_1()
                .border_color(rgb(COLOR_BORDER))
                .bg(rgb(COLOR_PANEL).opacity(0.95))
                .hover(|style| style.border_color(rgb(0x4A5A75)))
                .p(px(MINIMAP_INSET))
                .cursor_pointer()
                .child(
                    div()
                        .relative()
                        .size_full()
                        .child(edge_painter)
                        .children(node_rectangles)
                        .child(viewport),
                )
                .on_mouse_down(
                    UiMouseButton::Left,
                    cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                        this.finish_slider_edit_and_focus(window, cx);
                        let (x, y) = canvas_position(event);
                        let (world_x, world_y) = layout.world_point(x, y);
                        let (view_x, view_y, view_w, view_h) = layout.view_rect();
                        let pointer_inside_view = x >= layout.outer_left + MINIMAP_INSET + view_x
                            && x <= layout.outer_left + MINIMAP_INSET + view_x + view_w
                            && y >= layout.outer_top + MINIMAP_INSET + view_y
                            && y <= layout.outer_top + MINIMAP_INSET + view_y + view_h;
                        let center_offset_x = if pointer_inside_view {
                            center_x - world_x
                        } else {
                            0.0
                        };
                        let center_offset_y = if pointer_inside_view {
                            center_y - world_y
                        } else {
                            0.0
                        };
                        this.pan_x =
                            layout.canvas_width / 2.0 - (world_x + center_offset_x) * this.zoom;
                        this.pan_y =
                            layout.canvas_height / 2.0 - (world_y + center_offset_y) * this.zoom;
                        this.drag_mode = Some(DragMode::MinimapPan {
                            layout,
                            center_offset_x,
                            center_offset_y,
                        });
                        cx.stop_propagation();
                        cx.notify();
                    }),
                )
                .on_mouse_down(
                    UiMouseButton::Right,
                    cx.listener(|_, _, _, cx| cx.stop_propagation()),
                )
                .into_any_element()
        } else {
            div().into_any_element()
        };

        div()
            .id("infinite-canvas")
            .relative()
            .flex_1()
            .overflow_hidden()
            .bg(rgb(COLOR_BG))
            .child(wire_layer)
            .children(node_elements)
            .child(selection_marquee)
            .child(minimap_element)
            .child(empty_hint)
            .child(
                // 左下角视图控件：缩放、1:1、适应、缩略图、快捷键。
                div()
                    .absolute()
                    .left(px(12.0))
                    .bottom(px(12.0))
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .rounded(px(9.0))
                    .border_1()
                    .border_color(rgb(COLOR_BORDER))
                    .bg(rgb(COLOR_PANEL).opacity(0.96))
                    .p(px(4.0))
                    .child(button("canvas-zoom-out", "−").on_click(zoom_out))
                    .child(
                        div()
                            .min_w(px(42.0))
                            .text_size(px(11.0))
                            .text_color(rgb(COLOR_TEXT))
                            .child(zoom_label),
                    )
                    .child(button("canvas-zoom-in", "+").on_click(zoom_in))
                    .child(button("canvas-reset-zoom", "1:1").on_click(reset_zoom))
                    .child(button("canvas-fit", "适应").on_click(fit))
                    .child(button("canvas-minimap-toggle", "缩略图").on_click(toggle_minimap))
                    .child(button("canvas-help-toggle", "快捷键").on_click(toggle_help))
                    .child(
                        div()
                            .pl(px(4.0))
                            .text_size(px(9.0))
                            .text_color(rgb(0x6B7688))
                            .child(visible_label),
                    )
                    .when(compact_mode, |bar| {
                        bar.child(
                            div()
                                .px(px(5.0))
                                .py(px(1.0))
                                .rounded(px(4.0))
                                .bg(rgb(0x3B4C66))
                                .text_size(px(9.0))
                                .text_color(rgb(0xA9C4E8))
                                .child("精简"),
                        )
                    }),
            )
            .on_drop::<ExternalPaths>(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                this.drop_image_on_canvas(paths, window, cx);
            }))
            .on_mouse_down(
                UiMouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.finish_slider_edit_and_focus(window, cx);
                    if this.context_menu.take().is_some() {
                        if this.pending_connection.take().is_some() {
                            this.status = "连线已取消".to_owned();
                        }
                        cx.notify();
                    }
                    cx.stop_propagation();
                }),
            )
            .on_mouse_down(
                UiMouseButton::Right,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    this.finish_slider_edit_and_focus(window, cx);
                    let (x, y) = canvas_position(event);
                    this.canvas_pointer = (x, y);
                    this.context_menu = None;
                    if this.pending_connection.take().is_some() {
                        this.status = "连线已取消".to_owned();
                    }
                    this.drag_mode = Some(DragMode::ContextGesture {
                        start_x: x,
                        start_y: y,
                        last_x: x,
                        last_y: y,
                        moved: false,
                    });
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .child(
                // 右下角状态胶囊：状态、可见/总节点、操作提示。
                div()
                    .absolute()
                    .right(px(14.0))
                    .bottom(px(14.0))
                    .flex()
                    .items_center()
                    .gap(px(7.0))
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(rgb(COLOR_BORDER))
                    .bg(rgb(COLOR_PANEL).opacity(0.94))
                    .px(px(10.0))
                    .py(px(5.0))
                    .child(
                        div()
                            .w(px(6.0))
                            .h(px(6.0))
                            .rounded_full()
                            .bg(if self.progress_error {
                                rgb(0xE37676)
                            } else if self.is_running {
                                rgb(0x59C98E)
                            } else {
                                rgb(0x6B7688)
                            }),
                    )
                    .child(
                        div()
                            .max_w(px(360.0))
                            .text_size(px(10.0))
                            .text_color(status_color)
                            .child(connection_hint.clone().unwrap_or_else(|| status.clone())),
                    )
                    .child(
                        div()
                            .text_size(px(9.0))
                            .text_color(rgb(0x6B7688))
                            .child(format!("{visible_count}/{total_nodes} 节点")),
                    )
                    .when(connection_hint.is_none(), |pill| {
                        pill.child(
                            div()
                                .text_size(px(9.0))
                                .text_color(rgb(0x566173))
                                .child("? 快捷键"),
                        )
                    }),
            )
            .child(help_element)
            .child(context_menu_element)
            .child(choice_picker_element)
            .child(image_editor_element)
            .on_mouse_down(
                UiMouseButton::Middle,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    this.finish_slider_edit_and_focus(window, cx);
                    let (x, y) = canvas_position(event);
                    this.drag_mode = Some(DragMode::Pan {
                        last_x: x,
                        last_y: y,
                    });
                    cx.stop_propagation();
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                let (x, y) = canvas_position(event);
                this.canvas_pointer = (x, y);
                match this.drag_mode.clone() {
                    Some(DragMode::MoveSelection {
                        nodes,
                        start_x,
                        start_y,
                        mut checkpointed,
                    }) => {
                        let dx = (x - start_x) / this.zoom;
                        let dy = (y - start_y) / this.zoom;
                        if (dx != 0.0 || dy != 0.0) && !checkpointed {
                            this.checkpoint_graph();
                            checkpointed = true;
                        }
                        for (id, start_node_x, start_node_y) in &nodes {
                            if let Some(node) = this.graph.node_mut(*id) {
                                node.x = start_node_x + dx;
                                node.y = start_node_y + dy;
                            }
                        }
                        if dx != 0.0 || dy != 0.0 {
                            this.mark_graph_changed();
                        }
                        this.drag_mode = Some(DragMode::MoveSelection {
                            nodes,
                            start_x,
                            start_y,
                            checkpointed,
                        });
                        cx.notify();
                    }
                    Some(DragMode::Marquee {
                        start_x,
                        start_y,
                        moved,
                        additive,
                        base_selection,
                        ..
                    }) => {
                        let has_moved = moved
                            || (x - start_x).powi(2) + (y - start_y).powi(2)
                                >= SELECTION_DRAG_THRESHOLD.powi(2);
                        if has_moved {
                            let left = start_x.min(x);
                            let right = start_x.max(x);
                            let top = start_y.min(y);
                            let bottom = start_y.max(y);
                            let mut selection = if additive {
                                base_selection.clone()
                            } else {
                                HashSet::new()
                            };
                            for node in &this.graph.nodes {
                                let node_left = this.pan_x + node.x * this.zoom;
                                let node_top = this.pan_y + node.y * this.zoom;
                                let node_right = node_left + node_width(node) * this.zoom;
                                let node_bottom = node_top + node_render_height(node) * this.zoom;
                                if node_left <= right
                                    && node_right >= left
                                    && node_top <= bottom
                                    && node_bottom >= top
                                {
                                    selection.insert(node.id);
                                }
                            }
                            if selection != this.selected_nodes {
                                this.selected_nodes = selection;
                                if !this
                                    .selected
                                    .is_some_and(|id| this.selected_nodes.contains(&id))
                                {
                                    this.selected = this
                                        .graph
                                        .nodes
                                        .iter()
                                        .rev()
                                        .find(|node| this.selected_nodes.contains(&node.id))
                                        .map(|node| node.id);
                                }
                                this.refresh_selection_status(false);
                                this.sync_property_input(cx);
                            }
                            cx.notify();
                        }
                        this.drag_mode = Some(DragMode::Marquee {
                            start_x,
                            start_y,
                            current_x: x,
                            current_y: y,
                            moved: has_moved,
                            additive,
                            base_selection,
                        });
                    }
                    Some(DragMode::Pan { last_x, last_y }) => {
                        this.pan_x += x - last_x;
                        this.pan_y += y - last_y;
                        this.drag_mode = Some(DragMode::Pan {
                            last_x: x,
                            last_y: y,
                        });
                        cx.notify();
                    }
                    Some(DragMode::MinimapPan {
                        layout,
                        center_offset_x,
                        center_offset_y,
                    }) => {
                        let (world_x, world_y) = layout.world_point(x, y);
                        this.pan_x =
                            layout.canvas_width / 2.0 - (world_x + center_offset_x) * this.zoom;
                        this.pan_y =
                            layout.canvas_height / 2.0 - (world_y + center_offset_y) * this.zoom;
                        this.drag_mode = Some(DragMode::MinimapPan {
                            layout,
                            center_offset_x,
                            center_offset_y,
                        });
                        cx.notify();
                    }
                    Some(DragMode::ContextGesture {
                        start_x,
                        start_y,
                        last_x,
                        last_y,
                        moved,
                    }) => {
                        let has_moved =
                            moved || (x - start_x).powi(2) + (y - start_y).powi(2) >= 16.0;
                        if has_moved {
                            let (dx, dy) = if moved {
                                (x - last_x, y - last_y)
                            } else {
                                (x - start_x, y - start_y)
                            };
                            this.pan_x += dx;
                            this.pan_y += dy;
                            cx.notify();
                        }
                        this.drag_mode = Some(DragMode::ContextGesture {
                            start_x,
                            start_y,
                            last_x: x,
                            last_y: y,
                            moved: has_moved,
                        });
                    }
                    Some(DragMode::ImagePaint {
                        id,
                        origin_x,
                        origin_y,
                        width,
                        height,
                    }) => {
                        if width > 0.0 && height > 0.0 {
                            let nx = (((x - origin_x) / width) * 1000.0).clamp(0.0, 1000.0) as u16;
                            let ny = (((y - origin_y) / height) * 1000.0).clamp(0.0, 1000.0) as u16;
                            if let Some(node) = this.graph.node_mut(id)
                                && let NodeKind::ImageEdit { strokes, .. } = &mut node.kind
                            {
                                match strokes.last_mut() {
                                    Some(stroke) => {
                                        if stroke.points.last() != Some(&(nx, ny)) {
                                            stroke.points.push((nx, ny));
                                            this.mark_graph_changed();
                                            cx.notify();
                                        }
                                    }
                                    None => {
                                        strokes.push(crate::kmauto::model::ImageStroke {
                                            points: vec![(nx, ny)],
                                            erase: false,
                                        });
                                        this.mark_graph_changed();
                                        cx.notify();
                                    }
                                }
                            }
                        }
                        this.drag_mode = Some(DragMode::ImagePaint {
                            id,
                            origin_x,
                            origin_y,
                            width,
                            height,
                        });
                    }
                    Some(DragMode::Slider {
                        id,
                        field,
                        mut before,
                    }) => {
                        if this.update_slider_from_x(id, field, x, cx)
                            && let Some(previous) = before.take()
                        {
                            this.push_undo_snapshot(previous);
                        }
                        this.drag_mode = Some(DragMode::Slider { id, field, before });
                    }
                    Some(DragMode::NodeResize {
                        id,
                        start_x,
                        start_y,
                        start_width,
                        start_height,
                        mut before,
                    }) => {
                        let next_width = (start_width + (x - start_x) / this.zoom)
                            .clamp(MIN_NODE_WIDTH, MAX_NODE_WIDTH);
                        let next_height = (start_height + (y - start_y) / this.zoom)
                            .clamp(MIN_NODE_HEIGHT, MAX_NODE_HEIGHT);
                        if let Some(node) = this.graph.node_mut(id) {
                            node.width = next_width;
                            node.height = next_height;
                            if let Some(previous) = before.take() {
                                this.push_undo_snapshot(previous);
                            }
                            this.mark_graph_changed();
                            cx.notify();
                        }
                        this.drag_mode = Some(DragMode::NodeResize {
                            id,
                            start_x,
                            start_y,
                            start_width,
                            start_height,
                            before,
                        });
                    }
                    None if this.pending_connection.is_some() => cx.notify(),
                    None => {
                        // 悬停高亮连线；指针位置未变化或菜单/帮助打开时跳过昂贵的曲线距离计算。
                        if (x, y) != this.last_hover_pointer {
                            this.last_hover_pointer = (x, y);
                            let hovered = if this.context_menu.is_none()
                                && !this.show_help
                                && this.image_editor.is_none()
                            {
                                this.edge_at((x, y))
                            } else {
                                None
                            };
                            if hovered != this.hovered_edge {
                                this.hovered_edge = hovered;
                                cx.notify();
                            }
                        }
                    }
                }
            }))
            .on_mouse_up(
                UiMouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    if matches!(this.drag_mode, Some(DragMode::NodeResize { .. })) {
                        this.drag_mode = None;
                        this.status = "节点尺寸已调整".to_owned();
                        cx.notify();
                    } else if matches!(this.drag_mode, Some(DragMode::ImagePaint { .. })) {
                        this.drag_mode = None;
                        this.status = "已绘制笔画".to_owned();
                        cx.notify();
                    } else if let Some(DragMode::Marquee {
                        moved: false,
                        additive: false,
                        ..
                    }) = this.drag_mode.take()
                    {
                        this.selected = None;
                        this.selected_nodes.clear();
                        this.refresh_selection_status(false);
                        this.sync_property_input(cx);
                        cx.notify();
                    } else {
                        this.drag_mode = None;
                    }
                    if this.pending_connection.is_some() {
                        if let Some((target, input)) =
                            this.connection_target_at(this.canvas_pointer)
                        {
                            this.complete_connection(target, &input, cx);
                        } else {
                            let (x, y) = this.canvas_pointer;
                            let viewport = workspace_viewport(window);
                            let canvas_height = f32::from(viewport.height) - HEADER_HEIGHT;
                            let menu_x = x.clamp(6.0, (f32::from(viewport.width) - 576.0).max(6.0));
                            let menu_y = y.clamp(6.0, (canvas_height - 610.0).max(6.0));
                            this.open_context_menu((menu_x, menu_y), window, cx);
                            this.status = "选择节点以完成连线".to_owned();
                            cx.notify();
                        }
                    }
                }),
            )
            .on_mouse_up(
                UiMouseButton::Middle,
                cx.listener(|this, _, _, _| this.drag_mode = None),
            )
            .on_mouse_up(
                UiMouseButton::Right,
                cx.listener(|this, _, window, cx| {
                    let Some(DragMode::ContextGesture {
                        start_x,
                        start_y,
                        moved: false,
                        ..
                    }) = this.drag_mode.take()
                    else {
                        return;
                    };
                    let viewport = workspace_viewport(window);
                    let canvas_height = f32::from(viewport.height) - HEADER_HEIGHT;
                    let menu_x = start_x.clamp(6.0, (f32::from(viewport.width) - 576.0).max(6.0));
                    let menu_y = start_y.clamp(6.0, (canvas_height - 610.0).max(6.0));
                    this.open_context_menu((menu_x, menu_y), window, cx);
                    cx.notify();
                }),
            )
            .on_scroll_wheel(cx.listener(|this, event: &ScrollWheelEvent, window, cx| {
                if this.context_menu.is_some() || this.show_help {
                    return;
                }
                this.finish_slider_edit_and_focus(window, cx);
                let pixel_delta = event.delta.pixel_delta(px(18.0));
                if event.modifiers.shift {
                    // Shift + 滚轮：水平/垂直平移画布，而不是缩放。
                    let horizontal = f32::from(pixel_delta.x);
                    let vertical = f32::from(pixel_delta.y);
                    if horizontal != 0.0 || vertical != 0.0 {
                        if horizontal != 0.0 {
                            this.pan_x += horizontal;
                        } else {
                            this.pan_y += vertical;
                        }
                        cx.notify();
                    }
                    return;
                }
                let delta = pixel_delta.y;
                if delta != px(0.0) {
                    let (x, y) = canvas_position(event);
                    let scroll_steps = f32::from(delta) / SCROLL_ZOOM_PIXELS_PER_STEP;
                    let factor = SCROLL_ZOOM_STEP_FACTOR.powf(scroll_steps);
                    this.zoom_to(this.zoom * factor, x, y);
                    cx.notify();
                }
            }))
    }

    /// 精简节点渲染：缩放较小时只保留标题条与端口，减少布局与绘制开销。
    fn render_node_compact(
        &self,
        node: &Node,
        rect: (f32, f32, f32, f32),
        connection_target: Option<(u64, String)>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let id = node.id;
        let (left, top, width, height) = rect;
        let zoom = self.zoom;
        let selected = self.selected_nodes.contains(&id);
        let active = self.selected == Some(id);
        let executing = self.is_running && self.active_node == Some(id);
        let accent = node.kind.accent();
        let border_color = if executing {
            rgb(0x59C98E)
        } else if selected {
            rgb(COLOR_ACCENT)
        } else if active {
            rgb(0x46536A)
        } else {
            rgb(COLOR_BORDER)
        };
        let pending_type = self
            .pending_connection
            .as_ref()
            .and_then(|(source, output)| {
                self.graph
                    .node(*source)
                    .and_then(|node| node.kind.output_port_type(output))
            });
        let mut card = div()
            .id(format!("compact-node-{id}"))
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(width))
            .h(px(height))
            .flex()
            .flex_col()
            .rounded(px((9.0 * zoom).max(4.0)))
            .border_1()
            .border_color(border_color)
            .when(executing, |card| card.border_2())
            .bg(rgb(COLOR_CARD))
            .child(
                div()
                    .h(px((16.0 * zoom).max(6.0)))
                    .w_full()
                    .px(px((5.0 * zoom).max(2.0)))
                    .flex()
                    .items_center()
                    .bg(rgb(accent))
                    .when(!matches!(node.kind, NodeKind::Start), |strip| {
                        strip.child(
                            div()
                                .id(format!("compact-node-close-{id}"))
                                .w(px((7.0 * zoom).max(4.0)))
                                .h(px((7.0 * zoom).max(4.0)))
                                .rounded_full()
                                .flex_none()
                                .bg(rgb(0xE37676))
                                .cursor_pointer()
                                .on_mouse_down(
                                    UiMouseButton::Left,
                                    cx.listener(|_, _, _, cx| cx.stop_propagation()),
                                )
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.delete_node(id, cx);
                                })),
                        )
                    })
                    .on_mouse_down(
                        UiMouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            this.finish_slider_edit_and_focus(window, cx);
                            let (x, y) = canvas_position(event);
                            if this.space_held {
                                this.drag_mode = Some(DragMode::Pan {
                                    last_x: x,
                                    last_y: y,
                                });
                                cx.stop_propagation();
                                return;
                            }
                            if !this.selected_nodes.contains(&id) {
                                this.select_node(id, cx);
                            }
                            let nodes = this
                                .selected_node_ids()
                                .into_iter()
                                .filter_map(|selected_id| {
                                    this.graph
                                        .node(selected_id)
                                        .map(|node| (selected_id, node.x, node.y))
                                })
                                .collect::<Vec<_>>();
                            this.drag_mode = Some(DragMode::MoveSelection {
                                nodes,
                                start_x: x,
                                start_y: y,
                                checkpointed: false,
                            });
                            cx.stop_propagation();
                        }),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .gap(px((4.0 * zoom).max(2.0)))
                    .px(px((8.0 * zoom).max(3.0)))
                    .overflow_hidden()
                    .child(
                        div()
                            .overflow_hidden()
                            .text_size(px((12.0 * zoom).clamp(8.0, 12.0)))
                            .text_color(rgb(if selected { COLOR_TEXT } else { 0xD8E1EE }))
                            .child(node.kind.title()),
                    ),
            )
            .on_mouse_down(
                UiMouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.finish_slider_edit_and_focus(window, cx);
                    let (x, y) = canvas_position(event);
                    this.canvas_pointer = (x, y);
                    if this.space_held {
                        this.drag_mode = Some(DragMode::Pan {
                            last_x: x,
                            last_y: y,
                        });
                        cx.stop_propagation();
                        return;
                    }
                    if event.click_count >= 2 {
                        this.begin_property_edit(id, window, cx);
                        cx.stop_propagation();
                        return;
                    }
                    this.selected_edge = None;
                    let additive = event.modifiers.shift
                        || event.modifiers.control
                        || event.modifiers.platform;
                    if additive {
                        this.toggle_node_selection(id, cx);
                        if !this.selected_nodes.contains(&id) {
                            this.drag_mode = None;
                            cx.stop_propagation();
                            return;
                        }
                    } else if !this.selected_nodes.contains(&id) {
                        this.select_node(id, cx);
                    }
                    let nodes = this
                        .selected_node_ids()
                        .into_iter()
                        .filter_map(|selected_id| {
                            this.graph
                                .node(selected_id)
                                .map(|node| (selected_id, node.x, node.y))
                        })
                        .collect::<Vec<_>>();
                    this.drag_mode = Some(DragMode::MoveSelection {
                        nodes,
                        start_x: x,
                        start_y: y,
                        checkpointed: false,
                    });
                    cx.stop_propagation();
                }),
            );
        let compact_port_dot = port_dot_size(zoom);
        let input_positions = input_port_positions(node);
        for (index, input) in node.kind.input_ports().iter().enumerate() {
            let input = (*input).to_owned();
            let (port_x, port_y) = input_positions[index];
            let compatible = pending_type
                .is_some_and(|data_type| node.kind.input_port_type(&input) == Some(data_type));
            let is_target = connection_target
                .as_ref()
                .is_some_and(|(target, target_input)| *target == id && target_input == &input);
            let color = input_port_color(&node.kind, &input);
            let target = id;
            let connection_input = input.clone();
            card = card.child(
                div()
                    .id(format!("compact-input-{id}-{input}"))
                    .absolute()
                    .left(px(port_x * zoom - compact_port_dot / 2.0))
                    .top(px(port_y * zoom - compact_port_dot / 2.0))
                    .w(px(compact_port_dot))
                    .h(px(compact_port_dot))
                    .rounded_full()
                    .when(is_target || compatible, |dot| {
                        dot.border_2().border_color(rgb(COLOR_TEXT))
                    })
                    .bg(rgb(if is_target || compatible {
                        if is_target { COLOR_ACCENT } else { 0x4E6B96 }
                    } else {
                        color
                    }))
                    .cursor_pointer()
                    .on_mouse_down(
                        UiMouseButton::Left,
                        cx.listener(|_, _, _, cx| cx.stop_propagation()),
                    )
                    .on_mouse_up(
                        UiMouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.complete_connection(target, &connection_input, cx)
                        }),
                    ),
            );
        }
        let output_positions = output_port_positions(node);
        let compact_output_outer = compact_port_dot + PORT_OUTLINE_WIDTH * 2.0;
        for (index, output) in node.kind.output_ports().iter().enumerate() {
            let output = (*output).to_owned();
            let (port_x, port_y) = output_positions[index];
            let is_pending = self
                .pending_connection
                .as_ref()
                .is_some_and(|(source, pending)| *source == id && pending == &output);
            let color = output_port_color(&output);
            let source = id;
            card = card.child(
                div()
                    .id(format!("compact-output-{id}-{output}"))
                    .absolute()
                    .left(px(port_x * zoom - compact_output_outer / 2.0))
                    .top(px(port_y * zoom - compact_output_outer / 2.0))
                    .w(px(compact_output_outer))
                    .h(px(compact_output_outer))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .bg(rgb(0x000000))
                    .cursor_pointer()
                    .child(
                        div()
                            .w(px(compact_port_dot))
                            .h(px(compact_port_dot))
                            .rounded_full()
                            .bg(rgb(if is_pending { COLOR_ACCENT } else { color })),
                    )
                    .on_mouse_down(
                        UiMouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            this.finish_slider_edit_and_focus(window, cx);
                            let (x, y) = canvas_position(event);
                            this.canvas_pointer = (x, y);
                            if this.space_held {
                                this.drag_mode = Some(DragMode::Pan {
                                    last_x: x,
                                    last_y: y,
                                });
                            } else {
                                this.begin_connection(source, &output, cx);
                            }
                            cx.stop_propagation();
                        }),
                    ),
            );
        }
        card
    }

    /// 快捷键与画布操作帮助面板。
    fn render_help_overlay(&self, canvas_width: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let close = cx.listener(|this, _, _, cx| {
            this.show_help = false;
            this.status = "就绪".to_owned();
            cx.notify();
        });
        let panel_width = (canvas_width - 48.0).clamp(320.0, 620.0);
        let left = ((canvas_width - panel_width) / 2.0).max(12.0);
        let left_rows = [
            ("空格 + 拖拽", "平移画布（中键 / 右键拖拽同样可平移）"),
            ("滚轮 / 触控板", "以鼠标位置为中心平滑缩放"),
            (
                "双击空白 / 右键",
                "多级节点菜单：悬停分类展开二级菜单，可搜索/最近使用",
            ),
            ("双击节点标题", "编辑节点参数（也可按 Enter）"),
            ("拖出输出端口", "靠近输入端口自动吸附并高亮"),
            ("Delete / Backspace", "删除所选节点或连线（先点击选中）"),
        ];
        let right_rows = [
            ("方向键 / Shift+方向键", "微调选中节点 4px / 16px"),
            ("Tab / Shift+Tab", "循环选择节点"),
            ("F5", "运行工作流；运行中再按一次停止"),
            ("F / Home / Ctrl+0", "聚焦所选 / 适配全部"),
            ("Ctrl+= / Ctrl+-", "放大 / 缩小画布"),
            ("Ctrl+E", "打开所选图像编辑节点的完整编辑器"),
            ("M / ?", "切换缩略图 / 本帮助"),
        ];
        let mut columns = div().flex().gap(px(20.0));
        for rows in [left_rows.as_slice(), right_rows.as_slice()] {
            let mut column = div().flex().flex_col().gap(px(7.0));
            for (shortcut, description) in rows {
                column = column.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(1.0))
                        .child(
                            div()
                                .text_size(px(10.5))
                                .text_color(rgb(0xA9BEDB))
                                .child(*shortcut),
                        )
                        .child(
                            div()
                                .text_size(px(9.5))
                                .text_color(rgb(0x7C8799))
                                .child(*description),
                        ),
                );
            }
            columns = columns.child(column);
        }
        div()
            .id("canvas-help-backdrop")
            .absolute()
            .left(px(0.0))
            .top(px(0.0))
            .size_full()
            .bg(rgb(0x05070B).opacity(0.55))
            .on_mouse_down(
                UiMouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.show_help = false;
                    this.status = "就绪".to_owned();
                    cx.notify();
                    cx.stop_propagation();
                }),
            )
            .child(
                div()
                    .absolute()
                    .left(px(left))
                    .top(px(52.0))
                    .w(px(panel_width))
                    .flex()
                    .flex_col()
                    .gap(px(14.0))
                    .rounded(px(12.0))
                    .border_1()
                    .border_color(rgb(COLOR_BORDER))
                    .bg(rgb(COLOR_PANEL).opacity(0.98))
                    .p(px(18.0))
                    .on_mouse_down(
                        UiMouseButton::Left,
                        cx.listener(|_, _, _, cx| cx.stop_propagation()),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(15.0))
                                    .text_color(rgb(COLOR_TEXT))
                                    .child("画布快捷操作"),
                            )
                            .child(button("help-close", "关闭").on_click(close)),
                    )
                    .child(
                        div()
                            .text_size(px(10.0))
                            .text_color(rgb(COLOR_MUTED))
                            .child(
                                "节点连接：输出端口类型需与输入端口匹配；拖到空白处可开菜单新建并自动连接。右键菜单为多级悬停菜单：左侧分类悬停即展开右侧节点，一级/二级同时显示。重复节点的循环分支在末端没有后继时会自动返回循环节点。CV 识图的“画面”输入每次执行都会抓取当前屏幕并应用预处理。选中图像编辑节点后按 Ctrl/Cmd+E 打开完整编辑器。缩放到 55% 以下会自动启用精简渲染，超大工作流仍保持流畅。",
                            ),
                    )
                    .child(columns),
            )
    }

    // ===================== 图像编辑器 =====================

    fn image_editor_layout(
        &self,
        editor: &ImageEditorState,
        canvas_width: f32,
        canvas_height: f32,
    ) -> ImageEditorLayout {
        let panel = (
            24.0,
            16.0,
            (canvas_width - 48.0).max(360.0),
            (canvas_height - 32.0).max(260.0),
        );
        let toolbar_height = if panel.2 < 1000.0 { 142.0 } else { 104.0 };
        let footer_height = 26.0;
        let area = (
            panel.0 + 10.0,
            panel.1 + toolbar_height,
            (panel.2 - 20.0).max(120.0),
            (panel.3 - toolbar_height - footer_height - 22.0).max(80.0),
        );
        let image_width = editor.image_size.0.max(1) as f32;
        let image_height = editor.image_size.1.max(1) as f32;
        let fit = (area.2 / image_width).min(area.3 / image_height);
        let scale = (fit * editor.zoom).max(0.02);
        let display_width = (image_width * scale).max(1.0);
        let display_height = (image_height * scale).max(1.0);
        let image = (
            area.0 + (area.2 - display_width) / 2.0 + editor.pan.0,
            area.1 + (area.3 - display_height) / 2.0 + editor.pan.1,
            display_width,
            display_height,
        );
        ImageEditorLayout { panel, area, image }
    }

    fn image_editor_norm(&self, layout: &ImageEditorLayout, x: f32, y: f32) -> (u16, u16) {
        let (image_x, image_y, image_w, image_h) = layout.image;
        (
            (((x - image_x) / image_w.max(1.0)) * 1000.0)
                .clamp(0.0, 1000.0)
                .round() as u16,
            (((y - image_y) / image_h.max(1.0)) * 1000.0)
                .clamp(0.0, 1000.0)
                .round() as u16,
        )
    }

    fn image_editor_handle_at(
        &self,
        layout: &ImageEditorLayout,
        pointer: (f32, f32),
    ) -> Option<ImageEditorHandle> {
        let editor = self.image_editor.as_ref()?;
        let handles = crop_handle_positions(layout.image, editor.draft.crop);
        handles
            .iter()
            .filter_map(|(handle, point)| {
                let distance = (pointer.0 - point.0).powi(2) + (pointer.1 - point.1).powi(2);
                (distance <= 14.0_f32.powi(2)).then_some((*handle, distance))
            })
            .min_by(|left, right| left.1.total_cmp(&right.1))
            .map(|(handle, _)| handle)
    }

    fn image_editor_push_undo_state(&mut self) {
        let Some(editor) = self.image_editor.as_mut() else {
            return;
        };
        editor.undo.push(editor.draft.clone());
        editor.redo.clear();
        let mut total = editor
            .undo
            .iter()
            .map(ImageEditDraft::undo_cost)
            .sum::<usize>();
        while editor.undo.len() > 24 || (total > 150_000 && editor.undo.len() > 1) {
            let removed = editor.undo.remove(0);
            total = total.saturating_sub(removed.undo_cost());
        }
    }

    fn image_editor_undo(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.image_editor.as_mut() else {
            return;
        };
        let Some(previous) = editor.undo.pop() else {
            return;
        };
        editor.redo.push(editor.draft.clone());
        editor.draft = previous;
        if editor.redo.len() > 24 {
            editor.redo.remove(0);
        }
        cx.notify();
    }

    fn image_editor_redo(&mut self, cx: &mut Context<Self>) {
        let Some(editor) = self.image_editor.as_mut() else {
            return;
        };
        let Some(next) = editor.redo.pop() else {
            return;
        };
        editor.undo.push(editor.draft.clone());
        editor.draft = next;
        if editor.undo.len() > 24 {
            editor.undo.remove(0);
        }
        cx.notify();
    }

    fn image_editor_zoom(&mut self, factor: f32, cx: &mut Context<Self>) {
        if let Some(editor) = self.image_editor.as_mut() {
            editor.zoom = (editor.zoom * factor).clamp(0.05, 8.0);
            cx.notify();
        }
    }

    fn image_editor_fit(&mut self, cx: &mut Context<Self>) {
        if let Some(editor) = self.image_editor.as_mut() {
            editor.zoom = 1.0;
            editor.pan = (0.0, 0.0);
            cx.notify();
        }
    }

    // The unified editor mounts only the image tools. The legacy workflow toolbar,
    // file commands and close handler are never rendered inside the canvas.
    pub(crate) fn begin_image_edit(
        &mut self,
        graph: Graph,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.graph = graph;
        self.open_image_editor(id, window, cx);
        self.image_editor
            .as_ref()
            .map(|_| ())
            .ok_or_else(|| self.status.clone())
    }

    pub(crate) fn image_edit_result(&self, id: u64) -> Option<NodeKind> {
        if self.image_editor.is_some() {
            return None;
        }
        self.graph.node(id).map(|node| node.kind.clone())
    }

    pub(crate) fn image_tools(
        &mut self,
        left: f32,
        width: f32,
        height: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.image_origin = (left, 0.0);
        self.canvas_viewport = (width, height);
        self.render_image_editor(width, height, cx)
    }

    fn image_pointer(&self, event: &impl HasPosition) -> (f32, f32) {
        let position = event.position();
        (
            f32::from(position.x) - self.image_origin.0,
            f32::from(position.y) - self.image_origin.1,
        )
    }

    fn open_image_editor(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(node) = self.graph.node(id) else {
            return;
        };
        if !matches!(node.kind, NodeKind::ImageEdit { .. }) {
            return;
        }
        let mut source_path = self.image_edit_base_preview(node);
        if source_path.is_none() && self.image_chain_has_screen_view(id) {
            // 屏幕视图还没抓到预览时，打开编辑器时立即抓一帧。
            if let Ok(path) = crate::kmauto::vision::capture_screen_preview() {
                self.screen_preview_path = Some(path);
                if let Some(node) = self.graph.node(id) {
                    source_path = self.image_edit_base_preview(node);
                }
            }
        }
        let Some(source_path) = source_path else {
            self.status = "图像编辑需要上游的“图像输入”或“实时屏幕视图”".to_owned();
            self.progress_error = true;
            cx.notify();
            return;
        };
        let image_size = image::image_dimensions(&source_path)
            .map(|(width, height)| (width.max(1), height.max(1)))
            .unwrap_or((1000, 1000));
        // 小图不要被“适应”放大到模糊：最大 2.5 倍显示，大图仍完整适配。
        let (canvas_width, canvas_height) = self.canvas_viewport;
        let fit_scale = ((canvas_width - 80.0).max(200.0) / image_size.0 as f32)
            .min((canvas_height - 220.0).max(160.0) / image_size.1 as f32);
        let initial_zoom = if fit_scale > 2.5 {
            2.5 / fit_scale
        } else {
            1.0
        };
        let draft = ImageEditDraft::from_kind(&node.kind);
        let brush_size = draft.brush_size.max(1);
        let before = self.snapshot();
        self.image_editor = Some(ImageEditorState {
            node_id: id,
            before,
            source_path: Some(source_path),
            image_size,
            draft,
            tool: ImageEditorTool::Brush,
            thickness: 4,
            filled: false,
            zoom: initial_zoom,
            pan: (0.0, 0.0),
            undo: Vec::new(),
            redo: Vec::new(),
            drag: None,
            show_source: false,
            cursor: None,
        });
        self.pending_connection = None;
        self.context_menu = None;
        self.drag_mode = None;
        self.selected = Some(id);
        self.selected_nodes.clear();
        self.selected_nodes.insert(id);
        window.focus(&self.focus_handle, cx);
        self.status = format!(
            "图像编辑器 · {}×{} · 画笔 {brush_size}px",
            image_size.0, image_size.1
        );
        self.progress_error = false;
        cx.notify();
    }

    fn cancel_image_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.image_editor.take().is_some() {
            self.status = "图像编辑已取消".to_owned();
        }
        if self.image_origin.1 != 0.0 {
            window.focus(&self.focus_handle, cx);
        }
        cx.notify();
    }

    fn apply_image_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(editor) = self.image_editor.take() else {
            return;
        };
        let Some(node) = self.graph.node_mut(editor.node_id) else {
            return;
        };
        editor.draft.write_to(&mut node.kind);
        if editor.before.graph != self.graph {
            self.push_undo_snapshot(editor.before);
            self.mark_graph_changed();
        }
        self.clear_preview_caches();
        self.sync_property_input(cx);
        if self.image_origin.1 != 0.0 {
            window.focus(&self.focus_handle, cx);
        }
        self.status = "图像编辑已应用".to_owned();
        cx.notify();
    }

    fn image_editor_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        canvas_width: f32,
        canvas_height: f32,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.image_editor.as_ref() else {
            return;
        };
        let layout = self.image_editor_layout(editor, canvas_width, canvas_height);
        let (x, y) = self.image_pointer(event);
        let inside = x >= layout.image.0 - 8.0
            && x <= layout.image.0 + layout.image.2 + 8.0
            && y >= layout.image.1 - 8.0
            && y <= layout.image.1 + layout.image.3 + 8.0;
        if !inside {
            return;
        }
        let point = self.image_editor_norm(&layout, x, y);
        let tool = editor.tool;
        let start_crop = editor.draft.crop;
        if let Some(handle) = self.image_editor_handle_at(&layout, (x, y)) {
            self.image_editor_push_undo_state();
            if let Some(editor) = self.image_editor.as_mut() {
                editor.drag = Some(ImageEditorDrag::Crop {
                    handle,
                    start_crop,
                    start_point: point,
                });
            }
            cx.notify();
            return;
        }
        match tool {
            ImageEditorTool::Pan => {
                if let Some(editor) = self.image_editor.as_mut() {
                    editor.drag = Some(ImageEditorDrag::Pan { last: (x, y) });
                }
            }
            ImageEditorTool::Brush | ImageEditorTool::Eraser => {
                self.image_editor_push_undo_state();
                if let Some(editor) = self.image_editor.as_mut() {
                    let erase = editor.tool == ImageEditorTool::Eraser;
                    editor.draft.strokes.push(ImageStroke {
                        points: vec![point],
                        erase,
                    });
                    editor.drag = Some(ImageEditorDrag::Paint { last: point });
                }
            }
            _ => {
                self.image_editor_push_undo_state();
                if let Some(editor) = self.image_editor.as_mut() {
                    editor.drag = Some(ImageEditorDrag::Shape {
                        start: point,
                        current: point,
                    });
                }
            }
        }
        cx.notify();
    }

    fn image_editor_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        canvas_width: f32,
        canvas_height: f32,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.image_editor.as_ref() else {
            return;
        };
        let layout = self.image_editor_layout(editor, canvas_width, canvas_height);
        let (x, y) = self.image_pointer(event);
        let point = self.image_editor_norm(&layout, x, y);
        let inside = x >= layout.area.0
            && x <= layout.area.0 + layout.area.2
            && y >= layout.area.1
            && y <= layout.area.1 + layout.area.3;
        let drag = editor.drag.clone();
        match drag {
            Some(ImageEditorDrag::Paint { last }) => {
                if let Some(editor) = self.image_editor.as_mut()
                    && let Some(stroke) = editor.draft.strokes.last_mut()
                {
                    if stroke.points.last() != Some(&point) {
                        stroke.points.push(point);
                        editor.drag = Some(ImageEditorDrag::Paint { last: point });
                        cx.notify();
                    }
                }
                let _ = last;
            }
            Some(ImageEditorDrag::Shape { start, .. }) => {
                if let Some(editor) = self.image_editor.as_mut() {
                    editor.drag = Some(ImageEditorDrag::Shape {
                        start,
                        current: point,
                    });
                }
                cx.notify();
            }
            Some(ImageEditorDrag::Pan { last }) => {
                if let Some(editor) = self.image_editor.as_mut() {
                    editor.pan.0 += x - last.0;
                    editor.pan.1 += y - last.1;
                    editor.drag = Some(ImageEditorDrag::Pan { last: (x, y) });
                }
                cx.notify();
            }
            Some(ImageEditorDrag::Crop {
                handle,
                start_crop,
                start_point,
            }) => {
                if let Some(editor) = self.image_editor.as_mut() {
                    editor.draft.crop = adjust_crop(start_crop, handle, start_point, point);
                }
                cx.notify();
            }
            None => {
                let cursor = inside.then_some(point);
                if let Some(editor) = self.image_editor.as_mut()
                    && editor.cursor != cursor
                {
                    editor.cursor = cursor;
                    cx.notify();
                }
            }
        }
    }

    fn image_editor_mouse_up(
        &mut self,
        canvas_width: f32,
        canvas_height: f32,
        cx: &mut Context<Self>,
    ) {
        let Some(editor) = self.image_editor.as_ref() else {
            return;
        };
        let drag = editor.drag.clone();
        let tool = editor.tool;
        let color = editor.draft.paint_color;
        let thickness = editor.thickness.max(1);
        let filled = editor.filled;
        let _ = (canvas_width, canvas_height);
        match drag {
            Some(ImageEditorDrag::Shape { start, current }) => {
                let kind = match tool {
                    ImageEditorTool::Rectangle => ImageShapeKind::Rectangle,
                    ImageEditorTool::Ellipse => ImageShapeKind::Ellipse,
                    ImageEditorTool::Line => ImageShapeKind::Line,
                    ImageEditorTool::Arrow => ImageShapeKind::Arrow,
                    _ => return,
                };
                let (left, right) = if start.0 <= current.0 {
                    (start.0, current.0)
                } else {
                    (current.0, start.0)
                };
                let (top, bottom) = if start.1 <= current.1 {
                    (start.1, current.1)
                } else {
                    (current.1, start.1)
                };
                let shape = ImageShape {
                    kind,
                    left: if matches!(kind, ImageShapeKind::Line | ImageShapeKind::Arrow) {
                        start.0
                    } else {
                        left
                    },
                    top: if matches!(kind, ImageShapeKind::Line | ImageShapeKind::Arrow) {
                        start.1
                    } else {
                        top
                    },
                    right: if matches!(kind, ImageShapeKind::Line | ImageShapeKind::Arrow) {
                        current.0
                    } else {
                        right
                    },
                    bottom: if matches!(kind, ImageShapeKind::Line | ImageShapeKind::Arrow) {
                        current.1
                    } else {
                        bottom
                    },
                    color,
                    thickness,
                    filled: filled && !matches!(kind, ImageShapeKind::Line | ImageShapeKind::Arrow),
                    erase: false,
                };
                if let Some(editor) = self.image_editor.as_mut() {
                    editor.draft.shapes.push(shape);
                    editor.drag = None;
                }
                cx.notify();
            }
            Some(_) => {
                if let Some(editor) = self.image_editor.as_mut() {
                    editor.drag = None;
                }
                cx.notify();
            }
            None => {}
        }
    }

    pub(crate) fn handle_image_editor_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let key = event.keystroke.key.as_str();
        let modifiers = event.keystroke.modifiers;
        let secondary = modifiers.control || modifiers.platform;
        match key {
            "escape" => {
                self.cancel_image_editor(window, cx);
                return true;
            }
            "enter" => {
                self.apply_image_editor(window, cx);
                return true;
            }
            "z" if secondary => {
                if modifiers.shift {
                    self.image_editor_redo(cx);
                } else {
                    self.image_editor_undo(cx);
                }
                return true;
            }
            "y" if secondary => {
                self.image_editor_redo(cx);
                return true;
            }
            "delete" | "backspace" => {
                self.image_editor_undo(cx);
                return true;
            }
            "f" if !secondary => {
                self.image_editor_fit(cx);
                return true;
            }
            "[" => {
                if let Some(editor) = self.image_editor.as_mut() {
                    if modifiers.shift {
                        editor.thickness = (editor.thickness.saturating_sub(1)).max(1);
                    } else {
                        editor.draft.brush_size =
                            (editor.draft.brush_size.saturating_sub(1)).max(1);
                    }
                    cx.notify();
                }
                return true;
            }
            "]" => {
                if let Some(editor) = self.image_editor.as_mut() {
                    if modifiers.shift {
                        editor.thickness = editor.thickness.saturating_add(1).min(64);
                    } else {
                        editor.draft.brush_size = editor.draft.brush_size.saturating_add(1).min(64);
                    }
                    cx.notify();
                }
                return true;
            }
            "-" | "_" => {
                self.image_editor_zoom(1.0 / 1.15, cx);
                return true;
            }
            "=" | "+" => {
                self.image_editor_zoom(1.15, cx);
                return true;
            }
            _ => {}
        }
        let tool = match key {
            "1" | "b" => Some(ImageEditorTool::Brush),
            "2" | "e" => Some(ImageEditorTool::Eraser),
            "3" | "r" => Some(ImageEditorTool::Rectangle),
            "4" | "o" => Some(ImageEditorTool::Ellipse),
            "5" | "l" => Some(ImageEditorTool::Line),
            "6" | "a" => Some(ImageEditorTool::Arrow),
            "7" | "p" => Some(ImageEditorTool::Pan),
            _ => None,
        };
        if let Some(tool) = tool {
            if let Some(editor) = self.image_editor.as_mut() {
                editor.tool = tool;
                editor.drag = None;
                cx.notify();
            }
            return true;
        }
        // 编辑器打开时吞掉其余按键，避免触发画布快捷键。
        true
    }

    fn render_image_editor(
        &self,
        canvas_width: f32,
        canvas_height: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(editor) = self.image_editor.as_ref() else {
            return div().into_any_element();
        };
        let layout = self.image_editor_layout(editor, canvas_width, canvas_height);
        let panel = layout.panel;
        let area = layout.area;
        let image = layout.image;
        let draft = &editor.draft;
        let crop = draft.crop;
        let pending_shape = match (&editor.drag, editor.tool) {
            (Some(ImageEditorDrag::Shape { start, current }), tool) if tool.is_shape() => {
                let kind = match tool {
                    ImageEditorTool::Rectangle => ImageShapeKind::Rectangle,
                    ImageEditorTool::Ellipse => ImageShapeKind::Ellipse,
                    ImageEditorTool::Line => ImageShapeKind::Line,
                    ImageEditorTool::Arrow => ImageShapeKind::Arrow,
                    _ => unreachable!(),
                };
                let (left, right) = (start.0.min(current.0), start.0.max(current.0));
                let (top, bottom) = (start.1.min(current.1), start.1.max(current.1));
                let is_line = matches!(kind, ImageShapeKind::Line | ImageShapeKind::Arrow);
                Some(ImageShape {
                    kind,
                    left: if is_line { start.0 } else { left },
                    top: if is_line { start.1 } else { top },
                    right: if is_line { current.0 } else { right },
                    bottom: if is_line { current.1 } else { bottom },
                    color: draft.paint_color,
                    thickness: editor.thickness.max(1),
                    filled: editor.filled && !is_line,
                    erase: false,
                })
            }
            _ => None,
        };

        // ---------- 工具栏第一行：工具 / 颜色 / 尺寸 ----------
        let mut tool_row = div()
            .absolute()
            .left(px(10.0))
            .top(px(30.0))
            .w(px((panel.2 - 20.0).max(100.0)))
            .h(px(area.1 - panel.1 - 70.0))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(5.0));
        let tools = [
            (ImageEditorTool::Brush, "image-editor-tool-brush"),
            (ImageEditorTool::Eraser, "image-editor-tool-eraser"),
            (ImageEditorTool::Rectangle, "image-editor-tool-rect"),
            (ImageEditorTool::Ellipse, "image-editor-tool-ellipse"),
            (ImageEditorTool::Line, "image-editor-tool-line"),
            (ImageEditorTool::Arrow, "image-editor-tool-arrow"),
            (ImageEditorTool::Pan, "image-editor-tool-pan"),
        ];
        for (tool, id) in tools {
            let selected = editor.tool == tool;
            tool_row = tool_row.child(
                div()
                    .rounded(px(6.0))
                    .px(px(2.0))
                    .py(px(1.0))
                    .when(selected, |wrapper| {
                        wrapper
                            .bg(rgb(0x2B3A50))
                            .border_1()
                            .border_color(rgb(COLOR_ACCENT))
                    })
                    .child(button(id, tool.label()).on_click(cx.listener(
                        move |this, _, _, cx| {
                            if let Some(editor) = this.image_editor.as_mut() {
                                editor.tool = tool;
                                editor.drag = None;
                            }
                            cx.notify();
                        },
                    ))),
            );
        }
        tool_row = tool_row.child(div().w(px(10.0)));
        let colors = [
            0xFF_FFFFu32,
            0x000000,
            0x808080,
            0xE37676,
            0x59C98E,
            0x6DA9F8,
            0xE4AA58,
            0xB99CEC,
        ];
        for (index, color) in colors.into_iter().enumerate() {
            let selected = (draft.paint_color & 0xFF_FFFF) == color;
            tool_row = tool_row.child(
                div()
                    .id(format!("image-editor-color-{index}"))
                    .w(px(18.0))
                    .h(px(18.0))
                    .rounded_full()
                    .border_2()
                    .border_color(rgb(if selected { COLOR_TEXT } else { COLOR_BORDER }))
                    .bg(rgb(color))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(editor) = this.image_editor.as_mut() {
                            editor.draft.paint_color = color;
                        }
                        cx.notify();
                    })),
            );
        }
        tool_row = tool_row
            .child(div().w(px(10.0)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(3.0))
                    .child(
                        div()
                            .text_size(px(10.0))
                            .text_color(rgb(COLOR_MUTED))
                            .child(format!("画笔 {}px", draft.brush_size)),
                    )
                    .child(
                        button("image-editor-brush-minus", "−").on_click(cx.listener(
                            |this, _, _, cx| {
                                if let Some(editor) = this.image_editor.as_mut() {
                                    editor.draft.brush_size =
                                        editor.draft.brush_size.saturating_sub(1).max(1);
                                }
                                cx.notify();
                            },
                        )),
                    )
                    .child(button("image-editor-brush-plus", "+").on_click(cx.listener(
                        |this, _, _, cx| {
                            if let Some(editor) = this.image_editor.as_mut() {
                                editor.draft.brush_size =
                                    editor.draft.brush_size.saturating_add(1).min(64);
                            }
                            cx.notify();
                        },
                    ))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(3.0))
                    .child(
                        div()
                            .text_size(px(10.0))
                            .text_color(rgb(COLOR_MUTED))
                            .child(format!("线宽 {}", editor.thickness)),
                    )
                    .child(
                        button("image-editor-thickness-minus", "−").on_click(cx.listener(
                            |this, _, _, cx| {
                                if let Some(editor) = this.image_editor.as_mut() {
                                    editor.thickness = editor.thickness.saturating_sub(1).max(1);
                                }
                                cx.notify();
                            },
                        )),
                    )
                    .child(
                        button("image-editor-thickness-plus", "+").on_click(cx.listener(
                            |this, _, _, cx| {
                                if let Some(editor) = this.image_editor.as_mut() {
                                    editor.thickness = editor.thickness.saturating_add(1).min(64);
                                }
                                cx.notify();
                            },
                        )),
                    ),
            )
            .child(
                button(
                    "image-editor-filled",
                    if editor.filled { "填充" } else { "描边" },
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(editor) = this.image_editor.as_mut() {
                        editor.filled = !editor.filled;
                    }
                    cx.notify();
                })),
            )
            .child(
                button(
                    "image-editor-source",
                    if editor.show_source {
                        "显示原图"
                    } else {
                        "显示效果"
                    },
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(editor) = this.image_editor.as_mut() {
                        editor.show_source = !editor.show_source;
                    }
                    cx.notify();
                })),
            );

        // ---------- 工具栏第二行：历史 / 清理 / 缩放 / 应用 ----------
        let can_undo = !editor.undo.is_empty();
        let can_redo = !editor.redo.is_empty();
        let row_two = div()
            .absolute()
            .left(px(10.0))
            .top(px(area.1 - panel.1 - 36.0))
            .w(px((panel.2 - 20.0).max(100.0)))
            .h(px(30.0))
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(
                button("image-editor-undo", "撤销")
                    .disabled(!can_undo)
                    .on_click(cx.listener(|this, _, _, cx| this.image_editor_undo(cx))),
            )
            .child(
                button("image-editor-redo", "重做")
                    .disabled(!can_redo)
                    .on_click(cx.listener(|this, _, _, cx| this.image_editor_redo(cx))),
            )
            .child(
                button("image-editor-clear-strokes", "清空笔画").on_click(cx.listener(
                    |this, _, _, cx| {
                        this.image_editor_push_undo_state();
                        if let Some(editor) = this.image_editor.as_mut() {
                            editor.draft.strokes.clear();
                        }
                        cx.notify();
                    },
                )),
            )
            .child(
                button("image-editor-clear-shapes", "清空图形").on_click(cx.listener(
                    |this, _, _, cx| {
                        this.image_editor_push_undo_state();
                        if let Some(editor) = this.image_editor.as_mut() {
                            editor.draft.shapes.clear();
                        }
                        cx.notify();
                    },
                )),
            )
            .child(
                button("image-editor-reset-crop", "复位裁剪").on_click(cx.listener(
                    |this, _, _, cx| {
                        this.image_editor_push_undo_state();
                        if let Some(editor) = this.image_editor.as_mut() {
                            editor.draft.crop = (0, 0, 1000, 1000);
                        }
                        cx.notify();
                    },
                )),
            )
            .child(
                button("image-editor-fit", "适应")
                    .on_click(cx.listener(|this, _, _, cx| this.image_editor_fit(cx))),
            )
            .child(
                button("image-editor-zoom-out", "−")
                    .on_click(cx.listener(|this, _, _, cx| this.image_editor_zoom(1.0 / 1.15, cx))),
            )
            .child(
                button("image-editor-zoom-in", "+")
                    .on_click(cx.listener(|this, _, _, cx| this.image_editor_zoom(1.15, cx))),
            )
            .child(
                div()
                    .text_size(px(10.0))
                    .text_color(rgb(COLOR_MUTED))
                    .child(format!("{:.0}%", editor.zoom * 100.0)),
            )
            .child(div().flex_1())
            .when(panel.2 >= 1000.0, |row| {
                row.child(div().text_size(px(10.0)).text_color(rgb(0x7C8799)).child(
                    "1-7/字母切换工具 · [ ] 尺寸 · Ctrl+Z 撤销 · 拖动边角裁剪 · Enter 应用 · Esc 取消",
                ))
            })
            .child(
                button("image-editor-cancel", "取消").on_click(
                    cx.listener(|this, _, window, cx| this.cancel_image_editor(window, cx)),
                ),
            )
            .child(
                button("image-editor-apply", "应用").on_click(
                    cx.listener(|this, _, window, cx| this.apply_image_editor(window, cx)),
                ),
            );

        // ---------- 图像与叠加层 ----------
        let image_offset = (image.0 - area.0, image.1 - area.1);
        let fallback_offset = image_offset;
        let image_element = match &editor.source_path {
            Some(path) => img(path.clone())
                .id("image-editor-image")
                .absolute()
                .left(px(image_offset.0))
                .top(px(image_offset.1))
                .w(px(image.2))
                .h(px(image.3))
                .with_fallback(move || {
                    div()
                        .absolute()
                        .left(px(fallback_offset.0))
                        .top(px(fallback_offset.1))
                        .w(px(image.2))
                        .h(px(image.3))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(12.0))
                        .text_color(rgb(COLOR_MUTED))
                        .child("无法预览图像")
                        .into_any_element()
                })
                .into_any_element(),
            None => div().into_any_element(),
        };
        let paint_strokes = draft.strokes.clone();
        let paint_shapes = draft.shapes.clone();
        let paint_color = draft.paint_color;
        let brush_size = draft.brush_size;
        let pixel_scale = image.2 / editor.image_size.0.max(1) as f32;
        let cursor = editor.cursor;
        let show_source = editor.show_source;
        let tool = editor.tool;
        let painter = canvas(
            |_, _, _| (),
            move |bounds: Bounds<Pixels>, (), window, _| {
                paint_image_editor_overlay(
                    window,
                    (f32::from(bounds.origin.x), f32::from(bounds.origin.y)),
                    (image.2, image.3),
                    &paint_strokes,
                    &paint_shapes,
                    pending_shape.as_ref(),
                    crop,
                    paint_color,
                    brush_size,
                    cursor,
                    show_source,
                    pixel_scale,
                    tool,
                );
            },
        )
        .size_full();
        let canvas_width_for_events = canvas_width;
        let canvas_height_for_events = canvas_height;
        let area_element = div()
            .id("image-editor-surface")
            .absolute()
            .left(px(area.0 - panel.0))
            .top(px(area.1 - panel.1))
            .w(px(area.2))
            .h(px(area.3))
            .overflow_hidden()
            .rounded(px(6.0))
            .bg(rgb(0x0B0F15))
            .cursor_crosshair()
            .child(image_element)
            .child(
                div()
                    .absolute()
                    .left(px(image_offset.0))
                    .top(px(image_offset.1))
                    .w(px(image.2))
                    .h(px(image.3))
                    .child(painter),
            )
            .on_mouse_down(
                UiMouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    this.image_editor_mouse_down(
                        event,
                        canvas_width_for_events,
                        canvas_height_for_events,
                        cx,
                    );
                    cx.stop_propagation();
                }),
            )
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                this.image_editor_mouse_move(
                    event,
                    canvas_width_for_events,
                    canvas_height_for_events,
                    cx,
                );
                cx.stop_propagation();
            }))
            .on_mouse_up(
                UiMouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.image_editor_mouse_up(
                        canvas_width_for_events,
                        canvas_height_for_events,
                        cx,
                    );
                    cx.stop_propagation();
                }),
            )
            .on_mouse_down(
                UiMouseButton::Middle,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    let (x, y) = this.image_pointer(event);
                    if let Some(editor) = this.image_editor.as_mut() {
                        editor.drag = Some(ImageEditorDrag::Pan { last: (x, y) });
                    }
                    cx.stop_propagation();
                }),
            )
            .on_mouse_up(
                UiMouseButton::Middle,
                cx.listener(|this, _, _, cx| {
                    if let Some(editor) = this.image_editor.as_mut() {
                        editor.drag = None;
                    }
                    cx.stop_propagation();
                }),
            )
            .on_scroll_wheel(cx.listener(|this, event: &ScrollWheelEvent, _, cx| {
                let delta = f32::from(event.delta.pixel_delta(px(18.0)).y);
                if delta != 0.0 {
                    this.image_editor_zoom(1.15_f32.powf(delta / 54.0), cx);
                }
                cx.stop_propagation();
            }));

        let footer = div()
            .absolute()
            .left(px(12.0))
            .right(px(12.0))
            .bottom(px(6.0))
            .h(px(20.0))
            .flex()
            .items_center()
            .justify_between()
            .text_size(px(10.0))
            .text_color(rgb(0x7C8799))
            .child(format!(
                "裁剪 左{} 上{} 右{} 下{} ‰ · 笔画 {} · 图形 {} · 撤销 {}",
                crop.0,
                crop.1,
                crop.2,
                crop.3,
                draft.strokes.len(),
                draft.shapes.len(),
                editor.undo.len()
            ))
            .child(match cursor {
                Some((nx, ny)) => format!(
                    "坐标 {nx}/{ny} ‰ · 图像 {}×{} · 显示 {:.0}%",
                    editor.image_size.0,
                    editor.image_size.1,
                    editor.zoom * 100.0
                ),
                None => "拖动边角调整裁剪 · 中键拖动画布 · 滚轮缩放".to_owned(),
            });

        let panel_element = div()
            .id("image-editor-panel")
            .absolute()
            .left(px(panel.0))
            .top(px(panel.1))
            .w(px(panel.2))
            .h(px(panel.3))
            .rounded(px(12.0))
            .border_1()
            .border_color(rgb(COLOR_BORDER))
            .bg(rgb(COLOR_PANEL))
            .child(
                div()
                    .absolute()
                    .left(px(12.0))
                    .top(px(8.0))
                    .text_size(px(13.0))
                    .text_color(rgb(COLOR_TEXT))
                    .child("图像编辑器"),
            )
            .child(tool_row)
            .child(row_two)
            .child(area_element)
            .child(footer)
            .on_mouse_down(
                UiMouseButton::Left,
                cx.listener(|_, _, _, cx| cx.stop_propagation()),
            )
            .on_mouse_down(
                UiMouseButton::Right,
                cx.listener(|_, _, _, cx| cx.stop_propagation()),
            )
            .on_scroll_wheel(cx.listener(|_, _, _, cx| cx.stop_propagation()));

        div()
            .id("image-editor-backdrop")
            .absolute()
            .left(px(0.0))
            .top(px(0.0))
            .size_full()
            .bg(rgb(0x05070B).opacity(0.72))
            .child(panel_element)
            .on_mouse_down(
                UiMouseButton::Left,
                cx.listener(|_, _, _, cx| cx.stop_propagation()),
            )
            .on_scroll_wheel(cx.listener(|_, _, _, cx| cx.stop_propagation()))
            .into_any_element()
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let workspace = cx.weak_entity();
        window.on_window_should_close(cx, move |window, app| {
            workspace
                .update(app, |this, cx| this.confirm_unsaved_changes(window, cx))
                .unwrap_or(true)
        });
        // 有实时屏幕视图节点时，后台刷新预览；拖动或平移画布时暂停，避免交互卡顿。
        self.ensure_screen_capture(cx);
        // 窗口以最大化打开时，构造期视口尺寸可能仍是默认值：启动后短时间内持续跟随真实视口适配。
        if self.pending_initial_fit {
            let viewport = workspace_viewport(window);
            let viewport = (f32::from(viewport.width), f32::from(viewport.height));
            if viewport.0 > 100.0 {
                if viewport != self.last_fit_viewport {
                    self.last_fit_viewport = viewport;
                    self.fit_graph_to_view(viewport.0, viewport.1);
                }
                if Instant::now() >= self.initial_fit_deadline {
                    self.pending_initial_fit = false;
                } else {
                    // 启动窗口期持续请求重绘，等待最大化/尺寸稳定。
                    cx.notify();
                }
            }
        }
        let save = cx.listener(|this, _, window, cx| this.save_graph(window, cx));
        let open = cx.listener(|this, _, window, cx| this.open_graph(window, cx));
        let new_workflow = cx.listener(|this, _, window, cx| this.new_graph(window, cx));
        let toggle_help = cx.listener(|this, _, _, cx| {
            this.show_help = !this.show_help;
            cx.notify();
        });
        let run_label = if self.is_running {
            if self.is_paused { "继续" } else { "暂停" }
        } else {
            "运行"
        };
        let run = cx.listener(|this, _, _, cx| this.run(cx));
        let stop = cx.listener(|this, _, _, cx| this.stop(cx));
        let delete = cx.listener(|this, _, _, cx| this.delete_selected(cx));
        let disconnect = cx.listener(|this, _, _, cx| this.disconnect_selected(cx));
        let undo = cx.listener(|this, _, _, cx| this.undo_graph(cx));
        let redo = cx.listener(|this, _, _, cx| this.redo_graph(cx));
        let duplicate = cx.listener(|this, _, window, cx| {
            let viewport = workspace_viewport(window);
            let canvas_width = f32::from(viewport.width);
            let canvas_height = (f32::from(viewport.height) - HEADER_HEIGHT).max(0.0);
            let anchor = this.canvas_center_world(canvas_width, canvas_height);
            let view = this.canvas_placement_view(canvas_width, canvas_height);
            this.duplicate_selected_at(anchor, view, cx);
        });
        let undo_enabled = !self.undo_stack.is_empty();
        let redo_enabled = !self.redo_stack.is_empty();
        let has_unsaved_changes = self.has_unsaved_changes();
        let selected_nodes = self.selected_nodes.clone();
        let selected_has_edges =
            self.graph.edges.iter().any(|edge| {
                selected_nodes.contains(&edge.from) || selected_nodes.contains(&edge.to)
            });
        let can_disconnect = selected_has_edges || self.selected_edge.is_some();
        let has_deletable_selection = self.has_deletable_selection();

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
                    .px(px(18.0))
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
                                    .w(px(10.0))
                                    .h(px(10.0))
                                    .rounded_full()
                                    .bg(rgb(COLOR_ACCENT)),
                            )
                            .child(div().text_size(px(17.0)).child("KMAuto"))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(rgb(COLOR_MUTED))
                                    .child("无限画布"),
                            )
                            .when(has_unsaved_changes, |brand| {
                                brand.child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(rgb(0xE4AA58))
                                        .child("未保存"),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(button("new-workflow", "新建").on_click(new_workflow))
                            .child(button("open-workflow", "打开").on_click(open))
                            .child(button("save-workflow", "保存").on_click(save))
                            .child(
                                button("undo-workflow", "撤销")
                                    .disabled(!undo_enabled)
                                    .on_click(undo),
                            )
                            .child(
                                button("redo-workflow", "重做")
                                    .disabled(!redo_enabled)
                                    .on_click(redo),
                            )
                            .when(has_deletable_selection, |bar| {
                                bar.child(
                                    button("duplicate-selected-nodes", "复制").on_click(duplicate),
                                )
                            })
                            .when(can_disconnect, |bar| {
                                bar.child(
                                    button("disconnect-selected-node", "断开").on_click(disconnect),
                                )
                            })
                            .when(has_deletable_selection, |bar| {
                                bar.child(
                                    button("delete-selected-node", "删除")
                                        .destructive()
                                        .on_click(delete),
                                )
                            })
                            .child(
                                button(
                                    "header-help-toggle",
                                    if self.show_help {
                                        "关闭帮助"
                                    } else {
                                        "快捷键"
                                    },
                                )
                                .on_click(toggle_help),
                            )
                            .child(button("run-workflow", run_label).on_click(run))
                            .when(self.is_running, |bar| {
                                bar.child(button("stop-workflow", "停止").on_click(stop))
                            }),
                    ),
            )
            .child({
                let viewport = workspace_viewport(window);
                let canvas_width = f32::from(viewport.width);
                let canvas_height = (f32::from(viewport.height) - HEADER_HEIGHT).max(0.0);
                self.canvas_viewport = (canvas_width, canvas_height);
                self.render_canvas(canvas_width, canvas_height, cx)
            })
            .capture_action::<Up>(cx.listener(|this, _: &Up, window, cx| {
                if this.choice_picker.is_some() {
                    this.move_choice_picker_selection(-1, window, cx);
                } else {
                    this.move_context_menu_selection(-1, window, cx);
                }
            }))
            .capture_action::<Down>(cx.listener(|this, _: &Down, window, cx| {
                if this.choice_picker.is_some() {
                    this.move_choice_picker_selection(1, window, cx);
                } else {
                    this.move_context_menu_selection(1, window, cx);
                }
            }))
            .capture_action::<Enter>(cx.listener(|this, _: &Enter, window, cx| {
                if this.editing_slider.is_some() {
                    this.finish_slider_edit(cx);
                    window.focus(&this.focus_handle, cx);
                    cx.stop_propagation();
                } else if this.choice_picker.is_some()
                    && this
                        .menu_search_input
                        .read(cx)
                        .focus_handle(cx)
                        .is_focused(window)
                {
                    this.apply_choice_picker_selection(cx);
                    window.focus(&this.focus_handle, cx);
                    cx.stop_propagation();
                } else if this.context_menu.is_some()
                    && this
                        .menu_search_input
                        .read(cx)
                        .focus_handle(cx)
                        .is_focused(window)
                {
                    let query_is_empty =
                        this.menu_search_input.read(cx).content().trim().is_empty();
                    if this.context_menu_category.is_none() && query_is_empty {
                        if let Some(category) =
                            Self::context_menu_categories().get(this.context_menu_selection)
                        {
                            this.context_menu_category = Some(*category);
                            this.context_menu_selection = 0;
                            cx.notify();
                        }
                    } else {
                        let choices = this.visible_context_menu_choices(cx);
                        if let Some((_, menu_id, _, kind)) =
                            choices.get(this.context_menu_selection).cloned()
                            && let Some(position) = this.context_menu
                        {
                            this.record_recent_menu(menu_id);
                            this.add_node_at(kind, position, window, cx);
                            window.focus(&this.focus_handle, cx);
                        }
                    }
                    cx.stop_propagation();
                } else if this.context_menu.is_none()
                    && this.pending_connection.is_none()
                    && let Some(id) = this.selected
                    && this
                        .graph
                        .node(id)
                        .is_some_and(|node| node.kind.property_text().is_some())
                {
                    // 回车快速进入选中节点的参数编辑。
                    this.begin_property_edit(id, window, cx);
                    cx.stop_propagation();
                }
            }))
            .capture_action::<Escape>(cx.listener(|this, _: &Escape, window, cx| {
                if this.editing_slider.is_some() {
                    this.cancel_slider_edit(cx);
                    window.focus(&this.focus_handle, cx);
                    cx.stop_propagation();
                } else if this.choice_picker.is_some() {
                    this.close_choice_picker(cx);
                    window.focus(&this.focus_handle, cx);
                    cx.stop_propagation();
                } else if this.context_menu.is_some() {
                    if this.pending_connection.take().is_some() {
                        this.status = "连线已取消".to_owned();
                    }
                    this.context_menu = None;
                    this.drag_mode = None;
                    window.focus(&this.focus_handle, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                if event.keystroke.key.eq_ignore_ascii_case("f5")
                    && !event.keystroke.modifiers.modified()
                    && !event.is_held
                {
                    if this.is_running {
                        this.stop(cx);
                    } else {
                        this.run(cx);
                    }
                    cx.stop_propagation();
                }
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                this.handle_key_down(event, window, cx);
            }))
            .on_key_up(cx.listener(|this, event: &KeyUpEvent, _, _| {
                if event.keystroke.key == "space" {
                    this.space_held = false;
                }
            }))
            .on_mouse_down(
                UiMouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    if this.choice_picker.is_some() {
                        this.close_choice_picker(cx);
                    }
                    this.finish_slider_edit_and_focus(window, cx);
                }),
            )
    }
}

#[allow(dead_code)]
pub fn launch() {
    Application::with_platform(gpui_platform::current_platform(false))
        .with_assets(gpuikit::assets())
        .run(|cx| {
            gpuikit::init(cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Maximized(Bounds::centered(
                    None,
                    size(px(1440.0), px(900.0)),
                    cx,
                ))),
                ..Default::default()
            };
            cx.open_window(options, |window, cx| {
                cx.new(|cx| Workspace::new(window, cx))
            })
            .expect("无法打开 KMAuto 窗口");
        });
}

#[cfg(test)]
mod choice_tests {
    use super::*;

    #[test]
    fn mouse_button_choices_are_searchable_and_valid() {
        let options = Workspace::choice_picker_options(ChoicePickerKind::MouseButton);
        assert_eq!(options.len(), 5);
        assert!(options.iter().any(|option| option.search.contains("滚轮")));
        assert!(
            options
                .iter()
                .all(|option| MouseButton::parse(&option.value).is_some())
        );
    }

    #[test]
    fn keyboard_choices_cover_common_keys_and_parse() {
        let options = Workspace::choice_picker_options(ChoicePickerKind::Key);
        assert!(options.iter().any(|option| option.value == "CTRL"));
        assert!(options.iter().any(|option| option.value == "F24"));
        assert!(options.iter().any(|option| option.value == "NUMPAD0"));
        assert!(options.iter().any(|option| option.search.contains("回车")));
        assert!(
            options
                .iter()
                .all(|option| execution::parse_key(&option.value).is_some())
        );
    }

    #[test]
    fn context_menu_groups_related_nodes_together() {
        let choices = Workspace::context_menu_choices();
        let category = |menu_id: &str| {
            choices
                .iter()
                .find(|choice| choice.1 == menu_id)
                .map(|choice| choice.0)
        };
        assert_eq!(category("menu-repeat"), Some("流程"));
        assert_eq!(category("menu-key-branch"), Some("键盘"));
        assert_eq!(category("menu-mouse-button-branch"), Some("鼠标"));
        assert_eq!(category("menu-image-dilate"), Some("图像"));
        assert_eq!(category("menu-image-erode"), Some("图像"));
        assert_eq!(category("menu-find-image"), Some("CV 识图"));
        assert_eq!(category("menu-click-match"), Some("CV 识图"));
        assert!(
            choices
                .iter()
                .all(|choice| Workspace::menu_category_order().contains(&choice.0))
        );
    }

    #[test]
    fn port_and_connection_colors_follow_shared_data_types() {
        assert_eq!(Workspace::menu_category_color("流程"), COLOR_FLOW);

        let wait = NodeKind::Wait { milliseconds: 1 };
        assert_eq!(input_port_color(&wait, "flow"), output_port_color("next"));
        assert_eq!(output_port_color("next"), COLOR_FLOW);

        let grayscale = NodeKind::ImageGrayscale;
        assert_eq!(
            input_port_color(&grayscale, "image"),
            output_port_color("image")
        );

        let branch = NodeKind::IfBoolean;
        assert_eq!(
            input_port_color(&branch, "condition"),
            output_port_color("boolean")
        );
        assert_ne!(output_port_color("true"), output_port_color("false"));

        let logic = NodeKind::LogicAnd;
        assert_eq!(input_port_color(&logic, "a"), input_port_color(&logic, "b"));

        let mut category_colors = Workspace::menu_display_categories()
            .into_iter()
            .map(Workspace::menu_category_color)
            .collect::<Vec<_>>();
        category_colors.sort_unstable();
        category_colors.dedup();
        assert_eq!(
            category_colors.len(),
            Workspace::menu_display_categories().len()
        );

        let mut data_colors = vec![
            COLOR_FLOW,
            COLOR_IMAGE,
            COLOR_MOVEMENT,
            COLOR_BOOLEAN,
            COLOR_FALSE,
            COLOR_BODY,
            COLOR_DONE,
        ];
        data_colors.sort_unstable();
        data_colors.dedup();
        assert_eq!(data_colors.len(), 7);
    }

    #[test]
    fn connection_gradient_keeps_output_and_input_colors() {
        let source = Node {
            id: 1,
            kind: NodeKind::IfBoolean,
            x: 0.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
        };
        let target = Node {
            id: 2,
            kind: NodeKind::Wait { milliseconds: 1 },
            x: 400.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
        };
        let nodes = [source, target];
        let nodes_by_id = nodes.iter().map(|node| (node.id, node)).collect();
        let edges = [Edge {
            from: 1,
            output: "true".to_owned(),
            to: 2,
            input: "flow".to_owned(),
        }];
        let painted = prepare_canvas_edges(
            &edges,
            &nodes_by_id,
            None,
            None,
            0.0,
            0.0,
            1.0,
            800.0,
            600.0,
        );
        assert_eq!(painted.len(), 1);
        assert_eq!(painted[0].start_color, COLOR_BOOLEAN);
        assert_eq!(painted[0].end_color, COLOR_FLOW);

        let midpoint = interpolate_rgba(rgb(COLOR_BOOLEAN), rgb(COLOR_FLOW), 0.5);
        assert_ne!(midpoint, rgb(COLOR_BOOLEAN));
        assert_ne!(midpoint, rgb(COLOR_FLOW));
    }
}

fn node_port_row_count(kind: &NodeKind) -> usize {
    kind.input_ports().len().max(kind.output_ports().len())
}

fn input_port_positions(node: &Node) -> Vec<(f32, f32)> {
    node.kind
        .input_ports()
        .iter()
        .enumerate()
        .map(|(index, _)| {
            (
                canvas_core::PORT_INSET,
                NODE_TITLE_HEIGHT
                    + NODE_DIVIDER_HEIGHT
                    + NODE_PORT_ROW_HEIGHT * index as f32
                    + NODE_PORT_ROW_HEIGHT / 2.0,
            )
        })
        .collect()
}

fn output_port_positions(node: &Node) -> Vec<(f32, f32)> {
    node.kind
        .output_ports()
        .iter()
        .enumerate()
        .map(|(index, _)| {
            (
                node_width(node) - canvas_core::PORT_OUTPUT_INSET,
                NODE_TITLE_HEIGHT
                    + NODE_DIVIDER_HEIGHT
                    + NODE_PORT_ROW_HEIGHT * index as f32
                    + NODE_PORT_ROW_HEIGHT / 2.0,
            )
        })
        .collect()
}

fn is_image_preprocessing_node(kind: &NodeKind) -> bool {
    matches!(
        kind,
        NodeKind::ImageGrayscale
            | NodeKind::ImageThreshold { .. }
            | NodeKind::ImageBlur { .. }
            | NodeKind::ImageEdges { .. }
            | NodeKind::ImageContrast { .. }
            | NodeKind::ImageEdit { .. }
            | NodeKind::ImageResize { .. }
            | NodeKind::ImageFlip { .. }
            | NodeKind::ImageRotate { .. }
            | NodeKind::ImageInvert
            | NodeKind::ImageMedianBlur { .. }
            | NodeKind::ImageDilate { .. }
            | NodeKind::ImageErode { .. }
            | NodeKind::ImageSharpen { .. }
            | NodeKind::ImageEqualize
            | NodeKind::ImageBrightness { .. }
            | NodeKind::ImageConvolve { .. }
            | NodeKind::ImageAdaptiveThreshold { .. }
            | NodeKind::ImageMorphology { .. }
    )
}

fn image_preprocess_operation(kind: &NodeKind) -> Option<crate::kmauto::vision::ImagePreprocess> {
    match kind {
        NodeKind::ImageGrayscale => Some(crate::kmauto::vision::ImagePreprocess::Grayscale),
        NodeKind::ImageThreshold { level } => {
            Some(crate::kmauto::vision::ImagePreprocess::Threshold(*level))
        }
        NodeKind::ImageBlur { radius } => {
            Some(crate::kmauto::vision::ImagePreprocess::Blur(*radius))
        }
        NodeKind::ImageEdges { threshold } => {
            Some(crate::kmauto::vision::ImagePreprocess::Edges(*threshold))
        }
        NodeKind::ImageContrast { amount } => {
            Some(crate::kmauto::vision::ImagePreprocess::Contrast(*amount))
        }
        NodeKind::ImageResize { width, height } => {
            Some(crate::kmauto::vision::ImagePreprocess::Resize {
                width: *width,
                height: *height,
            })
        }
        NodeKind::ImageFlip { mode } => {
            Some(crate::kmauto::vision::ImagePreprocess::Flip { mode: *mode })
        }
        NodeKind::ImageRotate { degrees } => {
            Some(crate::kmauto::vision::ImagePreprocess::Rotate { degrees: *degrees })
        }
        NodeKind::ImageInvert => Some(crate::kmauto::vision::ImagePreprocess::Invert),
        NodeKind::ImageMedianBlur { radius } => {
            Some(crate::kmauto::vision::ImagePreprocess::MedianBlur { radius: *radius })
        }
        NodeKind::ImageDilate { radius } => {
            Some(crate::kmauto::vision::ImagePreprocess::Dilate { radius: *radius })
        }
        NodeKind::ImageErode { radius } => {
            Some(crate::kmauto::vision::ImagePreprocess::Erode { radius: *radius })
        }
        NodeKind::ImageSharpen { amount } => {
            Some(crate::kmauto::vision::ImagePreprocess::Sharpen { amount: *amount })
        }
        NodeKind::ImageEqualize => Some(crate::kmauto::vision::ImagePreprocess::Equalize),
        NodeKind::ImageBrightness { delta } => {
            Some(crate::kmauto::vision::ImagePreprocess::Brightness { delta: *delta })
        }
        NodeKind::ImageConvolve { kernel } => {
            Some(crate::kmauto::vision::ImagePreprocess::Convolve {
                kernel: kernel.clone(),
            })
        }
        NodeKind::ImageAdaptiveThreshold { block_size, c } => {
            Some(crate::kmauto::vision::ImagePreprocess::AdaptiveThreshold {
                block_size: *block_size,
                c: *c,
            })
        }
        NodeKind::ImageMorphology { mode, radius } => {
            Some(crate::kmauto::vision::ImagePreprocess::Morphology {
                mode: *mode,
                radius: *radius,
            })
        }
        NodeKind::ImageEdit {
            crop_left,
            crop_top,
            crop_right,
            crop_bottom,
            brush_size,
            paint_color,
            strokes,
            shapes,
        } => Some(crate::kmauto::vision::ImagePreprocess::ManualEdit {
            crop_left: *crop_left,
            crop_top: *crop_top,
            crop_right: *crop_right,
            crop_bottom: *crop_bottom,
            brush_size: *brush_size,
            paint_color: *paint_color,
            strokes: strokes.clone(),
            shapes: shapes.clone(),
        }),
        _ => None,
    }
}

fn image_preview_box(
    path: Option<PathBuf>,
    node_id: u64,
    zoom: f32,
    empty_label: &'static str,
) -> AnyElement {
    image_preview_box_with_height(path, node_id, zoom, empty_label, 90.0)
}

/// CV 识图「画面输入」预览的合成缓存键。
///
/// `preprocessed_preview_path` 以节点 ID 作为缓存键（并写进临时文件名），
/// 而同一个 CV 识图节点还可能有 "image" 模板链预览，因此把最高位置 1 得到一个
/// 不会与真实节点 ID（自增生成，远小于 2^63）冲突的合成键。
fn scene_preview_cache_key(node_id: u64) -> u64 {
    node_id ^ (1u64 << 63)
}

fn node_content_width(node: &Node) -> f32 {
    if node.width > 0.0 {
        node.width.clamp(MIN_NODE_WIDTH, MAX_NODE_WIDTH)
    } else {
        NODE_WIDTH
    }
}

fn node_width(node: &Node) -> f32 {
    node_content_width(node)
}

fn node_render_height(node: &Node) -> f32 {
    if node.height > 0.0 {
        node.height.clamp(MIN_NODE_HEIGHT, MAX_NODE_HEIGHT)
    } else {
        node_height(&node.kind)
    }
}

fn node_height(kind: &NodeKind) -> f32 {
    let port_rows = node_port_row_count(kind);
    node_base_height(kind) + NODE_DIVIDER_HEIGHT + NODE_PORT_ROW_HEIGHT * port_rows as f32
}

pub(crate) fn node_base_height(kind: &NodeKind) -> f32 {
    match kind {
        NodeKind::Start | NodeKind::Stop => 132.0,
        NodeKind::ImageInput { .. } => 226.0,
        NodeKind::Wait { .. }
        | NodeKind::Repeat { .. }
        | NodeKind::Click { .. }
        | NodeKind::ClickMatch { .. }
        | NodeKind::MouseDown { .. }
        | NodeKind::MouseUp { .. }
        | NodeKind::PressKey { .. }
        | NodeKind::KeyDown { .. }
        | NodeKind::KeyUp { .. }
        | NodeKind::Hotkey { .. }
        | NodeKind::TypeText { .. }
        | NodeKind::IfKeyDown { .. }
        | NodeKind::MatchMoveSettings { .. } => 164.0,
        NodeKind::ImageGrayscale
        | NodeKind::ImageThreshold { .. }
        | NodeKind::ImageBlur { .. }
        | NodeKind::ImageEdges { .. }
        | NodeKind::ImageContrast { .. }
        | NodeKind::ImageResize { .. }
        | NodeKind::ImageFlip { .. }
        | NodeKind::ImageRotate { .. }
        | NodeKind::ImageInvert
        | NodeKind::ImageMedianBlur { .. }
        | NodeKind::ImageDilate { .. }
        | NodeKind::ImageErode { .. }
        | NodeKind::ImageSharpen { .. }
        | NodeKind::ImageEqualize
        | NodeKind::ImageBrightness { .. } => 256.0,
        NodeKind::ImageConvolve { .. }
        | NodeKind::ImageAdaptiveThreshold { .. }
        | NodeKind::ImageMorphology { .. } => 300.0,
        NodeKind::MoveMouse { .. }
        | NodeKind::MoveMouseRelative { .. }
        | NodeKind::Scroll { .. } => 176.0,
        NodeKind::MoveToMatch => 158.0,
        NodeKind::FindImage { .. } => 430.0,
        NodeKind::MoveMouseSmooth { .. } | NodeKind::MoveMouseBezier { .. } => 208.0,
        NodeKind::RandomWait { .. } => 200.0,
        NodeKind::DragMouse { .. } => 250.0,
        NodeKind::BooleanValue { .. }
        | NodeKind::IfMouseButtonDown { .. }
        | NodeKind::LogicNot
        | NodeKind::LogicAnd
        | NodeKind::LogicOr
        | NodeKind::IfBoolean => 150.0,
        NodeKind::CompareValues { .. } => 210.0,
        NodeKind::CheckPixelColor { .. } => 180.0,
        NodeKind::RepeatWhile { .. } => 200.0,
        NodeKind::LaunchApp { .. } => 190.0,
        NodeKind::SaveImage { .. } => 300.0,
        NodeKind::ScreenView => 320.0,
        NodeKind::ImageEdit { .. } => 470.0,
        NodeKind::Comment { .. } => 150.0,
    }
}

fn find_nearest_clear_offset(mut is_clear: impl FnMut((f32, f32)) -> bool) -> (f32, f32) {
    if is_clear((0.0, 0.0)) {
        return (0.0, 0.0);
    }

    let mut ring = 1_i32;
    loop {
        let mut candidates = Vec::with_capacity(ring as usize * 8);
        for dx in -ring..=ring {
            for dy in -ring..=ring {
                if dx.abs() == ring || dy.abs() == ring {
                    candidates.push((dx, dy));
                }
            }
        }
        candidates.sort_unstable_by_key(|(dx, dy)| {
            i64::from(*dx) * i64::from(*dx) + i64::from(*dy) * i64::from(*dy)
        });

        for (dx, dy) in candidates {
            let offset = (
                dx as f32 * CLEARANCE_SEARCH_STEP,
                dy as f32 * CLEARANCE_SEARCH_STEP,
            );
            if is_clear(offset) {
                return offset;
            }
        }

        ring += 1;
    }
}

fn grid_offset_bounds(
    rect: CanvasWorldBounds,
    bounds: CanvasWorldBounds,
) -> Option<((i32, i32), (i32, i32))> {
    let min_x = ((bounds.0 - rect.0) / CLEARANCE_SEARCH_STEP).ceil() as i32;
    let min_y = ((bounds.1 - rect.1) / CLEARANCE_SEARCH_STEP).ceil() as i32;
    let max_x = ((bounds.2 - rect.2) / CLEARANCE_SEARCH_STEP).floor() as i32;
    let max_y = ((bounds.3 - rect.3) / CLEARANCE_SEARCH_STEP).floor() as i32;
    (min_x <= max_x && min_y <= max_y).then_some(((min_x, min_y), (max_x, max_y)))
}

fn rects_intersect(first: CanvasWorldBounds, second: CanvasWorldBounds) -> bool {
    first.0 < second.2 && second.0 < first.2 && first.1 < second.3 && second.1 < first.3
}

fn find_nearest_clear_offset_in_bounds(
    bounds: ((i32, i32), (i32, i32)),
    mut is_clear: impl FnMut((f32, f32)) -> bool,
) -> Option<(f32, f32)> {
    let ((min_x, min_y), (max_x, max_y)) = bounds;
    if min_x > max_x || min_y > max_y {
        return None;
    }

    let origin_x = 0_i32.clamp(min_x, max_x);
    let origin_y = 0_i32.clamp(min_y, max_y);
    let max_ring = (origin_x - min_x)
        .max(max_x - origin_x)
        .max(origin_y - min_y)
        .max(max_y - origin_y);

    for ring in 0..=max_ring {
        let mut candidates = Vec::with_capacity(ring as usize * 8);
        for dx in -ring..=ring {
            for dy in -ring..=ring {
                if ring == 0 || dx.abs() == ring || dy.abs() == ring {
                    let x = origin_x + dx;
                    let y = origin_y + dy;
                    if (min_x..=max_x).contains(&x) && (min_y..=max_y).contains(&y) {
                        candidates.push((x, y));
                    }
                }
            }
        }
        candidates.sort_unstable_by_key(|(x, y)| {
            i64::from(*x) * i64::from(*x) + i64::from(*y) * i64::from(*y)
        });

        for (x, y) in candidates {
            let offset = (
                x as f32 * CLEARANCE_SEARCH_STEP,
                y as f32 * CLEARANCE_SEARCH_STEP,
            );
            if is_clear(offset) {
                return Some(offset);
            }
        }
    }

    None
}

fn snapshot_cost(graph: &Graph) -> usize {
    let edit_cost = graph
        .nodes
        .iter()
        .map(|node| match &node.kind {
            NodeKind::ImageEdit {
                strokes, shapes, ..
            } => {
                1 + strokes
                    .iter()
                    .map(|stroke| stroke.points.len())
                    .sum::<usize>()
                    + shapes.len() * 2
            }
            _ => 1,
        })
        .sum::<usize>();
    edit_cost + graph.edges.len()
}

fn workflow_clipboard_status(action: &str, node_count: usize, edge_count: usize) -> String {
    if edge_count == 0 {
        format!("已{action} {node_count} 个节点")
    } else {
        format!("已{action} {node_count} 个节点和 {edge_count} 条连线")
    }
}

fn output_label(output: &str) -> &'static str {
    match output {
        "image" => "图像",
        "movement" => "移动设置",
        "boolean" => "逻辑",
        "true" => "是",
        "false" => "否",
        "found" => "找到",
        "not_found" => "未找到",
        "body" => "循环",
        "done" => "完成",
        _ => "下一步",
    }
}

fn input_label(input: &str) -> &'static str {
    match input {
        "image" => "图像",
        "scene" => "画面",
        "movement" => "移动设置",
        "boolean" => "逻辑",
        "condition" => "条件",
        _ => "流程",
    }
}

fn canvas_position(event: &impl HasPosition) -> (f32, f32) {
    let position = event.position();
    (
        f32::from(position.x) - EMBEDDED_SIDEBAR_WIDTH,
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

fn paint_grid(bounds: Bounds<Pixels>, pan_x: f32, pan_y: f32, zoom: f32, window: &mut Window) {
    canvas_core::paint_grid(bounds, pan_x, pan_y, zoom, window);
}

#[derive(Clone, Copy)]
struct PaintEdge {
    start: (f32, f32),
    control_a: (f32, f32),
    control_b: (f32, f32),
    end: (f32, f32),
    start_color: u32,
    end_color: u32,
    selected: bool,
    hovered: bool,
}

fn prepare_canvas_edges(
    edges: &[Edge],
    nodes_by_id: &HashMap<u64, &Node>,
    selected_edge: Option<&EdgeSelection>,
    hovered_edge: Option<&EdgeSelection>,
    pan_x: f32,
    pan_y: f32,
    zoom: f32,
    canvas_width: f32,
    canvas_height: f32,
) -> Vec<PaintEdge> {
    edges
        .iter()
        .filter_map(|edge| {
            let from = nodes_by_id.get(&edge.from).copied()?;
            let to = nodes_by_id.get(&edge.to).copied()?;
            let port_index = from
                .kind
                .output_ports()
                .iter()
                .position(|port| *port == edge.output)?;
            let from_position = output_port_positions(from)[port_index];
            let start = (
                pan_x + (from.x + from_position.0) * zoom,
                pan_y + (from.y + from_position.1) * zoom,
            );
            let input_index = to
                .kind
                .input_ports()
                .iter()
                .position(|port| *port == edge.input)?;
            let to_position = input_port_positions(to)[input_index];
            let end = (
                pan_x + (to.x + to_position.0) * zoom,
                pan_y + (to.y + to_position.1) * zoom,
            );
            let (control_a, control_b) = canvas_core::wire_controls(start, end);
            let min_x = start.0.min(end.0).min(control_a.0).min(control_b.0);
            let max_x = start.0.max(end.0).max(control_a.0).max(control_b.0);
            let min_y = start.1.min(end.1);
            let max_y = start.1.max(end.1);
            if max_x < -2.0
                || min_x > canvas_width + 2.0
                || max_y < -2.0
                || min_y > canvas_height + 2.0
            {
                return None;
            }
            let selected = selected_edge.is_some_and(|(from_id, output, to_id, input)| {
                *from_id == edge.from
                    && output == &edge.output
                    && *to_id == edge.to
                    && input == &edge.input
            });
            let hovered = !selected
                && hovered_edge.is_some_and(|(from_id, output, to_id, input)| {
                    *from_id == edge.from
                        && output == &edge.output
                        && *to_id == edge.to
                        && input == &edge.input
                });
            Some(PaintEdge {
                start,
                control_a,
                control_b,
                end,
                start_color: output_port_color(&edge.output),
                end_color: input_port_color(&to.kind, &edge.input),
                selected,
                hovered,
            })
        })
        .collect()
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

fn paint_edges(bounds: Bounds<Pixels>, edges: &[PaintEdge], window: &mut Window) {
    let shared = edges
        .iter()
        .map(|edge| canvas_core::PaintEdge {
            start: edge.start,
            control_a: edge.control_a,
            control_b: edge.control_b,
            end: edge.end,
            start_color: edge.start_color,
            end_color: edge.end_color,
            selected: edge.selected,
            hovered: edge.hovered,
        })
        .collect::<Vec<_>>();
    canvas_core::paint_edges(bounds, &shared, window);
}

#[allow(dead_code)]
fn paint_edges_legacy(bounds: Bounds<Pixels>, edges: &[PaintEdge], window: &mut Window) {
    // 阴影层：让连线在深色画布上有轻微浮起感。
    for edge in edges {
        let stroke = if edge.selected { 6.0 } else { 4.5 };
        paint_cubic_wire(
            bounds,
            edge.start,
            edge.control_a,
            edge.control_b,
            edge.end,
            rgb(0x05070B).opacity(0.45),
            stroke,
            window,
        );
    }
    for edge in edges {
        if edge.selected {
            paint_cubic_wire(
                bounds,
                edge.start,
                edge.control_a,
                edge.control_b,
                edge.end,
                rgb(COLOR_ACCENT).opacity(0.22),
                11.0,
                window,
            );
        } else if edge.hovered {
            paint_cubic_gradient(
                bounds,
                edge.start,
                edge.control_a,
                edge.control_b,
                edge.end,
                rgb(edge.start_color).opacity(0.5),
                rgb(edge.end_color).opacity(0.5),
                9.0,
                window,
            );
        }
        paint_cubic_gradient(
            bounds,
            edge.start,
            edge.control_a,
            edge.control_b,
            edge.end,
            rgb(edge.start_color),
            rgb(edge.end_color),
            if edge.selected {
                4.0
            } else if edge.hovered {
                3.0
            } else {
                2.0
            },
            window,
        );
        paint_edge_direction(bounds, edge, window);
    }
}

fn cubic_point(
    start: (f32, f32),
    control_a: (f32, f32),
    control_b: (f32, f32),
    end: (f32, f32),
    t: f32,
) -> (f32, f32) {
    let inverse = 1.0 - t;
    (
        inverse.powi(3) * start.0
            + 3.0 * inverse.powi(2) * t * control_a.0
            + 3.0 * inverse * t.powi(2) * control_b.0
            + t.powi(3) * end.0,
        inverse.powi(3) * start.1
            + 3.0 * inverse.powi(2) * t * control_a.1
            + 3.0 * inverse * t.powi(2) * control_b.1
            + t.powi(3) * end.1,
    )
}

fn interpolate_rgba(from: gpui::Rgba, to: gpui::Rgba, t: f32) -> gpui::Rgba {
    let t = t.clamp(0.0, 1.0);
    gpui::Rgba {
        r: from.r + (to.r - from.r) * t,
        g: from.g + (to.g - from.g) * t,
        b: from.b + (to.b - from.b) * t,
        a: from.a + (to.a - from.a) * t,
    }
}

fn paint_cubic_gradient(
    bounds: Bounds<Pixels>,
    start: (f32, f32),
    control_a: (f32, f32),
    control_b: (f32, f32),
    end: (f32, f32),
    start_color: gpui::Rgba,
    end_color: gpui::Rgba,
    stroke_width: f32,
    window: &mut Window,
) {
    if start_color == end_color {
        paint_cubic_wire(
            bounds,
            start,
            control_a,
            control_b,
            end,
            start_color,
            stroke_width,
            window,
        );
        return;
    }

    let origin_x = f32::from(bounds.origin.x);
    let origin_y = f32::from(bounds.origin.y);
    let estimated_length = (control_a.0 - start.0).hypot(control_a.1 - start.1)
        + (control_b.0 - control_a.0).hypot(control_b.1 - control_a.1)
        + (end.0 - control_b.0).hypot(end.1 - control_b.1);
    let segments = ((estimated_length / 28.0).ceil() as u32).clamp(12, 36);
    let mut previous = start;
    for segment in 1..=segments {
        let t = segment as f32 / segments as f32;
        let current = cubic_point(start, control_a, control_b, end, t);
        let color_t = if segment == 1 {
            0.0
        } else if segment == segments {
            1.0
        } else {
            (segment as f32 - 0.5) / segments as f32
        };
        let color = interpolate_rgba(start_color, end_color, color_t);
        let mut path = PathBuilder::stroke(px(stroke_width));
        path.move_to(point(px(origin_x + previous.0), px(origin_y + previous.1)));
        path.line_to(point(px(origin_x + current.0), px(origin_y + current.1)));
        if let Ok(path) = path.build() {
            window.paint_path(path, color);
        }
        previous = current;
    }
}

fn paint_edge_direction(bounds: Bounds<Pixels>, edge: &PaintEdge, window: &mut Window) {
    let (start, control_a, control_b, end) = (edge.start, edge.control_a, edge.control_b, edge.end);
    let t = 0.5_f32;
    let inverse = 1.0_f32 - t;
    let midpoint = (
        inverse.powi(3) * start.0
            + 3.0 * inverse.powi(2) * t * control_a.0
            + 3.0 * inverse * t.powi(2) * control_b.0
            + t.powi(3) * end.0,
        inverse.powi(3) * start.1
            + 3.0 * inverse.powi(2) * t * control_a.1
            + 3.0 * inverse * t.powi(2) * control_b.1
            + t.powi(3) * end.1,
    );
    let tangent = (
        3.0 * inverse.powi(2) * (control_a.0 - start.0)
            + 6.0 * inverse * t * (control_b.0 - control_a.0)
            + 3.0 * t.powi(2) * (end.0 - control_b.0),
        3.0 * inverse.powi(2) * (control_a.1 - start.1)
            + 6.0 * inverse * t * (control_b.1 - control_a.1)
            + 3.0 * t.powi(2) * (end.1 - control_b.1),
    );
    let length = tangent.0.hypot(tangent.1);
    if length <= f32::EPSILON {
        return;
    }
    let unit = (tangent.0 / length, tangent.1 / length);
    let normal = (-unit.1, unit.0);
    let size = if edge.selected {
        7.5
    } else if edge.hovered {
        6.5
    } else {
        5.5
    };
    let tip = (midpoint.0 + unit.0 * size, midpoint.1 + unit.1 * size);
    let base = (
        midpoint.0 - unit.0 * size * 0.65,
        midpoint.1 - unit.1 * size * 0.65,
    );
    let origin_x = f32::from(bounds.origin.x);
    let origin_y = f32::from(bounds.origin.y);
    let polygon = vec![
        point(px(origin_x + tip.0), px(origin_y + tip.1)),
        point(
            px(origin_x + base.0 + normal.0 * size * 0.55),
            px(origin_y + base.1 + normal.1 * size * 0.55),
        ),
        point(
            px(origin_x + base.0 - normal.0 * size * 0.55),
            px(origin_y + base.1 - normal.1 * size * 0.55),
        ),
    ];
    let mut path = PathBuilder::fill();
    path.add_polygon(&polygon, true);
    if let Ok(path) = path.build() {
        window.paint_path(
            path,
            interpolate_rgba(rgb(edge.start_color), rgb(edge.end_color), t),
        );
    }
}

fn paint_connection_preview(
    bounds: Bounds<Pixels>,
    start: Option<(f32, f32)>,
    cursor: (f32, f32),
    colors: (gpui::Rgba, gpui::Rgba),
    window: &mut Window,
) {
    canvas_core::paint_connection_preview(bounds, start, cursor, colors.0, colors.1, window);
}

#[allow(dead_code)]
fn paint_connection_preview_legacy(
    bounds: Bounds<Pixels>,
    start: Option<(f32, f32)>,
    cursor: (f32, f32),
    colors: (gpui::Rgba, gpui::Rgba),
    window: &mut Window,
) {
    let Some(start) = start else {
        return;
    };
    let direction = if cursor.0 >= start.0 { 1.0 } else { -1.0 };
    let curve = ((cursor.0 - start.0).abs() * 0.45).max(36.0);
    let control_a = (start.0 + curve * direction, start.1);
    let control_b = (cursor.0 - curve * direction, cursor.1);
    let (start_color, end_color) = colors;
    paint_cubic_gradient(
        bounds,
        start,
        control_a,
        control_b,
        cursor,
        start_color.opacity(0.22),
        end_color.opacity(0.22),
        8.0,
        window,
    );
    paint_cubic_gradient(
        bounds,
        start,
        control_a,
        control_b,
        cursor,
        start_color,
        end_color,
        2.0,
        window,
    );
}

fn paint_cubic_wire(
    bounds: Bounds<Pixels>,
    start: (f32, f32),
    control_a: (f32, f32),
    control_b: (f32, f32),
    end: (f32, f32),
    color: gpui::Rgba,
    stroke_width: f32,
    window: &mut Window,
) {
    let origin_x = f32::from(bounds.origin.x);
    let origin_y = f32::from(bounds.origin.y);
    let mut path = PathBuilder::stroke(px(stroke_width));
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

fn paint_line_gradient(
    bounds: Bounds<Pixels>,
    start: (f32, f32),
    end: (f32, f32),
    start_color: gpui::Rgba,
    end_color: gpui::Rgba,
    segments: u32,
    window: &mut Window,
) {
    let origin_x = f32::from(bounds.origin.x);
    let origin_y = f32::from(bounds.origin.y);
    let segments = segments.max(1);
    for segment in 1..=segments {
        let from_t = (segment - 1) as f32 / segments as f32;
        let to_t = segment as f32 / segments as f32;
        let color_t = if segment == 1 {
            0.0
        } else if segment == segments {
            1.0
        } else {
            (segment as f32 - 0.5) / segments as f32
        };
        let color = interpolate_rgba(start_color, end_color, color_t);
        let from = (
            start.0 + (end.0 - start.0) * from_t,
            start.1 + (end.1 - start.1) * from_t,
        );
        let to = (
            start.0 + (end.0 - start.0) * to_t,
            start.1 + (end.1 - start.1) * to_t,
        );
        let mut path = PathBuilder::stroke(px(1.0));
        path.move_to(point(px(origin_x + from.0), px(origin_y + from.1)));
        path.line_to(point(px(origin_x + to.0), px(origin_y + to.1)));
        if let Ok(path) = path.build() {
            window.paint_path(path, color);
        }
    }
}

fn node_screen_rect(node: &Node, pan_x: f32, pan_y: f32, zoom: f32) -> (f32, f32, f32, f32) {
    CanvasViewport { pan_x, pan_y, zoom }.node_rect(
        node.x,
        node.y,
        node_width(node),
        node_render_height(node),
    )
}

#[allow(dead_code)]
fn node_screen_rect_legacy(node: &Node, pan_x: f32, pan_y: f32, zoom: f32) -> (f32, f32, f32, f32) {
    (
        pan_x + node.x * zoom,
        pan_y + node.y * zoom,
        node_width(node) * zoom,
        node_render_height(node) * zoom,
    )
}

fn canvas_render_margin(zoom: f32) -> f32 {
    (RENDER_MARGIN_MIN + 240.0 * zoom).clamp(RENDER_MARGIN_MIN, RENDER_MARGIN_MAX)
}

fn crop_handle_positions(
    image: (f32, f32, f32, f32),
    crop: (u16, u16, u16, u16),
) -> [(ImageEditorHandle, (f32, f32)); 9] {
    let (image_x, image_y, image_w, image_h) = image;
    let to_x = |value: u16| image_x + f32::from(value) / 1000.0 * image_w;
    let to_y = |value: u16| image_y + f32::from(value) / 1000.0 * image_h;
    let left = to_x(crop.0);
    let right = to_x(crop.2);
    let top = to_y(crop.1);
    let bottom = to_y(crop.3);
    let center_x = (left + right) / 2.0;
    let center_y = (top + bottom) / 2.0;
    [
        (ImageEditorHandle::Move, (center_x, center_y)),
        (ImageEditorHandle::TopLeft, (left, top)),
        (ImageEditorHandle::TopRight, (right, top)),
        (ImageEditorHandle::BottomLeft, (left, bottom)),
        (ImageEditorHandle::BottomRight, (right, bottom)),
        (ImageEditorHandle::Left, (left, center_y)),
        (ImageEditorHandle::Right, (right, center_y)),
        (ImageEditorHandle::Top, (center_x, top)),
        (ImageEditorHandle::Bottom, (center_x, bottom)),
    ]
}

fn adjust_crop(
    start: (u16, u16, u16, u16),
    handle: ImageEditorHandle,
    from: (u16, u16),
    to: (u16, u16),
) -> (u16, u16, u16, u16) {
    let dx = i32::from(to.0) - i32::from(from.0);
    let dy = i32::from(to.1) - i32::from(from.1);
    let mut left = i32::from(start.0);
    let mut top = i32::from(start.1);
    let mut right = i32::from(start.2);
    let mut bottom = i32::from(start.3);
    let clamp = |value: i32, min: i32, max: i32| value.clamp(min, max);
    match handle {
        ImageEditorHandle::Move => {
            let width = right - left;
            let height = bottom - top;
            left = clamp(left + dx, 0, 1000 - width);
            top = clamp(top + dy, 0, 1000 - height);
            right = left + width;
            bottom = top + height;
        }
        ImageEditorHandle::Left => left = clamp(left + dx, 0, right - 1),
        ImageEditorHandle::Right => right = clamp(right + dx, left + 1, 1000),
        ImageEditorHandle::Top => top = clamp(top + dy, 0, bottom - 1),
        ImageEditorHandle::Bottom => bottom = clamp(bottom + dy, top + 1, 1000),
        ImageEditorHandle::TopLeft => {
            left = clamp(left + dx, 0, right - 1);
            top = clamp(top + dy, 0, bottom - 1);
        }
        ImageEditorHandle::TopRight => {
            right = clamp(right + dx, left + 1, 1000);
            top = clamp(top + dy, 0, bottom - 1);
        }
        ImageEditorHandle::BottomLeft => {
            left = clamp(left + dx, 0, right - 1);
            bottom = clamp(bottom + dy, top + 1, 1000);
        }
        ImageEditorHandle::BottomRight => {
            right = clamp(right + dx, left + 1, 1000);
            bottom = clamp(bottom + dy, top + 1, 1000);
        }
    }
    (left as u16, top as u16, right as u16, bottom as u16)
}

fn shape_polygon(
    shape: &ImageShape,
    origin: (f32, f32),
    size: (f32, f32),
) -> Vec<gpui::Point<Pixels>> {
    let to_x = |value: u16| origin.0 + f32::from(value) / 1000.0 * size.0;
    let to_y = |value: u16| origin.1 + f32::from(value) / 1000.0 * size.1;
    let left = to_x(shape.left);
    let right = to_x(shape.right);
    let top = to_y(shape.top);
    let bottom = to_y(shape.bottom);
    match shape.kind {
        ImageShapeKind::Rectangle => vec![
            point(px(left), px(top)),
            point(px(right), px(top)),
            point(px(right), px(bottom)),
            point(px(left), px(bottom)),
        ],
        ImageShapeKind::Ellipse => {
            let center_x = (left + right) / 2.0;
            let center_y = (top + bottom) / 2.0;
            let radius_x = (right - left).abs() / 2.0;
            let radius_y = (bottom - top).abs() / 2.0;
            (0..48)
                .map(|step| {
                    let angle = std::f32::consts::TAU * step as f32 / 48.0;
                    point(
                        px(center_x + radius_x * angle.cos()),
                        px(center_y + radius_y * angle.sin()),
                    )
                })
                .collect()
        }
        ImageShapeKind::Line | ImageShapeKind::Arrow => {
            vec![point(px(left), px(top)), point(px(right), px(bottom))]
        }
    }
}

fn paint_editor_shape(
    window: &mut Window,
    shape: &ImageShape,
    origin: (f32, f32),
    size: (f32, f32),
    pixel_scale: f32,
) {
    let color = if shape.erase {
        rgb(0xE37676).opacity(0.65)
    } else {
        rgb(shape.color & 0xFF_FFFF)
    };
    let stroke_width = (f32::from(shape.thickness) * pixel_scale).max(1.0);
    let polygon = shape_polygon(shape, origin, size);
    match shape.kind {
        ImageShapeKind::Rectangle | ImageShapeKind::Ellipse => {
            if shape.filled {
                let mut path = PathBuilder::fill();
                path.add_polygon(&polygon, true);
                if let Ok(path) = path.build() {
                    window.paint_path(path, color);
                }
            } else {
                let mut path = PathBuilder::stroke(px(stroke_width));
                if let Some(first) = polygon.first() {
                    path.move_to(*first);
                    for point in polygon.iter().skip(1) {
                        path.line_to(*point);
                    }
                    path.close();
                }
                if let Ok(path) = path.build() {
                    window.paint_path(path, color);
                }
            }
        }
        ImageShapeKind::Line => {
            if polygon.len() >= 2 {
                let mut path = PathBuilder::stroke(px(stroke_width));
                path.move_to(polygon[0]);
                path.line_to(polygon[1]);
                if let Ok(path) = path.build() {
                    window.paint_path(path, color);
                }
            }
        }
        ImageShapeKind::Arrow => {
            if polygon.len() >= 2 {
                let (start, end) = (polygon[0], polygon[1]);
                let dx = f32::from(end.x) - f32::from(start.x);
                let dy = f32::from(end.y) - f32::from(start.y);
                let length = dx.hypot(dy);
                let mut path = PathBuilder::stroke(px(stroke_width));
                path.move_to(start);
                path.line_to(end);
                if let Ok(path) = path.build() {
                    window.paint_path(path, color);
                }
                if length > 1.0 {
                    let unit_x = dx / length;
                    let unit_y = dy / length;
                    let head = (stroke_width * 4.0).max(9.0);
                    let normal_x = -unit_y;
                    let normal_y = unit_x;
                    let base = (
                        f32::from(end.x) - unit_x * head,
                        f32::from(end.y) - unit_y * head,
                    );
                    let head_polygon = vec![
                        end,
                        point(
                            px(base.0 + normal_x * head * 0.5),
                            px(base.1 + normal_y * head * 0.5),
                        ),
                        point(
                            px(base.0 - normal_x * head * 0.5),
                            px(base.1 - normal_y * head * 0.5),
                        ),
                    ];
                    let mut head_path = PathBuilder::fill();
                    head_path.add_polygon(&head_polygon, true);
                    if let Ok(path) = head_path.build() {
                        window.paint_path(path, color);
                    }
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_image_editor_overlay(
    window: &mut Window,
    origin: (f32, f32),
    size: (f32, f32),
    strokes: &[ImageStroke],
    shapes: &[ImageShape],
    pending_shape: Option<&ImageShape>,
    crop: (u16, u16, u16, u16),
    paint_color: u32,
    brush_size: u8,
    cursor: Option<(u16, u16)>,
    show_source: bool,
    pixel_scale: f32,
    tool: ImageEditorTool,
) {
    if size.0 <= 1.0 || size.1 <= 1.0 {
        return;
    }
    let to_point = |value: (u16, u16)| {
        point(
            px(origin.0 + f32::from(value.0) / 1000.0 * size.0),
            px(origin.1 + f32::from(value.1) / 1000.0 * size.1),
        )
    };
    if !show_source {
        let stroke_width = (f32::from(brush_size) * pixel_scale).max(1.0);
        for stroke in strokes {
            if stroke.points.is_empty() {
                continue;
            }
            let color = if stroke.erase {
                rgb(0xE37676).opacity(0.65)
            } else {
                rgb(paint_color & 0xFF_FFFF)
            };
            let mut path = PathBuilder::stroke(px(stroke_width));
            path.move_to(to_point(stroke.points[0]));
            for point in stroke.points.iter().skip(1) {
                path.line_to(to_point(*point));
            }
            if stroke.points.len() == 1 {
                let first = to_point(stroke.points[0]);
                path.line_to(point(px(f32::from(first.x) + stroke_width), first.y));
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, color);
            }
        }
        for shape in shapes {
            paint_editor_shape(window, shape, origin, size, pixel_scale);
        }
        if let Some(shape) = pending_shape {
            paint_editor_shape(window, shape, origin, size, pixel_scale);
        }
    }
    // 裁剪框：暗化外部 + 边框 + 8 个手柄。
    let to_x = |value: u16| origin.0 + f32::from(value) / 1000.0 * size.0;
    let to_y = |value: u16| origin.1 + f32::from(value) / 1000.0 * size.1;
    let left = to_x(crop.0);
    let right = to_x(crop.2);
    let top = to_y(crop.1);
    let bottom = to_y(crop.3);
    let dim = rgb(0x05070B).opacity(0.48);
    let quads = [
        (
            origin.0,
            origin.1,
            (left - origin.0).max(0.0),
            size.1.max(0.0),
        ),
        (
            right,
            origin.1,
            (origin.0 + size.0 - right).max(0.0),
            size.1.max(0.0),
        ),
        (
            left,
            origin.1,
            (right - left).max(0.0),
            (top - origin.1).max(0.0),
        ),
        (
            left,
            bottom,
            (right - left).max(0.0),
            (origin.1 + size.1 - bottom).max(0.0),
        ),
    ];
    for (x, y, width, height) in quads {
        if width > 0.0 && height > 0.0 {
            window.paint_quad(fill(
                gpui::bounds(point(px(x), px(y)), gpui::size(px(width), px(height))),
                dim,
            ));
        }
    }
    let mut border = PathBuilder::stroke(px(1.5));
    border.move_to(point(px(left), px(top)));
    border.line_to(point(px(right), px(top)));
    border.line_to(point(px(right), px(bottom)));
    border.line_to(point(px(left), px(bottom)));
    border.close();
    if let Ok(path) = border.build() {
        window.paint_path(path, rgb(COLOR_ACCENT));
    }
    let handles = crop_handle_positions((origin.0, origin.1, size.0, size.1), crop);
    for (_, (handle_x, handle_y)) in handles.iter().skip(1) {
        let handle_size = 8.0;
        window.paint_quad(fill(
            gpui::bounds(
                point(
                    px(handle_x - handle_size / 2.0),
                    px(handle_y - handle_size / 2.0),
                ),
                gpui::size(px(handle_size), px(handle_size)),
            ),
            rgb(COLOR_TEXT),
        ));
    }
    // 画笔光标圆圈。
    if matches!(tool, ImageEditorTool::Brush | ImageEditorTool::Eraser)
        && let Some(cursor) = cursor
    {
        let radius = (f32::from(brush_size) * pixel_scale / 2.0).max(1.5);
        let center = to_point(cursor);
        let center_x = f32::from(center.x);
        let center_y = f32::from(center.y);
        let mut circle = PathBuilder::stroke(px(1.0));
        for step in 0..=32 {
            let angle = std::f32::consts::TAU * step as f32 / 32.0;
            let x = center_x + radius * angle.cos();
            let y = center_y + radius * angle.sin();
            if step == 0 {
                circle.move_to(point(px(x), px(y)));
            } else {
                circle.line_to(point(px(x), px(y)));
            }
        }
        if let Ok(path) = circle.build() {
            window.paint_path(path, rgb(COLOR_TEXT).opacity(0.9));
        }
    }
}

fn ensure_extension(mut path: PathBuf) -> PathBuf {
    if path.extension().is_none() {
        path.set_extension("kmflow");
    }
    path
}

fn workflow_save_dialog(window: &Window) -> rfd::AsyncFileDialog {
    rfd::AsyncFileDialog::new()
        .set_parent(window)
        .add_filter("KMAuto 工作流", &["kmflow"])
        .set_file_name("workflow.kmflow")
        .set_title("保存工作流")
}

async fn save_graph_snapshot(
    graph: Graph,
    current_path: Option<PathBuf>,
    dialog: rfd::AsyncFileDialog,
) -> Result<Option<PathBuf>, String> {
    let path = if let Some(path) = current_path {
        path
    } else {
        let Some(file) = dialog.save_file().await else {
            return Ok(None);
        };
        file.path().to_path_buf()
    };
    let path = ensure_extension(path);
    write_graph_snapshot(&graph, &path)?;
    Ok(Some(path))
}

fn write_graph_snapshot(graph: &Graph, path: &Path) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(graph).map_err(|error| error.to_string())?;
    fs::write(path, bytes).map_err(|error| error.to_string())
}

fn file_name(path: &PathBuf) -> String {
    path.file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("工作流")
        .to_owned()
}

fn preview_image_layer(
    path: Option<PathBuf>,
    node_id: u64,
    empty_label: &'static str,
) -> AnyElement {
    if let Some(path) = path {
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        path.hash(&mut hasher);
        img(path)
            .id(format!(
                "processed-image-preview-{node_id}-{:016x}",
                hasher.finish()
            ))
            .w_full()
            .h_full()
            .with_fallback(|| {
                div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(10.0))
                    .text_color(rgb(COLOR_MUTED))
                    .child("无法预览图片")
                    .into_any_element()
            })
            .into_any_element()
    } else {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(10.0))
            .text_color(rgb(COLOR_MUTED))
            .child(empty_label)
            .into_any_element()
    }
}

fn screen_preview_layer(
    image: Option<Arc<RenderImage>>,
    node_id: u64,
    empty_label: &'static str,
) -> AnyElement {
    if let Some(image) = image {
        let frame_id = image.id.0;
        img(image)
            .id(format!("live-screen-preview-{node_id}-{frame_id}"))
            .w_full()
            .h_full()
            .into_any_element()
    } else {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(10.0))
            .text_color(rgb(COLOR_MUTED))
            .child(empty_label)
            .into_any_element()
    }
}

fn image_preview_box_with_height(
    path: Option<PathBuf>,
    node_id: u64,
    zoom: f32,
    empty_label: &'static str,
    height: f32,
) -> AnyElement {
    div()
        .mx(px(12.0 * zoom))
        .h(px(height * zoom))
        .flex()
        .items_center()
        .justify_center()
        .overflow_hidden()
        .rounded(px(6.0))
        .border_1()
        .border_color(rgb(COLOR_BORDER))
        .bg(rgb(COLOR_BG))
        .child(preview_image_layer(path, node_id, empty_label))
        .into_any_element()
}

fn screen_preview_box_with_height(
    image: Option<Arc<RenderImage>>,
    node_id: u64,
    zoom: f32,
    empty_label: &'static str,
    height: f32,
) -> AnyElement {
    div()
        .mx(px(12.0 * zoom))
        .h(px(height * zoom))
        .flex()
        .items_center()
        .justify_center()
        .overflow_hidden()
        .rounded(px(6.0))
        .border_1()
        .border_color(rgb(COLOR_BORDER))
        .bg(rgb(COLOR_BG))
        .child(screen_preview_layer(image, node_id, empty_label))
        .into_any_element()
}

pub(crate) fn first_supported_image(paths: &[PathBuf]) -> Option<&PathBuf> {
    paths.iter().find(|path| {
        path.extension()
            .and_then(|extension| extension.to_str())
            .is_some_and(|extension| {
                matches!(
                    extension.to_lowercase().as_str(),
                    "png" | "jpg" | "jpeg" | "bmp" | "webp" | "gif"
                )
            })
    })
}

pub(crate) fn clipboard_image_path(item: ClipboardItem) -> Result<Option<PathBuf>, String> {
    for entry in item.into_entries() {
        match entry {
            ClipboardEntry::Image(image) => {
                let directory = std::env::temp_dir().join("kmauto-clipboard-images");
                fs::create_dir_all(&directory)
                    .map_err(|error| format!("无法保存剪贴板图像：{error}"))?;
                let path = directory.join(format!(
                    "clipboard-{}.{}",
                    image.id,
                    image.format.extension()
                ));
                if !path.exists() {
                    fs::write(&path, image.bytes())
                        .map_err(|error| format!("无法保存剪贴板图像：{error}"))?;
                }
                return Ok(Some(path));
            }
            ClipboardEntry::ExternalPaths(paths) => {
                if let Some(path) = first_supported_image(paths.paths()) {
                    return Ok(Some(path.clone()));
                }
            }
            ClipboardEntry::String(_) => {}
        }
    }
    Ok(None)
}

fn parse_hex_color(text: &str) -> Option<u32> {
    let trimmed = text.trim().trim_start_matches('#');
    if trimmed.len() != 6 {
        return None;
    }
    u32::from_str_radix(trimmed, 16)
        .ok()
        .filter(|color| *color <= 0xFF_FFFF)
}
