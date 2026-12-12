//! Every string the interface shows, in one place. Each goes through `t!` (see `i18n.rs`); the keys are English and
//! are listed in `i18n_en.rs` and `locales/_source.json` (a test checks the three agree).

use crate::i18n::{fill, t};
use crate::win::process::Priority;

pub fn app_name() -> &'static str {
    "HyperTask"
}

// Pages
pub fn tab_processes() -> &'static str {
    t!("Processes")
}
pub fn tab_performance() -> &'static str {
    t!("Performance")
}
pub fn tab_startup() -> &'static str {
    t!("Startup apps")
}
pub fn tab_services() -> &'static str {
    t!("Services")
}

pub fn not_built_yet(page: &str) -> String {
    fill(t!("The {page} page isn't built yet"), &[("page", page)])
}

// Sidebar cards
pub fn card_cpu() -> &'static str {
    t!("CPU")
}
pub fn card_memory() -> &'static str {
    t!("Memory")
}
pub fn card_network() -> &'static str {
    t!("Network")
}
pub fn card_gpu() -> &'static str {
    t!("GPU")
}

// Performance page
pub fn no_data() -> &'static str {
    t!("No data")
}
pub fn cpu_frequency() -> &'static str {
    t!("Speed")
}
pub fn uptime() -> &'static str {
    t!("Up time")
}
pub fn mem_in_use() -> &'static str {
    t!("In use")
}
pub fn mem_available() -> &'static str {
    t!("Available")
}
pub fn mem_committed() -> &'static str {
    t!("Committed")
}
pub fn mem_cached() -> &'static str {
    t!("Cached")
}
pub fn base_speed() -> &'static str {
    t!("Base speed")
}
pub fn sockets() -> &'static str {
    t!("Sockets")
}
pub fn cores() -> &'static str {
    t!("Cores")
}
pub fn logical_processors() -> &'static str {
    t!("Logical processors")
}
pub fn virtualization() -> &'static str {
    t!("Virtualization")
}
pub fn enabled() -> &'static str {
    t!("Enabled")
}
pub fn disabled() -> &'static str {
    t!("Disabled")
}
pub fn l1_cache() -> &'static str {
    t!("L1 cache")
}
pub fn l2_cache() -> &'static str {
    t!("L2 cache")
}
pub fn l3_cache() -> &'static str {
    t!("L3 cache")
}
pub fn slots_used() -> &'static str {
    t!("Slots used")
}
pub fn form_factor() -> &'static str {
    t!("Form factor")
}
pub fn dedicated_gpu_memory() -> &'static str {
    t!("Dedicated GPU memory")
}
pub fn shared_gpu_memory() -> &'static str {
    t!("Shared GPU memory")
}
pub fn driver_version() -> &'static str {
    t!("Driver version")
}
pub fn connection_type() -> &'static str {
    t!("Connection type")
}
pub fn link_speed() -> &'static str {
    t!("Link speed")
}
pub fn system_disk() -> &'static str {
    t!("System disk")
}
pub fn capacity() -> &'static str {
    t!("Capacity")
}
pub fn disk_type() -> &'static str {
    t!("Type")
}
pub fn read_speed() -> &'static str {
    t!("Read speed")
}
pub fn write_speed() -> &'static str {
    t!("Write speed")
}
pub fn response_time() -> &'static str {
    t!("Average response time")
}
pub fn yes() -> &'static str {
    t!("Yes")
}
pub fn no() -> &'static str {
    t!("No")
}
/// "1.4 ms", and "0.04 ms" below one: a fast disk answers in hundredths of a millisecond, and "0.0" would hide it.
pub fn milliseconds(ms: f32) -> String {
    let v = crate::format::decimal(if ms < 1.0 { format!("{ms:.2}") } else { format!("{ms:.1}") });
    fill(t!("{n} ms"), &[("n", &v)])
}
/// "Disk 1 (C: D:)": Windows' number for a disk and the drive letters on it.
pub fn disk_label(n: u32, letters: &[char]) -> String {
    let base = fill(t!("Disk {n}"), &[("n", &n.to_string())]);
    if letters.is_empty() {
        return base;
    }
    let l: Vec<String> = letters.iter().map(|c| format!("{c}:")).collect();
    format!("{base} ({})", l.join(" "))
}
pub fn adapter() -> &'static str {
    t!("Adapter")
}
pub fn ipv4_address() -> &'static str {
    t!("IPv4 address")
}
pub fn ipv6_address() -> &'static str {
    t!("IPv6 address")
}
/// Memory speed: "3200 MT/s".
pub fn mega_transfers(n: u32) -> String {
    fill(t!("{n} MT/s"), &[("n", &n.to_string())])
}
/// "2 of 4" (slots).
pub fn of(used: u32, total: u32) -> String {
    fill(t!("{used} of {total}"), &[("used", &used.to_string()), ("total", &total.to_string())])
}
pub fn disk_active_time() -> &'static str {
    t!("Active time")
}
pub fn net_received() -> &'static str {
    t!("Received")
}
pub fn net_sent() -> &'static str {
    t!("Sent")
}

