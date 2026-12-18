//! The navigation rail: one entry per page, with the elevation button at the bottom. It is 176 px wide with the
//! page names, or 52 px with icons only; a narrow window collapses it on its own and a very narrow one turns it into
//! a bar along the bottom. Every entry is a real focus target (Tab reaches it, Enter or Space opens it).

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{Icon, IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::app::{Page, TaskManager};
use crate::look::Look;
use crate::text;

pub const EXPANDED: f32 = 176.;
pub const COLLAPSED: f32 = 52.;
pub const BOTTOM_HEIGHT: f32 = 44.;
/// Under this window width the rail is icons only whatever the user chose, and under `BOTTOM_BELOW` it lies along
/// the bottom.
pub const COLLAPSE_BELOW: f32 = 900.;
pub const BOTTOM_BELOW: f32 = 720.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Expanded,
    Collapsed,
    Bottom,
}

/// How the rail is drawn in a window of this width. `collapsed` is the user's choice, which only matters while the
/// window is wide enough for either.
pub fn mode(width: f32, collapsed: bool) -> Mode {
    if width < BOTTOM_BELOW {
        Mode::Bottom
    } else if width < COLLAPSE_BELOW || collapsed {
        Mode::Collapsed
    } else {
        Mode::Expanded
    }
}

pub struct RailState<'a> {
    pub page: Page,
    pub mode: Mode,
    pub elevated: bool,
    /// The button that collapses or widens the rail; a narrow window has no choice to make.
    pub toggle: bool,
    /// One per page, in `Page::ALL` order.
    pub focus: &'a [FocusHandle],
    /// The Task Manager replacement's state (see `win::replace`); `None` until the first background read lands, and
    /// the rows are then not drawn rather than guessed.
    pub replacement: Option<&'a crate::win::replace::Replacement>,
    /// The shortcut key that opens HyperTask, as "Ctrl+Alt+T"; `None` when there is none.
    pub shortcut: Option<&'a str>,
}

/// rustyfiles' selection pill (`theme::selection_pill_joined` there): a short accent bar at the left edge of the
/// selected row, so the active page reads the same way a selected folder does in rustyfiles. In the bottom bar it
/// lies under the icon.
fn pill(look: &Look, bottom: bool) -> Div {
    let d = div().absolute().rounded(px(1.5)).bg(look.palette.accent);
    if bottom {
        d.bottom(px(0.)).left(px(10.)).right(px(10.)).h(px(3.))
    } else {
        d.left(px(0.)).top(px(9.)).bottom(px(9.)).w(px(3.))
    }
}

/// The keyboard focus ring, the same on every focusable entry: 2 px of the accent at 55 %.
fn ring(look: &Look) -> Hsla {
    look.palette.accent.opacity(0.55)
}

fn nav_item(page: Page, number: usize, state: &RailState, look: &Look, cx: &mut Context<TaskManager>) -> AnyElement {
    let p = &look.palette;
    let active = page == state.page;
    let bottom = state.mode == Mode::Bottom;
    let icons_only = state.mode != Mode::Expanded;
    let tip = match crate::registry::page_shortcut(page) {
        Some(key) => format!("{} ({key})", page.label()),
        None => page.label().to_string(),
    };
    let ring = ring(look);
    div()
        .id(page.id())
        .relative()
        .h(px(34.))
        .px_3()
        .flex()
        .items_center()
        .gap_3()
        .rounded_md()
        .cursor_pointer()
        .border_2()
        .border_color(transparent_black())
        .when(bottom, |el| el.flex_1())
        .when(icons_only, |el| el.justify_center())
        .when_some(state.focus.get(number - 1), |el, f| el.track_focus(f))
        .focus_visible(move |s| s.border_color(ring))
        .when(active, |el| el.bg(p.tab_active).child(pill(look, bottom)))
        .when(!active, |el| el.hover(|s| s.bg(p.hover)))
        .child(
            Icon::new(IconName::Info)
                .path(page.icon())
                .small()
                .text_color(if active { p.text } else { p.text_secondary }),
        )
        .when(!icons_only, |el| el.child(div().flex_1().min_w_0().child(page.label())))
        // the name and the shortcut, always: an icon alone doesn't say which page it opens
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .on_click(cx.listener(move |this, _, window, cx| this.open(page, window, cx)))
        .into_any_element()
}

