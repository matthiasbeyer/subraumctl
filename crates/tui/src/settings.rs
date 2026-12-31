//! The Settings tab: every option with its value and source. Editing a value
//! writes the configuration file. The running session keeps the values it
//! started with, except for the options [`Live`] names, which change at
//! once; everything else is applied by a restart.

use crossterm::event::{KeyCode, KeyEvent};
use subraumctl_config::{ConfigFile, Kind, Setting, Source};
use tui_input::Input;

use super::app::{App, Popup, StatusKind, TextInputMode, TextInputState};
use super::restart::{self, Restart};
use super::safe_mode::ConfirmChoice;

const PAGE: usize = 10;

/// The options an edit changes in the running session. To add one, name it
/// here and in [`Live::of`], and give it an arm in [`App::set_live`].
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Live {
    #[cfg(feature = "user")]
    User,
}

impl Live {
    /// `name` is the option's key, with its table for a `tui.` option.
    pub fn of(name: &str) -> Option<Self> {
        match name {
            #[cfg(feature = "user")]
            "user" => Some(Self::User),
            _ => None,
        }
    }
}

/// What the file says about an option, compared with the running session.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Pending {
    /// The session runs with what the file says.
    No,
    /// The file differs: a restart changes the value in effect.
    Restart,
    /// The file was edited in this session, but a flag or an environment
    /// variable sets the option, also after a restart.
    Shadowed,
}

pub struct State {
    pub focus: usize,
    /// The options as resolved at start. `file_value` follows the file; an
    /// edit applied live also changes `value` and `source`.
    pub rows: Vec<Setting>,
    /// What the file said at start, per row.
    started: Vec<Option<String>>,
}

impl State {
    /// Options of one group follow each other; the groups keep the order in
    /// which the command line defines them.
    pub fn new(mut rows: Vec<Setting>) -> Self {
        let mut groups: Vec<String> = Vec::new();
        for row in &rows {
            if !groups.contains(&row.option.group) {
                groups.push(row.option.group.clone());
            }
        }
        rows.sort_by_key(|row| groups.iter().position(|group| *group == row.option.group));
        let started = rows.iter().map(|row| row.file_value.clone()).collect();
        Self {
            focus: 0,
            rows,
            started,
        }
    }

    /// The lines of the table: `None` is the heading of the group that the
    /// following options belong to, `Some` an index into [`Self::rows`].
    pub fn lines(&self) -> Vec<Option<usize>> {
        let mut lines = Vec::with_capacity(self.rows.len() + 16);
        let mut group = None;
        for (index, row) in self.rows.iter().enumerate() {
            if group != Some(&row.option.group) {
                group = Some(&row.option.group);
                lines.push(None);
            }
            lines.push(Some(index));
        }
        lines
    }

    pub fn pending(&self, index: usize) -> Pending {
        let Some(row) = self.rows.get(index) else {
            return Pending::No;
        };
        let differs = match row.source {
            Source::Flag | Source::Env => {
                return if self.started.get(index) == Some(&row.file_value) {
                    Pending::No
                } else {
                    Pending::Shadowed
                };
            }
            Source::File => row.file_value != row.value,
            Source::Default => row.file_value.is_some(),
        };
        if differs {
            Pending::Restart
        } else {
            Pending::No
        }
    }

    /// How many options are [`Pending::Restart`] and [`Pending::Shadowed`].
    pub fn edits(&self) -> (usize, usize) {
        let count = |wanted| {
            (0..self.rows.len())
                .filter(|index| self.pending(*index) == wanted)
                .count()
        };
        (count(Pending::Restart), count(Pending::Shadowed))
    }
}

fn options(count: usize) -> String {
    match count {
        1 => "1 edited option".into(),
        count => format!("{count} edited options"),
    }
}

impl App {
    pub(super) fn handle_settings_key(&mut self, key: KeyEvent) {
        let last = self.settings.rows.len().saturating_sub(1);
        let focus = self.settings.focus;
        match key.code {
            KeyCode::Up => self.settings.focus = focus.checked_sub(1).unwrap_or(last),
            KeyCode::Down => self.settings.focus = if focus >= last { 0 } else { focus + 1 },
            KeyCode::PageUp => self.settings.focus = focus.saturating_sub(PAGE),
            KeyCode::PageDown => self.settings.focus = (focus + PAGE).min(last),
            KeyCode::Enter | KeyCode::Char(' ') => self.edit_setting(),
            KeyCode::Char('x') | KeyCode::Delete => self.unset_setting(),
            KeyCode::Char('a') => self.request_restart(),
            _ => {}
        }
    }

