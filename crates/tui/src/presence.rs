//! Who is in the subraum. Explicit, serial requests: the list is read when the
//! tab is opened and on refresh, never polled.
//!
//! EDI announces every login and logout in the room, so both are confirmed in
//! safe mode. `--auto-login` and `--auto-logout` send them without asking:
//! the option is the consent.

use std::time::Duration;

use crossterm::event::{Event as InputEvent, KeyCode, KeyEvent};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use tui_input::{Input, backend::crossterm::EventHandler};

use super::app::{App, Popup, Section, StatusKind};
use super::safe_mode::{ConfirmChoice, PendingCommand};
use super::traffic::{TrafficDirection, TrafficEntry, now_hms};
use subraumctl_presence::{
    Listing, LoginOutcome, LogoutOutcome, Operation, Options, Request, Response, USER_HINT,
    transport,
};

/// Longest the logout on exit may take: quitting must never hang on EDI.
pub const EXIT_LOGOUT_TIMEOUT: Duration = Duration::from_secs(3);

/// Presence settings of one TUI run.
#[derive(Clone, Default)]
pub struct PresenceOptions {
    pub connection: Options,
    /// The configured personal name. Without one only the list works.
    pub user: Option<String>,
    /// Send `login` once when the TUI starts.
    pub auto_login: bool,
    /// Send `logout` when the TUI exits, if this run logged the user in.
    pub auto_logout: bool,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Login,
    Logout,
    SetEta,
    RemoveEta,
    Refresh,
}

impl Action {
    pub const ALL: [Self; 5] = [
        Self::Login,
        Self::Logout,
        Self::SetEta,
        Self::RemoveEta,
        Self::Refresh,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Login => "Login",
            Self::Logout => "Logout",
            Self::SetEta => "Set ETA",
            Self::RemoveEta => "Remove ETA",
            Self::Refresh => "Refresh",
        }
    }
}

pub struct State {
    pub tx: Option<UnboundedSender<Request>>,
    /// Index into [`Action::ALL`].
    pub focus: usize,
    pub listing: Option<Listing>,
    /// First table row shown.
    pub scroll: usize,
    /// The list was requested at least once.
    pub attempted: bool,
    pub busy: bool,
    /// The latest command issued while busy.
    pub queued: Option<Request>,
    pub error: Option<String>,
    pub message: String,
    /// The ETA being typed.
    pub eta: Option<Input>,
    /// This run logged the user in and has not logged them out since. The
    /// only logins auto-logout may undo.
    pub logged_in_here: bool,
    /// A login was sent and EDI has not answered it yet.
    pub login_pending: bool,
    /// The automatic login waits for the first answer of the network check.
    pub auto_login_deferred: bool,
}

impl Default for State {
    fn default() -> Self {
        Self {
            tx: None,
            focus: Action::ALL.len() - 1,
            listing: None,
            scroll: 0,
            attempted: false,
            busy: false,
            queued: None,
            error: None,
            message: "Press r to read who is here".into(),
            eta: None,
            logged_in_here: false,
            login_pending: false,
            auto_login_deferred: false,
        }
    }
}

pub struct Event {
    pub request: Request,
    pub result: Result<Response, String>,
}

pub fn spawn_worker(
    options: Options,
    dry_run: bool,
    mut rx: UnboundedReceiver<Request>,
    tx: UnboundedSender<Event>,
) {
    tokio::spawn(async move {
        // One connection for the session, opened by the first request.
        let client = transport::client(&options);
        while let Some(request) = rx.recv().await {
            let result = transport::execute_with(&client, &request, dry_run)
                .await
                .map_err(|error| error.to_string());
            if tx.send(Event { request, result }).is_err() {
                break;
            }
        }
    });
}

/// What the TUI does about the user's login when it exits.
#[derive(Debug, PartialEq, Eq)]
pub enum ExitLogout {
    Nothing,
    /// This run logged the user in: log them out again.
    Send(Request),
    /// A login is unanswered, so it is unknown whether there is anything to
    /// undo. Logging out a login made elsewhere would be worse than a note.
    Unknown,
}

impl App {
    /// Auto-login and the first read, once the worker runs.
    pub(super) fn start_presence(&mut self) {
        let options = self.options.presence.clone();
        if (options.auto_login || options.auto_logout) && options.user.is_none() {
            self.set_status(
                format!("Auto-login and auto-logout do nothing without a name: {USER_HINT}"),
                StatusKind::Error,
            );
        } else if options.auto_login {
            if !self.options.connect {
                self.set_status("Auto-login skipped: --no-connect", StatusKind::Info);
            } else if self.network_answer_pending() {
                self.presence.auto_login_deferred = true;
            } else {
                self.auto_login();
            }
        }
        self.maybe_refresh_presence();
    }

