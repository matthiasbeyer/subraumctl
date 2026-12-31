//! Update checks and self-update from the TUI.
//!
//! GitHub is only contacted when the user asks for a check on the System tab,
//! or once at start with `--update-check`, at most once a day.

use std::path::PathBuf;
use std::time::Duration;

use crossterm::event::{KeyCode, KeyEvent};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use subraumctl_update::{Build, Check, Client, Refusal, Release, Source, unix_now};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};

use super::app::{App, Popup, StatusKind};
use super::display;
use super::safe_mode::ConfirmChoice;

/// The start check must never be noticed: it gives up quickly.
const BACKGROUND_TIMEOUT: Duration = Duration::from_secs(5);
const CHECK_TIMEOUT: Duration = Duration::from_secs(15);

/// Update settings of a TUI session.
#[derive(Clone, Debug)]
pub struct Options {
    pub build: Build,
    pub source: Source,
    /// `--update-check`: look for a release once at start.
    pub check_on_start: bool,
    /// Remembers the last check and a skipped version; `None` without a state
    /// directory.
    pub state_file: Option<PathBuf>,
    /// The running executable with symlinks resolved. It is what an update
    /// replaces and what a restart runs.
    pub executable: Result<PathBuf, Refusal>,
}

pub enum Command {
    Check,
    Install(Release),
    /// Do not offer this version again.
    Skip(String),
}

pub enum Event {
    /// The state file as it is now.
    Saved(subraumctl_update::State),
    Checked {
        /// The start check, as opposed to one the user asked for.
        background: bool,
        result: Result<Check, String>,
    },
    Installed {
        version: String,
        result: Result<(), String>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Busy {
    Checking,
    Installing(String),
}

pub struct State {
    pub tx: Option<UnboundedSender<Command>>,
    pub saved: subraumctl_update::State,
    /// Why this build cannot update itself, whatever the release.
    pub refusal: Option<Refusal>,
    pub busy: Option<Busy>,
    /// The last check or update the user asked for failed.
    pub error: Option<String>,
    /// The version an update installed; it runs after a restart.
    pub installed: Option<String>,
}

impl State {
    pub fn new(options: &Options) -> Self {
        let refusal = match &options.executable {
            Ok(executable) => subraumctl_update::local_refusal(&options.build, executable),
            Err(refusal) => Some(refusal.clone()),
        };
        Self {
            tx: None,
            saved: subraumctl_update::State::default(),
            refusal,
            busy: None,
            error: None,
            installed: None,
        }
    }
}

/// What the update popup offers. `Update` is left out when it cannot work.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Update,
    Later,
    Skip,
}

impl Choice {
    fn label(self) -> &'static str {
        match self {
            Self::Update => "Update",
            Self::Later => "Later",
            Self::Skip => "Skip this version",
        }
    }

    fn key(self) -> char {
        match self {
            Self::Update => 'u',
            Self::Later => 'l',
            Self::Skip => 's',
        }
    }
}

pub fn spawn_worker(
    options: Options,
    dry_run: bool,
    mut rx: UnboundedReceiver<Command>,
    tx: UnboundedSender<Event>,
) {
    tokio::spawn(async move {
        let mut saved = options
            .state_file
            .as_deref()
            .map(subraumctl_update::State::load)
            .unwrap_or_default();
        let _ = tx.send(Event::Saved(saved.clone()));
        let save = |saved: &subraumctl_update::State| {
            if let Some(path) = &options.state_file {
                if let Err(error) = saved.save(path) {
                    tracing::debug!("could not write {}: {error}", path.display());
                }
            }
            let _ = tx.send(Event::Saved(saved.clone()));
        };
        let client = Client::new(options.source.clone()).map_err(|error| error.to_string());
        let check = async |timeout| match &client {
            Ok(client) => client
                .check(&options.build, timeout)
                .await
                .map_err(|error| error.to_string()),
            Err(error) => Err(error.clone()),
        };

        if options.check_on_start && !dry_run && saved.check_due(unix_now()) {
            let result = check(BACKGROUND_TIMEOUT).await;
            // Only an answer counts as today's check: offline, the next
            // start tries again.
            if let Ok(found) = &result {
                saved.record(found, unix_now());
                save(&saved);
            }
            let _ = tx.send(Event::Checked {
                background: true,
                result,
            });
        }

        while let Some(command) = rx.recv().await {
            let event = match command {
                Command::Check => {
                    let result = check(CHECK_TIMEOUT).await;
                    if let Ok(found) = &result {
                        saved.record(found, unix_now());
                        save(&saved);
                    }
                    Event::Checked {
                        background: false,
                        result,
                    }
                }
                Command::Install(release) => {
                    let result = match (&client, &options.executable) {
                        (Ok(client), Ok(executable)) => client
                            .install(&options.build, &release, executable)
                            .await
                            .map_err(|error| error.to_string()),
                        (Err(error), _) => Err(error.clone()),
                        (_, Err(refusal)) => Err(refusal.to_string()),
                    };
                    Event::Installed {
                        version: release.version,
                        result,
                    }
                }
                Command::Skip(version) => {
                    saved.skipped = Some(version);
                    save(&saved);
                    continue;
                }
            };
            if tx.send(event).is_err() {
                break;
            }
        }
    });
}

