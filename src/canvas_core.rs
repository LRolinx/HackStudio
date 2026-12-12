use gpui::{
    Background, Bounds, Path, PathBuilder, Pixels, Rgba, Window, fill, linear_color_stop,
    linear_gradient, point, px, rgb, size,
};

pub const GRID_STEP: f32 = 28.0;
pub const PORT_INSET: f32 = 12.0;
pub const PORT_OUTPUT_INSET: f32 = 18.0;

#[derive(Clone, Copy, Debug)]
pub struct CanvasViewport {
    pub pan_x: f32,
    pub pan_y: f32,
    pub zoom: f32,
}

impl CanvasViewport {
    pub fn world_to_screen(self, x: f32, y: f32) -> (f32, f32) {
        (self.pan_x + x * self.zoom, self.pan_y + y * self.zoom)
    }

    pub fn screen_to_world(self, x: f32, y: f32) -> (f32, f32) {
        ((x - self.pan_x) / self.zoom, (y - self.pan_y) / self.zoom)
    }

    pub fn zoom_at(self, next_zoom: f32, anchor_x: f32, anchor_y: f32) -> (f32, f32, f32) {
        let (world_x, world_y) = self.screen_to_world(anchor_x, anchor_y);
        let pan_x = anchor_x - world_x * next_zoom;
        let pan_y = anchor_y - world_y * next_zoom;
        (next_zoom, pan_x, pan_y)
    }

    pub fn node_rect(
        self,
        x: f32,
        y: f32,
        node_width: f32,
        node_height: f32,
    ) -> (f32, f32, f32, f32) {
        let (left, top) = self.world_to_screen(x, y);
        (left, top, node_width * self.zoom, node_height * self.zoom)
    }

    pub fn port_position(
        self,
        node_x: f32,
        node_y: f32,
        node_width: f32,
        port_y: f32,
        output: bool,
    ) -> (f32, f32) {
        let local_x = if output {
            node_width - PORT_OUTPUT_INSET
        } else {
            PORT_INSET
        };
        self.world_to_screen(node_x + local_x, node_y + port_y)
    }
}

#[derive(Clone, Copy)]
pub struct PaintEdge {
    pub start: (f32, f32),
    pub control_a: (f32, f32),
    pub control_b: (f32, f32),
    pub end: (f32, f32),
    pub start_color: u32,
    pub end_color: u32,
    pub selected: bool,
    pub hovered: bool,
}

pub fn wire_controls(start: (f32, f32), end: (f32, f32)) -> ((f32, f32), (f32, f32)) {
    let curve = ((end.0 - start.0).abs() * 0.5).max(42.0);
    ((start.0 + curve, start.1), (end.0 - curve, end.1))
}

pub fn paint_grid(bounds: Bounds<Pixels>, pan_x: f32, pan_y: f32, zoom: f32, window: &mut Window) {
    const MAX_GRID_DOTS: f32 = 6000.0;
    let mut step = GRID_STEP * zoom;
    if step < 5.0 {
        return;
    }
    while step < 22.0 {
        step *= 2.0;
    }
    let width = f32::from(bounds.size.width);
    let height = f32::from(bounds.size.height);
    loop {
        let columns = (width / step).ceil() + 1.0;
        let rows = (height / step).ceil() + 1.0;
        if columns * rows <= MAX_GRID_DOTS {
            break;
        }
        step *= 2.0;
    }
    let offset_x = pan_x.rem_euclid(step);
    let offset_y = pan_y.rem_euclid(step);
    let origin_x = f32::from(bounds.origin.x);
    let origin_y = f32::from(bounds.origin.y);
    let columns = ((width - offset_x) / step).ceil().max(0.0) as i32;
    let rows = ((height - offset_y) / step).ceil().max(0.0) as i32;
    for column in 0..=columns {
        let x = offset_x + column as f32 * step;
        if x > width {
            break;
        }
        for row in 0..=rows {
            let y = offset_y + row as f32 * step;
            if y > height {
                break;
            }
            let major = column % 4 == 0 && row % 4 == 0;
            let dot = if major { 2.4 } else { 1.5 };
            let rect = gpui::bounds(
                point(px(origin_x + x), px(origin_y + y)),
                size(px(dot), px(dot)),
            );
            window.paint_quad(fill(rect, rgb(if major { 0x344052 } else { 0x243040 })));
        }
    }
}

