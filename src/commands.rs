//! CLI command implementations.

use std::collections::HashMap;
use std::io::Write;
use std::path::Path;
use std::time::{Duration, Instant};

use clap::{CommandFactory, ValueEnum};
use eyre::{Result, WrapErr, ensure, eyre};
use serde_json::json;
use tokio::time::Instant as Deadline;

use crate::action::{
    Action, ControlCommand, SmoothieRelay, TOPIC_ALERT_CONDITION, TOPIC_SMOOTHIE_PREFIX,
    TOPIC_WHITE_LIGHT_STATUS_PREFIX,
};
use crate::cli::{
    AlertCommand, AudioCommand, Cli, CliCommand, CompletionsArgs, GlobalArgs, ManArgs, MonitorArgs,
    MonitorKind, MusicCommand, PublishArgs, SmoothieCommand, SubscribeArgs, SystemCommand, TuiArgs,
    WhiteLightCommand,
};
use crate::color::{Theme, ThemeRole, parse_color};
use crate::decode::{parse_alert, parse_bool};
use crate::mqtt::{self, MqttOptions, Session};
use crate::output::{self, DryRun};
use crate::smoothiesaur::{
    FLOW_TOPIC, LASER_TOPIC, RELAY_TOPIC_PREFIX, SAFETY_TOPIC, SmoothieStatus, TEMP_TOPICS,
};
use crate::tui::{self, TuiOptions};
use crate::white_light;

/// Ends the process with this status and without an error line: the command
/// worked and the status is its answer, as with `network status` outside the
/// subraum.
#[derive(Debug)]
pub struct ExitStatus(pub u8);

impl std::fmt::Display for ExitStatus {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "exit status {}", self.0)
    }
}

impl std::error::Error for ExitStatus {}

/// `network status` when no probe target answered.
pub const EXIT_NETWORK_OUTSIDE: u8 = 3;
/// `network status` when detection is off or has nothing to probe.
pub const EXIT_NETWORK_UNKNOWN: u8 = 4;

pub async fn run(cli: Cli) -> Result<()> {
    let is_tui = matches!(&cli.command, &CliCommand::Tui(_));
    if !is_tui {
        crate::logging::init_cli(cli.global.verbose, cli.global.quiet);
    }

    let global = cli.resolved_global();
    match cli.command {
        #[cfg(feature = "strichliste")]
        CliCommand::Strichliste(args) => crate::strichliste_cli::run(&global, args.command).await,
        #[cfg(feature = "mcp")]
        CliCommand::Mcp(args) => crate::mcp::run(args, &global).await,
        #[cfg(feature = "self-update")]
        CliCommand::Update(args) => crate::update_cli::run(&global, args).await,
        CliCommand::Dmx(args) => {
            let command = ControlCommand::Dmx {
                group: args.group,
                animation: args.animation,
            };
            execute_command(&global, &command).await
        }
        CliCommand::WhiteLight(args) => match args.command {
            WhiteLightCommand::Apply(apply) => {
                let cells = if apply.all {
                    white_light::ids().map(str::to_string).collect()
                } else {
                    apply.cells
                };
                let command = ControlCommand::WhiteLight {
                    warm: apply.warm,
                    cold: apply.cold,
                    cells,
                };
                execute_command(&global, &command).await
            }
            WhiteLightCommand::Cells => print_cells(global.json, global.quiet),
            WhiteLightCommand::Status(status) => white_light_status(&global, status.watch).await,
        },
        CliCommand::Outlet(args) => {
            let command = ControlCommand::Outlet {
                outlet: args.outlet,
                on: args.state.is_on(),
            };
            execute_command(&global, &command).await
        }
        CliCommand::Audio(args) => {
            let command = match args.command {
                #[cfg(feature = "audio-pulse")]
                command @ (AudioCommand::Status { .. }
                | AudioCommand::SoundboardVolume { .. }
                | AudioCommand::Connect { .. }
                | AudioCommand::Disconnect { .. }
                | AudioCommand::Connections) => {
                    return crate::audio_cli::run(&global, command).await;
                }
                AudioCommand::Mute { room } => ControlCommand::AudioMute { room, muted: true },
                AudioCommand::Unmute { room } => ControlCommand::AudioMute { room, muted: false },
                AudioCommand::Attach { room } => ControlCommand::AudioDetach {
                    room,
                    detached: false,
                },
                AudioCommand::Detach { room } => ControlCommand::AudioDetach {
                    room,
                    detached: true,
                },
                AudioCommand::Volume {
                    room,
                    percent,
                    raise_maximum,
                } => {
                    ensure!(
                        percent <= 100 || raise_maximum,
                        "volume above 100 percent needs --raise-maximum"
                    );
                    ControlCommand::AudioVolume { room, percent }
                }
            };
            execute_command(&global, &command).await
        }
        CliCommand::Alert(args) => match args.command {
            AlertCommand::Radiation { target } => {
                execute_command(&global, &ControlCommand::Radiation { target }).await
            }
            AlertCommand::Sob { sound } => {
                execute_command(&global, &ControlCommand::Sob { sound }).await
            }
            AlertCommand::Status { watch } => alert_led(&global, watch).await,
        },
        CliCommand::System(args) => match args.command {
            SystemCommand::Telinit { state } => {
                execute_command(&global, &ControlCommand::Telinit { on: state.is_on() }).await
            }
        },
        CliCommand::Smoothiesaur(args) => match args.command {
            SmoothieCommand::Relay { relay, state } => {
                execute_command(
                    &global,
                    &ControlCommand::SmoothieRelay {
                        relay,
                        on: state.is_on(),
                    },
                )
                .await
            }
            SmoothieCommand::Laser { power } => {
                execute_command(&global, &ControlCommand::SmoothieLaser { power }).await
            }
            SmoothieCommand::Zero => {
                execute_command(&global, &ControlCommand::SmoothieLaserZero).await
            }
            SmoothieCommand::Status { watch } => smoothie_status(&global, watch).await,
        },
        CliCommand::Status => status(&global).await,
        #[cfg(feature = "netdetect")]
        CliCommand::Network(args) => match args.command {
            crate::cli::NetworkCommand::Status => network_status(&global).await,
        },
        CliCommand::Heizung(args) => heizung(&global, args.command).await,
        CliCommand::Pizzamat(args) => pizzamat(&global, args.command).await,
        CliCommand::Soundboard(args) => soundboard(&global, args.command).await,
        #[cfg(feature = "user")]
        CliCommand::Presence(args) => crate::presence_cli::run(&global, args.command).await,
        CliCommand::Climate(args) => climate(&global, args.command).await,
        CliCommand::Power(args) => power(&global, args.command).await,
        CliCommand::Music(args) => music(&global, args.command).await,
        CliCommand::Publish(args) => publish(&global, args).await,
        CliCommand::Subscribe(args) => subscribe_command(&global, args).await,
        CliCommand::Monitor(args) => monitor(&global, args).await,
        CliCommand::Tui(args) => run_tui(global.clone(), args).await,
        #[cfg(feature = "config")]
        CliCommand::Config(args) => crate::config_cli::run(&global, args.command),
        CliCommand::Man(args) => render_man(args),
        CliCommand::Completions(args) => render_completions(args),
    }
}

