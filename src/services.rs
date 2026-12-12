//! The Services tab, as Windows' Task Manager has it: every service with its process, display name, state and group;
//! Start, Stop and Restart, and a way into the Services console. The list is read on a background thread every few
//! seconds, and only while the tab is shown.

use std::cmp::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::PopupMenu;
use gpui_kit::component::notification::Notification;
use gpui_kit::component::table::{Column, ColumnSort, DataTable, TableDelegate, TableEvent, TableState};
use gpui_kit::component::{Disableable as _, Icon, IconName, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::keys::{self, Back, Layers, Step};
use crate::look::Look;
use crate::look::palette::Palette;
use crate::text;
use crate::win::services::{Action, GroupCache, Service, ServiceError, State};

crate::actions!(services, [StartService, StopService, RestartService, OpenServices, SearchService]);

pub const CONTEXT: &str = "Services";

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("escape", Back, Some(CONTEXT))]);
}
const REFRESH: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Key {
    Name,
    Pid,
    Display,
    State,
    Group,
}

/// A column: its key, its title, its width and what it sorts by.
type ColumnDef = (&'static str, fn() -> &'static str, f32, Key);

const COLUMNS: [ColumnDef; 5] = [
    ("name", text::col_name, 200.0, Key::Name),
    ("pid", text::col_pid, 80.0, Key::Pid),
    ("display", text::col_description, 360.0, Key::Display),
    ("state", text::col_status, 110.0, Key::State),
    ("group", text::col_group, 160.0, Key::Group),
];

pub struct ServiceTable {
    all: Vec<Service>,
    rows: Vec<Service>,
    filter: String,
    sort: (Key, bool),
    /// The selected service by name, so it stays selected while the list refreshes.
    selected: Option<String>,
    palette: Palette,
}

fn state_text(s: State) -> &'static str {
    match s {
        State::Running => text::service_running(),
        State::Starting => text::service_starting(),
        State::Stopping => text::service_stopping(),
        State::Paused => text::service_paused(),
        State::Stopped => text::service_stopped(),
    }
}

impl ServiceTable {
    fn rebuild(&mut self) {
        let f = &self.filter;
        let mut rows: Vec<Service> = self
            .all
            .iter()
            .filter(|s| {
                f.is_empty()
                    || s.name.to_lowercase().contains(f)
                    || s.display.to_lowercase().contains(f)
                    || s.pid.is_some_and(|p| p.to_string().starts_with(f))
            })
            .cloned()
            .collect();
        let (key, desc) = self.sort;
        rows.sort_by(|a, b| {
            let by_name = || a.name.to_lowercase().cmp(&b.name.to_lowercase());
            let o = match key {
                Key::Name => by_name(),
                Key::Pid => a.pid.cmp(&b.pid),
                Key::Display => a.display.to_lowercase().cmp(&b.display.to_lowercase()),
                Key::State => a.state.cmp(&b.state),
                Key::Group => a.group.cmp(&b.group),
            };
            let o = if desc { o.reverse() } else { o };
            if o == Ordering::Equal { by_name() } else { o }
        });
        self.rows = rows;
    }

    fn selected_service(&self) -> Option<&Service> {
        let name = self.selected.as_ref()?;
        self.rows.iter().find(|s| &s.name == name)
    }
}

/// The selection follows the selected service to its new row without scrolling, as in the process table.
fn sync_selection(table: &mut TableState<ServiceTable>, cx: &mut Context<TableState<ServiceTable>>) {
    let d = table.delegate();
    let want = d.selected.as_ref().and_then(|n| d.rows.iter().position(|s| &s.name == n));
    match (want, table.selected_row()) {
        (Some(i), Some(j)) if i == j => {}
        (Some(i), _) => {
            table.set_selected_row(i, cx);
            table.vertical_scroll_handle.0.borrow_mut().deferred_scroll_to_item = None;
        }
        (None, Some(_)) => {
            table.delegate_mut().selected = None;
            table.clear_selection(cx);
        }
        (None, None) => {}
    }
}

impl TableDelegate for ServiceTable {
    fn columns_count(&self, _: &App) -> usize {
        COLUMNS.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }

    fn column(&self, col_ix: usize, _: &App) -> Column {
        let (key, title, width, k) = COLUMNS[col_ix];
        let mut col = Column::new(key, title()).width(px(width)).sortable();
        if k == Key::Pid {
            col = col.text_right();
        }
        if k == Key::Name {
            col = col.ascending();
        }
        col
    }