impl App {
    fn update_choices(&self, release: &Release) -> Vec<Choice> {
        if self.update_refusal(release).is_some() {
            vec![Choice::Later, Choice::Skip]
        } else {
            vec![Choice::Update, Choice::Later, Choice::Skip]
        }
    }

    /// Why `release` cannot be installed from here.
    fn update_refusal(&self, release: &Release) -> Option<Refusal> {
        self.update
            .refusal
            .clone()
            .or_else(|| release.refusal(&self.options.update.build))
    }

    /// The System tab's "check now".
    pub(super) fn check_for_update(&mut self) {
        if let Some(version) = &self.update.installed {
            let text = format!("subraumctl {version} is installed — restart to use it");
            self.set_status(text, StatusKind::Info);
            return;
        }
        if self.options.dry_run {
            self.set_status(
                "Dry-run: GitHub is not asked for releases",
                StatusKind::Info,
            );
            return;
        }
        if self.update.busy.is_some() {
            self.set_status("The update check is already running", StatusKind::Info);
            return;
        }
        let sent = self
            .update
            .tx
            .as_ref()
            .is_some_and(|tx| tx.send(Command::Check).is_ok());
        if sent {
            self.update.busy = Some(Busy::Checking);
            self.update.error = None;
            self.set_status("Asking GitHub for releases…", StatusKind::Info);
        } else {
            self.set_status("Update worker stopped", StatusKind::Error);
        }
    }

    pub fn handle_update_event(&mut self, event: Event) {
        match event {
            Event::Saved(saved) => self.update.saved = saved,
            Event::Checked { background, result } => {
                if !background {
                    self.update.busy = None;
                }
                match result {
                    Ok(check) => self.update_checked(&check, background),
                    // The start check fails silently, for example offline.
                    Err(error) if background => tracing::debug!("update check failed: {error}"),
                    Err(error) => {
                        self.set_status(format!("Update check failed: {error}"), StatusKind::Error);
                        self.update.error = Some(error);
                    }
                }
            }
            Event::Installed { version, result } => {
                self.update.busy = None;
                match result {
                    Ok(()) => {
                        self.update.error = None;
                        self.update.installed = Some(version.clone());
                        self.set_status(
                            format!("subraumctl {version} installed"),
                            StatusKind::Success,
                        );
                        // Never replace a popup the user is in the middle of;
                        // the new version then simply runs from the next start.
                        if self.may_interrupt() {
                            self.popup = Some(Popup::UpdateRestart {
                                version,
                                selected: ConfirmChoice::Cancel,
                            });
                        }
                    }
                    Err(error) => {
                        self.set_status(format!("Update failed: {error}"), StatusKind::Error);
                        self.update.error = Some(error);
                    }
                }
            }
        }
    }

    fn update_checked(&mut self, check: &Check, background: bool) {
        let build = &self.options.update.build;
        let Some(release) = check.update(build) else {
            if !background {
                let text = match &check.latest {
                    Some(_) => format!("subraumctl {} is the latest release", build.version),
                    None => format!("{} has no releases", self.options.update.source.repo()),
                };
                self.set_status(text, StatusKind::Success);
            }
            return;
        };
        // A skipped version is only shown again when the user asks.
        if background && !self.update.saved.offers(&release.version) {
            return;
        }
        if self.may_interrupt() {
            self.popup = Some(Popup::UpdateOffer {
                release: release.clone(),
                current_is_release: check.current_is_release,
                selected: 0,
            });
        } else {
            let text = format!(
                "subraumctl {} is available — press u on the System tab",
                release.version
            );
            self.set_status(text, StatusKind::Info);
        }
    }

