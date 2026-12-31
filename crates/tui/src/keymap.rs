//! Key binding descriptions for the footer and the help overlay.
//!
//! Every binding has a long `action` for the help popup and a short `hint`
//! for the footer. Each table is ordered by importance: when the footer is too
//! narrow for a whole table, the hints at the end are the ones left out.

use ratatui::text::Span;

use crate::app::{FocusZone, Section};

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct KeyBinding {
    pub keys: &'static str,
    /// Description in the help popup.
    pub action: &'static str,
    /// Short label in the footer; empty for bindings only the help lists.
    pub hint: &'static str,
}

/// A binding whose help text is short enough for the footer too.
const fn key(keys: &'static str, action: &'static str) -> KeyBinding {
    KeyBinding {
        keys,
        action,
        hint: action,
    }
}

/// A binding with a shorter footer label.
const fn long(keys: &'static str, action: &'static str, hint: &'static str) -> KeyBinding {
    KeyBinding { keys, action, hint }
}

/// A binding listed in the help popup only.
const fn help_only(keys: &'static str, action: &'static str) -> KeyBinding {
    KeyBinding {
        keys,
        action,
        hint: "",
    }
}

/// The first footer line, the same on every tab. `? help` comes first so it
/// is never the hint that is left out.
const GLOBAL: &[KeyBinding] = &[
    key("?", "help"),
    long("q", "back/quit", "back"),
    long("Q", "quit now", "quit"),
    key("Tab", "focus"),
    long("[ ]", "previous/next tab", "tab"),
    long("r", "refresh the current tab", "refresh"),
    long(
        "C",
        "connection menu (connect/disconnect/reconnect)",
        "conn",
    ),
    long("S", "toggle safe mode", "safe"),
    long("Ctrl+L", "toggle application log", "log"),
    long("Ctrl+T", "focus traffic pane", "traffic"),
    help_only("Ctrl+G", "focus application log"),
    help_only("Enter", "activate"),
    #[cfg(feature = "tui-mouse")]
    long(
        "Mouse",
        "click/select, scroll, double-click send",
        "click/scroll",
    ),
];

const SIDEBAR: &[KeyBinding] = &[
    long("↑ ↓", "previous/next tab", "tab"),
    long("Enter", "open content", "open"),
    help_only("[ ]", "previous/next tab"),
    help_only("Home End", "first/last tab"),
];

const CONTENT_CLIMATE: &[KeyBinding] = &[
    long("g", "table/overlay/separate graphs", "table/graphs"),
    long("← → / m", "sampling mode", "mode"),
    long("+ -", "longer/shorter graph window", "window"),
    long("t", "graph temperature/humidity", "temp/humidity"),
    long("↑ ↓", "scroll rooms/charts", "scroll"),
    help_only("r", "refresh"),
];

const CONTENT_POWER: &[KeyBinding] = &[
    long("g", "table/overlay/separate graphs", "table/graphs"),
    long("← → / m", "sampling mode", "mode"),
    long("+ -", "longer/shorter graph window", "window"),
    long("↑ ↓", "scroll charts", "scroll"),
    help_only("r", "refresh"),
];

const CONTENT_OVERVIEW: &[KeyBinding] = &[
    long("↑ ↓", "select section", "select"),
    key("Enter", "open"),
];

const CONTENT_LIGHTING: &[KeyBinding] = &[
    key("↑ ↓", "group"),
    key("← →", "animation"),
    key("Enter", "send"),
    key("/", "filter"),
];

const CONTENT_WHITE_LIGHT: &[KeyBinding] = &[
    key("↑ ↓", "focus"),
    key("← →", "adjust"),
    long("Space", "toggle cell", "cell"),
    long("Enter", "apply/send", "apply"),
    key("a n", "all/none"),
    key("/", "filter"),
    key("w c", "warm/cold"),
    help_only("r", "request cell state"),
];

const CONTENT_OUTLETS: &[KeyBinding] = &[
    key("↑ ↓", "outlet"),
    key("← →", "on/off"),
    key("Enter Space", "send"),
];

