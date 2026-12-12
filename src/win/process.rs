//! Ending processes safely: the PID is checked against the process's creation time first, so a
//! PID that was reused after the snapshot never gets terminated by mistake.

use std::fmt;

use windows::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, ERROR_INVALID_PARAMETER, HANDLE,
};
use windows::Win32::System::Threading::{
    ABOVE_NORMAL_PRIORITY_CLASS, BELOW_NORMAL_PRIORITY_CLASS, GetCurrentProcessId, GetProcessTimes, HIGH_PRIORITY_CLASS,
    IsProcessCritical, OpenProcess, PROCESS_CREATION_FLAGS,
    GetProcessInformation, IDLE_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS, PROCESS_ACCESS_RIGHTS,
    PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_STATE, PROCESS_QUERY_INFORMATION,
    PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SET_INFORMATION, PROCESS_TERMINATE, ProcessPowerThrottling, SetPriorityClass, SetProcessInformation,
    TerminateProcess,
};
use windows::core::BOOL;

use super::sysproc::filetime_ticks;
use crate::snapshot::ProcKey;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KillError {
    /// The process already exited (nothing to do).
    Gone,
    /// The PID now belongs to another process: the original exited and its PID was reused.
    Reused,
    /// Windows refused: the process belongs to another user or to the system.
    AccessDenied,
    /// Ending it would crash Windows (csrss, wininit and the like), or it is HyperTask itself.
    Protected,
    Other(String),
}

impl fmt::Display for KillError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            KillError::Gone => f.write_str(crate::text::kill_gone()),
            KillError::Reused => f.write_str(crate::text::kill_reused()),
            KillError::AccessDenied => f.write_str(crate::text::kill_access_denied()),
            KillError::Protected => f.write_str(crate::text::kill_protected()),
            KillError::Other(e) => f.write_str(e),
        }
    }
}

struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn open(pid: u32) -> Result<Handle, KillError> {
    open_with(pid, PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION)
}

fn open_with(pid: u32, access: PROCESS_ACCESS_RIGHTS) -> Result<Handle, KillError> {
    unsafe { OpenProcess(access, false, pid) }
    .map(Handle)
    .map_err(|e| {
        if e.code() == ERROR_INVALID_PARAMETER.to_hresult() {
            KillError::Gone
        } else if e.code() == ERROR_ACCESS_DENIED.to_hresult() {
            KillError::AccessDenied
        } else {
            KillError::Other(e.message())
        }
    })
}

pub fn terminate(target: ProcKey) -> Result<(), KillError> {
    // PID 0 (Idle) and 4 (System) cannot be ended; HyperTask does not end itself from the list.
    if target.pid == 0 || target.pid == 4 || target.pid == unsafe { GetCurrentProcessId() } {
        return Err(KillError::Protected);
    }
    let h = open(target.pid)?;
    // the snapshot carries the same FILETIME, so the match is exact
    check_identity(&h, target)?;
    unsafe {
        TerminateProcess(h.0, 1).map_err(|e| {
            if e.code() == ERROR_ACCESS_DENIED.to_hresult() {
                KillError::AccessDenied
            } else {
                KillError::Other(e.message())
            }
        })
    }
}

/// The PID still belongs to the process the snapshot saw, and it is not one Windows must keep at full speed.
fn check_identity(h: &Handle, target: ProcKey) -> Result<(), KillError> {
    unsafe {
        let (mut created, mut exited, mut kernel, mut user) = Default::default();
        if GetProcessTimes(h.0, &mut created, &mut exited, &mut kernel, &mut user).is_ok()
            && filetime_ticks(created) != target.start_time
        {
            return Err(KillError::Reused);
        }
        let mut critical = BOOL(0);
        if IsProcessCritical(h.0, &mut critical).is_ok() && critical.as_bool() {
            return Err(KillError::Protected);
        }
    }
    Ok(())
}

