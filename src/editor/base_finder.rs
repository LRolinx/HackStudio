use super::*;
use crate::base_scan::{self, Progress};
use crate::model::{BaseFinderSettings, BasePath};

pub(super) struct BaseJob {
    node: u64,
    progress: Arc<Progress>,
    refine: bool,
}

impl Drop for BaseJob {
    fn drop(&mut self) {
        self.progress.cancel.store(true, Ordering::Release);
    }
}

#[derive(Clone, Copy)]
enum Action {
    Import(u64),
    Scan,
    Refine,
    Stop,
    Previous,
    Next,
    Apply,
}

fn replace_paths(
    settings: &mut BaseFinderSettings,
    process: String,
    paths: Vec<BasePath>,
    refine: bool,
) {
    let kept = if refine {
        settings
            .applied
            .and_then(|i| settings.paths.get(i))
            .and_then(|path| paths.iter().position(|p| p == path))
    } else {
        None
    };
    settings.applied = kept;
    settings.cursor = kept.unwrap_or(0);
    settings.paths = Arc::new(paths);
    settings.process = process;
}

impl Editor {
    fn base_button(
        &self,
        id: u64,
        key: &'static str,
        label: &'static str,
        action: Action,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        button(format!("locator-{key}-{id}"), label)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.editing_field = None;
                this.status = match this.base_action(id, action, cx) {
                    Ok(message) => {
                        voice::key_feedback();
                        message
                    }
                    Err(message) => {
                        voice::error_feedback();
                        message
                    }
                };
                cx.stop_propagation();
                cx.notify();
            }))
            .into_any_element()
    }

    pub(super) fn base_finder_controls(
        &self,
        id: u64,
        settings: &BaseFinderSettings,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut view = div()
            .flex()
            .flex_col()
            .gap(px(6.0 * self.zoom))
            .child(self.text_field_row(
                id,
                NodeField::BaseAddress,
                "当前地址 HEX",
                &format!("0x{:X}", settings.address),
                cx,
            ))
            .child(self.text_field_row(
                id,
                NodeField::BaseDepth,
                "层数 1–6",
                &settings.max_depth.to_string(),
                cx,
            ))
            .child(self.text_field_row(
                id,
                NodeField::BaseOffset,
                "最大偏移",
                &format!("0x{:X}", settings.max_offset),
                cx,
            ));
        let info =
            |text: String, color| div().text_size(px(10.0)).text_color(rgb(color)).child(text);
        if let Some(job) = self.base_job.as_ref().filter(|job| job.node == id) {
            let count = job.progress.scanned.load(Ordering::Relaxed);
            let message = if job.refine {
                format!("正在复筛 · {count} / {}", settings.paths.len())
            } else {
                format!(
                    "第 {} 层 · {} MiB · {} 条路径",
                    job.progress.level.load(Ordering::Relaxed),
                    count / (1024 * 1024),
                    job.progress.matches.load(Ordering::Relaxed)
                )
            };
            return view
                .child(info(message, COLOR_ACCENT))
                .child(self.base_button(id, "stop", "停止查找", Action::Stop, cx))
                .into_any_element();
        }
        if let Some(address) = self
            .graph
            .edges
            .iter()
            .filter(|e| e.from == id && e.output == "base")
            .find_map(|e| match &self.graph.node(e.to)?.kind {
                NodeKind::SelfFinder { address, offsets }
                | NodeKind::TargetFinder {
                    address, offsets, ..
                }
                | NodeKind::MatrixFinder { address, offsets }
                    if *address != 0 && offsets.trim().is_empty() =>
                {
                    Some(*address)
                }
                _ => None,
            })
        {
            view = view.child(self.base_button(
                id,
                "import",
                "取下游查找工具的地址",
                Action::Import(address),
                cx,
            ));
        }
        let mut actions = div().flex().gap(px(5.0)).child(self.base_button(
            id,
            "scan",
            if settings.paths.is_empty() {
                "开始查找"
            } else {
                "重新查找"
            },
            Action::Scan,
            cx,
        ));
        if !settings.paths.is_empty() {
            actions =
                actions.child(self.base_button(id, "refine", "按新地址复筛", Action::Refine, cx));
        }
        view = view.child(actions);
        let Some(path) = settings.paths.get(settings.cursor) else {
            return view
                .child(info("填入本局的绝对地址".into(), COLOR_MUTED))
                .into_any_element();
        };
        let applied = settings
            .applied
            .map(|i| format!("已采用第 {} 条", i + 1))
            .unwrap_or_else(|| "尚未采用".into());
        let color = if settings.applied.is_some() {
            COLOR_RUNNING
        } else {
            COLOR_MUTED
        };
        let offsets = path
            .offsets
            .iter()
            .map(|v| format!("0x{v:X}"))
            .collect::<Vec<_>>()
            .join(" → ");
        view = view
            .child(info(
                format!(
                    "候选 {} / {} · {applied}",
                    settings.cursor + 1,
                    settings.paths.len()
                ),
                color,
            ))
            .child(info(
                format!("{} + 0x{:X}", path.module, path.rva),
                COLOR_TEXT,
            ))
            .child(info(
                if offsets.is_empty() {
                    "模块内直接地址".into()
                } else {
                    offsets
                },
                COLOR_ACCENT,
            ));
        if settings.paths.len() > 1 {
            view = view.child(
                div()
                    .flex()
                    .gap(px(5.0))
                    .child(self.base_button(id, "prev", "上一条", Action::Previous, cx))
                    .child(self.base_button(id, "next", "下一条", Action::Next, cx)),
            );
        }
        let live = self
            .runtime
            .as_ref()
            .and_then(|rt| rt.read_bytes(id))
            .and_then(|bytes| bytes.try_into().ok())
            .map(usize::from_le_bytes);
        if let Some(address) = live {
            view = view.child(info(format!("运行地址 0x{address:X}"), COLOR_RUNNING));
        } else if self.selected == Some(id) {
            let resolved = self
                .graph
                .process_name(id)
                .ok_or("未连接进程".to_owned())
                .and_then(|name| preview_path(name, settings, path));
            view = view.child(match resolved {
                Ok(address) => info(format!("当前解析 0x{address:X}"), COLOR_RUNNING),
                Err(error) => info(error, COLOR_ERROR),
            });
        }
        view.child(self.base_button(id, "apply", "核对并采用", Action::Apply, cx))
            .into_any_element()
    }

    fn base_action(
        &mut self,
        id: u64,
        action: Action,
        cx: &mut Context<Self>,
    ) -> Result<String, String> {
        if matches!(action, Action::Stop) {
            self.base_job = None;
            return Ok("基址查找已停止，原候选不变".into());
        }
        let process = self.graph.process_name(id).unwrap_or_default().to_owned();
        let Some(NodeKind::BaseFinder { settings }) = self.graph.node_mut(id).map(|n| &mut n.kind)
        else {
            return Err("找基址节点不存在".into());
        };
        let message = match action {
            Action::Import(address) => {
                settings.address = address;
                format!("已取回地址 0x{address:X}")
            }
            Action::Previous | Action::Next => {
                let n = settings.paths.len();
                if n == 0 {
                    return Err("没有候选路径".into());
                }
                settings.cursor = (settings.cursor % n
                    + if matches!(action, Action::Next) {
                        1
                    } else {
                        n - 1
                    })
                    % n;
                format!("查看第 {} 条路径", settings.cursor + 1)
            }
            Action::Apply => {
                let path = settings.paths.get(settings.cursor).ok_or("没有候选路径")?;
                let resolved = preview_path(&process, settings, path)?;
                if resolved as u64 != settings.address {
                    return Err(format!("路径指向 0x{resolved:X}，与当前地址不符"));
                }
                settings.applied = Some(settings.cursor);
                format!("已采用第 {} 条路径 · 0x{resolved:X}", settings.cursor + 1)
            }
            Action::Scan | Action::Refine => {
                if self.base_job.is_some() {
                    return Err("已有基址查找正在进行".into());
                }
                if self.runtime.as_ref().is_some_and(|rt| rt.is_running()) {
                    return Err("请先停止流程再查找基址".into());
                }
                if process.is_empty() {
                    return Err("请连接进程到找基址节点".into());
                }
                if settings.address == 0 {
                    return Err("请填写本局地址".into());
                }
                let refine = matches!(action, Action::Refine);
                if refine && !settings.process.eq_ignore_ascii_case(&process) {
                    return Err("进程名称已变，请重新查找".into());
                }
                let pid = crate::hack::find_pid_by_name(&process)
                    .ok_or_else(|| format!("未找到进程 {process}"))?;
                let snapshot = settings.clone();
                self.start_base_scan(id, pid, process, snapshot, refine, cx);
                return Ok(if refine {
                    "正在复筛基址路径"
                } else {
                    "正在查找基址"
                }
                .into());
            }
            Action::Stop => unreachable!(),
        };
        self.sync_runtime_graph();
        Ok(message)
    }

    fn start_base_scan(
        &mut self,
        id: u64,
        pid: u32,
        name: String,
        snapshot: BaseFinderSettings,
        refine: bool,
        cx: &mut Context<Self>,
    ) {
        let progress = Arc::new(Progress::default());
        self.base_job = Some(BaseJob {
            node: id,
            progress: progress.clone(),
            refine,
        });
        let worker = progress.clone();
        let request = snapshot.clone();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(base_scan::run(pid, &request, refine, &worker));
        });
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            loop {
                executor.timer(std::time::Duration::from_millis(100)).await;
                let keep = this
                    .update(cx, |this, cx| {
                        if progress.cancel.load(Ordering::Acquire) {
                            return false;
                        }
                        let unchanged = this.graph.process_name(id) == Some(name.as_str())
                            && matches!(this.graph.node(id).map(|n| &n.kind),
                            Some(NodeKind::BaseFinder { settings }) if settings == &snapshot);
                        if !unchanged {
                            this.base_job = None;
                            this.status = "节点或查找条件已变，已停止查找".into();
                            cx.notify();
                            return false;
                        }
                        let result = match rx.try_recv() {
                            Err(TryRecvError::Empty) => {
                                cx.notify();
                                return true;
                            }
                            Err(TryRecvError::Disconnected) => Err("基址查找线程已退出".to_owned()),
                            Ok(result) => result,
                        };
                        this.base_job = None;
                        match result {
                            Ok(paths) if crate::hack::find_pid_by_name(&name) == Some(pid) => {
                                let count = paths.len();
                                if let Some(NodeKind::BaseFinder { settings }) =
                                    this.graph.node_mut(id).map(|n| &mut n.kind)
                                {
                                    replace_paths(settings, name.clone(), paths, refine);
                                }
                                this.status = format!("基址查找完成 · {count} 条路径");
                                this.sync_runtime_graph();
                                voice::key_feedback();
                            }
                            Ok(_) => {
                                this.status = "进程已切换，请重新查找".into();
                                voice::error_feedback();
                            }
                            Err(error) => {
                                this.status = error;
                                voice::error_feedback();
                            }
                        }
                        cx.notify();
                        false
                    })
                    .unwrap_or(false);
                if !keep {
                    break;
                }
            }
        })
        .detach();
    }
}

fn preview_path(
    name: &str,
    settings: &BaseFinderSettings,
    path: &BasePath,
) -> Result<usize, String> {
    if !settings.process.eq_ignore_ascii_case(name) {
        return Err("进程与候选路径不一致".into());
    }
    let pid = crate::hack::find_pid_by_name(name).ok_or_else(|| format!("未找到进程 {name}"))?;
    base_scan::preview(pid, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refinement_tracks_the_applied_path_instead_of_its_old_index() {
        let path = |rva| BasePath {
            module: "game.exe".into(),
            rva,
            offsets: vec![16],
        };
        let mut settings = BaseFinderSettings {
            paths: vec![path(12), path(24), path(36)].into(),
            applied: Some(1),
            ..Default::default()
        };
        replace_paths(
            &mut settings,
            "game.exe".into(),
            vec![path(24), path(36)],
            true,
        );
        assert_eq!(settings.applied_path("GAME.EXE").unwrap(), &path(24));
        assert!(settings.applied_path("other.exe").is_err());
        replace_paths(&mut settings, "game.exe".into(), vec![path(36)], true);
        assert!(settings.applied_path("game.exe").is_err());
    }
}
