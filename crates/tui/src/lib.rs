//! Interactive TUI entry point and terminal lifecycle.

mod app;
#[cfg(feature = "audio-pulse")]
mod audio;
mod climate;
mod display;
mod events;
mod graphs;
mod heizung;
mod hits;
mod keymap;
mod logging;
mod music;
mod network;
mod pizzamat;
mod power;
#[cfg(feature = "user")]
mod presence;
#[cfg(test)]
mod render_tests;
mod restart;
mod safe_mode;
#[cfg(feature = "config")]
mod settings;
mod soundboard;
#[cfg(feature = "strichliste")]
mod strichliste;
#[cfg(all(test, feature = "strichliste"))]
#[path = "../../../tests/common/strichliste.rs"]
// Shared with the integration tests; not every helper is used everywhere.
#[allow(dead_code)]
mod strichliste_fixture;
#[cfg(test)]
mod testing;
mod theme;
mod traffic;
mod ui;
#[cfg(feature = "self-update")]
mod update;
mod views;

// The parts this package builds on, under the short names used throughout.
// Parts that share a name with a module here are used by their package name.
use subraumctl_cli as cli;
use subraumctl_history as history;
use subraumctl_influx as influx;
use subraumctl_mqtt::{self as mqtt, action, decode, white_light};
use subraumctl_smoothiesaur as smoothiesaur;
use subraumctl_theme::{color, theme_file};

use std::io;
use std::time::Duration;

use crossterm::cursor::{Hide, Show};
#[cfg(feature = "tui-mouse")]
use crossterm::event::Event;
#[cfg(feature = "tui-mouse")]
use crossterm::event::{DisableMouseCapture, EnableMouseCapture};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use eyre::Result;
use ratatui::Terminal;
use ratatui::backend::{Backend, CrosstermBackend};
use ratatui::layout::Rect;
use tokio::sync::mpsc::{self, UnboundedReceiver};
use tokio::time::{Instant, Interval, MissedTickBehavior, interval};

use crate::cli::TuiView;
use crate::color::{Theme, ThemePreset};
use crate::mqtt::{MqttCommand, MqttEvent, MqttOptions};
use crate::smoothiesaur::{HttpCommand, HttpEvent};

use self::app::App;
#[cfg(feature = "user")]
pub use self::presence::PresenceOptions;
#[cfg(feature = "self-update")]
pub use self::update::Options as UpdateOptions;

pub struct TuiOptions {
    pub mqtt: MqttOptions,
    pub view: TuiView,
    pub connect: bool,
    pub safe_mode: bool,
    pub theme: Theme,
    pub theme_preset: ThemePreset,
    /// Where `s` on the Theme tab saves the theme; `None` without a config
    /// directory.
    pub theme_file: Option<std::path::PathBuf>,
    /// A problem with the saved theme, shown once on start.
    pub theme_notice: Option<String>,
    pub smoothie_url: String,
    /// The name sent as `user` with MQTT commands; the EDI services carry
    /// theirs in their own options.
    pub user: String,
    pub pizzamat: subraumctl_pizzamat::Options,
    pub heizung: subraumctl_heizung::Options,
    pub music: subraumctl_music::Options,
    #[cfg(feature = "audio-pulse")]
    pub audio: subraumctl_audio::Options,
    pub soundboard: subraumctl_soundboard::Options,
    #[cfg(feature = "user")]
    pub presence: PresenceOptions,
    #[cfg(feature = "strichliste")]
    pub strichliste: subraumctl_strichliste::Options,
    pub influx: crate::influx::Options,
    #[cfg(feature = "netdetect")]
    pub network: subraumctl_netdetect::Options,
    #[cfg(feature = "self-update")]
    pub update: UpdateOptions,
    pub graph_minutes: u64,
    pub graph_layout: crate::cli::GraphLayout,
    pub verbose: u8,
    pub dry_run: bool,
    /// The configuration file and every option's value and source, for the
    /// Settings tab.
    #[cfg(feature = "config")]
    pub config: crate::cli::config::Context,
}

