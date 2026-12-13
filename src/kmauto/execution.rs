use crate::kmauto::model::{Graph, MatchMoveMode, MouseButton, Node, NodeKind, ScrollDirection};
use crate::kmauto::vision::{GrayScene, ImagePreprocess};
use enigo::{Axis, Button, Coordinate, Direction, Enigo, Key, Keyboard, Mouse, Settings};
use rand::Rng;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU8, Ordering},
};
use std::thread;
use std::time::{Duration, Instant};

pub const CONTROL_RUNNING: u8 = 0;
pub const CONTROL_PAUSED: u8 = 1;
pub const CONTROL_STOPPED: u8 = 2;
const MAX_STEPS: usize = 10_000;

#[derive(Clone, Debug)]
pub struct RunProgress {
    pub message: String,
    pub finished: bool,
    pub failed: bool,
    pub active_node: Option<u64>,
    pub cv_results: HashMap<u64, CvMatchResult>,
    /// `cv_results` 的写入版本号：每次写入识图结果都会递增，初值 0。
    ///
    /// 运行中的 UI 每 100 ms 轮询一次进度；克隆整个 `cv_results` 映射可能很贵。
    /// 轮询方可以缓存上一次的版本号，只有版本号变化时才克隆 `cv_results`，
    /// 未变化时直接复用上次的映射。构造 `RunProgress` 时填 0 即可。
    pub cv_revision: u64,
}

#[derive(Clone, Debug)]
pub struct CvMatchResult {
    pub matched: bool,
    pub position: Option<(i32, i32)>,
    pub score: Option<f32>,
}

impl Default for RunProgress {
    fn default() -> Self {
        Self {
            message: "就绪".to_owned(),
            finished: true,
            failed: false,
            active_node: None,
            cv_results: HashMap::new(),
            cv_revision: 0,
        }
    }
}

pub type SharedProgress = Arc<Mutex<RunProgress>>;

/// 单次运行内复用的图查找索引：进入执行循环前一次性构建。
///
/// `Graph::node` / `Graph::next_node` / `Graph::input_source` 都是线性扫描，
/// 而执行循环最多走 10,000 步，因此每步查找是主要热点。建立索引后
/// 单步查找为 O(1)，构建成本为 O(N + E)。
pub(crate) struct RunIndex<'a> {
    /// 按 `nodes` 顺序遇到的第一个“开始”节点。
    start: Option<&'a Node>,
    /// 节点 ID → 节点；重复 ID 时保留第一个，与 `Graph::node` 一致。
    nodes: HashMap<u64, &'a Node>,
    /// (来源节点, 输出端口) → 目标节点，仅流程连线（input == "flow"）。
    flow: HashMap<(u64, &'a str), u64>,
    /// (目标节点, 输入端口) → 来源节点，用于图像/布尔/移动设置等数据连线。
    data: HashMap<(u64, &'a str), u64>,
}

impl<'a> RunIndex<'a> {
    pub(crate) fn build(graph: &'a Graph) -> Self {
        let mut start = None;
        let mut nodes = HashMap::with_capacity(graph.nodes.len());
        for node in &graph.nodes {
            if start.is_none() && matches!(&node.kind, NodeKind::Start) {
                start = Some(node);
            }
            nodes.entry(node.id).or_insert(node);
        }
        // 先统计流程/数据连线数量，按实际数量分配，避免为一张表预留全部连线容量。
        let flow_count = graph
            .edges
            .iter()
            .filter(|edge| edge.input == "flow")
            .count();
        let mut flow = HashMap::with_capacity(flow_count);
        let mut data = HashMap::with_capacity(graph.edges.len() - flow_count);
        for edge in &graph.edges {
            // 与 `Graph::next_node` / `Graph::input_source` 一致：重复连线取第一条。
            if edge.input == "flow" {
                flow.entry((edge.from, edge.output.as_str()))
                    .or_insert(edge.to);
            } else {
                data.entry((edge.to, edge.input.as_str()))
                    .or_insert(edge.from);
            }
        }
        Self {
            start,
            nodes,
            flow,
            data,
        }
    }

    /// 等价于 `Graph::node`，O(1)。
    fn node(&self, id: u64) -> Option<&'a Node> {
        self.nodes.get(&id).copied()
    }

    /// 等价于 `Graph::next_node`，O(1)。
    fn next_flow(&self, id: u64, output: &'a str) -> Option<u64> {
        self.flow.get(&(id, output)).copied()
    }

    /// 等价于 `Graph::input_source`，O(1)。
    fn input_source(&self, id: u64, input: &'a str) -> Option<u64> {
        self.data.get(&(id, input)).copied()
    }
}

#[derive(Default)]
struct RepeatState {
    completed: HashMap<u64, u32>,
    active_bodies: Vec<u64>,
}

impl RepeatState {
    /// 返回本次应走“循环”还是“完成”。
    fn advance(&mut self, node_id: u64, limit: u32) -> bool {
        let completed = self.completed.entry(node_id).or_insert(0);
        if *completed < limit {
            *completed += 1;
            if self.active_bodies.last() != Some(&node_id) {
                self.active_bodies.push(node_id);
            }
            true
        } else {
            *completed = 0;
            if self.active_bodies.last() == Some(&node_id) {
                self.active_bodies.pop();
            }
            false
        }
    }

    /// 循环体自然走到末端时返回重复节点；没有活动循环时返回 `None`。
    fn implicit_return(&self) -> Option<u64> {
        self.active_bodies.last().copied()
    }
}

#[cfg(test)]
fn next_flow_or_repeat_return(
    index: &RunIndex<'_>,
    node_id: u64,
    output: &str,
    repeat_state: &RepeatState,
) -> Option<u64> {
    index
        .next_flow(node_id, output)
        .or_else(|| repeat_state.implicit_return())
}

fn linked_fallback(pending: &mut Vec<(u64, usize)>, repeats: &RepeatState) -> Option<u64> {
    if pending
        .last()
        .is_some_and(|(_, depth)| *depth >= repeats.active_bodies.len())
    {
        pending.pop().map(|(id, _)| id)
    } else {
        repeats
            .implicit_return()
            .or_else(|| pending.pop().map(|(id, _)| id))
    }
}

pub fn run_graph(
    graph: Graph,
    control: Arc<AtomicU8>,
    progress: SharedProgress,
) -> Result<(), String> {
    run_graph_observed(graph, control, progress, |_| {})
}

pub(crate) fn run_graph_observed(
    graph: Graph,
    control: Arc<AtomicU8>,
    progress: SharedProgress,
    on_node: impl FnMut(u64),
) -> Result<(), String> {
    graph.validate()?;
    run_graph_linked(graph, control, progress, on_node, None, |_| Ok(None))
}

// The shared canvas validates its own ports before projecting foreign nodes.
// A foreign step supplies ordered successors; native actions keep their run state.
pub(crate) fn run_graph_linked(
    graph: Graph,
    control: Arc<AtomicU8>,
    progress: SharedProgress,
    on_node: impl FnMut(u64),
    roots: Option<Vec<u64>>,
    foreign_step: impl FnMut(u64) -> Result<Option<Vec<u64>>, String>,
) -> Result<(), String> {
    let mut enigo =
        Enigo::new(&Settings::default()).map_err(|error| format!("无法初始化键鼠输入：{error}"))?;
    let mut held_keys = HashSet::new();
    let mut held_buttons = HashSet::new();
    let result = run_graph_steps(
        &graph,
        &control,
        &progress,
        &mut enigo,
        &mut held_keys,
        &mut held_buttons,
        on_node,
        roots,
        foreign_step,
    );
    let mut cleanup_error = None;
    for button in held_buttons.drain() {
        if let Err(error) = enigo.button(button, Direction::Release) {
            cleanup_error.get_or_insert_with(|| input_error(error));
        }
    }
    for key in held_keys.drain() {
        if let Err(error) = enigo.key(key, Direction::Release) {
            cleanup_error.get_or_insert_with(|| input_error(error));
        }
    }
    if result.is_ok() {
        if let Some(error) = cleanup_error {
            return Err(error);
        }
    }
    result
}

