use crate::editor::Editor;
use crate::kmauto::ui::Workspace as KMAutoWorkspace;
use crate::overlay::SharedOverlay;
use gpui::{
    AnyWindowHandle, AppContext, Context, Entity, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Render, Role, Styled, Window, div, prelude::FluentBuilder, px, rgb,
};
use gpuikit::a11y::{A11y, Announce};

pub const SIDEBAR_WIDTH: f32 = 172.0;
const COLOR_BG: u32 = 0x0C1016;
const COLOR_PANEL: u32 = 0x111720;
const COLOR_BORDER: u32 = 0x283344;
const COLOR_TEXT: u32 = 0xE6ECF5;
const COLOR_MUTED: u32 = 0x8C98AA;
const COLOR_ACCENT: u32 = 0x79B8FF;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    HackCanvas,
    KMAuto,
}

pub struct Shell {
    page: Page,
    editor: Entity<Editor>,
    kmauto: Option<Entity<KMAutoWorkspace>>,
    overlay_window: AnyWindowHandle,
    close_confirm_open: bool,
}

impl Shell {
    pub fn new(
        overlay_window: AnyWindowHandle,
        overlay: std::sync::Arc<SharedOverlay>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            page: Page::HackCanvas,
            editor: cx.new(|cx| Editor::new(overlay, window, cx)),
            kmauto: None,
            overlay_window,
            close_confirm_open: false,
        }
    }

    fn confirm_close(&mut self, window: &Window, cx: &mut Context<Self>) -> bool {
        let editor_dirty = self.editor.read(cx).has_unsaved_changes();
        let kmauto_dirty = self
            .kmauto
            .as_ref()
            .is_some_and(|workspace| workspace.read(cx).has_unsaved_changes());
        if !editor_dirty && !kmauto_dirty {
            return true;
        }
        if self.close_confirm_open {
            return false;
        }
        self.close_confirm_open = true;
        let changed = match (editor_dirty, kmauto_dirty) {
            (true, true) => "透视画布和 KMAuto",
            (true, false) => "透视画布",
            (false, true) => "KMAuto",
            (false, false) => unreachable!(),
        };
        let window_handle = window.window_handle();
        let overlay_window = self.overlay_window;
        let dialog = rfd::AsyncMessageDialog::new()
            .set_parent(window)
            .set_level(rfd::MessageLevel::Warning)
            .set_title("未保存的更改")
            .set_description(format!(
                "{changed} 中有未保存的修改。\n是：保存并退出；否：放弃修改；取消：返回编辑。"
            ))
            .set_buttons(rfd::MessageButtons::YesNoCancel);
        cx.spawn(async move |this, cx| {
            let result = dialog.show().await;
            let should_close = match result {
                rfd::MessageDialogResult::Yes => this
                    .update(cx, |this, cx| {
                        let editor_saved = !this.editor.read(cx).has_unsaved_changes()
                            || this
                                .editor
                                .update(cx, |editor, cx| editor.save_for_close(cx));
                        if !editor_saved {
                            return false;
                        }
                        this.kmauto.as_ref().is_none_or(|workspace| {
                            !workspace.read(cx).has_unsaved_changes()
                                || workspace
                                    .update(cx, |workspace, cx| workspace.save_for_close(cx))
                        })
                    })
                    .unwrap_or(false),
                rfd::MessageDialogResult::No => true,
                rfd::MessageDialogResult::Cancel
                | rfd::MessageDialogResult::Ok
                | rfd::MessageDialogResult::Custom(_) => false,
            };
            if should_close {
                let _ = overlay_window.update(cx, |_, window, _| window.remove_window());
                let _ = window_handle.update(cx, |_, window, _| window.remove_window());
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

    fn ensure_kmauto(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<KMAutoWorkspace> {
        let workspace = self
            .kmauto
            .get_or_insert_with(|| cx.new(|cx| KMAutoWorkspace::new(window, cx)))
            .clone();
        workspace.update(cx, |workspace, cx| {
            workspace.focus_workspace(window, cx);
        });
        workspace
    }

    fn select_page(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        if self.page == page {
            return;
        }
        self.page = page;
        match page {
            Page::HackCanvas => {
                self.editor.update(cx, |editor, cx| {
                    editor.focus_editor(window, cx);
                });
            }
            Page::KMAuto => {
                self.ensure_kmauto(window, cx);
            }
        }
        cx.notify();
    }

    fn navigation_item(
        &self,
        page: Page,
        title: &'static str,
        accent: u32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let selected = self.page == page;
        div()
            .id(match page {
                Page::HackCanvas => "nav-hack-canvas",
                Page::KMAuto => "nav-kmauto",
            })
            .announce(A11y::new(Role::Button).name(title).focusable())
            .w_full()
            .h(px(42.0))
            .px(px(10.0))
            .flex()
            .items_center()
            .gap(px(10.0))
            .rounded(px(7.0))
            .when(selected, |item| item.bg(rgb(0x1C2633)))
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    this.select_page(page, window, cx);
                    cx.stop_propagation();
                }),
            )
            .child(
                div()
                    .w(px(18.0))
                    .h(px(18.0))
                    .rounded(px(5.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(rgb(accent).opacity(if selected { 1.0 } else { 0.72 }))
                    .child(div().w(px(6.0)).h(px(6.0)).rounded_full().bg(rgb(0x091018))),
            )
            .child(
                div()
                    .text_size(px(13.0))
                    .text_color(rgb(if selected { COLOR_TEXT } else { 0xC6D0DE }))
                    .child(title),
            )
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let overlay_window = self.overlay_window;
        let shell = cx.weak_entity();
        window.on_window_should_close(cx, move |window, app| {
            let should_close = shell
                .update(app, |this, cx| this.confirm_close(window, cx))
                .unwrap_or(false);
            if should_close {
                let _ = overlay_window.update(app, |_, window, _| {
                    window.remove_window();
                });
            }
            should_close
        });
        let page = match self.page {
            Page::HackCanvas => self.editor.clone().into_any_element(),
            Page::KMAuto => self
                .kmauto
                .as_ref()
                .map(|workspace| workspace.clone().into_any_element())
                .unwrap_or_else(|| {
                    self.ensure_kmauto(window, cx);
                    self.kmauto
                        .as_ref()
                        .expect("KMAuto workspace should exist")
                        .clone()
                        .into_any_element()
                }),
        };

        div()
            .flex()
            .size_full()
            .bg(rgb(COLOR_BG))
            .text_color(rgb(COLOR_TEXT))
            .child(
                div()
                    .w(px(SIDEBAR_WIDTH))
                    .h_full()
                    .flex()
                    .flex_col()
                    .border_r_1()
                    .border_color(rgb(COLOR_BORDER))
                    .bg(rgb(COLOR_PANEL))
                    .child(
                        div()
                            .h(px(64.0))
                            .px(px(14.0))
                            .flex()
                            .items_center()
                            .gap(px(9.0))
                            .border_b_1()
                            .border_color(rgb(COLOR_BORDER))
                            .child(
                                div()
                                    .w(px(9.0))
                                    .h(px(9.0))
                                    .rounded_full()
                                    .bg(rgb(COLOR_ACCENT)),
                            )
                            .child(div().text_size(px(15.0)).child("HackStudio")),
                    )
                    .child(
                        div()
                            .p(px(8.0))
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(self.navigation_item(Page::HackCanvas, "透视画布", 0x59C98E, cx))
                            .child(self.navigation_item(Page::KMAuto, "KMAuto", 0xA970FF, cx)),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .px(px(14.0))
                            .py(px(12.0))
                            .text_size(px(10.0))
                            .text_color(rgb(COLOR_MUTED))
                            .child("Rust · GPUI"),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .h_full()
                    .overflow_hidden()
                    .child(page),
            )
    }
}
