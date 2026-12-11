use crate::hack;
use crate::model::{Graph, NodeKind, ValueType};
use crate::overlay::{OverlayShape, SharedOverlay};
use std::collections::{HashMap, HashSet};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use windows::Win32::Foundation::HANDLE;

#[derive(Clone)]
enum RuntimeValue {
    Process { pid: u32, handle: usize },
    Base(usize),
    Bytes(Vec<u8>),
}

struct RuntimeCache {
    processes: HashMap<String, (u32, usize)>,
    modules: HashMap<(u32, String), usize>,
}

struct RuntimeEvaluator<'a> {
    graph: &'a Graph,
    cache: &'a mut RuntimeCache,
    values: HashMap<u64, RuntimeValue>,
    evaluating: HashSet<u64>,
    written: HashSet<u64>,
    shapes: Vec<OverlayShape>,
}

pub struct RuntimeHandle {
    running: Arc<AtomicBool>,
    status: Arc<Mutex<String>>,
    thread: Option<JoinHandle<()>>,
}

impl RuntimeHandle {
    pub fn start(graph: Graph, overlay: Arc<SharedOverlay>) -> Self {
        let running = Arc::new(AtomicBool::new(true));
        let status = Arc::new(Mutex::new("运行中".to_owned()));
        let running_worker = running.clone();
        let status_worker = status.clone();
        let thread = thread::spawn(move || {
            let mut cache = RuntimeCache {
                processes: HashMap::new(),
                modules: HashMap::new(),
            };
            while running_worker.load(Ordering::Acquire) {
                let mut evaluator = RuntimeEvaluator {
                    graph: &graph,
                    cache: &mut cache,
                    values: HashMap::new(),
                    evaluating: HashSet::new(),
                    written: HashSet::new(),
                    shapes: Vec::new(),
                };
                match evaluator.frame() {
                    Ok(shapes) => {
                        overlay.set_shapes(shapes);
                        if let Ok(mut status) = status_worker.lock() {
                            *status = "运行中".to_owned();
                        }
                    }
                    Err(error) => {
                        if let Ok(mut status) = status_worker.lock() {
                            *status = format!("等待重试：{error}");
                        }
                    }
                }
                thread::sleep(Duration::from_millis(16));
            }
            if let Ok(mut status) = status_worker.lock() {
                *status = "已停止".to_owned();
            }
        });
        Self {
            running,
            status,
            thread: Some(thread),
        }
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Acquire)
    }

    pub fn status(&self) -> String {
        self.status
            .lock()
            .map(|status| status.clone())
            .unwrap_or_else(|_| "运行状态不可用".to_owned())
    }

    pub fn stop(&mut self) {
        self.running.store(false, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for RuntimeHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

impl RuntimeEvaluator<'_> {
    fn frame(&mut self) -> Result<Vec<OverlayShape>, String> {
        self.graph.validate()?;
        let overlay_nodes = self
            .graph
            .nodes
            .iter()
            .filter(|node| {
                matches!(
                    node.kind,
                    NodeKind::BoxOverlay { .. } | NodeKind::Crosshair { .. }
                )
            })
            .map(|node| node.id)
            .collect::<Vec<_>>();
        for id in overlay_nodes {
            self.eval(id)?;
        }
        Ok(std::mem::take(&mut self.shapes))
    }

    fn eval(&mut self, id: u64) -> Result<Option<RuntimeValue>, String> {
        if let Some(value) = self.values.get(&id) {
            return Ok(Some(value.clone()));
        }
        if !self.evaluating.insert(id) {
            return Err(format!("节点 {id} 形成循环依赖"));
        }
        let node = self
            .graph
            .node(id)
            .cloned()
            .ok_or_else(|| format!("节点 {id} 不存在"))?;
        let result = match node.kind {
            NodeKind::Start | NodeKind::Comment { .. } => None,
            NodeKind::Process { name } => {
                let (pid, handle) = if let Some(cached) = self.cache.processes.get(&name) {
                    *cached
                } else {
                    let pid = hack::find_pid_by_name(&name)
                        .ok_or_else(|| format!("未找到进程 {name}"))?;
                    let handle = hack::get_process_handle(pid)
                        .ok_or_else(|| format!("无法打开进程 {name}"))?;
                    self.cache.processes.insert(name.clone(), (pid, handle));
                    (pid, handle)
                };
                Some(RuntimeValue::Process { pid, handle })
            }
            NodeKind::Module { module } => {
                let process_id = self.input_source(id, "process")?;
                let Some(RuntimeValue::Process { pid, .. }) = self.eval(process_id)? else {
                    return Err(format!("节点 {id} 的进程输入无效"));
                };
                let key = (pid, module.clone());
                let base = if let Some(base) = self.cache.modules.get(&key) {
                    *base
                } else {
                    let base = hack::get_module_base_address(pid, &module)
                        .ok_or_else(|| format!("进程 {pid} 中未找到模块 {module}"))?;
                    self.cache.modules.insert(key, base);
                    base
                };
                Some(RuntimeValue::Base(base))
            }
            NodeKind::ReadMemory {
                address,
                offsets,
                size,
                ..
            } => {
                let base_id = self.input_source(id, "base")?;
                let Some(RuntimeValue::Base(base)) = self.eval(base_id)? else {
                    return Err(format!("节点 {id} 的基址输入无效"));
                };
                let RuntimeValue::Process { handle, .. } = self.process_for_base(base_id)? else {
                    return Err("进程输入无效".to_owned());
                };
                let offsets = parse_offsets(&offsets)?;
                let address = usize::try_from(address).map_err(|_| "地址超出当前架构范围")?;
                let (_, bytes) = hack::read_memory_chain_bytes(
                    HANDLE(handle as *mut _),
                    base,
                    &combine_offsets(address, &offsets),
                    Some(size as usize),
                )?;
                Some(RuntimeValue::Bytes(bytes))
            }
            NodeKind::WriteMemory {
                address,
                offsets,
                value_type,
                value,
            } => {
                let base_id = self.input_source(id, "base")?;
                let Some(RuntimeValue::Base(base)) = self.eval(base_id)? else {
                    return Err(format!("节点 {id} 的基址输入无效"));
                };
                if self.written.insert(id) {
                    let RuntimeValue::Process { handle, .. } = self.process_for_base(base_id)?
                    else {
                        return Err("进程输入无效".to_owned());
                    };
                    let data = encode_value(value_type, &value)?;
                    let offsets = parse_offsets(&offsets)?;
                    let address = usize::try_from(address).map_err(|_| "地址超出当前架构范围")?;
                    hack::write_memory_chain(
                        HANDLE(handle as *mut _),
                        base,
                        &combine_offsets(address, &offsets),
                        &data,
                    )?;
                }
                None
            }
            NodeKind::BoxOverlay {
                x,
                y,
                width,
                height,
                color,
            } => {
                let dynamic = if let Some(source) = self.incoming(id, "value") {
                    match self.eval(source)? {
                        Some(RuntimeValue::Bytes(bytes)) if bytes.len() >= 16 => {
                            let values = (0..4)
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
                            values
                                .iter()
                                .all(|value| value.is_finite())
                                .then_some(values)
                        }
                        _ => None,
                    }
                } else {
                    None
                };
                let (x, y, width, height) = dynamic.map_or((x, y, width, height), |values| {
                    (
                        values[0].clamp(0.0, 100.0),
                        values[1].clamp(0.0, 100.0),
                        values[2].clamp(0.1, 100.0),
                        values[3].clamp(0.1, 100.0),
                    )
                });
                self.shapes.push(OverlayShape::Box {
                    x,
                    y,
                    width,
                    height,
                    color,
                });
                None
            }
            NodeKind::Crosshair { size, color } => {
                self.shapes.push(OverlayShape::Crosshair { size, color });
                None
            }
        };
        self.evaluating.remove(&id);
        if let Some(value) = &result {
            self.values.insert(id, value.clone());
        }
        Ok(result)
    }

    fn input_source(&self, node_id: u64, input: &str) -> Result<u64, String> {
        self.incoming(node_id, input)
            .ok_or_else(|| format!("节点 {node_id} 缺少 {input} 输入"))
    }

    fn incoming(&self, node_id: u64, input: &str) -> Option<u64> {
        self.graph
            .edges
            .iter()
            .find(|edge| edge.to == node_id && edge.input == input)
            .map(|edge| edge.from)
    }

    fn process_for_base(&mut self, base_node: u64) -> Result<RuntimeValue, String> {
        let process_node = self.input_source(base_node, "process")?;
        self.eval(process_node)?
            .filter(|value| matches!(value, RuntimeValue::Process { .. }))
            .ok_or_else(|| format!("基址节点 {base_node} 的进程输入无效"))
    }
}

fn parse_offsets(text: &str) -> Result<Vec<usize>, String> {
    if text.trim().is_empty() {
        return Ok(vec![0]);
    }
    text.split(',')
        .map(|part| parse_usize(part.trim()))
        .collect()
}

fn combine_offsets(address: usize, offsets: &[usize]) -> Vec<usize> {
    let mut result = Vec::with_capacity(offsets.len() + 1);
    result.push(address);
    result.extend_from_slice(offsets);
    result
}

fn parse_usize(text: &str) -> Result<usize, String> {
    if let Some(hex) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        usize::from_str_radix(hex, 16).map_err(|_| format!("无效十六进制数 {text}"))
    } else {
        text.parse().map_err(|_| format!("无效数字 {text}"))
    }
}