fn run_graph_steps(
    graph: &Graph,
    control: &AtomicU8,
    progress: &SharedProgress,
    enigo: &mut Enigo,
    held_keys: &mut HashSet<Key>,
    held_buttons: &mut HashSet<Button>,
    mut on_node: impl FnMut(u64),
    roots: Option<Vec<u64>>,
    mut foreign_step: impl FnMut(u64) -> Result<Option<Vec<u64>>, String>,
) -> Result<(), String> {
    // 索引只构建一次：循环内每步的节点/连线查找由 O(N) 降为 O(1)。
    let index = RunIndex::build(graph);
    let mut pending = roots.unwrap_or_else(|| index.start.iter().map(|node| node.id).collect());
    pending.reverse();
    let mut pending = pending.into_iter().map(|id| (id, 0)).collect::<Vec<_>>();
    let mut current = pending
        .pop()
        .ok_or_else(|| "工作流缺少“开始”节点".to_owned())?
        .0;
    let mut repeat_state = RepeatState::default();
    let mut last_match: Option<crate::kmauto::vision::ImageMatch> = None;
    // 缓存本轮的文件模板，实时模板与场景画面每次重新获取。
    let mut template_cache = HashMap::<u64, image::GrayImage>::new();
    // 复用布尔求值的访问集合，避免每次逻辑分支判断都分配一个新 HashSet。
    let mut condition_visited = HashSet::new();

    let mut steps = 0;
    loop {
        steps += 1;
        if steps > MAX_STEPS {
            return Err("流程超过 10,000 步，已停止执行".to_owned());
        }
        wait_while_paused(&control)?;
        let node = index
            .node(current)
            .ok_or_else(|| format!("找不到节点 {current}"))?;
        on_node(node.id);
        set_active_progress(&progress, node.id, format!("执行：{}", node.kind.title()));
        if let Some(mut targets) = foreign_step(node.id)? {
            // Explicit canvas loops may run until stopped; ordinary cycles retain the step limit.
            if targets.last() == Some(&node.id) {
                steps = 0;
                targets.pop();
                pending.retain(|(id, _)| *id != node.id);
                pending.insert(0, (node.id, repeat_state.active_bodies.len()));
            }
            targets.reverse();
            pending.extend(
                targets
                    .into_iter()
                    .map(|id| (id, repeat_state.active_bodies.len())),
            );
            let next = linked_fallback(&mut pending, &repeat_state);
            if let Some(next) = next {
                current = next;
                continue;
            }
            return Ok(());
        }
        let output = match &node.kind {
            NodeKind::Start => "next",
            NodeKind::Wait { milliseconds } => {
                wait_interruptibly(*milliseconds, &control)?;
                "next"
            }
            NodeKind::RandomWait { min_ms, max_ms } => {
                let (low, high) = if min_ms <= max_ms {
                    (*min_ms, *max_ms)
                } else {
                    (*max_ms, *min_ms)
                };
                let delay = {
                    let mut rng = rand::rng();
                    rng.random_range(low..=high)
                };
                wait_interruptibly(delay, &control)?;
                "next"
            }
            NodeKind::DragMouse {
                x,
                y,
                button,
                milliseconds,
            } => {
                let button = mouse_button(*button);
                enigo
                    .button(button, Direction::Press)
                    .map_err(input_error)?;
                held_buttons.insert(button);
                let moved = move_mouse_smooth(enigo, *x, *y, *milliseconds, &control);
                let released = enigo.button(button, Direction::Release);
                if released.is_ok() {
                    held_buttons.remove(&button);
                }
                moved?;
                released.map_err(input_error)?;
                "next"
            }
            NodeKind::MoveMouse { x, y } => {
                enigo
                    .move_mouse(*x, *y, Coordinate::Abs)
                    .map_err(input_error)?;
                "next"
            }
            NodeKind::MoveMouseRelative { delta_x, delta_y } => {
                enigo
                    .move_mouse(*delta_x, *delta_y, Coordinate::Rel)
                    .map_err(input_error)?;
                "next"
            }
            NodeKind::MoveMouseSmooth { x, y, milliseconds } => {
                move_mouse_smooth(enigo, *x, *y, *milliseconds, control)?;
                "next"
            }
            NodeKind::MoveMouseBezier { x, y, milliseconds } => {
                move_mouse_bezier(enigo, *x, *y, *milliseconds, control)?;
                "next"
            }
            NodeKind::Click { button } => {
                let button = mouse_button(*button);
                enigo
                    .button(button, Direction::Click)
                    .map_err(input_error)?;
                "next"
            }
            NodeKind::ClickMatch { button } => {
                let matched = last_match.ok_or_else(|| {
                    "没有可用的识图结果，请从识图节点的“找到”分支连接此节点".to_owned()
                })?;
                let inset_x = i32::from(matched.right - matched.left > 2);
                let inset_y = i32::from(matched.bottom - matched.top > 2);
                let mut rng = rand::rng();
                let x = rng.random_range((matched.left + inset_x)..(matched.right - inset_x));
                let y = rng.random_range((matched.top + inset_y)..(matched.bottom - inset_y));
                enigo
                    .move_mouse(x, y, Coordinate::Abs)
                    .map_err(input_error)?;
                enigo
                    .button(mouse_button(*button), Direction::Click)
                    .map_err(input_error)?;
                "next"
            }
            NodeKind::MouseDown { button } => {
                let button = mouse_button(*button);
                enigo
                    .button(button, Direction::Press)
                    .map_err(input_error)?;
                held_buttons.insert(button);
                "next"
            }
            NodeKind::MouseUp { button } => {
                let button = mouse_button(*button);
                enigo
                    .button(button, Direction::Release)
                    .map_err(input_error)?;
                held_buttons.remove(&button);
                "next"
            }
            NodeKind::PressKey { key } => {
                let key = parse_key(key).ok_or_else(|| format!("不支持的按键：{key}"))?;
                enigo.key(key, Direction::Click).map_err(input_error)?;
                "next"
            }
            NodeKind::KeyDown { key } => {
                let key = parse_key(key).ok_or_else(|| format!("不支持的按键：{key}"))?;
                enigo.key(key, Direction::Press).map_err(input_error)?;
                held_keys.insert(key);
                "next"
            }
            NodeKind::KeyUp { key } => {
                let key = parse_key(key).ok_or_else(|| format!("不支持的按键：{key}"))?;
                enigo.key(key, Direction::Release).map_err(input_error)?;
                held_keys.remove(&key);
                "next"
            }
            NodeKind::Hotkey { keys } => {
                let chord = keys
                    .split(',')
                    .map(str::trim)
                    .map(parse_key)
                    .collect::<Option<Vec<_>>>()
                    .ok_or_else(|| "按键组合中包含无法识别的按键".to_owned())?;
                let Some((primary, modifiers)) = chord.split_last() else {
                    return Err("按键组合至少需要两个按键，用逗号分隔".to_owned());
                };
                if modifiers.is_empty() {
                    return Err("按键组合至少需要两个按键，用逗号分隔".to_owned());
                }
                let mut pressed_by_chord = Vec::new();
                for modifier in modifiers {
                    if !held_keys.contains(modifier) {
                        enigo
                            .key(*modifier, Direction::Press)
                            .map_err(input_error)?;
                        held_keys.insert(*modifier);
                        pressed_by_chord.push(*modifier);
                    }
                }
                enigo.key(*primary, Direction::Click).map_err(input_error)?;
                for modifier in pressed_by_chord.into_iter().rev() {
                    enigo
                        .key(modifier, Direction::Release)
                        .map_err(input_error)?;
                    held_keys.remove(&modifier);
                }
                "next"
            }
            NodeKind::TypeText { text } => {
                enigo.text(text).map_err(input_error)?;
                "next"
            }
            NodeKind::Scroll { direction, amount } => {
                let (length, axis) = match direction {
                    ScrollDirection::Up => (-1, Axis::Vertical),
                    ScrollDirection::Down => (1, Axis::Vertical),
                    ScrollDirection::Left => (-1, Axis::Horizontal),
                    ScrollDirection::Right => (1, Axis::Horizontal),
                };
                enigo
                    .scroll(length * (*amount).clamp(1, 100) as i32, axis)
                    .map_err(input_error)?;
                "next"
            }
            NodeKind::IfKeyDown { key } => {
                if is_key_down(key)? {
                    "true"
                } else {
                    "false"
                }
            }
            NodeKind::IfMouseButtonDown { button } => {
                if is_mouse_button_down(*button)? {
                    "true"
                } else {
                    "false"
                }
            }
            NodeKind::IfBoolean => {
                if resolve_boolean_input(&index, node.id, "condition", &mut condition_visited)? {
                    "true"
                } else {
                    "false"
                }
            }
            NodeKind::FindImage {
                template_path,
                threshold,
            } => {
                let template_chain = image_preprocessing_chain(&index, node.id, "image")?;
                let template_operations = template_chain
                    .as_ref()
                    .map_or(&[][..], |chain| chain.operations.as_slice());
                // 文件模板按节点缓存。屏幕模板必须在每次执行时重新采集，不能复用首帧。
                let live_template;
                let template = match template_chain.as_ref().map(|chain| &chain.source) {
                    Some(ImageSourceRef::Screen) => {
                        live_template = crate::kmauto::vision::capture_preprocessed_screen(
                            template_operations,
                        )?
                        .image;
                        &live_template
                    }
                    file => {
                        let path = match file {
                            Some(ImageSourceRef::File(path)) => path,
                            _ => template_path,
                        };
                        if path.trim().is_empty() {
                            return Err(if file.is_some() {
                                "请先为图像输入节点选择图片".to_owned()
                            } else {
                                "请先选择识图模板或连接图像输入".to_owned()
                            });
                        }
                        match template_cache.entry(node.id) {
                            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                            std::collections::hash_map::Entry::Vacant(entry) => {
                                entry.insert(crate::kmauto::vision::load_preprocessed_image(
                                    path,
                                    template_operations,
                                )?)
                            }
                        }
                    }
                };
                let scene_chain = image_preprocessing_chain(&index, node.id, "scene")
                    .map_err(|error| format!("画面输入无效：{error}"))?;
                let scene = scene_chain.as_ref().map(resolve_scene_chain).transpose()?;
                match crate::kmauto::vision::find_prepared_image_in_scene(
                    template,
                    scene.as_ref(),
                    template_operations,
                )? {
                    Some(found) => {
                        let matched = found.score >= *threshold;
                        let position = Some((found.x, found.y));
                        if matched {
                            last_match = Some(found);
                        } else {
                            last_match = None;
                        }
                        set_cv_result(
                            &progress,
                            node.id,
                            CvMatchResult {
                                matched,
                                position,
                                score: Some(found.score),
                            },
                        );
                        if matched { "found" } else { "not_found" }
                    }
                    None => {
                        last_match = None;
                        set_cv_result(
                            &progress,
                            node.id,
                            CvMatchResult {
                                matched: false,
                                position: None,
                                score: None,
                            },
                        );
                        "not_found"
                    }
                }
            }
            NodeKind::MoveToMatch => {
                let matched = last_match.ok_or_else(|| {
                    "没有可用的识图结果，请从识图节点的“找到”分支连接此节点".to_owned()
                })?;
                let movement = index
                    .input_source(node.id, "movement")
                    .and_then(|id| index.node(id))
                    .and_then(|node| match &node.kind {
                        NodeKind::MatchMoveSettings { mode, milliseconds } => {
                            Some((*mode, *milliseconds))
                        }
                        _ => None,
                    });
                match movement {
                    Some((MatchMoveMode::Straight, milliseconds)) => {
                        move_mouse_smooth(enigo, matched.x, matched.y, milliseconds, control)?;
                    }
                    Some((MatchMoveMode::Curve, milliseconds)) => {
                        move_mouse_bezier(enigo, matched.x, matched.y, milliseconds, control)?;
                    }
                    None => enigo
                        .move_mouse(matched.x, matched.y, Coordinate::Abs)
                        .map_err(input_error)?,
                }
                "next"
            }
            NodeKind::CheckPixelColor { .. }
            | NodeKind::ImageInput { .. }
            | NodeKind::ScreenView
            | NodeKind::ImageEdit { .. }
            | NodeKind::ImageGrayscale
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
            | NodeKind::ImageBrightness { .. }
            | NodeKind::ImageConvolve { .. }
            | NodeKind::ImageAdaptiveThreshold { .. }
            | NodeKind::ImageMorphology { .. }
            | NodeKind::BooleanValue { .. }
            | NodeKind::LogicNot
            | NodeKind::LogicAnd
            | NodeKind::LogicOr
            | NodeKind::CompareValues { .. }
            | NodeKind::MatchMoveSettings { .. }
            | NodeKind::Comment { .. } => {
                debug_assert!(node.kind.is_data_node());
                return Err(format!(
                    "“{}”是数据节点，不能作为流程节点执行，请通过数据端口连接",
                    node.kind.title()
                ));
            }
            NodeKind::Repeat { count } => {
                let limit = (*count).clamp(1, 1000);
                if repeat_state.advance(node.id, limit) {
                    let completed = repeat_state.completed.get(&node.id).copied().unwrap_or(0);
                    set_active_progress(
                        &progress,
                        node.id,
                        format!("执行：重复 {completed}/{limit}"),
                    );
                    "body"
                } else {
                    "done"
                }
            }
            NodeKind::RepeatWhile { max_iterations } => {
                let condition =
                    resolve_boolean_input(&index, node.id, "condition", &mut condition_visited)?;
                let limit = (*max_iterations).clamp(1, 1000);
                if condition && repeat_state.advance(node.id, limit) {
                    let completed = repeat_state.completed.get(&node.id).copied().unwrap_or(0);
                    set_active_progress(
                        &progress,
                        node.id,
                        format!("执行：条件循环 {completed}/{limit}"),
                    );
                    "body"
                } else {
                    if !condition {
                        repeat_state.completed.remove(&node.id);
                        if repeat_state.active_bodies.last() == Some(&node.id) {
                            repeat_state.active_bodies.pop();
                        }
                    }
                    "done"
                }
            }
            NodeKind::LaunchApp { path, args } => {
                launch_app(path, args)?;
                "next"
            }
            NodeKind::SaveImage { path } => {
                let path = path.trim();
                if path.is_empty() {
                    return Err("请先为“保存图像”节点填写保存路径".to_owned());
                }
                let chain = image_preprocessing_chain(&index, node.id, "image")?
                    .ok_or_else(|| "请将图像输入或屏幕视图连接到“保存图像”节点".to_owned())?;
                let source_path = resolve_image_source_path(&chain.source)?;
                let output = png_output_path(path);
                crate::kmauto::vision::save_processed_image(
                    &source_path,
                    &chain.operations,
                    &output,
                )?;
                "next"
            }
            NodeKind::Stop => {
                set_progress(&progress, "流程结束".to_owned(), true, false);
                return Ok(());
            }
        };

        let Some(next) = index
            .next_flow(node.id, output)
            .or_else(|| linked_fallback(&mut pending, &repeat_state))
        else {
            set_progress(&progress, "流程结束".to_owned(), true, false);
            return Ok(());
        };
        current = next;
    }
}

