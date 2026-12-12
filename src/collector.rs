//! The background collector: one thread that refreshes system data on a fixed interval and
//! publishes immutable snapshots. Nothing here runs on the UI thread, so a slow system call
//! (a hung process, a handle we cannot open) delays the next snapshot, never the window.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use futures::channel::mpsc;
use std::collections::HashMap;
use std::path::PathBuf;

use crate::snapshot::{ProcInfo, ProcKey, Snapshot};
use crate::win::{appinfo, netetw, pdh, sysproc};

pub const INTERVAL: Duration = Duration::from_secs(1);

/// Starts the collector thread. The channel holds at most a couple of snapshots: when the UI
/// falls behind, new snapshots are dropped rather than queued, so it always catches up to
/// fresh data instead of replaying stale ones. The thread ends when the receiver is dropped.
pub fn spawn() -> mpsc::Receiver<Arc<Snapshot>> {
    let (mut tx, rx) = mpsc::channel::<Arc<Snapshot>>(1);
    thread::Builder::new()
        .name("hypertask-collector".into())
        .spawn(move || {
            let mut state = Collector::new();
            loop {
                let started = Instant::now();
                // A panic inside one pass (a bug or an odd process) must not kill data collection.
                match catch_unwind(AssertUnwindSafe(|| state.collect())) {
                    Ok(snap) => match tx.try_send(Arc::new(snap)) {
                        Ok(()) => {}
                        Err(e) if e.is_full() => log::debug!("UI is behind, snapshot dropped"),
                        Err(_) => break, // the window is gone
                    },
                    Err(_) => {
                        log::error!("collection pass panicked; starting over with a fresh state");
                        state = Collector::new();
                    }
                }
                thread::sleep(INTERVAL.saturating_sub(started.elapsed()));
            }
        })
        .expect("spawn collector thread");
    rx
}

struct Collector {
    /// The previous pass's counters, for turning totals into rates. A process is matched by PID and creation time,
    /// so a reused PID starts from zero instead of inheriting another process's numbers.
    prev: HashMap<ProcKey, (u64, u64, u64)>,
    /// Executable paths, read once per process: opening a process is the slow part.
    paths: HashMap<ProcKey, Option<Arc<PathBuf>>>,
    /// Descriptions by program: many processes share one (a browser's dozens), and each is read once.
    descriptions: HashMap<Arc<PathBuf>, Option<Arc<str>>>,
    windir: PathBuf,
    prev_system: Option<(u64, u64, u64)>,
    last_refresh: Option<Instant>,
    buf: Vec<u64>,
    counters: Option<pdh::Counters>,
    /// The per-process network trace runs: only as administrator.
    net: bool,
}