fn encode_value(value_type: ValueType, text: &str) -> Result<Vec<u8>, String> {
    match value_type {
        ValueType::U8 => text
            .trim()
            .parse::<u8>()
            .map(|value| value.to_le_bytes().to_vec())
            .map_err(|_| "u8 值无效".to_owned()),
        ValueType::U16 => text
            .trim()
            .parse::<u16>()
            .map(|value| value.to_le_bytes().to_vec())
            .map_err(|_| "u16 值无效".to_owned()),
        ValueType::U32 => text
            .trim()
            .parse::<u32>()
            .map(|value| value.to_le_bytes().to_vec())
            .map_err(|_| "u32 值无效".to_owned()),
        ValueType::U64 => text
            .trim()
            .parse::<u64>()
            .map(|value| value.to_le_bytes().to_vec())
            .map_err(|_| "u64 值无效".to_owned()),
        ValueType::F32 => text
            .trim()
            .parse::<f32>()
            .map(|value| value.to_le_bytes().to_vec())
            .map_err(|_| "f32 值无效".to_owned()),
        ValueType::F64 => text
            .trim()
            .parse::<f64>()
            .map(|value| value.to_le_bytes().to_vec())
            .map_err(|_| "f64 值无效".to_owned()),
        ValueType::Bytes => text
            .split(',')
            .map(|part| {
                parse_usize(part.trim()).and_then(|value| {
                    u8::try_from(value).map_err(|_| "字节值超出 0-255".to_owned())
                })
            })
            .collect(),
    }
}

pub fn stop(runtime: &mut Option<RuntimeHandle>) {
    if let Some(mut runtime) = runtime.take() {
        runtime.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_hex_offsets_and_values() {
        assert_eq!(parse_offsets("0x10, 32").unwrap(), vec![16, 32]);
        assert_eq!(
            encode_value(ValueType::U32, "100").unwrap(),
            100u32.to_le_bytes()
        );
    }

    #[test]
    fn frame_errors_do_not_end_the_run() {
        let mut graph = Graph::new();
        graph.nodes.push(graph.nodes[0].clone());
        let overlay = SharedOverlay::new(&graph);
        let mut runtime = RuntimeHandle::start(graph, overlay);

        thread::sleep(Duration::from_millis(50));

        assert!(runtime.is_running());
        assert!(runtime.status().starts_with("等待重试："));
        runtime.stop();
        assert!(!runtime.is_running());
        assert_eq!(runtime.status(), "已停止");
    }
}
