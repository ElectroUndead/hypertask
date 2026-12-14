//! The last hour of a metric, one point per collector pass, kept on the UI side so a chart never recomputes it.
//! Charts show the last minute (`POINTS`); an expanded Performance panel shows the whole retained hour.

use std::collections::VecDeque;

use crate::app::Device;
use crate::format;
use crate::snapshot::Snapshot;

/// One minute at one snapshot a second: what the sidebar cards and the collapsed panels chart.
pub const POINTS: usize = 60;
/// How many seconds of history are kept in memory: an hour per device (3600 `f32`, already nothing).
pub const RETAINED: usize = 60 * 60;

/// How long a chart takes to glide one step after a new point.
pub const SLIDE: std::time::Duration = std::time::Duration::from_millis(250);

/// The share of a step the charts have still to move, `elapsed` after the last point came: 1 at once, then easing
/// out to 0 (fast first, settling gently), and 0 for good after `SLIDE`.
pub fn slide(elapsed: std::time::Duration) -> f32 {
    let t = (elapsed.as_secs_f32() / SLIDE.as_secs_f32()).clamp(0.0, 1.0);
    (1.0 - t).powi(3)
}

/// The network chart never scales below this, so an idle network is a flat line at the bottom, not magnified noise.
pub const NET_FLOOR: f64 = 1_000_000.0; // 1 Mbit/s, in bits per second

#[derive(Clone, Debug, Default)]
pub struct History {
    points: VecDeque<f32>,
}

impl History {
    pub fn push(&mut self, v: f32) {
        if self.points.len() == RETAINED {
            self.points.pop_front();
        }
        self.points.push_back(v);
    }

    /// Oldest first.
    pub fn iter(&self) -> impl Iterator<Item = f32> + '_ {
        self.points.iter().copied()
    }

    /// The newest `n` points, oldest first.
    pub fn last_n(&self, n: usize) -> Vec<f32> {
        let skip = self.points.len().saturating_sub(n);
        self.points.iter().skip(skip).copied().collect()
    }

    pub fn last(&self) -> Option<f32> {
        self.points.back().copied()
    }

    /// 0 when empty.
    pub fn max(&self) -> f32 {
        self.iter().fold(0.0, f32::max)
    }

    /// The largest of the newest `n` points, 0 when empty: a minute chart scales to its own peak, so a spike
    /// an hour old cannot flatten it.
    pub fn last_n_max(&self, n: usize) -> f32 {
        self.points.iter().rev().take(n).fold(0.0, |a, &b| a.max(b))
    }
}

/// The top of a rate chart: the smallest 1, 2 or 5 × 10ⁿ at or above `max`, never below `floor`. A fixed set of steps
/// keeps the scale from jumping with every small change in traffic.
pub fn nice_ceiling(max: f64, floor: f64) -> f64 {
    if !max.is_finite() || max <= floor {
        return floor;
    }
    let base = 10f64.powi(max.log10().floor() as i32);
    [1.0, 2.0, 5.0, 10.0]
        .into_iter()
        .map(|m| m * base)
        .find(|&v| v >= max)
        .unwrap_or(10.0 * base)
}

/// What a sidebar card or a Performance panel shows for one device: the latest value, the minute as a chart with
/// its scale, and how a point of the chart reads in a tooltip. `chart` is `None` while the device has no data yet
/// (or none at all, as a machine without GPU counters): the card then shows "—", never an invented zero. The hour
/// is not built here: `reading` runs for every device on every frame, so the full series is made only by
/// [`Histories::hour`] for the panel that is open.
pub struct Reading {
    pub value: String,
    pub chart: Option<(Vec<f32>, f32)>,
    pub fmt: fn(f32) -> String,
}

static EMPTY: History = History { points: VecDeque::new() };

/// Every device's retained hour.
#[derive(Clone, Debug, Default)]
pub struct Histories {
    pub cpu: History,
    pub mem: History,
    /// Each disk's active time, by its number.
    pub disks: std::collections::HashMap<u32, History>,
    /// Bits per second, received + sent.
    pub net: History,
    pub gpu: History,
}

impl Histories {
    pub fn push(&mut self, s: &Snapshot) {
        self.cpu.push(s.cpu_total);
        if s.mem_total > 0 {
            self.mem.push((s.mem_used as f64 / s.mem_total as f64 * 100.0) as f32);
        }
        let d = &s.devices;
        for disk in &d.disks {
            self.disks.entry(disk.number).or_default().push(disk.active);
        }
        // a disk taken out leaves the list
        self.disks.retain(|n, _| d.disks.iter().any(|disk| disk.number == *n));
        if let (Some(rx), Some(tx)) = (d.net_rx_bps, d.net_tx_bps) {
            self.net.push(rx.saturating_add(tx).saturating_mul(8) as f32);
        }
        if let Some(v) = d.gpu {
            self.gpu.push(v);
        }
    }

    /// The device's history and how its rate charts scale: a fixed top for percent devices, and for the network
    /// the nice ceiling over the peak asked for (`peak` of the points being drawn, so each chart scales to what
    /// it shows: the minute's peak for `reading`, the hour's for `hour`).
    fn scaled(&self, device: Device, peak: impl Fn(&History) -> f32) -> (&History, fn(f32) -> String, f32) {
        fn percent(v: f32) -> String {
            format::percent(v)
        }
        fn bits(v: f32) -> String {
            format::bits(v as u64)
        }
        match device {
            Device::Cpu => (&self.cpu, percent, 100.0),
            Device::Memory => (&self.mem, percent, 100.0),
            Device::Gpu => (&self.gpu, percent, 100.0),
            // the disk's active time, as Task Manager charts it
            Device::Disk(n) => match self.disks.get(&n) {
                Some(h) => (h, percent, 100.0),
                None => (&EMPTY, percent, 100.0),
            },
            Device::Network => (&self.net, bits, nice_ceiling(peak(&self.net) as f64, NET_FLOOR) as f32),
        }
    }