pub fn detail(label: &str, value: &str) -> String {
    format!("{label}: {value}")
}

/// A chart point's age in the tooltip: "−12 s".
pub fn seconds_ago(n: usize) -> String {
    fill(t!("−{n} s"), &[("n", &n.to_string())])
}

// Elevation
pub fn run_as_admin() -> &'static str {
    t!("Run as administrator")
}
pub fn admin() -> &'static str {
    t!("Administrator")
}
pub fn elevation_cancelled() -> &'static str {
    t!("Running as administrator was cancelled")
}

// Status line
pub fn collecting() -> &'static str {
    t!("Collecting data…")
}

pub fn processes_count(n: usize) -> String {
    fill(t!("Processes: {n}"), &[("n", &n.to_string())])
}

pub fn threads_count(value: &str) -> String {
    fill(t!("Threads: {n}"), &[("n", value)])
}

pub fn handles_count(value: &str) -> String {
    fill(t!("Handles: {n}"), &[("n", value)])
}

// Status bar and rail
pub fn paused() -> &'static str {
    t!("Paused")
}
pub fn standard() -> &'static str {
    t!("Standard")
}
pub fn collapse_rail() -> &'static str {
    t!("Collapse the sidebar")
}
pub fn expand_rail() -> &'static str {
    t!("Expand the sidebar")
}

/// The add-on's own cost, shown so its frugality can be checked at a glance.
pub fn own_usage(cpu: &str, memory: &str) -> String {
    fill(t!("HyperTask: {cpu} CPU, {memory}"), &[("cpu", cpu), ("memory", memory)])
}

pub fn stale_data(secs: u64) -> String {
    fill(t!("No new data for {n} s: the system is responding slowly"), &[("n", &secs.to_string())])
}

pub fn collect_time(ms: u32) -> String {
    fill(t!("collected in {n} ms"), &[("n", &ms.to_string())])
}

// Processes table
pub fn col_name() -> &'static str {
    t!("Name")
}
pub fn col_pid() -> &'static str {
    "PID"
}
pub fn col_cpu() -> &'static str {
    t!("CPU")
}
pub fn col_memory() -> &'static str {
    t!("Memory")
}
pub fn col_io() -> &'static str {
    t!("I/O")
}
/// The I/O column's header tooltip: the counters Windows keeps per process are not disk-only.
pub fn col_io_tooltip() -> &'static str {
    t!("Reads and writes per second through files, devices and pipes: not only the disk")
}
pub fn col_gpu() -> &'static str {
    t!("GPU")
}
/// The Network header's tooltip while per-process traffic can't be counted.
pub fn col_network_tooltip() -> &'static str {
    t!("Network traffic per process needs administrator rights: use Run as administrator at the bottom of the sidebar. The total above is the whole machine's.")
}
pub fn col_network() -> &'static str {
    t!("Network")
}
/// A value the add-on does not collect (yet): shown honestly instead of an invented number.
pub const NO_VALUE: &str = "—";

// Processes toolbar and menus
pub fn search_placeholder() -> &'static str {
    t!("Search by name or PID")
}
pub fn mode_list() -> &'static str {
    t!("List")
}
pub fn mode_tree() -> &'static str {
    t!("Tree")
}
pub fn mode_types() -> &'static str {
    t!("By type")
}

/// A section's heading in the By type view, with the number of processes in it.
pub fn section(kind: crate::procs::model::Kind, n: usize) -> String {
    use crate::procs::model::Kind;
    let label = match kind {
        Kind::App => t!("Apps ({n})"),
        Kind::Background => t!("Background processes ({n})"),
        Kind::Windows => t!("Windows processes ({n})"),
    };
    fill(label, &[("n", &n.to_string())])
}
pub fn open_location() -> &'static str {
    t!("Location")
}
pub fn open_file_location() -> &'static str {
    t!("Open file location")
}
pub fn end_tree() -> &'static str {
    t!("End tree")
}
pub fn end_process_tree() -> &'static str {
    t!("End process tree")
}
pub fn end_task() -> &'static str {
    t!("End task")
}
pub fn end_app() -> &'static str {
    t!("End all of the app's processes")
}