/// Efficiency mode, as Windows 11's Task Manager sets it: EcoQoS (the process asks for the slowest, most frugal
/// cores and clocks) and the idle priority class. Off gives back normal priority and lets Windows decide again.
pub fn set_efficiency(target: ProcKey, on: bool) -> Result<(), KillError> {
    if target.pid <= 4 {
        return Err(KillError::Protected);
    }
    let h = open_with(target.pid, PROCESS_SET_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION)?;
    check_identity(&h, target)?;
    let state = PROCESS_POWER_THROTTLING_STATE {
        Version: 1, // PROCESS_POWER_THROTTLING_CURRENT_VERSION
        ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
        StateMask: if on { PROCESS_POWER_THROTTLING_EXECUTION_SPEED } else { 0 },
    };
    let denied = |e: windows::core::Error| {
        if e.code() == ERROR_ACCESS_DENIED.to_hresult() {
            KillError::AccessDenied
        } else {
            KillError::Other(e.message())
        }
    };
    unsafe {
        SetProcessInformation(
            h.0,
            ProcessPowerThrottling,
            (&state as *const PROCESS_POWER_THROTTLING_STATE).cast(),
            size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
        )
        .map_err(denied)?;
        SetPriorityClass(h.0, if on { IDLE_PRIORITY_CLASS } else { NORMAL_PRIORITY_CLASS }).map_err(denied)
    }
}

pub fn set_efficiency_all(targets: &[ProcKey], on: bool) -> KillReport {
    let mut report = KillReport::default();
    for t in targets {
        match set_efficiency(*t, on) {
            Ok(()) => report.ended += 1,
            Err(KillError::Gone | KillError::Reused) => report.already_gone += 1,
            Err(e) => report.failed.push((*t, e)),
        }
    }
    report
}

/// The priority classes the user can pick, as Task Manager's "Set priority" lists them. Real-time is left out on
/// purpose: a program at real-time priority can starve the mouse, the keyboard and this window, and a task manager
/// that offers it is one click from a frozen machine; Windows gives High to a program that asks without the right.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Priority {
    Idle,
    BelowNormal,
    Normal,
    AboveNormal,
    High,
}

impl Priority {
    /// In the order the menu lists them, lowest first.
    pub const ALL: [Priority; 5] =
        [Priority::Idle, Priority::BelowNormal, Priority::Normal, Priority::AboveNormal, Priority::High];

    fn class(self) -> PROCESS_CREATION_FLAGS {
        match self {
            Priority::Idle => IDLE_PRIORITY_CLASS,
            Priority::BelowNormal => BELOW_NORMAL_PRIORITY_CLASS,
            Priority::Normal => NORMAL_PRIORITY_CLASS,
            Priority::AboveNormal => ABOVE_NORMAL_PRIORITY_CLASS,
            Priority::High => HIGH_PRIORITY_CLASS,
        }
    }

    /// The class a process's base priority (what `SystemProcessInformation` reports) stands for: 4 is idle, 6 below
    /// normal, 8 normal, 10 above normal and 13 high. Real-time (24) and anything else is `None`.
    pub fn from_base(base: i32) -> Option<Priority> {
        match base {
            4 => Some(Priority::Idle),
            6 => Some(Priority::BelowNormal),
            8 => Some(Priority::Normal),
            10 => Some(Priority::AboveNormal),
            13 => Some(Priority::High),
            _ => None,
        }
    }
}

/// Sets a process's priority class. The same checks as ending it: the PID still belongs to the process the snapshot
/// saw, and Windows' own critical processes are left alone.
pub fn set_priority(target: ProcKey, priority: Priority) -> Result<(), KillError> {
    if target.pid <= 4 {
        return Err(KillError::Protected);
    }
    let h = open_with(target.pid, PROCESS_SET_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION)?;
    check_identity(&h, target)?;
    unsafe { SetPriorityClass(h.0, priority.class()) }.map_err(|e| {
        if e.code() == ERROR_ACCESS_DENIED.to_hresult() {
            KillError::AccessDenied
        } else {
            KillError::Other(e.message())
        }
    })
}