const CONTENT_ALERTS: &[KeyBinding] = &[key("↑ ↓", "action"), key("Enter", "send")];

const CONTENT_SYSTEM: &[KeyBinding] = &[
    key("↑ ↓ ← →", "choose"),
    key("Enter", "send"),
    #[cfg(feature = "self-update")]
    long("u", "check for a newer release", "check for updates"),
];

const CONTENT_SMOOTHIE: &[KeyBinding] = &[
    key("↑ ↓", "item"),
    key("← →", "choose"),
    key("Enter", "send"),
    key("z", "laser zero"),
    long("digits", "laser power", "power"),
];

const CONTENT_AUDIO: &[KeyBinding] = &[
    long("← →", "select room", "room"),
    long("↑ ↓ +/-", "choose volume of the room", "volume"),
    long("Enter", "send the chosen volumes", "send"),
    long("m", "mute/unmute room", "mute"),
    long("a d", "attach/detach room", "attach/detach"),
    #[cfg(feature = "audio-pulse")]
    long(
        "p",
        "play from this computer to the room (toggle)",
        "play to",
    ),
    #[cfg(feature = "audio-pulse")]
    long(", .", "choose soundboard volume of the room", "soundboard"),
    long("A D", "attach/detach all rooms", "all rooms"),
    long("M", "raise maximum volume to 200% (toggle)", "max 200%"),
    long("digits", "set exact volume %", "exact %"),
    long("Home End", "volume min/max", "min/max"),
    long("Esc", "discard the unsent volume", "discard"),
];

const CONTENT_THEME: &[KeyBinding] = &[
    key("↑ ↓", "role"),
    key("Enter", "color picker"),
    key("x", "reset role"),
    key("X", "reset theme"),
    key("s", "save theme"),
];

const CONTENT_HEIZUNG: &[KeyBinding] = &[
    key("↑ ↓", "item"),
    key("← →", "adjust"),
    long("Space", "toggle room", "room"),
    key("Enter", "edit/apply"),
    key("a n", "all/none"),
    long("digits", "exact value", "exact"),
    help_only("r", "refresh"),
];

const CONTENT_MUSIC: &[KeyBinding] = &[
    long("↑ ↓", "control/station", "select"),
    key("Enter", "activate"),
    key("Space", "play/pause"),
    long("n p", "next/previous", "next/prev"),
    key("PgUp PgDn", "jump"),
    help_only("r", "refresh"),
];

#[cfg(feature = "strichliste")]
const CONTENT_STRICHLISTE: &[KeyBinding] = &[
    long("↑ ↓", "action / recipient", "select"),
    long("Enter", "select / next field / submit", "open/next"),
    long("t", "transactions / actions", "history"),
    long("p", "rounded / full balance precision", "precision"),
    long("n/b", "older / newer transactions", "older/newer"),
    long("Esc", "cancel form", "cancel"),
    help_only("/", "clear live recipient search"),
    help_only("r", "refresh account now (auto every 10s)"),
    help_only("Ctrl+C", "quit"),
];

#[cfg(feature = "config")]
const CONTENT_SETTINGS: &[KeyBinding] = &[
    long("↑ ↓ PgUp PgDn", "select option", "select"),
    long(
        "Enter",
        "edit value / toggle flag in the config file",
        "edit",
    ),
    long("x", "remove from the config file", "unset"),
    #[cfg(unix)]
    long(
        "a",
        "apply the edits: restart with the same arguments (asks first)",
        "apply",
    ),
    long("Esc", "leave the text field", "cancel"),
    help_only("r", "read the config file again"),
];

const CONTENT_SOUNDBOARD: &[KeyBinding] = &[
    long("/", "edit search", "search"),
    long("Enter", "search / play selected sample", "search/play"),
    long("↑ ↓ PgUp PgDn", "select search field / result", "select"),
    long("Esc", "leave search input", "leave input"),
    help_only("r", "repeat the last search"),
    help_only("Ctrl+C", "quit"),
];

