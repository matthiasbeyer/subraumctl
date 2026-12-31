//! The Audio tab: one card per room and, where the sound servers can be read,
//! one for all rooms. Left and Right select a card, every other key acts on
//! the selected one, so the keys are written into the cards.

use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph, Wrap};

use crate::action::AudioRoom;
use crate::app::{App, AudioState};
use crate::color::Theme;
use crate::display;
use crate::hits::Hit;

use super::focused_border;

/// The narrowest card that holds every line, borders included.
const CARD_WIDTH: u16 = 18;
/// The card of the selected room in the narrow layout.
const NARROW_CARD_WIDTH: u16 = 20;

/// What a card shows. Rooms have all of it; "all rooms" has no room commands.
struct Card {
    index: usize,
    title: &'static str,
    /// The name in the narrow layout's table.
    short: &'static str,
    selected: bool,
    is_room: bool,
    volume: Option<u8>,
    chosen: Option<u8>,
    muted: Option<bool>,
    detached: Option<bool>,
    #[cfg(feature = "audio-pulse")]
    pulse: PulseCard,
}

/// What only the sound servers can tell.
#[cfg(feature = "audio-pulse")]
struct PulseCard {
    soundboard: Option<subraumctl_audio::SinkState>,
    /// A soundboard volume that was chosen and not sent.
    soundboard_chosen: Option<u8>,
    /// Why nothing is known about the place.
    note: Option<&'static str>,
    /// This computer plays to the place; `None` while not known.
    play: Option<bool>,
    has_host: bool,
}

fn card(app: &App, index: usize) -> Card {
    let room = AudioRoom::ALL.get(index);
    #[cfg(feature = "audio-pulse")]
    let (pulse, master) = {
        use subraumctl_audio::{Place, Stream};

        let place = Place::ALL[index.min(Place::ALL.len() - 1)];
        let reading = app.audio_pulse.readings[place.index()].as_ref();
        (
            PulseCard {
                soundboard: crate::audio::sink(reading, Stream::Soundboard),
                soundboard_chosen: room
                    .and_then(|room| app.audio_pulse.soundboard_chosen[room.index()]),
                note: crate::audio::host_note(reading),
                play: app.audio_pulse.connected(place),
                has_host: app.options.audio.hosts.get(place).is_some(),
            },
            crate::audio::sink(reading, Stream::Music),
        )
    };
    #[cfg(not(feature = "audio-pulse"))]
    let master: Option<(u8, bool)> = None;
    #[cfg(feature = "audio-pulse")]
    let master = master.map(|sink| (sink.volume.min(200) as u8, sink.muted));
    Card {
        index,
        title: room.map_or("all rooms", |room| room.as_str()),
        short: room.map_or("all", |room| room.as_str()),
        selected: app.audio.selected == index,
        is_room: room.is_some(),
        volume: match room {
            Some(room) => app.audio.volumes[room.index()],
            None => master.map(|(volume, _)| volume),
        },
        chosen: room.and_then(|room| app.audio.chosen[room.index()]),
        muted: match room {
            Some(room) => app.audio.muted[room.index()],
            None => master.map(|(_, muted)| muted),
        },
        detached: room.and_then(|room| app.audio.detached[room.index()]),
        #[cfg(feature = "audio-pulse")]
        pulse,
    }
}

pub fn draw(frame: &mut Frame, area: Rect, app: &App) {
    let note = read_back_note(app);
    let note_rows = match note {
        // Long enough to wrap in a narrow pane.
        Some(note) if note.len() > usize::from(area.width) => 2,
        Some(_) => 1,
        None => 0,
    };
    let sections = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Length(note_rows),
            Constraint::Min(0),
        ])
        .split(area);
    draw_maximum(frame, sections[0], app);
    if let Some(note) = note {
        frame.render_widget(
            Paragraph::new(note)
                .wrap(Wrap { trim: true })
                .style(Style::default().fg(app.theme.warning)),
            sections[1],
        );
    }

    let cards: Vec<Card> = (0..AudioState::CARDS)
        .map(|index| card(app, index))
        .collect();
    let count = cards.len() as u16;
    if sections[2].width >= CARD_WIDTH * count {
        let columns = Layout::default()
            .direction(Direction::Horizontal)
            .constraints(vec![Constraint::Ratio(1, u32::from(count)); cards.len()])
            .split(sections[2]);
        for (card, area) in cards.iter().zip(columns.iter()) {
            app.hits.set(Hit::AudioCard(card.index), *area);
            draw_card(frame, *area, app, card);
        }
    } else {
        // Too narrow for a card per room: the selected one, and a table.
        let columns = Layout::default()
            .direction(Direction::Horizontal)
            .constraints([Constraint::Length(NARROW_CARD_WIDTH), Constraint::Min(0)])
            .split(sections[2]);
        if let Some(card) = cards.iter().find(|card| card.selected) {
            draw_card(frame, columns[0], app, card);
        }
        draw_table(frame, columns[1], app, &cards);
    }
}