async fn climate(global: &GlobalArgs, command: crate::cli::ClimateCommand) -> Result<()> {
    let crate::cli::ClimateCommand::Status {
        mode,
        watch,
        interval,
    } = command;
    let options = crate::influx::Options::from(global);
    if global.dry_run {
        let query = crate::climate::query(mode, crate::influx::now_ms()?);
        return influx_dry_run(global, &options, crate::climate::DATABASE, &query);
    }
    // One client for the whole invocation: --watch reuses its connection.
    let client = crate::influx::Client::new(options)?;
    let shutdown = tokio::signal::ctrl_c();
    tokio::pin!(shutdown);
    loop {
        let snapshot = tokio::select! {
            result = crate::climate::read(&client, mode) => result?,
            result = &mut shutdown => { result?; return Ok(()); }
        };
        if global.json {
            println!("{}", snapshot.json());
        } else if !global.quiet {
            println!("Climate — {}", mode.label());
            if snapshot.rooms.is_empty() {
                println!("No climate data");
            }
            for room in &snapshot.rooms {
                let age = |time: Option<u64>| {
                    time.map(|t| {
                        format!(
                            " ({}s old)",
                            snapshot.queried_at_ms.saturating_sub(t) / 1000
                        )
                    })
                    .unwrap_or_default()
                };
                println!(
                    "{}: {}{}, {}{}",
                    room.location,
                    temp_text(room.temperature_celsius),
                    age(room.temperature_time_ms),
                    opt_percent(room.humidity_percent),
                    age(room.humidity_time_ms)
                );
            }
        }
        if !watch {
            return Ok(());
        }
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(interval)) => {},
            result = &mut shutdown => { result?; return Ok(()); }
        }
    }
}

fn influx_dry_run(
    global: &GlobalArgs,
    options: &crate::influx::Options,
    database: &str,
    query: &str,
) -> Result<()> {
    DryRun::http(
        "GET",
        &options.url,
        serde_json::json!({"db": database, "q": query, "epoch": "ms"}),
    )
    .print(global.json, global.quiet)
}

async fn power(global: &GlobalArgs, command: crate::cli::PowerCommand) -> Result<()> {
    let crate::cli::PowerCommand::Status {
        mode,
        watch,
        interval,
    } = command;
    let options = crate::influx::Options::from(global);
    if global.dry_run {
        let query = crate::power::query(mode, crate::influx::now_ms()?);
        return influx_dry_run(global, &options, crate::power::DATABASE, &query);
    }
    // One client for the whole invocation: --watch reuses its connection.
    let client = crate::influx::Client::new(options)?;
    let shutdown = tokio::signal::ctrl_c();
    tokio::pin!(shutdown);
    loop {
        let snapshot = tokio::select! {
            result = crate::power::read(&client, mode) => result?,
            result = &mut shutdown => { result?; return Ok(()); }
        };
        if global.json {
            println!("{}", snapshot.json());
        } else if !global.quiet {
            use crate::power::format_watts;
            let age = snapshot.sample_time_ms.map_or(String::new(), |t| {
                format!(
                    " ({}s old)",
                    snapshot.queried_at_ms.saturating_sub(t) / 1000
                )
            });
            println!("Power — {}{age}", mode.label());
            println!(
                "L1: {}, L2: {}, L3: {}, Total: {}",
                format_watts(snapshot.l1_watts),
                format_watts(snapshot.l2_watts),
                format_watts(snapshot.l3_watts),
                format_watts(snapshot.total_watts)
            );
        }
        if !watch {
            return Ok(());
        }
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(interval)) => {},
            result = &mut shutdown => { result?; return Ok(()); }
        }
    }
}

async fn music(global: &GlobalArgs, command: MusicCommand) -> Result<()> {
    use crate::music::{self, Outcome, Request};

    let options = music::Options::from(global);
    match command {
        MusicCommand::Stations => {
            for station in music::STATIONS {
                if global.json {
                    println!(
                        "{}",
                        serde_json::to_string(&serde_json::json!({
                            "station": station.id,
                            "name": station.name,
                        }))?
                    );
                } else if !global.quiet {
                    println!("{:<16} {}", station.id, station.name);
                }
            }
            Ok(())
        }
        MusicCommand::Status { watch, interval } => {
            let shutdown = tokio::signal::ctrl_c();
            tokio::pin!(shutdown);
            // --watch polls on one MPD connection.
            let mut client = music::Client::new(options.clone());
            loop {
                if global.dry_run {
                    return DryRun::mpd(&options.address, &Request::Status.command_preview())
                        .print(global.json, global.quiet);
                }
                let outcome = tokio::select! {
                    result = client.execute(&Request::Status, false) => result?,
                    result = &mut shutdown => { result?; return Ok(()); }
                };
                if let Outcome::Status(status) = outcome {
                    print_music_status(&status, global.json, global.quiet)?;
                }
                if !watch {
                    return Ok(());
                }
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_secs(interval)) => {},
                    result = &mut shutdown => { result?; return Ok(()); }
                }
            }
        }
        _ => {
            let request = match command {
                MusicCommand::Play => Request::Play,
                MusicCommand::Pause => Request::Pause,
                MusicCommand::Next => Request::Next,
                MusicCommand::Previous => Request::Previous,
                MusicCommand::Station { station } => Request::Station(station),
                MusicCommand::Status { .. } | MusicCommand::Stations => unreachable!(),
            };
            if global.dry_run {
                return DryRun::mpd(&options.address, &request.command_preview())
                    .print(global.json, global.quiet);
            }
            let outcome = music::execute(&options, &request, false).await?;
            if global.json {
                println!("{}", serde_json::to_string(&outcome.json())?);
            } else if !global.quiet {
                println!("music: {} sent", request.command_preview());
            }
            Ok(())
        }
    }
}