/// 图像预处理链的起点：磁盘图片或实时屏幕。
///
/// `Screen` 只是标记来源，真正截图由调用方按需执行（`resolve_image_source_path` /
/// `resolve_scene_chain`），因此回溯连线本身不会触发屏幕采集，便于单元测试。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum ImageSourceRef {
    File(String),
    Screen,
}

/// 从某个输入端口回溯得到的完整图像来源与按执行顺序排列的预处理操作。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ImageChain {
    pub(crate) source: ImageSourceRef,
    pub(crate) operations: Vec<ImagePreprocess>,
}

impl RunIndex<'_> {
    /// 预览与运行共用上游解析。处理节点展示自身输出，识图的两个输入分开解析。
    pub(crate) fn preview_chain(
        &self,
        id: u64,
        port: &'static str,
    ) -> Result<Option<ImageChain>, String> {
        let Some(node) = self.node(id) else {
            return Ok(None);
        };
        let source = match &node.kind {
            NodeKind::ImageInput { path } => ImageSourceRef::File(path.clone()),
            NodeKind::ScreenView => ImageSourceRef::Screen,
            kind => {
                if let Some(mut chain) = image_preprocessing_chain(self, id, port)? {
                    if let Some(op) = image_preprocess_operation(kind) {
                        chain.operations.push(op);
                    }
                    return Ok(Some(chain));
                }
                match kind {
                    NodeKind::FindImage { template_path, .. } if port == "image" => {
                        ImageSourceRef::File(template_path.clone())
                    }
                    _ => return Ok(None),
                }
            }
        };
        Ok(Some(ImageChain {
            source,
            operations: Vec::new(),
        }))
    }
}

/// 从 `target_id` 节点的 `input_port` 输入端口向上回溯，得到图像来源与预处理链。
///
/// - `Ok(None)`：该输入端口没有连线（可选输入，例如 CV 识图节点的 “scene” 端口）。
/// - `Err`：连线成环、节点不存在或连接了不兼容的节点。
fn image_preprocessing_chain<'a>(
    index: &RunIndex<'a>,
    target_id: u64,
    input_port: &'a str,
) -> Result<Option<ImageChain>, String> {
    let mut current = index.input_source(target_id, input_port);
    let mut visited = HashSet::new();
    let mut operations = Vec::new();
    while let Some(source_id) = current {
        if !visited.insert(source_id) {
            return Err("图像预处理连线不能形成循环".to_owned());
        }
        let source = index
            .node(source_id)
            .ok_or_else(|| format!("找不到图像处理节点 {source_id}"))?;
        match &source.kind {
            NodeKind::ImageInput { path } => {
                operations.reverse();
                return Ok(Some(ImageChain {
                    source: ImageSourceRef::File(path.clone()),
                    operations,
                }));
            }
            NodeKind::ScreenView => {
                operations.reverse();
                return Ok(Some(ImageChain {
                    source: ImageSourceRef::Screen,
                    operations,
                }));
            }
            _ => {}
        }
        let operation = image_preprocess_operation(&source.kind)
            .ok_or_else(|| "图像输入端口连接到了不兼容的节点".to_owned())?;
        operations.push(operation);
        // 只有第一跳使用调用方指定的端口（如 CV 识图的 “scene”）；
        // 预处理节点之间一律通过 “image” 端口串联。
        current = index.input_source(source_id, "image");
    }
    Ok(None)
}

/// 单个图像数据节点对应的预处理操作；非图像预处理节点返回 `None`。
///
/// 这是节点类型到 `vision::ImagePreprocess` 的唯一映射点，回溯连线与单元测试共用。
fn image_preprocess_operation(kind: &NodeKind) -> Option<ImagePreprocess> {
    Some(match kind {
        NodeKind::ImageGrayscale => ImagePreprocess::Grayscale,
        NodeKind::ImageThreshold { level } => ImagePreprocess::Threshold(*level),
        NodeKind::ImageBlur { radius } => ImagePreprocess::Blur(*radius),
        NodeKind::ImageEdges { threshold } => ImagePreprocess::Edges(*threshold),
        NodeKind::ImageContrast { amount } => ImagePreprocess::Contrast(*amount),
        NodeKind::ImageResize { width, height } => ImagePreprocess::Resize {
            width: *width,
            height: *height,
        },
        NodeKind::ImageFlip { mode } => ImagePreprocess::Flip { mode: *mode },
        NodeKind::ImageRotate { degrees } => ImagePreprocess::Rotate { degrees: *degrees },
        NodeKind::ImageInvert => ImagePreprocess::Invert,
        NodeKind::ImageMedianBlur { radius } => ImagePreprocess::MedianBlur { radius: *radius },
        NodeKind::ImageDilate { radius } => ImagePreprocess::Dilate { radius: *radius },
        NodeKind::ImageErode { radius } => ImagePreprocess::Erode { radius: *radius },
        NodeKind::ImageSharpen { amount } => ImagePreprocess::Sharpen { amount: *amount },
        NodeKind::ImageEqualize => ImagePreprocess::Equalize,
        NodeKind::ImageBrightness { delta } => ImagePreprocess::Brightness { delta: *delta },
        NodeKind::ImageConvolve { kernel } => ImagePreprocess::Convolve {
            kernel: kernel.clone(),
        },
        NodeKind::ImageAdaptiveThreshold { block_size, c } => ImagePreprocess::AdaptiveThreshold {
            block_size: *block_size,
            c: *c,
        },
        NodeKind::ImageMorphology { mode, radius } => ImagePreprocess::Morphology {
            mode: *mode,
            radius: *radius,
        },
        NodeKind::ImageEdit {
            crop_left,
            crop_top,
            crop_right,
            crop_bottom,
            brush_size,
            paint_color,
            strokes,
            shapes,
        } => ImagePreprocess::ManualEdit {
            crop_left: *crop_left,
            crop_top: *crop_top,
            crop_right: *crop_right,
            crop_bottom: *crop_bottom,
            brush_size: *brush_size,
            paint_color: *paint_color,
            strokes: strokes.clone(),
            shapes: shapes.clone(),
        },
        _ => return None,
    })
}

/// 把图像链的起点解析为 vision 可用的文件路径。
///
/// `File` 直接复用；`Screen` 为兼容旧版“屏幕视图 → 识图/保存”流程，按需截取第一块屏幕
/// 到临时 PNG（与旧实现一致）。
fn resolve_image_source_path(source: &ImageSourceRef) -> Result<String, String> {
    match source {
        ImageSourceRef::File(path) => Ok(path.clone()),
        ImageSourceRef::Screen => Ok(crate::kmauto::vision::capture_screen_preview()?
            .to_string_lossy()
            .into_owned()),
    }
}

