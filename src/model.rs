use crate::kmauto::model as km;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::HashSet;
use std::sync::Arc;

pub const GRAPH_FORMAT_VERSION: u32 = 1;
pub const NODE_WIDTH: f32 = 260.0;
pub const NODE_HEADER_HEIGHT: f32 = 40.0;
pub const NODE_DIVIDER_HEIGHT: f32 = 1.0;
pub const NODE_PORT_ROW_HEIGHT: f32 = 24.0;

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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub automation_size: Option<(f32, f32)>,
    pub x: f32,
    pub y: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Edge {
    pub from: u64,
    pub output: String,
    pub to: u64,
    pub input: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PortKind {
    KMAuto(&'static str),
    Flow,
    Process,
    Window,
    Base,
    Location,
    Value,
}

impl Node {
    pub fn width(&self) -> f32 {
        if let (NodeKind::KMAuto(_), Some((width, _))) = (&self.kind, self.automation_size)
            && width > 0.
        {
            return width.clamp(220., 720.);
        }
        node_width(&self.kind)
    }

    pub fn height(&self) -> f32 {
        let minimum = node_height(&self.kind);
        if let (NodeKind::KMAuto(_), Some((_, height))) = (&self.kind, self.automation_size) {
            return height.clamp(minimum, 1200.);
        }
        minimum
    }
}

impl PortKind {
    pub fn is_flow(self) -> bool {
        matches!(self, Self::Flow | Self::KMAuto("flow"))
    }

    pub fn accepts(self, output: Self) -> bool {
        self == output
            || (self.is_flow() && output.is_flow())
            || (self == Self::Base && matches!(output, Self::Process | Self::Location))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Port {
    pub name: Cow<'static, str>,
    pub label: &'static str,
    pub kind: PortKind,
}

impl Port {
    pub fn color(&self) -> u32 {
        if matches!(self.kind, PortKind::KMAuto("flow")) {
            crate::kmauto::ui::output_port_color(&self.name)
        } else {
            port_color(self.kind)
        }
    }
}

const FLOW_IN: Port = Port {
    name: Cow::Borrowed("flow"),
    label: "执行",
    kind: PortKind::Flow,
};
const FLOW_OUT: Port = Port {
    name: Cow::Borrowed("next"),
    label: "下一步",
    kind: PortKind::Flow,
};
const LOOP_OUTPUTS: [Port; 8] = [
    Port {
        name: Cow::Borrowed("next"),
        label: "输出 1",
        kind: PortKind::Flow,
    },
    Port {
        name: Cow::Borrowed("next_2"),
        label: "输出 2",
        kind: PortKind::Flow,
    },
    Port {
        name: Cow::Borrowed("next_3"),
        label: "输出 3",
        kind: PortKind::Flow,
    },
    Port {
        name: Cow::Borrowed("next_4"),
        label: "输出 4",
        kind: PortKind::Flow,
    },
    Port {
        name: Cow::Borrowed("next_5"),
        label: "输出 5",
        kind: PortKind::Flow,
    },
    Port {
        name: Cow::Borrowed("next_6"),
        label: "输出 6",
        kind: PortKind::Flow,
    },
    Port {
        name: Cow::Borrowed("next_7"),
        label: "输出 7",
        kind: PortKind::Flow,
    },
    Port {
        name: Cow::Borrowed("next_8"),
        label: "输出 8",
        kind: PortKind::Flow,
    },
];
const PROCESS_IN: Port = Port {
    name: Cow::Borrowed("process"),
    label: "进程",
    kind: PortKind::Process,
};
const HANDLE_IN: Port = Port {
    name: Cow::Borrowed("handle"),
    label: "句柄",
    kind: PortKind::Process,
};
const PROCESS_OUT: Port = Port {
    name: Cow::Borrowed("process"),
    label: "句柄",
    kind: PortKind::Process,
};
const PROCESS_OUTPUTS: [Port; 8] = [
    PROCESS_OUT,
    Port {
        name: Cow::Borrowed("process_2"),
        label: "句柄 2",
        kind: PortKind::Process,
    },
    Port {
        name: Cow::Borrowed("process_3"),
        label: "句柄 3",
        kind: PortKind::Process,
    },
    Port {
        name: Cow::Borrowed("process_4"),
        label: "句柄 4",
        kind: PortKind::Process,
    },
    Port {
        name: Cow::Borrowed("process_5"),
        label: "句柄 5",
        kind: PortKind::Process,
    },
    Port {
        name: Cow::Borrowed("process_6"),
        label: "句柄 6",
        kind: PortKind::Process,
    },
    Port {
        name: Cow::Borrowed("process_7"),
        label: "句柄 7",
        kind: PortKind::Process,
    },
    Port {
        name: Cow::Borrowed("process_8"),
        label: "句柄 8",
        kind: PortKind::Process,
    },
];
const BASE_IN: Port = Port {
    name: Cow::Borrowed("base"),
    label: "地址",
    kind: PortKind::Base,
};
const BASE_OUT: Port = Port {
    name: Cow::Borrowed("base"),
    label: "模块地址",
    kind: PortKind::Base,
};
const LOCATION: Port = Port {
    name: Cow::Borrowed("base"),
    label: "定位地址",
    kind: PortKind::Location,
};
const WINDOW_IN: Port = Port {
    name: Cow::Borrowed("window"),
    label: "窗口",
    kind: PortKind::Window,
};
const WINDOW_OUT: Port = Port {
    name: Cow::Borrowed("window"),
    label: "窗口信息",
    kind: PortKind::Window,
};
const VALUE_IN: Port = Port {
    name: Cow::Borrowed("value"),
    label: "数值",
    kind: PortKind::Value,
};
const VALUE_OUT: Port = Port {
    name: Cow::Borrowed("value"),
    label: "读取结果",
    kind: PortKind::Value,
};
const RESULT_IN: Port = Port {
    name: Cow::Borrowed("result"),
    label: "结果",
    kind: PortKind::Value,
};
const WORLD_IN: Port = Port {
    name: Cow::Borrowed("world"),
    label: "世界坐标",
    kind: PortKind::Value,
};
const CAMERA_IN: Port = Port {
    name: Cow::Borrowed("camera"),
    label: "自身坐标",
    kind: PortKind::Value,
};
const MATRIX_IN: Port = Port {
    name: Cow::Borrowed("matrix"),
    label: "相机矩阵",
    kind: PortKind::Value,
};
const MATRIX_OUT: Port = Port {
    name: Cow::Borrowed("matrix"),
    label: "相机矩阵",
    kind: PortKind::Value,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetFinderMode {
    #[default]
    #[serde(alias = "radius")]
    Trail,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BasePath {
    pub module: String,
    pub rva: usize,
    pub offsets: Vec<usize>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BaseFinderSettings {
    pub address: u64,
    pub max_depth: u8,
    pub max_offset: u32,
    pub process: String,
    pub paths: Arc<Vec<BasePath>>,
    pub cursor: usize,
    pub applied: Option<usize>,
}

impl Default for BaseFinderSettings {
    fn default() -> Self {
        Self {
            address: 0,
            max_depth: 3,
            max_offset: 0x400,
            process: String::new(),
            paths: Arc::default(),
            cursor: 0,
            applied: None,
        }
    }
}

impl BaseFinderSettings {
    pub fn applied_path(&self, process: &str) -> Result<&BasePath, String> {
        let path = self
            .applied
            .and_then(|index| self.paths.get(index))
            .ok_or("请先在找基址节点中采用一条路径")?;
        if !self.process.eq_ignore_ascii_case(process) {
            return Err(format!(
                "基址路径来自 {}，当前进程为 {process}",
                self.process
            ));
        }
        Ok(path)
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum NodeKind {
    #[serde(rename = "kmauto")]
    KMAuto(Box<km::NodeKind>),
    Start,
    Loop {
        #[serde(default = "default_output_count")]
        outputs: u32,
    },
    #[serde(alias = "loop_dispatch")]
    FlowDispatch {
        #[serde(default = "default_dispatch_outputs")]
        outputs: u32,
    },
    ResultDispatch {
        #[serde(default = "default_dispatch_outputs")]
        outputs: u32,
    },
    Constant {
        value_type: ValueType,
        value: String,
        #[serde(default = "default_read_count")]
        count: u32,
    },
    Process {
        name: String,
        #[serde(default = "default_output_count")]
        handle_outputs: u32,
    },
    HandleDispatch {
        #[serde(default = "default_dispatch_outputs")]
        outputs: u32,
    },
    Module {
        module: String,
    },
    BaseFinder {
        #[serde(flatten)]
        settings: BaseFinderSettings,
    },
    GameWindow,
    ReadMemory {
        address: u64,
        offsets: String,
        size: u32,
        value_type: ValueType,
        #[serde(default = "default_read_count")]
        count: u32,
    },
    WorldToScreen {
        width: f32,
        height: f32,
    },
    MatrixFinder {
        address: u64,
        offsets: String,
    },
    SelfFinder {
        address: u64,
        offsets: String,
    },
    TargetFinder {
        address: u64,
        offsets: String,
        #[serde(default)]
        mode: TargetFinderMode,
        radius: f32,
        #[serde(default = "default_target_center_range")]
        center_range: f32,
    },
    WriteMemory {
        address: u64,
        offsets: String,
        value_type: ValueType,
        value: String,
    },
    BoxOverlay {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        color: u32,
    },
    Crosshair {
        size: f32,
        color: u32,
    },
    FillRect {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        color: u32,
    },
    LineOverlay {
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        thickness: f32,
        color: u32,
    },
    CurveOverlay {
        points: String,
        thickness: f32,
        color: u32,
    },
    CircleOverlay {
        x: f32,
        y: f32,
        radius: f32,
        filled: bool,
        color: u32,
    },
    TextOverlay {
        x: f32,
        y: f32,
        size: f32,
        text: String,
        color: u32,
    },
    ImageOverlay {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        path: String,
        alpha: f32,
    },
    Group {
        title: String,
        width: f32,
        height: f32,
        color: u32,
    },
    Comment {
        text: String,
    },
}

fn default_read_count() -> u32 {
    1
}

fn default_target_center_range() -> f32 {
    50.0
}

fn default_output_count() -> u32 {
    1
}

fn default_dispatch_outputs() -> u32 {
    2
}

fn generated_flow_outputs(count: u32) -> Vec<Port> {
    (1..=count.max(1))
        .map(|index| Port {
            name: if index == 1 {
                Cow::Borrowed("next")
            } else {
                Cow::Owned(format!("next_{index}"))
            },
            label: "输出",
            kind: PortKind::Flow,
        })
        .collect()
}

fn generated_handle_outputs(count: u32) -> Vec<Port> {
    (1..=count.max(1))
        .map(|index| Port {
            name: if index == 1 {
                Cow::Borrowed("process")
            } else {
                Cow::Owned(format!("process_{index}"))
            },
            label: "句柄",
            kind: PortKind::Process,
        })
        .collect()
}

fn generated_result_outputs(count: u32) -> Vec<Port> {
    (1..=count.max(1))
        .map(|index| Port {
            name: if index == 1 {
                Cow::Borrowed("result")
            } else {
                Cow::Owned(format!("result_{index}"))
            },
            label: "结果",
            kind: PortKind::Value,
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ValueType {
    U8,
    U16,
    U32,
    U64,
    F32,
    F64,
    Bytes,
}

impl ValueType {
    pub const ALL: [Self; 7] = [
        Self::F32,
        Self::F64,
        Self::U8,
        Self::U16,
        Self::U32,
        Self::U64,
        Self::Bytes,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::U8 => "u8",
            Self::U16 => "u16",
            Self::U32 => "u32",
            Self::U64 => "u64",
            Self::F32 => "f32",
            Self::F64 => "f64",
            Self::Bytes => "bytes",
        }
    }

    pub fn preview(self, bytes: &[u8]) -> String {
        if self == Self::Bytes {
            if bytes.is_empty() {
                return "—".to_owned();
            }
            let mut text = bytes
                .iter()
                .take(4)
                .map(|byte| format!("{byte:02X}"))
                .collect::<Vec<_>>()
                .join(" ");
            if bytes.len() > 4 {
                text.push('…');
            }
            return text;
        }
        self.preview_at(bytes, 0)
    }

    pub fn element_size(self) -> usize {
        match self {
            Self::U8 | Self::Bytes => 1,
            Self::U16 => 2,
            Self::U32 | Self::F32 => 4,
            Self::U64 | Self::F64 => 8,
        }
    }

    pub fn preview_at(self, bytes: &[u8], index: usize) -> String {
        let size = self.element_size();
        let start = index.saturating_mul(size);
        let Some(bytes) = bytes.get(start..start.saturating_add(size)) else {
            return "—".to_owned();
        };
        match self {
            Self::U8 | Self::Bytes => bytes[0].to_string(),
            Self::U16 => u16::from_le_bytes([bytes[0], bytes[1]]).to_string(),
            Self::U32 => u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]).to_string(),
            Self::U64 => u64::from_le_bytes([
                bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
            ])
            .to_string(),
            Self::F32 => {
                let value = f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as f64;
                value
                    .is_finite()
                    .then(|| format_preview_number(value))
                    .unwrap_or_else(|| "—".to_owned())
            }
            Self::F64 => {
                let value = f64::from_le_bytes([
                    bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
                ]);
                value
                    .is_finite()
                    .then(|| format_preview_number(value))
                    .unwrap_or_else(|| "—".to_owned())
            }
        }
    }

    #[allow(dead_code)]
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "u8" | "byte" => Some(Self::U8),
            "u16" => Some(Self::U16),
            "u32" | "int" => Some(Self::U32),
            "u64" | "pointer" => Some(Self::U64),
            "f32" | "float" => Some(Self::F32),
            "f64" | "double" => Some(Self::F64),
            "bytes" | "raw" => Some(Self::Bytes),
            _ => None,
        }
    }
}

fn format_preview_number(value: f64) -> String {
    if value == 0.0 {
        return "0".to_owned();
    }
    let absolute = value.abs();
    if !(0.000001..1_000_000_000.0).contains(&absolute) {
        return format!("{value:.4e}");
    }
    let mut text = format!("{value:.6}");
    while text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    text
}

fn automation_port(name: &'static str, kind: Option<&'static str>) -> Port {
    let label = match name {
        "flow" => "执行",
        "next" => "下一步",
        "body" => "循环体",
        "done" => "完成",
        "image" => "图像",
        "movement" => "移动设置",
        "scene" => "画面",
        "boolean" => "布尔值",
        "condition" => "条件",
        "true" => "是",
        "false" => "否",
        "found" => "找到",
        "not_found" => "未找到",
        "a" => "A",
        "b" => "B",
        _ => name,
    };
    Port {
        name: Cow::Borrowed(name),
        label,
        kind: PortKind::KMAuto(kind.expect("automation port must declare a type")),
    }
}

impl NodeKind {
    pub fn title(&self) -> &'static str {
        match self {
            Self::KMAuto(node) => match **node {
                km::NodeKind::Start => "自动化开始",
                _ => node.title(),
            },
            Self::Start => "开始",
            Self::Loop { .. } => "循环",
            Self::FlowDispatch { .. } => "流程分发",
            Self::ResultDispatch { .. } => "结果分发",
            Self::Constant { .. } => "常量输出",
            Self::Process { .. } => "查找进程",
            Self::HandleDispatch { .. } => "句柄分发",
            Self::Module { .. } => "获取模块",
            Self::BaseFinder { .. } => "找基址",
            Self::GameWindow => "获取游戏窗口",
            Self::ReadMemory { .. } => "读取内存链",
            Self::WorldToScreen { .. } => "世界坐标转屏幕",
            Self::MatrixFinder { .. } => "相机矩阵查找",
            Self::SelfFinder { .. } => "找自身坐标",
            Self::TargetFinder { .. } => "找目标坐标",
            Self::WriteMemory { .. } => "写入内存链",
            Self::BoxOverlay { .. } => "绘制方框",
            Self::Crosshair { .. } => "绘制准星",
            Self::FillRect { .. } => "绘制矩形",
            Self::LineOverlay { .. } => "绘制线条",
            Self::CurveOverlay { .. } => "绘制曲线",
            Self::CircleOverlay { .. } => "绘制圆形",
            Self::TextOverlay { .. } => "绘制文字",
            Self::ImageOverlay { .. } => "绘制图片",
            Self::Group { .. } => "分组备注",
            Self::Comment { .. } => "注释",
        }
    }

    pub fn accent(&self) -> u32 {
        match self {
            Self::KMAuto(node) => node.accent(),
            Self::Start => 0x59C98E,
            Self::Loop { .. } => 0x52D6A3,
            Self::FlowDispatch { .. } => 0x38BDF8,
            Self::ResultDispatch { .. } => 0x7DD3FC,
            Self::Constant { .. } => 0x7EE0B5,
            Self::Process { .. } | Self::Module { .. } | Self::GameWindow => 0x6DA9F8,
            Self::HandleDispatch { .. } => 0xF59E0B,
            Self::ReadMemory { .. } => 0x34D4E5,
            Self::WorldToScreen { .. } => 0x5BD6C4,
            Self::MatrixFinder { .. } => 0xC084FC,
            Self::SelfFinder { .. } => 0x52D6A3,
            Self::BaseFinder { .. } => 0x34D4E5,
            Self::TargetFinder { .. } => 0xF6A65D,
            Self::WriteMemory { .. } => 0xE08EB5,
            Self::BoxOverlay { .. } | Self::FillRect { .. } => 0xE8C46A,
            Self::Crosshair { .. } => 0xE8D06A,
            Self::LineOverlay { .. } => 0xE8B65A,
            Self::CurveOverlay { .. } => 0xE8A85A,
            Self::CircleOverlay { .. } => 0xE8D06A,
            Self::TextOverlay { .. } => 0xE0A6FF,
            Self::ImageOverlay { .. } => 0x6AD1E8,
            Self::Group { .. } => 0x7E8CE0,
            Self::Comment { .. } => 0x919AAA,
        }
    }

    pub fn inputs(&self) -> Vec<Port> {
        match self {
            Self::KMAuto(node) => node
                .input_ports()
                .iter()
                .map(|&port| automation_port(port, node.input_port_type(port)))
                .collect(),
            Self::Start | Self::Constant { .. } | Self::Group { .. } | Self::Comment { .. } => {
                Vec::new()
            }
            Self::Loop { .. } | Self::FlowDispatch { .. } => vec![FLOW_IN],
            Self::ResultDispatch { .. } => vec![RESULT_IN],
            Self::Process { .. } => vec![FLOW_IN],
            Self::HandleDispatch { .. } => vec![HANDLE_IN],
            Self::Module { .. } | Self::BaseFinder { .. } => vec![FLOW_IN, PROCESS_IN],
            Self::GameWindow => vec![FLOW_IN, PROCESS_IN],
            Self::ReadMemory { .. } | Self::WriteMemory { .. } => {
                vec![FLOW_IN, HANDLE_IN, BASE_IN]
            }
            Self::WorldToScreen { .. } => vec![FLOW_IN, WORLD_IN, MATRIX_IN, WINDOW_IN],
            Self::MatrixFinder { .. } => vec![FLOW_IN, HANDLE_IN, CAMERA_IN, LOCATION],
            Self::SelfFinder { .. } => vec![FLOW_IN, HANDLE_IN, LOCATION],
            Self::TargetFinder { .. } => {
                vec![FLOW_IN, HANDLE_IN, CAMERA_IN, MATRIX_IN, LOCATION]
            }
            Self::BoxOverlay { .. } => vec![FLOW_IN, VALUE_IN],
            Self::Crosshair { .. } => vec![FLOW_IN],
            Self::FillRect { .. }
            | Self::LineOverlay { .. }
            | Self::CurveOverlay { .. }
            | Self::CircleOverlay { .. }
            | Self::TextOverlay { .. }
            | Self::ImageOverlay { .. } => vec![FLOW_IN],
        }
    }

    pub fn outputs(&self) -> Vec<Port> {
        match self {
            Self::KMAuto(node) => node
                .output_ports()
                .iter()
                .map(|&port| automation_port(port, node.output_port_type(port)))
                .collect(),
            Self::Start => vec![FLOW_OUT],
            Self::Constant { .. } => vec![VALUE_OUT],
            Self::Loop { outputs } => LOOP_OUTPUTS[..(*outputs).clamp(1, 8) as usize].to_vec(),
            Self::FlowDispatch { outputs } => generated_flow_outputs(*outputs),
            Self::ResultDispatch { outputs } => generated_result_outputs(*outputs),
            Self::Process { handle_outputs, .. } => {
                let count = (*handle_outputs).clamp(1, 8) as usize;
                let mut outputs = vec![FLOW_OUT];
                outputs.extend_from_slice(&PROCESS_OUTPUTS[..count]);
                outputs
            }
            Self::HandleDispatch { outputs } => generated_handle_outputs(*outputs),
            Self::Module { .. } => vec![FLOW_OUT, BASE_OUT],
            Self::BaseFinder { .. } => vec![FLOW_OUT, LOCATION],
            Self::GameWindow => vec![FLOW_OUT, WINDOW_OUT],
            Self::ReadMemory { .. } => vec![FLOW_OUT, VALUE_OUT],
            Self::WorldToScreen { .. } => vec![FLOW_OUT, VALUE_OUT],
            Self::MatrixFinder { .. } => vec![MATRIX_OUT],
            Self::SelfFinder { .. } => vec![VALUE_OUT],
            Self::TargetFinder { .. } => vec![VALUE_OUT],
            Self::WriteMemory { .. } => vec![FLOW_OUT],
            Self::BoxOverlay { .. }
            | Self::Crosshair { .. }
            | Self::Group { .. }
            | Self::Comment { .. } => Vec::new(),
            Self::FillRect { .. }
            | Self::LineOverlay { .. }
            | Self::CurveOverlay { .. }
            | Self::CircleOverlay { .. }
            | Self::TextOverlay { .. }
            | Self::ImageOverlay { .. } => Vec::new(),
        }
    }

    /// 绘制类节点（叠加层投影 / 运行循环需要求值）。
    pub fn is_overlay(&self) -> bool {
        matches!(
            self,
            Self::BoxOverlay { .. }
                | Self::Crosshair { .. }
                | Self::FillRect { .. }
                | Self::LineOverlay { .. }
                | Self::CurveOverlay { .. }
                | Self::CircleOverlay { .. }
                | Self::TextOverlay { .. }
                | Self::ImageOverlay { .. }
        )
    }

    pub fn property_text(&self) -> Option<String> {
        match self {
            Self::KMAuto(node) => node.property_text(),
            Self::Start
            | Self::Loop { .. }
            | Self::FlowDispatch { .. }
            | Self::ResultDispatch { .. }
            | Self::HandleDispatch { .. }
            | Self::GameWindow => None,
            Self::Constant {
                value_type,
                value,
                count,
            } => Some(format!("{} ; {count} ; {value}", value_type.label())),
            Self::Process { name, .. } => Some(name.clone()),
            Self::Module { module } => Some(module.clone()),
            Self::BaseFinder { settings } => Some(format!(
                "0x{:X} ; {} ; 0x{:X}",
                settings.address, settings.max_depth, settings.max_offset
            )),
            Self::ReadMemory {
                address,
                offsets,
                size,
                value_type,
                count: _,
            } => Some(format!(
                "0x{address:X} ; {offsets} ; {size} ; {}",
                value_type.label()
            )),
            Self::WorldToScreen { width, height } => Some(format!("{width:.0}, {height:.0}")),
            Self::MatrixFinder { address, offsets } | Self::SelfFinder { address, offsets } => {
                Some(format!("0x{address:X} ; {offsets}"))
            }
            Self::TargetFinder {
                address,
                offsets,
                mode,
                radius,
                center_range,
            } => Some(format!(
                "0x{address:X} ; {offsets} ; {} ; {radius:.1} ; {center_range:.1}",
                match mode {
                    TargetFinderMode::Trail => "trail",
                }
            )),
            Self::WriteMemory {
                address,
                offsets,
                value_type,
                value,
            } => Some(format!(
                "0x{address:X} ; {offsets} ; {} ; {value}",
                value_type.label()
            )),
            Self::BoxOverlay {
                x,
                y,
                width,
                height,
                color,
            } => Some(format!(
                "{x:.1}, {y:.1}, {width:.1}, {height:.1}, #{:06X}",
                color & 0xFF_FFFF
            )),
            Self::Crosshair { size, color } => {
                Some(format!("{size:.0}, #{:06X}", color & 0xFF_FFFF))
            }
            Self::FillRect {
                x,
                y,
                width,
                height,
                color,
            } => Some(format!(
                "{x:.1}, {y:.1}, {width:.1}, {height:.1}, {}",
                format_color(*color)
            )),
            Self::LineOverlay {
                x1,
                y1,
                x2,
                y2,
                thickness,
                color,
            } => Some(format!(
                "{x1:.1}, {y1:.1}, {x2:.1}, {y2:.1}, {thickness:.1}, {}",
                format_color(*color)
            )),
            Self::CurveOverlay {
                points,
                thickness,
                color,
            } => Some(format!(
                "{points} ; {thickness:.1} ; {}",
                format_color(*color)
            )),
            Self::CircleOverlay {
                x,
                y,
                radius,
                filled,
                color,
            } => Some(format!(
                "{x:.1}, {y:.1}, {radius:.1}, {}, {}",
                if *filled { 1 } else { 0 },
                format_color(*color)
            )),
            Self::TextOverlay {
                x,
                y,
                size,
                text,
                color,
            } => Some(format!(
                "{x:.1}, {y:.1}, {size:.0}, {text}, {}",
                format_color(*color)
            )),
            Self::ImageOverlay {
                x,
                y,
                width,
                height,
                path,
                alpha,
            } => Some(format!(
                "{x:.1}, {y:.1}, {width:.1}, {height:.1}, {path}, {alpha:.0}"
            )),
            Self::Group { title, .. } => Some(title.clone()),
            Self::Comment { text } => Some(text.clone()),
        }
    }

    pub fn property_hint(&self) -> &'static str {
        match self {
            Self::KMAuto(node) => node.property_hint(),
            Self::Start => "流程入口",
            Self::Loop { .. } => "持续循环执行后续节点",
            Self::FlowDispatch { .. } => "依次连接多个执行输出",
            Self::ResultDispatch { .. } => "把输入结果分发到多个结果输出",
            Self::Constant { .. } => "类型 ; 数量 ; 逗号分隔的固定值",
            Self::Process { .. } => "进程名，例如 cstrike_win64.exe",
            Self::HandleDispatch { .. } => "把输入句柄分发到多个输出",
            Self::Module { .. } => "模块名，例如 server.dll",
            Self::BaseFinder { .. } => "当前地址 ; 最大层数 ; 每层最大偏移",
            Self::GameWindow => "读取进程客户区在桌面上的位置和尺寸",
            Self::ReadMemory { .. } => "地址 ; 偏移链 ; 字节数 ; 类型",
            Self::WorldToScreen { .. } => "方框像素宽, 方框像素高",
            Self::MatrixFinder { .. } => "可编辑的矩阵地址、偏移链和读取结果",
            Self::SelfFinder { .. } => "未知单浮点初筛后按 Z 变化过滤，再分半锁定确认自身 XYZ",
            Self::TargetFinder { .. } => "自身坐标范围初筛后，以轨迹中心范围筛选目标 XYZ",
            Self::WriteMemory { .. } => "地址 ; 偏移链 ; 类型 ; 写入值",
            Self::BoxOverlay { .. } => "X, Y, 宽, 高, 颜色（百分比）",
            Self::Crosshair { .. } => "尺寸, 颜色",
            Self::FillRect { .. } => "X, Y, 宽, 高, 颜色（百分比）",
            Self::LineOverlay { .. } => "X1, Y1, X2, Y2, 粗细, 颜色（百分比）",
            Self::CurveOverlay { .. } => "点串(如 10,20;50,60;90,20) ; 粗细 ; 颜色",
            Self::CircleOverlay { .. } => "X, Y, 半径（屏幕高度%）, 实心(1/0), 颜色",
            Self::TextOverlay { .. } => "X, Y, 字号, 文字, 颜色",
            Self::ImageOverlay { .. } => "X, Y, 宽, 高, 图片路径, 透明度(0-100)",
            Self::Group { .. } => "分组标题 ; 宽 ; 高 ; 颜色",
            Self::Comment { .. } => "说明文字",
        }
    }

    #[allow(dead_code)]
    pub fn summary(&self) -> String {
        match self {
            Self::KMAuto(node) => node.summary(),
            Self::Start => "流程入口".to_owned(),
            Self::Loop { outputs } => format!("持续循环 · {outputs} 个输出"),
            Self::FlowDispatch { outputs } => format!("流程分发 · {outputs} 个输出"),
            Self::ResultDispatch { outputs } => format!("结果分发 · {outputs} 个输出"),
            Self::Constant {
                value_type,
                value,
                count,
            } => format!("{} × {count}  {value}", value_type.label()),
            Self::Process { name, .. } => name.clone(),
            Self::HandleDispatch { outputs } => format!("句柄分发 · {outputs} 个输出"),
            Self::Module { module } => module.clone(),
            Self::BaseFinder { settings } => {
                format!("0x{:X} · {} 条路径", settings.address, settings.paths.len())
            }
            Self::GameWindow => "游戏客户区".to_owned(),
            Self::ReadMemory {
                address,
                offsets,
                size,
                value_type,
                count: _,
            } => format!(
                "0x{address:X}  [{offsets}]  {size}B  {}",
                value_type.label()
            ),
            Self::WorldToScreen { width, height } => format!("{width:.0}px × {height:.0}px"),
            Self::MatrixFinder { address, offsets } | Self::SelfFinder { address, offsets } => {
                if *address == 0 {
                    "尚未查找".to_owned()
                } else {
                    format!("0x{address:X} [{offsets}]")
                }
            }
            Self::TargetFinder {
                address,
                offsets,
                mode,
                center_range,
                ..
            } => format!(
                "{} · 中心 ±{center_range:.1} · 0x{address:X} [{offsets}]",
                match mode {
                    TargetFinderMode::Trail => "轨迹围圈",
                }
            ),
            Self::WriteMemory {
                address,
                offsets,
                value_type,
                value,
            } => format!(
                "0x{address:X}  [{offsets}]  {} = {value}",
                value_type.label()
            ),
            Self::BoxOverlay {
                x,
                y,
                width,
                height,
                ..
            } => format!("{x:.0}%  {y:.0}%  {width:.0}% × {height:.0}%"),
            Self::Crosshair { size, .. } => format!("{size:.0}px"),
            Self::FillRect {
                x,
                y,
                width,
                height,
                ..
            } => format!("{x:.0}%  {y:.0}%  {width:.0}% × {height:.0}%"),
            Self::LineOverlay { x1, y1, x2, y2, .. } => {
                format!("({x1:.0}%,{y1:.0}%) → ({x2:.0}%,{y2:.0}%)")
            }
            Self::CurveOverlay { points, .. } => format!(
                "{} 个点",
                points
                    .split(';')
                    .filter(|part| !part.trim().is_empty())
                    .count()
            ),
            Self::CircleOverlay {
                x,
                y,
                radius,
                filled,
                ..
            } => format!(
                "{x:.0}%, {y:.0}% · 半径 {radius:.0}% {}",
                if *filled { "实心" } else { "空心" }
            ),
            Self::TextOverlay { size, text, .. } => {
                let label = text.lines().next().unwrap_or_default().trim();
                if label.is_empty() {
                    format!("{size:.0}px")
                } else {
                    format!("{size:.0}px  {label}")
                }
            }
            Self::ImageOverlay { path, alpha, .. } => {
                let name = path
                    .rsplit(['\\', '/'])
                    .next()
                    .filter(|name| !name.trim().is_empty())
                    .unwrap_or("未指定图片");
                format!("{name}  {alpha:.0}%")
            }
            Self::Group {
                title,
                width,
                height,
                ..
            } => format!("{title} · {width:.0} × {height:.0}"),
            Self::Comment { text } => text.lines().next().unwrap_or_default().to_owned(),
        }
    }

    #[allow(dead_code)]
    pub fn apply_property(&mut self, text: &str) -> bool {
        match self {
            Self::KMAuto(_) => false,
            Self::Start
            | Self::Loop { .. }
            | Self::FlowDispatch { .. }
            | Self::ResultDispatch { .. }
            | Self::HandleDispatch { .. }
            | Self::GameWindow => false,
            Self::Constant {
                value_type,
                value,
                count,
            } => {
                let parts = split_property(text, 3);
                let Some(parts) = parts else {
                    return false;
                };
                let Some(next_type) = ValueType::parse(parts[0]) else {
                    return false;
                };
                let Ok(next_count) = parts[1].trim().parse::<u32>() else {
                    return false;
                };
                *value_type = next_type;
                *count = next_count.clamp(1, 16);
                *value = parts[2].trim().to_owned();
                true
            }
            Self::Process {
                name,
                handle_outputs,
            } => {
                *name = text.trim().to_owned();
                *handle_outputs = (*handle_outputs).clamp(1, 8);
                true
            }
            Self::Module { module } => {
                *module = text.trim().to_owned();
                true
            }
            Self::BaseFinder { settings } => {
                let Some(parts) = split_property(text, 3) else {
                    return false;
                };
                let (Some(address), Ok(depth @ 1..=6), Some(offset @ 0..=0x10000)) = (
                    parse_address(parts[0]),
                    parts[1].trim().parse::<u8>(),
                    parse_address(parts[2]),
                ) else {
                    return false;
                };
                settings.address = address;
                settings.max_depth = depth;
                settings.max_offset = offset as u32;
                true
            }
            Self::ReadMemory {
                address,
                offsets,
                size,
                value_type,
                count: _,
            } => {
                let parts = split_property(text, 4);
                let Some(parts) = parts else {
                    return false;
                };
                let Some(next_address) = parse_address(parts[0]) else {
                    return false;
                };
                let Ok(next_size) = parts[2].trim().parse::<u32>() else {
                    return false;
                };
                let Some(next_type) = ValueType::parse(parts[3]) else {
                    return false;
                };
                if next_size == 0 || next_size > 4096 {
                    return false;
                }
                *address = next_address;
                *offsets = parts[1].trim().to_owned();
                *size = next_size;
                *value_type = next_type;
                true
            }
            Self::WorldToScreen { width, height } => {
                let parts = text.split(',').map(str::trim).collect::<Vec<_>>();
                if parts.len() != 2 {
                    return false;
                }
                let Some(values) = parse_f32_list(&parts) else {
                    return false;
                };
                *width = values[0].clamp(1.0, 500.0);
                *height = values[1].clamp(1.0, 500.0);
                true
            }
            Self::MatrixFinder { address, offsets } | Self::SelfFinder { address, offsets } => {
                let parts = text.split(';').map(str::trim).collect::<Vec<_>>();
                if parts.len() != 2 {
                    return false;
                }
                let Some(next_address) = parse_address(parts[0]) else {
                    return false;
                };
                *address = next_address;
                *offsets = parts[1].to_owned();
                true
            }
            Self::TargetFinder {
                address,
                offsets,
                mode,
                radius,
                center_range,
            } => {
                let parts = text.split(';').map(str::trim).collect::<Vec<_>>();
                if !matches!(parts.len(), 4 | 5) {
                    return false;
                }
                let Some(next_address) = parse_address(parts[0]) else {
                    return false;
                };
                let Ok(next_radius) = parts[3].parse::<f32>() else {
                    return false;
                };
                if !next_radius.is_finite() {
                    return false;
                }
                let next_center_range = if parts.len() == 5 {
                    let Ok(value) = parts[4].parse::<f32>() else {
                        return false;
                    };
                    if !value.is_finite() {
                        return false;
                    }
                    value.clamp(0.5, 10_000.0)
                } else {
                    *center_range
                };
                *address = next_address;
                *offsets = parts[1].to_owned();
                *mode = TargetFinderMode::Trail;
                *radius = next_radius.clamp(0.5, 10_000.0);
                *center_range = next_center_range;
                true
            }
            Self::WriteMemory {
                address,
                offsets,
                value_type,
                value,
            } => {
                let parts = split_property(text, 4);
                let Some(parts) = parts else {
                    return false;
                };
                let Some(next_address) = parse_address(parts[0]) else {
                    return false;
                };
                let Some(next_type) = ValueType::parse(parts[2]) else {
                    return false;
                };
                *address = next_address;
                *offsets = parts[1].trim().to_owned();
                *value_type = next_type;
                *value = parts[3].trim().to_owned();
                true
            }
            Self::BoxOverlay {
                x,
                y,
                width,
                height,
                color,
            } => {
                let parts = text.split(',').map(str::trim).collect::<Vec<_>>();
                if parts.len() != 5 {
                    return false;
                }
                let values = parts[0..4]
                    .iter()
                    .map(|part| part.parse::<f32>())
                    .collect::<Result<Vec<_>, _>>();
                let Ok(values) = values else {
                    return false;
                };
                let Some(next_color) = parse_color(parts[4]) else {
                    return false;
                };
                *x = values[0].clamp(0.0, 100.0);
                *y = values[1].clamp(0.0, 100.0);
                *width = values[2].clamp(0.1, 100.0);
                *height = values[3].clamp(0.1, 100.0);
                *color = next_color;
                true
            }
            Self::Crosshair { size, color } => {
                let parts = text.split(',').map(str::trim).collect::<Vec<_>>();
                if parts.len() != 2 {
                    return false;
                }
                let Ok(next_size) = parts[0].parse::<f32>() else {
                    return false;
                };
                let Some(next_color) = parse_color(parts[1]) else {
                    return false;
                };
                *size = next_size.clamp(2.0, 400.0);
                *color = next_color;
                true
            }
            Self::FillRect {
                x,
                y,
                width,
                height,
                color,
            } => {
                let parts = text.split(',').map(str::trim).collect::<Vec<_>>();
                if parts.len() != 5 {
                    return false;
                }
                let Some(values) = parse_f32_list(&parts[0..4]) else {
                    return false;
                };
                let Some(next_color) = parse_overlay_color(parts[4]) else {
                    return false;
                };
                *x = values[0].clamp(0.0, 100.0);
                *y = values[1].clamp(0.0, 100.0);
                *width = values[2].clamp(0.1, 100.0);
                *height = values[3].clamp(0.1, 100.0);
                *color = next_color;
                true
            }
            Self::LineOverlay {
                x1,
                y1,
                x2,
                y2,
                thickness,
                color,
            } => {
                let parts = text.split(',').map(str::trim).collect::<Vec<_>>();
                if parts.len() != 6 {
                    return false;
                }
                let Some(values) = parse_f32_list(&parts[0..5]) else {
                    return false;
                };
                let Some(next_color) = parse_overlay_color(parts[5]) else {
                    return false;
                };
                *x1 = values[0].clamp(0.0, 100.0);
                *y1 = values[1].clamp(0.0, 100.0);
                *x2 = values[2].clamp(0.0, 100.0);
                *y2 = values[3].clamp(0.0, 100.0);
                *thickness = values[4].clamp(0.5, 64.0);
                *color = next_color;
                true
            }
            Self::CurveOverlay {
                points,
                thickness,
                color,
            } => {
                let mut parts = text.split(';').map(str::trim).collect::<Vec<_>>();
                if parts.len() < 3 {
                    return false;
                }
                let Some(next_color) = parse_overlay_color(parts.pop().unwrap_or_default()) else {
                    return false;
                };
                let Ok(next_thickness) = parts.pop().unwrap_or_default().parse::<f32>() else {
                    return false;
                };
                let next_points = parts.join(";");
                if crate::overlay::parse_curve_points(&next_points).is_err() {
                    return false;
                }
                *points = next_points;
                *thickness = next_thickness.clamp(0.5, 64.0);
                *color = next_color;
                true
            }
            Self::CircleOverlay {
                x,
                y,
                radius,
                filled,
                color,
            } => {
                let parts = text.split(',').map(str::trim).collect::<Vec<_>>();
                if parts.len() != 5 {
                    return false;
                }
                let Some(values) = parse_f32_list(&parts[0..3]) else {
                    return false;
                };
                let Some(next_filled) = parse_bool_property(parts[3]) else {
                    return false;
                };
                let Some(next_color) = parse_overlay_color(parts[4]) else {
                    return false;
                };
                *x = values[0].clamp(0.0, 100.0);
                *y = values[1].clamp(0.0, 100.0);
                *radius = values[2].clamp(0.5, 100.0);
                *filled = next_filled;
                *color = next_color;
                true
            }
            Self::TextOverlay {
                x,
                y,
                size,
                text: label,
                color,
            } => {
                let parts = text.split(',').collect::<Vec<_>>();
                if parts.len() < 5 {
                    return false;
                }
                let Some(values) = parse_f32_list(&parts[0..3]) else {
                    return false;
                };
                let Some(next_color) = parse_overlay_color(parts[parts.len() - 1]) else {
                    return false;
                };
                *x = values[0].clamp(0.0, 100.0);
                *y = values[1].clamp(0.0, 100.0);
                *size = values[2].clamp(6.0, 256.0);
                *label = parts[3..parts.len() - 1].join(",").trim().to_owned();
                *color = next_color;
                true
            }
            Self::ImageOverlay {
                x,
                y,
                width,
                height,
                path,
                alpha,
            } => {
                let parts = text.split(',').collect::<Vec<_>>();
                if parts.len() < 6 {
                    return false;
                }
                let Some(values) = parse_f32_list(&parts[0..4]) else {
                    return false;
                };
                let Ok(next_alpha) = parts[parts.len() - 1].trim().parse::<f32>() else {
                    return false;
                };
                if !next_alpha.is_finite() {
                    return false;
                }
                *x = values[0].clamp(0.0, 100.0);
                *y = values[1].clamp(0.0, 100.0);
                *width = values[2].clamp(0.1, 100.0);
                *height = values[3].clamp(0.1, 100.0);
                *path = parts[4..parts.len() - 1].join(",").trim().to_owned();
                *alpha = next_alpha.clamp(0.0, 100.0);
                true
            }
            Self::Group {
                title,
                width,
                height,
                color,
            } => {
                let parts = text.split(';').map(str::trim).collect::<Vec<_>>();
                if parts.len() != 4 {
                    return false;
                }
                let Ok(next_width) = parts[1].parse::<f32>() else {
                    return false;
                };
                let Ok(next_height) = parts[2].parse::<f32>() else {
                    return false;
                };
                let Some(next_color) = parse_overlay_color(parts[3]) else {
                    return false;
                };
                *title = parts[0].to_owned();
                *width = next_width.clamp(280.0, 3000.0);
                *height = next_height.clamp(180.0, 3000.0);
                *color = next_color;
                true
            }
            Self::Comment { text: comment } => {
                *comment = text.to_owned();
                true
            }
        }
    }
}

#[allow(dead_code)]
fn split_property(text: &str, count: usize) -> Option<Vec<&str>> {
    let parts = text.split(';').map(str::trim).collect::<Vec<_>>();
    (parts.len() == count).then_some(parts)
}

#[allow(dead_code)]
fn parse_address(value: &str) -> Option<u64> {
    let value = value.trim();
    if let Some(hex) = value
        .strip_prefix("0x")
        .or_else(|| value.strip_prefix("0X"))
    {
        u64::from_str_radix(hex, 16).ok()
    } else {
        value.parse().ok()
    }
}

#[allow(dead_code)]
fn parse_color(value: &str) -> Option<u32> {
    let value = value.trim().trim_start_matches('#');
    u32::from_str_radix(value, 16)
        .ok()
        .filter(|color| *color <= 0xFF_FFFF)
}

/// 叠加层颜色统一按 `0xAARRGGBB` 存储；高字节为 0 视为不透明，兼容旧文件。
pub fn color_alpha(color: u32) -> f32 {
    let alpha = (color >> 24) & 0xFF;
    if alpha == 0 {
        1.0
    } else {
        alpha as f32 / 255.0
    }
}

/// 把 `0xAARRGGBB` 换算成 `gpui::rgba` 使用的 `0xRRGGBBAA`。
pub fn color_to_rgba(color: u32) -> u32 {
    let alpha = (color_alpha(color) * 255.0).round() as u32;
    ((color & 0xFF_FFFF) << 8) | alpha
}

/// 颜色文本：alpha 为 0（不透明旧格式）时按 6 位显示，否则按 8 位显示。
fn format_color(color: u32) -> String {
    if color >> 24 == 0 {
        format!("#{:06X}", color & 0xFF_FFFF)
    } else {
        format!("#{color:08X}")
    }
}

/// 解析 `#RRGGBB` 或 `#AARRGGBB`（`#` 可省略）。
fn parse_overlay_color(value: &str) -> Option<u32> {
    let value = value.trim();
    let value = value
        .strip_prefix('#')
        .or_else(|| value.strip_prefix("0x"))
        .or_else(|| value.strip_prefix("0X"))
        .unwrap_or(value)
        .trim();
    if value.is_empty() || value.len() > 8 {
        return None;
    }
    u32::from_str_radix(value, 16).ok()
}

fn parse_f32_list(parts: &[&str]) -> Option<Vec<f32>> {
    parts
        .iter()
        .map(|part| part.trim().parse::<f32>().ok())
        .map(|value| value.filter(|value| value.is_finite()))
        .collect()
}

fn parse_bool_property(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" | "实心" | "是" => Some(true),
        "0" | "false" | "no" | "off" | "空心" | "否" => Some(false),
        _ => None,
    }
}

impl Graph {
    pub fn compatible_input(&self, output: PortKind, id: u64) -> Option<String> {
        self.node(id)?
            .kind
            .inputs()
            .into_iter()
            .find(|port| {
                port.kind.accepts(output)
                    && (port.kind.is_flow()
                        || !self
                            .edges
                            .iter()
                            .any(|e| e.to == id && e.input == port.name))
            })
            .map(|port| port.name.into_owned())
    }

    pub fn automation_cycle(&self, from: u64, to: u64) -> bool {
        let mut stack = vec![from];
        let mut visited = HashSet::new();
        while let Some(id) = stack.pop() {
            if id == to {
                return true;
            }
            if visited.insert(id) {
                stack.extend(
                    self.edges
                        .iter()
                        .filter(|e| e.to == id && e.input != "flow")
                        .map(|e| e.from),
                );
            }
        }
        false
    }

    pub fn from_kmauto(source: km::Graph) -> Result<Self, String> {
        source.validate()?;
        let mut graph = Self {
            format_version: GRAPH_FORMAT_VERSION,
            name: source.name,
            next_id: source.next_id,
            nodes: source
                .nodes
                .into_iter()
                .map(|n| Node {
                    id: n.id,
                    automation_size: (n.width > 0. || n.height > 0.).then_some((n.width, n.height)),
                    x: n.x,
                    y: n.y,
                    kind: NodeKind::KMAuto(Box::new(n.kind)),
                })
                .collect(),
            edges: source
                .edges
                .into_iter()
                .map(|e| Edge {
                    from: e.from,
                    to: e.to,
                    input: e.input,
                    output: e.output,
                })
                .collect(),
        };
        let max_id = graph.nodes.iter().map(|node| node.id).max().unwrap_or(0);
        graph.next_id = graph
            .next_id
            .max(max_id.checked_add(1).ok_or("节点编号已耗尽")?);
        graph.validate()?;
        Ok(graph)
    }

    // Keep original IDs so progress and errors map directly onto the shared canvas.
    pub fn kmauto_graph(&self) -> Option<km::Graph> {
        let nodes = self
            .nodes
            .iter()
            .filter_map(|node| {
                let NodeKind::KMAuto(kind) = &node.kind else {
                    return None;
                };
                Some(km::Node {
                    id: node.id,
                    x: node.x,
                    y: node.y,
                    width: node.automation_size.map_or(0., |size| size.0),
                    height: node.automation_size.map_or(0., |size| size.1),
                    kind: (**kind).clone(),
                })
            })
            .collect::<Vec<_>>();
        if nodes.is_empty() {
            return None;
        }
        let ids = nodes.iter().map(|node| node.id).collect::<HashSet<_>>();
        Some(km::Graph {
            format_version: km::FLOW_FORMAT_VERSION,
            next_id: self.next_id,
            name: self.name.clone(),
            nodes,
            edges: self
                .edges
                .iter()
                .filter(|edge| ids.contains(&edge.from) && ids.contains(&edge.to))
                .map(|e| km::Edge {
                    from: e.from,
                    to: e.to,
                    input: e.input.clone(),
                    output: e.output.clone(),
                })
                .collect(),
        })
    }

    pub fn new() -> Self {
        Self {
            format_version: GRAPH_FORMAT_VERSION,
            name: "未命名流程".to_owned(),
            nodes: vec![Node {
                automation_size: None,
                id: 1,
                kind: NodeKind::Start,
                x: 80.0,
                y: 220.0,
            }],
            edges: Vec::new(),
            next_id: 2,
        }
    }

    pub fn demo() -> Self {
        let mut graph = Self {
            format_version: GRAPH_FORMAT_VERSION,
            name: "透视流程".to_owned(),
            nodes: vec![
                Node {
                    automation_size: None,
                    id: 1,
                    kind: NodeKind::Start,
                    x: 40.0,
                    y: 220.0,
                },
                Node {
                    automation_size: None,
                    id: 2,
                    kind: NodeKind::Process {
                        name: "cstrike_win64.exe".to_owned(),
                        handle_outputs: 1,
                    },
                    x: 340.0,
                    y: 180.0,
                },
                Node {
                    automation_size: None,
                    id: 3,
                    kind: NodeKind::Module {
                        module: "server.dll".to_owned(),
                    },
                    x: 650.0,
                    y: 150.0,
                },
                Node {
                    automation_size: None,
                    id: 4,
                    kind: NodeKind::ReadMemory {
                        address: 0x0070A478,
                        offsets: "0x164, 0x220".to_owned(),
                        size: 12,
                        value_type: ValueType::F32,
                        count: 1,
                    },
                    x: 960.0,
                    y: 145.0,
                },
                Node {
                    automation_size: None,
                    id: 5,
                    kind: NodeKind::BoxOverlay {
                        x: 42.0,
                        y: 24.0,
                        width: 16.0,
                        height: 44.0,
                        color: 0x78B5FF,
                    },
                    x: 1270.0,
                    y: 90.0,
                },
                Node {
                    automation_size: None,
                    id: 6,
                    kind: NodeKind::Crosshair {
                        size: 18.0,
                        color: 0x59C98E,
                    },
                    x: 1270.0,
                    y: 530.0,
                },
                Node {
                    automation_size: None,
                    id: 7,
                    kind: NodeKind::Comment {
                        text: "流程、内存读取与叠加层都由节点图驱动。".to_owned(),
                    },
                    x: 330.0,
                    y: 500.0,
                },
            ],
            edges: vec![
                Edge {
                    from: 1,
                    output: "next".to_owned(),
                    to: 2,
                    input: "flow".to_owned(),
                },
                Edge {
                    from: 2,
                    output: "next".to_owned(),
                    to: 3,
                    input: "flow".to_owned(),
                },
                Edge {
                    from: 2,
                    output: "process".to_owned(),
                    to: 3,
                    input: "process".to_owned(),
                },
                Edge {
                    from: 3,
                    output: "next".to_owned(),
                    to: 4,
                    input: "flow".to_owned(),
                },
                Edge {
                    from: 3,
                    output: "base".to_owned(),
                    to: 4,
                    input: "base".to_owned(),
                },
                Edge {
                    from: 4,
                    output: "next".to_owned(),
                    to: 6,
                    input: "flow".to_owned(),
                },
                Edge {
                    from: 4,
                    output: "value".to_owned(),
                    to: 5,
                    input: "value".to_owned(),
                },
            ],
            next_id: 8,
        };
        graph.edges.push(Edge {
            from: 4,
            output: "next".to_owned(),
            to: 5,
            input: "flow".to_owned(),
        });
        graph
    }

    pub fn node(&self, id: u64) -> Option<&Node> {
        self.nodes.iter().find(|node| node.id == id)
    }

    pub fn node_mut(&mut self, id: u64) -> Option<&mut Node> {
        self.nodes.iter_mut().find(|node| node.id == id)
    }

    pub fn add_node(&mut self, kind: NodeKind, x: f32, y: f32) -> u64 {
        let id = self
            .next_id
            .max(self.nodes.iter().map(|node| node.id).max().unwrap_or(0) + 1);
        self.next_id = id + 1;
        self.nodes.push(Node {
            id,
            kind,
            x,
            y,
            automation_size: None,
        });
        id
    }

    pub fn remove_node(&mut self, id: u64) -> bool {
        if self.node(id).is_none() {
            return false;
        }
        self.nodes.retain(|node| node.id != id);
        self.edges.retain(|edge| edge.from != id && edge.to != id);
        true
    }

    pub fn locator_for(&self, id: u64) -> Option<&BaseFinderSettings> {
        let edge = self
            .edges
            .iter()
            .find(|edge| edge.to == id && edge.input == "base")?;
        match &self.node(edge.from)?.kind {
            NodeKind::BaseFinder { settings } => Some(settings),
            _ => None,
        }
    }

    pub fn process_name(&self, id: u64) -> Option<&str> {
        match &self.node(self.process_source(id)?)?.kind {
            NodeKind::Process { name, .. } => Some(name),
            _ => None,
        }
    }

    pub fn process_source(&self, mut id: u64) -> Option<u64> {
        for _ in 0..self.nodes.len() {
            if matches!(self.node(id)?.kind, NodeKind::Process { .. }) {
                return Some(id);
            }
            id = self
                .edges
                .iter()
                .filter(|e| e.to == id)
                .filter(|e| matches!(e.input.as_str(), "process" | "handle" | "base"))
                .max_by_key(|e| match e.input.as_str() {
                    "base"
                        if matches!(
                            self.node(e.from).map(|n| &n.kind),
                            Some(NodeKind::BaseFinder { .. })
                        ) =>
                    {
                        2
                    }
                    "handle" => 1,
                    _ => 0,
                })?
                .from;
        }
        None
    }

    pub fn validate(&self) -> Result<(), String> {
        let mut ids = HashSet::with_capacity(self.nodes.len());
        for node in &self.nodes {
            if !ids.insert(node.id) {
                return Err(format!("节点 ID 重复：{}", node.id));
            }
            if !node.x.is_finite() || !node.y.is_finite() {
                return Err(format!("节点 {} 的位置无效", node.id));
            }
        }
        for edge in &self.edges {
            let from = self
                .node(edge.from)
                .ok_or_else(|| format!("连线源节点 {} 不存在", edge.from))?;
            let to = self
                .node(edge.to)
                .ok_or_else(|| format!("连线目标节点 {} 不存在", edge.to))?;
            let output = from
                .kind
                .outputs()
                .into_iter()
                .find(|port| port.name.as_ref() == edge.output)
                .ok_or_else(|| format!("节点 {} 没有输出端口 {}", edge.from, edge.output))?;
            let input = to
                .kind
                .inputs()
                .into_iter()
                .find(|port| port.name.as_ref() == edge.input)
                .ok_or_else(|| format!("节点 {} 没有输入端口 {}", edge.to, edge.input))?;
            if !input.kind.accepts(output.kind) {
                return Err(format!(
                    "端口类型不匹配：{}.{} → {}.{}",
                    edge.from, edge.output, edge.to, edge.input
                ));
            }
        }
        Ok(())
    }
}

pub fn node_height(kind: &NodeKind) -> f32 {
    if let NodeKind::Group { height, .. } = kind {
        return height.clamp(180.0, 3000.0);
    }
    let rows = kind.inputs().len().max(kind.outputs().len());
    node_base_height(kind) + NODE_DIVIDER_HEIGHT + NODE_PORT_ROW_HEIGHT * rows as f32
}

pub fn node_width(kind: &NodeKind) -> f32 {
    if let NodeKind::Group { width, .. } = kind {
        width.clamp(280.0, 3000.0)
    } else {
        NODE_WIDTH
    }
}

fn node_base_height(kind: &NodeKind) -> f32 {
    match kind {
        NodeKind::KMAuto(kind) => match kind.as_ref() {
            km::NodeKind::FindImage { .. } => 446.,
            km::NodeKind::ImageEdit { .. } => 298.,
            km::NodeKind::ImageInput { .. } | km::NodeKind::ImageResize { .. } => 280.,
            km::NodeKind::MoveMouseSmooth { .. }
            | km::NodeKind::MoveMouseBezier { .. }
            | km::NodeKind::DragMouse { .. } => 258.,
            km::NodeKind::ImageMorphology { .. } => 286.,
            other => crate::kmauto::ui::node_base_height(other),
        },
        NodeKind::Start => 132.0,
        NodeKind::Loop { .. } => 160.0,
        NodeKind::FlowDispatch { .. }
        | NodeKind::ResultDispatch { .. }
        | NodeKind::HandleDispatch { .. } => 180.0,
        NodeKind::Constant { .. } => 280.0,
        NodeKind::Comment { .. } => 180.0,
        NodeKind::Process { .. } | NodeKind::Module { .. } | NodeKind::GameWindow => 200.0,
        NodeKind::ReadMemory { count, .. } => {
            if *count <= 4 {
                360.0
            } else {
                420.0
            }
        }
        NodeKind::WorldToScreen { .. } => 230.0,
        NodeKind::MatrixFinder { .. } => 440.0,
        NodeKind::SelfFinder { .. } => 420.0,
        NodeKind::BaseFinder { .. } => 432.0,
        NodeKind::TargetFinder { .. } => 420.0,
        NodeKind::WriteMemory { .. } => 280.0,
        NodeKind::BoxOverlay { .. } => 300.0,
        NodeKind::Crosshair { .. } => 230.0,
        NodeKind::FillRect { .. } => 300.0,
        NodeKind::LineOverlay { .. } => 380.0,
        NodeKind::CurveOverlay { .. } => 340.0,
        NodeKind::CircleOverlay { .. } => 340.0,
        NodeKind::TextOverlay { .. } => 340.0,
        NodeKind::ImageOverlay { .. } => 360.0,
        NodeKind::Group { .. } => 0.0,
    }
}

pub fn port_color(kind: PortKind) -> u32 {
    match kind {
        PortKind::KMAuto("flow") => 0x4C9AFF,
        PortKind::KMAuto("image") => 0xF06CC8,
        PortKind::KMAuto("boolean") => 0x4FD17A,
        PortKind::KMAuto("movement") => 0xFF8A3D,
        PortKind::KMAuto(_) => 0xBE95FF,
        PortKind::Flow => 0x4C9AFF,
        PortKind::Process => 0xFF8A3D,
        PortKind::Window => 0x4FD1A5,
        PortKind::Base | PortKind::Location => 0x34D4E5,
        PortKind::Value => 0xA970FF,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn removing_start_clears_its_edges_and_allows_replacement() {
        let mut graph = super::Graph::demo();
        let start = graph.nodes[0].id;
        assert!(graph.edges.iter().any(|edge| edge.from == start));
        let mut remaining = graph.edges.clone();
        remaining.retain(|edge| edge.from != start);
        assert!(graph.remove_node(start));
        assert_eq!(graph.edges, remaining);
        assert!(!graph.remove_node(start));

        let mut empty = super::Graph::new();
        assert!(empty.remove_node(1));
        assert!(empty.nodes.is_empty());
        empty.validate().unwrap();
        empty.add_node(super::NodeKind::Start, 0., 0.);
        empty.validate().unwrap();
    }

    #[test]
    fn mixed_workspace_preserves_automation_nodes_edges_and_properties() {
        let mut original = super::km::Graph::showcase();
        original.nodes[0].width = 410.;
        original.nodes[0].height = 430.;
        let mut mixed = super::Graph::from_kmauto(original.clone()).unwrap();
        mixed.add_node(super::NodeKind::Start, 10., 30.);
        let json = serde_json::to_string(&mixed).unwrap();
        let loaded: super::Graph = serde_json::from_str(&json).unwrap();
        loaded.validate().unwrap();
        assert_eq!(mixed, loaded);
        assert_eq!(loaded.nodes[0].width(), 410.);
        assert_eq!(loaded.nodes[0].height(), 430.);
        let automation = loaded.kmauto_graph().unwrap();
        assert_eq!(automation.nodes, original.nodes);
        assert_eq!(automation.edges, original.edges);
        automation.validate().unwrap();
    }

    #[test]
    fn automation_flow_ports_cross_engines_but_data_types_stay_checked() {
        use super::PortKind::*;
        assert!(Flow.accepts(KMAuto("flow")));
        assert!(KMAuto("flow").accepts(Flow));
        assert!(!KMAuto("image").accepts(KMAuto("boolean")));
        assert!(KMAuto("image").accepts(KMAuto("image")));
    }

    #[test]
    fn self_finder_round_trips_address_and_exposes_xyz_value_port() {
        let mut node = super::NodeKind::SelfFinder {
            address: 0,
            offsets: String::new(),
        };
        assert!(node.apply_property("0x1234 ; 0x10, 0x20"));
        assert_eq!(
            node.inputs()
                .iter()
                .map(|port| port.name.as_ref())
                .collect::<Vec<_>>(),
            vec!["flow", "handle", "base"]
        );
        assert_eq!(node.outputs()[0].name.as_ref(), "value");
        let saved = serde_json::to_string(&node).unwrap();
        let loaded: super::NodeKind = serde_json::from_str(&saved).unwrap();
        assert_eq!(loaded, node);
        assert!(
            matches!(loaded,super::NodeKind::SelfFinder {address:0x1234,offsets} if offsets=="0x10, 0x20")
        );
    }
    #[test]
    fn legacy_radius_target_finder_loads_as_trail() {
        let mut target: super::NodeKind = serde_json::from_str(
            r#"{"type":"target_finder","address":0,"offsets":"","mode":"radius","radius":20}"#,
        )
        .unwrap();
        assert!(matches!(
            target,
            super::NodeKind::TargetFinder {
                mode: super::TargetFinderMode::Trail,
                radius: 20.0,
                ..
            }
        ));
        assert!(target.apply_property("0x1234 ; ; radius ; 50"));
        assert!(target.property_text().unwrap().contains("trail ; 50.0"));
        assert!(!target.apply_property("0x1234 ; ; trail ; NaN"));
        let json = serde_json::to_value(target).unwrap();
        assert_eq!(json["mode"], "trail");
    }

    use super::*;

    #[test]
    fn demo_graph_is_valid() {
        assert!(Graph::demo().validate().is_ok());
    }

    #[test]
    fn ports_keep_types_separate() {
        let read = NodeKind::ReadMemory {
            address: 1,
            offsets: "0".to_owned(),
            size: 4,
            value_type: ValueType::U32,
            count: 1,
        };
        assert_eq!(read.inputs()[1].kind, PortKind::Process);
        assert_eq!(read.inputs()[2].kind, PortKind::Base);
        assert_eq!(read.outputs()[1].kind, PortKind::Value);
        assert!(PortKind::Base.accepts(PortKind::Process));
        assert!(PortKind::Base.accepts(PortKind::Location));
        assert!(!PortKind::Location.accepts(PortKind::Process));
        assert!(!PortKind::Process.accepts(PortKind::Base));
    }

    #[test]
    fn window_projection_nodes_expose_expected_ports() {
        let window = NodeKind::GameWindow;
        assert_eq!(window.inputs()[1].kind, PortKind::Process);
        assert_eq!(window.outputs()[1].kind, PortKind::Window);

        let projection = NodeKind::WorldToScreen {
            width: 50.0,
            height: 100.0,
        };
        assert_eq!(projection.inputs()[1].name, "world");
        assert_eq!(projection.inputs()[2].name, "matrix");
        assert_eq!(projection.inputs()[3].kind, PortKind::Window);
        assert_eq!(projection.outputs()[1].kind, PortKind::Value);
        assert!(PortKind::Window.accepts(PortKind::Window));
        assert!(!PortKind::Value.accepts(PortKind::Window));

        let finder = NodeKind::MatrixFinder {
            address: 0,
            offsets: String::new(),
        };
        assert_eq!(finder.inputs()[0].kind, PortKind::Flow);
        assert_eq!(finder.inputs()[1].kind, PortKind::Process);
        assert_eq!(finder.inputs()[2].name, "camera");
        assert_eq!(finder.outputs()[0].name, "matrix");

        let target = NodeKind::TargetFinder {
            address: 0,
            offsets: String::new(),
            mode: TargetFinderMode::Trail,
            radius: 20.0,
            center_range: 50.0,
        };
        assert_eq!(target.inputs()[1].kind, PortKind::Process);
        assert_eq!(target.inputs()[2].name, "camera");
        assert_eq!(target.inputs()[3].name, "matrix");
        assert_eq!(target.outputs()[0].name, "value");
    }

    #[test]
    fn group_note_has_custom_size_and_no_ports() {
        let mut group = NodeKind::Group {
            title: "目标数据".to_owned(),
            width: 900.0,
            height: 600.0,
            color: 0xFF7E8CE0,
        };
        assert!(group.inputs().is_empty());
        assert!(group.outputs().is_empty());
        assert_eq!(node_width(&group), 900.0);
        assert_eq!(node_height(&group), 600.0);
        assert!(group.apply_property("目标数据 ; 1000 ; 700 ; #7E8CE0"));
        assert_eq!(node_width(&group), 1000.0);
        assert_eq!(node_height(&group), 700.0);
    }

    #[test]
    fn process_handle_can_feed_memory_handle_input() {
        let mut graph = Graph::new();
        let process = graph.add_node(
            NodeKind::Process {
                name: "game.exe".to_owned(),
                handle_outputs: 1,
            },
            0.0,
            0.0,
        );
        let read = graph.add_node(
            NodeKind::ReadMemory {
                address: 0x1000,
                offsets: "0".to_owned(),
                size: 4,
                value_type: ValueType::U32,
                count: 1,
            },
            0.0,
            0.0,
        );
        graph.edges.push(Edge {
            from: process,
            output: "process".to_owned(),
            to: read,
            input: "handle".to_owned(),
        });
        assert!(graph.validate().is_ok());
    }

    #[test]
    fn loop_node_uses_flow_ports() {
        let node = NodeKind::Loop { outputs: 3 };
        assert_eq!(node.inputs(), vec![FLOW_IN]);
        assert_eq!(
            node.outputs(),
            vec![
                LOOP_OUTPUTS[0].clone(),
                LOOP_OUTPUTS[1].clone(),
                LOOP_OUTPUTS[2].clone()
            ]
        );
        assert_eq!(node_base_height(&node), 160.0);
    }

    #[test]
    fn process_node_can_expose_multiple_handles() {
        let node = NodeKind::Process {
            name: "game.exe".to_owned(),
            handle_outputs: 3,
        };
        let outputs = node.outputs();
        assert_eq!(outputs.len(), 4);
        assert_eq!(outputs[0].kind, PortKind::Flow);
        assert_eq!(outputs[1].name, "process");
        assert_eq!(outputs[2].name, "process_2");
        assert_eq!(outputs[3].name, "process_3");
    }

    #[test]
    fn dispatch_nodes_support_unbounded_ordered_outputs() {
        let flow_dispatch = NodeKind::FlowDispatch { outputs: 12 };
        let flow_outputs = flow_dispatch.outputs();
        assert_eq!(flow_outputs.len(), 12);
        assert_eq!(flow_outputs[0].name, "next");
        assert_eq!(flow_outputs[11].name, "next_12");
        assert!(flow_outputs.iter().all(|port| port.kind == PortKind::Flow));

        let handle_dispatch = NodeKind::HandleDispatch { outputs: 10 };
        let handle_outputs = handle_dispatch.outputs();
        assert_eq!(handle_outputs.len(), 10);
        assert_eq!(handle_outputs[0].name, "process");
        assert_eq!(handle_outputs[9].name, "process_10");
        assert!(
            handle_outputs
                .iter()
                .all(|port| port.kind == PortKind::Process)
        );

        let result_dispatch = NodeKind::ResultDispatch { outputs: 6 };
        let result_outputs = result_dispatch.outputs();
        assert_eq!(result_outputs.len(), 6);
        assert_eq!(result_outputs[0].name, "result");
        assert_eq!(result_outputs[5].name, "result_6");
        assert!(
            result_outputs
                .iter()
                .all(|port| port.kind == PortKind::Value)
        );

        let constant = NodeKind::Constant {
            value_type: ValueType::F32,
            value: "12.5".to_owned(),
            count: 2,
        };
        assert!(constant.inputs().is_empty());
        assert_eq!(constant.outputs()[0].kind, PortKind::Value);
        assert_eq!(constant.property_text().unwrap(), "f32 ; 2 ; 12.5");
    }

    #[test]
    fn legacy_loop_dispatch_loads_as_flow_dispatch() {
        let node: NodeKind =
            serde_json::from_str(r#"{"type":"loop_dispatch","outputs":3}"#).unwrap();
        assert_eq!(node, NodeKind::FlowDispatch { outputs: 3 });
    }

    #[test]
    fn value_type_previews_decode_the_same_bytes() {
        assert_eq!(ValueType::F32.preview(&1.0f32.to_le_bytes()), "1");
        assert_eq!(ValueType::F64.preview(&0.0001f64.to_le_bytes()), "0.0001");

        let mut integers = Vec::new();
        integers.extend_from_slice(&1u32.to_le_bytes());
        integers.extend_from_slice(&2u32.to_le_bytes());
        assert_eq!(ValueType::U8.preview(&integers), "1");
        assert_eq!(ValueType::U16.preview(&integers), "1");
        assert_eq!(ValueType::U32.preview(&integers), "1");
        assert_eq!(ValueType::U64.preview(&integers), "8589934593");
        assert_eq!(ValueType::Bytes.preview(&integers), "01 00 00 00…");
        assert_eq!(ValueType::F64.preview(&[0, 0]), "—");
    }

    #[test]
    fn value_type_previews_contiguous_elements() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&1.0f32.to_le_bytes());
        bytes.extend_from_slice(&2.5f32.to_le_bytes());
        assert_eq!(ValueType::F32.preview_at(&bytes, 0), "1");
        assert_eq!(ValueType::F32.preview_at(&bytes, 1), "2.5");
        assert_eq!(ValueType::F32.preview_at(&bytes, 2), "—");
    }

    #[test]
    fn legacy_read_node_defaults_to_one_value() {
        let node: Node = serde_json::from_value(serde_json::json!({
            "id": 7,
            "kind": {
                "type": "read_memory",
                "address": 4096,
                "offsets": "0",
                "size": 4,
                "value_type": "u32"
            },
            "x": 0.0,
            "y": 0.0
        }))
        .unwrap();
        assert!(matches!(node.kind, NodeKind::ReadMemory { count: 1, .. }));
    }

    #[test]
    fn legacy_multi_output_nodes_default_to_one_port() {
        let process: Node = serde_json::from_value(serde_json::json!({
            "id": 1,
            "kind": { "type": "process", "name": "game.exe" },
            "x": 0.0,
            "y": 0.0
        }))
        .unwrap();
        let loop_node: Node = serde_json::from_value(serde_json::json!({
            "id": 2,
            "kind": { "type": "loop" },
            "x": 0.0,
            "y": 0.0
        }))
        .unwrap();
        assert!(matches!(
            process.kind,
            NodeKind::Process {
                handle_outputs: 1,
                ..
            }
        ));
        assert!(matches!(loop_node.kind, NodeKind::Loop { outputs: 1 }));
    }

    #[test]
    fn box_property_round_trips() {
        let mut kind = NodeKind::BoxOverlay {
            x: 42.0,
            y: 24.0,
            width: 16.0,
            height: 44.0,
            color: 0x78B5FF,
        };
        let text = kind.property_text().unwrap();
        kind = NodeKind::BoxOverlay {
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 1.0,
            color: 0,
        };
        assert!(kind.apply_property(&text));
        assert_eq!(kind.property_text().unwrap(), text);
    }

    #[test]
    fn drawing_color_alpha_is_legacy_compatible() {
        assert!((color_alpha(0x78B5FF) - 1.0).abs() < f32::EPSILON);
        assert!((color_alpha(0xFF78B5FF) - 1.0).abs() < f32::EPSILON);
        assert!((color_alpha(0x8078B5FF) - 128.0 / 255.0).abs() < 0.001);
        assert_eq!(color_to_rgba(0x78B5FF), 0x78B5_FFFF);
        assert_eq!(color_to_rgba(0xFF78B5FF), 0x78B5_FFFF);
        assert_eq!(color_to_rgba(0x80FF0000), 0xFF00_0080);
    }

    #[test]
    fn drawing_nodes_have_expected_heights_and_ports() {
        let cases: [(NodeKind, f32); 6] = [
            (
                NodeKind::FillRect {
                    x: 10.0,
                    y: 10.0,
                    width: 20.0,
                    height: 30.0,
                    color: 0xE8C46A,
                },
                300.0,
            ),
            (
                NodeKind::LineOverlay {
                    x1: 10.0,
                    y1: 10.0,
                    x2: 90.0,
                    y2: 90.0,
                    thickness: 2.0,
                    color: 0xE8B65A,
                },
                380.0,
            ),
            (
                NodeKind::CurveOverlay {
                    points: "10,80;50,20;90,80".to_owned(),
                    thickness: 2.0,
                    color: 0xE8A85A,
                },
                340.0,
            ),
            (
                NodeKind::CircleOverlay {
                    x: 50.0,
                    y: 50.0,
                    radius: 12.0,
                    filled: false,
                    color: 0xE8D06A,
                },
                340.0,
            ),
            (
                NodeKind::TextOverlay {
                    x: 20.0,
                    y: 30.0,
                    size: 18.0,
                    text: "测试".to_owned(),
                    color: 0xE0A6FF,
                },
                340.0,
            ),
            (
                NodeKind::ImageOverlay {
                    x: 20.0,
                    y: 30.0,
                    width: 30.0,
                    height: 20.0,
                    path: "C:/img.png".to_owned(),
                    alpha: 80.0,
                },
                360.0,
            ),
        ];
        for (kind, height) in cases {
            assert_eq!(node_base_height(&kind), height, "{}", kind.title());
            assert_eq!(kind.inputs().len(), 1);
            assert_eq!(kind.inputs()[0].kind, PortKind::Flow);
            assert!(kind.outputs().is_empty());
            assert!(kind.is_overlay());
        }
    }

    #[test]
    fn drawing_properties_round_trip() {
        let kinds = [
            NodeKind::FillRect {
                x: 42.0,
                y: 24.0,
                width: 16.0,
                height: 44.0,
                color: 0xE8C46A,
            },
            NodeKind::LineOverlay {
                x1: 10.0,
                y1: 20.0,
                x2: 70.0,
                y2: 80.0,
                thickness: 3.0,
                color: 0x80FF0000,
            },
            NodeKind::CurveOverlay {
                points: "10,80;30,20;70,20;90,80".to_owned(),
                thickness: 2.5,
                color: 0xFF59C98E,
            },
            NodeKind::CircleOverlay {
                x: 50.0,
                y: 50.0,
                radius: 12.0,
                filled: true,
                color: 0xFFFFD34D,
            },
            NodeKind::TextOverlay {
                x: 20.0,
                y: 30.0,
                size: 18.0,
                text: "胜利, 目标".to_owned(),
                color: 0xFFFFFFFF,
            },
            NodeKind::ImageOverlay {
                x: 20.0,
                y: 30.0,
                width: 30.0,
                height: 20.0,
                path: "C:/图片/a,b.png".to_owned(),
                alpha: 80.0,
            },
        ];
        for kind in kinds {
            let text = kind.property_text().expect("绘制节点应有属性文本");
            let title = kind.title();
            let mut parsed = blank_like(&kind);
            assert!(parsed.apply_property(&text), "{title} 属性解析失败：{text}");
            assert_eq!(
                parsed.property_text().unwrap(),
                text,
                "{title} 属性未往返一致"
            );
        }
    }

    fn blank_like(kind: &NodeKind) -> NodeKind {
        match kind {
            NodeKind::FillRect { .. } => NodeKind::FillRect {
                x: 0.0,
                y: 0.0,
                width: 1.0,
                height: 1.0,
                color: 0,
            },
            NodeKind::LineOverlay { .. } => NodeKind::LineOverlay {
                x1: 0.0,
                y1: 0.0,
                x2: 0.0,
                y2: 0.0,
                thickness: 1.0,
                color: 0,
            },
            NodeKind::CurveOverlay { .. } => NodeKind::CurveOverlay {
                points: String::new(),
                thickness: 1.0,
                color: 0,
            },
            NodeKind::CircleOverlay { .. } => NodeKind::CircleOverlay {
                x: 0.0,
                y: 0.0,
                radius: 1.0,
                filled: false,
                color: 0,
            },
            NodeKind::TextOverlay { .. } => NodeKind::TextOverlay {
                x: 0.0,
                y: 0.0,
                size: 12.0,
                text: String::new(),
                color: 0,
            },
            NodeKind::ImageOverlay { .. } => NodeKind::ImageOverlay {
                x: 0.0,
                y: 0.0,
                width: 1.0,
                height: 1.0,
                path: String::new(),
                alpha: 100.0,
            },
            _ => NodeKind::Comment {
                text: String::new(),
            },
        }
    }

    #[test]
    fn drawing_properties_reject_invalid_input() {
        let mut rect = NodeKind::FillRect {
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 1.0,
            color: 0xFFFFFF,
        };
        assert!(!rect.apply_property("1, 2, 3"));
        assert!(!rect.apply_property("1, 2, 3, 4, 不是颜色"));
        assert!(!rect.apply_property("1, 2, NaN, 4, #FFFFFF"));

        let mut curve = NodeKind::CurveOverlay {
            points: "10,10;20,20".to_owned(),
            thickness: 2.0,
            color: 0xFFFFFF,
        };
        assert!(!curve.apply_property("10,10 ; 2 ; #FFFFFF"));
        assert!(!curve.apply_property("10,10;20 ; 2 ; #FFFFFF"));

        let mut circle = NodeKind::CircleOverlay {
            x: 0.0,
            y: 0.0,
            radius: 1.0,
            filled: false,
            color: 0xFFFFFF,
        };
        assert!(!circle.apply_property("1, 2, 3, 也许, #FFFFFF"));

        let mut image = NodeKind::ImageOverlay {
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 1.0,
            path: String::new(),
            alpha: 100.0,
        };
        assert!(!image.apply_property("1, 2, 3, 4, path.png"));
    }
}
