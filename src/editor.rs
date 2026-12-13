use crate::ai::{self, AiAction, AiSettings, ChatMessage};
use crate::canvas_core::{self, CanvasViewport, PaintEdge as CorePaintEdge};
use crate::hack::ProcessIcon;
use crate::model::{
    Edge, Graph, NODE_DIVIDER_HEIGHT, NODE_HEADER_HEIGHT, NODE_PORT_ROW_HEIGHT, NODE_WIDTH, Node,
    NodeKind, TargetFinderMode, ValueType, node_height, node_width,
};
use crate::overlay::{OverlayShape, SharedOverlay};
use crate::runtime::{RuntimeHandle, stop as stop_runtime};
use crate::shell::SIDEBAR_WIDTH;
use crate::voice;
mod workspace;
pub(crate) use workspace::{WorkspaceEvent, WorkspaceFile};
mod automation;
mod base_finder;
mod clipboard;
mod pointer_list;
mod self_finder;
use automation::import_kmflow;
use gpui::{
    AnyElement, AppContext, Bounds, Context, Entity, FocusHandle, Focusable, InteractiveElement,
    IntoElement, KeyDownEvent, KeyUpEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    ParentElement, PathBuilder, Pixels, Render, RenderImage, Role, ScrollHandle, ScrollWheelEvent,
    StatefulInteractiveElement, Styled, Subscription, Window, canvas, checkerboard, div, hsla, img,
    linear_color_stop, linear_gradient, point, prelude::FluentBuilder, px, rgb, rgba,
};
use gpuikit::a11y::{A11y, Announce};
use gpuikit::elements::button::button;
use gpuikit::elements::input::input;
use gpuikit::input::bindings::{Down, Enter, Escape, SelectAll, Up};
use gpuikit::input::{InputState, InputStateEvent, SubmitOn};
use image::Frame;
use smallvec::SmallVec;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicUsize, Ordering},
    mpsc::{self, Receiver, TryRecvError},
};
use std::thread::JoinHandle;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_ADD, VK_DIVIDE, VK_MULTIPLY, VK_SUBTRACT,
};

pub(crate) const HEADER_HEIGHT: f32 = 52.0;
const AI_PANEL_WIDTH: f32 = 344.0;

// 颜色选择器（参考 HDR Color）布局常量：坐标都相对于选择器面板左上角。
const PICKER_WIDTH: f32 = 300.0;
const PICKER_PAD: f32 = 12.0;
const PICKER_WHEEL_TOP: f32 = 46.0;
const PICKER_WHEEL_SIZE: f32 = 200.0;
const PICKER_WHEEL_CENTER_X: f32 = PICKER_PAD + PICKER_WHEEL_SIZE / 2.0;
const PICKER_WHEEL_CENTER_Y: f32 = PICKER_WHEEL_TOP + PICKER_WHEEL_SIZE / 2.0;
const PICKER_WHEEL_OUTER: f32 = 96.0;
const PICKER_WHEEL_INNER: f32 = 76.0;
const PICKER_SQUARE_SIZE: f32 = 84.0;
const PICKER_SQUARE_INSET: f32 = (PICKER_WHEEL_SIZE - PICKER_SQUARE_SIZE) / 2.0;
const PICKER_SQUARE_LEFT: f32 = PICKER_PAD + PICKER_SQUARE_INSET;
const PICKER_SQUARE_TOP: f32 = PICKER_WHEEL_TOP + PICKER_SQUARE_INSET;
const PICKER_BAR_LEFT: f32 = PICKER_PAD + 26.0;
const PICKER_BAR_WIDTH: f32 = PICKER_WIDTH - PICKER_PAD * 2.0 - 26.0 - 44.0;
const PICKER_HEIGHT: f32 = 548.0;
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
const COLOR_RUNNING: u32 = 0x59C98E;
const COLOR_ERROR: u32 = 0xFF5C6C;

type PaintEdge = CorePaintEdge;