    #[cfg(feature = "tui-mouse")]
    pub(super) fn handle_settings_click(
        &mut self,
        mouse: crossterm::event::MouseEvent,
        double_click: bool,
    ) {
        let row = self
            .hits
            .row(super::hits::Hit::SettingsRows, mouse.column, mouse.row);
        // A click on a group heading selects nothing.
        let lines = self.settings.lines();
        if let Some(index) = row.and_then(|line| lines.get(line).copied().flatten()) {
            self.settings.focus = index;
            if double_click {
                self.edit_setting();
            }
        }
    }

    /// Flags toggle at once; everything else opens a text field.
    fn edit_setting(&mut self) {
        let index = self.settings.focus;
        let Some(setting) = self.settings.rows.get(index) else {
            return;
        };
        if setting.option.kind == Kind::Flag {
            let on = setting.file_value.as_deref() == Some("true");
            self.store_setting(index, Some(if on { "false" } else { "true" }));
            return;
        }
        // Start from what the file says, unless that holds a secret: a
        // password or the credentials of a URL are never put on screen.
        let text = if setting.file_shown() == setting.file_value {
            setting.file_value.clone().unwrap_or_default()
        } else {
            String::new()
        };
        self.text_input = Some(TextInputState {
            mode: TextInputMode::Setting {
                index,
                input: Input::new(text),
            },
        });
    }

    fn unset_setting(&mut self) {
        let index = self.settings.focus;
        match self.settings.rows.get(index) {
            Some(setting) if setting.file_value.is_some() => {
                self.store_setting(index, None);
            }
            Some(setting) => self.set_status(
                format!("{} is not set in the config file", setting.option.name()),
                StatusKind::Info,
            ),
            None => {}
        }
    }

    /// Write one option to the configuration file (`None` removes it) and
    /// report the outcome. `false` if nothing was written.
    pub(super) fn store_setting(&mut self, index: usize, text: Option<&str>) -> bool {
        match self.write_setting(index, text) {
            Ok((message, kind)) => {
                self.set_status(message, kind);
                true
            }
            Err(message) => {
                self.set_status(message, StatusKind::Error);
                false
            }
        }
    }

    fn write_setting(
        &mut self,
        index: usize,
        text: Option<&str>,
    ) -> Result<(String, StatusKind), String> {
        let context = &self.options.config;
        if context.disabled {
            return Err("Not saved: started with --no-config".into());
        }
        let path = context
            .path
            .clone()
            .ok_or("Not saved: neither XDG_CONFIG_HOME nor HOME is set")?;
        let option = self.settings.rows[index].option.clone();
        let name = option.name();
        let table = option.table.as_deref();
        // Read the file again: it may have been edited since the start.
        let mut file = ConfigFile::load_or_empty(&path).map_err(|error| error.to_string())?;
        match text {
            Some(text) => {
                let value = crate::cli::config::schema()
                    .parse_value(&option, text)
                    .map_err(|error| format!("{name}: {error}"))?;
                file.set(table, &option.key, value);
            }
            None => {
                file.unset(table, &option.key);
            }
        }
        file.save()
            .map_err(|error| format!("Not saved to {}: {error}", path.display()))?;
        self.settings.rows[index].file_value = file.get_text(table, &option.key);
        let saved = match text {
            Some(_) => format!("{name} saved to {}", path.display()),
            None => format!("{name} removed from {}", path.display()),
        };
        let row = &self.settings.rows[index];
        let winner = match row.source {
            Source::Flag => Some("flag"),
            Source::Env => Some("environment variable"),
            Source::File | Source::Default => None,
        };
        let applied = self.apply_live(index);
        Ok(match (applied, self.settings.pending(index)) {
            (Err(reason), _) => (
                format!("{saved} — not applied: {reason}"),
                StatusKind::Error,
            ),
            (Ok(true), _) => (
                format!("{saved} — applied to this session"),
                StatusKind::Success,
            ),
            (Ok(false), _) if winner.is_some() => (
                format!(
                    "{saved} — the {} keeps winning, also after a restart",
                    winner.unwrap_or_default()
                ),
                StatusKind::Info,
            ),
            (Ok(false), Pending::Restart) if restart::SUPPORTED => (
                format!("{saved} — applies after a restart (a)"),
                StatusKind::Success,
            ),
            (Ok(false), Pending::Restart) => (
                format!("{saved} — applies at the next start"),
                StatusKind::Success,
            ),
            // Back at the value this session runs with.
            (Ok(false), _) => (
                format!("{saved} — this session runs with it"),
                StatusKind::Success,
            ),
        })
    }

