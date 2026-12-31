//! Top-level TUI layout: header, sidebar, content, traffic, log, footer and popups.

use std::time::Instant;

use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, List, ListItem, ListState, Paragraph, Wrap};
use throbber_widgets_tui::Throbber;
use tui_logger::TuiLoggerSmartWidget;

use crate::color::Theme;

use super::app::{
    App, ConnectionAction, FocusZone, Popup, Section, StatusKind, TextInputMode, TextInputState,
};
use super::display;
use super::hits::{Hit, list_rows};
use super::keymap::{self, KeyBinding};
use super::safe_mode::ConfirmChoice;
use super::views::{self, selection_style, truncate};

pub fn draw(frame: &mut Frame, app: &mut App) {
    let area = frame.area();
    // Mouse hit-testing uses exactly the areas this frame draws.
    app.hits.clear();
    app.too_small = area.width < 80 || area.height < 24;
    if app.too_small {
        draw_too_small(frame, area);
        return;
    }

    frame.buffer_mut().set_style(
        area,
        Style::default()
            .bg(app.theme.background)
            .fg(app.theme.foreground),
    );

    let log_height = if app.show_log {
        (area.height as u32 * app.log_height_pct as u32 / 100) as u16
    } else {
        0
    };
    let traffic_height = (area.height / 6).clamp(5, 10);
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Min(5),
            Constraint::Length(traffic_height),
            Constraint::Length(log_height),
            Constraint::Length(1),
            Constraint::Length(2),
        ])
        .split(area);

    app.hits.set(Hit::Header, chunks[0]);
    app.hits.set(Hit::Traffic, chunks[2]);
    if app.show_log {
        app.hits.set(Hit::Log, chunks[3]);
    }
    draw_header(frame, chunks[0], app);
    let body = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Length(24), Constraint::Min(20)])
        .split(chunks[1]);
    draw_sidebar(frame, body[0], app);
    draw_content(frame, body[1], app);
    draw_traffic(frame, chunks[2], app);
    if app.show_log {
        draw_app_log(frame, chunks[3], app);
    }
    draw_status(frame, chunks[4], app);
    draw_footer(frame, chunks[5], app);
    draw_popups(frame, area, app);
    draw_text_input(frame, area, app);
}

fn draw_too_small(frame: &mut Frame, area: Rect) {
    let text = vec![
        Line::from("subraumctl"),
        Line::from(""),
        Line::from("terminal too small"),
        Line::from(format!(
            "need at least 80x24, have {}x{}",
            area.width, area.height
        )),
        Line::from(""),
        Line::from("Q quits"),
    ];
    frame.render_widget(
        Paragraph::new(text)
            .alignment(Alignment::Center)
            .block(Block::default().borders(Borders::ALL).title("subraumctl")),
        area,
    );
}

fn draw_header(frame: &mut Frame, area: Rect, app: &mut App) {
    let chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Length(2), Constraint::Min(0)])
        .split(area);

    if app.connection.is_busy() {
        frame.render_stateful_widget(Throbber::default(), chunks[0], &mut app.throbber);
    }

    let connection = app.connection.label(Instant::now());
    let mut spans = vec![
        Span::styled(
            " subraumctl ",
            Style::default()
                .fg(app.theme.accent)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled("● ", Style::default().fg(app.connection_color())),
        Span::styled(connection, Style::default().fg(app.connection_color())),
        Span::raw("  alert: "),
        Span::styled("● ", Style::default().fg(app.alert_color())),
        Span::styled(app.alert_label(), Style::default().fg(app.alert_color())),
        Span::raw("  "),
    ];
    if app.safe_mode {
        spans.push(Span::styled(
            "SAFE",
            Style::default()
                .fg(app.theme.warning)
                .add_modifier(Modifier::BOLD),
        ));
    } else {
        spans.push(Span::styled(
            "UNSAFE",
            Style::default()
                .fg(app.theme.error)
                .add_modifier(Modifier::BOLD),
        ));
    }
    // Before the broker, which is what a narrow terminal cuts off. The state
    // is shortened or left out rather than cut in half; the System tab always
    // has it.
    #[cfg(feature = "netdetect")]
    if let Some(label) = app.network_label() {
        let color = match app.network() {
            super::network::NetworkState::Inside => app.theme.success,
            super::network::NetworkState::Outside => app.theme.warning,
            super::network::NetworkState::Unknown => app.theme.muted,
        };
        let used: usize = spans.iter().map(Span::width).sum();
        let free = usize::from(chunks[1].width).saturating_sub(used);
        let prefix = ["  net: ", "  "]
            .into_iter()
            .find(|prefix| prefix.len() + label.len() <= free);
        if let Some(prefix) = prefix {
            spans.push(Span::raw(prefix));
            spans.push(Span::styled(label, Style::default().fg(color)));
        }
    }
    spans.push(Span::raw("  "));
    spans.push(Span::styled(
        app.options.mqtt.broker.as_str(),
        Style::default().fg(app.theme.muted),
    ));
    frame.render_widget(Paragraph::new(Line::from(spans)), chunks[1]);
}