    /// The automatic login waited for the network check; its answer is in.
    // Called by the network check, which not every build has.
    #[cfg_attr(not(feature = "netdetect"), allow(dead_code))]
    pub(super) fn resume_auto_login(&mut self) {
        if std::mem::take(&mut self.presence.auto_login_deferred) {
            self.auto_login();
        }
    }

    /// Log in, unless the network check ran and did not find the subraum:
    /// announcing an arrival from elsewhere would be wrong. Logging in from
    /// the Presence tab is not affected.
    fn auto_login(&mut self) {
        if self.network_check_denies_inside() {
            self.set_status(
                "Auto-login skipped: the check did not find the subraum network (l on Presence logs in)",
                StatusKind::Info,
            );
        } else if let Ok(request) = Request::login(self.options.presence.user.as_deref()) {
            self.send_presence(request);
        }
    }

    pub(super) fn exit_logout(&self) -> ExitLogout {
        let options = &self.options.presence;
        if !options.auto_logout {
            return ExitLogout::Nothing;
        }
        if self.presence.logged_in_here {
            return Request::logout(options.user.as_deref())
                .map_or(ExitLogout::Nothing, ExitLogout::Send);
        }
        if self.presence.login_pending {
            ExitLogout::Unknown
        } else {
            ExitLogout::Nothing
        }
    }

    pub(super) fn maybe_refresh_presence(&mut self) {
        if self.section == Section::Presence && self.options.connect && !self.presence.attempted {
            self.refresh_presence();
        }
    }

    pub(super) fn refresh_presence(&mut self) {
        let user = self.options.presence.user.as_deref();
        match Request::list(user.unwrap_or(crate::cli::DEFAULT_USER)) {
            Ok(request) => self.send_presence(request),
            Err(error) => self.set_status(error.to_string(), StatusKind::Error),
        }
    }

    pub(super) fn handle_presence_input(&mut self, key: KeyEvent) {
        let Some(input) = &mut self.presence.eta else {
            return;
        };
        match key.code {
            KeyCode::Esc => self.presence.eta = None,
            KeyCode::Enter => {
                match Request::eta(self.options.presence.user.as_deref(), input.value()) {
                    Ok(request) => {
                        self.presence.eta = None;
                        self.send_presence(request);
                    }
                    Err(error) => self.set_status(error.to_string(), StatusKind::Error),
                }
            }
            _ => {
                input.handle_event(&InputEvent::Key(key));
            }
        }
    }

    pub(super) fn handle_presence_key(&mut self, key: KeyEvent) {
        let count = Action::ALL.len();
        let rows = self
            .presence
            .listing
            .as_ref()
            .and_then(|listing| listing.entries.as_ref())
            .map_or(0, Vec::len);
        match key.code {
            KeyCode::Up => self.presence.focus = (self.presence.focus + count - 1) % count,
            KeyCode::Down => self.presence.focus = (self.presence.focus + 1) % count,
            KeyCode::PageUp => self.presence.scroll = self.presence.scroll.saturating_sub(5),
            KeyCode::PageDown => {
                self.presence.scroll = (self.presence.scroll + 5).min(rows.saturating_sub(1));
            }
            KeyCode::Enter => self.run_presence_action(Action::ALL[self.presence.focus]),
            KeyCode::Char('l') => self.run_presence_action(Action::Login),
            KeyCode::Char('o') => self.run_presence_action(Action::Logout),
            KeyCode::Char('e') => self.run_presence_action(Action::SetEta),
            KeyCode::Char('u') => self.run_presence_action(Action::RemoveEta),
            _ => {}
        }
    }

    fn run_presence_action(&mut self, action: Action) {
        let user = self.options.presence.user.as_deref();
        let request = match action {
            Action::Refresh => return self.refresh_presence(),
            Action::SetEta if user.is_some() => {
                self.presence.eta = Some(Input::default());
                return;
            }
            // Fails for the missing name, with the hint how to set it.
            Action::SetEta => Request::eta(user, ""),
            Action::Login => Request::login(user),
            Action::Logout => Request::logout(user),
            Action::RemoveEta => Request::uneta(user),
        };
        match request {
            Ok(request) if self.safe_mode && request.announced() => {
                self.popup = Some(Popup::ConfirmCommand {
                    pending: PendingCommand::Presence(request),
                    selected: ConfirmChoice::Cancel,
                });
            }
            Ok(request) => self.send_presence(request),
            Err(error) => self.set_status(error.to_string(), StatusKind::Error),
        }
    }