pub fn paint_edges(bounds: Bounds<Pixels>, edges: &[PaintEdge], window: &mut Window) {
    for edge in edges {
        paint_cubic_gradient(
            bounds,
            edge.start,
            edge.control_a,
            edge.control_b,
            edge.end,
            rgb(0x05070B).opacity(0.55),
            rgb(0x05070B).opacity(0.55),
            if edge.selected { 7.0 } else { 5.0 },
            window,
        );
        if edge.selected || edge.hovered {
            let glow = if edge.selected { 11.0 } else { 9.0 };
            paint_cubic_gradient(
                bounds,
                edge.start,
                edge.control_a,
                edge.control_b,
                edge.end,
                rgb(if edge.selected {
                    0x79B8FF
                } else {
                    edge.start_color
                })
                .opacity(0.24),
                rgb(if edge.selected {
                    0x79B8FF
                } else {
                    edge.end_color
                })
                .opacity(0.24),
                glow,
                window,
            );
        }
        paint_cubic_gradient(
            bounds,
            edge.start,
            edge.control_a,
            edge.control_b,
            edge.end,
            rgb(if edge.selected {
                0x79B8FF
            } else {
                edge.start_color
            }),
            rgb(if edge.selected {
                0x79B8FF
            } else {
                edge.end_color
            }),
            if edge.selected {
                3.5
            } else if edge.hovered {
                3.0
            } else {
                2.0
            },
            window,
        );
        paint_edge_arrow(bounds, edge, window);
    }
}

pub fn paint_connection_preview(
    bounds: Bounds<Pixels>,
    start: Option<(f32, f32)>,
    end: (f32, f32),
    start_color: Rgba,
    end_color: Rgba,
    window: &mut Window,
) {
    let Some(start) = start else {
        return;
    };
    let (control_a, control_b) = wire_controls(start, end);
    paint_cubic_gradient(
        bounds,
        start,
        control_a,
        control_b,
        end,
        start_color.opacity(0.24),
        end_color.opacity(0.24),
        8.0,
        window,
    );
    paint_cubic_gradient(
        bounds,
        start,
        control_a,
        control_b,
        end,
        start_color,
        end_color,
        2.0,
        window,
    );
}

fn paint_cubic_gradient(
    bounds: Bounds<Pixels>,
    start: (f32, f32),
    control_a: (f32, f32),
    control_b: (f32, f32),
    end: (f32, f32),
    start_color: Rgba,
    end_color: Rgba,
    stroke_width: f32,
    window: &mut Window,
) {
    let origin_x = f32::from(bounds.origin.x);
    let origin_y = f32::from(bounds.origin.y);
    let to_absolute = |p: (f32, f32)| (p.0 + origin_x, p.1 + origin_y);
    let start = to_absolute(start);
    let end = to_absolute(end);
    if let Some(path) = cubic_wire_path(
        start,
        to_absolute(control_a),
        to_absolute(control_b),
        end,
        stroke_width,
    ) {
        let background = wire_background(path.bounds, start, end, start_color, end_color);
        window.paint_path(path, background);
    }
}

fn cubic_wire_path(
    start: (f32, f32),
    control_a: (f32, f32),
    control_b: (f32, f32),
    end: (f32, f32),
    stroke_width: f32,
) -> Option<Path<Pixels>> {
    if !stroke_width.is_finite()
        || stroke_width <= 0.0
        || [start, control_a, control_b, end]
            .iter()
            .any(|p| !p.0.is_finite() || !p.1.is_finite())
        || [control_a, control_b, end].iter().all(|p| *p == start)
    {
        return None;
    }
    let mut path = PathBuilder::stroke(px(stroke_width));
    path.move_to(point(px(start.0), px(start.1)));
    path.cubic_bezier_to(
        point(px(end.0), px(end.1)),
        point(px(control_a.0), px(control_a.1)),
        point(px(control_b.0), px(control_b.1)),
    );
    path.build().ok()
}

