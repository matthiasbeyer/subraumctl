//! The pactl side of the Audio tab: what the room sound servers report, and
//! tunnels from this computer to them. Commands still go over MQTT.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use subraumctl_audio::{
    self as pulse, AudioRoom, Connected, Options, Place, Reading, Stream, Target, Tunnel,
};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender};
use tokio::task::JoinHandle;

use super::app::{App, Popup, Section, StatusKind};
use super::safe_mode::{ConfirmChoice, PendingCommand};
use super::traffic::{TrafficDirection, TrafficEntry, now_hms};

/// How long a host has to stay quiet before it is read again: one volume
/// change arrives as several events.
const DEBOUNCE: Duration = Duration::from_millis(200);

/// Local sinks of the tunnels this run has created, shared with the guard
/// that removes them when the TUI ends.
pub type SessionTunnels = Arc<Mutex<Vec<String>>>;

#[derive(Debug, PartialEq)]
pub enum Request {
    /// The Audio tab was entered (`true`) or left.
    Watch(bool),
    /// Read every host and the tunnels again.
    Refresh,
    /// List the tunnels of this computer.
    Tunnels,
    Connect(Target),
    /// Set the volume of a room's soundboard sink, then read the room again.
    SoundboardVolume {
        room: AudioRoom,
        percent: u8,
        raise_maximum: bool,
    },
    /// One tunnel, or all of them with `None`.
    Disconnect(Option<Target>),
}

pub enum Event {
    Reading {
        place: Place,
        reading: Reading,
    },
    Tunnels(Vec<Tunnel>),
    Connected {
        target: Target,
        result: Result<Connected, String>,
    },
    /// Whether the output of a tunnel appeared after it was loaded.
    Output {
        target: Target,
        ready: bool,
    },
    Disconnected(Result<Vec<Tunnel>, String>),
    SoundboardVolume {
        room: AudioRoom,
        percent: u8,
        result: Result<(), String>,
    },
    /// pactl itself cannot be run.
    Unavailable(String),
}

pub struct State {
    pub tx: Option<UnboundedSender<Request>>,
    /// Indexed by [`Place::index`]; `None` until read.
    pub readings: [Option<Reading>; 5],
    /// `None` until listed.
    pub tunnels: Option<Vec<Tunnel>>,
    /// Why nothing can be read.
    pub unavailable: Option<String>,
    /// A soundboard volume picked for a room and not sent yet. Like the
    /// music volume, only sending it or Esc removes it.
    pub soundboard_chosen: [Option<u8>; 4],
    watching: bool,
    /// Tunnels found before this run created any were offered for removal.
    leftovers_offered: bool,
}

impl Default for State {
    fn default() -> Self {
        Self {
            tx: None,
            readings: [const { None }; 5],
            tunnels: None,
            unavailable: None,
            soundboard_chosen: [None; 4],
            watching: false,
            leftovers_offered: false,
        }
    }
}

impl State {
    /// Whether a tunnel to the music sink of `place` is loaded; `None` while
    /// the tunnels are not known.
    pub fn connected(&self, place: Place) -> Option<bool> {
        let sink = Target::music(place).local_sink();
        self.tunnels
            .as_ref()
            .map(|tunnels| tunnels.iter().any(|tunnel| tunnel.sink_name == sink))
    }
}

/// Removes the tunnels of this run when the TUI ends: on a normal exit, when
/// a panic unwinds and after a termination signal (see `spawn_signal_listener`).
pub struct TunnelGuard {
    options: Options,
    session: SessionTunnels,
}

impl TunnelGuard {
    pub fn new(options: Options) -> Self {
        Self {
            options,
            session: SessionTunnels::default(),
        }
    }

    pub fn session(&self) -> SessionTunnels {
        self.session.clone()
    }
}

impl Drop for TunnelGuard {
    fn drop(&mut self) {
        let names = match self.session.lock() {
            Ok(names) => names.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        };
        if names.is_empty() {
            return;
        }
        // The runtime may be gone already, so this blocks (with pactl's
        // timeout). The terminal is back to normal by now.
        match pulse::disconnect_blocking(&self.options, &names) {
            Ok(removed) => {
                for tunnel in removed {
                    crate::exit_note(format_args!("removed audio tunnel {}", tunnel.sink_name));
                }
            }
            Err(error) => crate::exit_note(format_args!(
                "audio tunnels are still loaded ({error}); \
                 remove them with: subraumctl audio disconnect --all"
            )),
        }
    }
}

