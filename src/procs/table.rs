//! The process table: a `TableDelegate` over the rows built from the latest snapshot.

use std::collections::HashMap;
use std::sync::Arc;

use gpui_kit::component::menu::PopupMenu;
use gpui_kit::component::table::{Column, ColumnSort, TableDelegate, TableState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, IconName, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::heat;
use super::model::{Row, RowKey, Sort, SortKey, ViewMode, ViewState, build_rows};
use super::select::Selection;
use super::trend::{Metric, Trends};
use super::view::{Efficiency, EndTask, EndTree, OpenLocation, Properties, SearchOnline};
use crate::chart::flow::Drawing;
use crate::chart::sparkline::{PathCache, Series, Shape, sparkline};
use crate::format;
use crate::icons::IconCache;
use crate::look::palette::{MetricColors, Palette, metric_colors};
use crate::snapshot::Snapshot;
use crate::text;

/// The table's own cell padding at its size (gpui-component's `Size::Medium`), kept inside the filled load cells.
const CELL_PAD: Pixels = px(8.);
const HEAT_COLUMNS_START: usize = 2;
/// The width of a cell's little chart.
const SPARK_W: f32 = 34.;

/// CPU, memory, I/O, GPU and network: the columns whose cells are filled by load.
fn is_heat_column(col_ix: usize) -> bool {
    (HEAT_COLUMNS_START..=6).contains(&col_ix)
}

struct ColumnDef {
    key: &'static str,
    title: fn() -> &'static str,
    width: f32,
    sort: Option<SortKey>,
}

const COLUMNS: [ColumnDef; 7] = [
    ColumnDef {
        key: "name",
        title: text::col_name,
        width: 300.0,
        sort: Some(SortKey::Name),
    },
    ColumnDef {
        key: "pid",
        title: text::col_pid,
        width: 80.0,
        sort: Some(SortKey::Pid),
    },
    ColumnDef {
        key: "cpu",
        title: text::col_cpu,
        // room for the chart that sits beside the number
        width: 110.0,
        sort: Some(SortKey::Cpu),
    },
    ColumnDef {
        key: "mem",
        title: text::col_memory,
        width: 130.0,
        sort: Some(SortKey::Memory),
    },
    ColumnDef {
        key: "io",
        title: text::col_io,
        width: 110.0,
        sort: Some(SortKey::Io),
    },
    ColumnDef {
        key: "gpu",
        title: text::col_gpu,
        width: 90.0,
        sort: Some(SortKey::Gpu),
    },
    ColumnDef {
        key: "net",
        title: text::col_network,
        width: 100.0,
        sort: Some(SortKey::Net),
    },
];

/// A cell's chart and the paths built for it.
struct Spark {
    series: Arc<Series>,
    cache: PathCache,
}

/// The charts in the cells are on unless HYPERTASK_SPARKLINES says off, until Settings has the choice.
fn sparklines_wanted() -> bool {
    !std::env::var("HYPERTASK_SPARKLINES").is_ok_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "off" | "0" | "no" | "false"))
}

pub struct ProcTable {
    pub snap: Option<Arc<Snapshot>>,
    pub view: ViewState,
    pub rows: Vec<Row>,
    /// The selected rows by identity, so they stay selected while rows move between refreshes. The table's own single
    /// selected row follows the selection's cursor (`sync_selection`).
    pub selection: Selection,
    pub icons: IconCache,
    /// Half a minute of every process's CPU and memory, for the charts in the cells.
    trends: Trends,
    /// The charts built for the rows drawn since the last snapshot (CPU, memory): a row is drawn many times per
    /// snapshot (scrolling, a moving row), and its chart is built once.
    sparks: [HashMap<RowKey, Spark>; 2],
    /// The little charts in the CPU and memory cells.
    pub sparklines: bool,
    /// Set from the window's look (`ProcessesView::set_look`).
    pub palette: Palette,
    pub metrics: MetricColors,
}

impl ProcTable {
    pub fn new(icons: IconCache) -> Self {
        Self {
            snap: None,
            // Windows 11's default: apps, background processes and Windows' own, each by its program name
            view: ViewState { mode: ViewMode::Types, ..ViewState::default() },
            rows: Vec::new(),
            selection: Selection::default(),
            icons,
            trends: Trends::default(),
            sparks: [HashMap::new(), HashMap::new()],
            sparklines: sparklines_wanted(),
            palette: Palette::dark(None),
            metrics: metric_colors(true),
        }
    }

