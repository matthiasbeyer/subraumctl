//! The pactl side of `subraumctl audio`: reading the room sound servers,
//! tunnels from this computer and the soundboard volume. Mute, attach and the
//! music volume go over MQTT instead.

use eyre::{Result, WrapErr};
use serde_json::{Value, json};

use crate::audio::{
    self, Connected, Invocation, Options, Place, PlaceState, Reading, SinkState, Stream, Target,
    Tunnel,
};
use crate::cli::{AudioCommand, GlobalArgs};
use crate::output::DryRun;

pub async fn run(global: &GlobalArgs, command: AudioCommand) -> Result<()> {
    let options = Options::from(global);
    match command {
        AudioCommand::Status { room } => {
            let places = match room {
                Some(room) => vec![Place::Room(room)],
                None => Place::ALL.to_vec(),
            };
            status(global, &options, &places).await
        }
        AudioCommand::Connect { target } => connect(global, &options, target).await,
        AudioCommand::Disconnect { target, .. } => disconnect(global, &options, target).await,
        AudioCommand::Connections => connections(global, &options).await,
        AudioCommand::SoundboardVolume {
            room,
            percent,
            raise_maximum,
        } => soundboard_volume(global, &options, room, percent, raise_maximum).await,
        _ => unreachable!("the other audio commands are MQTT publishes"),
    }
}

fn dry_run(global: &GlobalArgs, options: &Options, invocations: &[Invocation]) -> Result<()> {
    let program = options.pactl.display().to_string();
    for invocation in invocations {
        DryRun::local(&program, &invocation.arguments()).print(global.json, global.quiet)?;
    }
    Ok(())
}

async fn status(global: &GlobalArgs, options: &Options, places: &[Place]) -> Result<()> {
    if global.dry_run {
        let invocations: Vec<_> = places
            .iter()
            .flat_map(|place| audio::read_invocations(options, *place))
            .collect();
        return dry_run(global, options, &invocations);
    }
    // All hosts at once: one that is switched off costs a full timeout.
    let tasks: Vec<_> = places
        .iter()
        .map(|place| {
            let (options, place) = (options.clone(), *place);
            tokio::spawn(async move { audio::read(&options, place).await })
        })
        .collect();
    let mut readings = Vec::new();
    for (place, task) in places.iter().zip(tasks) {
        readings.push((*place, task.await.wrap_err("audio read did not finish")??));
    }

    if global.json {
        let mut rooms = Vec::new();
        let mut output = json!({});
        for (place, reading) in &readings {
            let entry = reading_json(options, *place, reading);
            match place {
                Place::Room(_) => rooms.push(entry),
                Place::Master => output["master"] = entry,
            }
        }
        output["rooms"] = Value::Array(rooms);
        println!("{}", serde_json::to_string(&output)?);
    } else if !global.quiet {
        let host_of = |place: Place| options.hosts.get(place).unwrap_or("—");
        let width = readings
            .iter()
            .map(|(place, _)| host_of(*place).chars().count())
            .max()
            .unwrap_or(0)
            .max(4);
        println!(
            "{:<7} {:<width$} {:<10} {:<10} ATTACHED",
            "ROOM", "HOST", "MUSIC", "SOUNDBOARD"
        );
        for (place, reading) in &readings {
            let host = host_of(*place);
            match reading {
                Reading::NoHost => println!("{:<7} {host:<width$} no host", place.as_str()),
                Reading::Unreachable(reason) => {
                    println!(
                        "{:<7} {host:<width$} host unreachable: {}",
                        place.as_str(),
                        crate::output::escape_control(reason)
                    );
                }
                Reading::Known(state) => println!(
                    "{:<7} {host:<width$} {:<10} {:<10} {}",
                    place.as_str(),
                    sink_text(state.music.sink),
                    sink_text(state.soundboard.sink),
                    match place {
                        Place::Room(_) if state.attached() => "yes",
                        Place::Room(_) => "no",
                        Place::Master => "—",
                    }
                ),
            }
        }
    }
    Ok(())
}

async fn soundboard_volume(
    global: &GlobalArgs,
    options: &Options,
    room: audio::AudioRoom,
    percent: u8,
    raise_maximum: bool,
) -> Result<()> {
    eyre::ensure!(
        percent <= 100 || raise_maximum,
        "volume above 100 percent needs --raise-maximum"
    );
    let invocation = audio::soundboard_volume_invocation(options, room, percent, raise_maximum)?;
    if global.dry_run {
        return dry_run(global, options, &[invocation]);
    }
    audio::set_soundboard_volume(options, room, percent, raise_maximum).await?;
    let place = Place::Room(room);
    let sink = Stream::Soundboard.sink(place);
    if global.json {
        println!(
            "{}",
            serde_json::to_string(&json!({
                "status": "set",
                "room": room.as_str(),
                "host": options.hosts.get(place),
                "sink": sink,
                "volume": percent,
            }))?
        );
    } else if !global.quiet {
        println!("set {sink} to {percent}%");
    }
    Ok(())
}

