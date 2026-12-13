use super::*;
use crate::kmauto::ui::{ChoiceOption, ChoicePickerKind};

pub(in crate::editor) struct Picker {
    node_id: u64,
    kind: ChoicePickerKind,
    anchor: (f32, f32),
    options: Vec<ChoiceOption>,
    scroll: ScrollHandle,
}

fn binding(kind: &Kind) -> Option<(ChoicePickerKind, String)> {
    match kind {
        Kind::Click { button }
        | Kind::ClickMatch { button }
        | Kind::MouseDown { button }
        | Kind::MouseUp { button }
        | Kind::DragMouse { button, .. }
        | Kind::IfMouseButtonDown { button } => Some((
            ChoicePickerKind::MouseButton,
            format!("{}键", button.label()),
        )),
        Kind::PressKey { key }
        | Kind::KeyDown { key }
        | Kind::KeyUp { key }
        | Kind::IfKeyDown { key } => Some((ChoicePickerKind::Key, key.clone())),
        _ => None,
    }
}

fn apply_binding(kind: &mut Kind, value: &str) -> bool {
    match kind {
        Kind::Click { button }
        | Kind::ClickMatch { button }
        | Kind::MouseDown { button }
        | Kind::MouseUp { button }
        | Kind::DragMouse { button, .. }
        | Kind::IfMouseButtonDown { button } => {
            let Some(next) = KmButton::parse(value) else {
                return false;
            };
            *button = next;
        }
        Kind::PressKey { key }
        | Kind::KeyDown { key }
        | Kind::KeyUp { key }
        | Kind::IfKeyDown { key } => {
            if crate::kmauto::execution::parse_key(value).is_none() {
                return false;
            }
            *key = value.to_owned();
        }
        _ => return false,
    }
    true
}

fn filter_options<'a>(
    kind: ChoicePickerKind,
    options: &'a [ChoiceOption],
    text: &str,
) -> Vec<std::borrow::Cow<'a, ChoiceOption>> {
    use std::borrow::Cow;
    let query = text.trim().to_ascii_lowercase();
    let mut filtered: Vec<_> = options
        .iter()
        .filter(|option| {
            query.is_empty()
                || [&option.value, &option.label, &option.search]
                    .iter()
                    .any(|term| term.to_ascii_lowercase().contains(&query))
        })
        .map(Cow::Borrowed)
        .collect();
    // 保留旧画布可直接输入的单字符和键名，如 LCTRL。
    if filtered.is_empty()
        && kind == ChoicePickerKind::Key
        && crate::kmauto::execution::parse_key(text).is_some()
    {
        filtered.push(Cow::Owned(ChoiceOption {
            value: text.trim().to_owned(),
            label: text.trim().to_owned(),
            search: String::new(),
        }));
    }
    filtered
}

