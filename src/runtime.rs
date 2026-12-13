use crate::hack;
use crate::kmauto::{execution as automation, model as km};
use crate::model::{Graph, NodeKind, ValueType};
use crate::overlay::{OverlayShape, SharedOverlay, parse_curve_points, sample_catmull_rom};
use std::collections::{HashMap, HashSet};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering},
    mpsc,
};
use std::thread::{self, JoinHandle};
use std::time::Duration;
use windows::Win32::Foundation::HANDLE;

const READ_BUFFER_BYTES: usize = 64;

#[derive(Clone)]
enum RuntimeValue {
    Process {
        pid: u32,
        handle: usize,
    },
    Window {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        screen_width: f32,
        screen_height: f32,
    },
    Base(usize),
    Bytes(Vec<u8>),
}

struct RuntimeCache {
    processes: HashMap<String, (u32, usize)>,
    modules: HashMap<(u32, String), hack::ModuleInfo>,
}

impl RuntimeCache {
    fn module(&mut self, pid: u32, name: &str) -> Result<&hack::ModuleInfo, String> {
        use std::collections::hash_map::Entry;
        Ok(match self.modules.entry((pid, name.to_owned())) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => entry.insert(
                hack::get_module_info(pid, name)
                    .ok_or_else(|| format!("进程 {pid} 中未找到模块 {name}"))?,
            ),
        })
    }

    fn discard_exited(&mut self) -> bool {
        let mut changed = false;
        self.processes.retain(|_, (pid, handle)| {
            let mut code = 0;
            let raw = HANDLE(*handle as *mut _);
            if unsafe { windows::Win32::System::Threading::GetExitCodeProcess(raw, &mut code) }
                .is_ok()
                && code == 259
            {
                return true;
            }
            let _ = unsafe { windows::Win32::Foundation::CloseHandle(raw) };
            self.modules.retain(|(owner, _), _| owner != pid);
            changed = true;
            false
        });
        changed
    }
}

fn reconnect_locators(graph: &Graph) -> bool {
    graph
        .nodes
        .iter()
        .any(|n| matches!(n.kind, NodeKind::BaseFinder { .. }))
        && !graph
            .nodes
            .iter()
            .any(|n| matches!(n.kind, NodeKind::WriteMemory { .. }))
}

impl Drop for RuntimeCache {
    fn drop(&mut self) {
        for (_, handle) in self.processes.values() {
            unsafe {
                let _ = windows::Win32::Foundation::CloseHandle(HANDLE(*handle as *mut _));
            }
        }
    }
}

struct ExecutionPlan {
    prefix: Vec<u64>,
    suffix: Vec<u64>,
    has_loop: bool,
}

struct RuntimeEvaluator<'a> {
    graph: &'a Graph,
    cache: &'a mut RuntimeCache,
    values: HashMap<u64, RuntimeValue>,
    evaluating: HashSet<u64>,
    written: HashSet<u64>,
    shapes: Vec<OverlayShape>,
    reads: HashMap<u64, Vec<u8>>,
    executed: HashSet<u64>,
    errors: HashMap<u64, String>,
}

// Automation owns held keys and mouse buttons for one run. Editing the canvas
// must not restart this worker and replay actions that have already executed.
struct AutomationRun {
    control: Arc<AtomicU8>,
    progress: automation::SharedProgress,
    executed: Arc<Mutex<HashSet<u64>>>,
    worker: Option<JoinHandle<()>>,
}

impl AutomationRun {
    fn start(graph: km::Graph, revision: Arc<AtomicU64>) -> Self {
        let control = Arc::new(AtomicU8::new(automation::CONTROL_RUNNING));
        let progress = Arc::new(Mutex::new(automation::RunProgress {
            message: "启动中".to_owned(),
            finished: false,
            ..Default::default()
        }));
        let executed = Arc::new(Mutex::new(HashSet::new()));
        let worker_control = control.clone();
        let worker_progress = progress.clone();
        let worker_executed = executed.clone();
        let worker = thread::spawn(move || {
            let result = automation::run_graph_observed(
                graph,
                worker_control,
                worker_progress.clone(),
                |id| {
                    if let Ok(mut visited) = worker_executed.lock()
                        && visited.insert(id)
                    {
                        revision.fetch_add(1, Ordering::Release);
                    }
                },
            );
            if let Ok(mut state) = worker_progress.lock() {
                state.finished = true;
                state.failed = result.is_err();
                state.message = result.err().unwrap_or_else(|| "已完成".to_owned());
            }
            revision.fetch_add(1, Ordering::Release);
        });
        Self {
            control,
            progress,
            executed,
            worker: Some(worker),
        }
    }

    fn running(&self) -> bool {
        self.worker
            .as_ref()
            .is_some_and(|thread| !thread.is_finished())
    }

    fn stop(&mut self) {
        self.control
            .store(automation::CONTROL_STOPPED, Ordering::Release);
        if let Some(thread) = self.worker.take() {
            let _ = thread.join();
        }
    }
}

pub struct RuntimeHandle {
    automation: Option<AutomationRun>,
    running: Arc<AtomicBool>,
    status: Arc<Mutex<String>>,
    reads: Arc<Mutex<HashMap<u64, Vec<u8>>>>,
    read_revision: Arc<AtomicU64>,
    executed: Arc<Mutex<HashSet<u64>>>,
    node_errors: Arc<Mutex<HashMap<u64, String>>>,
    execution_revision: Arc<AtomicU64>,
    graph_tx: mpsc::Sender<Graph>,
    thread: Option<JoinHandle<()>>,
}

impl RuntimeHandle {
    pub fn start(graph: Graph, overlay: Arc<SharedOverlay>) -> Self {
        if has_mixed_flow(&graph) {
            return Self::start_mixed(graph, overlay);
        }
        let running = Arc::new(AtomicBool::new(true));
        let status = Arc::new(Mutex::new("运行中".to_owned()));
        let reads = Arc::new(Mutex::new(HashMap::new()));
        let read_revision = Arc::new(AtomicU64::new(0));
        let executed = Arc::new(Mutex::new(HashSet::new()));
        let node_errors = Arc::new(Mutex::new(HashMap::new()));
        let execution_revision = Arc::new(AtomicU64::new(0));
        let running_worker = running.clone();
        let status_worker = status.clone();
        let reads_worker = reads.clone();
        let read_revision_worker = read_revision.clone();
        let executed_worker = executed.clone();
        let node_errors_worker = node_errors.clone();
        let execution_revision_worker = execution_revision.clone();
        let automation = graph
            .kmauto_graph()
            .filter(|flow| {
                flow.nodes
                    .iter()
                    .any(|n| matches!(n.kind, km::NodeKind::Start))
                    && graph.validate().is_ok()
            })
            .map(|flow| AutomationRun::start(flow, execution_revision.clone()));
        let (graph_tx, graph_rx) = mpsc::channel();
        let thread = thread::spawn(move || {
            let mut graph = graph;
            let mut plan = execution_plan(&graph);
            let mut validation = graph.validate();
            let mut cache = RuntimeCache {
                processes: HashMap::new(),
                modules: HashMap::new(),
            };
            let mut prefix_shapes = Vec::new();
            let mut prefix_reads = HashMap::new();
            let mut executed_nodes = HashSet::new();
            let mut node_errors = HashMap::new();
            let mut first_pass = true;
            let mut reconnect = reconnect_locators(&graph);
            let mut last_check = std::time::Instant::now();
            let mut final_status = "已停止".to_owned();
            while running_worker.load(Ordering::Acquire) {
                let mut latest_graph = None;
                while let Ok(next_graph) = graph_rx.try_recv() {
                    latest_graph = Some(next_graph);
                }
                if let Some(next_graph) = latest_graph {
                    graph = next_graph;
                    reconnect = reconnect_locators(&graph);
                    plan = execution_plan(&graph);
                    validation = graph.validate();
                    // 参数滑动只更新图，保留仍在使用的进程句柄与模块缓存。
                    let process_names = graph
                        .nodes
                        .iter()
                        .filter_map(|node| match &node.kind {
                            NodeKind::Process { name, .. } => Some(name.as_str()),
                            _ => None,
                        })
                        .collect::<HashSet<_>>();
                    cache.processes.retain(|name, (_, handle)| {
                        if process_names.contains(name.as_str()) {
                            true
                        } else {
                            unsafe {
                                let _ = windows::Win32::Foundation::CloseHandle(HANDLE(
                                    *handle as *mut _,
                                ));
                            }
                            false
                        }
                    });
                    cache.modules.retain(|(pid, _), _| {
                        cache
                            .processes
                            .values()
                            .any(|(current_pid, _)| current_pid == pid)
                    });
                    prefix_shapes.clear();
                    prefix_reads.clear();
                    executed_nodes.clear();
                    node_errors.clear();
                    first_pass = true;
                }
                if reconnect && last_check.elapsed() >= Duration::from_millis(500) {
                    last_check = std::time::Instant::now();
                    if cache.discard_exited() {
                        first_pass = true;
                        prefix_shapes.clear();
                        prefix_reads.clear();
                        executed_nodes.clear();
                        node_errors.clear();
                    }
                }
                let mut evaluator = RuntimeEvaluator {
                    graph: &graph,
                    cache: &mut cache,
                    values: HashMap::new(),
                    evaluating: HashSet::new(),
                    written: HashSet::new(),
                    shapes: Vec::new(),
                    reads: HashMap::new(),
                    executed: executed_nodes.clone(),
                    errors: node_errors.clone(),
                };
                let mut next_prefix = None;
                let frame: Result<(Vec<OverlayShape>, HashMap<u64, Vec<u8>>), String> = (|| {
                    validation.clone()?;
                    if first_pass {
                        evaluator.execute_phase(&plan.prefix, true, true)?;
                        let captured_prefix_shapes = std::mem::take(&mut evaluator.shapes);
                        let captured_prefix_reads = std::mem::take(&mut evaluator.reads);
                        evaluator.execute_phase(&plan.suffix, true, true)?;
                        let mut shapes = captured_prefix_shapes.clone();
                        shapes.append(&mut evaluator.shapes);
                        let mut reads = captured_prefix_reads.clone();
                        reads.extend(std::mem::take(&mut evaluator.reads));
                        next_prefix = Some((captured_prefix_shapes, captured_prefix_reads));
                        Ok((shapes, reads))
                    } else {
                        evaluator.execute_phase(&plan.suffix, true, true)?;
                        let mut shapes = prefix_shapes.clone();
                        shapes.append(&mut evaluator.shapes);
                        let mut reads = prefix_reads.clone();
                        reads.extend(std::mem::take(&mut evaluator.reads));
                        Ok((shapes, reads))
                    }
                })(
                );
                executed_nodes = std::mem::take(&mut evaluator.executed);
                node_errors = std::mem::take(&mut evaluator.errors);
                let mut execution_changed = false;
                if let Ok(mut current) = executed_worker.lock() {
                    if *current != executed_nodes {
                        current.clone_from(&executed_nodes);
                        execution_changed = true;
                    }
                }
                if let Ok(mut current) = node_errors_worker.lock() {
                    if *current != node_errors {
                        current.clone_from(&node_errors);
                        execution_changed = true;
                    }
                }
                if execution_changed {
                    execution_revision_worker.fetch_add(1, Ordering::Release);
                }
                match frame {
                    Ok((shapes, frame_reads)) => {
                        if let Some((next_prefix_shapes, next_prefix_reads)) = next_prefix {
                            prefix_shapes = next_prefix_shapes;
                            prefix_reads = next_prefix_reads;
                        }
                        overlay.set_shapes(shapes);
                        if let Ok(mut reads) = reads_worker.lock() {
                            if *reads != frame_reads {
                                *reads = frame_reads;
                                read_revision_worker.fetch_add(1, Ordering::Release);
                            }
                        }
                        if let Ok(mut status) = status_worker.lock() {
                            let next_status = if plan.has_loop {
                                "循环运行中"
                            } else {
                                "运行中"
                            };
                            if status.as_str() != next_status {
                                *status = next_status.to_owned();
                            }
                        }
                        first_pass = false;
                        if !plan.has_loop {
                            final_status = "流程执行完成".to_owned();
                            running_worker.store(false, Ordering::Release);
                            break;
                        }
                    }
                    Err(error) => {
                        if reconnect {
                            overlay.set_shapes(Vec::new());
                            if let Ok(mut reads) = reads_worker.lock()
                                && !reads.is_empty()
                            {
                                reads.clear();
                                read_revision_worker.fetch_add(1, Ordering::Release);
                            }
                        }
                        if plan.has_loop {
                            if let Ok(mut status) = status_worker.lock() {
                                *status = format!("等待重试：{error}");
                            }
                        } else {
                            final_status = format!("流程执行失败：{error}");
                            running_worker.store(false, Ordering::Release);
                            break;
                        }
                    }
                }
                thread::sleep(Duration::from_millis(16));
            }
            if let Ok(mut status) = status_worker.lock() {
                *status = final_status;
            }
        });
        Self {
            automation,
            running,
            status,
            reads,
            read_revision,
            executed,
            node_errors,
            execution_revision,
            graph_tx,
            thread: Some(thread),
        }
    }