/// `ended` counts the processes changed.
pub fn set_priority_all(targets: &[ProcKey], priority: Priority) -> KillReport {
    let mut report = KillReport::default();
    for t in targets {
        match set_priority(*t, priority) {
            Ok(()) => report.ended += 1,
            Err(KillError::Gone | KillError::Reused) => report.already_gone += 1,
            Err(e) => report.failed.push((*t, e)),
        }
    }
    report
}

/// Whether a process is in efficiency mode: EcoQoS asked for. `None` where Windows can't say: reading the state
/// is refused on Windows 10 (E_INVALIDARG), though setting it works. Only worth asking about processes at idle
/// base priority (the collector reads that for every process anyway), so this opens a handful of processes a second.
pub fn in_efficiency_mode(pid: u32) -> Option<bool> {
    // reading the state needs the full query right, not the limited one
    let h = open_with(pid, PROCESS_QUERY_INFORMATION).ok()?;
    let mut state = PROCESS_POWER_THROTTLING_STATE {
        Version: 1,
        ..Default::default()
    };
    unsafe {
        GetProcessInformation(
            h.0,
            ProcessPowerThrottling,
            (&mut state as *mut PROCESS_POWER_THROTTLING_STATE).cast(),
            size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
        )
    }
    .ok()?;
    Some(
        state.ControlMask & PROCESS_POWER_THROTTLING_EXECUTION_SPEED != 0
            && state.StateMask & PROCESS_POWER_THROTTLING_EXECUTION_SPEED != 0,
    )
}

/// The outcome of ending a set of processes, for one message to the user.
#[derive(Debug, Default)]
pub struct KillReport {
    pub ended: usize,
    pub already_gone: usize,
    pub failed: Vec<(ProcKey, KillError)>,
}

impl KillReport {
    pub fn needs_admin(&self) -> bool {
        self.failed
            .iter()
            .any(|(_, e)| *e == KillError::AccessDenied)
    }
}