/// The button that restarts HyperTask as administrator; nothing when it already is.
fn elevation(state: &RailState, look: &Look, cx: &mut Context<TaskManager>) -> Option<AnyElement> {
    if state.elevated {
        return None;
    }
    let p = &look.palette;
    let icons_only = state.mode != Mode::Expanded;
    let ring = ring(look);
    Some(
        h_flex()
            .id("elevate")
            .gap_2()
            .px_3()
            .py_2()
            .rounded_md()
            .text_xs()
            .text_color(p.text_secondary)
            .cursor_pointer()
            .border_2()
            .border_color(transparent_black())
            .when(icons_only, |el| el.justify_center())
            .focus_visible(move |s| s.border_color(ring))
            .hover(|s| s.bg(p.hover))
            .child(Icon::new(IconName::Info).path("icons/shield.svg").small())
            // the label wraps instead of running past the narrow rail
            .when(!icons_only, |el| el.child(div().flex_1().min_w_0().child(text::run_as_admin())))
            .tooltip(|window, cx| Tooltip::new(text::run_as_admin()).build(window, cx))
            .on_click(cx.listener(|this, _, window, cx| this.relaunch_elevated(window, cx)))
            .into_any_element(),
    )
}

/// One row of the rail's foot: an icon and a label, or the icon alone with the label as its tooltip while the rail
/// is narrow.
fn foot_row(
    id: &'static str,
    icon: &'static str,
    label: SharedString,
    state: &RailState,
    look: &Look,
    on_click: impl Fn(&mut TaskManager, &mut Window, &mut Context<TaskManager>) + 'static,
    cx: &mut Context<TaskManager>,
) -> AnyElement {
    let p = &look.palette;
    let icons_only = state.mode != Mode::Expanded;
    let ring = ring(look);
    let tip = label.clone();
    h_flex()
        .id(id)
        .gap_2()
        .px_3()
        .py_2()
        .rounded_md()
        .text_xs()
        .text_color(p.text_secondary)
        .cursor_pointer()
        .border_2()
        .border_color(transparent_black())
        .when(icons_only, |el| el.justify_center())
        .focus_visible(move |s| s.border_color(ring))
        .hover(|s| s.bg(p.hover))
        .child(Icon::new(IconName::Info).path(icon).small())
        .when(!icons_only, |el| el.child(div().flex_1().min_w_0().child(label)))
        .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        .on_click(cx.listener(move |this, _, window, cx| on_click(this, window, cx)))
        .into_any_element()
}

/// The Task Manager replacement rows (gelenmedya/hypertask#1): while HyperTask replaces Windows' Task Manager the
/// row offers to restore it; while another program owns the replacement a line says so and nothing is changed;
/// otherwise it offers the replacement. The real Task Manager can be opened past the value in every case.
fn replacement_rows(state: &RailState, look: &Look, cx: &mut Context<TaskManager>) -> Vec<AnyElement> {
    use crate::win::replace::Replacement;
    let Some(replacement) = state.replacement else { return Vec::new() };
    let toggle = |this: &mut TaskManager, window: &mut Window, cx: &mut Context<TaskManager>| {
        this.toggle_task_manager_replacement(window, cx)
    };
    let first = match replacement {
        Replacement::Ours { .. } => Some(foot_row(
            "restore-task-manager",
            "icons/check.svg",
            text::restore_task_manager().into(),
            state,
            look,
            toggle,
            cx,
        )),
        Replacement::Windows => Some(foot_row(
            "replace-task-manager",
            "icons/shield.svg",
            text::replace_task_manager().into(),
            state,
            look,
            toggle,
            cx,
        )),
        // only a line, and only where there is room for one
        Replacement::Other { value } => (state.mode == Mode::Expanded).then(|| {
            div()
                .px_3()
                .py_2()
                .text_xs()
                .text_color(look.palette.text_tertiary)
                .child(text::replacement_other(value))
                .into_any_element()
        }),
    };
    let open_real = foot_row(
        "open-windows-task-manager",
        "icons/external-link.svg",
        text::open_windows_task_manager().into(),
        state,
        look,
        |this, window, cx| this.open_windows_task_manager(window, cx),
        cx,
    );
    first.into_iter().chain(Some(open_real)).collect()
}

