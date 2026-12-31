//! Who is in the subraum: login, logout, ETAs and the user list over EDI AMQP.
//!
//! Build a [`Request`] and await [`transport::execute`]. The user name is the
//! identity EDI books the login on, so every request but [`Request::list`]
//! needs the personal name and refuses to be built without one. Names are
//! sent exactly as given; EDI compares them case-sensitively.
//!
//! EDI answers every command with a line of text. The typed outcomes here are
//! read from the known texts; any other text is kept and reported as
//! `Unknown` instead of being guessed at. The user list is read from the
//! reply's `data` or, for the service that sends none, from its text. No
//! request is retried.

use std::time::Duration;

use chrono::{DateTime, Local, TimeZone, Utc};
use eyre::{Result, ensure, eyre};
use serde_json::{Value, json};

pub mod transport;

pub const DEFAULT_AMQP_URL: &str = "amqp://amqp.subraum.c3pb.de:5672/%2f";
pub const MAX_REPLY_BYTES: usize = 64 * 1024;
pub const MAX_USER_BYTES: usize = 256;

/// How to configure the name, for every refusal and hint.
pub const USER_HINT: &str = "set your name with --user <name> or SUBRAUMCTL_USER";

/// Connection settings. Debug is intentionally not derived: URLs may contain secrets.
#[derive(Clone)]
pub struct Options {
    pub amqp_url: String,
    /// Shared deadline for connection, setup, publication and the reply.
    pub timeout: Duration,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            amqp_url: DEFAULT_AMQP_URL.into(),
            timeout: Duration::from_secs(15),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Login,
    Logout,
    List,
    Eta,
    Uneta,
}

impl Operation {
    /// The EDI command, which is also the routing key.
    pub fn command(self) -> &'static str {
        match self {
            Self::Login => "login",
            Self::Logout => "logout",
            Self::List => "ul",
            Self::Eta => "eta",
            Self::Uneta => "uneta",
        }
    }
}

/// A validated command; it cannot be changed afterwards.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    operation: Operation,
    user: String,
    args: Option<String>,
}

impl Request {
    /// EDI greets the user audibly in the room when this logs them in.
    pub fn login(user: Option<&str>) -> Result<Self> {
        Self::personal(Operation::Login, user, None)
    }

    /// EDI announces the logout in the room like the login.
    pub fn logout(user: Option<&str>) -> Result<Self> {
        Self::personal(Operation::Logout, user, None)
    }

    /// `time` is a time of day: HHMM, HH:MM, HH:MM:SS or HHMMSS. EDI moves a
    /// time that has already passed today to tomorrow.
    pub fn eta(user: Option<&str>, time: &str) -> Result<Self> {
        // The missing name first: it is the error worth fixing first.
        let mut request = Self::personal(Operation::Eta, user, None)?;
        request.args = Some(parse_eta(time)?);
        Ok(request)
    }

    pub fn uneta(user: Option<&str>) -> Result<Self> {
        Self::personal(Operation::Uneta, user, None)
    }

    /// Reads everyone's state, so any sender name will do.
    pub fn list(user: &str) -> Result<Self> {
        validate_user(user)?;
        Ok(Self {
            operation: Operation::List,
            user: user.to_owned(),
            args: None,
        })
    }

    /// The commands that act on the user's own entry.
    fn personal(operation: Operation, user: Option<&str>, args: Option<String>) -> Result<Self> {
        let user = user.ok_or_else(|| {
            eyre!(
                "presence {} needs to know who you are: {USER_HINT}",
                operation.command()
            )
        })?;
        validate_user(user)?;
        Ok(Self {
            operation,
            user: user.to_owned(),
            args,
        })
    }

    pub fn operation(&self) -> Operation {
        self.operation
    }

    pub fn command(&self) -> &'static str {
        self.operation.command()
    }

    pub fn user(&self) -> &str {
        &self.user
    }

    pub fn args(&self) -> Option<&str> {
        self.args.as_deref()
    }

    pub fn read_only(&self) -> bool {
        self.operation == Operation::List
    }

    /// Whether EDI announces this command in the room.
    pub fn announced(&self) -> bool {
        matches!(self.operation, Operation::Login | Operation::Logout)
    }

    /// The payload without the reply address, as dry runs show it.
    pub fn preview(&self) -> Value {
        json!({"cmd": self.command(), "args": self.args, "user": self.user})
    }

    fn payload(&self, source: &str) -> Value {
        json!({"cmd": self.command(), "args": self.args, "user": self.user,
            "src": source, "dst": null})
    }
}

fn validate_user(user: &str) -> Result<()> {
    ensure!(!user.trim().is_empty(), "the user name must not be empty");
    ensure!(
        user.len() <= MAX_USER_BYTES,
        "the user name exceeds {MAX_USER_BYTES} bytes"
    );
    ensure!(
        !user.chars().any(char::is_control),
        "the user name must not contain control characters"
    );
    Ok(())
}