fn draw_sidebar(frame: &mut Frame, area: Rect, app: &App) {
    let items: Vec<ListItem> = Section::ALL
        .iter()
        .map(|section| ListItem::new(section.title()))
        .collect();
    let list = List::new(items)
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title("Sections")
                .border_style(Style::default().fg(if app.zone == FocusZone::Sidebar {
                    app.theme.accent
                } else {
                    app.theme.border
                })),
        )
        .highlight_style(selection_style(&app.theme))
        .highlight_symbol("> ");
    let mut state = views::list_state(Some(app.section.index()));
    frame.render_stateful_widget(list, area, &mut state);
    app.hits.set(Hit::Sidebar, area);
    app.hits
        .set_rows(Hit::SidebarRows, list_rows(area), state.offset());
}

fn draw_content(frame: &mut Frame, area: Rect, app: &mut App) {
    let mut content_area = area;
    if let Some(TextInputState {
        mode: TextInputMode::Search { section, input },
    }) = &app.text_input
    {
        if *section == app.section {
            let chunks = Layout::default()
                .direction(Direction::Vertical)
                .constraints([Constraint::Length(1), Constraint::Min(0)])
                .split(area);
            let line = Line::from(vec![
                Span::styled("/ ", Style::default().fg(app.theme.accent)),
                Span::raw(input.value()),
            ]);
            frame.render_widget(Paragraph::new(line), chunks[0]);
            let x = chunks[0].x + 2 + input.visual_cursor() as u16;
            frame.set_cursor_position(ratatui::layout::Position::new(
                x.min(chunks[0].right().saturating_sub(1)),
                chunks[0].y,
            ));
            content_area = chunks[1];
        }
    }
    app.hits.set(Hit::Content, content_area);
    views::draw(frame, content_area, app);
}

fn draw_traffic(frame: &mut Frame, area: Rect, app: &App) {
    let entries = app.traffic.filtered(app.section);
    let block = Block::default()
        .borders(Borders::ALL)
        .title(format!(
            "Traffic — {} ({})",
            app.section.title(),
            entries.len()
        ))
        .border_style(Style::default().fg(if app.zone == FocusZone::Traffic {
            app.theme.accent
        } else {
            app.theme.border
        }));

    if entries.is_empty() {
        frame.render_widget(
            Paragraph::new(display::empty("messages for this section yet")).block(block),
            area,
        );
        return;
    }

    let inner_height = area.height.saturating_sub(2) as usize;
    let height = inner_height.max(1);
    let len = entries.len();
    let selected = app.traffic_selected.map(|index| index.min(len - 1));
    let (start, end, state_selected) = if let Some(selected) = selected {
        let start = selected.saturating_sub(height.saturating_sub(1));
        let end = (start + height).min(len);
        (start, end, Some(selected.saturating_sub(start)))
    } else {
        let start = len.saturating_sub(height);
        (start, len, None)
    };

    let items: Vec<ListItem> = entries[start..end]
        .iter()
        .map(|entry| {
            let payload_width = area.width.saturating_sub(54).max(8) as usize;
            let line = Line::from(vec![
                Span::styled(
                    format!("{} ", entry.at),
                    Style::default().fg(app.theme.muted),
                ),
                Span::styled(
                    entry.direction.symbol(),
                    Style::default().fg(entry.direction.color(&app.theme)),
                ),
                Span::raw(" "),
                Span::styled(
                    truncate(&entry.target, 30),
                    Style::default().fg(app.theme.accent),
                ),
                Span::raw(" "),
                Span::raw(truncate(&entry.payload, payload_width)),
            ]);
            ListItem::new(line)
        })
        .collect();

    let list = List::new(items)
        .block(block)
        .highlight_style(selection_style(&app.theme))
        .highlight_symbol("> ");
    let mut state = ListState::default();
    state.select(state_selected);
    frame.render_stateful_widget(list, area, &mut state);
    // Only the visible slice is handed to the list, starting at `start`.
    app.hits.set_rows(Hit::TrafficRows, list_rows(area), start);
}

