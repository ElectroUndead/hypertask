//! The left column, always visible: a load card per device with its last minute, the navigation, and the elevation
//! button.

use std::sync::Arc;

use gpui_kit::component::{Icon, IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::app::{Device, Page, TaskManager};
use crate::chart::flow::Drawing;
use crate::chart::sparkline::{PathCache, Series, sparkline};
use crate::look::Look;
use crate::text;

pub const WIDTH: f32 = 176.;

pub struct SidebarState<'a> {
    pub page: Page,
    pub elevated: bool,
    /// Built once per sample, not per frame: the charts flow at up to 60 frames a second.
    pub cards: &'a [Card],
    pub drawing: Drawing,
}

/// One device's card. `chart` is `None` while HyperTask doesn't collect that device's load: the card then shows
/// `—` and no line, never an invented number.
#[derive(Clone)]
pub struct Card {
    pub device: Device,
    pub label: SharedString,
    pub value: SharedString,
    pub color: Hsla,
    pub chart: Option<Arc<Series>>,
    /// The chart's built paths, kept between frames.
    pub cache: PathCache,
}

fn card(c: &Card, drawing: &Drawing, look: &Look, cx: &mut Context<TaskManager>) -> AnyElement {
    let p = &look.palette;
    let device = c.device;
    v_flex()
        .id(("card", device.id()))
        .gap_1()
        .px_2()
        .py_1p5()
        .rounded_md()
        .bg(p.card_bg)
        .cursor_pointer()
        .hover(|s| s.bg(p.tile_hover))
        .child(
            h_flex()
                .justify_between()
                .child(
                    div()
                        .text_xs()
                        .text_color(p.text_secondary)
                        .child(c.label.to_uppercase()),
                )
                // a missing value is muted: the metric's colour would make "—" read like a reading
                .child(
                    div()
                        .text_sm()
                        .text_color(if c.chart.is_some() {
                            c.color
                        } else {
                            p.text_tertiary
                        })
                        .child(c.value.clone()),
                ),
        )
        .child(div().h(px(26.)).when_some(c.chart.clone(), |el, series| {
            el.child(sparkline(series, c.color, drawing.clone(), c.cache.clone()))
        }))
        .on_click(cx.listener(move |this, _, window, cx| this.open_device(device, window, cx)))
        .into_any_element()
}

/// rustyfiles' selection pill (`theme::selection_pill_joined` there): a short accent bar at the left edge of the
/// selected row, so the active page reads the same way a selected folder does in rustyfiles.
fn pill(look: &Look) -> Div {
    div()
        .absolute()
        .left(px(0.))
        .top(px(9.))
        .bottom(px(9.))
        .w(px(3.))
        .rounded(px(1.5))
        .bg(look.palette.accent)
}

fn nav_item(page: Page, active: bool, look: &Look, cx: &mut Context<TaskManager>) -> AnyElement {
    let p = &look.palette;
    div()
        .id(page.id())
        .relative()
        .h(px(34.))
        .px_3()
        .flex()
        .items_center()
        .rounded_md()
        .cursor_pointer()
        .when(active, |el| el.bg(p.tab_active).child(pill(look)))
        .when(!active, |el| el.hover(|s| s.bg(p.hover)))
        .child(page.label())
        .on_click(cx.listener(move |this, _, window, cx| this.open(page, window, cx)))
        .into_any_element()
}

pub fn render(state: SidebarState, look: &Look, cx: &mut Context<TaskManager>) -> AnyElement {
    let p = &look.palette;
    let cards = state
        .cards
        .iter()
        .map(|c| card(c, &state.drawing, look, cx))
        .collect::<Vec<_>>();
    let nav = Page::ALL
        .into_iter()
        .map(|page| nav_item(page, page == state.page, look, cx))
        .collect::<Vec<_>>();
    let elevation = if state.elevated {
        div()
            .px_3()
            .py_2()
            .text_xs()
            .text_color(p.text_tertiary)
            .child(text::admin())
            .into_any_element()
    } else {
        h_flex()
            .id("elevate")
            .gap_2()
            .px_3()
            .py_2()
            .rounded_md()
            .text_xs()
            .text_color(p.text_secondary)
            .cursor_pointer()
            .hover(|s| s.bg(p.hover))
            .child(Icon::new(IconName::Info).path("icons/shield.svg").small())
            // the label wraps instead of running past the narrow sidebar
            .child(div().flex_1().min_w_0().child(text::run_as_admin()))
            .on_click(cx.listener(|this, _, window, cx| this.relaunch_elevated(window, cx)))
            .into_any_element()
    };
    v_flex()
        .w(px(WIDTH))
        .flex_none()
        .h_full()
        .p_2()
        .gap_0p5()
        .bg(p.sidebar_bg)
        .border_r_1()
        .border_color(p.divider)
        .child(v_flex().gap_1p5().pb_3().children(cards))
        .children(nav)
        .child(div().flex_1())
        .child(elevation)
        .into_any_element()
}
