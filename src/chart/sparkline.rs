//! The mini chart of a sidebar card: the last minute as a smooth line with a fill fading downward. No axes, no
//! hover: it is drawn once per snapshot and must stay cheap, because five of them are always on screen.

use gpui_kit::*;

use super::monotone::monotone;

/// Fills its parent. `values` oldest first; `max` is the top of the scale (100 for percent); `span` is how many
/// seconds the chart spans, so the oldest value sits at the left edge however many points were kept: a minute
/// chart's 60 and an opened panel's 3,600 land on the same edges. The newest point sits at the right edge, so
/// a history shorter than the span grows in from the right, the way the line will keep moving. `slide` is the
/// share of one step the line has still to move left after a new point came (1 just after it, 0 once settled),
/// so the chart glides a step instead of jumping, as Task Manager's do; what leaves the chart is clipped. A
/// thinned drawing passes `bucket`, the seconds each drawn point stands for, so its step is that wide instead
/// of one second like the tooltip's points.
pub fn sparkline(values: Vec<f32>, max: f32, span: usize, bucket: usize, color: Hsla, slide: f32) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                paint(&values, max, span, bucket.max(1), color, slide.clamp(0.0, 1.0), bounds, window)
            })
        },
    )
    .size_full()
}

/// Where drawn point `i` of `n` sits on a chart `w` wide spanning `span` seconds, each point standing for
/// `bucket` seconds: the newest point sits a drawn step's `slide` share left of the right edge, so the line
/// glides a step as points arrive. One drawn step is `bucket` seconds wide (`w * bucket / (span - 1)`), so a
/// thinned drawing covers its span instead of only its newest third; the glide is `slide / bucket` of a
/// drawn step, one second of the span. Pure, so the layout can be tested without a window: a full hour
/// thinned must still land its first and last points on the chart's edges (within the sub-bucket rounding
/// the thinning itself rounds the covered span by).
fn point_x(i: usize, n: usize, w: f32, span: usize, bucket: usize, slide: f32) -> f32 {
    let step = w * bucket as f32 / (span.max(2) - 1) as f32;
    w - step * ((n - 1 - i) as f32 - slide / bucket as f32)
}

#[allow(clippy::too_many_arguments)] // a chart's whole state, laid out once per frame
fn paint(values: &[f32], max: f32, span: usize, bucket: usize, color: Hsla, slide: f32, bounds: Bounds<Pixels>, window: &mut Window) {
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
    let bottom = top + h;
    let points: Vec<(f32, f32)> = values
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let x = left + point_x(i, n, w, span, bucket, slide);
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

#[cfg(test)]
mod tests {
    use super::point_x;

    #[test]
    fn a_thinned_hour_lands_on_both_edges() {
        // 3,600 seconds thinned to about 1,200 drawn points: with the old one-second step the line
        // filled only the right third of the chart and stopped lining up under the tooltip. Each
        // drawn point stands for `bucket` seconds now, so the first point is at the left edge and the
        // last at the right one, settled (slide 0) and gliding alike. The count is the one the real
        // thinning makes: 3,600 points at bucket 3 give exactly 1,200, covering 3,597 of the 3,600
        // seconds, so the first point sits within a drawn step of the left edge.
        let (span, bucket) = (3_600usize, 3usize);
        let n = span.div_ceil(bucket);
        let w = 1_200.0f32;
        let step = w * bucket as f32 / (span - 1) as f32;
        assert!(
            point_x(0, n, w, span, bucket, 0.0).abs() <= step,
            "first point at {}, more than a step ({step}) from the left edge",
            point_x(0, n, w, span, bucket, 0.0)
        );
        assert!((point_x(n - 1, n, w, span, bucket, 0.0) - w).abs() < 0.5, "last point off the right edge");
        // one second of glide: slide shares a drawn step as slide / bucket, so just after a new point
        // the newest sits one second (step / bucket) past the right edge, clipped, and settles onto it
        assert!((point_x(n - 1, n, w, span, bucket, 1.0) - (w + step / bucket as f32)).abs() < 0.5);
    }

    #[test]
    fn a_minute_chart_is_unchanged() {
        // The sidebar's minute chart draws one point a second: first and last on the edges, as before.
        let (span, n) = (60usize, 60usize);
        let w = 176.0f32;
        assert!((point_x(0, n, w, span, 1, 0.0) - 0.0).abs() < 0.5);
        assert!((point_x(n - 1, n, w, span, 1, 0.0) - w).abs() < 0.5);
    }
}