/// The shortcut key (issue 1): what it is, and a click to set or change it.
fn shortcut_row(state: &RailState, look: &Look, cx: &mut Context<TaskManager>) -> AnyElement {
    let label: SharedString = match state.shortcut {
        Some(key) => text::shortcut_key_is(key).into(),
        None => text::shortcut_key().into(),
    };
    foot_row("shortcut-key", "icons/keyboard.svg", label, state, look, |this, window, cx| this.open_shortcut_dialog(window, cx), cx)
}

/// The button at the rail's top that switches between names and icons only.
fn toggle(state: &RailState, look: &Look, cx: &mut Context<TaskManager>) -> AnyElement {
    let p = &look.palette;
    let collapsed = state.mode == Mode::Collapsed;
    let ring = ring(look);
    let (icon, tip) = if collapsed {
        ("icons/panel-left-open.svg", text::expand_rail())
    } else {
        ("icons/panel-left-close.svg", text::collapse_rail())
    };
    h_flex()
        .id("rail-toggle")
        .h(px(30.))
        .px_3()
        .mb_1()
        .rounded_md()
        .cursor_pointer()
        .border_2()
        .border_color(transparent_black())
        .text_color(p.text_secondary)
        .when(collapsed, |el| el.justify_center())
        .focus_visible(move |s| s.border_color(ring))
        .hover(|s| s.bg(p.hover))
        .child(Icon::new(IconName::Info).path(icon).small())
        .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
        .on_click(cx.listener(|this, _, _, cx| this.toggle_rail(cx)))
        .into_any_element()
}

/// The rail itself: a column at the window's left, or a bar along its bottom.
pub fn render(state: RailState, look: &Look, cx: &mut Context<TaskManager>) -> AnyElement {
    let p = &look.palette;
    let items = Page::ALL
        .into_iter()
        .enumerate()
        .map(|(i, page)| nav_item(page, i + 1, &state, look, cx))
        .collect::<Vec<_>>();
    let elevate = elevation(&state, look, cx);
    let replacement = replacement_rows(&state, look, cx);
    let shortcut = shortcut_row(&state, look, cx);
    match state.mode {
        Mode::Bottom => h_flex()
            .w_full()
            .h(px(BOTTOM_HEIGHT))
            .flex_none()
            .px_2()
            .gap_0p5()
            .items_center()
            .bg(p.sidebar_bg)
            .border_t_1()
            .border_color(p.divider)
            .children(items)
            .children(replacement)
            .child(shortcut)
            .children(elevate)
            .into_any_element(),
        mode => {
            let toggle = state.toggle.then(|| toggle(&state, look, cx));
            v_flex()
                .w(px(if mode == Mode::Expanded { EXPANDED } else { COLLAPSED }))
                .flex_none()
                .h_full()
                .p_2()
                .gap_0p5()
                .bg(p.sidebar_bg)
                .border_r_1()
                .border_color(p.divider)
                .children(toggle)
                .children(items)
                .child(div().flex_1())
                .children(replacement)
                .child(shortcut)
                .children(elevate)
                .into_any_element()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Mode, mode};

    #[test]
    fn a_wide_window_follows_the_users_choice() {
        assert_eq!(mode(1400., false), Mode::Expanded);
        assert_eq!(mode(1400., true), Mode::Collapsed);
        assert_eq!(mode(900., false), Mode::Expanded);
    }

    #[test]
    fn under_900_the_rail_collapses_on_its_own() {
        assert_eq!(mode(899., false), Mode::Collapsed);
        assert_eq!(mode(720., false), Mode::Collapsed);
        assert_eq!(mode(720., true), Mode::Collapsed);
    }

    #[test]
    fn under_720_it_lies_along_the_bottom() {
        assert_eq!(mode(719., false), Mode::Bottom);
        assert_eq!(mode(520., true), Mode::Bottom);
    }
}
