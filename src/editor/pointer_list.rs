use super::*;
use crate::base_scan::{
    Progress,
    rescan::{self, Criterion, DataType, Filter},
};
use crate::model::{BaseFinderSettings, BasePath};
use gpui::{ScrollStrategy, UniformListScrollHandle, uniform_list};
use std::ops::Range;
use std::time::Duration;

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Address,
    Value,
    Readable,
    Unreadable,
}

struct Form {
    mode: Mode,
    address: Entity<InputState>,
    value: Entity<InputState>,
    min: Entity<InputState>,
    max: Entity<InputState>,
    prefix: Entity<InputState>,
    suffix: Entity<InputState>,
    delay: Entity<InputState>,
    exclude_zero: bool,
    repeat: bool,
}

fn hex(text: &str) -> Result<usize, String> {
    let s = text.trim();
    usize::from_str_radix(
        s.strip_prefix("0x")
            .or_else(|| s.strip_prefix("0X"))
            .unwrap_or(s),
        16,
    )
    .map_err(|_| format!("无效的十六进制数 “{s}”"))
}

fn offsets(text: &str) -> Result<Vec<usize>, String> {
    if text.trim().is_empty() {
        return Ok(vec![]);
    }
    text.split([',', '，']).map(hex).collect()
}

impl Form {
    fn new(address: u64, cx: &mut Context<Editor>) -> Self {
        let mut field = |initial: String| {
            cx.new(|cx| {
                let mut state = InputState::new_singleline(cx);
                state.set_content_silent(initial, cx);
                state
            })
        };
        Self {
            mode: Mode::Address,
            address: field(format!("{address:X}")),
            value: field(String::new()),
            min: field(String::new()),
            max: field(String::new()),
            prefix: field(String::new()),
            suffix: field(String::new()),
            delay: field("0".into()),
            repeat: false,
            exclude_zero: false,
        }
    }

    fn parse(&self, kind: DataType, cx: &Context<Editor>) -> Result<(Filter, Duration), String> {
        let text = |field: &Entity<InputState>| field.read(cx).content().trim().to_owned();
        let criterion = match self.mode {
            Mode::Address => {
                let addr = hex(&text(&self.address))?;
                if addr == 0 {
                    return Err("请输入非零地址".into());
                }
                Criterion::Address(addr)
            }
            Mode::Value => Criterion::Value(kind.parse(&text(&self.value))?),
            Mode::Readable => {
                return Ok((
                    Filter {
                        criterion: Criterion::Readable {
                            exclude_zero: self.exclude_zero,
                        },
                        kind,
                        root_range: None,
                        prefix: vec![],
                        suffix: vec![],
                    },
                    Duration::ZERO,
                ));
            }
            Mode::Unreadable => Criterion::Unreadable,
        };
        let (lo, hi) = (text(&self.min), text(&self.max));
        let root_range = if lo.is_empty() && hi.is_empty() {
            None
        } else {
            let a = if lo.is_empty() { 0 } else { hex(&lo)? };
            let b = if hi.is_empty() { usize::MAX } else { hex(&hi)? };
            if a > b {
                return Err("起始基址不能大于结束基址".into());
            }
            Some((a, b))
        };
        let secs = text(&self.delay)
            .parse::<u64>()
            .ok()
            .filter(|n| *n <= 86400)
            .ok_or("延时应为 0–86400 秒的整数")?;
        Ok((
            Filter {
                criterion,
                kind,
                root_range,
                prefix: offsets(&text(&self.prefix))?,
                suffix: offsets(&text(&self.suffix))?,
            },
            Duration::from_secs(secs),
        ))
    }
}

type Rows = Vec<Option<(usize, String)>>;
fn cell(text: String, width: f32) -> gpui::Div {
    div()
        .flex_none()
        .w(px(width))
        .px(px(8.))
        .whitespace_nowrap()
        .overflow_hidden()
        .child(text)
}

