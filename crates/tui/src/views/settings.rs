use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Cell, Paragraph, Row, Table, TableState, Wrap};

use crate::app::{App, FocusZone};
use crate::display::UNKNOWN;
use crate::hits::{Hit, table_rows};
use crate::restart;
use crate::settings::{Live, Pending};
use subraumctl_config::Source;

use super::{focused_border, panel, selection_style};

/// Shown where an option has no value.
const UNSET: &str = "-";
/// After the name of an option that an edit changes in the running session.
const LIVE: &str = "•";
/// After a file value that waits for a restart.
const PENDING: &str = "*";

pub fn draw(frame: &mut Frame, area: Rect, app: &App) {
    let rows = Layout::vertical([Constraint::Min(4), Constraint::Length(4)]).split(area);
    let state = &app.settings;
    let muted = Style::default().fg(app.theme.muted);

    let lines = state.lines();
    let heading = Style::default()
        .fg(app.theme.accent)
        .add_modifier(Modifier::BOLD);
    let items: Vec<Row> = lines
        .iter()
        .map(|line| {
            let Some(index) = *line else {
                // The heading of the options that follow.
                let next = lines.iter().skip_while(|other| *other != line).nth(1);
                let group = next
                    .and_then(|next| *next)
                    .map(|index| state.rows[index].option.group.as_str())
                    .unwrap_or_default();
                return Row::new(vec![Cell::from(Span::styled(group.to_owned(), heading))]);
            };
            let setting = &state.rows[index];
            let source_style = match setting.source {
                Source::Flag | Source::Env => Style::default().fg(app.theme.warning),
                Source::File => Style::default().fg(app.theme.accent),
                Source::Default => muted,
            };
            let file = setting.file_shown();
            // A flag or environment value hides the file either way.
            let pending = state.pending(index) == Pending::Restart;
            let name = setting.option.name();
            let live = match Live::of(&name) {
                Some(_) => format!(" {LIVE}"),
                None => String::new(),
            };
            Row::new(vec![
                Cell::from(format!(" {name}{live}")),
                // Without a value the program decides; say how, if known.
                match (setting.shown(), &setting.option.fallback) {
                    (Some(value), _) => Cell::from(value),
                    (None, Some(fallback)) => Cell::from(Span::styled(fallback.clone(), muted)),
                    (None, None) => Cell::from(UNSET),
                },
                Cell::from(Span::styled(setting.source.as_str(), source_style)),
                Cell::from(Span::styled(
                    format!(
                        "{}{}",
                        file.unwrap_or_else(|| UNSET.into()),
                        if pending {
                            format!(" {PENDING}")
                        } else {
                            String::new()
                        }
                    ),
                    if pending {
                        Style::default().fg(app.theme.accent)
                    } else {
                        muted
                    },
                )),
            ])
        })
        .collect();
    let widths = [
        Constraint::Length(24),
        Constraint::Fill(1),
        Constraint::Length(7),
        Constraint::Fill(1),
    ];
    let header = Row::new(["Option", "In effect", "Source", "Config file"])
        .style(muted.add_modifier(Modifier::BOLD));
    let table = Table::new(items, widths)
        .header(header)
        .block(
            panel("Settings")
                .border_style(focused_border(&app.theme, app.zone == FocusZone::Content)),
        )
        .row_highlight_style(selection_style(&app.theme));
    let mut table_state = TableState::default();
    table_state.select(lines.iter().position(|line| *line == Some(state.focus)));
    frame.render_stateful_widget(table, rows[0], &mut table_state);
    app.hits
        .set_rows(Hit::SettingsRows, table_rows(rows[0]), table_state.offset());

    let context = &app.options.config;
    let file = match &context.path {
        _ if context.disabled => "Config file: not used (--no-config); nothing can be saved".into(),
        Some(path) => format!("Config file: {}", path.display()),
        None => format!("Config file: {UNKNOWN} (neither XDG_CONFIG_HOME nor HOME is set)"),
    };
    let help = state
        .rows
        .get(state.focus)
        .map(|setting| {
            let option = &setting.option;
            let mut help = format!("{}: {}", option.flag(), option.help);
            if !option.possible.is_empty() {
                help.push_str(&format!(" [{}]", option.possible.join(", ")));
            }
            help
        })
        .unwrap_or_default();
    let any_live = (state.rows.iter()).any(|row| Live::of(&row.option.name()).is_some());
    // The content is 56 columns wide in an 80 column terminal: the help of
    // the option may wrap, the lines after it are kept short.
    let hint = vec![
        Line::from(help),
        Line::from(format!(
            "Edits: {}{PENDING} {}",
            // Not every build has an option that changes at once.
            if any_live {
                format!("{LIVE} apply at once, ")
            } else {
                String::new()
            },
            if restart::SUPPORTED {
                "apply after a restart (a)"
            } else {
                "apply at the next start"
            }
        )),
        Line::from(Span::styled(file, muted)),
        Line::from("A flag or environment variable wins over the file."),
    ];
    frame.render_widget(Paragraph::new(hint).wrap(Wrap { trim: true }), rows[1]);
}
