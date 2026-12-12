use crate::model::{Graph, NodeKind, color_to_rgba};
use gpui::{
    AnyElement, App, Bounds, Context, IntoElement, ParentElement, PathBuilder, Pixels, Render,
    Styled, TextAlign, TextRun, Window, canvas, div, fill, img, point, px, relative, rgba, size,
};
use std::path::PathBuf;
use std::sync::{
    Arc, Mutex, RwLock,
    atomic::{AtomicIsize, AtomicU64, Ordering},
};
use std::time::Duration;

/// 曲线最多保留的控制点数量，避免异常输入产生海量采样。
pub const CURVE_MAX_POINTS: usize = 32;
/// 曲线每两个控制点之间的 Catmull-Rom 采样段数。
pub const CURVE_SAMPLES_PER_SEGMENT: usize = 16;
const CIRCLE_SEGMENTS: usize = 48;

#[derive(Clone, Debug, PartialEq)]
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
    FillRect {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        color: u32,
    },
    Line {
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
        thickness: f32,
        color: u32,
    },
    Curve {
        points: Vec<(f32, f32)>,
        thickness: f32,
        color: u32,
    },
    Circle {
        x: f32,
        y: f32,
        radius: f32,
        filled: bool,
        color: u32,
    },
    Text {
        x: f32,
        y: f32,
        size: f32,
        text: String,
        color: u32,
    },
    OutlinedText {
        x: f32,
        y: f32,
        size: f32,
        text: String,
        color: u32,
    },
    OutlinedCenteredText {
        y: f32,
        size: f32,
        text: String,
        color: u32,
    },
    OutlinedFooterText {
        x: f32,
        bottom: f32,
        size: f32,
        text: String,
        color: u32,
    },
    Image {
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        path: String,
        alpha: f32,
    },
}

fn paint_outlined_text(
    text: &str,
    font_size: f32,
    color: u32,
    anchor: (f32, f32),
    centered: bool,
    bottom: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let line_height = font_size * 1.3;
    let lines = text.lines().collect::<Vec<_>>();
    let top = anchor.1
        - if bottom {
            line_height * lines.len() as f32
        } else {
            0.0
        };
    let scale = window.scale_factor().max(1.0);
    let offset = 1.0 / scale;
    for (index, text) in lines.iter().enumerate() {
        let foreground = TextRun {
            len: text.len(),
            font: window.text_style().font(),
            color: overlay_background(color).into(),
            ..Default::default()
        };
        let outline = TextRun {
            color: overlay_background(0xFF000000).into(),
            ..foreground.clone()
        };
        let line = window.text_system().shape_line(
            (*text).to_owned().into(),
            px(font_size),
            &[foreground],
            None,
        );
        let border = window.text_system().shape_line(
            (*text).to_owned().into(),
            px(font_size),
            &[outline],
            None,
        );
        let x = anchor.0
            - if centered {
                f32::from(line.width()) / 2.0
            } else {
                0.0
            };
        let x = (x * scale).round() / scale;
        let y = ((top + index as f32 * line_height) * scale).round() / scale;
        for (dx, dy) in [
            (-offset, 0.0),
            (offset, 0.0),
            (0.0, -offset),
            (0.0, offset),
            (-offset, -offset),
            (offset, -offset),
            (-offset, offset),
            (offset, offset),
        ] {
            let _ = border.paint(
                point(px(x + dx), px(y + dy)),
                px(line_height),
                TextAlign::Left,
                None,
                window,
                cx,
            );
        }
        let _ = line.paint(
            point(px(x), px(y)),
            px(line_height),
            TextAlign::Left,
            None,
            window,
            cx,
        );
    }
}