pub async fn run(options: TuiOptions) -> Result<()> {
    crate::logging::init_tui(options.verbose)?;
    // Declared before the terminal guard: the tunnels of this run are removed
    // after the screen is back to normal.
    #[cfg(feature = "audio-pulse")]
    let tunnels = audio::TunnelGuard::new(options.audio.clone());
    let mut terminal = TerminalGuard::enter()?;

    let (ui_tx, ui_rx) = mpsc::unbounded_channel::<UiEvent>();
    events::spawn_input_thread(ui_tx);

    let (mqtt_tx, mqtt_rx) = mpsc::unbounded_channel::<MqttCommand>();
    let (mqtt_event_tx, mqtt_event_rx) = mpsc::unbounded_channel::<MqttEvent>();
    let mqtt_options = options.mqtt.clone();
    mqtt::spawn_supervisor(mqtt_options, mqtt_rx, mqtt_event_tx);

    let (http_tx, http_rx) = mpsc::unbounded_channel::<HttpCommand>();
    let (http_event_tx, http_event_rx) = mpsc::unbounded_channel::<HttpEvent>();
    smoothiesaur::spawn_http_worker(http_rx, http_event_tx, Duration::from_secs(5));

    let (pizza_tx, pizza_rx) = mpsc::unbounded_channel();
    let (pizza_event_tx, pizza_event_rx) = mpsc::unbounded_channel();
    pizzamat::spawn_worker(
        options.pizzamat.clone(),
        options.dry_run,
        pizza_rx,
        pizza_event_tx,
    );
    let (heizung_tx, heizung_rx) = mpsc::unbounded_channel();
    let (heizung_event_tx, heizung_event_rx) = mpsc::unbounded_channel();
    let (music_tx, music_rx) = mpsc::unbounded_channel();
    let (music_event_tx, music_event_rx) = mpsc::unbounded_channel();
    music::spawn_worker(
        options.music.clone(),
        options.dry_run,
        music_rx,
        music_event_tx,
    );
    let (climate_tx, climate_rx) = mpsc::unbounded_channel();
    let (climate_event_tx, climate_event_rx) = mpsc::unbounded_channel();
    climate::spawn_worker(
        options.influx.clone(),
        options.dry_run,
        climate_rx,
        climate_event_tx,
    );
    let (power_tx, power_rx) = mpsc::unbounded_channel();
    let (power_event_tx, power_event_rx) = mpsc::unbounded_channel();
    power::spawn_worker(
        options.influx.clone(),
        options.dry_run,
        power_rx,
        power_event_tx,
    );
    let (graph_tx, graph_rx) = mpsc::unbounded_channel();
    let (graph_event_tx, graph_event_rx) = mpsc::unbounded_channel();
    graphs::spawn_worker(
        options.influx.clone(),
        options.dry_run,
        graph_rx,
        graph_event_tx,
    );
    let mut app = app::App::new(
        options, mqtt_tx, http_tx, pizza_tx, heizung_tx, climate_tx, power_tx,
    );
    // After the app exists: these two send the user's name with each request
    // and follow it when the Settings tab changes it.
    heizung::spawn_worker(
        app.options.heizung.clone(),
        app.user_name.subscribe(),
        app.options.dry_run,
        heizung_rx,
        heizung_event_tx,
    );
    app.graphs.tx = Some(graph_tx);
    app.music_tx = Some(music_tx);
    let (soundboard_tx, soundboard_rx) = mpsc::unbounded_channel();
    let (soundboard_event_tx, soundboard_event_rx) = mpsc::unbounded_channel();
    soundboard::spawn_worker(
        app.options.soundboard.clone(),
        app.user_name.subscribe(),
        app.options.dry_run,
        soundboard_rx,
        soundboard_event_tx,
    );
    app.soundboard.tx = Some(soundboard_tx);
    let (presence_event_tx, presence_events) = mpsc::unbounded_channel::<PresenceEvent>();
    #[cfg(feature = "user")]
    {
        let (tx, rx) = mpsc::unbounded_channel();
        presence::spawn_worker(
            app.options.presence.connection.clone(),
            app.options.dry_run,
            rx,
            presence_event_tx,
        );
        app.presence.tx = Some(tx);
        app.start_presence();
    }
    // Without presence the channel is closed and its branch stays inert.
    #[cfg(not(feature = "user"))]
    drop(presence_event_tx);
    let (strichliste_event_tx, strichliste_events) = mpsc::unbounded_channel::<StrichlisteEvent>();
    #[cfg(feature = "strichliste")]
    {
        let (tx, rx) = mpsc::unbounded_channel();
        strichliste::spawn_worker(
            app.options.strichliste.clone(),
            app.options.dry_run,
            rx,
            strichliste_event_tx,
        );
        app.strichliste.tx = Some(tx);
        app.maybe_refresh_strichliste();
    }
    // Without Strichliste the channel is closed and its branch stays inert.
    #[cfg(not(feature = "strichliste"))]
    drop(strichliste_event_tx);
    let (network_event_tx, network_events) = mpsc::unbounded_channel::<network::Event>();
    #[cfg(feature = "netdetect")]
    {
        let (tx, rx) = mpsc::unbounded_channel();
        network::spawn_worker(app.options.network.clone(), rx, network_event_tx);
        app.network.tx = Some(tx);
        app.check_network(false);
    }
    // Without network detection the channel is closed and its branch inert.
    #[cfg(not(feature = "netdetect"))]
    drop(network_event_tx);
    let (update_event_tx, update_events) = mpsc::unbounded_channel::<UpdateEvent>();
    #[cfg(feature = "self-update")]
    {
        let (tx, rx) = mpsc::unbounded_channel();
        // The start check runs in this task and never holds up the first frame.
        update::spawn_worker(
            app.options.update.clone(),
            app.options.dry_run,
            rx,
            update_event_tx,
        );
        app.update.tx = Some(tx);
    }
    #[cfg(not(feature = "self-update"))]
    drop(update_event_tx);
    let (shutdown_tx, shutdown) = mpsc::unbounded_channel();
    spawn_signal_listener(shutdown_tx);
    let (audio_event_tx, audio_events) = mpsc::unbounded_channel::<AudioEvent>();
    #[cfg(feature = "audio-pulse")]
    {
        let (tx, rx) = mpsc::unbounded_channel();
        audio::spawn_worker(
            app.options.audio.clone(),
            tunnels.session(),
            rx,
            audio_event_tx,
        );
        app.audio_pulse.tx = Some(tx);
        app.check_audio_leftovers();
        app.maybe_watch_audio();
    }
    // As for Strichliste: closed and inert without pactl read-back.
    #[cfg(not(feature = "audio-pulse"))]
    drop(audio_event_tx);
    app.maybe_refresh_climate();
    app.maybe_refresh_power();
    app.maybe_refresh_music();
    let mut events = EventLoop::new(Inbox {
        ui: ui_rx,
        mqtt: mqtt_event_rx,
        http: http_event_rx,
        pizzamat: pizza_event_rx,
        heizung: heizung_event_rx,
        music: music_event_rx,
        soundboard: soundboard_event_rx,
        presence: presence_events,
        climate: climate_event_rx,
        power: power_event_rx,
        graphs: graph_event_rx,
        strichliste: strichliste_events,
        network: network_events,
        update: update_events,
        audio: audio_events,
        shutdown,
    });

    while !app.should_quit {
        events.render(terminal.terminal_mut(), &mut app)?;
        events.pump(&mut app).await;
    }

    // Give the terminal back first: the logout waits for EDI and prints its
    // outcome for the shell, and a restarted process sets the terminal up
    // again itself.
    drop(terminal);

    // Tunnels go first and by hand: sound stops before the logout waits for
    // EDI, and a restart replaces the process without running destructors.
    #[cfg(feature = "audio-pulse")]
    drop(tunnels);

    // Before a restart too: the new process only logs out what it logged in.
    #[cfg(feature = "user")]
    presence::logout_on_exit(
        app.exit_logout(),
        &app.options.presence.connection,
        app.options.dry_run,
    )
    .await;

    if let Some(restart) = app.restart {
        // The `pactl subscribe` children would outlive the replaced process
        // image; stop them and give the worker a moment to do it.
        #[cfg(feature = "audio-pulse")]
        if (app.audio_pulse.tx.as_ref())
            .is_some_and(|tx| tx.send(audio::Request::Watch(false)).is_ok())
        {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let executable = match restart {
            restart::Restart::Same => std::env::current_exe().map_err(|error| error.to_string()),
            #[cfg(feature = "self-update")]
            restart::Restart::Updated => {
                (app.options.update.executable.clone()).map_err(|refusal| refusal.to_string())
            }
        };
        return Err(restart::exec(executable));
    }

    Ok(())
}

/// A line for the shell after the TUI has closed. The terminal may be gone
/// (a closed window sends SIGHUP), and what is left to do on the way out
/// matters more than the message, so a failed write is ignored.
// Only optional parts report on the way out.
#[allow(dead_code)]
pub(crate) fn exit_note(text: std::fmt::Arguments) {
    use std::io::Write;
    let _ = writeln!(std::io::stderr(), "subraumctl: {text}");
}

/// Raw mode turns Ctrl+C into a key, so these signals only come from
/// outside. They end the TUI the normal way: the terminal is restored, an
/// automatic logout is sent and audio tunnels are removed.
fn spawn_signal_listener(tx: mpsc::UnboundedSender<()>) {
    #[cfg(unix)]
    tokio::spawn(async move {
        use tokio::signal::unix::{SignalKind, signal};
        let (Ok(mut interrupt), Ok(mut terminate), Ok(mut hangup)) = (
            signal(SignalKind::interrupt()),
            signal(SignalKind::terminate()),
            signal(SignalKind::hangup()),
        ) else {
            return;
        };
        tokio::select! {
            _ = interrupt.recv() => {}
            _ = terminate.recv() => {}
            _ = hangup.recv() => {}
        }
        let _ = tx.send(());
    });
    #[cfg(not(unix))]
    drop(tx);
}

/// How often the app's periodic work runs and a visible spinner advances.
const TICK: Duration = Duration::from_millis(100);

/// Longest an unchanged screen goes without a frame. Uptimes, countdowns and
/// "x s ago" ages advance once per second.
const IDLE_REDRAW: Duration = Duration::from_secs(1);

/// Most queued events handled between two frames. A burst (retained topics
/// after connect, `smoothie/#` chatter) becomes one frame instead of one per
/// message, and a flood still cannot keep the screen from updating.
const DRAIN_LIMIT: usize = 1024;

#[cfg(feature = "tui-mouse")]
type UiEvent = Event;
#[cfg(not(feature = "tui-mouse"))]
type UiEvent = crossterm::event::KeyEvent;

#[cfg(feature = "strichliste")]
type StrichlisteEvent = strichliste::Event;
/// Nothing sends on this channel in builds without Strichliste.
#[cfg(not(feature = "strichliste"))]
type StrichlisteEvent = std::convert::Infallible;

#[cfg(feature = "user")]
type PresenceEvent = presence::Event;
/// Nothing sends on this channel in builds without presence.
#[cfg(not(feature = "user"))]
type PresenceEvent = std::convert::Infallible;
#[cfg(feature = "self-update")]
type UpdateEvent = update::Event;
/// Nothing sends on this channel in builds without self-update.
#[cfg(not(feature = "self-update"))]
type UpdateEvent = std::convert::Infallible;
#[cfg(feature = "audio-pulse")]
type AudioEvent = audio::Event;
/// Nothing sends on this channel in builds without pactl read-back.
#[cfg(not(feature = "audio-pulse"))]
type AudioEvent = std::convert::Infallible;

/// Every channel the event loop listens on.
struct Inbox {
    ui: UnboundedReceiver<UiEvent>,
    mqtt: UnboundedReceiver<MqttEvent>,
    http: UnboundedReceiver<HttpEvent>,
    pizzamat: UnboundedReceiver<pizzamat::Event>,
    heizung: UnboundedReceiver<heizung::Event>,
    music: UnboundedReceiver<music::Event>,
    soundboard: UnboundedReceiver<soundboard::Event>,
    presence: UnboundedReceiver<PresenceEvent>,
    climate: UnboundedReceiver<climate::Event>,
    power: UnboundedReceiver<power::Event>,
    graphs: UnboundedReceiver<graphs::Event>,
    strichliste: UnboundedReceiver<StrichlisteEvent>,
    network: UnboundedReceiver<network::Event>,
    update: UnboundedReceiver<UpdateEvent>,
    audio: UnboundedReceiver<AudioEvent>,
    /// A signal asked the process to end.
    shutdown: UnboundedReceiver<()>,
}

/// The TUI event loop, split into its two halves so the redraw policy can be
/// driven without a real terminal: [`Self::pump`] waits for events and applies
/// them, [`Self::render`] draws a frame only when one is due.
struct EventLoop {
    inbox: Inbox,
    ticker: Interval,
    /// An event was handled since the last frame.
    dirty: bool,
    /// The ticker fired since the last call to [`Self::render`].
    ticked: bool,
    /// Terminal area of the last frame.
    area: Rect,
    last_draw: Option<Instant>,
}

impl EventLoop {
    fn new(inbox: Inbox) -> Self {
        let mut ticker = interval(TICK);
        // A slow frame must not be followed by a burst of catch-up ticks.
        ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);
        Self {
            inbox,
            ticker,
            dirty: false,
            ticked: false,
            area: Rect::default(),
            last_draw: None,
        }
    }

    /// Wait for one event or tick, then handle everything else that is
    /// already queued (up to [`DRAIN_LIMIT`]) so the caller draws once.
    async fn pump(&mut self, app: &mut App) {
        let inbox = &mut self.inbox;
        let handled_event = tokio::select! {
            Some(event) = inbox.ui.recv() => { handle_ui_event(app, event); true }
            Some(event) = inbox.mqtt.recv() => { app.handle_mqtt_event(event); true }
            Some(event) = inbox.http.recv() => { app.handle_http_event(event); true }
            Some(event) = inbox.pizzamat.recv() => { app.handle_pizzamat_event(event); true }
            Some(event) = inbox.heizung.recv() => { app.handle_heizung_event(event); true }
            Some(event) = inbox.music.recv() => { app.handle_music_event(event); true }
            Some(event) = inbox.soundboard.recv() => { app.handle_soundboard_event(event); true }
            Some(event) = inbox.presence.recv() => { handle_presence_event(app, event); true }
            Some(event) = inbox.climate.recv() => { app.handle_climate_event(event); true }
            Some(event) = inbox.power.recv() => { app.handle_power_event(event); true }
            Some(event) = inbox.graphs.recv() => { app.handle_graph_event(event); true }
            Some(event) = inbox.strichliste.recv() => { handle_strichliste_event(app, event); true }
            Some(event) = inbox.network.recv() => { app.handle_network_event(event); true }
            Some(event) = inbox.update.recv() => { handle_update_event(app, event); true }
            Some(event) = inbox.audio.recv() => { handle_audio_event(app, event); true }
            Some(()) = inbox.shutdown.recv() => { app.should_quit = true; true }
            _ = self.ticker.tick() => {
                app.on_tick();
                self.ticked = true;
                false
            }
        };
        self.dirty |= handled_event;
        self.drain(app);
    }

    /// Handle what is already queued without waiting. Input goes first so a
    /// key press is never stuck behind a burst from another channel.
    fn drain(&mut self, app: &mut App) {
        let mut budget = DRAIN_LIMIT;
        macro_rules! drain {
            ($receiver:ident, |$event:ident| $handle:expr) => {
                while budget > 0 {
                    let Ok($event) = self.inbox.$receiver.try_recv() else {
                        break;
                    };
                    $handle;
                    budget -= 1;
                    self.dirty = true;
                }
            };
        }
        drain!(ui, |event| handle_ui_event(app, event));
        drain!(mqtt, |event| app.handle_mqtt_event(event));
        drain!(http, |event| app.handle_http_event(event));
        drain!(pizzamat, |event| app.handle_pizzamat_event(event));
        drain!(heizung, |event| app.handle_heizung_event(event));
        drain!(music, |event| app.handle_music_event(event));
        drain!(soundboard, |event| app.handle_soundboard_event(event));
        drain!(presence, |event| handle_presence_event(app, event));
        drain!(climate, |event| app.handle_climate_event(event));
        drain!(power, |event| app.handle_power_event(event));
        drain!(graphs, |event| app.handle_graph_event(event));
        drain!(strichliste, |event| handle_strichliste_event(app, event));
        drain!(network, |event| app.handle_network_event(event));
        drain!(update, |event| handle_update_event(app, event));
        drain!(audio, |event| handle_audio_event(app, event));
    }

    /// Draw a frame if one is due and report whether it was drawn.
    ///
    /// A frame is due when an event was handled, the terminal was resized, a
    /// spinner is visible and the ticker fired, or the last frame is
    /// [`IDLE_REDRAW`] old.
    fn render<B>(&mut self, terminal: &mut Terminal<B>, app: &mut App) -> Result<bool>
    where
        B: Backend,
        B::Error: Send + Sync + 'static,
    {
        let size = terminal.size()?;
        let area = Rect::new(0, 0, size.width, size.height);
        let now = Instant::now();
        let animating = std::mem::take(&mut self.ticked) && app.needs_animation();
        let stale = self
            .last_draw
            .is_none_or(|at| now.duration_since(at) >= IDLE_REDRAW);
        if !(self.dirty || animating || stale || area != self.area) {
            return Ok(false);
        }
        terminal.draw(|frame| ui::draw(frame, app))?;
        self.dirty = false;
        self.area = area;
        self.last_draw = Some(now);
        Ok(true)
    }
}