    /// Keys of the update popup. Returns the popup to keep open, if any.
    pub(super) fn handle_update_offer_key(
        &mut self,
        key: KeyEvent,
        release: Release,
        current_is_release: bool,
        mut selected: usize,
    ) -> Option<Popup> {
        let choices = self.update_choices(&release);
        let count = choices.len();
        selected = selected.min(count - 1);
        let choice = match key.code {
            // Closing the popup decides nothing: the version is offered again.
            KeyCode::Esc => Choice::Later,
            KeyCode::Enter => choices[selected],
            KeyCode::Up | KeyCode::Left | KeyCode::BackTab => {
                selected = (selected + count - 1) % count;
                return Some(Popup::UpdateOffer {
                    release,
                    current_is_release,
                    selected,
                });
            }
            KeyCode::Down | KeyCode::Right | KeyCode::Tab => {
                selected = (selected + 1) % count;
                return Some(Popup::UpdateOffer {
                    release,
                    current_is_release,
                    selected,
                });
            }
            code => match choices
                .iter()
                .find(|choice| code == KeyCode::Char(choice.key()))
            {
                Some(choice) => *choice,
                None => {
                    return Some(Popup::UpdateOffer {
                        release,
                        current_is_release,
                        selected,
                    });
                }
            },
        };
        let send = |app: &mut Self, command| {
            app.update
                .tx
                .as_ref()
                .is_some_and(|tx| tx.send(command).is_ok())
        };
        match choice {
            Choice::Update => {
                let version = release.version.clone();
                if send(self, Command::Install(release)) {
                    self.set_status(
                        format!("Downloading subraumctl {version}…"),
                        StatusKind::Info,
                    );
                    self.update.busy = Some(Busy::Installing(version));
                    self.update.error = None;
                } else {
                    self.set_status("Update worker stopped", StatusKind::Error);
                }
            }
            Choice::Later => self.set_status("Update postponed", StatusKind::Info),
            Choice::Skip => {
                let text = format!("subraumctl {} will not be offered again", release.version);
                // Kept here as well, in case the state file cannot be written.
                self.update.saved.skipped = Some(release.version.clone());
                send(self, Command::Skip(release.version));
                self.set_status(text, StatusKind::Info);
            }
        }
        None
    }

    /// The answer to "restart now?" after an update.
    pub(super) fn resolve_update_restart(&mut self, version: &str, confirmed: bool) {
        if confirmed {
            self.restart = Some(super::restart::Restart::Updated);
            self.should_quit = true;
        } else {
            self.set_status(
                format!("subraumctl {version} runs from the next start"),
                StatusKind::Info,
            );
        }
    }

    /// Lines of the update popup.
    pub(super) fn update_offer_lines(
        &self,
        release: &Release,
        current_is_release: bool,
        selected: usize,
    ) -> Vec<Line<'static>> {
        let build = &self.options.update.build;
        let muted = Style::default().fg(self.theme.muted);
        let mut lines = vec![
            Line::from(format!("subraumctl {} is available.", release.version)),
            Line::from(format!("Published: {}", release.published_at)),
            Line::from(format!("Running:   {}", build.version)),
        ];
        if !current_is_release {
            lines.push(Line::from(Span::styled(
                "The running build is not a release, so it may be newer.",
                Style::default().fg(self.theme.warning),
            )));
        }
        if let Some(refusal) = self.update_refusal(release) {
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                format!("It cannot be installed from here: {refusal}"),
                Style::default().fg(self.theme.warning),
            )));
        }
        lines.push(Line::from(""));
        let choices = self.update_choices(release);
        let selected = selected.min(choices.len() - 1);
        for (index, choice) in choices.into_iter().enumerate() {
            let (marker, style) = if index == selected {
                ("> ", super::views::selection_style(&self.theme))
            } else {
                ("  ", Style::default())
            };
            lines.push(Line::from(Span::styled(
                format!("{marker}{:<18} {}", choice.label(), choice.key()),
                style,
            )));
        }
        lines.push(Line::from(""));
        lines.push(Line::from(Span::styled(
            "↑↓ choose   Enter run   Esc/q later",
            muted,
        )));
        lines
    }

    /// Lines of the System tab's update panel.
    pub(super) fn update_status_lines(&self) -> Vec<Line<'static>> {
        let options = &self.options.update;
        let build = &options.build;
        let state = &self.update;
        let label = |label: &str, value: String, style: Style| {
            Line::from(vec![
                Span::styled(
                    format!("{label:<12}"),
                    Style::default().fg(self.theme.muted),
                ),
                Span::styled(value, style),
            ])
        };
        let plain = Style::default();
        let variant = build.variant.as_deref().unwrap_or("not a release build");
        let mut lines = vec![label(
            "Version",
            format!("{} ({}, {variant})", build.version, build.target),
            plain,
        )];

        let age = state
            .saved
            .last_check
            .map(|at| display::ago(unix_now().saturating_sub(at)));
        let (text, style) = match (&state.busy, age, &state.saved.latest) {
            (Some(Busy::Checking), ..) => ("asking GitHub…".to_string(), plain),
            (_, None, _) => ("never".to_string(), plain),
            (_, Some(age), Some(latest)) if *latest == build.version => (
                format!("{age}: this is the latest release"),
                Style::default().fg(self.theme.success),
            ),
            (_, Some(age), Some(latest)) => {
                let skipped = if state.saved.offers(latest) {
                    ""
                } else {
                    " (skipped)"
                };
                (
                    format!("{age}: {latest} is available{skipped}"),
                    Style::default().fg(self.theme.warning),
                )
            }
            (_, Some(age), None) => (
                format!("{age}: {} has no releases", options.source.repo()),
                plain,
            ),
        };
        lines.push(label("Last check", text, style));

        let (text, style) = match (&state.busy, &state.installed, &state.refusal) {
            (Some(Busy::Installing(version)), ..) => (format!("installing {version}…"), plain),
            (_, Some(version), _) => (
                format!("{version} is installed and runs after a restart"),
                Style::default().fg(self.theme.success),
            ),
            (_, None, Some(refusal)) => (
                format!("not possible: {refusal}"),
                Style::default().fg(self.theme.muted),
            ),
            (_, None, None) => ("possible".to_string(), plain),
        };
        lines.push(label("Self-update", text, style));
        if let Some(error) = &state.error {
            lines.push(label(
                "Error",
                error.clone(),
                Style::default().fg(self.theme.error),
            ));
        }
        lines
    }
}

