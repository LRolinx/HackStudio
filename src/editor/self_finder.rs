use super::*;
use crate::hack::FloatComparison;
use crate::self_scan::{
    SelfScanCommand, SelfScanEvent, SelfScanWorker, half_lock_range, retained_half_range,
};

impl Editor {
    pub(super) fn self_finder_controls(&self, node: &Node, cx: &mut Context<Self>) -> AnyElement {
        let node_id = node.id;
        let active = self
            .self_calibration
            .as_ref()
            .is_some_and(|state| state.target_node == node_id);
        let mut controls = div().flex().flex_col().gap(px(5.0)).child(
            button(
                format!("self-finder-start-{node_id}"),
                if active {
                    "重新查找自身坐标"
                } else {
                    "开始找自身坐标"
                },
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.start_self_finder(node_id, cx);
                cx.stop_propagation();
            })),
        );
        if active {
            controls = controls.child(
                button(format!("self-finder-stop-{node_id}"), "停止查找").on_click(cx.listener(
                    |this, _, _, cx| {
                        this.stop_self_finder(cx);
                        cx.stop_propagation();
                    },
                )),
            );
        }
        controls
            .child(
                div()
                    .text_size(px(9.0))
                    .text_color(rgb(COLOR_MUTED))
                    .child("按键说明显示在游戏窗口底部"),
            )
            .into_any_element()
    }

    pub(super) fn start_self_finder(&mut self, node_id: u64, cx: &mut Context<Self>) {
        if self
            .runtime
            .as_ref()
            .is_some_and(|runtime| runtime.is_running())
        {
            self.status = "请先停止流程运行，再查找自身坐标".to_owned();
            cx.notify();
            return;
        }
        if self.target_calibration.is_some()
            || self.target_job.is_some()
            || self.matrix_calibration.is_some()
            || self.matrix_job.is_some()
        {
            self.status = "请先停止其他坐标或矩阵查找工具".to_owned();
            cx.notify();
            return;
        }
        if !self
            .graph
            .node(node_id)
            .is_some_and(|node| matches!(node.kind, NodeKind::SelfFinder { .. }))
        {
            return;
        }
        let Some(process) = self.upstream_process_node(node_id) else {
            self.show_target_finder_notice("请连接进程句柄到找自身坐标节点", cx);
            return;
        };
        let Some(NodeKind::Process { name, .. }) =
            self.graph.node(process).map(|node| node.kind.clone())
        else {
            return;
        };
        let Some(pid) = crate::hack::find_pid_by_name(&name) else {
            self.show_target_finder_notice(format!("未找到进程 {name}"), cx);
            return;
        };
        let handle = match TargetProcessHandle::open(pid) {
            Ok(handle) => Arc::new(handle),
            Err(error) => {
                self.show_target_finder_notice(error, cx);
                return;
            }
        };
        if self.self_calibration.is_some() {
            self.stop_self_finder(cx);
        }
        let worker = SelfScanWorker::start(pid);
        let cancel = Arc::clone(&worker.cancel);
        self.self_calibration = Some(SelfCalibrationState {
            target_node: node_id,
            pid,
            process_file: name,
            worker,
            phase: SelfFinderPhase::Ready,
            candidates: Vec::new(),
            preview_index: 0,
            locked_halves: [false; 2],
            freeze_worker: None,
            handle,
            message: None,
            initial_count: 0,
        });
        self.status = "自身坐标查找待命，准备好后按下一步".to_owned();
        self.update_self_finder_preview();
        self.watch_finder_restart_keys(cx);
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let mut keys = FinderActionKeys::current();
            loop {
                executor.timer(std::time::Duration::from_millis(16)).await;
                let keep = this
                    .update(cx, |this, cx| {
                        if cancel.load(Ordering::Acquire)
                            || !this
                                .self_calibration
                                .as_ref()
                                .is_some_and(|state| Arc::ptr_eq(&state.worker.cancel, &cancel))
                        {
                            return false;
                        }
                        let node_exists = this.self_calibration.as_ref().is_some_and(|state| {
                            this.graph.node(state.target_node).is_some_and(|node| {
                                matches!(node.kind, NodeKind::SelfFinder { .. })
                            })
                        });
                        if !node_exists {
                            this.stop_self_finder(cx);
                            return false;
                        }
                        let event = this
                            .self_calibration
                            .as_mut()
                            .and_then(|state| state.worker.try_take());
                        if let Some(event) = event {
                            if let Some(state) = this.self_calibration.as_mut() {
                                state.message = None;
                                match event {
                                    SelfScanEvent::Scanned(count) => {
                                        state.initial_count = count;
                                        state.phase = SelfFinderPhase::AwaitFilter;
                                    }
                                    SelfScanEvent::Filtered(count) => {
                                        state.phase = SelfFinderPhase::Filter;
                                        state.message =
                                            Some(format!("数值过滤完成，剩余 {count} 条"));
                                    }
                                    SelfScanEvent::Candidates(candidates) => {
                                        state.candidates = candidates;
                                        state.preview_index = 0;
                                        state.phase = SelfFinderPhase::BulkFilter;
                                    }
                                    SelfScanEvent::Failed(error) => {
                                        state.phase = if state.phase == SelfFinderPhase::Scanning {
                                            SelfFinderPhase::Ready
                                        } else {
                                            SelfFinderPhase::Filter
                                        };
                                        state.message = Some(error);
                                        voice::error_feedback();
                                    }
                                }
                            }
                            this.update_self_finder_preview();
                            cx.notify();
                        }
                        if let Some(action) = keys.poll() {
                            let phase = this.self_calibration.as_ref().map(|state| state.phase);
                            if phase.is_some_and(|phase| !phase.busy()) {
                                this.self_finder_action(action, cx);
                            }
                        }
                        this.self_calibration
                            .as_ref()
                            .is_some_and(|state| Arc::ptr_eq(&state.worker.cancel, &cancel))
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    pub(super) fn stop_self_finder(&mut self, cx: &mut Context<Self>) {
        self.self_calibration = None;
        self.overlay.set_shapes(Vec::new());
        self.overlay.set_enabled(false);
        self.status = "自身坐标查找已停止并解除锁定".to_owned();
        cx.notify();
    }

    fn send_self_scan(&mut self, command: SelfScanCommand, phase: SelfFinderPhase) {
        if let Some(state) = self.self_calibration.as_mut() {
            match state.worker.send(command) {
                Ok(()) => {
                    state.phase = phase;
                    state.message = None;
                }
                Err(error) => {
                    state.message = Some(error);
                    voice::error_feedback();
                }
            }
        }
    }

    fn apply_self_candidate(&mut self) -> Result<(), String> {
        let (node_id, candidate) = self
            .self_calibration
            .as_ref()
            .and_then(|state| {
                state
                    .candidates
                    .get(state.preview_index)
                    .copied()
                    .map(|candidate| (state.target_node, candidate))
            })
            .ok_or_else(|| "当前没有候选地址".to_owned())?;
        let address = candidate
            .address
            .checked_sub(8)
            .ok_or("Z 地址不足以回退到 XYZ 起始地址")?;
        let Some(NodeKind::SelfFinder {
            address: saved,
            offsets,
        }) = self.graph.node_mut(node_id).map(|node| &mut node.kind)
        else {
            return Err("找自身坐标节点不存在".to_owned());
        };
        *saved = address as u64;
        offsets.clear();
        self.sync_runtime_graph();
        Ok(())
    }

    fn self_finder_action(&mut self, action: FinderAction, cx: &mut Context<Self>) {
        let Some((phase, node_id)) = self
            .self_calibration
            .as_ref()
            .map(|state| (state.phase, state.target_node))
        else {
            return;
        };
        let bulk = matches!(
            phase,
            SelfFinderPhase::BulkFilter | SelfFinderPhase::Selection
        );
        match action {
            FinderAction::Next => {
                voice::key_feedback();
                match phase {
                    SelfFinderPhase::Ready => {
                        self.send_self_scan(SelfScanCommand::Scan, SelfFinderPhase::Scanning)
                    }
                    SelfFinderPhase::AwaitFilter => {
                        if let Some(state) = self.self_calibration.as_mut() {
                            state.phase = SelfFinderPhase::Filter;
                            state.message = None;
                        }
                    }
                    SelfFinderPhase::Filter => self.send_self_scan(
                        SelfScanCommand::Candidates,
                        SelfFinderPhase::PreparingCandidates,
                    ),
                    SelfFinderPhase::BulkFilter => {
                        if let Err(error) = self.apply_self_candidate() {
                            if let Some(state) = self.self_calibration.as_mut() {
                                state.message = Some(error);
                            }
                        } else if let Some(state) = self.self_calibration.as_mut() {
                            state.phase = SelfFinderPhase::Selection;
                            state.message = None;
                        }
                    }
                    SelfFinderPhase::Selection => match self.apply_self_candidate() {
                        Ok(()) => {
                            self.stop_self_finder(cx);
                            self.status = "自身 XYZ 地址已确认".to_owned();
                            return;
                        }
                        Err(error) => {
                            if let Some(state) = self.self_calibration.as_mut() {
                                state.message = Some(error);
                            }
                        }
                    },
                    _ => {}
                }
            }
            FinderAction::Previous => {
                voice::key_feedback();
                if phase == SelfFinderPhase::AwaitFilter {
                    self.start_self_finder(node_id, cx);
                    return;
                }
                if let Some(state) = self.self_calibration.as_mut() {
                    state.message = None;
                    state.phase = match phase {
                        SelfFinderPhase::Ready => {
                            state.message = Some("已在第一步".to_owned());
                            SelfFinderPhase::Ready
                        }
                        SelfFinderPhase::Filter => SelfFinderPhase::AwaitFilter,
                        SelfFinderPhase::BulkFilter => {
                            drop(state.freeze_worker.take());
                            state.locked_halves = [false; 2];
                            state.candidates.clear();
                            state.candidates.shrink_to_fit();
                            SelfFinderPhase::Filter
                        }
                        SelfFinderPhase::Selection => SelfFinderPhase::BulkFilter,
                        other => other,
                    };
                }
            }
            FinderAction::Plus
            | FinderAction::Minus
            | FinderAction::Divide
            | FinderAction::Multiply
                if phase == SelfFinderPhase::Filter =>
            {
                voice::key_feedback();
                let comparison = match action {
                    FinderAction::Plus => FloatComparison::Increased,
                    FinderAction::Minus => FloatComparison::Decreased,
                    FinderAction::Divide => FloatComparison::Unchanged,
                    _ => FloatComparison::Changed,
                };
                self.send_self_scan(
                    SelfScanCommand::Filter(comparison),
                    SelfFinderPhase::Filtering,
                );
            }
            FinderAction::Plus | FinderAction::Minus if bulk => {
                voice::key_feedback();
                if let Some(state) = self.self_calibration.as_mut() {
                    let count = state.candidates.len();
                    if count > 0 {
                        state.preview_index = if action == FinderAction::Plus {
                            (state.preview_index + 1) % count
                        } else {
                            (state.preview_index + count - 1) % count
                        };
                    }
                    state.message = None;
                }
                if phase == SelfFinderPhase::Selection {
                    if let Err(error) = self.apply_self_candidate() {
                        if let Some(state) = self.self_calibration.as_mut() {
                            state.message = Some(error);
                        }
                    }
                }
            }
            FinderAction::LockUpper | FinderAction::LockLower if bulk => {
                voice::key_feedback();
                self.lock_self_half(action == FinderAction::LockUpper);
            }
            FinderAction::RemoveUpper | FinderAction::RemoveLower if bulk => {
                voice::key_feedback();
                self.remove_self_half(action == FinderAction::RemoveUpper);
                if phase == SelfFinderPhase::Selection {
                    let _ = self.apply_self_candidate();
                }
            }
            _ => return,
        }
        self.update_self_finder_preview();
        cx.notify();
    }

    fn lock_self_half(&mut self, upper: bool) {
        let Some(state) = self.self_calibration.as_mut() else {
            return;
        };
        let half = if upper { 0 } else { 1 };
        let was_locked = state.locked_halves[half];
        let next_locked = exclusive_half_state(state.locked_halves, half);
        drop(state.freeze_worker.take());
        state.locked_halves = [false; 2];
        if was_locked {
            state.message = None;
            return;
        }
        let range = half_lock_range(state.candidates.len(), upper);
        let addresses = state.candidates[range]
            .iter()
            .map(|candidate| candidate.address)
            .collect::<Vec<_>>();
        if addresses.is_empty() {
            state.message = Some("该半区没有候选地址".to_owned());
            return;
        }
        state.freeze_worker = Some(TargetFreezeWorker::start_values(state.pid, addresses, 4));
        state.locked_halves = next_locked;
        state.message = None;
    }

    fn remove_self_half(&mut self, upper: bool) {
        let Some(state) = self.self_calibration.as_mut() else {
            return;
        };
        drop(state.freeze_worker.take());
        state.locked_halves = [false; 2];
        let count = state.candidates.len();
        if count <= 2 {
            state.message = Some("剩余不超过 2 条，请按下一步自由选择地址".to_owned());
            return;
        }
        let keep = retained_half_range(count, !upper);
        state.candidates.truncate(keep.end);
        state.candidates.drain(..keep.start);
        if state.candidates.len() < state.candidates.capacity() / 4 {
            state.candidates.shrink_to_fit();
        }
        state.preview_index = 0;
        state.message = Some(format!(
            "已解锁并移除 {} 条，保留 {} 条",
            count - state.candidates.len(),
            state.candidates.len()
        ));
    }

    fn update_self_finder_preview(&mut self) {
        let Some(state) = self.self_calibration.as_ref() else {
            return;
        };
        let phase = state.phase;
        let pid = state.pid;
        let process_file = state.process_file.clone();
        let handle = Arc::clone(&state.handle);
        let cancel = Arc::clone(&state.worker.cancel);
        let progress = Arc::clone(&state.worker.count);
        let initial_count = state.initial_count;
        let candidates = state.candidates.len();
        let index = state.preview_index;
        let locked = state.locked_halves;
        let mut candidate = state.candidates.get(index).copied();
        let freeze_error = state
            .freeze_worker
            .as_ref()
            .map(|worker| Arc::clone(&worker.error));
        let message = state.message.clone();
        let status = match phase {
            SelfFinderPhase::Ready => "准备好后开始".to_owned(),
            SelfFinderPhase::AwaitFilter => "初筛已完成，按下一步进入 Z 数值过滤".to_owned(),
            SelfFinderPhase::Filter => "对照上一轮数值持续过滤，候选数量由用户决定".to_owned(),
            SelfFinderPhase::BulkFilter | SelfFinderPhase::Selection => {
                let keep = retained_half_range(candidates, true).len();
                format!(
                    "候选按地址排列 · 当前 {}/{} · 本轮移除后保留 {} 条",
                    index + usize::from(candidates > 0),
                    candidates,
                    keep
                )
            }
            _ => "正在处理，请稍候".to_owned(),
        };
        let mut projection_cache = TargetProjectionCache::default();
        let mut source = move || {
            if cancel.load(Ordering::Acquire) {
                return Vec::new();
            }
            let count = if matches!(
                phase,
                SelfFinderPhase::BulkFilter | SelfFinderPhase::Selection
            ) {
                candidates
            } else {
                progress.load(Ordering::Acquire)
            };
            let initial = if phase == SelfFinderPhase::Scanning {
                count
            } else {
                initial_count
            };
            let mut shapes = vec![
                target_header_line(
                    2.0,
                    16.0,
                    format!("找自身坐标 · {}", phase.title()),
                    0xFF52D6A3,
                ),
                target_header_line(4.2, 14.0, message.as_deref().unwrap_or(&status), 0xFF52D6A3),
                target_header_line(
                    6.2,
                    14.0,
                    format!("进程：{process_file} · 初筛 {initial} · 剩余 {count}"),
                    0xFF52D6A3,
                ),
            ];
            if let Some(candidate) = candidate.as_mut() {
                if let Ok(values) = read_chain_f32_values(handle.raw(), candidate.address, &[], 1) {
                    candidate.value = values[0];
                }
                shapes.push(target_header_line(
                    8.3,
                    14.0,
                    format!(
                        "Z 地址 0x{:X} · 当前 Z {:.5} · XYZ 起始 0x{:X}",
                        candidate.address,
                        candidate.value,
                        candidate.address.saturating_sub(8)
                    ),
                    0xFF52D6A3,
                ));
                if let Some(base) = candidate.address.checked_sub(8)
                    && let Ok(values) = read_chain_f32_values(handle.raw(), base, &[], 3)
                {
                    shapes.push(target_header_line(
                        10.4,
                        13.0,
                        format!(
                            "相邻 XYZ：{:.3}, {:.3}, {:.3}",
                            values[0], values[1], values[2]
                        ),
                        0xFF52D6A3,
                    ));
                }
            }
            let locked_text = match locked {
                [true, false] => "已锁定上半部分 · 跳跃确认 · 再按 / 再松 - 解锁",
                [false, true] => "已锁定下半部分 · 跳跃确认 · 再按 / 再松 + 解锁",
                _ => "当前未锁定任何地址",
            };
            if matches!(
                phase,
                SelfFinderPhase::BulkFilter | SelfFinderPhase::Selection
            ) {
                shapes.push(target_header_line(
                    13.0,
                    18.0,
                    locked_text,
                    if locked[0] || locked[1] {
                        0xFFFF5C6C
                    } else {
                        0xFF52D6A3
                    },
                ));
            }
            if let Some(error) = freeze_error
                .as_ref()
                .and_then(|error| error.lock().ok()?.clone())
            {
                shapes.push(target_header_line(15.4, 13.0, error, 0xFFFF5C6C));
            }
            let guide = projection_cache
                .transform(pid)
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
            shapes.extend(footer_rows(guide, phase.help(), 0xFF52D6A3));
            shapes
        };
        if phase == SelfFinderPhase::Ready {
            self.overlay.set_shapes(source());
        } else {
            self.overlay.set_frame_source(source);
        }
        self.overlay.set_enabled(true);
    }
}