pub fn terminate_all(targets: &[ProcKey]) -> KillReport {
    let mut report = KillReport::default();
    for t in targets {
        match terminate(*t) {
            Ok(()) => report.ended += 1,
            Err(KillError::Gone | KillError::Reused) => report.already_gone += 1,
            Err(e) => report.failed.push((*t, e)),
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_pids_and_self_are_protected() {
        for pid in [0, 4, std::process::id()] {
            assert_eq!(
                terminate(ProcKey { pid, start_time: 0 }),
                Err(KillError::Protected)
            );
        }
    }

    #[test]
    fn a_wrong_start_time_is_treated_as_pid_reuse() {
        let mut child = std::process::Command::new("cmd")
            .args(["/c", "ping -n 30 127.0.0.1 >nul"])
            .spawn()
            .unwrap();
        let wrong = ProcKey {
            pid: child.id(),
            start_time: 1,
        };
        assert_eq!(terminate(wrong), Err(KillError::Reused));
        assert!(
            child.try_wait().unwrap().is_none(),
            "the process must still be running"
        );
        child.kill().unwrap();
        let _ = child.wait();
    }

    #[test]
    fn efficiency_mode_goes_on_and_off() {
        let mut child = std::process::Command::new("cmd")
            .args(["/c", "ping -n 30 127.0.0.1 >nul"])
            .spawn()
            .unwrap();
        let start_time = crate::win::sysproc::processes(&mut Vec::new())
            .unwrap()
            .into_iter()
            .find(|p| p.pid == child.id())
            .unwrap()
            .create_time;
        let key = ProcKey { pid: child.id(), start_time };
        // Windows 10 sets the state but can't read it back (None): then only the setting is checked
        assert_eq!(set_efficiency(key, true), Ok(()));
        assert_ne!(in_efficiency_mode(child.id()), Some(false));
        assert_eq!(set_efficiency(key, false), Ok(()));
        assert_ne!(in_efficiency_mode(child.id()), Some(true));
        assert_eq!(set_efficiency(ProcKey { pid: child.id(), start_time: 1 }, true), Err(KillError::Reused));
        child.kill().unwrap();
        let _ = child.wait();
    }

    fn spawn_sleeper() -> (std::process::Child, ProcKey) {
        let child = std::process::Command::new("cmd")
            .args(["/c", "ping -n 30 127.0.0.1 >nul"])
            .spawn()
            .unwrap();
        let start_time = crate::win::sysproc::processes(&mut Vec::new())
            .unwrap()
            .into_iter()
            .find(|p| p.pid == child.id())
            .unwrap()
            .create_time;
        let key = ProcKey { pid: child.id(), start_time };
        (child, key)
    }

    fn class_of(pid: u32) -> u32 {
        let h = open_with(pid, PROCESS_QUERY_LIMITED_INFORMATION).unwrap();
        unsafe { windows::Win32::System::Threading::GetPriorityClass(h.0) }
    }

    #[test]
    fn every_priority_can_be_set_and_is_checked_first() {
        let (mut child, key) = spawn_sleeper();
        for p in Priority::ALL {
            assert_eq!(set_priority(key, p), Ok(()), "{p:?}");
            assert_eq!(class_of(key.pid), p.class().0, "{p:?}");
        }
        assert_eq!(set_priority(ProcKey { pid: key.pid, start_time: 1 }, Priority::Idle), Err(KillError::Reused));
        assert_eq!(class_of(key.pid), Priority::High.class().0, "a reused PID must be left as it was");
        assert_eq!(set_priority(ProcKey { pid: 4, start_time: 0 }, Priority::Idle), Err(KillError::Protected));
        child.kill().unwrap();
        let _ = child.wait();
    }

    #[test]
    fn base_priorities_map_to_the_classes_and_real_time_to_none() {
        for p in Priority::ALL {
            let base = match p {
                Priority::Idle => 4,
                Priority::BelowNormal => 6,
                Priority::Normal => 8,
                Priority::AboveNormal => 10,
                Priority::High => 13,
            };
            assert_eq!(Priority::from_base(base), Some(p));
        }
        assert_eq!(Priority::from_base(24), None);
        assert_eq!(Priority::from_base(0), None);
    }

    #[test]
    fn a_batch_ends_what_it_may_and_leaves_the_rest() {
        let (mut ours, ours_key) = spawn_sleeper();
        let (mut reused, reused_key) = spawn_sleeper();
        let targets = [
            ProcKey { pid: reused_key.pid, start_time: 1 },
            ProcKey { pid: 4, start_time: 0 },
            ProcKey { pid: std::process::id(), start_time: 0 },
            ours_key,
        ];
        let report = terminate_all(&targets);
        assert_eq!((report.ended, report.already_gone), (1, 1));
        let protected = report.failed.iter().filter(|(_, e)| *e == KillError::Protected).count();
        assert_eq!((report.failed.len(), protected), (2, 2));
        assert!(ours.wait().is_ok(), "the matching process ended");
        assert!(reused.try_wait().unwrap().is_none(), "a process whose PID check failed is still running");
        reused.kill().unwrap();
        let _ = reused.wait();
    }

    #[test]
    fn a_matching_process_is_ended() {
        let mut child = std::process::Command::new("cmd")
            .args(["/c", "ping -n 30 127.0.0.1 >nul"])
            .spawn()
            .unwrap();
        // the creation time as the collector reads it, so this also checks that it matches GetProcessTimes
        let start_time = crate::win::sysproc::processes(&mut Vec::new())
            .unwrap()
            .into_iter()
            .find(|p| p.pid == child.id())
            .unwrap()
            .create_time;
        assert_eq!(
            terminate(ProcKey {
                pid: child.id(),
                start_time
            }),
            Ok(())
        );
        let status = child.wait().unwrap();
        assert_eq!(status.code(), Some(1));
    }
}