pub fn spawn_worker(
    options: Options,
    session: SessionTunnels,
    mut rx: UnboundedReceiver<Request>,
    tx: UnboundedSender<Event>,
) {
    tokio::spawn(async move {
        let mut watchers: Vec<JoinHandle<()>> = Vec::new();
        let mut watching = false;
        while let Some(request) = rx.recv().await {
            let list_tunnels = match request {
                Request::Watch(on) => {
                    watching = on;
                    restart(&mut watchers, on.then_some(true), &options, &tx);
                    on
                }
                Request::Refresh => {
                    restart(&mut watchers, Some(watching), &options, &tx);
                    true
                }
                Request::Tunnels => true,
                Request::Connect(target) => {
                    let result = pulse::connect(&options, target).await;
                    if let (Ok(Connected::Created(tunnel)), Ok(mut names)) =
                        (&result, session.lock())
                    {
                        names.push(tunnel.sink_name.clone());
                    }
                    if result.is_ok() {
                        // The output follows the module by seconds: say when
                        // it is there without holding up other requests.
                        let (options, tx) = (options.clone(), tx.clone());
                        tokio::spawn(async move {
                            let ready = pulse::wait_for_output(
                                &options,
                                &target.local_sink(),
                                pulse::OUTPUT_WAIT,
                            )
                            .await;
                            let _ = tx.send(Event::Output { target, ready });
                        });
                    }
                    let result = result.map_err(|error| error.to_string());
                    let _ = tx.send(Event::Connected { target, result });
                    true
                }
                Request::SoundboardVolume {
                    room,
                    percent,
                    raise_maximum,
                } => {
                    let result =
                        pulse::set_soundboard_volume(&options, room, percent, raise_maximum)
                            .await
                            .map_err(|error| error.to_string());
                    let _ = tx.send(Event::SoundboardVolume {
                        room,
                        percent,
                        result,
                    });
                    // The watcher reads it too while the tab is followed;
                    // this also covers --no-connect.
                    let place = Place::Room(room);
                    if let Ok(reading) = pulse::read(&options, place).await {
                        let _ = tx.send(Event::Reading { place, reading });
                    }
                    false
                }
                Request::Disconnect(target) => {
                    let result = pulse::disconnect(&options, target).await;
                    if let (Ok(removed), Ok(mut names)) = (&result, session.lock()) {
                        names.retain(|name| removed.iter().all(|tunnel| tunnel.sink_name != *name));
                    }
                    let _ = tx.send(Event::Disconnected(
                        result.map_err(|error| error.to_string()),
                    ));
                    true
                }
            };
            if list_tunnels {
                let event = match pulse::tunnels(&options).await {
                    Ok(tunnels) => Event::Tunnels(tunnels),
                    Err(error) if error.is_fatal() => Event::Unavailable(error.to_string()),
                    // No sound server on this computer: nothing is connected.
                    Err(_) => Event::Tunnels(Vec::new()),
                };
                if tx.send(event).is_err() {
                    break;
                }
            }
        }
    });
}

/// Stop the running watchers and, with `Some`, read every place again;
/// `Some(true)` also follows its changes.
fn restart(
    watchers: &mut Vec<JoinHandle<()>>,
    subscribe: Option<bool>,
    options: &Options,
    tx: &UnboundedSender<Event>,
) {
    // Aborting drops the subscription, which stops its pactl.
    for watcher in watchers.drain(..) {
        watcher.abort();
    }
    let Some(subscribe) = subscribe else {
        return;
    };
    for place in Place::ALL {
        watchers.push(tokio::spawn(watch(
            options.clone(),
            place,
            subscribe,
            tx.clone(),
        )));
    }
}

