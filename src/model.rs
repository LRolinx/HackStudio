use serde::{Deserialize, Serialize};
use std::collections::HashSet;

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
    Flow,
    Process,
    Base,
    Value,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Port {
    pub name: &'static str,
    pub label: &'static str,
    pub kind: PortKind,
}

const FLOW_IN: Port = Port {
    name: "flow",
    label: "执行",
    kind: PortKind::Flow,
};
const FLOW_OUT: Port = Port {
    name: "next",
    label: "下一步",
    kind: PortKind::Flow,
};
const PROCESS_IN: Port = Port {
    name: "process",
    label: "进程",
    kind: PortKind::Process,
};
const PROCESS_OUT: Port = Port {
    name: "process",
    label: "句柄",
    kind: PortKind::Process,
};
const BASE_IN: Port = Port {
    name: "base",
    label: "基址",
    kind: PortKind::Base,
};
const BASE_OUT: Port = Port {
    name: "base",
    label: "模块基址",
    kind: PortKind::Base,
};
const VALUE_IN: Port = Port {
    name: "value",
    label: "数值",
    kind: PortKind::Value,
};
const VALUE_OUT: Port = Port {
    name: "value",
    label: "读取结果",
    kind: PortKind::Value,
};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum NodeKind {
    Start,
    Process {
        name: String,
    },
    Module {
        module: String,
    },
    ReadMemory {
        address: u64,
        offsets: String,
        size: u32,
        value_type: ValueType,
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
    Comment {
        text: String,
    },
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

impl NodeKind {
    pub fn title(&self) -> &'static str {
        match self {
            Self::Start => "开始",
            Self::Process { .. } => "查找进程",
            Self::Module { .. } => "获取模块",
            Self::ReadMemory { .. } => "读取内存链",
            Self::WriteMemory { .. } => "写入内存链",
            Self::BoxOverlay { .. } => "绘制方框",
            Self::Crosshair { .. } => "绘制准星",
            Self::Comment { .. } => "注释",
        }
    }

    pub fn accent(&self) -> u32 {
        match self {
            Self::Start => 0x59C98E,
            Self::Process { .. } | Self::Module { .. } => 0x6DA9F8,
            Self::ReadMemory { .. } => 0x34D4E5,
            Self::WriteMemory { .. } => 0xE08EB5,
            Self::BoxOverlay { .. } | Self::Crosshair { .. } => 0xE8C46A,
            Self::Comment { .. } => 0x919AAA,
        }
    }

    pub fn inputs(&self) -> Vec<Port> {
        match self {
            Self::Start | Self::Comment { .. } => Vec::new(),
            Self::Process { .. } => vec![FLOW_IN],
            Self::Module { .. } => vec![FLOW_IN, PROCESS_IN],
            Self::ReadMemory { .. } | Self::WriteMemory { .. } => vec![FLOW_IN, BASE_IN],
            Self::BoxOverlay { .. } => vec![FLOW_IN, VALUE_IN],
            Self::Crosshair { .. } => vec![FLOW_IN],
        }
    }

    pub fn outputs(&self) -> Vec<Port> {
        match self {
            Self::Start => vec![FLOW_OUT],
            Self::Process { .. } => vec![FLOW_OUT, PROCESS_OUT],
            Self::Module { .. } => vec![FLOW_OUT, BASE_OUT],
            Self::ReadMemory { .. } => vec![FLOW_OUT, VALUE_OUT],
            Self::WriteMemory { .. } => vec![FLOW_OUT],
            Self::BoxOverlay { .. } | Self::Crosshair { .. } | Self::Comment { .. } => Vec::new(),
        }
    }

    pub fn property_text(&self) -> Option<String> {
        match self {
            Self::Start => None,
            Self::Process { name } => Some(name.clone()),
            Self::Module { module } => Some(module.clone()),
            Self::ReadMemory {
                address,
                offsets,
                size,
                value_type,
            } => Some(format!(
                "0x{address:X} ; {offsets} ; {size} ; {}",
                value_type.label()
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
            Self::Comment { text } => Some(text.clone()),
        }
    }

    pub fn property_hint(&self) -> &'static str {
        match self {
            Self::Start => "流程入口",
            Self::Process { .. } => "进程名，例如 cstrike_win64.exe",
            Self::Module { .. } => "模块名，例如 server.dll",
            Self::ReadMemory { .. } => "地址 ; 偏移链 ; 字节数 ; 类型",
            Self::WriteMemory { .. } => "地址 ; 偏移链 ; 类型 ; 写入值",
            Self::BoxOverlay { .. } => "X, Y, 宽, 高, 颜色（百分比）",
            Self::Crosshair { .. } => "尺寸, 颜色",
            Self::Comment { .. } => "说明文字",
        }
    }

    #[allow(dead_code)]
    pub fn summary(&self) -> String {
        match self {
            Self::Start => "流程入口".to_owned(),
            Self::Process { name } => name.clone(),
            Self::Module { module } => module.clone(),
            Self::ReadMemory {
                address,
                offsets,
                size,
                value_type,
            } => format!(
                "0x{address:X}  [{offsets}]  {size}B  {}",
                value_type.label()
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
            Self::Comment { text } => text.lines().next().unwrap_or_default().to_owned(),
        }
    }

    #[allow(dead_code)]
    pub fn apply_property(&mut self, text: &str) -> bool {
        match self {
            Self::Start => false,
            Self::Process { name } => {
                *name = text.trim().to_owned();
                true
            }
            Self::Module { module } => {
                *module = text.trim().to_owned();
                true
            }
            Self::ReadMemory {
                address,
                offsets,
                size,
                value_type,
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

impl Graph {
    pub fn new() -> Self {
        Self {
            format_version: GRAPH_FORMAT_VERSION,
            name: "未命名流程".to_owned(),
            nodes: vec![Node {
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
                    id: 1,
                    kind: NodeKind::Start,
                    x: 40.0,
                    y: 220.0,
                },
                Node {
                    id: 2,
                    kind: NodeKind::Process {
                        name: "cstrike_win64.exe".to_owned(),
                    },
                    x: 340.0,
                    y: 180.0,
                },
                Node {
                    id: 3,
                    kind: NodeKind::Module {
                        module: "server.dll".to_owned(),
                    },
                    x: 650.0,
                    y: 150.0,
                },
                Node {
                    id: 4,
                    kind: NodeKind::ReadMemory {
                        address: 0x0070A478,
                        offsets: "0x164, 0x220".to_owned(),
                        size: 12,
                        value_type: ValueType::F32,
                    },
                    x: 960.0,
                    y: 145.0,
                },
                Node {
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
                    id: 6,
                    kind: NodeKind::Crosshair {
                        size: 18.0,
                        color: 0x59C98E,
                    },
                    x: 1270.0,
                    y: 350.0,
                },
                Node {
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
        self.nodes.push(Node { id, kind, x, y });
        id
    }

    pub fn remove_node(&mut self, id: u64) -> bool {
        if self
            .node(id)
            .is_none_or(|node| matches!(node.kind, NodeKind::Start))
        {
            return false;
        }
        self.nodes.retain(|node| node.id != id);
        self.edges.retain(|edge| edge.from != id && edge.to != id);
        true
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
                .find(|port| port.name == edge.output)
                .ok_or_else(|| format!("节点 {} 没有输出端口 {}", edge.from, edge.output))?;
            let input = to
                .kind
                .inputs()
                .into_iter()
                .find(|port| port.name == edge.input)
                .ok_or_else(|| format!("节点 {} 没有输入端口 {}", edge.to, edge.input))?;
            if output.kind != input.kind {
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
    let rows = kind.inputs().len().max(kind.outputs().len());
    node_base_height(kind) + NODE_DIVIDER_HEIGHT + NODE_PORT_ROW_HEIGHT * rows as f32
}

fn node_base_height(kind: &NodeKind) -> f32 {
    match kind {
        NodeKind::Start => 132.0,
        NodeKind::Comment { .. } => 180.0,
        NodeKind::Process { .. } | NodeKind::Module { .. } => 200.0,
        NodeKind::ReadMemory { .. } | NodeKind::WriteMemory { .. } => 280.0,
        NodeKind::BoxOverlay { .. } => 300.0,
        NodeKind::Crosshair { .. } => 230.0,
    }
}

pub fn port_color(kind: PortKind) -> u32 {
    match kind {
        PortKind::Flow => 0x4C9AFF,
        PortKind::Process => 0xFF8A3D,
        PortKind::Base => 0x34D4E5,
        PortKind::Value => 0xA970FF,
    }
}

#[cfg(test)]
mod tests {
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
        };
        assert_eq!(read.inputs()[1].kind, PortKind::Base);
        assert_eq!(read.outputs()[1].kind, PortKind::Value);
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
}