pub fn efficiency_mode() -> &'static str {
    t!("Efficiency mode")
}
pub fn search_online() -> &'static str {
    t!("Search online")
}
pub fn properties() -> &'static str {
    t!("Properties")
}

pub fn efficiency_failed(name: &str, why: &str) -> String {
    fill(t!("Could not change efficiency mode of “{name}”: {why}."), &[("name", name), ("why", why)])
}

pub fn priority() -> &'static str {
    t!("Priority")
}
/// The names Task Manager gives the priority classes.
pub fn priority_name(p: Priority) -> &'static str {
    match p {
        Priority::Idle => t!("Low"),
        Priority::BelowNormal => t!("Below normal"),
        Priority::Normal => t!("Normal"),
        Priority::AboveNormal => t!("Above normal"),
        Priority::High => t!("High"),
    }
}
pub fn priority_failed(name: &str, why: &str) -> String {
    fill(t!("Could not change the priority of “{name}”: {why}."), &[("name", name), ("why", why)])
}
pub fn priority_set(n: usize) -> String {
    fill(t!("Priority changed: {n}"), &[("n", &n.to_string())])
}
pub fn n_selected(n: usize) -> String {
    fill(t!("{n} selected"), &[("n", &n.to_string())])
}
pub fn end_selected() -> &'static str {
    t!("End selected tasks")
}
pub fn confirm_end_selected(rows: usize, processes: usize) -> String {
    fill(
        t!("End the {rows} selected rows ({n} processes in all)?"),
        &[("rows", &rows.to_string()), ("n", &processes.to_string())],
    )
}
pub fn confirm_end_selected_trees(rows: usize, processes: usize) -> String {
    fill(
        t!("End the {rows} selected rows and their child processes ({n} in all)?"),
        &[("rows", &rows.to_string()), ("n", &processes.to_string())],
    )
}
/// Appended to a batch's result when Windows' own processes (or HyperTask itself) were in it.
pub fn left_alone(n: usize) -> String {
    fill(t!("{n} protected processes were left alone."), &[("n", &n.to_string())])
}

pub fn col_description() -> &'static str {
    t!("Description")
}
pub fn col_status() -> &'static str {
    t!("Status")
}
pub fn col_group() -> &'static str {
    t!("Group")
}
pub fn search_services() -> &'static str {
    t!("Search by name, description or PID")
}
pub fn service_running() -> &'static str {
    t!("Running")
}
pub fn service_starting() -> &'static str {
    t!("Starting")
}
pub fn service_stopping() -> &'static str {
    t!("Stopping")
}
pub fn service_paused() -> &'static str {
    t!("Paused")
}
pub fn service_stopped() -> &'static str {
    t!("Stopped")
}
pub fn service_start() -> &'static str {
    t!("Start")
}
pub fn service_stop() -> &'static str {
    t!("Stop")
}
pub fn service_restart() -> &'static str {
    t!("Restart")
}
pub fn open_services() -> &'static str {
    t!("Open Services")
}
pub fn service_failed(name: &str, why: &str) -> String {
    fill(t!("Could not change “{name}”: {why}."), &[("name", name), ("why", why)])
}
pub fn service_did_not_stop() -> &'static str {
    t!("the service did not stop within 30 seconds")
}

// Ending processes
pub fn end() -> &'static str {
    t!("End")
}
pub fn cancel() -> &'static str {
    t!("Cancel")
}
pub fn unsaved_data_lost() -> &'static str {
    t!("Unsaved data in these programs will be lost.")
}
pub fn already_ended_all() -> &'static str {
    t!("The processes have already ended")
}
/// Appended to a message after a space.
pub fn restart_as_admin_hint() -> &'static str {
    t!("Restart HyperTask as administrator (the button at the bottom of the sidebar).")
}

pub fn already_ended(name: &str) -> String {
    fill(t!("“{name}” has already ended"), &[("name", name)])
}

pub fn confirm_end_process(name: &str, pid: u32) -> String {
    fill(t!("End “{name}” (PID {pid})?"), &[("name", name), ("pid", &pid.to_string())])
}