    fn perform_sort(&mut self, col_ix: usize, sort: ColumnSort, _: &mut Window, cx: &mut Context<TableState<Self>>) {
        let key = COLUMNS[col_ix].3;
        self.sort = match sort {
            ColumnSort::Descending => (key, true),
            ColumnSort::Ascending => (key, false),
            ColumnSort::Default => (Key::Name, false),
        };
        self.rebuild();
        let table = cx.entity();
        cx.defer(move |cx| table.update(cx, sync_selection));
    }

    fn render_td(&mut self, row_ix: usize, col_ix: usize, _: &mut Window, _: &mut Context<TableState<Self>>) -> impl IntoElement {
        let Some(s) = self.rows.get(row_ix) else {
            return div();
        };
        let p = &self.palette;
        let (value, color) = match COLUMNS[col_ix].3 {
            Key::Name => (s.name.clone(), p.text),
            Key::Pid => (s.pid.map(|p| p.to_string()).unwrap_or_default(), p.text),
            Key::Display => (s.display.clone(), p.text),
            // a stopped service is the common case: muted, so the running ones stand out
            Key::State => (
                state_text(s.state).to_string(),
                if s.state == State::Stopped { p.text_tertiary } else { p.text },
            ),
            Key::Group => (s.group.clone().unwrap_or_default(), p.text_secondary),
        };
        div().truncate().text_color(color).child(value)
    }

    fn context_menu(&mut self, row_ix: usize, menu: PopupMenu, _: &mut Window, _: &mut Context<TableState<Self>>) -> PopupMenu {
        let Some(s) = self.rows.get(row_ix) else {
            return menu;
        };
        let running = s.state == State::Running;
        menu.menu_with_disabled(text::service_start(), Box::new(StartService), s.state != State::Stopped)
            .menu_with_disabled(text::service_stop(), Box::new(StopService), !running)
            .menu_with_disabled(text::service_restart(), Box::new(RestartService), !running)
            .separator()
            .menu(text::open_services(), Box::new(OpenServices))
            .menu(text::search_online(), Box::new(SearchService))
    }
}

pub struct ServicesView {
    table: Entity<TableState<ServiceTable>>,
    search: Entity<InputState>,
    focus: FocusHandle,
    elevated: bool,
    /// Refreshing only while the tab is shown: a hidden tab costs nothing.
    shown: bool,
    loaded: bool,
    groups: Arc<Mutex<GroupCache>>,
    _subs: Vec<Subscription>,
}