    /// A new snapshot: the rows are built from it by `rebuild`.
    pub fn set_snapshot(&mut self, snap: Arc<Snapshot>) {
        self.trends.push(&snap);
        self.sparks.iter_mut().for_each(HashMap::clear);
        self.snap = Some(snap);
    }

    pub fn rebuild(&mut self) {
        self.rows = match &self.snap {
            Some(s) => build_rows(s, &self.view),
            None => Vec::new(),
        };
    }

    /// The one selected row, when exactly one is: what Open file location, Search online and Properties act on.
    pub fn selected_row(&self) -> Option<&Row> {
        if self.selection.len() != 1 {
            return None;
        }
        let key = self.selection.cursor()?;
        self.rows.iter().find(|r| &r.key == key)
    }

    /// Every selected row, in the order shown.
    pub fn selected_rows(&self) -> impl Iterator<Item = &Row> {
        self.rows.iter().filter(|r| self.selection.contains(&r.key))
    }

    /// The shown rows' keys, for a Shift range.
    fn order(&self) -> Vec<RowKey> {
        self.rows.iter().map(|r| r.key.clone()).collect()
    }

    /// A click on a row with the keys that were held: Ctrl toggles it, Shift takes the range from the last plain
    /// click (Ctrl+Shift adds it), neither selects it alone.
    fn click(&mut self, row_ix: usize, ctrl: bool, shift: bool) {
        let Some(key) = self.rows.get(row_ix).map(|r| r.key.clone()) else {
            return;
        };
        match (ctrl, shift) {
            (false, false) => self.selection.select_only(&key),
            (true, false) => self.selection.toggle(&key),
            (_, true) => {
                let order = self.order();
                self.selection.range_to(&order, &key, ctrl);
            }
        }
    }

    /// Shift+Up and Shift+Down.
    pub fn extend(&mut self, delta: isize) {
        let order = self.order();
        self.selection.extend_by(&order, delta);
    }

    pub fn select_all(&mut self) {
        let order = self.order();
        self.selection.select_all(&order);
    }

    /// Drops what a refresh, a search or a closed branch took off the list.
    fn prune(&mut self) {
        if self.selection.cursor().is_none() {
            return;
        }
        let present: std::collections::HashSet<&RowKey> = self.rows.iter().map(|r| &r.key).collect();
        self.selection.retain(&present);
    }

    pub fn toggle(&mut self, key: &RowKey) {
        match key {
            RowKey::Proc(k) => {
                if !self.view.collapsed.remove(k) {
                    self.view.collapsed.insert(*k);
                }
            }
            RowKey::App(app) => {
                if !self.view.expanded_apps.remove(app) {
                    self.view.expanded_apps.insert(app.clone());
                }
            }
            RowKey::Section(_) => return,
        }
        self.rebuild();
    }

    /// How much of a load column's fill a row gets, 0..=1 (`heat`); 0 for the other columns.
    fn heat(&self, r: &Row, col_ix: usize) -> f32 {
        let mem_total = self.snap.as_ref().map_or(0, |s| s.mem_total);
        match col_ix {
            2 => heat::cpu(r.cpu),
            3 => heat::memory(r.memory, mem_total),
            4 => heat::io(r.io_bps),
            5 => heat::gpu(r.gpu),
            6 => r.net_bps.map_or(0.0, heat::net),
            _ => 0.0,
        }
    }

    /// The machine's total over a load column, shown above its name as in Windows' Task Manager: "46%" over "CPU".
    fn column_total(&self, col_ix: usize) -> Option<String> {
        let s = self.snap.as_ref()?;
        match col_ix {
            2 => Some(format::percent(s.cpu_total)),
            3 if s.mem_total > 0 => Some(format::percent((s.mem_used as f64 / s.mem_total as f64 * 100.0) as f32)),
            4 => Some(format::rate(s.procs.iter().map(|p| p.io_bps).sum())),
            5 => s.devices.gpu.map(format::percent),
            // the whole machine's traffic, from the adapters' counters: known even unelevated
            6 => s
                .devices
                .net_rx_bps
                .zip(s.devices.net_tx_bps)
                .map(|(rx, tx)| format::bits((rx + tx) * 8)),
            _ => None,
        }
    }

