use crate::model::{Graph, NodeKind};
use gpui::{
    Bounds, Context, IntoElement, ParentElement, Pixels, Render, Styled, Window, canvas, div, fill,
    point, size,
};
use std::sync::{
    Arc, RwLock,
    atomic::{AtomicIsize, AtomicU64, Ordering},
};
use std::time::Duration;

#[derive(Clone, Debug)]
pub enum OverlayShape {
    Box {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        color: u32,
    },
    Crosshair {
        size: f32,
        color: u32,
    },
}

#[derive(Clone, Debug)]
pub struct OverlayScene {
    pub enabled: bool,
    pub shapes: Vec<OverlayShape>,
}

pub struct SharedOverlay {
    scene: RwLock<OverlayScene>,
    revision: AtomicU64,
    window_handle: AtomicIsize,
}

impl SharedOverlay {
    pub fn new(graph: &Graph) -> Arc<Self> {
        let shapes = overlay_shapes(graph);
        Arc::new(Self {
            scene: RwLock::new(OverlayScene {
                enabled: false,
                shapes,
            }),
            revision: AtomicU64::new(1),
            window_handle: AtomicIsize::new(0),
        })
    }

    pub fn update_graph(&self, graph: &Graph) {
        let mut scene = self.scene.write().expect("overlay scene poisoned");
        scene.shapes = overlay_shapes(graph);
        self.revision.fetch_add(1, Ordering::Release);
    }

    pub fn set_shapes(&self, shapes: Vec<OverlayShape>) {
        let mut scene = self.scene.write().expect("overlay scene poisoned");
        scene.shapes = shapes;
        self.revision.fetch_add(1, Ordering::Release);
    }

    pub fn set_enabled(&self, enabled: bool) {
        let mut scene = self.scene.write().expect("overlay scene poisoned");
        if scene.enabled != enabled {
            scene.enabled = enabled;
            self.revision.fetch_add(1, Ordering::Release);
        }
        drop(scene);
        self.set_window_visible(enabled);
    }

    fn attach_window(&self, hwnd: isize) {
        self.window_handle.store(hwnd, Ordering::Release);
        self.set_window_visible(false);
    }

    fn set_window_visible(&self, visible: bool) {
        #[cfg(windows)]
        {
            let hwnd = self.window_handle.load(Ordering::Acquire);
            if hwnd != 0 {
                use std::ffi::c_void;
                use windows::Win32::{
                    Foundation::HWND,
                    UI::WindowsAndMessaging::{SW_HIDE, SW_SHOWNOACTIVATE, ShowWindow},
                };
                unsafe {
                    let _ = ShowWindow(
                        HWND(hwnd as *mut c_void),
                        if visible { SW_SHOWNOACTIVATE } else { SW_HIDE },
                    );
                }
            }
        }
    }

    pub fn enabled(&self) -> bool {
        self.scene.read().expect("overlay scene poisoned").enabled
    }

    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::Acquire)
    }

    pub fn shapes(&self) -> Vec<OverlayShape> {
        self.scene
            .read()
            .expect("overlay scene poisoned")
            .shapes
            .clone()
    }
}

fn overlay_shapes(graph: &Graph) -> Vec<OverlayShape> {
    graph
        .nodes
        .iter()
        .filter_map(|node| match node.kind {
            NodeKind::BoxOverlay {
                x,
                y,
                width,
                height,
                color,
            } => Some(OverlayShape::Box {
                x,
                y,
                width,
                height,
                color,
            }),
            NodeKind::Crosshair { size, color } => Some(OverlayShape::Crosshair { size, color }),
            _ => None,
        })
        .collect()
}

pub struct OverlayView {
    shared: Arc<SharedOverlay>,
    seen_revision: u64,
}

impl OverlayView {
    pub fn new(shared: Arc<SharedOverlay>, cx: &mut Context<Self>) -> Self {
        let revision_source = shared.clone();
        let seen_revision = shared.revision();
        cx.spawn(async move |this, cx| {
            let executor = cx.background_executor().clone();
            loop {
                executor.timer(Duration::from_millis(16)).await;
                let revision = revision_source.revision();
                let Ok(keep_running) = this.update(cx, |this, cx| {
                    if this.seen_revision != revision {
                        this.seen_revision = revision;
                        cx.notify();
                    }
                    true
                }) else {
                    break;
                };
                if !keep_running {
                    break;
                }
            }
        })
        .detach();

        Self {
            shared,
            seen_revision,
        }
    }
}

