use super::*;
use crate::kmauto::{
    model::{MatchMoveMode, MouseButton as KmButton, NodeKind as Kind, ScrollDirection},
    ui::Workspace,
};
use files::{FileAction, ImageTarget};

pub(super) mod choice;
mod files;
pub(super) mod preview;

pub(super) fn has_preview(kind: &Kind) -> bool {
    kind.output_ports().contains(&"image")
        || matches!(kind, Kind::FindImage { .. } | Kind::SaveImage { .. })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SliderField {
    WaitMilliseconds,
    RandomMinDelay,
    RandomMaxDelay,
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
    ResizeWidth,
    ResizeHeight,
    ImageFilterRadius,
    ImageSharpenAmount,
    ImageBrightness,
    AdaptiveBlock,
    AdaptiveC,
    MoveMatchMilliseconds,
    RepeatCount,
    DragMilliseconds,
    CompareLeft,
    CompareRight,
}

pub(super) struct SliderSpec {
    pub field: SliderField,
    pub label: &'static str,
    pub value: f32,
    pub minimum: f32,
    pub maximum: f32,
    pub value_text: String,
}

fn slider(
    field: SliderField,
    label: &'static str,
    value: f32,
    minimum: f32,
    maximum: f32,
    value_text: String,
) -> SliderSpec {
    SliderSpec {
        field,
        label,
        value,
        minimum,
        maximum,
        value_text,
    }
}

pub(super) fn slider_specs(kind: &Kind) -> Vec<SliderSpec> {
    use SliderField as Field;

    match kind {
        Kind::Wait { milliseconds } => vec![slider(
            Field::WaitMilliseconds,
            "等待 · 毫秒",
            *milliseconds as f32,
            0.0,
            30_000.0,
            milliseconds.to_string(),
        )],
        Kind::RandomWait { min_ms, max_ms } => vec![
            slider(
                Field::RandomMinDelay,
                "最小 · 毫秒",
                *min_ms as f32,
                0.0,
                30_000.0,
                min_ms.to_string(),
            ),
            slider(
                Field::RandomMaxDelay,
                "最大 · 毫秒",
                *max_ms as f32,
                0.0,
                30_000.0,
                max_ms.to_string(),
            ),
        ],
        Kind::MoveMouse { x, y } => mouse_position_sliders(*x, *y),
        Kind::MoveMouseRelative { delta_x, delta_y } => vec![
            slider(
                Field::MouseDeltaX,
                "水平偏移",
                *delta_x as f32,
                -5_000.0,
                5_000.0,
                delta_x.to_string(),
            ),
            slider(
                Field::MouseDeltaY,
                "垂直偏移",
                *delta_y as f32,
                -5_000.0,
                5_000.0,
                delta_y.to_string(),
            ),
        ],
        Kind::MoveMouseSmooth { x, y, milliseconds }
        | Kind::MoveMouseBezier { x, y, milliseconds } => {
            let mut sliders = mouse_position_sliders(*x, *y);
            sliders.push(slider(
                Field::MoveMilliseconds,
                "时长 · 毫秒",
                *milliseconds as f32,
                1.0,
                30_000.0,
                milliseconds.to_string(),
            ));
            sliders
        }
        Kind::Scroll { amount, .. } => vec![slider(
            Field::ScrollAmount,
            "滚动格数",
            *amount as f32,
            1.0,
            100.0,
            amount.to_string(),
        )],
        Kind::FindImage { threshold, .. } => vec![slider(
            Field::MatchThreshold,
            "相似度",
            *threshold,
            0.0,
            1.0,
            format!("{threshold:.2}"),
        )],
        Kind::ImageThreshold { level } => vec![slider(
            Field::ImageLevel,
            "二值阈值",
            f32::from(*level),
            0.0,
            255.0,
            level.to_string(),
        )],
        Kind::ImageEdges { threshold } => vec![slider(
            Field::ImageLevel,
            "边缘阈值",
            f32::from(*threshold),
            0.0,
            255.0,
            threshold.to_string(),
        )],
        Kind::ImageBlur { radius } => vec![slider(
            Field::ImageRadius,
            "模糊半径 · px",
            f32::from(*radius),
            1.0,
            8.0,
            radius.to_string(),
        )],
        Kind::ImageContrast { amount } => vec![slider(
            Field::ImageContrast,
            "对比度",
            f32::from(*amount),
            -100.0,
            100.0,
            amount.to_string(),
        )],
        Kind::ImageResize { width, height } => vec![
            slider(
                Field::ResizeWidth,
                "宽度 · px",
                *width as f32,
                1.0,
                4_096.0,
                width.to_string(),
            ),
            slider(
                Field::ResizeHeight,
                "高度 · px",
                *height as f32,
                1.0,
                4_096.0,
                height.to_string(),
            ),
        ],
        Kind::ImageMedianBlur { radius }
        | Kind::ImageDilate { radius }
        | Kind::ImageErode { radius } => vec![slider(
            Field::ImageFilterRadius,
            "滤波半径 · px",
            f32::from(*radius),
            1.0,
            7.0,
            radius.to_string(),
        )],
        Kind::ImageSharpen { amount } => vec![slider(
            Field::ImageSharpenAmount,
            "锐化强度",
            f32::from(*amount),
            1.0,
            100.0,
            amount.to_string(),
        )],
        Kind::ImageBrightness { delta } => vec![slider(
            Field::ImageBrightness,
            "亮度增量",
            f32::from(*delta),
            -100.0,
            100.0,
            format!("{delta:+}"),
        )],
        Kind::ImageAdaptiveThreshold { block_size, c } => vec![
            slider(
                Field::AdaptiveBlock,
                "块大小 · 奇数",
                f32::from(*block_size),
                3.0,
                51.0,
                block_size.to_string(),
            ),
            slider(
                Field::AdaptiveC,
                "偏移 C",
                f32::from(*c),
                -50.0,
                50.0,
                format!("{c:+}"),
            ),
        ],
        Kind::ImageMorphology { radius, .. } => vec![slider(
            Field::ImageFilterRadius,
            "半径 · px",
            f32::from(*radius),
            1.0,
            7.0,
            radius.to_string(),
        )],
        Kind::MatchMoveSettings { milliseconds, .. } => vec![slider(
            Field::MoveMatchMilliseconds,
            "移动时长 · 毫秒",
            *milliseconds as f32,
            1.0,
            30_000.0,
            milliseconds.to_string(),
        )],
        Kind::Repeat { count } => vec![repeat_slider(*count, "重复次数")],
        Kind::RepeatWhile { max_iterations } => {
            vec![repeat_slider(*max_iterations, "最大循环次数")]
        }
        Kind::DragMouse {
            x, y, milliseconds, ..
        } => {
            let mut sliders = mouse_position_sliders(*x, *y);
            sliders.push(slider(
                Field::DragMilliseconds,
                "拖拽时长 · 毫秒",
                *milliseconds as f32,
                1.0,
                30_000.0,
                milliseconds.to_string(),
            ));
            sliders
        }
        Kind::CompareValues { left, right, .. } => vec![
            slider(
                Field::CompareLeft,
                "左值",
                *left as f32,
                -1_000.0,
                1_000.0,
                left.to_string(),
            ),
            slider(
                Field::CompareRight,
                "右值",
                *right as f32,
                -1_000.0,
                1_000.0,
                right.to_string(),
            ),
        ],
        _ => Vec::new(),
    }
}

fn mouse_position_sliders(x: i32, y: i32) -> Vec<SliderSpec> {
    use SliderField as Field;

    vec![
        slider(
            Field::MouseX,
            "X 坐标",
            x as f32,
            0.0,
            7_680.0,
            x.to_string(),
        ),
        slider(
            Field::MouseY,
            "Y 坐标",
            y as f32,
            0.0,
            4_320.0,
            y.to_string(),
        ),
    ]
}

fn repeat_slider(value: u32, label: &'static str) -> SliderSpec {
    slider(
        SliderField::RepeatCount,
        label,
        value as f32,
        1.0,
        1_000.0,
        value.to_string(),
    )
}

pub(super) fn slider_value_text(kind: &Kind, field: SliderField) -> Option<String> {
    slider_specs(kind)
        .into_iter()
        .find(|spec| spec.field == field)
        .map(|spec| spec.value_text)
}

pub(super) fn set_slider_value(kind: &mut Kind, field: SliderField, value: f32) -> bool {
    use SliderField as Field;

    if !value.is_finite() {
        return false;
    }
    let value = if field == Field::MatchThreshold {
        value
    } else {
        value.round()
    };
    match (kind, field) {
        (Kind::Wait { milliseconds }, Field::WaitMilliseconds) => {
            *milliseconds = value.clamp(0.0, 30_000.0) as u64;
        }
        (Kind::MoveMouse { x, .. }, Field::MouseX)
        | (Kind::MoveMouseSmooth { x, .. }, Field::MouseX)
        | (Kind::MoveMouseBezier { x, .. }, Field::MouseX)
        | (Kind::DragMouse { x, .. }, Field::MouseX) => {
            *x = value.clamp(0.0, 7_680.0) as i32;
        }
        (Kind::MoveMouse { y, .. }, Field::MouseY)
        | (Kind::MoveMouseSmooth { y, .. }, Field::MouseY)
        | (Kind::MoveMouseBezier { y, .. }, Field::MouseY)
        | (Kind::DragMouse { y, .. }, Field::MouseY) => {
            *y = value.clamp(0.0, 4_320.0) as i32;
        }
        (Kind::MoveMouseRelative { delta_x, .. }, Field::MouseDeltaX) => {
            *delta_x = value.clamp(-5_000.0, 5_000.0) as i32;
        }
        (Kind::MoveMouseRelative { delta_y, .. }, Field::MouseDeltaY) => {
            *delta_y = value.clamp(-5_000.0, 5_000.0) as i32;
        }
        (
            Kind::MoveMouseSmooth { milliseconds, .. } | Kind::MoveMouseBezier { milliseconds, .. },
            Field::MoveMilliseconds,
        ) => *milliseconds = value.clamp(1.0, 30_000.0) as u64,
        (Kind::Scroll { amount, .. }, Field::ScrollAmount) => {
            *amount = value.clamp(1.0, 100.0) as u32;
        }
        (Kind::FindImage { threshold, .. }, Field::MatchThreshold) => {
            *threshold = value.clamp(0.0, 1.0);
        }
        (Kind::ImageThreshold { level }, Field::ImageLevel)
        | (Kind::ImageEdges { threshold: level }, Field::ImageLevel) => {
            *level = value.clamp(0.0, 255.0) as u8;
        }
        (Kind::ImageBlur { radius }, Field::ImageRadius) => {
            *radius = value.clamp(1.0, 8.0) as u8;
        }
        (Kind::ImageContrast { amount }, Field::ImageContrast) => {
            *amount = value.clamp(-100.0, 100.0) as i16;
        }
        (Kind::ImageResize { width, .. }, Field::ResizeWidth) => {
            *width = value.clamp(1.0, 4_096.0) as u32;
        }
        (Kind::ImageResize { height, .. }, Field::ResizeHeight) => {
            *height = value.clamp(1.0, 4_096.0) as u32;
        }
        (
            Kind::ImageMedianBlur { radius }
            | Kind::ImageDilate { radius }
            | Kind::ImageErode { radius }
            | Kind::ImageMorphology { radius, .. },
            Field::ImageFilterRadius,
        ) => *radius = value.clamp(1.0, 7.0) as u8,
        (Kind::ImageSharpen { amount }, Field::ImageSharpenAmount) => {
            *amount = value.clamp(1.0, 100.0) as u8;
        }
        (Kind::ImageBrightness { delta }, Field::ImageBrightness) => {
            *delta = value.clamp(-100.0, 100.0) as i16;
        }
        (Kind::ImageAdaptiveThreshold { block_size, .. }, Field::AdaptiveBlock) => {
            *block_size = (value.clamp(3.0, 51.0) as u8) | 1;
        }
        (Kind::ImageAdaptiveThreshold { c, .. }, Field::AdaptiveC) => {
            *c = value.clamp(-50.0, 50.0) as i16;
        }
        (Kind::MatchMoveSettings { milliseconds, .. }, Field::MoveMatchMilliseconds) => {
            *milliseconds = value.clamp(1.0, 30_000.0) as u64;
        }
        (Kind::Repeat { count }, Field::RepeatCount)
        | (
            Kind::RepeatWhile {
                max_iterations: count,
            },
            Field::RepeatCount,
        ) => {
            *count = value.clamp(1.0, 1_000.0) as u32;
        }
        (Kind::RandomWait { min_ms, max_ms }, Field::RandomMinDelay) => {
            *min_ms = (value as u64).min(*max_ms).min(30_000);
        }
        (Kind::RandomWait { min_ms, max_ms }, Field::RandomMaxDelay) => {
            *max_ms = (value as u64).clamp(*min_ms, 30_000);
        }
        (Kind::DragMouse { milliseconds, .. }, Field::DragMilliseconds) => {
            *milliseconds = value.clamp(1.0, 30_000.0) as u64;
        }
        (Kind::CompareValues { left, .. }, Field::CompareLeft) => {
            *left = value.clamp(-1_000.0, 1_000.0) as i32;
        }
        (Kind::CompareValues { right, .. }, Field::CompareRight) => {
            *right = value.clamp(-1_000.0, 1_000.0) as i32;
        }
        _ => return false,
    }
    true
}

pub(super) fn edit_slider_value(kind: &mut Kind, field: SliderField, text: &str) -> bool {
    use SliderField as Field;

    if matches!(field, Field::MouseX | Field::MouseY) {
        if let Kind::MoveMouse { x, y }
        | Kind::MoveMouseSmooth { x, y, .. }
        | Kind::MoveMouseBezier { x, y, .. }
        | Kind::DragMouse { x, y, .. } = &mut *kind
        {
            let Ok(value) = text.trim().parse::<i32>() else {
                return false;
            };
            if field == Field::MouseX {
                *x = value;
            } else {
                *y = value;
            }
            return true;
        }
    }

    let Ok(value) = text.trim().parse::<f32>() else {
        return false;
    };
    set_slider_value(kind, field, value)
}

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

pub(super) fn option_label(kind: &Kind) -> Option<String> {
    Some(match kind {
        Kind::BooleanValue { value } => format!("值 · {}", if *value { "真" } else { "假" }),
        Kind::MatchMoveSettings { mode, .. } => format!(
            "轨迹 · {}",
            match mode {
                MatchMoveMode::Straight => "直线",
                MatchMoveMode::Curve => "曲线",
            }
        ),
        Kind::Scroll { direction, .. } => format!("方向 · {}", scroll_direction_label(*direction)),
        Kind::CompareValues { operator, .. } => {
            format!("运算符 · {} {}", operator.symbol(), operator.label())
        }
        Kind::ImageFlip { mode } => format!("翻转 · {}", mode.label()),
        Kind::ImageRotate { degrees } => format!("旋转 · {degrees}°"),
        Kind::ImageMorphology { mode, .. } => format!("形态 · {}", mode.label()),
        _ => return None,
    })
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
        Kind::Scroll { direction, .. } => {
            *direction = match direction {
                ScrollDirection::Up => ScrollDirection::Down,
                ScrollDirection::Down => ScrollDirection::Left,
                ScrollDirection::Left => ScrollDirection::Right,
                ScrollDirection::Right => ScrollDirection::Up,
            }
        }
        Kind::CompareValues { operator, .. } => *operator = operator.next(),
        Kind::ImageFlip { mode } => *mode = mode.next(),
        Kind::ImageRotate { degrees } => {
            *degrees = match *degrees {
                90 => 180,
                180 => 270,
                _ => 90,
            }
        }
        Kind::ImageMorphology { mode, .. } => *mode = mode.next(),
        _ => {}
    }
}