/// Check a time of day and return it as it is sent. EDI understands more
/// (dates, `+30`, `soon`); those are left out here because a typo in them
/// would only be reported by the service after the command was sent.
pub fn parse_eta(text: &str) -> Result<String> {
    let text = text.trim();
    let invalid =
        || eyre!("invalid ETA: use a time of day as HHMM, HH:MM, HH:MM:SS or HHMMSS (24 hours)");
    let fields: Vec<&str> = if text.contains(':') {
        text.split(':').collect()
    } else if text.is_ascii() && matches!(text.len(), 4 | 6) {
        (0..text.len())
            .step_by(2)
            .map(|i| &text[i..i + 2])
            .collect()
    } else {
        return Err(invalid());
    };
    ensure!(matches!(fields.len(), 2 | 3), invalid());
    for (index, field) in fields.iter().enumerate() {
        ensure!(
            field.len() == 2 && field.bytes().all(|byte| byte.is_ascii_digit()),
            invalid()
        );
        let limit = if index == 0 { 24 } else { 60 };
        ensure!(
            field.parse::<u8>().is_ok_and(|value| value < limit),
            invalid()
        );
    }
    Ok(text.to_owned())
}

/// What EDI answered. Each variant keeps the service's own text.
#[derive(Clone, Debug, PartialEq)]
pub enum Response {
    /// No connection, queue or publication was attempted.
    DryRun {
        command: &'static str,
        args: Option<String>,
        user: String,
    },
    Login {
        outcome: LoginOutcome,
        message: String,
    },
    Logout {
        outcome: LogoutOutcome,
        message: String,
    },
    Eta {
        outcome: EtaOutcome,
        message: String,
    },
    Uneta {
        outcome: UnetaOutcome,
        message: String,
    },
    List(Listing),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoginOutcome {
    /// This command logged the user in, and EDI greeted them.
    LoggedIn,
    /// The user was logged in before; nothing changed and nothing was announced.
    AlreadyLoggedIn,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogoutOutcome {
    /// `minutes` is how long the user was logged in, when EDI says so.
    LoggedOut {
        minutes: Option<i64>,
    },
    NotLoggedIn,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EtaOutcome {
    Set,
    /// EDI ignores the ETA of a user who is logged in.
    IgnoredLoggedIn,
    /// EDI could not read the time.
    Rejected,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnetaOutcome {
    Removed,
    NoEta,
    Unknown,
}

impl Response {
    /// The service's text, with control characters other than line breaks removed.
    pub fn message(&self) -> &str {
        match self {
            Self::DryRun { .. } => "",
            Self::Login { message, .. }
            | Self::Logout { message, .. }
            | Self::Eta { message, .. }
            | Self::Uneta { message, .. } => message,
            Self::List(listing) => &listing.message,
        }
    }

    /// A stable name for the outcome, for JSON output.
    pub fn outcome_name(&self) -> &'static str {
        match self {
            Self::DryRun { .. } => "dry_run",
            Self::Login { outcome, .. } => match outcome {
                LoginOutcome::LoggedIn => "logged_in",
                LoginOutcome::AlreadyLoggedIn => "already_logged_in",
                LoginOutcome::Unknown => "unknown",
            },
            Self::Logout { outcome, .. } => match outcome {
                LogoutOutcome::LoggedOut { .. } => "logged_out",
                LogoutOutcome::NotLoggedIn => "not_logged_in",
                LogoutOutcome::Unknown => "unknown",
            },
            Self::Eta { outcome, .. } => match outcome {
                EtaOutcome::Set => "eta_set",
                EtaOutcome::IgnoredLoggedIn => "ignored_logged_in",
                EtaOutcome::Rejected => "rejected",
                EtaOutcome::Unknown => "unknown",
            },
            Self::Uneta { outcome, .. } => match outcome {
                UnetaOutcome::Removed => "eta_removed",
                UnetaOutcome::NoEta => "no_eta",
                UnetaOutcome::Unknown => "unknown",
            },
            Self::List(_) => "list",
        }
    }
}

/// One user who is logged in or has announced an ETA (EDI clears the ETA on
/// login, so normally not both).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// As EDI stores it; not trimmed, not case-folded.
    pub user: String,
    pub logged_in: bool,
    /// Logged in since then. `None` also when the user is logged in but the
    /// reply was text only, which does not say since when.
    pub since: Option<DateTime<Utc>>,
    /// The ETA as a point in time, when the reply carried one.
    pub eta: Option<DateTime<Utc>>,
    /// The ETA as the service wrote it in a text-only reply: a time in the
    /// service's own time zone (`18:30`, `tomorrow 09:00`) or the quoted text
    /// the user set. It is not converted: the zone and the day are not known.
    pub eta_text: Option<String>,
}

impl Entry {
    pub fn has_eta(&self) -> bool {
        self.eta.is_some() || self.eta_text.is_some()
    }
}

/// The answer to `ul`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listing {
    /// Logged-in users first, then the ETAs. `None` when the reply had no
    /// usable `data` and its text is not a known list either: then only
    /// [`Self::message`] says who is there.
    pub entries: Option<Vec<Entry>>,
    /// EDI's own rendering of the list.
    pub message: String,
}

impl Listing {
    pub fn logged_in(&self) -> impl Iterator<Item = &Entry> {
        self.entries
            .iter()
            .flatten()
            .filter(|entry| entry.logged_in)
    }

