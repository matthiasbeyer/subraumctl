//! Starting this program again in place, with the arguments it was started
//! with: after an update, and to apply edited settings.
//!
//! Asking for a restart only sets [`App::restart`](super::app::App) and ends
//! the event loop. `run` then leaves the terminal, removes the audio tunnels
//! and sends the automatic logout exactly as for a quit, and replaces the
//! process as its last step.

use std::path::PathBuf;

/// Which executable a restart runs.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Restart {
    /// The one this process runs, to read the configuration again.
    // Only the Settings tab asks for it.
    #[cfg_attr(not(feature = "config"), allow(dead_code))]
    Same,
    /// The one the updater installed. It was resolved at start: by now the
    /// path of the running executable may name a replaced file.
    #[cfg(feature = "self-update")]
    Updated,
}

/// A process can only be replaced in place on Unix.
// Only the Settings tab asks.
#[cfg_attr(not(feature = "config"), allow(dead_code))]
pub const SUPPORTED: bool = cfg!(unix);

/// Replace this process with `executable`, started with the arguments this
/// one was started with. Only returns when that fails. The terminal must be
/// restored before.
pub fn exec(executable: Result<PathBuf, String>) -> eyre::Report {
    let executable = match executable {
        Ok(executable) => executable,
        Err(reason) => return eyre::eyre!("could not restart: {reason}"),
    };
    #[cfg(unix)]
    let error = {
        use std::os::unix::process::CommandExt;
        std::process::Command::new(&executable)
            .args(std::env::args_os().skip(1))
            .exec()
            .to_string()
    };
    #[cfg(not(unix))]
    let error = "not supported on this system";
    eyre::eyre!("could not restart {}: {error}", executable.display())
}