/// 把 CV 识图的 “scene” 输入链解析为可直接匹配的 `GrayScene`。
///
/// 文件来源使用文件自身的预处理链，逻辑坐标从 (0, 0) 开始；屏幕来源同时保留显示器原点，
/// 匹配结果由 vision 换算回绝对屏幕坐标。
fn resolve_scene_chain(chain: &ImageChain) -> Result<GrayScene, String> {
    match &chain.source {
        ImageSourceRef::File(path) => {
            if path.trim().is_empty() {
                return Err("请先为画面输入的图像节点选择图片".to_owned());
            }
            let image = crate::kmauto::vision::load_preprocessed_image(path, &chain.operations)
                .map_err(|error| format!("无法读取画面输入：{error}"))?;
            Ok(GrayScene {
                image,
                origin: (0, 0),
            })
        }
        ImageSourceRef::Screen => {
            crate::kmauto::vision::capture_preprocessed_screen(&chain.operations)
                .map_err(|error| format!("无法截取画面输入：{error}"))
        }
    }
}

fn mouse_button(button: MouseButton) -> Button {
    match button {
        MouseButton::Left => Button::Left,
        MouseButton::Right => Button::Right,
        MouseButton::Middle => Button::Middle,
        MouseButton::Back => Button::Back,
        MouseButton::Forward => Button::Forward,
    }
}

fn move_mouse_smooth(
    enigo: &mut Enigo,
    target_x: i32,
    target_y: i32,
    milliseconds: u64,
    control: &AtomicU8,
) -> Result<(), String> {
    let (start_x, start_y) = enigo.location().map_err(input_error)?;
    let duration = milliseconds.clamp(1, 30_000);
    let steps = duration.div_ceil(16).max(1);
    for step in 1..=steps {
        wait_interruptibly(duration.div_ceil(steps), control)?;
        let t = step as f64 / steps as f64;
        let eased = 1.0 - (1.0 - t).powi(3);
        let x = (start_x as f64 + (target_x - start_x) as f64 * eased).round() as i32;
        let y = (start_y as f64 + (target_y - start_y) as f64 * eased).round() as i32;
        enigo
            .move_mouse(x, y, Coordinate::Abs)
            .map_err(input_error)?;
    }
    enigo
        .move_mouse(target_x, target_y, Coordinate::Abs)
        .map_err(input_error)
}

fn move_mouse_bezier(
    enigo: &mut Enigo,
    target_x: i32,
    target_y: i32,
    milliseconds: u64,
    control: &AtomicU8,
) -> Result<(), String> {
    let (start_x, start_y) = enigo.location().map_err(input_error)?;
    let duration = milliseconds.clamp(1, 30_000);
    let steps = duration.div_ceil(16).max(1);
    let dx = f64::from(target_x - start_x);
    let dy = f64::from(target_y - start_y);
    let distance = dx.hypot(dy);
    let curve = (distance * 0.18).min(160.0);
    let normal_x = if distance > 0.0 { -dy / distance } else { 0.0 };
    let normal_y = if distance > 0.0 { dx / distance } else { 0.0 };
    let control_1 = (
        f64::from(start_x) + dx * 0.25 + normal_x * curve,
        f64::from(start_y) + dy * 0.25 + normal_y * curve,
    );
    let control_2 = (
        f64::from(start_x) + dx * 0.75 + normal_x * curve,
        f64::from(start_y) + dy * 0.75 + normal_y * curve,
    );

    for step in 1..=steps {
        wait_interruptibly(duration.div_ceil(steps), control)?;
        let t = step as f64 / steps as f64;
        let inverse = 1.0 - t;
        let x = inverse.powi(3) * f64::from(start_x)
            + 3.0 * inverse.powi(2) * t * control_1.0
            + 3.0 * inverse * t.powi(2) * control_2.0
            + t.powi(3) * f64::from(target_x);
        let y = inverse.powi(3) * f64::from(start_y)
            + 3.0 * inverse.powi(2) * t * control_1.1
            + 3.0 * inverse * t.powi(2) * control_2.1
            + t.powi(3) * f64::from(target_y);
        enigo
            .move_mouse(x.round() as i32, y.round() as i32, Coordinate::Abs)
            .map_err(input_error)?;
    }
    enigo
        .move_mouse(target_x, target_y, Coordinate::Abs)
        .map_err(input_error)
}

pub fn finish_progress(progress: &SharedProgress, result: &Result<(), String>) {
    match result {
        Ok(()) => set_progress(progress, "流程结束".to_owned(), true, false),
        Err(message) => set_progress(progress, message.clone(), true, true),
    }
}

fn set_progress(progress: &SharedProgress, message: String, finished: bool, failed: bool) {
    if let Ok(mut progress) = progress.lock() {
        progress.message = message;
        progress.finished = finished;
        progress.failed = failed;
        if finished {
            progress.active_node = None;
        }
    }
}

fn set_active_progress(progress: &SharedProgress, active_node: u64, message: String) {
    if let Ok(mut progress) = progress.lock() {
        progress.message = message;
        progress.finished = false;
        progress.failed = false;
        progress.active_node = Some(active_node);
    }
}

fn set_cv_result(progress: &SharedProgress, node_id: u64, result: CvMatchResult) {
    if let Ok(mut progress) = progress.lock() {
        progress.cv_results.insert(node_id, result);
        // 每次写入都递增版本号，UI 可据此跳过未变化时的整表克隆。
        progress.cv_revision = progress.cv_revision.wrapping_add(1);
    }
}

fn wait_while_paused(control: &AtomicU8) -> Result<(), String> {
    loop {
        match control.load(Ordering::Relaxed) {
            CONTROL_STOPPED => return Err("已停止".to_owned()),
            CONTROL_PAUSED => thread::sleep(Duration::from_millis(24)),
            _ => return Ok(()),
        }
    }
}

fn wait_interruptibly(milliseconds: u64, control: &AtomicU8) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_millis(milliseconds);
    while Instant::now() < deadline {
        wait_while_paused(control)?;
        let remaining = deadline.saturating_duration_since(Instant::now());
        thread::sleep(remaining.min(Duration::from_millis(12)));
    }
    Ok(())
}

fn input_error(error: enigo::InputError) -> String {
    format!("键鼠操作失败：{error}")
}

fn png_output_path(path: &str) -> PathBuf {
    let path = Path::new(path);
    if path.extension().is_none() {
        PathBuf::from(format!("{}.png", path.display()))
    } else {
        path.to_path_buf()
    }
}

#[cfg(not(windows))]
fn is_url(path: &str) -> bool {
    let lower = path.trim().to_ascii_lowercase();
    lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("www.")
        || lower.starts_with("ftp://")
}

fn split_command_args(args: &str) -> Vec<String> {
    let mut result = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut started = false;
    for ch in args.chars() {
        match quote {
            Some(active) => {
                if ch == active {
                    quote = None;
                } else {
                    current.push(ch);
                }
            }
            None => {
                if ch == '"' || ch == '\'' {
                    quote = Some(ch);
                    started = true;
                } else if ch.is_whitespace() {
                    if started {
                        result.push(std::mem::take(&mut current));
                        started = false;
                    }
                } else {
                    current.push(ch);
                    started = true;
                }
            }
        }
    }
    if started {
        result.push(current);
    }
    result
}

fn launch_app(path: &str, args: &str) -> Result<(), String> {
    let path = path.trim();
    if path.is_empty() {
        return Err("请先为“打开程序”节点填写程序路径或网址".to_owned());
    }
    let arguments = split_command_args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let mut line = String::from("/C start \"\" ");
        line.push_str(&quote_cmd_token(path));
        for argument in &arguments {
            line.push(' ');
            line.push_str(&quote_cmd_token(argument));
        }
        std::process::Command::new("cmd")
            .raw_arg(line)
            .spawn()
            .map_err(|error| format!("无法打开“{path}”：{error}"))?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let mut command = if is_url(path) {
            let opener = if cfg!(target_os = "macos") {
                "open"
            } else {
                "xdg-open"
            };
            let mut command = std::process::Command::new(opener);
            command.arg(path);
            command
        } else {
            let mut command = std::process::Command::new(path);
            command.args(&arguments);
            command
        };
        command
            .spawn()
            .map_err(|error| format!("无法启动“{path}”：{error}"))?;
        Ok(())
    }
}

#[cfg(windows)]
fn quote_cmd_token(value: &str) -> String {
    let needs_quotes = value.is_empty()
        || value
            .chars()
            .any(|ch| ch.is_whitespace() || matches!(ch, '&' | '|' | '<' | '>' | '^' | '(' | ')'));
    if !needs_quotes {
        return value.to_owned();
    }
    format!("\"{}\"", value.replace('"', "\"\""))
}