    /// Bring what the file now says about row `index` into the running
    /// session, if the option is one of [`Live`] and the file decides it.
    /// The row then shows the file's value as the one in effect, and the
    /// answer is `true`. `Err` says why the session keeps the old value for
    /// now; the row stays pending.
    fn apply_live(&mut self, index: usize) -> Result<bool, String> {
        let row = &self.settings.rows[index];
        let Some(live) = Live::of(&row.option.name()) else {
            return Ok(false);
        };
        // A flag or an environment variable decides, not the file.
        if matches!(row.source, Source::Flag | Source::Env) {
            return Ok(false);
        }
        let value = row.file_value.clone();
        self.set_live(live, value.clone())?;
        let row = &mut self.settings.rows[index];
        row.source = match value {
            Some(_) => Source::File,
            None => Source::Default,
        };
        row.value = value.or_else(|| row.option.default.clone());
        Ok(true)
    }

    /// One arm per live option; `None` is an option the file does not set.
    // Without `user` no option is live and `Live` has no value.
    #[cfg_attr(not(feature = "user"), allow(unused_variables))]
    fn set_live(&mut self, live: Live, value: Option<String>) -> Result<(), String> {
        match live {
            #[cfg(feature = "user")]
            Live::User => self.apply_user(value),
        }
    }

    /// `--user` for the running session: `None` is no personal name.
    #[cfg(feature = "user")]
    fn apply_user(&mut self, user: Option<String>) -> Result<(), String> {
        use subraumctl_presence::Operation;

        let old = self.options.presence.user.clone();
        if old == user {
            return Ok(());
        }
        // A login of this run belongs to the old name, and so does the
        // automatic logout that undoes it. Under a new name the exit would
        // log out somebody else and leave the old name logged in.
        let presence = &self.presence;
        let login_queued = (presence.queued.as_ref())
            .is_some_and(|request| request.operation() == Operation::Login);
        if presence.logged_in_here || presence.login_pending || login_queued {
            return Err(format!(
                "this run logged in as {}; log out first (o on Presence){}",
                old.as_deref().unwrap_or_default(),
                if restart::SUPPORTED {
                    " or restart (a)"
                } else {
                    ""
                }
            ));
        }
        // Pizzamat orders go under the personal name unless Pizzamat was
        // given a name of its own: by its option, or typed on its tab.
        let own_option = self
            .settings
            .rows
            .iter()
            .any(|row| row.option.name() == "pizzamat-user" && row.source != Source::Default);
        if !own_option && self.options.pizzamat.user == old.as_deref().unwrap_or_default() {
            self.options.pizzamat.user = user.clone().unwrap_or_default();
        }
        // Commands carry a name in any case.
        let name = (user.clone()).unwrap_or_else(|| crate::cli::DEFAULT_USER.to_owned());
        self.options.user.clone_from(&name);
        self.options.heizung.user.clone_from(&name);
        self.options.soundboard.user.clone_from(&name);
        self.user_name.send_replace(name);
        self.options.presence.user = user;
        Ok(())
    }

    /// `a`: restart to apply what the file says, after a confirmation.
    fn request_restart(&mut self) {
        let (pending, shadowed) = self.settings.edits();
        if pending == 0 {
            let text = match shadowed {
                0 => "Nothing to apply: this session runs with what the config file says".into(),
                count => format!(
                    "Nothing to apply: a flag or environment variable overrides the {}, \
                     also after a restart",
                    options(count)
                ),
            };
            self.set_status(text, StatusKind::Info);
        } else if restart::SUPPORTED {
            self.popup = Some(Popup::Restart {
                lines: self.restart_lines(pending, shadowed),
                selected: ConfirmChoice::Cancel,
            });
        } else {
            self.set_status(
                format!("The {} apply at the next start", options(pending)),
                StatusKind::Info,
            );
        }
    }

