use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::Style,
    text::Line,
    widgets::{List, ListItem, Paragraph, Row, Table, TableState, Wrap},
};

use super::super::app::{App, FocusZone};
use super::super::display;
use super::super::hits::{Hit, list_rows};
use super::super::presence::{Action, single_line};
use super::{focused_border, list_state, panel, selection_style};
use subraumctl_presence::{USER_HINT, local_time};

pub fn draw(frame: &mut Frame, area: Rect, app: &App) {
    let rows = Layout::vertical([
        Constraint::Length(3),
        Constraint::Min(5),
        Constraint::Length(2),
    ])
    .split(area);
    let state = &app.presence;
    let options = &app.options.presence;
    let focused = app.zone == FocusZone::Content;

    if let Some(input) = &state.eta {
        let width = rows[0].width.saturating_sub(2) as usize;
        let scroll = input.visual_scroll(width.max(1));
        frame.render_widget(
            Paragraph::new(input.value())
                .scroll((0, scroll.min(u16::MAX as usize) as u16))
                .block(
                    panel("ETA: HHMM or HH:MM (Enter sends, Esc cancels)")
                        .border_style(focused_border(&app.theme, focused)),
                ),
            rows[0],
        );
        if focused && width > 0 && rows[0].height >= 3 {
            frame.set_cursor_position((
                rows[0].x + 1 + input.visual_cursor().saturating_sub(scroll).min(width - 1) as u16,
                rows[0].y + 1,
            ));
        }
    } else {
        let identity = match &options.user {
            Some(user) => {
                let mut line = format!("You: {}", single_line(user));
                for (on, label) in [
                    (options.auto_login, "auto-login"),
                    (options.auto_logout, "auto-logout"),
                ] {
                    if on {
                        line.push_str(" · ");
                        line.push_str(label);
                    }
                }
                line
            }
            None => format!("You: {} ({USER_HINT})", display::NONE),
        };
        let message = if state.busy {
            super::busy_label(&format!("Busy: {}", state.message), state.queued.is_some())
        } else if let Some(error) = &state.error {
            format!("Error: {error}")
        } else if app.options.dry_run {
            format!("Dry-run: no AMQP requests. {}", state.message)
        } else {
            state.message.clone()
        };
        let greeting = match &options.user {
            Some(user) if !crate::cli::greeting_scripts_accept(user) => {
                "EDI's greeting scripts will not run for this name"
            }
            _ => "",
        };
        frame.render_widget(
            Paragraph::new(vec![
                Line::from(identity),
                Line::styled(
                    message,
                    Style::default().fg(if state.error.is_some() {
                        app.theme.error
                    } else {
                        app.theme.muted
                    }),
                ),
                Line::styled(greeting, Style::default().fg(app.theme.warning)),
            ]),
            rows[0],
        );
    }

    let columns = Layout::horizontal([Constraint::Length(16), Constraint::Min(10)]).split(rows[1]);
    let actions: Vec<ListItem> = Action::ALL
        .iter()
        .map(|action| ListItem::new(action.label()))
        .collect();
    let list = List::new(actions)
        .block(panel("Actions").border_style(focused_border(&app.theme, focused)))
        .highlight_style(selection_style(&app.theme))
        .highlight_symbol("> ");
    let mut actions_state = list_state(Some(state.focus));
    frame.render_stateful_widget(list, columns[0], &mut actions_state);
    app.hits.set_rows(
        Hit::PresenceActions,
        list_rows(columns[0]),
        actions_state.offset(),
    );

    draw_list(frame, columns[1], app);

    let note = if app.safe_mode {
        "Login and logout are announced in the room (speech, chat, scripts); safe mode asks first."
    } else {
        "Login and logout are announced in the room (speech, chat, scripts)."
    };
    frame.render_widget(
        Paragraph::new(note)
            .style(Style::default().fg(app.theme.warning))
            .wrap(Wrap { trim: true }),
        rows[2],
    );
}

fn draw_list(frame: &mut Frame, area: Rect, app: &App) {
    let title = "Who is here";
    let Some(listing) = &app.presence.listing else {
        frame.render_widget(
            Paragraph::new(display::unread("presence list")).block(panel(title)),
            area,
        );
        return;
    };
    let Some(entries) = &listing.entries else {
        // Neither data nor a readable list: EDI's own text is all there is.
        frame.render_widget(
            Paragraph::new(listing.message.as_str())
                .wrap(Wrap { trim: false })
                .block(panel(format!("{title} (EDI's text)"))),
            area,
        );
        return;
    };
    if entries.is_empty() {
        frame.render_widget(
            Paragraph::new("Nobody is logged in and no ETA is set").block(panel(title)),
            area,
        );
        return;
    }
    let rows = entries.iter().map(|entry| {
        // A text-only reply has no login time and gives the ETA as text.
        let (status, time) = if entry.logged_in {
            let time = entry.since.map_or("here".into(), |since| {
                format!("since {}", local_time(since))
            });
            ("logged in", time)
        } else if let Some(eta) = entry.eta {
            ("ETA", local_time(eta))
        } else if let Some(text) = &entry.eta_text {
            ("ETA", single_line(text))
        } else {
            ("", String::new())
        };
        Row::new(vec![single_line(&entry.user), status.to_string(), time])
    });
    let table = Table::new(
        rows,
        [
            Constraint::Percentage(40),
            Constraint::Length(9),
            Constraint::Min(11),
        ],
    )
    .header(Row::new(["User", "Status", "Time"]).style(Style::default().fg(app.theme.accent)))
    .block(panel(title));
    frame.render_stateful_widget(
        table,
        area,
        &mut TableState::default().with_offset(app.presence.scroll),
    );
}