pub fn confirm_end_app(name: &str, count: usize) -> String {
    fill(t!("End all {n} processes of “{name}”?"), &[("name", name), ("n", &count.to_string())])
}

pub fn confirm_end_tree(name: &str, count: usize) -> String {
    fill(
        t!("End “{name}” and its child processes ({n} in all)?"),
        &[("name", name), ("n", &count.to_string())],
    )
}

pub fn ended_count(n: usize) -> String {
    fill(t!("Processes ended: {n}"), &[("n", &n.to_string())])
}

pub fn pid_label(pid: u32) -> String {
    format!("PID {pid}")
}

pub fn could_not_end(name: &str, why: &str) -> String {
    fill(t!("Could not end “{name}”: {why}."), &[("name", name), ("why", why)])
}

/// Appended to a message after a space.
pub fn still_running(n: usize) -> String {
    fill(t!("Still running: {n}."), &[("n", &n.to_string())])
}

/// Appended to a message after a space.
pub fn ended_too(n: usize) -> String {
    fill(t!("Ended: {n}."), &[("n", &n.to_string())])
}

pub fn path_hidden(name: &str) -> String {
    fill(
        t!("The path of “{name}” is hidden: Windows doesn't let it be read without administrator rights"),
        &[("name", name)],
    )
}

pub fn explorer_failed(err: &str) -> String {
    fill(t!("Could not open Explorer: {err}"), &[("err", err)])
}

// Why a process could not be ended
pub fn kill_gone() -> &'static str {
    t!("the process has already ended")
}
pub fn kill_reused() -> &'static str {
    t!("the process has already ended and its PID belongs to another process now")
}
pub fn kill_access_denied() -> &'static str {
    t!("access denied: it needs administrator rights")
}
pub fn kill_protected() -> &'static str {
    t!("a system process: ending it would stop Windows")
}

// Units
pub fn unit_b() -> &'static str {
    t!("B")
}
pub fn unit_kb() -> &'static str {
    t!("KB")
}
pub fn unit_mb() -> &'static str {
    t!("MB")
}
pub fn unit_gb() -> &'static str {
    t!("GB")
}
pub fn unit_kbps() -> &'static str {
    t!("Kbps")
}
pub fn unit_mbps() -> &'static str {
    t!("Mbps")
}
pub fn unit_gbps() -> &'static str {
    t!("Gbps")
}
pub fn unit_ghz() -> &'static str {
    t!("GHz")
}
/// Appended to a size unit for a rate: "MB" + "/s".
pub fn per_second() -> &'static str {
    t!("/s")
}

// Now strip
pub fn tile_disk() -> &'static str {
    t!("Disk")
}
/// A tile's line for the network: "↓ 1.2 Mbps  ↑ 80 Kbps".
pub fn tile_net(rx: &str, tx: &str) -> String {
    fill(t!("↓ {rx}  ↑ {tx}"), &[("rx", rx), ("tx", tx)])
}
pub fn tile_gpu_memory(used: &str) -> String {
    fill(t!("{used} graphics memory"), &[("used", used)])
}
pub fn tile_sort_tip(name: &str) -> String {
    fill(t!("Sort the table by {name}"), &[("name", name)])
}
pub fn tile_open_tip(name: &str) -> String {
    fill(t!("Open {name} in Performance"), &[("name", name)])
}

// Row order
pub fn sorting_live() -> &'static str {
    t!("Sorting live")
}
pub fn sorting_held() -> &'static str {
    t!("Sorting held")
}
pub fn sorting_held_tip() -> &'static str {
    t!("The rows keep their places while the pointer is busy on them. They move when it rests.")
}

