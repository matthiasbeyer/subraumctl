//! TUI state, key precedence and message handling.

use std::cell::Cell;
use std::time::{Duration, Instant};

use crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
#[cfg(feature = "tui-mouse")]
use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
#[cfg(feature = "tui-mouse")]
use ratatui::layout::Rect;
use ratatui::style::Color;
use throbber_widgets_tui::ThrobberState;
use tokio::sync::mpsc::UnboundedSender;
use tui_input::Input;
use tui_input::backend::crossterm::EventHandler;
use tui_logger::TuiWidgetState;

use crate::TuiOptions;
use crate::action::{
    Action, AudioRoom, ControlCommand, DmxAnimation, DmxGroup, Outlet, RadiationTarget,
    SmoothieRelay, SobSound, TOPIC_ALERT_CONDITION, TOPIC_AUDIO_ATTACH, TOPIC_AUDIO_DETACH,
    TOPIC_AUDIO_MUTE, TOPIC_AUDIO_UNMUTE, TOPIC_AUDIO_VOLUME, TOPIC_SMOOTHIE_PREFIX,
    TOPIC_WHITE_LIGHT_REQUEST_ALL, TOPIC_WHITE_LIGHT_REQUEST_PREFIX, TOPIC_WHITE_LIGHT_STATE,
    TOPIC_WHITE_LIGHT_STATUS_PREFIX, Transport, WHITE_LIGHT_REQUEST_STATE_PAYLOAD,
};
use crate::cli::TuiView;
use crate::color::{Theme, ThemePreset, ThemeRole};
use crate::decode::{
    AlertCondition, AlertState, parse_alert, parse_bool, parse_white_light_request,
    parse_white_light_state,
};
use crate::display;
#[cfg(feature = "tui-mouse")]
use crate::hits::Hit;
use crate::hits::HitAreas;
use crate::mqtt::{MqttCommand, MqttEvent};
use crate::safe_mode::{ConfirmChoice, PendingCommand};
use crate::smoothiesaur::{HttpCommand, HttpEvent, SmoothieStatus};
use crate::theme::{ColorPicker, PickerOutcome};
use crate::traffic::{TrafficDirection, TrafficEntry, TrafficLog, sections_for_action};
use crate::white_light;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Section {
    Overview,
    Lighting,
    WhiteLight,
    Outlets,
    Alerts,
    System,
    Smoothie,
    Audio,
    Theme,
    Pizzamat,
    Heizung,
    Climate,
    Power,
    Music,
    Soundboard,
    #[cfg(feature = "strichliste")]
    Strichliste,
    #[cfg(feature = "user")]
    Presence,
    #[cfg(feature = "config")]
    Settings,
}

impl Section {
    pub const ALL: [Self;
        15 + cfg!(feature = "strichliste") as usize
            + cfg!(feature = "user") as usize
            + cfg!(feature = "config") as usize] = [
        Self::Overview,
        Self::Lighting,
        Self::WhiteLight,
        Self::Outlets,
        Self::Alerts,
        Self::System,
        Self::Smoothie,
        Self::Audio,
        Self::Theme,
        Self::Pizzamat,
        Self::Heizung,
        Self::Climate,
        Self::Power,
        Self::Music,
        Self::Soundboard,
        #[cfg(feature = "strichliste")]
        Self::Strichliste,
        #[cfg(feature = "user")]
        Self::Presence,
        #[cfg(feature = "config")]
        Self::Settings,
    ];

    pub fn index(self) -> usize {
        match self {
            Self::Overview => 0,
            Self::Lighting => 1,
            Self::WhiteLight => 2,
            Self::Outlets => 3,
            Self::Alerts => 4,
            Self::System => 5,
            Self::Smoothie => 6,
            Self::Audio => 7,
            Self::Theme => 8,
            Self::Pizzamat => 9,
            Self::Heizung => 10,
            Self::Climate => 11,
            Self::Power => 12,
            Self::Music => 13,
            Self::Soundboard => 14,
            #[cfg(feature = "strichliste")]
            Self::Strichliste => 15,
            // After Strichliste when that is built in.
            #[cfg(feature = "user")]
            Self::Presence => 15 + cfg!(feature = "strichliste") as usize,
            // The last tab, after the optional ones.
            #[cfg(feature = "config")]
            Self::Settings => {
                15 + cfg!(feature = "strichliste") as usize + cfg!(feature = "user") as usize
            }
        }
    }

