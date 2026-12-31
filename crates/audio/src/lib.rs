//! What the room sound servers are doing, and tunnels from this computer to
//! them, through the `pactl` command of PulseAudio or PipeWire.
//!
//! The music volume, mute and attach commands are not sent from here: they
//! stay on MQTT. This package reads, loads tunnel modules into the sound
//! server of this computer, and makes one change on a room host: the volume
//! of its soundboard sink, which EDI has no working command for.

mod hosts;
mod pactl;
pub mod parse;

use std::path::PathBuf;
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, BufReader, Lines};
use tokio::process::{Child, ChildStdout};

pub use hosts::{DEFAULT_MASTER_HOST, HostOverride, Hosts, Place, Stream, Target};
pub use pactl::{Error, Invocation, Pactl};
pub use subraumctl_mqtt::action::AudioRoom;

pub const DEFAULT_PACTL: &str = "pactl";
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(3);

/// Every sink a tunnel creates on this computer starts with this, which is
/// how tunnels are found again without a state file.
pub const TUNNEL_PREFIX: &str = "subraumctl.";

const TUNNEL_MODULE: &str = "module-tunnel-sink";
const RECEIVER_MODULE: &str = "module-rtp-recv";

#[derive(Clone, Debug)]
pub struct Options {
    pub pactl: PathBuf,
    pub hosts: Hosts,
    /// Upper bound for every single pactl call.
    pub timeout: Duration,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            pactl: DEFAULT_PACTL.into(),
            hosts: Hosts::default(),
            timeout: DEFAULT_TIMEOUT,
        }
    }
}

impl Options {
    pub fn pactl(&self) -> Pactl {
        Pactl {
            program: self.pactl.clone(),
            timeout: self.timeout,
        }
    }

    /// The pactl server address of a place, if it has a host.
    pub fn server(&self, place: Place) -> Option<String> {
        self.hosts.get(place).map(server_address)
    }
}