fn scroll_direction_label(direction: ScrollDirection) -> &'static str {
    match direction {
        ScrollDirection::Up => "上",
        ScrollDirection::Down => "下",
        ScrollDirection::Left => "左",
        ScrollDirection::Right => "右",
    }
}

impl Editor {
    fn start_automation_position_capture(&mut self, id: u64, cx: &mut Context<Self>) {
        if self.automation_mouse_capture_node.is_some()
            || !self.graph.node(id).is_some_and(|node| {
                matches!(
                    &node.kind,
                    NodeKind::KMAuto(kind)
                        if matches!(kind.as_ref(), Kind::MoveMouseSmooth { .. } | Kind::MoveMouseBezier { .. })
                )
            })
        {
            return;
        }
        self.automation_mouse_capture_node = Some(id);
        self.status = "请移动鼠标并在目标位置按下任意鼠标键（30 秒内）".to_owned();
        cx.notify();

        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            let result = executor
                .spawn(async {
                    crate::kmauto::execution::wait_for_next_mouse_press(
                        std::time::Duration::from_secs(30),
                    )
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.automation_mouse_capture_node != Some(id) {
                    return;
                }
                this.automation_mouse_capture_node = None;
                let target_exists = this.graph.node(id).is_some_and(|node| {
                    matches!(
                        &node.kind,
                        NodeKind::KMAuto(kind)
                            if matches!(kind.as_ref(), Kind::MoveMouseSmooth { .. } | Kind::MoveMouseBezier { .. })
                    )
                });
                if !target_exists {
                    cx.notify();
                    return;
                }
                match result {
                    Ok((x, y)) => {
                        if let Some(Node {
                            kind: NodeKind::KMAuto(kind),
                            ..
                        }) = this.graph.node_mut(id)
                        {
                            match kind.as_mut() {
                                Kind::MoveMouseSmooth {
                                    x: target_x,
                                    y: target_y,
                                    ..
                                }
                                | Kind::MoveMouseBezier {
                                    x: target_x,
                                    y: target_y,
                                    ..
                                } => {
                                    *target_x = x;
                                    *target_y = y;
                                }
                                _ => {}
                            }
                        }
                        this.overlay.update_graph(&this.graph);
                        this.sync_runtime_graph();
                        this.status = format!("已记录鼠标位置：{x}, {y}");
                    }
                    Err(error) => this.status = error,
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn open_automation_image(
        &mut self,
        id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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

    pub(super) fn compact_automation(&self, node: &Node, kind: &Kind, inset: f32) -> AnyElement {
        let zoom = self.zoom;
        let id = node.id;
        let (label, color) = if let Some(error) = self.node_errors.get(&id) {
            (error.clone(), COLOR_ERROR)
        } else if let Kind::FindImage { threshold, .. } = kind {
            let (result, color) = match self.cv_results.get(&id) {
                Some(result) if result.matched => ("找到", COLOR_RUNNING),
                Some(_) => ("未找到", COLOR_ERROR),
                None => ("待识别", COLOR_MUTED),
            };
            (format!("{result} {threshold:.2}"), color)
        } else {
            (kind.summary(), COLOR_MUTED)
        };
        let line = (13. * zoom).max(9.);
        let mut content = div()
            .absolute()
            .left(px(inset))
            .right(px(inset))
            .top(px((16. * zoom).max(6.) + line + 1.))
            .overflow_hidden()
            .flex()
            .flex_col()
            .gap(px(2.))
            .text_size(px((11. * zoom).max(7.)))
            .line_height(px(line))
            .text_color(rgb(color))
            .child(
                div()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .overflow_hidden()
                    .child(label),
            );
        if has_preview(kind) {
            let height = (node.height() * zoom - 2. * line - (16. * zoom).max(6.) - 8.).max(1.);
            content = content.child(self.automation_previews.view(
                id,
                "image",
                "无图像",
                height / zoom,
                zoom,
            ));
        }
        content.into_any_element()
    }

    pub(super) fn automation_detail(
        &self,
        node: &Node,
        kind: &Kind,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = node.id;
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(6.0 * self.zoom))
            .min_w(px(0.0));

        let zoom = self.zoom;
        let preview = &self.automation_previews;
        let extra = node.height() - node_height(&node.kind);
        if let Kind::FindImage { .. } = kind {
            let (text, color) = match self.cv_results.get(&id) {
                Some(result)
                    if let (Some(score), Some((x, y))) = (result.score, result.position) =>
                {
                    let (label, color) = if result.matched {
                        ("找到", COLOR_RUNNING)
                    } else {
                        ("低于阈值", 0xE4AA58)
                    };
                    (
                        format!("上次{label} · {:.1}% · ({x}, {y})", score * 100.),
                        color,
                    )
                }
                Some(_) => ("上次未找到".to_owned(), COLOR_ERROR),
                None => ("尚无结果".to_owned(), COLOR_MUTED),
            };
            let scene_connected = self.input_node(id, "scene").is_some();
            let template = preview.source_label(id, "image").unwrap_or_default();
            body = body
                .child(
                    div()
                        .text_size(px(11. * zoom))
                        .text_color(rgb(color))
                        .child(text),
                )
                .child(
                    div()
                        .text_size(px(10. * zoom))
                        .text_color(rgb(COLOR_MUTED))
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(format!("模板  {template}")),
                )
                .child(preview.view(
                    id,
                    "image",
                    "未选择模板",
                    if scene_connected {
                        86. + extra / 2.
                    } else {
                        172. + extra
                    },
                    zoom,
                ))
                .child(
                    div()
                        .text_size(px(10. * zoom))
                        .text_color(rgb(COLOR_MUTED))
                        .child(if scene_connected {
                            "画面"
                        } else {
                            "画面 · 运行时截屏"
                        }),
                );
            if scene_connected {
                body =
                    body.child(preview.view(id, "scene", "画面输入未就绪", 86. + extra / 2., zoom));
            }
        } else if has_preview(kind) {
            let (empty, height) = match kind {
                Kind::ImageInput { .. } => ("未选择图片", 100.),
                Kind::ScreenView => ("等待截图", 200.),
                Kind::ImageEdit { .. } => ("未接入图像", 160.),
                _ => ("未接入图像", 100.),
            };
            body = body.child(preview.view(id, "image", empty, height + extra, zoom));
        }
        if let Kind::CheckPixelColor {
            color, tolerance, ..
        } = kind
        {
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6. * zoom))
                    .child(
                        div()
                            .size(px(16. * zoom))
                            .rounded(px(3.))
                            .bg(rgb(*color & 0xFFFFFF)),
                    )
                    .child(format!("#{:06X} · 容差 {tolerance}", color & 0xFFFFFF))
                    .text_size(px(11. * zoom))
                    .text_color(rgb(COLOR_TEXT)),
            );
        }
        let sliders = slider_specs(kind);
        for spec in sliders.iter() {
            body = body.child(self.slider_field_row(
                node,
                NodeField::AutomationSlider(spec.field),
                spec.label,
                spec.value,
                spec.minimum,
                spec.maximum,
                &spec.value_text,
                cx,
            ));
        }

        if matches!(
            kind,
            Kind::MoveMouseSmooth { .. } | Kind::MoveMouseBezier { .. }
        ) {
            let capturing = self.automation_mouse_capture_node == Some(id);
            body = body.child(
                div().px(px(12.0 * self.zoom)).child(
                    button(
                        format!("capture-move-position-{id}"),
                        if capturing {
                            "等待下一次鼠标按下…"
                        } else {
                            "拾取坐标"
                        },
                    )
                    .disabled(self.automation_mouse_capture_node.is_some())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.start_automation_position_capture(id, cx);
                    })),
                ),
            );
        }

        if let Some(control) = self.automation_choice_control(id, kind, cx) {
            return body.child(control).into_any_element();
        }
        let option = option_label(kind);
        if sliders.is_empty() && option.is_none() {
            if let Some(value) = kind.property_text() {
                body = body
                    .child(
                        div()
                            .text_size(px(10.0))
                            .text_color(rgb(COLOR_MUTED))
                            .child(kind.property_hint()),
                    )
                    .child(self.text_field_row(
                        id,
                        NodeField::AutomationProperty,
                        "参数",
                        &value,
                        cx,
                    ));
            } else if !has_preview(kind)
                || matches!(
                    kind,
                    Kind::ImageInvert | Kind::ImageEqualize | Kind::ImageGrayscale
                )
            {
                body = body.child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(COLOR_MUTED))
                        .child(kind.summary()),
                );
            }
        }
        if let Some(action) = FileAction::for_kind(kind) {
            let mut actions = div().flex().gap(px(6. * zoom));
            if matches!(kind, Kind::ImageEdit { .. }) {
                actions = actions.child(button(format!("km-edit-{id}"), "编辑图像").on_click(
                    cx.listener(move |this, _, window, cx| {
                        this.open_automation_image(id, window, cx);
                        cx.stop_propagation();
                    }),
                ));
            }
            let target = matches!(action, FileAction::Image)
                .then(|| ImageTarget::resolve(&self.graph, id))
                .flatten();
            if let Some(path) = path(kind)
                && target == Some(ImageTarget::Existing(id))
            {
                let label = "路径";
                body =
                    body.child(self.text_field_row(id, NodeField::AutomationPath, label, path, cx));
            }
            if !matches!(action, FileAction::Image) || target.is_some() {
                let label = match action {
                    FileAction::Save => "选择保存位置",
                    FileAction::App => "选择程序",
                    FileAction::Image if matches!(target, Some(ImageTarget::Insert(_))) => {
                        "打开图片"
                    }
                    FileAction::Image if matches!(target, Some(ImageTarget::Existing(source)) if source != id) => {
                        "更换上游图片"
                    }
                    FileAction::Image if matches!(kind, Kind::FindImage { .. }) => "选择模板",
                    FileAction::Image => "选择图片",
                };
                actions = actions.child(button(format!("km-file-{id}"), label).on_click(
                    cx.listener(move |this, _, window, cx| {
                        this.choose_automation_file(id, action, window, cx)
                    }),
                ));
            }
            body = body.child(actions);
        }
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
    fn preview_and_replacement_follow_the_same_filter_chain() {
        use crate::kmauto::{
            execution::{ImageSourceRef, RunIndex},
            vision::ImagePreprocess,
        };
        let mut graph = Graph::new();
        let mut add = |kind| graph.add_node(NodeKind::KMAuto(Box::new(kind)), 0., 0.);
        let cv = add(Kind::FindImage {
            template_path: "fallback.png".into(),
            threshold: 0.9,
        });
        let invert = add(Kind::ImageInvert);
        let threshold = add(Kind::ImageThreshold { level: 91 });
        let screen = add(Kind::ScreenView);
        let image = crate::model::PortKind::KMAuto("image");
        assert_eq!(graph.compatible_input(image, cv).as_deref(), Some("image"));
        for (from, to, input) in [(invert, threshold, "image"), (threshold, cv, "image")] {
            graph.edges.push(Edge {
                from,
                to,
                input: input.into(),
                output: "image".into(),
            });
        }
        assert!(graph.automation_cycle(threshold, invert));
        assert!(!graph.automation_cycle(screen, cv));
        assert_eq!(graph.compatible_input(image, cv).as_deref(), Some("scene"));
        graph.edges.push(Edge {
            from: screen,
            to: cv,
            input: "scene".into(),
            output: "image".into(),
        });
        assert_eq!(graph.compatible_input(image, cv), None);
        let target = ImageTarget::resolve(&graph, cv).unwrap();
        assert_eq!(target, ImageTarget::Insert(invert));
        target.apply(&mut graph, "old.png".into());
        let target = ImageTarget::resolve(&graph, cv).unwrap();
        assert!(matches!(target, ImageTarget::Existing(_)));
        target.apply(&mut graph, "actual.png".into());
        let projected = graph.kmauto_graph().unwrap();
        projected.validate_embedded().unwrap();
        let index = RunIndex::build(&projected);
        let template = index.preview_chain(cv, "image").unwrap().unwrap();
        assert_eq!(template.source, ImageSourceRef::File("actual.png".into()));
        assert_eq!(
            template.operations,
            vec![ImagePreprocess::Invert, ImagePreprocess::Threshold(91)]
        );
        assert_eq!(
            index.preview_chain(threshold, "image").unwrap().unwrap(),
            template
        );
        assert_eq!(
            index.preview_chain(cv, "scene").unwrap().unwrap().source,
            ImageSourceRef::Screen
        );
        assert_eq!(ImageTarget::resolve(&graph, screen), None);
    }

    #[test]
    fn automation_validation_allows_native_entry_but_rejects_invalid_filters() {
        let mut graph = Graph::new();
        graph.add_node(NodeKind::KMAuto(Box::new(Kind::ImageGrayscale)), 0., 0.);
        let projection = graph.kmauto_graph().unwrap();
        assert!(projection.validate().is_err());
        projection.validate_embedded().unwrap();
        graph.add_node(
            NodeKind::KMAuto(Box::new(Kind::ImageConvolve {
                kernel: "1,2".into(),
            })),
            0.,
            0.,
        );
        assert!(graph.kmauto_graph().unwrap().validate_embedded().is_err());
    }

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