impl Collector {
    fn new() -> Self {
        Self {
            prev: HashMap::new(),
            paths: HashMap::new(),
            descriptions: HashMap::new(),
            windir: std::env::var_os("WINDIR").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from),
            prev_system: None,
            last_refresh: None,
            buf: Vec::new(),
            counters: pdh::Counters::open(),
            net: crate::win::shell::is_elevated()
                && netetw::start()
                    .map_err(|e| log::warn!("per-process network traffic: {e}"))
                    .is_ok(),
        }
    }

    fn collect(&mut self) -> Snapshot {
        let started = Instant::now();
        let raw = match sysproc::processes(&mut self.buf) {
            Ok(r) => r,
            Err(e) => {
                log::warn!("reading the process list failed: {e}");
                Vec::new()
            }
        };
        let system = sysproc::system_times();
        let (mem_total, mem_avail) = sysproc::memory().unwrap_or_default();
        let devices = self.counters.as_mut().map(|c| c.sample()).unwrap_or_default();
        let commit = sysproc::commit_and_cache();
        let windows = appinfo::window_pids();
        let net = self.net.then(netetw::take);
        log::debug!("{}", device_summary(&devices));

        // I/O counters are totals; turn the difference since the previous pass into a rate.
        let now = Instant::now();
        let secs = self
            .last_refresh
            .map(|t| now.duration_since(t).as_secs_f64())
            .filter(|s| *s > 0.05);
        self.last_refresh = Some(now);

        // Kernel time includes idle time, so kernel + user is every core's wall time: a process's share of it is its
        // share of the whole machine, which is what the CPU column shows.
        let (busy, machine) = match (self.prev_system, system) {
            (Some((pi, pk, pu)), Some((i, k, u))) => {
                let machine = (k + u).saturating_sub(pk + pu);
                (machine.saturating_sub(i.saturating_sub(pi)), machine)
            }
            _ => (0, 0),
        };
        self.prev_system = system;
        let share = |ticks: u64| {
            if machine == 0 {
                0.0
            } else {
                (ticks as f64 / machine as f64 * 100.0).clamp(0.0, 100.0) as f32
            }
        };

        let mut prev = HashMap::with_capacity(raw.len());
        let mut threads = 0u32;
        let mut handles = 0u32;
        let mut procs = Vec::with_capacity(raw.len());
        for r in raw {
            let key = ProcKey {
                pid: r.pid,
                start_time: r.create_time,
            };
            threads = threads.saturating_add(r.threads);
            handles = handles.saturating_add(r.handles);
            let (cpu_ticks, read_bytes, write_bytes) = match self.prev.get(&key) {
                Some(&(c, rd, wr)) => (
                    r.cpu_time.saturating_sub(c),
                    r.read_bytes.saturating_sub(rd),
                    r.write_bytes.saturating_sub(wr),
                ),
                None => (0, 0, 0),
            };
            prev.insert(key, (r.cpu_time, r.read_bytes, r.write_bytes));
            let per_sec = |bytes: u64| secs.map_or(0, |s| (bytes as f64 / s) as u64);
            // Idle and System own no executable file.
            let exe = if r.pid <= 4 {
                None
            } else {
                self.paths
                    .entry(key)
                    .or_insert_with(|| sysproc::image_path(r.pid).map(Arc::new))
                    .clone()
            };
            let description = exe.as_ref().and_then(|e| {
                self.descriptions
                    .entry(e.clone())
                    .or_insert_with(|| appinfo::file_description(e).map(Arc::from))
                    .clone()
            });
            // Idle and System have no program file but are not services: Task Manager lists them as Windows'.
            let windows_component = appinfo::is_windows_component(exe.as_deref().map(|p| p.as_path()), &self.windir);
            procs.push(ProcInfo {
                pid: r.pid,
                parent: r.parent,
                name: r.name,
                description,
                has_window: windows.contains(&r.pid),
                // Only idle-priority processes can be in efficiency mode, and the few there are asked. Where Windows
                // can't tell (Windows 10), the idle priority efficiency mode sets is taken as the sign.
                efficiency: r.base_priority == 4
                    && r.pid > 4
                    && crate::win::process::in_efficiency_mode(r.pid).unwrap_or(true),
                windows_component,
                exe,
                start_time: r.create_time,
                // The idle process's "CPU" is the unused share of the machine; as in Task Manager's Processes tab it
                // is not shown as load (a red 95 % on it would read as a busy process).
                cpu: if r.pid == 0 { 0.0 } else { share(cpu_ticks) },
                memory: r.private_ws,
                gpu: devices.gpu_by_pid.get(&r.pid).copied().unwrap_or(0.0),
                net_bps: net.as_ref().map(|m| match (m.get(&r.pid), secs) {
                    (Some((sent, received)), Some(s)) => ((sent + received) as f64 * 8.0 / s) as u64,
                    _ => 0,
                }),
                io_bps: per_sec(read_bytes.saturating_add(write_bytes)),
                io_read_bps: per_sec(read_bytes),
                io_write_bps: per_sec(write_bytes),
                handles: r.handles,
                page_faults: r.page_faults,
                private_bytes: r.private_bytes,
                pagefile_bytes: r.pagefile_bytes,
                threads: r.threads,
            });
        }
        self.paths.retain(|k, _| prev.contains_key(k));
        // programs no process runs any more
        let live: std::collections::HashSet<&Arc<PathBuf>> = procs.iter().filter_map(|p| p.exe.as_ref()).collect();
        self.descriptions.retain(|k, _| live.contains(k));
        self.prev = prev;

        Snapshot {
            taken: now,
            procs,
            threads,
            handles,
            net_per_process: self.net,
            cpu_total: share(busy),
            mem_used: mem_total.saturating_sub(mem_avail),
            mem_total,
            devices,
            mem_committed: commit.map(|(c, l, _)| (c, l)),
            mem_cached: commit.map(|(_, _, cache)| cache),
            uptime_secs: sysproc::uptime_secs(),
            collect_ms: started.elapsed().as_millis().min(u32::MAX as u128) as u32,
        }
    }
}