#[cfg(test)]
impl Options {
    /// A release build that could update itself, with nothing to reach.
    pub(crate) fn for_tests() -> Self {
        Self {
            build: Build {
                version: "0.1.0-gaaaaaaaaaaaa".into(),
                target: "x86_64-unknown-linux-gnu".into(),
                variant: Some("default".into()),
            },
            // Nothing listens on port 1: a request fails at once.
            source: Source::new("o/r", "http://127.0.0.1:1").unwrap(),
            check_on_start: false,
            state_file: None,
            executable: Err(Refusal::UnknownExecutable),
        }
    }
}

#[cfg(test)]
mod tests {
    use subraumctl_update::{Asset, CHECK_INTERVAL_SECS, SUBRAUMCTL};
    use tokio::sync::mpsc;

    use super::*;
    use crate::cli::TuiView;
    use crate::testing::{self, press, screen};

    const NEW: &str = "0.1.0-gbbbbbbbbbbbb";

    fn release(build: &Build) -> Release {
        let asset = |name: String| Asset {
            url: format!("https://example.invalid/{name}"),
            name,
            size: 1,
        };
        Release {
            version: NEW.into(),
            published_at: "2026-01-02T10:00:00Z".into(),
            assets: vec![
                asset(build.asset_name(SUBRAUMCTL, NEW).unwrap()),
                asset("SHA256SUMS".into()),
            ],
        }
    }

    /// An app that could update itself, and what it sends to the worker.
    fn app() -> (App, UnboundedReceiver<Command>) {
        let mut app = testing::app(testing::options(TuiView::System));
        let (tx, rx) = mpsc::unbounded_channel();
        app.update.tx = Some(tx);
        app.update.refusal = None;
        (app, rx)
    }

    fn found(app: &mut App, background: bool) {
        let latest = Some(release(&app.options.update.build));
        app.handle_update_event(Event::Checked {
            background,
            result: Ok(Check {
                latest,
                current_is_release: true,
            }),
        });
    }

    #[test]
    fn a_found_release_is_offered_and_installed_on_request() {
        let (mut app, mut commands) = app();
        found(&mut app, true);
        let text = screen(&mut app, 100, 30);
        for expected in [
            "0.1.0-gbbbbbbbbbbbb is available",
            "> Update",
            "Later",
            "Skip this version",
        ] {
            assert!(text.contains(expected), "{expected}");
        }

        press(&mut app, KeyCode::Enter);
        assert!(
            matches!(commands.try_recv(), Ok(Command::Install(release)) if release.version == NEW)
        );
        assert_eq!(app.update.busy, Some(Busy::Installing(NEW.into())));

        app.handle_update_event(Event::Installed {
            version: NEW.into(),
            result: Ok(()),
        });
        assert!(screen(&mut app, 100, 30).contains("Restart"));
        press(&mut app, KeyCode::Char('n'));
        assert!(!app.should_quit && app.restart.is_none());
        assert!(screen(&mut app, 100, 30).contains("runs after a restart"));

        app.popup = Some(Popup::UpdateRestart {
            version: NEW.into(),
            selected: ConfirmChoice::Cancel,
        });
        press(&mut app, KeyCode::Char('y'));
        assert!(app.should_quit && app.restart == Some(crate::restart::Restart::Updated));
    }