    pub fn reading(&self, device: Device) -> Reading {
        let (h, fmt, top) = self.scaled(device, |h| h.last_n_max(POINTS));
        Reading {
            value: h.last().map_or_else(|| crate::text::NO_VALUE.into(), fmt),
            chart: h.last().is_some().then(|| (h.last_n(POINTS), top)),
            fmt,
        }
    }

    /// Every retained point with the hour's own scale, for a panel opened full width; `None` while the device has
    /// no data, as [`Histories::reading`]. Built on demand: copying the hour for every device on every frame
    /// would cost far more than the one open panel ever draws.
    pub fn hour(&self, device: Device) -> Option<(Vec<f32>, f32)> {
        let (h, _, top) = self.scaled(device, History::max);
        h.last().is_some().then(|| (h.iter().collect(), top))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_last_hour_oldest_first() {
        let mut h = History::default();
        for i in 0..RETAINED + 10 {
            h.push(i as f32);
        }
        assert_eq!(h.iter().count(), RETAINED);
        assert_eq!(h.iter().next(), Some(10.0));
        assert_eq!(h.iter().last(), Some((RETAINED + 9) as f32));
        assert_eq!(h.last(), Some((RETAINED + 9) as f32));
        assert_eq!(h.max(), (RETAINED + 9) as f32);
    }

    #[test]
    fn the_reading_charts_the_last_minute_and_the_hour_is_kept() {
        let mut hs = Histories::default();
        for i in 0..90 {
            hs.cpu.push(i as f32);
        }
        let r = hs.reading(Device::Cpu);
        let (minute, _) = r.chart.unwrap();
        assert_eq!(minute.len(), POINTS);
        assert_eq!(minute[0], 30.0);
        let (hour, _) = hs.hour(Device::Cpu).unwrap();
        assert_eq!(hour.len(), 90);
        assert_eq!(hour[0], 0.0);
    }

    #[test]
    fn a_spike_an_hour_ago_scales_the_hour_but_not_the_minute() {
        let mut hs = Histories::default();
        hs.net.push(200_000_000.0);
        for _ in 0..POINTS {
            hs.net.push(2_000_000.0);
        }
        // the minute's own peak is 2 Mbit/s, so its chart tops at 2e6; the hour saw 200 Mbit/s, so its
        // chart tops at 2e8 — each chart scales to the points it draws
        assert_eq!(hs.reading(Device::Network).chart.unwrap().1, 2_000_000.0);
        assert_eq!(hs.hour(Device::Network).unwrap().1, 200_000_000.0);
        assert!(hs.hour(Device::Gpu).is_none());
    }

    #[test]
    fn a_short_history_has_only_its_points() {
        let mut h = History::default();
        h.push(3.0);
        h.push(1.0);
        assert_eq!(h.iter().collect::<Vec<_>>(), vec![3.0, 1.0]);
        assert_eq!(h.max(), 3.0);
    }

    #[test]
    fn empty_history_has_no_points() {
        assert_eq!(History::default().iter().count(), 0);
        assert_eq!(History::default().max(), 0.0);
        assert_eq!(History::default().last(), None);
    }

    #[test]
    fn a_device_without_data_has_no_chart() {
        let h = Histories::default();
        let r = h.reading(Device::Gpu);
        assert!(r.chart.is_none());
        assert_eq!(r.value, crate::text::NO_VALUE);
    }

    #[test]
    fn rate_charts_scale_to_a_nice_ceiling() {
        let mut h = Histories::default();
        h.disks.entry(1).or_default().push(30.0);
        let r = h.reading(Device::Disk(1));
        assert_eq!((r.chart.unwrap().1, r.value.as_str()), (100.0, "30.0%"));
        assert!(h.reading(Device::Disk(7)).chart.is_none());
        h.net.push(10.0);
        assert_eq!(h.reading(Device::Network).chart.unwrap().1, NET_FLOOR as f32);
    }

    #[test]
    fn the_slide_eases_out_and_stops() {
        use std::time::Duration;
        assert_eq!(slide(Duration::ZERO), 1.0);
        assert!(slide(SLIDE / 2) < 0.5, "most of the way in the first half");
        assert_eq!(slide(SLIDE), 0.0);
        assert_eq!(slide(Duration::from_secs(5)), 0.0);
    }

    #[test]
    fn nice_steps() {
        assert_eq!(nice_ceiling(3.2e6, 1e6), 5e6);
        assert_eq!(nice_ceiling(5e6, 1e6), 5e6);
        assert_eq!(nice_ceiling(5.1e6, 1e6), 1e7);
        assert_eq!(nice_ceiling(1.1e7, 1e6), 2e7);
        assert_eq!(nice_ceiling(1.5e8, 1e6), 2e8);
    }

    #[test]
    fn all_zero_uses_the_floor() {
        assert_eq!(nice_ceiling(0.0, NET_FLOOR), NET_FLOOR);
        assert_eq!(nice_ceiling(f64::NAN, NET_FLOOR), NET_FLOOR);
        assert_eq!(nice_ceiling(-5.0, NET_FLOOR), NET_FLOOR);
        assert_eq!(nice_ceiling(f64::INFINITY, NET_FLOOR), NET_FLOOR);
    }
}
