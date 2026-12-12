# HyperTask

A task manager for Windows, written in Rust with GPUI (gpui-kit 0.9). The one hard rule: the window never hangs.

It is built as a rustyfiles add-on and looks like rustyfiles: its own title bar, a navigation rail, a status bar
and the same palette.

## Look

The colours come from rustyfiles, not from a theme of HyperTask's own. HyperTask reads rustyfiles' `settings.toml`
(`theme`, `accent_color`, `backdrop`, `theme_folder`) and the chosen theme folder's `theme.toml`, read-only, and
follows changes within about 2 s. The Windows accent colour is used unless rustyfiles sets its own. A broken file keeps
the previous look. On Windows 10 there is no Mica, so the window is opaque.

rustyfiles also passes `--theme` (its `theme` setting: `system`, `light`, `dark` or `black`) when it starts the
add-on. It colours the first frame and stands in while `settings.toml` can't be found, as with a portable copy that
keeps its settings elsewhere; when the file is there, the file wins, so later changes in rustyfiles still show.

The settings are found in `%APPDATA%\rustyfiles`. Set `RUSTYFILES_CONFIG_DIR` to point HyperTask (and a rustyfiles
test copy) at another folder, so trying a theme never touches the real settings.

## Motion

The charts flow: the line moves left at one step a second on a clock of its own and the newest point comes in at the
right edge just as the next one is due (so a chart shows the value of the second before; the number beside it is
the newest). Where the line is depends only on the time, not on how many frames were drawn, and a stalled collector
leaves it at its end. Each chart's curve is built into triangles once per sample and kept; a frame only moves the
kept triangles sideways. `src/motion` has the springs, easing curves and the clock (a step is at most 50 ms after a
stall) the other motions of the interface will use; every function there returns the end state at once with
animations off.

