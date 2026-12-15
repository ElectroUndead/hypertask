//! The «Процессы» tab: search, view mode, actions and the table.

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use futures::StreamExt as _;
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::dialog::DialogContent;
use gpui_kit::component::button::{Button, ButtonVariant, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::table::{DataTable, TableEvent, TableState};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, IconName, Selectable as _, Sizable as _,
    WindowExt as _, h_flex, v_flex,
};
use gpui_kit::*;

use super::model::{RowKey, ViewMode, row_targets, tree_targets};
use super::table::{ProcTable, sync_selection};
use crate::icons::IconCache;
use crate::look::Look;
use crate::snapshot::{ProcKey, Snapshot};
use crate::text;
use crate::win::process::{KillReport, set_efficiency_all, terminate_all};

crate::actions!(hypertask, [EndTask, EndTree, OpenLocation, Efficiency, RuleEfficiency, SearchOnline, Properties, FileLockers]);

const CONTEXT: &str = "Processes";

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("delete", EndTask, Some(CONTEXT))]);
}

pub struct ProcessesView {
    table: Entity<TableState<ProcTable>>,
    search: Entity<InputState>,
    focus: FocusHandle,
    elevated: bool,
    look: Option<Look>,
    /// The remembered per-app rules, for the context menu's checkmarks; the collector applies them.
    rules: Vec<crate::rules::Rule>,
    /// Set when the rules file could not be read as rules at start; no rule is then saved over it.
    rules_broken: Option<String>,
    _subs: Vec<Subscription>,
}

impl ProcessesView {
    pub fn new(elevated: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (icons, mut icon_rx) = IconCache::new();
        let table = cx.new(|cx| {
            TableState::new(ProcTable::new(icons), window, cx)
                .sortable(true)
                // a click on a header must not paint its whole column as selected
                .col_selectable(false)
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
                TableEvent::SelectRow(ix) => table.update(cx, |t, _| {
                    let key = t.delegate().rows.get(*ix).map(|r| r.key.clone());
                    t.delegate_mut().selected = key;
                }),
                // A right-clicked row becomes the selection, so the menu acts on what it shows.
                TableEvent::RightClickedRow(Some(ix)) => table.update(cx, |t, cx| {
                    if t.selected_row() != Some(*ix) {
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
                    table.update(cx, |t, _| t.delegate_mut().selected = None)
                }
                _ => {}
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
            rules: crate::rules::loaded(),
            rules_broken: crate::rules::broken().map(str::to_owned),
            _subs: subs,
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

    /// A new snapshot. `hold` is true while Ctrl is held in the active window: the rows then keep their order
    /// (issue 17). Only the snapshot is held to it; a search, a sort or a click still rebuilds the list in full.
    pub fn apply(&mut self, snap: Arc<Snapshot>, hold: bool, cx: &mut Context<Self>) {
        let rules = self.rules.clone();
        self.table.update(cx, |t, cx| {
            let d = t.delegate_mut();
            d.snap = Some(snap);
            d.rules = rules;
            if hold && !d.rows.is_empty() {
                d.rebuild_held();
            } else {
                d.rebuild();
            }
            sync_selection(t, cx);
            cx.notify();
        });
        cx.notify();
    }

    /// The table's copy of the rules (its menu's checkmarks), after the view's own list changed.
    fn sync_rules(&mut self, cx: &mut Context<Self>) {
        let rules = self.rules.clone();
        self.table.update(cx, |t, cx| {
            t.delegate_mut().rules = rules;
            cx.notify();
        });
    }

    fn update_table(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut ProcTable)) {
        self.table.update(cx, |t, cx| {
            change(t.delegate_mut());
            t.delegate_mut().rebuild();
            sync_selection(t, cx);
            cx.notify();
        });
        cx.notify();
    }

    fn set_mode(&mut self, mode: ViewMode, cx: &mut Context<Self>) {
        self.update_table(cx, move |d| {
            if d.view.mode != mode {
                crate::state::save_processes(crate::state::Processes::from_model(mode, d.view.sort));
            }
            d.view.mode = mode;
        });
    }

    /// The processes the selected row stands for and a name to show the user.
    fn selection(&self, cx: &App) -> Option<(Arc<Snapshot>, RowKey, String)> {
        let d = self.table.read(cx).delegate();
        let row = d.selected_row()?;
        Some((d.snap.clone()?, row.key.clone(), row.name.clone()))
    }

    fn end_task(&mut self, _: &EndTask, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_end(false, window, cx);
    }

    fn end_tree(&mut self, _: &EndTree, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_end(true, window, cx);
    }

    fn confirm_end(&mut self, tree: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((snap, key, name)) = self.selection(cx) else {
            return;
        };
        let roots = row_targets(&snap, &key);
        let targets: Vec<ProcKey> = if tree {
            let mut seen = HashSet::new();
            roots
                .iter()
                .flat_map(|r| tree_targets(&snap, *r))
                .filter(|k| seen.insert(*k))
                .collect()
        } else {
            roots
        };
        if targets.is_empty() {
            window.push_notification(Notification::info(text::already_ended(&name)), cx);
            return;
        }

        let title: SharedString = match (&key, tree) {
            (RowKey::Proc(k), false) => text::confirm_end_process(&name, k.pid),
            (_, false) => text::confirm_end_app(&name, targets.len()),
            (_, true) => text::confirm_end_tree(&name, targets.len()),
        }
        .into();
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
                    let _ = this.update(cx, |this, cx| this.end(targets.clone(), window, cx));
                    true
                })
        });
    }

