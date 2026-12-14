//! Explorer and elevation.

use std::os::windows::ffi::OsStrExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use windows::Win32::System::Diagnostics::Debug::DebugActiveProcessStop;
use windows::Win32::System::Threading::{
    CreateProcessW, DEBUG_ONLY_THIS_PROCESS, GetCurrentProcess, OpenProcessToken, PROCESS_INFORMATION, STARTUPINFOW,
};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{PCWSTR, PWSTR, w};

/// Opens Explorer with the file selected.
pub fn reveal(path: &Path) -> std::io::Result<()> {
    // Windows paths cannot contain '"', so quoting the path is enough.
    std::process::Command::new("explorer.exe")
        .raw_arg(format!("/select,\"{}\"", path.display()))
        .spawn()
        .map(|_| ())
}

/// Searches the web for `query` in the default browser, as Task Manager's "Search online" does (with Bing).
pub fn search_online(query: &str) {
    let url = format!("https://www.bing.com/search?q={}", encode_query(query));
    let wide: Vec<u16> = url.encode_utf16().chain(Some(0)).collect();
    unsafe {
        ShellExecuteW(None, w!("open"), PCWSTR(wide.as_ptr()), None, None, SW_SHOWNORMAL);
    }
}

/// Percent-encoding for a query string: letters, digits and `-._~` stay, a space is `+`, everything else is
/// its UTF-8 bytes in `%XX`.
fn encode_query(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => out.push(b as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// The file's Properties sheet, as Explorer shows it. The sheet runs on a thread of the shell's own; this thread
/// only asks for it, with COM set up as the shell needs.
pub fn properties(path: &Path) {
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
    use windows::Win32::UI::Shell::{SHOP_FILEPATH, SHObjectProperties};
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let _ = SHObjectProperties(None, SHOP_FILEPATH, PCWSTR(wide.as_ptr()), PCWSTR::null());
        if com {
            CoUninitialize();
        }
    }
}

/// The Services console (services.msc), as Task Manager's "Open Services".
pub fn open_services_console() {
    unsafe {
        ShellExecuteW(None, w!("open"), w!("services.msc"), None, None, SW_SHOWNORMAL);
    }
}

/// The Windows Task Manager (`%SystemRoot%\System32\taskmgr.exe`), started the way that bypasses the IFEO
/// `Debugger` value entirely: `CreateProcess` with `DEBUG_ONLY_THIS_PROCESS`, then an immediate detach, so
/// Windows starts the real program from its full path and never consults the value (from #14; it supersedes
/// the renamed-copy idea, which does not start on recent Windows — see `win::replace`). Whether the
/// replacement is on or not, this opens the real one; the sidebar's row reports a failure as a toast.
pub fn open_windows_task_manager() -> Result<(), String> {
    let exe = system_taskmgr_path();
    let exe_w: Vec<u16> = exe.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut cmd_w: Vec<u16> = format!("\"{}\"", exe.display()).encode_utf16().chain(Some(0)).collect();
    let si = STARTUPINFOW {
        cb: size_of::<STARTUPINFOW>() as u32,
        ..Default::default()
    };
    let mut pi = PROCESS_INFORMATION::default();

    // SAFETY: `exe_w` and `cmd_w` are NUL-terminated UTF-16 buffers outliving `CreateProcessW`.
    let created = unsafe {
        CreateProcessW(
            PCWSTR(exe_w.as_ptr()),
            Some(PWSTR(cmd_w.as_mut_ptr())),
            None,
            None,
            false,
            DEBUG_ONLY_THIS_PROCESS,
            None,
            None,
            &si,
            &mut pi,
        )
    };
    if let Err(e) = created {
        use windows::Win32::Foundation::ERROR_ELEVATION_REQUIRED;
        if e.code() == ERROR_ELEVATION_REQUIRED.to_hresult() {
            return Err(crate::text::taskmgr_needs_admin().to_string());
        }
        return Err(e.to_string());
    }

    // SAFETY: `pi.dwProcessId`, `pi.hThread`, and `pi.hProcess` were initialized by `CreateProcessW`.
    unsafe {
        let detach = DebugActiveProcessStop(pi.dwProcessId);
        let _ = CloseHandle(pi.hThread);
        let _ = CloseHandle(pi.hProcess);
        detach.map_err(|e| e.to_string())
    }
}

fn system_taskmgr_path() -> PathBuf {
    use windows::Win32::System::SystemInformation::GetSystemDirectoryW;
    let mut buf = [0u16; 260];
    // SAFETY: `buf` is valid for `buf.len()` UTF-16 code units.
    let len = unsafe { GetSystemDirectoryW(Some(&mut buf)) } as usize;
    if len > 0 && len < buf.len() {
        return PathBuf::from(String::from_utf16_lossy(&buf[..len])).join("taskmgr.exe");
    }
    PathBuf::from(r"C:\Windows\System32\taskmgr.exe")
}

/// Whether HyperTask runs with an elevated (administrator) token.
pub fn is_elevated() -> bool {
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION::default();
        let mut len = 0u32;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            Some(&mut elevation as *mut _ as *mut _),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut len,
        )
        .is_ok();
        let _ = CloseHandle(token);
        ok && elevation.TokenIsElevated != 0
    }
}

static RESTART_ARGS: OnceLock<Vec<String>> = OnceLock::new();

/// What the elevated instance is started with: this one's language and theme, and `--after` with this PID so it
/// waits for this window to close instead of handing the start back to it (see `single`).
pub fn set_restart_args(args: Vec<String>) {
    let _ = RESTART_ARGS.set(args);
}

/// One command line from arguments that hold no '\"' (language codes, theme names, numbers). The quoting
/// itself lives in `win::elevate::quote_args`, shared with the replacement's helper.
fn command_line(args: &[String]) -> String {
    crate::win::elevate::quote_args(args)
}

/// Starts a new HyperTask with the UAC prompt. Returns false when the user declined the prompt
/// or the start failed; the caller keeps running in that case.
pub fn relaunch_elevated() -> bool {
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let wide: Vec<u16> = exe.as_os_str().encode_wide().chain(Some(0)).collect();
    let params = command_line(RESTART_ARGS.get().map_or(&[][..], Vec::as_slice));
    let params: Vec<u16> = params.encode_utf16().chain(Some(0)).collect();
    let r = unsafe {
        ShellExecuteW(
            None,
            w!("runas"),
            PCWSTR(wide.as_ptr()),
            PCWSTR(params.as_ptr()),
            None,
            SW_SHOWNORMAL,
        )
    };
    r.0 as isize > 32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_query_is_percent_encoded() {
        assert_eq!(encode_query("chrome.exe Google Chrome"), "chrome.exe+Google+Chrome");
        assert_eq!(encode_query("a&b=ц"), "a%26b%3D%D1%86");
    }

    #[test]
    fn each_argument_is_quoted() {
        let args = ["--lang".to_string(), "ru-RU".to_string()];
        assert_eq!(command_line(&args), "\"--lang\" \"ru-RU\"");
        assert_eq!(command_line(&[]), "");
    }
}
