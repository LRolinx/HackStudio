#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

mod ai;
mod ai_http;
mod app_state;
mod base_scan;
mod canvas_core;
mod editor;
mod hack;
mod kmauto;
mod model;
mod overlay;
mod runtime;
mod self_scan;
mod shell;
mod target_scan;
mod ui_dialog;
mod voice;

// 按名称定位自身的测试不能与启动同名子进程的测试并发。
#[cfg(test)]
static TEST_EXE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

use gpui::{
    AnyWindowHandle, AppContext, Application, Bounds, TitlebarOptions, WindowBackgroundAppearance,
    WindowBounds, WindowKind, WindowOptions, px, size,
};
use model::Graph;
use overlay::{OverlayView, SharedOverlay, configure_overlay_window};
use shell::Shell;

fn main() {
    Application::with_platform(gpui_platform::current_platform(false))
        .with_assets(gpuikit::assets())
        .run(|cx| {
            gpuikit::init(cx);
            let overlay = SharedOverlay::new(&Graph::demo());

            let overlay_options = WindowOptions {
                window_bounds: Some(WindowBounds::Fullscreen(Bounds::centered(
                    None,
                    size(px(1920.0), px(1080.0)),
                    cx,
                ))),
                titlebar: None,
                focus: false,
                show: true,
                kind: WindowKind::PopUp,
                is_movable: false,
                is_resizable: false,
                is_minimizable: false,
                window_background: WindowBackgroundAppearance::Transparent,
                ..Default::default()
            };
            let overlay_window = cx
                .open_window(overlay_options, |window, cx| {
                    configure_overlay_window(window, &overlay);
                    cx.new(|cx| OverlayView::new(overlay.clone(), cx))
                })
                .expect("无法打开叠加层窗口");
            let overlay_handle: AnyWindowHandle = overlay_window.into();

            let editor_options = WindowOptions {
                window_bounds: Some(WindowBounds::Maximized(Bounds::centered(
                    None,
                    size(px(1440.0), px(900.0)),
                    cx,
                ))),
                titlebar: Some(TitlebarOptions {
                    title: Some("HackStudio".into()),
                    appears_transparent: false,
                    traffic_light_position: None,
                }),
                window_min_size: Some(size(px(980.0), px(640.0))),
                ..Default::default()
            };
            cx.open_window(editor_options, |window, cx| {
                cx.new(|cx| Shell::new(overlay_handle, overlay, window, cx))
            })
            .expect("无法打开编辑器窗口");
        });
}