impl ServicesView {
    pub fn new(elevated: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let table = cx.new(|cx| {
            TableState::new(
                ServiceTable {
                    all: Vec::new(),
                    rows: Vec::new(),
                    filter: String::new(),
                    sort: (Key::Name, false),
                    selected: None,
                    palette: Palette::dark(None),
                },
                window,
                cx,
            )
            .sortable(true)
            .col_selectable(false)
        });
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(text::search_services()));
        let subs = vec![
            cx.subscribe_in(&search, window, |this, input, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    let filter = input.read(cx).value().trim().to_lowercase();
                    this.update_table(cx, move |d| d.filter = filter);
                }
            }),
            cx.subscribe(&table, |_, table, ev: &TableEvent, cx| match ev {
                TableEvent::SelectRow(ix) => table.update(cx, |t, _| {
                    let name = t.delegate().rows.get(*ix).map(|s| s.name.clone());
                    t.delegate_mut().selected = name;
                }),
                TableEvent::RightClickedRow(Some(ix)) => table.update(cx, |t, cx| {
                    if t.selected_row() != Some(*ix) {
                        t.set_selected_row(*ix, cx);
                    }
                }),
                TableEvent::ClearSelection => table.update(cx, |t, _| t.delegate_mut().selected = None),
                _ => {}
            }),
        ];

        // the refresh loop: reads the list on a thread of its own every few seconds while the tab is shown
        cx.spawn(async move |this, cx| {
            loop {
                let job = match this.update(cx, |this, _| this.shown.then(|| this.groups.clone())) {
                    Ok(job) => job,
                    Err(_) => break, // the view is gone
                };
                if let Some(groups) = job {
                    let read = crate::blocking::run("hypertask-services", move || {
                        let mut g = groups.lock().unwrap_or_else(|e| e.into_inner());
                        crate::win::services::list(&mut g)
                    });
                    match read.await {
                        Some(Ok(list)) => {
                            let _ = this.update(cx, |this, cx| {
                                this.loaded = true;
                                this.update_table(cx, move |d| d.all = list);
                            });
                        }
                        Some(Err(e)) => log::warn!("reading the services failed: {e}"),
                        None => {}
                    }
                }
                cx.background_executor().timer(REFRESH).await;
            }
        })
        .detach();

        Self {
            table,
            search,
            focus: cx.focus_handle(),
            elevated,
            shown: false,
            loaded: false,
            groups: Arc::new(Mutex::new(GroupCache::default())),
            _subs: subs,
        }
    }

    /// The services read last, for the command palette: none until the tab has been open once, as the list is read
    /// only while it is shown.
    pub fn palette_list(&self, cx: &App) -> Vec<crate::palette::search::ServiceInfo> {
        self.table
            .read(cx)
            .delegate()
            .all
            .iter()
            .map(|s| crate::palette::search::ServiceInfo { name: s.name.clone(), display: s.display.clone(), state: s.state })
            .collect()
    }

    /// The command palette chose a service: it is selected in the list, with the search cleared. False when it is
    /// no longer there.
    pub fn reveal(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.search.update(cx, |s, cx| s.set_value("", window, cx));
        let name = name.to_string();
        self.update_table(cx, |d| {
            d.filter.clear();
            d.selected = Some(name);
        });
        let found = self.table.update(cx, |t, cx| {
            let at = t.delegate().selected.as_ref().and_then(|n| t.delegate().rows.iter().position(|s| &s.name == n));
            if let Some(ix) = at {
                t.scroll_to_row(ix, cx);
            }
            at.is_some()
        });
        self.focus_table(window, cx);
        found
    }

    /// The tab was opened or left.
    pub fn set_shown(&mut self, shown: bool, cx: &mut Context<Self>) {
        self.shown = shown;
        cx.notify();
    }

    pub fn set_look(&mut self, look: &Look, cx: &mut Context<Self>) {
        let palette = look.palette;
        self.table.update(cx, |t, cx| {
            t.delegate_mut().palette = palette;
            cx.notify();
        });
    }

    fn update_table(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut ServiceTable)) {
        self.table.update(cx, |t, cx| {
            change(t.delegate_mut());
            t.delegate_mut().rebuild();
            sync_selection(t, cx);
            cx.notify();
        });
        cx.notify();
    }

    fn selected(&self, cx: &App) -> Option<Service> {
        self.table.read(cx).delegate().selected_service().cloned()
    }

    pub(crate) fn run(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.selected(cx) else { return };
        let (name, display) = (s.name.clone(), s.display.clone());
        let elevated = self.elevated;
        let job = crate::blocking::run("hypertask-service", move || crate::win::services::control(&name, action));
        cx.spawn_in(window, async move |this, cx| {
            let Some(result) = job.await else { return };
            let _ = this.update_in(cx, |this, window, cx| {
                if let Err(e) = result {
                    let mut msg = text::service_failed(&display, &e.to_string());
                    if e == ServiceError::AccessDenied && !elevated {
                        msg += " ";
                        msg += text::restart_as_admin_hint();
                    }
                    window.push_notification(Notification::error(msg), cx);
                }
                // the new state shows at the next refresh, within a few seconds
                cx.notify();
                let _ = this;
            });
        })
        .detach();
    }

    fn start(&mut self, _: &StartService, window: &mut Window, cx: &mut Context<Self>) {
        self.run(Action::Start, window, cx);
    }

    fn stop(&mut self, _: &StopService, window: &mut Window, cx: &mut Context<Self>) {
        self.run(Action::Stop, window, cx);
    }

    fn restart(&mut self, _: &RestartService, window: &mut Window, cx: &mut Context<Self>) {
        self.run(Action::Restart, window, cx);
    }

    /// The keyboard goes to the table, so the arrows and Esc act on it.
    pub fn focus_table(&self, window: &mut Window, cx: &mut Context<Self>) {
        let handle = self.table.focus_handle(cx);
        window.focus(&handle, cx);
    }

    /// Ctrl+F and "/": the search box takes the keyboard.
    pub fn focus_search(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |s, cx| s.focus(window, cx));
    }

    /// Escape: one layer off, the innermost first (the search text, the search box's hold on the keyboard, the
    /// selection).
    fn back(&mut self, _: &Back, window: &mut Window, cx: &mut Context<Self>) {
        let search = self.search.read(cx);
        let layers = Layers {
            search_text: !search.value().is_empty(),
            search_focused: search.focus_handle(cx).is_focused(window),
            selection: self.table.read(cx).delegate().selected.is_some(),
            panel_open: false,
        };
        match keys::escape_step(layers) {
            Step::ClearSearch => {
                self.search.update(cx, |s, cx| s.set_value("", window, cx));
                // setting the text from the code sends no change event, so the table is told here
                self.update_table(cx, |d| d.filter.clear());
            }
            Step::LeaveSearch => self.focus_table(window, cx),
            Step::ClearSelection => self.table.update(cx, |t, cx| {
                t.delegate_mut().selected = None;
                t.clear_selection(cx);
            }),
            Step::ClosePanel | Step::Nothing => {}
        }
    }

    fn open_services(&mut self, _: &OpenServices, _: &mut Window, _: &mut Context<Self>) {
        drop(crate::blocking::run("hypertask-services-msc", crate::win::shell::open_services_console));
    }

    fn search_online(&mut self, _: &SearchService, _: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.selected(cx) else { return };
        let query = format!("{} {}", s.name, s.display);
        drop(crate::blocking::run("hypertask-search", move || crate::win::shell::search_online(&query)));
    }
}