    /// What the restart popup says: the question, then what this run loses.
    fn restart_lines(&self, pending: usize, shadowed: usize) -> Vec<String> {
        let mut lines = vec![format!("Restart subraumctl to apply {}?", options(pending))];
        if shadowed > 0 {
            lines.push(format!(
                "{} more stay{} overridden by a flag or environment variable.",
                shadowed,
                if shadowed == 1 { "s" } else { "" }
            ));
        }
        lines.push(
            if self.options.connect {
                "The MQTT connection drops and is made again."
            } else {
                "The MQTT connection drops and stays closed (--no-connect)."
            }
            .into(),
        );
        #[cfg(feature = "audio-pulse")]
        lines.push("Audio tunnels of this run are removed.".into());
        #[cfg(feature = "user")]
        {
            use super::presence::ExitLogout;
            let presence = &self.options.presence;
            let logout = matches!(self.exit_logout(), ExitLogout::Send(_));
            let login = presence.auto_login && presence.user.is_some() && self.options.connect;
            match (logout, login) {
                (true, true) => lines.push(
                    "The room hears your logout and your login (--auto-logout, --auto-login)."
                        .into(),
                ),
                (true, false) => {
                    lines.push("The room hears your logout (--auto-logout).".into());
                }
                (false, true) => lines.push(
                    "The room hears your login, unless you are logged in (--auto-login).".into(),
                ),
                (false, false) => {}
            }
        }
        lines
    }

    /// The answer to the restart popup.
    pub(super) fn resolve_restart(&mut self, confirmed: bool) {
        if confirmed {
            self.restart = Some(Restart::Same);
            self.should_quit = true;
        } else {
            self.set_status(
                "Not restarted: the edits apply at the next start",
                StatusKind::Info,
            );
        }
    }