fn chip(key: String, label: &'static str, active: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(key)
        .cursor_pointer()
        .rounded(px(4.))
        .px(px(8.))
        .py(px(5.))
        .bg(rgb(if active { 0x254C74 } else { 0x202C3A }))
        .text_color(rgb(if active { 0xEDF6FF } else { 0xB0C0D1 }))
        .text_size(px(12.))
        .hover(|d| d.bg(rgb(0x345477)))
        .child(label)
}

fn layer() -> gpui::Div {
    div()
        .absolute()
        .left_0()
        .top_0()
        .size_full()
        .occlude()
        .flex()
        .items_center()
        .justify_center()
        .bg(rgb(0x05070B).opacity(0.74))
}

fn line() -> gpui::Div {
    div().flex().items_center().gap(px(6.))
}

impl Editor {
    fn pointer_types(
        &self,
        list: &PointerList,
        group: &'static str,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let mut types = line().flex_wrap();
        for kind in DataType::ALL {
            types = types.child(
                chip(
                    format!("ptr-{group}-{kind:?}"),
                    kind.label(),
                    list.kind == kind,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(l) = this.pointer_list.as_mut()
                        && l.job.is_none()
                    {
                        if let Err(error) = crate::app_state::AppState::record_pointer_type(kind) {
                            l.message = error;
                        }
                        l.kind = kind;
                        l.rows.clear();
                        cx.notify();
                    }
                })),
            );
        }
        types
    }

    fn pointer_scrollbar(
        &self,
        list: &PointerList,
        count: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let handle = list.scroll.0.borrow().base_handle.clone();
        let track = f32::from(handle.bounds().size.height);
        let content = count as f32 * 27.;
        let range = (content - track).max(0.);
        let mut bar = div()
            .id("ptr-scroll")
            .relative()
            .w(px(12.))
            .h_full()
            .flex_none()
            .bg(rgb(0x10161F));
        if range > 0. && track > 0. {
            let thumb = (track * track / content).max(24.).min(track);
            let travel = (track - thumb).max(1.);
            let top = (-f32::from(handle.offset().y) / range).clamp(0., 1.) * travel;
            let jump = move |y: Pixels| {
                let pos = f32::from(y - handle.bounds().origin.y) - thumb * 0.5;
                handle.set_offset(point(px(0.), px(-(pos / travel).clamp(0., 1.) * range)));
            };
            let drag = jump.clone();
            bar = bar
                .cursor_pointer()
                .child(
                    div()
                        .absolute()
                        .left(px(2.))
                        .top(px(top))
                        .w(px(8.))
                        .h(px(thumb))
                        .rounded(px(4.))
                        .bg(rgb(0x52687F)),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |_, event: &MouseDownEvent, _, cx| {
                        jump(event.position.y);
                        cx.notify();
                        cx.stop_propagation();
                    }),
                )
                .on_mouse_move(cx.listener(move |_, event: &MouseMoveEvent, _, cx| {
                    if event.dragging() {
                        drag(event.position.y);
                        cx.notify();
                    }
                }));
        }
        bar.into_any_element()
    }

    fn adopt_pointer(&mut self, cx: &mut Context<Self>) {
        let Some(list) = self.pointer_list.as_mut() else {
            return;
        };
        let Some(name) = self.graph.process_name(list.id).map(str::to_owned) else {
            return;
        };
        let Some(NodeKind::BaseFinder { settings }) =
            self.graph.node_mut(list.id).map(|n| &mut n.kind)
        else {
            return;
        };
        let result = (|| {
            if !name.eq_ignore_ascii_case(&settings.process) {
                return Err("进程与列表不匹配".to_owned());
            }
            let path = settings.paths.get(settings.cursor).ok_or("请先选择指针")?;
            let pid = crate::hack::find_pid_by_name(&name).ok_or("未找到进程")?;
            let (address, _) = rescan::samples(pid, std::slice::from_ref(path), list.kind)?
                .pop()
                .flatten()
                .ok_or("所选路径当前不可读")?;
            if let Some(Some((shown, _))) = settings
                .cursor
                .checked_sub(list.first)
                .and_then(|i| list.rows.get(i))
                && *shown != address
            {
                return Err("地址已变化，请核对刷新后的结果".into());
            }
            settings.address = address as u64;
            settings.applied = Some(settings.cursor);
            list.form.address.update(cx, |state, cx| {
                state.set_content_silent(format!("{address:X}"), cx)
            });
            Ok(format!("已采用第 {} 条 · {address:X}", settings.cursor + 1))
        })();
        list.message = match result {
            Ok(msg) => {
                voice::key_feedback();
                msg
            }
            Err(msg) => {
                voice::error_feedback();
                msg
            }
        };
        self.sync_runtime_graph();
        cx.notify();
    }

    pub(super) fn render_pointer_list(
        &self,
        width: f32,
        height: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(list) = self.pointer_list.as_ref() else {
            return div().into_any_element();
        };
        let id = list.id;
        let Some(settings) = self.pointer_settings(id) else {
            return div().into_any_element();
        };
        let count = settings.paths.len();
        let table_width = (width - 40.).min(1340.).max(320.);
        let columns = if settings.max_depth > 5
            || settings
                .paths
                .get(count.saturating_sub(1))
                .is_some_and(|p| p.offsets.len() > 5)
        {
            6
        } else {
            5
        };
        let base_w = (table_width * 0.265).clamp(116., 325.);
        let col_w = ((table_width - base_w) * 0.55 / columns as f32).clamp(32., 88.);
        let mut actions = line();
        if list.job.is_some() {
            actions = actions.child(button("ptr-stop", "停止扫描").on_click(cx.listener(
                |this, _, _, cx| {
                    if let Some(list) = this.pointer_list.as_mut() {
                        list.stop();
                        cx.notify();
                    }
                },
            )));
        } else {
            if list.undo.is_some() {
                actions = actions.child(button("ptr-undo", "撤销复筛").on_click(cx.listener(
                    move |this, _, _, cx| {
                        if let Some(list) = this.pointer_list.as_mut()
                            && let Some(snapshot) = list.undo.take()
                            && let Some(NodeKind::BaseFinder { settings }) =
                                this.graph.node_mut(id).map(|n| &mut n.kind)
                        {
                            *settings = snapshot;
                            list.reset(settings.cursor);
                            list.message = "已恢复复筛前的列表".into();
                            list.form.address.update(cx, |state, cx| {
                                state.set_content_silent(format!("{:X}", settings.address), cx)
                            });
                            this.sync_runtime_graph();
                            cx.notify();
                        }
                    },
                )));
            }
            actions = actions.child(button("ptr-rescan", "重新扫描列表").on_click(cx.listener(
                |this, _, _, cx| {
                    if let Some(list) = this.pointer_list.as_mut() {
                        list.message.clear();
                        list.dialog = true;
                        cx.notify();
                    }
                },
            )));
        }
        actions = actions.child(
            button("ptr-close", "关闭")
                .on_click(cx.listener(|this, _, window, cx| this.close_pointer_layer(window, cx))),
        );
        let header = line()
            .justify_between()
            .px(px(16.))
            .py(px(12.))
            .child(
                line()
                    .flex_1()
                    .min_w(px(0.))
                    .child(div().flex_none().text_size(px(16.)).child("指针扫描器"))
                    .child(
                        div()
                            .min_w(px(0.))
                            .truncate()
                            .text_color(rgb(COLOR_MUTED))
                            .text_size(px(12.))
                            .child(settings.process.clone()),
                    ),
            )
            .child(actions.flex_none());
        let mut headings = div()
            .flex()
            .h(px(31.))
            .items_center()
            .flex_none()
            .bg(rgb(0x202A37))
            .border_y_1()
            .border_color(rgb(COLOR_BORDER))
            .text_color(rgb(0xB5C7DA))
            .child(cell("基址".into(), base_w));
        for i in 0..columns {
            headings = headings.child(cell(format!("偏移 {i}"), col_w));
        }
        headings = headings.child(div().px(px(8.)).child("指针 · 地址 = 数值"));
        let rows = uniform_list(
            format!("ptr-rows-{id}"),
            count,
            cx.processor(move |this, range: Range<usize>, _, cx| {
                let Some(list) = this.pointer_list.as_mut() else {
                    return Vec::new();
                };
                list.visible = range.clone();
                let Some(NodeKind::BaseFinder { settings }) = this.graph.node(id).map(|n| &n.kind)
                else {
                    return Vec::new();
                };
                range
                    .filter_map(|index| {
                        let path = settings.paths.get(index)?;
                        let selected = index == settings.cursor;
                        let applied = settings.applied == Some(index);
                        let value = index.checked_sub(list.first).and_then(|i| list.rows.get(i));
                        let pointer = match value {
                            Some(Some((addr, value))) => format!("{addr:X} = {value}"),
                            Some(None) => "—".into(),
                            None if list.offline.is_some() => "—".into(),
                            None => "…".into(),
                        };
                        let mut row = div()
                            .id(("ptr-row", index))
                            .w_full()
                            .h(px(27.))
                            .flex()
                            .items_center()
                            .cursor_pointer()
                            .font_family("Consolas")
                            .text_size(px(13.))
                            .bg(rgb(if selected {
                                0x214268
                            } else if index % 2 == 0 {
                                0x111820
                            } else {
                                0x141C26
                            }))
                            .when(!selected, |row| row.hover(|s| s.bg(rgb(0x223044))))
                            .child(
                                cell(format!("\"{}\"+{:08X}", path.module, path.rva), base_w)
                                    .text_color(rgb(if applied {
                                        COLOR_RUNNING
                                    } else {
                                        0xDEEBF8
                                    })),
                            );
                        for i in 0..columns {
                            row = row.child(cell(
                                path.offsets
                                    .get(i)
                                    .map(|off| format!("{off:X}"))
                                    .unwrap_or_default(),
                                col_w,
                            ));
                        }
                        Some(
                            row.child(
                                div()
                                    .px(px(8.))
                                    .flex_1()
                                    .min_w(px(0.))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_color(rgb(if matches!(value, Some(Some(_))) {
                                        0xD3E2F1
                                    } else {
                                        COLOR_MUTED
                                    }))
                                    .child(pointer),
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    if let Some(NodeKind::BaseFinder { settings }) =
                                        this.graph.node_mut(id).map(|n| &mut n.kind)
                                        && index < settings.paths.len()
                                    {
                                        settings.cursor = index;
                                        cx.notify();
                                    }
                                },
                            )),
                        )
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&list.scroll)
        .size_full();
        let mut footer = line().h(px(46.)).px(px(14.)).justify_between().flex_none();
        let message = if let Some(job) = list.job.as_ref() {
            format!(
                "第 {} 轮 · 正在扫描 {} / {count}　{}",
                job.round + 1,
                job.progress.scanned.load(Ordering::Relaxed),
                list.message
            )
        } else if let Some(error) = list.offline.as_ref() {
            error.clone()
        } else {
            list.message.clone()
        };
        let selected = settings.cursor.saturating_add(1);
        let applied = settings
            .applied
            .map(|i| format!("已采用第 {} 条", i + 1))
            .unwrap_or_else(|| "尚未采用".into());
        footer = footer
            .child(
                line()
                    .child(format!("已选第 {selected} 条"))
                    .child(div().text_color(rgb(COLOR_RUNNING)).child(applied)),
            )
            .child(div().text_color(rgb(COLOR_ACCENT)).child(message));
        if list.job.is_none() {
            footer = footer.child(
                button("ptr-apply", "采用所选路径")
                    .on_click(cx.listener(|this, _, _, cx| this.adopt_pointer(cx))),
            );
        }
        let panel = div()
            .relative()
            .w(px(table_width))
            .h(px((height - 44.).max(240.)))
            .rounded(px(10.))
            .overflow_hidden()
            .flex()
            .flex_col()
            .bg(rgb(COLOR_PANEL))
            .border_1()
            .border_color(rgb(COLOR_BORDER))
            .text_size(px(12.))
            .child(header)
            .child(
                line()
                    .px(px(14.))
                    .pb(px(10.))
                    .justify_between()
                    .child(self.pointer_types(list, "main", cx))
                    .child(
                        div()
                            .text_color(rgb(COLOR_ACCENT))
                            .child(format!("指针路径  {count}")),
                    ),
            )
            .child(headings)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h(px(0.))
                    .bg(rgb(0x111820))
                    .child(div().flex_1().min_w(px(0.)).h_full().child(rows))
                    .child(self.pointer_scrollbar(list, count, cx)),
            )
            .child(footer);
        let mut root = layer().child(panel);
        if list.dialog {
            root = root.child(self.render_rescan(list, height, cx));
        }
        root.into_any_element()
    }
}

