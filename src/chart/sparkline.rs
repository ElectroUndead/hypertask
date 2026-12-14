//! The mini chart of a sidebar card: the last minute as a smooth line with a fill fading downward. No axes, no
//! hover: it is drawn once per snapshot and must stay cheap, because five of them are always on screen.

use gpui_kit::*;

use super::monotone::monotone;

/// Fills its parent. `values` oldest first; `max` is the top of the scale (100 for percent); `span` is how many
/// seconds the chart spans, so the oldest value sits at the left edge however many points were kept: a minute
/// chart's 60 and an opened panel's 3,600 land on the same edges. The newest point sits at the right edge, so
/// a history shorter than the span grows in from the right, the way the line will keep moving. `slide` is the
/// share of one step the line has still to move left after a new point came (1 just after it, 0 once settled),
/// so the chart glides a step instead of jumping, as Task Manager's do; what leaves the chart is clipped.
pub fn sparkline(values: Vec<f32>, max: f32, span: usize, color: Hsla, slide: f32) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                paint(&values, max, span, color, slide.clamp(0.0, 1.0), bounds, window)
            })
        },
    )
    .size_full()
}

fn paint(values: &[f32], max: f32, span: usize, color: Hsla, slide: f32, bounds: Bounds<Pixels>, window: &mut Window) {
    let n = values.len();
    if n < 2 || max <= 0.0 || !max.is_finite() {
        return;
    }
    // half the line width of room at the top and bottom, so a line at 0 or 100 % isn't cut in half
    let inset = 1.0;
    let (left, top) = (
        f32::from(bounds.origin.x),
        f32::from(bounds.origin.y) + inset,
    );
    let (w, h) = (
        f32::from(bounds.size.width),
        f32::from(bounds.size.height) - 2.0 * inset,
    );
    let right = left + w;
    let bottom = top + h;
    // one step per second of the span; the newest point is a step's slide left of the right edge, so the line
    // glides as points arrive. The canvas clips what leaves on the left.
    let step = w / (span.max(2) - 1) as f32;
    let points: Vec<(f32, f32)> = values
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let x = right - step * ((n - 1 - i) as f32 - slide);
            let share = if v.is_finite() {
                (v / max).clamp(0.0, 1.0)
            } else {
                0.0
            };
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

    let fade = linear_gradient(
        180.,
        linear_color_stop(Hsla { a: 0.4, ..color }, 0.),
        linear_color_stop(Hsla { a: 0.0, ..color }, 1.),
    );
    if let Ok(path) = area.build() {
        window.paint_path(path, fade);
    }
    if let Ok(path) = line.build() {
        window.paint_path(path, color);
    }
}