/// Read one place, then read it again whenever its sound server reports a
/// change. There is no timer: a host that is unreachable is not asked again
/// until the next refresh.
async fn watch(options: Options, place: Place, subscribe: bool, tx: UnboundedSender<Event>) {
    // Subscribed before the first read, so no change in between is missed.
    let mut subscription = subscribe
        .then(|| pulse::subscribe(&options, place).ok())
        .flatten();
    loop {
        let reading = match pulse::read(&options, place).await {
            Ok(reading) => reading,
            Err(error) => {
                let _ = tx.send(Event::Unavailable(error.to_string()));
                return;
            }
        };
        let known = matches!(reading, Reading::Known(_));
        if tx.send(Event::Reading { place, reading }).is_err() || !known {
            return;
        }
        let Some(subscription) = subscription.as_mut() else {
            return;
        };
        if !subscription.changed(DEBOUNCE).await {
            // The server closed the connection: show what is left, once.
            if let Ok(reading) = pulse::read(&options, place).await {
                let _ = tx.send(Event::Reading { place, reading });
            }
            return;
        }
    }
}

impl App {
    fn audio_request(&mut self, request: Request) -> bool {
        let sent = self
            .audio_pulse
            .tx
            .as_ref()
            .is_some_and(|tx| tx.send(request).is_ok());
        if !sent {
            self.set_status("Audio worker is not running", StatusKind::Error);
        }
        sent
    }

    /// Follow the room sound servers while the Audio tab is open, and only
    /// then.
    pub(super) fn maybe_watch_audio(&mut self) {
        let wanted =
            self.section == Section::Audio && self.options.connect && !self.options.dry_run;
        if wanted == self.audio_pulse.watching || self.audio_pulse.tx.is_none() {
            return;
        }
        if self.audio_request(Request::Watch(wanted)) {
            self.audio_pulse.watching = wanted;
        }
    }

    /// Look for tunnels an earlier run left behind. Not with `--no-connect`:
    /// asking the local sound server may start it.
    pub(super) fn check_audio_leftovers(&mut self) {
        if self.options.connect && !self.options.dry_run && self.audio_pulse.tx.is_some() {
            self.audio_request(Request::Tunnels);
        } else {
            self.audio_pulse.leftovers_offered = true;
        }
    }

    /// `r`: read every host and the tunnels now.
    pub(super) fn refresh_audio(&mut self) {
        if self.options.dry_run {
            self.set_status("Dry-run: audio state not read", StatusKind::Info);
        } else if self.audio_request(Request::Refresh) {
            self.audio_pulse.unavailable = None;
            self.set_status("Reading audio state…", StatusKind::Info);
        }
    }

    /// `p`: start or stop playing from this computer to `place`.
    pub(super) fn toggle_audio_tunnel(&mut self, place: Place) {
        let target = Target::music(place);
        if self.audio_pulse.connected(place) == Some(true) {
            self.send_audio_tunnel(Request::Disconnect(Some(target)), "unload-module".into());
            return;
        }
        let command = match pulse::load_invocation(&self.options.audio, target) {
            Ok(invocation) => invocation.arguments(),
            Err(error) => {
                self.set_status(error.to_string(), StatusKind::Error);
                return;
            }
        };
        if self.safe_mode {
            self.popup = Some(Popup::ConfirmCommand {
                pending: PendingCommand::AudioConnect { target, command },
                selected: ConfirmChoice::Cancel,
            });
        } else {
            self.send_audio_connect(target, command);
        }
    }

    pub(super) fn send_audio_connect(&mut self, target: Target, command: String) {
        self.send_audio_tunnel(Request::Connect(target), command);
    }

    /// Remove every tunnel, after the user agreed to drop the leftovers.
    pub(super) fn send_audio_cleanup(&mut self) {
        self.send_audio_tunnel(Request::Disconnect(None), "unload-module".into());
    }

    fn send_audio_tunnel(&mut self, request: Request, command: String) {
        self.send_pactl(request, "this computer", command);
    }

    /// Hand a pactl call to the worker; `true` unless nothing was sent. A
    /// dry run only logs it.
    fn send_pactl(&mut self, request: Request, target: &str, command: String) -> bool {
        if self.options.dry_run {
            self.traffic
                .push(self.audio_traffic(TrafficDirection::Dry, target, command.clone()));
            self.set_status(format!("Dry-run: pactl {command}"), StatusKind::Info);
            true
        } else if self.audio_request(request) {
            self.traffic
                .push(self.audio_traffic(TrafficDirection::Tx, target, command));
            true
        } else {
            false
        }
    }