Four chart modes say how often a flowing chart is drawn: Smooth (every frame the display makes), Balanced (60 a
second, the default), Power saving (only when the line has moved a whole pixel) and Off (once per sample). rustyfiles'
Settings > Appearance > Animations (off, or "system" with Windows' animation effects off) forces Off. Until
HyperTask's own Settings page has the choice, `HYPERTASK_CHART_MODE=smooth|balanced|power|off` picks the mode. A
paused window (see the collector) holds its charts exactly where they are. Nothing is drawn while the window is
minimized or hidden.

Measured on the release build, Processes tab, window not in the foreground, 16 logical cores, 30 s after a 12 s
warm-up, one core = 100 %: Off 1.6 %, Power saving 1.9 %, Balanced 8.9 %, Smooth 33 %; the earlier 33 ms glide, which
moved the charts for a quarter of each second, 3.3 %; minimized 0.2 %. A debug build costs about the same, so the
time is GPUI's cost of drawing a window, not the chart code.

Those figures were taken while the sidebar still had five flowing device cards. The cards are gone and the Now strip
of the Processes tab (below) has five flowing tiles again; frames are asked for only on a page that has a chart (the
Processes tab with its strip open, and Performance), so Services and the rest draw nothing while idle. Release build,
Processes tab with the strip open, the table by type and by name, window not in front, 16 logical cores, 30 s after a
15 s warm-up, one core = 100 %: Balanced 10.3 %, Off 2.0 %; with the strip hidden 2.0 % in every mode. With the table
as a list sorted by CPU, where the rows reorder and slide a few times a second: Balanced 13.2 %, Off 7.4 %. The five
tiles cost about what the five cards did (the renderer rasterises each chart's two paths again every frame), so
Balanced is still over the 6 % that five flowing charts were to cost, and only a window with nothing moving meets the
idle budget.

## Window, keyboard and what is kept

The rail on the left has one entry per page, with its icon, name and Ctrl+number; it is 176 px wide, or 52 px with
icons only (the button at its top; the choice is kept). A window under 900 px wide collapses it on its own and one
under 720 px turns it into a bar along the bottom. Every entry takes the keyboard (Tab, then Enter or Space). The
window can't be made smaller than 520 x 420.

The status bar (24 px) has the process, thread and handle counts and the up time on the left; on the right, "Paused"
while Ctrl is held, the age of the numbers when they are stale, what a collection pass costs and what HyperTask itself
uses, and the permission it runs with ("Standard" restarts it as administrator when clicked).

| Keys | Does |
|---|---|
| Ctrl+1 to Ctrl+9 | the page in rail order (a number with no page yet does nothing) |
| Ctrl+Tab, Ctrl+Shift+Tab | the next and the previous page, wrapping around |
| Ctrl+F, / | the page's search box (a "/" typed in a text field stays a "/") |
| Ctrl+K | the command palette (below) |
| Esc | one layer off: the search text, then the search box's hold on the keyboard, then the selection (on Performance, the open panel) |
| Delete | ends the selected process (never while a text field has the keyboard) |
| hold Ctrl | pauses the numbers while Ctrl is down, after 0.3 s so that a shortcut doesn't flicker them; the charts stand still too, and what comes meanwhile is kept in the history |

Ctrl+N (Run new task) comes with the tray step.

The command palette (Ctrl+K, `src/palette`) is one box that finds a page, a process, a service or an action by a few
letters: a prefix beats a word start, which beats letters inside a word, which beats letters in order with gaps, and a
PID typed in full goes first. Up and Down choose, Enter carries it out, Esc closes it. Tab on a process or a service
lists what can be done with it (show it in its list, End task, End process tree, Location, Efficiency mode, Search
online; Start, Stop, Restart), and each of these is the action the button or the key already has: choosing one selects
that very process in the table (the search cleared, its group opened) and runs the table's own action, so End still
asks first. A process is known by its PID and start time, so a result for one that has ended since finds nothing to
act on, whatever new process got its PID. It searches what is in memory (the commands, the latest snapshot and the
services read last, so the services are there once the Services tab has been opened) and never waits on the system.
`src/registry.rs` is the list of the window's actions that the palette reads and the rail's tooltips take their keys
from; a page added later adds its commands there. It comes in over 160 ms (at once with Animations off). Not built
yet: Settings, Startup, History and the other pages' items, Run new task, Export CSV and the other actions of the later
steps, the shortcut sheet on "?", the first-run tips.

What is kept for the next start is in `%LOCALAPPDATA%\HyperTask\state.json` (next to rustyfiles' settings, as
`hypertask-state.json`, when `RUSTYFILES_CONFIG_DIR` is set): the window's place and size (a place no longer on any
screen is dropped), the page, the rail, the Processes view mode, sort and columns. It is written a moment after a change,
on a thread of its own, and a missing or damaged file means the defaults.

## Empty, loading and failed lists

A list says what is going on instead of showing a bare table or one grey word (`src/empty.rs`, `src/skeleton.rs`).
Which of these a page shows is one pure function of facts about it (`empty::layout`), tested without a window:

- Waiting for the first data: nothing for the first 150 ms, so that a read that answers at once never flashes grey
  blocks, then a skeleton of rows with a faint sheen that crosses them every 1.4 s (still with Animations off), and the
  Performance panels get a block where the chart will be. After 10 s with nothing the skeleton stops (it is the one
  thing that draws frames while it waits) and the page says "Windows has not answered yet".
- A search that matches nothing: "No processes match ..." or "No services match ...", with a Clear search button.
- A source that fails: the Services list keeps its old rows with a strip above them that says why and has Try again, or,
  when it has none yet, shows the reason and Try again alone. A service read that has not answered in 8 s says it is
  slow; the page then goes on waiting for that one read (a hung call is never joined by a second), and recovers by
  itself when it answers. A failure belongs to its own page: Processes and Performance go on.
- A device with no counters (a machine without GPU counters) shows "No data" with an icon, and a page that is not
  built yet shows its icon and a line.

## Language

The texts are in rustyfiles' format, so its maintainer's translation tools work on them: `t!("key")` in `src/text.rs`,
English in `src/i18n_en.rs`, every key with its FNV-1a id in `locales/_source.json`, and one `locales/<code>.json`
(`{"<id>": "text"}`) per language. The keys are English for now; Turkish keys and the other languages are the
maintainer's (gelenmedya/rustyfiles#1156). `locales/ru-RU.json` is there already.

rustyfiles starts the add-on with `--lang <code>`, its own language setting (`system`, `tr`, `en`, `ru-RU`, ...).
Without it, Windows' display language is used. A missing text falls back to English.

## How it stays responsive

- **The collector** (`src/collector.rs`) is a thread of its own. Once a second it reads every process with one
  `NtQuerySystemInformation(SystemProcessInformation)` call (`src/win/sysproc.rs`) and publishes an immutable
  `Snapshot`. That call needs no handle to any process, so services and elevated programs still show their CPU and
  memory; only the executable path needs `OpenProcess`, and it is read once per process. While the window is minimized or hidden and nothing needs the numbers in the background, it stops collecting and only looks once a second whether the window is back; the first pass after that is read and dropped, so the load shown is a real second's, not an average over the sleep. The channel holds a single snapshot; when the UI falls behind, new snapshots are dropped
  instead of queued, so the UI always catches up to fresh data.
- **The UI only draws snapshots.** It never queries the system while rendering.
- **Blocking calls** (ending processes, opening Explorer, the UAC prompt) each run on a short-lived thread
  (`src/blocking.rs`), and the UI awaits the result. A call that hangs ties up only its own thread.
- **Icons** load on their own worker (`src/icons.rs`). A slow file holds up only the icon queue.
- **Stalls are shown, not hidden.** The status bar shows how long each collection pass takes. When data is more than
  3 s old it says so.

## One window

A second start brings the running window forward (restoring it if minimized) and exits, so rustyfiles' Dock can
start the add-on again and again. The first instance owns a named pipe, `\\.\pipe\rustyfiles-hypertask-<user SID>`,
that only the same user and SYSTEM can open and no remote client can reach; its medium integrity label lets an
unelevated start reach an instance running as administrator. If the pipe can't be set up, a window opens anyway.
"Run as administrator" passes the language and theme on and starts the new instance with `--after <pid>`, so it
waits for the old window to close instead of handing the start back to it.

## Processes tab

- Table with icon, name, PID, CPU, memory (private working set), I/O, GPU (the process's busiest engine) and network columns; click a column header to
  sort. I/O counts reads and writes through files, devices and pipes, not only the disk (its header tooltip says so);
  disk-only counters need administrator rights and are not read yet.
- A busy cell is filled, as in Windows 11's Task Manager: pale yellow for a little load, deepening through orange
  towards red (full at CPU 25 %, memory 15 % of RAM, I/O 20 MB/s). The number keeps the text colour. The CPU, memory
  and I/O headers carry the machine's total above the name.
- Search by name or PID prefix.
- The Columns button in the toolbar lists the columns with a tick on those shown: the seven Task Manager has (Name,
  PID, CPU, Memory, I/O, GPU, Network) and eight optional ones from the snapshot (Threads, Handles, Commit, Page file,
  Page faults, Disk read, Disk write, Priority; a program's row adds its processes up, and Priority shows "—" where they
  differ). A column turned on comes last, and a header dragged to another place moves it; the name stays first. Reset
  columns gives the seven back. The set and its order are kept (`procs/columns.rs`; a file with names it doesn't know,
  or none at all, falls back, so an older or newer file never breaks the table). A sort by a column that is turned off
  goes back to the name, so the arrow in the header always says how the rows are ordered. Every column sorts.
- The Now strip above the table: CPU, memory, disk, network and GPU as five tiles, each with its figure, a line of what
  it means (the processor's speed, memory used of the total, ...), its last minute flowing behind the text and the top
  of its scale in the corner. A click sorts the table by the tile's column (the disk by I/O); a second click, or the
  arrow in the tile's corner, opens the device on the Performance tab. A tile with a load of 80 % or more for 3 s turns
  amber, with a dot beside the figure, and goes back under 77 %. The strip folds away (a spring, 160 ms) when fewer
  than ten table rows would fit under it. Until Settings has the choice, `HYPERTASK_NOW_STRIP=auto|always|hidden` picks
  how it is shown. The strip's charts flow in the same mode as the Performance ones.
- Beside the CPU and memory figures of every row (and of each program's row, its processes added up) a small chart of
  the last 30 seconds, from the snapshots the table has seen. The memory one starts at the half minute's lowest, so a
  slow climb shows as a slope. They change once a second and do not flow. `HYPERTASK_SPARKLINES=off` hides them.
- Views: **By type** (the default, as Windows 11's Task Manager): Apps (programs with a window you can switch to),
  Background processes and Windows processes (programs in the Windows folder, and those whose program can't be read
  unelevated), each program by its own name from its version resource and its processes under one row that adds them
  up. **List** and **Tree** show every process by its file name.
- End a process, a whole application group, or a process tree. Every one of these asks for confirmation first. The
  `Delete` key ends the selected process.
- Several rows can be selected: Ctrl+click adds or removes one, Shift+click takes the range from the last plain click
  (Ctrl+Shift adds it), Shift+Up and Shift+Down grow it, Ctrl+A takes all (not in the search box), Esc clears. The
  toolbar then shows how many are selected in place of the view switch, and End, End tree, Efficiency and Priority act on
  all of them; a right click inside the set does the same. A group and one of its own processes in the set count once.
  A batch leaves Windows' critical processes and HyperTask itself alone and says how many it skipped. gpui-kit's table
  keeps one selected row of its own; the set lives in the delegate (`select_on_modifier_click(false)`), the table's row
  following its cursor.
- The rows move (`src/procs/anim.rs`). A row that changes places slides from where it was (about 150 ms for a sort you
  chose, 240 ms when a refresh reorders), a new process fades in with a faint accent wash that lasts 0.9 s, and a
  process that ended stays a moment in its place, fading, before the rows under it close up. Only rows that go
  between two places on screen slide; the rest jump. The numbers always update. A refresh that would reorder the
  rows is held while the pointer is busy over the table (moving, or resting on a selected row): the rows keep their
  ranks, the status bar says "Sorting held", and they move once the pointer has rested 300 ms. Choosing a sort moves
  them at once. With rustyfiles' Animations off the rows simply jump, and a new row's wash holds and drops without
  fading. A table of rows costs more to draw than a chart, so the movement is drawn at 60 frames a second at most,
  and only while rows are moving.
- Priority (toolbar dropdown, the current class ticked): Low, Below normal, Normal, Above normal, High. Real-time is
  left out on purpose, as a program at that level can starve the whole interface. Same PID and creation-time check
  as ending.
- Before terminating, the PID is checked against the process creation time, so a PID that was reused after the
  snapshot is never terminated by mistake. Critical system processes and HyperTask itself are refused.
- "Open file location" opens Explorer with the executable selected.
- Efficiency mode, as in Windows 11: EcoQoS and the idle priority class for the process (or every process of an
  app), from the toolbar or the context menu; a green leaf marks it. Windows 10 can set it but not report it, so
  there the leaf follows the idle priority class.
- The context menu also has Search online (Bing, as Task Manager) and the program file's Properties.
- When access is denied, the message says administrator rights are needed. The sidebar's bottom item restarts
  HyperTask elevated.
- The status line shows the process count, how long a collection pass takes, and what HyperTask itself costs.
- The inspector (`src/inspector`) is a drawer over the table's right edge: Enter or the button in the toolbar opens
  it, the cross or Esc (after the search and the selection) closes it. It is an overlay, so the columns never
  move when it opens; it comes in by a spring (about 200 ms, at once with Animations off). Drag its left edge to
  resize it, double-click the edge for the usual 340 px; whether it is open and how wide is kept. What it says
  follows the selection:
  - nothing selected: this PC, device by device (load now, the device's name once read, a few live figures); a
    click opens the device on the Performance tab, and Copy specs copies the full specs;
  - one process: its icon and name, the last half minute of its CPU and memory, then Identity (path, command line,
    owner, parent) and Resources (CPU, memory, private bytes, page file, read and write rates, GPU, network,
    handles, threads, page faults), and the actions row (End, End tree, Priority, Efficiency mode, Location,
    Search online, Copy details);
  - an application group: the totals of its processes and its members, the busiest first;
  - several rows: the totals of the processes they stand for (each once) and the batch actions.
  The command line and the owner are not in the snapshot, because Windows hands them out one process at a time
  (`NtQueryInformationProcess`, the process's token). They are read when a process is shown, on a thread of their
  own (`win/process.rs`, `inspector/details.rs`): at most three reads at once, one given up on after 5 s (shown as
  "Not available"; its place is free again), and 64 answers kept. The PID is checked against the creation time
  first, as for ending. While they are read the lines say "Reading…"; a copy waits for them instead of copying
  that. A protected or another user's process gives "Not available" unelevated. The handle count is the snapshot's
  (read every second), not a separate call. Ctrl+C copies the name (the names, for several rows), Ctrl+Shift+C
  everything the inspector says. The curves are the table cells' own 30 seconds, not a minute.

The Network column counts each process's traffic from an ETW session on the Microsoft-Windows-Kernel-Network
provider (TCP and UDP send and receive, IPv4 and IPv6), as Resource Monitor does (`src/win/netetw.rs`). Traffic that
never leaves the machine (loopback, or between two of its own addresses) is left out, as the adapters leave it out.
Such a session needs administrator rights: unelevated the column shows `—` and its header says to restart as
administrator; the header's total, the whole machine's, is known either way. The session is stopped when the window
closes, and one left behind by a crash is stopped at the next start.

## Performance tab

Every device at once, each with its last 60 seconds as a chart. Click a panel to open it full
width with details; click again or press Esc to close it.

Each physical disk has its own card and panel, as in Task Manager: "Disk 1 (C:)" with its model, its active time as
the headline and the chart, and read and write speed, average response time, capacity, type and whether Windows is on
it.

The numbers are Windows' own performance counters, the ones its Task Manager reads, all available without
administrator rights (`src/win/pdh.rs`): each physical disk's active time, read and write speed and response time, network
received + sent for all adapters in bits per second, GPU as the busiest engine of any adapter, and the processors'
current speed. Committed and cached memory come from `GetPerformanceInfo`. Disk and network charts scale to the
nearest 1, 2 or 5 × 10ⁿ above the minute's peak, never below 1 MB/s or 1 Mbps. A value that can't be read yet (a rate
needs two samples) shows "—"; a machine without GPU counters shows "No data" on the GPU panel.

Beside the charts the panels say what the machine is, as Task Manager does: the processor's name, base speed,
sockets, cores, logical processors, virtualization and L1–L3 caches (registry, `GetLogicalProcessorInformationEx`);
installed memory, its speed, slots used and form factor (the SMBIOS table); each graphics adapter with its dedicated
and shared memory and driver version (DXGI); the network connection with its adapter, connection type, link
speed and addresses, a wired or wireless one before a VPN's (`GetAdaptersAddresses`); each physical disk with its
model, type (SSD, HDD, NVMe, USB), capacity, drive letters and which one holds Windows (storage IOCTLs on handles
opened without read rights). All of it is read once, in the background (`src/win/hwinfo.rs`).

## Cost

Measured on the release build, Processes tab open, 12 logical cores, sampled once a second for 60 s after a 30 s
warm-up: CPU 0.15 % on average (0.26 % at most), private memory 58 MB. Budget: at most 1 % CPU and 120 MB. Before the
redesign the same run took 0.22 % (0.63 % at most) and 63 MB.

## Services tab

Every service with its name, process, description (its display name), state and group (the svchost group from its
command line), as Task Manager lists them; searched by name, description or PID and sortable by any column. Start,
Stop and Restart, Open Services (services.msc) and Search online. The list is read unelevated every 3 s, and only
while the tab is shown; changing a service usually needs administrator rights, and the error says so.

## Not built yet

The Startup apps tab: it will read and switch startup entries through the small shared crate rustyfiles is
splitting out of its shell runner (gelenmedya/rustyfiles#1156), so both read the same places.

## Build

```
cargo run            # debug
cargo build --release
cargo test
```
