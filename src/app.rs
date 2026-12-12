//! The main window: the rail, the active page and the status bar. It owns the collector's receiving
//! end and forwards each snapshot to the pages.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use gpui_kit::component::TitleBar;
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{WindowExt as _, h_flex, v_flex};
use gpui_kit::*;

use crate::chart::flow::{ChartMode, Drawing, Flow, Frame};
use crate::chart::sparkline::PathCache;
use crate::collector;
use crate::history::{Histories, Reading};
use crate::keys::{self, Hold, HoldPause};
use crate::look::rf_settings::ThemePref;
use crate::look::{self, Look, Sources};
use crate::motion::clock::Clock;
use crate::motion::spring::{Motion, Spring};
use crate::perf::{self, PerfState};
use crate::procs::model::{Sort, SortKey, ViewMode};
use crate::procs::strip::{self, Click, Hot, StripMode, StripState, Tile};
use crate::procs::view::{InspectorChanged, OpenDevice, ProcessesView, ViewChanged};
use crate::rail::{self, RailState};
use crate::snapshot::Snapshot;
use crate::state::{self, Rect, SavedSort, SavedWindow, State};
use crate::statusbar::{self, StatusState};
use crate::text;

/// How quickly the strip folds and opens: a critically damped spring, in 150 ms or so.
const STRIP_SPRING: f64 = 40.0;

/// How long after the last change the window's state is written: a drag across the screen is one write.
const SAVE_DELAY: Duration = Duration::from_millis(600);

/// The pages of the main area, in rail order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Processes,
    Performance,
    Startup,
    Services,
}

impl Page {
    pub const ALL: [Page; 4] = [
        Page::Processes,
        Page::Performance,
        Page::Startup,
        Page::Services,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Page::Processes => text::tab_processes(),
            Page::Performance => text::tab_performance(),
            Page::Startup => text::tab_startup(),
            Page::Services => text::tab_services(),
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Page::Processes => "page-processes",
            Page::Performance => "page-performance",
            Page::Startup => "page-startup",
            Page::Services => "page-services",
        }
    }

    /// The rail's icon, one of gpui-kit's embedded set.
    pub fn icon(self) -> &'static str {
        match self {
            Page::Processes => "icons/activity.svg",
            Page::Performance => "icons/gauge.svg",
            Page::Startup => "icons/rocket.svg",
            Page::Services => "icons/server-cog.svg",
        }
    }

    /// The name the saved state uses, which stays when the label is translated or reworded.
    pub fn key(self) -> &'static str {
        match self {
            Page::Processes => "processes",
            Page::Performance => "performance",
            Page::Startup => "startup",
            Page::Services => "services",
        }
    }

    pub fn from_key(key: &str) -> Option<Page> {
        Page::ALL.into_iter().find(|p| p.key() == key)
    }
}

/// A device with its own panel on the Performance page. Each physical disk is one, by Windows' number for it, as
/// in Task Manager.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Device {
    Cpu,
    Memory,
    Disk(u32),
    Network,
    Gpu,
}

impl Device {
    /// A number of its own, for element ids.
    pub fn id(self) -> usize {
        match self {
            Device::Cpu => 0,
            Device::Memory => 1,
            Device::Network => 2,
            Device::Gpu => 3,
            Device::Disk(n) => 100 + n as usize,
        }
    }
}

/// The devices in Task Manager's order: processor, memory, each disk, network, graphics. The disks are those the
/// latest snapshot has counters for.
pub fn devices(snap: Option<&Snapshot>) -> Vec<Device> {
    let mut v = vec![Device::Cpu, Device::Memory];
    v.extend(snap.into_iter().flat_map(|s| s.devices.disks.iter().map(|d| Device::Disk(d.number))));
    v.extend([Device::Network, Device::Gpu]);
    v
}