pub fn parse_key(value: &str) -> Option<Key> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return None;
    }
    let normalized = trimmed
        .to_ascii_uppercase()
        .replace('_', "")
        .replace(' ', "")
        .replace('-', "");
    if let Some(number) = normalized
        .strip_prefix('F')
        .and_then(|number| number.parse::<u16>().ok())
    {
        return function_key(number);
    }
    if let Some(number) = normalized
        .strip_prefix("NUMPAD")
        .and_then(|number| number.parse::<u8>().ok())
    {
        return numpad_key(number);
    }
    Some(match normalized.as_str() {
        "ENTER" | "RETURN" => Key::Return,
        "SPACE" | "SPACEBAR" => Key::Space,
        "TAB" => Key::Tab,
        "ESC" | "ESCAPE" => Key::Escape,
        "BACKSPACE" => Key::Backspace,
        "DELETE" | "DEL" => Key::Delete,
        "SHIFT" => Key::Shift,
        "LEFTSHIFT" | "LSHIFT" => Key::LShift,
        "RIGHTSHIFT" | "RSHIFT" => Key::RShift,
        "CTRL" | "CONTROL" => Key::Control,
        "LEFTCTRL" | "LEFTCONTROL" | "LCTRL" => Key::LControl,
        "RIGHTCTRL" | "RIGHTCONTROL" | "RCTRL" => Key::RControl,
        "ALT" => Key::Alt,
        "LEFTALT" | "LALT" | "LEFTMENU" | "LMENU" => Key::Alt,
        "RIGHTALT" | "RALT" | "RIGHTMENU" | "RMENU" => Key::Alt,
        "UP" | "UPARROW" => Key::UpArrow,
        "DOWN" | "DOWNARROW" => Key::DownArrow,
        "LEFT" | "LEFTARROW" => Key::LeftArrow,
        "RIGHT" | "RIGHTARROW" => Key::RightArrow,
        "HOME" => Key::Home,
        "END" => Key::End,
        "PAGEUP" => Key::PageUp,
        "PAGEDOWN" => Key::PageDown,
        "CAPSLOCK" => Key::CapsLock,
        #[cfg(any(target_os = "windows", all(unix, not(target_os = "macos"))))]
        "PAUSE" => Key::Pause,
        #[cfg(any(target_os = "windows", all(unix, not(target_os = "macos"))))]
        "CLEAR" => Key::Clear,
        #[cfg(any(target_os = "windows", all(unix, not(target_os = "macos"))))]
        "PRINTSCREEN" | "PRINTSCR" | "SNAPSHOT" => Key::PrintScr,
        #[cfg(any(target_os = "windows", all(unix, not(target_os = "macos"))))]
        "INSERT" | "INS" => Key::Insert,
        #[cfg(any(target_os = "windows", all(unix, not(target_os = "macos"))))]
        "NUMLOCK" => Key::Numlock,
        #[cfg(target_os = "windows")]
        "SCROLLLOCK" | "SCROLL" => Key::Scroll,
        #[cfg(all(unix, not(target_os = "macos")))]
        "SCROLLLOCK" | "SCROLL" => Key::ScrollLock,
        "ADD" | "ADDKEY" | "NUMPADADD" => Key::Add,
        "SUBTRACT" | "SUBTRACTKEY" | "NUMPADSUBTRACT" => Key::Subtract,
        "MULTIPLY" | "MULTIPLYKEY" | "NUMPADMULTIPLY" => Key::Multiply,
        "DIVIDE" | "DIVIDEKEY" | "NUMPADDIVIDE" => Key::Divide,
        "DECIMAL" | "DECIMALKEY" | "NUMPADDECIMAL" => Key::Decimal,
        _ => {
            let mut chars = trimmed.chars();
            let ch = chars.next()?;
            if chars.next().is_some() {
                return None;
            }
            Key::Unicode(ch)
        }
    })
}

fn function_key(number: u16) -> Option<Key> {
    Some(match number {
        1 => Key::F1,
        2 => Key::F2,
        3 => Key::F3,
        4 => Key::F4,
        5 => Key::F5,
        6 => Key::F6,
        7 => Key::F7,
        8 => Key::F8,
        9 => Key::F9,
        10 => Key::F10,
        11 => Key::F11,
        12 => Key::F12,
        13 => Key::F13,
        14 => Key::F14,
        15 => Key::F15,
        16 => Key::F16,
        17 => Key::F17,
        18 => Key::F18,
        19 => Key::F19,
        20 => Key::F20,
        #[cfg(any(target_os = "windows", all(unix, not(target_os = "macos"))))]
        21 => Key::F21,
        #[cfg(any(target_os = "windows", all(unix, not(target_os = "macos"))))]
        22 => Key::F22,
        #[cfg(any(target_os = "windows", all(unix, not(target_os = "macos"))))]
        23 => Key::F23,
        #[cfg(any(target_os = "windows", all(unix, not(target_os = "macos"))))]
        24 => Key::F24,
        _ => return None,
    })
}

fn numpad_key(number: u8) -> Option<Key> {
    Some(match number {
        0 => Key::Numpad0,
        1 => Key::Numpad1,
        2 => Key::Numpad2,
        3 => Key::Numpad3,
        4 => Key::Numpad4,
        5 => Key::Numpad5,
        6 => Key::Numpad6,
        7 => Key::Numpad7,
        8 => Key::Numpad8,
        9 => Key::Numpad9,
        _ => return None,
    })
}

fn is_key_down(key: &str) -> Result<bool, String> {
    let code = virtual_key(key).ok_or_else(|| format!("无法识别按键：{key}"))?;
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
        let state = unsafe { GetAsyncKeyState(i32::from(code)) };
        Ok(state & i16::MIN != 0)
    }
    #[cfg(not(windows))]
    {
        let _ = code;
        Err("按键状态判断目前仅支持 Windows".to_owned())
    }
}

fn is_mouse_button_down(button: MouseButton) -> Result<bool, String> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
            GetAsyncKeyState, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON, VK_XBUTTON1, VK_XBUTTON2,
        };
        let code = match button {
            MouseButton::Left => VK_LBUTTON,
            MouseButton::Right => VK_RBUTTON,
            MouseButton::Middle => VK_MBUTTON,
            MouseButton::Back => VK_XBUTTON1,
            MouseButton::Forward => VK_XBUTTON2,
        };
        let state = unsafe { GetAsyncKeyState(i32::from(code)) };
        Ok(state & i16::MIN != 0)
    }
    #[cfg(not(windows))]
    {
        let _ = button;
        Err("鼠标按键状态判断目前仅支持 Windows".to_owned())
    }
}

/// 等待用户下一次按下任意鼠标键，并返回虚拟桌面坐标。
///
/// 会先等待当前按住的键全部释放，避免把触发“拾取坐标”的那次点击本身当成结果。
pub fn wait_for_next_mouse_press(timeout: Duration) -> Result<(i32, i32), String> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::POINT;
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
            GetAsyncKeyState, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON, VK_XBUTTON1, VK_XBUTTON2,
        };
        use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;

        let buttons = [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON, VK_XBUTTON1, VK_XBUTTON2];
        let any_button_down = || {
            buttons
                .iter()
                .any(|button| unsafe { GetAsyncKeyState(i32::from(*button)) } & i16::MIN != 0)
        };
        let deadline = Instant::now() + timeout;
        while any_button_down() {
            if Instant::now() >= deadline {
                return Err("等待鼠标按下超时".to_owned());
            }
            thread::sleep(Duration::from_millis(8));
        }
        while Instant::now() < deadline {
            if any_button_down() {
                let mut point = POINT { x: 0, y: 0 };
                if unsafe { GetCursorPos(&mut point) } == 0 {
                    return Err("无法读取鼠标位置".to_owned());
                }
                return Ok((point.x, point.y));
            }
            thread::sleep(Duration::from_millis(8));
        }
        Err("等待鼠标按下超时".to_owned())
    }
    #[cfg(not(windows))]
    {
        let _ = timeout;
        Err("鼠标坐标拾取目前仅支持 Windows".to_owned())
    }
}

fn resolve_boolean_input<'a>(
    index: &RunIndex<'a>,
    node_id: u64,
    input: &'a str,
    visited: &mut HashSet<u64>,
) -> Result<bool, String> {
    let title = index
        .node(node_id)
        .map(|node| node.kind.title())
        .unwrap_or("未知");
    let source_id = index
        .input_source(node_id, input)
        .ok_or_else(|| format!("“{title}”节点的“{input}”输入尚未连接"))?;
    resolve_boolean_node(index, source_id, visited)
}

fn resolve_boolean_node<'a>(
    index: &RunIndex<'a>,
    node_id: u64,
    visited: &mut HashSet<u64>,
) -> Result<bool, String> {
    if !visited.insert(node_id) {
        return Err("逻辑数据连线不能形成循环".to_owned());
    }
    let result = (|| {
        let node = index
            .node(node_id)
            .ok_or_else(|| format!("找不到逻辑节点 {node_id}"))?;
        match &node.kind {
            NodeKind::BooleanValue { value } => Ok(*value),
            NodeKind::CompareValues {
                left,
                right,
                operator,
            } => Ok(operator.matches(*left, *right)),
            NodeKind::CheckPixelColor {
                x,
                y,
                color,
                tolerance,
            } => {
                let (red, green, blue) = crate::kmauto::vision::sample_screen_pixel(*x, *y)?;
                let expected = [
                    ((*color >> 16) & 0xFF) as u8,
                    ((*color >> 8) & 0xFF) as u8,
                    (*color & 0xFF) as u8,
                ];
                Ok([red, green, blue]
                    .into_iter()
                    .zip(expected)
                    .all(|(actual, expected)| actual.abs_diff(expected) <= *tolerance))
            }
            NodeKind::LogicNot => Ok(!resolve_boolean_input(index, node_id, "boolean", visited)?),
            NodeKind::LogicAnd => Ok(resolve_boolean_input(index, node_id, "a", visited)?
                && resolve_boolean_input(index, node_id, "b", visited)?),
            NodeKind::LogicOr => Ok(resolve_boolean_input(index, node_id, "a", visited)?
                || resolve_boolean_input(index, node_id, "b", visited)?),
            NodeKind::IfBoolean => Ok(resolve_boolean_input(index, node_id, "condition", visited)?),
            _ => Err(format!("节点“{}”没有布尔值输出", node.kind.title())),
        }
    })();
    visited.remove(&node_id);
    result
}