#[cfg(feature = "user")]
const CONTENT_PRESENCE: &[KeyBinding] = &[
    key("↑ ↓", "action"),
    key("Enter", "run"),
    long(
        "l o",
        "login/logout (announced in the room)",
        "login/logout",
    ),
    long("e u", "set/remove ETA", "ETA set/remove"),
    long("PgUp PgDn", "scroll the list", "scroll"),
    help_only("r", "read who is here"),
    help_only("Esc", "cancel ETA input"),
];

const CONTENT_PIZZAMAT: &[KeyBinding] = &[
    key("↑ ↓", "action"),
    long("Enter", "run / edit", "run/edit"),
    key("PgUp PgDn", "scroll reply"),
    key("Home", "reply top"),
    help_only("r", "show orders"),
];

const TRAFFIC: &[KeyBinding] = &[
    key("↑ ↓", "scroll"),
    key("PgUp PgDn", "page"),
    key("Enter", "detail"),
    key("Esc q", "back"),
];

const APP_LOG: &[KeyBinding] = &[
    long("Esc q", "close log", "close"),
    long("Ctrl+L", "toggle log", "toggle"),
    key("Ctrl+↑↓", "resize"),
    key("t", "test line"),
];

pub fn global_bindings() -> &'static [KeyBinding] {
    GLOBAL
}

pub fn zone_bindings(zone: FocusZone) -> &'static [KeyBinding] {
    match zone {
        FocusZone::Sidebar => SIDEBAR,
        FocusZone::Content => CONTENT_OVERVIEW,
        FocusZone::Traffic => TRAFFIC,
        FocusZone::AppLog => APP_LOG,
    }
}

pub fn section_bindings(section: Section) -> &'static [KeyBinding] {
    match section {
        Section::Overview => CONTENT_OVERVIEW,
        Section::Lighting => CONTENT_LIGHTING,
        Section::WhiteLight => CONTENT_WHITE_LIGHT,
        Section::Outlets => CONTENT_OUTLETS,
        Section::Alerts => CONTENT_ALERTS,
        Section::System => CONTENT_SYSTEM,
        Section::Smoothie => CONTENT_SMOOTHIE,
        Section::Audio => CONTENT_AUDIO,
        Section::Theme => CONTENT_THEME,
        Section::Heizung => CONTENT_HEIZUNG,
        Section::Climate => CONTENT_CLIMATE,
        Section::Power => CONTENT_POWER,
        Section::Music => CONTENT_MUSIC,
        #[cfg(feature = "strichliste")]
        Section::Strichliste => CONTENT_STRICHLISTE,
        #[cfg(feature = "config")]
        Section::Settings => CONTENT_SETTINGS,
        Section::Soundboard => CONTENT_SOUNDBOARD,
        #[cfg(feature = "user")]
        Section::Presence => CONTENT_PRESENCE,
        Section::Pizzamat => CONTENT_PIZZAMAT,
    }
}

/// Columns between two footer hints.
pub const FOOTER_GAP: usize = 2;

/// The footer hints of `bindings` that fit `width` columns on one line: the
/// longest prefix of the table, so the least important hints go first and no
/// hint is ever cut in half.
pub fn footer_hints(bindings: &[KeyBinding], width: u16) -> Vec<KeyBinding> {
    let mut used = 0;
    let mut hints = Vec::new();
    for binding in bindings.iter().filter(|binding| !binding.hint.is_empty()) {
        let gap = if hints.is_empty() { 0 } else { FOOTER_GAP };
        // Keys, a space and the label.
        let needed = Span::raw(binding.keys).width() + 1 + Span::raw(binding.hint).width();
        if used + gap + needed > usize::from(width) {
            break;
        }
        used += gap + needed;
        hints.push(*binding);
    }
    hints
}