    /// The chart for a row's CPU or memory cell, built once per snapshot.
    fn spark(&mut self, row_ix: usize, col_ix: usize) -> Option<(Arc<Series>, PathCache)> {
        if !self.sparklines {
            return None;
        }
        let (metric, slot) = match col_ix {
            2 => (Metric::Cpu, 0),
            3 => (Metric::Memory, 1),
            _ => return None,
        };
        let key = &self.rows.get(row_ix)?.key;
        if let Some(s) = self.sparks[slot].get(key) {
            return Some((s.series.clone(), s.cache.clone()));
        }
        let series = self.trends.series(key, metric)?;
        let spark = Spark { series: series.clone(), cache: PathCache::default() };
        let cache = spark.cache.clone();
        self.sparks[slot].insert(key.clone(), spark);
        Some((series, cache))
    }

    fn cell_text(&self, row_ix: usize, col_ix: usize) -> String {
        let Some(r) = self.rows.get(row_ix) else {
            return String::new();
        };
        if let RowKey::Section(kind) = r.key {
            return if col_ix == 0 { text::section(kind, r.members as usize) } else { String::new() };
        }
        match col_ix {
            0 if r.members > 1 => format!("{} ({})", r.name, r.members),
            0 => r.name.clone(),
            1 => r.pid.map(|p| p.to_string()).unwrap_or_default(),
            2 => format::percent(r.cpu),
            3 => format::bytes(r.memory),
            4 => format::rate(r.io_bps),
            5 => format::percent(r.gpu),
            // unelevated Windows doesn't let a process's traffic be counted: "—", and the header says why
            6 => r.net_bps.map_or_else(|| text::NO_VALUE.into(), format::bits),
            _ => text::NO_VALUE.into(),
        }
    }
}

/// Points the table's selection at the selected row's new position after the rows changed,
/// without scrolling: a refresh must never move the view under the user's hands.
pub fn sync_selection(table: &mut TableState<ProcTable>, cx: &mut Context<TableState<ProcTable>>) {
    table.delegate_mut().prune();
    let d = table.delegate();
    let want = d
        .selection
        .cursor()
        .and_then(|k| d.rows.iter().position(|r| &r.key == k));
    match (want, table.selected_row()) {
        (Some(i), Some(j)) if i == j => {}
        (Some(i), _) => {
            table.set_selected_row(i, cx);
            table
                .vertical_scroll_handle
                .0
                .borrow_mut()
                .deferred_scroll_to_item = None;
        }
        (None, Some(_)) => {
            table.delegate_mut().selection.clear();
            table.clear_selection(cx);
        }
        (None, None) => {}
    }
}

/// Points the table's own selected row at the selection's cursor and scrolls it into view: after Shift+arrow and
/// Ctrl+A, where the user moved the cursor and is looking at it (`sync_selection` keeps the view still instead).
pub fn follow_cursor(table: &mut TableState<ProcTable>, cx: &mut Context<TableState<ProcTable>>) {
    let d = table.delegate();
    let at = d.selection.cursor().and_then(|k| d.rows.iter().position(|r| &r.key == k));
    if let Some(ix) = at
        && table.selected_row() != Some(ix)
    {
        table.set_selected_row(ix, cx);
    }
    cx.notify();
}

impl TableDelegate for ProcTable {
    fn columns_count(&self, _: &App) -> usize {
        COLUMNS.len()
    }

    fn rows_count(&self, _: &App) -> usize {
        self.rows.len()
    }

    fn column(&self, col_ix: usize, _: &App) -> Column {
        let def = &COLUMNS[col_ix];
        let mut col = Column::new(def.key, (def.title)()).width(px(def.width));
        if col_ix > 0 {
            col = col.text_right();
        }
        // a load cell is filled edge to edge, so it keeps its padding inside (see `render_td`)
        if is_heat_column(col_ix) {
            col = col.p_0();
        }
        if let Some(key) = def.sort {
            col = col.sortable();
            // the header shows the sort of the last run, or the default one
            if key == self.view.sort.key {
                col = if self.view.sort.desc { col.descending() } else { col.ascending() };
            }
        }
        col
    }