/// One line of what the widened device counters read, for a debug log: the busiest core, each adapter's rates and
/// the graphics memory in use. Built only when debug logging is on (`log::debug!` evaluates its arguments lazily).
fn device_summary(d: &pdh::DeviceLoad) -> String {
    let busiest = d.cores.iter().max_by(|a, b| a.load.total_cmp(&b.load));
    let mut s = format!("{} cores", d.cores.len());
    if let Some(c) = busiest {
        s += &format!(", busiest {},{} at {:.0} %", c.group, c.index, c.load);
    }
    for n in &d.nics {
        s += &format!("; nic {} rx {} tx {} B/s", n.name, n.rx_bps, n.tx_bps);
    }
    for m in &d.gpu_memory {
        s += &format!("; gpu {} {} B dedicated, {} B shared", m.adapter, m.dedicated, m.shared);
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_device_summary_names_what_it_read() {
        use crate::win::pdh::{CoreLoad, DeviceLoad, GpuMemory, NicLoad};
        assert_eq!(device_summary(&DeviceLoad::default()), "0 cores");
        let d = DeviceLoad {
            cores: vec![CoreLoad { group: 0, index: 0, load: 3.0 }, CoreLoad { group: 0, index: 5, load: 80.0 }],
            nics: vec![NicLoad { name: "Wi-Fi".into(), rx_bps: 10, tx_bps: 2 }],
            gpu_memory: vec![GpuMemory { adapter: "luid_a".into(), dedicated: 7, shared: 1 }],
            ..Default::default()
        };
        assert_eq!(
            device_summary(&d),
            "2 cores, busiest 0,5 at 80 %; nic Wi-Fi rx 10 tx 2 B/s; gpu luid_a 7 B dedicated, 1 B shared"
        );
    }

    #[test]
    #[ignore = "diagnostic: prints live data"]
    fn print_live_sample() {
        let mut c = Collector::new();
        c.collect();
        std::thread::sleep(Duration::from_millis(1500));
        let s = c.collect();
        let mut by_cpu: Vec<_> = s.procs.iter().collect();
        by_cpu.sort_by(|a, b| b.cpu.partial_cmp(&a.cpu).unwrap());
        for p in by_cpu.iter().take(5) {
            println!(
                "cpu {:>6.2} mem {:>12} pid {:>6} {} exe={:?}",
                p.cpu, p.memory, p.pid, p.name, p.exe
            );
        }
        let with_exe = s.procs.iter().filter(|p| p.exe.is_some()).count();
        println!(
            "total {} with exe {} cpu_total {}",
            s.procs.len(),
            with_exe,
            s.cpu_total
        );
        for _ in 0..3 {
            std::thread::sleep(Duration::from_secs(1));
            let s = c.collect();
            let sum: f32 = s.procs.iter().filter(|p| p.pid != 0).map(|p| p.cpu).sum();
            println!("sum procs {sum:.2} total {:.2}", s.cpu_total);
        }
        for p in s
            .procs
            .iter()
            .filter(|p| p.name == "bash.exe" || p.name == "AnyDesk.exe")
            .take(3)
        {
            println!("check pid {} mem {} exe {:?}", p.pid, p.memory, p.exe);
        }
    }
}