fn draw_app_log(frame: &mut Frame, area: Rect, app: &mut App) {
    let block = Block::default()
        .borders(Borders::ALL)
        .title("Application log (Ctrl+L)")
        .border_style(Style::default().fg(if app.zone == FocusZone::AppLog {
            app.theme.accent
        } else {
            app.theme.border
        }));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    frame.render_widget(TuiLoggerSmartWidget::default().state(&app.log_state), inner);
}

fn draw_status(frame: &mut Frame, area: Rect, app: &App) {
    let (text, style) = match &app.status {
        Some(status) => {
            let color = match status.kind {
                StatusKind::Info => app.theme.muted,
                StatusKind::Success => app.theme.success,
                StatusKind::Error => app.theme.error,
            };
            (status.text.clone(), Style::default().fg(color))
        }
        None => (
            "? help   C connection   r refresh   Ctrl+L log   Ctrl+T traffic   S safe mode"
                .to_string(),
            Style::default().fg(app.theme.muted),
        ),
    };
    frame.render_widget(Paragraph::new(text).style(style), area);
}

fn draw_footer(frame: &mut Frame, area: Rect, app: &App) {
    let context = if app.zone == FocusZone::Content {
        keymap::section_bindings(app.section)
    } else {
        keymap::zone_bindings(app.zone)
    };
    let lines: Vec<Line> = [keymap::global_bindings(), context]
        .into_iter()
        .map(|bindings| bindings_line(&keymap::footer_hints(bindings, area.width), &app.theme))
        .collect();
    frame.render_widget(Paragraph::new(lines), area);
}

fn bindings_line(bindings: &[KeyBinding], theme: &Theme) -> Line<'static> {
    let mut spans = Vec::new();
    for binding in bindings {
        if !spans.is_empty() {
            spans.push(Span::raw(" ".repeat(keymap::FOOTER_GAP)));
        }
        spans.push(Span::styled(
            binding.keys,
            Style::default()
                .fg(theme.accent)
                .add_modifier(Modifier::BOLD),
        ));
        spans.push(Span::raw(" "));
        spans.push(Span::styled(binding.hint, Style::default().fg(theme.muted)));
    }
    Line::from(spans)
}