pub fn help_text() -> String {
    let mut text = String::new();
    push_bindings(&mut text, "Global", GLOBAL);
    push_bindings(&mut text, "Sidebar", SIDEBAR);
    push_bindings(&mut text, "Traffic pane", TRAFFIC);
    push_bindings(&mut text, "Application log", APP_LOG);
    for section in Section::ALL {
        push_bindings(&mut text, section.title(), section_bindings(section));
    }
    text.push_str("Connection menu (C)\n");
    for (keys, action) in [
        ("↑ ↓", "choose connect/disconnect/reconnect"),
        ("Enter", "run the selected action"),
        ("c d r", "connect/disconnect/reconnect directly"),
        ("Esc q", "close"),
    ] {
        text.push_str(&format!("  {keys:<18} {action}\n"));
    }
    text.push_str("\nConfirmation popups\n");
    for (keys, action) in [
        ("y", "confirm"),
        ("n Esc q", "cancel"),
        ("Tab ← →", "choose Cancel or the confirm button"),
        ("Enter", "activate the chosen button (Cancel by default)"),
    ] {
        text.push_str(&format!("  {keys:<18} {action}\n"));
    }
    text.push_str("\nColor picker\n");
    for (keys, action) in [
        ("m", "switch RGB/HSV/HSL"),
        ("Tab", "next component"),
        ("← → / h l", "adjust component"),
        ("Shift+← → / H L", "big step"),
        ("Home End", "component min/max"),
        ("digits - .", "type an exact value"),
        ("p", "named-color palette"),
        ("/", "filter palette"),
        ("Space", "preview original"),
        ("r", "reset role"),
        ("Enter", "apply"),
        ("Esc", "cancel"),
    ] {
        text.push_str(&format!("  {keys:<18} {action}\n"));
    }
    text.push_str("\nSafe mode\n");
    text.push_str("  Safe mode is on by default and confirms device MQTT publishes,\n");
    text.push_str("  smoothiesaur HTTP commands and heating changes. It also confirms the\n");
    text.push_str("  destructive Pizzamat actions (reset everyone's orders, remove a\n");
    text.push_str("  delivery service) and switching the radio station, which replaces\n");
    text.push_str("  the music queue. Ordinary Pizzamat orders and play/pause/next/previous\n");
    text.push_str("  run immediately. Status reads need no confirmation.\n");
    text.push_str("  Press S to toggle safe mode; turning\n");
    text.push_str("  it off requires a second confirmation.\n");
    text.push_str("\nQuit semantics\n");
    text.push_str("  Q always quits immediately. q closes the current popup, log pane\n");
    text.push_str("  or traffic focus; otherwise it returns to Overview.\n");
    text.push_str("  In Overview, q opens the quit confirmation popup.\n");
    text.push_str("\nText fields\n");
    text.push_str("  While a text field is active (filters, exact values, Pizzamat and\n");
    text.push_str("  Strichliste forms, Soundboard search, color picker) every character\n");
    text.push_str("  including q and Q is typed into it. Esc leaves the field, Ctrl+C quits.\n");
    text.push_str("  The Soundboard search is edited after / or Enter; Enter searches.\n");
    text.push_str("  Soundboard playback requires safe-mode confirmation; searches do not.\n");
    #[cfg(feature = "strichliste")]
    text.push_str("  Payments and transfers use safe-mode confirmation; reads do not.\n");
    #[cfg(feature = "user")]
    {
        text.push_str("\nPresence\n");
        text.push_str("  EDI announces every login and logout in the room: speech, a chat\n");
        text.push_str("  message and per-user scripts. Safe mode confirms both; ETAs and the\n");
        text.push_str("  list are not confirmed. --auto-login and --auto-logout do not ask.\n");
    }

    #[cfg(feature = "config")]
    {
        text.push_str("\nSettings\n");
        text.push_str("  Edits on the Settings tab are written to the config file; nothing\n");
        text.push_str("  is sent, so safe mode does not ask. An option marked • changes in\n");
        text.push_str("  the running session at once. The others apply at the next start:\n");
        text.push_str("  a restarts with the same arguments, after a confirmation that says\n");
        text.push_str("  what the restart interrupts. A flag or environment variable still\n");
        text.push_str("  wins over the file.\n");
    }
    text
}

fn push_bindings(text: &mut String, title: &str, bindings: &[KeyBinding]) {
    text.push_str(title);
    text.push('\n');
    for binding in bindings {
        text.push_str(&format!("  {:<18} {}\n", binding.keys, binding.action));
    }
    text.push('\n');
}