fn print_music_status(
    status: &crate::music::PlaybackStatus,
    json: bool,
    quiet: bool,
) -> Result<()> {
    if json {
        println!("{}", serde_json::to_string(&status.json())?);
    } else if !quiet {
        println!("Music — {}", status.state_label());
        println!("{}", status.display_title());
        let time = status.time_label();
        if !time.is_empty() {
            if let Some(volume) = status.volume {
                println!("{time}   volume {volume}");
            } else {
                println!("{time}");
            }
        } else if let Some(volume) = status.volume {
            println!("volume {volume}");
        }
    }
    Ok(())
}

async fn heizung(global: &GlobalArgs, command: crate::cli::HeizungCommand) -> Result<()> {
    use crate::cli::HeizungCommand;
    use crate::heizung::{Options, Request, Room, transport};

    let (request, watch, interval) = match command {
        HeizungCommand::Rooms => {
            for room in Room::ALL {
                if global.json {
                    println!("{}", serde_json::json!({"room": room.name()}));
                } else if !global.quiet {
                    println!("{}", room.name());
                }
            }
            return Ok(());
        }
        HeizungCommand::Status {
            rooms,
            watch,
            interval,
        } => (Request::get(rooms)?, watch, interval),
        HeizungCommand::Set {
            rooms,
            temperature,
            all,
            duration,
        } => (
            Request::set(
                if all { Room::ALL.to_vec() } else { rooms },
                temperature,
                duration,
            )?,
            false,
            0,
        ),
    };
    if global.dry_run {
        return DryRun::amqp(
            "cmd",
            "heizung",
            serde_json::json!({"cmd": "heizung", "args": request.args(), "user": global.user_name()}),
        )
        .print(global.json, global.quiet);
    }
    // Watching reuses one connection; it is only opened by the first request.
    let options = Options::from(global);
    let client = transport::client(&options);
    let shutdown = tokio::signal::ctrl_c();
    tokio::pin!(shutdown);
    loop {
        let operation = transport::execute_with(&client, &options, &request, false);
        tokio::pin!(operation);
        let result = if watch {
            tokio::select! {
                result = &mut operation => result?,
                signal = &mut shutdown => {
                    signal?;
                    // Finish the bounded exchange so its private queue is closed.
                    let _ = operation.await;
                    client.close().await;
                    return Ok(());
                }
            }
        } else {
            operation.await?
        };
        if global.json {
            println!("{result}");
        } else if !global.quiet {
            if result["acknowledged"] == true {
                println!("heizung: acknowledged {}", request.args());
            } else if let Some(rooms) = result["rooms"].as_array() {
                for room in rooms {
                    let seconds = room["remaining_seconds"].as_u64().unwrap_or_default();
                    println!(
                        "{}: target {:.1} °C, {:02}:{:02}:{:02} remaining",
                        room["room"].as_str().unwrap_or("?"),
                        room["target_celsius"].as_f64().unwrap_or_default(),
                        seconds / 3600,
                        seconds / 60 % 60,
                        seconds % 60
                    );
                }
            }
        }
        if !watch {
            client.close().await;
            return Ok(());
        }
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_secs(interval)) => {},
            result = &mut shutdown => {
                client.close().await;
                result?;
                return Ok(());
            }
        }
    }
}

async fn pizzamat(global: &GlobalArgs, command: crate::cli::PizzamatCommand) -> Result<()> {
    use crate::cli::PizzamatCommand as Command;
    use crate::pizzamat::{Operation, Options, Request, transport};

    let (operation, fields) = match command {
        Command::Status => (Operation::List, vec![]),
        Command::Services => (Operation::Services, vec![]),
        Command::Start { service } => (Operation::Init, vec![service]),
        Command::Join => (Operation::Join, vec![]),
        Command::Add { food } => (Operation::Add, vec![food.join(" ")]),
        Command::Remove { food } => (Operation::Remove, vec![food.join(" ")]),
        Command::Clear => (Operation::Clear, vec![]),
        Command::Commit => (Operation::Commit, vec![]),
        Command::Lock => (Operation::Lock, vec![]),
        Command::Unlock => (Operation::Unlock, vec![]),
        Command::Reset => (Operation::Reset, vec![]),
        Command::SetDefault { service, food } => {
            (Operation::SetDefault, vec![service, food.join(" ")])
        }
        Command::ServiceAdd {
            name,
            display_name,
            description,
            order_url,
            menu_url,
        } => (
            Operation::ServiceAdd,
            vec![name, display_name, description, order_url, menu_url],
        ),
        Command::ServiceRemove { service } => (Operation::ServiceRemove, vec![service]),
    };
    let mut options = Options::from(global);
    if options.user.trim().is_empty() {
        // Reads are not tied to a person; orders are.
        ensure!(
            operation.read_only(),
            "set your Pizzamat identity with --pizzamat-user or SUBRAUMCTL_PIZZAMAT_USER"
        );
        options.user = global.user_name().into();
    }
    let request = Request::new(operation, &options.user, &fields)?;
    if global.dry_run {
        let command = request.command(options.debug);
        return DryRun::amqp(
            "cmd",
            &command,
            json!({"cmd": command, "args": request.args, "user": request.user}),
        )
        .print(global.json, global.quiet);
    }
    let result = transport::execute(&options, &request, false).await?;
    if global.json {
        println!(
            "{}",
            json!({"command": result["command"], "message": result["message"]})
        );
    } else if !global.quiet {
        println!(
            "{}",
            output::escape_control_lines(result["message"].as_str().unwrap_or_default())
        );
    }
    Ok(())
}