    /// Read the file again and show what it says now.
    pub(super) fn refresh_settings(&mut self) {
        let context = &self.options.config;
        let Some(path) = context.path.clone().filter(|_| !context.disabled) else {
            self.set_status("No config file to read", StatusKind::Info);
            return;
        };
        match ConfigFile::load_or_empty(&path) {
            Ok(file) => {
                for row in &mut self.settings.rows {
                    row.file_value = file.get_text(row.option.table.as_deref(), &row.option.key);
                }
                self.set_status(
                    format!("Config file {} read again", path.display()),
                    StatusKind::Success,
                );
            }
            Err(error) => self.set_status(error.to_string(), StatusKind::Error),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::path::PathBuf;

    use crossterm::event::KeyCode;

    use crate::TuiOptions;
    use crate::app::{App, Section, TextInputMode};
    use crate::cli::TuiView;
    use crate::testing::{self, press};

    /// A Settings tab over a config file in a fresh temporary directory,
    /// started as `subraumctl tui <args>`.
    fn app(name: &str, text: &str, args: &[&str]) -> (App, PathBuf) {
        let directory = std::env::temp_dir().join(format!(
            "subraumctl-tui-settings-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&directory);
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("config.toml");
        std::fs::write(&path, text).unwrap();
        let mut all: Vec<OsString> = vec!["subraumctl".into(), "--config-file".into()];
        all.push(path.clone().into());
        all.push("tui".into());
        all.extend(args.iter().map(OsString::from));
        // The variable would switch off the file these tests are about.
        std::env::remove_var("SUBRAUMCTL_NO_CONFIG");
        let cli = crate::cli::config::parse_from(all).unwrap();
        let app = testing::app(TuiOptions {
            config: cli.global.config,
            ..testing::options(TuiView::Settings)
        });
        (app, path)
    }

    fn focus(app: &mut App, name: &str) {
        app.settings.focus = app
            .settings
            .rows
            .iter()
            .position(|row| row.option.name() == name)
            .unwrap();
    }

    fn type_text(app: &mut App, text: &str) {
        for character in text.chars() {
            press(app, KeyCode::Char(character));
        }
    }

    #[test]
    fn the_tab_lists_values_with_their_source_and_masks_secrets() {
        let (mut app, path) = app(
            "list",
            "client-id = \"joni\"\npassword = \"hunter2\"\nbroker = \"tcp://file:1\"\n",
            &["--broker", "tcp://me:pw@flag:1"],
        );
        assert_eq!(app.section, Section::Settings);
        let screen = testing::screen(&mut app, 120, 40);
        assert!(screen.contains("* apply after a restart (a)"), "{screen}");
        assert!(screen.contains(&path.display().to_string()), "{screen}");
        assert!(
            !screen.contains("hunter2") && !screen.contains("pw@"),
            "{screen}"
        );
        // The words of the table row that starts with `name`.
        let row = |name: &str| {
            let start = screen
                .find(&format!("│ {name} "))
                .unwrap_or_else(|| panic!("{name} is not listed:\n{screen}"));
            let cells = screen[start..].trim_start_matches('│');
            let cells = cells.split('│').next().unwrap();
            cells.split_whitespace().collect::<Vec<_>>().join(" ")
        };
        assert_eq!(row("client-id"), "client-id joni file joni");
        assert_eq!(row("keep-alive"), "keep-alive 60 default -");
        assert_eq!(
            row("broker"),
            "broker tcp://********@flag:1 flag tcp://file:1"
        );
        assert_eq!(row("password"), "password ******** file ********");
        // Options stand under the heading they have in --help, and one
        // without a value shows what the program then uses.
        assert!(screen.contains("│MQTT "), "{screen}");
        assert_eq!(row("username"), "username - default -");
        let lines = app.settings.lines();
        assert_eq!(lines[0], None);
        assert_eq!(lines[1], Some(0));
        assert_eq!(app.settings.rows[0].option.group, "MQTT");
    }

    #[test]
    fn an_unset_option_shows_the_default_its_help_states() {
        let (mut app, _path) = app("fallback", "", &[]);
        let screen = testing::screen(&mut app, 120, 40);
        assert!(
            screen.contains(" client-id               subraumctl-<8 hex>"),
            "{screen}"
        );
    }

    #[test]
    fn editing_writes_the_config_file_after_clap_checked_the_value() {
        let (mut app, path) = app("edit", "# mine\nclient-id = \"joni\"\n", &[]);
        let read = || std::fs::read_to_string(&path).unwrap();

        // An invalid value keeps the field open and the file untouched.
        focus(&mut app, "keep-alive");
        press(&mut app, KeyCode::Enter);
        type_text(&mut app, "0");
        press(&mut app, KeyCode::Enter);
        assert!(matches!(
            app.text_input.as_ref().map(|input| &input.mode),
            Some(TextInputMode::Setting { .. })
        ));
        assert!(app.status.as_ref().unwrap().text.contains("1..=3600"));
        assert_eq!(read(), "# mine\nclient-id = \"joni\"\n");
        press(&mut app, KeyCode::Backspace);
        type_text(&mut app, "30");
        press(&mut app, KeyCode::Enter);
        assert!(app.text_input.is_none());
        assert_eq!(read(), "# mine\nclient-id = \"joni\"\nkeep-alive = 30\n");
        assert!(
            app.status
                .as_ref()
                .unwrap()
                .text
                .contains("after a restart (a)")
        );
        // The session keeps the value it started with.
        let row = &app.settings.rows[app.settings.focus];
        assert_eq!(row.value.as_deref(), Some("60"));
        assert_eq!(row.file_value.as_deref(), Some("30"));

        // Flags toggle, x removes, and a [tui] option lands in its table.
        focus(&mut app, "tui.no-safe-mode");
        press(&mut app, KeyCode::Enter);
        focus(&mut app, "client-id");
        press(&mut app, KeyCode::Char('x'));
        assert_eq!(
            read(),
            "# mine\nkeep-alive = 30\n\n[tui]\nno-safe-mode = true\n"
        );
        // Safe mode itself is untouched until the next start.
        assert!(app.safe_mode);
    }

    fn status(app: &App) -> &str {
        &app.status.as_ref().unwrap().text
    }

    /// Type `text` into the text field of option `name` and save it.
    fn edit(app: &mut App, name: &str, text: &str) {
        app.section = Section::Settings;
        focus(app, name);
        press(app, KeyCode::Enter);
        while app
            .text_input
            .as_ref()
            .is_some_and(|input| match &input.mode {
                TextInputMode::Setting { input, .. } => !input.value().is_empty(),
                _ => false,
            })
        {
            press(app, KeyCode::Backspace);
        }
        type_text(app, text);
        press(app, KeyCode::Enter);
        assert!(app.text_input.is_none(), "{}", status(app));
    }

    #[cfg(unix)]
    #[test]
    fn a_restart_is_offered_for_pending_edits_and_says_what_it_interrupts() {
        use crate::app::Popup;
        use crate::restart::Restart;
        use crate::settings::Pending;

        let (mut app, _path) = app("restart", "keep-alive = 30\n", &["--wait", "9"]);
        press(&mut app, KeyCode::Char('a'));
        assert!(app.popup.is_none());
        assert!(status(&app).contains("Nothing to apply: this session"));

        // An edit under a flag changes nothing, now or after a restart.
        edit(&mut app, "wait", "5");
        assert_eq!(app.settings.pending(app.settings.focus), Pending::Shadowed);
        assert!(status(&app).contains("the flag keeps winning"));
        press(&mut app, KeyCode::Char('a'));
        assert!(app.popup.is_none());
        assert!(status(&app).contains("overrides the 1 edited option"));

        edit(&mut app, "keep-alive", "40");
        assert_eq!(app.settings.pending(app.settings.focus), Pending::Restart);
        #[cfg(feature = "user")]
        {
            app.options.connect = true;
            app.options.presence.user = Some("alice".into());
            app.options.presence.auto_login = true;
            app.options.presence.auto_logout = true;
            app.presence.logged_in_here = true;
        }
        press(&mut app, KeyCode::Char('a'));
        let Some(Popup::Restart { lines, .. }) = &app.popup else {
            panic!("no restart popup: {}", status(&app));
        };
        assert_eq!(lines[0], "Restart subraumctl to apply 1 edited option?");
        assert!(lines[1].starts_with("1 more stays overridden by a flag"));
        assert!(lines[2].starts_with("The MQTT connection drops"));
        #[cfg(feature = "user")]
        assert_eq!(
            lines.last().unwrap(),
            "The room hears your logout and your login (--auto-logout, --auto-login)."
        );
        // The legend and the popup fit the smallest terminal.
        app.popup = None;
        let screen = testing::screen(&mut app, 80, 24);
        assert!(screen.contains("* apply after a restart (a)"), "{screen}");
        press(&mut app, KeyCode::Char('a'));
        let screen = testing::screen(&mut app, 80, 24);
        assert!(
            screen.contains("Apply settings") && screen.contains("[ Restart ]"),
            "{screen}"
        );
        press(&mut app, KeyCode::Char('n'));
        assert!(!app.should_quit && app.restart.is_none());

        // It asks whatever safe mode says.
        app.safe_mode = false;
        press(&mut app, KeyCode::Char('a'));
        assert!(!app.should_quit);
        press(&mut app, KeyCode::Char('y'));
        assert!(app.should_quit);
        assert_eq!(app.restart, Some(Restart::Same));
    }

    /// A session started as `alice` by the config file.
    #[cfg(feature = "user")]
    fn alice(name: &str, args: &[&str]) -> (App, PathBuf) {
        let (mut app, path) = app(name, "user = \"alice\"\n", args);
        app.options.user = "alice".into();
        app.options.heizung.user = "alice".into();
        app.options.soundboard.user = "alice".into();
        app.user_name.send_replace("alice".into());
        app.options.presence.user = Some("alice".into());
        app.options.pizzamat.user = "alice".into();
        app.options.dry_run = true;
        app.safe_mode = false;
        (app, path)
    }

    #[cfg(feature = "user")]
    #[test]
    fn a_new_user_name_applies_to_the_running_session() {
        use crate::settings::Pending;
        use subraumctl_config::Source;

        let (mut app, path) = alice("live", &[]);
        let (tx, mut presence) = tokio::sync::mpsc::unbounded_channel();
        app.presence.tx = Some(tx);
        let workers = app.user_name.subscribe();
        edit(&mut app, "user", "bob");
        assert!(status(&app).contains("applied to this session"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "user = \"bob\"\n");

        // The row shows the new name as the one in effect.
        let row = &app.settings.rows[app.settings.focus];
        assert_eq!(
            (row.value.as_deref(), row.source),
            (Some("bob"), Source::File)
        );
        assert_eq!(app.settings.pending(app.settings.focus), Pending::No);
        let screen = testing::screen(&mut app, 120, 40);
        assert!(screen.contains(" user •"), "{screen}");

        // MQTT commands, the two workers with options of their own, Pizzamat
        // and presence all send it from now on.
        app.section = Section::Alerts;
        app.alerts.focus = 5;
        press(&mut app, KeyCode::Enter);
        let entries = app.traffic.filtered(Section::Alerts);
        assert!(
            entries[0].payload.contains(r#""user":"bob""#),
            "{}",
            entries[0].payload
        );
        assert_eq!(*workers.borrow(), "bob");
        assert_eq!(app.options.heizung.user, "bob");
        assert_eq!(app.options.soundboard.user, "bob");
        assert_eq!(app.options.pizzamat.user, "bob");
        app.section = Section::Presence;
        press(&mut app, KeyCode::Char('l'));
        assert_eq!(presence.try_recv().unwrap().user(), "bob");
        assert!(testing::screen(&mut app, 120, 40).contains("You: bob"));
        app.presence.busy = false;
        app.presence.login_pending = false;

        // Without a name commands go out under the default one, and presence
        // refuses as it does when started without --user.
        app.section = Section::Settings;
        press(&mut app, KeyCode::Char('x'));
        let row = &app.settings.rows[app.settings.focus];
        assert_eq!((row.value.as_deref(), row.source), (None, Source::Default));
        assert_eq!(app.options.user, "subraumctl");
        assert_eq!(*workers.borrow(), "subraumctl");
        assert_eq!(app.options.pizzamat.user, "");
        app.section = Section::Presence;
        press(&mut app, KeyCode::Char('l'));
        assert!(presence.try_recv().is_err());
    }

    #[cfg(feature = "user")]
    #[test]
    fn a_name_from_elsewhere_or_with_a_login_of_this_run_is_kept() {
        use crate::presence::ExitLogout;
        use crate::settings::Pending;

        // Pizzamat keeps the name it was given for itself.
        let (mut app, _) = alice("own-pizzamat", &["--pizzamat-user", "carol"]);
        app.options.pizzamat.user = "carol".into();
        edit(&mut app, "user", "bob");
        assert_eq!(app.options.user, "bob");
        assert_eq!(app.options.pizzamat.user, "carol");

        // --user decides, whatever the file says.
        let (mut app, _) = alice("flag", &["--user", "alice"]);
        edit(&mut app, "user", "bob");
        assert_eq!(app.options.user, "alice");
        assert_eq!(app.options.presence.user.as_deref(), Some("alice"));
        assert_eq!(app.settings.pending(app.settings.focus), Pending::Shadowed);
        assert!(status(&app).contains("the flag keeps winning"));

        // This run logged alice in: its automatic logout stays hers.
        let (mut app, path) = alice("logged-in", &[]);
        app.options.presence.auto_logout = true;
        app.presence.logged_in_here = true;
        edit(&mut app, "user", "bob");
        assert!(status(&app).contains("log out first"), "{}", status(&app));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "user = \"bob\"\n");
        assert_eq!(app.options.user, "alice");
        assert_eq!(app.settings.pending(app.settings.focus), Pending::Restart);
        match app.exit_logout() {
            ExitLogout::Send(request) => assert_eq!(request.user(), "alice"),
            other => panic!("unexpected: {other:?}"),
        }
    }

    #[cfg(feature = "tui-mouse")]
    #[test]
    fn a_click_selects_the_row_under_the_pointer() {
        use crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
        let (mut app, _) = app("click", "", &[]);
        let (column, row) = testing::locate(&mut app, 120, 40, "keep-alive");
        app.handle_mouse(MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column,
            row,
            modifiers: KeyModifiers::NONE,
        });
        let focused = &app.settings.rows[app.settings.focus];
        assert_eq!(focused.option.name(), "keep-alive");
    }
}