impl Editor {
    fn render_rescan(&self, list: &PointerList, height: f32, cx: &mut Context<Self>) -> AnyElement {
        let form = &list.form;
        let mut modes = line().flex_wrap();
        for (key, label, mode) in [
            ("address", "要查找的地址", Mode::Address),
            ("value", "要查找的数值", Mode::Value),
            ("valid", "仅保留可访问", Mode::Readable),
            ("invalid", "仅保留无效", Mode::Unreadable),
        ] {
            modes = modes.child(
                chip(format!("ptr-mode-{key}"), label, form.mode == mode).on_click(cx.listener(
                    move |this, _, _, cx| {
                        if let Some(list) = this.pointer_list.as_mut() {
                            list.form.mode = mode;
                            list.message.clear();
                            cx.notify();
                        }
                    },
                )),
            );
        }
        let mut options = div().flex().flex_col().gap(px(12.)).child(modes);
        let field = |control: &Entity<InputState>, hint: &'static str, cx: &mut Context<Self>| {
            div().flex_1().min_w(px(0.)).child(
                input(control, cx)
                    .placeholder(hint)
                    .w_full()
                    .h(px(32.))
                    .px(px(8.))
                    .rounded(px(5.))
                    .border_1()
                    .border_color(rgb(0x344356))
                    .bg(rgb(COLOR_BG))
                    .text_size(px(13.))
                    .text_color(rgb(COLOR_TEXT)),
            )
        };
        let label = |name: &'static str| div().w(px(106.)).text_color(rgb(0xB2C2D2)).child(name);
        if form.mode == Mode::Address {
            options = options.child(line().child(label("目标地址 HEX")).child(field(
                &form.address,
                "本局地址",
                cx,
            )));
        } else {
            options = options.child(self.pointer_types(list, "filter", cx));
            if form.mode == Mode::Value {
                options = options.child(line().child(label("目标数值")).child(field(
                    &form.value,
                    "精确匹配",
                    cx,
                )));
            }
        }
        let repeat = chip(
            "ptr-repeat".into(),
            if form.repeat {
                "☑ 重复扫描至停止"
            } else {
                "☐ 重复扫描至停止"
            },
            form.repeat,
        )
        .on_click(cx.listener(|this, _, _, cx| {
            if let Some(list) = this.pointer_list.as_mut() {
                list.form.repeat = !list.form.repeat;
                cx.notify();
            }
        }));
        if form.mode == Mode::Readable {
            let zero = chip(
                "ptr-zero".into(),
                if form.exclude_zero {
                    "☑ 过滤 0 值"
                } else {
                    "☐ 过滤 0 值"
                },
                form.exclude_zero,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                if let Some(list) = this.pointer_list.as_mut() {
                    list.form.exclude_zero = !list.form.exclude_zero;
                    cx.notify();
                }
            }));
            options = options.child(line().child(zero).child(repeat));
        } else {
            options = options
                .child(
                    div()
                        .border_t_1()
                        .border_color(rgb(COLOR_BORDER))
                        .pt(px(12.))
                        .text_color(rgb(COLOR_MUTED))
                        .child("附加条件 · 十六进制，留空不限"),
                )
                .child(
                    line()
                        .child(label("基址范围"))
                        .child(field(&form.min, "起始地址", cx))
                        .child("至")
                        .child(field(&form.max, "结束地址", cx)),
                )
                .child(
                    line()
                        .child(label("起始偏移"))
                        .child(field(&form.prefix, "如 8, 68", cx)),
                )
                .child(
                    line()
                        .child(label("结尾偏移"))
                        .child(field(&form.suffix, "如 30, 42C", cx)),
                )
                .child(
                    line()
                        .child(label("延时（秒）"))
                        .child(field(&form.delay, "0", cx))
                        .child(repeat),
                );
        }
        let dialog = div()
            .w(px(510.))
            .max_w_full()
            .max_h(px((height - 36.).max(220.)))
            .flex()
            .flex_col()
            .gap(px(16.))
            .rounded(px(10.))
            .p(px(20.))
            .bg(rgb(COLOR_PANEL))
            .border_1()
            .border_color(rgb(0x384656))
            .text_size(px(12.))
            .child(div().text_size(px(16.)).child("重新扫描指针列表"))
            .child(
                div()
                    .id("rescan-options")
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .child(options),
            )
            .when(!list.message.is_empty(), |d| {
                d.child(
                    div()
                        .text_color(rgb(COLOR_ERROR))
                        .child(list.message.clone()),
                )
            })
            .child(
                line()
                    .justify_end()
                    .child(button("ptr-cancel", "取消").on_click(
                        cx.listener(|this, _, window, cx| this.close_pointer_layer(window, cx)),
                    ))
                    .child(button("ptr-confirm", "确定").on_click(cx.listener(
                        |this, _, window, cx| match this.start_rescan(cx) {
                            Ok(()) => window.focus(&this.focus_handle, cx),
                            Err(error) => {
                                if let Some(list) = this.pointer_list.as_mut() {
                                    list.message = error;
                                    cx.notify();
                                }
                            }
                        },
                    ))),
            );
        layer().child(dialog).into_any_element()
    }
}