/// 解析 `"x1,y1;x2,y2;..."` 形式的百分比坐标（至少 2 个点，最多 [`CURVE_MAX_POINTS`] 个）。
pub fn parse_curve_points(text: &str) -> Result<Vec<(f32, f32)>, String> {
    let mut points = Vec::new();
    for part in text.split(';') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let mut coords = part.split(',');
        let raw_x = coords.next().unwrap_or_default().trim();
        let raw_y = coords
            .next()
            .ok_or_else(|| format!("曲线点缺少 Y 坐标：{part}"))?
            .trim();
        if coords.next().is_some() {
            return Err(format!("曲线点格式错误：{part}"));
        }
        let x = raw_x
            .parse::<f32>()
            .map_err(|_| format!("曲线点 X 坐标无效：{part}"))?;
        let y = raw_y
            .parse::<f32>()
            .map_err(|_| format!("曲线点 Y 坐标无效：{part}"))?;
        if !x.is_finite() || !y.is_finite() {
            return Err(format!("曲线点坐标无效：{part}"));
        }
        points.push((x.clamp(0.0, 100.0), y.clamp(0.0, 100.0)));
        if points.len() >= CURVE_MAX_POINTS {
            break;
        }
    }
    if points.len() < 2 {
        return Err("曲线至少需要 2 个点".to_owned());
    }
    Ok(points)
}

/// 对控制点做 Catmull-Rom 平滑采样；2 个点直接返回折线端点。
pub fn sample_catmull_rom(points: &[(f32, f32)]) -> Vec<(f32, f32)> {
    if points.len() < 2 {
        return points.to_vec();
    }
    if points.len() == 2 {
        return points.to_vec();
    }
    let mut sampled = Vec::with_capacity((points.len() - 1) * CURVE_SAMPLES_PER_SEGMENT + 1);
    for index in 0..points.len() - 1 {
        let p0 = if index == 0 {
            points[index]
        } else {
            points[index - 1]
        };
        let p1 = points[index];
        let p2 = points[index + 1];
        let p3 = if index + 2 < points.len() {
            points[index + 2]
        } else {
            points[index + 1]
        };
        for step in 0..CURVE_SAMPLES_PER_SEGMENT {
            let t = step as f32 / CURVE_SAMPLES_PER_SEGMENT as f32;
            sampled.push(catmull_rom_point(p0, p1, p2, p3, t));
        }
    }
    if let Some(last) = points.last() {
        sampled.push(*last);
    }
    sampled
}

fn catmull_rom_point(
    p0: (f32, f32),
    p1: (f32, f32),
    p2: (f32, f32),
    p3: (f32, f32),
    t: f32,
) -> (f32, f32) {
    let t2 = t * t;
    let t3 = t2 * t;
    let interpolate = |a: f32, b: f32, c: f32, d: f32| {
        0.5 * (2.0 * b
            + (-a + c) * t
            + (2.0 * a - 5.0 * b + 4.0 * c - d) * t2
            + (-a + 3.0 * b - 3.0 * c + d) * t3)
    };
    (
        interpolate(p0.0, p1.0, p2.0, p3.0).clamp(0.0, 100.0),
        interpolate(p0.1, p1.1, p2.1, p3.1).clamp(0.0, 100.0),
    )
}

#[derive(Clone, Debug)]
pub struct OverlayScene {
    pub enabled: bool,
    pub shapes: Vec<OverlayShape>,
}

