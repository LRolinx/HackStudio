use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

pub const FLOW_FORMAT_VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Graph {
    pub format_version: u32,
    pub name: String,
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    pub next_id: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Node {
    pub id: u64,
    pub kind: NodeKind,
    pub x: f32,
    pub y: f32,
    /// 0 表示使用节点类型的默认宽度。
    #[serde(default)]
    pub width: f32,
    /// 0 表示使用节点类型的默认高度。
    #[serde(default)]
    pub height: f32,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ImageStroke {
    pub points: Vec<(u16, u16)>,
    /// 橡皮擦笔画：恢复该区域在手工编辑前的原始像素。
    #[serde(default)]
    pub erase: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImageShapeKind {
    Rectangle,
    Ellipse,
    Line,
    Arrow,
}

#[allow(dead_code)]
impl ImageShapeKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Rectangle => "矩形",
            Self::Ellipse => "椭圆",
            Self::Line => "直线",
            Self::Arrow => "箭头",
        }
    }
}

/// 图像编辑节点中的矢量图形，坐标使用 0–1000 的千分比，与笔画保持一致。
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ImageShape {
    pub kind: ImageShapeKind,
    pub left: u16,
    pub top: u16,
    pub right: u16,
    pub bottom: u16,
    pub color: u32,
    pub thickness: u8,
    #[serde(default)]
    pub filled: bool,
    #[serde(default)]
    pub erase: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum NodeKind {
    Start,
    Wait {
        milliseconds: u64,
    },
    MoveMouse {
        x: i32,
        y: i32,
    },
    MoveMouseRelative {
        delta_x: i32,
        delta_y: i32,
    },
    MoveMouseSmooth {
        x: i32,
        y: i32,
        milliseconds: u64,
    },
    MoveMouseBezier {
        x: i32,
        y: i32,
        milliseconds: u64,
    },
    Click {
        button: MouseButton,
    },
    ClickMatch {
        button: MouseButton,
    },
    MouseDown {
        button: MouseButton,
    },
    MouseUp {
        button: MouseButton,
    },
    PressKey {
        key: String,
    },
    KeyDown {
        key: String,
    },
    KeyUp {
        key: String,
    },
    Hotkey {
        keys: String,
    },
    TypeText {
        text: String,
    },
    Scroll {
        direction: ScrollDirection,
        amount: u32,
    },
    RandomWait {
        min_ms: u64,
        max_ms: u64,
    },
    DragMouse {
        x: i32,
        y: i32,
        button: MouseButton,
        milliseconds: u64,
    },
    IfKeyDown {
        key: String,
    },
    IfMouseButtonDown {
        button: MouseButton,
    },
    CheckPixelColor {
        x: i32,
        y: i32,
        color: u32,
        tolerance: u8,
    },
    IfBoolean,
    BooleanValue {
        value: bool,
    },
    LogicNot,
    LogicAnd,
    LogicOr,
    CompareValues {
        left: i32,
        right: i32,
        operator: CompareOperator,
    },
    FindImage {
        template_path: String,
        threshold: f32,
    },
    ImageInput {
        path: String,
    },
    ScreenView,
    ImageEdit {
        crop_left: u16,
        crop_top: u16,
        crop_right: u16,
        crop_bottom: u16,
        brush_size: u8,
        paint_color: u32,
        strokes: Vec<ImageStroke>,
        #[serde(default)]
        shapes: Vec<ImageShape>,
    },
    SaveImage {
        path: String,
    },
    ImageGrayscale,
    ImageThreshold {
        level: u8,
    },
    ImageBlur {
        radius: u8,
    },
    ImageEdges {
        threshold: u8,
    },
    ImageContrast {
        amount: i16,
    },
    ImageResize {
        width: u32,
        height: u32,
    },
    ImageFlip {
        mode: FlipMode,
    },
    ImageRotate {
        degrees: u16,
    },
    ImageInvert,
    ImageMedianBlur {
        radius: u8,
    },
    ImageDilate {
        radius: u8,
    },
    ImageErode {
        radius: u8,
    },
    ImageSharpen {
        amount: u8,
    },
    ImageEqualize,
    ImageBrightness {
        delta: i16,
    },
    ImageConvolve {
        kernel: String,
    },
    ImageAdaptiveThreshold {
        block_size: u8,
        c: i16,
    },
    ImageMorphology {
        mode: MorphMode,
        radius: u8,
    },
    MoveToMatch,
    MatchMoveSettings {
        mode: MatchMoveMode,
        milliseconds: u64,
    },
    Repeat {
        count: u32,
    },
    RepeatWhile {
        max_iterations: u32,
    },
    LaunchApp {
        path: String,
        args: String,
    },
    Comment {
        text: String,
    },
    Stop,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScrollDirection {
    Up,
    Down,
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MatchMoveMode {
    Straight,
    Curve,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FlipMode {
    Horizontal,
    Vertical,
    Both,
}

impl FlipMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Horizontal => "水平翻转",
            Self::Vertical => "垂直翻转",
            Self::Both => "双向翻转",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Horizontal => Self::Vertical,
            Self::Vertical => Self::Both,
            Self::Both => Self::Horizontal,
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_lowercase().as_str() {
            "horizontal" | "h" | "水平" | "左右" => Some(Self::Horizontal),
            "vertical" | "v" | "垂直" | "上下" => Some(Self::Vertical),
            "both" | "hv" | "双向" | "水平垂直" => Some(Self::Both),
            _ => None,
        }
    }
}

/// 形态学开/闭运算模式。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MorphMode {
    Open,
    Close,
}

impl MorphMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Open => "开运算",
            Self::Close => "闭运算",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Open => Self::Close,
            Self::Close => Self::Open,
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_lowercase().as_str() {
            "open" | "开运算" | "开" => Some(Self::Open),
            "close" | "闭运算" | "闭" => Some(Self::Close),
            _ => None,
        }
    }
}

/// 3×3 自定义卷积核文本（9 个逗号分隔的数值）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageConvolveKernel {
    pub kernel: String,
}

impl ImageConvolveKernel {
    pub fn parse(&self) -> Option<[f32; 9]> {
        Self::parse_text(&self.kernel)
    }

    pub fn parse_text(text: &str) -> Option<[f32; 9]> {
        let mut values = [0.0f32; 9];
        let mut count = 0;
        for part in text.split(',') {
            let trimmed = part.trim();
            if trimmed.is_empty() {
                continue;
            }
            let value = trimmed.parse::<f32>().ok()?;
            if !value.is_finite() || count >= 9 {
                return None;
            }
            values[count] = value;
            count += 1;
        }
        (count == 9).then_some(values)
    }