    /// As the default header, plus a tooltip on I/O: its counters are not disk-only, and the name alone can't say so.
    fn render_th(
        &mut self,
        col_ix: usize,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        let def = &COLUMNS[col_ix];
        let total = self.column_total(col_ix);
        let net_counted = self.snap.as_ref().is_some_and(|s| s.net_per_process);
        let (text, muted) = (self.palette.text, self.palette.text_secondary);
        div()
            .id(def.key)
            .size_full()
            .when(is_heat_column(col_ix), |el| el.pl(CELL_PAD))
            .map(|el| match total {
                Some(total) => el.child(
                    v_flex()
                        .size_full()
                        .justify_center()
                        .items_end()
                        .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(text).child(total))
                        .child(div().text_xs().text_color(muted).child((def.title)())),
                ),
                None => el.child((def.title)()),
            })
            .when(def.sort == Some(SortKey::Io), |el| {
                el.tooltip(|window, cx| Tooltip::new(text::col_io_tooltip()).build(window, cx))
            })
            .when(def.sort == Some(SortKey::Net) && !net_counted, |el| {
                el.tooltip(|window, cx| Tooltip::new(text::col_network_tooltip()).build(window, cx))
            })
    }

    /// A selected row that is not the table's own current one is washed with the accent, so a set of rows reads as one.
    /// The clicks come here too: the table handles a plain click itself, and a Ctrl or Shift click is left to this.
    fn render_tr(
        &mut self,
        row_ix: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> Stateful<Div> {
        let picked = self
            .rows
            .get(row_ix)
            .is_some_and(|r| self.selection.contains(&r.key) && self.selection.cursor() != Some(&r.key));
        let wash = self.palette.accent.opacity(0.16);
        div()
            .id(("row", row_ix))
            .when(picked, |el| el.bg(wash))
            .on_click(cx.listener(move |table, e: &ClickEvent, _, cx| {
                let m = e.modifiers();
                table.delegate_mut().click(row_ix, m.secondary(cx), m.shift);
                sync_selection(table, cx);
                cx.notify();
            }))
    }

    fn perform_sort(
        &mut self,
        col_ix: usize,
        sort: ColumnSort,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) {
        self.view.sort = match (COLUMNS[col_ix].sort, sort) {
            (Some(key), ColumnSort::Ascending) => Sort { key, desc: false },
            (Some(key), ColumnSort::Descending) => Sort { key, desc: true },
            _ => Sort::default(),
        };
        self.rebuild();
        // The table is mid-update here; fix the selection once it is done.
        let table = cx.entity();
        cx.defer(move |cx| table.update(cx, sync_selection));
    }

    fn render_td(
        &mut self,
        row_ix: usize,
        col_ix: usize,
        _: &mut Window,
        cx: &mut Context<TableState<Self>>,
    ) -> impl IntoElement {
        if col_ix != 0 {
            let t = self.rows.get(row_ix).map_or(0.0, |r| self.heat(r, col_ix));
            let cell = div()
                .text_color(self.palette.text)
                // tabular digits: numbers in a column line up and don't jiggle as they change
                .font_features(FontFeatures(Arc::new(vec![("tnum".into(), 1)])));
            if !is_heat_column(col_ix) {
                return cell.child(self.cell_text(row_ix, col_ix)).into_any_element();
            }
            // the chart at the left of the cell, the number at its right
            let spark = self.spark(row_ix, col_ix);
            let line = self.palette.text.opacity(0.55);
            return cell
                .size_full()
                .flex()
                .items_center()
                .when(spark.is_none(), |el| el.justify_end())
                .when(spark.is_some(), |el| el.justify_between())
                .px(CELL_PAD)
                .when_some(heat::fill(t, self.palette.dark), |el, bg| el.bg(bg))
                .when_some(spark, |el, (series, cache)| {
                    el.child(
                        div()
                            .w(px(SPARK_W))
                            .h(px(18.))
                            .flex_none()
                            .child(sparkline(series, line, Drawing::still(), cache, Shape::CELL)),
                    )
                })
                .child(self.cell_text(row_ix, col_ix))
                .into_any_element();
        }
        let Some(row) = self.rows.get(row_ix).cloned() else {
            return div().into_any_element();
        };
        // a section's heading: its name and how many processes it holds, no icon, nothing to expand
        if matches!(row.key, RowKey::Section(_)) {
            return div()
                .size_full()
                .flex()
                .items_end()
                .pb_1()
                .ml(px(6.))
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(self.palette.text_secondary)
                .child(self.cell_text(row_ix, 0))
                .into_any_element();
        }
        let icon = self
            .icons
            .get(row.exe.as_ref().unwrap_or(&*crate::icons::GENERIC_EXE));
        let muted = cx.theme().muted_foreground;

        let toggle = if row.expandable {
            let key = row.key.clone();
            div()
                .id(("toggle", row_ix))
                .size_4()
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .child(
                    Icon::new(if row.expanded {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    })
                    .xsmall(),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |table, _: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        table.delegate_mut().toggle(&key);
                        sync_selection(table, cx);
                        cx.notify();
                    }),
                )
                .into_any_element()
        } else {
            div().size_4().flex_none().into_any_element()
        };
        let picture = match icon {
            Some(image) => img(image).size_4().flex_none().into_any_element(),
            None => div()
                .size_4()
                .flex_none()
                .rounded_sm()
                .bg(cx.theme().muted)
                .into_any_element(),
        };

        let selected = self.selection.contains(&row.key);
        let accent = self.palette.accent;
        let content = h_flex()
            .size_full()
            .ml(px(6.))
            .gap_1p5()
            .pl(px(row.depth as f32 * 16.0))
            .overflow_hidden()
            .child(toggle)
            .child(picture)
            .child(div().truncate().child(row.name.clone()))
            // Task Manager's green leaf: efficiency mode is on
            .when(row.efficiency, |el| {
                el.child(
                    Icon::new(IconName::Info)
                        .path("icons/leaf.svg")
                        .xsmall()
                        .text_color(self.metrics.disk)
                        .flex_none(),
                )
            })
            .when(row.members > 1, |el| {
                el.child(
                    div()
                        .flex_none()
                        .text_color(muted)
                        .child(format!("({})", row.members)),
                )
            });
        // rustyfiles' selection pill at the left edge of the selected row. It lives outside `content`, whose
        // overflow_hidden would clip it.
        div()
            .relative()
            .size_full()
            .when(selected, |el| {
                el.child(
                    div()
                        .absolute()
                        .left_0()
                        .top(px(5.))
                        .bottom(px(5.))
                        .w(px(3.))
                        .rounded(px(1.5))
                        .bg(accent),
                )
            })
            .child(content)
            .into_any_element()
    }

    fn cell_label(&self, row_ix: usize, col_ix: usize, _: &App) -> Option<SharedString> {
        Some(self.cell_text(row_ix, col_ix).into())
    }

    fn context_menu(
        &mut self,
        row_ix: usize,
        menu: PopupMenu,
        _: &mut Window,
        _: &mut Context<TableState<Self>>,
    ) -> PopupMenu {
        let Some(row) = self.rows.get(row_ix) else {
            return menu;
        };
        if matches!(row.key, RowKey::Section(_)) {
            return menu;
        }
        let group = matches!(row.key, RowKey::App(_));
        // a right click inside a set of rows acts on the whole set; the single-program entries then have no one row
        let many = self.selection.is_multi() && self.selection.contains(&row.key);
        let efficient = if many { self.selected_rows().all(|r| r.efficiency) } else { row.efficiency };
        menu.menu(
            if many {
                text::end_selected()
            } else if group {
                text::end_app()
            } else {
                text::end_task()
            },
            Box::new(EndTask),
        )
        .menu(text::end_process_tree(), Box::new(EndTree))
        .menu_with_check(text::efficiency_mode(), efficient, Box::new(Efficiency))
        .separator()
        .menu_with_disabled(
            text::open_file_location(),
            Box::new(OpenLocation),
            many || row.exe.is_none(),
        )
        .menu_with_disabled(text::search_online(), Box::new(SearchOnline), many)
        .menu_with_disabled(text::properties(), Box::new(Properties), many || row.exe.is_none())
    }
}
