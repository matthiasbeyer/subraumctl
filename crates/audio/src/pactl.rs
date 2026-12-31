//! Running `pactl`, always with a deadline.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error(
        "{program} was not found: install pactl (pulseaudio-utils or pipewire-pulse) or set --pactl"
    )]
    Missing { program: String },
    #[error("cannot run {program}: {message}")]
    Spawn { program: String, message: String },
    #[error("no answer within {seconds} s")]
    Timeout { seconds: u64 },
    /// What pactl printed on stderr.
    #[error("{message}")]
    Failed { message: String },
    #[error("unexpected pactl output: {0}")]
    Unexpected(String),
    #[error("no audio host is configured for {0}")]
    NoHost(crate::Place),
    #[error("volume {percent} percent is above the maximum of {maximum}")]
    TooLoud { percent: u8, maximum: u8 },
}

impl Error {
    /// pactl itself cannot be run, so no other call will work either.
    pub fn is_fatal(&self) -> bool {
        matches!(self, Self::Missing { .. } | Self::Spawn { .. })
    }
}

/// One pactl call: the arguments after the program name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invocation {
    /// `None` is the sound server of this computer.
    pub server: Option<String>,
    pub json: bool,
    pub args: Vec<String>,
}

impl Invocation {
    pub fn new(server: Option<&str>, args: &[&str]) -> Self {
        Self {
            server: server.map(str::to_string),
            json: false,
            args: args.iter().map(|arg| arg.to_string()).collect(),
        }
    }

    pub fn json(mut self) -> Self {
        self.json = true;
        self
    }

    pub fn argv(&self) -> Vec<String> {
        let mut argv = Vec::new();
        if let Some(server) = &self.server {
            argv.push("-s".to_string());
            argv.push(server.clone());
        }
        if self.json {
            argv.push("--format=json".to_string());
        }
        argv.extend(self.args.iter().cloned());
        argv
    }

    /// The arguments as one line, for previews and logs.
    pub fn arguments(&self) -> String {
        self.argv().join(" ")
    }
}

#[derive(Clone, Debug)]
pub struct Pactl {
    pub program: PathBuf,
    pub timeout: Duration,
}

impl Pactl {
    fn program_name(&self) -> String {
        self.program.display().to_string()
    }

    fn spawn_error(&self, error: &std::io::Error) -> Error {
        if error.kind() == std::io::ErrorKind::NotFound {
            Error::Missing {
                program: self.program_name(),
            }
        } else {
            Error::Spawn {
                program: self.program_name(),
                message: error.to_string(),
            }
        }
    }

    fn timed_out(&self) -> Error {
        Error::Timeout {
            seconds: self.timeout.as_secs().max(1),
        }
    }

    pub async fn run(&self, invocation: &Invocation) -> Result<String, Error> {
        let child = tokio::process::Command::from(command(&self.program, invocation))
            // Dropping the timed-out future must not leave pactl behind.
            .kill_on_drop(true)
            .spawn()
            .map_err(|error| self.spawn_error(&error))?;
        let output = tokio::time::timeout(self.timeout, child.wait_with_output())
            .await
            .map_err(|_| self.timed_out())?
            .map_err(|error| self.spawn_error(&error))?;
        finish(output.status.success(), &output.stdout, &output.stderr)
    }

    /// [`Self::run`] without a runtime, for cleanup while the process exits.
    /// Only for calls with little output: the pipes are read after the exit.
    pub fn run_blocking(&self, invocation: &Invocation) -> Result<String, Error> {
        let mut child = command(&self.program, invocation)
            .spawn()
            .map_err(|error| self.spawn_error(&error))?;
        let deadline = Instant::now() + self.timeout;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Ok(None) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(self.timed_out());
                }
                Err(error) => return Err(self.spawn_error(&error)),
            }
        };
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        if let Some(mut pipe) = child.stdout.take() {
            let _ = pipe.read_to_end(&mut stdout);
        }
        if let Some(mut pipe) = child.stderr.take() {
            let _ = pipe.read_to_end(&mut stderr);
        }
        finish(status.success(), &stdout, &stderr)
    }

    /// Start a call that keeps running, such as `subscribe`.
    pub(crate) fn spawn(&self, invocation: &Invocation) -> Result<tokio::process::Child, Error> {
        tokio::process::Command::from(command(&self.program, invocation))
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|error| self.spawn_error(&error))
    }
}

fn command(program: &Path, invocation: &Invocation) -> std::process::Command {
    let mut command = std::process::Command::new(program);
    command
        .args(invocation.argv())
        // pactl translates its text output; the parsers read the English one.
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    command
}

fn finish(success: bool, stdout: &[u8], stderr: &[u8]) -> Result<String, Error> {
    if success {
        return Ok(String::from_utf8_lossy(stdout).into_owned());
    }
    let stderr = String::from_utf8_lossy(stderr);
    let message = stderr
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("pactl failed without a message");
    Err(Error::Failed {
        message: message.to_string(),
    })
}
