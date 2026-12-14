//! What HyperTask remembers between starts (issue 18): the Processes tab's view (By type, List or Tree) and the
//! column it is sorted by. The look and the language are rustyfiles' and are not kept here.
//!
//! One small TOML file of HyperTask's own, `%APPDATA%\hypertask\state.toml` (or `$HYPERTASK_CONFIG_DIR\state.toml`,
//! for a test copy that must not touch the real one). It is read once in `main`, before the window opens, and
//! written on a thread of its own after each change, so a slow or locked disk never holds up the window. A file that
//! can't be read or parsed gives the defaults: losing a remembered view is better than not starting.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};

use crate::procs::model::{Sort, SortKey, ViewMode};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub processes: Processes,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Processes {
    pub view: View,
    pub sort: Column,
    pub descending: bool,
}

impl Default for Processes {
    // Windows 11's Task Manager opens on its apps, sorted by name
    fn default() -> Self {
        Self { view: View::Types, sort: Column::Name, descending: false }
    }
}

// The file's names, kept apart from the model's types so a rename in the code can't change what is on disk. An
// unknown value (a later version's) reads as the default instead of throwing the whole file away.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum View {
    #[default]
    Types,
    List,
    Tree,
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Column {
    #[default]
    Name,
    Pid,
    Cpu,
    Memory,
    Io,
    Gpu,
    Network,
    #[serde(other)]
    Unknown,
}

impl Processes {
    pub fn mode(&self) -> ViewMode {
        match self.view {
            View::List => ViewMode::List,
            View::Tree => ViewMode::Tree,
            View::Types | View::Unknown => ViewMode::Types,
        }
    }

    pub fn sort(&self) -> Sort {
        let key = match self.sort {
            Column::Name => SortKey::Name,
            Column::Pid => SortKey::Pid,
            Column::Cpu => SortKey::Cpu,
            Column::Memory => SortKey::Memory,
            Column::Io => SortKey::Io,
            Column::Gpu => SortKey::Gpu,
            Column::Network => SortKey::Net,
            Column::Unknown => return Sort::default(),
        };
        Sort { key, desc: self.descending }
    }

    pub fn from_model(mode: ViewMode, sort: Sort) -> Self {
        let view = match mode {
            ViewMode::List => View::List,
            ViewMode::Tree => View::Tree,
            ViewMode::Types => View::Types,
        };
        let column = match sort.key {
            SortKey::Name => Column::Name,
            SortKey::Pid => Column::Pid,
            SortKey::Cpu => Column::Cpu,
            SortKey::Memory => Column::Memory,
            SortKey::Io => Column::Io,
            SortKey::Gpu => Column::Gpu,
            SortKey::Net => Column::Network,
        };
        Self { view, sort: column, descending: sort.desc }
    }
}

static LOADED: OnceLock<State> = OnceLock::new();

/// Reads the file; called once from `main`, before the window opens.
pub fn init() {
    let state = path().map(|p| load(&p)).unwrap_or_default();
    let _ = LOADED.set(state);
}

/// The state read at start (the defaults when `init` was not called, as in tests).
pub fn loaded() -> State {
    LOADED.get().copied().unwrap_or_default()
}

/// Remembers the Processes view and sort. The write happens on its own thread; a failure is logged and otherwise
/// ignored, as the window works the same without it.
pub fn save_processes(processes: Processes) {
    let Some(path) = path() else { return };
    // one write at a time, in the order of the clicks: two threads must not race on the same temporary file
    static WRITE: Mutex<()> = Mutex::new(());
    let spawned = std::thread::Builder::new().name("hypertask-state".into()).spawn(move || {
        let _guard = WRITE.lock().unwrap_or_else(|e| e.into_inner());
        if let Err(e) = write(&path, &State { processes }) {
            log::warn!("could not save {}: {e:#}", path.display());
        }
    });
    if let Err(e) = spawned {
        log::warn!("could not start the thread that saves the state: {e}");
    }
}

/// `$HYPERTASK_CONFIG_DIR\state.toml`, else `%APPDATA%\hypertask\state.toml`; `None` keeps nothing.
fn path() -> Option<PathBuf> {
    config_dir_from(std::env::var_os("HYPERTASK_CONFIG_DIR"), std::env::var_os("APPDATA")).map(|d| d.join("state.toml"))
}