    #[test]
    fn a_skipped_version_is_not_offered_again_unless_asked_for() {
        let (mut app, mut commands) = app();
        found(&mut app, true);
        press(&mut app, KeyCode::Char('s'));
        assert!(app.popup.is_none());
        assert!(matches!(commands.try_recv(), Ok(Command::Skip(version)) if version == NEW));

        found(&mut app, true);
        assert!(app.popup.is_none(), "skipped at the start check");
        press(&mut app, KeyCode::Char('u'));
        assert!(matches!(commands.try_recv(), Ok(Command::Check)));
        found(&mut app, false);
        assert!(matches!(app.popup, Some(Popup::UpdateOffer { .. })));
        press(&mut app, KeyCode::Esc);
        assert!(commands.try_recv().is_err(), "later decides nothing");
    }

    #[test]
    fn an_offer_never_opens_under_the_fingers_of_someone_typing() {
        let (mut app, mut commands) = app();
        // A search on the Soundboard tab is being typed when the check answers.
        app.soundboard.editing = true;
        found(&mut app, true);
        assert!(app.popup.is_none());
        let status = app.status.as_ref().unwrap().text.clone();
        assert!(status.contains("is available"), "{status}");
        assert!(commands.try_recv().is_err());
    }

    #[test]
    fn a_build_that_cannot_update_itself_says_why_and_offers_no_update() {
        let (mut app, mut commands) = app();
        app.update.refusal = Some(Refusal::NixStore {
            path: "/nix/store/x/bin/subraumctl".into(),
        });
        found(&mut app, false);
        let text = screen(&mut app, 120, 30);
        assert!(text.contains("managed by Nix"));
        assert!(!text.contains("Update   "), "no update choice");
        press(&mut app, KeyCode::Char('u'));
        press(&mut app, KeyCode::Enter);
        assert!(commands.try_recv().is_err());
        assert!(screen(&mut app, 120, 30).contains("not possible"));

        // A failed start check is not worth a message.
        app.status = None;
        app.handle_update_event(Event::Checked {
            background: true,
            result: Err("GitHub request failed: connection refused".into()),
        });
        assert!(app.status.is_none() && app.update.error.is_none());
    }

    async fn worker_events(options: Options, commands: Vec<Command>) -> Vec<Event> {
        let (tx, rx) = mpsc::unbounded_channel();
        let (event_tx, mut events) = mpsc::unbounded_channel();
        for command in commands {
            tx.send(command).unwrap();
        }
        drop(tx);
        spawn_worker(options, false, rx, event_tx);
        let mut seen = Vec::new();
        while let Some(event) = events.recv().await {
            seen.push(event);
        }
        seen
    }

    #[tokio::test]
    async fn the_start_check_runs_at_most_once_a_day_and_only_when_enabled() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("update.json");
        let checks = |events: &[Event]| {
            events
                .iter()
                .filter(|event| {
                    matches!(
                        event,
                        Event::Checked {
                            background: true,
                            result: Err(_)
                        }
                    )
                })
                .count()
        };
        let mut options = Options::for_tests();
        options.state_file = Some(path.clone());
        assert_eq!(checks(&worker_events(options.clone(), vec![]).await), 0);

        options.check_on_start = true;
        assert_eq!(checks(&worker_events(options.clone(), vec![]).await), 1);
        assert!(!path.exists(), "a failed check is not remembered");

        let recent = subraumctl_update::State {
            last_check: Some(unix_now() - CHECK_INTERVAL_SECS + 60),
            ..Default::default()
        };
        recent.save(&path).unwrap();
        let events = worker_events(options.clone(), vec![Command::Skip(NEW.into())]).await;
        assert_eq!(checks(&events), 0);
        let saved = subraumctl_update::State::load(&path);
        assert_eq!(saved.skipped.as_deref(), Some(NEW));
        assert_eq!(saved.last_check, recent.last_check);

        let old = subraumctl_update::State {
            last_check: Some(unix_now() - CHECK_INTERVAL_SECS),
            ..saved
        };
        old.save(&path).unwrap();
        assert_eq!(checks(&worker_events(options, vec![]).await), 1);
    }
}
