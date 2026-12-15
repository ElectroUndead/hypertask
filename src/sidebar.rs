//! The left column, always visible: a load card per device with its last minute, the navigation, and the elevation
//! button.

use gpui_kit::component::scroll::{Scrollbar, ScrollbarMode};
use gpui_kit::component::{Icon, IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::app::{Device, Page, TaskManager};
use crate::chart::sparkline::sparkline;
use crate::look::Look;
use crate::text;

pub const WIDTH: f32 = 176.;

pub struct SidebarState {
    pub page: Page,
    pub elevated: bool,
    pub cards: Vec<Card>,
    /// How far the charts have still to glide after the last point (see `history::slide`).
    pub slide: f32,
    /// The card list's scroll position, kept by `TaskManager` between frames.
    pub scroll: ScrollHandle,
    /// The shortcut key that opens HyperTask, as "Ctrl+Alt+T"; `None` when there is none.
    pub shortcut: Option<String>,
}

/// One device's card. `chart` is `None` while HyperTask doesn't collect that device's load: the card then shows
/// `—` and no line, never an invented number.
pub struct Card {
    pub device: Device,
    pub label: String,
    pub value: String,
    pub color: Hsla,
    pub chart: Option<(Vec<f32>, f32)>,
}

fn card(c: Card, slide: f32, look: &Look, cx: &mut Context<TaskManager>) -> AnyElement {
    let p = &look.palette;
    let device = c.device;
    v_flex()
        .id(("card", device.id()))
        // the card list scrolls when it is too long: a card keeps its height instead of squeezing its chart away
        .flex_none()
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
                        .child(c.value),
                ),
        )
        .child(div().h(px(26.)).when_some(c.chart, |el, (values, max)| {
            el.child(sparkline(values, max, crate::history::POINTS, 1, c.color, slide))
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
        .on_click(cx.listener(move |this, _, _, cx| this.open(page, cx)))
        .into_any_element()
}

pub fn render(state: SidebarState, look: &Look, cx: &mut Context<TaskManager>) -> AnyElement {
    let p = &look.palette;
    let cards = state
        .cards
        .into_iter()
        .map(|c| card(c, state.slide, look, cx))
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
    // the shortcut key (issue 1): what it is, and a click to set or change it
    let shortcut = h_flex()
        .id("shortcut-key")
        .gap_2()
        .px_3()
        .py_2()
        .rounded_md()
        .text_xs()
        .text_color(p.text_secondary)
        .cursor_pointer()
        .hover(|s| s.bg(p.hover))
        .child(Icon::new(IconName::Info).path("icons/keyboard.svg").small())
        .child(div().flex_1().min_w_0().child(match &state.shortcut {
            Some(key) => text::shortcut_key_is(key).into_any_element(),
            None => text::shortcut_key().into_any_element(),
        }))
        .on_click(cx.listener(|this, _, window, cx| this.open_shortcut_dialog(window, cx)))
        .into_any_element();
    v_flex()
        .w(px(WIDTH))
        .flex_none()
        .h_full()
        .p_2()
        .gap_0p5()
        .bg(p.sidebar_bg)
        .border_r_1()
        .border_color(p.divider)
        // with many disks the cards are taller than the window: they scroll on their own, and the navigation and
        // the elevation button below them stay in view instead of being pushed out of the window
        .child(
            v_flex()
                .relative()
                .min_h_0()
                .child(
                    v_flex()
                        .id("cards")
                        .track_scroll(&state.scroll)
                        .min_h_0()
                        .overflow_y_scroll()
                        .gap_1p5()
                        .children(cards),
                )
                // always drawn while the list is longer than its room (and only then), so it is plain that more
                // cards are below; it sits in the sidebar's right padding so it never covers a card's value
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .right(px(-12.))
                        .w(px(16.))
                        .child(
                            Scrollbar::vertical(&state.scroll)
                                .mode(ScrollbarMode::Always)
                                .viewport_from_layout(),
                        ),
                ),
        )
        // a line between the device cards and the pages, so the two read as separate groups
        .child(div().flex_none().h(px(1.)).mx_1().my_2().bg(p.divider))
        .children(nav.into_iter().map(|item| div().flex_none().child(item)))
        .child(div().flex_1())
        .child(div().flex_none().child(shortcut))
        .child(div().flex_none().child(elevation))
        .into_any_element()
}