#[derive(Clone)]
enum DragMode {
    Pan {
        last_x: f32,
        last_y: f32,
    },
    ResizeCard {
        id: u64,
        start: (f32, f32),
        size: (f32, f32),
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
    ColorPicker {
        area: PickerArea,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NodeField {
    AutomationProperty,
    AutomationPath,
    AutomationSlider(automation::SliderField),
    ProcessName,
    ModuleName,
    BaseAddress,
    BaseDepth,
    BaseOffset,
    ReadAddress,
    ReadOffsets,
    ReadCount,
    MatrixAddress,
    MatrixOffsets,
    TargetAddress,
    TargetOffsets,
    TargetCenterRange,
    SelfAddress,
    SelfOffsets,
    ConstantCount,
    ConstantValue,
    WriteAddress,
    WriteOffsets,
    WriteValue,
    WorldBoxWidth,
    WorldBoxHeight,
    BoxX,
    BoxY,
    BoxWidth,
    BoxHeight,
    CrosshairSize,
    LineX1,
    LineY1,
    LineX2,
    LineY2,
    LineThickness,
    CurvePoints,
    CircleRadius,
    TextContent,
    TextSize,
    ImagePath,
    ImageAlpha,
    GroupTitle,
    Comment,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ColorTarget {
    Box,
    Crosshair,
    FillRect,
    Line,
    Curve,
    Circle,
    Text,
    Group,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ValueTypeTarget {
    Read,
    Write,
    Constant,
}

impl ValueTypeTarget {
    fn label(self) -> &'static str {
        match self {
            Self::Read => "读取",
            Self::Write => "写入",
            Self::Constant => "常量",
        }
    }

    fn id_prefix(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
            Self::Constant => "constant",
        }
    }
}

/// 颜色选择器里可以拖动的区域。
#[derive(Clone, Copy, PartialEq, Eq)]
enum PickerArea {
    Wheel,
    Square,
    Hue,
    Saturation,
    Value,
    Alpha,
}

#[derive(Clone, Copy)]
struct ColorPickerState {
    node_id: u64,
    target: ColorTarget,
    left: f32,
    top: f32,
    hue: f32,
    saturation: f32,
    value: f32,
    alpha: f32,
}

struct ProcessPickerEntry {
    pid: u32,
    name: String,
    search_name: String,
    search_pid: String,
    icon: Option<Arc<RenderImage>>,
}

struct MatrixLookupJob {
    receiver: Receiver<Result<MatrixJobResult, String>>,
    stage: MatrixJobStage,
    cancel: Arc<AtomicBool>,
}

impl MatrixLookupJob {
    fn try_take(&self) -> Option<Result<MatrixJobResult, String>> {
        match self.receiver.try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err("矩阵扫描线程异常结束".to_owned())),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MatrixJobStage {
    Prepare,
    Manual,
    Validate,
}

const MATRIX_MANUAL_SAMPLE_MS: u64 = 700;
const MATRIX_PLAYER_MOVE_THRESHOLD: f32 = 1.0;
const MATRIX_PLAYER_POSITION_EPSILON: f32 = 0.05;
const MATRIX_PLAYER_STATIONARY_MS: u64 = 2_500;

enum MatrixJobResult {
    PrepareReady,
    ManualReady(usize),
    ManualFiltered {
        count: usize,
        changed: bool,
    },
    Scanned(Vec<crate::hack::MatrixCandidate>),
    Filtered {
        candidates: Vec<crate::hack::MatrixCandidate>,
        history: Vec<Vec<crate::hack::MatrixCandidate>>,
    },
    ValidationBack(Vec<crate::hack::MatrixCandidate>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MatrixFlowAction {
    Next,
    Previous,
}

struct MatrixFlowKeys {
    divide: bool,
    multiply: bool,
}

static FINDER_KEYS_SUPPRESSED: AtomicBool = AtomicBool::new(false);

fn finder_key_state() -> [bool; 4] {
    [
        target_finder_divide_down(),
        target_finder_multiply_down(),
        target_finder_subtract_down(),
        target_finder_add_down(),
    ]
}

fn finder_keys_blocked() -> bool {
    FINDER_KEYS_SUPPRESSED.load(Ordering::Acquire)
        || finder_key_state().into_iter().all(|down| down)
}

#[derive(Default)]
struct FinderRestartKeys {
    latched: bool,
    released_since: Option<std::time::Instant>,
}

impl FinderRestartKeys {
    fn update(&mut self, keys: [bool; 4], now: std::time::Instant) -> bool {
        if keys.into_iter().all(|down| down) {
            self.released_since = None;
            if !self.latched {
                self.latched = true;
                return true;
            }
        } else if keys.into_iter().any(|down| down) {
            self.released_since = None;
        } else if self.latched {
            let since = self.released_since.get_or_insert(now);
            if now.duration_since(*since) >= std::time::Duration::from_millis(60) {
                self.latched = false;
                self.released_since = None;
            }
        }
        false
    }
}

impl MatrixFlowKeys {
    fn current() -> Self {
        Self {
            divide: target_finder_divide_down(),
            multiply: target_finder_multiply_down(),
        }
    }

    fn update(&mut self, divide: bool, multiply: bool) -> Option<MatrixFlowAction> {
        let action = if divide && self.multiply && !multiply {
            Some(MatrixFlowAction::Next)
        } else if multiply && self.divide && !divide {
            Some(MatrixFlowAction::Previous)
        } else {
            None
        };
        self.divide = divide;
        self.multiply = multiply;
        action
    }

    fn poll(&mut self) -> Option<MatrixFlowAction> {
        let divide = target_finder_divide_down();
        let multiply = target_finder_multiply_down();
        if finder_keys_blocked() {
            self.divide = divide;
            self.multiply = multiply;
            return None;
        }
        let action = self.update(divide, multiply);
        if action.is_some() {
            voice::key_feedback();
        }
        action
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FinderAction {
    Next,
    Previous,
    Minus,
    Plus,
    Divide,
    Multiply,
    LockUpper,
    LockLower,
    RemoveUpper,
    RemoveLower,
}

struct FinderActionKeys {
    down: [bool; 4],
    suppress_divide: bool,
    suppress_multiply: bool,
}

impl FinderActionKeys {
    fn current() -> Self {
        let down = finder_key_state();
        Self {
            down,
            suppress_divide: down[0],
            suppress_multiply: down[1],
        }
    }

    fn poll(&mut self) -> Option<FinderAction> {
        self.update(finder_key_state(), finder_keys_blocked())
    }

    fn update(&mut self, down: [bool; 4], blocked: bool) -> Option<FinderAction> {
        let released: [bool; 4] = std::array::from_fn(|index| self.down[index] && !down[index]);
        self.down = down;
        if blocked {
            self.suppress_divide = false;
            self.suppress_multiply = false;
            return None;
        }
        if (released[0] && released[1])
            || ((released[0] || released[1])
                && (released[2] || released[3])
                && !down[0]
                && !down[1])
        {
            self.suppress_divide = false;
            self.suppress_multiply = false;
            return None;
        }
        let [divide, multiply, _, _] = down;
        if divide && released[1] {
            self.suppress_divide = true;
            return Some(FinderAction::Next);
        }
        if multiply && released[0] {
            self.suppress_multiply = true;
            return Some(FinderAction::Previous);
        }
        if divide && released[2] {
            self.suppress_divide = true;
            return Some(FinderAction::LockUpper);
        }
        if divide && released[3] {
            self.suppress_divide = true;
            return Some(FinderAction::LockLower);
        }
        if multiply && released[2] {
            self.suppress_multiply = true;
            return Some(FinderAction::RemoveUpper);
        }
        if multiply && released[3] {
            self.suppress_multiply = true;
            return Some(FinderAction::RemoveLower);
        }
        if !divide && !multiply && released[2] {
            return Some(FinderAction::Minus);
        }
        if !divide && !multiply && released[3] {
            return Some(FinderAction::Plus);
        }
        if released[0] {
            if std::mem::take(&mut self.suppress_divide) {
                return None;
            }
            return Some(FinderAction::Divide);
        }
        if released[1] {
            if std::mem::take(&mut self.suppress_multiply) {
                return None;
            }
            return Some(FinderAction::Multiply);
        }
        None
    }
}

const MATRIX_MANUAL_HELP: &str = "先转动视角并停下，再松 + 筛选变化；保持视角不动，松 - 筛选未变化";
const MATRIX_FILTERING_STATUS: &str = "正在筛选，请勿移动视角";

fn footer_rows(guide: MatrixGuideRect, rows: [&str; 2], color: u32) -> [OverlayShape; 2] {
    let margin = (guide.height * 0.015).max(1.0);
    let gap = (guide.height * 0.03).max(2.5);
    std::array::from_fn(|index| OverlayShape::OutlinedFooterText {
        x: guide.left + guide.width / 2.0,
        bottom: 100.0 - guide.top - guide.height + margin + (1 - index) as f32 * gap,
        size: 13.0,
        text: if index == 1 {
            format!(
                "{}{}同按 / * - + 重新开始",
                rows[index],
                if rows[index].is_empty() { "" } else { " · " }
            )
        } else {
            rows[index].to_owned()
        },
        color,
    })
}

fn matrix_flow_help(mut shapes: Vec<OverlayShape>, detail: &str, pid: u32) -> Vec<OverlayShape> {
    shapes.extend(footer_rows(
        current_matrix_guide_rect(pid),
        [
            detail,
            "小键盘：按住 / 再松 * 下一步 · 按住 * 再松 / 上一步",
        ],
        0xFFFFD34D,
    ));
    shapes
}

fn matrix_busy_hint(mut shapes: Vec<OverlayShape>, pid: u32) -> Vec<OverlayShape> {
    shapes.extend(footer_rows(
        current_matrix_guide_rect(pid),
        ["处理期间请保持当前视角", ""],
        0xFFFFD34D,
    ));
    shapes
}

fn matrix_count_text(label: &str, count: usize) -> OverlayShape {
    OverlayShape::OutlinedCenteredText {
        y: 2.0,
        size: 16.0,
        text: format!("{label}：{count} 个"),
        color: 0xFFFFD34D,
    }
}

fn matrix_status_text(text: impl Into<String>) -> OverlayShape {
    OverlayShape::OutlinedCenteredText {
        y: 2.0,
        size: 16.0,
        text: text.into(),
        color: 0xFFFFD34D,
    }
}

#[derive(Clone, Copy)]
struct MatrixGuideRect {
    left: f32,
    top: f32,
    width: f32,
    height: f32,
}

fn matrix_client_guide_rect(pid: u32) -> Option<MatrixGuideRect> {
    let hwnd = crate::hack::find_winhwnd_by_pid(pid)?;
    let info = crate::hack::get_window_info(Some(hwnd))?;
    let (screen_width, screen_height) = crate::hack::get_screen_size()?;
    Some(MatrixGuideRect {
        left: info.rcClient.left as f32 / screen_width as f32 * 100.0,
        top: info.rcClient.top as f32 / screen_height as f32 * 100.0,
        width: (info.rcClient.right - info.rcClient.left).max(1) as f32 / screen_width as f32
            * 100.0,
        height: (info.rcClient.bottom - info.rcClient.top).max(1) as f32 / screen_height as f32
            * 100.0,
    })
}

fn current_matrix_guide_rect(pid: u32) -> MatrixGuideRect {
    matrix_client_guide_rect(pid).unwrap_or(MatrixGuideRect {
        left: 0.0,
        top: 0.0,
        width: 100.0,
        height: 100.0,
    })
}

fn matrix_address_text(address: Option<usize>) -> OverlayShape {
    OverlayShape::OutlinedCenteredText {
        y: 4.3,
        size: 15.0,
        text: address
            .map(|address| format!("当前地址：0x{address:X}"))
            .unwrap_or_else(|| "当前地址：暂无".to_owned()),
        color: 0xFFFFD34D,
    }
}

fn matrix_player_text(position: Option<[f32; 3]>) -> OverlayShape {
    let (text, color) = match position {
        Some([x, y, z]) => (
            format!("玩家坐标：X {x:.2}  Y {y:.2}  Z {z:.2}"),
            0xFFFFD34D,
        ),
        None => ("玩家坐标读取失败".to_owned(), 0xFFFF5C6C),
    };
    OverlayShape::OutlinedCenteredText {
        y: 6.5,
        size: 15.0,
        text,
        color,
    }
}

fn matrix_progress_shapes(
    label: &str,
    count: usize,
    address: Option<usize>,
    player_position: Option<[f32; 3]>,
) -> Vec<OverlayShape> {
    vec![
        matrix_count_text(label, count),
        matrix_address_text(address),
        matrix_player_text(player_position),
    ]
}

fn matrix_status_shapes(
    status: impl Into<String>,
    address: Option<usize>,
    player_position: Option<[f32; 3]>,
) -> Vec<OverlayShape> {
    vec![
        matrix_status_text(status),
        matrix_address_text(address),
        matrix_player_text(player_position),
    ]
}

fn matrix_quad_guide_shapes(
    label: &str,
    count: usize,
    address: Option<usize>,
    player_position: Option<[f32; 3]>,
    guide: MatrixGuideRect,
    active_region: Option<usize>,
) -> Vec<OverlayShape> {
    let mut shapes = matrix_progress_shapes(label, count, address, player_position);
    let center_x = guide.left + guide.width / 2.0;
    let center_y = guide.top + guide.height / 2.0;
    shapes.push(OverlayShape::Line {
        x1: guide.left,
        y1: center_y,
        x2: guide.left + guide.width,
        y2: center_y,
        thickness: 1.0,
        color: 0xFFFFD34D,
    });
    shapes.push(OverlayShape::Line {
        x1: center_x,
        y1: guide.top,
        x2: center_x,
        y2: guide.top + guide.height,
        thickness: 1.0,
        color: 0xFFFFD34D,
    });
    if active_region.is_none() {
        return shapes;
    }
    for (index, (name, column, row)) in [
        ("左上区域", 0.0, 0.0),
        ("右上区域", 1.0, 0.0),
        ("右下区域", 1.0, 1.0),
        ("左下区域", 0.0, 1.0),
    ]
    .into_iter()
    .enumerate()
    {
        shapes.push(OverlayShape::OutlinedText {
            x: guide.left + guide.width * (0.07 + column * 0.5),
            y: guide.top + guide.height * (0.18 + row * 0.5),
            size: 16.0,
            text: name.to_owned(),
            color: if active_region == Some(index) {
                0xFF5BD6C4
            } else {
                0xFFFFD34D
            },
        });
    }
    shapes
}

fn announce_matrix_lookup_failure(
    overlay: &SharedOverlay,
    _error: &str,
    player_position: [f32; 3],
) {
    overlay.set_shapes(vec![
        OverlayShape::OutlinedCenteredText {
            y: 2.0,
            size: 16.0,
            text: "矩阵地址失败，筛选已中止".to_owned(),
            color: 0xFFFF5C6C,
        },
        matrix_address_text(None),
        matrix_player_text(Some(player_position)),
    ]);
    voice::error_feedback();
}

fn target_finder_add_down() -> bool {
    (unsafe { GetAsyncKeyState(VK_ADD as i32) }) as u16 & 0x8000 != 0
}

fn target_finder_subtract_down() -> bool {
    (unsafe { GetAsyncKeyState(VK_SUBTRACT as i32) }) as u16 & 0x8000 != 0
}

fn target_finder_divide_down() -> bool {
    (unsafe { GetAsyncKeyState(VK_DIVIDE as i32) }) as u16 & 0x8000 != 0
}

fn target_finder_multiply_down() -> bool {
    (unsafe { GetAsyncKeyState(VK_MULTIPLY as i32) }) as u16 & 0x8000 != 0
}

fn read_chain_f32_values(
    handle: windows::Win32::Foundation::HANDLE,
    address: usize,
    offsets: &[usize],
    count: usize,
) -> Result<Vec<f32>, String> {
    let mut chain = Vec::with_capacity(offsets.len() + 1);
    chain.push(address);
    chain.extend_from_slice(offsets);
    let (_, bytes) = crate::hack::read_memory_chain_bytes(handle, 0, &chain, Some(count * 4))?;
    if bytes.len() < count * 4 {
        return Err("坐标读取不完整".to_owned());
    }
    Ok((0..count)
        .map(|index| {
            let start = index * 4;
            f32::from_le_bytes([
                bytes[start],
                bytes[start + 1],
                bytes[start + 2],
                bytes[start + 3],
            ])
        })
        .collect())
}

struct OwnedProcessHandle(windows::Win32::Foundation::HANDLE);

impl Drop for OwnedProcessHandle {
    fn drop(&mut self) {
        let _ = unsafe { windows::Win32::Foundation::CloseHandle(self.0) };
    }
}

fn open_owned_process_handle(pid: u32) -> Result<OwnedProcessHandle, String> {
    crate::hack::get_process_handle(pid)
        .map(|handle| OwnedProcessHandle(windows::Win32::Foundation::HANDLE(handle as *mut _)))
        .ok_or_else(|| format!("无法打开进程 {pid}"))
}

struct TargetProcessHandle(usize);

impl TargetProcessHandle {
    fn open(pid: u32) -> Result<Self, String> {
        crate::hack::get_process_handle(pid)
            .map(Self)
            .ok_or_else(|| format!("无法打开进程 {pid}"))
    }

    fn raw(&self) -> windows::Win32::Foundation::HANDLE {
        windows::Win32::Foundation::HANDLE(self.0 as *mut _)
    }
}

impl Drop for TargetProcessHandle {
    fn drop(&mut self) {
        let _ = unsafe {
            windows::Win32::Foundation::CloseHandle(windows::Win32::Foundation::HANDLE(
                self.0 as *mut _,
            ))
        };
    }
}

#[derive(Clone, Copy)]
struct TargetWindowTransform {
    client_left: f32,
    client_top: f32,
    client_width: f32,
    client_height: f32,
    screen_width: f32,
    screen_height: f32,
}

#[derive(Clone, Copy, Default)]
struct TargetProjectionCache {
    refreshed_at: Option<std::time::Instant>,
    transform: Option<TargetWindowTransform>,
}

impl TargetProjectionCache {
    fn transform(&mut self, pid: u32) -> Option<TargetWindowTransform> {
        let refresh = self.refreshed_at.map_or(true, |refreshed_at| {
            refreshed_at.elapsed() >= std::time::Duration::from_millis(100)
        });
        if refresh {
            self.refreshed_at = Some(std::time::Instant::now());
            self.transform = crate::hack::find_winhwnd_by_pid(pid)
                .and_then(|hwnd| crate::hack::get_window_info(Some(hwnd)))
                .zip(crate::hack::get_screen_size())
                .map(
                    |(info, (screen_width, screen_height))| TargetWindowTransform {
                        client_left: info.rcClient.left as f32,
                        client_top: info.rcClient.top as f32,
                        client_width: (info.rcClient.right - info.rcClient.left).max(1) as f32,
                        client_height: (info.rcClient.bottom - info.rcClient.top).max(1) as f32,
                        screen_width: screen_width as f32,
                        screen_height: screen_height as f32,
                    },
                );
        }
        self.transform
    }
}

fn resolve_value_source(graph: &Graph, source_node: u64) -> Result<u64, String> {
    let mut current = source_node;
    let mut visited = HashSet::new();
    loop {
        if !visited.insert(current) {
            return Err("结果分发形成循环".to_owned());
        }
        let node = graph
            .node(current)
            .ok_or_else(|| "数据源节点不存在".to_owned())?;
        if !matches!(node.kind, NodeKind::ResultDispatch { .. }) {
            return Ok(current);
        }
        current = graph
            .edges
            .iter()
            .find(|edge| edge.to == current && edge.input == "result")
            .map(|edge| edge.from)
            .ok_or_else(|| "结果分发缺少输入".to_owned())?;
    }
}

fn target_finder_count_text(
    scanned_float_count: usize,
    remaining_address_count: usize,
    candidate: Option<&crate::hack::TargetCoordinateCandidate>,
) -> OverlayShape {
    let counts = format!(
        "已扫描 {scanned_float_count} 个浮点地址 · 剩余候选地址：{remaining_address_count} 个"
    );
    OverlayShape::OutlinedCenteredText {
        y: 6.2,
        size: 15.0,
        text: candidate
            .map(|candidate| format!("{counts} · 当前 0x{:X}", candidate.address))
            .unwrap_or(counts),
        color: 0xFFF6A65D,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TargetOverlayStep {
    Ready,
    InitialScan,
    RecordTrail,
    CenterFilter,
    BulkFilter,
    Selection,
}

impl TargetOverlayStep {
    fn title(self) -> &'static str {
        match self {
            Self::Ready => "步骤 1/6 · 等待准备",
            Self::InitialScan => "步骤 2/6 · 未知单浮点扫描",
            Self::RecordTrail => "步骤 3/6 · 记录轨迹",
            Self::CenterFilter => "步骤 4/6 · 中心范围过滤",
            Self::BulkFilter => "步骤 5/6 · 批量筛选 · 分半锁定与排除",
            Self::Selection => "步骤 6/6 · 选择地址",
        }
    }

    fn help(self) -> [&'static str; 2] {
        match self {
            Self::Ready => ["小键盘：按住 / 再松 * 开始初筛", ""],
            Self::InitialScan | Self::CenterFilter => ["正在过滤地址，完成后自动进入下一步", ""],
            Self::RecordTrail => [
                "小键盘：松 + 记录 · 松 - 撤销",
                "按住 / 再松 * 过滤中心范围",
            ],
            Self::BulkFilter => [
                "按 / 再松 - 锁/解上半 · 按 / 再松 + 锁/解下半",
                "按 * 再松 - 移上半 · 按 * 再松 + 移下半 · /再松*前进 · *再松/返回",
            ],
            Self::Selection => [
                "松 -/+ 选择 · 按 / 再松 - 锁/解上半 · 按 / 再松 + 锁/解下半",
                "按住 / 再松 * 完成 · 按住 * 再松 / 返回批量筛选",
            ],
        }
    }
}

fn target_header_line(y: f32, size: f32, text: impl Into<String>, color: u32) -> OverlayShape {
    OverlayShape::OutlinedCenteredText {
        y,
        size,
        text: text.into(),
        color,
    }
}

fn target_finder_notice_shapes(
    message: impl Into<String>,
    scanned_float_count: usize,
    remaining: usize,
) -> Vec<OverlayShape> {
    vec![
        target_header_line(2.0, 16.0, "目标查找已停止", 0xFFFF5C6C),
        target_header_line(4.2, 14.0, message, 0xFFFF5C6C),
        target_finder_count_text(scanned_float_count, remaining, None),
    ]
}

struct TargetWorldGuide {
    geometry: crate::target_scan::TargetTrailGeometry,
    ring: Vec<[f32; 3]>,
    radius: f32,
}

#[derive(Clone)]
struct TargetWorkerOverlay {
    pid: u32,
    process_file: String,
    handle: Arc<TargetProcessHandle>,
    camera_spec: (usize, Vec<usize>),
    matrix_spec: (usize, Vec<usize>),
    scanned: Arc<AtomicUsize>,
    remaining: Arc<AtomicUsize>,
    cancel: Arc<AtomicBool>,
}

impl TargetWorkerOverlay {
    fn publish(
        &self,
        overlay: &SharedOverlay,
        step: TargetOverlayStep,
        status: String,
        points: Vec<[f32; 3]>,
    ) {
        if self.cancel.load(Ordering::Acquire) {
            return;
        }
        let source = self.clone();
        let mut projection_cache = TargetProjectionCache::default();
        overlay.set_frame_source(move || {
            if source.cancel.load(Ordering::Acquire) {
                return Vec::new();
            }
            let player = (step == TargetOverlayStep::RecordTrail)
                .then(|| {
                    read_chain_f32_values(
                        source.handle.raw(),
                        source.camera_spec.0,
                        &source.camera_spec.1,
                        3,
                    )
                    .ok()
                    .and_then(|values| <[f32; 3]>::try_from(values).ok())
                })
                .flatten();
            target_world_shapes(
                step,
                &status,
                &source.process_file,
                source.scanned.load(Ordering::Acquire),
                source.remaining.load(Ordering::Acquire),
                player,
                &points,
                None,
                None,
                source.pid,
                &mut projection_cache,
                source.handle.raw(),
                source.matrix_spec.0,
                &source.matrix_spec.1,
            )
        });
    }
}

impl TargetWorldGuide {
    fn new(points: &[[f32; 3]], radius: f32) -> Option<Self> {
        let geometry = crate::target_scan::trail_geometry(points).ok()?;
        let [x, y, z] = geometry.center;
        let ring = (0..=64)
            .map(|index| {
                let angle = index as f32 * std::f32::consts::TAU / 64.0;
                [x + radius * angle.cos(), y + radius * angle.sin(), z]
            })
            .collect();
        Some(Self {
            geometry,
            ring,
            radius,
        })
    }
}

fn target_world_shapes(
    step: TargetOverlayStep,
    status: &str,
    process_file: &str,
    scanned_float_count: usize,
    remaining_address_count: usize,
    player_position: Option<[f32; 3]>,
    points: &[[f32; 3]],
    candidate: Option<&crate::hack::TargetCoordinateCandidate>,
    guide: Option<&TargetWorldGuide>,
    pid: u32,
    projection_cache: &mut TargetProjectionCache,
    handle: windows::Win32::Foundation::HANDLE,
    matrix_address: usize,
    matrix_offsets: &[usize],
) -> Vec<OverlayShape> {
    let mut shapes = vec![
        target_header_line(2.0, 16.0, step.title(), 0xFFF6A65D),
        target_header_line(4.2, 14.0, status, 0xFFF6A65D),
        target_header_line(
            6.2,
            14.0,
            format!(
                "进程：{process_file} · 已扫描 {scanned_float_count} · 剩余 {remaining_address_count}"
            ),
            0xFFF6A65D,
        ),
    ];
    let detail = match step {
        TargetOverlayStep::RecordTrail => match player_position {
            Some([x, y, z]) => format!(
                "已记录 {} 点 · 自身 XYZ {x:.2}, {y:.2}, {z:.2}",
                points.len()
            ),
            None => "自身坐标读取失败".to_owned(),
        },
        TargetOverlayStep::BulkFilter | TargetOverlayStep::Selection => guide
            .map(|guide| {
                let [x, y, z] = guide.geometry.center;
                format!("中心 XYZ {x:.2}, {y:.2}, {z:.2} · 半径 {:.1}", guide.radius)
            })
            .unwrap_or_default(),
        _ => String::new(),
    };
    shapes.push(target_header_line(8.3, 13.0, detail, 0xFFF6A65D));
    let window = projection_cache.transform(pid);
    let footer_guide = window
        .map(|window| MatrixGuideRect {
            left: window.client_left / window.screen_width * 100.0,
            top: window.client_top / window.screen_height * 100.0,
            width: window.client_width / window.screen_width * 100.0,
            height: window.client_height / window.screen_height * 100.0,
        })
        .unwrap_or(MatrixGuideRect {
            left: 0.0,
            top: 0.0,
            width: 100.0,
            height: 100.0,
        });
    shapes.extend(footer_rows(footer_guide, step.help(), 0xFFF6A65D));

    if points.is_empty() && candidate.is_none() {
        return shapes;
    }

    let matrix = read_chain_f32_values(handle, matrix_address, matrix_offsets, 16)
        .ok()
        .and_then(|values| <[f32; 16]>::try_from(values).ok());
    let project = |world: [f32; 3]| -> Option<(f32, f32)> {
        let (matrix, window) = (matrix.as_ref()?, window.as_ref()?);
        let [screen_x, screen_y] = crate::hack::world_to_screen_auto(
            world,
            *matrix,
            window.client_width,
            window.client_height,
        )?;
        Some((
            (window.client_left + screen_x) / window.screen_width * 100.0,
            (window.client_top + screen_y) / window.screen_height * 100.0,
        ))
    };
    let line = |a: (f32, f32), b: (f32, f32), color| OverlayShape::Line {
        x1: a.0,
        y1: a.1,
        x2: b.0,
        y2: b.1,
        thickness: 1.5,
        color,
    };
    let projected = points
        .iter()
        .map(|point| project(*point))
        .collect::<Vec<_>>();
    for pair in projected.windows(2) {
        if let (Some(a), Some(b)) = (pair[0], pair[1]) {
            shapes.push(line(a, b, 0xCCF6A65D));
        }
    }
    if projected.len() >= 3
        && let (Some(first), Some(last)) = (projected[0], projected[projected.len() - 1])
    {
        shapes.push(line(last, first, 0x88F6A65D));
    }
    if matches!(
        step,
        TargetOverlayStep::BulkFilter | TargetOverlayStep::Selection
    ) && let Some(guide) = guide
    {
        for &(a, b) in &guide.geometry.diagonals {
            if let (Some(a), Some(b)) = (project(a), project(b)) {
                shapes.push(line(a, b, 0xFFFF5C6C));
            }
        }
        let projected_ring = guide
            .ring
            .iter()
            .map(|point| project(*point))
            .collect::<Vec<_>>();
        let mut segment = Vec::new();
        for position in projected_ring.into_iter().chain(std::iter::once(None)) {
            if let Some(position) = position {
                segment.push(position);
            } else if segment.len() >= 2 {
                shapes.push(OverlayShape::Curve {
                    points: std::mem::take(&mut segment),
                    thickness: 1.5,
                    color: 0xFFFF5C6C,
                });
            } else {
                segment.clear();
            }
        }
        if let Some((x, y)) = project(guide.geometry.center) {
            shapes.push(OverlayShape::FillRect {
                x: x - 0.15,
                y: y - 0.15,
                width: 0.3,
                height: 0.3,
                color: 0xFFFF5C6C,
            });
        }
    }
    let label_stride = points.len().div_ceil(24).max(1);
    let last_index = points.len().saturating_sub(1);
    for (index, position) in projected.into_iter().enumerate() {
        let Some((x, y)) =
            position.filter(|(x, y)| (0.0..=100.0).contains(x) && (0.0..=100.0).contains(y))
        else {
            continue;
        };
        shapes.push(OverlayShape::FillRect {
            x: x - 0.25,
            y: y - 0.25,
            width: 0.5,
            height: 0.5,
            color: 0xFFF6A65D,
        });
        if index % label_stride == 0 || index == last_index {
            shapes.push(OverlayShape::OutlinedText {
                x: (x + 0.8).clamp(0.0, 97.0),
                y: (y - 1.0).clamp(0.0, 97.0),
                size: 11.0,
                text: (index + 1).to_string(),
                color: 0xFFF6A65D,
            });
        }
    }
    if let Some(candidate) = candidate {
        if let Some((x, y)) = project(candidate.coordinate)
            .filter(|(x, y)| (0.0..=100.0).contains(x) && (0.0..=100.0).contains(y))
        {
            shapes.push(OverlayShape::Circle {
                x,
                y,
                radius: 0.8,
                filled: false,
                color: 0xFF5BD6C4,
            });
            shapes.push(OverlayShape::OutlinedText {
                x: (x + 1.0).clamp(0.0, 96.0),
                y: (y - 1.0).clamp(0.0, 96.0),
                size: 12.0,
                text: format!(
                    "0x{:X}  {:.2},{:.2},{:.2}",
                    candidate.address,
                    candidate.coordinate[0],
                    candidate.coordinate[1],
                    candidate.coordinate[2]
                ),
                color: 0xFF5BD6C4,
            });
        } else {
            shapes.push(target_header_line(
                14.5,
                13.0,
                format!("0x{:X} 不在当前视野内", candidate.address),
                0xFFFFA94D,
            ));
        }
    }
    shapes
}

struct MatrixCalibrationState {
    target_node: u64,
    camera_node: u64,
    candidates: Vec<crate::hack::MatrixCandidate>,
    original_position: [f32; 3],
    current_position: Option<[f32; 3]>,
    pid: u32,
    preview_index: usize,
    preview_ready: bool,
    quad_validation_started: bool,
    manual_job: Option<MatrixLookupJob>,
    manual_resume: mpsc::Sender<()>,
    quad_history: Vec<Vec<crate::hack::MatrixCandidate>>,
    validation_start: usize,
    flow_generation: u64,
    cancel: Arc<AtomicBool>,
}

struct TargetLookupJob {
    receiver: Receiver<Result<TargetLookupOutput, String>>,
    cancel: Arc<AtomicBool>,
    scanned_float_count: Arc<AtomicUsize>,
    candidate_count: Arc<AtomicUsize>,
}

struct TargetLookupOutput {
    candidates: Vec<crate::hack::TargetCoordinateCandidate>,
    points: Vec<[f32; 3]>,
    scanned_float_count: usize,
    scan: Arc<crate::target_scan::TargetCoordinateScan>,
    search_error: Option<String>,
    consume_divide_release: bool,
}

#[derive(Clone, Copy)]
enum TargetCandidateHalf {
    Upper,
    Lower,
}

fn exclusive_half_state(current: [bool; 2], half: usize) -> [bool; 2] {
    let mut next = [false; 2];
    next[half] = !current[half];
    next
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum TargetFinderPhase {
    AwaitInitialScan,
    RecordTrail,
    BulkFilter,
    Selection,
}

#[derive(Clone)]
struct FrozenTargetRange {
    address: usize,
    bytes: Vec<u8>,
}

enum TargetFreezeCommand {
    Add(Vec<usize>),
    Stop,
}

struct TargetFreezeWorker {
    sender: mpsc::Sender<TargetFreezeCommand>,
    cancel: Arc<AtomicBool>,
    error: Arc<Mutex<Option<String>>>,
    join: Option<JoinHandle<()>>,
}

impl TargetFreezeWorker {
    fn start(pid: u32, addresses: Vec<usize>) -> Self {
        Self::start_values(pid, addresses, 12)
    }

    fn start_values(pid: u32, addresses: Vec<usize>, value_bytes: usize) -> Self {
        let (sender, receiver) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let error = Arc::new(Mutex::new(None));
        let worker_cancel = Arc::clone(&cancel);
        let worker_error = Arc::clone(&error);
        let join = std::thread::spawn(move || {
            let handle = match open_owned_process_handle(pid) {
                Ok(handle) => handle,
                Err(error) => {
                    set_target_freeze_error(&worker_error, error);
                    return;
                }
            };
            let mut ranges = Vec::<FrozenTargetRange>::new();
            let mut next_command = Some(TargetFreezeCommand::Add(addresses));
            loop {
                if worker_cancel.load(Ordering::Acquire) {
                    break;
                }
                let command = match next_command.take() {
                    Some(command) => Ok(command),
                    None => receiver.recv_timeout(std::time::Duration::from_millis(
                        if value_bytes == 4 { 10 } else { 50 },
                    )),
                };
                match command {
                    Ok(TargetFreezeCommand::Add(addresses)) => {
                        match snapshot_frozen_target_ranges(
                            handle.0,
                            &addresses,
                            value_bytes,
                            &worker_cancel,
                        ) {
                            Ok(mut added) => {
                                preserve_existing_frozen_values(&ranges, &mut added);
                                ranges.extend(added);
                                if let Ok(mut error) = worker_error.lock() {
                                    *error = None;
                                }
                            }
                            Err(error) => set_target_freeze_error(&worker_error, error),
                        }
                    }
                    Ok(TargetFreezeCommand::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                        break;
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                }
                if worker_cancel.load(Ordering::Acquire) || ranges.is_empty() {
                    continue;
                }
                for range in &ranges {
                    for (offset, bytes) in range.bytes.chunks(64 * 1024).enumerate() {
                        if worker_cancel.load(Ordering::Acquire) {
                            return;
                        }
                        let address = range.address + offset * 64 * 1024;
                        if let Err(error) =
                            crate::hack::write_memory_bytes(handle.0, address, bytes)
                        {
                            set_target_freeze_error(
                                &worker_error,
                                format!("锁定地址 0x{address:X} 写回失败：{error}"),
                            );
                            worker_cancel.store(true, Ordering::Release);
                            return;
                        }
                    }
                }
            }
        });
        Self {
            sender,
            cancel,
            error,
            join: Some(join),
        }
    }
}

impl Drop for TargetFreezeWorker {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
        let _ = self.sender.send(TargetFreezeCommand::Stop);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

fn set_target_freeze_error(error: &Mutex<Option<String>>, message: String) {
    if let Ok(mut error) = error.lock() {
        *error = Some(message);
    }
}

fn read_frozen_target_bytes(
    handle: windows::Win32::Foundation::HANDLE,
    address: usize,
    length: usize,
    cancel: &AtomicBool,
) -> Result<Vec<u8>, String> {
    if cancel.load(Ordering::Acquire) {
        return Err("目标坐标锁定已停止".to_owned());
    }
    match crate::hack::read_memory_chain_bytes(handle, 0, &[address], Some(length)) {
        Ok((_, bytes)) => Ok(bytes),
        Err(error) if length > 4 => {
            let split = (length / 2) & !3;
            if split == 0 {
                return Err(format!("读取锁定地址 0x{address:X} 失败：{error}"));
            }
            let mut bytes = read_frozen_target_bytes(handle, address, split, cancel)?;
            bytes.extend(read_frozen_target_bytes(
                handle,
                address + split,
                length - split,
                cancel,
            )?);
            Ok(bytes)
        }
        Err(error) => Err(format!("读取锁定地址 0x{address:X} 失败：{error}")),
    }
}

fn snapshot_frozen_target_ranges(
    handle: windows::Win32::Foundation::HANDLE,
    addresses: &[usize],
    value_bytes: usize,
    cancel: &AtomicBool,
) -> Result<Vec<FrozenTargetRange>, String> {
    let mut addresses = addresses.to_vec();
    addresses.sort_unstable();
    addresses.dedup();
    let mut spans = Vec::<(usize, usize)>::new();
    for address in addresses {
        if cancel.load(Ordering::Acquire) {
            return Err("目标坐标锁定已停止".to_owned());
        }
        let end = address
            .checked_add(value_bytes)
            .ok_or_else(|| format!("锁定地址 0x{address:X} 超出当前架构范围"))?;
        match spans.last_mut() {
            Some((_, previous_end)) if address <= *previous_end => {
                *previous_end = (*previous_end).max(end);
            }
            _ => spans.push((address, end)),
        }
    }
    let mut ranges = Vec::with_capacity(spans.len());
    for (address, end) in spans {
        let mut bytes = Vec::with_capacity(end - address);
        let mut cursor = address;
        while cursor < end {
            let length = (end - cursor).min(64 * 1024);
            bytes.extend(read_frozen_target_bytes(handle, cursor, length, cancel)?);
            cursor += length;
        }
        ranges.push(FrozenTargetRange { address, bytes });
    }
    Ok(ranges)
}

fn preserve_existing_frozen_values(
    existing: &[FrozenTargetRange],
    added: &mut [FrozenTargetRange],
) {
    for range in added {
        let range_end = range.address + range.bytes.len();
        for old in existing {
            let old_end = old.address + old.bytes.len();
            let overlap_start = range.address.max(old.address);
            let overlap_end = range_end.min(old_end);
            if overlap_start < overlap_end {
                let range_offset = overlap_start - range.address;
                let old_offset = overlap_start - old.address;
                let overlap_length = overlap_end - overlap_start;
                range.bytes[range_offset..range_offset + overlap_length]
                    .copy_from_slice(&old.bytes[old_offset..old_offset + overlap_length]);
            }
        }
    }
}

struct TargetCalibrationState {
    target_node: u64,
    camera_node: u64,
    pid: u32,
    process_file: String,
    camera_spec: (usize, Vec<usize>),
    matrix_spec: (usize, Vec<usize>),
    preview_handle: Arc<TargetProcessHandle>,
    points: Vec<[f32; 3]>,
    candidates: Vec<crate::hack::TargetCoordinateCandidate>,
    scanned_float_count: usize,
    scan: Option<Arc<crate::target_scan::TargetCoordinateScan>>,
    phase: TargetFinderPhase,
    message: Option<String>,
    consume_divide_release: bool,
    locked_halves: [bool; 2],
    freeze_worker: Option<TargetFreezeWorker>,
    preview_index: usize,
    preview_ready: bool,
    cancel: Arc<AtomicBool>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SelfFinderPhase {
    Ready,
    Scanning,
    Filter,
    Filtering,
    PreparingCandidates,
    BulkFilter,
    Selection,
}

impl SelfFinderPhase {
    fn title(self) -> &'static str {
        match self {
            Self::Ready => "步骤 1/5 · 等待准备",
            Self::Scanning => "步骤 2/5 · 未知单浮点初筛",

            Self::Filter => "步骤 3/5 · Z 数值过滤",
            Self::Filtering => "步骤 3/5 · 正在过滤 Z 数值",
            Self::PreparingCandidates => "步骤 3/5 · 正在整理候选地址",
            Self::BulkFilter => "步骤 4/5 · 分半锁定与排除",
            Self::Selection => "步骤 5/5 · 选择自身坐标地址",
        }
    }

    fn busy(self) -> bool {
        matches!(
            self,
            Self::Scanning | Self::Filtering | Self::PreparingCandidates
        )
    }

    fn help(self) -> [&'static str; 2] {
        match self {
            Self::Ready => ["按住 / 再松 * 开始未知单浮点扫描", ""],

            Self::Filter => [
                "松 +：Z 增加 · 松 -：Z 减少 · 松 /：无变化 · 松 *：有变化",
                "/ 再松 * 进入分半筛选 · * 再松 / 返回待命",
            ],
            Self::BulkFilter => [
                "按 / 再松 - 锁/解上半 · 按 / 再松 + 锁/解下半 · 松 -/+ 切换地址，跳跃确认",
                "按 * 再松 - 移上半 · 按 * 再松 + 移下半 · /再松* 选择 · *再松/ 返回过滤",
            ],
            Self::Selection => [
                "松 -/+ 选择 · 按 / 再松 - 锁/解上半 · 按 / 再松 + 锁/解下半，跳跃确认",
                "按住 / 再松 * 确认 XYZ 地址 · 按住 * 再松 / 返回分半筛选",
            ],
            _ => ["正在处理，请稍候", ""],
        }
    }
}

struct SelfCalibrationState {
    target_node: u64,
    pid: u32,
    process_file: String,
    worker: crate::self_scan::SelfScanWorker,
    phase: SelfFinderPhase,
    candidates: Vec<crate::hack::FloatCandidate>,
    preview_index: usize,
    locked_halves: [bool; 2],
    freeze_worker: Option<TargetFreezeWorker>,
    handle: Arc<TargetProcessHandle>,
    message: Option<String>,
    initial_count: usize,
}

pub struct Editor {
    graph: Graph,
    saved_graph: Arc<Graph>,
    overlay: Arc<SharedOverlay>,
    pub(crate) current_path: Option<PathBuf>,
    pub(crate) note: String,
    saved_note: String,
    pub(crate) sidebar_visible: bool,
    selected: Option<u64>,
    selected_nodes: HashSet<u64>,
    selected_edge: Option<usize>,
    pending_connection: Option<(u64, String)>,
    pan_x: f32,
    pan_y: f32,
    zoom: f32,
    pointer: (f32, f32),
    canvas_size: (f32, f32),
    automation_image: Option<(Entity<crate::kmauto::ui::Workspace>, Subscription)>,
    automation_mouse_capture_node: Option<u64>,
    automation_choice: Option<automation::choice::Picker>,
    automation_previews: automation::preview::Previews,
    cv_revision: u64,
    cv_results: HashMap<u64, crate::kmauto::execution::CvMatchResult>,
    drag: Option<DragMode>,
    space_held: bool,
    palette_open: bool,
    palette_anchor: (f32, f32),
    menu_category: usize,
    menu_selection: usize,
    menu_search_input: Entity<InputState>,
    recent_menu: Vec<&'static str>,
    _menu_search_subscription: Subscription,
    status: String,
    property_input: Entity<InputState>,
    color_input: Entity<InputState>,
    _property_subscription: Subscription,
    editing_field: Option<(u64, NodeField)>,
    automation_edit_before: Option<Box<crate::kmauto::model::NodeKind>>,
    color_picker: Option<ColorPickerState>,
    focus_handle: FocusHandle,
    pending_initial_fit: bool,
    runtime: Option<RuntimeHandle>,
    executed_nodes: HashSet<u64>,
    node_errors: HashMap<u64, String>,
    matrix_job: Option<MatrixLookupJob>,
    matrix_calibration: Option<MatrixCalibrationState>,
    target_job: Option<TargetLookupJob>,
    target_calibration: Option<TargetCalibrationState>,
    self_calibration: Option<SelfCalibrationState>,
    base_job: Option<base_finder::BaseJob>,
    pointer_list: Option<pointer_list::PointerList>,
    finder_hotkey_watch: bool,
    process_picker_open: bool,
    process_picker_node: Option<u64>,
    process_picker_processes: Vec<ProcessPickerEntry>,
    process_picker_generation: u64,
    process_picker_search: Entity<InputState>,
    process_picker_scroll: ScrollHandle,
    _process_picker_subscription: Subscription,
    ai_settings: AiSettings,
    pub(crate) ai_panel_open: bool,
    ai_settings_open: bool,
    ai_messages: Vec<ChatMessage>,
    ai_prompt_input: Entity<InputState>,
    ai_base_input: Entity<InputState>,
    ai_key_input: Entity<InputState>,
    ai_model_input: Entity<InputState>,
    ai_system_input: Entity<InputState>,
    ai_temp_input: Entity<InputState>,
    ai_provider_index: usize,
    ai_auto_apply: bool,
    ai_status: String,
    ai_thinking: bool,
    ai_testing: bool,
    ai_job: Option<ai::AiJob>,
    ai_pending: Option<Vec<AiAction>>,
    ai_scroll: ScrollHandle,
    _ai_prompt_subscription: Subscription,
}

impl Editor {
    pub fn focus_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
    }

    pub(crate) fn has_unsaved_changes(&self) -> bool {
        self.graph != *self.saved_graph || self.note != self.saved_note
    }

    fn sync_runtime_graph(&self) {
        if let Some(runtime) = self.runtime.as_ref() {
            let _ = runtime.update_graph(self.graph.clone());
        }
    }

    pub(crate) fn new(
        overlay: Arc<SharedOverlay>,
        document: WorkspaceFile,
        current_path: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let (graph, note) = document.split();
        let startup_status = "就绪".to_owned();
        let selected = graph.nodes.first().map(|node| node.id);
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
        let process_picker_search = cx.new(|cx| InputState::new_singleline(cx));
        let process_picker_subscription = cx.subscribe(
            &process_picker_search,
            |this, _, event: &InputStateEvent, cx| {
                if matches!(event, InputStateEvent::TextChanged) {
                    this.process_picker_scroll.scroll_to_item(0);
                    cx.notify();
                }
            },
        );
        let menu_search_input = cx.new(|cx| InputState::new_singleline(cx));
        let menu_search_subscription = cx.subscribe(
            &menu_search_input,
            |this, _, event: &InputStateEvent, cx| {
                if matches!(event, InputStateEvent::TextChanged) {
                    this.menu_selection = 0;
                    this.reset_automation_choice_scroll();
                    cx.notify();
                }
            },
        );
        let ai_settings = AiSettings::load();
        let ai_prompt_input = cx.new(|cx| InputState::new_multiline(cx).submit_on(SubmitOn::Enter));
        let ai_prompt_subscription =
            cx.subscribe(&ai_prompt_input, |this, _, event: &InputStateEvent, cx| {
                if matches!(event, InputStateEvent::Submit) {
                    this.ai_send(cx);
                }
            });
        let ai_provider_index = ai::provider_presets()
            .iter()
            .position(|preset| preset.id == ai_settings.provider_id)
            .unwrap_or(0);
        let ai_auto_apply = ai_settings.auto_apply;
        let mut editor = Self {
            saved_graph: Arc::new(graph.clone()),
            saved_note: note.clone(),
            note,
            sidebar_visible: true,
            graph,
            overlay,
            current_path,
            selected,
            selected_nodes: selected.into_iter().collect(),
            selected_edge: None,
            pending_connection: None,
            pan_x: 40.0,
            pan_y: 40.0,
            zoom: 0.9,
            pointer: (0.0, 0.0),
            canvas_size: (1440.0, 840.0),
            automation_image: None,
            automation_mouse_capture_node: None,
            automation_choice: None,
            automation_previews: Default::default(),
            cv_revision: 0,
            cv_results: HashMap::new(),
            drag: None,
            space_held: false,
            palette_open: false,
            palette_anchor: (320.0, 180.0),
            menu_category: 0,
            menu_selection: 0,
            menu_search_input,
            recent_menu: Vec::new(),
            _menu_search_subscription: menu_search_subscription,
            status: startup_status,
            property_input,
            color_input: cx.new(|cx| InputState::new_singleline(cx)),
            _property_subscription: property_subscription,
            editing_field: None,
            automation_edit_before: None,
            color_picker: None,
            focus_handle,
            pending_initial_fit: true,
            runtime: None,
            executed_nodes: HashSet::new(),
            node_errors: HashMap::new(),
            matrix_job: None,
            matrix_calibration: None,
            target_job: None,
            target_calibration: None,
            self_calibration: None,
            base_job: None,
            pointer_list: None,
            finder_hotkey_watch: false,
            process_picker_open: false,
            process_picker_node: None,
            process_picker_processes: Vec::new(),
            process_picker_generation: 0,
            process_picker_search,
            process_picker_scroll: ScrollHandle::new(),
            _process_picker_subscription: process_picker_subscription,
            ai_settings,
            ai_panel_open: true,
            ai_settings_open: false,
            ai_messages: Vec::new(),
            ai_prompt_input,
            ai_base_input: cx.new(|cx| InputState::new_singleline(cx)),
            ai_key_input: cx.new(|cx| InputState::new_singleline(cx)),
            ai_model_input: cx.new(|cx| InputState::new_singleline(cx)),
            ai_system_input: cx.new(|cx| InputState::new_singleline(cx)),
            ai_temp_input: cx.new(|cx| InputState::new_singleline(cx)),
            ai_provider_index,
            ai_auto_apply,
            ai_status: "AI 助手就绪".to_owned(),
            ai_thinking: false,
            ai_testing: false,
            ai_job: None,
            ai_pending: None,
            ai_scroll: ScrollHandle::new(),
            _ai_prompt_subscription: ai_prompt_subscription,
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
            (NodeKind::KMAuto(kind), NodeField::AutomationProperty) => {
                automation::edit_property(kind, text)
            }
            (NodeKind::KMAuto(kind), NodeField::AutomationPath) => {
                automation::edit_path(kind, text)
            }
            (NodeKind::KMAuto(kind), NodeField::AutomationSlider(field)) => {
                automation::edit_slider_value(kind, field, &text)
            }
            (NodeKind::Process { name, .. }, NodeField::ProcessName) => {
                *name = text.trim().to_owned();
                true
            }
            (NodeKind::Module { module }, NodeField::ModuleName) => {
                *module = text.trim().to_owned();
                true
            }
            (NodeKind::BaseFinder { settings }, NodeField::BaseOffset) => {
                if let Some(value @ 0..=0x10000) = parse_u64(&text) {
                    settings.max_offset = value as u32;
                    true
                } else {
                    false
                }
            }
            (NodeKind::BaseFinder { settings }, NodeField::BaseDepth) => {
                if let Ok(value @ 1..=6) = text.trim().parse() {
                    settings.max_depth = value;
                    true
                } else {
                    false
                }
            }
            (NodeKind::BaseFinder { settings }, NodeField::BaseAddress) => {
                let raw = text.trim();
                settings.address = u64::from_str_radix(
                    raw.strip_prefix("0x")
                        .or_else(|| raw.strip_prefix("0X"))
                        .unwrap_or(raw),
                    16,
                )
                .unwrap_or(0);
                settings.address != 0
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
            (NodeKind::ReadMemory { count, .. }, NodeField::ReadCount) => {
                if let Ok(value) = text.trim().parse::<u32>() {
                    *count = value.clamp(1, 16);
                    true
                } else {
                    false
                }
            }
            (NodeKind::MatrixFinder { address, .. }, NodeField::MatrixAddress)
            | (NodeKind::SelfFinder { address, .. }, NodeField::SelfAddress) => {
                if let Some(value) = parse_u64(&text) {
                    *address = value;
                    true
                } else {
                    false
                }
            }
            (NodeKind::MatrixFinder { offsets, .. }, NodeField::MatrixOffsets)
            | (NodeKind::SelfFinder { offsets, .. }, NodeField::SelfOffsets) => {
                *offsets = text.trim().to_owned();
                true
            }
            (NodeKind::TargetFinder { address, .. }, NodeField::TargetAddress) => {
                if let Some(value) = parse_u64(&text) {
                    *address = value;
                    true
                } else {
                    false
                }
            }
            (NodeKind::TargetFinder { offsets, .. }, NodeField::TargetOffsets) => {
                *offsets = text.trim().to_owned();
                true
            }
            (NodeKind::TargetFinder { center_range, .. }, NodeField::TargetCenterRange) => {
                set_f32_field(&text, 0.5, 10_000.0, center_range)
            }
            (NodeKind::Constant { count, .. }, NodeField::ConstantCount) => {
                if let Ok(value) = text.trim().parse::<u32>() {
                    *count = value.clamp(1, 16);
                    true
                } else {
                    false
                }
            }
            (NodeKind::Constant { value, .. }, NodeField::ConstantValue) => {
                *value = text.trim().to_owned();
                true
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
            (NodeKind::WorldToScreen { width, .. }, NodeField::WorldBoxWidth) => {
                set_f32_field(&text, 1.0, 500.0, width)
            }
            (NodeKind::WorldToScreen { height, .. }, NodeField::WorldBoxHeight) => {
                set_f32_field(&text, 1.0, 500.0, height)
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
            (NodeKind::FillRect { x, .. }, NodeField::BoxX) => set_f32_field(&text, 0.0, 100.0, x),
            (NodeKind::FillRect { y, .. }, NodeField::BoxY) => set_f32_field(&text, 0.0, 100.0, y),
            (NodeKind::FillRect { width, .. }, NodeField::BoxWidth) => {
                set_f32_field(&text, 0.1, 100.0, width)
            }
            (NodeKind::FillRect { height, .. }, NodeField::BoxHeight) => {
                set_f32_field(&text, 0.1, 100.0, height)
            }
            (NodeKind::LineOverlay { x1, .. }, NodeField::LineX1) => {
                set_f32_field(&text, 0.0, 100.0, x1)
            }
            (NodeKind::LineOverlay { y1, .. }, NodeField::LineY1) => {
                set_f32_field(&text, 0.0, 100.0, y1)
            }
            (NodeKind::LineOverlay { x2, .. }, NodeField::LineX2) => {
                set_f32_field(&text, 0.0, 100.0, x2)
            }
            (NodeKind::LineOverlay { y2, .. }, NodeField::LineY2) => {
                set_f32_field(&text, 0.0, 100.0, y2)
            }
            (NodeKind::LineOverlay { thickness, .. }, NodeField::LineThickness) => {
                set_f32_field(&text, 0.5, 24.0, thickness)
            }
            (NodeKind::CurveOverlay { points, .. }, NodeField::CurvePoints) => {
                *points = text.trim().to_owned();
                true
            }
            (NodeKind::CurveOverlay { thickness, .. }, NodeField::LineThickness) => {
                set_f32_field(&text, 0.5, 24.0, thickness)
            }
            (NodeKind::CircleOverlay { x, .. }, NodeField::BoxX) => {
                set_f32_field(&text, 0.0, 100.0, x)
            }
            (NodeKind::CircleOverlay { y, .. }, NodeField::BoxY) => {
                set_f32_field(&text, 0.0, 100.0, y)
            }
            (NodeKind::CircleOverlay { radius, .. }, NodeField::CircleRadius) => {
                set_f32_field(&text, 0.5, 100.0, radius)
            }
            (NodeKind::TextOverlay { x, .. }, NodeField::BoxX) => {
                set_f32_field(&text, 0.0, 100.0, x)
            }
            (NodeKind::TextOverlay { y, .. }, NodeField::BoxY) => {
                set_f32_field(&text, 0.0, 100.0, y)
            }
            (NodeKind::TextOverlay { size, .. }, NodeField::TextSize) => {
                set_f32_field(&text, 6.0, 200.0, size)
            }
            (NodeKind::TextOverlay { text: content, .. }, NodeField::TextContent) => {
                *content = text;
                true
            }
            (NodeKind::ImageOverlay { x, .. }, NodeField::BoxX) => {
                set_f32_field(&text, 0.0, 100.0, x)
            }
            (NodeKind::ImageOverlay { y, .. }, NodeField::BoxY) => {
                set_f32_field(&text, 0.0, 100.0, y)
            }
            (NodeKind::ImageOverlay { width, .. }, NodeField::BoxWidth) => {
                set_f32_field(&text, 0.1, 100.0, width)
            }
            (NodeKind::ImageOverlay { height, .. }, NodeField::BoxHeight) => {
                set_f32_field(&text, 0.1, 100.0, height)
            }
            (NodeKind::ImageOverlay { path, .. }, NodeField::ImagePath) => {
                *path = text.trim().to_owned();
                true
            }
            (NodeKind::ImageOverlay { alpha, .. }, NodeField::ImageAlpha) => {
                set_f32_field(&text, 0.0, 100.0, alpha)
            }
            (NodeKind::Group { title, .. }, NodeField::GroupTitle) => {
                *title = text.trim().to_owned();
                true
            }
            (NodeKind::Comment { text: comment }, NodeField::Comment) => {
                *comment = text;
                true
            }
            _ => false,
        };
        if valid {
            self.overlay.update_graph(&self.graph);
            self.sync_runtime_graph();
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
        self.automation_edit_before = self.graph.node(id).and_then(|n| match &n.kind {
            NodeKind::KMAuto(kind) => Some(kind.clone()),
            _ => None,
        });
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

    fn cancel_automation_field(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((id, _)) = self.editing_field else {
            return false;
        };
        let Some(before) = self.automation_edit_before.take() else {
            return false;
        };
        if let Some(Node {
            kind: NodeKind::KMAuto(kind),
            ..
        }) = self.graph.node_mut(id)
        {
            *kind = before;
            self.sync_runtime_graph();
            self.overlay.update_graph(&self.graph);
        }
        self.editing_field = None;
        self.status = "已取消编辑".into();
        self.focus_editor(window, cx);
        cx.notify();
        true
    }

    fn field_value(&self, id: u64, field: NodeField) -> String {
        let Some(node) = self.graph.node(id) else {
            return String::new();
        };
        match (&node.kind, field) {
            (NodeKind::KMAuto(kind), NodeField::AutomationProperty) => {
                kind.property_text().unwrap_or_default()
            }
            (NodeKind::KMAuto(kind), NodeField::AutomationPath) => {
                automation::path(kind).unwrap_or_default().to_owned()
            }
            (NodeKind::KMAuto(kind), NodeField::AutomationSlider(field)) => {
                automation::slider_value_text(kind, field).unwrap_or_default()
            }
            (NodeKind::Process { name, .. }, NodeField::ProcessName) => name.clone(),
            (NodeKind::Module { module }, NodeField::ModuleName) => module.clone(),
            (NodeKind::BaseFinder { settings }, NodeField::BaseAddress) => {
                format!("0x{:X}", settings.address)
            }
            (NodeKind::BaseFinder { settings }, NodeField::BaseOffset) => {
                format!("0x{:X}", settings.max_offset)
            }
            (NodeKind::BaseFinder { settings }, NodeField::BaseDepth) => {
                settings.max_depth.to_string()
            }
            (NodeKind::ReadMemory { address, .. }, NodeField::ReadAddress) => {
                format!("0x{address:X}")
            }
            (NodeKind::ReadMemory { offsets, .. }, NodeField::ReadOffsets) => offsets.clone(),
            (NodeKind::ReadMemory { count, .. }, NodeField::ReadCount) => count.to_string(),
            (NodeKind::MatrixFinder { address, .. }, NodeField::MatrixAddress)
            | (NodeKind::SelfFinder { address, .. }, NodeField::SelfAddress) => {
                format!("0x{address:X}")
            }
            (NodeKind::MatrixFinder { offsets, .. }, NodeField::MatrixOffsets) => offsets.clone(),
            (NodeKind::SelfFinder { offsets, .. }, NodeField::SelfOffsets) => offsets.clone(),
            (NodeKind::TargetFinder { address, .. }, NodeField::TargetAddress) => {
                format!("0x{address:X}")
            }
            (NodeKind::TargetFinder { offsets, .. }, NodeField::TargetOffsets) => offsets.clone(),
            (NodeKind::TargetFinder { center_range, .. }, NodeField::TargetCenterRange) => {
                format!("{center_range:.1}")
            }
            (NodeKind::Constant { count, .. }, NodeField::ConstantCount) => count.to_string(),
            (NodeKind::Constant { value, .. }, NodeField::ConstantValue) => value.clone(),
            (NodeKind::WriteMemory { address, .. }, NodeField::WriteAddress) => {
                format!("0x{address:X}")
            }
            (NodeKind::WriteMemory { offsets, .. }, NodeField::WriteOffsets) => offsets.clone(),
            (NodeKind::WriteMemory { value, .. }, NodeField::WriteValue) => value.clone(),
            (NodeKind::WorldToScreen { width, .. }, NodeField::WorldBoxWidth) => {
                format!("{width:.1}")
            }
            (NodeKind::WorldToScreen { height, .. }, NodeField::WorldBoxHeight) => {
                format!("{height:.1}")
            }
            (NodeKind::BoxOverlay { x, .. }, NodeField::BoxX) => format!("{x:.1}"),
            (NodeKind::BoxOverlay { y, .. }, NodeField::BoxY) => format!("{y:.1}"),
            (NodeKind::BoxOverlay { width, .. }, NodeField::BoxWidth) => format!("{width:.1}"),
            (NodeKind::BoxOverlay { height, .. }, NodeField::BoxHeight) => format!("{height:.1}"),
            (NodeKind::Crosshair { size, .. }, NodeField::CrosshairSize) => format!("{size:.0}"),
            (NodeKind::FillRect { x, .. }, NodeField::BoxX) => format!("{x:.1}"),
            (NodeKind::FillRect { y, .. }, NodeField::BoxY) => format!("{y:.1}"),
            (NodeKind::FillRect { width, .. }, NodeField::BoxWidth) => format!("{width:.1}"),
            (NodeKind::FillRect { height, .. }, NodeField::BoxHeight) => format!("{height:.1}"),
            (NodeKind::LineOverlay { x1, .. }, NodeField::LineX1) => format!("{x1:.1}"),
            (NodeKind::LineOverlay { y1, .. }, NodeField::LineY1) => format!("{y1:.1}"),
            (NodeKind::LineOverlay { x2, .. }, NodeField::LineX2) => format!("{x2:.1}"),
            (NodeKind::LineOverlay { y2, .. }, NodeField::LineY2) => format!("{y2:.1}"),
            (NodeKind::LineOverlay { thickness, .. }, NodeField::LineThickness) => {
                format!("{thickness:.1}")
            }
            (NodeKind::CurveOverlay { points, .. }, NodeField::CurvePoints) => points.clone(),
            (NodeKind::CurveOverlay { thickness, .. }, NodeField::LineThickness) => {
                format!("{thickness:.1}")
            }
            (NodeKind::CircleOverlay { x, .. }, NodeField::BoxX) => format!("{x:.1}"),
            (NodeKind::CircleOverlay { y, .. }, NodeField::BoxY) => format!("{y:.1}"),
            (NodeKind::CircleOverlay { radius, .. }, NodeField::CircleRadius) => {
                format!("{radius:.1}")
            }
            (NodeKind::TextOverlay { x, .. }, NodeField::BoxX) => format!("{x:.1}"),
            (NodeKind::TextOverlay { y, .. }, NodeField::BoxY) => format!("{y:.1}"),
            (NodeKind::TextOverlay { size, .. }, NodeField::TextSize) => format!("{size:.0}"),
            (NodeKind::TextOverlay { text, .. }, NodeField::TextContent) => text.clone(),
            (NodeKind::ImageOverlay { x, .. }, NodeField::BoxX) => format!("{x:.1}"),
            (NodeKind::ImageOverlay { y, .. }, NodeField::BoxY) => format!("{y:.1}"),
            (NodeKind::ImageOverlay { width, .. }, NodeField::BoxWidth) => format!("{width:.1}"),
            (NodeKind::ImageOverlay { height, .. }, NodeField::BoxHeight) => {
                format!("{height:.1}")
            }
            (NodeKind::ImageOverlay { path, .. }, NodeField::ImagePath) => path.clone(),
            (NodeKind::ImageOverlay { alpha, .. }, NodeField::ImageAlpha) => format!("{alpha:.0}"),
            (NodeKind::Group { title, .. }, NodeField::GroupTitle) => title.clone(),
            (NodeKind::Comment { text }, NodeField::Comment) => text.clone(),
            _ => String::new(),
        }
    }

    fn set_numeric_field(&mut self, id: u64, field: NodeField, value: f32) {
        let Some(node) = self.graph.node_mut(id) else {
            return;
        };
        match (&mut node.kind, field) {
            (NodeKind::ReadMemory { count, .. }, NodeField::ReadCount) => {
                *count = value.round().clamp(1.0, 16.0) as u32;
            }
            (NodeKind::Constant { count, .. }, NodeField::ConstantCount) => {
                *count = value.round().clamp(1.0, 16.0) as u32;
            }
            (NodeKind::WorldToScreen { width, .. }, NodeField::WorldBoxWidth) => {
                *width = value.clamp(1.0, 500.0);
            }
            (NodeKind::WorldToScreen { height, .. }, NodeField::WorldBoxHeight) => {
                *height = value.clamp(1.0, 500.0);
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
            (NodeKind::FillRect { x, .. }, NodeField::BoxX) => {
                *x = value.clamp(0.0, 100.0);
            }
            (NodeKind::FillRect { y, .. }, NodeField::BoxY) => {
                *y = value.clamp(0.0, 100.0);
            }
            (NodeKind::FillRect { width, .. }, NodeField::BoxWidth) => {
                *width = value.clamp(0.1, 100.0);
            }
            (NodeKind::FillRect { height, .. }, NodeField::BoxHeight) => {
                *height = value.clamp(0.1, 100.0);
            }
            (NodeKind::LineOverlay { x1, .. }, NodeField::LineX1) => {
                *x1 = value.clamp(0.0, 100.0);
            }
            (NodeKind::LineOverlay { y1, .. }, NodeField::LineY1) => {
                *y1 = value.clamp(0.0, 100.0);
            }
            (NodeKind::LineOverlay { x2, .. }, NodeField::LineX2) => {
                *x2 = value.clamp(0.0, 100.0);
            }
            (NodeKind::LineOverlay { y2, .. }, NodeField::LineY2) => {
                *y2 = value.clamp(0.0, 100.0);
            }
            (NodeKind::LineOverlay { thickness, .. }, NodeField::LineThickness)
            | (NodeKind::CurveOverlay { thickness, .. }, NodeField::LineThickness) => {
                *thickness = value.clamp(0.5, 24.0);
            }
            (NodeKind::CircleOverlay { x, .. }, NodeField::BoxX) => {
                *x = value.clamp(0.0, 100.0);
            }
            (NodeKind::CircleOverlay { y, .. }, NodeField::BoxY) => {
                *y = value.clamp(0.0, 100.0);
            }
            (NodeKind::CircleOverlay { radius, .. }, NodeField::CircleRadius) => {
                *radius = value.clamp(0.5, 100.0);
            }
            (NodeKind::TextOverlay { x, .. }, NodeField::BoxX) => {
                *x = value.clamp(0.0, 100.0);
            }
            (NodeKind::TextOverlay { y, .. }, NodeField::BoxY) => {
                *y = value.clamp(0.0, 100.0);
            }
            (NodeKind::TextOverlay { size, .. }, NodeField::TextSize) => {
                *size = value.clamp(6.0, 200.0);
            }
            (NodeKind::ImageOverlay { x, .. }, NodeField::BoxX) => {
                *x = value.clamp(0.0, 100.0);
            }
            (NodeKind::ImageOverlay { y, .. }, NodeField::BoxY) => {
                *y = value.clamp(0.0, 100.0);
            }
            (NodeKind::ImageOverlay { width, .. }, NodeField::BoxWidth) => {
                *width = value.clamp(0.1, 100.0);
            }
            (NodeKind::ImageOverlay { height, .. }, NodeField::BoxHeight) => {
                *height = value.clamp(0.1, 100.0);
            }
            (NodeKind::ImageOverlay { alpha, .. }, NodeField::ImageAlpha) => {
                *alpha = value.clamp(0.0, 100.0);
            }
            (NodeKind::KMAuto(kind), NodeField::AutomationSlider(field)) => {
                automation::set_slider_value(kind, field, value);
            }
            _ => {}
        }
        self.sync_runtime_graph();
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

    fn handle_node_pointer_down(
        &mut self,
        id: u64,
        event: &MouseDownEvent,
        allow_drag: bool,
        cx: &mut Context<Self>,
    ) {
        let pointer = self.canvas_position(event);
        self.pointer = pointer;
        if self.space_held {
            self.drag = Some(DragMode::Pan {
                last_x: pointer.0,
                last_y: pointer.1,
            });
            cx.stop_propagation();
            return;
        }
        let additive = event.modifiers.shift || event.modifiers.control || event.modifiers.platform;
        if additive {
            if !self.selected_nodes.insert(id) {
                self.selected_nodes.remove(&id);
            }
            self.selected = Some(id);
        } else if !self.selected_nodes.contains(&id) {
            self.select_node(id, cx);
        }
        if allow_drag {
            let group_bounds = self.graph.node(id).and_then(|node| match node.kind {
                NodeKind::Group { width, height, .. } => Some((node.x, node.y, width, height)),
                _ => None,
            });
            let nodes = if let Some((left, top, width, height)) = group_bounds {
                self.graph
                    .nodes
                    .iter()
                    .filter(|node| {
                        if node.id == id {
                            return true;
                        }
                        let center_x = node.x + node.width() / 2.0;
                        let center_y = node.y + node.height() / 2.0;
                        center_x >= left
                            && center_x <= left + width
                            && center_y >= top
                            && center_y <= top + height
                    })
                    .map(|node| (node.id, node.x, node.y))
                    .collect()
            } else {
                self.selected_nodes
                    .iter()
                    .filter_map(|selected_id| {
                        self.graph
                            .node(*selected_id)
                            .map(|node| (node.id, node.x, node.y))
                    })
                    .collect()
            };
            self.drag = Some(DragMode::MoveSelection {
                nodes,
                start_x: pointer.0,
                start_y: pointer.1,
            });
        }
        cx.stop_propagation();
    }

    fn delete_selected(&mut self, cx: &mut Context<Self>) {
        if let Some(own) = self
            .self_calibration
            .as_ref()
            .map(|state| state.target_node)
        {
            let process = self.upstream_process_node(own);
            let deleting = |id| self.selected == Some(id) || self.selected_nodes.contains(&id);
            let disconnected = self
                .selected_edge
                .and_then(|index| self.graph.edges.get(index))
                .is_some_and(|edge| edge.to == own);
            let deleting_node =
                self.selected_edge.is_none() && (deleting(own) || process.is_some_and(deleting));
            if disconnected || deleting_node {
                self.stop_self_finder(cx);
            }
        }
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

    fn node_at_canvas_point(&self, point: (f32, f32)) -> Option<u64> {
        let x = (point.0 - self.pan_x) / self.zoom;
        let y = (point.1 - self.pan_y) / self.zoom;
        self.graph
            .nodes
            .iter()
            .rev()
            .find(|node| {
                !matches!(node.kind, NodeKind::Group { .. })
                    && (node.x..=node.x + node.width()).contains(&x)
                    && (node.y..=node.y + node.height()).contains(&y)
            })
            .map(|node| node.id)
    }

    fn pending_output_kind(&self) -> Option<crate::model::PortKind> {
        let (from, output) = self.pending_connection.as_ref()?;
        Some(
            self.graph
                .node(*from)?
                .kind
                .outputs()
                .into_iter()
                .find(|port| port.name == *output)?
                .kind,
        )
    }

    fn add_node_at(&mut self, kind: NodeKind, position: (f32, f32), cx: &mut Context<Self>) {
        let world = (
            (position.0 - self.pan_x) / self.zoom - node_width(&kind) / 2.0,
            (position.1 - self.pan_y) / self.zoom - 50.0,
        );
        if automation::is_start(&kind)
            && self
                .graph
                .nodes
                .iter()
                .any(|node| automation::is_start(&node.kind))
        {
            self.palette_open = false;
            self.pending_connection = None;
            self.status = "工作区已有自动化开始节点".to_owned();
            cx.notify();
            return;
        }
        let id = self.graph.add_node(kind, world.0, world.1);
        self.selected = Some(id);
        self.selected_nodes.clear();
        self.selected_nodes.insert(id);
        self.selected_edge = None;
        self.palette_open = false;
        self.overlay.update_graph(&self.graph);
        self.sync_property_input(cx);
        self.status = "节点已添加".to_owned();
        if let Some(output) = self.pending_output_kind()
            && let Some(input) = self.graph.compatible_input(output, id)
        {
            self.complete_connection((id, input), cx);
        } else {
            self.pending_connection = None;
            self.sync_runtime_graph();
        }
        cx.notify();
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
                .find(|port| port.name.as_ref() == output)
        }) else {
            return;
        };
        let Some(input_port) = self.graph.node(target.0).and_then(|node| {
            node.kind
                .inputs()
                .into_iter()
                .find(|port| port.name.as_ref() == target.1)
        }) else {
            return;
        };
        if !input_port.kind.accepts(output_port.kind) {
            self.status = "端口类型不匹配".to_owned();
            cx.notify();
            return;
        }
        let shared_flow = input_port.kind.is_flow();
        if !shared_flow
            && matches!(input_port.kind, crate::model::PortKind::KMAuto(_))
            && self.graph.automation_cycle(from, target.0)
        {
            self.status = "自动化数据连线不能形成循环".into();
            cx.notify();
            return;
        }
        self.graph.edges.retain(|edge| {
            !(edge.from == from && edge.output == output)
                && (shared_flow || !(edge.to == target.0 && edge.input == target.1))
        });
        self.graph.edges.push(Edge {
            from,
            output,
            to: target.0,
            input: target.1,
        });
        self.select_node(target.0, cx);
        self.overlay.update_graph(&self.graph);
        self.sync_runtime_graph();
        self.status = "连线已建立".to_owned();
        cx.notify();
    }

    fn connection_target(&self) -> Option<(u64, String)> {
        let (from, _) = self.pending_connection.as_ref()?;
        let output_kind = self.pending_output_kind()?;
        let mut best = None;
        let mut best_distance = PORT_HIT_RADIUS * PORT_HIT_RADIUS;
        for node in &self.graph.nodes {
            if node.id == *from {
                continue;
            }
            for (index, port) in node.kind.inputs().into_iter().enumerate() {
                if !port.kind.accepts(output_kind) {
                    continue;
                }
                let (x, y) = self.port_screen_position(node, index, false);
                let distance = (self.pointer.0 - x).powi(2) + (self.pointer.1 - y).powi(2);
                if distance < best_distance {
                    best_distance = distance;
                    best = Some((node.id, port.name.to_string()));
                }
            }
        }
        best.or_else(|| {
            let id = self.node_at_canvas_point(self.pointer)?;
            if id == *from {
                return None;
            }
            Some((id, self.graph.compatible_input(output_kind, id)?))
        })
    }

    fn port_screen_position(&self, node: &Node, index: usize, output: bool) -> (f32, f32) {
        let local_x = if output { node.width() - 18.0 } else { 12.0 };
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
                    .position(|port| port.name.as_ref() == edge.output)?;
                let input_index = to
                    .kind
                    .inputs()
                    .iter()
                    .position(|port| port.name.as_ref() == edge.input)?;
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
        let mut max_x = first.x + first.width();
        let mut max_y = first.y + first.height();
        for node in self.graph.nodes.iter().skip(1) {
            min_x = min_x.min(node.x);
            min_y = min_y.min(node.y);
            max_x = max_x.max(node.x + node.width());
            max_y = max_y.max(node.y + node.height());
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

    fn toggle_runtime(&mut self, cx: &mut Context<Self>) {
        if self.runtime.is_none() && self.self_calibration.is_some() {
            self.status = "请先结束自身坐标查找，再运行流程".to_owned();
            cx.notify();
            return;
        }
        if let Some(runtime) = self.runtime.take() {
            let mut runtime = runtime;
            runtime.sync_cv_results(&mut self.cv_revision, &mut self.cv_results);
            runtime.stop();
            self.status = "流程已停止".to_owned();
            self.overlay.set_enabled(false);
            self.overlay.update_graph(&self.graph);
            cx.notify();
            return;
        }
        if let Err(error) = self.graph.validate() {
            self.status = error;
            cx.notify();
            return;
        }
        self.overlay.set_shapes(Vec::new());
        self.executed_nodes.clear();
        self.node_errors.clear();
        self.cv_revision = 0;
        self.cv_results.clear();
        self.runtime = Some(RuntimeHandle::start(
            self.graph.clone(),
            self.overlay.clone(),
        ));
        self.overlay.set_enabled(true);
        self.status = "流程运行中".to_owned();
        self.watch_runtime(cx);
        cx.notify();
    }

    fn watch_runtime(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let mut seen_read_revision = 0;
            let mut seen_execution_revision = 0;
            loop {
                executor.timer(std::time::Duration::from_millis(50)).await;
                if crate::ui_dialog::is_open() {
                    continue;
                }
                let keep_watching = this
                    .update(cx, |this, cx| {
                        let Some(runtime) = this.runtime.as_ref() else {
                            return false;
                        };
                        if runtime.sync_cv_results(&mut this.cv_revision, &mut this.cv_results) {
                            cx.notify();
                        }
                        if runtime.is_running() {
                            let runtime_status = runtime.status();
                            if this.status != runtime_status {
                                this.status = runtime_status;
                                cx.notify();
                            }
                            let read_revision = runtime.read_revision();
                            if seen_read_revision != read_revision {
                                seen_read_revision = read_revision;
                                cx.notify();
                            }
                            let execution_revision = runtime.execution_revision();
                            if seen_execution_revision != execution_revision {
                                seen_execution_revision = execution_revision;
                                this.executed_nodes = runtime.executed_nodes();
                                this.node_errors = runtime.node_errors();
                                cx.notify();
                            }
                            return true;
                        }
                        let status = runtime.status();
                        this.executed_nodes = runtime.executed_nodes();
                        this.node_errors = runtime.node_errors();
                        this.runtime = None;
                        this.status = status;
                        this.overlay.set_enabled(false);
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

    fn ai_send(&mut self, cx: &mut Context<Self>) {
        if self.ai_thinking {
            self.ai_status = "正在等待 AI 回复…".to_owned();
            cx.notify();
            return;
        }
        let text = self.ai_prompt_input.read(cx).content().trim().to_owned();
        if text.is_empty() {
            return;
        }
        if !self.ai_settings.is_configured() {
            self.ai_settings_open = true;
            self.ai_sync_settings_inputs(cx);
            self.ai_status = "请先在 AI 设置里填写 Base URL、模型和 API Key".to_owned();
            cx.notify();
            return;
        }
        self.ai_prompt_input
            .update(cx, |input, cx| input.set_content_silent("", cx));
        let history = self.ai_messages.clone();
        self.ai_messages.push(ChatMessage::user(text.clone()));
        self.ai_scroll
            .scroll_to_item(self.ai_messages.len().saturating_sub(1));
        self.ai_pending = None;
        self.ai_thinking = true;
        self.ai_status = format!(
            "正在请求 {} · {}…",
            self.ai_settings.display_name(),
            self.ai_settings.model
        );
        self.ai_job = Some(ai::start_chat(
            self.ai_settings.clone(),
            history,
            text,
            self.graph.clone(),
            self.selected,
        ));
        self.ai_poll(cx);
        cx.notify();
    }

    fn ai_quick_prompt(&mut self, prompt: &str, cx: &mut Context<Self>) {
        self.ai_prompt_input.update(cx, |input, cx| {
            input.set_content_silent(prompt, cx);
        });
        self.ai_send(cx);
    }

    fn ai_poll(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            loop {
                executor.timer(std::time::Duration::from_millis(120)).await;
                if crate::ui_dialog::is_open() {
                    continue;
                }
                let keep_polling = this
                    .update(cx, |this, cx| {
                        let Some(job) = this.ai_job.as_ref() else {
                            return false;
                        };
                        let Some(result) = job.try_take() else {
                            return true;
                        };
                        this.ai_handle_result(result, cx);
                        false
                    })
                    .unwrap_or(false);
                if !keep_polling {
                    break;
                }
            }
        })
        .detach();
    }

    fn ai_handle_result(&mut self, result: Result<String, String>, cx: &mut Context<Self>) {
        self.ai_job = None;
        self.ai_thinking = false;
        let testing = std::mem::take(&mut self.ai_testing);
        match result {
            Ok(raw) => {
                if testing {
                    self.ai_status = format!("连接成功：{}", shorten_text(raw.trim(), 80));
                } else {
                    let reply = ai::parse_reply(&raw);
                    let text = if reply.text.trim().is_empty() {
                        raw.trim().to_owned()
                    } else {
                        reply.text
                    };
                    if !text.is_empty() {
                        self.ai_messages.push(ChatMessage::assistant(text));
                    }
                    if reply.actions.is_empty() {
                        self.ai_status = "回答完成".to_owned();
                    } else if self.ai_settings.auto_apply {
                        let (applied, errors) = self.apply_ai_actions(&reply.actions, cx);
                        self.ai_status = if errors.is_empty() {
                            format!("已自动应用 {applied} 项改动")
                        } else {
                            format!(
                                "已应用 {applied} 项，{} 项失败：{}",
                                errors.len(),
                                errors.join("；")
                            )
                        };
                    } else {
                        self.ai_status = format!(
                            "AI 返回 {} 项改动，确认后点击「应用改动」",
                            reply.actions.len()
                        );
                        self.ai_pending = Some(reply.actions);
                    }
                }
            }
            Err(error) => {
                if testing {
                    self.ai_status = format!("连接失败：{error}");
                } else {
                    self.ai_messages
                        .push(ChatMessage::assistant(format!("请求失败：{error}")));
                    self.ai_status = format!("请求失败：{error}");
                }
            }
        }
        self.ai_scroll
            .scroll_to_item(self.ai_messages.len().saturating_sub(1));
        cx.notify();
    }

    fn ai_apply_pending(&mut self, cx: &mut Context<Self>) {
        let Some(actions) = self.ai_pending.take() else {
            return;
        };
        let (applied, errors) = self.apply_ai_actions(&actions, cx);
        self.ai_status = if errors.is_empty() {
            format!("已应用 {applied} 项改动")
        } else {
            format!(
                "已应用 {applied} 项，{} 项失败：{}",
                errors.len(),
                errors.join("；")
            )
        };
        cx.notify();
    }

    /// 把 AI 指令应用到节点图，返回（成功数，错误列表）。
    fn apply_ai_actions(
        &mut self,
        actions: &[AiAction],
        cx: &mut Context<Self>,
    ) -> (usize, Vec<String>) {
        let clears = actions
            .iter()
            .any(|action| matches!(action, AiAction::Clear));
        let should_fit = actions.iter().any(|action| matches!(action, AiAction::Fit));
        let should_run = actions.iter().any(|action| matches!(action, AiAction::Run));
        let should_stop = actions
            .iter()
            .any(|action| matches!(action, AiAction::Stop));

        if clears {
            stop_runtime(&mut self.runtime);
            self.overlay.set_enabled(false);
            add_ai_note(&mut self.ai_messages, "已清空流程");
        }
        let result = ai::apply_actions_to_graph(&mut self.graph, actions);
        if let Some(id) = result.added.first().copied() {
            self.selected = Some(id);
            self.selected_nodes.clear();
            self.selected_nodes.insert(id);
            self.selected_edge = None;
        }
        self.overlay.update_graph(&self.graph);
        if should_fit {
            self.pending_initial_fit = true;
        }
        if should_stop {
            if self.runtime.take().is_some() {
                self.overlay.set_enabled(false);
                self.status = "流程已停止".to_owned();
            }
        } else if should_run && self.runtime.is_none() && self.graph.validate().is_ok() {
            self.toggle_runtime(cx);
        }
        cx.notify();
        (result.applied, result.errors)
    }

    fn ai_sync_settings_inputs(&mut self, cx: &mut Context<Self>) {
        self.ai_auto_apply = self.ai_settings.auto_apply;
        self.ai_provider_index = ai::provider_presets()
            .iter()
            .position(|preset| preset.id == self.ai_settings.provider_id)
            .unwrap_or(0);
        let updates = [
            (
                self.ai_base_input.clone(),
                self.ai_settings.base_url.clone(),
            ),
            (self.ai_key_input.clone(), self.ai_settings.api_key.clone()),
            (self.ai_model_input.clone(), self.ai_settings.model.clone()),
            (
                self.ai_system_input.clone(),
                self.ai_settings.system_prompt.clone(),
            ),
            (
                self.ai_temp_input.clone(),
                format!("{:.2}", self.ai_settings.temperature),
            ),
        ];
        for (input, text) in updates {
            input.update(cx, |input, cx| input.set_content_silent(text, cx));
        }
    }

    fn ai_settings_from_form(&self, cx: &mut Context<Self>) -> AiSettings {
        let mut settings = self.ai_settings.clone();
        if let Some(preset) = ai::provider_presets().get(self.ai_provider_index) {
            settings.provider_id = preset.id.to_owned();
            settings.protocol = preset.protocol;
        }
        settings.base_url = self.ai_base_input.read(cx).content().trim().to_owned();
        settings.api_key = self.ai_key_input.read(cx).content().trim().to_owned();
        settings.model = self.ai_model_input.read(cx).content().trim().to_owned();
        if let Ok(temperature) = self.ai_temp_input.read(cx).content().trim().parse::<f32>() {
            settings.temperature = temperature.clamp(0.0, 2.0);
        }
        settings.system_prompt = self.ai_system_input.read(cx).content().to_owned();
        settings.auto_apply = self.ai_auto_apply;
        settings
    }

    fn open_ai_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ai_settings_open = true;
        self.ai_sync_settings_inputs(cx);
        let focus_target = self.ai_base_input.clone();
        window.on_next_frame(move |window, cx| {
            focus_target.update(cx, |input, cx| {
                input.focus_handle(cx).focus(window, cx);
            });
        });
        cx.notify();
    }

    fn close_ai_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ai_settings_open = false;
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn save_ai_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let settings = self.ai_settings_from_form(cx);
        let saved = settings.save();
        self.ai_settings = settings;
        self.ai_settings_open = false;
        self.ai_status = match saved {
            Ok(()) => "AI 设置已保存".to_owned(),
            Err(error) => format!("AI 设置已应用，但保存失败：{error}"),
        };
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn select_ai_provider(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(preset) = ai::provider_presets().get(index).cloned() else {
            return;
        };
        self.ai_provider_index = index;
        self.ai_base_input.update(cx, |input, cx| {
            input.set_content_silent(preset.base_url.to_owned(), cx);
        });
        self.ai_model_input.update(cx, |input, cx| {
            input.set_content_silent(preset.model.to_owned(), cx);
        });
        self.ai_status = format!("已选择 {}（{}）", preset.name, preset.note);
        cx.notify();
    }

    fn ai_test_connection(&mut self, cx: &mut Context<Self>) {
        if self.ai_thinking {
            return;
        }
        let settings = self.ai_settings_from_form(cx);
        if !settings.is_configured() {
            self.ai_status = "请先填写 Base URL、模型和 API Key".to_owned();
            cx.notify();
            return;
        }
        self.ai_testing = true;
        self.ai_thinking = true;
        self.ai_status = format!("正在测试 {} · {}…", settings.display_name(), settings.model);
        self.ai_job = Some(ai::start_test(settings));
        self.ai_poll(cx);
        cx.notify();
    }

    fn toggle_ai_panel(&mut self, cx: &mut Context<Self>) {
        self.ai_panel_open = !self.ai_panel_open;
        cx.notify();
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.automation_choice.is_some() {
            return;
        }
        if let Some((workspace, _)) = &self.automation_image {
            workspace.update(cx, |workspace, cx| {
                workspace.handle_image_editor_key(event, window, cx)
            });
            cx.stop_propagation();
            return;
        }
        let key = event.keystroke.key.to_ascii_lowercase();
        let command = event.keystroke.modifiers.control || event.keystroke.modifiers.platform;
        if self.pointer_list.is_some() {
            if key == "escape" {
                self.close_pointer_layer(window, cx);
                cx.stop_propagation();
            }
            return;
        }
        if self.ai_settings_open {
            if key == "escape" {
                self.ai_settings_open = false;
                window.focus(&self.focus_handle, cx);
                cx.notify();
                cx.stop_propagation();
            }
            return;
        }
        if key == "f5" && !event.keystroke.modifiers.modified() {
            self.toggle_runtime(cx);
            cx.stop_propagation();
            return;
        }
        let canvas_focused = self.focus_handle.is_focused(window)
            && !self.palette_open
            && !self.process_picker_open
            && self.color_picker.is_none();
        if canvas_focused && key == "space" {
            self.space_held = true;
            return;
        }
        if command
            && !event.keystroke.modifiers.shift
            && !event.keystroke.modifiers.alt
            && canvas_focused
        {
            match key.as_str() {
                "e" => {
                    if let Some(id) = self.selected
                        && matches!(self.graph.node(id).map(|n| &n.kind), Some(NodeKind::KMAuto(kind)) if matches!(**kind, crate::kmauto::model::NodeKind::ImageEdit { .. }))
                    {
                        self.open_automation_image(id, window, cx);
                        cx.stop_propagation();
                    }
                    return;
                }
                "c" => {
                    self.copy_nodes(cx);
                    cx.stop_propagation();
                    return;
                }
                "v" => {
                    self.paste_nodes(window, cx);
                    cx.stop_propagation();
                    return;
                }
                "a" => {
                    self.selected_nodes = self.graph.nodes.iter().map(|n| n.id).collect();
                    self.selected = self.graph.nodes.first().map(|n| n.id);
                    self.selected_edge = None;
                    self.editing_field = None;
                    cx.notify();
                    cx.stop_propagation();
                    return;
                }
                _ => {}
            }
        }
        if command && key == "," {
            self.open_ai_settings(window, cx);
            cx.stop_propagation();
            return;
        }
        if command && key == "j" {
            self.toggle_ai_panel(cx);
            cx.stop_propagation();
            return;
        }
        if command && key == "s" {
            self.save_graph(window, cx).detach();
            cx.stop_propagation();
            return;
        }
        if command && key == "o" {
            self.open_graph(window, cx).detach();
            cx.stop_propagation();
            return;
        }
        if canvas_focused && command && key == "0" {
            self.fit_graph(self.canvas_size.0, self.canvas_size.1);
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if canvas_focused && (key == "delete" || key == "backspace") {
            self.delete_selected(cx);
            cx.stop_propagation();
            return;
        }
        if canvas_focused && key == "f" && !event.keystroke.modifiers.modified() {
            self.fit_graph(self.canvas_size.0, self.canvas_size.1);
            cx.notify();
            return;
        }
        if key == "escape" {
            if self.cancel_automation_field(window, cx) {
                cx.stop_propagation();
                return;
            }
            self.pending_connection = None;
            self.palette_open = false;
            self.color_picker = None;
            self.editing_field = None;
            self.drag = None;
            window.focus(&self.focus_handle, cx);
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
        if let Some(picker) = &mut self.color_picker {
            picker.left = picker
                .left
                .clamp(8.0, (width - PICKER_WIDTH - 8.0).max(8.0));
            picker.top = picker
                .top
                .clamp(8.0, (height - PICKER_HEIGHT - 8.0).max(8.0));
        }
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
                .position(|port| port.name.as_ref() == output)?;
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
                    .position(|port| port.name.as_ref() == input)?;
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
            .on_drop::<gpui::ExternalPaths>(cx.listener(
                |this, paths: &gpui::ExternalPaths, window, cx| {
                    if let Some(path) = crate::kmauto::ui::first_supported_image(paths.paths()) {
                        this.place_automation_image(path.clone(), false, window, cx);
                    }
                },
            ))
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(rgb(COLOR_BG))
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| {
                let pointer = this.canvas_position(event);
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
                        DragMode::ResizeCard { id, start, size } => {
                            if let Some(node) = this.graph.node_mut(id) {
                                match &mut node.kind {
                                    NodeKind::Group { width, height, .. } => {
                                        (*width, *height) =
                                            resized_group(size, start, pointer, this.zoom);
                                    }
                                    NodeKind::KMAuto(_) => {
                                        node.automation_size = Some((
                                            (size.0 + (pointer.0 - start.0) / this.zoom)
                                                .clamp(220., 720.),
                                            (size.1 + (pointer.1 - start.1) / this.zoom)
                                                .clamp(node_height(&node.kind), 1200.),
                                        ));
                                    }
                                    _ => {}
                                }
                            }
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
                        DragMode::ColorPicker { area } => {
                            this.picker_drag_update(area, pointer, cx);
                        }
                    }
                }
                if this.drag.is_some() || this.pending_connection.is_some() {
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    this.focus_editor(window, cx);
                    let pointer = this.canvas_position(event);
                    this.pointer = pointer;
                    this.pending_connection = None;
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
                    let pointer = this.canvas_position(event);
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
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    let pointer = this.canvas_position(event);
                    this.pointer = pointer;
                    this.pending_connection = None;
                    this.open_context_menu(pointer, window, cx);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, event: &gpui::MouseUpEvent, window, cx| {
                    this.pointer = this.canvas_position(event);
                    // 拖动期间暂停的缩略图需要在松开时重新计算。
                    if this.drag.is_some() {
                        cx.notify();
                    }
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
                            let node_right = node_left + node.width() * this.zoom;
                            let node_bottom = node_top + node.height() * this.zoom;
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
                    if this.palette_open {
                        return;
                    }
                    if let Some(target) = this.connection_target() {
                        this.complete_connection(target, cx);
                    } else if this.pending_connection.is_some()
                        && this.node_at_canvas_point(this.pointer).is_none()
                    {
                        this.open_context_menu(this.pointer, window, cx);
                        cx.notify();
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
                    let pointer = this.canvas_position(event);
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
            let node_width = node.width() * self.zoom;
            let node_height = node.height() * self.zoom;
            if left + node_width < -margin
                || left > width + margin
                || top + node_height < -margin
                || top > height + margin
            {
                continue;
            }
            visible_nodes.push((node, left, top, node_width, node_height));
        }
        visible_nodes.sort_by_key(|(node, ..)| !matches!(node.kind, NodeKind::Group { .. }));
        if self.drag.is_none() {
            self.automation_previews.update(&self.graph, visible_nodes.iter().filter_map(|(node, x, y, w, h)| {
                (self.automation_image.is_none()
                    && *x + *w >= 0. && *y + *h >= 0. && *x < width && *y < height
                    && matches!(&node.kind, NodeKind::KMAuto(kind) if automation::has_preview(kind)))
                    .then_some(node.id)
            }), cx);
        }
        for (node, left, top, node_width, node_height) in &visible_nodes {
            if matches!(node.kind, NodeKind::Group { .. }) {
                continue;
            }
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
            let has_error = self.node_errors.contains_key(&node.id);
            let executing = self.executed_nodes.contains(&node.id);
            if !matches!(node.kind, NodeKind::Group { .. })
                && (has_error || executing || self.selected_nodes.contains(&node.id))
            {
                let color = if has_error {
                    COLOR_ERROR
                } else if executing {
                    COLOR_RUNNING
                } else {
                    COLOR_ACCENT
                };
                canvas_layer = canvas_layer.child(
                    div()
                        .absolute()
                        .left(px(*left - 3.5))
                        .top(px(*top - 3.5))
                        .w(px(*node_width + 7.0))
                        .h(px(*node_height + 7.0))
                        .rounded(px(15.0))
                        .border_2()
                        .border_color(rgb(color).opacity(if has_error { 0.7 } else { 0.4 }))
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
            .when(self.color_picker.is_some(), |layer| {
                layer.child(self.render_color_picker(cx))
            })
            .when(self.palette_open, |layer| {
                layer.child(self.render_context_menu(cx))
            })
            .into_any_element()
    }

    fn render_node(&self, node: &Node, cx: &mut Context<Self>) -> AnyElement {
        if matches!(node.kind, NodeKind::Group { .. }) {
            return self.render_group_node(node, cx);
        }
        let id = node.id;
        let zoom = self.zoom;
        let left = self.pan_x + node.x * zoom;
        let top = self.pan_y + node.y * zoom;
        let width = node.width() * zoom;
        let height = node.height() * zoom;
        let selected = self.selected_nodes.contains(&id);
        let executing = self.executed_nodes.contains(&id);
        let has_error = self.node_errors.contains_key(&id);
        let border = if has_error {
            rgb(COLOR_ERROR)
        } else if executing {
            rgb(COLOR_RUNNING)
        } else if selected {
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
                            .find(|port| port.name.as_ref() == output)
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
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.focus_editor(window, cx);
                    this.handle_node_pointer_down(id, event, false, cx);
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
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            this.focus_editor(window, cx);
                            this.handle_node_pointer_down(id, event, true, cx);
                        }),
                    )
                    .child(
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
                                    this.select_node(id, cx);
                                    this.delete_selected(cx);
                                    cx.stop_propagation();
                                }),
                            ),
                    )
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
                .is_some_and(|target| target.0 == id && target.1 == port.name.as_ref());
            let compatible = pending_type.is_some_and(|kind| port.kind.accepts(kind));
            let incompatible = pending_type.is_some() && !compatible;
            let dot_size = (12.0 * zoom).clamp(8.0, 14.0);
            let hit_size = (NODE_PORT_ROW_HEIGHT * zoom).min(32.0);
            let input_name = port.name.to_string();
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
                                rgb(port.color())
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
                    .text_color(rgb(port.color()))
                    .child(port.label),
            );
        }

        for (index, port) in node.kind.outputs().into_iter().enumerate() {
            let y = NODE_HEADER_HEIGHT
                + NODE_DIVIDER_HEIGHT
                + NODE_PORT_ROW_HEIGHT * (index as f32 + 0.5);
            let output = port.name.clone();
            let dot_size = (12.0 * zoom).clamp(8.0, 14.0);
            let outer_size = dot_size + 4.0;
            let is_pending = self
                .pending_connection
                .as_ref()
                .is_some_and(|(source, pending)| *source == id && pending == output.as_ref());
            card =
                card.child(
                    div()
                        .id(format!("output-{id}-{output}"))
                        .absolute()
                        .left(px((node.width() - 18.0) * zoom - outer_size / 2.0))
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
                                rgb(port.color())
                            },
                        ))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                                this.pointer = this.canvas_position(event);
                                this.pending_connection = Some((id, output.to_string()));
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
                    .text_color(rgb(port.color()))
                    .child(port.label),
            );
        }

        if matches!(node.kind, NodeKind::KMAuto(_)) {
            let size = (node.width(), node.height());
            card = card.child(
                div()
                    .id(format!("km-resize-{id}"))
                    .absolute()
                    .right(px(3.))
                    .bottom(px(3.))
                    .size(px(12.))
                    .rounded(px(2.))
                    .bg(rgb(COLOR_BORDER))
                    .cursor(gpui::CursorStyle::ResizeUpLeftDownRight)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                            this.select_node(id, cx);
                            this.drag = Some(DragMode::ResizeCard {
                                id,
                                size,
                                start: this.canvas_position(event),
                            });
                            cx.stop_propagation();
                        }),
                    ),
            );
        }
        card.into_any_element()
    }

    fn render_group_node(&self, node: &Node, cx: &mut Context<Self>) -> AnyElement {
        let NodeKind::Group {
            title,
            width,
            height,
            color,
        } = &node.kind
        else {
            return div().into_any_element();
        };
        let id = node.id;
        let zoom = self.zoom;
        let left = self.pan_x + node.x * zoom;
        let top = self.pan_y + node.y * zoom;
        let group_width = *width * zoom;
        let group_height = *height * zoom;
        let selected = self.selected_nodes.contains(&id);
        let mut group = div()
            .id(format!("group-{id}"))
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(group_width))
            .h(px(group_height))
            .rounded(px(14.0))
            .border_2()
            .border_color(rgb(if selected {
                COLOR_ACCENT
            } else {
                color & 0xFF_FFFF
            }))
            .bg(rgb(color & 0xFF_FFFF).opacity(0.07))
            .overflow_hidden()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.focus_editor(window, cx);
                    // Let the canvas handle panning and wire selection through the group.
                    if this.space_held || this.edge_at(this.canvas_position(event)).is_some() {
                        return;
                    }
                    this.select_node(id, cx);
                    cx.stop_propagation();
                }),
            )
            .child(
                div()
                    .h(px(38.0 * zoom))
                    .px(px(12.0 * zoom))
                    .flex()
                    .items_center()
                    .gap(px(8.0 * zoom))
                    .bg(rgb(color & 0xFF_FFFF).opacity(0.16))
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            this.focus_editor(window, cx);
                            this.handle_node_pointer_down(id, event, true, cx);
                        }),
                    )
                    .child(
                        div()
                            .id(format!("group-close-{id}"))
                            .w(px(12.0 * zoom))
                            .h(px(12.0 * zoom))
                            .rounded_full()
                            .bg(rgb(0xE37676))
                            .flex_none()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    this.select_node(id, cx);
                                    this.delete_selected(cx);
                                    cx.stop_propagation();
                                }),
                            ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_size(px(13.0))
                            .text_color(rgb(color & 0xFF_FFFF))
                            .child(if title.trim().is_empty() {
                                "分组备注".to_owned()
                            } else {
                                title.clone()
                            }),
                    ),
            );
        if selected {
            group = group.child(
                div()
                    .absolute()
                    .left(px(10.0 * zoom))
                    .top(px(46.0 * zoom))
                    .w(px(280.0 * zoom))
                    .child(self.render_node_detail(node, true, cx)),
            );
        }
        let size = (*width, *height);
        group
            .child(
                div()
                    .id(format!("group-resize-{id}"))
                    .absolute()
                    .right(px(0.0))
                    .bottom(px(0.0))
                    .size(px(22.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor(gpui::CursorStyle::ResizeUpLeftDownRight)
                    .text_color(rgb(if selected {
                        COLOR_ACCENT
                    } else {
                        color & 0xFF_FFFF
                    }))
                    .text_size(px(16.0))
                    .child("◢")
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                            if this.space_held {
                                return;
                            }
                            this.select_node(id, cx);
                            this.drag = Some(DragMode::ResizeCard {
                                id,
                                start: this.canvas_position(event),
                                size,
                            });
                            cx.stop_propagation();
                        }),
                    ),
            )
            .into_any_element()
    }

    fn render_node_compact(&self, node: &Node, cx: &mut Context<Self>) -> AnyElement {
        if matches!(node.kind, NodeKind::Group { .. }) {
            return self.render_group_node(node, cx);
        }
        let id = node.id;
        let zoom = self.zoom;
        let left = self.pan_x + node.x * zoom;
        let top = self.pan_y + node.y * zoom;
        let width = node.width() * zoom;
        let height = node.height() * zoom;
        let selected = self.selected_nodes.contains(&id);
        let executing = self.executed_nodes.contains(&id);
        let has_error = self.node_errors.contains_key(&id);
        let border = if has_error {
            rgb(COLOR_ERROR)
        } else if executing {
            rgb(COLOR_RUNNING)
        } else if selected {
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
                            .find(|port| port.name.as_ref() == output)
                    })
                    .map(|port| port.kind)
            });
        let dot_size = (12.0 * zoom).clamp(8.0, 14.0);
        let inset = (18. * zoom + (dot_size + 4.) / 2. + 1.).max(9.);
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
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.focus_editor(window, cx);
                    this.handle_node_pointer_down(id, event, false, cx);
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
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                            this.focus_editor(window, cx);
                            this.handle_node_pointer_down(id, event, true, cx);
                        }),
                    )
                    .child(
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
                                    this.select_node(id, cx);
                                    this.delete_selected(cx);
                                    cx.stop_propagation();
                                }),
                            ),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .px(px(inset))
                    .overflow_hidden()
                    .child(
                        div()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_size(px((12.0 * zoom).clamp(8.0, 12.0)))
                            .line_height(px((13. * zoom).max(9.)))
                            .text_color(rgb(if has_error {
                                COLOR_ERROR
                            } else if selected {
                                COLOR_TEXT
                            } else {
                                0xD8E1EE
                            }))
                            .child(node.kind.title()),
                    ),
            );

        if let NodeKind::KMAuto(kind) = &node.kind {
            card = card.child(self.compact_automation(node, kind, inset));
        }
        for (index, port) in node.kind.inputs().into_iter().enumerate() {
            let y = NODE_HEADER_HEIGHT
                + NODE_DIVIDER_HEIGHT
                + NODE_PORT_ROW_HEIGHT * (index as f32 + 0.5);
            let target = connection_target
                .as_ref()
                .is_some_and(|target| target.0 == id && target.1 == port.name.as_ref());
            let compatible = pending_type.is_some_and(|kind| port.kind.accepts(kind));
            let incompatible = pending_type.is_some() && !compatible;
            let input_name = port.name.to_string();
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
                        rgb(port.color())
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
            let output = port.name.clone();
            let is_pending = self
                .pending_connection
                .as_ref()
                .is_some_and(|(source, pending)| *source == id && pending == output.as_ref());
            card = card.child(
                div()
                    .absolute()
                    .left(px((node.width() - 18.0) * zoom - (dot_size + 4.0) / 2.0))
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
                            this.pointer = this.canvas_position(event);
                            this.pending_connection = Some((id, output.to_string()));
                            this.status = format!("连接 {}", port.label);
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .child(div().w(px(dot_size)).h(px(dot_size)).rounded_full().bg(
                        if is_pending {
                            rgb(COLOR_ACCENT)
                        } else {
                            rgb(port.color())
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
            NodeKind::Loop { .. } => {
                detail = detail.child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(COLOR_MUTED))
                        .child("连接执行线后，后续节点会在运行期间持续循环刷新"),
                );
            }
            NodeKind::Process { name, .. } => {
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
            NodeKind::GameWindow => {
                detail = detail.child(
                    div()
                        .text_size(px(10.0))
                        .text_color(rgb(COLOR_MUTED))
                        .child("读取进程客户区的位置和尺寸"),
                );
            }
            NodeKind::ReadMemory {
                address,
                offsets,
                size: _,
                value_type,
                count: _,
            } => {
                detail = detail
                    .child(parameter_row("地址", &format!("0x{address:X}"), zoom))
                    .child(parameter_row("偏移", offsets, zoom))
                    .child(parameter_row("类型", value_type.label(), zoom));
            }
            NodeKind::WorldToScreen { width, height } => {
                detail = detail
                    .child(parameter_row("方框宽", &format!("{width:.0} px"), zoom))
                    .child(parameter_row("方框高", &format!("{height:.0} px"), zoom));
            }
            NodeKind::MatrixFinder { address, offsets } => {
                detail = detail
                    .child(parameter_row("地址", &format!("0x{address:X}"), zoom))
                    .child(parameter_row("偏移", offsets, zoom))
                    .child(
                        div()
                            .text_size(px(10.0))
                            .text_color(rgb(COLOR_MUTED))
                            .child("输入进程句柄和自身坐标后查找矩阵"),
                    );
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
            NodeKind::Group {
                title,
                width,
                height,
                color,
            } => {
                detail = detail
                    .child(parameter_row("分组", title, zoom))
                    .child(parameter_row(
                        "尺寸",
                        &format!("{width:.0} × {height:.0}"),
                        zoom,
                    ))
                    .child(parameter_row(
                        "颜色",
                        &format!("#{:06X}", color & 0xFF_FFFF),
                        zoom,
                    ));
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
            _ => {}
        }

        detail.into_any_element()
    }

    fn render_node_detail(&self, node: &Node, active: bool, cx: &mut Context<Self>) -> AnyElement {
        let zoom = self.zoom;
        let detail_node_id = node.id;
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

        if let Some(error) = self.node_errors.get(&node.id) {
            detail = detail.child(
                div()
                    .w_full()
                    .p(px(6.0 * zoom))
                    .rounded(px(5.0))
                    .border_1()
                    .border_color(rgb(COLOR_ERROR))
                    .bg(rgb(COLOR_ERROR).opacity(0.16))
                    .text_size(px((10.0 * zoom).clamp(8.0, 10.0)))
                    .text_color(rgb(COLOR_ERROR))
                    .child(format!("错误：{error}")),
            );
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
            NodeKind::Loop { outputs } => {
                detail = detail.child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(COLOR_MUTED))
                        .child(format!("循环控制节点 · {outputs} 个兼容输出")),
                );
            }
            NodeKind::FlowDispatch { outputs } => {
                detail = detail
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(COLOR_MUTED))
                            .child("按输出 1、2、3…从上到下依次执行"),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(6.0))
                            .child(
                                button(
                                    format!("flow-dispatch-add-{}", node.id),
                                    format!("添加输出 · {outputs}"),
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.add_flow_dispatch_output(detail_node_id, cx);
                                        cx.stop_propagation();
                                    },
                                )),
                            )
                            .child(
                                button(format!("flow-dispatch-remove-{}", node.id), "减少输出")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.remove_flow_dispatch_output(detail_node_id, cx);
                                        cx.stop_propagation();
                                    })),
                            ),
                    );
            }
            NodeKind::ResultDispatch { outputs } => {
                detail = detail
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(COLOR_MUTED))
                            .child("把同一个结果分发到多个数值输出"),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(6.0))
                            .child(
                                button(
                                    format!("result-dispatch-add-{}", node.id),
                                    format!("添加结果 · {outputs}"),
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.add_result_dispatch_output(detail_node_id, cx);
                                        cx.stop_propagation();
                                    },
                                )),
                            )
                            .child(
                                button(format!("result-dispatch-remove-{}", node.id), "减少结果")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.remove_result_dispatch_output(detail_node_id, cx);
                                        cx.stop_propagation();
                                    })),
                            ),
                    );
            }
            NodeKind::Constant {
                value_type,
                value,
                count,
            } => {
                detail = detail
                    .child(self.value_type_grid(
                        node.id,
                        *value_type,
                        None,
                        ValueTypeTarget::Constant,
                        cx,
                    ))
                    .child(self.slider_field_row(
                        node,
                        NodeField::ConstantCount,
                        "数量",
                        *count as f32,
                        1.0,
                        16.0,
                        &format!("{count}"),
                        cx,
                    ))
                    .child(self.text_field_row(
                        node.id,
                        NodeField::ConstantValue,
                        "固定值",
                        value,
                        cx,
                    ))
                    .child(
                        div()
                            .text_size(px(9.0 * zoom))
                            .text_color(rgb(COLOR_MUTED))
                            .child("值可用逗号分隔；少于数量时重复第一个值"),
                    );
            }
            NodeKind::Process { name, .. } => {
                detail = detail
                    .child(self.text_field_row(node.id, NodeField::ProcessName, "进程名", name, cx))
                    .child(
                        button(format!("process-picker-{}", node.id), "打开进程列表").on_click(
                            cx.listener(move |this, _, window, cx| {
                                this.open_process_picker(detail_node_id, window, cx);
                            }),
                        ),
                    )
                    .child(
                        div()
                            .text_size(px(10.0))
                            .text_color(rgb(COLOR_MUTED))
                            .child("查找进程并输出句柄"),
                    );
            }
            NodeKind::HandleDispatch { outputs } => {
                detail = detail
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(COLOR_MUTED))
                            .child("把输入句柄分发到多个句柄输出"),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(6.0))
                            .child(
                                button(
                                    format!("handle-dispatch-add-{}", node.id),
                                    format!("添加句柄 · {outputs}"),
                                )
                                .on_click(cx.listener(
                                    move |this, _, _, cx| {
                                        this.add_handle_dispatch_output(detail_node_id, cx);
                                        cx.stop_propagation();
                                    },
                                )),
                            )
                            .child(
                                button(format!("handle-dispatch-remove-{}", node.id), "减少句柄")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.remove_handle_dispatch_output(detail_node_id, cx);
                                        cx.stop_propagation();
                                    })),
                            ),
                    );
            }
            NodeKind::BaseFinder { settings } => {
                detail = detail.child(self.base_finder_controls(node.id, settings, cx));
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
            NodeKind::GameWindow => {
                detail = detail.child(
                    div()
                        .text_size(px(10.0))
                        .text_color(rgb(COLOR_MUTED))
                        .child("读取进程客户区的位置和尺寸"),
                );
            }
            NodeKind::ReadMemory {
                address,
                offsets,
                size: _,
                value_type,
                count,
            } => {
                let live_bytes = self
                    .runtime
                    .as_ref()
                    .and_then(|runtime| runtime.read_bytes(node.id));
                let sequence = (*count > 1).then(|| {
                    let mut values = div().w_full().flex().flex_wrap().gap(px(3.0 * zoom));
                    for index in 0..*count as usize {
                        let value = live_bytes
                            .as_deref()
                            .map(|bytes| value_type.preview_at(bytes, index))
                            .unwrap_or_else(|| "—".to_owned());
                        values = values.child(
                            div()
                                .px(px(4.0 * zoom))
                                .py(px(2.0 * zoom))
                                .rounded(px(3.0))
                                .bg(rgb(COLOR_BG))
                                .text_size(px((9.0 * zoom).clamp(7.0, 9.0)))
                                .text_color(rgb(COLOR_TEXT))
                                .child(format!("#{index} {value}")),
                        );
                    }
                    values.into_any_element()
                });
                detail = detail
                    .child(self.address_field_row(
                        node.id,
                        NodeField::ReadAddress,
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
                        NodeField::ReadCount,
                        "数量",
                        *count as f32,
                        1.0,
                        16.0,
                        &format!("{count} 个"),
                        cx,
                    ))
                    .child(self.value_type_grid(
                        node.id,
                        *value_type,
                        live_bytes.as_deref(),
                        ValueTypeTarget::Read,
                        cx,
                    ));
                if let Some(sequence) = sequence {
                    detail = detail.child(sequence);
                }
                detail = detail.child(
                    div()
                        .text_size(px(9.0))
                        .text_color(rgb(COLOR_MUTED))
                        .child("句柄输入直读绝对地址；数量按当前类型读取连续值"),
                );
            }
            NodeKind::WorldToScreen { width, height } => {
                detail = detail
                    .child(self.slider_field_row(
                        node,
                        NodeField::WorldBoxWidth,
                        "方框宽",
                        *width,
                        1.0,
                        500.0,
                        &format!("{width:.0} px"),
                        cx,
                    ))
                    .child(self.slider_field_row(
                        node,
                        NodeField::WorldBoxHeight,
                        "方框高",
                        *height,
                        1.0,
                        500.0,
                        &format!("{height:.0} px"),
                        cx,
                    ))
                    .child(
                        div()
                            .text_size(px(9.0))
                            .text_color(rgb(COLOR_MUTED))
                            .child("相机矩阵从“相机矩阵查找”节点连接"),
                    );
            }
            NodeKind::MatrixFinder { address, offsets } => {
                detail = detail
                    .child(self.address_field_row(
                        node.id,
                        NodeField::MatrixAddress,
                        &format!("0x{address:X}"),
                        cx,
                    ))
                    .child(self.text_field_row(
                        node.id,
                        NodeField::MatrixOffsets,
                        "偏移",
                        offsets,
                        cx,
                    ))
                    .child(self.matrix_finder_controls(node, cx))
                    .child(self.matrix_finder_result_view(node, active));
            }
            NodeKind::SelfFinder { address, offsets } => {
                detail = detail
                    .child(self.address_field_row(
                        node.id,
                        NodeField::SelfAddress,
                        &format!("0x{address:X}"),
                        cx,
                    ))
                    .child(self.text_field_row(
                        node.id,
                        NodeField::SelfOffsets,
                        "偏移",
                        offsets,
                        cx,
                    ))
                    .child(self.self_finder_controls(node, cx))
                    .child(self.target_finder_result_view(node, active));
            }
            NodeKind::TargetFinder {
                address,
                offsets,
                center_range,
                ..
            } => {
                detail = detail
                    .child(self.address_field_row(
                        node.id,
                        NodeField::TargetAddress,
                        &format!("0x{address:X}"),
                        cx,
                    ))
                    .child(self.text_field_row(
                        node.id,
                        NodeField::TargetOffsets,
                        "偏移",
                        offsets,
                        cx,
                    ))
                    .child(self.slider_field_row(
                        node,
                        NodeField::TargetCenterRange,
                        "中心 ±",
                        *center_range,
                        0.5,
                        10_000.0,
                        &format!("{center_range:.1}"),
                        cx,
                    ))
                    .child(self.target_finder_controls(node, cx))
                    .child(self.target_finder_result_view(node, active));
            }
            NodeKind::WriteMemory {
                address,
                offsets,
                value_type,
                value,
            } => {
                detail = detail
                    .child(self.address_field_row(
                        node.id,
                        NodeField::WriteAddress,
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
                    .child(self.value_type_grid(
                        node.id,
                        *value_type,
                        None,
                        ValueTypeTarget::Write,
                        cx,
                    ))
                    .child(self.text_field_row(node.id, NodeField::WriteValue, "写入值", value, cx))
                    .child(
                        div()
                            .text_size(px(9.0))
                            .text_color(rgb(COLOR_MUTED))
                            .child("句柄输入直写绝对地址；地址输入用于模块基址加偏移链"),
                    );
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
            NodeKind::FillRect {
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
                    .child(self.color_field_row(node, *color, ColorTarget::FillRect, cx));
            }
            NodeKind::LineOverlay {
                x1,
                y1,
                x2,
                y2,
                thickness,
                color,
            } => {
                detail = detail
                    .child(self.slider_field_row(
                        node,
                        NodeField::LineX1,
                        "X1",
                        *x1,
                        0.0,
                        100.0,
                        &format!("{x1:.0}%"),
                        cx,
                    ))
                    .child(self.slider_field_row(
                        node,
                        NodeField::LineY1,
                        "Y1",
                        *y1,
                        0.0,
                        100.0,
                        &format!("{y1:.0}%"),
                        cx,
                    ))
                    .child(self.slider_field_row(
                        node,
                        NodeField::LineX2,
                        "X2",
                        *x2,
                        0.0,
                        100.0,
                        &format!("{x2:.0}%"),
                        cx,
                    ))
                    .child(self.slider_field_row(
                        node,
                        NodeField::LineY2,
                        "Y2",
                        *y2,
                        0.0,
                        100.0,
                        &format!("{y2:.0}%"),
                        cx,
                    ))
                    .child(self.slider_field_row(
                        node,
                        NodeField::LineThickness,
                        "粗细",
                        *thickness,
                        0.5,
                        24.0,
                        &format!("{thickness:.1} px"),
                        cx,
                    ))
                    .child(self.color_field_row(node, *color, ColorTarget::Line, cx));
            }
            NodeKind::CurveOverlay {
                points,
                thickness,
                color,
            } => {
                detail = detail
                    .child(self.text_field_row(node.id, NodeField::CurvePoints, "点列", points, cx))
                    .child(
                        div()
                            .text_size(px(9.0))
                            .text_color(rgb(COLOR_MUTED))
                            .child("格式：x1,y1;x2,y2;…（百分比坐标）"),
                    )
                    .child(self.slider_field_row(
                        node,
                        NodeField::LineThickness,
                        "粗细",
                        *thickness,
                        0.5,
                        24.0,
                        &format!("{thickness:.1} px"),
                        cx,
                    ))
                    .child(self.color_field_row(node, *color, ColorTarget::Curve, cx));
            }
            NodeKind::CircleOverlay {
                x,
                y,
                radius,
                filled,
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
                        NodeField::CircleRadius,
                        "半径",
                        *radius,
                        0.5,
                        100.0,
                        &format!("{radius:.0}%"),
                        cx,
                    ))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(6.0 * zoom))
                            .child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(rgb(COLOR_MUTED))
                                    .child("实心填充"),
                            )
                            .child(
                                div()
                                    .id(format!("circle-filled-{}", node.id))
                                    .px(px(8.0 * zoom))
                                    .py(px(3.0 * zoom))
                                    .rounded(px(4.0))
                                    .bg(rgb(COLOR_BG))
                                    .text_size(px(10.0))
                                    .text_color(rgb(if *filled {
                                        COLOR_ACCENT
                                    } else {
                                        COLOR_MUTED
                                    }))
                                    .cursor_pointer()
                                    .child(if *filled { "开" } else { "关" })
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _, _, cx| {
                                            this.toggle_circle_filled(detail_node_id, cx);
                                            cx.stop_propagation();
                                        }),
                                    ),
                            ),
                    )
                    .child(self.color_field_row(node, *color, ColorTarget::Circle, cx));
            }
            NodeKind::TextOverlay {
                x,
                y,
                size,
                text,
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
                        NodeField::TextSize,
                        "字号",
                        *size,
                        6.0,
                        200.0,
                        &format!("{size:.0} px"),
                        cx,
                    ))
                    .child(self.text_field_row(node.id, NodeField::TextContent, "文字", text, cx))
                    .child(self.color_field_row(node, *color, ColorTarget::Text, cx));
            }
            NodeKind::ImageOverlay {
                x,
                y,
                width,
                height,
                path,
                alpha,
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
                    .child(self.text_field_row(node.id, NodeField::ImagePath, "路径", path, cx))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0 * zoom))
                            .child(
                                div()
                                    .id(format!("choose-image-{}", node.id))
                                    .flex_1()
                                    .h(px(22.0 * zoom))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(4.0))
                                    .bg(rgb(COLOR_BG))
                                    .text_size(px(10.0))
                                    .text_color(rgb(COLOR_ACCENT))
                                    .cursor_pointer()
                                    .child("选择图片…")
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _, window, cx| {
                                            this.choose_image_path(detail_node_id, window, cx);
                                            cx.stop_propagation();
                                        }),
                                    ),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_size(px(9.0))
                                    .text_color(rgb(COLOR_MUTED))
                                    .child(format!("不透明度 {alpha:.0}%")),
                            ),
                    )
                    .child(self.slider_field_row(
                        node,
                        NodeField::ImageAlpha,
                        "透明度",
                        *alpha,
                        0.0,
                        100.0,
                        &format!("{alpha:.0}%"),
                        cx,
                    ));
            }
            NodeKind::KMAuto(kind) => {
                detail = detail.child(self.automation_detail(node, kind, cx));
            }
            NodeKind::Group { title, color, .. } => {
                detail = detail
                    .child(self.text_field_row(node.id, NodeField::GroupTitle, "分组", title, cx))
                    .child(self.color_field_row(node, *color, ColorTarget::Group, cx));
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

    fn address_field_row(
        &self,
        id: u64,
        field: NodeField,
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
                .id(format!("field-{id}-{field:?}"))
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
            .gap(px(4.0 * zoom))
            .child(
                div()
                    .flex_none()
                    .text_size(px(10.0))
                    .text_color(rgb(COLOR_MUTED))
                    .child(if self.graph.locator_for(id).is_some() {
                        if matches!(field, NodeField::ReadAddress | NodeField::WriteAddress) {
                            "相对偏移"
                        } else {
                            "原地址"
                        }
                    } else {
                        "地址"
                    }),
            )
            .child(self.address_step_button(id, -1, "◀", cx))
            .child(value_element)
            .child(self.address_step_button(id, 1, "▶", cx))
            .into_any_element()
    }

    fn address_step_button(
        &self,
        id: u64,
        direction: i32,
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let zoom = self.zoom;
        div()
            .id(format!("address-step-{id}-{direction}"))
            .w(px((20.0 * zoom).max(14.0)))
            .h(px((20.0 * zoom).max(14.0)))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(4.0))
            .border_1()
            .border_color(rgb(COLOR_BORDER))
            .bg(rgb(COLOR_BG))
            .text_size(px((10.0 * zoom).clamp(7.0, 10.0)))
            .text_color(rgb(COLOR_TEXT))
            .cursor_pointer()
            .child(label)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    this.shift_address(id, direction, cx);
                    cx.stop_propagation();
                }),
            )
            .into_any_element()
    }

    fn shift_address(&mut self, id: u64, direction: i32, cx: &mut Context<Self>) {
        let Some(node) = self.graph.node_mut(id) else {
            return;
        };
        let (address, value_type) = match &mut node.kind {
            NodeKind::ReadMemory {
                address,
                value_type,
                ..
            }
            | NodeKind::WriteMemory {
                address,
                value_type,
                ..
            } => (address, *value_type),
            _ => return,
        };
        let step = value_type.element_size() as u64;
        *address = shift_address_value(*address, step, direction);
        let next = *address;
        self.status = format!("地址已移动到 0x{next:X}");
        self.sync_runtime_graph();
        cx.notify();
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
                .id(format!("field-{id}-{field:?}"))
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
        let track_width = (node.width() - 24.0) * zoom;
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
                    .id(format!("slider-{id}-{field:?}"))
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
                            let pointer = this.canvas_position(event);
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

    fn value_type_grid(
        &self,
        id: u64,
        selected_type: ValueType,
        bytes: Option<&[u8]>,
        target: ValueTypeTarget,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let zoom = self.zoom;
        let gap = 4.0 * zoom;
        let cell_width = ((NODE_WIDTH - 24.0) * zoom - gap * 3.0) / 4.0;
        let mut grid = div().w_full().flex().flex_wrap().gap(px(gap));

        for value_type in ValueType::ALL {
            let selected = value_type == selected_type;
            let mut cell = div()
                .w(px(cell_width.max(8.0)))
                .flex()
                .flex_col()
                .gap(px(2.0 * zoom))
                .child(
                    div()
                        .id(format!(
                            "{}-type-{id}-{}",
                            target.id_prefix(),
                            value_type.label()
                        ))
                        .announce(A11y::new(Role::Button).name(value_type.label()).focusable())
                        .h(px(24.0 * zoom))
                        .flex()
                        .items_center()
                        .px(px(5.0 * zoom))
                        .rounded(px(3.0))
                        .border_1()
                        .border_color(rgb(if selected { COLOR_ACCENT } else { COLOR_BORDER }))
                        .bg(if selected {
                            rgb(COLOR_ACCENT).opacity(0.14)
                        } else {
                            rgb(COLOR_BG)
                        })
                        .text_size(px((10.0 * zoom).clamp(7.0, 10.0)))
                        .text_color(rgb(if selected { COLOR_ACCENT } else { COLOR_TEXT }))
                        .cursor_pointer()
                        .child(value_type.label())
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                this.select_value_type(id, value_type, target, cx);
                                cx.stop_propagation();
                            }),
                        ),
                );
            if let Some(bytes) = bytes {
                cell = cell.child(
                    div()
                        .h(px(16.0 * zoom))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_size(px((9.0 * zoom).clamp(7.0, 9.0)))
                        .text_color(rgb(if selected { COLOR_ACCENT } else { COLOR_MUTED }))
                        .child(value_type.preview(bytes)),
                );
            }
            grid = grid.child(cell);
        }

        grid.into_any_element()
    }

    fn select_value_type(
        &mut self,
        id: u64,
        next: ValueType,
        target: ValueTypeTarget,
        cx: &mut Context<Self>,
    ) {
        if let Some(node) = self.graph.node_mut(id) {
            let value_type = match (&mut node.kind, target) {
                (NodeKind::ReadMemory { value_type, .. }, ValueTypeTarget::Read) => value_type,
                (NodeKind::WriteMemory { value_type, .. }, ValueTypeTarget::Write) => value_type,
                (NodeKind::Constant { value_type, .. }, ValueTypeTarget::Constant) => value_type,
                _ => return,
            };
            if *value_type != next {
                *value_type = next;
                self.status = format!("{}类型已切换为 {}", target.label(), next.label());
                self.sync_runtime_graph();
            }
            cx.notify();
        }
    }

    fn open_process_picker(&mut self, node_id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if !self
            .graph
            .node(node_id)
            .is_some_and(|node| matches!(node.kind, NodeKind::Process { .. }))
        {
            return;
        }
        self.process_picker_node = Some(node_id);
        self.process_picker_open = true;
        self.refresh_process_picker(cx);
        self.process_picker_search
            .update(cx, |input, cx| input.set_content_silent("", cx));
        let search_input = self.process_picker_search.clone();
        window.on_next_frame(move |window, cx| {
            search_input.update(cx, |input, cx| {
                input.focus_handle(cx).focus(window, cx);
            });
        });
        cx.notify();
    }

    fn close_process_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.process_picker_open = false;
        self.process_picker_node = None;
        self.process_picker_generation = self.process_picker_generation.wrapping_add(1);
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn refresh_process_picker(&mut self, cx: &mut Context<Self>) {
        self.process_picker_generation = self.process_picker_generation.wrapping_add(1);
        let generation = self.process_picker_generation;
        let node_id = self.process_picker_node;
        let task = cx
            .background_executor()
            .spawn(async move { crate::hack::list_processes() });
        cx.spawn(async move |this, cx| {
            let processes = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.process_picker_generation != generation
                    || !this.process_picker_open
                    || this.process_picker_node != node_id
                    || !node_id.is_some_and(|id| {
                        this.graph
                            .node(id)
                            .is_some_and(|node| matches!(node.kind, NodeKind::Process { .. }))
                    })
                {
                    return;
                }
                this.process_picker_processes = processes
                    .into_iter()
                    .map(|process| ProcessPickerEntry {
                        pid: process.pid,
                        search_pid: process.pid.to_string(),
                        search_name: process.name.to_ascii_lowercase(),
                        name: process.name,
                        icon: process.icon.as_ref().and_then(process_icon_to_render_image),
                    })
                    .collect();
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn add_flow_dispatch_output(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(node) = self.graph.node_mut(id) else {
            return;
        };
        let NodeKind::FlowDispatch { outputs } = &mut node.kind else {
            return;
        };
        *outputs = outputs.saturating_add(1);
        self.status = format!("流程分发输出已增加到 {}", *outputs);
        self.sync_runtime_graph();
        cx.notify();
    }

    fn add_handle_dispatch_output(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(node) = self.graph.node_mut(id) else {
            return;
        };
        let NodeKind::HandleDispatch { outputs } = &mut node.kind else {
            return;
        };
        *outputs = outputs.saturating_add(1);
        self.status = format!("句柄分发输出已增加到 {}", *outputs);
        self.sync_runtime_graph();
        cx.notify();
    }

    fn add_result_dispatch_output(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(node) = self.graph.node_mut(id) else {
            return;
        };
        let NodeKind::ResultDispatch { outputs } = &mut node.kind else {
            return;
        };
        *outputs = outputs.saturating_add(1);
        self.status = format!("结果分发输出已增加到 {}", *outputs);
        self.sync_runtime_graph();
        cx.notify();
    }

    fn remove_flow_dispatch_output(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(outputs) = self.graph.node(id).and_then(|node| match node.kind {
            NodeKind::FlowDispatch { outputs } => Some(outputs),
            _ => None,
        }) else {
            return;
        };
        if outputs <= 1 {
            self.status = "流程分发至少保留 1 个输出".to_owned();
            cx.notify();
            return;
        }
        let last_output = if outputs == 2 {
            "next_2".to_owned()
        } else {
            format!("next_{outputs}")
        };
        if self
            .graph
            .edges
            .iter()
            .any(|edge| edge.from == id && edge.output == last_output)
        {
            self.status = "最后一个输出仍有连线，请先删除该连线".to_owned();
            cx.notify();
            return;
        }
        let Some(NodeKind::FlowDispatch { outputs: count }) =
            self.graph.node_mut(id).map(|node| &mut node.kind)
        else {
            return;
        };
        *count -= 1;
        let remaining = *count;
        if self
            .pending_connection
            .as_ref()
            .is_some_and(|(from, output)| *from == id && output == &last_output)
        {
            self.pending_connection = None;
        }
        self.status = format!("流程分发输出已减少到 {remaining}");
        self.sync_runtime_graph();
        cx.notify();
    }

    fn remove_handle_dispatch_output(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(outputs) = self.graph.node(id).and_then(|node| match node.kind {
            NodeKind::HandleDispatch { outputs } => Some(outputs),
            _ => None,
        }) else {
            return;
        };
        if outputs <= 1 {
            self.status = "句柄分发至少保留 1 个输出".to_owned();
            cx.notify();
            return;
        }
        let last_output = if outputs == 2 {
            "process_2".to_owned()
        } else {
            format!("process_{outputs}")
        };
        if self
            .graph
            .edges
            .iter()
            .any(|edge| edge.from == id && edge.output == last_output)
        {
            self.status = "最后一个句柄输出仍有连线，请先删除该连线".to_owned();
            cx.notify();
            return;
        }
        let Some(NodeKind::HandleDispatch { outputs: count }) =
            self.graph.node_mut(id).map(|node| &mut node.kind)
        else {
            return;
        };
        *count -= 1;
        let remaining = *count;
        if self
            .pending_connection
            .as_ref()
            .is_some_and(|(from, output)| *from == id && output == &last_output)
        {
            self.pending_connection = None;
        }
        self.status = format!("句柄分发输出已减少到 {remaining}");
        self.sync_runtime_graph();
        cx.notify();
    }

    fn remove_result_dispatch_output(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(outputs) = self.graph.node(id).and_then(|node| match node.kind {
            NodeKind::ResultDispatch { outputs } => Some(outputs),
            _ => None,
        }) else {
            return;
        };
        if outputs <= 1 {
            self.status = "结果分发至少保留 1 个输出".to_owned();
            cx.notify();
            return;
        }
        let last_output = format!("result_{outputs}");
        if self
            .graph
            .edges
            .iter()
            .any(|edge| edge.from == id && edge.output == last_output)
        {
            self.status = "最后一个结果输出仍有连线，请先删除该连线".to_owned();
            cx.notify();
            return;
        }
        let Some(NodeKind::ResultDispatch { outputs: count }) =
            self.graph.node_mut(id).map(|node| &mut node.kind)
        else {
            return;
        };
        *count -= 1;
        let remaining = *count;
        if self
            .pending_connection
            .as_ref()
            .is_some_and(|(from, output)| *from == id && output == &last_output)
        {
            self.pending_connection = None;
        }
        self.status = format!("结果分发输出已减少到 {remaining}");
        self.sync_runtime_graph();
        cx.notify();
    }

    fn input_node(&self, node_id: u64, input: &str) -> Option<u64> {
        self.graph
            .edges
            .iter()
            .find(|edge| edge.to == node_id && edge.input == input)
            .map(|edge| edge.from)
    }

    fn read_camera_position(&self, source_node: u64, pid: u32) -> Result<[f32; 3], String> {
        let source = resolve_value_source(&self.graph, source_node)?;
        if !self.graph.node(source).is_some_and(|node| {
            matches!(
                node.kind,
                NodeKind::ReadMemory { .. } | NodeKind::SelfFinder { .. }
            )
        }) {
            return Err("自身坐标必须来自读取内存链或找自身坐标节点，可经过结果分发".to_owned());
        }
        let (address, offsets) = self.memory_read_spec(source, pid, 3)?;
        let handle = TargetProcessHandle::open(pid)?;
        let position = read_chain_f32_values(handle.raw(), address, &offsets, 3)?;
        let position =
            <[f32; 3]>::try_from(position).map_err(|_| "自身坐标读取不完整".to_owned())?;
        if !position.iter().all(|value| value.is_finite()) {
            return Err("自身坐标不是有效浮点数".to_owned());
        }
        Ok(position)
    }

    fn memory_read_spec(
        &self,
        source_node: u64,
        pid: u32,
        minimum_f32_count: u32,
    ) -> Result<(usize, Vec<usize>), String> {
        let source_node = resolve_value_source(&self.graph, source_node)?;
        let Some(node) = self.graph.node(source_node) else {
            return Err("数据源节点不存在".to_owned());
        };
        let (address, offsets, value_type, count) = match &node.kind {
            NodeKind::ReadMemory {
                address,
                offsets,
                value_type,
                count,
                ..
            } => (*address, offsets, *value_type, *count),
            NodeKind::MatrixFinder { address, offsets } => (*address, offsets, ValueType::F32, 16),
            NodeKind::SelfFinder { address, offsets }
            | NodeKind::TargetFinder {
                address, offsets, ..
            } => (*address, offsets, ValueType::F32, 3),
            _ => {
                return Err("数据源必须是内存读取或坐标、矩阵查找工具，可经过结果分发".to_owned());
            }
        };
        if value_type != ValueType::F32 || count < minimum_f32_count {
            return Err(format!(
                "数据源必须使用 f32，数量至少为 {minimum_f32_count}"
            ));
        }
        if let Some(settings) = self.graph.locator_for(source_node) {
            let name = self
                .graph
                .process_name(source_node)
                .ok_or("找基址未连接进程")?;
            if crate::hack::find_pid_by_name(name) != Some(pid) {
                return Err("定位地址与当前工具的进程不一致".into());
            }
            let (mut root, mut chain) = settings.applied_path(name)?.read_spec(pid)?;
            if matches!(node.kind, NodeKind::ReadMemory { .. }) {
                let tail = chain.last_mut().unwrap_or(&mut root);
                *tail = tail
                    .checked_add(usize::try_from(address).map_err(|_| "地址超出范围")?)
                    .ok_or("地址溢出")?;
                chain.extend(parse_memory_offsets(offsets)?);
            }
            return Ok((root, chain));
        }
        let base = if self.input_node(source_node, "handle").is_some() {
            0
        } else if let Some(base_node) = self.input_node(source_node, "base") {
            match self.graph.node(base_node).map(|node| &node.kind) {
                Some(NodeKind::Module { module }) => {
                    crate::hack::get_module_base_address(pid, module)
                        .ok_or_else(|| format!("进程 {pid} 中未找到模块 {module}"))?
                }
                _ => 0,
            }
        } else {
            0
        };
        let address = usize::try_from(address).map_err(|_| "地址超出当前架构范围")?;
        Ok((base.saturating_add(address), parse_memory_offsets(offsets)?))
    }

    fn matrix_finder_controls(&self, node: &Node, cx: &mut Context<Self>) -> AnyElement {
        let node_id = node.id;
        let mut controls = div().flex().flex_col().gap(px(5.0)).child(
            button(
                format!("matrix-autofind-{}", node.id),
                if let Some(job) = self.matrix_job.as_ref() {
                    match job.stage {
                        MatrixJobStage::Prepare => "等待下一步开始扫描…",
                        MatrixJobStage::Manual => "等待手动筛选：+变化 / -未变化",
                        MatrixJobStage::Validate => "逐象限验证 · 下一步确认…",
                    }
                } else if let Some(state) = self.matrix_calibration.as_ref() {
                    if state.preview_ready {
                        "重新查找"
                    } else if state.quad_validation_started {
                        "正在四角验证…"
                    } else {
                        "等待移动后进入下一步"
                    }
                } else {
                    "自动筛选地址"
                },
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.start_matrix_lookup(node_id, cx);
                cx.stop_propagation();
            })),
        );
        if self.matrix_job.is_some()
            || self
                .matrix_calibration
                .as_ref()
                .is_some_and(|state| !state.preview_ready)
        {
            controls = controls.child(
                button(format!("matrix-stop-{}", node.id), "停止查找").on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.stop_matrix_lookup(cx);
                        cx.stop_propagation();
                    },
                )),
            );
        }
        if self
            .matrix_calibration
            .as_ref()
            .is_some_and(|state| state.preview_ready)
        {
            controls = controls.child(
                button(format!("matrix-preview-stop-{}", node.id), "结束预览").on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.matrix_calibration = None;
                        this.overlay.set_shapes(Vec::new());
                        this.overlay.set_enabled(false);
                        this.status = "矩阵预览已结束".to_owned();
                        cx.notify();
                    }),
                ),
            );
        }
        controls
            .child(div().text_size(px(9.0)).text_color(rgb(COLOR_MUTED)).child(
                if let Some(job) = self.matrix_job.as_ref() {
                    match job.stage {
                        MatrixJobStage::Prepare => "按住 / 再松 * 开始扫描".to_owned(),
                        MatrixJobStage::Manual => {
                            "松 +/- 筛选；/再松* 下一步；*再松/ 上一步".to_owned()
                        }
                        MatrixJobStage::Validate => {
                            "对准后 /再松* 确认；*再松/ 返回上一象限".to_owned()
                        }
                    }
                } else if let Some(state) = self.matrix_calibration.as_ref() {
                    if state.preview_ready {
                        let candidate = state.candidates.get(state.preview_index);
                        format!(
                            "剩余 {} 个 · {}/{} · {} · 小键盘 +/- 切换",
                            state.candidates.len(),
                            state.preview_index.saturating_add(1),
                            state.candidates.len(),
                            candidate
                                .map(|candidate| format!("0x{:X}", candidate.matrix_address))
                                .unwrap_or_else(|| "无地址".to_owned())
                        )
                    } else {
                        format!(
                            "筛选到 {} 个地址，移动稳定后 /再松* 验证；*再松/ 返回筛选",
                            state.candidates.len()
                        )
                    }
                } else {
                    "先在游戏里选好站位，再点击开始扫描".to_owned()
                },
            ))
            .into_any_element()
    }

    fn target_finder_controls(&self, node: &Node, cx: &mut Context<Self>) -> AnyElement {
        let node_id = node.id;
        let mut controls = div().flex().flex_col().gap(px(5.0)).child(
            button(
                format!("target-finder-start-{}", node.id),
                if self.target_job.is_some() {
                    "正在查找目标…"
                } else if self
                    .target_calibration
                    .as_ref()
                    .is_some_and(|state| state.phase == TargetFinderPhase::AwaitInitialScan)
                {
                    "等待按键开始初筛"
                } else if self
                    .target_calibration
                    .as_ref()
                    .is_some_and(|state| state.preview_ready)
                {
                    "重新查找"
                } else {
                    "开始找目标"
                },
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.start_target_finder(node_id, cx);
                cx.stop_propagation();
            })),
        );
        if self.target_job.is_some()
            || self
                .target_calibration
                .as_ref()
                .is_some_and(|state| !state.preview_ready)
        {
            controls = controls.child(
                button(format!("target-finder-stop-{}", node.id), "停止查找").on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.stop_target_finder(cx);
                        cx.stop_propagation();
                    }),
                ),
            );
        }
        if self
            .target_calibration
            .as_ref()
            .is_some_and(|state| state.preview_ready)
        {
            controls = controls.child(
                button(format!("target-preview-stop-{}", node.id), "结束目标预览").on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.stop_target_finder(cx);
                        cx.stop_propagation();
                    }),
                ),
            );
        }
        controls
            .child(
                div()
                    .text_size(px(9.0))
                    .text_color(rgb(COLOR_MUTED))
                    .child("按键说明显示在窗口底部"),
            )
            .into_any_element()
    }

    fn matrix_finder_result_view(&self, node: &Node, active: bool) -> AnyElement {
        let runtime_bytes = self
            .runtime
            .as_ref()
            .and_then(|runtime| runtime.read_bytes(node.id));
        let direct_result = if active && runtime_bytes.is_none() {
            Some(self.read_finder_bytes(node, 16))
        } else {
            None
        };
        let bytes = runtime_bytes.or_else(|| direct_result.clone().and_then(Result::ok));
        let mut view = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(2.0 * self.zoom))
            .rounded(px(4.0 * self.zoom))
            .bg(rgb(COLOR_BG))
            .px(px(5.0 * self.zoom))
            .py(px(3.0 * self.zoom))
            .child(
                div()
                    .text_size(px((9.0 * self.zoom).clamp(7.0, 9.0)))
                    .text_color(rgb(COLOR_MUTED))
                    .child("矩阵结果"),
            );
        if let Some(bytes) = bytes.filter(|bytes| bytes.len() >= 64) {
            for row in 0..4 {
                let values = (0..4)
                    .map(|column| {
                        let start = (row * 4 + column) * 4;
                        f32::from_le_bytes([
                            bytes[start],
                            bytes[start + 1],
                            bytes[start + 2],
                            bytes[start + 3],
                        ])
                    })
                    .map(|value| format!("{value:.3}"))
                    .collect::<Vec<_>>()
                    .join("  ");
                view = view.child(
                    div()
                        .whitespace_nowrap()
                        .text_size(px((8.5 * self.zoom).clamp(7.0, 8.5)))
                        .text_color(rgb(0xD8E1EE))
                        .child(values),
                );
            }
        } else if let Some(Err(error)) = direct_result {
            view = view.child(
                div()
                    .text_size(px((8.5 * self.zoom).clamp(7.0, 8.5)))
                    .text_color(rgb(COLOR_ERROR))
                    .child(error),
            );
        } else {
            view = view.child(
                div()
                    .text_size(px((8.5 * self.zoom).clamp(7.0, 8.5)))
                    .text_color(rgb(COLOR_MUTED))
                    .child(if active {
                        "读取中或地址无效"
                    } else {
                        "运行或选中节点后显示"
                    }),
            );
        }
        view.into_any_element()
    }

    fn target_finder_result_view(&self, node: &Node, active: bool) -> AnyElement {
        let runtime_bytes = self
            .runtime
            .as_ref()
            .and_then(|runtime| runtime.read_bytes(node.id));
        let direct_result = if active && runtime_bytes.is_none() {
            Some(self.read_finder_bytes(node, 3))
        } else {
            None
        };
        let bytes = runtime_bytes.or_else(|| direct_result.clone().and_then(Result::ok));
        let mut view = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(2.0 * self.zoom))
            .rounded(px(4.0 * self.zoom))
            .bg(rgb(COLOR_BG))
            .px(px(5.0 * self.zoom))
            .py(px(3.0 * self.zoom))
            .child(
                div()
                    .text_size(px((9.0 * self.zoom).clamp(7.0, 9.0)))
                    .text_color(rgb(COLOR_MUTED))
                    .child(if matches!(node.kind, NodeKind::SelfFinder { .. }) {
                        "自身坐标"
                    } else {
                        "目标坐标"
                    }),
            );
        if let Some(bytes) = bytes.filter(|bytes| bytes.len() >= 12) {
            let values = (0..3)
                .map(|index| {
                    let start = index * 4;
                    f32::from_le_bytes([
                        bytes[start],
                        bytes[start + 1],
                        bytes[start + 2],
                        bytes[start + 3],
                    ])
                })
                .collect::<Vec<_>>();
            view = view.child(
                div()
                    .whitespace_nowrap()
                    .text_size(px((8.5 * self.zoom).clamp(7.0, 8.5)))
                    .text_color(rgb(0xD8E1EE))
                    .child(format!(
                        "X {:.2}  Y {:.2}  Z {:.2}",
                        values[0], values[1], values[2]
                    )),
            );
        } else if let Some(Err(error)) = direct_result {
            view = view.child(
                div()
                    .text_size(px((8.5 * self.zoom).clamp(7.0, 8.5)))
                    .text_color(rgb(COLOR_ERROR))
                    .child(error),
            );
        } else {
            view = view.child(
                div()
                    .text_size(px((8.5 * self.zoom).clamp(7.0, 8.5)))
                    .text_color(rgb(COLOR_MUTED))
                    .child(if active {
                        "尚未选择坐标地址"
                    } else {
                        "运行或选中节点后显示"
                    }),
            );
        }
        view.into_any_element()
    }

    fn read_finder_bytes(&self, node: &Node, count: u32) -> Result<Vec<u8>, String> {
        let name = self.graph.process_name(node.id).ok_or("未连接进程句柄")?;
        let pid =
            crate::hack::find_pid_by_name(name).ok_or_else(|| format!("未找到进程 {name}"))?;
        let (address, offsets) = self.memory_read_spec(node.id, pid, count)?;
        if address == 0 {
            return Err("尚未选择地址".into());
        }
        let handle = open_owned_process_handle(pid)?;
        let mut chain = vec![address];
        chain.extend(offsets);
        crate::hack::read_memory_chain_bytes(handle.0, 0, &chain, Some(count as usize * 4))
            .map(|(_, bytes)| bytes)
    }

    fn watch_finder_restart_keys(&mut self, cx: &mut Context<Self>) {
        if self.finder_hotkey_watch {
            return;
        }
        self.finder_hotkey_watch = true;
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let mut restart = FinderRestartKeys::default();
            loop {
                executor.timer(std::time::Duration::from_millis(8)).await;
                let keep = this
                    .update(cx, |this, cx| {
                        let matrix = this
                            .matrix_calibration
                            .as_ref()
                            .map(|state| state.target_node);
                        let target = this
                            .target_calibration
                            .as_ref()
                            .map(|state| state.target_node);
                        let own = this
                            .self_calibration
                            .as_ref()
                            .map(|state| state.target_node);
                        if matrix.is_none() && target.is_none() && own.is_none() {
                            this.finder_hotkey_watch = false;
                            FINDER_KEYS_SUPPRESSED.store(false, Ordering::Release);
                            return false;
                        }
                        let triggered =
                            restart.update(finder_key_state(), std::time::Instant::now());
                        FINDER_KEYS_SUPPRESSED.store(restart.latched, Ordering::Release);
                        if triggered {
                            voice::key_feedback();
                            if let Some(node) = matrix {
                                this.stop_matrix_lookup(cx);
                                this.start_matrix_lookup(node, cx);
                            } else if let Some(node) = target {
                                this.stop_target_finder(cx);
                                this.start_target_finder(node, cx);
                            } else if let Some(node) = own {
                                this.stop_self_finder(cx);
                                this.start_self_finder(node, cx);
                            }
                        }
                        true
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        })
        .detach();
    }

    fn stop_finder_sessions(&mut self, cx: &mut Context<Self>) {
        self.pointer_list = None;
        self.base_job = None;
        if self.self_calibration.is_some() {
            self.stop_self_finder(cx);
        }
        if self.target_calibration.is_some() || self.target_job.is_some() {
            self.stop_target_finder(cx);
        }
        if self.matrix_calibration.is_some() || self.matrix_job.is_some() {
            self.stop_matrix_lookup(cx);
        }
    }

    fn stop_matrix_lookup(&mut self, cx: &mut Context<Self>) {
        if let Some(job) = self.matrix_job.as_ref() {
            job.cancel.store(true, Ordering::Release);
        }
        if let Some(state) = self.matrix_calibration.as_ref() {
            state.cancel.store(true, Ordering::Release);
        }
        self.matrix_job = None;
        self.matrix_calibration = None;
        self.overlay.set_shapes(Vec::new());
        self.overlay.set_enabled(false);
        self.status = "矩阵查找已停止".to_owned();
        cx.notify();
    }

    fn stop_target_finder(&mut self, cx: &mut Context<Self>) {
        if let Some(job) = self.target_job.as_ref() {
            job.cancel.store(true, Ordering::Release);
        }
        if let Some(state) = self.target_calibration.as_ref() {
            state.cancel.store(true, Ordering::Release);
        }
        self.target_job = None;
        self.target_calibration = None;
        self.overlay.set_shapes(Vec::new());
        self.overlay.set_enabled(false);
        self.status = "目标坐标查找已停止".to_owned();
        cx.notify();
    }

    fn apply_target_candidate(
        &mut self,
        target_node: u64,
        candidate: crate::hack::TargetCoordinateCandidate,
    ) -> Result<(), String> {
        let Some(node) = self.graph.node_mut(target_node) else {
            return Err("找目标坐标节点不存在".to_owned());
        };
        let NodeKind::TargetFinder {
            address, offsets, ..
        } = &mut node.kind
        else {
            return Err("目标节点不是找目标坐标".to_owned());
        };
        *address = candidate.address as u64;
        offsets.clear();
        self.sync_runtime_graph();
        Ok(())
    }

    fn poll_target_lookup(&mut self, cx: &mut Context<Self>) {
        let Some(poll_cancel) = self.target_job.as_ref().map(|job| Arc::clone(&job.cancel)) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            loop {
                executor.timer(std::time::Duration::from_millis(150)).await;
                let keep_polling = this
                    .update(cx, |this, cx| {
                        if poll_cancel.load(Ordering::Acquire)
                            || !this
                                .target_job
                                .as_ref()
                                .is_some_and(|job| Arc::ptr_eq(&job.cancel, &poll_cancel))
                        {
                            return false;
                        }
                        let Some(result) = this.target_job.as_ref().and_then(|job| {
                            match job.receiver.try_recv() {
                                Ok(result) => Some(result),
                                Err(TryRecvError::Empty) => None,
                                Err(TryRecvError::Disconnected) => {
                                    Some(Err("目标坐标查找线程异常结束".to_owned()))
                                }
                            }
                        }) else {
                            return this.target_job.is_some();
                        };
                        let (scanned_float_count, remaining_address_count) = this
                            .target_job
                            .as_ref()
                            .map(|job| {
                                (
                                    job.scanned_float_count.load(Ordering::Acquire),
                                    job.candidate_count.load(Ordering::Acquire),
                                )
                            })
                            .unwrap_or_default();
                        this.target_job = None;
                        match result {
                            Ok(output) => {
                                let candidate_count = output.candidates.len();
                                let scanned_float_count = output.scanned_float_count;
                                let search_error = output.search_error.clone();
                                let mut start_preview = false;
                                if let Some(state) = this.target_calibration.as_mut() {
                                    start_preview = !state.preview_ready;
                                    drop(state.freeze_worker.take());
                                    state.points = output.points;
                                    state.candidates = output.candidates;
                                    state.scanned_float_count = scanned_float_count;
                                    state.scan = Some(output.scan);
                                    state.locked_halves = [false; 2];
                                    state.consume_divide_release = output.consume_divide_release;
                                    state.preview_index = 0;
                                    state.message = search_error.clone();
                                    state.phase = if search_error.is_some() {
                                        TargetFinderPhase::RecordTrail
                                    } else {
                                        TargetFinderPhase::BulkFilter
                                    };
                                    state.preview_ready = true;
                                }
                                this.status = if let Some(error) = search_error {
                                    format!("标记点中心筛选失败：{error}")
                                } else {
                                    format!("已进入分半锁定与排除 · 剩余 {candidate_count} 条")
                                };
                                if start_preview {
                                    this.start_target_preview(cx);
                                } else {
                                    this.update_target_preview(cx);
                                }
                            }
                            Err(error) => {
                                let message = format!("目标坐标查找失败：{error}");
                                let can_retry = this
                                    .target_calibration
                                    .as_ref()
                                    .is_some_and(|state| state.scan.is_some());
                                if can_retry {
                                    if let Some(state) = this.target_calibration.as_mut() {
                                        state.phase = TargetFinderPhase::RecordTrail;
                                        state.message = Some(message.clone());
                                        state.preview_ready = true;
                                    }
                                    this.status = message;
                                    this.update_target_preview(cx);
                                } else {
                                    this.target_calibration = None;
                                    this.status = message.clone();
                                    this.overlay.set_shapes(target_finder_notice_shapes(
                                        message,
                                        scanned_float_count,
                                        remaining_address_count,
                                    ));
                                    this.overlay.set_enabled(true);
                                }
                            }
                        }
                        cx.notify();
                        false
                    })
                    .unwrap_or(false);
                if !keep_polling {
                    break;
                }
            }
        })
        .detach();
    }

    fn start_target_preview(&mut self, cx: &mut Context<Self>) {
        self.update_target_preview(cx);
        self.poll_target_preview_keys(cx);
    }

    fn start_target_polygon_filter(&mut self, cx: &mut Context<Self>) {
        if self.target_job.is_some() {
            return;
        }
        let Some((scan, points, pid)) = self.target_calibration.as_ref().and_then(|state| {
            state
                .scan
                .as_ref()
                .map(|scan| (Arc::clone(scan), state.points.clone(), state.pid))
        }) else {
            self.show_target_finder_notice("目标地址初筛数据已失效，请重新查找", cx);
            return;
        };
        if let Err(error) = crate::target_scan::validate_trail(&points) {
            if let Some(state) = self.target_calibration.as_mut() {
                state.phase = TargetFinderPhase::RecordTrail;
                state.message = Some(error.clone());
            }
            self.status = error;
            self.update_target_preview(cx);
            cx.notify();
            return;
        }

        let cancel = Arc::new(AtomicBool::new(false));
        let scanned_progress = Arc::new(AtomicUsize::new(scan.scanned_float_count()));
        let candidate_progress = Arc::new(AtomicUsize::new(scan.candidate_count()));
        let worker_cancel = Arc::clone(&cancel);
        let worker_scan = Arc::clone(&scan);
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let handle = match open_owned_process_handle(pid) {
                Ok(handle) => handle,
                Err(error) => {
                    let _ = sender.send(Err(error));
                    return;
                }
            };
            let (candidates, search_error) =
                match worker_scan.search_polygon(handle.0, &points, &worker_cancel) {
                    Ok(candidates) => (candidates, None),
                    Err(error) => (Vec::new(), Some(error)),
                };
            if worker_cancel.load(Ordering::Acquire) {
                return;
            }
            let _ = sender.send(Ok(TargetLookupOutput {
                candidates,
                points,
                scanned_float_count: worker_scan.scanned_float_count(),
                scan: worker_scan,
                search_error,
                consume_divide_release: false,
            }));
        });

        self.target_job = Some(TargetLookupJob {
            receiver,
            cancel,
            scanned_float_count: scanned_progress,
            candidate_count: candidate_progress,
        });
        if let Some(state) = self.target_calibration.as_mut() {
            state.phase = TargetFinderPhase::RecordTrail;
            state.message = Some("正在按标记点中心范围筛选候选地址".to_owned());
        }
        self.status = "正在按标记点中心范围筛选候选地址".to_owned();
        self.update_target_preview(cx);
        self.poll_target_lookup(cx);
        cx.notify();
    }

    fn select_target_preview(&mut self, next: bool, cx: &mut Context<Self>) {
        let Some((target_node, candidate, index, count)) = self
            .target_calibration
            .as_mut()
            .filter(|state| {
                state.preview_ready
                    && state.phase == TargetFinderPhase::Selection
                    && !state.candidates.is_empty()
            })
            .map(|state| {
                if next {
                    state.preview_index = (state.preview_index + 1) % state.candidates.len();
                } else {
                    state.preview_index =
                        (state.preview_index + state.candidates.len() - 1) % state.candidates.len();
                }
                (
                    state.target_node,
                    state.candidates[state.preview_index].clone(),
                    state.preview_index,
                    state.candidates.len(),
                )
            })
        else {
            return;
        };
        let _ = self.apply_target_candidate(target_node, candidate.clone());
        self.status = format!(
            "目标候选 {}/{} · 0x{:X} · X {:.2} Y {:.2} Z {:.2}",
            index + 1,
            count,
            candidate.address,
            candidate.coordinate[0],
            candidate.coordinate[1],
            candidate.coordinate[2]
        );
        self.update_target_preview(cx);
        cx.notify();
    }

    fn lock_target_candidate_half(&mut self, half: TargetCandidateHalf, cx: &mut Context<Self>) {
        let Some(state) = self.target_calibration.as_mut().filter(|state| {
            state.preview_ready
                && matches!(
                    state.phase,
                    TargetFinderPhase::BulkFilter | TargetFinderPhase::Selection
                )
        }) else {
            return;
        };
        let index = match half {
            TargetCandidateHalf::Upper => 0,
            TargetCandidateHalf::Lower => 1,
        };
        let was_locked = state.locked_halves[index];
        let next_locked = exclusive_half_state(state.locked_halves, index);
        drop(state.freeze_worker.take());
        state.locked_halves = [false; 2];
        state.message = None;
        if !was_locked {
            let range = crate::self_scan::half_lock_range(state.candidates.len(), index == 0);
            let addresses = state.candidates[range]
                .iter()
                .map(|candidate| candidate.address)
                .collect::<Vec<_>>();
            if addresses.is_empty() {
                state.message = Some("该半区没有候选地址".to_owned());
            } else {
                state.freeze_worker = Some(TargetFreezeWorker::start(state.pid, addresses));
                state.locked_halves = next_locked;
            }
        }
        self.status = if was_locked {
            "已解除半区锁定".to_owned()
        } else {
            "已切换锁定半区，其他地址已解锁".to_owned()
        };
        self.update_target_preview(cx);
        cx.notify();
    }

    fn remove_target_candidate_half(&mut self, half: TargetCandidateHalf, cx: &mut Context<Self>) {
        let Some((target_node, candidate, remaining, phase)) =
            self.target_calibration.as_mut().and_then(|state| {
                if !state.preview_ready
                    || !matches!(
                        state.phase,
                        TargetFinderPhase::BulkFilter | TargetFinderPhase::Selection
                    )
                    || state.candidates.len() < 2
                {
                    return None;
                }
                drop(state.freeze_worker.take());
                state.locked_halves = [false; 2];
                let count = state.candidates.len();
                let keep = crate::self_scan::retained_half_range(
                    count,
                    matches!(half, TargetCandidateHalf::Lower),
                );
                state.message =
                    (count <= 2).then(|| "剩余不超过 2 条，请按下一步选择地址".to_owned());
                state.candidates.truncate(keep.end);
                state.candidates.drain(..keep.start);
                state.preview_index = 0;
                let candidate = (state.phase == TargetFinderPhase::Selection)
                    .then(|| state.candidates.first().cloned())
                    .flatten();
                Some((
                    state.target_node,
                    candidate,
                    state.candidates.len(),
                    state.phase,
                ))
            })
        else {
            return;
        };
        if phase == TargetFinderPhase::Selection
            && let Some(candidate) = candidate
        {
            let _ = self.apply_target_candidate(target_node, candidate);
        }
        self.status = if remaining == 0 {
            "已解锁所有地址并移除半区 · 当前没有候选地址".to_owned()
        } else {
            format!("已解锁所有地址并移除半区 · 剩余 {remaining} 条")
        };
        self.update_target_preview(cx);
        cx.notify();
    }

    fn edit_target_trail_point(&mut self, add: bool, cx: &mut Context<Self>) {
        let position = if add {
            self.target_calibration
                .as_ref()
                .map(|state| self.read_camera_position(state.camera_node, state.pid))
        } else {
            None
        };
        let Some(state) = self.target_calibration.as_mut() else {
            return;
        };
        if add {
            match position {
                Some(Ok(position)) => {
                    state.points.push(position);
                    state.message = None;
                    self.status = format!("轨迹记录 · 已记录 {} 点", state.points.len());
                }
                Some(Err(error)) => {
                    state.message = Some(format!("读取自身坐标失败：{error}"));
                    self.status = state.message.clone().unwrap_or_default();
                }
                None => return,
            }
        } else if state.points.pop().is_some() {
            state.message = None;
            self.status = format!("轨迹记录 · 已记录 {} 点", state.points.len());
        } else {
            state.message = Some("轨迹中没有可撤销的坐标点".to_owned());
            self.status = state.message.clone().unwrap_or_default();
        }
        self.update_target_preview(cx);
        cx.notify();
    }

    fn advance_target_finder_flow(&mut self, cx: &mut Context<Self>) {
        let Some(phase) = self.target_calibration.as_ref().map(|state| state.phase) else {
            return;
        };
        match phase {
            TargetFinderPhase::AwaitInitialScan => {
                if let Some(target_node) = self
                    .target_calibration
                    .as_ref()
                    .map(|state| state.target_node)
                {
                    self.start_target_finder_internal(target_node, false, cx);
                }
            }
            TargetFinderPhase::RecordTrail => self.start_target_polygon_filter(cx),
            TargetFinderPhase::BulkFilter => {
                let Some((target_node, candidate, count)) =
                    self.target_calibration.as_mut().map(|state| {
                        state.message = None;
                        state.phase = TargetFinderPhase::Selection;
                        let candidate = state.candidates.get(state.preview_index).cloned();
                        (state.target_node, candidate, state.candidates.len())
                    })
                else {
                    return;
                };
                if count == 0 {
                    if let Some(state) = self.target_calibration.as_mut() {
                        state.phase = TargetFinderPhase::BulkFilter;
                        state.message =
                            Some("批量筛选 · 当前没有候选地址，返回轨迹阶段重新围圈".to_owned());
                    }
                    self.status = "当前没有候选地址，返回轨迹阶段重新围圈".to_owned();
                } else if let Some(candidate) = candidate {
                    if let Err(error) = self.apply_target_candidate(target_node, candidate) {
                        if let Some(state) = self.target_calibration.as_mut() {
                            state.message = Some(error.clone());
                        }
                        self.status = error;
                    } else {
                        self.status = format!("已进入选择流程 · {count} 个候选地址");
                    }
                }
                self.update_target_preview(cx);
                cx.notify();
            }
            TargetFinderPhase::Selection => {
                let Some((target_node, candidate)) =
                    self.target_calibration.as_ref().and_then(|state| {
                        state
                            .candidates
                            .get(state.preview_index)
                            .cloned()
                            .map(|candidate| (state.target_node, candidate))
                    })
                else {
                    if let Some(state) = self.target_calibration.as_mut() {
                        state.message = Some("选择流程 · 当前没有候选地址".to_owned());
                    }
                    self.status = "当前没有候选地址，返回上一步重新筛选".to_owned();
                    self.update_target_preview(cx);
                    cx.notify();
                    return;
                };
                let address = candidate.address;
                if let Err(error) = self.apply_target_candidate(target_node, candidate) {
                    self.status = error;
                    self.update_target_preview(cx);
                    cx.notify();
                    return;
                }
                if let Some(state) = self.target_calibration.take() {
                    state.cancel.store(true, Ordering::Release);
                    drop(state);
                }
                self.target_job = None;
                self.overlay.set_shapes(Vec::new());
                self.overlay.set_enabled(false);
                self.status = format!("已确认目标坐标地址 0x{address:X}");
                cx.notify();
            }
        }
    }

    fn previous_target_finder_flow(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.target_calibration.as_mut() else {
            return;
        };
        match state.phase {
            TargetFinderPhase::AwaitInitialScan => {
                state.message = Some("已经是第一流程".to_owned());
                self.status = "已经是第一流程".to_owned();
            }
            TargetFinderPhase::RecordTrail => {
                state.message = Some("已经是第一流程".to_owned());
                self.status = "已经是第一流程".to_owned();
            }
            TargetFinderPhase::BulkFilter => {
                drop(state.freeze_worker.take());
                state.locked_halves = [false; 2];
                state.phase = TargetFinderPhase::RecordTrail;
                state.message = None;
                self.status = format!("轨迹记录 · 已记录 {} 点", state.points.len());
            }
            TargetFinderPhase::Selection => {
                state.phase = TargetFinderPhase::BulkFilter;
                state.message = None;
                self.status = format!("已返回批量筛选 · {} 个候选地址", state.candidates.len());
            }
        }
        self.update_target_preview(cx);
        cx.notify();
    }

    fn show_target_finder_notice(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        let message = message.into();
        self.status = message.clone();
        self.overlay
            .set_shapes(target_finder_notice_shapes(message, 0, 0));
        self.overlay.set_enabled(true);
        cx.notify();
    }

    fn update_target_preview(&mut self, _cx: &mut Context<Self>) {
        let Some(state) = self
            .target_calibration
            .as_ref()
            .filter(|state| state.preview_ready)
        else {
            return;
        };
        let pid = state.pid;
        let process_file = state.process_file.clone();
        let handle = Arc::clone(&state.preview_handle);
        let camera_spec = state.camera_spec.clone();
        let matrix_spec = state.matrix_spec.clone();
        let points = state.points.clone();
        let phase = state.phase;
        let count = state.candidates.len();
        let locked_halves = state.locked_halves;
        let index = state.preview_index;
        let mut candidate = (phase == TargetFinderPhase::Selection)
            .then(|| state.candidates.get(index).cloned())
            .flatten();
        let scanned_float_count = state.scanned_float_count;
        let freeze_error = state
            .freeze_worker
            .as_ref()
            .map(|worker| Arc::clone(&worker.error));
        let mut projection_cache = TargetProjectionCache::default();
        let guide = state
            .scan
            .as_ref()
            .and_then(|scan| TargetWorldGuide::new(&points, scan.center_range()));
        let step = if self.target_job.is_some() {
            TargetOverlayStep::CenterFilter
        } else {
            match phase {
                TargetFinderPhase::AwaitInitialScan => TargetOverlayStep::Ready,
                TargetFinderPhase::RecordTrail => TargetOverlayStep::RecordTrail,
                TargetFinderPhase::BulkFilter => TargetOverlayStep::BulkFilter,
                TargetFinderPhase::Selection => TargetOverlayStep::Selection,
            }
        };
        let status = state.message.clone().unwrap_or_else(|| match step {
            TargetOverlayStep::Ready => "准备好后开始".to_owned(),
            TargetOverlayStep::RecordTrail => "围绕目标记录标记点".to_owned(),
            TargetOverlayStep::BulkFilter => format!("剩余 {count} 条 · 锁定半区后观察目标移动"),
            TargetOverlayStep::Selection => {
                if count == 0 {
                    "当前没有候选地址".to_owned()
                } else {
                    let locked = match state.locked_halves {
                        [true, false] => " · 已锁定上半",
                        [false, true] => " · 已锁定下半",
                        _ => "",
                    };
                    format!("当前 {}/{}{locked}", index + 1, count)
                }
            }
            _ => "正在过滤候选地址".to_owned(),
        });
        let mut source = move || {
            let player = (step == TargetOverlayStep::RecordTrail)
                .then(|| {
                    read_chain_f32_values(handle.raw(), camera_spec.0, &camera_spec.1, 3)
                        .ok()
                        .and_then(|values| <[f32; 3]>::try_from(values).ok())
                })
                .flatten();
            let target_error =
                candidate.as_mut().and_then(|candidate| {
                    match read_chain_f32_values(handle.raw(), candidate.address, &[], 3)
                        .ok()
                        .and_then(|values| <[f32; 3]>::try_from(values).ok())
                        .filter(|xyz| xyz.iter().all(|v| v.is_finite()))
                    {
                        Some(xyz) => {
                            candidate.coordinate = xyz;
                            None
                        }
                        None => Some(format!("目标地址 0x{:X} 实时读取失败", candidate.address)),
                    }
                });
            let mut shapes = target_world_shapes(
                step,
                &status,
                &process_file,
                scanned_float_count,
                count,
                player,
                &points,
                candidate.as_ref(),
                guide.as_ref(),
                pid,
                &mut projection_cache,
                handle.raw(),
                matrix_spec.0,
                &matrix_spec.1,
            );
            if matches!(
                phase,
                TargetFinderPhase::BulkFilter | TargetFinderPhase::Selection
            ) {
                let text = if locked_halves[0] {
                    "已锁定上半部分 · 再按 / 再松 - 解锁"
                } else if locked_halves[1] {
                    "已锁定下半部分 · 再按 / 再松 + 解锁"
                } else {
                    "当前未锁定任何地址"
                };
                shapes.push(target_header_line(
                    11.2,
                    18.0,
                    text,
                    if locked_halves[0] || locked_halves[1] {
                        0xFFFF5C6C
                    } else {
                        0xFF5BD6C4
                    },
                ));
            }
            let freeze_error = freeze_error
                .as_ref()
                .and_then(|error| error.lock().ok()?.clone());
            let errors = [target_error, freeze_error]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>();
            if !errors.is_empty() {
                shapes.push(target_header_line(
                    16.5,
                    13.0,
                    errors.join(" · "),
                    0xFFFF5C6C,
                ));
            }
            shapes
        };
        if step == TargetOverlayStep::Ready {
            self.overlay.set_shapes(source());
        } else {
            self.overlay.set_frame_source(source);
        }
        self.overlay.set_enabled(true);
    }

    fn poll_target_preview_keys(&mut self, cx: &mut Context<Self>) {
        let Some(cancel) = self
            .target_calibration
            .as_ref()
            .map(|state| Arc::clone(&state.cancel))
        else {
            return;
        };
        if let Some(state) = self.target_calibration.as_mut() {
            state.consume_divide_release = false;
        }
        let mut keys = FinderActionKeys::current();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            loop {
                executor.timer(std::time::Duration::from_millis(16)).await;
                let keep = this
                    .update(cx, |this, cx| {
                        let Some(phase) = this
                            .target_calibration
                            .as_ref()
                            .filter(|state| {
                                !cancel.load(Ordering::Acquire)
                                    && Arc::ptr_eq(&state.cancel, &cancel)
                                    && state.preview_ready
                            })
                            .map(|state| state.phase)
                        else {
                            return false;
                        };
                        let Some(action) = keys.poll() else {
                            return true;
                        };
                        if this.target_job.is_some() {
                            return true;
                        }
                        let bulk = matches!(
                            phase,
                            TargetFinderPhase::BulkFilter | TargetFinderPhase::Selection
                        );
                        match action {
                            FinderAction::Next => {
                                voice::key_feedback();
                                this.advance_target_finder_flow(cx);
                            }
                            FinderAction::Previous => {
                                voice::key_feedback();
                                this.previous_target_finder_flow(cx);
                            }
                            FinderAction::Plus | FinderAction::Minus
                                if phase == TargetFinderPhase::RecordTrail =>
                            {
                                voice::key_feedback();
                                this.edit_target_trail_point(action == FinderAction::Plus, cx);
                            }
                            FinderAction::Plus | FinderAction::Minus
                                if phase == TargetFinderPhase::Selection =>
                            {
                                voice::key_feedback();
                                this.select_target_preview(action == FinderAction::Plus, cx);
                            }
                            FinderAction::LockUpper | FinderAction::LockLower if bulk => {
                                voice::key_feedback();
                                this.lock_target_candidate_half(
                                    if action == FinderAction::LockUpper {
                                        TargetCandidateHalf::Upper
                                    } else {
                                        TargetCandidateHalf::Lower
                                    },
                                    cx,
                                );
                            }
                            FinderAction::RemoveUpper | FinderAction::RemoveLower if bulk => {
                                voice::key_feedback();
                                this.remove_target_candidate_half(
                                    if action == FinderAction::RemoveUpper {
                                        TargetCandidateHalf::Upper
                                    } else {
                                        TargetCandidateHalf::Lower
                                    },
                                    cx,
                                );
                            }
                            _ => {}
                        }
                        true
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        })
        .detach();
    }

    fn upstream_process_node(&self, node_id: u64) -> Option<u64> {
        self.graph.process_source(node_id)
    }

    fn start_target_finder(&mut self, node_id: u64, cx: &mut Context<Self>) {
        self.start_target_finder_internal(node_id, true, cx);
    }

    fn start_target_finder_internal(
        &mut self,
        node_id: u64,
        wait_for_ready: bool,
        cx: &mut Context<Self>,
    ) {
        if self.target_job.is_some() {
            self.status = "目标坐标查找正在进行".to_owned();
            cx.notify();
            return;
        }
        if self.matrix_job.is_some()
            || self.matrix_calibration.is_some()
            || self.self_calibration.is_some()
        {
            self.status = "请先停止其他坐标或矩阵查找工具".to_owned();
            cx.notify();
            return;
        }
        let Some(center_range) = self.graph.node(node_id).and_then(|node| match node.kind {
            NodeKind::TargetFinder { center_range, .. } => Some(center_range),
            _ => None,
        }) else {
            self.show_target_finder_notice("找目标坐标节点不存在", cx);
            return;
        };
        let Some(process_node) = self.upstream_process_node(node_id) else {
            self.show_target_finder_notice("请先把进程句柄连接到找目标坐标节点", cx);
            return;
        };
        let Some(NodeKind::Process { name, .. }) =
            self.graph.node(process_node).map(|node| node.kind.clone())
        else {
            self.show_target_finder_notice("进程句柄输入无效", cx);
            return;
        };
        let Some(pid) = crate::hack::find_pid_by_name(&name) else {
            self.show_target_finder_notice(format!("未找到进程 {name}"), cx);
            return;
        };
        let Some(camera_node) = self.input_node(node_id, "camera") else {
            self.show_target_finder_notice("请连接自身坐标读取节点", cx);
            return;
        };
        let Some(matrix_node) = self.input_node(node_id, "matrix") else {
            self.show_target_finder_notice("请连接相机矩阵查找节点", cx);
            return;
        };
        let camera_spec = match self.memory_read_spec(camera_node, pid, 3) {
            Ok(spec) => spec,
            Err(error) => {
                self.show_target_finder_notice(format!("自身坐标输入无效：{error}"), cx);
                return;
            }
        };
        let matrix_spec = match self.memory_read_spec(matrix_node, pid, 16) {
            Ok(spec) => spec,
            Err(error) => {
                self.show_target_finder_notice(format!("相机矩阵输入无效：{error}"), cx);
                return;
            }
        };
        if self.target_calibration.is_some() {
            self.stop_target_finder(cx);
        }

        if wait_for_ready {
            let preview_handle = match TargetProcessHandle::open(pid) {
                Ok(handle) => handle,
                Err(error) => {
                    self.show_target_finder_notice(format!("目标坐标预览失败：{error}"), cx);
                    return;
                }
            };
            let process_file = name.clone();
            let cancel = Arc::new(AtomicBool::new(false));
            self.target_calibration = Some(TargetCalibrationState {
                target_node: node_id,
                camera_node,
                pid,
                process_file,
                camera_spec,
                matrix_spec,
                preview_handle: Arc::new(preview_handle),
                points: Vec::new(),
                candidates: Vec::new(),
                scanned_float_count: 0,
                scan: None,
                phase: TargetFinderPhase::AwaitInitialScan,
                message: None,
                consume_divide_release: false,
                locked_halves: [false; 2],
                freeze_worker: None,
                preview_index: 0,
                preview_ready: true,
                cancel,
            });
            self.status = "等待准备 · 按住小键盘 / 再松开 * 开始初筛".to_owned();
            self.start_target_preview(cx);
            self.watch_finder_restart_keys(cx);
            cx.notify();
            return;
        }

        let preview_handle = match TargetProcessHandle::open(pid) {
            Ok(handle) => handle,
            Err(error) => {
                self.show_target_finder_notice(format!("目标坐标预览失败：{error}"), cx);
                return;
            }
        };
        let preview_camera_spec = camera_spec.clone();
        let preview_matrix_spec = matrix_spec.clone();

        let preview_handle = Arc::new(preview_handle);
        let process_file = name.clone();
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel);
        let overlay = Arc::clone(&self.overlay);
        let scanned_progress = Arc::new(AtomicUsize::new(0));
        let candidate_progress = Arc::new(AtomicUsize::new(0));
        let worker_scanned_progress = Arc::clone(&scanned_progress);
        let worker_candidate_progress = Arc::clone(&candidate_progress);
        let worker_overlay = TargetWorkerOverlay {
            pid,
            process_file: process_file.clone(),
            handle: Arc::clone(&preview_handle),
            camera_spec: camera_spec.clone(),
            matrix_spec: matrix_spec.clone(),
            scanned: Arc::clone(&scanned_progress),
            remaining: Arc::clone(&candidate_progress),
            cancel: Arc::clone(&cancel),
        };
        worker_overlay.publish(
            &overlay,
            TargetOverlayStep::InitialScan,
            "正在扫描全部未知单浮点".to_owned(),
            Vec::new(),
        );
        self.overlay.set_enabled(true);
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let handle = match open_owned_process_handle(pid) {
                Ok(handle) => handle,
                Err(error) => {
                    let _ = sender.send(Err(error));
                    return;
                }
            };
            let mut camera_chain = Vec::with_capacity(camera_spec.1.len() + 1);
            camera_chain.push(camera_spec.0);
            camera_chain.extend(camera_spec.1.iter().copied());
            let self_coordinate_address =
                match crate::hack::read_memory_chain_bytes(handle.0, 0, &camera_chain, Some(12)) {
                    Ok((address, _)) => address,
                    Err(error) => {
                        let _ = sender.send(Err(format!("读取自身坐标地址失败：{error}")));
                        return;
                    }
                };
            let mut scan = match crate::target_scan::TargetCoordinateScan::scan(
                handle.0,
                center_range,
                &worker_cancel,
                |scanned, remaining| {
                    worker_scanned_progress.store(scanned, Ordering::Release);
                    worker_candidate_progress.store(remaining, Ordering::Release);
                },
            ) {
                Ok(scan) => scan,
                Err(error) => {
                    if !worker_cancel.load(Ordering::Acquire) {
                        let _ = sender.send(Err(error));
                    }
                    return;
                }
            };
            if worker_cancel.load(Ordering::Acquire) {
                return;
            }
            scan.exclude_address(self_coordinate_address);
            let scanned_float_count = scan.scanned_float_count();
            worker_scanned_progress.store(scanned_float_count, Ordering::Release);
            worker_candidate_progress.store(scan.candidate_count(), Ordering::Release);
            let mut points = Vec::<[f32; 3]>::new();
            let mut status = "围绕目标记录标记点".to_owned();
            worker_overlay.publish(
                &overlay,
                TargetOverlayStep::RecordTrail,
                status.clone(),
                points.clone(),
            );
            let mut plus_was_down = target_finder_add_down();
            let mut minus_was_down = target_finder_subtract_down();
            let mut multiply_was_down = target_finder_multiply_down();
            let consume_divide_release = loop {
                if worker_cancel.load(Ordering::Acquire) {
                    return;
                }
                let plus = target_finder_add_down();
                let minus = target_finder_subtract_down();
                let divide = target_finder_divide_down();
                let multiply = target_finder_multiply_down();
                let plus_released = plus_was_down && !plus;
                let minus_released = minus_was_down && !minus;
                let multiply_released = multiply_was_down && !multiply;
                if finder_keys_blocked() {
                    plus_was_down = plus;
                    minus_was_down = minus;
                    multiply_was_down = multiply;
                    std::thread::sleep(std::time::Duration::from_millis(8));
                    continue;
                }
                let mut changed = false;
                if divide && multiply_released {
                    voice::key_feedback();
                    match crate::target_scan::validate_trail(&points) {
                        Ok(()) => break true,
                        Err(error) => {
                            status = error;
                            changed = true;
                        }
                    }
                } else if !divide && !multiply {
                    if plus_released {
                        voice::key_feedback();
                        match read_chain_f32_values(handle.0, camera_spec.0, &camera_spec.1, 3)
                            .ok()
                            .and_then(|values| <[f32; 3]>::try_from(values).ok())
                            .filter(|xyz| xyz.iter().all(|v| v.is_finite()))
                        {
                            Some(player) => {
                                points.push(player);
                                status = "围绕目标记录标记点".to_owned();
                            }
                            None => status = "自身坐标读取失败".to_owned(),
                        }
                        changed = true;
                    }
                    if minus_released {
                        voice::key_feedback();
                        points.pop();
                        status = "围绕目标记录标记点".to_owned();
                        changed = true;
                    }
                }
                if changed {
                    worker_overlay.publish(
                        &overlay,
                        TargetOverlayStep::RecordTrail,
                        status.clone(),
                        points.clone(),
                    );
                }
                plus_was_down = plus;
                minus_was_down = minus;
                multiply_was_down = multiply;
                std::thread::sleep(std::time::Duration::from_millis(8));
            };
            let scan = Arc::new(scan);
            worker_overlay.publish(
                &overlay,
                TargetOverlayStep::CenterFilter,
                "正在按标记点中心范围过滤候选地址".to_owned(),
                points.clone(),
            );
            let (candidates, search_error) =
                match scan.search_polygon(handle.0, &points, &worker_cancel) {
                    Ok(candidates) => (candidates, None),
                    Err(error) => (Vec::new(), Some(error)),
                };
            if worker_cancel.load(Ordering::Acquire) {
                return;
            }
            let _ = sender.send(Ok(TargetLookupOutput {
                candidates,
                points,
                scanned_float_count,
                scan,
                search_error,
                consume_divide_release,
            }));
        });

        self.target_job = Some(TargetLookupJob {
            receiver,
            cancel: Arc::clone(&cancel),
            scanned_float_count: scanned_progress,
            candidate_count: candidate_progress,
        });
        self.target_calibration = Some(TargetCalibrationState {
            target_node: node_id,
            camera_node,
            pid,
            process_file,
            camera_spec: preview_camera_spec,
            matrix_spec: preview_matrix_spec,
            preview_handle,
            points: Vec::new(),
            candidates: Vec::new(),
            scanned_float_count: 0,
            scan: None,
            phase: TargetFinderPhase::RecordTrail,
            message: None,
            consume_divide_release: false,
            locked_halves: [false; 2],
            freeze_worker: None,
            preview_index: 0,
            preview_ready: false,
            cancel,
        });
        self.status = "目标坐标查找已启动：正在扫描全部未知单浮点".to_owned();
        self.poll_target_lookup(cx);
        cx.notify();
    }

    fn start_matrix_lookup(&mut self, finder_node: u64, cx: &mut Context<Self>) {
        if self.target_job.is_some()
            || self.target_calibration.is_some()
            || self.self_calibration.is_some()
        {
            self.status = "请先停止其他坐标查找工具".to_owned();
            cx.notify();
            return;
        }
        if self.matrix_job.is_some() {
            self.status = "矩阵扫描正在进行".to_owned();
            cx.notify();
            return;
        }
        if !self
            .graph
            .node(finder_node)
            .is_some_and(|node| matches!(node.kind, NodeKind::MatrixFinder { .. }))
        {
            self.status = "矩阵查找节点不存在".to_owned();
            cx.notify();
            return;
        }
        let Some(process_node) = self.upstream_process_node(finder_node) else {
            self.status = "请先把进程句柄连接到相机矩阵查找节点".to_owned();
            cx.notify();
            return;
        };
        let Some(NodeKind::Process { name, .. }) =
            self.graph.node(process_node).map(|node| node.kind.clone())
        else {
            self.status = "进程句柄输入无效".to_owned();
            cx.notify();
            return;
        };
        let Some(pid) = crate::hack::find_pid_by_name(&name) else {
            self.status = format!("未找到进程 {name}");
            cx.notify();
            return;
        };
        let Some(camera_node) = self.input_node(finder_node, "camera") else {
            self.status = "请先把读取自身坐标的节点连接到相机矩阵查找".to_owned();
            cx.notify();
            return;
        };
        let camera_position = match self.read_camera_position(camera_node, pid) {
            Ok(position) => position,
            Err(error) => {
                self.status = format!("读取自身坐标失败：{error}");
                cx.notify();
                return;
            }
        };
        if let Some(state) = self.matrix_calibration.as_ref() {
            if state.preview_ready {
                self.matrix_calibration = None;
                self.overlay.set_enabled(false);
            } else {
                self.status = "矩阵查找正在进行，请按当前步骤操作".to_owned();
                cx.notify();
                return;
            }
        }
        if self.input_node(finder_node, "handle").is_none() {
            self.graph.edges.push(Edge {
                from: process_node,
                output: "process".to_owned(),
                to: finder_node,
                input: "handle".to_owned(),
            });
        }
        self.sync_runtime_graph();
        self.overlay.update_graph(&self.graph);
        let overlay = Arc::clone(&self.overlay);
        overlay.set_shapes(matrix_flow_help(
            matrix_status_shapes("等待开始初筛", None, Some(camera_position)),
            "准备好后进入下一步",
            pid,
        ));
        overlay.set_enabled(true);
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = Arc::clone(&cancel);
        let (sender, receiver) = mpsc::channel();
        let (manual_resume, resume_receiver) = mpsc::channel();
        std::thread::spawn(move || {
            'prepare: loop {
                if worker_cancel.load(Ordering::Acquire) {
                    return;
                }
                overlay.set_shapes(matrix_flow_help(
                    matrix_status_shapes("等待开始初筛", None, Some(camera_position)),
                    "准备好后进入下一步；当前为第一步",
                    pid,
                ));
                let _ = sender.send(Ok(MatrixJobResult::PrepareReady));
                let mut keys = MatrixFlowKeys::current();
                loop {
                    if worker_cancel.load(Ordering::Acquire) {
                        return;
                    }
                    match keys.poll() {
                        Some(MatrixFlowAction::Next) => break,
                        Some(MatrixFlowAction::Previous) => {
                            overlay.set_shapes(matrix_flow_help(
                                matrix_status_shapes("已在第一步", None, Some(camera_position)),
                                "准备好后进入下一步",
                                pid,
                            ));
                        }
                        None => {}
                    }
                    std::thread::sleep(std::time::Duration::from_millis(16));
                }
                overlay.set_shapes(matrix_busy_hint(
                    matrix_status_shapes(
                        "正在扫描目标进程的单浮点地址",
                        None,
                        Some(camera_position),
                    ),
                    pid,
                ));
                let mut scan = match crate::hack::UnknownFloatScan::scan(
                    pid,
                    Arc::clone(&worker_cancel),
                    |count| {
                        if worker_cancel.load(Ordering::Acquire) {
                            return;
                        }
                        overlay.set_shapes(matrix_busy_hint(
                            matrix_progress_shapes(
                                "未知初始单浮点地址",
                                count,
                                None,
                                Some(camera_position),
                            ),
                            pid,
                        ));
                    },
                ) {
                    Ok(scan) => scan,
                    Err(error) => {
                        if worker_cancel.load(Ordering::Acquire) {
                            return;
                        }
                        announce_matrix_lookup_failure(&overlay, &error, camera_position);
                        let _ = sender.send(Err(error));
                        return;
                    }
                };
                let mut float_count = scan.candidate_count();
                if scan.is_cancelled() {
                    return;
                }
                let _ = sender.send(Ok(MatrixJobResult::ManualReady(float_count)));
                let mut keys = MatrixFlowKeys::current();
                let mut plus_down = target_finder_add_down();
                let mut minus_down = target_finder_subtract_down();
                overlay.set_shapes(matrix_flow_help(
                    matrix_progress_shapes("手动筛选", float_count, None, Some(camera_position)),
                    MATRIX_MANUAL_HELP,
                    pid,
                ));
                loop {
                    std::thread::sleep(std::time::Duration::from_millis(16));
                    if worker_cancel.load(Ordering::Acquire) {
                        return;
                    }
                    let action = keys.poll();
                    let plus = target_finder_add_down();
                    let minus = target_finder_subtract_down();
                    let changed = plus_down && !plus;
                    let unchanged = minus_down && !minus;
                    plus_down = plus;
                    minus_down = minus;
                    if finder_keys_blocked() {
                        continue;
                    }
                    match action {
                        Some(MatrixFlowAction::Previous) => continue 'prepare,
                        Some(MatrixFlowAction::Next) => {
                            overlay.set_shapes(matrix_busy_hint(
                                matrix_progress_shapes(
                                    "正在生成矩阵候选",
                                    float_count,
                                    None,
                                    Some(camera_position),
                                ),
                                pid,
                            ));
                            let candidates = match scan.matrix_candidates(camera_position) {
                                Ok(candidates) => candidates,
                                Err(error) => {
                                    if worker_cancel.load(Ordering::Acquire) {
                                        return;
                                    }
                                    announce_matrix_lookup_failure(
                                        &overlay,
                                        &error,
                                        camera_position,
                                    );
                                    let _ = sender.send(Err(error));
                                    return;
                                }
                            };
                            if worker_cancel.load(Ordering::Acquire) {
                                return;
                            }
                            let _ = sender.send(Ok(MatrixJobResult::Scanned(candidates)));
                            loop {
                                if worker_cancel.load(Ordering::Acquire) {
                                    return;
                                }
                                match resume_receiver
                                    .recv_timeout(std::time::Duration::from_millis(40))
                                {
                                    Ok(()) => break,
                                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                                }
                            }
                            keys = MatrixFlowKeys::current();
                            plus_down = target_finder_add_down();
                            minus_down = target_finder_subtract_down();
                            let _ = sender.send(Ok(MatrixJobResult::ManualReady(float_count)));
                            overlay.set_shapes(matrix_flow_help(
                                matrix_progress_shapes(
                                    "手动筛选",
                                    float_count,
                                    None,
                                    Some(camera_position),
                                ),
                                MATRIX_MANUAL_HELP,
                                pid,
                            ));
                        }
                        None if !keys.divide && !keys.multiply && (changed || unchanged) => {
                            voice::key_feedback();
                            overlay.set_shapes(matrix_busy_hint(
                                matrix_progress_shapes(
                                    MATRIX_FILTERING_STATUS,
                                    float_count,
                                    None,
                                    Some(camera_position),
                                ),
                                pid,
                            ));
                            let filtered = if changed {
                                scan.filter_changed_values(MATRIX_MANUAL_SAMPLE_MS)
                            } else {
                                scan.filter_unchanged_values(MATRIX_MANUAL_SAMPLE_MS)
                            };
                            float_count = match filtered {
                                Ok(count) => count,
                                Err(error) => {
                                    if worker_cancel.load(Ordering::Acquire) {
                                        return;
                                    }
                                    announce_matrix_lookup_failure(
                                        &overlay,
                                        &error,
                                        camera_position,
                                    );
                                    let _ = sender.send(Err(error));
                                    return;
                                }
                            };
                            keys = MatrixFlowKeys::current();
                            plus_down = target_finder_add_down();
                            minus_down = target_finder_subtract_down();
                            overlay.set_shapes(matrix_flow_help(
                                matrix_progress_shapes(
                                    "手动筛选",
                                    float_count,
                                    None,
                                    Some(camera_position),
                                ),
                                MATRIX_MANUAL_HELP,
                                pid,
                            ));
                            let _ = sender.send(Ok(MatrixJobResult::ManualFiltered {
                                count: float_count,
                                changed,
                            }));
                        }
                        _ => {}
                    }
                }
            }
        });

        self.matrix_job = Some(MatrixLookupJob {
            receiver,
            stage: MatrixJobStage::Prepare,
            cancel: Arc::clone(&cancel),
        });
        self.matrix_calibration = Some(MatrixCalibrationState {
            target_node: finder_node,
            camera_node,
            candidates: Vec::new(),
            original_position: camera_position,
            current_position: Some(camera_position),
            pid,
            preview_index: 0,
            preview_ready: false,
            quad_validation_started: false,
            manual_job: None,
            manual_resume,
            quad_history: Vec::new(),
            validation_start: 0,
            flow_generation: 0,
            cancel,
        });
        self.status = format!("等待准备，按住小键盘 / 再松开 * 开始扫描 {name}");
        self.watch_finder_restart_keys(cx);
        self.poll_matrix_lookup(cx);
        cx.notify();
    }

    fn resume_matrix_manual_filter(&mut self, cx: &mut Context<Self>) {
        let Some(state) = self.matrix_calibration.as_mut() else {
            return;
        };
        let Some(job) = state.manual_job.take() else {
            return;
        };
        if let Some(active) = self.matrix_job.take() {
            active.cancel.store(true, Ordering::Release);
        }
        state.flow_generation = state.flow_generation.wrapping_add(1);
        state.preview_ready = false;
        state.quad_validation_started = false;
        state.validation_start = 0;
        state.quad_history.clear();
        state.candidates.clear();
        let _ = state.manual_resume.send(());
        self.matrix_job = Some(job);
        self.status = "已返回手动筛选，保留原浮点候选".to_owned();
        self.poll_matrix_lookup(cx);
        cx.notify();
    }

    fn start_quad_validation(&mut self, cx: &mut Context<Self>) {
        let Some((camera_node, pid, original_position, candidates, mut history, start)) =
            self.matrix_calibration.as_ref().and_then(|state| {
                (!state.preview_ready && !state.quad_validation_started).then(|| {
                    (
                        state.camera_node,
                        state.pid,
                        state.original_position,
                        state.candidates.clone(),
                        state.quad_history.clone(),
                        state.validation_start,
                    )
                })
            })
        else {
            return;
        };
        let current_position = match self.read_camera_position(camera_node, pid) {
            Ok(position) => position,
            Err(error) => {
                self.status = format!("读取新位置失败：{error}");
                cx.notify();
                return;
            }
        };
        if history.is_empty() {
            history.push(candidates);
        }
        let start = start.min(3).min(history.len() - 1);
        history.truncate(start + 1);
        if let Some(state) = self.matrix_calibration.as_mut() {
            state.quad_validation_started = true;
            state.current_position = Some(current_position);
            state.flow_generation = state.flow_generation.wrapping_add(1);
        }
        let overlay = Arc::clone(&self.overlay);
        overlay.set_enabled(true);
        let cancel = Arc::new(AtomicBool::new(false));
        let job_cancel = Arc::clone(&cancel);
        let (sender, receiver) = mpsc::channel();
        std::thread::spawn(move || {
            let quadrants = [
                ("左上", crate::hack::ScreenQuadrant::LeftTop),
                ("右上", crate::hack::ScreenQuadrant::RightTop),
                ("右下", crate::hack::ScreenQuadrant::RightBottom),
                ("左下", crate::hack::ScreenQuadrant::LeftBottom),
            ];
            let mut index = start;
            let mut keys = MatrixFlowKeys::current();
            let mut retry_notice = None::<String>;
            'quadrants: loop {
                if cancel.load(Ordering::Acquire) {
                    return;
                }
                let (name, quadrant) = quadrants[index];
                let remaining = &history[index];
                overlay.set_shapes(matrix_flow_help(
                    matrix_quad_guide_shapes(
                        &format!(
                            "四角验证 {}/4 · 将原站位放入{name}区域{}",
                            index + 1,
                            retry_notice
                                .as_ref()
                                .map(|text| format!(" · {text}"))
                                .unwrap_or_default()
                        ),
                        remaining.len(),
                        remaining.first().map(|candidate| candidate.matrix_address),
                        Some(current_position),
                        current_matrix_guide_rect(pid),
                        Some(index),
                    ),
                    "对准指定区域后进入下一步确认 · 上一步返回上一轮",
                    pid,
                ));
                loop {
                    if cancel.load(Ordering::Acquire) {
                        return;
                    }
                    match keys.poll() {
                        Some(MatrixFlowAction::Next) => break,
                        Some(MatrixFlowAction::Previous) => {
                            if index == 0 {
                                let _ = sender
                                    .send(Ok(MatrixJobResult::ValidationBack(history[0].clone())));
                                return;
                            }
                            index -= 1;
                            history.truncate(index + 1);
                            retry_notice = None;
                            continue 'quadrants;
                        }
                        None => {}
                    }
                    std::thread::sleep(std::time::Duration::from_millis(16));
                }
                let filtered = crate::hack::filter_matrix_candidates(
                    pid,
                    remaining,
                    original_position,
                    quadrant,
                    &cancel,
                );
                if cancel.load(Ordering::Acquire) {
                    return;
                }
                match filtered {
                    Ok(next) if !next.is_empty() => {
                        history.push(next);
                        index += 1;
                        retry_notice = None;
                    }
                    Ok(_) => {
                        retry_notice = Some("本轮无候选，请重新对准或返回上一步".to_owned());
                        keys = MatrixFlowKeys::current();
                        continue;
                    }
                    Err(error) => {
                        let _ = sender.send(Err(format!("四角验证失败：{error}")));
                        return;
                    }
                }
                if index == 4 {
                    let candidates = history.last().cloned().unwrap_or_default();
                    let _ = sender.send(Ok(MatrixJobResult::Filtered {
                        candidates,
                        history,
                    }));
                    return;
                }
                keys = MatrixFlowKeys::current();
            }
        });
        self.matrix_job = Some(MatrixLookupJob {
            receiver,
            stage: MatrixJobStage::Validate,
            cancel: job_cancel,
        });
        self.status = "四角验证：准备好后进入下一步确认".to_owned();
        self.poll_matrix_lookup(cx);
        cx.notify();
    }

    fn wait_for_player_move_and_start_manual_validation(&mut self, cx: &mut Context<Self>) {
        let Some((cancel, generation)) = self
            .matrix_calibration
            .as_ref()
            .map(|state| (Arc::clone(&state.cancel), state.flow_generation))
        else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let mut keys = MatrixFlowKeys::current();
            let mut last_position: Option<[f32; 3]> = None;
            let mut stationary_since = None;
            let mut last_sample = std::time::Instant::now() - std::time::Duration::from_secs(1);
            loop {
                executor.timer(std::time::Duration::from_millis(16)).await;
                if cancel.load(Ordering::Acquire) {
                    break;
                }
                let action = keys.poll();
                if action == Some(MatrixFlowAction::Previous) {
                    let _ = this.update(cx, |this, cx| {
                        if this
                            .matrix_calibration
                            .as_ref()
                            .is_some_and(|state| state.flow_generation == generation)
                        {
                            this.resume_matrix_manual_filter(cx);
                        }
                    });
                    break;
                }
                if last_sample.elapsed() < std::time::Duration::from_millis(100) && action.is_none()
                {
                    continue;
                }
                last_sample = std::time::Instant::now();
                let sample = this
                    .update(cx, |this, _| {
                        let state = this.matrix_calibration.as_ref().filter(|state| {
                            state.flow_generation == generation
                                && !state.preview_ready
                                && !state.quad_validation_started
                        })?;
                        let (camera_node, pid, original, count, address) = (
                            state.camera_node,
                            state.pid,
                            state.original_position,
                            state.candidates.len(),
                            state.candidates.first().map(|c| c.matrix_address),
                        );
                        let position = this.read_camera_position(camera_node, pid).ok();
                        if let Some(state) = this.matrix_calibration.as_mut() {
                            state.current_position = position;
                        }
                        Some((original, count, address, position))
                    })
                    .ok()
                    .flatten();
                let Some((original, count, address, position)) = sample else {
                    break;
                };
                let moved = position.is_some_and(|current| {
                    (current[0] - original[0])
                        .hypot(current[1] - original[1])
                        .hypot(current[2] - original[2])
                        > MATRIX_PLAYER_MOVE_THRESHOLD
                });
                if let Some(current) = position {
                    let changed = last_position.is_none_or(|previous| {
                        current.iter().zip(previous).any(|(value, old)| {
                            (*value - old).abs() > MATRIX_PLAYER_POSITION_EPSILON
                        })
                    });
                    if !moved {
                        stationary_since = None;
                    } else if changed {
                        stationary_since = Some(std::time::Instant::now());
                    }
                    last_position = Some(current);
                } else {
                    last_position = None;
                    stationary_since = None;
                }
                let ready = moved
                    && stationary_since.is_some_and(|since| {
                        since.elapsed()
                            >= std::time::Duration::from_millis(MATRIX_PLAYER_STATIONARY_MS)
                    });
                let started = this
                    .update(cx, |this, cx| {
                        if !this
                            .matrix_calibration
                            .as_ref()
                            .is_some_and(|state| state.flow_generation == generation)
                        {
                            return true;
                        }
                        let pid = this
                            .matrix_calibration
                            .as_ref()
                            .map_or(0, |state| state.pid);
                        this.overlay.set_shapes(matrix_flow_help(
                            matrix_progress_shapes(
                                if position.is_none() {
                                    "玩家坐标读取失败"
                                } else if ready {
                                    "坐标稳定 · 准备验证"
                                } else if moved {
                                    "等待坐标稳定"
                                } else {
                                    "等待移动到新位置"
                                },
                                count,
                                address,
                                position,
                            ),
                            "看向原站位后下一步开始验证 · 上一步返回手动筛选",
                            pid,
                        ));
                        if ready && action == Some(MatrixFlowAction::Next) {
                            this.start_quad_validation(cx);
                            return this
                                .matrix_calibration
                                .as_ref()
                                .is_some_and(|state| state.quad_validation_started);
                        }
                        false
                    })
                    .unwrap_or(true);
                if started {
                    break;
                }
            }
        })
        .detach();
    }

    fn poll_matrix_lookup(&mut self, cx: &mut Context<Self>) {
        let Some(poll_cancel) = self.matrix_job.as_ref().map(|job| Arc::clone(&job.cancel)) else {
            return;
        };
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            loop {
                executor.timer(std::time::Duration::from_millis(150)).await;
                let keep_polling = this
                    .update(cx, |this, cx| {
                        if poll_cancel.load(Ordering::Acquire) || !this.matrix_job.as_ref().is_some_and(|job|Arc::ptr_eq(&job.cancel,&poll_cancel)) { return false; }
                        let Some(result) =
                            this.matrix_job.as_ref().and_then(|job| job.try_take())
                        else {
                            return this.matrix_job.is_some();
                        };
                        match result {
                            Ok(MatrixJobResult::PrepareReady) => {
                                if let Some(job) = this.matrix_job.as_mut() { job.stage = MatrixJobStage::Prepare; }
                                this.status = "等待准备，按住小键盘 / 再松开 * 开始扫描".to_owned();
                                cx.notify();
                                return true;
                            }
                            Ok(MatrixJobResult::ManualReady(count)) => {
                                if let Some(job) = this.matrix_job.as_mut() {
                                    job.stage = MatrixJobStage::Manual;
                                }
                                this.status = format!(
                                    "手动筛选：{count} 个地址。松 + 筛变化，松 - 筛未变化；下一步生成候选，上一步返回待命"
                                );
                                cx.notify();
                                return true;
                            }
                            Ok(MatrixJobResult::ManualFiltered { count, changed }) => {
                                this.status = format!(
                                    "{}筛选完成：{count} 个地址，下一步生成候选，上一步返回待命",
                                    if changed { "变化" } else { "未变化" }
                                );
                                cx.notify();
                                return true;
                            }
                            Ok(MatrixJobResult::Scanned(candidates)) => {
                                let manual_job = this.matrix_job.take();
                                if candidates.is_empty() {
                                    this.matrix_calibration = None;
                                    this.status = "矩阵地址失败：没有剩余候选地址".to_owned();
                                    this.overlay.set_shapes(matrix_status_shapes(
                                        "矩阵地址失败，筛选已中止",
                                        None,
                                        None,
                                    ));
                                    this.overlay.set_enabled(true);
                                    cx.notify();
                                    return false;
                                }
                                let count = candidates.len();
                                if let Some(state) = this.matrix_calibration.as_mut() {
                                    state.manual_job = manual_job;
                                    state.candidates = candidates;
                                    state.preview_ready = false;
                                    state.quad_validation_started = false;
                                    state.quad_history.clear();
                                    state.validation_start = 0;
                                    state.flow_generation = state.flow_generation.wrapping_add(1);
                                }
                                this.status = format!(
                                    "筛选到 {count} 个地址：移动并稳定后进入下一步验证，或上一步返回手动筛选"
                                );
                                this.wait_for_player_move_and_start_manual_validation(cx);
                            }
                            Ok(MatrixJobResult::ValidationBack(candidates)) => {
                                this.matrix_job = None;
                                if let Some(state) = this.matrix_calibration.as_mut() {
                                    state.candidates = candidates;
                                    state.quad_history.clear();
                                    state.validation_start = 0;
                                    state.quad_validation_started = false;
                                    state.preview_ready = false;
                                    state.flow_generation = state.flow_generation.wrapping_add(1);
                                }
                                this.status = "已返回等待验证，上一步可返回手动筛选".to_owned();
                                this.wait_for_player_move_and_start_manual_validation(cx);
                            }
                            Err(error) => {
                                this.matrix_job = None;
                                this.matrix_calibration = None;
                                this.status = format!("矩阵地址失败：{error}");
                            }
                            Ok(MatrixJobResult::Filtered { candidates, history }) => {
                                this.matrix_job = None;
                                if candidates.is_empty() {
                                    this.matrix_calibration = None;
                                    this.status = "矩阵地址失败：没有剩余候选地址".to_owned();
                                    this.overlay.set_shapes(matrix_status_shapes(
                                        "矩阵地址失败，筛选已中止",
                                        None,
                                        None,
                                    ));
                                    this.overlay.set_enabled(true);
                                    cx.notify();
                                    return false;
                                }
                                let count = candidates.len();
                                if let Some(state) = this.matrix_calibration.as_mut() {
                                    state.candidates = candidates;
                                    state.quad_history = history;
                                    state.preview_index = 0;
                                    state.preview_ready = true;
                                    if let Some(candidate) = state.candidates.first().cloned() {
                                        let target = state.target_node;
                                        let _ = this.apply_matrix_candidate(target, candidate);
                                    }
                                }
                                this.status = format!(
                                    "四角验证完成：{count} 个地址，松 +/- 切换；下一步确认，上一步返回最后一轮验证"
                                );
                                this.start_matrix_preview(cx);
                            }
                        }
                        cx.notify();
                        false
                    })
                    .unwrap_or(false);
                if !keep_polling {
                    break;
                }
            }
        })
        .detach();
    }

    fn apply_matrix_candidate(
        &mut self,
        finder_node: u64,
        candidate: crate::hack::MatrixCandidate,
    ) -> Result<String, String> {
        if self.input_node(finder_node, "handle").is_none() {
            return Err("相机矩阵查找缺少进程句柄输入".to_owned());
        }
        let offsets = candidate
            .offsets
            .iter()
            .map(|offset| format!("0x{offset:X}"))
            .collect::<Vec<_>>()
            .join(", ");
        let address = candidate.absolute_base;
        let Some(node) = self.graph.node_mut(finder_node) else {
            return Err("相机矩阵查找节点不存在".to_owned());
        };
        let NodeKind::MatrixFinder {
            address: current_address,
            offsets: current_offsets,
        } = &mut node.kind
        else {
            return Err("目标节点不是相机矩阵查找".to_owned());
        };
        *current_address = address as u64;
        *current_offsets = offsets.clone();
        self.selected = Some(finder_node);
        self.selected_nodes.clear();
        self.selected_nodes.insert(finder_node);
        self.sync_runtime_graph();
        self.overlay.update_graph(&self.graph);
        let suffix = if offsets.is_empty() {
            format!(" + 0x{address:X}")
        } else {
            format!(" + 0x{address:X} → {offsets}")
        };
        let match_text = candidate
            .camera_error
            .map(|error| format!(" · 自身坐标误差 {error:.2}"))
            .unwrap_or_default();
        Ok(format!(
            "已找到矩阵：{}{}{}",
            candidate.module, suffix, match_text
        ))
    }

    fn start_matrix_preview(&mut self, cx: &mut Context<Self>) {
        self.update_matrix_preview(cx);
        self.poll_matrix_preview_keys(cx);
    }

    fn matrix_preview_flow(&mut self, action: MatrixFlowAction, cx: &mut Context<Self>) {
        if action == MatrixFlowAction::Previous {
            if let Some(state) = self.matrix_calibration.as_mut() {
                state.preview_ready = false;
                state.quad_validation_started = false;
                state.validation_start = 3;
            }
            self.start_quad_validation(cx);
            if self.matrix_job.is_none() {
                if let Some(state) = self.matrix_calibration.as_mut() {
                    state.preview_ready = true;
                }
                self.update_matrix_preview(cx);
            }
        } else {
            let candidate = self.matrix_calibration.as_ref().and_then(|state| {
                state
                    .candidates
                    .get(state.preview_index)
                    .cloned()
                    .map(|candidate| (state.target_node, candidate))
            });
            if let Some((target, candidate)) = candidate {
                let address = candidate.matrix_address;
                if let Err(error) = self.apply_matrix_candidate(target, candidate) {
                    self.status = error;
                    cx.notify();
                    return;
                }
                if let Some(state) = self.matrix_calibration.take() {
                    state.cancel.store(true, Ordering::Release);
                }
                self.overlay.set_shapes(Vec::new());
                self.overlay.set_enabled(false);
                self.status = format!("已确认相机矩阵地址 0x{address:X}");
            }
        }
        cx.notify();
    }

    fn select_matrix_preview(&mut self, next: bool, cx: &mut Context<Self>) {
        let Some((target_node, candidate, index, count)) = self
            .matrix_calibration
            .as_mut()
            .filter(|state| state.preview_ready && !state.candidates.is_empty())
            .map(|state| {
                if next {
                    state.preview_index = (state.preview_index + 1) % state.candidates.len();
                } else {
                    state.preview_index =
                        (state.preview_index + state.candidates.len() - 1) % state.candidates.len();
                }
                (
                    state.target_node,
                    state.candidates[state.preview_index].clone(),
                    state.preview_index,
                    state.candidates.len(),
                )
            })
        else {
            return;
        };
        let _ = self.apply_matrix_candidate(target_node, candidate.clone());
        self.status = format!(
            "剩余 {} 个 · {}/{} · 0x{:X}",
            count,
            index + 1,
            count,
            candidate.matrix_address
        );
        self.update_matrix_preview(cx);
        cx.notify();
    }

    fn update_matrix_preview(&mut self, cx: &mut Context<Self>) {
        let Some((pid, camera_node, candidate, original_position, index, count)) =
            self.matrix_calibration.as_ref().and_then(|state| {
                state.preview_ready.then_some((
                    state.pid,
                    state.camera_node,
                    state.candidates.get(state.preview_index).cloned(),
                    state.original_position,
                    state.preview_index,
                    state.candidates.len(),
                ))
            })
        else {
            self.overlay.set_shapes(Vec::new());
            self.overlay.set_enabled(false);
            return;
        };
        let live_position = self.read_camera_position(camera_node, pid).ok();
        if let (Some(position), Some(state)) = (live_position, self.matrix_calibration.as_mut()) {
            state.current_position = Some(position);
        }
        let player_position = live_position.or_else(|| {
            self.matrix_calibration
                .as_ref()
                .and_then(|state| state.current_position)
        });
        let current_address = self
            .matrix_calibration
            .as_ref()
            .and_then(|state| state.candidates.get(state.preview_index))
            .map(|candidate| candidate.matrix_address);
        let guide = current_matrix_guide_rect(pid);
        let mut shapes = matrix_flow_help(
            matrix_quad_guide_shapes(
                "矩阵预览 · 剩余地址",
                count,
                current_address,
                player_position,
                guide,
                None,
            ),
            "松 -/+ 切换候选 · 下一步确认地址 · 上一步返回最后一轮验证",
            pid,
        );
        match candidate {
            Some(candidate) => {
                match crate::hack::project_matrix_candidate(pid, &candidate, original_position) {
                    Ok((screen_x, screen_y, screen_width, screen_height)) => {
                        let x = screen_x / screen_width * 100.0;
                        let y = screen_y / screen_height * 100.0;
                        if (0.0..=100.0).contains(&x) && (0.0..=100.0).contains(&y) {
                            shapes.push(OverlayShape::Line {
                                x1: guide.left,
                                y1: guide.top,
                                x2: x,
                                y2: y,
                                thickness: 1.0,
                                color: 0x99FFD34D,
                            });
                            shapes.push(OverlayShape::Circle {
                                x,
                                y,
                                radius: 10.0 / screen_height * 100.0,
                                filled: false,
                                color: 0xFFFFD34D,
                            });
                            shapes.push(OverlayShape::OutlinedText {
                                x: (x + 2.0).clamp(0.0, 96.0),
                                y: (y - 2.5).clamp(0.0, 96.0),
                                size: 13.0,
                                text: format!(
                                    "{}/{}  0x{:X}",
                                    index + 1,
                                    count,
                                    candidate.matrix_address
                                ),
                                color: 0xFFFFD34D,
                            });
                        }
                    }
                    Err(error) => shapes.push(OverlayShape::OutlinedText {
                        x: 2.0,
                        y: 6.0,
                        size: 14.0,
                        text: format!("矩阵 {} 绘制失败：{error}", index + 1),
                        color: 0xFFFF5C6C,
                    }),
                }
            }
            None => shapes.push(OverlayShape::OutlinedText {
                x: 2.0,
                y: 6.0,
                size: 14.0,
                text: "没有剩余地址".to_owned(),
                color: 0xFFFF5C6C,
            }),
        }
        self.overlay.set_shapes(shapes);
        self.overlay.set_enabled(true);
        let _ = cx;
    }

    fn poll_matrix_preview_keys(&mut self, cx: &mut Context<Self>) {
        let Some(preview_cancel) = self
            .matrix_calibration
            .as_ref()
            .map(|state| Arc::clone(&state.cancel))
        else {
            return;
        };
        let mut keys = MatrixFlowKeys::current();
        let mut plus_down = target_finder_add_down();
        let mut minus_down = target_finder_subtract_down();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            loop {
                executor.timer(std::time::Duration::from_millis(16)).await;
                let keep_polling = this
                    .update(cx, |this, cx| {
                        if preview_cancel.load(Ordering::Acquire)
                            || !this
                                .matrix_calibration
                                .as_ref()
                                .is_some_and(|state| Arc::ptr_eq(&state.cancel, &preview_cancel))
                        {
                            return false;
                        }
                        let previewing = this
                            .matrix_calibration
                            .as_ref()
                            .is_some_and(|state| state.preview_ready);
                        if !previewing {
                            return false;
                        }
                        let action = keys.poll();
                        let plus = target_finder_add_down();
                        let minus = target_finder_subtract_down();
                        if finder_keys_blocked() {
                            plus_down = plus;
                            minus_down = minus;
                            return true;
                        }
                        if let Some(action) = action {
                            this.matrix_preview_flow(action, cx);
                            return this
                                .matrix_calibration
                                .as_ref()
                                .is_some_and(|state| state.preview_ready);
                        }
                        if !keys.divide && !keys.multiply && plus_down && !plus {
                            voice::key_feedback();
                            this.select_matrix_preview(true, cx);
                        }
                        if !keys.divide && !keys.multiply && minus_down && !minus {
                            voice::key_feedback();
                            this.select_matrix_preview(false, cx);
                        }
                        this.update_matrix_preview(cx);
                        plus_down = plus;
                        minus_down = minus;
                        true
                    })
                    .unwrap_or(false);
                if !keep_polling {
                    break;
                }
            }
        })
        .detach();
    }

    fn choose_process(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(node_id) = self.process_picker_node else {
            return;
        };
        let Some(node) = self.graph.node_mut(node_id) else {
            self.close_process_picker(window, cx);
            return;
        };
        let NodeKind::Process { name: current, .. } = &mut node.kind else {
            self.close_process_picker(window, cx);
            return;
        };
        *current = name.to_owned();
        self.status = format!("已选择进程 {name}");
        self.close_process_picker(window, cx);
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
        let left = self.pan_x + (node.x + node.width()) * zoom + 10.0;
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
                            this.open_color_picker(node_id, target, left, top, window, cx);
                            cx.stop_propagation();
                        }),
                    ),
            )
            .into_any_element()
    }

    fn toggle_circle_filled(&mut self, id: u64, cx: &mut Context<Self>) {
        if let Some(node) = self.graph.node_mut(id) {
            if let NodeKind::CircleOverlay { filled, .. } = &mut node.kind {
                *filled = !*filled;
            }
        }
        self.overlay.update_graph(&self.graph);
        self.sync_runtime_graph();
        cx.notify();
    }

    fn choose_image_path(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        self.pick_image(id, window, cx, |kind, text| {
            if let NodeKind::ImageOverlay { path, .. } = kind {
                *path = text;
            }
        });
    }
    fn pick_image(
        &self,
        id: u64,
        window: &Window,
        cx: &mut Context<Self>,
        apply: fn(&mut NodeKind, String),
    ) {
        let dialog = rfd::AsyncFileDialog::new()
            .set_parent(window)
            .add_filter("图片", &["png", "jpg", "jpeg", "bmp", "gif", "webp"]);
        cx.spawn(async move |this, cx| {
            let _guard = crate::ui_dialog::DialogGuard::new();
            let Some(file) = dialog.pick_file().await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                let Some(node) = this.graph.node_mut(id) else {
                    return;
                };
                apply(&mut node.kind, file.path().to_string_lossy().into_owned());
                this.editing_field = None;
                this.overlay.update_graph(&this.graph);
                this.sync_runtime_graph();
                this.status = "图片路径已更新".to_owned();
                cx.notify();
            });
        })
        .detach();
    }

    fn node_color(&self, node_id: u64, target: ColorTarget) -> Option<u32> {
        let node = self.graph.node(node_id)?;
        match (&node.kind, target) {
            (NodeKind::BoxOverlay { color, .. }, ColorTarget::Box) => Some(*color),
            (NodeKind::Crosshair { color, .. }, ColorTarget::Crosshair) => Some(*color),
            (NodeKind::FillRect { color, .. }, ColorTarget::FillRect) => Some(*color),
            (NodeKind::LineOverlay { color, .. }, ColorTarget::Line) => Some(*color),
            (NodeKind::CurveOverlay { color, .. }, ColorTarget::Curve) => Some(*color),
            (NodeKind::CircleOverlay { color, .. }, ColorTarget::Circle) => Some(*color),
            (NodeKind::TextOverlay { color, .. }, ColorTarget::Text) => Some(*color),
            (NodeKind::Group { color, .. }, ColorTarget::Group) => Some(*color),
            _ => None,
        }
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
        let color = self.node_color(node_id, target).unwrap_or(0xFF_FFFFFF);
        let (hue, saturation, value) = rgb_to_hsv(color);
        self.editing_field = None;
        self.palette_open = false;
        self.color_picker = Some(ColorPickerState {
            node_id,
            target,
            left,
            top,
            hue,
            saturation,
            value,
            alpha: color_alpha_byte(color) as f32 / 255.0,
        });
        self.color_input.update(cx, |input, cx| {
            input.set_content_silent(format_hex_color(color), cx);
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
        let color = normalize_argb(color);
        let Some(node) = self.graph.node_mut(node_id) else {
            return;
        };
        let updated = match (&mut node.kind, target) {
            (NodeKind::BoxOverlay { color: current, .. }, ColorTarget::Box) => {
                *current = color;
                true
            }
            (NodeKind::Crosshair { color: current, .. }, ColorTarget::Crosshair) => {
                *current = color;
                true
            }
            (NodeKind::FillRect { color: current, .. }, ColorTarget::FillRect) => {
                *current = color;
                true
            }
            (NodeKind::LineOverlay { color: current, .. }, ColorTarget::Line) => {
                *current = color;
                true
            }
            (NodeKind::CurveOverlay { color: current, .. }, ColorTarget::Curve) => {
                *current = color;
                true
            }
            (NodeKind::CircleOverlay { color: current, .. }, ColorTarget::Circle) => {
                *current = color;
                true
            }
            (NodeKind::TextOverlay { color: current, .. }, ColorTarget::Text) => {
                *current = color;
                true
            }
            (NodeKind::Group { color: current, .. }, ColorTarget::Group) => {
                *current = color;
                true
            }
            _ => false,
        };
        if updated {
            self.overlay.update_graph(&self.graph);
            self.sync_runtime_graph();
            cx.notify();
        }
    }

    fn picker_apply(&mut self, cx: &mut Context<Self>) {
        let Some(picker) = self.color_picker else {
            return;
        };
        let rgb = hsv_to_rgb(picker.hue, picker.saturation, picker.value);
        let alpha = (picker.alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
        let color = argb(rgb, alpha);
        self.set_color(picker.node_id, picker.target, color, cx);
        self.color_input.update(cx, |input, cx| {
            input.set_content_silent(format_hex_color(color), cx);
        });
    }

    fn picker_drag_update(
        &mut self,
        area: PickerArea,
        pointer: (f32, f32),
        cx: &mut Context<Self>,
    ) {
        let Some(mut picker) = self.color_picker else {
            return;
        };
        match area {
            PickerArea::Wheel => {
                let center = (
                    picker.left + PICKER_WHEEL_CENTER_X,
                    picker.top + PICKER_WHEEL_CENTER_Y,
                );
                let dx = pointer.0 - center.0;
                let dy = pointer.1 - center.1;
                if dx.abs() + dy.abs() > 0.5 {
                    picker.hue = (dy.atan2(dx) / std::f32::consts::TAU).rem_euclid(1.0);
                }
            }
            PickerArea::Square => {
                let left = picker.left + PICKER_SQUARE_LEFT;
                let top = picker.top + PICKER_SQUARE_TOP;
                picker.saturation = ((pointer.0 - left) / PICKER_SQUARE_SIZE).clamp(0.0, 1.0);
                picker.value = 1.0 - ((pointer.1 - top) / PICKER_SQUARE_SIZE).clamp(0.0, 1.0);
            }
            PickerArea::Hue => picker.hue = picker_bar_ratio(picker.left, pointer.0),
            PickerArea::Saturation => {
                picker.saturation = picker_bar_ratio(picker.left, pointer.0);
            }
            PickerArea::Value => picker.value = picker_bar_ratio(picker.left, pointer.0),
            PickerArea::Alpha => picker.alpha = picker_bar_ratio(picker.left, pointer.0),
        }
        self.color_picker = Some(picker);
        self.picker_apply(cx);
    }

    fn picker_bar_row(
        &self,
        picker: ColorPickerState,
        area: PickerArea,
        label: &str,
        content: AnyElement,
        ratio: f32,
        value_text: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let knob_left = (PICKER_BAR_WIDTH - 12.0) * ratio.clamp(0.0, 1.0);
        div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .w(px(18.0))
                    .text_size(px(10.0))
                    .text_color(rgb(COLOR_MUTED))
                    .child(label.to_owned()),
            )
            .child(
                div()
                    .id(format!("picker-bar-{}", area as usize))
                    .relative()
                    .w(px(PICKER_BAR_WIDTH))
                    .h(px(14.0))
                    .rounded(px(4.0))
                    .overflow_hidden()
                    .cursor_pointer()
                    .child(content)
                    .child(
                        div()
                            .absolute()
                            .left(px(knob_left))
                            .top(px(1.0))
                            .w(px(12.0))
                            .h(px(12.0))
                            .rounded(px(3.0))
                            .border_2()
                            .border_color(rgb(0xFFFFFF))
                            .bg(rgb(hsv_to_rgb(picker.hue, picker.saturation, picker.value))),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, event, _, cx| {
                            let pointer = this.canvas_position(event);
                            this.drag = Some(DragMode::ColorPicker { area });
                            this.picker_drag_update(area, pointer, cx);
                            cx.stop_propagation();
                        }),
                    ),
            )
            .child(
                div()
                    .w(px(40.0))
                    .flex()
                    .justify_end()
                    .text_size(px(10.0))
                    .text_color(rgb(COLOR_TEXT))
                    .child(value_text.to_owned()),
            )
            .into_any_element()
    }

    fn render_color_picker(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(picker) = self.color_picker else {
            return div().into_any_element();
        };
        let hue_color = hsv_to_rgb(picker.hue, 1.0, 1.0);
        let current_color = argb(
            hsv_to_rgb(picker.hue, picker.saturation, picker.value),
            (picker.alpha.clamp(0.0, 1.0) * 255.0).round() as u8,
        );

        // 色轮 + 内部 SV 方块
        let wheel = canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                paint_color_wheel(bounds, picker, window);
            },
        )
        .w(px(PICKER_WHEEL_SIZE))
        .h(px(PICKER_WHEEL_SIZE));
        let sv_square = div()
            .absolute()
            .left(px(PICKER_SQUARE_INSET))
            .top(px(PICKER_SQUARE_INSET))
            .w(px(PICKER_SQUARE_SIZE))
            .h(px(PICKER_SQUARE_SIZE))
            .rounded(px(2.0))
            .bg(rgb(hue_color))
            .child(
                div()
                    .absolute()
                    .left(px(0.0))
                    .top(px(0.0))
                    .w_full()
                    .h_full()
                    .bg(linear_gradient(
                        90.0,
                        linear_color_stop(rgba(0xFFFFFFFF), 0.0),
                        linear_color_stop(rgba(0xFFFFFF00), 1.0),
                    )),
            )
            .child(
                div()
                    .absolute()
                    .left(px(0.0))
                    .top(px(0.0))
                    .w_full()
                    .h_full()
                    .bg(linear_gradient(
                        180.0,
                        linear_color_stop(rgba(0x00000000), 0.0),
                        linear_color_stop(rgba(0x000000FF), 1.0),
                    )),
            )
            .child(
                div()
                    .absolute()
                    .left(px(picker.saturation * PICKER_SQUARE_SIZE - 6.0))
                    .top(px((1.0 - picker.value) * PICKER_SQUARE_SIZE - 6.0))
                    .w(px(12.0))
                    .h(px(12.0))
                    .rounded_full()
                    .border_2()
                    .border_color(rgb(0xFFFFFF))
                    .bg(rgb(rgb_parts(current_color))),
            );
        let wheel_area = div()
            .relative()
            .w(px(PICKER_WHEEL_SIZE))
            .h(px(PICKER_WHEEL_SIZE))
            .child(wheel)
            .child(sv_square)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event, _, cx| {
                    let pointer = this.canvas_position(event);
                    let Some(picker) = this.color_picker else {
                        return;
                    };
                    let local_x = pointer.0 - (picker.left + PICKER_PAD);
                    let local_y = pointer.1 - (picker.top + PICKER_WHEEL_TOP);
                    let square_right = PICKER_SQUARE_LEFT + PICKER_SQUARE_SIZE;
                    let square_bottom = PICKER_SQUARE_TOP - PICKER_WHEEL_TOP + PICKER_SQUARE_SIZE;
                    let area = if local_x >= PICKER_SQUARE_LEFT
                        && local_x <= square_right
                        && local_y >= PICKER_SQUARE_TOP - PICKER_WHEEL_TOP
                        && local_y <= square_bottom
                    {
                        PickerArea::Square
                    } else {
                        PickerArea::Wheel
                    };
                    this.drag = Some(DragMode::ColorPicker { area });
                    this.picker_drag_update(area, pointer, cx);
                    cx.stop_propagation();
                }),
            );

        // 渐变条
        let hue_ratio = picker.hue;
        let mut hue_bar = div()
            .absolute()
            .left(px(0.0))
            .top(px(0.0))
            .w_full()
            .h_full()
            .flex();
        for index in 0..6 {
            let start = index as f32 / 6.0;
            let end = (index + 1) as f32 / 6.0;
            hue_bar = hue_bar.child(div().flex_1().h_full().bg(linear_gradient(
                90.0,
                linear_color_stop(hsla(start, 0.9, 0.55, 1.0), 0.0),
                linear_color_stop(hsla(end, 0.9, 0.55, 1.0), 1.0),
            )));
        }
        let saturation_bar = div()
            .absolute()
            .left(px(0.0))
            .top(px(0.0))
            .w_full()
            .h_full()
            .bg(linear_gradient(
                90.0,
                linear_color_stop(rgba(0xFFFFFFFF), 0.0),
                linear_color_stop(hsla(picker.hue, 1.0, 0.5, 1.0), 1.0),
            ));
        let value_bar = div()
            .absolute()
            .left(px(0.0))
            .top(px(0.0))
            .w_full()
            .h_full()
            .bg(linear_gradient(
                90.0,
                linear_color_stop(rgba(0x000000FF), 0.0),
                linear_color_stop(hsla(picker.hue, 1.0, 0.5, 1.0), 1.0),
            ));
        let alpha_bar = div()
            .absolute()
            .left(px(0.0))
            .top(px(0.0))
            .w_full()
            .h_full()
            .bg(checkerboard(rgba(0xB4B4B4FF), 6.0))
            .child(
                div()
                    .absolute()
                    .left(px(0.0))
                    .top(px(0.0))
                    .w_full()
                    .h_full()
                    .bg(linear_gradient(
                        90.0,
                        linear_color_stop(hsla(picker.hue, picker.saturation, 0.5, 0.0), 0.0),
                        linear_color_stop(hsla(picker.hue, picker.saturation, 0.5, 1.0), 1.0),
                    )),
            );

        let brightness = |this: &mut Self, factor: f32, cx: &mut Context<Self>| {
            if let Some(mut picker) = this.color_picker {
                picker.value = (picker.value * factor).clamp(0.02, 1.0);
                this.color_picker = Some(picker);
                this.picker_apply(cx);
            }
        };
        let mut presets = div().w_full().flex().items_center().gap(px(4.0));
        let preset_labels = ["-2", "-1", "", "+1", "+2"];
        let preset_factors = [0.5_f32, 0.78, 1.0, 1.28, 1.6];
        for (index, (label, factor)) in preset_labels
            .into_iter()
            .zip(preset_factors.into_iter())
            .enumerate()
        {
            let factor = factor;
            if label.is_empty() {
                presets = presets.child(
                    div()
                        .flex_1()
                        .h(px(28.0))
                        .rounded(px(4.0))
                        .border_2()
                        .border_color(rgb(0xFFFFFF))
                        .bg(rgb(rgb_parts(current_color))),
                );
            } else {
                presets = presets.child(
                    div()
                        .id(format!("picker-brightness-{index}"))
                        .flex_1()
                        .h(px(28.0))
                        .rounded(px(4.0))
                        .border_1()
                        .border_color(rgb(COLOR_BORDER))
                        .bg(rgb(0x1B2028))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(10.0))
                        .text_color(rgb(0xC6D0DE))
                        .cursor_pointer()
                        .hover(|style| style.bg(rgb(0x262E3A)))
                        .child(label)
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                brightness(this, factor, cx);
                                cx.stop_propagation();
                            }),
                        ),
                );
            }
        }

        let swatches = [
            0xE37676, 0xE8966A, 0xE8C46A, 0x8FCE6A, 0x59C98E, 0x4FD6C0, 0x34D4E5, 0x4C9AFF,
            0x7A8CFF, 0xA970FF, 0xD66CF0, 0xF06CC8, 0xFFFFFF, 0xB6BFCB, 0x6E7887, 0x20262F,
        ];
        let mut swatch_grid = div().w_full().flex().flex_wrap().gap(px(4.0));
        for (index, color) in swatches.into_iter().enumerate() {
            swatch_grid = swatch_grid.child(
                div()
                    .id(format!("picker-swatch-{index}"))
                    .w(px(21.0))
                    .h(px(21.0))
                    .rounded(px(4.0))
                    .border_1()
                    .border_color(rgb(0x39445A))
                    .bg(rgb(color))
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            let color = 0xFF00_0000 | color;
                            let (hue, saturation, value) = rgb_to_hsv(color);
                            if let Some(mut picker) = this.color_picker {
                                picker.hue = hue;
                                picker.saturation = saturation;
                                picker.value = value;
                                this.color_picker = Some(picker);
                                this.picker_apply(cx);
                            }
                            cx.stop_propagation();
                        }),
                    ),
            );
        }

        div()
            .absolute()
            .left(px(picker.left))
            .top(px(picker.top))
            .w(px(PICKER_WIDTH))
            .p(px(PICKER_PAD))
            .flex()
            .flex_col()
            .rounded(px(12.0))
            .border_1()
            .border_color(rgb(0x39445A))
            .bg(rgb(0x1E1E1E))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _, _, cx| cx.stop_propagation()),
            )
            .child(
                div()
                    .h(px(26.0))
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(7.0))
                            .child(div().w(px(8.0)).h(px(8.0)).rounded_full().bg(rgb(0xE37676)))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(rgb(0xE8E8E8))
                                    .child("HDR 颜色"),
                            ),
                    )
                    .child(
                        div()
                            .w(px(64.0))
                            .h(px(20.0))
                            .rounded(px(4.0))
                            .border_1()
                            .border_color(rgb(0xFFFFFF).opacity(0.35))
                            .bg(rgb(rgb_parts(current_color))),
                    ),
            )
            .child(div().h(px(8.0)))
            .child(wheel_area)
            .child(div().h(px(10.0)))
            .child(
                div()
                    .w_full()
                    .h(px(20.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .h(px(20.0))
                            .px(px(8.0))
                            .rounded(px(4.0))
                            .bg(rgb(0x2A2A2A))
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .text_size(px(10.0))
                            .text_color(rgb(0xD8D8D8))
                            .child("HSV")
                            .child(
                                div()
                                    .text_size(px(9.0))
                                    .text_color(rgb(0x9A9A9A))
                                    .child("▾"),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(9.0))
                            .text_color(rgb(0x9A9A9A))
                            .child(format!(
                                "H {:.0}°  S {:.0}%  V {:.0}%  A {:.0}%",
                                picker.hue * 360.0,
                                picker.saturation * 100.0,
                                picker.value * 100.0,
                                picker.alpha * 100.0
                            )),
                    ),
            )
            .child(div().h(px(6.0)))
            .child(self.picker_bar_row(
                picker,
                PickerArea::Hue,
                "H",
                hue_bar.into_any_element(),
                hue_ratio,
                &format!("{:.0}", picker.hue * 360.0),
                cx,
            ))
            .child(div().h(px(6.0)))
            .child(self.picker_bar_row(
                picker,
                PickerArea::Saturation,
                "S",
                saturation_bar.into_any_element(),
                picker.saturation,
                &format!("{:.0}", picker.saturation * 100.0),
                cx,
            ))
            .child(div().h(px(6.0)))
            .child(self.picker_bar_row(
                picker,
                PickerArea::Value,
                "V",
                value_bar.into_any_element(),
                picker.value,
                &format!("{:.0}", picker.value * 100.0),
                cx,
            ))
            .child(div().h(px(6.0)))
            .child(self.picker_bar_row(
                picker,
                PickerArea::Alpha,
                "A",
                alpha_bar.into_any_element(),
                picker.alpha,
                &format!("{:.0}", picker.alpha * 100.0),
                cx,
            ))
            .child(div().h(px(8.0)))
            .child(presets)
            .child(div().h(px(8.0)))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(10.0))
                            .text_color(rgb(0x9A9A9A))
                            .child("色板"),
                    )
                    .child(
                        div()
                            .text_size(px(9.0))
                            .text_color(rgb(0x6E6E6E))
                            .child("点击套用"),
                    ),
            )
            .child(div().h(px(5.0)))
            .child(swatch_grid)
            .child(div().h(px(8.0)))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        input(&self.color_input, cx)
                            .flex_1()
                            .h(px(28.0))
                            .px(px(7.0))
                            .rounded(px(5.0))
                            .border_1()
                            .border_color(rgb(0x3C3C3C))
                            .bg(rgb(0x141414))
                            .text_size(px(11.0))
                            .text_color(rgb(0xE8E8E8)),
                    )
                    .child(button("picker-apply", "应用").on_click(cx.listener(
                        |this, _, _, cx| {
                            let text = this.color_input.read(cx).content().to_owned();
                            if let Some(color) = parse_color(&text) {
                                if let Some(mut picker) = this.color_picker {
                                    let (hue, saturation, value) = rgb_to_hsv(color);
                                    picker.hue = hue;
                                    picker.saturation = saturation;
                                    picker.value = value;
                                    picker.alpha = color_alpha_byte(color) as f32 / 255.0;
                                    this.color_picker = Some(picker);
                                    this.picker_apply(cx);
                                }
                            } else {
                                this.status = "颜色格式无效".to_owned();
                                cx.notify();
                            }
                        },
                    )))
                    .child(button("picker-close", "完成").on_click(cx.listener(
                        |this, _, _, cx| {
                            this.color_picker = None;
                            cx.notify();
                        },
                    ))),
            )
            .into_any_element()
    }

    fn node_menu_catalog() -> Vec<(&'static str, &'static str, &'static str, NodeKind)> {
        let mut catalog = vec![
            ("流程", "start", "开始", NodeKind::Start),
            ("流程", "loop", "循环", NodeKind::Loop { outputs: 1 }),
            (
                "流程",
                "flow_dispatch",
                "流程分发",
                NodeKind::FlowDispatch { outputs: 2 },
            ),
            (
                "流程",
                "result_dispatch",
                "结果分发",
                NodeKind::ResultDispatch { outputs: 2 },
            ),
            (
                "流程",
                "constant",
                "常量输出",
                NodeKind::Constant {
                    value_type: ValueType::F32,
                    value: "0".to_owned(),
                    count: 1,
                },
            ),
            (
                "流程",
                "group",
                "分组备注",
                NodeKind::Group {
                    title: "分组备注".to_owned(),
                    width: 760.0,
                    height: 520.0,
                    color: 0xFF7E8CE0,
                },
            ),
            (
                "工具类",
                "base_finder",
                "找基址",
                NodeKind::BaseFinder {
                    settings: Default::default(),
                },
            ),
            (
                "工具类",
                "matrix_finder",
                "相机矩阵查找",
                NodeKind::MatrixFinder {
                    address: 0,
                    offsets: String::new(),
                },
            ),
            (
                "工具类",
                "target_finder",
                "找目标坐标",
                NodeKind::TargetFinder {
                    address: 0,
                    offsets: String::new(),
                    mode: TargetFinderMode::Trail,
                    radius: 500.0,
                    center_range: 50.0,
                },
            ),
            (
                "工具类",
                "self_finder",
                "找自身坐标",
                NodeKind::SelfFinder {
                    address: 0,
                    offsets: String::new(),
                },
            ),
            (
                "进程与模块",
                "process",
                "查找进程",
                NodeKind::Process {
                    name: "cstrike_win64.exe".to_owned(),
                    handle_outputs: 1,
                },
            ),
            (
                "进程与模块",
                "handle_dispatch",
                "句柄分发",
                NodeKind::HandleDispatch { outputs: 2 },
            ),
            (
                "进程与模块",
                "module",
                "获取模块",
                NodeKind::Module {
                    module: "server.dll".to_owned(),
                },
            ),
            (
                "进程与模块",
                "game_window",
                "获取游戏窗口",
                NodeKind::GameWindow,
            ),
            (
                "内存",
                "read_memory",
                "读取内存链",
                NodeKind::ReadMemory {
                    address: 0,
                    offsets: "0x0".to_owned(),
                    size: 4,
                    value_type: ValueType::U32,
                    count: 1,
                },
            ),
            (
                "内存",
                "world_to_screen",
                "世界坐标转屏幕",
                NodeKind::WorldToScreen {
                    width: 50.0,
                    height: 100.0,
                },
            ),
            (
                "内存",
                "write_memory",
                "写入内存链",
                NodeKind::WriteMemory {
                    address: 0,
                    offsets: "0x0".to_owned(),
                    value_type: ValueType::U32,
                    value: "0".to_owned(),
                },
            ),
            (
                "绘制图形",
                "box_overlay",
                "绘制方框",
                NodeKind::BoxOverlay {
                    x: 40.0,
                    y: 25.0,
                    width: 20.0,
                    height: 50.0,
                    color: 0xFF78B5FF,
                },
            ),
            (
                "绘制图形",
                "fill_rect",
                "绘制矩形",
                NodeKind::FillRect {
                    x: 40.0,
                    y: 25.0,
                    width: 20.0,
                    height: 30.0,
                    color: 0xFFE8C46A,
                },
            ),
            (
                "绘制图形",
                "line",
                "绘制线条",
                NodeKind::LineOverlay {
                    x1: 20.0,
                    y1: 20.0,
                    x2: 80.0,
                    y2: 80.0,
                    thickness: 2.0,
                    color: 0xFFFF5A5A,
                },
            ),
            (
                "绘制图形",
                "curve",
                "绘制曲线",
                NodeKind::CurveOverlay {
                    points: "10,80;30,20;70,20;90,80".to_owned(),
                    thickness: 2.0,
                    color: 0xFF59C98E,
                },
            ),
            (
                "绘制图形",
                "circle",
                "绘制圆形",
                NodeKind::CircleOverlay {
                    x: 50.0,
                    y: 50.0,
                    radius: 10.0,
                    filled: false,
                    color: 0xFFFFD34D,
                },
            ),
            (
                "绘制图形",
                "crosshair",
                "绘制准星",
                NodeKind::Crosshair {
                    size: 18.0,
                    color: 0xFF59C98E,
                },
            ),
            (
                "文字与图片",
                "text",
                "绘制文字",
                NodeKind::TextOverlay {
                    x: 42.0,
                    y: 20.0,
                    size: 18.0,
                    text: "文本".to_owned(),
                    color: 0xFFFFFFFF,
                },
            ),
            (
                "文字与图片",
                "image",
                "绘制图片",
                NodeKind::ImageOverlay {
                    x: 40.0,
                    y: 20.0,
                    width: 20.0,
                    height: 20.0,
                    path: String::new(),
                    alpha: 100.0,
                },
            ),
            (
                "文字与图片",
                "comment",
                "注释",
                NodeKind::Comment {
                    text: "说明".to_owned(),
                },
            ),
        ];
        automation::append_catalog(&mut catalog);
        catalog
    }

    fn menu_categories() -> [&'static str; 14] {
        [
            "最近",
            "流程",
            "工具类",
            "进程与模块",
            "内存",
            "绘制图形",
            "文字与图片",
            "自动化",
            "鼠标",
            "键盘",
            "逻辑",
            "图像",
            "CV 识图",
            "系统",
        ]
    }

    fn menu_category_color(category: &str) -> u32 {
        match category {
            "流程" => 0x59C98E,
            "工具类" => 0xF6A65D,
            "进程与模块" => 0x6DA9F8,
            "内存" => 0x34D4E5,
            "绘制图形" => 0xE8C46A,
            "文字与图片" => 0xA970FF,
            "自动化" => 0x59C98E,
            "鼠标" | "键盘" | "逻辑" | "图像" | "CV 识图" | "系统" => {
                crate::kmauto::ui::Workspace::menu_category_color(category)
            }
            _ => 0x79B8FF,
        }
    }

    fn compatible_catalog(&self) -> Vec<(&'static str, &'static str, &'static str, NodeKind)> {
        let mut catalog = Self::node_menu_catalog();
        if let Some(output) = self.pending_output_kind() {
            catalog.retain(|(_, _, _, kind)| kind.inputs().iter().any(|p| p.kind.accepts(output)));
        }
        catalog
    }

    fn menu_visible_items(
        &self,
        cx: &mut Context<Self>,
    ) -> Vec<(&'static str, &'static str, &'static str, NodeKind)> {
        let query = self
            .menu_search_input
            .read(cx)
            .content()
            .trim()
            .to_lowercase();
        let catalog = self.compatible_catalog();
        if !query.is_empty() {
            return catalog
                .into_iter()
                .filter(|(category, id, label, kind)| {
                    label.to_lowercase().contains(&query)
                        || (matches!(kind, NodeKind::KMAuto(_)) && "kmauto".contains(&query))
                        || id.contains(&query)
                        || (*id == "base_finder" && "找基本地址".contains(&query))
                        || category.to_lowercase().contains(&query)
                })
                .collect();
        }
        let categories = Self::menu_categories();
        let category = categories
            .get(self.menu_category)
            .copied()
            .unwrap_or("最近");
        if category == "最近" {
            return self
                .recent_menu
                .iter()
                .filter_map(|recent| catalog.iter().find(|entry| entry.1 == *recent).cloned())
                .collect();
        }
        catalog
            .into_iter()
            .filter(|(entry_category, ..)| *entry_category == category)
            .collect()
    }

    fn menu_move(&mut self, delta: isize, cx: &mut Context<Self>) {
        let count = self.menu_visible_items(cx).len();
        if count == 0 {
            self.menu_selection = 0;
        } else {
            let current = self.menu_selection.min(count - 1);
            self.menu_selection = if delta < 0 {
                if current == 0 { count - 1 } else { current - 1 }
            } else {
                (current + 1) % count
            };
        }
        cx.notify();
    }

    fn menu_activate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let items = self.menu_visible_items(cx);
        let Some((_, id, _, kind)) = items.get(self.menu_selection).cloned() else {
            return;
        };
        self.record_recent_menu(id);
        let anchor = self.palette_anchor;
        self.add_node_at(kind, anchor, cx);
        self.palette_open = false;
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn record_recent_menu(&mut self, id: &'static str) {
        self.recent_menu.retain(|recent| *recent != id);
        self.recent_menu.insert(0, id);
        self.recent_menu.truncate(8);
    }

    fn open_context_menu(
        &mut self,
        anchor: (f32, f32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.palette_anchor = anchor;
        self.palette_open = true;
        self.menu_selection = 0;
        self.menu_category = if self.pending_connection.is_some() {
            let catalog = self.compatible_catalog();
            Self::menu_categories()
                .iter()
                .position(|category| catalog.iter().any(|entry| entry.0 == *category))
                .unwrap_or(1)
        } else if self.recent_menu.is_empty() {
            1
        } else {
            0
        };
        self.menu_search_input
            .update(cx, |input, cx| input.set_content_silent("", cx));
        let search_input = self.menu_search_input.clone();
        window.on_next_frame(move |window, cx| {
            search_input.update(cx, |input, cx| {
                input.focus_handle(cx).focus(window, cx);
            });
        });
        cx.notify();
    }

    fn render_context_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let (left, top, width, height) = context_menu_bounds(self.palette_anchor, self.canvas_size);
        let query = self
            .menu_search_input
            .read(cx)
            .content()
            .trim()
            .to_lowercase();
        let query_is_empty = query.is_empty();
        let catalog = self.compatible_catalog();
        let visible = self.menu_visible_items(cx);
        let total = visible.len();
        let selected = self.menu_selection.min(total.saturating_sub(1));
        let selected_label = visible
            .get(selected)
            .map(|(_, _, label, _)| *label)
            .unwrap_or("—");
        let categories = Self::menu_categories();
        let active_index = self.menu_category.min(categories.len() - 1);
        let active_category = categories[active_index];

        let mut category_rows = div()
            .id("editor-context-menu-categories")
            .w_full()
            .flex()
            .flex_col()
            .gap(px(2.0));
        for (index, category) in categories.iter().enumerate() {
            let category = *category;
            let count = if category == "最近" {
                self.recent_menu
                    .iter()
                    .filter(|id| catalog.iter().any(|entry| entry.1 == **id))
                    .count()
            } else {
                catalog.iter().filter(|entry| entry.0 == category).count()
            };
            let active = index == active_index;
            let color = Self::menu_category_color(category);
            category_rows = category_rows.child(
                div()
                    .id(format!("editor-menu-category-{index}"))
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
                        if this.menu_category != index || this.menu_selection != 0 {
                            this.menu_category = index;
                            this.menu_selection = 0;
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.menu_category = index;
                        this.menu_selection = 0;
                        cx.notify();
                    })),
            );
        }

        let mut submenu = div().flex().flex_col().gap(px(2.0));
        if query_is_empty {
            submenu = submenu.child(
                div()
                    .w_full()
                    .px(px(6.0))
                    .pb(px(3.0))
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
            if active_category == "最近" && total == 0 {
                submenu = submenu.child(
                    div()
                        .px(px(6.0))
                        .py(px(14.0))
                        .text_size(px(10.0))
                        .text_color(rgb(COLOR_MUTED))
                        .child("还没有使用过的节点，从其它分类添加后会自动出现在这里"),
                );
            }
        } else {
            submenu = submenu.child(
                div()
                    .w_full()
                    .px(px(6.0))
                    .pb(px(3.0))
                    .text_size(px(9.0))
                    .text_color(rgb(COLOR_MUTED))
                    .child(format!("匹配到 {total} 个节点")),
            );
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
        for (index, (category, id, label, kind)) in visible.into_iter().enumerate() {
            let accent = kind.accent();
            let active = index == selected;
            submenu = submenu.child(
                div()
                    .id(format!("editor-menu-item-{id}-{index}"))
                    .w_full()
                    .h(px(30.0))
                    .px(px(7.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .rounded(px(5.0))
                    .border_1()
                    .border_color(rgb(if active { COLOR_ACCENT } else { COLOR_PANEL }))
                    .when(active, |row| row.bg(rgb(COLOR_ACCENT).opacity(0.14)))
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
                            .min_w(px(0.0))
                            .text_size(px(11.0))
                            .text_color(rgb(COLOR_TEXT))
                            .child(label),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(9.0))
                            .text_color(rgb(COLOR_MUTED))
                            .child(if query_is_empty {
                                category
                            } else {
                                kind.title()
                            }),
                    )
                    .on_mouse_move(cx.listener(move |this, _, _, cx| {
                        if this.menu_selection != index {
                            this.menu_selection = index;
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.record_recent_menu(id);
                        let anchor = this.palette_anchor;
                        this.add_node_at(kind.clone(), anchor, cx);
                        this.palette_open = false;
                        window.focus(&this.focus_handle, cx);
                        cx.stop_propagation();
                        cx.notify();
                    })),
            );
        }

        div()
            .id("editor-context-menu")
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(width))
            .h(px(height))
            .occlude()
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
                    .placeholder("搜索节点或分类，如：方框 / 曲线 / 进程")
                    .w_full()
                    .h(px(32.0))
                    .px(px(8.0))
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(rgb(COLOR_BORDER))
                    .bg(rgb(COLOR_BG))
                    .text_size(px(11.0))
                    .text_color(rgb(COLOR_TEXT)),
            )
            .child(
                div()
                    .w_full()
                    .flex_1()
                    .min_h(px(0.0))
                    .flex()
                    .gap(px(6.0))
                    .child(
                        div()
                            .id("editor-menu-category-scroll")
                            .flex_none()
                            .w(px(150.0))
                            .min_h(px(0.0))
                            .overflow_y_scroll()
                            .child(category_rows),
                    )
                    .child(div().flex_none().w(px(1.0)).bg(rgb(COLOR_BORDER)))
                    .child(
                        div()
                            .id("editor-menu-submenu-scroll")
                            .flex_1()
                            .min_h(px(0.0))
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
            .on_scroll_wheel(cx.listener(|_, _, _, cx| cx.stop_propagation()))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _, _, cx| cx.stop_propagation()),
            )
            .into_any_element()
    }

    fn render_ai_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let configured = self.ai_settings.is_configured();
        let mut messages = div()
            .id("ai-message-list")
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .overflow_y_scroll()
            .track_scroll(&self.ai_scroll)
            .p(px(10.0))
            .flex()
            .flex_col()
            .gap(px(8.0));
        if self.ai_messages.is_empty() {
            messages = messages.child(ai_empty_hint());
        }
        for (index, message) in self.ai_messages.iter().enumerate() {
            messages = messages.child(ai_bubble(index, &message.role, &message.text));
        }
        if self.ai_thinking {
            messages = messages.child(ai_thinking_bubble());
        }
        if let Some(pending) = &self.ai_pending {
            messages = messages.child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .p(px(8.0))
                    .rounded(px(7.0))
                    .border_1()
                    .border_color(rgb(COLOR_ACCENT).opacity(0.45))
                    .bg(rgb(COLOR_ACCENT).opacity(0.12))
                    .child(
                        div()
                            .text_size(px(10.0))
                            .text_color(rgb(COLOR_TEXT))
                            .child(format!("{} 项改动待应用", pending.len())),
                    )
                    .child(
                        button("ai-apply-pending", "应用")
                            .on_click(cx.listener(|this, _, _, cx| this.ai_apply_pending(cx))),
                    ),
            );
        }

        let quick_actions = [
            (
                "生成透视流程",
                "帮我搭建一个完整的透视流程：查找进程 cstrike_win64.exe 并获取模块 server.dll，\
读取需要的坐标内存链，然后在屏幕上绘制方框、准星和文字标签。",
            ),
            (
                "优化布局",
                "请检查当前流程，整理成一个清晰的从左到右布局，补齐缺失的流程连线。",
            ),
            (
                "解释流程",
                "请用简洁中文解释当前流程图的每一部分作用，并指出可能的问题。",
            ),
            (
                "检查并运行",
                "检查当前流程是否完整，修正明显问题，然后启动运行。",
            ),
        ];
        let mut quick = div().w_full().flex().flex_wrap().gap(px(5.0)).px(px(10.0));
        for (index, (label, prompt)) in quick_actions.iter().enumerate() {
            let prompt = *prompt;
            quick = quick.child(
                div()
                    .id(format!("ai-quick-{index}"))
                    .px(px(8.0))
                    .py(px(4.0))
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(rgb(COLOR_BORDER))
                    .bg(rgb(COLOR_CARD))
                    .text_size(px(10.0))
                    .text_color(rgb(0xC6D0DE))
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(0x223044)))
                    .child(*label)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.ai_quick_prompt(prompt, cx);
                            cx.stop_propagation();
                        }),
                    ),
            );
        }

        div()
            .w(px(AI_PANEL_WIDTH))
            .h_full()
            .flex()
            .flex_col()
            .border_l_1()
            .border_color(rgb(COLOR_BORDER))
            .bg(rgb(0x10161F))
            .child(
                div()
                    .h(px(46.0))
                    .w_full()
                    .px(px(12.0))
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .border_b_1()
                    .border_color(rgb(COLOR_BORDER))
                    .child(
                        div()
                            .w(px(8.0))
                            .h(px(8.0))
                            .rounded_full()
                            .bg(rgb(if configured { 0x59C98E } else { 0xE37676 })),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .flex_col()
                            .gap(px(1.0))
                            .child(
                                div()
                                    .text_size(px(12.5))
                                    .text_color(rgb(COLOR_TEXT))
                                    .child("AI 助手"),
                            )
                            .child(
                                div()
                                    .text_size(px(9.0))
                                    .text_color(rgb(COLOR_MUTED))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .child(format!(
                                        "{} · {}",
                                        self.ai_settings.display_name(),
                                        self.ai_settings.model
                                    )),
                            ),
                    )
                    .child(button("ai-panel-settings", "设置").on_click(cx.listener(
                        |this, _, window, cx| {
                            this.open_ai_settings(window, cx);
                        },
                    ))),
            )
            .child(messages)
            .child(quick)
            .child(
                div()
                    .w_full()
                    .p(px(10.0))
                    .pt(px(8.0))
                    .flex()
                    .flex_col()
                    .gap(px(6.0))
                    .border_t_1()
                    .border_color(rgb(COLOR_BORDER))
                    .child(
                        input(&self.ai_prompt_input, cx)
                            .w_full()
                            .h(px(62.0))
                            .px(px(8.0))
                            .py(px(6.0))
                            .rounded(px(7.0))
                            .border_1()
                            .border_color(rgb(COLOR_BORDER))
                            .bg(rgb(COLOR_BG))
                            .text_size(px(11.0))
                            .text_color(rgb(COLOR_TEXT)),
                    )
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(px(9.0))
                                    .text_color(rgb(COLOR_MUTED))
                                    .child("Enter 发送 · Shift+Enter 换行"),
                            )
                            .child(
                                button(
                                    "ai-send",
                                    if self.ai_thinking {
                                        "思考中"
                                    } else {
                                        "发送"
                                    },
                                )
                                .on_click(cx.listener(|this, _, _, cx| this.ai_send(cx))),
                            ),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .px(px(10.0))
                    .py(px(5.0))
                    .border_t_1()
                    .border_color(rgb(COLOR_BORDER))
                    .text_size(px(9.0))
                    .text_color(rgb(if self.ai_thinking {
                        COLOR_ACCENT
                    } else {
                        COLOR_MUTED
                    }))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .child(self.ai_status.clone()),
            )
            .into_any_element()
    }

    fn ai_field_row(
        &self,
        label: &str,
        hint: &str,
        state: &Entity<InputState>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(COLOR_TEXT))
                            .child(label.to_owned()),
                    )
                    .child(
                        div()
                            .text_size(px(9.0))
                            .text_color(rgb(COLOR_MUTED))
                            .child(hint.to_owned()),
                    ),
            )
            .child(
                input(state, cx)
                    .w_full()
                    .h(px(30.0))
                    .px(px(8.0))
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(rgb(COLOR_BORDER))
                    .bg(rgb(COLOR_BG))
                    .text_size(px(11.0))
                    .text_color(rgb(COLOR_TEXT)),
            )
            .into_any_element()
    }

    fn render_ai_settings(&self, cx: &mut Context<Self>) -> AnyElement {
        let presets = ai::provider_presets();
        let mut provider_grid = div().w_full().flex().flex_wrap().gap(px(6.0));
        for (index, preset) in presets.iter().enumerate() {
            let selected = index == self.ai_provider_index;
            provider_grid = provider_grid.child(
                div()
                    .id(format!("ai-provider-{index}"))
                    .w(px(118.0))
                    .px(px(9.0))
                    .py(px(6.0))
                    .flex()
                    .flex_col()
                    .gap(px(1.0))
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(rgb(if selected { COLOR_ACCENT } else { COLOR_BORDER }))
                    .when(selected, |chip| chip.bg(rgb(COLOR_ACCENT).opacity(0.16)))
                    .bg(rgb(COLOR_CARD))
                    .cursor_pointer()
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(COLOR_TEXT))
                            .child(preset.name),
                    )
                    .child(
                        div()
                            .text_size(px(9.0))
                            .text_color(rgb(COLOR_MUTED))
                            .child(preset.note),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            this.select_ai_provider(index, cx);
                            cx.stop_propagation();
                        }),
                    ),
            );
        }

        let auto_apply = self.ai_auto_apply;
        let modal = div()
            .id("ai-settings-panel")
            .w(px(640.0))
            .max_h(px((self.canvas_size.1 - 60.0).max(360.0)))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .p(px(18.0))
            .rounded(px(14.0))
            .border_1()
            .border_color(rgb(COLOR_BORDER))
            .bg(rgb(0x141A23))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(16.0))
                            .text_color(rgb(COLOR_TEXT))
                            .child("AI 设置"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(button("ai-test", "测试连接").on_click(
                                cx.listener(|this, _, _, cx| this.ai_test_connection(cx)),
                            ))
                            .child(button("ai-cancel", "取消").on_click(cx.listener(
                                |this, _, window, cx| this.close_ai_settings(window, cx),
                            )))
                            .child(button("ai-save", "保存并关闭").on_click(cx.listener(
                                |this, _, window, cx| this.save_ai_settings(window, cx),
                            ))),
                    ),
            )
            .child(
                div()
                    .id("ai-settings-scroll")
                    .flex_1()
                    .min_h(px(0.0))
                    .overflow_y_scroll()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(rgb(COLOR_MUTED))
                            .child("API 提供商（选择后自动填入 Base URL 与推荐模型）"),
                    )
                    .child(provider_grid)
                    .child(self.ai_field_row(
                        "Base URL",
                        "例如 https://api.deepseek.com/v1",
                        &self.ai_base_input,
                        cx,
                    ))
                    .child(self.ai_field_row(
                        "API Key",
                        "仅保存在本机配置文件",
                        &self.ai_key_input,
                        cx,
                    ))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .gap(px(10.0))
                            .child(div().flex_1().child(self.ai_field_row(
                                "模型",
                                "例如 deepseek-chat",
                                &self.ai_model_input,
                                cx,
                            )))
                            .child(div().w(px(120.0)).child(self.ai_field_row(
                                "温度",
                                "0.0 ~ 2.0",
                                &self.ai_temp_input,
                                cx,
                            ))),
                    )
                    .child(self.ai_field_row(
                        "自定义系统提示（可选）",
                        "追加给 AI 的额外要求",
                        &self.ai_system_input,
                        cx,
                    ))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(rgb(COLOR_TEXT))
                                            .child("自动应用 AI 改动"),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(9.0))
                                            .text_color(rgb(COLOR_MUTED))
                                            .child("开启后 AI 返回的节点指令会直接写入当前流程"),
                                    ),
                            )
                            .child(
                                div()
                                    .id("ai-auto-apply")
                                    .px(px(10.0))
                                    .py(px(5.0))
                                    .rounded(px(6.0))
                                    .border_1()
                                    .border_color(rgb(if auto_apply {
                                        COLOR_ACCENT
                                    } else {
                                        COLOR_BORDER
                                    }))
                                    .bg(rgb(if auto_apply { 0x1D3550 } else { COLOR_CARD }))
                                    .text_size(px(10.0))
                                    .text_color(rgb(if auto_apply {
                                        0x9BD1FF
                                    } else {
                                        COLOR_MUTED
                                    }))
                                    .cursor_pointer()
                                    .child(if auto_apply { "已开启" } else { "已关闭" })
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, _, cx| {
                                            this.ai_auto_apply = !this.ai_auto_apply;
                                            cx.notify();
                                            cx.stop_propagation();
                                        }),
                                    ),
                            ),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .pt(px(2.0))
                    .child(div().text_size(px(9.0)).text_color(rgb(COLOR_MUTED)).child(
                        "提示：本地 Ollama 不需要 API Key；国内网络可优先选择 DeepSeek / 通义千问",
                    ))
                    .child(
                        div()
                            .text_size(px(9.0))
                            .text_color(rgb(COLOR_MUTED))
                            .child("Esc 关闭"),
                    ),
            );

        div()
            .absolute()
            .left(px(0.0))
            .top(px(0.0))
            .w_full()
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(0x05070B).opacity(0.78))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _, _, cx| cx.stop_propagation()),
            )
            .child(modal)
            .into_any_element()
    }

    fn render_process_picker(&self, cx: &mut Context<Self>) -> AnyElement {
        let query = self
            .process_picker_search
            .read(cx)
            .content()
            .trim()
            .to_ascii_lowercase();
        let selected_name = self
            .process_picker_node
            .and_then(|node_id| self.graph.node(node_id))
            .and_then(|node| match &node.kind {
                NodeKind::Process { name, .. } => Some(name.clone()),
                _ => None,
            })
            .unwrap_or_default();
        let visible_processes = self
            .process_picker_processes
            .iter()
            .filter(|entry| {
                query.is_empty()
                    || entry.search_name.contains(&query)
                    || entry.search_pid.contains(&query)
            })
            .collect::<Vec<_>>();
        let mut rows = div().w_full().flex().flex_col().gap(px(2.0));
        if visible_processes.is_empty() {
            rows = rows.child(
                div()
                    .w_full()
                    .py(px(28.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(11.0))
                    .text_color(rgb(COLOR_MUTED))
                    .child("没有匹配的进程"),
            );
        }
        for entry in visible_processes {
            let name = entry.name.clone();
            let pid = entry.pid;
            let selected = entry.name.eq_ignore_ascii_case(&selected_name);
            let icon = entry.icon.clone().map(|image| {
                img(image)
                    .id(format!("process-icon-{pid}"))
                    .w(px(20.0))
                    .h(px(20.0))
                    .flex_none()
                    .into_any_element()
            });
            let initial = name
                .chars()
                .next()
                .map(|character| character.to_uppercase().collect::<String>())
                .unwrap_or_else(|| "?".to_owned());
            rows = rows.child(
                div()
                    .id(format!("process-row-{pid}"))
                    .w_full()
                    .min_h(px(36.0))
                    .px(px(10.0))
                    .py(px(6.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .rounded(px(5.0))
                    .border_1()
                    .border_color(rgb(if selected { COLOR_ACCENT } else { COLOR_BORDER }))
                    .when(selected, |row| row.bg(rgb(COLOR_ACCENT).opacity(0.18)))
                    .when(!selected, |row| row.bg(rgb(COLOR_CARD)))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .overflow_hidden()
                            .child(icon.unwrap_or_else(|| {
                                div()
                                    .w(px(20.0))
                                    .h(px(20.0))
                                    .flex_none()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded(px(4.0))
                                    .bg(rgb(COLOR_ACCENT).opacity(0.22))
                                    .text_size(px(10.0))
                                    .text_color(rgb(COLOR_ACCENT))
                                    .child(initial)
                                    .into_any_element()
                            }))
                            .child(
                                div()
                                    .min_w(px(0.0))
                                    .flex_1()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_size(px(11.0))
                                    .text_color(rgb(COLOR_TEXT))
                                    .child(name.clone()),
                            ),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_size(px(10.0))
                            .text_color(rgb(COLOR_MUTED))
                            .child(format!("PID {pid}")),
                    )
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            this.choose_process(&name, window, cx);
                            cx.stop_propagation();
                        }),
                    ),
            );
        }

        let modal = div()
            .id("process-picker-panel")
            .w(px(620.0))
            .max_h(px((self.canvas_size.1 - 60.0).max(360.0)))
            .flex()
            .flex_col()
            .gap(px(10.0))
            .p(px(16.0))
            .rounded(px(14.0))
            .border_1()
            .border_color(rgb(COLOR_BORDER))
            .bg(rgb(0x141A23))
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                div()
                                    .text_size(px(16.0))
                                    .text_color(rgb(COLOR_TEXT))
                                    .child("选择进程"),
                            )
                            .child(
                                div()
                                    .text_size(px(10.0))
                                    .text_color(rgb(COLOR_MUTED))
                                    .child(format!(
                                        "{} 个进程 · 搜索名称或 PID",
                                        self.process_picker_processes.len()
                                    )),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(button("process-refresh", "刷新").on_click(
                                cx.listener(|this, _, _, cx| this.refresh_process_picker(cx)),
                            ))
                            .child(button("process-close", "关闭").on_click(cx.listener(
                                |this, _, window, cx| this.close_process_picker(window, cx),
                            ))),
                    ),
            )
            .child(
                input(&self.process_picker_search, cx)
                    .placeholder("搜索进程名或 PID")
                    .w_full()
                    .h(px(32.0))
                    .px(px(8.0))
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(rgb(COLOR_BORDER))
                    .bg(rgb(COLOR_BG))
                    .text_size(px(11.0))
                    .text_color(rgb(COLOR_TEXT)),
            )
            .child(
                div()
                    .id("process-picker-list")
                    .w_full()
                    .flex_1()
                    .min_h(px(0.0))
                    .max_h(px(430.0))
                    .overflow_y_scroll()
                    .track_scroll(&self.process_picker_scroll)
                    .child(rows),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .justify_end()
                    .text_size(px(9.0))
                    .text_color(rgb(COLOR_MUTED))
                    .child("Esc 关闭"),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _, _, cx| cx.stop_propagation()),
            );

        div()
            .absolute()
            .left(px(0.0))
            .top(px(0.0))
            .w_full()
            .h_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(rgb(0x05070B).opacity(0.78))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.close_process_picker(window, cx);
                }),
            )
            .child(modal)
            .into_any_element()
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
            max_x = max_x.max(node.x + node.width());
            max_y = max_y.max(node.y + node.height());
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
            .overflow_hidden()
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
                    .w(px((node.width() * scale).max(3.0)))
                    .h(px((node.height() * scale).max(2.0)))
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
        let width = (f32::from(viewport.width) - self.sidebar_width()).max(1.0);
        let height = (f32::from(viewport.height) - HEADER_HEIGHT).max(1.0);
        if self
            .runtime
            .as_ref()
            .is_some_and(|runtime| !runtime.is_running())
        {
            if let Some(runtime) = self.runtime.take() {
                runtime.sync_cv_results(&mut self.cv_revision, &mut self.cv_results);
                self.executed_nodes = runtime.executed_nodes();
                self.node_errors = runtime.node_errors();
                self.status = runtime.status();
                self.overlay.set_enabled(false);
                self.overlay.update_graph(&self.graph);
            }
        }
        let runtime_label = if self.runtime.is_some() {
            "F5 停止"
        } else {
            "F5 运行"
        };
        let ai_width = if self.ai_panel_open {
            AI_PANEL_WIDTH
        } else {
            0.0
        };
        let canvas_width = (width - ai_width).max(1.0);
        let canvas = self.render_canvas(canvas_width, height, cx);
        let mut body = div().flex_1().min_h(px(0.0)).w_full().flex().child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .h_full()
                .overflow_hidden()
                .child(canvas),
        );
        if self.ai_panel_open {
            body = body.child(self.render_ai_panel(cx));
        }

        div()
            .relative()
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
                            .min_w(px(0.))
                            .overflow_hidden()
                            .child(
                                button(
                                    "workspace-toggle",
                                    if self.sidebar_visible {
                                        "收起左侧"
                                    } else {
                                        "工作区"
                                    },
                                )
                                .on_click(
                                    cx.listener(|_, _, _, cx| cx.emit(WorkspaceEvent::ToggleLeft)),
                                ),
                            )
                            .child(
                                div()
                                    .text_size(px(16.0))
                                    .whitespace_nowrap()
                                    .overflow_hidden()
                                    .child(self.graph.name.clone()),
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
                            .child(button("open-flow", "打开").on_click(cx.listener(
                                |this, _, window, cx| this.open_graph(window, cx).detach(),
                            )))
                            .child(button("save-flow", "保存").on_click(cx.listener(
                                |this, _, window, cx| this.save_graph(window, cx).detach(),
                            )))
                            .child(button("fit-flow", "适应").on_click(cx.listener(
                                |this, _, _, cx| {
                                    this.fit_graph(this.canvas_size.0, this.canvas_size.1);
                                    cx.notify();
                                },
                            )))
                            .child(button("add-node", "添加").on_click(cx.listener(
                                |this, _, window, cx| {
                                    if this.palette_open {
                                        this.palette_open = false;
                                        this.pending_connection = None;
                                        window.focus(&this.focus_handle, cx);
                                    } else {
                                        this.open_context_menu(
                                            (this.canvas_size.0 / 2.0, 110.0),
                                            window,
                                            cx,
                                        );
                                    }
                                    cx.notify();
                                },
                            )))
                            .child(
                                button("toggle-runtime", runtime_label).on_click(
                                    cx.listener(|this, _, _, cx| this.toggle_runtime(cx)),
                                ),
                            )
                            .child(
                                button(
                                    "ai-toggle",
                                    if self.ai_panel_open {
                                        "收起 AI"
                                    } else {
                                        "AI 助手"
                                    },
                                )
                                .on_click(cx.listener(
                                    |this, _, _, cx| {
                                        this.toggle_ai_panel(cx);
                                    },
                                )),
                            )
                            .child(button("ai-settings", "AI 设置").on_click(cx.listener(
                                |this, _, window, cx| {
                                    this.open_ai_settings(window, cx);
                                },
                            ))),
                    ),
            )
            .child(body)
            .when(self.automation_choice.is_some(), |root| {
                root.child(self.render_automation_choice(cx))
            })
            .when(self.ai_settings_open, |root| {
                root.child(self.render_ai_settings(cx))
            })
            .when(self.process_picker_open, |root| {
                root.child(self.render_process_picker(cx))
            })
            .when(self.pointer_list.is_some(), |root| {
                root.child(self.render_pointer_list(width, height + HEADER_HEIGHT, cx))
            })
            .when_some(self.automation_image.as_ref(), |root, (workspace, _)| {
                root.child(workspace.update(cx, |workspace, cx| {
                    workspace.image_tools(self.sidebar_width(), width, height + HEADER_HEIGHT, cx)
                }))
            })
            .capture_action::<Up>(cx.listener(|this, _: &Up, _, cx| {
                if this.move_pointer_row(-1, cx) {
                    cx.stop_propagation();
                } else if this.palette_open {
                    this.menu_move(-1, cx);
                    cx.stop_propagation();
                }
            }))
            .capture_action::<Down>(cx.listener(|this, _: &Down, _, cx| {
                if this.move_pointer_row(1, cx) {
                    cx.stop_propagation();
                } else if this.palette_open {
                    this.menu_move(1, cx);
                    cx.stop_propagation();
                }
            }))
            .capture_action::<Enter>(cx.listener(|this, _: &Enter, window, cx| {
                if this.palette_open {
                    this.menu_activate(window, cx);
                    cx.stop_propagation();
                }
            }))
            .capture_action::<Escape>(cx.listener(|this, _: &Escape, window, cx| {
                if this.pointer_list.is_some() {
                    this.close_pointer_layer(window, cx);
                    cx.stop_propagation();
                } else if this.process_picker_open {
                    this.close_process_picker(window, cx);
                    cx.stop_propagation();
                } else if this.palette_open {
                    this.palette_open = false;
                    this.pending_connection = None;
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                    cx.stop_propagation();
                } else if this.ai_settings_open {
                    this.ai_settings_open = false;
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
                    cx.stop_propagation();
                } else if this.cancel_automation_field(window, cx) {
                    cx.stop_propagation();
                } else if this.color_picker.is_some() {
                    this.color_picker = None;
                    this.drag = None;
                    window.focus(&this.focus_handle, cx);
                    cx.notify();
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
    }
}

fn shift_address_value(address: u64, step: u64, direction: i32) -> u64 {
    if direction < 0 {
        address.saturating_sub(step)
    } else {
        address.saturating_add(step)
    }
}

fn process_icon_to_render_image(icon: &ProcessIcon) -> Option<Arc<RenderImage>> {
    let mut rgba = icon.rgba.clone();
    for pixel in rgba.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    let image = image::RgbaImage::from_raw(icon.width, icon.height, rgba)?;
    Some(Arc::new(RenderImage::new(SmallVec::from_elem(
        Frame::new(image),
        1,
    ))))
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
            let from_outputs = from.kind.outputs();
            let output_index = from_outputs
                .iter()
                .position(|port| port.name.as_ref() == edge.output)?;
            let output = from_outputs[output_index].clone();
            let to_inputs = to.kind.inputs();
            let input_index = to_inputs
                .iter()
                .position(|port| port.name.as_ref() == edge.input)?;
            let input = to_inputs[input_index].clone();
            let y_from = NODE_HEADER_HEIGHT
                + NODE_DIVIDER_HEIGHT
                + NODE_PORT_ROW_HEIGHT * (output_index as f32 + 0.5);
            let y_to = NODE_HEADER_HEIGHT
                + NODE_DIVIDER_HEIGHT
                + NODE_PORT_ROW_HEIGHT * (input_index as f32 + 0.5);
            let viewport = CanvasViewport { pan_x, pan_y, zoom };
            let start = viewport.port_position(from.x, from.y, from.width(), y_from, true);
            let end = viewport.port_position(to.x, to.y, to.width(), y_to, false);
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
                start_color: output.color(),
                end_color: input.color(),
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

fn parse_memory_offsets(text: &str) -> Result<Vec<usize>, String> {
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    text.split(',')
        .map(|part| {
            let value = parse_u64(part).ok_or_else(|| format!("无效偏移 {}", part.trim()))?;
            usize::try_from(value).map_err(|_| format!("偏移超出范围 {}", part.trim()))
        })
        .collect()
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
    let trimmed = text.trim().trim_start_matches('#');
    match trimmed.len() {
        6 => u32::from_str_radix(trimmed, 16)
            .ok()
            .map(|color| 0xFF00_0000 | color),
        8 => u32::from_str_radix(trimmed, 16).ok(),
        _ => None,
    }
}

fn normalize_argb(color: u32) -> u32 {
    if color >> 24 == 0 {
        0xFF00_0000 | color
    } else {
        color
    }
}

fn color_alpha_byte(color: u32) -> u8 {
    let alpha = (color >> 24) as u8;
    if alpha == 0 { 255 } else { alpha }
}

fn argb(rgb: u32, alpha: u8) -> u32 {
    ((alpha as u32) << 24) | (rgb & 0xFF_FFFF)
}

fn rgb_parts(color: u32) -> u32 {
    color & 0xFF_FFFF
}

fn format_hex_color(color: u32) -> String {
    let color = normalize_argb(color);
    if color >> 24 == 0xFF {
        format!("#{:06X}", color & 0xFF_FFFF)
    } else {
        format!("#{:08X}", color)
    }
}

fn rgb_to_hsv(color: u32) -> (f32, f32, f32) {
    let red = ((color >> 16) & 0xFF) as f32 / 255.0;
    let green = ((color >> 8) & 0xFF) as f32 / 255.0;
    let blue = (color & 0xFF) as f32 / 255.0;
    let max = red.max(green).max(blue);
    let min = red.min(green).min(blue);
    let delta = max - min;
    let hue = if delta <= f32::EPSILON {
        0.0
    } else if max == red {
        ((green - blue) / delta).rem_euclid(6.0) / 6.0
    } else if max == green {
        (((blue - red) / delta) + 2.0) / 6.0
    } else {
        (((red - green) / delta) + 4.0) / 6.0
    };
    let saturation = if max <= f32::EPSILON {
        0.0
    } else {
        delta / max
    };
    (hue.rem_euclid(1.0), saturation, max)
}

fn hsv_to_rgb(hue: f32, saturation: f32, value: f32) -> u32 {
    let hue = hue.rem_euclid(1.0) * 6.0;
    let saturation = saturation.clamp(0.0, 1.0);
    let value = value.clamp(0.0, 1.0);
    let chroma = value * saturation;
    let x = chroma * (1.0 - ((hue % 2.0) - 1.0).abs());
    let m = value - chroma;
    let (red, green, blue) = match hue as u32 {
        0 => (chroma, x, 0.0),
        1 => (x, chroma, 0.0),
        2 => (0.0, chroma, x),
        3 => (0.0, x, chroma),
        4 => (x, 0.0, chroma),
        _ => (chroma, 0.0, x),
    };
    let channel = |value: f32| ((value + m).clamp(0.0, 1.0) * 255.0).round() as u32;
    (channel(red) << 16) | (channel(green) << 8) | channel(blue)
}

fn picker_bar_ratio(picker_left: f32, pointer_x: f32) -> f32 {
    ((pointer_x - (picker_left + PICKER_BAR_LEFT)) / PICKER_BAR_WIDTH).clamp(0.0, 1.0)
}

fn paint_color_wheel(bounds: Bounds<Pixels>, picker: ColorPickerState, window: &mut Window) {
    let origin_x = f32::from(bounds.origin.x);
    let origin_y = f32::from(bounds.origin.y);
    let center = (
        origin_x + PICKER_WHEEL_SIZE / 2.0,
        origin_y + PICKER_WHEEL_SIZE / 2.0,
    );
    let segments = 180;
    let tau = std::f32::consts::TAU;
    let overlap = tau / segments as f32 * 0.08;
    for index in 0..segments {
        let start = index as f32 / segments as f32 * tau - overlap;
        let end = (index + 1) as f32 / segments as f32 * tau + overlap;
        let hue = (index as f32 + 0.5) / segments as f32;
        let mut path = PathBuilder::fill();
        let points = [
            point(
                px(center.0 + PICKER_WHEEL_OUTER * start.cos()),
                px(center.1 + PICKER_WHEEL_OUTER * start.sin()),
            ),
            point(
                px(center.0 + PICKER_WHEEL_OUTER * end.cos()),
                px(center.1 + PICKER_WHEEL_OUTER * end.sin()),
            ),
            point(
                px(center.0 + PICKER_WHEEL_INNER * end.cos()),
                px(center.1 + PICKER_WHEEL_INNER * end.sin()),
            ),
            point(
                px(center.0 + PICKER_WHEEL_INNER * start.cos()),
                px(center.1 + PICKER_WHEEL_INNER * start.sin()),
            ),
        ];
        path.add_polygon(&points, true);
        if let Ok(path) = path.build() {
            window.paint_path(path, hsla(hue, 0.86, 0.55, 1.0));
        }
    }
    // 当前色相指示点
    let angle = picker.hue * tau;
    let radius = (PICKER_WHEEL_OUTER + PICKER_WHEEL_INNER) / 2.0;
    let knob = (
        center.0 + radius * angle.cos(),
        center.1 + radius * angle.sin(),
    );
    paint_circle(window, knob, 8.0, hsla(0.0, 0.0, 1.0, 0.95));
    paint_circle(window, knob, 5.5, hsla(picker.hue, 0.86, 0.55, 1.0));
}

fn paint_circle(window: &mut Window, center: (f32, f32), radius: f32, color: gpui::Hsla) {
    let steps = 28;
    let tau = std::f32::consts::TAU;
    let mut path = PathBuilder::fill();
    let points = (0..steps)
        .map(|index| {
            let angle = index as f32 / steps as f32 * tau;
            point(
                px(center.0 + radius * angle.cos()),
                px(center.1 + radius * angle.sin()),
            )
        })
        .collect::<Vec<_>>();
    path.add_polygon(&points, true);
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

fn shorten_text(text: &str, limit: usize) -> String {
    let mut result = text.lines().next().unwrap_or_default().trim().to_owned();
    if result.chars().count() > limit {
        result = result.chars().take(limit).collect::<String>() + "…";
    }
    result
}

fn add_ai_note(messages: &mut Vec<ChatMessage>, note: &str) {
    messages.push(ChatMessage::assistant(format!("（{note}）")));
}

fn ai_empty_hint() -> AnyElement {
    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .p(px(8.0))
        .child(
            div()
                .w(px(42.0))
                .h(px(42.0))
                .rounded(px(12.0))
                .bg(rgb(0x1C2633))
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .text_size(px(15.0))
                        .text_color(rgb(COLOR_ACCENT))
                        .child("AI"),
                ),
        )
        .child(
            div()
                .text_size(px(12.0))
                .text_color(rgb(COLOR_TEXT))
                .child("让 AI 帮你搭建节点"),
        )
        .child(
            div()
                .text_size(px(10.0))
                .line_height(px(15.0))
                .text_color(rgb(COLOR_MUTED))
                .child(
                    "描述目标即可自动添加节点、连线并排版；也可以让它解释、修正或直接运行当前流程。",
                ),
        )
        .into_any_element()
}

fn ai_bubble(index: usize, role: &ai::Role, text: &str) -> AnyElement {
    let user = matches!(role, ai::Role::User);
    let bubble = div()
        .max_w(px(296.0))
        .flex()
        .flex_col()
        .gap(px(3.0))
        .px(px(9.0))
        .py(px(7.0))
        .rounded(px(9.0))
        .border_1()
        .border_color(rgb(if user { COLOR_ACCENT } else { COLOR_BORDER }))
        .bg(rgb(if user { 0x1B2B3E } else { COLOR_CARD }))
        .child(
            div()
                .text_size(px(9.0))
                .text_color(rgb(COLOR_MUTED))
                .child(if user { "你" } else { "AI" }),
        )
        .child(
            div()
                .text_size(px(11.5))
                .line_height(px(17.0))
                .text_color(rgb(0xDCE5F0))
                .child(text.to_owned()),
        );
    div()
        .id(format!("ai-message-{index}"))
        .w_full()
        .flex()
        .when(user, |row| row.justify_end())
        .child(bubble)
        .into_any_element()
}

fn ai_thinking_bubble() -> AnyElement {
    div()
        .w_full()
        .flex()
        .child(
            div()
                .max_w(px(240.0))
                .px(px(9.0))
                .py(px(7.0))
                .rounded(px(9.0))
                .border_1()
                .border_color(rgb(COLOR_BORDER))
                .bg(rgb(COLOR_CARD))
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .w(px(6.0))
                        .h(px(6.0))
                        .rounded_full()
                        .bg(rgb(COLOR_ACCENT)),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(COLOR_MUTED))
                        .child("AI 正在思考与规划节点…"),
                ),
        )
        .into_any_element()
}

fn context_menu_bounds((x, y): (f32, f32), (cw, ch): (f32, f32)) -> (f32, f32, f32, f32) {
    let margin = 8.0_f32.min(cw / 2.0).min(ch / 2.0);
    let width = (cw - 2.0 * margin).min(552.0);
    let height = (ch - 2.0 * margin).min(544.0);
    let left = x.clamp(margin, (cw - margin - width).max(margin));
    let bottom = ch - margin;
    let top = if y + height <= bottom {
        y.max(margin)
    } else if y - height >= margin {
        (y - height).min(bottom - height).max(margin)
    } else {
        // Neither side fits. Keep the full menu inside the canvas.
        (bottom - height).max(margin)
    };
    (left, top, width, height)
}

fn resized_group(
    size: (f32, f32),
    start: (f32, f32),
    pointer: (f32, f32),
    zoom: f32,
) -> (f32, f32) {
    (
        (size.0 + (pointer.0 - start.0) / zoom).clamp(280.0, 3000.0),
        (size.1 + (pointer.1 - start.1) / zoom).clamp(180.0, 3000.0),
    )
}

trait HasPosition {
    fn position(&self) -> gpui::Point<Pixels>;
}

impl HasPosition for gpui::MouseUpEvent {
    fn position(&self) -> gpui::Point<Pixels> {
        self.position
    }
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
    #[test]
    fn group_resize_accounts_for_zoom_and_limits_each_axis() {
        let resize = |p| super::resized_group((760., 520.), (100., 80.), p, 0.5);
        assert_eq!(resize((100., 80.)), (760., 520.));
        assert_eq!(resize((120., 70.)), (800., 500.));
        assert_eq!(resize((-500., 2000.)), (280., 3000.));
        assert_eq!(resize((2000., -500.)), (3000., 180.));
    }
    use super::{Editor, parse_color, resolve_value_source, set_f32_field, shift_address_value};
    use crate::model::{Edge, Graph, NodeKind, ValueType};
    use std::collections::HashSet;

    #[test]
    fn half_locks_switch_exclusively_and_repeat_unlocks() {
        use super::exclusive_half_state;
        let mut state = [false; 2];
        for (half, expected) in [
            (0, [true, false]),
            (1, [false, true]),
            (1, [false, false]),
            (0, [true, false]),
            (0, [false, false]),
        ] {
            state = exclusive_half_state(state, half);
            assert_eq!(state, expected);
            assert!(!state.into_iter().all(|locked| locked));
        }
    }

    #[test]
    fn finder_half_chords_do_not_leak_into_single_float_filters() {
        use super::{FinderAction, FinderActionKeys};
        for (modifier, value_key, expected) in [
            (0, 2, FinderAction::LockUpper),
            (0, 3, FinderAction::LockLower),
            (1, 2, FinderAction::RemoveUpper),
            (1, 3, FinderAction::RemoveLower),
        ] {
            let mut keys = FinderActionKeys {
                down: [false; 4],
                suppress_divide: false,
                suppress_multiply: false,
            };
            let mut state = [false; 4];
            state[modifier] = true;
            assert_eq!(keys.update(state, false), None);
            state[value_key] = true;
            assert_eq!(keys.update(state, false), None);
            state[value_key] = false;
            assert_eq!(keys.update(state, false), Some(expected));
            assert_eq!(keys.update([false; 4], false), None);
        }
    }

    #[test]
    fn finder_chord_simultaneous_release_does_not_trigger_value_filters() {
        use super::FinderActionKeys;
        for pressed in [
            [true, true, false, false],
            [true, false, true, false],
            [false, true, false, true],
        ] {
            let mut keys = FinderActionKeys {
                down: [false; 4],
                suppress_divide: false,
                suppress_multiply: false,
            };
            assert_eq!(keys.update(pressed, false), None);
            assert_eq!(keys.update([false; 4], false), None);
        }
    }

    #[test]
    fn scalar_z_freeze_snapshot_does_not_include_neighboring_xy() {
        let xyz = [11.0f32, 22.0, 33.0];
        let address = xyz.as_ptr() as usize + 8;
        let ranges = super::snapshot_frozen_target_ranges(
            unsafe { windows::Win32::System::Threading::GetCurrentProcess() },
            &[address],
            4,
            &std::sync::atomic::AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(ranges.len(), 1);
        assert_eq!(ranges[0].address, address);
        assert_eq!(ranges[0].bytes, 33.0f32.to_le_bytes());
    }

    #[test]
    fn finder_restart_requires_all_four_keys_and_fires_once_until_release() {
        use super::FinderRestartKeys;
        use std::time::{Duration, Instant};
        let now = Instant::now();
        let mut keys = FinderRestartKeys::default();
        assert!(!keys.update([true, true, true, false], now));
        assert!(keys.update([true; 4], now));
        assert!(!keys.update([true; 4], now + Duration::from_millis(100)));
        assert!(!keys.update(
            [true, false, false, false],
            now + Duration::from_millis(150)
        ));
        assert!(!keys.update([true; 4], now + Duration::from_millis(200)));
        assert!(keys.latched);
        assert!(!keys.update([false; 4], now + Duration::from_millis(250)));
        assert!(keys.latched);
        assert!(!keys.update([false; 4], now + Duration::from_millis(311)));
        assert!(!keys.latched);
        assert!(keys.update([true; 4], now + Duration::from_millis(400)));
    }

    #[test]
    fn finder_restart_suppression_remains_through_partial_key_release() {
        use super::FinderRestartKeys;
        use std::time::{Duration, Instant};
        let now = Instant::now();
        let mut keys = FinderRestartKeys::default();
        assert!(keys.update([true; 4], now));
        for (index, down) in [
            [true, true, false, false],
            [true, false, false, false],
            [false, false, false, true],
        ]
        .into_iter()
        .enumerate()
        {
            assert!(!keys.update(down, now + Duration::from_millis(100 + index as u64 * 100)));
            assert!(keys.latched);
        }
        assert!(!keys.update([false; 4], now + Duration::from_millis(500)));
        assert!(keys.latched);
        assert!(!keys.update([false; 4], now + Duration::from_millis(570)));
        assert!(!keys.latched);
    }

    #[test]
    fn matrix_flow_chords_fire_on_release_once() {
        use super::{MatrixFlowAction, MatrixFlowKeys};
        let mut keys = MatrixFlowKeys {
            divide: false,
            multiply: false,
        };
        assert_eq!(keys.update(true, false), None);
        assert_eq!(keys.update(true, true), None);
        assert_eq!(keys.update(true, false), Some(MatrixFlowAction::Next));
        assert_eq!(keys.update(false, false), None);
        assert_eq!(keys.update(false, true), None);
        assert_eq!(keys.update(true, true), None);
        assert_eq!(keys.update(false, true), Some(MatrixFlowAction::Previous));
        assert_eq!(keys.update(false, false), None);
    }

    #[test]
    fn matrix_flow_stage_entry_and_simultaneous_release_do_not_advance() {
        use super::MatrixFlowKeys;
        let mut next_entry = MatrixFlowKeys {
            divide: true,
            multiply: false,
        };
        assert_eq!(next_entry.update(false, false), None);
        let mut previous_entry = MatrixFlowKeys {
            divide: false,
            multiply: true,
        };
        assert_eq!(previous_entry.update(false, false), None);
        let mut keys = MatrixFlowKeys {
            divide: true,
            multiply: true,
        };
        assert_eq!(keys.update(false, false), None);
        assert_eq!(keys.update(true, false), None);
        assert_eq!(keys.update(false, false), None);
    }

    #[test]
    fn target_overlay_step_ignores_status_keywords_and_separates_header_rows() {
        use super::{TargetOverlayStep, TargetProjectionCache, target_world_shapes};
        use crate::overlay::OverlayShape;
        let shapes = target_world_shapes(
            TargetOverlayStep::BulkFilter,
            "已锁定候选列表上半地址",
            "game.exe",
            100,
            20,
            None,
            &[],
            None,
            None,
            0,
            &mut TargetProjectionCache::default(),
            windows::Win32::Foundation::HANDLE::default(),
            0,
            &[],
        );
        let rows = shapes
            .iter()
            .filter_map(|shape| match shape {
                OverlayShape::OutlinedCenteredText { y, text, .. } if !text.is_empty() => {
                    Some((*y, text))
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        assert!(rows[0].1.contains("步骤 5/6"));
        assert!(!rows.iter().any(|(_, text)| text.contains("锁/解上半")));
        let footer = shapes
            .iter()
            .filter_map(|shape| match shape {
                OverlayShape::OutlinedFooterText { bottom, text, .. } => Some((*bottom, text)),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert!(footer.iter().any(|(_, text)| text.contains("锁/解上半")));
        assert!(footer.iter().all(|(_, text)| !text.contains("切换")));
        assert!(footer.iter().all(|(bottom, _)| *bottom < 10.0));
        assert!(
            !rows
                .iter()
                .any(|(_, text)| text.contains("记录") || text.contains("撤销"))
        );
        assert!(rows.windows(2).all(|pair| pair[1].0 - pair[0].0 >= 2.0));
    }

    #[test]
    fn overlay_footer_stays_at_game_window_bottom() {
        use super::{MatrixGuideRect, footer_rows};
        use crate::overlay::OverlayShape;
        let guide = MatrixGuideRect {
            left: 10.0,
            top: 20.0,
            width: 80.0,
            height: 60.0,
        };
        let rows = footer_rows(guide, ["操作说明", "下一步 / *"], 0xFFFFFFFF);
        let mut previous_bottom = 100.0;
        for row in rows {
            let OverlayShape::OutlinedFooterText { x, bottom, .. } = row else {
                panic!("按键说明应锚定底部");
            };
            assert_eq!(x, 50.0);
            assert!((20.0..30.0).contains(&bottom));
            assert!(bottom < previous_bottom);
            previous_bottom = bottom;
        }
    }

    #[test]
    fn matrix_quadrant_labels_match_client_regions_and_highlight_current() {
        use super::{MatrixGuideRect, matrix_quad_guide_shapes};
        use crate::overlay::OverlayShape;
        let guide = MatrixGuideRect {
            left: 10.0,
            top: 10.0,
            width: 80.0,
            height: 80.0,
        };
        let shapes = matrix_quad_guide_shapes(
            "将原站位放入右上区域",
            5,
            None,
            Some([0.0; 3]),
            guide,
            Some(1),
        );
        let labels = shapes
            .iter()
            .filter_map(|shape| match shape {
                OverlayShape::OutlinedText {
                    x, y, text, color, ..
                } => Some((*x, *y, text.as_str(), *color)),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(labels.len(), 4);
        for (index, (x, y, text, color)) in labels.into_iter().enumerate() {
            assert_eq!(
                text,
                ["左上区域", "右上区域", "右下区域", "左下区域"][index]
            );
            assert_eq!(x < 50.0, index == 0 || index == 3);
            assert_eq!(y < 50.0, index < 2);
            assert_eq!(color == 0xFF5BD6C4, index == 1);
        }
        let preview = matrix_quad_guide_shapes("矩阵预览", 5, None, Some([0.0; 3]), guide, None);
        assert!(!preview.iter().any(|shape| matches!(shape, OverlayShape::OutlinedText { text,.. } if text.ends_with("区域"))));
    }

    #[test]
    fn color_parser_accepts_hex_and_rejects_out_of_range() {
        assert_eq!(parse_color("#59C98E"), Some(0xFF59C98E));
        assert_eq!(parse_color("ffffff"), Some(0xFFFFFFFF));
        assert_eq!(parse_color("#FF59C98E"), Some(0xFF59C98E));
        assert_eq!(parse_color("#1000000"), None);
    }

    #[test]
    fn numeric_field_clamps_values() {
        let mut value = 0.0;
        assert!(set_f32_field("150", 0.0, 100.0, &mut value));
        assert_eq!(value, 100.0);
        assert!(!set_f32_field("nan", 0.0, 100.0, &mut value));
    }

    #[test]
    fn address_step_buttons_move_by_element_width() {
        assert_eq!(shift_address_value(0x1000, 4, 1), 0x1004);
        assert_eq!(shift_address_value(0x1000, 8, -1), 0x0FF8);
        assert_eq!(shift_address_value(0, 4, -1), 0);
    }

    #[test]
    fn context_menu_fits_above_bottom_clicks_and_inside_small_canvases() {
        let bounds = super::context_menu_bounds;
        assert_eq!(bounds((30., 40.), (1100., 800.)).1, 40.);
        let (x, y, w, h) = bounds((1098., 790.), (1100., 800.));
        assert_eq!(y + h, 790.);
        assert_eq!(x + w, 1092.);
        for (cw, ch) in [(1100., 800.), (440., 588.), (360., 420.)] {
            for click in [0., ch / 2., ch - 1.] {
                let (x, y, w, h) = bounds((cw - 1., click), (cw, ch));
                assert!(x >= 8. && y >= 8. && x + w <= cw - 8. && y + h <= ch - 8.);
            }
        }
    }

    #[test]
    fn context_menu_lists_every_catalog_category() {
        let categories = Editor::menu_categories()
            .into_iter()
            .collect::<HashSet<_>>();
        assert!(categories.contains("工具类"));
        for (category, _, label, _) in Editor::node_menu_catalog() {
            assert!(
                categories.contains(category),
                "右键菜单缺少分类 {category}，节点：{label}"
            );
        }
    }

    #[test]
    fn value_source_resolves_through_nested_result_dispatch() {
        let mut graph = Graph::new();
        let read = graph.add_node(
            NodeKind::ReadMemory {
                address: 0x1000,
                offsets: String::new(),
                size: 12,
                value_type: ValueType::F32,
                count: 3,
            },
            0.0,
            0.0,
        );
        let first = graph.add_node(NodeKind::ResultDispatch { outputs: 2 }, 0.0, 100.0);
        let second = graph.add_node(NodeKind::ResultDispatch { outputs: 3 }, 0.0, 200.0);
        graph.edges.extend([
            Edge {
                from: read,
                output: "value".to_owned(),
                to: first,
                input: "result".to_owned(),
            },
            Edge {
                from: first,
                output: "value_2".to_owned(),
                to: second,
                input: "result".to_owned(),
            },
        ]);

        assert_eq!(resolve_value_source(&graph, second), Ok(read));
    }
}