fn soundboard_options(global: &GlobalArgs) -> crate::soundboard::Options {
    crate::soundboard::Options {
        amqp_url: global.services.soundboard.soundboard_amqp_url.clone(),
        user: global.user_name().to_owned(),
        timeout: Duration::from_secs(global.services.soundboard.soundboard_timeout),
    }
}

async fn soundboard(global: &GlobalArgs, command: crate::cli::SoundboardCommand) -> Result<()> {
    use crate::cli::SoundboardCommand as Command;
    use crate::soundboard::{Request, Response, transport};

    let request = match command {
        Command::Search { query } => Request::search(query)?,
        Command::Play { sample } => Request::play(sample)?,
    };
    if global.dry_run {
        return DryRun::amqp(
            "cmd",
            request.command(),
            json!({"cmd": request.command(), "args": request.args(), "user": global.user_name()}),
        )
        .print(global.json, global.quiet);
    }
    match transport::execute(&soundboard_options(global), &request, false).await? {
        Response::Search { matches, truncated } => {
            if global.json {
                println!("{}", json!({"matches": matches, "truncated": truncated}));
            } else if !global.quiet {
                for sample in &matches {
                    println!("{}", output::escape_control(sample));
                }
                if matches.is_empty() {
                    println!("No matching samples.");
                }
                if truncated {
                    println!("(more matches exist; narrow the search)");
                }
            }
        }
        // The broker accepted the command; the service sends no reply.
        Response::PlayPublished => {
            if global.json {
                println!("{}", json!({"published": true, "sample": request.args()}));
            } else if !global.quiet {
                println!(
                    "soundboard: sent {} (playback is not confirmed)",
                    output::escape_control(request.args())
                );
            }
        }
        Response::DryRun { .. } => {}
    }
    Ok(())
}

fn options_from_global(global: &GlobalArgs) -> MqttOptions {
    let mut options = MqttOptions::new(global.broker.clone());
    if let Some(client_id) = &global.client_id {
        options.client_id = client_id.clone();
    }
    options.username = global.username.clone();
    options.password = global.password.clone();
    options.keep_alive = Duration::from_secs(global.keep_alive);
    options.connect_timeout = Duration::from_secs(global.connect_timeout);
    options.clean_session = !global.no_clean_session;
    options
}

fn wait_deadline(seconds: u64) -> Deadline {
    // The CLI range-checks --wait, so this neither overflows nor means
    // "forever": one-shot reads always end.
    Deadline::now() + Duration::from_secs(seconds.clamp(1, 86400))
}

async fn execute_command(global: &GlobalArgs, command: &ControlCommand) -> Result<()> {
    let actions = command.expand(
        &global.services.smoothiesaur.smoothiesaur_url,
        global.user_name(),
    )?;

    if global.dry_run {
        for action in &actions {
            DryRun::from(action).print(global.json, global.quiet)?;
        }
        return Ok(());
    }

    let mut mqtt_actions = Vec::new();
    let mut http_actions = Vec::new();
    for action in actions {
        match action {
            Action::Publish {
                topic,
                payload,
                retain,
            } => mqtt_actions.push((topic, payload, retain)),
            Action::Http { url, body } => http_actions.push((url, body)),
        }
    }

    if !mqtt_actions.is_empty() {
        let options = options_from_global(global);
        let json = global.json;
        let quiet = global.quiet;
        let session = Session::connect(&options).await?;
        let mut result: Result<()> = Ok(());
        for (topic, payload, retain) in mqtt_actions {
            result = match session.publish(&topic, &payload, retain).await {
                Ok(()) => output::print_published(&topic, &payload, retain, json, quiet),
                Err(err) => Err(err.into()),
            };
            if result.is_err() {
                break;
            }
        }
        session.disconnect().await;
        result?;
    }

    if !http_actions.is_empty() {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(5))
            .build()?;
        for (url, body) in http_actions {
            let response = client
                .post(&url)
                .header("Content-Type", "text/plain; charset=utf-8")
                .body(body.clone())
                .send()
                .await
                .map_err(|error| crate::http::http_failure("smoothiesaur", &url, &error))?;
            if !response.status().is_success() {
                let reason = format!("HTTP {}", response.status().as_u16());
                crate::http::log_failed_url("smoothiesaur", &url, &reason);
                return Err(eyre!("smoothiesaur returned {reason}"));
            }
            output::print_http_sent(&url, &body, global.json, global.quiet)?;
        }
    }

    Ok(())
}

/// Print or collect messages until the deadline, `max_count` messages or an
/// interrupt. A lost connection is an error.
async fn stream_messages<F>(
    options: &MqttOptions,
    topics: &[String],
    deadline: Option<Deadline>,
    max_count: Option<usize>,
    mut on_message: F,
) -> Result<usize>
where
    F: FnMut(&str, &str) -> Result<()>,
{
    let mut session = Session::open(options, topics).await?;
    let mut seen = 0usize;
    let result = async {
        while max_count.is_none_or(|max| seen < max) {
            let Some(message) = session.next(deadline).await? else {
                break;
            };
            on_message(message.topic(), &message.payload_str())?;
            seen += 1;
        }
        Ok(seen)
    }
    .await;
    session.disconnect().await;
    result
}

/// Stream until the deadline or an interrupt; the message count is irrelevant.
async fn watch_messages<F>(
    options: &MqttOptions,
    topics: &[String],
    deadline: Option<Deadline>,
    on_message: F,
) -> Result<()>
where
    F: FnMut(&str, &str) -> Result<()>,
{
    stream_messages(options, topics, deadline, None, on_message)
        .await
        .map(drop)
}