    pub fn bit(self) -> u32 {
        1u32 << self.index()
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Overview => "Overview",
            Self::Lighting => "Lighting",
            Self::WhiteLight => "White Light",
            Self::Outlets => "Outlets",
            Self::Alerts => "Alerts",
            Self::System => "System",
            Self::Smoothie => "Smoothiesaur",
            Self::Audio => "Audio",
            Self::Theme => "Theme",
            Self::Pizzamat => "Pizzamat",
            Self::Heizung => "Heizung",
            Self::Climate => "Climate",
            Self::Power => "Power",
            Self::Music => "Music",
            Self::Soundboard => "Soundboard",
            #[cfg(feature = "strichliste")]
            Self::Strichliste => "Strichliste",
            #[cfg(feature = "user")]
            Self::Presence => "Presence",
            #[cfg(feature = "config")]
            Self::Settings => "Settings",
        }
    }

    pub fn next(self) -> Self {
        Self::ALL[(self.index() + 1) % Self::ALL.len()]
    }

    pub fn prev(self) -> Self {
        Self::ALL[(self.index() + Self::ALL.len() - 1) % Self::ALL.len()]
    }

    pub fn from_tui_view(view: TuiView) -> Self {
        match view {
            TuiView::Overview => Self::Overview,
            TuiView::Lighting => Self::Lighting,
            TuiView::WhiteLight => Self::WhiteLight,
            TuiView::Outlets => Self::Outlets,
            TuiView::Alerts => Self::Alerts,
            TuiView::System => Self::System,
            TuiView::Smoothie => Self::Smoothie,
            TuiView::Audio => Self::Audio,
            TuiView::Theme => Self::Theme,
            TuiView::Pizzamat => Self::Pizzamat,
            TuiView::Heizung => Self::Heizung,
            TuiView::Climate => Self::Climate,
            TuiView::Power => Self::Power,
            TuiView::Music => Self::Music,
            TuiView::Soundboard => Self::Soundboard,
            #[cfg(feature = "strichliste")]
            TuiView::Strichliste => Self::Strichliste,
            #[cfg(feature = "user")]
            TuiView::Presence => Self::Presence,
            #[cfg(feature = "config")]
            TuiView::Settings => Self::Settings,
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum FocusZone {
    Sidebar,
    Content,
    Traffic,
    AppLog,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum StatusKind {
    Info,
    Success,
    Error,
}

impl StatusKind {
    /// How long the status bar shows a message of this kind. Errors stay
    /// longer; they remain readable in the application log afterwards.
    pub fn timeout(self) -> Duration {
        match self {
            Self::Info | Self::Success => Duration::from_secs(12),
            Self::Error => Duration::from_secs(30),
        }
    }
}

/// Sentence case without a trailing period, whatever a backend sent.
fn sentence(text: String) -> String {
    let text = text.trim_end();
    let text = match text.strip_suffix('.') {
        Some(stripped) if !stripped.ends_with('.') => stripped,
        _ => text,
    };
    let mut chars = text.chars();
    match chars.next() {
        Some(first) if first.is_lowercase() => first.to_uppercase().chain(chars).collect(),
        _ => text.to_string(),
    }
}

#[derive(Clone, Debug)]
pub struct StatusMessage {
    pub text: String,
    pub kind: StatusKind,
    pub at: Instant,
}

#[derive(Copy, Clone, Debug)]
pub enum ConnectionState {
    Disconnected,
    Connecting { attempt: u32 },
    Connected { since: Instant },
    Reconnecting { attempt: u32, retry_at: Instant },
}

impl ConnectionState {
    pub fn is_connected(self) -> bool {
        matches!(self, Self::Connected { .. })
    }

    pub fn is_busy(self) -> bool {
        matches!(self, Self::Connecting { .. } | Self::Reconnecting { .. })
    }

    pub fn label(self, now: Instant) -> String {
        match self {
            Self::Disconnected => "disconnected".to_string(),
            Self::Connecting { attempt } => format!("connecting (attempt {attempt})"),
            Self::Connected { since } => {
                let uptime = now.saturating_duration_since(since).as_secs();
                format!("connected ({})", display::duration(uptime))
            }
            Self::Reconnecting { attempt, retry_at } => {
                let remaining = retry_at.saturating_duration_since(now).as_secs();
                format!(
                    "reconnecting in {} (attempt {attempt})",
                    display::duration(remaining)
                )
            }
        }
    }
}

pub enum Popup {
    #[cfg(feature = "strichliste")]
    StrichlisteTransaction {
        transaction: subraumctl_strichliste::Transaction,
        scroll: u16,
    },
    #[cfg(feature = "strichliste")]
    StrichlisteError {
        message: String,
    },
    Quit {
        selected: ConfirmChoice,
    },
    SafeModeOff {
        selected: ConfirmChoice,
    },
    ConfirmCommand {
        pending: PendingCommand,
        selected: ConfirmChoice,
    },
    Help {
        scroll: u16,
    },
    TrafficDetail {
        entry: TrafficEntry,
    },
    ColorPicker {
        picker: ColorPicker,
    },
    ThemeReset {
        selected: ConfirmChoice,
    },
    /// MQTT connection control; `selected` indexes [`ConnectionAction::ALL`].
    Connection {
        selected: usize,
    },
    /// Restart to apply the edited settings? `lines` is the question.
    #[cfg(feature = "config")]
    Restart {
        lines: Vec<String>,
        selected: ConfirmChoice,
    },
    /// A release to update to; `selected` indexes the offered choices.
    #[cfg(feature = "self-update")]
    UpdateOffer {
        release: subraumctl_update::Release,
        current_is_release: bool,
        selected: usize,
    },
    /// An update was installed: restart into it now?
    #[cfg(feature = "self-update")]
    UpdateRestart {
        version: String,
        selected: ConfirmChoice,
    },
}

impl Popup {
    /// The selected button, if this is a confirmation popup.
    pub fn confirm_choice(&self) -> Option<ConfirmChoice> {
        match self {
            Self::Quit { selected }
            | Self::SafeModeOff { selected }
            | Self::ConfirmCommand { selected, .. }
            | Self::ThemeReset { selected } => Some(*selected),
            #[cfg(feature = "self-update")]
            Self::UpdateRestart { selected, .. } => Some(*selected),
            #[cfg(feature = "config")]
            Self::Restart { selected, .. } => Some(*selected),
            _ => None,
        }
    }

    fn with_confirm_choice(mut self, choice: ConfirmChoice) -> Self {
        if let Self::Quit { selected }
        | Self::SafeModeOff { selected }
        | Self::ConfirmCommand { selected, .. }
        | Self::ThemeReset { selected } = &mut self
        {
            *selected = choice;
        }
        #[cfg(feature = "self-update")]
        if let Self::UpdateRestart { selected, .. } = &mut self {
            *selected = choice;
        }
        #[cfg(feature = "config")]
        if let Self::Restart { selected, .. } = &mut self {
            *selected = choice;
        }
        self
    }
}

/// What a key means in any confirmation popup.
enum ConfirmKey {
    /// Move the selection to the other button.
    Toggle,
    Decide(ConfirmChoice),
    Other,
}

impl ConfirmKey {
    fn of(code: KeyCode, selected: ConfirmChoice) -> Self {
        match code {
            KeyCode::Tab | KeyCode::BackTab | KeyCode::Left | KeyCode::Right => Self::Toggle,
            KeyCode::Char('y') => Self::Decide(ConfirmChoice::Confirm),
            KeyCode::Char('n' | 'q') | KeyCode::Esc => Self::Decide(ConfirmChoice::Cancel),
            KeyCode::Enter => Self::Decide(selected),
            _ => Self::Other,
        }
    }
}

/// What the connection popup offers.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum ConnectionAction {
    Connect,
    Disconnect,
    Reconnect,
}

impl ConnectionAction {
    pub const ALL: [Self; 3] = [Self::Connect, Self::Disconnect, Self::Reconnect];

    pub fn label(self) -> &'static str {
        match self {
            Self::Connect => "Connect",
            Self::Disconnect => "Disconnect",
            Self::Reconnect => "Reconnect",
        }
    }

    /// The letter that runs this action directly inside the popup.
    pub fn key(self) -> char {
        match self {
            Self::Connect => 'c',
            Self::Disconnect => 'd',
            Self::Reconnect => 'r',
        }
    }
}

#[derive(Default)]
pub struct OverviewState {
    pub focus: usize,
}

pub struct LightingState {
    pub group: usize,
    pub animation: usize,
    pub filter: String,
}

pub struct WhiteLightState {
    pub warm: u8,
    pub cold: u8,
    pub selected: [bool; 15],
    pub focus: usize,
    pub filter: String,
    pub status: [Option<bool>; 15],
    /// Last known `(warm, cold)` level of every cell.
    pub levels: [Option<(u8, u8)>; 15],
    /// The sliders were moved by hand and must not follow the cells anymore
    /// until the selection changes.
    pub dirty: bool,
}

impl WhiteLightState {
    /// Average `(warm, cold)` level of the selected cells with a known level.
    pub fn selected_average(&self) -> Option<(u8, u8)> {
        let (mut warm, mut cold, mut count) = (0u32, 0u32, 0u32);
        for (index, level) in self.levels.iter().enumerate() {
            if let (true, Some((w, c))) = (self.selected[index], level) {
                warm += *w as u32;
                cold += *c as u32;
                count += 1;
            }
        }
        if count == 0 {
            return None;
        }
        Some((
            ((warm + count / 2) / count) as u8,
            ((cold + count / 2) / count) as u8,
        ))
    }

    fn sync_sliders(&mut self) {
        if self.dirty {
            return;
        }
        if let Some((warm, cold)) = self.selected_average() {
            self.warm = warm;
            self.cold = cold;
        }
    }

    fn selection_changed(&mut self) {
        self.dirty = false;
        self.sync_sliders();
    }
}

pub struct OutletsState {
    pub row: usize,
    pub action: usize,
    pub last_sent: [Option<bool>; Outlet::ALL.len()],
}

#[derive(Default)]
pub struct AlertsState {
    pub focus: usize,
}

#[derive(Default)]
pub struct SystemState {
    pub focus: usize,
}

pub struct SmoothieState {
    pub focus: usize,
    pub relay_choice: [bool; 7],
    pub laser: u8,
    pub status: SmoothieStatus,
    pub last_http: Option<String>,
    pub http_error: Option<String>,
}

/// There is no MQTT state topic for the audio rooms, so everything is unknown
/// (`None`) until a command for it was published in this session.
pub struct AudioState {
    /// The selected card: a room or, behind the rooms, all of them.
    pub selected: usize,
    /// What each room plays at: read back from the room, or else the last
    /// volume sent from here.
    pub volumes: [Option<u8>; 4],
    /// A volume picked on the slider and not sent yet. Only sending it or
    /// Esc removes it; what a room reports does not.
    pub chosen: [Option<u8>; 4],
    pub raise_maximum_volume: bool,
    pub muted: [Option<bool>; 4],
    pub detached: [Option<bool>; 4],
}

impl AudioState {
    /// The cards of the tab: the rooms, and "all rooms" where its state can
    /// be read and played to.
    #[cfg(feature = "audio-pulse")]
    pub const CARDS: usize = AudioRoom::ALL.len() + 1;
    #[cfg(not(feature = "audio-pulse"))]
    pub const CARDS: usize = AudioRoom::ALL.len();

    /// The selected room; `None` on the card for all rooms.
    pub fn room(&self) -> Option<AudioRoom> {
        AudioRoom::ALL.get(self.selected).copied()
    }
}

#[derive(Default)]
pub struct ThemeViewState {
    pub focus: usize,
}

pub enum TextInputMode {
    Heizung {
        field: super::heizung::Field,
        input: Input,
    },
    Pizza {
        operation: Option<subraumctl_pizzamat::Operation>,
        fields: Vec<String>,
        input: Input,
    },
    Search {
        section: Section,
        input: Input,
    },
    ExactWarm {
        input: Input,
    },
    ExactCold {
        input: Input,
    },
    ExactLaser {
        input: Input,
    },
    ExactAudioVolume {
        room: usize,
        input: Input,
    },
    /// A value on the Settings tab; `index` is its row.
    #[cfg(feature = "config")]
    Setting {
        index: usize,
        input: Input,
    },
}

pub struct TextInputState {
    pub mode: TextInputMode,
}

pub struct App {
    pub options: TuiOptions,
    pub mqtt_tx: UnboundedSender<MqttCommand>,
    pub http_tx: UnboundedSender<HttpCommand>,
    pub pizza_tx: UnboundedSender<subraumctl_pizzamat::Request>,
    pub pizzamat: super::pizzamat::State,
    pub heizung_tx: UnboundedSender<subraumctl_heizung::Request>,
    pub heizung: super::heizung::State,
    /// The name of `options.user` for the workers that hold their options
    /// themselves (heating, soundboard): they read it before each request.
    pub user_name: tokio::sync::watch::Sender<String>,
    pub climate_tx: UnboundedSender<crate::influx::Mode>,
    pub climate: super::climate::State,
    pub power_tx: UnboundedSender<crate::influx::Mode>,
    pub power: super::power::State,
    pub music_tx: Option<UnboundedSender<subraumctl_music::Request>>,
    pub music: super::music::State,
    pub soundboard: super::soundboard::State,
    #[cfg(feature = "user")]
    pub presence: super::presence::State,
    #[cfg(feature = "strichliste")]
    pub strichliste: super::strichliste::State,
    pub network: super::network::State,
    #[cfg(feature = "config")]
    pub settings: super::settings::State,
    pub graphs: super::graphs::Graphs,
    pub should_quit: bool,
    /// Set together with `should_quit`: start the program again on the way
    /// out instead of ending.
    pub restart: Option<super::restart::Restart>,
    pub section: Section,
    pub zone: FocusZone,
    pub popup: Option<Popup>,
    pub connection: ConnectionState,
    pub alert: AlertState,
    pub safe_mode: bool,
    pub theme: Theme,
    pub theme_preset: ThemePreset,
    pub show_log: bool,
    pub log_height_pct: u16,
    pub log_state: TuiWidgetState,
    pub throbber: ThrobberState,
    pub traffic: TrafficLog,
    pub traffic_selected: Option<usize>,
    pub status: Option<StatusMessage>,
    pub mqtt_generation: u64,
    pub overview: OverviewState,
    pub lighting: LightingState,
    pub white_light: WhiteLightState,
    pub outlets: OutletsState,
    pub alerts: AlertsState,
    pub system: SystemState,
    #[cfg(feature = "self-update")]
    pub update: super::update::State,
    pub smoothie: SmoothieState,
    pub audio: AudioState,
    /// What pactl reads back for the Audio tab, and the tunnels.
    #[cfg(feature = "audio-pulse")]
    pub audio_pulse: super::audio::State,
    pub theme_view: ThemeViewState,
    pub text_input: Option<TextInputState>,
    /// Areas of the last drawn frame, for mouse hit-testing.
    pub hits: HitAreas,
    /// The last frame was the "terminal too small" screen: nothing of the
    /// interface is visible, so input must not act on it.
    pub too_small: bool,
    /// How far the help popup could scroll in the last frame that drew it.
    pub help_max_scroll: Cell<u16>,
    #[cfg(feature = "tui-mouse")]
    last_mouse_click: Option<(Instant, u16, u16, Section)>,
}

impl App {
    pub fn new(
        options: TuiOptions,
        mqtt_tx: UnboundedSender<MqttCommand>,
        http_tx: UnboundedSender<HttpCommand>,
        pizza_tx: UnboundedSender<subraumctl_pizzamat::Request>,
        heizung_tx: UnboundedSender<subraumctl_heizung::Request>,
        climate_tx: UnboundedSender<crate::influx::Mode>,
        power_tx: UnboundedSender<crate::influx::Mode>,
    ) -> Self {
        let section = Section::from_tui_view(options.view);
        let connect = options.connect;
        let safe_mode = options.safe_mode;
        let theme = options.theme.clone();
        let theme_preset = options.theme_preset;

        let mut app = Self {
            #[cfg(feature = "self-update")]
            update: super::update::State::new(&options.update),
            graphs: super::graphs::Graphs::new(options.graph_minutes, options.graph_layout),
            #[cfg(feature = "config")]
            settings: super::settings::State::new(options.config.settings.clone()),
            user_name: tokio::sync::watch::Sender::new(options.user.clone()),
            options,
            mqtt_tx,
            http_tx,
            pizza_tx,
            pizzamat: super::pizzamat::State::default(),
            heizung_tx,
            heizung: super::heizung::State::default(),
            climate_tx,
            climate: super::climate::State::default(),
            power_tx,
            power: super::power::State::default(),
            music_tx: None,
            music: super::music::State::default(),
            soundboard: super::soundboard::State::default(),
            #[cfg(feature = "user")]
            presence: super::presence::State::default(),
            #[cfg(feature = "strichliste")]
            strichliste: super::strichliste::State::default(),
            network: super::network::State::default(),
            should_quit: false,
            restart: None,
            section,
            zone: FocusZone::Content,
            popup: None,
            connection: ConnectionState::Disconnected,
            alert: AlertState {
                condition: AlertCondition::Unknown,
                dim: false,
            },
            safe_mode,
            theme,
            theme_preset,
            show_log: false,
            log_height_pct: 35,
            log_state: TuiWidgetState::new(),
            throbber: ThrobberState::default(),
            traffic: TrafficLog::default(),
            traffic_selected: None,
            status: Some(StatusMessage {
                text: "Starting…".to_string(),
                kind: StatusKind::Info,
                at: Instant::now(),
            }),
            mqtt_generation: 0,
            overview: OverviewState { focus: 0 },
            lighting: LightingState {
                group: 0,
                animation: 0,
                filter: String::new(),
            },
            white_light: WhiteLightState {
                warm: 0,
                cold: 0,
                selected: [false; 15],
                focus: 0,
                filter: String::new(),
                status: [None; 15],
                levels: [None; 15],
                dirty: false,
            },
            outlets: OutletsState {
                row: 0,
                action: 0,
                last_sent: [None; Outlet::ALL.len()],
            },
            alerts: AlertsState::default(),
            system: SystemState::default(),
            smoothie: SmoothieState {
                focus: 0,
                relay_choice: [true; 7],
                laser: 0,
                status: SmoothieStatus::default(),
                last_http: None,
                http_error: None,
            },
            audio: AudioState {
                selected: 0,
                volumes: [None; 4],
                chosen: [None; 4],
                raise_maximum_volume: false,
                muted: [None; 4],
                detached: [None; 4],
            },
            #[cfg(feature = "audio-pulse")]
            audio_pulse: super::audio::State::default(),
            theme_view: ThemeViewState::default(),
            text_input: None,
            hits: HitAreas::default(),
            too_small: false,
            help_max_scroll: Cell::new(u16::MAX),
            #[cfg(feature = "tui-mouse")]
            last_mouse_click: None,
        };

        if connect {
            // Outside the subraum the connect would only time out; the
            // network check decides, see `handle_network_event`.
            if app.defer_connect_for_network() {
                app.set_status("Checking the network…", StatusKind::Info);
            } else {
                app.connect_automatically();
            }
        } else {
            app.set_status(
                "Disconnected — press C for the connection menu, ? for help",
                StatusKind::Info,
            );
        }

        // After the connection status, so it is what the status bar shows.
        if let Some(notice) = app.options.theme_notice.take() {
            app.set_status(notice, StatusKind::Error);
        }

        app.maybe_refresh_heizung();
        app.maybe_refresh_climate();
        app.maybe_refresh_power();
        app
    }

    /// The connect the TUI starts by itself, as opposed to one from the
    /// connection menu.
    pub(super) fn connect_automatically(&mut self) {
        if self.mqtt_tx.send(MqttCommand::Connect).is_err() {
            self.set_status("MQTT supervisor is not running", StatusKind::Error);
        } else {
            self.connection = ConnectionState::Connecting { attempt: 0 };
            self.set_status("Connecting…", StatusKind::Info);
        }
    }

    /// The busy policy shared by every worker-backed tab: a user command
    /// issued while the worker is busy is remembered (the latest one wins) and
    /// sent when the worker answers. Callers store the command and call this
    /// for the visible hint. Background polls are skipped while busy instead.
    pub(super) fn announce_queued(&mut self, tab: &str) {
        self.set_status(
            format!("{tab} is busy — queued, sent when it answers"),
            StatusKind::Info,
        );
    }

    /// Show a message in the status bar. Every message is a sentence without
    /// a trailing period and expires (see [`StatusKind::timeout`]); errors also
    /// go to the application log, where they stay.
    pub fn set_status(&mut self, text: impl Into<String>, kind: StatusKind) {
        let text = sentence(text.into());
        if kind == StatusKind::Error {
            tracing::warn!("{text}");
        }
        self.status = Some(StatusMessage {
            text,
            kind,
            at: Instant::now(),
        });
    }

    /// Mouse input is resolved against the areas recorded by the last draw
    /// (`self.hits`), never against a recomputed layout.
    #[cfg(feature = "tui-mouse")]
    pub fn handle_mouse(&mut self, mouse: MouseEvent) {
        let scroll = match mouse.kind {
            MouseEventKind::ScrollUp => Some(-1),
            MouseEventKind::ScrollDown => Some(1),
            _ => None,
        };
        if self.too_small {
            return;
        }
        let (column, row) = (mouse.column, mouse.row);
        if self.popup.is_some() {
            if matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left)) {
                self.handle_popup_mouse(mouse);
            } else if let (Some(direction), Some(Popup::Help { scroll })) =
                (scroll, &mut self.popup)
            {
                let end = self.help_max_scroll.get();
                *scroll = if direction < 0 {
                    (*scroll).min(end).saturating_sub(3)
                } else {
                    scroll.saturating_add(3).min(end)
                };
            }
            return;
        }
        if self.text_input.is_some() {
            return;
        }
        if let Some(direction) = scroll {
            self.handle_scroll(column, row, direction);
            return;
        }
        let pressed = matches!(mouse.kind, MouseEventKind::Down(MouseButton::Left));
        let dragging = matches!(mouse.kind, MouseEventKind::Drag(MouseButton::Left));
        let double_click = pressed && self.is_double_click(mouse);
        if !pressed && !dragging {
            return;
        }

        if self.hits.contains(Hit::Header, column, row) {
            self.zone = FocusZone::Content;
        } else if self.hits.contains(Hit::Traffic, column, row) {
            self.zone = FocusZone::Traffic;
            self.select_traffic_row(column, row);
        } else if self.hits.contains(Hit::Log, column, row) {
            self.zone = FocusZone::AppLog;
        } else if self.hits.contains(Hit::Sidebar, column, row) {
            self.zone = FocusZone::Sidebar;
            if let Some(section) = self
                .hits
                .row(Hit::SidebarRows, column, row)
                .and_then(|index| Section::ALL.get(index))
            {
                self.change_section(*section);
            }
        } else if self.hits.contains(Hit::Content, column, row) {
            self.zone = FocusZone::Content;
            self.handle_content_click(mouse, dragging, double_click);
        }
    }

    #[cfg(feature = "tui-mouse")]
    fn is_double_click(&mut self, mouse: MouseEvent) -> bool {
        let now = Instant::now();
        let previous = self
            .last_mouse_click
            .replace((now, mouse.column, mouse.row, self.section));
        previous.is_some_and(|(at, column, row, section)| {
            section == self.section
                && column == mouse.column
                && row == mouse.row
                && now.duration_since(at) <= Duration::from_millis(500)
        })
    }

    #[cfg(feature = "tui-mouse")]
    fn handle_popup_mouse(&mut self, mouse: MouseEvent) {
        let choice = if self
            .hits
            .contains(Hit::PopupConfirm, mouse.column, mouse.row)
        {
            ConfirmChoice::Confirm
        } else if self
            .hits
            .contains(Hit::PopupCancel, mouse.column, mouse.row)
        {
            ConfirmChoice::Cancel
        } else {
            return;
        };
        match self.popup.take() {
            Some(popup) if popup.confirm_choice().is_some() => self.resolve_confirm(popup, choice),
            other => self.popup = other,
        }
    }

    /// Wheel scrolling over the sidebar or the content. The traffic and log
    /// panes do not react to the wheel.
    #[cfg(feature = "tui-mouse")]
    fn handle_scroll(&mut self, column: u16, row: u16, direction: i32) {
        if self.hits.contains(Hit::Sidebar, column, row) {
            self.zone = FocusZone::Sidebar;
            for _ in 0..3 {
                self.change_section(if direction < 0 {
                    self.section.prev()
                } else {
                    self.section.next()
                });
            }
        } else if self.hits.contains(Hit::Content, column, row) {
            self.zone = FocusZone::Content;
            let key = KeyEvent::new(
                if direction < 0 {
                    KeyCode::Up
                } else {
                    KeyCode::Down
                },
                KeyModifiers::NONE,
            );
            for _ in 0..3 {
                self.handle_content_key(key);
            }
        }
    }

    #[cfg(feature = "tui-mouse")]
    fn select_traffic_row(&mut self, column: u16, row: u16) {
        let Some(index) = self.hits.row(Hit::TrafficRows, column, row) else {
            return;
        };
        let entry = self
            .traffic
            .filtered(self.section)
            .get(index)
            .copied()
            .cloned();
        if let Some(entry) = entry {
            self.traffic_selected = Some(index);
            self.popup = Some(Popup::TrafficDetail { entry });
        }
    }

    #[cfg(feature = "tui-mouse")]
    fn handle_content_click(&mut self, mouse: MouseEvent, dragging: bool, double_click: bool) {
        // Only sliders follow a drag; everything else reacts to a press.
        if dragging && !matches!(self.section, Section::WhiteLight | Section::Smoothie) {
            return;
        }
        let (column, row) = (mouse.column, mouse.row);
        let at = |hit| self.hits.contains(hit, column, row);
        let row_of = |hit| self.hits.row(hit, column, row);
        match self.section {
            Section::Overview => {
                if let Some(index) = row_of(Hit::OverviewSections) {
                    if index < Section::ALL.len() {
                        self.overview.focus = index;
                        self.change_section(Section::ALL[index]);
                    }
                }
            }
            Section::Lighting => {
                if let Some(index) = row_of(Hit::LightingGroups) {
                    if let Some(group) = self.visible_lighting_groups().get(index) {
                        self.lighting.group = *group;
                        if double_click {
                            self.send_dmx();
                        }
                    }
                } else if let Some(index) = row_of(Hit::LightingAnimations) {
                    if index < DmxAnimation::ALL.len() {
                        self.lighting.animation = index;
                        if double_click {
                            self.send_dmx();
                        }
                    }
                } else if at(Hit::LightingSend) && double_click {
                    self.send_dmx();
                }
            }
            Section::WhiteLight => {
                let sliders = at(Hit::WhiteSliders);
                if at(Hit::WhiteWarm) || (dragging && self.white_light.focus == 0 && sliders) {
                    self.white_light.focus = 0;
                    self.white_light.warm = gauge_value(self.hits.rect(Hit::WhiteWarm), column);
                    self.white_light.dirty = true;
                } else if at(Hit::WhiteCold) || (dragging && self.white_light.focus == 1 && sliders)
                {
                    self.white_light.focus = 1;
                    self.white_light.cold = gauge_value(self.hits.rect(Hit::WhiteCold), column);
                    self.white_light.dirty = true;
                } else if dragging {
                    // A drag only moves sliders.
                } else if at(Hit::WhiteApply) {
                    self.apply_white_light();
                } else if let Some(cell) = row_of(Hit::WhiteCells)
                    .and_then(|index| self.visible_white_light_cells().get(index).copied())
                {
                    self.white_light.focus = 3 + cell;
                    if double_click {
                        self.white_light.selected[cell] = true;
                        self.white_light.selection_changed();
                        self.apply_white_light();
                    } else {
                        self.white_light.selected[cell] = !self.white_light.selected[cell];
                        self.white_light.selection_changed();
                    }
                }
            }
            Section::Outlets => {
                if let Some(index) = row_of(Hit::OutletRows) {
                    if index < Outlet::ALL.len() {
                        self.outlets.row = index;
                        if at(Hit::OutletOn) {
                            self.outlets.action = 0;
                        } else if at(Hit::OutletOff) {
                            self.outlets.action = 1;
                        }
                        if double_click {
                            self.send_outlet();
                        }
                    }
                }
            }
            Section::Alerts => {
                if let Some(index) = row_of(Hit::AlertActions) {
                    if index < 6 {
                        self.alerts.focus = index;
                        if double_click {
                            self.send_alert();
                        }
                    }
                }
            }
            Section::System => {
                if let Some(index) = row_of(Hit::SystemActions) {
                    if index < 2 {
                        self.system.focus = index;
                        if double_click {
                            self.request_command(ControlCommand::Telinit { on: index == 0 });
                        }
                    }
                }
            }
            Section::Smoothie => {
                if let Some(relay) = row_of(Hit::SmoothieRelays).filter(|_| !dragging) {
                    if relay < 7 {
                        self.smoothie.focus = relay;
                        if at(Hit::SmoothieRelayOn) {
                            self.smoothie.relay_choice[relay] = true;
                        } else if at(Hit::SmoothieRelayOff) {
                            self.smoothie.relay_choice[relay] = false;
                        }
                        if double_click {
                            self.send_smoothie();
                        }
                    }
                } else if at(Hit::SmoothieLaserPanel) {
                    if at(Hit::SmoothieLaser) || (dragging && self.smoothie.focus == 7) {
                        self.smoothie.focus = 7;
                        self.smoothie.laser =
                            gauge_value(self.hits.rect(Hit::SmoothieLaser), column);
                    } else if at(Hit::SmoothieApply) {
                        self.smoothie.focus = 7;
                    } else if at(Hit::SmoothieZero) {
                        self.smoothie.focus = 8;
                    }
                    if double_click {
                        self.send_smoothie();
                    }
                }
            }
            Section::Theme => {
                if let Some(index) = row_of(Hit::ThemeRoles) {
                    if index < ThemeRole::ALL.len() {
                        self.theme_view.focus = index;
                        let role = ThemeRole::ALL[index];
                        let current = self.theme.get(role);
                        let default = Theme::preset(self.theme_preset).get(role);
                        self.popup = Some(Popup::ColorPicker {
                            picker: ColorPicker::new(role, current, default),
                        });
                    }
                }
            }
            // Mouse interaction is not implemented for these sections yet.
            Section::Pizzamat
            | Section::Heizung
            | Section::Climate
            | Section::Power
            | Section::Music => {}
            Section::Audio => {
                if let Some(card) = (0..AudioState::CARDS).find(|card| at(Hit::AudioCard(*card))) {
                    self.audio.selected = card;
                }
            }
            Section::Soundboard => self.handle_soundboard_click(mouse, double_click),
            #[cfg(feature = "strichliste")]
            Section::Strichliste => self.handle_strichliste_click(mouse, double_click),
            #[cfg(feature = "user")]
            Section::Presence => self.handle_presence_click(mouse, double_click),
            #[cfg(feature = "config")]
            Section::Settings => self.handle_settings_click(mouse, double_click),
        }
    }

    pub fn handle_key(&mut self, key: KeyEvent) {
        if key.kind == KeyEventKind::Release {
            return;
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        // Ctrl+C quits from everywhere, including text fields.
        if ctrl && matches!(key.code, KeyCode::Char('c' | 'C')) {
            self.should_quit = true;
            return;
        }
        // Nothing of the interface is visible on the "terminal too small"
        // screen, so no key may act on it. Only quitting works.
        if self.too_small {
            self.should_quit = matches!(key.code, KeyCode::Char('Q'));
            return;
        }
        // One rule for every text field: while one is active it receives all
        // printable characters (including q/Q and the global shortcuts) and
        // Esc leaves it. [`Self::may_interrupt`] keeps popups that open on
        // their own away while one is in use.
        if self.popup_text_active() {
            self.handle_popup_key(key);
            return;
        }
        #[cfg(feature = "strichliste")]
        if self.popup.is_none()
            && self.section == Section::Strichliste
            && self.zone == FocusZone::Content
            && self.strichliste.form.is_some()
        {
            self.handle_strichliste_input(key);
            return;
        }
        if self.popup.is_none()
            && self.section == Section::Soundboard
            && self.zone == FocusZone::Content
            && self.soundboard.editing
        {
            self.handle_soundboard_input(key);
            return;
        }
        #[cfg(feature = "user")]
        if self.popup.is_none()
            && self.section == Section::Presence
            && self.zone == FocusZone::Content
            && self.presence.eta.is_some()
        {
            self.handle_presence_input(key);
            return;
        }
        if self.popup.is_none() && self.text_input.is_some() && !ctrl {
            self.handle_text_input_key(key);
            return;
        }
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);
        if matches!(key.code, KeyCode::Char('Q'))
            || (matches!(key.code, KeyCode::Char('q')) && shift)
        {
            self.should_quit = true;
            return;
        }

        if self.popup.is_some() {
            self.handle_popup_key(key);
            return;
        }

        if ctrl {
            match key.code {
                KeyCode::Char('l') => {
                    self.text_input = None;
                    self.toggle_log();
                    return;
                }
                KeyCode::Char('t') => {
                    self.text_input = None;
                    self.zone = if self.zone == FocusZone::Traffic {
                        FocusZone::Content
                    } else {
                        FocusZone::Traffic
                    };
                    return;
                }
                KeyCode::Char('g') => {
                    self.text_input = None;
                    if self.zone == FocusZone::AppLog {
                        self.zone = FocusZone::Content;
                    } else {
                        self.show_log = true;
                        self.zone = FocusZone::AppLog;
                    }
                    return;
                }
                KeyCode::Up if self.show_log && self.zone == FocusZone::AppLog => {
                    self.text_input = None;
                    self.log_height_pct = (self.log_height_pct + 5).min(50);
                    return;
                }
                KeyCode::Down if self.show_log && self.zone == FocusZone::AppLog => {
                    self.text_input = None;
                    self.log_height_pct = self.log_height_pct.saturating_sub(5).max(20);
                    return;
                }
                _ => {}
            }
        }

        if self.text_input.is_some() {
            self.handle_text_input_key(key);
            return;
        }

        #[cfg(feature = "strichliste")]
        if self.zone == FocusZone::Content
            && self.section == Section::Strichliste
            && self.strichliste.show_transactions
            && matches!(key.code, KeyCode::Esc | KeyCode::Char('q'))
        {
            self.handle_strichliste_key(key);
            return;
        }

        // These actions are available from every focus zone and mean the same
        // on every tab; no section reuses their keys.
        match key.code {
            KeyCode::Char('?') => {
                self.popup = Some(Popup::Help { scroll: 0 });
                return;
            }
            KeyCode::Char('S') => {
                self.toggle_safe_mode();
                return;
            }
            KeyCode::Char('C') => {
                self.popup = Some(Popup::Connection {
                    selected: self.default_connection_action(),
                });
                return;
            }
            KeyCode::Char('r') => {
                self.refresh_section();
                return;
            }
            KeyCode::Char('[') => {
                self.change_section(self.section.prev());
                return;
            }
            KeyCode::Char(']') => {
                self.change_section(self.section.next());
                return;
            }
            KeyCode::Tab => {
                self.cycle_zone(true);
                return;
            }
            KeyCode::BackTab => {
                self.cycle_zone(false);
                return;
            }
            _ => {}
        }

        if self.zone == FocusZone::AppLog {
            self.handle_log_key(key);
            return;
        }
        if self.zone == FocusZone::Traffic {
            self.handle_traffic_key(key);
            return;
        }

        match key.code {
            KeyCode::Char('q') => {
                self.go_back();
                return;
            }
            KeyCode::Esc => {
                self.escape();
                return;
            }
            _ => {}
        }

        match self.zone {
            FocusZone::Sidebar => self.handle_sidebar_key(key),
            FocusZone::Content => self.handle_content_key(key),
            FocusZone::Traffic | FocusZone::AppLog => {}
        }
    }

    /// A popup with an active text field (color picker value or palette filter).
    /// The user is typing into a field of a tab (not of a popup).
    fn typing(&self) -> bool {
        #[cfg(feature = "strichliste")]
        if self.strichliste.form.is_some() {
            return true;
        }
        #[cfg(feature = "user")]
        if self.presence.eta.is_some() {
            return true;
        }
        self.soundboard.editing || self.text_input.is_some()
    }

    /// Whether a popup nobody asked for may open now. Never over another
    /// popup, and never while keys go to a text field: the next letter typed
    /// would answer it.
    // Only the optional background workers open such popups.
    #[allow(dead_code)]
    pub(super) fn may_interrupt(&self) -> bool {
        self.popup.is_none() && !self.typing()
    }

    fn popup_text_active(&self) -> bool {
        matches!(&self.popup, Some(Popup::ColorPicker { picker }) if picker.text_active())
    }

    fn handle_popup_key(&mut self, key: KeyEvent) {
        let text_active = self.popup_text_active();
        let Some(popup) = self.popup.take() else {
            return;
        };

        // Every confirmation popup shares its keys and its outcome handling.
        if let Some(selected) = popup.confirm_choice() {
            match ConfirmKey::of(key.code, selected) {
                ConfirmKey::Toggle => {
                    self.popup = Some(popup.with_confirm_choice(selected.toggle()))
                }
                ConfirmKey::Decide(choice) => self.resolve_confirm(popup, choice),
                ConfirmKey::Other => self.popup = Some(popup),
            }
            return;
        }

        if matches!(key.code, KeyCode::Char('q')) && !text_active {
            if let Popup::ColorPicker { picker } = &popup {
                self.restore_picker_color(picker);
            }
            self.set_status("Cancelled", StatusKind::Info);
            return;
        }

        let mut next = None;
        match popup {
            // Confirmation popups never get here; see above.
            confirmation @ (Popup::Quit { .. }
            | Popup::SafeModeOff { .. }
            | Popup::ConfirmCommand { .. }
            | Popup::ThemeReset { .. }) => next = Some(confirmation),
            #[cfg(feature = "self-update")]
            confirmation @ Popup::UpdateRestart { .. } => next = Some(confirmation),
            #[cfg(feature = "config")]
            confirmation @ Popup::Restart { .. } => next = Some(confirmation),
            #[cfg(feature = "self-update")]
            Popup::UpdateOffer {
                release,
                current_is_release,
                selected,
            } => next = self.handle_update_offer_key(key, release, current_is_release, selected),
            Popup::Help { scroll } => {
                // The last frame knows where the text ends; never scroll past it.
                let end = self.help_max_scroll.get();
                let scroll = scroll.min(end);
                let scroll = match key.code {
                    KeyCode::Esc | KeyCode::Char('?') => None,
                    KeyCode::Up => Some(scroll.saturating_sub(1)),
                    KeyCode::Down => Some(scroll.saturating_add(1)),
                    KeyCode::PageUp => Some(scroll.saturating_sub(10)),
                    KeyCode::PageDown => Some(scroll.saturating_add(10)),
                    KeyCode::Home => Some(0),
                    KeyCode::End => Some(end),
                    _ => Some(scroll),
                };
                next = scroll.map(|scroll| Popup::Help {
                    scroll: scroll.min(end),
                });
            }
            Popup::TrafficDetail { entry } => match key.code {
                KeyCode::Esc | KeyCode::Enter => {}
                _ => next = Some(Popup::TrafficDetail { entry }),
            },
            #[cfg(feature = "strichliste")]
            Popup::StrichlisteError { message } => match key.code {
                KeyCode::Esc | KeyCode::Enter => {}
                _ => next = Some(Popup::StrichlisteError { message }),
            },
            #[cfg(feature = "strichliste")]
            Popup::StrichlisteTransaction {
                transaction,
                mut scroll,
            } => match key.code {
                KeyCode::Esc | KeyCode::Enter => {}
                _ => {
                    match key.code {
                        KeyCode::Up => scroll = scroll.saturating_sub(1),
                        KeyCode::Down => scroll = scroll.saturating_add(1),
                        KeyCode::PageUp => scroll = scroll.saturating_sub(10),
                        KeyCode::PageDown => scroll = scroll.saturating_add(10),
                        KeyCode::Home => scroll = 0,
                        _ => {}
                    }
                    next = Some(Popup::StrichlisteTransaction {
                        transaction,
                        scroll,
                    });
                }
            },
            Popup::ColorPicker { mut picker } => match picker.handle_key(key) {
                PickerOutcome::Changed => {
                    self.theme.set(picker.role, picker.current_color());
                    next = Some(Popup::ColorPicker { picker });
                }
                PickerOutcome::Reset => {
                    self.theme.set(picker.role, picker.default_color);
                    self.set_status(
                        format!("Theme {} reset", picker.role.title()),
                        StatusKind::Info,
                    );
                }
                PickerOutcome::Apply => {
                    self.theme.set(picker.role, picker.current_color());
                    self.set_status(
                        format!("Theme {} updated", picker.role.title()),
                        StatusKind::Success,
                    );
                }
                PickerOutcome::Cancel => {
                    self.restore_picker_color(&picker);
                    self.set_status("Color change cancelled", StatusKind::Info);
                }
                PickerOutcome::None => {
                    next = Some(Popup::ColorPicker { picker });
                }
            },
            Popup::Connection { mut selected } => {
                let count = ConnectionAction::ALL.len();
                let shortcut = ConnectionAction::ALL
                    .into_iter()
                    .find(|action| key.code == KeyCode::Char(action.key()));
                match key.code {
                    KeyCode::Esc | KeyCode::Char('C') => {}
                    KeyCode::Up => {
                        selected = (selected + count - 1) % count;
                        next = Some(Popup::Connection { selected });
                    }
                    KeyCode::Down | KeyCode::Tab => {
                        selected = (selected + 1) % count;
                        next = Some(Popup::Connection { selected });
                    }
                    KeyCode::Enter => self.run_connection_action(ConnectionAction::ALL[selected]),
                    _ => match shortcut {
                        Some(action) => self.run_connection_action(action),
                        None => next = Some(Popup::Connection { selected }),
                    },
                }
            }
        }

        self.popup = next;
    }

    /// Carry out or abandon what a confirmation popup asked about. Keys and
    /// mouse clicks both end here.
    fn resolve_confirm(&mut self, popup: Popup, choice: ConfirmChoice) {
        let confirmed = choice.is_confirm();
        match popup {
            Popup::Quit { .. } if confirmed => self.should_quit = true,
            Popup::Quit { .. } => self.set_status("Quit cancelled", StatusKind::Info),
            Popup::SafeModeOff { .. } if confirmed => {
                self.safe_mode = false;
                self.set_status("Safe mode disabled", StatusKind::Error);
            }
            Popup::SafeModeOff { .. } => {
                self.set_status("Safe mode remains enabled", StatusKind::Info);
            }
            Popup::ConfirmCommand { pending, .. } if confirmed => self.confirm_pending(pending),
            Popup::ConfirmCommand { .. } => {
                self.set_status("Command cancelled", StatusKind::Info);
            }
            Popup::ThemeReset { .. } if confirmed => {
                self.theme = Theme::preset(self.theme_preset);
                self.set_status("Theme reset", StatusKind::Success);
            }
            Popup::ThemeReset { .. } => {
                self.set_status("Theme reset cancelled", StatusKind::Info);
            }
            #[cfg(feature = "self-update")]
            Popup::UpdateRestart { version, .. } => {
                self.resolve_update_restart(&version, confirmed);
            }
            #[cfg(feature = "config")]
            Popup::Restart { .. } => self.resolve_restart(confirmed),
            // Not a confirmation: leave it open.
            other => self.popup = Some(other),
        }
    }

    fn restore_picker_color(&mut self, picker: &ColorPicker) {
        self.theme.set(picker.role, picker.original_color);
    }

    fn handle_text_input_key(&mut self, key: KeyEvent) {
        let Some(mut state) = self.text_input.take() else {
            return;
        };

        match &mut state.mode {
            TextInputMode::Heizung { field, input } => match key.code {
                KeyCode::Esc => {}
                KeyCode::Enter => {
                    if let Err(error) = self.heizung.set_field(*field, input.value()) {
                        self.set_status(error.to_string(), StatusKind::Error);
                        self.text_input = Some(state);
                    }
                }
                _ => {
                    input.handle_event(&Event::Key(key));
                    self.text_input = Some(state);
                }
            },
            TextInputMode::Pizza {
                operation,
                fields,
                input,
            } => match key.code {
                KeyCode::Esc => {}
                KeyCode::Enter => {
                    let value = input.value().trim().to_string();
                    if value.is_empty() || value.chars().any(char::is_control) || value.len() > 4096
                    {
                        self.set_status(
                            "Enter a nonempty value (maximum 4096 bytes, no control characters)",
                            StatusKind::Error,
                        );
                        self.text_input = Some(state);
                    } else if let Some(operation) = *operation {
                        if operation == subraumctl_pizzamat::Operation::SetDefault
                            && fields.is_empty()
                            && value.contains(char::is_whitespace)
                        {
                            self.set_status(
                                "Default-order service must be a single word",
                                StatusKind::Error,
                            );
                            self.text_input = Some(state);
                            return;
                        }
                        fields.push(value);
                        if fields.len() < operation.fields().len() {
                            *input = Input::default();
                            self.text_input = Some(state);
                        } else {
                            match subraumctl_pizzamat::Request::new(
                                operation,
                                &self.options.pizzamat.user,
                                fields,
                            ) {
                                Ok(request) => self.request_pizzamat(request),
                                Err(error) => {
                                    self.set_status(error.to_string(), StatusKind::Error);
                                    fields.pop();
                                    self.text_input = Some(state);
                                }
                            }
                        }
                    } else {
                        self.options.pizzamat.user = value;
                        self.set_status("Pizzamat identity updated", StatusKind::Info);
                    }
                }
                _ => {
                    input.handle_event(&Event::Key(key));
                    self.text_input = Some(state);
                }
            },
            TextInputMode::Search { section, input } => match key.code {
                KeyCode::Esc => {
                    self.clear_filter(*section);
                }
                KeyCode::Enter => {
                    self.apply_search_filter(*section, input.value());
                }
                _ => {
                    input.handle_event(&Event::Key(key));
                    self.apply_search_filter(*section, input.value());
                    self.text_input = Some(state);
                }
            },
            TextInputMode::ExactWarm { input } => match key.code {
                KeyCode::Esc => {}
                KeyCode::Enter => {
                    if let Ok(value) = input.value().trim().parse::<f64>() {
                        self.white_light.warm = value.round().clamp(0.0, 255.0) as u8;
                        self.white_light.dirty = true;
                    }
                }
                _ => {
                    input.handle_event(&Event::Key(key));
                    self.text_input = Some(state);
                }
            },
            TextInputMode::ExactCold { input } => match key.code {
                KeyCode::Esc => {}
                KeyCode::Enter => {
                    if let Ok(value) = input.value().trim().parse::<f64>() {
                        self.white_light.cold = value.round().clamp(0.0, 255.0) as u8;
                        self.white_light.dirty = true;
                    }
                }
                _ => {
                    input.handle_event(&Event::Key(key));
                    self.text_input = Some(state);
                }
            },
            TextInputMode::ExactLaser { input } => match key.code {
                KeyCode::Esc => {}
                KeyCode::Enter => {
                    if let Ok(value) = input.value().trim().parse::<f64>() {
                        self.smoothie.laser = value.round().clamp(0.0, 255.0) as u8;
                    }
                }
                _ => {
                    input.handle_event(&Event::Key(key));
                    self.text_input = Some(state);
                }
            },
            #[cfg(feature = "config")]
            TextInputMode::Setting { index, input } => match key.code {
                KeyCode::Esc => {}
                KeyCode::Enter => {
                    // A rejected value stays in the field to be corrected.
                    if !self.store_setting(*index, Some(input.value())) {
                        self.text_input = Some(state);
                    }
                }
                _ => {
                    input.handle_event(&Event::Key(key));
                    self.text_input = Some(state);
                }
            },
            TextInputMode::ExactAudioVolume { room, input } => match key.code {
                KeyCode::Esc => {}
                KeyCode::Enter => match input.value().trim().parse::<u8>() {
                    Ok(value) if value <= 200 => {
                        let room_index = *room;
                        let room = AudioRoom::ALL[room_index];
                        if !self.audio.raise_maximum_volume && value > 100 {
                            self.set_status(
                                "Raise the maximum volume with M to enter values above 100%",
                                StatusKind::Error,
                            );
                            self.text_input = Some(state);
                            return;
                        }
                        self.audio.chosen[room_index] = Some(value);
                        self.text_input = None;
                        self.request_command(ControlCommand::AudioVolume {
                            room,
                            percent: value,
                        });
                    }
                    _ => self.set_status("Volume must be between 0 and 200", StatusKind::Error),
                },
                _ => {
                    input.handle_event(&Event::Key(key));
                    self.text_input = Some(state);
                }
            },
        }
    }

    fn handle_log_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => {
                self.show_log = false;
                self.zone = FocusZone::Content;
            }
            KeyCode::Char('t') => {
                tracing::warn!("test log line");
                self.set_status("Test log line emitted", StatusKind::Info);
            }
            _ => {}
        }
    }

    fn handle_traffic_key(&mut self, key: KeyEvent) {
        let len = self.traffic.filtered(self.section).len();
        if len == 0 {
            if matches!(key.code, KeyCode::Esc | KeyCode::Char('q')) {
                self.zone = FocusZone::Content;
            }
            return;
        }

        match key.code {
            KeyCode::Up => {
                self.traffic_selected = Some(match self.traffic_selected {
                    Some(index) => index.saturating_sub(1),
                    None => len - 1,
                });
            }
            KeyCode::Down => {
                self.traffic_selected = Some(match self.traffic_selected {
                    Some(index) => (index + 1).min(len - 1),
                    None => 0,
                });
            }
            KeyCode::PageUp => {
                self.traffic_selected = Some(
                    self.traffic_selected
                        .unwrap_or(len)
                        .saturating_sub(5)
                        .min(len - 1),
                );
            }
            KeyCode::PageDown => {
                self.traffic_selected = Some((self.traffic_selected.unwrap_or(0) + 5).min(len - 1));
            }
            KeyCode::Char('g') => {
                self.traffic_selected = Some(0);
            }
            KeyCode::Char('G') => {
                self.traffic_selected = Some(len - 1);
            }
            KeyCode::Enter => {
                if let Some(index) = self.traffic_selected {
                    let entry = self
                        .traffic
                        .filtered(self.section)
                        .get(index)
                        .copied()
                        .cloned();
                    if let Some(entry) = entry {
                        self.popup = Some(Popup::TrafficDetail { entry });
                    }
                }
            }
            KeyCode::Esc | KeyCode::Char('q') => {
                self.zone = FocusZone::Content;
                self.traffic_selected = None;
            }
            _ => {}
        }
    }

    fn handle_sidebar_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Up => self.change_section(self.section.prev()),
            KeyCode::Down => self.change_section(self.section.next()),
            KeyCode::Home => self.change_section(Section::ALL[0]),
            KeyCode::End => self.change_section(Section::ALL[Section::ALL.len() - 1]),
            KeyCode::Enter => self.zone = FocusZone::Content,
            _ => {}
        }
    }

    fn handle_content_key(&mut self, key: KeyEvent) {
        match self.section {
            Section::Overview => self.handle_overview_key(key),
            Section::Lighting => self.handle_lighting_key(key),
            Section::WhiteLight => self.handle_white_light_key(key),
            Section::Outlets => self.handle_outlets_key(key),
            Section::Alerts => self.handle_alerts_key(key),
            Section::System => self.handle_system_key(key),
            Section::Smoothie => self.handle_smoothie_key(key),
            Section::Audio => self.handle_audio_key(key),
            Section::Theme => self.handle_theme_key(key),
            Section::Pizzamat => self.handle_pizzamat_key(key),
            Section::Heizung => self.handle_heizung_key(key),
            Section::Climate => self.handle_climate_key(key),
            Section::Power => self.handle_power_key(key),
            Section::Music => self.handle_music_key(key),
            Section::Soundboard => self.handle_soundboard_key(key),
            #[cfg(feature = "strichliste")]
            Section::Strichliste => self.handle_strichliste_key(key),
            #[cfg(feature = "user")]
            Section::Presence => self.handle_presence_key(key),
            #[cfg(feature = "config")]
            Section::Settings => self.handle_settings_key(key),
        }
    }

    fn handle_overview_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Up => {
                self.overview.focus = self
                    .overview
                    .focus
                    .checked_sub(1)
                    .unwrap_or(Section::ALL.len() - 1);
            }
            KeyCode::Down => {
                self.overview.focus = (self.overview.focus + 1) % Section::ALL.len();
            }
            KeyCode::Enter => {
                self.change_section(Section::ALL[self.overview.focus]);
            }
            _ => {}
        }
    }

    fn handle_lighting_key(&mut self, key: KeyEvent) {
        let visible = self.visible_lighting_groups();
        match key.code {
            KeyCode::Up => {
                self.lighting.group = next_in(&visible, self.lighting.group, false);
            }
            KeyCode::Down => {
                self.lighting.group = next_in(&visible, self.lighting.group, true);
            }
            KeyCode::Home => {
                if let Some(first) = visible.first() {
                    self.lighting.group = *first;
                }
            }
            KeyCode::End => {
                if let Some(last) = visible.last() {
                    self.lighting.group = *last;
                }
            }
            KeyCode::Left => {
                self.lighting.animation = (self.lighting.animation + DmxAnimation::ALL.len() - 1)
                    % DmxAnimation::ALL.len();
            }
            KeyCode::Right => {
                self.lighting.animation = (self.lighting.animation + 1) % DmxAnimation::ALL.len();
            }
            KeyCode::Enter => {
                if visible.is_empty() {
                    self.set_status("No matching groups", StatusKind::Info);
                } else {
                    self.send_dmx();
                }
            }
            KeyCode::Char('/') => self.start_search(),
            _ => {}
        }
    }

    fn handle_white_light_key(&mut self, key: KeyEvent) {
        let items = self.white_light_focus_items();
        match key.code {
            KeyCode::Up => {
                self.white_light.focus = next_in(&items, self.white_light.focus, false);
            }
            KeyCode::Down => {
                self.white_light.focus = next_in(&items, self.white_light.focus, true);
            }
            KeyCode::Left => {
                self.adjust_white_light(if key.modifiers.contains(KeyModifiers::SHIFT) {
                    -16
                } else {
                    -1
                })
            }
            KeyCode::Right => {
                self.adjust_white_light(if key.modifiers.contains(KeyModifiers::SHIFT) {
                    16
                } else {
                    1
                })
            }
            KeyCode::Home => self.set_white_light_bound(false),
            KeyCode::End => self.set_white_light_bound(true),
            KeyCode::Char('a') => {
                self.white_light.selected = [true; 15];
                self.white_light.selection_changed();
            }
            KeyCode::Char('n') => {
                self.white_light.selected = [false; 15];
                self.white_light.selection_changed();
            }
            KeyCode::Char('/') => self.start_search(),
            KeyCode::Char('w') => self.white_light.focus = 0,
            KeyCode::Char('c') => self.white_light.focus = 1,
            KeyCode::Char(' ') => self.toggle_white_light_focus(),
            KeyCode::Enter => match self.white_light.focus {
                0 => {
                    self.text_input = Some(TextInputState {
                        mode: TextInputMode::ExactWarm {
                            input: Input::new(self.white_light.warm.to_string()),
                        },
                    });
                }
                1 => {
                    self.text_input = Some(TextInputState {
                        mode: TextInputMode::ExactCold {
                            input: Input::new(self.white_light.cold.to_string()),
                        },
                    });
                }
                2 => self.apply_white_light(),
                focus => {
                    if let Some(index) = focus.checked_sub(3) {
                        if index < 15 {
                            self.white_light.selected[index] = !self.white_light.selected[index];
                            self.white_light.selection_changed();
                        }
                    }
                }
            },
            KeyCode::Char(ch) if ch.is_ascii_digit() => match self.white_light.focus {
                0 => self.start_exact_warm(key),
                1 => self.start_exact_cold(key),
                _ => {}
            },
            _ => {}
        }
    }

    fn toggle_white_light_focus(&mut self) {
        match self.white_light.focus {
            2 => self.apply_white_light(),
            focus => {
                if let Some(index) = focus.checked_sub(3) {
                    if index < 15 {
                        self.white_light.selected[index] = !self.white_light.selected[index];
                        self.white_light.selection_changed();
                    }
                }
            }
        }
    }

    fn adjust_white_light(&mut self, delta: i16) {
        match self.white_light.focus {
            0 => self.white_light.warm = adjust_u8(self.white_light.warm, delta),
            1 => self.white_light.cold = adjust_u8(self.white_light.cold, delta),
            _ => return,
        }
        self.white_light.dirty = true;
    }

    fn set_white_light_bound(&mut self, maximum: bool) {
        match self.white_light.focus {
            0 => self.white_light.warm = if maximum { 255 } else { 0 },
            1 => self.white_light.cold = if maximum { 255 } else { 0 },
            _ => return,
        }
        self.white_light.dirty = true;
    }

    fn request_white_light_state(&mut self) {
        if self.options.dry_run || !self.connection.is_connected() {
            return;
        }
        if self
            .mqtt_tx
            .send(MqttCommand::Publish {
                topic: TOPIC_WHITE_LIGHT_REQUEST_ALL.to_string(),
                payload: WHITE_LIGHT_REQUEST_STATE_PAYLOAD.to_string(),
                retain: false,
            })
            .is_err()
        {
            self.set_status("MQTT supervisor stopped", StatusKind::Error);
        }
    }

    fn apply_white_light(&mut self) {
        let cells: Vec<String> = white_light::CELLS
            .iter()
            .enumerate()
            .filter(|(index, _)| self.white_light.selected[*index])
            .map(|(_, cell)| cell.id.to_string())
            .collect();
        if cells.is_empty() {
            self.set_status("No white-light cells selected", StatusKind::Error);
            return;
        }
        self.request_command(ControlCommand::WhiteLight {
            warm: self.white_light.warm,
            cold: self.white_light.cold,
            cells,
        });
    }

    fn handle_outlets_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Up => {
                self.outlets.row = self
                    .outlets
                    .row
                    .checked_sub(1)
                    .unwrap_or(Outlet::ALL.len() - 1);
            }
            KeyCode::Down => {
                self.outlets.row = (self.outlets.row + 1) % Outlet::ALL.len();
            }
            KeyCode::Left | KeyCode::Right => {
                self.outlets.action = 1 - self.outlets.action;
            }
            KeyCode::Enter | KeyCode::Char(' ') => self.send_outlet(),
            _ => {}
        }
    }

    fn send_dmx(&mut self) {
        self.request_command(ControlCommand::Dmx {
            group: DmxGroup::ALL[self.lighting.group],
            animation: DmxAnimation::ALL[self.lighting.animation],
        });
    }

    fn send_outlet(&mut self) {
        let outlet = Outlet::ALL[self.outlets.row];
        let on = self.outlets.action == 0;
        self.request_command(ControlCommand::Outlet { outlet, on });
    }

    fn handle_alerts_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Up => {
                self.alerts.focus = self.alerts.focus.checked_sub(1).unwrap_or(5);
            }
            KeyCode::Down => {
                self.alerts.focus = (self.alerts.focus + 1) % 6;
            }
            KeyCode::Enter => self.send_alert(),
            _ => {}
        }
    }

    fn send_alert(&mut self) {
        let command = match self.alerts.focus {
            0 => ControlCommand::Radiation {
                target: RadiationTarget::Make,
            },
            1 => ControlCommand::Radiation {
                target: RadiationTarget::Hack,
            },
            2 => ControlCommand::Sob {
                sound: SobSound::Hackbuzzer,
            },
            3 => ControlCommand::Sob {
                sound: SobSound::Dingdong,
            },
            4 => ControlCommand::Sob {
                sound: SobSound::Chewbacca,
            },
            _ => ControlCommand::Sob {
                sound: SobSound::NootNoot,
            },
        };
        self.request_command(command);
    }

    fn handle_system_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Up | KeyCode::Left => self.system.focus = 0,
            KeyCode::Down | KeyCode::Right => self.system.focus = 1,
            KeyCode::Enter => {
                let on = self.system.focus == 0;
                self.request_command(ControlCommand::Telinit { on });
            }
            #[cfg(feature = "self-update")]
            KeyCode::Char('u') => self.check_for_update(),
            _ => {}
        }
    }

    fn handle_smoothie_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Up => {
                self.smoothie.focus = self.smoothie.focus.checked_sub(1).unwrap_or(8);
            }
            KeyCode::Down => {
                self.smoothie.focus = (self.smoothie.focus + 1) % 9;
            }
            KeyCode::Left => match self.smoothie.focus {
                0..=6 => {
                    let index = self.smoothie.focus;
                    self.smoothie.relay_choice[index] = !self.smoothie.relay_choice[index];
                }
                7 => self.smoothie.laser = self.smoothie.laser.saturating_sub(1),
                _ => {}
            },
            KeyCode::Right => match self.smoothie.focus {
                0..=6 => {
                    let index = self.smoothie.focus;
                    self.smoothie.relay_choice[index] = !self.smoothie.relay_choice[index];
                }
                7 => self.smoothie.laser = self.smoothie.laser.saturating_add(1),
                _ => {}
            },
            KeyCode::Home if self.smoothie.focus == 7 => {
                self.smoothie.laser = 0;
            }
            KeyCode::End if self.smoothie.focus == 7 => {
                self.smoothie.laser = 255;
            }
            KeyCode::Enter => self.send_smoothie(),
            KeyCode::Char('z') => self.request_command(ControlCommand::SmoothieLaserZero),
            KeyCode::Char(ch) if ch.is_ascii_digit() && self.smoothie.focus == 7 => {
                self.start_exact_laser(key);
            }
            _ => {}
        }
    }

    fn send_smoothie(&mut self) {
        match self.smoothie.focus {
            0..=6 => {
                let index = self.smoothie.focus;
                let relay = SmoothieRelay::ALL[index];
                let on = self.smoothie.relay_choice[index];
                self.request_command(ControlCommand::SmoothieRelay { relay, on });
            }
            7 => {
                let power = self.smoothie.laser;
                self.request_command(ControlCommand::SmoothieLaser { power });
            }
            _ => self.request_command(ControlCommand::SmoothieLaserZero),
        }
    }

    fn audio_volume_max(&self) -> u8 {
        if self.audio.raise_maximum_volume {
            200
        } else {
            100
        }
    }

    fn toggle_audio_maximum(&mut self) {
        if !self.audio.raise_maximum_volume {
            self.audio.raise_maximum_volume = true;
            self.set_status("Volumes up to 200% can be chosen", StatusKind::Info);
            return;
        }
        // Rooms above the normal limit are lowered together with the limit, as
        // one batch: a single confirmation in safe mode, all or nothing.
        let commands: Vec<_> = AudioRoom::ALL
            .into_iter()
            .filter(|room| self.audio.volumes[room.index()].is_some_and(|volume| volume > 100))
            .map(|room| ControlCommand::AudioVolume { room, percent: 100 })
            .collect();
        if commands.is_empty() {
            self.lower_audio_maximum(Vec::new());
        } else if !self.connection.is_connected() {
            self.lower_audio_maximum(Vec::new());
            self.set_status(
                "Not connected — rooms above 100% were not lowered",
                StatusKind::Error,
            );
        } else if let Some(actions) = self.expand_commands(&commands) {
            if self.safe_mode {
                self.popup = Some(Popup::ConfirmCommand {
                    pending: PendingCommand::AudioMaximumOff { actions },
                    selected: ConfirmChoice::Cancel,
                });
            } else {
                self.lower_audio_maximum(actions);
            }
        }
    }

    /// Switch the raised maximum off and publish the volumes that enforce it.
    fn lower_audio_maximum(&mut self, actions: Vec<Action>) {
        self.audio.raise_maximum_volume = false;
        for volume in self.audio.volumes.iter_mut().chain(&mut self.audio.chosen) {
            *volume = volume.map(|volume| volume.min(100));
        }
        #[cfg(feature = "audio-pulse")]
        for volume in &mut self.audio_pulse.soundboard_chosen {
            *volume = volume.map(|volume| volume.min(100));
        }
        self.send_actions(actions);
    }

    pub(super) fn confirm_pending(&mut self, pending: PendingCommand) {
        match pending {
            PendingCommand::Device { actions, .. } => self.send_actions(actions),
            PendingCommand::AudioMaximumOff { actions } => self.lower_audio_maximum(actions),
            PendingCommand::Heizung(request) => self.send_heizung(request),
            PendingCommand::Pizzamat(request) => self.send_pizzamat(request),
            PendingCommand::Music(request) => self.send_music(request),
            PendingCommand::Soundboard(request) => self.send_soundboard(request),
            #[cfg(feature = "audio-pulse")]
            PendingCommand::AudioConnect { target, command } => {
                self.send_audio_connect(target, command);
            }
            #[cfg(feature = "audio-pulse")]
            PendingCommand::AudioTunnelCleanup { .. } => self.send_audio_cleanup(),
            #[cfg(feature = "audio-pulse")]
            PendingCommand::AudioSoundboardVolume {
                room,
                percent,
                raise_maximum,
                command,
                actions,
            } => self.send_soundboard_volume(room, percent, raise_maximum, command, actions),
            #[cfg(feature = "strichliste")]
            PendingCommand::Strichliste(request) => self.send_strichliste(request),
            #[cfg(feature = "user")]
            PendingCommand::Presence(request) => self.send_presence(request),
        }
    }

    /// Move a volume slider. Nothing is sent: the choice starts from what the
    /// room plays at, or from 100% while that is not known.
    fn adjust_audio_volume(&mut self, room: usize, up: bool) {
        let current = self.audio.chosen[room]
            .or(self.audio.volumes[room])
            .unwrap_or(100);
        self.audio.chosen[room] = Some(if up {
            current.saturating_add(1).min(self.audio_volume_max())
        } else {
            current.saturating_sub(1)
        });
    }

    fn request_audio_detach(&mut self, rooms: &[AudioRoom], detached: bool) {
        let commands: Vec<_> = rooms
            .iter()
            .map(|room| ControlCommand::AudioDetach {
                room: *room,
                detached,
            })
            .collect();
        match commands.as_slice() {
            [command] => self.request_command(command.clone()),
            _ => self.request_commands(
                format!(
                    "audio {} all rooms",
                    if detached { "detach" } else { "attach" }
                ),
                &commands,
            ),
        }
    }

    /// Left and Right choose a card; every other key acts on that card.
    fn handle_audio_key(&mut self, key: KeyEvent) {
        let cards = AudioState::CARDS;
        match key.code {
            KeyCode::Left => self.audio.selected = (self.audio.selected + cards - 1) % cards,
            KeyCode::Right => self.audio.selected = (self.audio.selected + 1) % cards,
            KeyCode::Char('A' | 'D') => {
                self.request_audio_detach(&AudioRoom::ALL, key.code == KeyCode::Char('D'));
            }
            KeyCode::Char('M') => self.toggle_audio_maximum(),
            #[cfg(feature = "audio-pulse")]
            KeyCode::Char('p') => {
                if let Some(place) = subraumctl_audio::Place::ALL.get(self.audio.selected) {
                    self.toggle_audio_tunnel(*place);
                }
            }
            _ => match self.audio.room() {
                Some(room) => self.handle_audio_room_key(key, room),
                None => self.handle_audio_all_rooms_key(key),
            },
        }
    }

    fn handle_audio_room_key(&mut self, key: KeyEvent, room: AudioRoom) {
        let index = room.index();
        match key.code {
            KeyCode::Up | KeyCode::Char('+' | '=') => self.adjust_audio_volume(index, true),
            KeyCode::Down | KeyCode::Char('-') => self.adjust_audio_volume(index, false),
            KeyCode::Home => self.audio.chosen[index] = Some(0),
            KeyCode::End => self.audio.chosen[index] = Some(self.audio_volume_max()),
            KeyCode::Enter | KeyCode::Char(' ') => self.send_audio_volumes(room),
            #[cfg(feature = "audio-pulse")]
            KeyCode::Char(',' | '<') => self.adjust_soundboard_volume(room, false),
            #[cfg(feature = "audio-pulse")]
            KeyCode::Char('.' | '>') => self.adjust_soundboard_volume(room, true),
            #[cfg(not(feature = "audio-pulse"))]
            KeyCode::Char(',' | '<' | '.' | '>') => self.set_status(
                "This build cannot set the soundboard volume (--features desktop)",
                StatusKind::Info,
            ),
            KeyCode::Char('m') => {
                // An unknown state is treated as unmuted, so the first press
                // mutes.
                let muted = !self.audio.muted[index].unwrap_or(false);
                self.request_command(ControlCommand::AudioMute { room, muted });
            }
            KeyCode::Char('a' | 'd') => {
                self.request_audio_detach(&[room], key.code == KeyCode::Char('d'));
            }
            KeyCode::Char(ch) if ch.is_ascii_digit() => {
                let mut input = Input::default();
                input.handle_event(&Event::Key(key));
                self.text_input = Some(TextInputState {
                    mode: TextInputMode::ExactAudioVolume { room: index, input },
                });
            }
            _ => {}
        }
    }

    /// Enter: send what was chosen for the room. The music volume goes over
    /// MQTT, the soundboard volume (audio-pulse builds) through pactl.
    fn send_audio_volumes(&mut self, room: AudioRoom) {
        let music = self.audio.chosen[room.index()];
        #[cfg(feature = "audio-pulse")]
        if let Some(percent) = self.audio_pulse.soundboard_chosen[room.index()] {
            self.request_soundboard_volume(room, music, percent);
            return;
        }
        match music {
            Some(percent) => self.request_command(ControlCommand::AudioVolume { room, percent }),
            None => self.set_status("Choose a volume first (↑ ↓ or digits)", StatusKind::Info),
        }
    }

    /// The card for all rooms: EDI has no volume or mute command for them.
    fn handle_audio_all_rooms_key(&mut self, key: KeyEvent) {
        let room_key = match key.code {
            KeyCode::Up | KeyCode::Down | KeyCode::Home | KeyCode::End | KeyCode::Enter => true,
            KeyCode::Char(ch) => "+=- mad,.<>".contains(ch) || ch.is_ascii_digit(),
            _ => false,
        };
        if room_key {
            self.set_status(
                "No volume or mute for all rooms at once: select a room with ← → \
                 (A/D attach/detach all rooms)",
                StatusKind::Info,
            );
        }
    }

    fn handle_theme_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Up => {
                self.theme_view.focus = self
                    .theme_view
                    .focus
                    .checked_sub(1)
                    .unwrap_or(ThemeRole::ALL.len() - 1);
            }
            KeyCode::Down => {
                self.theme_view.focus = (self.theme_view.focus + 1) % ThemeRole::ALL.len();
            }
            KeyCode::Enter => {
                let role = ThemeRole::ALL[self.theme_view.focus];
                let current = self.theme.get(role);
                let default = Theme::preset(self.theme_preset).get(role);
                self.popup = Some(Popup::ColorPicker {
                    picker: ColorPicker::new(role, current, default),
                });
            }
            KeyCode::Char('x') => {
                let role = ThemeRole::ALL[self.theme_view.focus];
                self.theme.reset_role(role, self.theme_preset);
                self.set_status(format!("{} reset", role.title()), StatusKind::Info);
            }
            KeyCode::Char('X') => {
                self.popup = Some(Popup::ThemeReset {
                    selected: ConfirmChoice::Cancel,
                });
            }
            KeyCode::Char('s') => self.save_theme(),
            _ => {}
        }
    }

    fn save_theme(&mut self) {
        let Some(path) = self.options.theme_file.clone() else {
            self.set_status(
                "Theme not saved: neither XDG_CONFIG_HOME nor HOME is set",
                StatusKind::Error,
            );
            return;
        };
        match crate::theme_file::save(&path, self.theme_preset, &self.theme) {
            Ok(()) => self.set_status(
                format!("Theme saved to {}", path.display()),
                StatusKind::Success,
            ),
            Err(error) => self.set_status(
                format!("Theme not saved to {}: {error}", path.display()),
                StatusKind::Error,
            ),
        }
    }

    fn start_search(&mut self) {
        if matches!(self.section, Section::Lighting | Section::WhiteLight) {
            self.text_input = Some(TextInputState {
                mode: TextInputMode::Search {
                    section: self.section,
                    input: Input::default(),
                },
            });
        }
    }

    fn start_exact_warm(&mut self, key: KeyEvent) {
        let mut input = Input::default();
        input.handle_event(&Event::Key(key));
        self.text_input = Some(TextInputState {
            mode: TextInputMode::ExactWarm { input },
        });
    }

    fn start_exact_cold(&mut self, key: KeyEvent) {
        let mut input = Input::default();
        input.handle_event(&Event::Key(key));
        self.text_input = Some(TextInputState {
            mode: TextInputMode::ExactCold { input },
        });
    }

    fn start_exact_laser(&mut self, key: KeyEvent) {
        let mut input = Input::default();
        input.handle_event(&Event::Key(key));
        self.text_input = Some(TextInputState {
            mode: TextInputMode::ExactLaser { input },
        });
    }

    fn apply_search_filter(&mut self, section: Section, value: &str) {
        match section {
            Section::Lighting => {
                self.lighting.filter = value.to_string();
                self.ensure_lighting_focus();
            }
            Section::WhiteLight => {
                self.white_light.filter = value.to_string();
                self.ensure_white_light_focus();
            }
            _ => {}
        }
    }

    fn clear_filter(&mut self, section: Section) {
        match section {
            Section::Lighting => {
                self.lighting.filter.clear();
                self.ensure_lighting_focus();
            }
            Section::WhiteLight => {
                self.white_light.filter.clear();
                self.ensure_white_light_focus();
            }
            _ => {}
        }
    }

    fn ensure_lighting_focus(&mut self) {
        let visible = self.visible_lighting_groups();
        if visible.is_empty() {
            self.lighting.group = 0;
        } else if !visible.contains(&self.lighting.group) {
            self.lighting.group = visible[0];
        }
    }

    fn ensure_white_light_focus(&mut self) {
        if self.white_light.focus < 3 {
            return;
        }
        let index = self.white_light.focus - 3;
        if !self.visible_white_light_cells().contains(&index) {
            self.white_light.focus = 2;
        }
    }

    pub fn visible_lighting_groups(&self) -> Vec<usize> {
        let needle = self.lighting.filter.to_ascii_lowercase();
        DmxGroup::ALL
            .iter()
            .enumerate()
            .filter(|(_, group)| needle.is_empty() || group.as_str().contains(needle.as_str()))
            .map(|(index, _)| index)
            .collect()
    }

    pub fn visible_white_light_cells(&self) -> Vec<usize> {
        let needle = self.white_light.filter.to_ascii_lowercase();
        white_light::CELLS
            .iter()
            .enumerate()
            .filter(|(_, cell)| {
                needle.is_empty()
                    || cell.id.to_ascii_lowercase().contains(needle.as_str())
                    || cell.group.label().contains(needle.as_str())
            })
            .map(|(index, _)| index)
            .collect()
    }

    fn white_light_focus_items(&self) -> Vec<usize> {
        let mut items = vec![0, 1, 2];
        items.extend(
            self.visible_white_light_cells()
                .into_iter()
                .map(|index| 3 + index),
        );
        items
    }

    fn toggle_log(&mut self) {
        self.show_log = !self.show_log;
        if !self.show_log && self.zone == FocusZone::AppLog {
            self.zone = FocusZone::Content;
        }
    }

    fn cycle_zone(&mut self, forward: bool) {
        let mut zones = vec![FocusZone::Sidebar, FocusZone::Content, FocusZone::Traffic];
        if self.show_log {
            zones.push(FocusZone::AppLog);
        }
        let current = zones
            .iter()
            .position(|zone| *zone == self.zone)
            .unwrap_or(1);
        let next = if forward {
            (current + 1) % zones.len()
        } else {
            (current + zones.len() - 1) % zones.len()
        };
        self.zone = zones[next];
    }

    fn change_section(&mut self, section: Section) {
        #[cfg(feature = "strichliste")]
        if section != self.section {
            self.strichliste.form = None;
        }
        #[cfg(feature = "user")]
        if section != self.section {
            self.presence.eta = None;
        }
        self.section = section;
        self.text_input = None;
        self.traffic_selected = None;
        match section {
            Section::Lighting => self.ensure_lighting_focus(),
            Section::WhiteLight => self.ensure_white_light_focus(),
            _ => {}
        }
        self.maybe_refresh_heizung();
        self.maybe_refresh_climate();
        self.maybe_refresh_power();
        self.maybe_refresh_music();
        #[cfg(feature = "audio-pulse")]
        self.maybe_watch_audio();
        #[cfg(feature = "strichliste")]
        self.maybe_refresh_strichliste();
        #[cfg(feature = "user")]
        self.maybe_refresh_presence();
    }

    /// Without pactl read-back the Audio tab only sends.
    #[cfg(not(feature = "audio-pulse"))]
    fn refresh_audio(&mut self) {
        self.set_status("Nothing to refresh in Audio", StatusKind::Info);
    }

    fn go_back(&mut self) {
        if self.section != Section::Overview {
            self.change_section(Section::Overview);
        } else {
            self.popup = Some(Popup::Quit {
                selected: ConfirmChoice::Cancel,
            });
        }
    }

    fn escape(&mut self) {
        let filter_active = match self.section {
            Section::Lighting => !self.lighting.filter.is_empty(),
            Section::WhiteLight => !self.white_light.filter.is_empty(),
            _ => false,
        };
        if self.section == Section::Audio && self.discard_audio_choice() {
            self.set_status("Unsent volume discarded", StatusKind::Info);
        } else if filter_active {
            self.clear_filter(self.section);
        } else if self.section != Section::Overview {
            self.change_section(Section::Overview);
        }
    }

    /// Drop what was chosen and not sent for the selected room; `false` when
    /// there was nothing.
    fn discard_audio_choice(&mut self) -> bool {
        let Some(room) = self.audio.room() else {
            return false;
        };
        let music = self.audio.chosen[room.index()].take();
        #[cfg(feature = "audio-pulse")]
        let soundboard = self.audio_pulse.soundboard_chosen[room.index()].take();
        #[cfg(not(feature = "audio-pulse"))]
        let soundboard: Option<u8> = None;
        music.is_some() || soundboard.is_some()
    }

    fn toggle_safe_mode(&mut self) {
        if self.safe_mode {
            self.popup = Some(Popup::SafeModeOff {
                selected: ConfirmChoice::Cancel,
            });
        } else {
            self.safe_mode = true;
            self.set_status("Safe mode enabled", StatusKind::Info);
        }
    }

    /// The action a user most likely wants in the current state.
    fn default_connection_action(&self) -> usize {
        match self.connection {
            ConnectionState::Disconnected => 0,
            ConnectionState::Connected { .. } => 1,
            ConnectionState::Connecting { .. } | ConnectionState::Reconnecting { .. } => 2,
        }
    }

    fn run_connection_action(&mut self, action: ConnectionAction) {
        self.cancel_deferred_connect();
        match action {
            ConnectionAction::Connect => self.request_connect(),
            ConnectionAction::Disconnect => self.request_disconnect(),
            ConnectionAction::Reconnect => self.request_reconnect(),
        }
        // The computer may have changed networks since the last check.
        if action != ConnectionAction::Disconnect {
            self.check_network(false);
        }
    }

    /// `r`: re-read whatever the current tab shows. Tabs that only mirror
    /// pushed MQTT state or hold no remote state say so instead.
    fn refresh_section(&mut self) {
        if self.section == Section::System && self.check_network(true) {
            return;
        }
        match self.section {
            Section::WhiteLight => {
                if self.options.dry_run {
                    self.set_status("Dry-run: white-light state not requested", StatusKind::Info);
                } else if self.connection.is_connected() {
                    self.request_white_light_state();
                    self.set_status("White-light state requested", StatusKind::Info);
                } else {
                    self.set_status("Not connected — nothing refreshed", StatusKind::Error);
                }
            }
            Section::Heizung => self.refresh_heizung(),
            Section::Climate => self.refresh_climate_view(),
            Section::Power => self.refresh_power_view(),
            Section::Music => self.refresh_music(),
            Section::Pizzamat => self.refresh_pizzamat(),
            Section::Soundboard => self.refresh_soundboard(),
            Section::Audio => self.refresh_audio(),
            #[cfg(feature = "strichliste")]
            Section::Strichliste => self.refresh_strichliste(),
            #[cfg(feature = "user")]
            Section::Presence => self.refresh_presence(),
            #[cfg(feature = "config")]
            Section::Settings => self.refresh_settings(),
            Section::Overview
            | Section::Lighting
            | Section::Outlets
            | Section::Alerts
            | Section::System
            | Section::Smoothie
            | Section::Theme => self.set_status(
                format!("Nothing to refresh in {}", self.section.title()),
                StatusKind::Info,
            ),
        }
    }

    fn request_connect(&mut self) {
        if self.mqtt_tx.send(MqttCommand::Connect).is_err() {
            self.set_status("MQTT supervisor is not running", StatusKind::Error);
            return;
        }
        self.connection = ConnectionState::Connecting { attempt: 0 };
        self.set_status("Connecting…", StatusKind::Info);
    }

    fn request_disconnect(&mut self) {
        if self.mqtt_tx.send(MqttCommand::Disconnect).is_err() {
            self.set_status("MQTT supervisor is not running", StatusKind::Error);
            return;
        }
        self.connection = ConnectionState::Disconnected;
        self.set_status("Disconnected", StatusKind::Info);
    }

    fn request_reconnect(&mut self) {
        if self.mqtt_tx.send(MqttCommand::Reconnect).is_err() {
            self.set_status("MQTT supervisor is not running", StatusKind::Error);
            return;
        }
        self.connection = ConnectionState::Connecting { attempt: 0 };
        self.set_status("Reconnecting…", StatusKind::Info);
    }

    fn request_command(&mut self, command: ControlCommand) {
        let description = command.description();
        self.request_commands(description, &[command]);
    }

    pub(super) fn expand_commands(&mut self, commands: &[ControlCommand]) -> Option<Vec<Action>> {
        let mut actions = Vec::new();
        for command in commands {
            match command.expand(&self.options.smoothie_url, &self.options.user) {
                Ok(expanded) => actions.extend(expanded),
                Err(err) => {
                    self.set_status(format!("Error: {err}"), StatusKind::Error);
                    return None;
                }
            }
        }
        Some(actions)
    }

    /// Request several commands as one batch: in safe mode they share a single
    /// confirmation and are all sent on confirm, or none on cancel.
    fn request_commands(&mut self, description: String, commands: &[ControlCommand]) {
        let Some(actions) = self.expand_commands(commands) else {
            return;
        };

        let has_mqtt = actions
            .iter()
            .any(|action| action.transport() == Transport::Mqtt);
        if has_mqtt && !self.connection.is_connected() {
            self.set_status("Not connected — command not sent", StatusKind::Error);
            for action in actions
                .iter()
                .filter(|action| action.transport() == Transport::Mqtt)
            {
                self.traffic.push(TrafficEntry::error(
                    action.target(),
                    action.payload(),
                    "not connected",
                    sections_for_action(action),
                ));
            }
            return;
        }

        if self.safe_mode {
            self.popup = Some(Popup::ConfirmCommand {
                pending: PendingCommand::Device {
                    description,
                    actions,
                    destructive: commands.iter().any(ControlCommand::destructive),
                },
                selected: ConfirmChoice::Cancel,
            });
            return;
        }

        self.send_actions(actions);
    }

    /// Record what an audio command set. Called once the broker accepted the
    /// publish (or, in dry-run, when it would have been sent).
    fn apply_audio_state(&mut self, topic: &str, payload: &str) {
        let is_audio_topic = matches!(
            topic,
            TOPIC_AUDIO_MUTE
                | TOPIC_AUDIO_UNMUTE
                | TOPIC_AUDIO_DETACH
                | TOPIC_AUDIO_ATTACH
                | TOPIC_AUDIO_VOLUME
        );
        if !is_audio_topic {
            return;
        }
        let Ok(value) = serde_json::from_str::<serde_json::Value>(payload) else {
            return;
        };
        let Some(args) = value.get("args").and_then(serde_json::Value::as_str) else {
            return;
        };
        let Some(room_name) = args.split_whitespace().next() else {
            return;
        };
        let Some(room) = AudioRoom::ALL
            .into_iter()
            .find(|room| room.as_str() == room_name)
        else {
            return;
        };
        let index = room.index();
        match topic {
            TOPIC_AUDIO_MUTE => self.audio.muted[index] = Some(true),
            TOPIC_AUDIO_UNMUTE => self.audio.muted[index] = Some(false),
            TOPIC_AUDIO_DETACH => self.audio.detached[index] = Some(true),
            TOPIC_AUDIO_ATTACH => self.audio.detached[index] = Some(false),
            TOPIC_AUDIO_VOLUME => {
                if let Some(percent) = args
                    .split_whitespace()
                    .nth(1)
                    .and_then(|value| value.strip_suffix('%'))
                    .and_then(|value| value.parse::<u8>().ok())
                    .filter(|value| *value <= 200)
                {
                    self.audio.volumes[index] = Some(if self.audio.raise_maximum_volume {
                        percent
                    } else {
                        percent.min(100)
                    });
                    // The choice was sent; a different one made meanwhile stays.
                    if self.audio.chosen[index] == Some(percent) {
                        self.audio.chosen[index] = None;
                    }
                }
            }
            _ => {}
        }
    }

    pub(super) fn send_actions(&mut self, actions: Vec<Action>) {
        if actions.is_empty() {
            return;
        }
        let count = actions.len();
        if self.options.dry_run {
            for action in &actions {
                if let Action::Publish { topic, payload, .. } = action {
                    self.apply_audio_state(topic, payload);
                }
                self.traffic.push(TrafficEntry::from_action(
                    action,
                    TrafficDirection::Dry,
                    None,
                ));
            }
            self.set_status(format!("Dry-run: {count} action(s)"), StatusKind::Info);
            return;
        }

        for action in actions {
            match action {
                Action::Publish {
                    topic,
                    payload,
                    retain,
                } => {
                    if self
                        .mqtt_tx
                        .send(MqttCommand::Publish {
                            topic,
                            payload,
                            retain,
                        })
                        .is_err()
                    {
                        self.set_status("MQTT supervisor stopped", StatusKind::Error);
                    }
                }
                Action::Http { url, body } => {
                    let description = body.trim_end().to_string();
                    if self
                        .http_tx
                        .send(HttpCommand {
                            url,
                            body,
                            description,
                        })
                        .is_err()
                    {
                        self.set_status("HTTP worker stopped", StatusKind::Error);
                    }
                }
            }
        }
        self.set_status(format!("Sent {count} command(s)"), StatusKind::Info);
    }

    pub fn handle_mqtt_event(&mut self, event: MqttEvent) {
        match event {
            MqttEvent::Connecting { attempt } => {
                self.connection = ConnectionState::Connecting { attempt };
                self.set_status(format!("Connecting (attempt {attempt})"), StatusKind::Info);
            }
            MqttEvent::Connected { generation } => {
                self.mqtt_generation = generation;
                self.connection = ConnectionState::Connected {
                    since: Instant::now(),
                };
                self.set_status("Connected", StatusKind::Success);
                tracing::info!("mqtt connected (generation {generation})");
                self.request_white_light_state();
            }
            MqttEvent::ConnectionLost { generation, reason } => {
                if generation == self.mqtt_generation {
                    self.connection = ConnectionState::Disconnected;
                    self.set_status(format!("Connection lost: {reason}"), StatusKind::Error);
                }
            }
            MqttEvent::Disconnected { reason } => {
                self.connection = ConnectionState::Disconnected;
                self.set_status(format!("Disconnected: {reason}"), StatusKind::Info);
            }
            MqttEvent::ConnectFailed { attempt, reason } => {
                self.connection = ConnectionState::Disconnected;
                self.set_status(
                    format!("Connect attempt {attempt} failed: {reason}"),
                    StatusKind::Error,
                );
            }
            MqttEvent::Reconnecting { attempt, delay } => {
                self.connection = ConnectionState::Reconnecting {
                    attempt,
                    retry_at: Instant::now() + delay,
                };
                self.set_status(
                    format!(
                        "Reconnecting in {} (attempt {attempt})",
                        display::duration(delay.as_secs())
                    ),
                    StatusKind::Info,
                );
            }
            MqttEvent::Message {
                generation,
                topic,
                payload,
            } => {
                if generation == self.mqtt_generation {
                    self.handle_message(&topic, &payload);
                }
            }
            MqttEvent::Published {
                topic,
                payload,
                retain,
            } => {
                self.traffic
                    .push(TrafficEntry::published(&topic, &payload, retain));
                if topic == crate::action::TOPIC_OUTLET {
                    if let Some((index, on)) = outlet_from_payload(&payload) {
                        self.outlets.last_sent[index] = Some(on);
                    }
                }
                self.apply_audio_state(&topic, &payload);
                if let Some(id) = topic.strip_prefix(TOPIC_WHITE_LIGHT_REQUEST_PREFIX) {
                    if let (Some(index), Some(levels)) = (
                        white_light::index_of(id),
                        parse_white_light_request(&payload),
                    ) {
                        self.white_light.levels[index] = Some(levels);
                    }
                }
                self.set_status(format!("Published {topic}"), StatusKind::Success);
                tracing::debug!("published {topic}: {payload}");
            }
            MqttEvent::PublishFailed {
                topic,
                payload,
                reason,
            } => {
                self.traffic.push(TrafficEntry::error(
                    &topic,
                    &payload,
                    &reason,
                    crate::traffic::sections_for_topic(&topic),
                ));
                self.set_status(
                    format!("Publish to {topic} failed: {reason}"),
                    StatusKind::Error,
                );
            }
            MqttEvent::PublishRejected {
                topic,
                payload,
                reason,
            } => {
                self.traffic.push(TrafficEntry::error(
                    &topic,
                    &payload,
                    &reason,
                    crate::traffic::sections_for_topic(&topic),
                ));
                self.set_status(
                    format!("Publish to {topic} rejected: {reason}"),
                    StatusKind::Error,
                );
            }
        }
    }

    fn handle_message(&mut self, topic: &str, payload: &str) {
        self.traffic.push(TrafficEntry::received(topic, payload));

        if topic == TOPIC_ALERT_CONDITION {
            self.alert = parse_alert(payload);
        }

        if let Some(id) = topic.strip_prefix(TOPIC_WHITE_LIGHT_STATUS_PREFIX) {
            if let Some(index) = white_light::index_of(id) {
                self.white_light.status[index] = Some(parse_bool(payload));
            }
        }

        if topic == TOPIC_WHITE_LIGHT_STATE {
            if let Some(levels) = parse_white_light_state(payload) {
                if let Some(index) = white_light::index_of(&levels.id) {
                    self.white_light.levels[index] = Some((levels.warm, levels.cold));
                    self.white_light.sync_sliders();
                }
            }
        }

        if topic.starts_with(TOPIC_SMOOTHIE_PREFIX) {
            self.smoothie.status.apply(topic, payload, Instant::now());
        }

        tracing::debug!("mqtt message {topic}: {payload}");
    }

    pub fn handle_http_event(&mut self, event: HttpEvent) {
        let url = self.options.smoothie_url.clone();
        match event.result {
            Ok(()) => {
                self.smoothie.http_error = None;
                self.smoothie.last_http = Some(event.description);
                self.traffic.push(TrafficEntry::http(&url, &event.body));
                self.set_status("Smoothiesaur command sent", StatusKind::Success);
                tracing::info!("smoothiesaur command sent: {}", event.body.trim_end());
            }
            Err(reason) => {
                self.smoothie.http_error = Some(reason.clone());
                self.traffic
                    .push(TrafficEntry::http_error(&url, &event.body, &reason));
                self.set_status(
                    format!("Smoothiesaur command failed: {reason}"),
                    StatusKind::Error,
                );
            }
        }
    }

    /// Whether the screen shows something that moves on every tick, so the
    /// event loop has to draw frames even though no event arrived.
    pub fn needs_animation(&self) -> bool {
        // The header throbber is the only such widget.
        self.connection.is_busy()
    }

    pub fn on_tick(&mut self) {
        self.maybe_refresh_climate();
        self.maybe_refresh_power();
        self.poll_music();
        #[cfg(feature = "strichliste")]
        self.maybe_refresh_strichliste();
        self.throbber.calc_next();
        if self
            .status
            .as_ref()
            .is_some_and(|status| status.at.elapsed() > status.kind.timeout())
        {
            self.status = None;
        }
    }

    pub fn connection_color(&self) -> Color {
        match self.connection {
            ConnectionState::Connected { .. } => self.theme.success,
            ConnectionState::Connecting { .. } | ConnectionState::Reconnecting { .. } => {
                self.theme.warning
            }
            ConnectionState::Disconnected => self.theme.error,
        }
    }

    pub fn alert_color(&self) -> Color {
        if self.alert.dim {
            return self.theme.muted;
        }
        match self.alert.condition {
            AlertCondition::Green => self.theme.success,
            AlertCondition::Blue => Color::Blue,
            AlertCondition::Contact => self.theme.warning,
            AlertCondition::Offworld => self.theme.alert,
            AlertCondition::Intruder | AlertCondition::Red | AlertCondition::SelfDestruct => {
                self.theme.error
            }
            AlertCondition::Biohazard => self.theme.alert,
            AlertCondition::Unknown => self.theme.muted,
        }
    }

    pub fn alert_label(&self) -> &'static str {
        self.alert.condition.label()
    }
}