/// Without read-back the tab only knows what was sent from here.
#[cfg(not(feature = "audio-pulse"))]
fn read_back_note(_app: &App) -> Option<&'static str> {
    Some("This build cannot read the volume (--features desktop)")
}

#[cfg(feature = "audio-pulse")]
fn read_back_note(app: &App) -> Option<&'static str> {
    crate::audio::read_back_note(&app.audio_pulse)
}

fn draw_maximum(frame: &mut Frame, area: Rect, app: &App) {
    let (state, style) = if app.audio.raise_maximum_volume {
        ("ON", warning(&app.theme))
    } else {
        ("off", Style::default().fg(app.theme.foreground))
    };
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            key_span("[M]", &app.theme),
            Span::raw(" Raise maximum volume to 200%: "),
            Span::styled(state, style),
        ])),
        area,
    );
}

fn warning(theme: &Theme) -> Style {
    Style::default()
        .fg(theme.warning)
        .add_modifier(Modifier::BOLD)
}

fn key_span(keys: &'static str, theme: &Theme) -> Span<'static> {
    Span::styled(keys, Style::default().fg(theme.accent))
}

/// `65%`, `?`, or with an unsent choice `65%→55%`.
fn volume_text(volume: Option<u8>, chosen: Option<u8>) -> String {
    let volume = display::or_unknown(volume, |volume| format!("{volume}%"));
    match chosen {
        Some(chosen) => format!("{volume}→{chosen}%"),
        None => volume,
    }
}

fn mute_word(muted: Option<bool>) -> &'static str {
    match muted {
        Some(true) => "MUTED",
        Some(false) => "unmuted",
        None => "mute ?",
    }
}

fn draw_card(frame: &mut Frame, area: Rect, app: &App, card: &Card) {
    let theme = &app.theme;
    let title = if card.selected {
        Span::styled(
            format!("▶ {} ", card.title),
            Style::default()
                .fg(theme.accent)
                .add_modifier(Modifier::BOLD),
        )
    } else {
        Span::raw(format!(" {} ", card.title))
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .title(title)
        .border_style(focused_border(theme, card.selected))
        .style(Style::default().bg(theme.background).fg(theme.foreground));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let plain = Style::default().fg(theme.foreground);
    let state = |word: &'static str, flagged: bool| {
        Span::styled(word, if flagged { warning(theme) } else { plain })
    };
    let mut below = Vec::new();
    let mute = state(mute_word(card.muted), card.muted == Some(true));
    if card.is_room {
        below.push(Line::from(vec![
            key_span("[m]", theme),
            Span::raw(" "),
            mute,
        ]));
        below.push(Line::from(vec![
            key_span("[a/d]", theme),
            Span::raw(" "),
            match card.detached {
                Some(true) => state("DETACHED", true),
                Some(false) => state("attached", false),
                None => state("attach ?", false),
            },
        ]));
    } else {
        below.push(Line::from(mute));
        below.push(Line::from(vec![
            key_span("[A/D]", theme),
            Span::raw(" all rooms"),
        ]));
    }
    #[cfg(feature = "audio-pulse")]
    below.extend(pulse_lines(card, theme));

    let parts = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Min(0),
            Constraint::Length(below.len() as u16),
        ])
        .split(inner);
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::raw("music "),
            Span::styled(
                volume_text(card.volume, card.chosen),
                Style::default()
                    .fg(theme.accent)
                    .add_modifier(Modifier::BOLD),
            ),
        ])),
        parts[0],
    );
    draw_slider(frame, parts[1], card, app.audio.raise_maximum_volume, theme);
    frame.render_widget(Paragraph::new(below), parts[2]);
}