/// A one-shot read of retained status: it returns once all `expected` topics
/// arrived or the broker has nothing more to send, at the latest after
/// `--wait`.
async fn collect_messages(
    options: &MqttOptions,
    topics: &[String],
    expected: &[String],
    wait: u64,
) -> Result<Vec<(String, String)>> {
    let messages = mqtt::read(options, topics, expected, wait_deadline(wait)).await?;
    Ok(messages
        .iter()
        .map(|message| {
            (
                message.topic().to_string(),
                message.payload_str().into_owned(),
            )
        })
        .collect())
}

async fn subscribe_command(global: &GlobalArgs, args: SubscribeArgs) -> Result<()> {
    let deadline = Some(wait_deadline(global.wait));
    let max_count = if args.count == 0 {
        None
    } else {
        Some(args.count)
    };

    if global.dry_run {
        return DryRun::mqtt_subscribe(&args.topic).print(global.json, global.quiet);
    }

    let options = options_from_global(global);
    let wait = global.wait;
    let topic = args.topic;
    let json = global.json;
    let quiet = global.quiet;
    let seen = stream_messages(&options, &[topic], deadline, max_count, |topic, payload| {
        output::print_message(topic, payload, json, quiet)
    })
    .await?;
    ensure!(seen > 0, "no message received within {wait} s");
    Ok(())
}

fn print_cells(json: bool, quiet: bool) -> Result<()> {
    if json {
        for cell in white_light::CELLS {
            println!(
                "{}",
                serde_json::to_string(&serde_json::json!({
                    "cell": cell.id,
                    "group": cell.group.label(),
                }))?
            );
        }
    } else if !quiet {
        println!("{:<28} GROUP", "ID");
        for cell in white_light::CELLS {
            println!("{:<28} {}", cell.id, cell.group.label());
        }
    }
    Ok(())
}

/// One decoded status message: typed fields for `--json`, a sentence otherwise.
struct Event {
    json: serde_json::Value,
    text: String,
}

impl Event {
    fn print(&self, kind: Option<&str>, json: bool, quiet: bool) -> Result<()> {
        if json {
            let mut value = self.json.clone();
            if let Some(kind) = kind {
                value["kind"] = json!(kind);
            }
            println!("{value}");
        } else if !quiet {
            println!("{}", self.text);
        }
        Ok(())
    }
}

fn alert_event(payload: &str) -> Event {
    let state = parse_alert(payload);
    Event {
        json: json!({"alert": state.condition.name(), "dim": state.dim}),
        text: format!("alert {}", state.condition.label()),
    }
}

fn white_light_event(id: &str, on: Option<bool>) -> Event {
    Event {
        json: json!({"cell": id, "on": on}),
        text: format!("white-light {id} = {}", bool_text(on)),
    }
}

async fn alert_led(global: &GlobalArgs, watch: bool) -> Result<()> {
    let topic = TOPIC_ALERT_CONDITION.to_string();
    if global.dry_run {
        return DryRun::mqtt_subscribe(&topic).print(global.json, global.quiet);
    }
    let options = options_from_global(global);
    let json = global.json;
    let quiet = global.quiet;

    if watch {
        watch_messages(&options, &[topic], None, |_, payload| {
            alert_event(payload).print(None, json, quiet)
        })
        .await?;
    } else {
        let expected = [topic.clone()];
        let messages = collect_messages(&options, &[topic], &expected, global.wait).await?;
        if let Some((_, payload)) = messages.first() {
            alert_event(payload).print(None, json, quiet)?;
        } else {
            return Err(eyre!("no alert condition received within the timeout"));
        }
    }
    Ok(())
}

async fn white_light_status(global: &GlobalArgs, watch: bool) -> Result<()> {
    let topic = format!("{TOPIC_WHITE_LIGHT_STATUS_PREFIX}#");
    if global.dry_run {
        return DryRun::mqtt_subscribe(&topic).print(global.json, global.quiet);
    }
    let options = options_from_global(global);
    let json = global.json;
    let quiet = global.quiet;

    if watch {
        watch_messages(&options, &[topic], None, |topic, payload| {
            let id = topic
                .strip_prefix(TOPIC_WHITE_LIGHT_STATUS_PREFIX)
                .unwrap_or(topic);
            white_light_event(id, Some(parse_bool(payload))).print(None, json, quiet)
        })
        .await?;
    } else {
        let expected = white_light::status_topics();
        let messages = collect_messages(&options, &[topic], &expected, global.wait).await?;
        ensure!(
            !messages.is_empty(),
            "no white-light status received within {} s",
            global.wait
        );
        let mut states: HashMap<String, bool> = HashMap::new();
        for (topic, payload) in messages {
            let id = topic
                .strip_prefix(TOPIC_WHITE_LIGHT_STATUS_PREFIX)
                .unwrap_or(topic.as_str())
                .to_string();
            states.insert(id, parse_bool(&payload));
        }
        for cell in white_light::CELLS {
            white_light_event(cell.id, states.remove(cell.id)).print(None, json, quiet)?;
        }
        let mut extras: Vec<_> = states.into_iter().collect();
        extras.sort_by(|left, right| left.0.cmp(&right.0));
        for (id, on) in extras {
            white_light_event(&id, Some(on)).print(None, json, quiet)?;
        }
    }
    Ok(())
}

async fn smoothie_status(global: &GlobalArgs, watch: bool) -> Result<()> {
    let topic = format!("{TOPIC_SMOOTHIE_PREFIX}#");
    if global.dry_run {
        return DryRun::mqtt_subscribe(&topic).print(global.json, global.quiet);
    }
    let options = options_from_global(global);
    let json = global.json;
    let quiet = global.quiet;

    if watch {
        let mut status = SmoothieStatus::default();
        watch_messages(&options, &[topic], None, |topic, payload| {
            smoothie_event(&mut status, topic, payload).print(None, json, quiet)
        })
        .await?;
    } else {
        let expected = crate::smoothiesaur::status_topics();
        let messages = collect_messages(&options, &[topic], &expected, global.wait).await?;
        ensure!(
            !messages.is_empty(),
            "no smoothiesaur status received within {} s",
            global.wait
        );
        let mut status = SmoothieStatus::default();
        for (topic, payload) in &messages {
            status.apply(topic, payload, Instant::now());
        }
        // The rate is the change between spaced samples. A one-shot read sees
        // one retained counter value, which says nothing about the rate.
        status.flow_rate = None;
        smoothie_summary(&status).print(None, json, quiet)?;
    }
    Ok(())
}