    fn start_mixed(graph: Graph, overlay: Arc<SharedOverlay>) -> Self {
        let running = Arc::new(AtomicBool::new(false));
        let status = Arc::new(Mutex::new("运行中".to_owned()));
        let reads = Arc::new(Mutex::new(HashMap::new()));
        let read_revision = Arc::new(AtomicU64::new(0));
        let executed = Arc::new(Mutex::new(HashSet::new()));
        let node_errors = Arc::new(Mutex::new(HashMap::new()));
        let execution_revision = Arc::new(AtomicU64::new(0));
        let control = Arc::new(AtomicU8::new(automation::CONTROL_RUNNING));
        let progress = Arc::new(Mutex::new(automation::RunProgress {
            finished: false,
            ..Default::default()
        }));
        let (graph_tx, _graph_rx) = mpsc::channel();
        let worker_control = control.clone();
        let worker_progress = progress.clone();
        let worker_reads = reads.clone();
        let worker_read_revision = read_revision.clone();
        let worker_executed = executed.clone();
        let worker_errors = node_errors.clone();
        let worker_revision = execution_revision.clone();
        let worker_status = status.clone();
        let finish_control = control.clone();
        let worker = thread::spawn(move || {
            let result = (|| {
                graph.validate()?;
                if let Some(flow) = graph.kmauto_graph() {
                    flow.validate_embedded()?;
                }
                let projection = mixed_automation_graph(&graph);
                let roots = graph.nodes.iter().filter(|node| {
                    matches!(node.kind, NodeKind::Start)
                        || matches!(&node.kind, NodeKind::KMAuto(kind) if matches!(kind.as_ref(), km::NodeKind::Start))
                }).map(|node| node.id).collect();
                let mut cache = RuntimeCache {
                    processes: HashMap::new(),
                    modules: HashMap::new(),
                };
                let mut evaluator = RuntimeEvaluator {
                    graph: &graph,
                    cache: &mut cache,
                    values: HashMap::new(),
                    evaluating: HashSet::new(),
                    written: HashSet::new(),
                    shapes: Vec::new(),
                    reads: HashMap::new(),
                    executed: HashSet::new(),
                    errors: HashMap::new(),
                };
                let mut node_shapes = HashMap::new();
                let callback_control = worker_control.clone();
                automation::run_graph_linked(
                    projection,
                    worker_control,
                    worker_progress.clone(),
                    |id| {
                        if let Ok(mut nodes) = worker_executed.lock() {
                            nodes.insert(id);
                        }
                        worker_revision.fetch_add(1, Ordering::Release);
                    },
                    Some(roots),
                    |id| {
                        let node = graph.node(id).ok_or_else(|| format!("节点 {id} 不存在"))?;
                        if matches!(node.kind, NodeKind::KMAuto(_)) {
                            return Ok(None);
                        }
                        // Re-evaluate data and writes on each visit, including automation repeats.
                        evaluator.values.clear();
                        evaluator.written.clear();
                        let result = evaluator.execute_phase(&[id], true, true);
                        if let Ok(mut errors) = worker_errors.lock() {
                            errors.clone_from(&evaluator.errors);
                        }
                        worker_revision.fetch_add(1, Ordering::Release);
                        result?;
                        if node.kind.is_overlay() {
                            node_shapes.insert(id, std::mem::take(&mut evaluator.shapes));
                        }
                        overlay.set_shapes(
                            graph
                                .nodes
                                .iter()
                                .filter_map(|node| node_shapes.get(&node.id))
                                .flatten()
                                .cloned()
                                .collect(),
                        );
                        if let Ok(mut reads) = worker_reads.lock() {
                            if *reads != evaluator.reads {
                                reads.clone_from(&evaluator.reads);
                                worker_read_revision.fetch_add(1, Ordering::Release);
                            }
                        }
                        let mut targets = flow_targets(&graph, id);
                        if matches!(node.kind, NodeKind::Loop { .. }) {
                            // Schedule the next iteration behind all complete branches.
                            let (iteration, _) = collect_flow_order(&graph, targets.clone(), false);
                            for id in iteration {
                                node_shapes.remove(&id);
                            }
                            for _ in 0..4 {
                                if callback_control.load(Ordering::Acquire)
                                    == automation::CONTROL_STOPPED
                                {
                                    return Err("流程已停止".to_owned());
                                }
                                thread::sleep(Duration::from_millis(4));
                            }
                            targets.push(id);
                        }
                        Ok(Some(targets))
                    },
                )
            })();
            if let Ok(mut state) = worker_progress.lock() {
                state.finished = true;
                let stopped = finish_control.load(Ordering::Acquire) == automation::CONTROL_STOPPED;
                state.failed = result.is_err() && !stopped;
                state.message = if stopped {
                    "已停止".to_owned()
                } else {
                    result.err().unwrap_or_else(|| "流程执行完成".to_owned())
                };
                if let Ok(mut status) = worker_status.lock() {
                    *status = state.message.clone();
                }
            }
            worker_revision.fetch_add(1, Ordering::Release);
        });
        Self {
            automation: Some(AutomationRun {
                control,
                progress,
                executed: executed.clone(),
                worker: Some(worker),
            }),
            running,
            status,
            reads,
            read_revision,
            executed,
            node_errors,
            execution_revision,
            graph_tx,
            thread: None,
        }
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::Acquire)
            || self.automation.as_ref().is_some_and(AutomationRun::running)
    }

    pub fn status(&self) -> String {
        let mut status = self
            .status
            .lock()
            .map(|status| status.clone())
            .unwrap_or_else(|_| "运行状态不可用".to_owned());
        if let Some(run) = &self.automation {
            if let Ok(progress) = run.progress.lock() {
                if progress.failed || !progress.finished {
                    if status == "流程执行完成" || status == progress.message {
                        status.clear();
                    }
                    if !status.is_empty() {
                        status.push_str(" · ");
                    }
                    status.push_str("自动化：");
                    status.push_str(&progress.message);
                }
            }
        }
        status
    }

    pub fn read_bytes(&self, node_id: u64) -> Option<Vec<u8>> {
        self.reads
            .lock()
            .ok()
            .and_then(|reads| reads.get(&node_id).cloned())
    }

    pub fn sync_cv_results(
        &self,
        revision: &mut u64,
        results: &mut HashMap<u64, automation::CvMatchResult>,
    ) -> bool {
        if let Some(run) = &self.automation
            && let Ok(progress) = run.progress.lock()
            && progress.cv_revision != *revision
        {
            *revision = progress.cv_revision;
            results.clone_from(&progress.cv_results);
            return true;
        }
        false
    }

    pub fn read_revision(&self) -> u64 {
        self.read_revision.load(Ordering::Acquire)
    }

    pub fn execution_revision(&self) -> u64 {
        self.execution_revision.load(Ordering::Acquire)
    }

    pub fn executed_nodes(&self) -> HashSet<u64> {
        let mut executed = self
            .executed
            .lock()
            .map(|nodes| nodes.clone())
            .unwrap_or_default();
        if let Some(run) = &self.automation
            && let Ok(visited) = run.executed.lock()
        {
            executed.extend(visited.iter().copied());
        }
        executed
    }

    pub fn node_errors(&self) -> HashMap<u64, String> {
        let mut errors = self
            .node_errors
            .lock()
            .map(|errors| errors.clone())
            .unwrap_or_default();
        if let Some(run) = &self.automation
            && let Ok(progress) = run.progress.lock()
            && progress.failed
            && let Some(id) = progress.active_node
        {
            errors.insert(id, progress.message.clone());
        }
        errors
    }

    pub fn update_graph(&self, graph: Graph) -> bool {
        self.graph_tx.send(graph).is_ok()
    }

    pub fn stop(&mut self) {
        self.running.store(false, Ordering::Release);
        if let Some(mut run) = self.automation.take() {
            run.stop();
        }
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

fn has_mixed_flow(graph: &Graph) -> bool {
    graph.edges.iter().any(|edge| {
        edge.input == "flow"
            && graph
                .node(edge.from)
                .zip(graph.node(edge.to))
                .is_some_and(|(from, to)| {
                    matches!(from.kind, NodeKind::KMAuto(_))
                        != matches!(to.kind, NodeKind::KMAuto(_))
                })
    })
}

fn mixed_automation_graph(graph: &Graph) -> km::Graph {
    km::Graph {
        format_version: km::FLOW_FORMAT_VERSION,
        name: graph.name.clone(),
        next_id: graph.next_id,
        nodes: graph
            .nodes
            .iter()
            .map(|node| km::Node {
                id: node.id,
                x: node.x,
                y: node.y,
                width: 0.,
                height: 0.,
                kind: match &node.kind {
                    NodeKind::KMAuto(kind) => (**kind).clone(),
                    _ => km::NodeKind::Wait { milliseconds: 0 },
                },
            })
            .collect(),
        edges: graph
            .edges
            .iter()
            .map(|edge| km::Edge {
                from: edge.from,
                to: edge.to,
                input: edge.input.clone(),
                output: edge.output.clone(),
            })
            .collect(),
    }
}

fn flow_targets(graph: &Graph, node_id: u64) -> Vec<u64> {
    let Some(source) = graph.node(node_id) else {
        return Vec::new();
    };
    let outputs = source.kind.outputs();
    let mut targets = graph
        .edges
        .iter()
        .filter(|edge| {
            edge.from == node_id
                && edge.input == "flow"
                && outputs.iter().any(|port| {
                    port.name.as_ref() == edge.output && port.kind == crate::model::PortKind::Flow
                })
        })
        .filter_map(|edge| {
            outputs
                .iter()
                .position(|port| {
                    port.name.as_ref() == edge.output && port.kind == crate::model::PortKind::Flow
                })
                .map(|output_index| (output_index, edge.to))
        })
        .collect::<Vec<_>>();
    targets.sort_by(|left, right| {
        let left_node = graph.node(left.1);
        let right_node = graph.node(right.1);
        left.0
            .cmp(&right.0)
            .then_with(|| {
                left_node
                    .map(|node| node.y)
                    .unwrap_or(f32::MAX)
                    .total_cmp(&right_node.map(|node| node.y).unwrap_or(f32::MAX))
            })
            .then_with(|| {
                left_node
                    .map(|node| node.x)
                    .unwrap_or(f32::MAX)
                    .total_cmp(&right_node.map(|node| node.x).unwrap_or(f32::MAX))
            })
            .then_with(|| {
                left_node
                    .map(|node| node.id)
                    .unwrap_or(left.1)
                    .cmp(&right_node.map(|node| node.id).unwrap_or(right.1))
            })
    });
    targets.dedup();
    targets.into_iter().map(|(_, target)| target).collect()
}

fn collect_flow_order(graph: &Graph, roots: Vec<u64>, stop_at_loop: bool) -> (Vec<u64>, Vec<u64>) {
    let mut ordered = Vec::new();
    let mut visited = HashSet::new();
    let mut loops = Vec::new();
    let mut pending = roots;
    pending.reverse();
    while let Some(id) = pending.pop() {
        if !visited.insert(id) {
            continue;
        }
        ordered.push(id);
        if stop_at_loop
            && graph
                .node(id)
                .is_some_and(|node| matches!(node.kind, NodeKind::Loop { .. }))
        {
            loops.push(id);
            continue;
        }
        let mut targets = flow_targets(graph, id);
        targets.reverse();
        pending.extend(targets);
    }
    (ordered, loops)
}

fn execution_plan(graph: &Graph) -> ExecutionPlan {
    let mut starts = graph
        .nodes
        .iter()
        .filter(|node| matches!(node.kind, NodeKind::Start))
        .collect::<Vec<_>>();
    starts.sort_by(|left, right| {
        left.y
            .total_cmp(&right.y)
            .then_with(|| left.x.total_cmp(&right.x))
            .then_with(|| left.id.cmp(&right.id))
    });
    let (prefix, loops) = collect_flow_order(
        graph,
        starts.into_iter().map(|node| node.id).collect(),
        true,
    );
    let mut suffix_roots = Vec::new();
    for loop_node in &loops {
        suffix_roots.extend(flow_targets(graph, *loop_node));
    }
    let (suffix, _) = collect_flow_order(graph, suffix_roots, false);
    let suffix_set = suffix.iter().copied().collect::<HashSet<_>>();
    let prefix = prefix
        .into_iter()
        .filter(|id| !suffix_set.contains(id))
        .collect();

    ExecutionPlan {
        prefix,
        suffix,
        has_loop: !loops.is_empty(),
    }
}

impl RuntimeEvaluator<'_> {
    #[cfg(test)]
    fn frame(&mut self) -> Result<Vec<OverlayShape>, String> {
        self.graph.validate()?;
        let plan = execution_plan(self.graph);
        self.execute_phase(&plan.prefix, true, true)?;
        self.execute_phase(&plan.suffix, true, true)?;
        Ok(std::mem::take(&mut self.shapes))
    }

    fn execute_phase(
        &mut self,
        nodes: &[u64],
        execute_actions: bool,
        execute_overlays: bool,
    ) -> Result<(), String> {
        for id in nodes {
            let Some(node) = self.graph.node(*id) else {
                continue;
            };
            let is_control_flow = matches!(
                node.kind,
                NodeKind::Start | NodeKind::Loop { .. } | NodeKind::FlowDispatch { .. }
            );
            let is_action = matches!(
                node.kind,
                NodeKind::Process { .. }
                    | NodeKind::ResultDispatch { .. }
                    | NodeKind::HandleDispatch { .. }
                    | NodeKind::Module { .. }
                    | NodeKind::BaseFinder { .. }
                    | NodeKind::GameWindow
                    | NodeKind::ReadMemory { .. }
                    | NodeKind::MatrixFinder { .. }
                    | NodeKind::TargetFinder { .. }
                    | NodeKind::SelfFinder { .. }
                    | NodeKind::WorldToScreen { .. }
                    | NodeKind::WriteMemory { .. }
            );
            let is_overlay = node.kind.is_overlay();
            if is_control_flow {
                self.executed.insert(*id);
            }
            if execute_actions && is_action {
                self.execute_node(*id)?;
            }
            if execute_overlays && is_overlay {
                self.execute_node(*id)?;
            }
        }
        Ok(())
    }

    fn execute_node(&mut self, id: u64) -> Result<(), String> {
        match self.eval(id) {
            Ok(_) => {
                self.executed.insert(id);
                self.errors.remove(&id);
                Ok(())
            }
            Err(error) => {
                self.errors.insert(id, error.clone());
                Err(error)
            }
        }
    }

    fn eval(&mut self, id: u64) -> Result<Option<RuntimeValue>, String> {
        if let Some(value) = self.values.get(&id) {
            return Ok(Some(value.clone()));
        }
        let node = self
            .graph
            .node(id)
            .cloned()
            .ok_or_else(|| format!("节点 {id} 不存在"))?;
        if !self.evaluating.insert(id) {
            return Err(format!("节点 {id} 形成循环依赖"));
        }
        let result = self.eval_node(id, node);
        self.evaluating.remove(&id);
        let result = result?;
        if let Some(value) = &result {
            self.values.insert(id, value.clone());
        }
        Ok(result)
    }

    fn eval_node(
        &mut self,
        id: u64,
        node: crate::model::Node,
    ) -> Result<Option<RuntimeValue>, String> {
        let result = match node.kind {
            NodeKind::Start
            | NodeKind::KMAuto(_)
            | NodeKind::Loop { .. }
            | NodeKind::FlowDispatch { .. }
            | NodeKind::Group { .. }
            | NodeKind::Comment { .. } => None,
            NodeKind::Constant {
                value_type,
                value,
                count,
            } => Some(RuntimeValue::Bytes(encode_values(
                value_type, &value, count,
            )?)),
            NodeKind::Process { name, .. } => {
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
            NodeKind::HandleDispatch { .. } => {
                let handle_id = self.input_source(id, "handle")?;
                let Some(value @ RuntimeValue::Process { .. }) = self.eval(handle_id)? else {
                    return Err(format!("节点 {id} 的句柄输入无效"));
                };
                Some(value)
            }
            NodeKind::ResultDispatch { .. } => {
                let result_id = self.input_source(id, "result")?;
                self.eval(result_id)?
            }
            NodeKind::Module { module } => {
                let process_id = self.input_source(id, "process")?;
                let Some(RuntimeValue::Process { pid, .. }) = self.eval(process_id)? else {
                    return Err(format!("节点 {id} 的进程输入无效"));
                };
                Some(RuntimeValue::Base(self.cache.module(pid, &module)?.base))
            }
            NodeKind::BaseFinder { settings } => {
                let name = self.graph.process_name(id).ok_or("找基址未连接进程")?;
                let path = settings.applied_path(name)?;
                let RuntimeValue::Process { pid, handle } = self.process_for_base(id)? else {
                    return Err("找基址进程输入无效".into());
                };
                let module = self.cache.module(pid, &path.module)?;
                if path.rva >= module.size {
                    return Err("模块偏移已超出范围，请重新查找".into());
                }
                let address = path.resolve(HANDLE(handle as *mut _), module.base)?;
                self.reads.insert(id, address.to_le_bytes().to_vec());
                Some(RuntimeValue::Base(address))
            }
            NodeKind::GameWindow => {
                let process_id = self.input_source(id, "process")?;
                let Some(RuntimeValue::Process { pid, .. }) = self.eval(process_id)? else {
                    return Err(format!("节点 {id} 的进程输入无效"));
                };
                let hwnd = hack::find_winhwnd_by_pid(pid)
                    .ok_or_else(|| format!("进程 {pid} 没有可见游戏窗口"))?;
                let info = hack::get_window_info(Some(hwnd))
                    .ok_or_else(|| "读取游戏窗口信息失败".to_owned())?;
                let width = (info.rcClient.right - info.rcClient.left).max(1) as f32;
                let height = (info.rcClient.bottom - info.rcClient.top).max(1) as f32;
                let (screen_width, screen_height) =
                    hack::get_screen_size().ok_or_else(|| "读取桌面尺寸失败".to_owned())?;
                Some(RuntimeValue::Window {
                    x: info.rcClient.left as f32,
                    y: info.rcClient.top as f32,
                    width,
                    height,
                    screen_width: screen_width as f32,
                    screen_height: screen_height as f32,
                })
            }
            NodeKind::ReadMemory {
                address,
                offsets,
                size,
                value_type,
                count,
            } => {
                let (handle, base) = self.memory_context(id)?;
                let offsets = parse_offsets(&offsets)?;
                let address = usize::try_from(address).map_err(|_| "地址超出当前架构范围")?;
                let count = count.max(1) as usize;
                let read_size = value_type
                    .element_size()
                    .saturating_mul(count)
                    .max(size as usize)
                    .max(READ_BUFFER_BYTES);
                let (_, bytes) = hack::read_memory_chain_bytes(
                    HANDLE(handle as *mut _),
                    base,
                    &combine_offsets(address, &offsets),
                    Some(read_size),
                )?;
                self.reads.insert(id, bytes.clone());
                Some(RuntimeValue::Bytes(bytes))
            }
            NodeKind::WorldToScreen { width, height } => {
                let world_id = self.input_source(id, "world")?;
                let matrix_id = self.input_source(id, "matrix")?;
                let window_id = self.input_source(id, "window")?;
                let Some(RuntimeValue::Bytes(world_bytes)) = self.eval(world_id)? else {
                    return Err(format!("节点 {id} 的世界坐标输入无效"));
                };
                let Some(RuntimeValue::Bytes(matrix_bytes)) = self.eval(matrix_id)? else {
                    return Err(format!("节点 {id} 的相机矩阵输入无效"));
                };
                let Some(RuntimeValue::Window {
                    x: window_x,
                    y: window_y,
                    width: window_width,
                    height: window_height,
                    screen_width,
                    screen_height,
                }) = self.eval(window_id)?
                else {
                    return Err(format!("节点 {id} 的窗口输入无效"));
                };
                let Some(world) = read_f32_values(&world_bytes, 3) else {
                    return Err(format!("节点 {id} 的世界坐标至少需要 3 个 f32"));
                };
                let Some(matrix) = read_f32_values(&matrix_bytes, 16) else {
                    return Err(format!("节点 {id} 的相机矩阵至少需要 16 个 f32"));
                };
                let world = [world[0], world[1], world[2]];
                let matrix: [f32; 16] = matrix[..16]
                    .try_into()
                    .map_err(|_| format!("节点 {id} 的相机矩阵无效"))?;
                let Some([screen_x, screen_y]) =
                    hack::world_to_screen(world, matrix, window_width, window_height)
                else {
                    return Ok(Some(RuntimeValue::Bytes(Vec::new())));
                };
                if screen_x < 0.0
                    || screen_y < 0.0
                    || screen_x > window_width
                    || screen_y > window_height
                {
                    return Ok(Some(RuntimeValue::Bytes(Vec::new())));
                }
                let x = (window_x + screen_x - width / 2.0) / screen_width * 100.0;
                let y = (window_y + screen_y - height / 2.0) / screen_height * 100.0;
                let box_width = width / screen_width * 100.0;
                let box_height = height / screen_height * 100.0;
                Some(RuntimeValue::Bytes(
                    [x, y, box_width, box_height]
                        .into_iter()
                        .flat_map(f32::to_le_bytes)
                        .collect(),
                ))
            }
            NodeKind::MatrixFinder { address, offsets } => {
                Some(self.read_finder(id, address, &offsets, 64)?)
            }
            NodeKind::TargetFinder {
                address, offsets, ..
            }
            | NodeKind::SelfFinder { address, offsets } => {
                Some(self.read_finder(id, address, &offsets, 12)?)
            }
            NodeKind::WriteMemory {
                address,
                offsets,
                value_type,
                value,
            } => {
                if self.written.contains(&id) {
                    return Ok(None);
                }
                let (handle, base) = self.memory_context(id)?;
                let data = encode_value(value_type, &value)?;
                let offsets = parse_offsets(&offsets)?;
                let address = usize::try_from(address).map_err(|_| "地址超出当前架构范围")?;
                hack::write_memory_chain(
                    HANDLE(handle as *mut _),
                    base,
                    &combine_offsets(address, &offsets),
                    &data,
                )?;
                self.written.insert(id);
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
                    let Some(RuntimeValue::Bytes(bytes)) = self.eval(source)? else {
                        return Ok(None);
                    };
                    let Some(values) = read_f32_values(&bytes, 4) else {
                        return Ok(None);
                    };
                    Some(values)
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
            NodeKind::FillRect {
                x,
                y,
                width,
                height,
                color,
            } => {
                self.shapes.push(OverlayShape::FillRect {
                    x: x.clamp(0.0, 100.0),
                    y: y.clamp(0.0, 100.0),
                    width: width.clamp(0.1, 100.0),
                    height: height.clamp(0.1, 100.0),
                    color,
                });
                None
            }
            NodeKind::LineOverlay {
                x1,
                y1,
                x2,
                y2,
                thickness,
                color,
            } => {
                self.shapes.push(OverlayShape::Line {
                    x1: x1.clamp(0.0, 100.0),
                    y1: y1.clamp(0.0, 100.0),
                    x2: x2.clamp(0.0, 100.0),
                    y2: y2.clamp(0.0, 100.0),
                    thickness: thickness.clamp(0.5, 64.0),
                    color,
                });
                None
            }
            NodeKind::CurveOverlay {
                points,
                thickness,
                color,
            } => {
                let control_points = parse_curve_points(&points)
                    .map_err(|error| format!("节点 {id} 的曲线无效：{error}"))?;
                self.shapes.push(OverlayShape::Curve {
                    points: sample_catmull_rom(&control_points),
                    thickness: thickness.clamp(0.5, 64.0),
                    color,
                });
                None
            }
            NodeKind::CircleOverlay {
                x,
                y,
                radius,
                filled,
                color,
            } => {
                self.shapes.push(OverlayShape::Circle {
                    x: x.clamp(0.0, 100.0),
                    y: y.clamp(0.0, 100.0),
                    radius: radius.clamp(0.5, 100.0),
                    filled,
                    color,
                });
                None
            }
            NodeKind::TextOverlay {
                x,
                y,
                size,
                text,
                color,
            } => {
                self.shapes.push(OverlayShape::Text {
                    x: x.clamp(0.0, 100.0),
                    y: y.clamp(0.0, 100.0),
                    size: size.clamp(6.0, 256.0),
                    text,
                    color,
                });
                None
            }
            NodeKind::ImageOverlay {
                x,
                y,
                width,
                height,
                path,
                alpha,
            } => {
                self.shapes.push(OverlayShape::Image {
                    x: x.clamp(0.0, 100.0),
                    y: y.clamp(0.0, 100.0),
                    width: width.clamp(0.1, 100.0),
                    height: height.clamp(0.1, 100.0),
                    path,
                    alpha: alpha.clamp(0.0, 100.0),
                });
                None
            }
        };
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

    fn read_finder(
        &mut self,
        id: u64,
        address: u64,
        offsets: &str,
        size: usize,
    ) -> Result<RuntimeValue, String> {
        let (handle, base) = self.memory_context(id)?;
        let chain = if self.graph.locator_for(id).is_some() {
            vec![0]
        } else {
            if address == 0 {
                return Err(format!("节点 {id} 尚未选择地址"));
            }
            combine_offsets(
                usize::try_from(address).map_err(|_| "地址超出范围")?,
                &parse_offsets(offsets)?,
            )
        };
        let (_, bytes) =
            hack::read_memory_chain_bytes(HANDLE(handle as *mut _), base, &chain, Some(size))?;
        self.reads.insert(id, bytes.clone());
        Ok(RuntimeValue::Bytes(bytes))
    }

    fn memory_context(&mut self, node_id: u64) -> Result<(usize, usize), String> {
        if self.graph.locator_for(node_id).is_none()
            && let Some(handle_id) = self.incoming(node_id, "handle")
        {
            return match self.eval(handle_id)? {
                Some(RuntimeValue::Process { handle, .. }) => Ok((handle, 0)),
                _ => Err(format!("节点 {node_id} 的句柄输入无效")),
            };
        }
        if let Some(source_id) = self.incoming(node_id, "base") {
            return match self.eval(source_id)? {
                Some(RuntimeValue::Process { handle, .. }) => Ok((handle, 0)),
                Some(RuntimeValue::Base(base)) => {
                    let RuntimeValue::Process { handle, .. } = self.process_for_base(source_id)?
                    else {
                        return Err("进程输入无效".to_owned());
                    };
                    Ok((handle, base))
                }
                _ => Err(format!("节点 {node_id} 的地址输入无效")),
            };
        }
        Err(format!("节点 {node_id} 缺少句柄或地址输入"))
    }
}

fn parse_offsets(text: &str) -> Result<Vec<usize>, String> {
    if text.trim().is_empty() {
        return Ok(Vec::new());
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

fn read_f32_values(bytes: &[u8], count: usize) -> Option<Vec<f32>> {
    if bytes.len() < count.saturating_mul(4) {
        return None;
    }
    let values = (0..count)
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

fn encode_values(value_type: ValueType, text: &str, count: u32) -> Result<Vec<u8>, String> {
    let values = text
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>();
    let Some(first) = values.first().copied() else {
        return Err("常量值不能为空".to_owned());
    };
    let count = count.clamp(1, 16) as usize;
    let element_size = value_type.element_size();
    let mut bytes = Vec::with_capacity(element_size.saturating_mul(count));
    for index in 0..count {
        let value = values.get(index).copied().unwrap_or(first);
        bytes.extend(encode_value(value_type, value)?);
    }
    Ok(bytes)
}

pub fn stop(runtime: &mut Option<RuntimeHandle>) {
    if let Some(mut runtime) = runtime.take() {
        runtime.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    #[test]
    fn mixed_cv_result_survives_short_run_and_is_polled_once() {
        let root = std::env::temp_dir().join(format!("hackstudio-cv-test-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let template = image::GrayImage::from_raw(2, 2, vec![0, 255, 255, 0]).unwrap();
        let mut scene = image::GrayImage::new(20, 18);
        image::imageops::replace(&mut scene, &template, 11, 9);
        let template_path = root.join("template.png");
        let scene_path = root.join("scene.png");
        template.save(&template_path).unwrap();
        scene.save(&scene_path).unwrap();
        let mut graph = Graph::new();
        let mut add = |kind| graph.add_node(NodeKind::KMAuto(Box::new(kind)), 0., 0.);
        let cv = add(km::NodeKind::FindImage {
            template_path: template_path.to_string_lossy().into_owned(),
            threshold: 0.99,
        });
        let source = add(km::NodeKind::ImageInput {
            path: scene_path.to_string_lossy().into_owned(),
        });
        let found = add(km::NodeKind::Stop);
        let missed = add(km::NodeKind::Stop);
        connect_flow(&mut graph, 1, "next", cv);
        connect_flow(&mut graph, cv, "found", found);
        connect_flow(&mut graph, cv, "not_found", missed);
        graph.edges.push(crate::model::Edge {
            from: source,
            output: "image".into(),
            to: cv,
            input: "scene".into(),
        });
        let runtime = RuntimeHandle::start(graph.clone(), SharedOverlay::new(&graph));
        let before = Instant::now();
        while runtime.is_running() && before.elapsed() < Duration::from_secs(4) {
            thread::sleep(Duration::from_millis(5));
        }
        std::fs::remove_file(template_path).unwrap();
        std::fs::remove_file(scene_path).unwrap();
        std::fs::remove_dir(root).unwrap();
        assert!(!runtime.is_running(), "{}", runtime.status());
        let mut revision = 0;
        let mut results = HashMap::new();
        assert!(
            runtime.sync_cv_results(&mut revision, &mut results),
            "{}",
            runtime.status()
        );
        assert!(results[&cv].matched);
        assert_eq!(results[&cv].position, Some((12, 10)));
        assert_eq!(results[&cv].score, Some(1.));
        assert!(runtime.executed_nodes().contains(&found));
        assert!(!runtime.executed_nodes().contains(&missed));
        assert!(!runtime.sync_cv_results(&mut revision, &mut results));
    }

    #[test]
    fn automation_runs_once_alongside_native_start_and_reports_visited_nodes() {
        let mut graph = Graph::new();
        let start = graph.add_node(NodeKind::KMAuto(Box::new(km::NodeKind::Start)), 0., 0.);
        let wait = graph.add_node(
            NodeKind::KMAuto(Box::new(km::NodeKind::Wait { milliseconds: 5 })),
            300.,
            0.,
        );
        graph.edges.push(crate::model::Edge {
            from: start,
            to: wait,
            output: "next".into(),
            input: "flow".into(),
        });
        let overlay = SharedOverlay::new(&graph);
        let runtime = RuntimeHandle::start(graph, overlay);
        let before = Instant::now();
        while runtime.is_running() && before.elapsed() < Duration::from_secs(3) {
            thread::sleep(Duration::from_millis(5));
        }
        assert!(!runtime.is_running(), "{}", runtime.status());
        assert!(
            runtime
                .executed_nodes()
                .is_superset(&HashSet::from([start, wait])),
            "{}",
            runtime.status()
        );
        assert!(runtime.node_errors().is_empty());
    }

    fn connect_flow(graph: &mut Graph, from: u64, output: &str, to: u64) {
        graph.edges.push(crate::model::Edge {
            from,
            to,
            output: output.into(),
            input: "flow".into(),
        });
    }

    fn await_completion(runtime: &RuntimeHandle) {
        let before = Instant::now();
        while runtime.is_running() && before.elapsed() < Duration::from_secs(3) {
            thread::sleep(Duration::from_millis(2));
        }
        assert!(!runtime.is_running(), "{}", runtime.status());
        assert!(
            runtime.node_errors().is_empty(),
            "{:?}",
            runtime.node_errors()
        );
    }

    #[test]
    fn mixed_flow_waits_then_writes_and_reads_own_process_memory() {
        let _exclusive = crate::TEST_EXE_LOCK.lock().unwrap();
        let mut memory = Box::new([7u32; 16]);
        let address = memory.as_mut_ptr() as u64;
        let mut graph = Graph::new();
        let process = graph.add_node(
            NodeKind::Process {
                name: std::env::current_exe()
                    .unwrap()
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
                handle_outputs: 1,
            },
            0.,
            0.,
        );
        let wait = graph.add_node(
            NodeKind::KMAuto(Box::new(km::NodeKind::Wait { milliseconds: 100 })),
            0.,
            0.,
        );
        let write = graph.add_node(
            NodeKind::WriteMemory {
                address,
                offsets: String::new(),
                value_type: ValueType::U32,
                value: "42".into(),
            },
            0.,
            0.,
        );
        let wait_after = graph.add_node(
            NodeKind::KMAuto(Box::new(km::NodeKind::Wait { milliseconds: 1 })),
            0.,
            0.,
        );
        let read = graph.add_node(
            NodeKind::ReadMemory {
                address,
                offsets: String::new(),
                size: 4,
                value_type: ValueType::U32,
                count: 1,
            },
            0.,
            0.,
        );
        for (from, to) in [
            (1, process),
            (process, wait),
            (wait, write),
            (write, wait_after),
            (wait_after, read),
        ] {
            connect_flow(&mut graph, from, "next", to);
        }
        for to in [write, read] {
            graph.edges.push(crate::model::Edge {
                from: process,
                to,
                output: "process".into(),
                input: "base".into(),
            });
        }
        graph.validate().unwrap();
        let loaded: Graph = serde_json::from_slice(&serde_json::to_vec(&graph).unwrap()).unwrap();
        assert_eq!(loaded, graph);
        let mut runtime = RuntimeHandle::start(graph.clone(), SharedOverlay::new(&graph));
        let before = Instant::now();
        while !runtime.executed_nodes().contains(&wait) && before.elapsed() < Duration::from_secs(2)
        {
            thread::sleep(Duration::from_millis(1));
        }
        assert!(!runtime.executed_nodes().contains(&write));
        await_completion(&runtime);
        assert_eq!(
            &runtime.read_bytes(read).unwrap()[..4],
            &42u32.to_le_bytes()
        );
        runtime.stop();
        assert_eq!(memory[0], 42);
    }

    #[test]
    fn mixed_dispatch_finishes_repeat_body_before_next_branch() {
        let mut graph = Graph::new();
        let dispatch = graph.add_node(NodeKind::FlowDispatch { outputs: 2 }, 0., 0.);
        let repeat = graph.add_node(
            NodeKind::KMAuto(Box::new(km::NodeKind::Repeat { count: 2 })),
            0.,
            0.,
        );
        let body = graph.add_node(NodeKind::FlowDispatch { outputs: 2 }, 0., 0.);
        let wait = || NodeKind::KMAuto(Box::new(km::NodeKind::Wait { milliseconds: 0 }));
        let a = graph.add_node(wait(), 0., 0.);
        let b = graph.add_node(wait(), 0., 0.);
        let done = graph.add_node(wait(), 0., 0.);
        let tail = graph.add_node(wait(), 0., 0.);
        for (from, output, to) in [
            (1, "next", dispatch),
            (dispatch, "next", repeat),
            (dispatch, "next_2", tail),
            (repeat, "body", body),
            (repeat, "done", done),
            (body, "next", a),
            (body, "next_2", b),
        ] {
            connect_flow(&mut graph, from, output, to);
        }
        graph.validate().unwrap();
        let mut trace = Vec::new();
        automation::run_graph_linked(
            mixed_automation_graph(&graph),
            Arc::new(AtomicU8::new(automation::CONTROL_RUNNING)),
            Arc::new(Mutex::new(Default::default())),
            |id| trace.push(id),
            Some(vec![1]),
            |id| {
                Ok(
                    if matches!(graph.node(id).unwrap().kind, NodeKind::KMAuto(_)) {
                        None
                    } else {
                        Some(flow_targets(&graph, id))
                    },
                )
            },
        )
        .unwrap();
        assert_eq!(
            trace,
            vec![
                1, dispatch, repeat, body, a, b, repeat, body, a, b, repeat, done, tail
            ]
        );
    }

    #[test]
    fn mixed_repeat_replaces_overlay_instead_of_accumulating_shapes() {
        let mut graph = Graph::new();
        let repeat = graph.add_node(
            NodeKind::KMAuto(Box::new(km::NodeKind::Repeat { count: 3 })),
            0.,
            0.,
        );
        let draw = graph.add_node(
            NodeKind::Crosshair {
                size: 8.,
                color: 0xffffff,
            },
            0.,
            0.,
        );
        let done = graph.add_node(
            NodeKind::KMAuto(Box::new(km::NodeKind::Wait { milliseconds: 0 })),
            0.,
            0.,
        );
        connect_flow(&mut graph, 1, "next", repeat);
        connect_flow(&mut graph, repeat, "body", draw);
        connect_flow(&mut graph, repeat, "done", done);
        let overlay = SharedOverlay::new(&graph);
        let runtime = RuntimeHandle::start(graph, overlay.clone());
        await_completion(&runtime);
        assert!(runtime.executed_nodes().contains(&done));
        assert_eq!(overlay.shapes().len(), 1);
    }

    #[test]
    fn mixed_native_loop_runs_other_start_and_stops_interruptibly() {
        let mut graph = Graph::new();
        let loop_id = graph.add_node(NodeKind::Loop { outputs: 1 }, 0., 0.);
        let wait = graph.add_node(
            NodeKind::KMAuto(Box::new(km::NodeKind::Wait { milliseconds: 5 })),
            0.,
            0.,
        );
        let start = graph.add_node(NodeKind::KMAuto(Box::new(km::NodeKind::Start)), 0., 0.);
        let other = graph.add_node(
            NodeKind::KMAuto(Box::new(km::NodeKind::Wait { milliseconds: 0 })),
            0.,
            0.,
        );
        connect_flow(&mut graph, 1, "next", loop_id);
        connect_flow(&mut graph, loop_id, "next", wait);
        connect_flow(&mut graph, start, "next", other);
        let mut runtime = RuntimeHandle::start(graph.clone(), SharedOverlay::new(&graph));
        let before = Instant::now();
        while !runtime.executed_nodes().contains(&other)
            && before.elapsed() < Duration::from_secs(2)
        {
            thread::sleep(Duration::from_millis(2));
        }
        assert!(runtime.executed_nodes().contains(&other));
        assert!(runtime.is_running());
        let stop = Instant::now();
        runtime.stop();
        assert!(stop.elapsed() < Duration::from_secs(1));
        assert!(!runtime.is_running());
        assert!(runtime.node_errors().is_empty());
    }

    #[test]
    fn parses_hex_offsets_and_values() {
        assert_eq!(parse_offsets("0x10, 32").unwrap(), vec![16, 32]);
        assert!(parse_offsets("  ").unwrap().is_empty());
        assert_eq!(
            encode_value(ValueType::U32, "100").unwrap(),
            100u32.to_le_bytes()
        );
    }

    #[test]
    fn frame_errors_do_not_end_the_run() {
        let mut graph = Graph::new();
        let loop_node = graph.add_node(NodeKind::Loop { outputs: 1 }, 0.0, 0.0);
        graph.edges.push(crate::model::Edge {
            from: 1,
            output: "next".to_owned(),
            to: loop_node,
            input: "flow".to_owned(),
        });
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

    #[test]
    fn frame_errors_end_a_flow_without_loop() {
        let mut graph = Graph::new();
        let process = graph.add_node(
            NodeKind::Process {
                name: "__hackstudio_missing_process__".to_owned(),
                handle_outputs: 1,
            },
            0.0,
            0.0,
        );
        graph.edges.push(crate::model::Edge {
            from: 1,
            output: "next".to_owned(),
            to: process,
            input: "flow".to_owned(),
        });
        let overlay = SharedOverlay::new(&graph);
        let mut runtime = RuntimeHandle::start(graph, overlay);

        thread::sleep(Duration::from_millis(50));

        assert!(!runtime.is_running());
        assert!(runtime.status().starts_with("流程执行失败："));
        assert!(
            runtime
                .node_errors()
                .get(&process)
                .is_some_and(|error| error.contains("未找到进程"))
        );
        runtime.stop();
    }

    #[test]
    fn flow_without_loop_completes_after_one_pass() {
        let mut graph = Graph::new();
        let crosshair = graph.add_node(
            NodeKind::Crosshair {
                size: 18.0,
                color: 0x59C98E,
            },
            0.0,
            0.0,
        );
        graph.edges.push(crate::model::Edge {
            from: 1,
            output: "next".to_owned(),
            to: crosshair,
            input: "flow".to_owned(),
        });
        let overlay = SharedOverlay::new(&graph);
        let mut runtime = RuntimeHandle::start(graph, overlay);

        thread::sleep(Duration::from_millis(50));

        assert!(!runtime.is_running());
        assert_eq!(runtime.status(), "流程执行完成");
        assert!(runtime.executed_nodes().contains(&1));
        assert!(runtime.executed_nodes().contains(&crosshair));
        assert!(runtime.node_errors().is_empty());
        runtime.stop();
    }

    #[test]
    fn loop_node_keeps_running_until_stopped() {
        let mut graph = Graph::new();
        let loop_node = graph.add_node(NodeKind::Loop { outputs: 1 }, 0.0, 0.0);
        let crosshair = graph.add_node(
            NodeKind::Crosshair {
                size: 18.0,
                color: 0x59C98E,
            },
            0.0,
            0.0,
        );
        graph.edges.push(crate::model::Edge {
            from: 1,
            output: "next".to_owned(),
            to: loop_node,
            input: "flow".to_owned(),
        });
        graph.edges.push(crate::model::Edge {
            from: loop_node,
            output: "next".to_owned(),
            to: crosshair,
            input: "flow".to_owned(),
        });
        let overlay = SharedOverlay::new(&graph);
        let mut runtime = RuntimeHandle::start(graph, overlay);

        thread::sleep(Duration::from_millis(50));

        assert!(runtime.is_running());
        runtime.stop();
        assert_eq!(runtime.status(), "已停止");
    }

    #[test]
    fn unchanged_loop_does_not_request_canvas_or_overlay_redraws() {
        let mut graph = Graph::new();
        let loop_node = graph.add_node(NodeKind::Loop { outputs: 1 }, 0.0, 0.0);
        let crosshair = graph.add_node(
            NodeKind::Crosshair {
                size: 18.0,
                color: 0x59C98E,
            },
            0.0,
            0.0,
        );
        for (from, output, to) in [(1, "next", loop_node), (loop_node, "next", crosshair)] {
            graph.edges.push(crate::model::Edge {
                from,
                output: output.to_owned(),
                to,
                input: "flow".to_owned(),
            });
        }
        let overlay = SharedOverlay::new(&graph);
        let expected_shapes = overlay.shapes();
        overlay.set_shapes(Vec::new());
        let mut runtime = RuntimeHandle::start(graph.clone(), overlay.clone());
        let deadline = Instant::now() + Duration::from_secs(2);
        // 状态在形状发布后更新，避免只等待执行 revision 时抢在首帧发布前取样。
        while runtime.status() != "循环运行中" {
            assert!(Instant::now() < deadline, "循环没有开始执行");
            thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(overlay.shapes(), expected_shapes);
        let execution_revision = runtime.execution_revision();
        let overlay_revision = overlay.revision();
        thread::sleep(Duration::from_millis(80));
        assert!(runtime.is_running());
        assert_eq!(runtime.execution_revision(), execution_revision);
        assert_eq!(runtime.read_revision(), 0);
        assert_eq!(overlay.revision(), overlay_revision);

        // 图仍然会重新校验；错误及恢复都应传给界面。
        let valid_graph = graph.clone();
        graph.nodes.push(graph.nodes[0].clone());
        assert!(runtime.update_graph(graph));
        while !runtime.status().starts_with("等待重试：") {
            assert!(Instant::now() < deadline, "图修改后没有重新校验");
            thread::sleep(Duration::from_millis(5));
        }
        assert!(runtime.update_graph(valid_graph));
        while runtime.status() != "循环运行中" {
            assert!(Instant::now() < deadline, "修复图后循环没有恢复");
            thread::sleep(Duration::from_millis(5));
        }
        runtime.stop();
    }

    #[test]
    fn updated_drawing_parameters_apply_while_looping() {
        let mut graph = Graph::new();
        let loop_node = graph.add_node(NodeKind::Loop { outputs: 1 }, 0.0, 0.0);
        let crosshair = graph.add_node(
            NodeKind::Crosshair {
                size: 18.0,
                color: 0x59C98E,
            },
            0.0,
            100.0,
        );
        graph.edges.push(crate::model::Edge {
            from: 1,
            output: "next".to_owned(),
            to: loop_node,
            input: "flow".to_owned(),
        });
        graph.edges.push(crate::model::Edge {
            from: loop_node,
            output: "next".to_owned(),
            to: crosshair,
            input: "flow".to_owned(),
        });
        let overlay = SharedOverlay::new(&graph);
        let mut runtime = RuntimeHandle::start(graph.clone(), overlay.clone());

        if let Some(node) = graph.node_mut(crosshair) {
            node.kind = NodeKind::Crosshair {
                size: 42.0,
                color: 0x59C98E,
            };
        }
        assert!(runtime.update_graph(graph));

        let deadline = Instant::now() + Duration::from_secs(1);
        loop {
            let updated = overlay.shapes().iter().any(|shape| {
                matches!(
                    shape,
                    OverlayShape::Crosshair { size, .. } if (*size - 42.0).abs() < f32::EPSILON
                )
            });
            if updated {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "运行中修改绘制尺寸后未更新叠加层"
            );
            thread::sleep(Duration::from_millis(10));
        }
        runtime.stop();
    }

    #[test]
    fn loop_outputs_execute_in_port_order() {
        let mut graph = Graph::new();
        let loop_node = graph.add_node(NodeKind::Loop { outputs: 2 }, 0.0, 100.0);
        let bottom = graph.add_node(
            NodeKind::Crosshair {
                size: 18.0,
                color: 0x59C98E,
            },
            0.0,
            400.0,
        );
        let top = graph.add_node(
            NodeKind::Crosshair {
                size: 18.0,
                color: 0x59C98E,
            },
            0.0,
            200.0,
        );
        graph.edges.push(crate::model::Edge {
            from: 1,
            output: "next".to_owned(),
            to: loop_node,
            input: "flow".to_owned(),
        });
        graph.edges.push(crate::model::Edge {
            from: loop_node,
            output: "next".to_owned(),
            to: bottom,
            input: "flow".to_owned(),
        });
        graph.edges.push(crate::model::Edge {
            from: loop_node,
            output: "next_2".to_owned(),
            to: top,
            input: "flow".to_owned(),
        });

        let plan = execution_plan(&graph);
        assert_eq!(plan.suffix, vec![bottom, top]);
    }

    #[test]
    fn flow_dispatch_outputs_execute_in_port_order() {
        let mut graph = Graph::new();
        let dispatch = graph.add_node(NodeKind::FlowDispatch { outputs: 3 }, 0.0, 100.0);
        let third = graph.add_node(
            NodeKind::Crosshair {
                size: 18.0,
                color: 0x59C98E,
            },
            0.0,
            100.0,
        );
        let first = graph.add_node(
            NodeKind::Crosshair {
                size: 18.0,
                color: 0x59C98E,
            },
            0.0,
            400.0,
        );
        let second = graph.add_node(
            NodeKind::Crosshair {
                size: 18.0,
                color: 0x59C98E,
            },
            0.0,
            200.0,
        );
        graph.edges.push(crate::model::Edge {
            from: 1,
            output: "next".to_owned(),
            to: dispatch,
            input: "flow".to_owned(),
        });
        graph.edges.push(crate::model::Edge {
            from: dispatch,
            output: "next_3".to_owned(),
            to: third,
            input: "flow".to_owned(),
        });
        graph.edges.push(crate::model::Edge {
            from: dispatch,
            output: "next".to_owned(),
            to: first,
            input: "flow".to_owned(),
        });
        graph.edges.push(crate::model::Edge {
            from: dispatch,
            output: "next_2".to_owned(),
            to: second,
            input: "flow".to_owned(),
        });

        let plan = execution_plan(&graph);
        assert_eq!(plan.prefix, vec![1, dispatch, first, second, third]);
    }

    #[test]
    fn handle_dispatch_passes_the_same_process_handle() {
        let mut graph = Graph::new();
        let process = graph.add_node(
            NodeKind::Process {
                name: "game.exe".to_owned(),
                handle_outputs: 1,
            },
            0.0,
            0.0,
        );
        let dispatch = graph.add_node(NodeKind::HandleDispatch { outputs: 12 }, 0.0, 100.0);
        graph.edges.push(crate::model::Edge {
            from: process,
            output: "process".to_owned(),
            to: dispatch,
            input: "handle".to_owned(),
        });
        let mut cache = RuntimeCache {
            processes: HashMap::from([("game.exe".to_owned(), (321, 0x456))]),
            modules: HashMap::new(),
        };
        let mut evaluator = evaluator_for(&graph, &mut cache);

        let value = evaluator.eval(dispatch).unwrap();
        assert!(matches!(
            value,
            Some(RuntimeValue::Process {
                pid: 321,
                handle: 0x456
            })
        ));
    }

    #[test]
    fn result_dispatch_passes_the_same_value() {
        let mut graph = Graph::new();
        let source = graph.add_node(
            NodeKind::ReadMemory {
                address: 0,
                offsets: "0".to_owned(),
                size: 4,
                value_type: ValueType::F32,
                count: 1,
            },
            0.0,
            0.0,
        );
        let dispatch = graph.add_node(NodeKind::ResultDispatch { outputs: 3 }, 0.0, 100.0);
        graph.edges.push(crate::model::Edge {
            from: source,
            output: "value".to_owned(),
            to: dispatch,
            input: "result".to_owned(),
        });
        let mut cache = RuntimeCache {
            processes: HashMap::new(),
            modules: HashMap::new(),
        };
        let mut evaluator = evaluator_for(&graph, &mut cache);
        evaluator
            .values
            .insert(source, RuntimeValue::Bytes(vec![1, 2, 3, 4]));

        let value = evaluator.eval(dispatch).unwrap();
        assert!(matches!(value, Some(RuntimeValue::Bytes(bytes)) if bytes == vec![1, 2, 3, 4]));
    }

    #[test]
    fn constant_node_outputs_the_selected_value_type() {
        let mut graph = Graph::new();
        let constant = graph.add_node(
            NodeKind::Constant {
                value_type: ValueType::F32,
                value: "12.5".to_owned(),
                count: 3,
            },
            0.0,
            0.0,
        );
        let mut cache = RuntimeCache {
            processes: HashMap::new(),
            modules: HashMap::new(),
        };
        let mut evaluator = evaluator_for(&graph, &mut cache);

        let value = evaluator.eval(constant).unwrap();
        assert!(matches!(
            value,
            Some(RuntimeValue::Bytes(bytes))
                if bytes == [12.5f32, 12.5, 12.5]
                    .into_iter()
                    .flat_map(f32::to_le_bytes)
                    .collect::<Vec<_>>()
        ));
    }

    #[test]
    fn world_to_screen_drives_dynamic_box_position() {
        let mut graph = Graph::new();
        let window = graph.add_node(NodeKind::GameWindow, 0.0, 0.0);
        let world = graph.add_node(
            NodeKind::ReadMemory {
                address: 0,
                offsets: "0".to_owned(),
                size: 12,
                value_type: ValueType::F32,
                count: 3,
            },
            0.0,
            0.0,
        );
        let matrix = graph.add_node(
            NodeKind::ReadMemory {
                address: 0,
                offsets: "0".to_owned(),
                size: 64,
                value_type: ValueType::F32,
                count: 16,
            },
            0.0,
            0.0,
        );
        let projection = graph.add_node(
            NodeKind::WorldToScreen {
                width: 50.0,
                height: 100.0,
            },
            0.0,
            0.0,
        );
        let overlay = graph.add_node(
            NodeKind::BoxOverlay {
                x: 0.0,
                y: 0.0,
                width: 1.0,
                height: 1.0,
                color: 0xFF375FAD,
            },
            0.0,
            0.0,
        );
        for (from, output, to, input) in [
            (world, "value", projection, "world"),
            (matrix, "value", projection, "matrix"),
            (window, "window", projection, "window"),
            (projection, "value", overlay, "value"),
        ] {
            graph.edges.push(crate::model::Edge {
                from,
                output: output.to_owned(),
                to,
                input: input.to_owned(),
            });
        }
        let mut cache = RuntimeCache {
            processes: HashMap::new(),
            modules: HashMap::new(),
        };
        let mut evaluator = evaluator_for(&graph, &mut cache);
        evaluator.values.insert(
            window,
            RuntimeValue::Window {
                x: 100.0,
                y: 50.0,
                width: 1920.0,
                height: 1080.0,
                screen_width: 1920.0,
                screen_height: 1080.0,
            },
        );
        evaluator.values.insert(
            world,
            RuntimeValue::Bytes([0.0f32; 3].into_iter().flat_map(f32::to_le_bytes).collect()),
        );
        let identity = [
            1.0f32, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ];
        evaluator.values.insert(
            matrix,
            RuntimeValue::Bytes(identity.into_iter().flat_map(f32::to_le_bytes).collect()),
        );

        evaluator.eval(overlay).unwrap();
        let Some(OverlayShape::Box {
            x,
            y,
            width,
            height,
            ..
        }) = evaluator.shapes.first()
        else {
            panic!("世界坐标方框没有生成");
        };
        assert!((*x - 53.90625).abs() < 0.001);
        assert!((*y - 50.0).abs() < 0.001);
        assert!((*width - 50.0 / 1920.0 * 100.0).abs() < 0.001);
        assert!((*height - 100.0 / 1080.0 * 100.0).abs() < 0.001);
    }

    #[test]
    fn offscreen_projection_does_not_report_a_false_cycle() {
        let mut graph = Graph::new();
        let world = graph.add_node(
            NodeKind::ReadMemory {
                address: 0,
                offsets: "0".to_owned(),
                size: 12,
                value_type: ValueType::F32,
                count: 3,
            },
            0.0,
            0.0,
        );
        let matrix = graph.add_node(
            NodeKind::ReadMemory {
                address: 0,
                offsets: "0".to_owned(),
                size: 64,
                value_type: ValueType::F32,
                count: 16,
            },
            0.0,
            0.0,
        );
        let window = graph.add_node(NodeKind::GameWindow, 0.0, 0.0);
        let projection = graph.add_node(
            NodeKind::WorldToScreen {
                width: 10.0,
                height: 20.0,
            },
            0.0,
            0.0,
        );
        let overlay = graph.add_node(
            NodeKind::BoxOverlay {
                x: 0.0,
                y: 0.0,
                width: 1.0,
                height: 1.0,
                color: 0xFFFFFFFF,
            },
            0.0,
            0.0,
        );
        for (from, output, to, input) in [
            (world, "value", projection, "world"),
            (matrix, "value", projection, "matrix"),
            (window, "window", projection, "window"),
            (projection, "value", overlay, "value"),
        ] {
            graph.edges.push(crate::model::Edge {
                from,
                output: output.to_owned(),
                to,
                input: input.to_owned(),
            });
        }

        let mut cache = RuntimeCache {
            processes: HashMap::new(),
            modules: HashMap::new(),
        };
        let mut evaluator = evaluator_for(&graph, &mut cache);
        evaluator.values.insert(
            world,
            RuntimeValue::Bytes(
                [2.0f32, 2.0, 0.0]
                    .into_iter()
                    .flat_map(f32::to_le_bytes)
                    .collect(),
            ),
        );
        let identity = [
            1.0f32, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ];
        evaluator.values.insert(
            matrix,
            RuntimeValue::Bytes(identity.into_iter().flat_map(f32::to_le_bytes).collect()),
        );
        evaluator.values.insert(
            window,
            RuntimeValue::Window {
                x: 0.0,
                y: 0.0,
                width: 100.0,
                height: 100.0,
                screen_width: 100.0,
                screen_height: 100.0,
            },
        );

        assert!(matches!(
            evaluator.eval(projection).unwrap(),
            Some(RuntimeValue::Bytes(bytes)) if bytes.is_empty()
        ));
        assert!(evaluator.eval(overlay).unwrap().is_none());
    }

    fn evaluator_for<'a>(graph: &'a Graph, cache: &'a mut RuntimeCache) -> RuntimeEvaluator<'a> {
        RuntimeEvaluator {
            graph,
            cache,
            values: HashMap::new(),
            evaluating: HashSet::new(),
            written: HashSet::new(),
            shapes: Vec::new(),
            reads: HashMap::new(),
            executed: HashSet::new(),
            errors: HashMap::new(),
        }
    }

    #[test]
    fn saved_locator_follows_new_objects_without_reusing_the_absolute_address() {
        use crate::model::{BaseFinderSettings, BasePath, Edge};
        use std::sync::atomic::AtomicUsize;
        static ROOT: AtomicUsize = AtomicUsize::new(0);
        let pid = std::process::id();
        let slot = &ROOT as *const _ as usize;
        let module = hack::enumerate_modules(pid)
            .into_iter()
            .find(|m| (m.base..m.base + m.size).contains(&slot))
            .unwrap();
        let path = BasePath {
            module: module.name,
            rva: slot - module.base,
            offsets: vec![4],
        };
        let mut graph = Graph::new();
        let process = graph.add_node(
            NodeKind::Process {
                name: "fixture.exe".into(),
                handle_outputs: 1,
            },
            0.,
            0.,
        );
        let locator = graph.add_node(
            NodeKind::BaseFinder {
                settings: BaseFinderSettings {
                    address: 0xdead,
                    process: "fixture.exe".into(),
                    paths: vec![path].into(),
                    applied: Some(0),
                    ..Default::default()
                },
            },
            0.,
            0.,
        );
        let xyz = graph.add_node(
            NodeKind::SelfFinder {
                address: 0xdead,
                offsets: "0x123".into(),
            },
            0.,
            0.,
        );
        for (from, to, port) in [(process, locator, "process"), (locator, xyz, "base")] {
            graph.edges.push(Edge {
                from,
                output: port.into(),
                to,
                input: port.into(),
            });
        }
        let graph: Graph = serde_json::from_str(&serde_json::to_string(&graph).unwrap()).unwrap();
        graph.validate().unwrap();
        let mut cache = RuntimeCache {
            processes: HashMap::new(),
            modules: HashMap::new(),
        };
        let objects = [[0., 1., 2., 3.], [0., 4., 5., 6.]];
        for object in objects.iter().chain(std::iter::once(&[0f32; 4])) {
            let null = object[1] == 0.;
            ROOT.store(
                if null { 0 } else { object.as_ptr() as usize },
                Ordering::SeqCst,
            );
            let mut evaluator = evaluator_for(&graph, &mut cache);
            evaluator.values.insert(
                process,
                RuntimeValue::Process {
                    pid,
                    handle: unsafe { windows::Win32::System::Threading::GetCurrentProcess() }.0
                        as usize,
                },
            );
            let result = evaluator.eval(xyz);
            if null {
                assert!(result.is_err());
            } else {
                let Some(RuntimeValue::Bytes(bytes)) = result.unwrap() else {
                    panic!("missing coordinates")
                };
                assert_eq!(read_f32_values(&bytes, 3).unwrap(), &object[1..]);
            }
        }
    }

    #[test]
    fn self_finder_reads_three_live_floats_from_selected_xyz_address() {
        let mut xyz = [1.25f32, 2.5, 3.75];
        let mut graph = Graph::new();
        let process = graph.add_node(
            NodeKind::Process {
                name: "test.exe".to_owned(),
                handle_outputs: 1,
            },
            0.0,
            0.0,
        );
        let finder = graph.add_node(
            NodeKind::SelfFinder {
                address: xyz.as_ptr() as usize as u64,
                offsets: String::new(),
            },
            0.0,
            0.0,
        );
        graph.edges.push(crate::model::Edge {
            from: process,
            output: "process".to_owned(),
            to: finder,
            input: "handle".to_owned(),
        });
        let mut cache = RuntimeCache {
            processes: HashMap::new(),
            modules: HashMap::new(),
        };
        let mut evaluator = evaluator_for(&graph, &mut cache);
        evaluator.values.insert(
            process,
            RuntimeValue::Process {
                pid: unsafe { windows::Win32::System::Threading::GetCurrentProcessId() },
                handle: unsafe { windows::Win32::System::Threading::GetCurrentProcess() }.0
                    as usize,
            },
        );
        let Some(RuntimeValue::Bytes(bytes)) = evaluator.eval(finder).unwrap() else {
            panic!("应输出 XYZ 字节");
        };
        assert_eq!(
            bytes,
            xyz.into_iter()
                .flat_map(f32::to_le_bytes)
                .collect::<Vec<_>>()
        );
        xyz[2] = 9.0;
        std::hint::black_box(&xyz);
        evaluator.values.remove(&finder);
        let Some(RuntimeValue::Bytes(bytes)) = evaluator.eval(finder).unwrap() else {
            panic!("应持续读取 XYZ");
        };
        assert_eq!(bytes[8..12], 9.0f32.to_le_bytes());
    }

    fn drawing_graph() -> Graph {
        let mut graph = Graph::new();
        for kind in [
            NodeKind::FillRect {
                x: 10.0,
                y: 20.0,
                width: 30.0,
                height: 40.0,
                color: 0x80E8C46A,
            },
            NodeKind::LineOverlay {
                x1: 5.0,
                y1: 6.0,
                x2: 7.0,
                y2: 8.0,
                thickness: 3.0,
                color: 0xE8B65A,
            },
            NodeKind::CurveOverlay {
                points: "10,80;30,20;70,20;90,80".to_owned(),
                thickness: 2.0,
                color: 0xE8A85A,
            },
            NodeKind::CircleOverlay {
                x: 50.0,
                y: 50.0,
                radius: 12.0,
                filled: false,
                color: 0xE8D06A,
            },
            NodeKind::TextOverlay {
                x: 30.0,
                y: 40.0,
                size: 22.0,
                text: "目标".to_owned(),
                color: 0xE0A6FF,
            },
            NodeKind::ImageOverlay {
                x: 10.0,
                y: 10.0,
                width: 20.0,
                height: 20.0,
                path: "C:/img.png".to_owned(),
                alpha: 60.0,
            },
        ] {
            graph.add_node(kind, 0.0, 0.0);
        }
        let start = graph
            .nodes
            .iter()
            .find(|node| matches!(node.kind, NodeKind::Start))
            .expect("test graph should contain a start node")
            .id;
        let overlays = graph
            .nodes
            .iter()
            .filter(|node| node.kind.is_overlay())
            .map(|node| node.id)
            .collect::<Vec<_>>();
        for overlay in overlays {
            graph.edges.push(crate::model::Edge {
                from: start,
                output: "next".to_owned(),
                to: overlay,
                input: "flow".to_owned(),
            });
        }
        graph
    }

    #[test]
    fn drawing_nodes_are_evaluated_into_overlay_shapes() {
        let graph = drawing_graph();
        let mut cache = RuntimeCache {
            processes: HashMap::new(),
            modules: HashMap::new(),
        };
        let mut evaluator = evaluator_for(&graph, &mut cache);
        let shapes = evaluator.frame().unwrap();
        assert_eq!(shapes.len(), 6);
        assert!(matches!(shapes.get(0), Some(OverlayShape::FillRect { .. })));
        assert!(matches!(shapes.get(1), Some(OverlayShape::Line { .. })));
        match &shapes[2] {
            OverlayShape::Curve { points, .. } => {
                assert_eq!(
                    points.len(),
                    3 * crate::overlay::CURVE_SAMPLES_PER_SEGMENT + 1
                );
            }
            other => panic!("第三个形状应为曲线，实际为 {other:?}"),
        }
        assert!(matches!(shapes.get(3), Some(OverlayShape::Circle { .. })));
        assert!(matches!(shapes.get(4), Some(OverlayShape::Text { .. })));
        assert!(matches!(shapes.get(5), Some(OverlayShape::Image { .. })));
    }

    #[test]
    fn disconnected_overlay_nodes_are_not_drawn() {
        let mut graph = Graph::new();
        graph.add_node(
            NodeKind::BoxOverlay {
                x: 10.0,
                y: 20.0,
                width: 30.0,
                height: 40.0,
                color: 0x78B5FF,
            },
            0.0,
            0.0,
        );
        let mut cache = RuntimeCache {
            processes: HashMap::new(),
            modules: HashMap::new(),
        };
        let mut evaluator = evaluator_for(&graph, &mut cache);
        assert!(evaluator.frame().unwrap().is_empty());
    }

    #[test]
    fn invalid_curve_returns_an_error_instead_of_panicking() {
        let mut graph = Graph::new();
        let overlay = graph.add_node(
            NodeKind::CurveOverlay {
                points: "10,20".to_owned(),
                thickness: 2.0,
                color: 0xE8A85A,
            },
            0.0,
            0.0,
        );
        let start = graph
            .nodes
            .iter()
            .find(|node| matches!(node.kind, NodeKind::Start))
            .expect("test graph should contain a start node")
            .id;
        graph.edges.push(crate::model::Edge {
            from: start,
            output: "next".to_owned(),
            to: overlay,
            input: "flow".to_owned(),
        });
        let mut cache = RuntimeCache {
            processes: HashMap::new(),
            modules: HashMap::new(),
        };
        let mut evaluator = evaluator_for(&graph, &mut cache);
        let error = evaluator.frame().unwrap_err();
        assert!(error.contains("曲线无效"), "错误信息：{error}");
    }
}