struct Job {
    progress: Arc<Progress>,
    results: Receiver<Result<Arc<Vec<BasePath>>, String>>,
    thread: std::thread::Thread,
    address: Option<usize>,
    repeat: bool,
    round: usize,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.progress.cancel.store(true, Ordering::Release);
        self.thread.unpark();
    }
}

pub(super) struct PointerList {
    id: u64,
    token: Arc<()>,
    scroll: UniformListScrollHandle,
    visible: Range<usize>,
    first: usize,
    rows: Rows,
    kind: DataType,
    form: Form,
    dialog: bool,
    message: String,
    offline: Option<String>,
    job: Option<Job>,
    undo: Option<BaseFinderSettings>,
}

impl PointerList {
    fn reset(&mut self, index: usize) {
        self.rows.clear();
        self.scroll.scroll_to_item(index, ScrollStrategy::Center);
    }

    fn stop(&mut self) {
        self.job = None;
        self.message = "已停止，保留上轮结果".into();
    }
}

impl Editor {
    fn pointer_settings(&self, id: u64) -> Option<&BaseFinderSettings> {
        match &self.graph.node(id)?.kind {
            NodeKind::BaseFinder { settings } => Some(settings),
            _ => None,
        }
    }

    pub(super) fn move_pointer_row(&mut self, delta: isize, cx: &mut Context<Self>) -> bool {
        let Some(list) = self.pointer_list.as_ref().filter(|l| !l.dialog) else {
            return false;
        };
        let Some(NodeKind::BaseFinder { settings }) =
            self.graph.node_mut(list.id).map(|n| &mut n.kind)
        else {
            return false;
        };
        settings.cursor = settings
            .cursor
            .saturating_add_signed(delta)
            .min(settings.paths.len().saturating_sub(1));
        list.scroll
            .scroll_to_item(settings.cursor, ScrollStrategy::Nearest);
        cx.notify();
        true
    }