/// The relay's command line name, as accepted by `smoothiesaur relay`.
fn relay_name(relay: SmoothieRelay) -> String {
    relay
        .to_possible_value()
        .map(|value| value.get_name().to_string())
        .unwrap_or_default()
}

fn flow_text(status: &SmoothieStatus) -> String {
    format!(
        "smoothie flow raw={} rate={}",
        opt_i64(status.flow_raw),
        opt_f64(status.flow_rate)
    )
}

fn flow_json(status: &SmoothieStatus) -> serde_json::Value {
    json!({"raw": status.flow_raw, "rate": status.flow_rate})
}

fn laser_text(status: &SmoothieStatus) -> String {
    format!(
        "smoothie laser 8bit={} 16bit={} voltage={}",
        opt_percent(status.laser.control_8),
        opt_percent(status.laser.control_16),
        opt_volts(status.laser.volts)
    )
}

fn laser_json(status: &SmoothieStatus) -> serde_json::Value {
    json!({
        "control_8bit_percent": status.laser.control_8,
        "control_16bit_percent": status.laser.control_16,
        "volts": status.laser.volts,
    })
}

/// Safety switches by label; all `null` until the first reading.
fn safety_json(status: &SmoothieStatus) -> serde_json::Value {
    let known = status.safety.is_some();
    status
        .safety_bits()
        .into_iter()
        .map(|(_, label, on)| (label.to_string(), json!(known.then_some(on))))
        .collect::<serde_json::Map<_, _>>()
        .into()
}