impl Editor {
    pub(super) fn automation_choice_control(
        &self,
        id: u64,
        kind: &Kind,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (picker_kind, current) = binding(kind)?;
        Some(
            button(format!("km-choice-{id}"), format!("按键 · {current} ▾"))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.select_node(id, cx);
                    this.drag = None;
                    this.pending_connection = None;
                    let options = Workspace::choice_picker_options(picker_kind);
                    this.menu_selection = options
                        .iter()
                        .position(|item| {
                            item.value.eq_ignore_ascii_case(&current) || item.label == current
                        })
                        .unwrap_or(0);
                    let scroll = ScrollHandle::new();
                    scroll.scroll_to_item(this.menu_selection);
                    this.automation_choice = Some(Picker {
                        node_id: id,
                        kind: picker_kind,
                        anchor: this.pointer,
                        options,
                        scroll,
                    });
                    let search = this.menu_search_input.clone();
                    search.update(cx, |input, cx| input.set_content_silent("", cx));
                    window.on_next_frame(move |window, cx| {
                        search.read(cx).focus_handle(cx).focus(window, cx);
                    });
                    cx.stop_propagation();
                    cx.notify();
                }))
                .into_any_element(),
        )
    }

    pub(in crate::editor) fn reset_automation_choice_scroll(&self) {
        if let Some(picker) = &self.automation_choice {
            picker.scroll.scroll_to_item(0);
        }
    }

    fn move_automation_choice(&mut self, delta: isize, cx: &mut Context<Self>) {
        if let Some(picker) = &self.automation_choice {
            let text = self.menu_search_input.read(cx).content();
            let count = filter_options(picker.kind, &picker.options, text).len();
            if count > 0 {
                self.menu_selection =
                    (self.menu_selection as isize + delta).rem_euclid(count as isize) as usize;
                picker.scroll.scroll_to_item(self.menu_selection);
                cx.notify();
            }
        }
        cx.stop_propagation();
    }

    fn close_automation_choice(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.automation_choice = None;
        self.menu_search_input
            .update(cx, |input, cx| input.set_content_silent("", cx));
        self.focus_editor(window, cx);
        cx.stop_propagation();
        cx.notify();
    }

    fn choose_automation_binding(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.stop_propagation();
        let Some(picker) = &self.automation_choice else {
            return;
        };
        let text = self.menu_search_input.read(cx).content();
        let options = filter_options(picker.kind, &picker.options, text);
        let Some(option) = options.get(index) else {
            return;
        };
        if let Some(Node {
            kind: NodeKind::KMAuto(kind),
            ..
        }) = self.graph.node_mut(picker.node_id)
            && apply_binding(kind, &option.value)
        {
            self.sync_runtime_graph();
        }
        self.close_automation_choice(window, cx);
    }

    pub(in crate::editor) fn render_automation_choice(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(picker) = &self.automation_choice else {
            return div().into_any_element();
        };
        let text = self.menu_search_input.read(cx).content();
        let options = filter_options(picker.kind, &picker.options, text);
        let width = 272.0;
        let height = 56.0 + (picker.options.len().min(9) as f32 * 30.0);
        let left = picker
            .anchor
            .0
            .clamp(8.0, (self.canvas_size.0 - width - 8.0).max(8.0));
        let top = picker
            .anchor
            .1
            .clamp(8.0, (self.canvas_size.1 - height - 8.0).max(8.0));
        let mut rows = div()
            .id("km-choice-options")
            .w_full()
            .flex_1()
            .min_h(px(0.0))
            .overflow_y_scroll()
            .track_scroll(&picker.scroll);
        if options.is_empty() {
            rows = rows.child(
                div()
                    .p(px(8.0))
                    .text_color(rgb(COLOR_MUTED))
                    .child("无匹配项"),
            );
        }
        for (index, item) in options.into_iter().enumerate() {
            rows = rows.child(
                div()
                    .id(("km-option", index))
                    .h(px(30.0))
                    .px(px(8.0))
                    .flex()
                    .items_center()
                    .justify_between()
                    .cursor_pointer()
                    .rounded(px(5.0))
                    .when(index == self.menu_selection, |row| {
                        row.bg(rgb(COLOR_ACCENT).opacity(0.22))
                    })
                    .hover(|row| row.bg(rgb(COLOR_ACCENT).opacity(0.32)))
                    .child(item.label.clone())
                    .when(!item.label.eq_ignore_ascii_case(&item.value), |row| {
                        row.child(div().text_color(rgb(COLOR_MUTED)).child(item.value.clone()))
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.choose_automation_binding(index, window, cx);
                    })),
            );
        }

        let panel = div()
            .absolute()
            .left(px(left))
            .top(px(HEADER_HEIGHT + top))
            .w(px(width))
            .h(px(height))
            .flex()
            .flex_col()
            .gap(px(6.0))
            .p(px(8.0))
            .rounded(px(8.0))
            .border_1()
            .border_color(rgb(COLOR_BORDER))
            .bg(rgb(COLOR_PANEL))
            .text_size(px(12.0))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _, _, cx| cx.stop_propagation()),
            )
            .child(
                input(&self.menu_search_input, cx)
                    .placeholder("搜索按键")
                    .h(px(32.0))
                    .w_full()
                    .px(px(8.0))
                    .rounded(px(5.0))
                    .bg(rgb(COLOR_BG)),
            )
            .child(rows)
            .capture_action::<Up>(cx.listener(|this, _, _, cx| this.move_automation_choice(-1, cx)))
            .capture_action::<Down>(
                cx.listener(|this, _, _, cx| this.move_automation_choice(1, cx)),
            )
            .capture_action::<Enter>(cx.listener(|this, _, window, cx| {
                this.choose_automation_binding(this.menu_selection, window, cx);
            }))
            .capture_action::<Escape>(cx.listener(|this, _, window, cx| {
                this.close_automation_choice(window, cx);
            }));
        div()
            .absolute()
            .top(px(0.0))
            .left(px(0.0))
            .size_full()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.close_automation_choice(window, cx);
                }),
            )
            .child(panel)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn searches_labels_and_raw_key_names() {
        use ChoicePickerKind::{Key, MouseButton};
        let mouse = Workspace::choice_picker_options(MouseButton);
        assert_eq!(filter_options(MouseButton, &mouse, "侧键").len(), 2);
        assert_eq!(
            filter_options(MouseButton, &mouse, "FORWARD")[0].label,
            "前进键"
        );
        assert!(filter_options(MouseButton, &mouse, "LCTRL").is_empty());
        let keys = Workspace::choice_picker_options(Key);
        assert_eq!(filter_options(Key, &keys, " 回车 ")[0].value, "ENTER");
        assert_eq!(filter_options(Key, &keys, "numpad9")[0].label, "小键盘 9");
        assert_eq!(filter_options(Key, &keys, "LCTRL")[0].value, "LCTRL");
        assert!(filter_options(Key, &keys, "无效按键").is_empty());
    }

    #[test]
    fn mouse_binding_preserves_drag_parameters_and_supports_match() {
        let button = KmButton::Left;
        for mut kind in [
            Kind::Click { button },
            Kind::ClickMatch { button },
            Kind::MouseDown { button },
            Kind::MouseUp { button },
            Kind::IfMouseButtonDown { button },
            Kind::DragMouse {
                button,
                x: 123,
                y: -45,
                milliseconds: 789,
            },
        ] {
            let initial = kind.clone();
            assert!(apply_binding(&mut kind, "back"));
            assert_eq!(binding(&kind).unwrap().1, "后退键");
            assert!(apply_binding(&mut kind, "left"));
            assert_eq!(kind, initial);
        }
    }

    #[test]
    fn keyboard_binding_validates_input_and_skips_hotkeys() {
        for mut kind in [
            Kind::PressKey { key: "A".into() },
            Kind::KeyDown { key: "A".into() },
            Kind::KeyUp { key: "A".into() },
            Kind::IfKeyDown { key: "A".into() },
        ] {
            assert!(apply_binding(&mut kind, "F12"));
            assert!(!apply_binding(&mut kind, "INVALID"));
            assert_eq!(binding(&kind).unwrap().1, "F12");
        }
        assert!(
            binding(&Kind::Hotkey {
                keys: "CTRL, A".into()
            })
            .is_none()
        );
    }
}