fn draw_popups(frame: &mut Frame, area: Rect, app: &App) {
    let Some(popup) = &app.popup else {
        return;
    };
    if let Some(confirm) = Confirm::of(popup) {
        render_confirm(frame, area, app, confirm);
        return;
    }
    match popup {
        // Drawn by `render_confirm` above.
        Popup::Quit { .. }
        | Popup::SafeModeOff { .. }
        | Popup::ConfirmCommand { .. }
        | Popup::ThemeReset { .. } => {}
        Popup::Help { scroll } => {
            let popup_area = centered_rect(80, 85, area);
            frame.render_widget(Clear, popup_area);
            let block = Block::default()
                .borders(Borders::ALL)
                .title("Help")
                .border_style(Style::default().fg(app.theme.accent))
                .style(
                    Style::default()
                        .bg(app.theme.background)
                        .fg(app.theme.foreground),
                );
            let inner = block.inner(popup_area);
            frame.render_widget(block, popup_area);
            let help = Paragraph::new(keymap::help_text()).wrap(Wrap { trim: false });
            // Scrolling stops when the last line reaches the bottom.
            let end = help
                .line_count(inner.width)
                .saturating_sub(usize::from(inner.height))
                .min(usize::from(u16::MAX)) as u16;
            app.help_max_scroll.set(end);
            frame.render_widget(help.scroll(((*scroll).min(end), 0)), inner);
        }
        Popup::TrafficDetail { entry } => {
            let detail = entry.detail();
            let lines = detail
                .lines()
                .map(|line| Line::from(line.to_string()))
                .collect::<Vec<Line<'static>>>();
            render_popup(frame, area, "Message detail", lines, 72, 48, &app.theme);
        }
        #[cfg(feature = "strichliste")]
        Popup::StrichlisteError { message } => {
            let lines = vec![
                Line::from(Span::styled(
                    message.clone(),
                    Style::default().fg(app.theme.error),
                )),
                Line::from(""),
                Line::from("Enter / Esc: close"),
            ];
            render_popup(
                frame,
                area,
                "Strichliste transaction error",
                lines,
                90,
                60,
                &app.theme,
            );
        }
        #[cfg(feature = "strichliste")]
        Popup::StrichlisteTransaction {
            transaction,
            scroll,
        } => {
            let popup_area = centered_rect(90, 75, area);
            frame.render_widget(Clear, popup_area);
            let block = Block::default()
                .borders(Borders::ALL)
                .title("Transaction · Up/Down scroll · Enter/Esc close")
                .border_style(Style::default().fg(app.theme.accent))
                .style(
                    Style::default()
                        .bg(app.theme.background)
                        .fg(app.theme.foreground),
                );
            let inner = block.inner(popup_area);
            frame.render_widget(block, popup_area);
            frame.render_widget(
                Paragraph::new(format!(
                    "#{} · {}\nDate: {}\nAmount: {:+} EUR (full precision)\n\nComment: {}",
                    transaction.id,
                    transaction.kind(),
                    transaction.created_at.escape_debug(),
                    transaction.value_eur,
                    transaction
                        .comment
                        .as_deref()
                        .unwrap_or(display::NONE)
                        .escape_debug(),
                ))
                .wrap(Wrap { trim: false })
                .scroll((*scroll, 0)),
                inner,
            );
        }
        Popup::ColorPicker { picker } => {
            views::theme::draw_picker(frame, centered_rect(75, 80, area), picker, &app.theme);
        }
        #[cfg(feature = "self-update")]
        Popup::UpdateRestart { .. } => {}
        #[cfg(feature = "config")]
        Popup::Restart { .. } => {}
        #[cfg(feature = "self-update")]
        Popup::UpdateOffer {
            release,
            current_is_release,
            selected,
        } => {
            let lines = app.update_offer_lines(release, *current_is_release, *selected);
            render_popup(frame, area, "Update", lines, 70, 60, &app.theme);
        }
        Popup::Connection { selected } => {
            let mut lines = vec![
                Line::from(vec![
                    Span::raw("State:  "),
                    Span::styled(
                        app.connection.label(Instant::now()),
                        Style::default().fg(app.connection_color()),
                    ),
                ]),
                Line::from(format!("Broker: {}", app.options.mqtt.broker)),
                Line::from(""),
            ];
            for (index, action) in ConnectionAction::ALL.into_iter().enumerate() {
                let style = if index == *selected {
                    selection_style(&app.theme)
                } else {
                    Style::default()
                };
                let marker = if index == *selected { "> " } else { "  " };
                lines.push(Line::from(Span::styled(
                    format!("{marker}{:<12} {}", action.label(), action.key()),
                    style,
                )));
            }
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                "↑↓ choose   Enter run   Esc/q close",
                Style::default().fg(app.theme.muted),
            )));
            render_popup(frame, area, "MQTT connection", lines, 60, 50, &app.theme);
        }
    }
}