fn handle_ui_event(app: &mut App, event: UiEvent) {
    #[cfg(feature = "tui-mouse")]
    match event {
        Event::Key(key) => app.handle_key(key),
        Event::Mouse(mouse) => app.handle_mouse(mouse),
        _ => {}
    }
    #[cfg(not(feature = "tui-mouse"))]
    app.handle_key(event);
}

fn handle_strichliste_event(app: &mut App, event: StrichlisteEvent) {
    #[cfg(feature = "strichliste")]
    app.handle_strichliste_event(event);
    #[cfg(not(feature = "strichliste"))]
    {
        let _ = app;
        match event {}
    }
}

fn handle_presence_event(app: &mut App, event: PresenceEvent) {
    #[cfg(feature = "user")]
    app.handle_presence_event(event);
    #[cfg(not(feature = "user"))]
    {
        let _ = app;
        match event {}
    }
}

fn handle_update_event(app: &mut App, event: UpdateEvent) {
    #[cfg(feature = "self-update")]
    app.handle_update_event(event);
    #[cfg(not(feature = "self-update"))]
    {
        let _ = app;
        match event {}
    }
}

fn handle_audio_event(app: &mut App, event: AudioEvent) {
    #[cfg(feature = "audio-pulse")]
    app.handle_audio_event(event);
    #[cfg(not(feature = "audio-pulse"))]
    {
        let _ = app;
        match event {}
    }
}