/// A device's name on its panel: "Disk 1 (C:)" for a disk.
pub fn device_label(device: Device, snap: Option<&Snapshot>) -> String {
    match device {
        Device::Cpu => text::card_cpu().into(),
        Device::Memory => text::card_memory().into(),
        Device::Network => text::card_network().into(),
        Device::Gpu => text::card_gpu().into(),
        Device::Disk(n) => {
            let letters = snap
                .and_then(|s| s.devices.disks.iter().find(|d| d.number == n))
                .map(|d| d.letters.clone())
                .unwrap_or_default();
            text::disk_label(n, &letters)
        }
    }
}

pub fn device_color(device: Device, m: &crate::look::palette::MetricColors) -> Hsla {
    match device {
        Device::Cpu => m.cpu,
        Device::Memory => m.memory,
        Device::Disk(_) => m.disk,
        Device::Network => m.network,
        Device::Gpu => m.gpu,
    }
}

pub struct TaskManager {
    page: Page,
    processes: Entity<ProcessesView>,
    services: Entity<crate::services::ServicesView>,
    last: Option<Arc<Snapshot>>,
    elevated: bool,
    look: Look,
    sources: Sources,
    histories: Histories,
    /// What the machine is (processor, memory, graphics, network), read once in the background.
    hardware: Option<Arc<crate::win::hwinfo::Hardware>>,
    /// Each device's minute for the charts, built when a sample comes and not again until the next: the charts are
    /// drawn up to 60 times a second. While the pages are paused it stays as it was, so the charts stand still too.
    readings: HashMap<Device, Reading>,
    /// The built paths of each device's Performance panel chart.
    panel_caches: HashMap<Device, PathCache>,
    /// Where the charts' flow stands since the last sample, and how often they are drawn while it goes on.
    flow: Flow,
    chart_mode: ChartMode,
    /// How far the widest chart moves in one step, in pixels: the power-saving mode times its frames by it.
    widest_step: Rc<Cell<f32>>,
    px_per_step: f32,
    /// A timed frame is on its way; one is enough.
    flow_armed: bool,
    /// The Now strip above the Processes table: how it is shown, how high it is now (it folds and opens by a spring),
    /// each tile's built paths, and which tiles have been heavily loaded for a while.
    strip_mode: StripMode,
    strip_height: Motion,
    strip_clock: Clock,
    strip_caches: HashMap<Tile, PathCache>,
    hot: [Hot; 5],
    /// The Performance panel shown open (full width, with details).
    expanded: Option<Device>,
    perf_focus: FocusHandle,
    /// The pages ignore new snapshots, so the numbers stand still while the user reads them. The histories keep
    /// being fed: the charts and the stored history have no hole when it ends.
    paused: bool,
    /// The rail shows icons only, by the user's choice.
    rail_collapsed: bool,
    /// One focus target per rail entry, in `Page::ALL` order.
    rail_focus: Vec<FocusHandle>,
    /// Holding Ctrl pauses the pages.
    hold: HoldPause,
    /// What is kept for the next start: the window as last seen, and the Processes view as last announced.
    window_state: Option<SavedWindow>,
    view: (ViewMode, Sort),
    /// The inspector drawer as last announced: open, and its width.
    inspector: (bool, f32),
    /// A write of the state is waiting out `SAVE_DELAY`.
    save_armed: bool,
    _subs: Vec<Subscription>,
}