    pub fn default_kernel() -> String {
        "0, -1, 0, -1, 5, -1, 0, -1, 0".to_owned()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompareOperator {
    Equal,
    NotEqual,
    Less,
    LessOrEqual,
    Greater,
    GreaterOrEqual,
}

impl CompareOperator {
    pub fn label(self) -> &'static str {
        match self {
            Self::Equal => "等于",
            Self::NotEqual => "不等于",
            Self::Less => "小于",
            Self::LessOrEqual => "小于等于",
            Self::Greater => "大于",
            Self::GreaterOrEqual => "大于等于",
        }
    }

    pub fn symbol(self) -> &'static str {
        match self {
            Self::Equal => "=",
            Self::NotEqual => "≠",
            Self::Less => "<",
            Self::LessOrEqual => "≤",
            Self::Greater => ">",
            Self::GreaterOrEqual => "≥",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        let normalized = value.trim().to_lowercase();
        Some(match normalized.as_str() {
            "=" | "==" | "eq" | "equal" | "等于" => Self::Equal,
            "!=" | "≠" | "ne" | "notequal" | "不等于" => Self::NotEqual,
            "<" | "lt" | "less" | "小于" => Self::Less,
            "<=" | "≤" | "le" | "lessorequal" | "小于等于" => Self::LessOrEqual,
            ">" | "gt" | "greater" | "大于" => Self::Greater,
            ">=" | "≥" | "ge" | "greaterorequal" | "大于等于" => Self::GreaterOrEqual,
            _ => return None,
        })
    }

    pub fn next(self) -> Self {
        match self {
            Self::Equal => Self::NotEqual,
            Self::NotEqual => Self::Less,
            Self::Less => Self::LessOrEqual,
            Self::LessOrEqual => Self::Greater,
            Self::Greater => Self::GreaterOrEqual,
            Self::GreaterOrEqual => Self::Equal,
        }
    }

    pub fn matches(self, left: i32, right: i32) -> bool {
        match self {
            Self::Equal => left == right,
            Self::NotEqual => left != right,
            Self::Less => left < right,
            Self::LessOrEqual => left <= right,
            Self::Greater => left > right,
            Self::GreaterOrEqual => left >= right,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Edge {
    pub from: u64,
    pub output: String,
    pub to: u64,
    #[serde(default = "flow_input")]
    pub input: String,
}

fn flow_input() -> String {
    "flow".to_owned()
}

impl Graph {
    pub fn new() -> Self {
        Self {
            format_version: FLOW_FORMAT_VERSION,
            name: "新工作流".to_owned(),
            nodes: vec![Node {
                id: 1,
                kind: NodeKind::Start,
                x: 70.0,
                y: 180.0,
                width: 0.0,
                height: 0.0,
            }],
            edges: Vec::new(),
            next_id: 2,
        }
    }

    pub fn example() -> Self {
        if std::env::var_os("KM_SHOWCASE").is_some() {
            return Self::showcase();
        }
        if let Some(count) = std::env::var("KM_STRESS")
            .ok()
            .and_then(|value| value.parse::<usize>().ok())
        {
            return Self::stress(count.max(1));
        }
        Self {
            format_version: FLOW_FORMAT_VERSION,
            name: "新工作流".to_owned(),
            nodes: vec![
                Node {
                    id: 1,
                    kind: NodeKind::Start,
                    x: 70.0,
                    y: 180.0,
                    width: 0.0,
                    height: 0.0,
                },
                Node {
                    id: 2,
                    kind: NodeKind::Wait { milliseconds: 300 },
                    x: 345.0,
                    y: 180.0,
                    width: 0.0,
                    height: 0.0,
                },
                Node {
                    id: 3,
                    kind: NodeKind::MoveMouse { x: 500, y: 300 },
                    x: 620.0,
                    y: 180.0,
                    width: 0.0,
                    height: 0.0,
                },
                Node {
                    id: 4,
                    kind: NodeKind::Click {
                        button: MouseButton::Left,
                    },
                    x: 895.0,
                    y: 180.0,
                    width: 0.0,
                    height: 0.0,
                },
            ],
            edges: vec![
                Edge {
                    from: 1,
                    output: "next".to_owned(),
                    to: 2,
                    input: flow_input(),
                },
                Edge {
                    from: 2,
                    output: "next".to_owned(),
                    to: 3,
                    input: flow_input(),
                },
                Edge {
                    from: 3,
                    output: "next".to_owned(),
                    to: 4,
                    input: flow_input(),
                },
            ],
            next_id: 5,
        }
    }

    /// 性能压测工作流：`KM_STRESS=2000` 启动后生成 N 个等待节点（用于验证视口裁剪、LOD 与内存）。
    pub fn stress(count: usize) -> Self {
        let mut graph = Self {
            format_version: FLOW_FORMAT_VERSION,
            name: format!("压测 {count} 节点"),
            nodes: Vec::with_capacity(count + 1),
            edges: Vec::with_capacity(count),
            next_id: 1,
        };
        let columns = (count as f64).sqrt().ceil() as usize * 4;
        let columns = columns.max(8);
        let mut previous: Option<u64> = None;
        for index in 0..count {
            let id = graph.next_id;
            graph.next_id += 1;
            let column = index % columns;
            let row = index / columns;
            graph.nodes.push(Node {
                id,
                kind: NodeKind::Wait { milliseconds: 100 },
                x: 60.0 + column as f32 * 320.0,
                y: 60.0 + row as f32 * 220.0,
                width: 0.0,
                height: 0.0,
            });
            if let Some(previous) = previous {
                graph.edges.push(Edge {
                    from: previous,
                    output: "next".to_owned(),
                    to: id,
                    input: flow_input(),
                });
            }
            previous = Some(id);
        }
        graph
    }

    /// 开发者演示画布：设置 `KM_SHOWCASE=1` 启动后展示所有新增节点。
    pub fn showcase() -> Self {
        let mut graph = Self {
            format_version: FLOW_FORMAT_VERSION,
            name: "功能演示".to_owned(),
            nodes: Vec::new(),
            edges: Vec::new(),
            next_id: 1,
        };
        let mut add = |kind: NodeKind, x: f32, y: f32| {
            let id = graph.next_id;
            graph.next_id += 1;
            graph.nodes.push(Node {
                id,
                kind,
                x,
                y,
                width: 0.0,
                height: 0.0,
            });
            id
        };
        let start = add(NodeKind::Start, 60.0, 60.0);
        let random_wait = add(
            NodeKind::RandomWait {
                min_ms: 120,
                max_ms: 480,
            },
            390.0,
            60.0,
        );
        let drag = add(
            NodeKind::DragMouse {
                x: 900,
                y: 420,
                button: MouseButton::Left,
                milliseconds: 450,
            },
            720.0,
            60.0,
        );
        let launch = add(
            NodeKind::LaunchApp {
                path: String::new(),
                args: String::new(),
            },
            1050.0,
            60.0,
        );
        let check_pixel = add(
            NodeKind::CheckPixelColor {
                x: 640,
                y: 360,
                color: 0xE37676,
                tolerance: 24,
            },
            60.0,
            340.0,
        );
        let logic_not = add(NodeKind::LogicNot, 390.0, 340.0);
        let boolean_true = add(NodeKind::BooleanValue { value: true }, 720.0, 340.0);
        let logic_and = add(NodeKind::LogicAnd, 1050.0, 340.0);
        let compare = add(
            NodeKind::CompareValues {
                left: 100,
                right: 50,
                operator: CompareOperator::Greater,
            },
            1380.0,
            340.0,
        );
        let if_boolean = add(NodeKind::IfBoolean, 1710.0, 340.0);
        let repeat_while = add(NodeKind::RepeatWhile { max_iterations: 20 }, 60.0, 620.0);
        let if_mouse = add(
            NodeKind::IfMouseButtonDown {
                button: MouseButton::Right,
            },
            390.0,
            620.0,
        );
        let boolean_false = add(NodeKind::BooleanValue { value: false }, 720.0, 620.0);
        let logic_or = add(NodeKind::LogicOr, 1050.0, 620.0);
        let comment = add(
            NodeKind::Comment {
                text: "提示：右键或双击空白处可以添加节点；拖动输出端口到输入端口即可连线。"
                    .to_owned(),
            },
            1380.0,
            620.0,
        );
        let check_pixel_2 = add(
            NodeKind::CheckPixelColor {
                x: 1280,
                y: 720,
                color: 0x59C98E,
                tolerance: 16,
            },
            1710.0,
            620.0,
        );
        let image_input = add(
            NodeKind::ImageInput {
                path: "ok.png".to_owned(),
            },
            60.0,
            900.0,
        );
        let screen_view = add(NodeKind::ScreenView, 390.0, 900.0);
        let image_edit = add(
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
            720.0,
            900.0,
        );
        let find_image = add(
            NodeKind::FindImage {
                template_path: String::new(),
                threshold: 0.85,
            },
            1050.0,
            900.0,
        );
        let save_image = add(
            NodeKind::SaveImage {
                path: String::new(),
            },
            1380.0,
            900.0,
        );
        let image_input_2 = add(
            NodeKind::ImageInput {
                path: "ok.png".to_owned(),
            },
            1710.0,
            900.0,
        );
        // 新增 OpenCV 风格处理链演示：缩放→翻转→旋转→反色→中值→膨胀→腐蚀→锐化→直方图均衡→亮度→卷积→CV 识图。
        let mut chain_previous = image_input_2;
        let mut chain_links = Vec::new();
        let chain_ops = [
            NodeKind::ImageResize {
                width: 320,
                height: 200,
            },
            NodeKind::ImageFlip {
                mode: FlipMode::Horizontal,
            },
            NodeKind::ImageRotate { degrees: 90 },
            NodeKind::ImageInvert,
            NodeKind::ImageMedianBlur { radius: 2 },
            NodeKind::ImageDilate { radius: 1 },
            NodeKind::ImageErode { radius: 1 },
            NodeKind::ImageSharpen { amount: 30 },
            NodeKind::ImageEqualize,
            NodeKind::ImageBrightness { delta: 10 },
            NodeKind::ImageConvolve {
                kernel: ImageConvolveKernel::default_kernel(),
            },
            NodeKind::ImageAdaptiveThreshold {
                block_size: 15,
                c: 5,
            },
            NodeKind::ImageMorphology {
                mode: MorphMode::Open,
                radius: 1,
            },
        ];
        for (index, kind) in chain_ops.into_iter().enumerate() {
            let id = add(kind, 60.0 + index as f32 * 300.0, 1500.0);
            chain_links.push((chain_previous, id));
            chain_previous = id;
        }
        let chain_last = chain_previous;
        let flow = |from: u64, to: u64| Edge {
            from,
            output: "next".to_owned(),
            to,
            input: flow_input(),
        };
        let data = |from: u64, output: &str, to: u64, input: &str| Edge {
            from,
            output: output.to_owned(),
            to,
            input: input.to_owned(),
        };
        let mut edges = vec![
            flow(start, random_wait),
            flow(random_wait, drag),
            flow(drag, launch),
            data(check_pixel, "boolean", logic_not, "boolean"),
            data(boolean_true, "boolean", logic_and, "a"),
            data(compare, "boolean", logic_and, "b"),
            data(logic_and, "boolean", if_boolean, "condition"),
            data(logic_not, "boolean", logic_or, "a"),
            data(boolean_false, "boolean", logic_or, "b"),
            data(check_pixel_2, "boolean", repeat_while, "condition"),
            data(image_input, "image", image_edit, "image"),
            data(image_edit, "image", save_image, "image"),
            data(screen_view, "image", find_image, "scene"),
        ];
        for (from, to) in chain_links {
            edges.push(data(from, "image", to, "image"));
        }
        edges.push(data(chain_last, "image", find_image, "image"));
        graph.edges = edges;
        let _ = if_mouse;
        let _ = comment;
        graph
    }

    pub fn node(&self, id: u64) -> Option<&Node> {
        self.nodes.iter().find(|node| node.id == id)
    }

    pub fn node_mut(&mut self, id: u64) -> Option<&mut Node> {
        self.nodes.iter_mut().find(|node| node.id == id)
    }

    /// 构建节点 ID → `nodes` 下标的索引，供需要反复按 ID 查找的热路径使用
    /// （执行引擎、校验、绘制）。复杂度 O(N)，内存 O(N)。
    ///
    /// 重复 ID 时下标较大（靠后）的节点覆盖前面的节点；`validate` 会在使用索引前
    /// 单独报告“节点 ID 重复”，因此正常流程中不会出现这种情况。
    pub fn node_index(&self) -> HashMap<u64, usize> {
        let mut index = HashMap::with_capacity(self.nodes.len());
        for (position, node) in self.nodes.iter().enumerate() {
            index.insert(node.id, position);
        }
        index
    }

    /// 按 ID 查找节点：等价于 [`Graph::node`]，但 O(1)。
    pub fn node_at(&self, index: &HashMap<u64, usize>, id: u64) -> Option<&Node> {
        index.get(&id).map(|position| &self.nodes[*position])
    }

    pub fn input_source(&self, id: u64, input: &str) -> Option<u64> {
        self.edges
            .iter()
            .find(|edge| edge.to == id && edge.input == input)
            .map(|edge| edge.from)
    }

    pub fn compatible_input(&self, from: u64, output: &str, to: u64) -> Option<&'static str> {
        let output_type = self.node(from)?.kind.output_port_type(output)?;
        let target = &self.node(to)?.kind;
        target
            .input_ports()
            .iter()
            .copied()
            .find(|input| target.input_port_type(input) == Some(output_type))
    }

    /// 线性查找的流程后继节点（O(E)），语义与运行期索引 `RunIndex::next_flow` 一致。
    ///
    /// 执行热路径请使用一次性构建的索引；此方法保留给 UI 与单元测试对照使用。
    #[allow(dead_code)] // 执行热路径已改用索引，非测试构建中仅作为图 API 保留。
    pub fn next_node(&self, id: u64, output: &str) -> Option<u64> {
        self.edges
            .iter()
            .find(|edge| edge.from == id && edge.output == output && edge.input == "flow")
            .map(|edge| edge.to)
    }

    pub fn validate(&self) -> Result<(), String> {
        self.validate_nodes(true)
    }

    pub(crate) fn validate_embedded(&self) -> Result<(), String> {
        self.validate_nodes(false)
    }

    fn validate_nodes(&self, require_start: bool) -> Result<(), String> {
        if self.format_version != FLOW_FORMAT_VERSION {
            return Err(format!("不支持的工作流版本：{}", self.format_version));
        }

        let mut ids = HashSet::with_capacity(self.nodes.len());
        let mut start_count = 0;
        for node in &self.nodes {
            if !ids.insert(node.id) {
                return Err(format!("节点 ID 重复：{}", node.id));
            }
            if matches!(&node.kind, NodeKind::Start) {
                start_count += 1;
            }
            if !node.x.is_finite() || !node.y.is_finite() {
                return Err(format!("节点 {} 的位置无效", node.id));
            }
            if !node.width.is_finite()
                || !node.height.is_finite()
                || node.width < 0.0
                || node.height < 0.0
                || (node.width > 0.0 && !(220.0..=720.0).contains(&node.width))
                || (node.height > 0.0 && !(120.0..=1_200.0).contains(&node.height))
            {
                return Err(format!("节点 {} 的宽高无效", node.id));
            }
            if let NodeKind::FindImage { threshold, .. } = &node.kind
                && (!threshold.is_finite() || !(0.0..=1.0).contains(threshold))
            {
                return Err(format!("节点 {} 的识图相似度必须在 0 到 1 之间", node.id));
            }
            match &node.kind {
                NodeKind::ImageBlur { radius } if !(1..=8).contains(radius) => {
                    return Err(format!("节点 {} 的模糊半径必须在 1 到 8 之间", node.id));
                }
                NodeKind::ImageContrast { amount } if !(-100..=100).contains(amount) => {
                    return Err(format!("节点 {} 的对比度必须在 -100 到 100 之间", node.id));
                }
                NodeKind::ImageResize { width, height }
                    if !(1..=4096).contains(width) || !(1..=4096).contains(height) =>
                {
                    return Err(format!(
                        "节点 {} 的目标尺寸必须在 1 到 4096 像素之间",
                        node.id
                    ));
                }
                NodeKind::ImageRotate { degrees } if !matches!(degrees, 90 | 180 | 270) => {
                    return Err(format!("节点 {} 的旋转角度必须是 90/180/270", node.id));
                }
                NodeKind::ImageMedianBlur { radius }
                | NodeKind::ImageDilate { radius }
                | NodeKind::ImageErode { radius }
                    if !(1..=7).contains(radius) =>
                {
                    return Err(format!("节点 {} 的滤波半径必须在 1 到 7 之间", node.id));
                }
                NodeKind::ImageSharpen { amount } if !(1..=100).contains(amount) => {
                    return Err(format!("节点 {} 的锐化强度必须在 1 到 100 之间", node.id));
                }
                NodeKind::ImageBrightness { delta } if !(-100..=100).contains(delta) => {
                    return Err(format!("节点 {} 的亮度必须在 -100 到 100 之间", node.id));
                }
                NodeKind::ImageConvolve { kernel }
                    if ImageConvolveKernel {
                        kernel: kernel.clone(),
                    }
                    .parse()
                    .is_none() =>
                {
                    return Err(format!(
                        "节点 {} 的卷积核必须是 9 个逗号分隔的有效数字",
                        node.id
                    ));
                }
                NodeKind::ImageAdaptiveThreshold { block_size, c }
                    if !(3..=51).contains(block_size)
                        || block_size % 2 == 0
                        || !(-50..=50).contains(c) =>
                {
                    return Err(format!(
                        "节点 {} 的自适应阈值块大小必须是 3 到 51 之间的奇数，偏移 C 在 -50 到 50 之间",
                        node.id
                    ));
                }
                NodeKind::ImageMorphology { radius, .. } if !(1..=7).contains(radius) => {
                    return Err(format!("节点 {} 的形态学半径必须在 1 到 7 之间", node.id));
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
                    ..
                } if crop_left >= crop_right
                    || crop_top >= crop_bottom
                    || *crop_right > 1000
                    || *crop_bottom > 1000
                    || !(1..=64).contains(brush_size)
                    || *paint_color > 0xFF_FFFF
                    || strokes.iter().any(|stroke| {
                        stroke.points.iter().any(|(x, y)| *x > 1000 || *y > 1000)
                    })
                    || shapes.iter().any(|shape| {
                        !(1..=64).contains(&shape.thickness)
                            || shape.color > 0xFF_FFFF
                            || shape.left > 1000
                            || shape.top > 1000
                            || shape.right > 1000
                            || shape.bottom > 1000
                    }) =>
                {
                    return Err(format!("节点 {} 的图像裁剪或画笔参数无效", node.id));
                }
                NodeKind::RandomWait { min_ms, max_ms } if min_ms > max_ms || *max_ms > 30_000 => {
                    return Err(format!(
                        "节点 {} 的随机等待区间无效：最小值不能大于最大值，且不能超过 30000 毫秒",
                        node.id
                    ));
                }
                NodeKind::RepeatWhile { max_iterations }
                    if !(1..=1000).contains(max_iterations) =>
                {
                    return Err(format!(
                        "节点 {} 的最大循环次数必须在 1 到 1000 之间",
                        node.id
                    ));
                }
                NodeKind::DragMouse { milliseconds, .. }
                    if !(1..=30_000).contains(milliseconds) =>
                {
                    return Err(format!(
                        "节点 {} 的拖拽时长必须在 1 到 30000 毫秒之间",
                        node.id
                    ));
                }
                NodeKind::CheckPixelColor { color, .. } if *color > 0xFF_FFFF => {
                    return Err(format!("节点 {} 的颜色值无效", node.id));
                }
                NodeKind::MatchMoveSettings { milliseconds, .. }
                    if !(1..=30_000).contains(milliseconds) =>
                {
                    return Err(format!(
                        "节点 {} 的匹配移动时长必须在 1 到 30000 毫秒之间",
                        node.id
                    ));
                }
                _ => {}
            }
        }
        if start_count > 1 || (require_start && start_count == 0) {
            return Err("工作流必须且只能有一个“开始”节点".to_owned());
        }

        let mut connections = HashSet::with_capacity(self.edges.len());
        let mut inputs = HashSet::with_capacity(self.edges.len());
        // 节点索引：避免校验连线时反复 O(N) 扫描节点。
        let by_id = self.node_index();
        // 图像和逻辑节点各只有一个数据输出。沿输出检查可覆盖所有输入分支。
        let mut data_next = HashMap::with_capacity(self.edges.len());
        for edge in &self.edges {
            let Some(source) = self.node_at(&by_id, edge.from) else {
                return Err(format!("连线引用了不存在的源节点：{}", edge.from));
            };
            let Some(target) = self.node_at(&by_id, edge.to) else {
                return Err(format!("连线引用了不存在的目标节点：{}", edge.to));
            };
            if matches!(&target.kind, NodeKind::Start) {
                return Err("连线不能连接到“开始”节点".to_owned());
            }
            if !source.kind.output_ports().contains(&edge.output.as_str()) {
                return Err(format!("节点 {} 没有“{}”输出端口", edge.from, edge.output));
            }
            if source.kind.output_port_type(&edge.output)
                != target.kind.input_port_type(&edge.input)
            {
                return Err(format!(
                    "节点 {} 的“{}”输出不能连接到节点 {} 的“{}”输入",
                    edge.from, edge.output, edge.to, edge.input
                ));
            }
            if !connections.insert((edge.from, edge.output.as_str())) {
                return Err(format!(
                    "节点 {} 的“{}”输出只能连接一个节点",
                    edge.from, edge.output
                ));
            }
            if edge.input != "flow" {
                if !inputs.insert((edge.to, edge.input.as_str())) {
                    return Err(format!(
                        "节点 {} 的“{}”输入只能连接一个节点",
                        edge.to, edge.input
                    ));
                }
                if let Some(kind @ ("image" | "boolean")) =
                    source.kind.output_port_type(&edge.output)
                {
                    data_next.insert((edge.from, kind), edge.to);
                }
            }
        }

        // 已确认不成环的节点：每条数据链只遍历一次，
        // 避免为每个节点各走一遍长链导致最坏 O(N²)。
        let mut acyclic = HashSet::with_capacity(self.nodes.len());
        let mut visited = HashSet::new();
        for (data_type, label) in [("image", "图像"), ("boolean", "逻辑")] {
            acyclic.clear();
            visited.clear();
            for node in &self.nodes {
                if acyclic.contains(&node.id) {
                    continue;
                }
                visited.clear();
                let mut current = node.id;
                loop {
                    if acyclic.contains(&current) {
                        break;
                    }
                    if !visited.insert(current) {
                        return Err(format!("{label}数据连线不能形成循环"));
                    }
                    let Some(&next) = data_next.get(&(current, data_type)) else {
                        break;
                    };
                    current = next;
                }
                acyclic.extend(visited.iter().copied());
            }
        }
        Ok(())
    }
}

impl NodeKind {
    pub fn title(&self) -> &'static str {
        match self {
            Self::Start => "开始",
            Self::Wait { .. } => "等待",
            Self::MoveMouse { .. } => "移动鼠标",
            Self::MoveMouseRelative { .. } => "相对移动",
            Self::MoveMouseSmooth { .. } => "顺滑移动",
            Self::MoveMouseBezier { .. } => "曲线移动",
            Self::Click { .. } => "鼠标点击",
            Self::ClickMatch { .. } => "点击匹配区域",
            Self::MouseDown { .. } => "鼠标按下",
            Self::MouseUp { .. } => "鼠标松开",
            Self::PressKey { .. } => "敲击按键",
            Self::KeyDown { .. } => "按键按下",
            Self::KeyUp { .. } => "按键松开",
            Self::Hotkey { .. } => "按键组合",
            Self::TypeText { .. } => "输入文本",
            Self::Scroll { .. } => "滚轮",
            Self::RandomWait { .. } => "随机等待",
            Self::DragMouse { .. } => "鼠标拖拽",
            Self::IfKeyDown { .. } => "按键判断",
            Self::IfBoolean => "逻辑判断",
            Self::BooleanValue { .. } => "布尔值",
            Self::LogicNot => "逻辑非",
            Self::LogicAnd => "逻辑与",
            Self::LogicOr => "逻辑或",
            Self::CompareValues { .. } => "数值比较",
            Self::IfMouseButtonDown { .. } => "鼠标键判断",
            Self::CheckPixelColor { .. } => "像素颜色判断",
            Self::FindImage { .. } => "CV 识图",
            Self::ImageInput { .. } => "图像输入",
            Self::ScreenView => "实时屏幕视图",
            Self::ImageEdit { .. } => "图像编辑",
            Self::SaveImage { .. } => "保存图像",
            Self::ImageGrayscale => "转灰度",
            Self::ImageThreshold { .. } => "二值阈值",
            Self::ImageBlur { .. } => "高斯模糊",
            Self::ImageEdges { .. } => "边缘提取",
            Self::ImageContrast { .. } => "对比度",
            Self::ImageResize { .. } => "缩放图像",
            Self::ImageFlip { .. } => "翻转图像",
            Self::ImageRotate { .. } => "旋转图像",
            Self::ImageInvert => "反色",
            Self::ImageMedianBlur { .. } => "中值滤波",
            Self::ImageDilate { .. } => "膨胀",
            Self::ImageErode { .. } => "腐蚀",
            Self::ImageSharpen { .. } => "锐化",
            Self::ImageEqualize => "直方图均衡",
            Self::ImageBrightness { .. } => "亮度调整",
            Self::ImageConvolve { .. } => "自定义卷积",
            Self::ImageAdaptiveThreshold { .. } => "自适应阈值",
            Self::ImageMorphology { .. } => "形态学开闭",
            Self::MoveToMatch => "移动到匹配位置",
            Self::MatchMoveSettings { .. } => "匹配移动设置",
            Self::Repeat { .. } => "重复",
            Self::RepeatWhile { .. } => "条件循环",
            Self::LaunchApp { .. } => "打开程序",
            Self::Comment { .. } => "注释",
            Self::Stop => "结束",
        }
    }

    pub fn summary(&self) -> String {
        match self {
            Self::Start => "工作流入口".to_owned(),
            Self::Wait { milliseconds } => format!("等待 {milliseconds} ms"),
            Self::RandomWait { min_ms, max_ms } => {
                format!("随机等待 {min_ms}–{max_ms} ms")
            }
            Self::MoveMouse { x, y } => format!("移动到  {x}, {y}"),
            Self::MoveMouseRelative { delta_x, delta_y } => {
                format!("偏移 {delta_x}, {delta_y}")
            }
            Self::MoveMouseSmooth { x, y, milliseconds } => {
                format!("移动到 {x}, {y} · {milliseconds} ms")
            }
            Self::MoveMouseBezier { x, y, milliseconds } => {
                format!("曲线到 {x}, {y} · {milliseconds} ms")
            }
            Self::DragMouse {
                x,
                y,
                button,
                milliseconds,
            } => format!("拖拽到 {x}, {y} · {}键 · {milliseconds} ms", button.label()),
            Self::Click { button } => format!("{}键点击", button.label()),
            Self::ClickMatch { button } => {
                format!("在匹配区域随机点击 · {}键", button.label())
            }
            Self::MouseDown { button } => format!("{}键按下", button.label()),
            Self::MouseUp { button } => format!("{}键松开", button.label()),
            Self::PressKey { key } => format!("敲击 {key}"),
            Self::KeyDown { key } => format!("按下 {key}"),
            Self::KeyUp { key } => format!("松开 {key}"),
            Self::Hotkey { keys } => format!(
                "组合键 {}",
                keys.split(',')
                    .map(str::trim)
                    .collect::<Vec<_>>()
                    .join(" + ")
            ),
            Self::TypeText { text } => {
                let preview: String = text.chars().take(22).collect();
                if preview.chars().count() < text.chars().count() {
                    format!("输入  {preview}…")
                } else if text.is_empty() {
                    "输入文本".to_owned()
                } else {
                    format!("输入  {preview}")
                }
            }
            Self::Scroll { direction, amount } => {
                format!("向{}滚动 {amount} 格", direction.label())
            }
            Self::IfKeyDown { key } => format!("判断 {key} 是否按下"),
            Self::IfBoolean => "根据布尔输入分支".to_owned(),
            Self::BooleanValue { value } => if *value {
                "布尔值 · 真"
            } else {
                "布尔值 · 假"
            }
            .to_owned(),
            Self::LogicNot => "反转布尔输入".to_owned(),
            Self::LogicAnd => "两个输入都为真时输出真".to_owned(),
            Self::LogicOr => "任一输入为真时输出真".to_owned(),
            Self::CompareValues {
                left,
                right,
                operator,
            } => {
                format!("{} {} {}", left, operator.symbol(), right)
            }
            Self::IfMouseButtonDown { button } => format!("判断{}键是否按下", button.label()),
            Self::CheckPixelColor {
                x,
                y,
                color,
                tolerance,
            } => format!("({x}, {y}) ≈ #{:06X} · 容差 {tolerance}", color & 0xFF_FFFF),
            Self::FindImage {
                template_path,
                threshold,
            } => {
                let name = std::path::Path::new(template_path)
                    .file_name()
                    .and_then(|name| name.to_str())
                    .filter(|name| !name.is_empty())
                    .unwrap_or("未选择图片");
                format!("{name} · 相似度 {threshold:.2}")
            }
            Self::ImageInput { path } => {
                let name = std::path::Path::new(path)
                    .file_name()
                    .and_then(|name| name.to_str())
                    .filter(|name| !name.is_empty())
                    .unwrap_or("未选择图像");
                name.to_owned()
            }
            Self::ScreenView => "显示第一块屏幕的实时画面".to_owned(),
            Self::ImageEdit {
                strokes, shapes, ..
            } => {
                let mut parts = Vec::new();
                if !strokes.is_empty() {
                    parts.push(format!("{} 笔画", strokes.len()));
                }
                if !shapes.is_empty() {
                    parts.push(format!("{} 图形", shapes.len()));
                }
                if parts.is_empty() {
                    "裁剪与手绘图像处理".to_owned()
                } else {
                    format!("裁剪与手绘 · {}", parts.join(" · "))
                }
            }
            Self::SaveImage { path } => {
                let name = std::path::Path::new(path)
                    .file_name()
                    .and_then(|name| name.to_str())
                    .filter(|name| !name.is_empty())
                    .unwrap_or("未选择保存路径");
                format!("保存到 {name}")
            }
            Self::ImageGrayscale => "对模板和屏幕截图转灰度".to_owned(),
            Self::ImageThreshold { level } => format!("二值化 · 阈值 {level}"),
            Self::ImageBlur { radius } => format!("高斯模糊 · 半径 {radius}px"),
            Self::ImageEdges { threshold } => format!("Sobel 边缘 · 阈值 {threshold}"),
            Self::ImageContrast { amount } => format!("对比度 {amount:+}"),
            Self::ImageResize { width, height } => format!("缩放到 {width}×{height}"),
            Self::ImageFlip { mode } => mode.label().to_owned(),
            Self::ImageRotate { degrees } => format!("旋转 {degrees}°"),
            Self::ImageInvert => "反相像素".to_owned(),
            Self::ImageMedianBlur { radius } => format!("中值滤波 · 半径 {radius}px"),
            Self::ImageDilate { radius } => format!("膨胀 · 半径 {radius}px"),
            Self::ImageErode { radius } => format!("腐蚀 · 半径 {radius}px"),
            Self::ImageSharpen { amount } => format!("锐化 · 强度 {amount}"),
            Self::ImageEqualize => "直方图均衡".to_owned(),
            Self::ImageBrightness { delta } => format!("亮度 {delta:+}"),
            Self::ImageConvolve { kernel } => format!(
                "3×3 卷积 · {}",
                kernel
                    .split(',')
                    .map(str::trim)
                    .collect::<Vec<_>>()
                    .join(" ")
            ),
            Self::ImageAdaptiveThreshold { block_size, c } => {
                format!("自适应阈值 · 块 {block_size} · C {c:+}")
            }
            Self::ImageMorphology { mode, radius } => {
                format!("{} · 半径 {radius}px", mode.label())
            }
            Self::MoveToMatch => "移动到最近一次匹配的位置".to_owned(),
            Self::MatchMoveSettings { mode, milliseconds } => {
                format!("{}移动 · {milliseconds} ms", mode.label())
            }
            Self::Repeat { count } => format!("重复 {count} 次"),
            Self::RepeatWhile { max_iterations } => {
                format!("条件为真时循环 · 最多 {max_iterations} 次")
            }
            Self::LaunchApp { path, args } => {
                let name = std::path::Path::new(path)
                    .file_name()
                    .and_then(|name| name.to_str())
                    .filter(|name| !name.is_empty())
                    .unwrap_or("未选择程序");
                if args.trim().is_empty() {
                    format!("打开 {name}")
                } else {
                    format!("打开 {name} · {args}")
                }
            }
            Self::Comment { text } => {
                let preview: String = text.chars().take(40).collect();
                if text.is_empty() {
                    "双击编辑注释".to_owned()
                } else {
                    preview
                }
            }
            Self::Stop => "结束当前流程".to_owned(),
        }
    }

    pub fn output_ports(&self) -> &'static [&'static str] {
        match self {
            Self::ImageGrayscale
            | Self::ImageInput { .. }
            | Self::ScreenView
            | Self::ImageEdit { .. }
            | Self::ImageThreshold { .. }
            | Self::ImageBlur { .. }
            | Self::ImageEdges { .. }
            | Self::ImageContrast { .. }
            | Self::ImageResize { .. }
            | Self::ImageFlip { .. }
            | Self::ImageRotate { .. }
            | Self::ImageInvert
            | Self::ImageMedianBlur { .. }
            | Self::ImageDilate { .. }
            | Self::ImageErode { .. }
            | Self::ImageSharpen { .. }
            | Self::ImageEqualize
            | Self::ImageBrightness { .. }
            | Self::ImageConvolve { .. }
            | Self::ImageAdaptiveThreshold { .. }
            | Self::ImageMorphology { .. } => &["image"],
            Self::BooleanValue { .. }
            | Self::LogicNot
            | Self::LogicAnd
            | Self::LogicOr
            | Self::CompareValues { .. }
            | Self::CheckPixelColor { .. } => &["boolean"],
            Self::MatchMoveSettings { .. } => &["movement"],
            Self::IfKeyDown { .. } | Self::IfBoolean | Self::IfMouseButtonDown { .. } => {
                &["true", "false"]
            }
            Self::FindImage { .. } => &["found", "not_found"],
            Self::Repeat { .. } | Self::RepeatWhile { .. } => &["body", "done"],
            Self::Start
            | Self::Wait { .. }
            | Self::RandomWait { .. }
            | Self::MoveMouse { .. }
            | Self::MoveMouseRelative { .. }
            | Self::MoveMouseSmooth { .. }
            | Self::MoveMouseBezier { .. }
            | Self::DragMouse { .. }
            | Self::Click { .. }
            | Self::ClickMatch { .. }
            | Self::MouseDown { .. }
            | Self::MouseUp { .. }
            | Self::PressKey { .. }
            | Self::KeyDown { .. }
            | Self::KeyUp { .. }
            | Self::Hotkey { .. }
            | Self::TypeText { .. }
            | Self::Scroll { .. }
            | Self::MoveToMatch
            | Self::SaveImage { .. }
            | Self::LaunchApp { .. } => &["next"],
            Self::Comment { .. } | Self::Stop => &[],
        }
    }

    pub fn input_ports(&self) -> &'static [&'static str] {
        match self {
            Self::Start
            | Self::ImageInput { .. }
            | Self::ScreenView
            | Self::BooleanValue { .. }
            | Self::CompareValues { .. }
            | Self::CheckPixelColor { .. }
            | Self::Comment { .. }
            | Self::MatchMoveSettings { .. } => &[],
            Self::FindImage { .. } => &["flow", "image", "scene"],
            Self::SaveImage { .. } => &["flow", "image"],
            Self::IfBoolean => &["flow", "condition"],
            Self::RepeatWhile { .. } => &["flow", "condition"],
            Self::MoveToMatch => &["flow", "movement"],
            Self::ImageEdit { .. } => &["image"],
            Self::LogicNot => &["boolean"],
            Self::LogicAnd | Self::LogicOr => &["a", "b"],
            Self::ImageGrayscale
            | Self::ImageThreshold { .. }
            | Self::ImageBlur { .. }
            | Self::ImageEdges { .. }
            | Self::ImageContrast { .. }
            | Self::ImageResize { .. }
            | Self::ImageFlip { .. }
            | Self::ImageRotate { .. }
            | Self::ImageInvert
            | Self::ImageMedianBlur { .. }
            | Self::ImageDilate { .. }
            | Self::ImageErode { .. }
            | Self::ImageSharpen { .. }
            | Self::ImageEqualize
            | Self::ImageBrightness { .. }
            | Self::ImageConvolve { .. }
            | Self::ImageAdaptiveThreshold { .. }
            | Self::ImageMorphology { .. } => &["image"],
            Self::Wait { .. }
            | Self::RandomWait { .. }
            | Self::MoveMouse { .. }
            | Self::MoveMouseRelative { .. }
            | Self::MoveMouseSmooth { .. }
            | Self::MoveMouseBezier { .. }
            | Self::DragMouse { .. }
            | Self::Click { .. }
            | Self::ClickMatch { .. }
            | Self::MouseDown { .. }
            | Self::MouseUp { .. }
            | Self::PressKey { .. }
            | Self::KeyDown { .. }
            | Self::KeyUp { .. }
            | Self::Hotkey { .. }
            | Self::TypeText { .. }
            | Self::Scroll { .. }
            | Self::IfKeyDown { .. }
            | Self::IfMouseButtonDown { .. }
            | Self::Repeat { .. }
            | Self::LaunchApp { .. }
            | Self::Stop => &["flow"],
        }
    }