    pub(super) fn open_pointer_list(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(settings) = self.pointer_settings(id) else {
            return;
        };
        let token = Arc::new(());
        let scroll = UniformListScrollHandle::new();
        scroll.scroll_to_item(settings.cursor, ScrollStrategy::Center);
        self.pointer_list = Some(PointerList {
            id,
            token: token.clone(),
            scroll,
            visible: 0..0,
            first: 0,
            rows: vec![],
            kind: crate::app_state::AppState::load().pointer_type,
            form: Form::new(settings.address, cx),
            dialog: false,
            message: String::new(),
            offline: None,
            job: None,
            undo: None,
        });
        self.editing_field = None;
        self.palette_open = false;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            let mut fast_poll = false;
            loop {
                executor
                    .timer(Duration::from_millis(if fast_poll { 40 } else { 180 }))
                    .await;
                let request = this
                    .update(cx, |this, cx| {
                        let list = this.pointer_list.as_ref()?;
                        if !Arc::ptr_eq(&list.token, &token) {
                            return None;
                        }
                        let id = list.id;
                        if this.pointer_settings(id).is_none() {
                            this.pointer_list = None;
                            cx.notify();
                            return None;
                        }
                        this.poll_rescan(cx);
                        fast_poll = this.pointer_list.as_ref().is_some_and(|l| l.job.is_some());
                        let list = this.pointer_list.as_ref()?;
                        let settings = this.pointer_settings(id)?;
                        let name = this
                            .graph
                            .process_name(id)
                            .filter(|n| n.eq_ignore_ascii_case(&settings.process))
                            .map(str::to_owned);
                        let end = list.visible.end.min(settings.paths.len());
                        let range = list.visible.start.min(end)..end;
                        Some((name, settings.paths.clone(), range, list.kind))
                    })
                    .ok()
                    .flatten();
                let Some((name, paths, range, kind)) = request else {
                    break;
                };
                if range.is_empty() {
                    continue;
                }
                let first = range.start;
                let batch = paths.clone();
                let result = executor
                    .spawn(async move {
                        let name = name.ok_or("请连接原进程")?;
                        let pid = crate::hack::find_pid_by_name(&name)
                            .ok_or_else(|| format!("等待进程 {name}"))?;
                        rescan::samples(pid, &batch[range], kind)
                    })
                    .await;
                if this
                    .update(cx, |this, cx| {
                        if !this
                            .pointer_settings(id)
                            .is_some_and(|s| Arc::ptr_eq(&s.paths, &paths))
                        {
                            return;
                        }
                        let Some(list) = this
                            .pointer_list
                            .as_mut()
                            .filter(|l| Arc::ptr_eq(&l.token, &token) && l.kind == kind)
                        else {
                            return;
                        };
                        let (rows, error) = match result {
                            Ok(rows) => (rows, None),
                            Err(error) => (vec![], Some(error)),
                        };
                        if list.first != first || list.rows != rows || list.offline != error {
                            list.first = first;
                            list.rows = rows;
                            list.offline = error;
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    pub(super) fn close_pointer_layer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(list) = self.pointer_list.as_mut()
            && list.dialog
        {
            list.dialog = false;
            list.message.clear();
        } else {
            self.pointer_list = None;
        }
        window.focus(&self.focus_handle, cx);
        cx.notify();
    }

    fn start_rescan(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let list = self.pointer_list.as_ref().ok_or("指针列表已关闭")?;
        if list.job.is_some() || self.base_job.is_some() {
            return Err("已有扫描正在进行".into());
        }
        if self.runtime.as_ref().is_some_and(|rt| rt.is_running()) {
            return Err("请先停止流程再重新扫描".into());
        }
        let (filter, delay) = list.form.parse(list.kind, cx)?;
        let repeat = list.form.repeat;
        let interval = if list.form.mode == Mode::Readable {
            Duration::from_millis(50)
        } else {
            delay.max(Duration::from_millis(500))
        };
        let id = list.id;
        let name = self.graph.process_name(id).ok_or("未连接进程")?.to_owned();
        let settings = self.pointer_settings(id).ok_or("节点不存在")?.clone();
        if !name.eq_ignore_ascii_case(&settings.process) {
            return Err("请连接原进程再复筛".into());
        }
        let address = if let Criterion::Address(addr) = filter.criterion {
            Some(addr)
        } else {
            None
        };
        let mut paths = settings.paths.clone();
        let (tx, results) = mpsc::sync_channel(1);
        let progress = Arc::new(Progress::default());
        let worker = progress.clone();
        let thread = std::thread::spawn(move || {
            let mut wait = delay;

            loop {
                if !wait.is_zero() {
                    std::thread::park_timeout(wait);
                }
                if worker.cancel.load(Ordering::Acquire) {
                    break;
                }
                worker.scanned.store(0, Ordering::Relaxed);
                let result = (|| {
                    let pid = crate::hack::find_pid_by_name(&name)
                        .ok_or_else(|| format!("未找到进程 {name}"))?;
                    let kept = rescan::rescan(pid, &paths, &filter, &worker)?;
                    if crate::hack::find_pid_by_name(&name) != Some(pid) {
                        return Err("进程已切换，请重试".into());
                    }
                    if kept.is_empty() {
                        return Err("匹配 0 条，已保留上轮列表".into());
                    }
                    if kept.len() != paths.len() {
                        paths = Arc::new(kept);
                    }
                    Ok(paths.clone())
                })();
                let done = result.is_err() || !repeat;
                if tx.send(result).is_err() || done {
                    break;
                }
                wait = interval;
            }
        })
        .thread()
        .clone();
        let list = self.pointer_list.as_mut().unwrap();
        list.dialog = false;
        list.message.clear();
        list.job = Some(Job {
            progress,
            results,
            thread,
            address,
            repeat,
            round: 0,
        });
        cx.notify();
        Ok(())
    }

    fn poll_rescan(&mut self, cx: &mut Context<Self>) {
        let Some(list) = self.pointer_list.as_mut() else {
            return;
        };
        let Some(job) = list.job.as_mut() else {
            return;
        };
        let Some(NodeKind::BaseFinder { settings }) =
            self.graph.node_mut(list.id).map(|n| &mut n.kind)
        else {
            return;
        };
        let result = match job.results.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => {
                cx.notify();
                return;
            }
            Err(TryRecvError::Disconnected) => Err("扫描线程已退出".into()),
        };
        match result {
            Err(message) => {
                list.job = None;
                list.message = message;
                voice::error_feedback();
            }
            Ok(paths) => {
                if job.round == 0 {
                    list.undo = Some(settings.clone());
                }
                job.round += 1;
                let old = settings.paths.len();
                let process = settings.process.clone();
                super::base_finder::replace_paths(settings, process, paths, true);
                if let Some(address) = job.address {
                    settings.address = address as u64;
                }
                list.message = format!(
                    "第 {} 轮 · {} → {} 条",
                    job.round,
                    old,
                    settings.paths.len()
                );
                let first = job.round == 1;
                if !job.repeat {
                    list.job = None;
                    voice::key_feedback();
                }
                if first || old != settings.paths.len() {
                    list.reset(settings.cursor);
                }
            }
        }
        cx.notify();
    }
}