fn safety_text(status: &SmoothieStatus) -> String {
    let known = status.safety.is_some();
    status
        .safety_bits()
        .into_iter()
        .map(|(_, label, on)| {
            format!(
                "smoothie safety {label} = {}",
                bool_text(known.then_some(on))
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Apply one `smoothie/#` message and describe what it changed.
fn smoothie_event(status: &mut SmoothieStatus, topic: &str, payload: &str) -> Event {
    status.apply(topic, payload, Instant::now());

    if let Some(name) = topic.strip_prefix(RELAY_TOPIC_PREFIX) {
        let relay = SmoothieRelay::from_topic_name(name);
        // A relay this build does not know still has a readable payload.
        let (name, label, on) = match relay {
            Some(relay) => (relay_name(relay), relay.label(), status.relay(relay)),
            None => (name.to_string(), name, Some(parse_bool(payload))),
        };
        return Event {
            text: format!("smoothie relay {label} = {}", bool_text(on)),
            json: json!({"relay": name, "on": on}),
        };
    }

    if let Some(index) = TEMP_TOPICS
        .iter()
        .position(|(temp_topic, _)| *temp_topic == topic)
    {
        let label = TEMP_TOPICS[index].1;
        return Event {
            text: format!("smoothie {label} = {}", temp_text(status.temps[index])),
            json: json!({"temperature": topic, "celsius": status.temps[index]}),
        };
    }

    if topic == FLOW_TOPIC {
        Event {
            text: flow_text(status),
            json: json!({"flow": flow_json(status)}),
        }
    } else if topic == SAFETY_TOPIC {
        Event {
            text: safety_text(status),
            json: json!({"safety": safety_json(status)}),
        }
    } else if topic == LASER_TOPIC {
        Event {
            text: laser_text(status),
            json: json!({"laser": laser_json(status)}),
        }
    } else {
        Event {
            text: format!("smoothie {topic} = {payload}"),
            json: json!({"topic": topic, "payload": payload}),
        }
    }
}

/// Everything known after a one-shot read, as one object.
fn smoothie_summary(status: &SmoothieStatus) -> Event {
    let mut lines = Vec::new();
    let mut relays = serde_json::Map::new();
    for relay in SmoothieRelay::ALL {
        let on = status.relay(relay);
        lines.push(format!(
            "smoothie relay {} = {}",
            relay.label(),
            bool_text(on)
        ));
        relays.insert(relay_name(relay), json!(on));
    }
    let mut temperatures = serde_json::Map::new();
    for (index, (topic, label)) in TEMP_TOPICS.iter().enumerate() {
        lines.push(format!(
            "smoothie {label} = {}",
            temp_text(status.temps[index])
        ));
        temperatures.insert(topic.to_string(), json!(status.temps[index]));
    }
    lines.push(flow_text(status));
    lines.push(safety_text(status));
    lines.push(laser_text(status));
    Event {
        text: lines.join("\n"),
        json: json!({
            "relays": relays,
            "temperatures_celsius": temperatures,
            "flow": flow_json(status),
            "safety": safety_json(status),
            "laser": laser_json(status),
        }),
    }
}

async fn monitor(global: &GlobalArgs, args: MonitorArgs) -> Result<()> {
    let mut topics = Vec::new();
    match args.kind {
        MonitorKind::Alert => topics.push(TOPIC_ALERT_CONDITION.to_string()),
        MonitorKind::WhiteLight => {
            topics.push(format!("{TOPIC_WHITE_LIGHT_STATUS_PREFIX}#"));
        }
        MonitorKind::Smoothie => topics.push(format!("{TOPIC_SMOOTHIE_PREFIX}#")),
        MonitorKind::All => {
            topics.push(TOPIC_ALERT_CONDITION.to_string());
            topics.push(format!("{TOPIC_WHITE_LIGHT_STATUS_PREFIX}#"));
            topics.push(format!("{TOPIC_SMOOTHIE_PREFIX}#"));
        }
    }

    if global.dry_run {
        for topic in &topics {
            DryRun::mqtt_subscribe(topic).print(global.json, global.quiet)?;
        }
        return Ok(());
    }

    let deadline = args.duration.and_then(|seconds| {
        if seconds == 0 {
            None
        } else {
            Some(Deadline::now() + Duration::from_secs(seconds))
        }
    });
    let options = options_from_global(global);
    let json = global.json;
    let quiet = global.quiet;

    let mut smoothie = SmoothieStatus::default();
    watch_messages(&options, &topics, deadline, |topic, payload| {
        if topic.starts_with(TOPIC_SMOOTHIE_PREFIX) {
            smoothie_event(&mut smoothie, topic, payload).print(Some("smoothiesaur"), json, quiet)
        } else if let Some(id) = topic.strip_prefix(TOPIC_WHITE_LIGHT_STATUS_PREFIX) {
            white_light_event(id, Some(parse_bool(payload))).print(Some("white-light"), json, quiet)
        } else if topic == TOPIC_ALERT_CONDITION {
            alert_event(payload).print(Some("alert"), json, quiet)
        } else {
            output::print_message(topic, payload, json, quiet)
        }
    })
    .await
}

async fn status(global: &GlobalArgs) -> Result<()> {
    if global.dry_run {
        return DryRun::mqtt_subscribe(TOPIC_ALERT_CONDITION).print(global.json, global.quiet);
    }

    let options = options_from_global(global);
    let topic = [TOPIC_ALERT_CONDITION.to_string()];
    let messages = collect_messages(&options, &topic, &topic, global.wait).await?;
    let alert = messages.first().map(|(_, payload)| parse_alert(payload));
    Event {
        json: json!({
            "broker": global.broker,
            "client_id": options.client_id,
            "connected": true,
            "alert": alert.map(|state| state.condition.name()),
        }),
        text: format!(
            "broker: {}\nclient-id: {}\nconnection: ok\nalert: {}",
            global.broker,
            options.client_id,
            alert.map_or("(none received)", |state| state.condition.label())
        ),
    }
    .print(None, global.json, global.quiet)
}

#[cfg(feature = "netdetect")]
async fn network_status(global: &GlobalArgs) -> Result<()> {
    use crate::netdetect::{self, NetworkState};

    let options = netdetect::Options::from(global);
    if global.dry_run {
        if !options.enabled {
            return Ok(());
        }
        for target in &options.targets {
            DryRun::tcp_connect(&target.to_string()).print(global.json, global.quiet)?;
        }
        if !options.ssids.is_empty() {
            DryRun::local("nmcli", &netdetect::NMCLI_ARGUMENTS.join(" "))
                .print(global.json, global.quiet)?;
        }
        return Ok(());
    }

    let report = netdetect::detect(&options).await;
    let targets: Vec<String> = report.targets.iter().map(ToString::to_string).collect();
    let mut text = format!("network: {}", report.state);
    if !options.enabled {
        text.push_str("\ndetection: off (--no-network-detect)");
    } else {
        let answered = report.answered.as_ref().map(ToString::to_string);
        text.push_str(&format!(
            "\nanswered: {}\nprobed: {}",
            answered.as_deref().unwrap_or("(none)"),
            if targets.is_empty() {
                "(nothing)".to_owned()
            } else {
                targets.join(", ")
            }
        ));
        if let Some(hint) = &report.gateway {
            let verdict = match (&hint.mac, hint.matches) {
                (_, true) => "the subraum's router",
                (Some(_), false) => "not a --network-gateway-mac",
                (None, false) => "MAC address not known yet",
            };
            text.push_str(&format!(
                "\nrouter: {} {} ({verdict})",
                hint.address,
                hint.mac.as_deref().unwrap_or("-")
            ));
        }
        if let Some(hint) = &report.ssid {
            let verdict = if hint.matches {
                "matches --network-ssid"
            } else {
                "not a --network-ssid"
            };
            text.push_str(&format!(
                "\nwifi: {} ({verdict})",
                output::escape_control(&hint.ssid)
            ));
        }
        text.push_str(if report.present {
            "\npresent: yes"
        } else {
            "\npresent: no (neither the subraum's router nor its WiFi)"
        });
        text.push_str(&format!("\nelapsed: {} ms", report.elapsed.as_millis()));
    }
    Event {
        json: report.json(),
        text,
    }
    .print(None, global.json, global.quiet)?;
    match report.state {
        NetworkState::Inside => Ok(()),
        NetworkState::Outside => Err(ExitStatus(EXIT_NETWORK_OUTSIDE).into()),
        NetworkState::Unknown => Err(ExitStatus(EXIT_NETWORK_UNKNOWN).into()),
    }
}

async fn publish(global: &GlobalArgs, args: PublishArgs) -> Result<()> {
    let payload = match (args.payload, args.payload_file) {
        (Some(payload), None) => payload,
        (None, Some(path)) => std::fs::read_to_string(&path)
            .wrap_err_with(|| format!("failed to read payload file {}", path.display()))?,
        _ => return Err(eyre!("provide either a payload argument or --payload-file")),
    };
    execute_command(
        global,
        &ControlCommand::RawPublish {
            topic: args.topic,
            payload,
            retain: args.retain,
        },
    )
    .await
}

async fn run_tui(global: GlobalArgs, args: TuiArgs) -> Result<()> {
    // Precedence: preset < saved theme file < the color flags below.
    let theme_file = crate::theme_file::default_path();
    let resolved = match &theme_file {
        Some(path) => crate::theme_file::resolve(args.theme, crate::theme_file::load(path), path),
        None => crate::theme_file::resolve(args.theme, Ok(None), std::path::Path::new("")),
    };
    let mut theme = resolved.theme;
    apply_theme_color(
        &mut theme,
        ThemeRole::Background,
        &args.background_color,
        global.quiet,
    )?;
    apply_theme_color(
        &mut theme,
        ThemeRole::Foreground,
        &args.foreground_color,
        global.quiet,
    )?;
    apply_theme_color(
        &mut theme,
        ThemeRole::Accent,
        &args.accent_color,
        global.quiet,
    )?;
    apply_theme_color(
        &mut theme,
        ThemeRole::Selection,
        &args.selection_color,
        global.quiet,
    )?;
    apply_theme_color(
        &mut theme,
        ThemeRole::Success,
        &args.success_color,
        global.quiet,
    )?;
    apply_theme_color(
        &mut theme,
        ThemeRole::Warning,
        &args.warning_color,
        global.quiet,
    )?;
    apply_theme_color(
        &mut theme,
        ThemeRole::Error,
        &args.error_color,
        global.quiet,
    )?;
    apply_theme_color(
        &mut theme,
        ThemeRole::Muted,
        &args.muted_color,
        global.quiet,
    )?;
    apply_theme_color(
        &mut theme,
        ThemeRole::Border,
        &args.border_color,
        global.quiet,
    )?;
    apply_theme_color(
        &mut theme,
        ThemeRole::Alert,
        &args.alert_color,
        global.quiet,
    )?;

    let options = TuiOptions {
        mqtt: options_from_global(&global),
        view: args.view,
        connect: !args.no_connect,
        safe_mode: !args.no_safe_mode,
        theme,
        theme_preset: resolved.preset,
        theme_file,
        theme_notice: resolved.notice,
        smoothie_url: global.services.smoothiesaur.smoothiesaur_url.clone(),
        user: global.user_name().to_owned(),
        pizzamat: crate::pizzamat::Options::from(&global),
        heizung: crate::heizung::Options::from(&global),
        music: crate::music::Options::from(&global),
        #[cfg(feature = "audio-pulse")]
        audio: crate::audio::Options::from(&global),
        #[cfg(feature = "strichliste")]
        strichliste: crate::strichliste::Options::from(&global),
        soundboard: soundboard_options(&global),
        #[cfg(feature = "user")]
        presence: tui::PresenceOptions {
            connection: crate::presence::Options::from(&global),
            user: global.personal_user().map(str::to_owned),
            auto_login: args.auto_login,
            auto_logout: args.auto_logout,
        },
        influx: crate::influx::Options::from(&global),
        #[cfg(feature = "netdetect")]
        network: crate::netdetect::Options::from(&global),
        #[cfg(feature = "self-update")]
        update: crate::update_cli::tui_options(&args)?,
        graph_minutes: args.graph_minutes,
        graph_layout: args.graph_layout,
        verbose: global.verbose,
        dry_run: global.dry_run,
        #[cfg(feature = "config")]
        config: global.config.clone(),
    };
    tui::run(options).await
}

fn apply_theme_color(
    theme: &mut Theme,
    role: ThemeRole,
    value: &Option<String>,
    quiet: bool,
) -> Result<()> {
    if let Some(value) = value {
        let parsed = parse_color(value)?;
        if parsed.alpha_ignored && !quiet {
            eprintln!("warning: alpha channel in '{value}' is ignored (terminals have no alpha)");
        }
        theme.set(role, parsed.color);
    }
    Ok(())
}

fn render_man(args: ManArgs) -> Result<()> {
    // `build` propagates the global options into every subcommand's page.
    let mut command = Cli::command();
    command.build();

    if let Some(name) = args.name {
        let subcommand = command
            .get_subcommands()
            .find(|subcommand| {
                subcommand.get_name() == name.as_str()
                    || subcommand.get_all_aliases().any(|alias| alias == name)
            })
            .ok_or_else(|| eyre!("unknown subcommand '{name}'"))?;
        let buffer = render_man_page(subcommand)?;
        if let Some(directory) = args.output_dir {
            std::fs::create_dir_all(&directory)
                .wrap_err_with(|| format!("failed to create {}", directory.display()))?;
            let path = directory.join(format!("subraumctl-{name}.1"));
            std::fs::write(&path, buffer)
                .wrap_err_with(|| format!("failed to write {}", path.display()))?;
        } else {
            std::io::stdout().write_all(&buffer)?;
        }
        return Ok(());
    }

    if let Some(directory) = args.output_dir {
        std::fs::create_dir_all(&directory)
            .wrap_err_with(|| format!("failed to create {}", directory.display()))?;
        write_man_tree(&command, "", &directory)?;
    } else {
        let buffer = render_man_page(&command)?;
        std::io::stdout().write_all(&buffer)?;
    }
    Ok(())
}

fn render_man_page(command: &clap::Command) -> Result<Vec<u8>> {
    let mut buffer = Vec::new();
    clap_mangen::Man::new(command.clone()).render(&mut buffer)?;
    Ok(buffer)
}

fn write_man_tree(command: &clap::Command, prefix: &str, directory: &Path) -> Result<()> {
    let file_name = if prefix.is_empty() {
        "subraumctl".to_string()
    } else {
        format!("subraumctl-{prefix}")
    };
    let buffer = render_man_page(command)?;
    std::fs::write(directory.join(format!("{file_name}.1")), buffer)
        .wrap_err_with(|| format!("failed to write {file_name}.1"))?;

    for subcommand in command.get_subcommands() {
        if subcommand.get_name() == "help" {
            continue;
        }
        let next_prefix = if prefix.is_empty() {
            subcommand.get_name().to_string()
        } else {
            format!("{prefix}-{}", subcommand.get_name())
        };
        write_man_tree(subcommand, &next_prefix, directory)?;
    }
    Ok(())
}

fn render_completions(args: CompletionsArgs) -> Result<()> {
    let mut command = Cli::command();
    let shell = args.shell.into_shell();
    clap_complete::generate(shell, &mut command, "subraumctl", &mut std::io::stdout());
    Ok(())
}

fn bool_text(state: Option<bool>) -> &'static str {
    match state {
        Some(true) => "on",
        Some(false) => "off",
        None => "?",
    }
}

fn temp_text(value: Option<f64>) -> String {
    match value {
        Some(value) => format!("{value:.2} °C"),
        None => "?".to_string(),
    }
}

fn opt_f64(value: Option<f64>) -> String {
    match value {
        Some(value) => format!("{value:.2}"),
        None => "?".to_string(),
    }
}

fn opt_i64(value: Option<i64>) -> String {
    match value {
        Some(value) => value.to_string(),
        None => "?".to_string(),
    }
}

fn opt_percent(value: Option<f64>) -> String {
    match value {
        Some(value) => format!("{value:.2}%"),
        None => "?".to_string(),
    }
}

fn opt_volts(value: Option<f64>) -> String {
    match value {
        Some(value) => format!("{value:.4} V"),
        None => "?".to_string(),
    }
}