    pub(super) fn send_presence(&mut self, request: Request) {
        if self.presence.busy {
            self.presence.queued = Some(request);
            self.announce_queued("Presence");
            return;
        }
        let entry = presence_traffic(
            &request,
            if self.options.dry_run {
                TrafficDirection::Dry
            } else {
                TrafficDirection::Tx
            },
            request.preview().to_string(),
        );
        let operation = request.operation();
        if !self
            .presence
            .tx
            .as_ref()
            .is_some_and(|tx| tx.send(request).is_ok())
        {
            self.presence.error = Some("Presence worker is not running".into());
            self.set_status("Presence worker is not running", StatusKind::Error);
            return;
        }
        self.traffic.push(entry);
        self.presence.busy = true;
        self.presence.error = None;
        self.presence.attempted |= operation == Operation::List;
        self.presence.login_pending |= operation == Operation::Login;
        self.presence.message = match operation {
            Operation::List => "Reading who is here…",
            Operation::Login => "Logging in…",
            Operation::Logout => "Logging out…",
            Operation::Eta => "Setting ETA…",
            Operation::Uneta => "Removing ETA…",
        }
        .into();
    }

    pub(super) fn handle_presence_event(&mut self, event: Event) {
        self.presence.busy = false;
        self.presence.error = None;
        let operation = event.request.operation();
        self.presence.login_pending &= operation != Operation::Login;
        let mut changed = false;
        let (direction, message) = match event.result {
            Ok(Response::List(listing)) => {
                let message = match &listing.entries {
                    Some(_) => format!(
                        "{} logged in, {} with an ETA",
                        listing.logged_in().count(),
                        listing.etas().count()
                    ),
                    None => "EDI sent no readable list; showing its text".into(),
                };
                self.presence.listing = Some(listing);
                self.presence.scroll = 0;
                (TrafficDirection::Rx, message)
            }
            Ok(Response::DryRun { command, .. }) => {
                (TrafficDirection::Dry, format!("dry-run: {command}"))
            }
            Ok(response) => {
                match &response {
                    // "Already logged in" is somebody else's login: not ours to undo.
                    Response::Login { outcome, .. } => {
                        self.presence.logged_in_here |= *outcome == LoginOutcome::LoggedIn;
                    }
                    Response::Logout { outcome, .. } => {
                        self.presence.logged_in_here &= *outcome == LogoutOutcome::Unknown;
                    }
                    _ => {}
                }
                changed = true;
                (TrafficDirection::Rx, single_line(response.message()))
            }
            Err(error) => {
                self.presence.error = Some(error.clone());
                (TrafficDirection::Error, error)
            }
        };
        self.traffic
            .push(presence_traffic(&event.request, direction, message.clone()));
        self.presence.message = message.clone();
        self.set_status(
            message,
            if self.presence.error.is_some() {
                StatusKind::Error
            } else {
                StatusKind::Info
            },
        );
        if let Some(request) = self.presence.queued.take() {
            self.send_presence(request);
        } else if changed && self.section == Section::Presence {
            // Show the effect of the user's own command.
            self.refresh_presence();
        } else if changed {
            // The table is out of date: read it when the tab is opened.
            self.presence.attempted = false;
        }
    }

    #[cfg(feature = "tui-mouse")]
    pub(super) fn handle_presence_click(
        &mut self,
        mouse: crossterm::event::MouseEvent,
        double_click: bool,
    ) {
        use super::hits::Hit;
        if let Some(index) = self
            .hits
            .row(Hit::PresenceActions, mouse.column, mouse.row)
            .filter(|index| *index < Action::ALL.len())
        {
            self.presence.eta = None;
            self.presence.focus = index;
            if double_click {
                self.run_presence_action(Action::ALL[index]);
            }
        }
    }
}