struct TerminalGuard {
    terminal: Terminal<CrosstermBackend<io::Stdout>>,
}

impl TerminalGuard {
    fn enter() -> Result<Self> {
        let previous_hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let _ = disable_raw_mode();
            let mut stdout = io::stdout();
            #[cfg(feature = "tui-mouse")]
            let _ = execute!(stdout, DisableMouseCapture, LeaveAlternateScreen, Show);
            #[cfg(not(feature = "tui-mouse"))]
            let _ = execute!(stdout, LeaveAlternateScreen, Show);
            previous_hook(info);
        }));

        enable_raw_mode()?;
        let mut stdout = io::stdout();
        #[cfg(feature = "tui-mouse")]
        let enter_result = execute!(stdout, EnterAlternateScreen, EnableMouseCapture, Hide);
        #[cfg(not(feature = "tui-mouse"))]
        let enter_result = execute!(stdout, EnterAlternateScreen, Hide);
        if let Err(err) = enter_result {
            let _ = disable_raw_mode();
            return Err(err.into());
        }
        let backend = CrosstermBackend::new(stdout);
        let terminal = match Terminal::new(backend) {
            Ok(terminal) => terminal,
            Err(err) => {
                let _ = disable_raw_mode();
                let mut stdout = io::stdout();
                #[cfg(feature = "tui-mouse")]
                let _ = execute!(stdout, DisableMouseCapture, LeaveAlternateScreen, Show);
                #[cfg(not(feature = "tui-mouse"))]
                let _ = execute!(stdout, LeaveAlternateScreen, Show);
                return Err(err.into());
            }
        };
        Ok(Self { terminal })
    }

    fn terminal_mut(&mut self) -> &mut Terminal<CrosstermBackend<io::Stdout>> {
        &mut self.terminal
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        #[cfg(feature = "tui-mouse")]
        let _ = execute!(
            self.terminal.backend_mut(),
            DisableMouseCapture,
            LeaveAlternateScreen,
            Show
        );
        #[cfg(not(feature = "tui-mouse"))]
        let _ = execute!(self.terminal.backend_mut(), LeaveAlternateScreen, Show);
        let _ = self.terminal.show_cursor();
    }
}