    pub fn output_port_type(&self, port: &str) -> Option<&'static str> {
        match port {
            "image"
                if matches!(
                    self,
                    Self::ImageInput { .. }
                        | Self::ScreenView
                        | Self::ImageEdit { .. }
                        | Self::ImageGrayscale
                        | Self::ImageThreshold { .. }
                        | Self::ImageBlur { .. }
                        | Self::ImageEdges { .. }
                        | Self::ImageContrast { .. }
                        | Self::ImageResize { .. }
                        | Self::ImageFlip { .. }
                        | Self::ImageRotate { .. }
                        | Self::ImageInvert
                        | Self::ImageMedianBlur { .. }
                        | Self::ImageDilate { .. }
                        | Self::ImageErode { .. }
                        | Self::ImageSharpen { .. }
                        | Self::ImageEqualize
                        | Self::ImageBrightness { .. }
                        | Self::ImageConvolve { .. }
                        | Self::ImageAdaptiveThreshold { .. }
                        | Self::ImageMorphology { .. }
                ) =>
            {
                Some("image")
            }
            "movement" if matches!(self, Self::MatchMoveSettings { .. }) => Some("movement"),
            "boolean"
                if matches!(
                    self,
                    Self::BooleanValue { .. }
                        | Self::LogicNot
                        | Self::LogicAnd
                        | Self::LogicOr
                        | Self::CompareValues { .. }
                        | Self::CheckPixelColor { .. }
                ) =>
            {
                Some("boolean")
            }
            _ if self.output_ports().contains(&port) => Some("flow"),
            _ => None,
        }
    }

    pub fn input_port_type(&self, port: &str) -> Option<&'static str> {
        match port {
            "image"
                if matches!(
                    self,
                    Self::FindImage { .. }
                        | Self::SaveImage { .. }
                        | Self::ImageEdit { .. }
                        | Self::ImageGrayscale
                        | Self::ImageThreshold { .. }
                        | Self::ImageBlur { .. }
                        | Self::ImageEdges { .. }
                        | Self::ImageContrast { .. }
                        | Self::ImageResize { .. }
                        | Self::ImageFlip { .. }
                        | Self::ImageRotate { .. }
                        | Self::ImageInvert
                        | Self::ImageMedianBlur { .. }
                        | Self::ImageDilate { .. }
                        | Self::ImageErode { .. }
                        | Self::ImageSharpen { .. }
                        | Self::ImageEqualize
                        | Self::ImageBrightness { .. }
                        | Self::ImageConvolve { .. }
                        | Self::ImageAdaptiveThreshold { .. }
                        | Self::ImageMorphology { .. }
                ) =>
            {
                Some("image")
            }
            "scene" if matches!(self, Self::FindImage { .. }) => Some("image"),
            "movement" if matches!(self, Self::MoveToMatch) => Some("movement"),
            "boolean" | "a" | "b"
                if matches!(self, Self::LogicNot | Self::LogicAnd | Self::LogicOr) =>
            {
                Some("boolean")
            }
            "condition" if matches!(self, Self::IfBoolean | Self::RepeatWhile { .. }) => {
                Some("boolean")
            }
            "flow" if self.input_ports().contains(&port) => Some("flow"),
            _ => None,
        }
    }

    pub fn property_text(&self) -> Option<String> {
        match self {
            Self::Wait { milliseconds } => Some(milliseconds.to_string()),
            Self::RandomWait { min_ms, max_ms } => Some(format!("{min_ms}, {max_ms}")),
            Self::MoveMouse { x, y } => Some(format!("{x}, {y}")),
            Self::MoveMouseRelative { delta_x, delta_y } => Some(format!("{delta_x}, {delta_y}")),
            Self::MoveMouseSmooth { x, y, milliseconds } => {
                Some(format!("{x}, {y}, {milliseconds}"))
            }
            Self::MoveMouseBezier { x, y, milliseconds } => {
                Some(format!("{x}, {y}, {milliseconds}"))
            }
            Self::DragMouse {
                x, y, milliseconds, ..
            } => Some(format!("{x}, {y}, {milliseconds}")),
            Self::Click { button } | Self::ClickMatch { button } => Some(button.label().to_owned()),
            Self::MouseDown { button }
            | Self::MouseUp { button }
            | Self::IfMouseButtonDown { button } => Some(button.label().to_owned()),
            Self::PressKey { key }
            | Self::KeyDown { key }
            | Self::KeyUp { key }
            | Self::IfKeyDown { key } => Some(key.clone()),
            Self::Hotkey { keys } => Some(keys.clone()),
            Self::TypeText { text } => Some(text.clone()),
            Self::Scroll { direction, amount } => Some(format!("{}, {amount}", direction.label())),
            Self::CheckPixelColor {
                x,
                y,
                color,
                tolerance,
            } => Some(format!("{x}, {y}, {:06X}, {tolerance}", color & 0xFF_FFFF)),
            Self::CompareValues {
                left,
                right,
                operator,
            } => Some(format!("{left} {} {right}", operator.symbol())),
            Self::FindImage { threshold, .. } => Some(format!("{threshold:.2}")),
            Self::ImageThreshold { level } | Self::ImageEdges { threshold: level } => {
                Some(level.to_string())
            }
            Self::ImageBlur { radius } => Some(radius.to_string()),
            Self::ImageContrast { amount } => Some(amount.to_string()),
            Self::ImageResize { width, height } => Some(format!("{width}, {height}")),
            Self::ImageFlip { mode } => Some(mode.label().to_owned()),
            Self::ImageRotate { degrees } => Some(degrees.to_string()),
            Self::ImageMedianBlur { radius }
            | Self::ImageDilate { radius }
            | Self::ImageErode { radius } => Some(radius.to_string()),
            Self::ImageSharpen { amount } => Some(amount.to_string()),
            Self::ImageBrightness { delta } => Some(delta.to_string()),
            Self::ImageConvolve { kernel } => Some(kernel.clone()),
            Self::ImageAdaptiveThreshold { block_size, c } => Some(format!("{block_size}, {c}")),
            Self::ImageMorphology { mode, radius } => Some(format!("{}, {radius}", mode.label())),
            Self::MatchMoveSettings { milliseconds, .. } => Some(milliseconds.to_string()),
            Self::Repeat { count } => Some(count.to_string()),
            Self::RepeatWhile { max_iterations } => Some(max_iterations.to_string()),
            Self::LaunchApp { path, args } => Some(if args.trim().is_empty() {
                path.clone()
            } else {
                format!("{path} | {args}")
            }),
            Self::SaveImage { path } => Some(path.clone()),
            Self::Comment { text } => Some(text.clone()),
            Self::Start
            | Self::IfBoolean
            | Self::BooleanValue { .. }
            | Self::LogicNot
            | Self::LogicAnd
            | Self::LogicOr
            | Self::ScreenView
            | Self::ImageEdit { .. }
            | Self::ImageInput { .. }
            | Self::ImageGrayscale
            | Self::ImageInvert
            | Self::ImageEqualize
            | Self::MoveToMatch
            | Self::Stop => None,
        }
    }

    pub fn property_hint(&self) -> &'static str {
        match self {
            Self::Wait { .. } => "毫秒",
            Self::RandomWait { .. } => "最小毫秒, 最大毫秒",
            Self::MoveMouse { .. } => "X, Y",
            Self::MoveMouseRelative { .. } => "水平、垂直偏移",
            Self::MoveMouseSmooth { .. } | Self::DragMouse { .. } => "X, Y, 毫秒",
            Self::MoveMouseBezier { .. } => "X, Y, 毫秒",
            Self::Click { .. } | Self::MouseDown { .. } | Self::MouseUp { .. } => {
                "left / right / middle / back / forward"
            }
            Self::ClickMatch { .. } => "left / right / middle / back / forward",
            Self::PressKey { .. } | Self::KeyDown { .. } | Self::KeyUp { .. } => {
                "按键名（如 F13、Numpad0）或单个字符"
            }
            Self::Hotkey { .. } => "逗号分隔，如 CTRL, SHIFT, A",
            Self::TypeText { .. } => "输入内容",
            Self::Scroll { .. } => "up / down / left / right, 格数",
            Self::IfKeyDown { .. } => "检测按键名，如 F13、Numpad0",
            Self::IfBoolean => "连接逻辑节点的布尔输出",
            Self::BooleanValue { .. } => "布尔常量",
            Self::LogicNot | Self::LogicAnd | Self::LogicOr => "布尔逻辑",
            Self::CompareValues { .. } => "左值 运算符 右值，如 100 >= 50",
            Self::IfMouseButtonDown { .. } => "判断系统鼠标按键状态",
            Self::CheckPixelColor { .. } => "X, Y, 颜色RRGGBB, 容差0–255",
            Self::FindImage { .. } => "相似度 0–1",
            Self::ImageInput { .. } => "",
            Self::ScreenView => "实时屏幕图像源",
            Self::ImageEdit { .. } => "裁剪与手绘图像处理",
            Self::SaveImage { .. } => "保存为 PNG 的完整路径",
            Self::ImageThreshold { .. } => "灰度阈值 0–255",
            Self::ImageGrayscale => "将模板和截图转为灰度",
            Self::ImageBlur { .. } => "模糊半径 1–8 px",
            Self::ImageEdges { .. } => "Sobel 阈值 0–255",
            Self::ImageContrast { .. } => "对比度 -100 至 100",
            Self::ImageResize { .. } => "宽, 高（1–4096 px）",
            Self::ImageFlip { .. } => "水平 / 垂直 / 双向翻转",
            Self::ImageRotate { .. } => "90 / 180 / 270 度",
            Self::ImageInvert => "反转灰度值",
            Self::ImageMedianBlur { .. } => "中值滤波半径 1–7",
            Self::ImageDilate { .. } => "膨胀半径 1–7",
            Self::ImageErode { .. } => "腐蚀半径 1–7",
            Self::ImageSharpen { .. } => "锐化强度 1–100",
            Self::ImageEqualize => "自动拉伸直方图",
            Self::ImageBrightness { .. } => "亮度增量 -100 至 100",
            Self::ImageConvolve { .. } => "9 个逗号分隔的卷积系数（3×3）",
            Self::ImageAdaptiveThreshold { .. } => "块大小（奇数 3–51）, 偏移 C",
            Self::ImageMorphology { .. } => "开运算 / 闭运算 · 半径 1–7",
            Self::MoveToMatch => "",
            Self::MatchMoveSettings { .. } => "移动时长 · 毫秒",
            Self::Repeat { .. } | Self::RepeatWhile { .. } => "次数（1–1000）",
            Self::LaunchApp { .. } => "程序或网址 | 参数",
            Self::Comment { .. } => "注释内容",
            Self::Start | Self::Stop => "",
        }
    }

    pub fn accent(&self) -> u32 {
        match self {
            Self::Start => 0x59C99A,
            Self::Wait { .. } | Self::RandomWait { .. } => 0xE1AF68,
            Self::MoveMouse { .. }
            | Self::MoveMouseRelative { .. }
            | Self::MoveMouseSmooth { .. }
            | Self::MoveMouseBezier { .. }
            | Self::DragMouse { .. }
            | Self::Click { .. }
            | Self::ClickMatch { .. }
            | Self::MouseDown { .. }
            | Self::MouseUp { .. }
            | Self::Scroll { .. }
            | Self::MoveToMatch => 0x6DA9F8,
            Self::MatchMoveSettings { .. } => 0x73C4C8,
            Self::PressKey { .. }
            | Self::KeyDown { .. }
            | Self::KeyUp { .. }
            | Self::Hotkey { .. }
            | Self::TypeText { .. } => 0xA78BF2,
            Self::IfKeyDown { .. }
            | Self::IfMouseButtonDown { .. }
            | Self::CheckPixelColor { .. }
            | Self::FindImage { .. }
            | Self::ImageInput { .. }
            | Self::ImageGrayscale
            | Self::ImageThreshold { .. }
            | Self::ImageBlur { .. }
            | Self::ImageEdges { .. }
            | Self::ImageContrast { .. }
            | Self::ImageResize { .. }
            | Self::ImageFlip { .. }
            | Self::ImageRotate { .. }
            | Self::ImageInvert
            | Self::ImageMedianBlur { .. }
            | Self::ImageDilate { .. }
            | Self::ImageErode { .. }
            | Self::ImageSharpen { .. }
            | Self::ImageEqualize
            | Self::ImageBrightness { .. }
            | Self::ImageConvolve { .. }
            | Self::ImageAdaptiveThreshold { .. }
            | Self::ImageMorphology { .. } => 0xE08EB5,
            Self::IfBoolean
            | Self::BooleanValue { .. }
            | Self::LogicNot
            | Self::LogicAnd
            | Self::LogicOr
            | Self::CompareValues { .. } => 0x8FC7A8,
            Self::ScreenView | Self::ImageEdit { .. } | Self::SaveImage { .. } => 0xB99CEC,
            Self::Repeat { .. } | Self::RepeatWhile { .. } => 0xE69A67,
            Self::LaunchApp { .. } => 0x7FB5A8,
            Self::Comment { .. } => 0xE8C46A,
            Self::Stop => 0xE37676,
        }
    }

    /// 数据节点不会作为流程执行，只通过数据端口参与求值。
    pub fn is_data_node(&self) -> bool {
        matches!(
            self,
            Self::ImageInput { .. }
                | Self::ScreenView
                | Self::ImageEdit { .. }
                | Self::ImageGrayscale
                | Self::ImageThreshold { .. }
                | Self::ImageBlur { .. }
                | Self::ImageEdges { .. }
                | Self::ImageContrast { .. }
                | Self::ImageResize { .. }
                | Self::ImageFlip { .. }
                | Self::ImageRotate { .. }
                | Self::ImageInvert
                | Self::ImageMedianBlur { .. }
                | Self::ImageDilate { .. }
                | Self::ImageErode { .. }
                | Self::ImageSharpen { .. }
                | Self::ImageEqualize
                | Self::ImageBrightness { .. }
                | Self::ImageConvolve { .. }
                | Self::ImageAdaptiveThreshold { .. }
                | Self::ImageMorphology { .. }
                | Self::BooleanValue { .. }
                | Self::LogicNot
                | Self::LogicAnd
                | Self::LogicOr
                | Self::CompareValues { .. }
                | Self::CheckPixelColor { .. }
                | Self::MatchMoveSettings { .. }
                | Self::Comment { .. }
        )
    }
}