impl TaskManager {
    pub fn new(theme_arg: Option<ThemePref>, saved: State, window: &mut Window, cx: &mut Context<Self>) -> Self {
        // the look first: the components created below read gpui-kit's theme. Until the watcher has read rustyfiles'
        // settings, the theme rustyfiles passed is used, so the first frame is already in the right colours.
        let mut sources = Sources::default();
        sources.rf.theme = theme_arg.unwrap_or_default();
        let look = look::resolve(&sources, look::is_dark(window.appearance()));
        look::apply(&look, window, cx);

        let mut look_sources = look::watch::watch(theme_arg);
        cx.spawn_in(window, async move |this, cx| {
            while let Some(sources) = look_sources.next().await {
                let alive = this.update_in(cx, |this, window, cx| {
                    this.sources = sources;
                    this.refresh_look(window, cx);
                });
                if alive.is_err() {
                    break; // dropping the receiver stops the watcher
                }
            }
        })
        .detach();
        cx.observe_window_appearance(window, |this, window, cx| this.refresh_look(window, cx))
            .detach();

        let page = saved.page.as_deref().and_then(Page::from_key).unwrap_or(Page::Processes);
        let view = (
            saved.view_mode.as_deref().and_then(ViewMode::from_key).unwrap_or(ViewMode::Types),
            saved
                .sort
                .as_ref()
                .and_then(|s| SortKey::from_key(&s.key).map(|key| Sort { key, desc: s.desc }))
                .unwrap_or_default(),
        );
        let elevated = crate::win::shell::is_elevated();
        let inspector = (saved.inspector_open, saved.inspector_width.unwrap_or(crate::inspector::DEFAULT_WIDTH));
        let processes = cx.new(|cx| ProcessesView::new(elevated, view, inspector, window, cx));
        processes.update(cx, |p, cx| p.set_look(&look, cx));
        let services = cx.new(|cx| crate::services::ServicesView::new(elevated, window, cx));
        services.update(cx, |s, cx| s.set_look(&look, cx));
        services.update(cx, |s, cx| s.set_shown(page == Page::Services, cx));

        // the firmware table and the graphics adapters take a moment to read: never on the UI thread
        let hardware = crate::blocking::run("hypertask-hardware", crate::win::hwinfo::read);
        cx.spawn(async move |this, cx| {
            if let Some(hw) = hardware.await {
                let (p, e, lp) = crate::win::hwinfo::class_counts(&hw.cpu.core_classes);
                log::debug!("processor cores: {p} performance, {e} efficiency, {lp} low-power");
                let _ = this.update(cx, |this, cx| {
                    let hw = Arc::new(hw);
                    this.processes.update(cx, |p, cx| p.set_hardware(hw.clone(), cx));
                    this.hardware = Some(hw);
                    cx.notify();
                });
            }
        })
        .detach();

        let mut snapshots = collector::spawn();
        cx.spawn(async move |this, cx| {
            while let Some(snap) = snapshots.next().await {
                let alive = this.update(cx, |this, cx| {
                    this.histories.push(&snap);
                    if this.paused {
                        return;
                    }
                    this.processes.update(cx, |p, cx| p.apply(snap.clone(), cx));
                    this.last = Some(snap);
                    this.flow.arrive(Instant::now());
                    this.rebuild_readings();
                    this.update_hot(Instant::now());
                    cx.notify();
                });
                if alive.is_err() {
                    break; // dropping the receiver stops the collector
                }
                // The charts flow on their own clock (`chart::flow`): `render` asks for the frames it needs, so
                // there is no timer here.
            }
        })
        .detach();

        // A stalled collector sends nothing, so nothing would redraw: tick once a second, but redraw only while the
        // data is stale (the warning counts the seconds). Fresh data redraws on its own when a snapshot arrives.
        cx.spawn(async move |this, cx| {
            // seconds left after a sleep ended: the first fresh snapshot is a pass or two away, and the warning
            // would flash on a window that was just brought back
            let mut grace = 0u8;
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                // a sleeping collector (window hidden, nothing wants numbers) sends nothing on purpose
                if collector::asleep() {
                    grace = 3;
                } else {
                    grace = grace.saturating_sub(1);
                }
                let quiet = grace > 0;
                let alive = this.update(cx, |this, cx| {
                    // a paused window holds its last snapshot on purpose: that is not a stall
                    if !quiet
                        && !this.paused
                        && this
                            .last
                            .as_ref()
                            .is_some_and(|s| statusbar::is_stale(s.taken.elapsed()))
                    {
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();

        let subs = vec![
            // the Processes view's mode or sort changed
            cx.subscribe(&processes, |this, _, ev: &ViewChanged, cx| {
                this.view = (ev.mode, ev.sort);
                this.schedule_save(cx);
            }),
            // the inspector was opened, closed or widened
            cx.subscribe(&processes, |this, _, ev: &InspectorChanged, cx| {
                this.inspector = (ev.open, ev.width);
                this.schedule_save(cx);
            }),
            // a device on the inspector's "This PC" card
            cx.subscribe_in(&processes, window, |this, _, ev: &OpenDevice, window, cx| {
                this.open_device(ev.0, window, cx);
            }),
            // moved or resized: the new place is kept, and the rail may change shape
            cx.observe_window_bounds(window, |this, window, cx| {
                this.window_state = Some(window_state(window));
                this.schedule_save(cx);
                cx.notify();
            }),
            // Ctrl released in another window is never seen here: the hold ends with the keyboard
            cx.observe_window_activation(window, |this, window, cx| {
                if !window.is_window_active() && this.hold.lost_focus() {
                    this.set_paused(false, cx);
                }
            }),
            // a key pressed while Ctrl is down makes it a shortcut, not a hold
            cx.observe_keystrokes(|this, _, _, _| this.hold.key_pressed()),
            // the last word on the way out: what the debounce hadn't written yet
            cx.on_release(|this, _| {
                if let Some(path) = state::path() {
                    // the write runs on its own thread and the exit waits only a moment for it: a slow or
                    // network profile folder must not hold the window's closing
                    let state = this.current_state();
                    let (done, wait) = std::sync::mpsc::channel();
                    let started = std::thread::Builder::new().name("hypertask-state-exit".into()).spawn(move || {
                        let _ = state::save(&state, &path);
                        let _ = done.send(());
                    });
                    if started.is_ok() {
                        let _ = wait.recv_timeout(Duration::from_millis(400));
                    }
                }
            }),
        ];

        // Settings will choose; until it exists the environment can, to try a mode
        let strip_mode = std::env::var("HYPERTASK_NOW_STRIP").ok().and_then(|v| StripMode::from_name(&v)).unwrap_or_default();
        let mut this = Self {
            page,
            processes,
            services,
            last: None,
            elevated,
            look,
            sources,
            histories: Histories::default(),
            hardware: None,
            readings: HashMap::new(),
            panel_caches: HashMap::new(),
            flow: Flow::default(),
            // Settings > Refresh and Animations will choose; until it exists the environment can, to try a mode
            chart_mode: std::env::var("HYPERTASK_CHART_MODE")
                .ok()
                .and_then(|v| ChartMode::from_name(&v))
                .unwrap_or(ChartMode::Balanced),
            widest_step: Rc::default(),
            px_per_step: 3.0,
            flow_armed: false,
            strip_mode,
            strip_height: Motion::at(Spring::critical(STRIP_SPRING), strip::wanted_height(strip_mode, f32::from(window.viewport_size().height))),
            strip_clock: Clock::new(),
            strip_caches: Tile::ALL.iter().map(|t| (*t, PathCache::default())).collect(),
            hot: Default::default(),
            expanded: None,
            perf_focus: cx.focus_handle(),
            paused: false,
            rail_collapsed: saved.rail_collapsed,
            rail_focus: Page::ALL.iter().map(|_| cx.focus_handle().tab_stop(true)).collect(),
            hold: HoldPause::default(),
            window_state: Some(window_state(window)),
            view,
            inspector,
            save_armed: false,
            _subs: subs,
        };
        // the charts show "—" from the first frame, before any snapshot
        this.rebuild_readings();
        // so the keys of the page act from the first moment
        this.focus_page(window, cx);
        this
    }

    /// Freezes the pages on their last snapshot, or lets them follow again. The next snapshot after a resume is at
    /// most a second away.
    pub fn set_paused(&mut self, paused: bool, cx: &mut Context<Self>) {
        if self.paused != paused {
            self.paused = paused;
            if paused {
                // the charts stop where they are; what comes meanwhile is kept in the histories only
                self.flow.freeze(Instant::now());
            } else {
                self.flow.restart(Instant::now());
                self.rebuild_readings();
            }
            cx.notify();
        }
    }

    /// Ctrl went down or up. A Ctrl held for a moment pauses the pages; a quick one is a shortcut and does not.
    fn ctrl_changed(&mut self, down: bool, cx: &mut Context<Self>) {
        match self.hold.ctrl_changed(down, Instant::now()) {
            Hold::Idle => {}
            Hold::Wait => {
                cx.spawn(async move |this, cx| {
                    // a little over the hold time, so a timer that wakes early doesn't miss it
                    cx.background_executor().timer(keys::HOLD + Duration::from_millis(10)).await;
                    let _ = this.update(cx, |this, cx| {
                        if this.hold.due(Instant::now()) {
                            this.set_paused(true, cx);
                        }
                    });
                })
                .detach();
            }
            Hold::Resume => self.set_paused(false, cx),
        }
    }

    fn refresh_look(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let next = look::resolve(&self.sources, look::is_dark(window.appearance()));
        if next != self.look {
            self.look = next;
            look::apply(&next, window, cx);
            self.processes.update(cx, |p, cx| p.set_look(&next, cx));
            self.services.update(cx, |s, cx| s.set_look(&next, cx));
            cx.notify();
        }
    }

    /// Shows a page and gives it the keyboard, so its own keys (Delete, Esc, the arrows) act from the first press.
    pub fn open(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        self.page = page;
        self.services.update(cx, |s, cx| s.set_shown(page == Page::Services, cx));
        self.focus_page(window, cx);
        self.schedule_save(cx);
        cx.notify();
    }

    fn focus_page(&self, window: &mut Window, cx: &mut Context<Self>) {
        match self.page {
            Page::Processes => self.processes.update(cx, |p, cx| p.focus_table(window, cx)),
            Page::Services => self.services.update(cx, |s, cx| s.focus_table(window, cx)),
            // Esc closes the open panel: the page needs the keyboard focus for that
            Page::Performance => window.focus(&self.perf_focus, cx),
            Page::Startup => {}
        }
    }

    /// Ctrl+F and "/": the search box of the page, where it has one.
    fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.page {
            Page::Processes => self.processes.update(cx, |p, cx| p.focus_search(window, cx)),
            Page::Services => self.services.update(cx, |s, cx| s.focus_search(window, cx)),
            Page::Performance | Page::Startup => {}
        }
    }

    /// Ctrl+1..9: the page the digit names, if there is one yet.
    fn go_digit(&mut self, digit: u8, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(page) = keys::page_for_digit(digit) {
            self.open(page, window, cx);
        }
    }

    pub fn toggle_rail(&mut self, cx: &mut Context<Self>) {
        self.rail_collapsed = !self.rail_collapsed;
        self.schedule_save(cx);
        cx.notify();
    }

    /// What is kept for the next start.
    fn current_state(&self) -> State {
        State {
            window: self.window_state,
            page: Some(self.page.key().into()),
            rail_collapsed: self.rail_collapsed,
            view_mode: Some(self.view.0.key().into()),
            sort: Some(SavedSort { key: self.view.1.key.key().into(), desc: self.view.1.desc }),
            inspector_open: self.inspector.0,
            inspector_width: Some(self.inspector.1),
        }
    }

    /// Writes the state a moment after the last change, on a thread of its own: a drag across the screen, or a run
    /// of page switches, is one write, and the interface never waits for the disk.
    fn schedule_save(&mut self, cx: &mut Context<Self>) {
        if self.save_armed {
            return;
        }
        self.save_armed = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAVE_DELAY).await;
            let _ = this.update(cx, |this, _| {
                this.save_armed = false;
                let Some(path) = state::path() else { return };
                let state = this.current_state();
                drop(crate::blocking::run("hypertask-state", move || {
                    if let Err(e) = state::save(&state, &path) {
                        log::warn!("saving the window state failed: {e}");
                    }
                }));
            });
        })
        .detach();
    }

    /// A click on a tile of the Now strip: the table is sorted by its column, or, when it already is, the device opens
    /// on the Performance page.
    pub fn tile_clicked(&mut self, tile: Tile, window: &mut Window, cx: &mut Context<Self>) {
        match strip::click(self.view.1, tile) {
            Click::Sort(sort) => self.processes.update(cx, |p, cx| p.set_sort(sort, cx)),
            Click::Open => self.open_device(tile.device(self.last.as_deref()), window, cx),
        }
    }

    /// The Performance page with the device's panel open.
    pub fn open_device(&mut self, device: Device, window: &mut Window, cx: &mut Context<Self>) {
        self.expanded = Some(device);
        self.open(Page::Performance, window, cx);
    }

    /// Tells each tile of the strip how loaded its device is, for the amber a long heavy load earns.
    fn update_hot(&mut self, now: Instant) {
        let h = &self.histories;
        let disk = match Tile::Disk.device(self.last.as_deref()) {
            Device::Disk(n) => h.disks.get(&n).and_then(|d| d.last()),
            _ => None,
        };
        for (tile, value) in [(Tile::Cpu, h.cpu.last()), (Tile::Memory, h.mem.last()), (Tile::Disk, disk), (Tile::Gpu, h.gpu.last())] {
            self.hot[tile.index()].update(value, now);
        }
    }

    pub fn toggle_panel(&mut self, device: Device, window: &mut Window, cx: &mut Context<Self>) {
        self.expanded = (self.expanded != Some(device)).then_some(device);
        // Esc closes the open panel: the page needs the keyboard focus for that
        window.focus(&self.perf_focus, cx);
        cx.notify();
    }

    pub fn collapse_panel(&mut self, cx: &mut Context<Self>) {
        self.expanded = None;
        cx.notify();
    }

    /// The charts' data from the histories as they stand now; done once per sample.
    fn rebuild_readings(&mut self) {
        let devices = devices(self.last.as_deref());
        self.readings = devices.iter().map(|&d| (d, self.histories.reading(d))).collect();
        // a disk taken out leaves its caches behind otherwise
        self.panel_caches.retain(|d, _| devices.contains(d));
        for &d in &devices {
            self.panel_caches.entry(d).or_default();
        }
    }

    /// Asks for the next frame of the flowing charts, if one is due: the display's next, or one after a wait.
    /// Nothing is asked for when the charts are still (nothing arrived yet, or paused, or animations are off), so a
    /// window with nothing moving draws nothing.
    fn drive_flow(&mut self, mode: ChartMode, now: Instant, window: &mut Window, cx: &mut Context<Self>) {
        match self.flow.frame_after(mode, now, self.px_per_step) {
            Frame::None => {}
            Frame::Next => window.request_animation_frame(),
            Frame::After(wait) => {
                if !self.flow_armed {
                    self.flow_armed = true;
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(wait).await;
                        let _ = this.update(cx, |this, cx| {
                            this.flow_armed = false;
                            cx.notify();
                        });
                    })
                    .detach();
                }
            }
        }
    }

    /// The charts glide: rustyfiles' Animations setting allows motion, and with "system" Windows' animation effects.
    fn motion(&self, cx: &App) -> bool {
        match self.sources.rf.animations {
            crate::look::rf_settings::Animations::On => true,
            crate::look::rf_settings::Animations::Off => false,
            crate::look::rf_settings::Animations::System => !cx.reduce_motion(),
        }
    }

    pub fn relaunch_elevated(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let job = crate::blocking::run("hypertask-elevate", crate::win::shell::relaunch_elevated);
        cx.spawn_in(window, async move |_, cx| {
            let started = job.await.unwrap_or(false);
            let _ = cx.update(|window, cx| {
                if started {
                    cx.quit();
                } else {
                    window.push_notification(Notification::warning(text::elevation_cancelled()), cx);
                }
            });
        })
        .detach();
    }
}