#[cfg(test)]
impl EventLoop {
    /// An event loop fed by the returned MQTT sender; every other channel is
    /// closed. Needs a Tokio runtime for the ticker.
    fn mqtt_only() -> (mpsc::UnboundedSender<MqttEvent>, Self) {
        fn closed<T>() -> UnboundedReceiver<T> {
            mpsc::unbounded_channel().1
        }
        let (tx, mqtt) = mpsc::unbounded_channel();
        let inbox = Inbox {
            ui: closed(),
            mqtt,
            http: closed(),
            pizzamat: closed(),
            heizung: closed(),
            music: closed(),
            soundboard: closed(),
            presence: closed(),
            climate: closed(),
            power: closed(),
            graphs: closed(),
            strichliste: closed(),
            network: closed(),
            update: closed(),
            audio: closed(),
            shutdown: closed(),
        };
        (tx, Self::new(inbox))
    }
}

#[cfg(test)]
mod tests {
    use ratatui::backend::TestBackend;

    use super::*;

    #[tokio::test(start_paused = true)]
    async fn draws_once_per_burst_and_once_per_second_when_idle() {
        let mut app = testing::app(testing::options(TuiView::Overview));
        let mut terminal = Terminal::new(TestBackend::new(80, 24)).unwrap();
        let (mqtt, mut events) = EventLoop::mqtt_only();
        assert!(events.render(&mut terminal, &mut app).unwrap());
        assert!(!events.render(&mut terminal, &mut app).unwrap());

        for index in 0..500 {
            mqtt.send(MqttEvent::Message {
                generation: app.mqtt_generation,
                topic: smoothiesaur::FLOW_TOPIC.to_string(),
                payload: index.to_string(),
            })
            .unwrap();
        }
        let mut draws = 0;
        while !events.inbox.mqtt.is_empty() {
            events.pump(&mut app).await;
            draws += u32::from(events.render(&mut terminal, &mut app).unwrap());
        }
        assert_eq!(draws, 1, "a burst is one frame");

        let start = Instant::now();
        let mut draws = 0;
        while start.elapsed() < Duration::from_secs(5) {
            events.pump(&mut app).await;
            draws += u32::from(events.render(&mut terminal, &mut app).unwrap());
        }
        assert!((4..=5).contains(&draws), "{draws} idle frames in 5 s");
    }
}
