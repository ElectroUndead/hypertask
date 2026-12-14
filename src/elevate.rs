//! The elevated helper: the one short-lived process that writes the registry value Windows needs
//! administrator rights for (see `win::replace`).
//!
//! HyperTask shows its window unelevated. Turning the Task Manager replacement on or off means writing
//! under HKLM, so the user is asked through the usual UAC prompt (`win::shell::relaunch_elevated`'s pattern,
//! generalized here): a new instance of the same exe starts elevated with `--replace-task-manager` (or
//! `--restore-task-manager`), does the one write, and exits with a code the window reads back:
//!
//! - `0`: done. `1`: the prompt was declined or the start failed. `2`: the registry refused (the value is
//!   another program's, or the write itself failed).
//!
//! The helper inherits the sender's language and theme like the administrator restart does, so if it has to
//! report anything it speaks the user's language; it shows no window of its own.

pub(crate) const REPLACE_ARG: &str = "--replace-task-manager";
pub(crate) const RESTORE_ARG: &str = "--restore-task-manager";

/// The exit codes the helper reports back through its process handle.
pub(crate) const EXIT_OK: u32 = 0;
pub(crate) const EXIT_DECLINED: u32 = 1;
pub(crate) const EXIT_REFUSED: u32 = 2;

/// What a toggle asked for, from the command line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Toggle {
    Replace,
    Restore,
}

/// Runs the helper's one job and returns the process exit code. Called from `main` before the window exists,
/// and only when this instance is elevated (the elevated helper itself): an unelevated start with the flag is
/// refused, so the flag can never be used to write the value quietly.
pub fn run(toggle: Toggle) -> u32 {
    if !crate::win::shell::is_elevated() {
        log::warn!("the Task Manager replacement helper was started without administrator rights; refusing");
        return EXIT_REFUSED;
    }
    let result = match toggle {
        Toggle::Replace => crate::win::replace::replace(),
        Toggle::Restore => crate::win::replace::restore(),
    };
    match result {
        Ok(()) => EXIT_OK,
        Err(why) => {
            log::warn!("the Task Manager replacement could not be changed: {why}");
            EXIT_REFUSED
        }
    }
}

/// How a toggle ended, as the window needs to know it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Done,
    /// The UAC prompt was declined, or the helper could not be started.
    Declined,
    /// The helper ran but the change was refused (another program owns the value, or the write failed).
    Refused,
}

impl Outcome {
    fn from_exit(code: u32) -> Outcome {
        match code {
            EXIT_OK => Outcome::Done,
            EXIT_DECLINED => Outcome::Declined,
            _ => Outcome::Refused,
        }
    }
}

/// Starts the elevated helper for `toggle`, waits for it on a background thread, and reports how it ended.
/// Returns `Declined` at once when the start itself fails (including a declined prompt, which `ShellExecuteW`
/// reports as a handle at or below 32).
pub fn run_toggle(toggle: Toggle, lang: Option<&str>, theme: Option<&str>) -> Outcome {
    let Ok(exe) = std::env::current_exe() else {
        return Outcome::Declined;
    };
    let flag = match toggle {
        Toggle::Replace => REPLACE_ARG,
        Toggle::Restore => RESTORE_ARG,
    };
    let mut args: Vec<String> = vec![flag.to_string()];
    if let Some(lang) = lang.filter(|v| !v.is_empty() && !v.contains('"')) {
        args.extend(["--lang".to_string(), lang.to_string()]);
    }
    if let Some(theme) = theme.filter(|v| !v.is_empty() && !v.contains('"')) {
        args.extend(["--theme".to_string(), theme.to_string()]);
    }
    let params = crate::win::elevate::quote_args(&args);
    let Some(handle) = crate::win::elevate::spawn_elevated(&exe, &params) else {
        return Outcome::Declined;
    };
    Outcome::from_exit(crate::win::elevate::wait_exit_code(handle))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unelevated_helper_is_refused() {
        // The test runner is unelevated: the helper must never write the value from here.
        if !crate::win::shell::is_elevated() {
            assert_eq!(run(Toggle::Replace), EXIT_REFUSED);
            assert_eq!(run(Toggle::Restore), EXIT_REFUSED);
        }
    }

    #[test]
    fn exit_codes_map_to_outcomes() {
        assert_eq!(Outcome::from_exit(EXIT_OK), Outcome::Done);
        assert_eq!(Outcome::from_exit(EXIT_DECLINED), Outcome::Declined);
        assert_eq!(Outcome::from_exit(EXIT_REFUSED), Outcome::Refused);
        assert_eq!(Outcome::from_exit(7), Outcome::Refused);
    }
}