pub struct SharedOverlay {
    scene: RwLock<OverlayScene>,
    frame_source: RwLock<Option<Arc<Mutex<Box<dyn FnMut() -> Vec<OverlayShape> + Send>>>>>,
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
            frame_source: RwLock::new(None),
            revision: AtomicU64::new(1),
            window_handle: AtomicIsize::new(0),
        })
    }

    pub fn update_graph(&self, graph: &Graph) {
        if !self.animated() {
            self.set_shapes(overlay_shapes(graph));
        }
    }

    pub fn set_shapes(&self, shapes: Vec<OverlayShape>) {
        let was_live = self
            .frame_source
            .write()
            .expect("overlay source poisoned")
            .take()
            .is_some();
        let mut scene = self.scene.write().expect("overlay scene poisoned");
        if was_live || scene.shapes != shapes {
            scene.shapes = shapes;
            self.revision.fetch_add(1, Ordering::Release);
        }
    }

    /// Sample live coordinates immediately before an overlay frame is rendered.
    pub fn set_frame_source(&self, source: impl FnMut() -> Vec<OverlayShape> + Send + 'static) {
        *self.frame_source.write().expect("overlay source poisoned") =
            Some(Arc::new(Mutex::new(Box::new(source))));
        self.revision.fetch_add(1, Ordering::Release);
    }

    fn animated(&self) -> bool {
        self.frame_source
            .read()
            .expect("overlay source poisoned")
            .is_some()
    }

    pub fn set_enabled(&self, enabled: bool) {
        let mut scene = self.scene.write().expect("overlay scene poisoned");
        if scene.enabled != enabled {
            scene.enabled = enabled;
            self.revision.fetch_add(1, Ordering::Release);
            drop(scene);
            self.set_window_visible(enabled);
        }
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
        let source = self
            .frame_source
            .read()
            .expect("overlay source poisoned")
            .clone();
        if let Some(source) = source {
            return source.lock().expect("overlay frame poisoned")();
        }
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
        .filter_map(|node| match &node.kind {
            NodeKind::BoxOverlay {
                x,
                y,
                width,
                height,
                color,
            } => Some(OverlayShape::Box {
                x: *x,
                y: *y,
                width: *width,
                height: *height,
                color: *color,
            }),
            NodeKind::Crosshair { size, color } => Some(OverlayShape::Crosshair {
                size: *size,
                color: *color,
            }),
            NodeKind::FillRect {
                x,
                y,
                width,
                height,
                color,
            } => Some(OverlayShape::FillRect {
                x: *x,
                y: *y,
                width: *width,
                height: *height,
                color: *color,
            }),
            NodeKind::LineOverlay {
                x1,
                y1,
                x2,
                y2,
                thickness,
                color,
            } => Some(OverlayShape::Line {
                x1: *x1,
                y1: *y1,
                x2: *x2,
                y2: *y2,
                thickness: *thickness,
                color: *color,
            }),
            NodeKind::CurveOverlay {
                points,
                thickness,
                color,
            } => {
                let control_points = parse_curve_points(points).ok()?;
                Some(OverlayShape::Curve {
                    points: sample_catmull_rom(&control_points),
                    thickness: *thickness,
                    color: *color,
                })
            }
            NodeKind::CircleOverlay {
                x,
                y,
                radius,
                filled,
                color,
            } => Some(OverlayShape::Circle {
                x: *x,
                y: *y,
                radius: *radius,
                filled: *filled,
                color: *color,
            }),
            NodeKind::TextOverlay {
                x,
                y,
                size: font_size,
                text,
                color,
            } => Some(OverlayShape::Text {
                x: *x,
                y: *y,
                size: *font_size,
                text: text.clone(),
                color: *color,
            }),
            NodeKind::ImageOverlay {
                x,
                y,
                width,
                height,
                path,
                alpha,
            } => Some(OverlayShape::Image {
                x: *x,
                y: *y,
                width: *width,
                height: *height,
                path: path.clone(),
                alpha: *alpha,
            }),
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
            let mut watched_revision = seen_revision;
            loop {
                executor.timer(Duration::from_millis(16)).await;
                if this.upgrade().is_none() {
                    break;
                }
                if crate::ui_dialog::is_open() {
                    continue;
                }
                let revision = revision_source.revision();
                if revision == watched_revision {
                    continue;
                }
                watched_revision = revision;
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
    fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let enabled = self.shared.enabled();
        if enabled && self.shared.animated() {
            window.request_animation_frame();
        }
        let shapes = if enabled {
            self.shared.shapes()
        } else {
            Vec::new()
        };

        // 普通文字与图片保留布局元素；描边文字和几何图形在同一个 canvas 绘制。
        let mut extras: Vec<AnyElement> = Vec::new();
        for shape in &shapes {
            match shape {
                OverlayShape::Text {
                    x,
                    y,
                    size: font_size,
                    text,
                    color,
                } => {
                    if text.trim().is_empty() {
                        continue;
                    }
                    extras.push(
                        div()
                            .absolute()
                            .left(relative(*x / 100.0))
                            .top(relative(*y / 100.0))
                            .text_size(px(*font_size))
                            .text_color(rgba(color_to_rgba(*color)))
                            .child(text.clone())
                            .into_any_element(),
                    );
                }
                OverlayShape::Image {
                    x,
                    y,
                    width,
                    height,
                    path,
                    alpha,
                } => {
                    if path.trim().is_empty() {
                        continue;
                    }
                    // 图片加载失败由 gpui 的 img 元素自行兜底，不会 panic。
                    extras.push(
                        img(PathBuf::from(path))
                            .absolute()
                            .left(relative(*x / 100.0))
                            .top(relative(*y / 100.0))
                            .w(relative(*width / 100.0))
                            .h(relative(*height / 100.0))
                            .opacity((*alpha / 100.0).clamp(0.0, 1.0))
                            .into_any_element(),
                    );
                }
                _ => {}
            }
        }

        let paint_shapes = shapes;
        div()
            .size_full()
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, cx| {
                        paint_overlay(bounds, &paint_shapes, window, cx);
                    },
                )
                .size_full(),
            )
            .children(extras)
    }
}