/// Where the window is, as the state keeps it: a maximized window keeps the place it returns to.
fn window_state(window: &Window) -> SavedWindow {
    let (b, maximized) = match window.window_bounds() {
        WindowBounds::Windowed(b) | WindowBounds::Fullscreen(b) => (b, false),
        WindowBounds::Maximized(b) => (b, true),
    };
    SavedWindow {
        rect: Rect {
            x: f32::from(b.origin.x),
            y: f32::from(b.origin.y),
            w: f32::from(b.size.width),
            h: f32::from(b.size.height),
        },
        maximized,
    }
}

impl Render for TaskManager {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Instant::now();
        // with animations off a chart changes once per sample and does not flow
        let motion = self.motion(cx);
        let mode = if motion { self.chart_mode } else { ChartMode::Off };
        // and the table's rows jump to their places instead of sliding
        self.processes.update(cx, |p, cx| p.set_motion(motion, cx));
        let drawing = Drawing {
            slide: if mode == ChartMode::Off { 0.0 } else { self.flow.slide_at(now) },
            snap: mode == ChartMode::PowerSaving,
            widest_step: self.widest_step.clone(),
        };
        // the charts of the last frame have told how far they move in a step
        let step = self.widest_step.replace(0.0);
        if step > 0.0 {
            self.px_per_step = step;
        }
        // The Now strip folds away when fewer than ten rows would fit under it, and opens again by a spring.
        let animate = self.motion(cx) && self.page == Page::Processes;
        self.strip_clock.tick(now);
        let clock = self.strip_clock.now();
        let want = strip::wanted_height(self.strip_mode, f32::from(window.viewport_size().height));
        self.strip_height.set_target(want, clock, animate);
        let strip_h = self.strip_height.value(clock);
        if animate && self.strip_height.running(clock) {
            window.request_animation_frame();
        }
        // the charts are drawn, and frames asked for, only where one is on screen
        let charts_shown = match self.page {
            Page::Performance => true,
            Page::Processes => strip_h > 0.5,
            _ => false,
        };
        if charts_shown {
            self.drive_flow(mode, now, window, cx);
        }
        let look = self.look;
        let p = look.palette;
        let page = match self.page {
            // cached: the flowing charts redraw the window every frame, and the tables, which haven't changed, are
            // then taken from the previous frame instead of laid out again
            Page::Processes => {
                let strip = (strip_h > 0.5).then(|| {
                    strip::render(
                        StripState {
                            snap: self.last.as_deref(),
                            readings: &self.readings,
                            caches: &self.strip_caches,
                            drawing: drawing.clone(),
                            sort: self.view.1,
                            height: strip_h,
                            hot: std::array::from_fn(|i| self.hot[i].on()),
                        },
                        &look,
                        cx,
                    )
                });
                v_flex()
                    .size_full()
                    .children(strip)
                    .child(div().flex_1().min_h_0().child(self.processes.clone().cached(StyleRefinement::default().size_full())))
                    .into_any_element()
            }
            Page::Services => self.services.clone().cached(StyleRefinement::default().size_full()).into_any_element(),
            // built only while open: a hidden page does no work
            Page::Performance => perf::render(
                PerfState {
                    readings: &self.readings,
                    drawing,
                    caches: &self.panel_caches,
                    hardware: self.hardware.as_deref(),
                    snap: self.last.as_deref(),
                    expanded: self.expanded,
                },
                &look,
                &self.perf_focus.clone(),
                cx,
            ),
            other => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(p.text_secondary)
                .child(text::not_built_yet(other.label()))
                .into_any_element(),
        };
        let width = f32::from(window.viewport_size().width);
        let rail_mode = rail::mode(width, self.rail_collapsed);
        let rail = rail::render(
            RailState {
                page: self.page,
                mode: rail_mode,
                elevated: self.elevated,
                toggle: width >= rail::COLLAPSE_BELOW,
                focus: &self.rail_focus,
            },
            &look,
            cx,
        );
        let (side, bottom) = if rail_mode == rail::Mode::Bottom { (None, Some(rail)) } else { (Some(rail), None) };
        let status = statusbar::render(
            StatusState {
                snap: self.last.as_deref(),
                paused: self.paused,
                elevated: self.elevated,
                // the order of the table's rows is said only where there is a table
                sorting_held: (self.page == Page::Processes).then(|| self.processes.read(cx).sorting_held(cx)),
            },
            &look,
            cx,
        );
        v_flex()
            .size_full()
            .key_context(keys::CONTEXT)
            .on_action(cx.listener(|this, _: &keys::GoPage1, w, cx| this.go_digit(1, w, cx)))
            .on_action(cx.listener(|this, _: &keys::GoPage2, w, cx| this.go_digit(2, w, cx)))
            .on_action(cx.listener(|this, _: &keys::GoPage3, w, cx| this.go_digit(3, w, cx)))
            .on_action(cx.listener(|this, _: &keys::GoPage4, w, cx| this.go_digit(4, w, cx)))
            .on_action(cx.listener(|this, _: &keys::GoPage5, w, cx| this.go_digit(5, w, cx)))
            .on_action(cx.listener(|this, _: &keys::GoPage6, w, cx| this.go_digit(6, w, cx)))
            .on_action(cx.listener(|this, _: &keys::GoPage7, w, cx| this.go_digit(7, w, cx)))
            .on_action(cx.listener(|this, _: &keys::GoPage8, w, cx| this.go_digit(8, w, cx)))
            .on_action(cx.listener(|this, _: &keys::GoPage9, w, cx| this.go_digit(9, w, cx)))
            .on_action(cx.listener(|this, _: &keys::NextPage, w, cx| {
                let next = keys::cycle(this.page, true);
                this.open(next, w, cx);
            }))
            .on_action(cx.listener(|this, _: &keys::PrevPage, w, cx| {
                let prev = keys::cycle(this.page, false);
                this.open(prev, w, cx);
            }))
            .on_action(cx.listener(|this, _: &keys::FocusSearch, w, cx| this.focus_search(w, cx)))
            .on_modifiers_changed(cx.listener(|this, ev: &ModifiersChangedEvent, _, cx| {
                this.ctrl_changed(ev.modifiers.control, cx)
            }))
            .bg(p.window_bg)
            .text_color(p.text)
            .text_sm()
            .child(
                TitleBar::new()
                    .bg(p.titlebar_bg)
                    .border_color(p.divider)
                    .child(
                        h_flex()
                            .gap_2()
                            // the program's icon, the one the taskbar shows
                            .child(img(logo()).size(px(16.)).flex_none())
                            .child(div().text_sm().child(text::app_name())),
                    ),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .children(side)
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .bg(p.content_bg)
                            .child(div().flex_1().min_h_0().child(page)),
                    ),
            )
            .children(bottom)
            .child(status)
    }
}

