#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

mod canvas_core;
mod editor;
mod hack;
mod kmauto;
mod model;
mod overlay;
mod runtime;
mod shell;

use gpui::{
    AppContext, Application, Bounds, TitlebarOptions, WindowBackgroundAppearance, WindowBounds,
    WindowKind, WindowOptions, px, size,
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

            let editor_options = WindowOptions {
                window_bounds: Some(WindowBounds::Maximized(Bounds::centered(
                    None,
                    size(px(1440.0), px(900.0)),
                    cx,
                ))),
                titlebar: Some(TitlebarOptions {
                    title: Some("Hack Canvas".into()),
                    appears_transparent: false,
                    traffic_light_position: None,
                }),
                window_min_size: Some(size(px(980.0), px(640.0))),
                ..Default::default()
            };
            cx.open_window(editor_options, |window, cx| {
                cx.new(|cx| Shell::new(overlay.clone(), window, cx))
            })
            .expect("无法打开编辑器窗口");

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
            cx.open_window(overlay_options, |window, cx| {
                configure_overlay_window(window);
                cx.new(|cx| OverlayView::new(overlay, cx))
            })
            .expect("无法打开叠加层窗口");
        });
}