fn paint_overlay(
    bounds: Bounds<Pixels>,
    shapes: &[OverlayShape],
    window: &mut Window,
    cx: &mut App,
) {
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
            OverlayShape::FillRect {
                x,
                y,
                width: rect_width,
                height: rect_height,
                color,
            } => {
                let left = origin_x + width * (*x / 100.0).clamp(0.0, 1.0);
                let top = origin_y + height * (*y / 100.0).clamp(0.0, 1.0);
                let right = (left + width * (*rect_width / 100.0)).min(origin_x + width);
                let bottom = (top + height * (*rect_height / 100.0)).min(origin_y + height);
                paint_rect(left, top, right, bottom, *color, window);
            }
            OverlayShape::Line {
                x1,
                y1,
                x2,
                y2,
                thickness,
                color,
            } => {
                let start = overlay_point(*x1, *y1, origin_x, origin_y, width, height);
                let end = overlay_point(*x2, *y2, origin_x, origin_y, width, height);
                paint_polyline(&[start, end], *thickness, *color, window);
            }
            OverlayShape::Curve {
                points,
                thickness,
                color,
            } => {
                let sampled = points
                    .iter()
                    .map(|(x, y)| overlay_point(*x, *y, origin_x, origin_y, width, height))
                    .collect::<Vec<_>>();
                paint_polyline(&sampled, *thickness, *color, window);
            }
            OverlayShape::Circle {
                x,
                y,
                radius,
                filled,
                color,
            } => {
                let center = overlay_point(*x, *y, origin_x, origin_y, width, height);
                let radius_px = height * (*radius / 100.0).clamp(0.0, 1.0);
                paint_circle(center.0, center.1, radius_px, *filled, *color, window);
            }
            // 描边文字在下一轮统一绘制，保证文字始终覆盖几何图形。
            OverlayShape::Text { .. }
            | OverlayShape::OutlinedText { .. }
            | OverlayShape::OutlinedCenteredText { .. }
            | OverlayShape::OutlinedFooterText { .. }
            | OverlayShape::Image { .. } => {}
        }
    }
    for shape in shapes {
        let (x, y, font_size, text, color, centered, bottom) = match shape {
            OverlayShape::OutlinedText {
                x,
                y,
                size,
                text,
                color,
            } => (*x, *y, *size, text, *color, false, false),
            OverlayShape::OutlinedCenteredText {
                y,
                size,
                text,
                color,
            } => (50.0, *y, *size, text, *color, true, false),
            OverlayShape::OutlinedFooterText {
                x,
                bottom,
                size,
                text,
                color,
            } => (*x, 100.0 - *bottom, *size, text, *color, true, true),
            _ => continue,
        };
        if text.trim().is_empty() {
            continue;
        }
        let anchor = overlay_point(x, y, origin_x, origin_y, width, height);
        paint_outlined_text(text, font_size, color, anchor, centered, bottom, window, cx);
    }
}

fn overlay_point(
    x: f32,
    y: f32,
    origin_x: f32,
    origin_y: f32,
    width: f32,
    height: f32,
) -> (f32, f32) {
    (
        origin_x + width * (x / 100.0).clamp(0.0, 1.0),
        origin_y + height * (y / 100.0).clamp(0.0, 1.0),
    )
}

fn overlay_background(color: u32) -> gpui::Rgba {
    rgba(color_to_rgba(color))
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
    if !(right > left && bottom > top) {
        return;
    }
    let rect = gpui::bounds(
        point(px(left), px(top)),
        size(px(right - left), px(bottom - top)),
    );
    window.paint_quad(fill(rect, overlay_background(color)));
}