    /// Efficiency mode for the selected process or every process of the selected app: on when it is off, as Task
    /// Manager's button toggles it.
    fn efficiency(&mut self, _: &Efficiency, window: &mut Window, cx: &mut Context<Self>) {
        let Some((snap, key, name)) = self.selection(cx) else {
            return;
        };
        let on = !self.table.read(cx).delegate().selected_row().is_some_and(|r| r.efficiency);
        let targets = row_targets(&snap, &key);
        if targets.is_empty() {
            return;
        }
        let elevated = self.elevated;
        let job = crate::blocking::run("hypertask-efficiency", move || set_efficiency_all(&targets, on));
        cx.spawn_in(window, async move |_, cx| {
            let Some(report) = job.await else { return };
            let Some((_, why)) = report.failed.first() else { return };
            let mut msg = text::efficiency_failed(&name, &why.to_string());
            if report.needs_admin() && !elevated {
                msg += " ";
                msg += text::restart_as_admin_hint();
            }
            let _ = cx.update(|window, cx| window.push_notification(Notification::error(msg), cx));
        })
        .detach();
    }

    /// The selected row's program file name, which is what a rule is keyed by; `None` where the file is hidden.
    fn selected_exe_name(&self, cx: &mut Context<Self>) -> Option<String> {
        let row = self.table.read(cx).delegate().selected_row()?;
        row.exe.as_ref()?.file_name().map(|f| f.to_string_lossy().into_owned())
    }

    /// Remember (or forget) efficiency mode for the selected app: every future process of it starts efficient.
    fn rule_efficiency(&mut self, _: &RuleEfficiency, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.selected_exe_name(cx) else { return };
        let on = !crate::rules::rule_for(&self.rules, &name).is_some_and(|r| r.efficiency);
        crate::rules::set_efficiency(&mut self.rules, &name, on);
        self.store_rules(window, cx);
    }

    /// Remember a priority for the selected app (clicking the set one again clears it).
    fn set_rule_priority(&mut self, action: &crate::rules::SetRulePriority, window: &mut Window, cx: &mut Context<Self>) {
        let Some(name) = self.selected_exe_name(cx) else { return };
        let current = crate::rules::rule_for(&self.rules, &name).and_then(|r| r.priority);
        let next = if current == Some(action.0) { None } else { Some(action.0) };
        crate::rules::set_priority(&mut self.rules, &name, next);
        self.store_rules(window, cx);
    }