fn server_address(host: &str) -> String {
    let has_scheme = ["tcp:", "tcp4:", "tcp6:", "unix:"]
        .iter()
        .any(|scheme| host.starts_with(scheme));
    if has_scheme {
        host.to_string()
    } else {
        format!("tcp:{host}")
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct SinkState {
    /// Percent of the loudest channel; above 100 is amplified.
    pub volume: u16,
    pub muted: bool,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct StreamState {
    /// `None` when the host has no such sink.
    pub sink: Option<SinkState>,
    /// An RTP receiver feeds the sink. Always `false` on the master, which
    /// sends.
    pub receiver: bool,
}

#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct PlaceState {
    pub music: StreamState,
    pub soundboard: StreamState,
}

impl PlaceState {
    /// A room counts as attached while its music receiver is loaded. This is
    /// an assumption about what the EDI attach and detach commands do.
    pub fn attached(&self) -> bool {
        self.music.receiver
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reading {
    /// No host is known for the place.
    NoHost,
    /// The host did not answer; the reason is pactl's.
    Unreachable(String),
    Known(PlaceState),
}

/// The pactl calls [`read`] makes for a place with a host.
pub fn read_invocations(options: &Options, place: Place) -> Vec<Invocation> {
    let Some(server) = options.server(place) else {
        return Vec::new();
    };
    let mut invocations = vec![Invocation::new(Some(&server), &["list", "sinks"]).json()];
    if matches!(place, Place::Room(_)) {
        invocations.push(Invocation::new(
            Some(&server),
            &["list", "short", "modules"],
        ));
    }
    invocations
}

/// Read one place. A host that does not answer is a [`Reading`], not an
/// error; the error is for a pactl that cannot be run at all.
pub async fn read(options: &Options, place: Place) -> Result<Reading, Error> {
    let Some(server) = options.server(place) else {
        return Ok(Reading::NoHost);
    };
    match read_host(&options.pactl(), &server, place).await {
        Ok(state) => Ok(Reading::Known(state)),
        Err(error) if error.is_fatal() => Err(error),
        Err(error) => Ok(Reading::Unreachable(error.to_string())),
    }
}

async fn read_host(pactl: &Pactl, server: &str, place: Place) -> Result<PlaceState, Error> {
    let sinks = read_sinks(pactl, server).await?;
    let modules = match place {
        Place::Room(_) => {
            let list = Invocation::new(Some(server), &["list", "short", "modules"]);
            parse::modules(&pactl.run(&list).await?)
        }
        Place::Master => Vec::new(),
    };
    let stream = |stream: Stream| {
        let name = stream.sink(place);
        StreamState {
            sink: sinks
                .iter()
                .find(|(sink, _)| *sink == name)
                .map(|(_, state)| *state),
            receiver: modules.iter().any(|module| {
                module.name == RECEIVER_MODULE && module.argument("sink") == Some(name.as_str())
            }),
        }
    };
    Ok(PlaceState {
        music: stream(Stream::Music),
        soundboard: stream(Stream::Soundboard),
    })
}

async fn read_sinks(pactl: &Pactl, server: &str) -> Result<Vec<(String, SinkState)>, Error> {
    let list = Invocation::new(Some(server), &["list", "sinks"]);
    match pactl.run(&list.clone().json()).await {
        Ok(text) => {
            if let Ok(sinks) = parse::sinks_json(&text) {
                return Ok(sinks);
            }
        }
        // A pactl older than 16 rejects the option; everything else (refused
        // connection, timeout) would fail again.
        Err(Error::Failed { message }) if message.contains("--format") => {}
        Err(error) => return Err(error),
    }
    Ok(parse::sinks_text(&pactl.run(&list).await?))
}

/// The pactl call of [`set_soundboard_volume`]. Above 100 percent is refused
/// unless `raise_maximum` allows up to 200, like the music volume.
pub fn soundboard_volume_invocation(
    options: &Options,
    room: AudioRoom,
    percent: u8,
    raise_maximum: bool,
) -> Result<Invocation, Error> {
    let maximum = if raise_maximum { 200 } else { 100 };
    if percent > maximum {
        return Err(Error::TooLoud { percent, maximum });
    }
    let place = Place::Room(room);
    let server = options.server(place).ok_or(Error::NoHost(place))?;
    Ok(Invocation::new(
        Some(&server),
        &[
            "set-sink-volume",
            &Stream::Soundboard.sink(place),
            &format!("{percent}%"),
        ],
    ))
}

/// Set the volume of a room's soundboard sink on the room's host. This is the
/// one change made there through pactl: EDI's volume command only reaches the
/// music sink.
pub async fn set_soundboard_volume(
    options: &Options,
    room: AudioRoom,
    percent: u8,
    raise_maximum: bool,
) -> Result<(), Error> {
    let invocation = soundboard_volume_invocation(options, room, percent, raise_maximum)?;
    options.pactl().run(&invocation).await.map(drop)
}

/// A tunnel sink on this computer that plays into a remote sink.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tunnel {
    pub module: u32,
    /// The local sink, starting with [`TUNNEL_PREFIX`].
    pub sink_name: String,
    pub server: Option<String>,
}

impl Tunnel {
    pub fn remote_sink(&self) -> &str {
        self.sink_name
            .strip_prefix(TUNNEL_PREFIX)
            .unwrap_or(&self.sink_name)
    }

    pub fn target(&self) -> Option<Target> {
        let (prefix, suffix) = self.remote_sink().split_once('.')?;
        let stream = [Stream::Music, Stream::Soundboard]
            .into_iter()
            .find(|stream| stream.sink_prefix() == prefix)?;
        let place = Place::ALL
            .into_iter()
            .find(|place| place.sink_suffix() == suffix)?;
        Some(Target { place, stream })
    }
}

fn list_modules() -> Invocation {
    Invocation::new(None, &["list", "short", "modules"])
}

fn unload(module: &str) -> Invocation {
    Invocation::new(None, &["unload-module", module])
}

fn tunnels_in(modules: &str) -> Vec<Tunnel> {
    parse::modules(modules)
        .into_iter()
        .filter_map(|module| {
            let sink_name = module.argument("sink_name")?;
            sink_name.starts_with(TUNNEL_PREFIX).then(|| Tunnel {
                module: module.index,
                sink_name: sink_name.to_string(),
                server: module.argument("server").map(str::to_string),
            })
        })
        .collect()
}

/// Every tunnel loaded in the sound server of this computer, whoever loaded
/// it.
pub async fn tunnels(options: &Options) -> Result<Vec<Tunnel>, Error> {
    Ok(tunnels_in(&options.pactl().run(&list_modules()).await?))
}

/// The pactl call that creates the tunnel for `target`.
pub fn load_invocation(options: &Options, target: Target) -> Result<Invocation, Error> {
    let server = options
        .server(target.place)
        .ok_or(Error::NoHost(target.place))?;
    Ok(Invocation::new(
        None,
        &[
            "load-module",
            TUNNEL_MODULE,
            &format!("server={server}"),
            &format!("sink={}", target.remote_sink()),
            &format!("sink_name={}", target.local_sink()),
            &format!(
                "sink_properties=device.description={}",
                target.description()
            ),
        ],
    ))
}

/// The pactl calls of [`connect`], for previews.
pub fn connect_invocations(options: &Options, target: Target) -> Result<Vec<Invocation>, Error> {
    Ok(vec![list_modules(), load_invocation(options, target)?])
}

/// The pactl calls of [`disconnect`], for previews. The module number is only
/// known once the modules were listed.
pub fn disconnect_invocations() -> Vec<Invocation> {
    vec![list_modules(), unload("<module>")]
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Connected {
    Created(Tunnel),
    /// The tunnel was already loaded; nothing was changed.
    Existing(Tunnel),
}

impl Connected {
    pub fn tunnel(&self) -> &Tunnel {
        match self {
            Self::Created(tunnel) | Self::Existing(tunnel) => tunnel,
        }
    }
}

/// Load a tunnel sink for `target` into the sound server of this computer,
/// unless it is there already. The default sink is left alone.
pub async fn connect(options: &Options, target: Target) -> Result<Connected, Error> {
    let load = load_invocation(options, target)?;
    let sink_name = target.local_sink();
    let find = |tunnels: Vec<Tunnel>| {
        tunnels
            .into_iter()
            .find(|tunnel| tunnel.sink_name == sink_name)
    };
    if let Some(existing) = find(tunnels(options).await?) {
        return Ok(Connected::Existing(existing));
    }
    let printed = options.pactl().run(&load).await?;
    let tunnel = match printed.trim().parse() {
        Ok(module) => Tunnel {
            module,
            sink_name,
            server: options.server(target.place),
        },
        // Not every server prints the module number.
        Err(_) => find(tunnels(options).await?).ok_or_else(|| {
            Error::Unexpected("the tunnel module is not listed after loading it".into())
        })?,
    };
    Ok(Connected::Created(tunnel))
}

/// How long the sound server of this computer may take until the output of a
/// new tunnel exists. PipeWire creates it only once it has reached the room's
/// server, which took several seconds where it was tried.
pub const OUTPUT_WAIT: Duration = Duration::from_secs(15);
const OUTPUT_POLL: Duration = Duration::from_millis(300);

fn list_outputs() -> Invocation {
    Invocation::new(None, &["list", "short", "sinks"])
}

/// Whether the sound server of this computer has an output of that name.
/// Loading the tunnel module does not mean it has: see [`OUTPUT_WAIT`].
pub async fn output_exists(options: &Options, sink_name: &str) -> Result<bool, Error> {
    let printed = options.pactl().run(&list_outputs()).await?;
    Ok(printed
        .lines()
        .any(|line| line.split('\t').nth(1) == Some(sink_name)))
}

/// Wait until the output of a tunnel exists, at most `wait`. `false` when it
/// did not appear or cannot be asked for.
pub async fn wait_for_output(options: &Options, sink_name: &str, wait: Duration) -> bool {
    let deadline = tokio::time::Instant::now() + wait;
    loop {
        match output_exists(options, sink_name).await {
            Ok(true) => return true,
            Err(_) => return false,
            Ok(false) => {}
        }
        if tokio::time::Instant::now() + OUTPUT_POLL > deadline {
            return false;
        }
        tokio::time::sleep(OUTPUT_POLL).await;
    }
}

/// Unload the tunnel for `target`, or every tunnel with `None`. Returns what
/// was unloaded.
pub async fn disconnect(options: &Options, target: Option<Target>) -> Result<Vec<Tunnel>, Error> {
    let sink_name = target.map(Target::local_sink);
    let pactl = options.pactl();
    let mut removed = Vec::new();
    for tunnel in tunnels(options).await? {
        if sink_name
            .as_ref()
            .is_none_or(|name| *name == tunnel.sink_name)
        {
            pactl.run(&unload(&tunnel.module.to_string())).await?;
            removed.push(tunnel);
        }
    }
    Ok(removed)
}

/// Unload the tunnels with the given local sink names without a runtime, for
/// the moment the process exits.
pub fn disconnect_blocking(options: &Options, sink_names: &[String]) -> Result<Vec<Tunnel>, Error> {
    let pactl = options.pactl();
    let mut removed = Vec::new();
    for tunnel in tunnels_in(&pactl.run_blocking(&list_modules())?) {
        if sink_names.contains(&tunnel.sink_name) {
            pactl.run_blocking(&unload(&tunnel.module.to_string()))?;
            removed.push(tunnel);
        }
    }
    Ok(removed)
}

/// A running `pactl subscribe` on one host. Dropping it stops pactl.
pub struct Subscription {
    lines: Lines<BufReader<ChildStdout>>,
    _child: Child,
}

/// Listen for changes on the host of `place`.
pub fn subscribe(options: &Options, place: Place) -> Result<Subscription, Error> {
    let server = options.server(place).ok_or(Error::NoHost(place))?;
    let mut child = options
        .pactl()
        .spawn(&Invocation::new(Some(&server), &["subscribe"]))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| Error::Unexpected("pactl subscribe has no output".into()))?;
    Ok(Subscription {
        lines: BufReader::new(stdout).lines(),
        _child: child,
    })
}

impl Subscription {
    async fn next_state_event(&mut self) -> bool {
        while let Ok(Some(line)) = self.lines.next_line().await {
            if parse::is_state_event(&line) {
                return true;
            }
        }
        false
    }

    /// Wait until a sink, module or sink input changed and the burst around
    /// it is over: no further event for `quiet`, or ten times that in total.
    /// `false` when the subscription ended instead.
    pub async fn changed(&mut self, quiet: Duration) -> bool {
        if !self.next_state_event().await {
            return false;
        }
        let limit = tokio::time::Instant::now() + quiet * 10;
        while tokio::time::Instant::now() < limit {
            match tokio::time::timeout(quiet, self.next_state_event()).await {
                Ok(true) => {}
                // Ended during the burst: report the change, then the end.
                Ok(false) | Err(_) => break,
            }
        }
        true
    }
}

#[cfg(test)]
mod tests;