    /// `,` and `.`: move the soundboard volume of a room. Nothing is sent.
    pub(super) fn adjust_soundboard_volume(&mut self, room: AudioRoom, up: bool) {
        let place = Place::Room(room);
        if self.options.audio.hosts.get(place).is_none() {
            self.set_status(pulse::Error::NoHost(place).to_string(), StatusKind::Error);
            return;
        }
        let index = room.index();
        let maximum = if self.audio.raise_maximum_volume {
            200
        } else {
            100
        };
        let reported = sink(
            self.audio_pulse.readings[index].as_ref(),
            Stream::Soundboard,
        )
        .map(|sink| sink.volume.min(200) as u8);
        let current = self.audio_pulse.soundboard_chosen[index]
            .or(reported)
            .unwrap_or(100);
        self.audio_pulse.soundboard_chosen[index] = Some(if up {
            current.saturating_add(1).min(maximum)
        } else {
            current.saturating_sub(1).min(maximum)
        });
    }

    /// Enter with a chosen soundboard volume: it goes to the room's sound
    /// server through pactl, together with a chosen music volume (MQTT). In
    /// safe mode both share one confirmation.
    pub(super) fn request_soundboard_volume(
        &mut self,
        room: AudioRoom,
        music: Option<u8>,
        percent: u8,
    ) {
        let raise_maximum = self.audio.raise_maximum_volume;
        let invocation =
            pulse::soundboard_volume_invocation(&self.options.audio, room, percent, raise_maximum);
        let command = match invocation {
            Ok(invocation) => invocation.arguments(),
            Err(error) => {
                self.set_status(error.to_string(), StatusKind::Error);
                return;
            }
        };
        let actions = match music {
            Some(_) if !self.connection.is_connected() => {
                self.set_status("Not connected — nothing sent", StatusKind::Error);
                return;
            }
            Some(percent) => {
                let command = crate::action::ControlCommand::AudioVolume { room, percent };
                match self.expand_commands(&[command]) {
                    Some(actions) => actions,
                    None => return,
                }
            }
            None => Vec::new(),
        };
        let pending = PendingCommand::AudioSoundboardVolume {
            room,
            percent,
            raise_maximum,
            command,
            actions,
        };
        if self.safe_mode {
            self.popup = Some(Popup::ConfirmCommand {
                pending,
                selected: ConfirmChoice::Cancel,
            });
        } else {
            self.confirm_pending(pending);
        }
    }

    pub(super) fn send_soundboard_volume(
        &mut self,
        room: AudioRoom,
        percent: u8,
        raise_maximum: bool,
        command: String,
        actions: Vec<crate::action::Action>,
    ) {
        self.send_actions(actions);
        let request = Request::SoundboardVolume {
            room,
            percent,
            raise_maximum,
        };
        let host = self.options.audio.server(Place::Room(room));
        let sent = self.send_pactl(request, host.as_deref().unwrap_or("?"), command);
        // A dry run has no answer that would take the choice away.
        let chosen = &mut self.audio_pulse.soundboard_chosen[room.index()];
        if sent && self.options.dry_run && *chosen == Some(percent) {
            *chosen = None;
        }
    }

    fn audio_traffic(
        &self,
        direction: TrafficDirection,
        target: &str,
        payload: String,
    ) -> TrafficEntry {
        TrafficEntry {
            at: now_hms(),
            direction,
            transport: "pactl",
            target: target.into(),
            payload,
            note: None,
            sections: Section::Overview.bit() | Section::Audio.bit(),
        }
    }