impl Render for ServicesView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let selected = self.selected(cx);
        let state = selected.as_ref().map(|s| s.state);
        v_flex()
            .id("services")
            .key_context(CONTEXT)
            .size_full()
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::start))
            .on_action(cx.listener(Self::stop))
            .on_action(cx.listener(Self::restart))
            .on_action(cx.listener(Self::open_services))
            .on_action(cx.listener(Self::search_online))
            .on_action(cx.listener(Self::back))
            .child(
                h_flex()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .child(
                        Input::new(&self.search)
                            .small()
                            .w(px(280.))
                            .prefix(Icon::new(IconName::Search).small())
                            .cleanable(true),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("services-console")
                            .label(text::open_services())
                            .small()
                            .ghost()
                            .on_click(cx.listener(|this, _, w, cx| this.open_services(&OpenServices, w, cx))),
                    )
                    .child(
                        Button::new("service-restart")
                            .label(text::service_restart())
                            .small()
                            .outline()
                            .disabled(state != Some(State::Running))
                            .on_click(cx.listener(|this, _, w, cx| this.restart(&RestartService, w, cx))),
                    )
                    .child(
                        Button::new("service-stop")
                            .label(text::service_stop())
                            .small()
                            .outline()
                            .disabled(state != Some(State::Running))
                            .on_click(cx.listener(|this, _, w, cx| this.stop(&StopService, w, cx))),
                    )
                    .child(
                        Button::new("service-start")
                            .label(text::service_start())
                            .small()
                            .primary()
                            .disabled(state != Some(State::Stopped))
                            .on_click(cx.listener(|this, _, w, cx| this.start(&StartService, w, cx))),
                    ),
            )
            .child(div().flex_1().min_h_0().map(|el| {
                if self.loaded {
                    el.child(DataTable::new(&self.table).stripe(true))
                } else {
                    el.flex().items_center().justify_center().child(text::collecting())
                }
            }))
    }
}

#[cfg(test)]
mod tests {
    // not `super::*`: gpui's glob brings its own `test` macro, which shadows the built-in one
    use super::{Key, Palette, Service, ServiceTable, State};

    fn svc(name: &str, display: &str, state: State) -> Service {
        Service { name: name.into(), display: display.into(), pid: None, state, group: None }
    }

    fn table() -> ServiceTable {
        ServiceTable {
            all: vec![
                svc("wuauserv", "Windows Update", State::Stopped),
                svc("EventLog", "Windows Event Log", State::Running),
                svc("Spooler", "Print Spooler", State::Running),
            ],
            rows: Vec::new(),
            filter: String::new(),
            sort: (Key::Name, false),
            selected: None,
            palette: Palette::dark(None),
        }
    }

    #[test]
    fn sorted_by_name_and_searched_by_display_name() {
        let mut t = table();
        t.rebuild();
        let names: Vec<&str> = t.rows.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["EventLog", "Spooler", "wuauserv"]);
        t.filter = "print".into();
        t.rebuild();
        assert_eq!(t.rows.len(), 1);
    }

    #[test]
    fn sorted_by_state_running_first() {
        let mut t = table();
        t.sort = (Key::State, false);
        t.rebuild();
        assert_eq!(t.rows.last().map(|s| s.name.as_str()), Some("wuauserv"));
    }
}
