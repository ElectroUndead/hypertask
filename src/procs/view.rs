//! The «Процессы» tab: search, view mode, actions and the table.

use std::sync::Arc;
use std::time::Instant;

use futures::StreamExt as _;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::table::{DataTable, TableEvent, TableState};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Selectable as _, Sizable as _,
    WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::anim::Busy;
use super::model::{RowKey, Sort, ViewMode, batch_targets};
use super::table::{Cause, ProcTable, follow_cursor, sync_selection};
use crate::icons::IconCache;
use crate::keys::{self, Back, Layers, Step};
use crate::look::Look;
use crate::snapshot::{ProcKey, Snapshot};
use crate::text;
use crate::win::process::{
    KillError, KillReport, Priority, set_efficiency_all, set_priority_all, terminate_all,
};

crate::actions!(
    hypertask,
    [
        EndTask, EndTree, OpenLocation, Efficiency, SearchOnline, Properties, SelectAll, ExtendUp, ExtendDown,
        PriorityIdle, PriorityBelowNormal, PriorityNormal, PriorityAboveNormal, PriorityHigh,
    ]
);

const CONTEXT: &str = "Processes";
/// The longest wait between two frames of the rows' movement.
const FRAME: std::time::Duration = std::time::Duration::from_micros(16_667);
/// Delete ends the selected process, but never while a text field has the keyboard: there it deletes a letter. (A
/// field's own Delete binding is deeper and would take the key first; this makes sure of it.)
pub const DELETE_CONTEXT: &str = "Processes && !Input";

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("delete", EndTask, Some(DELETE_CONTEXT)),
        // the same rule as Delete: in the search box these keys belong to the text
        KeyBinding::new("ctrl-a", SelectAll, Some(DELETE_CONTEXT)),
        KeyBinding::new("shift-up", ExtendUp, Some(DELETE_CONTEXT)),
        KeyBinding::new("shift-down", ExtendDown, Some(DELETE_CONTEXT)),
        KeyBinding::new("escape", Back, Some(CONTEXT)),
    ]);
}

/// The view mode or the sort changed: the window keeps them for the next start.
pub struct ViewChanged {
    pub mode: ViewMode,
    pub sort: Sort,
}

impl EventEmitter<ViewChanged> for ProcessesView {}

fn priority_action(p: Priority) -> Box<dyn Action> {
    match p {
        Priority::Idle => Box::new(PriorityIdle),
        Priority::BelowNormal => Box::new(PriorityBelowNormal),
        Priority::Normal => Box::new(PriorityNormal),
        Priority::AboveNormal => Box::new(PriorityAboveNormal),
        Priority::High => Box::new(PriorityHigh),
    }
}

/// A process's name for a message, or its PID when the snapshot no longer lists it.
fn name_of(snap: Option<&Snapshot>, k: &ProcKey) -> String {
    snap.and_then(|s| s.procs.iter().find(|p| p.key() == *k))
        .map(|p| p.name.clone())
        .unwrap_or_else(|| text::pid_label(k.pid))
}

pub struct ProcessesView {
    table: Entity<TableState<ProcTable>>,
    search: Entity<InputState>,
    focus: FocusHandle,
    elevated: bool,
    look: Option<Look>,
    /// The mode and sort last announced with `ViewChanged`.
    announced: (ViewMode, Sort),
    /// A frame for the movement of the rows is waiting on a timer; one is enough.
    frame_armed: bool,
    _subs: Vec<Subscription>,
}

impl ProcessesView {
    pub fn new(elevated: bool, view: (ViewMode, Sort), window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (icons, mut icon_rx) = IconCache::new();
        let table = cx.new(|cx| {
            let mut delegate = ProcTable::new(icons);
            // the view of the last run
            (delegate.view.mode, delegate.view.sort) = view;
            TableState::new(delegate, window, cx)
                .sortable(true)
                // a click on a header must not paint its whole column as selected
                .col_selectable(false)
                // Ctrl and Shift clicks build a set of rows, which the delegate keeps (`ProcTable::selection`)
                .select_on_modifier_click(false)
        });
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(text::search_placeholder()));