    /// Persist the view's rules: one write at a time, in click order, to a temporary file renamed over
    /// the old one, and told to the collector once it lands. A file that did not parse at start is never
    /// overwritten; the user is told why instead.
    fn store_rules(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(why) = &self.rules_broken {
            window.push_notification(Notification::error(text::rules_failed(why)), cx);
            return;
        }
        self.sync_rules(cx);
        match crate::rules::save(self.rules.clone()) {
            Ok(saved) => {
                cx.spawn_in(window, async move |_, cx| {
                    match saved.await {
                        Ok(Ok(())) => {}
                        Ok(Err(why)) => {
                            let _ = cx.update(|window, cx| {
                                window.push_notification(Notification::error(text::rules_failed(&why)), cx)
                            });
                        }
                        Err(_) => {
                            let _ = cx.update(|window, cx| {
                                window.push_notification(Notification::error(text::rules_failed("the save was interrupted")), cx)
                            });
                        }
                    }
                })
                .detach();
            }
            Err(why) => window.push_notification(Notification::error(text::rules_failed(&why)), cx),
        }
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

    /// Who is using the selected row's program file, as the context menu asks.
    fn who_uses_file(&mut self, _: &FileLockers, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.table.read(cx).delegate().selected_row().cloned() else {
            return;
        };
        let Some(exe) = row.exe else {
            window.push_notification(Notification::warning(text::path_hidden(&row.name)), cx);
            return;
        };
        self.file_lockers(vec![(*exe).clone()], window, cx);
    }

    /// Looks up who uses `paths` on a blocking thread (a folder walk can take as long as the disk wants),
    /// then shows the answer.
    fn file_lockers(&mut self, paths: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let job = crate::blocking::run("hypertask-filelock", move || {
            crate::win::filelock::holders_of(&paths)
        });
        cx.spawn_in(window, async move |this, cx| {
            let Some(report) = job.await else { return };
            let _ = this.update_in(cx, |this, window, cx| this.show_lockers(report, window, cx));
        })
        .detach();
    }

    fn show_lockers(
        &mut self,
        report: Result<crate::win::filelock::Answer, String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let answer = match report {
            Ok(answer) => answer,
            Err(e) => {
                window.push_notification(Notification::error(text::file_check_failed(&e)), cx);
                return;
            }
        };
        let incomplete = answer.cut_short || answer.skipped > 0;
        if answer.holders.is_empty() {
            let mut msg = text::no_process_using().to_string();
            if incomplete {
                msg += " ";
                msg += &text::file_check_truncated(answer.asked, answer.skipped);
            }
            if !self.elevated {
                msg += " ";
                msg += text::not_seen_hint();
            }
            window.push_notification(Notification::info(msg), cx);
            return;
        }
        // End only what the user picked. HyperTask itself never appears (its
        // own files are not registered by anyone), and critical processes are
        // shown unselected: terminate() refuses them outright, and leaving
        // them ticked would invite ending what Windows must keep.
        let own_pid = std::process::id();
        let endable: Vec<usize> = answer
            .holders
            .iter()
            .enumerate()
            .filter(|(_, h)| !h.critical && h.pid != 0 && h.pid != 4 && h.pid != own_pid)
            .map(|(ix, _)| ix)
            .collect();
        let picked = Rc::new(RefCell::new(endable.iter().cloned().collect::<HashSet<usize>>()));
        let label_of = |h: &crate::win::filelock::Holder| {
            let name = if h.display.is_empty() {
                text::pid_label(h.pid)
            } else {
                h.display.clone()
            };
            match &h.service_short {
                Some(service) => format!("{name} (PID {}) — {service}", h.pid),
                None => format!("{name} (PID {})", h.pid),
            }
        };
        let mut lines = String::new();
        for (ix, holder) in answer.holders.iter().enumerate() {
            if !lines.is_empty() {
                lines.push('\n');
            }
            lines += &label_of(holder);
            if !endable.contains(&ix) {
                lines += " ";
                lines += text::not_endable_note();
            }
        }
        if incomplete {
            lines.push('\n');
            lines += &text::file_check_truncated(answer.asked, answer.skipped);
        }
        if !self.elevated {
            lines.push('\n');
            lines += text::not_seen_hint();
        }
        let holders = answer.holders.clone();
        let labels: Vec<String> = holders.iter().map(&label_of).collect();
        let tickable = endable.clone();
        let title: SharedString = text::who_is_using().into();
        let this = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let this = this.clone();
            let picked = picked.clone();
            let holders = holders.clone();
            alert
                .title(title.clone())
                .description(lines.clone())
                .content({
                    let picked = picked.clone();
                    let labels = labels.clone();
                    let tickable = tickable.clone();
                    move |_, _, _| {
                        DialogContent::new()
                            .gap_1()
                            .children(
                                tickable
                                    .iter()
                                    .map(|&ix| {
                                        let toggle = picked.clone();
                                        let was = toggle.borrow().contains(&ix);
                                        Checkbox::new(SharedString::from(format!("holder-{ix}")))
                                            .label(labels[ix].clone())
                                            .checked(was)
                                            .on_click(move |checked, _, _cx| {
                                                if *checked {
                                                    toggle.borrow_mut().insert(ix);
                                                } else {
                                                    toggle.borrow_mut().remove(&ix);
                                                }
                                            })
                                    })
                                    .collect::<Vec<_>>(),
                            )
                    }
                })
                .show_cancel(true)
                .ok_text(text::end())
                .ok_variant(ButtonVariant::Danger)
                .cancel_text(text::cancel())
                .on_ok(move |_, window, cx| {
                    let chosen: Vec<ProcKey> = holders
                        .iter()
                        .enumerate()
                        .filter(|(ix, _)| picked.borrow().contains(ix))
                        .map(|(_, h)| ProcKey {
                            pid: h.pid,
                            start_time: h.started,
                        })
                        .collect();
                    if !chosen.is_empty() {
                        let _ = this.update(cx, |this, cx| this.end(chosen, window, cx));
                    }
                    true
                })
        });
    }

    fn end(&mut self, targets: Vec<ProcKey>, window: &mut Window, cx: &mut Context<Self>) {
        let job = crate::blocking::run("hypertask-end", move || terminate_all(&targets));
        cx.spawn_in(window, async move |this, cx| {
            let Some(report) = job.await else { return };
            let _ = this.update_in(cx, |this, window, cx| this.report(report, window, cx));
        })
        .detach();
    }

    fn report(&mut self, report: KillReport, window: &mut Window, cx: &mut Context<Self>) {
        let note = if report.failed.is_empty() {
            if report.ended > 0 {
                Notification::success(text::ended_count(report.ended))
            } else {
                Notification::info(text::already_ended_all())
            }
        } else {
            let snap = self.table.read(cx).delegate().snap.clone();
            let name_of = |k: &ProcKey| {
                snap.as_ref()
                    .and_then(|s| s.procs.iter().find(|p| p.key() == *k))
                    .map(|p| p.name.clone())
                    .unwrap_or_else(|| text::pid_label(k.pid))
            };
            let (first, why) = &report.failed[0];
            let mut msg = text::could_not_end(&name_of(first), &why.to_string());
            if report.failed.len() > 1 {
                msg += " ";
                msg += &text::still_running(report.failed.len() - 1);
            }
            if report.ended > 0 {
                msg += " ";
                msg += &text::ended_too(report.ended);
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
        let d = self.table.read(cx).delegate();
        let mode = d.view.mode;
        // a section's heading is not a process: nothing to end or change
        let has_selection = d.selected_row().is_some_and(|r| !matches!(r.key, RowKey::Section(_)));
        let efficient = d.selected_row().is_some_and(|r| r.efficiency);
        let has_exe = d.selected_row().is_some_and(|r| r.exe.is_some());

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
            .on_action(cx.listener(Self::rule_efficiency))
            .on_action(cx.listener(Self::set_rule_priority))
            .on_action(cx.listener(Self::search_online))
            .on_action(cx.listener(Self::properties))
            .on_action(cx.listener(Self::who_uses_file))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| {
                let paths: Vec<PathBuf> = paths.paths().to_vec();
                if !paths.is_empty() {
                    this.file_lockers(paths, window, cx);
                }
            }))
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
                    .child(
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
                    .child(div().flex_1())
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
                    .flex_1()
                    .min_h_0()
                    // tall enough for a load column's total above its name
                    .child(DataTable::new(&self.table).stripe(true).header_row_height(px(44.))),
            )
    }
}