fn sink_text(sink: Option<SinkState>) -> String {
    match sink {
        Some(sink) if sink.muted => format!("{}% muted", sink.volume),
        Some(sink) => format!("{}%", sink.volume),
        None => "no sink".to_string(),
    }
}

fn reading_json(options: &Options, place: Place, reading: &Reading) -> Value {
    let mut entry = json!({ "host": options.hosts.get(place) });
    if let Place::Room(room) = place {
        entry["room"] = json!(room.as_str());
    }
    match reading {
        Reading::NoHost => entry["status"] = json!("no_host"),
        Reading::Unreachable(reason) => {
            entry["status"] = json!("unreachable");
            entry["error"] = json!(reason);
        }
        Reading::Known(state) => {
            entry["status"] = json!("ok");
            entry["music"] = stream_json(place, Stream::Music, state);
            entry["soundboard"] = stream_json(place, Stream::Soundboard, state);
            if matches!(place, Place::Room(_)) {
                entry["attached"] = json!(state.attached());
            }
        }
    }
    entry
}

fn stream_json(place: Place, stream: Stream, state: &PlaceState) -> Value {
    let state = match stream {
        Stream::Music => state.music,
        Stream::Soundboard => state.soundboard,
    };
    let mut value = json!({
        "sink": stream.sink(place),
        "volume": state.sink.map(|sink| sink.volume),
        "muted": state.sink.map(|sink| sink.muted),
    });
    // The master sends; only rooms have receivers.
    if matches!(place, Place::Room(_)) {
        value["receiver"] = json!(state.receiver);
    }
    value
}

fn tunnel_json(tunnel: &Tunnel) -> Value {
    json!({
        "sink_name": tunnel.sink_name,
        "remote_sink": tunnel.remote_sink(),
        "target": tunnel.target().map(|target| target.to_string()),
        "server": tunnel.server,
        "module": tunnel.module,
    })
}

fn tunnel_text(tunnel: &Tunnel) -> String {
    format!(
        "{} -> {} on {} (module {})",
        tunnel.sink_name,
        tunnel.remote_sink(),
        tunnel.server.as_deref().unwrap_or("an unknown server"),
        tunnel.module
    )
}

async fn connect(global: &GlobalArgs, options: &Options, target: Target) -> Result<()> {
    if global.dry_run {
        return dry_run(
            global,
            options,
            &audio::connect_invocations(options, target)?,
        );
    }
    let connected = audio::connect(options, target).await?;
    let status = match connected {
        Connected::Created(_) => "connected",
        Connected::Existing(_) => "already connected",
    };
    let tunnel = connected.tunnel();
    // The module is loaded at once; the output follows when the sound server
    // has reached the room.
    let ready = audio::wait_for_output(options, &tunnel.sink_name, audio::OUTPUT_WAIT).await;
    if global.json {
        let mut value = tunnel_json(tunnel);
        value["status"] = json!(status.replace(' ', "_"));
        value["description"] = json!(target.description());
        value["output_ready"] = json!(ready);
        println!("{}", serde_json::to_string(&value)?);
    } else if !global.quiet {
        println!("{status}: {}", tunnel_text(tunnel));
        if !ready {
            println!(
                "warning: the output {} has not appeared after {} s: the sound server of this computer may not reach the room. Check `pactl list short sinks`.",
                tunnel.sink_name,
                audio::OUTPUT_WAIT.as_secs()
            );
        }
        println!(
            "The default output is unchanged: choose the output {} (shown as {}) for each application that should play there.",
            tunnel.sink_name,
            target.description()
        );
        println!(
            "A volume control may hide it: in KDE Plasma switch on \"Show virtual devices\" in the applet's menu."
        );
        println!(
            "Everything played to it is audible in the room. Remove it with: subraumctl audio disconnect {target}"
        );
    }
    Ok(())
}

async fn disconnect(global: &GlobalArgs, options: &Options, target: Option<Target>) -> Result<()> {
    if global.dry_run {
        return dry_run(global, options, &audio::disconnect_invocations());
    }
    let removed = audio::disconnect(options, target).await?;
    if global.json {
        println!(
            "{}",
            serde_json::to_string(&json!({
                "status": "disconnected",
                "removed": removed.iter().map(tunnel_json).collect::<Vec<_>>(),
            }))?
        );
    } else if !global.quiet {
        for tunnel in &removed {
            println!("disconnected: {}", tunnel_text(tunnel));
        }
        if removed.is_empty() {
            match target {
                Some(target) => println!("no tunnel to {target} is loaded"),
                None => println!("no subraumctl tunnels are loaded"),
            }
        }
    }
    Ok(())
}

async fn connections(global: &GlobalArgs, options: &Options) -> Result<()> {
    if global.dry_run {
        return dry_run(global, options, &audio::disconnect_invocations()[..1]);
    }
    let tunnels = audio::tunnels(options).await?;
    for tunnel in &tunnels {
        if global.json {
            println!("{}", serde_json::to_string(&tunnel_json(tunnel))?);
        } else if !global.quiet {
            println!("{}", tunnel_text(tunnel));
        }
    }
    if tunnels.is_empty() && !global.json && !global.quiet {
        println!("no subraumctl tunnels are loaded");
    }
    Ok(())
}