/// Log the user out after the TUI has closed, if this run logged them in.
/// The outcome goes to stderr: the terminal is back to the shell by now.
pub async fn logout_on_exit(decision: ExitLogout, options: &Options, dry_run: bool) {
    let request = match decision {
        ExitLogout::Nothing => return,
        ExitLogout::Unknown => {
            crate::exit_note(format_args!(
                "a login was still unanswered, so auto-logout did nothing; \
                 check with `subraumctl presence list`"
            ));
            return;
        }
        ExitLogout::Send(request) => request,
    };
    let options = Options {
        timeout: options.timeout.min(EXIT_LOGOUT_TIMEOUT),
        ..options.clone()
    };
    // The transport may add a moment to remove its reply queue; cap that too.
    let result = tokio::time::timeout(
        EXIT_LOGOUT_TIMEOUT + Duration::from_secs(1),
        transport::execute(&options, &request, dry_run),
    )
    .await;
    match result {
        Ok(Ok(response)) => crate::exit_note(format_args!(
            "auto-logout: {}",
            single_line(response.message())
        )),
        Ok(Err(error)) => crate::exit_note(format_args!("auto-logout failed: {error}")),
        Err(_) => crate::exit_note(format_args!(
            "auto-logout timed out; you may still be logged in"
        )),
    }
}

/// Service text and names on one terminal line, without control characters.
pub fn single_line(text: &str) -> String {
    text.trim()
        .chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect()
}

