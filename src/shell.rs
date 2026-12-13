use crate::{
    app_state::AppState,
    editor::{Editor, HEADER_HEIGHT, WorkspaceEvent, WorkspaceFile},
    overlay::SharedOverlay,
};
use gpui::{
    AnyWindowHandle, AppContext, Context, Entity, Focusable, InteractiveElement, IntoElement,
    MouseButton, ParentElement, Render, StatefulInteractiveElement, Styled, Subscription, Window,
    div, prelude::FluentBuilder, px, rgb,
};
use gpuikit::{
    elements::{button::button, input::input},
    input::{
        InputState,
        bindings::{Enter, Escape, SelectAll},
    },
};
use std::{path::PathBuf, sync::Arc};

pub const SIDEBAR_WIDTH: f32 = 196.;
const PANEL: u32 = 0x111720;
const BORDER: u32 = 0x283344;
const MUTED: u32 = 0x99A9BD;
const ACCENT: u32 = 0x79B8FF;

#[derive(Clone, Copy, PartialEq)]
enum Edit {
    Menu,
    Name,
    Note,
    Delete,
}
struct Tab {
    editor: Entity<Editor>,
    _subscription: Subscription,
}
pub struct Shell {
    tabs: Vec<Tab>,
    active: usize,
    edit: Option<(usize, Edit)>,
    text: Entity<InputState>,
    dialog_focus: gpui::FocusHandle,
    overlay: Arc<SharedOverlay>,
    overlay_window: AnyWindowHandle,
    close_confirm_open: bool,
}