// Inspector
pub fn details() -> &'static str {
    t!("Details")
}
pub fn close_details() -> &'static str {
    t!("Close details")
}
pub fn resize_tip() -> &'static str {
    t!("Drag to resize. Double-click for the usual width.")
}
pub fn this_pc() -> &'static str {
    t!("This PC")
}
pub fn section_identity() -> &'static str {
    t!("Identity")
}
pub fn section_resources() -> &'static str {
    t!("Resources")
}
pub fn section_members() -> &'static str {
    t!("Members")
}
pub fn section_totals() -> &'static str {
    t!("Totals")
}
pub fn field_path() -> &'static str {
    t!("Path")
}
pub fn field_command_line() -> &'static str {
    t!("Command line")
}
pub fn field_owner() -> &'static str {
    t!("Owner")
}
pub fn field_parent() -> &'static str {
    t!("Parent")
}
pub fn field_handles() -> &'static str {
    t!("Handles")
}
pub fn field_threads() -> &'static str {
    t!("Threads")
}
pub fn field_page_faults() -> &'static str {
    t!("Page faults")
}
pub fn field_private_bytes() -> &'static str {
    t!("Private bytes")
}
pub fn field_page_file() -> &'static str {
    t!("Page file")
}
pub fn field_read() -> &'static str {
    t!("Read")
}
pub fn field_write() -> &'static str {
    t!("Write")
}
pub fn reading() -> &'static str {
    t!("Reading…")
}
pub fn not_available() -> &'static str {
    t!("Not available")
}
/// A process by name and PID: "chrome.exe (PID 1234)".
pub fn parent_alive(name: &str, pid: u32) -> String {
    fill(t!("{name} (PID {pid})"), &[("name", name), ("pid", &pid.to_string())])
}
pub fn parent_ended(pid: u32) -> String {
    fill(t!("PID {pid} (ended)"), &[("pid", &pid.to_string())])
}
pub fn n_processes(n: usize) -> String {
    fill(t!("{n} processes"), &[("n", &n.to_string())])
}
pub fn more_members(n: usize) -> String {
    fill(t!("and {n} more"), &[("n", &n.to_string())])
}
pub fn copy_details() -> &'static str {
    t!("Copy details")
}
pub fn copy_specs() -> &'static str {
    t!("Copy specs")
}
pub fn copied() -> &'static str {
    t!("Copied to the clipboard")
}

// Command palette
pub fn palette_placeholder() -> &'static str {
    t!("Search commands, processes and services")
}
pub fn nothing_matches(query: &str) -> String {
    fill(t!("Nothing matches “{query}”"), &[("query", query)])
}
pub fn palette_hint() -> &'static str {
    t!("↑ ↓ choose · Enter run · Tab actions · Esc close")
}
pub fn tag_page() -> &'static str {
    t!("Page")
}
pub fn tag_action() -> &'static str {
    t!("Action")
}
pub fn tag_process() -> &'static str {
    t!("Process")
}
pub fn tag_service() -> &'static str {
    t!("Service")
}
pub fn show_in_processes() -> &'static str {
    t!("Show in Processes")
}
pub fn show_in_services() -> &'static str {
    t!("Show in Services")
}
pub fn pause_numbers() -> &'static str {
    t!("Pause the numbers")
}
pub fn resume_numbers() -> &'static str {
    t!("Let the numbers move again")
}
pub fn show_details() -> &'static str {
    t!("Show details")
}
pub fn hide_details() -> &'static str {
    t!("Hide details")
}
pub fn search_this_page() -> &'static str {
    t!("Search this page")
}
pub fn hold_ctrl() -> &'static str {
    t!("Hold Ctrl")
}
pub fn gone_from_list(name: &str) -> String {
    fill(t!("“{name}” is no longer in the list"), &[("name", name)])
}

// Empty, loading and failed lists
pub fn no_processes_match(query: &str) -> String {
    fill(t!("No processes match “{query}”"), &[("query", query)])
}
pub fn no_services_match(query: &str) -> String {
    fill(t!("No services match “{query}”"), &[("query", query)])
}
pub fn clear_search() -> &'static str {
    t!("Clear search")
}
pub fn no_services() -> &'static str {
    t!("No services found")
}
pub fn try_again() -> &'static str {
    t!("Try again")
}
pub fn services_unreadable(why: &str) -> String {
    fill(t!("Could not read the services: {why}"), &[("why", why)])
}
pub fn services_slow() -> &'static str {
    t!("The service list is slow to answer")
}
pub fn not_answered_yet() -> &'static str {
    t!("Windows has not answered yet")
}

// Optional columns of the process table
pub fn col_threads() -> &'static str {
    t!("Threads")
}
pub fn col_handles() -> &'static str {
    t!("Handles")
}
pub fn col_commit() -> &'static str {
    t!("Commit")
}
pub fn col_page_file() -> &'static str {
    t!("Page file")
}
pub fn col_page_faults() -> &'static str {
    t!("Page faults")
}
pub fn col_disk_read() -> &'static str {
    t!("Disk read")
}
pub fn col_disk_write() -> &'static str {
    t!("Disk write")
}
pub fn columns_button() -> &'static str {
    t!("Columns")
}
pub fn reset_columns() -> &'static str {
    t!("Reset columns")
}
