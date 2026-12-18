//! Windows services, as Task Manager's Services tab lists them: name, process, display name, state and the svchost
//! group. Listing them needs no administrator rights; starting and stopping most of them does, and the error then
//! says so.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_MORE_DATA};
use windows::Win32::System::Services::{
    CloseServiceHandle, ControlService, ENUM_SERVICE_STATUS_PROCESSW, EnumServicesStatusExW, OpenSCManagerW,
    OpenServiceW, QUERY_SERVICE_CONFIGW, QueryServiceConfigW, QueryServiceStatusEx, SC_ENUM_PROCESS_INFO, SC_HANDLE,
    SC_MANAGER_CONNECT, SC_MANAGER_ENUMERATE_SERVICE, SC_STATUS_PROCESS_INFO, SERVICE_CONTROL_STOP, SERVICE_PAUSED,
    SERVICE_QUERY_CONFIG, SERVICE_QUERY_STATUS, SERVICE_RUNNING, SERVICE_START, SERVICE_START_PENDING,
    SERVICE_STATE_ALL, SERVICE_STATUS, SERVICE_STATUS_PROCESS, SERVICE_STOP, SERVICE_STOP_PENDING,
    SERVICE_WIN32, StartServiceW,
};
use windows::core::{HSTRING, PCWSTR};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum State {
    Running,
    Starting,
    Stopping,
    Paused,
    Stopped,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Service {
    /// The service's key name ("wuauserv"): what `sc` and Services use.
    pub name: String,
    /// "Windows Update": Task Manager's Description column.
    pub display: String,
    pub pid: Option<u32>,
    pub state: State,
    /// The svchost group from its command line ("netsvcs" from `-k netsvcs`), else its load order group.
    pub group: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServiceError {
    AccessDenied,
    Other(String),
}

impl std::fmt::Display for ServiceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ServiceError::AccessDenied => f.write_str(crate::text::kill_access_denied()),
            ServiceError::Other(e) => f.write_str(e),
        }
    }
}

impl From<windows::core::Error> for ServiceError {
    fn from(e: windows::core::Error) -> Self {
        if e.code() == ERROR_ACCESS_DENIED.to_hresult() {
            ServiceError::AccessDenied
        } else {
            ServiceError::Other(e.message())
        }
    }
}

struct Handle(SC_HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseServiceHandle(self.0);
        }
    }
}

fn manager(access: u32) -> Result<Handle, ServiceError> {
    Ok(Handle(unsafe { OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), access) }?))
}

fn open(scm: &Handle, name: &str, access: u32) -> Result<Handle, ServiceError> {
    Ok(Handle(unsafe { OpenServiceW(scm.0, &HSTRING::from(name), access) }?))
}

fn state_of(raw: u32) -> State {
    match raw {
        r if r == SERVICE_RUNNING.0 => State::Running,
        r if r == SERVICE_START_PENDING.0 => State::Starting,
        r if r == SERVICE_STOP_PENDING.0 => State::Stopping,
        r if r == SERVICE_PAUSED.0 => State::Paused,
        _ => State::Stopped,
    }
}

/// Groups by service name, read once each: a service's configuration doesn't change while it is listed, and opening
/// three hundred services every few seconds would cost more than the list itself.
#[derive(Default)]
pub struct GroupCache(HashMap<String, Option<String>>);

impl GroupCache {
    /// The names in `list` whose group has not been read yet.
    pub fn missing(&self, list: &[Service]) -> Vec<String> {
        list.iter().filter(|s| !self.0.contains_key(&s.name)).map(|s| s.name.clone()).collect()
    }

    /// The groups read so far, by service name (None: read, and it has none).
    pub fn known(&self) -> HashMap<String, Option<String>> {
        self.0.clone()
    }
}

