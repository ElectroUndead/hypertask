//! The main window: tabs, the active page and the status bar. It owns the collector's receiving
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
use crate::format;
use crate::history::{Histories, Reading};
use crate::keys::{self, Hold, HoldPause};
use crate::look::rf_settings::ThemePref;
use crate::look::{self, Look, Sources};
use crate::perf::{self, PerfState};
use crate::procs::view::ProcessesView;
use crate::sidebar::{self, Card, SidebarState};
use crate::snapshot::Snapshot;
use crate::text;

/// The pages of the main area, in sidebar order.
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
}

/// A device with its own card in the sidebar and its own panel on the Performance page. Each physical disk is one,
/// by Windows' number for it, as in Task Manager.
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

/// A device's name on its card and panel: "Disk 1 (C:)" for a disk.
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
    cards: Vec<Card>,
    /// The built paths of each device's sidebar chart and of its Performance panel chart.
    card_caches: HashMap<Device, PathCache>,
    panel_caches: HashMap<Device, PathCache>,
    /// Where the charts' flow stands since the last sample, and how often they are drawn while it goes on.
    flow: Flow,
    chart_mode: ChartMode,
    /// How far the widest chart moves in one step, in pixels: the power-saving mode times its frames by it.
    widest_step: Rc<Cell<f32>>,
    px_per_step: f32,
    /// A timed frame is on its way; one is enough.
    flow_armed: bool,
    /// The Performance panel shown open (full width, with details).
    expanded: Option<Device>,
    perf_focus: FocusHandle,
    /// The pages ignore new snapshots, so the numbers stand still while the user reads them. The histories keep
    /// being fed: the charts and the stored history have no hole when it ends.
    paused: bool,
    /// Holding Ctrl pauses the pages.
    hold: HoldPause,
    _subs: Vec<Subscription>,
}