    pub fn etas(&self) -> impl Iterator<Item = &Entry> {
        self.entries
            .iter()
            .flatten()
            .filter(|entry| !entry.logged_in)
    }

    /// `users` is `null` when only the text is known. Times are RFC 3339 in
    /// UTC and `null` when the reply did not carry them: `logged_in` and
    /// `eta_text` then say what is known.
    pub fn json(&self) -> Value {
        let time = |time: Option<DateTime<Utc>>| time.map(|time| time.to_rfc3339());
        json!({
            "users": self.entries.as_ref().map(|entries| entries
                .iter()
                .map(|entry| json!({
                    "user": entry.user,
                    "logged_in": entry.logged_in,
                    "logged_in_since": time(entry.since),
                    "eta": time(entry.eta),
                    "eta_text": entry.eta_text,
                }))
                .collect::<Vec<_>>()),
            "message": self.message,
        })
    }
}

/// The local time of day, with the date unless it is today.
pub fn local_time(time: DateTime<Utc>) -> String {
    time_label(time.with_timezone(&Local), Local::now())
}

fn time_label<Tz: TimeZone>(time: DateTime<Tz>, now: DateTime<Tz>) -> String
where
    Tz::Offset: std::fmt::Display,
{
    if time.date_naive() == now.date_naive() {
        time.format("%H:%M").to_string()
    } else {
        time.format("%Y-%m-%d %H:%M").to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payloads_carry_the_name_unchanged_and_null_arguments() {
        let name = " Alice Ünïcode ";
        for (request, command, args) in [
            (Request::login(Some(name)).unwrap(), "login", Value::Null),
            (Request::logout(Some(name)).unwrap(), "logout", Value::Null),
            (Request::uneta(Some(name)).unwrap(), "uneta", Value::Null),
            (Request::list(name).unwrap(), "ul", Value::Null),
            (
                Request::eta(Some(name), " 18:30 ").unwrap(),
                "eta",
                json!("18:30"),
            ),
        ] {
            assert_eq!(request.command(), command);
            assert_eq!(
                request.payload("subraumctl.recv.q"),
                json!({"cmd": command, "args": args, "user": name,
                    "src": "subraumctl.recv.q", "dst": null})
            );
            assert_eq!(request.read_only(), command == "ul");
            assert_eq!(request.announced(), matches!(command, "login" | "logout"));
        }
    }

    #[test]
    fn personal_commands_refuse_to_run_without_a_configured_name() {
        for result in [
            Request::login(None),
            Request::logout(None),
            Request::uneta(None),
            Request::eta(None, "18:30"),
        ] {
            let error = result.unwrap_err().to_string();
            assert!(
                error.contains("--user") && error.contains("SUBRAUMCTL_USER"),
                "{error}"
            );
        }
        for invalid in ["", "  ", "a\nb", &"x".repeat(MAX_USER_BYTES + 1)] {
            assert!(Request::login(Some(invalid)).is_err());
            assert!(Request::list(invalid).is_err());
        }
        assert!(Request::list("subraumctl").is_ok());
    }

    #[test]
    fn times_show_the_date_only_when_it_is_not_today() {
        let at = |text: &str| DateTime::parse_from_rfc3339(text).unwrap();
        let now = at("2026-12-30T23:30:00+01:00");
        assert_eq!(time_label(at("2026-12-30T00:05:00+01:00"), now), "00:05");
        assert_eq!(
            time_label(at("2026-12-31T00:05:00+01:00"), now),
            "2026-12-31 00:05"
        );
    }

    #[test]
    fn eta_accepts_the_four_time_of_day_forms_only() {
        for valid in ["1830", "18:30", "18:30:15", "183015", "00:00", "2359"] {
            assert_eq!(parse_eta(valid).unwrap(), valid);
        }
        for invalid in [
            "",
            "18",
            "183",
            "18305",
            "24:00",
            "18:60",
            "18:30:60",
            "1860",
            "8:30",
            "18.30",
            "18:30:",
            ":18:30",
            "18:30:15:00",
            "soon",
            "+30",
            "１８３０",
            "18 30",
            "-1:30",
        ] {
            assert!(parse_eta(invalid).is_err(), "{invalid:?}");
        }
    }
}