        let subs = vec![
            cx.subscribe_in(&search, window, |this, input, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    let filter = input.read(cx).value().trim().to_lowercase();
                    this.update_table(cx, move |d| d.view.filter = filter);
                }
            }),
            cx.subscribe(&table, |_, table, ev: &TableEvent, cx| match ev {
                // The table moved its own selected row: a click, or an arrow key. Following the selection's cursor
                // (`sync_selection`, after a refresh) says the same thing and must not collapse a set of rows.
                TableEvent::SelectRow(ix) => table.update(cx, |t, _| {
                    let d = t.delegate_mut();
                    if let Some(key) = d.rows.get(*ix).map(|r| r.key.clone())
                        && d.selection.cursor() != Some(&key)
                    {
                        d.selection.select_only(&key);
                    }
                }),
                // A right-clicked row becomes the selection, so the menu acts on what it shows; one inside a set
                // of rows leaves the set, and the menu acts on all of it.
                TableEvent::RightClickedRow(Some(ix)) => table.update(cx, |t, cx| {
                    let d = t.delegate();
                    let in_set = d.selection.is_multi() && d.rows.get(*ix).is_some_and(|r| d.selection.contains(&r.key));
                    if !in_set && t.selected_row() != Some(*ix) {
                        t.set_selected_row(*ix, cx);
                    }
                }),
                TableEvent::DoubleClickedRow(ix) => table.update(cx, |t, cx| {
                    if let Some(row) = t.delegate().rows.get(*ix).filter(|r| r.expandable) {
                        let key = row.key.clone();
                        t.delegate_mut().toggle(&key);
                        sync_selection(t, cx);
                        cx.notify();
                    }
                }),
                TableEvent::ClearSelection => {
                    table.update(cx, |t, _| t.delegate_mut().selection.clear())
                }
                _ => {}
            }),
            // The table has no event for a click on a header, so the sort is looked at whenever it changes.
            cx.observe(&table, |this, table, cx| {
                let v = &table.read(cx).delegate().view;
                let now = (v.mode, v.sort);
                if now != this.announced {
                    this.announced = now;
                    cx.emit(ViewChanged { mode: now.0, sort: now.1 });
                }
            }),
        ];

        cx.spawn(async move |this, cx| {
            while let Some((path, icon)) = icon_rx.next().await {
                let alive = this.update(cx, |this, cx| {
                    this.table.update(cx, |t, cx| {
                        t.delegate_mut().icons.insert(path, icon);
                        cx.notify();
                    })
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();

        Self {
            table,
            search,
            focus: cx.focus_handle(),
            elevated,
            look: None,
            announced: view,
            frame_armed: false,
            _subs: subs,
        }
    }

    /// The keyboard goes to the table, so the arrows, Delete and Esc act on it.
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
            selection: self.table.read(cx).delegate().selection.cursor().is_some(),
            panel_open: false,
        };
        match keys::escape_step(layers) {
            Step::ClearSearch => {
                self.search.update(cx, |s, cx| s.set_value("", window, cx));
                // setting the text from the code sends no change event, so the table is told here
                self.update_table(cx, |d| d.view.filter.clear());
            }
            Step::LeaveSearch => self.focus_table(window, cx),
            Step::ClearSelection => self.table.update(cx, |t, cx| {
                t.delegate_mut().selection.clear();
                t.clear_selection(cx);
            }),
            Step::ClosePanel | Step::Nothing => {}
        }
    }

    pub fn set_look(&mut self, look: &Look, cx: &mut Context<Self>) {
        self.look = Some(*look);
        let (palette, metrics) = (look.palette, look.metrics);
        self.table.update(cx, |t, cx| {
            t.delegate_mut().palette = palette;
            t.delegate_mut().metrics = metrics;
            cx.notify();
        });
        cx.notify();
    }

    pub fn apply(&mut self, snap: Arc<Snapshot>, cx: &mut Context<Self>) {
        self.update_table_as(Cause::Snapshot, cx, move |d| d.set_snapshot(snap));
    }

    /// Rustyfiles' Animations setting: without it the rows jump to their places.
    pub fn set_motion(&mut self, on: bool, cx: &mut Context<Self>) {
        self.table.update(cx, |t, _| {
            if t.delegate().anim.animate() != on {
                t.delegate_mut().anim.set_animate(on);
            }
        });
    }

    /// The rows keep their ranks while the pointer is busy on them (the status bar says so).
    pub fn sorting_held(&self, cx: &App) -> bool {
        self.table.read(cx).delegate().held
    }

    /// The Now strip's tile asked for this sort. The header's arrow is part of the table's own columns, so they are
    /// read again.
    pub fn set_sort(&mut self, sort: Sort, cx: &mut Context<Self>) {
        self.update_table_as(Cause::Sort, cx, move |d| d.view.sort = sort);
        self.table.update(cx, |t, cx| t.refresh(cx));
    }

    fn update_table(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut ProcTable)) {
        self.update_table_as(Cause::Reset, cx, change);
    }

    fn update_table_as(&mut self, cause: Cause, cx: &mut Context<Self>, change: impl FnOnce(&mut ProcTable)) {
        self.table.update(cx, |t, cx| {
            change(t.delegate_mut());
            t.delegate_mut().refresh(cause);
            sync_selection(t, cx);
            cx.notify();
        });
        cx.notify();
    }

    fn set_mode(&mut self, mode: ViewMode, cx: &mut Context<Self>) {
        self.update_table(cx, move |d| d.view.mode = mode);
    }

    /// Ctrl+A.
    fn select_all(&mut self, _: &SelectAll, _: &mut Window, cx: &mut Context<Self>) {
        self.table.update(cx, |t, cx| {
            t.delegate_mut().select_all();
            follow_cursor(t, cx);
        });
    }

    /// Shift+Up and Shift+Down: the selected range grows or shrinks by a row.
    fn extend(&mut self, delta: isize, cx: &mut Context<Self>) {
        self.table.update(cx, |t, cx| {
            t.delegate_mut().extend(delta);
            follow_cursor(t, cx);
        });
    }

    /// What the batch bar and the buttons act on: the snapshot, the selected rows' keys in the order shown, and the
    /// row's name when there is only one.
    fn picked(&self, cx: &App) -> Option<(Arc<Snapshot>, Vec<RowKey>, String)> {
        let d = self.table.read(cx).delegate();
        let keys: Vec<RowKey> = d.selection.members(d.rows.iter().map(|r| &r.key)).cloned().collect();
        if keys.is_empty() {
            return None;
        }
        let name = d.selected_row().map(|r| r.name.clone()).unwrap_or_default();
        Some((d.snap.clone()?, keys, name))
    }

    fn end_task(&mut self, _: &EndTask, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_end(false, window, cx);
    }

    fn end_tree(&mut self, _: &EndTree, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_end(true, window, cx);
    }

    fn confirm_end(&mut self, tree: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((snap, keys, name)) = self.picked(cx) else {
            return;
        };
        let targets = batch_targets(&snap, &keys, tree);
        if targets.is_empty() {
            let note = if keys.len() == 1 { text::already_ended(&name) } else { text::already_ended_all().into() };
            window.push_notification(Notification::info(note), cx);
            return;
        }

        let title: SharedString = match (keys.as_slice(), tree) {
            ([RowKey::Proc(k)], false) => text::confirm_end_process(&name, k.pid),
            ([_], false) => text::confirm_end_app(&name, targets.len()),
            ([_], true) => text::confirm_end_tree(&name, targets.len()),
            (many, false) => text::confirm_end_selected(many.len(), targets.len()),
            (many, true) => text::confirm_end_selected_trees(many.len(), targets.len()),
        }
        .into();
        let batch = keys.len() > 1;
        let this = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let this = this.clone();
            let targets = targets.clone();
            alert
                .title(title.clone())
                .description(text::unsaved_data_lost())
                .show_cancel(true)
                .ok_text(text::end())
                .ok_variant(ButtonVariant::Danger)
                .cancel_text(text::cancel())
                .on_ok(move |_, window, cx| {
                    let _ = this.update(cx, |this, cx| this.end(targets.clone(), batch, window, cx));
                    true
                })
        });
    }

    /// Efficiency mode for the selected processes and every process of the selected apps: on unless it is on in all of
    /// them already, as Task Manager's button toggles it.
    fn efficiency(&mut self, _: &Efficiency, window: &mut Window, cx: &mut Context<Self>) {
        let Some((snap, keys, name)) = self.picked(cx) else {
            return;
        };
        let on = !self.table.read(cx).delegate().selected_rows().all(|r| r.efficiency);
        let targets = batch_targets(&snap, &keys, false);
        if targets.is_empty() {
            return;
        }
        let elevated = self.elevated;
        let job = crate::blocking::run("hypertask-efficiency", move || set_efficiency_all(&targets, on));
        cx.spawn_in(window, async move |_, cx| {
            let Some(report) = job.await else { return };
            let Some((who, why)) = report.failed.first() else { return };
            let name = if name.is_empty() { name_of(Some(&snap), who) } else { name };
            let mut msg = text::efficiency_failed(&name, &why.to_string());
            if report.needs_admin() && !elevated {
                msg += " ";
                msg += text::restart_as_admin_hint();
            }
            let _ = cx.update(|window, cx| window.push_notification(Notification::error(msg), cx));
        })
        .detach();
    }

    /// Sets the priority class of the selected processes and every process of the selected apps.
    fn set_priority(&mut self, priority: Priority, window: &mut Window, cx: &mut Context<Self>) {
        let Some((snap, keys, name)) = self.picked(cx) else {
            return;
        };
        let targets = batch_targets(&snap, &keys, false);
        if targets.is_empty() {
            return;
        }
        let elevated = self.elevated;
        let job = crate::blocking::run("hypertask-priority", move || set_priority_all(&targets, priority));
        cx.spawn_in(window, async move |_, cx| {
            let Some(report) = job.await else { return };
            let msg = match report.failed.first() {
                None => Notification::success(text::priority_set(report.ended)),
                Some((who, why)) => {
                    let name = if name.is_empty() { name_of(Some(&snap), who) } else { name };
                    let mut msg = text::priority_failed(&name, &why.to_string());
                    if report.needs_admin() && !elevated {
                        msg += " ";
                        msg += text::restart_as_admin_hint();
                    }
                    Notification::error(msg)
                }
            };
            let _ = cx.update(|window, cx| window.push_notification(msg, cx));
        })
        .detach();
    }

    /// The program's name searched for on the web, as Task Manager's "Search online".
    fn search_online(&mut self, _: &SearchOnline, _: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.table.read(cx).delegate().selected_row().cloned() else {
            return;
        };
        let file = row.exe.as_ref().and_then(|e| e.file_name()).map(|f| f.to_string_lossy().into_owned());
        let query = match file {
            Some(f) if f != row.name => format!("{f} {}", row.name),
            Some(f) => f,
            None => row.name.clone(),
        };
        // fire and forget: the thread starts at once, and there is no answer to wait for
        drop(crate::blocking::run("hypertask-search", move || crate::win::shell::search_online(&query)));
    }

    /// The program file's Properties sheet.
    fn properties(&mut self, _: &Properties, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.table.read(cx).delegate().selected_row().cloned() else {
            return;
        };
        let Some(exe) = row.exe else {
            window.push_notification(Notification::warning(text::path_hidden(&row.name)), cx);
            return;
        };
        drop(crate::blocking::run("hypertask-properties", move || crate::win::shell::properties(&exe)));
    }

    fn end(&mut self, targets: Vec<ProcKey>, batch: bool, window: &mut Window, cx: &mut Context<Self>) {
        let job = crate::blocking::run("hypertask-end", move || terminate_all(&targets));
        cx.spawn_in(window, async move |this, cx| {
            let Some(report) = job.await else { return };
            let _ = this.update_in(cx, |this, window, cx| this.report(report, batch, window, cx));
        })
        .detach();
    }

    /// The result of ending processes in one message. In a batch the processes Windows can't do without (and
    /// HyperTask itself) are counted as left alone rather than as failures: the user picked a whole list, not them.
    fn report(&mut self, mut report: KillReport, batch: bool, window: &mut Window, cx: &mut Context<Self>) {
        let protected = if batch {
            let before = report.failed.len();
            report.failed.retain(|(_, e)| *e != KillError::Protected);
            before - report.failed.len()
        } else {
            0
        };
        let note = if report.failed.is_empty() {
            let mut msg = if report.ended > 0 {
                text::ended_count(report.ended)
            } else if protected == 0 {
                text::already_ended_all().into()
            } else {
                String::new()
            };
            if protected > 0 {
                if !msg.is_empty() {
                    msg += " ";
                }
                msg += &text::left_alone(protected);
            }
            if report.ended > 0 {
                Notification::success(msg)
            } else {
                Notification::info(msg)
            }
        } else {
            let snap = self.table.read(cx).delegate().snap.clone();
            let (first, why) = &report.failed[0];
            let mut msg = text::could_not_end(&name_of(snap.as_deref(), first), &why.to_string());
            if report.failed.len() > 1 {
                msg += " ";
                msg += &text::still_running(report.failed.len() - 1);
            }
            if report.ended > 0 {
                msg += " ";
                msg += &text::ended_too(report.ended);
            }
            if protected > 0 {
                msg += " ";
                msg += &text::left_alone(protected);
            }
            if report.needs_admin() && !self.elevated {
                msg += " ";
                msg += text::restart_as_admin_hint();
            }
            Notification::error(msg)
        };
        window.push_notification(note, cx);
    }

    fn open_location(&mut self, _: &OpenLocation, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.table.read(cx).delegate().selected_row().cloned() else {
            return;
        };
        let Some(exe) = row.exe else {
            window.push_notification(Notification::warning(text::path_hidden(&row.name)), cx);
            return;
        };
        let job = crate::blocking::run("hypertask-reveal", move || crate::win::shell::reveal(&exe));
        cx.spawn_in(window, async move |_, cx| {
            if let Some(Err(e)) = job.await {
                let _ = cx.update(|window, cx| {
                    window.push_notification(
                        Notification::error(text::explorer_failed(&e.to_string())),
                        cx,
                    )
                });
            }
        })
        .detach();
    }
}