fn virtual_key(key: &str) -> Option<u16> {
    let key = key
        .trim()
        .to_ascii_uppercase()
        .replace('_', "")
        .replace(' ', "")
        .replace('-', "");
    if key.len() == 1 {
        return key
            .as_bytes()
            .first()
            .copied()
            .filter(|code| code.is_ascii_alphanumeric())
            .map(u16::from);
    }
    if let Some(number) = key
        .strip_prefix('F')
        .and_then(|number| number.parse::<u16>().ok())
    {
        if (1..=24).contains(&number) {
            return Some(0x70 + number - 1);
        }
    }
    if let Some(number) = key
        .strip_prefix("NUMPAD")
        .and_then(|number| number.parse::<u16>().ok())
        && number <= 9
    {
        return Some(0x60 + number);
    }
    Some(match key.as_str() {
        "ENTER" | "RETURN" => 0x0D,
        "SHIFT" => 0x10,
        "LEFTSHIFT" | "LSHIFT" => 0xA0,
        "RIGHTSHIFT" | "RSHIFT" => 0xA1,
        "CTRL" | "CONTROL" => 0x11,
        "LEFTCTRL" | "LEFTCONTROL" | "LCTRL" => 0xA2,
        "RIGHTCTRL" | "RIGHTCONTROL" | "RCTRL" => 0xA3,
        "ALT" => 0x12,
        "LEFTALT" | "LALT" | "LEFTMENU" | "LMENU" => 0xA4,
        "RIGHTALT" | "RALT" | "RIGHTMENU" | "RMENU" => 0xA5,
        "ESC" | "ESCAPE" => 0x1B,
        "SPACE" | "SPACEBAR" => 0x20,
        "LEFT" | "LEFTARROW" => 0x25,
        "UP" | "UPARROW" => 0x26,
        "RIGHT" | "RIGHTARROW" => 0x27,
        "DOWN" | "DOWNARROW" => 0x28,
        "BACKSPACE" => 0x08,
        "TAB" => 0x09,
        "DELETE" | "DEL" => 0x2E,
        "HOME" => 0x24,
        "END" => 0x23,
        "PAGEUP" => 0x21,
        "PAGEDOWN" => 0x22,
        "INSERT" | "INS" => 0x2D,
        "PRINTSCREEN" | "PRINTSCR" | "SNAPSHOT" => 0x2C,
        "CLEAR" => 0x0C,
        "PAUSE" => 0x13,
        "CAPSLOCK" => 0x14,
        "NUMLOCK" => 0x90,
        "SCROLLLOCK" | "SCROLL" => 0x91,
        "ADD" | "ADDKEY" | "NUMPADADD" => 0x6B,
        "SUBTRACT" | "SUBTRACTKEY" | "NUMPADSUBTRACT" => 0x6D,
        "MULTIPLY" | "MULTIPLYKEY" | "NUMPADMULTIPLY" => 0x6A,
        "DIVIDE" | "DIVIDEKEY" | "NUMPADDIVIDE" => 0x6F,
        "DECIMAL" | "DECIMALKEY" | "NUMPADDECIMAL" => 0x6E,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kmauto::model::{CompareOperator, Edge, FlipMode, Node};

    #[test]
    fn virtual_keys_map_common_names() {
        assert_eq!(virtual_key("F1"), Some(0x70));
        assert_eq!(virtual_key("f13"), Some(0x7C));
        assert_eq!(virtual_key("numpad0"), Some(0x60));
        assert_eq!(virtual_key("CTRL"), Some(0x11));
        assert_eq!(virtual_key("a"), Some(0x41));
        assert_eq!(virtual_key("ENTER"), Some(0x0D));
        assert_eq!(virtual_key("F25"), None);
        assert_eq!(virtual_key(""), None);
    }

    #[test]
    fn split_command_args_handles_quotes_and_spaces() {
        assert_eq!(
            split_command_args("--foo bar  --baz=\"hello world\""),
            vec!["--foo", "bar", "--baz=hello world"]
        );
        assert_eq!(split_command_args("'a b' c"), vec!["a b", "c"]);
        assert_eq!(split_command_args("   "), Vec::<String>::new());
        assert_eq!(split_command_args(""), Vec::<String>::new());
    }

    #[test]
    fn png_output_path_appends_extension_only_when_missing() {
        assert_eq!(
            png_output_path(r"C:\temp\shot"),
            PathBuf::from(r"C:\temp\shot.png")
        );
        assert_eq!(
            png_output_path(r"C:\temp\shot.PNG"),
            PathBuf::from(r"C:\temp\shot.PNG")
        );
    }

    #[cfg(windows)]
    #[test]
    fn cmd_tokens_quote_cmd_metacharacters() {
        assert_eq!(quote_cmd_token("notepad.exe"), "notepad.exe");
        assert_eq!(
            quote_cmd_token(r"C:\Program Files\app.exe"),
            r#""C:\Program Files\app.exe""#
        );
        assert_eq!(
            quote_cmd_token("https://example.com/?a=1&b=2"),
            r#""https://example.com/?a=1&b=2""#
        );
    }

    fn node(id: u64, kind: NodeKind) -> Node {
        Node {
            id,
            kind,
            x: 0.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
        }
    }

    fn boolean_edge(from: u64, to: u64, input: &str) -> Edge {
        Edge {
            from,
            output: "boolean".to_owned(),
            to,
            input: input.to_owned(),
        }
    }

    fn flow_edge(from: u64, output: &str, to: u64) -> Edge {
        Edge {
            from,
            output: output.to_owned(),
            to,
            input: "flow".to_owned(),
        }
    }

    fn image_edge(from: u64, to: u64, input: &str) -> Edge {
        Edge {
            from,
            output: "image".to_owned(),
            to,
            input: input.to_owned(),
        }
    }

    fn run_index(graph: &Graph) -> RunIndex<'_> {
        RunIndex::build(graph)
    }

    #[test]
    fn boolean_nodes_evaluate_compare_and_logic() {
        let mut graph = Graph::new();
        graph.nodes.push(node(
            10,
            NodeKind::CompareValues {
                left: 7,
                right: 3,
                operator: CompareOperator::Greater,
            },
        ));
        graph.nodes.push(node(11, NodeKind::LogicNot));
        graph.edges.push(boolean_edge(10, 11, "boolean"));

        let index = run_index(&graph);
        assert!(resolve_boolean_node(&index, 10, &mut HashSet::new()).unwrap());
        assert!(!resolve_boolean_node(&index, 11, &mut HashSet::new()).unwrap());
    }

    #[test]
    fn boolean_cycle_is_rejected() {
        let mut graph = Graph::new();
        graph.nodes.push(node(5, NodeKind::LogicNot));
        graph.edges.push(boolean_edge(5, 5, "boolean"));

        let index = run_index(&graph);
        let error = resolve_boolean_node(&index, 5, &mut HashSet::new()).unwrap_err();
        assert!(error.contains("循环"), "unexpected error: {error}");
    }

    #[test]
    fn run_index_matches_linear_graph_lookups() {
        let graph = Graph::showcase();
        let index = run_index(&graph);

        assert_eq!(index.start.map(|node| node.id), Some(1));
        for node in &graph.nodes {
            let indexed = index.node(node.id).expect("索引应包含所有节点");
            assert_eq!(indexed.id, node.id);
            // 索引返回的应是同一节点引用，而不是副本。
            assert!(std::ptr::eq(indexed, graph.node(node.id).unwrap()));
        }
        for edge in &graph.edges {
            if edge.input == "flow" {
                assert_eq!(
                    index.next_flow(edge.from, edge.output.as_str()),
                    graph.next_node(edge.from, &edge.output)
                );
            } else {
                assert_eq!(
                    index.input_source(edge.to, edge.input.as_str()),
                    graph.input_source(edge.to, &edge.input)
                );
            }
        }
        assert!(index.node(u64::MAX).is_none());
        assert!(index.next_flow(u64::MAX, "next").is_none());
        assert!(index.input_source(u64::MAX, "image").is_none());
        assert!(index.input_source(u64::MAX, "condition").is_none());
    }

    #[test]
    fn run_index_keeps_first_duplicate_and_ignores_unknown_ids() {
        let mut graph = Graph::new();
        graph
            .nodes
            .push(node(2, NodeKind::Wait { milliseconds: 1 }));
        graph.nodes.push(node(3, NodeKind::Stop));
        graph.edges.push(flow_edge(1, "next", 2));
        // 重复的 (from, output) 连线：与 Graph::next_node 一致，取第一条。
        graph.edges.push(flow_edge(1, "next", 3));
        // 重复 ID 节点：与 Graph::node 一致，取第一个。
        graph
            .nodes
            .push(node(1, NodeKind::Wait { milliseconds: 5 }));

        let index = run_index(&graph);
        assert!(matches!(index.node(1).unwrap().kind, NodeKind::Start));
        assert_eq!(index.next_flow(1, "next"), graph.next_node(1, "next"));
        assert_eq!(index.next_flow(1, "next"), Some(2));
        assert!(index.node(42).is_none());
    }

    #[test]
    fn run_index_has_no_start_when_missing() {
        let mut graph = Graph::new();
        graph.nodes[0].kind = NodeKind::Wait { milliseconds: 1 };
        assert!(run_index(&graph).start.is_none());
    }

    #[test]
    fn run_index_walks_large_chain() {
        let length = 1500u64;
        let mut graph = Graph::new();
        for id in 2..=length {
            graph
                .nodes
                .push(node(id, NodeKind::Wait { milliseconds: 1 }));
            graph.edges.push(flow_edge(id - 1, "next", id));
        }
        let index = run_index(&graph);
        assert_eq!(index.start.map(|node| node.id), Some(1));

        // 以索引模拟执行循环的推进方式，并逐条与线性查找对照。
        let mut current = 1;
        let mut steps = 0usize;
        while let Some(next) = index.next_flow(current, "next") {
            assert_eq!(Some(next), graph.next_node(current, "next"));
            current = next;
            steps += 1;
        }
        assert_eq!(steps, length as usize - 1);
        assert_eq!(current, length);
    }

    #[test]
    fn boolean_resolution_uses_run_index() {
        let mut graph = Graph::new();
        graph.nodes.push(node(
            10,
            NodeKind::CompareValues {
                left: 7,
                right: 3,
                operator: CompareOperator::Greater,
            },
        ));
        graph.nodes.push(node(11, NodeKind::LogicNot));
        graph
            .nodes
            .push(node(12, NodeKind::BooleanValue { value: true }));
        graph.nodes.push(node(13, NodeKind::LogicAnd));
        graph.edges.push(boolean_edge(10, 11, "boolean"));
        graph.edges.push(boolean_edge(12, 13, "a"));
        graph.edges.push(boolean_edge(11, 13, "b"));

        let index = run_index(&graph);
        assert!(resolve_boolean_node(&index, 10, &mut HashSet::new()).unwrap());
        assert!(!resolve_boolean_node(&index, 11, &mut HashSet::new()).unwrap());
        // a = true, b = !true = false。
        assert!(!resolve_boolean_node(&index, 13, &mut HashSet::new()).unwrap());
        let error =
            resolve_boolean_input(&index, 12, "condition", &mut HashSet::new()).unwrap_err();
        assert!(error.contains("尚未连接"), "unexpected error: {error}");
    }

    #[test]
    fn image_preprocessing_chain_uses_index_lookup() {
        let mut graph = Graph::new();
        graph.nodes.push(node(
            2,
            NodeKind::ImageInput {
                path: "base.png".to_owned(),
            },
        ));
        graph.nodes.push(node(3, NodeKind::ImageGrayscale));
        graph
            .nodes
            .push(node(4, NodeKind::ImageThreshold { level: 120 }));
        graph.nodes.push(node(
            5,
            NodeKind::FindImage {
                template_path: String::new(),
                threshold: 0.8,
            },
        ));
        graph
            .nodes
            .push(node(6, NodeKind::ImageContrast { amount: 15 }));
        graph.nodes.push(node(
            7,
            NodeKind::SaveImage {
                path: "out.png".to_owned(),
            },
        ));
        graph.edges.push(image_edge(2, 3, "image"));
        graph.edges.push(image_edge(3, 4, "image"));
        graph.edges.push(image_edge(4, 5, "image"));
        graph.edges.push(image_edge(4, 6, "image"));
        graph.edges.push(image_edge(6, 7, "image"));

        let index = run_index(&graph);
        let chain = image_preprocessing_chain(&index, 5, "image")
            .unwrap()
            .expect("模板链应存在");
        assert_eq!(chain.source, ImageSourceRef::File("base.png".to_owned()));
        assert_eq!(
            chain.operations,
            vec![ImagePreprocess::Grayscale, ImagePreprocess::Threshold(120)]
        );

        let chain = image_preprocessing_chain(&index, 7, "image")
            .unwrap()
            .expect("保存图像链应存在");
        assert_eq!(chain.source, ImageSourceRef::File("base.png".to_owned()));
        assert_eq!(
            chain.operations,
            vec![
                ImagePreprocess::Grayscale,
                ImagePreprocess::Threshold(120),
                ImagePreprocess::Contrast(15)
            ]
        );

        // 没有图像输入端口连接时返回 None，而不是报错。
        assert!(
            image_preprocessing_chain(&index, 99, "image")
                .unwrap()
                .is_none()
        );
        // 其他端口（如未连接的 “scene”）同样返回 None。
        assert!(
            image_preprocessing_chain(&index, 7, "scene")
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn image_preprocessing_cycle_is_rejected() {
        let mut graph = Graph::new();
        graph.nodes.push(node(2, NodeKind::ImageGrayscale));
        graph
            .nodes
            .push(node(3, NodeKind::ImageThreshold { level: 90 }));
        graph.edges.push(image_edge(2, 3, "image"));
        graph.edges.push(image_edge(3, 2, "image"));

        let index = run_index(&graph);
        let error = image_preprocessing_chain(&index, 3, "image").unwrap_err();
        assert!(error.contains("循环"), "unexpected error: {error}");
    }

    #[test]
    fn repeat_body_returns_implicitly_and_finishes_after_requested_count() {
        let mut state = RepeatState::default();

        assert!(state.advance(7, 3));
        assert_eq!(state.implicit_return(), Some(7));
        assert!(state.advance(7, 3));
        assert_eq!(state.implicit_return(), Some(7));
        assert!(state.advance(7, 3));
        assert_eq!(state.implicit_return(), Some(7));

        assert!(!state.advance(7, 3));
        assert_eq!(state.implicit_return(), None);
        assert_eq!(state.completed.get(&7), Some(&0));
    }

    #[test]
    fn nested_repeat_bodies_return_to_the_innermost_loop() {
        let mut state = RepeatState::default();

        assert!(state.advance(10, 2));
        assert!(state.advance(20, 2));
        assert!(state.advance(20, 2));
        assert_eq!(state.implicit_return(), Some(20));
        assert!(!state.advance(20, 2));
        assert_eq!(state.implicit_return(), Some(10));
        assert!(state.advance(10, 2));
        assert_eq!(state.implicit_return(), Some(10));
        assert!(!state.advance(10, 2));
        assert_eq!(state.implicit_return(), None);
    }

    #[test]
    fn body_dead_end_returns_to_repeat_node_until_done_branch() {
        let mut graph = Graph::new();
        graph.nodes.push(node(2, NodeKind::Repeat { count: 3 }));
        graph
            .nodes
            .push(node(3, NodeKind::Wait { milliseconds: 0 }));
        graph.nodes.push(node(4, NodeKind::Stop));
        graph.edges.push(flow_edge(1, "next", 2));
        graph.edges.push(flow_edge(2, "body", 3));
        graph.edges.push(flow_edge(2, "done", 4));

        let index = run_index(&graph);
        let mut state = RepeatState::default();
        assert!(state.advance(2, 3));
        assert_eq!(
            next_flow_or_repeat_return(&index, 3, "next", &state),
            Some(2)
        );

        assert!(state.advance(2, 3));
        assert!(state.advance(2, 3));
        assert!(!state.advance(2, 3));
        assert_eq!(
            next_flow_or_repeat_return(&index, 2, "done", &state),
            Some(4)
        );
    }

    #[test]
    fn cv_revision_tracks_cv_result_writes() {
        let default = RunProgress::default();
        assert_eq!(default.cv_revision, 0);

        let progress: SharedProgress = Arc::new(Mutex::new(RunProgress::default()));
        assert_eq!(progress.lock().unwrap().cv_revision, 0);
        set_cv_result(
            &progress,
            7,
            CvMatchResult {
                matched: true,
                position: Some((3, 4)),
                score: Some(0.91),
            },
        );
        assert_eq!(progress.lock().unwrap().cv_revision, 1);
        set_cv_result(
            &progress,
            7,
            CvMatchResult {
                matched: false,
                position: None,
                score: None,
            },
        );
        let state = progress.lock().unwrap();
        assert_eq!(state.cv_revision, 2);
        assert_eq!(state.cv_results.len(), 1);
        assert!(!state.cv_results.get(&7).unwrap().matched);
    }

    /// 所有图像数据节点（旧 6 个 + 新增 11 个）的映射必须一一对应。
    #[test]
    fn image_preprocess_operation_maps_every_image_node_kind() {
        let cases = vec![
            (NodeKind::ImageGrayscale, ImagePreprocess::Grayscale),
            (
                NodeKind::ImageThreshold { level: 120 },
                ImagePreprocess::Threshold(120),
            ),
            (NodeKind::ImageBlur { radius: 3 }, ImagePreprocess::Blur(3)),
            (
                NodeKind::ImageEdges { threshold: 64 },
                ImagePreprocess::Edges(64),
            ),
            (
                NodeKind::ImageContrast { amount: -20 },
                ImagePreprocess::Contrast(-20),
            ),
            (
                NodeKind::ImageResize {
                    width: 320,
                    height: 200,
                },
                ImagePreprocess::Resize {
                    width: 320,
                    height: 200,
                },
            ),
            (
                NodeKind::ImageFlip {
                    mode: FlipMode::Both,
                },
                ImagePreprocess::Flip {
                    mode: FlipMode::Both,
                },
            ),
            (
                NodeKind::ImageRotate { degrees: 270 },
                ImagePreprocess::Rotate { degrees: 270 },
            ),
            (NodeKind::ImageInvert, ImagePreprocess::Invert),
            (
                NodeKind::ImageMedianBlur { radius: 2 },
                ImagePreprocess::MedianBlur { radius: 2 },
            ),
            (
                NodeKind::ImageDilate { radius: 1 },
                ImagePreprocess::Dilate { radius: 1 },
            ),
            (
                NodeKind::ImageErode { radius: 7 },
                ImagePreprocess::Erode { radius: 7 },
            ),
            (
                NodeKind::ImageSharpen { amount: 30 },
                ImagePreprocess::Sharpen { amount: 30 },
            ),
            (NodeKind::ImageEqualize, ImagePreprocess::Equalize),
            (
                NodeKind::ImageBrightness { delta: -10 },
                ImagePreprocess::Brightness { delta: -10 },
            ),
            (
                NodeKind::ImageConvolve {
                    kernel: "0, -1, 0, -1, 5, -1, 0, -1, 0".to_owned(),
                },
                ImagePreprocess::Convolve {
                    kernel: "0, -1, 0, -1, 5, -1, 0, -1, 0".to_owned(),
                },
            ),
            (
                NodeKind::ImageEdit {
                    crop_left: 1,
                    crop_top: 2,
                    crop_right: 3,
                    crop_bottom: 4,
                    brush_size: 5,
                    paint_color: 0x00FF00,
                    strokes: Vec::new(),
                    shapes: Vec::new(),
                },
                ImagePreprocess::ManualEdit {
                    crop_left: 1,
                    crop_top: 2,
                    crop_right: 3,
                    crop_bottom: 4,
                    brush_size: 5,
                    paint_color: 0x00FF00,
                    strokes: Vec::new(),
                    shapes: Vec::new(),
                },
            ),
            (
                NodeKind::ImageAdaptiveThreshold {
                    block_size: 15,
                    c: -3,
                },
                ImagePreprocess::AdaptiveThreshold {
                    block_size: 15,
                    c: -3,
                },
            ),
            (
                NodeKind::ImageMorphology {
                    mode: crate::kmauto::model::MorphMode::Close,
                    radius: 2,
                },
                ImagePreprocess::Morphology {
                    mode: crate::kmauto::model::MorphMode::Close,
                    radius: 2,
                },
            ),
        ];
        for (kind, expected) in cases {
            assert_eq!(
                image_preprocess_operation(&kind),
                Some(expected),
                "节点映射不符：{kind:?}"
            );
        }
        // 起点节点与数据源节点本身没有预处理操作。
        assert_eq!(image_preprocess_operation(&NodeKind::Start), None);
        assert_eq!(image_preprocess_operation(&NodeKind::ScreenView), None);
        assert_eq!(
            image_preprocess_operation(&NodeKind::ImageInput {
                path: "a.png".to_owned()
            }),
            None
        );
        assert_eq!(
            image_preprocess_operation(&NodeKind::FindImage {
                template_path: String::new(),
                threshold: 0.8,
            }),
            None
        );
    }

    /// 11 个新增预处理节点串成链后，操作顺序必须与连线方向（数据流）一致。
    #[test]
    fn image_chain_collects_new_operations_in_flow_order() {
        let mut graph = Graph::new();
        graph.nodes.push(node(
            2,
            NodeKind::ImageInput {
                path: "base.png".to_owned(),
            },
        ));
        let kinds = vec![
            NodeKind::ImageResize {
                width: 100,
                height: 50,
            },
            NodeKind::ImageFlip {
                mode: FlipMode::Vertical,
            },
            NodeKind::ImageRotate { degrees: 180 },
            NodeKind::ImageInvert,
            NodeKind::ImageMedianBlur { radius: 3 },
            NodeKind::ImageDilate { radius: 2 },
            NodeKind::ImageErode { radius: 2 },
            NodeKind::ImageSharpen { amount: 40 },
            NodeKind::ImageEqualize,
            NodeKind::ImageBrightness { delta: 15 },
            NodeKind::ImageConvolve {
                kernel: "0, 0, 0, 0, 1, 0, 0, 0, 0".to_owned(),
            },
        ];
        let expected = vec![
            ImagePreprocess::Resize {
                width: 100,
                height: 50,
            },
            ImagePreprocess::Flip {
                mode: FlipMode::Vertical,
            },
            ImagePreprocess::Rotate { degrees: 180 },
            ImagePreprocess::Invert,
            ImagePreprocess::MedianBlur { radius: 3 },
            ImagePreprocess::Dilate { radius: 2 },
            ImagePreprocess::Erode { radius: 2 },
            ImagePreprocess::Sharpen { amount: 40 },
            ImagePreprocess::Equalize,
            ImagePreprocess::Brightness { delta: 15 },
            ImagePreprocess::Convolve {
                kernel: "0, 0, 0, 0, 1, 0, 0, 0, 0".to_owned(),
            },
        ];
        let mut previous = 2u64;
        for (offset, kind) in kinds.into_iter().enumerate() {
            let id = 10 + offset as u64;
            graph.nodes.push(node(id, kind));
            graph.edges.push(image_edge(previous, id, "image"));
            previous = id;
        }
        graph.nodes.push(node(
            40,
            NodeKind::FindImage {
                template_path: String::new(),
                threshold: 0.8,
            },
        ));
        graph.edges.push(image_edge(previous, 40, "image"));

        let index = run_index(&graph);
        let chain = image_preprocessing_chain(&index, 40, "image")
            .unwrap()
            .expect("模板链应存在");
        assert_eq!(chain.source, ImageSourceRef::File("base.png".to_owned()));
        assert_eq!(chain.operations, expected);
    }

    /// 屏幕来源只记录为 `Screen`，回溯连线时不得触发真实截图（否则该测试会依赖屏幕）。
    #[test]
    fn screen_view_source_defers_capture_until_execution() {
        let mut graph = Graph::new();
        graph.nodes.push(node(2, NodeKind::ScreenView));
        graph.nodes.push(node(3, NodeKind::ImageInvert));
        graph.nodes.push(node(
            4,
            NodeKind::SaveImage {
                path: "out.png".to_owned(),
            },
        ));
        graph.edges.push(image_edge(2, 3, "image"));
        graph.edges.push(image_edge(3, 4, "image"));

        let index = run_index(&graph);
        let chain = image_preprocessing_chain(&index, 4, "image")
            .unwrap()
            .expect("保存图像链应存在");
        assert_eq!(chain.source, ImageSourceRef::Screen);
        assert_eq!(chain.operations, vec![ImagePreprocess::Invert]);
    }

    /// CV 识图的 “scene” 端口回溯到独立画面链，且 “image” 端口保持模板链不变。
    #[test]
    fn find_image_scene_port_resolves_to_scene_chain() {
        let mut graph = Graph::new();
        graph.nodes.push(node(
            2,
            NodeKind::ImageInput {
                path: "template.png".to_owned(),
            },
        ));
        graph.nodes.push(node(
            3,
            NodeKind::ImageInput {
                path: "scene.png".to_owned(),
            },
        ));
        graph.nodes.push(node(
            4,
            NodeKind::ImageResize {
                width: 320,
                height: 200,
            },
        ));
        graph.nodes.push(node(
            5,
            NodeKind::FindImage {
                template_path: String::new(),
                threshold: 0.8,
            },
        ));
        graph.edges.push(image_edge(2, 5, "image"));
        graph.edges.push(image_edge(3, 4, "image"));
        graph.edges.push(image_edge(4, 5, "scene"));
        graph
            .validate()
            .expect("带 scene 输入的识图工作流应通过校验");

        let index = run_index(&graph);
        let template_chain = image_preprocessing_chain(&index, 5, "image")
            .unwrap()
            .expect("模板链应存在");
        assert_eq!(
            template_chain.source,
            ImageSourceRef::File("template.png".to_owned())
        );
        assert!(template_chain.operations.is_empty());

        let scene_chain = image_preprocessing_chain(&index, 5, "scene")
            .unwrap()
            .expect("画面链应存在");
        assert_eq!(
            scene_chain.source,
            ImageSourceRef::File("scene.png".to_owned())
        );
        assert_eq!(
            scene_chain.operations,
            vec![ImagePreprocess::Resize {
                width: 320,
                height: 200
            }]
        );

        // “scene” 端口未连接时返回 None；保存图像节点没有 “scene” 端口，同样为 None。
        assert!(
            image_preprocessing_chain(&index, 2, "scene")
                .unwrap()
                .is_none()
        );
        assert!(
            image_preprocessing_chain(&index, 5, "movement")
                .unwrap()
                .is_none()
        );
    }

    /// 画面链成环时按端口报错（识图执行时会包裹为“画面输入无效”）。
    #[test]
    fn find_image_scene_chain_cycle_is_rejected() {
        let mut graph = Graph::new();
        graph.nodes.push(node(2, NodeKind::ImageInvert));
        graph.nodes.push(node(3, NodeKind::ImageEqualize));
        graph.nodes.push(node(
            4,
            NodeKind::FindImage {
                template_path: "tpl.png".to_owned(),
                threshold: 0.8,
            },
        ));
        // 预处理节点之间通过 “image” 端口相连，识图节点从 “scene” 端口接入该链。
        graph.edges.push(image_edge(2, 3, "image"));
        graph.edges.push(image_edge(3, 2, "image"));
        graph.edges.push(image_edge(3, 4, "scene"));

        let index = run_index(&graph);
        let error = image_preprocessing_chain(&index, 4, "scene").unwrap_err();
        assert!(error.contains("循环"), "unexpected error: {error}");
    }

    /// 保存图像继续使用 “image” 输入端口，并保留新的预处理链。
    #[test]
    fn save_image_chain_uses_image_port() {
        let mut graph = Graph::new();
        graph.nodes.push(node(
            2,
            NodeKind::ImageInput {
                path: "base.png".to_owned(),
            },
        ));
        graph
            .nodes
            .push(node(3, NodeKind::ImageSharpen { amount: 20 }));
        graph.nodes.push(node(
            4,
            NodeKind::SaveImage {
                path: "out.png".to_owned(),
            },
        ));
        graph.edges.push(image_edge(2, 3, "image"));
        graph.edges.push(image_edge(3, 4, "image"));

        let index = run_index(&graph);
        let chain = image_preprocessing_chain(&index, 4, "image")
            .unwrap()
            .expect("保存图像链应存在");
        assert_eq!(chain.source, ImageSourceRef::File("base.png".to_owned()));
        assert_eq!(chain.operations.len(), 1);
    }

    /// 画面输入的 File 来源解析：预处理链生效，逻辑原点固定为 (0, 0)。
    #[test]
    fn resolve_scene_chain_loads_file_with_zero_origin() {
        let directory =
            std::env::temp_dir().join(format!("kmauto-exec-test-scene-{}", std::process::id()));
        std::fs::create_dir_all(&directory).expect("创建临时目录失败");
        let path = directory.join("scene-input.png");
        let mut image = image::GrayImage::new(4, 4);
        for (x, y, pixel) in image.enumerate_pixels_mut() {
            *pixel = image::Luma([(x * 16 + y * 2) as u8]);
        }
        image
            .save_with_format(&path, image::ImageFormat::Png)
            .expect("保存测试图片失败");

        let chain = ImageChain {
            source: ImageSourceRef::File(path.to_string_lossy().into_owned()),
            operations: vec![ImagePreprocess::Resize {
                width: 2,
                height: 2,
            }],
        };
        let scene = resolve_scene_chain(&chain).expect("应能载入画面输入");
        assert_eq!(scene.origin, (0, 0));
        assert_eq!((scene.image.width(), scene.image.height()), (2, 2));

        // 空路径给出明确提示。
        let empty = ImageChain {
            source: ImageSourceRef::File("   ".to_owned()),
            operations: Vec::new(),
        };
        let error = resolve_scene_chain(&empty).unwrap_err();
        assert!(
            error.contains("画面输入的图像节点"),
            "unexpected error: {error}"
        );

        std::fs::remove_file(&path).ok();
        std::fs::remove_dir(&directory).ok();
    }
}