fn presence_traffic(
    request: &Request,
    direction: TrafficDirection,
    payload: String,
) -> TrafficEntry {
    TrafficEntry {
        at: now_hms(),
        direction,
        transport: "amqp",
        target: format!("cmd/{}", request.command()),
        payload,
        note: Some("Presence EDI".into()),
        sections: Section::Overview.bit() | Section::Presence.bit(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        TuiOptions,
        cli::TuiView,
        testing::{self, press},
    };
    use tokio::sync::mpsc;

    fn options(user: Option<&str>) -> PresenceOptions {
        PresenceOptions {
            connection: Options {
                amqp_url: "invalid://PRIVATE:SECRET@unused".into(),
                timeout: Duration::ZERO,
            },
            user: user.map(str::to_owned),
            ..PresenceOptions::default()
        }
    }

    fn open(presence: PresenceOptions) -> (App, UnboundedReceiver<Request>) {
        let (tx, rx) = mpsc::unbounded_channel();
        let mut app = testing::app(TuiOptions {
            presence,
            // Like a normal start: automatic reads and auto-login are on.
            connect: true,
            ..testing::options(TuiView::Presence)
        });
        app.presence.tx = Some(tx);
        (app, rx)
    }

    fn answer(app: &mut App, request: Request, response: Response) {
        app.handle_presence_event(Event {
            request,
            result: Ok(response),
        });
    }

    fn login(outcome: LoginOutcome) -> Response {
        Response::Login {
            outcome,
            message: "Hi!".into(),
        }
    }

    fn list(entries: Option<Vec<subraumctl_presence::Entry>>) -> Response {
        Response::List(Listing {
            entries,
            message: "alice: logged in\nbob: 18:30".into(),
        })
    }

    #[test]
    fn auto_logout_only_undoes_a_login_of_this_run() {
        let me = Request::login(Some("alice")).unwrap();
        let out = Request::logout(Some("alice")).unwrap();
        let auto = |auto_login, auto_logout| PresenceOptions {
            auto_login,
            auto_logout,
            ..options(Some("alice"))
        };

        // Auto-login that logged in: undone on exit.
        let (mut app, mut rx) = open(auto(true, true));
        app.start_presence();
        assert_eq!(rx.try_recv().unwrap(), me);
        assert!(app.popup.is_none(), "the option is the consent");
        assert_eq!(app.exit_logout(), ExitLogout::Unknown);
        answer(&mut app, me.clone(), login(LoginOutcome::LoggedIn));
        assert_eq!(app.exit_logout(), ExitLogout::Send(out.clone()));
        // Logged out by hand in between: nothing left to undo.
        answer(
            &mut app,
            out.clone(),
            Response::Logout {
                outcome: LogoutOutcome::LoggedOut { minutes: Some(1) },
                message: "Cya. You subraumed for 1 mins".into(),
            },
        );
        assert_eq!(app.exit_logout(), ExitLogout::Nothing);

        // Logged in some other way before: not ours to log out.
        for outcome in [LoginOutcome::AlreadyLoggedIn, LoginOutcome::Unknown] {
            let (mut app, _rx) = open(auto(true, true));
            app.start_presence();
            answer(&mut app, me.clone(), login(outcome));
            assert_eq!(app.exit_logout(), ExitLogout::Nothing);
        }

        // Auto-login off: only a login made in this session counts.
        let (mut app, mut rx) = open(auto(false, true));
        app.start_presence();
        assert_eq!(rx.try_recv().unwrap(), Request::list("alice").unwrap());
        assert_eq!(app.exit_logout(), ExitLogout::Nothing);
        answer(&mut app, me.clone(), login(LoginOutcome::LoggedIn));
        assert_eq!(app.exit_logout(), ExitLogout::Send(out));

        // Auto-logout off: never, whoever logged in.
        let (mut app, _rx) = open(auto(true, false));
        app.start_presence();
        answer(&mut app, me.clone(), login(LoginOutcome::LoggedIn));
        assert_eq!(app.exit_logout(), ExitLogout::Nothing);

        // A failed login leaves nothing to undo.
        let (mut app, _rx) = open(auto(true, true));
        app.start_presence();
        app.handle_presence_event(Event {
            request: me,
            result: Err("presence reply timed out".into()),
        });
        assert_eq!(app.exit_logout(), ExitLogout::Nothing);
    }

    #[test]
    fn auto_login_needs_a_name_and_a_connecting_start() {
        let auto = |user| PresenceOptions {
            auto_login: true,
            auto_logout: true,
            ..options(user)
        };
        let (mut app, mut rx) = open(auto(None));
        app.section = Section::Overview;
        app.start_presence();
        assert!(rx.try_recv().is_err());
        let status = app.status.as_ref().unwrap().text.clone();
        assert!(status.contains("--user"), "{status}");
        assert_eq!(app.exit_logout(), ExitLogout::Nothing);

        let (mut app, mut rx) = open(auto(Some("alice")));
        app.options.connect = false;
        app.start_presence();
        assert!(rx.try_recv().is_err(), "no login and no automatic read");
    }

    #[cfg(feature = "netdetect")]
    #[test]
    fn auto_login_waits_for_the_network_check_and_only_runs_inside() {
        use crate::network::NetworkState;
        use crate::network::tests::{detecting, report};

        let start = || {
            let (tx, rx) = mpsc::unbounded_channel();
            let mut app = testing::app(TuiOptions {
                presence: PresenceOptions {
                    auto_login: true,
                    auto_logout: true,
                    ..options(Some("alice"))
                },
                ..detecting()
            });
            app.presence.tx = Some(tx);
            app.start_presence();
            (app, rx)
        };

        let (mut app, mut rx) = start();
        assert!(rx.try_recv().is_err(), "nothing before the check answers");
        assert_eq!(app.exit_logout(), ExitLogout::Nothing);
        app.handle_network_event(report(NetworkState::Inside));
        assert_eq!(
            rx.try_recv().unwrap(),
            Request::login(Some("alice")).unwrap()
        );
        // A later check never logs in again.
        app.handle_network_event(report(NetworkState::Inside));
        assert!(rx.try_recv().is_err());

        let (mut app, mut rx) = start();
        app.handle_network_event(report(NetworkState::Outside));
        assert!(rx.try_recv().is_err());
        let status = app.status.as_ref().unwrap().text.clone();
        assert!(
            status.contains("Auto-login skipped: the check did not find"),
            "{status}"
        );
        assert_eq!(app.exit_logout(), ExitLogout::Nothing);
    }

    #[test]
    fn login_and_logout_are_confirmed_in_safe_mode_and_need_a_name() {
        let (mut app, mut rx) = open(options(Some("alice")));
        for (key, request) in [
            ('l', Request::login(Some("alice")).unwrap()),
            ('o', Request::logout(Some("alice")).unwrap()),
        ] {
            press(&mut app, KeyCode::Char(key));
            assert!(matches!(
                &app.popup,
                Some(Popup::ConfirmCommand {
                    pending: PendingCommand::Presence(pending),
                    selected: ConfirmChoice::Cancel,
                }) if *pending == request
            ));
            press(&mut app, KeyCode::Enter);
            assert!(rx.try_recv().is_err(), "Cancel is preselected");
            press(&mut app, KeyCode::Char(key));
            press(&mut app, KeyCode::Char('y'));
            assert_eq!(rx.try_recv().unwrap(), request);
            // Any answer will do here: an unknown text changes no state.
            answer(&mut app, request, login(LoginOutcome::Unknown));
            // The table follows the user's own command.
            assert_eq!(rx.try_recv().unwrap(), Request::list("alice").unwrap());
            answer(&mut app, Request::list("alice").unwrap(), list(None));
        }
        // An ETA is typed, takes q like any text field, and is not confirmed.
        press(&mut app, KeyCode::Char('e'));
        for character in "q9".chars() {
            press(&mut app, KeyCode::Char(character));
        }
        press(&mut app, KeyCode::Enter);
        assert!(rx.try_recv().is_err() && app.presence.eta.is_some());
        press(&mut app, KeyCode::Esc);
        press(&mut app, KeyCode::Char('e'));
        for character in "18:30".chars() {
            press(&mut app, KeyCode::Char(character));
        }
        press(&mut app, KeyCode::Enter);
        assert_eq!(
            rx.try_recv().unwrap(),
            Request::eta(Some("alice"), "18:30").unwrap()
        );
        assert!(app.popup.is_none() && !app.should_quit);

        let (mut app, mut rx) = open(options(None));
        for key in ['l', 'o', 'e', 'u'] {
            press(&mut app, KeyCode::Char(key));
            assert!(app.popup.is_none() && app.presence.eta.is_none());
            assert!(
                app.status
                    .as_ref()
                    .unwrap()
                    .text
                    .contains("SUBRAUMCTL_USER")
            );
        }
        assert!(rx.try_recv().is_err());
        press(&mut app, KeyCode::Char('r'));
        assert_eq!(rx.try_recv().unwrap(), Request::list("subraumctl").unwrap());
    }

    #[test]
    fn the_tab_renders_the_list_its_fallback_and_the_noise_warning_at_80x24() {
        let (mut app, _rx) = open(options(Some("alice")));
        let screen = testing::screen(&mut app, 80, 24);
        for expected in ["Presence", "You: alice", "Login", "Remove ETA", "announced"] {
            assert!(screen.contains(expected), "missing {expected}: {screen}");
        }
        assert!(!screen.contains("SECRET"));
        let time = chrono::DateTime::from_timestamp(1_798_646_400, 0);
        let entry = |user: &str, here: bool| subraumctl_presence::Entry {
            user: user.into(),
            logged_in: here,
            since: time.filter(|_| here),
            eta: time.filter(|_| !here),
            eta_text: None,
        };
        answer(
            &mut app,
            Request::list("alice").unwrap(),
            list(Some(vec![entry("alice", true), entry("bob\u{1b}", false)])),
        );
        let screen = testing::screen(&mut app, 80, 24);
        for expected in ["alice", "logged in", "bob", "ETA"] {
            assert!(screen.contains(expected), "missing {expected}: {screen}");
        }
        answer(&mut app, Request::list("alice").unwrap(), list(None));
        let screen = testing::screen(&mut app, 80, 24);
        assert!(screen.contains("bob: 18:30"), "{screen}");

        let (mut app, _rx) = open(options(None));
        assert!(testing::screen(&mut app, 80, 24).contains("--user"));
    }

    #[tokio::test]
    async fn the_logout_on_exit_is_bounded_and_dry_runs_send_nothing() {
        let request = Request::logout(Some("alice")).unwrap();
        // A loopback listener that accepts and never answers: without the
        // bound, the AMQP handshake would wait for the configured two minutes.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let unreachable = Options {
            amqp_url: format!(
                "amqp://PRIVATE:SECRET@{}/%2f",
                listener.local_addr().unwrap()
            ),
            timeout: Duration::from_secs(120),
        };
        let started = std::time::Instant::now();
        logout_on_exit(ExitLogout::Send(request.clone()), &unreachable, true).await;
        logout_on_exit(ExitLogout::Unknown, &unreachable, false).await;
        logout_on_exit(ExitLogout::Nothing, &unreachable, false).await;
        assert!(started.elapsed() < Duration::from_secs(1));
        tokio::time::pause();
        let exit = logout_on_exit(ExitLogout::Send(request), &unreachable, false);
        tokio::time::timeout(EXIT_LOGOUT_TIMEOUT + Duration::from_secs(2), exit)
            .await
            .expect("quitting must not wait for EDI");
    }

    #[cfg(feature = "tui-mouse")]
    #[test]
    fn a_click_selects_an_action_and_a_double_click_runs_it() {
        use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
        let (mut app, mut rx) = open(options(Some("alice")));
        let (column, row) = testing::locate(&mut app, 100, 40, "Remove ETA");
        let click = MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column,
            row,
            modifiers: KeyModifiers::NONE,
        };
        app.handle_mouse(click);
        assert_eq!(Action::ALL[app.presence.focus], Action::RemoveEta);
        assert!(rx.try_recv().is_err());
        app.handle_mouse(click);
        assert_eq!(
            rx.try_recv().unwrap(),
            Request::uneta(Some("alice")).unwrap()
        );
    }
}