/// The soundboard stream and the tunnel from this computer.
#[cfg(feature = "audio-pulse")]
fn pulse_lines(card: &Card, theme: &Theme) -> Vec<Line<'static>> {
    let muted = Style::default().fg(theme.muted);
    let chosen = card.pulse.soundboard_chosen;
    let volume = card.pulse.soundboard.map(|sink| sink.volume.min(200) as u8);
    let soundboard = match (card.pulse.note, volume) {
        (Some(note), _) if chosen.is_none() => vec![Span::styled(note, muted)],
        (None, None) if chosen.is_none() => vec![Span::styled("no sink", muted)],
        _ => {
            let volume = Span::styled(
                volume_text(volume, chosen),
                Style::default()
                    .fg(theme.accent)
                    .add_modifier(Modifier::BOLD),
            );
            if card.is_room {
                vec![key_span("[,.]", theme), Span::raw(" "), volume]
            } else {
                vec![volume]
            }
        }
    };
    let mut label = vec![Span::raw("soundboard")];
    if card.pulse.soundboard.is_some_and(|sink| sink.muted) {
        label.push(Span::styled(" MUTED", warning(theme)));
    }
    let play = match card.pulse.play {
        _ if !card.pulse.has_host => Span::styled("no host", muted),
        // Whatever plays there is audible in the room.
        Some(true) => Span::styled("play to: ON", warning(theme)),
        Some(false) => Span::raw("play to: off"),
        None => Span::raw("play to: ?"),
    };
    vec![
        Line::from(label),
        Line::from(soundboard),
        Line::from(vec![key_span("[p]", theme), Span::raw(" "), play]),
    ]
}

/// A vertical track filled up to what the room plays at, with a marker at a
/// volume that was chosen and not sent.
fn draw_slider(frame: &mut Frame, area: Rect, card: &Card, expanded: bool, theme: &Theme) {
    if area.width < 3 || area.height == 0 {
        return;
    }
    let scale: u32 = if expanded { 200 } else { 100 };
    let height = u32::from(area.height);
    // Rows up to a volume, rounded to the nearest row.
    let level = |volume: u8| (height * u32::from(volume).min(scale) + scale / 2) / scale;
    // A volume above zero is never drawn as an empty track.
    let filled = card
        .volume
        .map_or(0, |volume| level(volume).max(u32::from(volume > 0)));
    let fill_style = Style::default().fg(if card.selected {
        theme.accent
    } else {
        theme.foreground
    });
    let x = area.x + 1;
    for row in 0..height {
        let y = area.bottom() - 1 - row as u16;
        let (symbol, style) = if row < filled {
            ("██", fill_style)
        } else {
            ("░░", Style::default().fg(theme.border))
        };
        frame.buffer_mut().set_string(x, y, symbol, style);
    }
    if let Some(chosen) = card.chosen {
        // Beside the row the track would be filled up to.
        let row = level(chosen).saturating_sub(1);
        let text = format!("◄ {chosen}%");
        if area.width as usize >= 4 + text.chars().count() {
            frame.buffer_mut().set_string(
                x + 3,
                area.bottom() - 1 - row as u16,
                text,
                warning(theme),
            );
        }
    }
}

/// One line per card, for panes too narrow to show them side by side.
fn draw_table(frame: &mut Frame, area: Rect, app: &App, cards: &[Card]) {
    let theme = &app.theme;
    let yes_no = |value: Option<bool>| match value {
        Some(true) => "yes",
        Some(false) => "no",
        None => display::UNKNOWN,
    };
    #[cfg(feature = "audio-pulse")]
    let header = " room   music    muted attach play";
    #[cfg(not(feature = "audio-pulse"))]
    let header = " room   music    muted attach";
    let mut lines = vec![Line::styled(header, Style::default().fg(theme.muted))];
    for (row, card) in cards.iter().enumerate() {
        let attached = if card.is_room {
            yes_no(card.detached.map(|detached| !detached))
        } else {
            display::NONE
        };
        let volume = match card.chosen {
            Some(chosen) => format!(
                "{}→{chosen}%",
                display::or_unknown(card.volume, |volume| volume.to_string())
            ),
            None => volume_text(card.volume, None),
        };
        let marker = if card.selected { "▶" } else { " " };
        #[allow(unused_mut)]
        let mut text = format!(
            "{marker}{:<6} {volume:<8} {:<5} {attached:<6}",
            card.short,
            yes_no(card.muted),
        );
        #[cfg(feature = "audio-pulse")]
        {
            let known = card.volume.is_some() || card.chosen.is_some() || card.muted.is_some();
            match card.pulse.note {
                // Nothing to tabulate: say why instead.
                Some(note) if !known && card.detached.is_none() => {
                    text = format!("{marker}{:<6} {note}", card.short);
                }
                _ => {
                    text.push(' ');
                    text.push_str(match card.pulse.play {
                        _ if !card.pulse.has_host => display::NONE,
                        play => yes_no(play),
                    });
                }
            }
        }
        let style = if card.selected {
            Style::default()
                .fg(theme.accent)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(theme.foreground)
        };
        lines.push(Line::styled(text, style));
        let y = area.y.saturating_add(1 + row as u16);
        if y < area.bottom() {
            app.hits.set(
                Hit::AudioCard(card.index),
                Rect::new(area.x, y, area.width, 1),
            );
        }
    }
    frame.render_widget(Paragraph::new(lines), area);
}