/// The icon (assets/hypertask.ico) at 64 px, as raw BGRA pixels: the build decodes no PNG, and GPUI's RenderImage
/// takes BGRA in an RGBA container, as the exe icons do (`icons.rs`).
fn logo() -> Arc<RenderImage> {
    static LOGO: std::sync::LazyLock<Arc<RenderImage>> = std::sync::LazyLock::new(|| {
        const SIZE: u32 = 64;
        let pixels = include_bytes!("../assets/hypertask-64.bgra").to_vec();
        let buf = image::RgbaImage::from_raw(SIZE, SIZE, pixels).expect("64 x 64 x 4 bytes");
        Arc::new(RenderImage::new(vec![image::Frame::new(buf)]))
    });
    LOGO.clone()
}

#[cfg(test)]
mod tests {
    // not `super::*`: gpui's glob brings its own `test` macro, which shadows the built-in one
    use super::Page;

    #[test]
    fn a_saved_page_name_reads_back_and_a_strange_one_does_not() {
        for page in Page::ALL {
            assert_eq!(Page::from_key(page.key()), Some(page));
        }
        assert_eq!(Page::from_key("history"), None);
        assert_eq!(Page::from_key(""), None);
    }

    #[test]
    fn every_page_has_its_own_name_and_element_id() {
        for (i, a) in Page::ALL.iter().enumerate() {
            for b in &Page::ALL[i + 1..] {
                assert_ne!(a.key(), b.key());
                assert_ne!(a.id(), b.id());
                assert_ne!(a.icon(), b.icon());
            }
        }
    }
}