impl TaskManager {
    pub fn new(theme_arg: Option<ThemePref>, window: &mut Window, cx: &mut Context<Self>) -> Self {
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

        let elevated = crate::win::shell::is_elevated();
        let processes = cx.new(|cx| ProcessesView::new(elevated, window, cx));
        processes.update(cx, |p, cx| p.set_look(&look, cx));
        let services = cx.new(|cx| crate::services::ServicesView::new(elevated, window, cx));
        services.update(cx, |s, cx| s.set_look(&look, cx));

        // the firmware table and the graphics adapters take a moment to read: never on the UI thread
        let hardware = crate::blocking::run("hypertask-hardware", crate::win::hwinfo::read);
        cx.spawn(async move |this, cx| {
            if let Some(hw) = hardware.await {
                let (p, e, lp) = crate::win::hwinfo::class_counts(&hw.cpu.core_classes);
                log::debug!("processor cores: {p} performance, {e} efficiency, {lp} low-power");
                let _ = this.update(cx, |this, cx| {
                    this.hardware = Some(Arc::new(hw));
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
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let alive = this.update(cx, |this, cx| {
                    // a paused window holds its last snapshot on purpose: that is not a stall
                    if !this.paused
                        && this
                            .last
                            .as_ref()
                            .is_some_and(|s| is_stale(s.taken.elapsed()))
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
            // Ctrl released in another window is never seen here: the hold ends with the keyboard
            cx.observe_window_activation(window, |this, window, cx| {
                if !window.is_window_active() && this.hold.lost_focus() {
                    this.set_paused(false, cx);
                }
            }),
            // a key pressed while Ctrl is down makes it a shortcut, not a hold
            cx.observe_keystrokes(|this, _, _, _| this.hold.key_pressed()),
        ];

        let mut this = Self {
            page: Page::Processes,
            processes,
            services,
            last: None,
            elevated,
            look,
            sources,
            histories: Histories::default(),
            hardware: None,
            readings: HashMap::new(),
            cards: Vec::new(),
            card_caches: HashMap::new(),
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
            expanded: None,
            perf_focus: cx.focus_handle(),
            paused: false,
            hold: HoldPause::default(),
            _subs: subs,
        };
        // the cards show "—" from the first frame, before any snapshot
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
            self.rebuild_cards();
            cx.notify();
        }
    }

    /// Shows a page and gives it the keyboard, so its own keys (Delete, Esc, the arrows) act from the first press.
    pub fn open(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        self.page = page;
        self.services.update(cx, |s, cx| s.set_shown(page == Page::Services, cx));
        self.focus_page(window, cx);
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

    /// A sidebar card was clicked: its device on the Performance page.
    pub fn open_device(&mut self, device: Device, window: &mut Window, cx: &mut Context<Self>) {
        self.expanded = Some(device);
        // so Esc closes the panel the card opened
        window.focus(&self.perf_focus, cx);
        self.open(Page::Performance, window, cx);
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
        self.card_caches.retain(|d, _| devices.contains(d));
        self.panel_caches.retain(|d, _| devices.contains(d));
        for &d in &devices {
            self.card_caches.entry(d).or_default();
            self.panel_caches.entry(d).or_default();
        }
        self.rebuild_cards();
    }

    /// The sidebar's cards from the readings and the look.
    fn rebuild_cards(&mut self) {
        let snap = self.last.as_deref();
        self.cards = devices(snap)
            .into_iter()
            .filter_map(|device| {
                let r = self.readings.get(&device)?;
                Some(Card {
                    device,
                    label: device_label(device, snap).into(),
                    value: r.value.clone().into(),
                    color: device_color(device, &self.look.metrics),
                    chart: r.chart.clone(),
                    cache: self.card_caches.get(&device).cloned().unwrap_or_default(),
                })
            })
            .collect();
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

    fn status_bar(&self) -> AnyElement {
        let p = self.look.palette;
        let mut left = h_flex().gap_4();
        let mut right = h_flex().text_color(p.text_tertiary);
        match &self.last {
            None => left = left.child(text::collecting()),
            Some(s) => {
                left = left
                    .child(text::processes_count(s.procs.len()))
                    .child(text::threads_count(&s.threads.to_string()))
                    .child(text::handles_count(&s.handles.to_string()));
                let age = s.taken.elapsed();
                right = if is_stale(age) && !self.paused {
                    right
                        .text_color(self.look.metrics.warm)
                        .child(text::stale_data(age.as_secs()))
                } else {
                    let own = s.procs.iter().find(|p| p.pid == std::process::id());
                    let usage = own.map(|o| {
                        text::own_usage(&format::percent(o.cpu), &format::bytes(o.memory))
                    });
                    right.child(match usage {
                        Some(u) => format!("{} · {u}", text::collect_time(s.collect_ms)),
                        None => text::collect_time(s.collect_ms),
                    })
                };
            }
        }
        h_flex()
            .px_3()
            .py_1()
            .gap_4()
            .border_t_1()
            .border_color(p.divider)
            .text_xs()
            .text_color(p.text_secondary)
            .child(left)
            .child(div().flex_1())
            .child(right)
            .into_any_element()
    }
}

impl Render for TaskManager {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Instant::now();
        // with animations off a chart changes once per sample and does not flow
        let mode = if self.motion(cx) { self.chart_mode } else { ChartMode::Off };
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
        self.drive_flow(mode, now, window, cx);
        let look = self.look;
        let p = look.palette;
        let page = match self.page {
            // cached: the flowing charts redraw the window every frame, and the tables, which haven't changed, are
            // then taken from the previous frame instead of laid out again
            Page::Processes => self.processes.clone().cached(StyleRefinement::default().size_full()).into_any_element(),
            Page::Services => self.services.clone().cached(StyleRefinement::default().size_full()).into_any_element(),
            // built only while open: a hidden page does no work
            Page::Performance => perf::render(
                PerfState {
                    readings: &self.readings,
                    drawing: drawing.clone(),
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
        let sidebar = sidebar::render(
            SidebarState {
                page: self.page,
                elevated: self.elevated,
                cards: &self.cards,
                drawing,
            },
            &look,
            cx,
        );
        let status = self.status_bar();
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
                h_flex().flex_1().min_h_0().child(sidebar).child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .bg(p.content_bg)
                        .child(div().flex_1().min_h_0().child(page))
                        .child(status),
                ),
            )
    }
}

/// Three missed collections in a row: the numbers on screen are old.
fn is_stale(age: Duration) -> bool {
    age > collector::INTERVAL * 3
}

/// Memory in use as a share of physical memory, 0..=100.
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
    use super::{Duration, collector, is_stale};

    #[test]
    fn data_goes_stale_after_three_missed_collections() {
        assert!(!is_stale(collector::INTERVAL * 3));
        assert!(is_stale(collector::INTERVAL * 3 + Duration::from_millis(1)));
        assert!(!is_stale(Duration::ZERO));
    }
}