// Anchor each color to its port, rather than the outer stroke bounds. Choosing
// the dominant axis also keeps backwards and vertical connections consistent.
fn wire_gradient_stops(
    bounds: Bounds<Pixels>,
    start: (f32, f32),
    end: (f32, f32),
) -> Option<(f32, f32, f32)> {
    let dx = end.0 - start.0;
    let dy = end.1 - start.1;
    let (angle, first, last, low, length) = if dx.abs() >= dy.abs() && dx.abs() > f32::EPSILON {
        (
            if dx > 0.0 { 90.0 } else { 270.0 },
            start.0,
            end.0,
            f32::from(bounds.origin.x),
            f32::from(bounds.size.width),
        )
    } else if dy.abs() > f32::EPSILON {
        (
            if dy > 0.0 { 180.0 } else { 0.0 },
            start.1,
            end.1,
            f32::from(bounds.origin.y),
            f32::from(bounds.size.height),
        )
    } else {
        return None;
    };
    if length <= f32::EPSILON {
        return None;
    }
    let mut from = (first - low) / length;
    let mut to = (last - low) / length;
    if first > last {
        from = 1.0 - from;
        to = 1.0 - to;
    }
    Some((angle, from, to))
}

fn wire_background(
    bounds: Bounds<Pixels>,
    start: (f32, f32),
    end: (f32, f32),
    start_color: Rgba,
    end_color: Rgba,
) -> Background {
    if start_color == end_color {
        return start_color.into();
    }
    let Some((angle, from, to)) = wire_gradient_stops(bounds, start, end) else {
        return interpolate(start_color, end_color, 0.5).into();
    };
    linear_gradient(
        angle,
        linear_color_stop(start_color, from),
        linear_color_stop(end_color, to),
    )
}

fn paint_edge_arrow(bounds: Bounds<Pixels>, edge: &PaintEdge, window: &mut Window) {
    let midpoint = cubic_point(edge.start, edge.control_a, edge.control_b, edge.end, 0.5);
    let tangent = (
        3.0 * 0.25 * (edge.control_a.0 - edge.start.0)
            + 6.0 * 0.25 * (edge.control_b.0 - edge.control_a.0)
            + 3.0 * 0.25 * (edge.end.0 - edge.control_b.0),
        3.0 * 0.25 * (edge.control_a.1 - edge.start.1)
            + 6.0 * 0.25 * (edge.control_b.1 - edge.control_a.1)
            + 3.0 * 0.25 * (edge.end.1 - edge.control_b.1),
    );
    let length = tangent.0.hypot(tangent.1);
    if length <= f32::EPSILON {
        return;
    }
    let unit = (tangent.0 / length, tangent.1 / length);
    let normal = (-unit.1, unit.0);
    let size = if edge.selected { 7.0 } else { 5.5 };
    let origin_x = f32::from(bounds.origin.x);
    let origin_y = f32::from(bounds.origin.y);
    let tip = (midpoint.0 + unit.0 * size, midpoint.1 + unit.1 * size);
    let base = (
        midpoint.0 - unit.0 * size * 0.65,
        midpoint.1 - unit.1 * size * 0.65,
    );
    let polygon = vec![
        point(px(origin_x + tip.0), px(origin_y + tip.1)),
        point(
            px(origin_x + base.0 + normal.0 * size * 0.55),
            px(origin_y + base.1 + normal.1 * size * 0.55),
        ),
        point(
            px(origin_x + base.0 - normal.0 * size * 0.55),
            px(origin_y + base.1 - normal.1 * size * 0.55),
        ),
    ];
    let mut path = PathBuilder::fill();
    path.add_polygon(&polygon, true);
    if let Ok(path) = path.build() {
        window.paint_path(
            path,
            interpolate(rgb(edge.start_color), rgb(edge.end_color), 0.5),
        );
    }
}

fn cubic_point(
    start: (f32, f32),
    control_a: (f32, f32),
    control_b: (f32, f32),
    end: (f32, f32),
    t: f32,
) -> (f32, f32) {
    let inverse = 1.0 - t;
    (
        inverse.powi(3) * start.0
            + 3.0 * inverse.powi(2) * t * control_a.0
            + 3.0 * inverse * t.powi(2) * control_b.0
            + t.powi(3) * end.0,
        inverse.powi(3) * start.1
            + 3.0 * inverse.powi(2) * t * control_a.1
            + 3.0 * inverse * t.powi(2) * control_b.1
            + t.powi(3) * end.1,
    )
}