fn paint_polyline(points: &[(f32, f32)], thickness: f32, color: u32, window: &mut Window) {
    let outline = (color_to_rgba(color) & 0xFF) << 24;
    paint_polyline_stroke(
        points,
        thickness + 2.0 / window.scale_factor().max(1.0),
        outline,
        window,
    );
    paint_polyline_stroke(points, thickness, color, window);
}

fn paint_polyline_stroke(points: &[(f32, f32)], thickness: f32, color: u32, window: &mut Window) {
    let Some(first) = points.first() else {
        return;
    };
    if points.len() < 2 {
        return;
    }
    let mut builder = PathBuilder::stroke(px(thickness.max(0.1)));
    builder.move_to(point(px(first.0), px(first.1)));
    for (x, y) in &points[1..] {
        builder.line_to(point(px(*x), px(*y)));
    }
    if let Ok(path) = builder.build() {
        window.paint_path(path, overlay_background(color));
    }
}

fn paint_circle(
    center_x: f32,
    center_y: f32,
    radius: f32,
    filled: bool,
    color: u32,
    window: &mut Window,
) {
    if !radius.is_finite() || radius <= 0.5 {
        return;
    }
    if filled {
        let mut builder = PathBuilder::fill();
        for index in 0..CIRCLE_SEGMENTS {
            let angle = std::f32::consts::TAU * index as f32 / CIRCLE_SEGMENTS as f32;
            let vertex = point(
                px(center_x + radius * angle.cos()),
                px(center_y + radius * angle.sin()),
            );
            if index == 0 {
                builder.move_to(vertex);
            } else {
                builder.line_to(vertex);
            }
        }
        builder.close();
        if let Ok(path) = builder.build() {
            window.paint_path(path, overlay_background(color));
        }
        return;
    }

    let ring_thickness = (radius * 0.12).clamp(1.5, 8.0).min(radius);
    let line_radius = radius - ring_thickness / 2.0;
    let mut points = (0..=CIRCLE_SEGMENTS)
        .map(|index| {
            let angle = std::f32::consts::TAU * index as f32 / CIRCLE_SEGMENTS as f32;
            (
                center_x + line_radius * angle.cos(),
                center_y + line_radius * angle.sin(),
            )
        })
        .collect::<Vec<_>>();
    points[CIRCLE_SEGMENTS] = points[0];
    paint_polyline(&points, ring_thickness, color, window);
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
    fn live_frames_read_latest_values_and_static_scene_replaces_source() {
        let shared = SharedOverlay::new(&Graph::demo());
        let counter = Arc::new(AtomicU64::new(1));
        let source_counter = Arc::clone(&counter);
        shared.set_frame_source(move || {
            vec![OverlayShape::Text {
                x: 0.0,
                y: 0.0,
                size: 12.0,
                text: source_counter.load(Ordering::Acquire).to_string(),
                color: 0xFFFFFFFF,
            }]
        });
        assert!(shared.animated());
        assert!(matches!(&shared.shapes()[0],OverlayShape::Text { text,.. } if text == "1"));
        counter.store(2, Ordering::Release);
        shared.update_graph(&Graph::demo());
        assert!(matches!(&shared.shapes()[0],OverlayShape::Text { text,.. } if text == "2"));
        shared.set_shapes(Vec::new());
        assert!(!shared.animated());
        assert!(shared.shapes().is_empty());
    }

    #[test]
    fn graph_nodes_are_projected_to_overlay_shapes() {
        let shared = SharedOverlay::new(&Graph::demo());
        assert_eq!(shared.shapes().len(), 2);
        assert!(!shared.enabled());
        shared.set_enabled(true);
        assert!(shared.enabled());
    }

    #[test]
    fn parses_curve_point_strings() {
        assert_eq!(
            parse_curve_points("10,20; 30,40 ;50,60").unwrap(),
            vec![(10.0, 20.0), (30.0, 40.0), (50.0, 60.0)]
        );
        assert_eq!(
            parse_curve_points("120,-5;-10,120").unwrap(),
            vec![(100.0, 0.0), (0.0, 100.0)]
        );
        assert!(parse_curve_points("").is_err());
        assert!(parse_curve_points("10,20").is_err());
        assert!(parse_curve_points("10").is_err());
        assert!(parse_curve_points("10,20;30").is_err());
        assert!(parse_curve_points("10,20,30;40,50").is_err());
        assert!(parse_curve_points("NaN,10;20,30").is_err());
    }

    #[test]
    fn catmull_rom_sampling_is_bounded() {
        let two = sample_catmull_rom(&[(0.0, 0.0), (100.0, 100.0)]);
        assert_eq!(two.len(), 2);

        let control = vec![(10.0, 80.0), (30.0, 20.0), (70.0, 20.0), (90.0, 80.0)];
        let sampled = sample_catmull_rom(&control);
        assert_eq!(
            sampled.len(),
            (control.len() - 1) * CURVE_SAMPLES_PER_SEGMENT + 1
        );
        assert_eq!(sampled.first(), control.first());
        assert_eq!(sampled.last(), control.last());
        assert!(
            sampled
                .iter()
                .all(|(x, y)| (0.0..=100.0).contains(x) && (0.0..=100.0).contains(y))
        );
    }

    #[test]
    fn drawing_nodes_project_to_overlay_shapes() {
        let mut graph = Graph::new();
        graph.add_node(
            NodeKind::FillRect {
                x: 10.0,
                y: 20.0,
                width: 30.0,
                height: 40.0,
                color: 0x80E8C46A,
            },
            0.0,
            0.0,
        );
        graph.add_node(
            NodeKind::LineOverlay {
                x1: 5.0,
                y1: 6.0,
                x2: 7.0,
                y2: 8.0,
                thickness: 3.0,
                color: 0xE8B65A,
            },
            0.0,
            0.0,
        );
        graph.add_node(
            NodeKind::CurveOverlay {
                points: "10,80;30,20;70,20;90,80".to_owned(),
                thickness: 2.0,
                color: 0xE8A85A,
            },
            0.0,
            0.0,
        );
        graph.add_node(
            NodeKind::CircleOverlay {
                x: 50.0,
                y: 50.0,
                radius: 12.0,
                filled: true,
                color: 0xE8D06A,
            },
            0.0,
            0.0,
        );
        graph.add_node(
            NodeKind::TextOverlay {
                x: 30.0,
                y: 40.0,
                size: 22.0,
                text: "目标".to_owned(),
                color: 0xE0A6FF,
            },
            0.0,
            0.0,
        );
        graph.add_node(
            NodeKind::ImageOverlay {
                x: 10.0,
                y: 10.0,
                width: 20.0,
                height: 20.0,
                path: "C:/img.png".to_owned(),
                alpha: 60.0,
            },
            0.0,
            0.0,
        );

        let shared = SharedOverlay::new(&graph);
        let shapes = shared.shapes();
        assert_eq!(shapes.len(), 6);
        match &shapes[0] {
            OverlayShape::FillRect { color, .. } => assert_eq!(*color, 0x80E8C46A),
            other => panic!("第一个形状应为矩形，实际为 {other:?}"),
        }
        match &shapes[2] {
            OverlayShape::Curve {
                points, thickness, ..
            } => {
                assert_eq!(*thickness, 2.0);
                assert_eq!(points.len(), 3 * CURVE_SAMPLES_PER_SEGMENT + 1);
            }
            other => panic!("第三个形状应为曲线，实际为 {other:?}"),
        }
        match &shapes[5] {
            OverlayShape::Image { path, alpha, .. } => {
                assert_eq!(path, "C:/img.png");
                assert_eq!(*alpha, 60.0);
            }
            other => panic!("最后一个形状应为图片，实际为 {other:?}"),
        }
    }

    #[test]
    fn invalid_curve_nodes_are_skipped() {
        let mut graph = Graph::new();
        graph.add_node(
            NodeKind::CurveOverlay {
                points: "10,20".to_owned(),
                thickness: 2.0,
                color: 0xE8A85A,
            },
            0.0,
            0.0,
        );
        let shared = SharedOverlay::new(&graph);
        assert!(shared.shapes().is_empty());
    }
}