impl MatchMoveMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Straight => "直线",
            Self::Curve => "曲线",
        }
    }
}

impl MouseButton {
    pub fn label(self) -> &'static str {
        match self {
            Self::Left => "左",
            Self::Right => "右",
            Self::Middle => "中",
            Self::Back => "后退",
            Self::Forward => "前进",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_lowercase().as_str() {
            "left" | "左" | "左键" => Some(Self::Left),
            "right" | "右" | "右键" => Some(Self::Right),
            "middle" | "中" | "中键" => Some(Self::Middle),
            "back" | "后退" => Some(Self::Back),
            "forward" | "前进" => Some(Self::Forward),
            _ => None,
        }
    }
}

impl ScrollDirection {
    pub fn label(self) -> &'static str {
        match self {
            Self::Up => "上",
            Self::Down => "下",
            Self::Left => "左",
            Self::Right => "右",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_lowercase().as_str() {
            "up" | "上" => Some(Self::Up),
            "down" | "下" => Some(Self::Down),
            "left" | "左" => Some(Self::Left),
            "right" | "右" => Some(Self::Right),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(id: u64, kind: NodeKind) -> Node {
        Node {
            id,
            kind,
            x: id as f32 * 10.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
        }
    }

    fn edge(from: u64, output: &str, to: u64, input: &str) -> Edge {
        Edge {
            from,
            output: output.to_owned(),
            to,
            input: input.to_owned(),
        }
    }

    #[test]
    fn showcase_graph_is_valid() {
        let graph = Graph::showcase();
        assert!(
            graph.validate().is_ok(),
            "showcase 应通过校验：{:?}",
            graph.validate()
        );
        assert_eq!(
            graph
                .nodes
                .iter()
                .filter(|n| matches!(n.kind, NodeKind::Start))
                .count(),
            1
        );
    }

    #[test]
    fn boolean_ports_are_typed_and_compatible() {
        let value = NodeKind::BooleanValue { value: true };
        assert_eq!(value.output_port_type("boolean"), Some("boolean"));
        let branch = NodeKind::IfBoolean;
        assert_eq!(branch.input_port_type("condition"), Some("boolean"));
        assert_eq!(branch.output_ports(), &["true", "false"]);
        let repeat = NodeKind::RepeatWhile { max_iterations: 3 };
        assert_eq!(repeat.input_ports(), &["flow", "condition"]);
        assert_eq!(repeat.output_ports(), &["body", "done"]);
        assert_eq!(
            NodeKind::CheckPixelColor {
                x: 1,
                y: 2,
                color: 0xFF_0000,
                tolerance: 8
            }
            .output_port_type("boolean"),
            Some("boolean")
        );
        let save = NodeKind::SaveImage {
            path: String::new(),
        };
        assert_eq!(save.input_port_type("image"), Some("image"));
    }

    #[test]
    fn image_ops_ports_and_validation() {
        let find = NodeKind::FindImage {
            template_path: String::new(),
            threshold: 0.8,
        };
        assert_eq!(find.input_ports(), &["flow", "image", "scene"]);
        assert_eq!(find.input_port_type("scene"), Some("image"));
        assert_eq!(find.input_port_type("image"), Some("image"));
        let resize = NodeKind::ImageResize {
            width: 64,
            height: 32,
        };
        assert_eq!(resize.input_ports(), &["image"]);
        assert_eq!(resize.output_ports(), &["image"]);

        let start = node(1, NodeKind::Start);
        let mut graph = Graph {
            format_version: FLOW_FORMAT_VERSION,
            name: "ops".to_owned(),
            nodes: vec![
                start.clone(),
                Node {
                    id: 2,
                    kind: NodeKind::ImageResize {
                        width: 4097,
                        height: 10,
                    },
                    x: 10.0,
                    y: 10.0,
                    width: 0.0,
                    height: 0.0,
                },
            ],
            edges: Vec::new(),
            next_id: 3,
        };
        assert!(graph.validate().is_err());
        graph.nodes[1].kind = NodeKind::ImageResize {
            width: 320,
            height: 200,
        };
        assert!(graph.validate().is_ok());

        for bad in [
            NodeKind::ImageRotate { degrees: 45 },
            NodeKind::ImageMedianBlur { radius: 0 },
            NodeKind::ImageDilate { radius: 8 },
            NodeKind::ImageErode { radius: 0 },
            NodeKind::ImageSharpen { amount: 0 },
            NodeKind::ImageBrightness { delta: 200 },
            NodeKind::ImageConvolve {
                kernel: "1, 2, 3".to_owned(),
            },
        ] {
            graph.nodes[1].kind = bad;
            assert!(graph.validate().is_err());
        }
        for good in [
            NodeKind::ImageRotate { degrees: 270 },
            NodeKind::ImageInvert,
            NodeKind::ImageEqualize,
            NodeKind::ImageMedianBlur { radius: 3 },
            NodeKind::ImageConvolve {
                kernel: ImageConvolveKernel::default_kernel(),
            },
            NodeKind::ImageAdaptiveThreshold {
                block_size: 15,
                c: -3,
            },
            NodeKind::ImageMorphology {
                mode: MorphMode::Close,
                radius: 2,
            },
        ] {
            graph.nodes[1].kind = good;
            assert!(graph.validate().is_ok());
        }
        graph.nodes[1].kind = NodeKind::ImageAdaptiveThreshold {
            block_size: 4,
            c: 0,
        };
        assert!(graph.validate().is_err());
    }

    #[test]
    fn flip_and_convolve_helpers() {
        assert_eq!(FlipMode::parse("水平"), Some(FlipMode::Horizontal));
        assert_eq!(FlipMode::parse("vertical"), Some(FlipMode::Vertical));
        assert_eq!(FlipMode::parse("both"), Some(FlipMode::Both));
        assert_eq!(FlipMode::Horizontal.next(), FlipMode::Vertical);
        let kernel = ImageConvolveKernel {
            kernel: "1,0,-1, 2,0,-2, 1,0,-1".to_owned(),
        };
        assert_eq!(
            kernel.parse(),
            Some([1.0, 0.0, -1.0, 2.0, 0.0, -2.0, 1.0, 0.0, -1.0])
        );
        assert!(ImageConvolveKernel::parse_text("1,2,3").is_none());
        assert!(ImageConvolveKernel::parse_text("a,b,c,d,e,f,g,h,i").is_none());
    }

    #[test]
    fn compare_operator_parsing_and_matching() {
        assert_eq!(
            CompareOperator::parse(">="),
            Some(CompareOperator::GreaterOrEqual)
        );
        assert_eq!(
            CompareOperator::parse(" 小于 "),
            Some(CompareOperator::Less)
        );
        assert_eq!(CompareOperator::parse("bogus"), None);
        assert!(CompareOperator::Greater.matches(10, 3));
        assert!(!CompareOperator::Greater.matches(3, 10));
        assert!(CompareOperator::NotEqual.matches(1, 2));
        assert_eq!(CompareOperator::Equal.symbol(), "=");
    }

    #[test]
    fn embedded_graph_rejects_cycle_through_second_logic_input() {
        let mut graph = Graph::new();
        graph.nodes = vec![node(2, NodeKind::LogicNot), node(3, NodeKind::LogicAnd)];
        graph.edges = vec![edge(2, "boolean", 3, "b"), edge(3, "boolean", 2, "boolean")];
        assert!(graph.validate_embedded().unwrap_err().contains("循环"));
    }

    #[test]
    fn graph_rejects_boolean_data_cycle() {
        let mut graph = Graph {
            format_version: FLOW_FORMAT_VERSION,
            name: "cycle".to_owned(),
            nodes: vec![node(1, NodeKind::Start), node(2, NodeKind::LogicNot)],
            edges: Vec::new(),
            next_id: 3,
        };
        graph.edges.push(edge(2, "boolean", 2, "boolean"));
        let error = graph.validate().unwrap_err();
        assert!(error.contains("循环"), "unexpected error: {error}");
    }

    #[test]
    fn graph_rejects_invalid_random_wait_and_repeat_limits() {
        let mut graph = Graph {
            format_version: FLOW_FORMAT_VERSION,
            name: "invalid".to_owned(),
            nodes: vec![
                node(1, NodeKind::Start),
                node(
                    2,
                    NodeKind::RandomWait {
                        min_ms: 900,
                        max_ms: 100,
                    },
                ),
            ],
            edges: Vec::new(),
            next_id: 3,
        };
        assert!(graph.validate().is_err());
        graph.nodes[1].kind = NodeKind::RepeatWhile { max_iterations: 0 };
        assert!(graph.validate().is_err());
        graph.nodes[1].kind = NodeKind::RepeatWhile { max_iterations: 10 };
        assert!(graph.validate().is_ok());
    }

    fn large_chain_graph(length: usize) -> Graph {
        let mut nodes = vec![node(1, NodeKind::Start)];
        let mut edges = Vec::new();
        for id in 2..=length as u64 {
            nodes.push(node(id, NodeKind::Wait { milliseconds: 1 }));
            edges.push(edge(id - 1, "next", id, "flow"));
        }
        Graph {
            format_version: FLOW_FORMAT_VERSION,
            name: "large-chain".to_owned(),
            nodes,
            edges,
            next_id: length as u64 + 1,
        }
    }

    fn long_boolean_chain_graph(length: usize) -> Graph {
        let mut nodes = vec![
            node(1, NodeKind::Start),
            node(2, NodeKind::BooleanValue { value: true }),
        ];
        for id in 3..=length as u64 {
            nodes.push(node(id, NodeKind::LogicNot));
        }
        let mut edges = Vec::new();
        for id in 3..length as u64 {
            edges.push(edge(id, "boolean", id + 1, "boolean"));
        }
        Graph {
            format_version: FLOW_FORMAT_VERSION,
            name: "boolean-chain".to_owned(),
            nodes,
            edges,
            next_id: length as u64 + 1,
        }
    }

    #[test]
    fn node_index_maps_ids_to_positions() {
        let mut graph = Graph::showcase();
        let index = graph.node_index();
        assert_eq!(index.len(), graph.nodes.len());
        for (position, node) in graph.nodes.iter().enumerate() {
            assert_eq!(index.get(&node.id), Some(&position));
            assert_eq!(
                graph.node_at(&index, node.id).map(|found| found.id),
                Some(node.id)
            );
        }

        assert_eq!(graph.node_at(&index, u64::MAX).map(|found| found.id), None);

        // 文档约定的重复 ID 行为：靠后的节点覆盖靠前的节点。
        let duplicate_position = graph.nodes.len();
        graph.nodes.push(node(1, NodeKind::Stop));
        let index = graph.node_index();
        assert_eq!(index.get(&1), Some(&duplicate_position));
    }

    #[test]
    fn legacy_graph_without_node_dimensions_still_loads() {
        let mut value = serde_json::to_value(Graph::new()).unwrap();
        for node in value["nodes"].as_array_mut().unwrap() {
            node.as_object_mut().unwrap().remove("width");
            node.as_object_mut().unwrap().remove("height");
        }
        let graph: Graph = serde_json::from_value(value).unwrap();
        assert_eq!(graph.nodes[0].width, 0.0);
        assert_eq!(graph.nodes[0].height, 0.0);
        assert!(graph.validate().is_ok());
    }

    #[test]
    fn large_chain_graph_validates() {
        let graph = large_chain_graph(1500);
        assert_eq!(graph.nodes.len(), 1500);
        assert_eq!(graph.edges.len(), 1499);
        assert!(graph.validate().is_ok());
    }

    #[test]
    fn large_graph_duplicate_id_is_rejected() {
        let mut graph = large_chain_graph(1500);
        graph.nodes[700].id = graph.nodes[701].id;
        let error = graph.validate().unwrap_err();
        assert!(error.contains("节点 ID 重复"), "unexpected error: {error}");
    }

    #[test]
    fn long_boolean_chain_validates_and_cycle_is_rejected() {
        let mut graph = long_boolean_chain_graph(600);
        assert!(graph.validate().is_ok());

        // 首尾相接形成 598 个节点的大环，必须被循环校验拒绝。
        graph.edges.push(edge(600, "boolean", 3, "boolean"));
        let error = graph.validate().unwrap_err();
        assert!(error.contains("循环"), "unexpected error: {error}");
    }
}
