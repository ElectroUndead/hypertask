//! A chart's line and fill: the last minute as a smooth line with a fill fading downward. No axes. It is the chart of
//! the sidebar cards and of the Performance panels, five or more always on screen, flowing at up to 60 frames a
//! second, so what costs time is done once per sample: the curve is turned into triangles when a sample comes (or
//! the chart is resized) and kept; a frame only moves the kept triangles sideways.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::*;

use super::flow::Drawing;
use super::monotone::monotone;

/// One chart's data: the values, oldest first, and the top of the scale (100 for percent).
#[derive(Debug, PartialEq)]
pub struct Series {
    pub values: Vec<f32>,
    pub max: f32,
    /// How many points the chart's width holds: a full chart has this many, and a shorter history grows in from the
    /// right. A minute for the big charts (`POINTS`), half of it for a table cell's.
    pub span: usize,
}

/// How a chart is drawn, for the places it is used: the panels' plain line and fill, and the strip's tiles whose curve
/// fades in from the left so the text there stays readable.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shape {
    /// The area under the line, as the alpha it starts with at the line (it fades to nothing at the bottom); 0 draws
    /// no area.
    pub fill: f32,
    /// The line is faded in from nothing at the first share of the width to full at the second.
    pub fade_in: Option<(f32, f32)>,
}

impl Shape {
    pub const PANEL: Shape = Shape { fill: 0.4, fade_in: None };
    pub const TILE: Shape = Shape { fill: 0.16, fade_in: Some((0.22, 0.66)) };
}

/// The built paths of one chart, kept between frames. One per chart on screen: the card of a device and its panel
/// are two charts, with sizes of their own.
#[derive(Clone, Default)]
pub struct PathCache(Rc<RefCell<Option<Built>>>);

struct Built {
    /// What the paths were built from: a new sample is a new `Arc`.
    series: Arc<Series>,
    size: (f32, f32),
    /// How far the line moves left in one step, in pixels.
    step: f32,
    /// Both with their origin at the chart's top left corner, in the position where the newest point is at the right
    /// edge. `None` when the tessellator refused the curve: that part is then not drawn.
    line: Option<Path<Pixels>>,
    area: Option<Path<Pixels>>,
}

/// Fills its parent. The newest point sits at the right edge once settled, so a history shorter than a minute grows
/// in from the right. `drawing.slide` is the share of a step the line has still to move left: the line is drawn that
/// far to the right of its settled place, and what leaves the chart is clipped.
pub fn sparkline(series: Arc<Series>, color: Hsla, drawing: Drawing, cache: PathCache, shape: Shape) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                paint(&series, color, &drawing, &cache, shape, bounds, window)
            })
        },
    )
    .size_full()
}

/// A table cell's chart: one thin column per sample, newest at the right, each as tall as its value. Columns are quads,
/// not a path: the renderer rasterises every path again each frame, and a table shows thirty or more of these charts.
pub fn columns(series: Arc<Series>, color: Hsla) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
            if w <= 0.0 || h <= 0.0 || series.max <= 0.0 || !series.max.is_finite() {
                return;
            }
            let step = w / series.span.max(1) as f32;
            for (j, v) in series.values.iter().rev().take(series.span).enumerate() {
                let share = if v.is_finite() { (v / series.max).clamp(0.0, 1.0) } else { 0.0 };
                // a value of nothing still leaves a hair of a column, so the chart reads as a line along the bottom
                let tall = (h * share).clamp(1.0, h);
                let origin = point(bounds.origin.x + px(w - step * (j as f32 + 1.0)), bounds.origin.y + px(h - tall));
                window.paint_quad(fill(Bounds { origin, size: size(px(step), px(tall)) }, color));
            }
        },
    )
    .size_full()
}

fn paint(
    series: &Arc<Series>,
    color: Hsla,
    drawing: &Drawing,
    cache: &PathCache,
    shape: Shape,
    bounds: Bounds<Pixels>,
    window: &mut Window,
) {
    let size = (f32::from(bounds.size.width), f32::from(bounds.size.height));
    let mut slot = cache.0.borrow_mut();
    let stale = !slot
        .as_ref()
        .is_some_and(|b| Arc::ptr_eq(&b.series, series) && b.size == size);
    if stale {
        *slot = build(series, size);
    }
    let Some(built) = slot.as_ref() else { return };
    drawing.widest_step.set(drawing.widest_step.get().max(built.step));

    let mut shift = drawing.slide.clamp(0.0, 1.0) * built.step;
    if drawing.snap {
        shift = shift.round();
    }
    let dx = f32::from(bounds.origin.x) + shift;
    let dy = f32::from(bounds.origin.y);
    if shape.fill > 0.0
        && let Some(area) = &built.area
    {
        let fade = linear_gradient(
            180.,
            linear_color_stop(Hsla { a: shape.fill, ..color }, 0.),
            linear_color_stop(Hsla { a: 0.0, ..color }, 1.),
        );
        window.paint_path(moved(area, dx, dy), fade);
    }
    if let Some(line) = &built.line {
        // a line that fades in from the left is a horizontal gradient over the line's own bounds, which are the
        // chart's width once its history is a full one
        let paint: Background = match shape.fade_in {
            Some((from, to)) => linear_gradient(
                90.,
                linear_color_stop(Hsla { a: 0.0, ..color }, from),
                linear_color_stop(color, to),
            ),
            None => color.into(),
        };
        window.paint_path(moved(line, dx, dy), paint);
    }
}

/// A copy of `path` moved by (`dx`, `dy`): a few thousand vertices to add to, where building it again is a
/// tessellation.
fn moved(path: &Path<Pixels>, dx: f32, dy: f32) -> Path<Pixels> {
    let mut path = path.clone();
    let (dx, dy) = (px(dx), px(dy));
    path.bounds.origin.x += dx;
    path.bounds.origin.y += dy;
    for v in &mut path.vertices {
        v.xy_position.x += dx;
        v.xy_position.y += dy;
    }
    path
}

fn build(series: &Arc<Series>, (w, full_h): (f32, f32)) -> Option<Built> {
    let values = &series.values;
    let n = values.len();
    let max = series.max;
    if n < 2 || max <= 0.0 || !max.is_finite() || w <= 0.0 || full_h <= 2.0 {
        return None;
    }
    // half the line width of room at the top and bottom, so a line at 0 or 100 % isn't cut in half
    let inset = 1.0;
    let h = full_h - 2.0 * inset;
    let bottom = inset + h;
    let step = w / (series.span.max(2) - 1) as f32;
    let points: Vec<(f32, f32)> = values
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let x = w - step * (n - 1 - i) as f32;
            let share = if v.is_finite() { (v / max).clamp(0.0, 1.0) } else { 0.0 };
            (x, bottom - h * share)
        })
        .collect();
    let segments = monotone(&points);
    let pt = |(x, y): (f32, f32)| point(px(x), px(y));

    let mut line = PathBuilder::stroke(px(1.5));
    let mut area = PathBuilder::fill();
    line.move_to(pt(points[0]));
    area.move_to(pt((points[0].0, bottom)));
    area.line_to(pt(points[0]));
    for s in &segments {
        line.cubic_bezier_to(pt(s[3]), pt(s[1]), pt(s[2]));
        area.cubic_bezier_to(pt(s[3]), pt(s[1]), pt(s[2]));
    }
    area.line_to(pt((points[n - 1].0, bottom)));
    area.close();

    Some(Built { series: series.clone(), size: (w, full_h), step, line: line.build().ok(), area: area.build().ok() })
}