fn draw_text_input(frame: &mut Frame, area: Rect, app: &App) {
    let Some(TextInputState { mode }) = &app.text_input else {
        return;
    };
    if let TextInputMode::Pizza {
        operation,
        fields,
        input,
    } = mode
    {
        let popup_area = centered_rect(85, 35, area);
        frame.render_widget(Clear, popup_area);
        let title = operation.map_or("Pizzamat identity", |operation| operation.label());
        let block = views::panel(title)
            .border_style(Style::default().fg(app.theme.accent))
            .style(
                Style::default()
                    .bg(app.theme.background)
                    .fg(app.theme.foreground),
            );
        let inner = block.inner(popup_area);
        frame.render_widget(block, popup_area);
        let rows = Layout::vertical([
            Constraint::Length(2),
            Constraint::Length(1),
            Constraint::Min(1),
        ])
        .split(inner);
        let label = operation.map_or_else(
            || "User identity".to_string(),
            |operation| {
                format!(
                    "{}/{}: {}",
                    fields.len() + 1,
                    operation.fields().len(),
                    operation.fields()[fields.len()]
                )
            },
        );
        frame.render_widget(Paragraph::new(label).wrap(Wrap { trim: false }), rows[0]);
        let scroll = input.visual_scroll(rows[1].width.saturating_sub(1) as usize);
        frame.render_widget(
            Paragraph::new(input.value()).scroll((0, scroll as u16)),
            rows[1],
        );
        frame.render_widget(
            Paragraph::new("Enter next/save   Esc cancel   Ctrl+C quit"),
            rows[2],
        );
        frame.set_cursor_position((
            rows[1].x + input.visual_cursor().saturating_sub(scroll) as u16,
            rows[1].y,
        ));
        return;
    }
    let (title, input) = match mode {
        TextInputMode::Heizung { field, input } => (field.title().to_string(), input),
        TextInputMode::Pizza { .. } => return,
        TextInputMode::Search { .. } => return,
        TextInputMode::ExactWarm { input } => ("Warm white value (0..255)".to_string(), input),
        TextInputMode::ExactCold { input } => ("Cold white value (0..255)".to_string(), input),
        TextInputMode::ExactLaser { input } => ("Laser power (0..255)".to_string(), input),
        #[cfg(feature = "config")]
        TextInputMode::Setting { index, input } => (
            app.settings
                .rows
                .get(*index)
                .map(|setting| format!("{} (config file)", setting.option.name()))
                .unwrap_or_default(),
            input,
        ),
        TextInputMode::ExactAudioVolume { room, input } => (
            format!(
                "Set {} volume (0..{}%)",
                crate::action::AudioRoom::ALL[*room].as_str(),
                if app.audio.raise_maximum_volume {
                    200
                } else {
                    100
                }
            ),
            input,
        ),
    };

    // A password is not echoed while it is typed.
    #[cfg(feature = "config")]
    let secret = matches!(mode, TextInputMode::Setting { index, .. }
        if app.settings.rows.get(*index).is_some_and(|setting| setting.option.secret));
    #[cfg(not(feature = "config"))]
    let secret = false;

    let popup_area = centered_rect(55, 30, area);
    frame.render_widget(Clear, popup_area);
    let block = Block::default()
        .borders(Borders::ALL)
        .title(title)
        .border_style(Style::default().fg(app.theme.accent))
        .style(
            Style::default()
                .bg(app.theme.background)
                .fg(app.theme.foreground),
        );
    let inner = block.inner(popup_area);
    frame.render_widget(block, popup_area);
    let line = Line::from(vec![
        Span::styled("value: ", Style::default().fg(app.theme.muted)),
        Span::raw(if secret {
            "•".repeat(input.value().chars().count())
        } else {
            input.value().to_owned()
        }),
    ]);
    frame.render_widget(Paragraph::new(line), inner);
    let x = inner.x + 7 + input.visual_cursor() as u16;
    frame.set_cursor_position(ratatui::layout::Position::new(
        x.min(inner.right().saturating_sub(1)),
        inner.y,
    ));
}

fn owned_line(text: String) -> Line<'static> {
    Line::from(text)
}

fn button_line(theme: &Theme, selected: ConfirmChoice, confirm_label: &str) -> Line<'static> {
    let cancel_style = if selected == ConfirmChoice::Cancel {
        selection_style(theme)
    } else {
        Style::default().fg(theme.muted)
    };
    let confirm_style = if selected == ConfirmChoice::Confirm {
        selection_style(theme)
    } else {
        Style::default().fg(theme.muted)
    };
    Line::from(vec![
        Span::styled("[ Cancel ]", cancel_style),
        Span::raw("   "),
        Span::styled(format!("[ {confirm_label} ]"), confirm_style),
    ])
}

/// What a confirmation popup shows. All of them share one layout, one set of
/// keys and one hint line; only the question and the confirm button differ.
struct Confirm {
    title: &'static str,
    /// The question, above the buttons.
    question: Vec<Line<'static>>,
    selected: ConfirmChoice,
    confirm_label: &'static str,
    /// Width in percent of the terminal.
    percent_x: u16,
}