fn interpolate(from: Rgba, to: Rgba, t: f32) -> Rgba {
    let t = t.clamp(0.0, 1.0);
    Rgba {
        r: from.r + (to.r - from.r) * t,
        g: from.g + (to.g - from.g) * t,
        b: from.b + (to.b - from.b) * t,
        a: from.a + (to.a - from.a) * t,
    }
}

pub fn cubic_wire_distance_squared(
    query: (f32, f32),
    start: (f32, f32),
    control_a: (f32, f32),
    control_b: (f32, f32),
    end: (f32, f32),
) -> f32 {
    const SEGMENTS: u32 = 24;
    let mut nearest = f32::INFINITY;
    let mut previous = start;
    for segment in 1..=SEGMENTS {
        let current = cubic_point(
            start,
            control_a,
            control_b,
            end,
            segment as f32 / SEGMENTS as f32,
        );
        nearest = nearest.min(point_segment_distance_squared(query, previous, current));
        previous = current;
    }
    nearest
}

pub fn point_segment_distance_squared(
    query: (f32, f32),
    start: (f32, f32),
    end: (f32, f32),
) -> f32 {
    let dx = end.0 - start.0;
    let dy = end.1 - start.1;
    let length_squared = dx * dx + dy * dy;
    let t = if length_squared > 0.0 {
        (((query.0 - start.0) * dx + (query.1 - start.1) * dy) / length_squared).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let nearest_x = start.0 + dx * t;
    let nearest_y = start.1 + dy * t;
    (query.0 - nearest_x).powi(2) + (query.1 - nearest_y).powi(2)
}

pub fn intersects(first: (f32, f32, f32, f32), second: (f32, f32, f32, f32)) -> bool {
    first.0 < second.0 + second.2
        && second.0 < first.0 + first.2
        && first.1 < second.1 + second.3
        && second.1 < first.1 + first.3
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoom_keeps_world_point_under_anchor() {
        let viewport = CanvasViewport {
            pan_x: 40.0,
            pan_y: -20.0,
            zoom: 0.8,
        };
        let world = viewport.screen_to_world(310.0, 220.0);
        let (zoom, pan_x, pan_y) = viewport.zoom_at(1.4, 310.0, 220.0);
        let zoomed = CanvasViewport { pan_x, pan_y, zoom };
        let screen = zoomed.world_to_screen(world.0, world.1);
        assert!((screen.0 - 310.0).abs() < 0.001);
        assert!((screen.1 - 220.0).abs() < 0.001);
    }

    #[test]
    fn wire_controls_use_shared_layout() {
        let (a, b) = wire_controls((10.0, 20.0), (210.0, 80.0));
        assert_eq!(a, (110.0, 20.0));
        assert_eq!(b, (110.0, 80.0));
    }

    #[test]
    fn gradient_colors_remain_anchored_to_ports_in_both_directions() {
        for (start, end, expected_angle) in [
            ((10.0, 20.0), (210.0, 80.0), 90.0),
            ((210.0, 80.0), (10.0, 20.0), 270.0),
            ((80.0, 10.0), (80.0, 210.0), 180.0),
            ((80.0, 210.0), (80.0, 10.0), 0.0),
            // A short backwards connection has extrema outside both ports.
            ((30.0, 20.0), (10.0, 20.0), 270.0),
        ] {
            let (a, b) = wire_controls(start, end);
            let path = cubic_wire_path(start, a, b, end, 5.0).unwrap();
            let (angle, from, to) = wire_gradient_stops(path.bounds, start, end).unwrap();
            assert_eq!(angle, expected_angle);
            assert!(from >= 0.0 && to <= 1.0 && from < to);
            let low = if angle == 90.0 || angle == 270.0 {
                f32::from(path.bounds.origin.x)
            } else {
                f32::from(path.bounds.origin.y)
            };
            let length = if angle == 90.0 || angle == 270.0 {
                f32::from(path.bounds.size.width)
            } else {
                f32::from(path.bounds.size.height)
            };
            let coordinate = |p: (f32, f32)| {
                if angle == 90.0 || angle == 270.0 {
                    p.0
                } else {
                    p.1
                }
            };
            let actual_from = if coordinate(start) <= coordinate(end) {
                low + from * length
            } else {
                low + (1.0 - from) * length
            };
            let actual_to = if coordinate(start) <= coordinate(end) {
                low + to * length
            } else {
                low + (1.0 - to) * length
            };
            assert!((actual_from - coordinate(start)).abs() < 0.001);
            assert!((actual_to - coordinate(end)).abs() < 0.001);
        }
    }

    #[test]
    fn native_wires_keep_bezier_geometry_and_reject_empty_paths() {
        for (start, end) in [((10.0, 20.0), (210.0, 80.0)), ((30.0, 20.0), (10.0, 20.0))] {
            let (a, b) = wire_controls(start, end);
            let path = cubic_wire_path(start, a, b, end, 5.0).unwrap();
            for sample in 0..=100 {
                let curve = cubic_point(start, a, b, end, sample as f32 / 100.0);
                assert!(curve.0 >= f32::from(path.bounds.origin.x) - 0.2);
                assert!(curve.0 <= f32::from(path.bounds.right()) + 0.2);
                assert!(curve.1 >= f32::from(path.bounds.origin.y) - 0.2);
                assert!(curve.1 <= f32::from(path.bounds.bottom()) + 0.2);
            }
        }
        assert!(cubic_wire_path((0.0, 0.0), (0.0, 0.0), (0.0, 0.0), (0.0, 0.0), 2.0).is_none());
        assert!(
            cubic_wire_path((0.0, 0.0), (1.0, 0.0), (1.0, 0.0), (1.0, 1.0), f32::NAN).is_none()
        );
    }

    #[test]
    #[ignore = "画布路径CPU基准：cargo test --release perf_canvas_wire -- --ignored --nocapture"]
    fn perf_canvas_wire_tessellation() {
        use std::hint::black_box;
        use std::time::Instant;
        let edges = (0..64)
            .map(|index| {
                let start = (index as f32 * 13.0, index as f32 * 3.0);
                let end = (start.0 + 320.0, start.1 + 180.0);
                let (a, b) = wire_controls(start, end);
                (start, a, b, end)
            })
            .collect::<Vec<_>>();
        let frames = 16;
        let started = Instant::now();
        let mut segmented_paths = 0;
        for _ in 0..frames {
            for &(start, a, b, end) in &edges {
                for width in [5.0, 2.0] {
                    let estimated_length = (a.0 - start.0).hypot(a.1 - start.1)
                        + (b.0 - a.0).hypot(b.1 - a.1)
                        + (end.0 - b.0).hypot(end.1 - b.1);
                    let segments = ((estimated_length / 28.0).ceil() as u32).clamp(12, 36);
                    let mut previous = start;
                    for segment in 1..=segments {
                        let current =
                            cubic_point(start, a, b, end, segment as f32 / segments as f32);
                        let mut path = PathBuilder::stroke(px(width));
                        path.move_to(point(px(previous.0), px(previous.1)));
                        path.line_to(point(px(current.0), px(current.1)));
                        black_box(path.build().unwrap());
                        segmented_paths += 1;
                        previous = current;
                    }
                }
            }
        }
        let before = started.elapsed();
        let started = Instant::now();
        let mut native_paths = 0;
        for _ in 0..frames {
            for &(start, a, b, end) in &edges {
                for width in [5.0, 2.0] {
                    let path = cubic_wire_path(start, a, b, end, width).unwrap();
                    black_box(wire_background(
                        path.bounds,
                        start,
                        end,
                        rgb(0x4C9AFF),
                        rgb(0xFF8A3D),
                    ));
                    black_box(path);
                    native_paths += 1;
                }
            }
        }
        let after = started.elapsed();
        println!(
            "{frames} frames x 64 wires: segmented {segmented_paths} paths/{before:?}, native {native_paths} paths/{after:?}"
        );
    }
}