impl Render for ProcessesView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The rows that are sliding, fading in or out: this frame's places, and the next frame if any are still moving
        // (the view is cached, so it asks for its own redraws).
        let busy = self.table.update(cx, |t, cx| {
            if t.delegate_mut().tick(Instant::now()) {
                sync_selection(t, cx);
            }
            t.delegate().anim.busy()
        });
        // 60 frames a second at most, whatever the display does: a drawn frame of the table costs far more than one
        // of a chart, and the eye does not need more for a row sliding a few rows
        let wait = match busy {
            Busy::Idle => None,
            Busy::Frame => Some(FRAME),
            Busy::After(wait) => Some(wait),
        };
        if let Some(wait) = wait
            && !self.frame_armed
        {
            self.frame_armed = true;
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(wait).await;
                let _ = this.update(cx, |this, cx| {
                    this.frame_armed = false;
                    cx.notify();
                });
            })
            .detach();
        }
        let d = self.table.read(cx).delegate();
        let mode = d.view.mode;
        // a section's heading is not a process: it is never part of the selection
        let has_selection = !d.selection.is_empty();
        let multi = d.selection.is_multi();
        let selected_count = d.selection.len();
        let efficient = has_selection && d.selected_rows().all(|r| r.efficiency);
        let has_exe = d.selected_row().is_some_and(|r| r.exe.is_some());
        // the priority the selected rows share, to mark it in the menu
        let mut priorities = d.selected_rows().map(|r| r.priority);
        let first = priorities.next().flatten();
        let priority = first.filter(|p| priorities.all(|q| q == Some(*p)));
        let text_color = self.look.map_or(cx.theme().foreground, |l| l.palette.text);

        let border = self.look.map_or(cx.theme().border, |l| l.palette.border);
        let mode_button = |id: &'static str, label: &'static str, m: ViewMode| {
            Button::new(id)
                .label(label)
                .small()
                .ghost()
                .selected(mode == m)
                .on_click(cx.listener(move |this, _, _, cx| this.set_mode(m, cx)))
        };

        v_flex()
            .size_full()
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::end_task))
            .on_action(cx.listener(Self::end_tree))
            .on_action(cx.listener(Self::open_location))
            .on_action(cx.listener(Self::efficiency))
            .on_action(cx.listener(Self::search_online))
            .on_action(cx.listener(Self::properties))
            .on_action(cx.listener(Self::back))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(|this, _: &ExtendUp, _, cx| this.extend(-1, cx)))
            .on_action(cx.listener(|this, _: &ExtendDown, _, cx| this.extend(1, cx)))
            .on_action(cx.listener(|this, _: &PriorityIdle, w, cx| this.set_priority(Priority::Idle, w, cx)))
            .on_action(cx.listener(|this, _: &PriorityBelowNormal, w, cx| {
                this.set_priority(Priority::BelowNormal, w, cx)
            }))
            .on_action(cx.listener(|this, _: &PriorityNormal, w, cx| this.set_priority(Priority::Normal, w, cx)))
            .on_action(cx.listener(|this, _: &PriorityAboveNormal, w, cx| {
                this.set_priority(Priority::AboveNormal, w, cx)
            }))
            .on_action(cx.listener(|this, _: &PriorityHigh, w, cx| this.set_priority(Priority::High, w, cx)))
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
                    .when(!multi, |bar| {
                        bar.child(
                            // one segmented control: the three views are one choice, not three actions
                            h_flex()
                                .gap_0p5()
                                .p_0p5()
                                .rounded_md()
                                .border_1()
                                .border_color(border)
                                .child(mode_button("mode-types", text::mode_types(), ViewMode::Types))
                                .child(mode_button("mode-list", text::mode_list(), ViewMode::List))
                                .child(mode_button("mode-tree", text::mode_tree(), ViewMode::Tree)),
                        )
                    })
                    // with several rows selected the bar is theirs: how many, and what to do with all of them
                    .when(multi, |bar| {
                        bar.child(
                            div()
                                .px_2()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(text_color)
                                .child(text::n_selected(selected_count)),
                        )
                    })
                    .child(div().flex_1())
                    .child(
                        Button::new("priority")
                            .label(text::priority())
                            .small()
                            .ghost()
                            .dropdown_caret(true)
                            .disabled(!has_selection)
                            // highest first, as Task Manager lists them
                            .dropdown_menu(move |menu, _, _| {
                                Priority::ALL.iter().rev().fold(menu, |menu: PopupMenu, p| {
                                    menu.menu_with_check(text::priority_name(*p), priority == Some(*p), priority_action(*p))
                                })
                            }),
                    )
                    .child(
                        Button::new("efficiency")
                            .label(text::efficiency_mode())
                            .icon(Icon::new(IconName::Info).path("icons/leaf.svg"))
                            .small()
                            .ghost()
                            .selected(efficient)
                            .disabled(!has_selection)
                            .on_click(cx.listener(|this, _, window, cx| this.efficiency(&Efficiency, window, cx))),
                    )
                    .child(
                        Button::new("reveal")
                            .label(text::open_location())
                            .small()
                            .ghost()
                            .disabled(!has_exe)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_location(&OpenLocation, window, cx)
                            })),
                    )
                    .child(
                        Button::new("end-tree")
                            .label(text::end_tree())
                            .small()
                            .outline()
                            .disabled(!has_selection)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.confirm_end(true, window, cx)
                            })),
                    )
                    .child(
                        Button::new("end-task")
                            .label(text::end())
                            .small()
                            .danger()
                            .disabled(!has_selection)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.confirm_end(false, window, cx)
                            })),
                    ),
            )
            .child(
                div()
                    .id("process-table")
                    .flex_1()
                    .min_h_0()
                    // a refresh does not reorder the rows under a pointer that is busy on them (`anim`)
                    .on_hover(cx.listener(|this, inside: &bool, _, cx| {
                        let inside = *inside;
                        this.table.update(cx, |t, _| t.delegate_mut().pointer_in(inside));
                    }))
                    .on_scroll(cx.listener(|this, _: &ScrollEvent, _, cx| {
                        this.table.update(cx, |t, _| t.delegate_mut().pointer_stirred());
                    }))
                    // tall enough for a load column's total above its name
                    .child(DataTable::new(&self.table).stripe(true).header_row_height(px(44.))),
            )
    }
}