/// The 0..=255 value a click at `column` selects on a bordered gauge.
#[cfg(feature = "tui-mouse")]
fn gauge_value(gauge: Rect, column: u16) -> u8 {
    let ratio = column.saturating_sub(gauge.x.saturating_add(1)) as f64
        / gauge.width.saturating_sub(2).max(1) as f64;
    (ratio.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn next_in(list: &[usize], current: usize, forward: bool) -> usize {
    if list.is_empty() {
        return current;
    }
    match list.iter().position(|item| *item == current) {
        Some(index) => {
            if forward {
                list[(index + 1) % list.len()]
            } else {
                list[(index + list.len() - 1) % list.len()]
            }
        }
        None => {
            if forward {
                list[0]
            } else {
                list[list.len() - 1]
            }
        }
    }
}

fn adjust_u8(value: u8, delta: i16) -> u8 {
    (value as i16 + delta).clamp(0, 255) as u8
}

fn outlet_from_payload(payload: &str) -> Option<(usize, bool)> {
    let value: serde_json::Value = serde_json::from_str(payload).ok()?;
    let args = value.get("args")?.as_str()?;
    let mut parts = args.split_whitespace();
    let name = parts.next()?;
    let state = parts.next()?;
    let index = Outlet::ALL
        .iter()
        .position(|outlet| outlet.topic_name() == name)?;
    let on = match state {
        "on" => true,
        "off" => false,
        _ => return None,
    };
    Some((index, on))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing;

    fn audio_test_app() -> App {
        let mut app = testing::app(TuiOptions {
            safe_mode: false,
            dry_run: true,
            ..testing::options(TuiView::Audio)
        });
        app.connection = ConnectionState::Connected {
            since: Instant::now(),
        };
        app
    }

    #[test]
    fn audio_state_is_unknown_until_set() {
        let mut app = audio_test_app();
        assert_eq!(app.audio.volumes, [None; 4]);
        assert_eq!(app.audio.muted, [None; 4]);
        assert_eq!(app.audio.detached, [None; 4]);
        assert!(!app.audio.raise_maximum_volume);
        assert!(testing::screen(&mut app, 100, 30).contains("music ?"));

        // Sending an unset volume is refused; moving the slider starts at
        // 100% and sends nothing.
        testing::press(&mut app, KeyCode::Enter);
        assert_eq!(app.traffic.len(), 0);
        testing::press(&mut app, KeyCode::Down);
        assert_eq!(app.audio.chosen[0], Some(99));
        assert_eq!(app.audio.volumes[0], None);
        assert_eq!(app.traffic.len(), 0);
    }

    #[test]
    fn left_and_right_select_the_card_and_the_keys_act_on_it() {
        let mut app = audio_test_app();
        testing::press(&mut app, KeyCode::Left);
        assert_eq!(app.audio.selected, AudioState::CARDS - 1, "wraps around");
        testing::press(&mut app, KeyCode::Right);
        testing::press(&mut app, KeyCode::Right);
        assert_eq!(app.audio.room(), Some(AudioRoom::Make));

        testing::press(&mut app, KeyCode::Char('m'));
        testing::press(&mut app, KeyCode::Up);
        testing::press(&mut app, KeyCode::Char('-'));
        testing::press(&mut app, KeyCode::Char('-'));
        assert_eq!(app.audio.muted, [None, Some(true), None, None]);
        assert_eq!(app.audio.chosen, [None, Some(98), None, None]);
        let entries = app.traffic.filtered(Section::Audio);
        assert_eq!(entries.len(), 1, "moving the slider sends nothing");
        assert_eq!(entries[0].target, crate::action::TOPIC_AUDIO_MUTE);
        assert_eq!(entries[0].payload, r#"{"args":"make","user":"subraumctl"}"#);
        // The second press unmutes.
        testing::press(&mut app, KeyCode::Char('m'));
        assert_eq!(app.audio.muted[1], Some(false));
    }

    #[test]
    fn a_chosen_volume_stays_until_it_is_sent_or_discarded() {
        let mut app = audio_test_app();
        app.audio.volumes[0] = Some(70);
        testing::press(&mut app, KeyCode::Down);
        testing::press(&mut app, KeyCode::Down);
        assert_eq!(
            (app.audio.volumes[0], app.audio.chosen[0]),
            (Some(70), Some(68))
        );
        assert!(testing::screen(&mut app, 120, 40).contains("music 70%→68%"));
        assert!(testing::screen(&mut app, 80, 24).contains("music 70%→68%"));

        // Selecting another room keeps it; Esc discards it before it leaves
        // the tab.
        testing::press(&mut app, KeyCode::Right);
        testing::press(&mut app, KeyCode::Left);
        assert_eq!(app.audio.chosen[0], Some(68));
        testing::press(&mut app, KeyCode::Esc);
        assert_eq!(app.audio.chosen[0], None);
        assert_eq!(app.section, Section::Audio);
        assert_eq!(app.traffic.len(), 0);

        // Enter sends the choice, which is then what the room plays at.
        testing::press(&mut app, KeyCode::Home);
        testing::press(&mut app, KeyCode::Enter);
        assert_eq!((app.audio.volumes[0], app.audio.chosen[0]), (Some(0), None));
        let entries = app.traffic.filtered(Section::Audio);
        assert_eq!(
            entries[0].payload,
            r#"{"args":"hack 0%","user":"subraumctl"}"#
        );
        testing::press(&mut app, KeyCode::Esc);
        assert_eq!(app.section, Section::Overview);
    }

    #[test]
    fn a_cancelled_confirmation_keeps_the_chosen_volume() {
        let mut app = audio_test_app();
        app.safe_mode = true;
        testing::press(&mut app, KeyCode::End);
        testing::press(&mut app, KeyCode::Enter);
        assert!(matches!(app.popup, Some(Popup::ConfirmCommand { .. })));
        testing::press(&mut app, KeyCode::Char('n'));
        assert_eq!(app.audio.chosen[0], Some(100));
        assert_eq!(app.traffic.len(), 0);
    }

    #[cfg(feature = "tui-mouse")]
    #[test]
    fn a_click_selects_the_card_or_the_line_of_a_room() {
        for (width, height) in [(120, 40), (80, 24)] {
            let mut app = audio_test_app();
            let (column, row) = testing::locate(&mut app, width, height, "cook");
            app.handle_mouse(MouseEvent {
                kind: MouseEventKind::Down(MouseButton::Left),
                column,
                row,
                modifiers: KeyModifiers::NONE,
            });
            assert_eq!(app.audio.room(), Some(AudioRoom::Cook), "{width}x{height}");
            assert_eq!(app.traffic.len(), 0);
        }
    }

    #[test]
    fn commands_carry_the_configured_user() {
        let mut app = testing::app(TuiOptions {
            safe_mode: false,
            dry_run: true,
            user: "joni".into(),
            ..testing::options(TuiView::Audio)
        });
        app.audio.selected = AudioRoom::Elab.index();
        testing::press(&mut app, KeyCode::Char('d'));
        let entries = app.traffic.filtered(Section::Audio);
        assert_eq!(entries[0].payload, r#"{"args":"elab","user":"joni"}"#);
    }

    #[test]
    fn audio_attach_and_detach_act_on_the_selected_room() {
        let mut app = audio_test_app();
        // `d` detaches the room instead of disconnecting.
        app.audio.selected = AudioRoom::Elab.index();
        testing::press(&mut app, KeyCode::Char('d'));
        assert_eq!(app.audio.detached[AudioRoom::Elab.index()], Some(true));
        assert!(app.connection.is_connected());
        let entries = app.traffic.filtered(Section::Audio);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].target, crate::action::TOPIC_AUDIO_DETACH);
        assert_eq!(entries[0].payload, r#"{"args":"elab","user":"subraumctl"}"#);

        app.audio.selected = AudioRoom::Hack.index();
        testing::press(&mut app, KeyCode::Char('a'));
        assert_eq!(app.audio.detached[AudioRoom::Hack.index()], Some(false));
        let entries = app.traffic.filtered(Section::Audio);
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[1].target, crate::action::TOPIC_AUDIO_ATTACH);
        assert_eq!(entries[1].payload, r#"{"args":"hack","user":"subraumctl"}"#);
    }

    #[test]
    fn detach_all_is_one_confirmation_and_state_follows_the_publish() {
        let testing::Harness {
            mut app, mut mqtt, ..
        } = testing::harness(testing::options(TuiView::Audio));
        app.connection = ConnectionState::Connected {
            since: Instant::now(),
        };

        testing::press(&mut app, KeyCode::Char('D'));
        let Some(Popup::ConfirmCommand {
            pending: PendingCommand::Device { actions, .. },
            ..
        }) = &app.popup
        else {
            panic!("expected one confirmation for all rooms");
        };
        assert_eq!(actions.len(), AudioRoom::ALL.len());
        assert!(mqtt.try_recv().is_err());

        testing::press(&mut app, KeyCode::Char('y'));
        let mut published = Vec::new();
        while let Ok(MqttCommand::Publish { topic, payload, .. }) = mqtt.try_recv() {
            published.push((topic, payload));
        }
        assert_eq!(published.len(), AudioRoom::ALL.len());
        // Nothing is shown as detached before the broker accepted the publish.
        assert_eq!(app.audio.detached, [None; 4]);
        let (topic, payload) = published.remove(0);
        app.handle_mqtt_event(MqttEvent::Published {
            topic,
            payload,
            retain: false,
        });
        assert_eq!(app.audio.detached, [Some(true), None, None, None]);
    }

    #[test]
    fn audio_exact_volume_applies_and_sends_to_selected_room() {
        let mut app = audio_test_app();
        app.audio.raise_maximum_volume = true;
        app.audio.selected = AudioRoom::Cook.index();

        app.handle_key(KeyEvent::new(KeyCode::Char('1'), KeyModifiers::NONE));
        app.handle_key(KeyEvent::new(KeyCode::Char('5'), KeyModifiers::NONE));
        app.handle_key(KeyEvent::new(KeyCode::Char('0'), KeyModifiers::NONE));
        assert!(matches!(
            app.text_input.as_ref().map(|input| &input.mode),
            Some(TextInputMode::ExactAudioVolume { room: 2, .. })
        ));
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));

        assert_eq!(app.audio.volumes[AudioRoom::Cook.index()], Some(150));
        let entries = app.traffic.filtered(Section::Audio);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].target, crate::action::TOPIC_AUDIO_VOLUME);
        assert_eq!(
            entries[0].payload,
            r#"{"args":"cook 150%","user":"subraumctl"}"#
        );
    }

    #[test]
    fn disabling_raised_maximum_clamps_all_rooms_back_to_100() {
        let mut app = audio_test_app();
        app.audio.raise_maximum_volume = true;
        app.audio.volumes = [Some(150), Some(100), Some(200), None];
        app.audio.chosen[3] = Some(180);

        testing::press(&mut app, KeyCode::Char('M'));

        assert_eq!(app.audio.volumes, [Some(100), Some(100), Some(100), None]);
        assert_eq!(app.audio.chosen[3], Some(100), "an unsent choice is capped");
        assert!(!app.audio.raise_maximum_volume);
        let entries = app.traffic.filtered(Section::Audio);
        assert_eq!(entries.len(), 2);
        assert_eq!(
            entries[0].payload,
            r#"{"args":"hack 100%","user":"subraumctl"}"#
        );
        assert_eq!(
            entries[1].payload,
            r#"{"args":"cook 100%","user":"subraumctl"}"#
        );
    }

    #[test]
    fn lowering_the_maximum_in_safe_mode_is_one_all_or_nothing_confirmation() {
        let mut app = audio_test_app();
        app.safe_mode = true;
        app.audio.raise_maximum_volume = true;
        app.audio.volumes = [Some(150), Some(100), Some(200), None];

        testing::press(&mut app, KeyCode::Char('M'));
        assert!(matches!(
            &app.popup,
            Some(Popup::ConfirmCommand {
                pending: PendingCommand::AudioMaximumOff { actions },
                ..
            }) if actions.len() == 2
        ));
        // Cancel: nothing is sent and nothing changes.
        testing::press(&mut app, KeyCode::Char('n'));
        assert!(app.audio.raise_maximum_volume);
        assert_eq!(app.audio.volumes[0], Some(150));
        assert_eq!(app.traffic.len(), 0);

        testing::press(&mut app, KeyCode::Char('M'));
        testing::press(&mut app, KeyCode::Char('y'));
        assert!(!app.audio.raise_maximum_volume);
        assert_eq!(app.audio.volumes, [Some(100), Some(100), Some(100), None]);
        assert_eq!(app.traffic.filtered(Section::Audio).len(), 2);
    }

    #[test]
    fn audio_volume_stays_at_100_by_default_and_raises_globally_when_enabled() {
        let mut app = audio_test_app();
        let room = AudioRoom::Hack.index();
        app.audio.volumes[room] = Some(99);

        testing::press(&mut app, KeyCode::Up);
        testing::press(&mut app, KeyCode::Up);
        assert_eq!(app.audio.chosen[room], Some(100));
        assert!(!app.audio.raise_maximum_volume);
        assert_eq!(app.traffic.filtered(Section::Audio).len(), 0);

        testing::press(&mut app, KeyCode::Char('M'));
        assert!(app.audio.raise_maximum_volume);
        testing::press(&mut app, KeyCode::Up);
        assert_eq!(app.audio.chosen[room], Some(101));
        testing::press(&mut app, KeyCode::Char('M'));
        assert!(!app.audio.raise_maximum_volume);
        assert_eq!(app.audio.chosen[room], Some(100));

        testing::press(&mut app, KeyCode::Up);
        assert_eq!(app.audio.chosen[room], Some(100));
        assert_eq!(app.traffic.filtered(Section::Audio).len(), 0);
    }

    /// Builds without read-back say so instead of showing a bare `?`.
    #[cfg(not(feature = "audio-pulse"))]
    #[test]
    fn the_tab_says_at_80x24_that_this_build_cannot_read_the_volume() {
        let mut app = audio_test_app();
        app.audio.volumes[0] = Some(65);
        let screen = testing::screen(&mut app, 80, 24);
        for expected in [
            "This build cannot read the volume (--features desktop)",
            "[M] Raise maximum volume to 200%: off",
            "▶ hack",
            "music 65%",
            "[m] mute ?",
            "[a/d] attach ?",
            " room   music    muted attach",
            " elab   ?        ?     ?",
        ] {
            assert!(screen.contains(expected), "{expected:?} is not on screen");
        }
        assert!(!screen.contains("[p]") && !screen.contains(" all  "));
        testing::press(&mut app, KeyCode::Char(','));
        let status = app.status.as_ref().map(|status| status.text.as_str());
        assert!(status.is_some_and(|text| text.contains("cannot set the soundboard")));
        assert_eq!(AudioState::CARDS, 4);
    }

    #[test]
    fn section_bits_are_unique() {
        let mut seen = 0u32;
        for section in Section::ALL {
            assert_eq!(seen & section.bit(), 0);
            seen |= section.bit();
        }
    }

    #[test]
    fn next_in_wraps_and_handles_missing_items() {
        let list = [2, 4, 6];
        assert_eq!(next_in(&list, 2, true), 4);
        assert_eq!(next_in(&list, 6, true), 2);
        assert_eq!(next_in(&list, 2, false), 6);
        assert_eq!(next_in(&list, 5, true), 2);
        assert_eq!(next_in(&[], 3, true), 3);
    }

    fn test_app() -> App {
        testing::app(TuiOptions {
            safe_mode: false,
            dry_run: true,
            ..testing::options(TuiView::Overview)
        })
    }

    #[test]
    fn text_fields_take_q_and_shift_q_until_escape() {
        let mut app = test_app();
        app.section = Section::Lighting;
        testing::press(&mut app, KeyCode::Char('/'));
        testing::press(&mut app, KeyCode::Char('q'));
        app.handle_key(KeyEvent::new(KeyCode::Char('Q'), KeyModifiers::SHIFT));
        assert_eq!(app.lighting.filter, "qQ");
        assert!(!app.should_quit);
        testing::press(&mut app, KeyCode::Esc);
        assert!(app.text_input.is_none());

        // The palette filter inside the color picker popup follows the same rule.
        app.section = Section::Theme;
        testing::press(&mut app, KeyCode::Enter);
        for key in ['p', '/', 'q', 'Q'] {
            testing::press(&mut app, KeyCode::Char(key));
        }
        let Some(Popup::ColorPicker { picker }) = &app.popup else {
            panic!("typing q closed the color picker");
        };
        assert_eq!(picker.palette.as_ref().unwrap().filter.value(), "qQ");
        assert!(!app.should_quit);
        app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
        assert!(app.should_quit);
    }

    /// Draw a 100x40 frame, then send a mouse event at this position.
    #[cfg(feature = "tui-mouse")]
    fn mouse(app: &mut App, kind: MouseEventKind, column: u16, row: u16) {
        testing::render(app, 100, 40);
        app.handle_mouse(MouseEvent {
            kind,
            column,
            row,
            modifiers: KeyModifiers::NONE,
        });
    }

    #[cfg(feature = "tui-mouse")]
    fn click(app: &mut App, column: u16, row: u16) {
        mouse(app, MouseEventKind::Down(MouseButton::Left), column, row);
    }

    /// Position of the first occurrence of `text` in a 100x40 frame.
    #[cfg(feature = "tui-mouse")]
    fn find(app: &mut App, text: &str) -> (u16, u16) {
        testing::locate(app, 100, 40, text)
    }

    #[cfg(feature = "tui-mouse")]
    #[test]
    fn mouse_click_on_sidebar_changes_section() {
        let mut app = test_app();
        click(&mut app, 3, 3);
        assert_eq!(app.section, Section::Lighting);
        assert_eq!(app.zone, FocusZone::Sidebar);
    }

    #[cfg(feature = "tui-mouse")]
    #[test]
    fn overview_click_opens_the_section_under_the_pointer() {
        let mut app = test_app();
        // Skip the sidebar, which lists the same titles further left.
        let (_, row) = find(&mut app, "simple power outlets");
        click(&mut app, 40, row);
        assert_eq!(app.section, Section::Outlets);
    }

    #[cfg(feature = "tui-mouse")]
    #[test]
    fn outlet_mouse_click_can_switch_from_off_back_to_on() {
        let mut app = test_app();
        app.section = Section::Outlets;
        // The header row shows where the action columns are.
        let (on_column, header_row) = find(&mut app, "On    Off");
        let (off_column, row) = (on_column + 6, header_row + 2);

        click(&mut app, off_column, row);
        assert_eq!((app.outlets.row, app.outlets.action), (1, 1));
        click(&mut app, on_column, row);
        assert_eq!(app.outlets.action, 0);
        click(&mut app, off_column, row);
        assert_eq!(app.outlets.action, 1);
    }

    #[cfg(feature = "tui-mouse")]
    #[test]
    fn mouse_click_on_safe_mode_confirm_disables_it() {
        let mut app = test_app();
        app.safe_mode = true;
        app.popup = Some(Popup::SafeModeOff {
            selected: ConfirmChoice::Cancel,
        });
        let (column, row) = find(&mut app, "[ Disable ]");
        click(&mut app, column, row);
        assert!(!app.safe_mode);
        assert!(app.popup.is_none());
    }

    #[cfg(feature = "tui-mouse")]
    #[test]
    fn double_click_on_alert_sends_but_single_click_only_selects() {
        let mut app = test_app();
        app.connection = ConnectionState::Connected {
            since: Instant::now(),
        };
        app.section = Section::Alerts;
        click(&mut app, 30, 7);
        assert_eq!(app.alerts.focus, 0);
        assert!(app.traffic.filtered(Section::Alerts).is_empty());
        click(&mut app, 30, 7);
        assert!(!app.traffic.filtered(Section::Alerts).is_empty());
    }

    #[cfg(feature = "tui-mouse")]
    #[test]
    fn double_click_command_still_requires_safe_mode_confirmation() {
        let mut app = test_app();
        app.connection = ConnectionState::Connected {
            since: Instant::now(),
        };
        app.safe_mode = true;
        app.section = Section::Alerts;
        click(&mut app, 30, 7);
        click(&mut app, 30, 7);
        assert!(matches!(app.popup, Some(Popup::ConfirmCommand { .. })));
    }

    #[cfg(feature = "tui-mouse")]
    #[test]
    fn mouse_drag_adjusts_a_slider() {
        let mut app = test_app();
        app.section = Section::WhiteLight;
        click(&mut app, 30, 2);
        let first = app.white_light.warm;
        mouse(&mut app, MouseEventKind::Drag(MouseButton::Left), 50, 2);
        assert!(app.white_light.warm > first);
    }

    #[test]
    fn white_light_sliders_follow_the_average_of_selected_cells() {
        let mut app = test_app();
        app.handle_message("light/esp/state", "S:A020A63498E7,00,10,0200\r\n");
        app.handle_message("light/esp/state", "S:A020A6349898,40,31,0200\r\n");
        assert_eq!((app.white_light.warm, app.white_light.cold), (0, 0));

        app.white_light.selected[0] = true;
        app.white_light.selection_changed();
        assert_eq!((app.white_light.warm, app.white_light.cold), (0x10, 0x00));

        app.white_light.selected[1] = true;
        app.white_light.selection_changed();
        assert_eq!((app.white_light.warm, app.white_light.cold), (0x21, 0x20));

        app.handle_message("light/esp/state", "S:A020A6349898,40,51,0200\r\n");
        assert_eq!(app.white_light.warm, 0x31);
    }

    #[test]
    fn manual_slider_changes_are_not_overwritten_by_status_updates() {
        let mut app = test_app();
        app.white_light.selected[0] = true;
        app.white_light.focus = 0;
        app.adjust_white_light(5);
        app.handle_message("light/esp/state", "S:A020A63498E7,00,80,0200\r\n");
        assert_eq!(app.white_light.warm, 5);

        app.white_light.selection_changed();
        assert_eq!(app.white_light.warm, 0x80);
    }

    #[test]
    fn published_white_light_requests_update_the_known_levels() {
        let mut app = test_app();
        app.handle_mqtt_event(MqttEvent::Published {
            topic: "light/esp/request/LM3_A020A63498E7".to_string(),
            payload: "w 12 c 34 ".to_string(),
            retain: false,
        });
        assert_eq!(app.white_light.levels[0], Some((12, 34)));
    }

    #[test]
    fn connection_menu_owns_the_connection_keys_and_r_refreshes_or_hints() {
        let testing::Harness {
            mut app, mut mqtt, ..
        } = testing::harness(testing::options(TuiView::Overview));
        for key in ['c', 'd', 'r'] {
            testing::press(&mut app, KeyCode::Char(key));
        }
        assert!(mqtt.try_recv().is_err());
        let status = app.status.as_ref().unwrap().text.to_lowercase();
        assert!(status.contains("nothing to refresh"), "{status}");

        testing::press(&mut app, KeyCode::Char('C'));
        let screen = testing::screen(&mut app, 80, 24);
        assert!(screen.contains("MQTT connection") && screen.contains("tcp://unused:1883"));
        // Disconnected: Connect is preselected.
        testing::press(&mut app, KeyCode::Enter);
        assert!(matches!(mqtt.try_recv().unwrap(), MqttCommand::Connect));
        assert!(app.popup.is_none());
    }

    #[test]
    fn statuses_are_sentences_and_errors_expire_later_than_successes() {
        let mut app = test_app();
        app.set_status("connection refused.", StatusKind::Error);
        assert_eq!(app.status.as_ref().unwrap().text, "Connection refused");
        app.set_status("Waiting…", StatusKind::Info);
        assert_eq!(app.status.as_ref().unwrap().text, "Waiting…");

        for (kind, seconds, shown) in [
            (StatusKind::Success, 13, false),
            (StatusKind::Error, 13, true),
            (StatusKind::Error, 31, false),
        ] {
            app.set_status("x", kind);
            app.status.as_mut().unwrap().at = Instant::now() - Duration::from_secs(seconds);
            app.on_tick();
            assert_eq!(app.status.is_some(), shown, "{kind:?} after {seconds}s");
        }
    }

    #[test]
    fn confirmation_popups_share_keys_and_outcomes() {
        let open: [fn(&mut App); 3] = [
            |app| app.go_back(),
            |app| app.toggle_safe_mode(),
            |app| app.handle_theme_key(KeyEvent::from(KeyCode::Char('X'))),
        ];
        for open in open {
            // Cancel is preselected: Enter, n, q and Esc all cancel.
            for cancel in [
                KeyCode::Enter,
                KeyCode::Char('n'),
                KeyCode::Char('q'),
                KeyCode::Esc,
            ] {
                let mut app = test_app();
                app.safe_mode = true;
                open(&mut app);
                assert!(app.popup.as_ref().unwrap().confirm_choice().is_some());
                testing::press(&mut app, cancel);
                assert!(app.popup.is_none() && !app.should_quit && app.safe_mode);
                assert!(
                    app.status.as_ref().unwrap().text.contains("ancel")
                        || app.status.as_ref().unwrap().text.contains("remains")
                );
            }
        }
        // Tab moves to the confirm button, Enter activates it; y confirms directly.
        for keys in [&[KeyCode::Tab, KeyCode::Enter][..], &[KeyCode::Char('y')]] {
            let mut app = test_app();
            app.safe_mode = true;
            app.toggle_safe_mode();
            for key in keys {
                testing::press(&mut app, *key);
            }
            assert!(app.popup.is_none() && !app.safe_mode);
        }
    }

    #[test]
    fn help_cannot_be_scrolled_past_its_end() {
        let mut app = test_app();
        testing::press(&mut app, KeyCode::Char('?'));
        testing::render(&mut app, 80, 24);
        let end = app.help_max_scroll.get();
        assert!(end > 0 && end < u16::MAX);
        for _ in 0..100 {
            testing::press(&mut app, KeyCode::PageDown);
        }
        assert!(matches!(app.popup, Some(Popup::Help { scroll }) if scroll == end));
        // One step back is visible immediately.
        testing::press(&mut app, KeyCode::Up);
        assert!(matches!(app.popup, Some(Popup::Help { scroll }) if scroll == end - 1));
        // The end of the help text is on screen at the end, and only there.
        let help = crate::keymap::help_text();
        let last_word = help.split_whitespace().last().unwrap();
        testing::press(&mut app, KeyCode::End);
        assert!(testing::screen(&mut app, 80, 24).contains(last_word));
        testing::press(&mut app, KeyCode::Home);
        assert!(!testing::screen(&mut app, 80, 24).contains(last_word));
    }

    #[test]
    fn a_too_small_terminal_ignores_everything_but_quit() {
        let mut app = test_app();
        app.section = Section::Lighting;
        assert!(testing::screen(&mut app, 79, 24).contains("terminal too small"));
        for key in [
            KeyCode::Char('q'),
            KeyCode::Char(']'),
            KeyCode::Enter,
            KeyCode::Char('?'),
        ] {
            testing::press(&mut app, key);
        }
        assert_eq!(app.section, Section::Lighting);
        assert!(app.popup.is_none() && !app.should_quit);

        // Large enough again: keys work.
        testing::render(&mut app, 80, 24);
        testing::press(&mut app, KeyCode::Char(']'));
        assert_eq!(app.section, Section::WhiteLight);

        testing::render(&mut app, 80, 23);
        testing::press(&mut app, KeyCode::Char('Q'));
        assert!(app.should_quit);
    }

    #[test]
    fn connection_labels_include_the_backoff() {
        let now = Instant::now();
        let state = ConnectionState::Reconnecting {
            attempt: 2,
            retry_at: now + Duration::from_secs(4),
        };
        assert!(state.label(now).contains('4'));
        assert!(ConnectionState::Connected { since: now }.is_connected());
        assert!(ConnectionState::Connecting { attempt: 1 }.is_busy());
    }
}