impl Confirm {
    fn of(popup: &Popup) -> Option<Self> {
        let selected = popup.confirm_choice()?;
        let lines = |lines: &[&str]| -> Vec<Line<'static>> {
            lines
                .iter()
                .map(|line| owned_line(line.to_string()))
                .collect()
        };
        let (title, question, confirm_label, percent_x) = match popup {
            Popup::Quit { .. } => ("Quit", lines(&["Close subraumctl?"]), "Quit", 60),
            Popup::SafeModeOff { .. } => (
                "Safe mode",
                lines(&[
                    "Disable safe mode?",
                    "Commands will be sent without confirmation.",
                ]),
                "Disable",
                60,
            ),
            Popup::ThemeReset { .. } => (
                "Reset theme",
                lines(&[
                    "Reset the whole theme?",
                    "Every role returns to the selected preset.",
                ]),
                "Reset",
                60,
            ),
            Popup::ConfirmCommand { pending, .. } => (
                "Confirm command",
                pending
                    .preview_lines(4)
                    .into_iter()
                    .map(owned_line)
                    .collect(),
                "Send",
                80,
            ),
            #[cfg(feature = "self-update")]
            Popup::UpdateRestart { version, .. } => (
                "Update installed",
                vec![
                    owned_line(format!("subraumctl {version} is installed.")),
                    owned_line(
                        "Restart into it now? Otherwise it runs from the next start.".into(),
                    ),
                ],
                "Restart",
                70,
            ),
            #[cfg(feature = "config")]
            Popup::Restart { lines, .. } => (
                "Apply settings",
                lines.iter().cloned().map(owned_line).collect(),
                "Restart",
                80,
            ),
            _ => return None,
        };
        Some(Self {
            title,
            question,
            selected,
            confirm_label,
            percent_x,
        })
    }
}

const CONFIRM_HINT: &str = "y confirm   n/Esc/q cancel   Tab+Enter choose";

/// The one confirmation popup: the question, a `[ Cancel ]   [ <confirm> ]`
/// button line and the key hints, as high as its wrapped content. The buttons
/// are recorded where they are drawn, after any wrapping of the lines above.
fn render_confirm(frame: &mut Frame, area: Rect, app: &App, confirm: Confirm) {
    let mut before = confirm.question;
    before.push(Line::from(""));
    let mut lines = before.clone();
    lines.push(button_line(
        &app.theme,
        confirm.selected,
        confirm.confirm_label,
    ));
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        CONFIRM_HINT,
        Style::default().fg(app.theme.muted),
    )));

    let width = (area.width.saturating_mul(confirm.percent_x) / 100).min(area.width);
    let inner_width = width.saturating_sub(2);
    let height = Paragraph::new(lines.clone())
        .wrap(Wrap { trim: false })
        .line_count(inner_width)
        .saturating_add(2)
        .min(usize::from(area.height)) as u16;
    let popup_area = Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y + (area.height - height) / 2,
        width,
        height,
    };
    let inner = render_popup_in(frame, popup_area, confirm.title, lines, &app.theme);

    let above = Paragraph::new(before)
        .wrap(Wrap { trim: false })
        .line_count(inner.width)
        .min(u16::MAX as usize) as u16;
    let row = Rect {
        y: inner.y.saturating_add(above),
        height: 1,
        ..inner
    }
    .intersection(inner);
    let buttons = Layout::horizontal([
        Constraint::Length("[ Cancel ]".len() as u16),
        Constraint::Length(3),
        Constraint::Length(confirm.confirm_label.len() as u16 + 4),
        Constraint::Min(0),
    ])
    .split(row);
    app.hits.set(Hit::PopupCancel, buttons[0]);
    app.hits.set(Hit::PopupConfirm, buttons[2]);
}

/// Draws the popup and returns the area inside its border.
fn render_popup(
    frame: &mut Frame,
    area: Rect,
    title: &str,
    lines: Vec<Line<'static>>,
    percent_x: u16,
    percent_y: u16,
    theme: &Theme,
) -> Rect {
    let popup_area = centered_rect(percent_x, percent_y, area);
    render_popup_in(frame, popup_area, title, lines, theme)
}

/// Draws the popup into `popup_area` and returns the area inside its border.
fn render_popup_in(
    frame: &mut Frame,
    popup_area: Rect,
    title: &str,
    lines: Vec<Line<'static>>,
    theme: &Theme,
) -> Rect {
    frame.render_widget(Clear, popup_area);
    let block = Block::default()
        .borders(Borders::ALL)
        .title(title.to_string())
        .border_style(Style::default().fg(theme.accent))
        .style(Style::default().bg(theme.background).fg(theme.foreground));
    let inner = block.inner(popup_area);
    frame.render_widget(block, popup_area);
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
    inner
}

fn centered_rect(percent_x: u16, percent_y: u16, area: Rect) -> Rect {
    let vertical = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Percentage((100 - percent_y) / 2),
            Constraint::Percentage(percent_y),
            Constraint::Percentage((100 - percent_y) / 2),
        ])
        .split(area);
    let horizontal = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(vertical[1]);
    horizontal[1]
}