/// Every Win32 service, from one EnumServicesStatusEx call. The group column comes from `groups` only: reading a
/// group opens the service and asks for its configuration, which for 300 services took longer than the list itself,
/// and the rows must not wait for it. `resolve_groups` fills the cache afterwards.
pub fn list(groups: &GroupCache) -> Result<Vec<Service>, ServiceError> {
    let scm = manager(SC_MANAGER_CONNECT | SC_MANAGER_ENUMERATE_SERVICE)?;
    let mut buf = vec![0u8; 64 * 1024];
    let mut out = Vec::new();
    let mut resume = 0u32;
    loop {
        let (mut needed, mut count) = (0u32, 0u32);
        let r = unsafe {
            EnumServicesStatusExW(
                scm.0,
                SC_ENUM_PROCESS_INFO,
                SERVICE_WIN32,
                SERVICE_STATE_ALL,
                Some(&mut buf),
                &mut needed,
                &mut count,
                Some(&mut resume),
                PCWSTR::null(),
            )
        };
        let more = matches!(&r, Err(e) if e.code() == ERROR_MORE_DATA.to_hresult());
        if let Err(e) = r
            && !more
        {
            return Err(e.into());
        }
        let items = unsafe {
            std::slice::from_raw_parts(buf.as_ptr().cast::<ENUM_SERVICE_STATUS_PROCESSW>(), count as usize)
        };
        for s in items {
            let name = unsafe { s.lpServiceName.to_string() }.unwrap_or_default();
            let display = unsafe { s.lpDisplayName.to_string() }.unwrap_or_default();
            let status = &s.ServiceStatusProcess;
            let group = groups.0.get(&name).cloned().flatten();
            out.push(Service {
                pid: (status.dwProcessId != 0).then_some(status.dwProcessId),
                state: state_of(status.dwCurrentState.0),
                name,
                display,
                group,
            });
        }
        if !more {
            break;
        }
        // the next part: at least what Windows asked for
        if (needed as usize) > buf.len() {
            buf.resize(needed as usize, 0);
        }
    }
    Ok(out)
}

/// Reads the svchost group of each of `names` into the cache, on the caller's (background) thread. Also forgets
/// the services that are gone, so the cache does not grow.
pub fn resolve_groups(groups: &mut GroupCache, names: &[String], alive: &[String]) {
    if let Ok(scm) = manager(SC_MANAGER_CONNECT) {
        for n in names {
            groups.0.insert(n.clone(), group_of(&scm, n));
        }
    }
    let alive: std::collections::HashSet<&String> = alive.iter().collect();
    groups.0.retain(|n, _| alive.contains(n));
}

fn group_of(scm: &Handle, name: &str) -> Option<String> {
    let svc = open(scm, name, SERVICE_QUERY_CONFIG).ok()?;
    let mut needed = 0u32;
    let _ = unsafe { QueryServiceConfigW(svc.0, None, 0, &mut needed) };
    if needed == 0 {
        return None;
    }
    let mut buf = vec![0u64; (needed as usize).div_ceil(8)];
    let cfg = buf.as_mut_ptr().cast::<QUERY_SERVICE_CONFIGW>();
    unsafe { QueryServiceConfigW(svc.0, Some(cfg), needed, &mut needed) }.ok()?;
    let cfg = unsafe { &*cfg };
    let path = unsafe { cfg.lpBinaryPathName.to_string() }.unwrap_or_default();
    svchost_group(&path).or_else(|| {
        let g = unsafe { cfg.lpLoadOrderGroup.to_string() }.unwrap_or_default();
        (!g.trim().is_empty()).then(|| g.trim().to_string())
    })
}

/// "netsvcs" from `C:\Windows\system32\svchost.exe -k netsvcs -p`.
fn svchost_group(command: &str) -> Option<String> {
    let mut parts = command.split_whitespace();
    parts.find(|p| p.eq_ignore_ascii_case("-k"))?;
    parts.next().map(str::to_string)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Start,
    Stop,
    Restart,
}