impl Shell {
    pub fn new(
        overlay_window: AnyWindowHandle,
        overlay: Arc<SharedOverlay>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut shell = Self {
            tabs: vec![],
            active: 0,
            edit: None,
            text: cx.new(|cx| InputState::new_singleline(cx)),
            dialog_focus: cx.focus_handle(),
            overlay,
            overlay_window,
            close_confirm_open: false,
        };
        let state = AppState::load();
        let mut paths = state.workspace_paths;
        if let Some(last) = &state.last_graph_path
            && !paths.contains(last)
        {
            paths.push(last.clone());
        }
        let mut active = 0;
        let mut failures = vec![];
        for path in paths {
            match WorkspaceFile::read(&path) {
                Ok(file) => {
                    if state.last_graph_path.as_ref() == Some(&path) {
                        active = shell.tabs.len();
                    }
                    shell.append(file, Some(path), window, cx);
                }
                Err(e) => failures.push(format!("{}：{e}", path.display())),
            }
        }
        if shell.tabs.is_empty() {
            shell.append(WorkspaceFile::new("工作区 1".into()), None, window, cx);
        }
        shell.activate(active, window, cx);
        if !failures.is_empty() {
            Self::alert(&failures.join("\n"));
        }
        shell
    }
    fn alert(text: &str) {
        let _guard = crate::ui_dialog::DialogGuard::new();
        rfd::MessageDialog::new()
            .set_title("工作区")
            .set_description(text)
            .set_level(rfd::MessageLevel::Warning)
            .show();
    }
    fn current(&self) -> &Entity<Editor> {
        &self.tabs[self.active].editor
    }
    fn remember(&self, cx: &Context<Self>) {
        let paths = self
            .tabs
            .iter()
            .filter_map(|t| t.editor.read(cx).current_path.clone())
            .collect();
        if let Err(error) =
            AppState::record_workspaces(paths, self.current().read(cx).current_path.clone())
        {
            Self::alert(&error);
        }
    }
    fn append(
        &mut self,
        file: WorkspaceFile,
        path: Option<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let editor = cx.new(|cx| Editor::new(self.overlay.clone(), file, path, window, cx));
        let sub = cx.subscribe_in(
            &editor,
            window,
            |this, _, event: &WorkspaceEvent, window, cx| {
                match event {
                    WorkspaceEvent::New => this.create(window, cx),
                    WorkspaceEvent::Open(path) => this.open(path.clone(), window, cx),
                    WorkspaceEvent::ToggleLeft => {
                        this.edit = None;
                        this.current().update(cx, |editor, cx| {
                            editor.sidebar_visible = !editor.sidebar_visible;
                            editor.focus_editor(window, cx);
                            cx.notify();
                        });
                    }
                    WorkspaceEvent::Saved => this.remember(cx),
                }
                cx.notify();
            },
        );
        self.tabs.push(Tab {
            editor,
            _subscription: sub,
        });
    }
    fn activate(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let old = self.current().read(cx);
        let (left, right) = (old.sidebar_visible, old.ai_panel_open);
        if self.active != index {
            self.current().update(cx, |e, cx| e.suspend_workspace(cx));
        }
        self.active = index;
        self.edit = None;
        self.current()
            .update(cx, |e, cx| e.activate_workspace(left, right, window, cx));
        self.remember(cx);
        cx.notify();
    }
    fn create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut n = 1;
        while self
            .tabs
            .iter()
            .any(|t| t.editor.read(cx).workspace_name() == format!("工作区 {n}"))
        {
            n += 1;
        }
        self.append(WorkspaceFile::new(format!("工作区 {n}")), None, window, cx);
        self.activate(self.tabs.len() - 1, window, cx);
    }
    fn open(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(i) = self.tabs.iter().position(|t| {
            t.editor.read(cx).current_path.as_ref().is_some_and(|p| {
                p == &path
                    || path
                        .canonicalize()
                        .is_ok_and(|a| p.canonicalize().ok() == Some(a))
            })
        }) {
            self.activate(i, window, cx);
            return;
        }
        match WorkspaceFile::read(&path) {
            Ok(file) => {
                self.append(file, Some(path), window, cx);
                self.activate(self.tabs.len() - 1, window, cx);
            }
            Err(e) => Self::alert(&format!("打开失败：{e}")),
        }
    }
    fn begin_edit(
        &mut self,
        index: usize,
        mode: Edit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edit = Some((index, mode));
        if mode == Edit::Delete {
            window.focus(&self.dialog_focus, cx);
        }
        if matches!(mode, Edit::Name | Edit::Note) {
            let e = self.tabs[index].editor.read(cx);
            let value = if mode == Edit::Name {
                e.workspace_name().to_owned()
            } else {
                e.note.clone()
            };
            self.text.update(cx, |input, cx| {
                input.set_content_silent(value, cx);
                input.focus_handle(cx).focus(window, cx);
                input.select_all(&SelectAll, window, cx);
            });
        }
        cx.notify();
    }
    fn finish_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((index, mode)) = self.edit else {
            return;
        };
        let value = self.text.read(cx).content().trim().to_owned();
        match mode {
            Edit::Name if value.is_empty() => return,
            Edit::Name => self.tabs[index]
                .editor
                .update(cx, |e, cx| e.set_workspace_name(value, cx)),
            Edit::Note => self.tabs[index].editor.update(cx, |e, cx| {
                e.note = value;
                cx.notify();
            }),
            Edit::Delete => {
                let active = self.current().read(cx);
                let (left, right) = (active.sidebar_visible, active.ai_panel_open);
                let removing_current = index == self.active;
                if removing_current {
                    self.current().update(cx, |e, cx| e.suspend_workspace(cx));
                }
                self.tabs.remove(index);
                if self.tabs.is_empty() {
                    self.append(WorkspaceFile::new("工作区 1".into()), None, window, cx);
                }
                self.active = if index < self.active {
                    self.active - 1
                } else {
                    self.active.min(self.tabs.len() - 1)
                };
                if removing_current {
                    self.current()
                        .update(cx, |e, cx| e.activate_workspace(left, right, window, cx));
                }
                self.remember(cx);
            }
            Edit::Menu => return,
        }
        self.cancel_edit(window, cx);
    }
    fn cancel_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.edit = None;
        self.current()
            .update(cx, |e, cx| e.focus_editor(window, cx));
        cx.notify();
    }
    fn confirm_close(&mut self, window: &Window, cx: &mut Context<Self>) -> bool {
        let dirty = self
            .tabs
            .iter()
            .filter(|t| t.editor.read(cx).has_unsaved_changes())
            .count();
        if dirty == 0 {
            return true;
        }
        if self.close_confirm_open {
            return false;
        }
        self.close_confirm_open = true;
        let handle = window.window_handle();
        let overlay_window = self.overlay_window;
        let prompt = rfd::AsyncMessageDialog::new()
            .set_parent(window)
            .set_title("未保存的工作区")
            .set_description(format!(
                "有 {dirty} 个工作区尚未保存。是否逐个保存后退出？选择“否”会放弃未保存的修改。"
            ))
            .set_buttons(rfd::MessageButtons::YesNoCancel);
        cx.spawn(async move |this, cx| {
            let close = match prompt.show().await {
                rfd::MessageDialogResult::Yes => loop {
                    let next = handle.update(cx, |_, window, cx| {
                        this.update(cx, |this, cx| {
                            this.tabs
                                .iter()
                                .find(|tab| tab.editor.read(cx).has_unsaved_changes())
                                .map(|tab| tab.editor.update(cx, |e, cx| e.save_graph(window, cx)))
                        })
                    });
                    match next {
                        Ok(Ok(Some(task))) => {
                            if !task.await {
                                break false;
                            }
                        }
                        Ok(Ok(None)) => break true,
                        _ => break false,
                    }
                },
                rfd::MessageDialogResult::No => true,
                _ => false,
            };
            if close {
                let _ = overlay_window.update(cx, |_, w, _| w.remove_window());
                let _ = handle.update(cx, |_, w, _| w.remove_window());
            } else {
                let _ = this.update(cx, |this, cx| {
                    this.close_confirm_open = false;
                    cx.notify();
                });
            }
        })
        .detach();
        false
    }

    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let mut list = div()
            .id("workspace-list")
            .flex_1()
            .min_h(px(0.))
            .overflow_y_scroll()
            .p(px(8.));
        for (i, tab) in self.tabs.iter().enumerate() {
            let e = tab.editor.read(cx);
            let selected = i == self.active;
            let mut row = div()
                .id(("workspace", i))
                .rounded(px(6.))
                .mb(px(4.))
                .cursor_pointer()
                .when(selected, |r| r.bg(rgb(0x1C3047)))
                .hover(|r| r.bg(rgb(0x223449)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| this.activate(i, window, cx)),
                )
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |this, _, window, cx| {
                        this.begin_edit(i, Edit::Menu, window, cx);
                        cx.stop_propagation();
                    }),
                )
                .child(
                    div()
                        .px(px(10.))
                        .py(px(10.))
                        .child(
                            div()
                                .flex()
                                .gap(px(9.))
                                .items_center()
                                .child(
                                    div()
                                        .size(px(7.))
                                        .flex_none()
                                        .rounded_full()
                                        .bg(rgb(if selected { ACCENT } else { 0x57677D })),
                                )
                                .child(
                                    div()
                                        .text_size(px(13.))
                                        .min_w(px(0.))
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .child(e.workspace_name().to_owned()),
                                ),
                        )
                        .when(!e.note.is_empty(), |r| {
                            r.child(
                                div()
                                    .mt(px(4.))
                                    .pl(px(16.))
                                    .text_size(px(11.))
                                    .text_color(rgb(MUTED))
                                    .child(e.note.clone()),
                            )
                        }),
                );
            if self.edit == Some((i, Edit::Menu)) {
                let mut menu = div()
                    .border_1()
                    .border_color(rgb(BORDER))
                    .rounded(px(6.))
                    .p(px(4.))
                    .bg(rgb(PANEL));
                for (mode, label) in [
                    (Edit::Name, "重命名"),
                    (
                        Edit::Note,
                        if e.note.is_empty() {
                            "添加备注"
                        } else {
                            "编辑备注"
                        },
                    ),
                    (Edit::Delete, "删除工作区"),
                ] {
                    menu = menu.child(
                        div()
                            .px(px(10.))
                            .py(px(6.))
                            .rounded(px(4.))
                            .text_size(px(12.))
                            .when(mode == Edit::Delete, |r| r.text_color(rgb(0xFF8888)))
                            .hover(|r| r.bg(rgb(0x273548)))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, window, cx| {
                                    this.begin_edit(i, mode, window, cx);
                                    cx.stop_propagation();
                                }),
                            )
                            .child(label),
                    );
                }
                row = row
                    .child(menu)
                    .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                        this.edit = None;
                        cx.notify();
                    }));
            }
            list = list.child(row);
        }
        div()
            .w(px(SIDEBAR_WIDTH))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .border_r_1()
            .border_color(rgb(BORDER))
            .bg(rgb(PANEL))
            .child(
                div()
                    .h(px(HEADER_HEIGHT))
                    .flex_none()
                    .px(px(14.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(rgb(BORDER))
                    .child(div().text_size(px(15.)).child("工作区"))
                    .child(
                        button("new-workspace", "＋")
                            .on_click(cx.listener(|this, _, window, cx| this.create(window, cx))),
                    ),
            )
            .child(list)
    }
}
impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let overlay_window = self.overlay_window;
        let shell = cx.weak_entity();
        window.on_window_should_close(cx, move |window, app| {
            let close = shell
                .update(app, |this, cx| this.confirm_close(window, cx))
                .unwrap_or(false);
            if close {
                let _ = overlay_window.update(app, |_, window, _| window.remove_window());
            }
            close
        });
        let left = self.current().read(cx).sidebar_visible;
        let mut root = div()
            .relative()
            .flex()
            .size_full()
            .bg(rgb(0x0C1016))
            .text_color(rgb(0xE6ECF5))
            .when(left, |r| r.child(self.sidebar(cx)))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.))
                    .h_full()
                    .overflow_hidden()
                    .child(self.current().clone()),
            );
        if let Some((i, mode)) = self.edit
            && mode != Edit::Menu
        {
            let title = match mode {
                Edit::Name => "重命名工作区",
                Edit::Note => "工作区备注",
                _ => "删除工作区",
            };
            let mut dialog = div()
                .track_focus(&self.dialog_focus)
                .w(px(370.))
                .p(px(18.))
                .rounded(px(10.))
                .bg(rgb(PANEL))
                .border_1()
                .border_color(rgb(BORDER))
                .flex()
                .flex_col()
                .gap(px(14.))
                .child(title);
            if mode == Edit::Delete {
                dialog = dialog.child(div().text_size(px(13.)).child(format!(
                    "从列表移除“{}”？未保存的修改将丢失，磁盘文件保留。",
                    self.tabs[i].editor.read(cx).workspace_name()
                )));
            } else {
                dialog = dialog.child(
                    input(&self.text, cx)
                        .w_full()
                        .h(px(34.))
                        .px(px(8.))
                        .border_1()
                        .border_color(rgb(BORDER))
                        .rounded(px(5.))
                        .bg(rgb(0x0C1016)),
                );
            }
            root = root.child(
                div()
                    .absolute()
                    .inset_0()
                    .occlude()
                    .bg(rgb(0).opacity(0.52))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        dialog.child(
                            div()
                                .flex()
                                .justify_end()
                                .gap(px(8.))
                                .child(button("cancel-workspace", "取消").on_click(
                                    cx.listener(|this, _, w, cx| this.cancel_edit(w, cx)),
                                ))
                                .child(
                                    button(
                                        "confirm-workspace",
                                        if mode == Edit::Delete {
                                            "删除"
                                        } else {
                                            "确定"
                                        },
                                    )
                                    .on_click(
                                        cx.listener(|this, _, w, cx| this.finish_edit(w, cx)),
                                    ),
                                ),
                        ),
                    ),
            );
        }
        root.capture_action::<Escape>(cx.listener(|this, _, w, cx| {
            if this.edit.is_some() {
                this.cancel_edit(w, cx);
                cx.stop_propagation();
            }
        }))
        .capture_action::<Enter>(cx.listener(|this, _, w, cx| {
            if matches!(this.edit, Some((_, Edit::Name | Edit::Note))) {
                this.finish_edit(w, cx);
                cx.stop_propagation();
            }
        }))
    }
}