/// The folder HyperTask's own small files live in: `$HYPERTASK_CONFIG_DIR` (a test copy's, so it touches
/// nothing of the real one), else `%APPDATA%\hypertask`; `None` keeps nothing.
pub fn config_dir() -> Option<PathBuf> {
    config_dir_from(std::env::var_os("HYPERTASK_CONFIG_DIR"), std::env::var_os("APPDATA"))
}

fn config_dir_from(override_dir: Option<std::ffi::OsString>, appdata: Option<std::ffi::OsString>) -> Option<PathBuf> {
    match override_dir.filter(|d| !d.is_empty()) {
        Some(d) => Some(PathBuf::from(d)),
        None => appdata.filter(|d| !d.is_empty()).map(|d| PathBuf::from(d).join("hypertask")),
    }
}

fn load(path: &Path) -> State {
    match std::fs::read_to_string(path) {
        Ok(text) => parse(&text).unwrap_or_else(|e| {
            log::warn!("{} is not readable, using the defaults: {e}", path.display());
            State::default()
        }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => State::default(),
        Err(e) => {
            log::warn!("could not read {}: {e}", path.display());
            State::default()
        }
    }
}

fn parse(text: &str) -> Result<State, toml::de::Error> {
    toml::from_str(text)
}

/// Written to a temporary file and renamed over the old one, so a crash or a full disk mid-write leaves the previous
/// file whole instead of a half-written one.
fn write(path: &Path, state: &State) -> anyhow::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("toml.tmp");
    std::fs::write(&tmp, toml::to_string(state)?)?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_file_or_a_broken_one_gives_types_by_name() {
        let d = Processes::default();
        assert_eq!((d.mode(), d.sort()), (ViewMode::Types, Sort::default()));
        assert!(parse("processes = 3").is_err());
        let dir = std::env::temp_dir().join(format!("hypertask-state-missing-{}", std::process::id()));
        assert_eq!(load(&dir.join("state.toml")), State::default());
    }

    #[test]
    fn every_view_and_column_survives_a_round_trip() {
        let keys = [SortKey::Name, SortKey::Pid, SortKey::Cpu, SortKey::Memory, SortKey::Io, SortKey::Gpu, SortKey::Net];
        for mode in [ViewMode::Types, ViewMode::List, ViewMode::Tree] {
            for key in keys {
                for desc in [false, true] {
                    let sort = Sort { key, desc };
                    let p = Processes::from_model(mode, sort);
                    let back: State = parse(&toml::to_string(&State { processes: p }).unwrap()).unwrap();
                    assert_eq!((back.processes.mode(), back.processes.sort()), (mode, sort));
                }
            }
        }
    }

    #[test]
    fn a_later_versions_values_fall_back_without_losing_the_rest() {
        let s = parse("[processes]\nview = \"cards\"\nsort = \"cpu\"\ndescending = true\nzoom = 2\n").unwrap();
        assert_eq!(s.processes.mode(), ViewMode::Types);
        assert_eq!(s.processes.sort(), Sort { key: SortKey::Cpu, desc: true });
        let s = parse("[processes]\nview = \"tree\"\nsort = \"power\"\n").unwrap();
        assert_eq!((s.processes.mode(), s.processes.sort()), (ViewMode::Tree, Sort::default()));
    }

    #[test]
    fn the_file_is_written_whole_and_read_back() {
        let dir = std::env::temp_dir().join(format!("hypertask-state-{}", std::process::id()));
        let path = dir.join("sub").join("state.toml");
        let p = Processes::from_model(ViewMode::List, Sort { key: SortKey::Memory, desc: true });
        write(&path, &State { processes: p }).unwrap();
        assert_eq!(load(&path).processes, p);
        assert!(!path.with_extension("toml.tmp").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_folder_is_the_override_else_appdata() {
        let dir = |o: Option<&str>, a: Option<&str>| config_dir_from(o.map(Into::into), a.map(Into::into));
        assert_eq!(dir(Some(r"D:\t"), Some(r"C:\A")), Some(PathBuf::from(r"D:\t")));
        assert_eq!(dir(Some(""), Some(r"C:\A")), Some(PathBuf::from(r"C:\A\hypertask")));
        assert_eq!(dir(None, None), None);
    }
}