    pub(super) fn handle_audio_event(&mut self, event: Event) {
        match event {
            Event::Reading { place, reading } => {
                if let (Place::Room(room), Reading::Known(state)) = (place, &reading) {
                    // What the server says replaces what was last sent, but
                    // not a volume that was chosen and is still to be sent.
                    let index = room.index();
                    if let Some(sink) = state.music.sink {
                        self.audio.volumes[index] = Some(sink.volume.min(200) as u8);
                        self.audio.muted[index] = Some(sink.muted);
                    }
                    self.audio.detached[index] = Some(!state.attached());
                }
                self.audio_pulse.readings[place.index()] = Some(reading);
            }
            Event::Tunnels(tunnels) => {
                let offer = !std::mem::replace(&mut self.audio_pulse.leftovers_offered, true)
                    && !tunnels.is_empty()
                    && self.may_interrupt();
                if offer {
                    self.popup = Some(Popup::ConfirmCommand {
                        pending: PendingCommand::AudioTunnelCleanup {
                            sinks: tunnels
                                .iter()
                                .map(|tunnel| tunnel.sink_name.clone())
                                .collect(),
                        },
                        selected: ConfirmChoice::Cancel,
                    });
                }
                self.audio_pulse.tunnels = Some(tunnels);
            }
            Event::Connected { target, result } => match result {
                Ok(connected) => {
                    let verb = match connected {
                        Connected::Created(_) => "Loaded",
                        Connected::Existing(_) => "Already loaded",
                    };
                    self.set_status(
                        format!(
                            "{verb}: waiting for the output {} to appear…",
                            target.local_sink()
                        ),
                        StatusKind::Info,
                    );
                }
                Err(error) => self.audio_tunnel_failed("connect", &error),
            },
            Event::Output {
                target,
                ready: true,
            } => self.set_status(
                format!(
                    "Connected: choose output {} per application — audible in the room",
                    target.local_sink()
                ),
                StatusKind::Success,
            ),
            Event::Output {
                target,
                ready: false,
            } => self.set_status(
                format!(
                    "The output {} has not appeared: this computer may not reach the room",
                    target.local_sink()
                ),
                StatusKind::Error,
            ),
            Event::Disconnected(Ok(removed)) => {
                self.set_status(
                    format!("Removed {} audio tunnel(s)", removed.len()),
                    StatusKind::Success,
                );
            }
            Event::Disconnected(Err(error)) => self.audio_tunnel_failed("disconnect", &error),
            Event::SoundboardVolume {
                room,
                percent,
                result,
            } => match result {
                Ok(()) => {
                    // The choice was sent; a different one made meanwhile stays.
                    let chosen = &mut self.audio_pulse.soundboard_chosen[room.index()];
                    if *chosen == Some(percent) {
                        *chosen = None;
                    }
                    self.set_status(
                        format!("Soundboard volume of {} set to {percent}%", room.as_str()),
                        StatusKind::Success,
                    );
                }
                Err(error) => self.audio_tunnel_failed("soundboard volume", &error),
            },
            Event::Unavailable(error) => {
                // One message, however many hosts were being read.
                if self.audio_pulse.unavailable.is_none() {
                    self.set_status(format!("Audio state: {error}"), StatusKind::Error);
                }
                self.audio_pulse.unavailable = Some(error);
            }
        }
    }

    fn audio_tunnel_failed(&mut self, action: &str, error: &str) {
        self.traffic
            .push(self.audio_traffic(TrafficDirection::Error, "pactl", error.to_string()));
        self.set_status(format!("Audio {action} failed: {error}"), StatusKind::Error);
    }
}

/// Why a place shows no values, if it does not.
pub fn host_note(reading: Option<&Reading>) -> Option<&'static str> {
    match reading {
        None => Some("not read yet"),
        Some(Reading::NoHost) => Some("no host"),
        Some(Reading::Unreachable(_)) => Some("host unreachable"),
        Some(Reading::Known(_)) => None,
    }
}

/// The sink of one stream of a place, where it was read and exists.
pub fn sink(reading: Option<&Reading>, stream: Stream) -> Option<subraumctl_audio::SinkState> {
    match reading {
        Some(Reading::Known(state)) => match stream {
            Stream::Music => state.music.sink,
            Stream::Soundboard => state.soundboard.sink,
        },
        _ => None,
    }
}

/// The line above the cards when nothing can be shown for any of them.
pub fn read_back_note(state: &State) -> Option<&'static str> {
    if state.unavailable.is_some() {
        // The reason is in the status bar and the log; it does not fit here.
        Some("No read-back: pactl cannot be run (see --pactl)")
    } else if state.readings.iter().all(Option::is_none) {
        Some("Nothing read from the rooms yet: r reads")
    } else {
        None
    }
}

#[cfg(test)]
mod tests;