impl Render for OverlayView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let enabled = self.shared.enabled();
        let shapes = if enabled {
            self.shared.shapes()
        } else {
            Vec::new()
        };

        div().size_full().child(
            canvas(
                |_, _, _| (),
                move |bounds, _, window, _| {
                    paint_overlay(bounds, &shapes, window);
                },
            )
            .size_full(),
        )
    }
}

fn paint_overlay(bounds: Bounds<Pixels>, shapes: &[OverlayShape], window: &mut Window) {
    let origin_x = f32::from(bounds.origin.x);
    let origin_y = f32::from(bounds.origin.y);
    let width = f32::from(bounds.size.width).max(1.0);
    let height = f32::from(bounds.size.height).max(1.0);

    for shape in shapes {
        match shape {
            OverlayShape::Box {
                x,
                y,
                width: box_width,
                height: box_height,
                color,
            } => {
                let left = origin_x + width * (*x / 100.0).clamp(0.0, 1.0);
                let top = origin_y + height * (*y / 100.0).clamp(0.0, 1.0);
                let right = (left + width * (*box_width / 100.0)).min(origin_x + width);
                let bottom = (top + height * (*box_height / 100.0)).min(origin_y + height);
                paint_box(left, top, right, bottom, *color, window);
            }
            OverlayShape::Crosshair { size, color } => {
                let center_x = origin_x + width / 2.0;
                let center_y = origin_y + height / 2.0;
                let half = *size / 2.0;
                paint_rect(
                    center_x - half,
                    center_y - 1.0,
                    center_x + half,
                    center_y + 1.0,
                    *color,
                    window,
                );
                paint_rect(
                    center_x - 1.0,
                    center_y - half,
                    center_x + 1.0,
                    center_y + half,
                    *color,
                    window,
                );
            }
        }
    }
}

fn paint_box(left: f32, top: f32, right: f32, bottom: f32, color: u32, window: &mut Window) {
    let thickness = 2.0;
    paint_rect(left, top, right, top + thickness, color, window);
    paint_rect(
        left,
        (bottom - thickness).max(top),
        right,
        bottom,
        color,
        window,
    );
    paint_rect(left, top, left + thickness, bottom, color, window);
    paint_rect(
        (right - thickness).max(left),
        top,
        right,
        bottom,
        color,
        window,
    );
}

fn paint_rect(left: f32, top: f32, right: f32, bottom: f32, color: u32, window: &mut Window) {
    if right <= left || bottom <= top {
        return;
    }
    let rect = gpui::bounds(
        point(gpui::px(left), gpui::px(top)),
        size(gpui::px(right - left), gpui::px(bottom - top)),
    );
    window.paint_quad(fill(rect, gpui::rgb(color & 0xFF_FFFF)));
}

#[cfg(windows)]
pub fn configure_overlay_window(window: &Window, shared: &SharedOverlay) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::ffi::c_void;
    use windows::Win32::{
        Foundation::HWND,
        UI::WindowsAndMessaging::{
            GWL_EXSTYLE, GetWindowLongPtrW, HWND_TOPMOST, SWP_FRAMECHANGED, SWP_NOACTIVATE,
            SWP_NOMOVE, SWP_NOSIZE, SetWindowLongPtrW, SetWindowPos, WS_EX_LAYERED,
            WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
        },
    };

    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return;
    };
    let hwnd = HWND(handle.hwnd.get() as *mut c_void);
    unsafe {
        let current = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let overlay_style =
            WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0 | WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0;
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, current | overlay_style as isize);
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
        shared.attach_window(hwnd.0 as isize);
    }
}

#[cfg(not(windows))]
pub fn configure_overlay_window(_window: &Window, _shared: &SharedOverlay) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn graph_nodes_are_projected_to_overlay_shapes() {
        let shared = SharedOverlay::new(&Graph::demo());
        assert_eq!(shared.shapes().len(), 2);
        assert!(!shared.enabled());
        shared.set_enabled(true);
        assert!(shared.enabled());
    }
}