pub fn control(name: &str, action: Action) -> Result<(), ServiceError> {
    let scm = manager(SC_MANAGER_CONNECT)?;
    let svc = open(&scm, name, SERVICE_START | SERVICE_STOP | SERVICE_QUERY_STATUS)?;
    match action {
        Action::Start => start(&svc),
        Action::Stop => stop(&svc),
        Action::Restart => {
            stop(&svc)?;
            // a service may take its time to stop; give it half a minute, as Services does
            let until = Instant::now() + Duration::from_secs(30);
            while current_state(&svc)? != State::Stopped {
                if Instant::now() > until {
                    return Err(ServiceError::Other(crate::text::service_did_not_stop().into()));
                }
                std::thread::sleep(Duration::from_millis(250));
            }
            start(&svc)
        }
    }
}

fn start(svc: &Handle) -> Result<(), ServiceError> {
    Ok(unsafe { StartServiceW(svc.0, None) }?)
}

fn stop(svc: &Handle) -> Result<(), ServiceError> {
    let mut status = SERVICE_STATUS::default();
    Ok(unsafe { ControlService(svc.0, SERVICE_CONTROL_STOP, &mut status) }?)
}

fn current_state(svc: &Handle) -> Result<State, ServiceError> {
    let mut buf = vec![0u8; size_of::<SERVICE_STATUS_PROCESS>()];
    let mut needed = 0u32;
    unsafe { QueryServiceStatusEx(svc.0, SC_STATUS_PROCESS_INFO, Some(&mut buf), &mut needed) }?;
    let status = unsafe { &*buf.as_ptr().cast::<SERVICE_STATUS_PROCESS>() };
    Ok(state_of(status.dwCurrentState.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_svchost_group_comes_from_the_command_line() {
        assert_eq!(svchost_group(r"C:\Windows\system32\svchost.exe -k netsvcs -p").as_deref(), Some("netsvcs"));
        assert_eq!(svchost_group(r"C:\Windows\System32\svchost.exe -K LocalService").as_deref(), Some("LocalService"));
        assert_eq!(svchost_group(r#""C:\Program Files\App\svc.exe" --run"#), None);
    }

    #[test]
    fn services_are_listed_unelevated() {
        let mut cache = GroupCache::default();
        let all = list(&cache).unwrap();
        assert!(all.len() > 50, "{}", all.len());
        // the rows come first, without groups; the groups are read afterwards
        assert!(all.iter().all(|s| s.group.is_none()));
        let missing = cache.missing(&all);
        assert_eq!(missing.len(), all.len());
        let names: Vec<String> = all.iter().map(|s| s.name.clone()).collect();
        resolve_groups(&mut cache, &missing, &names);
        assert!(cache.missing(&all).is_empty());
        let all = list(&cache).unwrap();
        // the Windows Event Log runs on every Windows, in its own svchost group
        let log = all.iter().find(|s| s.name.eq_ignore_ascii_case("EventLog")).expect("EventLog");
        assert_eq!(log.state, State::Running);
        assert!(log.pid.is_some() && log.group.is_some(), "{log:?}");
        assert!(all.iter().any(|s| s.state == State::Stopped));
    }

    /// Prints what the page waits for (run with --nocapture): the rows alone, then the groups after them.
    #[test]
    fn the_rows_do_not_wait_for_the_groups() {
        let mut cache = GroupCache::default();
        let t = Instant::now();
        let all = list(&cache).unwrap();
        let rows = t.elapsed();
        let t = Instant::now();
        let names: Vec<String> = all.iter().map(|s| s.name.clone()).collect();
        let missing = cache.missing(&all);
        resolve_groups(&mut cache, &missing, &names);
        eprintln!("MEASURE rows {} in {rows:?}, groups after {:?}", all.len(), t.elapsed());
    }

    #[test]
    fn stopping_a_system_service_unelevated_is_refused() {
        if crate::win::shell::is_elevated() {
            return; // only meaningful without administrator rights
        }
        assert_eq!(control("EventLog", Action::Stop), Err(ServiceError::AccessDenied));
    }
}
